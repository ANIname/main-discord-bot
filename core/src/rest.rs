//! REST-клиент Discord с честными рейтлимитами.
//!
//! * Корзины: `X-RateLimit-Bucket` связывает маршрут с корзиной, состояние корзины хранится на
//!   `(корзина, главный параметр)`. Запросы одной корзины идут по очереди (замок держится на время
//!   запроса), поэтому «пять одновременных» не уходят все сразу и не ловят 429.
//! * Глобальный лимит (50 запросов в секунду): скользящее окно на 45 и честная пауза при `global` 429.
//! * 429: ждём `retry_after`, повторяем (до `max_retries`). Cloudflare-429 без JSON тоже ловим.
//! * Предохранитель: 401/403/429 (кроме `shared`) считаются; при 9000 за 10 минут запросы отклоняются
//!   локально, иначе Discord банит IP на час при 10 000.
//! * Ответы взаимодействий (`/interactions/...`) не расходуют глобальный лимит и без токена в заголовке.
use crate::error::{Error, Result};
use crate::model::{GatewayBot, Id};
use crate::token::Token;
use crate::util::SlidingWindow;
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{Instant, sleep, sleep_until};
use tracing::{debug, warn};

pub const API_BASE: &str = "https://discord.com/api/v10";
const USER_AGENT: &str = concat!("DiscordBot (https://github.com/ANIname/main-discord-bot, ", env!("CARGO_PKG_VERSION"), ")");
const MAX_BUCKETS: usize = 2000;

#[derive(Debug, Default)]
struct BucketState {
    remaining: Option<u32>,
    reset_at: Option<Instant>,
}

#[derive(Default)]
struct Bucket {
    gate: tokio::sync::Mutex<BucketState>,
}

struct Inner {
    client: reqwest::Client,
    base: String,
    token: Token,
    max_retries: u32,
    route_to_bucket: Mutex<HashMap<String, String>>,
    buckets: Mutex<HashMap<String, Arc<Bucket>>>,
    global_until: Mutex<Option<Instant>>,
    global_win: tokio::sync::Mutex<SlidingWindow>,
    invalid_win: Mutex<SlidingWindow>,
}

#[derive(Clone)]
pub struct Rest {
    inner: Arc<Inner>,
}

impl Rest {
    pub fn new(token: Token) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self::with_client(token, client, API_BASE))
    }

    /// Свой `reqwest::Client` и базовый адрес (для тестов с поддельным сервером).
    pub fn with_client(token: Token, client: reqwest::Client, base: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Inner {
                client,
                base: base.into().trim_end_matches('/').to_owned(),
                token,
                max_retries: 3,
                route_to_bucket: Mutex::default(),
                buckets: Mutex::default(),
                global_until: Mutex::new(None),
                global_win: tokio::sync::Mutex::new(SlidingWindow::new(45, Duration::from_secs(1))),
                invalid_win: Mutex::new(SlidingWindow::new(9000, Duration::from_secs(600))),
            }),
        }
    }

    /// Универсальный запрос. `Value::Null` в ответе — пустое тело (204).
    pub async fn request(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        self.request_with(method, path, body, None).await
    }

    /// То же с причиной для журнала аудита (`X-Audit-Log-Reason`).
    pub async fn request_with(&self, method: Method, path: &str, body: Option<&Value>, reason: Option<&str>) -> Result<Value> {
        self.inner.execute(method, path, body, reason).await
    }

    pub async fn request_json<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&Value>) -> Result<T> {
        Ok(serde_json::from_value(self.request(method, path, body).await?)?)
    }

    // ---- типизированные помощники (только то, что нужно ядру) ----

    pub async fn gateway_bot(&self) -> Result<GatewayBot> {
        self.request_json(Method::GET, "/gateway/bot", None).await
    }

    pub async fn create_message(&self, channel: Id, body: &Value) -> Result<Value> {
        self.request(Method::POST, &format!("/channels/{channel}/messages"), Some(body)).await
    }

    /// `POST /interactions/{id}/{token}/callback`. Для типов 4, 5, 7, 8, 9 и т. д.
    pub async fn interaction_callback(&self, id: Id, token: &str, kind: u8, data: Option<Value>) -> Result<()> {
        let mut body = json!({"type": kind});
        if let Some(d) = data {
            body["data"] = d;
        }
        self.request(Method::POST, &format!("/interactions/{id}/{token}/callback"), Some(&body)).await.map(|_| ())
    }

    pub async fn edit_original_response(&self, app: Id, token: &str, body: &Value) -> Result<Value> {
        self.request(Method::PATCH, &format!("/webhooks/{app}/{token}/messages/@original"), Some(body)).await
    }

    pub async fn create_followup(&self, app: Id, token: &str, body: &Value) -> Result<Value> {
        self.request(Method::POST, &format!("/webhooks/{app}/{token}"), Some(body)).await
    }

    /// Массовая перезапись команд. Дневной лимит Discord на создание команд мал (200 на гильдию),
    /// поэтому зови через [`crate::commands::sync`], он пропускает вызов, если ничего не менялось.
    pub async fn bulk_overwrite_commands(&self, app: Id, guild: Option<Id>, defs: &Value) -> Result<Value> {
        let path = match guild {
            Some(g) => format!("/applications/{app}/guilds/{g}/commands"),
            None => format!("/applications/{app}/commands"),
        };
        self.request(Method::PUT, &path, Some(defs)).await
    }
}

/// `(шаблон маршрута, главный параметр)`. Шаблон без id и токенов, главный параметр отдельно.
pub(crate) fn route_key(method: &Method, path: &str) -> (String, String) {
    let path = path.split('?').next().unwrap_or(path);
    let mut out = String::new();
    let mut major = String::new();
    let mut prev = "";
    let mut token_next = false;
    for seg in path.trim_matches('/').split('/') {
        out.push('/');
        if token_next {
            out.push_str(":token");
            token_next = false;
        } else if matches!(prev, "channels" | "guilds" | "webhooks" | "interactions") && !seg.is_empty() {
            major = seg.to_owned();
            out.push_str(":major");
            token_next = matches!(prev, "webhooks" | "interactions");
        } else if prev == "reactions" {
            out.push_str(":emoji");
        } else if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
            out.push_str(":id");
        } else {
            out.push_str(seg);
        }
        prev = seg;
    }
    (format!("{} {}", method, out), major)
}

impl Inner {
    fn bucket_for(&self, template: &str, major: &str) -> Arc<Bucket> {
        let id = self.route_to_bucket.lock().unwrap().get(template).cloned().unwrap_or_else(|| format!("route:{template}"));
        let key = format!("{id}|{major}");
        let mut map = self.buckets.lock().unwrap();
        if map.len() > MAX_BUCKETS {
            let now = Instant::now();
            map.retain(|_, b| {
                Arc::strong_count(b) > 1 || b.gate.try_lock().map(|s| s.reset_at.is_some_and(|t| t > now)).unwrap_or(true)
            });
        }
        map.entry(key).or_default().clone()
    }

    async fn wait_global(&self) {
        loop {
            let until = *self.global_until.lock().unwrap();
            match until {
                Some(t) if t > Instant::now() => sleep_until(t).await,
                _ => break,
            }
        }
        self.global_win.lock().await.acquire().await;
    }

    fn record_invalid(&self) {
        let _ = self.invalid_win.lock().unwrap().try_acquire();
    }

    fn invalid_budget_left(&self) -> bool {
        // 9000 из 10000: запас на запросы, которых мы не видим (другие процессы на этом IP).
        self.invalid_win.lock().unwrap().wait_time().is_none()
    }

    async fn execute(&self, method: Method, path: &str, body: Option<&Value>, reason: Option<&str>) -> Result<Value> {
        let (template, major) = route_key(&method, path);
        let is_interaction = path.starts_with("/interactions/");
        let url = format!("{}{}", self.base, path);
        let mut rate_attempts = 0u32;
        let mut server_attempts = 0u32;

        loop {
            if !self.invalid_budget_left() {
                return Err(Error::InvalidRequestBudget);
            }
            let bucket = self.bucket_for(&template, &major);
            let mut state = bucket.gate.lock().await;
            if let (Some(0), Some(reset)) = (state.remaining, state.reset_at) {
                if reset > Instant::now() {
                    debug!(%template, "жду сброса корзины");
                    sleep_until(reset).await;
                }
                state.remaining = None;
            }
            if !is_interaction {
                self.wait_global().await;
            }

            let mut req = self.inner_request(&method, &url, is_interaction, reason);
            if let Some(b) = body {
                req = req.json(b);
            }
            let resp = req.send().await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    // Сетевая ошибка: повторяем только идемпотентные запросы.
                    if matches!(method, Method::GET | Method::PUT | Method::DELETE) && server_attempts < 2 {
                        server_attempts += 1;
                        drop(state);
                        warn!(error = %e, "сетевая ошибка REST, повторяю");
                        sleep(Duration::from_millis(500 << server_attempts)).await;
                        continue;
                    }
                    return Err(e.into());
                }
            };
            let status = resp.status().as_u16();
            let headers = resp.headers().clone();
            let bytes = resp.bytes().await?;

            self.learn(&template, &major, &headers, &mut state);

            match status {
                200..=299 => {
                    drop(state);
                    if bytes.is_empty() {
                        return Ok(Value::Null);
                    }
                    return Ok(serde_json::from_slice(&bytes)?);
                }
                429 => {
                    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    let retry = parsed
                        .get("retry_after")
                        .and_then(Value::as_f64)
                        .or_else(|| header_f64(&headers, "retry-after"))
                        .unwrap_or(5.0)
                        .max(0.0);
                    let retry = Duration::from_secs_f64(retry);
                    let global = parsed.get("global").and_then(Value::as_bool).unwrap_or(false) || header_str(&headers, "x-ratelimit-global").is_some();
                    let shared = header_str(&headers, "x-ratelimit-scope") == Some("shared");
                    if !shared {
                        self.record_invalid();
                    }
                    warn!(%template, ?retry, global, shared, "429 от Discord");
                    rate_attempts += 1;
                    if global {
                        *self.global_until.lock().unwrap() = Some(Instant::now() + retry);
                    } else {
                        state.remaining = Some(0);
                        state.reset_at = Some(Instant::now() + retry);
                    }
                    if rate_attempts > self.max_retries {
                        return Err(Error::RateLimited(retry));
                    }
                    sleep(retry).await; // замок корзины держим: остальные ждут нас
                    drop(state);
                    continue;
                }
                502..=504 if server_attempts < 3 => {
                    server_attempts += 1;
                    drop(state);
                    warn!(status, %template, "5xx от Discord, повторяю");
                    sleep(Duration::from_millis(500 << server_attempts)).await;
                    continue;
                }
                _ => {
                    drop(state);
                    if matches!(status, 401 | 403) {
                        self.record_invalid();
                    }
                    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    return Err(Error::Api {
                        status,
                        code: v.get("code").and_then(Value::as_u64),
                        message: v.get("message").and_then(Value::as_str).unwrap_or("").to_owned(),
                    });
                }
            }
        }
    }

    fn inner_request(&self, method: &Method, url: &str, no_auth: bool, reason: Option<&str>) -> reqwest::RequestBuilder {
        let mut req = self.client.request(method.clone(), url);
        if !no_auth {
            if let Ok(mut v) = HeaderValue::from_str(&self.token.auth_header()) {
                v.set_sensitive(true);
                req = req.header(reqwest::header::AUTHORIZATION, v);
            }
        }
        if let Some(r) = reason {
            // В заголовке допустим только ASCII, поэтому кодируем в процентную форму.
            req = req.header("X-Audit-Log-Reason", percent_encode(r));
        }
        req
    }

    /// Обновить состояние корзины из заголовков и запомнить связь «маршрут → корзина».
    fn learn(&self, template: &str, major: &str, h: &HeaderMap, state: &mut BucketState) {
        let remaining = header_str(h, "x-ratelimit-remaining").and_then(|s| s.parse::<u32>().ok());
        let reset_after = header_f64(h, "x-ratelimit-reset-after");
        if let Some(r) = remaining {
            state.remaining = Some(r);
        }
        if let Some(s) = reset_after {
            state.reset_at = Some(Instant::now() + Duration::from_secs_f64(s));
        }
        if let Some(hash) = header_str(h, "x-ratelimit-bucket") {
            let mut map = self.route_to_bucket.lock().unwrap();
            if map.get(template).map(String::as_str) != Some(hash) {
                map.insert(template.to_owned(), hash.to_owned());
                drop(map);
                // Перенести состояние в настоящую корзину, чтобы следующий запрос её уже учитывал.
                let new = self.bucket_for(template, major);
                if let Ok(mut s) = new.gate.try_lock() {
                    s.remaining = state.remaining;
                    s.reset_at = state.reset_at;
                }
            }
        }
    }
}

fn header_str<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name)?.to_str().ok()
}

fn header_f64(h: &HeaderMap, name: &str) -> Option<f64> {
    header_str(h, name)?.parse().ok()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b" -._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_templates() {
        let k = |m: Method, p: &str| route_key(&m, p);
        assert_eq!(k(Method::POST, "/channels/123/messages"), ("POST /channels/:major/messages".into(), "123".into()));
        assert_eq!(k(Method::DELETE, "/channels/123/messages/456"), ("DELETE /channels/:major/messages/:id".into(), "123".into()));
        assert_eq!(k(Method::PUT, "/guilds/9/members/5/roles/7").0, "PUT /guilds/:major/members/:id/roles/:id");
        assert_eq!(
            k(Method::POST, "/interactions/42/tok.en-x/callback"),
            ("POST /interactions/:major/:token/callback".into(), "42".into())
        );
        assert_eq!(
            k(Method::PATCH, "/webhooks/7/tok/messages/@original"),
            ("PATCH /webhooks/:major/:token/messages/@original".into(), "7".into())
        );
        assert_eq!(k(Method::PUT, "/channels/1/messages/2/reactions/%F0%9F%91%8D/@me").0, "PUT /channels/:major/messages/:id/reactions/:emoji/@me");
        assert_eq!(k(Method::GET, "/gateway/bot?x=1").0, "GET /gateway/bot");
    }

    #[test]
    fn encodes_reason() {
        assert_eq!(percent_encode("спам"), "%D1%81%D0%BF%D0%B0%D0%BC");
        assert_eq!(percent_encode("a b"), "a b");
    }
}

//! Linked Roles: ранг/очки как условие роли. Сырой REST Discord, без библиотеки-обёртки.
//! Источник очков и хранилище токенов подставляются через [`Backend`]:
//! в примере это JSON-файлы (`bin`), в main-боте SQLite.

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, future::Future, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tracing::{info, warn};

// ---------- настройки ----------

#[derive(Clone)]
pub struct Cfg {
    pub app_id: String,
    pub secret: String,
    pub bot_token: String,
    pub base_url: String,
    pub api: String,
    pub authorize: String,
}

impl Cfg {
    pub fn redirect_uri(&self) -> String {
        format!("{}/callback", self.base_url)
    }
}

// ---------- схема метаданных ----------
// Типы Discord: 1 <=, 2 >=, 3 ==, 4 !=, 5 datetime <=, 6 datetime >=, 7 bool ==, 8 bool !=.
// Лимит: 5 полей на приложение. Значения всегда строки.

pub fn schema() -> Value {
    json!([
        {"key":"points","name":"Очки","description":"Минимум очков","type":2,
         "name_localizations":{"en-US":"Points","uk":"Очки"},"description_localizations":{"en-US":"Minimum points","uk":"Мінімум очок"}},
        {"key":"rank","name":"Место в рейтинге","description":"Не хуже места (1 = лучший)","type":1,
         "name_localizations":{"en-US":"Leaderboard rank","uk":"Місце в рейтингу"},"description_localizations":{"en-US":"At least this rank (1 = best)","uk":"Не гірше за місце"}},
        {"key":"games","name":"Сыграно игр","description":"Минимум игр","type":2,
         "name_localizations":{"en-US":"Games played","uk":"Зіграно ігор"}},
        {"key":"wins","name":"Побед","description":"Минимум побед","type":2,
         "name_localizations":{"en-US":"Wins","uk":"Перемог"}},
        {"key":"top_player","name":"Топ-игрок","description":"Входит в топ","type":7,
         "name_localizations":{"en-US":"Top player","uk":"Топ-гравець"}}
    ])
}

// ---------- данные ----------

#[derive(Deserialize, Clone, Debug)]
pub struct Score {
    pub points: i64,
    pub rank: i64,
    pub games: i64,
    pub wins: i64,
    pub top_player: bool,
}

/// Место для тех, у кого нет игр. Не 0: условие «место ≤ N» иначе выполнилось бы у всех новичков.
pub const UNRANKED: i64 = 999_999;

pub fn metadata(s: &Score) -> Value {
    json!({
        "points": s.points.to_string(),
        "rank": s.rank.to_string(),
        "games": s.games.to_string(),
        "wins": s.wins.to_string(),
        "top_player": s.top_player.to_string(),
    })
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Stored {
    pub refresh_token: String,
    pub username: String,
}

/// Откуда брать очки и где хранить refresh-токены.
pub trait Backend: Send + Sync + 'static {
    /// Очки пользователя. `None` — игрок ещё ничего не играл.
    fn score(&self, user_id: &str) -> impl Future<Output = Result<Option<Score>>> + Send;
    fn tokens(&self) -> impl Future<Output = Result<HashMap<String, Stored>>> + Send;
    /// Сохранить (или заменить) токен пользователя. Должно быть атомарным и устойчивым к сбою.
    fn put_token(&self, user_id: &str, t: Stored) -> impl Future<Output = Result<()>> + Send;
    fn delete_token(&self, user_id: &str) -> impl Future<Output = Result<()>> + Send;
}

pub struct App<B: Backend> {
    pub cfg: Cfg,
    pub http: reqwest::Client,
    pub backend: B,
    states: Mutex<HashMap<String, std::time::Instant>>, // CSRF state -> время создания
}

impl<B: Backend> App<B> {
    pub fn new(cfg: Cfg, backend: B) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            cfg,
            http: reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?,
            backend,
            states: Mutex::new(HashMap::new()),
        }))
    }
}

// ---------- вызовы Discord ----------

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    refresh_token: String,
}

async fn token_request<B: Backend>(app: &App<B>, form: &[(&str, &str)]) -> Result<TokenResp> {
    let r = app
        .http
        .post(format!("{}/oauth2/token", app.cfg.api))
        .basic_auth(&app.cfg.app_id, Some(&app.cfg.secret))
        .form(form)
        .send()
        .await?;
    let st = r.status();
    if !st.is_success() {
        bail!("oauth2/token: {st}"); // тело не печатаем: в нём могут быть данные токена
    }
    Ok(r.json().await?)
}

async fn push_role_connection<B: Backend>(app: &App<B>, access: &str, username: &str, s: &Score) -> Result<()> {
    let body = json!({"platform_name":"Server Games","platform_username":username,"metadata":metadata(s)});
    let url = format!("{}/users/@me/applications/{}/role-connection", app.cfg.api, app.cfg.app_id);
    let mut attempt = 0;
    loop {
        let r = app.http.put(&url).bearer_auth(access).json(&body).send().await?;
        let st = r.status();
        if st.is_success() {
            return Ok(());
        }
        if st == StatusCode::TOO_MANY_REQUESTS && attempt < 3 {
            let wait: f64 = r.json::<Value>().await.ok().and_then(|v| v["retry_after"].as_f64()).unwrap_or(1.0);
            warn!("429, ждём {wait}s");
            tokio::time::sleep(Duration::from_secs_f64(wait.clamp(0.1, 30.0))).await;
            attempt += 1;
            continue;
        }
        bail!("role-connection: {st} {}", r.text().await.unwrap_or_default());
    }
}

/// Загрузить схему (нужен токен бота). Вызывается один раз и при изменении схемы.
pub async fn register<B: Backend>(app: &App<B>) -> Result<usize> {
    let r = app
        .http
        .put(format!("{}/applications/{}/role-connections/metadata", app.cfg.api, app.cfg.app_id))
        .header("Authorization", format!("Bot {}", app.cfg.bot_token))
        .json(&schema())
        .send()
        .await?;
    let st = r.status();
    let body = r.text().await?;
    if !st.is_success() {
        bail!("register: {st} {body}");
    }
    Ok(serde_json::from_str::<Value>(&body)?.as_array().map_or(0, |a| a.len()))
}

/// Перезаписать очки всем, чей токен сохранён.
pub async fn sync<B: Backend>(app: &App<B>) -> Result<()> {
    let tokens = app.backend.tokens().await?;
    for (id, st) in tokens {
        // Refresh-токен Discord заменяется при каждом обмене: новый сохраняем СРАЗУ.
        let tok = match token_request(app, &[("grant_type", "refresh_token"), ("refresh_token", &st.refresh_token)]).await {
            Ok(t) => t,
            Err(e) => {
                warn!(user = %id, "refresh не удался (доступ отозван?): {e:#}");
                app.backend.delete_token(&id).await?;
                continue;
            }
        };
        app.backend.put_token(&id, Stored { refresh_token: tok.refresh_token.clone(), username: st.username.clone() }).await?;
        match app.backend.score(&id).await {
            Ok(Some(s)) => match push_role_connection(app, &tok.access_token, &st.username, &s).await {
                Ok(()) => info!(user = %id, points = s.points, rank = s.rank, "обновлено"),
                Err(e) => warn!(user = %id, "{e:#}"),
            },
            Ok(None) => info!(user = %id, "нет очков, пропуск"),
            Err(e) => warn!(user = %id, "{e:#}"),
        }
        tokio::time::sleep(Duration::from_millis(200)).await; // не упираться в лимиты
    }
    Ok(())
}

// ---------- HTTP ----------

pub fn router<B: Backend>(app: Arc<App<B>>) -> Router {
    Router::new().route("/linked-role", get(linked_role::<B>)).route("/callback", get(callback::<B>)).with_state(app)
}

pub fn rand_state() -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut b = [0u8; 24];
    rand::rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn linked_role<B: Backend>(State(app): State<Arc<App<B>>>) -> impl IntoResponse {
    let state = rand_state();
    {
        let mut st = app.states.lock().await;
        st.retain(|_, t| t.elapsed() < Duration::from_secs(600));
        if st.len() > 10_000 {
            return (StatusCode::TOO_MANY_REQUESTS, HeaderMap::new(), Redirect::to("/")).into_response();
        }
        st.insert(state.clone(), std::time::Instant::now());
    }
    let url = format!(
        "{}?client_id={}&response_type=code&redirect_uri={}&scope=identify+role_connections.write&state={}&prompt=consent",
        app.cfg.authorize,
        app.cfg.app_id,
        urlenc(&app.cfg.redirect_uri()),
        state
    );
    // state дублируем в cookie: привязка к браузеру, начавшему вход
    let secure = if app.cfg.base_url.starts_with("https") { "; Secure" } else { "" };
    let mut h = HeaderMap::new();
    h.insert(header::SET_COOKIE, format!("lr_state={state}; HttpOnly; SameSite=Lax; Max-Age=600; Path=/{secure}").parse().unwrap());
    (h, Redirect::to(&url)).into_response()
}

#[derive(Deserialize)]
struct CbQ {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback<B: Backend>(State(app): State<Arc<App<B>>>, headers: HeaderMap, Query(q): Query<CbQ>) -> impl IntoResponse {
    match handle_callback(&app, &headers, q).await {
        Ok(msg) => (StatusCode::OK, msg),
        Err(e) => {
            warn!("callback: {e:#}");
            (StatusCode::BAD_REQUEST, "Не получилось связать аккаунт. Попробуй ещё раз из Discord.".to_string())
        }
    }
}

async fn handle_callback<B: Backend>(app: &App<B>, headers: &HeaderMap, q: CbQ) -> Result<String> {
    if let Some(e) = q.error {
        bail!("пользователь отказал: {e}");
    }
    let (code, state) = (q.code.context("нет code")?, q.state.context("нет state")?);
    let cookie_ok = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.split(';').any(|p| p.trim() == format!("lr_state={state}")));
    let known = app.states.lock().await.remove(&state).is_some();
    if !(cookie_ok && known) {
        bail!("state не совпал (CSRF)");
    }
    let tok = token_request(
        app,
        &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &app.cfg.redirect_uri())],
    )
    .await?;
    // identify: узнаём, чьи это очки. id берём только отсюда, никогда из параметров запроса.
    let me: Value = app
        .http
        .get(format!("{}/users/@me", app.cfg.api))
        .bearer_auth(&tok.access_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let id = me["id"].as_str().context("нет id")?.to_string();
    let name = me["username"].as_str().unwrap_or("?").to_string();
    // Нет очков (ещё не играл): даём стартовые нули, чтобы связь всё равно появилась в профиле.
    let s = app.backend.score(&id).await?.unwrap_or(Score { points: 0, rank: UNRANKED, games: 0, wins: 0, top_player: false });
    push_role_connection(app, &tok.access_token, &name, &s).await?;
    app.backend.put_token(&id, Stored { refresh_token: tok.refresh_token, username: name.clone() }).await?;
    info!(user = %id, points = s.points, rank = s.rank, "роль-связь записана");
    Ok(format!("Готово, {name}: {} очков, место {}. Можно вернуться в Discord.", s.points, s.rank))
}

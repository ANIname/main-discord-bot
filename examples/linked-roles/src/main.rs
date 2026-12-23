//! Linked Roles: ранг/очки как условие роли. Сырой REST Discord, без библиотеки-обёртки.
//!
//! Подкоманды:
//!   register  — загрузить схему метаданных (до 5 полей) через PUT /applications/{id}/role-connections/metadata
//!   serve     — OAuth2-сервер: /linked-role (старт), /callback (код -> токен -> запись очков пользователя)
//!   sync      — перезаписать очки всем, чей refresh token сохранён (то, что делал бы бот после игры)
//!   mock      — поддельный Discord для проверки без ключей

use anyhow::{bail, Context, Result};
use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect},
    routing::{get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, env, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tracing::{info, warn};

// ---------- конфиг ----------

#[derive(Clone)]
struct Cfg {
    app_id: String,
    secret: String,
    bot_token: String,
    base_url: String,
    api: String,
    authorize: String,
    tokens_file: PathBuf,
    scores_file: PathBuf,
}

fn var(k: &str) -> Result<String> {
    env::var(k).with_context(|| format!("не задана переменная {k}"))
}
fn var_or(k: &str, d: &str) -> String {
    env::var(k).unwrap_or_else(|_| d.to_string())
}

impl Cfg {
    fn load() -> Result<Self> {
        Ok(Self {
            app_id: var("DISCORD_APPLICATION_ID")?,
            secret: var("DISCORD_CLIENT_SECRET")?,
            bot_token: var("DISCORD_BOT_TOKEN")?,
            base_url: var_or("PUBLIC_BASE_URL", "http://localhost:8787"),
            api: var_or("DISCORD_API_BASE", "https://discord.com/api/v10"),
            authorize: var_or("DISCORD_AUTHORIZE_URL", "https://discord.com/oauth2/authorize"),
            tokens_file: var_or("TOKENS_FILE", "tokens.json").into(),
            scores_file: var_or("SCORES_FILE", "scores.json").into(),
        })
    }
    fn redirect_uri(&self) -> String {
        format!("{}/callback", self.base_url)
    }
}

// ---------- схема метаданных ----------
// Типы Discord: 1 <=, 2 >=, 3 ==, 4 !=, 5 datetime <=, 6 datetime >=, 7 bool ==, 8 bool !=.
// Лимит: 5 полей на приложение. Значения всегда строки.

fn schema() -> Value {
    json!([
        {"key":"points","name":"Очки","description":"Минимум очков","type":2,
         "name_localizations":{"en-US":"Points","uk":"Очки"},"description_localizations":{"en-US":"Minimum points","uk":"Мінімум очок"}},
        {"key":"rank","name":"Место в рейтинге","description":"Не хуже места (1 = лучший)","type":1,
         "name_localizations":{"en-US":"Leaderboard rank","uk":"Місце в рейтингу"},"description_localizations":{"en-US":"At least this rank (1 = best)","uk":"Не гірше за місце"}},
        {"key":"games","name":"Сыграно игр","description":"Минимум игр","type":2},
        {"key":"member_since","name":"На сервере с","description":"Участник не позже даты","type":5},
        {"key":"top_player","name":"Топ-игрок","description":"Входит в топ","type":7}
    ])
}

// ---------- источник очков (здесь подключается БД бота) ----------

#[derive(Deserialize, Clone)]
struct Score {
    points: i64,
    rank: i64,
    games: i64,
    member_since: String, // ISO8601
    top_player: bool,
}

async fn score_of(cfg: &Cfg, user_id: &str) -> Result<Score> {
    // В боте тут запрос в Postgres. В примере: JSON-файл {"<user_id>": {...}}.
    let raw = tokio::fs::read_to_string(&cfg.scores_file).await.context("scores file")?;
    let mut m: HashMap<String, Score> = serde_json::from_str(&raw)?;
    m.remove(user_id).with_context(|| format!("нет очков для {user_id}"))
}

fn metadata(s: &Score) -> Value {
    // Значения Discord принимает только строкой; bool как "1"/"0" тоже допускается, но "true"/"false" нагляднее.
    json!({
        "points": s.points.to_string(),
        "rank": s.rank.to_string(),
        "games": s.games.to_string(),
        "member_since": s.member_since,
        "top_player": s.top_player.to_string(),
    })
}

// ---------- токены (хранилище) ----------

#[derive(Serialize, Deserialize, Clone)]
struct Stored {
    refresh_token: String,
    username: String,
}

struct App {
    cfg: Cfg,
    http: reqwest::Client,
    states: Mutex<HashMap<String, std::time::Instant>>, // CSRF state -> время создания
    file_lock: Mutex<()>,
}

async fn load_tokens(cfg: &Cfg) -> HashMap<String, Stored> {
    match tokio::fs::read_to_string(&cfg.tokens_file).await {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => HashMap::new(),
    }
}

async fn save_tokens(app: &App, m: &HashMap<String, Stored>) -> Result<()> {
    let _g = app.file_lock.lock().await;
    let tmp = app.cfg.tokens_file.with_extension("tmp");
    tokio::fs::write(&tmp, serde_json::to_vec_pretty(m)?).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await?;
    }
    tokio::fs::rename(&tmp, &app.cfg.tokens_file).await?; // атомарная замена
    Ok(())
}

// ---------- вызовы Discord ----------

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    refresh_token: String,
}

async fn token_request(app: &App, form: &[(&str, &str)]) -> Result<TokenResp> {
    let r = app
        .http
        .post(format!("{}/oauth2/token", app.cfg.api))
        .basic_auth(&app.cfg.app_id, Some(&app.cfg.secret))
        .form(form)
        .send()
        .await?;
    let st = r.status();
    if !st.is_success() {
        bail!("oauth2/token: {st} {}", r.text().await.unwrap_or_default());
    }
    Ok(r.json().await?)
}

async fn push_role_connection(app: &App, access: &str, username: &str, s: &Score) -> Result<()> {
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
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
            attempt += 1;
            continue;
        }
        bail!("role-connection: {st} {}", r.text().await.unwrap_or_default());
    }
}

// ---------- HTTP-обработчики ----------

fn rand_state() -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut b = [0u8; 24];
    rand::rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

async fn linked_role(State(app): State<Arc<App>>) -> impl IntoResponse {
    let state = rand_state();
    {
        let mut st = app.states.lock().await;
        st.retain(|_, t| t.elapsed() < Duration::from_secs(600));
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
    let mut h = HeaderMap::new();
    h.insert(header::SET_COOKIE, format!("lr_state={state}; HttpOnly; SameSite=Lax; Max-Age=600; Path=/").parse().unwrap());
    (h, Redirect::to(&url))
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Deserialize)]
struct CbQ {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<CbQ>) -> impl IntoResponse {
    match handle_callback(&app, &headers, q).await {
        Ok(msg) => (StatusCode::OK, msg),
        Err(e) => {
            warn!("callback: {e:#}");
            (StatusCode::BAD_REQUEST, "Не получилось связать аккаунт. Попробуй ещё раз из Discord.".to_string())
        }
    }
}

async fn handle_callback(app: &App, headers: &HeaderMap, q: CbQ) -> Result<String> {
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
    // identify: узнаём, чьи это очки. Берём id только отсюда, никогда из параметров запроса.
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
    let s = score_of(&app.cfg, &id).await?;
    push_role_connection(app, &tok.access_token, &name, &s).await?;
    let mut t = load_tokens(&app.cfg).await;
    t.insert(id.clone(), Stored { refresh_token: tok.refresh_token, username: name.clone() });
    save_tokens(app, &t).await?;
    info!(user = %id, points = s.points, rank = s.rank, "роль-связь записана");
    Ok(format!("Готово, {name}: {} очков, место {}. Можно вернуться в Discord.", s.points, s.rank))
}

// ---------- подкоманды ----------

async fn register(app: &App) -> Result<()> {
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
    let n = serde_json::from_str::<serde_json::Value>(&body)?.as_array().map_or(0, |a| a.len());
    info!("схема загружена: {n} полей");
    Ok(())
}

async fn sync(app: &App) -> Result<()> {
    let mut t = load_tokens(&app.cfg).await;
    let ids: Vec<String> = t.keys().cloned().collect();
    for id in ids {
        let st = t[&id].clone();
        // refresh token одноразовый по смыслу: Discord выдаёт новый, старый надо заменить
        let tok = match token_request(app, &[("grant_type", "refresh_token"), ("refresh_token", &st.refresh_token)]).await {
            Ok(t) => t,
            Err(e) => {
                warn!(user = %id, "refresh не удался, пользователь отозвал доступ? {e:#}");
                t.remove(&id);
                continue;
            }
        };
        t.insert(id.clone(), Stored { refresh_token: tok.refresh_token.clone(), username: st.username.clone() });
        save_tokens(app, &t).await?; // сохраняем сразу: потеряем новый токен — потеряем пользователя
        match score_of(&app.cfg, &id).await {
            Ok(s) => match push_role_connection(app, &tok.access_token, &st.username, &s).await {
                Ok(()) => info!(user = %id, points = s.points, rank = s.rank, "обновлено"),
                Err(e) => warn!(user = %id, "{e:#}"),
            },
            Err(e) => warn!(user = %id, "{e:#}"),
        }
        tokio::time::sleep(Duration::from_millis(200)).await; // не упираться в лимиты
    }
    Ok(())
}

// ---------- поддельный Discord ----------

async fn mock() -> Result<()> {
    let state: Arc<Mutex<Value>> = Arc::new(Mutex::new(json!({})));
    let app = Router::new()
        .route("/api/v10/applications/{app}/role-connections/metadata", put(|Json(v): Json<Value>| async move {
            info!(target: "mock", "PUT metadata: {} полей", v.as_array().map_or(0, |a| a.len()));
            if v.as_array().map_or(0, |a| a.len()) > 5 { return (StatusCode::BAD_REQUEST, Json(json!({"message":"max 5"}))); }
            (StatusCode::OK, Json(v))
        }))
        .route("/api/v10/oauth2/token", post(|axum::Form(f): axum::Form<HashMap<String, String>>| async move {
            info!(target: "mock", grant = %f["grant_type"], "token");
            Json(json!({"access_token":"mock-access","refresh_token":format!("mock-refresh-{}", rand_state()),"expires_in":604800}))
        }))
        .route("/api/v10/users/@me", get(|| async { Json(json!({"id":"1001","username":"vadim"})) }))
        .route("/api/v10/users/@me/applications/{app}/role-connection", put({
            let st = state.clone();
            move |Json(v): Json<Value>| async move {
                info!(target: "mock", "PUT role-connection: {v}");
                *st.lock().await = v.clone();
                Json(v)
            }
        }))
        // /authorize в настоящем Discord показывает окно согласия; тут сразу возвращаем code
        .route("/oauth2/authorize", get(|Query(q): Query<HashMap<String, String>>| async move {
            Redirect::to(&format!("{}?code=mock-code&state={}", q["redirect_uri"], q["state"]))
        }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:9999").await?;
    info!(target: "mock", "mock Discord на 127.0.0.1:9999");
    axum::serve(l, app).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_ansi(false).with_env_filter(var_or("RUST_LOG", "info")).with_target(true).init();
    let cmd = env::args().nth(1).unwrap_or_default();
    if cmd == "mock" {
        return mock().await;
    }
    let cfg = Cfg::load()?;
    let listen = var_or("LISTEN_ADDR", "127.0.0.1:8787");
    let app = Arc::new(App { cfg, http: reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?, states: Mutex::new(HashMap::new()), file_lock: Mutex::new(()) });
    match cmd.as_str() {
        "register" => register(&app).await,
        "sync" => sync(&app).await,
        "serve" => {
            let r = Router::new().route("/linked-role", get(linked_role)).route("/callback", get(callback)).with_state(app);
            let l = tokio::net::TcpListener::bind(&listen).await?;
            info!("слушаю {listen}");
            axum::serve(l, r).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
            Ok(())
        }
        _ => bail!("использование: linked-roles-example register|serve|sync|mock"),
    }
}

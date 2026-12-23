//! Пример: подкоманды register | serve | sync | mock. Очки и токены в JSON-файлах.
//!   register — загрузить схему метаданных (до 5 полей)
//!   serve    — OAuth2-сервер: /linked-role, /callback
//!   sync     — перезаписать очки всем, чей refresh token сохранён
//!   mock     — поддельный Discord для проверки без ключей

use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    extract::Query,
    http::StatusCode,
    response::Redirect,
    routing::{get, post, put},
};
use linked_roles_example::{App, Backend, Cfg, Score, Stored, rand_state};
use serde_json::{Value, json};
use std::{collections::HashMap, env, path::PathBuf, sync::Arc};
use tokio::sync::Mutex;
use tracing::info;

fn var(k: &str) -> Result<String> {
    env::var(k).with_context(|| format!("не задана переменная {k}"))
}
fn var_or(k: &str, d: &str) -> String {
    env::var(k).unwrap_or_else(|_| d.to_string())
}

struct FileBackend {
    tokens_file: PathBuf,
    scores_file: PathBuf,
    lock: Mutex<()>,
}

impl FileBackend {
    async fn read_tokens(&self) -> HashMap<String, Stored> {
        tokio::fs::read_to_string(&self.tokens_file).await.ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    async fn write_tokens(&self, m: &HashMap<String, Stored>) -> Result<()> {
        let tmp = self.tokens_file.with_extension("tmp");
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(m)?).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await?;
        }
        tokio::fs::rename(&tmp, &self.tokens_file).await?; // атомарная замена
        Ok(())
    }
}

impl Backend for FileBackend {
    async fn score(&self, user_id: &str) -> Result<Option<Score>> {
        let raw = tokio::fs::read_to_string(&self.scores_file).await.context("scores file")?;
        let mut m: HashMap<String, Score> = serde_json::from_str(&raw)?;
        Ok(m.remove(user_id))
    }
    async fn tokens(&self) -> Result<HashMap<String, Stored>> {
        Ok(self.read_tokens().await)
    }
    async fn put_token(&self, user_id: &str, t: Stored) -> Result<()> {
        let _g = self.lock.lock().await;
        let mut m = self.read_tokens().await;
        m.insert(user_id.to_string(), t);
        self.write_tokens(&m).await
    }
    async fn delete_token(&self, user_id: &str) -> Result<()> {
        let _g = self.lock.lock().await;
        let mut m = self.read_tokens().await;
        m.remove(user_id);
        self.write_tokens(&m).await
    }
}

async fn mock() -> Result<()> {
    let app = Router::new()
        .route(
            "/api/v10/applications/{app}/role-connections/metadata",
            put(|Json(v): Json<Value>| async move {
                info!(target: "mock", "PUT metadata: {} полей", v.as_array().map_or(0, |a| a.len()));
                if v.as_array().map_or(0, |a| a.len()) > 5 {
                    return (StatusCode::BAD_REQUEST, Json(json!({"message":"max 5"})));
                }
                (StatusCode::OK, Json(v))
            }),
        )
        .route(
            "/api/v10/oauth2/token",
            post(|axum::Form(f): axum::Form<HashMap<String, String>>| async move {
                info!(target: "mock", grant = %f["grant_type"], "token");
                Json(json!({"access_token":"mock-access","refresh_token":format!("mock-refresh-{}", rand_state()),"expires_in":604800}))
            }),
        )
        .route("/api/v10/users/@me", get(|| async { Json(json!({"id":"1001","username":"vadim"})) }))
        .route(
            "/api/v10/users/@me/applications/{app}/role-connection",
            put(|Json(v): Json<Value>| async move {
                info!(target: "mock", "PUT role-connection: {v}");
                Json(v)
            }),
        )
        // В настоящем Discord тут окно согласия; в моке сразу возвращаем code
        .route(
            "/oauth2/authorize",
            get(|Query(q): Query<HashMap<String, String>>| async move { Redirect::to(&format!("{}?code=mock-code&state={}", q["redirect_uri"], q["state"])) }),
        );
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
    let cfg = Cfg {
        app_id: var("DISCORD_APPLICATION_ID")?,
        secret: var("DISCORD_CLIENT_SECRET")?,
        bot_token: var("DISCORD_BOT_TOKEN")?,
        base_url: var_or("PUBLIC_BASE_URL", "http://localhost:8787"),
        api: var_or("DISCORD_API_BASE", "https://discord.com/api/v10"),
        authorize: var_or("DISCORD_AUTHORIZE_URL", "https://discord.com/oauth2/authorize"),
    };
    let backend = FileBackend { tokens_file: var_or("TOKENS_FILE", "tokens.json").into(), scores_file: var_or("SCORES_FILE", "scores.json").into(), lock: Mutex::new(()) };
    let app = App::new(cfg, backend)?;
    match cmd.as_str() {
        "register" => {
            let n = linked_roles_example::register(&app).await?;
            info!("схема загружена: {n} полей");
            Ok(())
        }
        "sync" => linked_roles_example::sync(&app).await,
        "serve" => {
            let listen = var_or("LISTEN_ADDR", "127.0.0.1:8787");
            let l = tokio::net::TcpListener::bind(&listen).await?;
            info!("слушаю {listen}");
            axum::serve(l, linked_roles_example::router(Arc::clone(&app))).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
            Ok(())
        }
        _ => bail!("использование: linked-roles-example register|serve|sync|mock"),
    }
}

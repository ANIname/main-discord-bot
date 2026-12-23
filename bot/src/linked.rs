//! Linked Roles: адаптер между `linked_roles_example` и SQLite бота. Включается, когда задан `lr_client_secret`.

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Result, anyhow};
use linked_roles_example::{App, Backend, Cfg, Score, Stored};

use crate::db::Store;

pub struct SqlBackend {
    pub store: Store,
    pub top_n: i64,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Backend for SqlBackend {
    async fn score(&self, user_id: &str) -> Result<Option<Score>> {
        let id: u64 = user_id.parse().map_err(|_| anyhow!("плохой id"))?;
        Ok(self.store.lr_score(id, self.top_n))
    }
    async fn tokens(&self) -> Result<HashMap<String, Stored>> {
        Ok(self.store.lr_tokens().into_iter().map(|(id, refresh_token, username)| (id.to_string(), Stored { refresh_token, username })).collect())
    }
    async fn put_token(&self, user_id: &str, t: Stored) -> Result<()> {
        let id: u64 = user_id.parse().map_err(|_| anyhow!("плохой id"))?;
        if self.store.lr_put_token(id, &t.refresh_token, &t.username, now()) { Ok(()) } else { Err(anyhow!("не записался токен")) }
    }
    async fn delete_token(&self, user_id: &str) -> Result<()> {
        if let Ok(id) = user_id.parse::<u64>() {
            self.store.lr_delete_token(id);
        }
        Ok(())
    }
}

pub struct LrConfig {
    pub app_id: String,
    pub secret: String,
    pub bot_token: String,
    pub public_url: String,
    pub listen: String,
    pub top_n: i64,
}

/// Регистрирует схему, поднимает веб-вход и раз в 10 минут перепушивает очки. Не возвращает, пока работает бот.
pub async fn run(c: LrConfig, store: Store) {
    let cfg = Cfg {
        app_id: c.app_id,
        secret: c.secret,
        bot_token: c.bot_token,
        base_url: c.public_url.trim_end_matches('/').to_owned(),
        api: "https://discord.com/api/v10".into(),
        authorize: "https://discord.com/oauth2/authorize".into(),
    };
    let app = match App::new(cfg, SqlBackend { store, top_n: c.top_n }) {
        Ok(a) => a,
        Err(e) => return tracing::error!("linked roles: {e:#}"),
    };
    match linked_roles_example::register(&app).await {
        Ok(n) => tracing::info!("linked roles: схема загружена ({n} полей)"),
        Err(e) => tracing::warn!("linked roles: схема не загружена: {e:#}"),
    }
    let a2 = Arc::clone(&app);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(600)).await;
            if let Err(e) = linked_roles_example::sync(&a2).await {
                tracing::warn!("linked roles sync: {e:#}");
            }
        }
    });
    match tokio::net::TcpListener::bind(&c.listen).await {
        Ok(l) => {
            tracing::info!("linked roles: веб-вход на {}", c.listen);
            if let Err(e) = axum::serve(l, linked_roles_example::router(app)).await {
                tracing::warn!("linked roles: сервер остановился: {e}");
            }
        }
        Err(e) => tracing::error!("linked roles: не занять {}: {e}", c.listen),
    }
}

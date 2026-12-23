//! Живой режим: REST Discord v10 через reqwest. Не проверено на настоящем сервере (нужен токен).

use crate::exec::{Op, Reply, Transport};
use crate::plan::{RoleId, UserId};
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;

const BASE: &str = "https://discord.com/api/v10";

pub struct Rest {
    http: reqwest::Client,
    token: String,
    pub guild: u64,
}

#[derive(Deserialize)]
struct Member {
    user: MemberUser,
    roles: Vec<String>,
}
#[derive(Deserialize)]
struct MemberUser {
    id: String,
    #[serde(default)]
    bot: bool,
}
#[derive(Deserialize)]
struct RateBody {
    retry_after: f64,
    #[serde(default)]
    global: bool,
}

impl Rest {
    pub fn new(token: String, guild: u64) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("DiscordBot (https://github.com/ANIname/main-discord-bot, 0.1) rank-manager")
            .timeout(Duration::from_secs(15))
            .build()
            .expect("http client");
        Self { http, token, guild }
    }

    /// Все участники (не боты) с их ролями. Нужен привилегированный интент Server Members
    /// в настройках приложения, иначе вернётся 403.
    pub async fn list_members(&self) -> Result<HashMap<UserId, Vec<RoleId>>, String> {
        let mut out = HashMap::new();
        let mut after = 0u64;
        loop {
            let url = format!("{BASE}/guilds/{}/members?limit=1000&after={after}", self.guild);
            let r = self
                .http
                .get(url)
                .header("Authorization", format!("Bot {}", self.token))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !r.status().is_success() {
                return Err(format!("GET members: {}", r.status()));
            }
            let page: Vec<Member> = r.json().await.map_err(|e| e.to_string())?;
            let n = page.len();
            for m in page {
                let id: u64 = m.user.id.parse().map_err(|_| "bad id")?;
                after = after.max(id);
                if !m.user.bot {
                    out.insert(id, m.roles.iter().filter_map(|r| r.parse().ok()).collect());
                }
            }
            if n < 1000 {
                return Ok(out);
            }
        }
    }
}

fn secs(h: &reqwest::header::HeaderMap, name: &str) -> Option<Duration> {
    h.get(name)?.to_str().ok()?.parse::<f64>().ok().map(Duration::from_secs_f64)
}

impl Transport for Rest {
    async fn send(&self, op: &Op) -> Result<Reply, String> {
        let g = self.guild;
        let auth = format!("Bot {}", self.token);
        let reason = "rank-manager sync";
        let req = match op {
            Op::Add { user, role } => self
                .http
                .put(format!("{BASE}/guilds/{g}/members/{user}/roles/{role}"))
                .header("Content-Length", "0"),
            Op::Remove { user, role } => self.http.delete(format!("{BASE}/guilds/{g}/members/{user}/roles/{role}")),
            Op::Set { user, roles } => {
                let ids: Vec<String> = roles.iter().map(u64::to_string).collect();
                self.http
                    .patch(format!("{BASE}/guilds/{g}/members/{user}"))
                    .json(&serde_json::json!({ "roles": ids }))
            }
        };
        let resp = req
            .header("Authorization", auth)
            .header("X-Audit-Log-Reason", reason)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let h = resp.headers().clone();
        let status = resp.status().as_u16();
        let mut r = Reply {
            status,
            bucket: h.get("x-ratelimit-bucket").and_then(|v| v.to_str().ok()).map(str::to_owned),
            remaining: h.get("x-ratelimit-remaining").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()),
            reset_after: secs(&h, "x-ratelimit-reset-after"),
            retry_after: secs(&h, "retry-after"),
            global: h.get("x-ratelimit-global").is_some(),
        };
        if status == 429
            && let Ok(b) = resp.json::<RateBody>().await
        {
            r.retry_after = Some(Duration::from_secs_f64(b.retry_after));
            r.global |= b.global;
        }
        Ok(r)
    }
}

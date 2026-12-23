//! Рабочий бот: минимальный шлюз Discord (без библиотеки) + REST. Запуск:
//!   DISCORD_TOKEN=… [GUILD_ID=…] cargo run --release --bin bot
//! Токен берётся только из окружения. В репозиторий ничего секретного не кладём.
use components_example::handlers::{route, Ctx, Side};
use components_example::{luck::StaticHaiku, screens, ui};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const API: &str = "https://discord.com/api/v10";
// GUILDS (1<<0) + GUILD_MESSAGE_POLLS (1<<24). Привилегированные интенты не нужны вообще.
const INTENTS: u64 = 1 | (1 << 24);

struct Rest {
    http: reqwest::Client,
    token: String,
}

impl Rest {
    /// Один повтор на 429 с `retry_after`. В боевой версии: корзины лимитов по `X-RateLimit-Bucket`
    /// и общая очередь на весь флот ботов (глобальный лимит 50 запросов/с на токен).
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        auth: bool,
    ) -> Result<Value, String> {
        for attempt in 0..2 {
            let mut r = self.http.request(method.clone(), format!("{API}{path}"));
            if auth {
                r = r.header("Authorization", format!("Bot {}", self.token));
            }
            if let Some(b) = body {
                r = r.json(b);
            }
            let resp = r.send().await.map_err(|e| e.to_string())?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status.as_u16() == 429 && attempt == 0 {
                let wait = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| v["retry_after"].as_f64())
                    .unwrap_or(1.0);
                tokio::time::sleep(Duration::from_secs_f64(wait.min(10.0))).await;
                continue;
            }
            if !status.is_success() {
                return Err(format!("{method} {path} → {status}: {text}"));
            }
            return Ok(serde_json::from_str(&text).unwrap_or(Value::Null));
        }
        Err("429 дважды".into())
    }
}

fn commands() -> Value {
    json!([
        {"name": "luck", "description": "Игра «Удача»: профиль и спины", "type": 1},
        {"name": "top", "description": "Рейтинг игроков", "type": 1},
        {"name": "rules", "description": "Правила на трёх языках", "type": 1},
        {"name": "showcase", "description": "Витрина всех компонентов V2", "type": 1},
        {"name": "poll", "description": "Опрос с кнопкой «закрыть»", "type": 1},
        {"name": "rps", "description": "Камень-ножницы-бумага", "type": 1,
         "options": [{"type": 6, "name": "user", "description": "Соперник", "required": true}]},
        {"name": "purge", "description": "Удалить сообщения (пробный запуск)", "type": 1,
         "default_member_permissions": "8192",
         "options": [{"type": 4, "name": "count", "description": "2–100", "min_value": 2, "max_value": 100, "required": true}]}
    ])
}

#[tokio::main]
async fn main() {
    let token = std::env::var("DISCORD_TOKEN").expect("задайте DISCORD_TOKEN в окружении");
    let rest = Arc::new(Rest {
        http: reqwest::Client::new(),
        token: token.clone(),
    });
    let ctx = Arc::new(Ctx::new(Box::new(StaticHaiku)));
    loop {
        if let Err(e) = session(&token, rest.clone(), ctx.clone()).await {
            eprintln!("шлюз: {e}; переподключение через 5 с");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Одна сессия шлюза. Resume не реализован нарочно: для примера проще переподключаться заново.
async fn session(token: &str, rest: Arc<Rest>, ctx: Arc<Ctx>) -> Result<(), String> {
    let (ws, _) = tokio_tungstenite::connect_async("wss://gateway.discord.gg/?v=10&encoding=json")
        .await
        .map_err(|e| e.to_string())?;
    let (mut tx, mut rx) = ws.split();
    let mut seq: Option<u64> = None;
    let mut beat = tokio::time::interval(Duration::from_secs(40));
    let mut identified = false;
    loop {
        tokio::select! {
            _ = beat.tick(), if identified => {
                tx.send(Message::text(json!({"op": 1, "d": seq}).to_string())).await.map_err(|e| e.to_string())?;
            }
            msg = rx.next() => {
                let Some(msg) = msg else { return Err("соединение закрыто".into()) };
                let Message::Text(t) = msg.map_err(|e| e.to_string())? else { continue };
                let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
                if let Some(s) = v["s"].as_u64() { seq = Some(s); }
                match v["op"].as_u64() {
                    Some(10) => {
                        let ms = v["d"]["heartbeat_interval"].as_u64().unwrap_or(41_250);
                        beat = tokio::time::interval(Duration::from_millis(ms));
                        let id = json!({"op": 2, "d": {"token": token, "intents": INTENTS,
                            "properties": {"os": "linux", "browser": "components-example", "device": "components-example"}}});
                        tx.send(Message::text(id.to_string())).await.map_err(|e| e.to_string())?;
                        identified = true;
                    }
                    Some(7) | Some(9) => return Err("шлюз просит переподключиться".into()),
                    Some(0) => dispatch(&v, &rest, &ctx).await,
                    _ => {}
                }
            }
        }
    }
}

async fn dispatch(v: &Value, rest: &Arc<Rest>, ctx: &Arc<Ctx>) {
    match v["t"].as_str() {
        Some("READY") => {
            let app = v["d"]["application"]["id"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let path = match std::env::var("GUILD_ID") {
                Ok(g) => format!("/applications/{app}/guilds/{g}/commands"),
                Err(_) => format!("/applications/{app}/commands"),
            };
            // PUT перезаписывает весь список: ровно то, что нужно, но осторожно с глобальными командами.
            match rest
                .call(reqwest::Method::PUT, &path, Some(&commands()), true)
                .await
            {
                Ok(_) => println!("команды зарегистрированы"),
                Err(e) => eprintln!("{e}"),
            }
        }
        Some("INTERACTION_CREATE") => {
            let (rest, ctx, ix) = (rest.clone(), ctx.clone(), v["d"].clone());
            // На ответ три секунды: каждое взаимодействие в своей задаче, чтобы шлюз не ждал.
            tokio::spawn(async move { handle(&rest, &ctx, ix).await });
        }
        Some("MESSAGE_POLL_VOTE_ADD") | Some("MESSAGE_POLL_VOTE_REMOVE") => {
            // Тут можно начислять очки за участие; в примере только лог (без id пользователя в открытом виде).
            println!(
                "{}: ответ {} в опросе {}",
                v["t"], v["d"]["answer_id"], v["d"]["message_id"]
            );
        }
        _ => {}
    }
}

async fn handle(rest: &Rest, ctx: &Ctx, ix: Value) {
    let out = {
        let mut rng = rand::thread_rng();
        route(ctx, &ix, &mut rng)
    };
    let (iid, itoken) = (
        ix["id"].as_str().unwrap_or(""),
        ix["token"].as_str().unwrap_or(""),
    );
    if let Err(e) = rest
        .call(
            reqwest::Method::POST,
            &format!("/interactions/{iid}/{itoken}/callback"),
            Some(&out.callback),
            false,
        )
        .await
    {
        eprintln!("ответ на взаимодействие: {e}");
        return;
    }
    for side in out.sides {
        let r = match side {
            Side::CreatePoll {
                channel_id,
                body,
                owner,
            } => {
                match rest
                    .call(
                        reqwest::Method::POST,
                        &format!("/channels/{channel_id}/messages"),
                        Some(&body),
                        true,
                    )
                    .await
                {
                    Ok(m) => {
                        let pid = m["id"].as_str().unwrap_or("").to_string();
                        let card = ui::v2_data(screens::poll_followup(owner, &pid), false);
                        rest.call(
                            reqwest::Method::POST,
                            &format!("/channels/{channel_id}/messages"),
                            Some(&card),
                            true,
                        )
                        .await
                    }
                    Err(e) => Err(e),
                }
            }
            Side::ExpirePoll {
                channel_id,
                message_id,
            } => {
                rest.call(
                    reqwest::Method::POST,
                    &format!("/channels/{channel_id}/polls/{message_id}/expire"),
                    None,
                    true,
                )
                .await
            }
        };
        if let Err(e) = r {
            eprintln!("побочное действие: {e}");
        }
    }
}

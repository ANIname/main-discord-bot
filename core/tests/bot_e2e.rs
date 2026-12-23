//! Сквозная проверка: поддельный шлюз присылает INTERACTION_CREATE, `Bot::run` доводит его до
//! хендлера и отправляет ответ в поддельный REST; при READY регистрируются команды (один раз).
mod common;
use common::*;
use discord_core::{Bot, Ctx, HandlerResult, Message, Router, Token};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message as Ws;

async fn pong(ctx: Ctx) -> HandlerResult {
    ctx.reply(Message::text("понг")).await?;
    Ok(())
}

#[tokio::test]
async fn bot_routes_interaction_and_syncs_commands_once() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}", listener.local_addr().unwrap());
    let url2 = ws_url.clone();
    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(sock).await.unwrap();
        ws.send(Ws::text(json!({"op": 10, "d": {"heartbeat_interval": 30000}}).to_string())).await.unwrap();
        let _identify = ws.next().await.unwrap().unwrap();
        let ready = json!({"op": 0, "s": 1, "t": "READY", "d": {"session_id": "s", "resume_gateway_url": url2, "user": {"id": "1", "username": "bot"}, "application": {"id": "2"}}});
        ws.send(Ws::text(ready.to_string())).await.unwrap();
        let i = json!({"op": 0, "s": 2, "t": "INTERACTION_CREATE", "d": {"id": "77", "application_id": "2", "type": 2, "token": "tk", "data": {"name": "ping", "type": 1}}});
        ws.send(Ws::text(i.to_string())).await.unwrap();
        while ws.next().await.is_some() {}
    });
    let http = MockHttp::start(vec![], Resp::ok("[]")).await;
    let dir = std::env::temp_dir().join(format!("core-e2e-{}", std::process::id()));
    let state = dir.join("cmds.hash");
    let _ = std::fs::remove_dir_all(&dir);

    let bot = Bot::builder(Token::new("t"))
        .router(Router::new().command("ping", pong))
        .sync_commands(json!([{"name": "ping", "description": "p"}]), None, &state)
        .rest(test_rest(&http.base))
        .gateway_url(ws_url)
        .identify_spacing(Duration::from_millis(1))
        .build()
        .unwrap();
    let task = tokio::spawn(bot.run());

    let mut seen = vec![];
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        seen = http.recorded();
        if seen.iter().any(|r| r.path.ends_with("/callback")) && seen.iter().any(|r| r.method == "PUT") {
            break;
        }
    }
    task.abort();
    let cb = seen.iter().find(|r| r.path == "/interactions/77/tk/callback").expect("нет ответа на взаимодействие");
    assert_eq!(cb.body["data"]["content"], "понг");
    let put = seen.iter().find(|r| r.method == "PUT").expect("команды не зарегистрированы");
    assert_eq!(put.path, "/applications/2/commands");
    assert!(state.exists(), "хэш команд должен быть записан");

    // второй вызов с теми же командами не должен ходить в Discord
    let rest = test_rest(&http.base);
    let r = discord_core::commands::sync(&rest, discord_core::Id(2), None, &json!([{"name": "ping", "description": "p"}]), &state).await.unwrap();
    assert_eq!(r, discord_core::commands::SyncResult::Unchanged);
    let _ = std::fs::remove_dir_all(&dir);
}

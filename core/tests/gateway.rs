//! Весь жизненный цикл шлюза против поддельного сервера:
//! Identify → READY → событие → закрытие 4000 → Resume → RESUMED → invalid session (не resumable) →
//! новый Identify → нет ACK (зомби) → Resume → закрытие 4014 → Fatal.
use discord_core::gateway::{self, GatewayConfig, GatewayEvent, IdentifyGate};
use discord_core::{Intents, Token};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

type Frames = Arc<Mutex<Vec<(usize, Value)>>>;

async fn recv_json<S>(ws: &mut S) -> Option<Value>
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        match ws.next().await? {
            Ok(Message::Text(t)) => return serde_json::from_str(&t).ok(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => continue,
        }
    }
}

async fn serve(listener: TcpListener, frames: Frames, addr: String) {
    let mut conn = 0usize;
    loop {
        let Ok((sock, _)) = listener.accept().await else { return };
        let Ok(mut ws) = accept_async(sock).await else { continue };
        let n = conn;
        conn += 1;
        let frames = frames.clone();
        let addr = addr.clone();
        tokio::spawn(async move {
            ws.send(Message::text(json!({"op": 10, "d": {"heartbeat_interval": 100}}).to_string())).await.unwrap();
            let first = recv_json(&mut ws).await.unwrap();
            frames.lock().unwrap().push((n, first.clone()));
            let ready = |s: u64| json!({"op": 0, "s": s, "t": "READY", "d": {"session_id": "sess1", "resume_gateway_url": addr, "user": {"id": "1", "username": "bot"}, "application": {"id": "2"}}});
            match n {
                0 => {
                    ws.send(Message::text(ready(1).to_string())).await.unwrap();
                    ws.send(Message::text(json!({"op": 0, "s": 2, "t": "GUILD_CREATE", "d": {"id": "9"}}).to_string())).await.unwrap();
                    // ответим на один heartbeat и закроем с 4000 (можно продолжить)
                    let hb = recv_json(&mut ws).await.unwrap();
                    assert_eq!(hb["op"], 1);
                    assert!(hb["d"].as_u64().unwrap() >= 1, "heartbeat должен нести seq");
                    ws.send(Message::text(json!({"op": 11}).to_string())).await.unwrap();
                    ws.send(Message::Close(Some(CloseFrame { code: CloseCode::Library(4000), reason: "x".into() }))).await.unwrap();
                }
                1 => {
                    assert_eq!(first["op"], 6, "после 4000 ждём Resume");
                    ws.send(Message::text(json!({"op": 0, "s": 3, "t": "RESUMED", "d": {}}).to_string())).await.unwrap();
                    ws.send(Message::text(json!({"op": 9, "d": false}).to_string())).await.unwrap();
                }
                2 => {
                    assert_eq!(first["op"], 2, "после invalid session (false) — новый Identify");
                    ws.send(Message::text(ready(1).to_string())).await.unwrap();
                    // heartbeat'ы не подтверждаем: клиент должен признать соединение зомби
                    while recv_json(&mut ws).await.is_some() {}
                }
                3 => {
                    assert_eq!(first["op"], 6, "после зомби — Resume");
                    ws.send(Message::text(json!({"op": 0, "s": 2, "t": "RESUMED", "d": {}}).to_string())).await.unwrap();
                    ws.send(Message::Close(Some(CloseFrame { code: CloseCode::Library(4014), reason: "intents".into() }))).await.unwrap();
                }
                _ => {}
            }
            // держим сокет открытым, пока клиент не закроет
            while recv_json(&mut ws).await.is_some() {}
        });
    }
}

#[tokio::test]
async fn full_lifecycle_identify_resume_invalid_session_zombie_fatal() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("ws://{}", listener.local_addr().unwrap());
    let frames: Frames = Arc::default();
    tokio::spawn(serve(listener, frames.clone(), addr.clone()));

    let mut cfg = GatewayConfig::new(Token::new("secret-token"), Intents::minimal());
    cfg.url = addr;
    cfg.reconnect_base = Duration::from_millis(20);
    cfg.reconnect_max = Duration::from_millis(100);
    cfg.identify_gate = IdentifyGate::new(1, Duration::from_millis(1));
    let (tx, mut rx) = mpsc::channel(64);
    let handle = gateway::spawn(cfg, tx);

    let mut seen = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some((_, ev)) = rx.recv().await {
            let label = match &ev {
                GatewayEvent::Ready(r) => format!("ready:{}", r.application.id),
                GatewayEvent::Resumed => "resumed".to_string(),
                GatewayEvent::Dispatch { name, .. } => format!("dispatch:{name}"),
                GatewayEvent::Disconnected { code, resumable } => format!("disc:{code:?}:{resumable}"),
                GatewayEvent::Fatal(e) => format!("fatal:{e}"),
            };
            let fatal = matches!(ev, GatewayEvent::Fatal(_));
            seen.push(label);
            if fatal {
                break;
            }
        }
    })
    .await;
    assert!(result.is_ok(), "не дождались Fatal, события: {seen:#?}");

    assert_eq!(seen[0], "ready:2");
    assert_eq!(seen[1], "dispatch:GUILD_CREATE");
    assert_eq!(seen[2], "disc:Some(4000):true");
    assert_eq!(seen[3], "resumed");
    assert!(seen.iter().any(|s| s == "disc:None:false"), "invalid session должен дать non-resumable: {seen:#?}");
    assert_eq!(seen.iter().filter(|s| s.starts_with("ready")).count(), 2);
    assert!(seen.last().unwrap().starts_with("fatal:gateway fatal close 4014"), "{seen:#?}");

    let frames = frames.lock().unwrap();
    let identify = &frames[0].1;
    assert_eq!(identify["op"], 2);
    assert_eq!(identify["d"]["intents"], 1, "по умолчанию только GUILDS");
    assert_eq!(identify["d"]["shard"], json!([0, 1]));
    assert_eq!(identify["d"]["token"], "secret-token");
    let resume = &frames.iter().find(|(c, _)| *c == 1).unwrap().1;
    assert_eq!(resume["d"]["session_id"], "sess1");
    assert_eq!(resume["d"]["seq"], 2);
    handle.shutdown();
}

#[tokio::test]
async fn manual_send_rejects_reserved_opcodes() {
    let (tx, _rx) = mpsc::channel(4);
    let mut cfg = GatewayConfig::new(Token::new("t"), Intents::minimal());
    cfg.url = "ws://127.0.0.1:1".into(); // недоступно: нас интересует только проверка op
    let h = gateway::spawn(cfg, tx);
    assert!(h.send(json!({"op": 2, "d": {}})).await.is_err());
    assert!(h.send(json!({"op": 1, "d": null})).await.is_err());
    assert!(h.send(json!({"op": 4, "d": {"guild_id": "1", "channel_id": null, "self_mute": false, "self_deaf": true}})).await.is_ok());
    h.shutdown();
}

#[test]
fn token_never_appears_in_debug() {
    let t = Token::new("super-secret");
    assert!(!format!("{t:?}").contains("super-secret"));
}

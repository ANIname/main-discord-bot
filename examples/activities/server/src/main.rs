//! Серверная часть примера Discord Activity.
//!
//! Что делает:
//! 1. `POST /api/token`: меняет OAuth-код из SDK на access_token (секрет приложения живёт только здесь).
//! 2. `GET /ws`: WebSocket-комната на один `instance_id` активности. Участники видят друг друга
//!    и общий счётчик «тычков». Это пример взаимодействия людей внутри одной активности.
//! 3. Раздаёт собранный клиент (`STATIC_DIR`).
//!
//! Секреты читаются только из окружения, в логи не попадают.

use std::{collections::HashMap, env, net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, Mutex};
use tower_http::services::{ServeDir, ServeFile};

const DISCORD_API: &str = "https://discord.com/api";
const MAX_ROOMS: usize = 200;
const MAX_NAME_LEN: usize = 32;

struct Config {
    client_id: String,
    client_secret: String,
    bot_token: Option<String>,
}

/// Комната = один запущенный экземпляр активности (instance_id).
struct Room {
    tx: broadcast::Sender<String>,
    state: Mutex<RoomState>,
}

#[derive(Default)]
struct RoomState {
    /// user_id -> участник
    players: HashMap<String, Player>,
}

#[derive(Clone, Serialize)]
struct Player {
    id: String,
    name: String,
    pokes: u32,
}

struct AppState {
    cfg: Config,
    http: reqwest::Client,
    rooms: Mutex<HashMap<String, Arc<Room>>>,
}

#[derive(Deserialize)]
struct TokenReq {
    code: String,
}

#[derive(Deserialize)]
struct DiscordToken {
    access_token: String,
}

#[derive(Deserialize)]
struct DiscordUser {
    id: String,
    username: String,
    global_name: Option<String>,
}

#[derive(Deserialize)]
struct WsQuery {
    instance_id: String,
}

/// Первое сообщение клиента: access_token, полученный после authenticate.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    Hello { access_token: String },
    Poke,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    let cfg = Config {
        client_id: env::var("DISCORD_CLIENT_ID").expect("DISCORD_CLIENT_ID не задан"),
        client_secret: env::var("DISCORD_CLIENT_SECRET").expect("DISCORD_CLIENT_SECRET не задан"),
        bot_token: env::var("DISCORD_BOT_TOKEN").ok().filter(|s| !s.is_empty()),
    };
    let port: u16 = env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080);
    let static_dir = env::var("STATIC_DIR").unwrap_or_else(|_| "../client/dist".into());

    let state = Arc::new(AppState {
        cfg,
        http: reqwest::Client::new(),
        rooms: Mutex::new(HashMap::new()),
    });

    let index = format!("{static_dir}/index.html");
    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/token", post(token))
        .route("/ws", get(ws_upgrade))
        .fallback_service(ServeDir::new(static_dir).fallback(ServeFile::new(index)))
        .with_state(state);

    // Слушаем только localhost: наружу выставляет cloudflared.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    tracing::info!("слушаю {addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.expect("порт занят");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("сервер упал");
}

/// Обмен кода на токен. Ошибки Discord наружу не пробрасываем (там могут быть детали).
async fn token(
    State(st): State<Arc<AppState>>,
    Json(req): Json<TokenReq>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    if req.code.is_empty() || req.code.len() > 256 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let resp = st
        .http
        .post(format!("{DISCORD_API}/oauth2/token"))
        .form(&[
            ("client_id", st.cfg.client_id.as_str()),
            ("client_secret", st.cfg.client_secret.as_str()),
            ("grant_type", "authorization_code"),
            ("code", req.code.as_str()),
        ])
        .send()
        .await
        .map_err(|e| {
            tracing::warn!("обмен кода: сеть: {e}");
            StatusCode::BAD_GATEWAY
        })?;
    if !resp.status().is_success() {
        tracing::warn!("обмен кода: Discord ответил {}", resp.status());
        return Err(StatusCode::UNAUTHORIZED);
    }
    let t: DiscordToken = resp.json().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    Ok(Json(serde_json::json!({ "access_token": t.access_token })))
}

async fn ws_upgrade(
    State(st): State<Arc<AppState>>,
    Query(q): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Result<axum::response::Response, StatusCode> {
    // instance_id имеет вид i-<launch>-gc-<guild>-<channel>; чужой мусор отсекаем сразу.
    if q.instance_id.len() > 128
        || !q.instance_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    // Если задан токен бота, проверяем, что такой экземпляр реально существует.
    if let Some(bot) = &st.cfg.bot_token {
        let r = st
            .http
            .get(format!(
                "{DISCORD_API}/applications/{}/activity-instances/{}",
                st.cfg.client_id, q.instance_id
            ))
            .header("Authorization", format!("Bot {bot}"))
            .send()
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        if !r.status().is_success() {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    let room = {
        let mut rooms = st.rooms.lock().await;
        if !rooms.contains_key(&q.instance_id) && rooms.len() >= MAX_ROOMS {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        rooms
            .entry(q.instance_id.clone())
            .or_insert_with(|| {
                let (tx, _) = broadcast::channel(64);
                Arc::new(Room { tx, state: Mutex::new(RoomState::default()) })
            })
            .clone()
    };
    let id = q.instance_id;
    Ok(ws.max_message_size(4096).on_upgrade(move |sock| handle_socket(sock, st, room, id)))
}

async fn handle_socket(sock: WebSocket, st: Arc<AppState>, room: Arc<Room>, instance_id: String) {
    let (mut sink, mut stream) = sock.split();

    // 1. Ждём hello с токеном и сами спрашиваем у Discord, кто это (клиенту на слово не верим).
    let user = match tokio::time::timeout(std::time::Duration::from_secs(10), stream.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => match serde_json::from_str::<ClientMsg>(&t) {
            Ok(ClientMsg::Hello { access_token }) => fetch_user(&st, &access_token).await,
            _ => None,
        },
        _ => None,
    };
    let Some(user) = user else {
        let _ = sink.close().await;
        return;
    };
    let name: String = user
        .global_name
        .unwrap_or(user.username)
        .chars()
        .take(MAX_NAME_LEN)
        .collect();
    let uid = user.id;

    {
        let mut s = room.state.lock().await;
        s.players
            .entry(uid.clone())
            .or_insert(Player { id: uid.clone(), name, pokes: 0 });
    }
    let mut rx = room.tx.subscribe();
    broadcast_state(&room).await;

    // 2. Пересылаем клиенту рассылку комнаты.
    let mut send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            if sink.send(Message::Text(msg.into())).await.is_err() {
                break;
            }
        }
    });

    // 3. Читаем команды клиента.
    let room2 = room.clone();
    let uid2 = uid.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            if let Message::Text(t) = msg {
                if let Ok(ClientMsg::Poke) = serde_json::from_str::<ClientMsg>(&t) {
                    if let Some(p) = room2.state.lock().await.players.get_mut(&uid2) {
                        p.pokes = p.pokes.saturating_add(1);
                    }
                    broadcast_state(&room2).await;
                }
            }
        }
    });

    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }

    // 4. Уход: убираем игрока; пустую комнату удаляем.
    room.state.lock().await.players.remove(&uid);
    broadcast_state(&room).await;
    if room.state.lock().await.players.is_empty() {
        let mut rooms = st.rooms.lock().await;
        if let Some(r) = rooms.get(&instance_id) {
            if r.state.lock().await.players.is_empty() {
                rooms.remove(&instance_id);
            }
        }
    }
}

async fn fetch_user(st: &AppState, access_token: &str) -> Option<DiscordUser> {
    let r = st
        .http
        .get(format!("{DISCORD_API}/users/@me"))
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
}

async fn broadcast_state(room: &Room) {
    let mut players: Vec<Player> = room.state.lock().await.players.values().cloned().collect();
    players.sort_by(|a, b| b.pokes.cmp(&a.pokes).then(a.name.cmp(&b.name)));
    let total: u32 = players.iter().map(|p| p.pokes).sum();
    let msg = serde_json::json!({ "type": "state", "players": players, "total": total });
    let _ = room.tx.send(msg.to_string());
}

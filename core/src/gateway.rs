//! Свой шлюз Discord (gateway v10, JSON, без сжатия).
//!
//! Что делает: Hello → Identify/Resume → heartbeat с джиттером и контролем ACK → переподключение
//! с экспоненциальной паузой → ограничение исходящих (120/60 с у Discord, берём 100 и держим запас
//! под heartbeat) → общая очередь Identify (1 на 5 с на корзину `max_concurrency`).
//! Ни одна ошибка сети, разбора или закрытия не роняет задачу: она либо переподключается, либо
//! отдаёт `GatewayEvent::Fatal` и останавливается (неверный токен, запрещённые интенты).
use crate::error::{Error, Result};
use crate::intents::Intents;
use crate::model::Ready;
use crate::token::Token;
use crate::util::{SlidingWindow, rand_f64};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior, sleep, timeout};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tracing::{debug, error, info, warn};

pub const DEFAULT_GATEWAY_URL: &str = "wss://gateway.discord.gg";
const API_QUERY: &str = "/?v=10&encoding=json";
/// Исходящих команд в минуту (лимит Discord 120, остальное — heartbeat и identify).
const OUTBOUND_CAP: usize = 100;
const LATENCY_UNKNOWN: u64 = u64::MAX;

/// Очередь Identify: Discord пускает один Identify на корзину (`shard_id % max_concurrency`) за 5 с.
pub struct IdentifyGate {
    spacing: Duration,
    buckets: Vec<tokio::sync::Mutex<Instant>>,
}

impl IdentifyGate {
    pub fn new(max_concurrency: u32, spacing: Duration) -> Arc<Self> {
        let start = Instant::now().checked_sub(spacing).unwrap_or_else(Instant::now);
        let n = max_concurrency.max(1) as usize;
        Arc::new(Self { spacing, buckets: (0..n).map(|_| tokio::sync::Mutex::new(start)).collect() })
    }

    pub async fn acquire(&self, shard_id: u32) {
        let mut last = self.buckets[shard_id as usize % self.buckets.len()].lock().await;
        let ready_at = *last + self.spacing;
        if ready_at > Instant::now() {
            tokio::time::sleep_until(ready_at).await;
        }
        *last = Instant::now();
    }
}

#[derive(Clone)]
pub struct GatewayConfig {
    pub token: Token,
    pub intents: Intents,
    /// `(номер, всего)`.
    pub shard: (u32, u32),
    /// Базовый адрес шлюза без пути (из `GET /gateway/bot`).
    pub url: String,
    pub identify_gate: Arc<IdentifyGate>,
    /// Начальное присутствие (объект `presence` из Identify), необязательно.
    pub presence: Option<Value>,
    pub connect_timeout: Duration,
    /// Основа паузы переподключения: base * 2^n, максимум `reconnect_max`, плюс джиттер.
    pub reconnect_base: Duration,
    pub reconnect_max: Duration,
}

impl GatewayConfig {
    pub fn new(token: Token, intents: Intents) -> Self {
        Self {
            token,
            intents,
            shard: (0, 1),
            url: DEFAULT_GATEWAY_URL.to_owned(),
            identify_gate: IdentifyGate::new(1, Duration::from_secs(5)),
            presence: None,
            connect_timeout: Duration::from_secs(15),
            reconnect_base: Duration::from_secs(1),
            reconnect_max: Duration::from_secs(60),
        }
    }
}

#[derive(Debug)]
pub enum GatewayEvent {
    Ready(Ready),
    Resumed,
    /// Любое событие шлюза (`t` и `d`), кроме READY и RESUMED.
    Dispatch { name: String, data: Value },
    Disconnected { code: Option<u16>, resumable: bool },
    /// Больше не переподключаемся. Дальше только остановка процесса или исправление настроек.
    Fatal(Error),
}

/// Управление шардом: отправка команд (голосовое состояние, присутствие), задержка, остановка.
#[derive(Clone)]
pub struct GatewayHandle {
    pub shard: u32,
    cmd: mpsc::Sender<Value>,
    latency_ms: Arc<AtomicU64>,
    shutdown: Arc<watch::Sender<bool>>,
}

impl GatewayHandle {
    /// Отправить команду шлюзу. Разрешены op 3 (presence), 4 (voice state), 8 (request guild members):
    /// identify, resume и heartbeat ведёт само ядро.
    pub async fn send(&self, payload: Value) -> Result<()> {
        match payload.get("op").and_then(Value::as_u64) {
            Some(3 | 4 | 8) => {}
            other => return Err(Error::Invalid(format!("op {other:?} нельзя отправлять вручную"))),
        }
        self.cmd.send(payload).await.map_err(|_| Error::Other("шард остановлен".into()))
    }

    /// Задержка по последнему heartbeat-ACK.
    pub fn latency(&self) -> Option<Duration> {
        match self.latency_ms.load(Ordering::Relaxed) {
            LATENCY_UNKNOWN => None,
            ms => Some(Duration::from_millis(ms)),
        }
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown.send(true);
    }
}

#[derive(Deserialize)]
struct Payload {
    op: u8,
    #[serde(default)]
    d: Option<Value>,
    #[serde(default)]
    s: Option<u64>,
    #[serde(default)]
    t: Option<String>,
}

struct Session {
    id: String,
    resume_url: String,
    seq: Option<u64>,
}

enum Outcome {
    Reconnect { resumable: bool, code: Option<u16> },
    Fatal(Error),
    Shutdown,
}

/// Запустить шард. События приходят в `events` как `(номер шарда, событие)`.
pub fn spawn(cfg: GatewayConfig, events: mpsc::Sender<(u32, GatewayEvent)>) -> GatewayHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel(64);
    let (sd_tx, sd_rx) = watch::channel(false);
    let latency = Arc::new(AtomicU64::new(LATENCY_UNKNOWN));
    let handle = GatewayHandle { shard: cfg.shard.0, cmd: cmd_tx, latency_ms: latency.clone(), shutdown: Arc::new(sd_tx) };
    tokio::spawn(run(cfg, events, cmd_rx, sd_rx, latency));
    handle
}

async fn run(
    cfg: GatewayConfig,
    events: mpsc::Sender<(u32, GatewayEvent)>,
    mut cmd_rx: mpsc::Receiver<Value>,
    mut shutdown: watch::Receiver<bool>,
    latency: Arc<AtomicU64>,
) {
    let shard = cfg.shard.0;
    let mut session: Option<Session> = None;
    let mut attempt: u32 = 0;
    loop {
        if *shutdown.borrow() {
            return;
        }
        let outcome = connection(&cfg, &mut session, &events, &mut cmd_rx, &mut shutdown, &latency, &mut attempt).await;
        latency.store(LATENCY_UNKNOWN, Ordering::Relaxed);
        match outcome {
            Outcome::Shutdown => return,
            Outcome::Fatal(e) => {
                error!(shard, error = %e, "шлюз остановлен окончательно");
                let _ = events.send((shard, GatewayEvent::Fatal(e))).await;
                return;
            }
            Outcome::Reconnect { resumable, code } => {
                if !resumable {
                    session = None;
                }
                if events.send((shard, GatewayEvent::Disconnected { code, resumable })).await.is_err() {
                    return;
                }
                let exp = cfg.reconnect_base.saturating_mul(1u32 << attempt.min(6)).min(cfg.reconnect_max);
                let delay = exp.mul_f64(0.5 + rand_f64() / 2.0);
                attempt = attempt.saturating_add(1);
                warn!(shard, ?delay, attempt, resumable, ?code, "переподключаюсь к шлюзу");
                tokio::select! {
                    _ = sleep(delay) => {}
                    _ = shutdown.changed() => return,
                }
            }
        }
    }
}

/// Код закрытия → можно ли продолжить сессию. `Err` — окончательная остановка.
fn classify_close(code: u16) -> std::result::Result<bool, Error> {
    let fatal = |reason: &'static str| Err(Error::GatewayFatal { code, reason });
    match code {
        4004 => fatal("неверный токен"),
        4010 => fatal("неверный shard"),
        4011 => fatal("нужно больше шардов"),
        4012 => fatal("неверная версия API"),
        4013 => fatal("неверные интенты"),
        4014 => fatal("интент не разрешён в Developer Portal (привилегированный)"),
        // Сервер закрыл штатно или сессия умерла: Resume не примут.
        1000 | 1001 | 4001 | 4002 | 4003 | 4005 | 4007 | 4009 => Ok(false),
        _ => Ok(true),
    }
}

#[allow(clippy::too_many_arguments)]
async fn connection(
    cfg: &GatewayConfig,
    session: &mut Option<Session>,
    events: &mpsc::Sender<(u32, GatewayEvent)>,
    cmd_rx: &mut mpsc::Receiver<Value>,
    shutdown: &mut watch::Receiver<bool>,
    latency: &Arc<AtomicU64>,
    attempt: &mut u32,
) -> Outcome {
    let shard = cfg.shard.0;
    let base = session.as_ref().map_or(cfg.url.as_str(), |s| s.resume_url.as_str());
    let url = format!("{}{}", base.trim_end_matches('/'), API_QUERY);
    let ws = match timeout(cfg.connect_timeout, connect_async(url.as_str())).await {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(e)) => {
            warn!(shard, error = %e, "не удалось подключиться к шлюзу");
            return Outcome::Reconnect { resumable: true, code: None };
        }
        Err(_) => {
            warn!(shard, "таймаут подключения к шлюзу");
            return Outcome::Reconnect { resumable: true, code: None };
        }
    };
    let (mut tx, mut rx) = ws.split();

    // 1. Hello должен прийти первым.
    let interval = match timeout(Duration::from_secs(20), rx.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => match serde_json::from_str::<Payload>(&t) {
            Ok(Payload { op: 10, d: Some(d), .. }) => d.get("heartbeat_interval").and_then(Value::as_u64),
            _ => None,
        },
        _ => None,
    };
    let Some(interval_ms) = interval else {
        warn!(shard, "первым пришёл не Hello");
        return Outcome::Reconnect { resumable: true, code: None };
    };
    let interval = Duration::from_millis(interval_ms.max(1));

    // 2. Resume или Identify.
    let first = if let Some(s) = session.as_ref() {
        debug!(shard, seq = ?s.seq, "resume");
        json!({"op": 6, "d": {"token": cfg.token.expose(), "session_id": s.id, "seq": s.seq}})
    } else {
        cfg.identify_gate.acquire(shard).await;
        let mut d = json!({
            "token": cfg.token.expose(),
            "intents": cfg.intents.bits(),
            "properties": {"os": std::env::consts::OS, "browser": "discord-core", "device": "discord-core"},
            "shard": [cfg.shard.0, cfg.shard.1],
        });
        if let Some(p) = &cfg.presence {
            d["presence"] = p.clone();
        }
        info!(shard, intents = cfg.intents.bits(), "identify");
        json!({"op": 2, "d": d})
    };
    if send_json(&mut tx, &first).await.is_err() {
        return Outcome::Reconnect { resumable: session.is_some(), code: None };
    }

    // 3. Основной цикл.
    let mut hb = tokio::time::interval_at(Instant::now() + interval.mul_f64(rand_f64()), interval);
    hb.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut acked = true;
    let mut hb_sent_at = Instant::now();
    let mut out_win = SlidingWindow::new(OUTBOUND_CAP, Duration::from_secs(60));

    loop {
        let out_wait = out_win.wait_time();
        tokio::select! {
            biased;
            _ = shutdown.changed() => {
                let _ = tx.send(Message::Close(Some(CloseFrame { code: CloseCode::Normal, reason: "shutdown".into() }))).await;
                return Outcome::Shutdown;
            }
            _ = hb.tick() => {
                if !acked {
                    warn!(shard, "нет heartbeat-ACK: соединение зомби, переподключаюсь");
                    // 1000/1001 инвалидируют сессию, поэтому закрываем своим кодом.
                    let _ = tx.send(Message::Close(Some(CloseFrame { code: CloseCode::Library(4000), reason: "no heartbeat ack".into() }))).await;
                    return Outcome::Reconnect { resumable: true, code: None };
                }
                if send_heartbeat(&mut tx, session.as_ref().and_then(|s| s.seq)).await.is_err() {
                    return Outcome::Reconnect { resumable: true, code: None };
                }
                acked = false;
                hb_sent_at = Instant::now();
            }
            msg = rx.next() => {
                let Some(msg) = msg else {
                    return Outcome::Reconnect { resumable: true, code: None };
                };
                let text = match msg {
                    Ok(Message::Text(t)) => t,
                    Ok(Message::Close(frame)) => {
                        let code = frame.as_ref().map(|f| u16::from(f.code));
                        return match code.map(classify_close) {
                            Some(Err(e)) => Outcome::Fatal(e),
                            Some(Ok(resumable)) => Outcome::Reconnect { resumable: resumable && session.is_some(), code },
                            None => Outcome::Reconnect { resumable: session.is_some(), code },
                        };
                    }
                    Ok(Message::Binary(_)) => { debug!(shard, "бинарный кадр проигнорирован (сжатие не запрашивали)"); continue; }
                    Ok(_) => continue, // ping/pong обрабатывает tungstenite
                    Err(e) => {
                        warn!(shard, error = %e, "ошибка чтения из шлюза");
                        return Outcome::Reconnect { resumable: session.is_some(), code: None };
                    }
                };
                let p: Payload = match serde_json::from_str(&text) {
                    Ok(p) => p,
                    Err(e) => { warn!(shard, error = %e, "не разобрал кадр шлюза, пропускаю"); continue; }
                };
                if let (Some(s), Some(seq)) = (session.as_mut(), p.s) {
                    s.seq = Some(seq);
                }
                match p.op {
                    0 => {
                        let name = p.t.unwrap_or_default();
                        let data = p.d.unwrap_or(Value::Null);
                        let evt = match name.as_str() {
                            "READY" => match serde_json::from_value::<Ready>(data) {
                                Ok(r) => {
                                    *session = Some(Session { id: r.session_id.clone(), resume_url: r.resume_gateway_url.clone(), seq: p.s });
                                    *attempt = 0;
                                    info!(shard, "READY");
                                    GatewayEvent::Ready(r)
                                }
                                Err(e) => {
                                    error!(shard, error = %e, "не разобрал READY");
                                    return Outcome::Reconnect { resumable: false, code: None };
                                }
                            },
                            "RESUMED" => { *attempt = 0; info!(shard, "RESUMED"); GatewayEvent::Resumed }
                            _ => GatewayEvent::Dispatch { name, data },
                        };
                        if events.send((shard, evt)).await.is_err() {
                            return Outcome::Shutdown;
                        }
                    }
                    1 => {
                        if send_heartbeat(&mut tx, session.as_ref().and_then(|s| s.seq)).await.is_err() {
                            return Outcome::Reconnect { resumable: true, code: None };
                        }
                    }
                    7 => return Outcome::Reconnect { resumable: session.is_some(), code: None },
                    9 => {
                        let resumable = p.d.as_ref().and_then(Value::as_bool).unwrap_or(false);
                        debug!(shard, resumable, "invalid session");
                        if !resumable {
                            // По документации ждём 1-5 секунд перед новым Identify.
                            tokio::select! {
                                _ = sleep(Duration::from_secs_f64(1.0 + 4.0 * rand_f64()).min(cfg.reconnect_max)) => {}
                                _ = shutdown.changed() => return Outcome::Shutdown,
                            }
                        }
                        return Outcome::Reconnect { resumable: resumable && session.is_some(), code: None };
                    }
                    11 => {
                        acked = true;
                        let ms = hb_sent_at.elapsed().as_millis() as u64;
                        latency.store(ms, Ordering::Relaxed);
                    }
                    other => debug!(shard, op = other, "неизвестный opcode"),
                }
            }
            Some(cmd) = cmd_rx.recv(), if out_wait.is_none() => {
                out_win.try_acquire();
                if send_json(&mut tx, &cmd).await.is_err() {
                    return Outcome::Reconnect { resumable: session.is_some(), code: None };
                }
            }
            _ = sleep(out_wait.unwrap_or(Duration::from_secs(1))), if out_wait.is_some() => {}
        }
    }
}

async fn send_heartbeat<S>(tx: &mut S, seq: Option<u64>) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_json(tx, &json!({"op": 1, "d": seq})).await
}

async fn send_json<S>(tx: &mut S, v: &Value) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match timeout(Duration::from_secs(10), tx.send(Message::text(v.to_string()))).await {
        Ok(r) => r.map_err(Error::from),
        Err(_) => Err(Error::Other("таймаут отправки в шлюз".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_codes() {
        assert!(matches!(classify_close(4004), Err(Error::GatewayFatal { .. })));
        assert!(matches!(classify_close(4014), Err(Error::GatewayFatal { .. })));
        assert!(classify_close(4000).unwrap());
        assert!(!classify_close(4007).unwrap());
        assert!(!classify_close(1000).unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn identify_gate_spaces_same_bucket() {
        let gate = IdentifyGate::new(1, Duration::from_secs(5));
        let t0 = Instant::now();
        gate.acquire(0).await;
        gate.acquire(1).await;
        assert!(t0.elapsed() >= Duration::from_secs(5));
    }
}

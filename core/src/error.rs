use std::time::Duration;

/// Единый тип ошибок ядра. Секреты (токен) в сообщения не попадают.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("websocket: {0}")]
    Ws(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Discord ответил 4xx/5xx. `code` — JSON-код ошибки Discord (например 50013).
    #[error("discord api {status} (code {code:?}): {message}")]
    Api { status: u16, code: Option<u64>, message: String },
    /// Лимиты исчерпаны даже после повторов.
    #[error("rate limited, retry after {0:?}")]
    RateLimited(Duration),
    /// Предохранитель: слишком много 401/403/429 за 10 минут, иначе Cloudflare банит IP на час.
    #[error("invalid-request budget exhausted, refusing to call Discord")]
    InvalidRequestBudget,
    /// Шлюз закрыт кодом, после которого переподключаться бессмысленно (неверный токен, интенты).
    #[error("gateway fatal close {code}: {reason}")]
    GatewayFatal { code: u16, reason: &'static str },
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Тип ошибки хендлера команды. Любая ошибка (и паника) пользователю показывается обезличенно.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

//! Контракт MQTT-топиков. Полное описание: `examples/ha-bridge/docs/mqtt-contract.md`.
//! Правила: версия схемы `v` в каждом сообщении; неизвестная версия отбрасывается;
//! полезная нагрузка ограничена; всё, что приходит из MQTT, считается недоверенным текстом.

use serde::{Deserialize, Serialize};

pub const SCHEMA: u8 = 1;
/// Больше этого размера сообщение отбрасывается без разбора.
pub const MAX_PAYLOAD: usize = 4096;

#[derive(Debug, Clone)]
pub struct Topics {
    prefix: String,
}

impl Topics {
    pub fn new(prefix: &str) -> Self {
        Self {
            prefix: prefix.trim_matches('/').to_string(),
        }
    }
    /// Мост → всем. retained, `online`/`offline`; `offline` ставит брокер (LWT).
    pub fn status(&self) -> String {
        format!("{}/status", self.prefix)
    }
    /// HA → Discord. События дома.
    pub fn ha_event(&self) -> String {
        format!("{}/ha/event", self.prefix)
    }
    /// HA → Discord. Сводка для `/home status`, retained.
    pub fn ha_summary(&self) -> String {
        format!("{}/ha/summary", self.prefix)
    }
    /// Мост → HA. Присутствие в голосовом канале, retained.
    pub fn voice(&self, slug: &str) -> String {
        format!("{}/discord/voice/{}", self.prefix, slug)
    }
    /// Мост → HA. Запрос сцены. Не retained: старая команда не должна выполниться после перезапуска.
    pub fn cmd_scene(&self) -> String {
        format!("{}/cmd/scene", self.prefix)
    }
    /// HA → мост. Ответ на запрос сцены.
    pub fn cmd_ack(&self) -> String {
        format!("{}/cmd/ack", self.prefix)
    }
    /// Мост → HA. Статистика бота, retained (для вкладки дашборда).
    pub fn bot_stats(&self) -> String {
        format!("{}/bot/stats", self.prefix)
    }
    /// Темы, на которые подписывается мост.
    pub fn subscriptions(&self) -> Vec<String> {
        vec![self.ha_event(), self.ha_summary(), self.cmd_ack()]
    }
}

/// Слаг канала попадает в имя топика: только `a-z0-9_`, иначе можно подставить `/`, `+`, `#`.
pub fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    #[default]
    Info,
    Warn,
    Crit,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HaEvent {
    pub v: u8,
    /// Машинное имя вида события, например `door_open`, `power_outage`. Для статистики и дедупликации.
    pub kind: String,
    #[serde(default)]
    pub severity: Severity,
    pub title: String,
    #[serde(default)]
    pub text: Option<String>,
    /// Ключ дедупликации; по умолчанию `kind`.
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SummaryItem {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HaSummary {
    pub v: u8,
    pub items: Vec<SummaryItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoicePayload {
    pub v: u8,
    pub occupied: bool,
    /// Только число людей. Имена и id в HA не уходят.
    pub count: u32,
    pub ts: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SceneRequest {
    pub v: u8,
    pub id: String,
    pub scene: String,
    /// Discord id запросившего; HA решает, что с ним делать, мост ему не доверяет.
    pub requested_by: String,
    pub ts: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SceneAck {
    pub v: u8,
    pub id: String,
    pub ok: bool,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    TooLarge,
    Json,
    Version(u8),
}

pub fn parse<T: for<'de> Deserialize<'de>>(
    payload: &[u8],
    version: impl Fn(&T) -> u8,
) -> Result<T, ParseError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(ParseError::TooLarge);
    }
    let value: T = serde_json::from_slice(payload).map_err(|_| ParseError::Json)?;
    match version(&value) {
        SCHEMA => Ok(value),
        other => Err(ParseError::Version(other)),
    }
}

pub fn parse_event(p: &[u8]) -> Result<HaEvent, ParseError> {
    parse(p, |e: &HaEvent| e.v)
}
pub fn parse_summary(p: &[u8]) -> Result<HaSummary, ParseError> {
    parse(p, |e: &HaSummary| e.v)
}
pub fn parse_ack(p: &[u8]) -> Result<SceneAck, ParseError> {
    parse(p, |e: &SceneAck| e.v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_have_prefix() {
        let t = Topics::new("/discordbridge/");
        assert_eq!(t.ha_event(), "discordbridge/ha/event");
        assert_eq!(t.voice("living"), "discordbridge/discord/voice/living");
    }

    #[test]
    fn slug_rejects_wildcards() {
        assert!(valid_slug("living_2"));
        for bad in ["", "a/b", "a+b", "#", "Living", "ё", &"x".repeat(33)] {
            assert!(!valid_slug(bad), "{bad}");
        }
    }

    #[test]
    fn event_defaults_and_version() {
        let e = parse_event(r#"{"v":1,"kind":"door_open","title":"Дверь"}"#.as_bytes()).unwrap();
        assert_eq!(e.severity, Severity::Info);
        assert_eq!(
            parse_event(br#"{"v":2,"kind":"x","title":"t"}"#).unwrap_err(),
            ParseError::Version(2)
        );
        assert_eq!(parse_event(b"nope").unwrap_err(), ParseError::Json);
        assert_eq!(
            parse_event(&vec![b' '; MAX_PAYLOAD + 1]).unwrap_err(),
            ParseError::TooLarge
        );
    }

    #[test]
    fn ack_parses() {
        let a = parse_ack(r#"{"v":1,"id":"abc","ok":false,"message":"нет"}"#.as_bytes()).unwrap();
        assert!(!a.ok && a.id == "abc");
    }
}

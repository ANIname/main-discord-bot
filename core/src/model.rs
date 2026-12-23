//! Минимальные типы. Берём только то, что ядру нужно; остальное остаётся `serde_json::Value`,
//! чтобы новые поля Discord ничего не ломали (все структуры терпят неизвестные поля).
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::fmt;

/// Snowflake. Discord шлёт его строкой (число не влезает в JS), принимаем и строку, и число.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u64);

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.0)
    }
}
impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            S(String),
            N(u64),
        }
        match Raw::deserialize(d)? {
            Raw::N(n) => Ok(Id(n)),
            Raw::S(s) => s.parse().map(Id).map_err(serde::de::Error::custom),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub id: Id,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub bot: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ready {
    pub session_id: String,
    pub resume_gateway_url: String,
    pub user: User,
    pub application: ReadyApplication,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReadyApplication {
    pub id: Id,
}

/// `GET /gateway/bot`.
#[derive(Debug, Clone, Deserialize)]
pub struct GatewayBot {
    pub url: String,
    pub shards: u32,
    pub session_start_limit: SessionStartLimit,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SessionStartLimit {
    pub total: u32,
    pub remaining: u32,
    pub reset_after: u64,
    pub max_concurrency: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionKind {
    Ping,
    Command,
    Component,
    Autocomplete,
    Modal,
    Unknown(u8),
}

impl From<u8> for InteractionKind {
    fn from(n: u8) -> Self {
        match n {
            1 => Self::Ping,
            2 => Self::Command,
            3 => Self::Component,
            4 => Self::Autocomplete,
            5 => Self::Modal,
            o => Self::Unknown(o),
        }
    }
}

/// Секретная строка: в `Debug` не печатается (токен взаимодействия не должен попадать в логи).
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub struct Redacted(pub String);

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Interaction {
    pub id: Id,
    pub application_id: Id,
    #[serde(rename = "type")]
    pub kind_raw: u8,
    /// Токен ответа (действует 15 минут). Не логировать!
    pub token: Redacted,
    #[serde(default)]
    pub data: Option<InteractionData>,
    #[serde(default)]
    pub guild_id: Option<Id>,
    #[serde(default)]
    pub channel_id: Option<Id>,
    /// В гильдии: `{user: {...}, roles: [...], permissions: "..."}`.
    #[serde(default)]
    pub member: Option<Value>,
    /// В личных сообщениях.
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub guild_locale: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InteractionData {
    /// Имя слэш-команды.
    #[serde(default)]
    pub name: String,
    /// `custom_id` компонента или модалки.
    #[serde(default)]
    pub custom_id: Option<String>,
    #[serde(default)]
    pub options: Vec<CommandOption>,
    /// Выбранные значения select-меню.
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub resolved: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CommandOption {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub options: Vec<CommandOption>,
    #[serde(default)]
    pub focused: bool,
}

impl Interaction {
    pub fn kind(&self) -> InteractionKind {
        self.kind_raw.into()
    }

    pub fn command_name(&self) -> Option<&str> {
        self.data.as_ref().map(|d| d.name.as_str()).filter(|n| !n.is_empty())
    }

    pub fn custom_id(&self) -> Option<&str> {
        self.data.as_ref().and_then(|d| d.custom_id.as_deref())
    }

    /// Автор: из `member.user` в гильдии или `user` в личке.
    pub fn author_id(&self) -> Option<Id> {
        if let Some(u) = &self.user {
            return Some(u.id);
        }
        self.member.as_ref()?.get("user")?.get("id")?.as_str()?.parse().ok().map(Id)
    }

    pub fn option(&self, name: &str) -> Option<&Value> {
        self.data.as_ref()?.options.iter().find(|o| o.name == name)?.value.as_ref()
    }

    pub fn option_str(&self, name: &str) -> Option<&str> {
        self.option(name)?.as_str()
    }

    pub fn option_i64(&self, name: &str) -> Option<i64> {
        self.option(name)?.as_i64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_accepts_string_and_number_and_serializes_as_string() {
        let a: Id = serde_json::from_str("\"123456789012345678\"").unwrap();
        let b: Id = serde_json::from_str("123").unwrap();
        assert_eq!(a.0, 123456789012345678);
        assert_eq!(b.0, 123);
        assert_eq!(serde_json::to_string(&a).unwrap(), "\"123456789012345678\"");
    }

    #[test]
    fn interaction_parses_with_unknown_fields() {
        let v = serde_json::json!({
            "id": "1", "application_id": "2", "type": 2, "token": "t", "version": 1,
            "channel_id": "3", "guild_id": "4", "something_new": {"x": 1},
            "member": {"user": {"id": "99", "username": "v"}, "roles": []},
            "data": {"id": "7", "name": "ping", "type": 1,
                     "options": [{"name": "text", "type": 3, "value": "hi"}]}
        });
        let i: Interaction = serde_json::from_value(v).unwrap();
        assert_eq!(i.kind(), InteractionKind::Command);
        assert_eq!(i.command_name(), Some("ping"));
        assert_eq!(i.option_str("text"), Some("hi"));
        assert_eq!(i.author_id(), Some(Id(99)));
        assert!(!format!("{i:?}").contains("\"t\""), "токен не должен печататься в Debug");
        assert_eq!(i.token.0, "t");
    }
}

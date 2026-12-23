//! Настройки только из окружения. Токен Discord и пароль MQTT не печатаются (`Debug` их скрывает)
//! и не лежат в репозитории: см. `.env.example`, в нём только имена.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::contract::valid_slug;

#[derive(Clone)]
pub struct Config {
    pub discord_token: String,
    pub guild_id: u64,
    pub events_channel: u64,
    /// id голосового канала → слаг для топика.
    pub voice_channels: HashMap<u64, String>,
    pub mqtt_host: String,
    pub mqtt_port: u16,
    pub mqtt_user: Option<String>,
    pub mqtt_pass: Option<String>,
    pub topic_prefix: String,
    pub commands_enabled: bool,
    pub allowed_scenes: HashSet<String>,
    pub allowed_users: HashSet<u64>,
    pub allowed_roles: HashSet<u64>,
    pub cooldown_secs: u64,
    pub voice_grace_secs: u64,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("discord_token", &"<скрыт>")
            .field("mqtt_pass", &self.mqtt_pass.as_ref().map(|_| "<скрыт>"))
            .field("guild_id", &self.guild_id)
            .field("mqtt_host", &self.mqtt_host)
            .field("commands_enabled", &self.commands_enabled)
            .finish_non_exhaustive()
    }
}

/// `123:living,456:games` → карта. Плохой слаг или id — ошибка при старте, а не молчаливый пропуск.
pub fn parse_voice_channels(s: &str) -> Result<HashMap<u64, String>, String> {
    let mut map = HashMap::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (id, slug) = part
            .split_once(':')
            .ok_or_else(|| format!("ожидал id:слаг, получил «{part}»"))?;
        let id: u64 = id
            .trim()
            .parse()
            .map_err(|_| format!("плохой id канала «{id}»"))?;
        let slug = slug.trim();
        if !valid_slug(slug) {
            return Err(format!(
                "слаг «{slug}» должен быть из a-z, 0-9, _ и не длиннее 32"
            ));
        }
        if map.values().any(|v| v == slug) {
            return Err(format!("слаг «{slug}» повторяется"));
        }
        map.insert(id, slug.to_string());
    }
    Ok(map)
}

pub fn parse_id_set(s: &str) -> Result<HashSet<u64>, String> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<u64>().map_err(|_| format!("плохой id «{p}»")))
        .collect()
}

pub fn parse_name_set(s: &str) -> Result<HashSet<String>, String> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            if valid_slug(p) {
                Ok(p.to_string())
            } else {
                Err(format!("имя сцены «{p}» должно быть из a-z, 0-9, _"))
            }
        })
        .collect()
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let req = |k: &str| get(k).ok_or_else(|| format!("не задана переменная {k}"));
        let num = |k: &str, default: u64| -> Result<u64, String> {
            get(k).map_or(Ok(default), |v| {
                v.parse().map_err(|_| format!("{k} должно быть числом"))
            })
        };
        let prefix = get("BRIDGE_TOPIC_PREFIX").unwrap_or_else(|| "discordbridge".into());
        if prefix.contains(['+', '#']) || prefix.is_empty() {
            return Err("BRIDGE_TOPIC_PREFIX не должен содержать + или #".into());
        }
        Ok(Self {
            discord_token: req("DISCORD_TOKEN")?,
            guild_id: req("DISCORD_GUILD_ID")?
                .parse()
                .map_err(|_| "DISCORD_GUILD_ID должно быть числом")?,
            events_channel: req("BRIDGE_EVENTS_CHANNEL_ID")?
                .parse()
                .map_err(|_| "BRIDGE_EVENTS_CHANNEL_ID должно быть числом")?,
            voice_channels: parse_voice_channels(
                &get("BRIDGE_VOICE_CHANNELS").unwrap_or_default(),
            )?,
            mqtt_host: get("MQTT_HOST").unwrap_or_else(|| "homeassistant.local".into()),
            mqtt_port: num("MQTT_PORT", 1883)?
                .try_into()
                .map_err(|_| "MQTT_PORT вне диапазона")?,
            mqtt_user: get("MQTT_USER"),
            mqtt_pass: get("MQTT_PASS"),
            topic_prefix: prefix,
            // Вадим 23.12.2026: команды в дом нужны. Включены, если явно не выключили (0); без белых списков всё равно никому.
            commands_enabled: get("BRIDGE_COMMANDS_ENABLED").as_deref() != Some("0"),
            allowed_scenes: parse_name_set(&get("BRIDGE_ALLOWED_SCENES").unwrap_or_default())?,
            allowed_users: parse_id_set(&get("BRIDGE_ALLOWED_USERS").unwrap_or_default())?,
            allowed_roles: parse_id_set(&get("BRIDGE_ALLOWED_ROLES").unwrap_or_default())?,
            cooldown_secs: num("BRIDGE_COOLDOWN_SECS", 30)?,
            voice_grace_secs: num("BRIDGE_VOICE_GRACE_SECS", 60)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_channels_ok_and_errors() {
        let m = parse_voice_channels("1:living, 2:games").unwrap();
        assert_eq!(m[&1], "living");
        assert!(parse_voice_channels("1:a/b").is_err());
        assert!(parse_voice_channels("x:a").is_err());
        assert!(parse_voice_channels("1:a,2:a").is_err());
        assert!(parse_voice_channels("").unwrap().is_empty());
    }

    #[test]
    fn sets() {
        assert_eq!(parse_id_set("1, 2,").unwrap().len(), 2);
        assert!(parse_id_set("1,x").is_err());
        assert!(parse_name_set("movie,evening").is_ok());
        assert!(parse_name_set("Movie").is_err());
    }

    #[test]
    fn debug_hides_secrets() {
        let c = Config {
            discord_token: "SECRET-TOKEN".into(),
            guild_id: 1,
            events_channel: 2,
            voice_channels: Default::default(),
            mqtt_host: "h".into(),
            mqtt_port: 1883,
            mqtt_user: None,
            mqtt_pass: Some("SECRET-PASS".into()),
            topic_prefix: "p".into(),
            commands_enabled: false,
            allowed_scenes: Default::default(),
            allowed_users: Default::default(),
            allowed_roles: Default::default(),
            cooldown_secs: 1,
            voice_grace_secs: 1,
        };
        let s = format!("{c:?}");
        assert!(!s.contains("SECRET"));
    }
}

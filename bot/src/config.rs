//! Настройки: из окружения (разработка) или из `/data/options.json` (аддон Supervisor).
//! Секреты не печатаются: `Debug` скрыт.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde_json::Value;

pub struct Config {
    /// Мост с Home Assistant: включается, когда задан `bridge_events_channel_id`.
    pub bridge: Option<ha_bridge::config::BridgeConfig>,
    pub token: String,
    pub guild: u64,
    pub welcome_channel: Option<u64>,
    pub rules_channel: Option<u64>,
    pub anthropic_key: Option<String>,
    pub haiku_model: Option<String>,
    pub db_path: PathBuf,
    /// Linked Roles: включается, когда задан `lr_client_secret`.
    pub linked: Option<crate::linked::LrConfig>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Config {{ guild: {}, .. секреты скрыты .. }}", self.guild)
    }
}

fn pick(opts: &Value, name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name.to_uppercase())
        && !v.is_empty() {
            return Some(v);
        }
    match opts.get(name)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn id(opts: &Value, name: &str) -> Result<Option<u64>> {
    pick(opts, name).map(|s| s.trim().parse().with_context(|| format!("{name}: нужен числовой id"))).transpose()
}

pub fn load() -> Result<Config> {
    let opts: Value = std::fs::read_to_string("/data/options.json")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let Some(token) = pick(&opts, "discord_token") else { bail!("не задан discord_token (настройки аддона или переменная DISCORD_TOKEN)") };
    let Some(guild) = id(&opts, "guild_id")? else { bail!("не задан guild_id") };
    let db_path = pick(&opts, "db_path").map(PathBuf::from).unwrap_or_else(|| {
        if std::path::Path::new("/data").is_dir() { "/data/main-bot.sqlite3".into() } else { "main-bot.sqlite3".into() }
    });
    let bridge = if pick(&opts, "bridge_events_channel_id").is_some() {
        // Те же имена, что у переменных окружения, только в нижнем регистре (опции аддона).
        Some(ha_bridge::config::BridgeConfig::from_lookup(guild, |k| pick(&opts, &k.to_lowercase())).map_err(anyhow::Error::msg)?)
    } else {
        None
    };
    let linked = match (pick(&opts, "lr_client_secret"), pick(&opts, "lr_public_url"), id(&opts, "lr_application_id")?) {
        (Some(secret), Some(public_url), Some(app_id)) => Some(crate::linked::LrConfig {
            app_id: app_id.to_string(),
            secret,
            bot_token: token.clone(),
            public_url,
            listen: pick(&opts, "lr_listen").unwrap_or_else(|| "0.0.0.0:8787".into()),
            top_n: pick(&opts, "lr_top_n").and_then(|v| v.parse().ok()).unwrap_or(13),
        }),
        _ => None,
    };
    Ok(Config {
        linked,
        bridge,
        token,
        guild,
        welcome_channel: id(&opts, "welcome_channel_id")?,
        rules_channel: id(&opts, "rules_channel_id")?,
        anthropic_key: pick(&opts, "anthropic_api_key"),
        haiku_model: pick(&opts, "haiku_model"),
        db_path,
    })
}

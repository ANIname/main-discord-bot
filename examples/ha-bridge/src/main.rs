//! Автономный запуск примера (со своим токеном бота). Для main-бота мост подключается модулем:
//! см. `ha_bridge::bridge::Bridge`.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use ha_bridge::bridge::Bridge;
use ha_bridge::config::BridgeConfig;
use serenity::all::*;
use serenity::async_trait;
use tracing::{info, warn};

struct Handler(Arc<Bridge>);

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        info!(user = %ready.user.name, "Discord подключён");
        let guild = std::env::var("DISCORD_GUILD_ID").ok().and_then(|v| v.parse().ok()).map(GuildId::new);
        if let Some(g) = guild
            && let Err(e) = g.set_commands(&ctx.http, vec![self.0.command()]).await
        {
            warn!(error = %e, "не зарегистрировал команды");
        }
    }
    async fn guild_create(&self, _ctx: Context, guild: Guild, _is_new: Option<bool>) {
        self.0.on_guild_create(&guild);
    }
    async fn voice_state_update(&self, _ctx: Context, _old: Option<VoiceState>, new: VoiceState) {
        self.0.on_voice_state(&new);
    }
    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        if let Interaction::Command(cmd) = interaction
            && cmd.data.name == "home"
        {
            self.0.on_command(&ctx, &cmd).await;
        }
    }
}

/// Ctrl-C или SIGTERM (так останавливают systemd и Docker).
async fn wait_for_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let token = std::env::var("DISCORD_TOKEN").context("не задана переменная DISCORD_TOKEN")?;
    let guild: u64 = std::env::var("DISCORD_GUILD_ID").context("не задана переменная DISCORD_GUILD_ID")?.parse().context("DISCORD_GUILD_ID должно быть числом")?;
    let cfg = BridgeConfig::from_env(guild).map_err(anyhow::Error::msg).context("настройки")?;
    info!(?cfg, "настройки загружены");

    let http = Arc::new(serenity::http::Http::new(&token));
    let bridge = Bridge::start(cfg, http);
    let mut client = Client::builder(&token, Bridge::intents()).event_handler(Handler(bridge.clone())).await.context("клиент Discord")?;

    let shutdown = client.shard_manager.clone();
    let b = bridge.clone();
    tokio::spawn(async move {
        wait_for_stop().await;
        b.shutdown().await;
        shutdown.shutdown_all().await;
    });
    client.start().await.context("шлюз Discord")?;
    Ok(())
}

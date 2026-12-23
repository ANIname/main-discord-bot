//! Минимальный рабочий бот на ядре. Запуск:
//!
//!   DISCORD_TOKEN_FILE=/путь/к/токену DISCORD_GUILD_ID=<id тестового сервера> RUST_LOG=info cargo run --example ping
//!
//! Команды: `/ping` (задержка шлюза), `/slow` (5 с: ядро само отложит ответ), `/boom` (паника:
//! процесс жив, пользователь видит «код ошибки»), `/echo текст` (аргументы + безопасные упоминания),
//! кнопка «Ещё раз» (компонент).
use discord_core::{Bot, Ctx, HandlerResult, Id, Intents, Message, Router, Token};
use serde_json::json;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

async fn ping(ctx: Ctx) -> HandlerResult {
    let button = json!({"type": 1, "components": [{"type": 2, "style": 1, "label": "Ещё раз", "custom_id": "ping:again"}]});
    ctx.reply(Message::text("понг").component_row(button)).await?;
    Ok(())
}

async fn again(ctx: Ctx) -> HandlerResult {
    // тип 7: обновить сообщение, на котором нажали кнопку
    ctx.responder.raw(7, Some(json!({"content": "понг ещё раз", "components": []}))).await?;
    Ok(())
}

async fn slow(ctx: Ctx) -> HandlerResult {
    tokio::time::sleep(Duration::from_secs(5)).await; // ядро отложит ответ на 2-й секунде
    ctx.reply(Message::text("готово, думал 5 секунд")).await?;
    Ok(())
}

async fn boom(_ctx: Ctx) -> HandlerResult {
    let v: Vec<u8> = Vec::new();
    let _ = v[3]; // паника
    Ok(())
}

async fn echo(ctx: Ctx) -> HandlerResult {
    let text = ctx.interaction.option_str("text").unwrap_or("");
    // @everyone в тексте не пингует: ядро по умолчанию ставит allowed_mentions.parse = []
    ctx.reply(Message::text(text).ephemeral()).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let token = Token::load("discord_token", "DISCORD_TOKEN")?;
    let guild: Option<Id> = std::env::var("DISCORD_GUILD_ID").ok().and_then(|s| s.parse().ok()).map(Id);

    let commands = json!([
        {"name": "ping", "description": "Проверка связи", "type": 1},
        {"name": "slow", "description": "Медленная команда (5 с)", "type": 1},
        {"name": "boom", "description": "Паника в хендлере (процесс не падает)", "type": 1},
        {"name": "echo", "description": "Повторить текст", "type": 1,
         "options": [{"name": "text", "description": "Что повторить", "type": 3, "required": true, "max_length": 500}]},
    ]);

    let router = Router::new().command("ping", ping).command("slow", slow).command("boom", boom).command("echo", echo).component("ping:", again);

    let bot = Bot::builder(token)
        .intents(Intents::minimal())
        .router(router)
        .sync_commands(commands, guild, ".state/ping-commands.hash")
        .build()?;
    bot.run().await?;
    Ok(())
}

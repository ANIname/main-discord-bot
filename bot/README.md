# main-bot (Rust)

Минимальный боевой main-бот: `/luck` (Claude Haiku рассказывает, код решает очки), `/profile`, `/top`, `/rps` (ставка очками), `/rules` (правила ru/uk/en), `/purge` (массовое удаление с подтверждением), приветствие новых участников.

## Запуск локально
```sh
export DISCORD_TOKEN=... GUILD_ID=... WELCOME_CHANNEL_ID=... RULES_CHANNEL_ID=... ANTHROPIC_API_KEY=...  # последние три необязательны
cargo run --release
cargo clippy --all-targets -- -D warnings && cargo test
```
В аддоне те же настройки лежат в `/data/options.json` (бот читает сам). БД: SQLite в `/data/main-bot.sqlite3`.

## Права и интенты
Интенты: `GUILDS`; `GUILD_MEMBERS` (привилегированный, включить в Developer Portal) только если задан `welcome_channel_id`. Содержимое сообщений не читается.
Права бота: View Channel, Send Messages, Embed Links, Read Message History, Manage Messages (только для `/purge`).

## Что бот никогда не делает
Не публикует и не удаляет сообщения при старте. Правила: одно сообщение на сервер, id в БД, тот же текст — ничего не шлёт, новый текст — правит то же сообщение. Приветствие: один раз на участника за всё время (отметка в БД до отправки), боты и участники на проверке пропускаются, упоминается только новичок. Проверяют тесты в `src/announce.rs`.
Каналы правил и приветствий защищены от `/purge`.

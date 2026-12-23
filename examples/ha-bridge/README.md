# ha-bridge: пример моста Discord и Home Assistant (Rust)

Пробный пример для выбора: что из этого нужно в новом main-боте. Не заменяет бота, живёт отдельным пакетом (`examples/ha-bridge`), основной репозиторий пока на TypeScript.

## Что умеет
1. **События дома в канал.** HA публикует `…/ha/event`, мост рисует эмбед (цвет по важности), убирает повторы и ограничивает поток.
2. **Присутствие в голосе как сцены.** Мост считает людей в выбранных голосовых каналах и публикует `occupied`/`count` (retained, без имён). В HA это `binary_sensor`, на нём вешается любая сцена.
3. **Команды из Discord.** `/home status` (сводка от HA) и `/home scene <имя>` (запрос сцены из белого списка, решает HA). Включены (решение Вадима 23.12.2026), но без `BRIDGE_ALLOWED_USERS`/`ROLES` и `BRIDGE_ALLOWED_SCENES` недоступны никому. Выключить: `BRIDGE_COMMANDS_ENABLED=0`.
4. **Статистика бота.** Счётчики раз в минуту + автообнаружение сущностей: основа вкладки «Дискорд» в sakura-3 (только графики).

Топики, форматы, ACL: [docs/mqtt-contract.md](docs/mqtt-contract.md). Ревью и риски: [docs/review.md](docs/review.md). Пакет HA-примера: [ha/discord_bridge.yaml](ha/discord_bridge.yaml).

## Встроен в main-бот (основной путь)
Main-бот на Pi (аддон HA) подключает этот пакет как библиотеку: один токен, одно соединение с Discord, команда `/home` рядом с остальными. Мост включается опцией аддона `bridge_events_channel_id`; пока она пуста, бот работает как раньше. Остальные опции: `bridge_voice_channels` (`id:слаг,…`), `bridge_allowed_users` (по умолчанию id Вадима), `bridge_allowed_roles`, `bridge_allowed_scenes`, `bridge_commands_enabled`, `mqtt_host` (по умолчанию `core-mosquitto`), `mqtt_port`, `mqtt_user`, `mqtt_pass`. Пользователя MQTT создать в HA отдельного, с ACL из контракта.

## Автономный запуск (для проверки на тестовом сервере)
```sh
cd examples/ha-bridge
cargo test            # 28 тестов ядра, без сети
cp .env.example /etc/ha-bridge.env && chmod 600 /etc/ha-bridge.env   # заполнить, в git не коммитить
cargo run --release   # окружение подгрузить сервисом (systemd EnvironmentFile), не через командную строку
```
Нужно: новый токен бота (только непривилегированные интенты `GUILDS`, `GUILD_VOICE_STATES`; Message Content и Members не нужны), брокер Mosquitto на `homeassistant.local` с отдельным пользователем и ACL из контракта.

## Устройство
- `contract.rs` топики и разбор (версия, размер, слаги). `policy.rs` белые списки, кулдаун, дедупликация, предел. `voice.rs` учёт голоса с задержкой на выход. `render.rs` очистка текста. `stats.rs` счётчики и discovery. `config.rs` окружение, секреты скрыты в `Debug`.
- `main.rs` только соединяет: serenity (шлюз) и rumqttc (MQTT). Всё решающее проверено тестами без сети.

## Что проверено, а что нет
Проверено: сборка, `clippy`, 28 тестов ядра. **Не запускалось** против живого Discord и живого HA (нет токена и доступа к дому из облака): первый запуск делать на тестовом сервере и тестовом канале.

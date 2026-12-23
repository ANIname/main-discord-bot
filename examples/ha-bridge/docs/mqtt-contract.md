# Контракт MQTT-топиков (схема v1)

Префикс по умолчанию `discordbridge` (`BRIDGE_TOPIC_PREFIX`). Все сообщения JSON, поле `v` обязательно, нагрузка не больше 4 КиБ. Неизвестная версия или битый JSON отбрасываются и считаются в `events_invalid_total`.

| Топик | Кто пишет | retain | QoS | Содержимое |
| --- | --- | --- | --- | --- |
| `…/status` | мост (LWT) | да | 1 | `online` / `offline` |
| `…/ha/event` | HA | **нет** | 1 | `{v, kind, severity: info\|warn\|crit, title, text?, key?}` |
| `…/ha/summary` | HA | да | 1 | `{v, items: [{label, value}]}` для `/home status` |
| `…/discord/voice/<слаг>` | мост | да | 1 | `{v, occupied, count, ts}` только числа, без имён |
| `…/cmd/scene` | мост | **нет** | 1 | `{v, id, scene, requested_by, ts}` |
| `…/cmd/ack` | HA | нет | 1 | `{v, id, ok, message?}` |
| `…/bot/stats` | мост | да | 1 | счётчики, раз в минуту |
| `homeassistant/{sensor,binary_sensor}/…/config` | мост | да | 1 | автообнаружение сущностей HA |

## Правила
- `ha/event` не retained: retained-событие мост считает повтором и не публикует.
- `key` (по умолчанию `kind`) отсекает повтор в течение 30 с; `severity: crit` повтор не отсекается. Общий предел 20 сообщений в минуту в канал.
- Слаг канала: `a-z0-9_`, до 32 символов (иначе в имя топика можно подставить `/`, `+`, `#`).
- Голос: «пусто» публикуется через `BRIDGE_VOICE_GRACE_SECS` (60 с) после ухода последнего, «занято» и смена числа сразу.
- Сцена: мост только просит. Белый список имён и сопоставление со скриптами живут **в HA** (`ha/discord_bridge.yaml`), мост проверяет свой список ещё раз. Запрос старше 30 с HA отклоняет.
- Сущности HA после автообнаружения: `sensor.discordbridge_*` (счётчики, `entity_category: diagnostic`) и `binary_sensor.discordbridge_voice_<слаг>` (занятость).

## ACL брокера (Mosquitto)
Пользователь моста: писать `discordbridge/status`, `discordbridge/discord/#`, `discordbridge/cmd/scene`, `discordbridge/bot/#`, `homeassistant/sensor/discordbridge_#`, `homeassistant/binary_sensor/discordbridge_#`; читать `discordbridge/ha/#`, `discordbridge/cmd/ack`. Больше ничего: без `#` на всё и без доступа к `zigbee2mqtt/#`. Это главная защита: мост не может напрямую управлять устройствами дома, даже если его взломают.

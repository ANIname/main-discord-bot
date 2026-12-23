//! Счётчики бота и автообнаружение в HA (MQTT discovery). Для вкладки статистики в sakura-3:
//! HA сам хранит историю сущностей, мосту нужно только публиковать числа.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use serde::Serialize;
use serde_json::{json, Value};

#[derive(Default)]
pub struct Stats {
    pub voice_joins: AtomicU64,
    pub commands: AtomicU64,
    pub commands_denied: AtomicU64,
    pub events_posted: AtomicU64,
    pub events_dropped: AtomicU64,
    pub events_invalid: AtomicU64,
    pub mqtt_reconnects: AtomicU64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub v: u8,
    pub uptime_s: u64,
    pub voice_users_now: u32,
    pub voice_joins_total: u64,
    pub commands_total: u64,
    pub commands_denied_total: u64,
    pub events_posted_total: u64,
    pub events_dropped_total: u64,
    pub events_invalid_total: u64,
    pub mqtt_reconnects_total: u64,
}

impl Stats {
    pub fn snapshot(&self, uptime_s: u64, voice_users_now: u32) -> Snapshot {
        Snapshot {
            v: crate::contract::SCHEMA,
            uptime_s,
            voice_users_now,
            voice_joins_total: self.voice_joins.load(Relaxed),
            commands_total: self.commands.load(Relaxed),
            commands_denied_total: self.commands_denied.load(Relaxed),
            events_posted_total: self.events_posted.load(Relaxed),
            events_dropped_total: self.events_dropped.load(Relaxed),
            events_invalid_total: self.events_invalid.load(Relaxed),
            mqtt_reconnects_total: self.mqtt_reconnects.load(Relaxed),
        }
    }
}

/// (ключ в снимке, имя, единица, state_class, device_class)
type SensorDef = (
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
    Option<&'static str>,
);
const SENSORS: &[SensorDef] = &[
    (
        "uptime_s",
        "Аптайм",
        Some("s"),
        "measurement",
        Some("duration"),
    ),
    (
        "voice_users_now",
        "В голосе сейчас",
        None,
        "measurement",
        None,
    ),
    (
        "voice_joins_total",
        "Заходов в голос",
        None,
        "total_increasing",
        None,
    ),
    ("commands_total", "Команд", None, "total_increasing", None),
    (
        "commands_denied_total",
        "Команд отклонено",
        None,
        "total_increasing",
        None,
    ),
    (
        "events_posted_total",
        "Событий дома в канале",
        None,
        "total_increasing",
        None,
    ),
    (
        "events_dropped_total",
        "Событий отброшено",
        None,
        "total_increasing",
        None,
    ),
    (
        "events_invalid_total",
        "Событий с ошибкой",
        None,
        "total_increasing",
        None,
    ),
    (
        "mqtt_reconnects_total",
        "Переподключений MQTT",
        None,
        "total_increasing",
        None,
    ),
];

/// Список (топик, полезная нагрузка) для retained-публикации. Пустая нагрузка по топику удаляет сущность.
pub fn discovery(
    prefix: &str,
    status_topic: &str,
    stats_topic: &str,
    voice_slugs: &[(String, String)],
) -> Vec<(String, Value)> {
    let device = json!({"identifiers": [format!("{prefix}_bridge")], "name": "Discord-бот", "manufacturer": "ANIname", "model": "ha-bridge"});
    let mut out = Vec::new();
    for (key, name, unit, class, dev_class) in SENSORS {
        let mut p = json!({
            "name": name, "unique_id": format!("{prefix}_{key}"), "object_id": format!("{prefix}_{key}"),
            "state_topic": stats_topic, "value_template": format!("{{{{ value_json.{key} }}}}"),
            "state_class": class, "availability_topic": status_topic,
            "payload_available": "online", "payload_not_available": "offline",
            "entity_category": "diagnostic", "device": device,
        });
        if let Some(u) = unit {
            p["unit_of_measurement"] = json!(u);
        }
        if let Some(d) = dev_class {
            p["device_class"] = json!(d);
        }
        out.push((format!("homeassistant/sensor/{prefix}_{key}/config"), p));
    }
    for (slug, voice_topic) in voice_slugs {
        let p = json!({
            "name": format!("Голос {slug}"), "unique_id": format!("{prefix}_voice_{slug}"), "object_id": format!("{prefix}_voice_{slug}"),
            "state_topic": voice_topic, "value_template": "{{ 'ON' if value_json.occupied else 'OFF' }}",
            "device_class": "occupancy", "availability_topic": status_topic,
            "payload_available": "online", "payload_not_available": "offline", "device": device,
        });
        out.push((
            format!("homeassistant/binary_sensor/{prefix}_voice_{slug}/config"),
            p,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_in_snapshot() {
        let s = Stats::default();
        s.voice_joins.fetch_add(3, Relaxed);
        let snap = s.snapshot(10, 2);
        assert_eq!(
            (snap.voice_joins_total, snap.uptime_s, snap.voice_users_now),
            (3, 10, 2)
        );
    }

    #[test]
    fn snapshot_json_matches_discovery_keys() {
        let snap = serde_json::to_value(Stats::default().snapshot(0, 0)).unwrap();
        for (key, ..) in SENSORS {
            assert!(
                snap.get(key).is_some(),
                "в снимке нет ключа {key}, а discovery на него ссылается"
            );
        }
    }

    #[test]
    fn discovery_has_unique_ids_and_availability() {
        let d = discovery(
            "discordbridge",
            "discordbridge/status",
            "discordbridge/bot/stats",
            &[("living".into(), "discordbridge/discord/voice/living".into())],
        );
        assert_eq!(d.len(), SENSORS.len() + 1);
        let mut ids: Vec<_> = d
            .iter()
            .map(|(_, p)| p["unique_id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), d.len());
        assert!(d
            .iter()
            .all(|(_, p)| p["availability_topic"] == "discordbridge/status"));
    }
}

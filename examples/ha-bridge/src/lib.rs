//! Ядро моста Discord ↔ Home Assistant без сети: контракт, политики, учёт голоса, статистика.
//! Всё, что решает «можно ли», живёт здесь и покрыто тестами; `main.rs` только соединяет с Discord и MQTT.

pub mod bridge;
pub mod config;
pub mod contract;
pub mod policy;
pub mod render;
pub mod stats;
pub mod voice;

/// Секунды Unix. Время передаётся в функции параметром, чтобы тесты не спали.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

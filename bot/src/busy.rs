//! Автоматический режим «одна строка»: если в канале за минуту сыграли уже несколько партий,
//! карточки заменяются короткой строкой, чтобы канал не превращался в ленту из больших блоков.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

pub const WINDOW_SECS: u64 = 60;
pub const BUSY_AFTER: usize = 3;

#[derive(Clone, Default)]
pub struct Busy(Arc<Mutex<HashMap<u64, VecDeque<u64>>>>);

impl Busy {
    /// Записывает партию и говорит, нужен ли компактный ответ: true, если в окне уже `BUSY_AFTER` партий и больше.
    pub fn record(&self, channel: u64, now: u64) -> bool {
        let mut m = self.0.lock().unwrap();
        let q = m.entry(channel).or_default();
        while q.front().is_some_and(|t| now.saturating_sub(*t) >= WINDOW_SECS) {
            q.pop_front();
        }
        let busy = q.len() >= BUSY_AFTER;
        q.push_back(now);
        if m.len() > 1000 {
            m.retain(|_, q| q.back().is_some_and(|t| now.saturating_sub(*t) < WINDOW_SECS));
        }
        busy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn third_quick_play_flips_to_compact_and_calms_down() {
        let b = Busy::default();
        assert!(!b.record(1, 100));
        assert!(!b.record(1, 110));
        assert!(!b.record(1, 120));
        assert!(b.record(1, 125), "четвёртая за минуту уже компактная");
        assert!(!b.record(2, 125), "другой канал не затронут");
        assert!(!b.record(1, 400), "через время окно пусто");
    }
}

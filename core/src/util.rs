use std::collections::VecDeque;
use std::time::Duration;
use tokio::time::Instant;

/// Случайное число в [0, 1) без внешних зависимостей (источник — `RandomState` из std).
pub(crate) fn rand_f64() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    (h.finish() >> 11) as f64 / (1u64 << 53) as f64
}

/// Скользящее окно: не больше `cap` событий за `window`.
#[derive(Debug)]
pub(crate) struct SlidingWindow {
    cap: usize,
    window: Duration,
    events: VecDeque<Instant>,
}

impl SlidingWindow {
    pub(crate) fn new(cap: usize, window: Duration) -> Self {
        Self { cap, window, events: VecDeque::new() }
    }

    fn prune(&mut self, now: Instant) {
        while let Some(&t) = self.events.front() {
            if now.duration_since(t) >= self.window {
                self.events.pop_front();
            } else {
                break;
            }
        }
    }

    /// `None` — можно слать сейчас (и событие засчитано), `Some(d)` — подожди `d`.
    pub(crate) fn try_acquire(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.prune(now);
        if self.events.len() < self.cap {
            self.events.push_back(now);
            None
        } else {
            let oldest = *self.events.front()?;
            Some((oldest + self.window).saturating_duration_since(now))
        }
    }

    /// Сколько ждать до свободного места, не занимая его.
    pub(crate) fn wait_time(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.prune(now);
        if self.events.len() < self.cap {
            None
        } else {
            let oldest = *self.events.front()?;
            Some((oldest + self.window).saturating_duration_since(now))
        }
    }

    pub(crate) async fn acquire(&mut self) {
        while let Some(d) = self.try_acquire() {
            tokio::time::sleep(d).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn window_blocks_then_frees() {
        let mut w = SlidingWindow::new(2, Duration::from_secs(10));
        assert!(w.try_acquire().is_none());
        assert!(w.try_acquire().is_none());
        let wait = w.try_acquire().expect("третий должен ждать");
        assert_eq!(wait, Duration::from_secs(10));
        tokio::time::advance(Duration::from_secs(10)).await;
        assert!(w.try_acquire().is_none());
    }

    #[test]
    fn rand_in_range() {
        for _ in 0..1000 {
            let x = rand_f64();
            assert!((0.0..1.0).contains(&x));
        }
    }
}

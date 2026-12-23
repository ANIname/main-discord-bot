//! Кто сколько в голосовых каналах. Наружу уходят только числа по настроенным каналам.
//! Выход из канала подтверждается через «льготное окно»: человек перезашёл или связь моргнула,
//! а свет в гостиной уже не мигает по сцене «пусто → занято».

use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct VoiceChange {
    pub slug: String,
    pub occupied: bool,
    pub count: u32,
}

pub struct VoiceTracker {
    channels: HashMap<u64, String>,
    members: HashMap<u64, u64>,
    grace: u64,
    /// slug → (последнее опубликованное occupied, count).
    published: HashMap<String, (bool, u32)>,
    empty_since: HashMap<String, u64>,
}

impl VoiceTracker {
    pub fn new(channels: HashMap<u64, String>, grace_secs: u64) -> Self {
        Self {
            channels,
            members: HashMap::new(),
            grace: grace_secs,
            published: HashMap::new(),
            empty_since: HashMap::new(),
        }
    }

    /// Состояние пользователя из события. Боты отфильтровываются снаружи.
    pub fn apply(&mut self, user: u64, channel: Option<u64>) {
        match channel {
            Some(c) => {
                self.members.insert(user, c);
            }
            None => {
                self.members.remove(&user);
            }
        }
    }

    /// Начальное состояние сервера из `guild_create`: заменяет всё известное.
    pub fn seed(&mut self, states: impl IntoIterator<Item = (u64, u64)>) {
        self.members = states.into_iter().collect();
    }

    pub fn channel_of(&self, user: u64) -> Option<u64> {
        self.members.get(&user).copied()
    }

    /// Всё, что уже опубликовано: повторяем после переподключения MQTT, чтобы retained не отстал.
    pub fn published_all(&self) -> Vec<VoiceChange> {
        let mut v: Vec<_> = self
            .published
            .iter()
            .map(|(slug, (occupied, count))| VoiceChange {
                slug: slug.clone(),
                occupied: *occupied,
                count: *count,
            })
            .collect();
        v.sort_by(|a, b| a.slug.cmp(&b.slug));
        v
    }

    pub fn count(&self, channel: u64) -> u32 {
        self.members.values().filter(|c| **c == channel).count() as u32
    }

    pub fn total(&self) -> u32 {
        self.members
            .values()
            .filter(|c| self.channels.contains_key(c))
            .count() as u32
    }

    /// Что нужно опубликовать сейчас. Занято и смена числа — сразу, «пусто» — после льготного окна.
    pub fn tick(&mut self, now: u64) -> Vec<VoiceChange> {
        let mut out = Vec::new();
        let mut entries: Vec<_> = self
            .channels
            .iter()
            .map(|(id, s)| (*id, s.clone()))
            .collect();
        entries.sort();
        for (id, slug) in entries {
            let count = self.count(id);
            let prev = self.published.get(&slug).copied();
            if count > 0 {
                self.empty_since.remove(&slug);
                if prev != Some((true, count)) {
                    self.published.insert(slug.clone(), (true, count));
                    out.push(VoiceChange {
                        slug,
                        occupied: true,
                        count,
                    });
                }
                continue;
            }
            match prev {
                // Первый запуск: сразу публикуем «пусто», иначе retained останется от прошлого раза.
                None => {
                    self.published.insert(slug.clone(), (false, 0));
                    out.push(VoiceChange {
                        slug,
                        occupied: false,
                        count: 0,
                    });
                }
                Some((true, _)) => {
                    let since = *self.empty_since.entry(slug.clone()).or_insert(now);
                    if now.saturating_sub(since) >= self.grace {
                        self.empty_since.remove(&slug);
                        self.published.insert(slug.clone(), (false, 0));
                        out.push(VoiceChange {
                            slug,
                            occupied: false,
                            count: 0,
                        });
                    }
                }
                Some((false, _)) => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker() -> VoiceTracker {
        VoiceTracker::new(
            [(10, "living".to_string()), (20, "games".to_string())].into(),
            60,
        )
    }

    #[test]
    fn first_tick_publishes_empty() {
        let mut t = tracker();
        let c = t.tick(0);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|x| !x.occupied));
        assert!(t.tick(1).is_empty());
    }

    #[test]
    fn join_is_immediate_count_changes_publish() {
        let mut t = tracker();
        t.tick(0);
        t.apply(1, Some(10));
        assert_eq!(
            t.tick(1),
            vec![VoiceChange {
                slug: "living".into(),
                occupied: true,
                count: 1
            }]
        );
        t.apply(2, Some(10));
        assert_eq!(t.tick(2)[0].count, 2);
        assert!(t.tick(3).is_empty());
    }

    #[test]
    fn leave_waits_for_grace() {
        let mut t = tracker();
        t.tick(0);
        t.apply(1, Some(10));
        t.tick(1);
        t.apply(1, None);
        assert!(t.tick(2).is_empty());
        assert!(t.tick(61).is_empty());
        assert_eq!(
            t.tick(62),
            vec![VoiceChange {
                slug: "living".into(),
                occupied: false,
                count: 0
            }]
        );
    }

    #[test]
    fn rejoin_inside_grace_cancels_empty() {
        let mut t = tracker();
        t.tick(0);
        t.apply(1, Some(10));
        t.tick(1);
        t.apply(1, None);
        t.tick(2);
        t.apply(1, Some(10));
        assert!(t.tick(30).is_empty());
        t.apply(1, None);
        assert!(t.tick(31).is_empty());
        assert!(t.tick(90).is_empty(), "окно считается заново с 31");
        assert_eq!(t.tick(91).len(), 1);
    }

    #[test]
    fn unconfigured_channels_are_invisible() {
        let mut t = tracker();
        t.tick(0);
        t.apply(1, Some(999));
        assert!(t.tick(1).is_empty());
        assert_eq!(t.total(), 0);
    }

    #[test]
    fn move_between_channels() {
        let mut t = tracker();
        t.tick(0);
        t.apply(1, Some(10));
        t.tick(1);
        t.apply(1, Some(20));
        let c = t.tick(2);
        assert_eq!(
            c,
            vec![VoiceChange {
                slug: "games".into(),
                occupied: true,
                count: 1
            }]
        );
    }

    #[test]
    fn seed_replaces_state() {
        let mut t = tracker();
        t.apply(5, Some(10));
        t.seed([(1, 20)]);
        assert_eq!(t.count(10), 0);
        assert_eq!(t.count(20), 1);
    }
}

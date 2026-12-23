//! Политики: что можно из Discord в дом и как не завалить канал событиями из дома.

use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    Disabled,
    UnknownScene,
    NotAllowed,
    Cooldown { wait: u64 },
}

impl Denied {
    pub fn message(&self) -> String {
        match self {
            Denied::Disabled => "Команды дома из Discord выключены.".into(),
            Denied::UnknownScene => "Такой сцены в разрешённом списке нет.".into(),
            Denied::NotAllowed => "Эта команда вам недоступна.".into(),
            Denied::Cooldown { wait } => format!("Подождите ещё {wait} с."),
        }
    }
}

/// Границы команд. Мост только просит HA о сцене из белого списка; что именно она включает, решает HA.
/// Ничего «живого» (инвертор, батарея, розетка ПК) через этот путь не заказать: имён таких сцен в списке не будет.
pub struct CommandPolicy {
    pub enabled: bool,
    pub allowed_scenes: HashSet<String>,
    pub allowed_users: HashSet<u64>,
    pub allowed_roles: HashSet<u64>,
    pub cooldown_secs: u64,
    last: HashMap<u64, u64>,
}

impl CommandPolicy {
    pub fn new(
        enabled: bool,
        scenes: HashSet<String>,
        users: HashSet<u64>,
        roles: HashSet<u64>,
        cooldown_secs: u64,
    ) -> Self {
        Self {
            enabled,
            allowed_scenes: scenes,
            allowed_users: users,
            allowed_roles: roles,
            cooldown_secs,
            last: HashMap::new(),
        }
    }

    /// Кому можно смотреть сводку дома. Не зависит от `enabled`: просмотр не меняет дом.
    pub fn may_view(&self, user: u64, roles: &[u64]) -> bool {
        self.allowed_users.contains(&user) || roles.iter().any(|r| self.allowed_roles.contains(r))
    }

    /// Проверка и учёт кулдауна одним шагом, чтобы две одновременные команды не прошли обе.
    pub fn check(&mut self, user: u64, roles: &[u64], scene: &str, now: u64) -> Result<(), Denied> {
        if !self.enabled {
            return Err(Denied::Disabled);
        }
        // Без единого разрешённого пользователя или роли не пускаем никого: пустой список не значит «всем».
        if !self.may_view(user, roles) {
            return Err(Denied::NotAllowed);
        }
        if !self.allowed_scenes.contains(scene) {
            return Err(Denied::UnknownScene);
        }
        if let Some(prev) = self.last.get(&user) {
            let next = prev + self.cooldown_secs;
            if now < next {
                return Err(Denied::Cooldown { wait: next - now });
            }
        }
        self.last.insert(user, now);
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Post,
    Duplicate,
    RateLimited,
}

/// Дедупликация по ключу в окне и общий предел сообщений в минуту. Критические события
/// обходят дедупликацию (не должны теряться из-за повтора), но не предел: канал важнее одного сбоя.
pub struct EventGate {
    dedupe_secs: u64,
    per_minute: usize,
    seen: HashMap<String, u64>,
    sent: VecDeque<u64>,
}

impl EventGate {
    pub fn new(dedupe_secs: u64, per_minute: usize) -> Self {
        Self {
            dedupe_secs,
            per_minute,
            seen: HashMap::new(),
            sent: VecDeque::new(),
        }
    }

    pub fn check(&mut self, key: &str, critical: bool, now: u64) -> Verdict {
        self.seen
            .retain(|_, t| now.saturating_sub(*t) < self.dedupe_secs);
        while self
            .sent
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= 60)
        {
            self.sent.pop_front();
        }
        if !critical && self.seen.contains_key(key) {
            return Verdict::Duplicate;
        }
        if self.sent.len() >= self.per_minute {
            return Verdict::RateLimited;
        }
        self.seen.insert(key.to_string(), now);
        self.sent.push_back(now);
        Verdict::Post
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(enabled: bool) -> CommandPolicy {
        CommandPolicy::new(
            enabled,
            ["movie".to_string()].into(),
            [7].into(),
            [100].into(),
            30,
        )
    }

    #[test]
    fn disabled_by_default_blocks_everything() {
        assert_eq!(
            policy(false).check(7, &[], "movie", 0),
            Err(Denied::Disabled)
        );
    }

    #[test]
    fn who_and_what() {
        let mut p = policy(true);
        assert_eq!(p.check(8, &[], "movie", 0), Err(Denied::NotAllowed));
        assert_eq!(
            p.check(7, &[], "inverter_off", 0),
            Err(Denied::UnknownScene)
        );
        assert_eq!(p.check(8, &[100], "movie", 0), Ok(()));
    }

    #[test]
    fn empty_allow_lists_allow_nobody() {
        let mut p = CommandPolicy::new(
            true,
            ["movie".to_string()].into(),
            Default::default(),
            Default::default(),
            0,
        );
        assert_eq!(p.check(1, &[1], "movie", 0), Err(Denied::NotAllowed));
    }

    #[test]
    fn view_needs_allow_list_even_when_commands_off() {
        let p = policy(false);
        assert!(p.may_view(7, &[]) && p.may_view(1, &[100]) && !p.may_view(1, &[]));
    }

    #[test]
    fn cooldown_per_user() {
        let mut p = policy(true);
        assert_eq!(p.check(7, &[], "movie", 100), Ok(()));
        assert_eq!(
            p.check(7, &[], "movie", 110),
            Err(Denied::Cooldown { wait: 20 })
        );
        assert_eq!(p.check(8, &[100], "movie", 110), Ok(()));
        assert_eq!(p.check(7, &[], "movie", 130), Ok(()));
    }

    #[test]
    fn denied_does_not_burn_cooldown() {
        let mut p = policy(true);
        assert!(p.check(7, &[], "bad", 100).is_err());
        assert_eq!(p.check(7, &[], "movie", 101), Ok(()));
    }

    #[test]
    fn gate_dedupes_but_not_critical() {
        let mut g = EventGate::new(30, 100);
        assert_eq!(g.check("door", false, 0), Verdict::Post);
        assert_eq!(g.check("door", false, 5), Verdict::Duplicate);
        assert_eq!(g.check("door", true, 6), Verdict::Post);
        assert_eq!(g.check("door", false, 40), Verdict::Post);
    }

    #[test]
    fn gate_rate_limit_recovers() {
        let mut g = EventGate::new(0, 2);
        assert_eq!(g.check("a", false, 0), Verdict::Post);
        assert_eq!(g.check("b", false, 1), Verdict::Post);
        assert_eq!(g.check("c", true, 2), Verdict::RateLimited);
        assert_eq!(g.check("c", true, 61), Verdict::Post);
    }
}

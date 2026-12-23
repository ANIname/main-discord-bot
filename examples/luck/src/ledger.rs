//! Журнал очков. Правила, которые обязана соблюдать ЛЮБАЯ реализация (в бою это Postgres, см. schema.sql):
//! 1. Баланс меняется только вместе с записью транзакции, в одной SQL-транзакции.
//! 2. Изменение атомарное (`points = GREATEST(points + $delta, 0)`), а не «прочитал-прибавил-записал».
//! 3. Ключ идемпотентности (id взаимодействия Discord) уникален: повтор не начисляет второй раз.
//! 4. Кулдаун занимается атомарно ДО долгого вызова модели, иначе два быстрых клика дадут две партии.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::outcome::Outcome;
use crate::profile::Profile;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LedgerError {
    #[error("кулдаун: подожди ещё {0} с")]
    Cooldown(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tx {
    pub id: u64,
    pub user_id: u64,
    pub key: String,
    pub delta_requested: i64,
    /// Фактически применённое (проигрыш не уводит кошелёк ниже 0).
    pub delta_applied: i64,
    pub story: String,
    pub at: u64,
}

#[derive(Debug, Clone)]
pub struct Applied {
    pub tx: Tx,
    pub before: Profile,
    pub after: Profile,
    /// true — ключ уже был, ничего не начислено повторно.
    pub duplicate: bool,
}

pub trait Ledger: Send + Sync {
    /// Атомарно занять партию: проверить кулдаун и отметить время. Возвращает снимок профиля.
    fn reserve_play(&self, user_id: u64, now: u64, cooldown_secs: u64) -> Result<Profile, LedgerError>;
    /// Атомарно записать результат. Идемпотентно по `key`.
    fn apply(&self, user_id: u64, key: &str, outcome: Outcome, story: &str, now: u64) -> Applied;
    fn profile(&self, user_id: u64) -> Profile;
    /// Топ по кошельку (для вывода рейтинга).
    fn top(&self, limit: usize) -> Vec<Profile>;
}

#[derive(Default)]
struct State {
    profiles: HashMap<u64, Profile>,
    txs: Vec<Tx>,
    by_key: HashMap<String, usize>,
}

/// Реализация для примера и тестов. Один Mutex = «одна транзакция».
#[derive(Default)]
pub struct MemoryLedger(Mutex<State>);

impl MemoryLedger {
    pub fn transactions(&self) -> Vec<Tx> {
        self.0.lock().unwrap().txs.clone()
    }
}

impl Ledger for MemoryLedger {
    fn reserve_play(&self, user_id: u64, now: u64, cooldown_secs: u64) -> Result<Profile, LedgerError> {
        let mut s = self.0.lock().unwrap();
        let p = s.profiles.entry(user_id).or_insert_with(|| Profile { user_id, ..Default::default() });
        let ready_at = p.last_played_unix + cooldown_secs;
        if p.last_played_unix != 0 && now < ready_at {
            return Err(LedgerError::Cooldown(ready_at - now));
        }
        p.last_played_unix = now;
        Ok(p.clone())
    }

    fn apply(&self, user_id: u64, key: &str, outcome: Outcome, story: &str, now: u64) -> Applied {
        let mut s = self.0.lock().unwrap();
        if let Some(&i) = s.by_key.get(key) {
            let tx = s.txs[i].clone();
            let p = s.profiles[&user_id].clone();
            return Applied { tx, before: p.clone(), after: p, duplicate: true };
        }
        let p = s.profiles.entry(user_id).or_insert_with(|| Profile { user_id, ..Default::default() });
        let before = p.clone();

        let requested = outcome.delta();
        let new_points = (p.points as i64 + requested).max(0) as u64;
        let applied = new_points as i64 - p.points as i64;

        p.points = new_points;
        p.xp += outcome.points as u64;
        p.plays += 1;
        p.last_played_unix = now;
        if outcome.win {
            p.wins += 1;
            p.win_streak += 1;
            p.loss_streak = 0;
            p.best_win = p.best_win.max(outcome.points);
        } else {
            p.loss_streak += 1;
            p.win_streak = 0;
            p.worst_loss = p.worst_loss.max(outcome.points);
        }
        let after = p.clone();

        let tx = Tx {
            id: s.txs.len() as u64 + 1,
            user_id,
            key: key.to_owned(),
            delta_requested: requested,
            delta_applied: applied,
            story: story.to_owned(),
            at: now,
        };
        let idx = s.txs.len();
        s.by_key.insert(key.to_owned(), idx);
        s.txs.push(tx.clone());
        Applied { tx, before, after, duplicate: false }
    }

    fn profile(&self, user_id: u64) -> Profile {
        self.0.lock().unwrap().profiles.get(&user_id).cloned().unwrap_or(Profile { user_id, ..Default::default() })
    }

    fn top(&self, limit: usize) -> Vec<Profile> {
        let s = self.0.lock().unwrap();
        let mut v: Vec<Profile> = s.profiles.values().filter(|p| p.plays > 0).cloned().collect();
        v.sort_by(|a, b| b.points.cmp(&a.points).then(a.user_id.cmp(&b.user_id)));
        v.truncate(limit);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::Tier;
    use std::sync::Arc;

    fn o(win: bool, points: u32) -> Outcome {
        Outcome { win, tier: Tier::Small, points }
    }

    #[test]
    fn duplicate_key_is_not_applied_twice() {
        let l = MemoryLedger::default();
        let a = l.apply(1, "k", o(true, 100), "s", 10);
        let b = l.apply(1, "k", o(true, 100), "s", 10);
        assert!(!a.duplicate && b.duplicate);
        assert_eq!(l.profile(1).points, 100);
        assert_eq!(l.transactions().len(), 1);
    }

    #[test]
    fn loss_never_goes_below_zero_but_xp_grows() {
        let l = MemoryLedger::default();
        l.apply(1, "a", o(true, 30), "s", 1);
        let r = l.apply(1, "b", o(false, 200), "s", 2);
        assert_eq!(r.after.points, 0);
        assert_eq!(r.tx.delta_requested, -200);
        assert_eq!(r.tx.delta_applied, -30);
        assert_eq!(r.after.xp, 230);
    }

    #[test]
    fn cooldown_is_atomic_under_parallel_clicks() {
        let l = Arc::new(MemoryLedger::default());
        let granted: usize = (0..32)
            .map(|_| {
                let l = l.clone();
                std::thread::spawn(move || l.reserve_play(7, 1000, 30).is_ok())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap() as usize)
            .sum();
        assert_eq!(granted, 1, "из 32 одновременных кликов слот получает ровно один");
        l.apply(7, "x", o(true, 10), "s", 1000);
        assert_eq!(l.reserve_play(7, 1010, 30), Err(LedgerError::Cooldown(20)));
        assert!(l.reserve_play(7, 1030, 30).is_ok());
    }

    #[test]
    fn balance_equals_sum_of_applied_deltas() {
        let l = MemoryLedger::default();
        for i in 0..200u32 {
            l.apply(1, &format!("k{i}"), o(i % 3 != 0, 10 + i), "s", i as u64);
        }
        let sum: i64 = l.transactions().iter().map(|t| t.delta_applied).sum();
        assert_eq!(l.profile(1).points as i64, sum);
    }
}

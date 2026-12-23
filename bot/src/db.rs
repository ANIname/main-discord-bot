//! Хранилище: SQLite (WAL, synchronous=FULL). Один `Connection` под `Mutex` = одна транзакция за раз.
//! Очки меняются только внутри SQL-транзакции вместе с записью журнала; повтор по ключу ничего не начисляет.

use std::path::Path;
use std::sync::{Arc, Mutex};

use luck::ledger::{Applied, Ledger, LedgerError, Tx};
use luck::outcome::Outcome;
use luck::profile::Profile;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS luck_players (
  user_id INTEGER PRIMARY KEY,
  points INTEGER NOT NULL DEFAULT 0 CHECK (points >= 0),
  xp INTEGER NOT NULL DEFAULT 0,
  plays INTEGER NOT NULL DEFAULT 0,
  wins INTEGER NOT NULL DEFAULT 0,
  win_streak INTEGER NOT NULL DEFAULT 0,
  loss_streak INTEGER NOT NULL DEFAULT 0,
  best_win INTEGER NOT NULL DEFAULT 0,
  worst_loss INTEGER NOT NULL DEFAULT 0,
  last_played_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS luck_tx (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL REFERENCES luck_players(user_id),
  idem_key TEXT NOT NULL UNIQUE,
  delta_requested INTEGER NOT NULL,
  delta_applied INTEGER NOT NULL,
  story TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS welcomed (
  guild_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (guild_id, user_id)
);
CREATE TABLE IF NOT EXISTS bot_messages (
  guild_id INTEGER NOT NULL,
  kind TEXT NOT NULL,
  channel_id INTEGER NOT NULL,
  message_id INTEGER NOT NULL,
  content_hash INTEGER NOT NULL,
  PRIMARY KEY (guild_id, kind)
);
CREATE TABLE IF NOT EXISTS lr_tokens (
  user_id INTEGER PRIMARY KEY,
  refresh_token TEXT NOT NULL,
  username TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS claims (
  key TEXT PRIMARY KEY,
  at INTEGER NOT NULL
);
";

/// Дёшево клонируется (Arc внутри).
#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredMessage {
    pub channel_id: u64,
    pub message_id: u64,
    pub content_hash: u64,
}

impl Store {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(c: Connection) -> anyhow::Result<Self> {
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "synchronous", "FULL")?;
        c.pragma_update(None, "foreign_keys", "ON")?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch(SCHEMA)?;
        Ok(Self(Arc::new(Mutex::new(c))))
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        // Отравленный мьютекс: паника другой задачи не должна блокировать бота навсегда.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// true только для первого вызова по паре (сервер, участник): дальше приветствие не повторяется никогда.
    pub fn claim_welcome(&self, guild: u64, user: u64, now: u64) -> bool {
        self.conn()
            .execute(
                "INSERT OR IGNORE INTO welcomed (guild_id, user_id, at) VALUES (?1, ?2, ?3)",
                params![guild as i64, user as i64, now as i64],
            )
            .map(|n| n == 1)
            .unwrap_or(false)
    }

    /// Снять отметку, если отправка приветствия не удалась (чтобы не потерять его навсегда).
    pub fn unclaim_welcome(&self, guild: u64, user: u64) {
        let _ = self.conn().execute(
            "DELETE FROM welcomed WHERE guild_id = ?1 AND user_id = ?2",
            params![guild as i64, user as i64],
        );
    }

    /// Одноразовая отметка по строковому ключу (id сообщения с кнопками и т.п.). true — отметили впервые.
    pub fn claim(&self, key: &str, now: u64) -> bool {
        self.conn()
            .execute("INSERT OR IGNORE INTO claims (key, at) VALUES (?1, ?2)", params![key, now as i64])
            .map(|n| n == 1)
            .unwrap_or(false)
    }

    pub fn stored_message(&self, guild: u64, kind: &str) -> Option<StoredMessage> {
        self.conn()
            .query_row(
                "SELECT channel_id, message_id, content_hash FROM bot_messages WHERE guild_id = ?1 AND kind = ?2",
                params![guild as i64, kind],
                |r| {
                    Ok(StoredMessage {
                        channel_id: r.get::<_, i64>(0)? as u64,
                        message_id: r.get::<_, i64>(1)? as u64,
                        content_hash: r.get::<_, i64>(2)? as u64,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn save_message(&self, guild: u64, kind: &str, m: StoredMessage) {
        let _ = self.conn().execute(
            "INSERT INTO bot_messages (guild_id, kind, channel_id, message_id, content_hash)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(guild_id, kind) DO UPDATE SET channel_id = ?3, message_id = ?4, content_hash = ?5",
            params![guild as i64, kind, m.channel_id as i64, m.message_id as i64, m.content_hash as i64],
        );
    }

    /// Атомарный расчёт ставки без роли модели: баланс не уходит ниже нуля, повтор по ключу ничего не меняет.
    /// Возвращает применённую дельту и новый баланс; `None` — ставка больше баланса (ничего не изменено).
    pub fn settle_bet(&self, user: u64, key: &str, stake: u64, win: Option<bool>, now: u64) -> Option<(i64, u64)> {
        let mut c = self.conn();
        let tx = c.transaction().ok()?;
        ensure_player(&tx, user);
        let points: i64 = tx
            .query_row("SELECT points FROM luck_players WHERE user_id = ?1", [user as i64], |r| r.get(0))
            .ok()?;
        let seen = tx
            .query_row("SELECT 1 FROM luck_tx WHERE idem_key = ?1", [key], |r| r.get::<_, i64>(0))
            .optional()
            .ok()?
            .is_some();
        if !seen && (stake as i64) > points {
            return None;
        }
        let delta = match win {
            Some(true) => stake as i64,
            Some(false) => -(stake as i64),
            None => 0,
        };
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO luck_tx (user_id, idem_key, delta_requested, delta_applied, story, at)
                 VALUES (?1, ?2, ?3, ?3, 'rps', ?4)",
                params![user as i64, key, delta, now as i64],
            )
            .ok()?;
        if inserted == 1 {
            tx.execute(
                "UPDATE luck_players SET points = points + ?2, xp = xp + ?3 WHERE user_id = ?1",
                params![user as i64, delta, delta.abs()],
            )
            .ok()?;
        }
        let (applied, now_points): (i64, i64) = if inserted == 1 {
            (delta, points + delta)
        } else {
            (
                tx.query_row("SELECT delta_applied FROM luck_tx WHERE idem_key = ?1", [key], |r| r.get(0)).ok()?,
                points,
            )
        };
        tx.commit().ok()?;
        Some((applied, now_points as u64))
    }

    /// Начисление (ежедневные очки, пересчёт при запуске): через журнал с ключом, повтор с тем же ключом ничего не делает.
    /// Возвращает true, если начислено сейчас.
    pub fn grant(&self, user: u64, key: &str, amount: u64, now: u64) -> bool {
        let mut c = self.conn();
        let Ok(tx) = c.transaction() else { return false };
        ensure_player(&tx, user);
        let applied = tx
            .execute(
                "INSERT OR IGNORE INTO luck_tx (user_id, idem_key, delta_requested, delta_applied, story, at)
                 VALUES (?1, ?2, ?3, ?3, 'grant', ?4)",
                params![user as i64, key, amount as i64, now as i64],
            )
            .map(|n| n == 1)
            .unwrap_or(false);
        if applied {
            let _ = tx.execute("UPDATE luck_players SET points = points + ?2 WHERE user_id = ?1", params![user as i64, amount as i64]);
        }
        tx.commit().is_ok() && applied
    }

    /// Очки для Linked Roles. `None` — игрок ни разу не играл. Место = 1 + число игроков с большим балансом (играли хотя бы раз).
    pub fn lr_score(&self, user: u64, top_n: i64) -> Option<linked_roles_example::Score> {
        let c = self.conn();
        let (points, plays, wins): (i64, i64, i64) = c
            .query_row("SELECT points, plays, wins FROM luck_players WHERE user_id = ?1", [user as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()
            .ok()??;
        if plays == 0 {
            return None;
        }
        let ahead: i64 = c
            .query_row("SELECT COUNT(*) FROM luck_players WHERE plays > 0 AND points > ?1", [points], |r| r.get(0))
            .ok()?;
        let rank = ahead + 1;
        Some(linked_roles_example::Score { points, rank, games: plays, wins, top_player: rank <= top_n })
    }

    pub fn lr_tokens(&self) -> Vec<(u64, String, String)> {
        let c = self.conn();
        let Ok(mut st) = c.prepare("SELECT user_id, refresh_token, username FROM lr_tokens") else { return vec![] };
        st.query_map([], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?, r.get(2)?))).map(|it| it.filter_map(Result::ok).collect()).unwrap_or_default()
    }

    pub fn lr_put_token(&self, user: u64, refresh: &str, username: &str, now: u64) -> bool {
        self.conn()
            .execute(
                "INSERT INTO lr_tokens (user_id, refresh_token, username, at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(user_id) DO UPDATE SET refresh_token = ?2, username = ?3, at = ?4",
                params![user as i64, refresh, username, now as i64],
            )
            .is_ok()
    }

    pub fn lr_delete_token(&self, user: u64) {
        let _ = self.conn().execute("DELETE FROM lr_tokens WHERE user_id = ?1", [user as i64]);
    }

    /// Инвариант: баланс равен сумме применённых дельт. Пустой список = всё сходится.
    #[cfg(test)]
    pub fn broken_balances(&self) -> Vec<u64> {
        let c = self.conn();
        let mut st = c
            .prepare(
                "SELECT p.user_id FROM luck_players p LEFT JOIN luck_tx t ON t.user_id = p.user_id
                 GROUP BY p.user_id HAVING p.points <> COALESCE(SUM(t.delta_applied), 0)",
            )
            .expect("sql");
        st.query_map([], |r| r.get::<_, i64>(0)).expect("sql").filter_map(Result::ok).map(|v| v as u64).collect()
    }
}

fn ensure_player(tx: &Transaction, user: u64) {
    let _ = tx.execute("INSERT OR IGNORE INTO luck_players (user_id) VALUES (?1)", [user as i64]);
}

fn row_profile(r: &rusqlite::Row) -> rusqlite::Result<Profile> {
    Ok(Profile {
        user_id: r.get::<_, i64>(0)? as u64,
        points: r.get::<_, i64>(1)? as u64,
        xp: r.get::<_, i64>(2)? as u64,
        plays: r.get::<_, i64>(3)? as u32,
        wins: r.get::<_, i64>(4)? as u32,
        win_streak: r.get::<_, i64>(5)? as u32,
        loss_streak: r.get::<_, i64>(6)? as u32,
        best_win: r.get::<_, i64>(7)? as u32,
        worst_loss: r.get::<_, i64>(8)? as u32,
        last_played_unix: r.get::<_, i64>(9)? as u64,
    })
}

const COLS: &str = "user_id, points, xp, plays, wins, win_streak, loss_streak, best_win, worst_loss, last_played_at";

fn load(tx: &Connection, user: u64) -> Profile {
    tx.query_row(&format!("SELECT {COLS} FROM luck_players WHERE user_id = ?1"), [user as i64], row_profile)
        .optional()
        .ok()
        .flatten()
        .unwrap_or(Profile { user_id: user, ..Default::default() })
}

impl Ledger for Store {
    fn reserve_play(&self, user_id: u64, now: u64, cooldown_secs: u64) -> Result<Profile, LedgerError> {
        let mut c = self.conn();
        let tx = c.transaction().expect("begin");
        ensure_player(&tx, user_id);
        // Атомарно: слот занимает только тот, чей UPDATE нашёл строку вне кулдауна.
        let took = tx
            .execute(
                "UPDATE luck_players SET last_played_at = ?2
                 WHERE user_id = ?1 AND (last_played_at = 0 OR last_played_at + ?3 <= ?2)",
                params![user_id as i64, now as i64, cooldown_secs as i64],
            )
            .expect("update");
        if took == 0 {
            let last: i64 = tx
                .query_row("SELECT last_played_at FROM luck_players WHERE user_id = ?1", [user_id as i64], |r| r.get(0))
                .expect("select");
            return Err(LedgerError::Cooldown((last as u64 + cooldown_secs).saturating_sub(now)));
        }
        let p = load(&tx, user_id);
        tx.commit().expect("commit");
        Ok(p)
    }

    fn apply(&self, user_id: u64, key: &str, outcome: Outcome, story: &str, now: u64) -> Applied {
        let mut c = self.conn();
        let tx = c.transaction().expect("begin");
        ensure_player(&tx, user_id);
        let before = load(&tx, user_id);
        let requested = outcome.delta();
        let applied = (before.points as i64 + requested).max(0) - before.points as i64;
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO luck_tx (user_id, idem_key, delta_requested, delta_applied, story, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![user_id as i64, key, requested, applied, story, now as i64],
            )
            .expect("insert");
        if inserted == 0 {
            let t = tx
                .query_row(
                    "SELECT id, delta_requested, delta_applied, story, at FROM luck_tx WHERE idem_key = ?1",
                    [key],
                    |r| {
                        Ok(Tx {
                            id: r.get::<_, i64>(0)? as u64,
                            user_id,
                            key: key.to_owned(),
                            delta_requested: r.get(1)?,
                            delta_applied: r.get(2)?,
                            story: r.get(3)?,
                            at: r.get::<_, i64>(4)? as u64,
                        })
                    },
                )
                .expect("duplicate key must exist");
            return Applied { tx: t, before: before.clone(), after: before, duplicate: true };
        }
        let id = tx.last_insert_rowid() as u64;
        let (win_add, best, worst) = if outcome.win { (1, outcome.points as i64, 0) } else { (0, 0, outcome.points as i64) };
        tx.execute(
            "UPDATE luck_players SET
               points = max(points + ?2, 0),
               xp = xp + ?3,
               plays = plays + 1,
               wins = wins + ?4,
               win_streak = CASE WHEN ?4 = 1 THEN win_streak + 1 ELSE 0 END,
               loss_streak = CASE WHEN ?4 = 1 THEN 0 ELSE loss_streak + 1 END,
               best_win = max(best_win, ?5),
               worst_loss = max(worst_loss, ?6),
               last_played_at = ?7
             WHERE user_id = ?1",
            params![user_id as i64, requested, outcome.points as i64, win_add, best, worst, now as i64],
        )
        .expect("update");
        let after = load(&tx, user_id);
        tx.commit().expect("commit");
        let t = Tx { id, user_id, key: key.to_owned(), delta_requested: requested, delta_applied: applied, story: story.to_owned(), at: now };
        Applied { tx: t, before, after, duplicate: false }
    }

    fn profile(&self, user_id: u64) -> Profile {
        load(&self.conn(), user_id)
    }

    fn top(&self, limit: usize) -> Vec<Profile> {
        let c = self.conn();
        let mut st = c
            .prepare(&format!("SELECT {COLS} FROM luck_players WHERE plays > 0 ORDER BY points DESC, user_id ASC LIMIT ?1"))
            .expect("sql");
        st.query_map([limit as i64], row_profile).expect("sql").filter_map(Result::ok).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luck::outcome::Tier;

    #[test]
    fn linked_roles_rank_and_tokens() {
        let s = Store::memory().unwrap();
        assert!(s.lr_score(1, 13).is_none(), "кто не играл, тот без места");
        for (u, pts) in [(1u64, 50u64), (2, 100), (3, 100)] {
            assert!(s.grant(u, &format!("g{u}"), pts, 1));
            let _ = s.conn().execute("UPDATE luck_players SET plays = 1 WHERE user_id = ?1", [u as i64]);
        }
        assert_eq!(s.lr_score(2, 13).unwrap().rank, 1);
        assert_eq!(s.lr_score(3, 13).unwrap().rank, 1, "равные очки делят место");
        let low = s.lr_score(1, 2).unwrap();
        assert_eq!((low.rank, low.top_player), (3, false));
        assert!(s.lr_put_token(1, "r1", "a", 1) && s.lr_put_token(1, "r2", "a", 2));
        assert_eq!(s.lr_tokens(), vec![(1, "r2".to_string(), "a".to_string())]);
        s.lr_delete_token(1);
        assert!(s.lr_tokens().is_empty());
    }

    fn o(win: bool, points: u32) -> Outcome {
        Outcome { win, tier: Tier::Small, points }
    }

    #[test]
    fn duplicate_key_is_not_applied_twice() {
        let s = Store::memory().unwrap();
        let a = s.apply(1, "k", o(true, 100), "s", 10);
        let b = s.apply(1, "k", o(true, 100), "s", 10);
        assert!(!a.duplicate && b.duplicate);
        assert_eq!(s.profile(1).points, 100);
        assert!(s.broken_balances().is_empty());
    }

    #[test]
    fn loss_never_goes_below_zero_and_balance_matches_journal() {
        let s = Store::memory().unwrap();
        s.apply(1, "a", o(true, 30), "s", 1);
        let r = s.apply(1, "b", o(false, 200), "s", 2);
        assert_eq!((r.after.points, r.tx.delta_applied, r.after.xp), (0, -30, 230));
        for i in 0..100u32 {
            s.apply(1, &format!("k{i}"), o(i % 3 != 0, 10 + i), "s", 3 + i as u64);
        }
        assert!(s.broken_balances().is_empty());
    }

    #[test]
    fn cooldown_is_atomic_under_parallel_clicks() {
        let s = Store::memory().unwrap();
        let granted: usize = (0..16)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || s.reserve_play(7, 1000, 30).is_ok())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap() as usize)
            .sum();
        assert_eq!(granted, 1);
        assert_eq!(s.reserve_play(7, 1010, 30), Err(LedgerError::Cooldown(20)));
        assert!(s.reserve_play(7, 1030, 30).is_ok());
    }

    #[test]
    fn top_sorts_by_points() {
        let s = Store::memory().unwrap();
        s.apply(1, "a", o(true, 10), "s", 1);
        s.apply(2, "b", o(true, 50), "s", 1);
        let t = s.top(10);
        assert_eq!(t.iter().map(|p| p.user_id).collect::<Vec<_>>(), vec![2, 1]);
    }

    #[test]
    fn bet_is_atomic_idempotent_and_limited_by_balance() {
        let s = Store::memory().unwrap();
        s.grant(5, "g", 100, 1);
        assert_eq!(s.settle_bet(5, "i1", 500, Some(true), 2), None, "ставка больше баланса");
        assert_eq!(s.settle_bet(5, "i2", 40, Some(false), 2), Some((-40, 60)));
        assert_eq!(s.settle_bet(5, "i2", 40, Some(false), 2).map(|x| x.0), Some(-40), "повтор ключа не списывает");
        assert_eq!(s.profile(5).points, 60);
        assert!(s.broken_balances().is_empty());
    }

    #[test]
    fn welcome_claim_is_once_per_member() {
        let s = Store::memory().unwrap();
        assert!(s.claim_welcome(1, 2, 10));
        assert!(!s.claim_welcome(1, 2, 20));
        assert!(s.claim_welcome(1, 3, 20));
        s.unclaim_welcome(1, 3);
        assert!(s.claim_welcome(1, 3, 30));
    }
}

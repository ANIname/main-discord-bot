//! Игра «Удача» с нуля: очки, уровень, серия, редкость выпавшего. Чистая логика без Discord.
//!
//! Урок из старого бота: очки читались, прибавлялись в коде и писались обратно (гонка).
//! Здесь любое изменение очков идёт через `Store::apply`, под одним замком; в Postgres
//! это один `UPDATE … SET points = points + $1 … RETURNING points` в транзакции.

use rand::Rng;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rarity {
    Miss,
    Common,
    Rare,
    Epic,
    Legendary,
}

impl Rarity {
    /// (вес в тысячных, множитель ставки). Ожидание = Σ вес·множитель / 1000.
    pub const TABLE: [(Rarity, u32, u32); 5] = [
        (Rarity::Miss, 550, 0),
        (Rarity::Common, 300, 1),
        (Rarity::Rare, 100, 3),
        (Rarity::Epic, 45, 6),
        (Rarity::Legendary, 5, 20),
    ];
    pub fn mult(self) -> u32 {
        Self::TABLE.iter().find(|t| t.0 == self).unwrap().2
    }
    pub fn name(self) -> &'static str {
        match self {
            Rarity::Miss => "Мимо",
            Rarity::Common => "Обычная",
            Rarity::Rare => "Редкая",
            Rarity::Epic => "Эпическая",
            Rarity::Legendary => "Легендарная",
        }
    }
    pub fn emoji(self) -> &'static str {
        match self {
            Rarity::Miss => "🌫️",
            Rarity::Common => "🍀",
            Rarity::Rare => "💠",
            Rarity::Epic => "🔮",
            Rarity::Legendary => "🌟",
        }
    }
    /// Цвет полосы Container.
    pub fn color(self) -> u32 {
        match self {
            Rarity::Miss => 0x6B7280,
            Rarity::Common => 0x22C55E,
            Rarity::Rare => 0x3B82F6,
            Rarity::Epic => 0xA855F7,
            Rarity::Legendary => 0xF59E0B,
        }
    }
}

/// Ожидаемый множитель возврата ставки (< 1: казино не должно быть источником очков).
pub fn expected_return() -> f64 {
    Rarity::TABLE
        .iter()
        .map(|(_, w, m)| (*w as f64) * (*m as f64))
        .sum::<f64>()
        / 1000.0
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub rarity: Rarity,
    pub bet: i64,
    /// Чистое изменение очков (выигрыш − ставка).
    pub delta: i64,
}

pub fn spin(rng: &mut impl Rng, bet: i64) -> Outcome {
    let roll = rng.gen_range(0..1000u32);
    let mut acc = 0;
    let mut rarity = Rarity::Miss;
    for (r, w, _) in Rarity::TABLE {
        acc += w;
        if roll < acc {
            rarity = r;
            break;
        }
    }
    Outcome {
        rarity,
        bet,
        delta: bet * rarity.mult() as i64 - bet,
    }
}

pub const BETS: [i64; 3] = [1, 5, 10];

/// Уровень растёт квадратично: до уровня n нужно 10·n² очков в сумме заработанных.
pub fn level(total_earned: i64) -> (u32, i64, i64) {
    let mut lvl = 0u32;
    while 10 * ((lvl + 1) as i64).pow(2) <= total_earned {
        lvl += 1;
    }
    let floor = 10 * (lvl as i64).pow(2);
    let next = 10 * ((lvl + 1) as i64).pow(2);
    (lvl, total_earned - floor, next - floor)
}

pub fn title(lvl: u32) -> &'static str {
    match lvl {
        0..=1 => "Новичок",
        2..=4 => "Искатель",
        5..=9 => "Счастливчик",
        10..=19 => "Фортуна",
        _ => "Легенда",
    }
}

pub fn bar(into: i64, need: i64, width: usize) -> String {
    let filled = ((into as f64 / need.max(1) as f64) * width as f64).round() as usize;
    format!(
        "{}{}",
        "▰".repeat(filled.min(width)),
        "▱".repeat(width - filled.min(width))
    )
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub user_id: u64,
    pub name: String,
    pub points: i64,
    pub total_earned: i64,
    pub spins: u32,
    pub wins: u32,
    pub streak: u32,
    pub best_streak: u32,
    pub best: Option<Rarity2>,
}

/// Лучшая редкость хранится числом, чтобы Profile оставался `Default`.
pub type Rarity2 = u8;

pub fn rarity_rank(r: Rarity) -> u8 {
    Rarity::TABLE.iter().position(|t| t.0 == r).unwrap() as u8
}
pub fn rarity_from_rank(n: u8) -> Rarity {
    Rarity::TABLE[n as usize].0
}

#[derive(Debug, PartialEq)]
pub enum SpinError {
    NoPoints,
    Cooldown(Duration),
}

pub const START_POINTS: i64 = 20;
pub const COOLDOWN: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Store {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    users: HashMap<u64, Profile>,
    last_spin: HashMap<u64, Instant>,
}

impl Store {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn profile(&self, user_id: u64, name: &str) -> Profile {
        let mut g = self.inner.lock().unwrap();
        g.users
            .entry(user_id)
            .or_insert_with(|| fresh(user_id, name))
            .clone()
    }

    /// Крутит и применяет результат атомарно: проверка очков и запись под одним замком.
    pub fn spin(
        &self,
        rng: &mut impl Rng,
        user_id: u64,
        name: &str,
        bet: i64,
    ) -> Result<(Outcome, Profile), SpinError> {
        let mut g = self.inner.lock().unwrap();
        if let Some(t) = g.last_spin.get(&user_id) {
            if t.elapsed() < COOLDOWN {
                return Err(SpinError::Cooldown(COOLDOWN - t.elapsed()));
            }
        }
        let p = g
            .users
            .entry(user_id)
            .or_insert_with(|| fresh(user_id, name));
        if p.points < bet {
            return Err(SpinError::NoPoints);
        }
        let o = spin(rng, bet);
        p.name = name.into();
        p.points += o.delta;
        p.spins += 1;
        if o.delta > 0 {
            p.total_earned += o.delta;
            p.wins += 1;
            p.streak += 1;
            p.best_streak = p.best_streak.max(p.streak);
        } else if o.delta < 0 {
            p.streak = 0;
        }
        let rank = rarity_rank(o.rarity);
        p.best = Some(p.best.map_or(rank, |b| b.max(rank)));
        let snapshot = p.clone();
        g.last_spin.insert(user_id, Instant::now());
        Ok((o, snapshot))
    }

    /// Универсальное начисление (камень-ножницы-бумага, ежедневное очко…).
    pub fn apply(&self, user_id: u64, name: &str, delta: i64) -> Profile {
        let mut g = self.inner.lock().unwrap();
        let p = g
            .users
            .entry(user_id)
            .or_insert_with(|| fresh(user_id, name));
        p.points = (p.points + delta).max(0);
        if delta > 0 {
            p.total_earned += delta;
        }
        p.clone()
    }

    pub fn top(&self, limit: usize) -> Vec<Profile> {
        let g = self.inner.lock().unwrap();
        let mut v: Vec<Profile> = g.users.values().cloned().collect();
        v.sort_by(|a, b| {
            b.total_earned
                .cmp(&a.total_earned)
                .then(b.points.cmp(&a.points))
                .then(a.user_id.cmp(&b.user_id))
        });
        v.truncate(limit);
        v
    }

    pub fn rank_of(&self, user_id: u64) -> Option<usize> {
        let all = self.top(usize::MAX);
        all.iter().position(|p| p.user_id == user_id).map(|i| i + 1)
    }
}

fn fresh(user_id: u64, name: &str) -> Profile {
    Profile {
        user_id,
        name: name.into(),
        points: START_POINTS,
        total_earned: START_POINTS,
        ..Default::default()
    }
}

/// Хайку к результату. В бою реализация ходит в API Claude (Haiku) с таймаутом ~2 с
/// и ПОСЛЕ отложенного ответа (type 6/5), а при ошибке молча берёт запасной текст.
pub trait Haiku: Send + Sync {
    fn for_outcome(&self, o: &Outcome, who: &str) -> String;
}

pub struct StaticHaiku;

impl Haiku for StaticHaiku {
    fn for_outcome(&self, o: &Outcome, who: &str) -> String {
        let poem = match o.rarity {
            Rarity::Miss => "Ветер пуст и тих,\nмонета легла ребром —\nзавтра повезёт.",
            Rarity::Common => "Тёплый ровный свет,\nставка вернулась домой.\nМир не обманул.",
            Rarity::Rare => "Синий огонёк\nвспыхнул в ладонях ночи —\nтроекратный звон.",
            Rarity::Epic => "Дым и фиолет,\nсудьба шепчет «ещё раз»,\nа очки растут.",
            Rarity::Legendary => "Золото небес\nпадает на {who} дождём.\nТишина. И взрыв.",
        };
        poem.replace("{who}", who)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, SeedableRng};

    #[test]
    fn expected_return_is_fair_but_not_generous() {
        let e = expected_return();
        assert!((0.9..1.0).contains(&e), "ожидание {e}");
    }

    #[test]
    fn weights_sum_to_1000() {
        assert_eq!(Rarity::TABLE.iter().map(|t| t.1).sum::<u32>(), 1000);
    }

    #[test]
    fn simulated_rtp_close_to_theory() {
        let mut rng = StdRng::seed_from_u64(7);
        let n = 200_000;
        let returned: i64 = (0..n).map(|_| spin(&mut rng, 10).delta + 10).sum();
        let rtp = returned as f64 / (n as f64 * 10.0);
        assert!((rtp - expected_return()).abs() < 0.03, "rtp {rtp}");
    }

    #[test]
    fn level_curve() {
        assert_eq!(level(0).0, 0);
        assert_eq!(level(10).0, 1);
        assert_eq!(level(40).0, 2);
        assert_eq!(level(39).0, 1);
    }

    #[test]
    fn cannot_bet_more_than_balance_and_cooldown_works() {
        let s = Store::new();
        let mut rng = StdRng::seed_from_u64(1);
        assert!(s.spin(&mut rng, 1, "a", 10).is_ok());
        assert!(matches!(
            s.spin(&mut rng, 1, "a", 1),
            Err(SpinError::Cooldown(_))
        ));
        let s2 = Store::new();
        s2.apply(2, "b", -S_ALL);
        assert_eq!(
            s2.spin(&mut rng, 2, "b", 1).unwrap_err(),
            SpinError::NoPoints
        );
    }
    const S_ALL: i64 = 1_000;

    #[test]
    fn concurrent_apply_loses_nothing() {
        use std::sync::Arc;
        let s = Arc::new(Store::new());
        s.profile(9, "x");
        let hs: Vec<_> = (0..8)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || {
                    for _ in 0..1000 {
                        s.apply(9, "x", 1);
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(s.profile(9, "x").points, START_POINTS + 8000);
    }
}

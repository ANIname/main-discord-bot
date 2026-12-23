//! Исход партии решает КОД, а не модель. Модель только рассказывает историю.
//! Так лимит очков, шанс 50/50 и «жалость» после серии проигрышей проверяемы тестами.

use rand::Rng;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Tiny,
    Small,
    Medium,
    Big,
    Jackpot,
}

impl Tier {
    /// Диапазон очков (включительно) и вес при броске.
    const TABLE: [(Tier, u32, u32, u32); 5] = [
        (Tier::Tiny, 10, 40, 40),
        (Tier::Small, 41, 120, 30),
        (Tier::Medium, 121, 300, 20),
        (Tier::Big, 301, 700, 9),
        (Tier::Jackpot, 1000, 1000, 1),
    ];

    pub fn hint_ru(self) -> &'static str {
        match self {
            Tier::Tiny => "мелочь, почти незаметное событие",
            Tier::Small => "небольшое происшествие",
            Tier::Medium => "заметное событие",
            Tier::Big => "крупное, яркое событие",
            Tier::Jackpot => "легендарное событие, о котором будут рассказывать годами",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tier::Tiny => "Мелочь",
            Tier::Small => "Малое",
            Tier::Medium => "Заметное",
            Tier::Big => "Крупное",
            Tier::Jackpot => "ДЖЕКПОТ",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub win: bool,
    pub tier: Tier,
    /// Всегда > 0; знак задаёт `win`.
    pub points: u32,
}

impl Outcome {
    pub fn delta(&self) -> i64 {
        if self.win { self.points as i64 } else { -(self.points as i64) }
    }
}

/// После стольких проигрышей подряд шанс выигрыша растёт («жалость», чтобы игра не бесила).
pub const PITY_AFTER: u32 = 3;
pub const WIN_CHANCE: f64 = 0.5;
pub const PITY_WIN_CHANCE: f64 = 0.7;

/// `loss_streak` — сколько проигрышей подряд у игрока.
pub fn roll(rng: &mut impl Rng, loss_streak: u32) -> Outcome {
    let chance = if loss_streak >= PITY_AFTER { PITY_WIN_CHANCE } else { WIN_CHANCE };
    let win = rng.random_bool(chance);
    let total: u32 = Tier::TABLE.iter().map(|t| t.3).sum();
    let mut pick = rng.random_range(0..total);
    for (tier, lo, hi, weight) in Tier::TABLE {
        if pick < weight {
            return Outcome { win, tier, points: rng.random_range(lo..=hi) };
        }
        pick -= weight;
    }
    unreachable!("pick < total")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn points_always_in_tier_range() {
        let mut rng = StdRng::seed_from_u64(1);
        for _ in 0..20_000 {
            let o = roll(&mut rng, 0);
            let (_, lo, hi, _) = Tier::TABLE.iter().find(|t| t.0 == o.tier).copied().unwrap();
            assert!((lo..=hi).contains(&o.points));
        }
    }

    #[test]
    fn fair_without_pity_and_kinder_with_it() {
        let mut rng = StdRng::seed_from_u64(2);
        let wins = |streak, rng: &mut StdRng| (0..20_000).filter(|_| roll(rng, streak).win).count() as f64 / 20_000.0;
        assert!((wins(0, &mut rng) - 0.5).abs() < 0.02);
        assert!((wins(PITY_AFTER, &mut rng) - 0.7).abs() < 0.02);
    }
}

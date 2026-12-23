//! Профиль игрока: очки (кошелёк) и опыт (только растёт) — уровень не падает от проигрышей.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub user_id: u64,
    /// Кошелёк. Не уходит ниже 0.
    pub points: u64,
    /// Опыт = сумма модулей всех сдвигов. Определяет уровень.
    pub xp: u64,
    pub plays: u32,
    pub wins: u32,
    pub win_streak: u32,
    pub loss_streak: u32,
    pub best_win: u32,
    pub worst_loss: u32,
    pub last_played_unix: u64,
}

const XP_PER_LEVEL_UNIT: u64 = 150;

pub fn level_for(xp: u64) -> u32 {
    ((xp / XP_PER_LEVEL_UNIT) as f64).sqrt() as u32 + 1
}

/// Опыт, с которого начинается уровень.
fn xp_floor(level: u32) -> u64 {
    ((level - 1) as u64).pow(2) * XP_PER_LEVEL_UNIT
}

impl Profile {
    pub fn level(&self) -> u32 {
        level_for(self.xp)
    }

    /// (набрано в текущем уровне, нужно до следующего)
    pub fn level_progress(&self) -> (u64, u64) {
        let l = self.level();
        (self.xp - xp_floor(l), xp_floor(l + 1) - xp_floor(l))
    }

    pub fn title(&self) -> &'static str {
        match self.level() {
            1..=2 => "Новичок",
            3..=4 => "Везунчик",
            5..=7 => "Азартный",
            8..=11 => "Баловень судьбы",
            _ => "Легенда удачи",
        }
    }

    pub fn win_rate_percent(&self) -> u32 {
        if self.plays == 0 { 0 } else { self.wins * 100 / self.plays }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_grow_and_never_overlap() {
        assert_eq!(level_for(0), 1);
        assert_eq!(level_for(149), 1);
        assert_eq!(level_for(150), 2);
        assert_eq!(level_for(599), 2);
        assert_eq!(level_for(600), 3);
        let p = Profile { xp: 300, ..Default::default() };
        assert_eq!(p.level(), 2);
        assert_eq!(p.level_progress(), (150, 450));
    }
}

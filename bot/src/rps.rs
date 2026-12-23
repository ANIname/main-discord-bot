//! Камень-ножницы-бумага против бота. Чистая логика; ставки считает `Store::settle_bet`.

use rand::Rng;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Rock,
    Paper,
    Scissors,
}

pub const MAX_STAKE: u64 = 100;

impl Hand {
    pub fn parse(s: &str) -> Option<Hand> {
        match s {
            "rock" => Some(Hand::Rock),
            "paper" => Some(Hand::Paper),
            "scissors" => Some(Hand::Scissors),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Hand::Rock => "rock",
            Hand::Paper => "paper",
            Hand::Scissors => "scissors",
        }
    }
    pub fn emoji(self) -> &'static str {
        match self {
            Hand::Rock => "🪨",
            Hand::Paper => "📄",
            Hand::Scissors => "✂️",
        }
    }
    pub fn random(rng: &mut impl Rng) -> Hand {
        [Hand::Rock, Hand::Paper, Hand::Scissors][rng.random_range(0..3)]
    }
    fn beats(self, o: Hand) -> bool {
        matches!((self, o), (Hand::Rock, Hand::Scissors) | (Hand::Paper, Hand::Rock) | (Hand::Scissors, Hand::Paper))
    }
}

/// Some(true) — выиграл игрок, Some(false) — проиграл, None — ничья.
pub fn judge(player: Hand, bot: Hand) -> Option<bool> {
    if player == bot { None } else { Some(player.beats(bot)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn judge_table() {
        use Hand::*;
        assert_eq!(judge(Rock, Scissors), Some(true));
        assert_eq!(judge(Rock, Paper), Some(false));
        assert_eq!(judge(Paper, Paper), None);
        for a in [Rock, Paper, Scissors] {
            for b in [Rock, Paper, Scissors] {
                if a != b {
                    assert_ne!(judge(a, b).unwrap(), judge(b, a).unwrap());
                }
            }
        }
    }
}

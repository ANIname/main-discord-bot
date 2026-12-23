//! Оркестрация одной партии. Порядок важен:
//! 1. занять слот (кулдаун) атомарно  2. бросок  3. история (с таймаутом)  4. запись в журнал (идемпотентно).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use rand::Rng;

use crate::ledger::{Applied, Ledger, LedgerError};
use crate::outcome::{self, Outcome};
use crate::prompt::{Lang, StoryRequest, THEMES, TWISTS};
use crate::story::{self, Teller};

pub const COOLDOWN_SECS: u64 = 30;
pub const STORY_BUDGET: Duration = Duration::from_secs(12);
const RECENT_KEEP: usize = 5;

pub struct Game<L: Ledger, T: Teller> {
    pub ledger: L,
    pub teller: Option<T>,
    recent: Mutex<VecDeque<String>>,
}

pub struct PlayInput {
    pub user_id: u64,
    /// id взаимодействия Discord: ключ идемпотентности.
    pub interaction_id: String,
    pub lang: Lang,
    /// Название языка пользователя для подсказки Haiku (`prompt::language_name`).
    pub language: &'static str,
    pub now: u64,
}

pub struct PlayResult {
    pub outcome: Outcome,
    pub story: String,
    pub from_model: bool,
    pub applied: Applied,
}

impl<L: Ledger, T: Teller> Game<L, T> {
    pub fn new(ledger: L, teller: Option<T>) -> Self {
        Self { ledger, teller, recent: Mutex::new(VecDeque::new()) }
    }

    pub async fn play(&self, input: PlayInput, rng: &mut (impl Rng + Send)) -> Result<PlayResult, LedgerError> {
        let snapshot = self.ledger.reserve_play(input.user_id, input.now, COOLDOWN_SECS)?;
        let outcome = outcome::roll(rng, snapshot.loss_streak);
        let theme = THEMES[rng.random_range(0..THEMES.len())];
        let twist = TWISTS[rng.random_range(0..TWISTS.len())];
        let recent: Vec<String> = self.recent.lock().unwrap().iter().cloned().collect();

        let req = StoryRequest { outcome, lang: input.lang, language: input.language, theme, twist, recent: &recent };
        let told = story::generate(self.teller.as_ref(), &req, STORY_BUDGET, rng).await;

        {
            let mut r = self.recent.lock().unwrap();
            r.push_back(told.text.clone());
            if r.len() > RECENT_KEEP { r.pop_front(); }
        }

        let applied = self.ledger.apply(input.user_id, &input.interaction_id, outcome, &told.text, input.now);
        Ok(PlayResult { outcome, story: told.text, from_model: told.from_model, applied })
    }
}

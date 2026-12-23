//! «Бот устал»: если у модели закончились деньги или ключ не принимается, /luck не гоняет игру на запасных шаблонах
//! молча, а красиво просит игроков подождать. Раз в час пробуем снова.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use luck::prompt::{Lang, StoryRequest};
use luck::story::{HaikuTeller, StoryError, Teller};
use rand::Rng;

pub const REST_SECS: u64 = 3600;

#[derive(Clone, Default)]
pub struct Rest(Arc<AtomicU64>);

impl Rest {
    pub fn is_resting(&self, now: u64) -> bool {
        self.0.load(Ordering::Relaxed) > now
    }
    pub fn start(&self, now: u64) {
        self.0.store(now + REST_SECS, Ordering::Relaxed);
    }
}

/// Статусы, при которых повтор бессмысленен: неверный или заблокированный ключ, кончились деньги на счёте.
pub fn is_billing_or_auth(status: u16) -> bool {
    matches!(status, 400..=403)
}

pub struct RestingTeller {
    pub inner: HaikuTeller,
    pub rest: Rest,
}

impl Teller for RestingTeller {
    async fn tell(&self, req: &StoryRequest<'_>) -> Result<String, StoryError> {
        let r = self.inner.tell(req).await;
        if let Err(StoryError::Status(s)) = &r
            && is_billing_or_auth(*s) {
                tracing::error!(status = s, "модель недоступна (деньги/ключ): ухожу отдыхать на час");
                self.rest.start(crate::now());
            }
        r
    }
}

const RU: [&str; 4] = [
    "😴 Бот прилёг на звёздный диван: фонтан удачи иссяк, пока кошелёк пополняют. Загляни чуть позже, монетка ещё покатится.",
    "🌙 Удача ушла в ночную смену. Бот зевнул, свернулся калачиком и просит часок тишины. Завтрашние чудеса уже греются.",
    "🕯 Волшебные чернила кончились, а сказочник слишком устал, чтобы выдумывать. Дай ему отдохнуть и вернись позже.",
    "🫖 Бот заварил чай и ушёл на перерыв: подзарядка идёт. Он вернётся с новыми историями, обещаю.",
];
const UK: [&str; 4] = [
    "😴 Бот приліг на зоряний диван: фонтан удачі вичерпався, поки гаманець поповнюють. Зазирни трохи пізніше, монетка ще покотиться.",
    "🌙 Удача пішла в нічну зміну. Бот позіхнув, згорнувся клубочком і просить годинку тиші. Завтрашні дива вже гріються.",
    "🕯 Чарівний атрамент закінчився, а казкар надто втомився вигадувати. Дай йому відпочити й повернись пізніше.",
    "🫖 Бот заварив чай і пішов на перерву: триває підзарядка. Він повернеться з новими історіями, обіцяю.",
];
const EN: [&str; 4] = [
    "😴 The bot is napping on a starry sofa: the fountain of luck ran dry while the purse gets refilled. Come back soon, the coin will roll again.",
    "🌙 Luck has gone on the night shift. The bot yawned, curled up and asks for an hour of quiet. Tomorrow's miracles are warming up.",
    "🕯 The magic ink ran out and the storyteller is too tired to invent anything. Let them rest and return later.",
    "🫖 The bot made tea and took a break while it recharges. It will be back with fresh stories, promise.",
];

pub fn tired_message(lang: Lang, rng: &mut impl Rng) -> &'static str {
    let set: &[&str; 4] = match lang {
        Lang::Ru => &RU,
        Lang::Uk => &UK,
        Lang::En => &EN,
    };
    set[rng.random_range(0..set.len())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn rests_for_an_hour_then_wakes() {
        let r = Rest::default();
        assert!(!r.is_resting(100));
        r.start(100);
        assert!(r.is_resting(100 + REST_SECS - 1));
        assert!(!r.is_resting(100 + REST_SECS));
    }

    #[test]
    fn only_billing_and_auth_errors_trigger_rest() {
        assert!(is_billing_or_auth(402) && is_billing_or_auth(401));
        assert!(!is_billing_or_auth(429) && !is_billing_or_auth(500) && !is_billing_or_auth(529));
    }

    #[test]
    fn messages_are_clean_in_all_languages() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);
        for l in [Lang::Ru, Lang::Uk, Lang::En] {
            for _ in 0..20 {
                let m = tired_message(l, &mut rng);
                assert!(m.chars().count() < 300 && !m.contains('@'));
            }
        }
    }
}

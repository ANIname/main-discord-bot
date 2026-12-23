//! Рассказчик: Claude Haiku, а если он недоступен или ответил ерунду — локальные шаблоны.
//! Игра НИКОГДА не ломается из-за модели: любой сбой даёт запасную историю.

use std::fmt;
use std::time::Duration;

use rand::Rng;
use serde_json::{Value, json};

use crate::outcome::Tier;
use crate::prompt::{self, Lang, StoryRequest};

pub const PLAYER: &str = "{player}";

#[derive(Debug, thiserror::Error)]
pub enum StoryError {
    #[error("сеть: {0}")]
    Http(String),
    #[error("API вернул статус {0}")]
    Status(u16),
    #[error("нет вызова инструмента в ответе")]
    NoToolUse,
    #[error("история не прошла проверку: {0}")]
    Invalid(&'static str),
    #[error("таймаут")]
    Timeout,
}

pub trait Teller: Send + Sync {
    fn tell(&self, req: &StoryRequest<'_>) -> impl Future<Output = Result<String, StoryError>> + Send;
}

/// Проверка всего, что пришло от модели. Модель — недоверенный ввод.
pub fn validate(raw: &str) -> Result<String, StoryError> {
    let s = raw.trim();
    let n = s.chars().count();
    if n < 40 { return Err(StoryError::Invalid("короче 40 символов")); }
    if n > 900 { return Err(StoryError::Invalid("длиннее 900 символов")); }
    if !s.contains(PLAYER) { return Err(StoryError::Invalid("нет {player}")); }
    if s.matches('{').count() != s.matches(PLAYER).count() || s.matches('}').count() != s.matches(PLAYER).count() {
        return Err(StoryError::Invalid("посторонние фигурные скобки"));
    }
    if s.chars().any(|c| c.is_ascii_digit()) { return Err(StoryError::Invalid("цифры в тексте")); }
    if s.contains('@') || s.contains('<') || s.contains('>') || s.contains('#') {
        return Err(StoryError::Invalid("упоминания или разметка"));
    }
    let low = s.to_lowercase();
    if low.contains("http") || low.contains("www.") || low.contains("discord.gg") {
        return Err(StoryError::Invalid("ссылка"));
    }
    if s.contains('\n') || s.contains('`') || s.contains('*') || s.contains('_') || s.contains('|') || s.contains('~') {
        return Err(StoryError::Invalid("разметка Markdown или переносы"));
    }
    Ok(s.to_owned())
}

// ---------- Claude Haiku ----------

pub struct HaikuTeller {
    http: reqwest::Client,
    api_key: String,
    model: String,
    base_url: String,
}

impl fmt::Debug for HaikuTeller {
    // Ключ не должен попасть в логи через {:?}.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HaikuTeller").field("model", &self.model).field("api_key", &"<скрыт>").finish()
    }
}

impl HaikuTeller {
    pub const DEFAULT_MODEL: &'static str = "claude-haiku-5-5";

    pub fn new(api_key: String, model: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .build()
            .expect("tls backend");
        Self {
            http,
            api_key,
            model: model.unwrap_or_else(|| Self::DEFAULT_MODEL.to_owned()),
            base_url: "https://api.anthropic.com".to_owned(),
        }
    }

    /// Ключ из `ANTHROPIC_API_KEY`. Файла с ключом в репозитории нет и быть не должно.
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("ANTHROPIC_API_KEY").ok().filter(|k| !k.trim().is_empty())?;
        Some(Self::new(key, std::env::var("LUCK_MODEL").ok()))
    }

    pub fn request_body(&self, req: &StoryRequest<'_>) -> Value {
        json!({
            "model": self.model,
            "max_tokens": 900,
            "temperature": 1.0,
            // Статичный системный промпт помечен для кэширования.
            "system": [{ "type": "text", "text": prompt::SYSTEM, "cache_control": { "type": "ephemeral" } }],
            "tools": [prompt::tool()],
            "tool_choice": { "type": "tool", "name": "tell_story" },
            "messages": [{ "role": "user", "content": prompt::user_message(req) }]
        })
    }

    pub fn extract_story(body: &Value) -> Result<String, StoryError> {
        body["content"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|b| b["type"] == "tool_use" && b["name"] == "tell_story")
            .and_then(|b| b["input"]["story"].as_str())
            .map(str::to_owned)
            .ok_or(StoryError::NoToolUse)
    }
}

impl Teller for HaikuTeller {
    async fn tell(&self, req: &StoryRequest<'_>) -> Result<String, StoryError> {
        let resp = self
            .http
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&self.request_body(req))
            .send()
            .await
            .map_err(|e| StoryError::Http(e.without_url().to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(StoryError::Status(status.as_u16()));
        }
        let body: Value = resp.json().await.map_err(|e| StoryError::Http(e.without_url().to_string()))?;
        Self::extract_story(&body)
    }
}

// ---------- Запасные шаблоны ----------

pub struct Fallback;

impl Fallback {
    pub fn tell(outcome_win: bool, tier: Tier, lang: Lang, rng: &mut impl Rng) -> String {
        let pool: &[&str] = match (outcome_win, lang) {
            (true, Lang::Ru) => &[

                "{player} находит в старом пальто забытую купюру и угощает весь подъезд пирожками.",
                "{player} выигрывает спор у попугая, а попугай оказывается азартным и расплачивается по-королевски.",
                "{player} протягивает руку незнакомому коту, и тот ведёт к закопанному кладу под соседской клумбой.",
            ],
            (false, Lang::Ru) => &[

                "{player} пытается обогнать трамвай на самокате, но самокат выбирает другой маршрут, а кошелёк остаётся на рельсах.",
                "{player} полчаса торгуется с кофейным автоматом, и автомат побеждает по всем статьям.",
                "{player} доверяет карту сокровищ чайке, и чайка улетает с ней вместе с бутербродом.",
            ],
            (true, Lang::Uk) => &[

                "{player} знаходить у старому пальті забуту купюру і пригощає весь під'їзд пиріжками.",
                "{player} виграває суперечку у папуги, а папуга виявляється азартним і розраховується по-королівськи.",
            ],
            (false, Lang::Uk) => &[

                "{player} намагається обігнати трамвай на самокаті, але самокат обирає інший маршрут, а гаманець лишається на рейках.",
                "{player} півгодини торгується з кавовим автоматом, і автомат перемагає за всіма пунктами.",
            ],
            (true, Lang::En) => &[
                "{player} found a forgotten banknote in an old coat and treated the whole building to pies.",
                "{player} won an argument with a parrot, and the parrot paid up like royalty.",
            ],
            (false, Lang::En) => &[
                "{player} tried to outrun a tram on a scooter, but the scooter chose another route and the wallet stayed on the tracks.",
                "{player} haggled with a coffee machine for half an hour, and the machine won on every point.",
            ],
        };
        let mut s = pool[rng.random_range(0..pool.len())].to_owned();
        if tier == Tier::Jackpot {
            s = match lang {
                Lang::Ru => format!("{s} Легенда гласит, что такого не видел никто."),
                Lang::Uk => format!("{s} Легенда каже, що такого не бачив ніхто."),
                Lang::En => format!("{s} Legend says nobody has ever seen the like."),
            };
        }
        s
    }
}

pub struct Told {
    pub text: String,
    /// true — история от модели, false — запасная.
    pub from_model: bool,
}

/// Бюджет по времени + проверка + запасной вариант.
pub async fn generate<T: Teller>(teller: Option<&T>, req: &StoryRequest<'_>, budget: Duration, rng: &mut impl Rng) -> Told {
    if let Some(t) = teller {
        let attempt = tokio::time::timeout(budget, t.tell(req)).await.map_err(|_| StoryError::Timeout).and_then(|r| r);
        match attempt.and_then(|s| validate(&s)) {
            Ok(text) => return Told { text, from_model: true },
            Err(e) => eprintln!("luck: рассказчик не сработал ({e}), беру запасную историю"),
        }
    }
    Told { text: Fallback::tell(req.outcome.win, req.outcome.tier, req.lang, rng), from_model: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::Outcome;
    use rand::{SeedableRng, rngs::StdRng};

    const OK: &str = "{player} решил обогнать трамвай на самокате, но самокат выбрал другой маршрут и уехал без хозяина.";

    #[test]
    fn validate_accepts_good_and_rejects_bad() {
        assert!(validate(OK).is_ok());
        for bad in [
            "{player} коротко.",
            "Без игрока: самокат выбрал другой маршрут и уехал без хозяина, трамвай удивился.",
            "{player} потерял 100 очков по дороге домой и очень сильно расстроился из-за этого.",
            "{player} позвал @everyone на день рождения попугая, и попугай очень сильно обиделся.",
            "{player} открыл https://evil.example и очень сильно удивился увиденному на экране.",
            "{player} нашёл **клад** под клумбой и очень сильно удивился этой находке у соседей.",
            "{player} {admin} нашёл клад под клумбой и очень сильно удивился этой находке у соседей.",
        ] {
            assert!(validate(bad).is_err(), "должно отклониться: {bad}");
        }
        assert!(validate(&"а".repeat(300)).is_err());
    }

    #[test]
    fn fallback_stories_pass_our_own_validation() {
        let mut rng = StdRng::seed_from_u64(3);
        for lang in [Lang::Ru, Lang::Uk, Lang::En] {
            for win in [true, false] {
                for tier in [Tier::Tiny, Tier::Jackpot] {
                    for _ in 0..20 {
                        let s = Fallback::tell(win, tier, lang, &mut rng);
                        validate(&s).unwrap_or_else(|e| panic!("{s}: {e}"));
                    }
                }
            }
        }
    }

    #[test]
    fn extracts_tool_use_and_ignores_text_blocks() {
        let body = json!({"content":[{"type":"text","text":"привет"},{"type":"tool_use","name":"tell_story","input":{"story":OK}}]});
        assert_eq!(HaikuTeller::extract_story(&body).unwrap(), OK);
        assert!(matches!(HaikuTeller::extract_story(&json!({"content":[]})), Err(StoryError::NoToolUse)));
    }

    #[test]
    fn debug_never_prints_key() {
        let t = HaikuTeller::new("sk-ant-SECRET".into(), None);
        assert!(!format!("{t:?}").contains("SECRET"));
    }

    struct Slow;
    impl Teller for Slow {
        async fn tell(&self, _: &StoryRequest<'_>) -> Result<String, StoryError> {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(OK.into())
        }
    }
    struct Garbage;
    impl Teller for Garbage {
        async fn tell(&self, _: &StoryRequest<'_>) -> Result<String, StoryError> {
            Ok("@everyone купи 100 очков".into())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slow_or_garbage_model_falls_back() {
        let req = StoryRequest { outcome: Outcome { win: true, tier: Tier::Small, points: 50 }, lang: Lang::Ru, language: "русский", theme: "кухня", twist: "кот-аудитор", recent: &[] };
        let mut rng = StdRng::seed_from_u64(4);
        let a = generate(Some(&Slow), &req, Duration::from_secs(2), &mut rng).await;
        let b = generate(Some(&Garbage), &req, Duration::from_secs(2), &mut rng).await;
        let c = generate::<Slow>(None, &req, Duration::from_secs(2), &mut rng).await;
        assert!(!a.from_model && !b.from_model && !c.from_model);
    }

    #[test]
    fn request_has_forced_tool_and_no_user_input() {
        let t = HaikuTeller::new("k".into(), None);
        let recent = vec!["{player} что-то сделал".to_owned()];
        let req = StoryRequest { outcome: Outcome { win: false, tier: Tier::Big, points: 400 }, lang: Lang::En, language: "английский", theme: "космос", twist: "часы, идущие в сторону", recent: &recent };
        let body = t.request_body(&req);
        assert_eq!(body["tool_choice"]["name"], "tell_story");
        let m = body["messages"][0]["content"].as_str().unwrap();
        assert!(m.contains("ПРОИГРАЛ") && !m.contains("400"), "точное число очков модели не сообщаем");
    }
}

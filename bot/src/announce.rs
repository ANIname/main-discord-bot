//! Правила и приветствия. Вся «не спамить» логика здесь, отдельно от Discord, чтобы её проверяли тесты:
//! * приветствие: один раз на (сервер, участник) за всё время, переживает перезапуски и повторный вход;
//!   боты и участники на проверке (pending) пропускаются; при сбое отправки отметка снимается;
//! * правила: одно сообщение на сервер, id хранится в БД, при тех же текстах ничего не отправляется и не правится,
//!   при изменении текстов правится то же сообщение, при удалении сообщения вручную создаётся новое.
//!   Бот НИЧЕГО не публикует и не удаляет сам при старте: только по команде администратора.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::db::{Store, StoredMessage};
use crate::i18n;

pub const KIND_RULES: &str = "rules";

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// Сообщения (или канала) больше нет: правка невозможна, можно создать новое.
    Gone,
    Other(String),
}

/// Что умеет Discord-сторона. В тестах подменяется заглушкой.
pub trait Poster: Send + Sync {
    fn send_rules(&self, channel: u64) -> impl Future<Output = Result<u64, SendError>> + Send;
    fn edit_rules(&self, channel: u64, message: u64) -> impl Future<Output = Result<(), SendError>> + Send;
    fn send_welcome(&self, channel: u64, user: u64, text: &str) -> impl Future<Output = Result<(), SendError>> + Send;
}

/// Хеш текстов правил: меняется только когда меняется содержимое.
pub fn rules_hash() -> u64 {
    let mut h = DefaultHasher::new();
    for l in i18n::ALL {
        l.title().hash(&mut h);
        i18n::rules_text(l).hash(&mut h);
    }
    h.finish()
}

#[derive(Debug, PartialEq, Eq)]
pub enum RulesAction {
    Created(u64),
    Updated(u64),
    Unchanged(u64),
}

pub async fn publish_rules<P: Poster>(p: &P, store: &Store, guild: u64, channel: u64) -> Result<RulesAction, SendError> {
    let hash = rules_hash();
    if let Some(m) = store.stored_message(guild, KIND_RULES)
        && m.channel_id == channel {
            if m.content_hash == hash {
                return Ok(RulesAction::Unchanged(m.message_id));
            }
            match p.edit_rules(channel, m.message_id).await {
                Ok(()) => {
                    store.save_message(guild, KIND_RULES, StoredMessage { content_hash: hash, ..m });
                    return Ok(RulesAction::Updated(m.message_id));
                }
                Err(SendError::Gone) => {} // удалили руками: создадим заново ниже
                Err(e) => return Err(e),
            }
        }
        // Другой канал: старое сообщение не трогаем и не удаляем, создаём новое.
    let id = p.send_rules(channel).await?;
    store.save_message(guild, KIND_RULES, StoredMessage { channel_id: channel, message_id: id, content_hash: hash });
    Ok(RulesAction::Created(id))
}

#[derive(Debug, PartialEq, Eq)]
pub enum WelcomeOutcome {
    Sent,
    AlreadyWelcomed,
    SkippedBot,
    SkippedPending,
    Failed,
}

pub struct Joiner {
    pub guild: u64,
    pub user: u64,
    pub is_bot: bool,
    pub pending: bool,
    pub now: u64,
}

pub async fn welcome<P: Poster>(p: &P, store: &Store, channel: u64, j: Joiner) -> WelcomeOutcome {
    if j.is_bot {
        return WelcomeOutcome::SkippedBot;
    }
    if j.pending {
        return WelcomeOutcome::SkippedPending; // придёт событие, когда пройдёт проверку
    }
    // Сначала занимаем отметку (атомарно), потом шлём: два одновременных события дадут одно приветствие.
    if !store.claim_welcome(j.guild, j.user, j.now) {
        return WelcomeOutcome::AlreadyWelcomed;
    }
    let text = i18n::welcome_all(&format!("<@{}>", j.user));
    match p.send_welcome(channel, j.user, &text).await {
        Ok(()) => WelcomeOutcome::Sent,
        Err(_) => {
            store.unclaim_welcome(j.guild, j.user);
            WelcomeOutcome::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        log: Mutex<Vec<String>>,
        fail_welcome: Mutex<bool>,
        gone: Mutex<bool>,
    }
    impl Poster for Fake {
        async fn send_rules(&self, channel: u64) -> Result<u64, SendError> {
            let mut l = self.log.lock().unwrap();
            l.push(format!("send_rules {channel}"));
            Ok(1000 + l.len() as u64)
        }
        async fn edit_rules(&self, _: u64, message: u64) -> Result<(), SendError> {
            if *self.gone.lock().unwrap() {
                return Err(SendError::Gone);
            }
            self.log.lock().unwrap().push(format!("edit_rules {message}"));
            Ok(())
        }
        async fn send_welcome(&self, channel: u64, user: u64, text: &str) -> Result<(), SendError> {
            if *self.fail_welcome.lock().unwrap() {
                return Err(SendError::Other("boom".into()));
            }
            assert_eq!(text.matches(&format!("<@{user}>")).count(), 3, "по упоминанию на каждый язык, больше никого");
            self.log.lock().unwrap().push(format!("welcome {channel} {user}"));
            Ok(())
        }
    }
    impl Fake {
        fn sent(&self) -> usize {
            self.log.lock().unwrap().len()
        }
    }

    fn j(user: u64) -> Joiner {
        Joiner { guild: 1, user, is_bot: false, pending: false, now: 100 }
    }

    #[tokio::test]
    async fn rules_republish_does_not_spam() {
        let (f, s) = (Fake::default(), Store::memory().unwrap());
        assert_eq!(publish_rules(&f, &s, 1, 10).await, Ok(RulesAction::Created(1001)));
        for _ in 0..5 {
            assert_eq!(publish_rules(&f, &s, 1, 10).await, Ok(RulesAction::Unchanged(1001)));
        }
        assert_eq!(f.sent(), 1, "за 6 запусков ровно одно сообщение");
    }

    #[tokio::test]
    async fn rules_text_change_edits_same_message() {
        let (f, s) = (Fake::default(), Store::memory().unwrap());
        publish_rules(&f, &s, 1, 10).await.unwrap();
        let m = s.stored_message(1, KIND_RULES).unwrap();
        s.save_message(1, KIND_RULES, StoredMessage { content_hash: 1, ..m }); // как будто тексты были другие
        assert_eq!(publish_rules(&f, &s, 1, 10).await, Ok(RulesAction::Updated(1001)));
        assert_eq!(f.log.lock().unwrap().clone(), vec!["send_rules 10", "edit_rules 1001"]);
    }

    #[tokio::test]
    async fn rules_deleted_by_hand_is_recreated_once() {
        let (f, s) = (Fake::default(), Store::memory().unwrap());
        publish_rules(&f, &s, 1, 10).await.unwrap();
        let m = s.stored_message(1, KIND_RULES).unwrap();
        s.save_message(1, KIND_RULES, StoredMessage { content_hash: 1, ..m });
        *f.gone.lock().unwrap() = true;
        assert!(matches!(publish_rules(&f, &s, 1, 10).await, Ok(RulesAction::Created(_))));
        assert!(matches!(publish_rules(&f, &s, 1, 10).await, Ok(RulesAction::Unchanged(_))));
    }

    #[tokio::test]
    async fn welcome_once_even_after_restart_rejoin_and_races() {
        let (f, s) = (Fake::default(), Store::memory().unwrap());
        assert_eq!(welcome(&f, &s, 5, j(42)).await, WelcomeOutcome::Sent);
        // «перезапуск»: новый Fake и тот же Store (БД на диске переживает процесс); вышел и зашёл снова
        let f2 = Fake::default();
        assert_eq!(welcome(&f2, &s, 5, j(42)).await, WelcomeOutcome::AlreadyWelcomed);
        assert_eq!(f2.sent(), 0);
        // две одновременные доставки одного события
        let (a, b) = tokio::join!(welcome(&f, &s, 5, j(43)), welcome(&f, &s, 5, j(43)));
        let sent = [a, b].iter().filter(|o| **o == WelcomeOutcome::Sent).count();
        assert_eq!(sent, 1);
        assert_eq!(f.sent(), 2);
    }

    #[tokio::test]
    async fn welcome_skips_bots_and_pending_and_retries_after_failure() {
        let (f, s) = (Fake::default(), Store::memory().unwrap());
        assert_eq!(welcome(&f, &s, 5, Joiner { is_bot: true, ..j(1) }).await, WelcomeOutcome::SkippedBot);
        assert_eq!(welcome(&f, &s, 5, Joiner { pending: true, ..j(2) }).await, WelcomeOutcome::SkippedPending);
        assert_eq!(f.sent(), 0);
        // пропущенный pending потом всё же получает приветствие
        assert_eq!(welcome(&f, &s, 5, j(2)).await, WelcomeOutcome::Sent);
        *f.fail_welcome.lock().unwrap() = true;
        assert_eq!(welcome(&f, &s, 5, j(3)).await, WelcomeOutcome::Failed);
        *f.fail_welcome.lock().unwrap() = false;
        assert_eq!(welcome(&f, &s, 5, j(3)).await, WelcomeOutcome::Sent, "после сбоя можно повторить");
    }

    #[test]
    fn welcome_goes_only_to_one_channel_and_one_user() {
        // Защита от «всем подряд»: текст упоминает ровно одного человека, без @everyone/@here.
        let t = i18n::welcome_all("<@7>");
        assert!(!t.contains("@everyone") && !t.contains("@here"));
        assert_eq!(t.matches("<@").count(), 3);
    }
}

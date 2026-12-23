//! События сервера (scheduled events) и AutoMod: админская команда `/server`.
//! Чистая часть (описания правил, проверка параметров, тексты) отдельно от Discord, чтобы её проверяли тесты.
//! Правила AutoMod создаются ВЫКЛЮЧЕННЫМИ и с префиксом `[main-bot] `: повтор не дублирует, чужие правила не трогаются.

use serenity::all::*;
use serenity::model::guild::automod::{Action, KeywordPresetType, Trigger};

use crate::locales;

pub const RULE_PREFIX: &str = "[main-bot] ";

pub const MIN_IN_MINUTES: i64 = 2;
pub const MAX_IN_MINUTES: i64 = 60 * 24 * 365;
pub const MAX_DURATION: i64 = 60 * 24 * 14;

/// Ru, uk и английский для остальных локалей (описания обязаны быть на каждой локали Discord).
pub fn localized<T>(mut t: T, ru: &str, uk: &str, en: &str, set: impl Fn(T, &str, &str) -> T) -> T {
    for (loc, _) in locales::TEXTS {
        let text = match *loc {
            "ru" => ru,
            "uk" => uk,
            _ => en,
        };
        t = set(t, loc, text);
    }
    t
}

#[derive(Debug, PartialEq, Eq)]
pub struct EventParams {
    pub start: i64,
    pub end: i64,
}

/// Проверка параметров события до обращения к Discord. `now` в секундах Unix.
pub fn event_times(now: i64, in_minutes: i64, duration_minutes: i64) -> Result<EventParams, String> {
    if !(MIN_IN_MINUTES..=MAX_IN_MINUTES).contains(&in_minutes) {
        return Err(format!("in_minutes: {MIN_IN_MINUTES}..{MAX_IN_MINUTES}"));
    }
    if !(1..=MAX_DURATION).contains(&duration_minutes) {
        return Err(format!("duration_minutes: 1..{MAX_DURATION}"));
    }
    let start = now + in_minutes * 60;
    Ok(EventParams { start, end: start + duration_minutes * 60 })
}

pub fn rule_name(key: &str) -> String {
    format!("{RULE_PREFIX}{key}")
}

/// Примеры правил. Лимиты Discord на сервер: 6 keyword, по одному spam / preset / mention-spam.
pub fn automod_examples(alert: ChannelId) -> Vec<(&'static str, Trigger, Vec<Action>)> {
    let block = |msg: &str| Action::BlockMessage { custom_message: Some(msg.chars().take(150).collect()) };
    vec![
        ("spam", Trigger::Spam, vec![block("Похоже на спам / Looks like spam"), Action::Alert(alert)]),
        (
            "mention-spam",
            Trigger::MentionSpam { mention_total_limit: 5 },
            vec![block("Слишком много упоминаний / Too many mentions"), Action::Alert(alert)],
        ),
        (
            "preset",
            Trigger::KeywordPreset { presets: vec![KeywordPresetType::Profanity, KeywordPresetType::Slurs], allow_list: vec![] },
            vec![block("Давайте без ругани / Please keep it civil")],
        ),
        (
            // Только оповещение: блокировать по словам без проверки глазами рискованно.
            "keywords",
            Trigger::Keyword {
                strings: vec!["*free nitro*".into(), "*бесплатн* нитро*".into(), "*безкоштовн* нітро*".into()],
                regex_patterns: vec![],
                allow_list: vec![],
            },
            vec![Action::Alert(alert)],
        ),
    ]
}

/// Описание `/server` с подкомандами.
pub fn command() -> CreateCommand {
    let s = |name: &str, ru: &str, uk: &str, en: &str| {
        localized(CreateCommandOption::new(CommandOptionType::SubCommand, name.to_owned(), en.to_owned()), ru, uk, en, |o, l, t| {
            o.description_localized(l, t)
        })
    };
    let opt = |o: CreateCommandOption, ru: &str, uk: &str, en: &str| localized(o, ru, uk, en, |o, l, t| o.description_localized(l, t));
    let event_create = s("event-create", "Создать событие сервера", "Створити подію сервера", "Create a server event")
        .add_sub_option(opt(
            CreateCommandOption::new(CommandOptionType::String, "name", "Event name").required(true).max_length(100),
            "Название",
            "Назва",
            "Event name",
        ))
        .add_sub_option(opt(
            CreateCommandOption::new(CommandOptionType::String, "location", "Where (text)").required(true).max_length(100),
            "Место (текстом)",
            "Місце (текстом)",
            "Where (text)",
        ))
        .add_sub_option(opt(
            CreateCommandOption::new(CommandOptionType::Integer, "in_minutes", "Starts in N minutes (default 60)")
                .min_int_value(MIN_IN_MINUTES as u64)
                .max_int_value(MAX_IN_MINUTES as u64),
            "Через сколько минут начало (по умолчанию 60)",
            "Через скільки хвилин початок (за замовчуванням 60)",
            "Starts in N minutes (default 60)",
        ))
        .add_sub_option(opt(
            CreateCommandOption::new(CommandOptionType::Integer, "duration_minutes", "Duration in minutes (default 60)")
                .min_int_value(1)
                .max_int_value(MAX_DURATION as u64),
            "Длительность в минутах (по умолчанию 60)",
            "Тривалість у хвилинах (за замовчуванням 60)",
            "Duration in minutes (default 60)",
        ));
    let event_list = s("event-list", "Список событий сервера", "Список подій сервера", "List server events");
    let event_delete = s("event-delete", "Удалить событие, созданное ботом", "Видалити подію, створену ботом", "Delete an event created by the bot")
        .add_sub_option(opt(
            CreateCommandOption::new(CommandOptionType::String, "id", "Event id").required(true),
            "Id события",
            "Id події",
            "Event id",
        ));
    let automod_list = s("automod-list", "Список правил AutoMod", "Список правил AutoMod", "List AutoMod rules");
    let automod_setup = s(
        "automod-setup",
        "Создать примеры правил AutoMod (выключенными)",
        "Створити приклади правил AutoMod (вимкненими)",
        "Create example AutoMod rules (disabled)",
    )
    .add_sub_option(opt(
        CreateCommandOption::new(CommandOptionType::Channel, "alert_channel", "Channel for moderator alerts")
            .required(true)
            .channel_types(vec![ChannelType::Text, ChannelType::News]),
        "Канал для оповещений модераторов",
        "Канал для сповіщень модераторів",
        "Channel for moderator alerts",
    ));
    let c = CreateCommand::new("server")
        .description("Server events and AutoMod")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .add_option(event_create)
        .add_option(event_list)
        .add_option(event_delete)
        .add_option(automod_list)
        .add_option(automod_setup);
    localized(c, "События сервера и AutoMod", "Події сервера та AutoMod", "Server events and AutoMod", |c, l, t| c.description_localized(l, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_times_validates() {
        assert!(event_times(0, 1, 60).is_err());
        assert!(event_times(0, 60, 0).is_err());
        assert!(event_times(0, MAX_IN_MINUTES + 1, 60).is_err());
        assert_eq!(event_times(1000, 2, 1).unwrap(), EventParams { start: 1120, end: 1180 });
    }

    #[test]
    fn automod_examples_respect_limits() {
        let ex = automod_examples(ChannelId::new(1));
        let kw = ex.iter().filter(|(_, t, _)| matches!(t, Trigger::Keyword { .. })).count();
        assert!(kw <= 6);
        for (key, t, actions) in &ex {
            assert!(rule_name(key).chars().count() <= 100);
            // Ограничения Discord: ключ до 60 символов, блок-сообщение до 150.
            if let Trigger::Keyword { strings, .. } = t {
                assert!(strings.len() <= 1000 && strings.iter().all(|s| s.chars().count() <= 60));
            }
            for a in actions {
                if let Action::BlockMessage { custom_message: Some(m) } = a {
                    assert!(m.chars().count() <= 150);
                }
            }
        }
        // Названия уникальны: идемпотентность держится на имени.
        let mut names: Vec<_> = ex.iter().map(|(k, ..)| *k).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), ex.len());
    }
}

//! Тексты на трёх языках. Чистые функции: никакой сети, легко тестировать.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Uk,
    Ru,
}

pub const ALL: [Lang; 3] = [Lang::En, Lang::Uk, Lang::Ru];

impl Lang {
    pub fn flag(self) -> &'static str {
        match self {
            Lang::En => "🇬🇧",
            Lang::Uk => "🇺🇦",
            Lang::Ru => "🇷🇺",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Lang::En => "Server rules",
            Lang::Uk => "Правила сервера",
            Lang::Ru => "Правила сервера",
        }
    }

    pub fn rules(self) -> [&'static str; 5] {
        match self {
            Lang::En => [
                "Be kind: no insults, harassment or hate.",
                "No spam, floods or mass mentions.",
                "No ads or invite links without a moderator's OK.",
                "Keep topics in their channels.",
                "Moderators have the final word; ask them if unsure.",
            ],
            Lang::Uk => [
                "Будьте доброзичливі: без образ, цькування та ненависті.",
                "Без спаму, флуду та масових згадок.",
                "Без реклами та запрошень без дозволу модератора.",
                "Пишіть у відповідних каналах.",
                "Останнє слово за модераторами; якщо сумніваєтесь, запитайте їх.",
            ],
            Lang::Ru => [
                "Будьте доброжелательны: без оскорблений, травли и ненависти.",
                "Без спама, флуда и массовых упоминаний.",
                "Без рекламы и приглашений без разрешения модератора.",
                "Пишите в подходящих каналах.",
                "Последнее слово за модераторами; сомневаетесь, спросите их.",
            ],
        }
    }

    /// Приветствие. `mention` подставляется как есть (например `<@123>`).
    pub fn welcome(self, mention: &str) -> String {
        match self {
            Lang::En => format!("Welcome, {mention}! Please read the rules and enjoy your stay."),
            Lang::Uk => {
                format!("Ласкаво просимо, {mention}! Прочитайте правила й почувайтеся як вдома.")
            }
            Lang::Ru => format!(
                "Добро пожаловать, {mention}! Прочитайте правила и чувствуйте себя как дома."
            ),
        }
    }
}

/// Нумерованный текст правил для одного языка.
pub fn rules_text(lang: Lang) -> String {
    lang.rules()
        .iter()
        .enumerate()
        .map(|(i, r)| format!("{}. {r}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Приветствие сразу на всех языках (язык нового участника API не отдаёт).
pub fn welcome_all(mention: &str) -> String {
    ALL.iter()
        .map(|l| format!("{} {}", l.flag(), l.welcome(mention)))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_five_nonempty_rules() {
        for l in ALL {
            assert_eq!(l.rules().len(), 5);
            assert!(l.rules().iter().all(|r| !r.trim().is_empty()));
        }
    }

    #[test]
    fn embed_fits_discord_limits() {
        // Лимит описания embed: 4096; общий лимит сообщения: 6000.
        let total: usize = ALL
            .iter()
            .map(|l| rules_text(*l).chars().count() + l.title().len())
            .sum();
        assert!(total < 6000);
        assert!(ALL.iter().all(|l| rules_text(*l).chars().count() < 4096));
    }

    #[test]
    fn welcome_contains_mention_in_all_languages() {
        let w = welcome_all("<@1>");
        assert_eq!(w.matches("<@1>").count(), 3);
    }
}

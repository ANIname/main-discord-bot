//! Превращает недоверенное событие HA в безопасный текст для Discord.

use crate::contract::{HaEvent, Severity};

pub const TITLE_MAX: usize = 120;
pub const TEXT_MAX: usize = 800;

pub struct Rendered {
    pub title: String,
    pub description: String,
    pub color: u32,
}

/// Убирает управляющие символы, режет по символам (не по байтам), нейтрализует упоминания.
/// Упоминания дополнительно запрещены на уровне API (`allowed_mentions` пуст), это второй слой.
pub fn clean(s: &str, max: usize) -> String {
    let mut out: String = s
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .map(|c| if c == '@' { '＠' } else { c })
        .collect();
    if out.chars().count() > max {
        out = out.chars().take(max.saturating_sub(1)).collect::<String>() + "…";
    }
    out.trim().to_string()
}

pub fn render_event(e: &HaEvent) -> Rendered {
    let (icon, color) = match e.severity {
        Severity::Info => ("🏠", 0x3B82F6),
        Severity::Warn => ("⚠️", 0xF59E0B),
        Severity::Crit => ("🚨", 0xEF4444),
    };
    let title = clean(&e.title, TITLE_MAX);
    Rendered {
        title: format!(
            "{icon} {}",
            if title.is_empty() {
                "Событие дома"
            } else {
                &title
            }
        ),
        description: e
            .text
            .as_deref()
            .map(|t| clean(t, TEXT_MAX))
            .unwrap_or_default(),
        color,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::parse_event;

    #[test]
    fn mentions_and_controls_are_neutralised() {
        let s = clean("@everyone\u{0007} <@123> привет", 100);
        assert!(!s.contains('@') && !s.contains('\u{7}'));
    }

    #[test]
    fn truncates_by_chars_not_bytes() {
        let s = clean(&"я".repeat(50), 10);
        assert_eq!(s.chars().count(), 10);
        assert!(s.ends_with('…'));
    }

    #[test]
    fn crit_has_red_and_fallback_title() {
        let e = parse_event(br#"{"v":1,"kind":"x","severity":"crit","title":"  "}"#).unwrap();
        let r = render_event(&e);
        assert_eq!(r.color, 0xEF4444);
        assert!(r.title.contains("Событие дома"));
    }
}

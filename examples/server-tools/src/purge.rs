//! Планирование массового удаления. Только чистая логика: ничего не удаляет.
//!
//! Правила безопасности (из ревью старого бота: он при старте стирал каналы):
//! - канал задаётся числовым id, никогда по имени;
//! - по умолчанию сухой прогон (удаление только с `--apply`);
//! - сообщения старше 14 дней Discord массово не удаляет, берём с запасом 13 дней;
//! - закреплённые сообщения не трогаем;
//! - жёсткий потолок за один запуск и защищённые каналы.

use std::collections::HashSet;

/// Discord: массовое удаление принимает 2..=100 id за вызов.
pub const CHUNK: usize = 100;
/// Старше 14 дней нельзя; запас на часовые пояса и задержки.
pub const MAX_AGE_SECS: i64 = 13 * 24 * 3600;
/// Потолок за один запуск.
pub const HARD_LIMIT: usize = 1000;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: u64,
    pub unix_ts: i64,
    pub pinned: bool,
    pub author: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// Id в порядке удаления, уже без закреплённых и слишком старых.
    pub ids: Vec<u64>,
    pub skipped_pinned: usize,
    pub skipped_old: usize,
    pub skipped_author: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PurgeError {
    BadCount(usize),
    Protected(u64),
}

impl std::fmt::Display for PurgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PurgeError::BadCount(n) => write!(f, "count {n} вне диапазона 2..={HARD_LIMIT}"),
            PurgeError::Protected(c) => write!(f, "канал {c} в списке защищённых"),
        }
    }
}

impl std::error::Error for PurgeError {}

/// Проверка параметров до любых запросов в сеть.
pub fn validate(channel: u64, count: usize, protected: &HashSet<u64>) -> Result<(), PurgeError> {
    if !(2..=HARD_LIMIT).contains(&count) {
        return Err(PurgeError::BadCount(count));
    }
    if protected.contains(&channel) {
        return Err(PurgeError::Protected(channel));
    }
    Ok(())
}

/// Отбирает до `count` сообщений. `only_author`: удалять только сообщения этого автора.
pub fn plan(msgs: &[Candidate], now: i64, count: usize, only_author: Option<u64>) -> Plan {
    let mut p = Plan {
        ids: vec![],
        skipped_pinned: 0,
        skipped_old: 0,
        skipped_author: 0,
    };
    for m in msgs {
        if p.ids.len() >= count {
            break;
        }
        if m.pinned {
            p.skipped_pinned += 1;
        } else if now - m.unix_ts > MAX_AGE_SECS {
            p.skipped_old += 1;
        } else if only_author.is_some_and(|a| a != m.author) {
            p.skipped_author += 1;
        } else {
            p.ids.push(m.id);
        }
    }
    p
}

/// Режет на пачки по 2..=100. Одиночный хвост присоединяется к предыдущей пачке,
/// чтобы не нарушить минимум; единственный элемент всего плана остаётся пачкой из 1
/// (вызывающий удалит его обычным вызовом).
pub fn chunks(ids: &[u64]) -> Vec<Vec<u64>> {
    let mut out: Vec<Vec<u64>> = ids.chunks(CHUNK).map(|c| c.to_vec()).collect();
    if out.len() >= 2 && out.last().is_some_and(|l| l.len() == 1) {
        // 100 + 1: переносим один элемент из предыдущей пачки, получаем 99 + 2.
        let tail = out.pop().unwrap();
        let prev = out.last_mut().unwrap();
        let moved = prev.pop().unwrap();
        out.push(vec![moved, tail[0]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: u64, age_days: i64, pinned: bool, author: u64) -> Candidate {
        Candidate {
            id,
            unix_ts: 10_000_000 - age_days * 86400,
            pinned,
            author,
        }
    }
    const NOW: i64 = 10_000_000;

    #[test]
    fn validates_bounds_and_protected() {
        let prot: HashSet<u64> = [7].into();
        assert_eq!(validate(1, 1, &prot), Err(PurgeError::BadCount(1)));
        assert_eq!(validate(1, 1001, &prot), Err(PurgeError::BadCount(1001)));
        assert_eq!(validate(7, 10, &prot), Err(PurgeError::Protected(7)));
        assert!(validate(1, 2, &prot).is_ok());
    }

    #[test]
    fn skips_pinned_old_and_other_authors() {
        let msgs = [
            c(1, 0, false, 5),
            c(2, 1, true, 5),
            c(3, 14, false, 5),
            c(4, 2, false, 9),
            c(5, 3, false, 5),
        ];
        let p = plan(&msgs, NOW, 10, Some(5));
        assert_eq!(p.ids, vec![1, 5]);
        assert_eq!(
            (p.skipped_pinned, p.skipped_old, p.skipped_author),
            (1, 1, 1)
        );
    }

    #[test]
    fn respects_count_cap() {
        let msgs: Vec<_> = (1..=10).map(|i| c(i, 0, false, 1)).collect();
        assert_eq!(plan(&msgs, NOW, 3, None).ids, vec![1, 2, 3]);
    }

    #[test]
    fn exactly_14_days_is_rejected_13_days_accepted() {
        assert!(plan(&[c(1, 14, false, 1)], NOW, 5, None).ids.is_empty());
        assert_eq!(plan(&[c(1, 13, false, 1)], NOW, 5, None).ids, vec![1]);
    }

    #[test]
    fn chunks_never_below_two_when_possible() {
        let ids: Vec<u64> = (0..101).collect();
        let ch = chunks(&ids);
        assert_eq!(ch.iter().map(Vec::len).collect::<Vec<_>>(), vec![99, 2]);
        assert_eq!(ch.iter().map(Vec::len).sum::<usize>(), 101);
        assert_eq!(
            chunks(&(0..250).collect::<Vec<u64>>())
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            vec![100, 100, 50]
        );
        assert_eq!(chunks(&[1]).len(), 1);
        assert!(chunks(&[]).is_empty());
    }
}

//! Ежедневные очки: +1 каждому участнику в полночь по Киеву (как в старом боте, `Ежедневное бонусное очко`),
//! и разовый пересчёт при первом запуске: столько очков, сколько полных дней прошло с вступления на сервер.
//! Всё идёт через журнал `luck_tx` с ключами, поэтому повторный запуск или рестарт ничего не начисляет дважды.

use std::sync::Arc;
use std::time::Duration;

use serenity::all::{GuildId, Http};

use crate::db::Store;
use crate::now;

const DAY: u64 = 86_400;
/// Киев зимой, UTC+2. Летом граница сдвигается на час: для очков в день это несущественно.
const KYIV_OFFSET: u64 = 2 * 3600;

pub fn day_index(now: u64) -> u64 {
    (now + KYIV_OFFSET) / DAY
}

fn next_boundary(now: u64) -> u64 {
    (day_index(now) + 1) * DAY - KYIV_OFFSET
}

/// Полных суток с момента вступления.
pub fn days_since(joined: u64, now: u64) -> u64 {
    now.saturating_sub(joined) / DAY
}

/// Участник сервера: (id, момент вступления unix). Боты в список не попадают.
pub type Member = (u64, u64);

/// Разовый пересчёт: каждому по числу полных дней со вступления. Возвращает, скольким начислено.
pub fn backfill(store: &Store, members: &[Member], now: u64) -> usize {
    members
        .iter()
        .filter(|(user, joined)| {
            let days = days_since(*joined, now);
            days > 0 && store.grant(*user, &format!("backfill:{user}"), days, now)
        })
        .count()
}

/// Ежедневное очко за конкретные сутки (`day` — индекс суток по Киеву).
pub fn daily(store: &Store, members: &[Member], day: u64, now: u64) -> usize {
    members.iter().filter(|(user, _)| store.grant(*user, &format!("daily:{day}:{user}"), 1, now)).count()
}

async fn fetch_members(http: &Http, guild: GuildId) -> Vec<Member> {
    let mut out = Vec::new();
    let mut after = None;
    loop {
        let page = match guild.members(http, Some(1000), after).await {
            Ok(p) => p,
            Err(e) => {
                tracing::error!("список участников: {e}");
                break;
            }
        };
        let Some(last) = page.last() else { break };
        after = Some(last.user.id);
        let n = page.len();
        out.extend(page.iter().filter(|m| !m.user.bot).map(|m| {
            let joined = m.joined_at.map(|t| t.unix_timestamp().max(0) as u64).unwrap_or_else(now);
            (m.user.id.get(), joined)
        }));
        if n < 1000 {
            break;
        }
    }
    out
}

/// Запуск при старте бота: пересчёт (один раз за всю жизнь базы), потом цикл «в полночь +1».
pub async fn run(store: Store, http: Arc<Http>, guild: GuildId) {
    let t = now();
    let today = day_index(t);
    // Сначала занимаем сегодняшнее ежедневное очко, чтобы пересчёт (он уже считает дни по сегодня) его не удвоил.
    let first_daily_today = store.claim(&format!("daily-run:{today}"), t);
    let members = fetch_members(&http, guild).await;
    if members.is_empty() {
        tracing::warn!("участников нет или список не получен (нужен intent GUILD_MEMBERS): очки не начислены");
    } else if store.claim("backfill-joined-v1", t) {
        let n = backfill(&store, &members, t);
        tracing::info!(участников = members.len(), начислено = n, "пересчёт очков со дня вступления");
    } else if first_daily_today {
        let n = daily(&store, &members, today, t);
        tracing::info!(начислено = n, "ежедневные очки (догнали после простоя)");
    }
    loop {
        let t = now();
        tokio::time::sleep(Duration::from_secs(next_boundary(t).saturating_sub(t) + 1)).await;
        let t = now();
        let day = day_index(t);
        if !store.claim(&format!("daily-run:{day}"), t) {
            continue;
        }
        let members = fetch_members(&http, guild).await;
        let n = daily(&store, &members, day, t);
        tracing::info!(начислено = n, "ежедневные очки");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luck::ledger::Ledger;

    #[test]
    fn backfill_gives_one_point_per_full_day_and_only_once() {
        let s = Store::memory().unwrap();
        let t = 1000 * DAY;
        let members = [(1, t - 10 * DAY - 5), (2, t - 3600), (3, t - 400 * DAY)];
        assert_eq!(backfill(&s, &members, t), 2, "тот, кто вступил час назад, пока без очков");
        assert_eq!(s.profile(1).points, 10);
        assert_eq!(s.profile(2).points, 0);
        assert_eq!(s.profile(3).points, 400);
        assert_eq!(backfill(&s, &members, t), 0, "повторный пересчёт ничего не добавляет");
        assert_eq!(s.profile(1).points, 10);
        assert!(s.broken_balances().is_empty());
    }

    #[test]
    fn daily_point_is_once_per_day_per_member() {
        let s = Store::memory().unwrap();
        let m = [(7, 0), (8, 0)];
        assert_eq!(daily(&s, &m, 50, 1), 2);
        assert_eq!(daily(&s, &m, 50, 2), 0, "второй запуск за те же сутки");
        assert_eq!(daily(&s, &m, 51, 3), 2);
        assert_eq!(s.profile(7).points, 2);
    }

    #[test]
    fn day_boundary_is_kyiv_midnight() {
        let midnight_utc_plus2 = 10 * DAY - KYIV_OFFSET;
        assert_eq!(day_index(midnight_utc_plus2 - 1), 9);
        assert_eq!(day_index(midnight_utc_plus2), 10);
        assert_eq!(next_boundary(midnight_utc_plus2), 11 * DAY - KYIV_OFFSET);
    }
}

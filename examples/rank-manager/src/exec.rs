//! Очередь правок с учётом лимитов Discord. Один клиент на весь сервер:
//! параллелизм не нужен, потому что корзина лимита общая на гильдию.

use crate::plan::{Change, RoleId, UserId};
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::{Instant, sleep, sleep_until};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Add { user: UserId, role: RoleId },
    Remove { user: UserId, role: RoleId },
    /// PATCH участника с полным списком ролей: одна правка вместо двух, но затирает
    /// роли, выданные кем-то параллельно между чтением и записью.
    Set { user: UserId, roles: Vec<RoleId> },
}

impl Op {
    /// Ключ маршрута (шаблон без id), как в документации лимитов.
    pub fn route(&self) -> &'static str {
        match self {
            Op::Add { .. } => "PUT /guilds/:g/members/:u/roles/:r",
            Op::Remove { .. } => "DELETE /guilds/:g/members/:u/roles/:r",
            Op::Set { .. } => "PATCH /guilds/:g/members/:u",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub status: u16,
    /// Из заголовков X-RateLimit-*.
    pub bucket: Option<String>,
    pub remaining: Option<u32>,
    pub reset_after: Option<Duration>,
    /// Из Retry-After или тела 429.
    pub retry_after: Option<Duration>,
    pub global: bool,
}

pub trait Transport {
    fn send(&self, op: &Op) -> impl Future<Output = Result<Reply, String>>;
}

#[derive(Debug, Default)]
pub struct Stats {
    pub ok: usize,
    pub skipped_404: usize,
    pub rate_limited: usize,
    pub failed: usize,
    pub aborted: bool,
    pub requests: usize,
    pub elapsed: Duration,
}

/// Превращает правки в запросы. `current_roles` нужен только для `Set`.
/// При `atomic` обмен роли делается двумя запросами (без гонки, но вдвое дороже).
pub fn to_ops(
    changes: &[Change],
    current_roles: &HashMap<UserId, Vec<RoleId>>,
    rank_roles: &[RoleId],
    atomic: bool,
) -> Vec<Op> {
    let mut ops = Vec::new();
    for c in changes {
        match (c.add, c.remove.as_slice()) {
            (Some(role), []) => ops.push(Op::Add { user: c.user, role }),
            (None, rem) => ops.extend(rem.iter().map(|&role| Op::Remove { user: c.user, role })),
            (Some(role), rem) if atomic => {
                ops.extend(rem.iter().map(|&r| Op::Remove { user: c.user, role: r }));
                ops.push(Op::Add { user: c.user, role });
            }
            (Some(role), rem) => {
                let mut roles: Vec<RoleId> = current_roles
                    .get(&c.user)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|r| !rem.contains(r) && !rank_roles.contains(r))
                    .collect();
                roles.push(role);
                ops.push(Op::Set { user: c.user, roles });
            }
        }
    }
    ops
}

const GLOBAL_PER_SEC: u32 = 40; // с запасом от 50 запросов в секунду
const MAX_RETRIES: u32 = 5;

struct Bucket {
    remaining: u32,
    reset_at: Instant,
}

pub async fn run<T: Transport>(t: &T, ops: &[Op]) -> Stats {
    let start = Instant::now();
    let mut st = Stats::default();
    let mut route_bucket: HashMap<&'static str, String> = HashMap::new();
    let mut buckets: HashMap<String, Bucket> = HashMap::new();
    let mut global_until = Instant::now();
    let gap = Duration::from_secs(1) / GLOBAL_PER_SEC;
    let mut next_slot = Instant::now();

    'ops: for op in ops {
        let mut tries = 0;
        loop {
            // 1) ждём, если корзина маршрута пуста; не бьёмся в 429 заранее
            if let Some(b) = route_bucket.get(op.route()).and_then(|id| buckets.get(id)) {
                if b.remaining == 0 && b.reset_at > Instant::now() {
                    sleep_until(b.reset_at).await;
                }
            }
            // 2) общий потолок и глобальный 429
            sleep_until(next_slot.max(global_until)).await;
            next_slot = Instant::now() + gap;

            st.requests += 1;
            let r = match t.send(op).await {
                Ok(r) => r,
                Err(_) if tries < MAX_RETRIES => {
                    tries += 1;
                    sleep(Duration::from_millis(250 * 2u64.pow(tries))).await;
                    continue;
                }
                Err(_) => {
                    st.failed += 1;
                    continue 'ops;
                }
            };
            if let (Some(id), Some(rem), Some(after)) = (&r.bucket, r.remaining, r.reset_after) {
                route_bucket.insert(op.route(), id.clone());
                buckets.insert(id.clone(), Bucket { remaining: rem, reset_at: Instant::now() + after });
            }
            match r.status {
                200..=204 => {
                    st.ok += 1;
                    continue 'ops;
                }
                404 => {
                    // участник ушёл или роль удалена: пропускаем, не повторяем
                    st.skipped_404 += 1;
                    continue 'ops;
                }
                429 if tries < MAX_RETRIES => {
                    tries += 1;
                    st.rate_limited += 1;
                    let wait = r.retry_after.unwrap_or(Duration::from_secs(1)) + Duration::from_millis(50);
                    if r.global {
                        global_until = Instant::now() + wait;
                    } else if let Some(b) = r.bucket.as_ref().and_then(|id| buckets.get_mut(id)) {
                        b.remaining = 0;
                        b.reset_at = Instant::now() + wait;
                    } else {
                        sleep(wait).await;
                    }
                    continue;
                }
                401 | 403 => {
                    // нет прав или токен отозван. Каждый такой ответ идёт в счёт
                    // лимита невалидных запросов (10 000 за 10 минут, потом бан по IP): стоп.
                    st.failed += 1;
                    st.aborted = true;
                    break 'ops;
                }
                _ => {
                    st.failed += 1;
                    continue 'ops;
                }
            }
        }
    }
    st.elapsed = start.elapsed();
    st
}

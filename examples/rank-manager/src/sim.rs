//! Имитация Discord: лимит окном и состояние ролей. Время виртуальное (tokio start_paused),
//! поэтому «часы» ожидания считаются мгновенно.

use crate::exec::{Op, Reply, Transport};
use crate::plan::{RoleId, UserId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::time::Instant;

pub struct Mock {
    pub members: RefCell<HashMap<UserId, HashSet<RoleId>>>,
    limit: u32,
    window: Duration,
    state: RefCell<(Instant, u32)>,
}

impl Mock {
    /// Допущение: `limit` запросов на окно `window` на гильдию. Реальные цифры в документации
    /// не опубликованы, их сообщают заголовки X-RateLimit-*.
    pub fn new(limit: u32, window: Duration, members: HashMap<UserId, HashSet<RoleId>>) -> Self {
        Self { members: RefCell::new(members), limit, window, state: RefCell::new((Instant::now(), 0)) }
    }
}

impl Transport for Mock {
    async fn send(&self, op: &Op) -> Result<Reply, String> {
        let now = Instant::now();
        let mut s = self.state.borrow_mut();
        if now >= s.0 + self.window {
            *s = (now, 0);
        }
        let reset_after = s.0 + self.window - now;
        if s.1 >= self.limit {
            return Ok(Reply {
                status: 429,
                bucket: Some("mock".into()),
                remaining: Some(0),
                reset_after: Some(reset_after),
                retry_after: Some(reset_after),
                global: false,
            });
        }
        s.1 += 1;
        let mut m = self.members.borrow_mut();
        match op {
            Op::Add { user, role } => {
                m.entry(*user).or_default().insert(*role);
            }
            Op::Remove { user, role } => {
                m.entry(*user).or_default().remove(role);
            }
            Op::Set { user, roles } => {
                m.insert(*user, roles.iter().copied().collect());
            }
        }
        Ok(Reply {
            status: 204,
            bucket: Some("mock".into()),
            remaining: Some(self.limit - s.1),
            reset_after: Some(reset_after),
            ..Reply::default()
        })
    }
}

/// Детерминированный генератор (xorshift), чтобы вывод был воспроизводим.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

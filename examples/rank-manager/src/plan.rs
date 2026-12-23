//! Чистая логика без сети: из рейтинга и текущих ролей получаем минимальный список правок.

use std::collections::{HashMap, HashSet};

pub type UserId = u64;
pub type RoleId = u64;

/// Одна ступень: роль выдаётся `size` соседним местам рейтинга.
/// `size = 1` даёт точную роль «топ N», `size = 10` даёт «места 11–20».
#[derive(Clone, Debug)]
pub struct Tier {
    pub role: RoleId,
    pub size: usize,
}

/// Ступени идут подряд: первая покрывает места 1..=size, следующая продолжает.
#[derive(Clone, Debug)]
pub struct Layout {
    pub tiers: Vec<Tier>,
}

impl Layout {
    pub fn tier_of_rank(&self, rank0: usize) -> Option<usize> {
        let mut start = 0;
        for (i, t) in self.tiers.iter().enumerate() {
            if rank0 < start + t.size {
                return Some(i);
            }
            start += t.size;
        }
        None
    }

    pub fn role_of_rank(&self, rank0: usize) -> Option<RoleId> {
        self.tier_of_rank(rank0).map(|i| self.tiers[i].role)
    }

    pub fn rank_roles(&self) -> HashSet<RoleId> {
        self.tiers.iter().map(|t| t.role).collect()
    }

    fn tier_index_of_role(&self, role: RoleId) -> Option<usize> {
        self.tiers.iter().position(|t| t.role == role)
    }
}

/// Места по очкам: больше очков выше, при равенстве меньший id выше (детерминированно).
pub fn ranking(scores: &HashMap<UserId, i64>) -> Vec<UserId> {
    let mut v: Vec<_> = scores.iter().map(|(u, s)| (*u, *s)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().map(|(u, _)| u).collect()
}

/// Что сделать с одним участником.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub user: UserId,
    pub remove: Vec<RoleId>,
    pub add: Option<RoleId>,
    /// Чем меньше, тем важнее (верхняя ступень): так верх рейтинга обновляется первым.
    pub priority: usize,
}

/// Диф желаемого и текущего. Пустой результат значит «всё уже так».
/// `current`: роли участников (хотя бы тех, у кого есть ранговые роли).
pub fn plan(
    layout: &Layout,
    ranked: &[UserId],
    current: &HashMap<UserId, HashSet<RoleId>>,
) -> Vec<Change> {
    let rank_roles = layout.rank_roles();
    let mut want: HashMap<UserId, RoleId> = HashMap::new();
    for (i, u) in ranked.iter().enumerate() {
        if let Some(r) = layout.role_of_rank(i) {
            want.insert(*u, r);
        }
    }

    let mut users: HashSet<UserId> = want.keys().copied().collect();
    users.extend(current.keys().copied());

    let empty = HashSet::new();
    let mut out = Vec::new();
    for u in users {
        let have: Vec<RoleId> = current
            .get(&u)
            .unwrap_or(&empty)
            .iter()
            .copied()
            .filter(|r| rank_roles.contains(r))
            .collect();
        let target = want.get(&u).copied();
        let add = target.filter(|t| !have.contains(t));
        let mut remove: Vec<RoleId> = have.iter().copied().filter(|r| Some(*r) != target).collect();
        remove.sort_unstable();
        if add.is_none() && remove.is_empty() {
            continue;
        }
        let priority = add
            .into_iter()
            .chain(remove.iter().copied())
            .filter_map(|r| layout.tier_index_of_role(r))
            .min()
            .unwrap_or(usize::MAX);
        out.push(Change { user: u, remove, add, priority });
    }
    out.sort_by_key(|c| (c.priority, c.user));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(sizes: &[usize]) -> Layout {
        Layout { tiers: sizes.iter().enumerate().map(|(i, s)| Tier { role: 1000 + i as u64, size: *s }).collect() }
    }

    fn state(layout: &Layout, ranked: &[UserId]) -> HashMap<UserId, HashSet<RoleId>> {
        let mut m = HashMap::new();
        for (i, u) in ranked.iter().enumerate() {
            if let Some(r) = layout.role_of_rank(i) {
                m.insert(*u, HashSet::from([r, 7])); // 7: чужая роль, её трогать нельзя
            }
        }
        m
    }

    fn apply(c: &Change, m: &mut HashMap<UserId, HashSet<RoleId>>) {
        let e = m.entry(c.user).or_default();
        for r in &c.remove {
            e.remove(r);
        }
        if let Some(a) = c.add {
            e.insert(a);
        }
    }

    /// Пользователь с 90-го места прыгает на 13-е.
    fn jump(n: usize) -> (Vec<UserId>, Vec<UserId>) {
        let before: Vec<UserId> = (1..=n as u64).collect();
        let mut after = before.clone();
        let u = after.remove(89);
        after.insert(12, u);
        (before, after)
    }

    #[test]
    fn exact_roles_shift_many() {
        let l = layout(&vec![1; 100]);
        let (b, a) = jump(100);
        let changes = plan(&l, &a, &state(&l, &b));
        assert_eq!(changes.len(), 78); // 13..=90: сдвиг на одно место каждому
    }

    #[test]
    fn hybrid_touches_only_boundaries() {
        // точные места 1–13, дальше ступени 14–25, 26–50, 51–100
        let l = layout(&[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 12, 25, 50]);
        let (b, a) = jump(100);
        assert_eq!(plan(&l, &a, &state(&l, &b)).len(), 4);
    }

    #[test]
    fn idempotent_and_applies_to_target() {
        let l = layout(&[1, 1, 1, 7, 15, 75]);
        let (b, a) = jump(100);
        let mut cur = state(&l, &b);
        for c in plan(&l, &a, &cur) {
            apply(&c, &mut cur);
        }
        assert!(plan(&l, &a, &cur).is_empty());
        assert!(cur.values().all(|s| s.contains(&7))); // чужая роль цела
    }

    #[test]
    fn cleans_leavers_and_duplicates() {
        let l = layout(&[1, 2]);
        let ranked = vec![10, 11];
        let mut cur = HashMap::new();
        cur.insert(10, HashSet::from([1000, 1001])); // две ранговые роли
        cur.insert(99, HashSet::from([1001])); // ушёл из рейтинга
        let ch = plan(&l, &ranked, &cur);
        assert!(ch.iter().any(|c| c.user == 10 && c.remove == vec![1001] && c.add.is_none()));
        assert!(ch.iter().any(|c| c.user == 99 && c.remove == vec![1001]));
        assert!(ch.iter().any(|c| c.user == 11 && c.add == Some(1001)));
    }

    #[test]
    fn top_first() {
        let l = layout(&[1, 1, 5]);
        let ch = plan(&l, &[2, 1, 3], &state(&l, &[1, 2, 3]));
        assert_eq!(ch[0].priority, 0);
    }
}

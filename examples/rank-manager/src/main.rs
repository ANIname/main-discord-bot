mod discord;
mod exec;
mod plan;
mod sim;

use plan::{Layout, RoleId, Tier, UserId};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

fn layout(sizes: &[usize]) -> Layout {
    Layout { tiers: sizes.iter().enumerate().map(|(i, &s)| Tier { role: 1000 + i as u64, size: s }).collect() }
}

fn layouts() -> Vec<(&'static str, Layout)> {
    vec![
        ("точные 1–100 (как в старом боте)", layout(&[1; 100])),
        ("точные 1–13 + ступени 14–25, 26–50, 51–100", layout(&[vec![1; 13], vec![12, 25, 50]].concat())),
        ("ступени 1, 2–3, 4–10, 11–25, 26–100", layout(&[1, 2, 7, 15, 75])),
    ]
}

/// Один проход синхронизации: рейтинг, диф, запросы. Возвращает статистику.
async fn sync<T: exec::Transport>(
    t: &T,
    l: &Layout,
    scores: &HashMap<UserId, i64>,
    cur: &HashMap<UserId, HashSet<RoleId>>,
    atomic: bool,
) -> exec::Stats {
    let changes = plan::plan(l, &plan::ranking(scores), cur);
    let roles: HashMap<_, _> = cur.iter().map(|(u, r)| (*u, r.iter().copied().collect())).collect();
    let rr: Vec<RoleId> = l.rank_roles().into_iter().collect();
    exec::run(t, &exec::to_ops(&changes, &roles, &rr, atomic)).await
}

fn members_for(l: &Layout, scores: &HashMap<UserId, i64>) -> HashMap<UserId, HashSet<RoleId>> {
    let mut m: HashMap<UserId, HashSet<RoleId>> = scores.keys().map(|u| (*u, HashSet::from([7]))).collect();
    for (i, u) in plan::ranking(scores).iter().enumerate() {
        if let Some(r) = l.role_of_rank(i) {
            m.get_mut(u).unwrap().insert(r);
        }
    }
    m
}

fn base_scores() -> HashMap<UserId, i64> {
    (1..=100u64).map(|u| (u, 10_000 - (u as i64) * 90)).collect()
}

async fn simulate() {
    let (limit, window) = (10u32, Duration::from_secs(10));
    println!("Допущение лимита: {limit} запросов на {} с (реальный лимит читаем из заголовков).\n", window.as_secs());

    println!("Сценарий 1: игрок с 90-го места прыгает на 13-е (100 игроков)");
    for (name, l) in layouts() {
        let mut scores = base_scores();
        let cur = members_for(&l, &scores);
        scores.insert(90, scores[&13] + 1);
        let mock = sim::Mock::new(limit, window, cur.clone());
        let st = sync(&mock, &l, &scores, &cur, false).await;
        let ok = sync(&mock, &l, &scores, &mock.members.borrow().clone(), false).await.requests == 0;
        println!("  {name}: правок {}, 429: {}, время {} с, итог верный: {}", st.ok, st.rate_limited, st.elapsed.as_secs(), ok);
    }

    println!("\nСценарий 2: день активности, 400 событий очков у 100 игроков");
    for batch in [1usize, 20] {
        println!(" синхронизация после каждых {batch} событий:");
        for (name, l) in layouts() {
            let mut rng = sim::Rng(0x9E3779B97F4A7C15);
            let mut scores = base_scores();
            let mock = sim::Mock::new(limit, window, members_for(&l, &scores));
            let (mut edits, mut limited, mut secs) = (0, 0, 0);
            for i in 1..=400 {
                let u = 1 + rng.below(100);
                let max = if rng.below(10) == 0 { 4000 } else { 300 };
                *scores.get_mut(&u).unwrap() += 1 + rng.below(max) as i64;
                if i % batch == 0 {
                    let cur = mock.members.borrow().clone();
                    let st = sync(&mock, &l, &scores, &cur, false).await;
                    (edits, limited, secs) = (edits + st.ok, limited + st.rate_limited, secs + st.elapsed.as_secs());
                }
            }
            println!("  {name}: правок {edits}, 429: {limited}, ожидание суммарно {secs} с");
        }
    }
}

#[derive(Deserialize)]
struct Config {
    guild_id: String,
    tiers: Vec<ConfigTier>,
}
#[derive(Deserialize)]
struct ConfigTier {
    role_id: String,
    size: usize,
}

async fn live(args: &[String]) -> Result<(), String> {
    let apply = args.iter().any(|a| a == "--apply");
    let atomic = args.iter().any(|a| a == "--atomic");
    let path = |flag: &str, default: &str| {
        args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned().unwrap_or(default.into())
    };
    let cfg: Config = serde_json::from_str(&std::fs::read_to_string(path("--config", "config.json")).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let raw: HashMap<String, i64> =
        serde_json::from_str(&std::fs::read_to_string(path("--scores", "scores.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let scores: HashMap<UserId, i64> = raw.into_iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect();
    let l = Layout {
        tiers: cfg
            .tiers
            .iter()
            .map(|t| Ok(Tier { role: t.role_id.parse().map_err(|_| "bad role_id")?, size: t.size }))
            .collect::<Result<_, String>>()?,
    };
    let token = std::env::var("DISCORD_TOKEN").map_err(|_| "нужна переменная DISCORD_TOKEN")?;
    let rest = discord::Rest::new(token, cfg.guild_id.parse().map_err(|_| "bad guild_id")?);

    let members = rest.list_members().await?;
    let cur_vec = members.clone();
    let cur: HashMap<UserId, HashSet<RoleId>> = members.into_iter().map(|(u, r)| (u, r.into_iter().collect())).collect();
    // в рейтинг попадают только те, кто сейчас на сервере
    let scores: HashMap<_, _> = scores.into_iter().filter(|(u, _)| cur.contains_key(u)).collect();
    let changes = plan::plan(&l, &plan::ranking(&scores), &cur);
    let rr: Vec<RoleId> = l.rank_roles().into_iter().collect();
    let ops = exec::to_ops(&changes, &cur_vec, &rr, atomic);
    println!("правок участников: {}, запросов: {}", changes.len(), ops.len());
    if !apply {
        println!("сухой прогон; чтобы применить, добавь --apply");
        return Ok(());
    }
    let st = exec::run(&rest, &ops).await;
    println!("{st:?}");
    if st.aborted { Err("остановлено: 401/403".into()) } else { Ok(()) }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("live") => {
            if let Err(e) = live(&args[1..]).await {
                eprintln!("ошибка: {e}");
                std::process::exit(1);
            }
        }
        _ => {
            // имитацию гоним на виртуальных часах: ожидание лимитов не тратит реальное время
            tokio::time::pause();
            simulate().await;
        }
    }
}

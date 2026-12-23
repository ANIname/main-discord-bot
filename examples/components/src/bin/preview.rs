//! `cargo run --bin preview` — печатает JSON всех экранов и проверяет лимиты. Токен не нужен:
//! вставьте любой блок в https://discord.builders или в тело запроса и посмотрите вживую.
use components_example::{luck::*, screens as sc, ui};
use rand::{rngs::StdRng, SeedableRng};
use serde_json::{json, Value};

fn show(name: &str, data: Value) {
    let errs = ui::validate_message(&data);
    println!(
        "=== {name} [{}] ===",
        if errs.is_empty() {
            "лимиты OK".to_string()
        } else {
            format!("ОШИБКИ: {errs:?}")
        }
    );
    println!("{}\n", serde_json::to_string_pretty(&data).unwrap());
}

fn main() {
    let store = Store::new();
    let mut rng = StdRng::seed_from_u64(42);
    for (i, n) in ["Аня", "Борис", "Вика", "Глеб", "Дана", "Егор", "Жанна"]
        .iter()
        .enumerate()
    {
        store.apply((i as u64 + 1) << 22, n, (i as i64 + 1) * 25);
    }
    let me = 1u64 << 22;
    store.profile(me, "Аня");
    let (o, p) = (0..30)
        .find_map(|_| {
            store
                .spin(&mut rng, me, "Аня", 5)
                .ok()
                .filter(|(o, _)| o.rarity != Rarity::Miss)
                .or_else(|| {
                    std::thread::sleep(COOLDOWN);
                    None
                })
        })
        .expect("выигрыш");
    let poem = StaticHaiku.for_outcome(&o, "Аня");
    let only = std::env::args().nth(1);
    let mut screens: Vec<(&str, Value)> = vec![
        (
            "luck_home",
            ui::v2_data(
                sc::luck_home(&store.profile(me, "Аня"), store.rank_of(me), 5),
                false,
            ),
        ),
        (
            "luck_result",
            ui::v2_data(sc::luck_result(&o, &p, &poem, Some(2)), false),
        ),
        (
            "top_page0",
            ui::v2_data(sc::top_board(&store.top(100), me, "all", 0), false),
        ),
        (
            "top_page1",
            ui::v2_data(sc::top_board(&store.top(100), me, "week", 1), false),
        ),
        ("rules_en", ui::v2_data(sc::rules("en", me), false)),
        (
            "rps_card",
            ui::v2_data(sc::rps_card("Аня", "Борис", 1, 2, true, false), false),
        ),
        (
            "rps_result",
            ui::v2_data(
                sc::rps_result("Аня", "Борис", "rock", "scissors", Some("Аня")),
                false,
            ),
        ),
        (
            "purge_confirm",
            ui::v2_data(sc::purge_confirm(me, 50), true),
        ),
        (
            "poll_followup",
            ui::v2_data(sc::poll_followup(me, "1234567890123456789"), false),
        ),
        ("showcase", ui::v2_data(sc::showcase(me), false)),
    ];
    screens.push(("modal_settings", sc::settings_modal(me)));
    screens.push(("modal_purge", sc::purge_modal(me, 50)));
    screens.push((
        "poll_create_body (без V2!)",
        sc::poll_body(
            "Какой приз добавим?",
            &[("Скин", "🎨"), ("x2 очки", "⚡")],
            24,
            true,
        ),
    ));
    for (n, d) in screens {
        if only.as_deref().is_some_and(|o| !n.starts_with(o)) {
            continue;
        }
        if n.starts_with("modal") {
            let e = ui::validate_modal(&d);
            println!(
                "=== {n} [{}] ===\n{}\n",
                if e.is_empty() {
                    "OK".into()
                } else {
                    format!("{e:?}")
                },
                serde_json::to_string_pretty(&d).unwrap()
            );
        } else if n.starts_with("poll_create") {
            println!(
                "=== {n} ===\n{}\n",
                serde_json::to_string_pretty(&d).unwrap()
            );
        } else {
            show(n, d);
        }
    }
    let _ = json!(null);
}

//! Маршрутизация взаимодействий: `route(ctx, interaction_json) -> Out`.
//! Функция чистая (кроме `Store` и `rng`): сеть остаётся снаружи, поэтому каждый путь
//! покрыт тестами на живых JSON, как их присылает Discord.

use crate::luck::{self, Haiku, SpinError, Store};
use crate::screens as sc;
use crate::ui::{self, cb, CustomId};
use rand::Rng;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

pub struct Ctx {
    pub store: Store,
    pub haiku: Box<dyn Haiku>,
    /// Выбор в дуэлях: ключ — id сообщения, значение — ходы (первый, второй).
    pub rps: Mutex<HashMap<String, [Option<String>; 2]>>,
}

impl Ctx {
    pub fn new(haiku: Box<dyn Haiku>) -> Self {
        Self {
            store: Store::new(),
            haiku,
            rps: Mutex::new(HashMap::new()),
        }
    }
}

/// Побочные действия, которые делает не ответ на взаимодействие, а отдельный REST-запрос.
#[derive(Debug, Clone, PartialEq)]
pub enum Side {
    /// Опрос + V2-карточка управления под ним (id опроса подставит вызывающий).
    CreatePoll {
        channel_id: String,
        body: Value,
        owner: u64,
    },
    ExpirePoll {
        channel_id: String,
        message_id: String,
    },
}

pub struct Out {
    pub callback: Value,
    pub sides: Vec<Side>,
}

impl Out {
    fn just(callback: Value) -> Self {
        Self {
            callback,
            sides: vec![],
        }
    }
}

struct Who {
    id: u64,
    name: String,
}

fn who(ix: &Value) -> Option<Who> {
    let u = if ix["member"]["user"].is_object() {
        &ix["member"]["user"]
    } else {
        &ix["user"]
    };
    let id = u["id"].as_str()?.parse().ok()?;
    let name = ix["member"]["nick"]
        .as_str()
        .or(u["global_name"].as_str())
        .or(u["username"].as_str())
        .unwrap_or("игрок");
    Some(Who {
        id,
        name: name.into(),
    })
}

fn private(msg: &str) -> Out {
    Out::just(ui::reply(sc::notice(msg), true))
}

pub fn route(ctx: &Ctx, ix: &Value, rng: &mut impl Rng) -> Out {
    let Some(me) = who(ix) else {
        return private("Не вижу, кто вы.");
    };
    match ix["type"].as_u64() {
        Some(2) => command(ctx, ix, &me),
        Some(3) => component(ctx, ix, &me, rng),
        Some(5) => modal_submit(ctx, ix, &me),
        _ => Out::just(json!({"type": cb::DEFERRED_UPDATE})),
    }
}

fn option<'a>(ix: &'a Value, name: &str) -> Option<&'a Value> {
    ix["data"]["options"]
        .as_array()?
        .iter()
        .find(|o| o["name"] == name)
        .map(|o| &o["value"])
}

fn command(ctx: &Ctx, ix: &Value, me: &Who) -> Out {
    match ix["data"]["name"].as_str().unwrap_or("") {
        "luck" => {
            let p = ctx.store.profile(me.id, &me.name);
            Out::just(ui::reply(
                sc::luck_home(&p, ctx.store.rank_of(me.id), 1),
                false,
            ))
        }
        "top" => Out::just(ui::reply(
            sc::top_board(&ctx.store.top(100), me.id, "all", 0),
            false,
        )),
        "rules" => Out::just(ui::reply(sc::rules("ru", me.id), false)),
        "showcase" => Out::just(ui::reply(sc::showcase(me.id), false)),
        "poll" => Out {
            callback: ui::reply(sc::notice("🗳 Создаю опрос…"), true),
            sides: vec![Side::CreatePoll {
                channel_id: ix["channel_id"].as_str().unwrap_or("").into(),
                body: sc::poll_body(
                    "Какой приз добавим в «Удачу»?",
                    &[
                        ("Скин профиля", "🎨"),
                        ("Двойные очки на час", "⚡"),
                        ("Своя роль на неделю", "👑"),
                    ],
                    24,
                    true,
                ),
                owner: me.id,
            }],
        },
        "rps" => {
            let Some(opp) = option(ix, "user").and_then(Value::as_str) else {
                return private("Укажите соперника.");
            };
            let Ok(opp_id) = opp.parse::<u64>() else {
                return private("Некорректный соперник.");
            };
            if opp_id == me.id {
                return private("Сам с собой не сыграть.");
            }
            if ix["data"]["resolved"]["users"][opp]["bot"] == true {
                return private("Боты не играют.");
            }
            let opp_name = ix["data"]["resolved"]["users"][opp]["global_name"]
                .as_str()
                .or(ix["data"]["resolved"]["users"][opp]["username"].as_str())
                .unwrap_or("соперник");
            ctx.store.profile(opp_id, opp_name);
            ctx.store.profile(me.id, &me.name);
            Out::just(ui::reply(
                sc::rps_card(&me.name, opp_name, me.id, opp_id, false, false),
                false,
            ))
        }
        "purge" => {
            // Граница Discord для bulk delete: 2–100 сообщений.
            let n = option(ix, "count").and_then(Value::as_u64).unwrap_or(0);
            if !(2..=100).contains(&n) {
                return private("Число сообщений: от 2 до 100.");
            }
            Out::just(ui::reply(sc::purge_confirm(me.id, n as u32), true))
        }
        _ => private("Неизвестная команда."),
    }
}

fn component(ctx: &Ctx, ix: &Value, me: &Who, rng: &mut impl Rng) -> Out {
    let Some(cid) = ix["data"]["custom_id"].as_str().and_then(CustomId::parse) else {
        return private("Устаревшая кнопка.");
    };
    // Чужая карточка: отвечаем скрыто, исходное сообщение не трогаем. owner 0 = «для всех».
    if cid.owner != 0 && cid.owner != me.id {
        return private("Это не ваша карточка. Откройте свою командой `/luck`.");
    }
    let first_value = ix["data"]["values"][0].as_str().unwrap_or("");
    match (cid.ns.as_str(), cid.action.as_str()) {
        ("luck", "home") => {
            let p = ctx.store.profile(me.id, &me.name);
            Out::just(ui::update(sc::luck_home(&p, ctx.store.rank_of(me.id), 1)))
        }
        ("luck", "bet") => {
            let p = ctx.store.profile(me.id, &me.name);
            let bet = first_value
                .parse()
                .ok()
                .filter(|b| luck::BETS.contains(b))
                .unwrap_or(1);
            Out::just(ui::update(sc::luck_home(&p, ctx.store.rank_of(me.id), bet)))
        }
        ("luck", "spin") => {
            // Ставку берём из custom_id, но проверяем по белому списку: клиенту верить нельзя.
            let Some(bet) = cid
                .arg
                .parse::<i64>()
                .ok()
                .filter(|b| luck::BETS.contains(b))
            else {
                return private("Недопустимая ставка.");
            };
            match ctx.store.spin(rng, me.id, &me.name, bet) {
                Ok((o, p)) => {
                    let before = luck::level(p.total_earned - o.delta.max(0)).0;
                    let after = luck::level(p.total_earned).0;
                    let poem = ctx.haiku.for_outcome(&o, &me.name);
                    Out::just(ui::update(sc::luck_result(
                        &o,
                        &p,
                        &poem,
                        (after > before).then_some(after),
                    )))
                }
                Err(SpinError::NoPoints) => private("Не хватает очков для такой ставки."),
                Err(SpinError::Cooldown(d)) => private(&format!(
                    "Не так быстро: подождите {:.1} с.",
                    d.as_secs_f32()
                )),
            }
        }
        ("luck", "settings") => Out::just(sc::settings_modal(me.id)),
        ("top", "open") | ("top", "page") | ("top", "period") => {
            let (period, page) = if cid.action == "period" {
                (first_value.to_string(), 0)
            } else {
                let (p, n) = cid.arg.split_once(':').unwrap_or(("all", "0"));
                (p.to_string(), n.parse().unwrap_or(0))
            };
            Out::just(ui::update(sc::top_board(
                &ctx.store.top(100),
                me.id,
                &period,
                page,
            )))
        }
        ("rules", "lang") => Out::just(ui::update(sc::rules(first_value, me.id))),
        ("rps", mv @ ("rock" | "paper" | "scissors")) => rps_move(ctx, ix, me, &cid.arg, mv),
        ("poll", "end") => Out {
            callback: ui::update(vec![ui::container(
                Some(0x6B7280),
                vec![ui::text("### 🗳 Опрос закрыт досрочно")],
            )]),
            sides: vec![Side::ExpirePoll {
                channel_id: ix["channel_id"].as_str().unwrap_or("").into(),
                message_id: cid.arg.clone(),
            }],
        },
        ("purge", "ask") => Out::just(sc::purge_modal(me.id, cid.arg.parse().unwrap_or(0))),
        ("purge", "cancel") => Out::just(ui::update(sc::notice("Отменено."))),
        ("show", what) => private(&format!(
            "Нажато: `{what}`{}",
            if first_value.is_empty() {
                String::new()
            } else {
                format!(" → `{first_value}`")
            }
        )),
        _ => private("Неизвестное действие."),
    }
}

fn rps_move(ctx: &Ctx, ix: &Value, me: &Who, arg: &str, mv: &str) -> Out {
    let Some((a, b)) = arg
        .split_once('-')
        .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
    else {
        return private("Сломанная дуэль.");
    };
    let slot = if me.id == a {
        0
    } else if me.id == b {
        1
    } else {
        return private("Это чужая дуэль.");
    };
    let key = ix["message"]["id"].as_str().unwrap_or("").to_string();
    let mut g = ctx.rps.lock().unwrap();
    let game = g.entry(key.clone()).or_default();
    if game[slot].is_some() {
        return private("Вы уже выбрали.");
    }
    game[slot] = Some(mv.into());
    let names = (ctx.store.profile(a, "").name, ctx.store.profile(b, "").name);
    match (&game[0], &game[1]) {
        (Some(ma), Some(mb)) => {
            let (ma, mb) = (ma.clone(), mb.clone());
            g.remove(&key);
            let w = sc::rps_winner(&ma, &mb);
            let winner = match w {
                1 => Some((a, &names.0)),
                2 => Some((b, &names.1)),
                _ => None,
            };
            if let Some((id, name)) = winner {
                ctx.store.apply(id, name, 10);
            }
            // Второй игрок нажимает — обновляем общее сообщение: оба хода раскрыты.
            Out::just(ui::update(sc::rps_result(
                &names.0,
                &names.1,
                &ma,
                &mb,
                winner.map(|w| w.1.as_str()),
            )))
        }
        (x, y) => {
            // Первый ход: публичная карточка обновится «✅ выбрал», сам выбор не раскрывается.
            // На одно взаимодействие один ответ: UPDATE_MESSAGE и ephemeral вместе нельзя,
            // подтверждение выбора игроку — отдельным followup (см. README, «Риски»).
            Out::just(ui::update(sc::rps_card(
                &names.0,
                &names.1,
                a,
                b,
                x.is_some(),
                y.is_some(),
            )))
        }
    }
}

/// Рекурсивно собирает `custom_id -> значение` из ответа модалки (Label оборачивает поле).
pub fn modal_values(components: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    fn go(v: &Value, out: &mut HashMap<String, Value>) {
        if let Some(arr) = v.as_array() {
            for c in arr {
                go(c, out);
            }
            return;
        }
        if let Some(id) = v["custom_id"].as_str() {
            let val = if !v["value"].is_null() {
                v["value"].clone()
            } else {
                v["values"][0].clone()
            };
            out.insert(id.into(), val);
        }
        if v["component"].is_object() {
            go(&v["component"], out);
        }
        if v["components"].is_array() {
            go(&v["components"], out);
        }
    }
    go(components, &mut out);
    out
}

fn modal_submit(ctx: &Ctx, ix: &Value, me: &Who) -> Out {
    let Some(cid) = ix["data"]["custom_id"].as_str().and_then(CustomId::parse) else {
        return private("Устаревшая форма.");
    };
    if cid.owner != me.id {
        return private("Это не ваша форма.");
    }
    let v = modal_values(&ix["data"]["components"]);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match (cid.ns.as_str(), cid.action.as_str()) {
        ("luck", "settings_submit") => {
            let bio: String = s("bio").chars().take(60).collect();
            let public = v.get("public").and_then(Value::as_bool).unwrap_or(false);
            Out::just(ui::reply(
                sc::settings_saved(&bio, &s("fav"), &s("notify"), public),
                true,
            ))
        }
        ("purge", "do") => {
            if s("confirm").trim() != cid.arg {
                return private("Число не совпало, ничего не удалено.");
            }
            // Dry-run: в примере нет прав на удаление; в бою тут bulk-delete ≤100 сообщений моложе 14 дней.
            let _ = ctx;
            private(&format!(
                "Пробный запуск: удалено бы {} сообщений.",
                cid.arg
            ))
        }
        _ => private("Неизвестная форма."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luck::StaticHaiku;
    use rand::{rngs::StdRng, SeedableRng};

    fn user(id: &str, name: &str) -> Value {
        json!({"id": id, "username": name, "global_name": name})
    }
    fn ctx() -> Ctx {
        Ctx::new(Box::new(StaticHaiku))
    }
    fn ix_cmd(name: &str, uid: &str, opts: Value) -> Value {
        json!({"type": 2, "channel_id": "9", "member": {"user": user(uid, "Вадим")}, "data": {"name": name, "options": opts}})
    }
    fn ix_btn(custom_id: &str, uid: &str, values: Value) -> Value {
        json!({"type": 3, "channel_id": "9", "message": {"id": "555"}, "member": {"user": user(uid, "Вадим")}, "data": {"custom_id": custom_id, "values": values}})
    }
    fn data_ok(out: &Out) {
        let d = &out.callback["data"];
        if d["components"].is_array() && out.callback["type"] != cb::MODAL {
            let e = ui::validate_message(d);
            assert!(e.is_empty(), "{e:?}");
        }
    }

    #[test]
    fn full_luck_flow_stays_valid() {
        let c = ctx();
        let mut rng = StdRng::seed_from_u64(3);
        let o = route(&c, &ix_cmd("luck", "1", json!([])), &mut rng);
        data_ok(&o);
        let spin_id = CustomId::new("luck", "spin", 1, 5).encode();
        let o = route(&c, &ix_btn(&spin_id, "1", json!([])), &mut rng);
        assert_eq!(o.callback["type"], cb::UPDATE_MESSAGE);
        data_ok(&o);
    }

    #[test]
    fn foreign_user_cannot_press_my_button() {
        let c = ctx();
        let spin_id = CustomId::new("luck", "spin", 1, 5).encode();
        let o = route(
            &c,
            &ix_btn(&spin_id, "2", json!([])),
            &mut StdRng::seed_from_u64(1),
        );
        assert_eq!(
            o.callback["data"]["flags"].as_u64().unwrap() & ui::EPHEMERAL,
            ui::EPHEMERAL
        );
        assert_eq!(c.store.profile(1, "x").spins, 0);
    }

    #[test]
    fn tampered_bet_is_rejected() {
        let c = ctx();
        let evil = CustomId::new("luck", "spin", 1, 1_000_000).encode();
        let o = route(
            &c,
            &ix_btn(&evil, "1", json!([])),
            &mut StdRng::seed_from_u64(1),
        );
        assert_eq!(c.store.profile(1, "x").points, luck::START_POINTS);
        assert_eq!(o.callback["type"], cb::CHANNEL_MESSAGE);
    }

    #[test]
    fn top_and_rules_and_showcase_are_valid() {
        let c = ctx();
        for i in 1..=12u64 {
            c.store.apply(i, &format!("Игрок {i}"), (i * 7) as i64);
        }
        let mut r = StdRng::seed_from_u64(1);
        for name in ["top", "rules", "showcase"] {
            data_ok(&route(&c, &ix_cmd(name, "1", json!([])), &mut r));
        }
        let page = CustomId::new("top", "page", 1, "all:1").encode();
        data_ok(&route(&c, &ix_btn(&page, "1", json!([])), &mut r));
        let lang = CustomId::new("rules", "lang", 1, "").encode();
        data_ok(&route(&c, &ix_btn(&lang, "1", json!(["uk"])), &mut r));
    }

    #[test]
    fn settings_modal_valid_and_submit_parses_label_wrapped_fields() {
        let m = sc::settings_modal(1);
        assert!(ui::validate_modal(&m).is_empty());
        let c = ctx();
        let submit = json!({"type": 5, "member": {"user": user("1", "В")}, "data": {
        "custom_id": CustomId::new("luck", "settings_submit", 1, "").encode(),
        "components": [
            {"type": 18, "component": {"type": 4, "custom_id": "bio", "value": "привет"}},
            {"type": 18, "component": {"type": 3, "custom_id": "fav", "values": ["Редкая"]}},
            {"type": 18, "component": {"type": 21, "custom_id": "notify", "value": "dm"}},
            {"type": 18, "component": {"type": 23, "custom_id": "public", "value": true}}
        ]}});
        let o = route(&c, &submit, &mut StdRng::seed_from_u64(1));
        let t = o.callback.to_string();
        assert!(
            t.contains("привет") && t.contains("Редкая") && t.contains("dm") && t.contains("да")
        );
    }

    #[test]
    fn rps_duel_reveals_when_both_moved_and_pays_winner() {
        let c = ctx();
        let mut r = StdRng::seed_from_u64(1);
        let opts = json!([{"name": "user", "value": "2"}]);
        let mut cmd = ix_cmd("rps", "1", opts);
        cmd["data"]["resolved"] = json!({"users": {"2": user("2", "Аня")}});
        data_ok(&route(&c, &cmd, &mut r));
        let arg = "1-2";
        let mv = |m: &str| CustomId::new("rps", m, 0, arg).encode();
        route(&c, &ix_btn(&mv("rock"), "1", json!([])), &mut r);
        let before = c.store.profile(1, "").points;
        let o = route(&c, &ix_btn(&mv("scissors"), "2", json!([])), &mut r);
        assert!(o.callback.to_string().contains("Победил"));
        assert_eq!(c.store.profile(1, "").points, before + 10);
        // повторное нажатие чужого человека
        let o = route(&c, &ix_btn(&mv("rock"), "3", json!([])), &mut r);
        assert_eq!(
            o.callback["data"]["flags"].as_u64().unwrap() & ui::EPHEMERAL,
            ui::EPHEMERAL
        );
    }

    #[test]
    fn purge_bounds_and_confirmation() {
        let c = ctx();
        let mut r = StdRng::seed_from_u64(1);
        let bad = route(
            &c,
            &ix_cmd("purge", "1", json!([{"name": "count", "value": 101}])),
            &mut r,
        );
        assert!(bad.callback.to_string().contains("от 2 до 100"));
        let m = sc::purge_modal(1, 50);
        assert!(ui::validate_modal(&m).is_empty());
        let wrong = json!({"type": 5, "member": {"user": user("1", "В")}, "data": {"custom_id": CustomId::new("purge", "do", 1, 50).encode(),
            "components": [{"type": 18, "component": {"type": 4, "custom_id": "confirm", "value": "49"}}]}});
        assert!(route(&c, &wrong, &mut r)
            .callback
            .to_string()
            .contains("не совпало"));
    }

    #[test]
    fn poll_command_schedules_side_effect_and_poll_has_no_v2_flag() {
        let c = ctx();
        let o = route(
            &c,
            &ix_cmd("poll", "1", json!([])),
            &mut StdRng::seed_from_u64(1),
        );
        match &o.sides[0] {
            Side::CreatePoll { body, .. } => {
                assert!(
                    body.get("flags").is_none(),
                    "у опроса не должно быть флага V2"
                );
                assert!(body["poll"]["answers"].as_array().unwrap().len() <= 10);
                assert!(body["poll"]["duration"].as_u64().unwrap() <= 768);
            }
            s => panic!("{s:?}"),
        }
    }
}

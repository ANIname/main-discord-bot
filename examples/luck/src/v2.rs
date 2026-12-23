//! Components V2 (флаг `1 << 15`): карточки результата и профиля без embed.
//! В V2-сообщении нельзя слать `content` и `embeds`, весь текст идёт в text display.
//! Типы компонентов: 1 action row, 2 button, 9 section, 10 text display, 11 thumbnail, 14 separator, 17 container.

use serde_json::{Value, json};

use crate::game::PlayResult;
use crate::outcome::Tier;
use crate::profile::{Profile, level_for};
use crate::render::bar;
use crate::story::PLAYER;

pub const FLAG_IS_COMPONENTS_V2: u64 = 1 << 15;
pub const FLAG_EPHEMERAL: u64 = 1 << 6;

pub const ID_AGAIN: &str = "luck:again";
pub const ID_PROFILE: &str = "luck:profile";
pub const ID_TOP: &str = "luck:top";

fn text(content: String) -> Value { json!({ "type": 10, "content": content }) }
fn sep() -> Value { json!({ "type": 14, "divider": true, "spacing": 1 }) }
fn button(style: u8, label: &str, emoji: &str, id: &str, disabled: bool) -> Value {
    json!({ "type": 2, "style": style, "label": label, "emoji": { "name": emoji }, "custom_id": id, "disabled": disabled })
}
fn sign(n: i64) -> String { if n >= 0 { format!("+{n}") } else { format!("−{}", -n) } }

fn accent(r: &PlayResult) -> u32 {
    if r.outcome.tier == Tier::Jackpot { 0xFEE75C } else if r.outcome.win { 0x57F287 } else { 0xED4245 }
}

/// Результат партии. `cooldown_left` > 0 блокирует «Ещё раз». Упоминание не пингует:
/// отправлять вместе с `allowed_mentions: { parse: [] }`.
pub fn result_message(r: &PlayResult, mention: &str, avatar_url: &str, cooldown_left: u64) -> Value {
    let a = &r.applied;
    let o = &r.outcome;
    let icon = if o.tier == Tier::Jackpot { "👑" } else if o.win { "🍀" } else { "💥" };
    let head = if o.tier == Tier::Jackpot { format!("{icon} ДЖЕКПОТ · {}", sign(a.tx.delta_applied)) } else { format!("{icon} {} очков", sign(a.tx.delta_applied)) };
    let story = r.story.replace(PLAYER, mention);
    let (done, need) = a.after.level_progress();
    let streak = if a.after.win_streak > 0 { format!("🔥 {}", a.after.win_streak) } else { format!("💧 {}", a.after.loss_streak) };

    let mut parts = vec![
        json!({ "type": 9, "components": [text(format!("## {head}\n{story}"))], "accessory": { "type": 11, "media": { "url": avatar_url }, "description": "аватар игрока" } }),
        sep(),
        text(format!("**Баланс** {}  ·  **Серия** {}  ·  **Партия** №{}", a.after.points, streak, a.after.plays)),
        sep(),
        text(format!("**Уровень {} · {}**\n{} {done}/{need}", a.after.level(), a.after.title(), bar(done, need, 12))),
    ];
    if level_for(a.after.xp) > level_for(a.before.xp) {
        let what = if a.before.title() == a.after.title() {
            format!("Уровень {} → {}", a.before.level(), a.after.level())
        } else {
            format!("Уровень {} → {}, титул «{}»", a.before.level(), a.after.level(), a.after.title())
        };
        parts.push(text(format!("🆙 **Новый уровень!** {what}")));
    }
    let mut foot = format!("-# Масштаб: {}", o.tier.label());
    if a.tx.delta_applied != a.tx.delta_requested {
        foot.push_str(&format!(" · кошелёк не уходит ниже нуля, списано {} из {}", -a.tx.delta_applied, -a.tx.delta_requested));
    }
    if !r.from_model { foot.push_str(" · история из запасных"); }
    parts.push(sep());
    parts.push(text(foot));
    let again = if cooldown_left > 0 { button(2, &format!("Ещё раз ({cooldown_left} с)"), "🎲", ID_AGAIN, true) } else { button(3, "Ещё раз", "🎲", ID_AGAIN, false) };
    parts.push(json!({ "type": 1, "components": [again, button(1, "Профиль", "🎴", ID_PROFILE, false), button(2, "Рейтинг", "🏆", ID_TOP, false)] }));

    json!({
        "flags": FLAG_IS_COMPONENTS_V2,
        "allowed_mentions": { "parse": [] },
        "components": [{ "type": 17, "accent_color": accent(r), "components": parts }]
    })
}

/// Профиль по кнопке: видно только нажавшему (ephemeral). Картинка-карточка приходит вложением `card.png`.
pub fn profile_message(p: &Profile, mention: &str, with_card: bool, ephemeral: bool) -> Value {
    let mut parts = vec![
        text(format!("## 🎴 Профиль · {mention}\n**{}**, уровень {}", p.title(), p.level())),
    ];
    if with_card {
        parts.push(json!({ "type": 12, "items": [{ "media": { "url": "attachment://card.png" }, "description": "карточка игрока" }] }));
    }
    parts.push(sep());
    parts.push(text(format!(
        "**Баланс** {}  ·  **Партий** {} ({}%)  ·  **Серия** 🔥 {}\nЛучший выигрыш **+{}**  ·  худший проигрыш **−{}**",
        p.points, p.plays, p.win_rate_percent(), p.win_streak, p.best_win, p.worst_loss
    )));
    parts.push(json!({ "type": 1, "components": [button(3, "Сыграть", "🎲", ID_AGAIN, false), button(2, "Рейтинг", "🏆", ID_TOP, false)] }));
    json!({
        "flags": if ephemeral { FLAG_IS_COMPONENTS_V2 | FLAG_EPHEMERAL } else { FLAG_IS_COMPONENTS_V2 },
        "allowed_mentions": { "parse": [] },
        "components": [{ "type": 17, "accent_color": 0x5865F2, "components": parts }]
    })
}

/// Допустимое ли сообщение по правилам Discord (грубая проверка для тестов): ≤ 40 компонентов, нет embeds/content.
pub fn count_components(v: &Value) -> usize {
    match v {
        Value::Object(m) => usize::from(m.contains_key("type")) + m.values().map(count_components).sum::<usize>(),
        Value::Array(a) => a.iter().map(count_components).sum(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Game, PlayInput};
    use crate::ledger::MemoryLedger;
    use crate::prompt::Lang;
    use crate::story::HaikuTeller;
    use rand::{SeedableRng, rngs::StdRng};

    async fn play_once(seed: u64) -> PlayResult {
        let g: Game<MemoryLedger, HaikuTeller> = Game::new(MemoryLedger::default(), None);
        g.play(PlayInput { user_id: 1, interaction_id: "i".into(), lang: Lang::Ru, language: "русский", now: 1000 }, &mut StdRng::seed_from_u64(seed)).await.unwrap()
    }

    #[tokio::test]
    async fn result_message_obeys_v2_rules() {
        let r = play_once(5).await;
        let m = result_message(&r, "<@1>", "https://cdn.example/a.png", 12);
        assert_eq!(m["flags"], FLAG_IS_COMPONENTS_V2);
        assert!(m.get("content").is_none() && m.get("embeds").is_none());
        assert!(count_components(&m) <= 40);
        assert_eq!(m["allowed_mentions"]["parse"], json!([]));
        let row = m["components"][0]["components"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(row["components"][0]["disabled"], true, "кулдаун блокирует «Ещё раз»");
        assert!(m.to_string().contains("<@1>") && !m.to_string().contains("{player}"));
        let m0 = result_message(&r, "<@1>", "x", 0);
        let row0 = m0["components"][0]["components"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(row0["components"][0]["disabled"], false);
    }

    #[tokio::test]
    async fn profile_is_ephemeral() {
        let r = play_once(6).await;
        let m = profile_message(&r.applied.after, "<@1>", true, true);
        assert_eq!(profile_message(&r.applied.after, "<@1>", false, false)["flags"], FLAG_IS_COMPONENTS_V2);
        assert_eq!(m["flags"].as_u64().unwrap() & FLAG_EPHEMERAL, FLAG_EPHEMERAL);
    }
}

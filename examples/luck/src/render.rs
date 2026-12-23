//! Карточки Discord (embed) как данные + HTML-превью для проверки глазами без Discord.

use serde_json::{Value, json};

use crate::game::PlayResult;
use crate::profile::{Profile, level_for};
use crate::story::PLAYER;

pub struct Field { pub name: String, pub value: String, pub inline: bool }
pub struct Embed {
    pub title: String,
    pub description: String,
    pub color: u32,
    pub fields: Vec<Field>,
    pub footer: String,
}

const GREEN: u32 = 0x57F287;
const RED: u32 = 0xED4245;
const GOLD: u32 = 0xFEE75C;
const BLURPLE: u32 = 0x5865F2;

pub fn bar(done: u64, total: u64, cells: usize) -> String {
    let filled = if total == 0 { 0 } else { ((done * cells as u64) / total) as usize }.min(cells);
    format!("{}{}", "▰".repeat(filled), "▱".repeat(cells - filled))
}

fn sign(n: i64) -> String { if n >= 0 { format!("+{n}") } else { format!("−{}", -n) } }

pub fn result_embed(r: &PlayResult, mention: &str) -> Embed {
    let a = &r.applied;
    let o = &r.outcome;
    let jackpot = o.tier == crate::outcome::Tier::Jackpot;
    let (icon, color) = if jackpot { ("👑", GOLD) } else if o.win { ("🍀", GREEN) } else { ("💥", RED) };
    let mut fields = vec![
        Field { name: "Баланс".into(), value: format!("**{}** очков", a.after.points), inline: true },
        Field { name: "Серия".into(), value: if a.after.win_streak > 0 { format!("🔥 {} побед подряд", a.after.win_streak) } else { format!("{} поражений подряд", a.after.loss_streak) }, inline: true },
    ];
    let (done, need) = a.after.level_progress();
    fields.push(Field {
        name: format!("Уровень {} · {}", a.after.level(), a.after.title()),
        value: format!("{} {done}/{need} опыта", bar(done, need, 10)),
        inline: false,
    });
    if level_for(a.after.xp) > level_for(a.before.xp) {
        fields.push(Field { name: "🆙 Новый уровень!".into(), value: format!("Теперь ты «{}»", a.after.title()), inline: false });
    }
    let mut footer = format!("Масштаб: {} · партия №{}", o.tier.label(), a.after.plays);
    if a.tx.delta_applied != a.tx.delta_requested {
        footer.push_str(&format!(" · кошелёк не уходит ниже нуля, списано {} из {}", -a.tx.delta_applied, -a.tx.delta_requested));
    }
    Embed {
        title: format!("{icon} {} очков", sign(a.tx.delta_applied)),
        description: r.story.replace(PLAYER, mention),
        color,
        fields,
        footer,
    }
}

/// Минималистичный режим: одна строка на партию (для шумных каналов).
pub fn minimal_line(r: &PlayResult, mention: &str) -> String {
    let icon = if r.outcome.tier == crate::outcome::Tier::Jackpot { "👑" } else if r.outcome.win { "🍀" } else { "💥" };
    let a = &r.applied;
    let up = if level_for(a.after.xp) > level_for(a.before.xp) { " · 🆙" } else { "" };
    format!("{icon} **{}** · {} · {} · ур. {}{up}", sign(a.tx.delta_applied), r.story.replace(PLAYER, mention), a.after.points, a.after.level())
}

pub fn profile_embed(p: &Profile, mention: &str) -> Embed {
    let (done, need) = p.level_progress();
    Embed {
        title: format!("🎴 Профиль игрока"),
        description: format!("{mention} · **{}** · уровень {}", p.title(), p.level()),
        color: BLURPLE,
        fields: vec![
            Field { name: "Баланс".into(), value: format!("{} очков", p.points), inline: true },
            Field { name: "Партий".into(), value: format!("{} (побед {}%)", p.plays, p.win_rate_percent()), inline: true },
            Field { name: "Серия побед".into(), value: p.win_streak.to_string(), inline: true },
            Field { name: "Лучший выигрыш".into(), value: format!("+{}", p.best_win), inline: true },
            Field { name: "Худший проигрыш".into(), value: format!("−{}", p.worst_loss), inline: true },
            Field { name: "Опыт".into(), value: format!("{} {done}/{need}", bar(done, need, 10)), inline: false },
        ],
        footer: "Очки можно потерять, опыт и уровень — нет".into(),
    }
}

pub fn leaderboard_embed(top: &[(Profile, String)]) -> Embed {
    let medals = ["🥇", "🥈", "🥉"];
    let lines: Vec<String> = top.iter().enumerate().map(|(i, (p, who))| {
        let m = medals.get(i).copied().map(str::to_owned).unwrap_or_else(|| format!("`{:>2}.`", i + 1));
        format!("{m} {who} — **{}** (ур. {})", p.points, p.level())
    }).collect();
    Embed { title: "🏆 Рейтинг удачи".into(), description: lines.join("\n"), color: GOLD, fields: vec![], footer: format!("Показано: {}", top.len()) }
}

impl Embed {
    /// Тело для REST: упоминания внутри embed не пингуют никого (`allowed_mentions.parse = []`).
    pub fn to_message_json(&self) -> Value {
        json!({
            "embeds": [{
                "title": self.title, "description": self.description, "color": self.color,
                "fields": self.fields.iter().map(|f| json!({"name": f.name, "value": f.value, "inline": f.inline})).collect::<Vec<_>>(),
                "footer": { "text": self.footer }
            }],
            "allowed_mentions": { "parse": [] }
        })
    }

    pub fn to_html(&self) -> String {
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let md = |s: &str| {
            let mut out = String::new();
            let mut bold = false;
            for part in esc(s).split("**") {
                if bold { out.push_str(&format!("<b>{part}</b>")); } else { out.push_str(part); }
                bold = !bold;
            }
            out.replace('\n', "<br>")
        };
        let fields: String = self.fields.iter().map(|f| format!(
            "<div class=\"f{}\"><div class=\"fn\">{}</div><div>{}</div></div>", if f.inline { " i" } else { "" }, md(&f.name), md(&f.value))).collect();
        format!(
            "<div class=\"embed\" style=\"border-left-color:#{:06x}\"><div class=\"t\">{}</div><div class=\"d\">{}</div><div class=\"fields\">{}</div><div class=\"ft\">{}</div></div>",
            self.color, md(&self.title), md(&self.description), fields, md(&self.footer))
    }
}

pub fn html_page(cards: &[(&str, String)]) -> String {
    let body: String = cards.iter().map(|(who, card)| format!(
        "<div class=\"msg\"><div class=\"av\"></div><div class=\"mc\"><div class=\"name\">Удача <span class=\"bot\">БОТ</span> <span class=\"ts\">сегодня</span></div><div class=\"cmd\">{who}</div>{card}</div></div>")).collect();
    format!("<!doctype html><meta charset=utf-8><style>{CSS}</style><body>{body}</body>")
}

const CSS: &str = "body{background:#313338;color:#dbdee1;font:15px/1.4 'Segoe UI',Helvetica,Arial,sans-serif;margin:0;padding:24px;width:620px}
.msg{display:flex;gap:14px;margin-bottom:22px}.av{width:40px;height:40px;border-radius:50%;background:#5865f2;flex:none}
.mc{flex:1}.name{font-weight:600;color:#fff}.bot{background:#5865f2;color:#fff;font-size:10px;padding:1px 5px;border-radius:3px;vertical-align:middle}
.ts{color:#949ba4;font-weight:400;font-size:12px}.cmd{color:#949ba4;font-size:13px;margin:2px 0 6px}
.embed{background:#2b2d31;border-left:4px solid #5865f2;border-radius:4px;padding:10px 14px 10px 12px;max-width:480px}
.t{font-weight:700;color:#fff;font-size:16px;margin-bottom:6px}.d{margin-bottom:8px}
.fields{display:flex;flex-wrap:wrap;gap:8px 12px}.f{flex:1 1 100%}.f.i{flex:1 1 30%}.fn{font-weight:700;color:#fff;font-size:13px;margin-bottom:2px}
.ft{color:#949ba4;font-size:12px;margin-top:8px}";

//! Экраны: чистые функции «данные → JSON». Ни сети, ни Discord, поэтому всё тестируется
//! и печатается командой `preview` без токена.

use crate::luck::{self, Outcome, Profile, Rarity, BETS};
use crate::ui::*;
use serde_json::{json, Value};

pub fn avatar(user_id: u64) -> String {
    // Аватар по умолчанию считается из id; у реального пользователя берите хеш из interaction.
    format!(
        "https://cdn.discordapp.com/embed/avatars/{}.png",
        (user_id >> 22) % 6
    )
}

fn id(action: &str, owner: u64, arg: impl ToString) -> CustomId {
    CustomId::new("luck", action, owner, arg)
}

// ---------- Удача ----------

/// Главная карточка игрока: профиль слева, аватар справа, под ним ставка и кнопки.
pub fn luck_home(p: &Profile, rank: Option<usize>, bet: i64) -> Vec<Value> {
    let (lvl, into, need) = luck::level(p.total_earned);
    let best = p
        .best
        .map(luck::rarity_from_rank)
        .map(|r| format!("{} {}", r.emoji(), r.name()))
        .unwrap_or("—".into());
    let winrate = if p.spins == 0 {
        0
    } else {
        p.wins * 100 / p.spins
    };
    let head = section(
        vec![
            text(format!("## 🍀 {}", p.name)),
            text(format!(
                "**{}** · уровень **{lvl}**\n{} `{into}/{need}`",
                luck::title(lvl),
                luck::bar(into, need, 10)
            )),
        ],
        thumbnail(&avatar(p.user_id), &format!("Аватар {}", p.name)),
    );
    let stats = text(format!(
        "**Очки:** {} 🪙\n**Место в рейтинге:** {}\n**Спинов:** {} · **побед:** {winrate}%\n**Серия:** {} (рекорд {})\n**Лучшая находка:** {best}",
        p.points,
        rank.map_or("—".into(), |r| format!("#{r}")),
        p.spins, p.streak, p.best_streak,
    ));
    let labels: Vec<(String, String)> = BETS
        .iter()
        .map(|b| (format!("Ставка {b}"), b.to_string()))
        .collect();
    let bets: Vec<Opt> = labels
        .iter()
        .zip(BETS)
        .map(|((l, v), b)| opt(l, v).emoji("🪙").selected(b == bet))
        .collect();
    let owner = p.user_id;
    vec![container(
        Some(0x22C55E),
        vec![
            head,
            separator(true, 1),
            stats,
            separator(false, 1),
            action_row(vec![string_select(
                &id("bet", owner, ""),
                "Размер ставки",
                bets,
            )]),
            action_row(vec![
                button_emoji(
                    Style::Success,
                    &format!("Крутить за {bet}"),
                    "🎰",
                    &id("spin", owner, bet),
                ),
                button_emoji(
                    Style::Secondary,
                    "Рейтинг",
                    "🏆",
                    &CustomId::new("top", "open", owner, "all:0"),
                ),
                button_emoji(
                    Style::Secondary,
                    "Настройки",
                    "⚙️",
                    &id("settings", owner, ""),
                ),
            ]),
        ],
    )]
}

pub fn luck_result(o: &Outcome, p: &Profile, poem: &str, level_up: Option<u32>) -> Vec<Value> {
    let sign = if o.delta >= 0 { "+" } else { "" };
    let mut body = vec![
        text(format!("## {} {}", o.rarity.emoji(), o.rarity.name())),
        text(format!(
            "**{sign}{}** 🪙 (ставка {}) · на счету **{}**",
            o.delta, o.bet, p.points
        )),
        separator(true, 1),
        text(
            poem.lines()
                .map(|l| format!("> *{l}*"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    ];
    if let Some(l) = level_up {
        body.push(text(format!(
            "-# 🎉 Новый уровень: **{l}** — {}",
            luck::title(l)
        )));
    }
    body.push(separator(false, 1));
    let owner = p.user_id;
    let again = if p.points >= o.bet {
        button_emoji(
            Style::Success,
            &format!("Ещё раз за {}", o.bet),
            "🎰",
            &id("spin", owner, o.bet),
        )
    } else {
        button_disabled(
            Style::Secondary,
            "Не хватает очков",
            &id("spin", owner, o.bet),
        )
    };
    body.push(action_row(vec![
        again,
        button_emoji(Style::Secondary, "Профиль", "👤", &id("home", owner, "")),
    ]));
    vec![container(Some(o.rarity.color()), body)]
}

pub fn notice(msg: &str) -> Vec<Value> {
    vec![container(Some(0xEF4444), vec![text(msg)])]
}

// ---------- Рейтинг ----------

pub const PAGE: usize = 5;

pub fn top_board(all: &[Profile], viewer: u64, period: &str, page: usize) -> Vec<Value> {
    let pages = all.len().div_ceil(PAGE).max(1);
    let page = page.min(pages - 1);
    let slice = &all[(page * PAGE).min(all.len())..((page + 1) * PAGE).min(all.len())];
    let medals = ["🥇", "🥈", "🥉"];
    let mut body = vec![
        text(format!("## 🏆 Рейтинг · {}", period_name(period))),
        separator(true, 1),
    ];
    for (i, p) in slice.iter().enumerate() {
        let n = page * PAGE + i;
        let place = medals
            .get(n)
            .map_or(format!("`#{}`", n + 1), |m| m.to_string());
        let t = text(format!(
            "{place} **{}**\n{} очков · ур. {}",
            p.name,
            p.total_earned,
            luck::level(p.total_earned).0
        ));
        // Первая тройка: с аватаром; остальные — просто текст (дешевле по лимиту в 40 компонентов).
        body.push(if n < 3 {
            section(vec![t], thumbnail(&avatar(p.user_id), &p.name))
        } else {
            t
        });
    }
    if let Some(pos) = all.iter().position(|p| p.user_id == viewer) {
        body.push(separator(false, 1));
        body.push(text(format!(
            "-# Ваше место: **#{}** из {}",
            pos + 1,
            all.len()
        )));
    }
    let nid = |a: &str, arg: String| CustomId::new("top", a, viewer, arg);
    body.push(action_row(vec![string_select(
        &nid("period", String::new()),
        "Период",
        vec![
            opt("За всё время", "all")
                .emoji("🏆")
                .selected(period == "all"),
            opt("За неделю", "week")
                .emoji("📅")
                .selected(period == "week"),
            opt("За день", "day").emoji("☀️").selected(period == "day"),
        ],
    )]));
    let prev = if page == 0 {
        button_disabled(Style::Secondary, "◀", &nid("page", "x:prev".into()))
    } else {
        button(
            Style::Secondary,
            "◀",
            &nid("page", format!("{period}:{}", page - 1)),
        )
    };
    let next = if page + 1 >= pages {
        button_disabled(Style::Secondary, "▶", &nid("page", "x:next".into()))
    } else {
        button(
            Style::Secondary,
            "▶",
            &nid("page", format!("{period}:{}", page + 1)),
        )
    };
    body.push(action_row(vec![
        prev,
        button_disabled(
            Style::Secondary,
            &format!("{}/{pages}", page + 1),
            &nid("page", "x:label".into()),
        ),
        next,
        button_emoji(Style::Primary, "К профилю", "👤", &id("home", viewer, "")),
    ]));
    vec![container(Some(0xF59E0B), body)]
}

fn period_name(p: &str) -> &'static str {
    match p {
        "week" => "неделя",
        "day" => "день",
        _ => "всё время",
    }
}

// ---------- Правила на трёх языках ----------

pub fn rules(lang: &str, viewer: u64) -> Vec<Value> {
    let (title, lines): (&str, [&str; 3]) = match lang {
        "en" => (
            "Server rules",
            [
                "**1.** Be kind. No hate, no harassment.",
                "**2.** No spam and no ads.",
                "**3.** Staff decisions are final; appeal in DMs.",
            ],
        ),
        "uk" => (
            "Правила сервера",
            [
                "**1.** Будьте ввічливі. Жодної ненависті.",
                "**2.** Без спаму та реклами.",
                "**3.** Рішення модераторів остаточні; оскарження в ЛС.",
            ],
        ),
        _ => (
            "Правила сервера",
            [
                "**1.** Будьте вежливы. Без травли и ненависти.",
                "**2.** Без спама и рекламы.",
                "**3.** Решения модераторов окончательны; обжалование в ЛС.",
            ],
        ),
    };
    let flag = match lang {
        "en" => "🇬🇧",
        "uk" => "🇺🇦",
        _ => "🇷🇺",
    };
    let langs = |l: &str| l == lang;
    vec![container(
        Some(0x3B82F6),
        vec![
            text(format!("## {flag} {title}")),
            separator(true, 1),
            text(lines.join("\n")),
            separator(false, 1),
            action_row(vec![string_select(
                &CustomId::new("rules", "lang", viewer, ""),
                "Language / Язык / Мова",
                vec![
                    opt("Русский", "ru").emoji("🇷🇺").selected(langs("ru")),
                    opt("English", "en").emoji("🇬🇧").selected(langs("en")),
                    opt("Українська", "uk").emoji("🇺🇦").selected(langs("uk")),
                ],
            )]),
        ],
    )]
}

// ---------- Модалка настроек профиля ----------

pub fn settings_modal(owner: u64) -> Value {
    modal(
        &id("settings_submit", owner, ""),
        "Настройки профиля",
        vec![
            label(
                "Подпись под ником",
                Some("До 60 символов, видна в рейтинге"),
                text_input("bio", 1, 0, 60, "Например: ловлю удачу за хвост", false),
            ),
            label(
                "Любимая редкость",
                None,
                string_select(
                    &id("fav", owner, ""),
                    "Выберите…",
                    Rarity::TABLE
                        .iter()
                        .skip(1)
                        .map(|t| Opt {
                            label: t.0.name(),
                            value: t.0.name(),
                            description: None,
                            emoji: Some(t.0.emoji()),
                            default: false,
                        })
                        .collect(),
                ),
            ),
            label(
                "Куда слать уведомления об уровне",
                Some("Радиокнопки: ровно один вариант"),
                radio_group(
                    "notify",
                    &[
                        ("dm", "В личку", "Тихо"),
                        ("channel", "В канал", "Видно всем"),
                        ("off", "Не слать", "Совсем"),
                    ],
                ),
            ),
            label(
                "Показывать меня в публичном рейтинге",
                None,
                checkbox("public"),
            ),
        ],
    )
}

pub fn settings_saved(bio: &str, fav: &str, notify: &str, public: bool) -> Vec<Value> {
    vec![container(
        Some(0x22C55E),
        vec![
            text("## ✅ Настройки сохранены"),
            text(format!("**Подпись:** {}\n**Любимая редкость:** {fav}\n**Уведомления:** {notify}\n**В рейтинге:** {}", if bio.is_empty() { "—" } else { bio }, if public { "да" } else { "нет" })),
        ],
    )]
}

// ---------- Опрос ----------

/// Опрос — отдельный тип сообщения: с флагом V2 поле `poll` запрещено. Поэтому опрос идёт
/// обычным create message (`content` допустим), а V2-карточки вокруг него — отдельными сообщениями.
pub fn poll_body(question: &str, answers: &[(&str, &str)], hours: u32, multiselect: bool) -> Value {
    let answers: Vec<Value> = answers
        .iter()
        .map(|(t, e)| json!({"poll_media": {"text": t, "emoji": {"name": e}}}))
        .collect();
    json!({"poll": {"question": {"text": question}, "answers": answers, "duration": hours, "allow_multiselect": multiselect, "layout_type": 1}})
}

pub fn poll_followup(owner: u64, poll_message_id: &str) -> Vec<Value> {
    vec![container(Some(0xA855F7), vec![
        text("### 🗳 Опрос создан\nИтог можно закрыть досрочно; победитель получит бонусные очки."),
        action_row(vec![button_emoji(Style::Danger, "Закрыть опрос сейчас", "⏹️", &CustomId::new("poll", "end", owner, poll_message_id))]),
    ])]
}

// ---------- Камень-ножницы-бумага ----------

pub fn rps_card(a: &str, b: &str, a_id: u64, b_id: u64, a_done: bool, b_done: bool) -> Vec<Value> {
    let mark = |d: bool| {
        if d {
            "✅ выбрал"
        } else {
            "⏳ думает"
        }
    };
    let arg = format!("{a_id}-{b_id}");
    let pick = |m: &str, e: &str, label: &str| {
        button_emoji(Style::Primary, label, e, &CustomId::new("rps", m, 0, &arg))
    };
    vec![container(
        Some(0x3B82F6),
        vec![
            text(format!("## ✊✋✌️ {a} против {b}")),
            text(format!(
                "**{a}:** {}\n**{b}:** {}",
                mark(a_done),
                mark(b_done)
            )),
            separator(true, 1),
            action_row(vec![
                pick("rock", "✊", "Камень"),
                pick("paper", "✋", "Бумага"),
                pick("scissors", "✌️", "Ножницы"),
            ]),
            text("-# Выбор приходит скрытым (ephemeral). Победитель получает +10 очков."),
        ],
    )]
}

pub fn rps_result(a: &str, b: &str, ma: &str, mb: &str, winner: Option<&str>) -> Vec<Value> {
    let e = |m: &str| match m {
        "rock" => "✊",
        "paper" => "✋",
        _ => "✌️",
    };
    let verdict = winner.map_or("**Ничья!**".to_string(), |w| {
        format!("Победил **{w}** (+10 🪙)")
    });
    vec![container(
        Some(0x22C55E),
        vec![
            text(format!("## {} {a}  vs  {} {b}", e(ma), e(mb))),
            text(verdict),
        ],
    )]
}

/// 0 — ничья, 1 — выиграл первый, 2 — второй.
pub fn rps_winner(a: &str, b: &str) -> u8 {
    match (a, b) {
        _ if a == b => 0,
        ("rock", "scissors") | ("paper", "rock") | ("scissors", "paper") => 1,
        _ => 2,
    }
}

// ---------- Массовое удаление (с подтверждением) ----------

pub fn purge_confirm(owner: u64, count: u32) -> Vec<Value> {
    vec![container(Some(0xEF4444), vec![
        text(format!("## ⚠️ Удалить {count} сообщений?\nДействие необратимо. Сообщения старше 14 дней Discord массово не удаляет.")),
        action_row(vec![
            button_emoji(Style::Danger, "Подтвердить…", "🗑️", &CustomId::new("purge", "ask", owner, count)),
            button(Style::Secondary, "Отмена", &CustomId::new("purge", "cancel", owner, "")),
        ]),
    ])]
}

pub fn purge_modal(owner: u64, count: u32) -> Value {
    modal(
        &CustomId::new("purge", "do", owner, count),
        "Подтверждение",
        vec![label(
            &format!("Введите {count} для подтверждения"),
            Some("Защита от случайного нажатия"),
            text_input("confirm", 1, 1, 6, &count.to_string(), true),
        )],
    )
}

// ---------- Витрина всех компонентов ----------

pub fn showcase(owner: u64) -> Vec<Value> {
    vec![
        container(
            Some(0x6366F1),
            vec![
                text("# Витрина Components V2\nКаждый блок ниже — отдельный тип компонента."),
                separator(true, 2),
                section(
                    vec![text("**Section + кнопка**\nКнопка справа от текста")],
                    button(
                        Style::Primary,
                        "Жми",
                        &CustomId::new("show", "btn", owner, ""),
                    ),
                ),
                section(
                    vec![text("**Section + Thumbnail**\nКартинка справа")],
                    thumbnail(&avatar(owner), "демо"),
                ),
                separator(false, 1),
                media_gallery(&[
                    (&avatar(1 << 22), "один"),
                    (&avatar(2 << 22), "два"),
                    (&avatar(3 << 22), "три"),
                ]),
                separator(true, 1),
                action_row(vec![user_select(
                    &CustomId::new("show", "user", owner, ""),
                    "Выберите пользователя",
                )]),
                action_row(vec![
                    button(
                        Style::Secondary,
                        "Серая",
                        &CustomId::new("show", "g", owner, ""),
                    ),
                    button(
                        Style::Success,
                        "Зелёная",
                        &CustomId::new("show", "s", owner, ""),
                    ),
                    button(
                        Style::Danger,
                        "Красная",
                        &CustomId::new("show", "d", owner, ""),
                    ),
                    link_button(
                        "Документация",
                        "https://docs.discord.com/developers/components/reference",
                    ),
                ]),
                text("-# Малый текст: `-#` в начале строки"),
            ],
        ),
        text("Текст вне контейнера тоже работает: верхний уровень V2 свободный."),
    ]
}

//! Демо-экраны Components V2, модалок и опросов на ДАННЫХ основного бота (/demo ...).
//! Работают только в тестовой комнате (имя канала содержит «тест-о»), в других каналах отвечают отказом.
//! Serenity 0.12 не умеет собирать V2-сообщения, поэтому тела ответов собираются как JSON (модуль `ui`),
//! а отправляются через низкоуровневые методы `Http`. Разбор входящих V2-сообщений serenity переживает
//! (проверено тестами в main.rs).

use anyhow::Result;
use luck::ledger::{Ledger, LedgerError};
use luck::profile::Profile;
use luck::render::{Embed, result_embed};
use luck::story::PLAYER;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::{Value, json};
use serenity::all::*;

use crate::ui::{self, CustomId, Opt, Style};
use crate::{Handler, lang_of, now, rest};

const ROOM: &str = "тест-о";
const NS: &str = "demo";

fn id(action: &str, owner: u64, arg: impl ToString) -> CustomId {
    CustomId::new(NS, action, owner, arg)
}

pub fn command() -> CreateCommand {
    let sub = |n: &str, d: &str| CreateCommandOption::new(CommandOptionType::SubCommand, n, d);
    CreateCommand::new("demo")
        .description("Демо новых экранов Discord (только тестовая комната)")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .dm_permission(false)
        .add_option(sub("profile", "Профиль игрока карточкой V2"))
        .add_option(sub("top", "Рейтинг карточкой V2"))
        .add_option(sub("rules", "Правила на трёх языках с переключателем"))
        .add_option(sub("showcase", "Витрина всех компонентов V2"))
        .add_option(sub("poll", "Опрос с кнопкой «закрыть»"))
}

// ---------- экраны ----------

fn embed_card(e: &Embed, accent: u32, extra: Vec<Value>) -> Value {
    let mut body = vec![ui::text(format!("## {}", e.title)), ui::text(e.description.clone())];
    if !e.fields.is_empty() {
        body.push(ui::separator(true, 1));
        body.push(ui::text(e.fields.iter().map(|f| format!("**{}**\n{}", f.name, f.value)).collect::<Vec<_>>().join("\n\n")));
    }
    body.push(ui::text(format!("-# {}", e.footer)));
    body.extend(extra);
    ui::container(Some(accent), body)
}

fn profile_card(p: &Profile, name: &str, avatar: &str, rank: Option<usize>) -> Vec<Value> {
    let (done, need) = p.level_progress();
    let head = ui::section(
        vec![
            ui::text(format!("## 🎴 {name}")),
            ui::text(format!("**{}** · уровень **{}**\n{} `{done}/{need}`", p.title(), p.level(), luck::render::bar(done, need, 10))),
        ],
        ui::thumbnail(avatar, name),
    );
    let stats = ui::text(format!(
        "**Баланс:** {} 🪙\n**Место:** {}\n**Партий:** {} · **побед:** {}%\n**Серия побед:** {}\n**Лучший выигрыш:** +{} · **худший проигрыш:** −{}",
        p.points,
        rank.map_or("—".into(), |r| format!("#{r}")),
        p.plays,
        p.win_rate_percent(),
        p.win_streak,
        p.best_win,
        p.worst_loss,
    ));
    vec![ui::container(
        Some(0x5865F2),
        vec![
            head,
            ui::separator(true, 1),
            stats,
            ui::separator(false, 1),
            ui::action_row(vec![
                ui::button(Style::Success, "🍀 Испытать удачу", &id("spin", p.user_id, "")),
                ui::button(Style::Secondary, "🏆 Рейтинг", &id("top", p.user_id, "")),
                ui::button(Style::Secondary, "⚙️ Форма (новая)", &id("settings", p.user_id, "")),
                ui::button(Style::Secondary, "📝 Форма (классика)", &id("classic", p.user_id, "")),
            ]),
        ],
    )]
}

fn top_card(rows: &[(Profile, String, Option<String>)], viewer: u64) -> Vec<Value> {
    let medals = ["🥇", "🥈", "🥉"];
    let mut body = vec![ui::text("## 🏆 Рейтинг удачи"), ui::separator(true, 1)];
    if rows.is_empty() {
        body.push(ui::text("Пока никто не играл. Начни с `/luck`!"));
    }
    for (i, (p, who, avatar)) in rows.iter().enumerate() {
        let place = medals.get(i).map_or(format!("`{:>2}.`", i + 1), |m| (*m).to_string());
        let t = ui::text(format!("{place} **{who}**\n{} очков · ур. {}", p.points, p.level()));
        body.push(match avatar {
            Some(a) if i < 3 => ui::section(vec![t], ui::thumbnail(a, who)),
            _ => t,
        });
    }
    body.push(ui::separator(false, 1));
    body.push(ui::action_row(vec![
        ui::button(Style::Secondary, "🔄 Обновить", &id("top", viewer, "")),
        ui::button(Style::Primary, "👤 Мой профиль", &id("home", viewer, "")),
    ]));
    vec![ui::container(Some(0xFEE75C), body)]
}

fn rules_card(lang: &str, viewer: u64) -> Vec<Value> {
    let (flag, title, lines) = match lang {
        "en" => ("🇬🇧", "Server rules", "**1.** Be kind. No hate, no harassment.\n**2.** No spam and no ads.\n**3.** Staff decisions are final."),
        "uk" => ("🇺🇦", "Правила сервера", "**1.** Будьте ввічливі. Жодної ненависті.\n**2.** Без спаму та реклами.\n**3.** Рішення модераторів остаточні."),
        _ => ("🇷🇺", "Правила сервера", "**1.** Будьте вежливы. Без травли и ненависти.\n**2.** Без спама и рекламы.\n**3.** Решения модераторов окончательны."),
    };
    let sel = |l: &str| l == lang;
    vec![ui::container(
        Some(0x3B82F6),
        vec![
            ui::text(format!("## {flag} {title}")),
            ui::separator(true, 1),
            ui::text(lines),
            ui::separator(false, 1),
            ui::action_row(vec![ui::string_select(
                &id("lang", viewer, ""),
                "Language / Язык / Мова",
                vec![
                    ui::opt("Русский", "ru").emoji("🇷🇺").selected(sel("ru")),
                    ui::opt("English", "en").emoji("🇬🇧").selected(sel("en")),
                    ui::opt("Українська", "uk").emoji("🇺🇦").selected(sel("uk")),
                ],
            )]),
        ],
    )]
}

fn showcase_card(owner: u64, avatar: &str) -> Vec<Value> {
    vec![
        ui::container(
            Some(0x6366F1),
            vec![
                ui::text("# Витрина Components V2\nКаждый блок ниже — отдельный тип компонента."),
                ui::separator(true, 2),
                ui::section(vec![ui::text("**Section + кнопка**\nКнопка справа от текста")], ui::button(Style::Primary, "Жми", &id("show", owner, "button"))),
                ui::section(vec![ui::text("**Section + Thumbnail**\nКартинка справа")], ui::thumbnail(avatar, "аватар")),
                ui::separator(false, 1),
                ui::media_gallery(&[(avatar, "раз"), (avatar, "два"), (avatar, "три")]),
                ui::separator(true, 1),
                ui::action_row(vec![ui::user_select(&id("show", owner, "user"), "Выберите пользователя")]),
                ui::action_row(vec![
                    ui::button(Style::Secondary, "Серая", &id("show", owner, "grey")),
                    ui::button(Style::Success, "Зелёная", &id("show", owner, "green")),
                    ui::button(Style::Danger, "Красная", &id("show", owner, "red")),
                    ui::link_button("Документация", "https://docs.discord.com/developers/components/reference"),
                ]),
                ui::text("-# Малый текст: `-#` в начале строки"),
            ],
        ),
        ui::text("Текст вне контейнера тоже работает."),
    ]
}

fn settings_modal(owner: u64) -> Value {
    let fav: Vec<Opt> = vec![
        ui::opt("Мелочь", "tiny").emoji("🍃"),
        ui::opt("Крупное", "big").emoji("💥"),
        ui::opt("Джекпот", "jackpot").emoji("👑"),
    ];
    ui::modal(
        &id("settings_submit", owner, ""),
        "Настройки профиля",
        vec![
            ui::label("Подпись под ником", Some("До 60 символов"), ui::text_input("bio", 1, 0, 60, "Например: ловлю удачу за хвост", false)),
            ui::label("Любимый масштаб события", None, ui::string_select(&id("fav", owner, ""), "Выберите…", fav)),
            ui::label(
                "Куда слать уведомления об уровне",
                Some("Ровно один вариант"),
                ui::radio_group("notify", &[("dm", "В личку", "Тихо"), ("channel", "В канал", "Видно всем"), ("off", "Не слать", "Совсем")]),
            ),
            ui::label("Показывать меня в рейтинге", None, ui::checkbox("public")),
        ],
    )
}

fn notice(msg: &str) -> Vec<Value> {
    vec![ui::container(Some(0xED4245), vec![ui::text(msg)])]
}

/// Классическая модалка (ActionRow + TextInput): serenity 0.12 читает её значения.
fn classic_modal(owner: u64) -> Value {
    ui::modal_raw(
        &id("classic_submit", owner, ""),
        "Подпись (классическая форма)",
        vec![json!({"type": 1, "components": [{"type": 4, "custom_id": "bio", "label": "Подпись под ником", "style": 1,
            "min_length": 0, "max_length": 60, "placeholder": "Например: ловлю удачу за хвост", "required": false}]})],
    )
}

// ---------- обработка ----------

impl Handler {
    async fn in_test_room(&self, ctx: &Context, ch: ChannelId) -> bool {
        matches!(ch.to_channel(&ctx.http).await, Ok(Channel::Guild(g)) if g.name.contains(ROOM))
    }

    pub async fn demo_command(&self, ctx: &Context, cmd: &CommandInteraction) -> Result<()> {
        let send = |b: Value| async move { ctx.http.create_interaction_response(cmd.id, &cmd.token, &b, vec![]).await };
        if !self.in_test_room(ctx, cmd.channel_id).await {
            send(ui::reply(notice("Демо работает только в тестовой комнате."), true)).await?;
            return Ok(());
        }
        let me = cmd.user.id.get();
        let sub = cmd.data.options.first().map(|o| o.name.as_str()).unwrap_or("");
        let avatar = cmd.user.face();
        match sub {
            "profile" => {
                let p = self.store.profile(me);
                let rank = self.store.top(1000).iter().position(|x| x.user_id == me).map(|i| i + 1);
                send(ui::reply(profile_card(&p, &cmd.user.display_name(), &avatar, rank), false)).await?;
            }
            "top" => send(ui::reply(top_card(&self.top_rows(ctx).await, me), false)).await?,
            "rules" => send(ui::reply(rules_card("ru", me), false)).await?,
            "showcase" => send(ui::reply(showcase_card(me, &avatar), false)).await?,
            "poll" => {
                send(ui::reply(notice("🗳 Создаю опрос…"), true)).await?;
                let body = json!({"poll": {
                    "question": {"text": "Какой приз добавим в «Удачу»?"},
                    "answers": [
                        {"poll_media": {"text": "Скин профиля", "emoji": {"name": "🎨"}}},
                        {"poll_media": {"text": "Двойные очки на час", "emoji": {"name": "⚡"}}},
                        {"poll_media": {"text": "Своя роль на неделю", "emoji": {"name": "👑"}}}],
                    "duration": 1, "allow_multiselect": true, "layout_type": 1}});
                let poll = ctx.http.send_message(cmd.channel_id, vec![], &body).await?;
                let card = ui::v2_data(
                    vec![ui::container(Some(0xA855F7), vec![
                        ui::text("### 🗳 Опрос создан\nМожно закрыть досрочно."),
                        ui::action_row(vec![ui::button(Style::Danger, "⏹ Закрыть опрос", &id("poll_end", me, poll.id.get()))]),
                    ])],
                    false,
                );
                ctx.http.send_message(cmd.channel_id, vec![], &card).await?;
            }
            _ => send(ui::reply(notice("Неизвестный экран."), true)).await?,
        }
        Ok(())
    }

    async fn top_rows(&self, ctx: &Context, ) -> Vec<(Profile, String, Option<String>)> {
        let mut rows = Vec::new();
        for (i, p) in self.store.top(10).into_iter().enumerate() {
            let (who, avatar) = if i < 3 {
                match UserId::new(p.user_id).to_user(&ctx.http).await {
                    Ok(u) => (u.display_name().to_owned(), Some(u.face())),
                    Err(_) => (format!("<@{}>", p.user_id), None),
                }
            } else {
                (format!("<@{}>", p.user_id), None)
            };
            rows.push((p, who, avatar));
        }
        rows
    }

    pub async fn demo_component(&self, ctx: &Context, c: &ComponentInteraction) -> Result<()> {
        let send = |b: Value| async move { ctx.http.create_interaction_response(c.id, &c.token, &b, vec![]).await };
        let me = c.user.id.get();
        let Some(cid) = CustomId::parse(&c.data.custom_id) else {
            return Ok(());
        };
        if cid.owner != me {
            send(ui::reply(notice("Это не ваша карточка. Откройте свою: `/demo profile`."), true)).await?;
            return Ok(());
        }
        let first = match &c.data.kind {
            ComponentInteractionDataKind::StringSelect { values } => values.first().cloned().unwrap_or_default(),
            _ => String::new(),
        };
        match cid.action.as_str() {
            "home" => {
                let p = self.store.profile(me);
                let rank = self.store.top(1000).iter().position(|x| x.user_id == me).map(|i| i + 1);
                send(ui::update(profile_card(&p, &c.user.display_name(), &c.user.face(), rank))).await?;
            }
            "top" => send(ui::update(top_card(&self.top_rows(ctx).await, me))).await?,
            "lang" => send(ui::update(rules_card(&first, me))).await?,
            "settings" => send(settings_modal(me)).await?,
            "classic" => send(classic_modal(me)).await?,
            "show" => send(ui::reply(notice(&format!("Нажато: `{}`", cid.arg)), true)).await?,
            "poll_end" => {
                let Ok(mid) = cid.arg.parse::<u64>() else { return Ok(()) };
                let r = ctx.http.expire_poll(c.channel_id, MessageId::new(mid)).await;
                let text = if r.is_ok() { "### 🗳 Опрос закрыт досрочно" } else { "### 🗳 Опрос уже закрыт" };
                send(ui::update(vec![ui::container(Some(0x6B7280), vec![ui::text(text)])])).await?;
            }
            "spin" => {
                // Партия может идти до 12 с (история от модели): сразу «отложенное обновление», потом правка.
                send(json!({"type": ui::cb::DEFERRED_UPDATE})).await?;
                let l = lang_of(&c.locale);
                let mut rng = StdRng::from_os_rng();
                let comps = if self.rest.is_resting(now()) {
                    notice(&rest::tired_message(l, &mut rng))
                } else {
                    let input = luck::game::PlayInput {
                        user_id: me,
                        interaction_id: c.id.to_string(),
                        lang: l,
                        language: luck::prompt::language_name(&c.locale),
                        now: now(),
                    };
                    match self.game.play(input, &mut rng).await {
                        Ok(r) => {
                            let e = result_embed(&r, &format!("<@{me}>"));
                            let accent = e.color;
                            let _ = PLAYER;
                            vec![embed_card(
                                &e,
                                accent,
                                vec![
                                    ui::separator(false, 1),
                                    ui::action_row(vec![ui::button(Style::Secondary, "👤 Профиль", &id("home", me, ""))]),
                                ],
                            )]
                        }
                        Err(LedgerError::Cooldown(s)) => {
                            let mut v = notice(&format!("⏳ Подожди ещё {s} с."));
                            v.push(ui::action_row(vec![ui::button(Style::Secondary, "👤 Профиль", &id("home", me, ""))]));
                            v
                        }
                    }
                };
                let body = json!({"components": comps, "allowed_mentions": {"parse": []}});
                ctx.http.edit_original_interaction_response(&c.token, &body, vec![]).await?;
            }
            _ => {}
        }
        Ok(())
    }

    pub async fn demo_modal(&self, ctx: &Context, m: &ModalInteraction) -> Result<()> {
        let me = m.user.id.get();
        let parsed = CustomId::parse(&m.data.custom_id).filter(|c| c.owner == me);
        let body = match parsed.as_ref().map(|c| c.action.as_str()) {
            Some("classic_submit") => {
                let bio = m
                    .data
                    .components
                    .iter()
                    .flat_map(|r| r.components.iter())
                    .find_map(|c| match c {
                        ActionRowComponent::InputText(t) if t.custom_id == "bio" => t.value.clone(),
                        _ => None,
                    })
                    .unwrap_or_default();
                let bio: String = bio.chars().take(60).collect();
                ui::reply(
                    vec![ui::container(Some(0x57F287), vec![
                        ui::text("## ✅ Подпись получена"),
                        ui::text(format!("**Подпись:** {}\n-# Демо: ничего не сохраняется.", if bio.is_empty() { "—".into() } else { bio })),
                    ])],
                    true,
                )
            }
            Some("settings_submit") => {
                // Находка: serenity 0.12 принимает модалку с Label, но выбрасывает содержимое полей.
                tracing::info!(rows = m.data.components.len(), "demo: форма с Label пришла");
                ui::reply(
                    vec![ui::container(Some(0xFEE75C), vec![
                        ui::text("## ⚠️ Форма пришла, значения не прочитать"),
                        ui::text("Новые поля (Label: select, radio, checkbox) Discord показал и принял. Но serenity 0.12 при разборе теряет их содержимое. Для боевого использования нужен свежий serenity или свой разбор ответа."),
                    ])],
                    true,
                )
            }
            _ => ui::reply(notice("Это не ваша форма."), true),
        };
        ctx.http.create_interaction_response(m.id, &m.token, &body, vec![]).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Profile {
        Profile { user_id: 7, points: 120, xp: 400, plays: 5, wins: 3, win_streak: 2, best_win: 80, worst_loss: 30, ..Default::default() }
    }

    #[test]
    fn all_cards_respect_v2_limits() {
        let p = profile();
        let rows: Vec<_> = (0..10).map(|i| (Profile { user_id: i, points: 100 - i, ..Default::default() }, format!("Игрок {i}"), Some("https://x/a.png".to_string()))).collect();
        for (name, comps) in [
            ("profile", profile_card(&p, "Аня", "https://x/a.png", Some(2))),
            ("top", top_card(&rows, 7)),
            ("rules", rules_card("uk", 7)),
            ("showcase", showcase_card(7, "https://x/a.png")),
        ] {
            let e = ui::validate_message(&ui::v2_data(comps, false));
            assert!(e.is_empty(), "{name}: {e:?}");
        }
        assert!(ui::validate_modal(&settings_modal(7)).is_empty());
    }
}

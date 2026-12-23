//! Main-бот: Удача (Claude Haiku), камень-ножницы-бумага, рейтинг, правила и приветствия (ru/uk/en), массовое удаление.
//! Архитектура и решения: docs/discord/ в репозитории HomeAssistant (ветка suvorov).

mod announce;
mod busy;
mod demo;
mod config;
mod daily;
mod db;
mod i18n;
mod linked;
mod locales;
mod purge;
mod rest;
mod rps;
mod servertools;
#[allow(dead_code)]
mod ui;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use luck::game::{Game, PlayInput};
use luck::ledger::{Ledger, LedgerError};
use luck::prompt::Lang;
use luck::render::{Embed, leaderboard_embed, minimal_line};
use luck::{card, v2};
use luck::story::HaikuTeller;
use rest::{Rest, RestingTeller};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serenity::all::*;
use serenity::async_trait;

use announce::{Joiner, Poster, RulesAction, SendError};
use db::Store;
use ha_bridge::bridge::Bridge;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------- Discord-сторона для правил и приветствий ----------

struct Discord(Arc<Http>);

fn map_err(e: serenity::Error) -> SendError {
    if let serenity::Error::Http(HttpError::UnsuccessfulRequest(r)) = &e
        && r.status_code.as_u16() == 404 {
            return SendError::Gone;
        }
    SendError::Other(e.to_string())
}

const MARKER_RULES: &str = "main-bot:rules:v1";

fn rules_embeds() -> Vec<CreateEmbed> {
    let n = i18n::ALL.len();
    i18n::ALL
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let e = CreateEmbed::new().title(format!("{} {}", l.flag(), l.title())).description(i18n::rules_text(*l));
            if i + 1 == n { e.footer(CreateEmbedFooter::new(MARKER_RULES)) } else { e }
        })
        .collect()
}

impl Poster for Discord {
    async fn send_rules(&self, channel: u64) -> Result<u64, SendError> {
        let m = ChannelId::new(channel)
            .send_message(&self.0, CreateMessage::new().embeds(rules_embeds()).allowed_mentions(CreateAllowedMentions::new()))
            .await
            .map_err(map_err)?;
        Ok(m.id.get())
    }
    async fn edit_rules(&self, channel: u64, message: u64) -> Result<(), SendError> {
        ChannelId::new(channel)
            .edit_message(&self.0, MessageId::new(message), EditMessage::new().embeds(rules_embeds()))
            .await
            .map(|_| ())
            .map_err(map_err)
    }
    async fn send_welcome(&self, channel: u64, user: u64, text: &str) -> Result<(), SendError> {
        // Упоминается только новый участник.
        let msg = CreateMessage::new()
            .content(text)
            .allowed_mentions(CreateAllowedMentions::new().users(vec![UserId::new(user)]));
        ChannelId::new(channel).send_message(&self.0, msg).await.map(|_| ()).map_err(map_err)
    }
}

// ---------- Обработчик ----------

struct Handler {
    store: Store,
    game: Arc<Game<Store, RestingTeller>>,
    rest: Rest,
    guild: GuildId,
    welcome_channel: Option<u64>,
    rules_channel: Option<u64>,
    daily_started: Arc<std::sync::atomic::AtomicBool>,
    busy: busy::Busy,
    bridge: Option<Arc<Bridge>>,
}

fn to_embed(e: &Embed) -> CreateEmbed {
    let mut c = CreateEmbed::new()
        .title(&e.title)
        .description(&e.description)
        .colour(Colour::new(e.color))
        .footer(CreateEmbedFooter::new(&e.footer));
    for f in &e.fields {
        c = c.field(&f.name, &f.value, f.inline);
    }
    c
}

/// Components V2 в serenity 0.12 нет как билдера: отправляем сырой JSON в редактирование ответа на interaction.
/// Если есть файл, перечисляем его в `attachments`, иначе Discord его не прикрепит.
async fn send_v2(http: &Http, token: &str, mut msg: serde_json::Value, files: Vec<CreateAttachment>) -> Result<()> {
    if !files.is_empty() {
        msg["attachments"] = serde_json::json!([{ "id": 0, "filename": "card.png" }]);
    }
    http.edit_original_interaction_response(token, &msg, files).await?;
    Ok(())
}

fn cooldown_text(l: Lang, secs: u64) -> String {
    format!("⏳ {} {secs} {}", tr(l, "Подожди ещё", "Зачекай ще", "Wait another"), tr(l, "с.", "с.", "s."))
}

fn can(perms: Option<Permissions>, need: Permissions) -> bool {
    perms.is_some_and(|p| p.contains(need) || p.contains(Permissions::ADMINISTRATOR))
}

fn lang_of(locale: &str) -> Lang {
    Lang::from_discord(locale)
}

/// Фиксированный текст на языке пользователя: ru, uk, иначе английский.
fn tr<'a>(l: Lang, ru: &'a str, uk: &'a str, en: &'a str) -> &'a str {
    match l {
        Lang::Ru => ru,
        Lang::Uk => uk,
        Lang::En => en,
    }
}

const KNOWN_COMMANDS: [&str; 9] = ["luck", "profile", "top", "rps", "rules", "purge", "server", PROFILE_MENU, HOME];

/// Команда моста с Home Assistant; регистрируется, только если мост настроен.
const HOME: &str = "home";

/// Пункт контекстного меню «Приложения → Профиль игрока» на участнике.
const PROFILE_MENU: &str = "Player profile";

/// Список локалей из `locales::TEXTS` с индексом строки.
fn with_texts<T>(mut c: T, idx: usize, set: impl Fn(T, &str, &str) -> T) -> T {
    for (loc, t) in locales::TEXTS {
        c = set(c, loc, t[idx]);
    }
    c
}

fn name_of(loc: &str, idx: usize) -> Option<&'static str> {
    locales::NAMES.iter().find(|(l, _)| *l == loc).map(|(_, n)| n[idx])
}

fn localize_cmd(mut c: CreateCommand, desc_idx: usize, name_idx: Option<usize>) -> CreateCommand {
    c = with_texts(c, desc_idx, |c, l, t| c.description_localized(l, t));
    if let Some(i) = name_idx {
        for (loc, _) in locales::NAMES {
            c = c.name_localized(*loc, name_of(loc, i).unwrap_or_default());
        }
    }
    c
}

fn localize_opt(mut o: CreateCommandOption, desc_idx: usize, name_idx: Option<usize>) -> CreateCommandOption {
    o = with_texts(o, desc_idx, |o, l, t| o.description_localized(l, t));
    if let Some(i) = name_idx {
        for (loc, _) in locales::NAMES {
            o = o.name_localized(*loc, name_of(loc, i).unwrap_or_default());
        }
    }
    o
}

fn commands() -> Vec<CreateCommand> {
    // Все команды только для серверов (в личке у бота нет ни рейтинга, ни прав).
    let list = vec![
        localize_cmd(CreateCommand::new("luck").description("Try your luck"), 0, Some(0)),
        localize_cmd(
            CreateCommand::new("profile").description("Player profile").add_option(localize_opt(
                CreateCommandOption::new(CommandOptionType::User, "user", "Whose profile (default: yours)"),
                2,
                Some(2),
            )),
            1,
            Some(1),
        ),
        localize_cmd(CreateCommand::new("top").description("Leaderboard by points"), 3, Some(3)),
        localize_cmd(
            CreateCommand::new("rps").description("Rock-paper-scissors against the bot").add_option(localize_opt(
                CreateCommandOption::new(CommandOptionType::Integer, "stake", "Stake in points (0 = no stake)")
                    .min_int_value(0)
                    .max_int_value(rps::MAX_STAKE),
                5,
                Some(5),
            )),
            4,
            Some(4),
        ),
        localize_cmd(
            CreateCommand::new("rules")
                .description("Publish or update the rules (ru/uk/en)")
                .default_member_permissions(Permissions::MANAGE_GUILD)
                .add_option(localize_opt(
                    CreateCommandOption::new(CommandOptionType::Channel, "channel", "Channel (default from settings)")
                        .channel_types(vec![ChannelType::Text, ChannelType::News]),
                    7,
                    Some(6),
                )),
            6,
            None,
        ),
        localize_cmd(
            CreateCommand::new("purge")
                .description("Delete the latest messages in this channel")
                .default_member_permissions(Permissions::MANAGE_MESSAGES)
                .add_option(localize_opt(
                    CreateCommandOption::new(CommandOptionType::Integer, "count", "How many (2..1000)")
                        .required(true)
                        .min_int_value(2)
                        .max_int_value(purge::HARD_LIMIT as u64),
                    9,
                    Some(7),
                ))
                .add_option(localize_opt(
                    CreateCommandOption::new(CommandOptionType::User, "author", "Only this member's messages"),
                    10,
                    Some(8),
                )),
            8,
            None,
        ),
    ];
    let list = list.into_iter().chain([servertools::command()]).collect::<Vec<_>>();
    let mut menu = CreateCommand::new(PROFILE_MENU).kind(CommandType::User);
    for (loc, name) in locales::MENU_PROFILE {
        menu = menu.name_localized(*loc, *name);
    }
    list.into_iter().chain([menu]).map(|c| c.dm_permission(false)).collect()
}

impl Handler {
    fn protected(&self) -> HashSet<u64> {
        [self.welcome_channel, self.rules_channel].into_iter().flatten().collect()
    }

    async fn command(&self, ctx: &Context, cmd: &CommandInteraction) -> Result<()> {
        // Команды старого бота (профіль, рейтинг, мені-пощастить...) могут ещё висеть у Discord: не «замислюємось» вечно, а отвечаем сразу.
        if !KNOWN_COMMANDS.contains(&cmd.data.name.as_str()) {
            tracing::warn!(name = %cmd.data.name, "неизвестная (устаревшая) команда");
            cmd.create_response(
                &ctx.http,
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new()
                        .ephemeral(true)
                        .content(tr(
                            lang_of(&cmd.locale),
                            "Эта команда устарела. Новые: /luck, /profile, /top, /rps.",
                            "Ця команда застаріла. Нові: /luck, /profile, /top, /rps.",
                            "This command is outdated. New ones: /luck, /profile, /top, /rps.",
                        )),
                ),
            )
            .await?;
            return Ok(());
        }
        if cmd.data.name == HOME {
            // Мост сам отвечает (status сразу, scene через defer и ожидание Home Assistant).
            match &self.bridge {
                Some(b) => b.on_command(ctx, cmd).await,
                None => {
                    cmd.create_response(&ctx.http, CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().ephemeral(true).content("Home Assistant bridge is off."))).await?;
                }
            }
            return Ok(());
        }
        let l = lang_of(&cmd.locale);
        let ephemeral = matches!(cmd.data.name.as_str(), "rules" | "purge" | "server" | PROFILE_MENU);
        cmd.create_response(
            &ctx.http,
            CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(ephemeral)),
        )
        .await?;
        let me = cmd.user.id.get();
        let mention = format!("<@{me}>");
        let reply = |e: EditInteractionResponse| async { cmd.edit_response(&ctx.http, e).await.map(|_| ()) };
        match cmd.data.name.as_str() {
            "luck" => {
                let input = PlayInput {
                    user_id: me,
                    interaction_id: cmd.id.to_string(),
                    lang: l,
                    language: luck::prompt::language_name(&cmd.locale),
                    now: now(),
                };
                let mut rng = StdRng::from_os_rng();
                if self.rest.is_resting(now()) {
                    let text = rest::tired_message(input.lang, &mut rng);
                    return reply(EditInteractionResponse::new().content(text)).await.map_err(Into::into);
                }
                let compact = self.busy.record(cmd.channel_id.get(), now());
                match self.game.play(input, &mut rng).await {
                    Ok(r) if compact => {
                        reply(EditInteractionResponse::new().content(minimal_line(&r, &mention)).allowed_mentions(CreateAllowedMentions::new())).await?
                    }
                    Ok(r) => send_v2(&ctx.http, &cmd.token, v2::result_message(&r, &mention, &cmd.user.face(), 0), vec![]).await?,
                    Err(LedgerError::Cooldown(s)) => reply(EditInteractionResponse::new().content(cooldown_text(l, s))).await?,
                }
            }
            "profile" | PROFILE_MENU => {
                let target = cmd
                    .data
                    .options()
                    .iter()
                    .find_map(|o| match o.value {
                        ResolvedValue::User(u, _) if o.name == "user" => Some(u.id.get()),
                        _ => None,
                    })
                    .or(cmd.data.target_id.map(|t| t.get()))
                    .unwrap_or(me);
                let name = cmd
                    .data
                    .resolved
                    .users
                    .get(&UserId::new(target))
                    .map(|u| u.display_name().to_owned())
                    .unwrap_or_else(|| cmd.user.display_name().to_owned());
                self.send_profile(ctx, &cmd.token, target, &name, false).await?;
            }
            "top" => {
                let top: Vec<_> = self.store.top(10).into_iter().map(|p| (p.clone(), format!("<@{}>", p.user_id))).collect();
                if top.is_empty() {
                    reply(EditInteractionResponse::new().content(tr(l, "Пока никто не играл. Начни с /luck!", "Поки ніхто не грав. Почни з /luck!", "Nobody has played yet. Start with /luck!"))).await?;
                } else {
                    let e = leaderboard_embed(&top);
                    reply(EditInteractionResponse::new().embed(to_embed(&e)).allowed_mentions(CreateAllowedMentions::new())).await?;
                }
            }
            "rps" => {
                let stake = cmd
                    .data
                    .options()
                    .iter()
                    .find_map(|o| match o.value {
                        ResolvedValue::Integer(n) if o.name == "stake" => Some(n.max(0) as u64),
                        _ => None,
                    })
                    .unwrap_or(0);
                if stake > self.store.profile(me).points {
                    reply(EditInteractionResponse::new().content(tr(l, "Ставка больше твоего баланса.", "Ставка більша за твій баланс.", "Your stake is more than your balance."))).await?;
                } else {
                    let buttons = [rps::Hand::Rock, rps::Hand::Paper, rps::Hand::Scissors]
                        .map(|h| CreateButton::new(format!("rps:{me}:{stake}:{}", h.id())).label(h.emoji()).style(ButtonStyle::Primary));
                    reply(
                        EditInteractionResponse::new()
                            .content(format!("{mention}, {} **{stake}**", tr(l, "выбирай. Ставка:", "обирай. Ставка:", "choose. Stake:")))
                            .components(vec![CreateActionRow::Buttons(buttons.to_vec())])
                            .allowed_mentions(CreateAllowedMentions::new()),
                    )
                    .await?;
                }
            }
            "rules" => {
                if !can(cmd.member.as_ref().and_then(|m| m.permissions), Permissions::MANAGE_GUILD) {
                    return reply(EditInteractionResponse::new().content(tr(l, "Нужно право «Управление сервером».", "Потрібне право «Керування сервером».", "You need the Manage Server permission."))).await.map_err(Into::into);
                }
                let chosen = cmd.data.options().iter().find_map(|o| match o.value {
                    ResolvedValue::Channel(c) if o.name == "channel" => Some(c.id.get()),
                    _ => None,
                });
                let Some(channel) = chosen.or(self.rules_channel) else {
                    return reply(EditInteractionResponse::new().content(tr(l, "Укажи канал или задай rules_channel_id в настройках.", "Вкажи канал або задай rules_channel_id в налаштуваннях.", "Pick a channel or set rules_channel_id in the settings."))).await.map_err(Into::into);
                };
                let text = match announce::publish_rules(&Discord(ctx.http.clone()), &self.store, self.guild.get(), channel).await {
                    Ok(RulesAction::Created(_)) => tr(l, "Правила опубликованы.", "Правила опубліковано.", "Rules published.").to_owned(),
                    Ok(RulesAction::Updated(_)) => tr(l, "Правила обновлены (то же сообщение).", "Правила оновлено (те саме повідомлення).", "Rules updated (same message).").to_owned(),
                    Ok(RulesAction::Unchanged(_)) => tr(l, "Правила уже актуальны, ничего не менял.", "Правила вже актуальні, нічого не змінював.", "Rules are already up to date, nothing changed.").to_owned(),
                    Err(e) => format!("{} {e:?}. {}", tr(l, "Не получилось:", "Не вийшло:", "Failed:"), tr(l, "Проверь права бота в канале.", "Перевір права бота в каналі.", "Check the bot's permissions in the channel.")),
                };
                reply(EditInteractionResponse::new().content(text)).await?;
            }
            "purge" => {
                if !can(cmd.member.as_ref().and_then(|m| m.permissions), Permissions::MANAGE_MESSAGES) {
                    return reply(EditInteractionResponse::new().content(tr(l, "Нужно право «Управление сообщениями».", "Потрібне право «Керування повідомленнями».", "You need the Manage Messages permission."))).await.map_err(Into::into);
                }
                let count = cmd.data.options().iter().find_map(|o| match o.value {
                    ResolvedValue::Integer(n) if o.name == "count" => Some(n.max(0) as usize),
                    _ => None,
                });
                let author = cmd.data.options().iter().find_map(|o| match o.value {
                    ResolvedValue::User(u, _) if o.name == "author" => Some(u.id.get()),
                    _ => None,
                });
                let count = count.unwrap_or(0);
                let channel = cmd.channel_id;
                if let Err(e) = purge::validate(channel.get(), count, &self.protected()) {
                    return reply(EditInteractionResponse::new().content(format!("{} {e}", tr(l, "Нельзя:", "Не можна:", "Not allowed:")))).await.map_err(Into::into);
                }
                let plan = self.plan_purge(ctx, channel, count, author).await?;
                let summary = tr(
                    l,
                    "К удалению: **{}** (пропущено: закреплённых {}, старше 13 дней {}, чужих {}). Это необратимо.",
                    "До видалення: **{}** (пропущено: закріплених {}, старших за 13 днів {}, чужих {}). Це незворотно.",
                    "To delete: **{}** (skipped: pinned {}, older than 13 days {}, others' {}). This cannot be undone.",
                )
                .replacen("{}", &plan.ids.len().to_string(), 1)
                .replacen("{}", &plan.skipped_pinned.to_string(), 1)
                .replacen("{}", &plan.skipped_old.to_string(), 1)
                .replacen("{}", &plan.skipped_author.to_string(), 1);
                if plan.ids.len() < 2 {
                    reply(EditInteractionResponse::new().content(format!("{summary}\n{}", tr(l, "Удалять нечего.", "Видаляти нічого.", "Nothing to delete.")))).await?;
                } else {
                    let id = format!("purge:{me}:{}:{count}:{}", channel.get(), author.unwrap_or(0));
                    reply(
                        EditInteractionResponse::new()
                            .content(summary)
                            .components(vec![CreateActionRow::Buttons(vec![
                                CreateButton::new(id).label(tr(l, "Удалить", "Видалити", "Delete")).style(ButtonStyle::Danger),
                            ])]),
                    )
                    .await?;
                }
            }
            "server" => {
                let text = self.server_cmd(ctx, cmd, l).await?;
                reply(EditInteractionResponse::new().content(text)).await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// `/server …`: события и AutoMod. Возвращает текст ответа; ошибки Discord (нет прав у бота) показываем текстом.
    async fn server_cmd(&self, ctx: &Context, cmd: &CommandInteraction, l: Lang) -> Result<String> {
        use serenity::model::guild::automod::EventType;
        let perms = cmd.member.as_ref().and_then(|m| m.permissions);
        let opts = cmd.data.options();
        let Some(sub) = opts.first() else { return Ok(String::new()) };
        let ResolvedValue::SubCommand(args) = &sub.value else { return Ok(String::new()) };
        let str_arg = |n: &str| args.iter().find_map(|o| match o.value { ResolvedValue::String(s) if o.name == n => Some(s.to_owned()), _ => None });
        let int_arg = |n: &str| args.iter().find_map(|o| match o.value { ResolvedValue::Integer(v) if o.name == n => Some(v), _ => None });
        let need = tr(l, "Нужно право «Управление сервером».", "Потрібне право «Керування сервером».", "You need the Manage Server permission.");
        let fail = |e: serenity::Error| format!("{} {e}. {}", tr(l, "Не получилось:", "Не вийшло:", "Failed:"), tr(l, "Проверь права бота (события, AutoMod).", "Перевір права бота (події, AutoMod).", "Check the bot's permissions (events, AutoMod)."));
        if !can(perms, Permissions::MANAGE_GUILD) {
            return Ok(need.to_owned());
        }
        let g = self.guild;
        match sub.name {
            "event-list" => match g.scheduled_events(&ctx.http, true).await {
                Ok(list) if list.is_empty() => Ok(tr(l, "Событий нет.", "Подій немає.", "No events.").to_owned()),
                Ok(list) => Ok(list.iter().take(15).map(|e| format!("`{}` {} — <t:{}:f> ({:?}, {})", e.id, e.name, e.start_time.unix_timestamp(), e.status, e.user_count.unwrap_or(0))).collect::<Vec<_>>().join("\n")),
                Err(e) => Ok(fail(e)),
            },
            "event-create" => {
                let (Some(name), Some(place)) = (str_arg("name"), str_arg("location")) else { return Ok(String::new()) };
                let t = match servertools::event_times(now() as i64, int_arg("in_minutes").unwrap_or(60), int_arg("duration_minutes").unwrap_or(60)) {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                let b = CreateScheduledEvent::new(ScheduledEventType::External, name, Timestamp::from_unix_timestamp(t.start)?)
                    .location(place)
                    .end_time(Timestamp::from_unix_timestamp(t.end)?)
                    .audit_log_reason("main-bot /server event-create");
                match g.create_scheduled_event(&ctx.http, b).await {
                    Ok(e) => Ok(format!("{} `{}` — <t:{}:f>", tr(l, "Событие создано:", "Подію створено:", "Event created:"), e.id, e.start_time.unix_timestamp())),
                    Err(e) => Ok(fail(e)),
                }
            }
            "event-delete" => {
                let Some(id) = str_arg("id").and_then(|s| s.trim().parse::<u64>().ok()).filter(|n| *n != 0) else {
                    return Ok(tr(l, "Нужен числовой id.", "Потрібен числовий id.", "A numeric id is required.").to_owned());
                };
                let me = ctx.http.get_current_user().await?.id;
                match g.scheduled_event(&ctx.http, ScheduledEventId::new(id), false).await {
                    Ok(e) if e.creator_id == Some(me) => match g.delete_scheduled_event(&ctx.http, e.id).await {
                        Ok(()) => Ok(format!("{} {}", tr(l, "Удалено:", "Видалено:", "Deleted:"), e.name)),
                        Err(e) => Ok(fail(e)),
                    },
                    Ok(_) => Ok(tr(l, "Это событие создано не ботом, не трогаю.", "Цю подію створено не ботом, не чіпаю.", "This event wasn't created by the bot, leaving it.").to_owned()),
                    Err(e) => Ok(fail(e)),
                }
            }
            "automod-list" => match g.automod_rules(&ctx.http).await {
                Ok(rules) => Ok(rules.iter().map(|r| format!("{} {} ({})", if r.enabled { "🟢" } else { "⚪" }, r.name, r.id)).collect::<Vec<_>>().join("\n")),
                Err(e) => Ok(fail(e)),
            },
            "automod-setup" => {
                let Some(alert) = args.iter().find_map(|o| match o.value { ResolvedValue::Channel(c) if o.name == "alert_channel" => Some(c.id), _ => None }) else { return Ok(String::new()) };
                let existing = match g.automod_rules(&ctx.http).await { Ok(r) => r, Err(e) => return Ok(fail(e)) };
                let mut out = Vec::new();
                for (key, trigger, actions) in servertools::automod_examples(alert) {
                    let name = servertools::rule_name(key);
                    if existing.iter().any(|r| r.name == name) {
                        out.push(format!("= {name}"));
                        continue;
                    }
                    let b = EditAutoModRule::new().name(&name).event_type(EventType::MessageSend).trigger(trigger).actions(actions).enabled(false).audit_log_reason("main-bot /server automod-setup");
                    match g.create_automod_rule(&ctx.http, b).await {
                        Ok(_) => out.push(format!("+ {name}")),
                        Err(e) => out.push(format!("! {name}: {e}")),
                    }
                }
                Ok(format!("{}\n{}", tr(l, "Правила созданы выключенными (= уже были, + создано):", "Правила створено вимкненими (= вже були, + створено):", "Rules are created disabled (= existed, + created):"), out.join("\n")))
            }
            _ => Ok(String::new()),
        }
    }

    async fn plan_purge(&self, ctx: &Context, channel: ChannelId, count: usize, author: Option<u64>) -> Result<purge::Plan> {
        let now = now() as i64;
        let mut cands = Vec::new();
        let mut before: Option<MessageId> = None;
        loop {
            let mut q = GetMessages::new().limit(100);
            if let Some(b) = before {
                q = q.before(b);
            }
            let page = channel.messages(&ctx.http, q).await?;
            let Some(last) = page.last() else { break };
            before = Some(last.id);
            let too_old = now - last.timestamp.unix_timestamp() > purge::MAX_AGE_SECS;
            cands.extend(page.iter().map(|m| purge::Candidate {
                id: m.id.get(),
                unix_ts: m.timestamp.unix_timestamp(),
                pinned: m.pinned,
                author: m.author.id.get(),
            }));
            if purge::plan(&cands, now, count, author).ids.len() >= count || too_old || page.len() < 100 {
                break;
            }
        }
        Ok(purge::plan(&cands, now, count, author))
    }

    /// Профиль как сообщение Components V2 с карточкой-картинкой. Карточка не обязательна: без шрифта или при ошибке рендера
    /// профиль придёт без неё.
    async fn send_profile(&self, ctx: &Context, token: &str, target: u64, name: &str, ephemeral: bool) -> Result<()> {
        let p = self.store.profile(target);
        let svg = card::profile_svg(&p, name);
        let png = tokio::task::spawn_blocking(move || card::svg_to_png(&svg)).await?;
        if let Err(e) = &png {
            tracing::warn!("карточка профиля не нарисована: {e}");
        }
        let msg = v2::profile_message(&p, &format!("<@{target}>"), png.is_ok(), ephemeral);
        let files = png.map(|b| vec![CreateAttachment::bytes(b, "card.png")]).unwrap_or_default();
        send_v2(&ctx.http, token, msg, files).await
    }

    /// Кнопки под результатом «Удачи»: ещё раз, профиль, рейтинг.
    async fn luck_button(&self, ctx: &Context, c: &ComponentInteraction, action: &str) -> Result<()> {
        let l = lang_of(&c.locale);
        let me = c.user.id.get();
        match action {
            "again" => {
                if self.rest.is_resting(now()) {
                    let text = rest::tired_message(l, &mut StdRng::from_os_rng());
                    c.create_response(&ctx.http, CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().ephemeral(true).content(text))).await?;
                    return Ok(());
                }
                let left = (self.store.profile(me).last_played_unix + luck::game::COOLDOWN_SECS).saturating_sub(now());
                if left > 0 {
                    c.create_response(&ctx.http, CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().ephemeral(true).content(cooldown_text(l, left)))).await?;
                    return Ok(());
                }
                c.create_response(&ctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new())).await?;
                let input = PlayInput {
                    user_id: me,
                    interaction_id: c.id.to_string(),
                    lang: l,
                    language: luck::prompt::language_name(&c.locale),
                    now: now(),
                };
                let compact = self.busy.record(c.channel_id.get(), now());
                match self.game.play(input, &mut StdRng::from_os_rng()).await {
                    Ok(r) if compact => {
                        c.edit_response(&ctx.http, EditInteractionResponse::new().content(minimal_line(&r, &format!("<@{me}>"))).allowed_mentions(CreateAllowedMentions::new())).await?;
                    }
                    Ok(r) => send_v2(&ctx.http, &c.token, v2::result_message(&r, &format!("<@{me}>"), &c.user.face(), 0), vec![]).await?,
                    Err(LedgerError::Cooldown(s)) => {
                        c.edit_response(&ctx.http, EditInteractionResponse::new().content(cooldown_text(l, s))).await?;
                    }
                }
            }
            "profile" => {
                c.create_response(&ctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true))).await?;
                self.send_profile(ctx, &c.token, me, c.user.display_name(), true).await?;
            }
            "top" => {
                c.create_response(&ctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true))).await?;
                let top: Vec<_> = self.store.top(10).into_iter().map(|p| (p.clone(), format!("<@{}>", p.user_id))).collect();
                let e = leaderboard_embed(&top);
                c.edit_response(&ctx.http, EditInteractionResponse::new().embed(to_embed(&e)).allowed_mentions(CreateAllowedMentions::new())).await?;
            }
            _ => {
                c.create_response(&ctx.http, CreateInteractionResponse::Acknowledge).await?;
            }
        }
        Ok(())
    }

    async fn component(&self, ctx: &Context, c: &ComponentInteraction) -> Result<()> {
        let l = lang_of(&c.locale);
        let parts: Vec<&str> = c.data.custom_id.split(':').collect();
        if parts.first() == Some(&"luck") {
            return self.luck_button(ctx, c, parts.get(1).copied().unwrap_or_default()).await;
        }
        c.create_response(&ctx.http, CreateInteractionResponse::Acknowledge).await?;
        match parts.as_slice() {
            ["rps", owner, stake, hand] => {
                let (Ok(owner), Ok(stake), Some(hand)) = (owner.parse::<u64>(), stake.parse::<u64>(), rps::Hand::parse(hand)) else {
                    return Ok(());
                };
                if c.user.id.get() != owner {
                    c.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().ephemeral(true).content(tr(l, "Это не твоя партия.", "Це не твоя партія.", "This isn't your game."))).await?;
                    return Ok(());
                }
                // Одна партия на сообщение: второй клик (даже одновременный) отсекается атомарно.
                if !self.store.claim(&format!("rps:{}", c.message.id), now()) {
                    return Ok(());
                }
                let bot = rps::Hand::random(&mut StdRng::from_os_rng());
                let verdict = rps::judge(hand, bot);
                let text = match self.store.settle_bet(owner, &c.id.to_string(), stake.min(rps::MAX_STAKE), verdict, now()) {
                    None => tr(l, "Ставка больше баланса, партия отменена.", "Ставка більша за баланс, партію скасовано.", "Stake exceeds balance, game cancelled.").to_owned(),
                    Some((delta, points)) => {
                        let result = match verdict {
                            Some(true) => format!("{} +{delta}", tr(l, "Победа!", "Перемога!", "You win!")),
                            Some(false) => format!("{} {delta}", tr(l, "Проигрыш.", "Програш.", "You lose.")),
                            None => tr(l, "Ничья.", "Нічия.", "Draw.").to_owned(),
                        };
                        format!("<@{owner}> {} {} {} — {result} ({} {points})", hand.emoji(), tr(l, "против", "проти", "vs"), bot.emoji(), tr(l, "баланс", "баланс", "balance"))
                    }
                };
                c.edit_response(
                    &ctx.http,
                    EditInteractionResponse::new().content(text).components(vec![]).allowed_mentions(CreateAllowedMentions::new()),
                )
                .await?;
            }
            ["purge", owner, channel, count, author] => {
                let (Ok(owner), Ok(channel), Ok(count), Ok(author)) =
                    (owner.parse::<u64>(), channel.parse::<u64>(), count.parse::<usize>(), author.parse::<u64>())
                else {
                    return Ok(());
                };
                if c.user.id.get() != owner || !can(c.member.as_ref().and_then(|m| m.permissions), Permissions::MANAGE_MESSAGES) {
                    return Ok(());
                }
                if !self.store.claim(&format!("purge:{}", c.message.id), now()) {
                    return Ok(());
                }
                purge::validate(channel, count, &self.protected())?;
                let ch = ChannelId::new(channel);
                let plan = self.plan_purge(ctx, ch, count, (author != 0).then_some(author)).await?;
                let mut deleted = 0;
                for chunk in purge::chunks(&plan.ids) {
                    let ids: Vec<MessageId> = chunk.into_iter().map(MessageId::new).collect();
                    ch.delete_messages(&ctx.http, &ids).await?;
                    deleted += ids.len();
                }
                tracing::info!(user = owner, channel, deleted, "purge");
                c.edit_response(&ctx.http, EditInteractionResponse::new().content(format!("{} {deleted}.", tr(l, "Удалено:", "Видалено:", "Deleted:"))).components(vec![])).await?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn welcome(&self, ctx: &Context, m: &Member) {
        let Some(ch) = self.welcome_channel else { return };
        if m.guild_id != self.guild {
            return;
        }
        let j = Joiner { guild: self.guild.get(), user: m.user.id.get(), is_bot: m.user.bot, pending: m.pending, now: now() };
        let out = announce::welcome(&Discord(ctx.http.clone()), &self.store, ch, j).await;
        tracing::info!(user = m.user.id.get(), ?out, "welcome");
    }
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, r: Ready) {
        tracing::info!("подключён как {}", r.user.name);
        // Команды сервера: перезаписывает только команды этого бота. Сообщений не шлёт и не удаляет.
        let mut cmds = commands();
        cmds.push(demo::command());
        if let Some(b) = &self.bridge {
            cmds.push(b.command().dm_permission(false));
        }
        if let Err(e) = self.guild.set_commands(&ctx.http, cmds).await {
            tracing::error!("регистрация команд: {e}");
        }
        // Старый бот регистрировал глобальные команды этого же приложения: убираем, они больше никем не обрабатываются.
        match Command::set_global_commands(&ctx.http, vec![]).await {
            Ok(_) => tracing::info!("глобальные команды очищены"),
            Err(e) => tracing::error!("очистка глобальных команд: {e}"),
        }
        // Ежедневные очки и пересчёт со дня вступления; ready может прийти повторно при переподключении: запускаем один раз.
        if !self.daily_started.swap(true, std::sync::atomic::Ordering::SeqCst) {
            tokio::spawn(daily::run(self.store.clone(), ctx.http.clone(), self.guild));
        }
    }

    async fn guild_scheduled_event_create(&self, _: Context, e: ScheduledEvent) {
        tracing::info!(id = %e.id, name = %e.name, "событие сервера создано");
    }

    async fn guild_scheduled_event_update(&self, _: Context, e: ScheduledEvent) {
        tracing::info!(id = %e.id, status = ?e.status, "событие сервера изменено");
    }

    async fn guild_scheduled_event_delete(&self, _: Context, e: ScheduledEvent) {
        tracing::info!(id = %e.id, "событие сервера удалено");
    }

    async fn auto_moderation_action_execution(&self, _: Context, x: serenity::model::guild::automod::ActionExecution) {
        // Текст нарушения не пишем в лог: там чужие личные данные.
        tracing::info!(rule = %x.rule_id, user = %x.user_id, "AutoMod сработал");
    }

    async fn guild_create(&self, _ctx: Context, guild: Guild, _is_new: Option<bool>) {
        if let Some(b) = &self.bridge {
            b.on_guild_create(&guild);
        }
    }

    async fn voice_state_update(&self, _ctx: Context, _old: Option<VoiceState>, new: VoiceState) {
        if let Some(b) = &self.bridge {
            b.on_voice_state(&new);
        }
    }

    async fn guild_member_addition(&self, ctx: Context, m: Member) {
        self.welcome(&ctx, &m).await;
    }

    async fn guild_member_update(&self, ctx: Context, old: Option<Member>, new: Option<Member>, _: GuildMemberUpdateEvent) {
        // Участник прошёл проверку правилами (pending → false): приветствие, если ещё не было.
        if let (Some(old), Some(new)) = (old, new)
            && old.pending && !new.pending {
                self.welcome(&ctx, &new).await;
            }
    }

    async fn interaction_create(&self, ctx: Context, i: Interaction) {
        // Каждая обработка в своей задаче: ошибка или паника одной команды не роняет бота.
        let this = self.clone_handles();
        let http = ctx.http.clone();
        let task = tokio::spawn(async move {
            match &i {
                Interaction::Command(cmd) if cmd.data.name == "demo" => this.demo_command(&ctx, cmd).await,
                Interaction::Component(c) if c.data.custom_id.starts_with("demo:") => this.demo_component(&ctx, c).await,
                Interaction::Modal(m) if m.data.custom_id.starts_with("demo:") => this.demo_modal(&ctx, m).await,
                Interaction::Command(cmd) => this.command(&ctx, cmd).await,
                Interaction::Component(c) => this.component(&ctx, c).await,
                _ => Ok(()),
            }
            .map_err(|e| (e, i))
        });
        match task.await {
            Ok(Ok(())) => {}
            Ok(Err((e, i))) => {
                tracing::error!("ошибка команды: {e:#}");
                notify_failure(&http, &i).await;
            }
            Err(join) => tracing::error!("паника в обработчике: {join}"),
        }
    }
}

async fn notify_failure(http: &Http, i: &Interaction) {
    let text = EditInteractionResponse::new().content("Что-то пошло не так, попробуй ещё раз.").components(vec![]);
    let _ = match i {
        Interaction::Command(c) => c.edit_response(http, text).await.map(|_| ()),
        Interaction::Component(c) => c.edit_response(http, text).await.map(|_| ()),
        _ => Ok(()),
    };
}

impl Handler {
    fn clone_handles(&self) -> Arc<Handler> {
        Arc::new(Handler {
            store: self.store.clone(),
            game: self.game.clone(),
            rest: self.rest.clone(),
            guild: self.guild,
            welcome_channel: self.welcome_channel,
            rules_channel: self.rules_channel,
            daily_started: self.daily_started.clone(),
            busy: self.busy.clone(),
            bridge: self.bridge.clone(),
        })
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let cfg = config::load()?;
    tracing::info!("{cfg:?}");
    let store = Store::open(&cfg.db_path)?;
    let rest = Rest::default();
    let teller = cfg
        .anthropic_key
        .clone()
        .map(|k| RestingTeller { inner: HaikuTeller::new(k, cfg.haiku_model.clone()), rest: rest.clone() });
    tracing::info!("рассказчик: {}", if teller.is_some() { "Claude Haiku" } else { "запасные шаблоны (нет ключа)" });
    let game = Arc::new(Game::new(store.clone(), teller));
    // Минимум интентов: сообщения не читаем; события и AutoMod не привилегированные. GUILD_MEMBERS привилегированный (нужен для приветствий).
    let mut intents = GatewayIntents::GUILDS | GatewayIntents::GUILD_SCHEDULED_EVENTS | GatewayIntents::AUTO_MODERATION_EXECUTION;
    if cfg.welcome_channel.is_some() {
        intents |= GatewayIntents::GUILD_MEMBERS;
    }
    if cfg.bridge.is_some() {
        intents |= Bridge::intents();
    }
    // Мост с Home Assistant (MQTT): отдельный HTTP-клиент, события и голос идут через тот же шлюз бота.
    let bridge = cfg.bridge.clone().map(|b| Bridge::start(b, Arc::new(Http::new(&cfg.token))));
    tracing::info!("мост с Home Assistant: {}", if bridge.is_some() { "включён" } else { "выключен (нет bridge_events_channel_id)" });
    if let Some(lr) = cfg.linked {
        tokio::spawn(linked::run(lr, store.clone()));
    } else {
        tracing::info!("linked roles: выключены (нет lr_client_secret / lr_public_url / lr_application_id)");
    }
    let handler = Handler { store, game, rest, guild: GuildId::new(cfg.guild), welcome_channel: cfg.welcome_channel, rules_channel: cfg.rules_channel, daily_started: Default::default(), busy: Default::default(), bridge: bridge.clone() };
    let mut client = Client::builder(&cfg.token, intents).event_handler(handler).await?;
    let shard = client.shard_manager.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        if let Some(b) = bridge {
            b.shutdown().await;
        }
        shard.shutdown_all().await;
    });
    client.start().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_command_is_known() {
        // Иначе команда зависнет на «думает…»: обработчик отвечает только на известные имена.
        let names: Vec<String> = serde_json::to_value(commands())
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_owned())
            .collect();
        // `home` добавляет мост, а не `commands()`.
        assert_eq!(names.len() + 1, KNOWN_COMMANDS.len());
        assert!(names.iter().all(|n| KNOWN_COMMANDS.contains(&n.as_str())));
    }

    #[test]
    fn slash_commands_are_localized_and_valid() {
        let v = serde_json::to_value(commands()).unwrap();
        for c in v.as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            assert_eq!(c["dm_permission"], false, "{name}: только для серверов");
            if c["type"] == 2 {
                assert!(c["name_localizations"].as_object().is_some_and(|m| m.len() > 20), "{name}: меню без переводов");
                continue;
            }
            let d = c["description_localizations"].as_object().expect(name);
            assert!(d.len() >= 30, "{name}: переводов описания {}", d.len());
            assert!(d.values().all(|t| t.as_str().unwrap().chars().count() <= 100));
            for o in c["options"].as_array().into_iter().flatten() {
                let n = o["description_localizations"].as_object().expect(name);
                assert!(n.len() >= 30, "{name}.{}: переводов {}", o["name"], n.len());
            }
        }
    }

    #[test]
    fn unknown_locale_falls_back_to_english_texts() {
        assert_eq!(lang_of("ja"), Lang::En);
        assert_eq!(lang_of("ru"), Lang::Ru);
        assert_eq!(lang_of("uk"), Lang::Uk);
        assert_eq!(luck::prompt::language_name("ja"), "японский");
    }
}

#[cfg(test)]
mod v2_probe {
    use serenity::all::*;
    const BASE: &str = r#""id":"1","application_id":"2","token":"t","version":1,"channel_id":"4","guild_id":"5","locale":"ru","app_permissions":"0","attachment_size_limit":8388608,"entitlements":[],"authorizing_integration_owners":{},"context":0,"member":{"user":{"id":"6","username":"u","discriminator":"0","avatar":null},"roles":[],"joined_at":"2020-01-01T00:00:00.000000+00:00","deaf":false,"mute":false,"flags":0,"permissions":"0"}"#;
    #[test]
    fn parses_v2_component_interaction() {
        let s = format!(r#"{{{BASE},"type":3,"message":{{"id":"7","channel_id":"4","author":{{"id":"2","username":"b","discriminator":"0","avatar":null,"bot":true}},"content":"","timestamp":"2020-01-01T00:00:00.000000+00:00","edited_timestamp":null,"tts":false,"mention_everyone":false,"mentions":[],"mention_roles":[],"attachments":[],"embeds":[],"pinned":false,"type":0,"flags":32768,"components":[{{"type":17,"id":1,"accent_color":1,"components":[{{"type":10,"id":2,"content":"hi"}},{{"type":9,"id":3,"components":[{{"type":10,"id":4,"content":"x"}}],"accessory":{{"type":11,"id":5,"media":{{"url":"https://x/y.png"}}}}}},{{"type":1,"id":6,"components":[{{"type":2,"id":7,"style":1,"label":"a","custom_id":"demo:a:1:"}}]}}]}}]}},"data":{{"component_type":2,"custom_id":"demo:a:1:"}}}}"#);
        let r: Result<Interaction, _> = serde_json::from_str(&s);
        println!("COMPONENT: {:?}", r.as_ref().err());
        assert!(r.is_ok());
    }
    #[test]
    fn parses_label_modal_submit() {
        let s = format!(r#"{{{BASE},"type":5,"data":{{"custom_id":"demo:m:1:","components":[{{"type":18,"id":1,"component":{{"type":4,"id":2,"custom_id":"bio","value":"x"}}}},{{"type":18,"id":3,"component":{{"type":3,"id":4,"custom_id":"fav","values":["a"]}}}}]}}}}"#);
        let r: Result<Interaction, _> = serde_json::from_str(&s);
        println!("MODAL: {:?}", r.as_ref().err());
        let Ok(Interaction::Modal(m)) = r else { panic!("не модалка") };
        let j = serde_json::to_string(&m.data.components).unwrap();
        println!("MODALDATA: {j}");
    }
}

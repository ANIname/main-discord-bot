//! server-tools: примеры событий сервера, AutoMod, правил/приветствий на 3 языках
//! и безопасного массового удаления. Подробности и риски: README.md.
//!
//! Все изменяющие команды по умолчанию делают сухой прогон; реальное действие только с `--apply`.

mod i18n;
mod purge;

use std::collections::HashSet;

use anyhow::{bail, Context as _, Result};
use clap::{Parser, Subcommand};
use serenity::all::*;
use serenity::model::guild::automod::EventType;

#[derive(Parser)]
#[command(
    name = "server-tools",
    about = "Примеры для Discord: события, AutoMod, правила, удаление"
)]
struct Cli {
    /// Id сервера.
    #[arg(long, env = "GUILD_ID")]
    guild: u64,
    /// Реально выполнять изменения (без флага: сухой прогон).
    #[arg(long, global = true)]
    apply: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// События сервера (scheduled events).
    Events {
        #[command(subcommand)]
        cmd: EventsCmd,
    },
    /// Правила AutoMod с префиксом `[example]`.
    Automod {
        #[command(subcommand)]
        cmd: AutomodCmd,
    },
    /// Опубликовать или обновить правила на трёх языках (редактирует своё сообщение, не удаляет).
    Rules {
        #[arg(long)]
        channel: u64,
    },
    /// Массовое удаление сообщений в канале.
    Purge {
        #[arg(long)]
        channel: u64,
        /// Сколько сообщений удалить (2..=1000).
        #[arg(long)]
        count: usize,
        /// Удалять только сообщения этого пользователя.
        #[arg(long)]
        author: Option<u64>,
        /// Каналы, где удаление запрещено (через запятую), например правила и приветствия.
        #[arg(long, env = "PROTECTED_CHANNELS", value_delimiter = ',')]
        protect: Vec<u64>,
    },
    /// Слушать шлюз: события, срабатывания AutoMod, приветствие новых участников.
    Listen {
        /// Канал для приветствий. Без него приветствия выключены и привилегированный интент не нужен.
        #[arg(long)]
        welcome_channel: Option<u64>,
    },
}

#[derive(Subcommand)]
enum EventsCmd {
    List,
    /// Внешнее событие (место текстом) или голосовое (канал).
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, default_value_t = 60)]
        in_minutes: i64,
        #[arg(long, default_value_t = 60)]
        duration_minutes: i64,
        #[arg(long, conflicts_with = "location")]
        voice_channel: Option<u64>,
        #[arg(long)]
        location: Option<String>,
    },
    /// Удаляет только события, созданные этим ботом.
    Delete {
        id: u64,
    },
}

#[derive(Subcommand)]
enum AutomodCmd {
    List,
    /// Создать набор примеров: спам, массовые упоминания, пресет мата, свои слова.
    Setup {
        /// Канал для оповещений модераторов (действие Alert).
        #[arg(long)]
        alert_channel: u64,
        /// Включить правила сразу (по умолчанию создаются выключенными).
        #[arg(long)]
        enable: bool,
        /// Роли-исключения (модераторы), через запятую.
        #[arg(long, value_delimiter = ',')]
        exempt_roles: Vec<u64>,
    },
}

const RULE_PREFIX: &str = "[example] ";
const MARKER_RULES: &str = "server-tools:rules:v1";

/// Канал обязан принадлежать нашему серверу: бот может сидеть на нескольких.
async fn ensure_in_guild(h: &Http, ch: ChannelId, guild: GuildId) -> Result<()> {
    match ch.to_channel(h).await? {
        Channel::Guild(g) if g.guild_id == guild => Ok(()),
        _ => bail!("канал {ch} не принадлежит серверу {guild}"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    // Токен только из окружения: в аргументах он попал бы в список процессов и историю shell.
    let token = std::env::var("DISCORD_TOKEN").context("задайте DISCORD_TOKEN в окружении")?;
    let guild = GuildId::new(cli.guild);
    let h = Http::new(&token);
    match cli.cmd {
        Cmd::Events { cmd } => events(&h, guild, cli.apply, cmd).await,
        Cmd::Automod { cmd } => automod(&h, guild, cli.apply, cmd).await,
        Cmd::Rules { channel } => {
            ensure_in_guild(&h, ChannelId::new(channel), guild).await?;
            rules(&h, ChannelId::new(channel), cli.apply).await
        }
        Cmd::Purge {
            channel,
            count,
            author,
            protect,
        } => {
            let protected: HashSet<u64> = protect.iter().copied().collect();
            purge::validate(channel, count, &protected)?; // до любых запросов в сеть
            ensure_in_guild(&h, ChannelId::new(channel), guild).await?;
            purge_cmd(
                &h,
                ChannelId::new(channel),
                count,
                author,
                protect,
                cli.apply,
            )
            .await
        }
        Cmd::Listen { welcome_channel } => listen(&token, guild, welcome_channel).await,
    }
}

// ---------- события сервера ----------

async fn events(h: &Http, guild: GuildId, apply: bool, cmd: EventsCmd) -> Result<()> {
    match cmd {
        EventsCmd::List => {
            for e in guild.scheduled_events(h, true).await? {
                println!(
                    "{} | {} | {:?} | старт {} | подписано {}",
                    e.id,
                    e.name,
                    e.status,
                    e.start_time,
                    e.user_count.unwrap_or(0)
                );
            }
        }
        EventsCmd::Create {
            name,
            description,
            in_minutes,
            duration_minutes,
            voice_channel,
            location,
        } => {
            if !(2..=60 * 24 * 365).contains(&in_minutes)
                || !(1..=60 * 24 * 14).contains(&duration_minutes)
            {
                bail!("in-minutes: 2..=525600, duration-minutes: 1..=20160");
            }
            // Discord требует старт в будущем; минута запаса на задержку запроса.
            let start = Timestamp::from_unix_timestamp(
                Timestamp::now().unix_timestamp() + in_minutes * 60,
            )?;
            let end =
                Timestamp::from_unix_timestamp(start.unix_timestamp() + duration_minutes * 60)?;
            let mut b = match (voice_channel, location) {
                (Some(ch), _) => CreateScheduledEvent::new(ScheduledEventType::Voice, &name, start)
                    .channel_id(ChannelId::new(ch)),
                (None, Some(loc)) => {
                    CreateScheduledEvent::new(ScheduledEventType::External, &name, start)
                        .location(loc)
                        .end_time(end)
                } // для внешнего события конец обязателен
                (None, None) => bail!("нужен --voice-channel или --location"),
            };
            if let Some(d) = description {
                b = b.description(d);
            }
            if !apply {
                println!("[сухой прогон] создал бы событие «{name}» на {start}");
                return Ok(());
            }
            let ev = guild
                .create_scheduled_event(h, b.audit_log_reason("server-tools example"))
                .await?;
            println!("создано: {} ({})", ev.name, ev.id);
        }
        EventsCmd::Delete { id } => {
            let me = h.get_current_user().await?.id;
            let ev = guild
                .scheduled_event(h, ScheduledEventId::new(id), false)
                .await?;
            if ev.creator_id != Some(me) {
                bail!("событие создано не этим ботом, отказываюсь удалять");
            }
            if !apply {
                println!("[сухой прогон] удалил бы «{}»", ev.name);
                return Ok(());
            }
            guild.delete_scheduled_event(h, ev.id).await?;
            println!("удалено: {}", ev.name);
        }
    }
    Ok(())
}

// ---------- AutoMod ----------

/// Описание примеров. Лимиты Discord на сервер: 6 keyword, по 1 spam / preset / mention-spam.
fn automod_examples(alert: ChannelId) -> Vec<(&'static str, Trigger, Vec<Action>)> {
    let block = |msg: &str| Action::BlockMessage {
        custom_message: Some(msg.chars().take(150).collect()),
    };
    vec![
        (
            "spam",
            Trigger::Spam,
            vec![
                block("Похоже на спам / Looks like spam"),
                Action::Alert(alert),
            ],
        ),
        (
            "mention-spam",
            Trigger::MentionSpam {
                mention_total_limit: 5,
            },
            vec![
                block("Слишком много упоминаний / Too many mentions"),
                Action::Alert(alert),
            ],
        ),
        (
            "preset",
            Trigger::KeywordPreset {
                presets: vec![KeywordPresetType::Profanity, KeywordPresetType::Slurs],
                allow_list: vec![],
            },
            vec![block("Давайте без ругани / Please keep it civil")],
        ),
        (
            // Подстановки: `*слово*` ловит вхождение, `слово*` начало, `*слово` конец.
            "keywords",
            Trigger::Keyword {
                strings: vec![
                    "*free nitro*".into(),
                    "*бесплатн* нитро*".into(),
                    "*безкоштовн* нітро*".into(),
                ],
                regex_patterns: vec![],
                allow_list: vec![],
            },
            // Только оповещение: блокировать или банить по словам без проверки глазами рискованно.
            vec![Action::Alert(alert)],
        ),
    ]
}

async fn automod(h: &Http, guild: GuildId, apply: bool, cmd: AutomodCmd) -> Result<()> {
    let existing = guild.automod_rules(h).await?;
    match cmd {
        AutomodCmd::List => {
            for r in &existing {
                println!(
                    "{} | {} | включено: {} | {:?}",
                    r.id, r.name, r.enabled, r.trigger
                );
            }
        }
        AutomodCmd::Setup {
            alert_channel,
            enable,
            exempt_roles,
        } => {
            ensure_in_guild(h, ChannelId::new(alert_channel), guild).await?;
            let names: HashSet<&str> = existing.iter().map(|r| r.name.as_str()).collect();
            for (key, trigger, actions) in automod_examples(ChannelId::new(alert_channel)) {
                let name = format!("{RULE_PREFIX}{key}");
                if names.contains(name.as_str()) {
                    println!("пропуск (уже есть): {name}");
                    continue;
                }
                if !apply {
                    println!("[сухой прогон] создал бы правило: {name}");
                    continue;
                }
                let b = EditAutoModRule::new()
                    .name(&name)
                    .event_type(EventType::MessageSend)
                    .trigger(trigger)
                    .actions(actions)
                    .enabled(enable)
                    .exempt_roles(exempt_roles.iter().copied().map(RoleId::new))
                    .audit_log_reason("server-tools example");
                // Идемпотентность: имя уникально по префиксу; повторный запуск ничего не дублирует.
                let r = guild
                    .create_automod_rule(h, b)
                    .await
                    .with_context(|| format!("правило {name}"))?;
                println!("создано: {} ({}), включено: {}", r.name, r.id, r.enabled);
            }
        }
    }
    Ok(())
}

// ---------- правила на трёх языках ----------

/// Три embed (по языку). Маркер в подвале последнего: по нему находим своё сообщение.
fn rules_embeds() -> Vec<CreateEmbed> {
    let n = i18n::ALL.len();
    i18n::ALL
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let e = CreateEmbed::new()
                .title(format!("{} {}", l.flag(), l.title()))
                .description(i18n::rules_text(*l));
            if i + 1 == n {
                e.footer(CreateEmbedFooter::new(MARKER_RULES))
            } else {
                e
            }
        })
        .collect()
}

async fn rules(h: &Http, channel: ChannelId, apply: bool) -> Result<()> {
    let me = h.get_current_user().await?.id;
    let recent = channel.messages(h, GetMessages::new().limit(50)).await?;
    let mine = recent.iter().find(|m| {
        m.author.id == me
            && m.embeds
                .last()
                .and_then(|e| e.footer.as_ref())
                .is_some_and(|f| f.text == MARKER_RULES)
    });
    if !apply {
        println!(
            "[сухой прогон] {} сообщение с правилами",
            if mine.is_some() {
                "обновил бы"
            } else {
                "создал бы"
            }
        );
        return Ok(());
    }
    match mine {
        Some(m) => {
            // Редактируем на месте: ссылки на сообщение живы, ничего не удаляется.
            let edit = EditMessage::new().embeds(rules_embeds());
            channel.edit_message(h, m.id, edit).await?;
            println!("обновлено: {}", m.id);
        }
        None => {
            let m = channel
                .send_message(
                    h,
                    CreateMessage::new()
                        .embeds(rules_embeds())
                        .allowed_mentions(CreateAllowedMentions::new()),
                )
                .await?;
            println!("опубликовано: {}", m.id);
        }
    }
    Ok(())
}

// ---------- массовое удаление ----------

async fn purge_cmd(
    h: &Http,
    channel: ChannelId,
    count: usize,
    author: Option<u64>,
    protect: Vec<u64>,
    apply: bool,
) -> Result<()> {
    let protected: HashSet<u64> = protect.into_iter().collect();
    purge::validate(channel.get(), count, &protected)?;

    // Ходим по истории назад страницами по 100, пока не наберём кандидатов или не упрёмся в «слишком старые».
    let now = Timestamp::now().unix_timestamp();
    let mut cands = Vec::new();
    let mut before: Option<MessageId> = None;
    loop {
        let mut q = GetMessages::new().limit(100);
        if let Some(b) = before {
            q = q.before(b);
        }
        let page = channel.messages(h, q).await?;
        let Some(last) = page.last() else { break };
        before = Some(last.id);
        let oldest_too_old = now - last.timestamp.unix_timestamp() > purge::MAX_AGE_SECS;
        cands.extend(page.iter().map(|m| purge::Candidate {
            id: m.id.get(),
            unix_ts: m.timestamp.unix_timestamp(),
            pinned: m.pinned,
            author: m.author.id.get(),
        }));
        let planned = purge::plan(&cands, now, count, author);
        if planned.ids.len() >= count || oldest_too_old || page.len() < 100 {
            break;
        }
    }
    let plan = purge::plan(&cands, now, count, author);
    println!(
        "к удалению: {} (пропущено: закреплённых {}, старше 13 дней {}, чужих {})",
        plan.ids.len(),
        plan.skipped_pinned,
        plan.skipped_old,
        plan.skipped_author
    );
    if !apply {
        println!("[сухой прогон] ничего не удалено; добавьте --apply");
        return Ok(());
    }
    for chunk in purge::chunks(&plan.ids) {
        let ids: Vec<MessageId> = chunk.into_iter().map(MessageId::new).collect();
        channel.delete_messages(h, &ids).await?;
        println!("удалено пачкой: {}", ids.len());
    }
    Ok(())
}

// ---------- шлюз ----------

struct Handler {
    welcome: Option<ChannelId>,
    guild: GuildId,
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, _: Context, r: Ready) {
        println!("подключён как {}", r.user.name);
    }
    async fn guild_scheduled_event_create(&self, _: Context, e: ScheduledEvent) {
        println!("событие создано: {} ({})", e.name, e.id);
    }
    async fn guild_scheduled_event_update(&self, _: Context, e: ScheduledEvent) {
        println!("событие изменено: {} → {:?}", e.name, e.status);
    }
    async fn guild_scheduled_event_delete(&self, _: Context, e: ScheduledEvent) {
        println!("событие удалено: {}", e.name);
    }
    async fn guild_scheduled_event_user_add(&self, _: Context, s: GuildScheduledEventUserAddEvent) {
        println!(
            "пользователь {} подписался на событие {}",
            s.user_id, s.scheduled_event_id
        );
    }
    async fn guild_scheduled_event_user_remove(
        &self,
        _: Context,
        s: GuildScheduledEventUserRemoveEvent,
    ) {
        println!(
            "пользователь {} отписался от события {}",
            s.user_id, s.scheduled_event_id
        );
    }
    async fn auto_moderation_action_execution(&self, _: Context, x: ActionExecution) {
        // Текст нарушения не печатаем целиком: там может быть чужое личное.
        println!(
            "AutoMod: правило {} сработало на пользователе {}",
            x.rule_id, x.user_id
        );
    }
    async fn guild_member_addition(&self, ctx: Context, m: Member) {
        let Some(ch) = self.welcome else { return };
        // pending: участник ещё не прошёл проверку правилами сервера, приветствуем после.
        if m.guild_id != self.guild || m.user.bot || m.pending {
            return;
        }
        let text = i18n::welcome_all(&m.user.mention().to_string());
        // Упоминаем только нового участника, массовых пингов быть не может.
        let msg = CreateMessage::new()
            .content(text)
            .allowed_mentions(CreateAllowedMentions::new().users(vec![m.user.id]));
        if let Err(e) = ch.send_message(&ctx.http, msg).await {
            // Ошибка приветствия не должна ронять бота.
            eprintln!("не удалось поприветствовать: {e}");
        }
    }
}

async fn listen(token: &str, guild: GuildId, welcome: Option<u64>) -> Result<()> {
    let mut intents = GatewayIntents::GUILDS
        | GatewayIntents::GUILD_SCHEDULED_EVENTS
        | GatewayIntents::AUTO_MODERATION_EXECUTION;
    if welcome.is_some() {
        // Привилегированный: включить на странице приложения в Developer Portal.
        intents |= GatewayIntents::GUILD_MEMBERS;
    }
    let mut client = Client::builder(token, intents)
        .event_handler(Handler {
            welcome: welcome.map(ChannelId::new),
            guild,
        })
        .await?;
    tokio::select! {
        r = client.start() => r?,
        _ = tokio::signal::ctrl_c() => { println!("останавливаюсь"); client.shard_manager.shutdown_all().await; }
    }
    Ok(())
}

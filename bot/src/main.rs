//! Main-бот: Удача (Claude Haiku), камень-ножницы-бумага, рейтинг, правила и приветствия (ru/uk/en), массовое удаление.
//! Архитектура и решения: docs/discord/ в репозитории HomeAssistant (ветка suvorov).

mod announce;
mod config;
mod db;
mod i18n;
mod purge;
mod rest;
mod rps;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use luck::game::{Game, PlayInput};
use luck::ledger::{Ledger, LedgerError};
use luck::prompt::Lang;
use luck::render::{Embed, leaderboard_embed, profile_embed, result_embed};
use luck::story::HaikuTeller;
use rest::{Rest, RestingTeller};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serenity::all::*;
use serenity::async_trait;

use announce::{Joiner, Poster, RulesAction, SendError};
use db::Store;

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

fn can(perms: Option<Permissions>, need: Permissions) -> bool {
    perms.is_some_and(|p| p.contains(need) || p.contains(Permissions::ADMINISTRATOR))
}

fn lang_of(locale: &str) -> Lang {
    Lang::from_discord(locale)
}

const KNOWN_COMMANDS: [&str; 6] = ["luck", "profile", "top", "rps", "rules", "purge"];

fn commands() -> Vec<CreateCommand> {
    vec![
        CreateCommand::new("luck").description("Испытать удачу"),
        CreateCommand::new("profile").description("Профиль игрока").add_option(CreateCommandOption::new(
            CommandOptionType::User,
            "user",
            "Чей профиль (по умолчанию твой)",
        )),
        CreateCommand::new("top").description("Рейтинг по очкам"),
        CreateCommand::new("rps").description("Камень-ножницы-бумага против бота").add_option(
            CreateCommandOption::new(CommandOptionType::Integer, "stake", "Ставка очками (0 = без ставки)")
                .min_int_value(0)
                .max_int_value(rps::MAX_STAKE),
        ),
        CreateCommand::new("rules")
            .description("Опубликовать или обновить правила (ru/uk/en)")
            .default_member_permissions(Permissions::MANAGE_GUILD)
            .add_option(CreateCommandOption::new(CommandOptionType::Channel, "channel", "Канал (по умолчанию из настроек)")),
        CreateCommand::new("purge")
            .description("Удалить последние сообщения в этом канале")
            .default_member_permissions(Permissions::MANAGE_MESSAGES)
            .add_option(
                CreateCommandOption::new(CommandOptionType::Integer, "count", "Сколько (2..1000)")
                    .required(true)
                    .min_int_value(2)
                    .max_int_value(purge::HARD_LIMIT as u64),
            )
            .add_option(CreateCommandOption::new(CommandOptionType::User, "author", "Только сообщения этого участника")),
    ]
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
                        .content("Эта команда устарела. Новые: /luck, /profile, /top, /rps."),
                ),
            )
            .await?;
            return Ok(());
        }
        let ephemeral = matches!(cmd.data.name.as_str(), "rules" | "purge");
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
                let input = PlayInput { user_id: me, interaction_id: cmd.id.to_string(), lang: lang_of(&cmd.locale), now: now() };
                let mut rng = StdRng::from_os_rng();
                if self.rest.is_resting(now()) {
                    let text = rest::tired_message(input.lang, &mut rng);
                    return reply(EditInteractionResponse::new().content(text)).await.map_err(Into::into);
                }
                match self.game.play(input, &mut rng).await {
                    Ok(r) => reply(EditInteractionResponse::new().embed(to_embed(&result_embed(&r, &mention)))).await?,
                    Err(LedgerError::Cooldown(s)) => {
                        reply(EditInteractionResponse::new().content(format!("⏳ Подожди ещё {s} с."))).await?
                    }
                }
            }
            "profile" => {
                let target = cmd
                    .data
                    .options()
                    .iter()
                    .find_map(|o| match o.value {
                        ResolvedValue::User(u, _) if o.name == "user" => Some(u.id.get()),
                        _ => None,
                    })
                    .unwrap_or(me);
                let p = self.store.profile(target);
                let e = profile_embed(&p, &format!("<@{target}>"));
                reply(EditInteractionResponse::new().embed(to_embed(&e)).allowed_mentions(CreateAllowedMentions::new())).await?;
            }
            "top" => {
                let top: Vec<_> = self.store.top(10).into_iter().map(|p| (p.clone(), format!("<@{}>", p.user_id))).collect();
                if top.is_empty() {
                    reply(EditInteractionResponse::new().content("Пока никто не играл. Начни с /luck!")).await?;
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
                    reply(EditInteractionResponse::new().content("Ставка больше твоего баланса.")).await?;
                } else {
                    let buttons = [rps::Hand::Rock, rps::Hand::Paper, rps::Hand::Scissors]
                        .map(|h| CreateButton::new(format!("rps:{me}:{stake}:{}", h.id())).label(h.emoji()).style(ButtonStyle::Primary));
                    reply(
                        EditInteractionResponse::new()
                            .content(format!("{mention}, выбирай. Ставка: **{stake}**"))
                            .components(vec![CreateActionRow::Buttons(buttons.to_vec())])
                            .allowed_mentions(CreateAllowedMentions::new()),
                    )
                    .await?;
                }
            }
            "rules" => {
                if !can(cmd.member.as_ref().and_then(|m| m.permissions), Permissions::MANAGE_GUILD) {
                    return reply(EditInteractionResponse::new().content("Нужно право «Управление сервером».")).await.map_err(Into::into);
                }
                let chosen = cmd.data.options().iter().find_map(|o| match o.value {
                    ResolvedValue::Channel(c) if o.name == "channel" => Some(c.id.get()),
                    _ => None,
                });
                let Some(channel) = chosen.or(self.rules_channel) else {
                    return reply(EditInteractionResponse::new().content("Укажи канал или задай rules_channel_id в настройках.")).await.map_err(Into::into);
                };
                let text = match announce::publish_rules(&Discord(ctx.http.clone()), &self.store, self.guild.get(), channel).await {
                    Ok(RulesAction::Created(_)) => "Правила опубликованы.".to_owned(),
                    Ok(RulesAction::Updated(_)) => "Правила обновлены (то же сообщение).".to_owned(),
                    Ok(RulesAction::Unchanged(_)) => "Правила уже актуальны, ничего не менял.".to_owned(),
                    Err(e) => format!("Не получилось: {e:?}. Проверь права бота в канале."),
                };
                reply(EditInteractionResponse::new().content(text)).await?;
            }
            "purge" => {
                if !can(cmd.member.as_ref().and_then(|m| m.permissions), Permissions::MANAGE_MESSAGES) {
                    return reply(EditInteractionResponse::new().content("Нужно право «Управление сообщениями».")).await.map_err(Into::into);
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
                    return reply(EditInteractionResponse::new().content(format!("Нельзя: {e}"))).await.map_err(Into::into);
                }
                let plan = self.plan_purge(ctx, channel, count, author).await?;
                let summary = format!(
                    "К удалению: **{}** (пропущено: закреплённых {}, старше 13 дней {}, чужих {}). Это необратимо.",
                    plan.ids.len(),
                    plan.skipped_pinned,
                    plan.skipped_old,
                    plan.skipped_author
                );
                if plan.ids.len() < 2 {
                    reply(EditInteractionResponse::new().content(format!("{summary}\nУдалять нечего."))).await?;
                } else {
                    let id = format!("purge:{me}:{}:{count}:{}", channel.get(), author.unwrap_or(0));
                    reply(
                        EditInteractionResponse::new()
                            .content(summary)
                            .components(vec![CreateActionRow::Buttons(vec![
                                CreateButton::new(id).label("Удалить").style(ButtonStyle::Danger),
                            ])]),
                    )
                    .await?;
                }
            }
            _ => {}
        }
        Ok(())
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

    async fn component(&self, ctx: &Context, c: &ComponentInteraction) -> Result<()> {
        let parts: Vec<&str> = c.data.custom_id.split(':').collect();
        c.create_response(&ctx.http, CreateInteractionResponse::Acknowledge).await?;
        match parts.as_slice() {
            ["rps", owner, stake, hand] => {
                let (Ok(owner), Ok(stake), Some(hand)) = (owner.parse::<u64>(), stake.parse::<u64>(), rps::Hand::parse(hand)) else {
                    return Ok(());
                };
                if c.user.id.get() != owner {
                    c.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().ephemeral(true).content("Это не твоя партия.")).await?;
                    return Ok(());
                }
                // Одна партия на сообщение: второй клик (даже одновременный) отсекается атомарно.
                if !self.store.claim(&format!("rps:{}", c.message.id), now()) {
                    return Ok(());
                }
                let bot = rps::Hand::random(&mut StdRng::from_os_rng());
                let verdict = rps::judge(hand, bot);
                let text = match self.store.settle_bet(owner, &c.id.to_string(), stake.min(rps::MAX_STAKE), verdict, now()) {
                    None => "Ставка больше баланса, партия отменена.".to_owned(),
                    Some((delta, points)) => {
                        let result = match verdict {
                            Some(true) => format!("Победа! +{delta}"),
                            Some(false) => format!("Проигрыш. {delta}"),
                            None => "Ничья.".to_owned(),
                        };
                        format!("<@{owner}> {} против {} — {result} (баланс {points})", hand.emoji(), bot.emoji())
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
                c.edit_response(&ctx.http, EditInteractionResponse::new().content(format!("Удалено: {deleted}.")).components(vec![])).await?;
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
        if let Err(e) = self.guild.set_commands(&ctx.http, commands()).await {
            tracing::error!("регистрация команд: {e}");
        }
        // Старый бот регистрировал глобальные команды этого же приложения: убираем, они больше никем не обрабатываются.
        match Command::set_global_commands(&ctx.http, vec![]).await {
            Ok(_) => tracing::info!("глобальные команды очищены"),
            Err(e) => tracing::error!("очистка глобальных команд: {e}"),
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
    // Минимум интентов: сообщения не читаем. GUILD_MEMBERS привилегированный (нужен для приветствий).
    let mut intents = GatewayIntents::GUILDS;
    if cfg.welcome_channel.is_some() {
        intents |= GatewayIntents::GUILD_MEMBERS;
    }
    let handler = Handler { store, game, rest, guild: GuildId::new(cfg.guild), welcome_channel: cfg.welcome_channel, rules_channel: cfg.rules_channel };
    let mut client = Client::builder(&cfg.token, intents).event_handler(handler).await?;
    let shard = client.shard_manager.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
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
        assert_eq!(names.len(), KNOWN_COMMANDS.len());
        assert!(names.iter().all(|n| KNOWN_COMMANDS.contains(&n.as_str())));
    }
}

//! Пример моста Discord ↔ Home Assistant. Запуск и настройки: README.md рядом.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use ha_bridge::config::Config;
use ha_bridge::contract::{self, HaSummary, SceneAck, SceneRequest, Topics, VoicePayload, SCHEMA};
use ha_bridge::now_secs;
use ha_bridge::policy::{CommandPolicy, EventGate, Verdict};
use ha_bridge::render::{clean, render_event};
use ha_bridge::stats::{discovery, Stats};
use ha_bridge::voice::{VoiceChange, VoiceTracker};
use rumqttc::{AsyncClient, Event, EventLoop, LastWill, MqttOptions, Packet, QoS};
use serenity::all::*;
use serenity::async_trait;
use tokio::sync::oneshot;
use tracing::{info, warn};

struct Bridge {
    cfg: Config,
    topics: Topics,
    mqtt: AsyncClient,
    stats: Stats,
    started: Instant,
    seq: AtomicU64,
    summary: Mutex<Option<HaSummary>>,
    pending: Mutex<HashMap<String, oneshot::Sender<SceneAck>>>,
    policy: Mutex<CommandPolicy>,
    gate: Mutex<EventGate>,
    tracker: Mutex<VoiceTracker>,
}

impl Bridge {
    async fn publish_json<T: serde::Serialize>(&self, topic: String, retain: bool, v: &T) {
        match serde_json::to_vec(v) {
            // try_publish: не зависаем, если брокер недоступен и очередь полна; следующий круг повторит.
            Ok(bytes) => {
                if let Err(e) =
                    self.mqtt
                        .try_publish(topic.clone(), QoS::AtLeastOnce, retain, bytes)
                {
                    warn!(%topic, error = %e, "MQTT-публикация пропущена");
                }
            }
            Err(e) => warn!(%topic, error = %e, "не удалось собрать JSON"),
        }
    }

    async fn publish_voice(&self, c: &VoiceChange) {
        let p = VoicePayload {
            v: SCHEMA,
            occupied: c.occupied,
            count: c.count,
            ts: now_secs(),
        };
        self.publish_json(self.topics.voice(&c.slug), true, &p)
            .await;
    }

    async fn publish_stats(&self) {
        let users = self.tracker.lock().unwrap().total();
        let snap = self.stats.snapshot(self.started.elapsed().as_secs(), users);
        self.publish_json(self.topics.bot_stats(), true, &snap)
            .await;
    }

    /// После (пере)подключения: подписки, статус, автообнаружение, текущие значения.
    async fn on_connect(&self) {
        for t in self.topics.subscriptions() {
            if let Err(e) = self.mqtt.subscribe(t.clone(), QoS::AtLeastOnce).await {
                warn!(topic = %t, error = %e, "подписка не удалась");
            }
        }
        let _ = self
            .mqtt
            .publish(self.topics.status(), QoS::AtLeastOnce, true, "online")
            .await;
        let mut slugs: Vec<_> = self.cfg.voice_channels.values().cloned().collect();
        slugs.sort();
        let voice: Vec<_> = slugs
            .into_iter()
            .map(|s| {
                let t = self.topics.voice(&s);
                (s, t)
            })
            .collect();
        for (topic, payload) in discovery(
            &self.cfg.topic_prefix,
            &self.topics.status(),
            &self.topics.bot_stats(),
            &voice,
        ) {
            self.publish_json(topic, true, &payload).await;
        }
        let current = self.tracker.lock().unwrap().published_all();
        for c in &current {
            self.publish_voice(c).await;
        }
        self.publish_stats().await;
    }

    async fn on_ha_event(&self, http: &Http, payload: &[u8], retained: bool) {
        // Retained-событие это повтор старого, а не новость: HA не должен их так слать, а если слал, не публикуем.
        if retained {
            self.stats.events_dropped.fetch_add(1, Relaxed);
            return;
        }
        let ev = match contract::parse_event(payload) {
            Ok(e) => e,
            Err(e) => {
                self.stats.events_invalid.fetch_add(1, Relaxed);
                warn!(error = ?e, "событие HA отклонено");
                return;
            }
        };
        let key = ev.key.clone().unwrap_or_else(|| ev.kind.clone());
        let critical = ev.severity == contract::Severity::Crit;
        let verdict = self.gate.lock().unwrap().check(&key, critical, now_secs());
        if verdict != Verdict::Post {
            self.stats.events_dropped.fetch_add(1, Relaxed);
            return;
        }
        let r = render_event(&ev);
        let msg = CreateMessage::new()
            .embed(
                CreateEmbed::new()
                    .title(r.title)
                    .description(r.description)
                    .colour(r.color),
            )
            // Пустой allowed_mentions: даже если фильтр текста подведёт, @everyone и роли никого не пингуют.
            .allowed_mentions(CreateAllowedMentions::new());
        match ChannelId::new(self.cfg.events_channel)
            .send_message(http, msg)
            .await
        {
            Ok(_) => {
                self.stats.events_posted.fetch_add(1, Relaxed);
            }
            Err(e) => warn!(error = %e, "не отправил событие в Discord"),
        }
    }

    fn on_ack(&self, payload: &[u8]) {
        match contract::parse_ack(payload) {
            Ok(ack) => {
                if let Some(tx) = self.pending.lock().unwrap().remove(&ack.id) {
                    let _ = tx.send(ack);
                }
            }
            Err(e) => warn!(error = ?e, "ответ HA отклонён"),
        }
    }

    fn on_summary(&self, payload: &[u8]) {
        match contract::parse_summary(payload) {
            Ok(s) => *self.summary.lock().unwrap() = Some(s),
            Err(e) => warn!(error = ?e, "сводка HA отклонена"),
        }
    }

    fn new_request_id(&self) -> String {
        format!("{:x}-{:x}", now_secs(), self.seq.fetch_add(1, Relaxed))
    }
}

async fn mqtt_loop(b: Arc<Bridge>, mut el: EventLoop, http: Arc<Http>) {
    let t_event = b.topics.ha_event();
    let t_summary = b.topics.ha_summary();
    let t_ack = b.topics.cmd_ack();
    loop {
        match el.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                info!("MQTT подключён");
                let b2 = b.clone();
                tokio::spawn(async move { b2.on_connect().await });
            }
            Ok(Event::Incoming(Packet::Publish(p))) => {
                // Тяжёлое (Discord) уводим в задачу, чтобы не останавливать опрос MQTT.
                let (b2, h2) = (b.clone(), http.clone());
                if p.topic == t_event {
                    tokio::spawn(async move { b2.on_ha_event(&h2, &p.payload, p.retain).await });
                } else if p.topic == t_summary {
                    b.on_summary(&p.payload);
                } else if p.topic == t_ack {
                    b.on_ack(&p.payload);
                }
            }
            Ok(_) => {}
            Err(e) => {
                b.stats.mqtt_reconnects.fetch_add(1, Relaxed);
                warn!(error = %e, "MQTT недоступен, повтор через 5 с");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

async fn periodic(b: Arc<Bridge>) {
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    let mut n = 0u32;
    loop {
        tick.tick().await;
        let changes = b.tracker.lock().unwrap().tick(now_secs());
        for c in &changes {
            b.publish_voice(c).await;
        }
        n += 1;
        if n.is_multiple_of(12) {
            b.publish_stats().await;
        }
    }
}

struct Handler(Arc<Bridge>);

fn home_command(with_scene: bool) -> CreateCommand {
    let mut c = CreateCommand::new("home")
        .description("Дом из Discord")
        .add_option(CreateCommandOption::new(
            CommandOptionType::SubCommand,
            "status",
            "Сводка дома",
        ));
    if with_scene {
        c = c.add_option(
            CreateCommandOption::new(
                CommandOptionType::SubCommand,
                "scene",
                "Запросить сцену (решает Home Assistant)",
            )
            .add_sub_option(
                CreateCommandOption::new(CommandOptionType::String, "name", "Имя сцены")
                    .required(true),
            ),
        );
    }
    c
}

impl Handler {
    async fn status(&self, ctx: &Context, cmd: &CommandInteraction) {
        let b = &self.0;
        // Сводка дома (кто дома, что включено) не для всего сервера: те же списки людей и ролей, что у сцен.
        let roles: Vec<u64> = cmd
            .member
            .as_ref()
            .map(|m| m.roles.iter().map(|r| r.get()).collect())
            .unwrap_or_default();
        if !b.policy.lock().unwrap().may_view(cmd.user.id.get(), &roles) {
            let msg = CreateInteractionResponseMessage::new()
                .content("Эта команда вам недоступна.")
                .ephemeral(true);
            let _ = cmd
                .create_response(&ctx.http, CreateInteractionResponse::Message(msg))
                .await;
            return;
        }
        let mut lines: Vec<String> = match b.summary.lock().unwrap().as_ref() {
            Some(s) => s
                .items
                .iter()
                .take(15)
                .map(|i| format!("**{}**: {}", clean(&i.label, 60), clean(&i.value, 100)))
                .collect(),
            None => vec!["Сводка от Home Assistant ещё не пришла.".into()],
        };
        lines.push(format!(
            "В голосе сейчас: {}",
            b.tracker.lock().unwrap().total()
        ));
        let msg = CreateInteractionResponseMessage::new()
            .embed(
                CreateEmbed::new()
                    .title("🏠 Дом")
                    .description(lines.join("\n")),
            )
            .ephemeral(true);
        if let Err(e) = cmd
            .create_response(&ctx.http, CreateInteractionResponse::Message(msg))
            .await
        {
            warn!(error = %e, "ответ на /home status не ушёл");
        }
    }

    async fn scene(&self, ctx: &Context, cmd: &CommandInteraction, scene: &str) {
        let b = &self.0;
        // 3 секунды на первый ответ: сразу откладываем, дальше есть 15 минут.
        if cmd.defer_ephemeral(&ctx.http).await.is_err() {
            return;
        }
        b.stats.commands.fetch_add(1, Relaxed);
        let roles: Vec<u64> = cmd
            .member
            .as_ref()
            .map(|m| m.roles.iter().map(|r| r.get()).collect())
            .unwrap_or_default();
        let verdict = b
            .policy
            .lock()
            .unwrap()
            .check(cmd.user.id.get(), &roles, scene, now_secs());
        let text = match verdict {
            Err(d) => {
                b.stats.commands_denied.fetch_add(1, Relaxed);
                d.message()
            }
            Ok(()) => {
                let id = b.new_request_id();
                let (tx, rx) = oneshot::channel();
                b.pending.lock().unwrap().insert(id.clone(), tx);
                let req = SceneRequest {
                    v: SCHEMA,
                    id: id.clone(),
                    scene: scene.into(),
                    requested_by: cmd.user.id.get().to_string(),
                    ts: now_secs(),
                };
                // Не retained: после перезапуска брокера или HA старая команда не должна выполниться.
                b.publish_json(b.topics.cmd_scene(), false, &req).await;
                match tokio::time::timeout(Duration::from_secs(10), rx).await {
                    Ok(Ok(ack)) if ack.ok => format!(
                        "✅ {}",
                        clean(ack.message.as_deref().unwrap_or("Готово"), 200)
                    ),
                    Ok(Ok(ack)) => format!(
                        "❌ {}",
                        clean(
                            ack.message.as_deref().unwrap_or("Home Assistant отказал"),
                            200
                        )
                    ),
                    _ => {
                        b.pending.lock().unwrap().remove(&id);
                        "⏳ Home Assistant не ответил за 10 секунд. Сцена могла не включиться."
                            .into()
                    }
                }
            }
        };
        if let Err(e) = cmd
            .edit_response(&ctx.http, EditInteractionResponse::new().content(text))
            .await
        {
            warn!(error = %e, "не отредактировал ответ");
        }
    }
}

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        info!(user = %ready.user.name, "Discord подключён");
        let cmds = vec![home_command(self.0.cfg.commands_enabled)];
        // Команды для одного сервера: быстро обновляются, глобальные кэшируются до часа.
        if let Err(e) = GuildId::new(self.0.cfg.guild_id)
            .set_commands(&ctx.http, cmds)
            .await
        {
            warn!(error = %e, "не зарегистрировал команды");
        }
    }

    async fn guild_create(&self, _ctx: Context, guild: Guild, _is_new: Option<bool>) {
        if guild.id.get() != self.0.cfg.guild_id {
            return;
        }
        let states = guild.voice_states.values().filter_map(|v| {
            let bot = v.member.as_ref().is_some_and(|m| m.user.bot);
            (!bot)
                .then(|| v.channel_id.map(|c| (v.user_id.get(), c.get())))
                .flatten()
        });
        self.0.tracker.lock().unwrap().seed(states);
    }

    async fn voice_state_update(&self, _ctx: Context, _old: Option<VoiceState>, new: VoiceState) {
        let b = &self.0;
        if new.guild_id.map(|g| g.get()) != Some(b.cfg.guild_id)
            || new.member.as_ref().is_some_and(|m| m.user.bot)
        {
            return;
        }
        let (user, channel) = (new.user_id.get(), new.channel_id.map(|c| c.get()));
        let mut t = b.tracker.lock().unwrap();
        let before = t.channel_of(user);
        t.apply(user, channel);
        if let Some(c) = channel {
            if before != Some(c) && b.cfg.voice_channels.contains_key(&c) {
                b.stats.voice_joins.fetch_add(1, Relaxed);
            }
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let Interaction::Command(cmd) = interaction else {
            return;
        };
        if cmd.data.name != "home" || cmd.guild_id.map(|g| g.get()) != Some(self.0.cfg.guild_id) {
            return;
        }
        let opts = cmd.data.options();
        match opts.first() {
            Some(ResolvedOption { name: "status", .. }) => self.status(&ctx, &cmd).await,
            Some(ResolvedOption {
                name: "scene",
                value: ResolvedValue::SubCommand(sub),
                ..
            }) => {
                let name = sub.iter().find_map(|o| match (o.name, &o.value) {
                    ("name", ResolvedValue::String(s)) => Some(*s),
                    _ => None,
                });
                match name {
                    Some(n) => self.scene(&ctx, &cmd, n).await,
                    None => {
                        let _ = cmd.defer_ephemeral(&ctx.http).await;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Ctrl-C или SIGTERM (так останавливают systemd и Docker).
async fn wait_for_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cfg = Config::from_env()
        .map_err(anyhow::Error::msg)
        .context("настройки")?;
    info!(?cfg, "настройки загружены");
    let topics = Topics::new(&cfg.topic_prefix);

    let mut opts = MqttOptions::new(
        format!("{}-bridge", cfg.topic_prefix),
        cfg.mqtt_host.clone(),
        cfg.mqtt_port,
    );
    opts.set_keep_alive(Duration::from_secs(30));
    opts.set_last_will(LastWill::new(
        topics.status(),
        "offline",
        QoS::AtLeastOnce,
        true,
    ));
    if let (Some(u), Some(p)) = (&cfg.mqtt_user, &cfg.mqtt_pass) {
        opts.set_credentials(u.clone(), p.clone());
    }
    let (mqtt, eventloop) = AsyncClient::new(opts, 64);

    let bridge = Arc::new(Bridge {
        policy: Mutex::new(CommandPolicy::new(
            cfg.commands_enabled,
            cfg.allowed_scenes.clone(),
            cfg.allowed_users.clone(),
            cfg.allowed_roles.clone(),
            cfg.cooldown_secs,
        )),
        gate: Mutex::new(EventGate::new(30, 20)),
        tracker: Mutex::new(VoiceTracker::new(
            cfg.voice_channels.clone(),
            cfg.voice_grace_secs,
        )),
        topics,
        mqtt,
        cfg: cfg.clone(),
        stats: Stats::default(),
        started: Instant::now(),
        seq: AtomicU64::new(0),
        summary: Mutex::new(None),
        pending: Mutex::new(HashMap::new()),
    });

    // Только непривилегированные интенты: голосовые состояния и сам сервер. Содержимое сообщений и участники не нужны.
    let intents = GatewayIntents::GUILDS | GatewayIntents::GUILD_VOICE_STATES;
    let mut client = Client::builder(&cfg.discord_token, intents)
        .event_handler(Handler(bridge.clone()))
        .await
        .context("клиент Discord")?;

    tokio::spawn(mqtt_loop(bridge.clone(), eventloop, client.http.clone()));
    tokio::spawn(periodic(bridge.clone()));

    let shutdown = client.shard_manager.clone();
    let b = bridge.clone();
    tokio::spawn(async move {
        wait_for_stop().await;
        // Чистое отключение: LWT при корректном выходе не сработает, поэтому пишем offline сами.
        let _ = b
            .mqtt
            .publish(b.topics.status(), QoS::AtLeastOnce, true, "offline")
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        shutdown.shutdown_all().await;
    });

    client.start().await.context("шлюз Discord")?;
    Ok(())
}

//! Сборка всего вместе: REST, шарды шлюза, диспетчер взаимодействий, корректная остановка.
use crate::commands;
use crate::error::Result;
use crate::gateway::{self, GatewayConfig, GatewayEvent, GatewayHandle, IdentifyGate};
use crate::intents::Intents;
use crate::interactions::{Dispatcher, Router, RouterOptions};
use crate::model::{Id, Interaction};
use crate::rest::Rest;
use crate::token::Token;
use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{error, info, warn};

/// Событие шлюза, не относящееся к взаимодействиям (для будущих модулей: голос, участники, сообщения).
pub struct BotEvent {
    pub shard: u32,
    pub name: String,
    pub data: Value,
    pub rest: Rest,
    pub shards: Arc<Vec<GatewayHandle>>,
}

type EventHook = Arc<dyn Fn(BotEvent) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

struct CommandSync {
    defs: Value,
    guild: Option<Id>,
    state_file: PathBuf,
}

pub struct BotBuilder {
    token: Token,
    intents: Intents,
    router: Router,
    opts: RouterOptions,
    commands: Option<CommandSync>,
    hook: Option<EventHook>,
    rest: Option<Rest>,
    gateway_url: Option<String>,
    identify_spacing: Duration,
}

impl BotBuilder {
    /// По умолчанию только `GUILDS`. Всё остальное просим явно.
    pub fn intents(mut self, i: Intents) -> Self {
        self.intents = i;
        self
    }

    pub fn router(mut self, r: Router) -> Self {
        self.router = r;
        self
    }

    pub fn options(mut self, o: RouterOptions) -> Self {
        self.opts = o;
        self
    }

    /// Зарегистрировать команды при первом READY, если описание изменилось с прошлого раза.
    pub fn sync_commands(mut self, defs: Value, guild: Option<Id>, state_file: impl Into<PathBuf>) -> Self {
        self.commands = Some(CommandSync { defs, guild, state_file: state_file.into() });
        self
    }

    /// Хук для остальных событий шлюза. Каждый вызов в своей задаче: паника хука не страшна.
    pub fn on_event<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(BotEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.hook = Some(Arc::new(move |e| Box::pin(f(e))));
        self
    }

    /// Свой REST (для тестов) и адрес шлюза (минуя `GET /gateway/bot`).
    pub fn rest(mut self, rest: Rest) -> Self {
        self.rest = Some(rest);
        self
    }

    pub fn gateway_url(mut self, url: impl Into<String>) -> Self {
        self.gateway_url = Some(url.into());
        self
    }

    pub fn identify_spacing(mut self, d: Duration) -> Self {
        self.identify_spacing = d;
        self
    }

    pub fn build(self) -> Result<Bot> {
        if self.intents.has_privileged() {
            warn!("запрошены привилегированные интенты: они должны быть включены в Developer Portal");
        }
        let rest = match &self.rest {
            Some(r) => r.clone(),
            None => Rest::new(self.token.clone())?,
        };
        Ok(Bot { b: self, rest })
    }
}

pub struct Bot {
    b: BotBuilder,
    rest: Rest,
}

impl Bot {
    pub fn builder(token: Token) -> BotBuilder {
        BotBuilder {
            token,
            intents: Intents::minimal(),
            router: Router::new(),
            opts: RouterOptions::default(),
            commands: None,
            hook: None,
            rest: None,
            gateway_url: None,
            identify_spacing: Duration::from_secs(5),
        }
    }

    pub fn rest(&self) -> &Rest {
        &self.rest
    }

    /// Работает, пока не придёт SIGINT/SIGTERM или фатальная ошибка шлюза (тогда `Err`).
    pub async fn run(self) -> Result<()> {
        let Bot { b, rest } = self;
        let (url, shards, concurrency) = match &b.gateway_url {
            Some(u) => (u.clone(), 1, 1),
            None => {
                let g = rest.gateway_bot().await?;
                info!(shards = g.shards, remaining = g.session_start_limit.remaining, total = g.session_start_limit.total, "GET /gateway/bot");
                if g.session_start_limit.remaining < 10 {
                    warn!(reset_after_s = g.session_start_limit.reset_after, "осталось мало запусков сессий (Identify) на сутки");
                }
                (g.url, g.shards.max(1), g.session_start_limit.max_concurrency)
            }
        };
        let gate = IdentifyGate::new(concurrency, b.identify_spacing);
        let (tx, mut rx) = mpsc::channel(512);
        let mut handles = Vec::new();
        for i in 0..shards {
            let mut cfg = GatewayConfig::new(b.token.clone(), b.intents);
            cfg.shard = (i, shards);
            cfg.url = url.clone();
            cfg.identify_gate = gate.clone();
            handles.push(gateway::spawn(cfg, tx.clone()));
        }
        drop(tx);
        let handles = Arc::new(handles);
        let dispatcher = Dispatcher::new(b.router, rest.clone(), b.opts);
        let mut commands = b.commands;
        let hook = b.hook;

        let mut stop = Box::pin(shutdown_signal());
        let result = loop {
            tokio::select! {
                _ = &mut stop => { info!("получен сигнал остановки"); break Ok(()); }
                ev = rx.recv() => {
                    let Some((shard, ev)) = ev else { break Ok(()); };
                    match ev {
                        GatewayEvent::Ready(r) => {
                            info!(shard, user = %r.user.username, "бот в сети");
                            if let Some(c) = commands.take() {
                                let rest = rest.clone();
                                let app = r.application.id;
                                tokio::spawn(async move {
                                    if let Err(e) = commands::sync(&rest, app, c.guild, &c.defs, &c.state_file).await {
                                        error!(error = %e, "не удалось зарегистрировать команды");
                                    }
                                });
                            }
                        }
                        GatewayEvent::Resumed => {}
                        GatewayEvent::Disconnected { code, resumable } => warn!(shard, ?code, resumable, "шлюз отключился"),
                        GatewayEvent::Fatal(e) => break Err(e),
                        GatewayEvent::Dispatch { name, data } => {
                            if name == "INTERACTION_CREATE" {
                                match serde_json::from_value::<Interaction>(data) {
                                    Ok(i) => { dispatcher.dispatch(i); }
                                    Err(e) => error!(error = %e, "не разобрал INTERACTION_CREATE"),
                                }
                            } else if let Some(h) = &hook {
                                let fut = h(BotEvent { shard, name, data, rest: rest.clone(), shards: handles.clone() });
                                tokio::spawn(fut);
                            }
                        }
                    }
                }
            }
        };
        for h in handles.iter() {
            h.shutdown();
        }
        // Дать закрывающим кадрам уйти.
        tokio::time::sleep(Duration::from_millis(200)).await;
        result
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}


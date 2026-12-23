//! Взаимодействия: ответ в течение 3 секунд, изоляция ошибок и паник, маршрутизация.
//!
//! Гарантии:
//! * хендлер работает в своей задаче: паника или ошибка команды не трогает остальные и процесс;
//! * если хендлер за `auto_defer_after` (2 с) ничего не ответил, ядро само отвечает «думаю…»
//!   (отложенный ответ), потому что у Discord на первый ответ ровно 3 секунды;
//! * при ошибке/панике/таймауте пользователь получает обезличенное сообщение с кодом, в лог идёт
//!   причина (без токена взаимодействия);
//! * число одновременных хендлеров ограничено.
use crate::error::{BoxError, Error, Result};
use crate::model::{Id, Interaction, InteractionKind};
use crate::rest::Rest;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore};
use tracing::{error, warn};

pub type HandlerResult = std::result::Result<(), BoxError>;
type BoxFuture = Pin<Box<dyn Future<Output = HandlerResult> + Send + 'static>>;

/// Сообщение (ответ на взаимодействие или обычное).
#[derive(Debug, Clone, Default)]
pub struct Message {
    pub content: Option<String>,
    pub embeds: Vec<Value>,
    pub components: Vec<Value>,
    pub ephemeral: bool,
}

impl Message {
    pub fn text(s: impl Into<String>) -> Self {
        Self { content: Some(s.into()), ..Default::default() }
    }

    pub fn ephemeral(mut self) -> Self {
        self.ephemeral = true;
        self
    }

    pub fn embed(mut self, e: Value) -> Self {
        self.embeds.push(e);
        self
    }

    pub fn component_row(mut self, row: Value) -> Self {
        self.components.push(row);
        self
    }

    pub(crate) fn to_json(&self) -> Result<Value> {
        if self.content.as_deref().is_some_and(|c| c.chars().count() > 2000) {
            return Err(Error::Invalid("content длиннее 2000 символов".into()));
        }
        let mut v = json!({
            // Упоминания из пользовательского текста не пингуют никого: включать осознанно.
            "allowed_mentions": {"parse": []},
        });
        if let Some(c) = &self.content {
            v["content"] = json!(c);
        }
        if !self.embeds.is_empty() {
            v["embeds"] = json!(self.embeds);
        }
        if !self.components.is_empty() {
            v["components"] = json!(self.components);
        }
        if self.ephemeral {
            v["flags"] = json!(64);
        }
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Unanswered,
    Deferred,
    Replied,
}

/// Ответ на одно взаимодействие. Все вызовы согласованы замком: автоотложка и хендлер не ответят дважды.
pub struct Responder {
    rest: Rest,
    id: Id,
    app: Id,
    token: String,
    phase: Mutex<Phase>,
}

impl Responder {
    fn new(rest: Rest, i: &Interaction) -> Self {
        Self { rest, id: i.id, app: i.application_id, token: i.token.0.clone(), phase: Mutex::new(Phase::Unanswered) }
    }

    /// Отложить ответ («бот думает…»). Нужен, если команда дольше пары секунд. Повторный вызов ничего не делает.
    /// `ephemeral` здесь решает видимость итогового ответа, потом поменять нельзя.
    pub async fn defer(&self, ephemeral: bool) -> Result<()> {
        let mut p = self.phase.lock().await;
        if *p != Phase::Unanswered {
            return Ok(());
        }
        let data = ephemeral.then(|| json!({"flags": 64}));
        self.rest.interaction_callback(self.id, &self.token, 5, data).await?;
        *p = Phase::Deferred;
        Ok(())
    }

    /// Ответить: первый раз — ответ, после отложки — правка «думаю…», дальше — новые сообщения.
    pub async fn reply(&self, msg: Message) -> Result<()> {
        let body = msg.to_json()?;
        let mut p = self.phase.lock().await;
        match *p {
            Phase::Unanswered => {
                self.rest.interaction_callback(self.id, &self.token, 4, Some(body)).await?;
            }
            Phase::Deferred => {
                // Видимость (флаг ephemeral) задана при defer, в PATCH флаги не меняются.
                let mut b = body;
                if let Some(o) = b.as_object_mut() {
                    o.remove("flags");
                }
                self.rest.edit_original_response(self.app, &self.token, &b).await?;
            }
            Phase::Replied => {
                self.rest.create_followup(self.app, &self.token, &body).await?;
            }
        }
        *p = Phase::Replied;
        Ok(())
    }

    /// Любой тип ответа (7 — обновить сообщение компонента, 8 — автодополнение, 9 — модальное окно).
    pub async fn raw(&self, kind: u8, data: Option<Value>) -> Result<()> {
        let mut p = self.phase.lock().await;
        if *p != Phase::Unanswered {
            return Err(Error::Invalid("на взаимодействие уже ответили".into()));
        }
        self.rest.interaction_callback(self.id, &self.token, kind, data).await?;
        *p = if kind == 5 || kind == 6 { Phase::Deferred } else { Phase::Replied };
        Ok(())
    }

    async fn auto_defer(&self) {
        let _ = self.defer(false).await.map_err(|e| warn!(error = %e, "автоотложка не удалась"));
    }

    /// Сообщить пользователю об ошибке, не раскрывая подробностей.
    async fn fail(&self, code: &str) {
        let text = format!("Что-то пошло не так. Код ошибки: `{code}`");
        let mut p = self.phase.lock().await;
        let res = match *p {
            Phase::Unanswered => self.rest.interaction_callback(self.id, &self.token, 4, Some(json!({"content": text, "flags": 64}))).await,
            Phase::Deferred => self.rest.edit_original_response(self.app, &self.token, &json!({"content": text})).await.map(|_| ()),
            Phase::Replied => self.rest.create_followup(self.app, &self.token, &json!({"content": text, "flags": 64})).await.map(|_| ()),
        };
        match res {
            Ok(()) => *p = Phase::Replied,
            Err(e) => warn!(error = %e, "не смог сообщить об ошибке пользователю"),
        }
    }
}

/// Всё, что нужно хендлеру.
#[derive(Clone)]
pub struct Ctx {
    pub interaction: Arc<Interaction>,
    pub responder: Arc<Responder>,
    pub rest: Rest,
}

impl Ctx {
    pub async fn reply(&self, msg: Message) -> Result<()> {
        self.responder.reply(msg).await
    }
    pub async fn defer(&self, ephemeral: bool) -> Result<()> {
        self.responder.defer(ephemeral).await
    }
}

pub trait Handler: Send + Sync + 'static {
    fn call(&self, ctx: Ctx) -> BoxFuture;
}

impl<F, Fut> Handler for F
where
    F: Fn(Ctx) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HandlerResult> + Send + 'static,
{
    fn call(&self, ctx: Ctx) -> BoxFuture {
        Box::pin(self(ctx))
    }
}

#[derive(Debug, Clone)]
pub struct RouterOptions {
    pub auto_defer_after: Duration,
    /// Токен взаимодействия живёт 15 минут; после этого отвечать некуда.
    pub handler_timeout: Duration,
    pub max_in_flight: usize,
}

impl Default for RouterOptions {
    fn default() -> Self {
        Self { auto_defer_after: Duration::from_secs(2), handler_timeout: Duration::from_secs(14 * 60), max_in_flight: 256 }
    }
}

#[derive(Default)]
pub struct Router {
    commands: HashMap<String, Arc<dyn Handler>>,
    components: Vec<(String, Arc<dyn Handler>)>,
    autocompletes: HashMap<String, Arc<dyn Handler>>,
    modals: Vec<(String, Arc<dyn Handler>)>,
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    /// Слэш-команда или контекстное меню по имени.
    pub fn command(mut self, name: &str, h: impl Handler) -> Self {
        self.commands.insert(name.to_owned(), Arc::new(h));
        self
    }

    /// Компонент (кнопка, меню) по префиксу `custom_id`. Побеждает самый длинный префикс.
    pub fn component(mut self, prefix: &str, h: impl Handler) -> Self {
        self.components.push((prefix.to_owned(), Arc::new(h)));
        self
    }

    pub fn autocomplete(mut self, command: &str, h: impl Handler) -> Self {
        self.autocompletes.insert(command.to_owned(), Arc::new(h));
        self
    }

    pub fn modal(mut self, prefix: &str, h: impl Handler) -> Self {
        self.modals.push((prefix.to_owned(), Arc::new(h)));
        self
    }

    fn find(&self, i: &Interaction) -> Option<Arc<dyn Handler>> {
        fn longest(list: &[(String, Arc<dyn Handler>)], id: &str) -> Option<Arc<dyn Handler>> {
            list.iter().filter(|(p, _)| id.starts_with(p.as_str())).max_by_key(|(p, _)| p.len()).map(|(_, h)| h.clone())
        }
        match i.kind() {
            InteractionKind::Command => self.commands.get(i.command_name()?).cloned(),
            InteractionKind::Component => longest(&self.components, i.custom_id()?),
            InteractionKind::Autocomplete => self.autocompletes.get(i.command_name()?).cloned(),
            InteractionKind::Modal => longest(&self.modals, i.custom_id()?),
            _ => None,
        }
    }
}

/// Запускает хендлеры. Дёшево клонируется.
#[derive(Clone)]
pub struct Dispatcher {
    router: Arc<Router>,
    rest: Rest,
    opts: RouterOptions,
    permits: Arc<Semaphore>,
}

impl Dispatcher {
    pub fn new(router: Router, rest: Rest, opts: RouterOptions) -> Self {
        let permits = Arc::new(Semaphore::new(opts.max_in_flight));
        Self { router: Arc::new(router), rest, opts, permits }
    }

    /// Принять взаимодействие и вернуться сразу: вся работа идёт в отдельной задаче.
    pub fn dispatch(&self, interaction: Interaction) -> tokio::task::JoinHandle<()> {
        let this = self.clone();
        tokio::spawn(async move { this.run(interaction).await })
    }

    async fn run(&self, interaction: Interaction) {
        let interaction = Arc::new(interaction);
        let responder = Arc::new(Responder::new(self.rest.clone(), &interaction));
        let code = format!("{:x}", interaction.id.0 & 0xFFFFFF);
        let label = interaction.command_name().or(interaction.custom_id()).unwrap_or("?").to_owned();

        if interaction.kind() == InteractionKind::Ping {
            let _ = responder.raw(1, None).await;
            return;
        }
        let Some(handler) = self.router.find(&interaction) else {
            warn!(%label, kind = interaction.kind_raw, "нет хендлера для взаимодействия");
            if interaction.kind() != InteractionKind::Autocomplete {
                responder.fail("no-handler").await;
            }
            return;
        };
        let Ok(_permit) = self.permits.clone().try_acquire_owned() else {
            warn!(%label, "слишком много одновременных взаимодействий");
            responder.fail("busy").await;
            return;
        };

        let ctx = Ctx { interaction: interaction.clone(), responder: responder.clone(), rest: self.rest.clone() };
        // Отдельная задача: паника попадёт в JoinError, а не в рантайм.
        let mut task = tokio::spawn(handler.call(ctx));
        let deadline = tokio::time::sleep(self.opts.handler_timeout);
        tokio::pin!(deadline);
        let defer_timer = tokio::time::sleep(self.opts.auto_defer_after);
        tokio::pin!(defer_timer);
        let mut deferred_by_us = false;

        let joined = loop {
            tokio::select! {
                r = &mut task => break Some(r),
                _ = &mut deadline => break None,
                _ = &mut defer_timer, if !deferred_by_us => {
                    deferred_by_us = true;
                    // Автоотложка не для автодополнения: у него другой формат ответа.
                    if interaction.kind() != InteractionKind::Autocomplete {
                        responder.auto_defer().await;
                    }
                }
            }
        };

        match joined {
            Some(Ok(Ok(()))) => {}
            Some(Ok(Err(e))) => {
                error!(%label, %code, error = %e, "ошибка в хендлере");
                responder.fail(&code).await;
            }
            Some(Err(je)) if je.is_panic() => {
                let payload = je.into_panic();
                let msg = payload.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| payload.downcast_ref::<String>().cloned()).unwrap_or_default();
                error!(%label, %code, panic = %msg, "паника в хендлере (процесс жив)");
                responder.fail(&code).await;
            }
            Some(Err(_)) => {} // отменён при остановке
            None => {
                task.abort();
                error!(%label, %code, "хендлер не уложился во время жизни токена, отменён");
                responder.fail(&code).await;
            }
        }
    }
}

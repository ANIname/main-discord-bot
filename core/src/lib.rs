//! # discord-core
//!
//! Ядро Discord-ботов Вадима без Discord-библиотек: свой шлюз, REST с рейтлимитами и обработка
//! взаимодействий. Голос сюда не входит (см. `docs/architecture.md`: songbird 0.6 с DAVE подключается
//! к этому шлюзу через `GatewayHandle::send` и события `VOICE_*`).
pub mod bot;
pub mod commands;
pub mod error;
pub mod gateway;
pub mod intents;
pub mod interactions;
pub mod model;
pub mod rest;
pub mod token;
mod util;

pub use bot::{Bot, BotEvent};
pub use error::{BoxError, Error, Result};
pub use intents::Intents;
pub use interactions::{Ctx, HandlerResult, Message, Router, RouterOptions};
pub use model::Id;
pub use token::Token;

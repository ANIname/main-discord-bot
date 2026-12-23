//! Интенты шлюза. По умолчанию ядро просит только `GUILDS`.
//! Привилегированные (`GUILD_MEMBERS`, `GUILD_PRESENCES`, `MESSAGE_CONTENT`) включаются явно,
//! и их надо отметить в Developer Portal.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intents(pub u64);

impl Intents {
    pub const GUILDS: Intents = Intents(1 << 0);
    /// Привилегированный.
    pub const GUILD_MEMBERS: Intents = Intents(1 << 1);
    pub const GUILD_MODERATION: Intents = Intents(1 << 2);
    pub const GUILD_EXPRESSIONS: Intents = Intents(1 << 3);
    pub const GUILD_VOICE_STATES: Intents = Intents(1 << 7);
    /// Привилегированный.
    pub const GUILD_PRESENCES: Intents = Intents(1 << 8);
    pub const GUILD_MESSAGES: Intents = Intents(1 << 9);
    pub const GUILD_MESSAGE_REACTIONS: Intents = Intents(1 << 10);
    pub const DIRECT_MESSAGES: Intents = Intents(1 << 12);
    /// Привилегированный.
    pub const MESSAGE_CONTENT: Intents = Intents(1 << 15);

    pub const PRIVILEGED: Intents = Intents((1 << 1) | (1 << 8) | (1 << 15));

    /// Минимум: слэш-команды и компоненты приходят как INTERACTION_CREATE и интентов не требуют.
    pub const fn minimal() -> Intents {
        Self::GUILDS
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub const fn has_privileged(self) -> bool {
        self.0 & Self::PRIVILEGED.0 != 0
    }
}

impl std::ops::BitOr for Intents {
    type Output = Intents;
    fn bitor(self, rhs: Intents) -> Intents {
        Intents(self.0 | rhs.0)
    }
}

impl Default for Intents {
    fn default() -> Self {
        Self::minimal()
    }
}

use crate::error::{Error, Result};
use std::fmt;

/// Токен бота. `Debug`/`Display` не печатают значение, чтобы оно не попало в логи.
#[derive(Clone)]
pub struct Token(String);

impl Token {
    pub fn new(value: impl Into<String>) -> Self {
        Token(value.into().trim().to_owned())
    }

    /// Порядок поиска (от безопасного к удобному):
    /// 1. файл из `$CREDENTIALS_DIRECTORY/<name>` (systemd `LoadCredential=`),
    /// 2. файл по пути из `<ENV>_FILE`,
    /// 3. сама переменная `<ENV>` (только для разработки: окружение видно в /proc).
    pub fn load(name: &str, env: &str) -> Result<Token> {
        if let Ok(dir) = std::env::var("CREDENTIALS_DIRECTORY") {
            if let Ok(s) = std::fs::read_to_string(std::path::Path::new(&dir).join(name)) {
                return Ok(Token::new(s));
            }
        }
        if let Ok(path) = std::env::var(format!("{env}_FILE")) {
            return Ok(Token::new(std::fs::read_to_string(path)?));
        }
        match std::env::var(env) {
            Ok(v) if !v.trim().is_empty() => Ok(Token::new(v)),
            _ => Err(Error::Other(format!("токен не найден: credential {name}, {env}_FILE или {env}"))),
        }
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    pub(crate) fn auth_header(&self) -> String {
        format!("Bot {}", self.0)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

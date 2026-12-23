//! Регистрация слэш-команд. `PUT` перезаписывает все команды разом, а создание команд имеет дневной
//! лимит, поэтому вызываем его только если описание команд изменилось (хэш хранится в файле).
use crate::error::Result;
use crate::model::Id;
use crate::rest::Rest;
use serde_json::Value;
use std::path::Path;
use tracing::info;

/// FNV-1a 64: стабилен между версиями Rust (в отличие от `DefaultHasher`).
fn fnv1a(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Хэш описания команд. `serde_json::Value` хранит ключи отсортированными, значит хэш не зависит от порядка полей.
pub fn definitions_hash(defs: &Value) -> String {
    format!("{:016x}", fnv1a(defs.to_string().as_bytes()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum SyncResult {
    Unchanged,
    Updated,
}

/// Записать команды в Discord, если они отличаются от записанных в `state_file` в прошлый раз.
/// `guild: Some(..)` — команды одной гильдии (мгновенно, удобно для разработки), `None` — глобальные (до часа).
pub async fn sync(rest: &Rest, app: Id, guild: Option<Id>, defs: &Value, state_file: &Path) -> Result<SyncResult> {
    // В хэш входят приложение и гильдия: смена сервера или бота обязана перезаписать команды.
    let hash = definitions_hash(&serde_json::json!({"app": app, "guild": guild, "defs": defs}));
    if std::fs::read_to_string(state_file).map(|s| s.trim() == hash).unwrap_or(false) {
        return Ok(SyncResult::Unchanged);
    }
    rest.bulk_overwrite_commands(app, guild, defs).await?;
    if let Some(dir) = state_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(state_file, &hash)?;
    info!(%hash, ?guild, "команды обновлены");
    Ok(SyncResult::Updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hash_ignores_key_order_and_detects_change() {
        let a = json!([{"name": "ping", "description": "x"}]);
        let b: Value = serde_json::from_str(r#"[{"description":"x","name":"ping"}]"#).unwrap();
        let c = json!([{"name": "ping", "description": "y"}]);
        assert_eq!(definitions_hash(&a), definitions_hash(&b));
        assert_ne!(definitions_hash(&a), definitions_hash(&c));
    }
}

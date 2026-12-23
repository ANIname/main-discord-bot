//! Конструкторы компонентов Discord (сырой JSON, без библиотек-обёрток).
//!
//! Почему сырой JSON: Components V2 и новые модальные компоненты (Label, Radio, Checkbox)
//! появлялись быстрее, чем библиотеки успевали их описать. Сырой `serde_json::Value`
//! не ломается на неизвестных типах, а валидатор ниже ловит лимиты до отправки.

use serde_json::{json, Map, Value};

pub const IS_COMPONENTS_V2: u64 = 1 << 15;
pub const EPHEMERAL: u64 = 1 << 6;

/// Типы компонентов (ComponentType).
pub mod ct {
    pub const ACTION_ROW: u64 = 1;
    pub const BUTTON: u64 = 2;
    pub const STRING_SELECT: u64 = 3;
    pub const TEXT_INPUT: u64 = 4;
    pub const USER_SELECT: u64 = 5;
    pub const ROLE_SELECT: u64 = 6;
    pub const SECTION: u64 = 9;
    pub const TEXT_DISPLAY: u64 = 10;
    pub const THUMBNAIL: u64 = 11;
    pub const MEDIA_GALLERY: u64 = 12;
    pub const SEPARATOR: u64 = 14;
    pub const CONTAINER: u64 = 17;
    pub const LABEL: u64 = 18;
    pub const RADIO_GROUP: u64 = 21;
    pub const CHECKBOX: u64 = 23;
}

/// Типы ответа на взаимодействие (InteractionCallbackType).
pub mod cb {
    pub const CHANNEL_MESSAGE: u64 = 4;
    pub const DEFERRED_UPDATE: u64 = 6;
    pub const UPDATE_MESSAGE: u64 = 7;
    pub const MODAL: u64 = 9;
}

#[derive(Clone, Copy)]
pub enum Style {
    Primary = 1,
    Secondary = 2,
    Success = 3,
    Danger = 4,
}

// ---------- custom_id: «пространство:действие:владелец:аргумент» ----------

/// custom_id несёт всё нужное для маршрутизации, поэтому состояние в памяти бота не нужно.
/// Лимит Discord: 100 символов. Владелец (`owner`) нужен, чтобы чужие не жали твои кнопки.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct CustomId {
    pub ns: String,
    pub action: String,
    pub owner: u64,
    pub arg: String,
}

impl CustomId {
    pub fn new(ns: &str, action: &str, owner: u64, arg: impl ToString) -> Self {
        Self {
            ns: ns.into(),
            action: action.into(),
            owner,
            arg: arg.to_string(),
        }
    }
    pub fn encode(&self) -> String {
        let s = format!("{}:{}:{}:{}", self.ns, self.action, self.owner, self.arg);
        assert!(s.chars().count() <= 100, "custom_id длиннее 100: {s}");
        s
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.splitn(4, ':');
        Some(Self {
            ns: it.next()?.into(),
            action: it.next()?.into(),
            owner: it.next()?.parse().ok()?,
            arg: it.next().unwrap_or("").into(),
        })
    }
}

// ---------- компоненты V2 ----------

pub fn text(content: impl Into<String>) -> Value {
    json!({"type": ct::TEXT_DISPLAY, "content": content.into()})
}

pub fn thumbnail(url: &str, description: &str) -> Value {
    json!({"type": ct::THUMBNAIL, "media": {"url": url}, "description": description})
}

/// Section: 1–3 текста и один аксессуар (кнопка или миниатюра) справа.
pub fn section(texts: Vec<Value>, accessory: Value) -> Value {
    json!({"type": ct::SECTION, "components": texts, "accessory": accessory})
}

/// spacing: 1 = малый, 2 = большой.
pub fn separator(divider: bool, spacing: u8) -> Value {
    json!({"type": ct::SEPARATOR, "divider": divider, "spacing": spacing})
}

pub fn media_gallery(items: &[(&str, &str)]) -> Value {
    let items: Vec<Value> = items
        .iter()
        .map(|(u, d)| json!({"media": {"url": u}, "description": d}))
        .collect();
    json!({"type": ct::MEDIA_GALLERY, "items": items})
}

/// Container: «карточка» с цветной полосой слева (accent — RGB целым числом).
pub fn container(accent: Option<u32>, children: Vec<Value>) -> Value {
    let mut m = Map::new();
    m.insert("type".into(), json!(ct::CONTAINER));
    if let Some(a) = accent {
        m.insert("accent_color".into(), json!(a));
    }
    m.insert("components".into(), Value::Array(children));
    Value::Object(m)
}

pub fn action_row(children: Vec<Value>) -> Value {
    json!({"type": ct::ACTION_ROW, "components": children})
}

pub fn button(style: Style, label: &str, id: &CustomId) -> Value {
    json!({"type": ct::BUTTON, "style": style as u8, "label": label, "custom_id": id.encode()})
}

pub fn button_disabled(style: Style, label: &str, id: &CustomId) -> Value {
    let mut b = button(style, label, id);
    b["disabled"] = json!(true);
    b
}

pub fn button_emoji(style: Style, label: &str, emoji: &str, id: &CustomId) -> Value {
    let mut b = button(style, label, id);
    b["emoji"] = json!({"name": emoji});
    b
}

/// Кнопка-ссылка (style 5): без custom_id, взаимодействия не порождает.
pub fn link_button(label: &str, url: &str) -> Value {
    json!({"type": ct::BUTTON, "style": 5, "label": label, "url": url})
}

pub struct Opt<'a> {
    pub label: &'a str,
    pub value: &'a str,
    pub description: Option<&'a str>,
    pub emoji: Option<&'a str>,
    pub default: bool,
}

pub fn opt<'a>(label: &'a str, value: &'a str) -> Opt<'a> {
    Opt {
        label,
        value,
        description: None,
        emoji: None,
        default: false,
    }
}

impl<'a> Opt<'a> {
    pub fn desc(mut self, d: &'a str) -> Self {
        self.description = Some(d);
        self
    }
    pub fn emoji(mut self, e: &'a str) -> Self {
        self.emoji = Some(e);
        self
    }
    pub fn selected(mut self, yes: bool) -> Self {
        self.default = yes;
        self
    }
    fn json(&self) -> Value {
        let mut m = json!({"label": self.label, "value": self.value, "default": self.default});
        if let Some(d) = self.description {
            m["description"] = json!(d);
        }
        if let Some(e) = self.emoji {
            m["emoji"] = json!({"name": e});
        }
        m
    }
}

/// Строковый селект. Внутри сообщения оборачивается в ActionRow, внутри модалки — в Label.
pub fn string_select(id: &CustomId, placeholder: &str, options: Vec<Opt>) -> Value {
    let options: Vec<Value> = options.iter().map(Opt::json).collect();
    json!({"type": ct::STRING_SELECT, "custom_id": id.encode(), "placeholder": placeholder,
           "options": options, "min_values": 1, "max_values": 1})
}

pub fn user_select(id: &CustomId, placeholder: &str) -> Value {
    json!({"type": ct::USER_SELECT, "custom_id": id.encode(), "placeholder": placeholder})
}

// ---------- модальные окна ----------

/// Label — обязательная обёртка поля в новых модалках (ActionRow+TextInput устарел).
pub fn label(label: &str, description: Option<&str>, component: Value) -> Value {
    let mut m = json!({"type": ct::LABEL, "label": label, "component": component});
    if let Some(d) = description {
        m["description"] = json!(d);
    }
    m
}

/// style: 1 = короткое поле, 2 = абзац.
pub fn text_input(
    custom_id: &str,
    style: u8,
    min: u32,
    max: u32,
    placeholder: &str,
    required: bool,
) -> Value {
    json!({"type": ct::TEXT_INPUT, "custom_id": custom_id, "style": style,
           "min_length": min, "max_length": max, "placeholder": placeholder, "required": required})
}

pub fn radio_group(custom_id: &str, options: &[(&str, &str, &str)]) -> Value {
    let options: Vec<Value> = options
        .iter()
        .map(|(v, l, d)| json!({"value": v, "label": l, "description": d}))
        .collect();
    json!({"type": ct::RADIO_GROUP, "custom_id": custom_id, "options": options})
}

pub fn checkbox(custom_id: &str) -> Value {
    json!({"type": ct::CHECKBOX, "custom_id": custom_id})
}

pub fn modal(custom_id: &CustomId, title: &str, components: Vec<Value>) -> Value {
    json!({"type": cb::MODAL, "data": {"custom_id": custom_id.encode(), "title": title, "components": components}})
}

/// Модалка с готовыми (сырыми) строками компонентов, например классический ActionRow+TextInput.
pub fn modal_raw(custom_id: &CustomId, title: &str, components: Vec<Value>) -> Value {
    json!({"type": cb::MODAL, "data": {"custom_id": custom_id.encode(), "title": title, "components": components}})
}

// ---------- ответы ----------

/// Сообщение V2: флаг обязателен, `content`/`embeds`/`poll` с ним запрещены.
pub fn v2_data(components: Vec<Value>, ephemeral: bool) -> Value {
    let flags = IS_COMPONENTS_V2 | if ephemeral { EPHEMERAL } else { 0 };
    json!({"flags": flags, "components": components, "allowed_mentions": {"parse": []}})
}

pub fn reply(components: Vec<Value>, ephemeral: bool) -> Value {
    json!({"type": cb::CHANNEL_MESSAGE, "data": v2_data(components, ephemeral)})
}

/// Заменить исходное сообщение кнопки/селекта (то, что видно всем, остаётся публичным).
/// Флаг V2 при обновлении нужно передавать снова, иначе Discord ответит ошибкой.
pub fn update(components: Vec<Value>) -> Value {
    json!({"type": cb::UPDATE_MESSAGE, "data": v2_data(components, false)})
}

// ---------- валидатор лимитов ----------

/// Проверяет лимиты ДО отправки: ошибка в тесте лучше, чем 400 от Discord в проде.
/// Лимиты (docs.discord.com/developers/components/reference):
/// 40 компонентов в сообщении всего (считаются и вложенные), 4000 символов суммарно в Text Display,
/// ≤25 вариантов у селекта, ≤5 кнопок в ряду, label кнопки ≤80, custom_id ≤100 и уникален.
pub fn validate_message(data: &Value) -> Vec<String> {
    let mut errs = vec![];
    let flags = data["flags"].as_u64().unwrap_or(0);
    if flags & IS_COMPONENTS_V2 == 0 {
        errs.push("нет флага IS_COMPONENTS_V2".into());
    }
    for banned in ["content", "embeds", "poll", "stickers"] {
        if data.get(banned).is_some() {
            errs.push(format!("поле `{banned}` запрещено вместе с V2"));
        }
    }
    let mut st = Stats::default();
    for c in data["components"].as_array().cloned().unwrap_or_default() {
        walk(&c, &mut st, &mut errs);
    }
    if st.total > 40 {
        errs.push(format!("компонентов {} > 40", st.total));
    }
    if st.text_chars > 4000 {
        errs.push(format!("текста {} > 4000 символов", st.text_chars));
    }
    errs
}

/// Проверка модалки: ≤5 верхних компонентов, title ≤45, каждый верхний — Label.
pub fn validate_modal(resp: &Value) -> Vec<String> {
    let mut errs = vec![];
    let d = &resp["data"];
    if d["title"].as_str().map_or(0, |t| t.chars().count()) > 45 {
        errs.push("title модалки > 45".into());
    }
    let comps = d["components"].as_array().cloned().unwrap_or_default();
    if comps.is_empty() || comps.len() > 5 {
        errs.push(format!("в модалке {} полей (нужно 1–5)", comps.len()));
    }
    for c in &comps {
        if c["type"] != ct::LABEL {
            errs.push("верхний компонент модалки не Label".into());
        }
        if c["label"].as_str().map_or(0, |t| t.chars().count()) > 45 {
            errs.push("label > 45".into());
        }
    }
    errs
}

#[derive(Default)]
struct Stats {
    total: usize,
    text_chars: usize,
    ids: Vec<String>,
}

fn walk(c: &Value, st: &mut Stats, errs: &mut Vec<String>) {
    st.total += 1;
    let t = c["type"].as_u64().unwrap_or(0);
    if t == ct::TEXT_DISPLAY {
        st.text_chars += c["content"].as_str().map_or(0, |s| s.chars().count());
    }
    if let Some(id) = c["custom_id"].as_str() {
        if id.chars().count() > 100 {
            errs.push(format!("custom_id > 100: {id}"));
        }
        if st.ids.iter().any(|x| x == id) {
            errs.push(format!("повтор custom_id: {id}"));
        }
        st.ids.push(id.into());
    }
    match t {
        ct::BUTTON => {
            if c["label"].as_str().map_or(0, |s| s.chars().count()) > 80 {
                errs.push("label кнопки > 80".into());
            }
            let link = c["style"] == 5;
            if link != c.get("url").is_some() {
                errs.push("у кнопки должен быть либо url (style 5), либо custom_id".into());
            }
        }
        ct::STRING_SELECT => {
            let n = c["options"].as_array().map_or(0, Vec::len);
            if n == 0 || n > 25 {
                errs.push(format!("в селекте {n} вариантов (1–25)"));
            }
        }
        ct::ACTION_ROW => {
            let kids = c["components"].as_array().cloned().unwrap_or_default();
            let buttons = kids.iter().filter(|k| k["type"] == ct::BUTTON).count();
            let others = kids.len() - buttons;
            if buttons > 5 || (others > 0 && kids.len() > 1) {
                errs.push("ActionRow: ≤5 кнопок или ровно один селект".into());
            }
        }
        ct::SECTION => {
            let n = c["components"].as_array().map_or(0, Vec::len);
            if n == 0 || n > 3 {
                errs.push(format!("в Section {n} текстов (1–3)"));
            }
            if c.get("accessory").is_none() {
                errs.push("у Section нет accessory".into());
            }
        }
        _ => {}
    }
    if let Some(kids) = c["components"].as_array() {
        for k in kids {
            walk(k, st, errs);
        }
    }
    if let Some(a) = c.get("accessory") {
        walk(a, st, errs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_id_roundtrip() {
        let id = CustomId::new("luck", "spin", 123, "5");
        assert_eq!(CustomId::parse(&id.encode()), Some(id));
        // аргумент может сам содержать двоеточия
        assert_eq!(CustomId::parse("a:b:1:x:y:z").unwrap().arg, "x:y:z");
        assert!(CustomId::parse("мусор").is_none());
    }

    #[test]
    fn validator_catches_overflow_and_banned_fields() {
        let many: Vec<Value> = (0..41).map(|i| text(format!("{i}"))).collect();
        let mut d = v2_data(many, false);
        d["content"] = json!("нельзя");
        let e = validate_message(&d);
        assert!(e.iter().any(|x| x.contains("> 40")));
        assert!(e.iter().any(|x| x.contains("content")));
    }

    #[test]
    fn validator_catches_duplicate_ids() {
        let id = CustomId::new("a", "b", 1, "");
        let d = v2_data(
            vec![action_row(vec![
                button(Style::Primary, "1", &id),
                button(Style::Primary, "2", &id),
            ])],
            false,
        );
        assert!(validate_message(&d).iter().any(|x| x.contains("повтор")));
    }
}

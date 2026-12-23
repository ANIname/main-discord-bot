//! Рисует JSON Components V2 в HTML (упрощённо, как Discord). Нужен, чтобы глазами проверять именно то,
//! что уйдёт в API, а не отдельный макет.
use serde_json::Value;

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }

fn md(s: &str) -> String {
    let mut out = String::new();
    for line in esc(s).split('\n') {
        let (cls, body) = if let Some(b) = line.strip_prefix("## ") { ("h", b) } else if let Some(b) = line.strip_prefix("-# ") { ("sm", b) } else { ("", line) };
        let mut t = String::new();
        let mut bold = false;
        for part in body.split("**") { if bold { t.push_str(&format!("<b>{part}</b>")); } else { t.push_str(part); } bold = !bold; }
        let t = t.replace("&lt;@1&gt;", "<span class=m>@Вадим</span>").replace("&lt;@2&gt;", "<span class=m>@Аня</span>");
        out.push_str(&format!("<div class=\"{cls}\">{t}</div>"));
    }
    out
}

fn comp(v: &Value) -> String {
    match v["type"].as_u64().unwrap_or(0) {
        17 => {
            let c = v["accent_color"].as_u64().unwrap_or(0x5865F2);
            format!("<div class=cont style=\"border-left-color:#{c:06x}\">{}</div>", v["components"].as_array().into_iter().flatten().map(comp).collect::<String>())
        }
        9 => {
            let inner: String = v["components"].as_array().into_iter().flatten().map(comp).collect();
            let acc = if v["accessory"]["type"] == 11 { "<div class=thumb>👑</div>" } else { "" };
            format!("<div class=sect><div class=tx>{inner}</div>{acc}</div>")
        }
        10 => md(v["content"].as_str().unwrap_or("")),
        12 => "<div class=gal>[вложение card.png]</div>".into(),
        14 => "<div class=sep></div>".into(),
        1 => format!("<div class=row>{}</div>", v["components"].as_array().into_iter().flatten().map(comp).collect::<String>()),
        2 => {
            let cls = match v["style"].as_u64().unwrap_or(2) { 1 => "p", 3 => "s", _ => "" };
            let dis = if v["disabled"] == true { " d" } else { "" };
            format!("<div class=\"btn {cls}{dis}\">{} {}</div>", v["emoji"]["name"].as_str().unwrap_or(""), esc(v["label"].as_str().unwrap_or("")))
        }
        _ => String::new(),
    }
}

pub fn render(message: &Value, ephemeral_note: bool) -> String {
    let body: String = message["components"].as_array().into_iter().flatten().map(comp).collect();
    let note = if ephemeral_note { "<div class=eph>👁 Видно только тебе</div>" } else { "" };
    format!("<div class=msg><div class=av>У</div><div class=mc><div class=name>Удача <span class=bot>БОТ</span> <span class=ts>сегодня</span></div>{body}{note}</div></div>")
}

pub fn page(blocks: &[String]) -> String {
    format!("<!doctype html><meta charset=utf-8><style>{CSS}</style><body>{}</body>", blocks.join("\n"))
}

const CSS: &str = "body{background:#313338;color:#dbdee1;font:15px/1.4 'DejaVu Sans','Segoe UI',Arial,sans-serif;margin:0;padding:24px;width:640px}
.msg{display:flex;gap:14px;margin-bottom:22px}.av{width:40px;height:40px;border-radius:50%;background:linear-gradient(135deg,#5865f2,#9b59b6);flex:none;color:#fff;font-weight:700;display:flex;align-items:center;justify-content:center}
.mc{flex:1;min-width:0}.name{font-weight:600;color:#fff;margin-bottom:4px}.bot{background:#5865f2;color:#fff;font-size:10px;padding:1px 5px;border-radius:3px}.ts{color:#949ba4;font-weight:400;font-size:12px}
.m{background:rgba(88,101,242,.3);color:#c9cdfb;border-radius:3px;padding:0 2px}
.cont{background:#2b2d31;border-radius:8px;border:1px solid #1e1f22;border-left:4px solid #fee75c;padding:14px 16px;max-width:500px}
.sect{display:flex;gap:12px;justify-content:space-between}.tx{flex:1}.h{font-size:19px;font-weight:700;color:#fff;margin-bottom:4px}.sm{font-size:11.5px;color:#949ba4}
.thumb{width:72px;height:72px;border-radius:8px;background:linear-gradient(135deg,#5865f2,#eb459e);display:flex;align-items:center;justify-content:center;font-size:30px;flex:none}
.sep{height:1px;background:#3f4147;margin:10px 0}.row{display:flex;gap:8px;margin-top:12px}.gal{background:#1e1f22;border-radius:8px;padding:8px;color:#949ba4;margin:8px 0}
.btn{background:#4e5058;color:#fff;border-radius:4px;padding:6px 14px;font-size:14px}.btn.p{background:#5865f2}.btn.s{background:#248046}.btn.d{opacity:.5}
.eph{color:#949ba4;font-size:12px;margin-top:6px}.line{margin:3px 0}img{max-width:500px;border-radius:8px;display:block;margin:8px 0}";

//! Карточка игрока как SVG и PNG (resvg, без браузера). Цвета и рамка зависят от титула.
//! Эмодзи в SVG не используем (resvg не рисует цветные эмодзи): только фигуры и текст.
//! Шрифт: системный (на Pi `fonts-dejavu-core`) или положить TTF рядом и загрузить через `load_font_file`.

use crate::profile::Profile;

struct Theme { frame: &'static str, bg1: &'static str, bg2: &'static str, text: &'static str, dim: &'static str, rarity: &'static str }

fn theme(level: u32) -> Theme {
    match level {
        1..=2 => Theme { frame: "#949ba4", bg1: "#2b2d31", bg2: "#4e5058", text: "#ffffff", dim: "#b5bac1", rarity: "ОБЫЧНАЯ" },
        3..=4 => Theme { frame: "#57f287", bg1: "#13301d", bg2: "#1f5a35", text: "#ffffff", dim: "#9fe0b5", rarity: "НЕОБЫЧНАЯ  ◆" },
        5..=7 => Theme { frame: "#5aa2ff", bg1: "#1a2a4a", bg2: "#2d4f8f", text: "#ffffff", dim: "#9cc6ff", rarity: "РЕДКАЯ  ◆◆" },
        8..=11 => Theme { frame: "#b57aff", bg1: "#2a1745", bg2: "#5a2f9a", text: "#ffffff", dim: "#d3b3ff", rarity: "ЭПИЧЕСКАЯ  ◆◆◆" },
        _ => Theme { frame: "#fee75c", bg1: "#3a2a05", bg2: "#7a5a0a", text: "#fff6c9", dim: "#e6cb6a", rarity: "ЛЕГЕНДАРНАЯ  ◆◆◆◆" },
    }
}

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }

/// `name` — отображаемое имя (приходит из Discord, поэтому экранируем).
pub fn profile_svg(p: &Profile, name: &str) -> String {
    let t = theme(p.level());
    let (done, need) = p.level_progress();
    let ring = 390.0;
    let off = ring * (1.0 - (done as f64 / need.max(1) as f64).min(1.0));
    let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
    let initial = esc(&initial);
    let name = esc(name);
    let f = "DejaVu Sans, Segoe UI, Arial, sans-serif";
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="220" viewBox="0 0 640 220">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{bg1}"/><stop offset="1" stop-color="{bg2}"/></linearGradient></defs>
<rect x="2" y="2" width="636" height="216" rx="18" fill="url(#g)" stroke="{frame}" stroke-width="4"/>
<circle cx="110" cy="110" r="62" fill="none" stroke="#000" stroke-opacity=".35" stroke-width="10"/>
<circle cx="110" cy="110" r="62" fill="none" stroke="{frame}" stroke-width="10" stroke-linecap="round" stroke-dasharray="{ring}" stroke-dashoffset="{off:.1}" transform="rotate(-90 110 110)"/>
<circle cx="110" cy="110" r="48" fill="{frame}" fill-opacity=".85"/>
<text x="110" y="126" text-anchor="middle" font-size="42" font-weight="700" fill="#14161a" font-family="{f}">{initial}</text>
<text x="210" y="68" font-size="28" font-weight="700" fill="{text}" font-family="{f}">{name}</text>
<text x="210" y="98" font-size="16" fill="{dim}" font-family="{f}">{title}  ·  уровень {lvl}</text>
<text x="210" y="140" font-size="13" fill="{dim}" font-family="{f}">БАЛАНС</text><text x="210" y="170" font-size="26" font-weight="700" fill="{text}" font-family="{f}">{points}</text>
<text x="340" y="140" font-size="13" fill="{dim}" font-family="{f}">ПАРТИЙ</text><text x="340" y="170" font-size="26" font-weight="700" fill="{text}" font-family="{f}">{plays} · {wr}%</text>
<text x="490" y="140" font-size="13" fill="{dim}" font-family="{f}">РЕКОРД</text><text x="490" y="170" font-size="26" font-weight="700" fill="{text}" font-family="{f}">+{best}</text>
<text x="616" y="36" text-anchor="end" font-size="12" fill="{frame}" font-family="{f}">{rarity}</text>
<text x="210" y="200" font-size="12" fill="{dim}" font-family="{f}">опыт {done}/{need}</text>
</svg>"##,
        bg1 = t.bg1, bg2 = t.bg2, frame = t.frame, text = t.text, dim = t.dim, rarity = t.rarity,
        title = p.title(), lvl = p.level(), points = p.points, plays = p.plays, wr = p.win_rate_percent(), best = p.best_win)
}

pub fn svg_to_png(svg: &str) -> Result<Vec<u8>, String> {
    let mut opt = resvg::usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_str(svg, &opt).map_err(|e| e.to_string())?;
    let size = tree.size().to_int_size().scale_by(2.0).ok_or("размер")?;
    let mut pix = resvg::tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("pixmap")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(2.0, 2.0), &mut pix.as_mut());
    pix.encode_png().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_is_escaped_and_png_renders() {
        let p = Profile { user_id: 1, points: 10, xp: 700, plays: 3, wins: 2, best_win: 90, ..Default::default() };
        let svg = profile_svg(&p, "<script>&Вадим");
        assert!(!svg.contains("<script>") && svg.contains("&lt;script&gt;"));
        let png = svg_to_png(&svg).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn five_distinct_rarities() {
        let levels = [1, 3, 5, 8, 12];
        let mut set = std::collections::HashSet::new();
        for l in levels { set.insert(theme(l).frame); }
        assert_eq!(set.len(), 5);
    }
}

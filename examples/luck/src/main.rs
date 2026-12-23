//! Демо без Discord: играет несколько партий, печатает JSON карточек и пишет out/preview.html.
//! С `ANTHROPIC_API_KEY` истории пишет Haiku, без него — запасные шаблоны.
use luck::{card, game::*, ledger::*, profile::Profile, prompt::Lang, render::*, story::HaikuTeller, v2, v2_preview};
use rand::{SeedableRng, rngs::StdRng};

#[tokio::main]
async fn main() {
    let teller = HaikuTeller::from_env();
    println!("рассказчик: {}", if teller.is_some() { "Claude Haiku" } else { "запасные шаблоны (нет ANTHROPIC_API_KEY)" });
    let game = Game::new(MemoryLedger::default(), teller);
    let mut rng = StdRng::seed_from_u64(std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7));

    let players = [(101u64, "Вадим"), (102, "Аня"), (103, "Макс")];
    let mut cards: Vec<(&str, String)> = vec![];
    let mut now = 1_800_000_000u64;
    let mut last_card = None;
    for round in 0..14u64 {
        for (id, name) in players {
            now += 31;
            let r = game.play(PlayInput { user_id: id, interaction_id: format!("{id}-{round}"), lang: Lang::Ru, language: "русский", now }, &mut rng).await.unwrap();
            if id == 101 && round == 13 { last_card = Some(r); }
            else if id == 102 && round == 3 { cards.push(("/luck", result_embed(&r, &format!("@{name}")).to_html())); }
        }
    }
    let r = last_card.unwrap();
    let e = result_embed(&r, "@Вадим");
    println!("{}", serde_json::to_string_pretty(&e.to_message_json()).unwrap());
    cards.insert(0, ("/luck", e.to_html()));
    cards.push(("/luck profile", profile_embed(&game.ledger.profile(101), "@Вадим").to_html()));
    let top: Vec<_> = game.ledger.top(10).into_iter().map(|p| { let n = players.iter().find(|x| x.0 == p.user_id).unwrap().1.to_owned(); (p, n) }).collect();
    cards.push(("/luck top", leaderboard_embed(&top).to_html()));
    std::fs::create_dir_all("out").unwrap();

    // --- Components V2 + карточки (выбранный вариант визуализации) ---
    let mut blocks = vec![];
    let mut last = None;
    for round in 14..30u64 {
        now += 31;
        let r = game.play(PlayInput { user_id: 101, interaction_id: format!("v-{round}"), lang: Lang::Ru, language: "русский", now }, &mut rng).await.unwrap();
        if r.applied.after.level() > r.applied.before.level() || round == 29 { last = Some(r); if round != 29 { break; } }
    }
    let r = last.unwrap();
    let msg = v2::result_message(&r, "<@1>", "https://cdn.discordapp.com/avatars/0/0.png", 0);
    std::fs::write("out/v2_result.json", serde_json::to_string_pretty(&msg).unwrap()).unwrap();
    let cooling = v2::result_message(&r, "<@1>", "https://cdn.discordapp.com/avatars/0/0.png", 24);
    blocks.push(v2_preview::render(&msg, false));
    blocks.push(v2_preview::render(&cooling, false));
    let prof = game.ledger.profile(101);
    let pm = v2::profile_message(&prof, "<@1>", true, true);
    std::fs::write("out/v2_profile.json", serde_json::to_string_pretty(&pm).unwrap()).unwrap();
    let svg = card::profile_svg(&prof, "Вадим");
    std::fs::write("out/card.png", card::svg_to_png(&svg).unwrap()).unwrap();
    blocks.push(format!("{}<img src=\"card.png\">", v2_preview::render(&pm, true)));
    // Все пять редкостей на синтетических профилях.
    for (i, (lvl_xp, name, pts)) in [(0u64, "Аня", 80u64), (600, "Макс", 640), (2400, "Вадим", 4810), (7350, "Лиза", 12900), (18150, "Олег", 41270)].into_iter().enumerate() {
        let p = Profile { user_id: 1, points: pts, xp: lvl_xp, plays: 40, wins: 21, best_win: 700, ..Default::default() };
        std::fs::write(format!("out/rarity-{}.png", i + 1), card::svg_to_png(&card::profile_svg(&p, name)).unwrap()).unwrap();
    }
    // Минималистичный режим.
    let lines: String = ["@Вадим", "@Аня"].iter().map(|m| format!("<div class=line>{}</div>", minimal_line(&r, m).replace("**", ""))).collect();
    blocks.push(format!("<div class=msg><div class=av>У</div><div class=mc><div class=name>Удача <span class=bot>БОТ</span></div>{lines}</div></div>"));
    std::fs::write("out/v2_preview.html", v2_preview::page(&blocks)).unwrap();
    println!("записано out/v2_preview.html, out/card.png, out/rarity-*.png");
    std::fs::write("out/preview.html", html_page(&cards)).unwrap();
    println!("записано out/preview.html");
}

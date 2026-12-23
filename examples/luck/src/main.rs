//! Демо без Discord: играет несколько партий, печатает JSON карточек и пишет out/preview.html.
//! С `ANTHROPIC_API_KEY` истории пишет Haiku, без него — запасные шаблоны.
use luck::{game::*, ledger::*, prompt::Lang, render::*, story::HaikuTeller};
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
    std::fs::write("out/preview.html", html_page(&cards)).unwrap();
    println!("записано out/preview.html");
}

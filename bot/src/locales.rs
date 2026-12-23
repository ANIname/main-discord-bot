//! Локализация слэш-команд на все языки Discord. Описания обязаны уложиться в 100 символов.
//! Язык по умолчанию (en-US) задан в самой команде; здесь остальные локали из документации Discord.

/// Порядок строк в таблицах: luck, profile, profile.user, top, rps, rps.stake, rules, rules.channel,
/// purge, purge.count, purge.author.
pub const N: usize = 11;

pub const TEXTS: &[(&str, [&str; N])] = &[
    ("en-GB", EN),
    ("ru", [
        "Испытать удачу", "Профиль игрока", "Чей профиль (по умолчанию твой)", "Рейтинг по очкам",
        "Камень-ножницы-бумага против бота", "Ставка очками (0 = без ставки)",
        "Опубликовать или обновить правила (ru/uk/en)", "Канал (по умолчанию из настроек)",
        "Удалить последние сообщения в этом канале", "Сколько (2..1000)", "Только сообщения этого участника",
    ]),
    ("uk", [
        "Спробувати вдачу", "Профіль гравця", "Чий профіль (за замовчуванням твій)", "Рейтинг за очками",
        "Камінь-ножиці-папір проти бота", "Ставка очками (0 = без ставки)",
        "Опублікувати або оновити правила (ru/uk/en)", "Канал (за замовчуванням з налаштувань)",
        "Видалити останні повідомлення в цьому каналі", "Скільки (2..1000)", "Лише повідомлення цього учасника",
    ]),
    ("id", [
        "Coba keberuntunganmu", "Profil pemain", "Profil siapa (default: kamu)", "Peringkat berdasarkan poin",
        "Batu-gunting-kertas melawan bot", "Taruhan poin (0 = tanpa taruhan)",
        "Terbitkan atau perbarui aturan (ru/uk/en)", "Kanal (default dari pengaturan)",
        "Hapus pesan terakhir di kanal ini", "Berapa banyak (2..1000)", "Hanya pesan anggota ini",
    ]),
    ("da", [
        "Prøv lykken", "Spillerprofil", "Hvis profil (standard: din)", "Rangliste efter point",
        "Sten-saks-papir mod botten", "Indsats i point (0 = ingen indsats)",
        "Udgiv eller opdater reglerne (ru/uk/en)", "Kanal (standard fra indstillinger)",
        "Slet de seneste beskeder i denne kanal", "Hvor mange (2..1000)", "Kun denne medlems beskeder",
    ]),
    ("de", [
        "Versuche dein Glück", "Spielerprofil", "Wessen Profil (Standard: deins)", "Rangliste nach Punkten",
        "Schere, Stein, Papier gegen den Bot", "Punkteeinsatz (0 = ohne Einsatz)",
        "Regeln veröffentlichen oder aktualisieren (ru/uk/en)", "Kanal (Standard aus den Einstellungen)",
        "Letzte Nachrichten in diesem Kanal löschen", "Wie viele (2..1000)", "Nur Nachrichten dieses Mitglieds",
    ]),
    ("es-ES", ES),
    ("es-419", ES),
    ("fr", [
        "Tenter sa chance", "Profil du joueur", "Quel profil (par défaut le tien)", "Classement par points",
        "Pierre-feuille-ciseaux contre le bot", "Mise en points (0 = sans mise)",
        "Publier ou mettre à jour les règles (ru/uk/en)", "Salon (par défaut celui des paramètres)",
        "Supprimer les derniers messages de ce salon", "Combien (2..1000)", "Seulement les messages de ce membre",
    ]),
    ("hr", [
        "Okušaj sreću", "Profil igrača", "Čiji profil (zadano: tvoj)", "Ljestvica po bodovima",
        "Kamen-škare-papir protiv bota", "Ulog u bodovima (0 = bez uloga)",
        "Objavi ili ažuriraj pravila (ru/uk/en)", "Kanal (zadano iz postavki)",
        "Izbriši posljednje poruke u ovom kanalu", "Koliko (2..1000)", "Samo poruke ovog člana",
    ]),
    ("it", [
        "Tenta la fortuna", "Profilo del giocatore", "Di chi (predefinito: il tuo)", "Classifica per punti",
        "Sasso-carta-forbici contro il bot", "Puntata in punti (0 = nessuna puntata)",
        "Pubblica o aggiorna il regolamento (ru/uk/en)", "Canale (predefinito dalle impostazioni)",
        "Elimina gli ultimi messaggi in questo canale", "Quanti (2..1000)", "Solo i messaggi di questo membro",
    ]),
    ("lt", [
        "Išbandyk sėkmę", "Žaidėjo profilis", "Kieno profilis (numatytasis: tavo)", "Reitingas pagal taškus",
        "Akmuo-popierius-žirklės prieš botą", "Statymas taškais (0 = be statymo)",
        "Paskelbti arba atnaujinti taisykles (ru/uk/en)", "Kanalas (numatytasis iš nustatymų)",
        "Ištrinti paskutines žinutes šiame kanale", "Kiek (2..1000)", "Tik šio nario žinutės",
    ]),
    ("hu", [
        "Próbáld ki a szerencsédet", "Játékosprofil", "Kié (alapértelmezés: a tiéd)", "Ranglista pontok szerint",
        "Kő-papír-olló a bot ellen", "Tét pontban (0 = tét nélkül)",
        "Szabályok közzététele vagy frissítése (ru/uk/en)", "Csatorna (alapértelmezés a beállításokból)",
        "Az utolsó üzenetek törlése ebben a csatornában", "Hány (2..1000)", "Csak e tag üzenetei",
    ]),
    ("nl", [
        "Beproef je geluk", "Spelersprofiel", "Wiens profiel (standaard: jouw)", "Ranglijst op punten",
        "Steen-papier-schaar tegen de bot", "Inzet in punten (0 = geen inzet)",
        "Regels publiceren of bijwerken (ru/uk/en)", "Kanaal (standaard uit instellingen)",
        "Verwijder de laatste berichten in dit kanaal", "Hoeveel (2..1000)", "Alleen berichten van dit lid",
    ]),
    ("no", [
        "Prøv lykken", "Spillerprofil", "Hvem sin profil (standard: din)", "Rangering etter poeng",
        "Stein-saks-papir mot boten", "Innsats i poeng (0 = ingen innsats)",
        "Publiser eller oppdater reglene (ru/uk/en)", "Kanal (standard fra innstillinger)",
        "Slett de siste meldingene i denne kanalen", "Hvor mange (2..1000)", "Bare meldinger fra dette medlemmet",
    ]),
    ("pl", [
        "Spróbuj szczęścia", "Profil gracza", "Czyj profil (domyślnie twój)", "Ranking wg punktów",
        "Kamień-papier-nożyce z botem", "Stawka w punktach (0 = bez stawki)",
        "Opublikuj lub zaktualizuj regulamin (ru/uk/en)", "Kanał (domyślnie z ustawień)",
        "Usuń ostatnie wiadomości na tym kanale", "Ile (2..1000)", "Tylko wiadomości tego członka",
    ]),
    ("pt-BR", [
        "Tente a sorte", "Perfil do jogador", "De quem (padrão: o seu)", "Ranking por pontos",
        "Pedra, papel e tesoura contra o bot", "Aposta em pontos (0 = sem aposta)",
        "Publicar ou atualizar as regras (ru/uk/en)", "Canal (padrão das configurações)",
        "Apagar as últimas mensagens deste canal", "Quantas (2..1000)", "Só mensagens deste membro",
    ]),
    ("ro", [
        "Încearcă-ți norocul", "Profilul jucătorului", "Al cui profil (implicit: al tău)", "Clasament după puncte",
        "Piatră-hârtie-foarfece împotriva botului", "Miză în puncte (0 = fără miză)",
        "Publică sau actualizează regulile (ru/uk/en)", "Canal (implicit din setări)",
        "Șterge ultimele mesaje din acest canal", "Câte (2..1000)", "Doar mesajele acestui membru",
    ]),
    ("fi", [
        "Kokeile onneasi", "Pelaajan profiili", "Kenen profiili (oletus: sinun)", "Pistetaulukko",
        "Kivi-paperi-sakset bottia vastaan", "Panos pisteinä (0 = ei panosta)",
        "Julkaise tai päivitä säännöt (ru/uk/en)", "Kanava (oletus asetuksista)",
        "Poista viimeisimmät viestit tältä kanavalta", "Kuinka monta (2..1000)", "Vain tämän jäsenen viestit",
    ]),
    ("sv-SE", [
        "Pröva lyckan", "Spelarprofil", "Vems profil (standard: din)", "Rankning efter poäng",
        "Sten-sax-påse mot boten", "Insats i poäng (0 = ingen insats)",
        "Publicera eller uppdatera reglerna (ru/uk/en)", "Kanal (standard från inställningar)",
        "Ta bort de senaste meddelandena i kanalen", "Hur många (2..1000)", "Endast den här medlemmens meddelanden",
    ]),
    ("vi", [
        "Thử vận may", "Hồ sơ người chơi", "Hồ sơ của ai (mặc định: của bạn)", "Bảng xếp hạng theo điểm",
        "Oẳn tù tì với bot", "Cược bằng điểm (0 = không cược)",
        "Đăng hoặc cập nhật quy tắc (ru/uk/en)", "Kênh (mặc định theo cài đặt)",
        "Xóa các tin nhắn gần nhất trong kênh này", "Bao nhiêu (2..1000)", "Chỉ tin nhắn của thành viên này",
    ]),
    ("tr", [
        "Şansını dene", "Oyuncu profili", "Kimin profili (varsayılan: seninki)", "Puana göre sıralama",
        "Bota karşı taş-kâğıt-makas", "Puan bahsi (0 = bahis yok)",
        "Kuralları yayınla veya güncelle (ru/uk/en)", "Kanal (varsayılan ayarlardan)",
        "Bu kanaldaki son mesajları sil", "Kaç tane (2..1000)", "Yalnızca bu üyenin mesajları",
    ]),
    ("cs", [
        "Zkus štěstí", "Profil hráče", "Čí profil (výchozí: tvůj)", "Žebříček podle bodů",
        "Kámen-nůžky-papír proti botovi", "Sázka v bodech (0 = bez sázky)",
        "Zveřejnit nebo aktualizovat pravidla (ru/uk/en)", "Kanál (výchozí z nastavení)",
        "Smazat poslední zprávy v tomto kanálu", "Kolik (2..1000)", "Jen zprávy tohoto člena",
    ]),
    ("el", [
        "Δοκίμασε την τύχη σου", "Προφίλ παίκτη", "Ποιανού προφίλ (προεπιλογή: το δικό σου)", "Κατάταξη κατά πόντους",
        "Πέτρα-ψαλίδι-χαρτί εναντίον του bot", "Στοίχημα σε πόντους (0 = χωρίς στοίχημα)",
        "Δημοσίευση ή ενημέρωση κανόνων (ru/uk/en)", "Κανάλι (προεπιλογή από τις ρυθμίσεις)",
        "Διαγραφή των τελευταίων μηνυμάτων σε αυτό το κανάλι", "Πόσα (2..1000)", "Μόνο μηνύματα αυτού του μέλους",
    ]),
    ("bg", [
        "Изпитай късмета си", "Профил на играча", "Чий профил (по подразбиране твоят)", "Класация по точки",
        "Камък-ножица-хартия срещу бота", "Залог в точки (0 = без залог)",
        "Публикуване или обновяване на правилата (ru/uk/en)", "Канал (по подразбиране от настройките)",
        "Изтрий последните съобщения в този канал", "Колко (2..1000)", "Само съобщения на този член",
    ]),
    ("hi", [
        "अपनी किस्मत आज़माएँ", "खिलाड़ी की प्रोफ़ाइल", "किसकी प्रोफ़ाइल (डिफ़ॉल्ट: आपकी)", "अंकों के आधार पर रैंकिंग",
        "बॉट के खिलाफ पत्थर-कागज़-कैंची", "अंकों में दांव (0 = बिना दांव)",
        "नियम प्रकाशित या अपडेट करें (ru/uk/en)", "चैनल (डिफ़ॉल्ट सेटिंग्स से)",
        "इस चैनल के हाल के संदेश हटाएँ", "कितने (2..1000)", "केवल इस सदस्य के संदेश",
    ]),
    ("th", [
        "ลองเสี่ยงโชค", "โปรไฟล์ผู้เล่น", "โปรไฟล์ของใคร (ค่าเริ่มต้น: ของคุณ)", "อันดับตามคะแนน",
        "เป่ายิ้งฉุบกับบอท", "เดิมพันเป็นคะแนน (0 = ไม่เดิมพัน)",
        "เผยแพร่หรืออัปเดตกฎ (ru/uk/en)", "ช่อง (ค่าเริ่มต้นจากการตั้งค่า)",
        "ลบข้อความล่าสุดในช่องนี้", "จำนวน (2..1000)", "เฉพาะข้อความของสมาชิกคนนี้",
    ]),
    ("zh-CN", [
        "试试手气", "玩家资料", "查看谁的资料（默认：你自己）", "积分排行榜",
        "与机器人玩石头剪刀布", "积分赌注（0 = 不下注）",
        "发布或更新规则 (ru/uk/en)", "频道（默认取自设置）",
        "删除此频道的最近消息", "数量 (2..1000)", "仅限该成员的消息",
    ]),
    ("ja", [
        "運試しをする", "プレイヤーのプロフィール", "誰のプロフィール（初期値：自分）", "ポイントのランキング",
        "ボットとじゃんけん", "ポイントの賭け（0 = 賭けなし）",
        "ルールを公開または更新 (ru/uk/en)", "チャンネル（初期値は設定から）",
        "このチャンネルの最新メッセージを削除", "件数 (2..1000)", "このメンバーのメッセージのみ",
    ]),
    ("zh-TW", [
        "試試手氣", "玩家資料", "查看誰的資料（預設：你自己）", "積分排行榜",
        "與機器人玩剪刀石頭布", "積分賭注（0 = 不下注）",
        "發佈或更新規則 (ru/uk/en)", "頻道（預設取自設定）",
        "刪除此頻道的最近訊息", "數量 (2..1000)", "僅限該成員的訊息",
    ]),
    ("ko", [
        "운을 시험해 보세요", "플레이어 프로필", "누구의 프로필 (기본값: 내 프로필)", "점수 순위",
        "봇과 가위바위보", "점수 베팅 (0 = 베팅 없음)",
        "규칙 게시 또는 업데이트 (ru/uk/en)", "채널 (기본값은 설정에서)",
        "이 채널의 최근 메시지 삭제", "개수 (2..1000)", "이 멤버의 메시지만",
    ]),
];

const EN: [&str; N] = [
    "Try your luck", "Player profile", "Whose profile (default: yours)", "Leaderboard by points",
    "Rock-paper-scissors against the bot", "Stake in points (0 = no stake)",
    "Publish or update the rules (ru/uk/en)", "Channel (default from settings)",
    "Delete the latest messages in this channel", "How many (2..1000)", "Only this member's messages",
];

const ES: [&str; N] = [
    "Prueba tu suerte", "Perfil del jugador", "De quién (por defecto, el tuyo)", "Clasificación por puntos",
    "Piedra, papel o tijera contra el bot", "Apuesta en puntos (0 = sin apuesta)",
    "Publicar o actualizar las normas (ru/uk/en)", "Canal (por defecto, el de los ajustes)",
    "Borrar los últimos mensajes de este canal", "Cuántos (2..1000)", "Solo mensajes de este miembro",
];

/// Названия команд и опций, которые переводим (остальные языки показывают английские).
/// Порядок: luck, profile, profile.user, top, rps, rps.stake, rules.channel, purge.count, purge.author.
pub const NAMES: &[(&str, [&str; 9])] = &[
    ("ru", ["удача", "профиль", "игрок", "рейтинг", "камень-ножницы-бумага", "ставка", "канал", "количество", "автор"]),
    ("uk", ["мені-пощастить", "профіль", "гравець", "рейтинг", "камінь-ножиці-папір", "ставка", "канал", "кількість", "автор"]),
];

/// Название пункта контекстного меню (по правому клику на участнике).
pub const MENU_PROFILE: &[(&str, &str)] = &[
    ("en-GB", "Player profile"), ("ru", "Профиль игрока"), ("uk", "Профіль гравця"), ("id", "Profil pemain"),
    ("da", "Spillerprofil"), ("de", "Spielerprofil"), ("es-ES", "Perfil del jugador"), ("es-419", "Perfil del jugador"),
    ("fr", "Profil du joueur"), ("hr", "Profil igrača"), ("it", "Profilo giocatore"), ("lt", "Žaidėjo profilis"),
    ("hu", "Játékosprofil"), ("nl", "Spelersprofiel"), ("no", "Spillerprofil"), ("pl", "Profil gracza"),
    ("pt-BR", "Perfil do jogador"), ("ro", "Profil jucător"), ("fi", "Pelaajan profiili"), ("sv-SE", "Spelarprofil"),
    ("vi", "Hồ sơ người chơi"), ("tr", "Oyuncu profili"), ("cs", "Profil hráče"), ("el", "Προφίλ παίκτη"),
    ("bg", "Профил на играча"), ("hi", "खिलाड़ी की प्रोफ़ाइल"), ("th", "โปรไฟล์ผู้เล่น"), ("zh-CN", "玩家资料"),
    ("ja", "プレイヤーのプロフィール"), ("zh-TW", "玩家資料"), ("ko", "플레이어 프로필"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_fit_discord_limits() {
        for (loc, t) in TEXTS {
            for s in t {
                let n = s.chars().count();
                assert!((1..=100).contains(&n), "{loc}: «{s}» {n} символов");
            }
        }
    }

    #[test]
    fn names_are_valid() {
        for (loc, t) in NAMES {
            for s in t {
                assert!(s.chars().count() <= 32 && *s == s.to_lowercase() && !s.contains(' '), "{loc}: «{s}»");
            }
        }
    }

    #[test]
    fn menu_covers_every_locale() {
        for (loc, _) in TEXTS {
            assert!(MENU_PROFILE.iter().any(|(l, n)| l == loc && n.chars().count() <= 32), "{loc}");
        }
    }

    #[test]
    fn locales_are_unique() {
        let mut seen = std::collections::HashSet::new();
        assert!(TEXTS.iter().all(|(l, _)| seen.insert(*l)));
    }
}

//! Vocabulary cards (fork): the deck. Every word the Ask sheet's Vocab query looks up becomes a card in
//! `<store_root>/vocab/deck.ini`, one line per card, its text hex-encoded (the model's words are untrusted):
//! `card=id,word,lemma,pos,sense,example,translation,lang,nb_id,page_id,added_day,due_day,interval,ease_x100,reps,lapses`.
//! The file is always rewritten whole and atomically (`write_file_atomic`); a damaged line is skipped, never
//! the deck. Only the UI thread writes it: the Ask child leaves its cards in `vocab/inbox/`, which
//! `deck_load_merged` folds in. Days are local day numbers (`local_day`).
//! Design: docs/superpowers/specs/2026-12-08-vocabulary-cards-design.md.

use crate::ai_answers::{hex_decode, hex_encode};
use std::path::{Path, PathBuf};

pub const VOCAB_DECK_FILE: &str = "deck.ini";
pub const VOCAB_INBOX_DIR: &str = "inbox";
const DECK_MAX: usize = 8 << 20;
const INBOX_MAX: usize = 1 << 20;
const FIELDS: usize = 16;
/// The longest interval in days (about 10 years): a card is never scheduled out of reach.
pub const MAX_INTERVAL: u32 = 3650;
const EASE_START: u32 = 250;
const EASE_MIN: u32 = 130;
const EASE_MAX: u32 = 300;

/// One card of the deck.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Card {
    pub id: u32,
    pub word: String,
    pub lemma: String,
    pub pos: String,
    /// the meaning in the sentence it was circled in
    pub sense: String,
    pub example: String,
    pub translation: String,
    /// the language code the model gave (`ps`, `en`, ...)
    pub lang: String,
    /// where the word was circled: the notebook and its page (by id, which survives moves)
    pub nb_id: String,
    pub page_id: u32,
    pub added_day: i64,
    pub due_day: i64,
    pub interval: u32,
    pub ease_x100: u32,
    pub reps: u32,
    pub lapses: u32,
}

/// A card as the Ask job found it, before it has an id and a schedule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewCard {
    pub word: String,
    pub lemma: String,
    pub pos: String,
    pub sense: String,
    pub example: String,
    pub translation: String,
    pub lang: String,
    pub nb_id: String,
    pub page_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deck {
    pub cards: Vec<Card>,
}

/// The local day number of unix time `t` with the zone `gmtoff` seconds east of UTC.
pub fn local_day_of(t: i64, gmtoff: i64) -> i64 {
    (t + gmtoff).div_euclid(86_400)
}

/// Today's local day number (as the Kindle's clock and zone say).
pub fn local_day(t: i64) -> i64 {
    let tm = crate::util::local_tm(t);
    local_day_of(t, tm.tm_gmtoff)
}

/// `<store_root>/vocab`.
pub fn vocab_dir() -> PathBuf {
    Path::new(&crate::store::store_root()).join("vocab")
}

fn dedupe_key(lemma: &str, word: &str, lang: &str) -> (String, String) {
    let l = if lemma.trim().is_empty() { word } else { lemma };
    (l.trim().to_lowercase(), lang.trim().to_lowercase())
}

fn card_line(c: &Card) -> String {
    let h = [&c.word, &c.lemma, &c.pos, &c.sense, &c.example, &c.translation, &c.lang, &c.nb_id].map(|s| hex_encode(s));
    format!(
        "card={},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        c.id, h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], c.page_id, c.added_day, c.due_day, c.interval, c.ease_x100, c.reps, c.lapses
    )
}

fn parse_card(v: &str) -> Option<Card> {
    let f: Vec<&str> = v.trim().split(',').collect();
    if f.len() != FIELDS {
        return None;
    }
    let s = |k: usize| hex_decode(f[k]);
    let c = Card {
        id: f[0].parse().ok()?,
        word: s(1)?,
        lemma: s(2)?,
        pos: s(3)?,
        sense: s(4)?,
        example: s(5)?,
        translation: s(6)?,
        lang: s(7)?,
        nb_id: s(8)?,
        page_id: f[9].parse().ok()?,
        added_day: f[10].parse().ok()?,
        due_day: f[11].parse().ok()?,
        interval: f[12].parse::<u32>().ok()?.min(MAX_INTERVAL),
        ease_x100: f[13].parse::<u32>().ok()?.clamp(EASE_MIN, EASE_MAX),
        reps: f[14].parse().ok()?,
        lapses: f[15].parse().ok()?,
    };
    (c.id > 0 && !c.word.trim().is_empty()).then_some(c)
}

/// The deck in `text`: every well-formed `card=` line, in order; a damaged line, or a second card with an id
/// already seen, is skipped.
pub fn deck_parse(text: &str) -> Deck {
    let mut d = Deck::default();
    for line in text.lines() {
        let Some(v) = line.trim_start().strip_prefix("card=") else { continue };
        if let Some(c) = parse_card(v) {
            if !d.cards.iter().any(|o| o.id == c.id) {
                d.cards.push(c);
            }
        }
    }
    d
}

/// The file text of `d`.
pub fn deck_text(d: &Deck) -> String {
    let mut s = String::from("; Grimoire vocabulary cards. One card per line; text is hex. Edit with care.\n");
    for c in &d.cards {
        s.push_str(&card_line(c));
        s.push('\n');
    }
    s
}

/// The deck in `dir` (empty when there is none or it cannot be read).
pub fn deck_load(dir: &Path) -> Deck {
    crate::util::read_file_max(&dir.join(VOCAB_DECK_FILE).to_string_lossy(), DECK_MAX).map(|b| deck_parse(&String::from_utf8_lossy(&b))).unwrap_or_default()
}

/// Writes `d` to `dir` atomically (the old deck stays whole if the write fails).
pub fn deck_save(dir: &Path, d: &Deck) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("vocab: cannot make {}: {e}", dir.display()))?;
    if crate::util::write_file_atomic(&dir.join(VOCAB_DECK_FILE).to_string_lossy(), deck_text(d).as_bytes()) != 0 {
        return Err("vocab: cannot write the deck".into());
    }
    Ok(())
}

/// Adds `n` as a new card due `today`. False (and nothing changes) when it has no word, or the deck already
/// has a card with the same lemma (any case; the word when there is no lemma) and language: the old card
/// keeps its schedule and text.
pub fn deck_add(d: &mut Deck, n: NewCard, today: i64) -> bool {
    if n.word.trim().is_empty() {
        return false;
    }
    let key = dedupe_key(&n.lemma, &n.word, &n.lang);
    if d.cards.iter().any(|c| dedupe_key(&c.lemma, &c.word, &c.lang) == key) {
        return false;
    }
    let id = d.cards.iter().map(|c| c.id).max().unwrap_or(0) + 1;
    d.cards.push(Card {
        id,
        word: n.word.trim().to_string(),
        lemma: n.lemma.trim().to_string(),
        pos: n.pos,
        sense: n.sense,
        example: n.example,
        translation: n.translation,
        lang: n.lang.trim().to_string(),
        nb_id: n.nb_id,
        page_id: n.page_id,
        added_day: today,
        due_day: today,
        interval: 0,
        ease_x100: EASE_START,
        reps: 0,
        lapses: 0,
    });
    true
}

/// SM-2 lite. Knew it: the interval goes 0 → 1 → 3 → round(interval × ease), ease +0.05 (at most 3.00).
/// Missed: interval 0, due tomorrow, ease −0.20 (at least 1.30), one more lapse.
pub fn grade(c: &mut Card, knew: bool, today: i64) {
    c.reps = c.reps.saturating_add(1);
    if knew {
        c.interval = match c.interval {
            0 => 1,
            1 => 3,
            i => ((i as u64 * c.ease_x100 as u64 + 50) / 100).min(MAX_INTERVAL as u64) as u32,
        };
        c.ease_x100 = (c.ease_x100 + 5).min(EASE_MAX);
        c.due_day = today + c.interval as i64;
    } else {
        c.interval = 0;
        c.ease_x100 = c.ease_x100.saturating_sub(20).max(EASE_MIN);
        c.lapses = c.lapses.saturating_add(1);
        c.due_day = today + 1;
    }
}

/// The indexes of the cards due on `today` (or before), oldest due first (then by id), at most `max`.
pub fn due_cards(d: &Deck, today: i64, max: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..d.cards.len()).filter(|&i| d.cards[i].due_day <= today).collect();
    v.sort_by_key(|&i| (d.cards[i].due_day, d.cards[i].id));
    v.truncate(max);
    v
}

pub fn due_count(d: &Deck, today: i64) -> usize {
    d.cards.iter().filter(|c| c.due_day <= today).count()
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') && !id.contains("..")
}

/// The Ask child's end: leaves `cards` (found in notebook `nb_id` at unix time `now`) in
/// `<dir>/inbox/<nb_id>-<now>.ini` for the UI to merge (`deck_load_merged`).
pub fn inbox_write(dir: &Path, nb_id: &str, now: i64, cards: &[NewCard]) -> Result<(), String> {
    if !safe_id(nb_id) {
        return Err("vocab: bad notebook id".into());
    }
    let inbox = dir.join(VOCAB_INBOX_DIR);
    std::fs::create_dir_all(&inbox).map_err(|e| format!("vocab: cannot make the inbox: {e}"))?;
    let d = Deck {
        cards: cards
            .iter()
            .enumerate()
            .map(|(k, n)| Card {
                id: k as u32 + 1,
                word: n.word.clone(),
                lemma: n.lemma.clone(),
                pos: n.pos.clone(),
                sense: n.sense.clone(),
                example: n.example.clone(),
                translation: n.translation.clone(),
                lang: n.lang.clone(),
                nb_id: n.nb_id.clone(),
                page_id: n.page_id,
                ease_x100: EASE_START,
                ..Card::default()
            })
            .collect(),
    };
    let path = inbox.join(format!("{nb_id}-{now}.ini"));
    if crate::util::write_file_atomic(&path.to_string_lossy(), deck_text(&d).as_bytes()) != 0 {
        return Err("vocab: cannot write the inbox".into());
    }
    Ok(())
}

/// The deck in `dir` with every inbox file folded in as new cards due `today` (duplicates dropped), and how
/// many cards that added; a graded quiz's `.grades` file grades its cards (Knew it / Missed). The deck is saved before the inbox files go, so a failed save loses nothing.
pub fn deck_load_merged(dir: &Path, today: i64) -> (Deck, usize) {
    let mut d = deck_load(dir);
    let Ok(rd) = std::fs::read_dir(dir.join(VOCAB_INBOX_DIR)) else { return (d, 0) };
    let is_inbox = |p: &PathBuf| p.extension().is_some_and(|x| x == "ini" || x == "grades");
    let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(is_inbox).collect();
    if files.is_empty() {
        return (d, 0);
    }
    files.sort();
    let (mut added, mut graded) = (0, 0);
    for f in &files {
        let Some(b) = crate::util::read_file_max(&f.to_string_lossy(), INBOX_MAX) else { continue };
        let text = String::from_utf8_lossy(&b);
        if f.extension().is_some_and(|x| x == "grades") {
            // a graded quiz (vocab_quiz.rs): `grade=<card id>,<1 knew | 0 missed>` per line
            for (id, knew) in text.lines().filter_map(|l| l.trim().strip_prefix("grade=")?.split_once(',')).filter_map(|(i, k)| Some((i.trim().parse::<u32>().ok()?, k.trim() == "1"))) {
                if let Some(c) = d.cards.iter_mut().find(|c| c.id == id) {
                    grade(c, knew, today);
                    graded += 1;
                }
            }
            continue;
        }
        for c in deck_parse(&text).cards {
            let n = NewCard { word: c.word, lemma: c.lemma, pos: c.pos, sense: c.sense, example: c.example, translation: c.translation, lang: c.lang, nb_id: c.nb_id, page_id: c.page_id };
            if deck_add(&mut d, n, today) {
                added += 1;
            }
        }
    }
    if added + graded == 0 || deck_save(dir, &d).is_ok() {
        for f in &files {
            let _ = std::fs::remove_file(f);
        }
    } else {
        // (the save failed: the inbox stays for the next merge, and the deck on disk is the old one)
        return (deck_load(dir), 0);
    }
    (d, added)
}

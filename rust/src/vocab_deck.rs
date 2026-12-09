//! Vocabulary cards (fork): the deck. Every word the Ask sheet's Vocab query looks up becomes a card in
//! `<store_root>/vocab/deck.ini`, one line per card, its text hex-encoded (the model's words are untrusted):
//! `card=id,word,lemma,pos,sense,example,translation,lang,nb_id,page_id,added_day,due_day,interval,ease_x100,reps,lapses[,last_graded]`
//! (`last_graded` came later: a line without it still reads), and `graded=<nb>,<nb>...`, the quiz notebooks
//! whose grades are in. The file is always rewritten whole and atomically (`write_file_atomic`); a damaged
//! line is kept as it was, never dropped, and a deck that cannot be read is never written over. Only the UI
//! thread writes it: the Ask child leaves its cards (and a quiz's grades) in `vocab/inbox/`, which
//! `deck_load_merged` folds in; `deck_peek` counts them without writing anything. Days are local day numbers
//! (`local_day`).
//! Design: docs/superpowers/specs/2026-12-08-vocabulary-cards-design.md.

use crate::ai_answers::{hex_decode, hex_encode};
use std::path::{Path, PathBuf};

pub const VOCAB_DECK_FILE: &str = "deck.ini";
pub const VOCAB_INBOX_DIR: &str = "inbox";
const DECK_MAX: usize = 8 << 20;
const INBOX_MAX: usize = 1 << 20;
const FIELDS: usize = 16;
const FIELDS_V2: usize = 17;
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
    /// the day it was last graded (review or quiz); 0: never
    pub last_graded: i64,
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
    /// the quiz notebooks already graded (their grades never apply twice)
    pub graded: Vec<String>,
    /// lines that did not read, written back as they were
    pub damaged: Vec<String>,
}

/// The local day number of unix time `t` with the zone `gmtoff` seconds east of UTC.
pub fn local_day_of(t: i64, gmtoff: i64) -> i64 {
    (t + gmtoff).div_euclid(86_400)
}

/// Today's local day number (as the Kindle's clock and zone say).
pub fn local_day(t: i64) -> i64 {
    let tm = crate::util::local_tm(t);
    local_day_of(t, i64::from(tm.tm_gmtoff)) // c_long: 32-bit on the Kindle (armv7), 64-bit on desktops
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
        "card={},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        c.id, h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], c.page_id, c.added_day, c.due_day, c.interval, c.ease_x100, c.reps, c.lapses, c.last_graded
    )
}

fn parse_card(v: &str) -> Option<Card> {
    let f: Vec<&str> = v.trim().split(',').collect();
    if f.len() != FIELDS && f.len() != FIELDS_V2 {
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
        last_graded: match f.get(16) {
            Some(v) => v.parse().ok()?,
            None => 0,
        },
    };
    (c.id > 0 && !c.word.trim().is_empty()).then_some(c)
}

/// The deck in `text`: every well-formed `card=` line, in order, and the `graded=` list. A damaged card line
/// (or a second card with an id already seen) is kept in `damaged`, to be written back as it was.
pub fn deck_parse(text: &str) -> Deck {
    let mut d = Deck::default();
    for line in text.lines() {
        let t = line.trim_start();
        if let Some(v) = t.strip_prefix("graded=") {
            for nb in v.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                if !d.graded.iter().any(|g| g == nb) {
                    d.graded.push(nb.to_string());
                }
            }
            continue;
        }
        let Some(v) = t.strip_prefix("card=") else {
            // (comments and blank lines are the file's own; anything else is kept as it was)
            if !t.is_empty() && !t.starts_with(';') {
                d.damaged.push(line.to_string());
            }
            continue;
        };
        match parse_card(v) {
            Some(c) if !d.cards.iter().any(|o| o.id == c.id) => d.cards.push(c),
            _ => d.damaged.push(line.to_string()),
        }
    }
    d
}

/// The file text of `d`.
pub fn deck_text(d: &Deck) -> String {
    let mut s = String::from("; Grimoire vocabulary cards. One card per line; text is hex. Edit with care.\n");
    if !d.graded.is_empty() {
        s.push_str("graded=");
        s.push_str(&d.graded.join(","));
        s.push('\n');
    }
    for c in &d.cards {
        s.push_str(&card_line(c));
        s.push('\n');
    }
    for l in &d.damaged {
        s.push_str(l);
        s.push('\n');
    }
    s
}

/// The deck in `dir`: empty when there is none yet; Err when it is there but cannot be read (an I/O error,
/// too big), so that nothing is ever written over a deck that was not read.
pub fn deck_read(dir: &Path) -> Result<Deck, String> {
    let path = dir.join(VOCAB_DECK_FILE);
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Deck::default()),
        Err(e) => return Err(format!("vocab: cannot read the deck: {e}")),
        Ok(_) => {}
    }
    crate::util::read_file_max(&path.to_string_lossy(), DECK_MAX).map(|b| deck_parse(&String::from_utf8_lossy(&b))).ok_or_else(|| "vocab: cannot read the deck".to_string())
}

/// `deck_read`, with a deck that cannot be read as an empty one: for showing, never for saving.
pub fn deck_load(dir: &Path) -> Deck {
    deck_read(dir).unwrap_or_default()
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
    let Some(id) = d.cards.iter().map(|c| c.id).max().unwrap_or(0).checked_add(1) else { return false };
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
        last_graded: 0,
    });
    true
}

/// SM-2 lite. Knew it: the interval goes 0 → 1 → 3 → round(interval × ease), ease +0.05 (at most 3.00).
/// Missed: interval 0, due tomorrow, ease −0.20 (at least 1.30), one more lapse.
pub fn grade(c: &mut Card, knew: bool, today: i64) {
    c.reps = c.reps.saturating_add(1);
    c.last_graded = today;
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
        ..Deck::default()
    };
    let path = inbox.join(format!("{nb_id}-{now}.ini"));
    if crate::util::write_file_atomic(&path.to_string_lossy(), deck_text(&d).as_bytes()) != 0 {
        return Err("vocab: cannot write the inbox".into());
    }
    Ok(())
}

/// A quiz's grades as the Grade quiz job leaves them: `<dir>/inbox/<nb_id>.grades` (one file per quiz, written
/// over by a second run), `day=` the quiz's creation day and `grade=<card id>,<1 knew | 0 missed>` per line.
pub fn grades_inbox_write(dir: &Path, nb_id: &str, quiz_day: i64, grades: &[(u32, bool)]) -> Result<(), String> {
    if !safe_id(nb_id) {
        return Err("vocab: bad notebook id".into());
    }
    let inbox = dir.join(VOCAB_INBOX_DIR);
    std::fs::create_dir_all(&inbox).map_err(|e| format!("vocab: cannot make the inbox: {e}"))?;
    let mut s = format!("day={quiz_day}\n");
    for (id, knew) in grades {
        s.push_str(&format!("grade={id},{}\n", u8::from(*knew)));
    }
    if crate::util::write_file_atomic(&inbox.join(format!("{nb_id}.grades")).to_string_lossy(), s.as_bytes()) != 0 {
        return Err("vocab: cannot write the grades".into());
    }
    Ok(())
}

/// Whether quiz notebook `nb_id` is graded: in the deck's graded list, or its grades wait in the inbox.
pub fn quiz_is_graded(dir: &Path, nb_id: &str) -> bool {
    deck_load(dir).graded.iter().any(|g| g == nb_id) || dir.join(VOCAB_INBOX_DIR).join(format!("{nb_id}.grades")).exists()
}

/// The inbox files, oldest name first.
fn inbox_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir.join(VOCAB_INBOX_DIR)) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ini" || x == "grades")).collect();
    files.sort();
    files
}

/// The number of inbox files (the launcher's cache compares it: a vfat mtime has a 2 s grain).
pub fn vocab_inbox_count(dir: &Path) -> usize {
    inbox_files(dir).len()
}

/// Folds every inbox file into `d` (in memory): new cards due `today` (duplicates dropped), and a quiz's
/// grades, once per quiz (a quiz in `graded` is skipped) and not for a card graded since the quiz was made.
/// Returns the cards added and the files read and applied (a file that could not be read is not among them).
fn apply_inbox(d: &mut Deck, dir: &Path, today: i64) -> (usize, Vec<PathBuf>) {
    let (mut added, mut done) = (0, Vec::new());
    for f in inbox_files(dir) {
        let Some(b) = crate::util::read_file_max(&f.to_string_lossy(), INBOX_MAX) else { continue };
        let text = String::from_utf8_lossy(&b);
        if f.extension().is_some_and(|x| x == "grades") {
            let nb = f.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            if !d.graded.contains(&nb) {
                let day: i64 = text.lines().find_map(|l| l.trim().strip_prefix("day=")?.trim().parse().ok()).unwrap_or(i64::MAX);
                for (id, knew) in text.lines().filter_map(|l| l.trim().strip_prefix("grade=")?.split_once(',')).filter_map(|(i, k)| Some((i.trim().parse::<u32>().ok()?, k.trim() == "1"))) {
                    if let Some(c) = d.cards.iter_mut().find(|c| c.id == id && c.last_graded < day) {
                        grade(c, knew, today);
                    }
                }
                d.graded.push(nb);
            }
            done.push(f);
            continue;
        }
        for c in deck_parse(&text).cards {
            let n = NewCard { word: c.word, lemma: c.lemma, pos: c.pos, sense: c.sense, example: c.example, translation: c.translation, lang: c.lang, nb_id: c.nb_id, page_id: c.page_id };
            if deck_add(d, n, today) {
                added += 1;
            }
        }
        done.push(f);
    }
    (added, done)
}

/// The deck in `dir` with the inbox folded in, in memory only: nothing is written or removed. What the
/// launcher counts.
pub fn deck_peek(dir: &Path, today: i64) -> Deck {
    let mut d = deck_load(dir);
    apply_inbox(&mut d, dir, today);
    d
}

/// The deck in `dir` with every inbox file folded in (`apply_inbox`), saved, and how many cards that added.
/// The inbox files that were applied go only once the deck is saved, so a failed save loses nothing; a deck
/// that cannot be read is an Err, with nothing merged or written.
pub fn deck_load_merged(dir: &Path, today: i64) -> Result<(Deck, usize), String> {
    let mut d = deck_read(dir)?;
    let before = d.clone();
    let (added, done) = apply_inbox(&mut d, dir, today);
    if done.is_empty() {
        return Ok((d, 0));
    }
    if d != before {
        deck_save(dir, &d)?;
    }
    for f in &done {
        let _ = std::fs::remove_file(f);
    }
    Ok((d, added))
}

/// Grades one card (by id) in the deck on disk: reads it (merging the inbox), grades that card, saves.
/// The card as graded; Err when the deck cannot be read or saved, or has no such card.
pub fn deck_grade(dir: &Path, id: u32, knew: bool, today: i64) -> Result<Card, String> {
    let (mut d, _) = deck_load_merged(dir, today)?;
    let c = d.cards.iter_mut().find(|c| c.id == id).ok_or("vocab: the card is gone")?;
    grade(c, knew, today);
    let out = c.clone();
    deck_save(dir, &d)?;
    Ok(out)
}

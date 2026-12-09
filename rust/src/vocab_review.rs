//! Vocabulary cards (fork): the daily review screen, a full-screen Library modal opened by the Home row's
//! Vocab launcher. Up to `SESSION_MAX` due cards: the word large (Arabic script shaped by ai_script.rs) and
//! its example; Reveal shows the part of speech, sense, translation and where it was circled (a tap there
//! opens that notebook page); then Knew it / Missed grade the card (vocab_deck::grade) and save the deck. A
//! missed card comes back once later in the same session without being graded again. Ends with
//! "Done · N reviewed, M to repeat". Fully offline. Like the Send sheet, it draws itself, takes taps and
//! returns a result (`VrResult`) that library.rs acts on.
//! Design: docs/superpowers/specs/2026-12-08-vocabulary-cards-design.md, "Daily review screen".

use crate::ai_script::{draw_run, is_arabic_script, shape_rtl};
use crate::prelude::*;
use crate::vocab_deck::*;
use std::path::PathBuf;

/// Due cards one session takes at most.
pub const SESSION_MAX: usize = 30;

const VR_CLOSE: i32 = 1;
const VR_REVEAL: i32 = 2;
const VR_KNEW: i32 = 3;
const VR_MISSED: i32 = 4;
const VR_SOURCE: i32 = 5;
const VR_QUIZ: i32 = 6;
const VR_NAMES: [(i32, &str); 6] = [(VR_CLOSE, "close"), (VR_REVEAL, "reveal"), (VR_KNEW, "knew"), (VR_MISSED, "missed"), (VR_SOURCE, "source"), (VR_QUIZ, "quiz")];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VrResult {
    None,
    /// redraw the screen
    Changed,
    Close,
    /// open this notebook at this page (the card's source)
    OpenSource(String, u32),
    /// make a quiz notebook of the due words (`vocab_quiz_make`)
    Quiz,
}

#[derive(Debug, Default)]
pub struct VocabReview {
    pub open: bool,
    pub dir: PathBuf,
    pub today: i64,
    pub deck: Deck,
    /// card ids still to show, the current one first
    pub queue: Vec<u32>,
    /// cards missed this session (shown again, never graded twice)
    pub missed: Vec<u32>,
    pub reviewed: u32,
    pub revealed: bool,
    /// the deck could not be saved (said on the screen; the session goes on)
    pub save_failed: bool,
    pub hits: HitList,
    pub press: Press,
    pub pressed: Hit,
    pub has_pressed: bool,
}

/// The number of due cards in the deck at `dir` with any waiting Ask inbox counted in: the launcher's count.
/// Read only: it never merges, writes or removes anything (a review may be open over a deck in memory).
pub fn vocab_due_now(dir: &std::path::Path, today: i64) -> usize {
    due_count(&deck_peek(dir, today), today)
}

/// The launcher's label: "Vocab" or "Vocab · 7".
pub fn vocab_launcher_label(due: usize) -> String {
    if due == 0 {
        // TRANSLATORS: a launcher on the Home row (about 300 px at 34 px): the vocabulary cards' review.
        tr("Vocab").to_string()
    } else {
        // TRANSLATORS: a launcher on the Home row (about 300 px at 34 px): %d is how many vocabulary cards are due today.
        cformat!(tr("Vocab · %d"), due as i32)
    }
}

/// What the launcher's count was worked out from: the deck dir, deck.ini's and inbox/'s mtimes, the number of
/// inbox files (a vfat mtime has a 2 s grain), the day.
type DueKey = (PathBuf, Option<std::time::SystemTime>, Option<std::time::SystemTime>, usize, i64);

thread_local! {
    static DUE_CACHE: std::cell::RefCell<Option<(DueKey, usize)>> = const { std::cell::RefCell::new(None) };
}

fn due_key(dir: &std::path::Path, today: i64) -> DueKey {
    let mtime = |p: PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    (dir.to_path_buf(), mtime(dir.join(VOCAB_DECK_FILE)), mtime(dir.join(VOCAB_INBOX_DIR)), vocab_inbox_count(dir), today)
}

/// The due count in `dir` on `today`, worked out again only when deck.ini or inbox/ changed (their mtimes),
/// the day turned, or `vocab_due_invalidate` was called (after a review); else two stats and no read.
pub fn vocab_due_cached(dir: &std::path::Path, today: i64) -> usize {
    let key = due_key(dir, today);
    if let Some(n) = DUE_CACHE.with(|c| c.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, n)| *n)) {
        return n;
    }
    let n = vocab_due_now(dir, today);
    DUE_CACHE.with(|c| *c.borrow_mut() = Some((key, n)));
    n
}

/// Forgets the cached due count (a review graded cards; a deck saved within the same second keeps its mtime).
pub fn vocab_due_invalidate() {
    DUE_CACHE.with(|c| *c.borrow_mut() = None);
}

/// The Home row launcher's label, or None (no launcher) until the deck's folder exists, which the first
/// Vocab query makes. (Shown only then, so upstream's home tests read the same.)
pub fn vocab_launcher() -> Option<String> {
    let dir = vocab_dir();
    dir.is_dir().then(|| vocab_launcher_label(vocab_due_cached(&dir, local_day(wall_time()))))
}

/// The Quiz page button's end: the new quiz notebook's id, or a toast's text.
pub fn vocab_quiz_make() -> Result<String, String> {
    let now = wall_time();
    let r = crate::vocab_quiz::quiz_create(&vocab_dir(), local_day(now), &crate::vocab_quiz::quiz_date(now));
    vocab_due_invalidate();
    r
}

/// Opens the review over the store's deck, today.
pub fn vocab_open(r: &mut VocabReview) {
    review_start(r, vocab_dir(), local_day(wall_time()));
}

/// Starts a session over the deck at `dir` on day `today` (the inbox merged in first). A deck that cannot be
/// read gives an empty session that says so, and is never written.
pub fn review_start(r: &mut VocabReview, dir: PathBuf, today: i64) {
    let (deck, failed) = match deck_load_merged(&dir, today) {
        Ok((d, _)) => (d, false),
        Err(e) => {
            qlog!("%s", e.as_str());
            (Deck::default(), true)
        }
    };
    vocab_due_invalidate();
    let queue = due_cards(&deck, today, SESSION_MAX).into_iter().map(|i| deck.cards[i].id).collect();
    *r = VocabReview { open: true, dir, today, deck, queue, save_failed: failed, ..VocabReview::default() };
}

/// The card on show, None when the session is done.
pub fn review_current(r: &VocabReview) -> Option<&Card> {
    let id = *r.queue.first()?;
    r.deck.cards.iter().find(|c| c.id == id)
}

pub fn review_done(r: &VocabReview) -> bool {
    r.queue.is_empty()
}

/// Grades the card on show (the first time it is seen this session) and moves on; a card missed the first
/// time goes to the end of the queue once. Each grade is read, applied and saved in the deck on disk.
pub fn review_answer(r: &mut VocabReview, knew: bool) {
    let Some(id) = r.queue.first().copied() else { return };
    r.queue.remove(0);
    r.revealed = false;
    let repeat = r.missed.contains(&id);
    if !repeat {
        // (the grade goes into the deck on disk by card id, never the session's copy over it: cards the inbox
        // brought since the session started stay)
        match deck_grade(&r.dir, id, knew, r.today) {
            Ok(c) => {
                if let Some(mine) = r.deck.cards.iter_mut().find(|m| m.id == id) {
                    *mine = c;
                }
            }
            Err(e) => {
                qlog!("%s", e.as_str());
                r.save_failed = true;
            }
        }
        r.reviewed += 1;
        vocab_due_invalidate();
        if !knew {
            // a missed card comes back once in this session
            r.missed.push(id);
            r.queue.push(id);
        }
    }
}

/// The end line: "Done · N reviewed, M to repeat".
pub fn review_summary(r: &VocabReview) -> String {
    // TRANSLATORS: the vocabulary review's last screen (about 1500 px at 56 px): the first %d is how many cards were reviewed, the second how many were missed and come back tomorrow.
    cformat!(tr("Done · %d reviewed, %d to repeat"), r.reviewed as i32, r.missed.len() as i32)
}

fn big_px() -> f32 {
    ui_title_size() * 2.0
}

/// Draws `text` centred in `r` at `px`: an Arabic-script word shaped right to left, anything else with the
/// Latin faces (wrapped to two lines).
fn draw_word(c: &mut Canvas, r: Rect, text: &str, px: f32, face: FontFace) {
    if text.chars().any(is_arabic_script) && text.chars().all(|ch| is_arabic_script(ch) || ch.is_whitespace() || ch.is_ascii_punctuation()) {
        let run = shape_rtl(text, px);
        let x = r.x + (r.w - run.width).max(0) / 2;
        let baseline = r.y + r.h / 2 + (px * 0.35) as i32;
        draw_run(c, &run, px, x, baseline, 0);
    } else {
        ui_text(c, face, px, px * 0.6, r, text, 2, true, 0);
    }
}

/// The screen's layout for a page `w`×`h` at `dpi`: (close, word, example, details, source, bottom buttons).
fn layout(w: i32, h: i32, dpi: f32) -> [Rect; 6] {
    let m = mm_to_px(8.0, dpi).round() as i32;
    let bh = mm_to_px(14.0, dpi).round() as i32;
    let close = Rect::new(w - m - bh, m, bh, bh);
    let word = Rect::new(m, m + bh + m, w - 2 * m, (big_px() * 2.6) as i32);
    let example = Rect::new(m, word.y + word.h, w - 2 * m, (ui_text_size() * 4.0) as i32);
    let details = Rect::new(m, example.y + example.h + m, w - 2 * m, (ui_text_size() * 7.0) as i32);
    let source = Rect::new(m, details.y + details.h, w - 2 * m, bh);
    let buttons = Rect::new(m, h - m - bh, w - 2 * m, bh);
    [close, word, example, details, source, buttons]
}

/// Draws the whole screen (white, then the card or the end line) and sets the hits; the rect it drew.
pub fn review_draw(r: &mut VocabReview, a: &mut App) -> Rect {
    hits_clear(&mut r.hits);
    let (w, h, dpi) = (a.w, a.h, a.dpi);
    let all = Rect::new(0, 0, w, h);
    if !r.open {
        return RECT_EMPTY;
    }
    let [close, word, example, details, source, buttons] = layout(w, h, dpi);
    let gap = mm_to_px(4.0, dpi).round() as i32;
    let c = &mut a.screen;
    canvas_fill(c, all, 255);
    ui_button_hollow(c, close, IconKind::Close, ButtonStyle::Plain);
    hits_add(&mut r.hits, close, VR_CLOSE, 0);
    // (Quiz page: a written quiz of the due words, left of Close)
    let qw = mm_to_px(40.0, dpi).round() as i32;
    let quiz = Rect::new(close.x - gap - qw, close.y, qw, close.h);
    // TRANSLATORS: the vocabulary review's button (about 470 px at 44 px): make a notebook page to write a quiz of the due words on.
    ui_button(c, quiz, IconKind::Pencil, tr("Quiz page"), ButtonStyle::Plain);
    hits_add(&mut r.hits, quiz, VR_QUIZ, 0);
    // TRANSLATORS: the vocabulary review screen's title (about 900 px at 56 px).
    ui_text(c, FontFace::Title, ui_title_size(), ui_title_size() * 0.7, Rect::new(word.x, close.y, quiz.x - word.x - gap, close.h), tr("Vocabulary review"), 1, false, 0);
    let current = review_current(r).cloned();
    let Some(card) = current else {
        draw_word(c, word, &review_summary(r), ui_title_size() * 1.2, FontFace::Title);
        // TRANSLATORS: the vocabulary review's button when the session is over (about 1500 px at 44 px).
        ui_button(c, buttons, IconKind::Close, tr("Close"), ButtonStyle::Primary);
        hits_add(&mut r.hits, buttons, VR_CLOSE, 0);
        return all;
    };
    draw_word(c, word, &card.word, big_px(), FontFace::Bold);
    if !card.example.is_empty() {
        draw_word(c, example, &card.example, ui_text_size() * 1.1, FontFace::Regular);
    }
    if r.revealed {
        let mut lines: Vec<String> = Vec::new();
        let mut head = card.sense.clone();
        if !card.pos.is_empty() {
            head = format!("({}) {}", card.pos, head);
        }
        lines.push(head);
        if !card.translation.is_empty() {
            lines.push(card.translation.clone());
        }
        let lh = details.h / 3;
        for (k, t) in lines.iter().enumerate() {
            draw_word(c, Rect::new(details.x, details.y + k as i32 * lh, details.w, lh), t, ui_text_size(), FontFace::Regular);
        }
        let (name, page) = notebook_source(&card.nb_id, card.page_id);
        let mut src = String::new();
        match page {
            // TRANSLATORS: the vocabulary review's source line (about 1500 px at 40 px), tapping it opens the page: %s is the notebook's name, %d the page number.
            Some(n) => csnprintf!(&mut src, 512, tr("From: %s, p. %d"), name.as_str(), n),
            // TRANSLATORS: the vocabulary review's source line (about 1500 px at 40 px), tapping it opens the page: %s is the notebook's name.
            None => csnprintf!(&mut src, 512, tr("From: %s"), name.as_str()),
        };
        ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, source, &src, 1, true, 0);
        hits_add(&mut r.hits, source, VR_SOURCE, 0);
        let bw = (buttons.w - gap) / 2;
        let missed = Rect::new(buttons.x, buttons.y, bw, buttons.h);
        let knew = Rect::new(buttons.x + buttons.w - bw, buttons.y, bw, buttons.h);
        // TRANSLATORS: the vocabulary review's buttons (about 800 px at 44 px each): the reader did not know the word.
        ui_button(c, missed, IconKind::Close, tr("Missed"), ButtonStyle::Plain);
        // TRANSLATORS: (see "Missed") the reader knew the word.
        ui_button(c, knew, IconKind::Check, tr("Knew it"), ButtonStyle::Primary);
        hits_add(&mut r.hits, missed, VR_MISSED, 0);
        hits_add(&mut r.hits, knew, VR_KNEW, 0);
    } else {
        // TRANSLATORS: the vocabulary review's button (about 1500 px at 44 px): show the word's meaning.
        ui_button(c, buttons, IconKind::Next, tr("Reveal"), ButtonStyle::Primary);
        hits_add(&mut r.hits, buttons, VR_REVEAL, 0);
    }
    if r.save_failed {
        // TRANSLATORS: a line on the vocabulary review (about 1500 px at 34 px) when the deck file could not be written.
        ui_text(c, FontFace::Regular, ui_text_size() * 0.8, ui_text_size() * 0.6, Rect::new(source.x, source.y + source.h, source.w, source.h), tr("Couldn't read or save the deck"), 1, true, 0);
    }
    all
}

/// The source notebook's name and the number (from 1) of page `page_id` in it, when the page is still there.
fn notebook_source(id: &str, page_id: u32) -> (String, Option<i32>) {
    let mut nb = NotebookInfo::default();
    if id.is_empty() || store_load_info(id, &mut nb) != 0 {
        return (id.to_string(), None);
    }
    let page = nb.page_ids.iter().position(|&p| p == page_id).map(|i| i as i32 + 1);
    (nb.name.as_str().to_string(), page)
}

/// Acts on a tapped control.
pub fn review_act(r: &mut VocabReview, id: i32) -> VrResult {
    match id {
        VR_CLOSE => {
            r.open = false;
            VrResult::Close
        }
        VR_QUIZ => VrResult::Quiz,
        VR_REVEAL => {
            r.revealed = true;
            VrResult::Changed
        }
        VR_KNEW | VR_MISSED => {
            review_answer(r, id == VR_KNEW);
            VrResult::Changed
        }
        VR_SOURCE => match review_current(r) {
            Some(c) if !c.nb_id.is_empty() => {
                let res = VrResult::OpenSource(c.nb_id.clone(), c.page_id);
                r.open = false;
                res
            }
            _ => VrResult::None,
        },
        _ => VrResult::None,
    }
}

/// A contact on the screen while the review is up. `dirty`: what it drew, refreshed (Ui) by the caller
/// when the result is None.
pub fn review_pointer(r: &mut VocabReview, a: &mut App, ev: &InEvent, dirty: &mut Rect) -> VrResult {
    *dirty = RECT_EMPTY;
    let ph = app_pointer_phase(ev);
    if !r.open || ph < 0 {
        return VrResult::None;
    }
    if ph == 0 {
        press_begin(&mut r.press, ev.x, ev.y, ev.t_ms);
        match hits_find(&r.hits, ev.x, ev.y).copied() {
            Some(h) => {
                r.pressed = h;
                r.has_pressed = true;
                app_press_feedback(a, h.r);
            }
            None => r.has_pressed = false,
        }
        return VrResult::None;
    }
    if !r.has_pressed {
        return VrResult::None;
    }
    press_move(&mut r.press, ev.x, ev.y);
    if ph == 1 {
        return VrResult::None;
    }
    r.has_pressed = false;
    let h = r.pressed;
    canvas_invert(&mut a.screen, h.r);
    *dirty = h.r;
    if touch_cancelled(ev) || !press_is_tap(&r.press, h.r) {
        return VrResult::None;
    }
    review_act(r, h.id)
}

/// The control at (x, y) by name, empty for none (`library.ui_at.X.Y`).
pub fn review_hit_name(r: &VocabReview, x: i32, y: i32) -> String {
    if !r.open {
        return String::new();
    }
    hits_find(&r.hits, x as f32, y as f32).and_then(|h| VR_NAMES.iter().find(|(id, _)| *id == h.id)).map_or(String::new(), |(_, n)| format!("vocab.{n}"))
}

/// The centre of a named control as last drawn (`tap library vocab.NAME`).
pub fn review_control_point(r: &VocabReview, name: &str) -> Option<(f32, f32)> {
    if !r.open {
        return None;
    }
    let id = VR_NAMES.iter().find(|(_, n)| *n == name)?.0;
    r.hits.h.iter().find(|h| h.id == id).map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

/// `library.vocab.KEY` (KEY: `word`, `revealed`, `left`, `reviewed`, `missed`); None while closed.
pub fn review_probe(r: &VocabReview, key: &str) -> Option<String> {
    if !r.open {
        return None;
    }
    match key {
        "word" => Some(review_current(r).map(|c| c.word.clone()).unwrap_or_default()),
        "revealed" => Some(if r.revealed { "yes" } else { "no" }.to_string()),
        "left" => Some(r.queue.len().to_string()),
        "reviewed" => Some(r.reviewed.to_string()),
        "missed" => Some(r.missed.len().to_string()),
        _ => None,
    }
}

/// Every control rect as last drawn, for tests (each must be a finger's size and none may overlap).
pub fn review_hit_rects(r: &VocabReview) -> Vec<Rect> {
    r.hits.h.iter().map(|h| h.r).collect()
}

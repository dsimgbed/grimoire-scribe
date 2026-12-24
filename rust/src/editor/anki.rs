//! Anki review inside the editor (fork: Anki).
//!
//! The "Anki review" notebook has one page on white image paper (the card is never written into it: the card is
//! painted over that paper by `anki_card::paper_paint`, from the registry `anki_card::paper_set` fills). The top
//! 40% of the page is the card, the writing area below it takes the owner's own pen, highlighter and eraser, and
//! a control band at the bottom holds the tool strip (Clear, Keep ink, Undo grade, Tray: the editor's own left panel
//! picks the pen, highlighter and eraser) and Show answer, then Again, Hard, Good, Easy. The card's header has a
//! Back arrow at its left. Back, as the browser gestures and keys do it (Go back, Back), ends the session like Back
//! to decks (with the tray up it closes the tray first); Go forward and the page-turn actions do nothing in review,
//! so the session notebook keeps its one page, and its places never enter the reading history (`anki_shortcut`,
//! `here_place`'s guard). Pen strokes that reach the band end there and a tap in the band never draws (`band_cuts`,
//! `live_clip`, `anki_down`, the same hook sites Snip's pinned card uses).
//!
//! Threads. The helper's review session (`AnkiSession`) lives on a thread of its own and is talked to through
//! channels: the UI thread never waits for it, and never drops it (its Drop can wait about 2 s). Cards are laid out
//! and their pictures decoded on a second thread with its own `PicPool`; the UI thread shows the previous paper until
//! the new one arrives. The thread that ends a session also starts a background Sync once the helper has let go of
//! the collection.
//!
//! Sound. A card's sounds play through `ReviewAudio` (anki_audio.rs, which talks to the player, audio.rs): the front's
//! when it shows and the answer's when it shows, as the deck's options say (`CardView.autoplay`, `replay_q`), and again
//! from the header's Play button (a tap while it plays stops it). A front that is only a sound has a centred Play hint on
//! the card. Grading, Undo, Back and the end of the session stop what plays; leaving and the end close the stream.
//! The button's look is the only thing audio redraws.
//!
//! Refresh: FAST only for live ink and the pressed button (the editor does the ink), UI for the band, the paper, and
//! the tray and Info sheets, one FULL every 10 cards to clear ghosting. Nothing flashes on a tap.

use super::*;
use crate::anki_audio::{replay_sounds, sounds_for, Note, ReviewAudio, Toast};
use crate::anki_card::{card_render, paper_set, CardPicture};
use crate::anki_decks::{anki_cache_get, anki_cache_set, anki_known_decks};
use crate::anki_info::{InfoSheet, IsResult};
use crate::anki_tray::{tray_add_async, tray_count, tray_forget_async, tray_jobs_done, wants_snapshot, TrayScope, TraySheet, TsResult};
use crate::anki_sync::*;
use crate::picwork::PicPool;
use crate::sandbox::mono_ms;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};

/// The Library folder and the cache key of the session notebook.
const FOLDER: &str = "Anki";
const NOTEBOOK_KEY: &str = "notebook";
const KEEP_KEY: &str = "keep_ink";
/// The card area's share of the page, in per cent.
const CARD_PERCENT: i32 = 40;
/// A FULL refresh after this many cards.
const FULL_EVERY: u32 = 10;

// control ids (hit ids; `anki_point` names them)
const B_BACK: i32 = 1;
const B_CLEAR: i32 = 4;
const B_KEEP: i32 = 5;
const B_UNDO: i32 = 6;
const B_TRAY: i32 = 7;
const B_SHOW: i32 = 8;
const B_AGAIN: i32 = 9;
const B_HARD: i32 = 10;
const B_GOOD: i32 = 11;
const B_EASY: i32 = 12;
const B_PREV: i32 = 13;
const B_NEXT: i32 = 14;
const B_DECKS: i32 = 15;
/// The header's Play button, and the Play hint on a front that is only a sound.
const B_PLAY: i32 = 16;
const B_HINT: i32 = 17;
/// The header's Info button (opens the card's extra info fields sheet).
const B_INFO: i32 = 18;
/// The Mistakes tray sheet's controls come after these: its own id plus this.
const TRAY_BASE: i32 = 1000;
/// The Info sheet's controls come after these: its own id plus this.
const INFO_BASE: i32 = 2000;

/// Bumped for every card shown and when the session ends: the render thread skips what is older.
static GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// The first card is on its way.
    #[default]
    Loading,
    Card,
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Front,
    Back,
    /// A message card (done, failed): its own text, one page.
    Text,
}

/// What the helper thread was asked and has not answered yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    Next,
    Answer(u8),
    Undo,
}

enum Cmd {
    Next,
    Answer { id: i64, rating: u8, ms: u32 },
    Undo,
    Quit { sync: bool },
}

enum Evt {
    Card(Result<Option<Box<CardView>>, AnkiError>),
    Answered(Result<(), AnkiError>),
    Undone(Result<i64, AnkiError>),
}

struct RenderReq {
    gen: u64,
    side: Side,
    page: usize,
    html: String,
    w: i32,
    h: i32,
    media: PathBuf,
}

struct RenderDone {
    gen: u64,
    side: Side,
    page: usize,
    pic: CardPicture,
}

#[derive(Default)]
pub(crate) struct AnkiReview {
    on: bool,
    nb: String,
    /// The page's white image paper, as the registry knows it.
    paper: u32,
    deck: i64,
    deck_name: String,
    phase: Phase,
    card: Option<CardView>,
    /// Cards answered in this session (an undo takes one back).
    reviewed: u32,
    /// The number of the card on show (1 for the first), set when it arrives.
    no: u32,
    /// The ratings the helper took, in order (the scenarios' `anki.answers`).
    answers: Vec<u8>,
    /// mono_ms when the front was drawn.
    shown_ms: u64,
    /// The side and page the card area is to show, and the pages that side takes.
    want: Option<(Side, usize)>,
    shown: Option<(Side, usize)>,
    pages: usize,
    side: Option<Side>,
    page: usize,
    /// Rendered pictures of the card on show (the registry holds the one in view).
    cache: Vec<(Side, usize, CardPicture)>,
    /// A card came: its front, when it arrives, clears the ink and redraws the whole page.
    fresh: bool,
    /// Cards shown since the last FULL refresh.
    since_full: u32,
    gen: u64,
    busy: Option<Busy>,
    keep: bool,
    /// Something was answered or undone: a Sync follows the session.
    touched: bool,
    msg: String,
    cmd_tx: Option<Sender<Cmd>>,
    evt_rx: Option<Receiver<Evt>>,
    req_tx: Option<Sender<RenderReq>>,
    done_rx: Option<Receiver<RenderDone>>,
    pressed: Option<(Rect, i32)>,
    press: Press,
    /// A contact that began on a control or the band is down.
    active: bool,
    /// The Mistakes tray: its scope (this deck and its subdecks, or all cards for a filtered deck), its sheet, the
    /// cards it holds (read when the review starts and when its writer finishes a job), the writer jobs counted so
    /// far, and the card whose snapshot the last answer made (an undo takes it back).
    scope: TrayScope,
    tray: TraySheet,
    info: InfoSheet,
    tray_n: usize,
    tray_jobs: u64,
    last_snap: Option<i64>,
    /// The session's sound, and how many sounds a stop or a grade cut (the scenarios' `anki.audio_stops`).
    audio: ReviewAudio,
    stops: u32,
}

fn mm(a: &App, v: f32) -> i32 {
    mm_to_px(v, a.dpi).round() as i32
}

// ---- strings ----

fn label(id: i32) -> &'static str {
    match id {
        // TRANSLATORS: Anki review's tool strip (a button about 250 px wide at 34 px): takes all the writing off the page.
        B_CLEAR => c_("anki", "Clear"),
        // TRANSLATORS: Anki review's tool strip (a button about 320 px wide at 34 px): when on, what was written stays on the page for the next card.
        B_KEEP => c_("anki", "Keep ink"),
        // TRANSLATORS: Anki review's tool strip (a button about 300 px wide at 34 px): takes back the last Again, Hard, Good or Easy given (Anki's undo; the ink is not touched).
        B_UNDO => c_("anki", "Undo grade"),
        // TRANSLATORS: Anki review's answer buttons (about 380 px wide at 44 px): shows the other side of the card.
        B_SHOW => c_("anki", "Show answer"),
        // TRANSLATORS: Anki's answer button (about 400 px wide at 44 px): the card was not remembered; it comes back soon.
        B_AGAIN => c_("anki", "Again"),
        // TRANSLATORS: Anki's answer button (about 400 px wide at 44 px): remembered with difficulty.
        B_HARD => c_("anki", "Hard"),
        // TRANSLATORS: Anki's answer button (about 400 px wide at 44 px): remembered.
        B_GOOD => c_("anki", "Good"),
        // TRANSLATORS: Anki's answer button (about 400 px wide at 44 px): remembered without effort.
        B_EASY => c_("anki", "Easy"),
        // TRANSLATORS: a button on the finished or failed Anki review (about 800 px wide at 44 px): back to the Library.
        B_DECKS => c_("anki", "Back to decks"),
        // TRANSLATORS: Anki review's hint on a card that is only a sound (a button about 500 px wide at 44 px, a play triangle at its left): plays the card's sound.
        B_HINT => c_("anki", "Play"),
        // TRANSLATORS: Anki review's header button (about 200 px wide at 34 px): opens the card's extra info fields sheet.
        B_INFO => c_("anki", "Info"),
        _ => "",
    }
}

/// The Mistakes tray's button: "Tray 3".
fn tray_label(n: usize) -> String {
    // TRANSLATORS: Anki review's tool strip (a button about 280 px wide at 34 px): the tray of cards answered wrong; %d is how many it holds.
    cformat!(tr("Tray %d"), n.min(i32::MAX as usize) as i32)
}

fn left_label(n: u32) -> String {
    // TRANSLATORS: Anki review's header (about 500 px at 34 px, after the deck's name): %d is how many cards are left to review today.
    cformat!(tr("%d left"), n.min(i32::MAX as u32) as i32)
}

fn done_label(n: u32) -> String {
    // TRANSLATORS: Anki review's last card (a heading, about 1200 px at 60 px): %d is how many cards were reviewed.
    cformat!(tr("Done · %d reviewed"), n.min(i32::MAX as u32) as i32)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn left_of(c: &CardView) -> u32 {
    c.counts.iter().fold(0u32, |n, &v| n.saturating_add(v))
}

// ---- the page's geometry ----

struct Geom {
    card: Rect,
    band: Rect,
    row1: Rect,
    row2: Rect,
    head: Rect,
}

/// Where the card area, the header and the band are on the screen (the page at rest: its width across, its
/// top at the screen's top). The band is the bottom of the page, ≈ 23 mm.
fn geom(a: &App) -> Option<Geom> {
    let s = a.ed.as_deref()?;
    let page = page_on_screen(a);
    if rect_is_empty(page) {
        return None;
    }
    let m = mm(a, 4.0);
    let pad = mm(a, 1.5);
    let (h1, h2) = (mm(a, 8.5), mm(a, 10.5));
    let band_h = pad + h1 + pad + h2 + pad;
    let bottom = (page.y + page.h).min(a.h);
    let band = Rect { x: page.x, y: bottom - band_h, w: page.w, h: band_h };
    let row1 = Rect { x: band.x + m, y: band.y + pad, w: band.w - 2 * m, h: h1 };
    let row2 = Rect { x: band.x + m, y: row1.y + h1 + pad, w: band.w - 2 * m, h: h2 };
    let ch = ((s.pgh * CARD_PERCENT / 100) as f32 * s.zoom).round() as i32;
    let card = Rect { x: page.x, y: page.y, w: page.w, h: ch.min((band.y - page.y).max(0)) };
    let head = Rect { x: card.x + mm(a, 12.0), y: card.y + mm(a, 5.0), w: card.w - 2 * mm(a, 12.0), h: mm(a, 7.5) };
    Some(Geom { card, band, row1, row2, head })
}

/// The page's own rect of the card area (page pixels), for drawing the paper again.
fn card_page_rect(s: &EditorState) -> Rect {
    Rect { x: 0, y: 0, w: s.pgw, h: s.pgh * CARD_PERCENT / 100 }
}

/// The sounds Play replays on the side on show: the front's, or the answer's (with the question's, as the deck says).
/// Empty on a message card.
fn side_sounds(st: &AnkiReview) -> Vec<String> {
    match (st.phase, st.side, st.card.as_ref()) {
        (Phase::Card, Some(Side::Front), Some(c)) => replay_sounds(c, false),
        (Phase::Card, Some(Side::Back), Some(c)) => replay_sounds(c, true),
        _ => Vec::new(),
    }
}

/// Whether the header has a Play button: the side has sounds and this device can play them.
fn play_shown(st: &AnkiReview) -> bool {
    st.audio.available() && !side_sounds(st).is_empty()
}

/// Whether the front is only a sound (no words, no picture): the card area would be blank, so it gets a Play hint.
fn hint_shown(st: &AnkiReview) -> bool {
    let Some(c) = st.card.as_ref().filter(|_| st.phase == Phase::Card && st.side == Some(Side::Front) && !st.fresh) else { return false };
    matches!(st.shown, Some((Side::Front, _)))
        && st.audio.available()
        && !c.sounds_q.is_empty()
        && plain_text(&c.q).is_empty()
        && !c.q.to_ascii_lowercase().contains("<img")
}

/// The Play button's place: at the header's right, left of the pager when there is one.
fn play_rect(a: &App, g: &Geom, st: &AnkiReview) -> Rect {
    let b = g.head.h;
    let right = if st.phase == Phase::Card && st.pages > 1 { g.head.x + g.head.w - 2 * b - mm(a, 14.0) - mm(a, 2.0) } else { g.head.x + g.head.w };
    Rect { x: right - b, y: g.head.y, w: b, h: b }
}

/// The Play hint's place: the middle of the card area.
fn hint_rect(a: &App, g: &Geom) -> Rect {
    let (w, h) = (mm(a, 60.0), mm(a, 18.0));
    Rect { x: g.card.x + (g.card.w - w) / 2, y: g.card.y + (g.card.h - h) / 2, w, h }
}

/// Whether the header has an Info button: showing the answer of a card that has info fields.
fn info_shown(st: &AnkiReview) -> bool {
    st.phase == Phase::Card
        && st.side == Some(Side::Back)
        && st.card.as_ref().is_some_and(|c| !c.info.is_empty())
}

/// The Info button's place: in the header between the title and the Play button (or pager), >= 9 mm.
fn info_rect(a: &App, g: &Geom, st: &AnkiReview) -> Rect {
    let right = if play_shown(st) {
        play_rect(a, g, st).x - mm(a, 2.0)
    } else if st.phase == Phase::Card && st.pages > 1 {
        g.head.x + g.head.w - 2 * g.head.h - mm(a, 14.0) - mm(a, 2.0)
    } else {
        g.head.x + g.head.w
    };
    let h = g.head.h.max(mm(a, 9.0));
    let w = mm(a, 16.0).max(h).max(ui_button_need_w(h, IconKind::None, label(B_INFO), ButtonStyle::Plain));
    let y = (g.head.y + g.head.h - h).max(g.card.y);
    Rect { x: right - w, y, w, h }
}

/// The header band including the >= 9 mm Info button's vertical extent.
fn head_band(a: &App, g: &Geom) -> Rect {
    let h = g.head.h.max(mm(a, 9.0));
    let y = (g.head.y + g.head.h - h).max(g.card.y);
    Rect { x: g.head.x, y, w: g.head.w, h }
}

/// Every control now: (id, rect). Row 1 is the tool strip, row 2 the answer buttons, the header the Back arrow and the pager.
fn controls(a: &App) -> Vec<(i32, Rect)> {
    let Some(s) = a.ed.as_deref() else { return Vec::new() };
    let st = &s.anki;
    if st.info.open {
        // (the Info sheet is over everything: its controls are the only ones)
        return st.info.controls().iter().map(|(id, r)| (INFO_BASE + id, *r)).collect();
    }
    if st.tray.open {
        // (the tray's sheet is over everything: its controls are the only ones)
        return st.tray.controls().iter().map(|(id, r)| (TRAY_BASE + id, *r)).collect();
    }
    let Some(g) = geom(a) else { return Vec::new() };
    let mut v: Vec<(i32, Rect)> = Vec::new();
    let gap = mm(a, 2.0);
    let weights: [(i32, f32); 4] = [(B_CLEAR, 1.0), (B_KEEP, 1.3), (B_UNDO, 1.5), (B_TRAY, 1.2)];
    let total: f32 = weights.iter().map(|w| w.1).sum();
    let room = (g.row1.w - (weights.len() as i32 - 1) * gap) as f32;
    let mut x = g.row1.x;
    for (i, (id, wt)) in weights.iter().enumerate() {
        let w = if i == weights.len() - 1 { g.row1.x + g.row1.w - x } else { (room * wt / total).round() as i32 };
        v.push((*id, Rect { x, y: g.row1.y, w, h: g.row1.h }));
        x += w + gap;
    }
    match st.phase {
        Phase::Card if st.side == Some(Side::Front) => v.push((B_SHOW, g.row2)),
        Phase::Card => {
            let w = (g.row2.w - 3 * gap) / 4;
            for (i, id) in [B_AGAIN, B_HARD, B_GOOD, B_EASY].into_iter().enumerate() {
                v.push((id, Rect { x: g.row2.x + i as i32 * (w + gap), y: g.row2.y, w, h: g.row2.h }));
            }
        }
        Phase::Done | Phase::Failed => v.push((B_DECKS, g.row2)),
        Phase::Loading => {}
    }
    // (the header's Back arrow, at its left)
    v.push((B_BACK, Rect { x: g.head.x, y: g.head.y, w: g.head.h, h: g.head.h }));
    if info_shown(st) {
        v.push((B_INFO, info_rect(a, &g, st)));
    }
    if play_shown(st) {
        v.push((B_PLAY, play_rect(a, &g, st)));
    }
    if hint_shown(st) {
        v.push((B_HINT, hint_rect(a, &g)));
    }
    if st.phase == Phase::Card && st.pages > 1 {
        let b = g.head.h;
        v.push((B_NEXT, Rect { x: g.head.x + g.head.w - b, y: g.head.y, w: b, h: b }));
        v.push((B_PREV, Rect { x: g.head.x + g.head.w - 2 * b - mm(a, 14.0), y: g.head.y, w: b, h: b }));
    }
    v
}

fn pager_text_rect(a: &App) -> Option<Rect> {
    let g = geom(a)?;
    let b = g.head.h;
    Some(Rect { x: g.head.x + g.head.w - b - mm(a, 14.0), y: g.head.y, w: mm(a, 14.0), h: b })
}

/// Where the header's deck name and count go: between the Back arrow and the Play button and pager.
fn title_rect(a: &App) -> Option<Rect> {
    let g = geom(a)?;
    let st = &a.ed.as_deref()?.anki;
    let mut right = if st.phase == Phase::Card && st.pages > 1 { g.head.x + g.head.w - 2 * g.head.h - mm(a, 14.0) - mm(a, 2.0) } else { g.head.x + g.head.w };
    if play_shown(st) {
        right = play_rect(a, &g, st).x - mm(a, 2.0);
    }
    if info_shown(st) {
        right = info_rect(a, &g, st).x - mm(a, 2.0);
    }
    let left = g.head.x + g.head.h + mm(a, 2.0);
    Some(Rect { x: left, y: g.head.y, w: (right - left).max(0), h: g.head.h })
}

// ---- the notebook ----

/// The session notebook's id: the one the cache names, or a new "Anki review" in the Library folder `Anki` when
/// there is none (the owner deleted it). Its page's paper is made the white image paper every time (cheap).
pub fn anki_session_notebook() -> Result<String, String> {
    let mut nb = NotebookInfo::default();
    let kept = anki_cache_get(NOTEBOOK_KEY).filter(|id| !id.is_empty() && store_load_info(id, &mut nb) == 0);
    if kept.is_none() {
        nb = NotebookInfo::default();
        let _ = store_add_folder(FOLDER);
        // TRANSLATORS: the name of the notebook Anki review writes on (a Library card, about 600 px at 40 px).
        if store_create(tr("Anki review"), FOLDER, PAPER_BLANK, &mut nb) != 0 {
            return Err("anki: cannot make the review notebook".to_string());
        }
        anki_cache_set(NOTEBOOK_KEY, nb.id.as_str());
    }
    // (one page: the two-finger page turns once added pages to it; their ink was scratch)
    while nb.npages() > 1 && store_delete_page(&mut nb, 1) == 0 {}
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(&nb, &mut w, &mut h);
    let white = vec![255u8; (w.max(1) as usize) * (h.max(1) as usize)];
    crate::vocab_quiz::put_picture(&mut nb, 0, &crate::ai_answers::encode_png_gray(&white, w, h))?;
    Ok(nb.id.as_str().to_string())
}

// ---- threads ----

/// How long a review waits for a sync that holds the collection (the helper's lock) before it gives up.
const BUSY_WAIT_MS: u64 = 120_000;

/// Starts the helper's session, waiting while another of its commands (a background Sync the deck list or the last
/// session started) holds the collection: the helper refuses a second writer with Busy, and the review begins once
/// the sync is over instead of stopping.
fn start_waiting(deck: i64) -> Result<AnkiSession, AnkiError> {
    let t0 = std::time::Instant::now();
    loop {
        match AnkiSession::start(deck) {
            Err(AnkiError::Busy) if (t0.elapsed().as_millis() as u64) < BUSY_WAIT_MS => {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            r => return r,
        }
    }
}

fn session_thread(deck: i64, rx: Receiver<Cmd>, tx: Sender<Evt>) {
    let mut sess: Option<Result<AnkiSession, AnkiError>> = None;
    while let Ok(cmd) = rx.recv() {
        if let Cmd::Quit { sync } = cmd {
            if let Some(Ok(s)) = sess.take() {
                s.quit();
            }
            // (the helper has let go of the collection now: a Sync can take it)
            if sync && !anki_bg_busy() {
                // (the deck list's own Sync, finished and never collected, would refuse a new job: its answer
                // only said the list was fresh, and this Sync is the newer one)
                let _ = anki_bg_poll();
                anki_bg_start(AnkiBgJob::Sync);
            }
            return;
        }
        let s = sess.get_or_insert_with(|| start_waiting(deck));
        let evt = match (s, cmd) {
            (Ok(s), Cmd::Next) => Evt::Card(s.next().map(|o| o.map(Box::new))),
            (Ok(s), Cmd::Answer { id, rating, ms }) => Evt::Answered(s.answer(id, rating, ms)),
            (Ok(s), Cmd::Undo) => Evt::Undone(s.undo()),
            (Err(e), Cmd::Next) => Evt::Card(Err(e.clone())),
            (Err(e), Cmd::Answer { .. }) => Evt::Answered(Err(e.clone())),
            (Err(e), Cmd::Undo) => Evt::Undone(Err(e.clone())),
            (_, Cmd::Quit { .. }) => return,
        };
        if tx.send(evt).is_err() {
            return;
        }
    }
    // (the screen let go without saying quit: the session's Drop says it)
}

fn render_thread(rx: Receiver<RenderReq>, tx: Sender<RenderDone>) {
    let mut pool = PicPool::new();
    while let Ok(req) = rx.recv() {
        if req.gen != GEN.load(Ordering::Relaxed) {
            continue;
        }
        let pic = card_render(&req.html, &req.media, req.w, req.h, req.page, &mut pool);
        if tx.send(RenderDone { gen: req.gen, side: req.side, page: req.page, pic }).is_err() {
            return;
        }
    }
}

// ---- starting and ending ----

/// The deck list's hand-off: opens the review notebook in the editor and starts the helper's session over `deck_id`
/// (named `deck_name`, `A::B` in full).
pub fn anki_review_start(a: &mut App, deck_id: i64, deck_name: &str) {
    if !anki_available() {
        return;
    }
    anki_close(a);
    let id = match anki_session_notebook() {
        Ok(id) => id,
        Err(e) => {
            qlog!("%s", e.as_str());
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): Anki review could not make or open the notebook it writes on.
            app_toast(a, tr("Couldn't open the Anki review notebook"), 4000);
            return;
        }
    };
    // (the notebook's place is not noted in the reading history, and the places of earlier sessions leave it)
    ed(a).nav_quiet = true;
    editor_open_notebook(a, &id);
    ed(a).nav_quiet = false;
    {
        let h = navh_mut(ed(a));
        if h.forget_nb(&id) {
            crate::navhistory::nav_history_save(h);
        }
    }
    let (opened, paper) = a.ed.as_deref().map_or((false, 0), |s| (s.open && s.nb.id.as_str() == id, s.open_page().map_or(0, |p| p.paper.0)));
    if !opened || paper == 0 {
        return;
    }
    let keep = anki_cache_get(KEEP_KEY).is_some_and(|v| v == "1");
    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let (evt_tx, evt_rx) = channel::<Evt>();
    let (req_tx, req_rx) = channel::<RenderReq>();
    let (done_tx, done_rx) = channel::<RenderDone>();
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let ok = std::thread::Builder::new().name("anki-review".into()).spawn(move || session_thread(deck_id, cmd_rx, evt_tx)).is_ok()
        && std::thread::Builder::new().name("anki-render".into()).spawn(move || render_thread(req_rx, done_tx)).is_ok();
    if !ok {
        app_toast(a, tr("Couldn't open the Anki review notebook"), 4000);
        GEN.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let known = anki_known_decks();
    let scope = TrayScope {
        deck: deck_name.to_string(),
        all: known.as_ref().is_some_and(|rows| rows.iter().any(|r| r.id == deck_id && r.filtered)),
        known: known.map(|rows| rows.into_iter().map(|r| r.name).collect()).unwrap_or_default(),
    };
    {
        let s = ed(a);
        s.anki = AnkiReview {
            on: true,
            nb: id,
            paper,
            deck: deck_id,
            deck_name: deck_name.to_string(),
            keep,
            gen,
            busy: Some(Busy::Next),
            scope,
            audio: ReviewAudio::new(), // fork: audio
            cmd_tx: Some(cmd_tx),
            evt_rx: Some(evt_rx),
            req_tx: Some(req_tx),
            done_rx: Some(done_rx),
            ..AnkiReview::default()
        };
    }
    // (a first Next starts the helper's session; the page is as the last review left it unless Keep ink)
    if let Some(tx) = &ed_ref(a).anki.cmd_tx {
        let _ = tx.send(Cmd::Next);
    }
    if !keep && clear_strokes(a) {
        draw_page(a, Rect { x: 0, y: 0, w: ed_ref(a).pgw, h: ed_ref(a).pgh });
    }
    {
        // (the cards the tray holds from earlier sessions; the writer's finished jobs are counted from here)
        let st = &mut ed(a).anki;
        st.tray_n = tray_count(&st.scope);
        st.tray_jobs = tray_jobs_done();
    }
    let all = Rect { x: 0, y: 0, w: a.w, h: a.h };
    compose(a, all);
    app_invalidate(a, all, RefreshMode::Ui);
}

/// Ends the session (leaving the notebook, Back to decks, a second review): the helper is told to quit on its
/// thread, which then starts a Sync when Wi-Fi is not known to be off and something was answered.
pub(super) fn anki_close(a: &mut App) {
    let Some(s) = a.ed.as_deref_mut() else { return };
    if !s.anki.on {
        return;
    }
    let mut st = std::mem::take(&mut s.anki);
    st.info.close();
    st.tray.close();
    st.audio.end(); // (the sound stops, the stream closes, the player is reaped on its own thread) // fork: audio
    GEN.fetch_add(1, Ordering::Relaxed);
    paper_set(&st.nb, PaperKind(st.paper), None);
    let sync = st.touched && wifi_may_be_up();
    if let Some(tx) = &st.cmd_tx {
        let _ = tx.send(Cmd::Quit { sync });
    }
    // (the channels drop with `st`: the render thread's recv fails and it ends; the session thread is on its own)
}

fn wifi_may_be_up() -> bool {
    match wifi_status() {
        Some(w) => w.wireless && w.enabled && w.connected != Some(false),
        None => true,
    }
}

// ---- cards ----

fn send_render(a: &mut App, side: Side, page: usize, html: String) {
    let (w, h) = (ed_ref(a).pgw, ed_ref(a).pgh * CARD_PERCENT / 100);
    let st = &ed_ref(a).anki;
    let req = RenderReq { gen: st.gen, side, page, html, w, h, media: anki_media_dir() };
    if let Some(tx) = &st.req_tx {
        let _ = tx.send(req);
    }
}

fn side_html(st: &AnkiReview, side: Side) -> Option<String> {
    let c = st.card.as_ref()?;
    Some(if side == Side::Back { c.a.clone() } else { c.q.clone() })
}

/// A new card (or the first): its front and its back are laid out ahead, on the render thread.
fn show_card(a: &mut App, c: CardView) {
    if ed_ref(a).anki.info.open {
        info_close(a);
    }
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let keep = ed_ref(a).anki.keep;
        let st = &mut ed(a).anki;
        st.gen = gen;
        st.busy = None;
        st.phase = Phase::Card;
        st.side = Some(Side::Front);
        st.page = 0;
        st.pages = 1;
        st.want = Some((Side::Front, 0));
        st.cache.clear();
        st.fresh = true;
        st.shown_ms = mono_ms();
        st.no = st.reviewed + 1;
        st.card = Some(c);
        if !keep {
            clear_strokes(a);
        }
    }
    for side in [Side::Front, Side::Back] {
        if let Some(html) = side_html(&ed_ref(a).anki, side) {
            send_render(a, side, 0, html);
        }
    }
    // (the first card with sounds looks for the earbuds and arms the stream; the front plays when the deck says)
    let note = {
        let st = &mut ed(a).anki;
        let any = st.card.as_ref().is_some_and(|c| !c.sounds_q.is_empty() || !c.sounds_a.is_empty());
        st.audio.start(any);
        match st.card.as_ref().filter(|c| c.autoplay) {
            Some(c) => st.audio.play(sounds_for(c, false), false),
            None => Note::default(),
        }
    };
    audio_apply(a, note);
}

/// A card made of a message (the end, or why the review could not go on).
fn show_text(a: &mut App, phase: Phase, html: String) {
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let st = &mut ed(a).anki;
        st.gen = gen;
        st.busy = None;
        st.phase = phase;
        st.side = Some(Side::Text);
        st.page = 0;
        st.pages = 1;
        st.want = Some((Side::Text, 0));
        st.cache.clear();
        st.fresh = true;
    }
    send_render(a, Side::Text, 0, html);
}

fn show_failed(a: &mut App, e: &AnkiError) {
    if ed_ref(a).anki.info.open {
        info_close(a);
    }
    // TRANSLATORS: the heading of Anki review's card when the review could not go on (about 1200 px at 60 px).
    let title = tr("The review stopped");
    let msg = e.message();
    ed(a).anki.msg = msg.clone();
    ed(a).anki.audio.end();
    show_text(a, Phase::Failed, format!("<p><b>{}</b></p><p>{}</p>", esc(title), esc(&msg)));
}

fn show_done(a: &mut App) {
    if ed_ref(a).anki.info.open {
        info_close(a);
    }
    let n = ed_ref(a).anki.reviewed;
    ed(a).anki.card = None;
    ed(a).anki.audio.end();
    show_text(a, Phase::Done, format!("<p><b>{}</b></p>", esc(&done_label(n))));
}

/// The card's front as plain words: its tags off, a few entities decoded, white space as single spaces.
fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len().min(2000));
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            _ => out.push(ch),
        }
        if out.len() > 4000 {
            break;
        }
    }
    let out = out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the Mistakes tray takes once the helper has the answer and before the ink is cleared: when the page holds
/// highlighter ink, the card as shown (the side's pixels) and every stroke go to the tray's writer thread. Pen ink alone
/// keeps nothing, whatever the rating (the owner's rule).
fn before_answer_clear(a: &mut App, card: &CardView, _rating: u8) {
    ed(a).anki.last_snap = None;
    let s = ed_ref(a);
    let s_ok = s.nb.id.as_str() == s.anki.nb;
    let Some(page) = s.open_page().filter(|_| s_ok) else { return };
    // (a cheap look first: most cards have no highlighter ink, and the strokes are cloned only for those that do)
    if !page.strokes.iter().any(|k| HIGHLIGHTER_TIPS.contains(&k.tool)) {
        return;
    }
    let strokes: Vec<Stroke> = page.strokes.iter().map(|k| (**k).clone()).collect();
    if !wants_snapshot(&strokes) {
        return;
    }
    let st = &s.anki;
    let shown = st.shown.or(st.want);
    let Some(pic) = shown.and_then(|(sd, pg)| st.cache.iter().find(|(c_sd, c_pg, _)| *c_sd == sd && *c_pg == pg)).map(|(_, _, p)| p) else { return };
    let front = plain_text(&card.q);
    if tray_add_async(card.id, card.deck.as_deref().unwrap_or(&st.deck_name), &front, &pic.gray, pic.w, pic.h, &strokes) {
        ed(a).anki.last_snap = Some(card.id);
    }
}

/// The page's strokes taken off, silently (no undo step, no redraw): true when there were any. The next draw of the
/// page shows it.
fn clear_strokes(a: &mut App) -> bool {
    let s = ed(a);
    // (only ever the review notebook's ink: never a page of a notebook the owner opened another way)
    if s.nb.id.as_str() != s.anki.nb {
        return false;
    }
    let Some(ip) = s.page_ix() else { return false };
    let Some(page) = s.hist[ip].page.as_deref_mut() else { return false };
    if page.strokes.is_empty() {
        return false;
    }
    page.strokes.clear();
    history_clear(&mut s.hist[ip].h);
    mark_changed(s);
    s.boxes.stale = true;
    true
}

/// The card area (and, with `whole`, the writing area too: the ink changed) drawn again from the page and shown.
fn repaint(a: &mut App, whole: bool) {
    let Some(g) = geom(a) else { return };
    let s = ed_ref(a);
    let page_r = if whole { Rect { x: 0, y: 0, w: s.pgw, h: s.pgh } } else { card_page_rect(s) };
    draw_page(a, page_r);
    let r = if whole { Rect { x: g.card.x, y: g.card.y, w: g.card.w, h: g.band.y - g.card.y } } else { g.card };
    compose(a, r);
    let full = ed_ref(a).anki.since_full >= FULL_EVERY;
    if full {
        ed(a).anki.since_full = 0;
        compose_all(a, RefreshMode::Full);
    } else {
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

/// Puts the wanted side on the paper when it has been rendered.
fn show_paper(a: &mut App) {
    let Some((side, page)) = ed_ref(a).anki.want else { return };
    if ed_ref(a).anki.shown == Some((side, page)) && !ed_ref(a).anki.fresh {
        return;
    }
    let st = &mut ed(a).anki;
    let Some(i) = st.cache.iter().position(|(sd, pg, _)| *sd == side && *pg == page) else { return };
    let pic = st.cache[i].2.clone();
    st.pages = pic.pages.max(1);
    let (nb, kind) = (st.nb.clone(), PaperKind(st.paper));
    let fresh = std::mem::take(&mut st.fresh);
    st.shown = Some((side, page));
    if fresh && side == Side::Front {
        st.shown_ms = mono_ms();
        st.since_full += 1;
    }
    paper_set(&nb, kind, Some(pic));
    repaint(a, fresh);
    if fresh {
        // (the band may differ now: Show answer, or the pager)
        redraw_band(a);
    }
}

fn redraw_band(a: &mut App) {
    if let Some(g) = geom(a) {
        let r = rect_union(g.band, head_band(a, &g));
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

// ---- the tick ----

pub(super) fn anki_tick(a: &mut App, _now: u32) {
    if !ed_ref(a).anki.on {
        return;
    }
    // (a stroke or a press in progress: what came waits for it to end)
    if !matches!(ed_ref(a).owner, Owner::None | Owner::Anki) {
        return;
    }
    while let Some(evt) = ed_ref(a).anki.evt_rx.as_ref().and_then(|r| r.try_recv().ok()) {
        on_event(a, evt);
        if !ed_ref(a).anki.on {
            return;
        }
    }
    while let Some(done) = ed_ref(a).anki.done_rx.as_ref().and_then(|r| r.try_recv().ok()) {
        on_rendered(a, done);
    }
    if ed_ref(a).anki.on {
        let note = ed(a).anki.audio.tick();
        audio_apply(a, note);
    }
    if ed_ref(a).anki.on {
        tray_tick(a);
    }
    if ed_ref(a).anki.on {
        info_tick(a);
    }
}

fn on_rendered(a: &mut App, d: RenderDone) {
    let st = &mut ed(a).anki;
    if d.gen != st.gen {
        return;
    }
    if !st.cache.iter().any(|(sd, pg, _)| *sd == d.side && *pg == d.page) {
        st.cache.push((d.side, d.page, d.pic));
    }
    show_paper(a);
}

fn on_event(a: &mut App, evt: Evt) {
    match evt {
        Evt::Card(Ok(Some(c))) => {
            ed(a).anki.busy = None;
            show_card(a, *c);
        }
        Evt::Card(Ok(None)) => {
            ed(a).anki.busy = None;
            show_done(a);
        }
        Evt::Card(Err(e)) => show_failed(a, &e),
        Evt::Answered(Ok(())) => {
            let Some(Busy::Answer(rating)) = ed_ref(a).anki.busy else { return };
            let card = ed_ref(a).anki.card.clone();
            {
                let st = &mut ed(a).anki;
                st.answers.push(rating);
                st.reviewed += 1;
                st.touched = true;
            }
            if let Some(c) = &card {
                before_answer_clear(a, c, rating);
            }
            ask_next(a);
        }
        Evt::Answered(Err(e)) => {
            ed(a).anki.busy = None;
            app_toast(a, &e.message(), 5000);
            redraw_band(a);
        }
        Evt::Undone(Ok(id)) => {
            {
                let st = &mut ed(a).anki;
                st.reviewed = st.reviewed.saturating_sub(1);
                st.touched = true;
                // (the answer is taken back: the snapshot it made goes too)
                if st.last_snap.take() == Some(id) {
                    tray_forget_async(id);
                }
            }
            ask_next(a);
        }
        Evt::Undone(Err(e)) => {
            ed(a).anki.busy = None;
            app_toast(a, &e.message(), 5000);
            redraw_band(a);
        }
    }
}

fn ask_next(a: &mut App) {
    let st = &mut ed(a).anki;
    st.busy = Some(Busy::Next);
    if let Some(tx) = &st.cmd_tx {
        let _ = tx.send(Cmd::Next);
    }
}

// ---- the controls ----

fn grade(a: &mut App, rating: u8) {
    let st = &mut ed(a).anki;
    let Some(card) = st.card.as_ref() else { return };
    if st.busy.is_some() || st.phase != Phase::Card || st.side == Some(Side::Front) {
        return;
    }
    let ms = mono_ms().saturating_sub(st.shown_ms).min(u64::from(u32::MAX)) as u32;
    let id = card.id;
    st.busy = Some(Busy::Answer(rating));
    if let Some(tx) = &st.cmd_tx {
        let _ = tx.send(Cmd::Answer { id, rating, ms });
    }
    if ed_ref(a).anki.info.open {
        info_close(a);
    }
    audio_stop(a); // (a sound that is still playing is cut, and the next card's does not overlap it) // fork: audio
}

// ---- sound ----

/// What a call on the session's audio asks of the screen: its toast, and the Play button drawn again.
fn audio_apply(a: &mut App, note: Note) {
    match note.toast {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): no Bluetooth headphones are connected to the Kindle, so a card's sound has nowhere to go.
        Some(Toast::NoHeadphones) => app_toast(a, tr("Connect headphones in the Kindle's Bluetooth settings"), 4000),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the Kindle's sound output failed during Anki review; turning Bluetooth off and on in the Kindle's settings usually brings it back.
        Some(Toast::Stopped) => app_toast(a, tr("Audio stopped working: try turning Bluetooth off and on"), 4000),
        None => {}
    }
    if note.changed {
        audio_refresh(a);
    }
}

/// The Play button and the hint drawn again (their look follows whether a sound plays): those rects only.
fn audio_refresh(a: &mut App) {
    for (id, r) in controls(a) {
        if id == B_PLAY || id == B_HINT {
            compose(a, r);
            app_invalidate(a, r, RefreshMode::Ui);
        }
    }
}

/// Silences what plays (a grade, Undo, a tap on Play while it plays).
fn audio_stop(a: &mut App) {
    let st = &mut ed(a).anki;
    let note = st.audio.stop();
    if note.changed {
        st.stops += 1;
    }
    audio_apply(a, note);
}

/// A tap on Play (the header's or the hint): stops what plays, or plays the side's sounds.
fn play_tap(a: &mut App) {
    if ed_ref(a).anki.audio.playing() {
        audio_stop(a);
        return;
    }
    let names = side_sounds(&ed_ref(a).anki);
    let note = ed(a).anki.audio.play(names, true);
    audio_apply(a, note);
}

fn show_answer(a: &mut App) {
    let st = &mut ed(a).anki;
    if st.phase != Phase::Card || st.side != Some(Side::Front) || st.busy.is_some() {
        return;
    }
    st.side = Some(Side::Back);
    st.page = 0;
    st.pages = 1;
    st.want = Some((Side::Back, 0));
    // (like Anki, the answer silences what still plays, a front sound, then plays its own sounds if any)
    audio_stop(a);
    let st = &mut ed(a).anki;
    let note = match st.card.as_ref().filter(|c| c.autoplay) {
        Some(c) => st.audio.play(sounds_for(c, true), false),
        None => Note::default(),
    };
    show_paper(a);
    redraw_band(a);
    audio_apply(a, note);
}

fn page_to(a: &mut App, delta: i32) {
    let (side, page, pages) = {
        let st = &ed_ref(a).anki;
        (st.side, st.page, st.pages)
    };
    let Some(side) = side.filter(|_| pages > 1) else { return };
    let next = (page as i32 + delta).clamp(0, pages as i32 - 1) as usize;
    if next == page {
        return;
    }
    ed(a).anki.page = next;
    ed(a).anki.want = Some((side, next));
    let cached = ed_ref(a).anki.cache.iter().any(|(sd, pg, _)| *sd == side && *pg == next);
    if !cached {
        if let Some(html) = side_html(&ed_ref(a).anki, side) {
            send_render(a, side, next, html);
        }
    }
    show_paper(a);
    redraw_band(a);
}

/// Whether a review is on (the reading history leaves its notebook out).
pub(super) fn anki_on(s: &EditorState) -> bool {
    s.anki.on
}

/// Back to decks: the Library, then its Anki deck list again (where the review began). The header's Back arrow, the
/// Back to decks button and the Back actions (`anki_shortcut`) all end here.
fn anki_leave(a: &mut App) {
    if ed_ref(a).anki.info.open {
        info_close(a);
    }
    panel_act(a, Hit { id: P_LIBRARY, ..Default::default() });
    if a.scr == ScreenId::Library {
        crate::library::library_open_anki_decks(a); // fork: Anki
    }
}

/// What a shortcut action (a key, a controller, a touch gesture) does in review, called by the editor once no sheet,
/// selection or menu is in front of the page. Go back and Back close the Info or tray sheet first, otherwise leave like
/// Back to decks. Page turns turn the Info sheet's pages when it is open, and otherwise (with Go forward and new pages)
/// are taken and do nothing: the session notebook keeps its one page and the reading history never moves. False for
/// every other action (and when no review is on, or something is in front).
pub(super) fn anki_shortcut(a: &mut App, action: i32) -> bool {
    let Some(s) = a.ed.as_deref().filter(|s| s.anki.on) else { return false };
    if sheet_open(s) || s.sel.state != SelState::Off || s.lm.state != LmState::Off || front_menu(s) != 0 {
        return false;
    }
    match action {
        SHORTCUT_GO_BACK | SHORTCUT_BACK => {
            if s.anki.info.open {
                info_close(a);
            } else if s.anki.tray.open {
                tray_close(a);
            } else {
                anki_leave(a);
            }
            true
        }
        SHORTCUT_NEXT_PAGE => {
            if s.anki.info.open {
                info_turn(a, 1);
            }
            true
        }
        SHORTCUT_PREV_PAGE => {
            if s.anki.info.open {
                info_turn(a, -1);
            }
            true
        }
        SHORTCUT_GO_FORWARD | SHORTCUT_NEW_PAGE | SHORTCUT_NEW_PAGES => true,
        _ => false,
    }
}

fn tap(a: &mut App, id: i32) {
    let (info_open_now, tray_open_now) = {
        let st = &ed_ref(a).anki;
        (st.info.open, st.tray.open)
    };
    if info_open_now {
        if let Some(sub) = id.checked_sub(INFO_BASE).filter(|&i| i >= 0) {
            info_tap(a, sub);
        }
        return;
    }
    if tray_open_now {
        if let Some(sub) = id.checked_sub(TRAY_BASE).filter(|&i| i >= 0) {
            tray_tap(a, sub);
        }
        return;
    }
    match id {
        B_BACK | B_DECKS => anki_leave(a),
        B_CLEAR => {
            if clear_strokes(a) {
                repaint(a, true);
            }
        }
        B_KEEP => {
            let on = !ed_ref(a).anki.keep;
            ed(a).anki.keep = on;
            anki_cache_set(KEEP_KEY, if on { "1" } else { "0" });
            redraw_band(a);
        }
        B_UNDO => {
            let st = &mut ed(a).anki;
            if st.busy.is_none() && st.reviewed > 0 && matches!(st.phase, Phase::Card | Phase::Done) {
                st.busy = Some(Busy::Undo);
                if let Some(tx) = &st.cmd_tx {
                    let _ = tx.send(Cmd::Undo);
                }
                if ed_ref(a).anki.info.open {
                    info_close(a);
                }
                audio_stop(a);
            }
        }
        B_PLAY | B_HINT => play_tap(a),
        B_INFO => info_open(a),
        B_TRAY => tray_open(a),
        B_SHOW => show_answer(a),
        B_AGAIN => grade(a, 1),
        B_HARD => grade(a, 2),
        B_GOOD => grade(a, 3),
        B_EASY => grade(a, 4),
        B_PREV => page_to(a, -1),
        B_NEXT => page_to(a, 1),
        _ => {}
    }
}

// ---- the Mistakes tray ----

/// Where the tray's sheet may sit: the screen but for the editor's panel, which is drawn over the page.
fn tray_area(a: &App) -> Rect {
    let mut r = Rect { x: 0, y: 0, w: a.w, h: a.h };
    let Some(s) = a.ed.as_deref() else { return r };
    let p = s.panel;
    if !rect_is_empty(p) {
        let gap = mm(a, 2.0);
        if p.x + p.w / 2 > a.w / 2 {
            r.w = (p.x - gap).max(a.w / 2);
        } else {
            let x = (p.x + p.w + gap).min(a.w / 2);
            r = Rect { x, y: 0, w: a.w - x, h: a.h };
        }
    }
    r
}

fn tray_redraw(a: &mut App) {
    let r = ed_ref(a).anki.tray.rect();
    if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

fn tray_open(a: &mut App) {
    if ed_ref(a).anki.tray.open {
        return;
    }
    let (area, dpi) = (tray_area(a), a.dpi);
    let st = &mut ed(a).anki;
    let scope = st.scope.clone();
    st.tray.open(area, dpi, scope);
    tray_redraw(a);
}

fn tray_close(a: &mut App) {
    let r = ed_ref(a).anki.tray.rect();
    ed(a).anki.tray.close();
    if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

/// The tray's count read again (the sheet cleared it, or the writer finished a card): true when it changed.
fn tray_recount(a: &mut App) -> bool {
    let st = &mut ed(a).anki;
    let n = tray_count(&st.scope);
    let changed = st.tray_n != n;
    st.tray_n = n;
    changed
}

fn tray_result(a: &mut App, r: TsResult) {
    match r {
        TsResult::None => {}
        TsResult::Close => tray_close(a),
        TsResult::Changed => {
            if tray_recount(a) {
                redraw_band(a);
            }
            tray_redraw(a);
        }
    }
}

fn tray_tap(a: &mut App, id: i32) {
    let r = with_modal(a, |s| &mut s.anki.tray, |t, a| t.tap(a, id));
    tray_result(a, r);
}

/// The tick's share: the writer's finished jobs change the count, the sheet's threads bring rows and pictures.
fn tray_tick(a: &mut App) {
    let jobs = tray_jobs_done();
    if jobs != ed_ref(a).anki.tray_jobs {
        ed(a).anki.tray_jobs = jobs;
        if tray_recount(a) {
            redraw_band(a);
        }
    }
    let r = with_modal(a, |s| &mut s.anki.tray, |t, a| t.poll(a));
    if r == TsResult::Changed {
        tray_redraw(a);
    }
}

// ---- the Info sheet ----

fn info_redraw(a: &mut App) {
    let r = ed_ref(a).anki.info.rect();
    if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

fn info_open(a: &mut App) {
    if ed_ref(a).anki.info.open {
        return;
    }
    let fields = match ed_ref(a).anki.card.as_ref().filter(|_| info_shown(&ed_ref(a).anki)) {
        Some(c) => c.info.clone(),
        None => return,
    };
    let (area, dpi) = (tray_area(a), a.dpi);
    ed(a).anki.info.open(area, dpi, fields, anki_media_dir());
    info_redraw(a);
}

fn info_close(a: &mut App) {
    let r = ed_ref(a).anki.info.rect();
    ed(a).anki.info.close();
    if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

fn info_result(a: &mut App, r: IsResult) {
    match r {
        IsResult::None => {}
        IsResult::Close => info_close(a),
        IsResult::Changed => info_redraw(a),
    }
}

fn info_tap(a: &mut App, id: i32) {
    let r = ed(a).anki.info.tap(id);
    info_result(a, r);
}

fn info_turn(a: &mut App, delta: i32) {
    let r = ed(a).anki.info.turn(delta);
    info_result(a, r);
}

fn info_tick(a: &mut App) {
    let r = ed(a).anki.info.poll();
    info_result(a, r);
}

// ---- the hooks ----

/// The pen or a finger lands: on a control (pressed), or in the band (swallowed, never ink). False elsewhere, where
/// the editor goes on as it does (the panel's own taps first).
pub(super) fn anki_down(a: &mut App, ev: &InEvent, _pen: bool) -> bool {
    if !ed_ref(a).anki.on {
        return false;
    }
    let (x, y) = (ev.x as i32, ev.y as i32);
    let s = ed_ref(a);
    if rect_contains(s.panel, x, y) || sheet_open(s) {
        return false;
    }
    let hit = controls(a).into_iter().rev().find(|(_, r)| rect_contains(*r, x, y));
    // (the tray's sheet takes every contact, as the Ask sheet does; the panel's own taps went on above)
    let in_band = s.anki.info.open || s.anki.tray.open || geom(a).is_some_and(|g| rect_contains(g.band, x, y));
    if hit.is_none() && !in_band {
        return false;
    }
    let s = ed(a);
    s.owner = Owner::Anki;
    s.anki.active = true;
    match hit {
        Some((id, r)) => {
            press_begin(&mut s.anki.press, ev.x, ev.y, ev.t_ms);
            s.anki.pressed = Some((r, id));
            compose(a, r);
            app_invalidate(a, r, RefreshMode::Ui);
        }
        None => s.anki.pressed = None,
    }
    true
}

pub(super) fn anki_pointer(a: &mut App, ph: i32, ev: &InEvent) {
    let Some((r, id)) = ed_ref(a).anki.pressed else {
        if ph == 2 {
            let s = ed(a);
            s.anki.active = false;
            s.owner = Owner::None;
        }
        return;
    };
    press_move(&mut ed(a).anki.press, ev.x, ev.y);
    if ph == 1 {
        return;
    }
    let p = ed_ref(a).anki.press;
    let cancelled = touch_cancelled(ev);
    let on = rect_contains(r, ev.x as i32, ev.y as i32);
    {
        let s = ed(a);
        s.anki.active = false;
        s.anki.pressed = None;
        s.owner = Owner::None;
    }
    if !cancelled && on && press_is_tap(&p, r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
        tap(a, id);
    } else {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

pub(super) fn anki_cancel(a: &mut App) {
    let cancel = InEvent { type_: InType::TouchUp, x: -10000.0, y: -10000.0, value: TOUCH_F_CANCEL, ..Default::default() };
    anki_pointer(a, 2, &cancel);
}

/// Whether the contact's sample is in the band: a stroke that reaches it ends there.
pub(super) fn band_cuts(a: &App, ev: &InEvent) -> bool {
    let Some(s) = a.ed.as_deref() else { return false };
    s.anki.on && geom(a).is_some_and(|g| rect_contains(g.band, ev.x.floor() as i32, ev.y.floor() as i32))
}

/// Whether a two-finger pinch or pan starts with a finger in the band.
pub(super) fn band_cuts_pinch(s: &EditorState, ev: &InEvent, a_band: Option<Rect>) -> bool {
    s.anki.on
        && !s.pinching
        && a_band.is_some_and(|b| rect_contains(b, ev.x.floor() as i32, ev.y.floor() as i32) || rect_contains(b, ev.x2.floor() as i32, ev.y2.floor() as i32))
}

/// The band's rect, for `band_cuts_pinch`.
pub(super) fn band_rect(a: &App) -> Option<Rect> {
    let s = a.ed.as_deref().filter(|s| s.anki.on)?;
    if s.anki.info.open {
        return Some(s.anki.info.rect());
    }
    if s.anki.tray.open {
        return Some(s.anki.tray.rect());
    }
    geom(a).map(|g| g.band)
}

/// `clip` without the band, keeping live fast ink off it.
pub(super) fn live_clip(a: &App, clip: Rect) -> Rect {
    let Some(g) = a.ed.as_deref().filter(|s| s.anki.on).and_then(|_| geom(a)) else { return clip };
    if !rect_overlaps(clip, g.band) {
        return clip;
    }
    let y1 = (clip.y + clip.h).min(g.band.y);
    if y1 <= clip.y {
        RECT_EMPTY
    } else {
        Rect { x: clip.x, y: clip.y, w: clip.w, h: y1 - clip.y }
    }
}

/// Draws the header and the control band over the page where `r` reaches them, and the tray's sheet over those
/// (inside `compose`).
pub(super) fn anki_draw(a: &mut App, r: Rect) {
    if !a.ed.as_deref().is_some_and(|s| s.anki.on) {
        return;
    }
    draw_parts(a, r);
    if ed_ref(a).anki.tray.open {
        let pressed = ed_ref(a).anki.pressed.map(|(pr, _)| pr);
        let sheet = std::mem::take(&mut ed(a).anki.tray);
        sheet.draw(&mut a.screen, r, pressed);
        ed(a).anki.tray = sheet;
    }
    if ed_ref(a).anki.info.open {
        let pressed = ed_ref(a).anki.pressed.map(|(pr, _)| pr);
        let sheet = std::mem::take(&mut ed(a).anki.info);
        sheet.draw(&mut a.screen, r, pressed);
        ed(a).anki.info = sheet;
    }
}

fn draw_parts(a: &mut App, r: Rect) {
    let Some(g) = geom(a) else { return };
    let hb = head_band(a, &g);
    let head_r = Rect { x: g.card.x, y: g.card.y, w: g.card.w, h: hb.y + hb.h - g.card.y };
    let (want_head, want_band) = (rect_overlaps(r, head_r), rect_overlaps(r, g.band));
    let ctrls = controls(a);
    let want_hint = ctrls.iter().any(|(id, br)| *id == B_HINT && rect_overlaps(r, *br));
    if !want_head && !want_band && !want_hint {
        return;
    }
    let (title, pager) = (title_rect(a), pager_text_rect(a));
    let tray = tray_label(ed_ref(a).anki.tray_n);
    let st = &ed_ref(a).anki;
    let line = {
        let mut l = st.deck_name.replace("::", " · ");
        if let (Phase::Card, Some(c)) = (st.phase, st.card.as_ref()) {
            l.push_str(" · ");
            l.push_str(&left_label(left_of(c)));
        }
        l
    };
    let btns: [String; 4] = st.card.as_ref().map(|c| c.buttons.clone()).unwrap_or_default();
    let pager_txt = (st.phase == Phase::Card && st.pages > 1).then(|| cformat!("%d/%d", (st.page + 1) as i32, st.pages as i32));
    let (keep, busy, pressed) = (st.keep, st.busy.is_some(), st.pressed.map(|(pr, _)| pr));
    let sounding = st.audio.playing();
    let can_undo = !busy && st.reviewed > 0;
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, r);
    let c = &mut a.screen;
    if want_head {
        if let Some(t) = title.filter(|t| rect_overlaps(r, *t)) {
            ui_text(c, FontFace::Regular, ui_small_size(), ui_small_size() * 0.7, t, &line, 1, false, 0);
        }
        if let (Some(p), Some(txt)) = (pager, pager_txt.as_deref()) {
            if rect_overlaps(r, p) {
                ui_text(c, FontFace::Regular, ui_small_size(), ui_small_size() * 0.7, p, txt, 1, true, 0);
            }
        }
    }
    if want_band {
        canvas_fill(c, g.band, 255);
        canvas_fill(c, Rect { x: g.band.x, y: g.band.y, w: g.band.w, h: ui_px(2.0).max(1) }, 0);
    }
    for (id, br) in ctrls {
        if id >= TRAY_BASE || !rect_overlaps(r, br) {
            continue;
        }
        let style = if pressed == Some(br) || (sounding && matches!(id, B_PLAY | B_HINT)) {
            ButtonStyle::Selected
        } else {
            match id {
                B_KEEP if keep => ButtonStyle::Selected,
                B_UNDO if !can_undo => ButtonStyle::Disabled,
                B_SHOW | B_DECKS | B_GOOD => ButtonStyle::Primary,
                B_AGAIN | B_HARD | B_EASY if busy => ButtonStyle::Disabled,
                _ => ButtonStyle::Plain,
            }
        };
        match id {
            B_BACK => ui_button(c, br, IconKind::Back, "", ButtonStyle::Plain),
            B_PREV => ui_button(c, br, IconKind::Prev, "", ButtonStyle::Plain),
            B_NEXT => ui_button(c, br, IconKind::Next, "", ButtonStyle::Plain),
            B_PLAY => {
                ui_button(c, br, IconKind::None, "", style);
                let side = (br.h as f32 * 0.42) as i32;
                let tri = Rect { x: br.x + (br.w - side) / 2 + side / 8, y: br.y + (br.h - side) / 2, w: side, h: side };
                play_triangle(c, tri, if style == ButtonStyle::Selected { 255 } else { 0 });
            }
            B_HINT => {
                ui_button(c, br, IconKind::None, "", style);
                let fg = if style == ButtonStyle::Selected { 255 } else { 0 };
                let side = (br.h as f32 * 0.45) as i32;
                let px = ui_text_size();
                let (gap, tw) = (ui_px(16.0), font_measure(FontFace::Bold, px, label(id)).min(br.w / 2));
                // (the triangle and the word, as one group in the middle of the button)
                let x0 = br.x + (br.w - (side + gap + tw)) / 2;
                let tri = Rect { x: x0, y: br.y + (br.h - side) / 2, w: side, h: side };
                play_triangle(c, tri, fg);
                let text = Rect { x: x0 + side + gap, y: br.y, w: tw + ui_px(8.0), h: br.h };
                ui_text(c, FontFace::Bold, px, px * 0.7, text, label(id), 1, false, fg);
            }
            B_TRAY => ui_button(c, br, IconKind::None, &tray, style),
            B_AGAIN | B_HARD | B_GOOD | B_EASY => {
                // the name over the interval the helper says the answer would give
                ui_button(c, br, IconKind::None, "", style);
                let fg = if style == ButtonStyle::Selected { 255 } else { 0 };
                let (name_px, sub_px) = (ui_text_size() * 0.85, ui_small_size() * 0.9);
                let half = br.h / 2;
                let inset = ui_px(10.0);
                let top = Rect { x: br.x + inset, y: br.y + ui_px(6.0), w: br.w - 2 * inset, h: half };
                let bottom = Rect { x: br.x + inset, y: br.y + half, w: br.w - 2 * inset, h: br.h - half - ui_px(8.0) };
                ui_text(c, FontFace::Bold, name_px, name_px * 0.7, top, label(id), 1, true, fg);
                ui_text(c, FontFace::Regular, sub_px, sub_px * 0.7, bottom, &btns[(id - B_AGAIN) as usize], 1, true, fg);
            }
            _ => ui_button(c, br, IconKind::None, label(id), style),
        }
    }
    a.screen.clip = clip;
}

/// A filled play triangle, pointing right, in `r`.
fn play_triangle(c: &mut Canvas, r: Rect, gray: u8) {
    for row in 0..r.h {
        // (the width tapers from the full side at the middle row to nothing at the top and the bottom)
        let t = ((2 * row + 1 - r.h).abs() as f32) / r.h as f32;
        let w = ((1.0 - t) * r.w as f32).round() as i32;
        if w > 0 {
            canvas_fill(c, Rect { x: r.x, y: r.y + row, w, h: 1 }, gray);
        }
    }
}

// ---- probes and scenario points ----

/// `editor.mode` (while a review is open), `editor.anki.*`: None for any other key. The deck keys survive from the
/// deck list's hand-off.
pub(super) fn anki_probe(a: &App, key: &str) -> Option<String> {
    let st = &a.ed.as_deref()?.anki;
    if !st.on {
        return None;
    }
    let paper = || match st.shown {
        Some((Side::Front, _)) => "front",
        Some((Side::Back, _)) => "back",
        Some((Side::Text, _)) if st.phase == Phase::Done => "done",
        Some((Side::Text, _)) => "error",
        None => "",
    };
    Some(match key {
        "mode" => "anki".to_string(),
        "anki.deck" => st.deck.to_string(),
        "anki.deck_name" => st.deck_name.clone(),
        "anki.side" => match (st.phase, st.side) {
            (Phase::Loading, _) => "loading",
            (Phase::Done, _) => "done",
            (Phase::Failed, _) => "error",
            (_, Some(Side::Back)) => "back",
            _ => "front",
        }
        .to_string(),
        "anki.card" => st.no.max(1).to_string(),
        "anki.left" => st.card.as_ref().map_or(0, left_of).to_string(),
        "anki.paper" => paper().to_string(),
        "anki.keep" => u8::from(st.keep).to_string(),
        "anki.answers" => st.answers.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(","),
        "anki.pages" => st.pages.to_string(),
        "anki.page" => (st.page + 1).to_string(),
        "anki.tray" => st.tray_n.to_string(),
        k if k.starts_with("anki.tray.") => return st.tray.probe(&k["anki.tray.".len()..]),
        "anki.info_button" => u8::from(info_shown(st)).to_string(),
        "anki.info" => u8::from(st.info.open).to_string(),
        k if k.starts_with("anki.info.") => return st.info.probe(&k["anki.info.".len()..]),
        "anki.error" => st.msg.clone(),
        // sound: off, armed, playing:<tag> or paused; the sounds asked for and their files; the sounds a stop or a grade cut; the audio toasts
        "anki.audio" => st.audio.state(),
        "anki.audio_plays" => st.audio.plays().to_string(),
        "anki.audio_last" => st.audio.last(),
        "anki.audio_stops" => st.stops.to_string(),
        "anki.audio_toasts" => st.audio.toasts().to_string(),
        "anki.audio_hint" => u8::from(hint_shown(st)).to_string(),
        "anki.band" => geom(a).map_or(String::new(), |g| format!("{} {} {} {}", g.band.x, g.band.y, g.band.w, g.band.h)),
        "anki.card_area" => geom(a).map_or(String::new(), |g| format!("{} {} {} {}", g.card.x, g.card.y, g.card.w, g.card.h)),
        // how many points of the page's strokes are inside the band (there must be none: a stroke ends above it)
        "anki.ink_in_band" => {
            let b = geom(a)?.band;
            let s = a.ed.as_deref()?;
            let n = s.open_page().map_or(0, |p| p.strokes.iter().flat_map(|k| k.pts.iter()).filter(|q| rect_contains(b, q.x.floor() as i32, q.y.floor() as i32)).count());
            n.to_string()
        }
        _ => return None,
    })
}

/// The centre of a control for `tap panel anki.NAME`.
pub(super) fn anki_point(a: &App, name: &str) -> Option<(f32, f32)> {
    // (`tray.item.2`, `tray.clear`, `tray.save`, `tray.close`, ...: the open sheet's controls)
    if let Some(ctl) = name.strip_prefix("info.") {
        return a.ed.as_deref()?.anki.info.point(ctl);
    }
    if let Some(ctl) = name.strip_prefix("tray.") {
        return a.ed.as_deref()?.anki.tray.point(ctl);
    }
    let id = match name {
        "clear" => B_CLEAR,
        "keep" => B_KEEP,
        "undo" => B_UNDO,
        "tray" => B_TRAY,
        "show" => B_SHOW,
        "again" => B_AGAIN,
        "hard" => B_HARD,
        "good" => B_GOOD,
        "easy" => B_EASY,
        "prev" => B_PREV,
        "next" => B_NEXT,
        "back" => B_BACK,
        "decks" => B_DECKS,
        "play" => B_PLAY,
        "hint" => B_HINT,
        "info" => B_INFO,
        _ => return None,
    };
    controls(a).into_iter().find(|(i, _)| *i == id).map(|(_, r)| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32))
}

//! The Mistakes tray of Anki review (fork: Anki): a snapshot of every card the owner highlighted before answering it,
//! so the hard ones can be looked at again and kept as a notebook.
//!
//! The rule (the owner's): a card is kept only when the page holds highlighter ink as the answer is given
//! ([`wants_snapshot`]); pressing Again alone keeps nothing, and a highlight erased again is no highlight.
//!
//! Files, in `<store_root>/anki/tray/`: for each kept card `<ms>-<card id>.png` (the card area as it was shown, 8-bit
//! gray) and `<ms>-<card id>.ini`:
//!
//! ```text
//! card=<id>        deck=<hex>     front=<hex, at most 200 characters of text>
//! time=<unix s>    w=<px>         h=<px>        (the card area's size; the page is 100/40 as tall)
//! strokes=<hex>    (the page's strokes in Grimoire's page file encoding, `page_serialize` of a page w x h*100/40)
//! ```
//!
//! Both files are written atomically, the picture first: an item exists once its `.ini` does. [`tray_list`] skips an
//! item whose `.ini` does not read, whose picture is missing, or whose strokes do not decode.
//!
//! Threads. Every write and every decode is off the UI thread: [`tray_add_async`] and [`tray_forget_async`] go to one
//! worker thread (in order), the sheet's loader thread reads the items and decodes their pictures with a `PicPool`
//! (the pictures are the only ones decoded here, as everywhere else: never in the writer), and Save as notebook runs
//! on a thread of its own. The sheet itself ([`TraySheet`]) draws itself, takes taps and says what it needs
//! ([`TsResult`]); the editor's Anki review (editor/anki.rs) hosts it and never lets it reach into editor state.

use crate::prelude::*;
use crate::picwork::{PicOut, PicPool, SMALL_PICTURE};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

/// The tray's folder in the Library for "Anki mistakes" notebooks.
pub const FOLDER: &str = "Anki";
/// The most characters of a card's front text kept.
pub const FRONT_MAX: usize = 200;
/// The card area is this share of the page, in per cent (as the review's page lays it out).
const CARD_PERCENT: i32 = 40;
/// The largest `.ini` and `.png` read (a damaged or planted file is never read whole).
const INI_MAX: u64 = 16 << 20;
const PNG_MAX: u64 = 16 << 20;

// ---- what is kept ----

/// How near (page px, about 3 mm at 300 dpi) an erase stroke's path must pass a highlighter point to count as having
/// rubbed it out.
const ERASE_REACH_PX: f32 = 36.0;

/// Whether the page's strokes hold highlighter ink worth a snapshot: a stroke of the highlighter (or its Shader tip)
/// that later erase strokes have not rubbed out, that is, not every point of it lies within `ERASE_REACH_PX` of a later
/// erase stroke's path. (Where in doubt a card is kept: a wide eraser scribble elsewhere, whose box only happens to
/// hold the highlight, leaves it.) Pen ink alone, and no ink, are not.
pub fn wants_snapshot(strokes: &[Stroke]) -> bool {
    strokes.iter().enumerate().any(|(i, s)| {
        if !HIGHLIGHTER_TIPS.contains(&s.tool) {
            return false;
        }
        let erases: Vec<&Stroke> = strokes[i + 1..].iter().filter(|e| stroke_is_erase(e) && !rect_is_empty(rect_intersect(e.bbox, s.bbox))).collect();
        if erases.is_empty() || s.pts.is_empty() {
            return true;
        }
        let reach2 = ERASE_REACH_PX * ERASE_REACH_PX;
        !s.pts.iter().all(|p| erases.iter().any(|e| path_dist2(&e.pts, p.x, p.y) <= reach2))
    })
}

/// The squared distance from (x, y) to the nearest point of the path through `pts` (its segments, not only its
/// samples: a fast sweep leaves samples far apart).
fn path_dist2(pts: &[PenSample], x: f32, y: f32) -> f32 {
    let seg = |a: &PenSample, b: &PenSample| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((x - a.x) * dx + (y - a.y) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (px, py) = (a.x + t * dx - x, a.y + t * dy - y);
        px * px + py * py
    };
    match pts {
        [] => f32::INFINITY,
        [p] => (p.x - x).powi(2) + (p.y - y).powi(2),
        _ => pts.windows(2).map(|w| seg(&w[0], &w[1])).fold(f32::INFINITY, f32::min),
    }
}

/// A front in Arabic script (Pashto) on one line of `r`, shaped right to left and set against the right edge as it
/// reads; cut from the end, a character at a time, until it fits. (font.rs has no Arabic letters: drawn through it,
/// the text would be boxes.)
fn draw_front_rtl(c: &mut Canvas, text: &str, px: f32, r: Rect) {
    use crate::ai_script::{draw_run, line_metrics, shape_rtl};
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut chars: Vec<char> = line.chars().take(FRONT_MAX).collect();
    let mut run = shape_rtl(&chars.iter().collect::<String>(), px);
    while run.width > r.w && chars.len() > 1 {
        chars.pop();
        run = shape_rtl(&chars.iter().collect::<String>(), px);
    }
    let (asc, desc) = line_metrics(px);
    let baseline = r.y + (r.h - (asc + desc)).max(0) / 2 + asc;
    draw_run(c, &run, px, r.x + (r.w - run.width).max(0), baseline, 0);
}

// ---- files ----

/// Which deck's items a tray operation acts on: either every item (`all`), or `deck` and its `deck::*` subdecks
/// (plus orphaned items whose deck is not in `known`, when `known` is non-empty).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayScope {
    pub deck: String,
    pub all: bool,
    pub known: Vec<String>,
}

impl TrayScope {
    pub fn everything() -> Self {
        Self { deck: String::new(), all: true, known: Vec::new() }
    }

    pub fn deck(name: &str) -> Self {
        Self { deck: name.to_string(), all: false, known: Vec::new() }
    }

    pub fn holds(&self, item_deck: &str) -> bool {
        if self.all {
            return true;
        }
        if item_deck == self.deck
            || (!self.deck.is_empty() && item_deck.strip_prefix(self.deck.as_str()).is_some_and(|r| r.starts_with("::")))
        {
            return true;
        }
        !self.known.is_empty() && !self.known.iter().any(|k| k == item_deck)
    }
}

/// Formats a deck's full name (`A::B`) for display (`A · B`).
pub fn deck_display(name: &str) -> String {
    name.replace("::", " · ")
}

/// `<store_root>/anki/tray/`.
pub fn tray_dir() -> PathBuf {
    Path::new(&store_root()).join("anki").join("tray")
}

fn hex_bytes(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}

fn unhex_bytes(h: &str) -> Option<Vec<u8>> {
    if !h.len().is_multiple_of(2) || !h.is_ascii() {
        return None;
    }
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A strictly rising millisecond stamp for file names: two cards answered in one millisecond still sort in order.
fn next_stamp() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(last + 1);
        match LAST.compare_exchange(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(l) => last = l,
        }
    }
}

/// The page the strokes are written as: the card area's width, and 100/40 of its height.
fn page_height(card_h: i32) -> i32 {
    (card_h as i64 * 100 / i64::from(CARD_PERCENT)).clamp(1, 16384) as i32
}

/// Keeps the card as it was shown (`card_px`, `w` x `h` gray) with the page's `strokes`; the item's name (`<ms>-<card>`).
pub fn tray_add(card_id: i64, deck: &str, front_text: &str, card_px: &[u8], w: i32, h: i32, strokes: &[Stroke]) -> Result<String, String> {
    tray_add_in(&tray_dir(), card_id, deck, front_text, card_px, w, h, strokes)
}

/// [`tray_add`] into `dir`. (The store's root is the UI thread's alone, as all of the store's state: a thread of the
/// tray's is handed the folder it works in.)
#[allow(clippy::too_many_arguments)]
pub fn tray_add_in(dir: &Path, card_id: i64, deck: &str, front_text: &str, card_px: &[u8], w: i32, h: i32, strokes: &[Stroke]) -> Result<String, String> {    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || card_px.len() != w as usize * h as usize {
        return Err("anki tray: the card picture is not w x h".to_string());
    }
    let mut page = page_new(w, page_height(h), PAPER_BLANK);
    page.strokes = strokes.iter().map(|s| Box::new(s.clone())).collect();
    let mut blob = Vec::new();
    if page_serialize(&page, &mut blob) != 0 {
        return Err("anki tray: the strokes do not encode".to_string());
    }
    let front: String = front_text.chars().take(FRONT_MAX).collect();
    let ini = format!(
        "card={card_id}\ndeck={}\nfront={}\ntime={}\nw={w}\nh={h}\nstrokes={}\n",
        crate::ai_answers::hex_encode(deck),
        crate::ai_answers::hex_encode(&front),
        now_secs(),
        hex_bytes(&blob)
    );
    let png = crate::ai_answers::encode_png_gray(card_px, w, h);
    if mkdir_p(&dir.to_string_lossy()) != 0 {
        return Err(format!("anki tray: cannot make {}", dir.display()));
    }
    let stem = format!("{}-{card_id}", next_stamp());
    let (png_path, ini_path) = (dir.join(format!("{stem}.png")), dir.join(format!("{stem}.ini")));
    if write_file_atomic(&png_path.to_string_lossy(), &png) != 0 {
        return Err(format!("anki tray: cannot write {}", png_path.display()));
    }
    if write_file_atomic(&ini_path.to_string_lossy(), ini.as_bytes()) != 0 {
        let _ = std::fs::remove_file(&png_path);
        return Err(format!("anki tray: cannot write {}", ini_path.display()));
    }
    Ok(stem)
}

/// One kept card, as the files hold it.
#[derive(Clone, Debug)]
pub struct TrayItem {
    /// `<ms>-<card id>`: the files' name
    pub stem: String,
    pub card: i64,
    /// the deck's full name (`A::B`)
    pub deck: String,
    pub front: String,
    /// unix seconds
    pub time: i64,
    /// the card area's size
    pub w: i32,
    pub h: i32,
    /// the page the strokes belong to
    pub page_w: i32,
    pub page_h: i32,
    pub strokes: Vec<Stroke>,
}

fn stamp_of(stem: &str) -> u64 {
    stem.split('-').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// The item whose `.ini` is `path`, or None when anything of it is damaged or missing.
fn item_read(path: &Path) -> Option<TrayItem> {
    let stem = path.file_stem()?.to_str()?.to_string();
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > INI_MAX || !path.with_extension("png").is_file() {
        return None;
    }
    let text = String::from_utf8(std::fs::read(path).ok()?).ok()?;
    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::trim);
    let card = get("card")?.parse::<i64>().ok()?;
    let deck = crate::ai_answers::hex_decode(get("deck")?)?;
    let front = crate::ai_answers::hex_decode(get("front")?)?;
    let time = get("time")?.parse::<i64>().ok()?;
    let (w, h) = (get("w")?.parse::<i32>().ok()?, get("h")?.parse::<i32>().ok()?);
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return None;
    }
    let blob = unhex_bytes(get("strokes")?)?;
    let mut page: Option<Box<Page>> = None;
    if page_deserialize(&blob, &mut page) != 0 {
        return None;
    }
    let page = page?;
    if page.readonly {
        return None;
    }
    Some(TrayItem { stem, card, deck, front, time, w, h, page_w: page.w, page_h: page.h, strokes: page.strokes.iter().map(|s| (**s).clone()).collect() })
}

/// The `.ini` files in the tray (those with a picture beside them), oldest answer first.
fn ini_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ini") && p.is_file() && p.with_extension("png").is_file())
        .collect();
    v.sort_by_key(|p| (p.file_stem().and_then(|s| s.to_str()).map_or(0, stamp_of), p.clone()));
    v
}

/// Reads just the `deck=` field of an `.ini` file without reading or decoding its strokes.
fn item_deck(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader, Read};
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > INI_MAX {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(512, file.take(2048));
    let mut line = String::new();
    for _ in 0..8 {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        if let Some(hex) = line.strip_prefix("deck=") {
            return crate::ai_answers::hex_decode(hex.trim());
        }
    }
    None
}

/// Every item in `scope` that reads, the oldest answer first. A damaged one is skipped, not an error.
pub fn tray_list(scope: &TrayScope) -> Vec<TrayItem> {
    tray_list_in(&tray_dir(), scope)
}

pub fn tray_list_in(dir: &Path, scope: &TrayScope) -> Vec<TrayItem> {
    ini_paths(dir).iter().filter_map(|p| item_read(p)).filter(|it| scope.holds(&it.deck)).collect()
}

/// How many cards in `scope` the tray holds (the files with a picture, without decoding their strokes).
pub fn tray_count(scope: &TrayScope) -> usize {
    let paths = ini_paths(&tray_dir());
    if scope.all {
        return paths.len();
    }
    paths.iter().filter(|p| item_deck(p).is_some_and(|d| scope.holds(&d))).count()
}

/// Takes every item in `scope` out (and any stray file of the tray's when clearing everything): how many cards it held.
pub fn tray_clear(scope: &TrayScope) -> usize {
    let dir = tray_dir();
    let paths = ini_paths(&dir);
    if scope.all {
        let n = paths.len();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.path().is_file() {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        return n;
    }
    let mut n = 0;
    for ini in paths {
        if item_deck(&ini).is_some_and(|d| scope.holds(&d)) {
            let _ = std::fs::remove_file(ini.with_extension("png"));
            if std::fs::remove_file(&ini).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// Takes the newest item of `card_id` out (an answer undone: the card is not answered any more). False when none.
pub fn tray_forget(card_id: i64) -> bool {
    tray_forget_in(&tray_dir(), card_id)
}

pub fn tray_forget_in(dir: &Path, card_id: i64) -> bool {
    let suffix = format!("-{card_id}.ini");
    let newest = ini_paths(dir).into_iter().rev().find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(&suffix)));
    let Some(ini) = newest else { return false };
    let _ = std::fs::remove_file(ini.with_extension("png"));
    std::fs::remove_file(ini).is_ok()
}

// ---- the writer thread ----

enum Job {
    Add { dir: PathBuf, card: i64, deck: String, front: String, px: Vec<u8>, w: i32, h: i32, strokes: Vec<Stroke> },
    Forget(PathBuf, i64),
}

static JOBS_DONE: AtomicU64 = AtomicU64::new(0);

fn worker() -> Option<Sender<Job>> {
    static TX: Mutex<Option<Sender<Job>>> = Mutex::new(None);
    let mut g = TX.lock().ok()?;
    if g.is_none() {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("anki-tray".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    match job {
                        Job::Add { dir, card, deck, front, px, w, h, strokes } => {
                            if let Err(e) = tray_add_in(&dir, card, &deck, &front, &px, w, h, &strokes) {
                                qlog!("%s", e.as_str());
                            }
                        }
                        Job::Forget(dir, card) => {
                            tray_forget_in(&dir, card);
                        }
                    }
                    JOBS_DONE.fetch_add(1, Ordering::Relaxed);
                }
            })
            .ok()?;
        *g = Some(tx);
    }
    g.clone()
}

/// How many of the worker's jobs are finished: the review reads the tray's count again when it changes.
pub fn tray_jobs_done() -> u64 {
    JOBS_DONE.load(Ordering::Relaxed)
}

/// [`tray_add`] on the writer thread (the UI thread only clones what it holds). False when no thread could be had.
pub fn tray_add_async(card: i64, deck: &str, front: &str, px: &[u8], w: i32, h: i32, strokes: &[Stroke]) -> bool {
    let job = Job::Add { dir: tray_dir(), card, deck: deck.to_string(), front: front.to_string(), px: px.to_vec(), w, h, strokes: strokes.to_vec() };
    worker().is_some_and(|tx| tx.send(job).is_ok())
}

/// [`tray_forget`] on the writer thread, after the adds before it.
pub fn tray_forget_async(card: i64) -> bool {
    worker().is_some_and(|tx| tx.send(Job::Forget(tray_dir(), card)).is_ok())
}

// ---- Save as notebook ----

/// The name of the notebook Save as notebook makes (`date` is YYYY-MM-DD).
pub fn tray_notebook_name(deck: &str, date: &str) -> String {
    if deck.is_empty() {
        // TRANSLATORS: the name of the notebook the Anki Mistakes tray is saved as (a Library card, about 800 px at 40 px); %s is the date (YYYY-MM-DD).
        tr("Anki mistakes %s").replacen("%s", date, 1)
    } else {
        // TRANSLATORS: the name of the notebook the Anki Mistakes tray is saved as (a Library card, about 800 px at 40 px); first %s is the deck name, second %s is the date (YYYY-MM-DD).
        cformat!(tr("Anki mistakes %s %s"), deck_display(deck).as_str(), date)
    }
}

/// A gray picture the size of the notebook's page: the card at the top, white below.
fn page_picture(card: &BgPicture, pw: i32, ph: i32) -> Option<Vec<u8>> {
    if card.ch != 1 || card.w < 1 || card.h < 1 || card.px.len() != card.w as usize * card.h as usize {
        return None;
    }
    let mut px = vec![255u8; pw as usize * ph as usize];
    let cw = card.w.min(pw) as usize;
    for y in 0..card.h.min(ph) as usize {
        px[y * pw as usize..y * pw as usize + cw].copy_from_slice(&card.px[y * card.w as usize..y * card.w as usize + cw]);
    }
    Some(crate::ai_answers::encode_png_gray(&px, pw, ph))
}

fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > cap {
        return None;
    }
    std::fs::read(path).ok()
}

/// Makes the notebook "Anki mistakes `date`" in the folder `Anki`, one page per item (oldest first): the card as the
/// page's picture paper (the template role, the picture the page paper of a quiz page is), the strokes as real strokes
/// on it. The tray is left as it is. Pictures are decoded by the picture worker; call from a thread of its own.
/// Returns the notebook's id; an item whose picture will not decode is left out, and no item at all is an error.
pub fn tray_save_notebook(date: &str, scope: &TrayScope) -> Result<String, String> {
    tray_save_notebook_in(&tray_dir(), &tray_notebook_name(&scope.deck, date), scope)
}

/// [`tray_save_notebook`] of the tray in `dir`, named `name`. The store must be set up on the calling thread (`store_init`
/// and `store_set_device`: its state is per thread).
pub fn tray_save_notebook_in(dir: &Path, name: &str, scope: &TrayScope) -> Result<String, String> {
    let items = tray_list_in(dir, scope);
    if items.is_empty() {
        return Err("anki tray: the tray is empty".to_string());
    }
    let _ = store_add_folder(FOLDER);
    let mut nb = NotebookInfo::default();
    if store_create(name, FOLDER, PAPER_BLANK, &mut nb) != 0 {
        return Err("anki tray: cannot make the notebook".to_string());
    }
    let id = nb.id.as_str().to_string();
    let made = save_pages(&mut nb, &items, dir);
    if let Err(e) = made {
        let _ = store_delete(&id);
        return Err(e);
    }
    Ok(id)
}

fn save_pages(nb: &mut NotebookInfo, items: &[TrayItem], dir: &Path) -> Result<(), String> {
    let (mut pw, mut ph) = (0, 0);
    store_notebook_page_size(nb, &mut pw, &mut ph);
    let mut pool = PicPool::new();
    let mut at = 0;
    for it in items {
        let Some(png) = read_capped(&dir.join(format!("{}.png", it.stem)), PNG_MAX) else { continue };
        let PicOut::Pic { fit, .. } = pool.decode(&png, false, it.w, it.h) else { continue };
        let Some(page_png) = page_picture(&fit, pw, ph) else { continue };
        if at > 0 && store_add_page(nb, at, PAPER_BLANK) != 0 {
            return Err("anki tray: cannot add a page".to_string());
        }
        crate::vocab_quiz::put_picture(nb, at, &page_png)?;
        let mut page: Option<Box<Page>> = None;
        if store_load_page(nb, at, pw, ph, &mut page) != 0 {
            return Err("anki tray: cannot read the page back".to_string());
        }
        let mut page = page.ok_or_else(|| "anki tray: cannot read the page back".to_string())?;
        // (the strokes in the frame they were written in: a notebook page of another size scales them as it reads)
        page.w = it.page_w;
        page.h = it.page_h;
        page.strokes = it.strokes.iter().map(|s| Box::new(s.clone())).collect();
        if store_save_page(nb, at, &page) != 0 {
            return Err("anki tray: cannot write the page".to_string());
        }
        if at == 0 {
            save_cover(nb, &page, pw, ph);
        }
        at += 1;
    }
    if at == 0 {
        return Err("anki tray: no card picture could be read".to_string());
    }
    Ok(())
}

/// The Library's card of the notebook (thumb.pgm) from its first page, picture and ink. The editor makes the card when it
/// closes a notebook; a notebook nobody has opened would show its blank paper (a notebook's paper here is blank, the
/// pictures are its pages'). The card's source is left unnoted, so the editor draws it again at its first close. A card
/// that cannot be made is no error: the notebook is whole without it.
fn save_cover(nb: &NotebookInfo, page: &Page, pw: i32, ph: i32) {
    let mut full = Canvas::default();
    let mut thumb = Canvas::default();
    if canvas_init(&mut full, pw, ph) != 0 || canvas_init(&mut thumb, pw / 3, ph / 3) != 0 {
        return;
    }
    page_render(&mut full, page, Rect { x: 0, y: 0, w: pw, h: ph }, store_dpi());
    canvas_downsample_keep_lines(&mut thumb, &full, 0.35);
    let _ = store_save_thumb(nb.id.as_str(), &thumb);
}

// ---- the sheet ----

const T_CLOSE: i32 = 1;
const T_CLEAR: i32 = 2;
const T_SAVE: i32 = 3;
const T_PREV: i32 = 4;
const T_NEXT: i32 = 5;
const T_BACK: i32 = 6;
const T_CONFIRM: i32 = 7;
const T_CANCEL: i32 = 8;
/// `T_ITEM + n` is the row of the n-th item (0-based) of the list.
const T_ITEM: i32 = 100;

/// The longest side of a row's thumbnail, at 300 dpi px (scaled by the screen).
const THUMB_PX: f32 = 520.0;
const ROW_PX: f32 = 330.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrayView {
    /// the list of cards
    #[default]
    List,
    /// one card full size (the index in the list)
    Item(usize),
    /// "Clear n cards from the tray?"
    Confirm,
}

/// What a tap or a poll asks of the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TsResult {
    #[default]
    None,
    /// the sheet is done: close it
    Close,
    /// something on it changed: draw it again (and read the tray's count again)
    Changed,
}

/// The loader thread's work, and what it sends back.
enum Req {
    Load { thumb_max: i32, dir: PathBuf, scope: TrayScope },
    Full { ix: usize, bw: i32, bh: i32, dpi: f32 },
}

enum Res {
    Items(Vec<Row>),
    Thumb { ix: usize, pic: Canvas },
    Full { ix: usize, pic: Option<Canvas> },
}

/// What the list shows of an item.
#[derive(Clone, Debug)]
struct Row {
    deck: String,
    front: String,
    time: i64,
}

/// A canvas of `w` x `h` gray bytes.
fn gray_canvas(px: Vec<u8>, w: i32, h: i32) -> Canvas {
    Canvas { px, w, h, stride: w, clip: Rect { x: 0, y: 0, w, h } }
}

/// The page as the owner had it when the card was answered: the card's picture and the page's strokes on it, at
/// `bw` x `bh` at most.
fn compose_full(pool: &mut PicPool, dir: &Path, it: &TrayItem, bw: i32, bh: i32, dpi: f32) -> Option<Canvas> {
    let png = read_capped(&dir.join(format!("{}.png", it.stem)), PNG_MAX)?;
    let PicOut::Pic { fit, .. } = pool.decode(&png, false, it.w, it.h) else { return None };
    if fit.ch != 1 || fit.px.len() != it.w as usize * it.h as usize {
        return None;
    }
    let (pw, ph) = (it.page_w.clamp(it.w, 8192), it.page_h.clamp(it.h, 16384));
    let mut paper = vec![255u8; pw as usize * ph as usize];
    for y in 0..it.h as usize {
        paper[y * pw as usize..y * pw as usize + it.w as usize].copy_from_slice(&fit.px[y * it.w as usize..(y + 1) * it.w as usize]);
    }
    let paper = Rc::new(paper);
    let mut c = gray_canvas(paper.as_ref().clone(), pw, ph);
    let mut page = page_new(pw, ph, PAPER_BLANK);
    // (a drawing from stroke 0 lays the page's own blank paper first, over the card: a first stroke with no points stands
    // in for it, and the strokes from the second on are drawn over the canvas, which holds the card as the paper)
    page.strokes = std::iter::once(Box::<Stroke>::default()).chain(it.strokes.iter().map(|s| Box::new(s.clone()))).collect();
    page_render_from(&mut c, &page, Rect { x: 0, y: 0, w: pw, h: ph }, dpi, 1, Some((&paper, pw)));
    let mut out = Canvas::default();
    if canvas_init(&mut out, bw.max(1), bh.max(1)) != 0 {
        return None;
    }
    let whole = Rect { x: 0, y: 0, w: out.w, h: out.h };
    canvas_blit_fit(&mut out, &c, whole);
    Some(out)
}

fn loader(rx: Receiver<Req>, tx: Sender<Res>) {
    let mut pool = PicPool::new();
    let mut items: Vec<TrayItem> = Vec::new();
    let mut todo: Vec<usize> = Vec::new();
    let mut thumb_max = 400;
    let mut dir = PathBuf::new();
    loop {
        let req = if todo.is_empty() { rx.recv().ok() } else { rx.try_recv().ok() };
        match req {
            Some(Req::Load { thumb_max: m, dir: d, scope }) => {
                thumb_max = m.clamp(16, 1200);
                dir = d;
                items = tray_list_in(&dir, &scope);
                let rows = items.iter().map(|it| Row { deck: it.deck.clone(), front: it.front.clone(), time: it.time }).collect();
                if tx.send(Res::Items(rows)).is_err() {
                    return;
                }
                todo = (0..items.len()).rev().collect();
            }
            Some(Req::Full { ix, bw, bh, dpi }) => {
                let pic = items.get(ix).and_then(|it| compose_full(&mut pool, &dir, it, bw, bh, dpi));
                if tx.send(Res::Full { ix, pic }).is_err() {
                    return;
                }
            }
            None => {
                let Some(ix) = todo.pop() else { return };
                let png = items.get(ix).and_then(|it| read_capped(&dir.join(format!("{}.png", it.stem)), PNG_MAX));
                if let Some(PicOut::Pic { fit, .. }) = png.map(|p| pool.small(&p, SMALL_PICTURE, thumb_max)) {
                    if fit.ch == 1 && fit.w > 0 && fit.h > 0 && fit.px.len() == fit.w as usize * fit.h as usize {
                        let pic = gray_canvas(fit.px, fit.w, fit.h);
                        if tx.send(Res::Thumb { ix, pic }).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    }
}

/// The tray sheet: a card over the screen with the list of kept cards (a thumbnail, the deck, the front's words, the
/// time), one card full size, and the Clear tray question. Draws itself, takes taps, says what it needs.
#[derive(Default)]
pub struct TraySheet {
    pub open: bool,
    view: TrayView,
    /// the card the sheet is on the screen
    rect: Rect,
    area: Rect,
    rows: Vec<Row>,
    loaded: bool,
    thumbs: Vec<Option<Canvas>>,
    full: Option<(usize, Option<Canvas>)>,
    /// the list's page (0-based) and how many rows a page holds
    page: usize,
    per_page: usize,
    confirm_n: usize,
    ctrls: Vec<(i32, Rect)>,
    full_box: Rect,
    req_tx: Option<Sender<Req>>,
    res_rx: Option<Receiver<Res>>,
    save_rx: Option<Receiver<Result<String, String>>>,
    save_name: String,
    scope: TrayScope,
    dpi: f32,
}

fn row_time(t: i64) -> String {
    let tm = local_tm(t);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

fn title(deck: &str) -> String {
    if deck.is_empty() {
        // TRANSLATORS: the title of the Anki Mistakes tray sheet (a heading, about 900 px at 54 px): the cards highlighted before they were answered.
        tr("Mistakes tray").to_string()
    } else {
        // TRANSLATORS: the title of the Anki Mistakes tray sheet for one deck (a heading, about 900 px at 54 px); %s is the deck name.
        cformat!(tr("Mistakes tray · %s"), deck_display(deck).as_str())
    }
}

fn btn(id: i32) -> &'static str {
    match id {
        // TRANSLATORS: a button of the Anki Mistakes tray sheet (about 500 px at 44 px): takes every card out of the tray.
        T_CLEAR => c_("anki", "Clear tray"),
        // TRANSLATORS: a button of the Anki Mistakes tray sheet (about 500 px at 44 px): makes a notebook of the tray's cards, a page each.
        T_SAVE => c_("anki", "Save as notebook"),
        // TRANSLATORS: a button of the Anki Mistakes tray sheet (about 500 px at 44 px): closes the sheet.
        T_CLOSE => c_("anki", "Close"),
        // TRANSLATORS: a button of the Anki Mistakes tray sheet (about 500 px at 44 px): from one card shown full size back to the list.
        T_BACK => c_("anki", "Back to list"),
        // TRANSLATORS: the Anki Mistakes tray's question buttons (about 500 px at 44 px): yes, take the cards out.
        T_CONFIRM => c_("anki", "Clear"),
        // TRANSLATORS: the Anki Mistakes tray's question buttons (about 500 px at 44 px): no, keep the cards.
        T_CANCEL => c_("anki", "Keep"),
        _ => "",
    }
}

impl TraySheet {
    /// Opens the sheet over `area` (the screen where it may be) and starts reading the tray.
    pub fn open(&mut self, area: Rect, dpi: f32, scope: TrayScope) {
        self.close();
        let (rtx, rrx) = channel::<Req>();
        let (stx, srx) = channel::<Res>();
        let ok = std::thread::Builder::new().name("anki-tray-load".into()).spawn(move || loader(rrx, stx)).is_ok();
        self.open = true;
        self.dpi = dpi;
        self.area = area;
        self.scope = scope.clone();
        self.view = TrayView::List;
        if ok {
            let _ = rtx.send(Req::Load { thumb_max: ui_px(THUMB_PX), dir: tray_dir(), scope });
            self.req_tx = Some(rtx);
            self.res_rx = Some(srx);
        }
        self.layout(area);
    }

    /// Shuts the sheet; the loader ends with its channels. A Save in progress finishes on its own thread.
    pub fn close(&mut self) {
        let save = self.save_rx.take();
        let name = std::mem::take(&mut self.save_name);
        *self = TraySheet::default();
        self.save_rx = save;
        self.save_name = name;
    }

    pub fn rect(&self) -> Rect {
        if self.open {
            self.rect
        } else {
            RECT_EMPTY
        }
    }

    /// The controls now: (id, rect). The ids are this sheet's own; `point` names them for scripts.
    pub fn controls(&self) -> &[(i32, Rect)] {
        &self.ctrls
    }

    /// `item.N` (1-based), `clear`, `save`, `close`, `prev`, `next`, `back`, `confirm`, `cancel`: the control's id.
    pub fn id_of(name: &str) -> Option<i32> {
        if let Some(n) = name.strip_prefix("item.") {
            return n.parse::<i32>().ok().filter(|n| *n >= 1).map(|n| T_ITEM + n - 1);
        }
        Some(match name {
            "clear" => T_CLEAR,
            "save" => T_SAVE,
            "close" => T_CLOSE,
            "prev" => T_PREV,
            "next" => T_NEXT,
            "back" => T_BACK,
            "confirm" => T_CONFIRM,
            "cancel" => T_CANCEL,
            _ => return None,
        })
    }

    /// The centre of a control by its name.
    pub fn point(&self, name: &str) -> Option<(f32, f32)> {
        let id = Self::id_of(name)?;
        self.ctrls.iter().find(|(i, _)| *i == id).map(|(_, r)| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32))
    }

    /// Places the card and its controls for the view now.
    pub fn layout(&mut self, area: Rect) {
        self.area = area;
        let m = ui_px(30.0);
        self.rect = rect_inflate(area, -m);
        let inner = ui_sheet_inner(self.rect, true);
        let (bh, gap) = (ui_px(120.0), ui_px(16.0));
        let btn_row = Rect { x: inner.x, y: inner.y + inner.h - bh, w: inner.w, h: bh };
        let body = Rect { x: inner.x, y: inner.y, w: inner.w, h: (btn_row.y - gap - inner.y).max(0) };
        let split = |n: i32, i: i32| -> Rect {
            let w = (btn_row.w - (n - 1) * gap) / n;
            Rect { x: btn_row.x + i * (w + gap), y: btn_row.y, w, h: btn_row.h }
        };
        self.ctrls.clear();
        self.full_box = RECT_EMPTY;
        match self.view {
            TrayView::List => {
                let pager_h = ui_px(100.0);
                let row_h = ui_px(ROW_PX);
                let list = Rect { h: (body.h - pager_h - gap).max(0), ..body };
                self.per_page = ((list.h + gap) / (row_h + gap)).max(1) as usize;
                let pages = self.pages();
                self.page = self.page.min(pages.saturating_sub(1));
                let first = self.page * self.per_page;
                for (k, ix) in (first..self.rows.len().min(first + self.per_page)).enumerate() {
                    self.ctrls.push((T_ITEM + ix as i32, Rect { x: list.x, y: list.y + k as i32 * (row_h + gap), w: list.w, h: row_h }));
                }
                if pages > 1 {
                    let b = pager_h;
                    let y = body.y + body.h - pager_h;
                    self.ctrls.push((T_PREV, Rect { x: body.x + body.w / 2 - ui_px(300.0), y, w: ui_px(200.0), h: b }));
                    self.ctrls.push((T_NEXT, Rect { x: body.x + body.w / 2 + ui_px(100.0), y, w: ui_px(200.0), h: b }));
                }
                self.ctrls.push((T_CLEAR, split(3, 0)));
                self.ctrls.push((T_SAVE, split(3, 1)));
                self.ctrls.push((T_CLOSE, split(3, 2)));
            }
            TrayView::Item(_) => {
                self.full_box = body;
                self.ctrls.push((T_BACK, btn_row));
            }
            TrayView::Confirm => {
                self.ctrls.push((T_CONFIRM, split(2, 0)));
                self.ctrls.push((T_CANCEL, split(2, 1)));
            }
        }
    }

    fn pages(&self) -> usize {
        self.rows.len().div_ceil(self.per_page.max(1)).max(1)
    }

    /// A tap on control `id`. `Close` and `Changed` say what the editor does; a Save's toast comes with `poll`.
    pub fn tap(&mut self, a: &mut App, id: i32) -> TsResult {
        if !self.open {
            return TsResult::None;
        }
        match id {
            T_CLOSE => return TsResult::Close,
            T_CLEAR if self.view == TrayView::List => {
                let n = tray_count(&self.scope);
                if n == 0 {
                    return TsResult::None;
                }
                self.confirm_n = n;
                self.view = TrayView::Confirm;
            }
            T_CANCEL | T_BACK => self.view = TrayView::List,
            T_CONFIRM if self.view == TrayView::Confirm => {
                tray_clear(&self.scope);
                self.rows.clear();
                self.thumbs.clear();
                self.full = None;
                self.page = 0;
                self.view = TrayView::List;
            }
            T_SAVE if self.view == TrayView::List => self.save(a),
            T_PREV | T_NEXT if self.view == TrayView::List => {
                let pages = self.pages();
                let next = if id == T_NEXT { (self.page + 1).min(pages - 1) } else { self.page.saturating_sub(1) };
                if next == self.page {
                    return TsResult::None;
                }
                self.page = next;
            }
            i if i >= T_ITEM && self.view == TrayView::List => {
                let ix = (i - T_ITEM) as usize;
                if ix >= self.rows.len() {
                    return TsResult::None;
                }
                self.view = TrayView::Item(ix);
                self.full = None;
                self.layout(self.area);
                let b = self.full_box;
                if let Some(tx) = &self.req_tx {
                    let _ = tx.send(Req::Full { ix, bw: b.w, bh: b.h, dpi: self.dpi });
                }
            }
            _ => return TsResult::None,
        }
        self.layout(self.area);
        TsResult::Changed
    }

    fn save(&mut self, a: &mut App) {
        if self.save_rx.is_some() {
            return;
        }
        if self.rows.is_empty() {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the Mistakes tray has no card to make a notebook of.
            app_toast(a, tr("The tray is empty"), 3000);
            return;
        }
        let name = tray_notebook_name(&self.scope.deck, &crate::vocab_quiz::quiz_date(now_secs()));
        let (tx, rx) = channel::<Result<String, String>>();
        // (the store's state is per thread: the thread is handed the root and the device it makes pages for)
        let (root, dpi) = (store_root(), store_dpi());
        let (mut w, mut h) = (0, 0);
        store_page_size(&mut w, &mut h);
        let (dir, n, scope) = (tray_dir(), name.clone(), self.scope.clone());
        let ok = std::thread::Builder::new().name("anki-tray-save".into()).spawn(move || {
            store_init(&root);
            store_set_device(dpi, w, h);
            let _ = tx.send(tray_save_notebook_in(&dir, &n, &scope));
        });
        if ok.is_ok() {
            self.save_rx = Some(rx);
            self.save_name = name;
        } else {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the Mistakes tray could not be saved as a notebook.
            app_toast(a, tr("Couldn't save the notebook"), 4000);
        }
    }

    /// What the threads have brought: the list and its thumbnails, a card full size, a finished Save. `Changed` when
    /// the sheet is to be drawn again.
    pub fn poll(&mut self, a: &mut App) -> TsResult {
        let mut changed = false;
        if let Some(rx) = &self.save_rx {
            if let Ok(r) = rx.try_recv() {
                self.save_rx = None;
                match r {
                    Ok(_) => {
                        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the Mistakes tray was saved as a notebook; %s is the notebook's name.
                        let msg = tr("Saved as %s").replacen("%s", &self.save_name, 1);
                        app_toast(a, &msg, 4000);
                    }
                    Err(e) => {
                        qlog!("%s", e.as_str());
                        app_toast(a, tr("Couldn't save the notebook"), 4000);
                    }
                }
                self.save_name.clear();
            }
        }
        if !self.open {
            return TsResult::None;
        }
        while let Some(res) = self.res_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            changed = true;
            match res {
                Res::Items(rows) => {
                    self.thumbs = (0..rows.len()).map(|_| None).collect();
                    self.rows = rows;
                    self.loaded = true;
                }
                Res::Thumb { ix, pic } => {
                    if let Some(t) = self.thumbs.get_mut(ix) {
                        *t = Some(pic);
                    }
                }
                Res::Full { ix, pic } => {
                    if self.view == TrayView::Item(ix) {
                        self.full = Some((ix, pic));
                    }
                }
            }
        }
        if changed {
            self.layout(self.area);
            TsResult::Changed
        } else {
            TsResult::None
        }
    }

    /// `view`, `items` (the rows loaded), `thumbs` (their thumbnails that came), `full` (the card shown full size has
    /// come), `saving`: for the scenarios.
    pub fn probe(&self, key: &str) -> Option<String> {
        Some(match key {
            "view" => match self.view {
                TrayView::List => "list".to_string(),
                TrayView::Item(_) => "item".to_string(),
                TrayView::Confirm => "confirm".to_string(),
            },
            "items" => self.rows.len().to_string(),
            "loaded" => u8::from(self.loaded).to_string(),
            "thumbs" => self.thumbs.iter().filter(|t| t.is_some()).count().to_string(),
            "full" => u8::from(self.full.as_ref().is_some_and(|(_, p)| p.is_some())).to_string(),
            "saving" => u8::from(self.save_rx.is_some()).to_string(),
            "page" => (self.page + 1).to_string(),
            _ => return None,
        })
    }

    /// Draws the sheet where `r` meets it; `pressed` is the control a finger is on now.
    pub fn draw(&self, c: &mut Canvas, r: Rect, pressed: Option<Rect>) {
        if !self.open || !rect_overlaps(r, self.rect) {
            return;
        }
        let clip = c.clip;
        canvas_set_clip(c, r);
        let heading = title(&self.scope.deck);
        let inner = ui_sheet(c, self.rect, &heading);
        let small = ui_small_size();
        match self.view {
            TrayView::List => {
                if self.rows.is_empty() {
                    // TRANSLATORS: the Anki Mistakes tray sheet when it holds no card (about 1400 px at 44 px): cards highlighted before they are answered land here.
                    let msg = if self.loaded { tr("No cards yet. A card you highlight before answering lands here.") } else { "" };
                    ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, Rect { y: inner.y + ui_px(40.0), h: ui_px(260.0), ..inner }, msg, 3, true, 0);
                }
                for (id, rr) in &self.ctrls {
                    if *id >= T_ITEM {
                        self.draw_row(c, (*id - T_ITEM) as usize, *rr, small, pressed == Some(*rr));
                    }
                }
                if self.pages() > 1 {
                    let (p, n) = (self.ctrls.iter().find(|(i, _)| *i == T_PREV), self.ctrls.iter().find(|(i, _)| *i == T_NEXT));
                    if let (Some((_, pr)), Some((_, nr))) = (p, n) {
                        ui_button(c, *pr, IconKind::Prev, "", ButtonStyle::Plain);
                        ui_button(c, *nr, IconKind::Next, "", ButtonStyle::Plain);
                        let mid = Rect { x: pr.x + pr.w, y: pr.y, w: nr.x - pr.x - pr.w, h: pr.h };
                        ui_text(c, FontFace::Regular, small, small * 0.7, mid, &cformat!("%d/%d", (self.page + 1) as i32, self.pages() as i32), 1, true, 0);
                    }
                }
            }
            TrayView::Item(ix) => {
                let b = self.full_box;
                match &self.full {
                    Some((i, Some(pic))) if *i == ix => {
                        let (x, y) = (b.x + (b.w - pic.w) / 2, b.y + (b.h - pic.h) / 2);
                        canvas_blit(c, pic, Rect { x: 0, y: 0, w: pic.w, h: pic.h }, x, y);
                        canvas_rect_outline(c, Rect { x, y, w: pic.w, h: pic.h }, ui_px(2.0).max(1), 0);
                    }
                    Some((i, None)) if *i == ix => {
                        // TRANSLATORS: shown on the Anki Mistakes tray sheet in place of a card whose picture could not be read (about 1400 px at 44 px).
                        ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, b, tr("This card's picture could not be read."), 2, true, 0);
                    }
                    _ => {}
                }
            }
            TrayView::Confirm => {
                let n = self.confirm_n as i32;
                let q = cformat!(ng_("Clear %d card from the tray?", "Clear %d cards from the tray?", i64::from(n)), n);
                ui_text(c, FontFace::Bold, ui_text_size(), ui_text_size() * 0.7, Rect { y: inner.y + ui_px(120.0), h: ui_px(300.0), ..inner }, &q, 3, true, 0);
            }
        }
        for (id, rr) in &self.ctrls {
            if *id < T_ITEM && *id != T_PREV && *id != T_NEXT {
                let style = if pressed == Some(*rr) {
                    ButtonStyle::Selected
                } else if matches!(*id, T_CONFIRM | T_BACK | T_CLOSE) {
                    ButtonStyle::Primary
                } else if *id == T_SAVE && self.save_rx.is_some() {
                    ButtonStyle::Disabled
                } else {
                    ButtonStyle::Plain
                };
                ui_button(c, *rr, IconKind::None, btn(*id), style);
            }
        }
        c.clip = clip;
    }

    fn draw_row(&self, c: &mut Canvas, ix: usize, rr: Rect, small: f32, pressed: bool) {
        let Some(row) = self.rows.get(ix) else { return };
        canvas_rect_outline(c, rr, ui_px(if pressed { 9.0 } else { 3.0 }).max(1), 0);
        let pad = ui_px(14.0);
        let tb = Rect { x: rr.x + pad, y: rr.y + pad, w: ui_px(THUMB_PX), h: rr.h - 2 * pad };
        if let Some(Some(t)) = self.thumbs.get(ix) {
            let (x, y) = (tb.x + (tb.w - t.w).max(0) / 2, tb.y + (tb.h - t.h).max(0) / 2);
            canvas_blit(c, t, Rect { x: 0, y: 0, w: t.w, h: t.h }, x, y);
            canvas_rect_outline(c, Rect { x, y, w: t.w, h: t.h }, 1, 0);
        } else {
            canvas_rect_outline(c, tb, 1, 160);
        }
        let tx = tb.x + tb.w + pad * 2;
        let text = Rect { x: tx, y: rr.y + pad, w: (rr.x + rr.w - pad - tx).max(0), h: rr.h - 2 * pad };
        let line = small * 1.5;
        let deck = deck_display(&row.deck);
        let (top, mid, low) = (
            Rect { h: line as i32, ..text },
            Rect { y: text.y + line as i32 + pad / 2, h: text.h - 2 * line as i32 - pad, ..text },
            Rect { y: text.y + text.h - line as i32, h: line as i32, ..text },
        );
        ui_text(c, FontFace::Bold, small, small * 0.7, top, &deck, 1, false, 0);
        if row.front.chars().any(crate::ai_script::is_arabic_script) {
            draw_front_rtl(c, &row.front, ui_text_size() * 0.85, mid);
        } else {
            ui_text(c, FontFace::Regular, ui_text_size() * 0.85, small * 0.8, mid, &row.front, 2, false, 0);
        }
        ui_text(c, FontFace::Regular, small * 0.9, small * 0.6, low, &row_time(row.time), 1, false, 80);
    }
}

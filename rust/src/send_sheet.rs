//! "Send to…": the one-screen sheet the Library's notebook menu opens (`Modal::Send`). It picks the
//! destination (rows cycle through those matching the notebook's folder), whether to transcribe and
//! which prompt, then hands back a `SendRequest` for `send_queue`. Static: one card, redrawn with
//! `RefreshMode::Ui` on a change, no animation.
//! Design: docs/superpowers/specs/2026-11-30-grimoire-send-to-github-design.md.

use crate::prelude::*;
use crate::send_config::{send_destinations_for, send_load_destinations, send_read_destinations, Destination};
use crate::send_job::{send_env, send_queue, SendEnv, SendRequest};

const SS_DEST: i32 = 1;
const SS_OCR: i32 = 2;
const SS_PROMPT: i32 = 3;
const SS_CANCEL: i32 = 4;
const SS_SEND: i32 = 5;

/// The sheet's controls by the names scripts and tests tap (`tap library send.dest`).
const SS_NAMES: [(i32, &str); 5] = [(SS_DEST, "send.dest"), (SS_OCR, "send.ocr"), (SS_PROMPT, "send.prompt"), (SS_CANCEL, "send.cancel"), (SS_SEND, "send.send")];

#[derive(Default)]
pub struct SendSheet {
    pub open: bool,
    pub nb_id: String,
    /// the notebook's name, and its pages (the title)
    pub name: String,
    pub pages: i32,
    /// the destinations matching the notebook's folder, in destinations.ini's order
    pub dests: Vec<Destination>,
    pub dest_ix: usize,
    pub ocr: bool,
    /// into the destination's `prompts`
    pub prompt_ix: usize,
    /// the card, as last drawn
    pub rect: Rect,
    pub hits: HitList,
    pub press: Press,
    pub pressed: Hit,
    pub has_pressed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SsResult {
    None,
    Close,
    Changed,
    Send(SendRequest),
}

/// Whether the notebook's menu offers Send to…: at least one destination in destinations.ini matches its folder.
/// Quiet: the menu asks on every draw, so config warnings are logged only when the sheet opens.
pub fn send_offered(env: &SendEnv, nb: &NotebookInfo) -> bool {
    !send_destinations_for(&send_read_destinations(&env.send_dir).0, nb.folder.as_str()).is_empty()
}

fn dest(s: &SendSheet) -> Option<&Destination> {
    s.dests.get(s.dest_ix)
}

// The destination's own transcribe and prompt (its `prompt` when it is among `prompts`, else the first).
fn reset_defaults(s: &mut SendSheet) {
    let (ocr, ix) = match dest(s) {
        Some(d) => (d.ocr, d.prompts.iter().position(|p| *p == d.prompt).unwrap_or(0)),
        None => (false, 0),
    };
    s.ocr = ocr;
    s.prompt_ix = ix;
}

pub fn send_sheet_open(s: &mut SendSheet, nb: &NotebookInfo, dests: Vec<Destination>) {
    s.open = !dests.is_empty();
    s.nb_id = nb.id.as_str().to_string();
    s.name = nb.name.as_str().to_string();
    s.pages = nb.npages();
    s.dests = dests;
    s.dest_ix = 0;
    s.rect = RECT_EMPTY;
    hits_clear(&mut s.hits);
    s.has_pressed = false;
    reset_defaults(s);
}

/// The Library's way in: the destinations matching the notebook's folder, read from send_env()'s send dir.
pub fn send_sheet_open_for(s: &mut SendSheet, nb: &NotebookInfo) {
    let dests = send_destinations_for(&send_load_destinations(&send_env().send_dir), nb.folder.as_str());
    send_sheet_open(s, nb, dests);
}

fn prompt(s: &SendSheet) -> &str {
    dest(s).and_then(|d| d.prompts.get(s.prompt_ix)).map_or("", String::as_str)
}

fn prompt_shown(s: &SendSheet) -> bool {
    s.ocr && dest(s).is_some_and(|d| !d.prompts.is_empty())
}

fn title(s: &SendSheet, name: &str) -> String {
    let mut t = String::new();
    // TRANSLATORS: the Send sheet's title (about 1600 px at 64 px in bold): %s is the notebook's name, %d its pages.
    csnprintf!(&mut t, 512, ng_("Send \u{201c}%s\u{201d} (%d page)", "Send \u{201c}%s\u{201d} (%d pages)", s.pages as i64), name, s.pages);
    t
}

// The title with the name shortened ("..." at its end: the pixel faces have no ellipsis) until it fits w at the sheet's title size.
fn title_fit(s: &SendSheet, w: i32) -> String {
    let fits = |t: &str| font_measure(FontFace::Bold, ui_title_size(), t).max(font_measure(FontFace::Title, ui_title_size(), t)) <= w;
    let mut label = String::new();
    let name = ui_name_label(&s.name, &mut label, 256).to_string();
    let mut t = title(s, &name);
    let chars: Vec<char> = name.chars().collect();
    let mut n = chars.len();
    while !fits(&t) && n > 1 {
        n -= 1;
        let short: String = chars[..n].iter().collect::<String>() + "...";
        t = title(s, short.trim_end());
    }
    t
}

fn act(s: &mut SendSheet, id: i32) -> SsResult {
    match id {
        SS_DEST if s.dests.len() > 1 => {
            s.dest_ix = (s.dest_ix + 1) % s.dests.len();
            reset_defaults(s);
            SsResult::Changed
        }
        SS_OCR if dest(s).is_some() => {
            s.ocr = !s.ocr;
            SsResult::Changed
        }
        SS_PROMPT if prompt_shown(s) && dest(s).is_some_and(|d| d.prompts.len() > 1) => {
            let n = dest(s).map_or(1, |d| d.prompts.len());
            s.prompt_ix = (s.prompt_ix + 1) % n;
            SsResult::Changed
        }
        SS_CANCEL => {
            s.open = false;
            SsResult::Close
        }
        SS_SEND => match dest(s) {
            Some(d) => {
                let req = SendRequest { nb_id: s.nb_id.clone(), dest_key: d.key.clone(), ocr: s.ocr, prompt: prompt(s).to_string() };
                s.open = false;
                SsResult::Send(req)
            }
            None => SsResult::None,
        },
        _ => SsResult::None,
    }
}

/// A control's action by its name (`send.dest`, `send.ocr`, `send.prompt`, `send.cancel`, `send.send`).
pub fn send_sheet_tap(s: &mut SendSheet, name: &str) -> SsResult {
    if !s.open {
        return SsResult::None;
    }
    match SS_NAMES.iter().find(|(_, n)| *n == name) {
        Some(&(id, _)) => act(s, id),
        None => SsResult::None,
    }
}

/// Draws the sheet over screen area r; returns its card (RECT_EMPTY while closed).
pub fn send_sheet_draw(s: &mut SendSheet, a: &mut App, r: Rect) -> Rect {
    hits_clear(&mut s.hits);
    if !s.open {
        s.rect = RECT_EMPTY;
        return RECT_EMPTY;
    }
    // (rows at least 9 mm: a finger's target)
    let rh = ui_px(130.0).max(mm_to_px(9.0, a.dpi).round() as i32);
    let gap = ui_px(20.0);
    let show_prompt = prompt_shown(s);
    let rows = 2 + show_prompt as i32;
    let body = rows * (rh + gap) + gap + rh;
    let frame = ui_sheet_inner(Rect::new(0, 0, 1000, 10000), true);
    let mut card = crate::library::sheet_rect(r.w, r.h, body + 10000 - frame.h);
    card.x += r.x;
    card.y += r.y;
    let title = title_fit(s, card.w - ui_px(160.0));

    let mut dl = String::new();
    // TRANSLATORS: the Send sheet's row (about 1500 px at 44 px): %s is the destination's name from send/destinations.ini;
    // tapping the row picks the next destination.
    csnprintf!(&mut dl, 512, tr("Destination: %s"), dest(s).map_or("", |d| d.label.as_str()));
    let mut pl = String::new();
    // TRANSLATORS: the Send sheet's row (about 1500 px at 44 px): %s is the prompt's name (how GitHub transcribes the
    // handwriting); tapping the row picks the next one.
    csnprintf!(&mut pl, 512, tr("Prompt: %s"), prompt(s));
    let c = &mut a.screen;
    let inner = ui_sheet(c, card, &title);
    let mut y = inner.y;
    let dr = Rect::new(inner.x, y, inner.w, rh);
    let dest_icon = if s.dests.len() > 1 { IconKind::Next } else { IconKind::Share };
    ui_row(c, dr, &Row::new(dest_icon, &dl).named());
    hits_add(&mut s.hits, dr, SS_DEST, 0);
    y += rh + gap;
    let or = Rect::new(inner.x, y, inner.w, rh);
    // TRANSLATORS: the Send sheet's on/off row (about 1300 px at 44 px): GitHub turns the handwriting into text.
    ui_row(c, or, &Row::toggled(IconKind::Pencil, tr("Transcribe"), s.ocr));
    hits_add(&mut s.hits, or, SS_OCR, 0);
    y += rh + gap;
    if show_prompt {
        let pr = Rect::new(inner.x, y, inner.w, rh);
        let multi = dest(s).is_some_and(|d| d.prompts.len() > 1);
        ui_row(c, pr, &Row::new(if multi { IconKind::Next } else { IconKind::Tune }, &pl).named());
        hits_add(&mut s.hits, pr, SS_PROMPT, 0);
        y += rh + gap;
    }
    y += gap;
    let bw = (inner.w - gap) / 2;
    let cr = Rect::new(inner.x, y, bw, rh);
    let sr = Rect::new(inner.x + inner.w - bw, y, bw, rh);
    // TRANSLATORS: the Send sheet's buttons (about 740 px at 44 px each): close it, or send the notebook.
    ui_button(c, cr, IconKind::Close, tr("Cancel"), ButtonStyle::Plain);
    // TRANSLATORS: (see "Cancel" above) sends the notebook to the destination.
    ui_button(c, sr, IconKind::Share, tr("Send"), ButtonStyle::Primary);
    hits_add(&mut s.hits, cr, SS_CANCEL, 0);
    hits_add(&mut s.hits, sr, SS_SEND, 0);
    s.rect = card;
    card
}

/// A contact on the screen while the sheet is up: its controls on a tap, a tap outside the card closes it.
/// `dirty`: what it drew and the caller refreshes (Ui) when the result is None.
pub fn send_sheet_pointer(s: &mut SendSheet, a: &mut App, ev: &InEvent, dirty: &mut Rect) -> SsResult {
    *dirty = RECT_EMPTY;
    let ph = app_pointer_phase(ev);
    if !s.open || ph < 0 {
        return SsResult::None;
    }
    if ph == 0 {
        press_begin(&mut s.press, ev.x, ev.y, ev.t_ms);
        let h = hits_find(&s.hits, ev.x, ev.y).copied();
        s.has_pressed = true;
        match h {
            Some(h) => {
                s.pressed = h;
                app_press_feedback(a, h.r);
            }
            None if !rect_contains(s.rect, ev.x as i32, ev.y as i32) => s.pressed = Hit { id: -1, arg: 0, r: RECT_EMPTY },
            None => s.has_pressed = false,
        }
        return SsResult::None;
    }
    if !s.has_pressed {
        return SsResult::None;
    }
    press_move(&mut s.press, ev.x, ev.y);
    if ph == 1 {
        return SsResult::None;
    }
    s.has_pressed = false;
    let h = s.pressed;
    if h.id == -1 {
        if !touch_cancelled(ev) && !s.press.moved {
            s.open = false;
            return SsResult::Close;
        }
        return SsResult::None;
    }
    canvas_invert(&mut a.screen, h.r);
    *dirty = h.r;
    if touch_cancelled(ev) || !press_is_tap(&s.press, h.r) {
        return SsResult::None;
    }
    act(s, h.id)
}

/// The Library's end of Send: queue the job (always with send_env(), where poll_jobs reads the result) and
/// say so until the result's toast replaces it, or say at once that it could not be queued. The sheet is
/// closed by then.
pub fn send_sheet_submit(a: &mut App, req: &SendRequest, label: &str) {
    if !send_queue(&send_env(), req) {
        // TRANSLATORS: a toast when a send could not even start (the request file could not be written).
        app_toast(a, tr("Send failed: couldn't save the request"), 6000);
        return;
    }
    let mut msg = String::new();
    // TRANSLATORS: a toast while a notebook uploads (about 1700 px at 44 px): %s is the destination's name.
    csnprintf!(&mut msg, 256, tr("Sending to %s..."), label);
    app_toast(a, &msg, 120000);
}

/// The open destination's label (the toast names it once the sheet has closed).
pub fn send_sheet_label(s: &SendSheet) -> String {
    dest(s).map_or(String::new(), |d| d.label.clone())
}

/// The centre of a named control as last drawn (`tap library send.NAME`).
pub fn send_sheet_control_point(s: &SendSheet, name: &str) -> Option<(f32, f32)> {
    if !s.open {
        return None;
    }
    let id = SS_NAMES.iter().find(|(_, n)| *n == name)?.0;
    s.hits.h.iter().find(|h| h.id == id).map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

/// The control at (x, y) by name, empty for none (`library.ui_at.X.Y`).
pub fn send_sheet_hit_name(s: &SendSheet, x: i32, y: i32) -> String {
    if !s.open {
        return String::new();
    }
    hits_find(&s.hits, x as f32, y as f32).and_then(|h| SS_NAMES.iter().find(|(id, _)| *id == h.id)).map_or(String::new(), |(_, n)| n.to_string())
}

/// `library.send.KEY` (KEY: `dest` its label, `ocr` on/off, `prompt` its name or "", `title`); None while closed.
pub fn send_sheet_probe(s: &SendSheet, key: &str) -> Option<String> {
    if !s.open {
        return None;
    }
    match key {
        "dest" => Some(send_sheet_label(s)),
        "ocr" => Some(if s.ocr { "on" } else { "off" }.to_string()),
        "prompt" => Some(prompt(s).to_string()),
        "title" => Some(title(s, &s.name)),
        _ => None,
    }
}

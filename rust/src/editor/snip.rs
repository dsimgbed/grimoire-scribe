//! Snip mode and page-only capture (fork: Snip).
//!
//! Snip mode lets the writer drag a rectangle over the open page (with pen or finger) and save
//! that region as a grayscale PNG with embedded source metadata (`snip.rs`). Capture draws the
//! page alone — never cropping `a.screen` — so the panel, status bar, link outlines, badges and
//! snip outline stay out of the picture. PNG encoding and atomic writing run in `snip_tick` once
//! no contact is down, keeping the pen's path free of blocking work.

use super::*;

mod place; // phase B: a snip placed onto the open page's paper
mod drawer; // the Snips drawer beside the page
pub(super) use drawer::{
    drawer_back, drawer_button_extra, drawer_cuts, drawer_cuts_pinch, drawer_draw, drawer_live_clip, drawer_panel_button, drawer_toggle,
};
pub(super) use place::snip_place_begin;

/// Minimum box width and height in millimetres; a smaller drag is treated as a tap and ignored.
pub(crate) const SNIP_MIN_MM: f32 = 3.0;
/// Show the "Saving snip…" toast only when the captured box exceeds one million pixels.
const SNIP_SAVING_TOAST_PX: i64 = 1_000_000;

/// Bar button hit ids for the Save / Pin / Cancel bar shown under (or above) a dragged box.
const B_SAVE: i32 = 1;
const B_PIN: i32 = 2;
const B_CANCEL: i32 = 3;
/// Placing's bar (phase B): Smaller / Larger / Place / Cancel (Cancel is `B_CANCEL`).
const B_SMALLER: i32 = 4;
const B_LARGER: i32 = 5;
const B_PLACE: i32 = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SnipMode {
    #[default]
    Off,
    Armed,
    Dragging,
    Boxed,
    Saving,
    /// Phase B: a snip from the tray is over the page, to be moved and sized, then placed onto its paper.
    Placing,
}

#[derive(Default)]
pub(crate) struct SnipState {
    pub mode: SnipMode,
    /// Page id the mode began on.
    pub page: u32,
    /// Id of the notebook the mode began in (page ids count from 1 in every notebook).
    notebook: String,
    /// Current snip box in screen pixels.
    pub box_: Rect,
    /// Drag start corner in screen pixels.
    pub drag0: (f32, f32),
    /// Save / Pin / Cancel bar rect in screen pixels.
    pub bar: Rect,
    /// Hit rects for the bar buttons (`B_SAVE`, `B_PIN`, `B_CANCEL`).
    pub hits: HitList,
    /// Pin chosen: pin the snip card once saved (Task 5).
    pub pin_after: bool,
    /// Captured canvas and metadata waiting for `snip_tick` to encode and write.
    pub pending: Option<(Canvas, SnipMeta)>,
    /// File name last saved (e.g. `"Snip 1.png"`).
    pub last: String,
    /// The Snips tray and viewer sheet (Task 4).
    pub sheet: crate::snipsheet::SnipSheet,
    /// The pinned snip card (Task 5).
    pub card: crate::snipcard::SnipCard,
    /// Screen size `(a.w, a.h)` when Snip mode began, used to drop the mode on a turn.
    screen: (i32, i32),
    /// Screen rect of the pending capture (promoted to `last_box` on successful write).
    pending_box: Rect,
    /// Screen rect of the last successfully saved capture (for `editor.snip.last_matches_page`).
    last_box: Rect,
    /// Bar button currently held down: `(rect, hit_id)`.
    pressed: Option<(Rect, i32)>,
    /// Press tracker for a bar button tap.
    press: Press,
    /// Whether `Owner::Snip` currently belongs to a contact that started on the pinned card's band.
    card_active: bool,
    /// Pinned card header button currently held down: `(rect, hit_id)`.
    card_pressed: Option<(Rect, i32)>,
    /// Press tracker for a pinned card header button tap.
    card_press: Press,
    /// Page rect of the snip Go to source last opened (for `editor.snip.source_rect`).
    go_rect: Rect,
    /// Placing (phase B): the snip's pixels, decoded once when placing began.
    place: Option<Canvas>,
    /// Placing: where the snip goes, in page px (its size is the picture's times `place_scale`).
    place_rect: Rect,
    /// Placing: page px per snip px.
    place_scale: f32,
    /// Placing: a contact moving the snip: where it came down (screen px) and `place_rect` then.
    place_grab: Option<(f32, f32, Rect)>,
    /// Placing: a contact has moved the snip since it came down (its pixels are left out until the lift).
    place_moved: bool,
    /// Placing: the press of a contact moving the snip (it moves only once past the tap slop).
    place_press: Press,
    /// Screen px a contact under way (a Snip drag, a snip being moved) has refreshed fast: its lift refreshes them
    /// again (a fast refresh leaves the page's grays dithered black and white, the rules too).
    fast_dirty: Rect,
    /// Placing: the snip's file name (for the log and the placed list's record).
    place_file: String,
    /// Placing a picked-up snip (phase A): the paper it was first placed onto, which Place puts it onto again.
    place_base: Option<PaperKind>,
    /// The Snips drawer beside the page (editor/snip/drawer.rs).
    pub drawer: crate::snipdrawer::SnipDrawer,
    /// Whether `Owner::Snip` belongs to a contact that started on the drawer.
    drawer_active: bool,
    /// The drawer's hit under that contact: `(rect, id, arg)`.
    drawer_pressed: Option<(Rect, i32, i32)>,
    /// Press tracker for a tap on the drawer.
    drawer_press: Press,
    /// The contact on the drawer has picked a snip up (held): its lift does nothing more.
    drawer_hold_fired: bool,
}

impl SnipState {
    /// Whether the Snips sheet (tray or viewer) is open over the page.
    pub fn sheet_up(&self) -> bool {
        self.sheet.open
    }

    /// Whether Snip takes the pen (never ink): Snip mode active or the Snips sheet open.
    pub fn takes_pen(&self) -> bool {
        self.sheet.open || self.mode != SnipMode::Off
    }
}

/// Whether the panel's tool button shows Snip mode (any non-Off state).
pub(super) fn snip_shown(s: &EditorState) -> bool {
    s.snip.mode != SnipMode::Off
}

/// Screen bounds the page occupies (inside the screen and below any reserved status strip).
fn page_bounds(a: &App) -> Rect {
    let top = status_reserved(a);
    rect_intersect(page_on_screen(a), Rect { x: 0, y: top, w: a.w, h: a.h - top })
}

/// Drag corners `p0`..`p1` (screen px) ordered and held to the page on screen.
fn drag_box(a: &App, p0: (f32, f32), p1: (f32, f32)) -> Rect {
    let x0 = p0.0.min(p1.0).round() as i32;
    let y0 = p0.1.min(p1.1).round() as i32;
    let x1 = p0.0.max(p1.0).round() as i32;
    let y1 = p0.1.max(p1.1).round() as i32;
    rect_intersect(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, page_bounds(a))
}

/// Margin in screen px around a box's edges for its dashes and white halo.
fn box_pad(dpi: f32) -> i32 {
    mm_to_px(2.0, dpi).round() as i32
}

/// Dirty screen rect covering an old and a new box outline.
fn box_dirty(a: &App, was: Rect, now: Rect) -> Rect {
    let pad = box_pad(a.dpi);
    let r0 = if rect_is_empty(was) { RECT_EMPTY } else { rect_inflate(was, pad) };
    let r1 = if rect_is_empty(now) { RECT_EMPTY } else { rect_inflate(now, pad) };
    rect_union(r0, r1)
}

/// The screen px the contact under way refreshed fast (`fast_dirty`), to be refreshed again: taken, so empty after.
fn take_fast_dirty(a: &mut App) -> Rect {
    std::mem::replace(&mut ed(a).snip.fast_dirty, RECT_EMPTY)
}

/// Dirty screen rect covering the current box outline and bar.
fn overlay_rect(a: &App) -> Rect {
    let s = ed_ref(a);
    let bx = if rect_is_empty(s.snip.box_) { RECT_EMPTY } else { rect_inflate(s.snip.box_, box_pad(a.dpi)) };
    rect_union(bx, s.snip.bar)
}

/// Whether Snip mode is stale (another sheet is up, the open page or notebook changed, or the screen turned).
fn snip_is_stale(a: &App) -> bool {
    let s = ed_ref(a);
    if matches!(s.snip.mode, SnipMode::Off | SnipMode::Saving) {
        return false;
    }
    let page_gone = !s.open || s.open_pid() != s.snip.page || s.nb.id.as_str() != s.snip.notebook;
    let turned = s.snip.screen != (a.w, a.h);
    sheet_open(s) || page_gone || turned
}

/// Drops Snip mode when stale and composes/refreshes away any outline and bar pixels on screen.
fn snip_stale_clear(a: &mut App) -> bool {
    if !snip_is_stale(a) {
        return false;
    }
    let dirty = overlay_rect(a);
    let s = ed(a);
    if s.owner == Owner::Snip {
        s.owner = Owner::None;
    }
    s.snip.mode = SnipMode::Off;
    s.snip.page = 0;
    s.snip.screen = (0, 0);
    s.snip.box_ = RECT_EMPTY;
    s.snip.bar = RECT_EMPTY;
    hits_clear(&mut s.snip.hits);
    s.snip.pin_after = false;
    s.snip.pressed = None;
    place::place_clear(&mut s.snip);
    if !rect_is_empty(dirty) {
        compose(a, dirty);
        app_invalidate(a, dirty, RefreshMode::Ui);
    }
    if !ed_ref(a).pv.open {
        repaint_panel(a, RefreshMode::Ui);
    }
    true
}

/// Enters Snip mode on the open page (clearing any selection or front sheet).
/// Refuses with a toast only when no page is open; read-only pages can be snipped.
pub(super) fn snip_mode_enter(a: &mut App) {
    let pid = {
        let s = ed_ref(a);
        if s.open { s.open_pid() } else { 0 }
    };
    if pid == 0 {
        // TRANSLATORS: a toast (one line): the Snip action was triggered while no page is open.
        app_toast(a, tr("No page open."), 3000);
        return;
    }
    if ed_ref(a).snip.mode == SnipMode::Saving {
        return;
    }
    let old = overlay_rect(a);
    sel_off(a);
    close_front(a, true);
    let (aw, ah) = (a.w, a.h);
    let s = ed(a);
    if s.owner == Owner::Snip {
        s.owner = Owner::None;
    }
    s.snip.mode = SnipMode::Armed;
    s.snip.page = pid;
    s.snip.notebook = s.nb.id.as_str().to_string();
    s.snip.screen = (aw, ah);
    s.snip.box_ = RECT_EMPTY;
    s.snip.bar = RECT_EMPTY;
    hits_clear(&mut s.snip.hits);
    s.snip.pin_after = false;
    s.snip.pending = None;
    s.snip.pressed = None;
    place::place_clear(&mut s.snip);
    if !rect_is_empty(old) {
        compose(a, old);
        app_invalidate(a, old, RefreshMode::Ui);
    }
    repaint_panel(a, RefreshMode::Ui);
}

/// Leaves Snip mode and refreshes the box and bar's rect with `RefreshMode::Ui`.
pub(super) fn snip_mode_leave(a: &mut App) {
    if ed_ref(a).snip.mode == SnipMode::Off {
        return;
    }
    let dirty = overlay_rect(a);
    let s = ed(a);
    if s.owner == Owner::Snip {
        s.owner = Owner::None;
    }
    s.snip.mode = SnipMode::Off;
    s.snip.page = 0;
    s.snip.screen = (0, 0);
    s.snip.box_ = RECT_EMPTY;
    s.snip.bar = RECT_EMPTY;
    hits_clear(&mut s.snip.hits);
    s.snip.pin_after = false;
    s.snip.pending = None;
    s.snip.pressed = None;
    place::place_clear(&mut s.snip);
    if !rect_is_empty(dirty) {
        compose(a, dirty);
        app_invalidate(a, dirty, RefreshMode::Ui);
    }
    repaint_panel(a, RefreshMode::Ui);
}

/// Captures `sr` (screen px) of the page alone — never reading `a.screen`'s pixels.
/// At 1:1 identity view this copies straight from `page_canvas`; otherwise it runs `blit_view`
/// into a screen-sized scratch canvas swapped temporarily with `a.screen`.
pub(super) fn snip_capture(a: &mut App, sr: Rect) -> Option<Canvas> {
    let sr = rect_intersect(sr, Rect { x: 0, y: 0, w: a.w, h: a.h });
    if rect_is_empty(sr) || ed_ref(a).page_canvas.px.is_empty() {
        return None;
    }
    let mut out = Canvas::default();
    if canvas_init(&mut out, sr.w, sr.h) != 0 {
        return None;
    }
    if view_identity(a) {
        canvas_blit(&mut out, &ed_ref(a).page_canvas, sr, 0, 0);
        return Some(out);
    }
    let mut scratch = Canvas::default();
    if canvas_init(&mut scratch, a.w, a.h) != 0 {
        return None;
    }
    std::mem::swap(&mut a.screen, &mut scratch);
    blit_view(a, sr);
    std::mem::swap(&mut a.screen, &mut scratch);
    canvas_blit(&mut out, &scratch, sr, 0, 0);
    Some(out)
}

/// Lays out the Save / Pin / Cancel bar under `box_` (or above it when there is no room below),
/// avoiding the side panel horizontally just as Select mode's bar does.
fn layout_bar(a: &mut App) {
    let (aw, ah) = (a.w, a.h);
    let top = status_reserved(a);
    let s = ed(a);
    let bx = s.snip.box_;
    let bh = ui_px(100.0);
    let m = ui_px(15.0);
    let h = bh + 2 * m;
    let below = bx.y + bx.h + ui_px(30.0);
    let y = if below + h <= ah - ui_px(20.0) {
        below
    } else {
        (bx.y - ui_px(30.0) - h).max(top + ui_px(10.0))
    };
    let (mut lo, mut hi) = (ui_px(10.0), aw - ui_px(10.0));
    let pn = s.panel;
    if !rect_is_empty(pn) && pn.y < y + h && pn.y + pn.h > y {
        if pn.x > aw / 2 {
            hi = hi.min(pn.x - ui_px(10.0));
        } else if pn.x + pn.w < aw / 2 {
            lo = lo.max(pn.x + pn.w + ui_px(10.0));
        }
    }
    let ids: &[i32] = if s.snip.mode == SnipMode::Placing {
        &[B_SMALLER, B_LARGER, B_PLACE, B_CANCEL]
    } else {
        &[B_SAVE, B_PIN, B_CANCEL]
    };
    let n = ids.len() as i32;
    let bw = ((hi - lo - (n + 1) * m) / n).min(ui_px(240.0)).max(ui_px(160.0));
    let w = n * bw + (n + 1) * m;
    let want = bx.x + bx.w / 2 - w / 2;
    let x = clampi(want, lo, (hi - w).max(lo));
    s.snip.bar = Rect { x, y, w, h };
    hits_clear(&mut s.snip.hits);
    let mut at = x + m;
    for &id in ids {
        hits_add(&mut s.snip.hits, Rect { x: at, y: y + m, w: bw, h: bh }, id, 0);
        at += bw + m;
    }
}

fn bar_label(id: i32) -> &'static str {
    match id {
        // TRANSLATORS: Snip mode's bar under the dragged box (a button, about 240 px at 44 px): saves the snip to grimoire/snips.
        B_SAVE => c_("snip", "Save"),
        // TRANSLATORS: Snip mode's bar under the dragged box (a button, about 240 px at 44 px): saves the snip and pins it as a card over the page.
        B_PIN => c_("snip", "Pin"),
        // TRANSLATORS: Snip mode's bar under the dragged box (a button, about 240 px at 44 px): discards the box and leaves Snip mode.
        B_CANCEL => c_("snip", "Cancel"),
        // TRANSLATORS: the bar while a snip is being placed onto the page (a button, about 240 px at 44 px): makes the snip smaller.
        B_SMALLER => c_("snip", "Smaller"),
        // TRANSLATORS: the bar while a snip is being placed onto the page (a button, about 240 px at 44 px): makes the snip larger.
        B_LARGER => c_("snip", "Larger"),
        // TRANSLATORS: the bar while a snip is being placed onto the page (a button, about 240 px at 44 px): makes the snip part of the page's paper (Undo takes it off).
        B_PLACE => c_("snip", "Place"),
        _ => "",
    }
}

/// Captures the boxed region of the page into `pending`, composes away the outline and bar,
/// and transitions to `SnipMode::Saving` so `snip_tick` encodes and writes the PNG off-contact.
fn snip_commit(a: &mut App, pin: bool) {
    let sr = ed_ref(a).snip.box_;
    let dirty = overlay_rect(a);
    let meta = {
        let s = ed_ref(a);
        let (mut px0, mut py0, mut px1, mut py1) = (0.0, 0.0, 0.0, 0.0);
        to_page(s, sr.x as f32, sr.y as f32, &mut px0, &mut py0);
        to_page(s, (sr.x + sr.w) as f32, (sr.y + sr.h) as f32, &mut px1, &mut py1);
        let x0 = px0.min(px1).clamp(0.0, s.pgw as f32).round() as i32;
        let y0 = py0.min(py1).clamp(0.0, s.pgh as f32).round() as i32;
        let x1 = px0.max(px1).clamp(0.0, s.pgw as f32).round() as i32;
        let y1 = py0.max(py1).clamp(0.0, s.pgh as f32).round() as i32;
        let tm = local_tm(wall_time());
        let created = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        );
        SnipMeta {
            v: 1,
            created,
            nb: s.nb.id.as_str().to_string(),
            page: s.open_pid(),
            nbname: s.nb.name.as_str().to_string(),
            pageno: s.index + 1,
            rect: Rect { x: x0, y: y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) },
            zoom: s.zoom,
        }
    };
    let Some(canvas) = snip_capture(a, sr) else {
        snip_mode_leave(a);
        app_toast(a, &snip_err_text(SnipErr::Write), 4000);
        return;
    };
    {
        let s = ed(a);
        s.snip.mode = SnipMode::Saving;
        s.snip.box_ = RECT_EMPTY;
        s.snip.bar = RECT_EMPTY;
        hits_clear(&mut s.snip.hits);
        s.snip.pressed = None;
        s.snip.pin_after = pin;
        s.snip.pending = Some((canvas, meta));
        s.snip.pending_box = sr;
    }
    if !rect_is_empty(dirty) {
        compose(a, dirty);
        app_invalidate(a, dirty, RefreshMode::Ui);
    }
    if (sr.w as i64) * (sr.h as i64) > SNIP_SAVING_TOAST_PX {
        // TRANSLATORS: a toast (one line): a large captured snip (over 1,000,000 px) is being encoded as a PNG file.
        app_toast(a, tr("Saving snip…"), 3000);
    }
}

/// Handles a contact down in the Snips sheet or Snip mode. Returns true when Snip took the contact.
pub(super) fn snip_down(a: &mut App, ev: &InEvent, _pen: bool) -> bool {
    if ed_ref(a).snip.sheet.open {
        ed(a).owner = Owner::Snip;
        let mut d = RECT_EMPTY;
        let r = with_modal(a, |s| &mut s.snip.sheet, |sh, a| {
            crate::snipsheet::snipsheet_pointer(sh, a, 0, ev, &mut d)
        });
        snips_result(a, r, d);
        return true;
    }
    if drawer::drawer_down(a, ev) {
        return true;
    }
    snip_stale_clear(a);
    let mode = ed_ref(a).snip.mode;
    if matches!(mode, SnipMode::Off | SnipMode::Saving) {
        return card_down(a, ev);
    }
    let (x, y) = (ev.x as i32, ev.y as i32);
    if matches!(mode, SnipMode::Boxed | SnipMode::Placing) {
        let hit = hits_find(&ed_ref(a).snip.hits, ev.x, ev.y).copied();
        if let Some(h) = hit {
            let s = ed(a);
            s.owner = Owner::Snip;
            press_begin(&mut s.snip.press, ev.x, ev.y, ev.t_ms);
            s.snip.pressed = Some((h.r, h.id));
            compose(a, h.r);
            app_invalidate(a, h.r, RefreshMode::Fast);
            return true;
        }
        if rect_contains(ed_ref(a).snip.bar, x, y) {
            ed(a).owner = Owner::Snip;
            return true;
        }
    }
    // The panel's own taps still work while Snip mode is active, and so do the widgets' (a snip being placed is
    // drawn under them).
    if rect_contains(ed_ref(a).panel, x, y) || ed_ref(a).widgets.hit(x, y).is_some() {
        return false;
    }
    if mode == SnipMode::Placing {
        // (the pinned card's buttons work while placing; the rest of its band takes nothing)
        if card_down(a, ev) {
            return true;
        }
        return place::place_down(a, ev);
    }
    let old_box = box_dirty(a, ed_ref(a).snip.box_, RECT_EMPTY);
    let old_bar = ed_ref(a).snip.bar;
    let old = rect_union(old_box, old_bar);
    let next = drag_box(a, (ev.x, ev.y), (ev.x, ev.y));
    {
        let s = ed(a);
        s.owner = Owner::Snip;
        s.snip.mode = SnipMode::Dragging;
        s.snip.drag0 = (ev.x, ev.y);
        // (only a tap picks a placed snip up: a thin drag is not one, however small its box)
        press_begin(&mut s.snip.press, ev.x, ev.y, ev.t_ms);
        s.snip.fast_dirty = old_box;
        s.snip.box_ = next;
        s.snip.bar = RECT_EMPTY;
        hits_clear(&mut s.snip.hits);
        s.snip.pressed = None;
    }
    if !rect_is_empty(old) {
        compose(a, old);
        if !rect_is_empty(old_bar) {
            app_invalidate(a, old_bar, RefreshMode::Ui);
        }
        if !rect_is_empty(old_box) {
            app_invalidate(a, old_box, RefreshMode::Fast);
        }
    }
    true
}

fn snip_button_pointer(a: &mut App, ph: i32, ev: &InEvent) {
    let Some((r, id)) = ed_ref(a).snip.pressed else { return };
    press_move(&mut ed(a).snip.press, ev.x, ev.y);
    if ph == 1 {
        return;
    }
    let p = ed_ref(a).snip.press;
    let cancelled = touch_cancelled(ev);
    let on = rect_contains(r, ev.x as i32, ev.y as i32);
    {
        let s = ed(a);
        s.snip.pressed = None;
        s.owner = Owner::None;
    }
    if !cancelled && on && press_is_tap(&p, r) {
        match id {
            B_SAVE => snip_commit(a, false),
            B_PIN => snip_commit(a, true),
            B_CANCEL => snip_mode_leave(a),
            B_SMALLER => place::place_resize(a, false),
            B_LARGER => place::place_resize(a, true),
            B_PLACE => place::place_commit(a),
            _ => {}
        }
    } else if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, if cancelled { RefreshMode::Fast } else { RefreshMode::Ui });
    }
}

/// Handles move (`ph == 1`) and lift/cancel (`ph == 2`) for `Owner::Snip`.
pub(super) fn snip_pointer(a: &mut App, ph: i32, ev: &InEvent) {
    if ed_ref(a).snip.sheet.open {
        let mut d = RECT_EMPTY;
        let r = with_modal(a, |s| &mut s.snip.sheet, |sh, a| {
            crate::snipsheet::snipsheet_pointer(sh, a, ph, ev, &mut d)
        });
        if ph == 2 {
            ed(a).owner = Owner::None;
        }
        snips_result(a, r, d);
        return;
    }
    if ed_ref(a).snip.drawer_active {
        drawer::drawer_pointer(a, ph, ev);
        return;
    }
    if ed_ref(a).snip.card_active {
        card_pointer(a, ph, ev);
        return;
    }
    if ed_ref(a).snip.pressed.is_some() {
        snip_button_pointer(a, ph, ev);
        return;
    }
    if ed_ref(a).snip.place_grab.is_some() {
        place::place_pointer(a, ph, ev);
        return;
    }
    if ed_ref(a).snip.mode != SnipMode::Dragging {
        if ph == 2 {
            ed(a).owner = Owner::None;
        }
        return;
    }
    let (was, drag0) = {
        let s = ed_ref(a);
        (s.snip.box_, s.snip.drag0)
    };
    let now_box = drag_box(a, drag0, (ev.x, ev.y));
    press_move(&mut ed(a).snip.press, ev.x, ev.y);
    if ph != 2 {
        ed(a).snip.box_ = now_box;
        let dirty = box_dirty(a, was, now_box);
        if !rect_is_empty(dirty) {
            compose(a, dirty);
            app_invalidate(a, dirty, RefreshMode::Fast);
            let s = ed(a);
            s.snip.fast_dirty = rect_union(s.snip.fast_dirty, dirty);
        }
        return;
    }
    ed(a).owner = Owner::None;
    // (all the drag refreshed fast is refreshed again: a box dragged out and back leaves no dithered strip)
    let swept = take_fast_dirty(a);
    let min = mm_to_px(SNIP_MIN_MM, a.dpi);
    if touch_cancelled(ev) || (now_box.w as f32) < min || (now_box.h as f32) < min {
        let dirty = rect_union(box_dirty(a, was, now_box), swept);
        let s = ed(a);
        s.snip.mode = SnipMode::Armed;
        s.snip.box_ = RECT_EMPTY;
        s.snip.bar = RECT_EMPTY;
        hits_clear(&mut s.snip.hits);
        if !rect_is_empty(dirty) {
            compose(a, dirty);
            app_invalidate(a, dirty, RefreshMode::Ui);
        }
        // Phase A: a tap on the last snip placed on this page picks it up again (a tap: a straight line drawn
        // across it makes no box, and picks nothing up).
        if !touch_cancelled(ev) && !ed_ref(a).snip.press.moved {
            let (mut px, mut py) = (0.0, 0.0);
            to_page(ed_ref(a), ev.x, ev.y, &mut px, &mut py);
            place::place_pick_up(a, px, py);
        }
        return;
    }
    ed(a).snip.mode = SnipMode::Boxed;
    ed(a).snip.box_ = now_box;
    layout_bar(a);
    let dirty = rect_union(rect_union(box_dirty(a, was, now_box), swept), ed_ref(a).snip.bar);
    compose(a, dirty);
    app_invalidate(a, dirty, RefreshMode::Ui);
}

/// Cancels an active Snip contact (`Owner::Snip`).
pub(super) fn snip_cancel(a: &mut App) {
    let cancel = InEvent { type_: InType::TouchUp, x: -10000.0, y: -10000.0, value: TOUCH_F_CANCEL, ..Default::default() };
    snip_pointer(a, 2, &cancel);
}

/// Draws the Snips sheet (when open) and the dashed snip outline / Save-Pin-Cancel bar inside `compose`.
pub(super) fn snip_draw_over(a: &mut App, r: Rect) {
    let s = ed_ref(a);
    if s.snip.sheet.open {
        if rect_overlaps(r, s.snip.sheet.rect)
            || (s.snip.sheet.kb.open && rect_overlaps(r, s.snip.sheet.kb.area))
        {
            with_modal(a, |s| &mut s.snip.sheet, crate::snipsheet::snipsheet_draw);
        } else if s.snip.sheet.kb.open {
            a.toast_floor = s.snip.sheet.kb.area.y;
        }
    }
    // Skip drawing without mutating state so snip_tick / snip_down / snip_back can compose away
    // and Ui-refresh the full outline and bar rect.
    if snip_is_stale(a) {
        return;
    }
    let mode = ed_ref(a).snip.mode;
    if !matches!(mode, SnipMode::Dragging | SnipMode::Boxed | SnipMode::Placing) {
        return;
    }
    let boxed = matches!(mode, SnipMode::Boxed | SnipMode::Placing);
    if boxed && rect_is_empty(ed_ref(a).snip.bar) {
        layout_bar(a);
    }
    if mode == SnipMode::Placing {
        // (the view may have moved since: a pinch, a scroll; the bar goes under the snip again then)
        let s = ed(a);
        let now = snip_rect_on_screen(s, s.snip.place_rect);
        if now != s.snip.box_ {
            s.snip.box_ = now;
            if s.snip.place_grab.is_none() && s.snip.pressed.is_none() {
                s.snip.bar = RECT_EMPTY;
            }
        }
    }
    let dpi = a.dpi;
    let (bx, bar, hits, pressed) = {
        let s = ed_ref(a);
        (s.snip.box_, s.snip.bar, s.snip.hits.h.clone(), s.snip.pressed.map(|(pr, _)| pr))
    };
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, r);
    if mode == SnipMode::Placing {
        place::place_draw_pixels(a, r);
    }
    if !rect_is_empty(bx) && rect_overlaps(r, rect_inflate(bx, box_pad(dpi))) {
        let px = |mm: f32| (mm_to_px(mm, dpi).round() as i32).max(1);
        let pieces = if mode == SnipMode::Placing { place::place_pieces(ed_ref(a), r) } else { vec![r] };
        for piece in pieces {
            canvas_set_clip(&mut a.screen, piece);
            canvas_dash_rect(&mut a.screen, bx, px(0.35), px(2.0), px(1.2), px(0.2));
        }
        canvas_set_clip(&mut a.screen, r);
    }
    if boxed && !rect_is_empty(bar) && rect_overlaps(r, bar) {
        let c = &mut a.screen;
        ui_frame(c, bar, ui_px(24.0), 255, true, 0);
        ui_frame(c, bar, ui_px(24.0), 0, false, ui_px(6.0));
        for h in hits {
            let st = if pressed == Some(h.r) {
                ButtonStyle::Selected
            } else if h.id == B_SAVE || h.id == B_PLACE {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Plain
            };
            ui_button(c, h.r, IconKind::None, bar_label(h.id), st);
        }
    }
    a.screen.clip = clip;
}

/// Handles the two holds that enter or switch Snip mode:
/// - Holding `P_PICK_SELECT` in the tool picker for `HOLD_MS` closes the picker and enters Snip mode.
/// - Holding `P_TOOLPICK` on the panel while it shows `TB_SELECT` or `TB_SNIP` switches between Select and Snip.
fn snip_hold_tick(a: &mut App, now: u32) -> bool {
    let pick_select = {
        let s = ed_ref(a);
        s.open
            && s.owner == Owner::Tools
            && s.tools_open
            && !s.shapes_menu
            && !s.pin_mode
            && !s.sp_held
            && !s.tools_press.moved
            && now.wrapping_sub(s.tools_press.t0) >= HOLD_MS
            && hits_find(&s.tools_hits, s.tools_press.x0, s.tools_press.y0)
                .is_some_and(|h| h.id == P_PICK_SELECT)
    };
    if pick_select {
        // Clear the inverted press rect before close_tools composes the picker away so the lift
        // does not invert the page underneath; set sp_held after close_tools and snip_mode_enter
        // (close_front -> close_sheets also resets sp_held) so tools_tap ignores the lift.
        ed(a).tools_pressed = None;
        close_tools(a);
        snip_mode_enter(a);
        ed(a).sp_held = true;
        return true;
    }

    let panel_tb = {
        let s = ed_ref(a);
        if s.open
            && s.owner == Owner::Panel
            && s.has_pressed
            && s.pressed.id == P_TOOLPICK
            && !s.press.moved
            && now.wrapping_sub(s.press.t0) >= HOLD_MS
            && matches!(s.tool_button_shows, TB_SELECT | TB_SNIP)
            && s.snip.mode != SnipMode::Saving
        {
            Some(s.tool_button_shows)
        } else {
            None
        }
    };
    if let Some(tb) = panel_tb {
        ed(a).has_pressed = false;
        if tb == TB_SELECT {
            sel_off(a);
            snip_mode_enter(a);
        } else {
            snip_mode_leave(a);
            sel_toggle(a);
        }
        // Take ownership after entering/leaving so snip_pointer swallows the lift while mode is
        // not Dragging (neither a panel tap nor a new box drag fires).
        ed(a).owner = Owner::Snip;
        return true;
    }
    false
}

/// Drops stale Snip mode, checks tool-picker and panel-button holds, and runs the deferred PNG
/// encode + atomic write when no contact is down.
pub(super) fn snip_tick(a: &mut App, now: u32) {
    snip_stale_clear(a);
    let mut d = RECT_EMPTY;
    if ed_ref(a).open
        && ed_ref(a).owner == Owner::None
        && ed_ref(a).snip.sheet.open
        && with_modal(a, |s| &mut s.snip.sheet, |sh, a| {
            crate::snipsheet::snipsheet_tick(sh, a, now, &mut d)
        })
    {
        app_invalidate(a, d, RefreshMode::Ui);
    }
    if ed_ref(a).open && ed_ref(a).snip.sheet.open && ed_ref(a).snip.sheet.kb.open {
        let mut kb = ed_ref(a).snip.sheet.kb;
        app_keyboard_tick(a, &mut kb, now);
        ed(a).snip.sheet.kb = kb;
    }
    drawer::drawer_tick(a, now);
    if snip_hold_tick(a, now) {
        return;
    }
    if ed_ref(a).open && ed_ref(a).snip.card.pin.is_some() && now.wrapping_sub(ed_ref(a).snip.card.checked_at) >= CARD_CHECK_MS {
        ed(a).snip.card.checked_at = now;
        card_verify(a);
    }
    let ready = {
        let s = ed_ref(a);
        s.snip.mode == SnipMode::Saving && s.owner == Owner::None
    };
    if !ready {
        return;
    }
    let (pending, pin_after, pending_box) = {
        let s = ed(a);
        s.snip.mode = SnipMode::Off;
        s.snip.page = 0;
        s.snip.screen = (0, 0);
        let pin = s.snip.pin_after;
        s.snip.pin_after = false;
        let bx = s.snip.pending_box;
        s.snip.pending_box = RECT_EMPTY;
        (s.snip.pending.take(), pin, bx)
    };
    repaint_panel(a, RefreshMode::Ui);
    let Some((canvas, meta)) = pending else {
        return;
    };
    match snip_write(&canvas, &meta) {
        Ok(file) => {
            {
                let s = ed(a);
                s.snip.last = file.clone();
                s.snip.last_box = pending_box;
            }
            // TRANSLATORS: a toast (one line): a captured snip was saved to grimoire/snips.
            app_toast(a, tr("Snip saved"), 3000);
            drawer::drawer_snips_changed(a);
            if pin_after {
                card_pin(a, &file);
            }
        }
        Err(e) => {
            app_toast(a, &snip_err_text(e), 4000);
        }
    }
}

/// Back steps out of the Snips sheet (viewer -> tray -> closed) or cancels Snip mode.
pub(super) fn snip_back(a: &mut App) -> bool {
    if ed_ref(a).snip.sheet.open {
        snips_back(a);
        return true;
    }
    if snip_stale_clear(a) {
        return false;
    }
    if matches!(ed_ref(a).snip.mode, SnipMode::Armed | SnipMode::Dragging | SnipMode::Boxed | SnipMode::Placing) {
        snip_mode_leave(a);
        return true;
    }
    false
}

/// Whether the last saved snip file decodes to exact pixel equality with a fresh page-only
/// capture of the same box now.
fn snip_last_matches_page(a: &mut App) -> bool {
    let (last, last_box) = {
        let Some(s) = a.ed.as_deref() else { return false };
        if s.snip.last.is_empty() || rect_is_empty(s.snip.last_box) {
            return false;
        }
        (s.snip.last.clone(), s.snip.last_box)
    };
    let Ok((saved, _)) = snip_read(&last) else { return false };
    let Some(now) = snip_capture(a, last_box) else { return false };
    if saved.w != now.w || saved.h != now.h {
        return false;
    }
    for y in 0..saved.h {
        let a0 = (y * saved.stride) as usize;
        let b0 = (y * now.stride) as usize;
        let w = saved.w as usize;
        if saved.px[a0..a0 + w] != now.px[b0..b0 + w] {
            return false;
        }
    }
    true
}

/// `editor.snip.*` probes: `mode`, `box`, `last`, `last_matches_page`.
pub(super) fn snip_probe(a: &mut App, key: &str, out: &mut String, cap: usize) -> i32 {
    if a.ed.is_none() {
        return -1;
    }
    match key {
        "mode" => {
            let name = match ed_ref(a).snip.mode {
                SnipMode::Off => "off",
                SnipMode::Armed => "armed",
                SnipMode::Dragging => "dragging",
                SnipMode::Boxed => "boxed",
                SnipMode::Saving => "saving",
                SnipMode::Placing => "placing",
            };
            csnprintf!(out, cap, "%s", name);
            0
        }
        "box" => {
            let b = ed_ref(a).snip.box_;
            if rect_is_empty(b) {
                csnprintf!(out, cap, "%s", "");
            } else {
                csnprintf!(out, cap, "%d %d %d %d", b.x, b.y, b.w, b.h);
            }
            0
        }
        "last" => {
            csnprintf!(out, cap, "%s", &ed_ref(a).snip.last);
            0
        }
        "last_matches_page" => {
            csnprintf!(out, cap, "%d", if snip_last_matches_page(a) { 1 } else { 0 });
            0
        }
        "pinned" => {
            let file = ed_ref(a).snip.card.pin.as_ref().map_or("", |p| p.file.as_str());
            csnprintf!(out, cap, "%s", file);
            0
        }
        "card" => {
            let b = ed_ref(a).snip.card.band;
            if rect_is_empty(b) {
                csnprintf!(out, cap, "%s", "");
            } else {
                csnprintf!(out, cap, "%d %d %d %d", b.x, b.y, b.w, b.h);
            }
            0
        }
        "source_rect" => {
            // Where the page rect Go to source last opened is on screen now ("x y w h"), empty before one.
            let s = ed_ref(a);
            if rect_is_empty(s.snip.go_rect) {
                csnprintf!(out, cap, "%s", "");
            } else {
                let r = snip_rect_on_screen(s, s.snip.go_rect);
                csnprintf!(out, cap, "%d %d %d %d", r.x, r.y, r.w, r.h);
            }
            0
        }
        "place" => {
            // Placing: where the snip goes on the page ("x y w h", page px), empty when not placing.
            let s = ed_ref(a);
            if s.snip.mode != SnipMode::Placing {
                csnprintf!(out, cap, "%s", "");
            } else {
                let r = s.snip.place_rect;
                csnprintf!(out, cap, "%d %d %d %d", r.x, r.y, r.w, r.h);
            }
            0
        }
        "paper" => {
            // The open page's paper value in hex (phase B: placing changes it), empty with no page open.
            let s = ed_ref(a);
            match s.open_page() {
                Some(p) if s.open => {
                    csnprintf!(out, cap, "%08x", p.paper.0);
                }
                _ => {
                    csnprintf!(out, cap, "%s", "");
                }
            }
            0
        }
        "card_side" => {
            let side = ed_ref(a).snip.card.pin.as_ref().map_or("", |p| if p.bottom { "bottom" } else { "top" });
            csnprintf!(out, cap, "%s", side);
            0
        }
        _ => match drawer::drawer_probe(a, key) {
            Some(v) => {
                csnprintf!(out, cap, "%s", &v);
                0
            }
            None => -1,
        },
    }
}

/// Named control points for `tap panel snip.save`, `snip.pin`, `snip.cancel`, and
/// `snip.card.source`, `snip.card.side`, `snip.card.close`.
pub(super) fn snip_point(s: &EditorState, name: &str) -> Option<(f32, f32)> {
    if let Some(n) = name.strip_prefix("drawer.") {
        return drawer::drawer_point(s, n);
    }
    if let Some(sub) = name.strip_prefix("card.") {
        let id = match sub {
            "source" => crate::snipcard::CH_SOURCE,
            "side" => crate::snipcard::CH_SIDE,
            "close" => crate::snipcard::CH_CLOSE,
            _ => return None,
        };
        return s
            .snip
            .card
            .hits
            .h
            .iter()
            .find(|h| h.id == id)
            .map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32));
    }
    let id = match (s.snip.mode, name) {
        (SnipMode::Boxed, "save") => B_SAVE,
        (SnipMode::Boxed, "pin") => B_PIN,
        (SnipMode::Boxed | SnipMode::Placing, "cancel") => B_CANCEL,
        (SnipMode::Placing, "smaller") => B_SMALLER,
        (SnipMode::Placing, "larger") => B_LARGER,
        (SnipMode::Placing, "place") => B_PLACE,
        _ => return None,
    };
    s.snip.hits.h.iter().find(|h| h.id == id).map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

/// Draws the Snip icon in code: a dashed square round the inner 80% of `r` with `IconKind::Image`
/// at the middle 50%, in `ink` (`0` uses `canvas_dash_rect`; non-zero inks draw the same dashes
/// in `ink`, e.g. white on a selected button).
pub(super) fn snip_icon(c: &mut Canvas, r: Rect, ink: u8) {
    if rect_is_empty(r) {
        return;
    }
    let min_side = r.w.min(r.h);
    let side = (min_side * 4) / 5;
    if side <= 0 {
        return;
    }
    let outer = Rect { x: r.x + (r.w - side) / 2, y: r.y + (r.h - side) / 2, w: side, h: side };
    let t = (side / 16).max(2);
    let on = (side / 5).max(4);
    let off = (side / 7).max(3);
    if ink == 0 {
        canvas_dash_rect(c, outer, t, on, off, 0);
    } else {
        let step = on + off;
        let mut x = 0;
        while x < outer.w {
            let w = on.min(outer.w - x);
            canvas_fill(c, Rect { x: outer.x + x, y: outer.y, w, h: t }, ink);
            canvas_fill(c, Rect { x: outer.x + x, y: outer.y + outer.h - t, w, h: t }, ink);
            x += step;
        }
        let mut y = 0;
        while y < outer.h {
            let h = on.min(outer.h - y);
            canvas_fill(c, Rect { x: outer.x, y: outer.y + y, w: t, h }, ink);
            canvas_fill(c, Rect { x: outer.x + outer.w - t, y: outer.y + y, w: t, h }, ink);
            y += step;
        }
    }
    let mid = min_side / 2;
    let inner = Rect { x: r.x + (r.w - mid) / 2, y: r.y + (r.h - mid) / 2, w: mid, h: mid };
    if !rect_is_empty(inner) {
        ui_icon(c, IconKind::Image, inner, ink);
    }
}

/// Draws the panel's tool button for Snip mode (selected frame with the white Snip icon).
pub(super) fn snip_icon_button(c: &mut Canvas, r: Rect) {
    ui_button(c, r, IconKind::None, "", ButtonStyle::Selected);
    snip_icon(c, rect_inflate(r, -ui_px(8.0)), 255);
}

// ---- pinned snip card (Task 5) ----

fn card_page_span(a: &App) -> (i32, i32) {
    let top = if editor_bar_groups(a).is_some() { gui_status_h() } else { 0 };
    (top, a.h)
}

fn card_header_h() -> i32 {
    ui_px(108.0)
}

fn card_clear_state(c: &mut crate::snipcard::SnipCard) {
    c.pin = None;
    c.band = RECT_EMPTY;
    c.pic = None;
    c.meta = None;
    c.no_source = false;
    c.header_h = 0;
    c.pressed_id = 0;
    c.layout_key = (0, 0, 0, 0);
    hits_clear(&mut c.hits);
}

fn card_pin_at(a: &mut App, file: &str, bottom: bool) {
    let old_band = ed_ref(a).snip.card.band;
    let (raw, meta) = match snip_read(file) {
        Ok(v) => v,
        Err(e) => {
            app_toast(a, &snip_err_text(e), 3000);
            return;
        }
    };
    let pin = SnipPin { file: file.to_string(), bottom };
    snip_pin_save(Some(&pin));
    let (aw, (pt, pb), hh) = (a.w, card_page_span(a), card_header_h());
    {
        let c = &mut ed(a).snip.card;
        c.pin = Some(pin);
        c.pic = Some(raw);
        c.no_source = meta.is_none();
        c.meta = meta;
        c.loaded = true;
        c.pressed_id = 0;
        crate::snipcard::card_layout(c, aw, pt, pb, hh);
    }
    let dirty = rect_union(old_band, ed_ref(a).snip.card.band);
    if !rect_is_empty(dirty) {
        compose(a, dirty);
        app_invalidate(a, dirty, RefreshMode::Ui);
    }
}

/// Pins `file` at the top of the page area, replacing any current pin and saving `snip-pinned.txt`.
pub(super) fn card_pin(a: &mut App, file: &str) {
    card_pin_at(a, file, false);
}

/// Unpins the current card, removes `snip-pinned.txt`, and refreshes the band it covered.
pub(super) fn card_unpin(a: &mut App) {
    let old = ed_ref(a).snip.card.band;
    {
        let s = ed(a);
        card_clear_state(&mut s.snip.card);
        s.snip.card_active = false;
        s.snip.card_pressed = None;
    }
    snip_pin_save(None);
    if !rect_is_empty(old) {
        compose(a, old);
        app_invalidate(a, old, RefreshMode::Ui);
    }
}

/// Moves the pinned card between the top and bottom of the page area and persists the choice.
fn card_flip_side(a: &mut App) {
    let Some((old, new_band)) = card_flip_layout(a) else { return };
    if !rect_is_empty(old) {
        compose(a, old);
        app_invalidate(a, old, RefreshMode::Ui);
    }
    if !rect_is_empty(new_band) {
        compose(a, new_band);
        app_invalidate(a, new_band, RefreshMode::Ui);
    }
}

/// Flips the pinned card to the other side, saves the choice and lays it out, without composing or
/// refreshing. Returns the old and the new band, or None with no card.
fn card_flip_layout(a: &mut App) -> Option<(Rect, Rect)> {
    let old = ed_ref(a).snip.card.band;
    let mut pin = ed_ref(a).snip.card.pin.clone()?;
    pin.bottom = !pin.bottom;
    snip_pin_save(Some(&pin));
    let (aw, (pt, pb), hh) = (a.w, card_page_span(a), card_header_h());
    {
        let c = &mut ed(a).snip.card;
        c.pin = Some(pin);
        c.pressed_id = 0;
        crate::snipcard::card_layout(c, aw, pt, pb, hh);
    }
    Some((old, ed_ref(a).snip.card.band))
}

/// Loads the persisted pin on first use, verifies its file still exists, rescales its picture,
/// and lays out the band for the current `(a.w, a.h)` and status-bar state.
/// Drops the pin and removes `snip-pinned.txt` silently if the file is gone or unreadable.
pub(super) fn card_relayout(a: &mut App) {
    card_relayout_card(a);
    // (the drawer sits inside the card's band: laid out after it)
    drawer::drawer_relayout(a);
}

fn card_relayout_card(a: &mut App) {
    if a.ed.is_none() {
        return;
    }
    if !ed_ref(a).snip.card.loaded {
        ed(a).snip.card.loaded = true;
        if ed_ref(a).snip.card.pin.is_none() {
            ed(a).snip.card.pin = snip_pin_load();
        }
    }
    let Some(pin) = ed_ref(a).snip.card.pin.clone() else {
        card_clear_state(&mut ed(a).snip.card);
        return;
    };
    match snip_read(&pin.file) {
        Ok((raw, meta)) => {
            let (aw, (pt, pb), hh) = (a.w, card_page_span(a), card_header_h());
            let c = &mut ed(a).snip.card;
            c.pic = Some(raw);
            c.no_source = meta.is_none();
            c.meta = meta;
            c.pressed_id = 0;
            crate::snipcard::card_layout(c, aw, pt, pb, hh);
        }
        Err(_) => {
            card_clear_state(&mut ed(a).snip.card);
            snip_pin_save(None);
        }
    }
}

/// How long between checks that the pinned file still exists (ms).
const CARD_CHECK_MS: u32 = 2000;

/// Drops the pinned card when its file is gone (renamed or deleted in Files, or by hand on a PC): the pin
/// file is cleared, with no toast, and the card's old band is composed away and refreshed so no ghost stays.
/// This is the only place the card looks at the disk after it was laid out; `card_draw` runs for every pen
/// sample (compose) and must not.
pub(super) fn card_verify(a: &mut App) {
    let Some(pin) = a.ed.as_deref().and_then(|s| s.snip.card.pin.clone()) else { return };
    let path = format!("{}/{}", snips_dir(), pin.file);
    if std::fs::symlink_metadata(&path).is_ok_and(|md| md.file_type().is_file()) {
        return;
    }
    let old = ed_ref(a).snip.card.band;
    card_clear_state(&mut ed(a).snip.card);
    snip_pin_save(None);
    if !rect_is_empty(old) {
        compose(a, old);
        app_invalidate(a, old, RefreshMode::Ui);
    }
}

/// Draws the pinned card inside `compose` (below widgets, panel, menus and the status bar).
pub(super) fn card_draw(a: &mut App, r: Rect) {
    if a.ed.is_none() {
        return;
    }
    // Compose runs for every pen sample: no file access here (`card_verify` does that, from the tick), and
    // the layout is looked at only when the rect being composed reaches the band.
    let needs_relayout = {
        let s = ed_ref(a);
        if !s.snip.card.loaded {
            true
        } else if s.snip.card.pin.is_some()
            && s.snip.card.layout_key != (0, 0, 0, 0)
            && rect_overlaps(r, s.snip.card.band)
        {
            let (pt, pb) = card_page_span(a);
            s.snip.card.layout_key != (a.w, pt, pb, card_header_h())
        } else {
            false
        }
    };
    if needs_relayout {
        let old = ed_ref(a).snip.card.band;
        card_relayout(a);
        // The file was gone at the relayout: the card is dropped, and what it covered outside `r` is
        // composed away too, so no ghost stays.
        if ed_ref(a).snip.card.pin.is_none() && !rect_is_empty(old) && rect_intersect(old, r) != old {
            compose(a, old);
            app_invalidate(a, old, RefreshMode::Ui);
        }
    }
    let App { screen, ed, .. } = a;
    if let Some(s) = ed.as_deref() {
        crate::snipcard::card_paint(&s.snip.card, screen, r);
    }
}

/// Whether `ev` falls inside the pinned card's full-width band (stops an in-progress draw or erase stroke).
pub(super) fn card_cuts(a: &App, ev: &InEvent) -> bool {
    let Some(s) = a.ed.as_deref() else { return false };
    let b = s.snip.card.band;
    s.snip.card.pin.is_some()
        && !rect_is_empty(b)
        && rect_contains(b, ev.x.floor() as i32, ev.y.floor() as i32)
}

/// Whether a new two-finger pinch/pan (`PinchBegin`) starts with either finger in the pinned card's band.
pub(super) fn card_cuts_pinch(s: &EditorState, ev: &InEvent) -> bool {
    let b = s.snip.card.band;
    !s.pinching
        && s.snip.card.pin.is_some()
        && !rect_is_empty(b)
        && (rect_contains(b, ev.x.floor() as i32, ev.y.floor() as i32)
            || rect_contains(b, ev.x2.floor() as i32, ev.y2.floor() as i32))
}

/// Returns `clip` minus the pinned card's top or bottom band, keeping live fast ink off the card.
pub(super) fn card_live_clip(a: &App, clip: Rect) -> Rect {
    let Some(s) = a.ed.as_deref() else { return clip };
    let Some(pin) = s.snip.card.pin.as_ref() else { return clip };
    let b = s.snip.card.band;
    if rect_is_empty(b) || !rect_overlaps(clip, b) {
        return clip;
    }
    if pin.bottom {
        let y1 = (clip.y + clip.h).min(b.y);
        if y1 <= clip.y { RECT_EMPTY } else { Rect { x: clip.x, y: clip.y, w: clip.w, h: y1 - clip.y } }
    } else {
        let y0 = clip.y.max(b.y + b.h);
        let y1 = clip.y + clip.h;
        if y1 <= y0 { RECT_EMPTY } else { Rect { x: clip.x, y: y0, w: clip.w, h: y1 - y0 } }
    }
}

/// Whether a pointer down at `ev` lands on the pinned card's band and not on any control `compose`
/// draws above it (sheets/menus, selection action bar, panel, link strip, Zotero bar, widgets,
/// or the status bar's groups).
fn card_can_take_down(a: &App, ev: &InEvent) -> bool {
    let s = ed_ref(a);
    if s.snip.card.pin.is_none() || rect_is_empty(s.snip.card.band) {
        return false;
    }
    if sheet_open(s) || s.sp_kb.open || (s.lm.state == LmState::Naming && s.lm.kb.open) {
        return false;
    }
    let (x, y) = (ev.x.floor() as i32, ev.y.floor() as i32);
    rect_contains(s.snip.card.band, x, y) && !controls_above(a, ev)
}

/// Whether a contact at `ev` lands on a control `compose` draws above the pinned card and the drawer (the panel, the
/// link strip, the selection bar, the Zotero bar, widgets, the status bar's groups).
fn controls_above(a: &App, ev: &InEvent) -> bool {
    let s = ed_ref(a);
    let (x, y) = (ev.x.floor() as i32, ev.y.floor() as i32);
    if rect_contains(s.panel, x, y) {
        return true;
    }
    if (s.lm.state == LmState::Armed || s.lm.state == LmState::Lasso) && rect_contains(s.lm.strip, x, y) {
        return true;
    }
    if s.lm.state == LmState::Off
        && s.sel.state != SelState::Off
        && s.sel.state != SelState::Lasso
        && rect_contains(s.sel.bar, x, y)
    {
        return true;
    }
    if zotero_bar_hit(a, ev.x, ev.y) != 0 {
        return true;
    }
    if s.widgets.hit(ev.x.round_ties_even() as i32, ev.y.round_ties_even() as i32).is_some() {
        return true;
    }
    if let Some(groups) = editor_bar_groups(a) {
        if groups.boxes().iter().any(|&r| rect_contains(r, x, y)) {
            return true;
        }
        if let Some((pr, _)) = crate::status::status_page_spot(a, &groups, &editor_bar_above(a)) {
            if rect_contains(pr, x, y) {
                return true;
            }
        }
    }
    false
}

fn card_down(a: &mut App, ev: &InEvent) -> bool {
    if !card_can_take_down(a, ev) {
        return false;
    }
    let hit = hits_find(&ed_ref(a).snip.card.hits, ev.x, ev.y).copied();
    {
        let s = ed(a);
        s.owner = Owner::Snip;
        s.snip.card_active = true;
        if let Some(h) = hit {
            press_begin(&mut s.snip.card_press, ev.x, ev.y, ev.t_ms);
            s.snip.card_pressed = Some((h.r, h.id));
            s.snip.card.pressed_id = h.id;
        } else {
            s.snip.card_pressed = None;
            s.snip.card.pressed_id = 0;
        }
    }
    if let Some(h) = hit {
        compose(a, h.r);
        app_invalidate(a, h.r, RefreshMode::Fast);
    }
    true
}

fn card_pointer(a: &mut App, ph: i32, ev: &InEvent) {
    let Some((r, id)) = ed_ref(a).snip.card_pressed else {
        if ph == 2 {
            let s = ed(a);
            s.snip.card_active = false;
            s.owner = Owner::None;
        }
        return;
    };
    press_move(&mut ed(a).snip.card_press, ev.x, ev.y);
    if ph == 1 {
        return;
    }
    let p = ed_ref(a).snip.card_press;
    let cancelled = touch_cancelled(ev);
    let on = rect_contains(r, ev.x.floor() as i32, ev.y.floor() as i32);
    {
        let s = ed(a);
        s.snip.card_active = false;
        s.snip.card_pressed = None;
        s.snip.card.pressed_id = 0;
        s.owner = Owner::None;
    }
    if !cancelled && on && press_is_tap(&p, r) {
        match id {
            crate::snipcard::CH_SOURCE => {
                compose(a, r);
                app_invalidate(a, r, RefreshMode::Ui);
                match ed_ref(a).snip.card.meta.clone() {
                    Some(meta) => {
                        snip_go_source(a, &meta);
                    }
                    None => snip_source_gone(a),
                }
            }
            crate::snipcard::CH_SIDE => card_flip_side(a),
            crate::snipcard::CH_CLOSE => card_unpin(a),
            _ => {}
        }
    } else if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, if cancelled { RefreshMode::Fast } else { RefreshMode::Ui });
    }
}

fn snip_source_gone(a: &mut App) {
    // TRANSLATORS: a toast (one line): Go to source on a snip whose source notebook or page is gone.
    app_toast(a, tr("The source of this snip is gone."), 3000);
}

/// Opens the notebook and page a snip was taken from, recorded in the reading history (Back returns
/// here), and scrolls the snipped area into view when the page opens somewhere else (it opens fitted, as any page
/// does). The card moves to the other side when it would cover the area.
/// A source notebook or page that no longer exists is said so, and nothing moves. The pinned card
/// stays. Returns whether the source page is now open.
pub(super) fn snip_go_source(a: &mut App, m: &SnipMeta) -> bool {
    let mut nb = NotebookInfo::default();
    if store_load_info(&m.nb, &mut nb) != 0 || !nb.page_ids.contains(&m.page) {
        snip_source_gone(a);
        return false;
    }
    if !open_external_page(a, &m.nb, m.page, true) {
        return false;
    }
    // The page opened (and refreshed) as it does. Scroll the area into view, and refresh again only when the
    // view moved or the card changed sides: one more refresh, not one per step.
    let view0 = (ed_ref(a).ox, ed_ref(a).oy);
    snip_bring_into_view(a, m.rect);
    // A page opens fitted, which cannot scroll: a snipped area under the card (the top of a page, the card on
    // top) stays covered. The card goes to the other side then, as its Top / Bottom button does.
    let (pinned, band) = {
        let s = ed_ref(a);
        (s.snip.card.pin.is_some(), s.snip.card.band)
    };
    let mut bands = None;
    if pinned && rect_overlaps(snip_rect_on_screen(ed_ref(a), m.rect), band) {
        bands = card_flip_layout(a);
        snip_bring_into_view(a, m.rect);
    }
    // The drawer over the area: it hides for this jump (as it was, so its button shows it again), with no refresh of
    // its own: the page's open, or the view's move, refreshes the screen.
    let drawer_covers = {
        let s = ed_ref(a);
        s.snip.drawer.shown() && rect_overlaps(snip_rect_on_screen(s, m.rect), s.snip.drawer.rect)
    };
    let mut drawer_old = RECT_EMPTY;
    if drawer_covers {
        drawer_old = drawer::drawer_hide_for_source(a);
    }
    if (ed_ref(a).ox, ed_ref(a).oy) != view0 {
        snip_compose_all(a);
    } else if !rect_is_empty(drawer_old) {
        compose(a, drawer_old);
        app_invalidate(a, drawer_old, RefreshMode::Ui);
        for r in bands.iter().flat_map(|&(o, n)| [o, n]).filter(|r| !rect_is_empty(*r)) {
            compose(a, r);
            app_invalidate(a, r, RefreshMode::Ui);
        }
    } else if let Some((old, new_band)) = bands {
        for r in [old, new_band].into_iter().filter(|r| !rect_is_empty(*r)) {
            compose(a, r);
            app_invalidate(a, r, RefreshMode::Ui);
        }
    }
    ed(a).snip.go_rect = m.rect;
    true
}

/// Where a snipped page rect sits on screen now, without `page_to_screen`'s damage padding.
fn snip_rect_on_screen(s: &EditorState, r: Rect) -> Rect {
    let x0 = (r.x as f32 - s.ox) * s.zoom;
    let y0 = (r.y as f32 - s.oy) * s.zoom;
    Rect {
        x: x0.floor() as i32,
        y: y0.floor() as i32,
        w: (r.w as f32 * s.zoom).ceil() as i32,
        h: (r.h as f32 * s.zoom).ceil() as i32,
    }
}

/// Scrolls the view, at its zoom, so the page rect `r` shows with its top-left 10 mm inside the page
/// area, when it is not wholly inside it now. The page area is the screen below the status bar (when
/// it is shown), less the pinned card's band. Nothing is composed: the caller refreshes, once.
fn snip_bring_into_view(a: &mut App, r: Rect) {
    if rect_is_empty(r) || !ed_ref(a).open {
        return;
    }
    let (mut top, mut bottom) = (card_page_span(a).0, a.h);
    // The card's side is its own state (a top card docks under the bar, a bottom one at the screen's end).
    let (pinned_bottom, band) = {
        let c = &ed_ref(a).snip.card;
        (c.pin.as_ref().is_some_and(|p| p.bottom), c.band)
    };
    if !rect_is_empty(band) {
        if pinned_bottom {
            bottom = bottom.min(band.y);
        } else {
            top = top.max(band.y + band.h);
        }
    }
    let area = Rect { x: 0, y: top, w: a.w, h: (bottom - top).max(1) };
    let on = snip_rect_on_screen(ed_ref(a), r);
    let inside = on.x >= area.x && on.y >= area.y && on.x + on.w <= area.x + area.w && on.y + on.h <= area.y + area.h;
    if inside {
        return;
    }
    let margin = mm_to_px(10.0, a.dpi);
    let s = ed(a);
    s.ox = r.x as f32 - (area.x as f32 + margin) / s.zoom;
    s.oy = r.y as f32 - (area.y as f32 + margin) / s.zoom;
    view_clamp(a);
}

thread_local! {
    /// Whole-screen composes Go to source asked for (tests count them: one refresh per jump, none when the view held).
    #[cfg(test)]
    static SNIP_FULL_COMPOSES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn snip_compose_all(a: &mut App) {
    #[cfg(test)]
    SNIP_FULL_COMPOSES.with(|c| c.set(c.get() + 1));
    compose_all(a, RefreshMode::Ui);
}

/// Union of the Snips sheet's rect and its rename keyboard rect when open (for `close_front`).
pub(super) fn snips_close_rect(s: &EditorState) -> Rect {
    if !s.snip.sheet.open {
        return RECT_EMPTY;
    }
    let mut r = s.snip.sheet.rect;
    if s.snip.sheet.kb.open {
        r = rect_union(r, s.snip.sheet.kb.area);
    }
    r
}

/// Opens the Snips tray over the page (allowed on read-only pages too).
pub(super) fn snips_open(a: &mut App) {
    if !ed_ref(a).open {
        return;
    }
    if matches!(ed_ref(a).snip.mode, SnipMode::Armed | SnipMode::Dragging | SnipMode::Boxed | SnipMode::Placing) {
        snip_mode_leave(a);
    }
    crate::snipsheet::snipsheet_open(&mut ed(a).snip.sheet);
    let r = with_modal(a, |s| &mut s.snip.sheet, crate::snipsheet::snipsheet_draw);
    app_invalidate(a, r, RefreshMode::Ui);
}

/// Closes the Snips sheet and recomposes the screen area it covered.
fn snips_close(a: &mut App) {
    let r = snips_close_rect(ed_ref(a));
    crate::snipsheet::snipsheet_close(&mut ed(a).snip.sheet);
    if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

/// Toggles the Snips tray (`snips` action): closes it when open, opens it when closed.
pub(super) fn snips_toggle(a: &mut App) {
    if ed_ref(a).snip.sheet.open {
        snips_close(a);
    } else {
        snips_open(a);
    }
}

/// Applies the result returned by `snipsheet_pointer` or `snipsheet_back`.
pub(super) fn snips_result(a: &mut App, r: crate::snipsheet::SnResult, d: Rect) {
    use crate::snipsheet::SnResult;
    let renamed = ed(a).snip.sheet.renamed.take();
    let deleted = std::mem::take(&mut ed(a).snip.sheet.deleted);
    if let Some((from, to)) = renamed {
        let pinned_side = ed_ref(a).snip.card.pin.as_ref().filter(|p| p.file == from).map(|p| p.bottom);
        if let Some(bottom) = pinned_side {
            card_pin_at(a, &to, bottom);
        }
    }
    if !deleted.is_empty() {
        let matches_pin = ed_ref(a).snip.card.pin.as_ref().is_some_and(|p| deleted.iter().any(|f| f == &p.file));
        if matches_pin {
            card_unpin(a);
        }
        drawer::drawer_snips_changed(a);
    }
    match r {
        SnResult::Pin => {
            let file = ed_ref(a).snip.sheet.picked_file.clone();
            crate::snipsheet::snipsheet_close(&mut ed(a).snip.sheet);
            compose(a, d);
            app_invalidate(a, d, RefreshMode::Ui);
            card_pin(a, &file);
        }
        SnResult::Source => {
            let meta = ed_ref(a).snip.sheet.picked_meta.clone();
            crate::snipsheet::snipsheet_close(&mut ed(a).snip.sheet);
            compose(a, d);
            app_invalidate(a, d, RefreshMode::Ui);
            match meta {
                Some(meta) => {
                    snip_go_source(a, &meta);
                }
                None => snip_source_gone(a),
            }
        }
        SnResult::Place => {
            let file = ed_ref(a).snip.sheet.picked_file.clone();
            let meta = ed_ref(a).snip.sheet.picked_meta.clone();
            crate::snipsheet::snipsheet_close(&mut ed(a).snip.sheet);
            compose(a, d);
            app_invalidate(a, d, RefreshMode::Ui);
            snip_place_begin(a, &file, meta.as_ref());
        }
        SnResult::Cancel => {
            crate::snipsheet::snipsheet_close(&mut ed(a).snip.sheet);
            compose(a, d);
            app_invalidate(a, d, RefreshMode::Ui);
        }
        SnResult::Redraw => {
            compose(a, d);
            app_invalidate(a, d, RefreshMode::Ui);
        }
        SnResult::Changed | SnResult::None if !rect_is_empty(d) => {
            app_invalidate(a, d, RefreshMode::Ui);
        }
        _ => {}
    }
}

fn snips_back(a: &mut App) {
    let mut d = RECT_EMPTY;
    let r = with_modal(a, |s| &mut s.snip.sheet, |sh, a| {
        crate::snipsheet::snipsheet_back(sh, a, &mut d)
    });
    snips_result(a, r, d);
}

/// Handles Close menu / Go back / Back while the Snips sheet is in a sub-layer (viewer, Edit,
/// Delete confirmation, or Rename's keyboard), mirroring `s.stk`'s guard in `editor_shortcut_in`.
pub(super) fn snips_shortcut(a: &mut App, action: i32) -> Option<bool> {
    let sh = &ed_ref(a).snip.sheet;
    if !(sh.open && (sh.viewer || sh.edit || sh.asking || sh.kb.open)) {
        return None;
    }
    if action == SHORTCUT_CLOSE_MENU || action == SHORTCUT_GO_BACK || action == SHORTCUT_BACK {
        snips_back(a);
        return Some(true);
    }
    let sh = &ed_ref(a).snip.sheet;
    if sh.asking || sh.kb.open {
        return Some(false);
    }
    None
}

/// Draws the "Snips" button in the tool picker's title row left of Stickers (`kb`), adds its
/// `P_PICK_SNIPS` hit, and returns the new `title_end`. Falls back to a square icon-only button
/// (`hh` x `hh`) when the labelled button would not leave room for the translated `"Tools"` title.
#[allow(clippy::too_many_arguments)]
pub(super) fn picker_snips_button(
    c: &mut Canvas,
    s: &mut EditorState,
    kb: Rect,
    hh: i32,
    hi: i32,
    lx: i32,
    pad: i32,
    hs: f32,
    w: i32,
) -> i32 {
    let gap = ui_px(16.0);
    let title_need = font_measure(FontFace::Bold, ui_text_size(), tr("Tools"));
    let min_title_end = s.tools_rect.x + ui_px(30.0) + title_need + ui_px(20.0);
    // TRANSLATORS: the tool picker's button left of Stickers that opens the Snips tray (116 px at
    // 34 px; drops to an icon-only square button when the title row has no room for the label).
    let lbl = c_("panel", "Snips");
    let full_w = clampi(lx + font_measure(FontFace::Caps, hs, lbl) + pad, ui_px(210.0), w / 4);
    if kb.x - gap - full_w >= min_title_end {
        let r = Rect { x: kb.x - gap - full_w, y: kb.y, w: full_w, h: hh };
        ui_button(c, r, IconKind::None, "", ButtonStyle::Plain);
        snip_icon(c, Rect { x: r.x + ui_px(14.0), y: r.y + (hh - hi) / 2, w: hi, h: hi }, 0);
        ui_text(c, FontFace::Caps, hs, hs, Rect { x: r.x + lx, y: r.y, w: r.w - lx - pad, h: hh }, lbl, 1, true, 0);
        hits_add(&mut s.tools_hits, r, P_PICK_SNIPS, 0);
        r.x
    } else {
        let icon_gap = ui_px(8.0);
        let r = Rect { x: kb.x - icon_gap - hh, y: kb.y, w: hh, h: hh };
        ui_button(c, r, IconKind::None, "", ButtonStyle::Plain);
        snip_icon(c, Rect { x: r.x + (hh - hi) / 2, y: r.y + (hh - hi) / 2, w: hi, h: hi }, 0);
        hits_add(&mut s.tools_hits, r, P_PICK_SNIPS, 0);
        r.x
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    fn test_app() -> App {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (w, h) = (1000, 1400);
        let mut a = App { w, h, dpi: 300.0, scr: ScreenId::Editor, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, w, h), 0);
        a.ed = Some(Box::default());
        let s = ed(&mut a);
        s.open = true;
        s.nb.id.set("nb-test");
        s.nb.name.set("Test Book");
        s.nb.page_ids = vec![10, 20];
        s.index = 0;
        s.pgw = w;
        s.pgh = h;
        s.zoom = 1.0;
        s.view_w = w;
        s.view_h = h;
        s.panel = Rect { x: 880, y: 100, w: 100, h: 400 };
        assert_eq!(canvas_init(&mut s.page_canvas, w, h), 0);
        canvas_fill(&mut s.page_canvas, Rect { x: 0, y: 0, w, h }, 255);
        canvas_fill(&mut s.page_canvas, Rect { x: 200, y: 300, w: 100, h: 100 }, 0);
        a
    }

    fn down(x: f32, y: f32) -> InEvent {
        InEvent { type_: InType::PenDown, x, y, t_ms: 100, ..Default::default() }
    }

    fn mov(x: f32, y: f32) -> InEvent {
        InEvent { type_: InType::PenMove, x, y, t_ms: 120, ..Default::default() }
    }

    fn up(x: f32, y: f32) -> InEvent {
        InEvent { type_: InType::PenUp, x, y, t_ms: 140, ..Default::default() }
    }

    pub(super) fn with_temp_root(tag: &str, f: impl FnOnce(&std::path::Path)) {
        let prev = store_root();
        let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("grimoire-snip-ed-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        f(&root);
        let _ = std::fs::remove_dir_all(&root);
        if !prev.is_empty() {
            let _ = store_init(&prev);
        }
    }

    #[test]
    fn capture_is_the_page_not_the_screen() {
        let mut a = test_app();
        canvas_fill(&mut a.screen, Rect { x: 0, y: 0, w: a.w, h: a.h }, 0);
        let c = snip_capture(&mut a, Rect { x: 150, y: 250, w: 200, h: 200 }).expect("capture");
        assert_eq!((c.w, c.h), (200, 200));
        for y in 0..200 {
            for x in 0..200 {
                let got = c.px[(y * c.stride + x) as usize];
                let want = if (50..150).contains(&x) && (50..150).contains(&y) { 0 } else { 255 };
                assert_eq!(got, want, "pixel ({x}, {y})");
            }
        }
    }

    #[test]
    fn capture_follows_zoom_and_pan() {
        let mut a = test_app();
        canvas_fill(&mut a.screen, Rect { x: 0, y: 0, w: a.w, h: a.h }, 0);
        {
            let s = ed(&mut a);
            s.zoom = 2.0;
            s.ox = 100.0;
            s.oy = 200.0;
        }
        let c = snip_capture(&mut a, Rect { x: 180, y: 180, w: 80, h: 80 }).expect("zoomed capture");
        assert_eq!((c.w, c.h), (80, 80));
        // Screen (220, 220) -> output (40, 40) -> page (210, 310), inside the black square.
        assert_eq!(c.px[(40 * c.stride + 40) as usize], 0);
        // Screen (180, 180) -> output (0, 0) -> page (190, 290), outside the black square.
        assert_eq!(c.px[0], 255);
        // a.screen itself was not overwritten by blit_view.
        assert_eq!(a.screen.px[(220 * a.screen.stride + 220) as usize], 0);
        assert_eq!(a.screen.px[(180 * a.screen.stride + 180) as usize], 0);
    }

    #[test]
    fn a_small_drag_is_a_tap() {
        let mut a = test_app();
        snip_mode_enter(&mut a);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        let d = mm_to_px(2.0, a.dpi);
        assert!(snip_down(&mut a, &down(200.0, 200.0), true));
        snip_pointer(&mut a, 1, &mov(200.0 + d, 200.0 + d));
        snip_pointer(&mut a, 2, &up(200.0 + d, 200.0 + d));
        let s = ed_ref(&a);
        assert_eq!(s.snip.mode, SnipMode::Armed);
        assert!(rect_is_empty(s.snip.bar));
        assert!(s.snip.hits.h.is_empty());
    }

    /// Whether the refresh waiting (since `a.dirty` was cleared) is a Ui one covering `r`.
    pub(super) fn ui_refresh_covers(a: &App, r: Rect) -> bool {
        let r = rect_intersect(r, Rect { x: 0, y: 0, w: a.w, h: a.h });
        a.dirty_mode == RefreshMode::Ui && rect_union(a.dirty, r) == a.dirty
    }

    #[test]
    fn a_drag_out_and_back_refreshes_all_it_swept() {
        let mut a = test_app();
        snip_mode_enter(&mut a);
        assert!(snip_down(&mut a, &down(200.0, 200.0), true));
        snip_pointer(&mut a, 1, &mov(1200.0, 1600.0));
        let far = box_dirty(&a, ed_ref(&a).snip.box_, RECT_EMPTY);
        snip_pointer(&mut a, 1, &mov(500.0, 500.0));
        a.dirty = RECT_EMPTY;
        snip_pointer(&mut a, 2, &up(500.0, 500.0));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Boxed);
        assert!(ui_refresh_covers(&a, far), "the far box was refreshed only fast: {:?} {:?}", a.dirty, far);
        assert!(rect_is_empty(ed_ref(&a).snip.fast_dirty));
    }

    #[test]
    fn a_box_past_the_page_is_held_to_it() {
        let mut a = test_app();
        ed(&mut a).zoom = 0.5;
        snip_mode_enter(&mut a);
        assert!(snip_down(&mut a, &down(400.0, 600.0), true));
        snip_pointer(&mut a, 1, &mov(900.0, 1300.0));
        snip_pointer(&mut a, 2, &up(900.0, 1300.0));
        let s = ed_ref(&a);
        assert_eq!(s.snip.mode, SnipMode::Boxed);
        assert_eq!(s.snip.box_, Rect { x: 400, y: 600, w: 100, h: 100 });
        assert!(snip_point(s, "save").is_some());
        assert!(snip_point(s, "pin").is_some());
        assert!(snip_point(s, "cancel").is_some());

        // A drag wholly outside the page (on the desk, clear of the bar) collapses to empty and returns to Armed.
        assert!(snip_down(&mut a, &down(600.0, 900.0), true));
        snip_pointer(&mut a, 1, &mov(800.0, 1100.0));
        snip_pointer(&mut a, 2, &up(800.0, 1100.0));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
    }

    #[test]
    fn a_turn_or_another_page_ends_the_mode() {
        let mut a = test_app();
        snip_mode_enter(&mut a);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        ed(&mut a).index = 1;
        snip_tick(&mut a, 1000);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(a.toast.as_str().is_empty());

        snip_mode_enter(&mut a);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        std::mem::swap(&mut a.w, &mut a.h);
        snip_tick(&mut a, 2000);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(a.toast.as_str().is_empty());

        snip_mode_enter(&mut a);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        ed(&mut a).paper_open = true;
        snip_tick(&mut a, 3000);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(a.toast.as_str().is_empty());
    }

    #[test]
    fn leaving_the_notebook_ends_the_mode_even_on_the_same_page_id() {
        with_temp_root("mode-switch", |_| {
            let (mut a, nb_a, nb_b) = source_app();
            // Page ids count from 1 in every notebook, so both open on the same id.
            assert_eq!(nb_a.page_ids[0], nb_b.page_ids[0]);
            snip_mode_enter(&mut a);
            assert!(snip_down(&mut a, &down(150.0, 250.0), true));
            snip_pointer(&mut a, 1, &mov(450.0, 550.0));
            snip_pointer(&mut a, 2, &up(450.0, 550.0));
            assert_eq!(ed_ref(&a).snip.mode, SnipMode::Boxed);
            let (bx, bar) = (ed_ref(&a).snip.box_, ed_ref(&a).snip.bar);
            assert!(!rect_is_empty(bx) && !rect_is_empty(bar));

            editor_open_notebook_at(&mut a, nb_a.id.as_str(), nb_a.page_ids[0], false);
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_a.id.as_str());
            assert_eq!(ed_ref(&a).open_pid(), nb_b.page_ids[0], "the same page id");
            snip_tick(&mut a, 1000);
            let s = ed_ref(&a);
            assert_eq!(s.snip.mode, SnipMode::Off);
            assert!(rect_is_empty(s.snip.box_) && rect_is_empty(s.snip.bar));
            let ink = |r: Rect| (r.y..r.y + r.h).any(|y| (r.x..r.x + r.w).any(|x| a.screen.px[(y * a.screen.stride + x) as usize] < 255));
            assert!(!ink(bar), "the bar is composed away");
        });
    }

    #[test]
    fn write_failure_toasts_and_ends() {
        with_temp_root("fail", |root| {
            // Make `snips` a regular file so snip_write cannot create the folder.
            std::fs::write(root.join(SNIPS_DIR), b"block").unwrap();

            let mut a = test_app();
            let mut c = Canvas::default();
            assert_eq!(canvas_init(&mut c, 40, 40), 0);
            let meta = SnipMeta { v: 1, nb: "nb-test".into(), page: 10, ..Default::default() };
            {
                let s = ed(&mut a);
                s.snip.mode = SnipMode::Saving;
                s.snip.pending = Some((c, meta));
                s.owner = Owner::None;
            }
            snip_tick(&mut a, 1000);
            assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
            assert_eq!(a.toast.as_str(), snip_err_text(SnipErr::Write));
        });
    }

    #[test]
    fn save_flow_writes_png_and_matches_page_probe() {
        with_temp_root("save", |_root| {
            let mut a = test_app();
            snip_mode_enter(&mut a);
            assert!(snip_down(&mut a, &down(150.0, 250.0), false));
            snip_pointer(&mut a, 1, &mov(350.0, 450.0));
            snip_pointer(&mut a, 2, &up(350.0, 450.0));
            assert_eq!(ed_ref(&a).snip.mode, SnipMode::Boxed);

            let (sx, sy) = snip_point(ed_ref(&a), "save").expect("save point");
            assert!(snip_down(&mut a, &down(sx, sy), true));
            snip_pointer(&mut a, 2, &up(sx, sy));
            assert_eq!(ed_ref(&a).snip.mode, SnipMode::Saving);
            assert!(rect_is_empty(ed_ref(&a).snip.box_));
            assert!(rect_is_empty(ed_ref(&a).snip.bar));

            snip_tick(&mut a, 1000);
            assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
            assert_eq!(a.toast.as_str(), tr("Snip saved"));

            let mut out = String::new();
            assert_eq!(snip_probe(&mut a, "mode", &mut out, 64), 0);
            assert_eq!(out, "off");
            assert_eq!(snip_probe(&mut a, "last", &mut out, 64), 0);
            assert_eq!(out, "Snip 1.png");
            assert_eq!(editor_probe(&mut a, "snip.last_matches_page", &mut out, 64), 0);
            assert_eq!(out, "1");

            let (img, meta) = snip_read(&ed_ref(&a).snip.last).expect("read saved snip");
            assert_eq!((img.w, img.h), (200, 200));
            let meta = meta.expect("embedded meta");
            assert_eq!(meta.nb, "nb-test");
            assert_eq!(meta.page, 10);
            assert_eq!(meta.nbname, "Test Book");
            assert_eq!(meta.pageno, 1);
            assert_eq!(meta.rect, Rect { x: 150, y: 250, w: 200, h: 200 });
            assert_eq!(meta.zoom, 1.0);
            assert!(!meta.created.is_empty());
        });
    }

    #[test]
    fn panel_passthrough_redrag_cancel_back_and_no_page_refusal() {
        let mut a = test_app();
        snip_mode_enter(&mut a);
        let mut out = String::new();
        assert_eq!(editor_probe(&mut a, "modal", &mut out, 64), 0);
        assert_eq!(out, "snip");

        // Tap on the panel passes through so panel controls still work.
        assert!(!snip_down(&mut a, &down(900.0, 200.0), false));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);

        // Drag a box, verify `box` probe, then replace it with a second drag outside the bar.
        assert!(snip_down(&mut a, &down(100.0, 100.0), true));
        snip_pointer(&mut a, 1, &mov(260.0, 260.0));
        snip_pointer(&mut a, 2, &up(260.0, 260.0));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Boxed);
        assert_eq!(snip_probe(&mut a, "box", &mut out, 64), 0);
        assert_eq!(out, "100 100 160 160");

        let old_bar = ed_ref(&a).snip.bar;
        a.dirty = RECT_EMPTY;
        a.dirty_mode = RefreshMode::Fast;
        assert!(snip_down(&mut a, &down(300.0, 450.0), false));
        assert_eq!(a.dirty_mode, RefreshMode::Ui, "clearing the old bar on redrag must use Ui refresh");
        assert_eq!(rect_intersect(a.dirty, old_bar), old_bar);
        a.dirty = RECT_EMPTY;
        snip_pointer(&mut a, 1, &mov(500.0, 650.0));
        assert_eq!(a.dirty_mode, RefreshMode::Fast, "outline updates while dragging stay Fast");
        snip_pointer(&mut a, 2, &up(500.0, 650.0));
        assert_eq!(ed_ref(&a).snip.box_, Rect { x: 300, y: 450, w: 200, h: 200 });

        // Cancel on the bar leaves Snip mode.
        let (cx, cy) = snip_point(ed_ref(&a), "cancel").expect("cancel point");
        assert!(snip_down(&mut a, &down(cx, cy), true));
        snip_pointer(&mut a, 2, &up(cx, cy));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert_eq!(snip_probe(&mut a, "box", &mut out, 64), 0);
        assert_eq!(out, "");

        // Back leaves Snip mode too.
        snip_mode_enter(&mut a);
        assert!(snip_back(&mut a));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(!snip_back(&mut a));

        // Entering with no page open refuses with a toast.
        ed(&mut a).open = false;
        snip_mode_enter(&mut a);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(!a.toast.as_str().is_empty());
    }

    #[test]
    fn stale_drop_after_partial_compose_refreshes_box_and_bar() {
        let mut a = test_app();
        snip_mode_enter(&mut a);
        assert!(snip_down(&mut a, &down(150.0, 250.0), true));
        snip_pointer(&mut a, 1, &mov(350.0, 450.0));
        snip_pointer(&mut a, 2, &up(350.0, 450.0));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Boxed);

        let bar = ed_ref(&a).snip.bar;
        let want = overlay_rect(&a);
        assert!(!rect_is_empty(bar));
        // Confirm the bar actually drew ink pixels onto a.screen (on the white page area below the square).
        let bar_has_ink = |a: &App| -> bool {
            (bar.y..bar.y + bar.h).any(|y| {
                (bar.x..bar.x + bar.w).any(|x| a.screen.px[(y * a.screen.stride + x) as usize] < 255)
            })
        };
        assert!(bar_has_ink(&a), "expected bar pixels drawn on a.screen while Boxed");

        // Simulate a completed flush, then a sheet opening and composing a partial rect away from box+bar.
        a.dirty = RECT_EMPTY;
        a.dirty_mode = RefreshMode::Fast;
        ed(&mut a).paper_open = true;
        compose(&mut a, Rect { x: 0, y: 0, w: 40, h: 40 });

        // Next tick must drop Snip mode, compose away the outline + bar, and request a Ui refresh covering both.
        snip_tick(&mut a, 1000);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(a.toast.as_str().is_empty());
        assert_eq!(a.dirty_mode, RefreshMode::Ui);
        assert_eq!(rect_intersect(a.dirty, want), want, "dirty {:?} must cover box+bar {:?}", a.dirty, want);
        assert!(!bar_has_ink(&a), "bar pixels should be composed away on a.screen");
    }

    #[test]
    fn snip_icon_draws_visible_ink() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, 80, 80), 0);
        snip_icon(&mut c, Rect { x: 8, y: 8, w: 64, h: 64 }, 0);
        assert!(c.px.iter().any(|&p| p == 0), "expected ink pixels from snip_icon");
    }

    fn arm_picker_select(a: &mut App, t0: u32) -> Rect {
        let hit_r = Rect { x: 220, y: 120, w: 120, h: 80 };
        let s = ed(a);
        s.tools_open = true;
        s.shapes_menu = false;
        s.pin_mode = false;
        s.sp_held = false;
        s.tools_rect = Rect { x: 200, y: 100, w: 400, h: 300 };
        hits_clear(&mut s.tools_hits);
        hits_add(&mut s.tools_hits, hit_r, P_PICK_SELECT, 0);
        s.owner = Owner::Tools;
        press_begin(&mut s.tools_press, (hit_r.x + hit_r.w / 2) as f32, (hit_r.y + hit_r.h / 2) as f32, t0);
        s.tools_pressed = Some(hit_r);
        hit_r
    }

    #[test]
    fn holding_select_in_the_picker_enters_snip_mode() {
        let mut a = test_app();
        arm_picker_select(&mut a, 0);

        snip_tick(&mut a, HOLD_MS + 10);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        assert!(snip_shown(ed_ref(&a)));
        assert!(!ed_ref(&a).tools_open);
        assert!(ed_ref(&a).sp_held);
        assert!(ed_ref(&a).tools_pressed.is_none());
        assert_eq!(ed_ref(&a).tool_button_shows, TB_SNIP);

        // The lift after the hold does nothing (tools_tap swallows sp_held and does not turn Select on).
        tools_tap(&mut a);
        assert!(!ed_ref(&a).sp_held);
        assert_eq!(ed_ref(&a).sel.state, SelState::Off);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);

        // Pin mode does not enter Snip mode on hold.
        snip_mode_leave(&mut a);
        arm_picker_select(&mut a, 0);
        ed(&mut a).pin_mode = true;
        snip_tick(&mut a, HOLD_MS + 10);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(ed_ref(&a).tools_open);
    }

    #[test]
    fn a_short_tap_on_select_is_still_select() {
        let mut a = test_app();
        arm_picker_select(&mut a, 0);

        snip_tick(&mut a, HOLD_MS - 10);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert!(!snip_shown(ed_ref(&a)));
        assert!(ed_ref(&a).tools_open);
        assert!(!ed_ref(&a).sp_held);
    }

    #[test]
    fn holding_the_tool_button_switches_both_ways() {
        let mut a = test_app();

        // Select -> Snip.
        sel_toggle(&mut a);
        assert_ne!(ed_ref(&a).sel.state, SelState::Off);
        assert_eq!(ed_ref(&a).tool_button_shows, TB_SELECT);
        let tool_hit = ed_ref(&a).hits.h.iter().copied().find(|h| h.id == P_TOOLPICK).expect("P_TOOLPICK hit");
        let (cx, cy) = ((tool_hit.r.x + tool_hit.r.w / 2) as f32, (tool_hit.r.y + tool_hit.r.h / 2) as f32);
        {
            let s = ed(&mut a);
            s.owner = Owner::Panel;
            s.has_pressed = true;
            s.pressed = tool_hit;
            press_begin(&mut s.press, cx, cy, 0);
        }

        // Before HOLD_MS: nothing switches yet.
        snip_tick(&mut a, HOLD_MS - 10);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert_ne!(ed_ref(&a).sel.state, SelState::Off);
        assert_eq!(ed_ref(&a).owner, Owner::Panel);

        // Past HOLD_MS: Select -> Snip, owner becomes Owner::Snip, press is swallowed on lift.
        snip_tick(&mut a, HOLD_MS + 10);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        assert_eq!(ed_ref(&a).sel.state, SelState::Off);
        assert_eq!(ed_ref(&a).owner, Owner::Snip);
        assert!(!ed_ref(&a).has_pressed);
        assert_eq!(ed_ref(&a).tool_button_shows, TB_SNIP);

        snip_pointer(&mut a, 1, &mov(cx, cy));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        assert_eq!(ed_ref(&a).owner, Owner::Snip);
        snip_pointer(&mut a, 2, &up(cx, cy));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Armed);
        assert_eq!(ed_ref(&a).owner, Owner::None);

        // Snip -> Select (the reverse).
        let tool_hit = ed_ref(&a).hits.h.iter().copied().find(|h| h.id == P_TOOLPICK).expect("P_TOOLPICK hit");
        {
            let s = ed(&mut a);
            s.owner = Owner::Panel;
            s.has_pressed = true;
            s.pressed = tool_hit;
            press_begin(&mut s.press, cx, cy, 1000);
        }
        snip_tick(&mut a, 1000 + HOLD_MS + 10);
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert_ne!(ed_ref(&a).sel.state, SelState::Off);
        assert_eq!(ed_ref(&a).owner, Owner::Snip);
        assert!(!ed_ref(&a).has_pressed);
        assert_eq!(ed_ref(&a).tool_button_shows, TB_SELECT);

        snip_pointer(&mut a, 1, &mov(cx, cy));
        assert_eq!(ed_ref(&a).snip.mode, SnipMode::Off);
        assert_ne!(ed_ref(&a).sel.state, SelState::Off);
        snip_pointer(&mut a, 2, &up(cx, cy));
        assert_eq!(ed_ref(&a).owner, Owner::None);
        assert_ne!(ed_ref(&a).sel.state, SelState::Off);
    }

    #[test]
    fn panel_button_and_collapsed_panel_show_snip_icon() {
        let mut a = test_app();
        snip_mode_enter(&mut a);
        assert_eq!(ed_ref(&a).tool_button_shows, TB_SNIP);
        let rt = ed_ref(&a).hits.h.iter().find(|h| h.id == P_TOOLPICK).expect("P_TOOLPICK hit").r;
        // Selected button (black background) with white Snip icon pixels inside.
        let mut black = 0usize;
        let mut white = 0usize;
        let inner = rect_inflate(rt, -ui_px(10.0));
        for y in inner.y..inner.y + inner.h {
            for x in inner.x..inner.x + inner.w {
                match a.screen.px[(y * a.screen.stride + x) as usize] {
                    0 => black += 1,
                    255 => white += 1,
                    _ => {}
                }
            }
        }
        assert!(black > 0 && white > 0, "expected white snip icon on black selected button (black={black}, white={white})");

        // Collapsed panel also draws the Snip icon in black on white, with TB_NONE.
        ed(&mut a).collapsed = true;
        ed(&mut a).panel = Rect { x: 880, y: 100, w: 100, h: 100 };
        repaint_panel(&mut a, RefreshMode::Ui);
        assert_eq!(ed_ref(&a).tool_button_shows, TB_NONE);
        let ir = rect_inflate(ed_ref(&a).panel, -ui_px(20.0));
        let has_ink = (ir.y..ir.y + ir.h).any(|y| {
            (ir.x..ir.x + ir.w).any(|x| a.screen.px[(y * a.screen.stride + x) as usize] == 0)
        });
        assert!(has_ink, "expected black snip icon pixels on collapsed panel");
    }

    #[test]
    fn the_picker_title_row_still_has_room_for_its_title() {
        for lang in ["en", "de", "es"] {
            let _ = i18n_set(lang);
            for (w, h) in [(1404, 1872), (1860, 2480)] {
                ui_init(300.0);
                assert_eq!(font_init(), 0);
                let mut a = App { w, h, dpi: 300.0, scr: ScreenId::Editor, ..Default::default() };
                assert_eq!(canvas_init(&mut a.screen, w, h), 0);
                a.ed = Some(Box::default());
                {
                    let s = ed(&mut a);
                    s.open = true;
                    s.pgw = w;
                    s.pgh = h;
                    s.zoom = 1.0;
                    s.view_w = w;
                    s.view_h = h;
                    s.panel = Rect { x: w - 120, y: 100, w: 100, h: 400 };
                    assert_eq!(canvas_init(&mut s.page_canvas, w, h), 0);
                }
                open_tools(&mut a);
                let s = ed_ref(&a);
                let snips_r = s.tools_hits.h.iter().find(|h| h.id == P_PICK_SNIPS).map(|h| h.r)
                    .unwrap_or_else(|| panic!("{lang} {w}x{h}: P_PICK_SNIPS missing"));
                let stk_r = s.tools_hits.h.iter().find(|h| h.id == P_PICK_STICKERS).map(|h| h.r)
                    .unwrap_or_else(|| panic!("{lang} {w}x{h}: P_PICK_STICKERS missing"));
                assert!(rect_contains_rect(s.tools_rect, snips_r), "{lang} {w}x{h}: Snips {snips_r:?} outside tools_rect {:?}", s.tools_rect);
                assert!(!rect_overlaps(snips_r, stk_r), "{lang} {w}x{h}: Snips {snips_r:?} overlaps Stickers {stk_r:?}");
                let title_end = snips_r.x;
                let need = font_measure(FontFace::Bold, ui_text_size(), tr("Tools"));
                let have = title_end - (s.tools_rect.x + ui_px(30.0));
                assert!(have >= need, "{lang} {w}x{h}: title room {have} < need {need} (snips={snips_r:?}, stk={stk_r:?}, tools={:?})", s.tools_rect);
            }
        }
        i18n_set("en");
    }

    #[test]
    fn snips_tray_picker_toggle_modal_and_probes() {
        with_temp_root("tray-glue", |_| {
            #[cfg(feature = "sim")]
            {
                let (mut sw, mut sh) = (0, 0);
                crate::sim_sdl::display_set_orientation(0, &mut sw, &mut sh);
            }
            let mut a = test_app();
            let mut pic = Canvas::default();
            assert_eq!(canvas_init(&mut pic, 60, 40), 0);
            canvas_fill(&mut pic, Rect { x: 0, y: 0, w: 60, h: 40 }, 160);
            let m = SnipMeta {
                v: 1,
                created: "2026-12-14T09:00:00".into(),
                nb: "nb-1".into(),
                page: 7,
                nbname: "Moby Dick".into(),
                pageno: 41,
                rect: Rect { x: 0, y: 0, w: 60, h: 40 },
                zoom: 1.0,
            };
            assert_eq!(snip_write(&pic, &m).unwrap(), "Snip 1.png");

            let probe = |a: &mut App, key: &str| -> String {
                let mut out = String::new();
                assert_eq!(app_probe(a, key, &mut out, 256), 0, "probe {key} failed");
                out
            };

            assert_eq!(probe(&mut a, "snips.count"), "1");
            assert_eq!(probe(&mut a, "snips.sheet"), "0");
            assert_eq!(probe(&mut a, "editor.modal"), "none");

            // Open from the tool picker via picker.snips.
            open_tools(&mut a);
            let (px, py) = editor_panel_point(&mut a, "picker.snips").expect("picker.snips point");
            let tap_ed = |a: &mut App, x: f32, y: f32| {
                let t = now_ms();
                let d = InEvent { type_: InType::TouchDown, x, y, t_ms: t, k_ms: t, ..Default::default() };
                let u = InEvent { type_: InType::TouchUp, x, y, t_ms: t + 20, k_ms: t + 20, ..Default::default() };
                editor_event(a, &d);
                editor_event(a, &u);
            };
            tap_ed(&mut a, px, py);
            assert!(ed_ref(&a).snip.sheet.open && !ed_ref(&a).tools_open);
            assert_eq!(probe(&mut a, "editor.modal"), "snips");
            assert_eq!(probe(&mut a, "snips.sheet"), "1");
            assert_eq!(probe(&mut a, "snips.names"), "Snip 1");

            // Tick loads preview and source line.
            snip_tick(&mut a, now_ms() + 500);
            assert_eq!(probe(&mut a, "snips.ready"), "1");
            assert_eq!(probe(&mut a, "snips.source.0"), "Moby Dick · p. 41");

            // Tap tile 0 -> viewer ("snip-view").
            let (tx, ty) = editor_panel_point(&mut a, "snips.tile.0").expect("snips.tile.0");
            tap_ed(&mut a, tx, ty);
            assert!(ed_ref(&a).snip.sheet.open && ed_ref(&a).snip.sheet.viewer);
            assert_eq!(probe(&mut a, "editor.modal"), "snip-view");

            // Back returns from viewer to tray, then SHORTCUT_SNIPS toggles tray closed.
            assert!(editor_shortcut(&mut a, SHORTCUT_BACK));
            assert!(ed_ref(&a).snip.sheet.open && !ed_ref(&a).snip.sheet.viewer);
            assert_eq!(probe(&mut a, "editor.modal"), "snips");

            assert!(editor_shortcut(&mut a, SHORTCUT_SNIPS));
            assert!(!ed_ref(&a).snip.sheet.open);
            assert_eq!(probe(&mut a, "editor.modal"), "none");

            // SHORTCUT_SNIPS opens it again; another menu action swaps to Tools.
            assert!(editor_shortcut(&mut a, SHORTCUT_SNIPS));
            assert!(ed_ref(&a).snip.sheet.open);
            assert!(editor_shortcut(&mut a, SHORTCUT_TOOL_PICKER));
            assert!(!ed_ref(&a).snip.sheet.open && ed_ref(&a).tools_open);

            // Viewer Go to source (the test snip's notebook is not in the store) closes the sheet and says it is gone; Pin closes with no toast.
            assert!(editor_shortcut(&mut a, SHORTCUT_SNIPS));
            let (tx, ty) = editor_panel_point(&mut a, "snips.tile.0").unwrap();
            tap_ed(&mut a, tx, ty);
            let (sx, sy) = editor_panel_point(&mut a, "snips.view.source").unwrap();
            tap_ed(&mut a, sx, sy);
            assert!(!ed_ref(&a).snip.sheet.open);
            assert_eq!(a.toast.as_str(), tr("The source of this snip is gone."));

            app_toast_dismiss(&mut a);
            assert!(editor_shortcut(&mut a, SHORTCUT_SNIPS));
            let (tx, ty) = editor_panel_point(&mut a, "snips.tile.0").unwrap();
            tap_ed(&mut a, tx, ty);
            let (pinx, piny) = editor_panel_point(&mut a, "snips.view.pin").unwrap();
            tap_ed(&mut a, pinx, piny);
            assert!(!ed_ref(&a).snip.sheet.open);
            assert!(!a.toast_visible, "Pin placeholder must not show a toast");

            // Read-only page still opens the Snips tray.
            let mut ro_page = page_new(a.w, a.h, PAPER_BLANK);
            ro_page.readonly = true;
            let s = ed(&mut a);
            let i = s.entry_for(10).unwrap();
            s.hist[i].page = Some(ro_page);
            s.page = Some(10);
            snips_open(&mut a);
            assert!(ed_ref(&a).snip.sheet.open);
        });
    }

    pub(super) fn card_test_app() -> App {
        #[cfg(feature = "sim")]
        {
            let (mut sw, mut sh) = (0, 0);
            crate::sim_sdl::display_set_orientation(0, &mut sw, &mut sh);
        }
        let mut a = test_app();
        settings_default(&mut a.settings);
        a.settings.status_on = false;
        a.settings.current_tool = TOOL_BALLPOINT;
        a.settings.draw_tool = TOOL_BALLPOINT;
        let (w, h) = (a.w, a.h);
        let s = ed(&mut a);
        let i = s.entry_for(10).unwrap();
        s.hist[i].page = Some(page_new(w, h, PAPER_BLANK));
        s.page = Some(10);
        render_page_full(&mut a);
        a
    }

    pub(super) fn write_test_snip(w: i32, h: i32) -> String {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, w, h), 0);
        canvas_fill(&mut c, Rect { x: 0, y: 0, w, h }, 200);
        canvas_fill(&mut c, Rect { x: 10, y: 10, w: (w - 20).max(1), h: (h - 20).max(1) }, 40);
        let meta = SnipMeta {
            v: 1,
            created: "2026-12-14T10:00:00".into(),
            nb: "nb-test".into(),
            page: 10,
            nbname: "Test Book".into(),
            pageno: 1,
            rect: Rect { x: 0, y: 0, w, h },
            zoom: 1.0,
        };
        snip_write(&c, &meta).expect("snip_write")
    }

    #[test]
    fn a_stroke_into_the_card_ends_before_it() {
        let mut a = card_test_app();
        {
            let c = &mut ed(&mut a).snip.card;
            c.pin = Some(SnipPin { file: "Card.png".into(), bottom: false });
            c.band = Rect { x: 0, y: 0, w: 1000, h: 400 };
            c.loaded = true;
        }
        editor_event(&mut a, &InEvent { type_: InType::PenDown, x: 500.0, y: 800.0, pressure: 0.5, t_ms: 100, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenMove, x: 500.0, y: 600.0, pressure: 0.5, t_ms: 120, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenMove, x: 500.0, y: 300.0, pressure: 0.5, t_ms: 140, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenUp, x: 500.0, y: 200.0, pressure: 0.0, t_ms: 160, ..Default::default() });
        let s = ed_ref(&a);
        assert_eq!(s.owner, Owner::None);
        let page = s.open_page().expect("open page");
        assert_eq!(page.strokes.len(), 1);
        let last_pt = page.strokes[0].pts.last().expect("stroke points");
        assert!(last_pt.y >= 400.0, "last stroke point y={} must stay >= 400", last_pt.y);
    }

    #[test]
    fn a_pen_down_on_the_card_never_inks() {
        let mut a = card_test_app();
        {
            let c = &mut ed(&mut a).snip.card;
            c.pin = Some(SnipPin { file: "Card.png".into(), bottom: false });
            c.band = Rect { x: 0, y: 0, w: 1000, h: 400 };
            c.loaded = true;
        }
        editor_event(&mut a, &InEvent { type_: InType::PenDown, x: 500.0, y: 200.0, pressure: 0.5, t_ms: 100, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenMove, x: 500.0, y: 250.0, pressure: 0.5, t_ms: 120, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenUp, x: 500.0, y: 260.0, pressure: 0.0, t_ms: 140, ..Default::default() });
        let s = ed_ref(&a);
        assert_eq!(s.owner, Owner::None);
        assert_eq!(s.open_page().unwrap().strokes.len(), 0);
    }

    #[test]
    fn live_clip_leaves_out_the_band() {
        let mut a = card_test_app();
        let full = Rect { x: 0, y: 0, w: 1000, h: 1400 };
        {
            let c = &mut ed(&mut a).snip.card;
            c.pin = Some(SnipPin { file: "Card.png".into(), bottom: false });
            c.band = Rect { x: 0, y: 0, w: 1000, h: 400 };
            c.loaded = true;
        }
        assert_eq!(card_live_clip(&a, full), Rect { x: 0, y: 400, w: 1000, h: 1000 });
        {
            let c = &mut ed(&mut a).snip.card;
            c.pin = Some(SnipPin { file: "Card.png".into(), bottom: true });
            c.band = Rect { x: 0, y: 1000, w: 1000, h: 400 };
        }
        assert_eq!(card_live_clip(&a, full), Rect { x: 0, y: 0, w: 1000, h: 1000 });
    }

    #[test]
    fn a_pin_whose_file_is_gone_is_forgotten() {
        with_temp_root("card-gone", |root| {
            let mut a = card_test_app();
            let file = write_test_snip(240, 160);
            card_pin(&mut a, &file);
            assert!(ed_ref(&a).snip.card.pin.is_some());
            assert!(root.join(SNIP_PIN_FILE).exists());

            std::fs::remove_file(root.join(SNIPS_DIR).join(&file)).unwrap();
            card_relayout(&mut a);
            assert!(ed_ref(&a).snip.card.pin.is_none());
            assert!(rect_is_empty(ed_ref(&a).snip.card.band));
            assert!(!root.join(SNIP_PIN_FILE).exists());
            assert!(!a.toast_visible);

            // Removed while loaded (from Files, by hand): composing never touches the disk, so the card
            // survives any compose, drawn or not; the next check drops it.
            let file2 = write_test_snip(240, 160);
            card_pin(&mut a, &file2);
            assert!(ed_ref(&a).snip.card.pin.is_some());
            let band = ed_ref(&a).snip.card.band;
            std::fs::remove_file(root.join(SNIPS_DIR).join(&file2)).unwrap();
            let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
            card_draw(&mut a, full);
            let corner = Rect { x: 0, y: a.h - 40, w: 40, h: 40 };
            compose(&mut a, corner);
            assert!(ed_ref(&a).snip.card.pin.is_some(), "a compose does no file access");
            assert!(root.join(SNIP_PIN_FILE).exists());

            a.dirty = RECT_EMPTY;
            a.dirty_mode = RefreshMode::Fast;
            card_verify(&mut a);
            assert!(ed_ref(&a).snip.card.pin.is_none());
            assert!(rect_is_empty(ed_ref(&a).snip.card.band));
            assert!(!root.join(SNIP_PIN_FILE).exists());
            assert!(!a.toast_visible);
            // The card's pixels are composed away and refreshed: no ghost.
            assert_eq!(a.dirty_mode, RefreshMode::Ui);
            assert_eq!(rect_intersect(a.dirty, band), band, "dirty {:?} must cover the band {:?}", a.dirty, band);
            // What is on screen is what composing the band with no card gives: no ghost.
            let grab = |a: &App| -> Vec<u8> {
                (band.y..band.y + band.h)
                    .flat_map(|y| (band.x..band.x + band.w).map(move |x| (x, y)))
                    .map(|(x, y)| a.screen.px[(y * a.screen.stride + x) as usize])
                    .collect()
            };
            let shown = grab(&a);
            compose(&mut a, band);
            assert!(shown == grab(&a), "no card pixels left on screen");
        });
    }

    #[test]
    fn the_tick_notices_a_vanished_pin_now_and_then() {
        with_temp_root("card-gone-tick", |root| {
            let mut a = card_test_app();
            let file = write_test_snip(240, 160);
            card_pin(&mut a, &file);
            assert!(ed_ref(&a).snip.card.pin.is_some());
            snip_tick(&mut a, 5000);
            assert!(ed_ref(&a).snip.card.pin.is_some());
            std::fs::remove_file(root.join(SNIPS_DIR).join(&file)).unwrap();
            // A tick right after the last check leaves it (the check is slow, not per tick) ...
            snip_tick(&mut a, 5000 + CARD_CHECK_MS / 4);
            assert!(ed_ref(&a).snip.card.pin.is_some());
            // ... a later one drops it.
            snip_tick(&mut a, 5000 + CARD_CHECK_MS + 1);
            assert!(ed_ref(&a).snip.card.pin.is_none());
            assert!(rect_is_empty(ed_ref(&a).snip.card.band));
            assert!(!root.join(SNIP_PIN_FILE).exists());
        });
    }

    #[test]
    fn a_turn_lays_the_card_out_again() {
        with_temp_root("card-turn", |_root| {
            let mut a = card_test_app();
            let file = write_test_snip(600, 300);
            card_pin(&mut a, &file);
            assert_eq!(ed_ref(&a).snip.card.band.w, 1000);

            std::mem::swap(&mut a.w, &mut a.h);
            card_relayout(&mut a);
            assert_eq!(ed_ref(&a).snip.card.band.w, a.w);
        });
    }

    #[test]
    fn card_buttons_probes_and_pinch_swallow() {
        with_temp_root("card-btns", |root| {
            let mut a = card_test_app();
            let file = write_test_snip(400, 200);
            card_pin(&mut a, &file);

            let mut out = String::new();
            assert_eq!(snip_probe(&mut a, "pinned", &mut out, 128), 0);
            assert_eq!(out, file);
            assert_eq!(snip_probe(&mut a, "card_side", &mut out, 64), 0);
            assert_eq!(out, "top");
            assert_eq!(snip_probe(&mut a, "card", &mut out, 128), 0);
            let b = ed_ref(&a).snip.card.band;
            assert_eq!(out, format!("{} {} {} {}", b.x, b.y, b.w, b.h));

            // Tap Side -> moves card to bottom and updates snip-pinned.txt.
            let (sx, sy) = snip_point(ed_ref(&a), "card.side").expect("card.side");
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: sx, y: sy, t_ms: 200, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::TouchUp, x: sx, y: sy, t_ms: 240, ..Default::default() });
            assert_eq!(ed_ref(&a).snip.card.pin.as_ref().unwrap().bottom, true);
            assert_eq!(ed_ref(&a).snip.card.band.y + ed_ref(&a).snip.card.band.h, a.h);
            assert_eq!(snip_probe(&mut a, "card_side", &mut out, 64), 0);
            assert_eq!(out, "bottom");
            assert_eq!(snip_pin_load(), Some(SnipPin { file: file.clone(), bottom: true }));

            // Real touchgest ordering: finger 1 down in card band -> cancel TouchUp clears Owner::Snip
            // -> PinchBegin(value: 1) arrives with Owner::None and must still be swallowed.
            let cb = ed_ref(&a).snip.card.band;
            let body_y = (cb.y + cb.h - 20) as f32;
            let view_before = (ed_ref(&a).zoom, ed_ref(&a).ox, ed_ref(&a).oy);
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: 200.0, y: body_y, t_ms: 300, ..Default::default() });
            assert_eq!(ed_ref(&a).owner, Owner::Snip);
            editor_event(&mut a, &InEvent {
                type_: InType::TouchUp,
                x: -10000.0,
                y: -10000.0,
                value: TOUCH_F_CANCEL,
                t_ms: 305,
                ..Default::default()
            });
            assert_eq!(ed_ref(&a).owner, Owner::None);
            editor_event(&mut a, &InEvent {
                type_: InType::PinchBegin,
                x: 200.0,
                y: body_y,
                x2: 300.0,
                y2: body_y,
                value: 1,
                t_ms: 310,
                ..Default::default()
            });
            assert!(!ed_ref(&a).pinching, "pinch starting in card band after cancel TouchUp must be swallowed");
            editor_event(&mut a, &InEvent {
                type_: InType::PinchMove,
                x: 150.0,
                y: body_y,
                x2: 350.0,
                y2: body_y,
                value: 1,
                t_ms: 315,
                ..Default::default()
            });
            editor_event(&mut a, &InEvent { type_: InType::PinchEnd, t_ms: 320, ..Default::default() });
            assert_eq!((ed_ref(&a).zoom, ed_ref(&a).ox, ed_ref(&a).oy), view_before);

            // Both fingers landing in the same frame emit PinchBegin directly with Owner::None.
            editor_event(&mut a, &InEvent {
                type_: InType::PinchBegin,
                x: 200.0,
                y: body_y,
                x2: 300.0,
                y2: body_y,
                value: 1,
                t_ms: 330,
                ..Default::default()
            });
            assert!(!ed_ref(&a).pinching, "direct PinchBegin in card band must be swallowed");
            editor_event(&mut a, &InEvent { type_: InType::PinchEnd, t_ms: 340, ..Default::default() });

            // One finger on the page and the second in the card band is also swallowed.
            editor_event(&mut a, &InEvent {
                type_: InType::PinchBegin,
                x: 200.0,
                y: 200.0,
                x2: 300.0,
                y2: body_y,
                value: 1,
                t_ms: 350,
                ..Default::default()
            });
            assert!(!ed_ref(&a).pinching, "PinchBegin with second finger in card band must be swallowed");
            editor_event(&mut a, &InEvent { type_: InType::PinchEnd, t_ms: 360, ..Default::default() });

            // Fingers on the page (above the bottom card) allow pinch to start under real ordering.
            a.settings.pinch_zoom = true;
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: 200.0, y: 200.0, t_ms: 400, ..Default::default() });
            editor_event(&mut a, &InEvent {
                type_: InType::TouchUp,
                x: -10000.0,
                y: -10000.0,
                value: TOUCH_F_CANCEL,
                t_ms: 405,
                ..Default::default()
            });
            editor_event(&mut a, &InEvent {
                type_: InType::PinchBegin,
                x: 200.0,
                y: 200.0,
                x2: 400.0,
                y2: 200.0,
                value: 1,
                t_ms: 410,
                ..Default::default()
            });
            assert!(ed_ref(&a).pinching, "pinch starting on the page must still work");
            editor_event(&mut a, &InEvent { type_: InType::PinchEnd, x: 200.0, y: 200.0, x2: 400.0, y2: 200.0, t_ms: 420, ..Default::default() });
            assert!(!ed_ref(&a).pinching);

            // Tap Source on a snip whose notebook is not in the store: the gone-source toast.
            let (gx, gy) = snip_point(ed_ref(&a), "card.source").expect("card.source");
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: gx, y: gy, t_ms: 500, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::TouchUp, x: gx, y: gy, t_ms: 540, ..Default::default() });
            assert_eq!(a.toast.as_str(), tr("The source of this snip is gone."));

            // Tap Close -> unpins and removes snip-pinned.txt.
            let (cx, cy) = snip_point(ed_ref(&a), "card.close").expect("card.close");
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: cx, y: cy, t_ms: 600, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::TouchUp, x: cx, y: cy, t_ms: 640, ..Default::default() });
            assert!(ed_ref(&a).snip.card.pin.is_none());
            assert!(rect_is_empty(ed_ref(&a).snip.card.band));
            assert!(!root.join(SNIP_PIN_FILE).exists());
            assert_eq!(snip_probe(&mut a, "pinned", &mut out, 128), 0);
            assert_eq!(out, "");
            assert_eq!(snip_probe(&mut a, "card", &mut out, 128), 0);
            assert_eq!(out, "");
        });
    }

    #[test]
    fn tray_rename_and_delete_keep_pin_consistent() {
        with_temp_root("card-tray-sync", |root| {
            let mut a = card_test_app();
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, true);
            assert_eq!(ed_ref(&a).snip.card.pin, Some(SnipPin { file: file.clone(), bottom: true }));

            let tap = |a: &mut App, x: f32, y: f32| {
                editor_event(a, &InEvent { type_: InType::TouchDown, x, y, t_ms: 100, ..Default::default() });
                editor_event(a, &InEvent { type_: InType::TouchUp, x, y, t_ms: 140, ..Default::default() });
            };

            // Open Snips tray, enter Edit, select tile 0, tap Rename, type "Renamed", tap Done.
            snips_open(&mut a);
            let (ex, ey) = editor_panel_point(&mut a, "snips.edit").expect("snips.edit");
            tap(&mut a, ex, ey);
            let (tx, ty) = editor_panel_point(&mut a, "snips.tile.0").expect("snips.tile.0");
            tap(&mut a, tx, ty);
            let (rx, ry) = editor_panel_point(&mut a, "snips.rename").expect("snips.rename");
            tap(&mut a, rx, ry);
            assert!(ed_ref(&a).snip.sheet.kb.open);
            ed(&mut a).snip.sheet.kb.text.set("Renamed");
            let (dx, dy) = editor_panel_point(&mut a, "snips.kb.done").expect("snips.kb.done");
            tap(&mut a, dx, dy);

            // Pinned card now points at "Renamed.png" and kept bottom == true.
            assert_eq!(ed_ref(&a).snip.card.pin, Some(SnipPin { file: "Renamed.png".into(), bottom: true }));
            assert_eq!(snip_pin_load(), Some(SnipPin { file: "Renamed.png".into(), bottom: true }));

            // Delete the renamed (still selected) tile -> unpins the card and removes snip-pinned.txt.
            let (dlx, dly) = editor_panel_point(&mut a, "snips.delete").expect("snips.delete");
            tap(&mut a, dlx, dly);
            assert!(ed_ref(&a).snip.card.pin.is_none());
            assert!(rect_is_empty(ed_ref(&a).snip.card.band));
            assert!(!root.join(SNIP_PIN_FILE).exists());
        });
    }

    #[test]
    fn erase_into_the_card_ends_before_it() {
        let mut a = card_test_app();
        // Add a stroke at y = 200 (under the card) and one at y = 700 (below the card).
        {
            let s = ed(&mut a);
            let mut prm = ToolParams::default();
            tool_params_default(TOOL_BALLPOINT, &mut prm);
            for (seed, y) in [(101u32, 200.0f32), (102u32, 700.0f32)] {
                let mut st = stroke_new(TOOL_BALLPOINT, &prm, seed);
                for x in [450.0f32, 500.0, 550.0] {
                    stroke_append(&mut st, &PenSample { x, y, pressure: 0.6, t_ms: 10, ..Default::default() }, 300.0);
                }
                page_add(s.open_page_mut().unwrap(), st);
            }
            render_page_full(&mut a);
            let c = &mut ed(&mut a).snip.card;
            c.pin = Some(SnipPin { file: "Card.png".into(), bottom: false });
            c.band = Rect { x: 0, y: 0, w: 1000, h: 400 };
            c.loaded = true;
        }
        a.settings.current_tool = TOOL_ERASER;
        a.settings.eraser_mode = 0; // whole-stroke eraser (Owner::Erase)
        editor_event(&mut a, &InEvent { type_: InType::PenDown, x: 500.0, y: 800.0, pressure: 0.5, t_ms: 100, ..Default::default() });
        assert_eq!(ed_ref(&a).owner, Owner::Erase);
        editor_event(&mut a, &InEvent { type_: InType::PenMove, x: 500.0, y: 700.0, pressure: 0.5, t_ms: 110, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenMove, x: 500.0, y: 200.0, pressure: 0.5, t_ms: 120, ..Default::default() });
        editor_event(&mut a, &InEvent { type_: InType::PenUp, x: 500.0, y: 180.0, pressure: 0.0, t_ms: 130, ..Default::default() });
        assert_eq!(ed_ref(&a).owner, Owner::None);
        // The stroke at y=700 was erased, while the stroke under the card at y=200 was NOT touched.
        let strokes = &ed_ref(&a).open_page().unwrap().strokes;
        assert_eq!(strokes.len(), 1);
        assert!((strokes[0].pts[0].y - 200.0).abs() < 1.0);
    }

    #[test]
    fn card_yields_to_controls_drawn_above_it() {
        with_temp_root("card-yields", |_root| {
            let mut a = card_test_app();
            let file = write_test_snip(400, 260);
            card_pin_at(&mut a, &file, true);
            let cb = ed_ref(&a).snip.card.band;
            assert!(!rect_is_empty(cb));

            // 1. Selection action bar drawn over a bottom-docked card gets the tap, not the card.
            sel_toggle(&mut a);
            assert_eq!(ed_ref(&a).sel.state, SelState::Armed);
            let sel_bar = ed_ref(&a).sel.bar;
            assert!(rect_overlaps(sel_bar, cb), "selection bar {sel_bar:?} should overlap bottom card {cb:?}");
            let (done_r, _) = ed_ref(&a).sel.btns.iter().copied().find(|&(_, b)| b == SelBtn::Done).expect("Done button");
            assert!(rect_overlaps(done_r, cb));
            let dx = (done_r.x + done_r.w / 2) as f32;
            let dy = (done_r.y + done_r.h / 2) as f32;
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: dx, y: dy, t_ms: 100, ..Default::default() });
            assert_eq!(ed_ref(&a).owner, Owner::Select, "tap on overlapping selection bar must go to Owner::Select");
            editor_event(&mut a, &InEvent { type_: InType::TouchUp, x: dx, y: dy, t_ms: 140, ..Default::default() });
            assert_eq!(ed_ref(&a).sel.state, SelState::Off, "Done button on selection bar must act");
            assert!(ed_ref(&a).snip.card.pin.is_some(), "card stays pinned when selection bar took the tap");

            // 2. Panel overlapping the card band gets the down, not the card.
            let panel_r = Rect::new(20, cb.y + 10, 120, 120);
            ed(&mut a).panel = panel_r;
            let px = (panel_r.x + panel_r.w / 2) as f32;
            let py = (panel_r.y + panel_r.h / 2) as f32;
            assert!(rect_contains(cb, px as i32, py as i32));
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: px, y: py, t_ms: 200, ..Default::default() });
            assert_eq!(ed_ref(&a).owner, Owner::Panel, "down on overlapping panel must go to Owner::Panel");
            editor_event(&mut a, &InEvent {
                type_: InType::TouchUp,
                x: -10000.0,
                y: -10000.0,
                value: TOUCH_F_CANCEL,
                t_ms: 210,
                ..Default::default()
            });
            assert_eq!(ed_ref(&a).owner, Owner::None);

            // 3. Status bar groups drawn above the card band take precedence over the card.
            let prev_status = crate::globalui::gui_status_visible();
            a.settings.status_on = true;
            a.settings.status_in_notebooks = true;
            crate::globalui::gui_status_shown(true);
            let aw = a.w;
            {
                let s = ed(&mut a);
                s.panel = Rect::new(20, 500, 100, 100);
                s.snip.card.pin = Some(SnipPin { file: file.clone(), bottom: false });
                s.snip.card.band = Rect::new(0, 0, aw, 400);
            }
            let groups = editor_bar_groups(&a).expect("status bar groups");
            assert!(!rect_is_empty(groups.left));
            let gx = (groups.left.x + groups.left.w / 2) as f32;
            let gy = (groups.left.y + groups.left.h / 2) as f32;
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: gx, y: gy, t_ms: 300, ..Default::default() });
            assert_ne!(ed_ref(&a).owner, Owner::Snip, "down on status bar group must not be stolen by card");
            editor_event(&mut a, &InEvent {
                type_: InType::TouchUp,
                x: -10000.0,
                y: -10000.0,
                value: TOUCH_F_CANCEL,
                t_ms: 310,
                ..Default::default()
            });
            // Down inside the card band clear of all controls above it still goes to Owner::Snip.
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: 500.0, y: 250.0, t_ms: 320, ..Default::default() });
            assert_eq!(ed_ref(&a).owner, Owner::Snip);
            editor_event(&mut a, &InEvent {
                type_: InType::TouchUp,
                x: -10000.0,
                y: -10000.0,
                value: TOUCH_F_CANCEL,
                t_ms: 330,
                ..Default::default()
            });
            crate::globalui::gui_status_shown(prev_status);
        });
    }

    // Go to source: two real notebooks under the test root (A has two pages), the editor open on A.
    pub(super) fn source_app() -> (App, NotebookInfo, NotebookInfo) {
        source_app_in(0)
    }

    fn source_app_in(orient: i32) -> (App, NotebookInfo, NotebookInfo) {
        // (the simulated panel's size, turned; the sim build also sets its presented buffer up)
        #[allow(unused_mut)]
        let (mut w, mut h) = if orient % 2 == 1 { (2480, 1860) } else { (1860, 2480) };
        #[cfg(feature = "sim")]
        crate::sim_sdl::display_set_orientation(orient, &mut w, &mut h);
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut nb_a = NotebookInfo::default();
        assert_eq!(store_create("Source A", "", PAPER_BLANK, &mut nb_a), 0);
        assert_eq!(store_add_page(&mut nb_a, 1, PAPER_BLANK), 0);
        assert_eq!(store_save_info(&mut nb_a), 0);
        let mut nb_b = NotebookInfo::default();
        assert_eq!(store_create("Source B", "", PAPER_BLANK, &mut nb_b), 0);
        assert_eq!(store_add_page(&mut nb_b, 1, PAPER_BLANK), 0);
        assert_eq!(store_save_info(&mut nb_b), 0);
        let mut a = App { w, h, dpi: 300.0, scr: ScreenId::Editor, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, w, h), 0);
        a.ed = Some(Box::default());
        settings_default(&mut a.settings);
        a.settings.status_on = false;
        crate::globalui::gui_status_shown(false);
        nav_init(&mut ed(&mut a).nav);
        editor_open_notebook(&mut a, nb_b.id.as_str());
        assert!(ed_ref(&a).open && ed_ref(&a).nb.id.as_str() == nb_b.id.as_str());
        compose_all(&mut a, RefreshMode::Full);
        (a, nb_a, nb_b)
    }

    pub(super) fn source_meta(nb: &NotebookInfo, page: u32, rect: Rect) -> SnipMeta {
        SnipMeta {
            v: 1,
            created: "2026-12-14T10:00:00".into(),
            nb: nb.id.as_str().to_string(),
            page,
            nbname: nb.name.as_str().to_string(),
            pageno: 2,
            rect,
            zoom: 1.0,
        }
    }

    #[test]
    fn source_opens_the_notebook_at_its_page() {
        with_temp_root("go-source", |_| {
            let (mut a, nb_a, nb_b) = source_app();
            let m = source_meta(&nb_a, nb_a.page_ids[1], Rect { x: 100, y: 100, w: 300, h: 200 });
            assert!(snip_go_source(&mut a, &m));
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_a.id.as_str());
            assert_eq!(ed_ref(&a).open_pid(), m.page);
            // The jump is in the reading history: Back goes to where the snip was used.
            assert!(nav_go(&mut a, crate::navhistory::Dir::Back));
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_b.id.as_str());

            // The same notebook, another page: no reopen, the page changes, and the jump is in the history.
            let first = nb_b.page_ids[0];
            let second = nb_b.page_ids[1];
            assert_eq!(ed_ref(&a).open_pid(), first, "Back left nb_b on its first page");
            let m = source_meta(&nb_b, second, Rect { x: 10, y: 10, w: 50, h: 50 });
            assert!(snip_go_source(&mut a, &m));
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_b.id.as_str());
            assert_eq!(ed_ref(&a).open_pid(), second);
            assert!(nav_go(&mut a, crate::navhistory::Dir::Back));
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_b.id.as_str());
            assert_eq!(ed_ref(&a).open_pid(), first);
        });
    }

    #[test]
    fn a_gone_source_says_so_and_stays() {
        with_temp_root("go-gone", |_| {
            let (mut a, nb_a, nb_b) = source_app();
            let before = (ed_ref(&a).nb.id.as_str().to_string(), ed_ref(&a).open_pid());
            // An unknown notebook.
            let m = SnipMeta { nb: "no-such-notebook".into(), page: 1, ..source_meta(&nb_a, 1, Rect { x: 0, y: 0, w: 10, h: 10 }) };
            assert!(!snip_go_source(&mut a, &m));
            assert_eq!(a.toast.as_str(), tr("The source of this snip is gone."));
            assert_eq!((ed_ref(&a).nb.id.as_str().to_string(), ed_ref(&a).open_pid()), before);
            // A known notebook whose page is gone.
            app_toast_dismiss(&mut a);
            let m = source_meta(&nb_a, 9999, Rect { x: 0, y: 0, w: 10, h: 10 });
            assert!(!snip_go_source(&mut a, &m));
            assert_eq!(a.toast.as_str(), tr("The source of this snip is gone."));
            assert_eq!((ed_ref(&a).nb.id.as_str().to_string(), ed_ref(&a).open_pid()), before);
            assert_eq!(before.0, nb_b.id.as_str());
        });
    }

    #[test]
    fn the_rect_comes_into_view() {
        with_temp_root("go-view", |_| {
            let (mut a, nb_a, _) = source_app();
            let rect = Rect { x: 800, y: 1200, w: 300, h: 200 };
            let on_screen = |a: &App| {
                let on = snip_rect_on_screen(ed_ref(a), rect);
                on.x >= 0 && on.y >= 0 && on.x + on.w <= a.w && on.y + on.h <= a.h
            };
            // Another notebook: it opens as it does, and the rect is on screen whatever the view.
            let m = source_meta(&nb_a, nb_a.page_ids[0], rect);
            assert!(snip_go_source(&mut a, &m));
            assert!(on_screen(&a), "{:?}", snip_rect_on_screen(ed_ref(&a), rect));
            // A page opens at its own rest view (go_to_page resets it), so the zoom is whatever the open gave.
            // Zoomed in to 2 at the page's top-left, the rect is off screen and the jump scrolls to it at that
            // zoom (a page that rests zoomed in, as a sideways one at 100% does).
            ed(&mut a).zoom = 2.0;
            ed(&mut a).ox = 0.0;
            ed(&mut a).oy = 0.0;
            view_clamp(&mut a);
            assert!(!on_screen(&a), "the rect starts off screen");
            snip_bring_into_view(&mut a, rect);
            let s = ed_ref(&a);
            assert_eq!(s.zoom, 2.0, "the zoom is kept");
            assert!(on_screen(&a), "{:?}", snip_rect_on_screen(s, rect));
            // Its top-left sits 10 mm in, where the page's end did not hold the view back.
            let margin = mm_to_px(10.0, a.dpi);
            let on = snip_rect_on_screen(s, rect);
            assert!((on.x as f32 - margin).abs() <= 2.0 && (on.y as f32 - margin).abs() <= 2.0, "{on:?}");
            // A rect already in view leaves the view alone.
            let (ox, oy) = (s.ox, s.oy);
            snip_bring_into_view(&mut a, rect);
            assert_eq!((ed_ref(&a).ox, ed_ref(&a).oy), (ox, oy));
        });
    }

    #[test]
    fn the_card_stays_across_the_jump() {
        with_temp_root("go-card", |root| {
            let (mut a, nb_a, nb_b) = source_app();
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, false);
            assert!(ed_ref(&a).snip.card.pin.is_some());
            // (an area below the card's band: it stays where it is)
            let m = source_meta(&nb_a, nb_a.page_ids[0], Rect { x: 50, y: 1200, w: 100, h: 100 });
            assert!(snip_go_source(&mut a, &m));
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_a.id.as_str());
            assert_eq!(ed_ref(&a).snip.card.pin, Some(SnipPin { file: file.clone(), bottom: false }));
            assert!(!rect_is_empty(ed_ref(&a).snip.card.band));
            assert!(root.join(SNIP_PIN_FILE).exists());
            // And back again, still pinned.
            assert!(nav_go(&mut a, crate::navhistory::Dir::Back));
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_b.id.as_str());
            assert!(ed_ref(&a).snip.card.pin.is_some());
        });
    }

    #[test]
    fn the_card_moves_aside_for_a_covered_source() {
        with_temp_root("go-card-aside", |root| {
            let (mut a, nb_a, _nb_b) = source_app();
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, false);
            // The page's top, under a card on top: a fitted page cannot scroll, so the card goes to the bottom.
            let rect = Rect { x: 50, y: 50, w: 100, h: 100 };
            let m = source_meta(&nb_a, nb_a.page_ids[0], rect);
            assert!(snip_go_source(&mut a, &m));
            let s = ed_ref(&a);
            assert_eq!(s.snip.card.pin, Some(SnipPin { file: file.clone(), bottom: true }));
            assert!(!rect_overlaps(snip_rect_on_screen(s, rect), s.snip.card.band));
            let saved = std::fs::read_to_string(root.join(SNIP_PIN_FILE)).unwrap();
            assert!(saved.contains("pos=bottom"), "{saved}");
        });
    }

    /// Shows the notebook's status bar (the card then docks below it).
    fn show_status_bar(a: &mut App) {
        a.settings.status_on = true;
        a.settings.status_in_notebooks = true;
        crate::globalui::gui_status_shown(true);
        assert!(editor_bar_groups(a).is_some(), "the bar is up");
    }

    fn full_composes() -> u32 {
        SNIP_FULL_COMPOSES.with(|c| c.get())
    }

    #[test]
    fn a_top_card_under_the_status_bar_is_still_a_top_card() {
        with_temp_root("go-bar-top", |_| {
            let (mut a, _nb_a, _) = source_app();
            show_status_bar(&mut a);
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, false);
            let band = ed_ref(&a).snip.card.band;
            assert_eq!(band.y, gui_status_h(), "a top card docks under the bar");
            let below = band.y + band.h;
            // Zoomed in, a rect already in the page area below the card leaves the view alone.
            {
                let s = ed(&mut a);
                s.zoom = 2.0;
                s.ox = 0.0;
                s.oy = 300.0;
            }
            view_clamp(&mut a);
            let (ox, oy) = (ed_ref(&a).ox, ed_ref(&a).oy);
            let rect = Rect { x: 100, y: oy as i32 + (below + 100) / 2, w: 100, h: 100 };
            snip_bring_into_view(&mut a, rect);
            assert_eq!((ed_ref(&a).ox, ed_ref(&a).oy), (ox, oy), "inside the area: no scroll");
            // A rect under the card scrolls to just below it, not under it.
            let rect = Rect { x: 100, y: oy as i32 + band.y / 2, w: 100, h: 100 };
            let on = snip_rect_on_screen(ed_ref(&a), rect);
            assert!(on.y < below, "the rect starts under the card {on:?} {band:?}");
            snip_bring_into_view(&mut a, rect);
            let on = snip_rect_on_screen(ed_ref(&a), rect);
            let margin = mm_to_px(10.0, a.dpi);
            assert!(on.y >= below && (on.y - below - margin as i32).abs() <= 2, "{on:?} below {below} margin {margin}");
        });
    }

    #[test]
    fn go_to_source_with_the_bar_shown_keeps_a_top_card_up_and_refreshes_once() {
        with_temp_root("go-bar-flow", |_| {
            let (mut a, nb_a, _) = source_app();
            show_status_bar(&mut a);
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, false);
            let band = ed_ref(&a).snip.card.band;
            // A fitted page, a rect below the card: the card stays on top and nothing is composed again.
            let rect = Rect { x: 50, y: band.y + band.h + 100, w: 100, h: 100 };
            let before = full_composes();
            assert!(snip_go_source(&mut a, &source_meta(&nb_a, nb_a.page_ids[0], rect)));
            assert_eq!(ed_ref(&a).snip.card.pin, Some(SnipPin { file: file.clone(), bottom: false }));
            assert_eq!(full_composes(), before, "no whole-screen compose of its own");
        });
    }

    #[test]
    fn the_card_moves_aside_for_a_covered_source_with_one_refresh() {
        with_temp_root("go-bar-aside", |_| {
            let (mut a, nb_a, _) = source_app();
            show_status_bar(&mut a);
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, false);
            let rect = Rect { x: 50, y: 50, w: 100, h: 100 };
            let before = full_composes();
            assert!(snip_go_source(&mut a, &source_meta(&nb_a, nb_a.page_ids[0], rect)));
            let s = ed_ref(&a);
            assert_eq!(s.snip.card.pin, Some(SnipPin { file: file.clone(), bottom: true }));
            assert!(!rect_overlaps(snip_rect_on_screen(s, rect), s.snip.card.band));
            assert_eq!(full_composes(), before, "the flip needs no whole-screen compose on a fitted page");
        });
    }

    #[test]
    fn landscape_scrolls_below_a_top_card() {
        with_temp_root("go-bar-land", |_| {
            let (mut a, nb_a, _) = source_app_in(1);
            show_status_bar(&mut a);
            let file = write_test_snip(300, 180);
            card_pin_at(&mut a, &file, false);
            let band = ed_ref(&a).snip.card.band;
            assert_eq!(band.y, gui_status_h());
            // The notebook of another page size: sideways the page is taller than the screen at 100%.
            let rect = Rect { x: 50, y: 500, w: 200, h: 150 };
            assert!(snip_go_source(&mut a, &source_meta(&nb_a, nb_a.page_ids[0], rect)));
            {
                let s = ed(&mut a);
                s.zoom = 1.0;
                s.ox = 0.0;
                s.oy = 400.0; // the rect sits at screen y 100, under the card
            }
            view_clamp(&mut a);
            let before = full_composes();
            snip_bring_into_view(&mut a, rect);
            let s = ed_ref(&a);
            let on = snip_rect_on_screen(s, rect);
            assert_eq!(s.snip.card.pin, Some(SnipPin { file: file.clone(), bottom: false }));
            assert!(on.y >= band.y + band.h, "the rect scrolls to below the card: {on:?} band {band:?}");
            assert!(on.y + on.h <= a.h);
            assert_eq!(full_composes(), before, "bring_into_view composes nothing itself");
        });
    }

    // ---- phase B: placing a snip onto the page ----

    /// A snip of a `w` x `h` black box (zoom `zoom` at capture) written to the test root: its file name.
    fn write_box_snip(nb: &NotebookInfo, w: i32, h: i32, zoom: f32) -> String {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, w, h), 0);
        canvas_fill(&mut c, Rect { x: 0, y: 0, w, h }, 0);
        let m = SnipMeta { zoom, ..source_meta(nb, nb.page_ids[0], Rect { x: 0, y: 0, w, h }) };
        snip_write(&c, &m).expect("snip written")
    }

    fn probe(a: &mut App, key: &str) -> String {
        let mut out = String::new();
        assert_eq!(snip_probe(a, key, &mut out, 128), 0, "probe {key}");
        out
    }

    fn tap_bar(a: &mut App, name: &str) {
        let (x, y) = snip_point(ed_ref(a), name).unwrap_or_else(|| panic!("bar button {name}"));
        assert!(snip_down(a, &down(x, y), false));
        snip_pointer(a, 2, &up(x, y));
    }

    fn page_px(a: &App, x: i32, y: i32) -> u8 {
        let c = &ed_ref(a).page_canvas;
        c.px[(y * c.stride + x) as usize]
    }

    #[test]
    fn place_moves_sizes_and_becomes_the_paper_undo_takes_it_off() {
        with_temp_root("place", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 120, 80, 1.0);
            let paper0 = probe(&mut a, "paper");
            snip_place_begin(&mut a, &file, None);
            assert_eq!(probe(&mut a, "mode"), "placing");
            let r0 = ed_ref(&a).snip.place_rect;
            assert_eq!((r0.w, r0.h), (120, 80), "a 1x snip goes at its own size");
            let mut out = String::new();
            assert_eq!(editor_probe(&mut a, "modal", &mut out, 64), 0);
            assert_eq!(out, "snip");

            // A contact on the page moves it (not the panel, not the bar).
            let (gx, gy) = ((r0.x + 10) as f32, (r0.y + 10) as f32);
            assert!(snip_down(&mut a, &down(gx, gy), false));
            snip_pointer(&mut a, 1, &mov(gx - 100.0, gy - 200.0));
            snip_pointer(&mut a, 2, &up(gx - 100.0, gy - 200.0));
            let r1 = ed_ref(&a).snip.place_rect;
            assert_eq!((r1.x, r1.y, r1.w, r1.h), (r0.x - 100, r0.y - 200, 120, 80));
            assert_eq!(ed_ref(&a).owner, Owner::None);

            // Larger, then Smaller, about its middle.
            tap_bar(&mut a, "larger");
            let r2 = ed_ref(&a).snip.place_rect;
            assert_eq!((r2.w, r2.h), (150, 100));
            tap_bar(&mut a, "smaller");
            let r3 = ed_ref(&a).snip.place_rect;
            assert_eq!((r3.w, r3.h), (120, 80));
            assert!((r3.x + r3.w / 2 - (r1.x + r1.w / 2)).abs() <= 1);

            // Place: the page's paper is a picture with the box on it, listed as placing's.
            tap_bar(&mut a, "place");
            assert_eq!(probe(&mut a, "mode"), "off");
            let k = ed_ref(&a).open_page().unwrap().paper;
            assert!(paper_is_image(k) && !paper_is_document(k), "a placed page is on a picture no document count takes");
            let nbi = ed_ref(&a).nb.clone();
            assert_eq!(store_new_page_paper(&nbi, k), nbi.paper, "a page added after it gets the notebook's paper");
            assert!(snip_papers_load(nb_a.id.as_str()).is_empty(), "nothing in the other notebook");
            let nb = ed_ref(&a).nb.id.as_str().to_string();
            assert_eq!(snip_papers_load(&nb), vec![paper_image_id(k)]);
            assert_eq!(a.toast.as_str(), tr("Snip placed. Undo takes it off."));
            assert_eq!(page_px(&a, r3.x + 60, r3.y + 40), 0, "the snip is in the page");
            assert_eq!(page_px(&a, r3.x - 5, r3.y + 40), 255, "and only where it was placed");

            // Undo puts the old paper back.
            undo_redo(&mut a, true);
            assert_eq!(probe(&mut a, "paper"), paper0);
            assert_eq!(page_px(&a, r3.x + 60, r3.y + 40), 255);
            undo_redo(&mut a, false);
            assert_eq!(ed_ref(&a).open_page().unwrap().paper, k);
        });
    }

    #[test]
    fn a_zoomed_snip_goes_at_its_page_size_held_to_the_page() {
        with_temp_root("place-zoom", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 200, 100, 2.0);
            snip_place_begin(&mut a, &file, Some(&SnipMeta { zoom: 2.0, ..source_meta(&nb_a, 1, RECT_EMPTY) }));
            let r = ed_ref(&a).snip.place_rect;
            assert_eq!((r.w, r.h), (100, 50), "a snip taken at 2x goes at half its pixels");
            // Dragged far off the page, it stays on it.
            let (gx, gy) = ((r.x + 5) as f32, (r.y + 5) as f32);
            assert!(snip_down(&mut a, &down(gx, gy), false));
            snip_pointer(&mut a, 1, &mov(gx - 5000.0, gy - 5000.0));
            snip_pointer(&mut a, 2, &up(gx - 5000.0, gy - 5000.0));
            let r = ed_ref(&a).snip.place_rect;
            assert_eq!((r.x, r.y), (0, 0));
            // Larger stops at the page.
            for _ in 0..40 {
                tap_bar(&mut a, "larger");
            }
            let (pgw, pgh) = (ed_ref(&a).pgw, ed_ref(&a).pgh);
            let r = ed_ref(&a).snip.place_rect;
            assert!(r.w <= pgw && r.h <= pgh && r.x >= 0 && r.y >= 0 && r.x + r.w <= pgw && r.y + r.h <= pgh, "{r:?}");
        });
    }

    #[test]
    fn a_long_move_refreshes_where_the_snip_set_out_from() {
        with_temp_root("place-sweep", |_| {
            let (mut a, nb_a, _) = source_app();
            // (wider than its bar, as a snip of a drawing is: the bar under it then covers less than it did)
            let file = write_box_snip(&nb_a, 1000, 200, 1.0);
            snip_place_begin(&mut a, &file, None);
            let start = box_dirty(&a, ed_ref(&a).snip.box_, RECT_EMPTY);
            let r0 = ed_ref(&a).snip.place_rect;
            let (gx, gy) = ((r0.x + 10) as f32, (r0.y + 10) as f32);
            assert!(snip_down(&mut a, &down(gx, gy), false));
            snip_pointer(&mut a, 1, &mov(gx + 200.0, gy - 400.0));
            snip_pointer(&mut a, 1, &mov(gx + 400.0, gy - 800.0));
            a.dirty = RECT_EMPTY;
            snip_pointer(&mut a, 2, &up(gx + 400.0, gy - 800.0));
            assert_ne!(ed_ref(&a).snip.place_rect, r0);
            assert!(ui_refresh_covers(&a, start), "the start was refreshed only fast: {:?} {:?}", a.dirty, start);
            assert!(rect_is_empty(ed_ref(&a).snip.fast_dirty));
        });
    }

    #[test]
    fn cancel_back_and_a_cancelled_move_leave_the_page_as_it_was() {
        with_temp_root("place-cancel", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 60, 60, 1.0);
            let paper0 = probe(&mut a, "paper");
            snip_place_begin(&mut a, &file, None);
            let r0 = ed_ref(&a).snip.place_rect;
            assert!(snip_down(&mut a, &down((r0.x + 5) as f32, (r0.y + 5) as f32), false));
            snip_pointer(&mut a, 1, &mov((r0.x + 205) as f32, (r0.y + 5) as f32));
            snip_cancel(&mut a);
            assert_eq!(ed_ref(&a).snip.place_rect, r0, "a cancelled contact puts it back");
            assert_eq!(probe(&mut a, "mode"), "placing");
            tap_bar(&mut a, "cancel");
            assert_eq!(probe(&mut a, "mode"), "off");
            assert_eq!(probe(&mut a, "paper"), paper0);

            snip_place_begin(&mut a, &file, None);
            assert!(snip_back(&mut a));
            assert_eq!(probe(&mut a, "mode"), "off");
            assert_eq!(probe(&mut a, "paper"), paper0);
            assert!(ed_ref(&a).snip.place.is_none(), "the pixels go with the mode");
        });
    }

    #[test]
    fn an_imported_page_is_refused_a_placed_one_takes_another() {
        with_temp_root("place-refuse", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 60, 60, 1.0);
            // A page on a document's picture placing did not make: refused, nothing changes.
            let k = paper_image(PAPER_ROLE_DOCUMENT, 0x00abcd);
            let was = ed_ref(&a).open_page().unwrap().paper;
            ed(&mut a).open_page_mut().unwrap().paper = k;
            snip_place_begin(&mut a, &file, None);
            assert_eq!(probe(&mut a, "mode"), "off");
            assert_eq!(a.toast.as_str(), tr("Snips can't go onto an imported page."));
            ed(&mut a).open_page_mut().unwrap().paper = was;

            // A placed page takes a second snip, over the first.
            snip_place_begin(&mut a, &file, None);
            let r1 = ed_ref(&a).snip.place_rect;
            tap_bar(&mut a, "place");
            let k1 = ed_ref(&a).open_page().unwrap().paper;
            app_toast_dismiss(&mut a);
            snip_place_begin(&mut a, &file, None);
            assert_eq!(probe(&mut a, "mode"), "placing");
            let r = ed_ref(&a).snip.place_rect;
            assert!(snip_down(&mut a, &down((r.x + 5) as f32, (r.y + 5) as f32), false));
            snip_pointer(&mut a, 1, &mov((r.x + 305) as f32, (r.y + 5) as f32));
            snip_pointer(&mut a, 2, &up((r.x + 305) as f32, (r.y + 5) as f32));
            let r2 = ed_ref(&a).snip.place_rect;
            tap_bar(&mut a, "place");
            let k2 = ed_ref(&a).open_page().unwrap().paper;
            assert_ne!(k1, k2);
            assert_eq!(page_px(&a, r1.x + 30, r1.y + 30), 0, "the first snip stays");
            assert_eq!(page_px(&a, r2.x + 30, r2.y + 30), 0, "the second is beside it");
            let nb = ed_ref(&a).nb.id.as_str().to_string();
            assert_eq!(snip_papers_load(&nb), vec![paper_image_id(k1), paper_image_id(k2)]);
        });
    }

    #[test]
    fn a_zotero_pdf_and_a_read_only_page_are_refused() {
        with_temp_root("place-zotero", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 60, 60, 1.0);
            ed(&mut a).zotero_src = Some(Default::default());
            snip_place_begin(&mut a, &file, None);
            assert_eq!(probe(&mut a, "mode"), "off");
            assert_eq!(a.toast.as_str(), tr("Snips can't go onto a Zotero PDF's pages."));
            ed(&mut a).zotero_src = None;
            ed(&mut a).open_page_mut().unwrap().readonly = true;
            snip_place_begin(&mut a, &file, None);
            assert_eq!(probe(&mut a, "mode"), "off");
        });
    }

    #[test]
    fn the_viewer_place_button_starts_placing() {
        with_temp_root("place-viewer", |_| {
            let (mut a, nb_a, _) = source_app();
            write_box_snip(&nb_a, 60, 60, 1.0);
            snips_open(&mut a);
            let tap = |a: &mut App, name: &str| {
                let (x, y) = crate::snipsheet::snipsheet_point(&ed_ref(a).snip.sheet, name).unwrap_or_else(|| panic!("{name}"));
                assert!(snip_down(a, &down(x, y), false));
                snip_pointer(a, 2, &up(x, y));
            };
            tap(&mut a, "tile.0");
            assert!(ed_ref(&a).snip.sheet.viewer);
            tap(&mut a, "view.place");
            assert!(!ed_ref(&a).snip.sheet.open);
            assert_eq!(probe(&mut a, "mode"), "placing");
        });
    }

    #[test]
    fn a_tap_or_jitter_moves_nothing_the_card_buttons_still_work() {
        with_temp_root("place-slop", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 60, 60, 1.0);
            card_pin(&mut a, &file);
            assert!(!rect_is_empty(ed_ref(&a).snip.card.band));
            snip_place_begin(&mut a, &file, None);
            let r0 = ed_ref(&a).snip.place_rect;
            // A contact far from the snip that jitters a few pixels: no move, no hidden pixels.
            assert!(snip_down(&mut a, &down(300.0, 1800.0), false));
            snip_pointer(&mut a, 1, &mov(303.0, 1802.0));
            assert!(!ed_ref(&a).snip.place_moved);
            snip_pointer(&mut a, 2, &up(303.0, 1802.0));
            assert_eq!(ed_ref(&a).snip.place_rect, r0);
            // The card's Close works while placing: the card goes, placing stays.
            let (cx, cy) = snip_point(ed_ref(&a), "card.close").expect("card close");
            assert!(snip_down(&mut a, &down(cx, cy), false));
            assert!(ed_ref(&a).snip.place_grab.is_none(), "a card button is no grab");
            snip_pointer(&mut a, 2, &up(cx, cy));
            assert!(ed_ref(&a).snip.card.pin.is_none());
            assert_eq!(probe(&mut a, "mode"), "placing");
        });
    }

    #[test]
    fn the_snip_is_never_drawn_over_the_panel_or_the_card() {
        let mut a = test_app();
        {
            let s = ed(&mut a);
            s.snip.card.band = Rect { x: 0, y: 0, w: 1000, h: 200 };
        }
        let pieces = place::place_pieces(ed_ref(&a), Rect { x: 0, y: 0, w: 1000, h: 1400 });
        let panel = ed_ref(&a).panel;
        let band = ed_ref(&a).snip.card.band;
        let area: i32 = pieces.iter().map(|p| p.w * p.h).sum();
        assert_eq!(area, 1000 * 1400 - 1000 * 200 - panel.w * (panel.y + panel.h - 200));
        for p in &pieces {
            assert!(!rect_overlaps(*p, panel) && !rect_overlaps(*p, band), "{p:?}");
        }
    }

    #[test]
    fn a_page_whose_picture_is_gone_says_so() {
        with_temp_root("place-gone", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 60, 60, 1.0);
            ed(&mut a).open_page_mut().unwrap().paper = paper_image(PAPER_ROLE_TEMPLATE, 0x00beef);
            snip_place_begin(&mut a, &file, None);
            assert_eq!(probe(&mut a, "mode"), "placing", "a template page takes a snip");
            tap_bar(&mut a, "place");
            assert_eq!(a.toast.as_str(), tr("Couldn't place the snip: the page's picture is missing."));
            assert_eq!(probe(&mut a, "mode"), "placing", "nothing changed: the snip is still to place");
        });
    }

    #[test]
    fn the_placed_list_keeps_what_it_holds() {
        with_temp_root("place-list", |_| {
            let (a, nb_a, _) = source_app();
            let nb = ed_ref(&a).nb.id.as_str().to_string();
            assert!(snip_papers_add(&nb, 0x12));
            let mut dir = String::new();
            assert_eq!(store_notebook_dir(&nb, &mut dir, 600), 0);
            let path = format!("{dir}/{SNIP_PAPERS_FILE}");
            std::fs::write(&path, "000012\n# a note\n0000ab").unwrap();
            assert!(snip_papers_add(&nb, 0x34));
            assert!(snip_papers_add(&nb, 0x34), "twice is once");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "000012\n# a note\n0000ab\n000034\n");
            assert_eq!(snip_papers_load(&nb), vec![0x12, 0xab, 0x34]);
            assert!(snip_papers_load(nb_a.id.as_str()).is_empty());
        });
    }

    #[test]
    fn a_placed_snip_is_picked_up_and_moved_not_copied() {
        with_temp_root("place-pickup", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 80, 60, 1.0);
            let paper0 = ed_ref(&a).open_page().unwrap().paper;
            snip_place_begin(&mut a, &file, None);
            let r1 = ed_ref(&a).snip.place_rect;
            tap_bar(&mut a, "place");
            let k1 = ed_ref(&a).open_page().unwrap().paper;
            let nb = ed_ref(&a).nb.id.as_str().to_string();
            let rec = snip_placed_find(&nb, paper_image_id(k1)).expect("its record");
            assert_eq!((rec.base, rec.rect, rec.file.as_str()), (paper0, r1, file.as_str()));

            // A tap beside it in Snip mode picks nothing up; a tap on it does, where it is.
            snip_mode_enter(&mut a);
            assert!(snip_down(&mut a, &down((r1.x - 50) as f32, (r1.y + 10) as f32), false));
            snip_pointer(&mut a, 2, &up((r1.x - 50) as f32, (r1.y + 10) as f32));
            assert_eq!(probe(&mut a, "mode"), "armed");
            assert!(snip_down(&mut a, &down((r1.x + 10) as f32, (r1.y + 10) as f32), false));
            snip_pointer(&mut a, 2, &up((r1.x + 10) as f32, (r1.y + 10) as f32));
            assert_eq!(probe(&mut a, "mode"), "placing");
            assert_eq!(ed_ref(&a).snip.place_rect, r1);
            assert_eq!(a.toast.as_str(), tr("Move the snip, then tap Place."));

            // Moved and placed: on the paper it was first placed onto, so the old spot is clean.
            assert!(snip_down(&mut a, &down((r1.x + 10) as f32, (r1.y + 10) as f32), false));
            snip_pointer(&mut a, 1, &mov((r1.x + 10) as f32, (r1.y + 410) as f32));
            snip_pointer(&mut a, 2, &up((r1.x + 10) as f32, (r1.y + 410) as f32));
            let r2 = ed_ref(&a).snip.place_rect;
            assert_eq!(r2.y, r1.y + 400);
            tap_bar(&mut a, "place");
            assert_eq!(page_px(&a, r1.x + 40, r1.y + 30), 255, "the old spot is clean");
            assert_eq!(page_px(&a, r2.x + 40, r2.y + 30), 0, "the snip is in its new spot");
            let k2 = ed_ref(&a).open_page().unwrap().paper;
            let rec2 = snip_placed_find(&nb, paper_image_id(k2)).expect("its record");
            assert_eq!((rec2.base, rec2.rect), (paper0, r2), "still on the first paper");
            // Undo puts it back where it was.
            undo_redo(&mut a, true);
            assert_eq!(ed_ref(&a).open_page().unwrap().paper, k1);
        });
    }

    /// A straight line drawn in Snip mode makes no box; ending on a placed snip, it picks nothing up (only a tap
    /// does), and the page is left as it was.
    #[test]
    fn a_line_drawn_onto_a_placed_snip_picks_nothing_up() {
        with_temp_root("place-line", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 80, 60, 1.0);
            snip_place_begin(&mut a, &file, None);
            let r1 = ed_ref(&a).snip.place_rect;
            tap_bar(&mut a, "place");
            let k1 = ed_ref(&a).open_page().unwrap().paper;
            snip_mode_enter(&mut a);
            let y = (r1.y + r1.h / 2) as f32;
            for (x0, y0) in [((r1.x - 300) as f32, y), ((r1.x + 10) as f32, y + 300.0)] {
                assert!(snip_down(&mut a, &down(x0, y0), false));
                snip_pointer(&mut a, 1, &mov((r1.x + 10) as f32, y));
                snip_pointer(&mut a, 2, &up((r1.x + 10) as f32, y));
                assert_eq!(probe(&mut a, "mode"), "armed", "from {x0},{y0}");
                assert_eq!(ed_ref(&a).open_page().unwrap().paper, k1);
            }
            // A tap there still picks it up.
            assert!(snip_down(&mut a, &down((r1.x + 10) as f32, y), false));
            snip_pointer(&mut a, 2, &up((r1.x + 10) as f32, y));
            assert_eq!(probe(&mut a, "mode"), "placing");
        });
    }

    /// A widget stays over a snip being placed, as the panel and the pinned card do, and its contacts are its own.
    #[test]
    fn a_widget_stays_over_a_snip_being_placed() {
        static DEF: crate::widgets::WidgetDef = crate::widgets::WidgetDef {
            id: "test.snip-over",
            name: "Over",
            icon: IconKind::None,
            default_w: 400.0,
            default_h: 300.0,
            min_w: 400.0,
            min_h: 300.0,
            max_w: 400.0,
            max_h: 300.0,
            resizable: false,
            version: "",
            author: "",
            description: "",
        };
        with_temp_root("place-widget", |_| {
            let (mut a, nb_a, _) = source_app();
            let file = write_box_snip(&nb_a, 80, 60, 1.0);
            snip_place_begin(&mut a, &file, None);
            let on = ed_ref(&a).snip.box_;
            let mut f = crate::widgets::WidgetFrame::new(&DEF);
            f.layout.x = on.x + on.w / 2;
            f.layout.y = on.y + on.h / 2;
            ed(&mut a).widgets.frames.push(f);
            let w = ed_ref(&a).widgets.frames[0].rect();
            let area = Rect { x: 0, y: 0, w: a.w, h: a.h };
            for p in place::place_pieces(ed_ref(&a), area) {
                assert!(!rect_overlaps(p, w), "{p:?} is under the widget {w:?}");
            }
            // A contact on the widget is not the snip's: it is not grabbed and does not move.
            let (x, y) = ((w.x + 10) as f32, (w.y + 10) as f32);
            assert!(rect_contains(on, x as i32, y as i32), "the widget is over the snip there");
            assert!(!snip_down(&mut a, &down(x, y), false));
            assert!(ed_ref(&a).snip.place_grab.is_none());
            assert_eq!(probe(&mut a, "mode"), "placing");
        });
    }
}

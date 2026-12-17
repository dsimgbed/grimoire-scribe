//! snipsheet.rs: the Snips tray and viewer (fork: Snip).
//!
//! Structure mirrors `stickersheet.rs`: tiles newest first in the Paper sheet's rect and grid,
//! previews decoded and downsampled one per tick while no contact is down, Edit with Rename
//! (keyboard) and Delete (with confirmation for 2+), plus a full-sheet viewer with Pin, Place
//! (phase B: onto the open page), Go to source and Close.

use crate::prelude::*;

/// Minimum interval (ms) between batched tile-preview refreshes while a page of previews loads.
const SHOW_MS: u32 = 300;

pub const SN_HIT_TILE: i32 = 1;
pub const SN_HIT_PREV: i32 = 2;
pub const SN_HIT_NEXT: i32 = 3;
pub const SN_HIT_CANCEL: i32 = 4;
pub const SN_HIT_EDIT: i32 = 5;
pub const SN_HIT_RENAME: i32 = 6;
pub const SN_HIT_DELETE: i32 = 7;
pub const SN_HIT_ASK_DELETE: i32 = 8;
pub const SN_HIT_ASK_KEEP: i32 = 9;
pub const SN_HIT_VIEW_PIN: i32 = 10;
pub const SN_HIT_VIEW_SOURCE: i32 = 11;
pub const SN_HIT_VIEW_CLOSE: i32 = 12;
/// Viewer's Place (phase B): puts the snip onto the open page's paper.
pub const SN_HIT_VIEW_PLACE: i32 = 13;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnResult {
    #[default]
    None,
    /// Sheet redrawn (page turn, viewer open/close, Edit toggle, tile chosen, keyboard opened,
    /// delete confirmation or delete completed): refresh `*dirty`.
    Changed,
    /// Rename's keyboard closed: recompose and refresh `*dirty` (covers page beside the sheet).
    Redraw,
    /// Cancel, Back from tray, or tap outside the sheet: closed.
    Cancel,
    /// Viewer's Pin tapped: file name is in `s.picked_file`.
    Pin,
    /// Viewer's Go to source tapped: metadata is in `s.picked_meta`.
    Source,
    /// Viewer's Place tapped (phase B): file name in `s.picked_file`, metadata in `s.picked_meta`.
    Place,
}

#[derive(Clone, Debug, Default)]
enum Preview {
    /// Not decoded yet (or freed when its page is off-screen).
    #[default]
    Waiting,
    /// Decoded and downsampled grayscale preview for the tile.
    Ready(Canvas),
    /// Could not read or decode: tile is crossed out with `IconKind::Ban`.
    Failed(SnipErr),
}

#[derive(Clone, Debug, Default)]
pub struct SnipSheet {
    pub open: bool,
    pub viewer: bool,
    /// Sheet rect on screen as last drawn.
    pub rect: Rect,
    pub hits: HitList,
    pub press: Press,
    /// Button or tile currently inverted while pressed (`app_press_feedback`).
    pub pressed: Option<Rect>,
    /// Snips library newest first (`snips_list`).
    pub list: Vec<SnipEntry>,
    pub page: i32,
    pub pages: i32,
    pub per: i32,
    /// Edit mode: tapping tiles selects them for Rename or Delete.
    pub edit: bool,
    pub chosen: Vec<String>,
    /// Delete confirmation dialog is up (for > 1 chosen snips).
    pub asking: bool,
    /// Rename's on-screen keyboard.
    pub kb: Keyboard,
    /// File name handed back on `SnResult::Pin` (or `Source`).
    pub picked_file: String,
    /// Source metadata handed back on `SnResult::Source` (or `Pin`).
    pub picked_meta: Option<SnipMeta>,
    /// Last successful rename `(old_file, new_file)` for `editor/snip.rs` to keep a pinned card in sync.
    pub renamed: Option<(String, String)>,
    /// Files moved to trash in the last delete for `editor/snip.rs` to unpin if pinned.
    pub deleted: Vec<String>,

    previews: Vec<Preview>,
    /// Cached `Option<SnipMeta>` per entry (`None` = not read yet).
    metas: Vec<Option<Option<SnipMeta>>>,
    tile: (i32, i32),
    fresh: Rect,
    shown_at: u32,
    ask_rect: Rect,
    swallow: bool,
    renaming: String,
    on_kb: bool,
    row: Rect,

    /// Viewer state (valid while `viewer == true`).
    view_file: String,
    view_name: String,
    view_canvas: Option<Canvas>,
    view_meta: Option<SnipMeta>,
}

fn snip_err_name(e: SnipErr) -> &'static str {
    match e {
        SnipErr::Full => "full",
        SnipErr::Write => "write",
        SnipErr::NotRead => "not-read",
        SnipErr::TooLarge => "too-large",
    }
}

/// Formats a snip's source line for tiles and the viewer: `"Moby Dick · p. 41"`.
fn source_line(m: &SnipMeta) -> String {
    let nb = crate::stickers::sticker_name_shown(&m.nbname);
    if nb.is_empty() {
        // TRANSLATORS: a snip's source line when its notebook has no title: the 1-based page number only
        // (e.g. "p. 41"). Cut short to the tile.
        cformat!(tr("p. %d"), m.pageno)
    } else {
        // TRANSLATORS: a snip's source line under its tile and in the viewer: %s is the notebook
        // title, %d is the 1-based page number (e.g. "Moby Dick · p. 41"). Cut short to the tile.
        cformat!(tr("%s · p. %d"), nb.as_str(), m.pageno)
    }
}

fn viewer_clear(s: &mut SnipSheet) {
    s.viewer = false;
    s.view_file.clear();
    s.view_name.clear();
    s.view_canvas = None;
    s.view_meta = None;
}

/// Opens the Snips tray on the current library, starting at page 0.
pub fn snipsheet_open(s: &mut SnipSheet) {
    let list = snips_list();
    let n = list.len();
    *s = SnipSheet {
        open: true,
        list,
        previews: vec![Preview::Waiting; n],
        metas: vec![None; n],
        pages: 1,
        ..Default::default()
    };
    qlog!("snips: the sheet opened on %d snips", s.list.len() as i32);
}

/// Closes the sheet and releases its list, previews, and viewer buffer.
pub fn snipsheet_close(s: &mut SnipSheet) {
    *s = SnipSheet::default();
}

// Reloads the list after a rename or delete, keeping existing previews and cached metadata for
// entries still present (`carried` maps old file -> new file on rename).
fn reload(s: &mut SnipSheet, carried: Option<(&str, &str)>) {
    let old: Vec<(String, Preview, Option<Option<SnipMeta>>)> = s
        .list
        .drain(..)
        .map(|e| e.file)
        .zip(s.previews.drain(..))
        .zip(s.metas.drain(..))
        .map(|((f, p), m)| (f, p, m))
        .collect();
    s.list = snips_list();
    s.previews = Vec::with_capacity(s.list.len());
    s.metas = Vec::with_capacity(s.list.len());
    for e in &s.list {
        let was = carried.filter(|(_, to)| *to == e.file).map_or(e.file.as_str(), |(from, _)| from);
        if let Some((_, p, m)) = old.iter().find(|(f, _, _)| f == was) {
            s.previews.push(p.clone());
            s.metas.push(m.clone());
        } else {
            s.previews.push(Preview::Waiting);
            s.metas.push(None);
        }
    }
    let list = &s.list;
    s.chosen.retain(|f| list.iter().any(|e| e.file == *f));
    if s.list.is_empty() {
        s.edit = false;
    }
}

// Reads and downsamples one snip for its tile preview (pictures, not lines, via `canvas_downsample`).
fn render_preview(file: &str, tw: i32, th: i32) -> (Preview, Option<SnipMeta>) {
    let (full, meta) = match snip_read(file) {
        Ok(v) => v,
        Err(e) => return (Preview::Failed(e), None),
    };
    if full.w <= 0 || full.h <= 0 || tw <= 0 || th <= 0 {
        return (Preview::Failed(SnipErr::NotRead), meta);
    }
    let sc = (tw as f32 / full.w as f32).min(th as f32 / full.h as f32).min(1.0);
    if sc >= 1.0 {
        return (Preview::Ready(full), meta);
    }
    let (pw, ph) = (((full.w as f32 * sc) as i32).max(1), ((full.h as f32 * sc) as i32).max(1));
    let mut small = Canvas::default();
    if canvas_init(&mut small, pw, ph) != 0 {
        return (Preview::Failed(SnipErr::NotRead), meta);
    }
    canvas_downsample(&mut small, &full);
    (Preview::Ready(small), meta)
}

// One line of text centred inside `lr`, or left-aligned and truncated with `font_draw_left_name`.
fn draw_line_fit(c: &mut Canvas, px: f32, lr: Rect, text: &str, ink: u8) {
    if text.is_empty() || lr.w <= 0 || lr.h <= 0 {
        return;
    }
    let w = font_measure(FontFace::Regular, px, text);
    if w < lr.w {
        font_draw_left_name(c, FontFace::Regular, px, Rect { x: lr.x + (lr.w - w) / 2, w: w + 1, ..lr }, text, ink);
    } else {
        font_draw_left_name(c, FontFace::Regular, px, lr, text, ink);
    }
}

// Two lines under a tile: the cleaned snip name, then its source ("Moby Dick · p. 41").
fn tile_labels(c: &mut Canvas, tr: Rect, name: &str, source: Option<&str>) {
    let lr1 = Rect { x: tr.x, y: tr.y + tr.h + ui_px(8.0), w: tr.w, h: ui_px(44.0) };
    draw_line_fit(c, ui_small_size() * 0.85, lr1, name, 0);
    if let Some(src) = source {
        let lr2 = Rect { x: tr.x, y: tr.y + tr.h + ui_px(52.0), w: tr.w, h: ui_px(38.0) };
        draw_line_fit(c, ui_small_size() * 0.72, lr2, src, 80);
    }
}

fn tile_sign(c: &mut Canvas, tr: Rect, icon: IconKind) {
    let s = tr.w / 4;
    ui_icon(c, icon, Rect { x: tr.x + (tr.w - s) / 2, y: tr.y + (tr.h - s) / 2, w: s, h: s }, 170);
}

fn draw_tile(s: &mut SnipSheet, c: &mut Canvas, k: usize, tr: Rect) {
    canvas_fill(c, tr, 255);
    match &s.previews[k] {
        Preview::Ready(pv) => {
            let (x, y) = (tr.x + (tr.w - pv.w) / 2, tr.y + (tr.h - pv.h) / 2);
            canvas_blit(c, pv, Rect { x: 0, y: 0, w: pv.w, h: pv.h }, x, y);
        }
        Preview::Waiting => tile_sign(c, tr, IconKind::Hourglass),
        Preview::Failed(_) => tile_sign(c, tr, IconKind::Ban),
    }
    let chosen = s.edit && s.chosen.contains(&s.list[k].file);
    ui_frame(c, tr, ui_px(12.0), 0, false, if chosen { ui_px(9.0) } else { ui_px(3.0) });
    if chosen {
        let m = ui_px(64.0);
        let cr = Rect { x: tr.x + tr.w - m - ui_px(14.0), y: tr.y + ui_px(14.0), w: m, h: m };
        ui_frame(c, cr, m / 2, 0, true, 0);
        ui_icon(c, IconKind::Check, rect_inflate(cr, -ui_px(10.0)), 255);
    }
    let name = snip_name_shown(&s.list[k].file);
    let src = s.metas[k].as_ref().and_then(|m| m.as_ref()).map(source_line);
    tile_labels(c, tr, &name, src.as_deref());
    hits_add(&mut s.hits, Rect { x: tr.x, y: tr.y, w: tr.w, h: tr.h + ui_px(94.0) }, SN_HIT_TILE, k as i32);
}

fn cell(in_: Rect, g: &PaperGrid, gap: i32, k: i32) -> Rect {
    let gridw = g.cols * g.tw + (g.cols - 1) * gap;
    Rect {
        x: in_.x + (in_.w - gridw) / 2 + (k % g.cols) * (g.tw + gap),
        y: in_.y + (k / g.cols) * g.cell_h,
        w: g.tw,
        h: g.th,
    }
}

fn draw_empty(c: &mut Canvas, r: Rect) {
    let pad = ui_px(40.0);
    let w = Rect { x: r.x + pad, y: r.y + ui_px(40.0), w: r.w - 2 * pad, h: ui_px(100.0) };
    // TRANSLATORS: the heading of the Snips sheet when no snips have been captured yet (1560 px at 64 px in bold,
    // sideways 2180).
    font_draw_centered(c, FontFace::Bold, ui_title_size(), w, tr("No snips yet"), 0);
    // TRANSLATORS: under it, how to capture a first snip, centred (up to 4 lines of 1560 px at 44 px, sideways 2180):
    // Select and Save as the tool picker and Snip mode's bar name them.
    let text = tr("Hold Select in the tool picker, drag a box over the page, then tap Save. Your snips wait here for any notebook.");
    let line = ui_px(62.0);
    let n = clampi(font_wrap_lines(FontFace::Regular, ui_text_size(), text, w.w, None), 1, 4);
    font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect { x: w.x, y: w.y + ui_px(150.0), w: w.w, h: n * line }, text, 4, line, true, 0);
}

fn draw_viewer(s: &mut SnipSheet, a: &mut App) -> Rect {
    let mut g = PaperGrid::default();
    s.rect = paper_sheet_rect(a, &mut g);
    let c = &mut a.screen;
    let in_ = ui_sheet(c, s.rect, &s.view_name);
    let bh = ui_px(140.0);
    let by = in_.y + in_.h - bh;
    s.row = Rect { x: in_.x, y: by, w: in_.w, h: bh };

    let mut pic_top = in_.y;
    if let Some(m) = &s.view_meta {
        let src = source_line(m);
        let sr = Rect { x: in_.x, y: in_.y, w: in_.w, h: ui_px(52.0) };
        draw_line_fit(c, ui_small_size(), sr, &src, 80);
        pic_top = sr.y + sr.h + ui_px(16.0);
    }

    let pic_box = Rect { x: in_.x, y: pic_top, w: in_.w, h: (by - ui_px(24.0) - pic_top).max(1) };
    canvas_fill(c, pic_box, 255);
    if let Some(pic) = &s.view_canvas {
        let inner = rect_inflate(pic_box, -ui_px(4.0));
        if pic.w > 0 && pic.h > 0 && inner.w > 0 && inner.h > 0 {
            canvas_blit_fit(c, pic, inner);
            let sc = (inner.w as f32 / pic.w as f32).min(inner.h as f32 / pic.h as f32);
            let fw = ((pic.w as f32 * sc) as i32).max(1);
            let fh = ((pic.h as f32 * sc) as i32).max(1);
            let fitted = Rect { x: inner.x + (inner.w - fw) / 2, y: inner.y + (inner.h - fh) / 2, w: fw, h: fh };
            ui_frame(c, fitted, 0, 0, false, ui_px(2.0));
        }
    }

    // TRANSLATORS: button in the Snips viewer (about 300 px at 44 px): pins the snip as a card over the page.
    let lbl_pin = c_("snip", "Pin");
    // TRANSLATORS: button in the Snips viewer (about 300 px at 44 px): puts the snip onto the open page, where it is
    // moved and sized before it becomes part of the page's paper.
    let lbl_place = c_("snip", "Place");
    // TRANSLATORS: button in the Snips viewer (about 380-480 px at 44 px): opens the source notebook and page.
    let lbl_src = tr("Go to source");
    // TRANSLATORS: button in the Snips viewer (about 300 px at 44 px): closes the viewer back to the Snips tray.
    let lbl_close = tr("Close");
    let gap = ui_px(24.0);
    let avail = (in_.w - 3 * gap).max(4);
    let quarter = avail / 4;
    // Go to source has the longest label: it takes what it needs (up to half the row), the other three share the rest.
    let n_src = ui_button_need_w(bh, IconKind::None, lbl_src, ButtonStyle::Plain);
    let w_src = quarter.max(n_src).min(avail / 2);
    let rest = (avail - w_src).max(3);
    let w_pin = rest / 3;
    let w_place = rest / 3;
    let w_cls = rest - w_pin - w_place;

    let r_pin = Rect { x: in_.x, y: by, w: w_pin, h: bh };
    let r_place = Rect { x: r_pin.x + w_pin + gap, y: by, w: w_place, h: bh };
    let r_src = Rect { x: r_place.x + w_place + gap, y: by, w: w_src, h: bh };
    let r_cls = Rect { x: r_src.x + w_src + gap, y: by, w: w_cls, h: bh };

    let has_meta = s.view_meta.is_some();
    ui_button(c, r_pin, IconKind::None, lbl_pin, ButtonStyle::Primary);
    ui_button(c, r_place, IconKind::None, lbl_place, ButtonStyle::Plain);
    ui_button(c, r_src, IconKind::None, lbl_src, if has_meta { ButtonStyle::Plain } else { ButtonStyle::Disabled });
    ui_button(c, r_cls, IconKind::None, lbl_close, ButtonStyle::Plain);

    hits_add(&mut s.hits, r_pin, SN_HIT_VIEW_PIN, 0);
    hits_add(&mut s.hits, r_place, SN_HIT_VIEW_PLACE, 0);
    if has_meta {
        hits_add(&mut s.hits, r_src, SN_HIT_VIEW_SOURCE, 0);
    }
    hits_add(&mut s.hits, r_cls, SN_HIT_VIEW_CLOSE, 0);
    s.rect
}

/// Draws the Snips sheet (tray or viewer, plus any delete question or rename keyboard) into `a.screen`.
pub fn snipsheet_draw(s: &mut SnipSheet, a: &mut App) -> Rect {
    hits_clear(&mut s.hits);
    s.pressed = None;
    if s.viewer {
        return draw_viewer(s, a);
    }
    let mut g = PaperGrid::default();
    s.rect = paper_sheet_rect(a, &mut g);
    let c = &mut a.screen;
    let title = if s.list.is_empty() {
        // TRANSLATORS: the title of the Snips sheet when it holds no snips yet (1560 px at 64 px).
        tr("Snips").to_string()
    } else {
        // TRANSLATORS: the title of the Snips sheet with how many snips the library holds, %d from 1 to 500
        // (about 1100 px at 64 px: Edit stands at the title's right).
        cformat!(tr("Snips (%d)"), s.list.len() as i32)
    };
    let in_ = ui_sheet(c, s.rect, &title);
    if !s.list.is_empty() {
        let (th, top, side) = if ui_theme() == UiTheme::Gothic {
            (ui_px(130.0), ui_px(24.0), ui_px(44.0))
        } else {
            (ui_px(120.0), ui_px(16.0), ui_px(36.0))
        };
        let label = if s.edit { tr("Done") } else { tr("Edit") };
        let eh = th - 2 * top + ui_px(4.0);
        let ew = ui_px(300.0).max(ui_button_need_w(eh, IconKind::None, label, ButtonStyle::Plain)).min(s.rect.w / 3);
        let er = Rect { x: s.rect.x + s.rect.w - side - ew, y: s.rect.y + top, w: ew, h: eh };
        ui_button(c, er, IconKind::None, label, if s.edit { ButtonStyle::Selected } else { ButtonStyle::Plain });
        hits_add(&mut s.hits, er, SN_HIT_EDIT, 0);
    }
    let gap = paper_label_gap(g.cols, g.tw, in_.w);
    s.per = (g.cols * g.rows).max(1);
    s.pages = ((s.list.len() as i32 + s.per - 1) / s.per).max(1);
    s.page = clampi(s.page, 0, s.pages - 1);
    s.tile = (g.tw, g.th);
    let (bw, bh) = (ui_px(380.0), ui_px(140.0));
    let by = in_.y + in_.h - bh;
    s.row = Rect { x: in_.x, y: by, w: in_.w, h: bh };

    let edit_w = if s.edit { (2 * bw + ui_px(20.0)).min(in_.w * 3 / 5) } else { 0 };
    if s.edit {
        let w = (edit_w - ui_px(20.0)) / 2;
        let rn = Rect { x: in_.x, y: by, w, h: bh };
        let dl = Rect { x: in_.x + w + ui_px(20.0), y: by, w, h: bh };
        let n = s.chosen.len();
        ui_button(c, rn, IconKind::None, tr("Rename"), if n == 1 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        ui_button(c, dl, IconKind::None, tr("Delete"), if n >= 1 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        if n == 1 {
            hits_add(&mut s.hits, rn, SN_HIT_RENAME, 0);
        }
        if n >= 1 {
            hits_add(&mut s.hits, dl, SN_HIT_DELETE, 0);
        }
    } else {
        let cancel = Rect { x: in_.x + in_.w - bw, y: by, w: bw, h: bh };
        ui_button(c, cancel, IconKind::None, tr("Cancel"), ButtonStyle::Plain);
        hits_add(&mut s.hits, cancel, SN_HIT_CANCEL, 0);
    }

    // Only the previews of the tiles on screen stay in memory; metadata stays cached.
    let first = s.page * s.per;
    for k in 0..s.previews.len() as i32 {
        if (k < first || k >= first + s.per) && matches!(s.previews[k as usize], Preview::Ready(_)) {
            s.previews[k as usize] = Preview::Waiting;
        }
    }
    if s.list.is_empty() {
        draw_empty(c, Rect { x: in_.x, y: in_.y, w: in_.w, h: by - in_.y });
        draw_over(s, a);
        return s.rect;
    }
    let mut k = 0;
    while k < s.per && ((first + k) as usize) < s.list.len() {
        draw_tile(s, c, (first + k) as usize, cell(in_, &g, gap, k));
        k += 1;
    }
    if s.pages > 1 {
        let pw = ui_px(220.0);
        let other = if s.edit { edit_w } else { bw };
        let mut lw = ui_px(440.0).min(in_.w - other - ui_px(30.0) - 2 * pw).max(0);
        let mut pl = String::new();
        csnprintf!(&mut pl, 96, tr("Page %d of %d"), s.page + 1, s.pages);
        if font_measure(FontFace::Bold, ui_text_size(), &pl) > lw {
            lw = 0;
        }
        let x0 = if s.edit { in_.x + in_.w - 2 * pw - lw } else { in_.x };
        let pr = Rect { x: x0, y: by, w: pw, h: bh };
        let lr = Rect { x: pr.x + pw, y: by, w: lw, h: bh };
        let nr = Rect { x: lr.x + lw, y: by, w: pw, h: bh };
        ui_button(c, pr, IconKind::Prev, "", if s.page > 0 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        ui_button(c, nr, IconKind::Next, "", if s.page < s.pages - 1 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        if s.page > 0 {
            hits_add(&mut s.hits, pr, SN_HIT_PREV, 0);
        }
        if s.page < s.pages - 1 {
            hits_add(&mut s.hits, nr, SN_HIT_NEXT, 0);
        }
        if lw > 0 {
            font_draw_centered(c, FontFace::Bold, ui_text_size(), lr, &pl, 0);
        }
    }
    draw_over(s, a);
    s.rect
}

fn draw_over(s: &mut SnipSheet, a: &mut App) {
    if s.asking {
        draw_question(s, &mut a.screen);
    }
    if s.kb.open {
        let screen = Rect { x: 0, y: 0, w: a.w, h: a.h };
        keyboard_draw(&mut s.kb, &mut a.screen, screen);
        a.toast_floor = s.kb.area.y;
    }
}

fn draw_question(s: &mut SnipSheet, c: &mut Canvas) {
    let n = s.chosen.len() as i64;
    let w = ui_px(1100.0).min(s.rect.w - ui_px(80.0));
    let h = ui_px(420.0);
    let q = Rect { x: s.rect.x + (s.rect.w - w) / 2, y: s.rect.y + (s.rect.h - h) / 2, w, h };
    s.ask_rect = q;
    let in_ = ui_sheet(c, q, "");
    // TRANSLATORS: the question before the snips chosen on the Snips sheet go to Grimoire's trash (more than
    // one: %d from 2), up to 2 lines of about 1000 px at 44 px; Files' Trash can restore them.
    let text = cformat!(ng_("Delete %d snip?", "Delete %d snips?", n), n as i32);
    let (bw, bh) = ((in_.w - ui_px(30.0)) / 2, ui_px(130.0));
    let line = ui_px(62.0);
    let tr_ = Rect { x: in_.x, y: in_.y, w: in_.w, h: in_.h - bh - ui_px(20.0) };
    let lines = clampi(font_wrap_lines(FontFace::Bold, ui_text_size(), &text, tr_.w, None), 1, 2);
    let ty = tr_.y + (tr_.h - lines * line) / 2;
    font_draw_wrapped(c, FontFace::Bold, ui_text_size(), Rect { x: tr_.x, y: ty, w: tr_.w, h: lines * line }, &text, 2, line, true, 0);
    let by = in_.y + in_.h - bh;
    let keep = Rect { x: in_.x, y: by, w: bw, h: bh };
    let del = Rect { x: in_.x + in_.w - bw, y: by, w: bw, h: bh };
    ui_button(c, keep, IconKind::None, tr("Keep them"), ButtonStyle::Plain);
    ui_button(c, del, IconKind::None, tr("Delete"), ButtonStyle::Primary);
    hits_add(&mut s.hits, keep, SN_HIT_ASK_KEEP, 0);
    hits_add(&mut s.hits, del, SN_HIT_ASK_DELETE, 0);
}

fn rename_open(s: &mut SnipSheet, a: &mut App) -> Rect {
    let Some(e) = s.chosen.first().and_then(|f| s.list.iter().find(|e| e.file == *f)) else { return RECT_EMPTY };
    let (file, name) = (e.file.clone(), snip_name_shown(&e.file));
    keyboard_open(&mut s.kb, c_("keyboard", "Name"), name.as_bytes());
    let screen = Rect { x: 0, y: 0, w: a.w, h: a.h };
    s.kb.area = keyboard_modal_rect(screen);
    s.renaming = file;
    s.on_kb = false;
    draw_over(s, a);
    s.kb.area
}

fn rename_close(s: &mut SnipSheet, a: &mut App, dirty: &mut Rect) -> SnResult {
    let area = s.kb.area;
    keyboard_close(&mut s.kb);
    s.kb.open = false;
    s.renaming.clear();
    s.on_kb = false;
    snipsheet_draw(s, a);
    *dirty = rect_union(s.rect, area);
    SnResult::Redraw
}

fn rename_done(s: &mut SnipSheet, a: &mut App, dirty: &mut Rect) -> SnResult {
    let typed = s.kb.text.as_str().to_string();
    let from = s.renaming.clone();
    match snip_rename(&from, &typed) {
        Ok(Some(to)) => {
            reload(s, Some((&from, &to)));
            s.renamed = Some((from, to.clone()));
            s.chosen = vec![to];
            rename_close(s, a, dirty)
        }
        Ok(None) => rename_close(s, a, dirty),
        Err(e) if e.keep_typing => {
            s.kb.open = true;
            draw_over(s, a);
            *dirty = s.kb.area;
            app_toast(a, &e.text, 3000);
            SnResult::Changed
        }
        Err(e) => {
            app_toast(a, &e.text, 3000);
            reload(s, None);
            rename_close(s, a, dirty)
        }
    }
}

fn delete_chosen(s: &mut SnipSheet, a: &mut App, dirty: &mut Rect) -> SnResult {
    let files = std::mem::take(&mut s.chosen);
    let mut moved = 0;
    let mut failed = false;
    s.deleted.clear();
    for f in &files {
        match snip_trash(f) {
            Ok(_) => {
                moved += 1;
                s.deleted.push(f.clone());
            }
            Err(e) => {
                failed = true;
                qlog!("snips: one was not moved to the trash (%s)", &format!("{e:?}"));
            }
        }
    }
    s.asking = false;
    reload(s, None);
    snipsheet_draw(s, a);
    *dirty = s.rect;
    let place = crate::stickers::sticker_trash_label();
    let text = if failed {
        tr("Couldn't move to trash.").to_string()
    } else if moved == 1 {
        cformat!(tr("Moved to %s"), place.as_str())
    } else {
        // TRANSLATORS: a toast: the snips chosen on the Snips sheet went to Grimoire's trash (%d from 2; %s the
        // trash, "grimoire/trash"), one line of about 1700 px at 44 px in bold.
        cformat!(ng_("Moved %d snip to %s", "Moved %d snips to %s", moved as i64), moved, place.as_str())
    };
    app_toast(a, &text, 3000);
    SnResult::Changed
}

/// Back on the sheet: viewer → tray → closed (and in Edit: keyboard → delete question → Edit → closed).
pub fn snipsheet_back(s: &mut SnipSheet, a: &mut App, dirty: &mut Rect) -> SnResult {
    *dirty = RECT_EMPTY;
    if !s.open {
        return SnResult::None;
    }
    s.swallow = false;
    if s.viewer {
        viewer_clear(s);
        snipsheet_draw(s, a);
        *dirty = s.rect;
        return SnResult::Changed;
    }
    if s.kb.open {
        return rename_close(s, a, dirty);
    }
    if s.asking || s.edit {
        if s.asking {
            s.asking = false;
        } else {
            s.edit = false;
            s.chosen.clear();
        }
        snipsheet_draw(s, a);
        *dirty = s.rect;
        return SnResult::Changed;
    }
    s.open = false;
    *dirty = s.rect;
    SnResult::Cancel
}

/// Pointer handler (phase 0 down / 1 move / 2 up) for the Snips sheet.
pub fn snipsheet_pointer(s: &mut SnipSheet, a: &mut App, phase: i32, ev: &InEvent, dirty: &mut Rect) -> SnResult {
    *dirty = RECT_EMPTY;
    if !s.open {
        return SnResult::None;
    }
    let (x, y, t) = (ev.x, ev.y, ev.t_ms);
    if s.kb.open {
        if phase == 0 {
            s.on_kb = a.kb_inject.is_some() || rect_contains(s.kb.area, x as i32, y as i32);
        }
        if s.on_kb {
            let mut kb = s.kb;
            let r = app_keyboard_pointer(a, &mut kb, phase, ev);
            s.kb = kb;
            return match r {
                KbResult::Done => rename_done(s, a, dirty),
                KbResult::Cancel => rename_close(s, a, dirty),
                _ => SnResult::None,
            };
        }
        return if phase == 2 { rename_close(s, a, dirty) } else { SnResult::None };
    }
    if s.swallow {
        if phase == 2 {
            s.swallow = false;
        }
        return SnResult::None;
    }
    if phase == 0 && s.asking && !app_asked_seen(a, ev) {
        s.swallow = true;
        return SnResult::None;
    }
    let find = |s: &SnipSheet, x: f32, y: f32| {
        hits_find(&s.hits, x, y).filter(|h| !s.asking || h.id == SN_HIT_ASK_DELETE || h.id == SN_HIT_ASK_KEEP).copied()
    };
    if phase == 0 {
        press_begin(&mut s.press, x, y, t);
        if let Some(h) = find(s, x, y).filter(|_| rect_contains(s.rect, x as i32, y as i32)) {
            app_press_feedback(a, h.r);
            s.pressed = Some(h.r);
        }
        return SnResult::None;
    }
    press_move(&mut s.press, x, y);
    if phase != 2 {
        return SnResult::None;
    }
    s.press.down = false;
    let released = app_press_release(a, &mut s.pressed);
    if touch_cancelled(ev) {
        *dirty = released;
        return SnResult::None;
    }
    let r = tap_up(s, a, dirty);
    *dirty = rect_union(*dirty, released);
    r
}

fn tap_up(s: &mut SnipSheet, a: &mut App, dirty: &mut Rect) -> SnResult {
    let find = |s: &SnipSheet, x: f32, y: f32| {
        hits_find(&s.hits, x, y).filter(|h| !s.asking || h.id == SN_HIT_ASK_DELETE || h.id == SN_HIT_ASK_KEEP).copied()
    };
    let inside = rect_contains(s.rect, s.press.x0 as i32, s.press.y0 as i32);
    if s.asking && !rect_contains(s.ask_rect, s.press.x0 as i32, s.press.y0 as i32) {
        s.asking = false;
        snipsheet_draw(s, a);
        *dirty = s.rect;
        return SnResult::Changed;
    }
    if !inside {
        *dirty = s.rect;
        s.open = false;
        return SnResult::Cancel;
    }
    let Some(h) = find(s, s.press.x0, s.press.y0) else { return SnResult::None };
    if !press_is_tap(&s.press, h.r) {
        return SnResult::None;
    }
    match h.id {
        SN_HIT_CANCEL => {
            *dirty = s.rect;
            s.open = false;
            SnResult::Cancel
        }
        SN_HIT_VIEW_CLOSE => {
            viewer_clear(s);
            snipsheet_draw(s, a);
            *dirty = s.rect;
            SnResult::Changed
        }
        SN_HIT_VIEW_PIN => {
            s.picked_file = s.view_file.clone();
            s.picked_meta = s.view_meta.clone();
            s.open = false;
            *dirty = s.rect;
            SnResult::Pin
        }
        SN_HIT_VIEW_PLACE => {
            s.picked_file = s.view_file.clone();
            s.picked_meta = s.view_meta.clone();
            s.open = false;
            *dirty = s.rect;
            SnResult::Place
        }
        SN_HIT_VIEW_SOURCE if s.view_meta.is_some() => {
            s.picked_file = s.view_file.clone();
            s.picked_meta = s.view_meta.clone();
            s.open = false;
            *dirty = s.rect;
            SnResult::Source
        }
        SN_HIT_TILE if s.edit && h.arg >= 0 && (h.arg as usize) < s.list.len() => {
            let f = s.list[h.arg as usize].file.clone();
            if let Some(k) = s.chosen.iter().position(|c| *c == f) {
                s.chosen.remove(k);
            } else {
                s.chosen.push(f);
            }
            snipsheet_draw(s, a);
            *dirty = rect_union(h.r, s.row);
            SnResult::Changed
        }
        SN_HIT_TILE if h.arg >= 0 && (h.arg as usize) < s.list.len() => {
            let k = h.arg as usize;
            let file = s.list[k].file.clone();
            match snip_read(&file) {
                Ok((canvas, meta)) => {
                    s.metas[k] = Some(meta.clone());
                    s.viewer = true;
                    s.view_name = snip_name_shown(&file);
                    s.view_file = file;
                    s.view_canvas = Some(canvas);
                    s.view_meta = meta;
                    s.fresh = RECT_EMPTY;
                    snipsheet_draw(s, a);
                    *dirty = s.rect;
                    SnResult::Changed
                }
                Err(e) => {
                    qlog!("snips: a snip could not be opened (%s)", snip_err_name(e));
                    s.previews[k] = Preview::Failed(e);
                    s.metas[k] = Some(None);
                    snipsheet_draw(s, a);
                    *dirty = h.r;
                    app_toast(a, &snip_err_text(e), 3000);
                    SnResult::Changed
                }
            }
        }
        SN_HIT_PREV | SN_HIT_NEXT => {
            s.page = clampi(s.page + if h.id == SN_HIT_NEXT { 1 } else { -1 }, 0, s.pages - 1);
            s.fresh = RECT_EMPTY;
            snipsheet_draw(s, a);
            *dirty = s.rect;
            SnResult::Changed
        }
        SN_HIT_EDIT => {
            s.edit = !s.edit;
            s.chosen.clear();
            snipsheet_draw(s, a);
            *dirty = s.rect;
            SnResult::Changed
        }
        SN_HIT_RENAME if s.chosen.len() == 1 => {
            *dirty = rename_open(s, a);
            SnResult::Changed
        }
        SN_HIT_DELETE if s.chosen.len() > 1 => {
            s.asking = true;
            snipsheet_draw(s, a);
            app_ask(a);
            *dirty = s.ask_rect;
            SnResult::Changed
        }
        SN_HIT_DELETE if s.chosen.len() == 1 => delete_chosen(s, a, dirty),
        SN_HIT_ASK_DELETE => delete_chosen(s, a, dirty),
        SN_HIT_ASK_KEEP => {
            s.asking = false;
            snipsheet_draw(s, a);
            *dirty = s.rect;
            SnResult::Changed
        }
        _ => SnResult::None,
    }
}

/// Renders one waiting tile preview on the current page per tick while no contact is down,
/// batching screen refreshes to `SHOW_MS` or the last preview on the page.
pub fn snipsheet_tick(s: &mut SnipSheet, a: &mut App, now: u32, dirty: &mut Rect) -> bool {
    *dirty = RECT_EMPTY;
    if !s.open || s.viewer || s.press.down || s.rect.w <= 0 || s.kb.open || s.asking {
        return false;
    }
    let first = (s.page * s.per.max(1)) as usize;
    let last = (first + s.per.max(1) as usize).min(s.list.len());
    if let Some(k) = (first..last).find(|&k| matches!(s.previews[k], Preview::Waiting)) {
        let pad = ui_px(16.0);
        let (tw, th) = (s.tile.0 - 2 * pad, s.tile.1 - 2 * pad);
        let t0 = now_ms();
        let (pv, meta) = render_preview(&s.list[k].file, tw, th);
        if let Preview::Failed(e) = pv {
            qlog!("snips: a snip on the sheet does not read (%s)", snip_err_name(e));
        }
        s.previews[k] = pv;
        s.metas[k] = Some(meta);
        let ms = now_ms().wrapping_sub(t0);
        if ms >= 200 {
            qlog!("snips: a preview took %u ms", ms);
        }
        snipsheet_draw(s, a);
        let tile = s.hits.h.iter().find(|h| h.id == SN_HIT_TILE && h.arg == k as i32).map_or(s.rect, |h| h.r);
        s.fresh = rect_union(s.fresh, tile);
    }
    let done = !(first..last).any(|k| matches!(s.previews[k], Preview::Waiting));
    if rect_is_empty(s.fresh) || (!done && now.wrapping_sub(s.shown_at) < SHOW_MS) {
        return false;
    }
    *dirty = std::mem::take(&mut s.fresh);
    s.shown_at = now;
    true
}

/// Headless runner probes under `snips.*` (key without the prefix): `sheet`, `viewer`, `names`,
/// `ready`, `failed`, `page`, `pages`, `count`, `title`, `edit`, `chosen`, `asking`, `keyboard`,
/// `text`, `source`, `source.N`.
pub fn snipsheet_probe(s: &SnipSheet, key: &str) -> Option<String> {
    const KEYS: [&str; 14] = [
        "viewer", "names", "ready", "failed", "page", "pages", "count", "title", "edit", "chosen", "asking",
        "keyboard", "text", "source",
    ];
    if key == "sheet" {
        return Some((s.open as i32).to_string());
    }
    if let Some(n) = key.strip_prefix("source.") {
        let k = n.parse::<usize>().ok()?;
        if !s.open {
            return Some(String::new());
        }
        return Some(
            s.metas
                .get(k)
                .and_then(|m| m.as_ref())
                .and_then(|m| m.as_ref())
                .map(source_line)
                .unwrap_or_default(),
        );
    }
    if !s.open {
        return KEYS.contains(&key).then(String::new);
    }
    let first = (s.page * s.per.max(1)) as usize;
    let last = (first + s.per.max(1) as usize).min(s.list.len());
    Some(match key {
        "viewer" => (s.viewer as i32).to_string(),
        "names" => s.list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join("|"),
        "ready" => (first..last).filter(|&k| !matches!(s.previews[k], Preview::Waiting)).count().to_string(),
        "failed" => s.previews.iter().filter(|p| matches!(p, Preview::Failed(_))).count().to_string(),
        "page" => (s.page + 1).to_string(),
        "pages" => s.pages.to_string(),
        "count" => s.list.len().to_string(),
        "title" => {
            if s.viewer {
                s.view_name.clone()
            } else if s.list.is_empty() {
                tr("Snips").to_string()
            } else {
                cformat!(tr("Snips (%d)"), s.list.len() as i32)
            }
        }
        "edit" => (s.edit as i32).to_string(),
        "chosen" => s.list.iter().filter(|e| s.chosen.contains(&e.file)).map(|e| e.name.as_str()).collect::<Vec<_>>().join("|"),
        "asking" => (s.asking as i32).to_string(),
        "keyboard" => (s.kb.open as i32).to_string(),
        "text" => if s.kb.open { s.kb.text.as_str().to_string() } else { String::new() },
        "source" => if s.viewer { s.view_meta.as_ref().map(source_line).unwrap_or_default() } else { String::new() },
        _ => return None,
    })
}

/// Named tap points under `snips.*`: `tile.N`, `prev`, `next`, `cancel`, `edit`, `rename`,
/// `delete`, `ask.delete`, `ask.keep`, `view.pin`, `view.place`, `view.source`, `view.close`.
pub fn snipsheet_point(s: &SnipSheet, name: &str) -> Option<(f32, f32)> {
    if !s.open {
        return None;
    }
    let (id, arg) = match name {
        "prev" => (SN_HIT_PREV, 0),
        "next" => (SN_HIT_NEXT, 0),
        "cancel" => (SN_HIT_CANCEL, 0),
        "edit" => (SN_HIT_EDIT, 0),
        "rename" => (SN_HIT_RENAME, 0),
        "delete" => (SN_HIT_DELETE, 0),
        "ask.delete" => (SN_HIT_ASK_DELETE, 0),
        "ask.keep" => (SN_HIT_ASK_KEEP, 0),
        "view.pin" => (SN_HIT_VIEW_PIN, 0),
        "view.source" => (SN_HIT_VIEW_SOURCE, 0),
        "view.place" => (SN_HIT_VIEW_PLACE, 0),
        "view.close" => (SN_HIT_VIEW_CLOSE, 0),
        _ => (SN_HIT_TILE, name.strip_prefix("tile.")?.parse::<i32>().ok()?),
    };
    let h = s.hits.h.iter().find(|h| h.id == id && h.arg == arg)?;
    Some(((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> App {
        #[cfg(feature = "sim")]
        {
            let (mut sw, mut sh) = (0, 0);
            crate::sim_sdl::display_set_orientation(0, &mut sw, &mut sh);
        }
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (w, h) = (1404, 1872);
        let mut a = App { w, h, dpi: 300.0, scr: ScreenId::Editor, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, w, h), 0);
        a
    }

    fn gray_canvas(w: i32, h: i32, val: u8) -> Canvas {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, w, h), 0);
        canvas_fill(&mut c, Rect { x: 0, y: 0, w, h }, val);
        c
    }

    fn meta(nbname: &str, page: u32, pageno: i32) -> SnipMeta {
        SnipMeta {
            v: 1,
            created: "2026-12-14T09:00:00".into(),
            nb: format!("nb-{page}"),
            page,
            nbname: nbname.into(),
            pageno,
            rect: Rect { x: 10, y: 20, w: 120, h: 90 },
            zoom: 1.0,
        }
    }

    fn with_root(tag: &str, f: impl FnOnce(&std::path::Path)) {
        let prev = store_root();
        let base = std::env::var("GRIMOIRE_TEST_TMP")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("grimoire-snipsheet-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        f(&root);
        let _ = std::fs::remove_dir_all(&root);
        if !prev.is_empty() {
            let _ = store_init(&prev);
        }
    }

    fn write_three_snips() {
        let c = gray_canvas(80, 60, 128);
        assert_eq!(snip_write(&c, &meta("Odyssey", 3, 11)).unwrap(), "Snip 1.png");
        assert_eq!(snip_write(&c, &meta("Iliad", 5, 22)).unwrap(), "Snip 2.png");
        assert_eq!(snip_write(&c, &meta("Moby Dick", 7, 41)).unwrap(), "Snip 3.png");
    }

    fn tap_xy(s: &mut SnipSheet, a: &mut App, x: f32, y: f32) -> SnResult {
        let mut d = RECT_EMPTY;
        let t = now_ms();
        let ev_d = InEvent { type_: InType::TouchDown, x, y, t_ms: t, k_ms: t, ..Default::default() };
        let _ = snipsheet_pointer(s, a, 0, &ev_d, &mut d);
        let ev_u = InEvent { type_: InType::TouchUp, x, y, t_ms: t + 20, k_ms: t + 20, ..Default::default() };
        snipsheet_pointer(s, a, 2, &ev_u, &mut d)
    }

    fn tap(s: &mut SnipSheet, a: &mut App, name: &str) -> SnResult {
        let (x, y) = snipsheet_point(s, name).unwrap_or_else(|| panic!("missing point {name}"));
        tap_xy(s, a, x, y)
    }

    fn type_kb(s: &mut SnipSheet, a: &mut App, input: KbInput) -> SnResult {
        let field = keyboard_field_rect(s.kb.area);
        let (x, y) = ((field.x + field.w / 2) as f32, (field.y + field.h / 2) as f32);
        let t = now_ms();
        let mut d = RECT_EMPTY;
        a.kb_inject = Some(input);
        let ev_d = InEvent { type_: InType::TouchDown, x, y, t_ms: t, ..Default::default() };
        let _ = snipsheet_pointer(s, a, 0, &ev_d, &mut d);
        a.kb_inject = Some(input);
        let ev_u = InEvent { type_: InType::TouchUp, x, y, t_ms: t + 10, ..Default::default() };
        let r = snipsheet_pointer(s, a, 2, &ev_u, &mut d);
        a.kb_inject = None;
        r
    }

    #[test]
    fn tiles_list_newest_first_with_their_source() {
        with_root("list", |_| {
            write_three_snips();
            let mut a = test_app();
            let mut s = SnipSheet::default();
            snipsheet_open(&mut s);
            snipsheet_draw(&mut s, &mut a);
            assert_eq!(snipsheet_probe(&s, "names").as_deref(), Some("Snip 3|Snip 2|Snip 1"));
            assert_eq!(snipsheet_probe(&s, "ready").as_deref(), Some("0"));
            let mut d = RECT_EMPTY;
            for i in 1..=3u32 {
                snipsheet_tick(&mut s, &mut a, i * 500, &mut d);
                assert_eq!(snipsheet_probe(&s, "ready").as_deref(), Some(i.to_string().as_str()));
            }
            assert_eq!(snipsheet_probe(&s, "failed").as_deref(), Some("0"));
            assert_eq!(snipsheet_probe(&s, "source.0").as_deref(), Some("Moby Dick · p. 41"));
            assert_eq!(snipsheet_probe(&s, "source.1").as_deref(), Some("Iliad · p. 22"));
            assert_eq!(snipsheet_probe(&s, "source.2").as_deref(), Some("Odyssey · p. 11"));
        });
    }

    #[test]
    fn a_tap_opens_the_viewer_and_back_returns_to_the_tray() {
        with_root("viewer-back", |_| {
            write_three_snips();
            let mut a = test_app();
            let mut s = SnipSheet::default();
            snipsheet_open(&mut s);
            snipsheet_draw(&mut s, &mut a);
            assert_eq!(snipsheet_probe(&s, "viewer").as_deref(), Some("0"));
            assert_eq!(tap(&mut s, &mut a, "tile.0"), SnResult::Changed);
            assert!(s.open && s.viewer);
            assert_eq!(snipsheet_probe(&s, "viewer").as_deref(), Some("1"));
            assert!(snipsheet_point(&s, "view.pin").is_some());
            assert!(snipsheet_point(&s, "view.source").is_some());
            assert!(snipsheet_point(&s, "view.close").is_some());
            let mut d = RECT_EMPTY;
            assert_eq!(snipsheet_back(&mut s, &mut a, &mut d), SnResult::Changed);
            assert!(s.open && !s.viewer);
            assert_eq!(snipsheet_probe(&s, "viewer").as_deref(), Some("0"));
            assert_eq!(snipsheet_back(&mut s, &mut a, &mut d), SnResult::Cancel);
            assert!(!s.open);
        });
    }

    #[test]
    fn pin_and_source_hand_the_file_and_meta_back() {
        with_root("pin-source", |_| {
            write_three_snips();
            let mut a = test_app();
            let mut s = SnipSheet::default();
            snipsheet_open(&mut s);
            snipsheet_draw(&mut s, &mut a);
            assert_eq!(tap(&mut s, &mut a, "tile.0"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "view.pin"), SnResult::Pin);
            assert_eq!(s.picked_file, "Snip 3.png");
            assert!(!s.open);

            snipsheet_open(&mut s);
            snipsheet_draw(&mut s, &mut a);
            assert_eq!(tap(&mut s, &mut a, "tile.0"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "view.source"), SnResult::Source);
            assert_eq!(s.picked_meta.as_ref().unwrap().page, 7);
            assert!(!s.open);
        });
    }

    #[test]
    fn a_snip_without_meta_greys_go_to_source() {
        with_root("no-meta", |_| {
            let c = gray_canvas(80, 60, 200);
            let raw = snip_encode(&c).unwrap();
            let dir = snips_dir();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(format!("{dir}/Plain.png"), &raw).unwrap();

            let mut a = test_app();
            let mut s = SnipSheet::default();
            snipsheet_open(&mut s);
            snipsheet_draw(&mut s, &mut a);
            assert_eq!(tap(&mut s, &mut a, "tile.0"), SnResult::Changed);
            assert!(s.viewer);
            assert!(snipsheet_point(&s, "view.pin").is_some());
            assert!(snipsheet_point(&s, "view.close").is_some());
            assert!(snipsheet_point(&s, "view.source").is_none(), "Go to source hit must be absent without meta");
        });
    }

    #[test]
    fn rename_and_delete_in_edit() {
        with_root("edit", |_| {
            write_three_snips();
            let mut a = test_app();
            let mut s = SnipSheet::default();
            snipsheet_open(&mut s);
            snipsheet_draw(&mut s, &mut a);

            assert_eq!(tap(&mut s, &mut a, "edit"), SnResult::Changed);
            assert!(s.edit);
            assert_eq!(tap(&mut s, &mut a, "tile.0"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "rename"), SnResult::Changed);
            assert!(s.kb.open);
            // Clear existing text ("Snip 3") and type "Chapter one".
            for _ in 0..8 {
                let _ = type_kb(&mut s, &mut a, KbInput::Backspace);
            }
            for ch in "Chapter one".chars() {
                let _ = type_kb(&mut s, &mut a, KbInput::Char(ch as u32));
            }
            assert_eq!(type_kb(&mut s, &mut a, KbInput::Done), SnResult::Redraw);
            assert!(!s.kb.open);
            let names = snipsheet_probe(&s, "names").unwrap();
            assert!(names.split('|').any(|n| n == "Chapter one"), "list must hold Chapter one: {names}");

            // Select two tiles (tile.0 is already chosen after rename if it's still chosen, so reset via edit toggle).
            assert_eq!(tap(&mut s, &mut a, "edit"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "edit"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "tile.0"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "tile.1"), SnResult::Changed);
            assert_eq!(tap(&mut s, &mut a, "delete"), SnResult::Changed);
            assert_eq!(snipsheet_probe(&s, "asking").as_deref(), Some("1"));
            a.asked = Asked::Shown(now_ms().wrapping_sub(2000));
            assert_eq!(tap(&mut s, &mut a, "ask.delete"), SnResult::Changed);
            assert_eq!(snipsheet_probe(&s, "asking").as_deref(), Some("0"));
            assert_eq!(s.list.len(), 1);
            assert_eq!(snips_list().len(), 1);
        });
    }
}

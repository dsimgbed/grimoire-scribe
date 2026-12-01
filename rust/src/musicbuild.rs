//! musicbuild.h: the "Custom music" sheet. Stack staves (with clefs), tabs and lyric lines
//! into a system, choose how many systems go on a page, see the page as it will look.
//! A modal hosted by the editor (paper for this page) and the library (new notebook).

use crate::prelude::*;

const B_UP: i32 = 1;
const B_DOWN: i32 = 2;
const B_REMOVE: i32 = 3;
const B_ADD: i32 = 4;
const B_LESS: i32 = 5;
const B_MORE: i32 = 6;
const B_CANCEL: i32 = 7;
const B_DONE: i32 = 8;
const B_PRESET: i32 = 9;

// The order parts are offered in the "Add" grid.
const K_PARTS: [MusicPart; 12] = [
    PART_TREBLE, PART_BASS, PART_ALTO, PART_TENOR, PART_PERC, PART_STAFF, PART_LYRICS, PART_TAB4, PART_TAB5, PART_TAB6,
    PART_TAB7, PART_TAB8,
];
// Layouts to start from: the papers the pickers offered before rc.9 (Grand staff, the bass tabs),
// each as parts with its systems per page (as the fixed papers have them).
const K_PRESETS: [(&str, [MusicPart; 2], i32); 5] = [
    ("Grand staff", [PART_TREBLE, PART_BASS], 5),
    ("4-string bass", [PART_TAB4, PART_NONE], 10),
    ("5-string bass", [PART_TAB5, PART_NONE], 10),
    ("6-string bass", [PART_TAB6, PART_NONE], 9),
    ("7-string bass", [PART_TAB7, PART_NONE], 8),
];
const N_PRESETS: i32 = K_PRESETS.len() as i32;
const N_PARTS: i32 = K_PARTS.len() as i32;
const ADD_COLS: i32 = 3;
const ADD_ROWS: i32 = (N_PARTS + ADD_COLS - 1) / ADD_COLS;
// Fixed rows: heading, gap, heading, gap; plus title 120, padding 72, buttons 190.
const FIXED_H: i32 = 120 + 72 + 70 + 20 + 70 + 20 + 190;
// the parts, the Add grid, systems per page (the presets sit under the preview, in its column)
const ROWS: i32 = MUSIC_MAX_PARTS as i32 + ADD_ROWS + 1;

fn row_h(a: &App) -> i32 {
    clampi((a.h - sheet_top() - ui_px(8.0) - ui_px(FIXED_H as f32)) / ROWS, ui_px(80.0), ui_px(115.0))
}

// A screen with less room than the Scribe's (1404 x 1872, #363) moves Systems per page into the preview's column,
// over Start from, where its name and its count have the room the left column lacks: upright the card is narrower
// than its 1740 px, so the left column is too. Sideways the eleven rows do not fit under the title (they would be
// 68 px, the sheet taller than the screen and Cancel and Use layout under its edge): the Add grid takes four
// columns (three rows), Cancel and Use layout go to the foot of the preview's column, and the left column keeps
// the parts and the Add grid alone, to the card's foot. The regular layout's rows under SHORT_RH make the sheet
// short (every Scribe's sideways keeps 108 px or more, at every status bar size).
const SHORT_RH: f32 = 100.0;
const SHORT_COLS: i32 = 4;
const SHORT_ADD_ROWS: i32 = (N_PARTS + SHORT_COLS - 1) / SHORT_COLS;
// heading, gap, heading (the card's title and edges are the theme's: sheet_chrome)
const SHORT_FIXED: i32 = 70 + 20 + 70;

/// The sheet's rows, and where it puts what the regular layout has no room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geom {
    /// the parts' rows, and Systems per page's
    rh: i32,
    /// the Add grid's rows, and the layouts to start from's: in a narrow or short card at least tall enough for a
    /// name on two lines at the small size, as the Scribe's are (a translation's, on buttons narrower than its)
    grid: i32,
    /// Systems per page in the preview's column, over Start from (the screen is narrower or shorter than a Scribe's)
    side: bool,
    /// the Add grid in four columns, Cancel and Use layout at the foot of the preview's column (too short sideways)
    short: bool,
}

/// What a titled sheet's title and edges take of its height (ui_sheet_inner: the theme's).
fn sheet_chrome() -> i32 {
    let r = Rect { x: 0, y: 0, w: ui_px(1000.0), h: ui_px(1000.0) };
    r.h - ui_sheet_inner(r, true).h
}

/// A grid row that holds a button's name on two lines at the small size (ui_button: 8 px inside its edge).
fn two_lines_row() -> i32 {
    let line = font_ascent(FontFace::Caps, ui_small_size()) + font_descent(FontFace::Caps, ui_small_size());
    2 * line + 2 * ui_px(8.0) + ui_px(12.0)
}

fn card_w(a: &App) -> i32 {
    let mut w = a.w - 2 * ui_px(60.0);
    if w > ui_px(1740.0) {
        w = ui_px(1740.0);
    }
    w
}

/// The parts' rows and the grids' in avail px: one height for all where they are taller than two lines, else the
/// grids' rows two lines tall and the parts' the rest.
fn rows_fit(avail: i32, grid_rows: i32) -> (i32, i32) {
    let two = two_lines_row();
    let mut rh = (avail - grid_rows * two) / MUSIC_MAX_PARTS as i32;
    if rh > two {
        rh = avail / (MUSIC_MAX_PARTS as i32 + grid_rows);
    }
    let rh = clampi(rh, ui_px(80.0), ui_px(115.0));
    (rh, rh.max(two))
}

fn geom(a: &App) -> Geom {
    let room = a.h - sheet_top() - ui_px(8.0);
    if (room - ui_px(FIXED_H as f32)) / ROWS < ui_px(SHORT_RH) {
        let (rh, grid) = rows_fit(room - sheet_chrome() - ui_px(SHORT_FIXED as f32), SHORT_ADD_ROWS);
        return Geom { rh, grid, side: true, short: true };
    }
    if card_w(a) < ui_px(1740.0) {
        // (no systems row under the Add grid, nor its gap)
        let (rh, grid) = rows_fit(room - ui_px((FIXED_H - 20) as f32), ADD_ROWS);
        return Geom { rh, grid, side: true, short: false };
    }
    let rh = row_h(a);
    Geom { rh, grid: rh, side: false, short: false }
}

/// The highest the sheet starts: 8 px under the status bar, never over its items (#337). The tallest sheet, it ends
/// 8 px above the bottom edge at most, so sideways at the small bar it keeps the rows it had when it started higher
/// (smaller rows would cut the parts' names short).
fn sheet_top() -> i32 {
    crate::globalui::gui_status_h() + ui_px(8.0)
}

fn card_rect(a: &App) -> Rect {
    let w = card_w(a);
    let g = geom(a);
    let h = if g.short {
        sheet_chrome() + ui_px(SHORT_FIXED as f32) + MUSIC_MAX_PARTS as i32 * g.rh + SHORT_ADD_ROWS * g.grid
    } else if g.side {
        ui_px((FIXED_H - 20) as f32) + MUSIC_MAX_PARTS as i32 * g.rh + ADD_ROWS * g.grid
    } else {
        ui_px(FIXED_H as f32) + ROWS * row_h(a)
    };
    Rect { x: (a.w - w) / 2, y: ((a.h - h) / 3).max(sheet_top()), w, h }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MbResult {
    #[default]
    None = 0,  // MB_NONE
    Changed = 1,  // MB_CHANGED
    Cancel = 2,  // MB_CANCEL
    Done = 3,  // MB_DONE
}

#[derive(Clone, Debug, Default)]
pub struct MusicBuild {
    pub open: bool,
    pub rect: Rect,
    pub hits: HitList,
    pub m: MusicLayout,
    pub press: Press,
    /// page preview at 1/4 size, rebuilt when the layout changes
    pub prev: Canvas,
    pub prev_k: PaperKind,
    /// the page the layout is for: how many systems fit, the preview's size
    pub page_w: i32,
    pub page_h: i32,
}


// The most systems of the layout that fit on the page it is for.
fn fit(b: &MusicBuild, a: &App) -> i32 {
    music_max_systems(&b.m, b.page_h, a.dpi)
}

fn clamp_systems(b: &mut MusicBuild, a: &App) {
    let mx = fit(b, a);
    b.m.systems = clampi(b.m.systems, 1, mx);
}

/// The same for a page of page_w x page_h (an open notebook's, which may be another screen's size).
pub fn musicbuild_open_page(b: &mut MusicBuild, a: &mut App, start: PaperKind, page_w: i32, page_h: i32) {
    canvas_free(&mut b.prev);
    *b = MusicBuild { open: true, page_w, page_h, ..Default::default() };
    if !music_decode(start, &mut b.m) && !music_decode(a.settings.music_layout, &mut b.m) {
        music_decode(music_default(), &mut b.m);
    }
    clamp_systems(b, a);
    b.rect = card_rect(a);
}

/// Starts from `start` if it is a custom layout, else from the last one built (settings), for a
/// new notebook's page (the device's page size).
pub fn musicbuild_open(b: &mut MusicBuild, a: &mut App, start: PaperKind) {
    let (mut pw, mut ph) = (0, 0);
    store_page_size(&mut pw, &mut ph);
    musicbuild_open_page(b, a, start, pw, ph);
}

pub fn musicbuild_free(b: &mut MusicBuild) {
    canvas_free(&mut b.prev);
    b.open = false;
}

pub fn musicbuild_result(b: &MusicBuild) -> PaperKind {
    music_encode(&b.m)
}

// (The C takes the App for its dpi; the draw below holds a borrow of the App's screen meanwhile.)
fn preview(b: &mut MusicBuild, dpi: f32) -> Option<&Canvas> {
    let k = music_encode(&b.m);
    if !b.prev.px.is_empty() && b.prev_k == k {
        return Some(&b.prev);
    }
    canvas_free(&mut b.prev);
    let (pw, ph) = (b.page_w, b.page_h);
    let mut full = Canvas::default();
    if canvas_init(&mut full, pw, ph) != 0 {
        return None;
    }
    paper_render(&mut full, k, Rect { x: 0, y: 0, w: pw, h: ph }, dpi);
    if canvas_init(&mut b.prev, pw / 4, ph / 4) == 0 {
        canvas_downsample_keep_lines(&mut b.prev, &full, 0.6);
    }
    canvas_free(&mut full);
    b.prev_k = k;
    if !b.prev.px.is_empty() {
        Some(&b.prev)
    } else {
        None
    }
}

/// draws into a->screen, returns its rect
pub fn musicbuild_draw(b: &mut MusicBuild, a: &mut App) -> Rect {
    hits_clear(&mut b.hits);
    b.rect = card_rect(a);
    let g = geom(a);
    let rh = g.rh;
    let mx = fit(b, a);
    let dpi = a.dpi;
    let c = &mut a.screen;
    // TRANSLATORS: the title of the sheet that builds a music paper from parts.
    let in_ = ui_sheet(c, b.rect, tr("Custom music"));
    let pad = ui_px(12.0);
    let lw = in_.w * 58 / 100;
    let ts = ui_text_size();
    let mut y = in_.y;
    // TRANSLATORS: the Custom music sheet's headings, over the layout's parts and over the parts to
    // add (962 px at 44 px).
    font_draw_left(c, FontFace::Bold, ts, Rect { x: in_.x, y, w: lw, h: ui_px(70.0) }, tr("Each system, top to bottom"), 0);
    y += ui_px(70.0);
    // The parts' names up to their buttons, at one size: the smallest any of them needs to stay clear of its
    // buttons (a longer translation, in a narrower card), down to the small one, rather than running under them. As
    // in the Add grid, a list of sizes would read as parts of different weight.
    let label = |i: i32| {
        let mut lab = String::new();
        csnprintf!(&mut lab, 96, "%d  %s", i + 1, part_label(b.m.part[i as usize]));
        lab
    };
    let label_w = lw - ui_px(24.0) - 3 * (rh - 3 * pad + pad) - pad;
    let mut lpx = ts;
    for i in 0..b.m.n.min(MUSIC_MAX_PARTS as i32) {
        let s = font_fit_px(FontFace::Regular, ts, ui_small_size(), &label(i), label_w);
        lpx = lpx.min(if s > 0.0 { s } else { ui_small_size() });
    }
    for i in 0..MUSIC_MAX_PARTS as i32 {
        let row = Rect { x: in_.x, y: y + pad / 2, w: lw, h: rh - pad };
        if i >= b.m.n {
            if i == b.m.n {
                font_draw_left(c, FontFace::Regular, ui_small_size(), rect_inflate(row, -ui_px(20.0)), tr("(add a part below)"), 150);
            }
            y += rh; // (the C's loop step, `continue` included)
            continue;
        }
        ui_frame(c, row, ui_px(12.0), 0, false, ui_px(3.0));
        let bs = row.h - 2 * pad;
        font_draw_left(c, FontFace::Regular, lpx, Rect { x: row.x + ui_px(24.0), y: row.y, w: label_w, h: row.h }, &label(i), 0);
        let mut bx = row.x + row.w - pad - bs;
        let btn = [(B_REMOVE, IconKind::Close, b.m.n > 1), (B_DOWN, IconKind::Down, i + 1 < b.m.n), (B_UP, IconKind::Up, i > 0)];
        for (id, ic, ok) in btn {
            let br = Rect { x: bx, y: row.y + pad, w: bs, h: bs };
            ui_button(c, br, ic, "", if ok { ButtonStyle::Plain } else { ButtonStyle::Disabled });
            if ok {
                hits_add(&mut b.hits, rect_inflate(br, pad / 2), id, i);
            }
            bx -= bs + pad;
        }
        y += rh;
    }
    y += ui_px(20.0);
    font_draw_left(c, FontFace::Bold, ts, Rect { x: in_.x, y, w: lw, h: ui_px(70.0) }, tr("Add a part"), 0);
    y += ui_px(70.0);
    let full = b.m.n >= MUSIC_MAX_PARTS as i32;
    let cols = if g.short { SHORT_COLS } else { ADD_COLS };
    let bw = (lw - (cols - 1) * pad) / cols;
    // One size for every part's name, the smallest any of them needs (a longer translation takes a
    // smaller size, or two lines): a grid of sizes would read as parts of different weight.
    let mut ps = ui_text_size();
    for pt in K_PARTS {
        ps = ps.min(ui_button_text_px(Rect { x: 0, y: 0, w: bw, h: g.grid - pad }, part_label(pt), ButtonStyle::Plain));
    }
    for i in 0..N_PARTS {
        let r = Rect { x: in_.x + (i % cols) * (bw + pad), y: y + (i / cols) * g.grid + pad / 2, w: bw, h: g.grid - pad };
        ui_button_text_at(c, r, part_label(K_PARTS[i as usize]), if full { ButtonStyle::Disabled } else { ButtonStyle::Plain }, ps);
        if !full {
            hits_add(&mut b.hits, r, B_ADD, K_PARTS[i as usize].0);
        }
    }
    y += (N_PARTS + cols - 1) / cols * g.grid + ui_px(20.0);
    // The preview's column. Short sideways, Cancel and Use layout at its foot.
    let bh = ui_px(140.0);
    let col = Rect { x: in_.x + lw + ui_px(50.0), y: in_.y, w: in_.w - lw - ui_px(50.0), h: in_.h - if g.short { 0 } else { ui_px(190.0) } };
    let foot = if g.short { bh + ui_px(30.0) } else { 0 };
    // Layouts to start from at the column's foot, in rows of three; Systems per page over them, in a narrow or short
    // card, and there the layouts go in rows of two where three would be narrower than the Scribe's 208 px (upright
    // at 1404 px, 144: "4-strin / g bass").
    let per = if g.side && (col.w - (ADD_COLS - 1) * pad) / ADD_COLS < ui_px(200.0) { ADD_COLS - 1 } else { ADD_COLS };
    let prh = g.grid;
    let block = ui_px(70.0) + (N_PRESETS + per - 1) / per * prh;
    let sys_h = if g.side { ui_px(70.0) + rh + ui_px(20.0) } else { 0 };
    // Systems per page: [-] N [+]
    // TRANSLATORS: left of the systems' count and its - and + buttons (481 px at 44 px).
    let sys_name = tr("Systems per page");
    let bs = rh - pad;
    let (name_r, less, more, val_y) = if g.side {
        // its name a heading over them, as Start from is over the layouts, the count between them
        let sy = col.y + col.h - foot - block - sys_h;
        let ry = sy + ui_px(70.0);
        (
            Rect { x: col.x, y: sy, w: col.w, h: ui_px(70.0) },
            Rect { x: col.x, y: ry + pad / 2, w: bs, h: bs },
            Rect { x: col.x + col.w - bs, y: ry + pad / 2, w: bs, h: bs },
            ry,
        )
    } else {
        let srow = Rect { x: in_.x, y, w: lw, h: rh };
        (
            Rect { x: srow.x, y: srow.y, w: lw / 2, h: rh },
            Rect { x: in_.x + lw / 2, y: y + pad / 2, w: bs, h: bs },
            Rect { x: in_.x + lw - bs, y: y + pad / 2, w: bs, h: bs },
            y,
        )
    };
    font_draw_left(c, FontFace::Bold, ts, name_r, sys_name, 0);
    ui_button(c, less, IconKind::Minus, "", if b.m.systems > 1 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
    ui_button(c, more, IconKind::Plus, "", if b.m.systems < mx { ButtonStyle::Plain } else { ButtonStyle::Disabled });
    if b.m.systems > 1 {
        hits_add(&mut b.hits, less, B_LESS, 0);
    }
    if b.m.systems < mx {
        hits_add(&mut b.hits, more, B_MORE, 0);
    }
    let mut val = String::new();
    // TRANSLATORS: the systems per page, of the most that fit (275 px at 44 px).
    csnprintf!(&mut val, 32, tr("%d of %d"), b.m.systems, mx);
    font_draw_centered(c, FontFace::Bold, ts, Rect { x: less.x + bs, y: val_y, w: more.x - less.x - bs, h: rh }, &val, 0);
    // The page as it will look.
    // Under it, in its column: layouts to start from, in rows of three.
    {
        let mut y = col.y + col.h - foot - block;
        // TRANSLATORS: the Custom music sheet's heading over ready-made layouts to start from (under the
        // page preview, 600 px at 44 px); under it, the layouts' names are the papers' own (Grand staff,
        // 4-string bass...).
        font_draw_left(c, FontFace::Bold, ts, Rect { x: col.x, y, w: col.w, h: ui_px(70.0) }, tr("Start from"), 0);
        y += ui_px(70.0);
        let pw = (col.w - (per - 1) * pad) / per;
        let mut qs = ui_text_size();
        for (name, _, _) in K_PRESETS {
            qs = qs.min(ui_button_text_px(Rect { x: 0, y: 0, w: pw, h: prh - pad }, c_("paper", name), ButtonStyle::Plain));
        }
        for i in 0..N_PRESETS {
            let r = Rect { x: col.x + (i % per) * (pw + pad), y: y + (i / per) * prh + pad / 2, w: pw, h: prh - pad };
            ui_button_text_at(c, r, c_("paper", K_PRESETS[i as usize].0), ButtonStyle::Plain, qs);
            hits_add(&mut b.hits, r, B_PRESET, i);
        }
    }
    let mut pv = Rect { h: col.h - foot - block - sys_h - ui_px(30.0), ..col };
    if pv.h * 3 / 4 < pv.w {
        pv.x += (pv.w - pv.h * 3 / 4) / 2;
        pv.w = pv.h * 3 / 4;
    } else {
        pv.h = pv.w * 4 / 3;
    }
    canvas_fill(c, pv, 255);
    if let Some(p) = preview(b, dpi) {
        canvas_blit_fit(c, p, pv);
    }
    ui_frame(c, rect_inflate(pv, ui_px(3.0)), ui_px(8.0), 0, false, ui_px(3.0));
    let (cancel, done) = if g.short {
        let bw2 = (col.w - ui_px(30.0)) / 2;
        (Rect { x: col.x, y: col.y + col.h - bh, w: bw2, h: bh }, Rect { x: col.x + col.w - bw2, y: col.y + col.h - bh, w: bw2, h: bh })
    } else {
        let bw2 = ui_px(380.0);
        (Rect { x: in_.x, y: in_.y + in_.h - bh, w: bw2, h: bh }, Rect { x: in_.x + in_.w - bw2, y: in_.y + in_.h - bh, w: bw2, h: bh })
    };
    ui_button(c, cancel, IconKind::None, tr("Cancel"), ButtonStyle::Plain);
    // TRANSLATORS: takes the layout built on the Custom music sheet (342 px at 34 px, under a check).
    ui_button(c, done, IconKind::Check, tr("Use layout"), ButtonStyle::Primary);
    hits_add(&mut b.hits, cancel, B_CANCEL, 0);
    hits_add(&mut b.hits, done, B_DONE, 0);
    b.rect
}

/// Pointer phase 0 down / 1 move / 2 up. MB_DONE: read musicbuild_result (already saved as
/// the last layout); MB_DONE and MB_CANCEL close the sheet (the host recomposes b->rect).
pub fn musicbuild_pointer(b: &mut MusicBuild, a: &mut App, phase: i32, x: f32, y: f32, t: u32, dirty: &mut Rect) -> MbResult {
    *dirty = RECT_EMPTY;
    if !b.open {
        return MbResult::None;
    }
    if phase == 0 {
        press_begin(&mut b.press, x, y, t);
        return MbResult::None;
    }
    press_move(&mut b.press, x, y);
    if phase != 2 {
        return MbResult::None;
    }
    if !rect_contains(b.rect, b.press.x0 as i32, b.press.y0 as i32) {
        b.open = false; // a tap outside the sheet cancels
        *dirty = b.rect;
        return MbResult::Cancel;
    }
    let Some(&h) = hits_find(&b.hits, b.press.x0, b.press.y0) else {
        return MbResult::None;
    };
    if !press_is_tap(&b.press, h.r) {
        return MbResult::None;
    }
    let i = h.arg;
    let at_max = b.m.systems >= fit(b, a); // stay "as many as fit" through edits
    match h.id {
        B_UP | B_DOWN => {
            let j = if h.id == B_UP { i - 1 } else { i + 1 };
            let m = &mut b.m;
            if i < 0 || j < 0 || i >= m.n || j >= m.n {
                return MbResult::None;
            }
            m.part.swap(i as usize, j as usize);
        }
        B_REMOVE => {
            let m = &mut b.m;
            if m.n <= 1 || i < 0 || i >= m.n {
                return MbResult::None;
            }
            let mut k = i;
            while k + 1 < m.n {
                m.part[k as usize] = m.part[k as usize + 1];
                k += 1;
            }
            m.n -= 1;
        }
        B_ADD => {
            let m = &mut b.m;
            if m.n >= MUSIC_MAX_PARTS as i32 {
                return MbResult::None;
            }
            m.part[m.n as usize] = MusicPart(i);
            m.n += 1;
        }
        B_PRESET => {
            let Some(&(_, parts, systems)) = K_PRESETS.get(i as usize) else {
                return MbResult::None;
            };
            let mut m = MusicLayout { systems, ..Default::default() };
            for p in parts.into_iter().filter(|&p| p != PART_NONE) {
                m.part[m.n as usize] = p;
                m.n += 1;
            }
            b.m = m;
            clamp_systems(b, a);
            musicbuild_draw(b, a);
            *dirty = b.rect;
            return MbResult::Changed;
        }
        B_LESS => b.m.systems -= 1,
        B_MORE => b.m.systems += 1,
        B_CANCEL => {
            b.open = false;
            *dirty = b.rect;
            return MbResult::Cancel;
        }
        B_DONE => {
            b.open = false;
            a.settings.music_layout = music_encode(&b.m);
            settings_save(&a.settings);
            *dirty = b.rect;
            return MbResult::Done;
        }
        _ => return MbResult::None,
    }
    if at_max && h.id != B_LESS {
        b.m.systems = fit(b, a);
    }
    clamp_systems(b, a);
    musicbuild_draw(b, a);
    *dirty = b.rect;
    MbResult::Changed
}

/// The centre of the Custom music sheet's control NAME, for scenarios: "music.done", "music.cancel",
/// "music.less", "music.more", "music.add.<part>" (app_probe_music's short names: treble, tab6...),
/// "music.preset.<0-4>", "music.up.<row>", "music.down.<row>", "music.remove.<row>" (rows from 1).
pub fn musicbuild_control_point(b: &MusicBuild, name: &str) -> Option<(f32, f32)> {
    if !b.open {
        return None;
    }
    let name = name.strip_prefix("music.")?;
    const SHORT: [(&str, MusicPart); 12] = [("treble", PART_TREBLE), ("bass", PART_BASS), ("alto", PART_ALTO), ("tenor", PART_TENOR),
        ("drums", PART_PERC), ("plain", PART_STAFF), ("lyrics", PART_LYRICS), ("tab4", PART_TAB4), ("tab5", PART_TAB5),
        ("tab6", PART_TAB6), ("tab7", PART_TAB7), ("tab8", PART_TAB8)];
    let (id, arg) = match name {
        "done" => (B_DONE, None),
        "cancel" => (B_CANCEL, None),
        "less" => (B_LESS, None),
        "more" => (B_MORE, None),
        _ => {
            let (kind, rest) = name.split_once('.')?;
            match kind {
                "add" => (B_ADD, Some(SHORT.iter().find(|(n, _)| *n == rest)?.1 .0)),
                "preset" => (B_PRESET, Some(rest.parse::<i32>().ok()?)),
                "up" => (B_UP, Some(rest.parse::<i32>().ok()? - 1)),
                "down" => (B_DOWN, Some(rest.parse::<i32>().ok()? - 1)),
                "remove" => (B_REMOVE, Some(rest.parse::<i32>().ok()? - 1)),
                _ => return None,
            }
        }
    };
    b.hits.h.iter().find(|h| h.id == id && arg.is_none_or(|v| h.arg == v)).map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::globalui::{gui_status_h, gui_status_style};
    use crate::status::STATUS_SIZES;
    use std::cell::RefCell;

    thread_local! {
        static CUTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    fn hear_cut(text: &str, need: i32, have: i32) {
        CUTS.with(|c| c.borrow_mut().push(format!("{text:?} needs {need}, has {have}")));
    }

    fn layouts() -> [MusicLayout; 3] {
        let mut full = MusicLayout { systems: 1, n: MUSIC_MAX_PARTS as i32, ..Default::default() };
        // the longest names in every language
        full.part[..MUSIC_MAX_PARTS].copy_from_slice(&[PART_PERC, PART_TREBLE, PART_TENOR, PART_STAFF, PART_TAB4, PART_LYRICS]);
        let mut three = MusicLayout { systems: 3, n: 3, ..Default::default() };
        three.part[..3].copy_from_slice(&[PART_TREBLE, PART_BASS, PART_TAB6]);
        let mut one = MusicLayout { systems: 12, n: 1, ..Default::default() };
        one.part[0] = PART_STAFF;
        [three, full, one]
    }

    // Custom music on a 1404 x 1872 screen (#363), upright and sideways, at every status bar size, in both themes and
    // in English, Spanish, Japanese and Polish: the sheet is under the status bar and above the bottom edge (sideways
    // it was taller than the screen, Cancel and Use layout under its edge), every control is on it, none overlaps
    // another, each is at least the 72 px the app's shortest list rows keep (ui.rs row_fit), and no text is cut
    // short (upright Systems per page was, its count jammed between its buttons, the layouts' names broken
    // mid-word). The room's rows, the hits' smallest side and the preview print with --nocapture.
    #[test]
    fn custom_music_fits_a_1404_by_1872_screen_both_ways() {
        assert_eq!(font_init(), 0);
        ui_init(300.0);
        font_set_overflow_hook(Some(hear_cut));
        for lang in ["en", "es", "ja", "pl"] {
            i18n_set(lang);
            for theme in [UiTheme::Gothic, UiTheme::Classic] {
                ui_set_theme(theme);
                for size in 0..STATUS_SIZES {
                    gui_status_style(size, false);
                    for (w, h) in [(1404, 1872), (1872, 1404)] {
                        let mut a = App { w, h, dpi: 300.0, ..Default::default() };
                        assert_eq!(canvas_init(&mut a.screen, w, h), 0);
                        let g = geom(&a);
                        for m in layouts() {
                            let at = format!("{lang} {theme:?} bar {size} {w}x{h} {}", music_encode(&m).0);
                            let mut b = MusicBuild::default();
                            musicbuild_open_page(&mut b, &mut a, music_encode(&m), 1404, 1872);
                            assert_eq!(b.m.n, m.n, "{at}");
                            musicbuild_draw(&mut b, &mut a);
                            let r = b.rect;
                            assert!(r.x >= 0 && r.x + r.w <= w, "{at}: the card {r:?}");
                            assert!(r.y >= gui_status_h() + ui_px(8.0) && r.y + r.h <= h - ui_px(8.0), "{at}: the card {r:?}");
                            let hits = &b.hits.h;
                            for id in [B_CANCEL, B_DONE, B_PRESET] {
                                assert!(hits.iter().any(|x| x.id == id), "{at}: no hit {id}");
                            }
                            let mut least = i32::MAX;
                            for (i, x) in hits.iter().enumerate() {
                                assert!(x.r.x >= r.x && x.r.y >= r.y && x.r.x + x.r.w <= r.x + r.w && x.r.y + x.r.h <= r.y + r.h,
                                    "{at}: hit {} {} at {:?} off the card {r:?}", x.id, x.arg, x.r);
                                assert!(x.r.w >= ui_px(72.0) && x.r.h >= ui_px(72.0), "{at}: hit {} {} at {:?}", x.id, x.arg, x.r);
                                least = least.min(x.r.w.min(x.r.h));
                                for y in &hits[i + 1..] {
                                    let apart = x.r.x + x.r.w <= y.r.x || y.r.x + y.r.w <= x.r.x || x.r.y + x.r.h <= y.r.y || y.r.y + y.r.h <= x.r.y;
                                    assert!(apart, "{at}: hits {} {} at {:?} and {} {} at {:?}", x.id, x.arg, x.r, y.id, y.arg, y.r);
                                }
                            }
                            let cuts = CUTS.with(|c| std::mem::take(&mut *c.borrow_mut()));
                            assert!(cuts.is_empty(), "{at}: {cuts:?}");
                            if m.n == 3 && lang == "en" {
                                println!("{at}: {g:?}, the card {r:?}, the smallest hit {least} px");
                            }
                            musicbuild_free(&mut b);
                        }
                        canvas_free(&mut a.screen);
                    }
                }
            }
        }
        font_set_overflow_hook(None);
        i18n_set("en");
        ui_set_theme(UiTheme::Gothic);
        gui_status_style(1, false);
    }

    // On the Scribes' screens (1860 x 2480, 1920 x 2560, 1986 x 2648), upright and sideways, at every status bar
    // size and in both themes, the sheet keeps its regular layout (#363 changes only a screen with less room).
    #[test]
    fn custom_music_keeps_its_layout_on_the_scribes_screens() {
        assert_eq!(font_init(), 0);
        ui_init(300.0);
        for theme in [UiTheme::Gothic, UiTheme::Classic] {
            ui_set_theme(theme);
            for size in 0..STATUS_SIZES {
                gui_status_style(size, false);
                for (w, h) in [(1860, 2480), (1920, 2560), (1986, 2648)] {
                    for (w, h) in [(w, h), (h, w)] {
                        let a = App { w, h, dpi: 300.0, ..Default::default() };
                        let rh = row_h(&a);
                        assert_eq!(geom(&a), Geom { rh, grid: rh, side: false, short: false }, "{theme:?} bar {size} {w}x{h}");
                    }
                }
            }
        }
        ui_set_theme(UiTheme::Gothic);
        gui_status_style(1, false);
    }
}

//! stickersheet.rs: the Stickers sheet (issue #403), from the tool picker's Stickers: the sticker library
//! (stickers.rs) as tiles, newest first, a page of them at a time, in the editor's Paper sheet's place and grid. A tap
//! on a tile closes the sheet and places that sticker on the open page (select.rs sel_place_sticker): in the middle of
//! the view, selected, one undo step.
//!
//! The previews are drawn here, in the editor's process, one tile a tick while the sheet is open (stickersheet_tick):
//! the sticker read and drawn as a page of its box's size with plain page_render, which reads the pens as it goes
//! (work_pump), so a dense sticker never stalls the pen; then fitted to its tile, never made larger than it is. They
//! are kept while their page of tiles is on screen and freed with it, as the Templates sheet keeps its previews. A
//! sticker that does not read (gone since the sheet opened, damaged, or a later version's) keeps its tile, crossed
//! out; a tap on it says why. The tiles drawn since the last show go to the panel together, at most every SHOW_MS or
//! when the page's last one is drawn, rather than a refresh a tile.
//!
//! The sheet is where the library is kept (the owner, 2026-12-07: Files does not list sticker files unless asked to,
//! a collection is not a folder of files). Its header says how many there are and has Edit: in Edit a tap on a tile
//! chooses it (one or several), Rename names the one chosen on the on-screen keyboard, and Delete moves the ones
//! chosen to Grimoire's trash, as Files' Delete does (stickers.rs sticker_rename and sticker_trash, through the storage
//! layer), asking first when there is more than one; Done leaves Edit. The sheet reads the folder each time it opens
//! and after each change. Names are the owner's: never logged.

use crate::prelude::*;

/// The tiles drawn since the last show go to the panel at most this often (ms), and at once when the page's last
/// preview is drawn.
const SHOW_MS: u32 = 300;
/// A sticker larger than this (page px, its box's width times its height) has no preview: its tile shows the sign
/// for a picture, and a tap still places it. A selection of a whole Colorsoft page is 5.3 million.
const PREVIEW_MAX_PX: i64 = 16 << 20;

/// The hits it registers as it draws: a tile (arg: its index in the list), the page buttons, Cancel, the header's
/// Edit (Done in Edit), Edit's Rename and Delete, and the Delete question's two answers.
pub const SK_HIT_TILE: i32 = 1;
pub const SK_HIT_PREV: i32 = 2;
pub const SK_HIT_NEXT: i32 = 3;
pub const SK_HIT_CANCEL: i32 = 4;
pub const SK_HIT_EDIT: i32 = 5;
pub const SK_HIT_RENAME: i32 = 6;
pub const SK_HIT_DELETE: i32 = 7;
pub const SK_HIT_ASK_DELETE: i32 = 8;
pub const SK_HIT_ASK_KEEP: i32 = 9;
/// New pixel art (issue #406), in the header beside the title
pub const SK_HIT_PIXEL: i32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkResult {
    #[default]
    None,
    /// drawn again where it changed (another page of tiles, Edit, a tile chosen, the keyboard opened, the question,
    /// a delete): refresh the rect given
    Changed,
    /// Rename's keyboard closed: compose the rect given again (the page it covered beside the sheet) and refresh it
    Redraw,
    /// a tile tapped: the host reads stickersheet_picked, closes the sheet and places the sticker
    Picked,
    /// Cancel, or a tap outside the sheet: closed
    Cancel,
    /// New pixel art (issue #406): closed; the host opens the pixel editor
    NewPixel,
}

/// A tile's preview.
#[derive(Clone, Debug, Default)]
enum Preview {
    /// not drawn yet
    #[default]
    Waiting,
    Ready(Canvas),
    /// it reads, but is too large to draw (PREVIEW_MAX_PX): placed all the same
    TooLarge,
    /// it does not read: crossed out; a tap says why
    Failed(StickerErr),
}

#[derive(Clone, Debug, Default)]
pub struct StickerSheet {
    pub open: bool,
    /// on screen, as last drawn
    pub rect: Rect,
    pub hits: HitList,
    pub press: Press,
    /// the button or tile pressed, shown pressed until the lift (app_press_feedback)
    pub pressed: Option<Rect>,
    /// the library as the sheet opened (stickers_list), and each one's preview
    pub list: Vec<StickerEntry>,
    previews: Vec<Preview>,
    /// as last laid out: the page of tiles shown (from 0), how many pages, tiles a page, and a tile's size
    pub page: i32,
    pub pages: i32,
    pub per: i32,
    tile: (i32, i32),
    /// after SkResult::Picked: the one tapped (an index into list)
    pub picked: i32,
    /// screen rect of the tiles drawn since the last show, and when the last show was (now_ms)
    fresh: Rect,
    shown_at: u32,
    /// Edit (the header's Edit, until its Done): a tap on a tile chooses it or lets it go, and Rename and Delete act
    /// on the stickers chosen (by their files, which outlast a reload of the list)
    pub edit: bool,
    pub chosen: Vec<String>,
    /// the question before more than one sticker is deleted is up, and its card
    pub asking: bool,
    ask_rect: Rect,
    /// a contact that came down on the question before it had been shown (app_asked_seen): it answers nothing, down
    /// to its lift
    swallow: bool,
    /// Rename's keyboard, the file it renames, and whether the contact under way came down on the keyboard
    pub kb: Keyboard,
    renaming: String,
    on_kb: bool,
    /// the row of buttons at the bottom, as last drawn (what a tile chosen refreshes with the tile)
    row: Rect,
}

/// Opens it on the library as it is now, on its first page.
pub fn stickersheet_open(s: &mut StickerSheet) {
    let list = stickers_list();
    let previews = vec![Preview::Waiting; list.len()];
    *s = StickerSheet { open: true, list, previews, picked: -1, pages: 1, ..Default::default() };
    qlog!("stickers: the sheet opened on %d stickers", s.list.len() as i32);
}

/// Closes it and lets go of its list and previews (also when it is closed already).
pub fn stickersheet_close(s: &mut StickerSheet) {
    *s = StickerSheet { picked: -1, ..Default::default() };
}

/// After SkResult::Picked, until stickersheet_close: the sticker tapped.
pub fn stickersheet_picked(s: &StickerSheet) -> Option<&StickerEntry> {
    usize::try_from(s.picked).ok().and_then(|k| s.list.get(k))
}

// The list read again after a change (a rename, a delete), on the same page where it still has one: the previews of
// the files still there kept (the one renamed, `carried`, keeps its own), the files chosen that are gone let go.
fn reload(s: &mut StickerSheet, carried: Option<(&str, &str)>) {
    let old: Vec<(String, Preview)> = s.list.drain(..).map(|e| e.file).zip(s.previews.drain(..)).collect();
    s.list = stickers_list();
    s.previews = s
        .list
        .iter()
        .map(|e| {
            let was = carried.filter(|(_, to)| *to == e.file).map_or(e.file.as_str(), |(from, _)| from);
            old.iter().find(|(f, _)| f == was).map_or(Preview::Waiting, |(_, p)| p.clone())
        })
        .collect();
    let list = &s.list;
    s.chosen.retain(|f| list.iter().any(|e| e.file == *f));
    if s.list.is_empty() {
        s.edit = false;
    }
}

/// After SkResult::Picked: why the sticker tapped will not read, when its tile already found it so (None: read it).
pub fn stickersheet_picked_err(s: &StickerSheet) -> Option<StickerErr> {
    match usize::try_from(s.picked).ok().and_then(|k| s.previews.get(k)) {
        Some(Preview::Failed(e)) => Some(*e),
        _ => None,
    }
}

// The sticker in file `file` drawn as a picture no larger than tw x th (never scaled up): its page, its box's size,
// drawn whole by page_render (which reads the pens as it goes), then fitted. One whose drawing would take more than
// STICKER_WORK_MAX is refused by sticker_read before anything is drawn (crossed out: TooLarge).
fn render_preview(file: &str, tw: i32, th: i32, dpi: f32) -> Preview {
    let g = match sticker_read(file) {
        Ok(g) => g,
        Err(e) => return Preview::Failed(e),
    };
    if g.w <= 0 || g.h <= 0 || g.w as i64 * g.h as i64 > PREVIEW_MAX_PX || tw <= 0 || th <= 0 {
        return Preview::TooLarge;
    }
    let mut p = page_new(g.w, g.h, PAPER_BLANK);
    p.strokes = g.strokes;
    let mut full = Canvas::default();
    if canvas_init(&mut full, p.w, p.h) != 0 {
        return Preview::TooLarge;
    }
    page_render(&mut full, &p, Rect { x: 0, y: 0, w: p.w, h: p.h }, dpi);
    let sc = (tw as f32 / p.w as f32).min(th as f32 / p.h as f32).min(1.0);
    if sc >= 1.0 {
        return Preview::Ready(full);
    }
    let (pw, ph) = (((p.w as f32 * sc) as i32).max(1), ((p.h as f32 * sc) as i32).max(1));
    let mut small = Canvas::default();
    if canvas_init(&mut small, pw, ph) != 0 {
        return Preview::TooLarge;
    }
    // (thin ink kept dark, as the paper previews keep their lines)
    canvas_downsample_keep_lines(&mut small, &full, 0.6);
    Preview::Ready(small)
}

// A tile's name under it, on one line no wider than the tile: centred, or cut short as names are (the fit check does
// not hear of a name, which is the owner's).
fn tile_name(c: &mut Canvas, tr: Rect, name: &str) {
    let px = ui_small_size() * 0.9;
    let lr = Rect { x: tr.x, y: tr.y + tr.h + ui_px(16.0), w: tr.w, h: ui_px(64.0) };
    let w = font_measure(FontFace::Regular, px, name);
    if w < lr.w {
        font_draw_left_name(c, FontFace::Regular, px, Rect { x: lr.x + (lr.w - w) / 2, w: w + 1, ..lr }, name, 0);
    } else {
        font_draw_left_name(c, FontFace::Regular, px, lr, name, 0);
    }
}

// A sign in gray in the middle of a tile: an hourglass while its preview is drawn, the sign for no for one that does
// not read, a picture for one too large to draw.
fn tile_sign(c: &mut Canvas, tr: Rect, icon: IconKind) {
    let s = tr.w / 4;
    ui_icon(c, icon, Rect { x: tr.x + (tr.w - s) / 2, y: tr.y + (tr.h - s) / 2, w: s, h: s }, 170);
}

// The tile of list entry k in rect tr, and its hit.
fn draw_tile(s: &mut StickerSheet, c: &mut Canvas, k: usize, tr: Rect) {
    canvas_fill(c, tr, 255);
    match &s.previews[k] {
        Preview::Ready(pv) => {
            let (x, y) = (tr.x + (tr.w - pv.w) / 2, tr.y + (tr.h - pv.h) / 2);
            canvas_blit(c, pv, Rect { x: 0, y: 0, w: pv.w, h: pv.h }, x, y);
        }
        Preview::Waiting => tile_sign(c, tr, IconKind::Hourglass),
        Preview::TooLarge => tile_sign(c, tr, IconKind::Image),
        Preview::Failed(_) => tile_sign(c, tr, IconKind::Ban),
    }
    let chosen = s.edit && s.chosen.contains(&s.list[k].file);
    ui_frame(c, tr, ui_px(12.0), 0, false, if chosen { ui_px(9.0) } else { ui_px(3.0) });
    if chosen {
        // (a check in the corner too: a chosen tile reads as chosen without its neighbours to compare with)
        let m = ui_px(64.0);
        let cr = Rect { x: tr.x + tr.w - m - ui_px(14.0), y: tr.y + ui_px(14.0), w: m, h: m };
        ui_frame(c, cr, m / 2, 0, true, 0);
        ui_icon(c, IconKind::Check, rect_inflate(cr, -ui_px(10.0)), 255);
    }
    tile_name(c, tr, &sticker_name_shown(&s.list[k].name));
    hits_add(&mut s.hits, Rect { x: tr.x, y: tr.y, w: tr.w, h: tr.h + ui_px(90.0) }, SK_HIT_TILE, k as i32);
}

// The grid's cell k (from the page's first) inside the sheet's inside `in_`.
fn cell(in_: Rect, g: &PaperGrid, gap: i32, k: i32) -> Rect {
    let gridw = g.cols * g.tw + (g.cols - 1) * gap;
    Rect { x: in_.x + (in_.w - gridw) / 2 + (k % g.cols) * (g.tw + gap), y: in_.y + (k / g.cols) * g.cell_h, w: g.tw, h: g.th }
}

// The empty library: what makes a sticker.
fn draw_empty(c: &mut Canvas, r: Rect) {
    let pad = ui_px(40.0);
    let w = Rect { x: r.x + pad, y: r.y + ui_px(40.0), w: r.w - 2 * pad, h: ui_px(100.0) };
    // TRANSLATORS: the heading of the Stickers sheet when the library has no sticker (1560 px at 64 px in bold,
    // sideways 2180).
    font_draw_centered(c, FontFace::Bold, ui_title_size(), w, tr("No stickers yet"), 0);
    // TRANSLATORS: under it, an invitation to save the first one, centred (up to 4 lines of 1560 px at 44 px, sideways
    // 2180): Select and Save sticker as the tool picker and Select mode's bar name them.
    let text = tr("Draw something you will want again, select it with Select in the tool picker, then tap Save sticker under the selection. It waits here for any page.");
    let line = ui_px(62.0);
    let n = clampi(font_wrap_lines(FontFace::Regular, ui_text_size(), text, w.w, None), 1, 4);
    font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect { x: w.x, y: w.y + ui_px(150.0), w: w.w, h: n * line }, text, 4, line, true, 0);
}

/// Draws it into a.screen; its rect.
pub fn stickersheet_draw(s: &mut StickerSheet, a: &mut App) -> Rect {
    hits_clear(&mut s.hits);
    s.pressed = None;
    let mut g = PaperGrid::default();
    s.rect = paper_sheet_rect(a, &mut g);
    let c = &mut a.screen;
    let title = if s.list.is_empty() {
        // TRANSLATORS: the title of the Stickers sheet (saved selections to place on a page), which the tool picker's
        // Stickers opens, while it has none (1560 px at 64 px).
        tr("Stickers").to_string()
    } else {
        // TRANSLATORS: the title of the Stickers sheet with how many stickers the library holds, %d from 1 to 500
        // (about 1100 px at 64 px: Edit stands at the title's right).
        cformat!(tr("Stickers (%d)"), s.list.len() as i32)
    };
    let in_ = ui_sheet(c, s.rect, &title);
    if !s.list.is_empty() {
        // Edit (Done in Edit) at the header's right, inside its band and the Gothic card's inner frame.
        let (th, top, side) = if ui_theme() == UiTheme::Gothic { (ui_px(130.0), ui_px(24.0), ui_px(44.0)) } else { (ui_px(120.0), ui_px(16.0), ui_px(36.0)) };
        let label = if s.edit {
            // TRANSLATORS: the Stickers sheet's button that leaves Edit, in its header (about 300 px at 44 px).
            tr("Done")
        } else {
            // TRANSLATORS: the Stickers sheet's button that starts Edit (choose stickers to rename or delete), in its
            // header (about 300 px at 44 px).
            tr("Edit")
        };
        let eh = th - 2 * top + ui_px(4.0);
        let ew = ui_px(300.0).max(ui_button_need_w(eh, IconKind::None, label, ButtonStyle::Plain)).min(s.rect.w / 3);
        let er = Rect { x: s.rect.x + s.rect.w - side - ew, y: s.rect.y + top, w: ew, h: eh };
        ui_button(c, er, IconKind::None, label, if s.edit { ButtonStyle::Selected } else { ButtonStyle::Plain });
        hits_add(&mut s.hits, er, SK_HIT_EDIT, 0);
    }
    // (New pixel art, issue #406: in the header's room beside the title, but in Edit)
    if !s.edit {
        let right = s.hits.h.iter().find(|h| h.id == SK_HIT_EDIT).map_or(s.rect.x + s.rect.w, |h| h.r.x);
        let pr = pixel_entry_rect(s.rect, &title, right);
        if !rect_is_empty(pr) {
            ui_button(c, pr, IconKind::None, pixel_entry_label(), ButtonStyle::Plain);
            hits_add(&mut s.hits, pr, SK_HIT_PIXEL, 0);
        }
    }
    let gap = paper_label_gap(g.cols, g.tw, in_.w);
    s.per = (g.cols * g.rows).max(1);
    s.pages = ((s.list.len() as i32 + s.per - 1) / s.per).max(1);
    s.page = clampi(s.page, 0, s.pages - 1);
    s.tile = (g.tw, g.th);
    let (bw, bh) = (ui_px(380.0), ui_px(140.0));
    let by = in_.y + in_.h - bh;
    s.row = Rect { x: in_.x, y: by, w: in_.w, h: bh };
    // The row: Cancel at the right, or in Edit Rename and Delete at the left (Rename for one sticker chosen, Delete
    // for one or more); the page buttons take the other end.
    let edit_w = if s.edit { (2 * bw + ui_px(20.0)).min(in_.w * 3 / 5) } else { 0 };
    if s.edit {
        let w = (edit_w - ui_px(20.0)) / 2;
        let rn = Rect { x: in_.x, y: by, w, h: bh };
        let dl = Rect { x: in_.x + w + ui_px(20.0), y: by, w, h: bh };
        let n = s.chosen.len();
        ui_button(c, rn, IconKind::None, tr("Rename"), if n == 1 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        ui_button(c, dl, IconKind::None, tr("Delete"), if n >= 1 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        if n == 1 {
            hits_add(&mut s.hits, rn, SK_HIT_RENAME, 0);
        }
        if n >= 1 {
            hits_add(&mut s.hits, dl, SK_HIT_DELETE, 0);
        }
    } else {
        let cancel = Rect { x: in_.x + in_.w - bw, y: by, w: bw, h: bh };
        ui_button(c, cancel, IconKind::None, tr("Cancel"), ButtonStyle::Plain);
        hits_add(&mut s.hits, cancel, SK_HIT_CANCEL, 0);
    }
    // Only the previews of the tiles on screen stay in memory.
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
        // (the page buttons and the page line from the left, Cancel at the right; in Edit at the right, Rename and
        // Delete at the left: the line takes what is left beside them where the row has not its 440 px, and is left
        // out where too little is)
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
            hits_add(&mut s.hits, pr, SK_HIT_PREV, 0);
        }
        if s.page < s.pages - 1 {
            hits_add(&mut s.hits, nr, SK_HIT_NEXT, 0);
        }
        if lw > 0 {
            font_draw_centered(c, FontFace::Bold, ui_text_size(), lr, &pl, 0);
        }
    }
    draw_over(s, a);
    s.rect
}

// What stands over the tiles: the Delete question, or Rename's keyboard (drawn whole, and the toasts kept above it).
fn draw_over(s: &mut StickerSheet, a: &mut App) {
    if s.asking {
        draw_question(s, &mut a.screen);
    }
    if s.kb.open {
        let screen = Rect { x: 0, y: 0, w: a.w, h: a.h };
        keyboard_draw(&mut s.kb, &mut a.screen, screen);
        a.toast_floor = s.kb.area.y;
    }
}

// The question before more than one sticker is deleted, in the middle of the sheet, its answers its only hits (the
// question's are found first: added last).
fn draw_question(s: &mut StickerSheet, c: &mut Canvas) {
    let n = s.chosen.len() as i64;
    let w = ui_px(1100.0).min(s.rect.w - ui_px(80.0));
    let h = ui_px(420.0);
    let q = Rect { x: s.rect.x + (s.rect.w - w) / 2, y: s.rect.y + (s.rect.h - h) / 2, w, h };
    s.ask_rect = q;
    let in_ = ui_sheet(c, q, "");
    // TRANSLATORS: the question before the stickers chosen on the Stickers sheet go to Grimoire's trash (more than
    // one: %d from 2), up to 2 lines of about 1000 px at 44 px; Files' Trash can restore them.
    let text = cformat!(ng_("Delete %d sticker?", "Delete %d stickers?", n), n as i32);
    let (bw, bh) = ((in_.w - ui_px(30.0)) / 2, ui_px(130.0));
    let line = ui_px(62.0);
    let tr_ = Rect { x: in_.x, y: in_.y, w: in_.w, h: in_.h - bh - ui_px(20.0) };
    let lines = clampi(font_wrap_lines(FontFace::Bold, ui_text_size(), &text, tr_.w, None), 1, 2);
    let ty = tr_.y + (tr_.h - lines * line) / 2;
    font_draw_wrapped(c, FontFace::Bold, ui_text_size(), Rect { x: tr_.x, y: ty, w: tr_.w, h: lines * line }, &text, 2, line, true, 0);
    let by = in_.y + in_.h - bh;
    let keep = Rect { x: in_.x, y: by, w: bw, h: bh };
    let del = Rect { x: in_.x + in_.w - bw, y: by, w: bw, h: bh };
    // TRANSLATORS: the answer to "Delete 3 stickers?" that deletes nothing (about 480 px at 44 px).
    ui_button(c, keep, IconKind::None, tr("Keep them"), ButtonStyle::Plain);
    ui_button(c, del, IconKind::None, tr("Delete"), ButtonStyle::Primary);
    hits_add(&mut s.hits, keep, SK_HIT_ASK_KEEP, 0);
    hits_add(&mut s.hits, del, SK_HIT_ASK_DELETE, 0);
}

// Rename's keyboard over the sheet, on the chosen sticker's name, along the bottom; the keyboard's rect.
fn rename_open(s: &mut StickerSheet, a: &mut App) -> Rect {
    let Some(e) = s.chosen.first().and_then(|f| s.list.iter().find(|e| e.file == *f)) else { return RECT_EMPTY };
    let (file, name) = (e.file.clone(), sticker_name_shown(&e.name));
    keyboard_open(&mut s.kb, c_("keyboard", "Name"), name.as_bytes());
    let screen = Rect { x: 0, y: 0, w: a.w, h: a.h };
    s.kb.area = keyboard_modal_rect(screen);
    s.renaming = file;
    s.on_kb = false;
    draw_over(s, a);
    s.kb.area
}

// Rename's keyboard closes (its Cancel, Back, a tap off it, or a rename done): the sheet drawn again, the keyboard's
// place to compose again (SkResult::Redraw).
fn rename_close(s: &mut StickerSheet, a: &mut App, dirty: &mut Rect) -> SkResult {
    let area = s.kb.area;
    keyboard_close(&mut s.kb);
    s.kb.open = false;
    s.renaming.clear();
    s.on_kb = false;
    stickersheet_draw(s, a);
    *dirty = rect_union(s.rect, area);
    SkResult::Redraw
}

// Rename's Done: the name typed given to the sticker (sticker_rename). A name refused for itself (taken, or one the
// storage cannot hold) says why and keeps the keyboard up with it, to be changed; anything else closes the keyboard.
fn rename_done(s: &mut StickerSheet, a: &mut App, dirty: &mut Rect) -> SkResult {
    let typed = s.kb.text.as_str().to_string();
    let from = s.renaming.clone();
    match sticker_rename(&from, &typed) {
        Ok(StickerRenamed::To(to)) => {
            reload(s, Some((&from, &to)));
            s.chosen = vec![to];
            rename_close(s, a, dirty)
        }
        Ok(StickerRenamed::Unchanged) => rename_close(s, a, dirty),
        Err(e) if e.keep_typing => {
            // (the keyboard up again as it was, Done having put it down, its Done no longer pressed, the toast above
            // it)
            s.kb.open = true;
            draw_over(s, a);
            *dirty = s.kb.area;
            app_toast(a, &e.text, 3000);
            SkResult::Changed
        }
        Err(e) => {
            app_toast(a, &e.text, 3000);
            reload(s, None);
            rename_close(s, a, dirty)
        }
    }
}

// The stickers chosen to Grimoire's trash (sticker_trash), the list read again; one toast says what happened.
fn delete_chosen(s: &mut StickerSheet, a: &mut App, dirty: &mut Rect) -> SkResult {
    let files = std::mem::take(&mut s.chosen);
    let mut moved = 0;
    let mut failed = false;
    for f in &files {
        match sticker_trash(f) {
            Ok(_) => moved += 1,
            Err(e) => {
                failed = true;
                qlog!("stickers: one was not moved to the trash (%s)", &format!("{e:?}"));
            }
        }
    }
    s.asking = false;
    reload(s, None);
    stickersheet_draw(s, a);
    *dirty = s.rect;
    let place = sticker_trash_label();
    let text = if failed {
        tr("Couldn't move to trash.").to_string()
    } else if moved == 1 {
        cformat!(tr("Moved to %s"), place.as_str())
    } else {
        // TRANSLATORS: a toast: the stickers chosen on the Stickers sheet went to Grimoire's trash (%d from 2; %s the
        // trash, "grimoire/trash"), one line of about 1700 px at 44 px in bold.
        cformat!(ng_("Moved %d sticker to %s", "Moved %d stickers to %s", moved as i64), moved, place.as_str())
    };
    app_toast(a, &text, 3000);
    SkResult::Changed
}

/// Back (Close menu, Go back) on the sheet: one layer of it goes, Rename's keyboard first (Redraw), then the Delete
/// question, then Edit (Changed); from the tiles the sheet closes (Cancel). The host then does as for a tap's.
pub fn stickersheet_back(s: &mut StickerSheet, a: &mut App, dirty: &mut Rect) -> SkResult {
    *dirty = RECT_EMPTY;
    if !s.open {
        return SkResult::None;
    }
    s.swallow = false;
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
        stickersheet_draw(s, a);
        *dirty = s.rect;
        return SkResult::Changed;
    }
    s.open = false;
    *dirty = s.rect;
    SkResult::Cancel
}

/// Pointer phase 0 down / 1 move / 2 up, ev the contact's event. Picked (a tile tapped), Cancel (its Cancel, or a
/// tap outside it): the host recomposes *dirty; after Picked it reads stickersheet_picked, then calls
/// stickersheet_close. Changed: drawn again, refresh *dirty. Redraw: Rename's keyboard closed, compose *dirty again.
/// With Rename's keyboard up a contact on it types (app_keyboard_pointer: a hardware key's too, app_type_text), and
/// one off it cancels the rename at its lift, as the link card's Rename does.
pub fn stickersheet_pointer(s: &mut StickerSheet, a: &mut App, phase: i32, ev: &InEvent, dirty: &mut Rect) -> SkResult {
    *dirty = RECT_EMPTY;
    if !s.open {
        return SkResult::None;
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
                _ => SkResult::None,
            };
        }
        return if phase == 2 { rename_close(s, a, dirty) } else { SkResult::None };
    }
    if s.swallow {
        if phase == 2 {
            s.swallow = false;
        }
        return SkResult::None;
    }
    if phase == 0 && s.asking && !app_asked_seen(a, ev) {
        // The question has not been shown, or only just: this contact came down on what was there before it (the
        // second of two taps on Delete). It answers nothing, down to its lift, wherever it landed.
        s.swallow = true;
        return SkResult::None;
    }
    let find = |s: &StickerSheet, x: f32, y: f32| {
        hits_find(&s.hits, x, y).filter(|h| !s.asking || h.id == SK_HIT_ASK_DELETE || h.id == SK_HIT_ASK_KEEP).copied()
    };
    if phase == 0 {
        press_begin(&mut s.press, x, y, t);
        if let Some(h) = find(s, x, y).filter(|_| rect_contains(s.rect, x as i32, y as i32)) {
            app_press_feedback(a, h.r);
            s.pressed = Some(h.r);
        }
        return SkResult::None;
    }
    press_move(&mut s.press, x, y);
    if phase != 2 {
        return SkResult::None;
    }
    s.press.down = false;
    // (the button let go is refreshed with whatever the tap changed: a branch that draws elsewhere, the question
    // or the keyboard, keeps it in its rect)
    let released = app_press_release(a, &mut s.pressed);
    let r = tap_up(s, a, dirty);
    *dirty = rect_union(*dirty, released);
    r
}

// The lift of a contact on the sheet with no keyboard up: what it tapped, done (stickersheet_pointer).
fn tap_up(s: &mut StickerSheet, a: &mut App, dirty: &mut Rect) -> SkResult {
    let find = |s: &StickerSheet, x: f32, y: f32| {
        hits_find(&s.hits, x, y).filter(|h| !s.asking || h.id == SK_HIT_ASK_DELETE || h.id == SK_HIT_ASK_KEEP).copied()
    };
    let inside = rect_contains(s.rect, s.press.x0 as i32, s.press.y0 as i32);
    if s.asking && !rect_contains(s.ask_rect, s.press.x0 as i32, s.press.y0 as i32) {
        // (a tap off the question keeps them, the sheet staying)
        s.asking = false;
        stickersheet_draw(s, a);
        *dirty = s.rect;
        return SkResult::Changed;
    }
    if !inside {
        *dirty = s.rect; // a tap outside the sheet cancels
        s.open = false;
        return SkResult::Cancel;
    }
    let Some(h) = find(s, s.press.x0, s.press.y0) else { return SkResult::None };
    if !press_is_tap(&s.press, h.r) {
        return SkResult::None;
    }
    match h.id {
        SK_HIT_CANCEL => {
            *dirty = s.rect;
            s.open = false;
            SkResult::Cancel
        }
        SK_HIT_TILE if s.edit && h.arg >= 0 && (h.arg as usize) < s.list.len() => {
            let f = s.list[h.arg as usize].file.clone();
            if let Some(k) = s.chosen.iter().position(|c| *c == f) {
                s.chosen.remove(k);
            } else {
                s.chosen.push(f);
            }
            stickersheet_draw(s, a);
            *dirty = rect_union(h.r, s.row);
            SkResult::Changed
        }
        SK_HIT_TILE if h.arg >= 0 && (h.arg as usize) < s.list.len() => {
            s.picked = h.arg;
            s.open = false; // (the list stays for stickersheet_picked until stickersheet_close)
            *dirty = s.rect;
            SkResult::Picked
        }
        SK_HIT_PREV | SK_HIT_NEXT => {
            s.page = clampi(s.page + if h.id == SK_HIT_NEXT { 1 } else { -1 }, 0, s.pages - 1);
            s.fresh = RECT_EMPTY;
            stickersheet_draw(s, a);
            *dirty = s.rect;
            SkResult::Changed
        }
        SK_HIT_EDIT => {
            s.edit = !s.edit;
            s.chosen.clear();
            stickersheet_draw(s, a);
            *dirty = s.rect;
            SkResult::Changed
        }
        SK_HIT_RENAME if s.chosen.len() == 1 => {
            *dirty = rename_open(s, a);
            SkResult::Changed
        }
        SK_HIT_DELETE if s.chosen.len() > 1 => {
            // More than one: asked first (the owner, 2026-12-07); its frame must be seen before it is answered.
            s.asking = true;
            stickersheet_draw(s, a);
            app_ask(a);
            *dirty = s.ask_rect;
            SkResult::Changed
        }
        SK_HIT_DELETE if s.chosen.len() == 1 => delete_chosen(s, a, dirty),
        SK_HIT_ASK_DELETE => delete_chosen(s, a, dirty),
        SK_HIT_ASK_KEEP => {
            s.asking = false;
            stickersheet_draw(s, a);
            *dirty = s.rect;
            SkResult::Changed
        }
        SK_HIT_PIXEL => {
            *dirty = s.rect;
            s.open = false;
            SkResult::NewPixel
        }
        _ => SkResult::None,
    }
}

/// From the host's tick while it is open (and no contact is on it): the next preview of the page shown drawn, one a
/// tick, into its tile on a.screen. True with *dirty when the tiles drawn since the last show are to go to the panel:
/// SHOW_MS after the last show, or the page's last preview drawn.
pub fn stickersheet_tick(s: &mut StickerSheet, a: &mut App, now: u32, dirty: &mut Rect) -> bool {
    *dirty = RECT_EMPTY;
    if !s.open || s.press.down || s.rect.w <= 0 || s.kb.open || s.asking {
        return false;
    }
    let first = (s.page * s.per) as usize;
    let last = (first + s.per as usize).min(s.list.len());
    if let Some(k) = (first..last).find(|&k| matches!(s.previews[k], Preview::Waiting)) {
        // (inside the tile's frame with room round it: a sticker's ink reaches its box's edges)
        let pad = ui_px(24.0);
        let (tw, th) = (s.tile.0 - 2 * pad, s.tile.1 - 2 * pad);
        let t0 = now_ms();
        s.previews[k] = render_preview(&s.list[k].file, tw, th, a.dpi);
        if let Preview::Failed(e) = s.previews[k] {
            qlog!("stickers: a sticker on the sheet does not read (%s)", sticker_err_name(e));
        }
        let ms = now_ms().wrapping_sub(t0);
        if ms >= 200 {
            qlog!("stickers: a preview took %u ms", ms);
        }
        // the sheet drawn again (its tile now with the preview), the tile's place kept for the next show
        stickersheet_draw(s, a);
        let tile = s.hits.h.iter().find(|h| h.id == SK_HIT_TILE && h.arg == k as i32).map_or(s.rect, |h| h.r);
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

/// The headless runner's "stickers.*" keys for the sheet (key without the prefix; docs/SIM.md): sheet (1 while it is
/// open, else 0), names (its tiles' names in order, joined by |), ready (how many of the page shown have their
/// previews: drawn, too large or crossed out), failed (how many tiles are crossed out), page and pages (from 1),
/// title (its header's), edit (1 in Edit), chosen (the names chosen, in the list's order, joined by |), asking (1
/// while the Delete question is up), keyboard (1 while Rename's keyboard is) and text (what it holds). Empty values
/// while it is closed, but sheet's. None for a key it does not know.
pub fn stickersheet_probe(s: &StickerSheet, key: &str) -> Option<String> {
    const KEYS: [&str; 11] = ["names", "ready", "failed", "page", "pages", "title", "edit", "chosen", "asking", "keyboard", "text"];
    if key == "sheet" {
        return Some((s.open as i32).to_string());
    }
    if !s.open {
        return KEYS.contains(&key).then(String::new);
    }
    let first = (s.page * s.per.max(1)) as usize;
    let last = (first + s.per.max(1) as usize).min(s.list.len());
    Some(match key {
        "names" => s.list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join("|"),
        "ready" => (first..last).filter(|&k| !matches!(s.previews[k], Preview::Waiting)).count().to_string(),
        "failed" => s.previews.iter().filter(|p| matches!(p, Preview::Failed(_))).count().to_string(),
        "page" => (s.page + 1).to_string(),
        "pages" => s.pages.to_string(),
        "title" => if s.list.is_empty() { tr("Stickers").to_string() } else { cformat!(tr("Stickers (%d)"), s.list.len() as i32) },
        "edit" => (s.edit as i32).to_string(),
        "chosen" => s.list.iter().filter(|e| s.chosen.contains(&e.file)).map(|e| e.name.as_str()).collect::<Vec<_>>().join("|"),
        "asking" => (s.asking as i32).to_string(),
        "keyboard" => (s.kb.open as i32).to_string(),
        "text" => if s.kb.open { s.kb.text.as_str().to_string() } else { String::new() },
        _ => return None,
    })
}

/// Where the runner's `stickers.NAME` taps (docs/SIM.md): tile.N (the list's N-th tile, from 0, while its page is
/// shown), prev, next, cancel, edit (Edit, or Done in Edit), rename, delete, ask.delete, ask.keep, pixel (New pixel art,
/// issue #406); None for another name, one not drawn now, or with the sheet closed. (Rename's keys, stickers.kb.KEY,
/// are the editor's.)
pub fn stickersheet_point(s: &StickerSheet, name: &str) -> Option<(f32, f32)> {
    if !s.open {
        return None;
    }
    let (id, arg) = match name {
        "prev" => (SK_HIT_PREV, 0),
        "next" => (SK_HIT_NEXT, 0),
        "cancel" => (SK_HIT_CANCEL, 0),
        "edit" => (SK_HIT_EDIT, 0),
        "pixel" => (SK_HIT_PIXEL, 0),
        "rename" => (SK_HIT_RENAME, 0),
        "delete" => (SK_HIT_DELETE, 0),
        "ask.delete" => (SK_HIT_ASK_DELETE, 0),
        "ask.keep" => (SK_HIT_ASK_KEEP, 0),
        _ => (SK_HIT_TILE, name.strip_prefix("tile.")?.parse::<i32>().ok()?),
    };
    let h = s.hits.h.iter().find(|h| h.id == id && h.arg == arg)?;
    Some(((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

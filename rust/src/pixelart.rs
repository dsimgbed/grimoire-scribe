//! pixelart.rs: pixel art (2.4, issue #406). The pixel editor, a sheet over the whole screen that the Stickers sheet's
//! New pixel art and the `pixel` action open, and pixel_group, the one way a grid of cells becomes ink.
//!
//! A piece is a grid of 8 to 128 cells each way (16, 32 or 64 square, or Custom), each cell empty, one of the panel's
//! 15 grays, or white. Its tools: the pencil (a cell for each pen sample, the cells between two samples walked so that
//! a fast drag leaves no gap), the eraser (empties cells: what lies under the piece shows through them, the owner's
//! rule of 2026-12-07), fill (the 4-connected cells of one value) and the picker (the value under the pen). One
//! gesture is one undo step (a copy of the grid, 16 KB at the most), up to PIX_UNDO_MAX of them.
//!
//! Out of it: Save sticker (into the sticker library, as "Pixel art N") and Place (on the open page, fitted to the
//! view, selected, one undo step). Either way the grid becomes cell strokes (brush.rs TIP_BALLPOINT_CELLS): a white
//! base for each run of painted cells in a row, then a stroke for each run of same-gray cells, so every painted cell
//! covers what lies under it; nothing for empty ones (docs/FORMAT.md, Cell strokes).
//!
//! On the panel, cells painted show at once with fast (DU) refreshes of their own rects, which draw grays as black or
//! white; the rect they cover is flashed clean (RefreshMode::Clean) once the pen pauses, as the editor cleans what
//! the eraser's fast refreshes leave (editor.rs du_wear_tick). No dithered preview.
//!
//! Nothing it holds is lost (2.4, the owner on 2.4.0-beta.1: "should someone spend 30 minutes on a sticker only to
//! accidentally press "place" with palm ... their progress will die"). The piece is a draft, root/pixel-draft.txt
//! (docs/FORMAT.md, Pixel art draft): written atomically whenever the editor closes for any reason (Close, Back,
//! Place, a notebook or Grimoire closing: editor_save_now) and DRAFT_SAVE_MS after its last change, and read at the
//! editor's first opening after a start. The editor opens on it every time: Place and Save sticker leave it as it is,
//! so the user can go straight back and keep working; only Clear (an undo step) empties it. The undo steps stay in
//! memory only. And a finger's tap on the controls waits PEN_HAND_MS after the pen (pointer_in): the palm of the hand
//! lifting off the last stroke taps nothing.

use crate::prelude::*;
use std::collections::VecDeque;

/// A grid's sides, in cells.
pub const PIX_MIN: i32 = 8;
pub const PIX_MAX: i32 = 128;
/// The square sizes it offers (the fourth is Custom).
pub const PIX_SIZES: [i32; 3] = [16, 32, 64];
/// A cell's value: 0 is empty, 1 to 15 the panel's grays (the cell 255 - 17 x level), PIX_WHITE white.
pub const PIX_WHITE: u8 = 16;
/// Undo steps kept (each a copy of the grid).
pub const PIX_UNDO_MAX: usize = 100;
/// The size a new piece starts at.
const PIX_FIRST: i32 = 32;
/// Place and Save sticker make the piece as large as fits this share of the view each way (cells of whole steps).
const FIT_SHARE: f32 = 0.8;
/// A finger taps none of the editor's controls while the pen is in range, nor this long after its last sign (the
/// later of its stroke's lift and its leaving range), measured with now_ms(). The hand that writes lifts off its last
/// stroke with the pen and its palm together: the pen leaves range within a few hundred ms, and the palm's heel,
/// which lies right over Place, Save sticker and Close at the bottom, comes off the glass in that same motion (the
/// owner on 2.4.0-beta.1: Place "accidentally pressed FREQUENTLY"). The notebook's finger hold waits FHOLD_PEN_MS
/// (500 ms) after the pen leaves range for the same hand; the bottom row under the heel takes 200 ms more. A finger
/// meant for a control comes later than that: the pen laid down, the hand moved and aimed. A pen's tap is never held
/// back. (The panel's palm size, TOUCH_F_BROAD, is not set on the devices: nothing calls touchgest_set_palm_major.)
pub const PEN_HAND_MS: u32 = 700;
/// The piece is written to its draft this long after its last change, with no contact down (and at every close): a
/// pause in the drawing, never during a stroke, at most one write in this time.
pub const DRAFT_SAVE_MS: u32 = 2000;
/// The draft's file and its largest size (128 rows of 128 cells and their line ends, and the two header lines).
const DRAFT_NAME: &str = "pixel-draft.txt";
const DRAFT_MAX_BYTES: usize = 32 * 1024;
const DRAFT_MAGIC: &str = "grimoire pixel draft 1";

/// A piece: w x h cells, row after row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixGrid {
    pub w: i32,
    pub h: i32,
    pub cells: Vec<u8>,
}

impl Default for PixGrid {
    fn default() -> PixGrid {
        PixGrid::new(PIX_FIRST, PIX_FIRST)
    }
}

impl PixGrid {
    /// An empty grid of w x h cells (each side held to PIX_MIN..PIX_MAX).
    pub fn new(w: i32, h: i32) -> PixGrid {
        let (w, h) = (w.clamp(PIX_MIN, PIX_MAX), h.clamp(PIX_MIN, PIX_MAX));
        PixGrid { w, h, cells: vec![0; (w * h) as usize] }
    }
    /// Cell (x, y)'s value; 0 outside the grid.
    pub fn get(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        self.cells[(y * self.w + x) as usize]
    }
    /// Cell (x, y) given value v; whether it changed (nothing outside the grid).
    pub fn set(&mut self, x: i32, y: i32, v: u8) -> bool {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return false;
        }
        let c = &mut self.cells[(y * self.w + x) as usize];
        let was = *c;
        *c = v;
        was != v
    }
    /// How many cells are not empty.
    pub fn count(&self) -> usize {
        self.cells.iter().filter(|&&v| v != 0).count()
    }
}

/// The cells of the 8-connected line from cell `from` to cell `to`, `from` left out (it is painted already): each step
/// one cell along the longer axis, the other rounded half up, so a row or a column is every cell along it.
pub fn pix_walk(from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
    let (di, dj) = (to.0 - from.0, to.1 - from.1);
    let n = di.abs().max(dj.abs());
    let step = |d: i32, k: i32| (2 * d * k + n).div_euclid(2 * n);
    (1..=n).map(|k| (from.0 + step(di, k), from.1 + step(dj, k))).collect()
}

/// Fill from cell (x, y): it and every cell 4-connected to it through cells of its value take value v. The cells
/// changed (none when (x, y) is outside the grid or already v).
pub fn pix_fill(g: &mut PixGrid, x: i32, y: i32, v: u8) -> Vec<(i32, i32)> {
    if x < 0 || y < 0 || x >= g.w || y >= g.h {
        return Vec::new();
    }
    let from = g.get(x, y);
    if from == v {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![(x, y)];
    g.set(x, y, v);
    while let Some((cx, cy)) = stack.pop() {
        out.push((cx, cy));
        for (nx, ny) in [(cx - 1, cy), (cx + 1, cy), (cx, cy - 1), (cx, cy + 1)] {
            if nx >= 0 && ny >= 0 && nx < g.w && ny < g.h && g.get(nx, ny) == from {
                g.set(nx, ny, v);
                stack.push((nx, ny));
            }
        }
    }
    out
}

// Where a resize to w x h puts the old grid's cell (0, 0): the two centred, an odd cell left over going to the right
// and the bottom.
fn resize_offset(g: &PixGrid, w: i32, h: i32) -> (i32, i32) {
    ((w - g.w).div_euclid(2), (h - g.h).div_euclid(2))
}

/// g made w x h cells (each side held to PIX_MIN..PIX_MAX), cropped or padded with empty cells around its centre.
pub fn pix_resized(g: &PixGrid, w: i32, h: i32) -> PixGrid {
    let mut out = PixGrid::new(w, h);
    let (ox, oy) = resize_offset(g, out.w, out.h);
    for y in 0..g.h {
        for x in 0..g.w {
            out.set(x + ox, y + oy, g.get(x, y));
        }
    }
    out
}

/// How many of g's cells that are not empty a resize to w x h would crop away.
pub fn pix_resize_loses(g: &PixGrid, w: i32, h: i32) -> usize {
    let (w, h) = (w.clamp(PIX_MIN, PIX_MAX), h.clamp(PIX_MIN, PIX_MAX));
    let (ox, oy) = resize_offset(g, w, h);
    let mut n = 0;
    for y in 0..g.h {
        for x in 0..g.w {
            let (nx, ny) = (x + ox, y + oy);
            if g.get(x, y) != 0 && (nx < 0 || ny < 0 || nx >= w || ny >= h) {
                n += 1;
            }
        }
    }
    n
}

/// The cell size (n steps of CELL_MM, 1 to CELL_STEPS_MAX) at which piece g fits FIT_SHARE of a view vw x vh page px
/// each way: the largest that does, or 1 (the paste scales a piece down to the page if it must).
pub fn pixel_fit_steps(g: &PixGrid, vw: i32, vh: i32, dpi: f32) -> i32 {
    let step = mm_to_px(CELL_MM, dpi);
    (1..=CELL_STEPS_MAX)
        .rev()
        .find(|&n| {
            let side = n as f32 * step;
            g.w as f32 * side <= FIT_SHARE * vw as f32 && g.h as f32 * side <= FIT_SHARE * vh as f32
        })
        .unwrap_or(1)
}

// A seed for the k-th stroke of a piece whose cells hash to `base` (FNV-1a, then a multiplicative step): different
// for each stroke of it, the same each time the same piece is made.
fn piece_seed(base: u32, k: u32) -> u32 {
    let x = base ^ k.wrapping_mul(0x9e37_79b9);
    let x = (x ^ (x >> 16)).wrapping_mul(0x7feb_352d);
    let x = (x ^ (x >> 15)).wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// Piece g as ink, its cells n steps of CELL_MM (1 to CELL_STEPS_MAX) on the page's grid, its top left cell at the
/// page's origin: a group as a lifted selection is (lasso.rs Group), which the paste (Place) and the sticker library
/// (Save sticker) take as they take any. Every cell painted covers what lies under it (the owner's rulings of
/// 2026-12-07: a gray cell is its own gray whatever ink is beneath, a white cell is white even on lined paper), so
/// the piece is laid in two passes. First a white base: one white cell stroke for each run of painted cells in a row,
/// whatever their values (white ink of the ballpoint's texture with the cells' tip, which paints white, not the paper;
/// not scoped to any floor, so it covers the layers below). Then the grays: one cell stroke for each run of
/// same-gray cells in a row, its gray exact over the white. A white cell is the base alone. Each stroke's points are
/// the middles of its run's first and last cells (one point for one cell), pressure 1; widths n x CELL_MM, opacity
/// level / 15 (white: 1). Empty cells give nothing, so what lies under them shows. A row of w cells gives at most
/// w + 1 strokes (a white base and w grays of alternating values), so 128 x 128 cells give at most 16,512, under the
/// clipboard's 20,000. The group's box is its cells' (the white base covers every painted cell); its page the grid's
/// size.
pub fn pixel_group(g: &PixGrid, n: i32, dpi: f32) -> Group {
    let n = n.clamp(1, CELL_STEPS_MAX);
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut prm);
    let w = n as f32 * CELL_MM;
    (prm.size_min_mm, prm.size_max_mm) = (w, w);
    let pitch = n as f64 * mm_to_px(CELL_MM, dpi) as f64;
    let mid = |i: i32| ((i as f64 + 0.5) * pitch) as f32;
    let mut base: u32 = 0x811c_9dc5;
    for &v in &g.cells {
        base = (base ^ v as u32).wrapping_mul(0x0100_0193);
    }
    // The runs of a row whose cells share a key (row, first cell, last cell, value): the white base's runs key every
    // painted cell alike, the grays' their value.
    let runs = |key: &dyn Fn(u8) -> u8| {
        let mut v: Vec<(i32, i32, i32, u8)> = Vec::new();
        for y in 0..g.h {
            let mut x = 0;
            while x < g.w {
                let k = key(g.get(x, y));
                let mut e = x;
                while e + 1 < g.w && key(g.get(e + 1, y)) == k {
                    e += 1;
                }
                if k != 0 {
                    v.push((y, x, e, k));
                }
                x = e + 1;
            }
        }
        v
    };
    let whites = runs(&|c| if c != 0 { PIX_WHITE } else { 0 });
    let grays = runs(&|c| if c == PIX_WHITE { 0 } else { c });
    let mut strokes: Vec<Box<Stroke>> = Vec::with_capacity(whites.len() + grays.len());
    let mut box_ = RECT_EMPTY;
    for &(y, x0, x1, v) in whites.iter().chain(grays.iter()) {
        let k = strokes.len() as u32;
        let mut p = prm;
        let o = if v == PIX_WHITE { 1.0 } else { v as f32 / 15.0 };
        (p.opacity_min, p.opacity_max) = (o, o);
        let mut s = if v == PIX_WHITE {
            stroke_new(TOOL_ERASER, &p, erase_seed(TOOL_BALLPOINT, piece_seed(base, k)))
        } else {
            stroke_new(TOOL_BALLPOINT, &p, piece_seed(base, k))
        };
        s.ext[2] = TIP_BALLPOINT_CELLS;
        let q = PenSample { x: mid(x0), y: mid(y), pressure: 1.0, ..Default::default() };
        stroke_append(&mut s, &q, dpi);
        if x1 > x0 {
            stroke_append(&mut s, &PenSample { x: mid(x1), ..q }, dpi);
        }
        box_ = rect_union(box_, s.bbox);
        strokes.push(s);
    }
    let last = brush_cell_rect(&prm, dpi, mid(g.w - 1), mid(g.h - 1));
    Group {
        w: last.x + last.w,
        h: last.y + last.h,
        strokes,
        links: Vec::new(),
        zlinks: Vec::new(), // fork: Zotero
        box_,
        src_nb: String::new(),
        src_pid: 0,
        ink: grays.len(),
        carried: whites.len(),
    }
}

/// The name Save sticker gives a piece: the first "Pixel art N" (N from 1) no sticker has. None when all are taken.
pub fn pixel_sticker_name() -> Option<String> {
    let names: Vec<String> = stickers_list().into_iter().map(|e| e.name.to_lowercase()).collect();
    for n in 1..=10_000 {
        let mut s = String::new();
        // TRANSLATORS: the name a piece of pixel art is saved under in the sticker library (the pixel editor's Save
        // sticker), a file name in grimoire/stickers that Files can change: %d counts from 1, the first number no
        // sticker has.
        csnprintf!(&mut s, 128, c_("pixel", "Pixel art %d"), n);
        let s = sticker_name_clean(&s);
        if !s.is_empty() && !names.contains(&s.to_lowercase()) {
            return Some(s);
        }
    }
    None
}

// ---- the Stickers sheet's entry ----

/// The label of the Stickers sheet's New pixel art button, which opens the pixel editor.
pub fn pixel_entry_label() -> &'static str {
    // TRANSLATORS: a button in the Stickers sheet's header (about 380 px at 44 px; it shrinks to fit the room beside
    // the sheet's title): opens the pixel editor, which draws a piece of pixel art cell by cell to save as a sticker
    // or place on the page.
    c_("pixel", "New pixel art")
}

/// Where the Stickers sheet (card: its rect; title: its title as drawn) puts New pixel art in its header, as tall as
/// its Edit and in the same band: in the room the title leaves (Gothic centres the title: at the header's left; Classic
/// sets it at the left: right of it, its right edge at `right` (Edit's left, or the card's right with no Edit)). Empty
/// when that room is narrower than the button can shrink to.
pub fn pixel_entry_rect(card: Rect, title: &str, right: i32) -> Rect {
    let gothic = ui_theme() == UiTheme::Gothic;
    let (th, top, side) = if gothic { (ui_px(130.0), ui_px(24.0), ui_px(44.0)) } else { (ui_px(120.0), ui_px(16.0), ui_px(36.0)) };
    let h = th - 2 * top + ui_px(4.0);
    let gap = ui_px(24.0);
    let (x0, x1) = if gothic {
        let tw = font_measure(FontFace::Title, ui_title_size(), title);
        (card.x + side, card.x + ui_px(80.0) + (card.w - ui_px(160.0) - tw) / 2 - gap)
    } else {
        let tw = font_measure(FontFace::Bold, ui_title_size(), title);
        let end = if right < card.x + card.w { right - gap } else { card.x + card.w - side };
        (card.x + ui_px(40.0) + tw + gap, end)
    };
    let room = x1 - x0;
    if room < ui_px(220.0) {
        return RECT_EMPTY;
    }
    let w = ui_px(300.0).max(ui_button_need_w(h, IconKind::None, pixel_entry_label(), ButtonStyle::Plain)).min(room);
    Rect { x: if gothic { x0 } else { x1 - w }, y: card.y + top, w, h }
}

// ---- the editor ----

/// Its tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PixTool {
    #[default]
    Pencil,
    Eraser,
    Fill,
    Picker,
}

const TOOLS: [PixTool; 4] = [PixTool::Pencil, PixTool::Eraser, PixTool::Fill, PixTool::Picker];

// Its name in the headless runner's pixel.tool.
fn tool_name(t: PixTool) -> &'static str {
    match t {
        PixTool::Pencil => "pencil",
        PixTool::Eraser => "eraser",
        PixTool::Fill => "fill",
        PixTool::Picker => "picker",
    }
}

fn tool_label(t: PixTool) -> &'static str {
    match t {
        // TRANSLATORS: the pixel editor's tools, four buttons in a row (each about 400 px at 44 px, 240 px sideways;
        // a label too long takes two lines): the pencil paints one cell for each place the pen touches.
        PixTool::Pencil => c_("pixel", "Pencil"),
        // TRANSLATORS: the pixel editor's eraser: empties cells, so what lies under the piece on the page shows
        // through them (it does not paint white).
        PixTool::Eraser => c_("pixel", "Eraser"),
        // TRANSLATORS: the pixel editor's fill: the cell tapped and every cell of its gray joined to it side by side
        // take the gray chosen.
        PixTool::Fill => c_("pixel", "Fill"),
        // TRANSLATORS: the pixel editor's picker: takes the gray of the cell tapped as the gray to paint with.
        PixTool::Picker => c_("pixel", "Picker"),
    }
}

// A card over the grid: Custom's two sizes being chosen, or the question before a resize crops cells away (the size
// asked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Card {
    #[default]
    None,
    Custom(i32, i32),
    Lose(i32, i32),
}

// The hits it registers as it draws.
const H_SIZE: i32 = 1; // arg: an index into PIX_SIZES, or 3 for Custom
const H_UNDO: i32 = 2;
const H_REDO: i32 = 3;
const H_CLEAR: i32 = 4;
const H_TOOL: i32 = 5; // arg: an index into TOOLS
const H_SWATCH: i32 = 6; // arg: 0 white, 1 to 15 the grays
const H_CLOSE: i32 = 7;
const H_SAVE: i32 = 8;
const H_PLACE: i32 = 9;
const H_STEP: i32 = 10; // arg: 0 to 3 the width by -8, -1, +1, +8; 4 to 7 the height
const H_CARD_OK: i32 = 11;
const H_CARD_CANCEL: i32 = 12;
const STEPS: [i32; 4] = [-8, -1, 1, 8];

/// What a contact on the editor asks of its host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PxResult {
    #[default]
    None,
    /// cells painted in the rect given (screen px): a fast refresh of it now; pixel_tick says when to clean it
    Fast(Rect),
    /// drawn again in the rect given: a grayscale refresh of it
    Ui(Rect),
    /// Close: the host closes it and draws the page again
    Close,
    /// Save sticker, Place: the host makes the piece (pixel_group) and does it
    Save,
    Place,
}

#[derive(Clone, Debug, Default)]
pub struct PixelEd {
    pub open: bool,
    /// opened once since Grimoire started (the first time sets the swatch to black)
    started: bool,
    pub grid: PixGrid,
    pub tool: PixTool,
    /// the swatch in use: 0 white, 1 to 15 the grays (15 black)
    pub swatch: u8,
    undo: VecDeque<PixGrid>,
    redo: Vec<PixGrid>,
    card: Card,
    /// changed since the draft was last written, and when (now_ms)
    dirty: bool,
    edited_at: u32,
    /// as last drawn: the whole of it, where the grid may go, the grid and a cell's side (screen px), the card
    rect: Rect,
    area: Rect,
    gridr: Rect,
    cs: i32,
    card_rect: Rect,
    hits: HitList,
    press: Press,
    /// the press is the pen's (else a finger's, on a control): a hand's contacts leave the pen's alone
    press_pen: bool,
    pressed: Option<Rect>,
    /// a gesture on the grid: the grid before it (an undo step if it changed anything), the cell last painted,
    /// whether it empties cells (the Eraser, or the pen's eraser end)
    before: Option<PixGrid>,
    last: (i32, i32),
    erasing: bool,
    /// the screen rect of the fast refreshes not cleaned yet, and when the last was added (now_ms)
    wear: Rect,
    wear_at: u32,
    /// the pen near the screen (hovering), when it left, and when its last contact lifted (now_ms)
    pen_near: bool,
    pen_left: u32,
    pen_up: u32,
}

// The value the swatch paints a cell with.
fn swatch_value(k: u8) -> u8 {
    if k == 0 {
        PIX_WHITE
    } else {
        k.min(15)
    }
}

// The gray a value shows as.
fn value_gray(v: u8) -> u8 {
    if v == 0 || v == PIX_WHITE {
        255
    } else {
        brush_cell_gray(v as i32)
    }
}

/// Opens it, on the piece as it was left: at the first opening after a start, the draft's (pixel_draft_read). Clear
/// starts another piece.
pub fn pixel_open(p: &mut PixelEd) {
    if !p.started {
        *p = PixelEd { started: true, swatch: 15, ..Default::default() };
        if let Some(g) = pixel_draft_read() {
            p.grid = g;
        }
    }
    p.open = true;
    p.card = Card::None;
    p.before = None;
    p.wear = RECT_EMPTY;
    qlog!("pixel: the editor opened on %dx%d (%d cells painted)", p.grid.w, p.grid.h, p.grid.count() as i32);
}

/// Closes it (Close, Back, Place, a notebook closing), the piece kept for the next opening and written to its draft
/// (a gesture under way an undo step first).
pub fn pixel_close(p: &mut PixelEd) {
    if let Some(before) = p.before.take() {
        if before != p.grid {
            push_undo(p, before);
        }
    }
    pixel_draft_save(p);
    p.open = false;
    p.card = Card::None;
    p.before = None;
    p.press.down = false;
    p.pressed = None;
    p.wear = RECT_EMPTY;
    hits_clear(&mut p.hits);
}

// ---- the draft (2.4: docs/FORMAT.md, Pixel art draft) ----

/// root/pixel-draft.txt.
pub fn pixel_draft_path() -> String {
    format!("{}/{}", store_root(), DRAFT_NAME)
}

// A cell's character in the draft: '.' empty, 1 to 9 and a to f the grays 1 to 15, w white.
fn draft_char(v: u8) -> u8 {
    match v {
        0 => b'.',
        1..=9 => b'0' + v,
        10..=15 => b'a' + (v - 10),
        _ => b'w',
    }
}

fn draft_value(c: u8) -> Option<u8> {
    Some(match c {
        b'.' => 0,
        b'1'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'w' => PIX_WHITE,
        _ => return None,
    })
}

/// The draft's bytes for g: the magic line, "W H", then a line of W characters for each of its H rows.
pub fn pixel_draft_bytes(g: &PixGrid) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + ((g.w + 1) * g.h) as usize);
    out.extend_from_slice(format!("{DRAFT_MAGIC}\n{} {}\n", g.w, g.h).as_bytes());
    for row in g.cells.chunks(g.w.max(1) as usize) {
        out.extend(row.iter().map(|&v| draft_char(v)));
        out.push(b'\n');
    }
    out
}

/// A draft's grid from its bytes, or None when they are not one: another first line, a size outside PIX_MIN..PIX_MAX,
/// a row of another length, a character that is no cell, rows missing or left over.
pub fn pixel_draft_parse(b: &[u8]) -> Option<PixGrid> {
    let text = std::str::from_utf8(b).ok()?;
    let mut lines = text.strip_suffix('\n').unwrap_or(text).split('\n');
    if lines.next()? != DRAFT_MAGIC {
        return None;
    }
    let (w, h) = lines.next()?.split_once(' ')?;
    let (w, h): (i32, i32) = (w.parse().ok()?, h.parse().ok()?);
    if !(PIX_MIN..=PIX_MAX).contains(&w) || !(PIX_MIN..=PIX_MAX).contains(&h) {
        return None;
    }
    let mut g = PixGrid::new(w, h);
    for y in 0..h {
        let row = lines.next()?.as_bytes();
        if row.len() != w as usize {
            return None;
        }
        for (x, &c) in row.iter().enumerate() {
            g.cells[(y * w) as usize + x] = draft_value(c)?;
        }
    }
    lines.next().is_none().then_some(g)
}

/// The draft as it is on disk, or None (there is none, it is too large, a link or a folder, or it does not read: the
/// editor then starts on an empty grid, and its next write replaces it).
pub fn pixel_draft_read() -> Option<PixGrid> {
    let b = read_file_max(&pixel_draft_path(), DRAFT_MAX_BYTES)?;
    let g = pixel_draft_parse(&b);
    match &g {
        Some(g) => qlog!("pixel: the draft read (%dx%d, %d cells painted)", g.w, g.h, g.count() as i32),
        None => qlog!("pixel: the draft does not read (%d bytes): an empty grid", b.len() as i32),
    }
    g
}

/// The piece written to its draft when it changed since the last write, a gesture under way included (atomically: a
/// .tmp, fsync, rename, so a crash mid-write leaves the draft before it). False when the write failed (tried again
/// DRAFT_SAVE_MS later). Grimoire saving everything (editor_save_now, editor_suspend, editor_leave) writes it too.
pub fn pixel_draft_save(p: &mut PixelEd) -> bool {
    if !p.dirty && p.before.as_ref().is_none_or(|b| *b == p.grid) {
        return true;
    }
    if write_file_atomic(&pixel_draft_path(), &pixel_draft_bytes(&p.grid)) != 0 {
        qlog!("pixel: the draft not written");
        p.edited_at = now_ms();
        return false;
    }
    p.dirty = false;
    qlog!("pixel: the draft written (%dx%d, %d cells painted)", p.grid.w, p.grid.h, p.grid.count() as i32);
    true
}

// The piece changed (an undo step, an undo or a redo): its draft is due.
fn edited(p: &mut PixelEd) {
    p.dirty = true;
    p.edited_at = now_ms();
}

/// Back, Go back or Close menu: the card over the grid goes, if one is up (true; draw it again); else false, for the
/// host to close the editor.
pub fn pixel_back(p: &mut PixelEd) -> bool {
    if p.card == Card::None {
        return false;
    }
    p.card = Card::None;
    true
}

/// Undo steps and redo steps waiting.
pub fn pixel_depths(p: &PixelEd) -> (usize, usize) {
    (p.undo.len(), p.redo.len())
}

// The grid's place and a cell's side for a w x h grid in `area`: the largest whole-pixel cells that fit, centred.
fn grid_geom(area: Rect, w: i32, h: i32) -> (Rect, i32) {
    let cs = (area.w / w.max(1)).min(area.h / h.max(1)).max(1);
    let (gw, gh) = (cs * w, cs * h);
    (Rect { x: area.x + (area.w - gw) / 2, y: area.y + (area.h - gh) / 2, w: gw, h: gh }, cs)
}

fn cell_rect_screen(p: &PixelEd, x: i32, y: i32) -> Rect {
    Rect { x: p.gridr.x + x * p.cs, y: p.gridr.y + y * p.cs, w: p.cs, h: p.cs }
}

// The cell under screen point (x, y), outside the grid as well.
fn cell_at(p: &PixelEd, x: f32, y: f32) -> (i32, i32) {
    let cs = p.cs.max(1) as f32;
    (((x - p.gridr.x as f32) / cs).floor() as i32, ((y - p.gridr.y as f32) / cs).floor() as i32)
}

// Cell (x, y) drawn on c as it is now: its gray, an empty one white with a gray dot in its middle (so empty and white
// tell apart), and its top and left grid lines where the cells are large enough to show them (every eighth darker).
// Its rect.
fn draw_cell(p: &PixelEd, c: &mut Canvas, x: i32, y: i32) -> Rect {
    let r = cell_rect_screen(p, x, y);
    let v = p.grid.get(x, y);
    canvas_fill(c, r, value_gray(v));
    if v == 0 && p.cs >= 6 {
        let d = (p.cs / 5).max(2);
        canvas_fill(c, Rect { x: r.x + (r.w - d) / 2, y: r.y + (r.h - d) / 2, w: d, h: d }, 136);
    }
    if p.cs >= 8 {
        canvas_fill(c, Rect { w: 1, ..r }, if x % 8 == 0 { 119 } else { 204 });
        canvas_fill(c, Rect { h: 1, ..r }, if y % 8 == 0 { 119 } else { 204 });
    }
    r
}

fn draw_grid(p: &PixelEd, c: &mut Canvas) {
    for y in 0..p.grid.h {
        for x in 0..p.grid.w {
            draw_cell(p, c, x, y);
        }
    }
    let t = ui_px(3.0);
    ui_frame(c, rect_inflate(p.gridr, t), 0, 0, false, t);
}

// Rects for n items side by side in r, gap apart, sharing its width.
fn row(r: Rect, n: i32, gap: i32) -> Vec<Rect> {
    let w = (r.w - (n - 1) * gap) / n.max(1);
    (0..n).map(|k| Rect { x: r.x + k * (w + gap), y: r.y, w, h: r.h }).collect()
}

// A button and its hit.
fn button(p: &mut PixelEd, c: &mut Canvas, r: Rect, icon: IconKind, label: &str, st: ButtonStyle, id: i32, arg: i32) {
    ui_button(c, r, icon, label, st);
    hits_add(&mut p.hits, r, id, arg);
}

fn size_label(k: usize) -> String {
    if k < PIX_SIZES.len() {
        return PIX_SIZES[k].to_string();
    }
    // TRANSLATORS: the pixel editor's fourth grid size, after 16, 32 and 64 (about 200 px at 44 px; a label too long
    // takes the small size): the width and height chosen separately, 8 to 128 cells each.
    c_("pixel", "Custom").to_string()
}

// The size chips (16, 32, 64, Custom) in rects rs, the one the grid has selected.
fn draw_sizes(p: &mut PixelEd, c: &mut Canvas, rs: &[Rect]) {
    let (w, h) = (p.grid.w, p.grid.h);
    let preset = PIX_SIZES.iter().position(|&n| n == w && n == h);
    for (k, r) in rs.iter().enumerate() {
        let on = preset == Some(k) || (k == PIX_SIZES.len() && preset.is_none());
        button(p, c, *r, IconKind::None, &size_label(k), if on { ButtonStyle::Selected } else { ButtonStyle::Plain }, H_SIZE, k as i32);
    }
}

fn draw_history(p: &mut PixelEd, c: &mut Canvas, rs: &[Rect]) {
    let st = |on: bool| if on { ButtonStyle::Plain } else { ButtonStyle::Disabled };
    let (u, r, n) = (!p.undo.is_empty(), !p.redo.is_empty(), p.grid.count() > 0);
    button(p, c, rs[0], IconKind::Undo, "", st(u), H_UNDO, 0);
    button(p, c, rs[1], IconKind::Redo, "", st(r), H_REDO, 0);
    button(p, c, rs[2], IconKind::Broom, "", st(n), H_CLEAR, 0);
}

fn draw_tools(p: &mut PixelEd, c: &mut Canvas, rs: &[Rect]) {
    for (k, r) in rs.iter().enumerate() {
        let t = TOOLS[k];
        button(p, c, *r, IconKind::None, tool_label(t), if p.tool == t { ButtonStyle::Selected } else { ButtonStyle::Plain }, H_TOOL, k as i32);
    }
}

// The 16 swatches in rects rs (white first, then the grays to black): each filled with its gray in a thin frame, the
// one in use in a thick one outside it as well (black on black would not show).
fn draw_swatches(p: &mut PixelEd, c: &mut Canvas, rs: &[Rect]) {
    for (k, r) in rs.iter().enumerate() {
        canvas_fill(c, *r, value_gray(swatch_value(k as u8)));
        ui_frame(c, *r, 0, 0, false, ui_px(2.0));
        if k as u8 == p.swatch && p.tool != PixTool::Eraser {
            let t = ui_px(5.0);
            ui_frame(c, rect_inflate(*r, 2 * t), 0, 0, false, t);
        }
        hits_add(&mut p.hits, rect_inflate(*r, ui_px(4.0)), H_SWATCH, k as i32);
    }
}

fn draw_outputs(p: &mut PixelEd, c: &mut Canvas, close: Rect, save: Rect, place: Rect) {
    // TRANSLATORS: the pixel editor's buttons along its bottom (each about 560 px at 44 px, 500 px sideways): closes
    // the editor (the piece is kept, as a draft, for its next opening).
    button(p, c, close, IconKind::None, c_("pixel", "Close"), ButtonStyle::Plain, H_CLOSE, 0);
    // TRANSLATORS: the pixel editor's: saves the piece into the sticker library (the Stickers sheet), as "Pixel art 1".
    button(p, c, save, IconKind::None, c_("pixel", "Save sticker"), ButtonStyle::Plain, H_SAVE, 0);
    // TRANSLATORS: the pixel editor's: puts the piece on the open page, in the middle of the view, selected.
    button(p, c, place, IconKind::None, c_("pixel", "Place"), ButtonStyle::Primary, H_PLACE, 0);
}

// The card over the grid area.
fn draw_card(p: &mut PixelEd, c: &mut Canvas) {
    let bh = ui_px(110.0);
    let gap = ui_px(20.0);
    let w = p.area.w.min(ui_px(1100.0));
    match p.card {
        Card::None => {}
        Card::Custom(cw, ch) => {
            let th = if ui_theme() == UiTheme::Gothic { ui_px(130.0) + ui_px(80.0) } else { ui_px(120.0) + ui_px(72.0) };
            let h = th + 3 * bh + 3 * gap;
            let card = Rect { x: p.area.x + (p.area.w - w) / 2, y: p.area.y + (p.area.h - h) / 2, w, h };
            p.card_rect = card;
            // TRANSLATORS: the title of the pixel editor's card for a Custom grid size (about 900 px at 64 px).
            let in_ = ui_sheet(c, card, c_("pixel", "Grid size"));
            let lw = ui_px(260.0).min(in_.w / 4);
            for (k, (label, v)) in [
                // TRANSLATORS: the Custom grid size card's rows (about 260 px at 44 px): the grid's width in cells, then
                // its height, each with buttons for -8, -1, +1 and +8 around the number.
                (c_("pixel", "Width"), cw),
                (c_("pixel", "Height"), ch),
            ]
            .into_iter()
            .enumerate()
            {
                let y = in_.y + k as i32 * (bh + gap);
                font_draw_left(c, FontFace::Regular, ui_text_size(), Rect { x: in_.x, y, w: lw, h: bh }, label, 0);
                let rest = Rect { x: in_.x + lw, y, w: in_.w - lw, h: bh };
                let rs = row(rest, 5, gap / 2);
                for (j, r) in [rs[0], rs[1], rs[3], rs[4]].into_iter().enumerate() {
                    let d = STEPS[j];
                    let on = if d < 0 { v > PIX_MIN } else { v < PIX_MAX };
                    let lab = if d < 0 { format!("{d}") } else { format!("+{d}") };
                    button(p, c, r, IconKind::None, &lab, if on { ButtonStyle::Plain } else { ButtonStyle::Disabled }, if on { H_STEP } else { 0 }, k as i32 * 4 + j as i32);
                }
                font_draw_centered(c, FontFace::Bold, ui_title_size(), rs[2], &v.to_string(), 0);
            }
            let by = in_.y + 2 * (bh + gap);
            let rs = row(Rect { x: in_.x, y: by, w: in_.w, h: bh }, 2, gap);
            button(p, c, rs[0], IconKind::None, tr("Cancel"), ButtonStyle::Plain, H_CARD_CANCEL, 0);
            // TRANSLATORS: the Custom grid size card's button that makes the grid the size chosen (about 400 px at
            // 44 px); also the button of the question asked first when cells would be cropped away.
            button(p, c, rs[1], IconKind::None, c_("pixel", "Resize"), ButtonStyle::Primary, H_CARD_OK, 0);
        }
        Card::Lose(_, _) => {
            // TRANSLATORS: the question before a smaller grid size crops painted cells away (up to three lines of about
            // 1000 px at 44 px); Resize does it, Cancel keeps the grid as it is.
            let text = c_("pixel", "Cells outside the new size will be lost.");
            let th = if ui_theme() == UiTheme::Gothic { ui_px(80.0) } else { ui_px(72.0) };
            let line = ui_px(62.0);
            let iw = w - th;
            let n = clampi(font_wrap_lines(FontFace::Regular, ui_text_size(), text, iw, None), 1, 3);
            let h = th + n * line + gap + bh + gap;
            let card = Rect { x: p.area.x + (p.area.w - w) / 2, y: p.area.y + (p.area.h - h) / 2, w, h };
            p.card_rect = card;
            let in_ = ui_sheet(c, card, "");
            font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect { x: in_.x, y: in_.y, w: in_.w, h: n * line }, text, 3, line, true, 0);
            let rs = row(Rect { x: in_.x, y: in_.y + in_.h - bh, w: in_.w, h: bh }, 2, gap);
            button(p, c, rs[0], IconKind::None, tr("Cancel"), ButtonStyle::Plain, H_CARD_CANCEL, 0);
            button(p, c, rs[1], IconKind::None, c_("pixel", "Resize"), ButtonStyle::Primary, H_CARD_OK, 0);
        }
    }
}

/// Draws it over the whole of a.screen; its rect. Upright: the size chips and the history across the top, the grid,
/// then the tools, the swatches and Close, Save sticker and Place across the bottom. Sideways: the grid at the left,
/// the rest in a column beside it.
pub fn pixel_draw(p: &mut PixelEd, a: &mut App) -> Rect {
    hits_clear(&mut p.hits);
    p.pressed = None;
    p.card_rect = RECT_EMPTY;
    let card = Rect { x: 0, y: 0, w: a.w, h: a.h };
    p.rect = card;
    let c = &mut a.screen;
    canvas_fill(c, card, 255);
    // TRANSLATORS: the title of the pixel editor, a sheet over the whole screen (about 800 px at 64 px: the grid's
    // size stands at the header's right).
    let in_ = ui_sheet(c, card, c_("pixel", "Pixel art"));
    // the grid's size at the header's right
    let mut sz = String::new();
    // TRANSLATORS: the pixel editor's grid size in its header, width by height in cells ("32 x 32"; about 300 px at
    // 44 px).
    csnprintf!(&mut sz, 64, c_("pixel", "%d x %d"), p.grid.w, p.grid.h);
    let th = if ui_theme() == UiTheme::Gothic { ui_px(130.0) } else { ui_px(120.0) };
    let szw = ui_px(360.0);
    font_draw_centered(c, FontFace::Bold, ui_text_size(), Rect { x: card.x + card.w - ui_px(60.0) - szw, y: card.y + ui_px(10.0), w: szw, h: th - ui_px(20.0) }, &sz, 0);
    let portrait = a.h >= a.w;
    let (bh, gap) = if portrait { (ui_px(120.0), ui_px(24.0)) } else { (ui_px(100.0), ui_px(16.0)) };
    let sgap = ui_px(10.0);
    if portrait {
        let top = Rect { h: bh, ..in_ };
        let iw = bh;
        let hist = Rect { x: top.x + top.w - 3 * iw - 2 * gap, w: 3 * iw + 2 * gap, ..top };
        let sizes = Rect { w: hist.x - top.x - 2 * gap, ..top };
        let bottom = Rect { y: in_.y + in_.h - bh, h: bh, ..in_ };
        let sw = ((in_.w - 15 * sgap) / 16).min(ui_px(110.0));
        let swr = Rect { x: in_.x + (in_.w - (16 * sw + 15 * sgap)) / 2, y: bottom.y - gap - sw, w: 16 * sw + 15 * sgap, h: sw };
        let tools = Rect { y: swr.y - gap - ui_px(10.0) - bh, h: bh, ..in_ };
        p.area = Rect { x: in_.x, y: top.y + bh + gap + ui_px(6.0), w: in_.w, h: tools.y - gap - (top.y + bh + gap + ui_px(6.0)) };
        (p.gridr, p.cs) = grid_geom(p.area, p.grid.w, p.grid.h);
        draw_grid(p, c);
        draw_sizes(p, c, &row(sizes, 4, gap));
        draw_history(p, c, &row(hist, 3, gap));
        draw_tools(p, c, &row(tools, 4, gap));
        draw_swatches(p, c, &row(swr, 16, sgap));
        let bs = row(bottom, 3, gap);
        draw_outputs(p, c, bs[0], bs[1], bs[2]);
    } else {
        let side = in_.h.min(in_.w * 3 / 5);
        p.area = Rect { x: in_.x, y: in_.y, w: side, h: in_.h };
        (p.gridr, p.cs) = grid_geom(Rect { x: in_.x + ui_px(6.0), y: in_.y + ui_px(6.0), w: side - ui_px(12.0), h: in_.h - ui_px(12.0) }, p.grid.w, p.grid.h);
        draw_grid(p, c);
        let col = Rect { x: in_.x + side + 2 * gap, y: in_.y, w: in_.w - side - 2 * gap, h: in_.h };
        let mut y = col.y;
        let mut next = |h: i32| {
            let r = Rect { y, h, ..col };
            y += h + gap;
            r
        };
        let r1 = next(bh);
        let r2 = next(bh);
        let r3 = next(bh);
        let r4 = next(bh);
        let r5 = next(bh);
        let sw = ((col.w - 7 * sgap) / 8).min(ui_px(90.0));
        let s1 = next(sw);
        let s2 = next(sw);
        let sizes = row(r1, 3, gap);
        let mut all = sizes.clone();
        all.push(r2);
        draw_sizes(p, c, &all);
        draw_history(p, c, &row(r3, 3, gap));
        let t1 = row(r4, 2, gap);
        let t2 = row(r5, 2, gap);
        draw_tools(p, c, &[t1[0], t1[1], t2[0], t2[1]]);
        let sx = col.x + (col.w - (8 * sw + 7 * sgap)) / 2;
        let mut swr = row(Rect { x: sx, w: 8 * sw + 7 * sgap, ..s1 }, 8, sgap);
        swr.extend(row(Rect { x: sx, w: 8 * sw + 7 * sgap, ..s2 }, 8, sgap));
        draw_swatches(p, c, &swr);
        let bottom = Rect { y: col.y + col.h - bh, h: bh, ..col };
        let save = Rect { y: bottom.y - bh - gap, ..bottom };
        let place = Rect { y: save.y - bh - gap, ..bottom };
        draw_outputs(p, c, bottom, save, place);
    }
    draw_card(p, c);
    p.rect
}

// The grid as `before` changed (one gesture's or a button's): an undo step, the redo steps gone.
fn push_undo(p: &mut PixelEd, before: PixGrid) {
    p.undo.push_back(before);
    while p.undo.len() > PIX_UNDO_MAX {
        p.undo.pop_front();
    }
    p.redo.clear();
    edited(p);
}

// A resize to w x h, one undo step.
fn resize_to(p: &mut PixelEd, w: i32, h: i32) {
    let g = pix_resized(&p.grid, w, h);
    if g.w == p.grid.w && g.h == p.grid.h {
        return;
    }
    let before = std::mem::replace(&mut p.grid, g);
    push_undo(p, before);
    qlog!("pixel: the grid made %dx%d", p.grid.w, p.grid.h);
}

// A size asked (a chip, or Custom's Resize): done, or the question first when cells would be cropped away.
fn ask_size(p: &mut PixelEd, w: i32, h: i32) {
    let (w, h) = (w.clamp(PIX_MIN, PIX_MAX), h.clamp(PIX_MIN, PIX_MAX));
    if (w, h) == (p.grid.w, p.grid.h) {
        p.card = Card::None;
    } else if pix_resize_loses(&p.grid, w, h) > 0 {
        p.card = Card::Lose(w, h);
    } else {
        p.card = Card::None;
        resize_to(p, w, h);
    }
}

// Cells changed at the cells given drawn on c; the rect they cover.
fn draw_cells(p: &PixelEd, c: &mut Canvas, cells: &[(i32, i32)]) -> Rect {
    let mut r = RECT_EMPTY;
    for &(x, y) in cells {
        r = rect_union(r, draw_cell(p, c, x, y));
    }
    r
}

// A contact on the grid comes down at cell (x, y) with the tool in use (or the pen's eraser end): the cells it
// changes drawn; their rect.
fn grid_down(p: &mut PixelEd, a: &mut App, cell: (i32, i32), eraser_end: bool) -> PxResult {
    let tool = if eraser_end { PixTool::Eraser } else { p.tool };
    match tool {
        PixTool::Picker => {
            let v = p.grid.get(cell.0, cell.1);
            if v == 0 {
                p.tool = PixTool::Eraser;
            } else {
                p.swatch = if v == PIX_WHITE { 0 } else { v };
                p.tool = PixTool::Pencil;
            }
            PxResult::Ui(pixel_draw(p, a))
        }
        PixTool::Fill => {
            let before = p.grid.clone();
            let changed = pix_fill(&mut p.grid, cell.0, cell.1, swatch_value(p.swatch));
            if changed.is_empty() {
                return PxResult::None;
            }
            push_undo(p, before);
            // (a fill may reach the whole grid: drawn again with the history's buttons, as one grayscale refresh)
            PxResult::Ui(pixel_draw(p, a))
        }
        PixTool::Pencil | PixTool::Eraser => {
            p.before = Some(p.grid.clone());
            p.erasing = tool == PixTool::Eraser;
            p.last = cell;
            let v = if p.erasing { 0 } else { swatch_value(p.swatch) };
            if p.grid.set(cell.0, cell.1, v) {
                PxResult::Fast(draw_cells(p, &mut a.screen, &[cell]))
            } else {
                PxResult::None
            }
        }
    }
}

// The pen or finger moved on in a gesture of the pencil or the eraser: the cells from the last to the one under it
// (pix_walk) painted.
fn grid_move(p: &mut PixelEd, a: &mut App, cell: (i32, i32)) -> PxResult {
    if cell == p.last {
        return PxResult::None;
    }
    let v = if p.erasing { 0 } else { swatch_value(p.swatch) };
    let mut changed = Vec::new();
    for q in pix_walk(p.last, cell) {
        if p.grid.set(q.0, q.1, v) {
            changed.push(q);
        }
    }
    p.last = cell;
    if changed.is_empty() {
        return PxResult::None;
    }
    PxResult::Fast(draw_cells(p, &mut a.screen, &changed))
}

// The gesture's end: one undo step if it changed the grid (the history's buttons drawn again then).
fn grid_up(p: &mut PixelEd, a: &mut App) -> PxResult {
    let Some(before) = p.before.take() else { return PxResult::None };
    if before == p.grid {
        return PxResult::None;
    }
    push_undo(p, before);
    // (Undo may come on, Redo go off and Clear come on: the three drawn again where they are)
    let rs: Vec<Rect> = [H_UNDO, H_REDO, H_CLEAR].iter().filter_map(|&id| p.hits.h.iter().find(|h| h.id == id).map(|h| h.r)).collect();
    if rs.len() != 3 {
        return PxResult::None;
    }
    p.hits.h.retain(|h| h.id != H_UNDO && h.id != H_REDO && h.id != H_CLEAR);
    draw_history(p, &mut a.screen, &rs);
    PxResult::Ui(rs.iter().fold(RECT_EMPTY, |u, r| rect_union(u, *r)))
}

/// The pen hovering (near) or leaving the screen's range, for the pause that cleans the fast refreshes.
pub fn pixel_hover(p: &mut PixelEd, near: bool, now: u32) {
    if p.pen_near && !near {
        p.pen_left = now;
    }
    p.pen_near = near;
}

// Cells painted with a fast refresh: their rect counted for the clean that follows the pause.
fn pixel_worn(p: &mut PixelEd, r: Rect, now: u32) {
    p.wear = rect_union(p.wear, r);
    p.wear_at = now;
}

/// Pointer phase 0 down / 1 move / 2 up (the pen's eraser end empties cells whatever the tool). Only the pen paints
/// (2.4, the owner on 2.4.0-beta.1: "palm rejection or just off for hand inputs"): a finger or a palm on the grid
/// paints, erases, fills and picks nothing, as a finger never inks a notebook page. A finger taps the editor's
/// controls as before, unless the panel calls it palm-sized (TOUCH_F_BROAD, at its down or on a move: no tap, as the
/// kit hosts take it), or it came down while the pen is near (the hand that holds it), or the touch layer cancels it
/// (the pen came, a second finger). While the pen's contact is down, a hand's contacts change nothing of it. The cells
/// a Fast result painted are counted for the clean that pixel_tick asks for after the pause.
pub fn pixel_pointer(p: &mut PixelEd, a: &mut App, phase: i32, ev: &InEvent) -> PxResult {
    let r = pointer_in(p, a, phase, ev);
    if let PxResult::Fast(f) = r {
        pixel_worn(p, f, now_ms());
    }
    r
}

fn pointer_in(p: &mut PixelEd, a: &mut App, phase: i32, ev: &InEvent) -> PxResult {
    if !p.open {
        return PxResult::None;
    }
    let (x, y, t) = (ev.x, ev.y, ev.t_ms);
    let pen = matches!(ev.type_, InType::PenDown | InType::PenMove | InType::PenUp);
    if pen && phase == 2 {
        p.pen_up = now_ms();
    }
    // (a palm landing while the pen draws, or the finger the pen's coming cancels: the pen's gesture goes on)
    if !pen && p.press.down && p.press_pen {
        return PxResult::None;
    }
    let broad = !pen && ev.value & TOUCH_F_BROAD != 0;
    if phase == 0 {
        let on_grid = p.card == Card::None && rect_contains(p.gridr, x as i32, y as i32);
        if !pen && (pen_hand(p, now_ms()) || broad || on_grid) {
            p.press.down = false;
            return PxResult::None;
        }
        // (the pen down while a finger's press shows: that press let go, untapped)
        let released = if pen { app_press_release(a, &mut p.pressed) } else { RECT_EMPTY };
        press_begin(&mut p.press, x, y, t);
        p.press_pen = pen;
        p.before = None;
        let r = if on_grid {
            let cell = cell_at(p, x, y);
            grid_down(p, a, cell, pen && ev.eraser)
        } else {
            if let Some(&h) = find_hit(p, x, y) {
                app_press_feedback(a, h.r);
                p.pressed = Some(h.r);
            }
            PxResult::None
        };
        return match r {
            _ if rect_is_empty(released) => r,
            PxResult::Fast(f) | PxResult::Ui(f) => PxResult::Ui(rect_union(f, released)),
            PxResult::None => PxResult::Ui(released),
            r => r,
        };
    }
    if !p.press.down {
        return PxResult::None;
    }
    // A finger's press on a control the panel now calls palm-sized, or one the touch layer cancels, or one the pen came
    // near during (its hand's, PEN_HAND_MS): let go, untapped.
    if !pen && (broad || touch_cancelled(ev) || (phase == 2 && pen_hand(p, now_ms()))) {
        p.press.down = false;
        let released = app_press_release(a, &mut p.pressed);
        return if rect_is_empty(released) { PxResult::None } else { PxResult::Ui(released) };
    }
    if p.before.is_some() {
        let r = grid_move(p, a, cell_at(p, x, y));
        if phase != 2 {
            return r;
        }
        p.press.down = false;
        let up = grid_up(p, a);
        return match (r, up) {
            (PxResult::Fast(f), PxResult::Ui(u)) if !rect_is_empty(u) => {
                pixel_worn(p, f, now_ms());
                PxResult::Ui(u)
            }
            (PxResult::Fast(f), _) => PxResult::Fast(f),
            (_, up) => up,
        };
    }
    press_move(&mut p.press, x, y);
    if phase != 2 {
        return PxResult::None;
    }
    p.press.down = false;
    let released = app_press_release(a, &mut p.pressed);
    let r = tap(p, a);
    match r {
        PxResult::None if !rect_is_empty(released) => PxResult::Ui(released),
        PxResult::Ui(d) => PxResult::Ui(rect_union(d, released)),
        r => r,
    }
}

// The pen in range, or its last sign (its stroke's lift, its leaving range) under PEN_HAND_MS before `now`: a finger
// now is the hand that holds it, and taps nothing.
fn pen_hand(p: &PixelEd, now: u32) -> bool {
    let recent = |t: u32| t != 0 && now.wrapping_sub(t) < PEN_HAND_MS;
    p.pen_near || recent(p.pen_up) || recent(p.pen_left)
}

/// The pen's range as the editor saw it while this was closed, at its opening: its comings and goings reach
/// pixel_hover only while it is open, so a pen that was in range at its last closing (a pen's tap on Place) and has
/// gone since no longer holds the fingers back, and one in range now does.
pub fn pixel_pen_sync(p: &mut PixelEd, near: bool) {
    p.pen_near = near;
}

/// Tests: the pen's last lift and leaving range as if `ms` ago (the window measured without waiting).
#[cfg(test)]
pub fn pixel_pen_ago(p: &mut PixelEd, ms: u32) {
    let t = now_ms().wrapping_sub(ms);
    p.pen_up = if p.pen_up != 0 { t } else { 0 };
    p.pen_left = if p.pen_left != 0 { t } else { 0 };
}

// The hit at (x, y) that may be tapped now: with a card up, only the card's.
fn find_hit(p: &PixelEd, x: f32, y: f32) -> Option<&Hit> {
    let card = p.card != Card::None;
    hits_find(&p.hits, x, y).filter(|h| !card || h.id == H_STEP || h.id == H_CARD_OK || h.id == H_CARD_CANCEL)
}

// A tap let go: what it tapped, done.
fn tap(p: &mut PixelEd, a: &mut App) -> PxResult {
    if p.card != Card::None && !rect_contains(p.card_rect, p.press.x0 as i32, p.press.y0 as i32) {
        // (a tap off the card takes it down)
        p.card = Card::None;
        return PxResult::Ui(pixel_draw(p, a));
    }
    let Some(h) = find_hit(p, p.press.x0, p.press.y0).copied() else { return PxResult::None };
    if !press_is_tap(&p.press, h.r) {
        return PxResult::None;
    }
    // (a finger's Place, Close or Clear: down and lift on it without sliding, so a palm sliding over taps none)
    if !p.press_pen && p.press.moved && matches!(h.id, H_PLACE | H_CLOSE | H_CLEAR) {
        return PxResult::None;
    }
    match h.id {
        H_SIZE if (h.arg as usize) < PIX_SIZES.len() => {
            let n = PIX_SIZES[h.arg as usize];
            ask_size(p, n, n);
        }
        H_SIZE => p.card = Card::Custom(p.grid.w, p.grid.h),
        H_UNDO => {
            let Some(g) = p.undo.pop_back() else { return PxResult::None };
            p.redo.push(std::mem::replace(&mut p.grid, g));
            edited(p);
        }
        H_REDO => {
            let Some(g) = p.redo.pop() else { return PxResult::None };
            p.undo.push_back(std::mem::replace(&mut p.grid, g));
            edited(p);
        }
        H_CLEAR => {
            if p.grid.count() == 0 {
                return PxResult::None;
            }
            let empty = PixGrid::new(p.grid.w, p.grid.h);
            let before = std::mem::replace(&mut p.grid, empty);
            push_undo(p, before);
        }
        H_TOOL if (h.arg as usize) < TOOLS.len() => p.tool = TOOLS[h.arg as usize],
        H_SWATCH if (0..16).contains(&h.arg) => {
            p.swatch = h.arg as u8;
            if p.tool != PixTool::Fill {
                p.tool = PixTool::Pencil;
            }
        }
        H_CLOSE => return PxResult::Close,
        H_SAVE => return PxResult::Save,
        H_PLACE => return PxResult::Place,
        H_STEP => {
            let Card::Custom(w, hh) = p.card else { return PxResult::None };
            let d = STEPS[(h.arg % 4) as usize];
            p.card = if h.arg < 4 { Card::Custom((w + d).clamp(PIX_MIN, PIX_MAX), hh) } else { Card::Custom(w, (hh + d).clamp(PIX_MIN, PIX_MAX)) };
        }
        H_CARD_OK => match p.card {
            Card::Custom(w, hh) => ask_size(p, w, hh),
            Card::Lose(w, hh) => {
                p.card = Card::None;
                resize_to(p, w, hh);
            }
            Card::None => {}
        },
        H_CARD_CANCEL => p.card = Card::None,
        _ => return PxResult::None,
    }
    PxResult::Ui(pixel_draw(p, a))
}

/// From the host's tick while it is open: the rect to flash clean (RefreshMode::Clean) once the fast refreshes have
/// paused (the editor's rule, du_wear_tick: with the pen near, SETTLE_NEAR_MS since the last; with it gone,
/// SETTLE_LEFT_MS since then and since the last), never while a contact is down. None when nothing is due.
pub fn pixel_tick(p: &mut PixelEd, now: u32) -> Option<Rect> {
    if !p.open || p.press.down {
        return None;
    }
    if p.dirty && now.wrapping_sub(p.edited_at) >= DRAFT_SAVE_MS {
        pixel_draft_save(p);
    }
    if rect_is_empty(p.wear) {
        return None;
    }
    let since = now.wrapping_sub(p.wear_at);
    let paused = since >= crate::editor::SETTLE_NEAR_MS
        || (!p.pen_near && now.wrapping_sub(p.pen_left) >= crate::editor::SETTLE_LEFT_MS && since >= crate::editor::SETTLE_LEFT_MS);
    if !paused {
        return None;
    }
    Some(std::mem::take(&mut p.wear))
}

/// The headless runner's "pixel.*" keys (key without the prefix; docs/SIM.md): open (1 while it is up), grid (WxH),
/// cell.X.Y (0 empty, 1 to 15 a gray's level, 16 white), count (cells not empty), tool, swatch (0 white, 1 to 15),
/// undo and redo (the steps waiting), card (none, custom, lose), custom (Custom's WxH while its card is up), worn (1
/// while fast refreshes wait for their clean), draft (the cells painted in root/pixel-draft.txt as it is on disk, with
/// its size: "WxH N", or none). None for a key it does not know.
pub fn pixel_probe(p: &PixelEd, key: &str) -> Option<String> {
    if let Some(xy) = key.strip_prefix("cell.") {
        let (x, y) = xy.split_once('.')?;
        return Some(p.grid.get(x.parse().ok()?, y.parse().ok()?).to_string());
    }
    Some(match key {
        "open" => (p.open as i32).to_string(),
        "grid" => format!("{}x{}", p.grid.w, p.grid.h),
        "count" => p.grid.count().to_string(),
        "tool" => tool_name(p.tool).to_string(),
        "swatch" => p.swatch.to_string(),
        "undo" => p.undo.len().to_string(),
        "redo" => p.redo.len().to_string(),
        "card" => match p.card {
            Card::None => "none",
            Card::Custom(..) => "custom",
            Card::Lose(..) => "lose",
        }
        .to_string(),
        "custom" => match p.card {
            Card::Custom(w, h) => format!("{w}x{h}"),
            _ => String::new(),
        },
        "worn" => (!rect_is_empty(p.wear) as i32).to_string(),
        "draft" => read_file_max(&pixel_draft_path(), DRAFT_MAX_BYTES)
            .and_then(|b| pixel_draft_parse(&b))
            .map_or_else(|| "none".to_string(), |g| format!("{}x{} {}", g.w, g.h, g.count())),
        _ => return None,
    })
}

/// Where the runner's `pixel.NAME` taps (docs/SIM.md): cell.X.Y (that cell's middle), size.16, size.32, size.64,
/// size.custom, undo, redo, new (or clear), tool.pencil (eraser, fill, picker), swatch.N (0 white to 15 black), close, save,
/// place, and on a card w-8, w-1, w+1, w+8, h-8 ... h+8, ok, cancel. None for another name, one not drawn now, or with
/// it closed.
pub fn pixel_point(p: &PixelEd, name: &str) -> Option<(f32, f32)> {
    if !p.open {
        return None;
    }
    if let Some(xy) = name.strip_prefix("cell.") {
        let (x, y) = xy.split_once('.')?;
        let (x, y): (i32, i32) = (x.parse().ok()?, y.parse().ok()?);
        if x < 0 || y < 0 || x >= p.grid.w || y >= p.grid.h || p.card != Card::None {
            return None;
        }
        let r = cell_rect_screen(p, x, y);
        return Some((r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0));
    }
    let step = |s: &str| STEPS.iter().position(|&d| d.to_string() == s || format!("+{d}") == s);
    let (id, arg) = match name {
        "size.custom" => (H_SIZE, PIX_SIZES.len() as i32),
        "undo" => (H_UNDO, 0),
        "redo" => (H_REDO, 0),
        "clear" => (H_CLEAR, 0),
        "close" => (H_CLOSE, 0),
        "save" => (H_SAVE, 0),
        "place" => (H_PLACE, 0),
        "ok" => (H_CARD_OK, 0),
        "cancel" => (H_CARD_CANCEL, 0),
        _ => {
            if let Some(n) = name.strip_prefix("size.") {
                (H_SIZE, PIX_SIZES.iter().position(|&s| s.to_string() == n)? as i32)
            } else if let Some(t) = name.strip_prefix("tool.") {
                (H_TOOL, TOOLS.iter().position(|&x| tool_name(x) == t)? as i32)
            } else if let Some(k) = name.strip_prefix("swatch.") {
                (H_SWATCH, k.parse::<i32>().ok().filter(|k| (0..16).contains(k))?)
            } else if let Some(s) = name.strip_prefix("w") {
                (H_STEP, step(s)? as i32)
            } else if let Some(s) = name.strip_prefix("h") {
                (H_STEP, 4 + step(s)? as i32)
            } else {
                return None;
            }
        }
    };
    let h = p.hits.h.iter().find(|h| h.id == id && h.arg == arg)?;
    Some(((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

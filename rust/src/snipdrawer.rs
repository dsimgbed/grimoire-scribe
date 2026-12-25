//! snipdrawer.rs: the Snips drawer's state and layout (fork: Snip).
//!
//! The drawer opens from the side panel's Snips drawer button over an edge of the page area: the
//! side (on the panel's side, at the screen edge), the top or the bottom. It lists the snips in the
//! owner's order a drawer page at a time, or shows one large. The page beside it stays writable.
//! This module is pure state, layout and painting; `editor/snip/drawer.rs` wires it to the editor.
//! What the owner last had (open, edge, page, the snip shown large) is `root/snip-drawer.txt`.

use crate::prelude::*;

/// The drawer's remembered state in `store_root()`: `open=`, `edge=`, `page=`, `view=` lines.
pub const SNIP_DRAWER_FILE: &str = "snip-drawer.txt";
/// The drawer's share of the page area: its width at the side, its height at the top or bottom.
pub const DRAWER_FRAC: f32 = 0.34;
/// The side drawer's width beside the panel, in mm (min, max).
const SIDE_MM: (f32, f32) = (45.0, 80.0);
/// The top or bottom drawer's height, in mm (min, max).
const ROW_MM: (f32, f32) = (35.0, 70.0);
/// The side drawer with the panel's strip in it never takes more than this share of the page area's width (a
/// two-column panel on a narrow screen still leaves the drawer its own width beside it).
const SIDE_MAX_FRAC: f32 = 0.75;

/// Hit ids of the drawer (`HitList`): header buttons, tiles (arg = index in `list`), the space after
/// the last tile (a drop there moves the held snip to the end).
pub const DH_EDGE: i32 = 1;
pub const DH_PREV: i32 = 2;
pub const DH_NEXT: i32 = 3;
pub const DH_CLOSE: i32 = 4;
pub const DH_TILE: i32 = 5;
pub const DH_END: i32 = 6;
pub const DH_BACK: i32 = 7;
pub const DH_PIN: i32 = 8;
pub const DH_SOURCE: i32 = 9;
pub const DH_CANCEL: i32 = 10;

/// Where the drawer docks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawerEdge {
    #[default]
    Side,
    Top,
    Bottom,
}

impl DrawerEdge {
    /// The edge the edge button moves the drawer to: Side, Top, Bottom, Side.
    pub fn next(self) -> Self {
        match self {
            DrawerEdge::Side => DrawerEdge::Top,
            DrawerEdge::Top => DrawerEdge::Bottom,
            DrawerEdge::Bottom => DrawerEdge::Side,
        }
    }

    /// The edge's name in `snip-drawer.txt` and the probes.
    pub fn name(self) -> &'static str {
        match self {
            DrawerEdge::Side => "side",
            DrawerEdge::Top => "top",
            DrawerEdge::Bottom => "bottom",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [DrawerEdge::Side, DrawerEdge::Top, DrawerEdge::Bottom].into_iter().find(|e| e.name() == s)
    }

    /// Whether the drawer is a row (top or bottom) rather than a column.
    pub fn is_row(self) -> bool {
        self != DrawerEdge::Side
    }
}

/// What the drawer remembers across a hide and a restart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawerSaved {
    pub open: bool,
    pub edge: DrawerEdge,
    /// The drawer page shown, from 0.
    pub page: i32,
    /// The snip shown large (its file name), or empty for the list.
    pub view: String,
}

fn saved_path() -> String {
    format!("{}/{}", store_root(), SNIP_DRAWER_FILE)
}

fn view_name_ok(f: &str) -> bool {
    !f.is_empty() && !f.contains(['/', '\n', '\r', '\0']) && f.to_ascii_lowercase().ends_with(SNIP_EXT)
}

/// Loads `snip-drawer.txt`; missing, unreadable or not UTF-8: closed at the side (the default).
/// Lines that do not read are ignored.
pub fn drawer_saved_load() -> DrawerSaved {
    let mut d = DrawerSaved::default();
    let Some(bytes) = read_file_max(&saved_path(), 4096) else { return d };
    let Ok(text) = std::str::from_utf8(&bytes) else { return d };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "open" => d.open = v == "1",
            "edge" => d.edge = DrawerEdge::parse(v).unwrap_or(d.edge),
            "page" => d.page = v.parse::<i32>().ok().filter(|p| *p >= 0).unwrap_or(0),
            "view" if view_name_ok(v) => d.view = v.to_string(),
            _ => {}
        }
    }
    d
}

/// Saves `d` atomically to `snip-drawer.txt`. Returns `0` on success.
pub fn drawer_saved_save(d: &DrawerSaved) -> i32 {
    let view = if view_name_ok(&d.view) { d.view.as_str() } else { "" };
    let text = format!("open={}\nedge={}\npage={}\nview={view}\n", d.open as i32, d.edge.name(), d.page.max(0));
    write_file_atomic(&saved_path(), text.as_bytes())
}

/// What the drawer is laid out against.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DrawerGeom {
    /// The page area, already less the pinned card's band and the Anki band.
    pub area: Rect,
    /// The side panel (a floating box; empty when not shown).
    pub panel: Rect,
    /// Whether the panel is in the left half of the screen (the side drawer docks on that side).
    pub panel_left: bool,
    pub px_per_mm: f32,
    pub header_h: i32,
}

/// The drawer's rect on screen. Side: the area's full height at the screen edge on the panel's side,
/// wide enough to leave its own width beside a panel near that edge. Top / Bottom: the area's full
/// width along that edge.
pub fn drawer_rect(edge: DrawerEdge, g: &DrawerGeom) -> Rect {
    let a = g.area;
    if rect_is_empty(a) {
        return RECT_EMPTY;
    }
    let mm = g.px_per_mm.max(0.1);
    if edge == DrawerEdge::Side {
        let w = ((a.w as f32 * DRAWER_FRAC).clamp(SIDE_MM.0 * mm, SIDE_MM.1 * mm) as i32).clamp(1, a.w);
        let p = g.panel;
        let beside = !rect_is_empty(p) && p.y < a.y + a.h && p.y + p.h > a.y;
        // From the screen edge to the panel's inner edge; the panel overlaps a plain drawer when that is under w + its width.
        let strip = if !beside {
            0
        } else if g.panel_left {
            p.x + p.w - a.x
        } else {
            a.x + a.w - p.x
        };
        let extra = if strip > 0 && strip < w + p.w { strip } else { 0 };
        let total = (w + extra).min(((a.w as f32 * SIDE_MAX_FRAC) as i32).max(w)).min(a.w);
        let x = if g.panel_left { a.x } else { a.x + a.w - total };
        return Rect { x, y: a.y, w: total, h: a.h };
    }
    let h = ((a.h as f32 * DRAWER_FRAC).clamp(ROW_MM.0 * mm, ROW_MM.1 * mm) as i32).clamp(1, a.h);
    let y = if edge == DrawerEdge::Top { a.y } else { a.y + a.h - h };
    Rect { x: a.x, y, w: a.w, h }
}

/// `rect` less the panel's columns where the panel overlaps it: the drawer's own part (header and tiles).
pub fn drawer_inner(_edge: DrawerEdge, rect: Rect, g: &DrawerGeom) -> Rect {
    let p = g.panel;
    if rect_is_empty(p) || !rect_overlaps(rect, p) {
        return rect;
    }
    if g.panel_left {
        let x0 = (p.x + p.w).clamp(rect.x, rect.x + rect.w);
        Rect { x: x0, w: rect.x + rect.w - x0, ..rect }
    } else {
        let x1 = p.x.clamp(rect.x, rect.x + rect.w);
        Rect { w: x1 - rect.x, ..rect }
    }
}

/// Where the tiles (or the snip shown large) go: the inner part under the header, padded.
pub fn drawer_body(edge: DrawerEdge, rect: Rect, g: &DrawerGeom) -> Rect {
    let i = drawer_inner(edge, rect, g);
    let pad = ui_px(16.0);
    Rect { x: i.x + pad, y: i.y + g.header_h, w: (i.w - 2 * pad).max(0), h: (i.h - g.header_h - pad).max(0) }
}

/// Packs snips of `sizes` (px) into drawer pages of `body`: `(index, picture rect)` per tile, the
/// name label (`label_h`) under each picture. Side: one column, each as wide as the body; Top / Bottom:
/// one row, each as tall as the body less its label. A tile is capped so that two fit a page side by side
/// (with the gap, and at the side their labels), never under 1 px. Greedy, whole tiles only, at least one tile a page; no sizes: one empty page.
pub fn drawer_pack(edge: DrawerEdge, body: Rect, sizes: &[(i32, i32)], label_h: i32, gap: i32) -> Vec<Vec<(usize, Rect)>> {
    let mut pages: Vec<Vec<(usize, Rect)>> = vec![Vec::new()];
    let scale = |a: i32, num: i32, den: i32| ((a as i64 * num as i64) / den.max(1) as i64).clamp(1, i32::MAX as i64) as i32;
    let mut cur = if edge.is_row() { body.x } else { body.y };
    for (k, &(w, h)) in sizes.iter().enumerate() {
        let (w, h) = (w.max(1), h.max(1));
        let r = if edge.is_row() {
            let avail = (body.h - label_h).max(1);
            let maxw = ((body.w - gap) / 2).max(1);
            let (mut tw, mut th) = (scale(w, avail, h), avail);
            if tw > maxw {
                tw = maxw;
                th = scale(h, tw, w).min(avail);
            }
            if cur + tw > body.x + body.w && !pages.last().unwrap().is_empty() {
                pages.push(Vec::new());
                cur = body.x;
            }
            let r = Rect { x: cur, y: body.y + (avail - th) / 2, w: tw, h: th };
            cur += tw + gap;
            r
        } else {
            let maxh = ((body.h - gap) / 2 - label_h).max(1);
            let bw = body.w.max(1);
            let (mut tw, mut th) = (bw, scale(h, bw, w));
            if th > maxh {
                th = maxh;
                tw = scale(w, th, h).min(bw);
            }
            if cur + th + label_h > body.y + body.h && !pages.last().unwrap().is_empty() {
                pages.push(Vec::new());
                cur = body.y;
            }
            let r = Rect { x: body.x + (bw - tw) / 2, y: cur, w: tw, h: th };
            cur += th + label_h + gap;
            r
        };
        pages.last_mut().unwrap().push((k, r));
    }
    pages
}

/// A tile's picture.
#[derive(Clone, Debug, Default)]
pub enum TilePic {
    /// Not made yet (an hourglass shows).
    #[default]
    Waiting,
    Ready(Canvas),
    /// Could not be read (a ban sign shows).
    Failed,
}

/// The drawer: what it remembers, its layout, its snips and their pictures.
#[derive(Clone, Debug, Default)]
pub struct SnipDrawer {
    pub saved: DrawerSaved,
    /// The whole drawer on screen (with the panel's strip at the side); empty while hidden.
    pub rect: Rect,
    /// `rect` less the panel's columns.
    pub inner: Rect,
    /// Where tiles go.
    pub body: Rect,
    /// The snips in the owner's order (`snips_list`).
    pub list: Vec<SnipEntry>,
    /// Each snip's size in px (`snip_png_size`; `(1, 1)` when unknown), as `list`.
    pub sizes: Vec<(i32, i32)>,
    /// Drawer pages from the last layout.
    pub pages: Vec<Vec<(usize, Rect)>>,
    /// Each snip's tile picture, as `list`.
    pub pics: Vec<TilePic>,
    pub hits: HitList,
    /// The header button held down (`DH_*`), or 0.
    pub pressed_id: i32,
    /// The snip picked up to be moved (index in `list`).
    pub held: Option<usize>,
    /// The snip shown large, fitted to `body`.
    pub view_pic: Option<Canvas>,
    pub view_meta: Option<SnipMeta>,
    /// Whether `snip-drawer.txt` has been read this run.
    pub loaded: bool,
    /// Tick time (ms) the snips were last listed again.
    pub checked_at: u32,
    /// The geometry of the last layout.
    pub geom: DrawerGeom,
    /// Tiles drawn since the last refresh (their previews made one a tick), refreshed together.
    pub fresh: Rect,
    /// Tick time (ms) of the last refresh of fresh tiles.
    pub shown_at: u32,
    btn_edge: Rect,
    btn_prev: Rect,
    btn_next: Rect,
    btn_close: Rect,
    btn_back: Rect,
    btn_pin: Rect,
    btn_source: Rect,
    btn_cancel: Rect,
    page_label: Rect,
    title: Rect,
}

impl SnipDrawer {
    /// Whether the drawer is on screen.
    pub fn shown(&self) -> bool {
        self.saved.open && !rect_is_empty(self.rect)
    }

    /// Whether one snip is shown large.
    pub fn viewing(&self) -> bool {
        !self.saved.view.is_empty()
    }

    /// The drawer page that holds snip `k`.
    pub fn page_of(&self, k: usize) -> Option<i32> {
        self.pages.iter().position(|p| p.iter().any(|t| t.0 == k)).map(|p| p as i32)
    }
}

fn edge_label(e: DrawerEdge) -> &'static str {
    match e {
        // TRANSLATORS: the Snips drawer's button naming the edge it is docked at (about 160 px at 44 px); a tap moves it
        // to the top.
        DrawerEdge::Side => c_("snip drawer", "Side"),
        // TRANSLATORS: the Snips drawer's button naming the edge it is docked at (about 160 px at 44 px); a tap moves it
        // to the bottom.
        DrawerEdge::Top => c_("snip drawer", "Top"),
        // TRANSLATORS: the Snips drawer's button naming the edge it is docked at (about 160 px at 44 px); a tap moves it
        // back to the side.
        DrawerEdge::Bottom => c_("snip drawer", "Bottom"),
    }
}

fn hint_label() -> &'static str {
    // TRANSLATORS: the Snips drawer's header while a snip is picked up to be moved (one line, cut short when the drawer
    // is narrow): tap the snip whose place it takes.
    c_("snip drawer", "Tap where it goes")
}

fn page_text(d: &SnipDrawer) -> String {
    format!("{}/{}", d.saved.page + 1, d.pages.len().max(1))
}

const LABEL_H: f32 = 44.0;
const TILE_GAP: f32 = 16.0;

/// Lays the drawer out for `g` (hidden: everything empty): rect, body, pages (clamping the saved
/// page) and the hits of what the drawer shows now (the list, a held snip, or one snip large).
pub fn drawer_layout(d: &mut SnipDrawer, g: &DrawerGeom) {
    hits_clear(&mut d.hits);
    d.geom = *g;
    for r in [&mut d.btn_edge, &mut d.btn_prev, &mut d.btn_next, &mut d.btn_close, &mut d.btn_back, &mut d.btn_pin,
        &mut d.btn_source, &mut d.btn_cancel, &mut d.page_label, &mut d.title]
    {
        *r = RECT_EMPTY;
    }
    if !d.saved.open {
        d.rect = RECT_EMPTY;
        d.inner = RECT_EMPTY;
        d.body = RECT_EMPTY;
        return;
    }
    let edge = d.saved.edge;
    d.rect = drawer_rect(edge, g);
    d.inner = drawer_inner(edge, d.rect, g);
    d.body = drawer_body(edge, d.rect, g);
    d.sizes.resize(d.list.len(), (1, 1));
    d.pics.resize(d.list.len(), TilePic::Waiting);
    let label_h = ui_px(LABEL_H);
    d.pages = drawer_pack(edge, d.body, &d.sizes, label_h, ui_px(TILE_GAP));
    d.saved.page = d.saved.page.clamp(0, d.pages.len() as i32 - 1);
    // A picture made for other tiles (another edge, a turn, the panel or a card moved) is made again for these.
    for &(k, r) in d.pages.iter().flatten() {
        let stale = matches!(d.pics.get(k), Some(TilePic::Ready(c)) if !pic_fits(c, r, d.sizes.get(k).copied().unwrap_or((1, 1))));
        if stale {
            d.pics[k] = TilePic::Waiting;
        }
    }
    if rect_is_empty(d.rect) {
        return;
    }

    // The header row: buttons from the right (and Back from the left), the title in what is left.
    let i = d.inner;
    let hh = g.header_h.min(i.h).max(1);
    let pad_y = ui_px(12.0).min(hh / 6);
    let bh = (hh - 2 * pad_y).max(1);
    let by = i.y + (hh - bh) / 2;
    let (pad_x, gap) = (ui_px(16.0), ui_px(12.0));
    let mut right = i.x + i.w - pad_x;
    let mut left = i.x + pad_x;
    let floor = i.x + pad_x;
    let avail = right - floor;
    // (a button that would not fit whole in the drawer is left out: its hit too)
    let mut take_right = |w: i32| {
        if right - w < floor {
            return RECT_EMPTY;
        }
        let r = Rect { x: right - w, y: by, w, h: bh };
        right -= w + gap;
        r
    };
    let need = |label: &str| ui_button_need_w(bh, IconKind::None, label, ButtonStyle::Plain).max(bh);
    let last_page = d.pages.len() as i32 - 1;
    if d.viewing() {
        d.btn_source = take_right(need(c_("snip", "Source")));
        d.btn_pin = take_right(need(c_("snip", "Pin")));
        d.btn_back = Rect { x: left, y: by, w: bh, h: bh };
        left += bh + gap;
        hit_if(&mut d.hits, d.btn_back, DH_BACK);
        hit_if(&mut d.hits, d.btn_pin, DH_PIN);
        if d.view_meta.is_some() {
            hit_if(&mut d.hits, d.btn_source, DH_SOURCE);
        }
    } else {
        if d.held.is_some() {
            d.btn_cancel = take_right(need(c_("snip", "Cancel")));
        } else {
            d.btn_close = take_right(bh);
        }
        // (in a narrow drawer the page number goes first, then the edge button: never Close or the page buttons)
        let lw = font_measure(FontFace::Bold, ui_small_size(), &format!("{}/{}", last_page + 1, last_page + 1)) + ui_px(16.0);
        let edge_w = if d.held.is_none() { need(edge_label(edge)) + gap } else { 0 };
        let first_w = if d.held.is_some() { need(c_("snip", "Cancel")) } else { bh };
        let room = avail - (first_w + gap) - 2 * (bh + gap) - edge_w;
        d.btn_next = take_right(bh);
        if room >= lw {
            d.page_label = take_right(lw);
        }
        d.btn_prev = take_right(bh);
        if d.held.is_none() {
            d.btn_edge = take_right(need(edge_label(edge)));
            hit_if(&mut d.hits, d.btn_edge, DH_EDGE);
            hit_if(&mut d.hits, d.btn_close, DH_CLOSE);
        } else {
            hit_if(&mut d.hits, d.btn_cancel, DH_CANCEL);
        }
        if d.saved.page > 0 {
            hit_if(&mut d.hits, d.btn_prev, DH_PREV);
        }
        if d.saved.page < last_page {
            hit_if(&mut d.hits, d.btn_next, DH_NEXT);
        }
        // Tiles (a tile's hit takes its label and the body's width or height across), then the space after the last.
        let b = d.body;
        let page = d.pages[d.saved.page as usize].clone();
        for &(k, r) in &page {
            let hr = if edge.is_row() {
                Rect { x: r.x, y: b.y, w: r.w, h: b.h }
            } else {
                Rect { x: b.x, y: r.y, w: b.w, h: r.h + label_h }
            };
            hits_add(&mut d.hits, hr, DH_TILE, k as i32);
        }
        if d.saved.page == last_page {
            if let Some(&(_, r)) = page.last() {
                let end = if edge.is_row() {
                    let x = r.x + r.w + ui_px(TILE_GAP);
                    Rect { x, y: b.y, w: b.x + b.w - x, h: b.h }
                } else {
                    let y = r.y + r.h + label_h + ui_px(TILE_GAP);
                    Rect { x: b.x, y, w: b.w, h: b.y + b.h - y }
                };
                if end.w > 0 && end.h > 0 {
                    hits_add(&mut d.hits, end, DH_END, 0);
                }
            }
        }
    }
    d.title = Rect { x: left, y: i.y, w: (right + gap - left).max(0), h: hh };
}

/// Whether `c` is what `drawer_fit` makes of a snip of `size` for tile `r`: inside it, and as large as it can be
/// (the snip's own size when that fits, else one side the tile's, give or take the rounding).
fn pic_fits(c: &Canvas, r: Rect, size: (i32, i32)) -> bool {
    if c.w > r.w || c.h > r.h {
        return false;
    }
    if size.0 <= r.w && size.1 <= r.h {
        return true;
    }
    (r.w - c.w).abs() <= 1 || (r.h - c.h).abs() <= 1
}

fn hit_if(hits: &mut HitList, r: Rect, id: i32) {
    if !rect_is_empty(r) {
        hits_add(hits, r, id, 0);
    }
}

fn button_style(d: &SnipDrawer, id: i32) -> ButtonStyle {
    if d.pressed_id == id {
        ButtonStyle::Selected
    } else if d.hits.h.iter().any(|h| h.id == id) {
        ButtonStyle::Plain
    } else {
        ButtonStyle::Disabled
    }
}

/// Paints the drawer into `dst`, clipped to `clip`. Never reads the disk.
pub fn drawer_paint(d: &SnipDrawer, dst: &mut Canvas, clip: Rect) {
    if !d.shown() || !rect_overlaps(clip, d.rect) {
        return;
    }
    let prev = dst.clip;
    // (nothing of the drawer's is ever painted past its rect, onto the page)
    let eff = rect_intersect(rect_intersect(prev, clip), d.rect);
    if rect_is_empty(eff) {
        return;
    }
    canvas_set_clip(dst, eff);
    let r = d.rect;
    canvas_fill(dst, r, 255);
    let i = d.inner;
    let hh = d.geom.header_h.min(i.h).max(1);

    // Header.
    let title = if d.viewing() {
        snip_name_shown(&d.saved.view)
    } else if d.held.is_some() {
        hint_label().to_string()
    } else {
        c_("panel", "Snips").to_string()
    };
    if d.title.w > ui_px(60.0) {
        ui_text_name(dst, FontFace::Bold, ui_text_size(), ui_small_size() * 0.8, d.title, &title, 1, 0);
    }
    let arrows = if d.saved.edge.is_row() { (IconKind::Prev, IconKind::Next) } else { (IconKind::Up, IconKind::Down) };
    let buttons: [(Rect, i32, IconKind, &str); 8] = [
        (d.btn_edge, DH_EDGE, IconKind::None, edge_label(d.saved.edge)),
        (d.btn_prev, DH_PREV, arrows.0, ""),
        (d.btn_next, DH_NEXT, arrows.1, ""),
        (d.btn_close, DH_CLOSE, IconKind::Close, ""),
        (d.btn_back, DH_BACK, IconKind::Back, ""),
        (d.btn_pin, DH_PIN, IconKind::None, c_("snip", "Pin")),
        (d.btn_source, DH_SOURCE, IconKind::None, c_("snip", "Source")),
        (d.btn_cancel, DH_CANCEL, IconKind::None, c_("snip", "Cancel")),
    ];
    for (br, id, icon, label) in buttons {
        if !rect_is_empty(br) {
            ui_button(dst, br, icon, label, button_style(d, id));
        }
    }
    if !rect_is_empty(d.page_label) {
        font_draw_centered(dst, FontFace::Bold, ui_small_size(), d.page_label, &page_text(d), 0);
    }
    let line_h = ui_line().max(1);
    canvas_fill(dst, Rect { x: i.x, y: i.y + hh - line_h, w: i.w, h: line_h }, 180);

    // Body: one snip large, the tiles of the page, or how to make a first snip.
    let b = d.body;
    if d.viewing() {
        if let Some(pic) = d.view_pic.as_ref().filter(|p| p.w > 0 && p.h > 0) {
            canvas_blit(dst, pic, Rect { x: 0, y: 0, w: pic.w, h: pic.h }, b.x + (b.w - pic.w) / 2, b.y + (b.h - pic.h) / 2);
        }
    } else if d.list.is_empty() {
        // TRANSLATORS: the Snips drawer with no snips yet (wrapped in the drawer, up to 5 lines): Select and Save as the
        // tool picker and Snip mode's bar name them.
        let text = c_("snip drawer", "No snips yet. Hold Select in the tool picker, drag a box over the page, then tap Save.");
        let line = ui_px(62.0);
        font_draw_wrapped(dst, FontFace::Regular, ui_text_size(), Rect { x: b.x, y: b.y + ui_px(24.0), w: b.w, h: 5 * line }, text, 5, line, true, 0);
    } else if let Some(page) = d.pages.get(d.saved.page as usize) {
        let label_h = ui_px(LABEL_H);
        for &(k, tr) in page {
            canvas_fill(dst, tr, 255);
            match d.pics.get(k) {
                Some(TilePic::Ready(pv)) => {
                    canvas_blit(dst, pv, Rect { x: 0, y: 0, w: pv.w, h: pv.h }, tr.x + (tr.w - pv.w) / 2, tr.y + (tr.h - pv.h) / 2);
                }
                other => {
                    let icon = if matches!(other, Some(TilePic::Failed)) { IconKind::Ban } else { IconKind::Hourglass };
                    let s = (tr.w.min(tr.h) / 3).max(1);
                    ui_icon(dst, icon, Rect { x: tr.x + (tr.w - s) / 2, y: tr.y + (tr.h - s) / 2, w: s, h: s }, 170);
                }
            }
            let held = d.held == Some(k);
            ui_frame(dst, tr, ui_px(8.0), 0, false, if held { ui_px(9.0) } else { ui_px(3.0) });
            if let Some(e) = d.list.get(k) {
                let lr = Rect { x: tr.x, y: tr.y + tr.h + ui_px(4.0), w: tr.w.max(ui_px(120.0)).min(b.x + b.w - tr.x), h: label_h - ui_px(4.0) };
                ui_text_name(dst, FontFace::Regular, ui_small_size() * 0.85, ui_small_size() * 0.6, lr, &snip_name_shown(&e.file), 1, 0);
            }
        }
    }

    // A 3 px border round the whole drawer.
    let t = ui_px(3.0).max(1);
    canvas_fill(dst, Rect { x: r.x, y: r.y, w: r.w, h: t }, 0);
    canvas_fill(dst, Rect { x: r.x, y: r.y + r.h - t, w: r.w, h: t }, 0);
    canvas_fill(dst, Rect { x: r.x, y: r.y, w: t, h: r.h }, 0);
    canvas_fill(dst, Rect { x: r.x + r.w - t, y: r.y, w: t, h: r.h }, 0);
    dst.clip = prev;
}

/// Reads snip `file` and fits it into `w` x `h` (never enlarged): a tile picture or the large view.
pub fn drawer_fit(file: &str, w: i32, h: i32) -> (TilePic, Option<SnipMeta>) {
    let (full, meta) = match snip_read(file) {
        Ok(v) => v,
        Err(_) => return (TilePic::Failed, None),
    };
    if full.w <= 0 || full.h <= 0 || w <= 0 || h <= 0 {
        return (TilePic::Failed, meta);
    }
    let sc = (w as f32 / full.w as f32).min(h as f32 / full.h as f32).min(1.0);
    if sc >= 1.0 {
        return (TilePic::Ready(full), meta);
    }
    let mut small = Canvas::default();
    if canvas_init(&mut small, ((full.w as f32 * sc) as i32).max(1), ((full.h as f32 * sc) as i32).max(1)) != 0 {
        return (TilePic::Failed, meta);
    }
    canvas_downsample(&mut small, &full);
    (TilePic::Ready(small), meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom() -> DrawerGeom {
        ui_init(300.0);
        DrawerGeom {
            area: Rect { x: 0, y: 72, w: 1860, h: 2408 },
            panel: Rect { x: 1704, y: 220, w: 128, h: 1400 },
            panel_left: false,
            px_per_mm: 11.8,
            header_h: 108,
        }
    }

    fn mm(g: &DrawerGeom, px: i32) -> f32 {
        px as f32 / g.px_per_mm
    }

    #[test]
    fn side_docks_on_the_panels_side_at_the_screen_edge() {
        let g = geom();
        let r = drawer_rect(DrawerEdge::Side, &g);
        assert_eq!(r.x + r.w, 1860);
        assert_eq!((r.y, r.h), (g.area.y, g.area.h));
        let inner = drawer_inner(DrawerEdge::Side, r, &g);
        assert!(inner.x + inner.w <= g.panel.x, "inner {inner:?} under the panel");
        assert!((40.0..=80.0).contains(&mm(&g, inner.w)), "inner width {} mm", mm(&g, inner.w));
        let gl = DrawerGeom { panel: Rect { x: 28, ..g.panel }, panel_left: true, ..g };
        let r = drawer_rect(DrawerEdge::Side, &gl);
        assert_eq!(r.x, 0);
        let inner = drawer_inner(DrawerEdge::Side, r, &gl);
        assert!(inner.x >= gl.panel.x + gl.panel.w);
        assert!((40.0..=80.0).contains(&mm(&gl, inner.w)));
    }

    #[test]
    fn a_panel_away_from_the_edge_leaves_the_side_drawer_its_own_width() {
        let g = DrawerGeom { panel: Rect { x: 1000, ..geom().panel }, ..geom() };
        let r = drawer_rect(DrawerEdge::Side, &g);
        assert_eq!(r.x + r.w, 1860);
        assert!((40.0..=80.0).contains(&mm(&g, r.w)));
        assert_eq!(drawer_inner(DrawerEdge::Side, r, &g), r);
    }

    #[test]
    fn top_and_bottom_span_the_width_inside_the_area() {
        let g = geom();
        let t = drawer_rect(DrawerEdge::Top, &g);
        assert_eq!((t.x, t.y, t.w), (0, g.area.y, 1860));
        assert!((35.0..=70.0).contains(&mm(&g, t.h)), "height {} mm", mm(&g, t.h));
        let b = drawer_rect(DrawerEdge::Bottom, &g);
        assert_eq!(b.y + b.h, g.area.y + g.area.h);
        assert_eq!(b.w, 1860);
        let under_card = DrawerGeom { area: Rect { y: 540, h: 2480 - 540, ..g.area }, ..g };
        assert_eq!(drawer_rect(DrawerEdge::Top, &under_card).y, 540);
    }

    #[test]
    fn top_row_stops_short_of_the_panel() {
        let g = DrawerGeom { panel: Rect { y: 100, ..geom().panel }, ..geom() };
        let r = drawer_rect(DrawerEdge::Top, &g);
        let inner = drawer_inner(DrawerEdge::Top, r, &g);
        assert!(inner.x + inner.w <= g.panel.x);
        // the panel lower down does not cut the row
        let g2 = DrawerGeom { panel: Rect { y: 1200, ..geom().panel }, ..geom() };
        let r2 = drawer_rect(DrawerEdge::Top, &g2);
        assert_eq!(drawer_inner(DrawerEdge::Top, r2, &g2), r2);
    }

    #[test]
    fn side_body_starts_past_the_panel() {
        let g = geom();
        let r = drawer_rect(DrawerEdge::Side, &g);
        let body = drawer_body(DrawerEdge::Side, r, &g);
        assert!(body.x + body.w <= g.panel.x);
        assert!(body.y >= r.y + g.header_h);
    }

    #[test]
    fn pack_side_fills_a_page_then_turns() {
        let body = Rect { x: 0, y: 0, w: 560, h: 2200 };
        let sizes = [(600, 400); 8];
        let pages = drawer_pack(DrawerEdge::Side, body, &sizes, 44, 16);
        assert!(pages.len() >= 2, "{} pages", pages.len());
        let order: Vec<usize> = pages.iter().flatten().map(|t| t.0).collect();
        assert_eq!(order, (0..8).collect::<Vec<_>>());
        for p in &pages {
            for (_, r) in p {
                assert!(r.y >= body.y && r.y + r.h + 44 <= body.y + body.h, "tile {r:?} not whole");
                assert!(r.w <= body.w);
            }
        }
    }

    #[test]
    fn pack_row_goes_left_to_right() {
        let body = Rect { x: 10, y: 500, w: 1800, h: 500 };
        let pages = drawer_pack(DrawerEdge::Bottom, body, &[(600, 400); 6], 44, 16);
        let first = &pages[0];
        assert!(first.len() >= 2);
        for w in first.windows(2) {
            assert!(w[1].1.x >= w[0].1.x + w[0].1.w);
        }
        for (_, r) in first {
            assert!(r.x + r.w <= body.x + body.w && r.y + r.h + 44 <= body.y + body.h);
        }
    }

    #[test]
    fn pack_caps_extreme_shapes() {
        let side = Rect { x: 0, y: 0, w: 560, h: 2200 };
        let p = drawer_pack(DrawerEdge::Side, side, &[(1860, 40), (0, 0), (200, 9000)], 44, 16);
        for (_, r) in p.iter().flatten() {
            assert!(r.w >= 1 && r.h >= 1);
            assert!(r.h <= side.h / 2);
        }
        let row = Rect { x: 0, y: 0, w: 1800, h: 500 };
        let p = drawer_pack(DrawerEdge::Bottom, row, &[(200, 2000), (5000, 10)], 44, 16);
        for (_, r) in p.iter().flatten() {
            assert!(r.w >= 1 && r.h >= 1 && r.w <= row.w / 2);
        }
    }

    #[test]
    fn two_capped_tiles_share_a_page() {
        // wide snips (lines of text) in a Top/Bottom drawer, tall ones at the side: each is capped, and two still fit
        let row = Rect { x: 72, y: 180, w: 1716, h: 620 };
        let p = drawer_pack(DrawerEdge::Top, row, &[(1470, 350), (1500, 450), (1400, 300)], 44, 16);
        assert_eq!(p[0].len(), 2, "{p:?}");
        let side = Rect { x: 140, y: 180, w: 560, h: 2200 };
        let p = drawer_pack(DrawerEdge::Side, side, &[(200, 9000), (300, 8000), (100, 5000)], 44, 16);
        assert_eq!(p[0].len(), 2, "{p:?}");
        for (_, r) in p.iter().flatten() {
            assert!(r.y + r.h + 44 <= side.y + side.h);
        }
    }

    #[test]
    fn pack_empty_is_one_empty_page() {
        let pages = drawer_pack(DrawerEdge::Side, Rect { x: 0, y: 0, w: 500, h: 900 }, &[], 44, 16);
        assert_eq!(pages.len(), 1);
        assert!(pages[0].is_empty());
    }

    #[test]
    fn edge_cycles_side_top_bottom() {
        assert_eq!(DrawerEdge::Side.next(), DrawerEdge::Top);
        assert_eq!(DrawerEdge::Top.next(), DrawerEdge::Bottom);
        assert_eq!(DrawerEdge::Bottom.next(), DrawerEdge::Side);
        for e in [DrawerEdge::Side, DrawerEdge::Top, DrawerEdge::Bottom] {
            assert_eq!(DrawerEdge::parse(e.name()), Some(e));
        }
    }

    #[test]
    fn saved_round_trips() {
        let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("grimoire-drawer-saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        assert_eq!(drawer_saved_load(), DrawerSaved::default());
        let d = DrawerSaved { open: true, edge: DrawerEdge::Bottom, page: 2, view: "Snip 3.png".into() };
        assert_eq!(drawer_saved_save(&d), 0);
        assert_eq!(drawer_saved_load(), d);
        std::fs::write(root.join(SNIP_DRAWER_FILE), b"\xff\xfe garbage\nedge=sideways\npage=x\n").unwrap();
        assert_eq!(drawer_saved_load(), DrawerSaved::default());
    }

    #[test]
    fn layout_pages_and_clamps_the_saved_page() {
        let g = geom();
        let mut d = SnipDrawer::default();
        d.saved.open = true;
        d.saved.page = 9;
        d.list = (0..12).map(|i| SnipEntry { file: format!("S{i}.png"), name: format!("S{i}"), mtime: (0, 0) }).collect();
        d.sizes = vec![(800, 600); 12];
        drawer_layout(&mut d, &g);
        assert!(d.pages.len() >= 2);
        assert_eq!(d.saved.page, d.pages.len() as i32 - 1);
        assert!(d.hits.h.iter().any(|h| h.id == DH_EDGE));
        assert!(d.hits.h.iter().any(|h| h.id == DH_CLOSE));
        assert!(d.hits.h.iter().any(|h| h.id == DH_PREV));
        assert!(d.hits.h.iter().all(|h| rect_contains(d.rect, h.r.x, h.r.y)));
    }

    #[test]
    fn header_buttons_stay_inside_a_narrow_drawer() {
        // a small screen with a two-column panel at its right edge
        let g = DrawerGeom {
            area: Rect { x: 0, y: 0, w: 1000, h: 1400 },
            panel: Rect { x: 758, y: 100, w: 242, h: 1046 },
            panel_left: false,
            px_per_mm: 11.8,
            header_h: 108,
        };
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut d = SnipDrawer::default();
        d.saved.open = true;
        d.list = (0..3).map(|i| SnipEntry { file: format!("S{i}.png"), name: format!("S{i}"), mtime: (0, 0) }).collect();
        d.sizes = vec![(800, 600); 3];
        drawer_layout(&mut d, &g);
        assert!(mm(&g, d.inner.w) >= 40.0, "beside the panel: {} mm", mm(&g, d.inner.w));
        for h in &d.hits.h {
            assert!(h.r.x >= d.inner.x && h.r.x + h.r.w <= d.inner.x + d.inner.w, "hit {} at {:?} outside {:?}", h.id, h.r, d.inner);
        }
        assert!(d.hits.h.iter().any(|h| h.id == DH_CLOSE));
    }
}

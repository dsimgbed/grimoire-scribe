//! page.h: strokes and pages. (Also page.c: hit testing, page rendering and compaction.)

use crate::prelude::*;
use std::rc::Rc;

#[derive(Clone, Debug, Default)]
pub struct Stroke {
    pub tool: ToolKind,
    /// snapshot at draw time
    pub params: ToolParams,
    /// fixed from stroke_new on: an erase stroke's texture is its top byte
    pub seed: u32,
    /// the record's spare bytes, carried as read: colour, layer, flags
    /// (docs/FORMAT.md); this version reads only ext[2]'s low 4 bits, the
    /// tip variant (brush.h)
    pub ext: [u8; 3],
    /// the points (the C's pts, n, cap)
    pub pts: Vec<PenSample>,
    /// covers every rendered pixel (points + the render tool's max radius + 2)
    pub bbox: Rect,
}

/// Erase strokes (tool TOOL_ERASER) restore the paper under them instead of depositing ink: white
/// ink with a drawing tool's texture and settings, or the precise eraser's round hard tip
/// (docs/FORMAT.md, Erase strokes). The seed's top byte holds the texture, the tool + 1 (0 = the
/// round tip), and the brush hashes only its low 24 bits.
#[inline]
pub fn stroke_is_erase(s: &Stroke) -> bool {
    s.tool == TOOL_ERASER
}
/// The tool whose look and reach a stroke draws with: its own, or an erase stroke's texture
/// (TOOL_ERASER, the round tip, also for a texture this version does not have). It comes from the
/// seed, so every stroke knows it before its first point: the reader, scale_page and the editor.
pub fn stroke_render_tool(s: &Stroke) -> ToolKind {
    if s.tool != TOOL_ERASER {
        return s.tool;
    }
    let t = (s.seed >> 24) as i32; // the texture: a drawing tool + 1, or 0 for the round tip
    if t >= 1 && t <= PAGE_TOOLS as i32 && t - 1 != TOOL_ERASER.0 {
        ToolKind(t - 1)
    } else {
        TOOL_ERASER
    }
}
/// An upper bound on the work page_render does drawing these strokes, read in one pass over the points, so a drawing
/// whose work is past a budget is refused before it starts (a sticker's preview, stickersheet.rs): for each stroke the
/// dabs of its path (brush_walk_work, at its render tool's largest radius with the tip it is drawn with), and a pooling
/// pen's still dabs (brush_pool_work, real ink: issue #388); a Spray stroke's blots instead (brush_spray_work, issue
/// #389). A cell stroke (pixel art, issue #406) is counted by its cells instead (brush_cells_work): its reach is a
/// cell and a half, but it fills each cell once, not a dab at every step of its path. Floors' copies are not counted.
pub fn strokes_work_bound(strokes: &[Box<Stroke>], dpi: f32) -> f64 {
    let dpi = if dpi > 50.0 && dpi < 2000.0 { dpi } else { 300.0 }; // (as brush_begin takes it)
    let mut w = 0.0;
    for s in strokes {
        let (t, erase) = (stroke_render_tool(s), stroke_is_erase(s));
        if brush_cells(t, stroke_tip(s)) {
            w += brush_cells_work(&s.params, &s.pts, dpi);
            continue;
        }
        // (the tip stroke_brush_begin draws it with: its own, or the current one for a tip this version does not know)
        let known = brush_tip_known(t, stroke_tip(s));
        let tip = if known { stroke_tip(s) } else { brush_tip_current(t) };
        let (mut len, mut ms) = (0.0f64, 0.0f64);
        for q in s.pts.windows(2) {
            let l = ((q[1].x - q[0].x) as f64).hypot((q[1].y - q[0].y) as f64);
            if l <= 20001.0 {
                len += l;
            }
            ms += brush_gap_ms(q[0].t_ms, q[1].t_ms) as f64;
        }
        if t == TOOL_SPRAY && !erase {
            // (a pattern this version does not know is drawn as the one picked now, which may change: the most of any)
            let tips = if known { tip..tip + 1 } else { 0..SPRAY_PATTERNS };
            w += tips.map(|v| brush_spray_work(v, &s.params, dpi, ms, len, s.pts.len())).fold(0.0, f64::max);
            continue;
        }
        let r = brush_max_radius(t, tip, &s.params, dpi);
        w += brush_walk_work(r, len);
        if !erase && brush_pools(t, tip) {
            w += brush_pool_work(r, ms);
        }
    }
    w
}

/// The seed for a new erase stroke: the texture (a drawing tool, or TOOL_ERASER for the round tip;
/// anything else is the round tip too) in the top byte, the low 24 bits of hash below it. The Ink
/// pen's texture is the fineliner's, the look it draws with (a page file has no texture past
/// PAGE_TOOLS); the stroke's parameters keep its widths.
pub fn erase_seed(texture: ToolKind, hash: u32) -> u32 {
    // (and the Spray's the marker's, as page files hold its strokes: issue #388; the Shader's the highlighter's, the
    // same way, and with the highlighter's current tip, stroke_mark_tip: issue #400)
    let t = match texture {
        TOOL_INK_PEN => TOOL_FINELINER.0,
        TOOL_SPRAY => TOOL_MARKER.0,
        TOOL_SHADER => TOOL_HIGHLIGHTER.0,
        t => t.0,
    };
    let top = if t >= 0 && t < PAGE_TOOLS as i32 && t != TOOL_ERASER.0 { t as u32 + 1 } else { 0 };
    top << 24 | (hash & 0xFFFFFF)
}
/// The tip variant s was drawn with (brush.h): ext[2]'s low 4 bits.
#[inline]
pub fn stroke_tip(s: &Stroke) -> u8 {
    s.ext[2] & 0x0F
}
/// A stroke being drawn now: records the tip this version draws its tool with (the render tool's,
/// so white ink in the highlighter's texture gets the highlighter's).
pub fn stroke_mark_tip(s: &mut Stroke) {
    s.ext[2] = (s.ext[2] & 0xF0) | brush_tip_current(stroke_render_tool(s));
}
/// Starts b to draw s, live or replayed: one start for both, so they give the same pixels. An
/// erase stroke's brush restores toward the paper given (as in brush_set_erase, NULL = white),
/// which must cover the canvas's clip while it draws; an ink stroke's ignores it.
pub fn stroke_brush_begin(b: &mut BrushState, s: &Stroke, dpi: f32, paper: Option<std::rc::Rc<Vec<u8>>>, x0: i32, y0: i32, stride: i32) {
    let erase = stroke_is_erase(s);
    let t = stroke_render_tool(s);
    brush_begin(b, t, &s.params, if erase { s.seed & 0xFFFFFF } else { s.seed }, dpi);
    // The tip it was drawn with; one this version does not know is drawn with the current one.
    if brush_tip_known(t, stroke_tip(s)) {
        b.tip = stroke_tip(s);
    }
    if erase {
        brush_set_erase(b, paper, x0, y0, stride); // (Solid or not by the settings: brush_set_erase)
    } else {
        b.solid = stroke_solid(s, b.tip);
        b.dots = stroke_dots(s, b.tip);
    }
}

/// Whether stroke s, drawn with tip variant `tip`, is drawn Solid now: Ink edges at Solid (ink_edges) and a
/// stroke the rule takes (stroke_may_be_solid). Pages reach the rule here alone.
pub fn stroke_solid(s: &Stroke, tip: u8) -> bool {
    ink_edges() == InkEdges::Solid && !stroke_is_erase(s) && stroke_ruled(s, InkRule::Solid) && brush_ink_solid(s.tool, tip, &s.params, s.ext[0])
}
/// Whether stroke s is drawn Solid when Ink edges is Solid (brush_ink_solid with its own tip and colour).
pub fn stroke_may_be_solid(s: &Stroke) -> bool {
    let t = stroke_render_tool(s);
    let tip = if brush_tip_known(t, stroke_tip(s)) { stroke_tip(s) } else { brush_tip_current(t) };
    !stroke_is_erase(s) && stroke_ruled(s, InkRule::Solid) && brush_ink_solid(s.tool, tip, &s.params, s.ext[0])
}
/// Whether stroke s, drawn with tip variant `tip`, is drawn in dots now (2.4, #418): Gray ink at Dots (gray_ink) and
/// a stroke Gray ink's rule takes (stroke_may_be_dots). Pages reach the rule here alone.
pub fn stroke_dots(s: &Stroke, tip: u8) -> bool {
    gray_ink() == GrayInk::Dots && !stroke_is_erase(s) && stroke_ruled(s, InkRule::Dots) && brush_ink_dots(s.tool, tip, &s.params, s.ext[0])
}
/// Whether stroke s is drawn in dots when Gray ink is Dots (brush_ink_dots with its own tip and colour).
pub fn stroke_may_be_dots(s: &Stroke) -> bool {
    let t = stroke_render_tool(s);
    let tip = if brush_tip_known(t, stroke_tip(s)) { stroke_tip(s) } else { brush_tip_current(t) };
    !stroke_is_erase(s) && stroke_ruled(s, InkRule::Dots) && brush_ink_dots(s.tool, tip, &s.params, s.ext[0])
}
/// The per-stroke gate (brush_ink_ruled) for `rule`, asked with the tip s records, as well as with the one it is drawn
/// with (the rules above): a tip this version does not know is drawn with its tool's current one, and pixel art's
/// cells (the ballpoint's tip 1, #406) stay as Smooth draws them here too, under every setting.
fn stroke_ruled(s: &Stroke, rule: InkRule) -> bool {
    brush_ink_ruled(s.tool, stroke_tip(s), s.ext[0], rule)
}

/// a notebook id with its terminator (STORE_ID_LEN)
pub const PAGE_NB_LEN: usize = 24;

/// A stroke's identity while it is boxed: its address, which the C's undo history finds strokes by
/// ("Strokes are located by pointer on undo/redo", history.c). Compared, never dereferenced.
pub type StrokeId = usize;
#[inline]
pub fn stroke_id(s: &Stroke) -> StrokeId {
    s as *const Stroke as usize
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    /// may be a kind this build does not know (paper_is_known): drawn blank, kept
    pub paper: PaperKind,
    /// The notebook the page is in (its id): where an image paper's picture is (bgimage.c). The store
    /// sets it on every page it makes or reads for a notebook; "" (a page of none) draws one white.
    pub nb: FixedStr<PAGE_NB_LEN>,
    /// page px
    pub w: i32,
    pub h: i32,
    /// owned, draw order (the C's strokes, n, cap). Boxed: a stroke keeps its address while it moves
    /// between the page and the undo history, which knows it by that (stroke_id).
    pub strokes: Vec<Box<Stroke>>,
    /// chunks after the last stroke, written back as they were (the C's tail, tail_len)
    pub tail: Vec<u8>,
    /// The user layers' `layr` chunk, read out of the tail (docs/FORMAT.md, User layers; store.rs reads it), or set
    /// since by page_layer_set_hidden and page_layer_set_name. None: the page has none, and page_serialize writes the
    /// tail as it is. Some: page_serialize writes this in place of the tail's first `layr` chunk (or after the other
    /// chunks), so the tail's own copy of it may be older.
    pub layers: Option<Box<LayerTable>>,
    /// from a newer Grimoire (or not all readable): shown, never changed or written
    pub readonly: bool,
}

/// A page's `layr` chunk (docs/FORMAT.md, User layers): which of its user layers are hidden and what they are called,
/// keyed by the floor of each layer's marker (0 for the bottom layer), as version 1 lays it out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerTable {
    /// The chunk's data as read when this version cannot read it (another version, or bytes that do not read as
    /// version 1 lays them out): written back byte for byte, its layers drawn and unnamed, and hiding and naming a
    /// layer refused on the page (page_layers_locked). None for a chunk this version reads.
    pub unread: Option<Vec<u8>>,
    /// version 1's page flags: bit 0 reserved for the text hidden (#405), the others reserved; kept as read
    pub flags: u8,
    /// version 1's entries in the chunk's order (the first of a floor counts)
    pub entries: Vec<LayerEntry>,
    /// The floors whose markers an undo or redo step holds (page_layers_hold): their entries outlive their markers at
    /// a write, so a layer deleted and brought back keeps its name and its eye. A bit per floor; never written.
    pub held: [u64; 4],
}

/// One layer's entry in `layr` version 1.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerEntry {
    /// the floor of the layer's marker; 0 the bottom layer, which has none
    pub g: u8,
    /// bit 0 LAYER_HIDDEN; the others reserved, kept as read
    pub flags: u8,
    /// reserved (255 = opaque, which this version draws whatever it says), kept as read
    pub opacity: u8,
    /// at most LAYER_NAME_MAX bytes of UTF-8; empty for none (the layer's place names it)
    pub name: String,
}

pub fn stroke_new(t: ToolKind, p: &ToolParams, seed: u32) -> Box<Stroke> {
    Box::new(Stroke { tool: t, params: *p, seed, ..Default::default() })
}
pub fn stroke_free(s: Box<Stroke>) {
    drop(s)
}
/// grows bbox (by the render tool)
pub fn stroke_append(s: &mut Stroke, pt: &PenSample, dpi: f32) {
    if s.pts.len() == s.pts.capacity() {
        // (the C doubles from 64, and drops the point when the memory is not there)
        let nc = if s.pts.capacity() > 0 { s.pts.capacity() * 2 } else { 64 };
        if s.pts.try_reserve_exact(nc - s.pts.len()).is_err() {
            return;
        }
    }
    s.pts.push(*pt);
    let (t, tip) = (stroke_render_tool(s), stroke_tip(s));
    // A cell stroke's box is its cells (pixel art, issue #406): the cell of each point and those walked between
    // them lie in the rect their corners make.
    if brush_cells(t, tip) {
        s.bbox = rect_union(s.bbox, brush_cell_rect(&s.params, dpi, pt.x, pt.y));
        return;
    }
    // An erase stroke reaches as far as its texture's tool does (white charcoal's specks).
    let pad = brush_max_radius(t, tip, &s.params, dpi) + 2.0;
    s.bbox = rect_union(s.bbox, rect_from_points(pt.x, pt.y, pt.x, pt.y, pad));
}

// (The float expressions below are the C's, contracted as clang contracts them: PORTING.md, Floating
// point. `a * b + c * d` fuses its left product, `a * b - c * d` too.)
fn seg_point_dist2(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let l2 = fmla(dx, dx, dy * dy);
    let t = if l2 > 0.0 { clampf(fmla(px - ax, dx, (py - ay) * dy) / l2, 0.0, 1.0) } else { 0.0 };
    let ex = px - fmla(dx, t, ax);
    let ey = py - fmla(dy, t, ay);
    fmla(ex, ex, ey * ey)
}

fn segs_intersect(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32, dx: f32, dy: f32) -> bool {
    let d1 = fmla(dx - cx, ay - cy, -((dy - cy) * (ax - cx)));
    let d2 = fmla(dx - cx, by - cy, -((dy - cy) * (bx - cx)));
    let d3 = fmla(bx - ax, cy - ay, -((by - ay) * (cx - ax)));
    let d4 = fmla(bx - ax, dy - ay, -((by - ay) * (dx - ax)));
    ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0))
}

fn seg_seg_dist2(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32, dx: f32, dy: f32) -> f32 {
    if segs_intersect(ax, ay, bx, by, cx, cy, dx, dy) {
        return 0.0;
    }
    let mut m = seg_point_dist2(ax, ay, cx, cy, dx, dy);
    m = m.min(seg_point_dist2(bx, by, cx, cy, dx, dy));
    m = m.min(seg_point_dist2(cx, cy, ax, ay, bx, by));
    m = m.min(seg_point_dist2(dx, dy, ax, ay, bx, by));
    m
}

/// True if the segment (x0,y0)-(x1,y1) swept with radius r touches the stroke.
pub fn stroke_hit_segment(s: &Stroke, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, dpi: f32) -> bool {
    let n = s.pts.len();
    if n == 0 {
        return false;
    }
    let sweep = rect_from_points(x0, y0, x1, y1, r + 1.0);
    if !rect_overlaps(sweep, s.bbox) {
        return false;
    }
    for i in 0..n {
        let a = &s.pts[i];
        let b = &s.pts[if i + 1 < n { i + 1 } else { i }];
        let mut ra = 0.0f32;
        let mut op = 0.0f32;
        brush_dab(s.tool, &s.params, a, dpi, &mut ra, &mut op);
        let lim = r + ra;
        if seg_seg_dist2(x0, y0, x1, y1, a.x, a.y, b.x, b.y) <= lim * lim {
            return true;
        }
    }
    false
}

/// True if (x,y) lies within r px of the rendered stroke (polyline distance <= r + half width).
pub fn stroke_hit(s: &Stroke, x: f32, y: f32, r: f32, dpi: f32) -> bool {
    stroke_hit_segment(s, x, y, x, y, r, dpi)
}

/// any paper value is kept as it is
pub fn page_new(w: i32, h: i32, paper: PaperKind) -> Box<Page> {
    // an unknown kind stays as it is: a newer Grimoire draws it (docs/FORMAT.md)
    Box::new(Page { w, h, paper, ..Default::default() })
}
/// frees strokes and tail too
pub fn page_free(p: Box<Page>) {
    drop(p)
}
/// takes ownership, appends
pub fn page_add(p: &mut Page, s: Box<Stroke>) {
    let n = p.strokes.len() as i32;
    page_insert(p, n, s)
}

fn page_grow(p: &mut Page) -> bool {
    if p.strokes.len() < p.strokes.capacity() {
        return true;
    }
    let nc = if p.strokes.capacity() > 0 { p.strokes.capacity() * 2 } else { 32 };
    p.strokes.try_reserve_exact(nc - p.strokes.len()).is_ok()
}
/// takes ownership
pub fn page_insert(p: &mut Page, index: i32, s: Box<Stroke>) {
    if !page_grow(p) {
        qlog!("page: out of memory, stroke dropped");
        stroke_free(s);
        return;
    }
    let index = clampi(index, 0, p.strokes.len() as i32);
    p.strokes.insert(index as usize, s);
}
/// returns ownership
pub fn page_remove(p: &mut Page, index: i32) -> Box<Stroke> {
    // (the C returns NULL for an index out of range; every caller passes one that is in it, and the
    // skeleton's signature has no None: this panics where the C would hand back NULL)
    assert!(index >= 0 && (index as usize) < p.strokes.len(), "page_remove: index {index} out of range");
    p.strokes.remove(index as usize)
}
pub fn page_clear_strokes(p: &mut Page) {
    p.strokes.clear();
}

/// Renders paper + every stroke intersecting region, clipped to region. Strokes are
/// replayed from their first sample with brush_add so the result equals the live render.
/// A stroke with a tool this build does not know is never drawn. Erase strokes restore the paper
/// drawn here (a copy of it where they reach into the region). Hidden user layers are left out, here
/// and in every drawing below but page_render_every_layer (docs/FORMAT.md, User layers): the screen,
/// thumbnails, previews, exports and share pages all come through render_from.
pub fn page_render(c: &mut Canvas, p: &Page, region: Rect, dpi: f32) {
    page_render_layers(c, p, region, dpi, PAGE_LAYER_ALL)
}
/// The same with either layer left out (the canvas keeps what it had there, white if fresh):
/// the share studio recolors paper and ink separately. Without the paper layer, erase strokes
/// restore toward white, which is right on a fresh white canvas only: never draw a page in two
/// passes (the paper layer, then the ink layer over it), as that wipes the paper's lines under
/// every erase stroke. Draw both layers in one call.
pub const PAGE_LAYER_PAPER: i32 = 1;
pub const PAGE_LAYER_INK: i32 = 2;
pub const PAGE_LAYER_ALL: i32 = 3;
pub fn page_render_layers(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, layers: i32) {
    render_layers(c, p, region, dpi, layers, None, -1, None, None, false)
}
/// page_render with the hidden user layers drawn too, as compaction judges a page (every layer shown).
pub fn page_render_every_layer(c: &mut Canvas, p: &Page, region: Rect, dpi: f32) {
    render_layers(c, p, region, dpi, PAGE_LAYER_ALL, None, -1, None, None, true)
}
/// page_render, also copying region onto `under` (a canvas of the page's size, as c is) as it stood just before stroke
/// `at` was drawn: the paper and the shown strokes before it. At a layer's marker that is the layer's floor, what its
/// erasing restores toward (the editor's canvas under the active layer, drawn in the same pass as the page). `at` past
/// the last stroke copies the whole drawing.
pub fn page_render_capture(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, at: usize, under: &mut Canvas) {
    let mut caps = [Capture { at, to: CaptureTo::Canvas(under) }];
    let _ = page_render_span(c, p, region, dpi, SpanOpts { captures: &mut caps, ..Default::default() });
}
/// page_render over the pixels of region in the tiles mask marks (a mask of the canvas's size): each as
/// page_render draws it, every other pixel left as it was. A pixel is its paper and the dabs over it,
/// one after another, so taking strokes off a page changes it only under their dabs: drawn again over
/// their boxes, in the tiles they drew into (stroke_mark_tiles), a canvas of the page with them becomes
/// the page without them. The stroke eraser on a dense page so draws a band of tiles, not the box of a
/// stroke across it.
pub fn page_render_tiles(c: &mut Canvas, p: &Page, region: Rect, mask: &Rc<TileMask>, dpi: f32) {
    let region = rect_intersect(region, tile_mask_bounds(mask));
    if mask.w != c.w || mask.h != c.h {
        page_render(c, p, region, dpi); // (not this canvas's: all of it)
        return;
    }
    render_layers(c, p, region, dpi, PAGE_LAYER_ALL, None, -1, None, Some(mask), false)
}
/// page_render as compaction draws a region (render_layers with the page's strokes in pieces, each piece from its
/// own brush): the same pixels, for the tests to say so.
#[doc(hidden)]
pub fn page_render_in_pieces(c: &mut Canvas, p: &Page, region: Rect, dpi: f32) {
    let mut ps = piece_cache_new(dpi, COMPACT_PIECE_MM);
    render_layers(c, p, region, dpi, PAGE_LAYER_ALL, None, -1, Some(&mut ps), None, false);
}
/// Marks in m the tiles stroke s draws into, as a dry run of its brush measures its dabs.
pub fn stroke_mark_tiles(m: &mut TileMask, s: &Stroke, dpi: f32) {
    if (s.tool.0 as u32) >= TOOL_COUNT as u32 {
        return; // (never drawn)
    }
    let mut none = Canvas { px: Vec::new(), w: m.w, h: m.h, stride: m.w, clip: Rect { x: 0, y: 0, w: m.w, h: m.h } };
    let mut b = BrushState::default();
    stroke_brush_begin(&mut b, s, dpi, None, 0, 0, 0);
    b.dry = true;
    for q in &s.pts {
        let r = brush_add(&mut b, &mut none, q);
        tile_mask_mark(m, r);
    }
}
/// The page's paper alone over region, as page_render draws it: an image paper from its notebook's
/// picture (bgimage.c), any other kind by paper_render (which draws an image paper blank). Wherever
/// a page's paper is needed apart from its ink (what an erase stroke restores toward, drawn live),
/// take it from here.
pub fn page_paper_render(c: &mut Canvas, p: &Page, region: Rect, dpi: f32) {
    if paper_is_image(p.paper) {
        bgimage_render(c, p.nb.as_str(), p.paper, region);
    } else {
        paper_render(c, p.paper, region, dpi);
    }
}

// Whether stroke i is drawn: it is not `left_out`, nor marked in skip (None = none marked).
fn drawn(skip: Option<&[bool]>, left_out: i32, i: usize) -> bool {
    i as i32 != left_out && !skip.is_some_and(|s| s[i])
}

// A stroke in pieces (compaction): runs of its points, each with the brush as it stands before the
// run and the rect its dabs can draw into, measured by a dry run of the brush. A region drawn from
// the pieces that reach into it, each from its own brush, gets exactly what a replay from the first
// point gives it: the brush's course does not depend on the canvas, and the other pieces draw
// nothing there.
struct Piece {
    /// points first..end-1
    first: i32,
    end: i32,
    /// on the page (empty: they draw nothing)
    box_: Rect,
    /// before point `first`
    b: BrushState,
}

/// Strokes in pieces (Piece), each stroke cut the first time it is drawn so and kept, from one drawing to the next:
/// compaction's 16 mm pieces, or the editor's of another span, drawn by page_render_span. A stroke is found by its
/// address (stroke_id), which a stroke freed leaves to the next one made, so each stroke's pieces are kept with what
/// tells it apart (PieceKey) and are cut again when the stroke at that address is another: pieces drawn for the wrong
/// stroke would draw the wrong pixels, silently.
pub struct PieceCache {
    /// the density its pieces were measured at (a drawing at another draws whole)
    dpi: f32,
    /// a piece ends at the first point that takes its rect past this many px either way
    span: f32,
    map: std::collections::HashMap<usize, PieceEntry>,
    /// the memory its pieces take, near enough (piece_cache_bytes)
    bytes: usize,
}
struct PieceEntry {
    key: PieceKey,
    pieces: Vec<Piece>,
}
// What tells a stroke apart from the next one made at its address: its tool, seed, flags, points and box, its
// parameters, and three of its points (a selection turned half a turn about its middle keeps its box).
#[derive(Clone, Copy, PartialEq, Eq)]
struct PieceKey {
    tool: i32,
    seed: u32,
    ext: [u8; 3],
    n: usize,
    bbox: Rect,
    params: u64,
    pts: u64,
}
fn piece_key(s: &Stroke) -> PieceKey {
    let mix = |h: u64, v: u32| (h ^ v as u64).wrapping_mul(0x100_0000_01b3);
    let params = (0..ToolParams::COUNT).fold(0xcbf2_9ce4_8422_2325u64, |h, k| mix(h, s.params.get(k).to_bits()));
    let n = s.pts.len();
    let pts = [0, n / 2, n.saturating_sub(1)].iter().filter(|&&k| k < n).fold(0xcbf2_9ce4_8422_2325u64, |h, &k| {
        let q = &s.pts[k];
        [q.x.to_bits(), q.y.to_bits(), q.pressure.to_bits(), q.tilt_x.to_bits(), q.tilt_y.to_bits(), q.t_ms].iter().fold(h, |h, &v| mix(h, v))
    });
    PieceKey { tool: s.tool.0, seed: s.seed, ext: s.ext, n, bbox: s.bbox, params, pts }
}
// The memory one entry of pieces takes, near enough: the entry, the map's share, the pieces.
fn piece_entry_bytes(pieces: &[Piece]) -> usize {
    std::mem::size_of::<(usize, PieceEntry)>() + 8 + std::mem::size_of_val(pieces)
}

/// A cache of no pieces for drawings at `dpi`, a piece ending at the first point that takes its rect past `span_mm`
/// either way (compaction cuts at 16 mm: fewer pieces, more drawn of each).
pub fn piece_cache_new(dpi: f32, span_mm: f32) -> PieceCache {
    PieceCache { dpi, span: mm_to_px(span_mm, dpi), map: std::collections::HashMap::new(), bytes: 0 }
}
/// The memory the cache's pieces take, near enough.
pub fn piece_cache_bytes(ps: &PieceCache) -> usize {
    ps.bytes
}
/// Forgets stroke s's pieces (it changed, or is gone; a stroke at its address is told apart anyway, PieceKey).
pub fn piece_cache_forget(ps: &mut PieceCache, s: &Stroke) {
    if let Some(e) = ps.map.remove(&stroke_id(s)) {
        ps.bytes -= piece_entry_bytes(&e.pieces);
    }
}
/// Forgets the pieces of every stroke not on p as it is now (and of a stroke at an address that is another's now).
pub fn piece_cache_prune(ps: &mut PieceCache, p: &Page) {
    let on: std::collections::HashMap<usize, &Stroke> = p.strokes.iter().map(|s| (stroke_id(s), &**s)).collect();
    let mut freed = 0;
    ps.map.retain(|k, e| {
        let keep = on.get(k).is_some_and(|s| piece_key(s) == e.key);
        if !keep {
            freed += piece_entry_bytes(&e.pieces);
        }
        keep
    });
    ps.bytes -= freed;
}
/// Forgets every piece.
pub fn piece_cache_clear(ps: &mut PieceCache) {
    ps.map.clear();
    ps.bytes = 0;
}

// ---- floors: scoped erase strokes (docs/FORMAT.md, Scoped erase strokes and floor markers) ----
//
// An erase stroke restores toward the paper. One whose layer byte (ext[1]) is g, after the first floor
// marker of layer g, restores instead toward that layer's floor: the canvas as drawn just before the
// marker. Over paper the floor is the paper, so it draws what an ordinary one draws; over earlier ink it
// takes away only the ink drawn after the floor. The lasso writes them (lasso.rs) so that a moved or
// pasted group's erasing never lightens the ink under it. No page any version before 2.0.0-beta.2 wrote
// has one (no version wrote ext[1] != 0), and render_layers draws a page with no marker exactly as before.

/// Where a floor marker's one point is: off every page (at most 1986 x 2648) and inside every reader's
/// -10000..30000 clamp, so it draws nothing in any version.
pub const FLOOR_MARK_AT: f32 = -8192.0;
/// Pasting or moving allocates a layer 1 to 255; 0 is the page.
pub const FLOOR_LAYERS: usize = 256;

/// Whether s is a floor marker: an erase stroke of one point at x <= -5000 and y <= -5000 (its layer
/// byte names the layer; with 0 it is a dead stroke, as a 1.0.0-beta re-save leaves it).
pub fn is_floor_marker(s: &Stroke) -> bool {
    s.tool == TOOL_ERASER && s.pts.len() == 1 && s.pts[0].x <= -5000.0 && s.pts[0].y <= -5000.0
}
/// A stroke's layer byte (ext[1]): on an erase stroke 0 = the page, 1 to 255 = scoped to that layer's
/// floor; on ink always 0.
#[inline]
pub fn stroke_layer(s: &Stroke) -> u8 {
    s.ext[1]
}
/// A floor marker of layer g: the precise eraser's default parameters, seed 0 (the round tip), one point
/// at (FLOOR_MARK_AT, FLOOR_MARK_AT), pressure, tilt and time 0.
pub fn floor_marker_new(g: u8) -> Box<Stroke> {
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_ERASER, &mut prm);
    let mut s = stroke_new(TOOL_ERASER, &prm, 0);
    s.ext[1] = g;
    stroke_append(&mut s, &PenSample { x: FLOOR_MARK_AT, y: FLOOR_MARK_AT, ..Default::default() }, 300.0);
    s
}
/// Each layer's floor: the index of its first marker, or -1.
pub struct FloorTable {
    pub at: [i32; FLOOR_LAYERS],
}
/// The page's floors, or None for a page with no marker of a layer other than 0 (every page the lasso
/// never touched: it renders exactly as before). One byte test per stroke.
pub fn page_floors(p: &Page) -> Option<Box<FloorTable>> {
    let mut t: Option<Box<FloorTable>> = None;
    for (i, s) in p.strokes.iter().enumerate() {
        if s.ext[1] != 0 && is_floor_marker(s) {
            let t = t.get_or_insert_with(|| Box::new(FloorTable { at: [-1; FLOOR_LAYERS] }));
            let g = s.ext[1] as usize;
            if t.at[g] < 0 {
                t.at[g] = i as i32; // (a later duplicate is ignored)
            }
        }
    }
    t
}
/// Whether the page has floors (page_floors would give some).
pub fn page_layered(p: &Page) -> bool {
    p.strokes.iter().any(|s| s.ext[1] != 0 && is_floor_marker(s))
}
/// The layer whose floor stroke i restores toward, or 0: the paper (ink, ordinary erase strokes, markers,
/// and a scoped stroke with no marker of its layer before it).
pub fn floor_of(p: &Page, f: Option<&FloorTable>, i: usize) -> u8 {
    let Some(f) = f else { return 0 };
    let s = &p.strokes[i];
    if s.ext[1] == 0 || !stroke_is_erase(s) || is_floor_marker(s) {
        return 0;
    }
    let m = f.at[s.ext[1] as usize];
    if m >= 0 && (m as usize) < i {
        s.ext[1]
    } else {
        0
    }
}

// ---- user layers (docs/FORMAT.md, User layers; issue #408) ----
//
// A user layer is a run of the page's stroke order, the runs stored bottom-up, so drawing the strokes in their order (as
// every version does) draws the layers in theirs. The bottom layer is the strokes before the first layer marker and has no
// marker of its own: a page of one layer is the page every version writes. Each layer above it opens with a layer marker,
// a floor marker (above) with LAYER_FLAG in ext[2]. Erasing in a layer is the floor rule: a precise eraser stroke of the
// layer names its marker's floor in ext[1], so it restores toward the layers below as drawn and never past them; in the
// bottom layer it names 0, the paper. Ink keeps ext[1] = 0, and so does white ink (the owner, 2026-12-07: white is a
// colour the user chose, so it paints the paper over every layer below it, as older versions draw it too). Which layers
// are hidden, and their names, are the page's `layr` chunk (Page.layers), keyed by those floors. Nothing here runs on a page with no layer marker and no `layr` chunk: such a page
// draws, and is written, exactly as before.

/// ext[2] bit 4 on a floor marker: the marker opens a user layer. A lasso group's markers keep it 0, and no reader before
/// 2.4 looks at it (page_floors reads ext[1], stroke_tip ext[2]'s low 4 bits).
pub const LAYER_FLAG: u8 = 0x10;
/// ext[2] bit 5 on a layer marker: the landing marker, which a writer puts last while the top layer is hidden, so that
/// what a version before layers appends after it is a layer of its own, shown (store.rs reads it and writes it).
pub const LANDING_FLAG: u8 = 0x20;
/// The most layers the editor gives a page (the owner, 2026-12-07). With them, at least FLOOR_LAYERS - 1 - (LAYERS_MAX
/// - 1) = 240 floors stay for the lasso's groups (239 while a landing marker takes one). A page with more (another
/// version's) is drawn with all of them, and its drawing takes the memory of one layer's (render_from's rooms in turn).
pub const LAYERS_MAX: usize = 16;
/// A `layr` entry's flags: the layer is hidden.
pub const LAYER_HIDDEN: u8 = 1;
/// The longest name a `layr` entry holds, in bytes of UTF-8.
pub const LAYER_NAME_MAX: usize = 48;
/// The user layers' chunk: lowercase, so every version from 1.1.0-beta.1 carries it unread (docs/FORMAT.md, Chunks).
pub const LAYR_TAG: &[u8; 4] = b"layr";
/// The version of `layr` this version reads and writes.
pub const LAYR_VERSION: u8 = 1;

/// Whether s is a precise eraser stroke: an erase stroke with the round tip (texture byte 0; Erase strokes), not a floor
/// marker. In a user layer above the bottom one it takes the layer's floor (ext[1] = g); white ink (any other texture
/// byte) keeps ext[1] = 0 and paints the paper over the layers below.
pub fn stroke_is_precise_erase(s: &Stroke) -> bool {
    stroke_is_erase(s) && s.seed >> 24 == 0 && !is_floor_marker(s)
}

/// The marker of a user layer on floor g (1 to 255, one no stroke of the page uses and no undo or redo could bring
/// back): floor_marker_new(g) with LAYER_FLAG.
pub fn layer_marker_new(g: u8) -> Box<Stroke> {
    let mut s = floor_marker_new(g);
    s.ext[2] |= LAYER_FLAG;
    s
}
/// Whether s is a layer marker: a floor marker of a floor 1 to 255 with LAYER_FLAG (whether it opens a layer is
/// page_stack's: only the first marker of its floor does).
pub fn is_layer_marker(s: &Stroke) -> bool {
    s.ext[1] != 0 && (s.ext[2] & LAYER_FLAG) != 0 && is_floor_marker(s)
}

/// One user layer of a page (page_stack): strokes start..end, its marker first (none for the bottom layer, g 0).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerRun {
    /// the floor of its marker; 0 the bottom layer
    pub g: u8,
    pub start: usize,
    pub end: usize,
    /// its `layr` entry says so (never on a page whose `layr` this version cannot read)
    pub hidden: bool,
    /// its `layr` entry's opacity, 255 (opaque) without one: how it is to be drawn over its floor (layer_opacity_blend;
    /// this version draws every layer opaque)
    pub opacity: u8,
    /// its `layr` entry's name, or empty
    pub name: String,
}

// The page's layers as (floor, start, end), bottom-up. A layer marker opens one only as the first marker of its floor: a
// later marker of the same floor changes no floor (page_floors), so neither does it start a layer.
fn layer_runs(p: &Page) -> Vec<(u8, usize, usize)> {
    let mut v: Vec<(u8, usize, usize)> = vec![(0, 0, p.strokes.len())];
    let mut seen = [false; FLOOR_LAYERS];
    for (i, s) in p.strokes.iter().enumerate() {
        if s.ext[1] == 0 || !is_floor_marker(s) {
            continue;
        }
        let g = s.ext[1] as usize;
        if !seen[g] && (s.ext[2] & LAYER_FLAG) != 0 {
            if let Some(last) = v.last_mut() {
                last.2 = i;
            }
            v.push((g as u8, i, p.strokes.len()));
        }
        seen[g] = true;
    }
    v
}

/// The `layr` entry of floor g (the first, when the chunk names a floor twice), or None: none, or a chunk this version
/// cannot read.
pub fn page_layer_entry(p: &Page, g: u8) -> Option<&LayerEntry> {
    let t = p.layers.as_deref()?;
    if t.unread.is_some() {
        return None;
    }
    t.entries.iter().find(|e| e.g == g)
}

/// The page's user layers, bottom-up: always the bottom layer (floor 0, from stroke 0), then one for each layer marker
/// that opens one, each running to the next or to the page's end, with what its `layr` entry says.
pub fn page_stack(p: &Page) -> Vec<LayerRun> {
    let mut v = Vec::new();
    page_stack_into(p, &mut v);
    v
}

/// page_stack into `out`, its runs and their names' strings used again: after the first time it takes no memory for a
/// page of no more layers, nor names no longer than before. The editor takes the stack again after every change to the
/// strokes, which moves the layers' places.
pub fn page_stack_into(p: &Page, out: &mut Vec<LayerRun>) {
    let n = p.strokes.len();
    let mut k = 0usize;
    let mut open = |out: &mut Vec<LayerRun>, g: u8, start: usize| {
        let e = page_layer_entry(p, g);
        let (hidden, opacity) = (e.is_some_and(|e| e.flags & LAYER_HIDDEN != 0), e.map_or(255, |e| e.opacity));
        if k < out.len() {
            let r = &mut out[k];
            (r.g, r.start, r.end, r.hidden, r.opacity) = (g, start, n, hidden, opacity);
            r.name.clear();
            r.name.push_str(e.map_or("", |e| e.name.as_str()));
        } else {
            out.push(LayerRun { g, start, end: n, hidden, opacity, name: e.map_or_else(String::new, |e| e.name.clone()) });
        }
        if k > 0 {
            out[k - 1].end = start;
        }
        k += 1;
    };
    open(out, 0, 0);
    let mut seen = [false; FLOOR_LAYERS];
    for (i, s) in p.strokes.iter().enumerate() {
        if s.ext[1] == 0 || !is_floor_marker(s) {
            continue;
        }
        let g = s.ext[1] as usize;
        if !seen[g] && (s.ext[2] & LAYER_FLAG) != 0 {
            open(out, g as u8, i);
        }
        seen[g] = true;
    }
    out.truncate(k);
}

/// page_insertion_point from a stack taken since the strokes last changed (page_stack_into): the end of the layer of floor
/// `active`, or the top layer's end (the page's end) for a floor that opens no layer.
pub fn layer_stack_insertion_point(stack: &[LayerRun], active: u8) -> usize {
    stack.iter().find(|r| r.g == active).or(stack.last()).map_or(0, |r| r.end)
}

/// The 8 x 8 ordered dither fixed to the page that opacity uses (docs/FORMAT.md, User layers): entry y * 8 + x for page
/// pixel (x mod 8, y mod 8). The Shader's (issue #400), so the page has one screen.
const OPACITY_DITHER: [u8; 64] = [
    0, 32, 8, 40, 2, 34, 10, 42, 48, 16, 56, 24, 50, 18, 58, 26, 12, 44, 4, 36, 14, 46, 6, 38, 60, 28, 52, 20, 62, 30, 54, 22, 3, 35, 11, 43, 1, 33,
    9, 41, 51, 19, 59, 27, 49, 17, 57, 25, 15, 47, 7, 39, 13, 45, 5, 37, 63, 31, 55, 23, 61, 29, 53, 21,
];

/// A pixel of a layer drawn at `opacity` (docs/FORMAT.md, User layers; fixed before any version writes another opacity
/// than 255, and not drawn yet): `floor` the pixel at the layer's marker, `after` as the layer's strokes leave it, (x, y)
/// its place on the page. The opacity is one of 17 levels, k / 16, the level below it or the one above by the dither in
/// proportion, and the pixel goes that share of the way from floor to after. So a pixel the layer leaves as it was stays
/// as it was (a layer changes only the pixels its strokes reach, and drawing it again in tiles stays exact), 255 is the
/// layer as drawn and 0 none of it, and every picture of the page has the same pixels.
pub fn layer_opacity_blend(floor: u8, after: u8, opacity: u8, x: i32, y: i32) -> u8 {
    let l16 = opacity as u32 * 16;
    let (lo, rem) = (l16 / 255, l16 % 255);
    let b = OPACITY_DITHER[((y & 7) * 8 + (x & 7)) as usize] as u32;
    let k = if rem * 128 > (2 * b + 1) * 255 { lo + 1 } else { lo };
    ((floor as u32 * (16 - k) + after as u32 * k + 8) / 16) as u8
}

/// Where a stroke drawn in the layer of floor `active` (0 the bottom layer) goes: the index of the next layer's marker,
/// or the page's end for the top layer (and for a floor that opens no layer).
pub fn page_insertion_point(p: &Page, active: u8) -> usize {
    layer_runs(p).into_iter().find(|&(g, _, _)| g == active).map_or(p.strokes.len(), |(_, _, end)| end)
}

/// Whether the page's `layr` chunk is one this version cannot read: then its layers are drawn and unnamed, and hiding,
/// showing and naming them is refused (page_layer_set_hidden and page_layer_set_name say false), as are the changes that
/// would move its keys (page_layers_give_bottom_marker, page_layers_drop_first_marker). Its bytes are written back as read.
pub fn page_layers_locked(p: &Page) -> bool {
    p.layers.as_deref().is_some_and(|t| t.unread.is_some())
}

// The entry of floor g to change, made when there is none (a new chunk, and a new entry, as the first change needs them).
fn layer_entry_mut(p: &mut Page, g: u8) -> &mut LayerEntry {
    let t = p.layers.get_or_insert_with(Default::default);
    let k = match t.entries.iter().position(|e| e.g == g) {
        Some(k) => k,
        None => {
            t.entries.push(LayerEntry { g, flags: 0, opacity: 255, name: String::new() });
            t.entries.len() - 1
        }
    };
    &mut t.entries[k]
}

/// Hides or shows the layer of floor g (0 the bottom layer) in the page's `layr` chunk, written at the next save (and
/// left out of it once no layer is hidden or named). Not an undo step here: the caller drops the history's kept tiles
/// (history_trim_patches), as the picture changes between steps. False, changing nothing, on a read-only page and on
/// one whose chunk this version cannot read (page_layers_locked).
pub fn page_layer_set_hidden(p: &mut Page, g: u8, hidden: bool) -> bool {
    if p.readonly || page_layers_locked(p) {
        return false;
    }
    let e = layer_entry_mut(p, g);
    e.flags = if hidden { e.flags | LAYER_HIDDEN } else { e.flags & !LAYER_HIDDEN };
    true
}

/// Names the layer of floor g (empty: no name). False, changing nothing, for a name longer than LAYER_NAME_MAX bytes, on
/// a read-only page and on one whose chunk this version cannot read.
pub fn page_layer_set_name(p: &mut Page, g: u8, name: &str) -> bool {
    if p.readonly || page_layers_locked(p) || name.len() > LAYER_NAME_MAX {
        return false;
    }
    layer_entry_mut(p, g).name = name.to_string();
    true
}

/// Tells the page which floors' markers its undo history holds (history_layers_in_use's `used`): a `layr` entry of one
/// of them is written even while its marker is off the page, so that undoing a layer's deletion brings back its eye and
/// its name. Without it, an entry whose floor opens no layer is left out at the next write.
pub fn page_layers_hold(p: &mut Page, used: &[bool; FLOOR_LAYERS]) {
    if let Some(t) = p.layers.as_deref_mut() {
        t.held = [0; 4];
        for (g, &u) in used.iter().enumerate() {
            if u {
                t.held[g / 64] |= 1 << (g % 64);
            }
        }
    }
}
/// Whether t holds floor g's entry (page_layers_hold).
pub fn layer_table_holds(t: &LayerTable, g: u8) -> bool {
    t.held[g as usize / 64] & (1 << (g as usize % 64)) != 0
}

/// Merges the layer of floor g into the layer below: its marker loses LAYER_FLAG (and LANDING_FLAG) and stays a floor
/// marker, so the layer's erase strokes restore toward the same floor and the page draws the same pixels while the two
/// layers were both shown (or both hidden). Its `layr` entry is left out at the next write unless the history holds the
/// marker's flagged twin. False when no layer of floor g is on the page (the bottom layer has nothing to merge into).
pub fn page_layer_merge_down(p: &mut Page, g: u8) -> bool {
    let Some((_, start, _)) = layer_runs(p).into_iter().find(|&(f, _, _)| f == g && f != 0) else { return false };
    p.strokes[start].ext[2] &= !(LAYER_FLAG | LANDING_FLAG);
    true
}

/// The bottom layer made an ordinary layer, before it moves up the stack: a layer marker of floor g (a free one, as
/// layer_marker_new needs) put first, and the bottom layer's precise eraser strokes that restored toward the paper
/// (ext[1] = 0) scoped to it, so that they never reach the layers it moves above. Its white ink stays as it is: it paints
/// the paper over whatever is below it, there as here. The floor at the page's start is the paper, so the page draws the same pixels (test_layers.rs); the
/// bottom layer is then empty, and its `layr` entry becomes floor g's. False, changing nothing, for floor 0 and on a page
/// whose chunk this version cannot read.
pub fn page_layers_give_bottom_marker(p: &mut Page, g: u8) -> bool {
    if g == 0 || page_layers_locked(p) {
        return false;
    }
    let end = layer_runs(p)[0].2;
    for s in p.strokes[..end].iter_mut() {
        if stroke_is_precise_erase(s) && s.ext[1] == 0 {
            s.ext[1] = g;
        }
    }
    page_insert(p, 0, layer_marker_new(g));
    if let Some(t) = p.layers.as_deref_mut() {
        t.entries.retain(|e| e.g != g);
        for e in t.entries.iter_mut().filter(|e| e.g == 0) {
            e.g = g;
        }
    }
    true
}

/// A layer marker that a move left first taken out (the layer above an empty bottom layer becomes the bottom layer): its
/// layer's erase strokes of its floor restore toward the paper again (ext[1] = 0), as the floor at the page's start was
/// the paper, so the page draws the same pixels and the floor is free again. Its `layr` entry becomes the bottom layer's (the empty bottom layer's is
/// dropped). False, changing nothing, when the first stroke opens no layer, and on a page whose chunk this version
/// cannot read.
pub fn page_layers_drop_first_marker(p: &mut Page) -> bool {
    let runs = layer_runs(p);
    if runs.len() < 2 || runs[1].1 != 0 || page_layers_locked(p) {
        return false;
    }
    let (g, _, end) = runs[1];
    drop(page_remove(p, 0));
    for s in p.strokes[..end - 1].iter_mut() {
        if stroke_is_erase(s) && !is_floor_marker(s) && s.ext[1] == g {
            s.ext[1] = 0;
        }
    }
    if let Some(t) = p.layers.as_deref_mut() {
        t.entries.retain(|e| e.g != 0);
        for e in t.entries.iter_mut().filter(|e| e.g == g) {
            e.g = 0;
        }
    }
    true
}

/// Whether drawings leave out the user layers a page's `layr` chunk says are hidden. Off until the editor's layer controls
/// ship (#408's L1 turns it on, with the editor's ink going into the top shown layer): until then every layer draws, as a
/// version before user layers draws it (the owner, 2026-12-07: hidden layers show in older versions), so no stroke of a
/// page, however its `layr` chunk came to say so, is out of sight. The flag is still read, reported by page_stack and
/// written back as it was, and the landing marker is still written while the top layer is hidden (store.rs), so what a
/// version before layers adds after it stays shown once layers hide.
pub const LAYERS_HIDE: bool = false;
thread_local! {
    static LAYERS_HIDE_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(LAYERS_HIDE) };
}
/// Whether this thread's drawings leave hidden layers out: LAYERS_HIDE, unless a test said otherwise
/// (layers_hide_for_tests).
pub fn layers_hide() -> bool {
    LAYERS_HIDE_HERE.with(|h| h.get())
}
/// Tests only: hidden layers left out (true) or drawn (false) by this thread's drawings, whatever LAYERS_HIDE says, so
/// the drawings that leave them out are tested before they ship.
#[doc(hidden)]
pub fn layers_hide_for_tests(on: bool) {
    LAYERS_HIDE_HERE.with(|h| h.set(on));
}

// The strokes render_from leaves out: those marked in skip, and those of hidden layers while layers_hide(). None when that
// is skip itself (no layer hidden: every page without a `layr` chunk saying so; or hidden layers drawn), so such a page
// pays nothing more. A hidden layer's marker is left out too, which changes nothing (it draws nothing, and its floor is
// still taken at it: render_from).
fn skip_hidden(p: &Page, skip: Option<&[bool]>) -> Option<Vec<bool>> {
    if !layers_hide() {
        return None;
    }
    let t = p.layers.as_deref()?;
    if t.unread.is_some() || !t.entries.iter().any(|e| e.flags & LAYER_HIDDEN != 0) {
        return None;
    }
    let hidden: Vec<(usize, usize)> = page_stack(p).into_iter().filter(|r| r.hidden).map(|r| (r.start, r.end)).collect();
    if hidden.is_empty() {
        return None;
    }
    let mut v = match skip {
        Some(s) => s.to_vec(),
        None => vec![false; p.strokes.len()],
    };
    for (a, b) in hidden {
        v[a..b].fill(true);
    }
    Some(v)
}

// page_render_layers, leaving out the strokes marked in skip and stroke left_out, drawing each stroke
// from its pieces if ps is given (compaction), and only the tiles of r that mask marks if it is given
// (page_render_tiles); hidden user layers too when hidden_too (compaction).
fn render_layers(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, layers: i32, skip: Option<&[bool]>, left_out: i32, ps: Option<&mut PieceCache>, mask: Option<&Rc<TileMask>>, hidden_too: bool) {
    let mut o = SpanOpts { layers, skip, left_out, pieces: ps, mask, every_layer: hidden_too, ..Default::default() };
    let _ = render_from(c, p, region, dpi, &mut o);
}

/// What page_render_span draws: by default (SpanOpts::default()) the whole page, as page_render does.
pub struct SpanOpts<'a, 'c> {
    /// The first stroke drawn. c already holds the page as drawn up to it over the region (its paper and strokes
    /// 0..first, the hidden layers left out); 0 draws the paper first.
    pub first: usize,
    /// One past the last stroke drawn (past the page's end: to its end). So 0..end draws the page without the strokes
    /// from `end` on: the canvas under a layer's insertion point, without the layers above it.
    pub end: usize,
    /// Only the pixels of the tiles it marks (a sealed mask of the canvas's size), each as a whole drawing gives it,
    /// every other pixel left as it was; with first > 0 too. A mask of another size is not this canvas's: all of it.
    pub mask: Option<&'a Rc<TileMask>>,
    /// Where the erase strokes that restore toward the paper (white ink, an eraser with no floor) take it from when
    /// first > 0: the page's paper at page size, with its row stride (None: white). From 0 the paper drawn here is.
    pub paper: Option<(&'a Rc<Vec<u8>>, i32)>,
    /// Draw each stroke from its pieces (PieceCache, cut once and kept): the same pixels, a stroke's pieces that do not
    /// reach the region not drawn at all.
    pub pieces: Option<&'a mut PieceCache>,
    /// Copies of the canvas as it stands just before stroke `at` (clamped to first..=end) is drawn, over the region
    /// (with a mask, its marked tiles only), taken in the same pass.
    pub captures: &'a mut [Capture<'c>],
    /// Strokes left out besides the hidden layers' (None: none).
    pub skip: Option<&'a [bool]>,
    /// One more stroke left out (-1: none).
    pub left_out: i32,
    /// PAGE_LAYER_ALL, or the paper or the ink alone (page_render_layers).
    pub layers: i32,
    /// Draw the hidden layers too, as compaction judges a page (every layer shown).
    pub every_layer: bool,
}
impl Default for SpanOpts<'_, '_> {
    fn default() -> Self {
        SpanOpts { first: 0, end: usize::MAX, mask: None, paper: None, pieces: None, captures: &mut [], skip: None, left_out: -1, layers: PAGE_LAYER_ALL, every_layer: false }
    }
}
/// A copy page_render_span takes of its canvas as it stands just before stroke `at`.
pub struct Capture<'c> {
    pub at: usize,
    pub to: CaptureTo<'c>,
}
/// Where a Capture goes.
pub enum CaptureTo<'c> {
    /// a canvas of the page's size
    Canvas(&'c mut Canvas),
    /// a buffer of the page's size with its row stride, as an erase stroke's target takes it (unshared while it is
    /// captured into, or it is copied first: Rc::make_mut)
    Buf(&'c mut Rc<Vec<u8>>, i32),
    /// tiles, each taken as it is first captured into (TileStore)
    Tiles(&'c mut TileStore),
}
/// page_render_span drew nothing: a scoped erase stroke from `first` on restores toward a floor taken before `first`,
/// which only a drawing from an earlier stroke knows. Draw from there (or from 0) instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

/// Draws strokes o.first..o.end of p over region onto c (a canvas of the page's size), as one drawing of the whole page
/// draws them, with what SpanOpts asks: only the tiles of a mask, from the pieces kept of each stroke, copies of the canvas
/// at strokes on the way, strokes left out. Hidden layers are left out unless o.every_layer. The editor's pass for the
/// layers: the canvas under the active layer's insertion point (0..end), the layers above it drawn again over the tiles
/// a stroke changed (first..), the active layer's floor captured on the way. Every pixel is the page's, as page_render
/// draws it, over the region (and the mask): a drawing goes from each pixel's paper through every dab over it, and each
/// dab reads only its own pixel (the pointwise contract, which test_layers checks for every tool and tip).
pub fn page_render_span(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, mut o: SpanOpts) -> Result<(), Refused> {
    let mut region = region;
    if let Some(m) = o.mask {
        if (m.w, m.h) != (c.w, c.h) {
            o.mask = None;
        } else {
            region = rect_intersect(region, tile_mask_bounds(m));
        }
    }
    render_from(c, p, region, dpi, &mut o)
}

/// Draws strokes `first..` of p over region onto c, a canvas of the page that already holds it as drawn up
/// to them (its paper and strokes 0..first): what a paste or a move appended, without drawing the page
/// again. Erase strokes that restore toward the paper take it from `paper` (the page's paper at page size,
/// with its row stride; None: white). False, drawing nothing, when a scoped erase stroke from `first` on
/// has its floor before `first` (only a whole drawing knows that floor): draw the region again instead.
pub fn page_render_from(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, first: usize, paper: Option<(&Rc<Vec<u8>>, i32)>) -> bool {
    page_render_span(c, p, region, dpi, SpanOpts { first, paper, ..Default::default() }).is_ok()
}

/// page_render_from starting from a floor: region of `under` (a canvas of the page as drawn up to stroke `at`, which
/// page_render_capture gives at a layer's marker) copied onto c, then strokes `at..` drawn over it. So the editor draws
/// again only the active layer and the layers above it, and gets the pixels of a whole drawing. False as
/// page_render_from says (after the copy): draw the region whole instead.
pub fn page_render_from_floor(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, under: &Canvas, at: usize, paper: Option<(&Rc<Vec<u8>>, i32)>) -> bool {
    let r = rect_intersect(region, c.clip);
    canvas_blit(c, under, r, r.x, r.y);
    page_render_from(c, p, r, dpi, at, paper)
}

thread_local! {
    static ROOM_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// The most bytes the last drawing on this thread took at once for its copies (render_from's rooms: the paper under the
/// erase strokes that restore toward it, and the floors), for the tests and the benchmarks to see that a page of many
/// user layers takes no more than a page of one, and no page more than two canvases (test_layers.rs).
#[doc(hidden)]
pub fn page_render_room_bytes() -> usize {
    ROOM_BYTES.with(|b| b.get())
}

// The bytes of a copy of rect q.
fn rect_bytes(q: Rect) -> usize {
    q.w.max(0) as usize * q.h.max(0) as usize
}

// Copies r of c (with a mask, its marked tiles only: the rest of c's pixels there are not this drawing's) to `to`.
fn capture_copy(to: &mut CaptureTo, c: &Canvas, r: Rect, mask: Option<&Rc<TileMask>>) {
    let mut put = |q: Rect| match to {
        CaptureTo::Canvas(k) => canvas_blit(k, c, q, q.x, q.y),
        CaptureTo::Buf(buf, stride) => {
            let (px, stride) = (Rc::make_mut(buf), *stride as usize);
            for y in q.y as usize..(q.y + q.h) as usize {
                let (to, from) = (y * stride + q.x as usize, y * c.stride as usize + q.x as usize);
                if let Some(d) = px.get_mut(to..to + q.w as usize) {
                    d.copy_from_slice(&c.px[from..from + q.w as usize]);
                }
            }
        }
        CaptureTo::Tiles(st) => {
            tile_store_put(st, c, q);
        }
    };
    match mask {
        None => put(r),
        Some(m) => tile_mask_runs(m, r).for_each(put),
    }
}

// page_render_span itself (after its mask is checked): render_layers from stroke o.first to o.end, with its captures.
fn render_from(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, o: &mut SpanOpts) -> Result<(), Refused> {
    let saved = c.clip;
    let r = rect_intersect(region, saved);
    if rect_is_empty(r) {
        return Ok(());
    }
    let n = p.strokes.len();
    let end = o.end.min(n);
    let first = o.first.min(end);
    let (layers, left_out, mask, paper) = (o.layers, o.left_out, o.mask, o.paper);
    // Hidden user layers are left out as skip leaves strokes out (None, nothing to do, on a page with no layer hidden).
    let hid = if o.every_layer { None } else { skip_hidden(p, o.skip) };
    let skip = hid.as_deref().or(o.skip);
    // (with a mask, a stroke that draws in none of its tiles there draws nothing)
    let meets = |s: &Stroke| mask.is_none_or(|m| tile_mask_hits(m, rect_intersect(s.bbox, r)));
    // Floors: None on every page with no marker, which then draws exactly as it always has.
    let floors = page_floors(p);
    let fl = floors.as_deref();
    if let Some(f) = fl {
        if first > 0 && (first..end).any(|i| floor_of(p, fl, i) != 0 && (f.at[p.strokes[i].ext[1] as usize] as usize) < first) {
            return Err(Refused);
        }
    }
    // Erase strokes restore the paper under them: with the paper layer, a copy of the paper drawn
    // here, of the part of r their bboxes reach (u); without it, white. (Scoped ones restore toward
    // their floor instead: a copy of the canvas at its marker, of the part of r theirs reach, ug.)
    let mut u = RECT_EMPTY;
    // (the last stroke that restores toward that copy, where it is done with)
    let mut last_u = 0usize;
    if first == 0 && (layers & PAGE_LAYER_PAPER) != 0 && (layers & PAGE_LAYER_INK) != 0 {
        for i in 0..end {
            let q = rect_intersect(p.strokes[i].bbox, r);
            // (a marker reaches into no region: off the page)
            if drawn(skip, left_out, i) && stroke_is_erase(&p.strokes[i]) && meets(&p.strokes[i]) && floor_of(p, fl, i) == 0 && !rect_is_empty(q) {
                u = rect_union(u, q);
                last_u = i;
            }
        }
    }
    let mut ug: Vec<Rect> = Vec::new();
    // (per floor: its snapshot once taken)
    let mut fbuf: Vec<Option<Rc<Vec<u8>>>> = Vec::new();
    // (per floor: the last stroke that restores toward it, where its snapshot is done with)
    let mut last: Vec<usize> = Vec::new();
    if fl.is_some() && (layers & PAGE_LAYER_INK) != 0 {
        ug = vec![RECT_EMPTY; FLOOR_LAYERS];
        last = vec![0; FLOOR_LAYERS];
        for i in first..end {
            let g = floor_of(p, fl, i) as usize;
            let q = rect_intersect(p.strokes[i].bbox, r);
            if g != 0 && drawn(skip, left_out, i) && meets(&p.strokes[i]) && !rect_is_empty(q) {
                ug[g] = rect_union(ug[g], q);
                last[g] = i;
            }
        }
        fbuf = vec![None; FLOOR_LAYERS];
    }
    // The copies take turns in rooms, so that the memory of a drawing follows how many copies it needs at once, not how
    // many floors the page has. A copy is needed from where it is taken to the last stroke that restores toward it: the
    // paper copy from the start, a floor's from its marker. A user layer's floor is done with at the end of its own
    // layer's erasing, before the next layer's marker; so is a floor a merged layer left (its marker a group's now), and
    // most of the lasso's. So the copies go into rooms by those spans (interval packing): each, in the order they are
    // taken, into a room whose copy is done with by then, the smallest that holds it or else the largest (which grows to
    // it), or into a room of its own while every room is busy. A page of 16 layers each erased across the page, or the
    // page they leave merged, takes the bytes of one; white ink above the bottom layer keeps the paper copy to its end,
    // a second room. Past two canvases at once (copies whose spans meet: groups pasted inside one another, each across
    // the page) the region is drawn in halves, each needing less (as when the memory is not there).
    // (start, last, bytes, floor: 0 the paper copy)
    let mut needs: Vec<(usize, usize, usize, usize)> = Vec::new();
    if !rect_is_empty(u) {
        needs.push((0, last_u, rect_bytes(u), 0));
    }
    if let Some(f) = fl.filter(|_| !ug.is_empty()) {
        for g in 1..FLOOR_LAYERS {
            let m = f.at[g];
            if !rect_is_empty(ug[g]) && m >= first as i32 && (m as usize) < end {
                needs.push((m as usize, last[g], rect_bytes(ug[g]), g));
            }
        }
    }
    needs.sort_unstable_by_key(|&(start, _, _, g)| (start, g));
    let mut room_size: Vec<usize> = Vec::new();
    let mut busy_to: Vec<usize> = Vec::new();
    let mut room_of = [usize::MAX; FLOOR_LAYERS];
    for &(start, done, size, g) in &needs {
        let mut pick: Option<usize> = None;
        for k in (0..room_size.len()).filter(|&k| busy_to[k] < start) {
            pick = Some(match pick {
                Some(b) if !((room_size[k] >= size && (room_size[b] < size || room_size[k] < room_size[b])) || (room_size[k] < size && room_size[b] < room_size[k])) => b,
                _ => k,
            });
        }
        let k = pick.unwrap_or_else(|| {
            room_size.push(0);
            busy_to.push(0);
            room_size.len() - 1
        });
        room_size[k] = room_size[k].max(size);
        busy_to[k] = done;
        room_of[g] = k;
    }
    // (the rooms, taken now and filled after the paper is drawn, and at the markers)
    // (one for each room, None for one there was no memory for; no copy at all without room for that)
    let mut rooms: Vec<Option<Vec<u8>>> = Vec::new();
    let mut short = false;
    let mut bytes = 0usize;
    let budget = 2 * rect_bytes(Rect { x: 0, y: 0, w: c.w, h: c.h });
    let splits = r.w > 1 || r.h > 1;
    // (the rooms' bytes summed before any is taken: past the budget the region is drawn in halves, and none is taken here)
    let halve = splits && room_size.iter().fold(0usize, |a, &n| a.saturating_add(n)) > budget;
    if halve {
        // (none taken: the halves below take their own)
    } else if rooms.try_reserve_exact(room_size.len()).is_err() {
        short = true;
        room_of = [usize::MAX; FLOOR_LAYERS];
    } else {
        for &size in &room_size {
            let mut room = Vec::new();
            if !short && room.try_reserve_exact(size).is_ok() {
                bytes += size;
                rooms.push(Some(room));
            } else {
                short = true;
                rooms.push(None);
            }
        }
    }
    // (what this drawing took at once, taken before it is drawn in halves too: test_layers holds it to the budget)
    ROOM_BYTES.with(|b| b.set(bytes));
    if (halve || short || bytes > budget) && splits {
        // The same pixels in two halves, each with smaller copies (the hidden layers already in skip).
        drop(rooms);
        let taken = bytes;
        let mut a = r;
        let mut b = r;
        if r.h >= r.w {
            a.h = r.h / 2;
            b.y += a.h;
            b.h -= a.h;
        } else {
            a.w = r.w / 2;
            b.x += a.w;
            b.w -= a.w;
        }
        let mut half = SpanOpts { first, end, mask, paper, pieces: o.pieces.as_deref_mut(), captures: &mut *o.captures, skip, left_out, layers, every_layer: true };
        let ra = render_from(c, p, a, dpi, &mut half);
        let most = page_render_room_bytes();
        let mut half = SpanOpts { first, end, mask, paper, pieces: o.pieces.as_deref_mut(), captures: &mut *o.captures, skip, left_out, layers, every_layer: true };
        let rb = render_from(c, p, b, dpi, &mut half);
        ROOM_BYTES.with(|x| x.set(x.get().max(most).max(taken)));
        return ra.and(rb);
    }
    if short {
        static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOGGED.load(std::sync::atomic::Ordering::Relaxed) {
            qlog!("page: out of memory, erase strokes restore toward white");
        }
        LOGGED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if first == 0 && (layers & PAGE_LAYER_PAPER) != 0 {
        match mask {
            None => page_paper_render(c, p, r, dpi),
            // Each tile row's runs of marked tiles. (The copy below then holds the paper only there,
            // and the old canvas elsewhere: the masked dabs read it only there.)
            Some(m) => {
                for q in tile_mask_runs(m, r) {
                    page_paper_render(c, p, q, dpi);
                }
            }
        }
    }
    if (layers & PAGE_LAYER_INK) == 0 {
        for cap in o.captures.iter_mut() {
            capture_copy(&mut cap.to, c, r, mask);
        }
        return Ok(());
    }
    // (shared with each erase stroke's brush: the C hands them all the one buffer)
    let mut copy: Option<Rc<Vec<u8>>> = if room_of[0] != usize::MAX { rooms[room_of[0]].take() } else { None }.map(|mut room| {
        for y in 0..u.h {
            let at = ((u.y + y) * c.stride + u.x) as usize;
            room.extend_from_slice(&c.px[at..at + u.w as usize]);
        }
        Rc::new(room)
    });
    // (per room: the copy it holds now, by its floor, 0 the paper copy; and the first stroke past which one of them is
    // done with)
    let mut holds: Vec<Option<usize>> = vec![None; rooms.len()];
    let mut release_at = usize::MAX;
    if copy.is_some() {
        holds[room_of[0]] = Some(0);
        release_at = last_u;
    }
    // (the captures in the order they are taken: before stroke cap_at, one of first..=end)
    let cap_at: Vec<usize> = o.captures.iter().map(|k| k.at.clamp(first, end)).collect();
    let mut order: Vec<usize> = (0..cap_at.len()).collect();
    order.sort_by_key(|&k| cap_at[k]);
    let mut next_cap = 0usize;
    let use_pieces = o.pieces.as_ref().is_some_and(|ps| ps.dpi == dpi);
    let mut b = BrushState::default();
    for i in first..end {
        let s: &Stroke = &p.strokes[i];
        // A room comes back once its copy's last stroke is drawn (the brush lets go of it first). Nothing else holds the
        // copy then; were it held, a room of the same size is taken again (as no memory: toward white).
        if i > release_at {
            release_at = usize::MAX;
            for k in 0..holds.len() {
                let Some(h) = holds[k] else { continue };
                let done = if h == 0 { last_u } else { last[h] };
                if done >= i {
                    release_at = release_at.min(done);
                    continue;
                }
                b.paper = None;
                let snap = if h == 0 { copy.take() } else { fbuf[h].take() };
                rooms[k] = snap.and_then(|snap| match Rc::try_unwrap(snap) {
                    Ok(mut room) => {
                        room.clear();
                        Some(room)
                    }
                    Err(_) => {
                        let mut room = Vec::new();
                        room.try_reserve_exact(room_size[k]).ok().map(|_| room)
                    }
                });
                holds[k] = None;
            }
        }
        while next_cap < order.len() && cap_at[order[next_cap]] == i {
            capture_copy(&mut o.captures[order[next_cap]].to, c, r, mask);
            next_cap += 1;
        }
        // A floor's snapshot is taken at its marker, drawn or not (a hidden layer's marker too: the layers above it
        // restore toward what is shown below them).
        if let Some(f) = fl {
            let g = s.ext[1] as usize;
            if g != 0 && f.at[g] == i as i32 && !fbuf.is_empty() && room_of[g] != usize::MAX {
                let k = room_of[g];
                if let Some(mut room) = rooms[k].take() {
                    let q = ug[g];
                    for y in 0..q.h {
                        let at = ((q.y + y) * c.stride + q.x) as usize;
                        room.extend_from_slice(&c.px[at..at + q.w as usize]);
                    }
                    fbuf[g] = Some(Rc::new(room));
                    holds[k] = Some(g);
                    release_at = release_at.min(last[g]);
                }
            }
        }
        if !drawn(skip, left_out, i) || (s.tool.0 as u32) >= TOOL_COUNT as u32 || !rect_overlaps(s.bbox, r) || !meets(s) {
            continue;
        }
        // What an erase stroke restores toward, and the clip it draws in: its floor's snapshot over ug;
        // from `first` on, the paper given; else the copy over u. An erase stroke stays inside its bbox,
        // which its rect covers where it meets r: clipped to it it draws the same pixels, and it never
        // reads past the copy.
        let g = floor_of(p, fl, i) as usize;
        let (clip, rest, rx, ry, rstride) = if g != 0 {
            let q = ug[g];
            // (None: no memory for it, toward white)
            let buf = fbuf[g].clone();
            (q, buf, q.x, q.y, q.w)
        } else if first > 0 {
            (r, paper.map(|(b, _)| b.clone()), 0, 0, paper.map_or(0, |(_, st)| st))
        } else {
            (if copy.is_some() && stroke_is_erase(s) { u } else { r }, copy.clone(), u.x, u.y, u.w)
        };
        canvas_set_clip(c, clip);
        let pcs: Option<&[Piece]> = if use_pieces { o.pieces.as_deref_mut().and_then(|ps| pieces_of(ps, p, i)) } else { None };
        // The pens are read as it goes (work_pump, common.h): a dense page took 1.2 s on the Kindle.
        // Every 128 points is 3-15 ms there, depending on the tool.
        let Some(pcs) = pcs else {
            // whole (also when there was no memory to cut it)
            stroke_brush_begin(&mut b, s, dpi, rest, rx, ry, rstride);
            b.mask = mask.cloned();
            for k in 0..s.pts.len() {
                brush_add(&mut b, c, &s.pts[k]);
                if (k & 127) == 127 {
                    work_pump();
                }
            }
            work_pump();
            continue;
        };
        let mut next = -1; // the point b stands before
        let mut first_piece = true;
        for pc in pcs {
            if !rect_overlaps(pc.box_, r) {
                continue;
            }
            if pc.first != next {
                // (the pieces of one stroke share its solid or dotted shadow, as the stroke drawn whole has one: a
                // pixel two of them reach is drawn as the whole stroke draws it; and a piece's brush, measured dry, is
                // Solid, in dots or neither by the settings now)
                let shadow = if first_piece { None } else { b.shadow.take() };
                b = pc.b.clone();
                b.shadow = shadow;
                b.solid = stroke_solid(s, b.tip);
                b.dots = stroke_dots(s, b.tip);
                if stroke_is_erase(s) {
                    brush_set_erase(&mut b, rest.clone(), rx, ry, rstride);
                }
                b.mask = mask.cloned();
            }
            first_piece = false;
            for m in pc.first..pc.end {
                brush_add(&mut b, c, &s.pts[m as usize]);
                if ((m - pc.first) & 127) == 127 {
                    work_pump();
                }
            }
            next = pc.end;
        }
        work_pump();
    }
    // (the captures at `end`: the whole span drawn)
    for &k in &order[next_cap..] {
        capture_copy(&mut o.captures[k].to, c, r, mask);
    }
    c.clip = saved;
    Ok(())
}

/// The renderer's own fingerprint: a small fixed page with a stroke of every tool (ink and white) and of every tip
/// variant (since 2.4, issue #375: the tips a turned lasso selection gives, which a version before it draws with
/// its tool's current tip), then every paper this build draws (paper_every_drawing), drawn and hashed once per
/// process. A drawing kept from an
/// earlier render (store_load_page_render) is trusted only under the same fingerprint, so a change to how ink or
/// a paper draws on these pages (a new build, a pen redrawn, a paper's lines darkened, another processor's
/// floating point; each paper's page has every kind of line it draws) retires every one of them by itself; since
/// 2.3.0 the Pages previews and Library cards drawn before it do not match either, as their stamps name it
/// (store.rs preview_stamp). Until 2.3.0 it hashed the ink page alone, whose paper (Narrow rule at 240 x
/// 160 px) has no line on it: a paper drawn differently kept its old drawings (#314). Seyes is drawn at the
/// panel's density, which the display sets as it opens, and Cornell's headings and the clefs in the fonts
/// app_init loads: both before any page is drawn or this is taken (paper_set_panel_ppi, font_init).
/// It is the renderer's with Ink edges and Gray ink at Smooth whatever the settings (page_ink_fingerprint draws Smooth):
/// what the PDF cache, and every picture drawn with Smooth, are kept under. page_render_fingerprint_look names each look.
pub fn page_render_fingerprint() -> u64 {
    static FP: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *FP.get_or_init(|| page_render_fingerprint_with(page_ink_fingerprint(), &paper_render))
}

/// The fingerprint of the renderer with Ink edges at e (2.3, #320): Smooth's is page_render_fingerprint; Solid's is
/// that one with two pages drawn Solid folded into it, the ink page and a second page of what the rule and the
/// eraser do at Solid (page_solid_fingerprint_page), taken once per process: a change to how either setting draws
/// ink, to which strokes the rule takes, to how white ink and the eraser restore a solid stroke, or to any paper,
/// changes it too. Pictures drawn for the screen (Pages previews, Library cards, kept drawings) are stamped with the
/// one of the setting they were drawn under (page_render_fingerprint_screen), and none is shown under the other. 0
/// when there is no memory for a page. Both with Gray ink at Smooth whatever the thread's (2.4, #418), as they were
/// before it: Dots's are page_render_fingerprint_look's.
pub fn page_render_fingerprint_for(e: InkEdges) -> u64 {
    static SOLID: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    match e {
        InkEdges::Smooth => page_render_fingerprint(),
        InkEdges::Solid => *SOLID.get_or_init(|| {
            let p = page_solid_fingerprint_page();
            let mut c = Canvas::default();
            if canvas_init(&mut c, p.w, p.h) != 0 {
                return 0;
            }
            // (a few milliseconds that read no pens: work_pump_off)
            ink_look_as(SOLID_SMOOTH, || work_pump_off(|| page_render(&mut c, &p, Rect { x: 0, y: 0, w: p.w, h: p.h }, 300.0)));
            page_render_fingerprint_solid_with(&c)
        }),
    }
}
/// Solid's fingerprint with `second` as the drawing of its second page: page_render_fingerprint_for(Solid) is this
/// with that page as page_render draws it at Solid. A test passes the page drawn by another rule to see that the
/// fingerprint tells it apart. 0 when there is no memory for a page.
#[doc(hidden)]
pub fn page_render_fingerprint_solid_with(second: &Canvas) -> u64 {
    let fp = page_render_fingerprint();
    match ink_look_as(SOLID_SMOOTH, ink_fingerprint_page) {
        Some(c) if fp != 0 => {
            let folded = fnv_words(fp ^ 0x5011_d000_0000_0320, &c.px[..(c.w * c.h) as usize]);
            fnv_words(folded, &second.px[..(second.w * second.h) as usize])
        }
        _ => 0,
    }
}
/// Solid's fingerprint's second page, which holds what the ink page (every tool at its defaults) does not: three
/// lines and the eraser across them. A ballpoint line with white ink of the ballpoint along it a pixel off (the
/// eraser's rule at Solid: a solid stroke's black restored whole or not at all); a marker given Grain past
/// SOLID_GRAIN_MOST and a ballpoint given Tilt lightens, its pen tilted (the rule's two refusals for a pen's own
/// settings, brush.rs brush_ink_solid: both draw as with Smooth); and the precise eraser down through all three. So
/// a later change of the rule's answer for grain or tilt, or of how erasing draws at Solid, moves Solid's
/// fingerprint, and the pictures kept under it are drawn again.
#[doc(hidden)]
pub fn page_solid_fingerprint_page() -> Box<Page> {
    let mut p = page_new(120, 88, PAPER_NARROW);
    let line = |t: ToolKind, seed: u32, y: f32, prm: &ToolParams, tilt: f32| {
        let mut s = stroke_new(t, prm, seed);
        for k in 0..16 {
            let f = k as f32 / 15.0;
            let pt = PenSample { x: 10.0 + 100.0 * f, y, pressure: 0.3 + 0.6 * f, tilt_x: tilt, tilt_y: tilt / 2.0, t_ms: k * 8 };
            stroke_append(&mut s, &pt, 300.0);
        }
        s
    };
    let mut ink = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut ink);
    let mut eraser = ToolParams::default();
    tool_params_default(TOOL_ERASER, &mut eraser);
    let mut grainy = ToolParams::default();
    tool_params_default(TOOL_MARKER, &mut grainy);
    grainy.grain = 0.6;
    let mut shaded = ink;
    shaded.tilt_opacity = 0.6;
    page_add(&mut p, line(TOOL_BALLPOINT, 0x5EED_0320, 24.0, &ink, 0.0));
    page_add(&mut p, line(TOOL_ERASER, erase_seed(TOOL_BALLPOINT, 0x0320), 25.0, &ink, 0.0));
    page_add(&mut p, line(TOOL_MARKER, 0x5EED_0322, 46.0, &grainy, 0.0));
    page_add(&mut p, line(TOOL_BALLPOINT, 0x5EED_0323, 66.0, &shaded, 40.0));
    let mut across = stroke_new(TOOL_ERASER, &eraser, erase_seed(TOOL_ERASER, 0x0321));
    for k in 0..21 {
        stroke_append(&mut across, &PenSample { x: 60.0, y: 4.0 + 4.0 * k as f32, pressure: 0.5, t_ms: k * 8, ..Default::default() }, 300.0);
    }
    page_add(&mut p, across);
    p
}

/// Ink edges at Solid with Gray ink at Smooth: the look Solid's fingerprint is taken in.
const SOLID_SMOOTH: InkLook = InkLook { edges: InkEdges::Solid, gray: GrayInk::Smooth };

/// The fingerprint of the renderer with both ink settings at l (2.4, #418). With Gray ink at Smooth it is Ink edges'
/// (page_render_fingerprint_for: Smooth's is page_render_fingerprint, as before). With Dots it is that one with three
/// pages drawn at l folded into it: the ink page (every tool and tip), Solid's second page (a pen given grain or Tilt
/// lightens, which Gray ink's rule takes, and white ink and the eraser over a solid line) and a page of what Dots does
/// besides (page_dots_fingerprint_page), taken once per process for each Ink edges: a change to how dots are made,
/// to which strokes the gate or either rule takes, or to how erasing restores a dot, changes it. So Dots's pictures are
/// never shown at Smooth or the other way round. 0 when there is no memory for a page.
pub fn page_render_fingerprint_look(l: InkLook) -> u64 {
    static DOTS: [std::sync::OnceLock<u64>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    if l.gray == GrayInk::Smooth {
        return page_render_fingerprint_for(l.edges);
    }
    *DOTS[l.edges as usize].get_or_init(|| {
        let mut drawn = Vec::with_capacity(2);
        for p in [page_solid_fingerprint_page(), page_dots_fingerprint_page()] {
            let mut c = Canvas::default();
            if canvas_init(&mut c, p.w, p.h) != 0 {
                return 0;
            }
            // (a few milliseconds that read no pens: work_pump_off)
            ink_look_as(l, || work_pump_off(|| page_render(&mut c, &p, Rect { x: 0, y: 0, w: p.w, h: p.h }, 300.0)));
            drawn.push(c);
        }
        page_render_fingerprint_dots_with(l.edges, &drawn[0], &drawn[1])
    })
}
/// Dots's fingerprint with Ink edges at e and `second` and `third` as the drawings of its second and third pages:
/// page_render_fingerprint_look is this with Solid's second page and page_dots_fingerprint_page as page_render draws
/// them at that look. A test passes pages drawn by another rule to see that the fingerprint tells them apart. 0 when
/// there is no memory for a page.
#[doc(hidden)]
pub fn page_render_fingerprint_dots_with(e: InkEdges, second: &Canvas, third: &Canvas) -> u64 {
    let fp = page_render_fingerprint_for(e);
    match ink_look_as(InkLook { edges: e, gray: GrayInk::Dots }, ink_fingerprint_page) {
        Some(c) if fp != 0 => {
            let folded = fnv_words(fp ^ 0xD075_0000_0000_0418, &c.px[..(c.w * c.h) as usize]);
            let folded = fnv_words(folded, &second.px[..(second.w * second.h) as usize]);
            fnv_words(folded, &third.px[..(third.w * third.h) as usize])
        }
        _ => 0,
    }
}
/// Dots's third page, what the ink page and Solid's second page do not hold: a pencil line, white ink of the pencil
/// along it a pixel off (a dot restored whole or not at all), a charcoal line, a highlight across both, a Shader wash
/// below them and a second one across it (each stroke in dots of its own screen at Dots, so the two washes darken
/// where they cross), a real-ink marker line (a solid pen since the owner's pick of 2026-12-08: as Smooth or Solid
/// draws it, as Ink edges says), a wet Ink pen line (ink feel: as Smooth or Solid draws it under every setting) and
/// the precise eraser down through them all. So a later change of the dither or its screens,
/// of how erasing restores a dot, or of what the gate leaves out (brush_ink_ruled), moves Dots's fingerprint.
#[doc(hidden)]
pub fn page_dots_fingerprint_page() -> Box<Page> {
    let mut p = page_new(120, 88, PAPER_NARROW);
    let line = |t: ToolKind, seed: u32, y: f32, prm: &ToolParams| {
        let mut s = stroke_new(t, prm, seed);
        for k in 0..16 {
            let f = k as f32 / 15.0;
            let pt = PenSample { x: 10.0 + 100.0 * f, y, pressure: 0.3 + 0.6 * f, tilt_x: 30.0, tilt_y: 20.0, t_ms: k * 8 };
            stroke_append(&mut s, &pt, 300.0);
        }
        s
    };
    let params = |t: ToolKind| {
        let mut prm = ToolParams::default();
        tool_params_default(t, &mut prm);
        prm
    };
    page_add(&mut p, line(TOOL_PENCIL, 0x5EED_0418, 24.0, &params(TOOL_PENCIL)));
    page_add(&mut p, line(TOOL_ERASER, erase_seed(TOOL_PENCIL, 0x0418), 25.0, &params(TOOL_PENCIL)));
    page_add(&mut p, line(TOOL_CHARCOAL, 0x5EED_0419, 52.0, &params(TOOL_CHARCOAL)));
    let mut hl = stroke_new(TOOL_HIGHLIGHTER, &params(TOOL_HIGHLIGHTER), 0x5EED_041A);
    stroke_mark_tip(&mut hl);
    for k in 0..12 {
        stroke_append(&mut hl, &PenSample { x: 30.0 + 5.0 * k as f32, y: 14.0 + 6.0 * k as f32, pressure: 0.7, t_ms: k * 8, ..Default::default() }, 300.0);
    }
    page_add(&mut p, hl);
    let mut shade = stroke_new(TOOL_SHADER, &params(TOOL_SHADER), 0x5EED_041B);
    stroke_mark_tip(&mut shade);
    for k in 0..10 {
        stroke_append(&mut shade, &PenSample { x: 20.0 + 9.0 * k as f32, y: 72.0, pressure: 0.6, t_ms: k * 8, ..Default::default() }, 300.0);
    }
    page_add(&mut p, shade);
    let mut again = stroke_new(TOOL_SHADER, &params(TOOL_SHADER), 0x5EED_041E);
    stroke_mark_tip(&mut again);
    for k in 0..10 {
        stroke_append(&mut again, &PenSample { x: 24.0 + 8.0 * k as f32, y: 62.0 + 2.0 * k as f32, pressure: 0.6, t_ms: k * 8, ..Default::default() }, 300.0);
    }
    page_add(&mut p, again);
    let mut marker = stroke_new(TOOL_MARKER, &params(TOOL_MARKER), 0x5EED_041C);
    stroke_mark_tip(&mut marker); // (real ink's tip, the marker's current one)
    for k in 0..12 {
        stroke_append(&mut marker, &PenSample { x: 14.0 + 8.0 * k as f32, y: 81.0, pressure: 0.6, t_ms: k * 30, ..Default::default() }, 300.0);
    }
    page_add(&mut p, marker);
    let mut wet = stroke_new(TOOL_INK_PEN, &params(TOOL_INK_PEN), 0x5EED_041D);
    stroke_mark_tip(&mut wet); // (the wet tip, the Ink pen's current one)
    for k in 0..12 {
        stroke_append(&mut wet, &PenSample { x: 14.0 + 8.0 * k as f32, y: 86.0, pressure: 0.6, t_ms: k * 30, ..Default::default() }, 300.0);
    }
    page_add(&mut p, wet);
    let mut across = stroke_new(TOOL_ERASER, &params(TOOL_ERASER), erase_seed(TOOL_ERASER, 0x0419));
    for k in 0..21 {
        stroke_append(&mut across, &PenSample { x: 80.0, y: 4.0 + 4.0 * k as f32, pressure: 0.5, t_ms: k * 8, ..Default::default() }, 300.0);
    }
    page_add(&mut p, across);
    p
}

/// The fingerprint of the renderer as the screen draws now: with the Ink edges and Gray ink settings in force
/// (ink_look).
pub fn page_render_fingerprint_screen() -> u64 {
    page_render_fingerprint_look(ink_look())
}

// FNV-1a over px, eight bytes at a time (a byte at a time for the rest), with the state's high half folded into
// its low half after each multiply. Any one word that differs makes the hash differ: each step is a bijection of
// the state. The fold is for several: a multiply carries a difference toward the high bits only, so without it a
// change held to the high bytes of words (a glyph's edge in one column of pixels, x = 7 mod 8) was mixed into those
// bits alone, and two such changes cancelled about one time in 256 (a clef's gray a step lighter did).
fn fnv_words(mut h: u64, px: &[u8]) -> u64 {
    let mut words = px.chunks_exact(8);
    for w in &mut words {
        h = (h ^ u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]])).wrapping_mul(0x100_0000_01b3);
        h ^= h >> 32;
    }
    words.remainder().iter().fold(h, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// The fingerprint of a renderer that draws ink as this build does (its hash `ink`, page_ink_fingerprint)
/// and each paper as `paper` does: every one of paper_every_drawing() drawn whole on its own fixed page
/// (paper_fingerprint_page) and hashed after the ink. page_render_fingerprint is this with paper_render; a
/// test passes an earlier build's papers to see that its drawings are not trusted. 0 when there is no
/// memory for a page.
pub fn page_render_fingerprint_with(ink: u64, paper: &dyn Fn(&mut Canvas, PaperKind, Rect, f32)) -> u64 {
    if ink == 0 {
        return 0;
    }
    let mut c = Canvas::default();
    let mut fp = ink;
    for k in paper_every_drawing() {
        let (w, h) = paper_fingerprint_page(k);
        if (c.w, c.h) != (w, h) && canvas_init(&mut c, w, h) != 0 {
            return 0;
        }
        let whole = Rect { x: 0, y: 0, w, h };
        // (a few milliseconds more that read no pens: work_pump_off)
        work_pump_off(|| paper(&mut c, k, whole, 300.0));
        fp = fnv_words(fp ^ k.0 as u64, &c.px[..(w * h) as usize]);
    }
    fp
}

/// The ink half of the renderer's fingerprint: a small fixed page with a stroke of every tool (ink and
/// white), and since 2.4 of every tip variant this build knows (page_ink_fingerprint_strokes) and two user layers over
/// them, the upper one hidden (page_fingerprint_layers), drawn and hashed (0 when there is no memory for it). The whole fingerprint until 2.3.0. Drawn with Ink edges at Smooth whatever the
/// setting (2.3, #320), and Gray ink at Smooth too (2.4, #418), so it is the same in every process.
pub fn page_ink_fingerprint() -> u64 {
    match ink_look_as(InkLook::SMOOTH, ink_fingerprint_page) {
        Some(c) => c.px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)),
        None => 0,
    }
}

/// The strokes of the ink half's page, each its tool and tip variant, in its order: every tool of page files at its
/// first tip, then every other variant this build knows (brush_tip_known: the highlighter's vertical edge, and since
/// 2.4 the tips a turned lasso selection gives, issue #375). A variant this build draws otherwise than another build
/// (a version that does not know it draws it with its tool's current tip) moves the fingerprint, so neither trusts
/// the other's pictures; a variant added later is on the page by itself (test_lasso_turn.rs checks it).
#[doc(hidden)]
pub fn page_ink_fingerprint_strokes() -> Vec<(ToolKind, u8)> {
    let mut v: Vec<(ToolKind, u8)> = (0..PAGE_TOOLS as i32).map(|t| (ToolKind(t), TIP_FIRST)).collect();
    for t in 0..PAGE_TOOLS as i32 {
        // (ext[2]'s low 4 bits: every variant a page file can name)
        for tip in 1..16u8 {
            if brush_tip_known(ToolKind(t), tip) {
                v.push((ToolKind(t), tip));
            }
        }
    }
    // (2.4, issue #388: the tools past PAGE_TOOLS whose look is their own, the Ink pen's real ink and the Spray, a
    // marker variant and a fineliner variant in page files)
    v.push((TOOL_INK_PEN, TIP_INK_PEN_WET));
    v.push((TOOL_SPRAY, TIP_FIRST));
    // (the Spray's other patterns, issue #389)
    for pattern in 1..SPRAY_PATTERNS {
        v.push((TOOL_SPRAY, pattern));
    }
    // (the Shader's wash, a highlighter variant in page files: issue #400)
    v.push((TOOL_SHADER, TIP_FIRST));
    v
}

// The ink half's page drawn with the setting in force (None when there is no memory for it).
fn ink_fingerprint_page() -> Option<Canvas> {
    page_ink_fingerprint_page_of(&page_ink_fingerprint_strokes())
}

/// The ink half's page with the strokes given (tool and tip variant, one row each, as page_ink_fingerprint_strokes
/// lists them), and since 2.4 its two user layers over them (page_fingerprint_layers), drawn with the setting in force:
/// ink_fingerprint_page's, which a test draws with a tip changed to see the fingerprint move. None when there is no
/// memory for it.
#[doc(hidden)]
pub fn page_ink_fingerprint_page_of(strokes: &[(ToolKind, u8)]) -> Option<Canvas> {
    // (the first ten rows where the page until 2.4 had them, a row more a stroke past them, the page as tall as
    // its rows need, 24 + 14 px a row, never shorter than 160 px: ten rows give 164 px, so even the ten first tips
    // alone are not the 240 x 160 page 2.1.0 to 2.3 hashed, which test_render_keep's ink_fingerprint_before_2_4
    // draws by itself)
    let mut p = page_new(240, 160.max(24 + 14 * strokes.len() as i32), PAPER_NARROW);
    // (the tools of page files: the Ink pen draws the fineliner's look, its strokes in every version alike)
    for (row, &(t, tip)) in strokes.iter().enumerate() {
        let mut prm = ToolParams::default();
        tool_params_default(t, &mut prm);
        let seed = 0x5EED_0000 ^ (t.0 as u32).wrapping_mul(2654435761) ^ (tip as u32) << 20;
        let mut s = stroke_new(t, &prm, seed);
        s.ext[2] = (s.ext[2] & 0xF0) | tip;
        let r = row as f32;
        for k in 0..24 {
            let f = k as f32 / 23.0;
            let pt = PenSample { x: 12.0 + 216.0 * f, y: 10.0 + 14.0 * r + 6.0 * (f * 9.0).sin(),
                pressure: 0.2 + 0.7 * f, tilt_x: 30.0 * f - 15.0, tilt_y: 10.0, t_ms: k * 8, ..Default::default() };
            stroke_append(&mut s, &pt, 300.0);
        }
        // (real ink: the pen then stands still a third of a second, so the pool is on the page too)
        if brush_pools(t, tip) || t == TOOL_SPRAY {
            let mut last = s.pts[s.pts.len() - 1];
            for _ in 0..40 {
                last.t_ms += 8;
                stroke_append(&mut s, &last, 300.0);
            }
        }
        page_add(&mut p, s);
    }
    page_fingerprint_layers(&mut p);
    let mut c = Canvas::default();
    if canvas_init(&mut c, p.w, p.h) != 0 {
        return None;
    }
    // (a few milliseconds that read no pens: work_pump_off)
    work_pump_off(|| page_render(&mut c, &p, Rect { x: 0, y: 0, w: p.w, h: p.h }, 300.0));
    Some(c)
}

/// The user layers the ink half's page has over its rows since 2.4 (issue #408): layer 1, a fineliner line down the
/// page across every row, and the precise eraser of that layer over the line's upper half, which takes the line away
/// there and leaves the rows under it (the floor rule); then layer 2, a ballpoint line across the page, hidden. While
/// LAYERS_HIDE is off the hidden line is drawn, as a version before user layers draws it, and turning it on changes the
/// fingerprint. A version before floors draws that page otherwise (the eraser taking the rows too), so neither trusts
/// the other's pictures.
#[doc(hidden)]
pub fn page_fingerprint_layers(p: &mut Page) {
    let line = |t: ToolKind, seed: u32, (x0, y0): (f32, f32), (x1, y1): (f32, f32), size_mm: f32| {
        let mut prm = ToolParams::default();
        tool_params_default(t, &mut prm);
        prm.size_min_mm = size_mm;
        prm.size_max_mm = size_mm;
        let mut s = stroke_new(t, &prm, seed);
        for k in 0..24 {
            let f = k as f32 / 23.0;
            let pt = PenSample { x: fmla(x1 - x0, f, x0), y: fmla(y1 - y0, f, y0), pressure: 0.3 + 0.6 * f, t_ms: k * 8, ..Default::default() };
            stroke_append(&mut s, &pt, 300.0);
        }
        s
    };
    let h = p.h as f32;
    page_add(p, layer_marker_new(1));
    page_add(p, line(TOOL_FINELINER, 0x5EED_0408, (120.0, 4.0), (120.0, h - 4.0), 0.8));
    let mut e = line(TOOL_ERASER, erase_seed(TOOL_ERASER, 0x0408), (120.0, 2.0), (120.0, h / 2.0), 2.0);
    e.ext[1] = 1;
    page_add(p, e);
    page_add(p, layer_marker_new(2));
    page_add(p, line(TOOL_BALLPOINT, 0x5EED_0409, (8.0, 8.0), (232.0, h - 8.0), 0.5));
    page_layer_set_hidden(p, 2, true);
}

/// Renders the whole page then box-downsamples into thumb (thumb size sets the scale).
pub fn page_render_thumb(thumb: &mut Canvas, p: &Page, dpi: f32) {
    let mut full = Canvas::default();
    if canvas_init(&mut full, p.w, p.h) != 0 {
        return;
    }
    page_render(&mut full, p, Rect { x: 0, y: 0, w: p.w, h: p.h }, dpi);
    canvas_downsample(thumb, &full);
    canvas_free(&mut full);
}

// ---- compaction ----

// Stroke s cut into pieces of `span` px at most either way (a piece ends at the first point that takes its rect past
// it), each with the brush as it stands before it, measured by a dry run of the brush that also marks in `marks` the
// tiles its dabs reach (stroke_mark_tiles' marks). None when out of memory (then the stroke is drawn whole).
fn cut_stroke(s: &Stroke, w: i32, h: i32, dpi: f32, span: f32, mut marks: Option<&mut TileMask>) -> Option<Vec<Piece>> {
    // no pixels: dry
    let mut none = Canvas { px: Vec::new(), w, h, stride: w, clip: Rect { x: 0, y: 0, w, h } };
    let mut b = BrushState::default();
    stroke_brush_begin(&mut b, s, dpi, None, 0, 0, 0);
    b.dry = true;
    let mut cut: Vec<Piece> = Vec::new();
    let mut k = 0usize;
    while k < s.pts.len() {
        if cut.try_reserve(1).is_err() {
            return None;
        }
        let first = k as i32;
        let mut box_ = RECT_EMPTY;
        let mut before = b.clone();
        before.dry = false;
        loop {
            let d = brush_add(&mut b, &mut none, &s.pts[k]);
            if let Some(m) = marks.as_deref_mut() {
                tile_mask_mark(m, d);
            }
            box_ = rect_union(box_, d);
            k += 1;
            if !(k < s.pts.len() && (box_.w as f32) < span && (box_.h as f32) < span) {
                break;
            }
        }
        cut.push(Piece { first, end: k as i32, box_, b: before });
    }
    cut.shrink_to_fit();
    Some(cut)
}

// Stroke i of p's pieces, cut now if they are not yet kept for it (PieceKey), or None when out of memory: then the
// stroke is drawn whole.
fn pieces_of<'a>(ps: &'a mut PieceCache, p: &Page, i: usize) -> Option<&'a [Piece]> {
    let s: &Stroke = &p.strokes[i];
    let (id, key) = (stroke_id(s), piece_key(s));
    let fresh = ps.map.get(&id).is_none_or(|e| e.key != key);
    if fresh {
        if ps.map.try_reserve(1).is_err() {
            return None;
        }
        let cut = cut_stroke(s, p.w, p.h, ps.dpi, ps.span, None)?;
        ps.bytes += piece_entry_bytes(&cut);
        if let Some(old) = ps.map.insert(id, PieceEntry { key, pieces: cut }) {
            ps.bytes -= piece_entry_bytes(&old.pieces);
        }
    }
    ps.map.get(&id).map(|e| e.pieces.as_slice())
}

/// Cuts into pieces the strokes from..to of p that the cache does not hold yet (or holds for another stroke at their
/// address), as compaction and page_render_span would, until `points` of their points are measured; and with `marks`,
/// marks there the tiles each stroke's dabs reach (stroke_mark_tiles' marks; a stroke already held is measured again
/// for them). Returns the stroke to go on from (`to` once done), so the editor cuts a page's strokes a slice at a time
/// between frames, and its marks per layer by the layers' ranges. Out of memory, it stops there.
pub fn piece_cache_build(ps: &mut PieceCache, p: &Page, from: usize, to: usize, points: usize, mut marks: Option<&mut TileMask>) -> usize {
    let to = to.min(p.strokes.len());
    let mut spent = 0usize;
    let mut i = from;
    while i < to && spent < points {
        let s: &Stroke = &p.strokes[i];
        if (s.tool.0 as u32) < TOOL_COUNT as u32 {
            let (id, key) = (stroke_id(s), piece_key(s));
            let held = ps.map.get(&id).is_some_and(|e| e.key == key);
            if !held || marks.is_some() {
                // (out of memory: stop here, the marks so far sealed)
                if ps.map.try_reserve(1).is_err() {
                    break;
                }
                let Some(cut) = cut_stroke(s, p.w, p.h, ps.dpi, ps.span, marks.as_deref_mut()) else { break };
                if !held {
                    ps.bytes += piece_entry_bytes(&cut);
                    if let Some(old) = ps.map.insert(id, PieceEntry { key, pieces: cut }) {
                        ps.bytes -= piece_entry_bytes(&old.pieces);
                    }
                }
                spent += s.pts.len();
            }
        }
        i += 1;
    }
    if let Some(m) = marks {
        tile_mask_seal(m);
    }
    i
}

// The rects of stroke i's pieces (pieces_of's, copied: the checks below draw while they go through
// them, and drawing borrows the pieces too).
fn piece_boxes(ps: &mut PieceCache, p: &Page, i: usize) -> Option<Vec<Rect>> {
    pieces_of(ps, p, i).map(|pcs| pcs.iter().map(|pc| pc.box_).collect())
}

// What compaction works with.
struct Compact<'a> {
    p: &'a Page,
    dpi: f32,
    /// the strokes marked so far
    drop: &'a mut [bool],
    ps: PieceCache,
    // The reference: the page as it is, each layer drawn where a check of that layer first needs
    // it (`ready` per REF_BLOCK square). Marked strokes change nothing, so drawing it without them
    // gives the same pixels and it never goes stale. One per look of the two ink settings in `looks` (Smooth, Solid
    // too on a page with a stroke Ink edges draws otherwise, stroke_may_be_solid, and Dots too on one with a stroke
    // Gray ink draws otherwise, stroke_may_be_dots, and each with the other: compact_looks): a stroke is left out only
    // when that changes none of the drawings.
    looks: Vec<InkLook>,
    /// per setting: the page, the ink layer
    layer: Vec<[Canvas; 2]>,
    ready: Vec<[Vec<u8>; 2]>,
    blocks_x: i32,
    // Where the paper is white, a pixel of the ink layer is that pixel of the page, whatever is
    // drawn: the same strokes over the same white, restoring toward the same white. So the ink
    // layer is checked only in the rows where the paper has marks (`marked`, per row and REF_BLOCK
    // of columns), and not at all on paper white all over (then there is no ink canvas either).
    ink_too: bool,
    marked: Vec<u8>,
    /// the reference under a region, while a check draws over it
    keep: Vec<u8>,
}

const REF_BLOCK: i32 = 16;
/// Compaction's pieces: a piece ends at the first point that takes its rect past this either way.
const COMPACT_PIECE_MM: f32 = 16.0;

// Makes sure the reference of setting e (an index of edges) and layer l (0 the page, 1 the ink layer) is drawn
// over r, a rect on the page: the rect around the blocks r meets that are not yet (drawing a block again changes
// nothing).
fn ref_ready(x: &mut Compact, e: usize, l: usize, r: Rect) {
    let bx0 = r.x / REF_BLOCK;
    let bx1 = (r.x + r.w - 1) / REF_BLOCK;
    let by0 = r.y / REF_BLOCK;
    let by1 = (r.y + r.h - 1) / REF_BLOCK;
    let mut mx0 = bx1 + 1;
    let mut mx1 = bx0 - 1;
    let mut my0 = by1 + 1;
    let mut my1 = by0 - 1;
    for by in by0..=by1 {
        for bx in bx0..=bx1 {
            if x.ready[e][l][(by * x.blocks_x + bx) as usize] == 0 {
                mx0 = if bx < mx0 { bx } else { mx0 };
                mx1 = if bx > mx1 { bx } else { mx1 };
                my0 = if by < my0 { by } else { my0 };
                my1 = if by > my1 { by } else { my1 };
            }
        }
    }
    if mx1 < mx0 {
        return;
    }
    let t = Rect { x: mx0 * REF_BLOCK, y: my0 * REF_BLOCK, w: (mx1 - mx0 + 1) * REF_BLOCK, h: (my1 - my0 + 1) * REF_BLOCK };
    let t = rect_intersect(t, Rect { x: 0, y: 0, w: x.p.w, h: x.p.h });
    if l != 0 {
        canvas_fill(&mut x.layer[e][l], t, 255); // the ink layer starts white
    }
    let _look = InkLookScope::new(x.looks[e]);
    render_layers(&mut x.layer[e][l], x.p, t, x.dpi, if l != 0 { PAGE_LAYER_INK } else { PAGE_LAYER_ALL }, Some(&*x.drop), -1, Some(&mut x.ps), None, true);
    for by in my0..=my1 {
        let at = (by * x.blocks_x + mx0) as usize;
        x.ready[e][l][at..at + (mx1 - mx0 + 1) as usize].fill(1);
    }
}

// Whether leaving out stroke k too (besides the marked ones) changes r, a rect on the page, in layer
// l under setting e: 1 if it does, 0 if not, -1 out of memory. Draws r without them over the reference,
// compares the two and puts the reference back.
fn differs_in(x: &mut Compact, e: usize, l: usize, r: Rect, k: i32) -> i32 {
    let need = r.w as usize * r.h as usize;
    if need > x.keep.len() {
        if x.keep.try_reserve_exact(need - x.keep.len()).is_err() {
            return -1;
        }
        x.keep.resize(need, 0);
    }
    ref_ready(x, e, l, r);
    {
        let c = &x.layer[e][l];
        for y in 0..r.h {
            let at = ((r.y + y) * c.stride + r.x) as usize;
            let to = y as usize * r.w as usize;
            x.keep[to..to + r.w as usize].copy_from_slice(&c.px[at..at + r.w as usize]);
        }
    }
    if l != 0 {
        canvas_fill(&mut x.layer[e][l], r, 255);
    }
    {
        let _look = InkLookScope::new(x.looks[e]);
        render_layers(&mut x.layer[e][l], x.p, r, x.dpi, if l != 0 { PAGE_LAYER_INK } else { PAGE_LAYER_ALL }, Some(&*x.drop), k, Some(&mut x.ps), None, true);
    }
    let mut same = true;
    let c = &mut x.layer[e][l];
    for y in 0..r.h {
        let at = ((r.y + y) * c.stride + r.x) as usize;
        let row = &mut c.px[at..at + r.w as usize];
        let to = y as usize * r.w as usize;
        let was = &x.keep[to..to + r.w as usize];
        same = same && row == was;
        row.copy_from_slice(was);
    }
    (!same) as i32
}

// Whether row y of the paper has marks in the column blocks r spans.
fn row_marked(x: &Compact, y: i32, r: Rect) -> bool {
    let m = &x.marked[y as usize * x.blocks_x as usize..];
    for bx in r.x / REF_BLOCK..=(r.x + r.w - 1) / REF_BLOCK {
        if m[bx as usize] != 0 {
            return true;
        }
    }
    false
}

// The same for both layers: the page over r, then the ink layer over the runs of rows of r where
// the paper has marks; under each look of looks, until one differs.
fn differs(x: &mut Compact, r: Rect, k: i32) -> i32 {
    let mut d = 0;
    for e in 0..x.looks.len() {
        d = differs_in(x, e, 0, r, k);
        let mut y = r.y;
        while x.ink_too && d == 0 && y < r.y + r.h {
            if row_marked(x, y, r) {
                let mut end = y + 1;
                while end < r.y + r.h && row_marked(x, end, r) {
                    end += 1;
                }
                d = differs_in(x, e, 1, Rect { x: r.x, y, w: r.w, h: end - y }, k);
                y = end;
            }
            y += 1;
        }
        if d != 0 {
            break;
        }
    }
    d
}

// Whether an erase stroke after stroke i reaches into r (pixel art's white runs aside: content, lasso.rs
// stroke_white_cells).
fn erased_after(p: &Page, i: usize, r: Rect) -> bool {
    for j in i + 1..p.strokes.len() {
        if stroke_is_erase(&p.strokes[j]) && !stroke_white_cells(&p.strokes[j]) && rect_overlaps(p.strokes[j].bbox, r) {
            return true;
        }
    }
    false
}

// Whether one of pixel art's white runs after stroke i reaches into r: ink there is covered, not erased, and comes
// back when the piece is moved, so compaction never leaves it out.
fn cells_over(p: &Page, i: usize, r: Rect) -> bool {
    p.strokes[i + 1..].iter().any(|s| stroke_white_cells(s) && rect_overlaps(s.bbox, r))
}

// Whether leaving out ink stroke i changes the page (1, 0, or -1 out of memory). It can change only
// what its pieces draw over, so each piece's rect is checked. Pieces no later erase stroke reaches
// go first: they show unless later ink covers them, so a stroke that stays is told at once.
fn ink_matters(x: &mut Compact, i: usize) -> i32 {
    let Some(boxes) = piece_boxes(&mut x.ps, x.p, i) else { return -1 };
    for pass in 0..2 {
        for r in boxes.iter().copied() {
            if rect_is_empty(r) || erased_after(x.p, i, r) != (pass == 1) {
                continue;
            }
            let d = differs(x, r, i as i32);
            if d != 0 {
                return d;
            }
        }
    }
    0
}

// The same for erase stroke j. It only gives the paper back, and a pixel no ink before it changed is at its
// paper already, so it can change only where its pieces meet the pieces of earlier ink that is
// not marked (inside that ink's bbox; pixel art's white runs count as ink, as they paint white over the paper's
// lines): those rects are checked, and an erase stroke over nothing else is marked without drawing anything.
fn erase_matters(x: &mut Compact, j: usize) -> i32 {
    let p = x.p;
    let Some(mine) = piece_boxes(&mut x.ps, x.p, j) else { return -1 };
    for box_ in mine {
        let mut r = RECT_EMPTY;
        let mut i = 0;
        while i < j && !rect_is_empty(box_) {
            let s: &Stroke = &p.strokes[i];
            // (pixel art's white runs are content: one that paints white over the paper's lines changes the page
            // where no ink is, so an erase stroke over it is checked there too)
            let ink = (!stroke_is_erase(s) && (s.tool.0 as u32) < TOOL_COUNT as u32) || stroke_white_cells(s);
            if x.drop[i] || !ink || !rect_overlaps(s.bbox, box_) {
                i += 1;
                continue;
            }
            let Some(theirs) = piece_boxes(&mut x.ps, x.p, i) else { return -1 };
            for m in theirs {
                r = rect_union(r, rect_intersect(box_, m));
            }
            i += 1;
        }
        if rect_is_empty(r) {
            continue;
        }
        let d = differs(x, r, j as i32);
        if d != 0 {
            return d;
        }
    }
    0
}

// A zeroed buffer of n bytes, or None when the memory is not there (the C's calloc).
fn zeroed(n: usize) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, 0);
    Some(v)
}

// Gets x ready: room for the pieces, the reference canvases (nothing drawn in them yet) and
// whether the paper is white all over. 0, or -1 out of memory.
fn compact_start(x: &mut Compact) -> i32 {
    let p = x.p;
    let n = p.strokes.len();
    x.ps = piece_cache_new(x.dpi, COMPACT_PIECE_MM);
    if x.ps.map.try_reserve(n).is_err() {
        return -1;
    }
    x.blocks_x = (p.w + REF_BLOCK - 1) / REF_BLOCK;
    let blocks = x.blocks_x as usize * ((p.h + REF_BLOCK - 1) / REF_BLOCK) as usize;
    for _ in 0..x.looks.len() {
        let mut layer = [Canvas::default(), Canvas::default()];
        let (Some(r0), Some(r1)) = (zeroed(blocks), zeroed(blocks)) else {
            return -1;
        };
        if canvas_init(&mut layer[0], p.w, p.h) != 0 {
            return -1;
        }
        x.layer.push(layer);
        x.ready.push([r0, r1]);
    }
    let Some(marked) = zeroed(x.blocks_x as usize * p.h as usize) else {
        return -1;
    };
    x.marked = marked;
    // Where the paper has marks (the reference is drawn over it later).
    page_paper_render(&mut x.layer[0][0], p, Rect { x: 0, y: 0, w: p.w, h: p.h }, x.dpi);
    for y in 0..p.h {
        let at = (y * x.layer[0][0].stride) as usize;
        let row = &x.layer[0][0].px[at..at + p.w as usize];
        let m = &mut x.marked[y as usize * x.blocks_x as usize..];
        for k in 0..p.w as usize {
            if row[k] != 255 {
                m[k / REF_BLOCK as usize] = 1;
                x.ink_too = true;
            }
        }
    }
    for e in 0..x.looks.len() {
        if x.ink_too && canvas_init(&mut x.layer[e][1], p.w, p.h) != 0 {
            return -1;
        }
    }
    0
}

// (compact_free: nothing to do by hand, the buffers drop with x)

// The looks compaction judges page p under: Smooth; Ink edges at Solid when a stroke may be drawn Solid; Gray ink at
// Dots when one may be drawn in dots (2.4, #418); and both when both. A look no stroke is drawn otherwise under is left
// out, as it draws the page as one in the list does.
fn compact_looks(p: &Page) -> Vec<InkLook> {
    let solid = p.strokes.iter().any(|s| stroke_may_be_solid(s));
    let dots = p.strokes.iter().any(|s| stroke_may_be_dots(s));
    let mut v = vec![InkLook::SMOOTH];
    if solid {
        v.push(InkLook { edges: InkEdges::Solid, gray: GrayInk::Smooth });
    }
    if dots {
        v.push(InkLook { edges: InkEdges::Smooth, gray: GrayInk::Dots });
    }
    if solid && dots {
        v.push(InkLook { edges: InkEdges::Solid, gray: GrayInk::Dots });
    }
    v
}

/// Compaction, for privacy: erased ink stays in the page until it is dropped (zips and
/// grimoire-pull copy the page files), and every erase stroke replays on each render. Marks
/// drop[i] (p->n entries) for each stroke that can be left out without changing a pixel of the
/// page or of its ink layer: ink that later erase strokes restore entirely, and erase strokes that
/// change nothing. Each is checked with the ones marked before it already left out, so leave them
/// out together. Returns how many, or -1 when out of memory (none marked). A page without erase
/// strokes has none. p is not changed (the editor's undo history holds pointers to its strokes):
/// leave the marked strokes out of a copy. dpi is the one its strokes were built at.
///
/// Cost: each candidate (ink a later erase stroke reaches, and every erase stroke) is checked by
/// drawing, without it, the rects it draws into, and comparing them with the page as it is (drawn
/// there once for all the checks). Only the pieces of strokes (runs of about 16 mm) that reach a
/// rect are replayed, and the ink layer is drawn only where the paper has marks. On the host, in
/// full renders of the same page: a page of writing with three words scrubbed out took 0.2, half a
/// page scrubbed six times over 2, a sketch of 360 long lines reworked under 20 half-page scrubs 4.
/// On the device that can be tens of seconds, and the launcher's watchdog kills Grimoire after
/// 15 s without a heartbeat: never call it on the UI thread. It only reads p, so a forked child (as
/// bgjob.c runs exports) can work on its own copy of the page. Memory: two page-size canvases (one
/// on paper white all over) and the pieces of the strokes it draws.
///
/// Both Ink edges settings (2.3, #320): on a page with a stroke Solid draws otherwise than Smooth
/// (stroke_may_be_solid), a stroke is left out only when that changes neither drawing, so the page reads the same
/// after under either setting (a solid stroke's black pixel and its Smooth gray are not restored alike by an
/// eraser's soft rim). Such a page takes up to twice the time and two more page-size canvases. Gray ink (2.4, #418)
/// the same way: on a page with a stroke Dots draws otherwise (stroke_may_be_dots), Dots's drawing too, and on a page
/// with both kinds each look of the two settings (compact_looks): up to four times the time and six more canvases.
///
/// User layers (2.4, #408): the page is judged with every layer shown (render_layers' hidden_too), so a hidden layer's
/// ink is kept exactly when it would be kept shown. Pages with layers stay out of compaction for now in every version
/// (their markers' ext bytes: bgwork_compact.rs holds_newer_data), so this is only what a later version starts from.
pub fn page_droppable(p: &Page, dpi: f32, drop: &mut [bool]) -> i32 {
    let ns = p.strokes.len();
    let mut any = false;
    for (i, d) in drop.iter_mut().enumerate().take(ns) {
        *d = false;
        any = any || stroke_is_erase(&p.strokes[i]);
    }
    if !any || p.w <= 0 || p.h <= 0 {
        return 0;
    }
    // A stroke whose leaving out changes neither the page nor its ink layer is marked. Marked
    // strokes change nothing, so the page drawn without them is the page itself, and each check
    // sees the ones marked before it. Ink goes first: once it is out, the erase strokes over it may
    // have nothing left to change.
    let mut x = Compact {
        p,
        dpi,
        drop: &mut drop[..ns],
        ps: piece_cache_new(dpi, COMPACT_PIECE_MM),
        looks: compact_looks(p),
        layer: Vec::new(),
        ready: Vec::new(),
        blocks_x: 0,
        ink_too: false,
        marked: Vec::new(),
        keep: Vec::new(),
    };
    let page = Rect { x: 0, y: 0, w: p.w, h: p.h };
    let mut n = if compact_start(&mut x) == 0 { 0 } else { -1 };
    let mut pass = 0;
    while pass < 2 && n >= 0 {
        let mut i = 0;
        while i < ns && n >= 0 {
            let s: &Stroke = &p.strokes[i];
            let skip = (s.tool.0 as u32) >= TOOL_COUNT as u32 || stroke_is_erase(s) != (pass == 1) // (ink or erase, by the pass)
                || (pass == 0 && !erased_after(p, i, s.bbox)) // only erasing makes ink go
                // pixel art's white runs and the ink under them stay (content: a white run paints white where the
                // paper's lines were, which "an erase stroke only lightens" would not see, and a piece moved shows
                // again the ink it covered)
                || stroke_white_cells(s)
                || (pass == 0 && cells_over(p, i, s.bbox))
                || rect_is_empty(rect_intersect(s.bbox, page));
            if !skip {
                let d = if pass != 0 { erase_matters(&mut x, i) } else { ink_matters(&mut x, i) };
                if d < 0 {
                    n = -1;
                } else if d == 0 {
                    x.drop[i] = true;
                    n += 1;
                }
            }
            i += 1;
        }
        pass += 1;
    }
    if n < 0 {
        x.drop.fill(false);
    }
    n
}

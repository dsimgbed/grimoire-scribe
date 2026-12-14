//! lasso.rs: lasso select, copy, cut, paste and move, the pure part (docs/beta2/LASSO-DESIGN.md):
//! the lasso's polygon, which ink and links it encloses, which erase strokes go with that ink, the
//! group lifted from a page (floors encoded with markers, page.rs), the seeds it gets on its new page,
//! and placing it at the end of a page's stroke order, drawn onto the page canvas as it goes.
//!
//! Nothing here touches the editor, the store or a file: the editor (Select mode) and clipboard.rs
//! call it.

use crate::prelude::*;
use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

// ---- the polygon ----

/// A closed lasso as a crossing table: for each pixel row its box meets, the x of every edge crossing
/// at the row's middle with the winding there after it. Inside = a non-zero winding (forgiving for a
/// loopy lasso: a figure 8's both loops are inside).
pub struct Lasso {
    y0: i32,
    rows: Vec<Vec<(f32, i32)>>,
    /// the points' box, whole px around them
    pub bounds: Rect,
}

/// Rows a lasso's table may have (a page is at most 2648 tall; points off the page are clamped).
pub const LASSO_ROWS_MAX: i32 = 8192;

/// The pixel rows edge a -> b may cross at their middles (first, last, unclamped) and its direction
/// (1 down, -1 up); None for a level edge. Lasso::new and the live preview (lasso_live.rs) both walk an
/// edge with this and edge_cross, so a winding the preview sums edge by edge is the table's, contribution
/// for contribution.
#[inline]
pub fn edge_rows(a: (f32, f32), b: (f32, f32)) -> Option<(i32, i32, i32)> {
    if a.1 == b.1 {
        return None;
    }
    let dir = if b.1 > a.1 { 1 } else { -1 };
    let (lo, hi) = (a.1.min(b.1), a.1.max(b.1));
    Some(((lo - 0.5).ceil() as i32, (hi - 0.5).floor() as i32, dir))
}

/// Where edge a -> b crosses the middle of pixel row r, or None when it does not (half-open in y, so a
/// vertex is crossed once). One f32 expression, the only one: see edge_rows.
#[inline]
pub fn edge_cross(a: (f32, f32), b: (f32, f32), r: i32) -> Option<f32> {
    let yr = r as f32 + 0.5;
    if (a.1 <= yr) == (b.1 <= yr) {
        return None;
    }
    Some(a.0 + (yr - a.1) * (b.0 - a.0) / (b.1 - a.1))
}

impl Lasso {
    /// The table of a lasso (page px), closed from its last point to its first. None for fewer than
    /// three points or no area.
    pub fn new(pts: &[(f32, f32)]) -> Option<Lasso> {
        if pts.len() < 3 || pts.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let ry0 = (y0.floor() as i32).max(-LASSO_ROWS_MAX);
        let ry1 = (y1.ceil() as i32).min(ry0 + LASSO_ROWS_MAX);
        if ry1 <= ry0 || x1 <= x0 {
            return None;
        }
        let mut rows: Vec<Vec<(f32, i32)>> = vec![Vec::new(); (ry1 - ry0) as usize];
        let n = pts.len();
        for k in 0..n {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            let Some((first, last, dir)) = edge_rows(a, b) else { continue };
            for r in first.max(ry0)..=last.min(ry1 - 1) {
                if let Some(x) = edge_cross(a, b, r) {
                    rows[(r - ry0) as usize].push((x, dir));
                }
            }
        }
        for row in rows.iter_mut() {
            row.sort_by(|p, q| p.0.total_cmp(&q.0));
            let mut w = 0;
            for c in row.iter_mut() {
                w += c.1;
                c.1 = w;
            }
        }
        let bounds = Rect { x: x0.floor() as i32, y: ry0, w: x1.ceil() as i32 - x0.floor() as i32, h: ry1 - ry0 };
        Some(Lasso { y0: ry0, rows, bounds })
    }
    /// The winding number at (x, y): one binary search in its row.
    pub fn winding(&self, x: f32, y: f32) -> i32 {
        if !x.is_finite() || !y.is_finite() {
            return 0;
        }
        let r = y.floor() as i64 - self.y0 as i64;
        if r < 0 || r >= self.rows.len() as i64 {
            return 0;
        }
        let row = &self.rows[r as usize];
        let k = row.partition_point(|c| c.0 < x);
        if k == 0 {
            0
        } else {
            row[k - 1].1
        }
    }
    pub fn inside(&self, x: f32, y: f32) -> bool {
        self.winding(x, y) != 0
    }
}

// ---- floors at the source ----

/// The index of the floor erase stroke i restores toward (its layer's marker), or -1 for the page start
/// (an ordinary erase stroke, and ink).
fn floor_index(p: &Page, f: Option<&FloorTable>, i: usize) -> i64 {
    match floor_of(p, f, i) {
        0 => -1,
        g => f.map_or(-1, |t| t.at[g as usize] as i64),
    }
}

/// Whether s is ink (tools 0 to 9 but the eraser).
pub fn stroke_is_ink(s: &Stroke) -> bool {
    !stroke_is_erase(s) && (s.tool.0 as u32) < TOOL_COUNT as u32
}

/// Whether s is one of pixel art's white runs (issue #406): white ink with the cells' tip, a white cell or the base
/// laid under gray ones. Though an erase stroke on the page, it is content, not an eraser (the owner, 2026-12-07):
/// the lasso selects it as it selects ink (lasso_enclosed, lasso_cut_plan, and the live preview), never carries it
/// as erasing with other ink (lasso_carried), and judges no ink hidden under it (Erasers), so a piece moves whole
/// and the ink it covered is there again where it was. Compaction keeps it and the ink it covers (page.rs
/// page_droppable). Plain white ink and the erasers stay erasers.
pub fn stroke_white_cells(s: &Stroke) -> bool {
    stroke_is_erase(s) && !is_floor_marker(s) && stroke_cells(s)
}

/// Whether s is what a lasso selects: ink, and pixel art's white runs (stroke_white_cells).
pub fn stroke_is_content(s: &Stroke) -> bool {
    stroke_is_ink(s) || stroke_white_cells(s)
}

// ---- enclosure: the visible spine ----

/// One sample of a stroke's spine: where, how much spine length it stands for, and the ink's radius.
#[derive(Clone, Copy)]
struct Sample {
    x: f32,
    y: f32,
    len: f32,
    r: f32,
}

pub fn dab_radius(s: &Stroke, q: &PenSample, dpi: f32) -> f32 {
    let (mut r, mut o) = (0.0, 0.0);
    brush_dab(stroke_render_tool(s), &s.params, q, dpi, &mut r, &mut o);
    // (a Spray stroke's ink is its blots, which land past the cloud's radius: issue #388)
    if stroke_render_tool(s) == TOOL_SPRAY {
        r *= spray_reach(stroke_tip(s));
    }
    r
}

/// A stroke's spine: its points (no length), and the middles of pieces at most 1 mm long along each
/// segment (each standing for its piece's length).
fn spine(s: &Stroke, dpi: f32) -> Vec<Sample> {
    let step = mm_to_px(1.0, dpi).max(1.0);
    let mut out = Vec::with_capacity(s.pts.len() * 2);
    for (k, q) in s.pts.iter().enumerate() {
        let r = dab_radius(s, q, dpi);
        out.push(Sample { x: q.x, y: q.y, len: 0.0, r });
        if let Some(b) = s.pts.get(k + 1) {
            let (dx, dy) = (b.x - q.x, b.y - q.y);
            let l = (dx * dx + dy * dy).sqrt();
            if l > 0.0 {
                let n = (l / step).ceil().clamp(1.0, 4096.0) as i32;
                for j in 0..n {
                    let t = (j as f32 + 0.5) / n as f32;
                    out.push(Sample { x: q.x + dx * t, y: q.y + dy * t, len: l / n as f32, r });
                }
            }
        }
    }
    out
}

fn seg_dist2(px: f32, py: f32, a: &PenSample, b: &PenSample) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((px - a.x) * dx + (py - a.y) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let (ex, ey) = (px - (a.x + dx * t), py - (a.y + dy * t));
    ex * ex + ey * ey
}

/// Whether erase stroke e hides sample q of an ink stroke entirely: its hard core (its dab radius less
/// the rim that fades out, less half a pixel) passes within q's ink radius of it. An estimate for
/// selection only, never for drawing. Each segment's core is its first point's (EraserCuts::core).
/// Erasers::hides gives the same answer, its cores measured once and most of its segments skipped by
/// their chunk's box; this is the rule written out, for the tests (Erasers::plain).
fn hides_plain(e: &Stroke, q: &Sample, dpi: f32, tests: &Cell<u64>) -> bool {
    if !rect_contains(rect_inflate(e.bbox, 1), q.x as i32, q.y as i32) {
        return false;
    }
    let rim = brush_rim(stroke_render_tool(e));
    let n = e.pts.len();
    for k in 0..n {
        let a = &e.pts[k];
        let b = &e.pts[if k + 1 < n { k + 1 } else { k }];
        let core = dab_radius(e, a, dpi) * (1.0 - rim) - 0.5 - q.r;
        if core <= 0.0 {
            continue;
        }
        tests.set(tests.get() + 1);
        if seg_dist2(q.x, q.y, a, b) <= core * core {
            return true;
        }
    }
    false
}

/// Segments of an erase stroke per chunk (EraserCuts).
const SEG_CHUNK: usize = 16;

/// What hides needs of one erase stroke, measured once: each point's core radius (its dab radius less the
/// rim, less half a pixel: hides' expression to the bit, less the sample's radius after), and its segments
/// in chunks of SEG_CHUNK, each with the box of their ends (x0, y0, x1, y1) and the largest core among them.
struct EraserCuts {
    core: Vec<f32>,
    chunks: Vec<[f32; 5]>,
    /// how far from its line its dabs can draw: its texture's largest radius and 2 px (what its box allows)
    reach: f32,
}

impl EraserCuts {
    fn measure(e: &Stroke, dpi: f32) -> EraserCuts {
        let reach = brush_max_radius(stroke_render_tool(e), stroke_tip(e), &e.params, dpi) + 2.0;
        let rim = brush_rim(stroke_render_tool(e));
        let core: Vec<f32> = e.pts.iter().map(|a| dab_radius(e, a, dpi) * (1.0 - rim) - 0.5).collect();
        let n = e.pts.len();
        let chunks = (0..n.div_ceil(SEG_CHUNK))
            .map(|c| {
                let (k0, k1) = (c * SEG_CHUNK, ((c + 1) * SEG_CHUNK).min(n));
                // (segment k runs from point k to point k + 1, the last one to itself)
                let ends = &e.pts[k0..(k1 + 1).min(n)];
                let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN, f32::MIN];
                for q in ends {
                    b = [b[0].min(q.x), b[1].min(q.y), b[2].max(q.x), b[3].max(q.y), b[4]];
                }
                b[4] = core[k0..k1].iter().fold(f32::MIN, |m, &c| m.max(c));
                b
            })
            .collect();
        EraserCuts { core, chunks, reach }
    }
}

/// The erase strokes of a page that may hide ink (markers aside), ascending (`at`), with what hides needs of
/// each measured the first time a stroke near it is judged (EraserCuts). The live preview judges each stroke
/// the lasso reaches, on the pen's path: hides measured every point's dab of every erase stroke near a
/// sample, for every sample, so a lasso over much erased ink spent about 5 times as long a batch as over a
/// like region, near the time after which the kernel drops pen events on the Kindle (issue #187). A sample
/// now meets only the segments whose chunk's box it is near, each core measured once.
#[derive(Default)]
pub struct Erasers {
    pub at: Vec<usize>,
    cuts: Vec<OnceCell<EraserCuts>>,
    /// every segment, every core measured afresh (the rule as written out: hides_plain), for the tests
    plain: bool,
    /// how many times a sample was held to a segment (the work, for the tests and the log)
    tests: Cell<u64>,
}

impl Erasers {
    /// The erase strokes of p that may hide ink (pixel art's white runs are content: stroke_white_cells).
    pub fn new(p: &Page) -> Erasers {
        let at: Vec<usize> = (0..p.strokes.len())
            .filter(|&j| stroke_is_erase(&p.strokes[j]) && !is_floor_marker(&p.strokes[j]) && !stroke_white_cells(&p.strokes[j]))
            .collect();
        Erasers { cuts: (0..at.len()).map(|_| OnceCell::new()).collect(), at, plain: false, tests: Cell::new(0) }
    }
    /// The same, judged by the rule written out (hides_plain): every segment of each, its core measured
    /// each time. For the tests, which hold the two to the same answers.
    pub fn plain(p: &Page) -> Erasers {
        Erasers { plain: true, ..Erasers::new(p) }
    }
    /// How many times a sample was held to a segment so far.
    pub fn tests(&self) -> u64 {
        self.tests.get()
    }
    /// Whether erase stroke at[k] of p hides sample q entirely (hides_plain's answer).
    fn hides(&self, p: &Page, k: usize, q: &Sample, dpi: f32) -> bool {
        let e = &p.strokes[self.at[k]];
        if self.plain {
            return hides_plain(e, q, dpi, &self.tests);
        }
        if !rect_contains(rect_inflate(e.bbox, 1), q.x as i32, q.y as i32) {
            return false;
        }
        let m = self.cuts[k].get_or_init(|| EraserCuts::measure(e, dpi));
        let n = e.pts.len();
        let mut tests = 0u64;
        let mut hit = false;
        'chunks: for (c, b) in m.chunks.iter().enumerate() {
            // (no core of the chunk's reaches past the sample's own radius; or the sample is further from the
            // box of its segments than the largest core, a pixel to spare for rounding: none of them hides it)
            let reach = b[4] - q.r;
            if reach.is_nan() || reach <= 0.0 {
                continue;
            }
            let reach = reach + 1.0;
            if q.x < b[0] - reach || q.x > b[2] + reach || q.y < b[1] - reach || q.y > b[3] + reach {
                continue;
            }
            for k in c * SEG_CHUNK..((c + 1) * SEG_CHUNK).min(n) {
                let core = m.core[k] - q.r;
                if core <= 0.0 {
                    continue;
                }
                tests += 1;
                let (a, b) = (&e.pts[k], &e.pts[if k + 1 < n { k + 1 } else { k }]);
                if seg_dist2(q.x, q.y, a, b) <= core * core {
                    hit = true;
                    break 'chunks;
                }
            }
        }
        self.tests.set(self.tests.get() + tests);
        hit
    }
    /// Whether any dab of erase stroke at[k] of p can draw within sample q's ink radius (and a pixel): where
    /// none reaches, the sample's ink is as it was drawn.
    fn reaches(&self, p: &Page, k: usize, q: &Sample, dpi: f32) -> bool {
        let e = &p.strokes[self.at[k]];
        let rr = q.r + 1.0;
        let b = rect_inflate(e.bbox, 1);
        if !(q.x + rr >= b.x as f32 && q.x - rr <= (b.x + b.w) as f32 && q.y + rr >= b.y as f32 && q.y - rr <= (b.y + b.h) as f32) {
            return false;
        }
        let m = self.cuts[k].get_or_init(|| EraserCuts::measure(e, dpi));
        let n = e.pts.len();
        let d = m.reach + rr;
        for (c, b) in m.chunks.iter().enumerate() {
            if q.x < b[0] - d - 1.0 || q.x > b[2] + d + 1.0 || q.y < b[1] - d - 1.0 || q.y > b[3] + d + 1.0 {
                continue;
            }
            for k in c * SEG_CHUNK..((c + 1) * SEG_CHUNK).min(n) {
                let (a, b) = (&e.pts[k], &e.pts[if k + 1 < n { k + 1 } else { k }]);
                if seg_dist2(q.x, q.y, a, b) <= d * d {
                    return true;
                }
            }
        }
        false
    }
}

/// The spine length under which a stroke is judged by the middle of what shows (i-dots, accents, short
/// crossbars), mm.
pub const LASSO_SHORT_MM: f32 = 1.5;
/// The share of a stroke's visible spine that must be inside the lasso.
pub const LASSO_SHARE: f32 = 0.5;

/// The samples a stroke is judged by (enclosure, at the lift and in the live preview alike): what shows of
/// it (its samples no later erase stroke in scope covers with its core), or its whole spine when nothing
/// shows. A long one (at least LASSO_SHORT_MM of judged spine) by its samples' lengths, fixed point
/// (1/LEN_ONE px), so "at least half inside" is decided on integers the same way everywhere; a short one by
/// one sample at the middle of its judged samples.
pub struct Judged {
    /// (x, y, length in 1/LEN_ONE px): the samples that carry length (a long stroke), or the one middle
    pub samples: Vec<(f32, f32, u32)>,
    /// the lengths' sum (a long stroke), 1 for a short one
    pub total: u64,
    pub long: bool,
}

/// Fixed-point lengths: px * LEN_ONE.
pub const LEN_ONE: f32 = 64.0;

impl Judged {
    /// Whether a stroke whose samples inside the lasso carry `inside` (Judged's units) is enclosed.
    #[inline]
    pub fn decide(&self, inside: u64) -> bool {
        if self.long {
            inside * 2 >= self.total
        } else {
            inside > 0
        }
    }
}

/// The erase strokes of p that may hide ink (markers aside), ascending, for judging its ink (Erasers).
pub fn page_erasers(p: &Page) -> Erasers {
    Erasers::new(p)
}

/// What shows of an ink stroke under its erasing, as runs of its spine in order, each sample (x, y, the
/// ink's radius there), page px: what the selection's halo is drawn along (issue #187). Empty when nothing
/// of it shows.
pub type VisibleRuns = Vec<Vec<(f32, f32, f32)>>;

/// Ink stroke s, standing at index i of p (the stroke there, or an exact-area piece of it), as the lasso
/// sees it: its spine, and which of its samples a later erase stroke in scope hides (hides), None when
/// none reaches it.
struct Seen {
    all: Vec<Sample>,
    hidden: Option<Vec<bool>>,
}

/// The erase strokes after index i of p whose box meets ink stroke s's and whose floor is before i (those that
/// may take its ink away: an erase stroke scoped to a floor after it restores it), by their place in erasers.at.
fn near_erasers(p: &Page, f: Option<&FloorTable>, s: &Stroke, i: usize, erasers: &Erasers) -> Vec<usize> {
    let after = erasers.at.partition_point(|&j| j <= i);
    (after..erasers.at.len())
        .filter(|&k| {
            let j = erasers.at[k];
            rect_overlaps(p.strokes[j].bbox, s.bbox) && floor_index(p, f, j) < i as i64
        })
        .collect()
}

fn seen(p: &Page, f: Option<&FloorTable>, s: &Stroke, i: usize, dpi: f32, erasers: &Erasers) -> Seen {
    let all = spine(s, dpi);
    if all.is_empty() {
        return Seen { all, hidden: None };
    }
    let near = near_erasers(p, f, s, i, erasers);
    let hidden = (!near.is_empty()).then(|| all.iter().map(|q| near.iter().any(|&k| erasers.hides(p, k, q, dpi))).collect());
    Seen { all, hidden }
}

impl Seen {
    /// Judged: what shows of it, or its whole spine when nothing shows. None with no spine.
    fn judged(&self, dpi: f32) -> Option<Judged> {
        let all = &self.all;
        if all.is_empty() {
            return None;
        }
        let vis: Vec<Sample> = match &self.hidden {
            None => all.clone(),
            Some(h) => all.iter().zip(h).filter(|(_, &hid)| !hid).map(|(q, _)| *q).collect(),
        };
        let judged = if vis.is_empty() { all } else { &vis };
        let fx = |len: f32| (len * LEN_ONE).round() as u32;
        let total: u64 = judged.iter().map(|q| fx(q.len) as u64).sum();
        if total >= (mm_to_px(LASSO_SHORT_MM, dpi) * LEN_ONE).ceil() as u64 {
            let samples = judged.iter().filter(|q| fx(q.len) > 0).map(|q| (q.x, q.y, fx(q.len))).collect();
            return Some(Judged { samples, total, long: true });
        }
        let n = judged.len() as f32;
        let (cx, cy) = judged.iter().fold((0.0f32, 0.0f32), |a, q| (a.0 + q.x / n, a.1 + q.y / n));
        Some(Judged { samples: vec![(cx, cy, 1)], total: 1, long: false })
    }

    /// None when no sample is hidden (the stroke shows whole), else the runs of samples that show.
    fn visible(&self) -> Option<VisibleRuns> {
        runs_of(&self.all, self.hidden.as_deref()?)
    }
}

/// The runs of samples `all` that are not hidden, in order; None when none is.
fn runs_of(all: &[Sample], hidden: &[bool]) -> Option<VisibleRuns> {
    if !hidden.iter().any(|&x| x) {
        return None;
    }
    let mut runs: VisibleRuns = Vec::new();
    let mut cur = Vec::new();
    for (q, &hid) in all.iter().zip(hidden) {
        if hid {
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push((q.x, q.y, q.r));
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    Some(runs)
}

/// Ink stroke i of p as the lasso judges it (Judged); None when it has no spine.
pub fn judged_samples(p: &Page, f: Option<&FloorTable>, i: usize, dpi: f32, erasers: &Erasers) -> Option<Judged> {
    seen(p, f, &p.strokes[i], i, dpi, erasers).judged(dpi)
}

/// What shows of ink stroke s standing at index i of p (the stroke there, or an exact-area piece of it)
/// under the erase strokes after it in scope, by the estimate the lasso judges by (a sample counts as erased
/// only when one erase stroke's hard core covers the whole width of its ink): None when none of them hides any
/// of its spine, else the runs that show (empty: nothing shows). Copy's pruning (stroke_visible); the halo
/// goes by the page as drawn (stroke_shown_runs).
pub fn stroke_visible_runs(p: &Page, f: Option<&FloorTable>, s: &Stroke, i: usize, dpi: f32, erasers: &Erasers) -> Option<VisibleRuns> {
    seen(p, f, s, i, dpi, erasers).visible()
}

/// The page as drawn, to tell what shows of a stroke by (stroke_shown_runs): its canvas (paper and ink at page
/// size, page px) and its paper alone (the same size, rows `paper_stride` apart). Ink shows near a place when the
/// pixels there darker than the paper by more than `shows` levels are, by the levels past that, `mass` darker
/// in all: a faint pixel or two left by an eraser's soft rim does not.
pub struct Drawn<'a> {
    pub canvas: &'a Canvas,
    pub paper: &'a [u8],
    pub paper_stride: i32,
    pub shows: i32,
    pub mass: i32,
}

/// How far apart the places a stroke's halo is judged at are between two samples of its spine that both show, px
/// (stroke_shown_runs): the spine's samples may be up to a millimetre apart, and a cut by a small eraser, its hard
/// core a few pixels across, could pass between two of them.
const SHOWN_STEP: f32 = 2.0;
/// Half the width of the strip across a stroke a place is judged by, px (ink_shows): with places SHOWN_STEP apart,
/// the strips of a stretch meet.
const ACROSS_HALF: f32 = 1.0;
/// How a place is looked at (ink_shows): the strip's half width along the stroke, and the least radius of the disc
/// around a sample of its spine, px.
#[derive(Clone, Copy)]
struct Look {
    along: f32,
    near: f32,
}
/// A stroke drawn in grays: the strip ACROSS_HALF wide each way, the disc the ink's own.
const LOOK_PLAIN: Look = Look { along: ACROSS_HALF, near: 0.0 };
/// A stroke drawn in dots (Gray ink at Dots, #418: brush.rs dots_black): its ink is the black pixels of an 8x8 ordered
/// dither, and a light gray's are a few of each 64, columns and rows apart. A strip two pixels wide, or the disc of a
/// thin stroke, could hold none of them where the ink is whole (issue #427: the highlighter on one screen of seven, a
/// stroke's screen chosen by its seed), and a place where erasing reaches was judged erased there: a run of a few
/// pixels was left beside the cut, its band over the cut. Eight pixels along the stroke, and a disc nine across, take
/// every column and row of the dither, so whole ink shows wherever it is looked at.
const LOOK_DOTS: Look = Look { along: 4.0, near: 4.5 };

/// Whether ink stroke s is drawn in dots now (Gray ink at Dots, #418), as the page's renderer draws it (page.rs
/// stroke_dots, with the tip it is drawn with): the page canvas the halo is judged by is drawn under the same setting.
fn stroke_drawn_in_dots(s: &Stroke) -> bool {
    gray_ink() == GrayInk::Dots && stroke_may_be_dots(s)
}

/// A place a stroke's halo is judged at (stroke_shown_runs): one of its spine's samples, or one between two of
/// them; with the spine's direction there (a unit vector), or none where the spine does not move (a dot).
#[derive(Clone, Copy)]
struct Place {
    q: Sample,
    dir: Option<(f32, f32)>,
    /// one of the spine's own samples (an exact-area preview finds its judged samples among them by place)
    spine: bool,
}

/// A stroke's spine samples (`all`) as places, each with the direction of the spine through it: from where it
/// was SHOWN_STEP before to where it is SHOWN_STEP after, along it (a slow pen's samples are a fraction of a
/// pixel apart).
fn spine_places(all: &[Sample]) -> Vec<Place> {
    let n = all.len();
    let mut along = Vec::with_capacity(n);
    let mut t = 0.0f32;
    for k in 0..n {
        if k > 0 {
            let (a, b) = (&all[k - 1], &all[k]);
            t += ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        }
        along.push(t);
    }
    let (mut lo, mut hi) = (0, 0);
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        while lo + 1 < k && along[lo + 1] <= along[k] - SHOWN_STEP {
            lo += 1;
        }
        hi = hi.max(k);
        while hi + 1 < n && along[hi] < along[k] + SHOWN_STEP {
            hi += 1;
        }
        let (a, b) = (&all[lo.min(k)], &all[hi]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l = (dx * dx + dy * dy).sqrt();
        let dir = (l >= 0.5 && l.is_finite()).then(|| (dx / l, dy / l));
        out.push(Place { q: all[k], dir, spine: true });
    }
    out
}

/// The places between spine samples a and b (next to each other), at most SHOWN_STEP apart along the stretch,
/// their ink radius going from a's to b's: none when the stretch is that short, or `reached` says no erasing
/// reaches any of it.
fn places_between(a: &Sample, b: &Sample, reached: &dyn Fn(&Sample) -> bool) -> Vec<Place> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l = (dx * dx + dy * dy).sqrt();
    // (the whole stretch: any place along it is within half its length of its middle)
    if !(l > SHOWN_STEP && l.is_finite()) || !reached(&Sample { x: a.x + dx * 0.5, y: a.y + dy * 0.5, len: 0.0, r: a.r.max(b.r) + l * 0.5 }) {
        return Vec::new();
    }
    let m = (l / SHOWN_STEP).ceil().min(4096.0) as i32;
    (1..m)
        .map(|j| {
            let t = j as f32 / m as f32;
            Place { q: Sample { x: a.x + dx * t, y: a.y + dy * t, len: 0.0, r: a.r + (b.r - a.r) * t }, dir: Some((dx / l, dy / l)), spine: false }
        })
        .collect()
}

/// What shows of ink stroke s standing at index i of p (the stroke there, or an exact-area piece of it) as the
/// page draws it (d): what the selection's halo goes along (issue #187). None when no erase stroke after it in
/// scope reaches it or none takes any of it away (it shows whole), else the runs of its spine that show (empty:
/// nothing does). It is judged at its spine's samples, and, between two that both show where erasing reaches,
/// at places SHOWN_STEP or less apart (places_between). A place shows where no dab of those erase strokes reaches
/// its ink; where one hides it by the estimate (stroke_visible_runs) it does not; anywhere else it shows when the
/// page shows ink across the stroke there (any pixel of a strip through it square to the spine, the ink's radius
/// each way and a pixel along) and, at a sample of the spine, near it (the pixels within its ink's radius, as dark
/// as one black pixel in all: a faint pixel or two an eraser's soft rim leaves is not ink), leaving out the pixels
/// one of those erase strokes covers with its hard core, where none of its ink is left (ink drawn there after the
/// erasing, or under a scoped floor, is another stroke's) (ink_shows). Ink drawn in dots (Gray ink at Dots) is looked
/// at over its dither's whole period: four pixels along each way, and a disc nine across at least (LOOK_DOTS). So ink
/// erased by several passes of a small eraser, by a pass wider than one but not the other, by passes a resize moved
/// apart, or cut across by a pass narrower than the ink is wide (nothing shows across the stroke in the cut, though its
/// ink either side is within the ink's radius of the cut's middle) is judged by what the page shows, as the page
/// renderer erased it.
pub fn stroke_shown_runs(p: &Page, f: Option<&FloorTable>, s: &Stroke, i: usize, dpi: f32, erasers: &Erasers, d: &Drawn) -> Option<VisibleRuns> {
    let c = d.canvas;
    // (a Spray stroke's ink is a cloud with gaps by design, so "ink across the stroke here" says nothing of it: the
    // erasers' reach decides, the estimate's way; it is judged whole anyway, stroke_cuttable)
    if stroke_render_tool(s) == TOOL_SPRAY {
        return stroke_visible_runs(p, f, s, i, dpi, erasers);
    }
    if c.w <= 0 || c.h <= 0 || d.paper_stride < c.w || c.px.len() < (c.h * c.stride) as usize || d.paper.len() < (c.h * d.paper_stride) as usize {
        return stroke_visible_runs(p, f, s, i, dpi, erasers); // (no page to go by: the estimate)
    }
    let near = near_erasers(p, f, s, i, erasers);
    if near.is_empty() {
        return None;
    }
    let covered = |x: f32, y: f32| {
        let q = Sample { x, y, len: 0.0, r: 0.0 };
        near.iter().any(|&k| erasers.hides(p, k, &q, dpi))
    };
    let reached = |q: &Sample| q.x.is_finite() && q.y.is_finite() && near.iter().any(|&k| erasers.reaches(p, k, q, dpi));
    // (a sample: near it, within its ink's radius, as dark as one black pixel in all, and across it, any pixel of
    // its strip; a place between samples: across it)
    // (ink drawn in dots looked at over the dither's whole period)
    let look = if stroke_drawn_in_dots(s) { LOOK_DOTS } else { LOOK_PLAIN };
    let judge = |w: &Place| reached(&w.q) && (near.iter().any(|&k| erasers.hides(p, k, &w.q, dpi)) || !ink_shows(d, &w.q, w.dir, look, &covered, if w.spine { d.mass } else { 0 }));
    let samples = spine_places(&spine(s, dpi));
    let shown: Vec<bool> = samples.iter().map(|w| !judge(w)).collect();
    // between two samples that both show, places close enough that a cut passing between them has one inside it
    // (beside a sample that does not show, end_at_ink finds where the ink stops)
    let mut places = Vec::with_capacity(samples.len());
    let mut hidden = Vec::with_capacity(samples.len());
    for k in 0..samples.len() {
        places.push(samples[k]);
        hidden.push(!shown[k]);
        if k + 1 < samples.len() && shown[k] && shown[k + 1] {
            for w in places_between(&samples[k].q, &samples[k + 1].q, &reached) {
                hidden.push(judge(&w));
                places.push(w);
            }
        }
    }
    if !hidden.iter().any(|&h| h) {
        return None;
    }
    // a run beside what is hidden ends where its ink stops, less the ink's radius, as a stroke's own end does: the
    // halo's band reaches that far past it, and from a place whose ink only meets the edge of an erased gap it
    // stood that much further in (a narrow gap, a small eraser's, looked bridged)
    // (at its centre, whatever the ink: in dots the walk goes on to the first dot there, further from the gap)
    let centre = |x: f32, y: f32| ink_shows(d, &Sample { x, y, len: 0.0, r: 1.0 }, None, LOOK_PLAIN, &covered, d.mass);
    let at = |w: &Place| (w.q.x, w.q.y);
    let mut out: VisibleRuns = Vec::new();
    let mut k = 0;
    while k < places.len() {
        if hidden[k] {
            k += 1;
            continue;
        }
        let a = k;
        while k < places.len() && !hidden[k] {
            k += 1;
        }
        let b = k - 1;
        // (the spine's samples, and the run's ends: the places between lie on the spine's line between them)
        let mut run: Vec<(f32, f32, f32)> = (a..=b).filter(|&j| j == a || j == b || places[j].spine).map(|j| (places[j].q.x, places[j].q.y, places[j].q.r)).collect();
        if b + 1 < places.len() {
            run = end_at_ink(run, at(&places[b + 1]), &centre);
        }
        if a > 0 {
            run.reverse();
            run = end_at_ink(run, at(&places[a - 1]), &centre);
            run.reverse();
        }
        out.push(run);
    }
    Some(out)
}

/// A run (in order, the hidden place `past` after its last sample) ended where its ink stops, less the ink's
/// radius there: walking from `past` back along it a pixel at a time to the first place with ink at its centre
/// (`centre`), then the radius further, the samples beyond that dropped and the place reached its last. As it was
/// when no place along it has ink at its centre (a stretch whose middle an eraser took, its edges left), or when
/// that leaves nothing of it.
fn end_at_ink(run: Vec<(f32, f32, f32)>, past: (f32, f32), centre: &dyn Fn(f32, f32) -> bool) -> Vec<(f32, f32, f32)> {
    let r = run.last().map_or(0.0, |q| q.2);
    let (mut found, mut left, mut from) = (centre(past.0, past.1), r, past);
    for j in (0..run.len()).rev() {
        // (the leg from the place after sample j, or `past`, back to sample j)
        let to = (run[j].0, run[j].1);
        let l = ((to.0 - from.0).powi(2) + (to.1 - from.1).powi(2)).sqrt();
        let steps = l.ceil().max(1.0) as i32;
        for st in 1..=steps {
            let f = st as f32 / steps as f32;
            let at = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            if found {
                left -= l / steps as f32;
            } else {
                found = centre(at.0, at.1);
            }
            if found && left <= 0.0 {
                let mut out = run[..=j].to_vec();
                if st < steps {
                    out.push((at.0, at.1, r));
                }
                return out;
            }
        }
        from = to;
    }
    run
}

/// Whether the page drawn (d) shows ink at sample q, counting pixels darker than the paper by more than `d.shows`
/// levels, those `covered` leaves out aside: near it, with `mass` above 0 (the pixels whose centres are within q's
/// ink radius and half a pixel of it, or look.near if that is more, by the levels past that, `mass` darker in all),
/// and across it, with the spine's direction there (`dir`: any such pixel within the ink's radius and half a pixel of
/// q and within look.along of the line through it square to that direction: the ink across the stroke at q, not its
/// ink either side of a cut narrower than the ink is wide); both when both are asked. One pass over the pixels for
/// the two.
fn ink_shows(d: &Drawn, q: &Sample, dir: Option<(f32, f32)>, look: Look, covered: &dyn Fn(f32, f32) -> bool, mass: i32) -> bool {
    let c = d.canvas;
    let rr = q.r + 0.5;
    let rd = rr.max(look.near);
    let along = look.along;
    let near = mass > 0;
    // (how far it looks each way: the disc's box, the strip's, or both)
    let (mut hx, mut hy) = if near { (rd, rd) } else { (0.0f32, 0.0f32) };
    if let Some((ux, uy)) = dir {
        hx = hx.max(uy.abs() * rr + ux.abs() * along);
        hy = hy.max(ux.abs() * rr + uy.abs() * along);
    }
    let (x0, x1) = (((q.x - hx).floor() as i32).max(0), ((q.x + hx).ceil() as i32).min(c.w - 1));
    let (y0, y1) = (((q.y - hy).floor() as i32).max(0), ((q.y + hy).ceil() as i32).min(c.h - 1));
    let (mut seen, mut across) = (0, dir.is_none());
    // (the pixel under q first, in the strip and the disc both: where it shows ink, as along most of a stroke, the
    // look across ends there, and the disc's ends as soon as it has its mass)
    let (qx, qy) = (q.x.floor() as i32, q.y.floor() as i32);
    if !across && qx >= 0 && qy >= 0 && qx < c.w && qy < c.h {
        let dark = d.paper[(qy * d.paper_stride + qx) as usize] as i32 - c.px[(qy * c.stride + qx) as usize] as i32 - d.shows;
        across = dark > 0 && !covered(qx as f32 + 0.5, qy as f32 + 0.5);
        if across && !near {
            return true;
        }
    }
    for y in y0..=y1 {
        let (row, prow) = ((y * c.stride) as usize, (y * d.paper_stride) as usize);
        let cy = y as f32 + 0.5;
        for x in x0..=x1 {
            let cx = x as f32 + 0.5;
            let (vx, vy) = (cx - q.x, cy - q.y);
            // (what this pixel could still count for)
            let in_disc = near && seen < mass && vx * vx + vy * vy <= rd * rd;
            let in_strip = !across && dir.is_some_and(|(ux, uy)| (vx * ux + vy * uy).abs() <= along && (vy * ux - vx * uy).abs() <= rr);
            if !in_disc && !in_strip {
                continue;
            }
            let dark = d.paper[prow + x as usize] as i32 - c.px[row + x as usize] as i32 - d.shows;
            if dark > 0 && !covered(cx, cy) {
                if in_disc {
                    seen += dark;
                }
                across |= in_strip;
                if across && seen >= mass {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether the lasso encloses ink stroke i of p: at least half its judged spine inside; a short one (under
/// LASSO_SHORT_MM visible) by the middle of its judged samples (judged_samples).
fn encloses(p: &Page, f: Option<&FloorTable>, i: usize, l: &Lasso, dpi: f32, erasers: &Erasers) -> bool {
    let Some(j) = judged_samples(p, f, i, dpi, erasers) else { return false };
    let inside: u64 = j.samples.iter().filter(|q| l.inside(q.0, q.1)).map(|q| q.2 as u64).sum();
    j.decide(inside)
}

pub fn stroke_length(s: &Stroke) -> f32 {
    s.pts.windows(2).map(|w| ((w[1].x - w[0].x).powi(2) + (w[1].y - w[0].y).powi(2)).sqrt()).sum()
}

/// What a lasso selected on a page: ink strokes (ascending indices) and links (indices into the link
/// list given to lasso_select).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub strokes: Vec<usize>,
    pub links: Vec<usize>,
    pub zlinks: Vec<usize>,
}

/// The ink and links lasso l selects on page p, whose links (page pid's) are `links`. A link comes
/// along when half of an 8 x 8 grid over its area (inside its outline, if it is a closed one) is in the
/// lasso, or when every ink stroke whose box's middle is in its area is selected (at least one), or,
/// for a link with no area (its ink's own box), when at least half its ink's length is: then all of its
/// strokes join the selection.
pub fn lasso_select(p: &Page, links: &[NavLink], l: &Lasso, dpi: f32) -> Selection {
    lasso_select_from(p, links, l, lasso_enclosed(p, l, dpi))
}

/// Which ink strokes of p lasso l encloses, before the links' rules (one flag per stroke), pixel art's white runs
/// judged as ink (stroke_is_content).
pub fn lasso_enclosed(p: &Page, l: &Lasso, dpi: f32) -> Vec<bool> {
    let floors = page_floors(p);
    let f = floors.as_deref();
    let erasers = page_erasers(p);
    let mut on = vec![false; p.strokes.len()];
    for i in 0..p.strokes.len() {
        let s = &p.strokes[i];
        if stroke_is_content(s) && !s.pts.is_empty() && rect_overlaps(s.bbox, l.bounds) && encloses(p, f, i, l, dpi, &erasers) {
            on[i] = true;
        }
    }
    on
}

/// lasso_select given the enclosed ink (lasso_enclosed, or the live preview's same answer): the links'
/// rules, then the selection.
pub fn lasso_select_from(p: &Page, links: &[NavLink], l: &Lasso, mut on: Vec<bool>) -> Selection {
    on.resize(p.strokes.len(), false);
    let mut sel_links = Vec::new();
    for (k, link) in links.iter().enumerate() {
        let carried = if link.has_area {
            let a = link.area;
            let pts = link.outline.points(a, a);
            let closed = link.outline.n > 0 && link.outline.closed;
            let (mut n, mut inside) = (0, 0);
            for gy in 0..8 {
                for gx in 0..8 {
                    let x = a.x as f32 + (gx as f32 + 0.5) * a.w as f32 / 8.0;
                    let y = a.y as f32 + (gy as f32 + 0.5) * a.h as f32 / 8.0;
                    if closed && pts.len() >= 3 && !link.outline.hit(a, a, x, y, 0.0) {
                        continue;
                    }
                    n += 1;
                    inside += l.inside(x, y) as i32;
                }
            }
            let by_area = n > 0 && inside * 2 >= n;
            let mut any = false;
            let mut all = true;
            for i in 0..p.strokes.len() {
                let s = &p.strokes[i];
                if stroke_is_ink(s) && rect_contains(a, s.bbox.x + s.bbox.w / 2, s.bbox.y + s.bbox.h / 2) {
                    any = true;
                    all &= on[i];
                }
            }
            by_area || (any && all)
        } else {
            let mine: Vec<usize> = (0..p.strokes.len()).filter(|&i| stroke_is_ink(&p.strokes[i]) && p.strokes[i].seed == link.seed).collect();
            let total: f32 = mine.iter().map(|&i| stroke_length(&p.strokes[i]).max(1.0)).sum();
            let picked: f32 = mine.iter().filter(|&&i| on[i]).map(|&i| stroke_length(&p.strokes[i]).max(1.0)).sum();
            let go = !mine.is_empty() && picked * 2.0 >= total;
            // all or nothing
            for &i in &mine {
                on[i] = go;
            }
            go
        };
        if carried {
            sel_links.push(k);
        }
    }
    Selection { strokes: (0..on.len()).filter(|&i| on[i]).collect(), links: sel_links, zlinks: Vec::new() }
}

/// Which Zotero references are selected: when center is inside the lasso OR >= 20 of 64 grid cells (8x8) are inside.
pub fn lasso_select_zlinks(zlinks: &[crate::zotero_bridge::ZoteroRef], l: &Lasso) -> Vec<usize> {
    let mut out = Vec::new();
    for (k, z) in zlinks.iter().enumerate() {
        let a = z.area;
        let cx = a.x as f32 + a.w as f32 / 2.0;
        let cy = a.y as f32 + a.h as f32 / 2.0;
        let center_in = l.inside(cx, cy);
        let mut inside_cells = 0;
        for gy in 0..8 {
            for gx in 0..8 {
                let x = a.x as f32 + (gx as f32 + 0.5) * a.w as f32 / 8.0;
                let y = a.y as f32 + (gy as f32 + 0.5) * a.h as f32 / 8.0;
                if l.inside(x, y) {
                    inside_cells += 1;
                }
            }
        }
        if center_in || inside_cells >= 20 {
            out.push(k);
        }
    }
    out
}

pub fn lasso_select_with_zlinks(p: &Page, links: &[NavLink], zlinks: &[crate::zotero_bridge::ZoteroRef], l: &Lasso, dpi: f32) -> Selection {
    let mut sel = lasso_select_from(p, links, l, lasso_enclosed(p, l, dpi));
    sel.zlinks = lasso_select_zlinks(zlinks, l);
    sel
}

/// Whether any ink stroke of p is visible at all under its erase strokes (for Copy and Cut, which leave
/// out of the clipboard selected ink that is entirely erased: erased content should not travel). By the
/// same estimate as the selection: conservative, a stroke counts as erased only when every sample of its
/// spine is under some erase stroke's hard core.
pub fn stroke_visible(p: &Page, i: usize, dpi: f32) -> bool {
    let floors = page_floors(p);
    stroke_visible_runs(p, floors.as_deref(), &p.strokes[i], i, dpi, &page_erasers(p)).is_none_or(|r| !r.is_empty())
}

// ---- which erase strokes go with the ink ----

/// The tiles (MASK_TILE px, numbered row by row on a w x h page) a dry run of s's brush draws into.
pub fn stroke_tiles(s: &Stroke, dpi: f32, w: i32, h: i32) -> Vec<u32> {
    let mut on = tiles_new(w, h);
    stroke_tiles_mark(&mut on, s, dpi, w, h);
    tiles_listed(&on)
}

/// One mark per MASK_TILE tile of a w x h page, numbered row by row, none set: what stroke_tiles_mark sets, so the
/// tiles of any number of points and strokes take as many bytes as the page has tiles.
fn tiles_new(w: i32, h: i32) -> Vec<bool> {
    let (cols, rows) = ((w.max(0) + MASK_TILE - 1) / MASK_TILE, (h.max(0) + MASK_TILE - 1) / MASK_TILE);
    vec![false; cols as usize * rows as usize]
}

/// The tiles set in `on` (tiles_new's), ascending.
fn tiles_listed(on: &[bool]) -> Vec<u32> {
    on.iter().enumerate().filter(|&(_, &o)| o).map(|(k, _)| k as u32).collect()
}

/// Sets in `on` (tiles_new(w, h)'s) the tiles a dry run of s's brush draws into (stroke_tiles).
fn stroke_tiles_mark(on: &mut [bool], s: &Stroke, dpi: f32, w: i32, h: i32) {
    let page = Rect { x: 0, y: 0, w, h };
    if (s.tool.0 as u32) >= TOOL_COUNT as u32 || w <= 0 || h <= 0 || !rect_overlaps(s.bbox, page) {
        return;
    }
    let mut none = Canvas { px: Vec::new(), w, h, stride: w, clip: page };
    let mut b = BrushState::default();
    stroke_brush_begin(&mut b, s, dpi, None, 0, 0, 0);
    b.dry = true;
    let cols = (w + MASK_TILE - 1) / MASK_TILE;
    for q in &s.pts {
        let r = rect_intersect(brush_add(&mut b, &mut none, q), page);
        if rect_is_empty(r) {
            continue;
        }
        for ty in r.y / MASK_TILE..=(r.y + r.h - 1) / MASK_TILE {
            let row = (ty * cols) as usize;
            on[row + (r.x / MASK_TILE) as usize..=row + ((r.x + r.w - 1) / MASK_TILE) as usize].fill(true);
        }
    }
}

fn meet(a: &[u32], b: &[u32]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return true,
        }
    }
    false
}

/// The erase strokes that go with selected ink `sel` (ascending): every one (markers aside) that came
/// after some selected stroke whose index is after its floor, whose box meets that stroke's, and whose
/// dabs' tiles meet its tiles. Carrying one too many is harmless: over no group ink it restores pixels
/// already at its floor. Pixel art's white runs are never carried: they are content, selected or not as ink is
/// (stroke_white_cells).
pub fn lasso_carried(p: &Page, sel: &[usize], dpi: f32) -> Vec<usize> {
    let Some(&first) = sel.first() else { return Vec::new() };
    let floors = page_floors(p);
    let f = floors.as_deref();
    let mut tiles: HashMap<usize, Vec<u32>> = HashMap::new();
    let mut out = Vec::new();
    for e in first + 1..p.strokes.len() {
        let es = &p.strokes[e];
        if !stroke_is_erase(es) || is_floor_marker(es) || stroke_white_cells(es) {
            continue;
        }
        let fe = floor_index(p, f, e);
        let mut et: Option<Vec<u32>> = None;
        let mut go = false;
        for &s in sel {
            if s >= e {
                break;
            }
            if (s as i64) <= fe || !rect_overlaps(es.bbox, p.strokes[s].bbox) {
                continue;
            }
            let st = tiles.entry(s).or_insert_with(|| stroke_tiles(&p.strokes[s], dpi, p.w, p.h));
            let et = et.get_or_insert_with(|| stroke_tiles(es, dpi, p.w, p.h));
            if meet(st, et) {
                go = true;
                break;
            }
        }
        if go {
            out.push(e);
        }
    }
    out
}

// ---- the group ----

/// A group lifted from a page: its strokes in their page order, at the page's coordinates, with the
/// erase strokes that go with them scoped to floors exactly as on a page (a marker before each floor's
/// place in the group, its layer on its erase strokes: group-local numbers from 1), its carried links,
/// and its box (ink and link areas).
#[derive(Clone, Debug, Default)]
pub struct Group {
    /// the source page's size
    pub w: i32,
    pub h: i32,
    pub strokes: Vec<Box<Stroke>>,
    /// carried links, at the source's coordinates, with their own seeds (pid: the source page)
    pub links: Vec<NavLink>,
    pub zlinks: Vec<crate::zotero_bridge::ZoteroRef>,
    /// the box of its ink and link areas, on the source page
    pub box_: Rect,
    /// where it came from: the notebook's id and the page id (for cross-notebook targets and the
    /// offset of a paste on its own page)
    pub src_nb: String,
    pub src_pid: u32,
    /// how many of its strokes are ink, and erase strokes carried with it
    pub ink: usize,
    pub carried: usize,
}

fn copy_stroke(s: &Stroke) -> Box<Stroke> {
    Box::new(s.clone())
}

/// Lifts selected ink `sel` (ascending) of p with the erase strokes that go with it (lasso_carried), and
/// the links given (already chosen by lasso_select, at p's coordinates). Each distinct floor of the
/// carried erase strokes (the page start for ordinary ones) is one floor of the group, placed before the
/// first group stroke that came after it; so each carried erase stroke takes away, in the group, exactly
/// the group's ink it took away on the page.
pub fn lasso_lift(p: &Page, sel: &[usize], links: Vec<NavLink>, dpi: f32) -> Group {
    lasso_lift_with_zlinks(p, sel, links, Vec::new(), dpi)
}

/// lasso_lift with carried Zotero references.
pub fn lasso_lift_with_zlinks(p: &Page, sel: &[usize], links: Vec<NavLink>, zlinks: Vec<crate::zotero_bridge::ZoteroRef>, dpi: f32) -> Group {
    let carried = lasso_carried(p, sel, dpi);
    let floors = page_floors(p);
    let f = floors.as_deref();
    let mut order: Vec<usize> = sel.iter().chain(carried.iter()).copied().collect();
    order.sort_unstable();
    order.dedup();
    // the floors (source indices, -1 the page start), in order, each with its group-local layer
    let mut fl: Vec<i64> = carried.iter().map(|&e| floor_index(p, f, e)).collect();
    fl.sort_unstable();
    fl.dedup();
    let layer_of = |fe: i64| -> u8 { (fl.iter().position(|&x| x == fe).unwrap_or(0) + 1).min(255) as u8 };
    let mut strokes: Vec<Box<Stroke>> = Vec::with_capacity(order.len() + fl.len());
    let mut next_floor = 0;
    for &i in &order {
        while next_floor < fl.len() && fl[next_floor] < i as i64 {
            strokes.push(floor_marker_new(layer_of(fl[next_floor])));
            next_floor += 1;
        }
        let mut c = copy_stroke(&p.strokes[i]);
        if stroke_is_erase(&c) && sel.binary_search(&i).is_ok() {
            // (pixel art's white runs, selected as content, issue #406: on no floor, they paint white over what lies
            // under them wherever the piece goes)
            c.ext[1] = 0;
        } else if stroke_is_erase(&c) {
            c.ext[1] = layer_of(floor_index(p, f, i));
        } else {
            c.ext[1] = 0;
        }
        strokes.push(c);
    }
    let page = Rect { x: 0, y: 0, w: p.w, h: p.h };
    let mut box_ = RECT_EMPTY;
    for &i in sel {
        box_ = rect_union(box_, p.strokes[i].bbox);
    }
    for l in &links {
        if l.has_area {
            box_ = rect_union(box_, l.area);
        }
    }
    for z in &zlinks {
        box_ = rect_union(box_, z.area);
    }
    Group {
        w: p.w,
        h: p.h,
        strokes,
        links,
        zlinks,
        box_: rect_intersect(box_, page),
        src_nb: p.nb.as_str().to_string(),
        src_pid: 0,
        ink: sel.len(),
        carried: carried.len(),
    }
}

// ---- seeds ----

/// The next seed after `want` that `taken` does not hold, by nav_new_seed's step.
pub fn fresh_seed(taken: &HashSet<u32>, mut want: u32) -> u32 {
    for _ in 0..4096 {
        want = want.wrapping_mul(2654435761).wrapping_add(0x9e3779b9);
        if !taken.contains(&want) {
            break;
        }
    }
    want
}

/// The seeds a group's ink and links take on page dst, whose links are dst_links: (ink seed map, link
/// seed map), each from the group's seed to the new one.
///
/// - Links: a move on its own page keeps each link's seed (`keep_links`); a paste gives each a fresh one,
///   unique on the page and in the paste.
/// - Ink: a stroke with a carried link's seed takes that link's new seed (a 2.0.0-beta.5 ink link keeps
///   finding its box); one with the seed of a link on the source that does not travel (`src_link_seeds`)
///   gets a fresh one (it leaves that link); any other keeps its seed when no ink stroke on dst (but
///   those in `skip`, the originals of a move) and no link there has it, else a fresh one. Strokes that
///   shared a seed keep sharing one. Erase strokes and markers keep their seeds (their texture byte).
pub fn lasso_seeds(g: &Group, dst: &Page, dst_links: &[NavLink], skip: &[usize], src_link_seeds: &HashSet<u32>, keep_links: bool) -> (HashMap<u32, u32>, HashMap<u32, u32>) {
    let mut taken: HashSet<u32> = HashSet::new();
    for (i, s) in dst.strokes.iter().enumerate() {
        if stroke_is_ink(s) && !skip.contains(&i) {
            taken.insert(s.seed);
        }
    }
    for l in dst_links {
        taken.insert(l.seed);
    }
    let mut links = HashMap::new();
    for l in &g.links {
        let new = if keep_links {
            l.seed
        } else {
            let n = fresh_seed(&taken, l.seed);
            taken.insert(n);
            n
        };
        taken.insert(new);
        links.insert(l.seed, new);
    }
    let mut ink = HashMap::new();
    for s in &g.strokes {
        if !stroke_is_ink(s) || ink.contains_key(&s.seed) {
            continue;
        }
        let new = if let Some(&n) = links.get(&s.seed) {
            n
        } else if !src_link_seeds.contains(&s.seed) && !taken.contains(&s.seed) {
            s.seed
        } else {
            fresh_seed(&taken, s.seed)
        };
        taken.insert(new);
        ink.insert(s.seed, new);
    }
    (ink, links)
}

// ---- turns and flips (issue #375) ----

/// A quarter turn, a flip, or any of the eight their combinations make (the symmetries of a square), as an
/// integer matrix: a point (x, y) goes to (m[0][0] x + m[0][1] y, m[1][0] x + m[1][1] y), each row with exactly
/// one entry of 1 or -1. About the page's origin and in its frame (y down), so a turn of a point only swaps and
/// negates its coordinates: exact in f32, and four quarter turns or two flips give back the very same bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    pub m: [[i8; 2]; 2],
}

impl Default for Turn {
    fn default() -> Turn {
        Turn::IDENT
    }
}

impl Turn {
    /// no turn
    pub const IDENT: Turn = Turn { m: [[1, 0], [0, 1]] };
    /// a quarter turn clockwise as the page is seen (y down): right goes down, (x, y) -> (-y, x)
    pub const RIGHT: Turn = Turn { m: [[0, -1], [1, 0]] };
    /// a quarter turn counterclockwise: (x, y) -> (y, -x)
    pub const LEFT: Turn = Turn { m: [[0, 1], [-1, 0]] };
    /// a mirror left to right: (x, y) -> (-x, y)
    pub const FLIP_H: Turn = Turn { m: [[-1, 0], [0, 1]] };
    /// a mirror top to bottom: (x, y) -> (x, -y)
    pub const FLIP_V: Turn = Turn { m: [[1, 0], [0, -1]] };

    /// This turn, then `next`.
    pub fn then(self, next: Turn) -> Turn {
        let (a, b) = (next.m, self.m);
        let mut m = [[0i8; 2]; 2];
        for i in 0..2 {
            for j in 0..2 {
                m[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j];
            }
        }
        Turn { m }
    }
    pub fn is_ident(self) -> bool {
        self == Turn::IDENT
    }
    /// Whether it swaps the axes (a quarter turn, alone or with a flip): a box's width and height trade places.
    pub fn swaps(self) -> bool {
        self.m[0][0] == 0
    }
    /// Point (x, y) turned: its coordinates swapped and negated, nothing rounded (-0.0 kept as it is).
    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let row = |r: [i8; 2]| if r[0] != 0 { r[0] as f32 * x } else { r[1] as f32 * y };
        (row(self.m[0]), row(self.m[1]))
    }
    pub fn apply_i(self, x: i32, y: i32) -> (i32, i32) {
        let row = |r: [i8; 2]| if r[0] != 0 { r[0] as i32 * x } else { r[1] as i32 * y };
        (row(self.m[0]), row(self.m[1]))
    }
    /// Rect r (the area [x, x + w) x [y, y + h)) turned about the origin: the same area turned, exactly.
    pub fn rect(self, r: Rect) -> Rect {
        let (ax, ay) = self.apply_i(r.x, r.y);
        let (bx, by) = self.apply_i(r.x + r.w, r.y + r.h);
        Rect { x: ax.min(bx), y: ay.min(by), w: (ax - bx).abs(), h: (ay - by).abs() }
    }
}

/// Where a selection with box `b` (page px) goes when it is turned by t on a pw x ph page: the spot (whole
/// pixels) that puts the group turned about the origin (lasso_turned, whose box is t.rect(b)) back about the
/// middle of b (an odd difference of width and height puts it half a pixel up and left, the same for every turn
/// of the same box) and, where its turned box would leave the page, onto it. None when the turned box is wider or
/// taller than the page.
pub fn turn_spot(b: Rect, t: Turn, pw: i32, ph: i32) -> Option<Spot> {
    let tb = t.rect(b);
    if tb.w > pw || tb.h > ph {
        return None;
    }
    // (twice the middles, so the half pixel is rounded once, the same way for every turn)
    let dx = (2 * b.x + b.w - (2 * tb.x + tb.w)).div_euclid(2);
    let dy = (2 * b.y + b.h - (2 * tb.y + tb.h)).div_euclid(2);
    let x = (tb.x + dx).clamp(0, pw - tb.w);
    let y = (tb.y + dy).clamp(0, ph - tb.h);
    Some(Spot { dx: (x - tb.x) as f32, dy: (y - tb.y) as f32, scale: 1.0 })
}

/// Group g turned by t about the page's origin (issue #375), nothing rounded: each stroke's points, each point's
/// tilt (the pen's lean, a vector in the page's frame: its two angles swapped and negated as the coordinates are),
/// and a tip with a direction (the fountain pen's italic nib, the calligraphy pen's upright lean, the highlighter's
/// edge) given the variant that draws it turned (brush_tip_turned), so that the stroke draws as itself turned;
/// its carried links' areas and outlines, and its box. Floor markers stay as they are (off the page, where a
/// marker is recognised). Its coordinates are mostly negative: lasso_place puts it back by a spot (turn_spot).
/// The identity gives back g's very strokes.
pub fn lasso_turned(g: &Group, t: Turn, dpi: f32) -> Group {
    if t.is_ident() {
        return g.clone();
    }
    let strokes = g.strokes.iter().map(|s| if is_floor_marker(s) { s.clone() } else { stroke_turned(s, t, dpi) }).collect();
    let links = g.links.iter().map(|l| link_turned(l, t)).collect();
    Group { strokes, links, box_: t.rect(g.box_), ..g.clone_meta() }
}

/// One stroke turned by t about the page's origin, as lasso_turned turns each of its group's: its points and
/// their tilts swapped and negated, nothing rounded, and its tip given the variant that draws it turned
/// (brush_tip_turned). Symmetry's copies (issue #401) are made by it too, so a mirrored stroke is the lasso's flip
/// of it, bit for bit, put where the mirror puts it (stroke_mirrored).
pub fn stroke_turned(s: &Stroke, t: Turn, dpi: f32) -> Box<Stroke> {
    let mut c = Box::new(Stroke { tool: s.tool, params: s.params, seed: s.seed, ext: s.ext, pts: Vec::new(), bbox: RECT_EMPTY });
    let tip = brush_tip_turned(stroke_render_tool(s), stroke_tip(s), t.m);
    c.ext[2] = (s.ext[2] & 0xF0) | tip;
    let _ = c.pts.try_reserve_exact(s.pts.len());
    for q in &s.pts {
        let mut q = *q;
        (q.x, q.y) = t.apply(q.x, q.y);
        (q.tilt_x, q.tilt_y) = t.apply(q.tilt_x, q.tilt_y);
        stroke_append(&mut c, &q, dpi);
    }
    c
}

/// A carried link turned by t about the page's origin, as lasso_turned turns its group: its area and outline,
/// exactly (link_placed puts it back with the group's spot).
pub fn link_turned(l: &NavLink, t: Turn) -> NavLink {
    let mut o = *l;
    if l.has_area {
        o.area = t.rect(l.area);
        for k in 0..(o.outline.n as usize).min(o.outline.xy.len()) {
            let (x, y) = t.apply_i(o.outline.xy[k].0 as i32, o.outline.xy[k].1 as i32);
            o.outline.xy[k] = (x as i16, y as i16);
        }
    }
    o
}

// ---- restyling with the pen in use (issue #398) ----

/// Whether stroke s restyled with pen t and its feel p (lasso_restyled) would be another stroke: it is ink, and
/// its tool, its tip or any field of its feel (bit for bit) is not the pen's as a stroke drawn with it now has
/// them. Select mode's Apply pen is greyed while no selected stroke would change, so a tap never makes an undo
/// step that changes nothing.
pub fn restyle_changes(s: &Stroke, t: ToolKind, p: &ToolParams) -> bool {
    if stroke_is_ink(s) && stroke_cells(s) {
        return cells_restyled(s, t, p).is_some_and(|c| c.params.opacity_max.to_bits() != s.params.opacity_max.to_bits() || c.params.opacity_min.to_bits() != s.params.opacity_min.to_bits());
    }
    stroke_is_ink(s)
        && (s.tool != t
            || stroke_tip(s) != brush_tip_current(t)
            || (0..ToolParams::COUNT).any(|i| s.params.get(i).to_bits() != p.get(i).to_bits()))
}

/// Whether s is one of pixel art's cell strokes (issue #406: the ballpoint's tip variant TIP_BALLPOINT_CELLS), ink
/// or white ink.
pub fn stroke_cells(s: &Stroke) -> bool {
    brush_cells(stroke_render_tool(s), stroke_tip(s))
}

// Apply pen on a cell stroke (issue #406): the same cells, their size and tip kept, in the gray of the darkest ink
// pen t draws with feel p (brush_pen_level), so a piece of pixel art takes the pen's darkness and stays pixel art.
// None for a pen that draws no ink (the eraser).
fn cells_restyled(s: &Stroke, t: ToolKind, p: &ToolParams) -> Option<Box<Stroke>> {
    if t == TOOL_ERASER || (t.0 as u32) >= TOOL_COUNT as u32 {
        return None;
    }
    let mut c = Box::new(s.clone());
    let o = brush_pen_level(t, p) as f32 / 15.0;
    (c.params.opacity_min, c.params.opacity_max) = (o, o);
    Some(c)
}

/// Group g with its ink restyled with a pen (issue #398): each ink stroke made again as a stroke drawn with tool t
/// and its feel p now is made (editor.rs draw_begin: stroke_new with the pen's tool and every field of its feel,
/// then stroke_mark_tip, the tip this version gives the tool's new strokes), with the stroke's own points and
/// seed; its other ext bits are kept (the colour, the layer byte, ext[2]'s flags) and its box made again for the
/// new tool's reach. The Ink pen is TOOL_INK_PEN here, as every stroke in memory has it: the page file's writer
/// gives it the fineliner's id and tip variant TIP_FINELINER_INK. Widths a resize scaled (lasso_scale_widths)
/// become the pen's own, as drawn at 100%. Pixel art's cell strokes (issue #406) keep their tool, tip, cells and
/// size, and take the pen's darkness alone (cells_restyled). Erase strokes (white ink, the precise eraser's marks) and floor markers
/// are left as they are: the erasing that goes with the ink takes away what it took, and ink made wider than the
/// erasing that cut it shows past its edges. The links stay as they are; the box is the restyled ink's and the
/// links' areas, on the source page, as lasso_lift makes it.
pub fn lasso_restyled(g: &Group, t: ToolKind, p: &ToolParams, dpi: f32) -> Group {
    let strokes: Vec<Box<Stroke>> = g
        .strokes
        .iter()
        .map(|s| {
            if !stroke_is_ink(s) {
                return s.clone();
            }
            if stroke_cells(s) {
                return cells_restyled(s, t, p).unwrap_or_else(|| s.clone());
            }
            let mut c = stroke_new(t, p, s.seed);
            c.ext = s.ext;
            stroke_mark_tip(&mut c);
            let _ = c.pts.try_reserve_exact(s.pts.len());
            for q in &s.pts {
                stroke_append(&mut c, q, dpi);
            }
            c
        })
        .collect();
    let mut box_ = RECT_EMPTY;
    for s in strokes.iter().filter(|s| stroke_is_ink(s)) {
        box_ = rect_union(box_, s.bbox);
    }
    for l in g.links.iter().filter(|l| l.has_area) {
        box_ = rect_union(box_, l.area);
    }
    let page = Rect { x: 0, y: 0, w: g.w, h: g.h };
    Group { strokes, links: g.links.clone(), box_: rect_intersect(box_, page), ..g.clone_meta() }
}

impl Group {
    /// The group with no strokes and no links: its page size, source, counts and box.
    fn clone_meta(&self) -> Group {
        Group { w: self.w, h: self.h, strokes: Vec::new(), links: Vec::new(), zlinks: Vec::new() /* fork: Zotero */, box_: self.box_, src_nb: self.src_nb.clone(), src_pid: self.src_pid, ink: self.ink, carried: self.carried }
    }
}

// ---- where a paste goes ----

/// How a group is put down: a point (x, y) goes to (x * scale + dx, y * scale + dy).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
}

/// Where a group with box `b` (on its source page) goes on a page pw x ph seen through `view` (page px):
/// 1:1, scaled down uniformly only if it is larger than the page. Centred on `at` (a long press), else
/// where it was if that spot is in the view and on the page (3 mm right and down when the originals are
/// still there, `offset`), else in the middle of the view; then its box is clamped onto the page. Whole
/// pixels when it is not scaled.
pub fn paste_spot(b: Rect, view: Rect, pw: i32, ph: i32, offset: bool, at: Option<(i32, i32)>, dpi: f32) -> Spot {
    if rect_is_empty(b) || pw <= 0 || ph <= 0 {
        return Spot { dx: 0.0, dy: 0.0, scale: 1.0 };
    }
    let scale = if b.w > pw || b.h > ph { (pw as f32 / b.w as f32).min(ph as f32 / b.h as f32) } else { 1.0 };
    let (w, h) = ((b.w as f32 * scale).ceil() as i32, (b.h as f32 * scale).ceil() as i32);
    let page = Rect { x: 0, y: 0, w: pw, h: ph };
    let (mut x, mut y) = if let Some((cx, cy)) = at {
        (cx - w / 2, cy - h / 2)
    } else if scale == 1.0 && rect_contains_rect(page, b) && rect_contains_rect(view, b) {
        let o = if offset { mm_to_px(3.0, dpi).round() as i32 } else { 0 };
        (b.x + o, b.y + o)
    } else {
        let v = if rect_is_empty(rect_intersect(view, page)) { page } else { rect_intersect(view, page) };
        (v.x + (v.w - w) / 2, v.y + (v.h - h) / 2)
    };
    x = x.clamp(0, (pw - w).max(0));
    y = y.clamp(0, (ph - h).max(0));
    if scale == 1.0 {
        Spot { dx: (x - b.x) as f32, dy: (y - b.y) as f32, scale }
    } else {
        Spot { dx: x as f32 - b.x as f32 * scale, dy: y as f32 - b.y as f32 * scale, scale }
    }
}

// ---- pixel art's cells where a group goes (issue #406) ----

/// The cell size n (cells of n x CELL_MM) the cell strokes among `strokes` share (pixel art, issue #406): None when
/// none is a cell stroke, Some(0) when their sizes differ.
pub fn cells_steps<'a>(strokes: impl IntoIterator<Item = &'a Stroke>) -> Option<i32> {
    let mut n = None;
    for s in strokes.into_iter().filter(|s| !is_floor_marker(s) && stroke_cells(s)) {
        let m = brush_cell_steps(&s.params);
        match n {
            None => n = Some(m),
            Some(k) if k != m => return Some(0),
            _ => {}
        }
    }
    n
}

/// A resize's scale k for cells of n steps (issue #406): the nearest whole cell size n' / n, n' from 1 to
/// CELL_STEPS_MAX, so the cells stay whole cells of the page's grid. `down`: the largest no more than k (a paste
/// that must fit the page), at least 1 / n.
pub fn cells_scale(n: i32, k: f32, down: bool) -> f32 {
    if n <= 0 || !k.is_finite() || k <= 0.0 {
        return 1.0;
    }
    let m = n as f32 * k;
    let m = if down { (m + 1e-4).floor() } else { m.round() } as i32;
    m.clamp(1, CELL_STEPS_MAX) as f32 / n as f32
}

/// `spot` moved by less than half a cell so that the first point of cell stroke c, turned by `turn` (lasso_turned)
/// and put down by it, lies at the middle of a cell of the size it will have (its n x spot.scale), and so every point
/// of every cell stroke the pixel editor laid with it (pixelart.rs pixel_group: cell middles, whole cells apart):
/// they are then half a cell from any cell's edge, where no rounding of a float can take one into the next cell, and
/// the piece keeps its shape exactly wherever it is moved, turned or resized to.
pub fn cells_spot(c: &Stroke, turn: Turn, spot: Spot, dpi: f32) -> Spot {
    let Some(q) = c.pts.first() else { return spot };
    let n = ((brush_cell_steps(&c.params) as f32 * spot.scale).round() as i32).clamp(1, CELL_STEPS_MAX);
    let pitch = n as f64 * mm_to_px(CELL_MM, dpi) as f64;
    let (x, y) = turn.apply(q.x, q.y);
    let snap = |v: f32, d: f32| {
        let at = v as f64 * spot.scale as f64 + d as f64;
        (d as f64 + ((at / pitch).floor() + 0.5) * pitch - at) as f32
    };
    Spot { dx: snap(x, spot.dx), dy: snap(y, spot.dy), scale: spot.scale }
}

/// A carried link put down at `spot` on a pw x ph page, with its new seed and target: its area (and
/// outline) moved and scaled, rounded outward, clamped to the page and to NAV_AREA_MAX. None when what is
/// left is not a valid area.
pub fn link_placed(l: &NavLink, spot: Spot, pid: u32, seed: u32, target: &str, pw: i32, ph: i32) -> Option<NavLink> {
    let mut out = *l;
    out.pid = pid;
    out.seed = seed;
    out.target.set(target);
    if !l.has_area {
        return Some(out);
    }
    let lim_w = pw.min(NAV_AREA_MAX);
    let lim_h = ph.min(NAV_AREA_MAX);
    let mx = |x: f32| x * spot.scale + spot.dx;
    let my = |y: f32| y * spot.scale + spot.dy;
    let a = l.area;
    let x0 = (mx(a.x as f32).floor() as i32).clamp(0, lim_w);
    let y0 = (my(a.y as f32).floor() as i32).clamp(0, lim_h);
    let x1 = (mx((a.x + a.w) as f32).ceil() as i32).clamp(0, lim_w);
    let y1 = (my((a.y + a.h) as f32).ceil() as i32).clamp(0, lim_h);
    out.area = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    if !nav_area_valid(out.area) {
        return None;
    }
    if l.outline.n > 0 {
        let mut o = l.outline;
        for k in 0..o.n as usize {
            let (x, y) = o.xy[k];
            let nx = (mx(x as f32).round() as i32).clamp(out.area.x, out.area.x + out.area.w);
            let ny = (my(y as f32).round() as i32).clamp(out.area.y, out.area.y + out.area.h);
            o.xy[k] = (nx as i16, ny as i16);
        }
        out.outline = if o.within(out.area) { o } else { LinkOutline::default() };
    }
    Some(out)
}

// ---- placing a group ----

/// What lasso_place did.
#[derive(Debug, Default)]
pub struct Placed {
    /// the strokes to append to the page, in order (markers of the floors that were scoped)
    pub strokes: Vec<Box<Stroke>>,
    /// the page rect they drew in
    pub drawn: Rect,
    /// floors of the group that were scoped (needed a layer), and those left plain
    pub scoped: usize,
    pub plain: usize,
}

/// lasso_place could not: the page has no free layer for a floor that needs one. `drawn` is the page rect
/// the group's strokes before that floor were already drawn onto the canvas in: the caller draws it again
/// from the page, or that ink would stay on screen without being on the page.
#[derive(Debug, PartialEq, Eq)]
pub struct NoLayer {
    pub drawn: Rect,
}

/// The layers of 1 to 255 a page uses (on any stroke), joined to `busy` (those its history owns).
pub fn layers_in_use(p: &Page, busy: &mut [bool; FLOOR_LAYERS]) {
    for s in &p.strokes {
        busy[s.ext[1] as usize] = true;
    }
    busy[0] = true;
}

// ---- symmetry: a stroke written again mirrored (issue #401) ----

/// Symmetry's modes, as settings.ini `symmetry` numbers them: off, mirrored about the page's vertical centre line
/// (left-right), about its horizontal one (top-bottom), or about both (four ways: the stroke and three copies).
pub const SYMMETRY_OFF: i32 = 0;
pub const SYMMETRY_LEFT_RIGHT: i32 = 1;
pub const SYMMETRY_TOP_BOTTOM: i32 = 2;
pub const SYMMETRY_FOUR_WAYS: i32 = 3;
/// How many modes there are: the `symmetry` action and the tool picker's row step through them in this order.
pub const SYMMETRY_MODES: i32 = 4;
/// Their names in the scripts' probes (editor.symmetry).
pub const SYMMETRY_NAMES: [&str; SYMMETRY_MODES as usize] = ["off", "left-right", "top-bottom", "four-ways"];

/// The mirrors a stroke is written again through in symmetry mode m, one copy each: a flip left to right, top to
/// bottom, or (four ways) those two and both together, which is the half turn. None for off, or a mode out of
/// range.
pub fn symmetry_turns(m: i32) -> &'static [Turn] {
    const LR: [Turn; 1] = [Turn::FLIP_H];
    const TB: [Turn; 1] = [Turn::FLIP_V];
    const FOUR: [Turn; 3] = [Turn::FLIP_H, Turn::FLIP_V, Turn { m: [[-1, 0], [0, -1]] }];
    match m {
        SYMMETRY_LEFT_RIGHT => &LR,
        SYMMETRY_TOP_BOTTOM => &TB,
        SYMMETRY_FOUR_WAYS => &FOUR,
        _ => &[],
    }
}

/// Where a stroke turned by t about the page's origin (stroke_turned) goes to be its mirror on a pw x ph page: back
/// across the page by its whole width where t mirrors x, by its whole height where it mirrors y. So a point at x
/// lands at pw - x (the page's vertical centre line, pw / 2, is the mirror) and pixel column i on column
/// pw - 1 - i, whether pw is odd or even, sideways notebooks' pages too; a point on the page lands on the page.
/// Whole pixels, as turn_spot's are: the copy is the lasso's flip of the stroke put down at this spot, and draws
/// as that flip does. For the flips and the half turn only (symmetry_turns), which keep the axes.
pub fn symmetry_spot(t: Turn, pw: i32, ph: i32) -> Spot {
    let (ux, uy) = t.apply(1.0, 1.0);
    Spot { dx: if ux < 0.0 { pw as f32 } else { 0.0 }, dy: if uy < 0.0 { ph as f32 } else { 0.0 }, scale: 1.0 }
}

/// Stroke s mirrored by t (one of symmetry_turns) on a pw x ph page: its points, their tilts and its tip turned
/// (stroke_turned), then moved by symmetry_spot as a placed group's strokes are (translated: a coordinate the
/// mirror does not move keeps its very bits). Its tool, feel, ext bits and seed are s's: the editor gives each copy
/// a seed of its own (symmetry_seed).
pub fn stroke_mirrored(s: &Stroke, t: Turn, pw: i32, ph: i32, dpi: f32) -> Box<Stroke> {
    translated(&stroke_turned(s, t, dpi), symmetry_spot(t, pw, ph), dpi)
}

/// A copy of stroke s by mirror t (one of symmetry_turns) with no point yet, for a copy drawn live as the pen moves
/// (2.4, issue #429): s's tool, feel, seed and ext, its tip turned as stroke_turned turns it. Its points come one at a
/// time (symmetry_sample, then stroke_append), so once every point of s is in, it is stroke_mirrored(s, t), point
/// for point, tip and box alike (s not a floor marker, as no stroke being drawn is).
pub fn symmetry_copy_new(s: &Stroke, t: Turn) -> Box<Stroke> {
    let mut c = Box::new(Stroke { tool: s.tool, params: s.params, seed: s.seed, ext: s.ext, pts: Vec::new(), bbox: RECT_EMPTY });
    c.ext[2] = (s.ext[2] & 0xF0) | brush_tip_turned(stroke_render_tool(s), stroke_tip(s), t.m);
    c
}

/// Sample q of a stroke as its copy by mirror t on a pw x ph page has it: turned about the page's origin with its
/// tilt (stroke_turned), then moved by symmetry_spot as translated moves it (a coordinate the mirror does not move
/// keeps its very bits). Pressure and time are q's.
pub fn symmetry_sample(q: &PenSample, t: Turn, pw: i32, ph: i32) -> PenSample {
    let mut q = *q;
    (q.x, q.y) = t.apply(q.x, q.y);
    (q.tilt_x, q.tilt_y) = t.apply(q.tilt_x, q.tilt_y);
    let spot = symmetry_spot(t, pw, ph);
    // (translated's steps: scale is 1 for a mirror, and a coordinate not moved is left as it is)
    if spot.dx != 0.0 {
        q.x += spot.dx;
    }
    if spot.dy != 0.0 {
        q.y += spot.dy;
    }
    q
}

/// The seed symmetry's copy k (1 to 3, in symmetry_turns' order) of a stroke with seed `seed` asks for: the
/// stroke's own mixed with k, so each copy has one of its own, as every stroke has (a pencil's or charcoal's grain
/// and specks are hashed on it). An erase stroke's keeps its top byte, the texture it draws with (erase_seed). The
/// editor then moves an ink copy's off any seed the page's strokes and links hold (nav_new_seed_with), as it does
/// a new stroke's: a link's box is its seed's strokes.
pub fn symmetry_seed(seed: u32, k: u32, erase: bool) -> u32 {
    let mixed = seed ^ k.wrapping_mul(0x9E37_79B9);
    if erase {
        (seed & 0xFF00_0000) | (mixed & 0x00FF_FFFF)
    } else {
        mixed
    }
}

/// The mirrors that made `copies` from `first` on a pw x ph page, one each in order: each copy's points exactly those
/// of stroke_mirrored(first, t) for one of symmetry_turns(SYMMETRY_FOUR_WAYS), whatever its seed. A stroke and its
/// symmetry copies, one undo step, are told by it (Shape the last stroke snaps them together). None when a copy is
/// no such mirror, or there is none.
pub fn symmetry_mirrors_of(first: &Stroke, copies: &[Box<Stroke>], pw: i32, ph: i32, dpi: f32) -> Option<Vec<Turn>> {
    if copies.is_empty() {
        return None;
    }
    let same = |m: &Stroke, c: &Stroke| {
        m.tool == c.tool && m.pts.len() == c.pts.len()
            && m.pts.iter().zip(&c.pts).all(|(p, q)| p.x.to_bits() == q.x.to_bits() && p.y.to_bits() == q.y.to_bits())
    };
    copies.iter().map(|c| symmetry_turns(SYMMETRY_FOUR_WAYS).iter().copied().find(|&t| same(&stroke_mirrored(first, t, pw, ph, dpi), c))).collect()
}

/// Stroke s put down by spot (a point (x, y) to (x * scale + dx, y * scale + dy)), its box made again; a floor
/// marker's points are left where they are (off the page, where a marker is recognised). Also a sticker's move to
/// the origin (stickers.rs, issue #403).
pub(crate) fn translated(s: &Stroke, spot: Spot, dpi: f32) -> Box<Stroke> {
    let mut c = Box::new(Stroke { tool: s.tool, params: s.params, seed: s.seed, ext: s.ext, pts: Vec::new(), bbox: RECT_EMPTY });
    let _ = c.pts.try_reserve_exact(s.pts.len());
    let marker = is_floor_marker(s);
    for q in &s.pts {
        let mut q = *q;
        if !marker {
            if spot.scale != 1.0 {
                q.x *= spot.scale;
                q.y *= spot.scale;
            }
            // (a coordinate not moved is left as it is: x + 0.0 would make a -0.0 a 0.0, and a turned selection
            // put back where it was gives back its very points, issue #375)
            if spot.dx != 0.0 {
                q.x += spot.dx;
            }
            if spot.dy != 0.0 {
                q.y += spot.dy;
            }
        }
        stroke_append(&mut c, &q, dpi);
    }
    c
}

/// Group g made k times as large by a resize of the selection (issue #204), or scaled down to fit a smaller page
/// by a paste (paste_spot's scale; the owner's ruling of 2026-11-23): each stroke's widths scaled with its
/// points, ink, white ink and the erasing that goes with it alike, so the group is put down as a picture of
/// itself, larger or smaller: what its erasing hid stays hidden and what showed still shows. With the widths
/// kept, an enlarged group's erasing no longer covered all the ink it had erased, and a shrunk group's reached
/// ink it had not. The widths are not clamped here: the brush takes the width fields within 0.10 to 12 mm
/// (brush_dab, brush_max_radius) and page_serialize writes them so, but the page in memory keeps the value
/// scaled, so a resize and the opposite one give the widths back while the notebook is open, past either
/// end too. Floor markers are left as they are. The boxes are made again where the strokes are put down
/// (lasso_place).
pub fn lasso_scale_widths(g: &mut Group, k: f32) {
    if !k.is_finite() || k <= 0.0 || k == 1.0 {
        return;
    }
    let table = tool_param_table();
    for s in g.strokes.iter_mut().filter(|s| !is_floor_marker(s)) {
        for pi in table.iter().filter(|pi| pi.field <= 1) {
            let v = tool_param_ptr(&mut s.params, pi);
            let w = *v * k;
            if w.is_finite() && w > 0.0 {
                *v = w;
            }
        }
    }
}

/// Draws s onto c (a canvas of the page), as the renderer does: ink clipped to the canvas's clip, an
/// erase stroke restoring toward `rest` (its buffer and the rect it covers, which it is clipped to).
fn draw_stroke(c: &mut Canvas, s: &Stroke, dpi: f32, rest: Option<(Rc<Vec<u8>>, Rect, i32)>) {
    let saved = c.clip;
    if (s.tool.0 as u32) >= TOOL_COUNT as u32 || !rect_overlaps(s.bbox, saved) {
        return;
    }
    let mut b = BrushState::default();
    match (&rest, stroke_is_erase(s)) {
        (Some((buf, r, stride)), true) => {
            let clip = rect_intersect(*r, saved);
            if rect_is_empty(clip) {
                return;
            }
            canvas_set_clip(c, clip);
            stroke_brush_begin(&mut b, s, dpi, Some(buf.clone()), r.x, r.y, *stride);
        }
        _ => stroke_brush_begin(&mut b, s, dpi, None, 0, 0, 0),
    }
    for k in 0..s.pts.len() {
        brush_add(&mut b, c, &s.pts[k]);
        if (k & 127) == 127 {
            work_pump();
        }
    }
    work_pump();
    c.clip = saved;
}

/// Puts group g down at the end of page dst, drawn onto c (a canvas of dst as it is now, at page size)
/// as it goes: its points moved by `spot` (markers stay where they are), its ink's seeds by `seeds`
/// (lasso_seeds), and each of its floors decided. A floor whose snapshot is the destination's paper under
/// every tile its erase strokes draw in is plain: its marker is left out and its strokes become ordinary
/// erase strokes (exact in every version since 1.1). Any other is scoped: a free layer (not in `busy`,
/// which layers_in_use fills) for its marker and strokes, so they never lighten the ink already there.
/// `paper` is dst's paper at page size and its row stride; None when it cannot be compared (a picture
/// still missing): every floor is scoped then. Nothing is changed on dst: the caller appends the strokes.
pub fn lasso_place(c: &mut Canvas, g: &Group, spot: Spot, seeds: &HashMap<u32, u32>, paper: Option<(&Rc<Vec<u8>>, i32)>, busy: &[bool; FLOOR_LAYERS], dpi: f32) -> Result<Placed, NoLayer> {
    let (w, h) = (c.w, c.h);
    let page = rect_intersect(Rect { x: 0, y: 0, w, h }, c.clip);
    let mut t: Vec<Box<Stroke>> = g.strokes.iter().map(|s| translated(s, spot, dpi)).collect();
    for s in t.iter_mut() {
        if stroke_is_ink(s) {
            if let Some(&n) = seeds.get(&s.seed) {
                s.seed = n;
            }
        }
    }
    // each local layer's first marker in the group (a later duplicate is ignored), and its strokes' rect
    let mut first_marker = [usize::MAX; FLOOR_LAYERS];
    for (k, s) in t.iter().enumerate() {
        if is_floor_marker(s) && s.ext[1] != 0 && first_marker[s.ext[1] as usize] == usize::MAX {
            first_marker[s.ext[1] as usize] = k;
        }
    }
    let scoped_to = |t: &[Box<Stroke>], k: usize| -> u8 {
        let s = &t[k];
        if !stroke_is_erase(s) || is_floor_marker(s) || s.ext[1] == 0 {
            return 0;
        }
        let m = first_marker[s.ext[1] as usize];
        if m != usize::MAX && m < k {
            s.ext[1]
        } else {
            0
        }
    };
    let mut used = *busy;
    used[0] = true;
    let mut out = Placed::default();
    // per local layer: the page layer it got (0: plain), and its snapshot
    let mut new_layer = [0u8; FLOOR_LAYERS];
    let mut snap: Vec<Option<(Rc<Vec<u8>>, Rect, i32)>> = (0..FLOOR_LAYERS).map(|_| None).collect();
    let paper_rest = paper.map(|(b, st)| (b.clone(), Rect { x: 0, y: 0, w, h }, st));
    let mut keep = vec![true; t.len()];
    for k in 0..t.len() {
        if is_floor_marker(&t[k]) {
            let lg = t[k].ext[1] as usize;
            keep[k] = false;
            if lg == 0 || first_marker[lg] != k {
                continue;
            }
            let mine: Vec<usize> = (k + 1..t.len()).filter(|&j| scoped_to(&t, j) as usize == lg).collect();
            let mut r = RECT_EMPTY;
            for &j in &mine {
                r = rect_union(r, rect_intersect(t[j].bbox, page));
            }
            if mine.is_empty() || rect_is_empty(r) {
                // (nothing of it on the page: its strokes draw nothing; plain)
                out.plain += 1;
                continue;
            }
            let plain = match paper {
                None => false,
                Some((pb, st)) => {
                    let cols = (w + MASK_TILE - 1) / MASK_TILE;
                    // (the strokes' tiles marked together: one mark per tile of the page, however many strokes)
                    let mut on = tiles_new(w, h);
                    for &j in &mine {
                        stroke_tiles_mark(&mut on, &t[j], dpi, w, h);
                    }
                    tiles_listed(&on).iter().all(|&tn| {
                        let tr = rect_intersect(Rect { x: (tn as i32 % cols) * MASK_TILE, y: (tn as i32 / cols) * MASK_TILE, w: MASK_TILE, h: MASK_TILE }, r);
                        (tr.y..tr.y + tr.h).all(|y| {
                            let a = (y * c.stride + tr.x) as usize;
                            let b = (y * st + tr.x) as usize;
                            c.px[a..a + tr.w as usize] == pb[b..b + tr.w as usize]
                        })
                    })
                }
            };
            if plain {
                out.plain += 1;
                continue;
            }
            let Some(gl) = (1..FLOOR_LAYERS).find(|&x| !used[x]) else { return Err(NoLayer { drawn: out.drawn }) };
            used[gl] = true;
            new_layer[lg] = gl as u8;
            keep[k] = true;
            let mut room = Vec::with_capacity((r.w * r.h) as usize);
            for y in r.y..r.y + r.h {
                let a = (y * c.stride + r.x) as usize;
                room.extend_from_slice(&c.px[a..a + r.w as usize]);
            }
            snap[lg] = Some((Rc::new(room), r, r.w));
            out.scoped += 1;
            continue;
        }
        let lg = scoped_to(&t, k) as usize;
        if lg != 0 && new_layer[lg] != 0 {
            draw_stroke(c, &t[k], dpi, snap[lg].clone());
        } else {
            draw_stroke(c, &t[k], dpi, paper_rest.clone());
        }
        out.drawn = rect_union(out.drawn, rect_intersect(t[k].bbox, page));
    }
    for (k, mut s) in t.into_iter().enumerate() {
        if !keep[k] {
            continue;
        }
        if stroke_is_erase(&s) {
            let lg = s.ext[1] as usize;
            s.ext[1] = new_layer[lg]; // (plain floors, and scoped strokes with no marker: 0)
        }
        out.strokes.push(s);
    }
    Ok(out)
}

/// Whether any of group g's ink is still on page p where it was lifted (the same tool, seed and point
/// positions: f32 in the file, so exact after a clipboard round trip, where pressure is rounded):
/// a paste on the page it was copied from offsets itself only then (design 6.7), so after a Cut, or once
/// the originals moved away, it lands where the group was.
pub fn group_originals_on(p: &Page, g: &Group) -> bool {
    let twin = |a: &Stroke, b: &Stroke| a.tool == b.tool && a.seed == b.seed && a.pts.len() == b.pts.len()
        && a.pts.iter().zip(&b.pts).all(|(x, y)| x.x == y.x && x.y == y.y);
    g.strokes.iter().filter(|s| stroke_is_ink(s)).any(|s| p.strokes.iter().any(|q| stroke_is_ink(q) && twin(s, q)))
}

// ---- exact area: a stroke cut at its own dabs (docs/beta2/PIXEL-LASSO.md 1) ----

/// One dab of a stroke's walk: the sample the brush stamped, its radius, and the index of the point
/// whose brush_add stamped it (0: the first point's own dab; k: on the segment from point k - 1 to k).
#[derive(Clone, Copy, Debug)]
pub struct Dab {
    pub m: PenSample,
    pub r: f32,
    pub seg: usize,
    /// the calligraphy nib after it (BrushState.nib_c, nib_s)
    pub nib: (f32, f32),
}

/// The dabs a stroke's brush stamps, in order: a dry run of the very walk that draws it (brush.rs
/// BrushState.dab_log), so a cut made at them cannot drift from what is drawn.
pub fn stroke_dabs(s: &Stroke, dpi: f32) -> Vec<Dab> {
    if (s.tool.0 as u32) >= TOOL_COUNT as u32 || s.pts.is_empty() {
        return Vec::new();
    }
    let big = 1 << 22;
    let mut none = Canvas { px: Vec::new(), w: big, h: big, stride: big, clip: Rect { x: -big, y: -big, w: 2 * big, h: 2 * big } };
    let mut b = BrushState::default();
    stroke_brush_begin(&mut b, s, dpi, None, 0, 0, 0);
    b.dry = true;
    b.dab_log = Some(Vec::new());
    let mut out = Vec::new();
    for (k, q) in s.pts.iter().enumerate() {
        brush_add(&mut b, &mut none, q);
        for (m, r, nc, ns) in b.dab_log.as_mut().unwrap().drain(..) {
            out.push(Dab { m, r, seg: k, nib: (nc, ns) });
        }
    }
    out
}

/// Whether the exact-area lasso may cut s: ink, but not a calligraphy stroke whose tilt widens or lightens it (its
/// nib's smoothing restarts at a cut, and only where the tilt changes nothing but the nib can a piece start it where it
/// was: stroke_cut). Nor a Spray stroke: its blots are numbered and timed from its start, so a piece would spray its
/// own (issue #388). Nor a Shader stroke: its wash is one tone however often the stroke goes over itself
/// (stamp_wash), and pieces are strokes of their own, which would darken each other where they meet (issue #400).
/// Such a stroke is judged whole, as in whole-strokes mode. (A highlighter stroke keeps one tone too, brush_one_pass,
/// but stays cuttable, as it always was: where a cut parts two of its passes over a pixel, a loop or a crossing, the
/// pieces build up there as two strokes do, as every highlighter stroke did through 2.3.) Pixel art's cell strokes
/// (issue #406) are judged whole too: a run of cells cut at a dab would be cut through a cell, which is not a thing a
/// cell can be.
pub fn stroke_cuttable(s: &Stroke) -> bool {
    stroke_is_ink(s)
        && !s.pts.is_empty()
        && stroke_render_tool(s) != TOOL_SPRAY
        && stroke_render_tool(s) != TOOL_SHADER
        && (stroke_render_tool(s) != TOOL_CALLIGRAPHY || (s.params.tilt_size == 0.0 && s.params.tilt_opacity == 0.0))
        && !stroke_cells(s)
}

/// What cutting a stroke along a lasso gives.
#[derive(Debug)]
pub enum Cut {
    /// every dab inside (or outside): the stroke whole
    Inside,
    Outside,
    /// the pieces in the stroke's order, each with whether it is inside
    Pieces(Vec<(Box<Stroke>, bool)>),
}

/// A point as the page file stores it (pressure in 1/65535, tilt in 0.01 degree): a piece drawn live,
/// saved and read back is the same bytes.
fn stored(mut q: PenSample) -> PenSample {
    sample_as_stored(&mut q);
    q
}

fn dist(a: &PenSample, b: &PenSample) -> f32 {
    ((b.x - a.x) * (b.x - a.x) + (b.y - a.y) * (b.y - a.y)).sqrt()
}

/// The pieces of stroke s by its dabs' classes (`inside` judges a dab's centre): runs of equal class.
/// A piece after the first starts at its first dab's own sample (so its first dab is the original's,
/// and its spacing from there walks the original's line); a piece before the last ends half a spacing
/// past its last dab (the next dab of the original is a whole spacing on, so no dab lands there). Same
/// tool, parameters, ext and seed as s; new points stored as the page file stores them.
pub fn stroke_cut(s: &Stroke, dpi: f32, inside: &dyn Fn(f32, f32) -> bool) -> Cut {
    let dabs = stroke_dabs(s, dpi);
    if dabs.is_empty() {
        return Cut::Outside;
    }
    let class: Vec<bool> = dabs.iter().map(|d| inside(d.m.x, d.m.y)).collect();
    if class.iter().all(|&c| c) {
        return Cut::Inside;
    }
    if class.iter().all(|&c| !c) {
        return Cut::Outside;
    }
    let n = dabs.len();
    // (only where the tilt changes nothing but the nib: calligraphy's defaults)
    let seed_nib = stroke_render_tool(s) == TOOL_CALLIGRAPHY && !stroke_is_erase(s) && s.params.tilt_size == 0.0 && s.params.tilt_opacity == 0.0;
    let mut runs: Vec<(usize, usize, bool)> = Vec::new();
    let mut j0 = 0;
    for j in 1..=n {
        if j == n || class[j] != class[j0] {
            runs.push((j0, j, class[j0]));
            j0 = j;
        }
    }
    let mut out = Vec::with_capacity(runs.len());
    for &(j0, j1, cl) in &runs {
        let mut pts: Vec<PenSample> = Vec::new();
        // the start, and the first point after it
        let mut k = if j0 == 0 {
            pts.push(s.pts[0]);
            1
        } else {
            let m = stored(dabs[j0].m);
            if seed_nib {
                // a broad edge whose tilt changes only its nib: the first point leans so the piece's nib
                // starts where the stroke's smoothed one was, and a second point at the same place
                // (no dab: no length) carries the pen's own tilt on from there
                let (tx, ty) = brush_tilt_for_nib(&s.params, dabs[j0].nib.0, dabs[j0].nib.1);
                pts.push(stored(PenSample { tilt_x: tx, tilt_y: ty, ..m }));
            }
            pts.push(m);
            dabs[j0].seg
        };
        if j1 == n {
            pts.extend_from_slice(&s.pts[k.min(s.pts.len())..]);
        } else {
            // half a spacing on from the last dab, along the stroke's points
            let last = dabs[j1 - 1];
            let mut h = (0.15 * last.r).max(0.5) / 2.0;
            let mut from = last.m;
            // the points between the start and the last dab
            while k < last.seg {
                pts.push(s.pts[k]);
                k += 1;
            }
            k = last.seg.max(1).max(k);
            loop {
                let Some(next) = s.pts.get(k) else {
                    pts.push(stored(from));
                    break;
                };
                let d = dist(&from, next);
                if d > 20000.0 {
                    // (corrupt data the brush does not bridge: the piece ends where its ink did)
                    break;
                }
                if h <= d && d > 0.0 {
                    let t = h / d;
                    let e = PenSample {
                        x: from.x + (next.x - from.x) * t,
                        y: from.y + (next.y - from.y) * t,
                        pressure: from.pressure + (next.pressure - from.pressure) * t,
                        tilt_x: from.tilt_x + (next.tilt_x - from.tilt_x) * t,
                        tilt_y: from.tilt_y + (next.tilt_y - from.tilt_y) * t,
                        t_ms: ((from.t_ms as i64) + (((next.t_ms as i64 - from.t_ms as i64) as f64) * t as f64) as i64) as u32,
                    };
                    pts.push(stored(e));
                    break;
                }
                h -= d;
                pts.push(*next);
                from = *next;
                k += 1;
            }
        }
        let mut c = Box::new(Stroke { tool: s.tool, params: s.params, seed: s.seed, ext: s.ext, pts: Vec::new(), bbox: RECT_EMPTY });
        let _ = c.pts.try_reserve_exact(pts.len());
        for q in &pts {
            stroke_append(&mut c, q, dpi);
        }
        out.push((c, cl));
    }
    Cut::Pieces(out)
}

impl Lasso {
    /// Whether rect r (page px, whole) is wholly inside the lasso (Some(true)), wholly outside
    /// (Some(false)), or crosses its line (None): no crossing strictly within r's x span on any of its
    /// rows, and the winding there non-zero or zero on every row alike.
    pub fn rect_inside(&self, r: Rect) -> Option<bool> {
        if rect_is_empty(r) {
            return Some(false);
        }
        let (x0, x1) = (r.x as f32, (r.x + r.w) as f32);
        let mut seen: Option<bool> = None;
        // (rows and x inclusive of r's far edges: a point on them is judged by the row and span it is in)
        for y in r.y..=r.y + r.h {
            let row = y as i64 - self.y0 as i64;
            let inside = if row < 0 || row >= self.rows.len() as i64 {
                false
            } else {
                let row = &self.rows[row as usize];
                let k = row.partition_point(|c| c.0 < x0);
                // a crossing at x0 itself, or inside the span, changes the winding across r
                if k < row.len() && row[k].0 <= x1 {
                    return None;
                }
                k > 0 && row[k - 1].1 != 0
            };
            match seen {
                None => seen = Some(inside),
                Some(s) if s != inside => return None,
                _ => {}
            }
        }
        seen
    }
}

// ---- exact area: the cut plan ----

/// What an exact-area lasso selects on a page: ink taken whole (ascending indices), the strokes it
/// crosses with their pieces (ascending by index; each piece with whether it is inside), and links
/// (indices into the link list given). Nothing on the page changes until a gesture splices it.
#[derive(Debug, Default)]
pub struct CutPlan {
    pub whole: Vec<usize>,
    pub cut: Vec<(usize, Vec<(Box<Stroke>, bool)>)>,
    pub links: Vec<usize>,
    pub zlinks: Vec<usize>,
}

impl CutPlan {
    pub fn is_empty(&self) -> bool {
        self.whole.is_empty() && self.cut.is_empty() && self.links.is_empty() && self.zlinks.is_empty()
    }
    /// How many strokes it takes (whole ones and inside pieces).
    pub fn taken(&self) -> usize {
        self.whole.len() + self.cut.iter().map(|(_, v)| v.iter().filter(|q| q.1).count()).sum::<usize>()
    }
}

/// The exact-area selection of lasso l on page p (links `links`), given the whole-strokes enclosure
/// `on_whole` (lasso_enclosed, or the live preview's same answer). Ink wholly inside the lasso (its box,
/// or every dab) is taken whole; ink it crosses is cut at its dabs (stroke_cut), but a short stroke (under
/// LASSO_SHORT_MM of what shows: i-dots, accents) is taken whole or not by `on_whole`. Ink of a 2.0.0-beta.5
/// ink link (its seed a link's with no area) is never cut: the shipped all-or-nothing rule decides it, as
/// it decides those links; so is a stroke that cannot be cut faithfully (stroke_cuttable). A link with an
/// area comes along when half of its 8 x 8 grid is in the lasso, or when every ink stroke (or piece)
/// whose box's middle is in its area is taken.
pub fn lasso_cut_plan(p: &Page, links: &[NavLink], l: &Lasso, dpi: f32, on_whole: Vec<bool>) -> CutPlan {
    let ws = lasso_select_from(p, links, l, on_whole);
    let linked: HashSet<u32> = links.iter().filter(|k| !k.has_area).map(|k| k.seed).collect();
    let mut plan = CutPlan::default();
    let in_ws: HashSet<usize> = ws.strokes.iter().copied().collect();
    // (made at the first stroke the lasso's line crosses)
    let mut judging: Option<(Option<Box<FloorTable>>, Erasers)> = None;
    let mut short = |i: usize| {
        let (floors, erasers) = judging.get_or_insert_with(|| (page_floors(p), page_erasers(p)));
        judged_samples(p, floors.as_deref(), i, dpi, erasers).is_some_and(|j| !j.long)
    };
    for i in 0..p.strokes.len() {
        let s = &p.strokes[i];
        // (pixel art's white runs as ink is: never cut, so taken whole as the whole-strokes rule decides)
        if !stroke_is_content(s) || s.pts.is_empty() {
            continue;
        }
        if linked.contains(&s.seed) || !stroke_cuttable(s) {
            if in_ws.contains(&i) {
                plan.whole.push(i);
            }
            continue;
        }
        if !rect_overlaps(s.bbox, l.bounds) {
            continue;
        }
        match l.rect_inside(s.bbox) {
            Some(true) => plan.whole.push(i),
            Some(false) => {}
            // a short stroke (an i-dot, an accent: under LASSO_SHORT_MM of what shows) is never cut: the
            // whole-strokes rule, by the middle of what shows, decides it, as the live preview shows it
            // (lasso_live.rs halo_list), so the lift takes exactly what the halo showed
            None if short(i) => {
                if in_ws.contains(&i) {
                    plan.whole.push(i);
                }
            }
            None => match stroke_cut(s, dpi, &|x, y| l.inside(x, y)) {
                Cut::Inside => plan.whole.push(i),
                Cut::Outside => {}
                Cut::Pieces(v) => plan.cut.push((i, v)),
            },
        }
    }
    // the links: those with no area as the whole-strokes rule decided; areas on the cut view
    let whole: HashSet<usize> = plan.whole.iter().copied().collect();
    let cut_at: HashMap<usize, usize> = plan.cut.iter().enumerate().map(|(k, c)| (c.0, k)).collect();
    for (k, link) in links.iter().enumerate() {
        if !link.has_area {
            if ws.links.contains(&k) {
                plan.links.push(k);
            }
            continue;
        }
        let a = link.area;
        let pts = link.outline.points(a, a);
        let closed = link.outline.n > 0 && link.outline.closed;
        let (mut n, mut inside) = (0, 0);
        for gy in 0..8 {
            for gx in 0..8 {
                let x = a.x as f32 + (gx as f32 + 0.5) * a.w as f32 / 8.0;
                let y = a.y as f32 + (gy as f32 + 0.5) * a.h as f32 / 8.0;
                if closed && pts.len() >= 3 && !link.outline.hit(a, a, x, y, 0.0) {
                    continue;
                }
                n += 1;
                inside += l.inside(x, y) as i32;
            }
        }
        let by_area = n > 0 && inside * 2 >= n;
        let mid = |b: Rect| rect_contains(a, b.x + b.w / 2, b.y + b.h / 2);
        let (mut any, mut all) = (false, true);
        for i in 0..p.strokes.len() {
            let s = &p.strokes[i];
            if !stroke_is_ink(s) {
                continue;
            }
            match cut_at.get(&i) {
                Some(&c) => {
                    for (pc, cl) in &plan.cut[c].1 {
                        if mid(pc.bbox) {
                            any = true;
                            all &= *cl;
                        }
                    }
                }
                None => {
                    if mid(s.bbox) {
                        any = true;
                        all &= whole.contains(&i);
                    }
                }
            }
        }
        if by_area || (any && all) {
            plan.links.push(k);
        }
    }
    plan
}

/// A cut plan spliced into its page: each crossing stroke replaced, at its place, by its pieces in their
/// order (every other stroke keeps its relative order).
#[derive(Debug, Default)]
pub struct Spliced {
    /// the crossing strokes taken off, at their indices before the splice (ascending)
    pub originals: Vec<(usize, Box<Stroke>)>,
    /// the taken ink on the spliced page: whole strokes and inside pieces (ascending)
    pub sel: Vec<usize>,
    /// the outside pieces on the spliced page (ascending)
    pub outside: Vec<usize>,
    /// the ink taken whole: (its index before, its index on the spliced page), ascending
    pub whole: Vec<(usize, usize)>,
    /// per crossing stroke, its pieces' indices on the spliced page (to splice it back)
    pieces_at: Vec<(usize, usize)>,
}

/// Splices plan `cut` (with the ink taken whole, `whole`, at its indices before) into p.
pub fn plan_splice(p: &mut Page, whole: &[usize], cut: Vec<(usize, Vec<(Box<Stroke>, bool)>)>) -> Spliced {
    let mut out = Spliced::default();
    // new index of an old one: old + the pieces added before it (each cut adds k - 1)
    let mut shift: Vec<(usize, i64)> = Vec::with_capacity(cut.len());
    let mut acc: i64 = 0;
    for (i, v) in &cut {
        shift.push((*i, acc));
        acc += v.len() as i64 - 1;
    }
    // (the cuts before an old index each moved it on by their pieces less one)
    let new_index = |old: usize| -> usize {
        let k = shift.partition_point(|s| s.0 < old);
        (old as i64 + if k < shift.len() { shift[k].1 } else { acc }) as usize
    };
    out.whole = whole.iter().map(|&i| (i, new_index(i))).collect();
    let mut sel: Vec<usize> = out.whole.iter().map(|w| w.1).collect();
    // (back to front: the cuts before one are not spliced yet, so it is still at its own index; its pieces
    // end up after the earlier cuts' pieces)
    for (k, (i, v)) in cut.into_iter().enumerate().rev() {
        let at = (i as i64 + shift[k].1) as usize;
        let orig = page_remove(p, i as i32);
        let n = v.len();
        for (j, (pc, cl)) in v.into_iter().enumerate() {
            page_insert(p, (i + j) as i32, pc);
            if cl {
                sel.push(at + j);
            } else {
                out.outside.push(at + j);
            }
        }
        out.pieces_at.push((at, n));
        out.originals.push((i, orig));
    }
    out.originals.reverse();
    out.pieces_at.reverse();
    sel.sort_unstable();
    out.outside.sort_unstable();
    out.sel = sel;
    out
}

/// Undoes plan_splice on p (nothing else changed it since): the pieces off, the originals back where they
/// were; the pieces, in the plan's form, returned.
pub fn plan_unsplice(p: &mut Page, sp: Spliced) -> Vec<(usize, Vec<(Box<Stroke>, bool)>)> {
    let inside: HashSet<usize> = sp.sel.iter().copied().collect();
    let mut back = Vec::with_capacity(sp.originals.len());
    for ((i, orig), (at, n)) in sp.originals.into_iter().zip(sp.pieces_at).rev() {
        let mut v = Vec::with_capacity(n);
        for j in (0..n).rev() {
            let pc = page_remove(p, (at + j) as i32);
            v.push((pc, inside.contains(&(at + j))));
        }
        v.reverse();
        page_insert(p, at as i32, orig);
        back.push((i, v));
    }
    back.reverse();
    back
}

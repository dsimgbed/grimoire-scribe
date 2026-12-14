//! A Kindle notebook's layouts as image papers (issue #480): the drawing a Scribe template holds
//! (nbk.rs, `NbkLayout`) drawn into the picture of an image paper of the page's size, placed on the
//! page as the page's ink is, so the ink the import writes sits on its lines.
//!
//! The drawing is the template's own vector graphic (paths, filled and stroked as SVG draws them),
//! drawn with vello_cpu, the rasterizer hayro already brings for the PDF import. Only what nbk.rs read
//! and bounded reaches it, and nothing is drawn before what drawing it costs is known:
//!
//! - layout_cost reckons, from the paths alone, the outline a drawing makes on the page (each dash and
//!   each subpath's ends charged for their caps, each corner for its join), its dashes, the pieces its
//!   strokes expand to and the area its shapes cover: what takes no flattening first, then its lines,
//!   counted only so far as the bounds leave room. A drawing past NBK_PAPER_MAX_* is not drawn, and
//!   all the drawings of one notebook share an NbkPaintBudget of a few drawings' worth.
//! - Each stroke is then expanded once (kurbo, the stroker vello uses, on the path flattened first, so
//!   what it makes is what was reckoned), and every outline is flattened to lines in page pixels and
//!   counted as it is: a shape's fill and its stroke each have at most NBK_PAPER_MAX_SHAPE_LINES of
//!   them and a drawing at most NBK_PAPER_MAX_LINES. vello keeps a row's winding in 16 bits, and the
//!   winding a fill makes is at most its number of lines, so each fill (a shape's fill or its stroke,
//!   each drawn on its own) stays under that.
//! - The picture (one byte a pixel) is drawn a band of rows at a time, each band filling only the
//!   shapes whose outline reaches it.
//!
//! What this module holds (the picture, the outlines, the path it hands vello) is allocated fallibly;
//! what vello and kurbo allocate (a band's pixels and strips, a stroke's expansion) is not, and is held
//! small by these bounds alone.

use crate::bgimage::BgPicture;
use crate::nbk::{NbkCap, NbkJoin, NbkLayout, NbkPaint, NbkPen, NbkSeg, NbkShape};
use hayro::vello_cpu::color::{AlphaColor, Srgb};
use hayro::vello_cpu::kurbo::{self, Affine, BezPath, Cap, Join, PathEl, Point, Stroke, StrokeCtx, StrokeOpts};
use hayro::vello_cpu::peniko::Fill;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};

/// The rows drawn at a time.
const BAND_ROWS: i32 = 256;
/// How far a flattened outline may stray from the curve it stands for, in page pixels (vello's own).
const TOLERANCE: f64 = 0.25;
/// The length a dash or subpath of no length is drawn at, in the box's pixels, so that its caps show
/// as SVG draws them (a round cap's dot, a square cap's square); a butt cap's draws nothing.
const DOT: f64 = 1e-3;

/// A drawing's bounds, for one page size: the outline it makes on the page in page pixels (paths
/// filled, both sides of strokes, four pen widths for each cap, the miter limit's widths, four at
/// least, for each join), its dashes, the pieces its strokes expand to and its fills' lines, and the
/// area its shapes' boxes cover, in pages. The Scribe's templates use at most an eighth of each.
pub const NBK_PAPER_MAX_LENGTH: f64 = 4_194_304.0;
pub const NBK_PAPER_MAX_DASHES: f64 = 8192.0;
pub const NBK_PAPER_MAX_PIECES: f64 = 262_144.0;
pub const NBK_PAPER_MAX_AREA: f64 = 16.0;
/// The lines a drawing's outlines are flattened to, in all and for one outline (a shape's fill or its
/// stroke, each drawn on its own), whose winding so stays well within vello's 16 bits.
pub const NBK_PAPER_MAX_LINES: usize = 262_144;
pub const NBK_PAPER_MAX_SHAPE_LINES: usize = 30_000;
/// All of a notebook's drawings together cost at most this many drawings at their bounds.
pub const NBK_PAPER_BUDGET_DRAWINGS: f64 = 4.0;
/// The least a box pixel may be on the page, each way (the Scribe's own are about 1): a drawing squeezed
/// to less is not drawn.
pub const NBK_PAPER_MIN_SCALE: f64 = 1e-3;

/// Why a layout is not drawn, as the import logs it.
pub const NBK_PAPER_BOUND: &str = "its drawing is past a bound";
pub const NBK_PAPER_BUDGET: &str = "the notebook's layouts cost more to draw than an import allows";
pub const NBK_PAPER_MEMORY: &str = "out of memory";

/// What drawing a layout costs, reckoned before it is drawn (NBK_PAPER_MAX_* are its bounds).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NbkPaintCost {
    pub length: f64,
    pub dashes: f64,
    pub pieces: f64,
    pub area: f64,
}

/// What a notebook's drawings may still cost, all of them together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NbkPaintBudget {
    pub left: NbkPaintCost,
}

impl Default for NbkPaintBudget {
    fn default() -> NbkPaintBudget {
        let n = NBK_PAPER_BUDGET_DRAWINGS;
        NbkPaintBudget {
            left: NbkPaintCost {
                length: n * NBK_PAPER_MAX_LENGTH,
                dashes: n * NBK_PAPER_MAX_DASHES,
                pieces: n * NBK_PAPER_MAX_PIECES,
                area: n * NBK_PAPER_MAX_AREA,
            },
        }
    }
}

impl NbkPaintBudget {
    /// Takes cost c from what is left; false (and nothing taken) when it is more than that.
    pub fn take(&mut self, c: &NbkPaintCost) -> bool {
        let l = &mut self.left;
        if c.length > l.length || c.dashes > l.dashes || c.pieces > l.pieces || c.area > l.area {
            return false;
        }
        l.length -= c.length;
        l.dashes -= c.dashes;
        l.pieces -= c.pieces;
        l.area -= c.area;
        true
    }
}

/// Where a layout's box lands on a page of pw x ph whose ink is on a canvas of canvas_w x canvas_h: the
/// box fitted to the canvas with its aspect kept and centred, then the canvas scaled to the page as the
/// page's ink is (each axis on its own). None unless every coefficient is finite and both scales are
/// at least NBK_PAPER_MIN_SCALE (a canvas side outside 1 to NBK_CANVAS_MAX, or a box that is not a
/// finite size of at least a unit, gives none).
pub fn layout_transform(l: &NbkLayout, canvas_w: f64, canvas_h: f64, pw: i32, ph: i32) -> Option<Affine> {
    let side = |v: f64| (1.0..=crate::nbk::NBK_CANVAS_MAX).contains(&v);
    let unit = |v: f64| v.is_finite() && v >= 1.0;
    if !(side(canvas_w) && side(canvas_h) && unit(l.w) && unit(l.h)) || !(1..=8192).contains(&pw) || !(1..=8192).contains(&ph) {
        return None;
    }
    let s = (canvas_w / l.w).min(canvas_h / l.h);
    let (ox, oy) = ((canvas_w - l.w * s) / 2.0, (canvas_h - l.h * s) / 2.0);
    let tr = Affine::scale_non_uniform(pw as f64 / canvas_w, ph as f64 / canvas_h) * Affine::translate((ox, oy)) * Affine::scale(s);
    let c = tr.as_coeffs();
    let scaled = c[0] >= NBK_PAPER_MIN_SCALE && c[3] >= NBK_PAPER_MIN_SCALE;
    (c.iter().all(|v| v.is_finite()) && scaled && c[1] == 0.0 && c[2] == 0.0).then_some(tr)
}

fn bez(path: &[NbkSeg]) -> BezPath {
    let mut b = BezPath::new();
    for seg in path {
        match *seg {
            NbkSeg::Move(x, y) => b.move_to((x, y)),
            NbkSeg::Line(x, y) => b.line_to((x, y)),
            NbkSeg::Quad(x1, y1, x, y) => b.quad_to((x1, y1), (x, y)),
            NbkSeg::Cubic(x1, y1, x2, y2, x, y) => b.curve_to((x1, y1), (x2, y2), (x, y)),
            NbkSeg::Close => b.close_path(),
        }
    }
    b
}

/// A path's subpaths as reckoned: each one's length (a curve by its control points, which is never
/// less than the curve) and whether it is closed, in the box's pixels; and the box of its points.
struct Subpaths {
    lens: Vec<(f64, bool)>,
    min: Point,
    max: Point,
}

fn subpaths(path: &[NbkSeg]) -> Subpaths {
    let mut out = Subpaths { lens: Vec::new(), min: Point::new(f64::MAX, f64::MAX), max: Point::new(f64::MIN, f64::MIN) };
    let (mut at, mut start) = (Point::ZERO, Point::ZERO);
    for seg in path {
        let pts: [(f64, f64); 3] = match *seg {
            NbkSeg::Move(x, y) => {
                at = Point::new(x, y);
                start = at;
                out.lens.push((0.0, false));
                [(x, y); 3]
            }
            NbkSeg::Line(x, y) => [(x, y); 3],
            NbkSeg::Quad(x1, y1, x, y) => [(x1, y1), (x, y), (x, y)],
            NbkSeg::Cubic(x1, y1, x2, y2, x, y) => [(x1, y1), (x2, y2), (x, y)],
            NbkSeg::Close => {
                if let Some(last) = out.lens.last_mut() {
                    last.1 = true;
                }
                [(start.x, start.y); 3]
            }
        };
        for (x, y) in pts {
            let p = Point::new(x, y);
            if let Some(last) = out.lens.last_mut() {
                last.0 += at.distance(p);
            }
            at = p;
            out.min = Point::new(out.min.x.min(x), out.min.y.min(y));
            out.max = Point::new(out.max.x.max(x), out.max.y.max(y));
        }
    }
    out
}

/// The largest scale a transform gives a length (the box's pixels to the page's).
fn scale_of(tr: Affine) -> f64 {
    let c = tr.as_coeffs();
    c[0].max(c[3])
}

/// A pen's dashes as drawn: a dash of no length is DOT long when its caps draw something, the gap
/// after it that much shorter.
fn dashes_of(p: &NbkPen) -> Vec<f64> {
    let mut d = p.dashes.clone();
    if p.cap != NbkCap::Butt {
        for k in (0..d.len()).step_by(2) {
            if d[k] == 0.0 {
                d[k] = DOT;
                if k + 1 < d.len() && d[k + 1] > DOT {
                    d[k + 1] -= DOT;
                }
            }
        }
    }
    d
}

/// Flattens path p to lines `tolerance` from it, one element at a time, handing f each subpath's start,
/// each line's end and each close, and stops after the element at which f says no: the work is the
/// lines handed over and at most one element's more.
fn flatten_while(p: &BezPath, tolerance: f64, mut f: impl FnMut(PathEl) -> bool) {
    let (mut at, mut start) = (Point::ZERO, Point::ZERO);
    for el in p.iter() {
        let go = match el {
            PathEl::MoveTo(q) => {
                (at, start) = (q, q);
                f(el)
            }
            PathEl::LineTo(q) => {
                at = q;
                f(el)
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {
                let mut go = true;
                kurbo::flatten([PathEl::MoveTo(at), el], tolerance, |e| {
                    if go && matches!(e, PathEl::LineTo(_)) {
                        go = f(e);
                    }
                });
                at = el.end_point().unwrap_or(at);
                go
            }
            PathEl::ClosePath => {
                at = start;
                f(el)
            }
        };
        if !go {
            return;
        }
    }
}

/// The lines path p makes once flattened under transform tr, counted without keeping them: each line,
/// and a line for each subpath (the one that closes it, which vello draws whether or not it is written).
/// None, and the counting stopped, once there are more than `most`.
fn lines_of(p: &BezPath, tr: Affine, tolerance: f64, most: usize) -> Option<usize> {
    let mut n = 0usize;
    flatten_while(&(tr * p.clone()), tolerance, |el| {
        if matches!(el, PathEl::MoveTo(_) | PathEl::LineTo(_)) {
            n += 1;
        }
        n <= most
    });
    (n <= most).then_some(n)
}

fn sum(a: &NbkPaintCost, b: &NbkPaintCost) -> NbkPaintCost {
    NbkPaintCost { length: a.length + b.length, dashes: a.dashes + b.dashes, pieces: a.pieces + b.pieces, area: a.area + b.area }
}

/// Whether cost c is within a drawing's bounds (NBK_PAPER_MAX_*; a cost that is not a number is not).
fn within(c: &NbkPaintCost) -> bool {
    c.length <= NBK_PAPER_MAX_LENGTH && c.dashes <= NBK_PAPER_MAX_DASHES && c.pieces <= NBK_PAPER_MAX_PIECES && c.area <= NBK_PAPER_MAX_AREA
}

/// What drawing shape s costs under transform tr on a page of page.0 x page.1 pixels, the shapes before
/// it having cost so_far: None when the drawing is past a bound with it. What takes no flattening (its
/// outline but for the joins, its dashes, its area) is reckoned and checked first; then its lines, counted
/// no further than a shape may have (NBK_PAPER_MAX_SHAPE_LINES).
fn shape_cost(s: &NbkShape, tr: Affine, page: (f64, f64), so_far: &NbkPaintCost) -> Option<NbkPaintCost> {
    let scale = scale_of(tr);
    let sub = subpaths(&s.path);
    let len: f64 = sub.lens.iter().map(|l| l.0).sum();
    let subs = sub.lens.len() as f64;
    let stroke = s.stroke.as_ref().filter(|p| p.width > 0.0);
    let mut c = NbkPaintCost::default();
    if s.fill.is_some() {
        c.length += len * scale;
    }
    let (mut ends, mut join, mut pad) = (0.0, 0.0, 0.0);
    if let Some(p) = stroke {
        let w = p.width * scale;
        let dashes = dashes_of(p);
        let period: f64 = dashes.iter().sum();
        // (the ends a cap is drawn at: each dash's, else each open subpath's and each one of no length)
        ends = if period > 0.0 {
            let n: f64 = sub.lens.iter().map(|l| (l.0 / period + 1.0) * (dashes.len() / 2) as f64).sum();
            c.dashes += n;
            n
        } else {
            sub.lens.iter().filter(|l| !l.1 || l.0 == 0.0).count() as f64
        };
        join = p.miter_limit.max(4.0) * w;
        c.length += 2.0 * len * scale + 2.0 * ends * 4.0 * w + subs * join;
        pad = 0.5 * w * p.miter_limit.max(1.5);
    }
    // (the shape's box on the page, its pen's reach around it, as much of it as is on the page)
    if !sub.lens.is_empty() {
        let a = tr * sub.min;
        let b = tr * sub.max;
        let w = (b.x.min(page.0) + pad).min(page.0) - (a.x - pad).max(0.0);
        let h = (b.y.min(page.1) + pad).min(page.1) - (a.y - pad).max(0.0);
        c.area += (w.max(0.0) * h.max(0.0)) / (page.0 * page.1);
    }
    if !within(&sum(so_far, &c)) {
        return None;
    }
    if s.fill.is_some() {
        c.pieces += lines_of(&bez(&s.path), tr, TOLERANCE, NBK_PAPER_MAX_SHAPE_LINES)? as f64;
    }
    if stroke.is_some() {
        // (the flattened path is what is stroked: one piece a line, each side, and a join at each corner)
        let lines = lines_of(&bez(&s.path), Affine::IDENTITY, TOLERANCE / scale, NBK_PAPER_MAX_SHAPE_LINES)? as f64;
        c.length += lines * join;
        // (each side a line a piece, a join's at most four, a cap's at most three, a subpath's close)
        c.pieces += 2.0 * (lines + c.dashes) + 4.0 * (lines + subs) + 2.0 * ends * 3.0 + 2.0 * (subs + c.dashes);
    }
    Some(c)
}

/// What drawing layout l costs for a page of pw x ph whose ink is on a canvas of canvas_w x canvas_h,
/// reckoned from its paths alone; an error when it is past a bound (NBK_PAPER_MAX_*) or does not land
/// on the page (layout_transform).
pub fn layout_cost(l: &NbkLayout, canvas_w: f64, canvas_h: f64, pw: i32, ph: i32) -> Result<NbkPaintCost, &'static str> {
    let tr = layout_transform(l, canvas_w, canvas_h, pw, ph).ok_or(NBK_PAPER_BOUND)?;
    let page = (pw as f64, ph as f64);
    let mut c = NbkPaintCost::default();
    for s in &l.shapes {
        let one = shape_cost(s, tr, page, &c).ok_or(NBK_PAPER_BOUND)?;
        c = sum(&c, &one);
        // (a shape's pieces are its lines at the least: past a fill's lines, it is not drawn)
        if !(one.pieces <= NBK_PAPER_MAX_SHAPE_LINES as f64) || !within(&c) {
            return Err(NBK_PAPER_BOUND);
        }
    }
    Ok(c)
}

/// A colour as vello draws it: the notebook's ARGB, its alpha times the opacity.
fn colour(p: NbkPaint) -> AlphaColor<Srgb> {
    let a = ((p.argb >> 24) as f64 * p.opacity).round().clamp(0.0, 255.0) as u8;
    AlphaColor::from_rgba8((p.argb >> 16) as u8, (p.argb >> 8) as u8, p.argb as u8, a)
}

fn pen(p: &NbkPen) -> Stroke {
    let cap = match p.cap {
        NbkCap::Butt => Cap::Butt,
        NbkCap::Round => Cap::Round,
        NbkCap::Square => Cap::Square,
    };
    let join = match p.join {
        NbkJoin::Miter => Join::Miter,
        NbkJoin::Round => Join::Round,
        NbkJoin::Bevel => Join::Bevel,
    };
    let s = Stroke::new(p.width).with_caps(cap).with_join(join).with_miter_limit(p.miter_limit);
    let dashes = dashes_of(p);
    if dashes.iter().sum::<f64>() > 0.0 {
        s.with_dashes(p.dash_offset, dashes)
    } else {
        s
    }
}

/// How far across a line may lean and still be drawn upright, in page pixels. vello 0.3 carries a
/// row's winding from tile to tile, and can drop a line's for a row of tiles when the line runs within
/// its rounding of a tile's side without being upright (the stroker leaves lines a few thousandths of a
/// pixel off upright); an upright line it places exactly. So a line that leans this little is drawn
/// upright, each point at most this far from where it was.
const UPRIGHT: f32 = 1.0 / 64.0;

/// One fill of the picture: an outline's lines in page pixels (each subpath's points, closed), the box
/// they lie in, and its paint.
struct Outline {
    pts: Vec<(f32, f32)>,
    /// where each subpath ends in pts
    ends: Vec<u32>,
    /// the lines so far, the one that closes each subpath included
    lines: usize,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    paint: AlphaColor<Srgb>,
}

impl Outline {
    fn new(paint: AlphaColor<Srgb>) -> Outline {
        Outline { pts: Vec::new(), ends: Vec::new(), lines: 0, top: f32::MAX, bottom: f32::MIN, left: f32::MAX, right: f32::MIN, paint }
    }

    fn put(&mut self, x: f32, y: f32) -> Result<(), &'static str> {
        if self.pts.len() == self.pts.capacity() && self.pts.try_reserve(self.pts.len().max(64)).is_err() {
            return Err(NBK_PAPER_MEMORY);
        }
        self.pts.push((x, y));
        self.lines += 1;
        (self.left, self.right, self.top, self.bottom) = (self.left.min(x), self.right.max(x), self.top.min(y), self.bottom.max(y));
        Ok(())
    }

    /// Ends the subpath being drawn, if there is one: its closing line, when it would lean within
    /// UPRIGHT, made upright by a step across (which winds nothing).
    fn close(&mut self) -> Result<(), &'static str> {
        let from = self.ends.last().map_or(0, |&e| e as usize);
        if from == self.pts.len() {
            return Ok(());
        }
        let ((x0, _), (x1, y1)) = (self.pts[from], self.pts[self.pts.len() - 1]);
        if x1 != x0 && (x1 - x0).abs() <= UPRIGHT {
            self.put(x0, y1)?;
        }
        self.ends.try_reserve(1).map_err(|_| NBK_PAPER_MEMORY)?;
        self.ends.push(self.pts.len() as u32);
        Ok(())
    }

    /// Adds a point, a subpath's first when `starts` (its line is the one that closes the subpath): a
    /// line that would lean within UPRIGHT is made upright.
    fn push(&mut self, q: Point, starts: bool) -> Result<(), &'static str> {
        let (mut x, y) = (q.x as f32, q.y as f32);
        if starts {
            self.close()?;
        } else if let Some(&(px, _)) = self.pts.last() {
            if (x - px).abs() <= UPRIGHT {
                x = px;
            }
        }
        self.put(x, y)
    }
}

/// Flattens path p (in page pixels) into an outline painted `paint`, adding its lines to *lines: an
/// error when the shape has more than NBK_PAPER_MAX_SHAPE_LINES, the drawing more than
/// NBK_PAPER_MAX_LINES, or the memory is not there.
fn outline_of(p: &BezPath, paint: AlphaColor<Srgb>, lines: &mut usize) -> Result<Option<Outline>, &'static str> {
    let mut o = Outline::new(paint);
    let mut err = None;
    let fits = |o: &Outline| o.lines <= NBK_PAPER_MAX_SHAPE_LINES && *lines + o.lines <= NBK_PAPER_MAX_LINES;
    flatten_while(p, TOLERANCE, |el| {
        let done = match el {
            PathEl::MoveTo(q) => o.push(q, true),
            PathEl::LineTo(q) => o.push(q, false),
            _ => return true,
        };
        err = done.err().or((!fits(&o)).then_some(NBK_PAPER_BOUND));
        err.is_none()
    });
    if let Some(e) = err {
        return Err(e);
    }
    o.close()?;
    if !fits(&o) {
        return Err(NBK_PAPER_BOUND);
    }
    if o.pts.is_empty() {
        return Ok(None);
    }
    *lines += o.lines;
    // (all finite: the transform and the reader's reach make them so; an outline that is not is not drawn)
    Ok((o.left.is_finite() && o.right.is_finite() && o.top.is_finite() && o.bottom.is_finite()).then_some(o))
}

/// Path p with every curve flattened to lines in the box's pixels, `tolerance` from it, and when `dots`,
/// each subpath of no length made DOT long (along x, as SVG draws its caps). A subpath that is a move
/// alone has no length either, and SVG draws nothing of it.
fn centreline(p: &[NbkSeg], tolerance: f64, dots: bool) -> BezPath {
    let mut out = BezPath::new();
    let mut sub: Vec<PathEl> = Vec::new();
    let flush = |sub: &mut Vec<PathEl>, out: &mut BezPath| {
        let Some(PathEl::MoveTo(start)) = sub.first().copied() else { return };
        let still = sub.len() > 1 && sub.iter().all(|el| match *el {
            PathEl::MoveTo(q) | PathEl::LineTo(q) => q == start,
            _ => true,
        });
        if still && dots {
            out.move_to(start);
            out.line_to((start.x + DOT, start.y));
        } else {
            for &el in sub.iter() {
                out.push(el);
            }
        }
        sub.clear();
    };
    kurbo::flatten(bez(p).iter(), tolerance, |el| {
        if matches!(el, PathEl::MoveTo(_)) {
            flush(&mut sub, &mut out);
        }
        sub.push(el);
    });
    flush(&mut sub, &mut out);
    out
}

/// The outlines of layout l's shapes under transform tr, in the order they are drawn.
fn outlines(l: &NbkLayout, tr: Affine) -> Result<Vec<Outline>, &'static str> {
    let scale = scale_of(tr);
    let mut out: Vec<Outline> = Vec::new();
    out.try_reserve_exact(2 * l.shapes.len()).map_err(|_| NBK_PAPER_MEMORY)?;
    let mut lines = 0usize;
    let mut ctx = StrokeCtx::default();
    for s in &l.shapes {
        if let Some(f) = s.fill {
            if let Some(o) = outline_of(&(tr * bez(&s.path)), colour(f), &mut lines)? {
                out.push(o);
            }
        }
        if let Some(p) = s.stroke.as_ref().filter(|p| p.width > 0.0) {
            let style = pen(p);
            // (a subpath of no length draws its caps only when they are round or square)
            let line = centreline(&s.path, TOLERANCE / scale, p.cap != NbkCap::Butt);
            kurbo::stroke_with(line.iter(), &style, &StrokeOpts::default(), TOLERANCE / scale, &mut ctx);
            if let Some(o) = outline_of(&(tr * ctx.output().clone()), colour(p.paint), &mut lines)? {
                out.push(o);
            }
        }
    }
    Ok(out)
}

/// Rec. 709 luma, as a gray screen shows a picture (docs/FORMAT.md, Image papers).
fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((2126 * r as u32 + 7152 * g as u32 + 722 * b as u32 + 5000) / 10000) as u8
}

/// The picture of layout l for a page of pw x ph whose ink is on a canvas of canvas_w x canvas_h: 8-bit
/// gray, white where the layout draws nothing. Its cost (layout_cost) is taken from `budget` first. An
/// error when the drawing is past a bound, the notebook's budget has not that much left, or the memory
/// is not there.
pub fn layout_picture(l: &NbkLayout, canvas_w: f64, canvas_h: f64, pw: i32, ph: i32, budget: &mut NbkPaintBudget) -> Result<BgPicture, &'static str> {
    let cost = layout_cost(l, canvas_w, canvas_h, pw, ph)?;
    let tr = layout_transform(l, canvas_w, canvas_h, pw, ph).ok_or(NBK_PAPER_BOUND)?;
    if !budget.take(&cost) {
        return Err(NBK_PAPER_BUDGET);
    }
    // (a drawing refused from here on keeps the cost it took: the budget errs toward drawing less)
    let shapes = outlines(l, tr)?;
    let (w, h) = (pw as usize, ph as usize);
    let mut px: Vec<u8> = Vec::new();
    px.try_reserve_exact(w * h).map_err(|_| NBK_PAPER_MEMORY)?;
    // (one shape's elements at a time, for vello)
    let most = shapes.iter().map(|o| o.pts.len() + o.ends.len()).max().unwrap_or(0);
    let mut els: Vec<PathEl> = Vec::new();
    els.try_reserve_exact(most).map_err(|_| NBK_PAPER_MEMORY)?;
    let mut path = BezPath::from_vec(els);
    let band = BAND_ROWS.min(ph);
    let mut ctx = RenderContext::new(pw as u16, band as u16);
    let mut pix = Pixmap::new(pw as u16, band as u16);
    let mut res = Resources::default();
    let white = AlphaColor::from_rgba8(255, 255, 255, 255);
    let mut y0 = 0;
    while y0 < ph {
        let bh = band.min(ph - y0);
        ctx.reset_and_resize(pw as u16, bh as u16);
        pix.resize(pw as u16, bh as u16);
        ctx.set_transform(Affine::translate((0.0, -(y0 as f64))));
        ctx.set_fill_rule(Fill::NonZero);
        let (top, bottom) = (y0 as f32 - 1.0, (y0 + bh) as f32 + 1.0);
        for o in &shapes {
            // (a shape off this band, or wholly left or right of the page, changes none of its pixels)
            if o.bottom < top || o.top > bottom || o.right < 0.0 || o.left > pw as f32 {
                continue;
            }
            path.truncate(0);
            let mut from = 0usize;
            for &end in &o.ends {
                let pts = &o.pts[from..end as usize];
                if let Some((&first, rest)) = pts.split_first() {
                    path.move_to((first.0 as f64, first.1 as f64));
                    for &(x, y) in rest {
                        path.line_to((x as f64, y as f64));
                    }
                    path.close_path();
                }
                from = end as usize;
            }
            ctx.set_paint(o.paint);
            ctx.fill_path(&path);
        }
        ctx.flush();
        ctx.render_with(&mut pix, &mut res, RasterizerSettings { target_init: TargetInit::Clear(white), ..Default::default() });
        // (drawn over opaque white: every pixel is opaque, so its premultiplied channels are its own)
        px.extend(pix.data_as_u8_slice().chunks_exact(4).map(|p| luma(p[0], p[1], p[2])));
        y0 += bh;
    }
    Ok(BgPicture { px, w: pw, h: ph, ch: 1 })
}

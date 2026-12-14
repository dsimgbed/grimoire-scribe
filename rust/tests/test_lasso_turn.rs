// Not a port of a C test: turning and flipping a lasso selection (issue #375), the pure part (lasso.rs Turn,
// turn_spot, lasso_turned, link_turned; brush.rs brush_tip_turned and the tips it gives).
//
// The eight turns as matrices; points, tilts, link areas and outlines turned exactly, and four quarter turns or
// two flips putting a group of fractional points back to the very bits, the way Select mode does it (each turn
// from the selection before its first, turned by all of them together); where a turned selection goes (about the
// middle of its box, onto the page, refused when it is taller or wider than the page); the tips a turn gives,
// which compose as the turns do; and a turned stroke drawing as the stroke drawn and turned, pixel for pixel, for
// the pens whose look has a direction (the fountain pen's italic nib, the calligraphy pen upright and leaning,
// the highlighter's edge) as for a round one; and every tip variant reaching the renderer's fingerprint, so pictures
// another version drew of a page with turned strokes are not trusted.
mod testlib;
use grimoire::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use testlib::*;

const DPI: f32 = 300.0;

static SEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn rnd() -> u32 {
    let s = SEED.load(Ordering::Relaxed).wrapping_mul(1664525).wrapping_add(1013904223);
    SEED.store(s, Ordering::Relaxed);
    s >> 8
}
/// A float in lo..hi with every bit of its fraction used (not a whole or a short binary number).
fn frand(lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * (rnd() % 1_000_003) as f32 / 1_000_003.0
}

const ALL: [Turn; 8] = [
    Turn::IDENT,
    Turn::RIGHT,
    Turn { m: [[-1, 0], [0, -1]] },
    Turn::LEFT,
    Turn::FLIP_H,
    Turn::FLIP_V,
    Turn { m: [[0, 1], [1, 0]] },
    Turn { m: [[0, -1], [-1, 0]] },
];

fn pow(t: Turn, n: usize) -> Turn {
    (0..n).fold(Turn::IDENT, |a, _| a.then(t))
}

fn stroke_of(t: ToolKind, tip: u8, pts: &[(f32, f32)], tilt: (f32, f32), seed: u32) -> Box<Stroke> {
    let mut prm = ToolParams::default();
    tool_params_default(t, &mut prm);
    if t == TOOL_MARKER {
        // (the marker's default grain draws the paper's tooth, which belongs to the page, not the stroke: a turned
        // marker stroke shows the tooth of its new place, as a moved one does, LASSO-DESIGN.md 2)
        prm.grain = 0.0;
    }
    let mut s = stroke_new(t, &prm, seed);
    s.ext[2] = tip;
    for (k, &(x, y)) in pts.iter().enumerate() {
        let q = PenSample { x, y, pressure: 0.3 + 0.6 * ((k % 7) as f32 / 6.0), tilt_x: tilt.0, tilt_y: tilt.1, t_ms: k as u32 * 8 };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

/// A wandering line of n points about (cx, cy), every coordinate a full f32 fraction.
fn wander(cx: f32, cy: f32, n: usize) -> Vec<(f32, f32)> {
    let (mut x, mut y) = (cx, cy);
    (0..n)
        .map(|_| {
            x += frand(-6.0, 9.0);
            y += frand(-7.0, 7.0);
            (x, y)
        })
        .collect()
}

fn bits(s: &Stroke) -> Vec<[u32; 5]> {
    s.pts.iter().map(|q| [q.x.to_bits(), q.y.to_bits(), q.pressure.to_bits(), q.tilt_x.to_bits(), q.tilt_y.to_bits()]).collect()
}

// ---- 1. the turns ----

fn turns_compose() {
    // a quarter turn four times, a flip twice, and a turn and its opposite are no turn
    check!(pow(Turn::RIGHT, 4).is_ident());
    check!(pow(Turn::LEFT, 4).is_ident());
    check!(Turn::RIGHT.then(Turn::LEFT).is_ident());
    check!(pow(Turn::RIGHT, 3) == Turn::LEFT);
    check!(pow(Turn::FLIP_H, 2).is_ident() && pow(Turn::FLIP_V, 2).is_ident());
    check!(Turn::FLIP_H.then(Turn::FLIP_V) == pow(Turn::RIGHT, 2));
    check!(Turn::RIGHT.then(Turn::FLIP_H).then(Turn::LEFT).then(Turn::FLIP_V).is_ident());
    // the eight are a group: every product is one of them, and each has its inverse among them
    for a in ALL {
        for b in ALL {
            check!(ALL.contains(&a.then(b)));
        }
        check!(ALL.iter().any(|&b| a.then(b).is_ident()));
        check!(a.swaps() == (a.m[0][0] == 0));
    }
    // as the page is seen (y down): a quarter turn right takes right to down, left takes it up
    check!(Turn::RIGHT.apply(1.0, 0.0) == (0.0, 1.0) && Turn::RIGHT.apply(0.0, 1.0) == (-1.0, 0.0));
    check!(Turn::LEFT.apply(1.0, 0.0) == (0.0, -1.0));
    check!(Turn::FLIP_H.apply(3.0, 4.0) == (-3.0, 4.0) && Turn::FLIP_V.apply(3.0, 4.0) == (3.0, -4.0));
    // points: swapped and negated, never rounded (the very bits back after the inverse)
    SEED.store(0x7531, Ordering::Relaxed);
    for _ in 0..2000 {
        let (x, y) = (frand(-3000.0, 3000.0), frand(-3000.0, 3000.0));
        for t in ALL {
            let (u, v) = t.apply(x, y);
            check!(u.abs() == x.abs() || u.abs() == y.abs());
            let back = ALL.iter().find(|&&b| t.then(b).is_ident()).unwrap();
            let (p, q) = back.apply(u, v);
            check!(p.to_bits() == x.to_bits() && q.to_bits() == y.to_bits());
        }
    }
    // a rect: the same area turned, its width and height traded by a quarter turn
    let r = Rect { x: 100, y: 40, w: 30, h: 70 };
    check!(Turn::RIGHT.rect(r) == Rect { x: -110, y: 100, w: 70, h: 30 });
    check!(Turn::FLIP_H.rect(r) == Rect { x: -130, y: 40, w: 30, h: 70 });
    for t in ALL {
        let tr = t.rect(r);
        check!((tr.w, tr.h) == if t.swaps() { (r.h, r.w) } else { (r.w, r.h) });
        // its corners are the turned corners
        let (ax, ay) = t.apply_i(r.x, r.y);
        let (bx, by) = t.apply_i(r.x + r.w, r.y + r.h);
        check!(tr == Rect { x: ax.min(bx), y: ay.min(by), w: (ax - bx).abs(), h: (ay - by).abs() });
    }
}

// ---- 2. where a turned selection goes ----

fn turned_box_stays_on_the_page() {
    let (pw, ph) = (1860, 2480);
    let tb = |b: Rect, t: Turn| -> Option<Rect> {
        turn_spot(b, t, pw, ph).map(|sp| {
            let r = t.rect(b);
            Rect { x: r.x + sp.dx as i32, y: r.y + sp.dy as i32, ..r }
        })
    };
    // whole pixels, scale 1
    let b = Rect { x: 600, y: 900, w: 401, h: 120 };
    for t in ALL {
        let sp = turn_spot(b, t, pw, ph).unwrap();
        check!(sp.scale == 1.0 && sp.dx.fract() == 0.0 && sp.dy.fract() == 0.0);
    }
    // about the middle of its box (twice the middles within a pixel: an odd difference rounds the same way)
    for t in ALL {
        let r = tb(b, t).unwrap();
        check!((2 * r.x + r.w - (2 * b.x + b.w)).abs() <= 1 && (2 * r.y + r.h - (2 * b.y + b.h)).abs() <= 1);
    }
    // no turn and the flips keep the box where it is
    check!(tb(b, Turn::IDENT) == Some(b) && tb(b, Turn::FLIP_H) == Some(b) && tb(b, Turn::FLIP_V) == Some(b));
    check!(turn_spot(b, Turn::IDENT, pw, ph) == Some(Spot { dx: 0.0, dy: 0.0, scale: 1.0 }));
    // a quarter turn and its opposite: the same place, so turning back gives the box back
    check!(tb(b, Turn::RIGHT) == tb(b, Turn::LEFT));
    // a wide box at the page's edge: turned, it would leave the page, and is moved onto it by whole pixels
    let edge = Rect { x: 1500, y: 30, w: 300, h: 40 };
    let r = tb(edge, Turn::RIGHT).unwrap();
    check!((r.w, r.h) == (40, 300));
    check!(r.y == 0 && r.x >= 0 && r.x + r.w <= pw);
    let low = Rect { x: 20, y: 2440, w: 40, h: 30 };
    let r = tb(low, Turn::LEFT).unwrap();
    check!(r.y + r.h <= ph && r.x >= 0);
    // taller than the page is wide: no quarter turn (a flip still)
    let tall = Rect { x: 10, y: 100, w: 300, h: 1900 };
    check!(turn_spot(tall, Turn::RIGHT, pw, ph).is_none() && turn_spot(tall, Turn::LEFT, pw, ph).is_none());
    check!(turn_spot(tall, Turn::FLIP_H, pw, ph).is_some() && turn_spot(tall, Turn::FLIP_V, pw, ph).is_some());
    // the whole page fits only flipped (and sideways screens change nothing: the page is the page)
    let page = Rect { x: 0, y: 0, w: pw, h: ph };
    check!(tb(page, Turn::FLIP_H) == Some(page) && turn_spot(page, Turn::RIGHT, pw, ph).is_none());
    // a square page turns its whole
    check!(tb(Rect { x: 0, y: 0, w: 1404, h: 1404 }, Turn::RIGHT) == Some(Rect { x: 0, y: 0, w: 1404, h: 1404 }));
}

// ---- 3. a group turned and put back, as Select mode does it ----

/// Group g (lifted with box b) turned by t and put down on a page of the size given, as sel_turn puts it (the
/// group turned about the origin, then the spot): the strokes it appends.
fn put(g: &Group, b: Rect, t: Turn, w: i32, h: i32) -> Vec<Box<Stroke>> {
    let spot = turn_spot(b, t, w, h).unwrap();
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, w, h) == 0);
    let busy = [false; FLOOR_LAYERS];
    lasso_place(&mut c, &lasso_turned(g, t, DPI), spot, &HashMap::new(), None, &busy, DPI).unwrap().strokes
}

fn turns_give_back_the_very_points() {
    SEED.store(0x2468, Ordering::Relaxed);
    for (w, h) in [(1860, 2480), (1986, 2648), (1404, 1872)] {
        let mut p = page_new(w, h, PAPER_BLANK);
        page_add(&mut p, stroke_of(TOOL_BALLPOINT, 0, &wander(500.3, 700.7, 120), (0.0, 0.0), 11));
        page_add(&mut p, stroke_of(TOOL_FOUNTAIN, 0, &wander(620.1, 760.9, 80), (12.5, -31.25), 12));
        page_add(&mut p, stroke_of(TOOL_CALLIGRAPHY, 0, &wander(560.6, 820.2, 60), (-40.0, 22.75), 13));
        let mut hl = stroke_of(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, &wander(480.9, 650.4, 40), (0.0, 0.0), 14);
        hl.ext[2] |= 0x30; // (flag bits a later version may set: kept as they are)
        page_add(&mut p, hl);
        let g = lasso_lift(&p, &[0, 1, 2, 3], Vec::new(), DPI);
        let b = g.box_;
        let orig: Vec<_> = g.strokes.iter().map(|s| (bits(s), s.ext, s.seed, s.tool)).collect();
        let same = |v: &[Box<Stroke>]| v.len() == orig.len() && v.iter().zip(&orig).all(|(s, o)| bits(s) == o.0 && s.ext == o.1 && s.seed == o.2 && s.tool == o.3);
        // the turns since the first, together, each put down from the group before it: the identity gives the very
        // points, tilts, pressures and tips back, after four quarter turns either way and after two flips
        let mut total = Turn::IDENT;
        let mut seen = Vec::new();
        for k in 1..=4 {
            total = total.then(Turn::RIGHT);
            let v = put(&g, b, total, w, h);
            seen.push(same(&v));
            if k == 1 {
                // turned: every point moved, and the tips with a direction changed
                check!(v.iter().zip(&g.strokes).all(|(s, o)| s.pts.iter().zip(&o.pts).any(|(a, b)| a.x != b.x)));
                check!(stroke_tip(&v[1]) == TIP_FOUNTAIN_TURNED && stroke_tip(&v[2]) == TIP_CALLIGRAPHY_LEANS_LEFT);
                check!(stroke_tip(&v[3]) == TIP_HIGHLIGHTER_HORIZONTAL && v[3].ext[2] & 0xF0 == 0x30);
                check!(stroke_tip(&v[0]) == 0);
            }
        }
        check!(seen == [false, false, false, true]);
        let mut total = Turn::IDENT;
        for t in [Turn::LEFT, Turn::LEFT, Turn::LEFT, Turn::LEFT] {
            total = total.then(t);
        }
        check!(same(&put(&g, b, total, w, h)));
        check!(!same(&put(&g, b, Turn::FLIP_H, w, h)));
        check!(same(&put(&g, b, Turn::FLIP_H.then(Turn::FLIP_H), w, h)));
        check!(same(&put(&g, b, Turn::FLIP_V.then(Turn::FLIP_V), w, h)));
        check!(same(&put(&g, b, Turn::RIGHT.then(Turn::FLIP_H).then(Turn::LEFT).then(Turn::FLIP_V), w, h)));
        // a half turn twice over, and the half turn as two quarter turns, put down the same points
        let half = put(&g, b, Turn::RIGHT.then(Turn::RIGHT), w, h);
        let flips = put(&g, b, Turn::FLIP_H.then(Turn::FLIP_V), w, h);
        check!(half.iter().zip(&flips).all(|(a, b)| bits(a) == bits(b) && a.ext == b.ext));
    }
}

/// The reason a turn starts from the selection before its first: turning the last turn's result again rounds what
/// that turn rounded (moving a point back onto the page is an f32 sum), so four such turns do not give back the
/// points of fractional ink (this shows it, so the test above is about something).
fn turning_the_result_again_drifts() {
    SEED.store(0x1357, Ordering::Relaxed);
    let (w, h) = (1860, 2480);
    let mut p = page_new(w, h, PAPER_BLANK);
    page_add(&mut p, stroke_of(TOOL_BALLPOINT, 0, &wander(300.3, 1700.7, 400), (0.0, 0.0), 21));
    let g0 = lasso_lift(&p, &[0], Vec::new(), DPI);
    // about the middle of one square box each time (its turned box is itself): only the rounding can differ
    let b = Rect { x: 100, y: 1400, w: 900, h: 900 };
    let mut g = g0.clone();
    for _ in 0..4 {
        let v = put(&g, b, Turn::RIGHT, w, h);
        let mut q = page_new(w, h, PAPER_BLANK);
        for s in v {
            page_add(&mut q, s);
        }
        g = lasso_lift(&q, &[0], Vec::new(), DPI);
    }
    let (a, z) = (&g.strokes[0].pts, &g0.strokes[0].pts);
    check!(a.iter().zip(z).any(|(a, b)| a.x != b.x || a.y != b.y));
    check!(a.iter().zip(z).all(|(a, b)| (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01));
    // from the group before the first turn, the four together are no turn: the very points
    check!(bits(&put(&g0, b, pow(Turn::RIGHT, 4), w, h)[0]) == bits(&g0.strokes[0]));
}

// ---- 4. what has a direction ----

fn tilt_turns_with_the_points() {
    let p = ToolParams::default();
    for t in ALL {
        for &(tx, ty) in &[(20.0f32, -35.0f32), (0.0, 47.5), (-61.25, 3.5), (0.0, 0.0)] {
            let (ux, uy) = t.apply(tx, ty);
            // the lean (tan tx, tan ty), a vector on the page, turned as the points are
            let (lx, ly) = ((tx.to_radians()).tan(), (ty.to_radians()).tan());
            let (mx, my) = t.apply(lx, ly);
            check_near!((ux.to_radians()).tan(), mx, 1e-5);
            check_near!((uy.to_radians()).tan(), my, 1e-5);
            // how far it leans is the same (tilt widens and lightens by that alone)
            check_near!(brush_tilt(&p, ux, uy), brush_tilt(&p, tx, ty), 1e-6);
        }
    }
    // a group's points: each tilt swapped and negated with its point, exactly (a page file keeps hundredths of a
    // degree as i16, which negation keeps too)
    let mut pg = page_new(800, 800, PAPER_BLANK);
    page_add(&mut pg, stroke_of(TOOL_PENCIL, 0, &[(100.0, 100.0), (180.0, 140.0)], (25.5, -12.25), 3));
    let g = lasso_lift(&pg, &[0], Vec::new(), DPI);
    let r = lasso_turned(&g, Turn::RIGHT, DPI);
    check!(r.strokes[0].pts.iter().all(|q| q.tilt_x == 12.25 && q.tilt_y == 25.5));
    let f = lasso_turned(&g, Turn::FLIP_H, DPI);
    check!(f.strokes[0].pts.iter().all(|q| q.tilt_x == -25.5 && q.tilt_y == -12.25));
}

fn tips_compose_as_the_turns() {
    let cases: [(ToolKind, &[u8]); 7] = [
        (TOOL_FOUNTAIN, &[0, 1, 2, 3]),
        (TOOL_CALLIGRAPHY, &[0, 1]),
        (TOOL_HIGHLIGHTER, &[0, 1, 2]),
        (TOOL_BALLPOINT, &[0]),
        (TOOL_PENCIL, &[0]),
        (TOOL_INK_PEN, &[0]),
        (TOOL_ERASER, &[0]),
    ];
    for (tool, tips) in cases {
        for &v in tips {
            check!(brush_tip_known(tool, v));
            check!(brush_tip_turned(tool, v, Turn::IDENT.m) == v);
            for a in ALL {
                let va = brush_tip_turned(tool, v, a.m);
                check!(tips.contains(&va));
                for b in ALL {
                    check!(brush_tip_turned(tool, va, b.m) == brush_tip_turned(tool, v, a.then(b).m));
                }
            }
        }
    }
    // the fountain pen's four nibs: the eight turns of a square make four of 40 degrees, a line each
    check!(brush_tip_turned(TOOL_FOUNTAIN, 0, Turn::RIGHT.m) == TIP_FOUNTAIN_TURNED);
    check!(brush_tip_turned(TOOL_FOUNTAIN, 0, Turn::LEFT.m) == TIP_FOUNTAIN_TURNED);
    check!(brush_tip_turned(TOOL_FOUNTAIN, 0, Turn::FLIP_H.m) == TIP_FOUNTAIN_MIRRORED);
    check!(brush_tip_turned(TOOL_FOUNTAIN, 0, Turn::FLIP_V.m) == TIP_FOUNTAIN_MIRRORED);
    check!(brush_tip_turned(TOOL_FOUNTAIN, 0, Turn::FLIP_H.then(Turn::RIGHT).m) == TIP_FOUNTAIN_MIRRORED_TURNED);
    check!(brush_tip_turned(TOOL_FOUNTAIN, 0, Turn::RIGHT.then(Turn::RIGHT).m) == 0);
    // the calligraphy pen's upright lean: a quarter turn or a flip leans it the other way
    check!(brush_tip_turned(TOOL_CALLIGRAPHY, 0, Turn::RIGHT.m) == TIP_CALLIGRAPHY_LEANS_LEFT);
    check!(brush_tip_turned(TOOL_CALLIGRAPHY, 0, Turn::FLIP_V.m) == TIP_CALLIGRAPHY_LEANS_LEFT);
    check!(brush_tip_turned(TOOL_CALLIGRAPHY, 0, ALL[6].m) == 0);
    // the highlighter's edge: laid flat by a quarter turn, kept by a flip; the round tip stays round
    check!(brush_tip_turned(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, Turn::RIGHT.m) == TIP_HIGHLIGHTER_HORIZONTAL);
    check!(brush_tip_turned(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, Turn::FLIP_H.m) == TIP_HIGHLIGHTER_VERTICAL);
    check!(brush_tip_turned(TOOL_HIGHLIGHTER, 0, Turn::RIGHT.m) == 0);
    // a tip this version does not know is left as it is
    check!(!brush_tip_known(TOOL_FOUNTAIN, 9) && brush_tip_turned(TOOL_FOUNTAIN, 9, Turn::RIGHT.m) == 9);
    check!(brush_tip_turned(TOOL_FINELINER, TIP_FINELINER_INK, Turn::RIGHT.m) == TIP_FINELINER_INK);
    // white ink takes its texture's tip: a white fountain pen stroke's nib turns too
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_FOUNTAIN, &mut prm);
    let mut wf = stroke_new(TOOL_ERASER, &prm, erase_seed(TOOL_FOUNTAIN, 5));
    for k in 0..6 {
        stroke_append(&mut wf, &PenSample { x: 100.0 + k as f32 * 9.0, y: 120.0, pressure: 0.7, ..Default::default() }, DPI);
    }
    let mut pg = page_new(600, 600, PAPER_BLANK);
    page_add(&mut pg, stroke_of(TOOL_BALLPOINT, 0, &[(90.0, 110.0), (160.0, 130.0)], (0.0, 0.0), 2));
    page_add(&mut pg, wf);
    let g = lasso_lift(&pg, &[0], Vec::new(), DPI);
    check!(g.carried == 1);
    let r = lasso_turned(&g, Turn::RIGHT, DPI);
    check!(r.strokes.iter().any(|s| stroke_is_erase(s) && stroke_tip(s) == TIP_FOUNTAIN_TURNED));
}

/// Canvas c's pixels against o's turned by t and moved by (dx, dy) (whole px), as a stroke's points are: the
/// pixels that differ by more than 2 levels, those either one inks (darker than 250), and the largest difference.
fn compare_turned(o: &Canvas, c: &Canvas, t: Turn, dx: i32, dy: i32) -> (usize, usize, i32) {
    let (mut off, mut inked, mut most) = (0, 0, 0);
    for y in 0..o.h {
        for x in 0..o.w {
            // the pixel's middle (x + 0.5, y + 0.5) turned: the middle of the pixel it lands on
            let (u, v) = t.apply(2.0 * x as f32 + 1.0, 2.0 * y as f32 + 1.0);
            let (px, py) = (((u - 1.0) / 2.0) as i32 + dx, ((v - 1.0) / 2.0) as i32 + dy);
            if px < 0 || py < 0 || px >= c.w || py >= c.h {
                continue;
            }
            let (a, b) = (o.px[(y * o.stride + x) as usize] as i32, c.px[(py * c.stride + px) as usize] as i32);
            if a < 250 || b < 250 {
                inked += 1;
            }
            if (a - b).abs() > 2 {
                off += 1;
            }
            most = most.max((a - b).abs());
        }
    }
    (off, inked, most)
}

fn turned_strokes_draw_turned() {
    SEED.store(0x4242, Ordering::Relaxed);
    let (w, h) = (700, 700);
    let pts: Vec<(f32, f32)> = (0..90).map(|k| {
        let a = k as f32 * 0.11;
        (300.37 + 140.0 * a.cos() * (0.6 + 0.004 * k as f32), 320.61 + 90.0 * (1.7 * a).sin())
    }).collect();
    let mut tilted = ToolParams::default();
    tool_params_default(TOOL_CALLIGRAPHY, &mut tilted);
    let cases: [(&str, ToolKind, u8, (f32, f32)); 6] = [
        ("ballpoint", TOOL_BALLPOINT, 0, (0.0, 0.0)),
        ("fountain", TOOL_FOUNTAIN, 0, (0.0, 0.0)),
        ("calligraphy upright", TOOL_CALLIGRAPHY, 0, (0.0, 0.0)),
        ("calligraphy leaning", TOOL_CALLIGRAPHY, 0, (35.0, -20.0)),
        ("highlighter edge", TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, (0.0, 0.0)),
        ("marker without grain", TOOL_MARKER, 0, (0.0, 0.0)),
    ];
    for (name, tool, tip, tilt) in cases {
        let mut p = page_new(w, h, PAPER_BLANK);
        page_add(&mut p, stroke_of(tool, tip, &pts, tilt, 7));
        let mut o = Canvas::default();
        check!(canvas_init(&mut o, w, h) == 0);
        page_render(&mut o, &p, Rect { x: 0, y: 0, w, h }, DPI);
        let g = lasso_lift(&p, &[0], Vec::new(), DPI);
        for t in [Turn::RIGHT, Turn::LEFT, Turn::FLIP_H, Turn::FLIP_V, Turn::RIGHT.then(Turn::RIGHT)] {
            let spot = turn_spot(g.box_, t, w, h).unwrap();
            let turned = lasso_turned(&g, t, DPI);
            let draw = |grp: &Group| -> Canvas {
                let mut q = page_new(w, h, PAPER_BLANK);
                let mut c = Canvas::default();
                check!(canvas_init(&mut c, w, h) == 0);
                page_render(&mut c, &q, Rect { x: 0, y: 0, w, h }, DPI);
                let placed = lasso_place(&mut c, grp, spot, &HashMap::new(), None, &[false; FLOOR_LAYERS], DPI).unwrap();
                for s in placed.strokes {
                    page_add(&mut q, s);
                }
                let mut r = Canvas::default();
                check!(canvas_init(&mut r, w, h) == 0);
                page_render(&mut r, &q, Rect { x: 0, y: 0, w, h }, DPI);
                r
            };
            let c = draw(&turned);
            let (off, inked, most) = compare_turned(&o, &c, t, spot.dx as i32, spot.dy as i32);
            eprintln!("  {} {:?}: {} of {} inked px off by more than 2 levels, at most {}", name, t.m, off, inked, most);
            check!(inked > 1000);
            check!(off * 1000 <= inked); // (at most 0.1%: rounding where a dab's edge falls)
            // the same points with the tip kept as it was: a pen with a direction draws otherwise
            if tool != TOOL_BALLPOINT && tool != TOOL_MARKER && t.swaps() {
                let mut kept = turned.clone();
                for s in kept.strokes.iter_mut() {
                    s.ext[2] = tip;
                }
                let (off2, inked2, _) = compare_turned(&o, &draw(&kept), t, spot.dx as i32, spot.dy as i32);
                eprintln!("    with its tip as it was: {} of {} off", off2, inked2);
                if tilt == (0.0, 0.0) {
                    check!(off2 * 20 > inked2); // (more than 5% of it)
                }
            }
        }
    }
}

// ---- 5. links ----

fn links_turn_exactly() {
    let mut o = LinkOutline::default();
    o.n = 3;
    o.xy[0] = (110, 50);
    o.xy[1] = (160, 60);
    o.xy[2] = (120, 95);
    let l = NavLink { pid: 4, seed: 9, has_area: true, area: Rect { x: 100, y: 40, w: 70, h: 60 }, outline: o, ..Default::default() };
    let r = link_turned(&l, Turn::RIGHT);
    check!(r.area == Rect { x: -100, y: 100, w: 60, h: 70 });
    // (inside its area, turned with it: within() wants page coordinates, not yet put down)
    check!(r.outline.xy[..3].iter().all(|&(x, y)| (x as i32) >= r.area.x && (x as i32) <= r.area.x + r.area.w && (y as i32) >= r.area.y && (y as i32) <= r.area.y + r.area.h));
    check!(r.outline.xy[0] == (-50, 110));
    let mut back = l;
    for _ in 0..4 {
        back = link_turned(&back, Turn::RIGHT);
    }
    check!(back.area == l.area && back.outline.xy[..3] == l.outline.xy[..3]);
    // put down with the selection's spot: on the page, its seed and target kept for a move on its own page
    let b = Rect { x: 100, y: 40, w: 70, h: 60 };
    let sp = turn_spot(b, Turn::RIGHT, 1860, 2480).unwrap();
    let m = link_placed(&r, sp, 4, 9, "p7", 1860, 2480).unwrap();
    check!((m.area.w, m.area.h) == (60, 70) && m.area.x >= 0 && m.area.y >= 0);
    check!(m.outline.within(m.area) && m.outline.n == 3);
    // a link with no area (its ink carries it) is left as it is
    let bare = NavLink { pid: 4, seed: 10, ..Default::default() };
    check!(link_turned(&bare, Turn::FLIP_H).area == bare.area);
}

// ---- 6. the renderer's fingerprint sees every tip ----

// Pictures kept of a page (Pages previews, Library cards, kept drawings) are trusted only under the renderer's
// fingerprint, and a version that does not know a tip variant draws it with its tool's current tip. So every variant
// this build knows is on the fingerprint's ink page (page.rs page_ink_fingerprint_strokes), and that page drawn with
// any one of them unknown, as 2.3 draws a turned stroke, is another picture: neither version trusts the other's.
// A variant added later, or one left off the page, fails here.
fn every_tip_reaches_the_fingerprint() {
    let strokes = page_ink_fingerprint_strokes();
    for t in 0..PAGE_TOOLS as i32 {
        for v in 0..16u8 {
            check!(strokes.contains(&(ToolKind(t), v)) == brush_tip_known(ToolKind(t), v));
        }
    }
    for pair in [
        (TOOL_FOUNTAIN, TIP_FOUNTAIN_TURNED),
        (TOOL_FOUNTAIN, TIP_FOUNTAIN_MIRRORED),
        (TOOL_FOUNTAIN, TIP_FOUNTAIN_MIRRORED_TURNED),
        (TOOL_CALLIGRAPHY, TIP_CALLIGRAPHY_LEANS_LEFT),
        (TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_HORIZONTAL),
    ] {
        check!(strokes.contains(&pair));
    }
    // the ink half of the fingerprint is that page's drawing (at Smooth), hashed
    let fnv = |c: &Canvas| c.px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let base = ink_edges_as(InkEdges::Smooth, || page_ink_fingerprint_page_of(&strokes)).unwrap();
    check!(fnv(&base) == page_ink_fingerprint());
    for (k, &(t, v)) in strokes.iter().enumerate() {
        // (the current tip is what a version that does not know a variant draws: nothing to tell apart)
        if v == TIP_FIRST || v == brush_tip_current(t) {
            continue;
        }
        let mut unknown = strokes.clone();
        unknown[k] = (t, 15);
        check!(!brush_tip_known(t, 15));
        let c = ink_edges_as(InkEdges::Smooth, || page_ink_fingerprint_page_of(&unknown)).unwrap();
        check!(fnv(&c) != fnv(&base));
    }
}

#[test]
fn test_lasso_turn() {
    run!(turns_compose);
    run!(turned_box_stays_on_the_page);
    run!(turns_give_back_the_very_points);
    run!(turning_the_result_again_drifts);
    run!(tilt_turns_with_the_points);
    run!(tips_compose_as_the_turns);
    run!(turned_strokes_draw_turned);
    run!(links_turn_exactly);
    run!(every_tip_reaches_the_fingerprint);
    done();
}

// Not a port of a C test: Symmetry (issue #401), the pure part (lasso.rs symmetry_turns, symmetry_spot,
// stroke_mirrored, symmetry_seed, symmetry_mirrors_of).
//
// The modes and the mirrors each makes; a copy being the lasso's flip of its stroke put down across the page, bit
// for bit (points, tilts, pressures, tip, ext, tool), on upright, sideways and odd-sized pages; every mirrored point
// on the page, pixel column i on column pw - 1 - i and a point on the centre line on itself; tilts negated and tips
// mirrored as a flip turns them; a copy drawing exactly as its flipped twin, and as its stroke drawn and mirrored
// for the pens whose look has a direction; the copies' own seeds (white ink's texture kept); a stroke and its
// copies told apart from strokes that are not its mirrors (Shape the last stroke over a symmetric lift); and the
// copies drawn live as the pen moves (2.4, issue #429: symmetry_copy_new, symmetry_sample), the lift's copies point
// for point, and drawn in turns with the stroke the page's own pixels, but where two of them cross (the tiles the
// editor draws again at the lift).
mod testlib;
use grimoire::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use testlib::*;

const DPI: f32 = 300.0;
const HALF: Turn = Turn { m: [[-1, 0], [0, -1]] };
/// Upright, sideways (a landscape notebook's page), the larger Scribe's, and odd both ways.
const SIZES: [(i32, i32); 5] = [(1860, 2480), (2480, 1860), (1986, 2648), (1404, 1872), (1001, 777)];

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

fn stroke_of(t: ToolKind, tip: u8, pts: &[(f32, f32)], tilt: (f32, f32), seed: u32) -> Box<Stroke> {
    let mut prm = ToolParams::default();
    tool_params_default(t, &mut prm);
    if t == TOOL_MARKER {
        // (the marker's grain draws the paper's tooth, which belongs to the page, not the stroke)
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

/// The lasso's flip of s by t (lasso_turned) put down at the spot symmetry_spot gives (lasso_place): the twin a copy
/// must be.
fn twin(s: &Stroke, t: Turn, w: i32, h: i32) -> Box<Stroke> {
    let mut p = page_new(w, h, PAPER_BLANK);
    page_add(&mut p, s.clone().into());
    let g = lasso_lift(&p, &[0], Vec::new(), DPI);
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, w, h) == 0);
    let placed = lasso_place(&mut c, &lasso_turned(&g, t, DPI), symmetry_spot(t, w, h), &HashMap::new(), None, &[false; FLOOR_LAYERS], DPI).unwrap();
    placed.strokes.into_iter().next().unwrap()
}

fn render(w: i32, h: i32, strokes: Vec<Box<Stroke>>) -> Canvas {
    let mut p = page_new(w, h, PAPER_BLANK);
    for s in strokes {
        page_add(&mut p, s);
    }
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, w, h) == 0);
    page_render(&mut c, &p, Rect { x: 0, y: 0, w, h }, DPI);
    c
}

// ---- 1. the modes ----

fn modes_and_their_mirrors() {
    check!(symmetry_turns(SYMMETRY_OFF).is_empty());
    check!(symmetry_turns(SYMMETRY_LEFT_RIGHT) == [Turn::FLIP_H]);
    check!(symmetry_turns(SYMMETRY_TOP_BOTTOM) == [Turn::FLIP_V]);
    check!(symmetry_turns(SYMMETRY_FOUR_WAYS) == [Turn::FLIP_H, Turn::FLIP_V, HALF]);
    check!(Turn::FLIP_H.then(Turn::FLIP_V) == HALF);
    check!(symmetry_turns(-1).is_empty() && symmetry_turns(SYMMETRY_MODES).is_empty());
    check!(SYMMETRY_NAMES == ["off", "left-right", "top-bottom", "four-ways"] && SYMMETRY_MODES == 4);
    // across the page by its whole width or height, whole pixels, scale 1
    for (w, h) in SIZES {
        let sp = |t: Turn| {
            let s = symmetry_spot(t, w, h);
            (s.dx, s.dy, s.scale)
        };
        check!(sp(Turn::FLIP_H) == (w as f32, 0.0, 1.0));
        check!(sp(Turn::FLIP_V) == (0.0, h as f32, 1.0));
        check!(sp(HALF) == (w as f32, h as f32, 1.0));
    }
}

// ---- 2. a copy is the lasso's flip ----

fn a_copy_is_the_lasso_flip_put_across_the_page() {
    SEED.store(0x401, Ordering::Relaxed);
    for (w, h) in SIZES {
        let (cx, cy) = (w as f32 * 0.3, h as f32 * 0.35);
        let mut hl = stroke_of(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, &wander(cx - 40.3, cy + 20.7, 40), (0.0, 0.0), 14);
        hl.ext[2] |= 0x30; // (flag bits a later version may set: kept as they are)
        let strokes = [
            stroke_of(TOOL_BALLPOINT, 0, &wander(cx, cy, 120), (0.0, 0.0), 11),
            stroke_of(TOOL_FOUNTAIN, 0, &wander(cx + 20.1, cy + 60.9, 80), (12.5, -31.25), 12),
            stroke_of(TOOL_CALLIGRAPHY, 0, &wander(cx - 30.6, cy + 120.2, 60), (-40.0, 22.75), 13),
            hl,
            stroke_of(TOOL_PENCIL, 0, &[(cx + 0.37, cy + 0.61)], (0.0, 0.0), 15),
        ];
        for s in &strokes {
            for &t in symmetry_turns(SYMMETRY_FOUR_WAYS) {
                let c = stroke_mirrored(s, t, w, h, DPI);
                let tw = twin(s, t, w, h);
                check!(bits(&c) == bits(&tw));
                check!(c.ext == tw.ext && c.seed == tw.seed && c.tool == tw.tool && c.params.size_max_mm == tw.params.size_max_mm);
                check!(c.bbox == tw.bbox);
                // its ext bits but the tip are the stroke's, its seed is the stroke's (the editor gives it its own)
                check!(c.ext[2] & 0xF0 == s.ext[2] & 0xF0 && c.ext[..2] == s.ext[..2] && c.seed == s.seed);
            }
        }
    }
}

// ---- 3. on the page, pixel for pixel ----

fn mirrored_points_land_on_the_page() {
    SEED.store(0x2401, Ordering::Relaxed);
    for (w, h) in SIZES {
        let (fw, fh) = (w as f32, h as f32);
        // the corners and edges, and points anywhere on the page
        let mut pts: Vec<(f32, f32)> = vec![(0.0, 0.0), (fw, fh), (0.0, fh), (fw, 0.0), (fw / 2.0, fh / 2.0), (0.01, fh - 0.01)];
        for _ in 0..3000 {
            pts.push((frand(0.0, fw), frand(0.0, fh)));
        }
        let s = stroke_of(TOOL_BALLPOINT, 0, &pts, (0.0, 0.0), 3);
        for &t in symmetry_turns(SYMMETRY_FOUR_WAYS) {
            let c = stroke_mirrored(&s, t, w, h, DPI);
            check!(c.pts.len() == s.pts.len());
            for (p, q) in s.pts.iter().zip(&c.pts) {
                check!(q.x >= 0.0 && q.x <= fw && q.y >= 0.0 && q.y <= fh);
                let (fx, fy) = (t.m[0][0] < 0, t.m[1][1] < 0);
                // a coordinate the mirror leaves keeps its very bits
                check!(fx || q.x.to_bits() == p.x.to_bits());
                check!(fy || q.y.to_bits() == p.y.to_bits());
                // pixel column i (row j) lands on column w - 1 - i (row h - 1 - j), odd sizes too
                if fx && p.x.fract() != 0.0 && (fw - p.x).fract() != 0.0 && p.x < fw {
                    check!(q.x.floor() as i32 == w - 1 - p.x.floor() as i32);
                }
                if fy && p.y.fract() != 0.0 && (fh - p.y).fract() != 0.0 && p.y < fh {
                    check!(q.y.floor() as i32 == h - 1 - p.y.floor() as i32);
                }
            }
        }
        // a point on the centre line is its own mirror (its untilted pen's tilt negated: -0, as the lasso's flip)
        let mid = stroke_of(TOOL_BALLPOINT, 0, &[(fw / 2.0, 100.25), (fw / 2.0, 200.5)], (0.0, 0.0), 3);
        let m = stroke_mirrored(&mid, Turn::FLIP_H, w, h, DPI);
        check!(m.pts.iter().zip(&mid.pts).all(|(a, b)| a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits() && a.tilt_x == b.tilt_x));
    }
}

// ---- 4. tilt and tips ----

fn tilt_and_tips_follow_the_mirror() {
    let pts = [(300.25, 400.5), (340.75, 420.125), (390.5, 470.0)];
    for (tool, tips) in [(TOOL_FOUNTAIN, &[0u8, 1, 2, 3][..]), (TOOL_CALLIGRAPHY, &[0, 1]), (TOOL_HIGHLIGHTER, &[0, 1, 2]), (TOOL_PENCIL, &[0])] {
        for &v in tips {
            let s = stroke_of(tool, v, &pts, (21.5, -33.25), 9);
            for &t in symmetry_turns(SYMMETRY_FOUR_WAYS) {
                let c = stroke_mirrored(&s, t, 1860, 2480, DPI);
                check!(stroke_tip(&c) == brush_tip_turned(tool, v, t.m));
                let (tx, ty) = (if t.m[0][0] < 0 { -21.5 } else { 21.5 }, if t.m[1][1] < 0 { 33.25 } else { -33.25 });
                check!(c.pts.iter().all(|q| q.tilt_x == tx && q.tilt_y == ty));
            }
        }
    }
    // the fountain pen's nib mirrored by a flip, and back as it was by the half turn; the calligraphy pen's lean the
    // other way by a flip; the highlighter's edge kept by all three
    let f = stroke_of(TOOL_FOUNTAIN, 0, &pts, (0.0, 0.0), 9);
    check!(stroke_tip(&stroke_mirrored(&f, Turn::FLIP_H, 1860, 2480, DPI)) == TIP_FOUNTAIN_MIRRORED);
    check!(stroke_tip(&stroke_mirrored(&f, Turn::FLIP_V, 1860, 2480, DPI)) == TIP_FOUNTAIN_MIRRORED);
    check!(stroke_tip(&stroke_mirrored(&f, HALF, 1860, 2480, DPI)) == 0);
    let k = stroke_of(TOOL_CALLIGRAPHY, 0, &pts, (0.0, 0.0), 9);
    check!(stroke_tip(&stroke_mirrored(&k, Turn::FLIP_H, 1860, 2480, DPI)) == TIP_CALLIGRAPHY_LEANS_LEFT);
    check!(stroke_tip(&stroke_mirrored(&k, HALF, 1860, 2480, DPI)) == 0);
    let e = stroke_of(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, &pts, (0.0, 0.0), 9);
    check!(symmetry_turns(SYMMETRY_FOUR_WAYS).iter().all(|&t| stroke_tip(&stroke_mirrored(&e, t, 1860, 2480, DPI)) == TIP_HIGHLIGHTER_VERTICAL));
    // white ink takes its texture's tip, and keeps its texture
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_FOUNTAIN, &mut prm);
    let mut wf = stroke_new(TOOL_ERASER, &prm, erase_seed(TOOL_FOUNTAIN, 5));
    for &(x, y) in &pts {
        stroke_append(&mut wf, &PenSample { x, y, pressure: 0.7, ..Default::default() }, DPI);
    }
    let wc = stroke_mirrored(&wf, Turn::FLIP_H, 1860, 2480, DPI);
    check!(stroke_is_erase(&wc) && stroke_render_tool(&wc) == TOOL_FOUNTAIN && stroke_tip(&wc) == TIP_FOUNTAIN_MIRRORED);
}

// ---- 5. drawn ----

/// Canvas c's pixels against o's mirrored by t across a w x h canvas: the pixels that differ by more than 2 levels,
/// those either one inks (darker than 250), and the largest difference.
fn compare_mirrored(o: &Canvas, c: &Canvas, t: Turn) -> (usize, usize, i32) {
    let (mut off, mut inked, mut most) = (0, 0, 0);
    for y in 0..o.h {
        for x in 0..o.w {
            let px = if t.m[0][0] < 0 { o.w - 1 - x } else { x };
            let py = if t.m[1][1] < 0 { o.h - 1 - y } else { y };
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

fn copies_draw_as_their_flipped_twins() {
    SEED.store(0x4011, Ordering::Relaxed);
    for (w, h) in [(700, 600), (701, 523)] {
        let pts: Vec<(f32, f32)> = (0..90)
            .map(|k| {
                let a = k as f32 * 0.11;
                (200.37 + 120.0 * a.cos() * (0.6 + 0.004 * k as f32), 210.61 + 80.0 * (1.7 * a).sin())
            })
            .collect();
        let cases: [(&str, ToolKind, u8, (f32, f32)); 7] = [
            ("ballpoint", TOOL_BALLPOINT, 0, (0.0, 0.0)),
            ("pencil", TOOL_PENCIL, 0, (0.0, 0.0)),
            ("fountain", TOOL_FOUNTAIN, 0, (0.0, 0.0)),
            ("calligraphy upright", TOOL_CALLIGRAPHY, 0, (0.0, 0.0)),
            ("calligraphy leaning", TOOL_CALLIGRAPHY, 0, (35.0, -20.0)),
            ("highlighter edge", TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, (0.0, 0.0)),
            ("marker without grain", TOOL_MARKER, 0, (0.0, 0.0)),
        ];
        for (name, tool, tip, tilt) in cases {
            let s = stroke_of(tool, tip, &pts, tilt, 7);
            let o = render(w, h, vec![s.clone().into()]);
            for &t in symmetry_turns(SYMMETRY_FOUR_WAYS) {
                // the copy and the lasso's flip of the stroke draw the very same pixels
                let c = render(w, h, vec![stroke_mirrored(&s, t, w, h, DPI)]);
                let tw = render(w, h, vec![twin(&s, t, w, h)]);
                check!(c.px == tw.px);
                // and draw the stroke mirrored, but where a dab's edge rounds (the seed is the stroke's here: a
                // grain hashed on the place draws the grain of the new place, as a moved stroke's does)
                let (off, inked, most) = compare_mirrored(&o, &c, t);
                eprintln!("  {w}x{h} {name} {:?}: {off} of {inked} inked px off by more than 2 levels, at most {most}", t.m);
                check!(inked > 1000);
                if tool != TOOL_PENCIL {
                    check!(off * 1000 <= inked); // (at most 0.1%)
                }
                // with the tip kept as it was, a pen with a direction draws otherwise
                if tool == TOOL_FOUNTAIN || (tool == TOOL_CALLIGRAPHY && tilt == (0.0, 0.0) && t != HALF) {
                    let mut kept = stroke_mirrored(&s, t, w, h, DPI);
                    kept.ext[2] = tip;
                    if stroke_tip(&kept) != stroke_tip(&stroke_mirrored(&s, t, w, h, DPI)) {
                        let (off2, inked2, _) = compare_mirrored(&o, &render(w, h, vec![kept]), t);
                        eprintln!("    with its tip as it was: {off2} of {inked2} off");
                        check!(off2 * 20 > inked2);
                    }
                }
            }
        }
    }
}

// ---- 6. seeds ----

fn each_copy_has_a_seed_of_its_own() {
    SEED.store(0x5eed, Ordering::Relaxed);
    for _ in 0..5000 {
        let seed = rnd() ^ (rnd() << 16);
        let v: Vec<u32> = (0..=3).map(|k| if k == 0 { seed } else { symmetry_seed(seed, k, false) }).collect();
        for i in 0..4 {
            for j in 0..i {
                check!(v[i] != v[j]);
            }
        }
        // an erase stroke's copies keep its texture (white ink's), and still differ
        let e = erase_seed(TOOL_CHARCOAL, seed);
        let ev: Vec<u32> = (0..=3).map(|k| if k == 0 { e } else { symmetry_seed(e, k, true) }).collect();
        for i in 0..4 {
            check!(ev[i] >> 24 == e >> 24);
            for j in 0..i {
                check!(ev[i] != ev[j]);
            }
        }
    }
    // the same stroke's copy k always asks for the same seed
    check!(symmetry_seed(77, 2, false) == symmetry_seed(77, 2, false));
}

// ---- 7. a stroke and its copies told apart ----

fn copies_are_told_by_their_points() {
    SEED.store(0x7e11, Ordering::Relaxed);
    let (w, h) = (1860, 2480);
    let s = stroke_of(TOOL_INK_PEN, 0, &wander(400.3, 500.7, 50), (0.0, 0.0), 21);
    let mut cs: Vec<Box<Stroke>> = symmetry_turns(SYMMETRY_FOUR_WAYS).iter().map(|&t| stroke_mirrored(&s, t, w, h, DPI)).collect();
    for (k, c) in cs.iter_mut().enumerate() {
        c.seed = symmetry_seed(c.seed, k as u32 + 1, false);
    }
    check!(symmetry_mirrors_of(&s, &cs, w, h, DPI) == Some(vec![Turn::FLIP_H, Turn::FLIP_V, HALF]));
    check!(symmetry_mirrors_of(&s, &cs[1..2], w, h, DPI) == Some(vec![Turn::FLIP_V]));
    let swapped = vec![cs[2].clone(), cs[0].clone()];
    check!(symmetry_mirrors_of(&s, &swapped, w, h, DPI) == Some(vec![HALF, Turn::FLIP_H]));
    // none, a copy one ulp off, a copy of another page size, another stroke: not its mirrors
    check!(symmetry_mirrors_of(&s, &[], w, h, DPI).is_none());
    let mut nudged = cs[0].clone();
    nudged.pts[7].x = f32::from_bits(nudged.pts[7].x.to_bits() + 1);
    check!(symmetry_mirrors_of(&s, &[nudged], w, h, DPI).is_none());
    check!(symmetry_mirrors_of(&s, &cs[..1], 1404, 1872, DPI).is_none());
    let other = stroke_of(TOOL_INK_PEN, 0, &wander(900.3, 500.7, 50), (0.0, 0.0), 22);
    check!(symmetry_mirrors_of(&s, &[other], w, h, DPI).is_none());
}

// ---- 8. drawn live (#429) ----

/// Stroke s's copy by t built as the editor builds it while the pen moves: symmetry_copy_new, then each of s's points
/// mirrored (symmetry_sample) and appended in turn.
fn live_copy(s: &Stroke, t: Turn, w: i32, h: i32) -> Box<Stroke> {
    let mut c = symmetry_copy_new(s, t);
    for q in &s.pts {
        stroke_append(&mut c, &symmetry_sample(q, t, w, h), DPI);
    }
    c
}

fn live_copies_are_the_lifts_copies() {
    SEED.store(0x429, Ordering::Relaxed);
    for (w, h) in SIZES {
        let (cx, cy) = (w as f32 * 0.3, h as f32 * 0.35);
        let mut hl = stroke_of(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL, &wander(cx - 40.3, cy + 20.7, 40), (0.0, 0.0), 14);
        hl.ext[2] |= 0x30; // (flag bits a later version may set: kept as they are)
        let mut prm = ToolParams::default();
        tool_params_default(TOOL_FOUNTAIN, &mut prm);
        let mut white = stroke_new(TOOL_ERASER, &prm, erase_seed(TOOL_FOUNTAIN, 5));
        for (x, y) in wander(cx + 50.9, cy - 30.3, 30) {
            stroke_append(&mut white, &PenSample { x, y, pressure: frand(0.2, 0.9), tilt_x: 7.5, tilt_y: -3.25, t_ms: 4 }, DPI);
        }
        // on the centre lines, and past the page's edges (a copy there falls off the page as the stroke does)
        let (mx, my) = (w as f32 * 0.5, h as f32 * 0.5);
        let across: Vec<(f32, f32)> = (0..60).map(|k| (mx - 30.0 + k as f32 * 1.03, my + 20.0 - k as f32 * 0.71)).collect();
        let off: Vec<(f32, f32)> = (0..30).map(|k| (-20.5 + k as f32 * 2.1, h as f32 - 15.25 + k as f32 * 1.3)).collect();
        let strokes = [
            stroke_of(TOOL_BALLPOINT, 0, &wander(cx, cy, 120), (0.0, 0.0), 11),
            stroke_of(TOOL_FOUNTAIN, 0, &wander(cx + 20.1, cy + 60.9, 80), (12.5, -31.25), 12),
            stroke_of(TOOL_CALLIGRAPHY, 0, &wander(cx - 30.6, cy + 120.2, 60), (-40.0, 22.75), 13),
            hl,
            stroke_of(TOOL_PENCIL, 0, &[(cx + 0.37, cy + 0.61)], (0.0, 0.0), 15),
            stroke_of(TOOL_MARKER, TIP_MARKER_INK, &wander(cx + 70.3, cy - 50.1, 70), (3.0, 9.5), 16),
            stroke_of(TOOL_INK_PEN, TIP_INK_PEN_WET, &wander(cx - 70.7, cy - 20.9, 50), (0.0, 0.0), 17),
            stroke_of(TOOL_SPRAY, TIP_SPRAY_SPLATTER, &wander(cx + 11.1, cy + 200.3, 40), (0.0, 0.0), 18),
            stroke_of(TOOL_CHARCOAL, 0, &wander(cx - 90.1, cy + 90.7, 40), (15.0, 15.0), 19),
            stroke_of(TOOL_SHADER, 0, &wander(cx + 90.1, cy + 150.7, 40), (0.0, 0.0), 20),
            stroke_of(TOOL_BALLPOINT, TIP_BALLPOINT_CELLS, &wander(cx + 130.3, cy + 10.1, 40), (0.0, 0.0), 21),
            white,
            stroke_of(TOOL_INK_PEN, 0, &across, (0.0, 0.0), 22),
            stroke_of(TOOL_PENCIL, 0, &off, (0.0, 0.0), 23),
        ];
        for s in &strokes {
            for &t in symmetry_turns(SYMMETRY_FOUR_WAYS) {
                let c = live_copy(s, t, w, h);
                let m = stroke_mirrored(s, t, w, h, DPI);
                // every point to the bit (place, pressure, tilt) and its time; the box, the tip and every ext bit,
                // the tool, its feel and the seed (the editor gives either the same seed of its own)
                check!(bits(&c) == bits(&m));
                check!(c.pts.iter().map(|q| q.t_ms).eq(m.pts.iter().map(|q| q.t_ms)));
                check!(c.bbox == m.bbox);
                check!(c.ext == m.ext && c.tool == m.tool && c.params == m.params && c.seed == m.seed);
                // and as the copy grows, each point mirrored alone is the point the lift's copy has there
                let mut grown = symmetry_copy_new(s, t);
                for (k, q) in s.pts.iter().enumerate() {
                    stroke_append(&mut grown, &symmetry_sample(q, t, w, h), DPI);
                    let a = grown.pts[k];
                    check!(a.x.to_bits() == m.pts[k].x.to_bits() && a.y.to_bits() == m.pts[k].y.to_bits());
                }
            }
        }
    }
}

/// A stroke and its copies drawn as the editor draws them while the pen moves (#429): the stroke a point at a time,
/// and every `every` points the copies catching up with it, one after another, each copy with a brush of its own begun
/// before its first point, all on one canvas of the blank page.
fn draw_live(w: i32, h: i32, strokes: &[Box<Stroke>], every: usize) -> Canvas {
    let mut c = render(w, h, Vec::new());
    let mut bs: Vec<BrushState> = strokes
        .iter()
        .map(|s| {
            let mut b = BrushState::default();
            stroke_brush_begin(&mut b, s, DPI, None, 0, 0, 0);
            b
        })
        .collect();
    let n = strokes[0].pts.len();
    let mut drawn = vec![0usize; strokes.len()];
    for k in 0..n {
        brush_add(&mut bs[0], &mut c, &strokes[0].pts[k]);
        if (k + 1) % every == 0 || k + 1 == n {
            for j in 1..strokes.len() {
                while drawn[j] <= k {
                    brush_add(&mut bs[j], &mut c, &strokes[j].pts[drawn[j]]);
                    drawn[j] += 1;
                }
            }
        }
    }
    c
}

/// The tiles two or more of strokes draw into (stroke_mark_tiles), sealed: what the editor draws again at the lift.
fn tiles_met_twice(w: i32, h: i32, strokes: &[Box<Stroke>]) -> TileMask {
    let (mut seen, mut twice) = (tile_mask_new(w, h).unwrap(), tile_mask_new(w, h).unwrap());
    for s in strokes {
        let mut one = tile_mask_new(w, h).unwrap();
        stroke_mark_tiles(&mut one, s, DPI);
        tile_mask_seal(&mut one);
        let mut both = one.clone();
        tile_mask_and(&mut both, &seen);
        tile_mask_or(&mut twice, &both);
        tile_mask_or(&mut seen, &one);
    }
    tile_mask_seal(&mut twice);
    twice
}

fn copies_drawn_live_are_the_pages_pixels() {
    let (w, h) = (701, 523);
    let looks = [
        ("smooth", InkLook::SMOOTH),
        ("solid and dots", InkLook { edges: InkEdges::Solid, gray: GrayInk::Dots }),
    ];
    let cases: [(&str, ToolKind, u8); 9] = [
        ("ballpoint", TOOL_BALLPOINT, 0),
        ("pencil", TOOL_PENCIL, 0),
        ("fountain", TOOL_FOUNTAIN, 0),
        ("marker real ink", TOOL_MARKER, TIP_MARKER_INK),
        ("ink pen wet", TOOL_INK_PEN, TIP_INK_PEN_WET),
        ("charcoal", TOOL_CHARCOAL, 0),
        ("spray", TOOL_SPRAY, TIP_SPRAY_BLOTS),
        ("shader", TOOL_SHADER, 0),
        ("cells", TOOL_BALLPOINT, TIP_BALLPOINT_CELLS),
    ];
    for (look_name, look) in looks {
        ink_look_as(look, || {
            for (name, tool, tip) in cases {
                for mode in [SYMMETRY_LEFT_RIGHT, SYMMETRY_TOP_BOTTOM, SYMMETRY_FOUR_WAYS] {
                    for crossing in [false, true] {
                        // a loop in the top left quarter, or one over both centre lines (its copies cross it)
                        let (ox, oy) = if crossing { (w as f32 * 0.5 - 60.0, h as f32 * 0.5 - 50.0) } else { (90.0, 80.0) };
                        let pts: Vec<(f32, f32)> = (0..90)
                            .map(|k| {
                                let a = k as f32 * 0.11;
                                (ox + 60.37 + 50.0 * a.cos() * (0.6 + 0.004 * k as f32), oy + 50.61 + 40.0 * (1.7 * a).sin())
                            })
                            .collect();
                        let s = stroke_of(tool, tip, &pts, (11.0, -7.0), 31);
                        let mut all: Vec<Box<Stroke>> = vec![s.clone()];
                        for (k, &t) in symmetry_turns(mode).iter().enumerate() {
                            let mut c = live_copy(&s, t, w, h);
                            c.seed = symmetry_seed(s.seed, k as u32 + 1, false);
                            all.push(c);
                        }
                        let page = render(w, h, all.clone());
                        for every in [1, 4, 7] {
                            let mut live = draw_live(w, h, &all, every);
                            let twice = tiles_met_twice(w, h, &all);
                            // apart, the very pixels of the page; crossing, the same but in tiles two of them drew into
                            let mut off_twice = 0;
                            for y in 0..h {
                                for x in 0..w {
                                    let at = (y * live.stride + x) as usize;
                                    if live.px[at] != page.px[at] {
                                        check!(tile_mask_hits(&twice, Rect { x, y, w: 1, h: 1 }));
                                        off_twice += 1;
                                    }
                                }
                            }
                            if !crossing {
                                check!(!tile_mask_any(&twice) && live.px == page.px);
                            }
                            // those tiles drawn again from the page: the page's pixels, every one
                            if tile_mask_any(&twice) {
                                let mut p = page_new(w, h, PAPER_BLANK);
                                for st in &all {
                                    page_add(&mut p, st.clone());
                                }
                                let r = tile_mask_bounds(&twice);
                                page_render_tiles(&mut live, &p, r, &std::rc::Rc::new(twice), DPI);
                            }
                            if live.px != page.px {
                                eprintln!("  {look_name} {name} mode {mode} crossing {crossing} every {every}: not the page's pixels");
                            }
                            check!(live.px == page.px);
                            if crossing && every == 4 && mode == SYMMETRY_FOUR_WAYS {
                                eprintln!("  {look_name} {name} crossing, four ways: {off_twice} px drawn otherwise live, in the tiles drawn again");
                            }
                        }
                    }
                }
            }
        });
    }
}

#[test]
fn test_symmetry() {
    run!(modes_and_their_mirrors);
    run!(a_copy_is_the_lasso_flip_put_across_the_page);
    run!(mirrored_points_land_on_the_page);
    run!(tilt_and_tips_follow_the_mirror);
    run!(copies_draw_as_their_flipped_twins);
    run!(each_copy_has_a_seed_of_its_own);
    run!(copies_are_told_by_their_points);
    run!(live_copies_are_the_lifts_copies);
    run!(copies_drawn_live_are_the_pages_pixels);
    done();
}

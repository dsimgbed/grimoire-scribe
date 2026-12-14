// Not a port of a C test: Apply pen, a lasso selection restyled with the pen in use (issue #398), the pure part
// (lasso.rs lasso_restyled, restyle_changes) and how a page restyled as Select mode does it draws and is stored.
//
// A restyled stroke is the stroke drawn with the pen: its tool, the tip the pen's new strokes get and every field of
// the pen's feel, its own points and seed, the other ext bits kept; its box made again for the new reach. The page a
// restyle leaves (the selection taken off and put down again where it was, at the end of the page, with the erasing
// that goes with it) draws pixel for pixel as the same strokes drawn with that pen, white ink across them included.
// Erase strokes and floor markers are left as they are; widths a resize scaled become the pen's; the Ink pen is
// written as the fineliner's tip variant 1 and read back as the Ink pen; and a stroke the pen would not change is
// told apart from every one it would.
mod testlib;
use grimoire::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;
use testlib::*;

const DPI: f32 = 300.0;

fn whole(p: &Page) -> Rect {
    Rect { x: 0, y: 0, w: p.w, h: p.h }
}

fn render(p: &Page) -> Canvas {
    let mut c = Canvas::default();
    assert!(canvas_init(&mut c, p.w, p.h) == 0);
    page_render(&mut c, p, whole(p), DPI);
    c
}

fn paper_of(p: &Page) -> Rc<Vec<u8>> {
    let mut c = Canvas::default();
    assert!(canvas_init(&mut c, p.w, p.h) == 0);
    page_paper_render(&mut c, p, whole(p), DPI);
    Rc::new(c.px)
}

/// A tool's default feel.
fn feel(t: ToolKind) -> ToolParams {
    let mut p = ToolParams::default();
    tool_params_default(t, &mut p);
    p
}

/// A pen's feel made its own: wider, lighter or darker, grainier than its default, as a writer sets it in Pen feel.
fn own_feel(t: ToolKind) -> ToolParams {
    let mut p = feel(t);
    p.size_min_mm = (p.size_min_mm * 1.3).min(11.0);
    p.size_max_mm = (p.size_max_mm * 1.6).min(12.0);
    p.opacity_max = (p.opacity_max * 0.85).max(0.2);
    p.grain = (p.grain + 0.15).min(1.0);
    p.pressure_gamma = 1.3;
    p
}

/// Handwriting-like points about (cx, cy): a loop with its pressure and tilt changing as it goes, each point as a
/// page file keeps it (as the editor stores a sample before it draws it).
fn line(cx: f32, cy: f32, n: usize, k: u32) -> Vec<PenSample> {
    (0..n)
        .map(|i| {
            let a = i as f32 * 0.13 + k as f32;
            let mut q = PenSample {
                x: cx + 70.0 * a.cos() * (0.5 + 0.01 * i as f32) + 0.37 * k as f32,
                y: cy + 40.0 * (1.3 * a).sin(),
                pressure: 0.25 + 0.7 * ((i % 11) as f32 / 10.0),
                tilt_x: 20.0 + (i % 5) as f32 * 4.0,
                tilt_y: -10.0 + (i % 3) as f32 * 6.0,
                t_ms: i as u32 * 7,
            };
            sample_as_stored(&mut q);
            q
        })
        .collect()
}

/// A stroke drawn now with tool t and feel p, as editor.rs draw_begin makes one: its tip the tool's current one.
fn drawn(t: ToolKind, p: &ToolParams, seed: u32, pts: &[PenSample]) -> Box<Stroke> {
    let mut s = stroke_new(t, p, seed);
    stroke_mark_tip(&mut s);
    for q in pts {
        stroke_append(&mut s, q, DPI);
    }
    s
}

/// White ink with tool t's texture, across the points given.
fn white(t: ToolKind, size_mm: f32, seed: u32, pts: &[(f32, f32)]) -> Box<Stroke> {
    let mut p = feel(t);
    p.size_min_mm = size_mm;
    p.size_max_mm = size_mm;
    let mut s = stroke_new(TOOL_ERASER, &p, erase_seed(t, seed));
    stroke_mark_tip(&mut s);
    for w in pts.windows(2) {
        for j in 0..10 {
            let f = j as f32 / 10.0;
            stroke_append(&mut s, &PenSample { x: w[0].0 + (w[1].0 - w[0].0) * f, y: w[0].1 + (w[1].1 - w[0].1) * f, pressure: 0.8, ..Default::default() }, DPI);
        }
    }
    s
}

fn same_stroke(x: &Stroke, y: &Stroke) -> bool {
    let pts = |s: &Stroke| s.pts.iter().map(|q| [q.x.to_bits(), q.y.to_bits(), q.pressure.to_bits(), q.tilt_x.to_bits(), q.tilt_y.to_bits(), q.t_ms]).collect::<Vec<_>>();
    let prm = |s: &Stroke| (0..ToolParams::COUNT).map(|i| s.params.get(i).to_bits()).collect::<Vec<_>>();
    x.tool == y.tool && x.seed == y.seed && x.ext == y.ext && prm(x) == prm(y) && pts(x) == pts(y)
}

/// Select mode's restyle on page p: the ink at `sel` (ascending) lifted with its erasing, restyled with tool t and
/// feel f, taken off and put down again where it was at the end of the page, drawn onto the page's canvas as it
/// goes (select.rs sel_place_from with a pen). The canvas it drew.
fn restyle_on(p: &mut Page, sel: &[usize], t: ToolKind, f: &ToolParams) -> (Canvas, Placed) {
    let g = lasso_lift(p, sel, Vec::new(), DPI);
    let r = lasso_restyled(&g, t, f, DPI);
    for &i in sel.iter().rev() {
        page_remove(p, i as i32);
    }
    let mut c = render(p);
    let pr = paper_of(p);
    let mut busy = [false; FLOOR_LAYERS];
    layers_in_use(p, &mut busy);
    let placed = lasso_place(&mut c, &r, Spot { dx: 0.0, dy: 0.0, scale: 1.0 }, &HashMap::new(), Some((&pr, p.w)), &busy, DPI).unwrap();
    for s in &placed.strokes {
        page_add(p, Box::new((**s).clone()));
    }
    (c, placed)
}

// ---- 1. a restyled stroke is the stroke drawn with the pen ----

const PAIRS: [(ToolKind, u8, ToolKind); 8] = [
    (TOOL_BALLPOINT, 0, TOOL_MARKER),
    (TOOL_PENCIL, 0, TOOL_FOUNTAIN),
    (TOOL_FOUNTAIN, TIP_FOUNTAIN_MIRRORED_TURNED, TOOL_INK_PEN),
    (TOOL_MARKER, 0, TOOL_HIGHLIGHTER),
    (TOOL_INK_PEN, 0, TOOL_CALLIGRAPHY),
    (TOOL_CHARCOAL, 0, TOOL_PENCIL),
    (TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_HORIZONTAL, TOOL_CHARCOAL),
    (TOOL_CALLIGRAPHY, TIP_CALLIGRAPHY_LEANS_LEFT, TOOL_FOUNTAIN),
];

fn restyled_is_drawn_with_the_pen() {
    for (k, &(from, tip, to)) in PAIRS.iter().enumerate() {
        let pts = line(300.0, 300.0, 120, k as u32);
        let mut s = drawn(from, &feel(from), 0x3100 + k as u32, &pts);
        s.ext = [k as u8 % 3, 0, 0x50 | tip];
        let mut p = page_new(700, 600, PAPER_BLANK);
        page_add(&mut p, s);
        let g = lasso_lift(&p, &[0], Vec::new(), DPI);
        let f = own_feel(to);
        let r = lasso_restyled(&g, to, &f, DPI);
        check!(r.strokes.len() == 1 && r.ink == 1 && r.carried == 0);
        let x = &r.strokes[0];
        let want = drawn(to, &f, 0x3100 + k as u32, &pts);
        // the pen's tool, its new strokes' tip and its feel; the stroke's points and seed, its colour byte and
        // ext[2]'s flags kept
        check!(x.tool == to && stroke_tip(x) == brush_tip_current(to));
        check!(x.ext == [k as u8 % 3, 0, 0x50 | brush_tip_current(to)]);
        let mut plain = (**x).clone();
        plain.ext = want.ext;
        check!(same_stroke(&plain, &want));
        // its box made again for the pen's reach, and the group's box the ink's
        check!(x.bbox == want.bbox);
        check!(r.box_ == rect_intersect(want.bbox, whole(&p)));
        check!(stroke_is_ink(x));
    }
}

fn restyled_page_draws_as_drawn_with_the_pen() {
    for (k, &(from, tip, to)) in PAIRS.iter().enumerate() {
        let f = own_feel(to);
        let a = line(220.0, 200.0, 90, k as u32);
        let b = line(420.0, 330.0, 110, k as u32 + 7);
        let far = line(150.0, 520.0, 60, 3);
        // a neighbour drawn first, then the word: two strokes, white pencil across the first
        let across = [(200.0, 150.0), (260.0, 260.0)];
        let mut p = page_new(700, 640, PAPER_NARROW);
        page_add(&mut p, drawn(TOOL_BALLPOINT, &feel(TOOL_BALLPOINT), 0x77, &far));
        let mut s1 = drawn(from, &feel(from), 0x4100 + k as u32, &a);
        let mut s2 = drawn(from, &feel(from), 0x4200 + k as u32, &b);
        s1.ext[2] = tip;
        s2.ext[2] = tip;
        page_add(&mut p, s1);
        page_add(&mut p, s2);
        page_add(&mut p, white(TOOL_PENCIL, 1.2, 0x55, &across));
        let (c, placed) = restyle_on(&mut p, &[1, 2], to, &f);
        // (put down over paper: the floor plain, no marker, ordinary erase strokes)
        check!(placed.scoped == 0 && !page_layered(&p));
        // the same strokes drawn with the pen in that order (the white ink left behind erases nothing now)
        let mut want = page_new(700, 640, PAPER_NARROW);
        page_add(&mut want, drawn(TOOL_BALLPOINT, &feel(TOOL_BALLPOINT), 0x77, &far));
        page_add(&mut want, drawn(to, &f, 0x4100 + k as u32, &a));
        page_add(&mut want, drawn(to, &f, 0x4200 + k as u32, &b));
        page_add(&mut want, white(TOOL_PENCIL, 1.2, 0x55, &across));
        let got = render(&p);
        let off = got.px.iter().zip(&render(&want).px).filter(|(x, y)| x != y).count();
        if off > 0 {
            eprintln!("  {:?} to {:?}: {} px differ", from, to, off);
        }
        check!(off == 0);
        // and the canvas the restyle drew as it went is the page drawn afresh
        check!(c.px == got.px);
        // the page: the neighbour, the white ink where it was, the word restyled, its white ink after it
        check!(p.strokes.len() == 5);
        check!(p.strokes[3].tool == to && p.strokes[2].tool == to);
        check!(same_stroke(&p.strokes[1], &p.strokes[4]) && stroke_is_erase(&p.strokes[4]));
    }
}

// ---- 2. what a restyle leaves as it is ----

fn erasing_markers_and_links_stay() {
    // ink under the word and white ink across both: the word's erasing is scoped when it is put down over that ink
    let mut p = page_new(600, 500, PAPER_BLANK);
    let under = line(250.0, 250.0, 80, 9);
    page_add(&mut p, drawn(TOOL_MARKER, &feel(TOOL_MARKER), 0x91, &under));
    page_add(&mut p, drawn(TOOL_PENCIL, &feel(TOOL_PENCIL), 0x92, &line(260.0, 240.0, 100, 2)));
    page_add(&mut p, white(TOOL_ERASER, 2.0, 0, &[(230.0, 180.0), (300.0, 320.0)]));
    let link = NavLink { pid: 1, seed: 0x2222, has_area: true, area: Rect { x: 150, y: 120, w: 260, h: 260 }, ..Default::default() };
    let g = lasso_lift(&p, &[1], vec![link], DPI);
    check!(g.carried == 1);
    let f = own_feel(TOOL_CALLIGRAPHY);
    let r = lasso_restyled(&g, TOOL_CALLIGRAPHY, &f, DPI);
    check!(r.strokes.len() == g.strokes.len());
    for (x, y) in r.strokes.iter().zip(&g.strokes) {
        if stroke_is_ink(y) {
            check!(x.tool == TOOL_CALLIGRAPHY && x.seed == y.seed);
        } else {
            // the eraser's mark and the floor marker before it, bit for bit
            check!(same_stroke(x, y) && x.bbox == y.bbox);
        }
    }
    check!(r.strokes.iter().any(|s| is_floor_marker(s)));
    check!(r.links.len() == 1 && r.links[0].area == link.area && r.links[0].seed == link.seed);
    // the box: the restyled ink's and the link's area
    let ink = r.strokes.iter().find(|s| stroke_is_ink(s)).unwrap();
    check!(r.box_ == rect_intersect(rect_union(ink.bbox, link.area), whole(&p)));
    // put down: over the marker stroke, its erasing scoped so it never lightens that ink
    let before = render(&p);
    let n = p.strokes.len();
    let (c, placed) = restyle_on(&mut p, &[1], TOOL_CALLIGRAPHY, &f);
    check!(placed.scoped == 1 && page_layered(&p) && p.strokes.len() == n + 2);
    check!(c.px == render(&p).px);
    // (the marker ink is never lighter than before where the word did not cover it)
    let ink_rect = rect_intersect(p.strokes.iter().rev().find(|s| stroke_is_ink(s)).unwrap().bbox, whole(&p));
    let mut lighter = 0;
    for y in 0..p.h {
        for x in 0..p.w {
            if !rect_contains(ink_rect, x, y) && c.px[(y * c.stride + x) as usize] > before.px[(y * before.stride + x) as usize] {
                lighter += 1;
            }
        }
    }
    check!(lighter == 0);
}

fn resized_widths_become_the_pens() {
    let pts = line(300.0, 300.0, 60, 4);
    let mut p = page_new(700, 600, PAPER_BLANK);
    page_add(&mut p, drawn(TOOL_BALLPOINT, &feel(TOOL_BALLPOINT), 0x61, &pts));
    for k in [0.4f32, 1.7, 9.0] {
        let mut g = lasso_lift(&p, &[0], Vec::new(), DPI);
        lasso_scale_widths(&mut g, k);
        check!(g.strokes[0].params.size_max_mm != feel(TOOL_BALLPOINT).size_max_mm);
        // the pen's own widths, as drawn at 100%, whatever the resize made of them (past 12 mm too)
        let f = own_feel(TOOL_BALLPOINT);
        let r = lasso_restyled(&g, TOOL_BALLPOINT, &f, DPI);
        check!((0..ToolParams::COUNT).all(|i| r.strokes[0].params.get(i).to_bits() == f.get(i).to_bits()));
        check!(!restyle_changes(&r.strokes[0], TOOL_BALLPOINT, &f));
    }
}

// ---- 3. the page file ----

fn ink_pen_is_stored_as_the_fineliners_variant() {
    let mut p = page_new(700, 600, PAPER_BLANK);
    let mut s = drawn(TOOL_BALLPOINT, &feel(TOOL_BALLPOINT), 0x71, &line(300.0, 300.0, 50, 1));
    s.ext = [0, 0, 0x60];
    page_add(&mut p, s);
    let f = own_feel(TOOL_INK_PEN);
    restyle_on(&mut p, &[0], TOOL_INK_PEN, &f);
    // in memory the Ink pen's own tool and its current tip (the real-ink tip since 2.4, #388), ext[2]'s flags kept
    check!(p.strokes[0].tool == TOOL_INK_PEN && p.strokes[0].ext == [0, 0, 0x60 | brush_tip_current(TOOL_INK_PEN)]);
    let mut file = Vec::new();
    check!(page_serialize(&p, &mut file) == 0);
    // (a version 1 page: its 16 bytes and the stroke count, then the record: tool, ext[3], seed, the 13 floats)
    check!(file[20] == TOOL_FINELINER.0 as u8 && file[21..24] == [0, 0, 0x60 | TIP_FINELINER_INK_WET]);
    check!(u32::from_le_bytes([file[24], file[25], file[26], file[27]]) == 0x71);
    let mut back = None;
    check!(page_deserialize(&file, &mut back) == 0);
    let back = back.unwrap();
    check!(back.strokes.len() == 1 && same_stroke(&back.strokes[0], &p.strokes[0]));
    // and back to the ballpoint: its own id, its first tip
    restyle_on(&mut p, &[0], TOOL_BALLPOINT, &feel(TOOL_BALLPOINT));
    let mut file = Vec::new();
    check!(page_serialize(&p, &mut file) == 0);
    check!(file[20] == TOOL_BALLPOINT.0 as u8 && file[21..24] == [0, 0, 0x60]);
}

// ---- 4. which strokes a pen would change ----

fn what_a_pen_would_change() {
    let f = own_feel(TOOL_FOUNTAIN);
    let s = drawn(TOOL_FOUNTAIN, &f, 0x81, &line(300.0, 300.0, 30, 6));
    check!(!restyle_changes(&s, TOOL_FOUNTAIN, &f));
    // another tool, another tip (a turned nib), any one field of the feel
    check!(restyle_changes(&s, TOOL_MARKER, &f));
    let mut turned = s.clone();
    turned.ext[2] = TIP_FOUNTAIN_TURNED;
    check!(restyle_changes(&turned, TOOL_FOUNTAIN, &f));
    for i in 0..ToolParams::COUNT {
        let mut g = f;
        let v = g.get(i);
        *g.get_mut(i) = v + 0.01;
        check!(g.get(i) != v && restyle_changes(&s, TOOL_FOUNTAIN, &g));
    }
    // ext[2]'s flags and the colour byte are the stroke's own: not the pen's to change
    let mut flagged = s.clone();
    flagged.ext = [2, 0, 0x30];
    check!(!restyle_changes(&flagged, TOOL_FOUNTAIN, &f));
    // white ink and the precise eraser's marks: never
    let w = white(TOOL_FOUNTAIN, 1.0, 3, &[(10.0, 10.0), (60.0, 60.0)]);
    check!(!restyle_changes(&w, TOOL_FOUNTAIN, &f) && !restyle_changes(&w, TOOL_MARKER, &feel(TOOL_MARKER)));
    check!(!restyle_changes(&floor_marker_new(1), TOOL_MARKER, &feel(TOOL_MARKER)));
    // the highlighter's new strokes have its vertical edge: one with its round first tip would change
    let h = drawn(TOOL_HIGHLIGHTER, &feel(TOOL_HIGHLIGHTER), 0x82, &line(300.0, 300.0, 30, 7));
    check!(stroke_tip(&h) == TIP_HIGHLIGHTER_VERTICAL && !restyle_changes(&h, TOOL_HIGHLIGHTER, &feel(TOOL_HIGHLIGHTER)));
    let mut round = h.clone();
    round.ext[2] = TIP_FIRST;
    check!(restyle_changes(&round, TOOL_HIGHLIGHTER, &feel(TOOL_HIGHLIGHTER)));
}

#[test]
fn test_lasso_restyle() {
    run!(restyled_is_drawn_with_the_pen);
    run!(restyled_page_draws_as_drawn_with_the_pen);
    run!(erasing_markers_and_links_stay);
    run!(resized_widths_become_the_pens);
    run!(ink_pen_is_stored_as_the_fineliners_variant);
    run!(what_a_pen_would_change);
    done();
}

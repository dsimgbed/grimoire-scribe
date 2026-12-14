// Gray ink, Dots or Smooth (2.4, #418; brush.rs brush_ink_ruled, brush_ink_dots and the dotted deposit, page.rs
// stroke_dots): with Dots a gray stroke (every stroke the per-stroke gate takes that is not a solid pen's) draws as an
// ordered dither of its Smooth drawing against the pixels before it (a pixel goes to 0 once its Smooth value is at or
// below its share of what was there, any other keeps its value), the dither its own of seven screens (brush.rs
// dots_screen), so strokes of a gray build up where they cross as Smooth's do; every way a page is drawn gives the same
// pixels, the Shader's wash is dots as dense as its gray, the marker's real ink is dots denser where it pooled, the
// exclusions (ink feel: the wet Ink pen and the Spray; pixel art's cells) draw as with Smooth, an erase stroke restores
// a dot whole or not at all, the dots are where they were after the page file, the lasso's cut, compaction and a paste,
// and exports draw Smooth. Smooth is the renderer as before (test_golden's tables and
// fingerprint, test_ink_edges).
#![allow(clippy::needless_range_loop)]
#[path = "testlib/mod.rs"]
mod testlib;
use grimoire::prelude::*;
use std::collections::HashSet;
use std::rc::Rc;
use testlib::*;

const DPI: f32 = 300.0;

/// The page's ordered dither (brush.rs HALFTONE, page.rs OPACITY_DITHER): entry y * 8 + x for (x mod 8, y mod 8). Gray
/// ink's first screen.
const HALFTONE: [u8; 64] = [
    0, 32, 8, 40, 2, 34, 10, 42, 48, 16, 56, 24, 50, 18, 58, 26, 12, 44, 4, 36, 14, 46, 6, 38, 60, 28, 52, 20, 62, 30, 54, 22, 3, 35, 11, 43, 1, 33, 9,
    41, 51, 19, 59, 27, 49, 17, 57, 25, 15, 47, 7, 39, 13, 45, 5, 37, 63, 31, 55, 23, 61, 29, 53, 21,
];

// The screen stroke s's dots take: its seed's (brush.rs dots_screen, as brush_begin takes it).
fn screen_of(s: &Stroke) -> u8 {
    dots_screen(s.seed)
}

// The rule, as docs/DESIGN.md (Gray ink) writes it: a pixel that was `was` goes black once its Smooth value `sm` is at or
// below the share (b + 0.5) / 64 of it, b the entry there of the stroke's screen.
fn black_at(was: u8, sm: u8, x: i32, y: i32, screen: u8) -> bool {
    let b = dots_screen_entry(screen, x, y) as u32;
    was != 0 && sm as u32 * 128 <= (2 * b + 1) * was as u32
}

const DOTS: [InkLook; 2] = [InkLook { edges: InkEdges::Smooth, gray: GrayInk::Dots }, InkLook { edges: InkEdges::Solid, gray: GrayInk::Dots }];
const LOOKS: [InkLook; 4] = [InkLook::SMOOTH, InkLook { edges: InkEdges::Solid, gray: GrayInk::Smooth }, DOTS[0], DOTS[1]];

// The same look with Gray ink at Smooth: what a stroke Dots leaves out draws as.
fn smooth_of(l: InkLook) -> InkLook {
    InkLook { gray: GrayInk::Smooth, ..l }
}

fn params(t: ToolKind) -> ToolParams {
    let mut p = ToolParams::default();
    tool_params_default(t, &mut p);
    p
}

fn canvas(w: i32, h: i32) -> Canvas {
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, w, h) == 0);
    c
}

// A stroke across a w x h canvas: a wave from left to right, its pressure from p0 to p1, the pen tilted (tx, ty), with
// the tip its tool draws new strokes with.
fn wave(t: ToolKind, prm: &ToolParams, seed: u32, w: i32, h: i32, y: f32, p0: f32, p1: f32, tx: f32, ty: f32) -> Box<Stroke> {
    let mut s = stroke_new(t, prm, seed);
    stroke_mark_tip(&mut s);
    let n = 48;
    for k in 0..n {
        let f = k as f32 / (n - 1) as f32;
        let q = PenSample {
            x: 12.0 + f * (w as f32 - 24.0),
            y: (y + (h as f32 / 6.0) * (f * 9.0).sin()).clamp(4.0, h as f32 - 4.0),
            pressure: p0 + (p1 - p0) * f,
            tilt_x: tx,
            tilt_y: ty,
            t_ms: k as u32 * 7,
        };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

// s drawn over c sample by sample, as the editor draws it live, with the settings at l (an erase stroke restores toward
// `paper`, a canvas of c's size, or white).
fn draw(c: &mut Canvas, s: &Stroke, l: InkLook, paper: Option<&Canvas>) {
    ink_look_as(l, || {
        let mut b = BrushState::default();
        let pp = paper.map(|p| Rc::new(p.px.clone()));
        stroke_brush_begin(&mut b, s, DPI, pp, 0, 0, c.stride);
        for q in &s.pts {
            brush_add(&mut b, c, q);
        }
    });
}

// The backgrounds a stroke is checked over: white, a pencil line in grays, a ruled paper's gray lines, a picture's
// grays, an earlier solid stroke, and a pencil line in dots.
fn backgrounds(w: i32, h: i32) -> Vec<(&'static str, Canvas)> {
    let mut out = Vec::new();
    out.push(("white", canvas(w, h)));
    let mut pencil = params(TOOL_PENCIL);
    pencil.size_max_mm = 1.2;
    let line = wave(TOOL_PENCIL, &pencil, 11, w, h, h as f32 * 0.45, 0.3, 0.9, 40.0, 30.0);
    let mut c = canvas(w, h);
    draw(&mut c, &line, InkLook::SMOOTH, None);
    out.push(("pencil", c));
    let mut c = canvas(w, h);
    let mut y = 7;
    while y < h {
        canvas_fill(&mut c, Rect { x: 0, y, w, h: 2 }, 200);
        y += 23;
    }
    out.push(("rule", c));
    let mut c = canvas(w, h);
    for yy in 0..h {
        for xx in 0..w {
            c.px[(yy * c.stride + xx) as usize] = (110 + (xx * 3 + yy * 2) % 140) as u8;
        }
    }
    out.push(("picture", c));
    let mut c = canvas(w, h);
    draw(&mut c, &wave(TOOL_BALLPOINT, &params(TOOL_BALLPOINT), 13, w, h, h as f32 * 0.55, 0.6, 0.6, 0.0, 0.0), DOTS[1], None);
    out.push(("solid ink", c));
    let mut c = canvas(w, h);
    draw(&mut c, &line, DOTS[0], None);
    out.push(("pencil dots", c));
    out
}

// The gray strokes Dots draws, each with a name: the pencils and charcoal, the highlighter (each tip), the Shader, and
// the solid pens turned down to a light gray, given grain or shaded by tilt. (Not the marker's real ink: 2.3's solid
// line since the owner's pick of 2026-12-08, a solid pen.)
fn gray_strokes(w: i32, h: i32) -> Vec<(String, Box<Stroke>)> {
    let mut v = Vec::new();
    for (i, t) in [TOOL_PENCIL, TOOL_MECH_PENCIL, TOOL_CHARCOAL, TOOL_HIGHLIGHTER, TOOL_SHADER].into_iter().enumerate() {
        for (j, &(p0, p1)) in [(0.15, 0.15), (0.5, 0.5), (1.0, 1.0), (0.05, 0.95)].iter().enumerate() {
            v.push((format!("{} at {p0}..{p1}", tool_name(t)), wave(t, &params(t), 100 + i as u32 * 10 + j as u32, w, h, h as f32 * 0.5, p0, p1, 35.0, 25.0)));
        }
    }
    for tip in [TIP_FIRST, TIP_HIGHLIGHTER_HORIZONTAL] {
        let mut s = wave(TOOL_HIGHLIGHTER, &params(TOOL_HIGHLIGHTER), 140 + tip as u32, w, h, h as f32 * 0.5, 0.4, 1.0, 30.0, 40.0);
        s.ext[2] = tip;
        v.push((format!("the highlighter, tip {tip}"), s));
    }
    let mut light = params(TOOL_BALLPOINT);
    light.opacity_min = 0.5;
    light.opacity_max = 0.5;
    v.push(("a light ballpoint".into(), wave(TOOL_BALLPOINT, &light, 151, w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0)));
    let mut grainy = params(TOOL_FINELINER);
    grainy.grain = 1.0;
    grainy.size_max_mm = 2.0;
    v.push(("a grainy fineliner".into(), wave(TOOL_FINELINER, &grainy, 152, w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0)));
    let mut shaded = params(TOOL_BALLPOINT);
    shaded.tilt_opacity = 1.0;
    v.push(("a shaded ballpoint".into(), wave(TOOL_BALLPOINT, &shaded, 153, w, h, h as f32 * 0.5, 0.6, 0.6, 50.0, 50.0)));
    v
}

// The gate and the rules at the defaults (the owner's rulings of 2026-12-07: "dot feel on everything that's not ink
// feel"): Dots takes the pencils, charcoal, the highlighter (every tip) and the Shader, and a solid pen only turned
// down to a light gray, given grain or shaded by tilt; never a solid pen as it is (Ink edges' alone, the marker either
// tip among them: its real ink is 2.3's solid line since the owner's pick of 2026-12-08). The gate leaves out, for both
// settings, pixel art's cells (the ballpoint's tip 1), a colour of a palette, the eraser and a tool this build does not
// know; for Dots alone, ink feel (brush_ink_feel: the Ink pen's wet tip and the Spray), at any darkness and texture,
// which keep Ink edges' rule (the wet Ink pen Solid at the defaults). The Shader is never Solid, however dark Pen feel
// makes it.
fn the_gate_and_the_rule() {
    let gray = [TOOL_PENCIL, TOOL_MECH_PENCIL, TOOL_CHARCOAL, TOOL_HIGHLIGHTER, TOOL_SHADER];
    let real = [(TOOL_INK_PEN, TIP_INK_PEN_WET)];
    for t in 0..TOOL_COUNT as i32 {
        let t = ToolKind(t);
        let p = params(t);
        let tip = brush_tip_current(t);
        let want = gray.contains(&t);
        check!(brush_ink_dots(t, tip, &p, 0) == want);
        check!(brush_ink_dots(t, TIP_FIRST, &p, 0) == want);
        check!(!(brush_ink_dots(t, tip, &p, 0) && brush_ink_solid(t, tip, &p, 0)));
        check!(!brush_ink_dots(t, tip, &p, 3) && !brush_ink_solid(t, tip, &p, 3));
        for v in 0..16u8 {
            check!(brush_ink_feel(t, v) == (real.contains(&(t, v)) || t == TOOL_SPRAY));
        }
    }
    for tip in [TIP_HIGHLIGHTER_VERTICAL, TIP_HIGHLIGHTER_HORIZONTAL] {
        check!(brush_ink_dots(TOOL_HIGHLIGHTER, tip, &params(TOOL_HIGHLIGHTER), 0));
    }
    // the marker is a solid pen (Ink edges' alone), either tip: its real ink is 2.3's solid line since the owner's pick
    // of 2026-12-08, and still pools (brush_pools); turned down to a light gray it is Dots's, as any pen
    let mut dark_marker = params(TOOL_MARKER);
    dark_marker.opacity_min = 1.0;
    dark_marker.opacity_max = 1.0;
    let mut light_marker = params(TOOL_MARKER);
    light_marker.opacity_min = 0.3;
    light_marker.opacity_max = 0.4;
    for tip in [TIP_FIRST, TIP_MARKER_INK] {
        for p in [params(TOOL_MARKER), dark_marker] {
            check!(brush_ink_solid(TOOL_MARKER, tip, &p, 0) && !brush_ink_dots(TOOL_MARKER, tip, &p, 0));
        }
        check!(!brush_ink_solid(TOOL_MARKER, tip, &light_marker, 0) && brush_ink_dots(TOOL_MARKER, tip, &light_marker, 0));
    }
    check!(brush_pools(TOOL_MARKER, TIP_MARKER_INK) && brush_pools(TOOL_INK_PEN, TIP_INK_PEN_WET) && !brush_ink_feel(TOOL_MARKER, TIP_MARKER_INK));
    // the wet Ink pen is Solid at the defaults, as before
    check!(brush_ink_solid(TOOL_INK_PEN, TIP_INK_PEN_WET, &params(TOOL_INK_PEN), 0));
    // the exclusions of both settings, at any darkness and texture
    let mut light = params(TOOL_BALLPOINT);
    light.opacity_max = 0.3;
    light.grain = 1.0;
    for (t, tip, p) in [
        (TOOL_BALLPOINT, 1, params(TOOL_BALLPOINT)),
        (TOOL_BALLPOINT, 1, light),
        (TOOL_ERASER, TIP_FIRST, params(TOOL_ERASER)),
        (ToolKind(TOOL_COUNT as i32), TIP_FIRST, params(TOOL_PENCIL)),
    ] {
        for rule in [InkRule::Solid, InkRule::Dots] {
            check!(!brush_ink_ruled(t, tip, 0, rule));
        }
        check!(!brush_ink_dots(t, tip, &p, 0) && !brush_ink_solid(t, tip, &p, 0));
    }
    check!(brush_ink_dots(TOOL_BALLPOINT, TIP_FIRST, &light, 0));
    // Dots's alone: ink feel, turned light, given grain or shaded, is never dots, and is the Solid rule's
    let mut light_ink = params(TOOL_INK_PEN);
    light_ink.opacity_min = 0.2;
    light_ink.opacity_max = 0.3;
    light_ink.grain = 0.8;
    light_ink.tilt_opacity = 0.5;
    let mut real_tips: Vec<(ToolKind, u8)> = real.to_vec();
    for v in 0..SPRAY_PATTERNS {
        real_tips.push((TOOL_SPRAY, v));
    }
    for &(t, tip) in &real_tips {
        check!(brush_ink_ruled(t, tip, 0, InkRule::Solid) && !brush_ink_ruled(t, tip, 0, InkRule::Dots));
        let mut l = params(t);
        l.opacity_min = 0.2;
        l.opacity_max = 0.3;
        for p in [params(t), l, light_ink] {
            check!(!brush_ink_dots(t, tip, &p, 0));
        }
    }
    check!(brush_ink_dots(TOOL_INK_PEN, TIP_FIRST, &light_ink, 0)); // (the Ink pen's first tip is no ink feel)
    let mut dark = params(TOOL_SHADER);
    dark.opacity_min = 1.0;
    dark.opacity_max = 1.0;
    check!(brush_ink_ruled(TOOL_SHADER, TIP_FIRST, 0, InkRule::Dots) && brush_ink_dots(TOOL_SHADER, TIP_FIRST, &dark, 0) && !brush_ink_solid(TOOL_SHADER, TIP_FIRST, &dark, 0));
    // a solid pen given grain, Tilt lightens or a light gray is Dots's, as it is no longer Solid's
    for t in [TOOL_BALLPOINT, TOOL_FINELINER, TOOL_FOUNTAIN, TOOL_CALLIGRAPHY, TOOL_INK_PEN] {
        let mut grainy = params(t);
        grainy.grain = 0.2;
        let mut shaded = params(t);
        shaded.tilt_opacity = 0.05;
        for p in [grainy, shaded] {
            check!(brush_ink_dots(t, TIP_FIRST, &p, 0) && !brush_ink_solid(t, TIP_FIRST, &p, 0));
        }
    }
    check!(GrayInk::from_index(1) == GrayInk::Dots && GrayInk::from_index(0) == GrayInk::Smooth && GrayInk::from_index(7) == GrayInk::Smooth);
    check!(GrayInk::NAMES == ["smooth", "dots"] && GrayInk::Dots.name() == "dots");
    check!(gray_ink() == GrayInk::Smooth && ink_look() == InkLook::SMOOTH);
}

// Every gray stroke over every background, with Ink edges at either value: the Dots drawing is, pixel for pixel, 0 where
// the Smooth drawing over the same pixels has reached the pixel's threshold in the stroke's screen (black_at) and the
// background everywhere else: nothing but 0 changed, no gray made. Over white every stroke has black pixels, and the
// strokes between them take five screens or more. (The Shader's dots follow its
// coverage rather than its panel grays, so it is held to 0 or the background here, and the_shader_reads_as_a_shade
// measures its share.)
fn dots_are_the_dither_of_smooth() {
    let (w, h) = (260, 200);
    let mut crossed = 0i64;
    let strokes = gray_strokes(w, h);
    let mut screens = vec![false; dots_screens()];
    for (_, s) in &strokes {
        screens[screen_of(s) as usize] = true;
    }
    check!(screens.iter().filter(|&&b| b).count() >= 5);
    // (the first screen is the page's dither, HALFTONE)
    for i in 0..64 {
        check!(dots_screen_entry(0, i % 8, i / 8) == HALFTONE[i as usize]);
    }
    for (name, bg) in backgrounds(w, h) {
        for (what, s) in &strokes {
            check!(stroke_may_be_dots(s));
            let exact = s.tool != TOOL_SHADER;
            let sc = screen_of(s);
            for l in DOTS {
                let mut smooth = bg.clone();
                draw(&mut smooth, s, smooth_of(l), None);
                let mut dots = bg.clone();
                draw(&mut dots, s, l, None);
                let mut wrong = 0;
                for i in 0..(w * h) as usize {
                    let (x, y) = (i as i32 % w, i as i32 / w);
                    let pre = bg.px[i];
                    let want = if black_at(pre, smooth.px[i], x, y, sc) { 0 } else { pre };
                    wrong += (exact && dots.px[i] != want) as i32;
                    crossed += (exact && want == 0 && pre != 0) as i64;
                    check!(dots.px[i] == 0 || dots.px[i] == pre);
                }
                check!(wrong == 0);
                if wrong != 0 {
                    eprintln!("  {what} over {name} at {l:?}: {wrong} pixels");
                }
                if name == "white" {
                    check!(dots.px.contains(&0));
                }
            }
        }
    }
    check!(crossed > 200_000);
}

// The exclusions draw at Dots exactly as at Smooth, over pencil dots, solid ink and a ruled paper's lines: ink feel (the
// Spray in each pattern, the wet Ink pen at the defaults, turned light or given grain), pixel art's
// cells (a ballpoint stroke with TIP_BALLPOINT_CELLS, issue #406: each cell its exact gray) and their white runs (white
// ink of the ballpoint's texture with that tip: solid white), a colour of a palette, and the solid pens with Ink edges
// at Smooth.
fn the_exclusions_draw_smooth() {
    let (w, h) = (260, 200);
    let mut bg = backgrounds(w, h).remove(5).1; // the pencil dots
    draw(&mut bg, &wave(TOOL_BALLPOINT, &params(TOOL_BALLPOINT), 21, w, h, h as f32 * 0.3, 0.7, 0.7, 0.0, 0.0), DOTS[1], None);
    for (i, v) in bg.px.iter_mut().enumerate() {
        if (i as i32 / w) % 23 == 7 && *v == 255 {
            *v = 200;
        }
    }
    let mut strokes: Vec<(String, Box<Stroke>, bool)> = Vec::new();
    for v in 0..SPRAY_PATTERNS {
        let mut s = wave(TOOL_SPRAY, &params(TOOL_SPRAY), 40 + v as u32, w, h, h as f32 * 0.5, 0.3, 1.0, 0.0, 0.0);
        s.ext[2] = (s.ext[2] & 0xF0) | v;
        strokes.push((format!("the Spray, pattern {v}"), s, false));
    }
    for (what, opacity, grain) in [("light", 0.3f32, 0.0f32), ("grainy", 1.0, 0.8)] {
        let mut prm = params(TOOL_INK_PEN);
        prm.opacity_min = opacity;
        prm.opacity_max = opacity;
        prm.grain = grain;
        let s = wave(TOOL_INK_PEN, &prm, 50, w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0);
        check!(stroke_tip(&s) == TIP_INK_PEN_WET);
        strokes.push((format!("the wet Ink pen, {what}"), s, false));
    }
    // (at the defaults, written slowly so it pools: Solid's with Ink edges at Solid, Smooth's at Smooth)
    let mut slow = stroke_new(TOOL_INK_PEN, &params(TOOL_INK_PEN), 51);
    stroke_mark_tip(&mut slow);
    for k in 0..40 {
        stroke_append(&mut slow, &PenSample { x: 20.0 + 5.5 * k as f32, y: 100.0, pressure: 0.6, t_ms: k * 40, ..Default::default() }, DPI);
    }
    strokes.push(("the wet Ink pen at the defaults, slow".into(), slow, true));
    for opacity in [1.0f32, 0.3] {
        let mut prm = params(TOOL_BALLPOINT);
        prm.opacity_max = opacity;
        prm.opacity_min = opacity;
        let mut s = wave(TOOL_BALLPOINT, &prm, 35, w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0);
        s.ext[2] = TIP_BALLPOINT_CELLS;
        check!(brush_cells(stroke_render_tool(&s), stroke_tip(&s)));
        strokes.push((format!("a cell stroke at {opacity}"), s, false));
        let mut white = wave(TOOL_ERASER, &prm, erase_seed(TOOL_BALLPOINT, 37), w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0);
        white.ext[2] = TIP_BALLPOINT_CELLS;
        check!(brush_cells(stroke_render_tool(&white), stroke_tip(&white)));
        strokes.push((format!("a white run at {opacity}"), white, false));
    }
    let mut coloured = wave(TOOL_PENCIL, &params(TOOL_PENCIL), 36, w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0);
    coloured.ext[0] = 3;
    strokes.push(("a pencil in a colour".into(), coloured, false));
    for t in [TOOL_BALLPOINT, TOOL_FINELINER, TOOL_FOUNTAIN, TOOL_CALLIGRAPHY, TOOL_INK_PEN] {
        strokes.push((format!("{} at Ink edges' Smooth", tool_name(t)), wave(t, &params(t), 40 + t.0 as u32, w, h, h as f32 * 0.5, 0.6, 0.6, 0.0, 0.0), true));
    }
    for (what, s, pen) in &strokes {
        check!(!stroke_may_be_dots(s));
        check!(*pen || !stroke_may_be_solid(s));
        let looks: &[InkLook] = if *pen { &DOTS[..1] } else { &DOTS };
        for &l in looks {
            let mut smooth = bg.clone();
            draw(&mut smooth, s, smooth_of(l), None);
            let mut dots = bg.clone();
            draw(&mut dots, s, l, None);
            check!(smooth.px != bg.px);
            check!(dots.px == smooth.px);
            if dots.px != smooth.px {
                eprintln!("  {what} at {l:?} differs from Smooth");
            }
        }
    }
}

// n seeds from `from` on whose strokes take n different screens.
fn seeds_apart(n: usize, from: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut seed = from;
    while out.len() < n {
        if !out.iter().any(|&o| dots_screen(o) == dots_screen(seed)) {
            out.push(seed);
        }
        seed += 1;
    }
    out
}

// The Shader at Dots (the owner's ruling of 2026-12-07): its wash, all light grays, is a shade of black dots as dense
// as the gray it lays with Smooth. A Shader stroke at the defaults, light, medium and firm: inside the stroke the share
// of black pixels is the share of the way its Smooth gray goes toward black (the mean of 1 - value / 255 over the same
// pixels) within 8%, never none, and a firmer stroke is denser (the wash's coverage decides, not its 16 panel grays:
// stamp_wash). Over a ruled paper's gray lines the same, from the line's gray. A second pass over the same place, on
// another screen (the owner's ruling of 2026-12-07, "let overlaps build up darker"), darkens it as Smooth's does: its
// share of black is Smooth's two passes' gray within 8% and 0.03. Its dots are page-fixed: the stroke drawn 3 px to the
// right has other dots in the same places of the stroke.
fn the_shader_reads_as_a_shade() {
    let (w, h) = (360, 200);
    let seeds = seeds_apart(2, 200);
    let shade = |pressure: f32, passes: u32, bg: &Canvas, l: InkLook| {
        let mut c = bg.clone();
        for k in 0..passes {
            let mut s = stroke_new(TOOL_SHADER, &params(TOOL_SHADER), seeds[k as usize]);
            stroke_mark_tip(&mut s);
            for i in 0..40 {
                stroke_append(&mut s, &PenSample { x: 30.0 + 7.5 * i as f32, y: 100.0, pressure, t_ms: i * 12, ..Default::default() }, DPI);
            }
            draw(&mut c, &s, l, None);
        }
        c
    };
    let mut ruled = canvas(w, h);
    for (i, v) in ruled.px.iter_mut().enumerate() {
        if (i as i32 / w) % 23 == 7 {
            *v = 200;
        }
    }
    let mut last = 0.0f64;
    let mut one_pass = 0.0f64;
    for (pressure, passes) in [(0.25f32, 1u32), (0.5, 1), (1.0, 1), (0.5, 2)] {
        for (name, bg) in [("white", canvas(w, h)), ("ruled", ruled.clone())] {
            let smooth = shade(pressure, passes, &bg, InkLook::SMOOTH);
            let dots = shade(pressure, passes, &bg, DOTS[0]);
            // inside the stroke: rows 90..110, columns 60..280, the pixels Smooth darkened
            let (mut black, mut want, mut n) = (0f64, 0f64, 0);
            for y in 90..110 {
                for x in 60..280 {
                    let i = (y * w + x) as usize;
                    let pre = bg.px[i] as f64;
                    if (smooth.px[i] as f64) < pre {
                        n += 1;
                        want += 1.0 - smooth.px[i] as f64 / pre;
                        black += (dots.px[i] == 0) as i32 as f64;
                    }
                    check!(dots.px[i] == 0 || dots.px[i] == bg.px[i]);
                }
            }
            let share = black / n.max(1) as f64;
            let gray = want / n.max(1) as f64;
            check!(n > 2000 && black > 0.0 && gray > 0.05);
            let slack = if passes == 1 { 0.08 * gray } else { 0.08 * gray + 0.03 };
            check!((share - gray).abs() <= slack);
            if (share - gray).abs() > slack {
                eprintln!("  the Shader at {pressure}, {passes} pass(es), over {name}: {share:.3} black for a gray of {gray:.3}");
            }
            if name == "white" && passes == 1 {
                check!(share > last);
                last = share;
                if pressure == 0.5 {
                    one_pass = share;
                }
            }
            if name == "white" && passes == 2 {
                // (clearly darker than one pass: most of the way to Smooth's composite of two)
                check!(share >= one_pass + 0.6 * one_pass * (1.0 - one_pass));
            }
        }
    }
    // a second pass: Smooth darker, and Dots
    let white = canvas(w, h);
    check!(shade(0.5, 2, &white, InkLook::SMOOTH).px != shade(0.5, 1, &white, InkLook::SMOOTH).px);
    for l in DOTS {
        let (one, two) = (shade(0.5, 1, &white, l), shade(0.5, 2, &white, l));
        let blacks = |c: &Canvas| c.px.iter().filter(|&&v| v == 0).count();
        check!(blacks(&two) > blacks(&one) + blacks(&one) / 2);
        check!(one.px.iter().zip(&two.px).all(|(&a, &b)| a != 0 || b == 0)); // (a dot stays a dot)
    }
    // page-fixed: the same stroke 3 px to the right is not the same dots moved
    let mut s = stroke_new(TOOL_SHADER, &params(TOOL_SHADER), 300);
    let mut moved = stroke_new(TOOL_SHADER, &params(TOOL_SHADER), 300);
    for i in 0..40 {
        let q = PenSample { x: 30.0 + 7.5 * i as f32, y: 100.0, pressure: 0.5, t_ms: i * 12, ..Default::default() };
        stroke_append(&mut s, &q, DPI);
        stroke_append(&mut moved, &PenSample { x: q.x + 3.0, ..q }, DPI);
    }
    let (mut a, mut b) = (canvas(w, h), canvas(w, h));
    draw(&mut a, &s, DOTS[1], None);
    draw(&mut b, &moved, DOTS[1], None);
    let mut differ = 0;
    for y in 90..110 {
        for x in 60..280 {
            differ += (a.px[(y * w + x) as usize] != b.px[(y * w + x + 3) as usize]) as i32;
        }
    }
    check!(differ > 200);
}

// Overlaps build up darker (the owner's ruling of 2026-12-07): two crossing strokes of one gray, a ballpoint turned down
// to 30% and to 50% (about 0.29 and 0.48 of the way to black, each in dots), on two screens. Where they cross, the share
// of black pixels is clearly more than either has alone (by a fifth of the white each leaves, at the least) and is
// Smooth's composite there (the mean of 1 - value / 255 of the two drawn Smooth) within 0.07; on the same screen they
// cross as one stroke (the share where they cross is either's own, within 0.03), as every pair did before. A stroke over
// itself is as before: a ballpoint at 50% that goes right and comes back along the same line is, pixel for pixel, its
// Smooth drawing in its own screen (black_at), and the Shader and the highlighter traced twice keep one even tone (the
// share where it went twice is the share where it went once, within 0.03; the owner's ruling of 2026-12-08, one stroke
// one tone, brush_one_pass). And deleting a stroke leaves every other stroke's dots as they were: on random pages, a page drawn without one stroke is, outside the pixels that stroke reaches, byte for byte the
// page drawn with it, every stroke taking the screen of its own seed.
fn overlaps_build_up_darker() {
    let (w, h) = (360, 240);
    let region = |c: &Canvas, x0: i32, y0: i32, n: i32| {
        let (mut black, mut dark) = (0f64, 0f64);
        for y in y0..y0 + n {
            for x in x0..x0 + n {
                let v = c.px[(y * w + x) as usize];
                black += (v == 0) as i32 as f64;
                dark += 1.0 - v as f64 / 255.0;
            }
        }
        (black / (n * n) as f64, dark / (n * n) as f64)
    };
    for opacity in [0.3f32, 0.5] {
        let mut prm = params(TOOL_BALLPOINT);
        prm.opacity_min = opacity;
        prm.opacity_max = opacity;
        prm.size_min_mm = 3.0;
        prm.size_max_mm = 3.0;
        let line = |seed: u32, (x0, y0): (f32, f32), (x1, y1): (f32, f32)| {
            let mut s = stroke_new(TOOL_BALLPOINT, &prm, seed);
            stroke_mark_tip(&mut s);
            for k in 0..=40 {
                let f = k as f32 / 40.0;
                stroke_append(&mut s, &PenSample { x: x0 + (x1 - x0) * f, y: y0 + (y1 - y0) * f, pressure: 0.6, t_ms: k * 10, ..Default::default() }, DPI);
            }
            s
        };
        let sa = 900;
        let mut sb = sa + 1;
        while dots_screen(sb) == dots_screen(sa) {
            sb += 1;
        }
        let mut same = sa + 1;
        while dots_screen(same) != dots_screen(sa) {
            same += 1;
        }
        let across = line(sa, (20.0, 120.0), (340.0, 120.0));
        check!(stroke_may_be_dots(&across));
        for (seed_b, apart) in [(sb, true), (same, false)] {
            let down = line(seed_b, (180.0, 20.0), (180.0, 220.0));
            check!((screen_of(&across) != screen_of(&down)) == apart);
            for l in DOTS {
                let both = |look: InkLook| {
                    let mut c = canvas(w, h);
                    draw(&mut c, &across, look, None);
                    draw(&mut c, &down, look, None);
                    c
                };
                let (dots, smooth) = (both(l), both(smooth_of(l)));
                check!(dots.px.iter().all(|&v| v == 0 || v == 255));
                // where they cross (a 20 px square inside both), each alone (inside one, far from the other)
                let (cross, _) = region(&dots, 170, 110, 20);
                let (alone_a, _) = region(&dots, 60, 110, 20);
                let (alone_b, _) = region(&dots, 170, 40, 20);
                let (_, smooth_cross) = region(&smooth, 170, 110, 20);
                let most = alone_a.max(alone_b);
                if apart {
                    check!(cross >= most + 0.2 * (1.0 - most));
                    check!((cross - smooth_cross).abs() <= 0.07);
                } else {
                    check!((cross - most).abs() <= 0.03);
                }
                if (apart && (cross < most + 0.2 * (1.0 - most) || (cross - smooth_cross).abs() > 0.07)) || (!apart && (cross - most).abs() > 0.03) {
                    eprintln!("  at {opacity}, screens apart {apart}, {l:?}: {cross:.3} where they cross, {alone_a:.3} and {alone_b:.3} alone, Smooth {smooth_cross:.3}");
                }
            }
        }
    }
    // a stroke over itself, as before
    let mut prm = params(TOOL_BALLPOINT);
    prm.opacity_min = 0.5;
    prm.opacity_max = 0.5;
    let mut back = stroke_new(TOOL_BALLPOINT, &prm, 31);
    stroke_mark_tip(&mut back);
    for k in 0..60 {
        let x = if k < 30 { 30.0 + 10.0 * k as f32 } else { 320.0 - 10.0 * (k - 30) as f32 };
        stroke_append(&mut back, &PenSample { x, y: 100.0, pressure: 0.6, t_ms: k * 10, ..Default::default() }, DPI);
    }
    for l in DOTS {
        let (mut smooth, mut dots) = (canvas(w, h), canvas(w, h));
        draw(&mut smooth, &back, smooth_of(l), None);
        draw(&mut dots, &back, l, None);
        let sc = screen_of(&back);
        let wrong = (0..(w * h) as usize).filter(|&i| dots.px[i] != if black_at(255, smooth.px[i], i as i32 % w, i as i32 / w, sc) { 0 } else { 255 }).count();
        check!(wrong == 0 && dots.px.contains(&0));
    }
    // (right from 30 to 330, then back to 180: once at 60, twice at 220)
    for t in [TOOL_SHADER, TOOL_HIGHLIGHTER] {
        let mut wash = stroke_new(t, &params(t), 32);
        stroke_mark_tip(&mut wash);
        for k in 0..46 {
            let x = if k < 31 { 30.0 + 10.0 * k as f32 } else { 330.0 - 10.0 * (k - 30) as f32 };
            stroke_append(&mut wash, &PenSample { x, y: 100.0, pressure: 0.6, t_ms: k * 12, ..Default::default() }, DPI);
        }
        for l in DOTS {
            let mut c = canvas(w, h);
            draw(&mut c, &wash, l, None);
            let (twice, _) = region(&c, 220, 92, 16);
            let (once, _) = region(&c, 60, 92, 16);
            let even = once > 0.05 && (twice - once).abs() <= 0.03;
            check!(even);
            if !even {
                eprintln!("  {} traced twice at {l:?}: {twice:.3} black where twice, {once:.3} where once", tool_name(t));
            }
        }
    }
    // deleting a stroke
    let (pw, ph) = (420, 520);
    for seed in [0x0DE1_0001u32, 0x0DE1_0002] {
        let p = random_page(pw, ph, seed, 90);
        for l in DOTS {
            let all = render(&p, l);
            for k in [3usize, 17, 44, 70] {
                let gone = &p.strokes[k];
                // the pixels it reaches: what its brush draws into, alone (its paper under it, for an erase stroke)
                let mut reach = RECT_EMPTY;
                ink_look_as(l, || {
                    let mut c = canvas(pw, ph);
                    let mut b = BrushState::default();
                    stroke_brush_begin(&mut b, gone, DPI, Some(Rc::new(c.px.clone())), 0, 0, c.stride);
                    for q in &gone.pts {
                        reach = rect_union(reach, brush_add(&mut b, &mut c, q));
                    }
                });
                let mut q = page_new(pw, ph, p.paper);
                for (i, s) in p.strokes.iter().enumerate() {
                    if i != k {
                        page_add(&mut q, s.clone());
                    }
                }
                let less = render(&q, l);
                let mut wrong = 0;
                for y in 0..ph {
                    for x in 0..pw {
                        let inside = x >= reach.x && x < reach.x + reach.w && y >= reach.y && y < reach.y + reach.h;
                        wrong += (!inside && less.px[(y * pw + x) as usize] != all.px[(y * pw + x) as usize]) as i32;
                    }
                }
                check!(wrong == 0);
                if wrong != 0 {
                    eprintln!("  page {seed:x} without stroke {k} at {l:?}: {wrong} pixels outside its reach differ");
                }
            }
            check!(p.strokes.iter().filter(|s| stroke_may_be_dots(s)).count() > 20);
        }
    }
}

// A xorshift for the tests below, from `seed`.
fn xorshift(seed: u32) -> impl FnMut() -> u32 {
    let mut g = seed | 1;
    move || {
        g ^= g << 13;
        g ^= g >> 17;
        g ^= g << 5;
        g
    }
}

// The strokes that go to dots, each tool and tip with the Pen feel that sends it there: the pencils, charcoal, the
// highlighter's three tips, the Shader, and pens turned light (the marker's real ink among them) or given grain or Tilt
// lightens.
fn dotted_kinds() -> Vec<(ToolKind, u8, ToolParams)> {
    let mut out = Vec::new();
    for t in [TOOL_PENCIL, TOOL_MECH_PENCIL, TOOL_CHARCOAL, TOOL_SHADER] {
        out.push((t, TIP_FIRST, params(t)));
    }
    for tip in [TIP_FIRST, TIP_HIGHLIGHTER_VERTICAL, TIP_HIGHLIGHTER_HORIZONTAL] {
        out.push((TOOL_HIGHLIGHTER, tip, params(TOOL_HIGHLIGHTER)));
    }
    let mut light_marker = params(TOOL_MARKER);
    light_marker.opacity_min = 0.35;
    light_marker.opacity_max = 0.45;
    out.push((TOOL_MARKER, TIP_MARKER_INK, light_marker));
    for t in [TOOL_BALLPOINT, TOOL_FOUNTAIN, TOOL_FINELINER, TOOL_INK_PEN, TOOL_CALLIGRAPHY] {
        let mut light = params(t);
        light.opacity_min = 0.35;
        light.opacity_max = 0.45;
        out.push((t, TIP_FIRST, light));
    }
    let mut grain = params(TOOL_BALLPOINT);
    grain.grain = 0.6;
    out.push((TOOL_BALLPOINT, TIP_FIRST, grain));
    let mut tilt = params(TOOL_FOUNTAIN);
    tilt.tilt_opacity = 0.5;
    out.push((TOOL_FOUNTAIN, TIP_FIRST, tilt));
    out
}

// A wandering stroke of kind k on a w x h page from `rnd`: a full 32-bit seed, points off the pixel grid, the pen's
// pressure and tilt varying, every point as the editor keeps it (sample_as_stored, as draw_sample does).
fn wandering(k: &(ToolKind, u8, ToolParams), rnd: &mut dyn FnMut() -> u32, w: i32, h: i32) -> Box<Stroke> {
    let f = |r: u32| (r % 10000) as f32 / 10000.0;
    let mut s = stroke_new(k.0, &k.2, rnd());
    s.ext[2] = (s.ext[2] & 0xF0) | k.1;
    let (mut x, mut y) = (f(rnd()) * w as f32, f(rnd()) * h as f32);
    let mut ang = f(rnd()) * 6.28;
    let n = 2 + rnd() % 50;
    let step = 2.0 + f(rnd()) * 12.0;
    for j in 0..n {
        let mut q = PenSample { x, y, pressure: 0.15 + 0.85 * f(rnd()), tilt_x: -50.0 + 100.0 * f(rnd()), tilt_y: -50.0 + 100.0 * f(rnd()), t_ms: j * (3 + rnd() % 40) };
        sample_as_stored(&mut q);
        stroke_append(&mut s, &q, DPI);
        ang += -0.6 + 1.2 * f(rnd());
        x += ang.cos() * step;
        y += ang.sin() * step;
    }
    s
}

// p written as a page file and read back.
fn reread(p: &Page) -> Box<Page> {
    let mut buf = Vec::new();
    check!(page_serialize(p, &mut buf) == 0);
    let mut out = None;
    check!(page_deserialize(&buf, &mut out) == 0);
    out.unwrap_or_else(|| page_new(p.w, p.h, p.paper))
}

// p's paper, then each stroke drawn over it sample by sample, as the editor draws them live.
fn live(p: &Page, l: InkLook) -> Canvas {
    let mut paper = canvas(p.w, p.h);
    page_paper_render(&mut paper, p, Rect { x: 0, y: 0, w: p.w, h: p.h }, DPI);
    let mut c = paper.clone();
    for s in &p.strokes {
        draw(&mut c, s, l, Some(&paper));
    }
    c
}

// The screen a stroke's dots take is its seed's alone (dots_screen), which the page file keeps byte for byte, as the
// lasso's pieces, a move, compaction and undo do: so a page drawn live under Dots, written, read back and drawn again
// shows every dot where it was. Random pages of the strokes that go to dots (dotted_kinds), crossing one another over a
// ruled paper, 40 pages of 8 strokes, each drawn live sample by sample at both Dots looks, then written and read back
// and drawn whole: byte for byte the live canvas. Every stroke read back is on the screen it was drawn on, and the
// strokes take every screen.
fn dots_survive_the_page_file() {
    let (w, h) = (300, 360);
    let kinds = dotted_kinds();
    let mut rnd = xorshift(0x0418_F11E);
    let mut screens = [0u32; 7];
    let (mut pages, mut wrong) = (0, 0);
    for _ in 0..40 {
        let mut p = page_new(w, h, PAPER_MEDIUM);
        for _ in 0..8 {
            let k = &kinds[(rnd() % kinds.len() as u32) as usize];
            page_add(&mut p, wandering(k, &mut rnd, w, h));
        }
        let q = reread(&p);
        check!(q.strokes.len() == p.strokes.len());
        for (a, b) in p.strokes.iter().zip(&q.strokes) {
            check!(stroke_may_be_dots(a) && screen_of(a) == screen_of(b) && a.seed == b.seed);
            screens[screen_of(a) as usize % 7] += 1;
        }
        for l in DOTS {
            let (was, now) = (live(&p, l), render(&q, l));
            pages += 1;
            wrong += (was.px != now.px) as i32;
            check!(was.px.contains(&0));
        }
    }
    check!(wrong == 0);
    if wrong != 0 {
        eprintln!("  {wrong} of {pages} pages drawn live differ from the page read back");
    }
    check!(screens.iter().all(|&n| n > 10));
}

// A random lasso round the middle of a w x h page.
fn random_lasso(rnd: &mut dyn FnMut() -> u32, w: f32, h: f32) -> Lasso {
    let f = |r: u32| (r % 10000) as f32 / 10000.0;
    loop {
        let (cx, cy) = (w * (0.3 + 0.4 * f(rnd())), h * (0.3 + 0.4 * f(rnd())));
        let n = 3 + rnd() % 12;
        let pts: Vec<(f32, f32)> = (0..n)
            .map(|k| {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                let r = 20.0 + f(rnd()) * w * 0.4;
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        if let Some(l) = Lasso::new(&pts) {
            return l;
        }
    }
}

// The exact-area lasso's pieces (lasso.rs stroke_cut: ink strokes of the stroke's tool, parameters, ext and seed, a
// piece after the first starting at a dab of the stroke) keep their stroke's dots: on its screen, every piece, so a
// piece the lasso leaves where it was shows the dots the stroke showed there. Random dotted strokes cut by random
// lassos, at both Dots looks: every piece on the stroke's screen; drawn one after another, the pieces are the stroke
// drawn whole but where the cut changes the deposit itself (the pencils' and charcoal's per-dab jitter re-rolls after a
// cut, as at Smooth: a grain change in single pixels; and where two pieces meet the second's dots are judged against
// the first's, its own shadow, as since Dots came), pinned as a share of the strokes' boxes; and the pieces written and
// read back draw byte for byte as before.
fn dots_survive_the_lasso_cut() {
    let (w, h) = (360, 360);
    let kinds = dotted_kinds();
    let mut rnd = xorshift(0x0418_C077);
    let (mut cuts, mut moved_screens) = (0, 0);
    let (mut off_jitter, mut all_jitter, mut off, mut all) = (0usize, 0usize, 0usize, 0usize);
    let mut round_trip_wrong = 0;
    for i in 0..160 {
        let k = &kinds[i % kinds.len()];
        let s = wandering(k, &mut rnd, w, h);
        if !stroke_cuttable(&s) {
            check!(k.0 == TOOL_SHADER || (k.0 == TOOL_CALLIGRAPHY && s.params.tilt_size != 0.0));
            continue;
        }
        let l = random_lasso(&mut rnd, w as f32, h as f32);
        let Cut::Pieces(pieces) = stroke_cut(&s, DPI, &|x, y| l.inside(x, y)) else { continue };
        cuts += 1;
        for (pc, _) in &pieces {
            check!(pc.seed == s.seed);
            moved_screens += (screen_of(pc) != screen_of(&s)) as i32;
        }
        let jitter = k.0 == TOOL_PENCIL || k.0 == TOOL_MECH_PENCIL || k.0 == TOOL_CHARCOAL;
        let mut whole = page_new(w, h, PAPER_NARROW);
        page_add(&mut whole, s.clone());
        let mut cut = page_new(w, h, PAPER_NARROW);
        for (pc, _) in &pieces {
            page_add(&mut cut, pc.clone());
        }
        let back = reread(&cut);
        for l in DOTS {
            let (a, b) = (render(&whole, l), render(&cut, l));
            let n = a.px.iter().zip(&b.px).filter(|(x, y)| x != y).count();
            let area = (s.bbox.w * s.bbox.h) as usize;
            if jitter {
                off_jitter += n;
                all_jitter += area;
            } else {
                off += n;
                all += area;
            }
            round_trip_wrong += (render(&back, l).px != b.px) as i32;
        }
    }
    check!(cuts >= 40 && moved_screens == 0 && round_trip_wrong == 0);
    // (measured 2026-12-07, 50 cuts: 152 of 665,430 px for the jittered tools, 1,490 of 2,541,270 for the others, the
    // most where a highlighter's pieces meet; with every stroke on one screen, as Dots drew before the screens, 156 and
    // 1,516; with a screen from each piece's own first sample, 4,716 and 60,362)
    check!(off_jitter * 1000 <= all_jitter);
    check!(off * 1000 <= all);
    eprintln!("  {cuts} cuts: {off_jitter} of {all_jitter} px differ for the jittered tools, {off} of {all} for the others");
}

// Compaction keeps every dot: random pages with erase strokes (random_page: about one stroke in seven an erase stroke,
// every point as the editor keeps it), and a pencil line and a highlight the eraser then takes whole, drawn live at both
// Dots looks; the strokes compaction marks (page_droppable) left out, the page written and read back is drawn byte for
// byte as the live canvas.
fn dots_survive_compaction() {
    let (w, h) = (420, 520);
    for seed in [0x0418_C0A1u32, 0x0418_C0A2, 0x0418_C0A3] {
        let r = random_page(w, h, seed, 120);
        let mut p = page_new(w, h, r.paper);
        for s in &r.strokes {
            let mut a = Box::new(Stroke { pts: Vec::new(), bbox: RECT_EMPTY, ..(**s).clone() });
            for q in &s.pts {
                let mut q = *q;
                sample_as_stored(&mut q);
                stroke_append(&mut a, &q, DPI);
            }
            page_add(&mut p, a);
        }
        for (t, y) in [(TOOL_PENCIL, 40.0f32), (TOOL_HIGHLIGHTER, 70.0)] {
            let mut s = stroke_new(t, &params(t), seed ^ 0x77);
            stroke_mark_tip(&mut s);
            for k in 0..12 {
                stroke_append(&mut s, &PenSample { x: 40.0 + 10.0 * k as f32, y, pressure: 0.6, t_ms: k * 10, ..Default::default() }, DPI);
            }
            page_add(&mut p, s);
        }
        let mut big = params(TOOL_ERASER);
        big.size_min_mm = 12.0;
        big.size_max_mm = 12.0;
        let mut e = stroke_new(TOOL_ERASER, &big, erase_seed(TOOL_ERASER, 0));
        for k in 0..30 {
            stroke_append(&mut e, &PenSample { x: 20.0 + 6.0 * k as f32, y: 55.0, pressure: 1.0, t_ms: k * 10, ..Default::default() }, DPI);
        }
        page_add(&mut p, e);
        let mut drop = vec![false; p.strokes.len()];
        check!(page_droppable(&p, DPI, &mut drop) >= 0);
        let mut q = page_new(w, h, p.paper);
        for (i, s) in p.strokes.iter().enumerate() {
            if !drop[i] {
                page_add(&mut q, s.clone());
            }
        }
        let q = reread(&q);
        for l in DOTS {
            check!(live(&p, l).px == render(&q, l).px);
        }
        check!(drop.iter().any(|&d| d));
    }
}

// A paste keeps every dot it draws: a group of dotted strokes lifted from a page (lasso_lift) and put down on another
// at a smaller scale and an offset (lasso_place, which draws it onto the page's canvas as it goes, as the editor
// shows a paste), their seeds as lasso_seeds gives them (some taken on the destination: fresh ones), the strokes
// appended; the page written and read back is drawn byte for byte as that canvas, at both Dots looks.
fn dots_survive_a_paste() {
    let (w, h) = (360, 420);
    let kinds = dotted_kinds();
    let mut rnd = xorshift(0x0418_9A57);
    for _ in 0..12 {
        let mut src = page_new(w, h, PAPER_BLANK);
        for _ in 0..10 {
            let k = &kinds[(rnd() % kinds.len() as u32) as usize];
            page_add(&mut src, wandering(k, &mut rnd, w, h));
        }
        let mut dst = page_new(w, h, PAPER_MEDIUM);
        for k in 0..6 {
            // (the first two with seeds of the group's strokes: those take fresh ones)
            let mut s = wandering(&kinds[(rnd() % kinds.len() as u32) as usize], &mut rnd, w, h);
            if k < 2 {
                s.seed = src.strokes[k].seed;
            }
            page_add(&mut dst, s);
        }
        let sel: Vec<usize> = (0..src.strokes.len()).collect();
        let g = lasso_lift(&src, &sel, Vec::new(), DPI);
        let (seeds, _) = lasso_seeds(&g, &dst, &[], &[], &HashSet::new(), false);
        check!(seeds.len() >= 2);
        for l in DOTS {
            let mut c = render(&dst, l);
            let mut paper = canvas(w, h);
            page_paper_render(&mut paper, &dst, Rect { x: 0, y: 0, w, h }, DPI);
            let pr = Rc::new(paper.px.clone());
            let placed = ink_look_as(l, || {
                lasso_place(&mut c, &g, Spot { dx: 21.5, dy: 13.25, scale: 0.9366 }, &seeds, Some((&pr, w)), &[false; FLOOR_LAYERS], DPI)
            });
            let Ok(placed) = placed else {
                check!(false);
                continue;
            };
            let mut after = page_new(w, h, dst.paper);
            for s in &dst.strokes {
                page_add(&mut after, s.clone());
            }
            for s in placed.strokes {
                page_add(&mut after, s);
            }
            check!(render(&reread(&after), l).px == c.px);
        }
    }
}

// The marker's real ink in every look (the owner's pick of 2026-12-08, "A, the solid line"): a marker stroke at the
// defaults (TIP_MARKER_INK), quick, then still for 600 ms, then quick again. It is a solid pen, never dots: with Ink
// edges at Solid it is black and paper alone, the same with Gray ink at Dots as at Smooth, its slight pool black and a
// little wider than the line (MARKER_POOL_GROW x MARKER_POOL_MOST, 0.18, at the most); with Ink edges at Smooth it is
// Smooth's grays at either Gray ink. Up to the pool it is, pixel for pixel, the marker's first tip drawn through the
// same points, and past it the same line, its dabs falling a little otherwise after the pool's (in Solid the same
// black rows in each column, give or take an edge pixel): the pool is all real ink adds. (Test builds drew the same
// variant as a stippled gray body whose pool was denser black, then as a dark core with a soft edge in sparse dots.)
fn the_marker_is_solid_in_every_look() {
    let (w, h) = (360, 200);
    let mut ink = stroke_new(TOOL_MARKER, &params(TOOL_MARKER), 41);
    stroke_mark_tip(&mut ink);
    check!(stroke_tip(&ink) == TIP_MARKER_INK && !stroke_may_be_dots(&ink));
    let mut t = 0u32;
    let mut put = |s: &mut Stroke, x: f32, dt: u32| {
        t += dt;
        stroke_append(s, &PenSample { x, y: 100.0, pressure: 0.6, t_ms: t, ..Default::default() }, DPI);
    };
    for k in 0..20 {
        put(&mut ink, 30.0 + 6.0 * k as f32, 4);
    }
    for _ in 0..12 {
        put(&mut ink, 150.0, 50);
    }
    for k in 1..20 {
        put(&mut ink, 150.0 + 8.0 * k as f32, 4);
    }
    let mut first = ink.clone();
    first.ext[2] &= 0xF0;
    check!(stroke_tip(&first) == TIP_FIRST);
    let drawn = |s: &Stroke, l: InkLook| {
        let mut c = canvas(w, h);
        draw(&mut c, s, l, None);
        c
    };
    // (the black rows of column x)
    let across = |c: &Canvas, x: i32| (60..140).filter(|&y| c.px[(y * w + x) as usize] == 0).count();
    let solid = drawn(&ink, DOTS[1]);
    check!(solid.px == drawn(&ink, LOOKS[1]).px && solid.px.iter().all(|&v| v == 0 || v == 255) && solid.px.contains(&0));
    let smooth = drawn(&ink, DOTS[0]);
    check!(smooth.px == drawn(&ink, InkLook::SMOOTH).px && smooth.px.iter().any(|&v| v != 0 && v != 255));
    let (line, pool) = (across(&solid, 80), across(&solid, 150));
    check!(line >= 8 && pool >= line && pool as f32 <= line as f32 * 1.18 + 2.0);
    if !(line >= 8 && pool >= line && pool as f32 <= line as f32 * 1.18 + 2.0) {
        eprintln!("  the marker in Solid: the line {line} px across, its pool {pool}");
    }
    for l in LOOKS {
        let (a, b) = (drawn(&ink, l), drawn(&first, l));
        let before = (0..h).all(|y| (0..130).all(|x| a.px[(y * w + x) as usize] == b.px[(y * w + x) as usize]));
        let after = l.edges == InkEdges::Smooth || (175..300).all(|x| across(&a, x).abs_diff(across(&b, x)) <= 1);
        check!(before && after);
        if !(before && after) {
            let xs: Vec<i32> = (0..w).filter(|&x| (0..h).any(|y| a.px[(y * w + x) as usize] != b.px[(y * w + x) as usize])).collect();
            eprintln!("  the marker at {l:?}: not its first tip's line, columns {:?}..{:?} differ", xs.first(), xs.last());
        }
    }
}

// The Shader as the Highlighter's tip (#400 with #418): the pen the tip gives is the Shader's own kind still
// (TOOL_SHADER in memory), and the gate takes it as before: Dots's, never Solid's, never ink feel's. Its page file holds
// it as the highlighter's variant 3 and reads it back as the Shader, so a stroke drawn with the tip, saved and read
// again, draws as the stroke drawn: its wash at Smooth, black dots and paper alone at Dots.
fn the_shader_tip_keeps_its_gate() {
    let mut st = Settings::default();
    settings_default(&mut st);
    settings_highlighter_tip_set(&mut st, TOOL_SHADER);
    let pen = settings_tool_pen(&st, TOOL_HIGHLIGHTER);
    let prm = st.tools[pen.0 as usize];
    check!(pen == TOOL_SHADER && picker_tool(pen) == TOOL_HIGHLIGHTER);
    check!(brush_ink_ruled(pen, TIP_FIRST, 0, InkRule::Solid) && brush_ink_ruled(pen, TIP_FIRST, 0, InkRule::Dots));
    check!(!brush_ink_feel(pen, TIP_FIRST) && !brush_ink_solid(pen, TIP_FIRST, &prm, 0) && brush_ink_dots(pen, TIP_FIRST, &prm, 0));
    let (w, h) = (360, 200);
    let mut s = stroke_new(pen, &prm, 77);
    stroke_mark_tip(&mut s);
    for i in 0..40 {
        stroke_append(&mut s, &PenSample { x: 30.0 + 7.5 * i as f32, y: 100.0, pressure: 0.6, t_ms: i * 12, ..Default::default() }, DPI);
    }
    check!(stroke_may_be_dots(&s) && !stroke_may_be_solid(&s));
    let mut pg = page_new(1860, 2480, PAPER_BLANK);
    page_add(&mut pg, s.clone());
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0 && d.len() > 24 && d[20] == TOOL_HIGHLIGHTER.0 as u8 && d[23] == TIP_HIGHLIGHTER_SHADER);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(q) = q else { return };
    let back = &q.strokes[0];
    check!(back.tool == TOOL_SHADER && stroke_tip(back) == TIP_FIRST && stroke_may_be_dots(back));
    for (k, l) in [InkLook::SMOOTH, DOTS[0], DOTS[1]].into_iter().enumerate() {
        let (mut a, mut b) = (canvas(w, h), canvas(w, h));
        draw(&mut a, &s, l, None);
        draw(&mut b, back, l, None);
        check!(a.px == b.px && a.px.iter().any(|&v| v != 255));
        check!(k == 0 || a.px.iter().all(|&v| v == 0 || v == 255));
    }
}

// White ink of every texture and the precise eraser over pencil dots, at Dots: a dot takes its paper whole where the
// Smooth restore lightens it by SOLID_STEP or more and stays 0 where it does not (Ink edges' mirror for erasing, which
// Dots shares), and every other pixel is restored as with Smooth. So erasing over dots leaves dots or paper, never a
// gray. The precise eraser takes a dotted line away whole.
fn erasing_over_dots() {
    let (w, h) = (260, 200);
    let mut pencil = params(TOOL_PENCIL);
    pencil.size_max_mm = 2.0;
    let mut paper = canvas(w, h);
    for (i, v) in paper.px.iter_mut().enumerate() {
        if (i as i32 / w) % 23 == 7 {
            *v = 200; // (a ruled paper's line: an erased dot takes the line's gray back)
        }
    }
    for l in DOTS {
        let line = wave(TOOL_PENCIL, &pencil, 60, w, h, h as f32 * 0.5, 0.7, 0.7, 0.0, 0.0);
        let mut dotted = paper.clone();
        draw(&mut dotted, &line, l, Some(&paper));
        check!(dotted.px.iter().zip(&paper.px).all(|(&v, &p)| v == 0 || v == p));
        let mut erased = 0;
        for t in 0..TOOL_COUNT as i32 {
            let mut s = wave(TOOL_ERASER, &params(ToolKind(t)), erase_seed(ToolKind(t), 70 + t as u32), w, h, h as f32 * 0.5, 0.4, 1.0, 0.0, 0.0);
            s.params = params(if t == TOOL_ERASER.0 { TOOL_ERASER } else { ToolKind(t) });
            let mut smooth = dotted.clone();
            draw(&mut smooth, &s, InkLook::SMOOTH, Some(&paper));
            let mut dots = dotted.clone();
            draw(&mut dots, &s, l, Some(&paper));
            let mut wrong = 0;
            for i in 0..(w * h) as usize {
                let want = if dotted.px[i] != 0 { smooth.px[i] } else if smooth.px[i] >= SOLID_STEP as u8 { paper.px[i] } else { 0 };
                wrong += (dots.px[i] != want) as i32;
                erased += (dotted.px[i] == 0 && dots.px[i] != 0) as i32;
                check!(dots.px[i] == 0 || dots.px[i] == paper.px[i]);
            }
            check!(wrong == 0);
            if wrong != 0 {
                eprintln!("  erase stroke of texture {t} over dots at {l:?}: {wrong} pixels");
            }
        }
        check!(erased > 10_000);
        // the precise eraser along the line, at a size that covers it: nothing left
        let mut big = params(TOOL_ERASER);
        big.size_min_mm = 4.0;
        big.size_max_mm = 4.0;
        let mut eraser = wave(TOOL_ERASER, &big, erase_seed(TOOL_ERASER, 80), w, h, h as f32 * 0.5, 0.7, 0.7, 0.0, 0.0);
        eraser.params = big;
        let mut c = dotted.clone();
        draw(&mut c, &eraser, l, Some(&paper));
        check!(c.px == paper.px);
    }
}

// A page of every kind of stroke on ruled paper: random strokes of the gray tools, the solid pens, the wash tools, white
// ink and the eraser.
fn random_page(w: i32, h: i32, seed: u32, n: usize) -> Box<Page> {
    random_page_at(page_new(w, h, PAPER_MEDIUM), w, h, seed, n, 0.0, 0.0)
}

// The same strokes on page p, every point moved by (dx, dy) as the pen writes it.
fn random_page_at(mut p: Box<Page>, w: i32, h: i32, seed: u32, n: usize, dx: f32, dy: f32) -> Box<Page> {
    let mut g = seed;
    let mut rnd = move || {
        g ^= g << 13;
        g ^= g >> 17;
        g ^= g << 5;
        g
    };
    let tools = [TOOL_PENCIL, TOOL_MECH_PENCIL, TOOL_CHARCOAL, TOOL_MARKER, TOOL_SPRAY, TOOL_BALLPOINT, TOOL_INK_PEN, TOOL_HIGHLIGHTER, TOOL_SHADER, TOOL_PENCIL];
    for _ in 0..n {
        let r = rnd();
        let erase = r % 7 == 0;
        let t = if erase { ToolKind((rnd() % TOOL_COUNT as u32) as i32) } else { tools[(rnd() % tools.len() as u32) as usize] };
        let mut prm = params(if erase && t == TOOL_ERASER { TOOL_ERASER } else { t });
        if !erase && t == TOOL_BALLPOINT && rnd() % 2 == 0 {
            prm.grain = 0.6; // (a ballpoint given grain: Dots's)
        }
        let mut s = if erase { stroke_new(TOOL_ERASER, &prm, erase_seed(t, rnd())) } else { stroke_new(t, &prm, rnd() & 0xFFFFFF) };
        stroke_mark_tip(&mut s);
        let (mut x, mut y) = ((rnd() % w as u32) as f32, (rnd() % h as u32) as f32);
        let mut ang = (rnd() % 628) as f32 / 100.0;
        let k = 4 + (rnd() % 60) as usize;
        for j in 0..k {
            stroke_append(&mut s, &PenSample { x: x + dx, y: y + dy, pressure: 0.2 + (rnd() % 80) as f32 / 100.0, tilt_x: 20.0, tilt_y: 30.0, t_ms: j as u32 * 6 }, DPI);
            ang += ((rnd() % 140) as f32 - 70.0) / 100.0;
            x += ang.cos() * 9.0;
            y += ang.sin() * 9.0;
        }
        page_add(&mut p, s);
    }
    p
}

fn render(p: &Page, l: InkLook) -> Canvas {
    let mut c = canvas(p.w, p.h);
    ink_look_as(l, || page_render(&mut c, p, Rect { x: 0, y: 0, w: p.w, h: p.h }, DPI));
    c
}

// With Dots a page draws the same pixels every way it is drawn, with Ink edges at either value: stroke by stroke as the
// pen writes it (live, sample by sample, with the page's paper under the erase strokes), whole, in the stroke eraser's
// tiles after strokes are taken off, from a paste's first stroke on, moved (every stroke shifted by an odd offset, drawn
// as the same strokes drawn there), and in compaction's pieces (a region a long stroke's middle never reaches).
fn dots_draw_the_same_every_way() {
    let (w, h) = (420, 520);
    let whole_page = Rect { x: 0, y: 0, w, h };
    for seed in [0x1234_5678u32, 0x0BAD_F00D, 0x7777_1111] {
        let p = random_page(w, h, seed, 140);
        for l in DOTS {
            let fresh = render(&p, l);
            check!(fresh.px != render(&p, smooth_of(l)).px);
            // live: the paper, then each stroke sample by sample
            let mut paper = canvas(w, h);
            page_paper_render(&mut paper, &p, whole_page, DPI);
            let mut live = paper.clone();
            for s in &p.strokes {
                draw(&mut live, s, l, Some(&paper));
            }
            check!(live.px == fresh.px);
            ink_look_as(l, || {
                // the stroke eraser: strokes taken off, their tiles drawn again
                let gone: Vec<usize> = (0..p.strokes.len()).filter(|i| i % 9 == 4).collect();
                let mut q = page_new(w, h, p.paper);
                for (i, s) in p.strokes.iter().enumerate() {
                    if !gone.contains(&i) {
                        page_add(&mut q, s.clone());
                    }
                }
                let mut m = tile_mask_new(w, h).unwrap();
                let mut d = RECT_EMPTY;
                for &i in &gone {
                    stroke_mark_tiles(&mut m, &p.strokes[i], DPI);
                    d = rect_union(d, p.strokes[i].bbox);
                }
                tile_mask_seal(&mut m);
                let mut c = fresh.clone();
                page_render_tiles(&mut c, &q, d, &Rc::new(m), DPI);
                let mut want = canvas(w, h);
                page_render(&mut want, &q, whole_page, DPI);
                check!(c.px == want.px);
                // a paste: the last 30 strokes drawn over a drawing of the rest
                let first = p.strokes.len() - 30;
                let mut head = page_new(w, h, p.paper);
                for s in &p.strokes[..first] {
                    page_add(&mut head, s.clone());
                }
                let mut c = canvas(w, h);
                page_render(&mut c, &head, whole_page, DPI);
                let pp = Rc::new(paper.px.clone());
                check!(page_render_from(&mut c, &p, whole_page, DPI, first, Some((&pp, paper.stride))));
                check!(c.px == fresh.px);
            });
        }
    }
    // Moved: a page of strokes on blank paper, every stroke moved 37 px right and 11 down (its points and box, as a
    // selection's move leaves it), is the page drawn with its strokes written there: the dots are the page's at the
    // stroke's new place, made again there and not carried (the page moved by the odd offset shows other dots).
    let (pw, ph) = (w + 40, h + 20);
    let p = random_page_at(page_new(pw, ph, PAPER_BLANK), w, h, 0x5EED_0418, 60, 0.0, 0.0);
    let there = random_page_at(page_new(pw, ph, PAPER_BLANK), w, h, 0x5EED_0418, 60, 37.0, 11.0);
    let mut moved = page_new(pw, ph, PAPER_BLANK);
    for s in &p.strokes {
        let mut a = s.clone();
        a.pts.iter_mut().for_each(|q| {
            q.x += 37.0;
            q.y += 11.0;
        });
        a.bbox = Rect { x: a.bbox.x + 37, y: a.bbox.y + 11, ..a.bbox };
        page_add(&mut moved, a);
    }
    for l in DOTS {
        let (m, t, before) = (render(&moved, l), render(&there, l), render(&p, l));
        check!(m.px == t.px);
        let mut carried = 0;
        let mut differ = 0;
        for y in 0..h {
            for x in 0..w {
                let (was, now) = (before.px[(y * pw + x) as usize], m.px[((y + 11) * pw + x + 37) as usize]);
                carried += (was == 0) as i32;
                differ += (was != now) as i32;
            }
        }
        check!(carried > 1000 && differ > carried / 4);
    }
    // Compaction's pieces: a long gray stroke that goes right and comes back left beside itself (its pieces about
    // 16 mm each), drawn over the left part of the page, which the middle pieces never reach: the pieces that do share
    // the stroke's shadow, and a pixel two of them reach is drawn as the whole stroke draws it. Then white ink and the
    // eraser over a dotted line the same way.
    let (w, h) = (700, 160);
    let mut shared_wrong = 0;
    let mut in_pieces = |p: &Page, what: &str| {
        for l in LOOKS {
            let all = render(p, l);
            let left = Rect { x: 0, y: 0, w: 150, h };
            let mut c = canvas(w, h);
            ink_look_as(l, || page_render_in_pieces(&mut c, p, left, DPI));
            let mut wrong = 0;
            for y in 0..h {
                for x in 0..left.w {
                    let i = (y * w + x) as usize;
                    wrong += (c.px[i] != all.px[i]) as i32;
                }
            }
            check!(wrong == 0);
            shared_wrong += wrong;
            if wrong != 0 {
                eprintln!("  pieces of {what} drawn {l:?}: {wrong} pixels differ");
            }
            let mut c = canvas(w, h);
            ink_look_as(l, || page_render_in_pieces(&mut c, p, Rect { x: 0, y: 0, w, h }, DPI));
            check!(c.px == all.px);
        }
    };
    let there_and_back = |s: &mut Stroke, x0: f32, y: f32, gap: f32, pressure: f32| {
        let mut k = 0;
        for (dir, yy) in [(1.0f32, y), (-1.0, y + gap)] {
            for i in 0..120 {
                let x = if dir > 0.0 { x0 + i as f32 * 5.0 } else { x0 + 595.0 - i as f32 * 5.0 };
                stroke_append(s, &PenSample { x, y: yy, pressure, t_ms: k * 6, ..Default::default() }, DPI);
                k += 1;
            }
        }
    };
    for (t, pressure, gap) in [(TOOL_PENCIL, 0.35f32, 3.0f32), (TOOL_PENCIL, 0.6, 0.0), (TOOL_CHARCOAL, 0.5, 5.0), (TOOL_MARKER, 0.9, 0.0)] {
        let mut p = page_new(w, h, PAPER_BLANK);
        let mut s = stroke_new(t, &params(t), 9);
        stroke_mark_tip(&mut s);
        there_and_back(&mut s, 30.0, 60.0, gap, pressure);
        page_add(&mut p, s);
        in_pieces(&p, &format!("a {} stroke at pressure {pressure}, {gap} px apart", tool_name(t)));
    }
    for (tex, pressure, (up, down), paper) in [
        (TOOL_PENCIL, 1.0f32, (0.0f32, 0.0f32), PAPER_BLANK),
        (TOOL_CHARCOAL, 0.6, (0.0, 0.0), PAPER_BLANK),
        (TOOL_PENCIL, 0.6, (3.0, 0.0), PAPER_MEDIUM),
        (TOOL_ERASER, 0.3, (30.0, 30.0), PAPER_BLANK),
    ] {
        let mut p = page_new(w, h, paper);
        let mut line = stroke_new(TOOL_PENCIL, &params(TOOL_PENCIL), 9);
        for i in 0..130 {
            stroke_append(&mut line, &PenSample { x: 20.0 + i as f32 * 5.0, y: 60.0, pressure: 0.8, t_ms: i * 6, ..Default::default() }, DPI);
        }
        page_add(&mut p, line);
        let mut e = stroke_new(TOOL_ERASER, &params(tex), erase_seed(tex, 77));
        there_and_back(&mut e, 30.0, 60.0 - up, up + down, pressure);
        page_add(&mut p, e);
        in_pieces(&p, &format!("a pencil line erased with {} at pressure {pressure}, {up} px above and {down} below", tool_name(tex)));
    }
    check!(shared_wrong == 0);
}

// Compaction (page_droppable) judges a page with gray strokes at Dots as well: a stroke it leaves out changes no look's
// drawing, Dots's among them.
fn compaction_keeps_every_look() {
    let (w, h) = (420, 520);
    for seed in [0x0418_0001u32, 0x0418_0002] {
        let p = random_page(w, h, seed, 120);
        let mut drop = vec![false; p.strokes.len()];
        let n = page_droppable(&p, DPI, &mut drop);
        check!(n >= 0);
        let mut q = page_new(w, h, p.paper);
        for (i, s) in p.strokes.iter().enumerate() {
            if !drop[i] {
                page_add(&mut q, s.clone());
            }
        }
        for l in LOOKS {
            check!(render(&q, l).px == render(&p, l).px);
        }
    }
}

// Smooth's drawing and fingerprint are as before whatever the settings: with Gray ink at Smooth no brush draws in dots,
// Ink edges' two fingerprints are the ones taken with Gray ink at Smooth (page_render_fingerprint_for), and Dots's two
// are others, each its own. Taken with the thread at Dots, Smooth's is still the renderer's (test_golden records it).
fn smooth_is_as_before() {
    let (fp, ink) = ink_look_as(DOTS[1], || (page_render_fingerprint(), page_ink_fingerprint()));
    check!(ink == page_ink_fingerprint() && ink != 0);
    check!(fp == page_render_fingerprint_with(ink, &paper_render) && fp != 0);
    let solid = page_render_fingerprint_for(InkEdges::Solid);
    check!(ink_look_as(DOTS[0], || page_render_fingerprint_for(InkEdges::Solid)) == solid);
    let fps: Vec<u64> = LOOKS.iter().map(|&l| page_render_fingerprint_look(l)).collect();
    check!(fps[0] == fp && fps[1] == solid);
    check!(fps[2] != 0 && fps[3] != 0 && fps[2] != fps[3] && !fps[..2].contains(&fps[2]) && !fps[..2].contains(&fps[3]));
    check!(page_render_fingerprint_screen() == fp);
    for (i, &l) in LOOKS.iter().enumerate() {
        check!(ink_look_as(l, page_render_fingerprint_screen) == fps[i]);
    }
    // no brush in dots at Smooth, whatever the tool
    let (w, h) = (260, 200);
    for (_, s) in gray_strokes(w, h) {
        for e in [InkEdges::Smooth, InkEdges::Solid] {
            ink_look_as(InkLook { edges: e, gray: GrayInk::Smooth }, || {
                let mut b = BrushState::default();
                stroke_brush_begin(&mut b, &s, DPI, None, 0, 0, 0);
                check!(!b.dots && !stroke_dots(&s, b.tip));
            });
        }
    }
    check!(ink_look() == InkLook::SMOOTH);
}

// Dots's fingerprint covers how dots are made: its third page (page_dots_fingerprint_page) drawn with the dots as Ink
// edges' Solid would draw them, or with white ink restoring dots as Smooth does, gives another fingerprint. The page
// has its dotted strokes on screens other than the first, two Shader washes crossing on two screens, the marker's real
// ink in dots and the wet Ink pen as ink feel.
fn dots_fingerprint_follows_the_dither_and_erasing() {
    let second = page_solid_fingerprint_page();
    let third = page_dots_fingerprint_page();
    check!(third.strokes.iter().any(|s| stroke_may_be_dots(s)) && third.strokes.iter().filter(|s| stroke_is_erase(s)).count() == 2);
    check!(third.strokes.iter().any(|s| s.tool == TOOL_HIGHLIGHTER) && third.strokes.iter().any(|s| s.tool == TOOL_SHADER && stroke_may_be_dots(s)));
    for l in DOTS {
        let fp = page_render_fingerprint_look(l);
        let drawn = |p: &Page, flag: &dyn Fn(&Stroke, &mut BrushState)| {
            let mut paper = canvas(p.w, p.h);
            page_paper_render(&mut paper, p, Rect { x: 0, y: 0, w: p.w, h: p.h }, DPI);
            let mut c = paper.clone();
            ink_look_as(l, || {
                for s in &p.strokes {
                    let mut b = BrushState::default();
                    stroke_brush_begin(&mut b, s, DPI, Some(Rc::new(paper.px.clone())), 0, 0, c.stride);
                    flag(s, &mut b);
                    for q in &s.pts {
                        brush_add(&mut b, &mut c, q);
                    }
                }
            });
            c
        };
        let now2 = drawn(&second, &|_, _| {});
        let now3 = drawn(&third, &|_, _| {});
        check!(now2.px == render(&second, l).px && now3.px == render(&third, l).px);
        check!(fp != 0 && page_render_fingerprint_dots_with(l.edges, &now2, &now3) == fp);
        // the dots drawn as Solid draws (SOLID_STEP for every pixel's threshold)
        let solid3 = drawn(&third, &|_, b| {
            if b.dots {
                b.dots = false;
                b.solid = true;
            }
        });
        check!(solid3.px != now3.px && page_render_fingerprint_dots_with(l.edges, &now2, &solid3) != fp);
        // white ink and the eraser restoring dots as with Smooth
        let soft3 = drawn(&third, &|s, b| {
            if stroke_is_erase(s) {
                b.solid = false;
            }
        });
        check!(soft3.px != now3.px && page_render_fingerprint_dots_with(l.edges, &now2, &soft3) != fp);
        // (the dotted strokes on screens of their own, the two washes on two: so a change of the screens moves it too)
        let screens: Vec<u8> = third.strokes.iter().filter(|s| stroke_may_be_dots(s)).map(|s| screen_of(s)).collect();
        check!(screens.iter().any(|&k| k != 0));
        let washes: Vec<u8> = third.strokes.iter().filter(|s| s.tool == TOOL_SHADER).map(|s| screen_of(s)).collect();
        check!(washes.len() == 2 && washes[0] != washes[1]);
        check!(third.strokes.iter().any(|s| s.tool == TOOL_MARKER && !stroke_may_be_dots(s)));
        check!(third.strokes.iter().any(|s| s.tool == TOOL_INK_PEN && !stroke_may_be_dots(s)));
    }
}

// PDF and PNG exports draw with Smooth whatever the settings (export.rs, ink_look_as(InkLook::SMOOTH)): the same bytes
// under every look, though the page drawn on screen at Dots differs.
fn exports_draw_smooth() {
    let root = format!("{}/gray-ink-{}", tl_tmp(), std::process::id());
    let _ = std::fs::remove_dir_all(&root);
    check!(store_init(&root) == 0);
    let mut nb = NotebookInfo::default();
    check!(store_create("Gray", "", PAPER_MEDIUM, &mut nb) == 0);
    let p = random_page(600, 800, 0x5EED_0418, 60);
    check!(store_save_page(&nb, 0, &p) == 0);
    check!(render(&p, DOTS[1]).px != render(&p, InkLook::SMOOTH).px);
    let png = |l: InkLook| {
        let mut b = Buf::default();
        check!(ink_look_as(l, || export_page_png(&nb, 0, DPI, &mut b)) == 0);
        b.data
    };
    let pdf = |l: InkLook| {
        let mut b = Buf::default();
        check!(ink_look_as(l, || export_notebook_pdf(&nb, DPI, &mut b)) == 0);
        b.data
    };
    let (smooth_png, smooth_pdf) = (png(InkLook::SMOOTH), pdf(InkLook::SMOOTH));
    check!(!smooth_png.is_empty() && !smooth_pdf.is_empty());
    for l in LOOKS {
        check!(png(l) == smooth_png && pdf(l) == smooth_pdf);
    }
    check!(ink_look() == InkLook::SMOOTH);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn test_gray_ink() {
    check!(font_init() == 0); // (the papers of the fingerprint draw text)
    paper_set_panel_ppi(0.0, DPI);
    run!(smooth_is_as_before); // (first: the fingerprints are taken once per process)
    run!(dots_fingerprint_follows_the_dither_and_erasing);
    run!(the_gate_and_the_rule);
    run!(dots_are_the_dither_of_smooth);
    run!(the_exclusions_draw_smooth);
    run!(the_shader_reads_as_a_shade);
    run!(overlaps_build_up_darker);
    run!(the_marker_is_solid_in_every_look);
    run!(dots_survive_the_page_file);
    run!(dots_survive_the_lasso_cut);
    run!(dots_survive_compaction);
    run!(dots_survive_a_paste);
    run!(the_shader_tip_keeps_its_gate);
    run!(erasing_over_dots);
    run!(dots_draw_the_same_every_way);
    run!(compaction_keeps_every_look);
    run!(exports_draw_smooth);
    done();
}

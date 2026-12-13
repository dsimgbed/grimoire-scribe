// test_brush.rs: the brush's byte-exactness against the C build. Every page render replays brush_add,
// so its pixels must match the C's to the byte (PORTING.md, Floating point), and the C tests that
// check it (test_golden, test_ink, test_erase, test_pagesize) belong to later waves. This port of
// the C brush was checked meanwhile against the C itself: tests/fixtures/brush_probe.c is a C
// program (it links ../src/brush.c, canvas.c and util.c, built with clang -O1 -ffp-contract=on, the
// Makefile's test flags) that renders 528 strokes (every tool, three parameter sets, two densities,
// ink / erase / erase over paper with and without the span fast path / dry / clipped) and prints
// one hash of each result; fixtures/brush_probe_c.txt is what it printed. This test builds the same
// scenarios (integer arithmetic and exact float conversions only, so the inputs are the same) and
// compares line by line.
//
// To record the fixture again (the machine's libm decides sinf and powf, so the hashes are the
// recording machine's: Apple's on the owner's Mac):
//   clang -O1 -ffp-contract=on -std=gnu11 -D_GNU_SOURCE -Isrc -Ithird_party -DGRIMOIRE_VERSION='"x"' \
//     rust/tests/fixtures/brush_probe.c <a two-line i18n stub> src/brush.c src/canvas.c src/util.c -lm
// (the stub defines i18n_get and i18n_getc to return their msgid.)
// (the C tests index by position, and so do these ports of them)
#![allow(clippy::needless_range_loop, clippy::too_many_arguments)]
mod testlib;
use grimoire::prelude::*;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use testlib::*;

const H0: u64 = 14695981039346656037;

/// The fixture holds the recording machine's hashes: its libm decides powf (the pressure curve)
/// and tan/atan (the tilt), and another platform's rounds them differently (on this host the C
/// build differs from its own recorded hashes on exactly the lines the port does). Elsewhere the
/// scenarios still run and hash, but the recorded comparison is skipped, as test_page_probe.rs,
/// test_golden.rs and test_erase.rs skip theirs.
const RECORDING_HOST: bool = cfg!(all(target_arch = "aarch64", target_os = "macos"));

fn fnv(h: u64, b: &[u8]) -> u64 {
    b.iter().fold(h, |h, &x| (h ^ x as u64).wrapping_mul(1099511628211))
}
fn fnv_u32(h: u64, v: u32) -> u64 {
    fnv(h, &v.to_le_bytes())
}
fn fnv_f(h: u64, f: f32) -> u64 {
    fnv_u32(h, f.to_bits())
}

fn rng(s: &mut u32) -> u32 {
    *s = s.wrapping_mul(1664525).wrapping_add(1013904223);
    *s >> 8
}

const N: usize = 48;
const CW: i32 = 320;
const CH: i32 = 240;

fn make_stroke(n: usize, seed: u32) -> Vec<PenSample> {
    let mut r = seed;
    let mut xi = 600 + (rng(&mut r) % 1200) as i32;
    let mut yi = 400 + (rng(&mut r) % 900) as i32;
    let mut out = Vec::new();
    for i in 0..n {
        xi += (rng(&mut r) % 161) as i32 - 60;
        yi += (rng(&mut r) % 161) as i32 - 80;
        if xi < 160 {
            xi = 160 + (rng(&mut r) % 40) as i32;
        }
        if xi > 2400 {
            xi = 2400 - (rng(&mut r) % 40) as i32;
        }
        if yi < 160 {
            yi = 160 + (rng(&mut r) % 40) as i32;
        }
        if yi > 1760 {
            yi = 1760 - (rng(&mut r) % 40) as i32;
        }
        let x = xi as f32 / 8.0;
        let y = yi as f32 / 8.0;
        let pressure = (rng(&mut r) % 1001) as f32 / 1000.0;
        let tilt_x = ((rng(&mut r) % 141) as i32 - 70) as f32;
        let tilt_y = ((rng(&mut r) % 141) as i32 - 70) as f32;
        out.push(PenSample { x, y, pressure, tilt_x, tilt_y, t_ms: 1000 + i as u32 * 7 });
    }
    out
}

fn variant(t: ToolKind, var: i32) -> ToolParams {
    let mut p = ToolParams::default();
    tool_params_default_pre21(t, &mut p); // (the C build's hashes: its sizes)
    if var == 1 {
        p.grain = 0.9;
        p.tilt_size = 2.0;
        p.tilt_opacity = 0.5;
        p.smoothing = 0.0;
    } else if var == 2 {
        p.pressure_gamma = 0.6;
        p.pressure_floor = 0.1;
        p.pressure_ceiling = 0.8;
        p.size_max_mm *= 3.0;
        p.grain = 0.4;
    }
    p
}

const TOOLS: [ToolKind; 11] = [
    TOOL_PENCIL,
    TOOL_MECH_PENCIL,
    TOOL_BALLPOINT,
    TOOL_ERASER,
    TOOL_HIGHLIGHTER,
    TOOL_FOUNTAIN,
    TOOL_FINELINER,
    TOOL_MARKER,
    TOOL_CHARCOAL,
    TOOL_CALLIGRAPHY,
    C_UNKNOWN,
];

/// A tool id no tool has, which the C build probed as its 12, as unknown to it as all past its ten. Since 2.4 12 is
/// the Shader (issue #400), so the probe passes 13, unknown to every build, and the hash lines name it 12, as the
/// fixture does: c_id.
const C_UNKNOWN: ToolKind = ToolKind(13);

/// The id the C build's hash lines give tool t.
fn c_id(t: ToolKind) -> i32 {
    if t == C_UNKNOWN { 12 } else { t.0 }
}

/// The C build's picker order, which the fixture hashed: the build's own but for the Ink pen (2.3), which took the
/// fineliner's place and which the C never had.
const ORDER_C: [ToolKind; 10] = [
    TOOL_PENCIL,
    TOOL_MECH_PENCIL,
    TOOL_CHARCOAL,
    TOOL_BALLPOINT,
    TOOL_FINELINER,
    TOOL_MARKER,
    TOOL_FOUNTAIN,
    TOOL_CALLIGRAPHY,
    TOOL_HIGHLIGHTER,
    TOOL_ERASER,
];

fn gradient(px: &mut [u8]) {
    for y in 0..CH {
        for x in 0..CW {
            px[(y * CW + x) as usize] = ((x * 3 + y * 5 + ((x * y) >> 5)) & 255) as u8;
        }
    }
}

fn make_paper() -> Vec<u8> {
    let mut paper = vec![0u8; (CW * CH) as usize];
    for y in 0..CH {
        for x in 0..CW {
            paper[(y * CW + x) as usize] = (if y % 17 == 0 { 90 } else { 235 + (x + y) % 21 }) as u8;
        }
    }
    paper
}

fn scenario(out: &mut String, ti: usize, var: i32, dpi: f32, mode: i32, rep: u32) {
    let t = TOOLS[ti];
    let p = variant(t, var);
    let st = make_stroke(N, (77 + (ti as i32 * 31 + var * 7 + mode) as u32).wrapping_add(rep.wrapping_mul(1000003)));
    let mut c = Canvas::default();
    if mode == 5 {
        c = Canvas { px: Vec::new(), w: CW, h: CH, stride: CW, clip: Rect::new(0, 0, CW, CH) };
    } else {
        check!(canvas_init(&mut c, CW, CH) == 0);
        if mode != 0 {
            gradient(&mut c.px);
        }
        if mode == 6 || mode == 7 {
            c.clip = Rect::new(40, 30, 200, 150);
        }
    }
    let paper: Rc<Vec<u8>> = Rc::new(make_paper());
    let mut b = BrushState::default();
    brush_begin(&mut b, t, &p, 0xC0FFEE + ti as u32 + rep, dpi);
    // (the tip the C build drew each tool with: the marker's first, its new strokes having real ink since 2.4)
    if t == TOOL_MARKER {
        b.tip = TIP_FIRST;
        b.solid = ink_edges() == InkEdges::Solid && brush_ink_solid(t, TIP_FIRST, &p, 0);
    }
    if mode == 2 {
        brush_set_erase(&mut b, None, 0, 0, 0);
    }
    if mode == 3 || mode == 4 || mode == 7 {
        brush_set_erase(&mut b, Some(paper.clone()), 0, 0, CW);
    }
    if mode == 5 {
        b.dry = true;
    }
    BRUSH_ERASE_SPANS.store(mode != 4, Ordering::Relaxed);
    let mut u = RECT_EMPTY;
    let mut sm = Smoother::default();
    smoother_reset(&mut sm);
    for i in 0..N {
        let mut s = st[i];
        if var == 2 {
            smoother_apply(&mut sm, p.smoothing + 0.5, &mut s);
        }
        u = rect_union(u, brush_add(&mut b, &mut c, &s));
    }
    BRUSH_ERASE_SPANS.store(true, Ordering::Relaxed);
    let mut h = H0;
    if !c.px.is_empty() {
        h = fnv(h, &c.px);
    }
    h = fnv_u32(h, u.x as u32);
    h = fnv_u32(h, u.y as u32);
    h = fnv_u32(h, u.w as u32);
    h = fnv_u32(h, u.h as u32);
    h = fnv_u32(h, b.restored as u32);
    h = fnv_f(h, b.carry);
    h = fnv_u32(h, b.dab_index);
    h = fnv_f(h, b.nib_c);
    h = fnv_f(h, b.nib_s);
    if rep != 0 {
        out.push_str(&format!("stroke t{} v{} dpi{} m{} r{} {:016x}\n", c_id(t), var, dpi as i32, mode, rep, h));
    } else {
        out.push_str(&format!("stroke t{} v{} dpi{} m{} {:016x}\n", c_id(t), var, dpi as i32, mode, h));
    }
}

fn pure(out: &mut String) {
    for ti in 0..TOOLS.len() {
        for var in 0..3 {
            let t = TOOLS[ti];
            let p = variant(t, var);
            let mut h = H0;
            for i in 0..=20 {
                h = fnv_f(h, brush_pressure(&p, i as f32 / 20.0));
            }
            h = fnv_f(h, brush_pressure(&p, f32::NAN));
            h = fnv_f(h, brush_pressure(&p, -3.0));
            h = fnv_f(h, brush_pressure(&p, 7.0));
            let mut tx = -90;
            while tx <= 90 {
                let mut ty = -90;
                while ty <= 90 {
                    h = fnv_f(h, brush_tilt(&p, tx as f32, ty as f32));
                    h = fnv_f(h, brush_nib_angle(&p, tx as f32, ty as f32));
                    ty += 15;
                }
                tx += 15;
            }
            h = fnv_f(h, brush_tilt(&p, f32::NAN, 5.0));
            h = fnv_f(h, brush_nib_angle(&p, 0.0, 0.0));
            let st = make_stroke(N, 900 + (ti as i32 * 3 + var) as u32);
            for i in 0..N {
                let (mut r, mut op) = (0.0f32, 0.0f32);
                brush_dab(t, &p, &st[i], 226.0 + i as f32, &mut r, &mut op);
                h = fnv_f(h, r);
                h = fnv_f(h, op);
            }
            let mut d = 100;
            while d <= 600 {
                h = fnv_f(h, brush_max_radius(t, TIP_FIRST, &p, d as f32));
                d += 125;
            }
            out.push_str(&format!("pure t{} v{} {:016x}\n", c_id(t), var, h));
        }
    }
    // the param table, the defaults, the names and the tips
    let mut h = H0;
    let tab = tool_param_table();
    h = fnv_u32(h, tab.len() as u32);
    for pi in tab {
        h = fnv(h, pi.key.as_bytes());
        h = fnv(h, pi.label.as_bytes());
        h = fnv(h, pi.unit.as_bytes());
        h = fnv_u32(h, pi.field as u32);
        h = fnv_f(h, pi.min);
        h = fnv_f(h, pi.max);
        h = fnv_f(h, pi.step);
        h = fnv_u32(h, pi.eraser_uses as u32);
    }
    for t in TOOLS {
        let mut p = ToolParams::default();
        tool_params_default_pre21(t, &mut p);
        for i in 0..ToolParams::COUNT {
            h = fnv_f(h, p.get(i));
        }
        h = fnv(h, tool_name(t).as_bytes());
        // (the C build gave new marker strokes its first tip: real ink is 2.4's, issue #388)
        h = fnv_u32(h, if t == TOOL_MARKER { TIP_FIRST } else { brush_tip_current(t) } as u32);
        for v in 0..3u8 {
            // (the C build's tips: those a turned lasso selection gives since 2.4, issue #375, it never had, as it
            // had no Ink pen; test_lasso_turn.rs checks them; nor pixel art's cells, issue #406, which test_pixel.rs
            // checks)
            let turned = (t == TOOL_HIGHLIGHTER && v == TIP_HIGHLIGHTER_HORIZONTAL)
                || (t == TOOL_FOUNTAIN && v >= TIP_FOUNTAIN_TURNED)
                || (t == TOOL_CALLIGRAPHY && v == TIP_CALLIGRAPHY_LEANS_LEFT)
                || (t == TOOL_MARKER && v == TIP_MARKER_INK)
                || brush_cells(t, v);
            h = fnv_u32(h, (brush_tip_known(t, v) && !turned) as u32);
        }
    }
    for t in ORDER_C {
        h = fnv_u32(h, t.0 as u32);
    }
    out.push_str(&format!("table {:016x}\n", h));
}

fn smoothing(out: &mut String) {
    for a in 0..5 {
        let amount = a as f32 * 0.25;
        let mut sm = Smoother::default();
        smoother_reset(&mut sm);
        let st = make_stroke(N, 5150 + a as u32);
        let mut h = H0;
        for i in 0..N {
            let mut s = st[i];
            smoother_apply(&mut sm, amount, &mut s);
            h = fnv_f(h, s.x);
            h = fnv_f(h, s.y);
            h = fnv_f(h, s.pressure);
        }
        out.push_str(&format!("smooth a{} {:016x}\n", a, h));
    }
}

// a corrupt jump is not bridged; a stroke of one sample is one dab; times running backwards
fn odd(out: &mut String) {
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, CW, CH) == 0);
    let mut p = ToolParams::default();
    tool_params_default_pre21(TOOL_PENCIL, &mut p);
    let mut b = BrushState::default();
    brush_begin(&mut b, TOOL_PENCIL, &p, 5, 300.0);
    let s = PenSample { x: 100.0, y: 100.0, pressure: 0.7, tilt_x: 10.0, tilt_y: 20.0, t_ms: 5000 };
    brush_add(&mut b, &mut c, &s);
    let j = PenSample { x: 30000.0, y: 100.0, pressure: 0.7, tilt_x: 10.0, tilt_y: 20.0, t_ms: 100 };
    let d = brush_add(&mut b, &mut c, &j);
    let k = PenSample { x: 150.0, y: 120.0, pressure: 0.2, tilt_x: 0.0, tilt_y: 0.0, t_ms: 20 };
    let e = brush_add(&mut b, &mut c, &k);
    let mut h = fnv(H0, &c.px);
    h = fnv_u32(h, d.w as u32);
    h = fnv_u32(h, e.x as u32);
    h = fnv_u32(h, e.w as u32);
    h = fnv_f(h, b.carry);
    h = fnv_u32(h, b.prev.t_ms);
    out.push_str(&format!("odd {:016x}\n", h));
}

/// The C build's lines this build draws otherwise on purpose, each with what it draws now. A still pen (2.4, brush.rs
/// DWELL_*, the owner's ruling of 2026-12-08: only the pooling pens and the Spray build up while the pen stands still):
/// in these six of the probe's random strokes, the third variant's (three times as broad, its samples smoothed), with
/// the pencil, charcoal and the C build's twelfth tool (unknown, drawn as the pencil), the samples hover at a spot
/// within the pen's dwell_r (1.8 to 4.3 px here, three eighths of its radius) while their way zigzags 13 to 21 px, four
/// times that and more, and the rule lays no more dabs there until the stroke moves on (one or two samples' dabs a
/// stroke). Every other line, every erase stroke's among them, is the C build's.
const STILL_PEN: [(&str, &str); 6] = [
    ("stroke t0 v2 dpi300 m0 08f0bcb426478b20", "stroke t0 v2 dpi300 m0 fed11f0694dc8fd7"),
    ("stroke t0 v2 dpi300 m6 8ae925439d767ad7", "stroke t0 v2 dpi300 m6 bf2fa3165ad79b75"),
    ("stroke t8 v2 dpi300 m0 a37a77bf01279910", "stroke t8 v2 dpi300 m0 9904eaeb5106ba11"),
    ("stroke t8 v2 dpi300 m1 adbf5596f8fd72a1", "stroke t8 v2 dpi300 m1 dc83049a50b0e124"),
    ("stroke t8 v2 dpi226 m0 c2add8aa8ee089d9", "stroke t8 v2 dpi226 m0 925000b775147ef0"),
    ("stroke t12 v2 dpi226 m6 8cea26a9d8d6dbe2", "stroke t12 v2 dpi226 m6 f9a79b4ef7454a3d"),
];

/// And one stroke, one tone (2.4, brush.rs brush_one_pass, the owner's ruling of 2026-12-08: "shader tool and
/// highlighter should be exempt for now from the self stroke - crossing behavior"): the probe's random strokes wander
/// back over themselves (each sample steps up to 10 px either way, the highlighter's dab wider than that), so every
/// line the highlighter inks, all three variants' at both resolutions on white, on the gradient and clipped, draws
/// otherwise: a pixel the stroke reaches again after leaving it, or after turning back, is the darkest of its passes,
/// not the passes composed. Its erase and dry lines are the C build's.
const ONE_PASS: [(&str, &str); 18] = [
    ("stroke t4 v0 dpi300 m0 e8b0c9a7016d483b", "stroke t4 v0 dpi300 m0 000faf933d0f8cda"),
    ("stroke t4 v0 dpi300 m1 9edd1463a77093e6", "stroke t4 v0 dpi300 m1 12be3e7516e5e094"),
    ("stroke t4 v0 dpi300 m6 b139c3246d73b652", "stroke t4 v0 dpi300 m6 d7d23a6e9ff02262"),
    ("stroke t4 v0 dpi226 m0 c9b88c4ef070ac9f", "stroke t4 v0 dpi226 m0 837a267ac0b157b2"),
    ("stroke t4 v0 dpi226 m1 0563e06e3c0c138e", "stroke t4 v0 dpi226 m1 6f643dc0960c14d3"),
    ("stroke t4 v0 dpi226 m6 f16368f0d3693a26", "stroke t4 v0 dpi226 m6 a5248139a862b181"),
    ("stroke t4 v1 dpi300 m0 45db6ef447ebc6fd", "stroke t4 v1 dpi300 m0 6e33a84cdd33014c"),
    ("stroke t4 v1 dpi300 m1 182b151d79d5ead5", "stroke t4 v1 dpi300 m1 7e268877a5ce6510"),
    ("stroke t4 v1 dpi300 m6 17fbde0ea0514286", "stroke t4 v1 dpi300 m6 d02906cf341fb84b"),
    ("stroke t4 v1 dpi226 m0 81c0c5cf6a61e8f9", "stroke t4 v1 dpi226 m0 f873eab3ba00977b"),
    ("stroke t4 v1 dpi226 m1 5112fb997b2f7ac4", "stroke t4 v1 dpi226 m1 edaa977802ad274b"),
    ("stroke t4 v1 dpi226 m6 ccb072ea4d422b24", "stroke t4 v1 dpi226 m6 eb386fa6ca0f9ef9"),
    ("stroke t4 v2 dpi300 m0 a660f08c2a31ed28", "stroke t4 v2 dpi300 m0 3e13a8157051a250"),
    ("stroke t4 v2 dpi300 m1 d7375ef6d4db92d7", "stroke t4 v2 dpi300 m1 94e9a9d23d7b1bd5"),
    ("stroke t4 v2 dpi300 m6 e8cb8e223e5e941f", "stroke t4 v2 dpi300 m6 47bd247cb55534ab"),
    ("stroke t4 v2 dpi226 m0 d3b43a7a0157955c", "stroke t4 v2 dpi226 m0 bc6262603cd55a03"),
    ("stroke t4 v2 dpi226 m1 81107231c85301e7", "stroke t4 v2 dpi226 m1 eaaaa1030259420f"),
    ("stroke t4 v2 dpi226 m6 2bb15f6ae39563a5", "stroke t4 v2 dpi226 m6 74f4246af009eb24"),
];

// The deterministic renderer, hashed scenario by scenario against what the C build drew.
fn brush_matches_the_c_build() {
    let mut out = String::new();
    pure(&mut out);
    smoothing(&mut out);
    odd(&mut out);
    let dpis = [300.0f32, 226.0];
    for ti in 0..TOOLS.len() {
        for var in 0..3 {
            for di in 0..2 {
                for mode in 0..8 {
                    scenario(&mut out, ti, var, dpis[di], mode, 0);
                }
            }
        }
    }
    if !RECORDING_HOST {
        eprintln!("  brush: not the recording host (clang, arm64 macOS): renders not compared");
        return;
    }
    let want: &str = include_str!("fixtures/brush_probe_c.txt");
    // (the C build's lines as this build draws them where it draws otherwise on purpose: STILL_PEN, ONE_PASS)
    let want: String = want
        .lines()
        .map(|w| match STILL_PEN.iter().chain(ONE_PASS.iter()).find(|(c, _)| *c == w) {
            Some((_, now)) => format!("{now}\n"),
            None => format!("{w}\n"),
        })
        .collect();
    let (got_lines, want_lines): (Vec<&str>, Vec<&str>) = (out.lines().collect(), want.lines().collect());
    check!(got_lines.len() == want_lines.len());
    let mut bad = 0;
    for (g, w) in got_lines.iter().zip(want_lines.iter()) {
        check!(g == w);
        if g != w {
            bad += 1;
            if bad <= 12 {
                eprintln!("  rust {g}\n  c    {w}");
            }
        }
    }
}

// The Ink pen is the picker's middle pen, where the fineliner was, and its line follows the pressure: a hairline at a
// light touch, about a third of a millimetre at the owner's median pressure (0.55), its full 0.55 mm pressed; black
// all the way, and drawn Solid.
fn the_ink_pen_takes_the_fineliners_place() {
    // (and since 2.4 the Spray has the fountain pen's place, issue #388; the Shader, issue #400, is the Highlighter's
    // tip, no pen of the picker's own, so the picker is the C build's three rows of three)
    let want: Vec<ToolKind> = ORDER_C
        .iter()
        .map(|&t| match t {
            TOOL_FINELINER => TOOL_INK_PEN,
            TOOL_FOUNTAIN => TOOL_SPRAY,
            t => t,
        })
        .collect();
    check!(TOOL_ORDER[..] == want[..] && TOOL_PENS == 9 && TOOL_ORDER[(TOOL_PENS - 1) / 2] == TOOL_INK_PEN);
    check!(TOOL_ORDER[TOOL_PENS - 1] == TOOL_HIGHLIGHTER && !TOOL_ORDER.contains(&TOOL_SHADER));
    let mut p = ToolParams::default();
    tool_params_default(TOOL_INK_PEN, &mut p);
    let mm = |q: f32| {
        let (mut r, mut o) = (0.0f32, 0.0f32);
        brush_dab(TOOL_INK_PEN, &p, &PenSample { pressure: q, ..Default::default() }, 300.0, &mut r, &mut o);
        (2.0 * r * 25.4 / 300.0, o)
    };
    let (light, mid, full) = (mm(0.0), mm(0.55), mm(1.0));
    check!((light.0 - 0.15).abs() < 0.01 && (mid.0 - 0.33).abs() < 0.02 && (full.0 - 0.55).abs() < 0.01);
    check!(light.1 == 1.0 && mid.1 == 1.0 && full.1 == 1.0);
    check!(brush_ink_solid(TOOL_INK_PEN, 0, &p, 0));
    // In a page file it is the fineliner's variant 1, drawn with the fineliner's look by every version.
    check!(brush_ink_solid(TOOL_FINELINER, TIP_FINELINER_INK, &p, 0) && brush_rim(TOOL_INK_PEN) == brush_rim(TOOL_FINELINER));
}

// Pen feel's table: field i is the ToolParams field named by the key (the C's offsetof).
fn the_param_table_names_its_fields() {
    let tab = tool_param_table();
    check!(tab.len() == ToolParams::COUNT);
    for (i, pi) in tab.iter().enumerate() {
        let mut p = ToolParams::default();
        *tool_param_ptr(&mut p, pi) = 7.0 + i as f32;
        let named = match pi.key {
            "size_min_mm" => p.size_min_mm,
            "size_max_mm" => p.size_max_mm,
            "opacity_min" => p.opacity_min,
            "opacity_max" => p.opacity_max,
            "pressure_floor" => p.pressure_floor,
            "pressure_ceiling" => p.pressure_ceiling,
            "pressure_gamma" => p.pressure_gamma,
            "tilt_min_deg" => p.tilt_min_deg,
            "tilt_max_deg" => p.tilt_max_deg,
            "tilt_size" => p.tilt_size,
            "tilt_opacity" => p.tilt_opacity,
            "grain" => p.grain,
            "smoothing" => p.smoothing,
            _ => -1.0,
        };
        check!(named == 7.0 + i as f32);
        check!(p.get(pi.field) == 7.0 + i as f32);
    }
}

// strokes_work_bound (page.rs: brush_walk_work, brush_pool_work, brush_spray_work) is at least what a stroke's dabs
// take as it draws: each dab's square at its own radius and 32 more, summed over a dry run's dabs (a Spray's blots
// too), for every tool with every tip it is drawn with (a tip this version does not know draws with the current one:
// for the Spray, each pattern picked; pixel art's cells, issue #406, among them, counted by their cells: brush_cells_work)
// and every erase texture (the cells' white runs too), at sizes, tilts and pressures across their ranges, along
// five ways: moving with steps from a fraction of a pixel to a long jump; moving and standing still in turns, with gaps
// up to past the most a gap counts for (real ink's still dabs, a Spray pooling); jumps a quarter second apart, then
// points that neither move nor take time (the Spray's carried blots); a clock that runs back now and then; and a pen
// held still throughout, a quarter second a sample (no way at all: every dab is a still one or a blot).
fn the_work_bound_covers_every_dab() {
    // (tool, seed, tip, the Spray's pattern picked)
    let mut kinds: Vec<(ToolKind, u32, u8, u8)> = Vec::new();
    for t in (0..TOOL_COUNT as i32).map(ToolKind).filter(|&t| t != TOOL_ERASER) {
        for v in (0..16u8).filter(|&v| brush_tip_known(t, v)) {
            kinds.push((t, 7, v, TIP_SPRAY_BLOTS));
        }
        let picked = if t == TOOL_SPRAY { SPRAY_PATTERNS } else { 1 };
        for p in 0..picked {
            kinds.push((t, 7, 15, p)); // (a tip no version names yet)
        }
    }
    for tex in (0..TOOL_COUNT as i32).map(ToolKind) {
        kinds.push((TOOL_ERASER, erase_seed(tex, 7), 0, TIP_SPRAY_BLOTS));
    }
    // (pixel art's white runs: white ink of the ballpoint's texture with the cells' tip; its cells are among the tips
    // above, as brush_tip_known has them)
    kinds.push((TOOL_ERASER, erase_seed(TOOL_BALLPOINT, 7), TIP_BALLPOINT_CELLS, TIP_SPRAY_BLOTS));
    check!(kinds.contains(&(TOOL_BALLPOINT, 7, TIP_BALLPOINT_CELLS, TIP_SPRAY_BLOTS)));
    let was = brush_spray_pattern();
    let steps = [0.2f32, 0.7, 2.5, 9.0, 40.0, 700.0];
    let gaps = [12i64, 0, 250, 7, 4000, 13, 1];
    let mut worst = [0.0f64; 5];
    for (t, seed, tip, picked) in kinds {
        brush_spray_pattern_set(picked);
        for (lo, hi, tilt) in [(0.1f32, 0.1f32, 0.0f32), (0.2, 3.0, 0.0), (1.0, 12.0, 2.0)] {
            for way in 0..5usize {
                let mut prm = ToolParams::default();
                tool_params_default(stroke_render_tool(&Stroke { tool: t, seed, ..Default::default() }), &mut prm);
                (prm.size_min_mm, prm.size_max_mm, prm.tilt_size) = (lo, hi, tilt);
                let mut s = stroke_new(t, &prm, seed);
                if t != TOOL_ERASER || tip != 0 {
                    s.ext[2] = (s.ext[2] & 0xF0) | tip;
                }
                let (mut x, mut y, mut ms) = (300.0f32, 300.0f32, 0i64);
                let n = if way == 0 { 400u32 } else { 200 };
                for k in 0..n {
                    let a = k as f32 * 0.37;
                    let ku = k as usize;
                    let (d, gap) = match way {
                        0 => (steps[(ku * 5 + ku / 7) % steps.len()], 8),
                        1 if (ku / 20) % 2 == 1 => (0.0, gaps[ku % gaps.len()]),
                        1 => (steps[ku % 4], 8),
                        2 if k < n / 2 => (700.0, 250),
                        2 => (0.0, 0),
                        3 => (steps[ku % 4], [30i64, -500, 250, 0, 1000][ku % 5]),
                        _ => (0.0, 250),
                    };
                    ms = (ms + gap).max(0);
                    (x, y) = (300.0 + (x - 300.0 + d * a.cos()).rem_euclid(1400.0), 300.0 + (y - 300.0 + d * a.sin()).rem_euclid(1400.0));
                    let pressure = if way == 2 { 1.0 } else { (k % 11) as f32 / 10.0 };
                    let at = PenSample { x, y, pressure, tilt_x: (k % 7) as f32 * 12.0 - 36.0, tilt_y: (k % 5) as f32 * 15.0 - 30.0, t_ms: ms as u32 };
                    stroke_append(&mut s, &at, 300.0);
                }
                let page = Rect { x: 0, y: 0, w: 2000, h: 2000 };
                let mut none = Canvas { px: Vec::new(), w: 2000, h: 2000, stride: 2000, clip: page };
                let mut b = BrushState::default();
                stroke_brush_begin(&mut b, &s, 300.0, None, 0, 0, 0);
                b.dry = true;
                b.dab_log = Some(Vec::new());
                for q in &s.pts {
                    brush_add(&mut b, &mut none, q);
                }
                let took: f64 = b.dab_log.unwrap().iter().map(|d| (2.0 * d.1 as f64 + 3.0).powi(2) + 32.0).sum();
                // (a cell stroke's bound is its work exactly, a sum of equal cells against their product: equal to
                // rounding, as the cells' own check below has it)
                let cells = brush_cells(stroke_render_tool(&s), stroke_tip(&s));
                let bound = strokes_work_bound(&[s], 300.0);
                let bound = if cells { bound * (1.0 + 1e-9) } else { bound };
                check!(took > 0.0 && took <= bound);
                if took > bound {
                    eprintln!("  tool {} texture {:#x} tip {tip} (pattern {picked}) {lo}..{hi} mm, way {way}: dabs took {took:.0}, bound {bound:.0}", t.0, seed >> 24);
                }
                worst[way] = worst[way].max(took / bound);
            }
        }
    }
    brush_spray_pattern_set(was);
    eprintln!("  the work bound: a stroke's dabs take at most {:.0?}% of it (by way)", worst.map(|w| w * 100.0));
    // Cell strokes (pixel art, issue #406) are counted by their cells (brush_cells_work), exactly: what a dry run's
    // dabs take (one a cell filled, half its side) is the bound, to rounding, for ink and white ink, at the smallest,
    // a middle and the largest cells, along steps from inside a cell to long jumps, with a jump past 20000 px (not
    // bridged, there or back) among them.
    for n in [1, 4, CELL_STEPS_MAX] {
        for white in [false, true] {
            let mut prm = ToolParams::default();
            tool_params_default(TOOL_BALLPOINT, &mut prm);
            let w = n as f32 * CELL_MM;
            (prm.size_min_mm, prm.size_max_mm, prm.opacity_min, prm.opacity_max) = (w, w, 0.6, 0.6);
            let mut s = if white { stroke_new(TOOL_ERASER, &prm, erase_seed(TOOL_BALLPOINT, 7)) } else { stroke_new(TOOL_BALLPOINT, &prm, 7) };
            s.ext[2] = TIP_BALLPOINT_CELLS;
            let (mut x, mut y) = (300.0f32, 300.0f32);
            for k in 0..400u32 {
                let a = k as f32 * 0.37;
                let d = steps[(k as usize * 5 + k as usize / 7) % steps.len()];
                (x, y) = (300.0 + (x - 300.0 + d * a.cos()).rem_euclid(1400.0), 300.0 + (y - 300.0 + d * a.sin()).rem_euclid(1400.0));
                let far = if k == 200 { 25_000.0 } else { 0.0 };
                stroke_append(&mut s, &PenSample { x: x + far, y, pressure: 1.0, t_ms: k * 8, ..Default::default() }, 300.0);
            }
            check!(brush_cells(stroke_render_tool(&s), stroke_tip(&s)));
            let page = Rect { x: 0, y: 0, w: 2000, h: 2000 };
            let mut none = Canvas { px: Vec::new(), w: 2000, h: 2000, stride: 2000, clip: page };
            let mut b = BrushState::default();
            stroke_brush_begin(&mut b, &s, 300.0, None, 0, 0, 0);
            b.dry = true;
            b.dab_log = Some(Vec::new());
            for q in &s.pts {
                brush_add(&mut b, &mut none, q);
            }
            let took: f64 = b.dab_log.unwrap().iter().map(|d| (2.0 * d.1 as f64 + 3.0).powi(2) + 32.0).sum();
            let bound = strokes_work_bound(&[s], 300.0);
            check!(took > 0.0 && (took - bound).abs() <= 1e-9 * bound);
            if (took - bound).abs() > 1e-9 * bound {
                eprintln!("  cells of {n} steps, white {white}: dabs took {took:.0}, bound {bound:.0}");
            }
        }
    }
}

#[test]
fn test_brush() {
    run!(brush_matches_the_c_build);
    run!(the_param_table_names_its_fields);
    run!(the_ink_pen_takes_the_fineliners_place);
    run!(the_work_bound_covers_every_dab);
    done();
}

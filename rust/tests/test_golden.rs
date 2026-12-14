// test_golden.c: renders that must never change. Every paper 1.0.0-beta knows and a stroke of
// every tool, rendered at the Scribe's 1860x2480 and 300 dpi, checked against CRC32s recorded
// from the 1.0.0-beta sources (this table was made at the base of 1.0.0-beta.2, whose src/ was
// the released 1.0.0-beta's). A page someone already wrote must look exactly the same in every
// later version: if one of these fails, old pages changed. Never re-record the table to make a
// change pass; fix the change. (1.2.0's vertical highlighter tip drew old strokes with the new tip
// until 2.0.0-beta.5 recorded the tip on each stroke, issue #5: old strokes match this table
// again, and the vertical tip's own renders are listed separately below. 2.3.0 draws the ruled
// papers, Cornell, Graph paper and Dot grid darker, on the owner's ask, issue #314: their renders
// are listed separately below too, and every render of the ink alone still matches this table.
// 2.4 keeps a highlighter stroke one tone where it comes back over itself, on the owner's ruling,
// issue #432: the renders with the highlighter's round tip are listed separately below too.
// The papers that came after 1.0.0-beta, Cross grid, Isometric, Hexagon and Seyes rule, are
// recorded from 2.3.0 in a table of their own below: Seyes's render is 2.2.0's, unchanged.)
//
// GRIMOIRE_GOLDEN_PRINT=1 prints the table instead of checking it (that is how it was made).
// The values hold for the host build this suite runs on (clang on arm64 macOS): another
// compiler or CPU may round floats differently, so there the comparison is skipped.
//
// The Rust build is checked against the C's recorded values: these are the arbiter of the render
// path (PORTING.md, Tests). Rust's arm64 macOS build contracts a * b + c as clang does (fmla).
#![allow(clippy::needless_range_loop)]
mod testlib;
use grimoire::prelude::*;
use std::sync::OnceLock;
use testlib::*;

const DPI: f32 = 300.0;
const W: i32 = 1860;
const H: i32 = 2480;
/// the fixed kinds 1.0.0-beta knows: PAPER_NARROW..PAPER_BASS7
const BETA_PAPER_COUNT: i32 = 17;
/// the tool ids 1.0.0-beta knows: TOOL_PENCIL..TOOL_CALLIGRAPHY
const BETA_TOOL_COUNT: usize = 10;

const GOLDEN_HOST: bool = cfg!(all(target_arch = "aarch64", target_os = "macos"));

// A stroke stores its settings as 13 floats (docs/FORMAT.md): ToolParams never changes size.
const _: () = assert!(std::mem::size_of::<ToolParams>() == 13 * std::mem::size_of::<f32>(), "ToolParams is frozen at 13 floats");

// ToolParams from its 13 floats, in field order.
fn tp(v: [f32; 13]) -> ToolParams {
    let mut p = ToolParams::default();
    for (i, x) in v.iter().enumerate() {
        *p.get_mut(i) = *x;
    }
    p
}

// 1.0.0-beta's default settings for each tool (src/brush.c, tool_params_default), frozen here:
// defaults may change in a later version, but a stroke keeps the snapshot it was drawn with.
fn k_beta_params() -> [ToolParams; BETA_TOOL_COUNT] {
    [
    tp([0.20, 0.45, 0.30, 0.95, 0.03, 0.85, 1.25, 15.0, 60.0, 1.6, 0.45, 0.65, 0.10]),  // pencil
    tp([0.26, 0.36, 0.38, 0.85, 0.03, 0.80, 1.10, 25.0, 70.0, 0.35, 0.10, 0.50, 0.15]),  // mechanical
    tp([0.30, 0.48, 0.85, 1.00, 0.02, 0.55, 0.60, 30.0, 75.0, 0.10, 0.00, 0.06, 0.35]),  // ballpoint
    tp([2.5, 7.0, 1.0, 1.0, 0.0, 0.60, 1.00, 30.0, 75.0, 0.0, 0.0, 0.0, 0.0]),  // eraser
    tp([4.0, 5.0, 0.55, 0.65, 0.02, 0.50, 0.80, 30.0, 70.0, 0.2, 0.0, 0.0, 0.40]),  // highlighter
    tp([0.35, 1.10, 0.90, 1.00, 0.02, 0.60, 0.80, 30.0, 75.0, 0.0, 0.0, 0.0, 0.30]),  // fountain
    tp([0.28, 0.34, 1.00, 1.00, 0.01, 0.30, 1.00, 30.0, 75.0, 0.0, 0.0, 0.0, 0.30]),  // fineliner
    tp([1.50, 2.00, 0.92, 1.00, 0.01, 0.40, 0.70, 30.0, 75.0, 0.3, 0.0, 0.04, 0.30]),  // marker
    tp([0.80, 2.40, 0.30, 1.00, 0.03, 0.85, 1.00, 45.0, 75.0, 2.0, 0.35, 0.85, 0.15]),  // charcoal
    tp([0.70, 1.40, 0.92, 1.00, 0.02, 0.60, 0.80, 10.0, 25.0, 0.0, 0.0, 0.0, 0.30]),  // calligraphy
    ]
}

// Three custom music layouts, as stored on disk (music_encode must still produce these).
fn k_music() -> [(MusicLayout, u32); 3] {
    [
        (MusicLayout { systems: 3, n: 5, part: [PART_TREBLE, PART_BASS, PART_TAB6, PART_LYRICS, PART_TAB4, PART_NONE] }, 0x4307b921),
        (MusicLayout { systems: 2, n: 4, part: [PART_ALTO, PART_TENOR, PART_PERC, PART_TAB7, PART_NONE, PART_NONE] }, 0x4200a543),
        (MusicLayout { systems: 6, n: 3, part: [PART_LYRICS, PART_TREBLE, PART_BASS, PART_NONE, PART_NONE, PART_NONE] }, 0x4600021b),
    ]
}

// Recorded from the 1.0.0-beta sources on 2026-10-19 (GRIMOIRE_GOLDEN_PRINT=1).
const K_GOLDEN: [(&str, u32); 90] = [
    ("paper 0", 0x57638e39),
    ("paper 1", 0x98cd1286),
    ("paper 2", 0x1b0f66e6),
    ("paper 3", 0x68b3566c),
    ("paper 4", 0xe08d3ace),
    ("paper 5", 0x5fa6d50c),
    ("paper 6", 0xbda74f6d),
    ("paper 7", 0x6ecc544c),
    ("paper 8", 0x0531cc67),
    ("paper 9", 0x91a5d1f7),
    ("paper 10", 0x2144d948),
    ("paper 11", 0xca11ef8b),
    ("paper 12", 0x1dd6d7a4),
    ("paper 13", 0xa631f68b),
    ("paper 14", 0xb57c5a8b),
    ("paper 15", 0xfd5d47f4),
    ("paper 16", 0x13fa2364),
    ("custom music 0", 0xa34002e2),
    ("custom music 1", 0x26ce7de9),
    ("custom music 2", 0xb9a665aa),
    ("medium rule, pencil", 0x62d3bb3a),
    ("medium rule, pencil, ink", 0x0cd4f241),
    ("medium rule, pencil, paper", 0x98cd1286),
    ("medium rule, mechanical pencil", 0x897d012f),
    ("medium rule, mechanical pencil, ink", 0x8f2475bf),
    ("medium rule, mechanical pencil, paper", 0x98cd1286),
    ("medium rule, ballpoint", 0x92c42d6d),
    ("medium rule, ballpoint, ink", 0xee1629ce),
    ("medium rule, ballpoint, paper", 0x98cd1286),
    ("medium rule, eraser", 0x98cd1286),
    ("medium rule, eraser, ink", 0xe08d3ace),
    ("medium rule, eraser, paper", 0x98cd1286),
    ("medium rule, highlighter", 0x6eda0d5b),
    ("medium rule, highlighter, ink", 0x4c159364),
    ("medium rule, highlighter, paper", 0x98cd1286),
    ("medium rule, fountain pen", 0x04ef983b),
    ("medium rule, fountain pen, ink", 0x772a3f9b),
    ("medium rule, fountain pen, paper", 0x98cd1286),
    ("medium rule, fineliner", 0x431d1354),
    ("medium rule, fineliner, ink", 0xd177bf82),
    ("medium rule, fineliner, paper", 0x98cd1286),
    ("medium rule, marker", 0xefcaee3e),
    ("medium rule, marker, ink", 0xb203d91f),
    ("medium rule, marker, paper", 0x98cd1286),
    ("medium rule, charcoal", 0xb65bb58a),
    ("medium rule, charcoal, ink", 0xddce7929),
    ("medium rule, charcoal, paper", 0x98cd1286),
    ("medium rule, calligraphy pen", 0x3143fdc1),
    ("medium rule, calligraphy pen, ink", 0xa42da566),
    ("medium rule, calligraphy pen, paper", 0x98cd1286),
    ("grand staff, pencil", 0xe78a9cd7),
    ("grand staff, pencil, ink", 0x0cd4f241),
    ("grand staff, pencil, paper", 0x0531cc67),
    ("grand staff, mechanical pencil", 0xb96ee1d4),
    ("grand staff, mechanical pencil, ink", 0x8f2475bf),
    ("grand staff, mechanical pencil, paper", 0x0531cc67),
    ("grand staff, ballpoint", 0x3679b20a),
    ("grand staff, ballpoint, ink", 0xee1629ce),
    ("grand staff, ballpoint, paper", 0x0531cc67),
    ("grand staff, eraser", 0x0531cc67),
    ("grand staff, eraser, ink", 0xe08d3ace),
    ("grand staff, eraser, paper", 0x0531cc67),
    ("grand staff, highlighter", 0x665532fe),
    ("grand staff, highlighter, ink", 0x4c159364),
    ("grand staff, highlighter, paper", 0x0531cc67),
    ("grand staff, fountain pen", 0xc6e3a133),
    ("grand staff, fountain pen, ink", 0x772a3f9b),
    ("grand staff, fountain pen, paper", 0x0531cc67),
    ("grand staff, fineliner", 0xc24dc4ed),
    ("grand staff, fineliner, ink", 0xd177bf82),
    ("grand staff, fineliner, paper", 0x0531cc67),
    ("grand staff, marker", 0x3d9d8de1),
    ("grand staff, marker, ink", 0xb203d91f),
    ("grand staff, marker, paper", 0x0531cc67),
    ("grand staff, charcoal", 0xa5643825),
    ("grand staff, charcoal, ink", 0xddce7929),
    ("grand staff, charcoal, paper", 0x0531cc67),
    ("grand staff, calligraphy pen", 0x433efb0d),
    ("grand staff, calligraphy pen, ink", 0xa42da566),
    ("grand staff, calligraphy pen, paper", 0x0531cc67),
    ("medium rule, every tool", 0x1d589bf4),
    ("medium rule, every tool, ink", 0xe653463a),
    ("medium rule, every tool, paper", 0x98cd1286),
    ("medium rule, every tool, file of 26678 bytes", 0x1ab5b75f),
    ("medium rule, every tool, read back", 0xb91c7fea),
    ("grand staff, every tool", 0x23997dea),
    ("grand staff, every tool, ink", 0xe653463a),
    ("grand staff, every tool, paper", 0x0531cc67),
    ("grand staff, every tool, file of 26678 bytes", 0x4bc35d72),
    ("grand staff, every tool, read back", 0x09bc38eb),
];

const K_VERTICAL_TIP: [(&str, u32); 6] = [
    ("medium rule, highlighter, vertical tip", 0xe1df8dfc),
    ("medium rule, highlighter, vertical tip, ink", 0xe83cb220),
    ("medium rule, highlighter, vertical tip, paper", 0x98cd1286),
    ("grand staff, highlighter, vertical tip", 0xb2bc9b09),
    ("grand staff, highlighter, vertical tip, ink", 0xe83cb220),
    ("grand staff, highlighter, vertical tip, paper", 0x0531cc67),
];

// The papers 2.3.0 draws darker (issue #314; the owner, 2026-11-26: "can we darken all the layouts except
// seyes?"): Narrow, Medium and Wide rule with and without margin, Cornell, Dot grid and Graph paper (Cross
// grid, Isometric and Hexagon came after 1.0.0-beta and have no render here), and so the renders of ink on
// Medium rule as a whole and of Medium rule alone. These replace the table's values for these names only:
// the ink alone (", ink"), the music papers, Blank and the page files are still the table's.
const K_DARKER_PAPERS: [(&str, u32); 34] = [
    ("paper 0", 0x796efd0f),
    ("paper 1", 0xb72d0f4f),
    ("paper 2", 0x2a39dbfe),
    ("paper 5", 0x45c9e336),
    ("paper 6", 0xc6039fa5),
    ("paper 7", 0x3fa9a116),
    ("paper 10", 0x6acef115),
    ("paper 11", 0x4f0073dd),
    ("paper 12", 0x1fbc57e1),
    ("medium rule, pencil", 0x87e6fc8f),
    ("medium rule, pencil, paper", 0xb72d0f4f),
    ("medium rule, mechanical pencil", 0xc2e1145f),
    ("medium rule, mechanical pencil, paper", 0xb72d0f4f),
    ("medium rule, ballpoint", 0x163d1d28),
    ("medium rule, ballpoint, paper", 0xb72d0f4f),
    ("medium rule, eraser", 0xb72d0f4f),
    ("medium rule, eraser, paper", 0xb72d0f4f),
    ("medium rule, highlighter", 0x35389423),
    ("medium rule, highlighter, paper", 0xb72d0f4f),
    ("medium rule, highlighter, vertical tip", 0x7ab8ce7a),
    ("medium rule, highlighter, vertical tip, paper", 0xb72d0f4f),
    ("medium rule, fountain pen", 0xfea47a49),
    ("medium rule, fountain pen, paper", 0xb72d0f4f),
    ("medium rule, fineliner", 0xfaae563f),
    ("medium rule, fineliner, paper", 0xb72d0f4f),
    ("medium rule, marker", 0xab568557),
    ("medium rule, marker, paper", 0xb72d0f4f),
    ("medium rule, charcoal", 0x4a05a78c),
    ("medium rule, charcoal, paper", 0xb72d0f4f),
    ("medium rule, calligraphy pen", 0x6b2b9d00),
    ("medium rule, calligraphy pen, paper", 0xb72d0f4f),
    ("medium rule, every tool", 0xb85616e9),
    ("medium rule, every tool, paper", 0xb72d0f4f),
    ("medium rule, every tool, read back", 0xca81475f),
];

// The highlighter's stroke since 2.4 (issue #432, the owner's ruling of 2026-12-08: "shader tool and highlighter
// should be exempt for now from the self stroke - crossing behavior"; brush.rs brush_one_pass): one stroke keeps one
// tone, a pixel it reaches again after leaving it being the darkest of its passes, not the passes composed. The
// zigzag's round tip leaves the inside of each of its five turns and reaches it again on the way out, so 69 pixels
// there are lighter than 1.0.0-beta drew them, by 18 levels at the most; every other pixel is the table's. The
// vertical tip's renders do not change (its narrow edge never leaves a pixel it comes back to), nor does any paper.
// These replace the table's values for these names only, and the darker papers' for Medium rule.
const K_ONE_PASS: [(&str, u32); 10] = [
    ("medium rule, highlighter", 0xd129cb86),
    ("medium rule, highlighter, ink", 0xa804ccc1),
    ("grand staff, highlighter", 0xbeb8f739),
    ("grand staff, highlighter, ink", 0xa804ccc1),
    ("medium rule, every tool", 0x08a27543),
    ("medium rule, every tool, ink", 0x56a72590),
    ("medium rule, every tool, read back", 0x7a7524f5),
    ("grand staff, every tool", 0x936d1e40),
    ("grand staff, every tool, ink", 0x56a72590),
    ("grand staff, every tool, read back", 0xb9485b41),
];

// The papers that came after 1.0.0-beta (PAPER_RETICLE..PAPER_SEYES), recorded from 2.3.0 on 2026-11-26 (issue
// #314) at Seyes's panel scale 1 (paper_set_panel_ppi: the simulator's, the tests' and the host exporter's), so
// that they hold from then on as the papers above do: Seyes rule as the owner tuned it in 2.0.0-beta.2 and 2.1.0
// (its render here is 2.2.0's, byte for byte), Cross grid, Isometric and Hexagon as #314 drew them darker. Seyes
// recorded again in 2.4 (issue #394), whose margin shrinks to a whole number of 8 mm squares (0x8746ab47 before).
const K_LATER_PAPERS: [(&str, u32); 4] = [
    ("paper 17", 0x585397f1),
    ("paper 18", 0x936f8509),
    ("paper 19", 0x58706660),
    ("paper 20", 0xf9a26516),
];

// The renderer's whole fingerprint (page.rs page_render_fingerprint: the ink page, then every paper on a page of its
// own), with the fonts loaded and Seyes at scale 1, recorded from 2.3.0 on 2026-11-26 (issue #314). Every kept
// drawing, Pages preview and Library card is stamped with it, so a fingerprint that changed though nothing draws
// otherwise (one that took in the version, say) would have every one of them drawn again at each update, and only a
// recorded value shows it. Recorded again only with a change that draws ink or a paper otherwise, which draws them
// all again once: in 2.4 (issue #375) for the tips a turned lasso selection gives, which the ink page draws since
// (page.rs page_ink_fingerprint_strokes), as 2.3 draws them with their tools' current tips (0x3583_e261_89a3_8730
// before); and again in 2.4 for the 2.4 lanes merged together (0x3e2a_6c76_5440_c736 before): real ink (issue #388),
// the marker's and the Ink pen's new tips, the Spray and the marker's new defaults; the Shader (issue #400), whose wash
// the ink page draws since; Seyes's margin of whole squares (issue #394); and user layers (issue #408), two of which
// the ink page has over its rows since, the upper one hidden (page.rs page_fingerprint_layers); and pixel art's cells
// (issue #406), the ballpoint's tip variant 1, which 2.3 draws as round bars. The hidden one is drawn
// until the layer controls ship (page.rs LAYERS_HIDE off), as a version before user layers draws it; turning
// LAYERS_HIDE on records it again. (Each lane alone recorded its own: 0x6aa4_0c3e_710f_195f for #388 to #400,
// 0xe050_86c0_cb3a_fcec for #394, 0x10fd_e49b_953d_b1cd for #408 (0x81ce_36ca_8b86_5ca9 while the hidden layer was
// left out), 0x8b30_ce52_91ef_6bb2 for #406; this is the merged renderer's, as test_golden measures it, with #418's Gray ink, which
// leaves it as it is: 0x51d6_9aa9_e6d1_3856 while the hidden layer was left out, 0x9a43_4840_f2f6_80c5 before #406's
// cells merged.) Recorded again for 2.4.0 (issue #432, the owner's rulings of 2026-12-08; 0xf4ad_2f70_c60e_168e
// before, 2.4.0-beta.1's): the marker's real-ink row (variant 1) drawn as the felt tip, its rows drawn with its new
// defaults, and the Spray's rows at its new rate (SPRAY_PER_MS 0.32), fewer blots. (The Shader's passes and the still
// pen, brush.rs WASH_* and DWELL_*, of the same issue, are not why: no row goes back over itself, and none stands
// still but the pooling rows and the Spray's. The issue's branch had 0x2584_d102_948e_747e and 0xe654_736d_e795_24a1
// while the felt tip was a variant of its own, never released.) And again, once, for one stroke, one tone and the
// marker as a solid line (issue #432, the owner's rulings of 2026-12-08; 0xffe5_23a2_dae4_7abc before): the
// highlighter's rows (brush.rs brush_one_pass), whose zigzags reach the inside of their turns again on the way out,
// keep one tone there; and the marker's real-ink row (variant 1) draws 2.3's solid line, the first tip's, with its
// slight pool, not the felt tip's dark core in a soft edge. (0xa446_1567_d6fa_f659 with the highlighter's change
// alone. The Shader's wash, back to 2.4.0-beta.1's, draws its rows as before: no row goes back over itself.)
const K_RENDER_FINGERPRINT: u64 = 0x717f_a5b4_e22a_02f7;

fn crc32_bytes(crc: u32, p: &[u8]) -> u32 {
    static CRC_TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = CRC_TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for i in 0..256u32 {
            let mut c = i;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
            }
            t[i as usize] = c;
        }
        t
    });
    let mut crc = !crc;
    for &b in p {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

fn crc_canvas(c: &Canvas) -> u32 {
    let mut crc = 0;
    for y in 0..c.h {
        let at = (y * c.stride) as usize;
        crc = crc32_bytes(crc, &c.px[at..at + c.w as usize]);
    }
    crc
}

fn g_print() -> bool {
    std::env::var_os("GRIMOIRE_GOLDEN_PRINT").is_some()
}

fn golden(name: &str, crc: u32) {
    if g_print() {
        println!("    (\"{}\", 0x{:08x}),", name, crc);
        return;
    }
    if !GOLDEN_HOST {
        return;
    }
    for &(n, expected) in K_ONE_PASS.iter().chain(K_DARKER_PAPERS.iter()).chain(K_GOLDEN.iter()).chain(K_VERTICAL_TIP.iter()).chain(K_LATER_PAPERS.iter()) {
        if n != name {
            continue;
        }
        check!(expected == crc);
        if expected != crc {
            eprintln!("  {}: 0x{:08x}, recorded 0x{:08x}", name, crc, expected);
        }
        return;
    }
    eprintln!("  {}: not in the table", name);
    check!(false); // every render has a recorded value
}

// One stroke across the page: a zigzag whose pressure starts below every deadzone, swells to
// full and fades again, with the pen leaning from left to right and nodding, so each tool shows
// its widths, darkness, grain, tilt shading and (calligraphy) its turning nib. Plain arithmetic
// only; seeds stay below 2^24.
fn golden_stroke(tool: usize, y0: f32, seed: u32) -> Box<Stroke> {
    let mut s = stroke_new(ToolKind(tool as i32), &k_beta_params()[tool], seed);
    const N: i32 = 161;
    for i in 0..N {
        let f = i as f32 / (N - 1) as f32;
        let tri = ((f * 6.0) % 2.0 - 1.0).abs();
        let bell = fmla(-fmla(2.0, f, -1.0), fmla(2.0, f, -1.0), 1.0);
        let q = PenSample {
            x: fmla(1420.0, f, 220.0),
            y: fmla(60.0 * f, f, fmla(170.0, tri, y0) - 85.0),
            pressure: if i < 3 { 0.0 } else { fmla(0.96, bell, 0.04) },
            tilt_x: fmla(120.0, f, -60.0),
            tilt_y: fmla(50.0, tri, -15.0),
            t_ms: i as u32 * 7,
        };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

fn seed_for(tool: usize) -> u32 {
    0x00A5F00Du32 + tool as u32 * 40503
}

// Names for the table, fixed here (paper_name and tool_name may be translated one day).
const K_TOOL_KEY: [&str; BETA_TOOL_COUNT] = [
    "pencil", "mechanical pencil", "ballpoint", "eraser", "highlighter", "fountain pen", "fineliner", "marker", "charcoal", "calligraphy pen",
];
fn paper_key(k: PaperKind) -> &'static str {
    if k == PAPER_MEDIUM {
        "medium rule"
    } else {
        "grand staff"
    }
}

// Renders `pg` three ways: whole, ink only (on white) and paper only.
fn golden_page(c: &mut Canvas, pg: &Page, name: &str) {
    let full = Rect { x: 0, y: 0, w: W, h: H };
    page_render(c, pg, full, DPI);
    golden(name, crc_canvas(c));
    canvas_fill(c, full, 255);
    page_render_layers(c, pg, full, DPI, PAGE_LAYER_INK);
    golden(&cformat!("%s, ink", name), crc_canvas(c));
    canvas_fill(c, full, 0);
    page_render_layers(c, pg, full, DPI, PAGE_LAYER_PAPER);
    golden(&cformat!("%s, paper", name), crc_canvas(c));
}

// Every name the darker papers list is one the tables recorded, with another value, and none is a render of
// ink alone: what a page's strokes draw is unchanged.
fn darker_papers_replace_paper_renders_only() {
    for &(name, crc) in &K_DARKER_PAPERS {
        let before = K_GOLDEN.iter().chain(K_VERTICAL_TIP.iter()).find(|&&(n, _)| n == name);
        check!(before.is_some_and(|&(_, was)| was != crc) && !name.ends_with(", ink") && !name.contains("file of"));
        check!(name.starts_with("medium rule") || ["paper 0", "paper 1", "paper 2", "paper 5", "paper 6", "paper 7", "paper 10", "paper 11", "paper 12"].contains(&name));
    }
}

fn papers() {
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, W, H) == 0);
    let full = Rect { x: 0, y: 0, w: W, h: H };
    // (Seyes at the layout's own millimetres, as with no panel: K_LATER_PAPERS)
    paper_set_panel_ppi(0.0, DPI);
    for gothic in 0..2 {
        // Paper labels and clefs come from Terminess in both themes: the theme never shows on a page.
        font_set_gothic(gothic != 0);
        // (every fixed kind: those 1.0.0-beta knows, then K_LATER_PAPERS; a kind added later has no value
        // recorded, and fails until it has one)
        for k in 0..PAPER_COUNT {
            canvas_fill(&mut c, full, 0);
            paper_render(&mut c, PaperKind(k as u32), full, DPI);
            let key = cformat!("paper %d", k);
            if gothic == 0 || !g_print() {
                golden(&key, crc_canvas(&c));
            }
        }
        for (i, (m, stored)) in k_music().iter().enumerate() {
            let k = music_encode(m);
            check!(k.0 == *stored);
            canvas_fill(&mut c, full, 0);
            paper_render(&mut c, PaperKind(*stored), full, DPI);
            let key = cformat!("custom music %d", i as i32);
            if gothic == 0 || !g_print() {
                golden(&key, crc_canvas(&c));
            }
        }
    }
    font_set_gothic(false);
    canvas_free(&mut c);
}

fn renderers_fingerprint() {
    paper_set_panel_ppi(0.0, DPI);
    font_set_gothic(false);
    let fp = page_render_fingerprint();
    if g_print() {
        println!("    // K_RENDER_FINGERPRINT: 0x{fp:016x}");
        return;
    }
    if !GOLDEN_HOST {
        return;
    }
    check!(fp == K_RENDER_FINGERPRINT);
    if fp != K_RENDER_FINGERPRINT {
        eprintln!("  the renderer's fingerprint: 0x{fp:016x}, recorded 0x{K_RENDER_FINGERPRINT:016x}");
    }
}

fn one_stroke_of_every_tool() {
    const PAPERS: [PaperKind; 2] = [PAPER_MEDIUM, PAPER_GRAND];
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, W, H) == 0);
    for pi in 0..2 {
        for t in 0..BETA_TOOL_COUNT {
            let mut pg = page_new(W, H, PAPERS[pi]);
            page_add(&mut pg, golden_stroke(t, 1240.0, seed_for(t)));
            let key = cformat!("%s, %s", paper_key(PAPERS[pi]), K_TOOL_KEY[t]);
            golden_page(&mut c, &pg, &key);
            if ToolKind(t as i32) == TOOL_HIGHLIGHTER {
                // the same stroke as drawn since 2.0.0-beta.5: vertical tip
                stroke_mark_tip(&mut pg.strokes[0]);
                check!(stroke_tip(&pg.strokes[0]) == TIP_HIGHLIGHTER_VERTICAL);
                let key = cformat!("%s, highlighter, vertical tip", paper_key(PAPERS[pi]));
                golden_page(&mut c, &pg, &key);
            }
            page_free(pg);
        }
    }
    canvas_free(&mut c);
}

// Every drawing tool on one page, overlapping its neighbours (no eraser: no released build
// ever wrote one). The same pages also go through the file format: the bytes 1.0.0-beta wrote
// for them, and the page read back from those bytes, must not change either.
fn all_tools_on_one_page() {
    const PAPERS: [PaperKind; 2] = [PAPER_MEDIUM, PAPER_GRAND];
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, W, H) == 0);
    for pi in 0..2 {
        let mut pg = page_new(W, H, PAPERS[pi]);
        let mut row = 0;
        for t in 0..BETA_TOOL_COUNT {
            if ToolKind(t as i32) == TOOL_ERASER {
                continue;
            }
            page_add(&mut pg, golden_stroke(t, fmla(245.0, row as f32, 260.0), seed_for(t)));
            row += 1;
        }
        let key = cformat!("%s, every tool", paper_key(PAPERS[pi]));
        golden_page(&mut c, &pg, &key);
        let mut bytes: Vec<u8> = Vec::new();
        check!(page_serialize(&pg, &mut bytes) == 0);
        let key = cformat!("%s, every tool, file of %zu bytes", paper_key(PAPERS[pi]), bytes.len());
        golden(&key, crc32_bytes(0, &bytes));
        let mut back: Option<Box<Page>> = None;
        check!(page_deserialize(&bytes, &mut back) == 0 && back.is_some());
        if let Some(back) = back {
            check!(back.strokes.len() == pg.strokes.len() && back.paper == pg.paper);
            page_render(&mut c, &back, Rect { x: 0, y: 0, w: W, h: H }, DPI);
            let key = cformat!("%s, every tool, read back", paper_key(PAPERS[pi]));
            golden(&key, crc_canvas(&c));
            page_free(back);
        }
        page_free(pg);
    }
    canvas_free(&mut c);
}

#[test]
fn test_golden() {
    check!(font_init() == 0); // papers draw labels and clefs
    check!(PAPER_COUNT >= BETA_PAPER_COUNT && TOOL_COUNT >= BETA_TOOL_COUNT);
    if !GOLDEN_HOST && !g_print() {
        eprintln!("  golden: not the recording host (clang, arm64 macOS): renders not compared");
    }
    if g_print() {
        println!("const K_GOLDEN: [(&str, u32); N] = [");
    }
    run!(darker_papers_replace_paper_renders_only);
    run!(papers);
    run!(renderers_fingerprint);
    run!(one_stroke_of_every_tool);
    run!(all_tools_on_one_page);
    if g_print() {
        println!("];");
    }
    done();
}

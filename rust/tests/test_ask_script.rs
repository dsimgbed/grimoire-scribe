//! Ask (Pashto on answer pages): shaping and drawing Arabic-script runs, ai_script.rs.

mod testlib;
use grimoire::ai_script::*;
use grimoire::assets::FONT_NOTO_NASKH_ARABIC;
use grimoire::canvas::*;
use grimoire::util::mm_to_px;
use skrifa::raw::FontRef;
use skrifa::MetadataProvider;
use testlib::*;

const PX: f32 = 42.5; // 3.6 mm at 300 dpi

/// Every Pashto-only letter, the Arabic letters Pashto spells with, and the Arabic-script punctuation.
const PASHTO: &str = "\u{67c}\u{689}\u{693}\u{69a}\u{696}\u{681}\u{685}\u{6d0}\u{6cd}\u{626}\u{643}\u{64a}\u{6cc}\u{647}\u{629}\u{6c0}\u{60c}\u{61f}\u{61b}";

fn gids(s: &str) -> Vec<u16> {
    shape_rtl(s, PX).glyphs.iter().map(|g| g.gid).collect()
}

fn script_ranges() {
    for c in ['\u{600}', '\u{6ff}', '\u{750}', '\u{77f}', '\u{870}', '\u{89f}', '\u{8a0}', '\u{8ff}', '\u{fb50}', '\u{fdff}', '\u{fe70}', '\u{feff}', '\u{685}', '\u{60c}'] {
        check!(is_arabic_script(c));
    }
    for c in ['a', 'Z', '0', ' ', '(', '\u{5ff}', '\u{700}', '\u{74f}', '\u{780}', '\u{86f}', '\u{900}', '\u{fb4f}', '\u{fe00}', '\u{ff00}', '\u{4e2d}'] {
        check!(!is_arabic_script(c));
    }
}

fn font_covers_pashto() {
    let font = FontRef::from_index(FONT_NOTO_NASKH_ARABIC, 0).unwrap();
    let map = font.charmap();
    for c in PASHTO.chars() {
        check!(map.map(c as u32).is_some_and(|g| g.to_u32() != 0));
    }
    // a static face, not the variable one
    check!(font.axes().len() == 0);
}

/// Noto Naskh draws a letter's dots as marks of their own, so a letter is a base glyph plus mark glyphs: the
/// tests compare the ids that differ, never count one glyph a letter.
fn shapes_differ_by_position() {
    let alone = gids("\u{628}");
    let three = gids("\u{628}\u{628}\u{628}");
    check!(three.iter().all(|g| *g != 0) && alone.iter().all(|g| *g != 0));
    // the dots are shared; the letter's isolated form is in the isolated run only, and the three joined
    // forms (final, medial, initial) are three different glyphs, none of them the isolated one
    let joined: Vec<u16> = three.iter().copied().filter(|g| !alone.contains(g)).collect();
    check!(joined.len() == 3 && joined[0] != joined[1] && joined[1] != joined[2] && joined[0] != joined[2]);
    check!(alone.iter().any(|g| !three.contains(g)));
}

/// The face makes lam-alef from two contextual glyphs (an initial lam and a final alef drawn as the ligature),
/// not one: what must hold is that the pair is the face's ligature forms, not the plain joined letters.
fn lam_alef_ligature() {
    let pair = gids("\u{644}\u{627}");
    check!(pair.len() <= 2 && pair.iter().all(|g| *g != 0));
    let lam_init = *gids("\u{644}\u{628}").last().unwrap();
    let alef_fina = gids("\u{628}\u{627}")[0];
    check!(!pair.contains(&lam_init) && !pair.contains(&alef_fina));
    // a lam before another letter is no ligature, and an alef after a letter is the plain final alef
    check!(gids("\u{644}\u{628}").len() >= 2);
    check!(gids("\u{628}\u{627}").contains(&alef_fina));
    // the ligature's precomposed code point shapes to one glyph
    check!(gids("\u{fefb}").len() == 1);
}

fn pashto_letters_have_glyphs() {
    for c in PASHTO.chars() {
        let run = shape_rtl(&c.to_string(), PX);
        check!(!run.glyphs.is_empty());
        check!(run.glyphs.iter().all(|g| g.gid != 0));
        check!(run.width > 0);
    }
    // and inside a word, where they take joined forms
    let word = shape_rtl("\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}", PX);
    check!(word.glyphs.len() >= 6 && word.glyphs.iter().all(|g| g.gid != 0));
}

fn draws_ink_no_box() {
    let px = mm_to_px(3.6, 300.0);
    let run = shape_rtl("\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}", px);
    check!(run.glyphs.iter().all(|g| g.gid != 0));
    check!(run.width > 0);
    let (asc, desc) = line_metrics(px);
    check!(asc > 0 && desc >= 0 && asc + desc < (px * 3.0) as i32);
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, 400, 200) == 0);
    let (x0, base) = (100, 100);
    draw_run(&mut c, &run, px, x0, base, 0);
    let (mut lo, mut hi, mut dark, mut top, mut bot) = (i32::MAX, i32::MIN, 0, i32::MAX, i32::MIN);
    for y in 0..c.h {
        for x in 0..c.w {
            if c.px[(y * c.stride + x) as usize] < 128 {
                dark += 1;
                lo = lo.min(x);
                hi = hi.max(x);
                top = top.min(y);
                bot = bot.max(y);
            }
        }
    }
    check!(dark > 100);
    // the ink sits inside the run's width, and inside the line the face reports
    check!(lo >= x0 && hi < x0 + run.width);
    check!(top >= base - asc && bot < base + desc);
    // a filled box (the .notdef rectangle) would be far inkier than six letters
    check!(dark < (run.width * (asc + desc)) / 2);
    canvas_free(&mut c);
    // clipping: nothing lands outside the clip
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, 400, 200) == 0);
    canvas_set_clip(&mut c, grimoire::util::Rect { x: 0, y: 0, w: x0 + run.width / 2, h: 200 });
    draw_run(&mut c, &run, px, x0, base, 0);
    let beyond = (0..c.h).any(|y| (x0 + run.width / 2..c.w).any(|x| c.px[(y * c.stride + x) as usize] != 255));
    check!(!beyond);
    canvas_free(&mut c);
    // a size the face cannot be asked for gives an empty run and draws nothing
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, 40, 40) == 0);
    draw_run(&mut c, &shape_rtl("\u{628}", px), px * 100.0, 5, 20, 0);
    check!(c.px.iter().all(|p| *p == 255));
    canvas_free(&mut c);
}

fn run_is_visual_order() {
    // seen, left to right: the final m, the alef, the lam, the initial s; the text reads the other way
    let word = shape_rtl("\u{633}\u{644}\u{627}\u{645}", PX);
    check!(word.glyphs.len() == 4);
    let xs: Vec<i32> = word.glyphs.iter().map(|g| g.x).collect();
    check!(xs.windows(2).all(|w| w[0] < w[1]));
    check!(xs[0] == 0 && *xs.last().unwrap() < word.width);
    // the alef does not join the meem after it, so the first glyph is the isolated meem
    check!(word.glyphs[0].gid == gids("\u{645}")[0]);
    // the last (rightmost) glyph is the initial seen, as in the two-letter word
    check!(word.glyphs[3].gid == *gids("\u{633}\u{644}").last().unwrap());
    check!(word.glyphs[3].gid != gids("\u{633}")[0]);
}

/// A mark's offset is in screen pixels, `y` down (as the doc of `ShapedGlyph` says): in "\u{641}" the dot is a glyph
/// of its own, drawn above the letter, and the face's anchor moves it a little down onto the letter, so its `y`
/// is positive here while the letter's own glyph has none. What is pinned: the dot's ink is above the letter's, and
/// a positive `y` moves the ink down by exactly that many rows (the sign is not flipped).
fn mark_offset_sign() {
    let run = shape_rtl("\u{641}", PX);
    check!(run.glyphs.len() == 2);
    let dots: Vec<ShapedGlyph> = run.glyphs.iter().copied().filter(|g| g.y != 0).collect();
    let base: Vec<ShapedGlyph> = run.glyphs.iter().copied().filter(|g| g.y == 0).collect();
    check!(dots.len() == 1 && base.len() == 1 && dots[0].y > 0);
    let top = |glyphs: Vec<ShapedGlyph>| {
        let r = ShapedRun { glyphs, width: run.width };
        let mut c = Canvas::default();
        assert!(canvas_init(&mut c, 200, 200) == 0);
        draw_run(&mut c, &r, PX, 50, 120, 0);
        let t = (0..c.h).find(|&y| (0..c.w).any(|x| c.px[(y * c.stride + x) as usize] < 128)).unwrap_or(i32::MAX);
        canvas_free(&mut c);
        t
    };
    let (dot_top, base_top) = (top(dots.clone()), top(base));
    check!(dot_top < base_top);
    let unmoved = top(vec![ShapedGlyph { y: 0, ..dots[0] }]);
    check!(dot_top == unmoved + dots[0].y);
}

/// Glyph 0 (.notdef) is never drawn: a run holding it leaves a gap, not the face's box.
fn notdef_is_skipped() {
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, 120, 120) == 0);
    let run = ShapedRun { glyphs: vec![ShapedGlyph { gid: 0, x: 0, y: 0 }], width: 40 };
    draw_run(&mut c, &run, PX, 20, 80, 0);
    check!(c.px.iter().all(|p| *p == 255));
    canvas_free(&mut c);
}

fn empty_and_odd_input() {
    let r = shape_rtl("", PX);
    check!(r.glyphs.is_empty() && r.width == 0);
    // lone combining marks, joiners and unpaired brackets shape to something and never panic
    for t in ["\u{64e}", "\u{200d}", "\u{200c}", "(", "\u{628}\u{200c}\u{628}", "\u{628}\u{200d}", "\u{64b}\u{64b}\u{64b}"] {
        let r = shape_rtl(t, PX);
        check!(r.width >= 0);
    }
    // sizes outside the face's range are an empty run, not a panic
    for px in [0.0, -3.0, f32::NAN, f32::INFINITY, 1.0e9] {
        let r = shape_rtl("\u{628}", px);
        check!(r.glyphs.is_empty() && r.width == 0);
    }
}

#[test]
fn test_ask_script() {
    run!(script_ranges);
    run!(font_covers_pashto);
    run!(shapes_differ_by_position);
    run!(lam_alef_ligature);
    run!(pashto_letters_have_glyphs);
    run!(draws_ink_no_box);
    run!(run_is_visual_order);
    run!(mark_offset_sign);
    run!(notdef_is_skipped);
    run!(empty_and_odd_input);
    done();
}

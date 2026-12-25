//! Ask (Gemini from the Kindle): typesetting an answer into page pictures, ai_answers.rs.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::bgimage::*;
use grimoire::brush::*;
use grimoire::font::{font_family_find, font_has_glyph, font_init, font_with_family, FontFace};
use grimoire::page::*;
use grimoire::paper::*;
use grimoire::util::mm_to_px;
use testlib::*;

const W: i32 = 1860;
const H: i32 = 2480;
const DPI: f32 = 300.0;

fn md_blocks() {
    let b = parse_light_markdown("# T\n\nPara **b**.\n- x\n1. y\n---");
    check!(b.len() == 5);
    check!(matches!(&b[0], Block::Heading(t) if t == "T"));
    check!(matches!(&b[1], Block::Para(t) if t == "Para **b**."));
    check!(matches!(&b[2], Block::Bullet(t) if t == "x"));
    check!(matches!(&b[3], Block::Numbered(1, t) if t == "y"));
    check!(matches!(&b[4], Block::Rule));
    // Lines of one paragraph join; a continuation indents under its bullet; other heading levels and
    // bullet markers are the same blocks; blank input is nothing.
    let b = parse_light_markdown("one\ntwo\n\n## H2\n* a\n  more\n- b\n10. ten\n***\n");
    check!(matches!(&b[0], Block::Para(t) if t == "one two"));
    check!(matches!(&b[1], Block::Heading(t) if t == "H2"));
    check!(matches!(&b[2], Block::Bullet(t) if t == "a more"));
    check!(matches!(&b[3], Block::Bullet(t) if t == "b"));
    check!(matches!(&b[4], Block::Numbered(10, t) if t == "ten"));
    check!(matches!(&b[5], Block::Rule) && b.len() == 6);
    check!(parse_light_markdown("  \n\n").is_empty());
}

/// Display math (`$$…$$`, `\[…\]`, alone or over several lines) is lifted out before the lines are classified, so
/// a formula line that starts with `+` is no bullet. fork: Ask
fn display_math_blocks() {
    let b = parse_light_markdown("Energy:\n$$\nQ = mc\\Delta T\n+ W\n$$\nDone.");
    check!(b == vec![Block::Para("Energy:".into()), Block::Math("Q = mc\\Delta T\n+ W".into()), Block::Para("Done.".into())]);
    let b = parse_light_markdown("- item\n  \\[a=b\\]");
    check!(b == vec![Block::Bullet("item".into()), Block::Math("a=b".into())]);
    let b = parse_light_markdown("So $$E = mc^2$$ holds.");
    check!(b == vec![Block::Para("So".into()), Block::Math("E = mc^2".into()), Block::Para("holds.".into())]);
    // an unclosed $$ is text
    let b = parse_light_markdown("Cost $$5 only");
    check!(b == vec![Block::Para("Cost $$5 only".into())]);
}

/// `\[…\]` is display math only at the start of a line: Markdown's escaped brackets in a sentence stay text. fork: Ask
fn escaped_brackets_mid_line_are_text() {
    let b = parse_light_markdown("See source \\[1\\] here.");
    check!(b == vec![Block::Para("See source \\[1\\] here.".into())]);
    let b = parse_light_markdown("Text\n\\[x = 1\\]\nmore");
    check!(b == vec![Block::Para("Text".into()), Block::Math("x = 1".into()), Block::Para("more".into())]);
}

/// Removing a mark the fonts cannot draw never tidies LaTeX's empty groups away. fork: Ask
fn strip_undrawable_keeps_latex() {
    let s = strip_undrawable("q\u{30a} so ${}^{14}C$ and $a &{}= b$ ( )");
    check!(s.contains("${}^{14}C$") && s.contains("$a &{}= b$"));
}

/// Inline math stays in its paragraph's text for the typesetter to find. fork: Ask
fn inline_math_survives_parse() {
    let b = parse_light_markdown("**Water equivalent ($W$):** text");
    check!(b == vec![Block::Para("**Water equivalent ($W$):** text".into())]);
}

// ---- math on the page (fork: Ask) ----

fn para(s: &str) -> Block {
    Block::Para(s.to_string())
}

fn terms(n: usize, var: &str) -> String {
    (1..=n).map(|k| format!("{var}_{{{k}}}")).collect::<Vec<_>>().join("+")
}

/// An inline formula is one unit on the line, its text the formula as words.
fn inline_math_is_one_unit() {
    let lines = layout_text(&[para("so $C = m \\cdot c$ (mass).")], W, DPI);
    check!(lines == vec!["so C = m · c (mass).".to_string()]);
}

/// The owner's Thermodynamics answers (Markdown as Gemini wrote it) typeset inside the margins.
fn thermo_answer_fits() {
    let answers = [
        "- **Thermal capacity (Heat capacity):** The amount of heat needed to raise the temperature of the entire object by 1°C (or 1 K), calculated as $C = m \\cdot c$ (mass × specific heat).\n- **Water equivalent ($W$):** The mass of water that absorbs or releases the exact same amount of heat as the object for the same change in temperature: $W = \\frac{m \\cdot c}{c_{\\text{water}}}$.\n- **What the MCQ means:** In the **CGS system**, the specific heat of water is defined as $c_{\\text{water}} = 1\\text{ cal}/(\\text{g}\\cdot^\\circ\\text{C})$, making $W = m \\cdot c$ numerically identical to the thermal capacity (though in SI units, $c_{\\text{water}} \\approx 4186\\text{ J}/(\\text{kg}\\cdot\\text{K})$).",
        "1. Phase/State: For example, water has $c_p \\approx 4.18\\text{ kJ/(kg}\\cdot\\text{K)}$ as a liquid, $\\approx 2.09\\text{ kJ/(kg}\\cdot\\text{K)}$ as ice.\n2. Temperature: causing $C_p$ and $C_v$ to increase with temperature.",
        "Entropy:\n$$\\Delta S = \\int_{1}^{2} \\frac{\\delta Q}{T} \\geq 0$$\nand\n$$\\begin{aligned} Q &= \\Delta U + W \\\\ &= m c_v \\Delta T + p \\Delta V \\end{aligned}$$",
    ];
    for md in answers {
        let blocks = parse_light_markdown(md);
        for p in typeset_pages(&blocks, W, H, DPI) {
            check!(margins_white(&p));
        }
        for l in layout_text(&blocks, W, DPI) {
            check!(!l.contains('$') && !l.contains("\\frac") && !l.contains("\\text"));
        }
    }
}

/// A line with a fraction in it is taller than a line of words.
fn tall_inline_grows_line() {
    let tall = layout_pitches(&[para("a $\\frac{a}{b}$ b")], W, DPI);
    let flat = layout_pitches(&[para("a b")], W, DPI);
    check!(tall[0] > flat[0]);
}

/// An inline formula wider than the line breaks before its top-level `=`.
fn long_inline_breaks_at_rel() {
    let f = format!("${} = {}$", terms(25, "x"), terms(25, "y"));
    let lines = layout_text(&[para(&format!("then {f} holds"))], W, DPI);
    check!(lines.len() >= 2);
    check!(lines.iter().skip(1).any(|l| l.starts_with('=')));
}

/// A display formula wider than the column is cut at its relations, each piece on a line, and shrunk if a piece is
/// still too wide; nothing reaches the margins.
fn display_too_wide_splits_then_shrinks() {
    let long = Block::Math(terms(300, "x"));
    for p in typeset_pages(&[long], W, H, DPI) {
        check!(margins_white(&p));
    }
    let three = Block::Math(format!("{} = {} = {}", terms(18, "a"), terms(18, "b"), terms(18, "c")));
    let n = layout_text(&[three.clone()], W, DPI).len();
    check!((2..=3).contains(&n));
    for p in typeset_pages(&[three], W, H, DPI) {
        check!(margins_white(&p));
    }
}

/// Math in a heading and inside bold is drawn as math.
fn math_in_bold_and_heading() {
    let lines = layout_text(&[Block::Heading("Find $\\Delta S$".into()), para("**Water ($W$):** x")], W, DPI);
    check!(lines.iter().any(|l| l.contains("Find ΔS")));
    check!(lines.iter().any(|l| l.contains("Water (W): x")));
    check!(lines.iter().all(|l| !l.contains('$')));
}

/// In a right-to-left paragraph a formula keeps its left-to-right order.
fn rtl_paragraph_math_ltr() {
    let md = format!("{SENTENCE} $a = b$ {SENTENCE}");
    let lines = layout_text(&[para(&md)], W, DPI);
    check!(lines.iter().any(|l| l.contains("a = b")));
    let _ = typeset_pages(&[para(&md)], W, H, DPI);
}

/// Arabic script is kept (ai_script.rs draws it); stray combining marks never reach the page (R21): live strings from
/// the first Pashto tutor run, now with the script left in.
fn strip_undrawable_cases() {
    let ar = "\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}";
    // the live strings: Arabic script beside its transliteration is untouched, x + caron -> ĥ
    check!(strip_undrawable("'\u{6cc}\u{648} \u{685}\u{648} \u{62e}\u{628}\u{631}\u{6d0}' (yaw tso x\u{30c}ab\u{259}re)") == "'\u{6cc}\u{648} \u{685}\u{648} \u{62e}\u{628}\u{631}\u{6d0}' (yaw tso \u{125}ab\u{259}re)");
    check!(strip_undrawable(&format!("'{ar}' (mafk\u{16b}ra)")) == format!("'{ar}' (mafk\u{16b}ra)"));
    check!(strip_undrawable(&format!("1. What does '{ar}' (mafk\u{16b}ra) mean?")) == format!("1. What does '{ar}' (mafk\u{16b}ra) mean?"));
    // every Arabic block, the joiners and direction marks, the marks and punctuation, empty-looking pairs too
    for t in ["a\u{600}\u{6ff}\u{750}\u{77f}\u{870}\u{89f}\u{8a0}\u{8ff}\u{fb50}\u{fdff}\u{fe70}\u{feff}b", "\u{627}\u{628}\u{62a}", "\"\u{627}\u{60c}\" end", "a \u{627} '' b", "\u{628}\u{200c}\u{628}\u{200d}\u{628}\u{200f}", "\u{64e}\u{64b}", "(\u{627}) [ \u{627} ] {\u{627}} **\u{627}**", "\u{6f2}\u{6f0}\u{6f2}\u{6f6} \u{662}"] {
        check!(strip_undrawable(t) == t);
    }
    // Markdown line structure and indents stay
    check!(strip_undrawable(&format!("- one '{ar}' two\n  more  here\n\nlast")) == format!("- one '{ar}' two\n  more  here\n\nlast"));
    // Latin text, other scripts and a mixed English sentence are untouched (even doubled spaces and empty
    // quotes when nothing was removed on the line)
    for t in ["Plain English, with 'quotes' and (brackets).", "It's a dog's life: \"fine\".", "x  y ''", "\u{4e2d}\u{6587} and \u{3b1}\u{3b2}", "\u{101}\u{113}\u{12b}\u{14d}\u{16b} \u{259} \u{1e6d} \u{1e0d} \u{159} \u{1e47} \u{125} \u{1f5}", "ts dz", ""] {
        check!(strip_undrawable(t) == t);
    }
    // combining marks: composed where a letter exists, removed where not
    check!(strip_undrawable("a\u{304}e\u{304}i\u{304}o\u{304}u\u{304} t\u{323}d\u{323}r\u{323}n\u{323} g\u{301} x\u{308}") == "\u{101}\u{113}\u{12b}\u{14d}\u{16b} \u{1e6d}\u{1e0d}\u{159}\u{1e47} \u{1f5} \u{125}");
    // the ṛ and ẍ the fonts lack (precomposed, or as the old key's x + caron) become ř and ĥ
    check!(strip_undrawable("\u{1e5b}\u{1e5a} \u{1e8d}\u{1e8c} x\u{30c}X\u{30c}") == "\u{159}\u{158} \u{125}\u{124} \u{125}\u{124}");
    check!(strip_undrawable("A\u{304} T\u{323}") == "\u{100} \u{1e6c}");
    check!(strip_undrawable("k\u{30c}ar z\u{301} \u{301}") == "kar z");
    check!(!strip_undrawable("q\u{30c} \u{300}\u{36f}").chars().any(|c| ('\u{300}'..='\u{36F}').contains(&c)));
    // a stray mark that leaves an empty pair or a doubled space behind: tidied, on that line only
    check!(strip_undrawable("a '\u{301}' b") == "a b");
    check!(strip_undrawable("see (\u{301}) and [ \u{301} ].") == "see and.");
    check!(strip_undrawable("water \u{301}, rain") == "water, rain");
    // and an Arabic letter with a stray Latin mark keeps its letter
    check!(strip_undrawable("\u{628}\u{301}") == "\u{628}");
}

/// The key letters of the Pashto tutor's transliteration scheme are drawn by the answer fonts (not boxes).
fn key_letters_have_glyphs() {
    font_init();
    for fam in [&b"literata"[..], &b"atkinson"[..]] {
        let ix = font_family_find(fam).unwrap_or(0);
        for cp in [0x101u32, 0x113, 0x12b, 0x14d, 0x16b, 0x259, 0x1e6d, 0x1e0d, 0x159, 0x158, 0x1e47, 0x125, 0x1f5] {
            for f in [FontFace::Regular, FontFace::Bold] {
                let has = font_with_family(ix, || font_has_glyph(f, cp));
                if !has {
                    eprintln!("MISSING {cp:x} {} bold={}", String::from_utf8_lossy(fam), f == FontFace::Bold);
                }
                check!(has);
            }
        }
    }
}

/// The darkest pixel in a rectangle of a page.
fn min_in(px: &[u8], x0: i32, y0: i32, x1: i32, y1: i32) -> u8 {
    let mut m = 255u8;
    for y in y0.max(0)..y1.min(H) {
        for x in x0.max(0)..x1.min(W) {
            m = m.min(px[(y * W + x) as usize]);
        }
    }
    m
}

fn margins_white(px: &[u8]) -> bool {
    let m = mm_to_px(18.0, DPI) as i32;
    min_in(px, 0, 0, W, m) == 255 && min_in(px, 0, H - m, W, H) == 255 && min_in(px, 0, 0, m, H) == 255 && min_in(px, W - m, 0, W, H) == 255
}

fn typeset_one_page() {
    check!(font_init() == 0);
    let blocks = parse_light_markdown("# Answer\n\nThe mark means **this** word is the key one.\n\n- first\n- second\n1. step\n---\nEnd.");
    let mut blocks = blocks;
    blocks.push(Block::Searched(vec!["what is a mark".into(), "second query".into()]));
    blocks.push(Block::Sources(vec![
        (1, "Example Page".into(), "https://example.org/a/b".into()),
        (2, "nytimes.com".into(), "https://vertexaisearch.cloud.google.com/grounding-api-redirect/xyz".into()),
    ]));
    let pages = typeset_pages(&blocks, W, H, DPI);
    check!(pages.len() == 1);
    check!(pages[0].len() == (W * H) as usize);
    check!(min_in(&pages[0], 0, 0, W, H) < 100);
    check!(margins_white(&pages[0]));
    // The paper is white where nothing is drawn.
    check!(pages[0][(H / 2 * W + W - 200) as usize] == 255);
}

fn typeset_long_and_unbreakable() {
    check!(font_init() == 0);
    let mut md = String::from("# Long\n\n");
    for i in 0..3000 {
        md.push_str(["alpha", "bravo", "**charlie**", "delta", "echo."][i % 5]);
        md.push(' ');
        if i % 40 == 39 {
            md.push_str("\n\n");
        }
    }
    md.push_str("\n\nhttps://example.org/");
    md.push_str(&"abcdefghij0123456789".repeat(19));
    md.push_str("\n\nUrdu \u{627}\u{631}\u{62f}\u{648} and Chinese \u{4e2d}\u{6587} text.\n\n- ");
    md.push_str(&"W".repeat(300));
    let blocks = parse_light_markdown(&md);
    let pages = typeset_pages(&blocks, W, H, DPI);
    check!(pages.len() >= 2);
    let m = mm_to_px(18.0, DPI) as i32;
    for p in &pages {
        check!(p.len() == (W * H) as usize);
        // no dark pixel anywhere in the right margin
        check!(min_in(p, W - m, 0, W, H) == 255);
        check!(margins_white(p));
    }
    // An empty answer is still a page, and a tiny page size does not panic.
    check!(typeset_pages(&[], W, H, DPI).len() == 1);
    check!(!typeset_pages(&blocks[..3], 200, 300, DPI).is_empty());
}

fn bold_then_punctuation_has_no_gap() {
    check!(font_init() == 0);
    let one = |md: &str| layout_text(&parse_light_markdown(md), W, DPI);
    check!(one("**a**.") == vec!["a."]);
    check!(one("a **b**.") == vec!["a b."]);
    check!(one("(**x**) and **a**, **b** c") == vec!["(x) and a, b c"]);
    check!(one("**bold** next") == vec!["bold next"]);
    // pixels agree: "a" bold then "." sits where the same text drawn as one run puts it
    let gap = |md: &str| {
        let p = &typeset_pages(&parse_light_markdown(md), W, H, DPI)[0];
        // ink columns of the first text row band
        let m = mm_to_px(18.0, DPI) as i32;
        let mut cols = Vec::new();
        for x in m..W - m {
            if (m..m + 120).any(|y| p[(y * W + x) as usize] < 128) {
                cols.push(x);
            }
        }
        cols
    };
    let tight = gap("**Wi**.");
    let spaced = gap("**Wi** .");
    check!(!tight.is_empty() && !spaced.is_empty());
    check!(tight.last().unwrap() < spaced.last().unwrap());
    // a trailing unspaced piece stays with its word when the line is full: no line starts with "."
    let long = format!("{} **word**.", "wordy ".repeat(150));
    let lines = layout_text(&parse_light_markdown(&long), W, DPI);
    check!(lines.len() > 1 && lines.iter().all(|l| !l.starts_with('.')));
    check!(lines.last().unwrap().ends_with("word."));
}

fn sources_domain_lines() {
    let b = [Block::Sources(vec![
        (1, "Example Page".into(), "https://www.example.org/a?b=1".into()),
        (2, "bbc.co.uk".into(), "https://vertexaisearch.cloud.google.com/grounding-api-redirect/q".into()),
        (3, "Some headline".into(), "https://vertexaisearch.cloud.google.com/grounding-api-redirect/q".into()),
        (4, "nytimes.com".into(), "https://nytimes.com/x".into()),
    ])];
    let lines = source_lines(&b);
    check!(lines == vec!["[1] Example Page \u{2014} example.org", "[2] bbc.co.uk", "[3] Some headline", "[4] nytimes.com"]);
}

fn png_roundtrip() {
    let (w, h) = (64, 48);
    let px: Vec<u8> = (0..w * h).map(|i| (i % 251) as u8).collect();
    let png = encode_png_gray(&px, w, h);
    let mut pic = BgPicture { px: Vec::new(), w: 0, h: 0, ch: 0 };
    let mut why = "";
    check!(bgimage_decode(&png, &mut pic, &mut why) == 0);
    check!(pic.w == w && pic.h == h && pic.ch == 1);
    check!(pic.px == px);
}

// ---- answer state ----

fn item(n: u32, page_id: u32, box_k: [u16; 4], answer_page_id: u32) -> MarkItem {
    MarkItem { n, page_id, box_k, answer_page_id, quote: String::new() }
}

fn sample_state() -> NotebookAnswers {
    let mut a = NotebookAnswers::default();
    a.fingerprints.insert(3, 0xdead_beef_0123_4567);
    a.fingerprints.insert(7, 42);
    a.items.push(item(2, 3, [100, 200, 300, 400], 9));
    a.items.push(item(1, 3, [0, 0, 1000, 1000], 9));
    a.items.push(item(3, 7, [5, 6, 7, 8], 10));
    a.items[0].quote = "snap, elections\nsecond line = \"x\"; ünï 日本".into();
    a.answer_pages.insert(9, 3);
    a.answer_pages.insert(10, 7);
    a.pictures.insert(0x1234);
    a.pictures.insert(0xabcdef);
    a.continuations.insert(10);
    a.continuations.insert(77);
    a.next_n = 4;
    a
}

fn stroke_at(pts: &[(f32, f32)], tool: ToolKind) -> Box<Stroke> {
    let mut tp = ToolParams::default();
    tool_params_default(tool, &mut tp);
    let mut s = stroke_new(tool, &tp, 7);
    for (i, (x, y)) in pts.iter().enumerate() {
        let q = PenSample { x: *x, y: *y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

fn state_roundtrip() {
    let dir = tl_tmp();
    let ai = std::path::Path::new(&dir);
    let a = sample_state();
    check!(answers_save(ai, "20261201-131649-23fe", &a) == 0);
    check!(ai.join("answers/20261201-131649-23fe.ini").is_file());
    check!(answers_load(ai, "20261201-131649-23fe") == a);
    // no file: an empty state whose first badge is 1
    let none = answers_load(ai, "20261201-000000-0000");
    check!(none.items.is_empty() && none.fingerprints.is_empty() && none.answer_pages.is_empty() && none.next_n == 1);
    // an id that could leave the dir is refused, and loads as empty
    check!(answers_save(ai, "../evil", &a) == -1);
    check!(answers_save(ai, "a/b", &a) == -1);
    check!(answers_save(ai, "", &a) == -1);
    check!(!ai.join("evil.ini").exists() && !ai.parent().unwrap().join("evil.ini").exists());
    check!(answers_load(ai, "../evil") == NotebookAnswers::default());
    // damaged lines are skipped, and next_n never lets a number repeat
    std::fs::write(ai.join("answers/20261201-131649-bad0.ini"), "next_n=1\n[items]\nitem=5,1,1,2,3,4,8\nitem=junk\n[fingerprints]\nx=y\n").unwrap();
    let b = answers_load(ai, "20261201-131649-bad0");
    check!(b.items == vec![item(5, 1, [1, 2, 3, 4], 8)] && b.next_n == 6 && b.fingerprints.is_empty());
}

fn quote_roundtrip() {
    let dir = tl_tmp();
    let ai = std::path::Path::new(&dir);
    // with a quote full of line-format characters, and without one
    let a = sample_state();
    check!(a.items[0].quote.contains(',') && a.items[0].quote.contains('\n') && a.items[1].quote.is_empty());
    check!(answers_save(ai, "20261201-131649-q001", &a) == 0);
    let text = std::fs::read_to_string(ai.join("answers/20261201-131649-q001.ini")).unwrap();
    // (an item without a quote is the old 7-field line; with one, one more field that is hex)
    check!(text.lines().filter(|l| l.starts_with("item=")).all(|l| l.split(',').count() <= 8) && text.contains("item=1,3,0,0,1000,1000,9\n"));
    let b = answers_load(ai, "20261201-131649-q001");
    check!(b == a && b.items[0].quote == a.items[0].quote && b.items[1].quote.is_empty());
    // a state file from before quotes load with empty quotes; a damaged quote field is dropped, the item kept
    std::fs::write(ai.join("answers/20261201-131649-q002.ini"), "next_n=1\n[items]\nitem=5,1,1,2,3,4,8\nitem=6,1,1,2,3,4,8,zz\nitem=7,1,1,2,3,4,8,6162\n").unwrap();
    let c = answers_load(ai, "20261201-131649-q002");
    check!(c.items.len() == 3 && c.items[0].quote.is_empty() && c.items[1].quote.is_empty() && c.items[2].quote == "ab");
    check!(hex_decode(&hex_encode("é, \n")) == Some("é, \n".to_string()) && hex_decode("abc").is_none() && hex_decode("ff").is_none());
}

fn stats_roundtrip() {
    let dir = tl_tmp();
    let ai = std::path::Path::new(&dir);
    let mut a = sample_state();
    record_page(&mut a, 3, 0xabc, 1234, 1_796_000_000_123_456_789);
    record_page(&mut a, 11, 7, 24, 0);
    check!(a.fingerprints[&3] == 0xabc && a.stats[&3] == (1234, 1_796_000_000_123_456_789));
    check!(answers_save(ai, "20261201-131649-5747", &a) == 0);
    check!(answers_load(ai, "20261201-131649-5747") == a);
    // a state file from before stats loads with none; a damaged stat line is skipped
    std::fs::write(ai.join("answers/20261201-131649-0ld0.ini"), "next_n=1\n[fingerprints]\n3=ff\n").unwrap();
    let old = answers_load(ai, "20261201-131649-0ld0");
    check!(old.fingerprints[&3] == 0xff && old.stats.is_empty());
    std::fs::write(ai.join("answers/20261201-131649-bad1.ini"), "[stats]\n3=12\n4=a,b\n5=1,2,3\n6=10,20\n").unwrap();
    check!(answers_load(ai, "20261201-131649-bad1").stats == [(6, (10, 20))].into_iter().collect());
    // file_stat: length and time of a plain file, nothing for a missing file or a folder
    let f = ai.join("stat.txt");
    std::fs::write(&f, "12345").unwrap();
    check!(file_stat(&f).is_some_and(|(l, _)| l == 5));
    check!(file_stat(&ai.join("nope")).is_none() && file_stat(ai).is_none());
}

fn new_marks_by_fingerprint() {
    let mut a = NotebookAnswers::default();
    a.fingerprints.insert(1, 111);
    a.fingerprints.insert(2, 222);
    a.answer_pages.insert(50, 1);
    let pages = [(1, 111), (2, 999), (3, 333), (50, 777)];
    // page 1 matches, 2 changed, 3 never seen, 50 is an answer page with new ink (a follow-up question)
    check!(pages_with_new_marks(&a, &pages) == vec![2, 3, 50]);
    // an answer page whose ink was seen is no candidate, and one with no ink never is
    a.fingerprints.insert(50, 777);
    check!(pages_with_new_marks(&a, &pages) == vec![2, 3]);
    check!(pages_with_new_marks(&a, &[(50, EMPTY_INK_FINGERPRINT)]).is_empty());
    // an empty page is never a candidate, seen or not
    check!(pages_with_new_marks(&a, &[(4, EMPTY_INK_FINGERPRINT)]).is_empty());
    let p = page_new(W, H, PAPER_MEDIUM);
    check!(ink_fingerprint(&p) == EMPTY_INK_FINGERPRINT);
}

fn nothing_found_still_recorded() {
    let mut a = NotebookAnswers::default();
    check!(pages_with_new_marks(&a, &[(5, 1234)]) == vec![5]);
    a.fingerprints.insert(5, 1234);
    check!(a.items.is_empty());
    check!(pages_with_new_marks(&a, &[(5, 1234)]).is_empty());
    // the ink changing makes it a candidate again
    check!(pages_with_new_marks(&a, &[(5, 1235)]) == vec![5]);
}

fn fingerprint_follows_ink() {
    let mut p = page_new(W, H, PAPER_MEDIUM);
    page_add(&mut p, stroke_at(&[(100.0, 100.0), (200.0, 150.0), (300.0, 160.0)], TOOL_PENCIL));
    let f1 = ink_fingerprint(&p);
    check!(f1 != EMPTY_INK_FINGERPRINT && f1 == ink_fingerprint(&p));
    // the same ink drawn again hashes the same; a moved point, another tool, or another stroke does not
    let mut q = page_new(W, H, PAPER_MEDIUM);
    page_add(&mut q, stroke_at(&[(100.0, 100.0), (200.0, 150.0), (300.0, 160.0)], TOOL_PENCIL));
    check!(ink_fingerprint(&q) == f1);
    let mut moved = page_new(W, H, PAPER_MEDIUM);
    page_add(&mut moved, stroke_at(&[(100.0, 100.0), (200.0, 150.0), (301.0, 160.0)], TOOL_PENCIL));
    check!(ink_fingerprint(&moved) != f1);
    let mut other = page_new(W, H, PAPER_MEDIUM);
    page_add(&mut other, stroke_at(&[(100.0, 100.0), (200.0, 150.0), (300.0, 160.0)], TOOL_BALLPOINT));
    check!(ink_fingerprint(&other) != f1);
    page_add(&mut q, stroke_at(&[(500.0, 500.0), (510.0, 520.0)], TOOL_PENCIL));
    check!(ink_fingerprint(&q) != f1);
    // where a stroke's box lands in page units
    let bx = stroke_box_k(p.strokes[0].bbox, W, H);
    check!(bx[0] <= 53 && bx[2] >= 161 && bx[1] <= 41 && bx[3] >= 64);
}

fn answered_stroke_rule() {
    let mut a = NotebookAnswers::default();
    a.items.push(item(1, 4, [400, 400, 600, 500], 9));
    // grown by 25, the box covers x 375..625, y 375..525; a stroke counts when its box touches that
    check!(stroke_is_answered(&a, 4, [450, 420, 550, 480])); // fully inside
    check!(stroke_is_answered(&a, 4, [535, 420, 635, 480])); // partly inside
    check!(stroke_is_answered(&a, 4, [620, 420, 720, 480])); // only 5 units across inside: a circle's edge
    check!(stroke_is_answered(&a, 4, [380, 300, 420, 380])); // the "?" above a circle that reaches into the margin
    check!(!stroke_is_answered(&a, 4, [630, 420, 730, 480])); // clear of the grown box
    check!(!stroke_is_answered(&a, 4, [450, 530, 550, 600])); // clear below it
    check!(!stroke_is_answered(&a, 5, [450, 420, 550, 480])); // the same box on another page
    check!(!stroke_is_answered(&a, 4, [800, 800, 900, 900])); // far away stays black
    // a straight pen line (no height) inside counts; one outside does not
    check!(stroke_is_answered(&a, 4, [450, 450, 550, 450]));
    check!(!stroke_is_answered(&a, 4, [450, 700, 550, 700]));
}

fn items_out_of_range_are_clamped() {
    check!(clamp_box([1200, -5, 300, 100]) == [300, 0, 1000, 100]);
    check!(clamp_box([10, 20, 30, 40]) == [10, 20, 30, 40]);
    check!(clamp_box([900, 900, 100, 100]) == [100, 100, 900, 900]);
    check!(clamp_box([-100, -100, 5000, 5000]) == [0, 0, 1000, 1000]);
    check!(clamp_box([i32::MIN, i32::MAX, i32::MAX, i32::MIN]) == [0, 0, 1000, 1000]);
}

fn badge_stays_on_page() {
    let d = mm_to_px(6.0, DPI).round() as i32;
    let mut a = NotebookAnswers::default();
    a.items.push(item(1, 2, [400, 400, 600, 500], 9));
    a.items.push(item(2, 2, [900, 0, 1000, 100], 9)); // at the top-right corner of the page
    a.items.push(item(3, 3, [100, 100, 200, 200], 10)); // another page
    let r = badge_rects(&a, 2, W, H, DPI);
    check!(r.len() == 2 && r[0].0 == 1 && r[1].0 == 2);
    // the first sits just outside the box's top-right corner: right of x=600/1000, above y=400/1000
    let (cx, cy) = (W * 600 / 1000, H * 400 / 1000);
    check!(r[0].1.w == d && r[0].1.h == d);
    check!(r[0].1.x >= cx && r[0].1.x - cx <= d / 2 && r[0].1.y + r[0].1.h <= cy && cy - (r[0].1.y + r[0].1.h) <= d / 2);
    for (_, b) in &r {
        check!(b.x >= 0 && b.y >= 0 && b.x + b.w <= W && b.y + b.h <= H);
    }
    check!(badge_rects(&a, 3, W, H, DPI).len() == 1);
    check!(badge_rects(&a, 99, W, H, DPI).is_empty());
    // a tiny page still keeps the badge as far inside as it can
    for (_, b) in badge_rects(&a, 2, 20, 20, DPI) {
        check!(b.x >= 0 && b.y >= 0);
    }
}

/// FNV-1a over every page's bytes (and the page count): a fixed Latin sample's pictures, as the typesetter drew
/// them before right-to-left text was added. Latin-only answers must stay byte for byte the same.
fn page_hash(pages: &[Vec<u8>]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for b in (pages.len() as u32).to_le_bytes() {
        eat(b);
    }
    for p in pages {
        for &b in p {
            eat(b);
        }
    }
    h
}

fn latin_pages_unchanged() {
    check!(font_init() == 0);
    let mut md = String::from("# 1. What does 'mafk\u{16b}ra' mean?\n\nThe word **mafk\u{16b}ra** (idea, thought) is a feminine noun; in 2026 the plural is mafk\u{16b}re. \
        Key letters: \u{101} \u{113} \u{12b} \u{14d} \u{16b} \u{259}; t\u{323} d\u{323} r\u{323} n\u{323} g\u{301} x\u{30c}; ts dz.\n\n- One bullet with **bold**, then plain.\n- Another, longer bullet that has to wrap over \
        more than one line because it just keeps going and going on and on.\n1. First step.\n2. Second step.\n---\n## Small heading\n\n");
    for i in 0..260 {
        md.push_str(["alpha", "bravo", "**charlie**", "(delta)", "echo."][i % 5]);
        md.push(' ');
        if i % 37 == 36 {
            md.push_str("\n\n");
        }
    }
    md.push_str("\n\nhttps://example.org/");
    md.push_str(&"abcdefghij0123456789".repeat(12));
    let mut blocks = parse_light_markdown(&strip_undrawable(&md));
    blocks.push(Block::Searched(vec!["what is a mark".into(), "second query".into()]));
    blocks.push(Block::Sources(vec![
        (1, "Example Page".into(), "https://www.example.org/a?b=1".into()),
        (2, "nytimes.com".into(), "https://vertexaisearch.cloud.google.com/grounding-api-redirect/xyz".into()),
    ]));
    let pages = typeset_pages(&blocks, W, H, DPI);
    check!(pages.len() >= 2);
    // recorded from the typesetter as it was before Task 2 of the Pashto-script plan
    const EXPECTED: u64 = 0x66664ff4556ecc16;
    let got = page_hash(&pages);
    if got != EXPECTED {
        eprintln!("page hash {got:#018x} pages {}", pages.len());
    }
    check!(got == EXPECTED);
}

// ---- right-to-left text (Pashto) ----

/// "مفکوره" (mafkūra, idea), "ښه" (good), "دا یوه ښه کیسه ده" (this is a good story)
const MAFKURA: &str = "\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}";
const GOOD: &str = "\u{69a}\u{647}";
const SENTENCE: &str = "\u{62f}\u{627} \u{6cc}\u{648}\u{647} \u{69a}\u{647} \u{6a9}\u{6cc}\u{633}\u{647} \u{62f}\u{647}";

fn margin() -> i32 {
    mm_to_px(18.0, DPI) as i32
}

fn page_of(md: &str) -> Vec<u8> {
    typeset_pages(&parse_light_markdown(md), W, H, DPI).remove(0)
}

/// Which columns of the page have ink in rows y0..y1.
fn ink_cols(px: &[u8], y0: i32, y1: i32) -> Vec<bool> {
    (0..W).map(|x| (y0.max(0)..y1.min(H)).any(|y| px[(y * W + x) as usize] < 128)).collect()
}

/// The ink profile of the first line of a one-paragraph page, from its first inked column to its last.
fn profile(md: &str) -> Vec<bool> {
    let cols = ink_cols(&page_of(md), 0, margin() + 260);
    let a = cols.iter().position(|&b| b).unwrap_or(0);
    let z = cols.iter().rposition(|&b| b).unwrap_or(0);
    cols[a..=z].to_vec()
}

/// Where `needle` lies in `hay` as a whole stretch of columns, if it does.
fn find_at(hay: &[bool], needle: &[bool]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The columns of `needle`'s ink, searched in `hay` from `from` on.
fn find_from(hay: &[bool], needle: &[bool], from: usize) -> Option<usize> {
    find_at(hay.get(from..)?, needle).map(|i| i + from)
}

/// The ink a missing glyph leaves (font.rs's box): its dark pixels from a page that draws U+E000, which no face has.
fn box_template() -> (Vec<bool>, i32, i32) {
    let p = page_of("\u{e000}");
    let m = margin();
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in m..m + 200 {
        for x in m..m + 200 {
            if p[(y * W + x) as usize] < 128 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let mask = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| p[((y0 + y) * W + x0 + x) as usize] < 128).collect();
    (mask, w, h)
}

/// Whether the page holds the missing-glyph box anywhere in its text area (its dark pixels exactly).
fn has_missing_box(p: &[u8]) -> bool {
    let (mask, bw, bh) = box_template();
    assert!(bw > 8 && bh > 8 && mask.iter().filter(|b| **b).count() > 20);
    let m = margin();
    for y in m..H - m - bh {
        for x in m..W - m - bw {
            // (cheap first test: the box's top-left corner is ink)
            if p[(y * W + x) as usize] >= 128 {
                continue;
            }
            if (0..bh).all(|dy| (0..bw).all(|dx| (p[((y + dy) * W + x + dx) as usize] < 128) == mask[(dy * bw + dx) as usize])) {
                return true;
            }
        }
    }
    false
}

fn missing_box_template_is_found() {
    // the detector sees a box when there is one (a character no face has) and not on Latin or Arabic text
    check!(has_missing_box(&page_of("a \u{e000} b")));
    check!(!has_missing_box(&page_of("plain Latin text, (brackets) and 2026.")));
    check!(!has_missing_box(&page_of(&format!("{SENTENCE} {MAFKURA}"))));
}

fn rtl_paragraph_right_aligned() {
    let m = margin();
    let inner = W - 2 * m;
    // a short Pashto paragraph: its ink is at the right margin, none in the left 40% of the line
    let p = page_of(SENTENCE);
    let cols = ink_cols(&p, m, m + 200);
    let (lo, hi) = (cols.iter().position(|&b| b).unwrap() as i32, cols.iter().rposition(|&b| b).unwrap() as i32);
    check!(hi >= W - m - 20 && hi < W - m + 1);
    check!(lo > m + inner * 4 / 10);
    check!(!has_missing_box(&p));
    // a long one: the first line starts at the right margin and the last, shorter, one does too
    let long = vec![SENTENCE; 14].join(" ");
    let p = page_of(&long);
    let lines = layout_text(&parse_light_markdown(&long), W, DPI);
    check!(lines.len() >= 3);
    let band_end = ink_cols(&p, m, H - m);
    check!(band_end.iter().rposition(|&b| b).unwrap() as i32 >= W - m - 20);
    // each text row (a stretch of rows with ink) reaches the right margin; the rows are told apart by blank rows
    let mut rows: Vec<(i32, i32)> = Vec::new();
    let mut y = m;
    while y < H - m {
        let inked = (m..W - m).any(|x| p[(y * W + x) as usize] < 128);
        if inked {
            let y0 = y;
            while y < H - m && (m..W - m).any(|x| p[(y * W + x) as usize] < 128) {
                y += 1;
            }
            rows.push((y0, y));
        }
        y += 1;
    }
    check!(rows.len() >= 3);
    for &(y0, y1) in rows.iter().take(lines.len()) {
        let c = ink_cols(&p, y0, y1);
        check!(*c.iter().rposition(|b| *b).iter().next().unwrap() as i32 >= W - m - 20);
    }
    // a heading in Pashto and a bullet are right-aligned too, the bullet on the right
    let p = page_of(&format!("# {SENTENCE}"));
    let c = ink_cols(&p, m, m + 200);
    check!(c.iter().rposition(|&b| b).unwrap() as i32 >= W - m - 20);
    check!(c.iter().position(|&b| b).unwrap() as i32 > m + inner * 3 / 10);
    let p = page_of(&format!("- {MAFKURA}"));
    let c = ink_cols(&p, m, m + 200);
    check!(c.iter().rposition(|&b| b).unwrap() as i32 >= W - m - 20);
    check!(c.iter().position(|&b| b).unwrap() as i32 > m + inner / 2);
    // an English paragraph stays at the left
    let c = ink_cols(&page_of("Plain English."), m, m + 200);
    check!((c.iter().position(|&b| b).unwrap() as i32) < m + 20 && (c.iter().rposition(|&b| b).unwrap() as i32) < W / 2);
    // the paragraph's direction is its main script's, not its first letter's: an English explanation that opens
    // with a quoted Pashto sentence (live: an example sentence) reads left to right, starting at the left margin
    // with the quote's opening guillemet, the English after it in order
    let md = format!("\u{ab}{MAFKURA} {GOOD}.\u{bb} (mafkura) \"Everyone has their own ideology.\"");
    let p = page_of(&md);
    let c = ink_cols(&p, m, m + 200);
    check!((c.iter().position(|&b| b).unwrap() as i32) < m + 20);
    let line = &c[c.iter().position(|&b| b).unwrap()..=c.iter().rposition(|&b| b).unwrap()];
    check!(line.ends_with(&profile("ideology.\"")));
    check!(find_at(line, &profile("(mafkura)")).is_some_and(|i| i > profile(&format!("\u{ab}{MAFKURA}")).len()));
    // and a Pashto paragraph that opens with a Latin word is still right to left, right-aligned
    let c = ink_cols(&page_of(&format!("PDF {SENTENCE}")), m, m + 200);
    check!(c.iter().rposition(|&b| b).unwrap() as i32 >= W - m - 20);
}

fn mixed_line_order() {
    // English around a Pashto word in brackets: left to right as written, the word one stretch of ink between
    let line = |a: &str, b: &str, c: &str| format!("{a}{b}{c}");
    let head = profile("mmmmmm iiii (");
    let tail = profile(") wwwwww llll");
    let mid = profile(MAFKURA);
    let mixed_md = line("mmmmmm iiii (", MAFKURA, ") wwwwww llll");
    let mixed_p = page_of(&mixed_md);
    check!(!has_missing_box(&mixed_p));
    check!(layout_text(&parse_light_markdown(&mixed_md), W, DPI) == vec![mixed_md.clone()]);
    let cols = ink_cols(&mixed_p, 0, margin() + 260);
    let a = cols.iter().position(|&b| b).unwrap();
    let mixed = &cols[a..=cols.iter().rposition(|&b| b).unwrap()];
    // it starts at the left margin, with the English as it is alone
    check!(a as i32 <= margin() + 4);
    check!(mixed.starts_with(&head));
    // and ends with the rest of the English, as alone
    check!(mixed.ends_with(&tail));
    // the Pashto word, as drawn alone, lies between the two, not reversed
    let at = find_from(mixed, &mid, head.len());
    check!(at.is_some_and(|i| i + mid.len() <= mixed.len() - tail.len() + 2));
    let rev: Vec<bool> = mid.iter().rev().copied().collect();
    check!(rev == mid || find_from(mixed, &rev, head.len()).is_none());
    // a Pashto sentence with a Latin word and a number: the Latin keeps its own order, reading right to left
    // overall: the first word is the rightmost
    let md = format!("{MAFKURA} (PDF) {GOOD} 2026");
    let p = page_of(&md);
    check!(!has_missing_box(&p));
    let cols = ink_cols(&p, 0, margin() + 260);
    let a = cols.iter().position(|&b| b).unwrap();
    let line = &cols[a..=cols.iter().rposition(|&b| b).unwrap()];
    let (pdf, year, maf, good) = (profile("PDF"), profile("2026"), profile(MAFKURA), profile(GOOD));
    let (i_year, i_pdf, i_good, i_maf) = (find_at(line, &year), find_at(line, &pdf), find_at(line, &good), find_at(line, &maf));
    check!(i_year.is_some() && i_pdf.is_some() && i_good.is_some() && i_maf.is_some());
    // seen from the left: 2026, ښه, (PDF), مفکوره
    let (i_year, i_good, i_pdf, i_maf) = (i_year.unwrap_or(0), i_good.unwrap_or(0), i_pdf.unwrap_or(0), i_maf.unwrap_or(0));
    check!(i_year < i_good && i_good < i_pdf && i_pdf < i_maf);
    // the line is right-aligned and its words in the order written, right to left
    check!(layout_text(&parse_light_markdown(&md), W, DPI) == vec![md]);
    // an English line holding a word in Pashto and another English word after it keeps the English apart
    let p = page_of(&format!("The word {MAFKURA} means idea."));
    check!(!has_missing_box(&p));
}

fn punctuation_and_digits_in_rtl() {
    // "کال ۲۰۲۶ او 2026، ښه؟" : Arabic-Indic digits, Latin digits, the Arabic comma and question mark
    let md = "\u{6a9}\u{627}\u{644} \u{6f2}\u{6f0}\u{6f2}\u{6f6} \u{627}\u{648} 2026\u{60c} \u{69a}\u{647}\u{61f}";
    let p = page_of(md);
    check!(!has_missing_box(&p));
    let cols = ink_cols(&p, 0, margin() + 260);
    let line = &cols[cols.iter().position(|&b| b).unwrap()..=cols.iter().rposition(|&b| b).unwrap()];
    // the Latin digits are the Latin face's, read left to right
    check!(find_at(line, &profile("2026")).is_some());
    // the Arabic-Indic digits too: the shaped run of the number, as it is alone, is whole in the line
    check!(find_at(line, &profile("\u{6f2}\u{6f0}\u{6f2}\u{6f6}")).is_some());
    // (and not as the reversed number)
    let rev = profile("\u{6f6}\u{6f2}\u{6f0}\u{6f2}");
    check!(find_at(line, &rev).is_none());
    // the line is right-aligned, its text in the order written
    let (m, w) = (margin(), W);
    let c = ink_cols(&p, m, m + 200);
    check!(c.iter().rposition(|&b| b).unwrap() as i32 >= w - m - 20);
    check!(layout_text(&parse_light_markdown(md), W, DPI) == vec![md.to_string()]);
    // a number mark inside a number keeps the number together: 3.14 and the Arabic decimal separator
    let p = page_of(&format!("{MAFKURA} 3.14 {GOOD}"));
    check!(find_at(&ink_cols(&p, 0, margin() + 260), &profile("3.14")).is_some());
}

/// A Pashto sentence quoted in an English line keeps its own end punctuation: the Arabic question mark (a
/// right-to-left letter in Unicode) and a full stop before the closing guillemet or bracket are drawn at the
/// Pashto run's left end, as in the same text alone, not after it on the right. Without a closer, a full stop
/// after a Pashto word at the end of an English sentence stays on the right.
fn quoted_pashto_keeps_its_punctuation() {
    let head = profile("mmmm \u{ab}");
    for (end, close) in [("\u{61f}", "\u{bb}"), (".", "\u{bb}"), (".", ")")] {
        let quoted = format!("{MAFKURA} {GOOD}{end}");
        let alone = profile(&quoted);
        let md = format!("mmmm \u{ab}{quoted}{close}, wwww");
        let p = page_of(&md);
        check!(!has_missing_box(&p));
        let cols = ink_cols(&p, 0, margin() + 260);
        let line = &cols[cols.iter().position(|&b| b).unwrap()..=cols.iter().rposition(|&b| b).unwrap()];
        check!(find_from(line, &alone, head.len().saturating_sub(4)).is_some());
        check!(layout_text(&parse_light_markdown(&md), W, DPI) == vec![md.clone()]);
    }
    // an English sentence ending in a Pashto word: the word, then the full stop on its right
    let line = profile(&format!("The word {MAFKURA}."));
    let tail = [profile(MAFKURA), profile(".")];
    check!(line.ends_with(&tail[1]) && find_at(&line, &tail[0]).is_some_and(|i| i + tail[0].len() < line.len()));
}

/// Pashto words, joined into a long paragraph.
fn long_pashto() -> String {
    let words = [SENTENCE, MAFKURA, GOOD, "\u{6a9}\u{62a}\u{627}\u{628} \u{62f}\u{6d0}", "\u{685}\u{648}\u{6a9}\u{6d0} \u{6cc}\u{6d0}"];
    let mut s = String::new();
    let mut i = 0;
    while s.chars().count() < 3000 {
        s.push_str(words[i % words.len()]);
        s.push(' ');
        i += 1;
    }
    s
}

fn long_rtl_paragraph_wraps() {
    let text = long_pashto();
    let blocks = parse_light_markdown(&text);
    let pages = typeset_pages(&blocks, W, H, DPI);
    check!(pages.len() >= 2);
    let m = margin();
    for p in &pages {
        check!(p.len() == (W * H) as usize);
        check!(margins_white(p));
        check!(!has_missing_box(p));
    }
    // lines break only at spaces: the words, joined again, are the text's words, and no line is empty
    let lines = layout_text(&blocks, W, DPI);
    check!(lines.len() > 20 && lines.iter().all(|l| !l.is_empty() && !l.starts_with(' ') && !l.ends_with(' ')));
    let joined: Vec<&str> = lines.iter().flat_map(|l| l.split(' ')).collect();
    check!(joined == text.split_whitespace().collect::<Vec<_>>());
    // no line is wider than the text area: a line wider than it would be cut at the margin, with ink
    // on the column against it
    for p in &pages {
        for y in m..H - m {
            check!(p[(y * W + m) as usize] == 255);
        }
        // and every page's text starts at the top of its column, right-aligned
        let c = ink_cols(p, m, m + 200);
        check!(c.iter().rposition(|&b| b).unwrap() as i32 >= W - m - 20);
    }
    // a heading near the end keeps company with the line under it, in a long RTL page too
    let lp = typeset_pages(&parse_light_markdown(&format!("{text}\n\n# {SENTENCE}\n\n{SENTENCE}")), W, H, DPI);
    check!(lp.len() >= 2);
}

fn odd_input_never_panics() {
    let mut inputs: Vec<String> = vec![
        "\u{64e}".into(),
        "\u{200d}".into(),
        "\u{200c}\u{200c}\u{200d}".into(),
        "\u{628}\u{200c}\u{628}\u{200d}\u{628}".into(),
        "(((".into(),
        ")))".into(),
        "( \u{628} (".into(),
        "[\u{628}".into(),
        "\u{628})".into(),
        "".into(),
        " ".into(),
        "\u{64e}\u{64b}\u{650}".into(),
        "\u{200f}\u{200e}\u{61c}".into(),
        "\u{628}\u{301}\u{628}".into(),
        "\u{6f2}\u{6f0}.\u{6f2}\u{66b}\u{6f6},".into(),
        "...".into(),
        "\u{fe70}\u{fdf2}\u{fb50}\u{fefb}".into(),
        "**\u{628}** ** \u{628}**".into(),
        "- \u{628}\n1. \u{628}\n# \u{628}\n---\n\u{628}".into(),
        "\u{1f600}\u{628}\u{4e2d}a".into(),
    ];
    // alternating scripts, one character each way
    inputs.push((0..400).map(|i| if i % 2 == 0 { 'a' } else { '\u{628}' }).collect());
    inputs.push((0..400).map(|i| if i % 2 == 0 { '(' } else { '\u{628}' }).collect());
    inputs.push((0..300).map(|i| ['a', ' ', '\u{628}', ')', '2', '\u{6f2}'][i % 6]).collect());
    // one word far wider than the line, in each script
    inputs.push("\u{628}".repeat(900));
    inputs.push("\u{200d}".repeat(900));
    inputs.push(format!("{}{}", "a".repeat(100), "\u{628}".repeat(900)));
    inputs.push("(".repeat(900));
    inputs.push("\u{6f2}".repeat(900));
    for t in &inputs {
        for md in [t.clone(), format!("# {t}"), format!("- {t}"), format!("1. {t}"), format!("**{t}**"), format!("a **b {t}** c {t}")] {
            let blocks = parse_light_markdown(&md);
            let lines = layout_text(&blocks, W, DPI);
            check!(lines.len() < 400);
            let pages = typeset_pages(&blocks, W, H, DPI);
            check!(!pages.is_empty() && pages.iter().all(|p| p.len() == (W * H) as usize) && margins_white(&pages[0]));
        }
    }
    // a tiny page and a block of every kind
    let b = [Block::Heading("\u{628}".into()), Block::Para(MAFKURA.into()), Block::Searched(vec![MAFKURA.into()]), Block::Sources(vec![(1, MAFKURA.into(), "https://example.org/".into())])];
    check!(!typeset_pages(&b, 200, 300, DPI).is_empty());
    check!(!typeset_pages(&b, 1, 1, DPI).is_empty());
    // a very wide word is broken and drawn, not lost, not past the margin
    let p = page_of(&"\u{628}".repeat(900));
    check!(margins_white(&p) && p.iter().any(|v| *v < 100));
}

/// An Arabic-script line is taller than a Latin one (the Naskh face's line box).
fn arabic_lines_are_taller() {
    let latin = layout_pitch("one two three");
    let ar = layout_pitch(SENTENCE);
    check!(ar > latin);
}

/// The row where the second paragraph's ink starts when the first is one line of `text`.
fn layout_pitch(text: &str) -> i32 {
    let p = page_of(&format!("{text}\n\nSecond paragraph."));
    let m = margin();
    // the second paragraph is the last inked row band in the top half (the footer is far below)
    let mut last_start = 0;
    let mut in_band = false;
    for y in m..H / 2 {
        let inked = (m..W - m).any(|x| p[(y * W + x) as usize] < 128);
        if inked && !in_band {
            last_start = y;
        }
        in_band = inked;
    }
    last_start - m
}

#[test]
fn test_ask_answers() {
    run!(md_blocks);
    run!(display_math_blocks);
    run!(inline_math_survives_parse);
    run!(escaped_brackets_mid_line_are_text);
    run!(strip_undrawable_keeps_latex);
    run!(inline_math_is_one_unit);
    run!(thermo_answer_fits);
    run!(tall_inline_grows_line);
    run!(long_inline_breaks_at_rel);
    run!(display_too_wide_splits_then_shrinks);
    run!(math_in_bold_and_heading);
    run!(rtl_paragraph_math_ltr);
    run!(strip_undrawable_cases);
    run!(key_letters_have_glyphs);
    run!(typeset_one_page);
    run!(typeset_long_and_unbreakable);
    run!(bold_then_punctuation_has_no_gap);
    run!(sources_domain_lines);
    run!(latin_pages_unchanged);
    run!(missing_box_template_is_found);
    run!(rtl_paragraph_right_aligned);
    run!(mixed_line_order);
    run!(punctuation_and_digits_in_rtl);
    run!(quoted_pashto_keeps_its_punctuation);
    run!(long_rtl_paragraph_wraps);
    run!(odd_input_never_panics);
    run!(arabic_lines_are_taller);
    run!(png_roundtrip);
    run!(state_roundtrip);
    run!(stats_roundtrip);
    run!(new_marks_by_fingerprint);
    run!(nothing_found_still_recorded);
    run!(fingerprint_follows_ink);
    run!(quote_roundtrip);
    run!(answered_stroke_rule);
    run!(items_out_of_range_are_clamped);
    run!(badge_stays_on_page);
    if let Ok(dir) = std::env::var("ASK_SAMPLE_DIR") {
        write_sample(&dir);
    }
    done();
}

/// With ASK_SAMPLE_DIR set, writes the sample pages there for a look (never part of the checks).
fn write_sample(dir: &str) {
    let md = "# Why the margin note matters\n\nThe mark on this page points at the **second** sentence. It says the author \
        changes tack there: until that point the argument is historical, and after it the argument is about method, which \
        is why your underline sits on that exact word.\n\n- Read the paragraph twice, once for the claim.\n- Then once for \
        the **evidence** it offers.\n1. State the claim in your own words.\n2. Find the sentence it rests on.\n---\nA long link: \
        https://example.org/path/to/a/very/long/address/that/has/no/spaces/at/all/and/keeps/going/and/going/until/it/must/be/broken.\n\n\
        Text from other scripts: \u{627}\u{631}\u{62f}\u{648} and \u{4e2d}\u{6587}.";
    let mut b = parse_light_markdown(md);
    b.push(Block::Searched(vec!["author changes tack".into(), "argument method history".into()]));
    b.push(Block::Sources(vec![
        (1, "A Study of Method".into(), "https://www.example.org/study".into()),
        (2, "bbc.co.uk".into(), "https://vertexaisearch.cloud.google.com/grounding-api-redirect/abc".into()),
    ]));
    let pages = typeset_pages(&b, W, H, DPI);
    let _ = std::fs::create_dir_all(dir);
    std::fs::write(format!("{dir}/ask_answer_sample.png"), encode_png_gray(&pages[0], W, H)).unwrap();
    // a mixed Pashto/English answer as the Pashto tutor writes it, Pashto in its own script
    let pashto = format!(
        "# 1. What does '{MAFKURA}' (mafk\u{16b}ra) mean?\n\n# {SENTENCE}\n\n**Meaning:** idea, thought. The word {MAFKURA} (mafk\u{16b}ra) is a feminine noun; the plural is mafk\u{16b}re.\n\n\
        {SENTENCE} {MAFKURA} (PDF) {GOOD} 2026\u{60c} \u{6f2}\u{6f0}\u{6f2}\u{6f6} {SENTENCE}\u{61f}\n\n{}\n\n\
        Example: {SENTENCE} means 'this is a good story'. The key letters: \u{101} \u{113} \u{12b} \u{14d} \u{16b} \u{259}; \u{1e6d} \u{1e0d} \u{159} \u{1e47}.\n\n\
        1. Corrections: you wrote \u{62a} where \u{679} is needed ({MAFKURA}).\n2. Standard version: {SENTENCE}\n- {MAFKURA} (idea)\n\n\
        In the phrase \u{ab}\u{685}\u{647} \u{645}\u{637}\u{644}\u{628} \u{62f}\u{6cc}\u{61f}\u{bb}, the question word comes first.\n\n\
        \u{ab}\u{647}\u{631} \u{685}\u{648}\u{6a9} \u{62e}\u{67e}\u{644}\u{647} {MAFKURA} \u{644}\u{631}\u{64a}.\u{bb} (har ts\u{14d}k khp\u{259}la mafk\u{16b}ra lar\u{12b}.) \"Everyone has their own ideology / viewpoint\".",
        [SENTENCE; 8].join(" ")
    );
    let mut pb = parse_light_markdown(&strip_undrawable(&pashto));
    pb.push(Block::Searched(vec![MAFKURA.into(), "pashto word for idea".into()]));
    pb.push(Block::Sources(vec![(1, format!("Pashto {MAFKURA} dictionary"), "https://example.org/dict".into()), (2, MAFKURA.into(), "https://example.org/x".into())]));
    let pp = typeset_pages(&pb, W, H, DPI);
    std::fs::write(format!("{dir}/ask_pashto_sample.png"), encode_png_gray(&pp[0], W, H)).unwrap();
    if let Some(p2) = pp.get(1) {
        std::fs::write(format!("{dir}/ask_pashto_sample2.png"), encode_png_gray(p2, W, H)).unwrap();
    }
    let mut long = String::new();
    for i in 0..400 {
        long.push_str(&format!("Sentence {i} of the long answer with a **bold** word. "));
        if i % 6 == 5 {
            long.push_str("\n\n");
        }
    }
    let lp = typeset_pages(&parse_light_markdown(&format!("# Long\n\n{long}")), W, H, DPI);
    std::fs::write(format!("{dir}/ask_answer_sample_last.png"), encode_png_gray(lp.last().unwrap(), W, H)).unwrap();
}

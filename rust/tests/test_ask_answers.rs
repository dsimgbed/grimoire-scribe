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

/// Arabic-script characters and stray combining marks never reach the page (R21): live strings from the
/// first Pashto tutor run.
fn strip_undrawable_cases() {
    // the live strings: Arabic script beside its transliteration, empty quotes left behind, x + caron -> ĥ
    check!(strip_undrawable("'\u{6cc}\u{648} \u{685}\u{648} \u{62e}\u{628}\u{631}\u{6d0}' (yaw tso x\u{30c}ab\u{259}re)") == "(yaw tso \u{125}ab\u{259}re)");
    check!(strip_undrawable("'\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}' (mafk\u{16b}ra)") == "(mafk\u{16b}ra)");
    check!(strip_undrawable("1. What does '\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}' (mafk\u{16b}ra) mean?") == "1. What does (mafk\u{16b}ra) mean?");
    // every empty-pair shape, with or without spaces, and bold left empty
    check!(strip_undrawable("a \u{627} '' b") == "a b");
    check!(strip_undrawable("a \u{201c}\u{627}\u{201d} b \u{2018}\u{628}\u{2019} c \u{ab}\u{627}\u{bb} d") == "a b c d");
    check!(strip_undrawable("see (\u{627}) and [ \u{627} ] and {\u{627}}.") == "see and and.");
    check!(strip_undrawable("word **\u{627}\u{628}** more") == "word more");
    check!(strip_undrawable("\"\u{627}\u{60c}\" end") == "end");
    // a pair that still holds text stays, with its spaces trimmed
    check!(strip_undrawable("the word '\u{627} water' here") == "the word 'water' here");
    check!(strip_undrawable("(\u{627} maf\u{16b}) x") == "(maf\u{16b}) x");
    check!(strip_undrawable("water \u{627}, rain") == "water, rain");
    // a line made only of Arabic script is empty; Markdown line structure and indents stay
    check!(strip_undrawable("\u{627}\u{628}\u{62a}") == "");
    check!(strip_undrawable("- one '\u{627}' two\n  more  here \u{628}\n\nlast") == "- one two\n  more here\n\nlast");
    // every Arabic block is removed: Arabic, Supplement, Extended-A, Presentation Forms A and B
    check!(strip_undrawable("a\u{600}\u{6ff}\u{750}\u{77f}\u{8a0}\u{8ff}\u{fb50}\u{fdff}\u{fe70}\u{feff}b") == "ab");
    // Latin text, other scripts and a mixed English sentence are untouched (even doubled spaces and empty
    // quotes when nothing was removed on the line)
    for t in ["Plain English, with 'quotes' and (brackets).", "It's a dog's life: \"fine\".", "x  y ''", "\u{4e2d}\u{6587} and \u{3b1}\u{3b2}", "\u{101}\u{113}\u{12b}\u{14d}\u{16b} \u{259} \u{1e6d} \u{1e0d} \u{159} \u{1e47} \u{125} \u{1f5}", "ts dz", ""] {
        check!(strip_undrawable(t) == t);
    }
    check!(strip_undrawable("He said \"hi\" to \u{627} Ali (age 5).") == "He said \"hi\" to Ali (age 5).");
    // combining marks: composed where a letter exists, removed where not
    check!(strip_undrawable("a\u{304}e\u{304}i\u{304}o\u{304}u\u{304} t\u{323}d\u{323}r\u{323}n\u{323} g\u{301} x\u{308}") == "\u{101}\u{113}\u{12b}\u{14d}\u{16b} \u{1e6d}\u{1e0d}\u{159}\u{1e47} \u{1f5} \u{125}");
    // the ṛ and ẍ the fonts lack (precomposed, or as the old key's x + caron) become ř and ĥ
    check!(strip_undrawable("\u{1e5b}\u{1e5a} \u{1e8d}\u{1e8c} x\u{30c}X\u{30c}") == "\u{159}\u{158} \u{125}\u{124} \u{125}\u{124}");
    check!(strip_undrawable("A\u{304} T\u{323}") == "\u{100} \u{1e6c}");
    check!(strip_undrawable("k\u{30c}ar z\u{301} \u{301}") == "kar z");
    check!(!strip_undrawable("q\u{30c} \u{300}\u{36f}").chars().any(|c| ('\u{300}'..='\u{36F}').contains(&c)));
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
    // page 1 matches, 2 changed, 3 never seen, 50 is an answer page
    check!(pages_with_new_marks(&a, &pages) == vec![2, 3]);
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

#[test]
fn test_ask_answers() {
    run!(md_blocks);
    run!(strip_undrawable_cases);
    run!(key_letters_have_glyphs);
    run!(typeset_one_page);
    run!(typeset_long_and_unbreakable);
    run!(bold_then_punctuation_has_no_gap);
    run!(sources_domain_lines);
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
    // a mixed Pashto/English answer as the Pashto tutor writes it, after the job strips what cannot be drawn
    let pashto = "# 1. What does '\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}' (mafk\u{16b}ra) mean?\n\n**Meaning:** idea, thought. \
        'mafk\u{16b}ra' is a feminine noun; the plural is mafk\u{16b}re.\n\nExample: '\u{6cc}\u{648} \u{685}\u{648} \u{62e}\u{628}\u{631}\u{6d0}' (yaw tso x\u{30c}ab\u{259}re) means 'a few words'.\n\n\
        Key letters: \u{101} \u{113} \u{12b} \u{14d} \u{16b} \u{259}; \u{1e6d} \u{1e0d} \u{1e5b} \u{1e47}; ts dz; \u{685} = x\u{30c} \u{6d6} = \u{1f5}.\n\n\
        1. Corrections: you wrote '\u{62a}' where '\u{679}' is needed.\n2. Standard version: ' ' (\u{1e6d}ol).";
    let pb = parse_light_markdown(&strip_undrawable(pashto));
    std::fs::write(format!("{dir}/ask_answer_sample_pashto.png"), encode_png_gray(&typeset_pages(&pb, W, H, DPI)[0], W, H)).unwrap();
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

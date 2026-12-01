//! Ask (Gemini from the Kindle): typesetting an answer into page pictures, ai_answers.rs.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::bgimage::*;
use grimoire::font::font_init;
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
    let m = mm_to_px(14.0, DPI) as i32;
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
    let m = mm_to_px(14.0, DPI) as i32;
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
        let m = mm_to_px(14.0, DPI) as i32;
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

#[test]
fn test_ask_answers() {
    run!(md_blocks);
    run!(typeset_one_page);
    run!(typeset_long_and_unbreakable);
    run!(bold_then_punctuation_has_no_gap);
    run!(sources_domain_lines);
    run!(png_roundtrip);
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

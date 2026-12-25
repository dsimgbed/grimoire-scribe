// test_anki_info.rs: an Anki note's info fields assembled into one HTML document and laid out as pages
// (fork: Anki; anki_info.rs and anki_card::card_page). Footnote mark stripping, single vs multi-field
// headings and escaping, sheet title, card_render == card_layout + card_page, multi-page ~20 KB info
// document with missing image placeholder, and Pashto (Arabic-script) rendering.
use grimoire::anki_card::{card_layout, card_page, card_render};
use grimoire::anki_info::{info_html, info_title, strip_footnote_marks, InfoSheet, IsResult};
use grimoire::epublayout::{Laid, Op};
use grimoire::picwork::PicPool;
use std::path::Path;

fn media() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/anki/media"))
}

fn pool() -> PicPool {
    PicPool::worker_only()
}

fn darkest(gray: &[u8]) -> u8 {
    gray.iter().copied().min().unwrap_or(255)
}

fn ops(l: &Laid) -> impl Iterator<Item = &Op> {
    l.pages.iter().flatten()
}

#[test]
fn footnote_marks_go() {
    assert_eq!(
        strip_footnote_marks("a<sup>[1]</sup> b<sup><a href=#x>[2]</a>[3]</sup> c<sup>2</sup>"),
        "a b c<sup>2</sup>"
    );
    assert_eq!(strip_footnote_marks("x<sup>[12][13]</sup>y"), "xy");
    assert_eq!(strip_footnote_marks("x<sup> [1] </sup>y"), "xy");
    assert_eq!(strip_footnote_marks("x<SUP class=\"fn\">[4]</SUP>y"), "xy");
    assert_eq!(strip_footnote_marks("x<sup title=\"a>b\">[7]</sup>y"), "xy");
    // [ 3 ] has spaces inside the brackets, so it is kept.
    assert_eq!(strip_footnote_marks("x<sup>[ 3 ]</sup>y"), "x<sup>[ 3 ]</sup>y");
    assert_eq!(strip_footnote_marks("x<sup>[]</sup>y"), "x<sup>[]</sup>y");
    assert_eq!(strip_footnote_marks("x<sup>[a]</sup>y"), "x<sup>[a]</sup>y");
    assert_eq!(strip_footnote_marks("x<sup></sup>y"), "x<sup></sup>y");
    assert_eq!(strip_footnote_marks("x<super>[1]</super>y"), "x<super>[1]</super>y");
    assert_eq!(strip_footnote_marks("x<sup/>[1]</sup>y"), "x<sup/>[1]</sup>y");
    assert_eq!(strip_footnote_marks("x<sup>[1]"), "x<sup>[1]");
}

#[test]
fn one_field_has_no_heading() {
    let fields = vec![(
        "Background Info".to_string(),
        "<p>Some notes<sup>[1]</sup> and x<sup>2</sup>.</p>".to_string(),
    )];
    let html = info_html(&fields);
    assert_eq!(html, "<p>Some notes and x<sup>2</sup>.</p>");
    assert!(!html.contains("<h2>"));
    assert!(!html.contains("Background Info"));
    assert_eq!(info_html(&[]), "");
}

#[test]
fn several_fields_have_headings() {
    let fields = vec![
        ("A < B & C > \"D\"".to_string(), "<p>First<sup>[1]</sup></p>".to_string()),
        ("Notes".to_string(), "<p>Second<sup>2</sup></p>".to_string()),
    ];
    let html = info_html(&fields);
    assert_eq!(
        html,
        "<h2>A &lt; B &amp; C &gt; &quot;D&quot;</h2><p>First</p><h2>Notes</h2><p>Second<sup>2</sup></p>"
    );
}

#[test]
fn title_is_the_field_or_card_info() {
    let one = vec![("Background Info".to_string(), "<p>Body</p>".to_string())];
    assert_eq!(info_title(&one), "Background Info");

    let none: Vec<(String, String)> = Vec::new();
    assert_eq!(info_title(&none), "Card info");

    let two = vec![
        ("Background Info".to_string(), "<p>One</p>".to_string()),
        ("Grammar".to_string(), "<p>Two</p>".to_string()),
    ];
    assert_eq!(info_title(&two), "Card info");
}

#[test]
fn card_render_is_card_layout_plus_card_page() {
    let mut p = pool();
    let sentence = "The quick brown fox jumps over the lazy dog and then does it again, and again. ";
    let html: String = (0..60)
        .map(|i| format!("<p>Paragraph {i}: {}</p>", sentence.repeat(4)))
        .collect();
    let l = card_layout(&html, media(), 900, 600, &mut p);
    assert!(l.laid.pages.len() >= 3, "expected at least 3 pages, got {}", l.laid.pages.len());

    let from_page = card_page(&l, 2);
    let from_render = card_render(&html, media(), 900, 600, 2, &mut p);
    assert_eq!((from_render.w, from_render.h, from_render.pages), (from_page.w, from_page.h, from_page.pages));
    assert_eq!(from_render.gray, from_page.gray);
    assert_ne!(card_page(&l, 0).gray, from_page.gray, "page 2 differs from page 0");

    // Past the end clamps to the last page.
    assert_eq!(card_page(&l, 9999).gray, card_page(&l, from_page.pages - 1).gray);
}

#[test]
fn long_info_pages_through() {
    let block = concat!(
        "<h3>Section Overview<sup>[1]</sup></h3>",
        "<p>This note explains usage, etymology, and related forms in enough detail to span several paragraphs across multiple pages on an e-ink reader screen.<sup><a href=\"#r1\">[2]</a>[3]</sup></p>",
        "<ul>",
        "<li>Primary meaning in formal prose and everyday conversation.</li>",
        "<li>Secondary meaning in compound expressions and idiomatic phrases.</li>",
        "<li>Common pitfall when translating directly into another language.</li>",
        "</ul>",
        "<table><tbody>",
        "<tr><td>Form</td><td>Singular</td><td>Plural</td></tr>",
        "<tr><td>Direct</td><td>example-a</td><td>examples-a</td></tr>",
        "<tr><td>Oblique</td><td>example-b</td><td>examples-b</td></tr>",
        "</tbody></table>",
    );
    let mut body = String::from("<img src=\"nothere.png\">");
    while body.len() < 20_000 {
        body.push_str(block);
    }
    let fields = vec![("Background Info".to_string(), body)];
    let html = info_html(&fields);
    assert!(html.len() >= 18_000, "info html len {}", html.len());
    assert!(!html.contains("[1]") && !html.contains("[2]"), "footnotes stripped");

    let mut p = pool();
    let l = card_layout(&html, media(), 1700, 2200, &mut p);
    assert!(l.laid.pages.len() >= 3, "expected >= 3 pages at 1700x2200, got {}", l.laid.pages.len());
    assert!(l.images.is_empty(), "missing image was not loaded");
    assert!(
        l.laid.text.iter().any(|t| t.contains("[picture]")),
        "missing image becomes [picture] placeholder"
    );

    for page in 0..l.laid.pages.len() {
        let pic = card_page(&l, page);
        assert_eq!((pic.w, pic.h), (1700, 2200));
        assert_eq!(pic.pages, l.laid.pages.len());
        assert_eq!(pic.gray.len(), 1700 * 2200);
        assert!(darkest(&pic.gray) < 100, "page {page} draws dark pixels");
    }
}

#[test]
fn pashto_info_draws() {
    let fields = vec![(
        "پښتو".to_string(),
        "<p>شتمنه — آمیر یا مالدار<sup>[1]</sup></p><p>لومړی او دویم حالت</p>".to_string(),
    )];
    let html = info_html(&fields);
    let mut p = pool();
    let l = card_layout(&html, media(), 1200, 1500, &mut p);
    assert!(ops(&l.laid).any(|o| matches!(o, Op::Arabic { .. })), "Arabic-script words are shaped");

    let c = card_page(&l, 0);
    assert_eq!((c.w, c.h), (1200, 1500));
    let top_band = &c.gray[..(400 * c.w as usize).min(c.gray.len())];
    assert!(darkest(top_band) < 60, "Pashto text draws dark pixels in top text band");
}

#[test]
fn info_sheet_turn_redraws_only_on_poll() {
    let para = "<p>The quick brown fox jumps over the lazy dog and explains grammar in detail.</p>";
    let fields = vec![("Background Info".to_string(), para.repeat(40))];
    let mut sheet = InfoSheet::default();
    let area = grimoire::prelude::Rect { x: 0, y: 0, w: 900, h: 700 };
    sheet.open(area, 300.0, fields, media().to_path_buf());

    let t0 = std::time::Instant::now();
    let mut got_initial = false;
    while t0.elapsed().as_secs() < 10 {
        if sheet.poll() == IsResult::Changed {
            got_initial = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(got_initial, "initial page did not arrive");
    let pages: usize = sheet.probe("pages").unwrap().parse().unwrap();
    assert!(pages >= 2, "expected >= 2 pages, got {pages}");
    assert_eq!(sheet.probe("page").as_deref(), Some("1"));
    assert_eq!(sheet.probe("ready").as_deref(), Some("1"));

    // Turning updates the requested page immediately without a full-sheet redraw.
    assert_eq!(sheet.turn(1), IsResult::None, "turn should not trigger a full-sheet redraw");
    assert_eq!(sheet.probe("page").as_deref(), Some("2"));
    assert_eq!(sheet.probe("ready").as_deref(), Some("0"));

    // One full-sheet redraw happens when poll stores the rendered page.
    let t1 = std::time::Instant::now();
    let mut got_next = false;
    while t1.elapsed().as_secs() < 10 {
        if sheet.poll() == IsResult::Changed {
            got_next = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(got_next, "page 2 did not arrive");
    assert_eq!(sheet.probe("page").as_deref(), Some("2"));
    assert_eq!(sheet.probe("ready").as_deref(), Some("1"));
    assert_eq!(sheet.poll(), IsResult::None);
    sheet.close();
}

// test_anki_card.rs: an Anki card's HTML drawn as gray pixels for the review screen (fork: Anki;
// anki_card.rs). Text, Pashto (Arabic-script) runs, a table, the answer rule, a cloze span, a picture
// through a real picture worker (a fresh exec of the headless runner, GRIMOIRE_WORK_EXE, as in the
// app), a media name that leaves the media folder, a card too long for one page, and the paper
// registry the card is painted from under the owner's ink.
#![cfg(feature = "sim")]
use grimoire::anki_card::*;
use grimoire::epublayout::Op;
use grimoire::font::FontFace;
use grimoire::picwork::PicPool;
use grimoire::prelude::*;
use std::path::Path;
use std::time::Instant;

fn media() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/anki/media"))
}

/// A pool whose pictures only a real worker decodes: the headless runner is the worker's exe.
fn pool() -> PicPool {
    for h in ["GRIMOIRE_PIC_TEST_CRASH", "GRIMOIRE_PIC_TEST_HANG", "GRIMOIRE_PIC_TEST_TRAP", "GRIMOIRE_PIC_WATCHDOG_MS", "GRIMOIRE_WORK_FAIL_STEP", "GRIMOIRE_SANDBOX"] {
        std::env::remove_var(h);
    }
    std::env::set_var("GRIMOIRE_WORK_EXE", env!("CARGO_BIN_EXE_grimoire-headless"));
    PicPool::worker_only()
}

const PASHTO_TABLE: &str = r#"شتمنه<br><hr id=answer><div>آمیر یا مالدار<br><table border="1" style="border-collapse: collapse; width: 100%;"><colgroup><col style="width: 33.29%;"><col style="width: 33.29%;"><col style="width: 33.29%;"></colgroup><tbody><tr><td>&nbsp;</td><td>مزکر</td><td>مونس</td></tr><tr><td>ساده</td><td>شتمن</td><td>شتمنه</td></tr><tr><td>لومړی</td><td>شتمن</td><td>شتمنې</td></tr><tr><td>دویم</td><td colspan="2" style="text-align: center;">شتمنو</td></tr></tbody></table></div>"#;

fn darkest(gray: &[u8]) -> u8 {
    gray.iter().copied().min().unwrap_or(255)
}

fn ops(l: &grimoire::epublayout::Laid) -> impl Iterator<Item = &Op> {
    l.pages.iter().flatten()
}

#[test]
fn text_card_draws_dark_pixels() {
    let mut p = pool();
    let c = card_render("How does nervous trarnsmission carry the sense of intensity?<hr id=answer>The nervous system can convey intensity by<br>a. The frequency of neuron firing.<br>b. The number of neurons firing.", media(), 1200, 1500, 0, &mut p);
    assert_eq!((c.w, c.h), (1200, 1500));
    assert_eq!(c.gray.len(), 1200 * 1500);
    assert!(darkest(&c.gray) < 60, "text is drawn dark");
    assert!(c.gray.iter().filter(|&&v| v == 255).count() > c.gray.len() / 2, "mostly paper");
    assert_eq!(c.pages, 1);
}

#[test]
fn no_page_number_footer() {
    // the card area has no footer: the bottom strip of a short card is clean paper
    let mut p = pool();
    let c = card_render("<p>one line</p>", media(), 1200, 1500, 0, &mut p);
    let strip = &c.gray[(1500 - 150) * 1200..];
    assert!(strip.iter().all(|&v| v == 255), "no footer on a card");
}

#[test]
fn card_area_text_is_page_size() {
    // the card area is about 40% of the Scribe's 2480 px page: its text must be the size a full page's is (3.3 mm at
    // 300 dpi, about 39 px), not shrunk with the area's height
    let mut p = pool();
    let l = card_layout("<p>Hello card</p>", media(), 1860, 990, &mut p);
    let px = ops(&l.laid).find_map(|o| match o { Op::Text { px, .. } => Some(*px), _ => None }).expect("a text run");
    assert!(px >= 35.0, "card body text is {px} px at a 1860x990 area");
}

#[test]
fn pashto_card_uses_arabic_ops() {
    let mut p = pool();
    let l = card_layout("شتمنه<br>", media(), 1200, 1500, &mut p);
    assert!(ops(&l.laid).any(|o| matches!(o, Op::Arabic { .. })), "Arabic-script words are shaped");
}

#[test]
fn table_rows_lay_out() {
    let mut p = pool();
    let l = card_layout(PASHTO_TABLE, media(), 1200, 1500, &mut p);
    let lines = ops(&l.laid).filter(|o| matches!(o, Op::Arabic { text, .. } if text.contains("شتمن"))).count();
    assert!(lines >= 3, "the declension rows lay out, got {lines}");
    let c = card_render(PASHTO_TABLE, media(), 1200, 1500, 0, &mut p);
    assert!(darkest(&c.gray) < 60);
}

#[test]
fn hr_answer_rule_draws() {
    let mut p = pool();
    let l = card_layout("front<hr id=answer>back", media(), 1200, 1500, &mut p);
    assert!(ops(&l.laid).any(|o| matches!(o, Op::Rule { .. })));
}

#[test]
fn cloze_span_is_bold() {
    let mut p = pool();
    for html in ["a <span class=cloze>[...]</span> b", "a <span class=\"cloze\">[...]</span> b"] {
        let l = card_layout(html, media(), 1200, 1500, &mut p);
        assert!(ops(&l.laid).any(|o| matches!(o, Op::Text { face: FontFace::Bold, text, .. } if text.contains("[...]"))), "{html}");
        assert!(!ops(&l.laid).any(|o| matches!(o, Op::Text { face: FontFace::Bold, text, .. } if text == "a" || text == "b")), "only the span is bold");
    }
}

#[test]
fn picture_is_drawn() {
    // a PNG and a JPEG from the media folder, through the real worker
    for name in ["pic.png", "pic.jpg"] {
        let mut p = pool();
        let html = format!("<p>before</p><img src=\"{name}\"><p>after</p>");
        let l = card_layout(&html, media(), 1200, 1500, &mut p);
        let r = ops(&l.laid).find_map(|o| if let Op::Image { x, y, w, h, .. } = o { Some((*x, *y, *w, *h)) } else { None });
        let (x, y, w, h) = r.unwrap_or_else(|| panic!("{name}: the picture is laid out as an image"));
        let c = card_render(&html, media(), 1200, 1500, 0, &mut p);
        let mut dark = 0;
        for yy in y..y + h {
            for xx in x..x + w {
                if c.gray[(yy * c.w + xx) as usize] < 200 {
                    dark += 1;
                }
            }
        }
        assert!(dark > (w * h) as usize / 20, "{name}: the picture's rect has ink, {dark} of {}", w * h);
    }
}

#[test]
fn media_name_with_slash_is_ignored() {
    let mut p = pool();
    for src in ["../x.png", "sub/pic.png", "..%2Fpic.png", "/etc/passwd", "..", "a\\b.png"] {
        let html = format!("<p>t</p><img src=\"{src}\">");
        let l = card_layout(&html, media(), 1200, 1500, &mut p);
        assert!(!ops(&l.laid).any(|o| matches!(o, Op::Image { .. })), "{src}: no picture");
        assert!(l.images.is_empty(), "{src}: nothing was read");
        assert!(l.laid.text.iter().any(|t| t.contains("[picture]")), "{src}: a [picture] box stands in, text layer {:?}", l.laid.text);
    }
    // a missing file is a box too
    let l = card_layout("<img src=\"nope.png\">", media(), 1200, 1500, &mut p);
    assert!(l.laid.text.iter().any(|t| t.contains("[picture]")));
}

#[test]
fn media_names() {
    assert!(media_name_ok("pic.png"));
    assert!(media_name_ok("paste-0123abc.jpg"));
    assert!(media_name_ok("a b ü.png"));
    assert!(!media_name_ok(""));
    assert!(!media_name_ok("."));
    assert!(!media_name_ok(".."));
    assert!(!media_name_ok("a/b"));
    assert!(!media_name_ok("a\\b"));
    assert!(!media_name_ok("a\0b"));
    assert!(media_name_ok(&"a".repeat(255)));
    assert!(!media_name_ok(&"a".repeat(256)));
}

#[test]
fn at_most_eight_pictures_are_decoded() {
    let mut p = pool();
    let html = "<img src=\"pic.png\">".repeat(CARD_IMAGES_MAX + 3);
    let l = card_layout(&html, media(), 1200, 1500, &mut p);
    assert_eq!(l.images.len(), 1, "the same file is one entry");
    let drawn = ops(&l.laid).filter(|o| matches!(o, Op::Image { .. })).count();
    assert_eq!(drawn, CARD_IMAGES_MAX);
}

#[test]
fn oversized_html_is_cut() {
    let mut p = pool();
    let html = "<p>a</p>".repeat((1 << 20) / 8);
    let t = Instant::now();
    let c = card_render(&html, media(), 1200, 1500, 0, &mut p);
    assert!(t.elapsed().as_secs_f32() < 2.0, "took {:?}", t.elapsed());
    assert!(c.pages >= 1);
    assert_eq!(c.gray.len(), (c.w * c.h) as usize);
}

#[test]
fn long_card_pages() {
    let mut p = pool();
    let sentence = "The quick brown fox jumps over the lazy dog and then does it again, and again. ";
    let html: String = (0..40).map(|i| format!("<p>Paragraph {i}: {}</p>", sentence.repeat(6))).collect();
    let p0 = card_render(&html, media(), 900, 600, 0, &mut p);
    let p1 = card_render(&html, media(), 900, 600, 1, &mut p);
    assert!(p0.pages > 1, "40 paragraphs do not fit 600 px, got {}", p0.pages);
    assert_eq!(p0.pages, p1.pages);
    assert_ne!(p0.gray, p1.gray, "page 1 differs from page 0");
    // a page past the end is the last page, not a crash
    let far = card_render(&html, media(), 900, 600, 9999, &mut p);
    let last = card_render(&html, media(), 900, 600, p0.pages - 1, &mut p);
    assert_eq!(far.gray, last.gray);
}

#[test]
fn paper_paint_only_for_registered_nb() {
    let mut p = pool();
    let pic = card_render("<p>card</p>", media(), 300, 200, 0, &mut p);
    assert!(darkest(&pic.gray) < 100);
    let (k, other) = (PaperKind(77), PaperKind(78));
    let region = Rect { x: 0, y: 0, w: 400, h: 400 };
    let white = || {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, 400, 400), 0);
        c
    };
    let mut c = white();
    paper_paint(&mut c, "nb1", k, region);
    assert!(c.px.iter().all(|&v| v == 255), "nothing registered: no-op");
    paper_set("nb1", k, Some(pic.clone()));
    paper_paint(&mut c, "nb2", k, region);
    assert!(c.px.iter().all(|&v| v == 255), "another notebook: no-op");
    paper_paint(&mut c, "nb1", other, region);
    assert!(c.px.iter().all(|&v| v == 255), "another paper: no-op");
    paper_paint(&mut c, "nb1", k, region);
    assert!(darkest(&c.px) < 100, "the card is painted");
    assert!(c.px[300 + 250 * 400..].iter().all(|&v| v == 255), "outside the card stays paper");
    // the clip and the region hold
    let mut c = white();
    paper_paint(&mut c, "nb1", k, Rect { x: 0, y: 0, w: 400, h: 0 });
    assert!(c.px.iter().all(|&v| v == 255), "an empty region draws nothing");
    c.clip = Rect { x: 0, y: 0, w: 10, h: 10 };
    paper_paint(&mut c, "nb1", k, region);
    for y in 0..400usize {
        for x in 0..400usize {
            if x >= 10 || y >= 10 {
                assert_eq!(c.px[y * 400 + x], 255, "outside the clip at {x},{y}");
            }
        }
    }
    // a clear for another notebook leaves it; its own clears it
    paper_set("nb2", k, None);
    let mut c = white();
    paper_paint(&mut c, "nb1", k, region);
    assert!(darkest(&c.px) < 100);
    paper_set("nb1", k, None);
    let mut c = white();
    paper_paint(&mut c, "nb1", k, region);
    assert!(c.px.iter().all(|&v| v == 255), "cleared");
}

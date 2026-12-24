// test_anki_tray.rs: the Anki review's Mistakes tray (anki_tray.rs): which cards are kept (highlighter ink on the
// page when the card is answered), the snapshot files under `<store_root>/anki/tray/`, the list that skips damaged
// items, Clear tray, and Save as notebook (one page per card: the card as the page's picture paper, the strokes as
// real strokes). The tray sheet and the answer hook are the zz_anki_tray scenario.
mod testlib;
use grimoire::anki_tray::*;
use grimoire::prelude::*;
use std::path::PathBuf;
use testlib::*;

const DPI: f32 = 300.0;
const W: i32 = 600;
const H: i32 = 800;
/// The card area is the top 40% of the page.
const CH: i32 = 320;

fn fresh_root(tag: &str) -> PathBuf {
    let root = PathBuf::from(tl_tmp()).join(format!("anki-tray-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    root
}

fn stroke(tool: ToolKind, pts: &[(f32, f32)]) -> Stroke {
    let mut tp = ToolParams::default();
    tool_params_default(tool, &mut tp);
    let mut s = *stroke_new(tool, &tp, 7);
    for (i, &(x, y)) in pts.iter().enumerate() {
        stroke_append(&mut s, &PenSample { x, y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 10 }, DPI);
    }
    s
}

fn pen() -> Stroke {
    stroke(TOOL_FINELINER, &[(100.0, 500.0), (200.0, 520.0), (300.0, 540.0)])
}

fn highlight() -> Stroke {
    stroke(TOOL_HIGHLIGHTER, &[(100.0, 100.0), (200.0, 102.0), (300.0, 104.0)])
}

/// An erase stroke that rubs back and forth along the highlighter stroke above.
fn erase_over() -> Stroke {
    stroke(TOOL_ERASER, &[(90.0, 96.0), (320.0, 106.0), (90.0, 104.0), (320.0, 100.0)])
}

/// A wide erase stroke that loops round the highlighter stroke (its box holds it) without passing over it.
fn erase_round() -> Stroke {
    stroke(TOOL_ERASER, &[(20.0, 20.0), (380.0, 20.0), (380.0, 190.0), (20.0, 190.0), (20.0, 20.0)])
}

fn erase_elsewhere() -> Stroke {
    stroke(TOOL_ERASER, &[(100.0, 600.0), (200.0, 610.0)])
}

fn card_px() -> Vec<u8> {
    // a gradient with a dark block, so a page's picture is recognisable and not one flat gray
    let mut px = vec![0u8; (W * CH) as usize];
    for y in 0..CH {
        for x in 0..W {
            px[(y * W + x) as usize] = if (50..150).contains(&x) && (40..80).contains(&y) { 20 } else { 200 + (x % 50) as u8 };
        }
    }
    px
}

fn same_stroke(a: &Stroke, b: &Stroke) -> bool {
    a.tool == b.tool && a.seed == b.seed && a.pts.len() == b.pts.len() && a.pts.iter().zip(b.pts.iter()).all(|(p, q)| p.x == q.x && p.y == q.y && p.t_ms == q.t_ms)
}

fn pen_only_is_not_kept() {
    check!(!wants_snapshot(&[]));
    check!(!wants_snapshot(&[pen()]));
    check!(!wants_snapshot(&[pen(), pen()]));
}

fn highlighter_is_kept() {
    check!(wants_snapshot(&[highlight()]));
    check!(wants_snapshot(&[pen(), highlight()]));
    // the Shader tip is the highlighter's too
    check!(wants_snapshot(&[stroke(TOOL_SHADER, &[(100.0, 100.0), (200.0, 100.0)])]));
}

/// The editor's stroke eraser takes the stroke off the page (nothing left to see); the precise eraser leaves an
/// erase stroke that sweeps over the highlighter (a later erase stroke whose reach holds the whole highlighter
/// stroke counts it as gone). An erase stroke elsewhere, or before the highlighter, leaves it.
fn erased_highlight_counts_as_none() {
    check!(!wants_snapshot(&[pen()]));
    check!(!wants_snapshot(&[highlight(), erase_over()]));
    check!(!wants_snapshot(&[pen(), highlight(), erase_over()]));
    check!(wants_snapshot(&[highlight(), erase_elsewhere()]));
    // an eraser that only went round it (its box holds the highlight) leaves it: where in doubt, the card is kept
    check!(wants_snapshot(&[highlight(), erase_round()]));
    check!(wants_snapshot(&[erase_over(), highlight()]));
    // two highlighter strokes, one erased: one remains
    let second = stroke(TOOL_HIGHLIGHTER, &[(100.0, 400.0), (300.0, 402.0)]);
    check!(wants_snapshot(&[highlight(), erase_over(), second]));
}

fn tray_round_trip() {
    let root = fresh_root("round");
    let dir = tray_dir();
    check!(dir == root.join("anki").join("tray"));
    let all = TrayScope::everything();
    check!(tray_list(&all).is_empty());
    check!(tray_count(&all) == 0);

    let long_front = "word ".repeat(100); // 500 chars: cut to 200
    let strokes = vec![pen(), highlight()];
    let stem = tray_add(42, "Pashto::Words", &long_front, &card_px(), W, CH, &strokes).unwrap();
    check!(!stem.is_empty());
    check!(dir.join(format!("{stem}.png")).is_file());
    check!(dir.join(format!("{stem}.ini")).is_file());
    // nothing half written is left behind
    check!(std::fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains(".tmp")));
    // the deck and the front are hex in the file (no `=` or newline can break a line), the rest plain
    let text = std::fs::read_to_string(dir.join(format!("{stem}.ini"))).unwrap();
    check!(text.lines().any(|l| l == "card=42"));
    check!(text.lines().any(|l| l.starts_with("deck=") && !l.contains("Pashto")));
    check!(text.lines().any(|l| l == format!("w={W}")));
    check!(text.lines().any(|l| l == format!("h={CH}")));

    let items = tray_list(&all);
    check!(items.len() == 1);
    check!(tray_count(&all) == 1);
    let it = &items[0];
    check!(it.stem == stem);
    check!(it.card == 42);
    check!(it.deck == "Pashto::Words");
    check!(it.front.chars().count() == 200 && long_front.starts_with(&it.front));
    check!(it.time > 1_700_000_000);
    check!((it.w, it.h) == (W, CH));
    check!(it.strokes.len() == 2);
    check!(same_stroke(&it.strokes[0], &strokes[0]) && same_stroke(&it.strokes[1], &strokes[1]));

    // a second card: the list is in the order the cards were answered
    let stem2 = tray_add(43, "Pashto::Words", "second", &card_px(), W, CH, &[highlight()]).unwrap();
    check!(stem2 != stem);
    let items = tray_list(&all);
    check!(items.len() == 2 && items[0].card == 42 && items[1].card == 43 && items[1].front == "second");

    // a card of the wrong size is refused and leaves nothing
    check!(tray_add(44, "d", "f", &card_px()[..100], W, CH, &[highlight()]).is_err());
    check!(tray_list(&all).len() == 2);
}

fn damaged_ini_is_skipped() {
    fresh_root("damaged");
    let dir = tray_dir();
    let good = tray_add(1, "Deck", "kept", &card_px(), W, CH, &[highlight()]).unwrap();
    let bad_text = tray_add(2, "Deck", "text", &card_px(), W, CH, &[highlight()]).unwrap();
    let bad_hex = tray_add(3, "Deck", "hex", &card_px(), W, CH, &[highlight()]).unwrap();
    let no_png = tray_add(4, "Deck", "nopng", &card_px(), W, CH, &[highlight()]).unwrap();
    let cut = tray_add(5, "Deck", "cut", &card_px(), W, CH, &[highlight()]).unwrap();
    let all = TrayScope::everything();
    check!(tray_list(&all).len() == 5);

    std::fs::write(dir.join(format!("{bad_text}.ini")), "this is not an ini file\n\u{0}\u{1}").unwrap();
    let t = std::fs::read_to_string(dir.join(format!("{bad_hex}.ini"))).unwrap();
    let t = t.lines().map(|l| if l.starts_with("strokes=") { "strokes=zz".to_string() } else { l.to_string() }).collect::<Vec<_>>().join("\n");
    std::fs::write(dir.join(format!("{bad_hex}.ini")), t).unwrap();
    std::fs::remove_file(dir.join(format!("{no_png}.png"))).unwrap();
    let t = std::fs::read_to_string(dir.join(format!("{cut}.ini"))).unwrap();
    std::fs::write(dir.join(format!("{cut}.ini")), &t[..t.len() / 2]).unwrap();
    // a stray file and a directory in the tray are no items
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    std::fs::create_dir_all(dir.join("sub.ini")).unwrap();

    let items = tray_list(&all);
    check!(items.len() == 1 && items[0].stem == good && items[0].front == "kept");
}

fn save_notebook_makes_pages() {
    fresh_root("save");
    let s0 = vec![pen(), highlight()];
    let s1 = vec![highlight()];
    tray_add(10, "Deck", "first", &card_px(), W, CH, &s0).unwrap();
    tray_add(11, "Deck", "second", &card_px(), W, CH, &s1).unwrap();

    let all = TrayScope::everything();
    let id = tray_save_notebook("2026-12-16", &all).unwrap();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.name.as_str() == "Anki mistakes 2026-12-16");
    check!(nb.folder.as_str() == "Anki");
    check!(nb.npages() == 2);

    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(&nb, &mut w, &mut h);
    for (i, want) in [&s0, &s1].into_iter().enumerate() {
        let mut p: Option<Box<Page>> = None;
        check!(store_load_page(&nb, i as i32, w, h, &mut p) == 0);
        let p = p.unwrap();
        // the card is the page's picture paper (the template role, as a quiz page's is)
        check!(paper_is_image(p.paper));
        check!(p.paper == paper_image(PAPER_ROLE_TEMPLATE, paper_image_id(p.paper)));
        check!(p.strokes.len() == want.len());
        check!(p.strokes.iter().zip(want.iter()).all(|(a, b)| same_stroke(a, b)));
    }

    // the tray itself is left as it was (clearing it is its own button)
    check!(tray_list(&all).len() == 2);
    // an empty tray makes no notebook
    check!(tray_clear(&all) == 2);
    check!(tray_save_notebook("2026-12-16", &all).is_err());
}

/// The darkest gray in the box (x0..x1, y0..y1) of a canvas.
fn darkest(c: &Canvas, x0: i32, y0: i32, x1: i32, y1: i32) -> u8 {
    let mut m = 255u8;
    for y in y0.max(0)..y1.min(c.h) {
        for x in x0.max(0)..x1.min(c.w) {
            m = m.min(c.px[y as usize * c.stride as usize + x as usize]);
        }
    }
    m
}

/// The saved notebook opens as the editor opens a page (load, then render over its picture paper): the card is the paper,
/// the strokes are drawn over it, and the page is not read-only.
fn saved_notebook_shows_ink() {
    fresh_root("ink");
    tray_add(10, "Deck", "first", &card_px(), W, CH, &[pen(), highlight()]).unwrap();
    let id = tray_save_notebook("2026-12-16", &TrayScope::everything()).unwrap();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(&nb, &mut w, &mut h);
    let mut p: Option<Box<Page>> = None;
    check!(store_load_page(&nb, 0, w, h, &mut p) == 0);
    let p = p.unwrap();
    check!(!p.readonly && p.strokes.len() == 2);
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, w, h) == 0);
    page_render(&mut c, &p, Rect { x: 0, y: 0, w, h }, DPI);
    // the card's dark block shows (the picture paper), and so does the pen line, on white paper below the card
    check!(darkest(&c, 60, 45, 140, 75) < 60);
    check!(darkest(&c, 190, 510, 210, 530) < 100);
    check!(darkest(&c, 190, 700, 210, 720) == 255);
    // the highlighter is drawn over the card area
    check!(darkest(&c, 150, 95, 250, 110) < 230);
}

/// A saved notebook has a cover (the Library's card, thumb.pgm) from its first page, picture and ink, without being
/// opened and closed in the editor first.
fn saved_notebook_has_cover() {
    fresh_root("cover");
    tray_add(10, "Deck", "first", &card_px(), W, CH, &[pen(), highlight()]).unwrap();
    tray_add(11, "Deck", "second", &card_px(), W, CH, &[highlight()]).unwrap();
    let id = tray_save_notebook("2026-12-16", &TrayScope::everything()).unwrap();
    let mut t = Canvas::default();
    check!(store_load_thumb(&id, &mut t) == 0);
    check!(t.w == W / 3 && t.h == H / 3);
    // (the card's dark block, and the pen line under it: both of page 1)
    check!(darkest(&t, 20, 14, 46, 25) < 120);
    check!(darkest(&t, 60, 165, 70, 180) < 160);
}

fn clear_removes_files() {
    fresh_root("clear");
    let dir = tray_dir();
    let all = TrayScope::everything();
    check!(tray_clear(&all) == 0);
    tray_add(1, "Deck", "a", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add(2, "Deck", "b", &card_px(), W, CH, &[highlight()]).unwrap();
    // a damaged item goes too
    std::fs::write(dir.join("junk.ini"), "no").unwrap();
    check!(tray_count(&all) == 2);
    check!(tray_clear(&all) == 2);
    check!(tray_count(&all) == 0 && tray_list(&all).is_empty());
    check!(std::fs::read_dir(&dir).map_or(true, |d| d.count() == 0));
    // and the tray takes cards again
    tray_add(3, "Deck", "c", &card_px(), W, CH, &[highlight()]).unwrap();
    check!(tray_count(&all) == 1);
}

/// An undone answer takes its snapshot back: the newest item of that card goes, the others stay.
fn forget_takes_newest() {
    fresh_root("forget");
    tray_add(7, "Deck", "old", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add(8, "Deck", "other", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add(7, "Deck", "new", &card_px(), W, CH, &[highlight()]).unwrap();
    check!(tray_forget(7));
    let all = TrayScope::everything();
    let items = tray_list(&all);
    check!(items.len() == 2 && items[0].front == "old" && items[1].card == 8);
    check!(!tray_forget(99));
    check!(tray_count(&all) == 2);
    // the writer thread does the same, in order, and counts its jobs
    let before = tray_jobs_done();
    check!(tray_add_async(9, "Deck", "async", &card_px(), W, CH, &[highlight()]));
    check!(tray_forget_async(9));
    let t0 = std::time::Instant::now();
    while tray_jobs_done() < before + 2 && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    check!(tray_jobs_done() == before + 2);
    check!(tray_count(&all) == 2);
}

fn scope_holds_deck_and_subdecks() {
    let pashto = TrayScope::deck("Pashto");
    check!(pashto.holds("Pashto"));
    check!(pashto.holds("Pashto::Words"));
    check!(!pashto.holds("Pashto2"));
    check!(!pashto.holds("Islamiat::MCQs"));

    let sub = TrayScope::deck("Pashto::Words");
    check!(sub.holds("Pashto::Words"));
    check!(!sub.holds("Pashto"));
}

fn scope_holds_orphans_and_filtered() {
    let scope = TrayScope {
        deck: "Islamiat::MCQs".to_string(),
        all: false,
        known: vec!["Islamiat".to_string(), "Islamiat::MCQs".to_string(), "Pashto".to_string()],
    };
    check!(scope.holds("Islamiat::MCQs"));
    check!(scope.holds("Old deck"));
    check!(!scope.holds("Pashto"));
    check!(!scope.holds("Islamiat"));

    let all = TrayScope::everything();
    check!(all.holds("Islamiat::MCQs"));
    check!(all.holds("Pashto"));
    check!(all.holds("Old deck"));
}

fn tray_lists_and_counts_by_deck() {
    fresh_root("scope_list");
    let dir = tray_dir();
    tray_add_in(&dir, 1, "Pashto::Words", "p1", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add_in(&dir, 2, "Pashto::Words", "p2", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add_in(&dir, 3, "Islamiat::MCQs", "i1", &card_px(), W, CH, &[highlight()]).unwrap();

    let pashto = TrayScope::deck("Pashto");
    let islamiat = TrayScope::deck("Islamiat::MCQs");
    check!(tray_list_in(&dir, &pashto).len() == 2);
    check!(tray_list_in(&dir, &islamiat).len() == 1);
    check!(tray_count(&pashto) == 2);
    check!(tray_count(&islamiat) == 1);
    check!(tray_count(&TrayScope::everything()) == 3);
}

fn clear_takes_only_the_decks_items() {
    fresh_root("scope_clear");
    let dir = tray_dir();
    let p1 = tray_add_in(&dir, 1, "Pashto::Words", "p1", &card_px(), W, CH, &[highlight()]).unwrap();
    let p2 = tray_add_in(&dir, 2, "Pashto::Words", "p2", &card_px(), W, CH, &[highlight()]).unwrap();
    let i1 = tray_add_in(&dir, 3, "Islamiat::MCQs", "i1", &card_px(), W, CH, &[highlight()]).unwrap();

    check!(tray_clear(&TrayScope::deck("Pashto")) == 2);
    check!(!dir.join(format!("{p1}.ini")).exists() && !dir.join(format!("{p1}.png")).exists());
    check!(!dir.join(format!("{p2}.ini")).exists() && !dir.join(format!("{p2}.png")).exists());
    check!(dir.join(format!("{i1}.ini")).is_file() && dir.join(format!("{i1}.png")).is_file());
    check!(tray_count(&TrayScope::deck("Pashto")) == 0);
    check!(tray_count(&TrayScope::deck("Islamiat::MCQs")) == 1);
}

fn scoped_clear_with_known_takes_orphans_only() {
    fresh_root("scope_clear_orphans");
    let dir = tray_dir();
    let p1 = tray_add_in(&dir, 1, "Pashto::Words", "p1", &card_px(), W, CH, &[highlight()]).unwrap();
    let p2 = tray_add_in(&dir, 2, "Pashto::Words", "p2", &card_px(), W, CH, &[highlight()]).unwrap();
    let i1 = tray_add_in(&dir, 3, "Islamiat::MCQs", "i1", &card_px(), W, CH, &[highlight()]).unwrap();
    let g1 = tray_add_in(&dir, 4, "Gone", "g1", &card_px(), W, CH, &[highlight()]).unwrap();

    let scope = TrayScope {
        deck: "Pashto".to_string(),
        all: false,
        known: vec![
            "Pashto".to_string(),
            "Pashto::Words".to_string(),
            "Islamiat".to_string(),
            "Islamiat::MCQs".to_string(),
        ],
    };
    check!(tray_count(&scope) == 3);
    check!(tray_clear(&scope) == 3);
    check!(!dir.join(format!("{p1}.ini")).exists() && !dir.join(format!("{p1}.png")).exists());
    check!(!dir.join(format!("{p2}.ini")).exists() && !dir.join(format!("{p2}.png")).exists());
    check!(!dir.join(format!("{g1}.ini")).exists() && !dir.join(format!("{g1}.png")).exists());
    check!(dir.join(format!("{i1}.ini")).is_file() && dir.join(format!("{i1}.png")).is_file());
    check!(tray_count(&scope) == 0);
    check!(tray_count(&TrayScope::deck("Islamiat::MCQs")) == 1);
}

fn save_notebook_takes_only_the_decks_items() {
    fresh_root("scope_save");
    let dir = tray_dir();
    tray_add_in(&dir, 1, "Pashto::Words", "p1", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add_in(&dir, 2, "Pashto::Words", "p2", &card_px(), W, CH, &[highlight()]).unwrap();
    tray_add_in(&dir, 3, "Islamiat::MCQs", "i1", &card_px(), W, CH, &[highlight()]).unwrap();

    let id = tray_save_notebook("2026-12-24", &TrayScope::deck("Pashto")).unwrap();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.name.as_str() == "Anki mistakes Pashto 2026-12-24");
    check!(nb.npages() == 2);
}

fn notebook_name_has_deck() {
    check!(tray_notebook_name("Pashto::Words", "2026-12-24") == "Anki mistakes Pashto · Words 2026-12-24");
    check!(tray_notebook_name("", "2026-12-24") == "Anki mistakes 2026-12-24");
    check!(deck_display("Pashto::Words") == "Pashto · Words");
}

#[test]
fn test_anki_tray() {
    run!(pen_only_is_not_kept);
    run!(highlighter_is_kept);
    run!(erased_highlight_counts_as_none);
    run!(tray_round_trip);
    run!(damaged_ini_is_skipped);
    run!(save_notebook_makes_pages);
    run!(saved_notebook_shows_ink);
    run!(saved_notebook_has_cover);
    run!(clear_removes_files);
    run!(forget_takes_newest);
    run!(scope_holds_deck_and_subdecks);
    run!(scope_holds_orphans_and_filtered);
    run!(tray_lists_and_counts_by_deck);
    run!(clear_takes_only_the_decks_items);
    run!(scoped_clear_with_known_takes_orphans_only);
    run!(save_notebook_takes_only_the_decks_items);
    run!(notebook_name_has_deck);
    done();
}

//! Ask (Gemini from the Kindle): the Ask sheet's choices, ai_sheet.rs. What each row offers and skips, what a
//! query resets, the cost line and when Ask is off. (Drawing and taps: tests/scenarios/zz_ask.qs.)

mod testlib;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::ai_sheet::*;
use grimoire::prelude::*;
use std::path::{Path, PathBuf};
use testlib::*;

const DPI: f32 = 100.0;
/// 2026-12-15 12:00:00 UTC
const NOW: i64 = 1_797_336_000;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    let mut tp = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut tp);
    let mut s = stroke_new(TOOL_BALLPOINT, &tp, 7);
    for (i, (x, yy)) in [(100.0, y), (200.0, y + 10.0), (300.0, y)].iter().enumerate() {
        stroke_append(&mut s, &PenSample { x: *x, y: *yy, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 }, DPI);
    }
    page_add(&mut p, s);
    assert_eq!(store_save_page(nb, index, &p), 0);
}

struct Fx {
    env: AiEnv,
    nb: NotebookInfo,
}

/// The fixture notebook in a fresh store. `ink`: pages 2 and 3 carry a mark. `names`: its nav.ini stays (else the
/// notebook has no outline, so no section).
fn fx(tag: &str, ink: bool, names: bool) -> Fx {
    let base = PathBuf::from(tl_tmp()).join(format!("ask-sheet-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, 620, 826);
    let book = root.join("notebooks").join("spain");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain"), &book);
    if !names {
        std::fs::remove_file(book.join("nav.ini")).unwrap();
    }
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    if ink {
        draw_line(&nb, 1, 200.0);
        draw_line(&nb, 2, 300.0);
    }
    let ai_dir = base.join("ai");
    std::fs::create_dir_all(&ai_dir).unwrap();
    std::fs::write(ai_dir.join("gemini_key"), "AIzaTESTKEY\n").unwrap();
    Fx { env: AiEnv { ai_dir, curl: "curl".to_string() }, nb }
}

fn open(f: &Fx, at: i32) -> AskSheet {
    let mut s = AskSheet::default();
    ask_sheet_setup(&mut s, &f.env, &f.nb, at, NOW, DPI);
    s
}

fn probe(s: &AskSheet, k: &str) -> String {
    ask_sheet_probe(s, k).unwrap_or_else(|| "(none)".to_string())
}

/// the values a row takes as it is tapped `n` times
fn taps(s: &mut AskSheet, key: &str, n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            ask_sheet_set(s, key, "");
            probe(s, key)
        })
        .collect()
}

fn defaults_and_resets() {
    let f = fx("defaults", true, true);
    let mut s = open(&f, 1);
    check!(probe(&s, "state") == "open");
    check!(probe(&s, "query") == "explain-marks" && probe(&s, "query.label") == "Explain my marks");
    check!(probe(&s, "pages") == "new-marks" && probe(&s, "context") == "nearby" && probe(&s, "web") == "on");
    check!(probe(&s, "ask") == "enabled");
    check!(probe(&s, "rows.pages") == "Pages: All pages with new marks (2)");
    // another query: its own rows (a page query reads this page, with no web)
    check!(ask_sheet_set(&mut s, "web", "off") == AskResult::Changed);
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::Changed);
    check!(probe(&s, "query") == "check-notes" && probe(&s, "pages") == "this-page" && probe(&s, "web") == "off");
    // and back: Explain's, whatever was changed in between
    for _ in 0..5 {
        ask_sheet_set(&mut s, "query", "");
    }
    check!(probe(&s, "query") == "explain-marks" && probe(&s, "pages") == "new-marks" && probe(&s, "web") == "on");
    // the fifth query is Pashto tutor: marks, new marks, no web
    check!(ask_sheet_set(&mut s, "query", "pashto") == AskResult::Changed);
    check!(probe(&s, "query") == "pashto" && probe(&s, "query.label") == "Pashto tutor");
    check!(probe(&s, "pages") == "new-marks" && probe(&s, "web") == "off");
    // the sixth is the built-in Handwritten prompt: marks on this page, web on; one more returns to Explain
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::Changed && probe(&s, "query") == "handwritten");
    check!(probe(&s, "pages") == "this-page" && probe(&s, "web") == "on");
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::Changed && probe(&s, "query") == "explain-marks");
    // a query by its id, one that is not there
    check!(ask_sheet_set(&mut s, "query", "quiz-me") == AskResult::Changed && probe(&s, "query") == "quiz-me");
    check!(ask_sheet_set(&mut s, "query", "no-such") == AskResult::None && probe(&s, "query") == "quiz-me");
}

fn rows_skip_what_cannot_work() {
    // The outline gives a section; the Zotero PDF (tests/fixtures/ai/tiny.pdf, from rust/) gives the whole book.
    let f = fx("skip-all", true, true);
    let mut s = open(&f, 1);
    check!(taps(&mut s, "context", 4) == ["section", "whole-book", "nearby", "section"]);
    check!(probe(&s, "rows.context") == "Context: This section (pp. 1-3)");
    // New marks are Explain's alone: a page query cycles This page and the section
    ask_sheet_set(&mut s, "query", "check-notes");
    check!(taps(&mut s, "pages", 3) == ["section", "this-page", "section"]);
    check!(ask_sheet_set(&mut s, "pages", "new-marks") == AskResult::None && probe(&s, "pages") == "section");
    ask_sheet_set(&mut s, "query", "explain-marks");
    check!(taps(&mut s, "pages", 4) == ["section", "this-page", "new-marks", "section"]);
    // a row with one choice stays as it is
    let f = fx("skip-none", true, false);
    std::fs::remove_file(f.env.ai_dir.parent().unwrap().join("root/notebooks/spain/zotero_source.json")).unwrap();
    let mut s = open(&f, 1);
    check!(taps(&mut s, "context", 2) == ["nearby", "nearby"]);
    check!(ask_sheet_set(&mut s, "context", "section") == AskResult::None);
    check!(ask_sheet_set(&mut s, "context", "whole-book") == AskResult::None && probe(&s, "context") == "nearby");
    check!(taps(&mut s, "pages", 3) == ["this-page", "new-marks", "this-page"]);
    check!(ask_sheet_set(&mut s, "pages", "section") == AskResult::None);
    // Web is on or off
    check!(taps(&mut s, "web", 2) == ["off", "on"]);
    // a PDF found by its source.ini record counts as known
    let book = f.env.ai_dir.parent().unwrap().join("root/notebooks/spain");
    std::fs::write(book.join("source.ini"), format!("file=sha256:{}:1234:{}\n", "ab".repeat(32), "cd".repeat(16))).unwrap();
    std::fs::write(book.join("zotero_source.json"), "{}").unwrap();
    let mut s = open(&f, 1);
    check!(taps(&mut s, "context", 2) == ["whole-book", "nearby"]);
}

fn ask_is_off_when_it_cannot_run() {
    // nothing to explain: no mark anywhere
    let f = fx("nothing", false, true);
    let mut s = open(&f, 0);
    check!(probe(&s, "pages") == "new-marks" && probe(&s, "ask") == "disabled");
    check!(probe(&s, "line") == "No new marks to explain");
    check!(ask_sheet_set(&mut s, "ask", "") == AskResult::None && probe(&s, "state") == "open");
    // ... but this page can be asked about
    ask_sheet_set(&mut s, "pages", "this-page");
    check!(probe(&s, "ask") == "enabled");
    // over the month's cap: the run's estimate and the spend pass $8
    let f = fx("cap", true, true);
    std::fs::write(f.env.ai_dir.join("usage.tsv"), "2026-12-10T00:00:00Z\texplain-marks\tgemini-3.8-flash\t1\t0\t1\t0\t0\t7.999\n").unwrap();
    let s = open(&f, 1);
    check!(probe(&s, "ask") == "disabled" && probe(&s, "line") == "Monthly limit reached ($8)");
    // last month's spend does not count
    std::fs::write(f.env.ai_dir.join("usage.tsv"), "2026-11-10T00:00:00Z\texplain-marks\tgemini-3.8-flash\t1\t0\t1\t0\t0\t7.999\n").unwrap();
    let s = open(&f, 1);
    check!(probe(&s, "ask") == "enabled");
}

fn the_cost_line_and_the_request() {
    let f = fx("line", true, true);
    std::fs::write(f.env.ai_dir.join("usage.tsv"), "2026-12-10T00:00:00Z\texplain-marks\tgemini-3.8-flash\t1\t0\t1\t0\t0\t1.42\n").unwrap();
    let mut s = open(&f, 1);
    let line = probe(&s, "line");
    check!(line.starts_with("~") && line.contains(" \u{b7} $1.42 of $8 this month"));
    check!(line.split(' ').next().is_some_and(|e| e.ends_with('\u{a2}') || e.starts_with("~$")));
    // The request: this notebook, the page it was asked from (by id), and the rows as they stand
    ask_sheet_set(&mut s, "context", "section");
    ask_sheet_set(&mut s, "web", "off");
    let r = ask_sheet_set(&mut s, "ask", "");
    check!(r == AskResult::Ask(AskRequest { nb_id: "spain".into(), at_page_id: 2, preset_id: "explain-marks".into(), pages: PagesSel::NewMarks, context: ContextLevel::Section, web: false }));
    check!(probe(&s, "state") == "closed" && ask_sheet_set(&mut s, "ask", "") == AskResult::None);
    // Cancel closes and asks nothing
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "cancel", "") == AskResult::Close && probe(&s, "state") == "closed");
}

#[test]
fn test_ask_sheet() {
    run!(defaults_and_resets);
    run!(rows_skip_what_cannot_work);
    run!(ask_is_off_when_it_cannot_run);
    run!(the_cost_line_and_the_request);
    done();
}

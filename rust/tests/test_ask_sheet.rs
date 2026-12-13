//! Ask (Gemini from the Kindle): the Ask sheet's choices, ai_sheet.rs. What each row offers and skips, what a
//! query resets, the cost line and when Ask is off. (Drawing and taps: tests/scenarios/zz_ask.qs.)

mod testlib;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::ai_prompts::*;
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
    for _ in 0..6 {
        ask_sheet_set(&mut s, "query", "");
    }
    check!(probe(&s, "query") == "explain-marks" && probe(&s, "pages") == "new-marks" && probe(&s, "web") == "on");
    // the fifth query is Pashto tutor: marks, new marks, no web
    check!(ask_sheet_set(&mut s, "query", "pashto") == AskResult::Changed);
    check!(probe(&s, "query") == "pashto" && probe(&s, "query.label") == "Pashto tutor");
    check!(probe(&s, "pages") == "new-marks" && probe(&s, "web") == "off");
    // the sixth is the built-in Handwritten prompt: marks on this page, web on
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::Changed && probe(&s, "query") == "handwritten");
    check!(probe(&s, "pages") == "this-page" && probe(&s, "web") == "on");
    // the seventh is the built-in Vocab (fork: Vocab): marks, new marks, no web; one more returns to Explain
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::Changed && probe(&s, "query") == "vocab");
    check!(probe(&s, "pages") == "new-marks" && probe(&s, "web") == "off");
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
    check!(r == AskResult::Ask(AskRequest { nb_id: "spain".into(), at_page_id: 2, preset_id: "explain-marks".into(), pages: PagesSel::NewMarks, context: ContextLevel::Section, web: false, instruction: String::new() }));
    check!(probe(&s, "state") == "closed" && ask_sheet_set(&mut s, "ask", "") == AskResult::None);
    // Cancel closes and asks nothing
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "cancel", "") == AskResult::Close && probe(&s, "state") == "closed");
}

// ---- prompt boxes, own presets ----

/// Writes the notebook's boxes: (page id, asked, text). Returns their ids.
fn put_boxes(f: &Fx, boxes: &[(u32, bool, &str)]) -> Vec<u32> {
    let mut p = prompts_load(&f.env.ai_dir, "spain");
    let mut ids = Vec::new();
    for (page_id, asked, text) in boxes {
        let id = prompts_add(&mut p, *page_id, [100, 100, 500, 300]);
        let b = p.boxes.iter_mut().find(|b| b.id == id).unwrap();
        b.asked = *asked;
        b.text = text.to_string();
        ids.push(id);
    }
    assert_eq!(prompts_save(&f.env.ai_dir, "spain", &p), 0);
    ids
}

fn open_box(f: &Fx, at: i32, box_id: u32) -> AskSheet {
    let mut s = AskSheet::default();
    ask_sheet_setup_box(&mut s, &f.env, &f.nb, at, NOW, DPI, box_id);
    s
}

fn disk_boxes(f: &Fx) -> Vec<PromptBox> {
    prompts_load(&f.env.ai_dir, "spain").boxes
}

fn box_row_starts_box_mode() {
    let f = fx("box-row", true, true);
    let mut s = open(&f, 1);
    check!(probe(&s, "view") == "main" && !s.box_mode);
    check!(ask_sheet_set(&mut s, "box", "") == AskResult::DrawBox);
    check!(probe(&s, "state") == "closed");
}

fn new_box_picks_handwritten() {
    let f = fx("new-box", true, true);
    let pid = f.nb.page_ids[1];
    put_boxes(&f, &[(pid, false, "")]);
    let s = open(&f, 1);
    check!(probe(&s, "query") == "handwritten" && probe(&s, "pages") == "this-page");
    check!(probe(&s, "line").starts_with("1 handwritten prompt on this page"));
    check!(probe(&s, "line").contains("this month") && probe(&s, "ask") == "enabled");
    // a box on another page does not pick it
    let s = open(&f, 0);
    check!(probe(&s, "query") == "explain-marks");
    // two boxes: plural
    put_boxes(&f, &[(pid, false, "")]);
    let s = open(&f, 1);
    check!(probe(&s, "line").starts_with("2 handwritten prompts on this page"));
    // an asked box: the first query, and Handwritten has nothing to send
    let f = fx("new-box-asked", true, true);
    put_boxes(&f, &[(pid, true, "Explain this")]);
    let mut s = open(&f, 1);
    check!(probe(&s, "query") == "explain-marks");
    check!(ask_sheet_set(&mut s, "query", "handwritten") == AskResult::Changed);
    check!(probe(&s, "ask") == "disabled" && probe(&s, "line") == "No prompt box on this page");
    check!(ask_sheet_set(&mut s, "ask", "") == AskResult::None && probe(&s, "state") == "open");
    // no box at all: the same
    let f = fx("new-box-none", true, true);
    let mut s = open(&f, 1);
    ask_sheet_set(&mut s, "query", "handwritten");
    check!(probe(&s, "ask") == "disabled" && probe(&s, "line") == "No prompt box on this page");
    // with a box, Ask sends the handwritten query as the rows stand
    let f = fx("new-box-ask", true, true);
    put_boxes(&f, &[(pid, false, "")]);
    let mut s = open(&f, 1);
    let r = ask_sheet_set(&mut s, "ask", "");
    check!(r == AskResult::Ask(AskRequest { nb_id: "spain".into(), at_page_id: pid, preset_id: "handwritten".into(), pages: PagesSel::ThisPage, context: ContextLevel::Nearby, web: true, instruction: String::new() }));
}

fn count_line_ignores_boxes_of_missing_pages() {
    let f = fx("missing", true, true);
    let pid = f.nb.page_ids[1];
    // a box on a page id the notebook does not have: not counted, does not pick Handwritten
    put_boxes(&f, &[(9999, false, ""), (pid, true, "old")]);
    let mut s = open(&f, 1);
    check!(probe(&s, "query") == "explain-marks");
    ask_sheet_set(&mut s, "query", "handwritten");
    check!(probe(&s, "line") == "No prompt box on this page" && probe(&s, "ask") == "disabled");
    // one live box beside it: counted once
    put_boxes(&f, &[(pid, false, "")]);
    let s = open(&f, 1);
    check!(probe(&s, "query") == "handwritten" && probe(&s, "line").starts_with("1 handwritten prompt on this page"));
    // Section pages count the boxes of every target page
    let mut s = open(&f, 1);
    check!(ask_sheet_set(&mut s, "pages", "section") == AskResult::Changed);
    check!(probe(&s, "line").starts_with("1 handwritten prompt on this page"));
}

fn own_preset_delete_confirms() {
    let f = fx("own-delete", true, true);
    assert_eq!(my_preset_save(&f.env.ai_dir, "Simple", "Explain simply").unwrap(), "my-simple");
    let mut s = open(&f, 1);
    // a built-in query has no Delete
    check!(ask_sheet_set(&mut s, "delete", "") == AskResult::None && probe(&s, "view") == "main");
    check!(ask_sheet_set(&mut s, "query", "my-simple") == AskResult::Changed && probe(&s, "query.label") == "Simple");
    check!(ask_sheet_set(&mut s, "delete", "") == AskResult::Changed && probe(&s, "view") == "confirm");
    check!(probe(&s, "line") == "Delete the preset \u{201c}Simple\u{201d}?");
    // Cancel goes back, the preset kept
    check!(ask_sheet_set(&mut s, "cancel", "") == AskResult::Changed && probe(&s, "view") == "main" && probe(&s, "query") == "my-simple");
    check!(my_presets_load(&f.env.ai_dir).len() == 1);
    ask_sheet_set(&mut s, "delete", "");
    check!(ask_sheet_set(&mut s, "confirm", "") == AskResult::Changed);
    check!(probe(&s, "view") == "main" && probe(&s, "query") == "explain-marks");
    check!(my_presets_load(&f.env.ai_dir).is_empty());
    check!(!std::fs::read_to_string(f.env.ai_dir.join(MY_QUERIES_FILE)).unwrap().contains("my-simple"));
    // the preset is gone from the sheet's own choices too: the query cycle never reaches it
    check!(taps(&mut s, "query", 7).iter().all(|q| q != "my-simple"));
    // confirm outside the confirm view does nothing
    check!(ask_sheet_set(&mut s, "confirm", "") == AskResult::None);
}

fn box_menu_actions() {
    let f = fx("box-menu", true, true);
    let pid = f.nb.page_ids[1];
    let ids = put_boxes(&f, &[(pid, true, "Explain this like I'm new"), (pid, true, ""), (pid, false, "Another")]);
    // an asked box with text: the menu, Ask again
    let mut s = open_box(&f, 1, ids[0]);
    check!(probe(&s, "view") == "box-menu" && probe(&s, "state") == "open");
    check!(probe(&s, "menu.ask") == "Ask again" && probe(&s, "menu.save") == "enabled");
    check!(ask_sheet_set(&mut s, "menu.ask", "") == AskResult::Changed);
    check!(probe(&s, "view") == "main" && probe(&s, "query") == "handwritten");
    // (the box is counted as new while the sheet is up, but the file says asked until Ask is pressed)
    check!(disk_boxes(&f).iter().find(|b| b.id == ids[0]).is_some_and(|b| b.asked));
    check!(probe(&s, "line").starts_with("2 handwritten prompts on this page") && probe(&s, "ask") == "enabled");
    // Cancel leaves the box as it was
    check!(ask_sheet_set(&mut s, "cancel", "") == AskResult::Close);
    check!(disk_boxes(&f).iter().find(|b| b.id == ids[0]).is_some_and(|b| b.asked));
    // Ask writes asked=false, and returns the request
    let mut s = open_box(&f, 1, ids[0]);
    check!(ask_sheet_set(&mut s, "menu.ask", "") == AskResult::Changed);
    check!(matches!(ask_sheet_set(&mut s, "ask", ""), AskResult::Ask(r) if r.preset_id == "handwritten"));
    check!(disk_boxes(&f).iter().find(|b| b.id == ids[0]).is_some_and(|b| !b.asked));
    let mut s = open_box(&f, 1, ids[0]);
    check!(probe(&s, "menu.ask") == "Ask");
    ask_sheet_set(&mut s, "menu.ask", "");
    // the menu controls belong to the menu
    check!(ask_sheet_set(&mut s, "menu.delete", "") == AskResult::None && disk_boxes(&f).len() == 3);
    // an empty box: Save as preset is off, and says why; a not-asked box says Ask
    let mut s = open_box(&f, 1, ids[1]);
    check!(probe(&s, "menu.save") == "disabled" && probe(&s, "line") == "Ask first to save as a preset");
    check!(ask_sheet_set(&mut s, "menu.save", "") == AskResult::None && probe(&s, "view") == "box-menu");
    let s2 = open_box(&f, 1, ids[2]);
    check!(probe(&s2, "menu.ask") == "Ask");
    // Cancel closes
    check!(ask_sheet_set(&mut s, "cancel", "") == AskResult::Close && probe(&s, "state") == "closed");
    // Delete box: the box is gone on disk, the sheet closes with a toast
    let mut s = open_box(&f, 1, ids[1]);
    check!(ask_sheet_set(&mut s, "menu.delete", "") == AskResult::CloseWith("Prompt box deleted".into()));
    check!(probe(&s, "state") == "closed" && disk_boxes(&f).iter().all(|b| b.id != ids[1]) && disk_boxes(&f).len() == 2);
    // a box id that is not there opens the main view
    let s = open_box(&f, 1, 777);
    check!(probe(&s, "view") == "main");
}

fn save_card_saves_preset() {
    let f = fx("save-card", true, true);
    let pid = f.nb.page_ids[1];
    let ids = put_boxes(&f, &[(pid, true, "Explain this like I'm new to economics")]);
    let mut s = open_box(&f, 1, ids[0]);
    check!(ask_sheet_set(&mut s, "menu.save", "") == AskResult::Changed);
    check!(probe(&s, "view") == "save" && probe(&s, "kb.text") == "Explain this like I'm" && probe(&s, "kb.title") == "Preset name");
    check!(probe(&s, "line") == "Gemini read: \u{201c}Explain this like I'm new to economics\u{201d}");
    ask_sheet_set(&mut s, "kb.text", "Simple");
    check!(probe(&s, "kb.text") == "Simple");
    check!(ask_sheet_set(&mut s, "kb.done", "") == AskResult::CloseWith("Saved preset \u{201c}Simple\u{201d}".into()));
    check!(probe(&s, "state") == "closed");
    let mine = my_presets_load(&f.env.ai_dir);
    check!(mine.len() == 1 && mine[0].label == "Simple" && mine[0].id == "my-simple");
    // an empty name is refused: the reason in a toast, the card stays
    let mut s = open_box(&f, 1, ids[0]);
    ask_sheet_set(&mut s, "menu.save", "");
    ask_sheet_set(&mut s, "kb.text", "");
    check!(ask_sheet_set(&mut s, "kb.done", "") == AskResult::Toast("Give the preset a name".into()));
    check!(probe(&s, "view") == "save" && probe(&s, "state") == "open" && my_presets_load(&f.env.ai_dir).len() == 1);
    // Cancel on the keyboard goes back to the menu, nothing saved
    check!(ask_sheet_set(&mut s, "kb.cancel", "") == AskResult::Changed && probe(&s, "view") == "box-menu");
    check!(my_presets_load(&f.env.ai_dir).len() == 1);
    // the saved preset is in the next sheet's queries
    let s = open(&f, 1);
    check!(probe(&s, "state") == "open");
    let mut s = s;
    check!(ask_sheet_set(&mut s, "query", "my-simple") == AskResult::Changed && probe(&s, "pages") == "this-page");
}

fn views_lay_out_and_draw() {
    ui_init(300.0);
    check!(font_init() == 0);
    let f = fx("views", true, true);
    let pid = f.nb.page_ids[1];
    let ids = put_boxes(&f, &[(pid, true, "Explain this like I'm new to economics")]);
    assert_eq!(my_preset_save(&f.env.ai_dir, "Simple", "Explain simply").unwrap(), "my-simple");
    let mut a = App { dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    a.w = 1860;
    a.h = 2480;
    let r = Rect::new(0, 0, 1860, 2480);
    // main: five rows, Cancel, Ask; Delete only for an own preset
    let mut s = open(&f, 0);
    ask_sheet_layout(&mut s, 1860, 2480);
    for n in ["query", "pages", "context", "web", "box", "cancel", "ask"] {
        check!(ask_sheet_control_point(&s, n).is_some());
    }
    check!(ask_sheet_control_point(&s, "delete").is_none() && ask_sheet_control_point(&s, "menu.ask").is_none());
    let card = ask_sheet_draw(&mut s, &mut a, r);
    check!(card.h > 0 && rect_contains(Rect::new(0, 0, 1860, 2480), card.x, card.y + card.h - 1));
    ask_sheet_set(&mut s, "query", "my-simple");
    ask_sheet_layout(&mut s, 1860, 2480);
    check!(ask_sheet_control_point(&s, "delete").is_some());
    ask_sheet_draw(&mut s, &mut a, r);
    ask_sheet_set(&mut s, "delete", "");
    ask_sheet_draw(&mut s, &mut a, r);
    for n in ["cancel", "confirm"] {
        check!(ask_sheet_control_point(&s, n).is_some());
    }
    // the menu
    let mut s = open_box(&f, 0, ids[0]);
    ask_sheet_layout(&mut s, 1860, 2480);
    for n in ["menu.ask", "menu.save", "menu.delete", "cancel"] {
        check!(ask_sheet_control_point(&s, n).is_some());
    }
    check!(ask_sheet_control_point(&s, "query").is_none());
    ask_sheet_draw(&mut s, &mut a, r);
    // the save card: the keyboard under the card, on the screen
    ask_sheet_set(&mut s, "menu.save", "");
    let all = ask_sheet_draw(&mut s, &mut a, r);
    check!(s.kb.open && !rect_is_empty(s.kb.area) && s.kb.area.y >= s.rect.y + 1);
    check!(s.kb.area.y + s.kb.area.h <= 2480 && all.y + all.h <= 2480 && rect_contains(all, s.kb.area.x, s.kb.area.y));
}

fn pen(a: &mut App, s: &mut AskSheet, ty: InType, x: i32, y: i32) -> AskResult {
    let ev = InEvent { type_: ty, x: x as f32, y: y as f32, t_ms: now_ms(), ..Default::default() };
    let mut d = RECT_EMPTY;
    ask_sheet_pointer(s, a, &ev, &mut d)
}

fn tap_at(a: &mut App, s: &mut AskSheet, x: i32, y: i32) -> AskResult {
    let r = pen(a, s, InType::TouchDown, x, y);
    check!(r == AskResult::None);
    pen(a, s, InType::TouchUp, x, y)
}

/// A tap on the card's control `name`, as the pointer finds it.
fn tap_ctl(a: &mut App, s: &mut AskSheet, name: &str) -> AskResult {
    ask_sheet_layout(s, 1860, 2480);
    let (x, y) = ask_sheet_control_point(s, name).unwrap_or((-5.0, -5.0));
    tap_at(a, s, x as i32, y as i32)
}

fn taps_and_the_keyboard() {
    ui_init(300.0);
    check!(font_init() == 0);
    let f = fx("pointer", true, true);
    let pid = f.nb.page_ids[1];
    let ids = put_boxes(&f, &[(pid, true, "Explain this like I'm new to economics")]);
    assert_eq!(my_preset_save(&f.env.ai_dir, "Simple", "Explain simply").unwrap(), "my-simple");
    let mut a = App { dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    a.w = 1860;
    a.h = 2480;
    let r = Rect::new(0, 0, 1860, 2480);
    // main: a tap on the Query row opens the list of queries; on Delete (where an own preset is chosen) confirms; on Draw a prompt box starts box mode
    let mut s = open(&f, 0);
    ask_sheet_layout(&mut s, 1860, 2480);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed && probe(&s, "view") == "queries");
    check!(tap_ctl(&mut a, &mut s, "queries.1") == AskResult::Changed && probe(&s, "view") == "main" && probe(&s, "query") == "check-notes");
    ask_sheet_set(&mut s, "query", "my-simple");
    check!(tap_ctl(&mut a, &mut s, "delete") == AskResult::Changed && probe(&s, "view") == "confirm");
    check!(tap_ctl(&mut a, &mut s, "cancel") == AskResult::Changed && probe(&s, "view") == "main");
    check!(tap_ctl(&mut a, &mut s, "box") == AskResult::DrawBox && probe(&s, "state") == "closed");
    // a tap outside the card closes
    let mut s = open(&f, 0);
    ask_sheet_layout(&mut s, 1860, 2480);
    check!(tap_at(&mut a, &mut s, 3, 3) == AskResult::Close);
    // the menu by taps: Save as preset, then keys typed on the keyboard, then Done
    let mut s = open_box(&f, 0, ids[0]);
    ask_sheet_layout(&mut s, 1860, 2480);
    check!(tap_ctl(&mut a, &mut s, "menu.save") == AskResult::Changed && probe(&s, "view") == "save");
    ask_sheet_draw(&mut s, &mut a, r);
    check!(s.kb.open && probe(&s, "kb.text") == "Explain this like I'm");
    // (a key: its centre; the text keeps going from its end)
    let mut kr = Rect::default();
    check!(keyboard_key_rect(&s.kb, 'x' as u32, &mut kr));
    check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::None);
    check!(probe(&s, "kb.text") == "Explain this like I'mx" && probe(&s, "view") == "save" && probe(&s, "state") == "open");
    // Done by a tap on the keyboard saves the preset under the name as typed
    check!(keyboard_key_rect(&s.kb, KB_KEY_DONE, &mut kr));
    check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::CloseWith("Saved preset \u{201c}Explain this like I'mx\u{201d}".into()));
    check!(my_presets_load(&f.env.ai_dir).iter().any(|p| p.label == "Explain this like I'mx"));
    // Done with the name cleared: refused, a toast, and the card still has its keyboard, with the text, to fix it
    let mut s = open_box(&f, 0, ids[0]);
    ask_sheet_set(&mut s, "menu.save", "");
    ask_sheet_draw(&mut s, &mut a, r);
    let n_saved = my_presets_load(&f.env.ai_dir).len();
    for _ in 0..40 {
        if s.kb.text.len() == 0 {
            break;
        }
        check!(keyboard_key_rect(&s.kb, KB_KEY_BKSP, &mut kr));
        tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2);
    }
    check!(probe(&s, "kb.text") == "");
    check!(keyboard_key_rect(&s.kb, 'q' as u32, &mut kr));
    tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2);
    tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2);
    check!(probe(&s, "kb.text") == "qq");
    // (spaces only is not a name either)
    s.kb.text.set_bytes(b"  ");
    check!(keyboard_key_rect(&s.kb, KB_KEY_DONE, &mut kr));
    check!(matches!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2), AskResult::Toast(m) if !m.is_empty()));
    check!(probe(&s, "view") == "save" && probe(&s, "state") == "open" && s.kb.open && probe(&s, "kb.text") == "  ");
    check!(my_presets_load(&f.env.ai_dir).len() == n_saved);
    // the keyboard works again: type, Done saves
    ask_sheet_draw(&mut s, &mut a, r);
    check!(keyboard_key_rect(&s.kb, 'z' as u32, &mut kr));
    tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2);
    check!(keyboard_key_rect(&s.kb, KB_KEY_DONE, &mut kr));
    check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::CloseWith("Saved preset \u{201c}z\u{201d}".into()));
    // the keyboard's Cancel goes back to the menu
    let mut s = open_box(&f, 0, ids[0]);
    ask_sheet_set(&mut s, "menu.save", "");
    ask_sheet_draw(&mut s, &mut a, r);
    check!(keyboard_key_rect(&s.kb, KB_KEY_CANCEL, &mut kr));
    check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::Changed);
    check!(probe(&s, "view") == "box-menu" && !s.kb.open);
    // closing the sheet clears box mode and the keyboard
    s.box_mode = true;
    ask_sheet_set(&mut s, "menu.save", "");
    ask_sheet_close(&mut s);
    check!(!s.box_mode && !s.kb.open && probe(&s, "state") == "closed");
}

// ---- typed prompts ----

/// The sheet on its Type a prompt view.
fn open_type(f: &Fx, at: i32) -> AskSheet {
    let mut s = open(f, at);
    check!(ask_sheet_set(&mut s, "type", "") == AskResult::Changed);
    s
}

fn type_row_opens_type_view() {
    let f = fx("type-open", true, true);
    let mut s = open(&f, 1);
    check!(probe(&s, "view") == "main");
    check!(ask_sheet_set(&mut s, "type", "") == AskResult::Changed);
    check!(probe(&s, "view") == "type" && s.kb.open && probe(&s, "kb.title") == "Your prompt" && probe(&s, "kb.text") == "");
    check!(probe(&s, "type.save") == "off");
    check!(probe(&s, "line").starts_with("~") && probe(&s, "line").contains(" this month"));
    // the toggle flips, by name and with a value
    check!(ask_sheet_set(&mut s, "type.save", "") == AskResult::Changed && probe(&s, "type.save") == "on");
    check!(ask_sheet_set(&mut s, "type.save", "off") == AskResult::Changed && probe(&s, "type.save") == "off");
}

fn type_view_asks_with_text() {
    let f = fx("type-ask", true, true);
    let mut s = open(&f, 1);
    ask_sheet_set(&mut s, "context", "section");
    ask_sheet_set(&mut s, "web", "on");
    ask_sheet_set(&mut s, "type", "");
    ask_sheet_set(&mut s, "kb.text", "compare this with chapter 2");
    check!(probe(&s, "kb.text") == "compare this with chapter 2");
    let r = ask_sheet_set(&mut s, "kb.done", "");
    check!(r == AskResult::Ask(AskRequest { nb_id: "spain".into(), at_page_id: 2, preset_id: TYPED_ID.into(), pages: PagesSel::ThisPage, context: ContextLevel::Section, web: true, instruction: "compare this with chapter 2".into() }));
    check!(probe(&s, "state") == "closed" && !s.kb.open);
    // nothing was saved without the toggle
    check!(my_presets_load(&f.env.ai_dir).is_empty());
    // newlines and spaces at the ends are cleaned before they reach the request (the keyboard holds 95 bytes at most)
    let mut s = open_type(&f, 1);
    ask_sheet_set(&mut s, "kb.text", "  line one\nline two  ");
    let r = ask_sheet_set(&mut s, "kb.done", "");
    check!(matches!(r, AskResult::Ask(r) if r.instruction == "line one line two"));
}

fn type_view_refuses_empty() {
    let f = fx("type-empty", true, true);
    let mut s = open_type(&f, 1);
    ask_sheet_set(&mut s, "kb.text", "   ");
    check!(ask_sheet_set(&mut s, "kb.done", "") == AskResult::Toast("Type a prompt first".into()));
    check!(probe(&s, "view") == "type" && probe(&s, "state") == "open" && s.kb.open && probe(&s, "kb.text") == "   ");
    ask_sheet_set(&mut s, "kb.text", "");
    check!(ask_sheet_set(&mut s, "kb.done", "") == AskResult::Toast("Type a prompt first".into()));
}

fn type_view_respects_cap() {
    let f = fx("type-cap", true, true);
    std::fs::write(f.env.ai_dir.join("usage.tsv"), "2026-12-10T00:00:00Z\texplain-marks\tgemini-3.8-flash\t1\t0\t1\t0\t0\t7.999\n").unwrap();
    let mut s = open_type(&f, 1);
    check!(probe(&s, "line") == "Monthly limit reached ($8)");
    ask_sheet_set(&mut s, "kb.text", "tldr");
    check!(ask_sheet_set(&mut s, "kb.done", "") == AskResult::Toast("Monthly limit reached ($8)".into()));
    check!(probe(&s, "view") == "type" && probe(&s, "state") == "open" && s.kb.open);
}

fn type_view_waits_for_a_running_job() {
    let f = fx("type-busy", true, true);
    let mut s = open_type(&f, 1);
    ask_sheet_set(&mut s, "type.save", "on");
    ask_sheet_set(&mut s, "kb.text", "tldr");
    s.job_busy = Some(true);
    check!(ask_sheet_set(&mut s, "kb.done", "") == AskResult::Toast("Gemini is still working on your last question".into()));
    check!(probe(&s, "view") == "type" && probe(&s, "state") == "open" && s.kb.open && probe(&s, "kb.text") == "tldr" && probe(&s, "type.save") == "on");
    // nothing was saved on the refused ask
    check!(my_presets_load(&f.env.ai_dir).is_empty());
    // once the job is done the same words go
    s.job_busy = Some(false);
    check!(matches!(ask_sheet_set(&mut s, "kb.done", ""), AskResult::Ask(r) if r.instruction == "tldr"));
    check!(my_presets_load(&f.env.ai_dir).len() == 1);
}

fn type_view_saves_preset_when_toggled() {
    let f = fx("type-save", true, true);
    let mut s = open_type(&f, 1);
    ask_sheet_set(&mut s, "type.save", "");
    check!(probe(&s, "type.save") == "on");
    let text = "compare this with chapter 2";
    ask_sheet_set(&mut s, "kb.text", text);
    check!(matches!(ask_sheet_set(&mut s, "kb.done", ""), AskResult::Ask(r) if r.preset_id == TYPED_ID && r.instruction == text));
    let mine = my_presets_load(&f.env.ai_dir);
    check!(mine.len() == 1 && mine[0].label == preset_name_from(text));
    // a Cancel resets the toggle: a fresh Type view starts off
    let mut s = open_type(&f, 1);
    ask_sheet_set(&mut s, "type.save", "on");
    ask_sheet_set(&mut s, "kb.cancel", "");
    ask_sheet_set(&mut s, "type", "");
    check!(probe(&s, "type.save") == "off");
}

fn type_cancel_returns_to_main() {
    let f = fx("type-cancel", true, true);
    let mut s = open_type(&f, 1);
    ask_sheet_set(&mut s, "type.save", "on");
    ask_sheet_set(&mut s, "kb.text", "abc");
    check!(ask_sheet_set(&mut s, "kb.cancel", "") == AskResult::Changed);
    check!(probe(&s, "view") == "main" && !s.kb.open && probe(&s, "state") == "open");
    check!(ask_sheet_set(&mut s, "type", "") == AskResult::Changed);
    check!(probe(&s, "type.save") == "off" && probe(&s, "kb.text") == "");
    // the sheet's Cancel does the same
    check!(ask_sheet_set(&mut s, "cancel", "") == AskResult::Changed && probe(&s, "view") == "main");
}

fn type_view_lays_out_and_takes_taps() {
    ui_init(300.0);
    check!(font_init() == 0);
    let f = fx("type-draw", true, true);
    let mut a = App { dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    a.w = 1860;
    a.h = 2480;
    let r = Rect::new(0, 0, 1860, 2480);
    // six rows fit on the main view
    let mut s = open(&f, 1);
    ask_sheet_layout(&mut s, 1860, 2480);
    for n in ["query", "pages", "context", "web", "box", "type", "cancel", "ask"] {
        check!(ask_sheet_control_point(&s, n).is_some());
    }
    let card = ask_sheet_draw(&mut s, &mut a, r);
    check!(card.h > 0 && card.y >= 0 && card.y + card.h <= 2480);
    check!(tap_ctl(&mut a, &mut s, "type") == AskResult::Changed && probe(&s, "view") == "type");
    let all = ask_sheet_draw(&mut s, &mut a, r);
    check!(s.kb.open && all.y + all.h <= 2480 && s.kb.area.y > s.rect.y);
    check!(ask_sheet_control_point(&s, "type.save").is_some() && ask_sheet_control_point(&s, "ask").is_none());
    check!(tap_ctl(&mut a, &mut s, "type.save") == AskResult::Changed && probe(&s, "type.save") == "on");
    // keys by taps, then Done
    let mut kr = Rect::default();
    for ch in ['h', 'i'] {
        check!(keyboard_key_rect(&s.kb, ch as u32, &mut kr));
        check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::None);
    }
    check!(probe(&s, "kb.text") == "hi");
    check!(keyboard_key_rect(&s.kb, KB_KEY_DONE, &mut kr));
    check!(matches!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2), AskResult::Ask(r) if r.instruction == "hi" && r.preset_id == TYPED_ID));
    check!(my_presets_load(&f.env.ai_dir).len() == 1);
    // Done on spaces by a tap: refused, the keyboard is back
    let mut s = open_type(&f, 1);
    ask_sheet_draw(&mut s, &mut a, r);
    s.kb.text.set_bytes(b"  ");
    check!(keyboard_key_rect(&s.kb, KB_KEY_DONE, &mut kr));
    check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::Toast("Type a prompt first".into()));
    check!(s.kb.open && probe(&s, "view") == "type");
    // the keyboard's Cancel goes back to the main view
    ask_sheet_draw(&mut s, &mut a, r);
    check!(keyboard_key_rect(&s.kb, KB_KEY_CANCEL, &mut kr));
    check!(tap_at(&mut a, &mut s, kr.x + kr.w / 2, kr.y + kr.h / 2) == AskResult::Changed && probe(&s, "view") == "main");
}

fn sheet_offers_digest_level_only_on_books() {
    // three document pages: no book at the default 60, so the Context row is what it was
    let f = fx("digest-short", true, true);
    let mut s = open(&f, 3);
    check!(taps(&mut s, "context", 4) == ["section", "whole-book", "nearby", "section"]);
    check!(ask_sheet_set(&mut s, "context", "digest") == AskResult::None && probe(&s, "context") == "section");
    // with digest_min_pages at 3 the notebook is a book: Digest sits between Section and Whole book
    let f = fx("digest-book", true, true);
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\n[price gemini-3.1-flash-lite]\ninput_per_m = 1000\noutput_per_m = 1000\n").unwrap();
    let mut s = open(&f, 3);
    check!(taps(&mut s, "context", 5) == ["section", "digest", "whole-book", "nearby", "section"]);
    check!(ask_sheet_set(&mut s, "context", "nearby") == AskResult::Changed);
    let nearby_line = probe(&s, "line");
    check!(ask_sheet_set(&mut s, "context", "digest") == AskResult::Changed && probe(&s, "context") == "digest");
    check!(probe(&s, "rows.context") == "Context: Nearby pages + book digest");
    // the estimate adds the chapters not built yet (a plan file the child wrote: pages 1-2 are one chapter)
    let line = probe(&s, "line");
    check!(line.starts_with('~') && line != nearby_line);
    check!(ask_sheet_set(&mut s, "context", "nearby") == AskResult::Changed && probe(&s, "line") == nearby_line);
    // once the chapter is built nothing is added; Digest at the first chapter adds nothing either
    std::fs::create_dir_all(f.env.ai_dir.join("digests/plans")).unwrap();
    std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), "key = nb-spain\nbook = 1\ndoc_pages = 3\nchapter = 1-2 1 A\nchapter = 3-3 0 B\n").unwrap();
    let mut s = open(&f, 3);
    ask_sheet_set(&mut s, "context", "nearby");
    let nearby_line = probe(&s, "line");
    ask_sheet_set(&mut s, "context", "digest");
    check!(probe(&s, "line") == nearby_line);
    std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), "key = nb-spain\nbook = 1\ndoc_pages = 3\nchapter = 1-2 0 A\nchapter = 3-3 0 B\n").unwrap();
    let mut s = open(&f, 3);
    ask_sheet_set(&mut s, "context", "digest");
    check!(probe(&s, "line") != nearby_line);
    let mut s = open(&f, 0);
    ask_sheet_set(&mut s, "context", "nearby");
    let first = probe(&s, "line");
    ask_sheet_set(&mut s, "context", "digest");
    check!(probe(&s, "line") == first);
    // a query that asks for Digest in queries.ini gets it on a book, and Nearby on a short notebook
    std::fs::write(f.env.ai_dir.join("queries.ini"), "[dig]\ncontext = digest\nprompt = x\n").unwrap();
    let s = open(&f, 3);
    check!(probe(&s, "query") == "dig" && probe(&s, "context") == "digest");
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 60\n").unwrap();
    let s = open(&f, 3);
    check!(probe(&s, "query") == "dig" && probe(&s, "context") == "nearby");
}

fn sheet_book_rows_only_on_books() {
    use grimoire::digest_job::{DigestKind, DigestRequest};
    // three document pages: no book at the default 60, so no Book rows, and their controls do nothing
    let f = fx("book-short", true, true);
    let mut s = open(&f, 3);
    check!(probe(&s, "book") == "hidden" && probe(&s, "rows.build") == "(none)");
    for k in ["book.recap", "book.outline", "book.build", "book.split", "book.use", "book.discard"] {
        check!(ask_sheet_set(&mut s, k, "") == AskResult::None && s.open);
    }
    // a book: the rows say what is built and what the rest costs
    let f = fx("book-rows", true, true);
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\n").unwrap();
    let s = open(&f, 3);
    check!(probe(&s, "book") == "shown" && probe(&s, "book.proposal") == "no");
    // (no plan file yet: nothing built, the chunks a plan would make: one at the default 20 pages)
    check!(probe(&s, "rows.build") == "Build digest (0 of 1 built \u{b7} ~1\u{a2})");
    check!(probe(&s, "rows.split") == "Find chapters with Gemini (~1\u{a2})");
    std::fs::create_dir_all(f.env.ai_dir.join("digests/plans")).unwrap();
    let plan = |built: bool, split: bool| {
        let flag = if built { 1 } else { 0 };
        std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), format!("key = nb-spain\nbook = 1\ndoc_pages = 3\n{}chapter = 1-2 1 A\nchapter = 3-3 {flag} B\n", if split { "split = proposed\n" } else { "" })).unwrap();
    };
    plan(false, false);
    let mut s = open(&f, 3);
    check!(probe(&s, "rows.build") == "Build digest (1 of 2 built \u{b7} ~1\u{a2})");
    // each tap names its request: the page asked from, and the chapters to build first (before this one's)
    let at = f.nb.page_ids[3];
    let want = |kind: DigestKind, upto: u32| AskResult::Digest(DigestRequest { nb_id: "spain".into(), kind, upto_pdf_page: upto, auto: false });
    check!(ask_sheet_set(&mut s, "book.outline", "") == want(DigestKind::Outline, 0) && probe(&s, "state") == "closed");
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "book.recap", "") == want(DigestKind::Recap { at_page_id: at }, 2) && probe(&s, "state") == "closed");
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "book.build", "") == want(DigestKind::All, u32::MAX));
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "book.split", "") == want(DigestKind::Split { at_page_id: at }, 0));
    // with no proposal there is nothing to use or discard
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "book.use", "") == AskResult::None && ask_sheet_set(&mut s, "book.discard", "") == AskResult::None && s.open);
    // every chapter built: the Build row is off
    plan(true, false);
    let mut s = open(&f, 3);
    check!(probe(&s, "rows.build") == "Build digest (2 of 2 built)" && ask_sheet_set(&mut s, "book.build", "") == AskResult::None && s.open);
    // a proposal: Use these chapters and Discard appear
    plan(true, true);
    let mut s = open(&f, 3);
    check!(probe(&s, "book.proposal") == "yes");
    check!(ask_sheet_set(&mut s, "book.use", "") == want(DigestKind::AcceptSplit, 0));
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "book.discard", "") == want(DigestKind::DiscardSplit, 0));
    // the Book rows are the main view's alone
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "type", "") == AskResult::Changed && probe(&s, "view") == "type" && probe(&s, "book") == "hidden");
    check!(ask_sheet_set(&mut s, "book.recap", "") == AskResult::None && s.open);
    // the month's budget: a tap that would cost more than what is left says so and the sheet stays
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\n[price gemini-3.1-flash-lite]\ninput_per_m = 5000\noutput_per_m = 5000\n").unwrap();
    let mut s = open(&f, 3);
    check!(ask_sheet_set(&mut s, "book.recap", "") == AskResult::Toast("Digest: monthly limit reached".into()) && s.open);
    check!(ask_sheet_set(&mut s, "book.split", "") == AskResult::Toast("Digest: monthly limit reached".into()));
    // (the outline, using and discarding cost nothing)
    check!(ask_sheet_set(&mut s, "book.outline", "") == want(DigestKind::Outline, 0));
    // layout: on a 1860 x 2480 screen the card, with the proposal's row too, fits, each control a finger's size
    ui_init(300.0);
    check!(font_init() == 0);
    let mut a = App { dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    a.w = 1860;
    a.h = 2480;
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\n").unwrap();
    plan(false, true);
    let mut s = open(&f, 3);
    ask_sheet_layout(&mut s, 1860, 2480);
    let mut ys = Vec::new();
    for n in ["query", "type", "book.recap", "book.outline", "book.build", "book.split", "book.auto", "book.use", "book.discard", "cancel", "ask"] {
        match ask_sheet_control_point(&s, n) {
            Some((x, y)) => ys.push((n, x as i32, y as i32)),
            None => check!(false),
        }
    }
    let card = ask_sheet_draw(&mut s, &mut a, Rect::new(0, 0, 1860, 2480));
    check!(card.y >= 0 && card.y + card.h <= 2480);
    let y = |n: &str| ys.iter().find(|t| t.0 == n).map_or(0, |t| t.2);
    let x = |n: &str| ys.iter().find(|t| t.0 == n).map_or(0, |t| t.1);
    let mm8 = mm_to_px(8.0, 300.0) as i32;
    check!(y("book.recap") > y("type") && y("book.build") - y("book.recap") >= mm8 && y("book.split") - y("book.build") >= mm8 && y("book.auto") - y("book.split") >= mm8 && y("book.use") - y("book.auto") >= mm8);
    check!(y("book.recap") == y("book.outline") && x("book.outline") - x("book.recap") >= mm8 * 4);
    check!(y("cancel") - y("book.use") >= mm8 && y("book.use") == y("book.discard"));
    // a real tap on a Book row, as a finger lands on it
    check!(tap_ctl(&mut a, &mut s, "book.outline") == want(DigestKind::Outline, 0) && probe(&s, "state") == "closed");
    // no proposal: the layout has no Use / Discard
    plan(true, false);
    let mut s = open(&f, 3);
    ask_sheet_layout(&mut s, 1860, 2480);
    check!(ask_sheet_control_point(&s, "book.use").is_none() && ask_sheet_control_point(&s, "book.recap").is_some());
    ask_sheet_draw(&mut s, &mut a, Rect::new(0, 0, 1860, 2480));
    // with every chapter built the Build row has no hit, as a disabled Ask has none
    check!(ask_sheet_control_point(&s, "book.build").is_none());
}

fn book_auto_row_flips_and_persists() {
    use grimoire::digest_job::digest_auto_off;
    let f = fx("book-auto", true, true);
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\n").unwrap();
    std::fs::create_dir_all(f.env.ai_dir.join("digests/plans")).unwrap();
    std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), "key = nb-spain\nbook = 1\ndoc_pages = 3\nchapter = 1-2 1 A\nchapter = 3-3 0 B\n").unwrap();
    let mut s = open(&f, 3);
    check!(probe(&s, "book.auto") == "on" && probe(&s, "rows.auto") == "Auto digest: On");
    check!(ask_sheet_set(&mut s, "book.auto", "") == AskResult::Changed && s.open);
    check!(probe(&s, "book.auto") == "off" && probe(&s, "rows.auto") == "Auto digest: Off");
    check!(digest_auto_off(&f.env, &f.nb));
    let mut s2 = open(&f, 3);
    check!(probe(&s2, "book.auto") == "off");
    check!(ask_sheet_set(&mut s2, "book.auto", "") == AskResult::Changed && probe(&s2, "book.auto") == "on");
    check!(!digest_auto_off(&f.env, &f.nb));
    // off for every book: the row says so and does nothing
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\ndigest_auto = off\n").unwrap();
    let mut s = open(&f, 3);
    check!(probe(&s, "book.auto") == "all-off" && probe(&s, "rows.auto") == "Auto digest: Off (all books)");
    check!(ask_sheet_set(&mut s, "book.auto", "") == AskResult::None && s.open);
    ask_sheet_layout(&mut s, 1860, 2480);
    check!(ask_sheet_control_point(&s, "book.auto").is_none());
    // not a book: no row
    let g = fx("book-auto-short", true, true);
    let s = open(&g, 3);
    check!(probe(&s, "book.auto") == "(none)");
}

fn book_auto_without_a_plan_toasts() {
    let f = fx("book-auto-noplan", true, true);
    std::fs::write(f.env.ai_dir.join("settings.ini"), "digest_min_pages = 3\n").unwrap();
    let mut s = open(&f, 3);
    check!(probe(&s, "book.auto") == "on");
    check!(ask_sheet_set(&mut s, "book.auto", "") == AskResult::Toast("Try again in a moment: the book is still being prepared".into()));
    check!(s.open && probe(&s, "book.auto") == "on");
}

/// A sheet and an app for tapping, with the screen drawn once. // fork: Ask
fn tap_app() -> App {
    ui_init(300.0);
    check!(font_init() == 0);
    let mut a = App { dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    a.w = 1860;
    a.h = 2480;
    a
}

fn query_tap_opens_list() {
    let f = fx("query-list", true, true);
    let mut a = tap_app();
    let r = Rect::new(0, 0, 1860, 2480);
    let mut s = open(&f, 0);
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed);
    check!(probe(&s, "view") == "queries" && probe(&s, "queries.page") == "0" && probe(&s, "line") == "");
    ask_sheet_draw(&mut s, &mut a, r);
    for i in 0..7 {
        check!(ask_sheet_control_point(&s, &format!("queries.{i}")).is_some());
    }
    check!(ask_sheet_control_point(&s, "queries.7").is_none() && ask_sheet_control_point(&s, "queries.more").is_none());
    check!(ask_sheet_control_point(&s, "cancel").is_some() && ask_sheet_control_point(&s, "ask").is_none());
    // choosing one: its own rows
    check!(ask_sheet_set(&mut s, "web", "on") == AskResult::None);
    check!(tap_ctl(&mut a, &mut s, "queries.3") == AskResult::Changed);
    check!(probe(&s, "view") == "main" && probe(&s, "query") == "quiz-me");
    let (pages, web) = (probe(&s, "pages"), probe(&s, "web"));
    // the current query's row: back to the main card, unchanged
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed);
    ask_sheet_set(&mut s, "queries.3", "");
    check!(probe(&s, "view") == "main" && probe(&s, "query") == "quiz-me" && probe(&s, "pages") == pages && probe(&s, "web") == web);
    // Cancel from the list leaves the query as it was
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed && probe(&s, "view") == "queries");
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "cancel") == AskResult::Changed);
    check!(probe(&s, "view") == "main" && probe(&s, "query") == "quiz-me");
    // the set key still cycles
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::Changed && probe(&s, "view") == "main" && probe(&s, "query") != "quiz-me");
}

fn query_list_pages() {
    let f = fx("query-pages", true, true);
    for i in 0..5 {
        my_preset_save(&f.env.ai_dir, &format!("Mine {i}"), &format!("Explain {i}")).unwrap();
    }
    let mut a = tap_app();
    let r = Rect::new(0, 0, 1860, 2480);
    let mut s = open(&f, 0);
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed);
    ask_sheet_draw(&mut s, &mut a, r);
    for i in 0..9 {
        check!(ask_sheet_control_point(&s, &format!("queries.{i}")).is_some());
    }
    check!(ask_sheet_control_point(&s, "queries.9").is_none() && ask_sheet_control_point(&s, "queries.more").is_some());
    check!(probe(&s, "line") == "Page 1 of 2");
    check!(tap_ctl(&mut a, &mut s, "queries.more") == AskResult::Changed && probe(&s, "queries.page") == "1");
    ask_sheet_draw(&mut s, &mut a, r);
    for i in 9..12 {
        check!(ask_sheet_control_point(&s, &format!("queries.{i}")).is_some());
    }
    check!(ask_sheet_control_point(&s, "queries.0").is_none() && ask_sheet_control_point(&s, "queries.12").is_none());
    check!(probe(&s, "line") == "Page 2 of 2");
    check!(tap_ctl(&mut a, &mut s, "queries.more") == AskResult::Changed && probe(&s, "queries.page") == "0");
    check!(probe(&s, "line") == "Page 1 of 2");
    // an own preset on the second page: chosen, with its Delete button
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "queries.more") == AskResult::Changed);
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "queries.10") == AskResult::Changed && probe(&s, "view") == "main");
    check!(probe(&s, "query").starts_with("my-"));
    ask_sheet_draw(&mut s, &mut a, r);
    check!(ask_sheet_control_point(&s, "delete").is_some());
    // opening the list again starts on the chosen query's page
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed && probe(&s, "queries.page") == "1");
}

fn query_list_after_own_preset_delete() {
    let f = fx("query-delete", true, true);
    assert_eq!(my_preset_save(&f.env.ai_dir, "Simple", "Explain simply").unwrap(), "my-simple");
    let mut a = tap_app();
    let r = Rect::new(0, 0, 1860, 2480);
    let mut s = open(&f, 0);
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed);
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "queries.7") == AskResult::Changed && probe(&s, "query") == "my-simple");
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "delete") == AskResult::Changed);
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "confirm") == AskResult::Changed && probe(&s, "view") == "main");
    ask_sheet_draw(&mut s, &mut a, r);
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::Changed && probe(&s, "view") == "queries");
    ask_sheet_draw(&mut s, &mut a, r);
    check!(ask_sheet_control_point(&s, "queries.6").is_some() && ask_sheet_control_point(&s, "queries.7").is_none());
    check!(tap_ctl(&mut a, &mut s, "queries.0") == AskResult::Changed && probe(&s, "query") == "explain-marks");
}

#[cfg(feature = "sim")]
fn query_tap_with_one_query_does_nothing() {
    let f = fx("query-one", true, true);
    let mut s = open(&f, 0);
    check!(ask_sheet_keep_only(&mut s, "quiz-me"));
    check!(ask_sheet_set(&mut s, "query", "") == AskResult::None && probe(&s, "view") == "main");
    // (the tap itself)
    let mut a = tap_app();
    ask_sheet_draw(&mut s, &mut a, Rect::new(0, 0, 1860, 2480));
    check!(tap_ctl(&mut a, &mut s, "query") == AskResult::None && probe(&s, "view") == "main");
}

#[test]
fn test_ask_sheet() {
    // The simulator build (--features sim) presents a tap's press feedback into the display's own buffer, which
    // is empty until the display is open (headless here): taps_and_the_keyboard would index into nothing.
    std::env::set_var("GRIMOIRE_SCRIPT", "/dev/null");
    let (mut dw, mut dh, mut ddpi) = (0, 0, 0.0);
    let _ = display_open(&mut dw, &mut dh, &mut ddpi);
    run!(defaults_and_resets);
    run!(rows_skip_what_cannot_work);
    run!(sheet_offers_digest_level_only_on_books);
    run!(sheet_book_rows_only_on_books);
    run!(book_auto_row_flips_and_persists);
    run!(book_auto_without_a_plan_toasts);
    run!(ask_is_off_when_it_cannot_run);
    run!(the_cost_line_and_the_request);
    run!(box_row_starts_box_mode);
    run!(new_box_picks_handwritten);
    run!(count_line_ignores_boxes_of_missing_pages);
    run!(own_preset_delete_confirms);
    run!(box_menu_actions);
    run!(save_card_saves_preset);
    run!(views_lay_out_and_draw);
    run!(taps_and_the_keyboard);
    run!(type_row_opens_type_view);
    run!(type_view_asks_with_text);
    run!(type_view_refuses_empty);
    run!(type_view_respects_cap);
    run!(type_view_waits_for_a_running_job);
    run!(type_view_saves_preset_when_toggled);
    run!(type_cancel_returns_to_main);
    run!(query_tap_opens_list);
    run!(query_list_pages);
    run!(query_list_after_own_preset_delete);
    #[cfg(feature = "sim")]
    run!(query_tap_with_one_query_does_nothing);
    run!(type_view_lays_out_and_takes_taps);
    display_close();
    std::env::remove_var("GRIMOIRE_SCRIPT");
    done();
}

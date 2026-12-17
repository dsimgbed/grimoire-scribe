//! Coach feedback (docs/superpowers/specs/2026-12-15-coach-feedback-to-scribe-design.md §5): the
//! feedback file's parser and validator.

mod testlib;
use grimoire::coach_feedback::*;
use testlib::*;

fn remark(heading: &str, body: &str) -> String {
    format!(
        r#"{{"page":3,"page_id":41,"box":[173,161,255,923],"quote":"Countering false info","heading":"{heading}","body_md":"{body}"}}"#
    )
}

fn file(notebook_id: &str, schema: u32, remarks: &str) -> String {
    format!(
        r#"{{"schema":{schema},"notebook_id":"{notebook_id}","notebook":"Digital Surveillance","sent_at":"2026-12-14T10:48:20Z","page_order":[12,13,41,42],"title":"Coach: Stage 2a brainstorm","remarks":[{remarks}]}}"#
    )
}

fn good() -> String {
    file("20261209-155313-8680", 1, &remark("Same bucket as deepfakes", "Light **Markdown**.\\n- a\\n- b"))
}

fn parses_spec_example() {
    let f = feedback_parse(good().as_bytes()).expect("spec example parses");
    check!(f.notebook_id == "20261209-155313-8680");
    check!(f.notebook == "Digital Surveillance");
    check!(f.sent_at == "2026-12-14T10:48:20Z");
    check!(f.title == "Coach: Stage 2a brainstorm");
    check!(f.page_order == vec![12, 13, 41, 42]);
    check!(f.remarks.len() == 1);
    let r = &f.remarks[0];
    check!(r.page == 3);
    check!(r.page_id == 41);
    check!(r.box_k == [161, 173, 923, 255]);
    check!(r.quote == "Countering false info");
    check!(r.heading == "Same bucket as deepfakes");
    check!(r.body_md == "Light **Markdown**.\n- a\n- b");
}

fn page_numbers_are_exact_u32() {
    let with = |page_id: &str, order: &str| {
        let r = format!(r#"{{"page":3,"page_id":{page_id},"box":[173,161,255,923],"quote":"q","heading":"h","body_md":"b"}}"#);
        let f = file("nb1", 1, &r).replace("[12,13,41,42]", order);
        feedback_parse(f.as_bytes())
    };
    check!(with("4294967295", "[12,13,41,42]").is_ok_and(|f| f.remarks[0].page_id == u32::MAX));
    check!(with("4294967296", "[12,13,41,42]").is_err());
    check!(with("2147483648", "[12,13,41,42]").is_ok_and(|f| f.remarks[0].page_id == 2_147_483_648));
    check!(with("-1", "[12,13,41,42]").is_err());
    check!(with("41.0", "[12,13,41,42]").is_err());
    check!(with("4.1e1", "[12,13,41,42]").is_err());
    check!(with("41", "[12,13,41,4294967295]").is_ok_and(|f| f.page_order[3] == u32::MAX));
    check!(with("41", "[12,13,41,4294967296]").is_err());
    check!(with("41", "[12,13,41,-2]").is_err());
    check!(with("41", "[12,13,41,2.5]").is_err());
}

/// What css-hq's CLI writes (`css_hq.feedback.render`: indent 2, ensure_ascii off, trailing newline), shared with
/// the Python side's tests of the same file.
fn cli_fixture_parses() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/coach/cli_render.feedback.json");
    let bytes = std::fs::read(&path).unwrap();
    check!(bytes.ends_with(b"}\n") && bytes.starts_with(b"{\n  \"schema\": 1,"));
    let f = feedback_parse(&bytes).expect("the CLI's own output parses");
    check!(f.notebook_id == "20261209-155313-8680");
    check!(f.notebook == "Surveillance \u{2014} \u{e9}");
    check!(f.sent_at == "2026-12-14T10:48:20Z");
    check!(f.title == "Coach: Stage 2a brainstorm \u{2014} \u{e9}");
    check!(f.page_order == vec![12, 13, 41, u32::MAX]);
    check!(f.remarks.len() == 2);
    let (a, b) = (&f.remarks[0], &f.remarks[1]);
    check!(a.page == 3 && a.page_id == 41 && a.box_k == [161, 173, 923, 255]);
    check!(a.quote == "Countering false info" && a.heading == "M\u{ea}me bucket \u{2014} deepfakes");
    check!(a.body_md == "Light **Markdown**.\n\t- a: \u{e9} \u{2014} ok\n\t- b");
    check!(b.page == 4 && b.page_id == u32::MAX && b.box_k == [20, 10, 400, 300]);
    check!(b.quote.is_empty());
    check!(b.heading == "\u{67e}\u{69a}\u{62a}\u{648} note");
    check!(b.body_md == "A drawing: \u{67e}\u{69a}\u{62a}\u{648} means Pashto.\nLast line.");
}

fn box_conversion() {
    check!(box_to_k([173, 161, 255, 923]) == Some([161, 173, 923, 255]));
    check!(box_to_k([0, 0, 1000, 1000]) == Some([0, 0, 1000, 1000]));
    check!(box_to_k([255, 161, 173, 923]).is_none()); // ymin > ymax
    check!(box_to_k([10, 20, 10, 30]).is_none()); // empty height
    check!(box_to_k([10, 20, 30, 20]).is_none()); // empty width
    check!(box_to_k([-1, 0, 10, 10]).is_none());
    check!(box_to_k([0, 0, 1001, 10]).is_none());
}

fn rejects_bad_box() {
    let bad = |b: &str| {
        let r = format!(r#"{{"page":3,"page_id":41,"box":{b},"quote":"q","heading":"h","body_md":"b"}}"#);
        feedback_parse(file("nb1", 1, &r).as_bytes()).is_err()
    };
    check!(bad("[255,161,173,923]"));
    check!(bad("[173,161,255,1001]"));
    check!(bad("[173,161,1001,923]"));
    check!(bad("[-1,161,255,923]"));
    check!(bad("[173,161,255]"));
    check!(bad("[173,161,255,923,1]"));
    check!(bad(r#"["a",161,255,923]"#));
    check!(bad("5"));
}

fn rejects_too_many_remarks() {
    let n = |k: usize| vec![remark("h", "b"); k].join(",");
    check!(feedback_parse(file("nb1", 1, &n(REMARKS_MAX)).as_bytes()).is_ok());
    check!(feedback_parse(file("nb1", 1, &n(REMARKS_MAX + 1)).as_bytes()).is_err());
    check!(feedback_parse(file("nb1", 1, "").as_bytes()).is_ok()); // none is allowed
}

fn rejects_long_text() {
    let ok = |h: usize, b: usize| {
        let r = remark(&"h".repeat(h), &"b".repeat(b));
        feedback_parse(file("nb1", 1, &r).as_bytes()).is_ok()
    };
    check!(ok(HEADING_MAX, BODY_MAX));
    check!(!ok(HEADING_MAX + 1, 5));
    check!(!ok(5, BODY_MAX + 1));
    // the caps are in characters, not bytes
    let r = remark(&"é".repeat(HEADING_MAX), &"é".repeat(BODY_MAX));
    check!(feedback_parse(file("nb1", 1, &r).as_bytes()).is_ok());
}

fn rejects_bad_notebook_id() {
    for id in ["../x", "", "a/b", "a\\\\b", "x..y"] {
        check!(feedback_parse(file(id, 1, &remark("h", "b")).as_bytes()).is_err());
    }
    check!(feedback_parse(file("20261209-155313-8680", 1, &remark("h", "b")).as_bytes()).is_ok());
}

fn rejects_oversize() {
    let mut bytes = good().into_bytes();
    // pad with trailing whitespace to exactly the cap, then one over
    bytes.resize(FEEDBACK_MAX_BYTES as usize, b' ');
    check!(feedback_parse(&bytes).is_ok());
    bytes.push(b' ');
    check!(bytes.len() == 262_145);
    check!(feedback_parse(&bytes).is_err());
}

fn rejects_other_schema() {
    check!(feedback_parse(file("nb1", 2, &remark("h", "b")).as_bytes()).is_err());
    check!(feedback_parse(file("nb1", 0, &remark("h", "b")).as_bytes()).is_err());
    let no_schema = good().replacen(r#""schema":1,"#, "", 1);
    check!(feedback_parse(no_schema.as_bytes()).is_err());
}

fn rejects_malformed() {
    check!(feedback_parse(b"").is_err());
    check!(feedback_parse(b"not json").is_err());
    check!(feedback_parse(b"[]").is_err());
    check!(feedback_parse(good().replacen(r#""page":3"#, r#""page":0"#, 1).as_bytes()).is_err());
    check!(feedback_parse(good().replacen(r#""page_id":41"#, r#""page_id":-1"#, 1).as_bytes()).is_err());
    check!(feedback_parse(good().replacen("[12,13,41,42]", r#"[12,"x"]"#, 1).as_bytes()).is_err());
    check!(feedback_parse(good().replacen(r#""remarks":["#, r#""remarks_x":["#, 1).as_bytes()).is_err());
}

fn feedback_blob_names() {
    check!(is_feedback_blob("feedback/x.feedback.json"));
    check!(is_feedback_blob("feedback/20261209-155313-8680-20261215T101500.FEEDBACK.JSON"));
    check!(!is_feedback_blob("feedback/x.json"));
    check!(!is_feedback_blob("done/feedback/x.feedback.json"));
    check!(!is_feedback_blob("x.pdf"));
    check!(!is_feedback_blob("x.feedback.json"));
    check!(!is_feedback_blob("feedback/.feedback.json"));
    check!(!is_feedback_blob("feedback/sub/x.feedback.json"));
}

// ---- the store ----

use grimoire::ai_answers::{answers_load, answers_load_file, answers_save, answers_save_file, MarkItem, NotebookAnswers};
use grimoire::ai_job::PendingInsert;
use std::path::{Path, PathBuf};

/// A fresh empty dir of its own under the test tmp.
fn store_dir(name: &str) -> PathBuf {
    let d = Path::new(&tl_tmp()).join(format!("coach-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mark(n: u32, page_id: u32, answer_page_id: u32) -> MarkItem {
    MarkItem { n, page_id, box_k: [10, 20, 300, 400], answer_page_id, quote: "a; quote, with = separators".to_string() }
}

fn queued(stamp: &str, nb_id: &str, png_dir: &Path) -> Queued {
    Queued {
        stamp: stamp.to_string(),
        nb_id: nb_id.to_string(),
        notebook: "Digital Surveillance".to_string(),
        page_order: vec![12, 13, 41, 42],
        inserts: vec![
            PendingInsert { after_page_id: 41, png: png_dir.join("0.png"), name: "Coach: same bucket".to_string(), bg_key: Some(0xdead_beef), items: vec![mark(1, 41, 0), mark(2, 41, 0)] },
            PendingInsert { after_page_id: 41, png: png_dir.join("1.png"), name: "Coach: same bucket (2)".to_string(), bg_key: None, items: Vec::new() },
        ],
        remarks: 2,
    }
}

fn queue_round_trip() {
    let dir = store_dir("queue");
    let nb = "20261209-155313-8680";
    let pdir = dir.join("pending").join(format!("{nb}-20261215T101500"));
    let q1 = queued("20261215T101500", nb, &pdir);
    let q0 = queued("20261214T080000", nb, &dir.join("pending").join(format!("{nb}-20261214T080000")));
    let other = queued("20261213T000000", "other-nb", &dir.join("pending").join("other-nb-20261213T000000"));
    check!(queue_write(&dir, &q1) == 0);
    check!(queue_write(&dir, &q0) == 0);
    check!(queue_write(&dir, &other) == 0);
    check!(dir.join("pending").join(format!("{nb}-20261215T101500.result")).is_file());
    // oldest first, and only this notebook's
    check!(queue_list(&dir, nb) == vec![q0.clone(), q1.clone()]);
    check!(queue_list(&dir, "other-nb") == vec![other.clone()]);
    check!(queue_list(&dir, "no-such").is_empty());
    check!(queue_list(&dir.join("nowhere"), nb).is_empty());
    // a write again replaces it
    let mut q1b = q1.clone();
    q1b.remarks = 5;
    check!(queue_write(&dir, &q1b) == 0);
    check!(queue_list(&dir, nb) == vec![q0.clone(), q1b.clone()]);
    // drop removes the result and the png dir, and nothing else
    std::fs::create_dir_all(&pdir).unwrap();
    std::fs::write(pdir.join("0.png"), b"x").unwrap();
    queue_drop(&dir, &q1b);
    check!(!pdir.exists());
    check!(queue_list(&dir, nb) == vec![q0.clone()]);
    check!(queue_list(&dir, "other-nb") == vec![other]);
    queue_drop(&dir, &q1b); // again: nothing to do
    check!(feedback_dir(Path::new("/a/send")) == Path::new("/a/send/feedback"));
}

fn marks_round_trip() {
    let dir = store_dir("marks");
    let nb = "20261209-155313-8680";
    let mut a = NotebookAnswers::default();
    a.items.push(mark(1, 41, 77));
    a.answer_pages.insert(77, 41);
    a.pictures.insert(77);
    a.next_n = 2;
    check!(marks_save(&dir, nb, "20261215T101500", &a) == 0);
    check!(dir.join("marks").join(nb).join("20261215T101500.ini").is_file());
    let all = marks_all(&dir, nb);
    check!(all.len() == 1 && all[0] == a);
    check!(is_feedback_picture(&dir, nb, 77));
    check!(!is_feedback_picture(&dir, nb, 78));
    check!(!is_feedback_picture(&dir, "other-nb", 77));
    check!(marks_all(&dir, "other-nb").is_empty());
    // a second feedback file's marks are another state; numbers restart per file
    let mut b = NotebookAnswers::default();
    b.items.push(mark(1, 42, 90));
    b.pictures.insert(90);
    b.next_n = 2;
    check!(marks_save(&dir, nb, "20261216T000000", &b) == 0);
    let all = marks_all(&dir, nb);
    check!(all.len() == 2 && all.contains(&a) && all.contains(&b));
    check!(is_feedback_picture(&dir, nb, 90));
    // never in Ask's answers dir
    check!(!dir.join("answers").exists());
}

fn answers_file_pair_matches_old() {
    let dir = store_dir("pair");
    let mut a = NotebookAnswers::default();
    a.items.push(mark(1, 41, 77));
    a.fingerprints.insert(41, 0xabc);
    a.answer_pages.insert(77, 41);
    a.pictures.insert(77);
    a.continuations.insert(78);
    a.digest_pages.insert(79, "recap".to_string());
    a.stats.insert(41, (12, 34));
    a.next_n = 2;
    check!(answers_save(&dir, "nb-pair", &a) == 0);
    let path = dir.join("answers/nb-pair.ini");
    let mut loaded = answers_load_file(&path);
    check!(loaded == { let mut b = answers_load(&dir, "nb-pair"); b.prompts = loaded.prompts.clone(); b });
    // the by-path save writes the same bytes
    let path2 = dir.join("elsewhere/x.ini");
    check!(answers_save_file(&path2, &loaded) == 0);
    check!(std::fs::read(&path).unwrap() == std::fs::read(&path2).unwrap());
    loaded.prompts = a.prompts.clone();
    check!(loaded == a);
    check!(answers_load_file(&dir.join("missing.ini")) == NotebookAnswers::default());
}

fn store_refuses_bad_ids() {
    let dir = store_dir("bad");
    let pdir = dir.join("pending").join("x");
    let a = NotebookAnswers::default();
    let bad = ["", ".", "..", "a/b", "a\\b", "../evil", "a..b", "a\0b", "a\nb", "a\tb", "a\u{7f}b", "/abs"];
    for id in bad {
        let q = queued("20261215T101500", id, &pdir);
        check!(queue_write(&dir, &q) == -1);
        check!(queue_list(&dir, id).is_empty());
        queue_drop(&dir, &q);
        check!(marks_save(&dir, id, "20261215T101500", &a) == -1);
        check!(marks_save(&dir, "nb", id, &a) == -1);
        check!(marks_all(&dir, id).is_empty());
        check!(!is_feedback_picture(&dir, id, 1));
        let q = queued(id, "nb", &pdir);
        check!(queue_write(&dir, &q) == -1);
        queue_drop(&dir, &q);
    }
    // nothing was made, inside or outside the store
    check!(!dir.join("pending").exists() && !dir.join("marks").exists());
    check!(std::fs::read_dir(&dir).unwrap().count() == 0);
    check!(!dir.parent().unwrap().join("evil.ini").exists());
}

// ---- Fetch picks feedback up ----

use grimoire::github_fetch::{fetch_pick, TreeBlob};

fn blob(path: &str, sha: &str, size: u64) -> TreeBlob {
    TreeBlob { path: path.to_string(), sha: sha.to_string(), size, mode: "100644".to_string() }
}

fn pick_routes_feedback() {
    let blobs = vec![
        blob("to-kindle/a.pdf", "aaa", 100),
        blob("to-kindle/feedback/n-1.feedback.json", "fb1", 300),
        blob("to-kindle/done/feedback/n-0.feedback.json", "fb0", 300),
        blob("to-kindle/feedback/n-2.feedback.json", "fb2", 300),
        blob("to-kindle/feedback/notes.txt", "fb3", 5),
        blob("to-kindle/Readings/feedback/n-9.feedback.json", "fb9", 300),
    ];
    let (picks, left, fb) = fetch_pick(&blobs, "to-kindle/", &["fb2".to_string()]);
    check!(picks.len() == 1 && picks[0].blob.path == "to-kindle/a.pdf");
    check!(fb.len() == 1 && fb[0].path == "to-kindle/feedback/n-1.feedback.json");
    // one fetched before still sits there: its move is due again
    check!(left.len() == 1 && left[0].path == "to-kindle/feedback/n-2.feedback.json");
}

fn rm(page: u32, page_id: u32, heading: &str, body: &str, box_k: [u16; 4]) -> Remark {
    Remark { page, page_id, box_k, quote: format!("quote of {heading}"), heading: heading.to_string(), body_md: body.to_string() }
}

fn fb_of(page_order: Vec<u32>, title: &str, remarks: Vec<Remark>) -> Feedback {
    Feedback { notebook_id: "nb1".into(), notebook: "Digital Surveillance".into(), sent_at: "2026-12-14T10:48:20Z".into(), page_order, title: title.into(), remarks }
}

const STAMP: &str = "20261215T101500";

fn is_png(p: &Path) -> bool {
    std::fs::read(p).is_ok_and(|b| b.starts_with(b"\x89PNG"))
}

fn prepare_groups_and_numbers() {
    let dir = store_dir("prepare");
    let fb = fb_of(
        vec![12, 13, 41],
        "Coach: Stage 2a brainstorm",
        vec![
            rm(3, 41, "First on 41", "Body **one**.", [10, 20, 300, 400]),
            rm(1, 12, "On twelve", "Body two.", [1, 2, 3, 4]),
            rm(3, 41, "Second on 41", "- a\n- b", [500, 600, 700, 800]),
        ],
    );
    let q = feedback_prepare(&dir, &fb, STAMP, (620, 826), 100.0).expect("prepares");
    check!(q.stamp == STAMP && q.nb_id == "nb1" && q.notebook == "Digital Surveillance");
    check!(q.page_order == vec![12, 13, 41] && q.remarks == 3);
    check!(q.inserts.len() == 2);
    // page order first (12, then 41), numbered 1..n across the file; within a page, file order
    let (a, b) = (&q.inserts[0], &q.inserts[1]);
    check!(a.after_page_id == 12 && b.after_page_id == 41);
    check!(a.name == "Coach: Stage 2a brainstorm" && b.name == "Coach: Stage 2a brainstorm");
    check!(a.items.len() == 1 && a.items[0].n == 1 && a.items[0].page_id == 12);
    check!(a.items[0].box_k == [1, 2, 3, 4] && a.items[0].answer_page_id == 0 && a.items[0].quote == "quote of On twelve");
    check!(b.items.iter().map(|m| m.n).collect::<Vec<_>>() == vec![2, 3]);
    check!(b.items.iter().all(|m| m.page_id == 41 && m.answer_page_id == 0));
    check!(b.items[0].box_k == [10, 20, 300, 400] && b.items[1].box_k == [500, 600, 700, 800]);
    check!(b.items[1].quote == "quote of Second on 41");
    // the pictures are in pending/<nb>-<stamp>/, and exist
    let work = dir.join("pending").join(format!("nb1-{STAMP}"));
    check!(q.inserts.iter().all(|i| i.png.starts_with(&work) && is_png(&i.png) && i.bg_key.is_some()));
    check!(a.png != b.png);
    // and it queues and reads back whole
    check!(queue_write(&dir, &q) == 0);
    check!(queue_list(&dir, "nb1") == vec![q]);
}

fn prepare_unknown_page_last_and_title_fallback() {
    let dir = store_dir("prepare-unknown");
    let fb = fb_of(
        vec![12, 13],
        "",
        vec![rm(9, 99, "gone one", "x", [1, 1, 9, 9]), rm(2, 13, "known", "y", [2, 2, 8, 8]), rm(9, 98, "gone two", "z", [3, 3, 7, 7]), rm(9, 99, "gone one again", "w", [4, 4, 6, 6])],
    );
    let q = feedback_prepare(&dir, &fb, STAMP, (620, 826), 100.0).expect("prepares");
    // known pages first; the pages not in page_order after, in the file's order
    check!(q.inserts.iter().map(|i| i.after_page_id).collect::<Vec<_>>() == vec![13, 99, 98]);
    check!(q.inserts[0].items.iter().map(|m| m.n).collect::<Vec<_>>() == vec![1]);
    check!(q.inserts[1].items.iter().map(|m| m.n).collect::<Vec<_>>() == vec![2, 3]);
    check!(q.inserts[2].items.iter().map(|m| m.n).collect::<Vec<_>>() == vec![4]);
    check!(q.inserts.iter().all(|i| i.name == "Coach feedback"));
}

fn prepare_overflow_pages_and_empty() {
    let dir = store_dir("prepare-overflow");
    let long = "A sentence that runs on and on to fill the page with words. ".repeat(60);
    let fb = fb_of(vec![5], "Coach: long", (1..=3).map(|i| rm(1, 5, &format!("Long {i}"), &long, [1, 1, 9, 9])).collect());
    let q = feedback_prepare(&dir, &fb, STAMP, (620, 826), 100.0).expect("prepares");
    check!(q.inserts.len() >= 2);
    check!(q.inserts[0].name == "Coach: long" && q.inserts[1].name == "Coach: long (2)");
    check!(q.inserts.iter().all(|i| i.after_page_id == 5 && is_png(&i.png)));
    // the marks go with the group's first page only
    check!(q.inserts[0].items.len() == 3 && q.inserts[1..].iter().all(|i| i.items.is_empty()));
    // a rerun starts the work dir afresh
    let stale = dir.join("pending").join(format!("nb1-{STAMP}")).join("stale.png");
    std::fs::write(&stale, b"x").unwrap();
    check!(feedback_prepare(&dir, &fb, STAMP, (620, 826), 100.0).is_ok());
    check!(!stale.exists());
    // nothing to say, or a stamp that is no path part: refused, and nothing made
    check!(feedback_prepare(&dir, &fb_of(vec![5], "t", Vec::new()), STAMP, (620, 826), 100.0).is_err());
    let dir2 = store_dir("prepare-bad");
    let one = fb_of(vec![5], "t", vec![rm(1, 5, "h", "b", [1, 1, 9, 9])]);
    check!(feedback_prepare(&dir2, &one, "../x", (620, 826), 100.0).is_err());
    check!(feedback_prepare(&dir2, &one, "", (620, 826), 100.0).is_err());
    check!(std::fs::read_dir(&dir2).unwrap().count() == 0);
}

// ---- applying a queued file to its notebook ----

use grimoire::ai_answers::{encode_png_gray, stroke_is_answered};
use grimoire::ai_job::{ai_env, ai_is_answer_paper};
use grimoire::prelude::*;
use grimoire::send_record::page_kind;

const NB: &str = "spain";
const PW: i32 = 620;
const PH: i32 = 826;
const DPI: f32 = 100.0;
const STAMP_A: &str = "20261215T100000";
const STAMP_B: &str = "20261215T110000";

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

/// A fresh store holding the fixture notebook `spain` (pages 1 2 3 4); the Ask dir and the send dir are its own.
/// Returns the feedback store dir (`<send>/feedback`).
fn apply_fx(tag: &str) -> PathBuf {
    let base = Path::new(&tl_tmp()).join(format!("coach-apply-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, PW, PH);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain"), &root.join("notebooks").join(NB));
    std::fs::create_dir_all(base.join("ai")).unwrap();
    std::env::set_var("GRIMOIRE_AI_DIR", base.join("ai"));
    std::env::set_var("GRIMOIRE_SEND_DIR", base.join("send"));
    feedback_dir(&base.join("send"))
}

fn nb_load() -> NotebookInfo {
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info(NB, &mut nb), 0);
    nb
}

/// A picture of the page size with a bar at `y`: each `y` is another picture.
fn write_pic(path: &Path, y: usize) {
    let mut px = vec![255u8; (PW * PH) as usize];
    for row in y..y + 20 {
        for x in 50..400 {
            px[row * PW as usize + x] = 0;
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, encode_png_gray(&px, PW, PH)).unwrap();
}

/// Queues a file `stamp` for `spain` with one insert per (after page id, bar y, mark number; 0 = no mark).
fn queue_file(dir: &Path, stamp: &str, page_order: Vec<u32>, ins: &[(u32, usize, u32)]) -> Queued {
    let png_dir = dir.join("pending").join(format!("{NB}-{stamp}"));
    let inserts: Vec<PendingInsert> = ins
        .iter()
        .enumerate()
        .map(|(i, (after, y, n))| {
            let png = png_dir.join(format!("{i}.png"));
            write_pic(&png, *y);
            PendingInsert { after_page_id: *after, png, name: format!("Coach {i}"), bg_key: None, items: if *n > 0 { vec![mark(*n, *after, 0)] } else { Vec::new() } }
        })
        .collect();
    let q = Queued { stamp: stamp.to_string(), nb_id: NB.to_string(), notebook: "Spain 1492".to_string(), page_order, remarks: inserts.len() as u32, inserts };
    check!(queue_write(dir, &q) == 0);
    q
}

fn apply_puts_pages_after_marked_pages() {
    let dir = apply_fx("after");
    queue_file(&dir, STAMP_A, vec![1, 2, 3], &[(1, 100, 1), (3, 200, 2)]);
    let mut nb = nb_load();
    check!(feedback_apply(&mut nb, &dir) == Ok(2));
    // [1, F1, 2, 3, F2, 4]
    check!(nb.page_ids.len() == 6 && nb.page_ids[0] == 1 && nb.page_ids[2] == 2 && nb.page_ids[3] == 3 && nb.page_ids[5] == 4);
    let (f1, f2) = (nb.page_ids[1], nb.page_ids[4]);
    let marks = marks_all(&dir, NB);
    check!(marks.len() == 1);
    let m = &marks[0];
    check!(m.items.len() == 2);
    check!(m.items.iter().any(|it| it.n == 1 && it.page_id == 1 && it.answer_page_id == f1));
    check!(m.items.iter().any(|it| it.n == 2 && it.page_id == 3 && it.answer_page_id == f2));
    check!(m.answer_pages.get(&f1) == Some(&1) && m.answer_pages.get(&f2) == Some(&3));
    check!(m.pictures.len() == 2);
    // the queue is empty and its pictures are gone
    check!(queue_list(&dir, NB).is_empty());
    check!(!dir.join("pending").join(format!("{NB}-{STAMP_A}")).exists());
    // a second run has nothing to do
    check!(feedback_apply(&mut nb, &dir) == Ok(0) && nb.page_ids.len() == 6);
}

fn apply_deleted_page_goes_after_earlier_survivor() {
    let dir = apply_fx("deleted");
    let mut nb = nb_load();
    check!(store_delete_page(&mut nb, 2) == 0); // page 3 goes
    check!(nb.page_ids == vec![1, 2, 4]);
    // 3 is gone: its remark's page goes after 2 (the nearest earlier page of the order that is there), its mark is dropped;
    // 7 is no page of the order at all: its page goes to the end
    queue_file(&dir, STAMP_A, vec![1, 2, 3], &[(3, 100, 1), (7, 200, 2)]);
    check!(feedback_apply(&mut nb, &dir) == Ok(2));
    check!(nb.page_ids.len() == 5 && nb.page_ids[1] == 2 && nb.page_ids[3] == 4);
    check!(nb.page_ids[2] != 3 && nb.page_ids[4] != 3);
    let marks = marks_all(&dir, NB);
    check!(marks.len() == 1 && marks[0].items.is_empty());
    check!(marks[0].pictures.len() == 2);
    // the first goes right after page 2 and the second to the end
    check!(marks[0].answer_pages.get(&nb.page_ids[2]) == Some(&2));
    check!(marks[0].answer_pages.get(&nb.page_ids[4]) == Some(&u32::MAX));
    check!(queue_list(&dir, NB).is_empty());
    // a page of the order that is gone with nothing before it that is there: the end
    let dir = apply_fx("deleted-first");
    let mut nb = nb_load();
    check!(store_delete_page(&mut nb, 0) == 0); // page 1 goes
    queue_file(&dir, STAMP_A, vec![1, 2], &[(1, 100, 1)]);
    check!(feedback_apply(&mut nb, &dir) == Ok(1));
    check!(nb.page_ids.len() == 4 && nb.page_ids[..3] == [2, 3, 4]);
}

fn apply_two_queued_in_order_and_leaves_ask_result() {
    let dir = apply_fx("two");
    // an Ask result waiting in the Ask dir, which the feedback never touches
    let jobs = ai_env().ai_dir.join("jobs");
    std::fs::create_dir_all(&jobs).unwrap();
    std::fs::write(jobs.join("spain.result"), "status = done\nsent = 0\ninserts = 0\npages = 0\n").unwrap();
    // queued out of order: the older stamp goes in first whatever the file system lists first
    queue_file(&dir, STAMP_B, vec![1, 2, 3], &[(2, 300, 1)]);
    queue_file(&dir, STAMP_A, vec![1, 2, 3], &[(1, 100, 1)]);
    let mut nb = nb_load();
    check!(feedback_apply(&mut nb, &dir) == Ok(2));
    // [1, Fa, 2, Fb, 3, 4]
    check!(nb.page_ids.len() == 6 && nb.page_ids[0] == 1 && nb.page_ids[2] == 2 && nb.page_ids[4] == 3);
    let marks = marks_all(&dir, NB);
    check!(marks.len() == 2);
    // (the states are in stamp order: A's mark is on page 1, B's on page 2... and each is number 1, as numbers restart per file)
    check!(marks[0].items.len() == 1 && marks[0].items[0].page_id == 1 && marks[0].items[0].answer_page_id == nb.page_ids[1]);
    check!(marks[1].items.len() == 1 && marks[1].items[0].page_id == 2 && marks[1].items[0].answer_page_id == nb.page_ids[3]);
    check!(marks[0].items[0].n == 1 && marks[1].items[0].n == 1);
    check!(jobs.join("spain.result").exists());
    check!(queue_list(&dir, NB).is_empty());
}

fn feedback_marks_do_not_count_as_answered() {
    let dir = apply_fx("not-answered");
    queue_file(&dir, STAMP_A, vec![1, 2, 3], &[(1, 100, 1)]);
    let mut nb = nb_load();
    check!(feedback_apply(&mut nb, &dir) == Ok(1));
    let ai = &ai_env().ai_dir;
    // (box_k of `mark()` is [10, 20, 300, 400])
    check!(!stroke_is_answered(&answers_load(ai, NB), 1, [10, 20, 300, 400]));
    check!(marks_all(&dir, NB)[0].items.len() == 1);
    check!(!ai.join("answers").join("spain.ini").exists());
}

fn new_page_after_feedback_page_gets_notebook_paper() {
    let dir = apply_fx("paper");
    queue_file(&dir, STAMP_A, vec![1, 2, 3], &[(1, 100, 1)]);
    let mut nb = nb_load();
    check!(feedback_apply(&mut nb, &dir) == Ok(1));
    let fpaper = store_page_paper(&nb, 1);
    check!(paper_is_image(fpaper) && !paper_is_document(fpaper));
    check!(ai_is_answer_paper(&nb, fpaper));
    check!(!ai_is_answer_paper(&nb, store_page_paper(&nb, 0)));
    // the info file calls it a feedback page (not an answer page), and the others ink
    check!(page_kind(&nb, 1, &dir) == "feedback");
    check!(page_kind(&nb, 0, &dir) == "ink" && page_kind(&nb, 2, &dir) == "ink");
}

fn damaged_queue_entry_is_left() {
    let dir = apply_fx("damaged");
    // a file that says it had 3 remarks but whose inserts could not be read: kept, not dropped, nothing added
    let q = Queued { stamp: STAMP_A.to_string(), nb_id: NB.to_string(), notebook: "Spain 1492".to_string(), page_order: vec![1, 2], inserts: Vec::new(), remarks: 3 };
    check!(queue_write(&dir, &q) == 0);
    // a good one after it still goes in
    queue_file(&dir, STAMP_B, vec![1, 2, 3], &[(2, 300, 1)]);
    let mut nb = nb_load();
    check!(feedback_apply(&mut nb, &dir) == Ok(1));
    check!(nb.page_ids.len() == 5);
    let left = queue_list(&dir, NB);
    check!(left.len() == 1 && left[0].stamp == STAMP_A && left[0].remarks == 3);
    // and one with no remarks at all is just dropped
    let e = Queued { stamp: "20261215T120000".to_string(), nb_id: NB.to_string(), notebook: String::new(), page_order: Vec::new(), inserts: Vec::new(), remarks: 0 };
    check!(queue_write(&dir, &e) == 0);
    check!(feedback_apply(&mut nb, &dir) == Ok(0));
    check!(queue_list(&dir, NB).len() == 1);
}

fn ask_context_skips_feedback_pages() {
    use grimoire::ai_context::plan_ask;
    use grimoire::ai_presets::*;
    let preset = Preset {
        id: "t".into(),
        label: "T".into(),
        output: OutputKind::Marks,
        pages: PagesSel::ThisPage,
        context: ContextLevel::Nearby,
        web: false,
        placement: Placement::After,
        model: None,
        thinking: None,
        prompt: "p".into(),
    };
    let wide = AiSettings { nearby_radius: 3, ..AiSettings::default() };
    let ctx = |nb: &NotebookInfo, at: i32, a: &NotebookAnswers| -> Vec<u32> { plan_ask(nb, at, &preset, PagesSel::ThisPage, ContextLevel::Nearby, &wide, a).context_pages.iter().map(|r| r.page_id).collect() };
    let dir = apply_fx("ask-ctx");
    let mut nb = nb_load();
    // no feedback yet: the notes page (2) and the document pages are all context for page 1
    let none = NotebookAnswers::default();
    check!(ctx(&nb, 0, &none) == vec![2, 3, 4]);
    queue_file(&dir, STAMP_A, vec![1, 2, 3], &[(1, 100, 1), (3, 200, 2)]);
    check!(feedback_apply(&mut nb, &dir) == Ok(2));
    // [1, F1, 2, 3, F2, 4]: the coach's pages are not the reader's, so they are not context either
    let (f1, f2) = (nb.page_ids[1], nb.page_ids[4]);
    let c = ctx(&nb, 0, &none);
    check!(!c.contains(&f1) && !c.contains(&f2));
    check!(c == vec![2, 3, 4]);
    check!(feedback_page_ids(&nb, &dir) == [f1, f2].into_iter().collect());
    // standing on a feedback page, the others are no context either, and an Ask answer page still goes as before
    let mut ans = NotebookAnswers::default();
    ans.answer_pages.insert(3, 1);
    let c = ctx(&nb, 0, &ans);
    check!(!c.contains(&f1) && !c.contains(&f2) && !c.contains(&3));
    // without the marks files nothing is a feedback page: the same pictures would count as the reader's
    std::fs::remove_dir_all(dir.join("marks")).unwrap();
    check!(feedback_page_ids(&nb, &dir).is_empty());
}

fn feedback_footer_is_its_own() {
    check!(feedback_footer(2, 3) == "Coach feedback · 2/3");
    check!(!feedback_footer(1, 1).contains("Answers"));
}

#[test]
fn test_coach_feedback() {
    run!(parses_spec_example);
    run!(page_numbers_are_exact_u32);
    run!(cli_fixture_parses);
    run!(box_conversion);
    run!(rejects_bad_box);
    run!(rejects_too_many_remarks);
    run!(rejects_long_text);
    run!(rejects_bad_notebook_id);
    run!(rejects_oversize);
    run!(rejects_other_schema);
    run!(rejects_malformed);
    run!(feedback_blob_names);
    run!(queue_round_trip);
    run!(marks_round_trip);
    run!(answers_file_pair_matches_old);
    run!(store_refuses_bad_ids);
    run!(pick_routes_feedback);
    run!(prepare_groups_and_numbers);
    run!(prepare_unknown_page_last_and_title_fallback);
    run!(prepare_overflow_pages_and_empty);
    run!(apply_puts_pages_after_marked_pages);
    run!(apply_deleted_page_goes_after_earlier_survivor);
    run!(apply_two_queued_in_order_and_leaves_ask_result);
    run!(feedback_marks_do_not_count_as_answered);
    run!(new_page_after_feedback_page_gets_notebook_paper);
    run!(damaged_queue_entry_is_left);
    run!(ask_context_skips_feedback_pages);
    run!(feedback_footer_is_its_own);
    done();
}

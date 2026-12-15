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

#[test]
fn test_coach_feedback() {
    run!(parses_spec_example);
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
    done();
}

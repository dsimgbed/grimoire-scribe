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
    done();
}

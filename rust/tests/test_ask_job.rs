//! Ask (Gemini from the Kindle): the background job, spend ledger and offline queue, ai_job.rs, over the
//! fake curl and the fixture notebook.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_context::*;
use grimoire::ai_gemini::Source;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::ai_prompts::*;
use grimoire::json_min::*;
use grimoire::prelude::*;
use std::path::{Path, PathBuf};
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;
const KEY: &str = "AIzaTESTKEY";
/// 2026-12-15 12:00:00 UTC
const NOW: i64 = 1_797_336_000;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain")
}

fn tiny_pdf() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/tiny.pdf")
}

fn fake_curl() -> String {
    format!("{}/tests/fixtures/ai/fake_curl.py", env!("CARGO_MANIFEST_DIR"))
}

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

fn stroke_at(pts: &[(f32, f32)]) -> Box<Stroke> {
    let mut tp = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut tp);
    let mut s = stroke_new(TOOL_BALLPOINT, &tp, 7);
    for (i, (x, y)) in pts.iter().enumerate() {
        let q = PenSample { x: *x, y: *y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

fn ink_of(nb: &NotebookInfo, index: i32) -> u64 {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    ink_fingerprint(&p.unwrap())
}

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(100.0, y), (200.0, y + 10.0), (300.0, y)]));
    assert_eq!(store_save_page(nb, index, &p), 0);
}

struct Fx {
    env: AiEnv,
    nb: NotebookInfo,
    base: PathBuf,
    log: PathBuf,
}

impl Fx {
    fn jobs(&self) -> PathBuf {
        self.env.ai_dir.join("jobs")
    }
    fn work(&self) -> PathBuf {
        self.jobs().join("spain")
    }
    fn result(&self) -> String {
        std::fs::read_to_string(self.jobs().join("spain.result")).unwrap_or_default()
    }
    fn usage(&self) -> String {
        std::fs::read_to_string(self.env.ai_dir.join("usage.tsv")).unwrap_or_default()
    }
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().map(|l| l.to_string()).collect()
    }
}

/// replies: (body, status, exit, headers) per curl call, 1-based. `ink`: pages 2 and 3 carry a mark.
fn fx(tag: &str, ink: bool, replies: &[(&str, &str, &str, &str)]) -> Fx {
    let base = PathBuf::from(tl_tmp()).join(format!("ask-job-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    copy_dir(&fixture_dir(), &root.join("notebooks").join("spain"));
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    if ink {
        draw_line(&nb, 1, 200.0);
        draw_line(&nb, 2, 300.0);
    }
    let ai_dir = base.join("ai");
    std::fs::create_dir_all(&ai_dir).unwrap();
    std::fs::write(ai_dir.join("gemini_key"), format!("{KEY}\n")).unwrap();
    let rd = base.join("replies");
    std::fs::create_dir_all(&rd).unwrap();
    for (i, (body, status, exit, headers)) in replies.iter().enumerate() {
        let n = i + 1;
        for (ext, v) in [("json", body), ("status", status), ("exit", exit), ("headers", headers)] {
            if !v.is_empty() {
                std::fs::write(rd.join(format!("{n}.{ext}")), v).unwrap();
            }
        }
    }
    let log = base.join("calls.log");
    // Safe: the test runs with --test-threads=1 and one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", &log);
    std::env::set_var("FAKE_CURL_REPLY_DIR", &rd);
    std::env::set_var("GRIMOIRE_AI_CURL", fake_curl());
    // (the store's answer-picture check finds the state through ai_env())
    std::env::set_var("GRIMOIRE_AI_DIR", &ai_dir);
    std::env::remove_var("GRIMOIRE_AI_DOCS");
    Fx { env: AiEnv { ai_dir, curl: fake_curl() }, nb, base, log }
}

fn req(preset: &str, at_page_id: u32, pages: PagesSel, context: ContextLevel) -> AskRequest {
    AskRequest { nb_id: "spain".into(), at_page_id, preset_id: preset.into(), pages, context, web: false, instruction: String::new() }
}

fn explain() -> AskRequest {
    req("explain-marks", 1, PagesSel::NewMarks, ContextLevel::Nearby)
}

fn esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c => o.push(c),
        }
    }
    o
}

/// A generateContent reply whose one text part is `text`.
fn reply(text: &str) -> String {
    format!(
        "{{\"candidates\":[{{\"content\":{{\"role\":\"model\",\"parts\":[{{\"text\":\"{}\"}}]}},\"finishReason\":\"STOP\"}}],\
         \"usageMetadata\":{{\"promptTokenCount\":6200,\"candidatesTokenCount\":900,\"thoughtsTokenCount\":1400}}}}",
        esc(text)
    )
}

const TWO_ITEMS: &str = r#"{"items":[
 {"page":2,"box":[100,200,300,260],"quote":"Reconquista","question":"What was it?","answer":"The Christian campaign.\n\nIt ended in 1492.","source_kind":"web","sources":[0]},
 {"page":3,"box":[10,20,30,40],"quote":"q","question":"","answer":"Answer two.","source_kind":"text","sources":[]}],
 "sources":[{"title":"Britannica","url":"https://example.com/a"}]}"#;

fn log_field(line: &str, key: &str) -> String {
    let b = line.as_bytes();
    let mut toks = vec![JsonTok::default(); 64 + line.len() / 2];
    assert!(json_parse(b, &mut toks) > 0);
    let t = json_get(b, &toks, 0, key);
    let mut out = Vec::new();
    if t >= 0 && json_string(b, &toks[t as usize], &mut out, 1 << 24) {
        String::from_utf8_lossy(&out).into_owned()
    } else {
        String::new()
    }
}

fn is_png(p: &Path) -> bool {
    std::fs::read(p).map(|b| b.starts_with(&[0x89, b'P', b'N', b'G'])).unwrap_or(false)
}

fn job_explain_done() {
    let f = fx("explain", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    let AskOutcome::Done { inserts, pages } = &out else {
        eprintln!("outcome: {out:?}");
        check!(false);
        return;
    };
    check!(inserts.len() == 2);
    check!(inserts[0].after_page_id == 2 && inserts[1].after_page_id == 3);
    check!(inserts[0].items.len() == 1 && inserts[0].items[0].n == 1 && inserts[0].items[0].page_id == 2);
    check!(inserts[1].items.len() == 1 && inserts[1].items[0].n == 2 && inserts[1].items[0].page_id == 3);
    // (the model's box is [ymin, xmin, ymax, xmax]; the items hold [x0, y0, x1, y1])
    check!(inserts[0].items[0].box_k == [200, 100, 260, 300] && inserts[1].items[0].box_k == [20, 10, 40, 30]);
    check!(inserts[0].items[0].answer_page_id == 0);
    // the model's quote goes with each item (to the answers state, then to the next request's list)
    check!(inserts[0].items[0].quote == "Reconquista" && inserts[1].items[0].quote == "q");
    check!(inserts.iter().all(|i| is_png(&i.png) && i.png.starts_with(f.work())));
    // (the page number is only known as the page goes in: the apply writes it)
    check!(inserts[0].name.contains("p.{p:2}") && inserts[1].name.contains("p.{p:3}"));
    check!(inserts.iter().all(|i| i.bg_key.is_some()));
    // every page that was sent is reported, with the ink it had
    check!(pages.len() == 2);
    check!(pages[0].page_id == 2 && pages[0].fingerprint == ink_of(&f.nb, 1));
    check!(pages[1].page_id == 3 && pages[1].fingerprint == ink_of(&f.nb, 2));
    let nb_dir = f.base.join("root/notebooks/spain");
    check!(Some((pages[1].len, pages[1].mtime)) == file_stat(&nb_dir.join("p3.qpg")));
    // the result file says the same; taking it deletes nothing (a crash before the answer is in the notebook
    // must not lose it), and nothing but the answer pictures is left in the work dir
    check!(ai_take_result(&f.env, "spain") == Some(out.clone()));
    check!(ai_take_result(&f.env, "spain") == Some(out.clone()));
    check!(f.jobs().join("spain.result").exists() && f.jobs().join("spain.req").exists());
    let mut left: Vec<String> = std::fs::read_dir(f.work()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    check!(left == vec!["answer-1.png".to_string(), "answer-2.png".to_string()]);
    // the child never writes the answer state (Task 9 does, in the UI)
    check!(!f.env.ai_dir.join("answers").join("spain.ini").exists());
    // the ledger: one row, nine columns, no key
    let u = f.usage();
    check!(u.lines().count() == 1);
    let cols: Vec<&str> = u.trim_end().split('\t').collect();
    check!(cols.len() == 9 && cols[0] == "2026-12-15T12:00:00Z" && cols[1] == "explain-marks" && cols[2] == "gemini-3.8-flash");
    check!(cols[3] == "6200" && cols[4] == "0" && cols[5] == "900" && cols[6] == "1400" && cols[7] == "0");
    // 6200 in at $0.75/M + (900 + 1400) out at $3.75/M
    check_near!(cols[8].parse::<f64>().unwrap(), 6200.0 * 0.75 / 1e6 + 2300.0 * 3.75 / 1e6, 1e-6);
    check!(!u.contains(KEY) && !std::fs::read_to_string(f.jobs().join("spain.req")).unwrap_or_default().contains(KEY));
    // the key reached curl only through the -K file
    let calls = f.calls();
    check!(calls.len() == 1);
    check!(!log_field(&calls[0], "argv").contains(KEY) && log_field(&calls[0], "headers").contains(KEY));
    check!(log_field(&calls[0], "url").ends_with("/models/gemini-3.8-flash:generateContent"));
    check!(!f.work().join("curl.cfg").exists());
    // a new run is refused while the answer waits; clearing it ends the job
    check!(!ai_queue(&f.env, &explain()));
    ai_clear_work(&f.env, "spain");
    check!(!f.work().exists() && !f.jobs().join("spain.result").exists() && !f.jobs().join("spain.req").exists());
    check!(ai_take_result(&f.env, "spain").is_none());
}

fn job_offline_keeps_request() {
    // call 1: Wi-Fi down; call 2 (the retry, in the background child): the answer
    let f = fx("offline", true, &[("", "", "6", ""), (&reply(TWO_ITEMS), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(out == AskOutcome::Queued);
    check!(f.jobs().join("spain.req").exists());
    check!(f.result().lines().any(|l| l == "status = queued"));
    // no pictures, no ledger row, no state
    check!(!f.work().exists());
    check!(f.usage().is_empty());
    check!(!f.env.ai_dir.join("answers").join("spain.ini").exists());
    // taking a queued result leaves it and the request for the retry
    check!(ai_take_result(&f.env, "spain") == Some(AskOutcome::Queued));
    check!(f.jobs().join("spain.req").exists() && f.jobs().join("spain.result").exists());
    // a retry queues the job again, once
    check!(!bg_busy() && !bg_pending(BgKind::AiQuery, "spain"));
    ai_retry_queued(&f.env);
    check!(bg_pending(BgKind::AiQuery, "spain"));
    ai_retry_queued(&f.env);
    check!(!ai_queue(&f.env, &explain()));
    let (mut kind, mut id, mut res, mut ms) = (-1, FixedStr::new(), -1, 0);
    while bg_busy() && ms < 60000 {
        let r = bg_poll_job(Some(&mut kind), Some(&mut id));
        if kind >= 0 {
            res = r;
            break;
        }
        sleep_ms(5);
        ms += 5;
    }
    check!(kind == BgKind::AiQuery as i32 && id.as_str() == "spain" && res == 1);
    check!(f.calls().len() == 2);
    check!(matches!(ai_take_result(&f.env, "spain"), Some(AskOutcome::Done { ref inserts, .. }) if inserts.len() == 2));
    // nothing queued is left to retry
    ai_retry_queued(&f.env);
    check!(!bg_pending(BgKind::AiQuery, "spain"));
    // a timeout and a 5xx wait for a retry too; a 429 as well
    for (tag, rep) in [("timeout", ("", "", "28", "")), ("http503", ("{}", "503", "", "")), ("http429", ("{}", "429", "", ""))] {
        let f = fx(&format!("offline-{tag}"), true, &[rep]);
        check!(ai_write_request(&f.env, &explain()) == 0);
        check!(ai_run(&f.env, "spain", NOW) == AskOutcome::Queued);
        check!(f.jobs().join("spain.req").exists() && !f.work().exists());
    }
}

fn failed_message(o: &AskOutcome) -> String {
    match o {
        AskOutcome::Failed(m) => m.clone(),
        _ => String::from("(not failed)"),
    }
}

fn job_bad_json_inserts_nothing() {
    for (tag, text) in [("prose", "Here are your answers: ..."), ("shape", "{\"items\":\"x\",\"sources\":[]}"), ("noanswer", "{\"items\":[{\"page\":2}],\"sources\":[]}")] {
        let f = fx(&format!("badjson-{tag}"), true, &[(&reply(text), "200", "", "")]);
        check!(ai_write_request(&f.env, &explain()) == 0);
        let out = ai_run(&f.env, "spain", NOW);
        check!(failed_message(&out).starts_with("bad_answer"));
        // the work dir is gone with its pictures, the answer state untouched, the request kept for the toast
        check!(!f.work().exists());
        check!(!f.env.ai_dir.join("answers").join("spain.ini").exists());
        // (the tokens were spent: the ledger has the row)
        check!(f.usage().lines().count() == 1);
        check!(ai_take_result(&f.env, "spain") == Some(out));
        ai_clear_work(&f.env, "spain");
        check!(!f.jobs().join("spain.req").exists() && !f.jobs().join("spain.result").exists());
    }
    // items that are all empty answers are no answer either: nothing is recorded as answered
    let empties = "{\"items\":[{\"page\":2,\"box\":[0,0,1,1],\"quote\":\"q\",\"question\":\"q\",\"answer\":\"  \",\"source_kind\":\"text\",\"sources\":[]}],\"sources\":[]}";
    let f = fx("badjson-empties", true, &[(&reply(empties), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(failed_message(&ai_run(&f.env, "spain", NOW)).starts_with("bad_answer") && !f.work().exists());
    // a page answer with no text is an error, not an empty page
    let f = fx("badjson-blankpage", true, &[(&reply("  \n "), "200", "", "")]);
    check!(ai_write_request(&f.env, &req("check-notes", 2, PagesSel::ThisPage, ContextLevel::Nearby)) == 0);
    check!(failed_message(&ai_run(&f.env, "spain", NOW)).starts_with("bad_answer") && !f.work().exists());
    // a cut-off answer is an error too
    let cut = "{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{\\\"items\\\":[{\\\"pa\"}]},\"finishReason\":\"MAX_TOKENS\"}]}";
    let f = fx("badjson-cut", true, &[(cut, "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(failed_message(&ai_run(&f.env, "spain", NOW)).starts_with("truncated"));
    check!(!f.work().exists());
}

fn job_empty_items_records_fingerprints() {
    let f = fx("empty", true, &[(&reply("{\"items\":[],\"sources\":[]}"), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    let AskOutcome::Done { inserts, pages } = &out else {
        check!(false);
        return;
    };
    check!(inserts.is_empty());
    // a page where the model found nothing is still reported as answered
    check!(pages.iter().map(|p| p.page_id).collect::<Vec<_>>() == vec![2, 3]);
    check!(pages[0].fingerprint == ink_of(&f.nb, 1) && pages[1].fingerprint == ink_of(&f.nb, 2));
    check!(!f.work().exists());
    check!(ai_take_result(&f.env, "spain") == Some(out));
}

fn job_unknown_page_goes_to_first_sent() {
    let text = r#"{"items":[{"page":99,"box":[-5,2000,10,20],"quote":"x","question":"x?","answer":"A.","source_kind":"background","sources":[7]}],"sources":[]}"#;
    let f = fx("unknown", true, &[(&reply(text), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let AskOutcome::Done { inserts, .. } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    check!(inserts.len() == 1 && inserts[0].after_page_id == 2);
    check!(inserts[0].items[0].page_id == 2 && inserts[0].items[0].box_k == clamp_box([2000, -5, 20, 10]));
}

fn job_context_page_items_are_dropped() {
    // pages 2 and 3 carry the marks; page 1 is sent as nearby context. The model reports one item on each of
    // the three pages and one on a page number that was not sent at all (99).
    let text = r#"{"items":[
     {"page":1,"box":[10,10,30,30],"quote":"context page","question":"","answer":"A1.","source_kind":"text","sources":[]},
     {"page":2,"box":[100,200,300,260],"quote":"target one","question":"","answer":"A2.","source_kind":"text","sources":[]},
     {"page":3,"box":[10,20,30,40],"quote":"target two","question":"","answer":"A3.","source_kind":"text","sources":[]},
     {"page":99,"box":[1,2,3,4],"quote":"nowhere","question":"","answer":"A4.","source_kind":"text","sources":[]}],"sources":[]}"#;
    let f = fx("ctxdrop", true, &[(&reply(text), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let AskOutcome::Done { inserts, pages } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    // the call said which images are targets
    let body = log_field(&f.calls()[0], "body");
    check!(body.contains("Answer marks only on: p.2, p.3. The other images are context only"));
    // nothing is answered on page 1; the unknown page still falls back to the first target (page 2)
    let quotes: Vec<(u32, String)> = inserts.iter().flat_map(|i| i.items.iter().map(|m| (m.page_id, m.quote.clone()))).collect();
    check!(quotes.contains(&(2, "target one".into())) && quotes.contains(&(3, "target two".into())) && quotes.contains(&(2, "nowhere".into())));
    check!(!quotes.iter().any(|(pid, q)| *pid == 1 || q == "context page"));
    check!(quotes.len() == 3 && pages.iter().map(|p| p.page_id).collect::<Vec<_>>() == vec![2, 3]);
    // only context-page items: no answer pages at all, the sent pages are still recorded
    let only = r#"{"items":[{"page":1,"box":[10,10,30,30],"quote":"c","question":"","answer":"A1.","source_kind":"text","sources":[]}],"sources":[]}"#;
    let f = fx("ctxonly", true, &[(&reply(only), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let AskOutcome::Done { inserts, pages } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    check!(inserts.is_empty() && pages.len() == 2);
}

fn real_fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai").join(name)).unwrap()
}

/// A real gemini-3.8-flash answer (captured live): its boxes are [ymin, xmin, ymax, xmax].
fn job_real_boxes_are_ymin_first() {
    let f = fx("realbox", true, &[(&real_fixture("resp_real_low.json"), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let AskOutcome::Done { inserts, .. } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    check!(inserts.len() == 2 && inserts[0].items.len() == 2 && inserts[1].items.len() == 4);
    // "snap elections", the circle at the top of page 3: [6, 313, 80, 464] as the model sent it
    let snap = &inserts[1].items[0];
    check!(snap.n == 3 && snap.page_id == 3 && snap.box_k == [313, 6, 464, 80]);
    // "Migrant surge in Ceuta" on page 2: [655, 34, 690, 79]
    check!(inserts[0].items[1].box_k == [34, 655, 79, 690]);
    // the default-thinking answer (searched, with grounding metadata) goes through the same way
    let f = fx("realbox2", true, &[(&real_fixture("resp_real_default.json"), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let AskOutcome::Done { inserts, .. } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    check!(inserts.len() == 2 && inserts[1].items[0].box_k == [305, 6, 465, 75]);
    // (one searched query was recorded for the ledger)
    check!(f.usage().lines().next().unwrap().split('\t').nth(7) == Some("1"));
}

/// The thinking level and the time limit as they go out in the generateContent call.
fn job_thinking_and_timeout() {
    let level_of = |f: &Fx| {
        let log = f.calls();
        let body = log_field(&log[0], "body");
        let head = "\"thinkingConfig\":{\"thinkingLevel\":\"";
        (body.find(head).map(|i| body[i + head.len()..].split('"').next().unwrap_or("").to_string()), log_field(&log[0], "argv"))
    };
    // Explain's own thinking is medium (it must decide to run a search), and the call may take 480 s
    let f = fx("think-default", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    let (lv, argv) = level_of(&f);
    check!(lv.as_deref() == Some("medium"));
    check!(argv.contains("--max-time 480"));
    // the text part carries the job's date (NOW is 2026-12-15, UTC)
    check!(log_field(&f.calls()[0], "body").contains("{\"text\":\"Today's date is 2026-12-15.\\nNotebook: "));
    // a query with no thinking of its own: low with no setting, and settings.ini's when it says
    let no_think = DEFAULT_QUERIES.replacen("thinking = medium\n", "", 1);
    let f = fx("think-none", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    std::fs::write(f.env.ai_dir.join("queries.ini"), &no_think).unwrap();
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(level_of(&f).0.as_deref() == Some("low"));
    let f = fx("think-setting", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    std::fs::write(f.env.ai_dir.join("queries.ini"), &no_think).unwrap();
    std::fs::write(f.env.ai_dir.join("settings.ini"), "thinking = high\n").unwrap();
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(level_of(&f).0.as_deref() == Some("high"));
    // the preset's own value wins over settings.ini
    let f = fx("think-preset", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    std::fs::write(f.env.ai_dir.join("settings.ini"), "thinking = high\n").unwrap();
    let q = DEFAULT_QUERIES.replacen("thinking = medium\n", "thinking = minimal\n", 1);
    std::fs::write(f.env.ai_dir.join("queries.ini"), q).unwrap();
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(level_of(&f).0.as_deref() == Some("minimal"));
}

fn job_nothing_new_makes_no_call() {
    let f = fx("nothing", false, &[]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(out == AskOutcome::Done { inserts: vec![], pages: vec![] });
    check!(f.calls().is_empty() && f.usage().is_empty() && !f.work().exists());
    check!(ai_result_message(&out, 0) == "No new marks to explain");
    check!(ai_result_message(&out, 2) != "No new marks to explain");
}

fn job_page_output_placement() {
    let md = "# Notes\n- Right: the date.\n- **Wrong:** the king.\n";
    let grounded = format!(
        "{{\"candidates\":[{{\"content\":{{\"parts\":[{{\"text\":\"{}\"}}]}},\"finishReason\":\"STOP\",\"groundingMetadata\":{{\"webSearchQueries\":[\"q one\"],\
         \"groundingChunks\":[{{\"web\":{{\"uri\":\"https://example.com/x\",\"title\":\"X\"}}}}]}}}}],\"usageMetadata\":{{\"promptTokenCount\":100,\"candidatesTokenCount\":50}}}}",
        esc(md)
    );
    let f = fx("page", true, &[(&grounded, "200", "", ""), (&reply("# Brief\n- one"), "200", "", "")]);
    // after the page asked about
    check!(ai_write_request(&f.env, &req("check-notes", 2, PagesSel::ThisPage, ContextLevel::Nearby)) == 0);
    let AskOutcome::Done { inserts, pages } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    check!(inserts.len() == 1 && inserts[0].after_page_id == 2 && inserts[0].items.is_empty() && is_png(&inserts[0].png));
    check!(inserts[0].name.starts_with("Check my notes") && inserts[0].name.contains("p.{p:2}"));
    check!(pages.iter().map(|p| p.page_id).collect::<Vec<_>>() == vec![2]);
    check!(f.usage().lines().next().unwrap().split('\t').nth(1) == Some("check-notes"));
    // before the first document page
    check!(ai_take_result(&f.env, "spain").is_some());
    check!(ai_write_request(&f.env, &req("background-brief", 1, PagesSel::ThisPage, ContextLevel::Nearby)) == 0);
    let AskOutcome::Done { inserts, .. } = ai_run(&f.env, "spain", NOW) else {
        check!(false);
        return;
    };
    check!(inserts.len() == 1 && inserts[0].after_page_id == 0 && inserts[0].name == "Background brief");
}

fn marks_blocks_list_only_grounding_sources() {
    let items = vec![
        AnswerItem { n: 4, question: "What?".into(), quote: "q".into(), answer: "First.\n\nSecond.".into(), source_kind: "text".into() },
        AnswerItem { n: 5, question: String::new(), quote: "the quote".into(), answer: "- bullet".into(), source_kind: "text".into() },
    ];
    let src = |t: &str| Source { title: t.into(), uri: format!("https://example.com/{t}") };
    let sources = vec![src("A"), src("B"), src("C")];
    let blocks = ai_marks_blocks(&items, &sources, &["q one".to_string()]);
    // no [n] markers on the answers
    check!(blocks[0] == Block::Heading("4. What?".into()));
    check!(blocks[1] == Block::Para("First.".into()) && blocks[2] == Block::Para("Second.".into()));
    check!(blocks[3] == Block::Heading("5. the quote".into()) && blocks[4] == Block::Bullet("bullet".into()));
    check!(blocks[5] == Block::Searched(vec!["q one".into()]));
    // every grounding source once at the end, numbered from 1
    check!(blocks[6] == Block::Sources(vec![(1, "A".into(), "https://example.com/A".into()), (2, "B".into(), "https://example.com/B".into()), (3, "C".into(), "https://example.com/C".into())]));
    check!(blocks.len() == 7);
    // no grounding: neither block
    check!(ai_marks_blocks(&items, &[], &[]) == vec![
        Block::Heading("4. What?".into()),
        Block::Para("First.".into()),
        Block::Para("Second.".into()),
        Block::Heading("5. the quote".into()),
        Block::Bullet("bullet".into()),
    ]);
}

fn item(n: u32, question: &str, quote: &str, answer: &str, kind: &str) -> AnswerItem {
    AnswerItem { n, question: question.into(), quote: quote.into(), answer: answer.into(), source_kind: kind.into() }
}

/// A "web" answer from a response with no search is marked as unchecked; with searches, or labelled otherwise, it is not.
fn marks_blocks_note_unsearched_web_answers() {
    let note = "(not checked by a web search)";
    let items = vec![
        item(1, "Which ones?", "three governments", "Germany under Scholz.", "web"),
        item(2, "Why?", "snap", "A snap election is early.\n\nIt follows a collapse.", "Web "),
        item(3, "Who?", "the PM", "The prime minister.", "text"),
        item(4, "When?", "in May", "In May 2024.", "background"),
    ];
    let blocks = ai_marks_blocks(&items, &[], &[]);
    check!(blocks[0] == Block::Heading("1. Which ones?".into()));
    check!(blocks[1] == Block::Para(format!("Germany under Scholz. {note}")));
    // (the note ends the last paragraph of a longer answer)
    check!(blocks[3] == Block::Para("A snap election is early.".into()) && blocks[4] == Block::Para(format!("It follows a collapse. {note}")));
    check!(blocks[6] == Block::Para("The prime minister.".into()) && blocks[8] == Block::Para("In May 2024.".into()));
    check!(blocks.len() == 9);
    // a search ran: no note, whatever the labels
    let blocks = ai_marks_blocks(&items, &[], &["q".to_string()]);
    check!(blocks[1] == Block::Para("Germany under Scholz.".into()));
    check!(!blocks.iter().any(|b| matches!(b, Block::Para(t) if t.contains(note))));
    // end to end: the model's source_kind is read from its JSON, so the same answer labelled "text" draws a
    // different page than one labelled "web" (TWO_ITEMS' first item) when no search ran; the second item is alike
    let pngs = |name: &str, json: &str| -> Vec<Vec<u8>> {
        let f = fx(name, true, &[(&reply(json), "200", "", "")]);
        check!(ai_write_request(&f.env, &explain()) == 0);
        let AskOutcome::Done { inserts, .. } = ai_run(&f.env, "spain", NOW) else {
            check!(false);
            return vec![];
        };
        inserts.iter().map(|i| std::fs::read(&i.png).unwrap_or_default()).collect()
    };
    let web = pngs("kind-web", TWO_ITEMS);
    let text = pngs("kind-text", &TWO_ITEMS.replacen("\"source_kind\":\"web\"", "\"source_kind\":\"text\"", 1));
    check!(web.len() == 2 && text.len() == 2 && web[0] != text[0] && web[1] == text[1]);
}

/// Combining marks are composed or removed from every field before it becomes a block (R21); Arabic script stays,
/// the answer pages draw it.
fn marks_blocks_strip_undrawable() {
    let ar = "\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}";
    let it = item(1, &format!("What does '{ar}' mean?"), &format!("'{ar}' (mafk\u{16b}ra)"), &format!("It is '{ar}' (x\u{30c}abar). Next\n\n- '{ar}' (g\u{301}ar)"), "text");
    let src = Source { title: format!("Page {ar} title"), uri: "https://example.org/".into() };
    let b = ai_marks_blocks(&[it], &[src], &[format!("search {ar} term")]);
    check!(b[0] == Block::Heading(format!("1. What does '{ar}' mean?")));
    check!(b[1] == Block::Para(format!("It is '{ar}' (\u{125}abar). Next")));
    check!(b[2] == Block::Bullet(format!("'{ar}' (\u{1f5}ar)")));
    check!(b[3] == Block::Searched(vec![format!("search {ar} term")]));
    check!(matches!(&b[4], Block::Sources(l) if l[0].1 == format!("Page {ar} title")));
    // a generic question shows the cut quote, as it is
    let it = item(2, "Explain", &format!("'{ar}' (mafk\u{16b}ra)"), "A.", "text");
    check!(ai_marks_blocks(&[it], &[], &[])[0] == Block::Heading(format!("2. '{ar}' (mafk\u{16b}ra)")));
    // a stray combining mark goes, with the pair it leaves empty
    let it = item(3, "Explain", "'\u{301}' snap", "A.", "text");
    check!(matches!(&ai_marks_blocks(&[it], &[], &[])[0], Block::Heading(h) if h.starts_with("3. ") && !h.contains('\u{301}')));
}

/// "<n>. <quote>" for a generic or repeated question, "<n>. <question>" otherwise; a long quote is cut.
fn marks_blocks_headings() {
    let head = |q: &str, quote: &str| {
        let b = ai_marks_blocks(&[item(3, q, quote, "A.", "text")], &[], &[]);
        match &b[0] {
            Block::Heading(h) => h.clone(),
            _ => String::new(),
        }
    };
    for g in ["explain", "Explain", "  EXPLAIN  ", "?", "need explanation", "Need Explanation", "explanation", "What is this?", ""] {
        check!(head(g, "snap elections") == "3. snap elections");
    }
    // the question is the quote again
    check!(head("Snap Elections ", "snap elections") == "3. snap elections");
    // a real question stays
    check!(head("What is a snap election?", "snap elections") == "3. What is a snap election?");
    check!(head("Which ones?", "three governments") == "3. Which ones?");
    // no quote: the question, whatever it is
    check!(head("explain", "") == "3. explain");
    check!(head("", "") == "3. ");
    // a long quote is cut at 70 characters and an ellipsis
    let long = "x".repeat(100);
    check!(head("explain", &long) == format!("3. {}\u{2026}", "x".repeat(70)));
    let exact = "y".repeat(70);
    check!(head("?", &exact) == format!("3. {exact}"));
}

/// A long quote is cut only at a space, so a Pashto word is never split mid-cluster; a single word longer than
/// the cap is cut at a character boundary.
fn marks_blocks_headings_cut_at_a_space() {
    let head = |q: &str, quote: &str| {
        let b = ai_marks_blocks(&[item(4, q, quote, "A.", "text")], &[], &[]);
        match &b[0] {
            Block::Heading(h) => h.clone(),
            _ => String::new(),
        }
    };
    // words of 6 letters: 10 words are 69 chars, the 11th starts at 70 and would be split by a plain cut
    let w = "\u{645}\u{641}\u{6a9}\u{648}\u{631}\u{647}";
    let long = vec![w; 20].join(" ");
    let h = head("explain", &long);
    let body = h.strip_prefix("4. ").unwrap().strip_suffix('\u{2026}').unwrap();
    check!(body == vec![w; 10].join(" ") && body.chars().count() <= 70);
    check!(body.split(' ').all(|x| x == w));
    // a word that ends one character past the cap goes whole to the ellipsis side: the cut is before it
    let w9 = "\u{645}".repeat(9);
    let q = format!("{} {} {w9} tail more", "a".repeat(30), "b".repeat(30));
    let body = head("?", &q);
    check!(body == format!("4. {} {}\u{2026}", "a".repeat(30), "b".repeat(30)));
    // exactly at the cap with a space next: the word that ends at 70 stays
    let q = format!("{} {} tail", "a".repeat(30), "b".repeat(39));
    check!(head("?", &q) == format!("4. {} {}\u{2026}", "a".repeat(30), "b".repeat(39)));
    // one word over the cap: a character boundary, as before
    check!(head("explain", &"x".repeat(100)) == format!("4. {}\u{2026}", "x".repeat(70)));
    let one = "\u{645}".repeat(100);
    check!(head("explain", &one) == format!("4. {}\u{2026}", "\u{645}".repeat(70)));
    // a long question (no quote involved) is cut at a space too
    let q = vec!["word"; 60].join(" ");
    let h = head(&q, "unrelated");
    let body = h.strip_prefix("4. ").unwrap();
    check!(body.chars().count() <= 160 && body.split(' ').all(|x| x == "word"));
}

/// The two real answers, as the transport reads them: the default-thinking run searched and has grounding
/// metadata; the thinking-low run did not search (its JSON `sources` are the model's own, and shown nowhere).
fn marks_blocks_from_real_answers() {
    use grimoire::ai_gemini::parse_response;
    let items = vec![
        AnswerItem { n: 1, question: "What is a snap election?".into(), quote: "snap elections".into(), answer: "An election called earlier than scheduled.".into(), source_kind: "web".into() },
        AnswerItem { n: 2, question: "Which ones?".into(), quote: "three center-left governments".into(), answer: "Denmark, Lithuania and Malta.".into(), source_kind: "background".into() },
    ];
    let searched = parse_response(200, real_fixture("resp_real_default.json").as_bytes()).unwrap();
    check!(searched.sources.len() == 2 && searched.queries.len() == 1);
    let blocks = ai_marks_blocks(&items, &searched.sources, &searched.queries);
    check!(blocks.len() == 6);
    check!(blocks[4] == Block::Searched(vec!["center-left governments in the EU 2024 Germany Malta Denmark".into()]));
    let Block::Sources(list) = &blocks[5] else {
        check!(false);
        return;
    };
    check!(list.len() == 2 && list[0].0 == 1 && list[1].0 == 2);
    check!(list[0].1 == "arabnews.com" && list[0].2.starts_with("https://vertexaisearch.cloud.google.com/grounding-api-redirect/"));
    check!(list[1].1 == "vreme.com");
    check!(list.iter().map(|s| (s.1.clone(), s.2.clone())).collect::<Vec<_>>() == searched.sources.iter().map(|s| (s.title.clone(), s.uri.clone())).collect::<Vec<_>>());
    // no search ran: no Searched line and no Sources block, though the model's JSON lists a source
    let plain = parse_response(200, real_fixture("resp_real_low.json").as_bytes()).unwrap();
    check!(plain.sources.is_empty() && plain.queries.is_empty() && plain.text.contains("\"sources\""));
    let blocks = ai_marks_blocks(&items, &plain.sources, &plain.queries);
    check!(blocks.len() == 4);
    check!(!blocks.iter().any(|b| matches!(b, Block::Sources(_) | Block::Searched(_))));
}

fn cap_blocks() {
    let f = fx("cap", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    let s = AiSettings { monthly_cap: 8.0, ..AiSettings::default() };
    let row = |iso: &str, cost: &str| format!("{iso}\texplain-marks\tgemini-3.8-flash\t1000\t0\t100\t0\t0\t{cost}\n");
    // 7.99 this month, 100.00 in November: only this month counts
    let tsv = format!("{}{}{}", row("2026-11-30T23:59:59Z", "100.000000"), row("2026-12-01T00:00:00Z", "7.000000"), row("2026-12-14T10:00:00Z", "0.990000"));
    std::fs::write(f.env.ai_dir.join("usage.tsv"), &tsv).unwrap();
    check_near!(month_spend(&f.env, NOW), 7.99, 1e-9);
    check!(!cap_allows(&f.env, &s, 0.02, NOW));
    check!(cap_allows(&f.env, &s, 0.01, NOW));
    // the next month starts at zero
    check_near!(month_spend(&f.env, NOW + 20 * 86400), 0.0, 1e-9);
    check!(cap_allows(&f.env, &s, 0.02, NOW + 20 * 86400));
    // damaged lines are skipped
    std::fs::write(f.env.ai_dir.join("usage.tsv"), format!("junk\n\n{}x\ty\n{}", "2026-12-01T00:00:00Z", row("2026-12-02T00:00:00Z", "1.5"))).unwrap();
    check_near!(month_spend(&f.env, NOW), 1.5, 1e-9);
    // the job refuses a run the estimate would push over, before any call
    std::fs::write(f.env.ai_dir.join("usage.tsv"), row("2026-12-14T10:00:00Z", "7.999999")).unwrap();
    check!(ai_write_request(&f.env, &explain()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(failed_message(&out).starts_with("cap") && f.calls().is_empty() && !f.work().exists());
    // searches above the month's free ones are charged by the thousand: 5,000 free, then $14 per 1,000
    std::fs::write(f.env.ai_dir.join("usage.tsv"), "2026-12-01T00:00:00Z\tp\tgemini-3.8-flash\t0\t0\t0\t0\t4999\t0\n").unwrap();
    let text = "{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{\\\"items\\\":[],\\\"sources\\\":[]}\"}]},\"finishReason\":\"STOP\",\
                \"groundingMetadata\":{\"webSearchQueries\":[\"a\",\"b\",\"c\"]}}],\"usageMetadata\":{\"promptTokenCount\":0,\"candidatesTokenCount\":0}}";
    std::fs::write(f.base.join("replies").join("1.json"), text).unwrap();
    check!(ai_write_request(&f.env, &AskRequest { web: true, ..explain() }) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    let last = f.usage().lines().last().unwrap().to_string();
    let cols: Vec<&str> = last.split('\t').collect();
    // 4,999 + 3 = 5,002: two of this run's searches are over the free 5,000
    check!(cols[7] == "3");
    check_near!(cols[8].parse::<f64>().unwrap(), 2.0 * 14.0 / 1000.0, 1e-6);
}

fn no_key_unavailable() {
    let f = fx("nokey", false, &[]);
    check!(ai_available(&f.env));
    std::fs::write(f.env.ai_dir.join("gemini_key"), "").unwrap();
    check!(!ai_available(&f.env));
    std::fs::write(f.env.ai_dir.join("gemini_key"), "  \n").unwrap();
    check!(!ai_available(&f.env));
    std::fs::remove_file(f.env.ai_dir.join("gemini_key")).unwrap();
    check!(!ai_available(&f.env));
    std::fs::write(f.env.ai_dir.join("gemini_key"), KEY).unwrap();
    check!(ai_available(&f.env));
    check!(!ai_available(&AiEnv { ai_dir: f.env.ai_dir.clone(), curl: String::new() }));
    check!(!ai_available(&AiEnv { ai_dir: f.base.join("nowhere"), curl: fake_curl() }));
    // a run without a key fails before any call
    std::fs::remove_file(f.env.ai_dir.join("gemini_key")).unwrap();
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(failed_message(&ai_run(&f.env, "spain", NOW)).starts_with("key") && f.calls().is_empty());
}

const UPLOAD_START: &str = "HTTP/2 200\r\nx-goog-upload-url: https://up/1\r\n\r\n";
const UPLOADED: &str = "{\"file\":{\"name\":\"files/abc\",\"uri\":\"https://generativelanguage.googleapis.com/v1beta/files/abc\",\"mimeType\":\"application/pdf\",\"state\":\"ACTIVE\"}}";

/// A fixture whose Zotero source is the tiny PDF, with a whole-book request written.
fn book_fx(tag: &str, replies: &[(&str, &str, &str, &str)]) -> Fx {
    let f = fx(tag, true, replies);
    let nbf = f.base.join("root/notebooks/spain/zotero_source.json");
    let t = std::fs::read_to_string(&nbf).unwrap();
    let from = t.find("\"pdf_local_path\":\"").unwrap() + "\"pdf_local_path\":\"".len();
    let to = from + t[from..].find('"').unwrap();
    std::fs::write(&nbf, format!("{}{}{}", &t[..from], tiny_pdf().display(), &t[to..])).unwrap();
    check!(ai_write_request(&f.env, &req("explain-marks", 1, PagesSel::ThisPage, ContextLevel::WholeBook)) == 0);
    f
}

fn is_upload(call: &str) -> bool {
    log_field(call, "url").contains("/upload/v1beta/files")
}

fn job_whole_book_uploads_pdf() {
    let f = book_fx("book", &[("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&reply("{\"items\":[],\"sources\":[]}"), "200", "", "")]);
    let out = ai_run(&f.env, "spain", NOW);
    check!(matches!(out, AskOutcome::Done { .. }));
    let calls = f.calls();
    check!(calls.len() == 3);
    check!(log_field(&calls[0], "url").contains("/upload/v1beta/files"));
    let body = log_field(&calls[2], "body");
    check!(body.contains("\"file_uri\":\"https://generativelanguage.googleapis.com/v1beta/files/abc\""));
    check!(!body.contains("\"inline_data\":{\"mime_type\":\"application/pdf\""));
    check!(body.contains("\"inline_data\":{\"mime_type\":\"image/png\""));
    check!(!f.work().exists());
    // the rule: a book always goes through the Files API, other PDFs only when they would not fit inline
    check!(pdf_needs_upload(0, 10, true));
    check!(!pdf_needs_upload(1 << 20, 1 << 20, false));
    check!(pdf_needs_upload(19 << 20, 2 << 20, false));
    // the limit is on the base64 body: 16 MB of files is 21.3 MB inline
    check!(!pdf_needs_upload(7 << 20, 7 << 20, false));
    check!(pdf_needs_upload(10 << 20, 6 << 20, false));
    check!(pdf_needs_upload(10 << 20, 10 << 20, false));
    // room is kept for the text and JSON: a PDF whose base64 alone is just under 20 MB goes through the Files API
    let just_under = |left: u64| (20u64 << 20).saturating_sub(left) / 4 * 3;
    check!(pdf_needs_upload(0, just_under(100 << 10), false));
    check!(!pdf_needs_upload(0, just_under(300 << 10), false));
}

fn job_whole_book_reuses_upload() {
    let ok = reply("{\"items\":[],\"sources\":[]}");
    let f = book_fx("book-reuse", &[("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&ok, "200", "", ""), (&ok, "200", "", "")]);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(f.calls().len() == 3 && is_upload(&f.calls()[0]));
    check!(std::fs::read_to_string(f.env.ai_dir.join("files.tsv")).unwrap_or_default().contains("files/abc"));
    // the next question about the book, an hour on: one call, the same file
    check!(matches!(ai_run(&f.env, "spain", NOW + 3600), AskOutcome::Done { .. }));
    let calls = f.calls();
    check!(calls.len() == 4 && !is_upload(&calls[3]));
    check!(log_field(&calls[3], "body").contains("\"file_uri\":\"https://generativelanguage.googleapis.com/v1beta/files/abc\""));
}

fn job_whole_book_expired_upload_is_sent_again() {
    let ok = reply("{\"items\":[],\"sources\":[]}");
    let f = book_fx("book-expired", &[("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&ok, "200", "", ""), ("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&ok, "200", "", ""), (&ok, "200", "", "")]);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    // 47 hours on: too old to trust (files go after 48), so it is uploaded again
    check!(matches!(ai_run(&f.env, "spain", NOW + 47 * 3600), AskOutcome::Done { .. }));
    let calls = f.calls();
    check!(calls.len() == 6 && is_upload(&calls[3]) && !is_upload(&calls[5]));
    // and the new upload is the one kept: an hour after that it is reused
    check!(matches!(ai_run(&f.env, "spain", NOW + 48 * 3600), AskOutcome::Done { .. }));
    check!(f.calls().len() == 6 + 1);
}

fn job_whole_book_rejected_reuse_uploads_again_once() {
    let ok = reply("{\"items\":[],\"sources\":[]}");
    let gone = "{\"error\":{\"code\":403,\"message\":\"You do not have permission to access the File abc or it may not exist.\",\"status\":\"PERMISSION_DENIED\"}}";
    let f = book_fx(
        "book-rejected",
        &[("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&ok, "200", "", ""), (gone, "403", "", ""), ("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&ok, "200", "", "")],
    );
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    // the API no longer has the file: one new upload, one more try, and the answer comes
    check!(matches!(ai_run(&f.env, "spain", NOW + 3600), AskOutcome::Done { .. }));
    let calls = f.calls();
    check!(calls.len() == 7 && !is_upload(&calls[3]) && is_upload(&calls[4]) && !is_upload(&calls[6]));
    // a refused key is not that: no second upload
    let f = book_fx("book-key", &[("", "200", "", UPLOAD_START), (UPLOADED, "200", "", ""), (&ok, "200", "", ""), ("{\"error\":{\"message\":\"API key not valid.\"}}", "400", "", "")]);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(failed_message(&ai_run(&f.env, "spain", NOW + 3600)).starts_with("key") && f.calls().len() == 4);
}

fn job_error_text_is_scrubbed() {
    let body = format!("{{\"error\":{{\"message\":\"bad request near {KEY} here\",\"status\":\"INVALID_ARGUMENT\"}}}}");
    let f = fx("scrub", true, &[(&body, "400", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    let m = failed_message(&out);
    check!(m.starts_with("http") && m.contains("bad request") && !m.contains(KEY) && !m.contains("TESTKEY"));
    check!(!f.result().contains(KEY));
    check!(!ai_finished_message(&f.env, "spain").contains(KEY));
    check!(!f.jobs().join("spain.result").exists() && !f.jobs().join("spain.req").exists());
    // a key that straddles the cut of the message (a block reason, which nothing upstream scrubs: "blocked: "
    // and 202 more characters, then the key; the cut at 216 leaves "AIzaT" of it unless it is taken out first)
    let body = format!("{{\"promptFeedback\":{{\"blockReason\":\"{}{KEY} tail\"}}}}", "x".repeat(202));
    let f = fx("scrub-straddle", true, &[(&body, "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    let m = failed_message(&ai_run(&f.env, "spain", NOW));
    check!(m.starts_with("blocked: xxx") && m.contains("***") && !m.contains("AIz"));
    check!(!f.result().contains("AIz") && !ai_finished_message(&f.env, "spain").contains("AIz"));
    // the API's own message is cut at 300 characters: the key is taken out of the reply before that
    let body = format!("{{\"error\":{{\"message\":\"{}{KEY} tail\",\"status\":\"INVALID_ARGUMENT\"}}}}", "x".repeat(297));
    let f = fx("scrub-straddle-300", true, &[(&body, "400", "", "")]);
    let net = grimoire::ai_gemini::AiNet { curl: fake_curl(), key: KEY.into(), work_dir: f.work() };
    let r = grimoire::ai_gemini::GeminiRequest { model: "m".into(), system: String::new(), parts: vec![grimoire::ai_gemini::Part::Text("t".into())], web_search: false, json_schema: None, thinking: None, max_output_tokens: 10 };
    match grimoire::ai_gemini::gemini_generate(&net, &r) {
        Err(grimoire::ai_gemini::GeminiError::Net(grimoire::net_curl::NetError::Http(400, m))) => check!(m.starts_with("xxx") && !m.contains("AIz")),
        _ => check!(false),
    }
    // a rejected key, a blocked prompt and a missing preset each have their own message
    for (tag, rep, want) in [("403", ("{}", "403", "", ""), "key"), ("blocked", ("{\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}", "200", "", ""), "blocked")] {
        let f = fx(&format!("scrub-{tag}"), true, &[rep]);
        check!(ai_write_request(&f.env, &explain()) == 0);
        check!(failed_message(&ai_run(&f.env, "spain", NOW)).starts_with(want));
    }
    let f = fx("scrub-nopreset", true, &[]);
    check!(ai_write_request(&f.env, &req("nope", 1, PagesSel::NewMarks, ContextLevel::Nearby)) == 0);
    check!(failed_message(&ai_run(&f.env, "spain", NOW)).starts_with("setup"));
    // no request at all
    check!(failed_message(&ai_run(&f.env, "ghost", NOW)).starts_with("setup"));
}

fn queue_refuses_unapplied_result() {
    let f = fx("queue", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    std::fs::create_dir_all(f.jobs()).unwrap();
    // an answer that has not been put in the notebook yet is never overwritten by a new run
    std::fs::write(f.jobs().join("spain.result"), "status = done\ninserts = 0\npages = 0\n").unwrap();
    check!(!ai_queue(&f.env, &explain()));
    check!(!bg_busy() && !f.jobs().join("spain.req").exists());
    // a stale queued or failed result goes when a fresh request is queued
    std::fs::write(f.jobs().join("spain.result"), "status = failed\nmessage = key\n").unwrap();
    check!(ai_queue(&f.env, &explain()));
    check!(!f.result().contains("failed"));
    check!(!ai_queue(&f.env, &explain()));
    let (mut kind, mut id, mut ms) = (-1, FixedStr::new(), 0);
    while bg_busy() && ms < 60000 {
        bg_poll_job(Some(&mut kind), Some(&mut id));
        if kind >= 0 {
            break;
        }
        sleep_ms(5);
        ms += 5;
    }
    check!(matches!(ai_take_result(&f.env, "spain"), Some(AskOutcome::Done { .. })));
    ai_clear_work(&f.env, "spain");
    // a bad id is no request
    check!(!ai_queue(&f.env, &AskRequest { nb_id: "../x".into(), ..explain() }));
}

fn request_roundtrip_and_env() {
    let f = fx("req", false, &[]);
    let r = AskRequest { nb_id: "spain".into(), at_page_id: 4, preset_id: "check-notes".into(), pages: PagesSel::Section, context: ContextLevel::WholeBook, web: true, instruction: String::new() };
    check!(ai_write_request(&f.env, &r) == 0);
    check!(ai_read_request(&f.env, "spain") == Some(r));
    for context in [ContextLevel::Nearby, ContextLevel::Section, ContextLevel::Digest, ContextLevel::WholeBook] {
        let r = AskRequest { context, ..explain() };
        check!(ai_write_request(&f.env, &r) == 0 && ai_read_request(&f.env, "spain") == Some(r));
    }
    let text = std::fs::read_to_string(f.jobs().join("spain.req")).unwrap();
    check!(text.contains("context = whole-book"));
    check!(ai_write_request(&f.env, &AskRequest { context: ContextLevel::Digest, ..explain() }) == 0);
    check!(std::fs::read_to_string(f.jobs().join("spain.req")).unwrap().contains("context = digest"));
    check!(ai_read_request(&f.env, "nobody").is_none());
    std::env::set_var("GRIMOIRE_AI_DIR", "/x/ai");
    std::env::set_var("GRIMOIRE_AI_CURL", "/x/curl");
    let e = ai_env();
    check!(e.ai_dir == PathBuf::from("/x/ai") && e.curl == "/x/curl");
    std::env::set_var("GRIMOIRE_AI_DIR", "");
    std::env::remove_var("GRIMOIRE_AI_CURL");
    let e = ai_env();
    check!(e.ai_dir == PathBuf::from(store_root()).join("ai") && e.curl.is_empty());
    std::env::remove_var("GRIMOIRE_AI_DIR");
}

// ---- applying a result: answer pages ----

fn reload(id: &str) -> NotebookInfo {
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info(id, &mut nb), 0);
    nb
}

fn papers_of(nb: &NotebookInfo) -> Vec<PaperKind> {
    (0..nb.npages()).map(|i| store_page_paper(nb, i)).collect()
}

fn page_name(nb: &NotebookInfo, pid: u32) -> String {
    let mut nav = Nav::default();
    nav_init(&mut nav);
    let _ = nav_load(nb.id.as_str(), &mut nav);
    nav_name(&nav, pid).to_string()
}

fn bg_file(nb: &NotebookInfo, pic: PaperKind) -> PathBuf {
    Path::new(&store_root()).join("notebooks").join(nb.id.as_str()).join("bg").join(format!("{:06x}.png", paper_image_id(pic)))
}

/// A fixture whose request ran and answered `TWO_ITEMS` (pages 2 and 3): the result waits to be applied.
fn answered(tag: &str) -> Fx {
    let f = fx(tag, true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { ref inserts, .. } if inserts.len() == 2));
    f
}

/// A grey picture of the page size with a bar at `y`, as a typeset answer page's PNG.
fn write_pic(path: &Path, y: usize) {
    let mut px = vec![255u8; (W * H) as usize];
    for row in y..y + 20 {
        for x in 50..400 {
            px[row * W as usize + x] = 0;
        }
    }
    let png = encode_png_gray(&px, W, H);
    assert!(!png.is_empty());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, png).unwrap();
}

/// Writes `jobs/spain.result` by hand: `inserts` are (after page id, picture, name, items), `pages` the page ids sent.
fn put_result(f: &Fx, inserts: &[(u32, &Path, &str, &str)], pages: &[u32]) {
    let mut t = format!("status = done\nsent = {}\ninserts = {}\n", pages.len(), inserts.len());
    for (i, (after, png, name, items)) in inserts.iter().enumerate() {
        t.push_str(&format!("insert.{i}.after = {after}\ninsert.{i}.png = {}\ninsert.{i}.name = {name}\ninsert.{i}.items = {items}\n", png.display()));
    }
    t.push_str(&format!("pages = {}\n", pages.len()));
    for (i, p) in pages.iter().enumerate() {
        t.push_str(&format!("page.{i} = {p},{:x},0,0\n", 0xabcdu64 + *p as u64));
    }
    std::fs::create_dir_all(f.jobs()).unwrap();
    std::fs::write(f.jobs().join("spain.result"), t).unwrap();
}

fn apply_inserts_after_page() {
    let f = answered("apply-after");
    let Some(AskOutcome::Done { inserts, .. }) = ai_take_result(&f.env, "spain") else {
        check!(false);
        return;
    };
    let png0 = std::fs::read(&inserts[0].png).unwrap();
    let ink2 = ink_of(&f.nb, 1);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    // [1, 2, A, 3, B, 4]: each answer right after the page it answers
    check!(nb.page_ids.len() == 6 && nb.page_ids[1] == 2 && nb.page_ids[3] == 3 && nb.page_ids[5] == 4);
    let (a, b) = (nb.page_ids[2], nb.page_ids[4]);
    let papers = papers_of(&nb);
    check!(paper_is_image(papers[2]) && !paper_is_document(papers[2]) && paper_image(PAPER_ROLE_TEMPLATE, paper_image_id(papers[2])) == papers[2]);
    check!(paper_is_image(papers[4]) && !paper_is_document(papers[4]));
    check!(papers[2] != papers[4]);
    // each named for its answered page as it stands once the answers before it are in: page 3 is p.4 now
    check!(page_name(&nb, a) == "Answers · p.2" && page_name(&nb, b) == "Answers · p.4");
    // the picture is the job's, kept in the notebook's bg/ and listed in its two ini files
    check!(std::fs::read(bg_file(&nb, papers[2])).unwrap() == png0);
    let bg = Path::new(&store_root()).join("notebooks/spain/bg");
    let pages_ini = std::fs::read_to_string(bg.join("pages.ini")).unwrap();
    check!(pages_ini.contains(&format!("p{a}={}", papers[2].0)) && pages_ini.contains(&format!("p{b}={}", papers[4].0)));
    check!(std::fs::read_to_string(bg.join("index.ini")).unwrap().contains(&format!("{:06x}=", paper_image_id(papers[2]))));
    // the answer state: items on their answer pages, the answer pages, the pictures, the fingerprints
    let st = answers_load(&f.env.ai_dir, "spain");
    check!(st.items.len() == 2 && st.items[0].n == 1 && st.items[0].page_id == 2 && st.items[0].answer_page_id == a);
    check!(st.items[1].n == 2 && st.items[1].page_id == 3 && st.items[1].answer_page_id == b && st.items[0].box_k == [200, 100, 260, 300]);
    check!(st.items[0].quote == "Reconquista" && st.items[1].quote == "q");
    check!(st.answer_pages.get(&a) == Some(&2) && st.answer_pages.get(&b) == Some(&3) && st.next_n == 3);
    check!(st.pictures.contains(&paper_image_id(papers[2])) && st.pictures.contains(&paper_image_id(papers[4])));
    check!(st.fingerprints.get(&2) == Some(&ink2) && st.fingerprints.contains_key(&3));
    // the job is over: nothing left of it
    check!(ai_take_result(&f.env, "spain").is_none() && !f.work().exists() && !f.jobs().join("spain.req").exists());
    // the notebook was left open at the same page
    check!(nb.last_page == 0 && reload("spain").page_ids == nb.page_ids);
}

fn apply_picture_key_matches_decoding() {
    let f = answered("apply-key");
    let Some(AskOutcome::Done { inserts, .. }) = ai_take_result(&f.env, "spain") else {
        check!(false);
        return;
    };
    check!(inserts.iter().all(|i| i.bg_key.is_some()));
    // copies of the pictures, to put in a result with no key (applied by decoding) once the first apply is over
    let keep = f.base.join("keep");
    std::fs::create_dir_all(&keep).unwrap();
    let copies: Vec<PathBuf> = inserts.iter().enumerate().map(|(i, ins)| {
        let c = keep.join(format!("{i}.png"));
        std::fs::copy(&ins.png, &c).unwrap();
        c
    }).collect();
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    let before = nb.page_ids.clone();
    put_result(&f, &[(2, &copies[0], "Answers · p.2", ""), (3, &copies[1], "Answers · p.3", "")], &[2, 3]);
    // the same pictures claim the same ids either way: the pages that are on them are reused, none added
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0));
    check!(nb.page_ids == before);
}

fn apply_keeps_zotero_mapping() {
    let f = answered("apply-zmap");
    let mut nb = reload("spain");
    let by_id = |nb: &NotebookInfo| -> Vec<(u32, Option<u32>)> {
        let map = grimoire::zotero_ink::pdf_page_index_map(&papers_of(nb), 3);
        nb.page_ids.iter().copied().zip(map).collect()
    };
    let before = by_id(&nb);
    check!(before.iter().filter(|(_, m)| m.is_some()).count() == 3);
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    let after = by_id(&nb);
    check!(after.len() == 6);
    // every page that was there maps to the same PDF page, and the new ones to none
    for (pid, m) in &before {
        check!(after.iter().find(|(p, _)| p == pid).map(|(_, m2)| m2) == Some(m));
    }
    check!(after.iter().filter(|(p, _)| !before.iter().any(|(q, _)| q == p)).all(|(_, m)| m.is_none()));
}

fn apply_after_page_deleted_appends() {
    let f = answered("apply-deleted");
    let mut nb = reload("spain");
    // the owner deleted page 3 (index 2) while the job ran: its answer goes to the end
    check!(store_delete_page(&mut nb, 2) == 0 && nb.page_ids == vec![1, 2, 4]);
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    check!(nb.page_ids.len() == 5 && nb.page_ids[2] != 0 && nb.page_ids[1] == 2);
    let (a, b) = (nb.page_ids[2], nb.page_ids[4]);
    check!(nb.page_ids[3] == 4);
    check!(page_name(&nb, a) == "Answers · p.2" && page_name(&nb, b) == "Answers · p.3");
    check!(!paper_is_document(store_page_paper(&nb, 4)) && paper_is_image(store_page_paper(&nb, 4)));
    let st = answers_load(&f.env.ai_dir, "spain");
    check!(st.items.iter().any(|i| i.n == 2 && i.answer_page_id == b) && st.answer_pages.get(&b) == Some(&3));
}

fn apply_after_restart() {
    let f = answered("apply-restart");
    // everything in memory is gone: the notebook and the env are read again from disk
    let env = ai_env();
    check!(env.ai_dir == f.env.ai_dir);
    let mut nb = reload("spain");
    check!(matches!(ai_take_result(&env, "spain"), Some(AskOutcome::Done { .. })));
    check!(ai_apply_pending(&mut nb, &env) == Ok(2));
    check!(reload("spain").page_ids.len() == 6);
    check!(answers_load(&env.ai_dir, "spain").items.len() == 2);
}

fn apply_twice_is_noop() {
    let f = answered("apply-twice");
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    let (ids, st) = (nb.page_ids.clone(), answers_load(&f.env.ai_dir, "spain"));
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0));
    check!(nb.page_ids == ids && reload("spain").page_ids == ids && answers_load(&f.env.ai_dir, "spain") == st);
    // a crash after the state was saved but before the job's files were removed: the result is still there
    let again = answered("apply-twice-crash");
    let mut nb = reload("spain");
    let Some(AskOutcome::Done { inserts, pages }) = ai_take_result(&again.env, "spain") else {
        check!(false);
        return;
    };
    let kept: Vec<(PathBuf, Vec<u8>)> = inserts.iter().map(|i| (i.png.clone(), std::fs::read(&i.png).unwrap())).collect();
    let result = std::fs::read(again.jobs().join("spain.result")).unwrap();
    check!(ai_apply_pending(&mut nb, &again.env) == Ok(2));
    let (ids, st) = (nb.page_ids.clone(), answers_load(&again.env.ai_dir, "spain"));
    for (p, bytes) in &kept {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    std::fs::write(again.jobs().join("spain.result"), result).unwrap();
    check!(pages.len() == 2);
    check!(ai_apply_pending(&mut nb, &again.env) == Ok(0));
    check!(nb.page_ids == ids && answers_load(&again.env.ai_dir, "spain") == st);
    check!(ai_take_result(&again.env, "spain").is_none());
}

fn apply_midway_failure_is_rerunnable() {
    let f = fx("apply-midway", true, &[]);
    let (p1, p2, p3) = (f.base.join("w/answer-1.png"), f.base.join("w/answer-2.png"), f.base.join("w/answer-3.png"));
    write_pic(&p1, 100);
    write_pic(&p3, 300);
    // the second picture cannot be read (a directory is there: an error that is no "missing")
    std::fs::create_dir_all(&p2).unwrap();
    put_result(&f, &[(2, &p1, "Answers · p.2", "1,2,10,20,30,40"), (2, &p2, "Answers · p.2 (2)", ""), (2, &p3, "Answers · p.2 (3)", "")], &[2]);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env).is_err());
    // the result and the pictures are kept for the next run; the page that was in is in
    check!(f.jobs().join("spain.result").exists() && p1.exists());
    check!(nb.page_ids.len() == 5 && nb.page_ids[1] == 2);
    let first = nb.page_ids[2];
    // fixed: the next run adds the others once, after the first, and nothing twice
    std::fs::remove_dir_all(&p2).unwrap();
    write_pic(&p2, 200);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    check!(nb.page_ids.len() == 7 && nb.page_ids[2] == first && nb.page_ids[5] == 3 && nb.page_ids[6] == 4);
    let papers = papers_of(&nb);
    check!((2..5).all(|i| paper_is_image(papers[i]) && !paper_is_document(papers[i])));
    check!(papers[2] != papers[3] && papers[3] != papers[4] && papers[2] != papers[4]);
    check!(page_name(&nb, nb.page_ids[3]) == "Answers · p.2 (2)" && page_name(&nb, nb.page_ids[2]) == "Answers · p.2");
    let st = answers_load(&f.env.ai_dir, "spain");
    check!(st.items.len() == 1 && st.items[0].answer_page_id == first && st.fingerprints.contains_key(&2));
    check!(st.answer_pages.len() == 3 && !f.jobs().join("spain.result").exists());
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0) && nb.page_ids.len() == 7);
}

fn apply_long_answer_stays_together() {
    let f = fx("apply-long", true, &[]);
    let pics: Vec<PathBuf> = (1..=3).map(|k| f.base.join(format!("w/answer-{k}.png"))).collect();
    for (i, p) in pics.iter().enumerate() {
        write_pic(p, 100 + 60 * i);
    }
    // a second answer goes before the first document page, and one after a page that is not there any more
    let q = f.base.join("w/answer-4.png");
    write_pic(&q, 500);
    put_result(
        &f,
        &[(2, &pics[0], "Answers · p.2", "1,2,1,2,3,4"), (2, &pics[1], "Answers · p.2 (2)", ""), (2, &pics[2], "Answers · p.2 (3)", ""), (0, &q, "Background brief", "")],
        &[2],
    );
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(4));
    // [brief, 1, 2, A, A2, A3, 3, 4]: the brief before the first document page (1); A, A2, A3 in order after 2
    let names: Vec<String> = nb.page_ids.iter().map(|&p| page_name(&nb, p)).collect();
    check!(nb.page_ids.len() == 8 && nb.page_ids[1] == 1 && nb.page_ids[2] == 2 && nb.page_ids[6] == 3 && nb.page_ids[7] == 4);
    check!(names[0] == "Background brief" && names[3] == "Answers · p.2" && names[4] == "Answers · p.2 (2)" && names[5] == "Answers · p.2 (3)");
    let st = answers_load(&f.env.ai_dir, "spain");
    check!(st.items.len() == 1 && st.items[0].answer_page_id == nb.page_ids[3]);
    check!(st.answer_pages.get(&nb.page_ids[0]) == Some(&0) && st.answer_pages.get(&nb.page_ids[5]) == Some(&2));
    // a mark answered on the page the notebook was left on keeps it: the open page is still page 1
    check!(nb.page_ids[nb.last_page as usize] == 1);
}

fn apply_only_done_results() {
    let f = fx("apply-notdone", true, &[]);
    let mut nb = reload("spain");
    // no result, a queued one and a failed one: nothing happens, and nothing is deleted
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0));
    std::fs::create_dir_all(f.jobs()).unwrap();
    std::fs::write(f.jobs().join("spain.result"), "status = queued\n").unwrap();
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0) && f.jobs().join("spain.result").exists());
    std::fs::write(f.jobs().join("spain.result"), "status = failed\nmessage = http: 500\n").unwrap();
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0) && f.jobs().join("spain.result").exists());
    check!(nb.page_ids.len() == 4 && !f.env.ai_dir.join("answers/spain.ini").exists());
}

fn apply_missing_picture_is_skipped() {
    let f = fx("apply-missing", true, &[]);
    let (p1, gone) = (f.base.join("w/answer-1.png"), f.base.join("w/answer-9.png"));
    write_pic(&p1, 100);
    put_result(&f, &[(2, &gone, "Answers · p.2", "1,2,1,2,3,4"), (3, &p1, "Answers · p.3", "")], &[2]);
    let mut nb = reload("spain");
    // a picture that is gone for good is left out (a run that fails every time would keep the job for ever)
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(1));
    check!(nb.page_ids.len() == 5 && nb.page_ids[2] == 3 && !f.jobs().join("spain.result").exists());
    check!(answers_load(&f.env.ai_dir, "spain").fingerprints.contains_key(&2));
}

fn page_after_answer_not_inheriting() {
    let f = answered("apply-inherit");
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    let answer = store_page_paper(&nb, 2);
    check!(paper_is_image(answer) && !paper_is_document(answer));
    // a page added after an answer page does not get its picture: the notebook's own paper
    check!(store_new_page_paper(&nb, answer) != answer && store_new_page_paper(&nb, answer) == nb.paper);
    check!(store_add_page(&mut nb, 3, answer) == 0);
    check!(store_page_paper(&nb, 3) == nb.paper);
    // a template's picture is still passed on, as before
    let tpl = paper_image(PAPER_ROLE_TEMPLATE, 0x777);
    check!(store_new_page_paper(&nb, tpl) == tpl);
    // the answer pages keep their pictures
    check!(store_page_paper(&nb, 2) == answer);
}

fn apply_records_pages_with_nothing_found() {
    let f = fx("apply-empty", true, &[(&reply("{\"items\":[],\"sources\":[]}"), "200", "", "")]);
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { ref inserts, .. } if inserts.is_empty()));
    let (presets, settings, _) = ai_load_or_init(&f.env.ai_dir);
    let preset = presets.iter().find(|p| p.id == "explain-marks").unwrap();
    let mut nb = reload("spain");
    let plan = |nb: &NotebookInfo| plan_ask(nb, 0, preset, PagesSel::NewMarks, ContextLevel::Nearby, &settings, &answers_load(&f.env.ai_dir, "spain"));
    check!(plan(&nb).targets.len() == 2);
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(0));
    check!(nb.page_ids.len() == 4);
    // the model found nothing on pages 2 and 3, but they are answered: not sent (or billed) again
    check!(plan(&nb).targets.is_empty());
    check!(ai_take_result(&f.env, "spain").is_none());
}

const BOX_REPLY: &str = r#"{"items":[
 {"page":1,"box":[100,100,300,500],"quote":"","question":"Explain simply","answer":"Plain words.","source_kind":"background","sources":[]}],
 "sources":[],"prompts":[{"id":1,"text":"Explain this simply"}]}"#;

fn handwritten() -> AskRequest {
    req(HANDWRITTEN_ID, 1, PagesSel::ThisPage, ContextLevel::Nearby)
}

/// A box on page 1 (id 1), saved for the notebook.
fn put_box(f: &Fx) {
    let mut p = NotebookPrompts { next_id: 1, boxes: vec![] };
    check!(prompts_add(&mut p, 1, [100, 100, 500, 300]) == 1);
    check!(prompts_save(&f.env.ai_dir, "spain", &p) == 0);
}

fn prompt_text_reaches_the_box() {
    let f = fx("prompt-text", false, &[(&reply(BOX_REPLY), "200", "", "")]);
    put_box(&f);
    check!(ai_write_request(&f.env, &handwritten()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(matches!(out, AskOutcome::Done { ref inserts, .. } if inserts.len() == 1));
    // the request carried the box, and the handwritten schema (with prompts) went to the model
    let calls = f.calls();
    check!(calls.len() == 1);
    let body = log_field(&calls[0], "body");
    check!(body.contains("PROMPT 1 on p.1") && body.contains("= [100, 100, 300, 500]"));
    check!(body.contains("\"responseJsonSchema\"") && body.contains("\"required\": [\"items\", \"sources\", \"prompts\"]"));
    // the result file has the model's reading, the text in hex
    let r = f.result();
    check!(r.contains("prompts") && r.lines().any(|l| l.replace(' ', "").starts_with("prompt.0=1,")));
    check!(ai_result_prompts(&f.env, "spain") == vec![(1, "Explain this simply".to_string())]);
    // the box is not touched until the answer is applied
    check!(!prompts_load(&f.env.ai_dir, "spain").boxes[0].asked);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(1));
    let p = prompts_load(&f.env.ai_dir, "spain");
    check!(p.boxes.len() == 1 && p.boxes[0].asked && p.boxes[0].text == "Explain this simply");
    check!(p.boxes[0].box_k == [100, 100, 500, 300]);
    // the badge item sits on the box's box
    let st = answers_load(&f.env.ai_dir, "spain");
    check!(st.items.len() == 1 && st.items[0].box_k == p.boxes[0].box_k && st.items[0].page_id == 1);
    check!(st.prompts == p);
    // the result is gone with the job, and no prompt lines are read from nothing
    check!(ai_result_prompts(&f.env, "spain").is_empty());
}

fn missing_prompts_field_is_fine() {
    let no_prompts = r#"{"items":[
 {"page":1,"box":[100,100,300,500],"quote":"","question":"","answer":"Plain words.","source_kind":"background","sources":[]}],
 "sources":[]}"#;
    let f = fx("prompt-missing", false, &[(&reply(no_prompts), "200", "", "")]);
    put_box(&f);
    // a box that already has text keeps it when the model reads none
    let mut p = prompts_load(&f.env.ai_dir, "spain");
    p.boxes[0].text = "typed before".into();
    check!(prompts_save(&f.env.ai_dir, "spain", &p) == 0);
    check!(ai_write_request(&f.env, &handwritten()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(ai_result_prompts(&f.env, "spain") == vec![(1, String::new())]);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(1));
    let p = prompts_load(&f.env.ai_dir, "spain");
    check!(p.boxes[0].asked && p.boxes[0].text == "typed before");
    // an asked box is not sent again: the same request now has no box to follow, and goes nowhere
    check!(f.calls().len() == 1);
    check!(ai_write_request(&f.env, &handwritten()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Failed(ref m) if m == "no_prompt"));
    check!(f.calls().len() == 1);
}

fn handwritten_run_with_no_box_makes_no_call() {
    // a queued retry whose box was deleted meanwhile: no box on the notebook at all
    let f = fx("prompt-gone", false, &[(&reply(BOX_REPLY), "200", "", "")]);
    check!(ai_write_request(&f.env, &handwritten()) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(matches!(out, AskOutcome::Failed(ref m) if m == "no_prompt"));
    check!(f.calls().is_empty());
    check!(ai_result_message(&out, 0) == "Ask: no prompt box to follow");
}

const TYPED_REPLY: &str = r#"{"items":[
 {"page":1,"box":[100,100,300,500],"quote":"","question":"compare this with chapter 2","answer":"Plain words.","source_kind":"background","sources":[]}],
 "sources":[]}"#;

fn typed_req(text: &str) -> AskRequest {
    AskRequest { instruction: text.into(), ..req(TYPED_ID, 1, PagesSel::ThisPage, ContextLevel::Nearby) }
}

fn typed_request_round_trip() {
    let f = fx("typed-rt", false, &[]);
    let text = "Explain, = \"this\"\n\u{633}\u{644}\u{627}\u{645}";
    check!(ai_queue(&f.env, &typed_req(text)));
    let r = ai_read_request(&f.env, "spain").unwrap();
    check!(r.instruction == text && r.preset_id == "typed");
    // the file holds the text in hex, on one line
    let file = std::fs::read_to_string(f.jobs().join("spain.req")).unwrap();
    check!(file.lines().filter(|l| l.starts_with("instruction")).count() == 1 && !file.contains("Explain"));
    // no text: no key, and a file without the key reads as empty
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(!std::fs::read_to_string(f.jobs().join("spain.req")).unwrap().contains("instruction"));
    check!(ai_read_request(&f.env, "spain").unwrap().instruction.is_empty());
}

fn typed_run_sends_the_text() {
    let f = fx("typed-run", false, &[(&reply(TYPED_REPLY), "200", "", "")]);
    check!(ai_write_request(&f.env, &typed_req("compare this with chapter 2")) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(matches!(out, AskOutcome::Done { ref inserts, .. } if inserts.len() == 1));
    let calls = f.calls();
    check!(calls.len() == 1);
    check!(log_field(&calls[0], "body").contains("compare this with chapter 2"));
    let u = f.usage();
    check!(u.lines().count() == 1 && u.split('\t').nth(1) == Some("typed"));
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(1));
}

fn typed_without_text_fails() {
    let f = fx("typed-none", false, &[(&reply(TYPED_REPLY), "200", "", "")]);
    check!(ai_write_request(&f.env, &typed_req("")) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(matches!(out, AskOutcome::Failed(ref m) if m.starts_with("setup")));
    check!(f.calls().is_empty());
}

fn other_queries_leave_the_boxes_alone() {
    let f = fx("prompt-other", true, &[(&reply(TWO_ITEMS), "200", "", "")]);
    put_box(&f);
    check!(ai_write_request(&f.env, &explain()) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(ai_result_prompts(&f.env, "spain").is_empty());
    // the other query's request has the plain schema (no prompts)
    let body = log_field(&f.calls()[0], "body");
    check!(!body.contains("\"required\": [\"items\", \"sources\", \"prompts\"]"));
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &f.env) == Ok(2));
    check!(!prompts_load(&f.env.ai_dir, "spain").boxes[0].asked);
}

/// Every answer query asks for formulas in LaTeX; the vocab and quiz-grading runs, which answer in JSON for the
/// cards, do not. fork: Ask
fn system_has_math_rule() {
    check!(answer_system("P", None, "explain-marks").ends_with(MATH_RULE));
    check!(answer_system("P", None, "explain-marks") == format!("P\n\n{MATH_RULE}"));
    check!(answer_system("P", Some("K"), grimoire::vocab_quiz::GRADE_QUIZ_ID) == "P\n\nK");
    check!(answer_system("P", None, grimoire::vocab_ask::VOCAB_ID) == "P");
}

#[test]
fn test_ask_job() {
    run!(system_has_math_rule);
    run!(job_explain_done);
    run!(job_offline_keeps_request);
    run!(job_bad_json_inserts_nothing);
    run!(job_empty_items_records_fingerprints);
    run!(job_unknown_page_goes_to_first_sent);
    run!(job_context_page_items_are_dropped);
    run!(job_real_boxes_are_ymin_first);
    run!(job_thinking_and_timeout);
    run!(job_nothing_new_makes_no_call);
    run!(job_page_output_placement);
    run!(marks_blocks_list_only_grounding_sources);
    run!(marks_blocks_note_unsearched_web_answers);
    run!(marks_blocks_headings);
    run!(marks_blocks_headings_cut_at_a_space);
    run!(marks_blocks_strip_undrawable);
    run!(marks_blocks_from_real_answers);
    run!(cap_blocks);
    run!(no_key_unavailable);
    run!(job_whole_book_uploads_pdf);
    run!(job_whole_book_reuses_upload);
    run!(job_whole_book_expired_upload_is_sent_again);
    run!(job_whole_book_rejected_reuse_uploads_again_once);
    run!(apply_picture_key_matches_decoding);
    run!(job_error_text_is_scrubbed);
    run!(queue_refuses_unapplied_result);
    run!(apply_inserts_after_page);
    run!(apply_keeps_zotero_mapping);
    run!(apply_after_page_deleted_appends);
    run!(apply_after_restart);
    run!(apply_twice_is_noop);
    run!(apply_midway_failure_is_rerunnable);
    run!(apply_long_answer_stays_together);
    run!(apply_only_done_results);
    run!(apply_missing_picture_is_skipped);
    run!(page_after_answer_not_inheriting);
    run!(apply_records_pages_with_nothing_found);
    run!(prompt_text_reaches_the_box);
    run!(missing_prompts_field_is_fine);
    run!(handwritten_run_with_no_box_makes_no_call);
    run!(other_queries_leave_the_boxes_alone);
    run!(request_roundtrip_and_env);
    run!(typed_request_round_trip);
    run!(typed_run_sends_the_text);
    run!(typed_without_text_fails);
    done();
}

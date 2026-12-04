//! Book digest: the background job over the fake curl, a four-page notebook of which three pages are
//! document papers (with `digest_min_pages` set to 3 in the scratch settings), and the digest store. // fork: Digest

mod testlib;
use grimoire::ai_context::render_paper_grey;
use grimoire::ai_job::AiEnv;
use grimoire::digest::*;
use grimoire::digest_job::*;
use grimoire::json_min::*;
use grimoire::prelude::*;
use grimoire::send_record::send_utc_iso;
use std::path::{Path, PathBuf};
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;
const KEY: &str = "AIzaTESTKEY";
/// 2026-12-15 12:00:00 UTC
const NOW: i64 = 1_797_336_000;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/digest")
}

fn book_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain")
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

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(60.0, y), (160.0, y + 10.0), (260.0, y)]));
    assert_eq!(store_save_page(nb, index, &p), 0);
}

struct Fx {
    env: AiEnv,
    nb: NotebookInfo,
    base: PathBuf,
    log: PathBuf,
    replies: PathBuf,
}

impl Fx {
    fn jobs(&self) -> PathBuf {
        self.env.ai_dir.join("jobs")
    }
    fn work(&self) -> PathBuf {
        self.jobs().join("spain.digest")
    }
    fn result(&self) -> String {
        std::fs::read_to_string(self.jobs().join("spain.digest.result")).unwrap_or_default()
    }
    fn usage(&self) -> String {
        std::fs::read_to_string(self.env.ai_dir.join("usage.tsv")).unwrap_or_default()
    }
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().map(|l| l.to_string()).collect()
    }
    fn digest_file(&self, key: &str) -> PathBuf {
        digest_path(&self.env.ai_dir, key)
    }
    fn nb_dir(&self) -> PathBuf {
        self.base.join("root/notebooks/spain")
    }
}

/// A fresh scratch store/AI dir: three document pages (p1, p3, p4), a key, the fake curl and the small book
/// settings. The fixture's Zotero sidecar is removed so the plan needs no PDF worker.
fn fx(tag: &str, replies: &[&str]) -> Fx {
    let base = PathBuf::from(tl_tmp()).join(format!("digest-job-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    copy_dir(&book_fixture_dir(), &root.join("notebooks").join("spain"));
    let _ = std::fs::remove_file(root.join("notebooks/spain/zotero_source.json"));
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);

    let ai_dir = base.join("ai");
    std::fs::create_dir_all(&ai_dir).unwrap();
    std::fs::write(ai_dir.join("gemini_key"), format!("{KEY}\n")).unwrap();
    std::fs::write(ai_dir.join("settings.ini"), "digest_min_pages = 3\ndigest_chunk = 2\n").unwrap();
    let rd = base.join("replies");
    std::fs::create_dir_all(&rd).unwrap();
    for (i, body) in replies.iter().enumerate() {
        std::fs::write(rd.join(format!("{}.json", i + 1)), body).unwrap();
    }
    let log = base.join("calls.log");
    std::env::set_var("FAKE_CURL_LOG", &log);
    std::env::set_var("FAKE_CURL_REPLY_DIR", &rd);
    std::env::set_var("GRIMOIRE_AI_CURL", fake_curl());
    std::env::set_var("GRIMOIRE_AI_DIR", &ai_dir);
    std::env::set_var("GRIMOIRE_WORK_EXE", env!("CARGO_BIN_EXE_grimoire-headless"));
    std::env::remove_var("GRIMOIRE_AI_DOCS");
    Fx { env: AiEnv { ai_dir, curl: fake_curl() }, nb, base, log, replies: rd }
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
         \"usageMetadata\":{{\"promptTokenCount\":1200,\"candidatesTokenCount\":420,\"thoughtsTokenCount\":80}}}}",
        esc(text)
    )
}

fn good(n: usize) -> String {
    if n == 1 {
        std::fs::read_to_string(fixture_dir().join("reply.json")).unwrap()
    } else {
        reply(&format!("{{\"title\":\"Chapter {n}\",\"summary\":\"The {n}th chapter.\",\"terms\":\"x — y\",\"argument\":\"A claim.\"}}"))
    }
}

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

fn req(kind: DigestKind, upto: u32) -> DigestRequest {
    DigestRequest { nb_id: "spain".into(), kind, upto_pdf_page: upto }
}

fn write_source_record(dir: &Path) {
    std::fs::write(dir.join("source.ini"), format!("file=sha256:{}:1:{}\n", "0".repeat(64), "0".repeat(32))).unwrap();
}

fn build_upto_writes_entries_and_ledger() {
    let f = fx("entries", &[&good(1), &good(2)]);
    check!(digest_key(&f.nb, &f.env) == "nb-spain");
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 3)) == 0);
    check!(digest_read_request(&f.env, "spain") == Some(req(DigestKind::Upto, 3)));
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(2));

    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 2 && d.pages == 3);
    check!(d.entries[0].first == 1 && d.entries[0].last == 2 && d.entries[0].title == "The Beginning");
    check!(d.entries[0].source == "names" && d.entries[0].model == "gemini-3.1-flash-lite");
    check!(d.entries[0].built == "2026-12-15T12:00:00Z" && d.entries[0].summary.starts_with("A first chapter."));
    check!(d.entries[1].first == 3 && d.entries[1].last == 3 && d.entries[1].title == "Chapter 2");
    check!(f.digest_file("nb-spain").exists());
    let u = f.usage();
    check!(u.lines().count() == 2);
    let cols: Vec<&str> = u.lines().next().unwrap().split('\t').collect();
    check!(cols.len() == 9 && cols[0] == "2026-12-15T12:00:00Z" && cols[1] == "digest" && cols[2] == "gemini-3.1-flash-lite");
    check!(cols[3] == "1200" && cols[5] == "420" && cols[6] == "80" && cols[7] == "0");
    check_near!(cols[8].parse::<f64>().unwrap(), 1200.0 * 0.25 / 1e6 + (420.0 + 80.0) * 1.5 / 1e6, 1e-6);
    check!(f.calls().len() == 2 && !f.work().exists());
    check!(!u.contains(KEY));
}

fn request_uses_medium_resolution_and_no_ink() {
    let f = fx("medium", &[&good(1)]);
    // Page 2 is not a document paper; make it blank so paper-only rendering must be all white.
    let blank = page_new(W, H, PAPER_BLANK);
    check!(store_save_page(&f.nb, 1, &blank) == 0);
    let (before, bw, bh) = render_paper_grey(&f.nb, 1, DPI).unwrap_or_default();
    check!(bw == W && bh == H && before.iter().all(|&v| v == 255));
    draw_line(&f.nb, 1, 200.0);
    let (after, aw, ah) = render_paper_grey(&f.nb, 1, DPI).unwrap_or_default();
    check!(aw == W && ah == H && after.iter().all(|&v| v == 255) && after == before);
    // The chapter pictures themselves are paper-only too, and go out at MEDIUM.
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 2)) == 0);
    let built = digest_build_upto(&f.env, &f.nb, 2, NOW);
    check!(built == Ok(1));
    let body = log_field(&f.calls()[0], "body");
    check!(body.contains("\"media_resolution\":{\"level\":\"MEDIA_RESOLUTION_MEDIUM\"}"));
    check!(!body.contains("MEDIA_RESOLUTION_HIGH") && !body.contains("MEDIA_RESOLUTION_LOW"));
    check!(body.contains("paper only") && body.contains("PDF pages 1-2"));
}

fn two_notebooks_share_one_digest() {
    let f = fx("share", &[&good(1), &good(2)]);
    write_source_record(&f.nb_dir());
    let key = "0".repeat(64);
    check!(digest_key(&f.nb, &f.env) == key);
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 3)) == 0);
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(2));
    let first = std::fs::read(f.digest_file(&key)).unwrap();

    let second_dir = f.base.join("root/notebooks/portugal");
    copy_dir(&f.nb_dir(), &second_dir);
    let mut nb2 = NotebookInfo::default();
    check!(store_load_info("portugal", &mut nb2) == 0);
    check!(digest_key(&nb2, &f.env) == key);
    check!(digest_build_upto(&f.env, &nb2, 3, NOW) == Ok(0));
    check!(f.calls().len() == 2);
    check!(std::fs::read(f.digest_file(&key)).unwrap() == first);
    check!(digest_load(&f.env.ai_dir, &key).entries.len() == 2);
}

fn offline_returns_queued_and_keeps_request() {
    let f = fx("offline", &["", &good(1), &good(2)]);
    std::fs::write(f.replies.join("1.exit"), "6").unwrap(); // curl: no network
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 3)) == 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 1);
    check!(digest_read_result(&f.env, "spain") == Some(DigestOutcome::Queued));
    check!(f.jobs().join("spain.digest.req").exists());
    check!(f.result().lines().any(|l| l == "status = queued"));
    check!(f.usage().is_empty() && !f.work().exists() && !f.digest_file("nb-spain").exists());
    check!(digest_result_message(&DigestOutcome::Queued) == "Digest: no connection, will retry later");

    check!(!bg_busy() && !bg_pending(BgKind::Digest, "spain"));
    digest_retry_queued(&f.env);
    check!(bg_pending(BgKind::Digest, "spain"));
    digest_retry_queued(&f.env);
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
    check!(kind == BgKind::Digest as i32 && id.as_str() == "spain" && res == 0 && bg_last_exit() == 0);
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Done { built: 2 })));
    check!(f.calls().len() == 3);
    digest_retry_queued(&f.env);
    check!(!bg_pending(BgKind::Digest, "spain"));
}

fn cap_reached_stops_before_call() {
    let f = fx("cap", &[&good(1)]);
    let month: String = send_utc_iso(wall_time()).chars().take(7).collect();
    std::fs::write(f.env.ai_dir.join("usage.tsv"), format!("{month}-01T00:00:00Z\tdigest\tgemini-3.1-flash-lite\t0\t0\t0\t0\t0\t7.999999\n")).unwrap();
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 3)) == 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 1);
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Failed(m)) if m == "cap"));
    check!(digest_result_message(&DigestOutcome::Failed("cap".into())) == "Digest: monthly limit reached");
    check!(f.calls().is_empty() && !f.digest_file("nb-spain").exists() && !f.work().exists());
    check!(f.usage().lines().count() == 1);
}

fn bad_json_answer_skips_entry_file_intact() {
    let f = fx("badjson", &[&good(1), &reply("Here are your chapter notes: ..."), &good(2)]);
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 3)) == 0);
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(1));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 1 && d.entries[0].first == 1 && d.entry(3, 3).is_none());
    let before = std::fs::read(f.digest_file("nb-spain")).unwrap();
    check!(f.usage().lines().count() == 2 && !f.work().exists());
    // A later run keeps the chapter it did build and builds only the one that was skipped.
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(1));
    let after = digest_load(&f.env.ai_dir, "nb-spain");
    check!(after.entries.len() == 2 && after.entry(1, 2).is_some() && after.entry(3, 3).is_some());
    check!(std::fs::read(f.digest_file("nb-spain")).unwrap() != before);
    check!(f.calls().len() == 3 && f.usage().lines().count() == 3);
}

fn title_crop_sent_for_links_chapters() {
    let f = fx("links", &[&good(1)]);
    std::fs::copy(fixture_dir().join("links.ini"), f.nb_dir().join("links.ini")).unwrap();
    draw_line(&f.nb, 1, 70.0); // ink inside the first contents-page link area
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 1)) == 0);
    check!(digest_build_upto(&f.env, &f.nb, 1, NOW) == Ok(1));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 1 && d.entries[0].source == "links");
    let body = log_field(&f.calls()[0], "body");
    check!(body.contains("The reader's handwritten title for this chapter:"));
    check!(body.contains("MEDIA_RESOLUTION_LOW") && body.contains("MEDIA_RESOLUTION_MEDIUM"));
}

fn bg_kind_digest_runs_job() {
    let f = fx("bg", &[&good(1)]);
    let one = req(DigestKind::Upto, 2);
    check!(digest_queue(&f.env, &one));
    check!(digest_read_request(&f.env, "spain") == Some(one));
    check!(bg_pending(BgKind::Digest, "spain"));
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
    check!(kind == BgKind::Digest as i32 && id.as_str() == "spain" && res == 0 && bg_last_exit() == 0);
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Done { built: 1 })));
    check!(f.calls().len() == 1);
    check!(digest_finished_message(&f.env, "spain") == "Digest: 1 chapter added");
    check!(!f.jobs().join("spain.digest.result").exists() && !f.jobs().join("spain.digest.req").exists());
}

/// A three-page PDF whose outline has two items, "Alpha" on page 1 and "Beta" on page 2 (xref table written
/// out in full, so the worker reads it without repair).
fn outline_pdf() -> Vec<u8> {
    let mut objs: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".into(),
    ];
    for _ in 0..3 {
        objs.push("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".into());
    }
    objs.push("<< /Type /Outlines /First 7 0 R /Last 8 0 R /Count 2 >>".into());
    objs.push("<< /Title (Alpha) /Parent 6 0 R /Next 8 0 R /Dest [3 0 R /Fit] >>".into());
    objs.push("<< /Title (Beta) /Parent 6 0 R /Prev 7 0 R /Dest [4 0 R /Fit] >>".into());
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut at = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for a in at {
        out.extend_from_slice(format!("{a:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn the_source_pdfs_outline_names_chapters() {
    let f = fx("outline", &[&good(2)]);
    let pdf = f.base.join("book.pdf");
    std::fs::write(&pdf, outline_pdf()).unwrap();
    let meta = format!("{{\"schema_version\":1,\"title\":\"A History of Spain\",\"authors\":\"J. Lynch\",\"year\":\"1991\",\"pdf_local_path\":\"{}\"}}", pdf.display());
    std::fs::write(f.nb_dir().join("zotero_source.json"), meta).unwrap();
    // No reader names, no links: the outline is the only source. Beta (1 page) merges into Alpha, a short chapter.
    std::fs::write(f.nb_dir().join("nav.ini"), "# Grimoire: page names\n").unwrap();
    let key = digest_key(&f.nb, &f.env);
    check!(key.len() == 64 && key != "nb-spain" && f.env.ai_dir.join("sources/spain.sha").exists());
    check!(digest_write_request(&f.env, &req(DigestKind::All, 0)) == 0);
    check!(digest_build_upto(&f.env, &f.nb, u32::MAX, NOW) == Ok(1));
    let d = digest_load(&f.env.ai_dir, &key);
    check!(d.entries.len() == 1 && d.entries[0].source == "outline" && d.entries[0].first == 1 && d.entries[0].last == 3);
    let body = log_field(&f.calls()[0], "body");
    check!(body.contains("Chapter: \\\"Alpha\\\""));
    check!(!f.work().exists());
}

#[test]
fn test_digest_job() {
    run!(build_upto_writes_entries_and_ledger);
    run!(request_uses_medium_resolution_and_no_ink);
    run!(two_notebooks_share_one_digest);
    run!(offline_returns_queued_and_keeps_request);
    run!(cap_reached_stops_before_call);
    run!(bad_json_answer_skips_entry_file_intact);
    run!(title_crop_sent_for_links_chapters);
    run!(bg_kind_digest_runs_job);
    run!(the_source_pdfs_outline_names_chapters);
    done();
}

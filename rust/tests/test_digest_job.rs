//! Book digest: the background job over the fake curl, a four-page notebook of which three pages are
//! document papers (with `digest_min_pages` set to 3 in the scratch settings), and the digest store. // fork: Digest

mod testlib;
use grimoire::ai_context::render_paper_grey;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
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
    DigestRequest { nb_id: "spain".into(), kind, upto_pdf_page: upto, auto: false }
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
    check!(d.entries[0].first == 1 && d.entries[0].last == 2 && d.entries[0].title == "1. Introduction");
    check!(d.entries[0].source == "names" && d.entries[0].model == "gemini-3.1-flash-lite");
    check!(d.entries[0].built == "2026-12-15T12:00:00Z" && d.entries[0].summary.starts_with("A first chapter."));
    check!(d.entries[1].first == 3 && d.entries[1].last == 3 && d.entries[1].title == "2. The Reconquista");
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
    // (an imported book whose PDF is not found: its two names are taken for the import's sub-sections, which
    // merge as the outline's would, so there is one chapter)
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(1));
    let first = std::fs::read(f.digest_file(&key)).unwrap();

    let second_dir = f.base.join("root/notebooks/portugal");
    copy_dir(&f.nb_dir(), &second_dir);
    let mut nb2 = NotebookInfo::default();
    check!(store_load_info("portugal", &mut nb2) == 0);
    check!(digest_key(&nb2, &f.env) == key);
    check!(digest_build_upto(&f.env, &nb2, 3, NOW) == Ok(0));
    check!(f.calls().len() == 1);
    check!(std::fs::read(f.digest_file(&key)).unwrap() == first);
    check!(digest_load(&f.env.ai_dir, &key).entries.len() == 1);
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
    // the outline's title stands, whatever title the reply gives ("Chapter 2")
    check!(d.entries[0].title == "Alpha");
    let body = log_field(&f.calls()[0], "body");
    check!(body.contains("Chapter: \\\"Alpha\\\""));
    check!(!f.work().exists());
}

/// A page chunk has no title of its own ("Pages 1–2"), so Gemini's title is kept.
fn chunk_chapters_take_the_models_title() {
    let f = fx("chunktitle", &[&good(1)]);
    std::fs::write(f.nb_dir().join("nav.ini"), "# Grimoire: page names\n").unwrap();
    check!(digest_build_upto(&f.env, &f.nb, 2, NOW) == Ok(1));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 1 && d.entries[0].source == "chunk" && d.entries[0].first == 1 && d.entries[0].last == 2);
    check!(d.entries[0].title == "The Beginning");
}

/// The outline's one line: the first sentence, and a long one ends at a word with an ellipsis.
fn outline_line_is_the_first_sentence_cut_at_a_word() {
    check!(first_sentence("Short one. And more.") == "Short one.");
    let long = "Mill differentiates between liberty as a struggle against political rulers and the emerging need to protect individual freedom from the 'tyranny of the majority' and the crushing weight of social custom. Next.";
    let got = first_sentence(long);
    check!(got.ends_with('\u{2026}') && got.chars().count() <= 160);
    check!(got.starts_with("Mill differentiates") && !got.contains("Next"));
    // the word before the ellipsis is whole
    let last = got.trim_end_matches('\u{2026}').rsplit(' ').next().unwrap().to_string();
    check!(long.split(' ').any(|w| w == last));
    let one_word = "x".repeat(300);
    check!(first_sentence(&one_word).chars().count() == 160);
}

/// Markdown italics lose their stars (the pages draw `**bold**` only); bold, bullets and lone stars stay.
fn single_star_italics_are_dropped() {
    check!(drop_single_stars("Welcome back to *On Liberty*.") == "Welcome back to On Liberty.");
    check!(drop_single_stars("**Where you are** and *this*") == "**Where you are** and this");
    check!(drop_single_stars("* a bullet with *one* word") == "* a bullet with one word");
    check!(drop_single_stars("2 * 3 = 6, a footnote*") == "2 * 3 = 6, a footnote*");
    check!(drop_single_stars("line *one*\nline *two*") == "line one\nline two");
}

// ---- lazy triggers, the plan file and the Digest context level ----

fn drain() {
    let mut ms = 0;
    while bg_busy() && ms < 60000 {
        let _ = bg_poll_job(None, None);
        sleep_ms(5);
        ms += 5;
    }
}

/// A digest job of another notebook keeps the one child busy (an ended child counts as running until it is
/// reaped), so the jobs the hook queues for "spain" wait in the queue, where they merge.
fn block_slot(f: &Fx) {
    check!(digest_queue(&f.env, &DigestRequest { nb_id: "blocker".into(), kind: DigestKind::Upto, upto_pdf_page: 1, auto: false }));
    check!(bg_pending(BgKind::Digest, "blocker"));
}

fn release(f: &Fx) {
    let _ = bg_unqueue(BgKind::Digest, "spain", f.env.ai_dir.to_str().unwrap());
    let _ = std::fs::remove_file(f.jobs().join("spain.digest.req"));
    drain();
}

fn set_settings(f: &Fx, text: &str) {
    std::fs::write(f.env.ai_dir.join("settings.ini"), text).unwrap();
}

/// The fixture with its plan file made by a plan-only run. `chunk1`: no reader names, one page a chapter, so
/// the plan is [1-1] [2-2] [3-3]; else the fixture's names give [1-2] [3-3].
fn lazy_fx(tag: &str, chunk1: bool) -> Fx {
    let f = fx(tag, &[]);
    if chunk1 {
        set_settings(&f, "digest_min_pages = 3\ndigest_chunk = 1\n");
        std::fs::write(f.nb_dir().join("nav.ini"), "# Grimoire: page names\n").unwrap();
    }
    digest_note_reset();
    check!(digest_build_upto(&f.env, &f.nb, 0, NOW) == Ok(0));
    check!(plan_file_load(&f.env.ai_dir, "spain").is_some_and(|p| p.book && p.chapters.len() == if chunk1 { 3 } else { 2 }));
    f
}

fn queued_request(f: &Fx) -> Option<DigestRequest> {
    digest_read_request(&f.env, "spain")
}

fn page_turn_past_chapter_queues_once() {
    let f = lazy_fx("turn-past", true);
    block_slot(&f);
    // inside the first chapter (the notes page, not a document page, counts as page 1): nothing to build before it
    for i in [0, 1, 0] {
        digest_note_page(&f.nb, i);
    }
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // a burst of turns across two chapters: one waiting job, asked for the page before the chapter reached
    for i in [2, 3, 2, 3, 3, 1, 3] {
        digest_note_page(&f.nb, i);
    }
    check!(bg_pending(BgKind::Digest, "spain") && bg_kind_count(BgKind::Digest) == 2); // (the blocker and this one)
    check!(queued_request(&f) == Some(req(DigestKind::Upto, 2)));
    // the same chapters again, and again after the job went: no new job for a target already asked this session
    release(&f);
    check!(!bg_pending(BgKind::Digest, "spain"));
    for i in [2, 3, 0, 3] {
        digest_note_page(&f.nb, i);
    }
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // a chapter built meanwhile, a new plan file read after the job finished: still nothing to ask for
    digest_plan_invalidate("spain");
    digest_note_page(&f.nb, 3);
    check!(!bg_pending(BgKind::Digest, "spain"));
}

fn page_turn_within_chapter_queues_nothing() {
    let f = lazy_fx("turn-within", false);
    // [1-2] [3-3]: pages 1..3 (indexes 0..2) are all the first chapter
    for i in [0, 1, 2, 1, 0] {
        digest_note_page(&f.nb, i);
    }
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none() && f.calls().is_empty());
    // and a page turned to in the second chapter asks for the first, once
    block_slot(&f);
    digest_note_page(&f.nb, 3);
    digest_note_page(&f.nb, 3);
    check!(queued_request(&f) == Some(req(DigestKind::Upto, 2)) && bg_kind_count(BgKind::Digest) == 2);
    release(&f);
}

fn book_switch_off_queues_nothing() {
    let f = lazy_fx("book-off", false);
    set_settings(&f, "digest_min_pages = 3\ndigest_chunk = 2\n");
    check!(digest_set_auto(&f.env, &f.nb, false) == Ok(()));
    digest_note_reset();
    for i in [0, 3, 2] {
        digest_note_page(&f.nb, i);
    }
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    let key = digest_key(&f.nb, &f.env);
    check!(f.digest_file(&key).exists() && digest_auto_off(&f.env, &f.nb));
    // with no plan file the free plan-only run (no Gemini call) is still queued; nothing that builds is
    let _ = std::fs::remove_file(f.env.ai_dir.join("digests/plans/spain.ini"));
    digest_note_reset();
    block_slot(&f);
    digest_note_page(&f.nb, 3);
    check!(queued_request(&f).is_none_or(|r| r.upto_pdf_page == 0));
    check!(f.calls().is_empty());
    release(&f);
}

fn switch_back_on_queues_again() {
    let f = lazy_fx("back-on", true);
    check!(digest_set_auto(&f.env, &f.nb, false) == Ok(()));
    digest_note_reset();
    digest_note_page(&f.nb, 3);
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    check!(digest_set_auto(&f.env, &f.nb, true) == Ok(()));
    block_slot(&f);
    digest_note_page(&f.nb, 3);
    check!(queued_request(&f) == Some(req(DigestKind::Upto, 2)));
    release(&f);
}

fn set_auto_needs_a_plan_file() {
    let f = fx("no-plan", &[]);
    check!(digest_set_auto(&f.env, &f.nb, false).is_err());
    check!(!digest_auto_off(&f.env, &f.nb));
    check!(!f.env.ai_dir.join("digests").exists() || std::fs::read_dir(f.env.ai_dir.join("digests")).unwrap().all(|e| e.unwrap().path().is_dir()));
}

fn switch_is_per_pdf() {
    let f = fx("per-pdf", &[]);
    write_source_record(&f.nb_dir());
    let second_dir = f.base.join("root/notebooks/portugal");
    copy_dir(&f.nb_dir(), &second_dir);
    let mut nb2 = NotebookInfo::default();
    check!(store_load_info("portugal", &mut nb2) == 0);
    check!(digest_build_upto(&f.env, &f.nb, 0, NOW) == Ok(0));
    check!(digest_build_upto(&f.env, &nb2, 0, NOW) == Ok(0));
    check!(!digest_auto_off(&f.env, &f.nb) && !digest_auto_off(&f.env, &nb2));
    check!(digest_set_auto(&f.env, &f.nb, false) == Ok(()));
    check!(digest_auto_off(&f.env, &nb2));
    check!(digest_set_auto(&f.env, &nb2, true) == Ok(()));
    check!(!digest_auto_off(&f.env, &f.nb));
}

fn running_auto_build_stops_when_switched_off() {
    let f = lazy_fx("stop-off", true);
    for n in 1..=3 {
        std::fs::write(f.replies.join(format!("{n}.json")), good(n)).unwrap();
    }
    check!(digest_build_upto(&f.env, &f.nb, 1, NOW) == Ok(1));
    check!(digest_set_auto(&f.env, &f.nb, false) == Ok(()));
    check!(digest_build_upto(&f.env, &f.nb, u32::MAX, NOW) == Ok(0));
    check!(f.calls().len() == 1);
    let key = digest_key(&f.nb, &f.env);
    check!(digest_load(&f.env.ai_dir, &key).entries.len() == 1);
    // a manual Build ignores the switch
    check!(digest_build_explicit(&f.env, &f.nb, u32::MAX, NOW) == Ok(2));
    check!(digest_load(&f.env.ai_dir, &key).entries.len() == 3);
}

fn child_write_keeps_switch() {
    let f = lazy_fx("child-keeps", true);
    for n in 1..=3 {
        std::fs::write(f.replies.join(format!("{n}.json")), good(n)).unwrap();
    }
    check!(digest_set_auto(&f.env, &f.nb, false) == Ok(()));
    check!(digest_build_explicit(&f.env, &f.nb, u32::MAX, NOW) == Ok(3));
    let key = digest_key(&f.nb, &f.env);
    let d = digest_load(&f.env.ai_dir, &key);
    check!(d.auto_off && d.entries.len() == 3);
}

fn set_auto_refuses_oversized_file() {
    let f = lazy_fx("oversize", false);
    let key = digest_key(&f.nb, &f.env);
    let path = digest_path(&f.env.ai_dir, &key);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let big = vec![b'#'; DIGEST_MAX + 1];
    std::fs::write(&path, &big).unwrap();
    check!(digest_set_auto(&f.env, &f.nb, false).is_err());
    check!(std::fs::read(&path).unwrap() == big);
}

fn auto_off_queues_nothing() {
    let f = lazy_fx("auto-off", false);
    set_settings(&f, "digest_min_pages = 3\ndigest_chunk = 2\ndigest_auto = off\n");
    digest_note_reset();
    for i in [0, 3, 2] {
        digest_note_page(&f.nb, i);
    }
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // not even a plan-only run for a notebook with no plan yet
    let _ = std::fs::remove_file(f.env.ai_dir.join("digests/plans/spain.ini"));
    digest_note_reset();
    digest_note_page(&f.nb, 3);
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // no key: Ask is off, so is the digest
    set_settings(&f, "digest_min_pages = 3\ndigest_chunk = 2\n");
    std::fs::remove_file(f.env.ai_dir.join("gemini_key")).unwrap();
    digest_note_reset();
    digest_note_page(&f.nb, 3);
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
}

fn short_pdf_queues_nothing() {
    let f = lazy_fx("short", false);
    set_settings(&f, "digest_min_pages = 60\n");
    digest_note_reset();
    for i in [0, 3] {
        digest_note_page(&f.nb, i);
    }
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    let _ = std::fs::remove_file(f.env.ai_dir.join("digests/plans/spain.ini"));
    digest_note_reset();
    digest_note_page(&f.nb, 3);
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // and the child's plan for such a notebook says it is no book
    check!(digest_build_upto(&f.env, &f.nb, 0, NOW) == Ok(0));
    let p = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(!p.book && p.chapters.is_empty() && p.doc_pages == 3);
}

fn no_plan_file_queues_plan_only_once() {
    let f = fx("plan-only", &[]);
    digest_note_reset();
    check!(plan_file_load(&f.env.ai_dir, "spain").is_none());
    block_slot(&f);
    for i in [0, 3, 0, 2] {
        digest_note_page(&f.nb, i);
    }
    check!(bg_kind_count(BgKind::Digest) == 2 && queued_request(&f) == Some(req(DigestKind::Upto, 0)));
    release(&f);
    digest_note_page(&f.nb, 3);
    check!(!bg_pending(BgKind::Digest, "spain")); // (not asked again in one session)
    // the job, run in the child's way: plans only, no Gemini call
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 0)) == 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 0);
    check!(f.calls().is_empty() && f.usage().is_empty() && !f.work().exists() && !f.digest_file("nb-spain").exists());
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Done { built: 0 })));
    let p = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(p.book && p.key == "nb-spain" && p.doc_pages == 3 && p.chapters.len() == 2);
    // with the plan there, the next turn into the second chapter asks for the first
    digest_plan_invalidate("spain");
    block_slot(&f);
    digest_note_page(&f.nb, 3);
    check!(queued_request(&f) == Some(req(DigestKind::Upto, 2)));
    release(&f);
}

fn plan_file_written_by_job() {
    let f = fx("plan-job", &[&good(1)]);
    check!(digest_write_request(&f.env, &req(DigestKind::Upto, 2)) == 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 0);
    let p = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(p.book && p.key == "nb-spain" && p.doc_pages == 3);
    check!(p.chapters.len() == 2);
    check!(p.chapters[0].0 == 1 && p.chapters[0].1 == 2 && p.chapters[0].2 && p.chapters[0].3 == "1. Introduction");
    check!(p.chapters[1].0 == 3 && p.chapters[1].1 == 3 && !p.chapters[1].2 && p.chapters[1].3 == "2. The Reconquista");
    let text = std::fs::read_to_string(f.env.ai_dir.join("digests/plans/spain.ini")).unwrap();
    check!(text.contains("\nkey = nb-spain\n") && text.contains("\nbook = 1\n") && text.contains("\ndoc_pages = 3\n"));
    check!(text.contains("\nchapter = 1-2 1 1. Introduction\n") && text.contains("\nchapter = 3-3 0 2. The Reconquista\n"));
    // a later run that builds the rest updates the flags; one that finds nothing to build still leaves the plan
    std::fs::write(f.replies.join("2.json"), good(2)).unwrap();
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(1));
    check!(plan_file_load(&f.env.ai_dir, "spain").unwrap().chapters.iter().all(|c| c.2));
    let _ = std::fs::remove_file(f.env.ai_dir.join("digests/plans/spain.ini"));
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(0));
    check!(plan_file_load(&f.env.ai_dir, "spain").unwrap().chapters.iter().all(|c| c.2));
    // the file's own round trip: titles are one line and cut, a damaged file is none
    let big = ChapterPlanFile { key: "k".into(), book: true, doc_pages: 9, chapters: vec![(1, 4, false, "Two\nlines\there".into()), (5, 9, true, "x".repeat(300))], ..Default::default() };
    check!(plan_file_save(&f.env.ai_dir, "spain", &big).is_ok());
    let back = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(back.chapters[0] == (1, 4, false, "Two lines here".to_string()) && back.chapters[1].3.chars().count() == 120);
    check!(plan_file_save(&f.env.ai_dir, "../x", &big).is_err() && plan_file_load(&f.env.ai_dir, "../x").is_none());
    std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), "chapter = 1-2 0 No key\n").unwrap();
    check!(plan_file_load(&f.env.ai_dir, "spain").is_none());
}

fn ask_req(at_page_id: u32, ctx: ContextLevel) -> AskRequest {
    AskRequest { nb_id: "spain".into(), at_page_id, preset_id: "check-notes".into(), pages: PagesSel::ThisPage, context: ctx, web: false, instruction: String::new() }
}

fn digest_entry(first: u32, last: u32, title: &str) -> DigestEntry {
    DigestEntry {
        first,
        last,
        title: title.into(),
        source: "names".into(),
        model: "gemini-3.1-flash-lite".into(),
        built: "2026-12-15T12:00:00Z".into(),
        summary: format!("Summary of {title}."),
        terms: format!("term of {title} — gloss"),
        argument: format!("Claim of {title}."),
    }
}

fn ask_digest_level_builds_missing_first_then_asks() {
    let f = fx("ask-builds", &[&good(1), &reply("# Brief\n- one")]);
    // asked on the second chapter's page (p4, index 3): the first chapter is built before the Ask itself
    check!(ai_write_request(&f.env, &ask_req(4, ContextLevel::Digest)) == 0);
    let out = ai_run(&f.env, "spain", NOW);
    check!(matches!(out, AskOutcome::Done { .. }));
    let u = f.usage();
    let presets: Vec<&str> = u.lines().filter_map(|l| l.split('\t').nth(1)).collect();
    check!(presets == vec!["digest", "check-notes"]);
    let calls = f.calls();
    check!(calls.len() == 2);
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 1 && d.entries[0].first == 1 && d.entries[0].last == 2 && d.entries[0].title == "1. Introduction");
    let first = log_field(&calls[0], "body");
    check!(first.contains("paper only") && first.contains("PDF pages 1-2"));
    // the Ask's own request carries what came before, ahead of the pictures
    let body = log_field(&calls[1], "body");
    let at = body.find("What came before (chapter digests of this book):").unwrap_or(usize::MAX);
    check!(at != usize::MAX && body.find("inline_data").is_some_and(|i| at < i));
    check!(body.contains("1. Introduction (pp. 1") && body.contains("2): A first chapter. It sets out the problem and the people in it. Key terms: alpha"));
    check!(body.contains("Argument: The claim is that the beginning explains the rest."));
    // the plan file now says the first chapter is built
    check!(plan_file_load(&f.env.ai_dir, "spain").unwrap().chapters.iter().map(|c| c.2).collect::<Vec<_>>() == vec![true, false]);
    check!(!f.work().exists() && !f.jobs().join("spain.digest").exists());
}

fn ask_digest_text_part_lists_earlier_chapters_only() {
    let f = fx("ask-text", &[&reply("# One"), &reply("# Two")]);
    let mut d = Digest::new("nb-spain");
    d.put(digest_entry(1, 2, "Alpha"));
    d.put(digest_entry(3, 3, "Omega"));
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    // on the second chapter: the first is listed, the one being read is not, and nothing is built
    check!(ai_write_request(&f.env, &ask_req(4, ContextLevel::Digest)) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    let calls = f.calls();
    check!(calls.len() == 1);
    let body = log_field(&calls[0], "body");
    check!(body.contains("What came before (chapter digests of this book):"));
    check!(body.contains("Alpha (pp. 1") && body.contains("Summary of Alpha. Key terms: term of Alpha") && body.contains("Argument: Claim of Alpha."));
    check!(!body.contains("Omega"));
    // in the first chapter nothing came before: no such text, and still no digest call
    check!(ai_take_result(&f.env, "spain").is_some());
    check!(ai_write_request(&f.env, &ask_req(1, ContextLevel::Digest)) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    let calls = f.calls();
    check!(calls.len() == 2);
    let body = log_field(&calls[1], "body");
    check!(!body.contains("What came before") && !body.contains("Alpha") && !body.contains("Omega"));
    // the Nearby level never takes the digest along
    check!(ai_take_result(&f.env, "spain").is_some());
    std::fs::write(f.replies.join("3.json"), reply("# Three")).unwrap();
    check!(ai_write_request(&f.env, &ask_req(4, ContextLevel::Nearby)) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(!log_field(&f.calls()[2], "body").contains("What came before"));
}

fn ask_digest_text_drops_oldest_over_6000_chars() {
    let ch = |first: u32, last: u32, title: &str| grimoire::digest_plan::Chapter { first, last, title: title.into(), source: grimoire::digest_plan::ChapterSource::Chunk, start_page_id: 0, title_ink: None };
    let mut chapters = Vec::new();
    let mut d = Digest::new("k");
    for i in 0..40u32 {
        chapters.push(ch(i * 2 + 1, i * 2 + 2, &format!("T{i}")));
        let mut e = digest_entry(i * 2 + 1, i * 2 + 2, &format!("T{i}"));
        e.summary = format!("{} {}", "word".repeat(80), i);
        d.put(e);
    }
    chapters.push(ch(81, 90, "Now"));
    let text = digest_before_text(&chapters, &d, 81);
    check!(text.starts_with("What came before (chapter digests of this book):\n") && text.chars().count() <= 6000);
    // the newest chapters are kept, the oldest dropped first
    check!(text.contains("T39 (pp. 79\u{2013}80): ") && !text.contains("T0 (pp. 1\u{2013}2): "));
    let kept = text.lines().skip(1).count();
    check!(kept > 5 && kept < 40);
    check!(text.contains(&format!("T{} (pp.", 40 - kept)) && !text.contains(&format!("T{} (pp.", 39 - kept)));
    // before the chapter at 81 only: a chapter starting there or later is not listed
    check!(digest_before_text(&chapters, &d, 1).is_empty());
    check!(digest_before_text(&chapters, &d, 5).contains("T1 (pp.") && !digest_before_text(&chapters, &d, 5).contains("T2 (pp."));
    // one entry bigger than the whole room is cut
    let mut big = Digest::new("k");
    let mut e = digest_entry(1, 2, "Huge");
    e.summary = "x".repeat(9000);
    big.put(e);
    let t = digest_before_text(&chapters, &big, 3);
    check!(t.starts_with("What came before") && t.chars().count() <= 6000 && t.contains("Huge (pp. 1"));
}

fn ask_digest_offline_queues_and_cap_fails() {
    // the digest's own call cannot reach Gemini: the Ask waits, as it does for its own call
    let f = fx("ask-offline", &["", &reply("# One")]);
    std::fs::write(f.replies.join("1.exit"), "6").unwrap();
    check!(ai_write_request(&f.env, &ask_req(4, ContextLevel::Digest)) == 0);
    check!(ai_run(&f.env, "spain", NOW) == AskOutcome::Queued);
    check!(f.calls().len() == 1 && f.usage().is_empty());
    // the monthly cap refuses before any call
    let f = fx("ask-cap-hit", &[&good(1)]);
    let month: String = send_utc_iso(wall_time()).chars().take(7).collect();
    std::fs::write(f.env.ai_dir.join("usage.tsv"), format!("{month}-01T00:00:00Z\tdigest\tgemini-3.1-flash-lite\t0\t0\t0\t0\t0\t7.999999\n")).unwrap();
    check!(ai_write_request(&f.env, &ask_req(4, ContextLevel::Digest)) == 0);
    check!(ai_run(&f.env, "spain", wall_time()) == AskOutcome::Failed("cap".into()));
    check!(f.calls().is_empty());
}

fn ask_digest_failure_goes_on_without_it() {
    // a digest answer that is not JSON leaves the chapter unbuilt; the Ask still goes out, with no digest text
    let f = fx("ask-badjson", &[&reply("not json at all"), &reply("# One")]);
    check!(ai_write_request(&f.env, &ask_req(4, ContextLevel::Digest)) == 0);
    check!(matches!(ai_run(&f.env, "spain", NOW), AskOutcome::Done { .. }));
    check!(f.calls().len() == 2 && !log_field(&f.calls()[1], "body").contains("What came before"));
    check!(digest_load(&f.env.ai_dir, "nb-spain").entries.is_empty());
}

fn estimate_includes_missing_chapters() {
    let f = lazy_fx("estimate", false);
    let s = ai_load_or_init(&f.env.ai_dir).1;
    let price = price_of_model(&s);
    let one = |pages: f64, chapters: f64| pages * 560.0 * price.0 / 1e6 + chapters * 600.0 * price.1 / 1e6;
    // [1-2] [3-3], none built: through page 3 both, through page 2 the first, before page 1 nothing
    let (n, c) = digest_estimate(&f.nb, 3, &s, &f.env.ai_dir);
    check!(n == 2);
    check_near!(c, one(3.0, 2.0), 1e-12);
    let (n, c) = digest_estimate(&f.nb, 2, &s, &f.env.ai_dir);
    check!(n == 1);
    check_near!(c, one(2.0, 1.0), 1e-12);
    check!(digest_estimate(&f.nb, 0, &s, &f.env.ai_dir) == (0, 0.0));
    // a built chapter is not charged again
    check!(digest_build_upto_with_reply(&f));
    let (n, c) = digest_estimate(&f.nb, 3, &s, &f.env.ai_dir);
    check!(n == 1);
    check_near!(c, one(1.0, 1.0), 1e-12);
    // with no plan file yet: the document pages before the limit, in chunks of digest_chunk (2)
    let _ = std::fs::remove_file(f.env.ai_dir.join("digests/plans/spain.ini"));
    let (n, c) = digest_estimate(&f.nb, 3, &s, &f.env.ai_dir);
    check!(n == 2);
    check_near!(c, one(3.0, 2.0), 1e-12);
    check!(digest_estimate(&f.nb, 1, &s, &f.env.ai_dir).0 == 1);
    // the page an Ask builds through: before the chapter holding the page, from the plan file
    check!(plan_file_save(&f.env.ai_dir, "spain", &ChapterPlanFile { key: "nb-spain".into(), book: true, doc_pages: 3, chapters: vec![(1, 2, false, "A".into()), (3, 3, false, "B".into())], ..Default::default() }).is_ok());
    check!(digest_ask_upto(&f.nb, 3, &f.env.ai_dir) == 2 && digest_ask_upto(&f.nb, 2, &f.env.ai_dir) == 0 && digest_ask_upto(&f.nb, 0, &f.env.ai_dir) == 0);
    // no book: nothing
    check!(plan_file_save(&f.env.ai_dir, "spain", &ChapterPlanFile { key: "nb-spain".into(), book: false, doc_pages: 3, chapters: Vec::new(), ..Default::default() }).is_ok());
    check!(digest_estimate(&f.nb, 3, &s, &f.env.ai_dir) == (0, 0.0));
}

fn price_of_model(s: &AiSettings) -> (f64, f64) {
    let p = grimoire::ai_context::price_of(s, &s.digest_model);
    (p.input_per_m, p.output_per_m)
}

fn digest_build_upto_with_reply(f: &Fx) -> bool {
    std::fs::write(f.replies.join("1.json"), good(1)).unwrap();
    digest_build_upto(&f.env, &f.nb, 2, NOW) == Ok(1)
}

// ---- review fixes ----

/// The digest the chapters of the fixture notebook ([1-2], [3-3]) would make.
fn failed_chapters_are_not_paid_for_again() {
    // an answer that is no JSON fails the chapter; reading on (automatic builds) tries it once more, then leaves it
    let f = fx("failed", &[&good(1), &reply("no json"), &reply("still none"), &reply("nothing"), &good(2)]);
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(1));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.failure(3, 3).map(|x| x.tries) == Some(1) && d.failure(1, 2).is_none());
    check!(std::fs::read_to_string(f.digest_file("nb-spain")).unwrap().contains("[failed 3-3]\ntries = 1\nlast = 2026-12-15T12:00:00Z\n"));
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(0));
    check!(digest_load(&f.env.ai_dir, "nb-spain").failure(3, 3).map(|x| x.tries) == Some(2));
    check!(f.calls().len() == 3);
    // twice failed: later crossings and restarts leave it alone, no call
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(0) && digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(0));
    check!(f.calls().len() == 3 && f.usage().lines().count() == 3);
    check!(digest_load(&f.env.ai_dir, "nb-spain").failure(3, 3).map(|x| x.tries) == Some(2));
    // a tap on Build digest tries it again (and a failure then counts)
    check!(digest_build_explicit(&f.env, &f.nb, u32::MAX, NOW) == Ok(0));
    check!(f.calls().len() == 4 && digest_load(&f.env.ai_dir, "nb-spain").failure(3, 3).map(|x| x.tries) == Some(3));
    check!(digest_build_explicit(&f.env, &f.nb, u32::MAX, NOW) == Ok(1));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(f.calls().len() == 5 && d.entry(3, 3).is_some() && d.failed.is_empty());
    check!(!std::fs::read_to_string(f.digest_file("nb-spain")).unwrap().contains("[failed"));
}

fn a_gemini_error_that_a_retry_does_not_cure_is_remembered() {
    let f = fx("failed-http", &[&good(1), "{\"error\":{\"message\":\"The request is invalid\"}}", &good(2)]);
    std::fs::write(f.replies.join("2.status"), "400").unwrap();
    check!(matches!(digest_build_upto(&f.env, &f.nb, 3, NOW), Err(m) if m.starts_with("gemini")));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entry(1, 2).is_some() && d.failure(3, 3).map(|x| x.tries) == Some(1));
    // a failure that was written twice is left to the reader's tap: nothing is called
    let mut d = d;
    d.note_failure(3, 3, "2026-12-15T12:00:00Z");
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(0) && f.calls().len() == 2);
    check!(digest_build_explicit(&f.env, &f.nb, 3, NOW) == Ok(1) && f.calls().len() == 3);
    check!(digest_load(&f.env.ai_dir, "nb-spain").failed.is_empty());
}

fn ask_retries_a_failed_chapter_once_more() {
    let f = fx("failed-ask", &[&good(1)]);
    let mut d = Digest::new("nb-spain");
    d.pages = 3;
    d.note_failure(1, 2, "2026-12-14T12:00:00Z");
    d.note_failure(1, 2, "2026-12-14T12:01:00Z");
    d.note_failure(1, 2, "2026-12-14T12:02:00Z");
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    // reading on does not pay for it
    check!(digest_build_upto(&f.env, &f.nb, 2, NOW) == Ok(0) && f.calls().is_empty());
    // an Ask's Digest level does
    let text = digest_before_ask(&f.env, &f.nb, 3, NOW);
    check!(f.calls().len() == 1 && text.is_ok_and(|t| t.contains("1. Introduction")));
    check!(digest_load(&f.env.ai_dir, "nb-spain").failed.is_empty());
}

fn the_answer_is_asked_to_be_short() {
    let f = fx("short", &[&good(1)]);
    check!(digest_build_upto(&f.env, &f.nb, 2, NOW) == Ok(1));
    let call = f.calls()[0].clone();
    let body = log_field(&call, "body");
    check!(body.contains("under about 120 words") && body.contains("at most about 15"));
    check!(body.contains("\"maxOutputTokens\":4096") || body.contains("\"max_output_tokens\":4096"));
}

fn big_entry(first: u32, last: u32, chars: usize) -> DigestEntry {
    let mut e = digest_entry(first, last, "Old");
    e.summary = "w".repeat(chars);
    e
}

fn a_full_digest_stops_before_the_paid_call() {
    // no room for another entry, and nothing of the file that the plan does not use: no call, "full"
    let f = fx("full", &[&good(1), &good(2)]);
    let mut d = Digest::new("nb-spain");
    d.pages = 3;
    d.split = vec![(1, "x".repeat(259_000))];
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Err("full".to_string()));
    check!(f.calls().is_empty() && f.usage().is_empty());
    check!(digest_result_message(&DigestOutcome::Failed("full".into())) == "Digest: the digest file is full");
    // the same fullness, made of entries for ranges this notebook's plan does not have: pruned, then built
    let f = fx("full-prune", &[&good(1), &good(2)]);
    let mut d = Digest::new("nb-spain");
    d.pages = 3;
    for i in 0..13u32 {
        d.put(big_entry(1000 + i * 10, 1005 + i * 10, 19_800));
    }
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(std::fs::metadata(f.digest_file("nb-spain")).unwrap().len() > 258_048);
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(2));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 2 && d.entry(1, 2).is_some() && d.entry(3, 3).is_some());
    check!(f.calls().len() == 2);
}

fn entries_of_other_plans_are_pruned_only_when_the_file_fills_up() {
    // under three quarters: other notebooks on the same PDF may still use them
    let f = fx("prune-no", &[&good(1), &good(2)]);
    let mut d = Digest::new("nb-spain");
    d.pages = 3;
    d.put(big_entry(100, 101, 20_000));
    d.put(big_entry(200, 205, 20_000));
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(2));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 4 && d.entry(100, 101).is_some() && d.entry(200, 205).is_some());
    // over three quarters after a build: the ranges the plan does not have go, the plan's stay
    let f = fx("prune-yes", &[&good(1), &good(2)]);
    let mut d = Digest::new("nb-spain");
    d.pages = 3;
    for i in 0..10u32 {
        d.put(big_entry(1000 + i * 10, 1005 + i * 10, 20_000));
    }
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(std::fs::metadata(f.digest_file("nb-spain")).unwrap().len() > 196_608);
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(2));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.entries.len() == 2 && d.entry(1, 2).is_some() && d.entry(3, 3).is_some());
}

/// A curl that, on its second call (the second chapter), accepts the split proposal in the digest file the way the
/// UI thread's Use these chapters does, then answers as the fake curl.
fn accepting_curl(f: &Fx, file: &Path) -> String {
    let script = f.base.join("curl_accepts.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nif [ \"$(wc -l < '{log}')\" -eq 1 ]; then sed -i.bak 's/^split_status = proposed/split_status = accepted/' '{file}' && rm -f '{file}.bak'; fi\nexec '{real}' \"$@\"\n",
            log = f.log.display(),
            file = file.display(),
            real = fake_curl()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script.to_string_lossy().into_owned()
}

fn a_split_accepted_between_two_saves_survives() {
    let f = fx("lost-update", &[&good(1), &good(2)]);
    let mut d = Digest::new("nb-spain");
    d.pages = 3;
    d.split = vec![(1, "Alpha".to_string()), (3, "Gamma".to_string())];
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    let env = AiEnv { ai_dir: f.env.ai_dir.clone(), curl: accepting_curl(&f, &f.digest_file("nb-spain")) };
    check!(digest_build_upto(&env, &f.nb, 3, NOW) == Ok(2));
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    // the child's later save was made on top of the file as the accept left it, not of its own older copy
    check!(d.entries.len() == 2 && d.split_accepted && d.split.len() == 2);
    check!(std::fs::read_to_string(f.digest_file("nb-spain")).unwrap().contains("split_status = accepted"));
}

fn an_entry_made_elsewhere_between_saves_survives() {
    // another notebook's chapter, written between this run's saves, is kept
    let f = fx("lost-entry", &[&good(1), &good(2)]);
    let file = f.digest_file("nb-spain");
    let script = f.base.join("curl_other.sh");
    let section = "\n[chapter 500-520]\ntitle = Elsewhere\nsource = names\nmodel = m\nbuilt = 2026-12-15T12:00:00Z\nsummary = s\nterms = t\nargument = a\n";
    std::fs::write(&script, format!("#!/bin/sh\nif [ \"$(wc -l < '{}')\" -eq 1 ]; then printf '{}' >> '{}'; fi\nexec '{}' \"$@\"\n", f.log.display(), section.replace('\n', "\\n"), file.display(), fake_curl())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = AiEnv { ai_dir: f.env.ai_dir.clone(), curl: script.to_string_lossy().into_owned() };
    check!(digest_build_upto(&env, &f.nb, 3, NOW) == Ok(2));
    let got = digest_load(&f.env.ai_dir, "nb-spain");
    check!(got.entry(1, 2).is_some() && got.entry(3, 3).is_some() && got.entry(500, 520).map(|e| e.title.as_str()) == Some("Elsewhere"));
}

fn a_changed_page_count_gets_its_own_digest() {
    let f = fx("pages", &[&good(1)]);
    write_source_record(&f.nb_dir());
    let key = "0".repeat(64);
    check!(digest_key(&f.nb, &f.env) == key);
    // a digest made for a PDF of 3 document pages: this notebook has 3, so it shares it
    let mut d = Digest::new(&key);
    d.pages = 3;
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(digest_key(&f.nb, &f.env) == key);
    // one made for 5: this notebook's pages are numbered differently, so entries are its own
    d.pages = 5;
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    let own = format!("{key}-n3");
    check!(digest_key(&f.nb, &f.env) == own);
    check!(digest_build_upto(&f.env, &f.nb, 3, NOW) == Ok(1));
    check!(f.digest_file(&own).exists() && digest_load(&f.env.ai_dir, &own).entries.len() == 1 && digest_load(&f.env.ai_dir, &own).pages == 3);
    check!(digest_load(&f.env.ai_dir, &key).entries.is_empty());
    check!(plan_file_load(&f.env.ai_dir, "spain").map(|p| p.key) == Some(own.clone()));
    // a digest that never said (0) is shared, and a notebook with no hash key is its own anyway
    d.pages = 0;
    check!(digest_save(&f.env.ai_dir, &d).is_ok());
    check!(digest_key(&f.nb, &f.env) == key);
}

fn the_pdf_is_hashed_again_only_when_it_changed() {
    let f = fx("sha-cache", &[]);
    let pdf = f.base.join("book.pdf");
    std::fs::write(&pdf, outline_pdf()).unwrap();
    let meta = format!("{{\"schema_version\":1,\"title\":\"A\",\"authors\":\"B\",\"year\":\"1991\",\"pdf_local_path\":\"{}\"}}", pdf.display());
    std::fs::write(f.nb_dir().join("zotero_source.json"), meta).unwrap();
    let key = digest_key(&f.nb, &f.env);
    check!(key.len() == 64 && key != "nb-spain");
    let cache = f.env.ai_dir.join("sources/spain.sha");
    let text = std::fs::read_to_string(&cache).unwrap();
    let fields: Vec<&str> = text.split_whitespace().collect();
    check!(fields.len() == 3 && fields[0].parse::<u64>() == Ok(std::fs::metadata(&pdf).unwrap().len()) && fields[2] == key);
    // size and time as they were: the cached hash is used, the file is not read (a marked hash proves it)
    let marked = "ab".repeat(32);
    std::fs::write(&cache, format!("{} {} {marked}\n", fields[0], fields[1])).unwrap();
    check!(digest_key(&f.nb, &f.env) == marked);
    // the file changed: hashed again, and the cache follows
    let mut bytes = outline_pdf();
    bytes.extend_from_slice(b"\n% appended\n");
    std::fs::write(&pdf, bytes).unwrap();
    let again = digest_key(&f.nb, &f.env);
    check!(again.len() == 64 && again != marked && again != key);
    check!(std::fs::read_to_string(&cache).unwrap().split_whitespace().last() == Some(again.as_str()));
    // a cache an older version wrote (the hash alone) is hashed over once, then in the new form
    std::fs::write(&cache, format!("{marked}\n")).unwrap();
    check!(digest_key(&f.nb, &f.env) == again && std::fs::read_to_string(&cache).unwrap().split_whitespace().count() == 3);
    // the PDF gone: the cached hash stands
    std::fs::remove_file(&pdf).unwrap();
    check!(digest_key(&f.nb, &f.env) == again);
}

fn the_plan_file_and_estimate_reject_bad_ranges() {
    let f = lazy_fx("bad-ranges", false);
    let text = "key = nb-spain\nbook = 1\ndoc_pages = 3\nchapter = 0-5 0 Zero start\nchapter = 9-3 0 Backwards\nchapter = 1-2 0 Good\nchapter = x-2 0 Junk\nchapter = 3-3 1 Also good\n";
    std::fs::create_dir_all(f.env.ai_dir.join("digests/plans")).unwrap();
    std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), text).unwrap();
    let p = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(p.chapters == vec![(1, 2, false, "Good".to_string()), (3, 3, true, "Also good".to_string())]);
    // a key that could leave the digests folder is no key
    for bad in ["../evil", "a/b", "", "x\\y"] {
        std::fs::write(f.env.ai_dir.join("digests/plans/spain.ini"), format!("key = {bad}\nbook = 1\n")).unwrap();
        check!(plan_file_load(&f.env.ai_dir, "spain").is_none());
    }
    // saved with bad rows (a damaged writer), the estimate skips them as the loader does
    let rows = vec![(0, 7, false, "A".to_string()), (5, 2, false, "B".to_string()), (1, 2, false, "C".to_string())];
    check!(plan_file_save(&f.env.ai_dir, "spain", &ChapterPlanFile { key: "nb-spain".into(), book: true, doc_pages: 3, chapters: rows, ..Default::default() }).is_ok());
    let s = ai_load_or_init(&f.env.ai_dir).1;
    let price = price_of_model(&s);
    let (n, c) = digest_estimate(&f.nb, 9, &s, &f.env.ai_dir);
    check!(n == 1);
    check_near!(c, 2.0 * 560.0 * price.0 / 1e6 + 600.0 * price.1 / 1e6, 1e-12);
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
    run!(chunk_chapters_take_the_models_title);
    run!(single_star_italics_are_dropped);
    run!(outline_line_is_the_first_sentence_cut_at_a_word);
    run!(bg_kind_digest_runs_job);
    run!(the_source_pdfs_outline_names_chapters);
    run!(page_turn_past_chapter_queues_once);
    run!(page_turn_within_chapter_queues_nothing);
    run!(auto_off_queues_nothing);
    run!(book_switch_off_queues_nothing);
    run!(switch_back_on_queues_again);
    run!(set_auto_needs_a_plan_file);
    run!(switch_is_per_pdf);
    run!(running_auto_build_stops_when_switched_off);
    run!(child_write_keeps_switch);
    run!(set_auto_refuses_oversized_file);
    run!(short_pdf_queues_nothing);
    run!(no_plan_file_queues_plan_only_once);
    run!(plan_file_written_by_job);
    run!(ask_digest_level_builds_missing_first_then_asks);
    run!(ask_digest_text_part_lists_earlier_chapters_only);
    run!(ask_digest_text_drops_oldest_over_6000_chars);
    run!(ask_digest_offline_queues_and_cap_fails);
    run!(ask_digest_failure_goes_on_without_it);
    run!(estimate_includes_missing_chapters);
    run!(failed_chapters_are_not_paid_for_again);
    run!(a_gemini_error_that_a_retry_does_not_cure_is_remembered);
    run!(ask_retries_a_failed_chapter_once_more);
    run!(the_answer_is_asked_to_be_short);
    run!(a_full_digest_stops_before_the_paid_call);
    run!(entries_of_other_plans_are_pruned_only_when_the_file_fills_up);
    run!(a_split_accepted_between_two_saves_survives);
    run!(an_entry_made_elsewhere_between_saves_survives);
    run!(a_changed_page_count_gets_its_own_digest);
    run!(the_pdf_is_hashed_again_only_when_it_changed);
    run!(the_plan_file_and_estimate_reject_bad_ranges);
    done();
}

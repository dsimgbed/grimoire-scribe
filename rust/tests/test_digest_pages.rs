//! Book digest pages: the recap, the outline and the proposed chapters, as the job makes them and the notebook takes
//! them in (digest_job.rs, ai_job.rs `ai_apply_inserts`), the automatic recap, the reading position, the smart
//! split's accept and discard, and what the rest of the app does with such pages. A four-page notebook of which
//! three pages are document papers (p1, p3, p4; `digest_min_pages` 3), the fake curl for Gemini. // fork: Digest

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_context::*;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::digest::*;
use grimoire::digest_job::*;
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
const DAY: i64 = 86_400;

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

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    let mut tp = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut tp);
    let mut s = stroke_new(TOOL_BALLPOINT, &tp, 7);
    for (i, (x, yy)) in [(60.0, y), (160.0, y + 10.0), (260.0, y)].iter().enumerate() {
        stroke_append(&mut s, &PenSample { x: *x, y: *yy, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 }, DPI);
    }
    page_add(&mut p, s);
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
    fn usage(&self) -> String {
        std::fs::read_to_string(self.env.ai_dir.join("usage.tsv")).unwrap_or_default()
    }
    fn presets(&self) -> Vec<String> {
        self.usage().lines().filter_map(|l| l.split('\t').nth(1)).map(|s| s.to_string()).collect()
    }
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().map(|l| l.to_string()).collect()
    }
    fn nb_dir(&self) -> PathBuf {
        self.base.join("root/notebooks/spain")
    }
    fn reload(&self) -> NotebookInfo {
        let mut nb = NotebookInfo::default();
        assert_eq!(store_load_info("spain", &mut nb), 0);
        nb
    }
    fn answers(&self) -> NotebookAnswers {
        answers_load(&self.env.ai_dir, "spain")
    }
    fn names(&self) -> Nav {
        let mut nav = Nav::default();
        nav_init(&mut nav);
        let _ = nav_load("spain", &mut nav);
        nav
    }
    fn set_settings(&self, text: &str) {
        std::fs::write(self.env.ai_dir.join("settings.ini"), text).unwrap();
    }
    fn reply(&self, n: usize, body: &str) {
        std::fs::write(self.replies.join(format!("{n}.json")), body).unwrap();
    }
}

/// A fresh scratch store/AI dir (as test_digest_job's): three document pages (p1, p3, p4), a key, the fake curl.
fn fx(tag: &str, replies: &[&str]) -> Fx {
    drain(); // (jobs an earlier test left in the queue run out first)
    let base = PathBuf::from(tl_tmp()).join(format!("digest-pages-{tag}-{}", std::process::id()));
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
    digest_note_reset();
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

/// The chapter reply of the digest fixture (title "The Beginning").
fn chapter() -> String {
    std::fs::read_to_string(fixture_dir().join("reply.json")).unwrap()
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

/// Writes the request and runs the job as its child does; the result as the UI would read it.
fn run_job(f: &Fx, kind: DigestKind, upto: u32) -> Option<DigestOutcome> {
    assert_eq!(digest_write_request(&f.env, &req(kind, upto)), 0);
    let _ = digest_job_run("spain", f.env.ai_dir.to_str().unwrap());
    digest_read_result(&f.env, "spain")
}

/// The pages of a Pages result and how many were added to `nb` by applying it.
fn apply(f: &Fx, nb: &mut NotebookInfo) -> u32 {
    digest_apply_pending(nb, &f.env).unwrap_or(9999)
}

fn ix(nb: &NotebookInfo, pid: u32) -> usize {
    nb.page_ids.iter().position(|&p| p == pid).unwrap_or(usize::MAX)
}

fn page_paper(nb: &NotebookInfo, pid: u32) -> PaperKind {
    let at = nb.page_ids.iter().position(|&p| p == pid).unwrap();
    store_page_paper(nb, at as i32)
}

/// A role-0 picture paper: what the answer pages and the digest's pages have (never a document page's).
fn is_template(paper: PaperKind) -> bool {
    paper_is_image(paper) && !paper_is_document(paper) && paper == paper_image(PAPER_ROLE_TEMPLATE, paper_image_id(paper))
}

fn page_of_tag(f: &Fx, tag: &str) -> Vec<u32> {
    let mut v: Vec<u32> = f.answers().digest_pages.iter().filter(|(_, t)| t.as_str() == tag).map(|(p, _)| *p).collect();
    v.sort_unstable();
    v
}

fn drain() {
    let mut ms = 0;
    while bg_busy() && ms < 60000 {
        let _ = bg_poll_job(None, None);
        sleep_ms(5);
        ms += 5;
    }
}

/// A digest job of another notebook keeps the one child busy, so the jobs queued for "spain" wait in the queue.
fn block_slot(f: &Fx) {
    check!(digest_queue(&f.env, &DigestRequest { nb_id: "blocker".into(), kind: DigestKind::Upto, upto_pdf_page: 1, auto: false }));
    check!(bg_pending(BgKind::Digest, "blocker"));
}

fn release(f: &Fx) {
    let _ = bg_unqueue(BgKind::Digest, "spain", f.env.ai_dir.to_str().unwrap());
    let _ = std::fs::remove_file(f.jobs().join("spain.digest.req"));
    drain();
}

fn queued_request(f: &Fx) -> Option<DigestRequest> {
    digest_read_request(&f.env, "spain")
}

fn outline_page_is_template_role_and_named() {
    let f = fx("outline", &[]);
    let out = run_job(&f, DigestKind::Outline, 0);
    let Some(DigestOutcome::Pages { tag, inserts, .. }) = out else {
        check!(false);
        return;
    };
    check!(tag == "outline" && inserts.len() == 1 && inserts[0].after_page_id == 0 && inserts[0].name == "Book outline");
    check!(f.calls().is_empty() && f.usage().is_empty()); // (no Gemini call)
    check!(inserts[0].png.exists());
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);
    // before the first book page: the notebook's first page
    let pid = nb.page_ids[0];
    check!(!f.nb.page_ids.contains(&pid));
    let paper = page_paper(&nb, pid);
    check!(paper_is_image(paper) && !paper_is_document(paper) && is_template(paper));
    check!(ai_is_answer_paper(&nb, paper));
    check!(nav_name(&f.names(), pid) == "Book outline");
    // recorded as a digest page and a picture, never as an answer
    let a = f.answers();
    check!(a.digest_pages.get(&pid).map(|s| s.as_str()) == Some("outline") && a.pictures.contains(&paper_image_id(paper)));
    check!(a.answer_pages.is_empty() && a.items.is_empty());
    // the result and the pictures are cleared once the page is in; the notebook on disk has it
    check!(!f.jobs().join("spain.digest.result").exists() && !f.jobs().join("spain.digest").exists());
    check!(f.reload().page_ids == nb.page_ids);
    // a page added after it does not carry its paper (it is no template)
    check!(store_new_page_paper(&nb, paper) != paper);
    // (a second apply finds nothing waiting)
    check!(apply(&f, &mut nb) == 0);
}

fn outline_rebuild_replaces_uninked() {
    let f = fx("rebuild", &[&chapter()]);
    let mut nb = f.nb.clone();
    check!(matches!(run_job(&f, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1);
    let first = page_of_tag(&f, "outline");
    check!(first.len() == 1 && nb.npages() == 5);
    // tapped again: the page nobody wrote on is replaced, not added to (the picture is the same, the page is new)
    check!(matches!(run_job(&f, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);
    let second = page_of_tag(&f, "outline");
    check!(second.len() == 1 && second != first && !nb.page_ids.contains(&first[0]) && nb.page_ids[0] == second[0]);
    check!(f.reload().page_ids == nb.page_ids);
    // the deleted page's name is gone with it
    check!(nav_name(&f.names(), first[0]).is_empty() && nav_name(&f.names(), second[0]) == "Book outline");
    // built chapters show their first sentence, the others "not read yet": the outline changes with the digest
    // (its picture is another one), and the page still replaces the last
    check!(digest_build_upto(&f.env, &f.nb, 2, NOW) == Ok(1));
    check!(matches!(run_job(&f, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);
    check!(page_of_tag(&f, "outline").len() == 1);
}

fn reply_for_recap() -> String {
    reply("# Ignored heading\nThe book has set out the problem so far.\n\n- the first term\n- the second term\n\nYou stopped at the start of the second chapter.")
}

fn recap_inserted_before_current_page() {
    let f = fx("recap", &[&chapter(), &reply_for_recap()]);
    // asked on the second chapter's page (p4, index 3): the first chapter is built first, then the recap is made
    let out = run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0);
    let Some(DigestOutcome::Pages { tag, inserts, built }) = out else {
        check!(false);
        return;
    };
    check!(tag == "recap" && built == 1 && inserts.len() == 1);
    check!(inserts[0].after_page_id == 3 && inserts[0].name.starts_with("Where was I? \u{b7} "));
    check!(f.presets() == vec!["digest", "recap"]);
    let calls = f.calls();
    check!(calls.len() == 2);
    let body = log_field(&calls[1], "body");
    check!(body.contains("\"media_resolution\":{\"level\":\"MEDIA_RESOLUTION_MEDIUM\"}") && !body.contains("MEDIA_RESOLUTION_HIGH") && !body.contains("MEDIA_RESOLUTION_LOW"));
    // what came before goes with the pages of the current chapter read so far (one page here), paper only
    check!(body.contains("What came before (chapter digests of this book):") && body.contains("1. Introduction (pp. 1"));
    check!(body.contains("A first chapter. It sets out the problem and the people in it."));
    check!(body.contains("Where the reader is: PDF page 3") && body.contains("paper only"));
    check!(body.matches("inline_data").count() == 1 || body.matches("inlineData").count() == 1);
    check!(body.contains("about 250 words") && body.contains("minimal"));
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);
    // the page just before the page the reader is on (p4): swipe back once
    let at = nb.page_ids.iter().position(|&p| p == 4).unwrap();
    let recap = nb.page_ids[at - 1];
    check!(at == 4 && page_of_tag(&f, "recap") == vec![recap] && nb.page_ids[at - 2] == 3);
    check!(nav_name(&f.names(), recap).starts_with("Where was I? \u{b7} "));
    check!(is_template(page_paper(&nb, recap)));
    check!(digest_take_landed().as_deref() == Some("recap"));
    check!(digest_added_message("recap") == "Where was I? The recap is on the page before.");
    // the notebook is left where it was: p4 is still the page the reader was on
    check!(f.answers().answer_pages.is_empty());
}

fn recap_on_the_first_page_goes_first() {
    let f = fx("recap-first", &[&reply_for_recap()]);
    let out = run_job(&f, DigestKind::Recap { at_page_id: 1 }, 0);
    check!(matches!(&out, Some(DigestOutcome::Pages { inserts, .. }) if inserts[0].after_page_id == 0));
    check!(f.calls().len() == 1 && f.presets() == vec!["recap"]);
    // an id the notebook does not have, or a notebook that is no book
    let f = fx("recap-gone", &[&reply_for_recap()]);
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 77 }, 0), Some(DigestOutcome::Failed(m)) if m.contains("the page is gone")));
    f.set_settings("digest_min_pages = 60\n");
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Failed(m)) if m.contains("not a book")));
    check!(f.calls().is_empty());
}

fn inked_recap_kept_new_one_added() {
    let f = fx("inked", &[&chapter(), &reply_for_recap(), &reply("Another recap, in other words.")]);
    let mut nb = f.nb.clone();
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1);
    let old = page_of_tag(&f, "recap")[0];
    // the reader writes on it
    draw_line(&nb, nb.page_ids.iter().position(|&p| p == old).unwrap() as i32, 300.0);
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(f.calls().len() == 3); // (the chapter was built the first time: one call more, for the recap)
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 6);
    // the inked one stays (and is the reader's now: no tag), the new one is added after it, before p4
    let new = page_of_tag(&f, "recap");
    check!(new.len() == 1 && new[0] != old && nb.page_ids.contains(&old));
    check!(ix(&nb, old) + 1 == ix(&nb, new[0]) && ix(&nb, new[0]) + 1 == ix(&nb, 4));
    check!(!f.answers().digest_pages.contains_key(&old));
    // a third recap replaces the new (blank) one, and leaves the inked one alone
    f.reply(4, &reply("A third recap."));
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 6);
    check!(nb.page_ids.contains(&old) && !nb.page_ids.contains(&new[0]));
    let third = page_of_tag(&f, "recap");
    check!(third.len() == 1 && ix(&nb, old) + 1 == ix(&nb, third[0]) && ix(&nb, third[0]) + 1 == ix(&nb, 4));
    // a link to a page keeps it too, even with no ink (a contents page the reader drew points at it)
    std::fs::write(f.nb_dir().join("links.ini"), format!("link.1=1,p{}\n", third[0])).unwrap();
    f.reply(5, &reply("A fourth recap."));
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 7);
    check!(nb.page_ids.contains(&third[0]) && nb.page_ids.contains(&old));
}

fn auto_recap_after_3_days_only() {
    let f = fx("auto", &[]);
    let nb = f.nb.clone();
    block_slot(&f);
    // the book was read 2 days ago: nothing
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 2 * DAY, page_id: 4 }).unwrap();
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_none());
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // the open replaced the position
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW, 4)));
    // 4 days ago, on a page of the second chapter: the recap is queued, building the chapters before it first
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 4 * DAY, page_id: 3 }).unwrap();
    let want = digest_open_check(&nb, 3, &f.env, NOW);
    check!(want == Some(DigestRequest { auto: true, ..req(DigestKind::Recap { at_page_id: 4 }, 2) }));
    check!(bg_pending(BgKind::Digest, "spain") && queued_request(&f) == want);
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW, 4)));
    release(&f);
    // exactly 3 days counts
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 3 * DAY, page_id: 3 }).unwrap();
    block_slot(&f);
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_some());
    release(&f);
    // on the first chapter's page: nothing came before, so no recap
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 9 * DAY, page_id: 1 }).unwrap();
    check!(digest_open_check(&nb, 0, &f.env, NOW).is_none() && !bg_pending(BgKind::Digest, "spain"));
    // no digest_auto, no key, a short PDF: none either
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 9 * DAY, page_id: 4 }).unwrap();
    f.set_settings("digest_min_pages = 3\ndigest_chunk = 2\ndigest_auto = off\n");
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_none());
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 9 * DAY, page_id: 4 }).unwrap();
    f.set_settings("digest_min_pages = 60\n");
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_none());
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| r.last_read) == Some(NOW - 9 * DAY)); // (a short PDF keeps no position)
    f.set_settings("digest_min_pages = 3\ndigest_chunk = 2\n");
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 9 * DAY, page_id: 4 }).unwrap();
    std::fs::remove_file(f.env.ai_dir.join("gemini_key")).unwrap();
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_none() && !bg_pending(BgKind::Digest, "spain"));
    drain();
}

fn auto_recap_skips_switched_off_book() {
    let f = fx("auto-off-book", &[]);
    let nb = f.nb.clone();
    check!(digest_build_upto(&f.env, &nb, 0, NOW) == Ok(0)); // (the plan file, which holds the key)
    block_slot(&f);
    check!(digest_set_auto(&f.env, &nb, false) == Ok(()));
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 4 * DAY, page_id: 3 }).unwrap();
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_none() && !bg_pending(BgKind::Digest, "spain"));
    // the position is still kept
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW, 4)));
    check!(digest_set_auto(&f.env, &nb, true) == Ok(()));
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 4 * DAY, page_id: 3 }).unwrap();
    check!(digest_open_check(&nb, 3, &f.env, NOW).is_some());
    release(&f);
    drain();
}

fn queued_auto_recap_stops_when_switched_off() {
    // an automatic recap queued before the switch was turned off: no Gemini call, no page, and (being automatic) no toast
    let f = fx("auto-off-recap", &[&chapter(), &reply_for_recap()]);
    let nb = f.nb.clone();
    check!(digest_build_upto(&f.env, &nb, 0, NOW) == Ok(0)); // (the plan file, which holds the key)
    check!(digest_set_auto(&f.env, &nb, false) == Ok(()));
    let mut r = req(DigestKind::Recap { at_page_id: 4 }, 0);
    r.auto = true;
    check!(digest_write_request(&f.env, &r) == 0);
    let _ = digest_job_run("spain", f.env.ai_dir.to_str().unwrap());
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Failed(m)) if m.starts_with("auto_off")));
    check!(f.calls().is_empty());
    check!(page_of_tag(&f, "recap").is_empty());
    check!(digest_finished_message(&f.env, "spain").is_empty());
    // a tapped recap does not care about the switch
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(!f.calls().is_empty());
}

fn recap_zero_days_disables() {
    let f = fx("zero", &[]);
    f.set_settings("digest_min_pages = 3\ndigest_chunk = 2\nrecap_after_days = 0\n");
    reading_save(&f.env.ai_dir, "spain", &ReadingPos { last_read: NOW - 400 * DAY, page_id: 4 }).unwrap();
    check!(digest_open_check(&f.nb, 3, &f.env, NOW).is_none());
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    // (the position is still kept: the setting may be changed later)
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| r.last_read) == Some(NOW));
}

fn no_reading_pos_no_recap() {
    let f = fx("nopos", &[]);
    check!(reading_load(&f.env.ai_dir, "spain").is_none());
    check!(digest_open_check(&f.nb, 3, &f.env, NOW).is_none());
    check!(!bg_pending(BgKind::Digest, "spain") && queued_request(&f).is_none());
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW, 4)));
}

fn reading_position_kept_while_open_and_on_leave() {
    let f = fx("pos", &[]);
    let nb = f.nb.clone();
    // nothing is kept for a notebook that was not opened through the check
    digest_note_page_at(&nb, 1, NOW);
    digest_note_page_at(&nb, 1, NOW + 5000);
    check!(reading_load(&f.env.ai_dir, "spain").is_none());
    digest_leave(&nb, 1, NOW + 6000);
    check!(reading_load(&f.env.ai_dir, "spain").is_none());
    check!(digest_open_check(&nb, 0, &f.env, NOW).is_none());
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW, 1)));
    // page turns: at most once in 10 minutes (and never the turn that opens the notebook)
    digest_note_open(&nb, 0);
    digest_note_page_at(&nb, 2, NOW + 300);
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| r.last_read) == Some(NOW));
    digest_note_page_at(&nb, 2, NOW + 650);
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW + 650, 3)));
    digest_note_page_at(&nb, 3, NOW + 700);
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW + 650, 3)));
    // leaving writes it, once
    digest_leave(&nb, 3, NOW + 900);
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW + 900, 4)));
    digest_leave(&nb, 0, NOW + 1000);
    check!(reading_load(&f.env.ai_dir, "spain").map(|r| (r.last_read, r.page_id)) == Some((NOW + 900, 4)));
}

fn zotero_page_map_ignores_digest_pages() {
    let f = fx("zmap", &[&chapter(), &reply_for_recap()]);
    let mut nb = f.nb.clone();
    check!(matches!(run_job(&f, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1);
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 6);
    let papers: Vec<PaperKind> = (0..nb.npages()).map(|i| store_page_paper(&nb, i)).collect();
    // outline, p1, p2 (notes), p3, recap, p4: the book's three pages are PDF pages 0, 1, 2 and nothing else maps
    let map = grimoire::zotero_ink::pdf_page_index_map(&papers, 3);
    check!(map == vec![None, Some(0), None, Some(1), None, Some(2)]);
    check!(papers.iter().filter(|&&p| paper_is_document(p)).count() == 3);
}

fn digest_pages_not_planning_edges_or_ask_targets() {
    let f = fx("skip", &[&chapter(), &reply_for_recap()]);
    let mut nb = f.nb.clone();
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1);
    let recap = page_of_tag(&f, "recap")[0];
    let recap_ix = nb.page_ids.iter().position(|&p| p == recap).unwrap() as i32;
    // the plan is what it was: the recap's own name is no chapter start (and the pages in between shift nothing)
    check!(digest_build_upto(&f.env, &nb, 0, NOW) == Ok(0));
    let plan = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(plan.chapters.iter().map(|c| (c.0, c.1, c.3.as_str())).collect::<Vec<_>>() == vec![(1, 2, "1. Introduction"), (3, 3, "2. The Reconquista")]);
    // an answer-page name on the recap would not cut a chapter either (it is not a book page)
    check!(!paper_is_document(page_paper(&nb, recap)));
    // ink on the recap is the reader's note: no mark for Ask to explain, no follow-up question, no page sent as context
    draw_line(&nb, recap_ix, 300.0);
    draw_line(&nb, 4, 300.0); // p4, an ordinary page
    let (presets, settings, _) = ai_load_or_init(&f.env.ai_dir);
    let explain = presets.iter().find(|p| p.id == "explain-marks").unwrap();
    let answers = f.answers();
    let plan = plan_ask(&nb, 4, explain, PagesSel::NewMarks, ContextLevel::Nearby, &settings, &answers);
    let targets: Vec<u32> = plan.targets.iter().map(|t| t.page_id).collect();
    check!(targets == vec![4] && plan.followups.is_empty());
    let check_notes = presets.iter().find(|p| p.id == "check-notes").unwrap();
    let plan = plan_ask(&nb, 4, check_notes, PagesSel::ThisPage, ContextLevel::Nearby, &settings, &answers);
    check!(plan.context_pages.iter().all(|c| c.page_id != recap) && plan.followups.is_empty());
    // asked on the recap itself it is just the page asked about (no follow-up chain to a page it "answers")
    let plan = plan_ask(&nb, recap_ix, check_notes, PagesSel::ThisPage, ContextLevel::Nearby, &settings, &answers);
    check!(plan.followups.is_empty() && plan.targets.iter().map(|t| t.page_id).collect::<Vec<_>>() == vec![recap]);
    // a kept (inked) recap that lost its tag is the reader's page again
    let mut a2 = answers.clone();
    a2.digest_pages.clear();
    let plan = plan_ask(&nb, 4, explain, PagesSel::NewMarks, ContextLevel::Nearby, &settings, &a2);
    check!(plan.targets.iter().map(|t| t.page_id).collect::<Vec<_>>() == vec![recap, 4]);
    // the [digest] section round-trips, and a state file without it loads empty
    check!(answers_save(&f.env.ai_dir, "spain", &answers) == 0);
    let text = std::fs::read_to_string(f.env.ai_dir.join("answers/spain.ini")).unwrap();
    check!(text.contains(&format!("[digest]\n{recap}=recap\n")));
    check!(f.answers().digest_pages == answers.digest_pages && f.answers().pictures == answers.pictures);
    std::fs::write(f.env.ai_dir.join("answers/spain.ini"), text.replace(&format!("[digest]\n{recap}=recap\n"), "")).unwrap();
    check!(f.answers().digest_pages.is_empty());
    std::fs::write(f.env.ai_dir.join("answers/spain.ini"), format!("[digest]\n{recap}=recap\n7=bogus\nx=recap\n")).unwrap();
    check!(f.answers().digest_pages.len() == 1);
}

fn split_reply() -> String {
    reply("{\"chapters\":[{\"page\":1,\"title\":\"Alpha\"},{\"page\":2,\"title\":\"Beta\"},{\"page\":3,\"title\":\"Gamma\"},{\"page\":9,\"title\":\"Off the end\"}]}")
}

/// The notebook with no names of the reader's: the plan is fixed chunks ([1-2] [3-3]) until a split is accepted.
fn split_fx(tag: &str) -> Fx {
    let f = fx(tag, &[&split_reply()]);
    std::fs::write(f.nb_dir().join("nav.ini"), "# Grimoire: page names\n").unwrap();
    f
}

fn split_proposal_not_used_until_accepted() {
    let f = split_fx("split");
    let out = run_job(&f, DigestKind::Split { at_page_id: 4 }, 0);
    let Some(DigestOutcome::Pages { tag, inserts, .. }) = out else {
        check!(false);
        return;
    };
    check!(tag == "split" && inserts.len() == 1 && inserts[0].after_page_id == 3 && inserts[0].name == "Proposed chapters");
    // every page in one request at LOW resolution, 1-based PDF pages stated in the prompt; ledger row "split"
    let calls = f.calls();
    check!(calls.len() == 1 && f.presets() == vec!["split"]);
    let body = log_field(&calls[0], "body");
    check!(body.matches("MEDIA_RESOLUTION_LOW").count() == 3 && !body.contains("MEDIA_RESOLUTION_MEDIUM") && !body.contains("MEDIA_RESOLUTION_HIGH"));
    check!(body.contains("first image is PDF page 1") && body.contains("last is PDF page 3") && body.contains("responseJsonSchema"));
    // a proposal in the digest, flagged for the sheet, and the plan is still the chunks
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.split == vec![(1, "Alpha".to_string()), (2, "Beta".to_string()), (3, "Gamma".to_string())] && !d.split_accepted);
    let text = std::fs::read_to_string(f.env.ai_dir.join("digests/nb-spain.ini")).unwrap();
    check!(text.contains("\nsplit_status = proposed\n"));
    let plan = plan_file_load(&f.env.ai_dir, "spain").unwrap();
    check!(plan.split_proposed && plan.chapters.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>() == vec![(1, 2), (3, 3)]);
    check!(std::fs::read_to_string(f.env.ai_dir.join("digests/plans/spain.ini")).unwrap().contains("\nsplit = proposed\n"));
    // the page lists them, before the page asked from
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);
    let page = page_of_tag(&f, "split")[0];
    let at = nb.page_ids.iter().position(|&p| p == 4).unwrap();
    check!(nb.page_ids[at - 1] == page && nav_name(&f.names(), page) == "Proposed chapters");
    check!(is_template(page_paper(&nb, page)));
    // another planning run (the chunks) is the same until the reader takes it
    check!(digest_build_upto(&f.env, &nb, 0, NOW) == Ok(0));
    check!(plan_file_load(&f.env.ai_dir, "spain").unwrap().chapters.len() == 2);
    // Use these chapters: the names are written and the plan takes them
    check!(digest_accept_split(&mut nb, &f.env) == Ok(3));
    check!(digest_load(&f.env.ai_dir, "nb-spain").split_accepted);
    check!(!plan_file_load(&f.env.ai_dir, "spain").unwrap().split_proposed);
    let nav = f.names();
    check!(nav_name(&nav, 1) == "Alpha" && nav_name(&nav, 3) == "Beta" && nav_name(&nav, 4) == "Gamma");
    check!(digest_build_upto(&f.env, &nb, 0, NOW) == Ok(0));
    check!(plan_file_load(&f.env.ai_dir, "spain").unwrap().chapters.iter().map(|c| (c.0, c.1, c.3.clone())).collect::<Vec<_>>() == vec![(1, 1, "Alpha".to_string()), (2, 2, "Beta".to_string()), (3, 3, "Gamma".to_string())]);
    // and again is nothing
    check!(digest_accept_split(&mut nb, &f.env) == Ok(0));
}

fn split_proposal_then_accept_writes_names_only_on_unnamed() {
    let f = fx("accept", &[&split_reply()]);
    // the fixture names p1 and p4 (as the reader's: no PDF outline to say otherwise)
    check!(matches!(run_job(&f, DigestKind::Split { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1);
    check!(digest_accept_split(&mut nb, &f.env) == Ok(1));
    let nav = f.names();
    check!(nav_name(&nav, 1) == "1. Introduction" && nav_name(&nav, 4) == "2. The Reconquista");
    check!(nav_name(&nav, 3) == "Beta"); // (the one document page with no name)
    check!(digest_load(&f.env.ai_dir, "nb-spain").split_accepted);
    // the page names that were there are untouched on disk too
    let text = std::fs::read_to_string(f.nb_dir().join("nav.ini")).unwrap();
    check!(text.contains("name.1=1. Introduction") && text.contains("name.3=Beta") && text.contains("name.4=2. The Reconquista"));
}

/// Once the proposal is settled its page goes, unless it is the open page (the editor turns off it first) or the
/// reader made it theirs; the name goes with it.
fn settled_proposal_page_is_retired() {
    let f = split_fx("retire");
    check!(matches!(run_job(&f, DigestKind::Split { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);
    let page = page_of_tag(&f, "split")[0];
    // open on it: it stays, as the reader's page now
    nb.last_page = nb.page_ids.iter().position(|&p| p == page).unwrap() as i32;
    let mut held = nb.clone();
    check!(grimoire::ai_job::ai_retire_digest_pages(&mut held, &f.env, "split") == Ok(0));
    check!(held.page_ids.contains(&page) && page_of_tag(&f, "split").is_empty());
    // again, with another page open: it goes, and its name with it
    let f = split_fx("retire2");
    check!(matches!(run_job(&f, DigestKind::Split { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1);
    let page = page_of_tag(&f, "split")[0];
    nb.last_page = 0;
    check!(digest_discard_split(&nb, &f.env).is_ok());
    check!(grimoire::ai_job::ai_retire_digest_pages(&mut nb, &f.env, "split") == Ok(1));
    check!(!nb.page_ids.contains(&page) && nb.npages() == 4 && page_of_tag(&f, "split").is_empty());
    check!(nav_name(&f.names(), page).is_empty());
    let mut disk = NotebookInfo::default();
    check!(store_load_info("spain", &mut disk) == 0 && !disk.page_ids.contains(&page));
    // nothing tagged: nothing to do
    check!(grimoire::ai_job::ai_retire_digest_pages(&mut nb, &f.env, "split") == Ok(0) && nb.npages() == 4);
}

fn discard_split_clears() {
    let f = split_fx("discard");
    check!(matches!(run_job(&f, DigestKind::Split { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    let nb = f.nb.clone();
    check!(plan_file_load(&f.env.ai_dir, "spain").unwrap().split_proposed);
    check!(digest_discard_split(&nb, &f.env).is_ok());
    let d = digest_load(&f.env.ai_dir, "nb-spain");
    check!(d.split.is_empty() && !d.split_accepted);
    check!(!std::fs::read_to_string(f.env.ai_dir.join("digests/nb-spain.ini")).unwrap().contains("split"));
    check!(!plan_file_load(&f.env.ai_dir, "spain").unwrap().split_proposed);
    // no names were written
    check!(nav_name(&f.names(), 1).is_empty() && nav_name(&f.names(), 3).is_empty());
    // nothing to accept afterwards
    let mut nb = nb;
    check!(digest_accept_split(&mut nb, &f.env) == Ok(0));
    // a proposal with no chapters in it is an error, nothing is written
    let f = split_fx("split-bad");
    f.reply(1, &reply("{\"chapters\":[{\"page\":2,\"title\":\"Only one\"}]}"));
    check!(matches!(run_job(&f, DigestKind::Split { at_page_id: 4 }, 0), Some(DigestOutcome::Failed(m)) if m.contains("found no chapters")));
    check!(digest_load(&f.env.ai_dir, "nb-spain").split.is_empty() && f.usage().lines().count() == 1);
}

fn page_kind_replaces_pending_upto() {
    let f = fx("merge", &[]);
    block_slot(&f);
    let ai = f.env.ai_dir.to_str().unwrap().to_string();
    check!(digest_queue(&f.env, &req(DigestKind::Upto, 2)));
    check!(bg_kind_count(BgKind::Digest) == 2);
    // a page kind takes the place of the waiting Upto, keeping the larger limit
    let recap = req(DigestKind::Recap { at_page_id: 4 }, 1);
    check!(digest_queue(&f.env, &recap));
    check!(queued_request(&f) == Some(req(DigestKind::Recap { at_page_id: 4 }, 2)));
    check!(bg_kind_count(BgKind::Digest) == 2);
    // another page kind is refused and leaves the first alone (the job stays queued)
    check!(!digest_queue(&f.env, &req(DigestKind::Outline, 0)));
    check!(!digest_queue(&f.env, &req(DigestKind::Split { at_page_id: 4 }, 0)));
    check!(!digest_queue(&f.env, &req(DigestKind::Recap { at_page_id: 4 }, 0)));
    check!(queued_request(&f) == Some(req(DigestKind::Recap { at_page_id: 4 }, 2)) && bg_kind_count(BgKind::Digest) == 2);
    // an Upto joins it by raising the limit; an All is refused
    check!(digest_queue(&f.env, &req(DigestKind::Upto, 3)));
    check!(queued_request(&f) == Some(req(DigestKind::Recap { at_page_id: 4 }, 3)));
    check!(!digest_queue(&f.env, &req(DigestKind::All, u32::MAX)));
    check!(queued_request(&f) == Some(req(DigestKind::Recap { at_page_id: 4 }, 3)) && bg_kind_count(BgKind::Digest) == 2);
    check!(bg_unqueue(BgKind::Digest, "spain", &ai)); // (it is still in the queue, once)
    check!(!bg_unqueue(BgKind::Digest, "spain", &ai));
    let _ = std::fs::remove_file(f.jobs().join("spain.digest.req"));
    // Upto and All still do not mix, as before
    check!(digest_queue(&f.env, &req(DigestKind::All, 0)));
    check!(!digest_queue(&f.env, &req(DigestKind::Upto, 2)));
    release(&f);
    // the Split's page id travels in the request
    check!(digest_write_request(&f.env, &req(DigestKind::Split { at_page_id: 3 }, 0)) == 0);
    check!(queued_request(&f) == Some(req(DigestKind::Split { at_page_id: 3 }, 0)));
    let _ = std::fs::remove_file(f.jobs().join("spain.digest.req"));
    // a recap, outline or proposal that waits to go in is not overwritten by a new request
    let f2 = fx("merge-waiting", &[]);
    check!(matches!(run_job(&f2, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    check!(!digest_queue(&f2.env, &req(DigestKind::Upto, 2)) && !digest_queue(&f2.env, &req(DigestKind::Outline, 0)));
    check!(matches!(digest_read_result(&f2.env, "spain"), Some(DigestOutcome::Pages { .. })));
    let mut nb = f2.nb.clone();
    check!(apply(&f2, &mut nb) == 1);
    check!(digest_queue(&f2.env, &req(DigestKind::Upto, 0)));
    release(&f2);
}

fn waiting_pages_survive_a_later_job() {
    // an Upto that runs after a recap (queued behind it) must not write over the recap's result
    let f = fx("survive", &[&chapter(), &reply_for_recap()]);
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    assert_eq!(digest_write_request(&f.env, &req(DigestKind::Upto, 0)), 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 0);
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Pages { tag, .. }) if tag == "recap"));
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1);
    check!(!f.jobs().join("spain.digest.result").exists());
}

fn pashto_title_typesets() {
    let title = "\u{67e}\u{681}\u{62a}\u{648} \u{644}\u{648}\u{633}\u{62a}\u{646}\u{6cd} (Pashto) 1";
    let f = fx("pashto", &[]);
    std::fs::write(f.nb_dir().join("nav.ini"), format!("# Grimoire: page names\nname.1={title}\nname.4=Latin Chapter\n")).unwrap();
    let out = run_job(&f, DigestKind::Outline, 0);
    let Some(DigestOutcome::Pages { inserts, .. }) = out else {
        check!(false);
        return;
    };
    check!(inserts.len() == 1);
    let file = std::fs::File::open(&inserts[0].png).unwrap();
    let mut rd = png::Decoder::new(std::io::BufReader::new(file)).read_info().unwrap();
    let mut buf = vec![0u8; rd.output_buffer_size().unwrap_or(0)];
    let info = rd.next_frame(&mut buf).unwrap();
    let ink = buf[..info.buffer_size()].iter().filter(|&&v| v < 128).count();
    check!(info.width == W as u32 && info.height == H as u32 && ink > 500);
    // and the line itself: Arabic-script text in a numbered item draws something of its own
    let blank = typeset_pages(&[Block::Heading("Book outline".into())], W, H, DPI);
    let with = typeset_pages(&[Block::Heading("Book outline".into()), Block::Numbered(1, format!("**{title}** \u{2026} p.1 \u{2014} \u{67e}\u{681}\u{62a}\u{648}"))], W, H, DPI);
    check!(blank.len() == 1 && with.len() == 1 && blank[0] != with[0]);
    check!(with[0].iter().any(|&v| v < 128));
    // the plan file keeps the title whole (one line, cut by characters, never in the middle of one)
    check!(plan_file_load(&f.env.ai_dir, "spain").is_some_and(|p| p.chapters.iter().any(|c| c.3 == title)));
}

fn gemini_failures_leave_no_page() {
    // offline: queued, the request is kept, no result of pages; the cap refuses before a call; a bad answer fails
    let f = fx("fail", &["", &chapter()]);
    std::fs::write(f.replies.join("1.exit"), "6").unwrap();
    check!(digest_write_request(&f.env, &req(DigestKind::Recap { at_page_id: 4 }, 0)) == 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 1);
    check!(digest_read_result(&f.env, "spain") == Some(DigestOutcome::Queued));
    check!(f.jobs().join("spain.digest.req").exists() && digest_read_request(&f.env, "spain") == Some(req(DigestKind::Recap { at_page_id: 4 }, 0)));
    let f = fx("fail-cap", &[&chapter()]);
    let month: String = grimoire::send_record::send_utc_iso(wall_time()).chars().take(7).collect();
    std::fs::write(f.env.ai_dir.join("usage.tsv"), format!("{month}-01T00:00:00Z\tdigest\tgemini-3.1-flash-lite\t0\t0\t0\t0\t0\t7.999999\n")).unwrap();
    check!(digest_write_request(&f.env, &req(DigestKind::Split { at_page_id: 4 }, 0)) == 0);
    check!(digest_job_run("spain", f.env.ai_dir.to_str().unwrap()) == 1);
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Failed(m)) if m == "cap"));
    check!(f.calls().is_empty());
    let f = fx("fail-bad", &[&chapter(), &reply("")]);
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Failed(m)) if m.starts_with("gemini")));
    check!(!f.jobs().join("spain.digest").exists() || std::fs::read_dir(f.jobs().join("spain.digest")).map(|d| d.count()).unwrap_or(0) == 0);
}

/// An automatic recap (queued by the open check) says nothing when it fails or the monthly cap stops it; a recap the
/// reader tapped says so, and a request file written before the flag existed reads as not automatic.
fn auto_recap_cap_is_silent() {
    let f = fx("auto-silent", &[]);
    let mut r = req(DigestKind::Recap { at_page_id: 4 }, 0);
    r.auto = true;
    check!(digest_write_request(&f.env, &r) == 0);
    check!(digest_read_request(&f.env, "spain") == Some(r.clone()));
    check!(digest_write_result(&f.env, "spain", &DigestOutcome::Failed("cap".into())) == 0);
    check!(digest_finished_message(&f.env, "spain").is_empty());
    check!(!f.jobs().join("spain.digest.req").exists() && !f.jobs().join("spain.digest.result").exists());
    // any other failure of an automatic run is silent too
    check!(digest_write_request(&f.env, &r) == 0);
    check!(digest_write_result(&f.env, "spain", &DigestOutcome::Failed("gemini: HTTP 500".into())) == 0);
    check!(digest_finished_message(&f.env, "spain").is_empty());
    // the same cap on a tapped recap is toasted
    r.auto = false;
    check!(digest_write_request(&f.env, &r) == 0);
    check!(digest_write_result(&f.env, "spain", &DigestOutcome::Failed("cap".into())) == 0);
    check!(digest_finished_message(&f.env, "spain") == "Digest: monthly limit reached");
    // a request file without the key is not automatic
    std::fs::write(f.jobs().join("spain.digest.req"), "nb = spain\nkind = recap\nupto = 0\nat = 4\n").unwrap();
    check!(digest_read_request(&f.env, "spain").is_some_and(|q| !q.auto));
    // an automatic recap that worked is toasted
    r.auto = true;
    check!(digest_write_request(&f.env, &r) == 0);
    check!(digest_write_result(&f.env, "spain", &DigestOutcome::Done { built: 1 }) == 0);
    check!(digest_finished_message(&f.env, "spain") == "Digest: 1 chapter added");
    check!(digest_result_message(&DigestOutcome::Failed("cap".into())) == "Digest: monthly limit reached");
}

// ---- review fixes ----

fn failed_apply_keeps_the_open_page_by_its_id() {
    // A new recap replaces the old one (deleted, no ink) before its inserts go in; when every insert is then
    // left out (its picture is gone) nothing is added, yet the open page is at another index. The editor re-syncs
    // by the id whenever the page list changed, not only when pages were added, else the next save writes the
    // open page's strokes into its neighbour's file.
    let f = fx("resync", &[&chapter(), &reply_for_recap(), &reply("Another recap, in other words.")]);
    let mut nb = f.nb.clone();
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1);
    let old = page_of_tag(&f, "recap")[0];
    let open = 4u32;
    let before = ix(&nb, open);
    nb.last_page = before as i32;
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    // its pictures are gone: every insert is skipped
    for e in std::fs::read_dir(f.jobs().join("spain.digest")).unwrap().flatten() {
        if e.file_name().to_string_lossy().ends_with(".png") {
            std::fs::remove_file(e.path()).unwrap();
        }
    }
    let ids_before = nb.page_ids.clone();
    let added = digest_apply_pending(&mut nb, &f.env);
    check!(added == Ok(0));
    check!(!nb.page_ids.contains(&old) && nb.page_ids != ids_before && nb.npages() == ids_before.len() as i32 - 1);
    let after = ix(&nb, open);
    check!(after + 1 == before);
    // the editor's index is what the id says, however many pages went before it
    check!(digest_open_index(&nb.page_ids, open, before as i32) == after as i32);
    check!(digest_open_index(&nb.page_ids, 4242, 99) == nb.npages() - 1 && digest_open_index(&[], 7, 3) == 0);
    check!(f.reload().page_ids == nb.page_ids && f.reload().last_page == after as i32);
}

fn a_chapter_build_leaves_a_waiting_result_alone() {
    // The Outline job's pictures wait in jobs/<nb>.digest/ for the notebook; a chapter build (an automatic one,
    // or an Ask's Digest level) works in a folder of its own and clears that one only.
    let f = fx("build-keeps", &[&chapter()]);
    check!(matches!(run_job(&f, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    let png = f.jobs().join("spain.digest/answer-1.png");
    check!(png.exists());
    check!(digest_build_upto(&f.env, &f.nb, 2, NOW) == Ok(1));
    check!(png.exists() && !f.jobs().join("spain.digest-build").exists());
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Pages { tag, .. }) if tag == "outline"));
    let mut nb = f.nb.clone();
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 5);

    let f = fx("ask-keeps", &[&chapter()]);
    check!(matches!(run_job(&f, DigestKind::Outline, 0), Some(DigestOutcome::Pages { .. })));
    let png = f.jobs().join("spain.digest/answer-1.png");
    check!(png.exists());
    let text = digest_before_ask(&f.env, &f.nb, 3, NOW);
    check!(text.as_ref().is_ok_and(|t| t.contains("1. Introduction")));
    check!(png.exists() && f.calls().len() == 1);
    check!(matches!(digest_read_result(&f.env, "spain"), Some(DigestOutcome::Pages { .. })));
}

fn renamed_digest_page_is_the_readers() {
    let f = fx("renamed", &[&chapter(), &reply_for_recap(), &reply("Another recap, in other words."), &reply("A third one.")]);
    let mut nb = f.nb.clone();
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1);
    let old = page_of_tag(&f, "recap")[0];
    // the reader names it themselves
    let mut nav = f.names();
    check!(nav_set_name(&mut nav, old, "My own summary") == 0 && nav_save("spain", &mut nav, &nb) == 0);
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 6);
    // kept (and no longer the digest's), the new recap after it
    let new = page_of_tag(&f, "recap");
    check!(nb.page_ids.contains(&old) && new.len() == 1 && new[0] != old && !f.answers().digest_pages.contains_key(&old));
    check!(nav_name(&f.names(), old) == "My own summary");
    // a recap that still has the name the digest gave it is replaced, as before
    check!(matches!(run_job(&f, DigestKind::Recap { at_page_id: 4 }, 0), Some(DigestOutcome::Pages { .. })));
    check!(apply(&f, &mut nb) == 1 && nb.npages() == 6 && !nb.page_ids.contains(&new[0]));
    // the names the digest gives
    check!(digest_given_name("outline", "Book outline") && digest_given_name("outline", "Book outline (2)") && digest_given_name("outline", ""));
    check!(!digest_given_name("outline", "Book outline of mine") && !digest_given_name("outline", "Notes") && !digest_given_name("split", "Book outline"));
    check!(digest_given_name("split", "Proposed chapters (12)") && !digest_given_name("split", "Proposed chapters ()"));
    check!(digest_given_name("recap", "Where was I? \u{b7} Dec 4") && !digest_given_name("recap", "Chapter 3 recap"));
}

fn background_runs_toast_nothing_offline() {
    let f = fx("quiet", &[]);
    let say = |kind: DigestKind, auto: bool, o: &DigestOutcome| {
        let mut r = req(kind, 2);
        r.auto = auto;
        assert_eq!(digest_write_request(&f.env, &r), 0);
        assert_eq!(digest_write_result(&f.env, "spain", o), 0);
        let m = digest_finished_message(&f.env, "spain");
        let _ = std::fs::remove_file(f.jobs().join("spain.digest.req"));
        let _ = std::fs::remove_file(f.jobs().join("spain.digest.result"));
        m
    };
    // a background build (Upto) that ends offline or with nothing to do says nothing
    check!(say(DigestKind::Upto, false, &DigestOutcome::Queued).is_empty());
    check!(say(DigestKind::Upto, false, &DigestOutcome::Done { built: 0 }).is_empty());
    check!(say(DigestKind::Upto, false, &DigestOutcome::Done { built: 2 }) == "Digest: 2 chapters added");
    // a tap on Build digest, or a recap asked for, is told
    check!(say(DigestKind::All, false, &DigestOutcome::Queued) == "Digest: no connection, will retry later");
    check!(say(DigestKind::All, false, &DigestOutcome::Done { built: 0 }) == "Digest: no new chapters to build");
    check!(say(DigestKind::Recap { at_page_id: 4 }, false, &DigestOutcome::Queued) == "Digest: no connection, will retry later");
    check!(say(DigestKind::Outline, false, &DigestOutcome::Queued) == "Digest: no connection, will retry later");
    // the automatic recap is not
    check!(say(DigestKind::Recap { at_page_id: 4 }, true, &DigestOutcome::Queued).is_empty());
}

#[test]
fn test_digest_pages() {
    run!(outline_page_is_template_role_and_named);
    run!(outline_rebuild_replaces_uninked);
    run!(recap_inserted_before_current_page);
    run!(recap_on_the_first_page_goes_first);
    run!(inked_recap_kept_new_one_added);
    run!(auto_recap_after_3_days_only);
    run!(auto_recap_skips_switched_off_book);
    run!(queued_auto_recap_stops_when_switched_off);
    run!(recap_zero_days_disables);
    run!(no_reading_pos_no_recap);
    run!(reading_position_kept_while_open_and_on_leave);
    run!(zotero_page_map_ignores_digest_pages);
    run!(digest_pages_not_planning_edges_or_ask_targets);
    run!(split_proposal_not_used_until_accepted);
    run!(split_proposal_then_accept_writes_names_only_on_unnamed);
    run!(discard_split_clears);
    run!(settled_proposal_page_is_retired);
    run!(page_kind_replaces_pending_upto);
    run!(waiting_pages_survive_a_later_job);
    run!(pashto_title_typesets);
    run!(gemini_failures_leave_no_page);
    run!(auto_recap_cap_is_silent);
    run!(failed_apply_keeps_the_open_page_by_its_id);
    run!(a_chapter_build_leaves_a_waiting_result_alone);
    run!(renamed_digest_page_is_the_readers);
    run!(background_runs_toast_nothing_offline);
    done();
}

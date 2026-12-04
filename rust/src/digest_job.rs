//! Book digest: the background job that builds one chapter entry per Gemini call. // fork: Digest
//!
//! The UI writes `<ai_dir>/jobs/<nb>.digest.req` and queues a `BgKind::Digest` job; the forked child loads the
//! notebook itself, plans the chapters from links, names, the source PDF's outline or fixed chunks, renders each
//! document page paper-only at medium media resolution, asks Gemini for a JSON digest and saves each built
//! entry at once (so a later failure keeps earlier chapters). Its outcome goes to `<nb>.digest.result`, which
//! `digest_job_finished` turns into a toast on the UI thread. A call that cannot reach Gemini leaves the
//! request for `digest_retry_queued`; every call's tokens go in the same `usage.tsv` the Ask ledger uses.
//! Design: docs/superpowers/specs/2026-12-04-grimoire-book-digest-design.md, sections 3, 4 and 6.

use crate::ai_answers::{answers_load, encode_png_gray};
use crate::ai_context::{
    document_pages, file_sha256_hex, nb_dir_of, price_of, read_zotero_meta, render_paper_grey, resize_gray,
    source_pdf_of, source_record, today_utc, zotero_pdf,
};
use crate::ai_gemini::{gemini_generate, gemini_retryable, AiNet, GeminiRequest, MediaRes, Part};
use crate::ai_job::{
    cap_allows, curl_from_env, docs_dir, ledger_append, month_rows, read_key, run_cost, AiEnv,
};
use crate::ai_presets::ai_load_or_init;
use crate::digest::{digest_load, digest_save, Digest, DigestEntry};
use crate::digest_plan::{index_of_pdf_page, is_book, pdf_page_of, plan_chapters, user_names, Chapter, PlanInput};
use crate::net_curl::scrub;
use crate::prelude::*;
use crate::send_record::send_utc_iso;
use std::path::{Path, PathBuf};

const REQ_MAX: usize = 1 << 16;
const RESULT_MAX: usize = 1 << 20;
const DETAIL_MAX: usize = 200;
/// Document pages go at this width, keeping their aspect ratio (Gemini's recommended read size).
const DIGEST_WIDTH: i32 = 1240;
/// Output tokens a chapter digest may take; thinking is charged against the same limit.
const DIGEST_OUT_TOKENS: u32 = 2048;
/// Input and output tokens a chapter call is estimated at before it is allowed against the cap.
const EST_IN_PER_PAGE: f64 = 560.0;
const EST_OUT: f64 = 600.0;

/// The schema a chapter digest answers with: one object, four string fields, all required.
const DIGEST_SCHEMA: &str = "{\"type\":\"object\",\"properties\":{\"title\":{\"type\":\"string\"},\
 \"summary\":{\"type\":\"string\"},\"terms\":{\"type\":\"string\"},\"argument\":{\"type\":\"string\"}},\
 \"required\":[\"title\",\"summary\",\"terms\",\"argument\"],\"additionalProperties\":false}";

/// What one digest job asks for. Upto builds chapters ending at or before `upto_pdf_page`; All builds every
/// chapter; the other kinds are reserved for the recap, outline and split work of a later task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestRequest {
    /// The notebook whose book is digested.
    pub nb_id: String,
    /// Which part of the book to build.
    pub kind: DigestKind,
    /// Inclusive 1-based PDF page a Upto run builds through.
    pub upto_pdf_page: u32,
}

/// The kinds of digest job. Only Upto and All are built in this task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestKind {
    /// Build chapters that end before the reader has reached.
    Upto,
    /// Build every chapter of the book.
    All,
    /// Make a "Where was I?" page at this notebook page id (later task).
    Recap { at_page_id: u32 },
    /// Typeset a chapter outline page (later task).
    Outline,
    /// Ask Gemini for chapter starts (later task).
    Split,
    /// Write an accepted split as page names (later task).
    AcceptSplit,
    /// Drop a split proposal (later task).
    DiscardSplit,
}

impl DigestKind {
    fn as_str(self) -> &'static str {
        match self {
            DigestKind::Upto => "upto",
            DigestKind::All => "all",
            DigestKind::Recap { .. } => "recap",
            DigestKind::Outline => "outline",
            DigestKind::Split => "split",
            DigestKind::AcceptSplit => "accept-split",
            DigestKind::DiscardSplit => "discard-split",
        }
    }

    fn from_str(s: &str, recap_at: u32) -> Option<Self> {
        Some(match s {
            "upto" => DigestKind::Upto,
            "all" => DigestKind::All,
            "recap" => DigestKind::Recap { at_page_id: recap_at },
            "outline" => DigestKind::Outline,
            "split" => DigestKind::Split,
            "accept-split" => DigestKind::AcceptSplit,
            "discard-split" => DigestKind::DiscardSplit,
            _ => return None,
        })
    }
}

/// The outcome of a finished digest job, left in `jobs/<nb>.digest.result`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DigestOutcome {
    /// `(built)`: chapters newly added to the shared digest file.
    Done { built: u32 },
    /// Gemini could not be reached: the request is kept for a later retry.
    Queued,
    /// A short English key, optionally followed by `: <detail>`.
    Failed(String),
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() < STORE_ID_LEN
        && !id.starts_with('.')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

fn one_line(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).collect()
}

fn cut_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn request_path(env: &AiEnv, nb_id: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(format!("{nb_id}.digest.req"))
}

fn result_path(env: &AiEnv, nb_id: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(format!("{nb_id}.digest.result"))
}

fn work_dir(env: &AiEnv, nb_id: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(format!("{nb_id}.digest"))
}

fn kv(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_string(), v.into())
}

fn write_kv(path: &Path, kv: &[(String, String)]) -> i32 {
    let mut text = String::new();
    for (k, v) in kv {
        text.push_str(k);
        text.push_str(" = ");
        text.push_str(&one_line(v));
        text.push('\n');
    }
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return -1;
        }
    }
    crate::util::write_file_atomic(&path.to_string_lossy(), text.as_bytes())
}

fn read_kv(path: &Path, max: usize) -> Option<Vec<(String, String)>> {
    let bytes = crate::util::read_file_max(&path.to_string_lossy(), max)?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect())
}

fn kv_get<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

// ---- the request and the result ----

/// Writes `jobs/<nb>.digest.req`. 0 on success; the file is small key=value text.
pub fn digest_write_request(env: &AiEnv, r: &DigestRequest) -> i32 {
    if !id_ok(&r.nb_id) {
        return -1;
    }
    let mut lines = vec![kv("nb", r.nb_id.clone()), kv("kind", r.kind.as_str()), kv("upto", r.upto_pdf_page.to_string())];
    if let DigestKind::Recap { at_page_id } = r.kind {
        lines.push(kv("recap", at_page_id.to_string()));
    }
    write_kv(&request_path(env, &r.nb_id), &lines)
}

/// Reads `jobs/<nb>.digest.req`. None when it is missing or damaged.
pub fn digest_read_request(env: &AiEnv, nb_id: &str) -> Option<DigestRequest> {
    if !id_ok(nb_id) {
        return None;
    }
    let kv = read_kv(&request_path(env, nb_id), REQ_MAX)?;
    let upto_pdf_page = kv_get(&kv, "upto")?.parse().ok()?;
    Some(DigestRequest {
        nb_id: nb_id.to_string(),
        kind: DigestKind::from_str(kv_get(&kv, "kind")?, kv_get(&kv, "recap").and_then(|v| v.parse().ok()).unwrap_or(0))?,
        upto_pdf_page,
    })
}

/// Writes `jobs/<nb>.digest.result`. 0 on success.
pub fn digest_write_result(env: &AiEnv, nb_id: &str, o: &DigestOutcome) -> i32 {
    if !id_ok(nb_id) {
        return -1;
    }
    let lines = match o {
        DigestOutcome::Done { built } => vec![kv("status", "done"), kv("built", built.to_string())],
        DigestOutcome::Queued => vec![kv("status", "queued")],
        DigestOutcome::Failed(m) => vec![kv("status", "failed"), kv("message", m.clone())],
    };
    write_kv(&result_path(env, nb_id), &lines)
}

/// Reads the outcome of the last run of `nb_id`, left in place for the UI. None when there is none.
pub fn digest_read_result(env: &AiEnv, nb_id: &str) -> Option<DigestOutcome> {
    if !id_ok(nb_id) {
        return None;
    }
    let kv = read_kv(&result_path(env, nb_id), RESULT_MAX)?;
    Some(match kv_get(&kv, "status")? {
        "done" => DigestOutcome::Done { built: kv_get(&kv, "built").and_then(|v| v.parse().ok()).unwrap_or(0) },
        "queued" => DigestOutcome::Queued,
        "failed" => DigestOutcome::Failed(kv_get(&kv, "message").unwrap_or("setup: unreadable result").to_string()),
        _ => return None,
    })
}

/// Writes the request and queues the job (`BgKind::Digest`). A job already pending for this notebook is
/// refused, except one of the same kind, whose request is merged by keeping the larger page limit. A stale
/// result goes first. Upto runs in the background; All reports through `poll_jobs`.
pub fn digest_queue(env: &AiEnv, r: &DigestRequest) -> bool {
    if !id_ok(&r.nb_id) {
        return false;
    }
    let queue = |req: &DigestRequest| {
        bg_queue(BgKind::Digest, Some(&req.nb_id), Some(&env.ai_dir.to_string_lossy()), 0.0, matches!(req.kind, DigestKind::All));
    };
    if bg_pending(BgKind::Digest, &r.nb_id) {
        let Some(old) = digest_read_request(env, &r.nb_id) else { return false };
        if old.kind != r.kind {
            return false;
        }
        let merged = DigestRequest { upto_pdf_page: old.upto_pdf_page.max(r.upto_pdf_page), ..old };
        if digest_write_request(env, &merged) != 0 {
            return false;
        }
        queue(&merged);
        return true;
    }
    // (a finished result nobody has toasted yet is stale: the digest itself is in the store, nothing is lost)
    let _ = std::fs::remove_file(result_path(env, &r.nb_id));
    if digest_write_request(env, r) != 0 {
        qlog!("digest: cannot write the request for %s", r.nb_id.as_str());
        return false;
    }
    queue(r);
    true
}

/// Queues again every digest request whose last result was Queued, when no job for it is pending. Called
/// when the Wi-Fi returns or the app starts (next to Ask's `ai_retry_queued`).
pub fn digest_retry_queued(env: &AiEnv) {
    let Ok(rd) = std::fs::read_dir(env.ai_dir.join("jobs")) else { return };
    let mut ids: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".digest.req")).map(|s| s.to_string()))
        .filter(|id| id_ok(id))
        .collect();
    ids.sort();
    for id in ids {
        if bg_pending(BgKind::Digest, &id) {
            continue;
        }
        if !matches!(digest_read_result(env, &id), Some(DigestOutcome::Queued)) {
            continue;
        }
        qlog!("digest: queueing %s again", id.as_str());
        let notify = digest_read_request(env, &id).is_some_and(|r| matches!(r.kind, DigestKind::All));
        // (the old result stays until this run replaces it: a run that dies is retried again)
        bg_queue(BgKind::Digest, Some(&id), Some(&env.ai_dir.to_string_lossy()), 0.0, notify);
    }
}

// ---- the shared key ----

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The digest file key of `nb`: the whole-PDF SHA-256 in `source.ini`, else the hash of Zotero's
/// `pdf_local_path` (cached in `sources/<nb>.sha`), else `nb-<id>`. Runs in the child: hashing a PDF reads
/// the whole file.
pub fn digest_key(nb: &NotebookInfo, env: &AiEnv) -> String {
    if let Some(hex) = nb_dir_of(nb).and_then(|d| source_record(&d)).map(|r| r.sha256).filter(|h| is_hex64(h)) {
        return hex;
    }
    let cache = env.ai_dir.join("sources").join(format!("{}.sha", nb.id.as_str()));
    if let Some(pdf) = zotero_pdf(nb) {
        if let Some(hex) = file_sha256_hex(&pdf).filter(|h| is_hex64(h)) {
            if let Some(dir) = cache.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&cache, hex.as_bytes());
            return hex;
        }
    }
    let cached = crate::util::read_file_max(&cache.to_string_lossy(), 256).map(|b| String::from_utf8_lossy(&b).trim().to_string()).filter(|s| is_hex64(s));
    cached.unwrap_or_else(|| format!("nb-{}", nb.id.as_str()))
}

// ---- the PDF outline ----

/// The outline of `pdf` as (1-based PDF page, title), from the same sandboxed `pdfwork` LINKS walk the PDF
/// import uses: the worker's O records already keep the first outline item that points at each page, at any
/// depth. None when the file cannot be opened or the walk fails; the plan then falls back to names/chunks.
fn read_outline(pdf: &Path) -> Option<Vec<(u32, String)>> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(pdf).ok()?;
    let len = std::fs::metadata(pdf).ok()?.len();
    if len == 0 {
        return None;
    }
    let limits = crate::sandbox::Limits {
        as_bytes: crate::sandbox::worker_as_bytes(len, false),
        cpu_secs: 60,
        mapped: false,
        file_len: len,
    };
    let mut s = crate::pdfwork::Session::start(file.as_raw_fd(), len, &limits).ok()?;
    let pages = match s.probe() {
        Ok(n) => n,
        Err(_) => {
            s.end();
            return None;
        }
    };
    if pages == 0 {
        s.end();
        return None;
    }
    let (mut w, mut h) = (0, 0);
    store_page_size(&mut w, &mut h);
    let (w, h) = (if w > 0 { w } else { 600 }, if h > 0 { h } else { 800 });
    let got = s.links(w, h);
    s.end();
    got.ok().map(|c| c.names.into_iter().filter_map(|(p, v)| String::from_utf8(v).ok().map(|t| (p, t))).collect())
}

// ---- pictures ----

/// `px` (`w` x `h`) made at most `DIGEST_WIDTH` px wide, keeping its aspect ratio.
fn fit_width(px: &[u8], w: i32, h: i32) -> (Vec<u8>, i32, i32) {
    if w <= DIGEST_WIDTH || px.len() != (w as usize) * (h as usize) {
        return (px.to_vec(), w, h);
    }
    let dh = ((h as i64 * DIGEST_WIDTH as i64 + w as i64 / 2) / w as i64).max(1) as i32;
    (resize_gray(px, w, h, DIGEST_WIDTH, dh), DIGEST_WIDTH, dh)
}

/// The reader's handwriting inside a contents-page link area, rendered WITH ink (unlike the paper-only
/// chapter pictures) and cropped to the area, as a PNG under the work dir. The area's rectangle is in page
/// pixels; the canvas the editor draws has the page's own size.
fn title_crop(nb: &NotebookInfo, index: i32, area: crate::util::Rect, work: &Path, k: usize) -> Option<PathBuf> {
    let mut page: Option<Box<Page>> = None;
    if store_read_page(nb, index, &mut page) != 0 {
        return None;
    }
    let page = page?;
    let (w, h) = (page.w, page.h);
    if w < 1 || h < 1 || area.w < 1 || area.h < 1 {
        return None;
    }
    let mut c = Canvas::default();
    if canvas_init(&mut c, w, h) != 0 {
        return None;
    }
    page_render_layers(&mut c, &page, Rect { x: 0, y: 0, w, h }, store_dpi(), PAGE_LAYER_ALL);
    let x0 = ((area.x as i64).max(0) * c.w as i64 / w as i64).min(c.w.saturating_sub(1) as i64) as usize;
    let y0 = ((area.y as i64).max(0) * c.h as i64 / h as i64).min(c.h.saturating_sub(1) as i64) as usize;
    let x1 = (((area.x + area.w) as i64).max(x0 as i64) * c.w as i64 / w as i64).clamp(x0 as i64 + 1, c.w as i64) as usize;
    let y1 = (((area.y + area.h) as i64).max(y0 as i64) * c.h as i64 / h as i64).clamp(y0 as i64 + 1, c.h as i64) as usize;
    let (cw, chh) = (x1 - x0, y1 - y0);
    let mut px = Vec::with_capacity(cw * chh);
    for y in y0..y1 {
        let at = y * c.w as usize + x0;
        px.extend_from_slice(&c.px[at..at + cw]);
    }
    let png = encode_png_gray(&px, cw as i32, chh as i32);
    if png.is_empty() {
        return None;
    }
    let path = work.join(format!("ch{k}-title.png"));
    std::fs::write(&path, &png).ok()?;
    Some(path)
}

/// The fresh work folder of one run, emptied however it ends (the digest entries are already in the store).
struct Work {
    dir: PathBuf,
}

impl Work {
    fn fresh(&self) -> Result<(), String> {
        let _ = std::fs::remove_dir_all(&self.dir);
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("setup: cannot make the work folder: {e}"))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// ---- the answer ----

struct DigestAnswer {
    title: String,
    summary: String,
    terms: String,
    argument: String,
}

/// Reads the model's `{"title","summary","terms","argument"}`; anything that is not a whole answer of that
/// shape is an error, never half of one.
fn parse_answer(text: &str) -> Option<DigestAnswer> {
    let b = text.as_bytes();
    let mut toks = vec![crate::json_min::JsonTok::default(); 8192];
    if crate::json_min::json_parse(b, &mut toks) <= 0 || toks[0].type_ != crate::json_min::JsonType::Object {
        return None;
    }
    let string = |key: &str| {
        let t = crate::json_min::json_get(b, &toks, 0, key);
        if t < 0 {
            return None;
        }
        let mut out = Vec::new();
        crate::json_min::json_string(b, &toks[t as usize], &mut out, b.len() + 1).then(|| String::from_utf8_lossy(&out).into_owned())
    };
    Some(DigestAnswer { title: string("title")?, summary: string("summary")?, terms: string("terms")?, argument: string("argument")? })
}

/// Titles and one-line summaries of the chapters built before `ch`, as the text part of its request.
fn previous_text(d: &Digest, ch: &Chapter) -> String {
    let prior: Vec<&DigestEntry> = d.entries.iter().filter(|e| e.last < ch.first).take(120).collect();
    if prior.is_empty() {
        return String::new();
    }
    let mut out = String::from("What came before, chapter digests:\n");
    for (i, e) in prior.iter().enumerate() {
        out.push_str(&format!("{}. {} \u{2014} {}\n", i + 1, one_line(&e.title), one_line(&e.summary)));
    }
    out
}

struct BookPlan {
    chapters: Vec<Chapter>,
    doc_pages: Vec<bool>,
}

/// The chapter plan of a notebook, from links, the reader's own names, the found PDF's outline or fixed
/// chunks, in that priority order.
fn plan_for(env: &AiEnv, nb: &NotebookInfo, digest: &Digest, settings: &crate::ai_presets::AiSettings) -> BookPlan {
    let docs = document_pages(nb);
    let doc_pages: Vec<bool> = nb.page_ids.iter().map(|&pid| docs.contains(&pid)).collect();
    let answers = answers_load(&env.ai_dir, nb.id.as_str());
    let skip_pages: Vec<bool> = nb.page_ids.iter().map(|&pid| answers.answer_pages.contains_key(&pid)).collect();
    let mut nav = Nav::default();
    nav_init(&mut nav);
    let _ = nav_load(nb.id.as_str(), &mut nav);
    let names: Vec<(u32, String)> = nav.names.iter().map(|n| (n.pid, n.text.as_str().to_string())).filter(|(_, n)| !n.trim().is_empty()).collect();
    let pdf_page_of_pid = |pid: u32| nb.page_ids.iter().position(|&p| p == pid).and_then(|at| crate::digest_plan::pdf_page_of(&doc_pages, at));
    // The same outline filters import-written names out and gives the plan its third source.
    let pdf_cache = env.ai_dir.join("sources").join(format!("{}.path", nb.id.as_str()));
    let outline = source_pdf_of(nb, &docs_dir(), Some(&pdf_cache)).as_deref().and_then(read_outline);
    let names = user_names(&names, &pdf_page_of_pid, outline.as_deref());
    let input = PlanInput {
        page_ids: &nb.page_ids,
        doc_pages: &doc_pages,
        skip_pages: &skip_pages,
        names: &names,
        links: &nav.links,
        outline: outline.as_deref(),
        split: &digest.split,
        chunk: settings.digest_chunk,
    };
    BookPlan { chapters: plan_chapters(&input), doc_pages }
}

// ---- the chapter plan file (what the UI thread reads) ----

/// The most chapter lines one plan file may hold.
const PLAN_CHAPTERS_MAX: usize = 4096;
const PLAN_MAX: usize = 1 << 20;
const PLAN_TITLE_MAX: usize = 120;

/// What the child learned of a book's chapters, for the UI thread: `<ai_dir>/digests/plans/<nb>.ini`. The PDF
/// outline can only be read in the background, so the UI never plans chapters itself; it reads this small file
/// instead. `chapters` are (first PDF page, last PDF page, built, title); empty when the notebook is no book.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChapterPlanFile {
    /// The digest file key the built flags come from.
    pub key: String,
    /// The notebook has at least `digest_min_pages` document pages.
    pub book: bool,
    /// How many document pages the notebook had when the plan was made.
    pub doc_pages: u32,
    pub chapters: Vec<(u32, u32, bool, String)>,
}

fn plan_file_path(ai_dir: &Path, nb_id: &str) -> Option<PathBuf> {
    id_ok(nb_id).then(|| ai_dir.join("digests").join("plans").join(format!("{nb_id}.ini")))
}

/// Reads the plan file of `nb_id`. None when it is missing, too big or has no `key`.
pub fn plan_file_load(ai_dir: &Path, nb_id: &str) -> Option<ChapterPlanFile> {
    let bytes = crate::util::read_file_max(&plan_file_path(ai_dir, nb_id)?.to_string_lossy(), PLAN_MAX)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut out = ChapterPlanFile::default();
    let mut has_key = false;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "key" => {
                out.key = v.to_string();
                has_key = true;
            }
            "book" => out.book = v == "1",
            "doc_pages" => out.doc_pages = v.parse().unwrap_or(0),
            "chapter" if out.chapters.len() < PLAN_CHAPTERS_MAX => {
                let mut it = v.splitn(3, ' ');
                let range = it.next().and_then(|r| r.split_once('-'));
                let (Some((a, b)), Some(flag)) = (range, it.next()) else { continue };
                if let (Ok(first), Ok(last)) = (a.parse::<u32>(), b.parse::<u32>()) {
                    out.chapters.push((first, last, flag == "1", it.next().unwrap_or("").trim().to_string()));
                }
            }
            _ => {}
        }
    }
    has_key.then_some(out)
}

/// Writes the plan file atomically (titles made one line and cut), making `digests/plans/` if needed.
pub fn plan_file_save(ai_dir: &Path, nb_id: &str, p: &ChapterPlanFile) -> Result<(), String> {
    let path = plan_file_path(ai_dir, nb_id).ok_or_else(|| "bad notebook id".to_string())?;
    let mut text = format!("; Grimoire book digest: chapter plan\nkey = {}\nbook = {}\ndoc_pages = {}\n", one_line(&p.key), u8::from(p.book), p.doc_pages);
    for (first, last, built, title) in p.chapters.iter().take(PLAN_CHAPTERS_MAX) {
        text.push_str(&format!("chapter = {first}-{last} {} {}\n", u8::from(*built), cut_chars(one_line(title).trim(), PLAN_TITLE_MAX)));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not make the plan folder: {e}"))?;
    }
    if crate::util::write_file_atomic(&path.to_string_lossy(), text.as_bytes()) != 0 {
        return Err("could not write the plan file".to_string());
    }
    Ok(())
}

fn plan_file_of(key: &str, plan: &BookPlan, digest: &Digest, settings: &crate::ai_presets::AiSettings) -> ChapterPlanFile {
    let book = is_book(&plan.doc_pages, settings.digest_min_pages);
    ChapterPlanFile {
        key: key.to_string(),
        book,
        doc_pages: plan.doc_pages.iter().filter(|&&d| d).count() as u32,
        chapters: if book { plan.chapters.iter().map(|c| (c.first, c.last, digest.entry(c.first, c.last).is_some(), c.title.clone())).collect() } else { Vec::new() },
    }
}

fn write_plan_file(env: &AiEnv, nb_id: &str, key: &str, plan: &BookPlan, digest: &Digest, settings: &crate::ai_presets::AiSettings) {
    if let Err(e) = plan_file_save(&env.ai_dir, nb_id, &plan_file_of(key, plan, digest, settings)) {
        qlog!("digest: %s: plan file: %s", nb_id, e.as_str());
    }
}

/// The index of the chapter (as (first, last) ranges) that holds PDF page `p`, else the last one that starts
/// before it. None before the first chapter.
fn chapter_holding(ranges: &[(u32, u32)], p: u32) -> Option<usize> {
    ranges.iter().position(|&(a, b)| a <= p && p <= b).or_else(|| ranges.iter().rposition(|&(a, _)| a <= p))
}

/// The PDF page the notebook page `index` is in: its own when it is a document page, else the one before.
fn pdf_page_at(docs: &[bool], index: usize) -> Option<u32> {
    let upto = index.min(docs.len().checked_sub(1)?);
    let at = docs[..=upto].iter().rposition(|&d| d)?;
    pdf_page_of(docs, at)
}

// ---- building ----

/// Builds the missing chapters of `nb` that end at or before `upto_pdf_page` (All passes `u32::MAX`), one
/// Gemini call each, saving each entry at once. Returns how many chapters were built, or an error key:
/// `cap`, `offline`, or a `setup:`/`gemini:` detail. Runs in the child; nothing here touches the UI. With 0
/// it only plans: no Gemini call, only the plan file is written. Every run leaves the plan file behind.
pub fn digest_build_upto(env: &AiEnv, nb: &NotebookInfo, upto_pdf_page: u32, now: i64) -> Result<u32, String> {
    if upto_pdf_page > 0 && env.curl.is_empty() {
        return Err("setup: GRIMOIRE_AI_CURL not set".to_string());
    }
    let key = digest_key(nb, env);
    let (_, settings, _) = ai_load_or_init(&env.ai_dir);
    let mut digest = digest_load(&env.ai_dir, &key);
    let plan = plan_for(env, nb, &digest, &settings);
    build_with_plan(env, nb, &key, &settings, &mut digest, &plan, upto_pdf_page, now)
}

fn build_with_plan(env: &AiEnv, nb: &NotebookInfo, key: &str, settings: &crate::ai_presets::AiSettings, digest: &mut Digest, plan: &BookPlan, upto_pdf_page: u32, now: i64) -> Result<u32, String> {
    if upto_pdf_page > 0 && env.curl.is_empty() {
        return Err("setup: GRIMOIRE_AI_CURL not set".to_string());
    }
    if upto_pdf_page == 0 || !is_book(&plan.doc_pages, settings.digest_min_pages) {
        write_plan_file(env, nb.id.as_str(), key, plan, digest, settings);
        return Ok(0);
    }
    if digest.pdf.is_empty() {
        if let Some(rec) = nb_dir_of(nb).and_then(|d| source_record(&d)) {
            digest.pdf = format!("sha256:{}:{}", rec.sha256, rec.size);
        }
    }
    if digest.pages == 0 {
        digest.pages = plan.doc_pages.iter().filter(|&&d| d).count() as u32;
    }
    // (the plan is there even when the first call never comes back)
    write_plan_file(env, nb.id.as_str(), key, plan, digest, settings);
    let res = build_chapters(env, nb, settings, digest, plan, upto_pdf_page, now);
    write_plan_file(env, nb.id.as_str(), key, plan, digest, settings);
    res
}

fn build_chapters(env: &AiEnv, nb: &NotebookInfo, settings: &crate::ai_presets::AiSettings, digest: &mut Digest, plan: &BookPlan, upto_pdf_page: u32, now: i64) -> Result<u32, String> {
    let BookPlan { chapters, doc_pages } = plan;
    let work = Work { dir: work_dir(env, nb.id.as_str()) };
    work.fresh()?;
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let mut built = 0u32;
    for (ci, ch) in chapters.iter().enumerate() {
        if ch.last > upto_pdf_page || digest.entry(ch.first, ch.last).is_some() {
            continue;
        }
        let mut pages = Vec::new();
        for p in ch.first..=ch.last {
            if let Some(at) = index_of_pdf_page(doc_pages, p) {
                pages.push(at);
            }
        }
        if pages.is_empty() {
            continue;
        }
        let price = price_of(settings, &settings.digest_model);
        let est = (pages.len() as f64 * EST_IN_PER_PAGE) * price.input_per_m / 1e6 + EST_OUT * price.output_per_m / 1e6;
        if !cap_allows(env, settings, est, now) {
            return Err("cap".to_string());
        }
        let mut text = format!("Today's date is {}.\n", today_utc(now));
        let title = nb_dir_of(nb).and_then(|d| read_zotero_meta(&d)).and_then(|m| if m.title.is_empty() { None } else { Some(m.title) }).unwrap_or_else(|| nb.name.as_str().to_string());
        text.push_str(&format!("Book: \"{}\".\n", one_line(&title)));
        text.push_str(&format!("Chapter: \"{}\" (PDF pages {}-{}, from {}).\n", one_line(&ch.title), ch.first, ch.last, ch.source.as_str()));
        text.push_str(&format!("The images are the book's pages {} to {}, paper only, in order.\n", ch.first, ch.last));
        text.push_str(&previous_text(digest, ch));
        text.push_str("Answer as a JSON object with the fields title, summary, terms and argument. Nothing else.\n");
        let mut parts = vec![Part::Text(text)];
        for (k, &at) in pages.iter().enumerate() {
            let (px, w, h) = render_paper_grey(nb, at as i32, dpi)?;
            let (small, sw, sh) = fit_width(&px, w, h);
            let png = encode_png_gray(&small, sw, sh);
            if png.is_empty() {
                return Err("setup: cannot encode a page picture".to_string());
            }
            let path = work.dir.join(format!("ch{}-p{}.png", ci + 1, k + 1));
            std::fs::write(&path, &png).map_err(|e| format!("setup: cannot write a page picture: {e}"))?;
            parts.push(Part::PngAt(path, MediaRes::Medium));
        }
        if let Some((pid, area)) = ch.title_ink {
            if let Some(at) = nb.page_ids.iter().position(|&p| p == pid) {
                if let Some(path) = title_crop(nb, at as i32, area, &work.dir, ci + 1) {
                    parts.push(Part::Text("The reader's handwritten title for this chapter:".to_string()));
                    parts.push(Part::PngAt(path, MediaRes::Low));
                }
            }
        }
        let model = settings.digest_model.clone();
        let greq = GeminiRequest {
            model: model.clone(),
            system: String::new(),
            parts,
            web_search: false,
            json_schema: Some(DIGEST_SCHEMA.to_string()),
            thinking: Some("minimal".to_string()),
            max_output_tokens: DIGEST_OUT_TOKENS,
        };
        let api_key = read_key(&env.ai_dir).unwrap_or_default();
        let net = AiNet { curl: env.curl.clone(), key: api_key.clone(), work_dir: work.dir.clone() };
        let answer = match gemini_generate(&net, &greq) {
            Ok(a) => a,
            Err(e) if gemini_retryable(&e) => return Err("offline".to_string()),
            Err(e) => return Err(format!("gemini: {}", cut_chars(&scrub(&format!("{e:?}"), &api_key), DETAIL_MAX))),
        };
        let searches = answer.queries.len() as u64;
        let month_searches: u64 = month_rows(env, now).iter().map(|r| r.0).sum();
        let cost = run_cost(&model, &answer.usage, searches, month_searches, settings);
        ledger_append(env, now, "digest", &model, &answer.usage, searches, cost);
        match parse_answer(&answer.text) {
            Some(a) => {
                let title = if a.title.trim().is_empty() { ch.title.clone() } else { a.title.trim().to_string() };
                digest.put(DigestEntry {
                    first: ch.first,
                    last: ch.last,
                    title,
                    source: ch.source.as_str().to_string(),
                    model: model.clone(),
                    built: send_utc_iso(now),
                    summary: one_line(a.summary.trim()),
                    terms: one_line(a.terms.trim()),
                    argument: one_line(a.argument.trim()),
                });
                if let Err(e) = digest_save(&env.ai_dir, digest) {
                    return Err(format!("setup: {e}"));
                }
                built += 1;
            }
            None => qlog!("digest: %s: bad answer for pages %d-%d; left unbuilt", nb.id.as_str(), ch.first as i32, ch.last as i32),
        }
    }
    Ok(built)
}

/// The longest "what came before" text an Ask takes along (characters).
const BEFORE_MAX: usize = 6000;

/// The digest text for an Ask at a page of the chapter starting at PDF page `cur_first`: one paragraph per
/// built chapter that ends before it, oldest first, and the oldest dropped first when it passes `BEFORE_MAX`.
/// Empty when no earlier chapter has an entry.
pub fn digest_before_text(chapters: &[Chapter], d: &Digest, cur_first: u32) -> String {
    let mut lines: Vec<String> = chapters
        .iter()
        .filter(|c| c.last < cur_first)
        .filter_map(|c| d.entry(c.first, c.last).map(|e| (c, e)))
        .map(|(c, e)| format!("{} (pp. {}\u{2013}{}): {} Key terms: {}. Argument: {}", one_line(&e.title), c.first, c.last, one_line(&e.summary), one_line(&e.terms), one_line(&e.argument)))
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let head = "What came before (chapter digests of this book):\n";
    let total = |l: &[String]| head.chars().count() + l.iter().map(|s| s.chars().count() + 1).sum::<usize>();
    while lines.len() > 1 && total(&lines) > BEFORE_MAX {
        lines.remove(0);
    }
    if let Some(only) = lines.first_mut() {
        if total(std::slice::from_ref(only)) > BEFORE_MAX {
            *only = cut_chars(only, BEFORE_MAX.saturating_sub(head.chars().count() + 1));
        }
    }
    format!("{head}{}\n", lines.join("\n"))
}

/// In the Ask child, for the Digest context level: builds the missing chapters that end before the one the
/// asked page (index `at`) is in, then returns the text for the request ("What came before ..."), empty when
/// the notebook is no book or nothing came before. `Err("offline")` and `Err("cap")` stop the Ask (queued,
/// or failed as for any cap); any other failure of the digest is logged and the Ask goes on with the entries
/// there are.
pub fn digest_before_ask(env: &AiEnv, nb: &NotebookInfo, at: i32, now: i64) -> Result<String, String> {
    let key = digest_key(nb, env);
    let (_, settings, _) = ai_load_or_init(&env.ai_dir);
    let mut digest = digest_load(&env.ai_dir, &key);
    let plan = plan_for(env, nb, &digest, &settings);
    if !is_book(&plan.doc_pages, settings.digest_min_pages) {
        return Ok(String::new());
    }
    let ranges: Vec<(u32, u32)> = plan.chapters.iter().map(|c| (c.first, c.last)).collect();
    let Some(cur) = pdf_page_at(&plan.doc_pages, at.max(0) as usize).and_then(|p| chapter_holding(&ranges, p)) else { return Ok(String::new()) };
    let cur_first = plan.chapters[cur].first;
    let target = cur_first.saturating_sub(1);
    if target == 0 {
        return Ok(String::new());
    }
    match build_with_plan(env, nb, &key, &settings, &mut digest, &plan, target, now) {
        Ok(_) => {}
        Err(e) if e == "offline" || e == "cap" => return Err(e),
        Err(e) => qlog!("digest: %s: the Ask goes on without the missing chapters: %s", nb.id.as_str(), e.as_str()),
    }
    Ok(digest_before_text(&plan.chapters, &digest, cur_first))
}

// ---- the run and its result ----

fn digest_run(env: &AiEnv, id: &str, now: i64) -> DigestOutcome {
    if !id_ok(id) {
        return DigestOutcome::Failed("setup: bad notebook id".to_string());
    }
    let Some(req) = digest_read_request(env, id) else { return DigestOutcome::Failed("setup: no request".to_string()) };
    let mut nb = Box::<NotebookInfo>::default();
    if store_load_info(id, &mut nb) != 0 {
        return DigestOutcome::Failed("setup: cannot open the notebook".to_string());
    }
    let upto = match req.kind {
        DigestKind::Upto => req.upto_pdf_page,
        DigestKind::All => u32::MAX,
        _ => return DigestOutcome::Failed("unsupported".to_string()),
    };
    let key = read_key(&env.ai_dir).unwrap_or_default();
    match digest_build_upto(env, &nb, upto, now) {
        Ok(built) => DigestOutcome::Done { built },
        Err(e) if e == "offline" => DigestOutcome::Queued,
        Err(e) => DigestOutcome::Failed(cut_chars(&scrub(&e, &key), DETAIL_MAX + 16)),
    }
}

/// The bgjob entry (run_job in the forked child): 0 done, 1 queued or failed, as for Ask.
pub fn digest_job_run(id: &str, ai_dir: &str) -> i32 {
    let env = AiEnv { ai_dir: PathBuf::from(ai_dir), curl: curl_from_env() };
    let outcome = digest_run(&env, id, wall_time());
    let ok = matches!(outcome, DigestOutcome::Done { .. });
    if digest_write_result(&env, id, &outcome) != 0 {
        qlog!("digest: cannot write the result for %s", id);
        return 1;
    }
    match &outcome {
        DigestOutcome::Done { built } => qlog!("digest: %s done, %d chapter(s)", id, *built as i32),
        DigestOutcome::Queued => qlog!("digest: %s waits for a connection", id),
        DigestOutcome::Failed(m) => qlog!("digest: %s failed: %s", id, m.as_str()),
    }
    if ok { 0 } else { 1 }
}

/// The toast for an outcome. The strings live here so `poll_jobs` and tests see the same wording.
pub fn digest_result_message(o: &DigestOutcome) -> String {
    match o {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the book digest built chapters; %d is how many.
        DigestOutcome::Done { built } if *built > 0 => cformat!(ng_("Digest: %d chapter added", "Digest: %d chapters added", *built as i64), *built as i32),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the book already had every chapter digested.
        DigestOutcome::Done { .. } => tr("Digest: no new chapters to build").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini could not be reached; the request is kept and retried later.
        DigestOutcome::Queued => tr("Digest: no connection, will retry later").to_string(),
        DigestOutcome::Failed(m) => {
            let (key, detail) = m.split_once(':').map_or((m.as_str(), ""), |(k, d)| (k.trim(), d.trim()));
            if key == "cap" {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): this month's Gemini budget is used up, so no chapter was built.
                tr("Digest: monthly limit reached").to_string()
            } else {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): building the book digest failed; %s is a short English reason.
                cformat!(tr("Digest failed: %s"), if detail.is_empty() { key } else { detail })
            }
        }
    }
}

/// The toast for the result of `nb_id`, read on the UI thread. A done or failed result is cleared with its
/// request and work files; a queued one stays, with its request, for `digest_retry_queued`.
pub fn digest_finished_message(env: &AiEnv, nb_id: &str) -> String {
    let outcome = digest_read_result(env, nb_id);
    let msg = outcome.as_ref().map(digest_result_message).unwrap_or_else(|| {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the digest job ended without saying how; grimoire.log (a file name) has the reason.
        tr("Digest failed: see grimoire.log").to_string()
    });
    if !matches!(outcome, Some(DigestOutcome::Queued)) {
        let _ = std::fs::remove_file(result_path(env, nb_id));
        let _ = std::fs::remove_file(request_path(env, nb_id));
        let _ = std::fs::remove_dir_all(work_dir(env, nb_id));
    }
    msg
}

/// `poll_jobs`' end of a digest job: one toast, then the result files are cleared unless it is queued.
pub fn digest_job_finished(a: &mut App, nb_id: &str) {
    let env = crate::ai_job::ai_env();
    // (the job wrote a new plan file: the page-turn hook reads it again)
    digest_plan_invalidate(nb_id);
    // A background run that only planned, or found nothing to build, says nothing: the reader did not ask.
    let quiet = matches!(digest_read_request(&env, nb_id), Some(r) if r.kind == DigestKind::Upto) && digest_read_result(&env, nb_id) == Some(DigestOutcome::Done { built: 0 });
    let msg = digest_finished_message(&env, nb_id);
    if !quiet {
        app_toast(a, &msg, 6000);
    }
}

// ---- the UI thread's side: page turns and the Ask sheet's estimate ----

/// What the page-turn hook keeps of one notebook for the session. Nothing here is read from disk on a page turn
/// except after `digest_plan_invalidate`, and then it is the one small plan file.
#[derive(Default)]
struct NoteCache {
    /// The settings, availability and document pages below are loaded (once per notebook open).
    loaded: bool,
    ai_dir: PathBuf,
    settings: crate::ai_presets::AiSettings,
    available: bool,
    /// The ids of the notebook's document pages (bg/pages.ini).
    docs: std::collections::HashSet<u32>,
    /// The notebook has `digest_min_pages` document pages.
    book: bool,
    plan: Option<ChapterPlanFile>,
    plan_loaded: bool,
    /// A plan-only job was queued this session.
    planned: bool,
    /// The highest PDF page an Upto job was queued for this session.
    queued_upto: u32,
}

thread_local! {
    static NOTES: std::cell::RefCell<std::collections::HashMap<String, NoteCache>> = std::cell::RefCell::new(std::collections::HashMap::new());
    /// The notebook the hook saw last: another one means a notebook was opened, so its cache is loaded again.
    static LAST_NOTE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Forgets the plan file the hook has for `nb_id`; the next page turn reads it again. Called when a digest or an
/// Ask job of the notebook has finished (either may have written it).
pub fn digest_plan_invalidate(nb_id: &str) {
    NOTES.with(|n| {
        if let Some(e) = n.borrow_mut().get_mut(nb_id) {
            e.plan_loaded = false;
        }
    });
}

/// The notebook page `index` was turned or jumped to (or the notebook was opened there). Cheap: on the UI
/// thread only a cached chapter plan is looked at. Queues a background `Upto` run for the chapters before the
/// one the page is in when one of them is unbuilt, at most once per new target in a session; a notebook with
/// no plan file yet gets one plan-only run (`upto_pdf_page` 0) when it is a book. Does nothing unless
/// `digest_auto` is on and Ask is available (a key and a curl).
pub fn digest_note_page(nb: &NotebookInfo, index: i32) {
    let id = nb.id.as_str();
    if !id_ok(id) {
        return;
    }
    let fresh = LAST_NOTE.with(|l| {
        let mut l = l.borrow_mut();
        let same = l.as_str() == id;
        if !same {
            *l = id.to_string();
        }
        !same
    });
    let queue = NOTES.with(|n| {
        let mut notes = n.borrow_mut();
        let e = notes.entry(id.to_string()).or_default();
        if fresh {
            e.loaded = false;
            e.plan_loaded = false;
        }
        if !e.loaded {
            let env = crate::ai_job::ai_env();
            e.available = crate::ai_job::ai_available(&env);
            let (_, settings, _) = ai_load_or_init(&env.ai_dir);
            let docs = document_pages(nb);
            e.book = nb.page_ids.iter().filter(|p| docs.contains(p)).count() >= settings.digest_min_pages as usize;
            e.docs = docs;
            e.settings = settings;
            e.ai_dir = env.ai_dir;
            e.loaded = true;
        }
        if !e.settings.digest_auto || !e.available || !e.book {
            return None;
        }
        if !e.plan_loaded {
            e.plan = plan_file_load(&e.ai_dir, id);
            e.plan_loaded = true;
        }
        let Some(plan) = e.plan.as_ref() else {
            if e.planned {
                return None;
            }
            e.planned = true;
            return Some(0);
        };
        if !plan.book {
            return None;
        }
        let flags: Vec<bool> = nb.page_ids.iter().map(|p| e.docs.contains(p)).collect();
        let page = pdf_page_at(&flags, index.max(0) as usize)?;
        let ranges: Vec<(u32, u32)> = plan.chapters.iter().map(|c| (c.0, c.1)).collect();
        let cur = chapter_holding(&ranges, page)?;
        let target = plan.chapters[cur].0.saturating_sub(1);
        if target == 0 || target <= e.queued_upto || !plan.chapters.iter().any(|c| c.1 <= target && !c.2) {
            return None;
        }
        e.queued_upto = target;
        Some(target)
    });
    if let Some(upto) = queue {
        let env = crate::ai_job::ai_env();
        digest_queue(&env, &DigestRequest { nb_id: id.to_string(), kind: DigestKind::Upto, upto_pdf_page: upto });
    }
}

/// Forgets everything the page-turn hook knows (what a new session starts with): tests, and a changed AI folder.
pub fn digest_note_reset() {
    NOTES.with(|n| n.borrow_mut().clear());
    LAST_NOTE.with(|l| l.borrow_mut().clear());
}

/// `digest_note_page` for a notebook that has just been opened: its settings, availability and document pages
/// are read again first (a key may have been added since it was last open).
pub fn digest_note_open(nb: &NotebookInfo, index: i32) {
    LAST_NOTE.with(|l| l.borrow_mut().clear());
    digest_note_page(nb, index);
}

/// The PDF page an Ask at notebook page `index` builds the digest through: the page before the chapter the
/// page is in (the plan file's), or, with no plan file yet, the page before the page itself. 0: nothing to build.
pub fn digest_ask_upto(nb: &NotebookInfo, index: i32, ai_dir: &Path) -> u32 {
    let docs = document_pages(nb);
    let flags: Vec<bool> = nb.page_ids.iter().map(|p| docs.contains(p)).collect();
    let Some(page) = pdf_page_at(&flags, index.max(0) as usize) else { return 0 };
    match plan_file_load(ai_dir, nb.id.as_str()) {
        Some(p) if !p.book => 0,
        Some(p) => {
            let ranges: Vec<(u32, u32)> = p.chapters.iter().map(|c| (c.0, c.1)).collect();
            chapter_holding(&ranges, page).map_or(0, |c| p.chapters[c].0.saturating_sub(1))
        }
        None => page.saturating_sub(1),
    }
}

/// What building the digest through PDF page `upto_pdf_page` would cost: (missing chapters, dollars). From the
/// plan file: the chapters ending at or before it that are not built, 560 input tokens a page and 600 output
/// tokens a chapter at the digest model's price. With no plan file the document pages before `upto_pdf_page`
/// count as chunks of `digest_chunk` pages. Cheap: two small files.
pub fn digest_estimate(nb: &NotebookInfo, upto_pdf_page: u32, s: &crate::ai_presets::AiSettings, ai_dir: &Path) -> (u32, f64) {
    if upto_pdf_page == 0 {
        return (0, 0.0);
    }
    let (chapters, pages) = match plan_file_load(ai_dir, nb.id.as_str()) {
        Some(p) if !p.book => return (0, 0.0),
        Some(p) => {
            let missing: Vec<&(u32, u32, bool, String)> = p.chapters.iter().filter(|c| c.1 <= upto_pdf_page && !c.2).collect();
            (missing.len() as u32, missing.iter().map(|c| c.1 + 1 - c.0).sum::<u32>())
        }
        None => {
            let docs = document_pages(nb);
            let n = (nb.page_ids.iter().filter(|p| docs.contains(p)).count() as u32).min(upto_pdf_page);
            (n.div_ceil(s.digest_chunk.max(1)), n)
        }
    };
    let price = price_of(s, &s.digest_model);
    (chapters, (pages as f64 * EST_IN_PER_PAGE) * price.input_per_m / 1e6 + chapters as f64 * EST_OUT * price.output_per_m / 1e6)
}

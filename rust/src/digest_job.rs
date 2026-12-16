//! Book digest: the background job that builds one chapter entry per Gemini call. // fork: Digest
//!
//! The UI writes `<ai_dir>/jobs/<nb>.digest.req` and queues a `BgKind::Digest` job; the forked child loads the
//! notebook itself, plans the chapters from links, names, the source PDF's outline or fixed chunks, renders each
//! document page paper-only at medium media resolution, asks Gemini for a JSON digest and saves each built
//! entry at once (so a later failure keeps earlier chapters). Its outcome goes to `<nb>.digest.result`, which
//! `digest_job_finished` turns into a toast on the UI thread. A call that cannot reach Gemini leaves the
//! request for `digest_retry_queued`; every call's tokens go in the same `usage.tsv` the Ask ledger uses.
//! Design: docs/superpowers/specs/2026-12-04-grimoire-book-digest-design.md, sections 3, 4 and 6.

use crate::ai_answers::{answers_load, encode_png_gray, parse_light_markdown, strip_undrawable, typeset_pages_with, Block};
use crate::ai_context::{
    document_pages, file_sha256_hex, nb_dir_of, price_of, read_zotero_meta, render_paper_grey, resize_gray,
    source_pdf_of, source_record, today_utc, zotero_pdf,
};
use crate::ai_gemini::{gemini_generate, gemini_retryable, AiNet, GeminiRequest, MediaRes, Part};
use crate::ai_job::{
    cap_allows, curl_from_env, docs_dir, ledger_append, month_rows, read_key, run_cost, AiEnv, PendingInsert,
};
use crate::ai_presets::ai_load_or_init;
use crate::digest::{digest_load, digest_path, digest_save, reading_load, reading_save, Digest, DigestEntry, ReadingPos, DIGEST_MAX, FAILED_TRIES_AUTO};
use crate::digest_plan::{index_of_pdf_page, is_book, pdf_page_of, plan_chapters, user_names, Chapter, ChapterSource, PlanInput};
use crate::net_curl::scrub;
use crate::prelude::*;
use crate::send_record::send_utc_iso;
use std::path::{Path, PathBuf};

const REQ_MAX: usize = 1 << 16;
const RESULT_MAX: usize = 1 << 20;
const DETAIL_MAX: usize = 200;
/// Document pages go at this width, keeping their aspect ratio (Gemini's recommended read size).
const DIGEST_WIDTH: i32 = 1240;
/// Output tokens a chapter digest may take; thinking is charged against the same limit. A normal answer (a summary
/// of about 120 words, some 15 terms, a title and an argument) is a few hundred tokens: this leaves room for a
/// long chapter's, so a paid-for answer is not cut off in the middle of its JSON.
const DIGEST_OUT_TOKENS: u32 = 4096;
/// What one more chapter entry adds to the digest file, as estimated before a paid call (the fields are cut to
/// the limits below, a real entry is about 2 KiB).
const ENTRY_SIZE_EST: usize = 4096;
/// The longest each field of an entry is kept (characters).
const TITLE_MAX: usize = 200;
const SUMMARY_MAX: usize = 1500;
const TERMS_MAX: usize = 1200;
const ARGUMENT_MAX: usize = 600;
/// Input and output tokens a chapter call is estimated at before it is allowed against the cap.
const EST_IN_PER_PAGE: f64 = 560.0;
const EST_OUT: f64 = 600.0;

/// The schema a chapter digest answers with: one object, four string fields, all required.
const DIGEST_SCHEMA: &str = "{\"type\":\"object\",\"properties\":{\"title\":{\"type\":\"string\"},\
 \"summary\":{\"type\":\"string\"},\"terms\":{\"type\":\"string\"},\"argument\":{\"type\":\"string\"}},\
 \"required\":[\"title\",\"summary\",\"terms\",\"argument\"],\"additionalProperties\":false}";

/// What one digest job asks for. One request slot per notebook. Whatever the kind, the job first builds the
/// chapters that end at or before `upto_pdf_page` when that is more than 0 (All builds every chapter), and then
/// does its own work: Recap, Outline and Split make a page of the notebook (the result carries it), AcceptSplit
/// and DiscardSplit settle a smart-split proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestRequest {
    /// The notebook whose book is digested.
    pub nb_id: String,
    /// Which part of the book to build.
    pub kind: DigestKind,
    /// Inclusive 1-based PDF page a run builds through first (0: no chapter).
    pub upto_pdf_page: u32,
    /// Queued by the app itself (the open check's recap), not by a tap on the sheet: a failure or the monthly cap
    /// is then not toasted, the reader did not ask.
    pub auto: bool,
}

/// The kinds of digest job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestKind {
    /// Build chapters that end before the reader has reached.
    Upto,
    /// Build every chapter of the book.
    All,
    /// Make a "Where was I?" page, put before the page with this id.
    Recap { at_page_id: u32 },
    /// Typeset a chapter outline page.
    Outline,
    /// Ask Gemini for chapter starts, and put a "Proposed chapters" page before the page with this id.
    Split { at_page_id: u32 },
    /// Write the proposed chapters as page names (the sheet does it on the UI thread; a queued one does it too).
    AcceptSplit,
    /// Drop a split proposal (likewise).
    DiscardSplit,
}

impl DigestKind {
    fn as_str(self) -> &'static str {
        match self {
            DigestKind::Upto => "upto",
            DigestKind::All => "all",
            DigestKind::Recap { .. } => "recap",
            DigestKind::Outline => "outline",
            DigestKind::Split { .. } => "split",
            DigestKind::AcceptSplit => "accept-split",
            DigestKind::DiscardSplit => "discard-split",
        }
    }

    fn from_str(s: &str, at: u32) -> Option<Self> {
        Some(match s {
            "upto" => DigestKind::Upto,
            "all" => DigestKind::All,
            "recap" => DigestKind::Recap { at_page_id: at },
            "outline" => DigestKind::Outline,
            "split" => DigestKind::Split { at_page_id: at },
            "accept-split" => DigestKind::AcceptSplit,
            "discard-split" => DigestKind::DiscardSplit,
            _ => return None,
        })
    }

    /// Whether the kind does work of its own beyond building chapters (all but Upto and All).
    pub fn is_page_kind(self) -> bool {
        !matches!(self, DigestKind::Upto | DigestKind::All)
    }

    /// The notebook page the kind is about, for the kinds that have one.
    fn at_page_id(self) -> Option<u32> {
        match self {
            DigestKind::Recap { at_page_id } | DigestKind::Split { at_page_id } => Some(at_page_id),
            _ => None,
        }
    }
}

/// The outcome of a finished digest job, left in `jobs/<nb>.digest.result`.
#[derive(Debug, Clone, PartialEq)]
pub enum DigestOutcome {
    /// `(built)`: chapters newly added to the shared digest file.
    Done { built: u32 },
    /// A Recap, Outline or Split run: `tag` is `recap`, `outline` or `split`; `inserts` are the typeset pages
    /// (pictures under `jobs/<nb>.digest/`) for the UI to put into the notebook, which it clears afterwards.
    Pages { built: u32, tag: String, inserts: Vec<PendingInsert> },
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

/// The folder of a page job (recap, outline, split): its typeset pictures wait here for the UI to put them in.
fn work_dir(env: &AiEnv, nb_id: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(format!("{nb_id}.digest"))
}

/// The folder a chapter build renders its pictures in. Apart from `work_dir`: a build (an Ask's, an automatic one)
/// may run while a Pages result waits there, and clears its own folder when it ends.
fn build_dir(env: &AiEnv, nb_id: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(format!("{nb_id}.digest-build"))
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
    if r.auto {
        lines.push(kv("auto", "1"));
    }
    if let Some(at) = r.kind.at_page_id() {
        lines.push(kv("at", at.to_string()));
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
        kind: DigestKind::from_str(kv_get(&kv, "kind")?, kv_get(&kv, "at").and_then(|v| v.parse().ok()).unwrap_or(0))?,
        upto_pdf_page,
        auto: kv_get(&kv, "auto") == Some("1"),
    })
}

/// Writes `jobs/<nb>.digest.result`. 0 on success.
pub fn digest_write_result(env: &AiEnv, nb_id: &str, o: &DigestOutcome) -> i32 {
    if !id_ok(nb_id) {
        return -1;
    }
    let lines = match o {
        DigestOutcome::Done { built } => vec![kv("status", "done"), kv("built", built.to_string())],
        DigestOutcome::Pages { built, tag, inserts } => {
            let mut v = vec![kv("status", "pages"), kv("built", built.to_string()), kv("tag", tag.clone()), kv("inserts", inserts.len().to_string())];
            for (i, ins) in inserts.iter().enumerate() {
                v.push(kv(&format!("insert.{i}.after"), ins.after_page_id.to_string()));
                v.push(kv(&format!("insert.{i}.png"), ins.png.to_string_lossy()));
                v.push(kv(&format!("insert.{i}.name"), ins.name.clone()));
                if let Some(k) = ins.bg_key {
                    v.push(kv(&format!("insert.{i}.key"), format!("{k:x}")));
                }
            }
            v
        }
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
        "pages" => {
            let get = |k: &str| kv_get(&kv, k).unwrap_or("");
            let tag = get("tag");
            if !matches!(tag, "recap" | "outline" | "split") {
                return None;
            }
            let mut inserts = Vec::new();
            for i in 0..get("inserts").parse::<usize>().unwrap_or(0).min(1000) {
                let (Ok(after), png) = (get(&format!("insert.{i}.after")).parse::<u32>(), get(&format!("insert.{i}.png"))) else { continue };
                if png.is_empty() {
                    continue;
                }
                let bg_key = u64::from_str_radix(get(&format!("insert.{i}.key")), 16).ok();
                inserts.push(PendingInsert { after_page_id: after, png: PathBuf::from(png), name: get(&format!("insert.{i}.name")).to_string(), bg_key, items: Vec::new() });
            }
            DigestOutcome::Pages { built: get("built").parse().unwrap_or(0), tag: tag.to_string(), inserts }
        }
        "queued" => DigestOutcome::Queued,
        "failed" => DigestOutcome::Failed(kv_get(&kv, "message").unwrap_or("setup: unreadable result").to_string()),
        _ => return None,
    })
}

/// Whether `old` and `new` can share the one request slot of a notebook, and the request that then stands.
/// `waiting`: `old` still waits in the queue (a running one has read its request already, so `new` is a second
/// job that follows it). Upto and Upto merge by the larger page limit; a page kind (Recap, Outline, Split,
/// AcceptSplit, DiscardSplit) takes the place of a waiting Upto or All (keeping the larger limit); an Upto joins a
/// waiting page kind by raising its limit; two page kinds are never merged (the newer one is refused).
fn merge_requests(old: &DigestRequest, new: &DigestRequest, waiting: bool) -> Option<DigestRequest> {
    let upto = old.upto_pdf_page.max(new.upto_pdf_page);
    match (old.kind.is_page_kind(), new.kind.is_page_kind()) {
        (false, false) => (old.kind == new.kind).then(|| DigestRequest { upto_pdf_page: upto, ..old.clone() }),
        (false, true) => Some(DigestRequest { upto_pdf_page: if waiting { upto } else { new.upto_pdf_page }, ..new.clone() }),
        (true, false) if new.kind == DigestKind::Upto => Some(if waiting { DigestRequest { upto_pdf_page: upto, ..old.clone() } } else { new.clone() }),
        _ => None,
    }
}

/// Writes the request and queues the job (`BgKind::Digest`). One request slot per notebook (`merge_requests`
/// says what a job already pending takes in); a request that cannot share it is refused (false), and so is any
/// while a recap, outline or proposal made by an earlier run still waits to be put into the notebook. A stale
/// result goes first. Upto runs in the background; All and the page kinds report through `poll_jobs`.
pub fn digest_queue(env: &AiEnv, r: &DigestRequest) -> bool {
    if !id_ok(&r.nb_id) {
        return false;
    }
    // (an answer that is paid for and not in the notebook yet is never overwritten)
    if matches!(digest_read_result(env, &r.nb_id), Some(DigestOutcome::Pages { .. })) {
        return false;
    }
    let ai = env.ai_dir.to_string_lossy().into_owned();
    let queue = |req: &DigestRequest| {
        bg_queue(BgKind::Digest, Some(&req.nb_id), Some(&ai), 0.0, req.kind != DigestKind::Upto);
    };
    if bg_pending(BgKind::Digest, &r.nb_id) {
        let Some(old) = digest_read_request(env, &r.nb_id) else { return false };
        // (taken out of the queue for the decision, and put back as whatever stands)
        let waiting = bg_unqueue(BgKind::Digest, &r.nb_id, &ai);
        let Some(merged) = merge_requests(&old, r, waiting) else {
            if waiting {
                queue(&old);
            }
            return false;
        };
        if digest_write_request(env, &merged) != 0 {
            if waiting {
                queue(&old);
            }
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
        let notify = digest_read_request(env, &id).is_some_and(|r| r.kind != DigestKind::Upto);
        // (the old result stays until this run replaces it: a run that dies is retried again)
        bg_queue(BgKind::Digest, Some(&id), Some(&env.ai_dir.to_string_lossy()), 0.0, notify);
    }
}

// ---- the shared key ----

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The digest file key of `nb`: the whole-PDF SHA-256 in `source.ini`, else the hash of Zotero's
/// `pdf_local_path` (cached in `sources/<nb>.sha` with the file's size and modified time, so the PDF is read again
/// only when it changed), else `nb-<id>`. A hash key gets `-n<count>` when this notebook's number of document pages
/// is not the one the shared digest was made for (a page was deleted or added: the PDF page numbers shifted, so the
/// entries are not this notebook's). Runs in the child: hashing a PDF reads the whole file.
pub fn digest_key(nb: &NotebookInfo, env: &AiEnv) -> String {
    let base = digest_base_key(nb, env);
    if !is_hex64(&base) {
        return base;
    }
    let count = document_pages(nb).len() as u32;
    let pages = digest_load(&env.ai_dir, &base).pages;
    if count > 0 && pages != 0 && pages != count {
        return format!("{base}-n{count}");
    }
    base
}

/// `size mtime hash` as the sha cache keeps it, or just a `hash` (what an older version wrote).
fn read_sha_cache(path: &Path) -> (Option<(u64, i64)>, Option<String>) {
    let text = crate::util::read_file_max(&path.to_string_lossy(), 256).map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default();
    let f: Vec<&str> = text.split_whitespace().collect();
    match f.as_slice() {
        [size, mtime, hash] if is_hex64(hash) => (size.parse().ok().zip(mtime.parse().ok()), Some(hash.to_string())),
        [hash] if is_hex64(hash) => (None, Some(hash.to_string())),
        _ => (None, None),
    }
}

/// (size, modified time in ns) of a file, following links.
fn pdf_stat(pdf: &Path) -> Option<(u64, i64)> {
    let md = std::fs::metadata(pdf).ok()?;
    if !md.is_file() {
        return None;
    }
    let ns = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos().min(i64::MAX as u128) as i64);
    Some((md.len(), ns))
}

fn digest_base_key(nb: &NotebookInfo, env: &AiEnv) -> String {
    if let Some(hex) = nb_dir_of(nb).and_then(|d| source_record(&d)).map(|r| r.sha256).filter(|h| is_hex64(h)) {
        return hex;
    }
    let cache = env.ai_dir.join("sources").join(format!("{}.sha", nb.id.as_str()));
    let (cached_stat, cached_hash) = read_sha_cache(&cache);
    if let Some(pdf) = zotero_pdf(nb) {
        let stat = pdf_stat(&pdf);
        if let (Some(hash), Some(st), Some(cs)) = (&cached_hash, stat, cached_stat) {
            if st == cs {
                return hash.clone();
            }
        }
        if let Some(hex) = file_sha256_hex(&pdf).filter(|h| is_hex64(h)) {
            if let Some(dir) = cache.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let (size, mtime) = stat.unwrap_or((0, 0));
            let _ = std::fs::write(&cache, format!("{size} {mtime} {hex}\n").as_bytes());
            return hex;
        }
    }
    cached_hash.unwrap_or_else(|| format!("nb-{}", nb.id.as_str()))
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

/// The fresh work folder of one run, emptied however it ends (the digest entries are already in the store),
/// except the typeset pages (`answer-<k>.png`) of a run that made some, which the result names.
struct Work {
    dir: PathBuf,
    keep_pages: bool,
}

impl Work {
    fn of(dir: PathBuf) -> Work {
        Work { dir, keep_pages: false }
    }

    fn fresh(&self) -> Result<(), String> {
        let _ = std::fs::remove_dir_all(&self.dir);
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("setup: cannot make the work folder: {e}"))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        if !self.keep_pages {
            let _ = std::fs::remove_dir_all(&self.dir);
            return;
        }
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("answer-") && name.ends_with(".png")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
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
    let fb = crate::coach_feedback::feedback_page_ids(nb, &crate::coach_feedback::feedback_store_dir()); // fork: Coach
    let skip_pages: Vec<bool> = nb.page_ids.iter().map(|&pid| answers.answer_pages.contains_key(&pid) || answers.digest_pages.contains_key(&pid) || fb.contains(&pid)).collect(); // fork: Coach
    let mut nav = Nav::default();
    nav_init(&mut nav);
    let _ = nav_load(nb.id.as_str(), &mut nav);
    let names: Vec<(u32, String)> = nav.names.iter().map(|n| (n.pid, n.text.as_str().to_string())).filter(|(_, n)| !n.trim().is_empty()).collect();
    let pdf_page_of_pid = |pid: u32| nb.page_ids.iter().position(|&p| p == pid).and_then(|at| crate::digest_plan::pdf_page_of(&doc_pages, at));
    // The same outline filters import-written names out and gives the plan its third source.
    let pdf_cache = env.ai_dir.join("sources").join(format!("{}.path", nb.id.as_str()));
    let outline = source_pdf_of(nb, &docs_dir(), Some(&pdf_cache)).as_deref().and_then(read_outline);
    let imported = nb_dir_of(nb).is_some_and(|d| source_record(&d).is_some() || read_zotero_meta(&d).is_some());
    let names = user_names(&names, &pdf_page_of_pid, outline.as_deref());
    let input = PlanInput {
        page_ids: &nb.page_ids,
        doc_pages: &doc_pages,
        skip_pages: &skip_pages,
        names: &names,
        links: &nav.links,
        outline: outline.as_deref(),
        // (a proposal counts only once the reader has taken it: until then the book is planned as it was)
        split: if digest.split_accepted { &digest.split } else { &[] },
        chunk: settings.digest_chunk,
        // (an imported book whose PDF is not found has no outline to tell the import's own names from the
        // reader's, see PlanInput; a notebook with no record of an import has no import-written names)
        names_unfiltered: outline.is_none() && imported,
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
    /// A smart-split proposal is waiting for the reader's Use these / Discard (`split = proposed`).
    pub split_proposed: bool,
}

/// A key a plan file may hold: the digest file's name, so nothing that could leave the folder.
fn plan_key_ok(k: &str) -> bool {
    !k.is_empty() && k.len() <= 200 && !k.contains('/') && !k.contains('\\') && !k.contains("..") && !k.contains('\0')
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
            "key" if plan_key_ok(v) => {
                out.key = v.to_string();
                has_key = true;
            }
            "book" => out.book = v == "1",
            "doc_pages" => out.doc_pages = v.parse().unwrap_or(0),
            "split" => out.split_proposed = v == "proposed",
            "chapter" if out.chapters.len() < PLAN_CHAPTERS_MAX => {
                let mut it = v.splitn(3, ' ');
                let range = it.next().and_then(|r| r.split_once('-'));
                let (Some((a, b)), Some(flag)) = (range, it.next()) else { continue };
                if let (Ok(first), Ok(last)) = (a.parse::<u32>(), b.parse::<u32>()) {
                    // (a range that starts at page 0 or ends before it starts is a damaged line)
                    if first == 0 || last < first {
                        continue;
                    }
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
    if p.split_proposed {
        text.push_str("split = proposed\n");
    }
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
        split_proposed: book && !digest.split.is_empty() && !digest.split_accepted,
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

/// Saves what a run changed on top of the digest file as it is on disk now, not on top of the copy the run loaded
/// at its start: the UI thread's Use these chapters and Discard (and another notebook on the same PDF) write the
/// same file meanwhile, and a whole stale copy would undo them. `change` is applied to the fresh copy, which is
/// saved and then replaces `digest` (so the run goes on with what is there). When the file is missing or empty the
/// run's own copy is the base.
fn save_merged(env: &AiEnv, digest: &mut Digest, change: impl FnOnce(&mut Digest)) -> Result<(), String> {
    let on_disk = std::fs::metadata(digest_path(&env.ai_dir, &digest.key)).is_ok_and(|m| m.len() > 0 && m.len() <= DIGEST_MAX as u64);
    let mut fresh = if on_disk { digest_load(&env.ai_dir, &digest.key) } else { digest.clone() };
    if fresh.pdf.is_empty() {
        fresh.pdf = digest.pdf.clone();
    }
    if fresh.pages == 0 {
        fresh.pages = digest.pages;
    }
    change(&mut fresh);
    digest_save(&env.ai_dir, &fresh)?;
    *digest = fresh;
    Ok(())
}

/// How many bytes the digest file would be.
fn digest_size(d: &Digest) -> usize {
    crate::digest::digest_to_text(d).len()
}

/// Builds the missing chapters of `nb` that end at or before `upto_pdf_page` (All passes `u32::MAX`), one
/// Gemini call each, saving each entry at once. Returns how many chapters were built, or an error key:
/// `cap`, `offline`, `full`, or a `setup:`/`gemini:` detail. Runs in the child; nothing here touches the UI. With 0
/// it only plans: no Gemini call, only the plan file is written. Every run leaves the plan file behind. This is the
/// automatic build (reading on): a chapter that has failed twice is left alone; see `digest_build_explicit`.
pub fn digest_build_upto(env: &AiEnv, nb: &NotebookInfo, upto_pdf_page: u32, now: i64) -> Result<u32, String> {
    digest_build(env, nb, upto_pdf_page, now, false)
}

/// `digest_build_upto` for a build the reader asked for (Build digest): a chapter that failed before is tried again.
pub fn digest_build_explicit(env: &AiEnv, nb: &NotebookInfo, upto_pdf_page: u32, now: i64) -> Result<u32, String> {
    digest_build(env, nb, upto_pdf_page, now, true)
}

fn digest_build(env: &AiEnv, nb: &NotebookInfo, upto_pdf_page: u32, now: i64, explicit: bool) -> Result<u32, String> {
    if upto_pdf_page > 0 && env.curl.is_empty() {
        return Err("setup: GRIMOIRE_AI_CURL not set".to_string());
    }
    let key = digest_key(nb, env);
    let (_, settings, _) = ai_load_or_init(&env.ai_dir);
    let mut digest = digest_load(&env.ai_dir, &key);
    let plan = plan_for(env, nb, &digest, &settings);
    build_with_plan(env, nb, &key, &settings, &mut digest, &plan, upto_pdf_page, explicit, now)
}

#[allow(clippy::too_many_arguments)]
fn build_with_plan(env: &AiEnv, nb: &NotebookInfo, key: &str, settings: &crate::ai_presets::AiSettings, digest: &mut Digest, plan: &BookPlan, upto_pdf_page: u32, explicit: bool, now: i64) -> Result<u32, String> {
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
    let res = build_chapters(env, nb, settings, digest, plan, upto_pdf_page, explicit, now);
    write_plan_file(env, nb.id.as_str(), key, plan, digest, settings);
    res
}

/// What the file may hold before pruning starts: three quarters of the cap.
const PRUNE_ABOVE: usize = DIGEST_MAX / 4 * 3;

/// Drops the entries (and failure records) of ranges the current plan does not have; true when any entry went.
/// Other notebooks on the same PDF may still use them, so this is for a file that is filling up.
fn prune_unplanned(d: &mut Digest, ranges: &[(u32, u32)]) -> bool {
    d.retain_ranges(ranges) > 0
}

/// Notes that the build of `ch` failed, in the file.
fn record_failure(env: &AiEnv, digest: &mut Digest, ch: &Chapter, now: i64) {
    let when = send_utc_iso(now);
    if let Err(e) = save_merged(env, digest, |d| d.note_failure(ch.first, ch.last, &when)) {
        qlog!("digest: could not record the failure of pages %d-%d: %s", ch.first as i32, ch.last as i32, e.as_str());
    }
}

#[allow(clippy::too_many_arguments)]
fn build_chapters(env: &AiEnv, nb: &NotebookInfo, settings: &crate::ai_presets::AiSettings, digest: &mut Digest, plan: &BookPlan, upto_pdf_page: u32, explicit: bool, now: i64) -> Result<u32, String> {
    let BookPlan { chapters, doc_pages } = plan;
    let work = Work::of(build_dir(env, nb.id.as_str()));
    work.fresh()?;
    let ranges: Vec<(u32, u32)> = chapters.iter().map(|c| (c.first, c.last)).collect();
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let mut built = 0u32;
    for (ci, ch) in chapters.iter().enumerate() {
        if ch.last > upto_pdf_page || digest.entry(ch.first, ch.last).is_some() {
            continue;
        }
        // (a chapter that failed twice is not paid for again by the reading that goes on; a tap asks again)
        if !explicit && digest.failure(ch.first, ch.last).is_some_and(|f| f.tries >= FAILED_TRIES_AUTO) {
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
        // fork: Digest: an automatic run stops when the book's switch is turned off meanwhile (a manual one does not care)
        if !explicit && crate::digest::digest_auto_off_at(&env.ai_dir, &digest.key) {
            qlog!("digest: %s: auto digest switched off, stopping", nb.id.as_str());
            return Ok(built);
        }
        let price = price_of(settings, &settings.digest_model);
        let est = (pages.len() as f64 * EST_IN_PER_PAGE) * price.input_per_m / 1e6 + EST_OUT * price.output_per_m / 1e6;
        if !cap_allows(env, settings, est, now) {
            return Err("cap".to_string());
        }
        // The file must have room for the entry before it is paid for: pruned of what the plan does not have if
        // it is near the cap, and when that does not help the run stops, with no call.
        if digest_size(digest) + ENTRY_SIZE_EST > DIGEST_MAX {
            if let Err(e) = save_merged(env, digest, |d| {
                prune_unplanned(d, &ranges);
            }) {
                qlog!("digest: %s: could not prune the digest: %s", nb.id.as_str(), e.as_str());
            }
            if digest_size(digest) + ENTRY_SIZE_EST > DIGEST_MAX {
                return Err("full".to_string());
            }
        }
        let mut text = format!("Today's date is {}.\n", today_utc(now));
        let title = nb_dir_of(nb).and_then(|d| read_zotero_meta(&d)).and_then(|m| if m.title.is_empty() { None } else { Some(m.title) }).unwrap_or_else(|| nb.name.as_str().to_string());
        text.push_str(&format!("Book: \"{}\".\n", one_line(&title)));
        text.push_str(&format!("Chapter: \"{}\" (PDF pages {}-{}, from {}).\n", one_line(&ch.title), ch.first, ch.last, ch.source.as_str()));
        text.push_str(&format!("The images are the book's pages {} to {}, paper only, in order.\n", ch.first, ch.last));
        text.push_str(&previous_text(digest, ch));
        text.push_str("Keep it short: the summary under about 120 words, the terms at most about 15 key terms or people (each with a few words of gloss), the argument one or two sentences.\n");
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
            Err(e) => {
                record_failure(env, digest, ch, now);
                return Err(format!("gemini: {}", cut_chars(&scrub(&format!("{e:?}"), &api_key), DETAIL_MAX)));
            }
        };
        let searches = answer.queries.len() as u64;
        let month_searches: u64 = month_rows(env, now).iter().map(|r| r.0).sum();
        let cost = run_cost(&model, &answer.usage, searches, month_searches, settings);
        ledger_append(env, now, "digest", &model, &answer.usage, searches, cost);
        match parse_answer(&answer.text) {
            Some(a) => {
                // The reader's names, the PDF outline and an accepted split give the title as it is; Gemini's
                // title is kept only where the plan has none of its own: a drawn link (it reads the handwriting)
                // and a page chunk.
                let model_names_it = matches!(ch.source, ChapterSource::Links | ChapterSource::Chunk);
                let title = if !model_names_it || a.title.trim().is_empty() { ch.title.clone() } else { cut_chars(a.title.trim(), TITLE_MAX) };
                let entry = DigestEntry {
                    first: ch.first,
                    last: ch.last,
                    title,
                    source: ch.source.as_str().to_string(),
                    model: model.clone(),
                    built: send_utc_iso(now),
                    summary: cut_chars(&one_line(drop_single_stars(&a.summary).trim()), SUMMARY_MAX),
                    terms: cut_chars(&one_line(drop_single_stars(&a.terms).trim()), TERMS_MAX),
                    argument: cut_chars(&one_line(drop_single_stars(&a.argument).trim()), ARGUMENT_MAX),
                };
                // (on top of the file as it is now; a file over three quarters full is pruned of unplanned ranges)
                if let Err(e) = save_merged(env, digest, |d| {
                    d.put(entry);
                    if digest_size(d) > PRUNE_ABOVE {
                        prune_unplanned(d, &ranges);
                    }
                }) {
                    return Err(format!("setup: {e}"));
                }
                built += 1;
            }
            None => {
                qlog!("digest: %s: bad answer for pages %d-%d; left unbuilt", nb.id.as_str(), ch.first as i32, ch.last as i32);
                record_failure(env, digest, ch, now);
            }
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
    // (an Ask is a request of the reader's: a chapter that failed before is tried once more)
    match build_with_plan(env, nb, &key, &settings, &mut digest, &plan, target, true, now) {
        Ok(_) => {}
        Err(e) if e == "offline" || e == "cap" => return Err(e),
        Err(e) => qlog!("digest: %s: the Ask goes on without the missing chapters: %s", nb.id.as_str(), e.as_str()),
    }
    Ok(digest_before_text(&plan.chapters, &digest, cur_first))
}

// ---- pages: the recap, the outline and the proposed chapters ----

/// Document pages of the current chapter a recap looks at, at most (the last of those read so far).
const RECAP_PAGES_MAX: usize = 10;
/// Output tokens a recap may take, thinking included: about 250 words are some 350.
const RECAP_OUT_TOKENS: u32 = 4096;
const RECAP_OUT_EST: f64 = 700.0;
/// The digest text and the instructions of a recap request, in tokens, as estimated.
const RECAP_TEXT_EST: f64 = 1500.0;
/// A smart-split request holds at most this many pages, and at most this many bytes of pictures.
const SPLIT_BATCH_PAGES: usize = 400;
const SPLIT_BATCH_BYTES: u64 = 14 << 20;
/// The smart split's pictures are this wide: the low media resolution reads no more.
const SPLIT_WIDTH: i32 = 620;
const SPLIT_TOKENS_PER_PAGE: f64 = 280.0;
const SPLIT_OUT_EST: f64 = 1000.0;
const SPLIT_OUT_TOKENS: u32 = 8192;
/// The most chapter starts one smart split keeps, and the longest title.
const SPLIT_CHAPTERS_MAX: usize = 600;
const SPLIT_TITLE_MAX: usize = 120;

const SPLIT_SCHEMA: &str = "{\"type\":\"object\",\"properties\":{\"chapters\":{\"type\":\"array\",\"items\":{\"type\":\"object\",\
 \"properties\":{\"page\":{\"type\":\"integer\"},\"title\":{\"type\":\"string\"}},\"required\":[\"page\",\"title\"],\
 \"additionalProperties\":false}}},\"required\":[\"chapters\"],\"additionalProperties\":false}";

/// What a recap costs, as estimated (and checked against the monthly cap): ten pages and the digest text in,
/// about 250 words out, at the digest model's price.
pub fn digest_recap_estimate(s: &crate::ai_presets::AiSettings) -> f64 {
    let price = price_of(s, &s.digest_model);
    (RECAP_PAGES_MAX as f64 * EST_IN_PER_PAGE + RECAP_TEXT_EST) * price.input_per_m / 1e6 + RECAP_OUT_EST * price.output_per_m / 1e6
}

/// What a smart split of a book of `doc_pages` pages costs, as estimated: 280 tokens a page in and about 1000
/// tokens out at the digest model's price.
pub fn digest_split_estimate(doc_pages: u32, s: &crate::ai_presets::AiSettings) -> f64 {
    let price = price_of(s, &s.digest_model);
    doc_pages as f64 * SPLIT_TOKENS_PER_PAGE * price.input_per_m / 1e6 + SPLIT_OUT_EST * price.output_per_m / 1e6
}

fn book_title(nb: &NotebookInfo) -> String {
    let t = nb_dir_of(nb).and_then(|d| read_zotero_meta(&d)).map(|m| m.title).filter(|t| !t.is_empty()).unwrap_or_else(|| nb.name.as_str().to_string());
    one_line(&t)
}

/// The page typesetter draws `**bold**` only, so a single-star pair (`*On Liberty*`, Markdown italics) loses its
/// stars; a lone `*` (a bullet, a footnote mark) stays.
pub fn drop_single_stars(s: &str) -> String {
    s.split('\n')
        .map(|line| {
            let c: Vec<char> = line.chars().collect();
            let lone = |i: usize| c[i] == '*' && (i == 0 || c[i - 1] != '*') && c.get(i + 1) != Some(&'*');
            // the line's leading `* ` is a bullet, not emphasis
            let lead = line.len() - line.trim_start().len();
            let skip = if line.trim_start().starts_with("* ") { lead } else { usize::MAX };
            let stars: Vec<usize> = (0..c.len()).filter(|&i| i != skip && lone(i)).collect();
            let mut drop = vec![false; c.len()];
            for pair in stars.chunks(2) {
                if let [a, b] = *pair {
                    let opens = c.get(a + 1).is_some_and(|ch| !ch.is_whitespace());
                    let closes = b > 0 && !c[b - 1].is_whitespace();
                    if opens && closes && b > a + 1 {
                        drop[a] = true;
                        drop[b] = true;
                    }
                }
            }
            c.iter().enumerate().filter(|(i, _)| !drop[*i]).map(|(_, ch)| *ch).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A chapter title without the number it may start with ("3. The Telegram" -> "The Telegram"): the outline
/// numbers its lines itself.
fn strip_number(title: &str) -> &str {
    let t = title.trim();
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    match t[digits..].strip_prefix(['.', ')']) {
        Some(rest) if digits > 0 && rest.starts_with(' ') && !rest.trim().is_empty() => rest.trim(),
        _ => t,
    }
}

/// The first sentence of `s` (up to the first full stop followed by a space), cut to 160 characters.
pub fn first_sentence(s: &str) -> String {
    let s = s.trim();
    let end = s.char_indices().find(|&(i, c)| c == '.' && s[i + 1..].starts_with(' ')).map_or(s.len(), |(i, _)| i + 1);
    let sentence = &s[..end];
    if sentence.chars().count() <= OUTLINE_LINE_MAX {
        return sentence.to_string();
    }
    // (a longer one ends at a word, with an ellipsis, not in the middle of a word or a quote)
    let cut = cut_chars(sentence, OUTLINE_LINE_MAX - 1);
    let at_word = match cut.rfind(' ') {
        Some(i) if i >= cut.len() / 2 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}\u{2026}", at_word.trim_end_matches([',', ';', ':', ' ', '\u{2014}', '-']))
}

/// The longest one-line summary a chapter gets on the outline page, in characters.
const OUTLINE_LINE_MAX: usize = 160;

/// The notebook page before index `at` (its id), 0 for the first page.
fn page_before(nb: &NotebookInfo, at: usize) -> u32 {
    if at == 0 {
        0
    } else {
        nb.page_ids.get(at - 1).copied().unwrap_or(0)
    }
}

/// A paper-only grey picture of notebook page `at`, as a PNG file at `path`, `width` px wide when it is wider
/// (`None`: the digest's width).
fn write_page_png(nb: &NotebookInfo, at: usize, dpi: f32, width: Option<i32>, path: &Path) -> Result<u64, String> {
    let (px, w, h) = render_paper_grey(nb, at as i32, dpi)?;
    let (small, sw, sh) = match width {
        Some(tw) if w > tw && px.len() == (w as usize) * (h as usize) => {
            let dh = ((h as i64 * tw as i64 + w as i64 / 2) / w as i64).max(1) as i32;
            (resize_gray(&px, w, h, tw, dh), tw, dh)
        }
        Some(_) => (px, w, h),
        None => fit_width(&px, w, h),
    };
    let png = encode_png_gray(&small, sw, sh);
    if png.is_empty() {
        return Err("setup: cannot encode a page picture".to_string());
    }
    std::fs::write(path, &png).map_err(|e| format!("setup: cannot write a page picture: {e}"))?;
    Ok(png.len() as u64)
}

/// The footer of a typeset book-digest page: "Book digest · 1/2".
fn digest_footer(n: usize, total: usize) -> String {
    // TRANSLATORS: footer of a typeset book-digest page (the recap, the outline, the proposed chapters), centred at 37 px in a 1500 px line: the page number and the page count (the first %d is the page, the second the count), e.g. "Book digest · 1/2".
    cformat!(tr("Book digest \u{b7} %d/%d"), n as i32, total as i32)
}

/// `blocks` typeset as picture pages the size of the notebook's, as inserts after `after` named `name`, in the work
/// folder. The footer of such a page says "Book digest".
fn typeset_digest(work: &Work, nb: &NotebookInfo, blocks: &[Block], after: u32, name: &str, k: &mut u32) -> Result<Vec<PendingInsert>, String> {
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(nb, &mut w, &mut h);
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let pages = typeset_pages_with(blocks, w, h, dpi, &digest_footer);
    crate::ai_job::pictures_to_inserts(&work.dir, &pages, (w, h), k, after, name, Vec::new()).map_err(|e| format!("setup: {e}"))
}

/// The text of a short date, "Dec 4", in the language in use.
fn short_date(now: i64) -> String {
    let mut buf = String::new();
    crate::util::format_date_short(now, &mut buf, 64);
    buf
}

/// What a page job knows of the notebook: the plan, the digest and the settings, as the chapters stand built.
struct PageJob<'a> {
    env: &'a AiEnv,
    nb: &'a NotebookInfo,
    key: String,
    settings: crate::ai_presets::AiSettings,
    digest: Digest,
    plan: BookPlan,
    /// The reader asked for this page: a chapter that failed before is tried again (an automatic recap leaves it).
    explicit: bool,
}

impl PageJob<'_> {
    /// Builds the chapters through `upto` (when it is more than 0); the number built. A failure other than
    /// `offline` and `cap` (a bad answer for one chapter, a full file) is logged and the page job goes on with
    /// the digest there is.
    fn build(&mut self, upto: u32, now: i64) -> Result<u32, String> {
        if upto == 0 {
            return Ok(0);
        }
        match build_with_plan(self.env, self.nb, &self.key, &self.settings, &mut self.digest, &self.plan, upto, self.explicit, now) {
            Ok(n) => Ok(n),
            Err(e) if e == "offline" || e == "cap" => Err(e),
            Err(e) => {
                qlog!("digest: %s: the page goes on without the missing chapters: %s", self.nb.id.as_str(), e.as_str());
                Ok(0)
            }
        }
    }

    fn ranges(&self) -> Vec<(u32, u32)> {
        self.plan.chapters.iter().map(|c| (c.first, c.last)).collect()
    }
}

/// Calls the digest model with `greq`, records its tokens in the ledger as `preset`, and returns the text.
fn ask_gemini(env: &AiEnv, work: &Work, settings: &crate::ai_presets::AiSettings, greq: &GeminiRequest, preset: &str, now: i64) -> Result<String, String> {
    let api_key = read_key(&env.ai_dir).unwrap_or_default();
    let net = AiNet { curl: env.curl.clone(), key: api_key.clone(), work_dir: work.dir.clone() };
    let answer = match gemini_generate(&net, greq) {
        Ok(a) => a,
        Err(e) if gemini_retryable(&e) => return Err("offline".to_string()),
        Err(e) => return Err(format!("gemini: {}", cut_chars(&scrub(&format!("{e:?}"), &api_key), DETAIL_MAX))),
    };
    let searches = answer.queries.len() as u64;
    let month_searches: u64 = month_rows(env, now).iter().map(|r| r.0).sum();
    let cost = run_cost(&greq.model, &answer.usage, searches, month_searches, settings);
    ledger_append(env, now, preset, &greq.model, &answer.usage, searches, cost);
    Ok(answer.text)
}

fn run_recap(b: &mut PageJob, req_upto: u32, at_page_id: u32, now: i64) -> Result<DigestOutcome, String> {
    let nb = b.nb;
    let at = nb.page_ids.iter().position(|&p| p == at_page_id).ok_or_else(|| "setup: the page is gone".to_string())?;
    let ranges = b.ranges();
    let page = pdf_page_at(&b.plan.doc_pages, at).ok_or_else(|| "setup: there is no book page here".to_string())?;
    let cur = chapter_holding(&ranges, page).ok_or_else(|| "setup: no chapter holds this page".to_string())?;
    let (cur_first, cur_title) = (b.plan.chapters[cur].first, b.plan.chapters[cur].title.clone());
    // the chapters before this one are built first (what a recap says of the book so far comes from them)
    let built = b.build(cur_first.saturating_sub(1).max(req_upto), now)?;
    // fork: Digest: an automatic recap that was queued or running when the book's switch was turned off stops here, with
    // no Gemini call and no page; as a failed automatic request it says nothing (a tapped recap does not care)
    if !b.explicit && crate::digest::digest_auto_off_at(&b.env.ai_dir, &b.key) {
        qlog!("digest: %s: auto digest switched off, no recap", nb.id.as_str());
        return Err("auto_off: the auto digest is switched off".to_string());
    }
    let start = cur_first.max(page.saturating_sub(RECAP_PAGES_MAX as u32 - 1));
    let pages: Vec<usize> = (start..=page).filter_map(|p| index_of_pdf_page(&b.plan.doc_pages, p)).collect();
    if pages.is_empty() {
        return Err("setup: there is no book page to read".to_string());
    }
    if !cap_allows(b.env, &b.settings, digest_recap_estimate(&b.settings), now) {
        return Err("cap".to_string());
    }
    let work = Work::of(work_dir(b.env, nb.id.as_str()));
    work.fresh()?;
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let mut text = format!("Today's date is {}.\n", today_utc(now));
    text.push_str(&format!("Book: \"{}\".\n", book_title(nb)));
    text.push_str(&format!("Where the reader is: PDF page {page}, in the chapter \"{}\" (the chapter starts on PDF page {cur_first}).\n", one_line(&cur_title)));
    let before = digest_before_text(&b.plan.chapters, &b.digest, cur_first);
    if !before.is_empty() {
        text.push_str(&before);
    }
    text.push_str(&format!("The images are the pages {} to {} of this chapter, the part the reader has read, paper only, in order.\nWrite the recap now.\n", start, page));
    let mut parts = vec![Part::Text(text)];
    for (k, &idx) in pages.iter().enumerate() {
        let path = work.dir.join(format!("recap-p{}.png", k + 1));
        write_page_png(nb, idx, dpi, None, &path)?;
        parts.push(Part::PngAt(path, MediaRes::Medium));
    }
    let greq = GeminiRequest {
        model: b.settings.digest_model.clone(),
        system: "You help a reader pick a book up again after a break. Write about 250 words in plain text or light Markdown (short paragraphs, a few bullets at most, no tables; for emphasis **bold** only, never single *asterisks* or _underscores_): what has happened or been argued in the book so far, where the reader stopped, and what the current chapter is doing. Use only the chapter digests and the pages you are given, and invent nothing. Write in the language of the book.".to_string(),
        parts,
        web_search: false,
        json_schema: None,
        thinking: Some("minimal".to_string()),
        max_output_tokens: RECAP_OUT_TOKENS,
    };
    let reply = ask_gemini(b.env, &work, &b.settings, &greq, "recap", now)?;
    // TRANSLATORS: the title of the recap page Gemini writes when the reader comes back to a book (about 1000 px at 44 px bold); also the Ask sheet's row that makes it.
    let mut blocks = vec![Block::Heading(tr("Where was I?").to_string())];
    blocks.extend(parse_light_markdown(&strip_undrawable(&drop_single_stars(&reply))));
    if blocks.len() < 2 {
        return Err("bad_answer: the recap is empty".to_string());
    }
    // TRANSLATORS: the name of a recap page in the page list (the Index); %s is the date it was made, like "Dec 4".
    let name = cformat!(tr("Where was I? \u{b7} %s"), short_date(now).as_str());
    let mut k = 0;
    let inserts = typeset_digest(&work, nb, &blocks, page_before(nb, at), &name, &mut k)?;
    let mut work = work;
    work.keep_pages = !inserts.is_empty();
    Ok(DigestOutcome::Pages { built, tag: "recap".to_string(), inserts })
}

/// Where the notebook page numbers of a list on a new page come out once it is in: `shift(i)` of the page now at
/// index `i`. `pos` is the index the new pages go in at (before the page now there), `m` how many there are, and
/// `gone` the pages a replacement deletes (indexes now).
fn shifted_number(i: usize, pos: usize, m: usize, gone: &[usize]) -> usize {
    i + 1 - gone.iter().filter(|&&g| g < i).count() + if i >= pos { m } else { 0 }
}

/// The digest pages tagged `tag` that a new page of that tag replaces, as (index, id): without strokes or links.
fn doomed_pages(env: &AiEnv, nb: &NotebookInfo, tag: &str) -> Vec<(usize, u32)> {
    let state = answers_load(&env.ai_dir, nb.id.as_str());
    let mut nav = Nav::default();
    nav_init(&mut nav);
    let _ = nav_load(nb.id.as_str(), &mut nav);
    let empty = crate::ai_context::empty_page_file_len();
    let mut out: Vec<(usize, u32)> = state
        .digest_pages
        .iter()
        .filter(|(_, t)| t.as_str() == tag)
        .filter_map(|(&pid, _)| nb.page_ids.iter().position(|&p| p == pid).map(|i| (i, pid)))
        .filter(|&(_, pid)| crate::ai_job::digest_page_replaceable(nb, &nav, pid, empty, tag))
        .collect();
    out.sort_unstable();
    out
}

/// Where a page put "after page `after`" (0: before the first book page) goes in the notebook, as an index now,
/// given the pages in `gone` are deleted first (`after_deleted`).
fn insertion_index(nb: &NotebookInfo, doc_pages: &[bool], after: u32, gone: &[(usize, u32)]) -> usize {
    let ids: Vec<u32> = gone.iter().map(|g| g.1).collect();
    let after = crate::ai_job::after_deleted(after, &ids, &nb.page_ids);
    if after == 0 {
        return doc_pages.iter().position(|&d| d).unwrap_or(0);
    }
    nb.page_ids.iter().position(|&p| p == after).map_or(nb.page_ids.len(), |i| i + 1)
}

/// The numbered list lines of the outline and of the proposed chapters: `{title} ... p.N`, with `extra` after it.
fn list_item(n: usize, title: &str, page: usize, extra: &str) -> Block {
    // TRANSLATORS: a page number in the chapter outline and the list of proposed chapters (about 150 px at 44 px): "p." is the short form of "page", %d the page's number in the notebook, like "p.12".
    let page = cformat!(tr("p.%d"), page as i32);
    let tail = if extra.is_empty() { String::new() } else { format!(" \u{2014} {extra}") };
    Block::Numbered(n as u32, format!("**{}** \u{2026} {page}{tail}", strip_number(title)))
}

fn run_outline(b: &mut PageJob, req_upto: u32, now: i64) -> Result<DigestOutcome, String> {
    let nb = b.nb;
    let built = b.build(req_upto, now)?;
    let work = Work::of(work_dir(b.env, nb.id.as_str()));
    work.fresh()?;
    let doc = &b.plan.doc_pages;
    let gone = doomed_pages(b.env, nb, "outline");
    let pos = insertion_index(nb, doc, 0, &gone);
    let gone_ix: Vec<usize> = gone.iter().map(|g| g.0).collect();
    let (not_read, heading) = (
        // TRANSLATORS: in the chapter outline page, after a chapter the reader has not reached yet (about 400 px at 44 px): no summary of it exists yet.
        tr("(not read yet)"),
        // TRANSLATORS: the title of the chapter outline page (a list of the book's chapters with page numbers), also its name in the Index (about 1000 px at 44 px bold).
        tr("Book outline"),
    );
    // The page numbers say where each chapter is once the outline is in, which depends on how many pages the
    // outline takes: typeset again with the count it came out at (it settles at once, bar a list on the edge of a page).
    let mut m = 1;
    let mut pages = Vec::new();
    for _ in 0..4 {
        let mut blocks = vec![Block::Heading(heading.to_string())];
        for (i, ch) in b.plan.chapters.iter().enumerate() {
            let at = index_of_pdf_page(doc, ch.first).unwrap_or(0);
            let summary = b.digest.entry(ch.first, ch.last).map(|e| first_sentence(&e.summary));
            let extra = match summary.as_deref() {
                Some(s) if !s.is_empty() => s.to_string(),
                Some(_) => String::new(),
                None => not_read.to_string(),
            };
            let title = b.digest.entry(ch.first, ch.last).map(|e| e.title.as_str()).filter(|t| !t.is_empty()).unwrap_or(ch.title.as_str());
            blocks.push(list_item(i + 1, title, shifted_number(at, pos, m, &gone_ix), &extra));
        }
        let (mut w, mut h) = (0, 0);
        store_notebook_page_size(nb, &mut w, &mut h);
        let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
        pages = typeset_pages_with(&blocks, w, h, dpi, &digest_footer);
        if pages.len() == m {
            break;
        }
        m = pages.len().max(1);
    }
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(nb, &mut w, &mut h);
    let mut k = 0;
    let inserts = crate::ai_job::pictures_to_inserts(&work.dir, &pages, (w, h), &mut k, 0, heading, Vec::new()).map_err(|e| format!("setup: {e}"))?;
    let mut work = work;
    work.keep_pages = !inserts.is_empty();
    Ok(DigestOutcome::Pages { built, tag: "outline".to_string(), inserts })
}

/// What the smart split reads out of a reply: (page, title) pairs. Whatever is not the whole shape is an error.
fn parse_split(text: &str) -> Option<Vec<(u32, String)>> {
    use crate::json_min::{json_get, json_int, json_item, json_parse, json_string, JsonTok, JsonType};
    let b = text.as_bytes();
    let mut toks = vec![JsonTok::default(); 16384];
    if json_parse(b, &mut toks) <= 0 || toks[0].type_ != JsonType::Object {
        return None;
    }
    let arr = json_get(b, &toks, 0, "chapters");
    if arr < 0 || toks[arr as usize].type_ != JsonType::Array {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..toks[arr as usize].size {
        let item = json_item(&toks, arr, i);
        let (page, title) = (json_get(b, &toks, item, "page"), json_get(b, &toks, item, "title"));
        if page < 0 || title < 0 {
            continue;
        }
        let (mut n, mut t) = (0i32, Vec::new());
        if json_int(b, &toks[page as usize], &mut n) && n > 0 && json_string(b, &toks[title as usize], &mut t, b.len() + 1) {
            out.push((n as u32, String::from_utf8_lossy(&t).into_owned()));
        }
    }
    Some(out)
}

fn run_split(b: &mut PageJob, req_upto: u32, at_page_id: u32, now: i64) -> Result<DigestOutcome, String> {
    let nb = b.nb;
    let built = b.build(req_upto, now)?;
    let doc_ix: Vec<usize> = (0..b.plan.doc_pages.len()).filter(|&i| b.plan.doc_pages[i]).collect();
    if doc_ix.is_empty() {
        return Err("setup: the notebook has no book pages".to_string());
    }
    let at = nb.page_ids.iter().position(|&p| p == at_page_id).unwrap_or(0);
    let work = Work::of(work_dir(b.env, nb.id.as_str()));
    work.fresh()?;
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let model = b.settings.digest_model.clone();
    let mut found: Vec<(u32, String)> = Vec::new();
    let mut start = 0usize;
    while start < doc_ix.len() {
        let mut parts = vec![Part::Text(String::new())];
        let (mut bytes, mut end) = (0u64, start);
        while end < doc_ix.len() && end - start < SPLIT_BATCH_PAGES && (end == start || bytes < SPLIT_BATCH_BYTES) {
            let path = work.dir.join(format!("split-p{}.png", end + 1));
            bytes += write_page_png(nb, doc_ix[end], dpi, Some(SPLIT_WIDTH), &path)?;
            parts.push(Part::PngAt(path, MediaRes::Low));
            end += 1;
        }
        let (first, last) = (start as u32 + 1, end as u32);
        parts[0] = Part::Text(format!(
            "Book: \"{}\".\nThe images are {} pages of a book, paper only, in order: the first image is PDF page {first}, the last is PDF page {last} (pages are numbered from 1 across the whole book, and the page numbers you answer with are these PDF page numbers, not the numbers printed on the pages).\n\
             Find where each chapter (or part, or other major section) of the book starts in these pages, and its title as the book gives it. Skip front and back matter that is not a chapter, and sub-sections. Answer as a JSON object {{\"chapters\": [{{\"page\": PDF page, \"title\": title}}]}} in book order. Nothing else.\n",
            book_title(nb),
            last + 1 - first
        ));
        if !cap_allows(b.env, &b.settings, digest_split_estimate(last + 1 - first, &b.settings), now) {
            return Err("cap".to_string());
        }
        let greq = GeminiRequest {
            model: model.clone(),
            system: String::new(),
            parts,
            web_search: false,
            json_schema: Some(SPLIT_SCHEMA.to_string()),
            thinking: Some("minimal".to_string()),
            max_output_tokens: SPLIT_OUT_TOKENS,
        };
        let reply = ask_gemini(b.env, &work, &b.settings, &greq, "split", now)?;
        let Some(list) = parse_split(&reply) else { return Err("bad_answer: Gemini's list of chapters was unreadable".to_string()) };
        found.extend(list.into_iter().filter(|(p, _)| *p >= first && *p <= last));
        // (the pictures of this batch are not needed any more)
        for e in std::fs::read_dir(&work.dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("split-p") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        start = end;
    }
    found.sort_by_key(|(p, _)| *p);
    found.dedup_by_key(|(p, _)| *p);
    found.truncate(SPLIT_CHAPTERS_MAX);
    let found: Vec<(u32, String)> = found.into_iter().map(|(p, t)| (p, cut_chars(one_line(t.trim()).trim(), SPLIT_TITLE_MAX))).filter(|(_, t)| !t.is_empty()).collect();
    if found.len() < 2 {
        return Err("bad_answer: Gemini found no chapters".to_string());
    }
    // (on top of the file as it is now: an accept or discard the reader made meanwhile is not undone)
    let n_docs = doc_ix.len() as u32;
    save_merged(b.env, &mut b.digest, |d| {
        d.split = found.clone();
        d.split_accepted = false;
        if d.pages == 0 {
            d.pages = n_docs;
        }
    })
    .map_err(|e| format!("setup: {e}"))?;
    write_plan_file(b.env, nb.id.as_str(), &b.key, &b.plan, &b.digest, &b.settings);
    // The page listing them goes in before the page asked from; its numbers are those the pages have once it is in.
    let after = page_before(nb, at);
    let gone = doomed_pages(b.env, nb, "split");
    let pos = insertion_index(nb, &b.plan.doc_pages, after, &gone);
    let gone_ix: Vec<usize> = gone.iter().map(|g| g.0).collect();
    let (heading, intro) = (
        // TRANSLATORS: the title of the page that lists the chapters Gemini proposed (also the name of that page in the Index).
        tr("Proposed chapters"),
        // TRANSLATORS: the sentence under "Proposed chapters" on that page (about 1500 px wide, two or three lines): what to do with the list. "Use these chapters" and "Discard" are the buttons' names on the Ask sheet.
        tr("This is Gemini's guess at where the chapters start. On the Ask sheet, tap \u{201c}Use these chapters\u{201d} to make them named sections of this book, or \u{201c}Discard\u{201d}."),
    );
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(nb, &mut w, &mut h);
    let mut m = 1;
    let mut pages = Vec::new();
    for _ in 0..4 {
        let mut blocks = vec![Block::Heading(heading.to_string()), Block::Para(intro.to_string())];
        for (i, (p, t)) in found.iter().enumerate() {
            let at = index_of_pdf_page(&b.plan.doc_pages, *p).unwrap_or(0);
            blocks.push(list_item(i + 1, t, shifted_number(at, pos, m, &gone_ix), ""));
        }
        pages = typeset_pages_with(&blocks, w, h, dpi, &digest_footer);
        if pages.len() == m {
            break;
        }
        m = pages.len().max(1);
    }
    let mut k = 0;
    let inserts = crate::ai_job::pictures_to_inserts(&work.dir, &pages, (w, h), &mut k, after, heading, Vec::new()).map_err(|e| format!("setup: {e}"))?;
    let mut work = work;
    work.keep_pages = !inserts.is_empty();
    Ok(DigestOutcome::Pages { built, tag: "split".to_string(), inserts })
}

/// The digest key on the UI thread: the plan file's (the child wrote it, hashing the PDF if it had to). None when
/// the notebook has no plan file yet.
fn ui_key(env: &AiEnv, nb: &NotebookInfo) -> Option<String> {
    plan_file_load(&env.ai_dir, nb.id.as_str()).map(|p| p.key).filter(|k| !k.is_empty())
}

/// Sets or clears the plan file's `split = proposed` (the Ask sheet reads it, not the digest). Nothing without a plan file.
fn plan_set_split_proposed(env: &AiEnv, nb_id: &str, on: bool) {
    if let Some(mut p) = plan_file_load(&env.ai_dir, nb_id) {
        if p.split_proposed != on {
            p.split_proposed = on;
            if let Err(e) = plan_file_save(&env.ai_dir, nb_id, &p) {
                qlog!("digest: %s: plan file: %s", nb_id, e.as_str());
            }
        }
    }
    digest_plan_invalidate(nb_id);
}

/// "Use these chapters": writes each proposed chapter start as a named section on the book page it is, when that
/// page has no name yet, and marks the proposal accepted (from now on the planner uses it, and the names are
/// simply the reader's). Small files only, so the UI thread does it. Returns how many names it wrote. Nothing
/// is written when `nav.ini` cannot be read; the proposal then stays. The caller refreshes an open editor's
/// names (`nav_load`) and queues a plan-only run.
pub fn digest_accept_split(nb: &mut NotebookInfo, env: &AiEnv) -> Result<u32, String> {
    let nb_id = nb.id.as_str().to_string();
    let key = ui_key(env, nb).ok_or_else(|| "no proposal".to_string())?;
    let mut digest = digest_load(&env.ai_dir, &key);
    if digest.split.is_empty() || digest.split_accepted {
        return Ok(0);
    }
    let docs = document_pages(nb);
    let flags: Vec<bool> = nb.page_ids.iter().map(|p| docs.contains(p)).collect();
    let mut nav = Nav::default();
    nav_init(&mut nav);
    if nav_load(&nb_id, &mut nav) != 0 || !nav.writable {
        return Err("the page names cannot be read".to_string());
    }
    let mut written = 0;
    for (page, title) in &digest.split {
        let Some(at) = index_of_pdf_page(&flags, *page) else { continue };
        let pid = nb.page_ids[at];
        if nav_name(&nav, pid).is_empty() && !title.trim().is_empty() && nav_set_name(&mut nav, pid, title.trim()) == 0 {
            written += 1;
        }
    }
    if nav_save(&nb_id, &mut nav, nb) != 0 {
        return Err("the page names could not be saved".to_string());
    }
    digest.split_accepted = true;
    digest_save(&env.ai_dir, &digest)?;
    plan_set_split_proposed(env, &nb_id, false);
    Ok(written)
}

/// "Discard": drops the split proposal (and an accepted one's record), so the book is planned as before.
pub fn digest_discard_split(nb: &NotebookInfo, env: &AiEnv) -> Result<(), String> {
    let nb_id = nb.id.as_str();
    let key = ui_key(env, nb).ok_or_else(|| "no proposal".to_string())?;
    let mut digest = digest_load(&env.ai_dir, &key);
    digest.split.clear();
    digest.split_accepted = false;
    digest_save(&env.ai_dir, &digest)?;
    plan_set_split_proposed(env, nb_id, false);
    Ok(())
}

// ---- putting the pages into the notebook ----

/// The index the open page (`open`, a page id) has in `page_ids` after pages were deleted or added behind the
/// editor's back; `old_index` (held to the list) when the page is not there. The editor writes the open page's
/// strokes to the file of `page_ids[index]`, so a stale index would put them on a neighbour.
pub fn digest_open_index(page_ids: &[u32], open: u32, old_index: i32) -> i32 {
    match page_ids.iter().position(|&p| p == open) {
        Some(i) => i as i32,
        None => old_index.clamp(0, (page_ids.len() as i32 - 1).max(0)),
    }
}

thread_local! {
    /// The tag of the digest pages the last apply put in (`digest_take_landed`).
    static LANDED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The tag (`recap`, `outline` or `split`) of the pages `digest_apply_pending` last put in, once.
pub fn digest_take_landed() -> Option<String> {
    LANDED.with(|l| l.borrow_mut().take())
}

/// Puts the pages of the Pages result waiting for `nb` into it (`ai_apply_inserts`: template-role pictures
/// recorded as digest pages, an old page with the same tag and no ink replaced), then clears the result and the
/// pictures. Ok(0) with nothing waiting. A failure keeps the result, so the next open tries again.
pub fn digest_apply_pending(nb: &mut NotebookInfo, env: &AiEnv) -> Result<u32, String> {
    let nb_id = nb.id.as_str().to_string();
    let Some(DigestOutcome::Pages { tag, inserts, .. }) = digest_read_result(env, &nb_id) else { return Ok(0) };
    let added = crate::ai_job::ai_apply_inserts(nb, env, &inserts, Some(&tag))?;
    digest_clear_work(env, &nb_id);
    if added > 0 {
        LANDED.with(|l| *l.borrow_mut() = Some(tag));
    }
    Ok(added)
}

/// The toast for pages that went into the open notebook.
pub fn digest_added_message(tag: &str) -> String {
    match tag {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the recap of the book so far was added as a page just before the page the reader is on.
        "recap" => tr("Where was I? The recap is on the page before.").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the chapter outline was added as a page at the start of the book.
        "outline" => tr("The chapter outline is at the start of the book").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's proposed chapters were added as a page just before the page the reader is on.
        _ => tr("The proposed chapters are on the page before").to_string(),
    }
}

/// Removes what a finished digest job left (the result, the request unless another job is pending, the pictures).
fn digest_clear_work(env: &AiEnv, nb_id: &str) {
    if bg_pending(BgKind::Digest, nb_id) {
        return;
    }
    let _ = std::fs::remove_file(result_path(env, nb_id));
    let _ = std::fs::remove_file(request_path(env, nb_id));
    let _ = std::fs::remove_dir_all(work_dir(env, nb_id));
    let _ = std::fs::remove_dir_all(build_dir(env, nb_id));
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
    let key = read_key(&env.ai_dir).unwrap_or_default();
    let res = match req.kind {
        DigestKind::Upto => digest_build_upto(env, &nb, req.upto_pdf_page, now).map(|built| DigestOutcome::Done { built }),
        DigestKind::All => digest_build_explicit(env, &nb, u32::MAX, now).map(|built| DigestOutcome::Done { built }),
        DigestKind::AcceptSplit => digest_accept_split(&mut nb, env).and_then(|n| digest_build_upto(env, &nb, 0, now).map(|_| DigestOutcome::Done { built: n })),
        DigestKind::DiscardSplit => digest_discard_split(&nb, env).and_then(|_| digest_build_upto(env, &nb, 0, now).map(|_| DigestOutcome::Done { built: 0 })),
        kind => run_page_kind(env, &nb, kind, req.upto_pdf_page, !req.auto, now),
    };
    match res {
        Ok(o) => o,
        Err(e) if e == "offline" => DigestOutcome::Queued,
        Err(e) => DigestOutcome::Failed(cut_chars(&scrub(&e, &key), DETAIL_MAX + 16)),
    }
}

/// A Recap, Outline or Split run: the plan and the digest are loaded once, the chapters through `upto` are built,
/// then the page is made.
fn run_page_kind(env: &AiEnv, nb: &NotebookInfo, kind: DigestKind, upto: u32, explicit: bool, now: i64) -> Result<DigestOutcome, String> {
    if env.curl.is_empty() && !matches!(kind, DigestKind::Outline) {
        return Err("setup: GRIMOIRE_AI_CURL not set".to_string());
    }
    let key = digest_key(nb, env);
    let (_, settings, _) = ai_load_or_init(&env.ai_dir);
    let digest = digest_load(&env.ai_dir, &key);
    let plan = plan_for(env, nb, &digest, &settings);
    if !is_book(&plan.doc_pages, settings.digest_min_pages) {
        write_plan_file(env, nb.id.as_str(), &key, &plan, &digest, &settings);
        return Err("setup: this notebook is not a book".to_string());
    }
    let mut job = PageJob { env, nb, key, settings, digest, plan, explicit };
    // (the plan is there even when nothing else comes of the run)
    write_plan_file(env, nb.id.as_str(), &job.key, &job.plan, &job.digest, &job.settings);
    if job.digest.pdf.is_empty() {
        if let Some(rec) = nb_dir_of(nb).and_then(|d| source_record(&d)) {
            job.digest.pdf = format!("sha256:{}:{}", rec.sha256, rec.size);
        }
    }
    let out = match kind {
        DigestKind::Recap { at_page_id } => run_recap(&mut job, upto, at_page_id, now),
        DigestKind::Outline => run_outline(&mut job, upto, now),
        DigestKind::Split { at_page_id } => run_split(&mut job, upto, at_page_id, now),
        _ => Err("setup: not a page job".to_string()),
    };
    // (chapters built on the way are in the plan file's flags)
    write_plan_file(env, nb.id.as_str(), &job.key, &job.plan, &job.digest, &job.settings);
    out
}

/// The bgjob entry (run_job in the forked child): 0 done, 1 queued or failed, as for Ask.
pub fn digest_job_run(id: &str, ai_dir: &str) -> i32 {
    let env = AiEnv { ai_dir: PathBuf::from(ai_dir), curl: curl_from_env() };
    let outcome = digest_run(&env, id, wall_time());
    let ok = matches!(outcome, DigestOutcome::Done { .. } | DigestOutcome::Pages { .. });
    // A recap, outline or proposal that is paid for and not in the notebook yet is not overwritten by the result of
    // a later run (an Upto that followed it).
    if !matches!(outcome, DigestOutcome::Pages { .. }) && matches!(digest_read_result(&env, id), Some(DigestOutcome::Pages { .. })) {
        qlog!("digest: %s: a page made earlier is waiting; this run's result is not written over it", id);
        return if ok { 0 } else { 1 };
    }
    if digest_write_result(&env, id, &outcome) != 0 {
        qlog!("digest: cannot write the result for %s", id);
        return 1;
    }
    match &outcome {
        DigestOutcome::Done { built } => qlog!("digest: %s done, %d chapter(s)", id, *built as i32),
        DigestOutcome::Pages { tag, inserts, .. } => qlog!("digest: %s made %d page(s) (%s)", id, inserts.len() as i32, tag.as_str()),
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
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): a page the reader asked for (the recap, the outline, the proposed chapters) is made, but the notebook is not open, so it goes in when the reader opens it.
        DigestOutcome::Pages { .. } => tr("Digest: the page is ready, it goes in when you open the notebook").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini could not be reached; the request is kept and retried later.
        DigestOutcome::Queued => tr("Digest: no connection, will retry later").to_string(),
        DigestOutcome::Failed(m) => {
            let (key, detail) = m.split_once(':').map_or((m.as_str(), ""), |(k, d)| (k.trim(), d.trim()));
            if key == "cap" {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): this month's Gemini budget is used up, so no chapter was built.
                tr("Digest: monthly limit reached").to_string()
            } else if key == "full" {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the book's digest file has no room for another chapter (it is at its size limit), so nothing was built.
                tr("Digest: the digest file is full").to_string()
            } else {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): building the book digest failed; %s is a short English reason.
                cformat!(tr("Digest failed: %s"), if detail.is_empty() { key } else { detail })
            }
        }
    }
}

/// Whether the outcome of a job the app queued by itself says nothing: an automatic recap that failed or found the
/// monthly cap used up, and a background build (Upto) that only planned, found nothing to build, or found no connection
/// (it is retried when the Wi-Fi returns). The reader did not ask; only an explicit request (Build digest, a page kind
/// that is not automatic) is told.
fn digest_toast_silent(req: Option<&DigestRequest>, outcome: Option<&DigestOutcome>) -> bool {
    let (Some(req), Some(outcome)) = (req, outcome) else { return false };
    match outcome {
        DigestOutcome::Failed(_) => req.auto,
        DigestOutcome::Queued => req.auto || req.kind == DigestKind::Upto,
        DigestOutcome::Done { built: 0 } => req.kind == DigestKind::Upto,
        _ => false,
    }
}

/// The toast for the result of `nb_id`, read on the UI thread (empty for an automatic request's failure). A done or failed result is cleared with its
/// request and work files (unless another digest job of the notebook is pending, which needs them); a queued one
/// stays, with its request, for `digest_retry_queued`, and a Pages one with its pictures, for `digest_apply_pending`.
pub fn digest_finished_message(env: &AiEnv, nb_id: &str) -> String {
    let outcome = digest_read_result(env, nb_id);
    let silent = digest_toast_silent(digest_read_request(env, nb_id).as_ref(), outcome.as_ref());
    let msg = outcome.as_ref().map(digest_result_message).unwrap_or_else(|| {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the digest job ended without saying how; grimoire.log (a file name) has the reason.
        tr("Digest failed: see grimoire.log").to_string()
    });
    if !matches!(outcome, Some(DigestOutcome::Queued | DigestOutcome::Pages { .. })) {
        digest_clear_work(env, nb_id);
    }
    if silent { String::new() } else { msg }
}

/// `poll_jobs`' end of a digest job: one toast, then the result files are cleared unless it is queued. A job that
/// made pages has them put into the notebook now when it is the one open (and nothing is under way), else they
/// wait for a quiet moment or the notebook's next open.
pub fn digest_job_finished(a: &mut App, nb_id: &str) {
    let env = crate::ai_job::ai_env();
    // (the job wrote a new plan file: the page-turn hook reads it again)
    digest_plan_invalidate(nb_id);
    if let Some(DigestOutcome::Pages { tag, .. }) = digest_read_result(&env, nb_id) {
        let msg = match crate::editor::editor_ask_apply(a, nb_id) {
            Some(Ok(n)) if n > 0 => {
                digest_take_landed();
                digest_added_message(&tag)
            }
            Some(Ok(_)) => {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the page the digest made could not be used (its picture was gone), so none was added.
                tr("Digest: no page was added").to_string()
            }
            Some(Err(e)) => {
                qlog!("digest: could not add the page: %s", e.as_str());
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): a page the digest made could not be put into the notebook (the storage may be full); it is kept and tried again when the notebook is opened.
                tr("Digest: couldn't add the page, will retry").to_string()
            }
            // (open but busy: the editor puts it in at the next quiet moment, and says so then)
            None if crate::editor::editor_has_open(a, nb_id) => return,
            None => digest_finished_message(&env, nb_id),
        };
        app_toast(a, &msg, 6000);
        return;
    }
    // (a background run that only planned, found nothing to build or no connection says nothing: see `digest_toast_silent`)
    let msg = digest_finished_message(&env, nb_id);
    if !msg.is_empty() {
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
    /// The book's own switch `auto = off` in its digest file (read when the plan loads; false with no plan yet).
    auto_off: bool,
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
    digest_note_page_at(nb, index, wall_time());
}

/// `digest_note_page` with the time given (the reading position is kept every `POS_EVERY_S` seconds).
pub fn digest_note_page_at(nb: &NotebookInfo, index: i32, now: i64) {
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
            e.auto_off = e.plan.as_ref().is_some_and(|p| !p.key.is_empty() && crate::digest::digest_auto_off_at(&e.ai_dir, &p.key));
            e.plan_loaded = true;
        }
        let Some(plan) = e.plan.as_ref() else {
            if e.planned {
                return None;
            }
            e.planned = true;
            return Some(0);
        };
        if !plan.book || e.auto_off {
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
        if !digest_queue(&env, &DigestRequest { nb_id: id.to_string(), kind: DigestKind::Upto, upto_pdf_page: upto, auto: false }) {
            // (refused, say for a page made earlier that waits to go in: asked again at a later turn)
            NOTES.with(|n| {
                if let Some(e) = n.borrow_mut().get_mut(id) {
                    if upto == 0 {
                        e.planned = false;
                    } else {
                        e.queued_upto = 0;
                    }
                }
            });
        }
    }
    // The reading position is kept now and then while a book is read, so an app that is killed still leaves a
    // recent time (a notebook counts once it has been opened, `digest_open_check`: not before the open decided on a recap).
    let due = !fresh && POS.with(|p| p.borrow().get(id).is_some_and(|&t| now - t >= POS_EVERY_S));
    if due {
        if let Some(&pid) = usize::try_from(index).ok().and_then(|i| nb.page_ids.get(i)) {
            let env = crate::ai_job::ai_env();
            POS.with(|p| p.borrow_mut().insert(id.to_string(), now));
            if let Err(e) = reading_save(&env.ai_dir, id, &ReadingPos { last_read: now, page_id: pid }) {
                qlog!("digest: %s: reading position: %s", id, e.as_str());
            }
        }
    }
}

/// Whether the book (the PDF of `nb`) has its own automatic digest switched off (`auto = off` in its digest file).
/// UI-thread safe: the key is the plan file's, and only the top of the digest file is read. False with no plan file.
pub fn digest_auto_off(env: &AiEnv, nb: &NotebookInfo) -> bool {
    ui_key(env, nb).is_some_and(|k| crate::digest::digest_auto_off_at(&env.ai_dir, &k))
}

/// Turns the automatic digest of the book on or off (the digest file's `auto` key, shared by the notebooks of one
/// PDF). The page-turn hook reads it again at the next turn and forgets what it queued. Err("no plan") without a
/// plan file (no key yet); refuses a digest file that is too big or cannot be read (saving the empty digest
/// `digest_load` gives for it would destroy it).
pub fn digest_set_auto(env: &AiEnv, nb: &NotebookInfo, on: bool) -> Result<(), String> {
    let key = ui_key(env, nb).ok_or_else(|| "no plan".to_string())?;
    let path = digest_path(&env.ai_dir, &key);
    let exists = std::fs::symlink_metadata(&path).is_ok();
    let mut read = None;
    if exists {
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > DIGEST_MAX as u64) {
            return Err("too big".to_string());
        }
        read = crate::util::read_file_max(&path.to_string_lossy(), DIGEST_MAX + 1);
        if read.is_none() {
            return Err("unreadable".to_string());
        }
    }
    let mut d = match read {
        Some(bytes) => crate::digest::digest_from_bytes(&key, &bytes),
        None => Digest::new(&key),
    };
    d.auto_off = !on;
    digest_save(&env.ai_dir, &d)?;
    NOTES.with(|n| {
        if let Some(e) = n.borrow_mut().get_mut(nb.id.as_str()) {
            e.plan_loaded = false;
            e.queued_upto = 0;
            e.planned = false;
        }
    });
    Ok(())
}

/// How often the reading position is written while a book is open.
const POS_EVERY_S: i64 = 600;

thread_local! {
    /// The books opened this session whose reading position is kept: notebook id -> when it was last written.
    static POS: std::cell::RefCell<std::collections::HashMap<String, i64>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The notebook was left (closed) on page `index`: its reading position is written, when it is a book being kept.
pub fn digest_leave(nb: &NotebookInfo, index: i32, now: i64) {
    let id = nb.id.as_str();
    if POS.with(|p| p.borrow_mut().remove(id)).is_none() {
        return;
    }
    let Some(&pid) = usize::try_from(index).ok().and_then(|i| nb.page_ids.get(i)) else { return };
    let env = crate::ai_job::ai_env();
    if let Err(e) = reading_save(&env.ai_dir, id, &ReadingPos { last_read: now, page_id: pid }) {
        qlog!("digest: %s: reading position: %s", id, e.as_str());
    }
}

/// The recap a notebook that has just been opened at page `index` asks for, if any: it is a book (`book`), AI is
/// available, `digest_auto` is on, `recap_after_days` is more than 0 and that many days have passed since
/// `last_read`, and the page is past the first chapter. Its request builds the chapters before the page's.
fn digest_auto_recap(nb: &NotebookInfo, index: i32, env: &AiEnv, settings: &crate::ai_presets::AiSettings, book: bool, last_read: Option<i64>, now: i64) -> Option<DigestRequest> {
    let last = last_read?;
    if !book || !settings.digest_auto || settings.recap_after_days == 0 || !crate::ai_job::ai_available(env) {
        return None;
    }
    if now.saturating_sub(last) < settings.recap_after_days as i64 * 86400 {
        return None;
    }
    let at_page_id = *usize::try_from(index).ok().and_then(|i| nb.page_ids.get(i))?;
    let upto = digest_ask_upto(nb, index, &env.ai_dir);
    // fork: Digest: the book's switch is looked at last, so its file is read only when a recap would be queued
    if upto == 0 || digest_auto_off(env, nb) {
        return None;
    }
    (upto > 0).then(|| DigestRequest { nb_id: nb.id.as_str().to_string(), kind: DigestKind::Recap { at_page_id }, upto_pdf_page: upto, auto: true })
}

/// A notebook has just been opened at page `index` (`ask_on_open`): the automatic recap is queued when the book was
/// last read `recap_after_days` or more ago (see `digest_auto_recap`), then the reading position is set to now, and
/// kept while the book is open. With no earlier position (the first open after install) there is no recap. Returns
/// the request that was queued. Settings and two small files are read; the work is the job's.
pub fn digest_open_check(nb: &NotebookInfo, index: i32, env: &AiEnv, now: i64) -> Option<DigestRequest> {
    let id = nb.id.as_str();
    if !id_ok(id) || !crate::ai_job::ai_available(env) {
        return None;
    }
    let (_, settings, _) = ai_load_or_init(&env.ai_dir);
    let docs = document_pages(nb); // (once: it reads bg/pages.ini)
    let book = nb.page_ids.iter().filter(|p| docs.contains(p)).count() >= settings.digest_min_pages as usize;
    let before = reading_load(&env.ai_dir, id).map(|r| r.last_read);
    let want = digest_auto_recap(nb, index, env, &settings, book, before, now);
    if book {
        if let Some(&pid) = usize::try_from(index).ok().and_then(|i| nb.page_ids.get(i)) {
            if let Err(e) = reading_save(&env.ai_dir, id, &ReadingPos { last_read: now, page_id: pid }) {
                qlog!("digest: %s: reading position: %s", id, e.as_str());
            }
            POS.with(|p| p.borrow_mut().insert(id.to_string(), now));
        }
    }
    want.filter(|r| digest_queue(env, r))
}

/// Forgets everything the page-turn hook knows (what a new session starts with): tests, and a changed AI folder.
pub fn digest_note_reset() {
    NOTES.with(|n| n.borrow_mut().clear());
    LAST_NOTE.with(|l| l.borrow_mut().clear());
    POS.with(|p| p.borrow_mut().clear());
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
            let missing: Vec<&(u32, u32, bool, String)> = p.chapters.iter().filter(|c| c.0 >= 1 && c.1 >= c.0 && c.1 <= upto_pdf_page && !c.2).collect();
            (missing.len() as u32, missing.iter().map(|c| c.1.saturating_add(1) - c.0).fold(0u32, u32::saturating_add))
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

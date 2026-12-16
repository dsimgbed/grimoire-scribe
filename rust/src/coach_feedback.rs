//! fork: Coach (docs/superpowers/specs/2026-12-15-coach-feedback-to-scribe-design.md §5): a study
//! coach's remarks come back as a small JSON file under a destination's `to-kindle/feedback/`. This is
//! the pure part: parse and validate such a file. Nothing here reads the network or the disk, and a
//! file that breaks any rule is refused as a whole (an `Err` that names the rule), never half-read.

use crate::prelude::*;
use crate::zotero_bridge::{jint, jstr_strict, jtok, parse_json};

/// A feedback file is at most this big (256 KB).
pub const FEEDBACK_MAX_BYTES: u64 = 262_144;
/// At most this many remarks per file.
pub const REMARKS_MAX: usize = 20;
/// A remark's heading, in characters.
pub const HEADING_MAX: usize = 160;
/// A remark's body, in characters.
pub const BODY_MAX: usize = 4000;

/// The only `schema` this reads. (`.grimoire.json` stays at schema 1 too.)
const SCHEMA: i32 = 1;
/// A UTF-8 character is at most 4 bytes: the byte cap the tokenizer gets before the character cap is checked.
const UTF8_MAX: usize = 4;

/// One remark: where it points and what it says. `box_k` is `[x0, y0, x1, y1]` on the same 0..=1000
/// scale Ask's marks use.
#[derive(Debug, Clone, PartialEq)]
pub struct Remark {
    /// 1-based page in the PDF the coach read
    pub page: u32,
    /// the notebook page's stable id
    pub page_id: u32,
    pub box_k: [u16; 4],
    pub quote: String,
    pub heading: String,
    pub body_md: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Feedback {
    pub notebook_id: String,
    pub notebook: String,
    pub sent_at: String,
    /// the notebook's page ids, in the order they had when it was sent
    pub page_order: Vec<u32>,
    pub title: String,
    pub remarks: Vec<Remark>,
}

/// `[ymin, xmin, ymax, xmax]` (the coach's order, as in `ocr.json`'s `box_2d`) to `[xmin, ymin, xmax, ymax]`.
/// None unless every value is in 0..=1000 and each min is below its max.
pub fn box_to_k(b: [i64; 4]) -> Option<[u16; 4]> {
    let [ymin, xmin, ymax, xmax] = b;
    if b.iter().any(|v| !(0..=1000).contains(v)) || ymin >= ymax || xmin >= xmax {
        return None;
    }
    Some([xmin as u16, ymin as u16, xmax as u16, ymax as u16])
}

/// Whether `rel` (a path under a destination's fetch folder) is a feedback file waiting to be
/// fetched: `feedback/<name>.feedback.json` (the suffix in any case), directly in `feedback/` and
/// not under `done/`.
pub fn is_feedback_blob(rel: &str) -> bool {
    const SUFFIX: &str = ".feedback.json";
    let Some(name) = rel.strip_prefix("feedback/") else { return false };
    name.len() > SUFFIX.len()
        && !name.contains('/')
        && name.as_bytes()[name.len() - SUFFIX.len()..].eq_ignore_ascii_case(SUFFIX.as_bytes())
}

/// The id check `answers_path` (ai_answers.rs) makes: the id becomes a file name, so no separator,
/// no `..`, no NUL, and not empty.
fn notebook_id_ok(id: &str) -> bool {
    !(id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") || id.contains('\0'))
}

/// A string field of at most `max_chars` characters. Missing, not a string, NUL inside or too long: None.
fn text(bytes: &[u8], toks: &[JsonTok], obj: i32, key: &str, max_chars: usize) -> Option<String> {
    let s = jstr_strict(bytes, toks, obj, key, max_chars.saturating_mul(UTF8_MAX))?;
    (s.chars().count() <= max_chars).then_some(s)
}

/// A whole number from 0 to `u32::MAX`, read from the token's own digits (an `i32` read would clamp). Not a
/// number, a sign, a fraction, an exponent or out of range: None. (The Python side writes plain ints.)
fn u32_tok(bytes: &[u8], tok: &JsonTok) -> Option<u32> {
    if tok.type_ != JsonType::Number {
        return None;
    }
    let s = std::str::from_utf8(bytes.get(tok.start as usize..tok.end as usize)?).ok()?;
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

/// A non-negative integer field, strictly (see `u32_tok`).
fn uint(bytes: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<u32> {
    u32_tok(bytes, jtok(bytes, toks, obj, key)?.1)
}

/// The `i`-th value of the array at token `arr`, when it is an item of type `want`.
fn item(toks: &[JsonTok], arr: i32, i: i32, want: JsonType) -> Option<i32> {
    let at = json_item(toks, arr, i);
    (at >= 0 && toks.get(at as usize)?.type_ == want).then_some(at)
}

fn remark_parse(bytes: &[u8], toks: &[JsonTok], obj: i32, n: usize) -> Result<Remark, String> {
    let bad = |what: &str| format!("remark {n}: {what}");
    let page = uint(bytes, toks, obj, "page").filter(|p| *p >= 1).ok_or_else(|| bad("page must be a whole number from 1"))?;
    let page_id = uint(bytes, toks, obj, "page_id").ok_or_else(|| bad("page_id must be a whole number"))?;
    let (arr, at) = jtok(bytes, toks, obj, "box").ok_or_else(|| bad("box is missing"))?;
    if at.type_ != JsonType::Array || at.size != 4 {
        return Err(bad("box must be 4 numbers [ymin, xmin, ymax, xmax]"));
    }
    let mut b = [0i64; 4];
    for (i, v) in b.iter_mut().enumerate() {
        let t = item(toks, arr, i as i32, JsonType::Number).ok_or_else(|| bad("box must be 4 whole numbers"))?;
        let mut x = 0;
        if !json_int(bytes, &toks[t as usize], &mut x) {
            return Err(bad("box must be 4 whole numbers"));
        }
        *v = x as i64;
    }
    let box_k = box_to_k(b).ok_or_else(|| bad("box must be within 0..1000 with ymin < ymax and xmin < xmax"))?;
    let quote = text(bytes, toks, obj, "quote", usize::MAX / UTF8_MAX).ok_or_else(|| bad("quote must be text"))?;
    let heading = text(bytes, toks, obj, "heading", HEADING_MAX).ok_or_else(|| bad("heading must be text of at most 160 characters"))?;
    let body_md = text(bytes, toks, obj, "body_md", BODY_MAX).ok_or_else(|| bad("body_md must be text of at most 4000 characters"))?;
    Ok(Remark { page, page_id, box_k, quote, heading, body_md })
}

/// Parses and validates a feedback file. Any broken rule refuses the whole file.
pub fn feedback_parse(bytes: &[u8]) -> Result<Feedback, String> {
    if bytes.len() as u64 > FEEDBACK_MAX_BYTES {
        return Err(format!("feedback file is over {FEEDBACK_MAX_BYTES} bytes"));
    }
    let (toks, n) = parse_json(bytes).ok_or("feedback file is not valid JSON")?;
    let toks = &toks[..n.max(0) as usize];
    if toks.first().map(|t| t.type_) != Some(JsonType::Object) {
        return Err("feedback file is not a JSON object".into());
    }
    if jint(bytes, toks, 0, "schema") != Some(SCHEMA) {
        return Err("feedback file has an unknown schema (expected 1)".into());
    }
    let notebook_id = text(bytes, toks, 0, "notebook_id", 256).filter(|id| notebook_id_ok(id)).ok_or("notebook_id is missing or not a safe id")?;
    let notebook = text(bytes, toks, 0, "notebook", 1024).unwrap_or_default();
    let sent_at = text(bytes, toks, 0, "sent_at", 64).unwrap_or_default();
    let title = text(bytes, toks, 0, "title", 1024).unwrap_or_default();

    let (po, at) = jtok(bytes, toks, 0, "page_order").ok_or("page_order is missing")?;
    if at.type_ != JsonType::Array {
        return Err("page_order must be a list".into());
    }
    let mut page_order = Vec::with_capacity(at.size.max(0) as usize);
    for i in 0..at.size {
        let t = item(toks, po, i, JsonType::Number).ok_or("page_order must hold whole numbers")?;
        page_order.push(u32_tok(bytes, &toks[t as usize]).ok_or("page_order must hold whole numbers")?);
    }

    let (rs, at) = jtok(bytes, toks, 0, "remarks").ok_or("remarks is missing")?;
    if at.type_ != JsonType::Array {
        return Err("remarks must be a list".into());
    }
    if at.size as usize > REMARKS_MAX {
        return Err(format!("feedback file has more than {REMARKS_MAX} remarks"));
    }
    let mut remarks = Vec::with_capacity(at.size.max(0) as usize);
    for i in 0..at.size {
        let t = item(toks, rs, i, JsonType::Object).ok_or_else(|| format!("remark {}: not an object", i + 1))?;
        remarks.push(remark_parse(bytes, toks, t, i as usize + 1)?);
    }
    Ok(Feedback { notebook_id, notebook, sent_at, page_order, title, remarks })
}

// ---- the store ----
//
// `<send_dir>/feedback/`: `pending/<nb_id>-<stamp>.result` (+ `pending/<nb_id>-<stamp>/` with the PNGs) is a
// fetched file's pages, prepared and waiting for the notebook to be open to take them; `marks/<nb_id>/<stamp>.ini`
// is one applied file's badges, an Ask-style answer state kept apart from Ask's own `answers/<nb_id>.ini` (a
// feedback file's numbers restart at 1, so they could not share one). Every write is atomic.

use crate::ai_answers::{answers_load_file, answers_save_file, NotebookAnswers};
use crate::ai_job::{apply_inserts_into, items_parse, items_text, PendingInsert};
use std::path::{Path, PathBuf};

/// A queued file is at most this big (the `.result` it is read from).
const QUEUE_MAX: usize = 1 << 20;
/// At most this many inserts are read from one queued file.
const INSERTS_MAX: usize = 1000;
/// At most this many page ids are read from a queued file's `order`.
const ORDER_MAX: usize = 100_000;

/// A feedback file prepared and waiting to be put into its notebook.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    /// the feedback file's UTC stamp (`yyyymmddThhmmss`): names the queue entry and its marks, and orders the queue
    pub stamp: String,
    pub nb_id: String,
    /// the notebook's name as the file gave it
    pub notebook: String,
    /// the page ids in the order the file says they had
    pub page_order: Vec<u32>,
    /// the pages to insert; the PNGs are in `pending/<nb_id>-<stamp>/`
    pub inserts: Vec<PendingInsert>,
    /// how many remarks the file had
    pub remarks: u32,
}

/// `<send_dir>/feedback`.
pub fn feedback_dir(send_dir: &Path) -> PathBuf {
    send_dir.join("feedback")
}

/// A notebook id or a stamp becomes part of a path: no empty, `.` or `..`, no separator, no `..` inside, no
/// control character (as `answers_path` refuses an id).
fn path_part_ok(s: &str) -> bool {
    !(s.is_empty() || s == "." || s.contains('/') || s.contains('\\') || s.contains("..") || s.chars().any(char::is_control))
}

fn queue_base(nb_id: &str, stamp: &str) -> Option<String> {
    (path_part_ok(nb_id) && path_part_ok(stamp)).then(|| format!("{nb_id}-{stamp}"))
}

/// A value on one line: a control character (a line break) becomes a space.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn kv(out: &mut String, k: &str, v: &str) {
    out.push_str(k);
    out.push_str(" = ");
    out.push_str(&one_line(v));
    out.push('\n');
}

/// Queues `q` (its `.result` file, written atomically; the PNGs it names are the caller's to have put in place).
/// 0 on success, -1 on a bad notebook id or stamp or a failed write.
pub fn queue_write(dir: &Path, q: &Queued) -> i32 {
    let Some(base) = queue_base(&q.nb_id, &q.stamp) else { return -1 };
    let pending = dir.join("pending");
    if crate::util::mkdir_p(&pending.to_string_lossy()) != 0 {
        return -1;
    }
    let mut out = String::new();
    kv(&mut out, "nb", &q.nb_id);
    kv(&mut out, "stamp", &q.stamp);
    kv(&mut out, "notebook", &q.notebook);
    kv(&mut out, "remarks", &q.remarks.to_string());
    kv(&mut out, "order", &q.page_order.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    kv(&mut out, "inserts", &q.inserts.len().to_string());
    for (i, ins) in q.inserts.iter().enumerate() {
        kv(&mut out, &format!("insert.{i}.after"), &ins.after_page_id.to_string());
        kv(&mut out, &format!("insert.{i}.png"), &ins.png.to_string_lossy());
        kv(&mut out, &format!("insert.{i}.name"), &ins.name);
        kv(&mut out, &format!("insert.{i}.items"), &items_text(&ins.items));
        if let Some(k) = ins.bg_key {
            kv(&mut out, &format!("insert.{i}.key"), &format!("{k:x}"));
        }
    }
    crate::util::write_file_atomic(&pending.join(format!("{base}.result")).to_string_lossy(), out.as_bytes())
}

/// One `.result` file read back. None: unreadable, or not this notebook's, or not this stamp's.
fn queue_read(path: &Path, nb_id: &str, stamp: &str) -> Option<Queued> {
    let bytes = crate::util::read_file_max(&path.to_string_lossy(), QUEUE_MAX)?;
    let text = String::from_utf8_lossy(&bytes);
    let kv: Vec<(&str, &str)> = text.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim(), v.trim()))).collect();
    let get = |k: &str| kv.iter().rev().find(|(key, _)| *key == k).map_or("", |(_, v)| *v);
    if get("nb") != nb_id || get("stamp") != stamp {
        return None;
    }
    let mut inserts = Vec::new();
    for i in 0..get("inserts").parse::<usize>().unwrap_or(0).min(INSERTS_MAX) {
        let (Ok(after), png) = (get(&format!("insert.{i}.after")).parse::<u32>(), get(&format!("insert.{i}.png"))) else { continue };
        if png.is_empty() {
            continue;
        }
        inserts.push(PendingInsert {
            after_page_id: after,
            png: PathBuf::from(png),
            name: get(&format!("insert.{i}.name")).to_string(),
            bg_key: u64::from_str_radix(get(&format!("insert.{i}.key")), 16).ok(),
            items: items_parse(get(&format!("insert.{i}.items"))),
        });
    }
    let page_order = get("order").split(',').filter_map(|t| t.trim().parse::<u32>().ok()).take(ORDER_MAX).collect();
    Some(Queued { stamp: stamp.to_string(), nb_id: nb_id.to_string(), notebook: get("notebook").to_string(), page_order, inserts, remarks: get("remarks").parse().unwrap_or(0) })
}

/// The files queued for `nb_id`, oldest first (by stamp). An unreadable one is left out.
pub fn queue_list(dir: &Path, nb_id: &str) -> Vec<Queued> {
    if !path_part_ok(nb_id) {
        return Vec::new();
    }
    let Ok(rd) = std::fs::read_dir(dir.join("pending")) else { return Vec::new() };
    let prefix = format!("{nb_id}-");
    let mut out: Vec<Queued> = rd
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            let stamp = name.strip_prefix(&prefix)?.strip_suffix(".result")?;
            if !path_part_ok(stamp) {
                return None;
            }
            queue_read(&e.path(), nb_id, stamp)
        })
        .collect();
    out.sort_by(|a, b| a.stamp.cmp(&b.stamp));
    out
}

/// Takes `q` out of the queue: its `.result` file and its PNG dir. What is not there is no error.
pub fn queue_drop(dir: &Path, q: &Queued) {
    let Some(base) = queue_base(&q.nb_id, &q.stamp) else { return };
    let pending = dir.join("pending");
    let _ = std::fs::remove_file(pending.join(format!("{base}.result")));
    let _ = std::fs::remove_dir_all(pending.join(&base));
}

fn marks_dir(dir: &Path, nb_id: &str) -> Option<PathBuf> {
    path_part_ok(nb_id).then(|| dir.join("marks").join(nb_id))
}

/// Every applied feedback file's state for `nb_id` (`marks/<nb_id>/*.ini`), oldest stamp first.
pub fn marks_all(dir: &Path, nb_id: &str) -> Vec<NotebookAnswers> {
    let Some(md) = marks_dir(dir, nb_id) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(md) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ini")).collect();
    files.sort();
    files.iter().map(|p| answers_load_file(p)).collect()
}

/// Saves the state of the feedback file `stamp` for `nb_id` (`marks/<nb_id>/<stamp>.ini`), atomically. 0 on
/// success, -1 on a bad id or stamp or a failed write.
pub fn marks_save(dir: &Path, nb_id: &str, stamp: &str, a: &NotebookAnswers) -> i32 {
    let (Some(md), true) = (marks_dir(dir, nb_id), path_part_ok(stamp)) else { return -1 };
    answers_save_file(&md.join(format!("{stamp}.ini")), a)
}

/// The ids of `nb`'s pages whose paper is a picture a feedback page was given (fork: Coach). Reads the marks
/// files once; none means no page is stat-ed. Ask and the digest treat these like their own answer pages: the
/// coach's words, not the reader's ink.
pub fn feedback_page_ids(nb: &NotebookInfo, dir: &Path) -> std::collections::HashSet<u32> {
    let pics: std::collections::HashSet<u32> = marks_all(dir, nb.id.as_str()).into_iter().flat_map(|a| a.pictures).collect();
    let mut out = std::collections::HashSet::new();
    if pics.is_empty() {
        return out;
    }
    for (i, &pid) in nb.page_ids.iter().enumerate() {
        let paper = store_page_paper(nb, i as i32);
        if paper_is_image(paper) && !paper_is_document(paper) && pics.contains(&paper_image_id(paper)) {
            out.insert(pid);
        }
    }
    out
}

/// Whether picture `image_id` (a `bg/<id>.png`) is one a feedback page was given.
pub fn is_feedback_picture(dir: &Path, nb_id: &str, image_id: u32) -> bool {
    marks_all(dir, nb_id).iter().any(|a| a.pictures.contains(&image_id))
}

// ---- putting a queued file into its notebook ----

/// `<send_dir>/feedback` of this device (`send_env`: what Send and Fetch use).
pub fn feedback_store_dir() -> PathBuf {
    feedback_dir(&crate::send_job::send_env().send_dir)
}

/// Where the page of a remark goes when the page it points at is `after`: that page when `nb` still has it, else
/// the nearest page before it in the file's `page_order` that `nb` still has, else `u32::MAX` (the end of the
/// notebook: `apply_inserts` puts an insert after a page it cannot find at the end). The bool is whether it
/// moved: such a remark has lost its page, so it has no mark.
fn feedback_anchor(nb: &NotebookInfo, order: &[u32], after: u32) -> (u32, bool) {
    if nb.page_ids.contains(&after) {
        return (after, false);
    }
    let anchor = order.iter().position(|&p| p == after).and_then(|i| order[..i].iter().rev().find(|p| nb.page_ids.contains(p)).copied()).unwrap_or(u32::MAX);
    (anchor, true)
}

/// Puts every file queued for `nb` into it, oldest stamp first (`queue_list`): the pages of each go after the page
/// their remarks point at (`feedback_anchor`), as picture pages like Ask's (`apply_inserts_into`), the marks are
/// saved as that file's own (`marks_save`), and only then is the entry taken out of the queue. Returns how many
/// pages went in and the error that stopped the run, if one did; what was done stays done. A file that goes in
/// again after a crash adds no page twice (a page already on its picture is its page). The notebook may be open:
/// `nb` is its info (the page list, names and last page are written; the editor reads them again).
/// An entry that says it had remarks but holds no page (a damaged queue file) is left where it is, never dropped.
pub fn feedback_apply_counted(nb: &mut NotebookInfo, dir: &Path) -> (u32, Option<String>) {
    let queue = queue_list(dir, nb.id.as_str());
    feedback_apply_queued(nb, dir, &queue)
}

/// `feedback_apply_counted` for a queue the caller has already listed (`queue_list(dir, nb.id)`).
pub fn feedback_apply_queued(nb: &mut NotebookInfo, dir: &Path, queue: &[Queued]) -> (u32, Option<String>) {
    let nb_id = nb.id.as_str().to_string();
    let mut total = 0u32;
    for q in queue {
        if q.inserts.is_empty() && q.remarks > 0 {
            qlog!("coach: feedback %s of %s has %d remarks but no readable page; left in the queue", q.stamp.as_str(), nb_id.as_str(), q.remarks as i32);
            continue;
        }
        let inserts: Vec<PendingInsert> = q
            .inserts
            .iter()
            .map(|ins| {
                let (after, moved) = feedback_anchor(nb, &q.page_order, ins.after_page_id);
                // (a remark whose page is gone is not shown: it has no mark to number)
                PendingInsert { after_page_id: after, items: if moved { Vec::new() } else { ins.items.clone() }, ..ins.clone() }
            })
            .collect();
        let mut state = NotebookAnswers::default();
        let (added, failure) = match apply_inserts_into(nb, &mut state, &inserts) {
            Ok(r) => r,
            Err(e) => return (total, Some(e)),
        };
        total += added;
        // (also after a failure: the pages that did go in are known as feedback pages, and a later run rebuilds the state)
        let saved = marks_save(dir, &nb_id, &q.stamp, &state) == 0;
        if let Some(e) = failure {
            return (total, Some(e));
        }
        if !saved {
            return (total, Some("cannot save the feedback marks".to_string()));
        }
        queue_drop(dir, q);
    }
    (total, None)
}

/// `feedback_apply_counted` as a Result: the pages added, or the error that stopped it.
pub fn feedback_apply(nb: &mut NotebookInfo, dir: &Path) -> Result<u32, String> {
    match feedback_apply_counted(nb, dir) {
        (n, None) => Ok(n),
        (_, Some(e)) => Err(e),
    }
}

// ---- preparing a fetched file ----
//
// What Fetch does with a file it downloaded: the remarks become answer-page pictures (Ask's typesetter), left in
// the queue for the notebook to take when it is next open (the UI applies them; this runs in the fetch child).

use crate::ai_answers::{strip_undrawable, typeset_pages_with, Block, MarkItem};
use crate::ai_job::{ai_marks_blocks, pictures_to_inserts, AnswerItem};

/// The footer of a feedback page: `n` of `total` pages of one file's remarks on one marked page.
pub fn feedback_footer(n: usize, total: usize) -> String {
    // TRANSLATORS: footer of a typeset coach feedback page, centred at 37 px in a 1500 px line: the page
    // number and the page count (the first %d is the page, the second the count), e.g. "Coach feedback · 2/3".
    cformat!(tr("Coach feedback · %d/%d"), n as i32, total as i32)
}

/// The heading and page name of a file that gave no title.
const DEFAULT_TITLE: &str = "Coach feedback";
/// A page's name is the file's title cut to this many characters (Ask cuts its labels the same).
const NAME_MAX: usize = 60;

/// Typesets `fb` into pictures and lists them as inserts. The remarks are grouped by page, the pages in
/// `page_order` order (a page the order does not list goes after them, in the file's order), numbered 1..n across
/// the file, and within a page in the file's order. Each group is one answer page's worth of blocks (a heading
/// with the file's title, then Ask's block per remark), put after its page; a group that needs more pages makes
/// `name (2)`, ... after the first, and only the first carries the group's marks. The marks' `answer_page_id` is
/// 0: it is set when the page goes in. The PNGs are written to `<dir>/pending/<nb_id>-<stamp>/`, made afresh.
/// `size` and `dpi` are the notebook's page size and dpi. A file with no remarks, or a notebook id or stamp that
/// is no path part, is an `Err` (and nothing is made).
pub fn feedback_prepare(dir: &Path, fb: &Feedback, stamp: &str, size: (i32, i32), dpi: f32) -> Result<Queued, String> {
    if fb.remarks.is_empty() {
        return Err("feedback file has no remarks".into());
    }
    let base = queue_base(&fb.notebook_id, stamp).ok_or("notebook id or stamp is not a safe name")?;
    // the pages with remarks: those of `page_order` first (in its order), then the others as they come
    let mut pages: Vec<u32> = Vec::new();
    for &p in &fb.page_order {
        if !pages.contains(&p) && fb.remarks.iter().any(|r| r.page_id == p) {
            pages.push(p);
        }
    }
    for r in &fb.remarks {
        if !pages.contains(&r.page_id) {
            pages.push(r.page_id);
        }
    }
    let title = strip_undrawable(fb.title.trim());
    let title = if title.is_empty() { DEFAULT_TITLE.to_string() } else { title };
    let name: String = title.chars().take(NAME_MAX).collect();

    let work = dir.join("pending").join(base);
    let _ = std::fs::remove_dir_all(&work);
    if crate::util::mkdir_p(&work.to_string_lossy()) != 0 {
        return Err("cannot make the feedback folder".into());
    }
    let made = (|| {
        let (mut n, mut k) = (1u32, 0u32);
        let mut inserts = Vec::new();
        for page in pages {
            let (mut shown, mut marks) = (Vec::new(), Vec::new());
            for r in fb.remarks.iter().filter(|r| r.page_id == page) {
                shown.push(AnswerItem { n, question: r.heading.clone(), quote: r.quote.clone(), answer: r.body_md.clone(), source_kind: String::new() });
                marks.push(MarkItem { n, page_id: page, box_k: r.box_k, answer_page_id: 0, quote: strip_undrawable(&r.quote) });
                n += 1;
            }
            let mut blocks = vec![Block::Heading(title.clone())];
            blocks.extend(ai_marks_blocks(&shown, &[], &[]));
            let typeset = typeset_pages_with(&blocks, size.0, size.1, dpi, &feedback_footer);
            inserts.extend(pictures_to_inserts(&work, &typeset, size, &mut k, page, &name, marks)?);
        }
        Ok::<_, String>(inserts)
    })();
    match made {
        Ok(inserts) => Ok(Queued { stamp: stamp.to_string(), nb_id: fb.notebook_id.clone(), notebook: fb.notebook.clone(), page_order: fb.page_order.clone(), inserts, remarks: fb.remarks.len() as u32 }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work);
            Err(e)
        }
    }
}

/// What became of a fetched feedback file.
#[derive(Debug, Clone, PartialEq)]
pub enum Ingested {
    /// prepared and queued: the notebook's name on this Kindle and the number of remarks
    Queued { notebook: String, remarks: u32 },
    /// the notebook it is for is not on this Kindle
    Missing,
    /// refused (the text says why): not valid
    Bad(String),
    /// valid, but it could not be prepared or queued here (a full disk, say): not remembered, tried again next time
    Retry(String),
}

/// The stamp of the feedback file `file_name` (`<notebook_id>-<stamp>.feedback.json`): what follows the id and
/// precedes the suffix. A name of another shape gets the blob's short sha.
fn file_stamp(file_name: &str, notebook_id: &str, sha: &str) -> String {
    const SUFFIX: &str = ".feedback.json";
    let stem = file_name.len().checked_sub(SUFFIX.len()).filter(|&i| file_name.is_char_boundary(i) && file_name[i..].eq_ignore_ascii_case(SUFFIX)).map(|i| &file_name[..i]);
    let stamp = stem.and_then(|s| s.strip_prefix(notebook_id)).and_then(|s| s.strip_prefix('-')).filter(|s| path_part_ok(s));
    stamp.map_or_else(|| sha.chars().take(12).collect(), str::to_string)
}

/// Takes the fetched file `bytes` (named `file_name`, blob `sha`) into the queue under `dir`: parsed, its
/// notebook looked up in the store (the page size and dpi come from there), prepared and queued.
pub fn feedback_ingest(dir: &Path, bytes: &[u8], file_name: &str, sha: &str) -> Ingested {
    let fb = match feedback_parse(bytes) {
        Ok(fb) => fb,
        Err(e) => return Ingested::Bad(e),
    };
    // (an empty file can never be prepared: refused here, so it is not tried again for ever as a Retry)
    if fb.remarks.is_empty() {
        return Ingested::Bad("feedback file has no remarks".into());
    }
    let mut nb = Box::<NotebookInfo>::default();
    if store_load_info(&fb.notebook_id, &mut nb) != 0 {
        return Ingested::Missing;
    }
    let stamp = file_stamp(file_name, &fb.notebook_id, sha);
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(&nb, &mut w, &mut h);
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let queued = feedback_prepare(dir, &fb, &stamp, (w, h), dpi).and_then(|q| match queue_write(dir, &q) {
        0 => Ok(q),
        _ => {
            queue_drop(dir, &q);
            Err("cannot write the feedback queue".to_string())
        }
    });
    match queued {
        Ok(q) => {
            let name = nb.name.as_str();
            Ingested::Queued { notebook: if name.is_empty() { fb.notebook } else { name.to_string() }, remarks: q.remarks }
        }
        Err(e) => Ingested::Retry(e),
    }
}

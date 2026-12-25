//! Ask (Gemini from the Kindle): the background job. The UI writes `<ai_dir>/jobs/<nb_id>.req` and queues a
//! bgjob (BgKind::AiQuery); the forked child plans the pages, renders them, asks Gemini, typesets the answers
//! into pictures under `jobs/<nb_id>/` and writes `jobs/<nb_id>.result`; poll_jobs turns that into a toast.
//! The child never touches the notebook or `answers/<nb_id>.ini`: what it found is in the result (answer
//! pictures to insert, the pages to record as answered), for the UI side to apply when it can. A run that
//! cannot reach Gemini keeps its request and is queued again later (`ai_retry_queued`); a failed one is
//! reported once. Every run's tokens go in `usage.tsv`, which the monthly cap sums.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, sections 2 and 6.
//! Runs in the child (or a test's own process): the store is thread-local state.

use crate::ai_answers::*;
use crate::ai_context::*;
use crate::ai_gemini::*;
use crate::ai_presets::*;
use crate::ai_prompts::prompts_save;
use crate::net_curl::scrub;
use crate::prelude::*;
use crate::send_record::send_utc_iso;
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// What every answer query is told about formulas, so the answer pages can typeset them (ai_math.rs). fork: Ask
pub const MATH_RULE: &str = "Write formulas in LaTeX: $…$ inline, $$…$$ on its own line; no other LaTeX.";

/// The system instruction of a run: the query's prompt, the quiz's answer key when there is one, and `MATH_RULE`
/// (not for the vocab and quiz-grading runs, whose JSON becomes cards, not pages). fork: Ask
pub fn answer_system(prompt: &str, quiz_key: Option<&str>, preset_id: &str) -> String {
    let mut out = prompt.to_string();
    if let Some(k) = quiz_key {
        out.push_str("\n\n");
        out.push_str(k);
    }
    if preset_id != crate::vocab_ask::VOCAB_ID && preset_id != crate::vocab_quiz::GRADE_QUIZ_ID {
        out.push_str("\n\n");
        out.push_str(MATH_RULE);
    }
    out
}

pub struct AiEnv {
    pub ai_dir: PathBuf,
    pub curl: String,
}

/// What one job asks: the notebook, the page it was asked from (by id, which survives moves) and the query's
/// choices as the sheet left them.
#[derive(Debug, Clone, PartialEq)]
pub struct AskRequest {
    pub nb_id: String,
    pub at_page_id: u32,
    pub preset_id: String,
    pub pages: PagesSel,
    pub context: ContextLevel,
    pub web: bool,
    /// the reader's typed prompt (the `typed` query only); empty: none
    pub instruction: String,
}

/// One answer picture to put in the notebook. `after_page_id` is the page it goes after (0: before the first
/// document page). An answer longer than a page is several inserts in a row with the same `after_page_id`
/// (the first carries `items`, the rest none, their names end ` (2)`, ` (3)`): each goes after the one
/// before it. `png` is under `jobs/<nb_id>/`; whoever applies the result copies it and then calls
/// `ai_clear_work`.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingInsert {
    pub after_page_id: u32,
    pub png: PathBuf,
    /// The page's name. A page number that depends on where the notebook stands when the page goes in is
    /// written `{p:N}` (N: the number the answered page had when the job ran): `ai_apply_pending` puts the
    /// answered page's number at that moment there (`resolve_page_name`).
    pub name: String,
    /// `bgimage_key` of the picture, worked out in the child so the UI thread need not decode it; None
    /// (a result written by hand, or an older one): the apply decodes the picture itself.
    pub bg_key: Option<u64>,
    /// the marks this page answers, with `answer_page_id` 0 (the page does not exist yet)
    pub items: Vec<MarkItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AskOutcome {
    /// `pages`: every page the run sent or found unchanged, to be recorded as answered (`record_page`) only
    /// now that the answer is in, whether or not the model had anything to say about it.
    Done { inserts: Vec<PendingInsert>, pages: Vec<SentPage> },
    /// Gemini could not be reached (or was busy): the request is kept for `ai_retry_queued`.
    Queued,
    /// `<key>` or `<key>: <detail>`: key, cap, too_large, blocked, truncated, bad_answer, no_pages, no_prompt, http, setup.
    /// The detail is short English, already scrubbed of the API key.
    Failed(String),
}

const REQ_MAX: usize = 1 << 16;
const RESULT_MAX: usize = 1 << 20;
const KEY_MAX: usize = 4096;
/// Output tokens a reply may take, thinking included (the API counts both against one limit).
const MAX_OUT_TOKENS: u32 = 32768;
/// JSON tokens a model's JSON answer may hold (ai_gemini's limit for a whole reply).
const ANSWER_TOKENS: usize = 65_536;
const HEADING_MAX: usize = 160;
/// A quote used as a heading is cut to this many characters (then an ellipsis).
const QUOTE_HEADING_MAX: usize = 70;
/// A question that says nothing of its own (compared lower-case, trimmed): the heading shows the quote instead.
const GENERIC_QUESTIONS: [&str; 6] = ["explain", "?", "need explanation", "explanation", "what is this?", ""];
const DETAIL_MAX: usize = 200;

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// GRIMOIRE_AI_DIR or `<store_root()>/ai`; GRIMOIRE_AI_CURL or the Kindle's curl (none elsewhere, so a sim
/// build or test never reaches the network by itself).
pub fn ai_env() -> AiEnv {
    let ai_dir = env_nonempty("GRIMOIRE_AI_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(store_root()).join("ai"));
    AiEnv { ai_dir, curl: curl_from_env() }
}

pub(crate) fn curl_from_env() -> String { // fork: Digest — the digest child takes the same curl
    env_nonempty("GRIMOIRE_AI_CURL").unwrap_or_else(|| if cfg!(feature = "kindle") { "/usr/bin/curl" } else { "" }.to_string())
}

// The folder the source PDF may be in besides the import's: none outside the Kindle unless the env names one.
pub(crate) fn docs_dir() -> PathBuf { // fork: Digest — shared with the digest job
    PathBuf::from(env_nonempty("GRIMOIRE_AI_DOCS").unwrap_or_else(|| if cfg!(feature = "kindle") { "/mnt/us/documents" } else { "" }.to_string()))
}

/// The API key: `<ai_dir>/gemini_key` trimmed. None when it is missing or empty.
pub(crate) fn read_key(ai_dir: &Path) -> Option<String> { // fork: Digest
    let bytes = read_file_max(&ai_dir.join("gemini_key").to_string_lossy(), KEY_MAX)?;
    let key = String::from_utf8_lossy(&bytes).trim().to_string();
    (!key.is_empty()).then_some(key)
}

/// Whether Ask can be offered: the AI dir exists, it holds a key and there is a curl to use.
pub fn ai_available(env: &AiEnv) -> bool {
    env.ai_dir.is_dir() && !env.curl.is_empty() && read_key(&env.ai_dir).is_some()
}

// A notebook id that is safe as a file name (store ids are `YYYYMMDD-HHMMSS-hex`).
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() < STORE_ID_LEN && !id.starts_with('.') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

fn job_file(env: &AiEnv, nb_id: &str, ext: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(format!("{nb_id}.{ext}"))
}

fn work_dir(env: &AiEnv, nb_id: &str) -> PathBuf {
    env.ai_dir.join("jobs").join(nb_id)
}

fn one_line(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).collect()
}

fn cut_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `s` cut to at most `n` characters, at a space: a word (a Pashto word, joined letters) is never split. Only a
/// first word longer than `n` is cut at a character boundary. The text cut off is dropped, as is the space before it.
fn cut_at_space(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    // (the character just past the cap may itself be the space that ends a word of exactly n characters)
    let space = s.char_indices().take(n + 1).filter(|(_, c)| c.is_whitespace()).map(|(i, _)| i).last();
    match space.map(|i| s[..i].trim_end()) {
        Some(head) if !head.is_empty() => head.to_string(),
        _ => cut_chars(s, n),
    }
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
        if mkdir_p(&dir.to_string_lossy()) != 0 {
            return -1;
        }
    }
    write_file_atomic(&path.to_string_lossy(), text.as_bytes())
}

/// `key = value` lines (the first `=` splits; both sides trimmed). None: no such file.
fn read_kv(path: &Path, max: usize) -> Option<Vec<(String, String)>> {
    let bytes = read_file_max(&path.to_string_lossy(), max)?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect())
}

fn kv_get<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn kv(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_string(), v.into())
}

// ---- the request ----

fn pages_name(p: PagesSel) -> &'static str {
    match p {
        PagesSel::ThisPage => "this-page",
        PagesSel::NewMarks => "new-marks",
        PagesSel::Section => "section",
    }
}

fn context_name(c: ContextLevel) -> &'static str {
    match c {
        ContextLevel::Nearby => "nearby",
        ContextLevel::Section => "section",
        ContextLevel::Digest => "digest",
        ContextLevel::WholeBook => "whole-book",
    }
}

/// Writes `jobs/<nb_id>.req` (what ai_run reads). 0 on success.
pub fn ai_write_request(env: &AiEnv, r: &AskRequest) -> i32 {
    if !id_ok(&r.nb_id) {
        return -1;
    }
    let mut lines = vec![
        kv("at", r.at_page_id.to_string()),
        kv("preset", r.preset_id.clone()),
        kv("pages", pages_name(r.pages)),
        kv("context", context_name(r.context)),
        kv("web", if r.web { "on" } else { "off" }),
    ];
    // (hex: the text may hold `=`, newlines or any script, none of which the one-line file format keeps)
    if !r.instruction.is_empty() {
        lines.push(kv("instruction", hex_encode(&r.instruction)));
    }
    write_kv(&job_file(env, &r.nb_id, "req"), &lines)
}

/// The request of notebook `nb_id`, None when there is none or it is damaged.
pub fn ai_read_request(env: &AiEnv, nb_id: &str) -> Option<AskRequest> {
    if !id_ok(nb_id) {
        return None;
    }
    let kv = read_kv(&job_file(env, nb_id, "req"), REQ_MAX)?;
    let pages = match kv_get(&kv, "pages")? {
        "this-page" => PagesSel::ThisPage,
        "new-marks" => PagesSel::NewMarks,
        "section" => PagesSel::Section,
        _ => return None,
    };
    let context = match kv_get(&kv, "context")? {
        "nearby" => ContextLevel::Nearby,
        "section" => ContextLevel::Section,
        "digest" => ContextLevel::Digest,
        "whole-book" => ContextLevel::WholeBook,
        _ => return None,
    };
    Some(AskRequest {
        nb_id: nb_id.to_string(),
        at_page_id: kv_get(&kv, "at")?.parse().ok()?,
        preset_id: kv_get(&kv, "preset")?.to_string(),
        pages,
        context,
        web: kv_get(&kv, "web")? == "on",
        instruction: kv_get(&kv, "instruction").and_then(hex_decode).unwrap_or_default(),
    })
}

/// Writes the request and queues the job (the user waits on it: its end is reported through poll_jobs).
/// false: nothing was queued: a job for this notebook is pending, an answer of an earlier one still waits
/// to be put in the notebook (a new run would overwrite it), the id is bad or the request could not be
/// written. A stale failed or queued result goes first.
pub fn ai_queue(env: &AiEnv, r: &AskRequest) -> bool {
    if !id_ok(&r.nb_id) || bg_pending(BgKind::AiQuery, &r.nb_id) {
        return false;
    }
    if matches!(read_result(env, &r.nb_id), Some((AskOutcome::Done { .. }, _))) {
        return false;
    }
    let _ = std::fs::remove_file(job_file(env, &r.nb_id, "result"));
    if ai_write_request(env, r) != 0 {
        qlog!("ask: cannot write the request for %s", r.nb_id.as_str());
        return false;
    }
    let dir = env.ai_dir.to_string_lossy().into_owned();
    bg_queue(BgKind::AiQuery, Some(&r.nb_id), Some(&dir), 0.0, true);
    true
}

/// Queues again every request that is waiting for Gemini to be reachable: a `jobs/*.req` with no job running
/// or queued whose last result was Queued. (Call it when the Wi-Fi comes back, or the app starts.)
pub fn ai_retry_queued(env: &AiEnv) {
    let Ok(rd) = std::fs::read_dir(env.ai_dir.join("jobs")) else { return };
    let mut ids: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".req")).map(|s| s.to_string()))
        .filter(|id| id_ok(id))
        .collect();
    ids.sort();
    for id in ids {
        if bg_pending(BgKind::AiQuery, &id) {
            continue;
        }
        let queued = read_kv(&job_file(env, &id, "result"), RESULT_MAX).is_some_and(|kv| kv_get(&kv, "status") == Some("queued"));
        if queued {
            qlog!("ask: queueing %s again", id.as_str());
            // (the old result stays until this run replaces it: a run that dies is retried again)
            bg_queue(BgKind::AiQuery, Some(&id), Some(&env.ai_dir.to_string_lossy()), 0.0, true);
        }
    }
}

// ---- the ledger ----

const USAGE_FILE: &str = "usage.tsv";

fn month_prefix(now: i64) -> String {
    send_utc_iso(now).chars().take(7).collect()
}

/// (searches, cost) of each `usage.tsv` row of `now`'s month (UTC); a damaged line is skipped.
pub(crate) fn month_rows(env: &AiEnv, now: i64) -> Vec<(u64, f64)> { // fork: Digest
    let Ok(f) = std::fs::File::open(env.ai_dir.join(USAGE_FILE)) else { return Vec::new() };
    let month = month_prefix(now);
    let mut out = Vec::new();
    for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() < 9 || !c[0].starts_with(&month) {
            continue;
        }
        if let (Ok(searches), Ok(cost)) = (c[7].trim().parse::<u64>(), c[8].trim().parse::<f64>()) {
            if cost.is_finite() && cost >= 0.0 {
                out.push((searches, cost));
            }
        }
    }
    out
}

/// The estimated spend of `now`'s month, in US dollars (the sum of `usage.tsv`).
pub fn month_spend(env: &AiEnv, now: i64) -> f64 {
    month_rows(env, now).iter().map(|r| r.1).sum()
}

/// Whether a run estimated at `est` dollars fits the month's cap (`spend + est <= cap`).
pub fn cap_allows(env: &AiEnv, s: &AiSettings, est: f64, now: i64) -> bool {
    month_spend(env, now) + est <= s.monthly_cap + 1e-9
}

/// What a run cost: its tokens at the model's prices, and its searches above the month's free ones.
/// The whole prompt is charged at the full input price (the discount on cached tokens is not taken off: an
/// estimate must not be low); thinking counts as output.
pub(crate) fn run_cost(model: &str, u: &Usage, searches: u64, month_searches: u64, s: &AiSettings) -> f64 { // fork: Digest
    let pr = price_of(s, model);
    let tokens = (u.prompt as f64 + u.tool_prompt as f64) * pr.input_per_m / 1e6 + (u.output as f64 + u.thoughts as f64) * pr.output_per_m / 1e6;
    let free = pr.free_searches as u64;
    let billable = (month_searches + searches).saturating_sub(free) - month_searches.saturating_sub(free);
    tokens + billable as f64 * pr.search_per_k / 1000.0
}

fn tsv_cell(s: &str) -> String {
    one_line(s)
}

/// Appends one row: `utc_iso preset model prompt cached output thoughts searches_est cost_est`. A row that
/// cannot be written is logged and lost (the cap is an estimate).
pub(crate) fn ledger_append(env: &AiEnv, now: i64, preset: &str, model: &str, u: &Usage, searches: u64, cost: f64) { // fork: Digest
    let line = format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.6}\n",
        send_utc_iso(now),
        tsv_cell(preset),
        tsv_cell(model),
        u.prompt,
        u.cached,
        u.output,
        u.thoughts,
        searches,
        cost
    );
    let _ = std::fs::create_dir_all(&env.ai_dir);
    let ok = std::fs::OpenOptions::new().create(true).append(true).open(env.ai_dir.join(USAGE_FILE)).and_then(|mut f| f.write_all(line.as_bytes())).is_ok();
    if !ok {
        qlog!("ask: cannot write usage.tsv");
    }
}

// ---- answer pages ----

/// One answered mark as an answer page shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct AnswerItem {
    pub n: u32,
    pub question: String,
    pub quote: String,
    pub answer: String,
    /// The model's own label: text, web or background.
    pub source_kind: String,
}

/// The text of an item's heading after its number: the question, or the (cut) quote when the question is
/// generic ("explain", "?", ...), empty or just the quote again.
fn heading_text(question: &str, quote: &str) -> String {
    let (q, quote) = (question.trim(), quote.trim());
    let generic = GENERIC_QUESTIONS.contains(&q.to_lowercase().as_str()) || q.to_lowercase() == quote.to_lowercase();
    if generic && !quote.is_empty() {
        let mut t = cut_at_space(quote, QUOTE_HEADING_MAX);
        if quote.chars().count() > QUOTE_HEADING_MAX {
            t.push('\u{2026}');
        }
        t
    } else {
        cut_at_space(if q.is_empty() { quote } else { q }, HEADING_MAX)
    }
}

/// The blocks of the answer page for these items: per item a heading `<n>. <question or quote>` and the answer
/// as paragraphs; then the searches the model ran, if any, and every web source the search found, numbered
/// from 1. Both come from the API's grounding metadata (`GeminiAnswer.queries` and `.sources`), never from
/// the model's own JSON: without a search, the model's `sources` and per-item citations can be invented, so
/// they are not shown (and an answer's `[n]` markers are not printed). No grounding, no such blocks.
pub fn ai_marks_blocks(items: &[AnswerItem], sources: &[Source], queries: &[String]) -> Vec<Block> {
    let mut blocks = Vec::new();
    // fork: Ask: text the fonts cannot draw (stray combining marks) never reaches the typesetter; Arabic script is kept
    let queries: Vec<String> = queries.iter().map(|q| strip_undrawable(q)).collect();
    let queries = &queries;
    for it in items {
        blocks.push(Block::Heading(format!("{}. {}", it.n, heading_text(&strip_undrawable(&it.question), &strip_undrawable(&it.quote)))));
        // An answer labelled "web" from a response that ran no search was not checked against the web (the
        // model can claim it did): say so on the page.
        let mut answer = strip_undrawable(it.answer.trim_end());
        if it.source_kind.trim().eq_ignore_ascii_case("web") && queries.is_empty() {
            // TRANSLATORS: added at the end of an answer on an answer page, after a space: the model labelled the answer as from the web, but it ran no Google search, so the answer may be out of date.
            answer.push(' ');
            answer.push_str(tr("(not checked by a web search)"));
        }
        for b in parse_light_markdown(&answer) {
            // (a heading inside an answer is only text: the item's own heading is the page's)
            blocks.push(match b {
                Block::Heading(h) => Block::Para(h),
                other => other,
            });
        }
    }
    if !queries.is_empty() {
        blocks.push(Block::Searched(queries.to_vec()));
    }
    if !sources.is_empty() {
        blocks.push(Block::Sources(sources.iter().enumerate().map(|(k, s)| (k as u32 + 1, strip_undrawable(&s.title), s.uri.clone())).collect()));
    }
    blocks
}

/// One item of the model's `marks` answer; `box4` is already [x0, y0, x1, y1].
struct RawItem {
    page: i32,
    box4: [i32; 4],
    quote: String,
    question: String,
    answer: String,
    source_kind: String,
    /// the card a Vocab item makes (fork: Vocab); None for every other query
    vocab: Option<crate::vocab_ask::VocabItem>,
}

struct Marks {
    items: Vec<RawItem>,
    /// the prompt boxes' handwriting as the model read it: (box id, text). Absent or damaged: empty.
    prompts: Vec<(u32, String)>,
}

struct Jd<'a> {
    text: &'a [u8],
    toks: &'a [JsonTok],
}

impl Jd<'_> {
    fn get(&self, obj: i32, key: &str) -> i32 {
        json_get(self.text, self.toks, obj, key)
    }
    fn string(&self, t: i32) -> Option<String> {
        if t < 0 {
            return None;
        }
        let mut out = Vec::new();
        json_string(self.text, &self.toks[t as usize], &mut out, self.text.len() + 1).then(|| String::from_utf8_lossy(&out).into_owned())
    }
    fn int(&self, t: i32) -> Option<i32> {
        let mut v = 0;
        (t >= 0 && json_int(self.text, &self.toks[t as usize], &mut v)).then_some(v)
    }
    fn items(&self, t: i32) -> Option<Vec<i32>> {
        if t < 0 || self.toks[t as usize].type_ != JsonType::Array {
            return None;
        }
        let mut v = Vec::new();
        let mut at = t + 1;
        for _ in 0..self.toks[t as usize].size {
            if at as usize >= self.toks.len() {
                break;
            }
            v.push(at);
            at = self.toks[at as usize].next;
        }
        Some(v)
    }
    fn is_object(&self, t: i32) -> bool {
        t >= 0 && self.toks[t as usize].type_ == JsonType::Object
    }
}

/// Reads the model's `{"items": [...], "sources": [...]}`. Its `sources` (and each item's) are accepted but
/// not read: what the answer page lists comes from the grounding metadata. Anything that is not a whole answer of that shape
/// is an error, never half of one: a non-JSON text, no `items` list, an item that is not an object or has
/// no answer text. An item with an empty answer is skipped (nothing to show).
fn parse_marks(text: &str) -> Result<Marks, String> {
    let b = text.as_bytes();
    let mut toks = vec![JsonTok::default(); ANSWER_TOKENS];
    let n = json_parse(b, &mut toks);
    if n <= 0 || toks[0].type_ != JsonType::Object {
        return Err("the reply is not a JSON object".into());
    }
    toks.truncate(n as usize);
    let d = Jd { text: b, toks: &toks };
    let list = d.items(d.get(0, "items")).ok_or("the reply has no items list")?;
    let listed = list.len();
    let mut items = Vec::new();
    for it in list {
        if !d.is_object(it) {
            return Err("an item is not an object".into());
        }
        let answer = d.string(d.get(it, "answer")).ok_or("an item has no answer")?;
        if answer.trim().is_empty() {
            continue;
        }
        let ints = |key: &str| d.items(d.get(it, key)).unwrap_or_default().into_iter().filter_map(|t| d.int(t)).collect::<Vec<i32>>();
        let bx = ints("box");
        // The model's box is Gemini's native [ymin, xmin, ymax, xmax] (0 to 1000); the rest of Ask has [x0, y0, x1, y1].
        let box4 = if bx.len() >= 4 { [bx[1], bx[0], bx[3], bx[2]] } else { [0, 0, 1000, 1000] };
        items.push(RawItem {
            page: d.int(d.get(it, "page")).unwrap_or(0),
            box4,
            quote: d.string(d.get(it, "quote")).unwrap_or_default(),
            question: d.string(d.get(it, "question")).unwrap_or_default(),
            answer,
            source_kind: d.string(d.get(it, "source_kind")).unwrap_or_default(),
            vocab: None,
        });
    }
    if listed > 0 && items.is_empty() {
        return Err("every item has an empty answer".into());
    }
    // (the prompts the model transcribed are a bonus: a missing or bad list is not an error)
    let mut prompts = Vec::new();
    for t in d.items(d.get(0, "prompts")).unwrap_or_default() {
        if !d.is_object(t) {
            continue;
        }
        let Some(id) = d.int(d.get(t, "id")).and_then(|v| u32::try_from(v).ok()) else { continue };
        prompts.push((id, d.string(d.get(t, "text")).unwrap_or_default()));
    }
    Ok(Marks { items, prompts })
}

/// The Vocab query's reply as marks (fork: Vocab): each card is an item whose heading is the word and its part
/// of speech and whose answer is the card's text, carrying the card itself.
fn vocab_marks(text: &str) -> Result<Marks, String> {
    let items = crate::vocab_ask::parse_vocab(text)?
        .into_iter()
        .map(|v| RawItem {
            page: v.page,
            box4: v.box4,
            quote: v.word.clone(),
            question: crate::vocab_ask::vocab_heading(&v),
            answer: crate::vocab_ask::vocab_answer_text(&v),
            source_kind: "background".to_string(),
            vocab: Some(v),
        })
        .collect();
    Ok(Marks { items, prompts: Vec::new() })
}

/// `bgimage_key` of a PNG as the editor will decode it (None when it does not decode).
fn png_bg_key(png: &[u8]) -> Option<u64> {
    let mut pic = BgPicture::default();
    let mut why = "";
    (bgimage_decode(png, &mut pic, &mut why) == 0).then(|| bgimage_key(&pic))
}

/// Marks a page number in a page's name that is only known as the page goes in (`PendingInsert::name`).
fn page_token(n: i32) -> String {
    format!("{{p:{n}}}")
}

/// `name` with each `{p:N}` replaced by the number (1-based) of page `after` in `nb` as it stands now; N when
/// the page is gone.
fn resolve_page_name(name: &str, nb: &NotebookInfo, after: u32) -> String {
    let now = nb.page_ids.iter().position(|&p| p == after).map(|i| i as i64 + 1);
    let mut out = String::new();
    let mut rest = name;
    while let Some(i) = rest.find("{p:") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 3..];
        match tail.find('}').and_then(|j| tail[..j].parse::<i64>().ok().map(|n| (j, n))) {
            Some((j, was)) => {
                out.push_str(&now.unwrap_or(was).to_string());
                rest = &tail[j + 1..];
            }
            None => {
                out.push_str("{p:");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Typesets `blocks` into pictures in the work dir and lists them as inserts after `after`. `k` numbers the
/// picture files across the whole run.
fn make_inserts(work: &Path, blocks: &[Block], size: (i32, i32), dpi: f32, k: &mut u32, after: u32, name: &str, items: Vec<MarkItem>) -> Result<Vec<PendingInsert>, Stop> {
    let pages = typeset_pages(blocks, size.0, size.1, dpi);
    pictures_to_inserts(work, &pages, size, k, after, name, items).map_err(|e| fail("setup", e))
}

/// The typeset pages `pages` (grey, `size` px) as PNG files `answer-<k>.png` in `work`, listed as inserts after
/// `after`: the first named `name`, the later ones `name (2)`, `name (3)`; `items` go with the first. The text
/// of the error is for the caller's own failure. (The book digest's pages are made the same way.)
pub(crate) fn pictures_to_inserts(work: &Path, pages: &[Vec<u8>], size: (i32, i32), k: &mut u32, after: u32, name: &str, items: Vec<MarkItem>) -> Result<Vec<PendingInsert>, String> {
    let mut out = Vec::new();
    let mut items = Some(items);
    for (i, px) in pages.iter().enumerate() {
        let png = encode_png_gray(px, size.0, size.1);
        if png.is_empty() {
            return Err("cannot encode an answer picture".to_string());
        }
        *k += 1;
        let path = work.join(format!("answer-{k}.png"));
        std::fs::write(&path, &png).map_err(|e| format!("cannot write an answer picture: {e}"))?;
        let name = if i == 0 { name.to_string() } else { format!("{name} ({})", i + 1) };
        out.push(PendingInsert { after_page_id: after, png: path, name, bg_key: png_bg_key(&png), items: items.take().unwrap_or_default() });
    }
    Ok(out)
}

// ---- the run ----

/// Why a run stopped short of an answer.
enum Stop {
    /// Gemini could not be reached or was busy: try again later.
    Retry,
    Fail(String),
}

/// (Not cut here: `ai_run` scrubs the API key out of the whole message first and cuts it after, so a cut can
/// never leave the front of the key behind.)
fn fail(key: &str, detail: impl AsRef<str>) -> Stop {
    let d = one_line(detail.as_ref());
    Stop::Fail(if d.trim().is_empty() { key.to_string() } else { format!("{key}: {}", d.trim()) })
}

fn gem_stop(e: GeminiError) -> Stop {
    use crate::net_curl::NetError;
    if gemini_retryable(&e) {
        return Stop::Retry;
    }
    match e {
        GeminiError::KeyRejected => fail("key", ""),
        GeminiError::TooLarge => fail("too_large", ""),
        GeminiError::Blocked(why) => fail("blocked", why),
        GeminiError::Truncated => fail("truncated", ""),
        GeminiError::BadResponse(m) => fail("bad_answer", m),
        GeminiError::Net(NetError::Http(s, body)) => fail("http", format!("{s} {body}")),
        GeminiError::Net(NetError::Setup(m)) => fail("setup", m),
        GeminiError::Net(_) | GeminiError::Quota => Stop::Retry,
        GeminiError::SchemaWithSearchUnsupported => fail("setup", "the model takes neither search with this answer format nor a retry without it"),
    }
}

/// The job's work dir: made fresh, and emptied again however the run ends, except the answer pictures when
/// `keep_answers` is set (the result names them).
struct Work {
    dir: PathBuf,
    keep_answers: bool,
}

impl Work {
    fn fresh(&self) -> Result<(), Stop> {
        let _ = std::fs::remove_dir_all(&self.dir);
        std::fs::create_dir_all(&self.dir).map_err(|e| fail("setup", format!("cannot make the work folder: {e}")))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        if !self.keep_answers {
            let _ = std::fs::remove_dir_all(&self.dir);
            return;
        }
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("answer-") && name.ends_with(".png")) {
                let p = e.path();
                let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            }
        }
    }
}

/// The size of `n` bytes as base64 text (what an inline picture or PDF takes in the request body).
fn b64_len(n: u64) -> u64 {
    n.div_ceil(3).saturating_mul(4)
}

/// The most raw picture bytes a request may carry inline: the 20 MB limit is on the request body, where
/// base64 makes them 4/3 as big, with a little left for the text and the JSON around them.
const INLINE_RAW_MAX: u64 = INLINE_MAX_BYTES / 4 * 3 - (64 << 10);

/// Room kept in the 20 MB body for the text parts, the JSON around the parts and the generation settings.
const BODY_HEADROOM: u64 = 256 << 10;

/// Whether a PDF part has to go through the Files API: a whole book always, any other PDF when it would push
/// the inline request over its limit. Both sizes are raw file bytes (`inline_bytes` is what the pictures and
/// the PDFs before it take); the limit is checked on their base64 size, with `BODY_HEADROOM` left for the rest.
pub fn pdf_needs_upload(inline_bytes: u64, pdf_len: u64, whole_book: bool) -> bool {
    whole_book || b64_len(inline_bytes).saturating_add(b64_len(pdf_len)).saturating_add(BODY_HEADROOM) > INLINE_MAX_BYTES
}

// ---- uploaded files, kept for reuse ----

/// `<ai_dir>/files.tsv`: the PDFs already in the Files API. One row per file: identity, upload time (unix
/// seconds), uri, mime type.
const FILE_CACHE: &str = "files.tsv";
/// A file is reused while younger than this; the API deletes files after 48 h, and an upload that is nearly
/// that old might go before the request that names it reaches the model.
const FILE_REUSE_S: i64 = 46 * 3600;
const FILE_KEEP_S: i64 = 48 * 3600;
const FILE_ROWS_MAX: usize = 16;

struct CachedFile {
    id: String,
    at: i64,
    file: FileRef,
}

struct FileCache {
    path: PathBuf,
    rows: Vec<CachedFile>,
}

/// What names a PDF: its path, size and modification time (a book edited or replaced is another file).
fn file_identity(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let mtime = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Some(tsv_cell(&format!("{}|{}|{}", p.display(), m.len(), mtime)))
}

impl FileCache {
    /// Reads the cache, leaving out what the API has deleted by `now`.
    fn load(env: &AiEnv, now: i64) -> FileCache {
        let path = env.ai_dir.join(FILE_CACHE);
        let mut rows = Vec::new();
        if let Some(b) = read_file_max(&path.to_string_lossy(), 1 << 20) {
            for l in String::from_utf8_lossy(&b).lines() {
                let c: Vec<&str> = l.split('\t').collect();
                let (Some(&id), Some(&at), Some(&uri), Some(&mime)) = (c.first(), c.get(1), c.get(2), c.get(3)) else { continue };
                let Ok(at) = at.parse::<i64>() else { continue };
                if uri.is_empty() || now.saturating_sub(at) >= FILE_KEEP_S {
                    continue;
                }
                rows.push(CachedFile { id: id.to_string(), at, file: FileRef { uri: uri.to_string(), mime: mime.to_string() } });
            }
        }
        FileCache { path, rows }
    }

    fn save(&self) {
        let mut t = String::new();
        for r in &self.rows {
            t.push_str(&format!("{}\t{}\t{}\t{}\n", r.id, r.at, tsv_cell(&r.file.uri), tsv_cell(&r.file.mime)));
        }
        if write_file_atomic(&self.path.to_string_lossy(), t.as_bytes()) != 0 {
            qlog!("ask: cannot write %s", FILE_CACHE);
        }
    }

    /// The upload of the file `id`, when it is young enough to use.
    fn find(&self, id: &str, now: i64) -> Option<FileRef> {
        self.rows.iter().find(|r| r.id == id && (0..FILE_REUSE_S).contains(&now.saturating_sub(r.at))).map(|r| r.file.clone())
    }

    fn put(&mut self, id: &str, now: i64, file: &FileRef) {
        self.rows.retain(|r| r.id != id);
        self.rows.push(CachedFile { id: id.to_string(), at: now, file: file.clone() });
        let extra = self.rows.len().saturating_sub(FILE_ROWS_MAX);
        self.rows.drain(..extra);
        self.save();
    }

    fn forget(&mut self, id: &str) {
        self.rows.retain(|r| r.id != id);
        self.save();
    }
}

/// The PDF parts that go through the Files API are uploaded, unless the cache holds the same file young
/// enough (`fresh`: upload them all again). The ids of the files that were taken from the cache are returned
/// too: when the API rejects one of those, the caller forgets them and tries again with `fresh`.
fn upload_big_pdfs(net: &AiNet, cache: &mut FileCache, parts: Vec<Part>, whole_book: Option<&Path>, now: i64, fresh: bool) -> Result<(Vec<Part>, Vec<String>), GeminiError> {
    let len_of = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut inline: u64 = parts.iter().map(|p| if let Part::Png(f) = p { len_of(f) } else { 0 }).sum();
    let mut out = Vec::with_capacity(parts.len());
    let mut reused = Vec::new();
    for part in parts {
        match part {
            Part::Pdf(path) => {
                let len = len_of(&path);
                if pdf_needs_upload(inline, len, whole_book == Some(path.as_path())) {
                    let id = file_identity(&path);
                    let cached = id.as_deref().filter(|_| !fresh).and_then(|i| cache.find(i, now).map(|f| (i.to_string(), f)));
                    let f = match cached {
                        Some((i, f)) => {
                            qlog!("ask: the source PDF is already uploaded (%u bytes)", len as u32);
                            reused.push(i);
                            f
                        }
                        None => {
                            qlog!("ask: uploading the source PDF (%u bytes)", len as u32);
                            let f = gemini_upload_file(net, &path, "application/pdf", "grimoire-ask.pdf")?;
                            if let Some(i) = &id {
                                cache.put(i, now, &f);
                            }
                            f
                        }
                    };
                    out.push(Part::FileUri { uri: f.uri, mime: f.mime });
                } else {
                    inline += len;
                    out.push(Part::Pdf(path));
                }
            }
            other => out.push(other),
        }
    }
    Ok((out, reused))
}

/// The longest text kept for a prompt box (what the model read in it).
const PROMPT_TEXT_MAX: usize = 500;

struct Ran {
    inserts: Vec<PendingInsert>,
    pages: Vec<SentPage>,
    /// target pages sent to the model (0: nothing was new, no call was made)
    sent: u32,
    /// the prompt boxes the request asked the model to follow, each with the text the model read in it
    /// (empty when the model gave none)
    prompts: Vec<(u32, String)>,
}

fn run_steps(env: &AiEnv, nb_id: &str, now: i64, key: &mut String, work: &Work) -> Result<Ran, Stop> {
    if env.curl.is_empty() {
        return Err(fail("setup", "GRIMOIRE_AI_CURL not set"));
    }
    let req = ai_read_request(env, nb_id).ok_or_else(|| fail("setup", "no request"))?;
    *key = read_key(&env.ai_dir).ok_or_else(|| fail("key", ""))?;
    let (presets, settings, warns) = ai_load_or_init(&env.ai_dir);
    for w in &warns {
        qlog!("ask: %s", w.as_str());
    }
    let typed;
    let quiz_preset; // fork: Vocab — the Grade quiz query is built in and never in the list
    let preset = if req.preset_id == crate::vocab_quiz::GRADE_QUIZ_ID {
        quiz_preset = crate::vocab_quiz::grade_quiz_preset();
        &quiz_preset
    } else if req.preset_id == TYPED_ID {
        if clean_instruction(&req.instruction).is_empty() {
            return Err(fail("setup", "no typed prompt"));
        }
        typed = typed_preset(&req.instruction);
        &typed
    } else {
        presets.iter().find(|p| p.id == req.preset_id).ok_or_else(|| fail("setup", format!("no query \"{}\"", req.preset_id)))?
    };
    let mut nb = Box::<NotebookInfo>::default();
    if store_load_info(nb_id, &mut nb) != 0 {
        return Err(fail("setup", "cannot open the notebook"));
    }
    let answers = answers_load(&env.ai_dir, nb_id);
    let at = nb.page_ids.iter().position(|&p| p == req.at_page_id).unwrap_or(0) as i32;
    let mut plan = plan_ask(&nb, at, preset, req.pages, req.context, &settings, &answers);
    // (the source PDF is looked for only for a whole book, or when the context pictures turn out too big)
    let pdf_path_file = env.ai_dir.join("sources").join(format!("{nb_id}.path"));
    resolve_source_pdf_cached(&nb, &mut plan, &docs_dir(), Some(&pdf_path_file));
    work.fresh()?;
    let built = build_parts_report_with(&nb, &plan, preset, &answers, &work.dir, &InlineBudget { max_bytes: INLINE_RAW_MAX, ..InlineBudget::default() }, &|| source_pdf_of(&nb, &docs_dir(), Some(&pdf_path_file)), &today_utc(now)).map_err(|m| if m == ERR_NO_PAGES { fail("no_pages", "") } else { fail("setup", m) })?;
    // (a Handwritten prompt run is for the boxes; one whose boxes are gone, or already followed, has nothing to ask:
    // a queued retry after its box was deleted must not go to Gemini with the pages alone)
    if preset.id == HANDWRITTEN_ID && built.prompt_ids.is_empty() {
        return Err(fail("no_prompt", ""));
    }
    if built.nothing_new() {
        return Ok(Ran { inserts: Vec::new(), pages: built.confirmed, sent: 0, prompts: Vec::new() });
    }
    // The Digest level: the missing digests of the chapters before this one are built first (their own cost is
    // in the ledger as "digest"), and what came before goes in front of the pages. // fork: Digest
    let mut send_parts = built.parts.clone();
    if req.context == ContextLevel::Digest {
        match crate::digest_job::digest_before_ask(env, &nb, at, now) {
            Ok(text) if text.is_empty() => {}
            Ok(text) => send_parts.insert(1.min(send_parts.len()), Part::Text(text)),
            Err(e) if e == "offline" => return Err(Stop::Retry),
            Err(e) if e == "cap" => return Err(fail("cap", "")),
            Err(e) => qlog!("ask: the digest step failed, going on without it: %s", e.as_str()),
        }
    }
    if !cap_allows(env, &settings, plan.est_cost, now) {
        return Err(fail("cap", ""));
    }
    let net = AiNet { curl: env.curl.clone(), key: key.clone(), work_dir: work.dir.clone() };
    let mut files = FileCache::load(env, now);
    let (parts, reused) = upload_big_pdfs(&net, &mut files, send_parts.clone(), plan.whole_book.as_deref(), now, false).map_err(gem_stop)?;
    let model = model_for(preset, &settings).to_string();
    let marks = preset.output == OutputKind::Marks;
    let vocab = preset.id == crate::vocab_ask::VOCAB_ID; // fork: Vocab
    // fork: Vocab — a Grade quiz run carries the quiz's answer key, and has no quiz without one
    let vdir = crate::vocab_deck::vocab_dir();
    let quiz = (preset.id == crate::vocab_quiz::GRADE_QUIZ_ID).then(|| crate::vocab_quiz::quiz_cards(&vdir, nb_id)).map(|c| c.ok_or_else(|| fail("setup", "not a quiz notebook"))).transpose()?;
    if quiz.is_some() && crate::vocab_deck::quiz_is_graded(&vdir, nb_id) {
        return Err(fail("quiz_graded", ""));
    }
    let quiz_key = quiz.as_ref().map(|_| crate::vocab_quiz::quiz_key(&vdir, nb_id).unwrap_or_default());
    let system = answer_system(&preset.prompt, quiz_key.as_deref(), &preset.id); // fork: Ask — and formulas in LaTeX
    let mut greq = GeminiRequest {
        model: model.clone(),
        system,
        parts,
        web_search: req.web,
        json_schema: if quiz.is_some() { Some(crate::vocab_quiz::QUIZ_SCHEMA.to_string()) } else { marks.then(|| if preset.id == HANDWRITTEN_ID { PROMPT_MARKS_SCHEMA } else if vocab { crate::vocab_ask::VOCAB_SCHEMA } else { MARKS_SCHEMA }.to_string()) },
        thinking: Some(preset.thinking.clone().unwrap_or_else(|| settings.thinking.clone())),
        max_output_tokens: MAX_OUT_TOKENS,
    };
    let mut result = gemini_generate(&net, &greq);
    // A file taken from the cache that the API no longer has (deleted early, or never kept): uploaded again, once.
    if let (Err(e), false) = (&result, reused.is_empty()) {
        if gemini_file_gone(e) {
            qlog!("ask: the API no longer has the uploaded PDF; uploading it again");
            for id in &reused {
                files.forget(id);
            }
            let (parts, _) = upload_big_pdfs(&net, &mut files, send_parts.clone(), plan.whole_book.as_deref(), now, true).map_err(gem_stop)?;
            greq.parts = parts;
            result = gemini_generate(&net, &greq);
        }
    }
    let answer = result.map_err(gem_stop)?;
    // The tokens are spent, whatever the answer turns out to be. (When the search-then-schema fallback runs
    // and its second call fails, gemini_generate returns the error alone: the first call's tokens are not
    // known here and the row is missing. Accepted undercount.)
    let searches = answer.queries.len() as u64;
    let month_searches: u64 = month_rows(env, now).iter().map(|r| r.0).sum();
    let cost = run_cost(&model, &answer.usage, searches, month_searches, &settings);
    ledger_append(env, now, &preset.id, &model, &answer.usage, searches, cost);

    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(&nb, &mut w, &mut h);
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    let mut k = 0u32;
    let mut inserts = Vec::new();
    let mut prompts = Vec::new();
    if marks {
        let found = if vocab { vocab_marks(&answer.text) } else { parse_marks(&answer.text) }.map_err(|m| fail("bad_answer", m))?;
        let mut cards = Vec::new(); // fork: Vocab
        // every box the request asked for is marked asked, with the text the model read (or none)
        prompts = built.prompt_ids.iter().map(|&id| (id, found.prompts.iter().find(|p| p.0 == id).map(|p| cut_chars(&strip_undrawable(&p.1), PROMPT_TEXT_MAX)).unwrap_or_default())).collect();
        let sent_refs: Vec<&PageRef> = plan.targets.iter().filter(|t| built.sent.iter().any(|s| s.page_id == t.page_id)).collect();
        let first = sent_refs.first().copied().ok_or_else(|| fail("setup", "no page was sent"))?;
        // by page, in notebook order. An item on a context page (sent, but not one to answer) is dropped: the
        // model was told not to answer there, and its mark is not the reader's new one. A page number that was
        // not sent at all (or none) is the first target.
        let mut groups: BTreeMap<i32, Vec<&RawItem>> = BTreeMap::new();
        for it in &found.items {
            if let Some(c) = plan.context_pages.iter().find(|c| c.index + 1 == it.page && built.context_sent.contains(&c.page_id)) {
                qlog!("ask: dropped an answer on the context page %d", c.index + 1);
                continue;
            }
            let idx = sent_refs.iter().find(|t| t.index + 1 == it.page).map_or(first.index, |t| t.index);
            groups.entry(idx).or_default().push(it);
        }
        let mut n = answers.next_n;
        for (idx, its) in groups {
            let page = sent_refs.iter().find(|t| t.index == idx).copied().unwrap_or(first);
            let mut shown = Vec::new();
            let mut marks_here = Vec::new();
            for it in its {
                if let Some(v) = &it.vocab {
                    cards.push(crate::vocab_ask::vocab_new_card(v, nb_id, page.page_id));
                }
                shown.push(AnswerItem { n, question: it.question.clone(), quote: it.quote.clone(), answer: it.answer.clone(), source_kind: it.source_kind.clone() });
                marks_here.push(MarkItem { n, page_id: page.page_id, box_k: clamp_box(it.box4), answer_page_id: 0, quote: strip_undrawable(&it.quote) });
                n += 1;
            }
            let blocks = ai_marks_blocks(&shown, &answer.sources, &answer.queries);
            let name = if answers.answer_pages.contains_key(&page.page_id) {
                // TRANSLATORS: the name of the page a follow-up answer is put on, in the page list; %d is the answer page it follows (a number)
                tr("Follow-up · p.%d")
            } else {
                // TRANSLATORS: the name of the page an answer is put on, in the page list; %d is the page it answers (a number)
                tr("Answers · p.%d")
            }
            .replacen("%d", &page_token(page.index + 1), 1);
            inserts.extend(make_inserts(&work.dir, &blocks, (w, h), dpi, &mut k, page.page_id, &name, marks_here)?);
        }
        // fork: Vocab — the cards go to the deck's inbox; the UI merges them into the deck (only it writes the deck)
        if !cards.is_empty() {
            if let Err(e) = crate::vocab_deck::inbox_write(&crate::vocab_deck::vocab_dir(), nb_id, now, &cards) {
                qlog!("ask: %s", e.as_str());
            }
        }
    } else {
        let mut blocks = match &quiz {
            // fork: Vocab — the grades go to the deck's inbox (Knew it / Missed); the page is the feedback
            Some(ids) => {
                let grades = crate::vocab_quiz::parse_quiz(&answer.text).map_err(|m| fail("bad_answer", m))?;
                let day = crate::vocab_quiz::quiz_day(&vdir, nb_id).unwrap_or(0);
                if let Err(e) = crate::vocab_deck::grades_inbox_write(&vdir, nb_id, day, &crate::vocab_quiz::quiz_grade_ids(ids, &grades)) {
                    qlog!("ask: %s", e.as_str());
                }
                crate::vocab_quiz::quiz_feedback_blocks(&vdir, ids, &grades)
            }
            None => parse_light_markdown(&strip_undrawable(&answer.text)),
        };
        if answer.text.trim().is_empty() || blocks.is_empty() {
            return Err(fail("bad_answer", "the answer page is empty"));
        }
        if !answer.queries.is_empty() {
            blocks.push(Block::Searched(answer.queries.iter().map(|q| strip_undrawable(q)).collect()));
        }
        if !answer.sources.is_empty() {
            blocks.push(Block::Sources(answer.sources.iter().enumerate().map(|(i, s)| (i as u32 + 1, strip_undrawable(&s.title), s.uri.clone())).collect()));
        }
        let label = cut_chars(&preset.label, 60);
        let (after, name) = match preset.placement {
            Placement::After => (nb.page_ids.get(at as usize).copied().unwrap_or(0), format!("{label} · p.{}", page_token(at + 1))),
            Placement::BeforeDocument => (0, label),
        };
        inserts = make_inserts(&work.dir, &blocks, (w, h), dpi, &mut k, after, &name, Vec::new())?;
    }
    let sent = built.sent.len() as u32;
    let mut pages = built.sent;
    pages.extend(built.confirmed);
    Ok(Ran { inserts, pages, sent, prompts })
}

// ---- the result file ----

/// `n,page,x0,y0,x1,y1[,hex of the quote]` joined by `;` (the quote in hex so no separator can break the line).
pub(crate) fn items_text(items: &[MarkItem]) -> String {
    items
        .iter()
        .map(|i| {
            let mut t = format!("{},{},{},{},{},{}", i.n, i.page_id, i.box_k[0], i.box_k[1], i.box_k[2], i.box_k[3]);
            if !i.quote.is_empty() {
                t.push(',');
                t.push_str(&hex_encode(&i.quote));
            }
            t
        })
        .collect::<Vec<_>>()
        .join(";")
}

pub(crate) fn items_parse(s: &str) -> Vec<MarkItem> {
    s.split(';')
        .filter_map(|t| {
            let all: Vec<&str> = t.split(',').map(str::trim).collect();
            if all.len() != 6 && all.len() != 7 {
                return None;
            }
            let f: Vec<u32> = all[..6].iter().map(|x| x.parse().ok()).collect::<Option<Vec<u32>>>()?;
            let quote = all.get(6).and_then(|h| hex_decode(h)).unwrap_or_default();
            Some(MarkItem { n: f[0], page_id: f[1], box_k: clamp_box([f[2].min(1000) as i32, f[3].min(1000) as i32, f[4].min(1000) as i32, f[5].min(1000) as i32]), answer_page_id: 0, quote })
        })
        .collect()
}

fn write_result(env: &AiEnv, nb_id: &str, o: &AskOutcome, sent: u32, prompts: &[(u32, String)]) -> i32 {
    let mut v: Vec<(String, String)> = Vec::new();
    match o {
        AskOutcome::Done { inserts, pages } => {
            v.push(kv("status", "done"));
            v.push(kv("sent", sent.to_string()));
            v.push(kv("inserts", inserts.len().to_string()));
            for (i, ins) in inserts.iter().enumerate() {
                v.push(kv(&format!("insert.{i}.after"), ins.after_page_id.to_string()));
                v.push(kv(&format!("insert.{i}.png"), ins.png.to_string_lossy()));
                v.push(kv(&format!("insert.{i}.name"), ins.name.clone()));
                v.push(kv(&format!("insert.{i}.items"), items_text(&ins.items)));
                if let Some(k) = ins.bg_key {
                    v.push(kv(&format!("insert.{i}.key"), format!("{k:x}")));
                }
            }
            v.push(kv("pages", pages.len().to_string()));
            for (i, p) in pages.iter().enumerate() {
                v.push(kv(&format!("page.{i}"), format!("{},{:x},{},{}", p.page_id, p.fingerprint, p.len, p.mtime)));
            }
            v.push(kv("prompts", prompts.len().to_string()));
            for (i, (id, text)) in prompts.iter().enumerate() {
                v.push(kv(&format!("prompt.{i}"), format!("{id},{}", hex_encode(text))));
            }
        }
        AskOutcome::Queued => v.push(kv("status", "queued")),
        AskOutcome::Failed(m) => {
            v.push(kv("status", "failed"));
            v.push(kv("message", m.clone()));
        }
    }
    write_kv(&job_file(env, nb_id, "result"), &v)
}

/// The result of the last run of `nb_id` and how many pages it sent, left in place. None: there is none.
fn read_result(env: &AiEnv, nb_id: &str) -> Option<(AskOutcome, u32)> {
    let kv = read_kv(&job_file(env, nb_id, "result"), RESULT_MAX)?;
    let get = |k: &str| kv_get(&kv, k).unwrap_or("");
    let num = |k: &str| get(k).parse::<usize>().unwrap_or(0);
    let outcome = match get("status") {
        "done" => {
            let mut inserts = Vec::new();
            for i in 0..num("inserts").min(1000) {
                let (Ok(after), png) = (get(&format!("insert.{i}.after")).parse::<u32>(), get(&format!("insert.{i}.png"))) else { continue };
                if png.is_empty() {
                    continue;
                }
                let bg_key = u64::from_str_radix(get(&format!("insert.{i}.key")), 16).ok();
                inserts.push(PendingInsert { after_page_id: after, png: PathBuf::from(png), name: get(&format!("insert.{i}.name")).to_string(), bg_key, items: items_parse(get(&format!("insert.{i}.items"))) });
            }
            let mut pages = Vec::new();
            for i in 0..num("pages").min(100_000) {
                let f: Vec<&str> = get(&format!("page.{i}")).split(',').collect();
                if f.len() != 4 {
                    continue;
                }
                if let (Ok(page_id), Ok(fingerprint), Ok(len), Ok(mtime)) = (f[0].parse(), u64::from_str_radix(f[1], 16), f[2].parse(), f[3].parse()) {
                    pages.push(SentPage { page_id, fingerprint, len, mtime });
                }
            }
            AskOutcome::Done { inserts, pages }
        }
        "queued" => AskOutcome::Queued,
        "failed" => AskOutcome::Failed(get("message").to_string()),
        _ => AskOutcome::Failed("setup: unreadable result".to_string()),
    };
    Some((outcome, num("sent") as u32))
}

/// Runs one request in the child (or a test): the outcome, also written to `jobs/<nb_id>.result`.
pub fn ai_run(env: &AiEnv, nb_id: &str, now: i64) -> AskOutcome {
    if !id_ok(nb_id) {
        return AskOutcome::Failed("setup: bad notebook id".to_string());
    }
    let mut key = String::new();
    let mut work = Work { dir: work_dir(env, nb_id), keep_answers: false };
    let mut sent = 0;
    let mut prompts = Vec::new();
    let mut outcome = match run_steps(env, nb_id, now, &mut key, &work) {
        Ok(r) => {
            sent = r.sent;
            prompts = r.prompts;
            work.keep_answers = !r.inserts.is_empty();
            AskOutcome::Done { inserts: r.inserts, pages: r.pages }
        }
        Err(Stop::Retry) => AskOutcome::Queued,
        // (every text that can reach the result, the log or a toast is scrubbed of the key, then cut)
        Err(Stop::Fail(m)) => AskOutcome::Failed(cut_chars(&scrub(&m, &key), DETAIL_MAX + 16)),
    };
    if write_result(env, nb_id, &outcome, sent, &prompts) != 0 {
        qlog!("ask: cannot write the result for %s", nb_id);
        work.keep_answers = false;
        outcome = AskOutcome::Failed("setup: cannot write the result".to_string());
    }
    match &outcome {
        AskOutcome::Done { inserts, .. } => qlog!("ask: %s done, %d answer pages", nb_id, inserts.len() as i32),
        AskOutcome::Queued => qlog!("ask: %s waits for a connection", nb_id),
        AskOutcome::Failed(m) => qlog!("ask: %s failed: %s", nb_id, m.as_str()),
    }
    outcome
}

/// The bgjob entry (run_job, in the forked child): 0 answered, 1 not.
pub fn ai_job_run(id: &str, ai_dir: &str) -> i32 {
    let env = AiEnv { ai_dir: PathBuf::from(ai_dir), curl: curl_from_env() };
    if matches!(ai_run(&env, id, wall_time()), AskOutcome::Done { .. }) {
        0
    } else {
        1
    }
}

/// The result of the last run of `nb_id`, read and left where it is: the result file, the request and the
/// answer pictures all stay, so an answer that was paid for survives a crash before it is in the notebook
/// (and a new `ai_queue` is refused meanwhile). Whoever has dealt with it calls `ai_clear_work`.
pub fn ai_take_result(env: &AiEnv, nb_id: &str) -> Option<AskOutcome> {
    if !id_ok(nb_id) {
        return None;
    }
    read_result(env, nb_id).map(|r| r.0)
}

/// The prompt boxes the waiting Done result of `nb_id` followed: (box id, the text the model read in it,
/// empty for none), from its `prompt.{i}` lines. Empty with no result, a result that is not Done, or none
/// of these lines. Read it before `ai_clear_work`.
pub fn ai_result_prompts(env: &AiEnv, nb_id: &str) -> Vec<(u32, String)> {
    if !id_ok(nb_id) {
        return Vec::new();
    }
    let Some(kv) = read_kv(&job_file(env, nb_id, "result"), RESULT_MAX) else { return Vec::new() };
    let get = |k: &str| kv_get(&kv, k).unwrap_or("");
    if get("status") != "done" {
        return Vec::new();
    }
    (0..get("prompts").parse::<usize>().unwrap_or(0).min(10_000))
        .filter_map(|i| {
            let (id, hex) = get(&format!("prompt.{i}")).split_once(',').map_or((get(&format!("prompt.{i}")), ""), |(a, b)| (a, b));
            Some((id.trim().parse::<u32>().ok()?, hex_decode(hex.trim()).unwrap_or_default()))
        })
        .collect()
}

/// Ends the job of `nb_id` once its result is dealt with (a Done one applied and recorded, a failed one
/// told): removes the answer pictures, the result file and (unless a job is pending) the request. Never for
/// a Queued result, which is the retry's.
pub fn ai_clear_work(env: &AiEnv, nb_id: &str) {
    if !id_ok(nb_id) {
        return;
    }
    let _ = std::fs::remove_dir_all(work_dir(env, nb_id));
    let _ = std::fs::remove_file(job_file(env, nb_id, "result"));
    if !bg_pending(BgKind::AiQuery, nb_id) {
        let _ = std::fs::remove_file(job_file(env, nb_id, "req"));
    }
}

// ---- applying a result: the answer pages ----

/// Whether `paper` is the picture of an answer page of `nb` (Ask), by the notebook's answer state. Cheap for
/// every other paper and with no AI dir (one stat); what `store_new_page_paper` asks so a page added after an
/// answer page does not get the answer's picture.
pub fn ai_is_answer_paper(nb: &NotebookInfo, paper: PaperKind) -> bool {
    if !paper_is_image(paper) || paper_is_document(paper) || !id_ok(nb.id.as_str()) {
        return false;
    }
    let env = ai_env();
    let id = paper_image_id(paper);
    (env.ai_dir.is_dir() && answers_load(&env.ai_dir, nb.id.as_str()).pictures.contains(&id))
        // (a coach feedback page is no template either; its marks are not Ask's) // fork: Coach
        || crate::coach_feedback::is_feedback_picture(&crate::coach_feedback::feedback_store_dir(), nb.id.as_str(), id)
}

/// Whether `bytes` start like a PNG with a header of a sane size (a cheap check, no decoding).
fn png_looks_made(b: &[u8]) -> bool {
    if b.len() < 33 || !b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) || &b[12..16] != b"IHDR" {
        return false;
    }
    let dim = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (1..=8192).contains(&dim(16)) && (1..=8192).contains(&dim(20))
}

/// The largest answer picture taken (a typeset page is some 100 KB).
const PNG_MAX: u64 = 32 << 20;

/// Where an insert goes in `nb.page_ids`: right after `prev`'s page when that was this insert's group too (a
/// long answer stays in order), else after the page `anchor` names (the end when it is gone; `after` itself,
/// or the last page of the answer `after` is on, for a follow-up: `followup_anchor`), else (`after` 0) before
/// the first document page (the start when the notebook has none).
///
/// `to_end` (fork: Ask, an answer that is no follow-up and no brief): after the notebook's last page instead.
fn insert_at(nb: &NotebookInfo, papers: &[PaperKind], after: u32, anchor: u32, prev: Option<(u32, usize)>, to_end: bool) -> usize {
    if let Some((_, at)) = prev.filter(|(a, _)| *a == after) {
        return at + 1;
    }
    if to_end {
        return nb.page_ids.len();
    }
    if after != 0 {
        return nb.page_ids.iter().position(|&p| p == anchor).map_or(nb.page_ids.len(), |i| i + 1);
    }
    papers.iter().position(|&p| paper_is_document(p)).unwrap_or(0)
}

/// What one insert came to: a page (its index) or nothing, its picture being gone for good.
enum Applied {
    Page { at: usize, added: bool, paper: PaperKind },
    Skipped,
}

/// The answer picture of `ins` in the notebook's bg/ (its id claimed by content, the PNG copied as it is) and
/// a page on it: the page the notebook already has on that picture (an earlier, unfinished run put it there)
/// or a new one at `at`.
///
/// `anchor` is the page the new page goes after (`followup_anchor` of the page the insert is after).
fn apply_one(nb: &mut NotebookInfo, papers: &mut Vec<PaperKind>, bgdir: &str, ins: &PendingInsert, anchor: u32, prev: Option<(u32, usize)>, to_end: bool) -> Result<Applied, String> {
    let name = |e: &dyn std::fmt::Display| format!("{}: {e}", ins.png.display());
    let bytes = match std::fs::metadata(&ins.png).and_then(|m| if m.len() <= PNG_MAX { std::fs::read(&ins.png) } else { Err(std::io::ErrorKind::InvalidData.into()) }) {
        Ok(b) => b,
        // gone for good (or no PNG): a run that failed on it every time would keep its job for ever
        Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.kind() == std::io::ErrorKind::InvalidData => {
            qlog!("ask: answer picture %s is not there; left out", ins.png.to_string_lossy().as_ref());
            return Ok(Applied::Skipped);
        }
        Err(e) => return Err(name(&e)),
    };
    // (the child worked the key out; a picture with no key, or one that no longer looks like the PNG it made, is decoded here)
    let key = match ins.bg_key.filter(|_| png_looks_made(&bytes)) {
        Some(k) => k,
        None => {
            let mut pic = BgPicture::default();
            let mut why = "";
            match bgimage_decode(&bytes, &mut pic, &mut why) {
                0 => {}
                -2 => return Err(format!("{}: out of memory", ins.png.display())),
                _ => {
                    qlog!("ask: answer picture %s does not decode (%s); left out", ins.png.to_string_lossy().as_ref(), why);
                    return Ok(Applied::Skipped);
                }
            }
            bgimage_key(&pic)
        }
    };
    let mut ix = BgIndex::default();
    let (mut id, mut added) = (0u32, false);
    if mkdir_p(bgdir) != 0 || bgindex_load(bgdir, &mut ix) != 0 || bgindex_claim(&mut ix, bgdir, key, &mut id, &mut added) != 0 {
        return Err("cannot take a picture id".to_string());
    }
    // (the index first: a crash after it leaves an id with no file, which the next run fills in)
    if added && bgindex_save(bgdir, &ix) != 0 {
        return Err("cannot write bg/index.ini".to_string());
    }
    let mut file = String::new();
    bgimage_file(bgdir, id, &mut file, 800);
    if !Path::new(&file).exists() && write_file_atomic(&file, &bytes) != 0 {
        return Err(format!("cannot write {file}"));
    }
    let paper = paper_image(PAPER_ROLE_TEMPLATE, id);
    // A page on this picture is already there when an earlier run was cut short after adding it: not added twice.
    if let Some(at) = papers.iter().position(|&p| p == paper) {
        return Ok(Applied::Page { at, added: false, paper });
    }
    let at = insert_at(nb, papers, ins.after_page_id, anchor, prev, to_end);
    // (the notebook's own paper as the page is made: what a page added after an answer page gets, store_new_page_paper)
    if store_add_page(nb, at as i32, nb.paper) != 0 {
        return Err("cannot add a page".to_string());
    }
    let at = at.min(nb.page_ids.len() - 1);
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(nb, &mut w, &mut h);
    let mut page: Option<Box<Page>> = None;
    let put = store_load_page(nb, at as i32, w, h, &mut page) == 0
        && page.as_deref_mut().is_some_and(|p| {
            p.paper = paper;
            store_save_page(nb, at as i32, p) == 0
        });
    if !put {
        // (the blank page it made goes back to the trash, so the next run starts from what the owner had)
        let _ = store_delete_page(nb, at as i32);
        return Err("cannot write the answer page".to_string());
    }
    papers.insert(at, paper);
    Ok(Applied::Page { at, added: true, paper })
}

/// Puts the answer pages of the Done result waiting for `nb` into it, each as a role 0 picture page (never a
/// document page, which would shift Zotero ink sync's count) just after the page it answers (the end when that
/// page is gone, before the first document page for 0), a long answer's pages in order. Then it names them,
/// records the marks, the answer pages, the pictures and the fingerprints of the pages the run covered in
/// `answers/<nb>.ini`, and only then removes the job's files (`ai_clear_work`). Returns how many pages it added.
///
/// Safe to run again: with no Done result it does nothing (Ok(0)), and a run cut short by an error (the result
/// is kept, Err) or a crash adds no page twice, since a page already on an answer's picture is that answer's.
/// The notebook may be open: `nb` is its info, but its page names (nav.ini) are written here, so an open editor
/// reloads them, and its current index is its own to follow.
pub fn ai_apply_pending(nb: &mut NotebookInfo, env: &AiEnv) -> Result<u32, String> {
    let nb_id = nb.id.as_str().to_string();
    let Some(AskOutcome::Done { inserts, pages }) = ai_take_result(env, &nb_id) else { return Ok(0) };
    // (the result file stays until ai_clear_work, so the prompt lines can be read at any point before it)
    let prompts = ai_result_prompts(env, &nb_id);
    let mut state = answers_load(&env.ai_dir, &nb_id);
    let (added, failure) = apply_inserts(nb, &nb_id, &mut state, &inserts, None, InsertMode::AnswersAtEnd)?;
    if let Some(e) = failure {
        // (what was done is kept, the pages the run covered are not recorded: the result is still to apply)
        let _ = answers_save(&env.ai_dir, &nb_id, &state);
        return Err(e);
    }
    for p in &pages {
        record_page(&mut state, p.page_id, p.fingerprint, p.len, p.mtime);
    }
    if answers_save(&env.ai_dir, &nb_id, &state) != 0 {
        return Err("cannot save the answer state".to_string());
    }
    // the boxes the run followed are asked now, with the reader's words as the model read them
    if !prompts.is_empty() {
        for (id, text) in &prompts {
            if let Some(b) = state.prompts.boxes.iter_mut().find(|b| b.id == *id) {
                b.asked = true;
                if !text.is_empty() {
                    b.text = text.clone();
                }
            }
        }
        if prompts_save(&env.ai_dir, &nb_id, &state.prompts) != 0 {
            return Err("cannot save the prompt boxes".to_string());
        }
    }
    ai_clear_work(env, &nb_id);
    Ok(added)
}

/// Puts `inserts` (typeset pictures) into `nb` as template-role picture pages, the way `ai_apply_pending` puts
/// an Ask's answers in, but for pages that are no answers (the book digest's recap, outline and proposed
/// chapters). `tag` is `recap`, `outline` or `split`: the pages are recorded under it in `answers/<nb>.ini`
/// (`digest_pages`, and `pictures`), not as answer pages, and before they go in the pages that carry the same tag
/// and have not been written on are deleted (an old recap is replaced). A tagged page that has strokes, or a
/// link from or to it, or is the open page, is the reader's: it stays and loses its tag. An insert that was to go
/// after a page deleted this way goes after the page before that one. Returns how many pages it added; the
/// picture files and the result they came from are the caller's to clear. `tag` None is no digest page (Ask's own).
pub fn ai_apply_inserts(nb: &mut NotebookInfo, env: &AiEnv, inserts: &[PendingInsert], tag: Option<&str>) -> Result<u32, String> {
    let nb_id = nb.id.as_str().to_string();
    let mut state = answers_load(&env.ai_dir, &nb_id);
    let (added, failure) = apply_inserts(nb, &nb_id, &mut state, inserts, tag, InsertMode::Anchored)?;
    let saved = answers_save(&env.ai_dir, &nb_id, &state) == 0;
    match failure {
        Some(e) => Err(e),
        None if saved => Ok(added),
        None => Err("cannot save the answer state".to_string()),
    }
}

/// The digest pages tagged `tag` go, as a new recap, outline or list of chapters takes the old one's place: for
/// the proposed chapters once Use these chapters or Discard settled them. A page the reader wrote on, linked or
/// renamed stays and loses its tag; so does the open page (`nb.last_page`): the caller moves off it first.
/// Returns how many pages were deleted.
pub fn ai_retire_digest_pages(nb: &mut NotebookInfo, env: &AiEnv, tag: &str) -> Result<u32, String> {
    let nb_id = nb.id.as_str().to_string();
    let mut state = answers_load(&env.ai_dir, &nb_id);
    if !state.digest_pages.values().any(|t| t.as_str() == tag) {
        return Ok(0);
    }
    let open_id = nb.page_ids.get(nb.last_page.max(0) as usize).copied();
    let mut nav = Nav::default();
    nav_init(&mut nav);
    if nav_load(&nb_id, &mut nav) != 0 || !nav.writable {
        return Err("the page names cannot be read".to_string());
    }
    let (deleted, _) = retire_digest_pages(nb, &mut state, &nav, tag, open_id);
    // (the deleted pages' names go from nav.ini; their links were none, or the page would have stayed)
    if !deleted.is_empty() && nav_save(&nb_id, &mut nav, nb) != 0 {
        qlog!("digest: deleted pages' names left for a later save");
    }
    if answers_save(&env.ai_dir, &nb_id, &state) != 0 {
        return Err("cannot save the answer state".to_string());
    }
    Ok(deleted.len() as u32)
}

/// The tagged pages (`tag`) of the notebook that are no longer the digest's: pages with ink, links or the open
/// page keep, and lose the tag in `state`; the rest are deleted (the page file goes to the trash). Returns the
/// ids of the pages deleted and of the pages kept.
fn retire_digest_pages(nb: &mut NotebookInfo, state: &mut NotebookAnswers, nav: &Nav, tag: &str, open_id: Option<u32>) -> (Vec<u32>, Vec<u32>) {
    let empty = empty_page_file_len();
    let mut tagged: Vec<u32> = state.digest_pages.iter().filter(|(_, t)| t.as_str() == tag).map(|(p, _)| *p).collect();
    tagged.sort_unstable();
    let (mut deleted, mut kept) = (Vec::new(), Vec::new());
    for pid in tagged {
        state.digest_pages.remove(&pid);
        let Some(at) = nb.page_ids.iter().position(|&p| p == pid) else { continue };
        if !digest_page_replaceable(nb, nav, pid, empty, tag) || open_id == Some(pid) || nb.page_ids.len() <= 1 || store_delete_page(nb, at as i32) != 0 {
            kept.push(pid);
        } else {
            deleted.push(pid);
        }
    }
    (deleted, kept)
}

/// Whether `name` is one the book digest gives its pages tagged `tag` (a missing name counts: the digest named it,
/// the reader cleared it): the recap's "Where was I? ... date", the outline's "Book outline" and the proposal's
/// "Proposed chapters", with " (2)", " (3)" on the later pages of one made of several.
pub fn digest_given_name(tag: &str, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return true;
    }
    let base = match tag {
        "recap" => return name.starts_with(tr("Where was I? \u{b7} %s").split("%s").next().unwrap_or("").trim_end()),
        "outline" => tr("Book outline"),
        _ => tr("Proposed chapters"),
    };
    match name.strip_prefix(base) {
        Some("") => true,
        Some(rest) => rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        None => false,
    }
}

/// Whether the digest page `pid` of `nb`, tagged `tag`, may be replaced by a new one: it has no strokes (its file
/// is no bigger than an empty page's, `empty` = `empty_page_file_len()`; a stat only, a size that cannot be read
/// counts as written on), no link goes from or to it (`nav`: links.ini) and its name is still the one the digest
/// gave it (a page the reader renamed is theirs, as one they wrote on).
pub(crate) fn digest_page_replaceable(nb: &NotebookInfo, nav: &Nav, pid: u32, empty: u64, tag: &str) -> bool {
    let inked = file_stat(Path::new(&store_page_file_path(nb, pid))).is_none_or(|(len, _)| len > empty);
    let linked = nav.links.iter().any(|l| l.pid == pid || crate::nav::target_page(l.target.as_bytes()) == pid);
    let renamed = !digest_given_name(tag, nav_name(nav, pid));
    !inked && !linked && !renamed
}

/// `after` as it is once the pages in `deleted` are gone from `old_ids`: the nearest page before it that is not.
pub(crate) fn after_deleted(after: u32, deleted: &[u32], old_ids: &[u32]) -> u32 {
    let mut after = after;
    while deleted.contains(&after) {
        after = match old_ids.iter().position(|&p| p == after) {
            Some(i) if i > 0 => old_ids[i - 1],
            _ => 0,
        };
    }
    after
}

/// `apply_inserts` for the feedback store: the inserts go into `nb` and are recorded in `state` (the caller
/// saves it), no tag. fork: Coach
pub(crate) fn apply_inserts_into(nb: &mut NotebookInfo, state: &mut NotebookAnswers, inserts: &[PendingInsert]) -> Result<(u32, Option<String>), String> {
    let id = nb.id; // (Copy: the borrow of nb ends here)
    apply_inserts(nb, id.as_str(), state, inserts, None, InsertMode::Anchored)
}

/// Where `apply_inserts` puts pages. fork: Ask
#[derive(Clone, Copy, PartialEq, Eq)]
enum InsertMode {
    /// after the page each insert names (the digest's pages, Coach feedback)
    Anchored,
    /// Ask's answers: at the end of the notebook, except a follow-up (after the answer it goes on) and a page for
    /// before the document (after_page_id 0); the answer section's boundary is stored as they go in
    AnswersAtEnd,
}

/// The pages of `inserts` put into `nb`, named, and recorded in `state` (the caller saves it): how many were
/// added, and the error that stopped the run, if one did (what was done is kept). Err only for a notebook that is
/// not there. See `ai_apply_pending` and `ai_apply_inserts`.
fn apply_inserts(nb: &mut NotebookInfo, nb_id: &str, state: &mut NotebookAnswers, inserts: &[PendingInsert], tag: Option<&str>, mode: InsertMode) -> Result<(u32, Option<String>), String> {
    let mut bgdir = String::new();
    if bgimage_dir(nb_id, &mut bgdir, 700) != 0 {
        return Err("no such notebook".to_string());
    }
    let open_id = nb.page_ids.get(nb.last_page.max(0) as usize).copied();
    let mut nav = Nav::default();
    nav_init(&mut nav);
    if nav_load(nb_id, &mut nav) != 0 {
        qlog!("ask: page names could not be read; the answer pages stay unnamed");
    }
    // A new recap, outline or list of chapters replaces the one before it, if the reader did not write on that.
    let mut kept: Vec<u32> = Vec::new();
    let mut remapped: Vec<PendingInsert> = Vec::new();
    if let Some(t) = tag {
        let old_ids = nb.page_ids.clone();
        let (deleted, k) = retire_digest_pages(nb, state, &nav, t, open_id);
        kept = k;
        if !deleted.is_empty() {
            remapped = inserts.iter().map(|i| PendingInsert { after_page_id: after_deleted(i.after_page_id, &deleted, &old_ids), ..i.clone() }).collect();
        }
    }
    let inserts = if remapped.is_empty() { inserts } else { &remapped[..] };
    let mut papers: Vec<PaperKind> = (0..nb.npages()).map(|i| store_page_paper(nb, i)).collect();
    // (a page of the reader's that stays is not the page of a new picture, even with the same one)
    for pid in &kept {
        if let Some(i) = nb.page_ids.iter().position(|p| p == pid) {
            papers[i] = PAPER_BLANK;
        }
    }
    let (mut added, mut failure) = (0u32, None);
    let mut prev: Option<(u32, usize)> = None;
    // fork: Ask — the section as it is before the new answers go in, and the first answer put at the end
    let at_end = mode == InsertMode::AnswersAtEnd;
    let section_before = if at_end {
        let feedback = crate::coach_feedback::feedback_page_ids(nb, &crate::coach_feedback::feedback_store_dir());
        answers_boundary(state, &nb.page_ids, &generated_pages(state, &feedback))
    } else {
        None
    };
    let mut first_at_end: Option<u32> = None;
    if state.legacy_continuations {
        // (a state written before continuation pages were recorded: what it guessed is recorded now, from the pages as they are)
        state.continuations = guess_continuations(state, &nb.page_ids);
        state.legacy_continuations = false;
    }
    for ins in inserts {
        // (found from the state as it is when this insert is applied: the pages of an earlier insert of this
        // run are in it, so a follow-up never lands between them)
        let anchor = followup_anchor(state, &nb.page_ids, ins.after_page_id);
        // (an insert that goes on after the one before it is a long answer's next page)
        let chained = prev.is_some_and(|(a, _)| a == ins.after_page_id);
        let to_end = at_end && ins.after_page_id != 0 && !state.answer_pages.contains_key(&ins.after_page_id);
        match apply_one(nb, &mut papers, &bgdir, ins, anchor, prev, to_end) {
            Ok(Applied::Skipped) => {}
            Ok(Applied::Page { at, added: new, paper }) => {
                let pid = nb.page_ids[at];
                added += new as u32;
                if to_end && !chained && first_at_end.is_none() {
                    first_at_end = Some(pid);
                }
                prev = Some((ins.after_page_id, at));
                if nav_name(&nav, pid).is_empty() {
                    // (the number is the answered page's now, with the answers before this one already in)
                    let _ = nav_set_name(&mut nav, pid, &resolve_page_name(&ins.name, nb, ins.after_page_id));
                }
                state.pictures.insert(paper_image_id(paper));
                if let Some(t) = tag {
                    // (a digest page answers no page: it is no follow-up's anchor and has no badge to come from)
                    state.digest_pages.insert(pid, t.to_string());
                    continue;
                }
                state.answer_pages.insert(pid, ins.after_page_id);
                if chained {
                    state.continuations.insert(pid);
                }
                for it in &ins.items {
                    state.items.retain(|o| o.n != it.n);
                    state.items.push(MarkItem { n: it.n, page_id: it.page_id, box_k: it.box_k, answer_page_id: pid, quote: it.quote.clone() });
                    state.next_n = state.next_n.max(it.n.saturating_add(1));
                }
            }
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    // fork: Ask — the answer section, stored once answers go at the end: where it was (a stored boundary still valid,
    // or the answers the notebook already ended with), else the first answer put at the end now
    if let Some(first) = first_at_end {
        if state.section_start.is_none() || state.section_start != section_before {
            state.section_start = section_before.or(Some(first));
        }
    }
    let _ = nav_save(nb_id, &mut nav, nb);
    // the notebook is left on the page it was left on, wherever the new pages went before it
    if let Some(i) = open_id.and_then(|id| nb.page_ids.iter().position(|&p| p == id)) {
        if i as i32 != nb.last_page {
            nb.last_page = i as i32;
            let _ = store_save_info(nb);
        }
    }
    Ok((added, failure))
}

// ---- what the user is told ----

/// The toast for an outcome; `sent` is how many pages the run sent to the model.
pub fn ai_result_message(o: &AskOutcome, sent: u32) -> String {
    match o {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's answers are done and wait to be put in the notebook.
        AskOutcome::Done { inserts, .. } if !inserts.is_empty() => tr("Gemini's answers are ready").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): every page with marks was already answered, so nothing was sent to Gemini.
        AskOutcome::Done { .. } if sent == 0 => tr("No new marks to explain").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): Gemini read the marked pages and found no mark to explain.
        AskOutcome::Done { .. } => tr("Gemini found nothing to explain").to_string(),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini could not be reached; the question is kept and asked again later.
        AskOutcome::Queued => tr("Ask: no connection, will retry later").to_string(),
        AskOutcome::Failed(m) => {
            let (key, detail) = m.split_once(':').map_or((m.as_str(), ""), |(k, d)| (k.trim(), d.trim()));
            match key {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the Gemini API key in ai/gemini_key is missing or was refused.
                "key" => tr("Ask failed: Gemini API key missing or refused").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): this month's budget for Gemini is used up.
                "cap" => tr("Ask paused: this month's Gemini budget is used up").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the pages are too big to send to Gemini in one request.
                "too_large" => tr("Ask failed: the pages are too big to send").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's safety filter stopped the question or the answer.
                "blocked" => tr("Ask failed: Gemini's safety filter stopped it").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's answer was cut off, so none of it was used.
                "truncated" => tr("Ask failed: Gemini's answer was cut off").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's answer could not be read, so none of it was used.
                "bad_answer" => tr("Ask failed: Gemini's answer was unreadable").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): there is no page to ask about.
                "no_pages" => tr("Ask failed: no pages to ask about").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the Handwritten prompt query found no prompt box on the pages to follow (the box was deleted, or was already answered).
                "no_prompt" => tr("Ask: no prompt box to follow").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): Grade quiz was asked again in a vocabulary quiz notebook whose grades are already in. // fork: Vocab
                "quiz_graded" => tr("This quiz is already graded").to_string(),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): asking Gemini failed; %s is a short English reason.
                _ => cformat!(tr("Ask failed: %s"), if detail.is_empty() { key } else { detail }),
            }
        }
    }
}

/// The toast for a finished job of `nb_id`. A failed run's files go with it (nothing is left to do); an
/// answer waits for the UI to apply it, and a queued request for its retry.
pub fn ai_finished_message(env: &AiEnv, nb_id: &str) -> String {
    match read_result(env, nb_id) {
        Some((o, sent)) => {
            let msg = ai_result_message(&o, sent);
            if matches!(o, AskOutcome::Failed(_)) {
                ai_clear_work(env, nb_id);
            }
            msg
        }
        None => {
            ai_clear_work(env, nb_id);
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): a question to Gemini ended without saying how; grimoire.log (a file name) has the reason.
            tr("Ask failed: see grimoire.log").to_string()
        }
    }
}

/// The toast for answer pages that were put into the open notebook.
pub fn ai_added_message(pages: u32) -> String {
    // TRANSLATORS: a toast (about 1700 px at 44 px in bold): Gemini's answers were added to the notebook as new pages (%d of them), each after the page it answers.
    cformat!(ng_("%d answer page added", "%d answer pages added", pages as i64), pages as i32)
}

/// poll_jobs's end of an Ask: its result as one toast. When that notebook is the one open, its answer is put in
/// at once (the pages, then the toast says how many); else it waits for the notebook's next open.
pub fn ai_job_finished(a: &mut App, nb_id: &str) {
    crate::vocab_review::vocab_due_invalidate(); // fork: Vocab (a Vocab or Grade quiz run fills the deck's inbox)
    crate::digest_job::digest_plan_invalidate(nb_id); // fork: Digest (a Digest-level run writes the plan file)
    let msg = ai_finished_message(&ai_env(), nb_id);
    let msg = match crate::editor::editor_ask_apply(a, nb_id) {
        Some(Ok(n)) if n > 0 => ai_added_message(n),
        Some(Err(e)) => {
            qlog!("ask: could not add the answers: %s", e.as_str());
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's answers came but could not be put into the notebook (the storage may be full); they are kept and tried again when the notebook is opened.
            tr("Ask: couldn't add the answers, will retry").to_string()
        }
        _ => msg,
    };
    app_toast(a, &msg, 6000);
}

//! fork: Two-way GitHub (docs/superpowers/specs/2026-12-08-two-way-github-design.md): PDFs put under a
//! Send destination's `fetch = to-kindle/` folder come into the Library. A background job (BgKind::GithubFetch)
//! lists the fetch folder's subtree, downloads each new PDF into `import/<Folder>/` (a hidden temp name the import scan
//! ignores, then a rename), remembers its blob in `send/fetched.tsv` and moves the fetched files to
//! `<fetch>done/` in one commit. The import scan does the rest (its source.ini dedupe skips duplicates).
//! Networking is net_curl's runner: the token reaches curl only through its `-K` file, never argv or a log.

use crate::coach_feedback::{feedback_dir, feedback_ingest, is_feedback_blob, Ingested, FEEDBACK_MAX_BYTES};
use crate::net_curl::{curl_run, CurlCall, NetError};
use crate::prelude::*;
use crate::send_config::{send_load_destinations, send_read_destinations, Destination};
use crate::send_github::{gh_scrub, send_read_token, SendError, GH_API, SEND_MAX_PDF_BYTES};
use crate::zotero_bridge::{json_quote, jstr, jtok, parse_json};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const FETCHED_FILE: &str = "fetched.tsv";
pub const FETCH_STATE_FILE: &str = "fetch.ini";
/// The automatic check runs at most this often (seconds).
pub const FETCH_INTERVAL_S: i64 = 15 * 60;

const ATTEMPTS: usize = 3;
const RESP_CAP: u64 = 1 << 20;
/// A recursive tree listing: GitHub cuts its own at about 7 MB.
const TREE_CAP: u64 = 16 << 20;
const FETCHED_MAX: usize = 4 << 20;
const FOLDER_CAP: usize = 64;
const NAME_CAP: usize = 128;
const WORK_DIR: &str = "fetch-tmp";
/// An automatic run downloads at most this many PDFs; the next check takes the rest.
pub const FETCH_AUTO_MAX: usize = 5;
/// What `--max-filesize` allows beyond a blob's listed size.
pub const FETCH_SIZE_SLACK: u64 = 4096;
/// How long the automatic check waits for the Wi-Fi status it asked for.
pub const FETCH_STATUS_WAIT_MS: u32 = 30_000;
/// After a check found no Wi-Fi, the next one is asked for this much later (seconds).
pub const FETCH_OFFLINE_RETRY_S: i64 = 120;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeBlob {
    pub path: String,
    pub sha: String,
    pub size: u64,
    pub mode: String,
}

/// A blob to fetch, and where it goes: `folder` under import/ ("" for the Library root) and its file name.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchPick {
    pub blob: TreeBlob,
    pub folder: String,
    pub name: String,
}

pub struct FetchEnv {
    pub send_dir: PathBuf,
    pub curl: String,
    /// Grimoire's import/ folder (`<store_root()>/import`).
    pub import_dir: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FetchResult {
    pub error: Option<SendError>,
    /// PDFs written into import/ by this run
    pub fetched: usize,
    /// a move commit went in (and none failed)
    pub moved: bool,
    /// the first PDF skipped for want of free space ("" none); it is neither recorded nor moved
    pub no_space: String,
    /// that PDF's blob sha (an automatic run warns once a blob)
    pub no_space_sha: String,
    /// PDFs still in the fetch folder whose blob was fetched before (moved to done/ without a download)
    pub already: usize,
    /// the first of them, as its file name
    pub already_name: String,
    /// GitHub cut the folder's listing short: some files were not seen
    pub truncated: bool,
    /// the last destination's `owner/name` (the Forbidden toast names it)
    pub repo: String,
    /// fork: Coach — feedback files queued by this run: (the notebook's name, how many remarks)
    pub feedback: Vec<(String, u32)>,
    /// fork: Coach — feedback files for a notebook that is not on this Kindle (fetched and moved all the same)
    pub feedback_missing: usize,
    /// fork: Coach — feedback files that could not be used (not valid, or empty): fetched and moved all the same
    pub feedback_bad: usize,
}

// ---- pure parts ----

fn num_u64(text: &[u8], t: &JsonTok) -> Option<u64> {
    if t.type_ != JsonType::Number {
        return None;
    }
    std::str::from_utf8(&text[t.start as usize..t.end as usize]).ok()?.parse().ok()
}

/// The blobs of a `git/trees/{sha}?recursive=1` answer and its `truncated` flag. None: not such an answer.
pub fn fetch_parse_tree(body: &[u8]) -> Option<(Vec<TreeBlob>, bool)> {
    let (toks, n) = parse_json(body)?;
    let toks = &toks[..n.max(0) as usize];
    let (arr, at) = jtok(body, toks, 0, "tree")?;
    if at.type_ != JsonType::Array {
        return None;
    }
    let truncated = jtok(body, toks, 0, "truncated").is_some_and(|(_, t)| t.type_ == JsonType::True);
    let mut out = Vec::new();
    let mut it = arr + 1;
    for _ in 0..at.size {
        if it < 0 || it as usize >= toks.len() {
            break;
        }
        let item = it;
        it = toks[it as usize].next;
        if toks[item as usize].type_ != JsonType::Object {
            continue;
        }
        if jstr(body, toks, item, "type", 16).as_deref() != Some("blob") {
            continue;
        }
        let (Some(path), Some(sha)) = (jstr(body, toks, item, "path", 4096), jstr(body, toks, item, "sha", 128)) else { continue };
        let mode = jstr(body, toks, item, "mode", 16).unwrap_or_else(|| "100644".into());
        let size = jtok(body, toks, item, "size").and_then(|(_, t)| num_u64(body, t)).unwrap_or(u64::MAX);
        out.push(TreeBlob { path, sha, size, mode });
    }
    Some((out, truncated))
}

fn is_pdf(name: &str) -> bool {
    name.len() > 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".pdf")
}

fn safe(s: &str, cap: usize) -> String {
    let mut o = String::new();
    export_safe_name(s, &mut o, cap);
    o
}

/// Where a file at `rel` (its path under the fetch folder) goes: the Library folder of its first folder
/// (deeper ones flatten to it; "" for a file directly in the fetch folder) and a safe file name.
pub fn fetch_map(rel: &str) -> (String, String) {
    let segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    let last = segs.last().copied().unwrap_or("");
    let mut folder = if segs.len() > 1 { safe(segs[0], FOLDER_CAP) } else { String::new() };
    // (import/done is the import scan's own: never a Library folder)
    if folder.eq_ignore_ascii_case("done") {
        folder.push('_');
    }
    let (stem, ext) = if is_pdf(last) { last.split_at(last.len() - 4) } else { (last, ".pdf") };
    let name = format!("{}{ext}", safe(stem, NAME_CAP - 4));
    (folder, name)
}

/// The path a fetched file moves to: `<prefix>done/<its path under prefix>`.
pub fn fetch_done_path(prefix: &str, path: &str) -> String {
    format!("{prefix}done/{}", path.strip_prefix(prefix).unwrap_or(path))
}

/// The PDFs to fetch under `prefix` (not under its done/, at most 50 MB, blobs not in `fetched`), the
/// ones fetched before that still sit there (their move to done/ is due again; feedback files among them),
/// and the coach feedback files to fetch (`feedback/<name>.feedback.json`, blobs not in `fetched`). // fork: Coach
pub fn fetch_pick(blobs: &[TreeBlob], prefix: &str, fetched: &[String]) -> (Vec<FetchPick>, Vec<TreeBlob>, Vec<TreeBlob>) {
    let (mut picks, mut left, mut feedback) = (Vec::new(), Vec::new(), Vec::new());
    for b in blobs {
        let Some(rel) = b.path.strip_prefix(prefix) else { continue };
        let first = rel.split('/').next().unwrap_or("");
        if rel.contains('/') && first.eq_ignore_ascii_case("done") {
            continue;
        }
        let is_feedback = is_feedback_blob(rel); // fork: Coach
        if !is_feedback && !is_pdf(rel.rsplit('/').next().unwrap_or("")) {
            continue;
        }
        if fetched.contains(&b.sha) {
            left.push(b.clone());
            continue;
        }
        if is_feedback {
            feedback.push(b.clone());
            continue;
        }
        if b.size > SEND_MAX_PDF_BYTES {
            qlog!("fetch: %s is too large, skipped", b.path.as_str());
            continue;
        }
        let (folder, name) = fetch_map(rel);
        picks.push(FetchPick { blob: b.clone(), folder, name });
    }
    (picks, left, feedback)
}

/// The `POST git/trees` body that moves `moves` (paths under `prefix`) to `<prefix>done/`.
pub fn fetch_move_tree_json(base_tree: &str, prefix: &str, moves: &[TreeBlob]) -> String {
    let mut entries = Vec::new();
    for m in moves {
        let mode = json_quote(&m.mode);
        entries.push(format!("{{\"path\":{},\"mode\":{mode},\"type\":\"blob\",\"sha\":null}}", json_quote(&m.path)));
        entries.push(format!("{{\"path\":{},\"mode\":{mode},\"type\":\"blob\",\"sha\":{}}}", json_quote(&fetch_done_path(prefix, &m.path)), json_quote(&m.sha)));
    }
    format!("{{\"base_tree\":{},\"tree\":[{}]}}", json_quote(base_tree), entries.join(","))
}

/// Whether the automatic check is due: the Library in front, no fetch queued or running, and 15 minutes since
/// the last (a clock that went back counts as due). Wi-Fi is asked about after (fetch_tick_step).
pub fn fetch_due(now: i64, last: Option<i64>, library: bool, busy: bool) -> bool {
    library && !busy && last.is_none_or(|l| now < l || now - l >= FETCH_INTERVAL_S)
}

/// Where the automatic check is: idle, or waiting since `now_ms` for the Wi-Fi status it asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FetchGate {
    #[default]
    Idle,
    Asked(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FetchStep {
    /// nothing to do this tick
    Wait,
    /// ask the Wi-Fi helper for a fresh status (once), then decide on a later tick
    AskStatus,
    /// the fresh status says connected: queue the fetch
    Queue,
    /// not connected (or no answer in time): try again later
    Skip,
}

/// The automatic check's next step. The status read is the one wifi.rs holds once its job is done (or after
/// FETCH_STATUS_WAIT_MS, whatever it holds then).
pub fn fetch_tick_step(due: bool, gate: FetchGate, wifi_busy: bool, connected: Option<bool>, now_ms: u32) -> FetchStep {
    match gate {
        FetchGate::Idle if due => FetchStep::AskStatus,
        FetchGate::Idle => FetchStep::Wait,
        FetchGate::Asked(at) if wifi_busy && now_ms.wrapping_sub(at) < FETCH_STATUS_WAIT_MS => FetchStep::Wait,
        FetchGate::Asked(_) if connected == Some(true) => FetchStep::Queue,
        FetchGate::Asked(_) => FetchStep::Skip,
    }
}

/// An automatic run's no-space warning, once a blob: false (and `r.no_space` cleared) when `warned` has its
/// sha already; otherwise the sha is added (the list kept to the last 50).
pub fn fetch_warn_once(warned: &mut Vec<String>, r: &mut FetchResult) -> bool {
    if r.no_space.is_empty() {
        return false;
    }
    if warned.contains(&r.no_space_sha) {
        r.no_space.clear();
        return false;
    }
    warned.push(r.no_space_sha.clone());
    let over = warned.len().saturating_sub(50);
    warned.drain(..over);
    true
}

/// The sha of the subtree `name` in a `git/trees/{sha}` answer (not recursive). None: no such folder.
pub fn fetch_tree_child(body: &[u8], name: &str) -> Option<String> {
    let (toks, n) = parse_json(body)?;
    let toks = &toks[..n.max(0) as usize];
    let (arr, at) = jtok(body, toks, 0, "tree")?;
    if at.type_ != JsonType::Array {
        return None;
    }
    let mut it = arr + 1;
    for _ in 0..at.size {
        if it < 0 || it as usize >= toks.len() {
            break;
        }
        let item = it;
        it = toks[it as usize].next;
        if toks[item as usize].type_ == JsonType::Object
            && jstr(body, toks, item, "type", 16).as_deref() == Some("tree")
            && jstr(body, toks, item, "path", 4096).as_deref() == Some(name)
        {
            return jstr(body, toks, item, "sha", 128);
        }
    }
    None
}

// ---- fetched.tsv ----

/// The blob shas listed in `<send_dir>/fetched.tsv` (`repo \t path \t sha` lines; others ignored).
pub fn fetched_load(send_dir: &Path) -> Vec<String> {
    let Some(b) = read_file_max(&send_dir.join(FETCHED_FILE).to_string_lossy(), FETCHED_MAX) else { return Vec::new() };
    String::from_utf8_lossy(&b)
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 3 && !f[2].is_empty()).then(|| f[2].to_string())
        })
        .collect()
}

/// Appends one line to fetched.tsv. 0 on success; a field with a tab or a line break is refused.
pub fn fetched_append(send_dir: &Path, repo: &str, path: &str, sha: &str) -> i32 {
    use std::io::Write;
    if [repo, path, sha].iter().any(|f| f.is_empty() || f.contains(['\t', '\n', '\r'])) {
        return -1;
    }
    if mkdir_p(&send_dir.to_string_lossy()) != 0 {
        return -1;
    }
    let f = std::fs::OpenOptions::new().create(true).append(true).open(send_dir.join(FETCHED_FILE));
    match f.and_then(|mut f| f.write_all(format!("{repo}\t{path}\t{sha}\n").as_bytes()).and_then(|_| f.sync_all())) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

// ---- the job (forked child) ----

fn token_ok(t: &str) -> bool {
    !t.is_empty() && !t.chars().any(|c| c == '"' || c == '\\' || c.is_whitespace() || c.is_control())
}

fn branch_ok(b: &str) -> bool {
    !b.is_empty() && !b.starts_with('/') && !b.contains("..") && !b.chars().any(|c| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
}

fn sha_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// A path for a URL: each segment percent-encoded where it is not a plain character.
fn url_path(p: &str) -> String {
    let mut o = String::new();
    for &c in p.as_bytes() {
        if c.is_ascii_alphanumeric() || b"-._~/".contains(&c) {
            o.push(c as char);
        } else {
            o.push_str(&format!("%{c:02X}"));
        }
    }
    o
}

/// Kept free on the storage beyond a download's own size.
pub const FETCH_FREE_MARGIN: u64 = 50 << 20;
const TMP_PREFIX: &str = ".ghfetch-";
const TMP_SUFFIX: &str = ".part";

/// The bytes free for this user on the file system holding `dir` (statvfs's f_bavail), None when it cannot tell.
/// Outside Kindle builds GRIMOIRE_FETCH_FREE_BYTES stands in for it (the tests' hook).
fn free_bytes_at(dir: &Path) -> Option<u64> {
    #[cfg(not(feature = "kindle"))]
    if let Some(v) = std::env::var("GRIMOIRE_FETCH_FREE_BYTES").ok().and_then(|v| v.parse::<u64>().ok()) {
        return Some(v);
    }
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: sv is written by statvfs before it is read; c is NUL-terminated.
    let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut sv) } == 0).then(|| sv.f_bavail as u64 * sv.f_frsize as u64)
}

/// Whether a blob of `size` bytes fits in `free` and leaves FETCH_FREE_MARGIN (unknown free space: it fits).
pub fn fetch_space_ok(free: Option<u64>, size: u64) -> bool {
    free.is_none_or(|f| f >= size.saturating_add(FETCH_FREE_MARGIN))
}

/// Removes the `.ghfetch-*.part` files an earlier run left in `import/` and its folders (one level, as the
/// import scan looks) when it was killed mid-download. Nothing else is touched, links never followed.
/// How many went.
pub fn fetch_clean_stale(import_dir: &Path) -> usize {
    fn sweep(dir: &Path, depth: u32, n: &mut usize) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            if ft.is_dir() && depth == 0 {
                sweep(&e.path(), 1, n);
            } else if ft.is_file() && name.starts_with(TMP_PREFIX) && name.ends_with(TMP_SUFFIX) && std::fs::remove_file(e.path()).is_ok() {
                *n += 1;
            }
        }
    }
    let mut n = 0;
    sweep(import_dir, 0, &mut n);
    if n > 0 {
        qlog!("fetch: removed %d unfinished download(s)", n as i32);
    }
    n
}

struct Net<'a> {
    curl: &'a str,
    token: &'a str,
    auth: String,
    work: &'a Path,
    n: usize,
    files: Vec<PathBuf>,
}

impl Drop for Net<'_> {
    fn drop(&mut self) {
        for f in &self.files {
            let _ = std::fs::remove_file(f);
        }
    }
}

impl Net<'_> {
    fn scrub(&self, s: &str) -> String {
        gh_scrub(s, self.token)
    }

    fn map(&self, e: NetError, lookup: bool) -> SendError {
        match e {
            NetError::NoNetwork | NetError::Timeout => SendError::Offline,
            NetError::Http(401, _) => SendError::TokenRejected,
            NetError::Http(403, _) => SendError::Forbidden,
            NetError::Http(404, _) if lookup => SendError::NotFound,
            NetError::Http(s, body) => {
                let b = body.as_bytes();
                let msg = parse_json(b).and_then(|(t, _)| jstr(b, &t, 0, "message", 512)).unwrap_or_default();
                let line = msg.lines().next().unwrap_or("").to_string();
                SendError::Other(self.scrub(&if line.is_empty() { format!("HTTP {s}") } else { line }))
            }
            NetError::Setup(m) => SendError::Other(self.scrub(&m)),
        }
    }

    /// One call; the reply's body (at most `cap` bytes) or the mapped error. Raw (422 kept apart) for the ref update.
    fn call_raw(&mut self, method: &str, path: &str, body: Option<&str>, cap: u64) -> Result<Vec<u8>, NetError> {
        self.n += 1;
        let resp = self.work.join(format!("resp-{}.json", self.n));
        self.files.push(resp.clone());
        let req = match body {
            Some(text) => {
                let p = self.work.join(format!("req-{}.json", self.n));
                self.files.push(p.clone());
                std::fs::write(&p, text).map_err(|e| NetError::Setup(format!("cannot write request: {e}")))?;
                Some(p)
            }
            None => None,
        };
        let url = format!("{GH_API}{path}");
        let call = CurlCall {
            curl: self.curl,
            url: &url,
            method,
            secret_header: Some(("Authorization", &self.auth)),
            headers: vec!["Accept: application/vnd.github+json".into(), "X-GitHub-Api-Version: 2022-11-28".into()],
            body_file: req.as_deref(),
            out_file: &resp,
            header_out_file: None,
            work_dir: self.work,
            timeout_s: 120,
            max_filesize: None,
        };
        let r = curl_run(&call);
        qlog!("fetch: %s %s -> %s", method, path, if r.is_ok() { "ok" } else { "failed" });
        r?;
        let mut text = Vec::new();
        if let Ok(f) = std::fs::File::open(&resp) {
            let _ = f.take(cap).read_to_end(&mut text);
        }
        Ok(text)
    }

    fn call(&mut self, method: &str, path: &str, body: Option<&str>, lookup: bool) -> Result<Vec<u8>, SendError> {
        self.call_raw(method, path, body, RESP_CAP).map_err(|e| self.map(e, lookup))
    }

    fn sha_in(&self, body: &[u8], outer: Option<&str>) -> Result<String, SendError> {
        let bad = || SendError::Other("unexpected GitHub answer".into());
        let (t, _) = parse_json(body).ok_or_else(bad)?;
        let obj = match outer {
            Some(k) => jtok(body, &t, 0, k).ok_or_else(bad)?.0,
            None => 0,
        };
        jstr(body, &t, obj, "sha", 128).filter(|s| sha_ok(s)).ok_or_else(bad)
    }

    /// The branch's head commit and its tree.
    fn head(&mut self, repo: &str, branch: &str) -> Result<(String, String), SendError> {
        let r = self.call("GET", &format!("/repos/{repo}/git/ref/heads/{}", url_path(branch)), None, true)?;
        let commit = self.sha_in(&r, Some("object"))?;
        let r = self.call("GET", &format!("/repos/{repo}/git/commits/{commit}"), None, true)?;
        let tree = self.sha_in(&r, Some("tree"))?;
        Ok((commit, tree))
    }

    /// The blobs under `d.fetch` (paths with the prefix put back) and whether GitHub cut the listing: the fetch
    /// folder's own subtree, found a folder at a time from the commit's tree, listed recursively. A fetch folder
    /// that is not there holds nothing.
    fn list_fetch(&mut self, d: &Destination, root: &str) -> Result<(Vec<TreeBlob>, bool), SendError> {
        let repo = &d.repo;
        let mut sha = root.to_string();
        for seg in d.fetch.split('/').filter(|s| !s.is_empty()) {
            let r = self.call("GET", &format!("/repos/{repo}/git/trees/{sha}"), None, true)?;
            match fetch_tree_child(&r, seg).filter(|s| sha_ok(s)) {
                Some(s) => sha = s,
                None => return Ok((Vec::new(), false)),
            }
        }
        let body = self.call_raw("GET", &format!("/repos/{repo}/git/trees/{sha}?recursive=1"), None, TREE_CAP).map_err(|e| self.map(e, true))?;
        let Some((mut blobs, truncated)) = fetch_parse_tree(&body) else {
            return Err(SendError::Other("unexpected GitHub answer".into()));
        };
        for b in &mut blobs {
            b.path = format!("{}{}", d.fetch, b.path);
        }
        Ok((blobs, truncated))
    }

    /// Downloads blob `p` into `dir`: a hidden temp file, then a rename to a name not taken. The final path.
    fn download(&mut self, repo: &str, p: &FetchPick, dir: &Path) -> Result<PathBuf, SendError> {
        if !sha_ok(&p.blob.sha) {
            return Err(SendError::Other("bad blob sha".into()));
        }
        if mkdir_p(&dir.to_string_lossy()) != 0 {
            return Err(SendError::Other("cannot make the import folder".into()));
        }
        // (a dot name: the import scan never lists it, so a half-written file is never taken)
        let tmp = dir.join(format!("{TMP_PREFIX}{}{TMP_SUFFIX}", p.blob.sha));
        self.get_blob(repo, &p.blob, &tmp)?;
        let fin = unique_name(dir, &p.name);
        if std::fs::rename(&tmp, &fin).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(SendError::Other("cannot save the PDF".into()));
        }
        Ok(fin)
    }

    /// Downloads `blob` to the file `tmp` and checks it is as long as the listing said; a failure leaves no `tmp`.
    fn get_blob(&mut self, repo: &str, blob: &TreeBlob, tmp: &Path) -> Result<(), SendError> {
        let url = format!("{GH_API}/repos/{repo}/git/blobs/{}", blob.sha);
        let call = CurlCall {
            curl: self.curl,
            url: &url,
            method: "GET",
            secret_header: Some(("Authorization", &self.auth)),
            headers: vec!["Accept: application/vnd.github.raw".into(), "X-GitHub-Api-Version: 2022-11-28".into()],
            body_file: None,
            out_file: tmp,
            header_out_file: None,
            work_dir: self.work,
            timeout_s: (120 + blob.size / 50_000).min(1800) as u32,
            max_filesize: Some(blob.size.saturating_add(FETCH_SIZE_SLACK)),
        };
        let r = curl_run(&call);
        qlog!("fetch: GET blob %s -> %s", blob.sha.as_str(), if r.is_ok() { "ok" } else { "failed" });
        if let Err(e) = r {
            let _ = std::fs::remove_file(tmp);
            return Err(self.map(e, false));
        }
        let got = std::fs::metadata(tmp).map(|m| m.len()).unwrap_or(0);
        if got != blob.size {
            let _ = std::fs::remove_file(tmp);
            return Err(SendError::Other(format!("download of {} incomplete", blob.path.rsplit('/').next().unwrap_or(""))));
        }
        Ok(())
    }

    /// fork: Coach — the content of the (small) blob `blob`, through a temp file in the work folder.
    fn download_small(&mut self, repo: &str, blob: &TreeBlob) -> Result<Vec<u8>, SendError> {
        if !sha_ok(&blob.sha) {
            return Err(SendError::Other("bad blob sha".into()));
        }
        let tmp = self.work.join(format!("{TMP_PREFIX}{}{TMP_SUFFIX}", blob.sha));
        self.get_blob(repo, blob, &tmp)?;
        let bytes = read_file_max(&tmp.to_string_lossy(), FEEDBACK_MAX_BYTES as usize + 1);
        let _ = std::fs::remove_file(&tmp);
        bytes.ok_or_else(|| SendError::Other("cannot read the download".into()))
    }

    /// One commit moving `moves` to done/, retried on a ref that moved meanwhile: the folder is listed again
    /// then, and a move whose file (path and blob) is gone from it is dropped.
    fn move_commit(&mut self, d: &Destination, mut head: (String, String), moves: &[TreeBlob]) -> Result<(), SendError> {
        let repo = &d.repo;
        let mut moves = moves.to_vec();
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                head = self.head(repo, &d.branch)?;
                let (now, _) = self.list_fetch(d, &head.1)?;
                moves.retain(|m| now.iter().any(|b| b.path == m.path && b.sha == m.sha));
                if moves.is_empty() {
                    qlog!("fetch: the files to move are gone from %s already", repo.as_str());
                    return Ok(());
                }
            }
            let n = moves.len();
            let msg = format!("kindle: fetched {n} file{} \u{2192} {}done/", if n == 1 { "" } else { "s" }, d.fetch);
            let (parent, base) = &head;
            let r = self.call("POST", &format!("/repos/{repo}/git/trees"), Some(&fetch_move_tree_json(base, &d.fetch, &moves)), false)?;
            let tree = self.sha_in(&r, None)?;
            let body = format!("{{\"message\":{},\"tree\":{},\"parents\":[{}]}}", json_quote(&msg), json_quote(&tree), json_quote(parent));
            let r = self.call("POST", &format!("/repos/{repo}/git/commits"), Some(&body), false)?;
            let commit = self.sha_in(&r, None)?;
            let body = format!("{{\"sha\":{},\"force\":false}}", json_quote(&commit));
            match self.call_raw("PATCH", &format!("/repos/{repo}/git/refs/heads/{}", url_path(&d.branch)), Some(&body), RESP_CAP) {
                Ok(_) => return Ok(()),
                Err(NetError::Http(422, _)) => continue,
                Err(e) => return Err(self.map(e, false)),
            }
        }
        Err(SendError::Conflict)
    }
}

/// `dir/name`, or `dir/<stem> 2.pdf`, `… 3.pdf`, … when taken.
fn unique_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.split_at(name.len().saturating_sub(4));
    for i in 2..10_000 {
        let p = dir.join(format!("{stem} {i}{ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} {}{ext}", wall_time()))
}

/// What a run has fetched so far toward its cap: PDFs and coach feedback files alike. // fork: Coach
fn fetch_used(res: &FetchResult) -> usize {
    res.fetched + res.feedback.len() + res.feedback_missing + res.feedback_bad
}

/// fork: Coach — fetches the feedback files `blobs` (at most up to `cap`, counting the PDFs too) and queues them
/// (`coach_feedback::feedback_ingest`). Every file that was downloaded is remembered in fetched.tsv and moved to
/// done/, whether it was queued, is for a notebook that is not here, or was refused; one that could not be
/// downloaded, or not queued here (a full disk), is neither (it is tried again next time). Returns whether the network is gone.
#[allow(clippy::too_many_arguments)]
fn fetch_feedback(env: &FetchEnv, d: &Destination, net: &mut Net, fetched: &mut Vec<String>, res: &mut FetchResult, cap: usize, blobs: &[TreeBlob], moves: &mut Vec<TreeBlob>, err: &mut Option<SendError>) -> bool {
    let dir = feedback_dir(&env.send_dir);
    for b in blobs {
        // (the same blob at a second path, fetched a moment ago: only its move)
        if fetched.contains(&b.sha) {
            moves.push(b.clone());
            continue;
        }
        if fetch_used(res) >= cap {
            qlog!("fetch: %d fetched, the rest waits for the next check", fetch_used(res) as i32);
            break;
        }
        let name = b.path.rsplit('/').next().unwrap_or("");
        let outcome = if b.size > FEEDBACK_MAX_BYTES {
            Ingested::Bad(format!("feedback file is over {FEEDBACK_MAX_BYTES} bytes"))
        } else {
            match net.download_small(&d.repo, b) {
                Ok(bytes) => feedback_ingest(&dir, &bytes, name, &b.sha),
                Err(e) => {
                    qlog!("fetch: %s not fetched", b.path.as_str());
                    let offline = e == SendError::Offline;
                    err.get_or_insert(e);
                    if offline {
                        return true;
                    }
                    continue;
                }
            }
        };
        match outcome {
            Ingested::Queued { notebook, remarks } => {
                qlog!("fetch: %s -> queued, %d remark(s)", b.path.as_str(), remarks as i32);
                res.feedback.push((notebook, remarks));
            }
            Ingested::Missing => {
                qlog!("fetch: %s is for a notebook that is not on this Kindle", b.path.as_str());
                res.feedback_missing += 1;
            }
            Ingested::Bad(why) => {
                qlog!("fetch: %s refused: %s", b.path.as_str(), why.as_str());
                res.feedback_bad += 1;
            }
            Ingested::Retry(why) => {
                // (neither remembered nor moved: the next check downloads it again)
                qlog!("fetch: %s not queued, tried again next time: %s", b.path.as_str(), why.as_str());
                continue;
            }
        }
        if fetched_append(&env.send_dir, &d.repo, &b.path, &b.sha) != 0 {
            qlog!("fetch: could not remember %s in fetched.tsv", b.path.as_str());
        }
        fetched.push(b.sha.clone());
        moves.push(b.clone());
    }
    false
}

// One destination: list, download the new PDFs (at most `cap`), move them (and earlier leftovers) to done/.
fn fetch_dest(env: &FetchEnv, d: &Destination, net: &mut Net, fetched: &mut Vec<String>, res: &mut FetchResult, cap: usize) -> Result<(), SendError> {
    if !branch_ok(&d.branch) {
        return Err(SendError::Setup("bad branch name".into()));
    }
    let head = net.head(&d.repo, &d.branch)?;
    let (blobs, truncated) = net.list_fetch(d, &head.1)?;
    if truncated {
        qlog!("fetch: %s's listing is truncated; some files may be missed", d.repo.as_str());
        res.truncated = true;
    }
    let (picks, left, feedback) = fetch_pick(&blobs, &d.fetch, fetched);
    // (a feedback file fetched before is only moved again: it is no "already fetched PDF")
    let (feedback_left, mut moves): (Vec<TreeBlob>, Vec<TreeBlob>) = left.into_iter().partition(|b| is_feedback_blob(b.path.strip_prefix(d.fetch.as_str()).unwrap_or(&b.path)));
    if !moves.is_empty() {
        res.already += moves.len();
        if res.already_name.is_empty() {
            res.already_name = fetch_map(moves[0].path.strip_prefix(d.fetch.as_str()).unwrap_or(&moves[0].path)).1;
        }
    }
    moves.extend(feedback_left);
    let mut err = None;
    let mut got = 0;
    // fork: Coach — the coach's feedback files first (they are small); offline ends the whole run
    let offline = fetch_feedback(env, d, net, fetched, res, cap, &feedback, &mut moves, &mut err);
    for p in picks.iter().filter(|_| !offline) {
        // (the same blob at a second path, fetched a moment ago: only its move)
        if fetched.contains(&p.blob.sha) {
            moves.push(p.blob.clone());
            continue;
        }
        if fetch_used(res) + got >= cap {
            qlog!("fetch: %d fetched, the rest waits for the next check", (fetch_used(res) + got) as i32);
            break;
        }
        let dir = if p.folder.is_empty() { env.import_dir.clone() } else { env.import_dir.join(&p.folder) };
        if !fetch_space_ok(free_bytes_at(if dir.is_dir() { &dir } else { &env.import_dir }), p.blob.size) {
            qlog!("fetch: not enough space for %s, skipped", p.blob.path.as_str());
            if res.no_space.is_empty() {
                res.no_space = p.name.clone();
                res.no_space_sha = p.blob.sha.clone();
            }
            continue;
        }
        match net.download(&d.repo, p, &dir) {
            Ok(fin) => {
                qlog!("fetch: %s -> %s", p.blob.path.as_str(), fin.to_string_lossy().as_ref());
                if fetched_append(&env.send_dir, &d.repo, &p.blob.path, &p.blob.sha) != 0 {
                    qlog!("fetch: could not remember %s in fetched.tsv", p.blob.path.as_str());
                }
                fetched.push(p.blob.sha.clone());
                moves.push(p.blob.clone());
                got += 1;
            }
            Err(e) => {
                qlog!("fetch: %s not fetched", p.blob.path.as_str());
                let offline = e == SendError::Offline;
                err.get_or_insert(e);
                if offline {
                    break;
                }
            }
        }
    }
    res.fetched += got;
    if !moves.is_empty() {
        match net.move_commit(d, head, &moves) {
            Ok(()) => res.moved = true,
            Err(e) => {
                qlog!("fetch: could not move %d file(s) to done/ in %s", moves.len() as i32, d.repo.as_str());
                res.moved = false;
                if got == 0 {
                    err.get_or_insert(e);
                }
            }
        }
    }
    err.map_or(Ok(()), Err)
}

fn run_steps(env: &FetchEnv, res: &mut FetchResult, token: &mut String, cap: usize) -> Result<(), SendError> {
    fetch_clean_stale(&env.import_dir);
    if env.curl.is_empty() {
        return Err(SendError::Setup("GRIMOIRE_SEND_CURL not set".into()));
    }
    let dests: Vec<Destination> = send_load_destinations(&env.send_dir).into_iter().filter(|d| !d.fetch.is_empty()).collect();
    if dests.is_empty() {
        return Err(SendError::Setup("no destination has a fetch folder".into()));
    }
    *token = send_read_token(&env.send_dir)?;
    if !token_ok(token) {
        return Err(SendError::Setup("bad GitHub token".into()));
    }
    let work = env.send_dir.join(WORK_DIR);
    if mkdir_p(&work.to_string_lossy()) != 0 {
        return Err(SendError::Setup("cannot make the work folder".into()));
    }
    let mut net = Net { curl: &env.curl, token, auth: format!("Bearer {token}"), work: &work, n: 0, files: Vec::new() };
    let mut fetched = fetched_load(&env.send_dir);
    let mut first = None;
    for d in &dests {
        res.repo = d.repo.clone();
        if let Err(e) = fetch_dest(env, d, &mut net, &mut fetched, res, cap) {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

fn mode_ok(mode: &str) -> bool {
    mode == "auto" || mode == "manual"
}

fn result_file(env: &FetchEnv, mode: &str) -> PathBuf {
    env.send_dir.join("jobs").join(format!("fetch-{mode}.result"))
}

fn status_of(e: &Option<SendError>) -> &'static str {
    match e {
        None => "ok",
        Some(SendError::Offline) => "offline",
        Some(SendError::TokenRejected) => "token",
        Some(SendError::Forbidden) => "forbidden",
        Some(SendError::NotFound) => "notfound",
        Some(SendError::Conflict) => "conflict",
        Some(SendError::Setup(_)) => "setup",
        Some(_) => "other",
    }
}

fn one_line(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

/// The result file's lines for the coach feedback this run queued (fork: Coach): how many files, for each its
/// notebook's name and remarks, and how many were for a notebook that is not here or could not be used.
fn feedback_result_lines(res: &FetchResult) -> String {
    let mut t = format!("feedback = {}\nfeedback_missing = {}\nfeedback_bad = {}\n", res.feedback.len(), res.feedback_missing, res.feedback_bad);
    for (i, (name, remarks)) in res.feedback.iter().enumerate() {
        t.push_str(&format!("feedback.{i}.name = {}\nfeedback.{i}.remarks = {remarks}\n", one_line(name)));
    }
    t
}

/// The files `feedback_result_lines` listed, read back (fork: Coach). At most `FEEDBACK_LIST_MAX` are read.
fn feedback_from_result(get: &dyn Fn(&str) -> String) -> Vec<(String, u32)> {
    let n: usize = get("feedback").parse().unwrap_or(0);
    (0..n.min(FEEDBACK_LIST_MAX)).map(|i| (get(&format!("feedback.{i}.name")), get(&format!("feedback.{i}.remarks")).parse().unwrap_or(0))).collect()
}

/// A run lists at most this many feedback files in its result (a few, in practice; the cap bounds the file).
const FEEDBACK_LIST_MAX: usize = 1000;

/// Runs the fetch (in the child, or a test's process) and writes `jobs/fetch-<mode>.result`.
pub fn fetch_run(env: &FetchEnv, mode: &str) -> FetchResult {
    let mut res = FetchResult::default();
    let mut token = String::new();
    let cap = if mode == "auto" { FETCH_AUTO_MAX } else { usize::MAX };
    res.error = run_steps(env, &mut res, &mut token, cap).err();
    let scrub = |s: &str| if token.is_empty() { one_line(s) } else { one_line(&gh_scrub(s, &token)) };
    if let Some(SendError::Setup(m) | SendError::Other(m)) = &mut res.error {
        *m = scrub(m);
    }
    let detail = match &res.error {
        Some(SendError::Setup(m) | SendError::Other(m)) => m.clone(),
        _ => String::new(),
    };
    let status = status_of(&res.error);
    qlog!("fetch: %d fetched, %s", res.fetched as i32, status);
    if mode_ok(mode) {
        let text = format!(
            "status = {status}\nfetched = {}\nmoved = {}\nrepo = {}\nno_space = {}\nno_space_sha = {}\nalready = {}\nalready_name = {}\ntruncated = {}\ndetail = {}\n{}",
            res.fetched,
            if res.moved { "yes" } else { "no" },
            one_line(&res.repo),
            one_line(&res.no_space),
            one_line(&res.no_space_sha),
            res.already,
            one_line(&res.already_name),
            if res.truncated { "yes" } else { "no" },
            detail,
            feedback_result_lines(&res) // fork: Coach
        );
        let p = result_file(env, mode);
        let ok = p.parent().is_some_and(|d| mkdir_p(&d.to_string_lossy()) == 0) && write_file_atomic(&p.to_string_lossy(), text.as_bytes()) == 0;
        if !ok {
            qlog!("fetch: cannot write the result");
        }
    }
    res
}

/// The finished fetch's result (`mode`: "auto" or "manual"), read and deleted.
pub fn fetch_take_result(env: &FetchEnv, mode: &str) -> Option<FetchResult> {
    if !mode_ok(mode) {
        return None;
    }
    let p = result_file(env, mode);
    let bytes = read_file_max(&p.to_string_lossy(), 1 << 16);
    let _ = std::fs::remove_file(&p);
    let text = String::from_utf8_lossy(&bytes?).into_owned();
    let kv: Vec<(String, String)> = text.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect();
    let get = |k: &str| kv.iter().rev().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let detail = get("detail");
    let error = match get("status").as_str() {
        "ok" => None,
        "offline" => Some(SendError::Offline),
        "token" => Some(SendError::TokenRejected),
        "forbidden" => Some(SendError::Forbidden),
        "notfound" => Some(SendError::NotFound),
        "conflict" => Some(SendError::Conflict),
        "setup" => Some(SendError::Setup(detail)),
        _ => Some(SendError::Other(detail)),
    };
    Some(FetchResult {
        error,
        fetched: get("fetched").parse().unwrap_or(0),
        moved: get("moved") == "yes",
        repo: get("repo"),
        no_space: get("no_space"),
        no_space_sha: get("no_space_sha"),
        already: get("already").parse().unwrap_or(0),
        already_name: get("already_name"),
        truncated: get("truncated") == "yes",
        feedback: feedback_from_result(&get), // fork: Coach
        feedback_missing: get("feedback_missing").parse().unwrap_or(0),
        feedback_bad: get("feedback_bad").parse().unwrap_or(0),
    })
}

/// The failure sentence for an error (the manual toast).
fn error_text(e: &SendError, repo: &str) -> String {
    let mut msg = String::new();
    match e {
        // TRANSLATORS: a toast: fetching PDFs from GitHub failed because the Kindle is offline.
        SendError::Offline => csnprintf!(&mut msg, 256, tr("Fetch failed: no Wi-Fi or GitHub unreachable")),
        // TRANSLATORS: a toast: GitHub refused the access token in send/github_token.
        SendError::TokenRejected => csnprintf!(&mut msg, 256, tr("Fetch failed: GitHub rejected the token (expired?)")),
        // TRANSLATORS: a toast: the token has no access to the repo; %s is the GitHub repo (owner/name).
        SendError::Forbidden => csnprintf!(&mut msg, 256, tr("Fetch failed: the token can't read %s"), repo),
        // TRANSLATORS: a toast: the GitHub repo or branch in send/destinations.ini does not exist.
        SendError::NotFound => csnprintf!(&mut msg, 256, tr("Fetch failed: repo or branch not found")),
        // TRANSLATORS: a toast: someone else changed the GitHub repo while fetched files were being moved to done/.
        SendError::Conflict => csnprintf!(&mut msg, 256, tr("Fetch failed: the repo changed, try again")),
        // TRANSLATORS: a toast: fetching from GitHub failed; %s is a short English reason (from the setup or GitHub).
        SendError::Setup(m) | SendError::Other(m) => csnprintf!(&mut msg, 256, tr("Fetch failed: %s"), m.as_str()),
        // TRANSLATORS: a toast: fetching from GitHub ended without saying how; grimoire.log (a file name) has the reason.
        _ => csnprintf!(&mut msg, 256, tr("Fetch failed: see grimoire.log")),
    };
    msg
}

/// The toast for the coach feedback a run queued (fork: Coach): the first notebook's name and the remarks of
/// every file, or, when there is none of that, a file for a notebook that is not on this Kindle. None for neither.
fn feedback_message(r: &FetchResult) -> Option<String> {
    if let Some((name, _)) = r.feedback.first() {
        let remarks: u32 = r.feedback.iter().map(|(_, n)| *n).sum();
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): a study coach's feedback came for a notebook; %s is the notebook's name and %d how many remarks it holds. It goes into the notebook when it is opened.
        return Some(cformat!(ng_("Coach feedback for %s: %d remark", "Coach feedback for %s: %d remarks", remarks as i64), name.as_str(), remarks as i32));
    }
    // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): a study coach's feedback file came, but the notebook it is for is not on this Kindle (it was deleted or never sent from here).
    (r.feedback_missing > 0).then(|| tr("Feedback for a notebook that isn't here").to_string())
}

/// The toast for a finished fetch, if any: the PDFs' (`fetch_pdf_message`), and the coach feedback's after
/// "Fetched %d PDF; " when both came. Feedback only gives way to an error or a full storage.
pub fn fetch_result_message(r: &FetchResult, manual: bool) -> Option<String> {
    let pdf = fetch_pdf_message(r, manual);
    let Some(fb) = feedback_message(r) else { return pdf };
    if (r.error.is_some() && manual) || !r.no_space.is_empty() {
        return pdf;
    }
    let n = r.fetched;
    if n > 0 {
        // (the same sentence the failure case uses: "Fetched 2 PDFs; <what else>")
        return Some(cformat!(ng_("Fetched %d PDF; %s", "Fetched %d PDFs; %s", n as i64), n as i32, fb.as_str()));
    }
    // (nothing else came, so a manual run's "Nothing new" or "already fetched" would be wrong beside it)
    Some(fb)
}

/// The toast for a finished fetch's PDFs, if any. An automatic one speaks only when it brought something or a PDF
/// did not fit; a manual one always, an error first (never hidden behind the space warning).
fn fetch_pdf_message(r: &FetchResult, manual: bool) -> Option<String> {
    let n = r.fetched;
    if manual {
        if let Some(e) = &r.error {
            let why = error_text(e, &r.repo);
            if n > 0 {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): %d PDFs came from GitHub, then the rest failed or coach feedback came; %s is either the failure sentence ("Fetch failed: ...") or the coach feedback sentence ("Coach feedback for ...").
                return Some(cformat!(ng_("Fetched %d PDF; %s", "Fetched %d PDFs; %s", n as i64), n as i32, why.as_str()));
            }
            return Some(why);
        }
    }
    if !r.no_space.is_empty() {
        if n > 0 {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): %d PDFs came from GitHub, but the PDF named %s was skipped because the Kindle's storage is nearly full.
            return Some(cformat!(ng_("Fetched %d PDF; not enough space for %s", "Fetched %d PDFs; not enough space for %s", n as i64), n as i32, r.no_space.as_str()));
        }
        let mut msg = String::new();
        // TRANSLATORS: a toast: a PDF in the GitHub repo was not downloaded because the Kindle's storage is nearly full; %s is its file name.
        csnprintf!(&mut msg, 256, tr("Not enough space for %s"), r.no_space.as_str());
        return Some(msg);
    }
    if manual && r.truncated {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): %d PDFs came, but GitHub listed only part of the folder, so fetching again may bring more.
        return Some(cformat!(ng_("Fetched %d PDF; GitHub's list was cut short, fetch again", "Fetched %d PDFs; GitHub's list was cut short, fetch again", n as i64), n as i32));
    }
    if n > 0 {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): PDFs were downloaded from the GitHub repo into the Library; %d is how many.
        return Some(cformat!(ng_("Fetched %d PDF from GitHub", "Fetched %d PDFs from GitHub", n as i64), n as i32));
    }
    if !manual {
        return None;
    }
    let mut msg = String::new();
    if r.already == 1 {
        // TRANSLATORS: a toast: the PDF named %s, put in the GitHub repo again, had been fetched before, so it was only moved to done/.
        csnprintf!(&mut msg, 256, tr("%s was already fetched before"), r.already_name.as_str());
    } else if r.already > 1 {
        // TRANSLATORS: a toast: %d PDFs put in the GitHub repo again had been fetched before, so they were only moved to done/.
        msg = cformat!(ng_("%d PDF was already fetched before", "%d PDFs were already fetched before", r.already as i64), r.already as i32);
    } else {
        // TRANSLATORS: a toast: Fetch from GitHub found no new PDFs in the repo.
        csnprintf!(&mut msg, 256, tr("Nothing new on GitHub"));
    }
    Some(msg)
}

/// Whether some destination in `<send_dir>/destinations.ini` has a `fetch` folder (the menu row shows then).
pub fn fetch_offered(send_dir: &Path) -> bool {
    send_read_destinations(send_dir).0.iter().any(|d| !d.fetch.is_empty())
}

/// The send dir and curl (send_env) and `<store_root()>/import`.
pub fn fetch_env() -> FetchEnv {
    let s = crate::send_job::send_env();
    FetchEnv { send_dir: s.send_dir, curl: s.curl, import_dir: PathBuf::from(store_root()).join("import") }
}

/// Queues the fetch job (id "manual" or "auto", path the send dir); a result left from an earlier one goes.
pub fn fetch_queue(env: &FetchEnv, manual: bool) -> bool {
    let mode = if manual { "manual" } else { "auto" };
    if !bg_pending(BgKind::GithubFetch, mode) {
        let _ = std::fs::remove_file(result_file(env, mode));
    }
    let dir = env.send_dir.to_string_lossy().into_owned();
    // (an automatic run is no job anyone waits on: it ranks with the imports, behind exports and the mirror;
    // its end still reaches poll_jobs, which takes every kind's)
    bg_queue(BgKind::GithubFetch, Some(mode), Some(&dir), 0.0, manual);
    true
}

/// The bgjob entry (run_job, in the forked child): 0 fetched without error, 1 not.
pub fn fetch_job_run(mode: &str, send_dir: &str) -> i32 {
    let s = crate::send_job::send_env();
    let env = FetchEnv { send_dir: PathBuf::from(send_dir), curl: s.curl, import_dir: PathBuf::from(store_root()).join("import") };
    if fetch_run(&env, mode).error.is_none() {
        0
    } else {
        1
    }
}

// ---- the UI side ----

/// send/fetch.ini as the UI keeps it (only the UI writes it): the last automatic check and the blobs an
/// automatic run already warned about.
#[derive(Default)]
struct UiState {
    loaded: bool,
    send_dir: PathBuf,
    last: Option<i64>,
    warned: Vec<String>,
    gate: FetchGate,
    /// no check is asked for before this (wall seconds): set when one found no Wi-Fi
    not_before: i64,
}

thread_local! {
    static UI: std::cell::RefCell<UiState> = std::cell::RefCell::new(UiState::default());
}

fn ui<R>(f: impl FnOnce(&mut UiState) -> R) -> R {
    UI.with(|u| {
        let mut u = u.borrow_mut();
        if !u.loaded {
            u.loaded = true;
            u.send_dir = crate::send_job::send_env().send_dir;
            if let Some(b) = read_file_max(&u.send_dir.join(FETCH_STATE_FILE).to_string_lossy(), 1 << 16) {
                for l in String::from_utf8_lossy(&b).lines() {
                    let Some((k, v)) = l.split_once('=') else { continue };
                    match k.trim() {
                        "last_check" => u.last = v.trim().parse().ok(),
                        "warned" => u.warned = v.split(',').map(str::trim).filter(|s| sha_ok(s)).map(String::from).collect(),
                        _ => {}
                    }
                }
            }
        }
        f(&mut u)
    })
}

fn ui_save(u: &UiState) {
    if u.send_dir.is_dir() {
        let text = format!("last_check = {}\nwarned = {}\n", u.last.unwrap_or(0), u.warned.join(","));
        let _ = write_file_atomic(&u.send_dir.join(FETCH_STATE_FILE).to_string_lossy(), text.as_bytes());
    }
}

fn set_last_check(now: i64) {
    ui(|u| {
        u.last = Some(now);
        ui_save(u);
    });
}

fn library_front(a: &App) -> bool {
    a.scr == ScreenId::Library && !a.asleep
}

/// The main loop's tick: when the check is due, asks for a fresh Wi-Fi status once, and on a later tick queues
/// the automatic fetch if it says connected (fetch_tick_step).
pub fn github_fetch_tick(a: &mut App) {
    if !library_front(a) {
        ui(|u| u.gate = FetchGate::Idle);
        return;
    }
    let now = wall_time();
    let (gate, last, not_before) = ui(|u| (u.gate, u.last, u.not_before));
    let due = gate == FetchGate::Idle && now >= not_before && fetch_due(now, last, true, bg_kind_count(BgKind::GithubFetch) > 0);
    if gate == FetchGate::Idle && !due {
        return;
    }
    let connected = wifi_status().and_then(|s| s.connected);
    match fetch_tick_step(due, gate, wifi_busy(), connected, now_ms()) {
        FetchStep::Wait => {}
        FetchStep::AskStatus => {
            // (asked once: the answer is read on a later tick, when the helper's job is done)
            let _ = wifi_request(WifiAction::Status);
            ui(|u| u.gate = FetchGate::Asked(now_ms()));
        }
        FetchStep::Skip => ui(|u| {
            u.gate = FetchGate::Idle;
            u.not_before = now + FETCH_OFFLINE_RETRY_S;
        }),
        FetchStep::Queue => {
            ui(|u| u.gate = FetchGate::Idle);
            // (stamped before the config is read: destinations.ini is looked at once every 15 minutes at most)
            set_last_check(now);
            let env = fetch_env();
            if env.curl.is_empty() || !fetch_offered(&env.send_dir) {
                return;
            }
            qlog!("fetch: automatic check");
            fetch_queue(&env, false);
        }
    }
}

/// The Library's "Fetch from GitHub" row: the fetch now, and a static notice until its toast.
pub fn fetch_manual(a: &mut App) {
    let env = fetch_env();
    set_last_check(wall_time());
    fetch_queue(&env, true);
    // TRANSLATORS: a toast (about 1700 px at 44 px in bold) while Grimoire looks for new PDFs in the GitHub repo.
    app_toast(a, tr("Checking GitHub..."), 4000);
}

/// poll_jobs's end of a fetch: the import scan looks at once when PDFs came, and a toast (an automatic run's only
/// with the Library in front, its space warning once a blob).
pub fn fetch_job_finished(a: &mut App, mode: &str) {
    let manual = mode == "manual";
    let r = fetch_take_result(&fetch_env(), mode);
    if r.as_ref().is_some_and(|r| r.fetched > 0) {
        crate::pdfimport::rescan_soon();
    }
    if !manual && !library_front(a) {
        return;
    }
    let msg = match r {
        Some(mut r) => {
            if !manual && ui(|u| fetch_warn_once(&mut u.warned, &mut r)) {
                ui(|u| ui_save(u));
            }
            fetch_result_message(&r, manual)
        }
        None if manual => Some(tr("Fetch failed: see grimoire.log").to_string()),
        None => None,
    };
    if let Some(m) = msg {
        app_toast(a, &m, 6000);
    }
}

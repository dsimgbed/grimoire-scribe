//! "Send to…": the background send job. The Library writes `<send_dir>/jobs/<id>.req` and queues a
//! bgjob (BgKind::SendGithub); the forked child exports the whole notebook to a PDF, uploads it and the
//! `.grimoire.json` info file to GitHub in one commit, remembers the repo path and writes
//! `<send_dir>/jobs/<id>.result`. Back in the UI, poll_jobs turns the result into one toast.
//! The export runs only in the child (or a test's own process): the store is thread-local state.

use crate::prelude::*;
use crate::send_config::{send_expand_path, send_load_destinations, PathVars};
use crate::send_github::{gh_scrub, gh_upload, send_read_token, GhContent, GhUpload, SendError};
use crate::send_record::{page_kind, send_info_json, send_local_date, send_state_lookup, send_state_remember, send_utc_iso, SendInfo};
use std::path::{Path, PathBuf};

pub struct SendEnv {
    pub send_dir: PathBuf,
    pub curl: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendRequest {
    pub nb_id: String,
    pub dest_key: String,
    pub ocr: bool,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendResult {
    pub error: Option<SendError>,
    pub dest_label: String,
    pub path: String,
    pub pages: i32,
    /// the destination's `owner/name` (the Forbidden toast names it)
    pub repo: String,
}

const REQ_MAX: usize = 1 << 16;

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

// Kindle builds default to the system curl; any other build has none unless GRIMOIRE_SEND_CURL names one,
// so a sim test or scenario never reaches api.github.com (send_run fails closed on an empty curl).
fn curl_from_env() -> String {
    env_nonempty("GRIMOIRE_SEND_CURL").unwrap_or_else(|| if cfg!(feature = "kindle") { "/usr/bin/curl" } else { "" }.to_string())
}

/// GRIMOIRE_SEND_DIR or `<store_root()>/send`; GRIMOIRE_SEND_CURL or the Kindle's curl (none elsewhere).
pub fn send_env() -> SendEnv {
    let send_dir = env_nonempty("GRIMOIRE_SEND_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(store_root()).join("send"));
    SendEnv { send_dir, curl: curl_from_env() }
}

// A notebook id that is safe as a file name (store ids are `YYYYMMDD-HHMMSS-hex`).
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() < STORE_ID_LEN && !id.starts_with('.') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

fn job_file(env: &SendEnv, nb_id: &str, ext: &str) -> PathBuf {
    env.send_dir.join("jobs").join(format!("{nb_id}.{ext}"))
}

fn one_line(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

fn write_kv(path: &Path, kv: &[(&str, String)]) -> i32 {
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

/// `key = value` lines (the first `=` splits; both sides trimmed; others ignored). None: no such file.
fn read_kv(path: &Path) -> Option<Vec<(String, String)>> {
    let bytes = read_file_max(&path.to_string_lossy(), REQ_MAX)?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect())
}

fn kv_get<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Writes `jobs/<nb_id>.req` (what send_run reads). 0 on success.
pub fn send_write_request(env: &SendEnv, r: &SendRequest) -> i32 {
    if !id_ok(&r.nb_id) {
        return -1;
    }
    let ocr = if r.ocr { "on" } else { "off" };
    write_kv(&job_file(env, &r.nb_id, "req"), &[("dest", r.dest_key.clone()), ("ocr", ocr.to_string()), ("prompt", r.prompt.clone())])
}

/// Writes the request and queues the job (the user waits on it: its end is reported through poll_jobs).
/// With no send of this notebook pending, a result left from an earlier one goes first.
/// false: the request could not be written and nothing was queued (no result will come).
pub fn send_queue(env: &SendEnv, r: &SendRequest) -> bool {
    if id_ok(&r.nb_id) && !bg_pending(BgKind::SendGithub, &r.nb_id) {
        let _ = std::fs::remove_file(job_file(env, &r.nb_id, "result"));
    }
    if send_write_request(env, r) != 0 {
        qlog!("send: cannot write the request for %s", r.nb_id.as_str());
        return false;
    }
    let dir = env.send_dir.to_string_lossy().into_owned();
    bg_queue(BgKind::SendGithub, Some(&r.nb_id), Some(&dir), 0.0, true);
    true
}

fn status_of(e: &Option<SendError>) -> &'static str {
    match e {
        None => "ok",
        Some(SendError::Offline) => "offline",
        Some(SendError::TokenRejected) => "token",
        Some(SendError::Forbidden) => "forbidden",
        Some(SendError::NotFound) => "notfound",
        Some(SendError::TooLarge(_)) => "toolarge",
        Some(SendError::Conflict) => "conflict",
        Some(SendError::Export) => "export",
        Some(SendError::Setup(_)) => "setup",
        Some(SendError::Other(_)) => "other",
    }
}

// Removes the temporary PDF however the send ends.
struct TmpFile(PathBuf);
impl Drop for TmpFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// The send's steps; fills `res` as it learns, `token` once read, `size` with the PDF's bytes.
fn run_steps(env: &SendEnv, nb_id: &str, now: i64, res: &mut SendResult, token: &mut String, size: &mut u64) -> Result<(), SendError> {
    if !id_ok(nb_id) {
        return Err(SendError::Setup("bad notebook id".into()));
    }
    if env.curl.is_empty() {
        return Err(SendError::Setup("GRIMOIRE_SEND_CURL not set".into()));
    }
    let Some(req) = read_kv(&job_file(env, nb_id, "req")) else {
        return Err(SendError::Setup("no send request".into()));
    };
    let key = kv_get(&req, "dest").unwrap_or("");
    let dests = send_load_destinations(&env.send_dir);
    let Some(d) = dests.into_iter().find(|d| d.key == key) else {
        return Err(SendError::Setup(format!("no destination \"{}\"", one_line(key))));
    };
    res.dest_label = d.label.clone();
    res.repo = d.repo.clone();
    let ocr = kv_get(&req, "ocr").map_or(d.ocr, |v| v != "off");
    let prompt = kv_get(&req, "prompt").unwrap_or("").to_string();
    *token = send_read_token(&env.send_dir)?;
    let mut nb = Box::<NotebookInfo>::default();
    if store_load_info(nb_id, &mut nb) != 0 {
        return Err(SendError::Export);
    }
    let (name, folder) = (nb.name.as_str().to_string(), nb.folder.as_str().to_string());
    res.pages = nb.npages();
    let path = match send_state_lookup(&env.send_dir, nb_id, &d.key) {
        Some(p) => p,
        None => {
            let date = send_local_date(now);
            send_expand_path(&d.path, &PathVars { folder: &folder, notebook: &name, date: &date, id: nb_id }).map_err(SendError::Setup)?
        }
    };
    res.path = path.clone();

    let tmp_dir = env.send_dir.join("tmp");
    if mkdir_p(&tmp_dir.to_string_lossy()) != 0 {
        return Err(SendError::Export);
    }
    let pdf = TmpFile(tmp_dir.join(format!("{nb_id}.pdf")));
    let Some(mut sink) = FileSink::create(&pdf.0.to_string_lossy()) else {
        return Err(SendError::Export);
    };
    // (the dpi the Library's More > PDF export uses: the screen's, which app_init gave the store)
    let rc = export_notebook_pdf_to(&nb, store_dpi(), &mut sink, PdfCacheMode::Read, None);
    let ok = rc == 0 && !sink.failed() && sink.sync();
    *size = sink.len();
    drop(sink);
    if !ok {
        qlog!("send: export of %s failed (%d)", nb_id, rc);
        return Err(SendError::Export);
    }

    // fork: Coach. Which page is which, so the coach's remarks can be placed back on the right pages.
    let fb_dir = crate::coach_feedback::feedback_dir(&env.send_dir);
    let page_kinds: Vec<String> = (0..nb.page_ids.len()).map(|i| page_kind(&nb, i, &fb_dir).to_string()).collect();
    let info = SendInfo {
        notebook_id: nb_id.to_string(),
        notebook: name.clone(),
        folder,
        page_count: res.pages,
        page_ids: nb.page_ids.clone(),
        page_kinds,
        sent_at: send_utc_iso(now),
        destination: d.key.clone(),
        ocr,
        prompt,
        grimoire_version: GRIMOIRE_VERSION.to_string(),
    };
    let up = GhUpload {
        repo: d.repo.clone(),
        branch: d.branch.clone(),
        files: vec![(format!("{path}.pdf"), GhContent::File(pdf.0.clone())), (format!("{path}.grimoire.json"), GhContent::Text(send_info_json(&info)))],
        message: format!("scribe: {} \u{2192} {} ({} pages)", name, d.label, res.pages),
    };
    gh_upload(&env.curl, token, &tmp_dir, &up)?;
    if send_state_remember(&env.send_dir, nb_id, &d.key, &path) != 0 {
        qlog!("send: sent %s, but could not remember its path", nb_id);
    }
    Ok(())
}

/// Runs the send in the child: returns the result and writes `jobs/<nb_id>.result` (when it can).
pub fn send_run(env: &SendEnv, nb_id: &str, now: i64) -> SendResult {
    let mut res = SendResult { error: None, dest_label: String::new(), path: String::new(), pages: 0, repo: String::new() };
    let (mut token, mut size) = (String::new(), 0u64);
    res.error = run_steps(env, nb_id, now, &mut res, &mut token, &mut size).err();
    // (texts that could carry the token are scrubbed again here; G3 scrubs its own)
    let scrub = |s: &str| if token.is_empty() { one_line(s) } else { gh_scrub(s, &token) };
    match &mut res.error {
        Some(SendError::Setup(m)) | Some(SendError::Other(m)) => *m = scrub(m),
        Some(SendError::TooLarge(n)) => size = *n,
        _ => {}
    }
    let detail = match &res.error {
        Some(SendError::Setup(m)) | Some(SendError::Other(m)) => m.clone(),
        _ => String::new(),
    };
    let status = status_of(&res.error);
    qlog!("send: %s to %s: %s", nb_id, res.repo.as_str(), status);
    if id_ok(nb_id) {
        let kv = [
            ("status", status.to_string()),
            ("dest_label", res.dest_label.clone()),
            ("repo", res.repo.clone()),
            ("path", res.path.clone()),
            ("pages", res.pages.to_string()),
            ("size", size.to_string()),
            ("detail", detail),
        ];
        if write_kv(&job_file(env, nb_id, "result"), &kv) != 0 {
            qlog!("send: cannot write the result for %s", nb_id);
        }
    }
    res
}

/// The bgjob entry (run_job, in the forked child): 0 sent, 1 not.
pub fn send_job_run(id: &str, send_dir: &str) -> i32 {
    let env = SendEnv { send_dir: PathBuf::from(send_dir), curl: curl_from_env() };
    if send_run(&env, id, wall_time()).error.is_none() {
        0
    } else {
        1
    }
}

/// The finished send's result, read and deleted with its request. The request stays while another send
/// of this notebook is queued or running (it is that one's).
pub fn send_take_result(env: &SendEnv, nb_id: &str) -> Option<SendResult> {
    if !id_ok(nb_id) {
        return None;
    }
    let rpath = job_file(env, nb_id, "result");
    let kv = read_kv(&rpath);
    let _ = std::fs::remove_file(&rpath);
    if !bg_pending(BgKind::SendGithub, nb_id) {
        let _ = std::fs::remove_file(job_file(env, nb_id, "req"));
    }
    let kv = kv?;
    let get = |k: &str| kv_get(&kv, k).unwrap_or("").to_string();
    let detail = get("detail");
    let error = match get("status").as_str() {
        "ok" => None,
        "offline" => Some(SendError::Offline),
        "token" => Some(SendError::TokenRejected),
        "forbidden" => Some(SendError::Forbidden),
        "notfound" => Some(SendError::NotFound),
        "toolarge" => Some(SendError::TooLarge(get("size").parse().unwrap_or(0))),
        "conflict" => Some(SendError::Conflict),
        "export" => Some(SendError::Export),
        "setup" => Some(SendError::Setup(detail)),
        _ => Some(SendError::Other(detail)),
    };
    Some(SendResult { error, dest_label: get("dest_label"), path: get("path"), pages: get("pages").parse().unwrap_or(0), repo: get("repo") })
}

/// The toast for a finished send.
pub fn send_result_message(r: &SendResult) -> String {
    let mut msg = String::new();
    match &r.error {
        // TRANSLATORS: a toast: a notebook was uploaded; %s is the destination's name from send/destinations.ini.
        None => csnprintf!(&mut msg, 256, tr("Sent to %s"), r.dest_label.as_str()),
        // TRANSLATORS: a toast: sending a notebook to GitHub failed because the Kindle is offline.
        Some(SendError::Offline) => csnprintf!(&mut msg, 256, tr("Send failed: no Wi-Fi or GitHub unreachable")),
        // TRANSLATORS: a toast: GitHub refused the access token in send/github_token.
        Some(SendError::TokenRejected) => csnprintf!(&mut msg, 256, tr("Send failed: GitHub rejected the token (expired?)")),
        // TRANSLATORS: a toast: the token has no write access; %s is the GitHub repo (owner/name).
        Some(SendError::Forbidden) => csnprintf!(&mut msg, 256, tr("Send failed: the token can't write to %s"), r.repo.as_str()),
        // TRANSLATORS: a toast: the GitHub repo or branch in send/destinations.ini does not exist.
        Some(SendError::NotFound) => csnprintf!(&mut msg, 256, tr("Send failed: repo or branch not found")),
        // TRANSLATORS: a toast: the notebook's PDF is over GitHub's size limit; %d is its size in megabytes.
        Some(SendError::TooLarge(n)) => csnprintf!(&mut msg, 256, tr("Send failed: notebook PDF too large (%d MB)"), n.div_ceil(1 << 20) as i64),
        // TRANSLATORS: a toast: someone else changed the GitHub repo while the notebook was uploading.
        Some(SendError::Conflict) => csnprintf!(&mut msg, 256, tr("Send failed: the repo changed during upload, try again")),
        // TRANSLATORS: a toast: the notebook could not be made into a PDF for sending.
        Some(SendError::Export) => csnprintf!(&mut msg, 256, tr("Send failed: couldn't make the PDF")),
        // TRANSLATORS: a toast: sending failed; %s is a short English reason (from the setup or GitHub).
        Some(SendError::Setup(m)) | Some(SendError::Other(m)) => csnprintf!(&mut msg, 256, tr("Send failed: %s"), m.as_str()),
    };
    msg
}

/// The toast for a finished send of `nb_id` (its result taken).
pub fn send_finished_message(env: &SendEnv, nb_id: &str) -> String {
    match send_take_result(env, nb_id) {
        Some(r) => send_result_message(&r),
        // TRANSLATORS: a toast: a send to GitHub ended without saying how; grimoire.log (a file name) has the reason.
        None => tr("Send failed: see grimoire.log").to_string(),
    }
}

/// poll_jobs's end of a send: its result as one toast.
pub fn send_job_finished(a: &mut App, nb_id: &str) {
    let msg = send_finished_message(&send_env(), nb_id);
    app_toast(a, &msg, 6000);
}

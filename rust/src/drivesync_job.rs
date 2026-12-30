//! Google Drive sync background job, cadence, Wi-Fi gating, `last.ini`, phone QR payload and toasts. // fork: Drive sync
//!
//! Runs `crate::gsync_run::sync_run` in a forked low-priority background child (`BgKind::DriveSync`),
//! queues automatically on notebook close (at most one run start per 3 minutes) and every 15
//! minutes while Wi-Fi is already up
//! (never turns Wi-Fi on), skips the notebook currently open in the editor, writes `<root>/sync/last.ini`
//! atomically, refreshes the Library after local changes, and emits user toasts for manual runs,
//! conflicts, and sign-in/update state changes.

use crate::gsync_drive::{load_creds, DriveError, GoogleCreds};
use crate::gsync_http::{CurlHttp, Http};
use crate::gsync_run::{sync_run, RunOpts, RunResult, WriteGate};
use crate::gsync_state::load_sync_scope;
use crate::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Automatic Drive sync runs at most this often (seconds).
pub const DRIVESYNC_INTERVAL_S: i64 = 15 * 60;
/// A notebook close starts a run only this long after the last run started (seconds); until then
/// the run stays pending, so that paging between notebooks does not sync every minute.
pub const DRIVESYNC_CLOSE_DEBOUNCE_S: i64 = 3 * 60;
/// How long an automatic sync waits for a Wi-Fi status answer before giving up for now.
pub const DRIVESYNC_STATUS_WAIT_MS: u32 = 30_000;
/// After a Wi-Fi check saw offline, wait this long before checking Wi-Fi again (seconds).
pub const DRIVESYNC_OFFLINE_RETRY_S: i64 = 120;
/// Distinct child exit code when another Drive sync process already holds `<sync>/run.lock`.
pub const DRIVESYNC_EXIT_ALREADY_RUNNING: i32 = 2;
/// How long the editor waits for `<sync>/nb.lock` before proceeding anyway (ms).
pub const DRIVESYNC_LOCK_WAIT_MS: u64 = 5_000;

const GOOGLE_INI_FILE: &str = "google.ini";
const LAST_INI_FILE: &str = "last.ini";
const BUSY_FILE: &str = "busy";
const NB_LOCK_FILE: &str = "nb.lock";
const RUN_LOCK_FILE: &str = "run.lock";
const PHONE_PAYLOAD_PREFIX: &str = "grimoire-sync:1:";

pub struct DriveSyncEnv {
    pub root: PathBuf,
    pub sync_dir: PathBuf,
    pub curl: String,
}

/// Summary of the last Drive sync run, persisted atomically to `<root>/sync/last.ini`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LastSync {
    pub time: i64,
    pub uploaded: u32,
    pub downloaded: u32,
    pub merged: u32,
    pub conflicts: u32,
    pub trashed: u32,
    pub skipped_busy: u32,
    pub skipped_changed: u32,
    pub deferred_big: u32,
    /// One of `""`, `"NeedsSignIn"`, `"NoNetwork"`, `"Timeout"`, `"Quota"`, `"Http"`, `"Other"`.
    pub error: String,
    pub needs_update: bool,
    /// First notebook id that had a conflict during this sync (empty when none).
    pub conflict_nb: String,
    /// First notebook that could not be synced, and how many could not (empty and 0 when none).
    pub failed_nb: String,
    pub failed_count: u32,
}

impl LastSync {
    pub fn local_changed(&self) -> bool {
        self.downloaded > 0 || self.merged > 0 || self.conflicts > 0 || self.trashed > 0
    }
}

/// Where the automatic sync check is: idle, or waiting since `now_ms` for the Wi-Fi status it asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriveSyncGate {
    #[default]
    Idle,
    Asked(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveSyncStep {
    /// Nothing to do this tick.
    Wait,
    /// Ask the Wi-Fi helper for a fresh status (never turns Wi-Fi on).
    AskStatus,
    /// Fresh status says connected: queue the sync job.
    Queue,
    /// Offline or timed out: try again later.
    Skip,
}

/// Tracks one-shot error toasts so `NeedsSignIn` and `needs_update` toast once per state change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriveSyncToastState {
    pub warned_needs_signin: bool,
    pub warned_needs_update: bool,
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn curl_from_env() -> String {
    env_nonempty("GRIMOIRE_SYNC_CURL")
        .unwrap_or_else(|| if cfg!(feature = "kindle") { "/usr/bin/curl" } else { "" }.to_string())
}

/// Current Drive sync environment (`<store_root()>/sync`, curl binary).
pub fn drivesync_env() -> DriveSyncEnv {
    let root = PathBuf::from(store_root());
    let sync_dir = env_nonempty("GRIMOIRE_SYNC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("sync"));
    DriveSyncEnv { root, sync_dir, curl: curl_from_env() }
}

/// Whether Drive sync is configured (`<sync_dir>/google.ini` exists).
pub fn drivesync_offered(sync_dir: &Path) -> bool {
    sync_dir.join(GOOGLE_INI_FILE).is_file()
}

// ---- pure cadence & Wi-Fi gating ----

/// Whether an automatic Drive sync is due: no sync queued or running, and either a notebook was
/// closed (`on_close_pending`) and 3 minutes have passed since `last_start`, the start of the last
/// run, or 15 minutes have passed since `last` (a clock that went backward counts as due). Wi-Fi
/// is checked afterwards (`drivesync_tick_step`).
pub fn drivesync_due(
    now: i64,
    last: Option<i64>,
    last_start: Option<i64>,
    on_close_pending: bool,
    busy: bool,
) -> bool {
    if busy {
        return false;
    }
    let elapsed = |since: Option<i64>, wait: i64| since.is_none_or(|t| now < t || now - t >= wait);
    if on_close_pending {
        return elapsed(last_start, DRIVESYNC_CLOSE_DEBOUNCE_S);
    }
    elapsed(last, DRIVESYNC_INTERVAL_S)
}

/// Next step of the Wi-Fi status gate (same state machine as `github_fetch::fetch_tick_step`).
pub fn drivesync_tick_step(
    due: bool,
    gate: DriveSyncGate,
    wifi_busy: bool,
    connected: Option<bool>,
    now_ms: u32,
) -> DriveSyncStep {
    match gate {
        DriveSyncGate::Idle if due => DriveSyncStep::AskStatus,
        DriveSyncGate::Idle => DriveSyncStep::Wait,
        DriveSyncGate::Asked(at) if wifi_busy && now_ms.wrapping_sub(at) < DRIVESYNC_STATUS_WAIT_MS => {
            DriveSyncStep::Wait
        }
        DriveSyncGate::Asked(_) if connected == Some(true) => DriveSyncStep::Queue,
        DriveSyncGate::Asked(_) => DriveSyncStep::Skip,
    }
}

// ---- job argument & busy-notebook coordination ----

/// Packs `sync_dir` and an optional busy notebook id into `bg_queue`'s path argument (`FixedStr<600>`).
pub fn drivesync_encode_arg(sync_dir: &Path, busy_nb: Option<&str>) -> String {
    let base = sync_dir.to_string_lossy();
    match busy_nb.filter(|s| !s.is_empty() && !s.contains('\n')) {
        Some(id) => format!("{base}\n{id}"),
        None => base.into_owned(),
    }
}

/// Unpacks `drivesync_job_run`'s `sync_dir` argument back into `(sync_dir, optional busy notebook id)`.
pub fn drivesync_decode_arg(arg: &str) -> (PathBuf, Option<String>) {
    match arg.split_once('\n') {
        Some((dir, busy)) if !busy.trim().is_empty() => {
            (PathBuf::from(dir), Some(busy.trim().to_string()))
        }
        Some((dir, _)) => (PathBuf::from(dir), None),
        None => (PathBuf::from(arg), None),
    }
}

/// Records or clears the currently open notebook id in `<sync_dir>/busy` so a queued sync child
/// also skips a notebook opened after the job was queued.
pub fn drivesync_mark_busy(sync_dir: &Path, nb_id: Option<&str>) {
    let path = sync_dir.join(BUSY_FILE);
    match nb_id.filter(|s| !s.is_empty()) {
        Some(id) => {
            if sync_dir.is_dir() {
                let text = format!("{id}\n");
                let _ = write_file_atomic(&path.to_string_lossy(), text.as_bytes());
            }
        }
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Reads any notebook ids marked busy by the parent in `<sync_dir>/busy`.
pub fn drivesync_read_busy(sync_dir: &Path) -> Vec<String> {
    let Some(bytes) = read_file_max(&sync_dir.join(BUSY_FILE).to_string_lossy(), 4096) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

// ---- file locks (`nb.lock` write gate and `run.lock` single-instance guard) ----

fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

fn flock_ex_blocking(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    loop {
        // SAFETY: fd is a valid open file descriptor for the lifetime of `file`.
        let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

fn flock_ex_try(file: &File) -> io::Result<bool> {
    let fd = file.as_raw_fd();
    loop {
        // SAFETY: fd is a valid open file descriptor for the lifetime of `file`.
        let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if err.kind() == io::ErrorKind::WouldBlock {
            return Ok(false);
        }
        return Err(err);
    }
}

fn flock_unlock(file: &File) {
    // SAFETY: fd is a valid open file descriptor for the lifetime of `file`.
    let _ = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
}

/// Tries to acquire the exclusive `<sync_dir>/run.lock` without blocking.
/// Returns `Ok(Some(file))` when acquired (keep the `File` alive for the whole sync run),
/// or `Ok(None)` when another sync process already holds it.
pub fn drivesync_try_run_lock(sync_dir: &Path) -> io::Result<Option<File>> {
    let file = open_lock_file(&sync_dir.join(RUN_LOCK_FILE))?;
    if flock_ex_try(&file)? {
        Ok(Some(file))
    } else {
        Ok(None)
    }
}

/// Kindle `WriteGate`: serializes every local notebook commit against the editor opening
/// that notebook using an exclusive `flock` on `<sync_dir>/nb.lock` and `<sync_dir>/busy`.
pub struct FileLockGate {
    sync_dir: PathBuf,
}

impl FileLockGate {
    pub fn new(sync_dir: impl Into<PathBuf>) -> Self {
        Self {
            sync_dir: sync_dir.into(),
        }
    }
}

impl WriteGate for FileLockGate {
    fn is_busy(&self, nb_id: &str) -> bool {
        drivesync_read_busy(&self.sync_dir)
            .iter()
            .any(|b| b == nb_id)
    }

    fn write(
        &self,
        nb_id: &str,
        commit: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<bool> {
        let lock = open_lock_file(&self.sync_dir.join(NB_LOCK_FILE))?;
        flock_ex_blocking(&lock)?;
        if self.is_busy(nb_id) {
            flock_unlock(&lock);
            return Ok(false);
        }
        let res = commit();
        flock_unlock(&lock);
        res.map(|()| true)
    }
}

// ---- last.ini persistence ----

fn error_tag(err: &Option<DriveError>) -> String {
    match err {
        None => String::new(),
        Some(DriveError::NeedsSignIn) => "NeedsSignIn".to_string(),
        Some(DriveError::NoNetwork) => "NoNetwork".to_string(),
        // Only from a root file's transfer: the notebooks' own go to failed_nb.
        Some(DriveError::Timeout) => "Timeout".to_string(),
        Some(DriveError::Quota) => "Quota".to_string(),
        Some(DriveError::Http(_, _)) => "Http".to_string(),
        Some(DriveError::Other(_)) => "Other".to_string(),
    }
}

/// Formats `LastSync` as `last.ini` lines.
pub fn format_last_ini(last: &LastSync) -> String {
    format!(
        "time={}\nuploaded={}\ndownloaded={}\nmerged={}\nconflicts={}\ntrashed={}\nskipped_busy={}\nskipped_changed={}\ndeferred_big={}\nerror={}\nneeds_update={}\nconflict_nb={}\nfailed_nb={}\nfailed_count={}\n",
        last.time,
        last.uploaded,
        last.downloaded,
        last.merged,
        last.conflicts,
        last.trashed,
        last.skipped_busy,
        last.skipped_changed,
        last.deferred_big,
        last.error,
        if last.needs_update { 1 } else { 0 },
        last.conflict_nb,
        last.failed_nb,
        last.failed_count,
    )
}

/// Atomically writes `<sync_dir>/last.ini`. Returns `0` on success.
pub fn drivesync_write_last(sync_dir: &Path, last: &LastSync) -> i32 {
    if mkdir_p(&sync_dir.to_string_lossy()) != 0 {
        return -1;
    }
    let text = format_last_ini(last);
    write_file_atomic(&sync_dir.join(LAST_INI_FILE).to_string_lossy(), text.as_bytes())
}

/// Reads `<sync_dir>/last.ini`, returning `None` if absent or unreadable.
pub fn drivesync_read_last(sync_dir: &Path) -> Option<LastSync> {
    let bytes = read_file_max(&sync_dir.join(LAST_INI_FILE).to_string_lossy(), 1 << 16)?;
    let mut out = LastSync::default();
    for raw in String::from_utf8_lossy(&bytes).lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim();
        match k.trim() {
            "time" => out.time = val.parse().unwrap_or(0),
            "uploaded" => out.uploaded = val.parse().unwrap_or(0),
            "downloaded" => out.downloaded = val.parse().unwrap_or(0),
            "merged" => out.merged = val.parse().unwrap_or(0),
            "conflicts" => out.conflicts = val.parse().unwrap_or(0),
            "trashed" => out.trashed = val.parse().unwrap_or(0),
            "skipped_busy" => out.skipped_busy = val.parse().unwrap_or(0),
            "skipped_changed" => out.skipped_changed = val.parse().unwrap_or(0),
            "deferred_big" => out.deferred_big = val.parse().unwrap_or(0),
            "error" => out.error = val.to_string(),
            "needs_update" => out.needs_update = val == "1" || val.eq_ignore_ascii_case("true"),
            "conflict_nb" => out.conflict_nb = val.to_string(),
            "failed_nb" => out.failed_nb = val.to_string(),
            "failed_count" => out.failed_count = val.parse().unwrap_or(0),
            _ => {}
        }
    }
    Some(out)
}

// ---- Phone sign-in QR payload ----

fn base64_encode_bytes(data: &[u8]) -> String {
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    let mut cursor = std::io::Cursor::new(data);
    if crate::net_curl::base64_encode_to(&mut cursor, &mut out).is_err() {
        return String::new();
    }
    String::from_utf8(out).unwrap_or_default()
}

fn base64_decode_bytes(s: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let raw = s.trim().as_bytes();
    if raw.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity((raw.len() / 4) * 3 + 3);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut saw_pad = false;
    for &b in raw {
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return None;
        }
        let v = val(b)?;
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// Builds the QR text for phone sign-in from `<sync_dir>/google.ini`.
///
/// **Wire format (for the Android phone scanner):**
/// - Prefix: `grimoire-sync:1:`
/// - Body: standard RFC 4648 base64 of UTF-8 text.
/// - Primary form: raw `google.ini` body (`client_id=...`, `client_secret=...`, `refresh_token=...`).
/// - Compact fallback: when the primary form does not fit `crate::qr::ui_qr` (QR Version 10,
///   ECC M — checked via `ui_qr_modules`), encodes `client_id\nclient_secret\nrefresh_token`
///   instead (3 newline-separated lines with no keys or comments).
/// - The phone parser MUST accept both forms after base64-decoding: if the decoded text parses as
///   INI with `client_id=`, `client_secret=`, `refresh_token=`, use those; otherwise split into
///   exactly 3 non-empty lines `(client_id, client_secret, refresh_token)`.
///
/// SECURITY: The returned string contains OAuth secrets — never log it.
pub fn drivesync_phone_payload(sync_dir: &Path) -> Option<String> {
    let path = sync_dir.join(GOOGLE_INI_FILE);
    let creds = load_creds(&path)?;
    let raw = read_file_max(&path.to_string_lossy(), 1 << 16)?;
    let full = format!("{PHONE_PAYLOAD_PREFIX}{}", base64_encode_bytes(&raw));
    if crate::qr::ui_qr_modules(&full) > 0 {
        return Some(full);
    }
    let compact = format!(
        "{}\n{}\n{}",
        creds.client_id, creds.client_secret, creds.refresh_token
    );
    Some(format!(
        "{PHONE_PAYLOAD_PREFIX}{}",
        base64_encode_bytes(compact.as_bytes())
    ))
}

/// Parses a `grimoire-sync:1:<base64>` phone sign-in payload (either full `google.ini` form or
/// compact `client_id\nclient_secret\nrefresh_token` form).
pub fn drivesync_parse_phone_payload(payload: &str) -> Option<GoogleCreds> {
    let b64 = payload.strip_prefix(PHONE_PAYLOAD_PREFIX)?;
    let bytes = base64_decode_bytes(b64)?;
    let text = String::from_utf8(bytes).ok()?;
    let bad = |s: &str| s.is_empty() || s.chars().any(|c| c.is_control());

    // 1. Try INI form (`client_id=`, `client_secret=`, `refresh_token=`).
    let (mut cid, mut csec, mut rtok) = (String::new(), String::new(), String::new());
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with(';')
            || (line.starts_with('[') && line.ends_with(']'))
        {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let val = v.trim();
            match k.trim() {
                "client_id" => cid = val.to_string(),
                "client_secret" => csec = val.to_string(),
                "refresh_token" => rtok = val.to_string(),
                _ => {}
            }
        }
    }
    if !bad(&cid) && !bad(&csec) && !bad(&rtok) {
        return Some(GoogleCreds {
            client_id: cid,
            client_secret: csec,
            refresh_token: rtok,
        });
    }

    // 2. Compact 3-line form (`client_id\nclient_secret\nrefresh_token`).
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    if lines.len() == 3 && lines.iter().all(|l| !bad(l)) {
        return Some(GoogleCreds {
            client_id: lines[0].to_string(),
            client_secret: lines[1].to_string(),
            refresh_token: lines[2].to_string(),
        });
    }
    None
}

// ---- child execution ----

fn utc_today(now: i64) -> String {
    let iso = crate::send_record::send_utc_iso(now);
    iso.get(..10).unwrap_or("1970-01-01").to_string()
}

fn sync_root_for(sync_dir: &Path) -> PathBuf {
    if sync_dir.file_name().is_some_and(|n| n == "sync") {
        if let Some(parent) = sync_dir.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    PathBuf::from(store_root())
}

type NbSnapshot = BTreeMap<String, Vec<(String, u64, i64, i64)>>;

fn snapshot_notebooks(root: &Path) -> NbSnapshot {
    use std::os::unix::fs::MetadataExt;
    let mut out = NbSnapshot::new();
    let nbs = root.join("notebooks");
    let Ok(rd) = std::fs::read_dir(&nbs) else {
        return out;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        let mut files = Vec::new();
        if let Ok(inner) = std::fs::read_dir(entry.path()) {
            for f in inner.flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if name == "thumb.pgm" || name.starts_with('.') || name.ends_with(".tmp") {
                    continue;
                }
                if let Ok(m) = f.metadata() {
                    if m.is_file() {
                        files.push((name, m.len(), m.mtime(), m.mtime_nsec()));
                    }
                }
            }
        }
        files.sort();
        out.insert(id, files);
    }
    out
}

fn regenerate_changed_notebooks(
    root: &Path,
    before: &NbSnapshot,
    busy: &[String],
    gate: &FileLockGate,
) {
    let store_path = PathBuf::from(store_root());
    if root != store_path.as_path() {
        return;
    }
    let after = snapshot_notebooks(root);
    let busy_set: BTreeSet<&str> = busy.iter().map(String::as_str).collect();
    for (id, files) in &after {
        if busy_set.contains(id.as_str()) || gate.is_busy(id) {
            continue;
        }
        if before.get(id) == Some(files) {
            continue;
        }
        // Invalidate cached page previews under the notebook write gate.
        if !matches!(gate.write(id, &mut || { store_invalidate_page_previews(id); Ok(()) }), Ok(true)) {
            continue;
        }
        // Regenerate the Library thumbnail (thumb.pgm) from the notebook's landing page.
        let mut nb = NotebookInfo::default();
        if store_load_info(id, &mut nb) == 0 && !nb.page_ids.is_empty() {
            let at = nb.last_page.clamp(0, nb.page_ids.len() as i32 - 1);
            let mut p0: Option<Box<Page>> = None;
            if store_read_page(&nb, at, &mut p0) == 0 {
                if let Some(p) = p0 {
                    let (mut pw, mut ph) = (0, 0);
                    store_notebook_page_size(&nb, &mut pw, &mut ph);
                    let mut thumb = Canvas::default();
                    if canvas_init(&mut thumb, pw / 3, ph / 3) == 0 {
                        page_render_thumb(&mut thumb, &p, 300.0);
                        let _ = gate.write(id, &mut || {
                            store_save_thumb(id, &thumb);
                            Ok(())
                        });
                        canvas_free(&mut thumb);
                    }
                }
            }
        }
    }
}

fn last_from_result(res: &RunResult, now: i64) -> LastSync {
    LastSync {
        time: now,
        uploaded: res.uploaded,
        downloaded: res.downloaded,
        merged: res.merged,
        conflicts: res.conflicts,
        trashed: res.trashed,
        skipped_busy: res.skipped_busy,
        skipped_changed: res.skipped_changed,
        deferred_big: res.deferred_big,
        error: error_tag(&res.error),
        needs_update: res.needs_update,
        conflict_nb: res.conflict_notebooks.first().cloned().unwrap_or_default(),
        failed_nb: res
            .failed_notebooks
            .first()
            .map(|(id, _)| id.clone())
            .unwrap_or_default(),
        failed_count: res.failed_notebooks.len() as u32,
    }
}

/// Core sync execution using an injected `Http` client (used by both `drivesync_job_run` and tests).
/// Writes `<sync_dir>/last.ini` atomically and regenerates thumbnails/previews for changed notebooks.
pub fn drivesync_run_with(
    http: &dyn Http,
    root: &Path,
    sync_dir: &Path,
    busy: &[String],
    now: i64,
    manual: bool,
) -> LastSync {
    let Some(creds) = load_creds(&sync_dir.join(GOOGLE_INI_FILE)) else {
        let last = LastSync {
            time: now,
            error: "NeedsSignIn".to_string(),
            ..Default::default()
        };
        let _ = drivesync_write_last(sync_dir, &last);
        qlog!("drivesync: missing or invalid google.ini");
        return last;
    };

    let before = snapshot_notebooks(root);
    let today = utc_today(now);
    let state_dir = sync_dir.join("state");
    let gate = FileLockGate::new(sync_dir);
    let opts = RunOpts {
        root,
        state_dir: &state_dir,
        device: "kindle",
        busy,
        big_files_ok: true,
        manual,
        only: None,
        today: &today,
        gate: Some(&gate),
        concurrency: 1,
        progress: None,
        scope: load_sync_scope(sync_dir),
    };
    let res = sync_run(http, creds, &opts);
    let last = last_from_result(&res, now);

    if last.local_changed() {
        regenerate_changed_notebooks(root, &before, busy, &gate);
    }

    let _ = drivesync_write_last(sync_dir, &last);
    qlog!(
        "drivesync: done up=%u down=%u merged=%u conflicts=%u trashed=%u busy=%u failed=%u err=%s update=%d",
        last.uploaded,
        last.downloaded,
        last.merged,
        last.conflicts,
        last.trashed,
        last.skipped_busy,
        last.failed_count,
        if last.error.is_empty() { "none" } else { last.error.as_str() },
        if last.needs_update { 1 } else { 0 }
    );
    last
}

/// The `bgjob` entry point (runs in the forked, `nice(10)` child):
/// 0 on success, 1 on error/needs_update, `DRIVESYNC_EXIT_ALREADY_RUNNING` (2) if another
/// sync process already holds `<sync>/run.lock` (writes nothing in that case).
pub fn drivesync_job_run(mode: &str, sync_dir_arg: &str) -> i32 {
    let (sync_dir, arg_busy) = drivesync_decode_arg(sync_dir_arg);
    let _run_lock = match drivesync_try_run_lock(&sync_dir) {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            qlog!("drivesync: another sync already holds run.lock; exiting");
            return DRIVESYNC_EXIT_ALREADY_RUNNING;
        }
        Err(e) => {
            qlog!("drivesync: failed to lock run.lock: %s", &e.to_string());
            return 1;
        }
    };
    let root = sync_root_for(&sync_dir);
    let now = wall_time();

    let mut busy = Vec::new();
    if let Some(id) = arg_busy {
        busy.push(id);
    }
    for id in drivesync_read_busy(&sync_dir) {
        if !busy.contains(&id) {
            busy.push(id);
        }
    }

    let curl = curl_from_env();
    if curl.is_empty() {
        let last = LastSync {
            time: now,
            error: "Other".to_string(),
            ..Default::default()
        };
        let _ = drivesync_write_last(&sync_dir, &last);
        qlog!("drivesync: curl not configured");
        return 1;
    }

    let http = CurlHttp {
        curl,
        work_dir: sync_dir.join("work"),
    };
    let last = drivesync_run_with(&http, &root, &sync_dir, &busy, now, mode == "manual");
    if last.error.is_empty() && !last.needs_update {
        0
    } else {
        1
    }
}

// ---- result toasts ----

/// Looks up a notebook's display name (`name=...`) from `<root>/notebooks/<nb_id>/notebook.ini`.
pub fn drivesync_notebook_name(root: &Path, nb_id: &str) -> Option<String> {
    if nb_id.is_empty() || nb_id.contains('/') || nb_id.contains('\\') || nb_id == ".." {
        return None;
    }
    let ini = root.join("notebooks").join(nb_id).join("notebook.ini");
    let bytes = read_file_max(&ini.to_string_lossy(), 1 << 16)?;
    for raw in String::from_utf8_lossy(&bytes).lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("name=") {
            let name = rest.trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// The toast and the Sync sheet's error line when a transfer ran out of time.
pub(crate) fn drivesync_slow_line() -> &'static str {
    // TRANSLATORS: a toast and the Drive Sync sheet's error line (about 1400 px at 44 px) when Google Drive took too long to transfer a file; the next sync tries again.
    tr("Drive was too slow — will retry")
}

/// "Couldn't sync 2 notebooks", for the toast and the Sync sheet.
pub fn drivesync_failed_line(count: u32) -> String {
    cformat!(
        // TRANSLATORS: a toast and the Drive Sync sheet's error line (about 1400 px at 44 px) when some notebooks could not be synced and the others were; %d is how many.
        ng_("Couldn't sync %d notebook", "Couldn't sync %d notebooks", count as i64),
        count as i32
    )
}

/// Computes the toast message for a completed Drive sync, or `None` when silent.
///
/// Rules:
/// - `needs_update`: toasts once per state change (and always on manual runs).
/// - `NeedsSignIn`: toasts once per state change (and always on manual runs).
/// - Conflicts: always toasts (manual and automatic).
/// - Other errors and normal completion: toast only for manual runs.
pub fn drivesync_result_message(
    last: &LastSync,
    manual: bool,
    state: &mut DriveSyncToastState,
    conflict_nb_name: Option<&str>,
) -> Option<String> {
    if last.needs_update {
        let first = !state.warned_needs_update;
        state.warned_needs_update = true;
        if manual || first {
            // TRANSLATORS: a toast when Google Drive's sync.ini has a newer sync version than this Grimoire build.
            return Some(tr("Update Grimoire to keep syncing").to_string());
        }
        return None;
    }
    if last.error.is_empty() {
        state.warned_needs_update = false;
    }

    if last.error == "NeedsSignIn" {
        let first = !state.warned_needs_signin;
        state.warned_needs_signin = true;
        if manual || first {
            // TRANSLATORS: a toast when Google Drive OAuth credentials are missing, expired or revoked.
            return Some(tr("Sync needs sign-in").to_string());
        }
        return None;
    }
    if last.error.is_empty() {
        state.warned_needs_signin = false;
    }

    if !last.error.is_empty() {
        if !manual {
            return None;
        }
        let msg = match last.error.as_str() {
            // TRANSLATORS: a toast after a manual Drive sync failed because the Kindle is offline.
            "NoNetwork" => tr("Sync failed: no network"),
            "Timeout" => drivesync_slow_line(),
            // TRANSLATORS: a toast after a manual Drive sync failed because Google Drive storage is full.
            "Quota" => tr("Sync failed: Google Drive is full"),
            // TRANSLATORS: a toast after a manual Drive sync got an HTTP error from Google Drive.
            "Http" => tr("Sync failed: Drive error"),
            // TRANSLATORS: a toast after a manual Drive sync failed for another reason; grimoire.log is a file name.
            _ => tr("Sync failed: see grimoire.log"),
        };
        return Some(msg.to_string());
    }

    if last.conflicts > 0 {
        if let Some(name) = conflict_nb_name.filter(|s| !s.is_empty()) {
            if last.conflicts == 1 {
                return Some(cformat!(
                    // TRANSLATORS: a toast when Drive sync created one conflict copy page because both devices edited the same page; %s is the notebook name.
                    tr("Sync: conflict copy in %s"),
                    name
                ));
            }
            return Some(cformat!(
                // TRANSLATORS: a toast when Drive sync created multiple conflict copy pages; %d is how many and %s is the first notebook name.
                ng_("Sync: %d conflict copy in %s", "Sync: %d conflict copies in %s", last.conflicts as i64),
                last.conflicts as i32,
                name
            ));
        }
        return Some(cformat!(
            // TRANSLATORS: a toast when Drive sync created conflict copy pages because both devices edited the same page; %d is how many.
            ng_("Sync: %d conflict copy", "Sync: %d conflict copies", last.conflicts as i64),
            last.conflicts as i32
        ));
    }

    if !manual {
        return None;
    }

    if last.failed_count > 0 {
        return Some(drivesync_failed_line(last.failed_count));
    }

    let total = last.uploaded + last.downloaded + last.merged + last.trashed;
    if total > 0 {
        // TRANSLATORS: a toast after a manual Drive sync uploaded or downloaded changes.
        Some(tr("Synced with Drive").to_string())
    } else if last.skipped_busy > 0 {
        // TRANSLATORS: a toast after a manual Drive sync skipped the notebook currently open in the editor.
        Some(tr("Sync complete (open notebook skipped)").to_string())
    } else {
        // TRANSLATORS: a toast after a manual Drive sync found no changes to transfer.
        Some(tr("Already up to date").to_string())
    }
}

// ---- queueing & main-loop integration ----

/// Queues a `BgKind::DriveSync` job if none is currently queued or running.
pub fn drivesync_queue_with(env: &DriveSyncEnv, manual: bool, busy_nb: Option<&str>) -> bool {
    if bg_kind_count(BgKind::DriveSync) > 0 {
        return false;
    }
    let mode = if manual { "manual" } else { "auto" };
    let arg = drivesync_encode_arg(&env.sync_dir, busy_nb);
    let started_at = wall_time();
    ui(|u| {
        u.started_at = Some(started_at);
        u.last_start = Some(started_at);
    });
    bg_queue(BgKind::DriveSync, Some(mode), Some(&arg), 0.0, manual);
    true
}

/// Queues a Drive sync job with the current environment (`manual`: user-triggered vs automatic).
pub fn drivesync_queue(manual: bool) {
    let env = drivesync_env();
    let busy = drivesync_read_busy(&env.sync_dir).into_iter().next();
    let _ = drivesync_queue_with(&env, manual, busy.as_deref());
}

#[derive(Default)]
struct UiState {
    loaded: bool,
    last: Option<i64>,
    /// When the last run started (`last` moves on to when it finished).
    last_start: Option<i64>,
    started_at: Option<i64>,
    on_close_pending: bool,
    gate: DriveSyncGate,
    not_before: i64,
    toast: DriveSyncToastState,
}

thread_local! {
    static UI: std::cell::RefCell<UiState> = std::cell::RefCell::new(UiState::default());
}

fn ui<R>(f: impl FnOnce(&mut UiState) -> R) -> R {
    UI.with(|cell| {
        let mut u = cell.borrow_mut();
        if !u.loaded {
            u.loaded = true;
            let env = drivesync_env();
            if let Some(last) = drivesync_read_last(&env.sync_dir) {
                if last.time > 0 {
                    // `time` is when that run started.
                    u.last = Some(last.time);
                    u.last_start = Some(last.time);
                }
            }
        }
        f(&mut u)
    })
}

/// Marks `nb_id` busy in `<sync_dir>/busy`, then takes and releases `<sync_dir>/nb.lock`
/// (waiting up to `timeout`) so any in-flight commit by a running sync child finishes before
/// the editor loads the notebook. Returns `true` if the lock was acquired (or sync is not
/// configured), `false` if waiting timed out (logged).
pub fn drivesync_note_open_at(sync_dir: &Path, nb_id: &str, timeout: Duration) -> bool {
    if nb_id.is_empty() || !drivesync_offered(sync_dir) {
        return true;
    }
    drivesync_mark_busy(sync_dir, Some(nb_id));
    let lock = match open_lock_file(&sync_dir.join(NB_LOCK_FILE)) {
        Ok(f) => f,
        Err(e) => {
            qlog!("drivesync: failed to open nb.lock for %s: %s", nb_id, &e.to_string());
            return false;
        }
    };
    let deadline = Instant::now() + timeout;
    loop {
        match flock_ex_try(&lock) {
            Ok(true) => {
                flock_unlock(&lock);
                return true;
            }
            Ok(false) => {
                let now = Instant::now();
                if now >= deadline {
                    qlog!("drivesync: timed out waiting for nb.lock opening %s", nb_id);
                    return false;
                }
                let step = (deadline - now).min(Duration::from_millis(10));
                std::thread::sleep(step);
            }
            Err(e) => {
                qlog!("drivesync: nb.lock wait error for %s: %s", nb_id, &e.to_string());
                return false;
            }
        }
    }
}

/// Called BEFORE the editor loads notebook `nb_id` so any running Drive sync finishes its
/// current atomic commit and skips `nb_id` thereafter.
pub fn drivesync_note_open(nb_id: &str) {
    let env = drivesync_env();
    let _ = drivesync_note_open_at(&env.sync_dir, nb_id, Duration::from_millis(DRIVESYNC_LOCK_WAIT_MS));
}

/// Clears the `<sync_dir>/busy` marker without queueing a sync (used if opening a notebook fails).
pub fn drivesync_clear_busy() {
    let env = drivesync_env();
    drivesync_mark_busy(&env.sync_dir, None);
}

/// Called when a notebook closes in the editor: clears its busy marker and schedules a sync
/// (still gated on Wi-Fi already being up; never turns Wi-Fi on).
pub fn drivesync_on_notebook_close(a: &mut App) {
    let env = drivesync_env();
    drivesync_mark_busy(&env.sync_dir, None);
    if !a.running || !drivesync_offered(&env.sync_dir) {
        return;
    }
    ui(|u| {
        u.on_close_pending = true;
        u.not_before = 0;
    });
    drivesync_tick(a);
}

/// Triggered by the Sync sheet's "Sync now" button: queues a manual sync immediately.
pub fn drivesync_manual(a: &mut App) {
    let env = drivesync_env();
    let now = wall_time();
    ui(|u| {
        u.last = Some(now);
        u.on_close_pending = false;
        u.gate = DriveSyncGate::Idle;
    });
    let open_id = crate::editor::editor_open_id(a);
    drivesync_mark_busy(&env.sync_dir, open_id.as_deref());
    if drivesync_queue_with(&env, true, open_id.as_deref()) {
        // TRANSLATORS: a toast while Grimoire syncs notebooks with Google Drive.
        app_toast(a, tr("Syncing with Drive..."), 4000);
    }
}

/// Main-loop tick (next to `github_fetch_tick`): when an automatic sync is due (every 15 min or
/// after closing a notebook), checks Wi-Fi status without turning Wi-Fi on and queues the job
/// if connected.
pub fn drivesync_tick(a: &mut App) {
    if a.asleep {
        ui(|u| u.gate = DriveSyncGate::Idle);
        return;
    }
    let now = wall_time();
    let (gate, last, last_start, on_close, not_before) =
        ui(|u| (u.gate, u.last, u.last_start, u.on_close_pending, u.not_before));
    let due = gate == DriveSyncGate::Idle
        && now >= not_before
        && drivesync_due(now, last, last_start, on_close, bg_kind_count(BgKind::DriveSync) > 0);
    if gate == DriveSyncGate::Idle && !due {
        return;
    }
    if gate == DriveSyncGate::Idle {
        let env = drivesync_env();
        if !drivesync_offered(&env.sync_dir) {
            ui(|u| {
                u.not_before = now + 60;
                u.on_close_pending = false;
            });
            return;
        }
    }
    let connected = wifi_status().and_then(|s| s.connected);
    match drivesync_tick_step(due, gate, wifi_busy(), connected, now_ms()) {
        DriveSyncStep::Wait => {}
        DriveSyncStep::AskStatus => {
            let _ = wifi_request(WifiAction::Status);
            ui(|u| u.gate = DriveSyncGate::Asked(now_ms()));
        }
        DriveSyncStep::Skip => ui(|u| {
            u.gate = DriveSyncGate::Idle;
            u.not_before = now + DRIVESYNC_OFFLINE_RETRY_S;
        }),
        DriveSyncStep::Queue => {
            ui(|u| {
                u.gate = DriveSyncGate::Idle;
                u.last = Some(now);
                u.on_close_pending = false;
            });
            let env = drivesync_env();
            if env.curl.is_empty() || !drivesync_offered(&env.sync_dir) {
                return;
            }
            let open_id = crate::editor::editor_open_id(a);
            drivesync_mark_busy(&env.sync_dir, open_id.as_deref());
            qlog!("drivesync: automatic sync");
            let _ = drivesync_queue_with(&env, false, open_id.as_deref());
        }
    }
}

/// Records the start timestamp of an in-flight Drive sync job (used by `drivesync_queue_with` and tests).
pub fn drivesync_record_job_start(started_at: i64) {
    ui(|u| u.started_at = Some(started_at));
}

/// Moves the start of the last run (for integration tests of the close debounce).
#[doc(hidden)]
pub fn drivesync_set_last_start_for_test(started_at: i64) {
    ui(|u| u.last_start = Some(started_at));
}

/// Resets the parent-side Drive sync UI state (for integration tests).
#[doc(hidden)]
pub fn drivesync_reset_ui_for_test() {
    UI.with(|cell| {
        *cell.borrow_mut() = UiState {
            loaded: true,
            ..Default::default()
        };
    });
}

/// Called by `app.rs::poll_jobs` when a `BgKind::DriveSync` child finishes.
pub fn drivesync_job_finished(a: &mut App, mode: &str) {
    let manual = mode == "manual";
    let env = drivesync_env();
    let now = wall_time();
    let started_at = ui(|u| u.started_at.take());
    let exit_code = bg_last_exit();

    if exit_code == DRIVESYNC_EXIT_ALREADY_RUNNING {
        qlog!("drivesync: skipped (another sync already running)");
        crate::library::library_drivesync_updated(a, false);
        return;
    }

    let disk_last = drivesync_read_last(&env.sync_dir);
    let fresh = exit_code >= 0
        && disk_last
            .as_ref()
            .is_some_and(|l| started_at.is_none_or(|s| l.time >= s));

    if !fresh {
        qlog!("drivesync: sync stopped unexpectedly (exit=%d)", exit_code);
        let failed = LastSync {
            time: now,
            error: "Other".to_string(),
            ..Default::default()
        };
        let _ = drivesync_write_last(&env.sync_dir, &failed);
        ui(|u| u.last = Some(now));
        crate::library::library_drivesync_updated(a, false);
        if manual {
            // TRANSLATORS: a toast when a manual Google Drive sync child crashed or was killed before finishing.
            app_toast(a, tr("Sync stopped unexpectedly"), 6000);
        }
        return;
    }

    let last = disk_last.expect("fresh implies disk_last is Some");
    // Record completion time so a failed run waits a full 15-min slot before retrying.
    ui(|u| {
        u.last = Some(last.time.max(now));
    });

    let changed = last.local_changed();
    if changed {
        bgimage_retry_missing();
    }
    crate::library::library_drivesync_updated(a, changed);

    let root = sync_root_for(&env.sync_dir);
    let nb_name = (!last.conflict_nb.is_empty())
        .then(|| drivesync_notebook_name(&root, &last.conflict_nb))
        .flatten();
    let msg = ui(|u| drivesync_result_message(&last, manual, &mut u.toast, nb_name.as_deref()));
    if let Some(m) = msg {
        app_toast(a, &m, 6000);
    }
}

//! End-to-end Google Drive sync run for Grimoire notebooks.
//!
//! Wires `gsync_drive`, `gsync_state`, `gsync_ini`, and `gsync_page` into a single resumable
//! two-way sync run against the `Grimoire Sync/` folder on Google Drive.
//!
//! Key invariants:
//! - Never loses ink: uncertain page merges, unreadable pages, trailing garbage, or exhausted
//!   racing-upload retries become conflict copies (`p<new_id>.qpg` inserted after the page with a
//!   `nav.ini` section `"Conflict copy – <device>"`).
//! - Never unlinks user data: local deletes move to `root/trash/` using Grimoire's native trash
//!   layout (`FORMAT.md`), and remote deletes move to `Grimoire Sync/trash/<today>/...`.
//! - Every local file write is atomic (`.tmp`, `fsync`, `rename`).
//! - Saves per-notebook state (`save_notebook`) after every notebook and `save` at the end.
//! - Checks `Grimoire Sync/sync.ini` before any write; refuses writes if `sync_version > SYNC_VERSION`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::gsync_aside::Asides;
use crate::gsync_drive::{
    sweep_temp, Drive, DriveChange, DriveError, GoogleCreds, WorkerDriveError, FOLDER_MIME,
};
use crate::gsync_http::Http;
use crate::gsync_ini::{
    clashing_pages, line_clashes, local_matches_expected, merge_lines, merge_notebook_ini,
    read_local_with_snap, renumber_page_with, unique_gsync_tmp_near, ExpectedLocal, LocalFileSnap, RenumberOutcome,
    LOCAL_CHECK_MD5_LIMIT,
};
use crate::gsync_page::{merge_page, page_base, PageBase, PageMerge};
use crate::gsync_state::{
    category_of, dir_category_of, in_scope, in_scope_with, load_base_text, plan_scoped,
    plan_scoped_ex, prune_disabled_categories, scan_local_scoped, store_base_text, Action,
    BaseEntry, CategoryPolicy, FileSig, Md5Cache, RemoteFile, SlowFiles, SyncCategory, SyncScope,
    SyncState,
};
use crate::md5::{md5_hex, md5_of, Md5};
use crate::util::qlog_str;

pub const SYNC_VERSION: u32 = 1;

const DRIVE_ROOT_NAME: &str = "Grimoire Sync";
const SYNC_INI_REL: &str = "sync.ini";
const BIG_FILE_LIMIT: u64 = 5 * 1024 * 1024;
const NOTEBOOK_INI_MAX: u64 = 1024 * 1024;
const TRASH_KEEP_DAYS: u32 = 30;
const MAX_RACE_ROUNDS: u32 = 2;
const MAX_DELTA_SUBTREES: usize = 8;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Coordinates final local writes under `notebooks/<id>/` with an editor that may open a
/// notebook while a background sync is running.
pub trait WriteGate {
    /// Checks whether `nb_id` is currently busy (open in the editor) before starting its sync.
    fn is_busy(&self, _nb_id: &str) -> bool {
        false
    }

    /// Runs `commit` only if `nb_id` is not busy. Returns `Ok(true)` if committed, `Ok(false)` if
    /// `nb_id` became busy (in which case `commit` was NOT run and this notebook stops for this run).
    fn write(
        &self,
        nb_id: &str,
        commit: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<bool>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPhase {
    CheckingDrive,
    ListingDrive,
    ScanningLocal,
    Downloading,
    Uploading,
    Finalizing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncProgress {
    pub phase: SyncPhase,
    pub done: u32,
    pub total: u32,
    pub nb_name: String,
}

pub struct RunOpts<'a> {
    pub root: &'a Path,
    pub state_dir: &'a Path,
    pub device: &'a str,
    pub busy: &'a [String],
    pub big_files_ok: bool,
    /// The user asked for this run ("Sync now"): with `big_files_ok`, files that kept timing
    /// out are tried again.
    pub manual: bool,
    pub only: Option<&'a str>,
    pub today: &'a str,
    pub gate: Option<&'a dyn WriteGate>,
    /// Maximum concurrent HTTP requests for listing and file transfers.
    /// `0` uses `http.max_concurrency().max(1)`; `1` forces sequential execution.
    pub concurrency: usize,
    /// Optional live progress callback invoked as sync phases and file transfers advance.
    pub progress: Option<&'a (dyn Fn(&SyncProgress) + Sync)>,
    /// Selective sync scope and per-category send/receive policies.
    pub scope: SyncScope,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunResult {
    pub uploaded: u32,
    pub downloaded: u32,
    pub merged: u32,
    pub conflicts: u32,
    pub conflict_notebooks: Vec<String>,
    pub trashed: u32,
    pub skipped_busy: u32,
    pub skipped_changed: u32,
    pub deferred_big: u32,
    /// Notebooks that still have big files waiting for an unmetered network.
    pub deferred_notebooks: Vec<String>,
    /// Notebooks that hit an error of their own (id, short text). The run went on without them.
    pub failed_notebooks: Vec<(String, String)>,
    pub error: Option<DriveError>,
    pub needs_update: bool,
}

struct TempPath(PathBuf);

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn unique_tmp_near(path: &Path, tag: &str) -> TempPath {
    TempPath(unique_gsync_tmp_near(path, tag))
}

fn unique_state_tmp(state_dir: &Path, tag: &str) -> io::Result<TempPath> {
    let tmp_dir = state_dir.join("tmp");
    fs::create_dir_all(&tmp_dir)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    Ok(TempPath(tmp_dir.join(format!("gsync-{tag}-{pid}-{seq}.tmp"))))
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = unique_tmp_near(path, "gsync");
    {
        let mut f = File::create(&tmp.0)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp.0, path)?;
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

pub(crate) fn md5_of_file(path: &Path) -> io::Result<String> {
    use std::io::Read;
    let mut f = File::open(path)?;
    let mut h = Md5::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(md5_hex(&h.finish()))
}

fn sweep_dir_gsync_tmp(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|ft| ft.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if s.starts_with('.') && s.contains(".gsync.") && s.ends_with(".tmp") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn sweep_dir_gsync_tmp_recursive(dir: &Path) {
    sweep_dir_gsync_tmp(dir);
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if s.starts_with('.') || is_excluded_dir_segment(s) {
            continue;
        }
        sweep_dir_gsync_tmp_recursive(&entry.path());
    }
}

fn sweep_local_gsync_tmp(
    root: &Path,
    busy: &[String],
    gate: Option<&dyn WriteGate>,
    scope: &SyncScope,
) {
    sweep_dir_gsync_tmp(root);
    if scope.notebooks.is_enabled() {
        let nb_root = root.join("notebooks");
        if let Ok(entries) = fs::read_dir(&nb_root) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                    continue;
                }
                let name = entry.file_name();
                let Some(nb_id) = name.to_str() else {
                    continue;
                };
                if busy.iter().any(|b| b == nb_id) || gate.is_some_and(|g| g.is_busy(nb_id)) {
                    continue;
                }
                sweep_dir_gsync_tmp(&entry.path());
                sweep_dir_gsync_tmp(&entry.path().join("bg"));
            }
        }
    }
    if scope.stickers.is_enabled() {
        sweep_dir_gsync_tmp(&root.join("stickers"));
    }
    if scope.snips.is_enabled() {
        sweep_dir_gsync_tmp(&root.join("snips"));
    }
    if scope.templates.is_enabled() {
        sweep_dir_gsync_tmp_recursive(&root.join("templates"));
    }
    if scope.photos.is_enabled() {
        sweep_dir_gsync_tmp_recursive(&root.join("photos"));
    }
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_stamp(today: &str) -> String {
    let secs = now_unix_secs().rem_euclid(86_400);
    let hh = secs / 3600;
    let mm = (secs % 3600) / 60;
    let ss = secs % 60;
    let ymd: String = today.chars().filter(|c| c.is_ascii_digit()).collect();
    if ymd.len() == 8 {
        format!("{ymd}-{hh:02}{mm:02}{ss:02}")
    } else {
        let total = now_unix_secs();
        let days = total.div_euclid(86_400);
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + if m <= 2 { 1 } else { 0 };
        format!("{year:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
    }
}

/// Errors that would hit every notebook alike: they stop the run. Anything else is one
/// notebook's own, and the run goes on with the next.
fn is_global(e: &DriveError) -> bool {
    matches!(
        e,
        DriveError::NeedsSignIn | DriveError::NoNetwork | DriveError::Quota
    )
}

/// Notes in `res` that `nb_id` could not be synced (the first error of a notebook counts).
fn record_failed(res: &mut RunResult, nb_id: &str, e: &DriveError) {
    let short: String = e
        .to_string()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(120)
        .collect();
    qlog_str(&format!("gsync: notebook {nb_id} failed: {short}"));
    if !res.failed_notebooks.iter().any(|(id, _)| id == nb_id) {
        res.failed_notebooks.push((nb_id.to_string(), short));
    }
}

fn has_failed(res: &RunResult, nb_id: &str) -> bool {
    res.failed_notebooks.iter().any(|(id, _)| id == nb_id)
}

fn sanitize_device_segment(device: &str) -> String {
    let s: String = device
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "device".to_string()
    } else {
        s
    }
}

fn notebook_id_of(rel: &str) -> Option<&str> {
    let rest = rel.strip_prefix("notebooks/")?;
    let (id, tail) = rest.split_once('/')?;
    if !tail.is_empty() {
        Some(id)
    } else {
        None
    }
}

pub(crate) fn page_id_of(rel: &str) -> Option<(&str, u32)> {
    let rest = rel.strip_prefix("notebooks/")?;
    let (nb_id, tail) = rest.split_once('/')?;
    let stem = tail.strip_prefix('p')?.strip_suffix(".qpg")?;
    if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pid: u32 = stem.parse().ok()?;
    (pid > 0).then_some((nb_id, pid))
}

fn is_zotero_file(rel: &str) -> bool {
    let Some(rest) = rel.strip_prefix("notebooks/") else {
        return false;
    };
    let Some((_nb, sub)) = rest.split_once('/') else {
        return false;
    };
    sub.split('/').any(|seg| seg.starts_with("zotero_"))
}

fn is_list_file(rel: &str) -> bool {
    if rel == "folders.ini" || rel == "folder-looks.ini" || rel == "snip-order.txt" {
        return true;
    }
    let Some(rest) = rel.strip_prefix("notebooks/") else {
        return false;
    };
    let Some((_nb, sub)) = rest.split_once('/') else {
        return false;
    };
    matches!(
        sub,
        "nav.ini"
            | "links.ini"
            | "weblinks.ini"
            | "doclinks.ini"
            | "bg/pages.ini"
            | "bg/index.ini"
            | "erased.txt"
    )
}

fn is_path_skipped(rel: &str, skipped: &[String]) -> bool {
    skipped.iter().any(|s| {
        if s.ends_with('/') {
            rel.starts_with(s.as_str())
        } else {
            rel == s
        }
    })
}

fn parse_sync_version(bytes: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(bytes).ok()?;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "sync_version" {
                return v.trim().parse::<u32>().ok();
            }
        }
    }
    None
}

fn capture_scan_snaps(
    root: &Path,
    files: &BTreeMap<String, FileSig>,
) -> BTreeMap<String, ExpectedLocal> {
    let mut out = BTreeMap::new();
    for (rel, sig) in files {
        let abs = root.join(rel);
        let snap = match fs::symlink_metadata(&abs) {
            Ok(meta) if meta.file_type().is_file() && meta.len() == sig.size => {
                match meta.modified() {
                    Ok(mtime) => ExpectedLocal::Present(LocalFileSnap {
                        size: sig.size,
                        mtime,
                        md5: (sig.size <= LOCAL_CHECK_MD5_LIMIT).then(|| sig.md5.clone()),
                    }),
                    Err(_) => ExpectedLocal::Stale,
                }
            }
            _ => ExpectedLocal::Stale,
        };
        out.insert(rel.clone(), snap);
    }
    out
}

fn expected_from_scan(snaps: &BTreeMap<String, ExpectedLocal>, rel: &str) -> ExpectedLocal {
    snaps.get(rel).cloned().unwrap_or(ExpectedLocal::Absent)
}

fn read_notebook_ini_checked_with_snap(path: &Path) -> Result<(String, ExpectedLocal), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("not a regular file: {}", path.display()));
    }
    if meta.len() > NOTEBOOK_INI_MAX {
        return Err(format!(
            "notebook.ini exceeds 1 MiB ({} bytes): {}",
            meta.len(),
            path.display()
        ));
    }
    let (bytes, snap) = read_local_with_snap(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > NOTEBOOK_INI_MAX {
        return Err(format!("notebook.ini exceeds 1 MiB: {}", path.display()));
    }
    if bytes.contains(&0) {
        return Err(format!("notebook.ini contains NUL: {}", path.display()));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("notebook.ini invalid UTF-8: {e}"))?;
    Ok((text, snap))
}

fn read_notebook_ini_checked(path: &Path) -> Result<String, String> {
    read_notebook_ini_checked_with_snap(path).map(|(text, _)| text)
}

fn read_optional_string_with_snap(path: &Path) -> io::Result<(String, ExpectedLocal)> {
    match read_local_with_snap(path) {
        Ok((bytes, snap)) => {
            let text = String::from_utf8(bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            Ok((text, snap))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((String::new(), ExpectedLocal::Absent)),
        Err(e) => Err(e),
    }
}

pub(crate) fn parse_ini_pages(ini: &str) -> Vec<u32> {
    for raw in ini.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(val) = line.strip_prefix("pages=") {
            return val
                .split(',')
                .filter_map(|tok| tok.trim().parse::<u32>().ok())
                .filter(|&id| id > 0)
                .collect();
        }
    }
    Vec::new()
}

fn parse_ini_next_page_id(ini: &str) -> u32 {
    for raw in ini.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(val) = line.strip_prefix("next_page_id=") {
            if let Ok(n) = val.trim().parse::<u32>() {
                return n;
            }
        }
    }
    0
}

fn parse_ini_name(ini: &str) -> Option<String> {
    for raw in ini.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(val) = line.strip_prefix("name=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn notebook_display_name(root: &Path, nb_id: &str) -> String {
    let ini = root.join("notebooks").join(nb_id).join("notebook.ini");
    if let Ok(text) = fs::read_to_string(&ini) {
        if let Some(name) = parse_ini_name(&text) {
            return name;
        }
    }
    nb_id.to_string()
}

fn emit_progress(o: &RunOpts, phase: SyncPhase, done: u32, total: u32, nb_name: &str) {
    if let Some(cb) = o.progress {
        cb(&SyncProgress {
            phase,
            done,
            total,
            nb_name: nb_name.to_string(),
        });
    }
}

fn has_all_parent_folders(state: &SyncState) -> bool {
    for rel in state.files.keys() {
        let mut cur = rel.as_str();
        while let Some((parent, _)) = cur.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            if !state.folders.contains_key(parent) {
                return false;
            }
            cur = parent;
        }
    }
    true
}

fn is_synced_dir_with(rel_dir: &str, scope: &SyncScope) -> bool {
    dir_category_of(rel_dir).is_some_and(|cat| scope.policy(cat).is_enabled())
}

fn all_enabled_hydrated(state: &SyncState, scope: &SyncScope) -> bool {
    SyncCategory::ALL
        .iter()
        .all(|&cat| !scope.policy(cat).is_enabled() || state.hydrated.contains(&cat))
}

fn is_valid_drive_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && name != "." && name != ".."
}

fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

struct DeltaState {
    remote: BTreeMap<String, RemoteFile>,
    folders: BTreeMap<String, String>,
    known_sizes: HashSet<String>,
    delta_changes: usize,
    new_subtrees: usize,
}

enum DeltaOutcome {
    Applied(DeltaState),
    Fallback(&'static str),
}

/// Applies Google Drive `changes.list` entries directly to the cached remote view built from
/// `state`, skipping self-echoed uploads and unrelated Drive activity, and listing only brand-new
/// synced folders (up to `MAX_DELTA_SUBTREES`) via `drive.list_subtree`.
///
/// Returns `Ok(DeltaOutcome::Fallback(reason))` whenever any structural ambiguity (root/`sync.ini`
/// change, deleted/renamed/moved synced folder, multi-parent item, Drive duplicate, empty MD5, or
/// too many new folders) requires a full `list_tree`.
fn try_apply_changes_delta(
    drive: &mut Drive,
    root_id: &str,
    state: &SyncState,
    changes: &[DriveChange],
    scope: &SyncScope,
) -> Result<DeltaOutcome, DriveError> {
    // Keep only the latest change per Drive file_id (changes.list returns current file state).
    let mut latest_idx: HashMap<&str, usize> = HashMap::with_capacity(changes.len());
    for (idx, c) in changes.iter().enumerate() {
        if c.file_id.is_empty() {
            return Ok(DeltaOutcome::Fallback("empty file_id"));
        }
        latest_idx.insert(c.file_id.as_str(), idx);
    }
    let mut deduped: Vec<&DriveChange> = Vec::with_capacity(latest_idx.len());
    for (idx, c) in changes.iter().enumerate() {
        if latest_idx.get(c.file_id.as_str()).copied() == Some(idx) {
            deduped.push(c);
        }
    }

    let mut dir_to_folder_id: BTreeMap<String, String> = BTreeMap::new();
    let mut folder_id_to_dir: HashMap<String, String> = HashMap::new();
    dir_to_folder_id.insert(String::new(), root_id.to_string());
    folder_id_to_dir.insert(root_id.to_string(), String::new());
    for (rel_dir, fid) in &state.folders {
        if !fid.is_empty() && is_synced_dir_with(rel_dir, scope) {
            dir_to_folder_id.insert(rel_dir.clone(), fid.clone());
            folder_id_to_dir.insert(fid.clone(), rel_dir.clone());
        }
    }

    let mut remote: BTreeMap<String, RemoteFile> = BTreeMap::new();
    let mut id_to_rel: HashMap<String, String> = HashMap::with_capacity(state.files.len());
    for (rel, entry) in &state.files {
        if !entry.drive_id.is_empty() && in_scope_with(rel, scope) {
            remote.insert(
                rel.clone(),
                RemoteFile {
                    id: entry.drive_id.clone(),
                    md5: entry.md5.clone(),
                    size: 0,
                },
            );
            id_to_rel.insert(entry.drive_id.clone(), rel.clone());
        }
    }

    // 0. Global / known-folder structural guards.
    for c in &deduped {
        let cid = c.file_id.as_str();
        if cid == root_id {
            return Ok(DeltaOutcome::Fallback("root folder changed"));
        }
        if let Some(f) = &c.file {
            if !f.id.is_empty() && f.id != cid {
                return Ok(DeltaOutcome::Fallback("mismatched change file id"));
            }
            if f.name == DRIVE_ROOT_NAME || f.name == SYNC_INI_REL {
                return Ok(DeltaOutcome::Fallback("root or sync.ini changed"));
            }
        } else if !c.removed
            && (id_to_rel.contains_key(cid) || folder_id_to_dir.contains_key(cid))
        {
            return Ok(DeltaOutcome::Fallback("missing file metadata"));
        }

        if let Some(known_dir) = folder_id_to_dir.get(cid) {
            if c.removed {
                return Ok(DeltaOutcome::Fallback("known folder removed"));
            }
            let Some(f) = &c.file else {
                return Ok(DeltaOutcome::Fallback("known folder missing metadata"));
            };
            if f.trashed || f.mime_type != FOLDER_MIME || f.parents.len() != 1 {
                return Ok(DeltaOutcome::Fallback("known folder trashed or changed type"));
            }
            let (exp_parent_dir, exp_name) = match known_dir.rsplit_once('/') {
                Some((p, n)) => (p, n),
                None => ("", known_dir.as_str()),
            };
            let exp_parent_id = dir_to_folder_id.get(exp_parent_dir).map(String::as_str);
            if f.name != exp_name || exp_parent_id != Some(f.parents[0].as_str()) {
                return Ok(DeltaOutcome::Fallback("known folder renamed or moved"));
            }
        }
    }

    let mut delta_changes: usize = 0;

    // 1. Pass 1: file removals, trashes, and moves out of their previous synced path.
    for c in &deduped {
        let cid = c.file_id.as_str();
        let Some(old_rel) = id_to_rel.get(cid).cloned() else {
            continue;
        };
        if c.removed || c.file.as_ref().is_none_or(|f| f.trashed) {
            remote.remove(&old_rel);
            id_to_rel.remove(cid);
            delta_changes += 1;
            continue;
        }
        let f = c.file.as_ref().unwrap();
        if f.mime_type == FOLDER_MIME {
            return Ok(DeltaOutcome::Fallback("known file became folder"));
        }
        if f.parents.len() > 1 {
            return Ok(DeltaOutcome::Fallback("known file has multiple parents"));
        }
        let new_rel_in_known = f
            .parents
            .first()
            .and_then(|pid| folder_id_to_dir.get(pid))
            .filter(|_| is_valid_drive_name(&f.name))
            .map(|pdir| join_rel(pdir, &f.name));
        match new_rel_in_known {
            Some(ref new_rel) if new_rel == SYNC_INI_REL => {
                return Ok(DeltaOutcome::Fallback("sync.ini changed"));
            }
            Some(ref new_rel) if in_scope_with(new_rel, scope) && new_rel == &old_rel => {
                // Still at the exact same path; Pass 2 checks MD5 for update vs self-echo.
            }
            _ => {
                // Moved into trash, outside Grimoire Sync, renamed, or moved to another folder.
                remote.remove(&old_rel);
                id_to_rel.remove(cid);
                delta_changes += 1;
            }
        }
    }

    // 2. Discover brand-new synced folders (e.g. a new notebook created on another device) and
    //    list only those new subtrees instead of walking the entire Drive tree.
    let mut new_folder_changes: Vec<&DriveChange> = Vec::new();
    let mut new_root_folders: Vec<(String, String)> = Vec::new();
    for c in &deduped {
        if c.removed {
            continue;
        }
        let Some(f) = &c.file else {
            continue;
        };
        if f.trashed || f.mime_type != FOLDER_MIME || folder_id_to_dir.contains_key(&c.file_id) {
            continue;
        }
        if f.parents.len() > 1 {
            if f.parents.iter().any(|p| folder_id_to_dir.contains_key(p)) {
                return Ok(DeltaOutcome::Fallback("new folder has multiple parents"));
            }
            continue;
        }
        new_folder_changes.push(c);
        let Some(pid) = f.parents.first() else {
            continue;
        };
        let Some(pdir) = folder_id_to_dir.get(pid) else {
            continue;
        };
        if !is_valid_drive_name(&f.name) {
            continue;
        }
        let rel_dir = join_rel(pdir, &f.name);
        if is_synced_dir_with(&rel_dir, scope) {
            new_root_folders.push((rel_dir, c.file_id.clone()));
        }
    }

    if new_root_folders.len() > MAX_DELTA_SUBTREES {
        return Ok(DeltaOutcome::Fallback("many new folders"));
    }

    let mut known_sizes: HashSet<String> = HashSet::new();
    let mut listed_subtree_folder_ids: HashSet<String> = HashSet::new();
    for (rel_dir, fid) in &new_root_folders {
        if dir_to_folder_id.contains_key(rel_dir) {
            return Ok(DeltaOutcome::Fallback("duplicate new folder name"));
        }
        let subtree = drive.list_subtree(rel_dir, fid)?;
        if subtree.has_duplicates {
            return Ok(DeltaOutcome::Fallback("duplicates in new folder"));
        }
        for (sub_dir, sub_fid) in subtree.folders {
            if !is_synced_dir_with(&sub_dir, scope) {
                continue;
            }
            if dir_to_folder_id
                .get(&sub_dir)
                .is_some_and(|existing| existing != &sub_fid)
            {
                return Ok(DeltaOutcome::Fallback("duplicate subfolder name"));
            }
            dir_to_folder_id.insert(sub_dir.clone(), sub_fid.clone());
            folder_id_to_dir.insert(sub_fid.clone(), sub_dir);
            listed_subtree_folder_ids.insert(sub_fid);
        }
        for (sub_rel, sub_rf) in subtree.files {
            if sub_rel == SYNC_INI_REL {
                return Ok(DeltaOutcome::Fallback("sync.ini in new subtree"));
            }
            if !in_scope_with(&sub_rel, scope) {
                continue;
            }
            if sub_rf.md5.is_empty() {
                return Ok(DeltaOutcome::Fallback("empty remote md5 in new subtree"));
            }
            if remote
                .get(&sub_rel)
                .is_some_and(|existing| existing.id != sub_rf.id)
            {
                return Ok(DeltaOutcome::Fallback("duplicate file in new subtree"));
            }
            id_to_rel.insert(sub_rf.id.clone(), sub_rel.clone());
            remote.insert(sub_rel.clone(), sub_rf);
            known_sizes.insert(sub_rel);
            delta_changes += 1;
        }
    }

    // Verify no remaining new synced subfolder escaped the subtree listings (e.g. raced creation).
    for c in &new_folder_changes {
        if folder_id_to_dir.contains_key(&c.file_id) {
            continue;
        }
        let Some(f) = &c.file else {
            continue;
        };
        if let Some(pid) = f.parents.first() {
            if let Some(pdir) = folder_id_to_dir.get(pid) {
                if is_valid_drive_name(&f.name) && is_synced_dir_with(&join_rel(pdir, &f.name), scope) {
                    return Ok(DeltaOutcome::Fallback("uncovered nested new folder"));
                }
            }
        }
    }

    // 3. Pass 2: active file creations, updates, and self-echoes in synced folders.
    for c in &deduped {
        if c.removed {
            continue;
        }
        let Some(f) = &c.file else {
            continue;
        };
        if f.trashed || f.mime_type == FOLDER_MIME {
            continue;
        }
        if f.parents.len() > 1 {
            if f.parents.iter().any(|p| folder_id_to_dir.contains_key(p)) {
                return Ok(DeltaOutcome::Fallback("file has multiple parents"));
            }
            continue;
        }
        let Some(pid) = f.parents.first() else {
            continue;
        };
        let Some(pdir) = folder_id_to_dir.get(pid) else {
            continue;
        };
        if !is_valid_drive_name(&f.name) {
            continue;
        }
        let new_rel = join_rel(pdir, &f.name);
        if new_rel == SYNC_INI_REL {
            return Ok(DeltaOutcome::Fallback("sync.ini changed"));
        }
        if !in_scope_with(&new_rel, scope) {
            continue;
        }
        let cid = c.file_id.as_str();
        if listed_subtree_folder_ids.contains(pid) {
            // Freshly listed by list_subtree above; guard only against a duplicate ID mismatch.
            if remote.get(&new_rel).is_some_and(|e| e.id != cid) {
                return Ok(DeltaOutcome::Fallback("duplicate file in listed subtree"));
            }
            continue;
        }
        if f.md5.is_empty() {
            return Ok(DeltaOutcome::Fallback("empty remote md5"));
        }
        match remote.get_mut(&new_rel) {
            Some(existing) if existing.id != cid => {
                return Ok(DeltaOutcome::Fallback("duplicate remote file"));
            }
            Some(existing) if existing.md5 == f.md5 => {
                // Self-echoed upload or metadata-only touch: record real size without triggering work.
                existing.size = f.size;
                known_sizes.insert(new_rel);
            }
            _ => {
                remote.insert(
                    new_rel.clone(),
                    RemoteFile {
                        id: cid.to_string(),
                        md5: f.md5.clone(),
                        size: f.size,
                    },
                );
                id_to_rel.insert(cid.to_string(), new_rel.clone());
                known_sizes.insert(new_rel);
                delta_changes += 1;
            }
        }
    }

    dir_to_folder_id.remove("");
    Ok(DeltaOutcome::Applied(DeltaState {
        remote,
        folders: dir_to_folder_id,
        known_sizes,
        delta_changes,
        new_subtrees: new_root_folders.len(),
    }))
}

fn sync_state_folders_from_drive(state: &mut SyncState, drive: &Drive, scope: &SyncScope) {
    state.folders.clear();
    for (rel_dir, fid) in drive.folder_ids() {
        if !is_synced_dir_with(rel_dir, scope) || fid.is_empty() {
            continue;
        }
        state.folders.insert(rel_dir.clone(), fid.clone());
    }
}

fn count_planned_transfers(
    root_actions: &[(String, Action)],
    nb_groups: &BTreeMap<String, Vec<(String, Action)>>,
    o: &RunOpts,
) -> (u32, u32) {
    let mut dl = 0u32;
    let mut ul = 0u32;
    let mut count_one = |rel: &str, act: Action| match act {
        Action::Download => dl = dl.saturating_add(1),
        Action::Upload if !(is_zotero_file(rel) && o.device != "kindle") => {
            ul = ul.saturating_add(1);
        }
        _ => {}
    };
    if o.only.is_none() {
        for (rel, act) in root_actions {
            count_one(rel, *act);
        }
    }
    for (nb_id, actions) in nb_groups {
        if let Some(only_id) = o.only {
            if nb_id != only_id {
                continue;
            }
        }
        if o.busy.iter().any(|b| b == nb_id) || o.gate.is_some_and(|g| g.is_busy(nb_id)) {
            continue;
        }
        for (rel, act) in actions {
            count_one(rel, *act);
        }
    }
    (dl, ul)
}

fn format_pages_csv(pages: &[u32]) -> String {
    let mut s = String::new();
    for (i, &id) in pages.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&id.to_string());
    }
    s
}

/// Reconstructs a synthetic base `notebook.ini` from `local_ini`, `remote_ini`, and `SyncState`
/// without storing base ini text on disk:
/// - If `local` md5 == base md5 -> `local_ini`.
/// - Else if `remote` md5 == base md5 -> `remote_ini`.
/// - Else if `notebook.ini` was never in `SyncState` (first sync) -> `""` (valid for
///   `merge_notebook_ini` and `clashing_pages`).
/// - Else -> other keys taken from `remote_ini`, and `pages=` reconstructed as the intersection
///   of `local` and `remote` pages restricted to pages that existed in `SyncState` (so newly
///   added clashing page ids on both sides stay outside base and are caught by `clashing_pages`),
///   plus any `SyncState` page removed on one side whose surviving side left its `.qpg` unchanged
///   (so unedited single-side page deletes propagate while edit-beats-delete preserves edited
///   pages).
fn reconstruct_base_notebook_ini(
    nb_id: &str,
    local_ini: &str,
    remote_ini: &str,
    local_files: &BTreeMap<String, FileSig>,
    remote_files: &BTreeMap<String, RemoteFile>,
    state: &SyncState,
    newly_created_pages: &BTreeSet<u32>,
) -> String {
    let ini_rel = format!("notebooks/{nb_id}/notebook.ini");
    let Some(base_entry) = state.files.get(&ini_rel) else {
        return String::new();
    };
    if let Some(rf) = remote_files.get(&ini_rel) {
        if !base_entry.drive_id.is_empty() && base_entry.drive_id != rf.id {
            return String::new();
        }
    }
    if md5_of(local_ini.as_bytes()).eq_ignore_ascii_case(&base_entry.md5) {
        return local_ini.to_string();
    }
    if md5_of(remote_ini.as_bytes()).eq_ignore_ascii_case(&base_entry.md5) {
        return remote_ini.to_string();
    }

    let local_pages = parse_ini_pages(local_ini);
    let remote_pages = parse_ini_pages(remote_ini);
    let local_set: HashSet<u32> = local_pages.iter().copied().collect();
    let remote_set: HashSet<u32> = remote_pages.iter().copied().collect();

    let state_page_ids: HashSet<u32> = state
        .files
        .keys()
        .filter_map(|k| page_id_of(k))
        .filter(|(id, _)| *id == nb_id)
        .map(|(_, pid)| pid)
        .filter(|pid| !newly_created_pages.contains(pid))
        .collect();

    let mut base_pages: Vec<u32> = Vec::new();
    let mut seen: HashSet<u32> = HashSet::new();

    // Walk remote_pages first (preserving order), then local_pages.
    for &pid in &remote_pages {
        if !state_page_ids.contains(&pid) {
            continue;
        }
        let include = if local_set.contains(&pid) {
            true
        } else {
            // Local deleted pid; include in base only if remote did not edit it (edit beats delete).
            let rel = format!("notebooks/{nb_id}/p{pid}.qpg");
            match (state.files.get(&rel), remote_files.get(&rel)) {
                (Some(b), Some(r)) => r.md5.eq_ignore_ascii_case(&b.md5),
                _ => true,
            }
        };
        if include && seen.insert(pid) {
            base_pages.push(pid);
        }
    }
    for &pid in &local_pages {
        if !state_page_ids.contains(&pid) || remote_set.contains(&pid) {
            continue;
        }
        // Remote deleted pid; include in base only if local did not edit it (edit beats delete).
        let rel = format!("notebooks/{nb_id}/p{pid}.qpg");
        let include = match (state.files.get(&rel), local_files.get(&rel)) {
            (Some(b), Some(l)) => l.md5.eq_ignore_ascii_case(&b.md5),
            _ => true,
        };
        if include && seen.insert(pid) {
            base_pages.push(pid);
        }
    }

    let pages_line = format!("pages={}", format_pages_csv(&base_pages));
    let mut out = String::with_capacity(remote_ini.len() + 32);
    let mut wrote_pages = false;
    for seg in remote_ini.split_inclusive('\n') {
        let stripped = seg.trim_end_matches(['\r', '\n']);
        let eol = &seg[stripped.len()..];
        if stripped.starts_with("pages=") {
            out.push_str(&pages_line);
            out.push_str(if eol.is_empty() { "\n" } else { eol });
            wrote_pages = true;
        } else {
            out.push_str(seg);
        }
    }
    if !wrote_pages {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&pages_line);
        out.push('\n');
    }
    out
}

fn format_conflict_nav_title(device: &str) -> String {
    let raw = format!("Conflict copy \u{2013} {device}");
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.len() <= 95 {
        return trimmed.to_string();
    }
    let mut end = 95;
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim_end().to_string()
}

fn rewrite_notebook_ini_pages(text: &str, pages: &[u32], min_pid: u32) -> String {
    let min_next = pages
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .max(min_pid)
        .saturating_add(1);
    let new_next = parse_ini_next_page_id(text).max(min_next);

    let mut out = String::with_capacity(text.len() + 32);
    let mut wrote_pages = false;
    let mut wrote_next = false;
    for seg in text.split_inclusive('\n') {
        let stripped = seg.trim_end_matches(['\r', '\n']);
        let eol = &seg[stripped.len()..];
        let eol_out = if eol.is_empty() { "\n" } else { eol };
        if stripped.starts_with("pages=") {
            out.push_str("pages=");
            out.push_str(&format_pages_csv(pages));
            out.push_str(eol_out);
            wrote_pages = true;
        } else if stripped.starts_with("next_page_id=") {
            out.push_str(&format!("next_page_id={new_next}"));
            out.push_str(eol_out);
            wrote_next = true;
        } else {
            out.push_str(seg);
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !wrote_pages {
        out.push_str("pages=");
        out.push_str(&format_pages_csv(pages));
        out.push('\n');
    }
    if !wrote_next {
        out.push_str(&format!("next_page_id={new_next}\n"));
    }
    out
}

/// Inserts `new_pid` immediately after `orig_pid` in `notebook.ini`'s `pages=` list (or at the
/// end if `orig_pid` is absent) and ensures `next_page_id > new_pid`.
fn insert_page_in_notebook_ini(text: &str, orig_pid: u32, new_pid: u32) -> String {
    let mut pages = parse_ini_pages(text);
    if !pages.contains(&new_pid) {
        if let Some(pos) = pages.iter().position(|&id| id == orig_pid) {
            pages.insert(pos + 1, new_pid);
        } else {
            pages.push(new_pid);
        }
    }
    rewrite_notebook_ini_pages(text, &pages, new_pid)
}

/// Re-inserts `pid` after its nearest surviving predecessor from `order_hint` (or at the start if
/// it had no surviving predecessor, or at the end if absent from `order_hint`), ensuring
/// `next_page_id > pid`.
fn reinsert_page_after_predecessor(text: &str, pid: u32, order_hint: &[u32]) -> String {
    let mut pages = parse_ini_pages(text);
    if !pages.contains(&pid) {
        match order_hint.iter().position(|&id| id == pid) {
            Some(0) => pages.insert(0, pid),
            Some(idx) => {
                if let Some(pos) = order_hint[..idx]
                    .iter()
                    .rev()
                    .find_map(|prev| pages.iter().position(|&id| id == *prev))
                {
                    pages.insert(pos + 1, pid);
                } else {
                    pages.insert(0, pid);
                }
            }
            None => pages.push(pid),
        }
    }
    rewrite_notebook_ini_pages(text, &pages, pid)
}

fn append_nav_section(existing: &str, pid: u32, title: &str) -> String {
    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("name.{pid}={title}\n"));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateCommit {
    Committed,
    Busy,
    Changed,
}

fn is_excluded_dir_segment(seg: &str) -> bool {
    seg == ".page-previews"
        || seg == ".cache"
        || seg.ends_with(".tmp")
        || seg.contains(".damaged-")
        || seg.contains(".conflict-")
}

fn walk_check_no_extra_in_scope(
    dir: &Path,
    rel_prefix: &str,
    nb_snaps: &BTreeMap<String, ExpectedLocal>,
) -> io::Result<bool> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e),
    };
    for entry in rd {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if is_excluded_dir_segment(name_str) {
            continue;
        }
        let rel = format!("{rel_prefix}/{name_str}");
        if ft.is_dir() {
            if !walk_check_no_extra_in_scope(&entry.path(), &rel, nb_snaps)? {
                return Ok(false);
            }
        } else if ft.is_file() && in_scope(&rel) && !nb_snaps.contains_key(&rel) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn notebook_dir_matches_snaps(
    root: &Path,
    nb_id: &str,
    nb_snaps: &BTreeMap<String, ExpectedLocal>,
) -> io::Result<bool> {
    for (rel, expected) in nb_snaps {
        if !local_matches_expected(&root.join(rel), expected)? {
            return Ok(false);
        }
    }
    let nb_dir = root.join("notebooks").join(nb_id);
    walk_check_no_extra_in_scope(&nb_dir, &format!("notebooks/{nb_id}"), nb_snaps)
}

/// Moves a whole notebook folder `root/notebooks/<nb_id>` into `root/trash/<nb_id>-<time>`
/// (Grimoire's `TrashKind::Notebook` format, directly restorable by Files > Trash).
/// Re-checks every scanned file and ensures no new in-scope file appeared inside the gate.
fn trash_local_notebook_gated(
    root: &Path,
    nb_id: &str,
    nb_snaps: &BTreeMap<String, ExpectedLocal>,
    gate: Option<&dyn WriteGate>,
) -> io::Result<GateCommit> {
    let src = root.join("notebooks").join(nb_id);
    let trash_dir = root.join("trash");
    fs::create_dir_all(&trash_dir)?;
    let mut changed = false;
    let mut do_move = || -> io::Result<()> {
        if !notebook_dir_matches_snaps(root, nb_id, nb_snaps)? {
            changed = true;
            return Ok(());
        }
        if !src.exists() {
            return Ok(());
        }
        let mut ts = now_unix_secs().max(1);
        let dst = loop {
            let cand = trash_dir.join(format!("{nb_id}-{ts}"));
            if !cand.exists() {
                break cand;
            }
            ts += 1;
        };
        fs::rename(&src, &dst)?;
        if let Ok(d) = File::open(&trash_dir) {
            let _ = d.sync_all();
        }
        Ok(())
    };
    let committed = match gate {
        Some(g) => g.write(nb_id, &mut do_move)?,
        None => {
            do_move()?;
            true
        }
    };
    if !committed {
        return Ok(GateCommit::Busy);
    }
    if changed {
        return Ok(GateCommit::Changed);
    }
    Ok(GateCommit::Committed)
}

/// Derives `root`'s path relative to Grimoire's storage root (mirroring `fsview::fsview_root`
/// and `FsStorage::open`): checks `GRIMOIRE_STORAGE` off-Kindle, then `/mnt/us`, and falls back
/// to `root` relative to its parent directory when outside any storage root.
fn storage_prefix_for_root(root: &Path) -> String {
    let valid_rel = |r: &str| -> bool {
        !r.is_empty()
            && !r.contains(['\n', '\r', '\0'])
            && r.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
    };
    let strip_under = |root_str: &str, storage_root: &str| -> Option<String> {
        let base = storage_root.trim_end_matches('/');
        if !base.starts_with('/') || base.is_empty() {
            return None;
        }
        let rel = root_str
            .strip_prefix(base)
            .and_then(|r| r.strip_prefix('/'))?
            .trim_end_matches('/');
        valid_rel(rel).then(|| rel.to_string())
    };

    if let Some(root_str) = root.to_str().map(|s| s.trim_end_matches('/')) {
        #[cfg(not(feature = "kindle"))]
        if let Ok(env_storage) = std::env::var("GRIMOIRE_STORAGE") {
            if let Some(rel) = strip_under(root_str, &env_storage) {
                return rel;
            }
        }
        if let Some(rel) = strip_under(root_str, "/mnt/us") {
            return rel;
        }
    }

    root.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty() && !s.contains(['/', '\n', '\r', '\0']))
        .unwrap_or("grimoire")
        .to_string()
}

/// Moves a single local file `root/<rel>` into `root/trash/` without unlinking:
/// - Pages (`notebooks/<nb>/p<pid>.qpg`) use `<nb>-p<pid>-<time>` (`TrashKind::Page`).
/// - Other files use `files-<YYYYMMDD-HHMMSS>-<4 hex>/` with a `.grimoire-trash` record
///   (`FORMAT.md` "The trash").
///
/// Re-checks `expected` inside the commit closure.
fn trash_local_file_gated(
    root: &Path,
    rel: &str,
    today: &str,
    expected: &ExpectedLocal,
    gate: Option<&dyn WriteGate>,
) -> io::Result<GateCommit> {
    let src = root.join(rel);
    let nb_opt = notebook_id_of(rel);
    if nb_opt.is_none() && !src.exists() {
        return Ok(GateCommit::Committed);
    }
    let trash_dir = root.join("trash");
    fs::create_dir_all(&trash_dir)?;

    if let Some((nb_id, pid)) = page_id_of(rel) {
        let mut changed = false;
        let mut do_move = || -> io::Result<()> {
            if !local_matches_expected(&src, expected)? {
                changed = true;
                return Ok(());
            }
            if !src.exists() {
                return Ok(());
            }
            let mut ts = now_unix_secs().max(1);
            let dst = loop {
                let cand = trash_dir.join(format!("{nb_id}-p{pid}-{ts}"));
                if !cand.exists() {
                    break cand;
                }
                ts += 1;
            };
            fs::rename(&src, &dst)?;
            if let Ok(d) = File::open(&trash_dir) {
                let _ = d.sync_all();
            }
            Ok(())
        };
        let committed = match gate {
            Some(g) => g.write(nb_id, &mut do_move)?,
            None => {
                do_move()?;
                true
            }
        };
        if !committed {
            return Ok(GateCommit::Busy);
        }
        if changed {
            return Ok(GateCommit::Changed);
        }
        return Ok(GateCommit::Committed);
    }

    let stamp = format_stamp(today);
    let ts = now_unix_secs().max(1);
    let mut wrapper = None;
    for attempt in 0u32..4096 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed) as u32;
        let hex = (seq.wrapping_add(attempt).wrapping_mul(2654435761)) & 0xffff;
        let cand = trash_dir.join(format!("files-{stamp}-{hex:04x}"));
        match fs::create_dir(&cand) {
            Ok(()) => {
                wrapper = Some(cand);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let wrapper = wrapper.ok_or_else(|| {
        io::Error::new(io::ErrorKind::AlreadyExists, "cannot allocate trash wrapper dir")
    })?;

    let root_prefix = storage_prefix_for_root(root);
    let record = format!(
        "# Grimoire: where this went from, for Restore (docs/FORMAT.md, The trash)\nfrom={root_prefix}/{rel}\ntime={ts}\n"
    );
    write_file_atomic(&wrapper.join(".grimoire-trash"), record.as_bytes())?;

    let file_name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?
        .to_os_string();
    let dst = wrapper.join(file_name);
    let mut changed = false;
    let mut do_move = || -> io::Result<()> {
        if !local_matches_expected(&src, expected)? {
            changed = true;
            return Ok(());
        }
        if !src.exists() {
            return Ok(());
        }
        fs::rename(&src, &dst)?;
        if let Ok(d) = File::open(&wrapper) {
            let _ = d.sync_all();
        }
        if let Ok(d) = File::open(&trash_dir) {
            let _ = d.sync_all();
        }
        Ok(())
    };
    let committed = match (nb_opt, gate) {
        (Some(nb_id), Some(g)) => g.write(nb_id, &mut do_move)?,
        _ => {
            do_move()?;
            true
        }
    };
    if !committed {
        let _ = fs::remove_dir_all(&wrapper);
        return Ok(GateCommit::Busy);
    }
    if changed {
        let _ = fs::remove_dir_all(&wrapper);
        return Ok(GateCommit::Changed);
    }
    Ok(GateCommit::Committed)
}

/// Saves `local_bytes` beside `path` as `<file>.conflict-<device>-<YYYYMMDD-HHMMSS>` (or `-N` if
/// that name already exists). Conflict names are out of sync scope (`gsync_state::in_scope`).
/// Prepares the temp file outside `gate` and performs the final rename inside `gate` when under
/// `notebooks/<id>/`. When `expected_source` is `Some`, re-checks `path` inside the commit
/// closure so a modified local file aborts without leaving an orphan conflict copy.
fn write_non_page_conflict_copy_gated(
    rel: &str,
    path: &Path,
    local_bytes: &[u8],
    expected_source: Option<&ExpectedLocal>,
    device: &str,
    today: &str,
    gate: Option<&dyn WriteGate>,
) -> io::Result<GateCommit> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = unique_tmp_near(path, "gsync");
    {
        let mut f = File::create(&tmp.0)?;
        f.write_all(local_bytes)?;
        f.sync_all()?;
    }
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let dev = sanitize_device_segment(device);
    let stamp = format_stamp(today);
    let nb_opt = notebook_id_of(rel);
    let mut changed = false;
    let mut do_commit = || -> io::Result<()> {
        if let Some(exp) = expected_source {
            if !local_matches_expected(path, exp)? {
                changed = true;
                return Ok(());
            }
        }
        for n in 0u32..1000 {
            let cand_name = if n == 0 {
                format!("{base_name}.conflict-{dev}-{stamp}")
            } else {
                format!("{base_name}.conflict-{dev}-{stamp}-{n}")
            };
            let cand = parent.join(cand_name);
            if !cand.exists() {
                fs::rename(&tmp.0, &cand)?;
                if let Ok(d) = File::open(parent) {
                    let _ = d.sync_all();
                }
                return Ok(());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "cannot allocate conflict copy filename",
        ))
    };
    let committed = match (nb_opt, gate) {
        (Some(nb_id), Some(g)) => g.write(nb_id, &mut do_commit)?,
        _ => {
            do_commit()?;
            true
        }
    };
    if !committed {
        return Ok(GateCommit::Busy);
    }
    if changed {
        return Ok(GateCommit::Changed);
    }
    Ok(GateCommit::Committed)
}

fn page_base_for_file(rel: &str, abs: &Path) -> Option<PageBase> {
    page_id_of(rel)?;
    let bytes = fs::read(abs).ok()?;
    page_base(&bytes)
}

fn max_page_id_in_notebook(
    nb_id: &str,
    local_ini: Option<&str>,
    remote_ini: Option<&str>,
    local_files: &BTreeMap<String, FileSig>,
    remote_files: &BTreeMap<String, RemoteFile>,
    state: &SyncState,
) -> u32 {
    let mut max_id = 0u32;
    if let Some(ini) = local_ini {
        for pid in parse_ini_pages(ini) {
            max_id = max_id.max(pid);
        }
        max_id = max_id.max(parse_ini_next_page_id(ini).saturating_sub(1));
    }
    if let Some(ini) = remote_ini {
        for pid in parse_ini_pages(ini) {
            max_id = max_id.max(pid);
        }
        max_id = max_id.max(parse_ini_next_page_id(ini).saturating_sub(1));
    }
    for k in local_files
        .keys()
        .chain(remote_files.keys())
        .chain(state.files.keys())
    {
        if let Some((id, pid)) = page_id_of(k) {
            if id == nb_id {
                max_id = max_id.max(pid);
            }
        }
    }
    max_id
}

fn local_notebook_max_page_id(root: &Path, nb_id: &str) -> u32 {
    let nb_dir = root.join("notebooks").join(nb_id);
    let Ok(rd) = fs::read_dir(&nb_dir) else {
        return 0;
    };
    let mut max_id = 0u32;
    for entry in rd.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let rel = format!("notebooks/{nb_id}/{name_str}");
        if let Some((_, pid)) = page_id_of(&rel) {
            max_id = max_id.max(pid);
        }
    }
    max_id
}

enum UploadOutcome {
    Clean(RemoteFile),
    Remerged(RemoteFile),
    ConflictCopy(u32),
    NonPageConflict(RemoteFile),
}

enum RaceMergeStep {
    Retry(Vec<u8>),
    Done(UploadOutcome),
}

enum TargetUpload {
    Uploaded,
    RemoteChanged(RemoteFile),
}

enum SyncErr {
    Drive(DriveError),
    Busy,
    Changed,
}

impl From<DriveError> for SyncErr {
    fn from(e: DriveError) -> Self {
        SyncErr::Drive(e)
    }
}

struct DeferredConflict {
    orig_pid: u32,
    new_pid: u32,
    orig_expected: ExpectedLocal,
    local_bytes: Vec<u8>,
    remote_bytes: Vec<u8>,
    remote_rf: RemoteFile,
}

enum PlannedIni {
    None,
    Merge {
        final_text: String,
        removed_pages: BTreeSet<u32>,
        local_snap: ExpectedLocal,
    },
    ReceiveOnlyMerge(RemoteFile),
    Download(RemoteFile),
    Upload,
    Noop,
    TrashLocal,
    TrashRemote,
    ForgetBase,
}

struct SyncCtx<'a, 'h> {
    drive: &'a mut Drive<'h>,
    state: &'a mut SyncState,
    remote: &'a mut BTreeMap<String, RemoteFile>,
    o: &'a RunOpts<'a>,
    res: &'a mut RunResult,
    asides: &'a Asides,
    slow: &'a SlowFiles,
    effective_concurrency: usize,
    dl_done: u32,
    dl_total: u32,
    ul_done: u32,
    ul_total: u32,
    nb_names: BTreeMap<String, String>,
    state_diverged_from_remote: bool,
}

impl<'a, 'h> SyncCtx<'a, 'h> {
    fn is_nb_busy(&self, nb_id: &str) -> bool {
        self.o.busy.iter().any(|b| b == nb_id)
            || self.o.gate.is_some_and(|g| g.is_busy(nb_id))
    }

    fn nb_name_for_rel(&mut self, rel: &str) -> String {
        let Some(nb_id) = notebook_id_of(rel) else {
            return String::new();
        };
        if let Some(cached) = self.nb_names.get(nb_id) {
            return cached.clone();
        }
        let name = notebook_display_name(self.o.root, nb_id);
        self.nb_names.insert(nb_id.to_string(), name.clone());
        name
    }

    fn cache_nb_name_from_ini(&mut self, nb_id: &str, ini: &str) {
        if let Some(name) = parse_ini_name(ini) {
            self.nb_names.insert(nb_id.to_string(), name);
        }
    }

    fn report_download_done(&mut self, rel: &str) {
        let nb_name = self.nb_name_for_rel(rel);
        self.dl_done = self.dl_done.saturating_add(1);
        self.dl_total = self.dl_total.max(self.dl_done);
        emit_progress(
            self.o,
            SyncPhase::Downloading,
            self.dl_done,
            self.dl_total,
            &nb_name,
        );
    }

    fn report_upload_done(&mut self, rel: &str) {
        let nb_name = self.nb_name_for_rel(rel);
        self.ul_done = self.ul_done.saturating_add(1);
        self.ul_total = self.ul_total.max(self.ul_done);
        emit_progress(
            self.o,
            SyncPhase::Uploading,
            self.ul_done,
            self.ul_total,
            &nb_name,
        );
    }

    fn record_deferred(&mut self, rel: &str) {
        self.res.deferred_big += 1;
        if let Some(id) = notebook_id_of(rel) {
            if !self.res.deferred_notebooks.iter().any(|x| x == id) {
                self.res.deferred_notebooks.push(id.to_string());
            }
        }
    }

    /// A file that ran out of time in two runs in a row waits, like a big one, for a "Sync now"
    /// on a network where big files go. A notebook's page list and navigation are never big.
    fn defer_slow(&mut self, rel: &str) -> bool {
        let retry = self.o.manual && self.o.big_files_ok;
        let index = rel.ends_with("/notebook.ini") || rel.ends_with("/nav.ini");
        if retry || index || !self.slow.is_slow(rel) {
            return false;
        }
        qlog_str(&format!("gsync: {rel} timed out before; waiting for Sync now"));
        self.record_deferred(rel);
        true
    }

    /// Saved as the run goes, so that a run that is cut short still counts.
    fn save_slow(&self) {
        let (done, timed_out) = self.drive.transfers();
        if let Err(e) = self.slow.save(self.o.state_dir, done, timed_out) {
            qlog_str(&format!("gsync: cannot save the slow files: {e}"));
        }
    }

    fn record_conflict(&mut self, nb_id: Option<&str>) {
        self.res.conflicts += 1;
        if let Some(id) = nb_id.filter(|s| !s.is_empty()) {
            if !self.res.conflict_notebooks.iter().any(|x| x == id) {
                self.res.conflict_notebooks.push(id.to_string());
            }
        }
    }

    /// Three-way merge of a list file, over the text stored from the last sync. There is none
    /// when the state is older than those texts, or the Drive file is not the one synced then:
    /// every line of both sides is then kept, Drive's winning a key.
    fn merge_list(&self, rel: &str, remote_id: &str, local: &str, remote: &str) -> String {
        let base = self
            .state
            .files
            .get(rel)
            .filter(|b| b.drive_id.is_empty() || b.drive_id == remote_id)
            .and_then(|b| load_base_text(self.o.state_dir, rel, &b.md5))
            .unwrap_or_default();
        for key in line_clashes(&base, local, remote) {
            qlog_str(&format!(
                "gsync: {rel}: {key} changed on both sides; keeping Drive's"
            ));
        }
        merge_lines(&base, local, remote)
    }

    fn write_atomic_gated(
        &self,
        rel: &str,
        abs: &Path,
        bytes: &[u8],
        expected: &ExpectedLocal,
        ctx_msg: &str,
    ) -> Result<ExpectedLocal, SyncErr> {
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?;
        }
        let tmp = unique_tmp_near(abs, "gsync");
        {
            let mut f = File::create(&tmp.0)
                .map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?;
            f.write_all(bytes)
                .and_then(|()| f.sync_all())
                .map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?;
        }
        let nb_opt = notebook_id_of(rel);
        let mut changed = false;
        let mut written_snap = ExpectedLocal::Stale;
        // Root files have no notebook gate, but are re-checked all the same.
        let mut do_rename = || -> io::Result<()> {
            if !local_matches_expected(abs, expected)? {
                changed = true;
                return Ok(());
            }
            fs::rename(&tmp.0, abs)?;
            if let Some(parent) = abs.parent() {
                if let Ok(dir) = File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
            if let Ok(meta) = fs::symlink_metadata(abs) {
                if let Ok(mtime) = meta.modified() {
                    let size = bytes.len() as u64;
                    let md5 = (size <= LOCAL_CHECK_MD5_LIMIT).then(|| md5_of(bytes));
                    written_snap = ExpectedLocal::Present(LocalFileSnap { size, mtime, md5 });
                }
            }
            Ok(())
        };
        let committed = match (nb_opt, self.o.gate) {
            (Some(nb_id), Some(g)) => g
                .write(nb_id, &mut do_rename)
                .map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?,
            _ => {
                do_rename().map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?;
                true
            }
        };
        if !committed {
            return Err(SyncErr::Busy);
        }
        if changed {
            return Err(SyncErr::Changed);
        }
        Ok(written_snap)
    }

    fn commit_tmp_gated(
        &self,
        rel: &str,
        tmp: &Path,
        abs: &Path,
        expected: &ExpectedLocal,
    ) -> Result<(), SyncErr> {
        commit_tmp_gated_with(self.o.gate, rel, tmp, abs, expected)
    }

    fn download_gated(
        &mut self,
        rel: &str,
        drive_id: &str,
        abs: &Path,
        expected: &ExpectedLocal,
    ) -> Result<(), SyncErr> {
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| DriveError::Other(format!("mkdir for {rel}: {e}")))?;
        }
        let tmp = unique_tmp_near(abs, "gsync");
        self.drive.download(drive_id, &tmp.0)?;
        self.commit_tmp_gated(rel, &tmp.0, abs, expected)
    }

    fn write_non_page_conflict_gated(
        &self,
        rel: &str,
        abs: &Path,
        local_bytes: &[u8],
        expected_source: Option<&ExpectedLocal>,
        ctx_msg: &str,
    ) -> Result<(), SyncErr> {
        match write_non_page_conflict_copy_gated(
            rel,
            abs,
            local_bytes,
            expected_source,
            self.o.device,
            self.o.today,
            self.o.gate,
        )
        .map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?
        {
            GateCommit::Committed => Ok(()),
            GateCommit::Busy => Err(SyncErr::Busy),
            GateCommit::Changed => Err(SyncErr::Changed),
        }
    }

    fn trash_local_file_checked(
        &self,
        rel: &str,
        expected: &ExpectedLocal,
        ctx_msg: &str,
    ) -> Result<(), SyncErr> {
        match trash_local_file_gated(self.o.root, rel, self.o.today, expected, self.o.gate)
            .map_err(|e| DriveError::Other(format!("{ctx_msg}: {e}")))?
        {
            GateCommit::Committed => Ok(()),
            GateCommit::Busy => Err(SyncErr::Busy),
            GateCommit::Changed => Err(SyncErr::Changed),
        }
    }
    fn download_to_vec(&mut self, id: &str) -> Result<Vec<u8>, DriveError> {
        let tmp = unique_state_tmp(self.o.state_dir, "dl")
            .map_err(|e| DriveError::Other(format!("temp file: {e}")))?;
        self.drive.download(id, &tmp.0)?;
        fs::read(&tmp.0).map_err(|e| DriveError::Other(format!("read downloaded temp: {e}")))
    }

    /// Downloads remote `notebook.ini` into memory without mutating `self.remote` (so callers
    /// inspecting it for page-id allocation never refresh expected remote md5).
    fn peek_remote_notebook_ini(&mut self, ini_rel: &str) -> Result<Option<String>, DriveError> {
        let Some(rf) = self.remote.get(ini_rel).cloned() else {
            return Ok(None);
        };
        if rf.size > NOTEBOOK_INI_MAX {
            return Ok(None);
        }
        let r_bytes = self.download_to_vec(&rf.id)?;
        if r_bytes.len() as u64 > NOTEBOOK_INI_MAX || r_bytes.contains(&0) {
            return Ok(None);
        }
        Ok(String::from_utf8(r_bytes).ok())
    }

    /// Computes a clash-resistant minimum conflict-copy page id using local `next_page_id`,
    /// remote `next_page_id`, local notebook page files, state, and every pid present in the
    /// current Drive listing for `nb_id`. Never modifies `self.remote` or any expected md5.
    fn conflict_page_id_floor(
        &mut self,
        nb_id: &str,
        cached_remote_ini: Option<&str>,
    ) -> Result<u32, DriveError> {
        let ini_rel = format!("notebooks/{nb_id}/notebook.ini");
        let local_ini = fs::read_to_string(self.o.root.join(&ini_rel)).ok();
        let fetched_remote_ini = if cached_remote_ini.is_some() {
            None
        } else {
            self.peek_remote_notebook_ini(&ini_rel)?
        };
        let remote_ini = cached_remote_ini.or(fetched_remote_ini.as_deref());
        let mut max_used = max_page_id_in_notebook(
            nb_id,
            local_ini.as_deref(),
            remote_ini,
            &BTreeMap::new(),
            self.remote,
            self.state,
        );
        max_used = max_used.max(local_notebook_max_page_id(self.o.root, nb_id));
        Ok(max_used.saturating_add(1).max(1))
    }

    /// Uploads in-memory `bytes` to `rel` on Drive (used when resolving Drive duplicates before
    /// local sync runs), checking parent/trashed and expected content md5 before updating an
    /// existing file id, and re-checking parent/trashed and md5 after upload as `upload_verified`
    /// does.
    fn upload_bytes_to_drive_target(
        &mut self,
        rel: &str,
        bytes: &[u8],
        existing_id: Option<&str>,
        expected_remote_md5: Option<&str>,
    ) -> Result<TargetUpload, DriveError> {
        let tmp = unique_state_tmp(self.o.state_dir, "dupm")
            .map_err(|e| DriveError::Other(format!("temp file for {rel}: {e}")))?;
        write_file_atomic(&tmp.0, bytes)
            .map_err(|e| DriveError::Other(format!("write temp for {rel}: {e}")))?;
        let sent_md5 = md5_of(bytes);
        let mut target_id = existing_id.map(str::to_string);
        let mut move_round: u32 = 0;

        loop {
            if let Some(ref ex_id) = target_id {
                let expected_parent = self.drive.listed_parent(rel).map(str::to_string);
                match self.drive.stat_meta(ex_id) {
                    Ok(pre) => {
                        let parent_ok = expected_parent
                            .as_deref()
                            .is_none_or(|exp| pre.parents.iter().any(|p| p == exp));
                        if pre.trashed || !parent_ok {
                            qlog_str(&format!(
                                "gsync: remote moved or trashed before target upload on {rel}; uploading as new file"
                            ));
                            self.drive.forget_file(rel);
                            target_id = None;
                        } else {
                            let matches_expected = expected_remote_md5
                                .is_some_and(|exp| pre.file.md5.eq_ignore_ascii_case(exp));
                            if !matches_expected {
                                qlog_str(&format!(
                                    "gsync: remote changed before target upload on {rel}; skipping overwrite"
                                ));
                                return Ok(TargetUpload::RemoteChanged(pre.file));
                            }
                        }
                    }
                    Err(DriveError::Http(404, _)) => {
                        qlog_str(&format!(
                            "gsync: remote deleted before target upload on {rel}; uploading as new file"
                        ));
                        self.drive.forget_file(rel);
                        target_id = None;
                    }
                    Err(e) => return Err(e),
                }
            }

            let rf = self.drive.upload(rel, &tmp.0, target_id.as_deref())?;
            let expected_parent = self.drive.listed_parent(rel).map(str::to_string);
            let st_meta = match self.drive.stat_meta(&rf.id) {
                Ok(meta) => meta,
                Err(DriveError::Http(404, _)) => {
                    self.drive.forget_file(rel);
                    if move_round < MAX_RACE_ROUNDS {
                        move_round += 1;
                        target_id = None;
                        continue;
                    }
                    return Err(DriveError::Http(
                        404,
                        format!("remote vanished after upload on {rel}"),
                    ));
                }
                Err(e) => return Err(e),
            };
            let parent_ok = expected_parent
                .as_deref()
                .is_none_or(|exp| st_meta.parents.iter().any(|p| p == exp));
            if st_meta.trashed || !parent_ok {
                self.drive.forget_file(rel);
                if move_round < MAX_RACE_ROUNDS {
                    qlog_str(&format!(
                        "gsync: remote moved or trashed right after target upload on {rel} (round {move_round}); re-uploading as new file"
                    ));
                    move_round += 1;
                    target_id = None;
                    continue;
                }
                qlog_str(&format!(
                    "gsync: remote moved or trashed right after target upload on {rel} after {MAX_RACE_ROUNDS} retries"
                ));
                return Err(DriveError::Other(format!(
                    "remote moved or trashed after upload on {rel} after {MAX_RACE_ROUNDS} retries"
                )));
            }
            let st = st_meta.file;
            if rf.md5.eq_ignore_ascii_case(&sent_md5) && st.md5.eq_ignore_ascii_case(&sent_md5) {
                self.remote.insert(rel.to_string(), st.clone());
                return Ok(TargetUpload::Uploaded);
            }
            qlog_str(&format!(
                "gsync: racing upload detected after target upload on {rel}"
            ));
            return Ok(TargetUpload::RemoteChanged(st));
        }
    }

    fn create_duplicate_page_conflict_copy(
        &mut self,
        nb_id: &str,
        orig_pid: u32,
        dup_bytes: &[u8],
    ) -> Result<u32, SyncErr> {
        let new_pid = self.conflict_page_id_floor(nb_id, None)?;
        let new_rel = format!("notebooks/{nb_id}/p{new_pid}.qpg");
        match self.upload_bytes_to_drive_target(&new_rel, dup_bytes, None, None)? {
            TargetUpload::Uploaded => {}
            TargetUpload::RemoteChanged(_) => {
                return Err(DriveError::Other(format!(
                    "racing upload on new duplicate conflict copy {new_rel}"
                ))
                .into());
            }
        }

        // Register conflict copy in notebook.ini (Drive copy if present, else local fallback)
        // using change-detection (download + merge again on concurrent remote updates).
        let ini_rel = format!("notebooks/{nb_id}/notebook.ini");
        if let Some(ini_rf) = self.remote.get(&ini_rel).cloned() {
            let mut cur_id = ini_rf.id;
            let mut round: u32 = 0;
            loop {
                let r_bytes = self.download_to_vec(&cur_id)?;
                let r_md5 = md5_of(&r_bytes);
                if r_bytes.len() as u64 > NOTEBOOK_INI_MAX || r_bytes.contains(&0) {
                    qlog_str(&format!(
                        "gsync: cannot read remote notebook.ini for duplicate conflict copy in {nb_id}: invalid or > 1 MiB"
                    ));
                    break;
                }
                let Ok(r_ini) = String::from_utf8(r_bytes) else {
                    qlog_str(&format!(
                        "gsync: cannot read remote notebook.ini for duplicate conflict copy in {nb_id}: invalid UTF-8"
                    ));
                    break;
                };
                let updated_ini = insert_page_in_notebook_ini(&r_ini, orig_pid, new_pid);
                if updated_ini.len() as u64 > NOTEBOOK_INI_MAX {
                    break;
                }
                if md5_of(updated_ini.as_bytes()).eq_ignore_ascii_case(&r_md5) {
                    if let Some(entry) = self.remote.get_mut(&ini_rel) {
                        entry.id = cur_id;
                        entry.md5 = r_md5;
                    }
                    break;
                }
                match self.upload_bytes_to_drive_target(
                    &ini_rel,
                    updated_ini.as_bytes(),
                    Some(&cur_id),
                    Some(&r_md5),
                )? {
                    TargetUpload::Uploaded => break,
                    TargetUpload::RemoteChanged(st) => {
                        if round >= MAX_RACE_ROUNDS {
                            return Err(DriveError::Other(format!(
                                "remote notebook.ini kept changing while registering duplicate conflict copy p{new_pid} in {nb_id}"
                            ))
                            .into());
                        }
                        round += 1;
                        cur_id = st.id;
                    }
                }
            }
        } else {
            let ini_abs = self.o.root.join(&ini_rel);
            if ini_abs.exists() {
                if let Ok((l_ini, ini_snap)) = read_notebook_ini_checked_with_snap(&ini_abs) {
                    let updated_ini = insert_page_in_notebook_ini(&l_ini, orig_pid, new_pid);
                    self.write_atomic_gated(
                        &ini_rel,
                        &ini_abs,
                        updated_ini.as_bytes(),
                        &ini_snap,
                        "write conflict notebook.ini",
                    )?;
                }
            }
        }

        // Register conflict copy section in nav.ini on Drive with change-detection retry.
        let nav_rel = format!("notebooks/{nb_id}/nav.ini");
        let title = format_conflict_nav_title(self.o.device);
        let expected_line = format!("name.{new_pid}={title}");
        let mut cur_nav_id = self.remote.get(&nav_rel).map(|rf| rf.id.clone());
        let mut nav_round: u32 = 0;
        loop {
            let (base_text, expected_md5) = if let Some(ref id) = cur_nav_id {
                let nav_bytes = self.download_to_vec(id)?;
                let md5 = md5_of(&nav_bytes);
                let Ok(nav_text) = String::from_utf8(nav_bytes) else {
                    break;
                };
                (nav_text, Some(md5))
            } else {
                (String::new(), None)
            };
            let updated_nav = if base_text
                .lines()
                .any(|l| l.trim_end_matches('\r') == expected_line)
            {
                base_text.clone()
            } else {
                append_nav_section(&base_text, new_pid, &title)
            };
            if expected_md5
                .as_deref()
                .is_some_and(|exp| md5_of(updated_nav.as_bytes()).eq_ignore_ascii_case(exp))
            {
                if let (Some(id), Some(exp)) = (cur_nav_id, expected_md5) {
                    if let Some(entry) = self.remote.get_mut(&nav_rel) {
                        entry.id = id;
                        entry.md5 = exp;
                    }
                }
                break;
            }
            match self.upload_bytes_to_drive_target(
                &nav_rel,
                updated_nav.as_bytes(),
                cur_nav_id.as_deref(),
                expected_md5.as_deref(),
            )? {
                TargetUpload::Uploaded => break,
                TargetUpload::RemoteChanged(st) => {
                    if nav_round >= MAX_RACE_ROUNDS {
                        return Err(DriveError::Other(format!(
                            "remote nav.ini kept changing while registering duplicate conflict copy p{new_pid} in {nb_id}"
                        ))
                        .into());
                    }
                    nav_round += 1;
                    cur_nav_id = Some(st.id);
                }
            }
        }

        Ok(new_pid)
    }

    /// Merges or preserves every non-chosen duplicate Drive file before moving it to Drive trash.
    /// A notebook whose duplicate cannot be resolved is recorded as failed and left alone; the
    /// error of a root file is returned, to be reported once the run is over.
    fn resolve_drive_duplicates(
        &mut self,
        mut duplicates: Vec<(String, String)>,
    ) -> Result<Option<DriveError>, DriveError> {
        duplicates.sort_by_key(|(rel, _)| {
            if rel.ends_with("/notebook.ini") {
                0u8
            } else if is_list_file(rel) {
                1u8
            } else if page_id_of(rel).is_some() {
                2u8
            } else {
                3u8
            }
        });

        let mut root_error = None;
        for (rel, dup_id) in duplicates {
            if rel != SYNC_INI_REL {
                let Some(cat) = category_of(&rel) else {
                    continue;
                };
                let policy = self.o.scope.policy(cat);
                if !policy.is_enabled() {
                    continue;
                }
                if !policy.send {
                    self.state_diverged_from_remote = true;
                    continue;
                }
            }
            let dup_nb = notebook_id_of(&rel);
            if let Some(only_id) = self.o.only {
                if dup_nb != Some(only_id) {
                    self.state_diverged_from_remote = true;
                    continue;
                }
            }
            if let Some(nb) = dup_nb {
                if self.is_nb_busy(nb) || has_failed(self.res, nb) {
                    self.state_diverged_from_remote = true;
                    continue;
                }
            }
            if is_zotero_file(&rel) && self.o.device != "kindle" {
                self.state_diverged_from_remote = true;
                continue;
            }
            match self.resolve_duplicate(&rel, &dup_id) {
                Ok(true) => {}
                Ok(false) => {
                    self.state_diverged_from_remote = true;
                }
                Err(e) if is_global(&e) => return Err(e),
                Err(e) => {
                    self.state_diverged_from_remote = true;
                    match dup_nb {
                        Some(nb) => record_failed(self.res, nb, &e),
                        None => {
                            qlog_str(&format!("gsync: duplicate {rel} failed: {e}"));
                            root_error.get_or_insert(e);
                        }
                    }
                }
            }
        }

        Ok(root_error)
    }

    /// Returns `Ok(true)` if `dup_id` was trashed (or already gone), or `Ok(false)` if it was left
    /// in place on Drive to be retried on a future full listing.
    fn resolve_duplicate(&mut self, rel: &str, dup_id: &str) -> Result<bool, DriveError> {
        let effective_big_ok = self.o.big_files_ok || self.o.only.is_some();
        let Some(chosen_rf) = self.remote.get(rel).cloned() else {
            self.drive.move_to_trash(rel, dup_id, self.o.today)?;
            return Ok(true);
        };
        if rel == SYNC_INI_REL {
            self.drive.move_to_trash(rel, dup_id, self.o.today)?;
            return Ok(true);
        }
        if self.defer_slow(rel) {
            return Ok(false);
        }

        if !effective_big_ok {
            let dup_rf = match self.drive.stat(dup_id) {
                Ok(rf) => rf,
                Err(DriveError::Http(404, _)) => return Ok(true),
                Err(e) => return Err(e),
            };
            let needs_chosen_dl = page_id_of(rel).is_some()
                || rel.ends_with("/notebook.ini")
                || is_list_file(rel)
                || chosen_rf.md5.is_empty();
            if dup_rf.size > BIG_FILE_LIMIT
                || (needs_chosen_dl && chosen_rf.size > BIG_FILE_LIMIT)
            {
                qlog_str(&format!(
                    "gsync: deferring big duplicate {dup_id} for {rel} (dup={}B, chosen={}B)",
                    dup_rf.size, chosen_rf.size
                ));
                self.record_deferred(rel);
                return Ok(false);
            }
        }

        let dup_bytes = self.download_to_vec(dup_id)?;

        if let Some((nb_id, orig_pid)) = page_id_of(rel) {
            let chosen_bytes = self.download_to_vec(&chosen_rf.id)?;
            if dup_bytes != chosen_bytes {
                let merged = match page_base(&chosen_bytes) {
                    Some(mut empty_base) => {
                        empty_base.strokes.clear();
                        merge_page(&empty_base, &dup_bytes, &chosen_bytes)
                    }
                    None => PageMerge::Conflict,
                };
                match merged {
                    PageMerge::Merged(m_bytes) => {
                        if m_bytes != chosen_bytes {
                            let chosen_md5 = md5_of(&chosen_bytes);
                            match self.upload_bytes_to_drive_target(
                                &rel,
                                &m_bytes,
                                Some(&chosen_rf.id),
                                Some(&chosen_md5),
                            )? {
                                TargetUpload::Uploaded => {
                                    self.res.merged += 1;
                                }
                                TargetUpload::RemoteChanged(st) => {
                                    qlog_str(&format!(
                                        "gsync: skipping duplicate {dup_id} for {rel} (target changed meanwhile)"
                                    ));
                                    self.remote.insert(rel.to_string(), st);
                                    return Ok(false);
                                }
                            }
                        }
                    }
                    PageMerge::Conflict => {
                        match self.create_duplicate_page_conflict_copy(
                            nb_id,
                            orig_pid,
                            &dup_bytes,
                        ) {
                            Ok(_) => self.record_conflict(Some(nb_id)),
                            Err(SyncErr::Busy) => return Ok(false),
                            Err(SyncErr::Changed) => {
                                self.res.skipped_changed += 1;
                                return Ok(false);
                            }
                            Err(SyncErr::Drive(e)) => return Err(e),
                        }
                    }
                }
            }
            self.drive.move_to_trash(rel, dup_id, self.o.today)?;
            return Ok(true);
        }

        if rel.ends_with("/notebook.ini") {
            let chosen_bytes = self.download_to_vec(&chosen_rf.id)?;
            if dup_bytes != chosen_bytes {
                let merged_ok = if chosen_bytes.len() as u64 <= NOTEBOOK_INI_MAX
                    && dup_bytes.len() as u64 <= NOTEBOOK_INI_MAX
                {
                    match (
                        std::str::from_utf8(&chosen_bytes),
                        std::str::from_utf8(&dup_bytes),
                    ) {
                        (Ok(ct), Ok(dt)) => match merge_notebook_ini("", dt, ct) {
                            Ok(im) if im.text.len() as u64 <= NOTEBOOK_INI_MAX => {
                                for line in &im.log {
                                    qlog_str(&format!("gsync: {line}"));
                                }
                                Some(im.text.into_bytes())
                            }
                            _ => None,
                        },
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(m_bytes) = merged_ok {
                    if m_bytes != chosen_bytes {
                        let chosen_md5 = md5_of(&chosen_bytes);
                        match self.upload_bytes_to_drive_target(
                            &rel,
                            &m_bytes,
                            Some(&chosen_rf.id),
                            Some(&chosen_md5),
                        )? {
                            TargetUpload::Uploaded => {
                                self.res.merged += 1;
                            }
                            TargetUpload::RemoteChanged(st) => {
                                qlog_str(&format!(
                                    "gsync: skipping duplicate {dup_id} for {rel} (target changed meanwhile)"
                                ));
                                self.remote.insert(rel.to_string(), st);
                                return Ok(false);
                            }
                        }
                    }
                } else {
                    if category_of(rel).is_some_and(|c| !self.o.scope.policy(c).receive) {
                        return Ok(false);
                    }
                    match self.write_non_page_conflict_gated(
                        rel,
                        &self.o.root.join(rel),
                        &dup_bytes,
                        None,
                        &format!("write duplicate conflict {rel}"),
                    ) {
                        Ok(()) => self.record_conflict(notebook_id_of(rel)),
                        Err(SyncErr::Busy) => return Ok(false),
                        Err(SyncErr::Changed) => {
                            self.res.skipped_changed += 1;
                            return Ok(false);
                        }
                        Err(SyncErr::Drive(e)) => return Err(e),
                    }
                }
            }
            self.drive.move_to_trash(rel, dup_id, self.o.today)?;
            return Ok(true);
        }

        if is_list_file(rel) {
            let chosen_bytes = self.download_to_vec(&chosen_rf.id)?;
            if dup_bytes != chosen_bytes {
                if let (Ok(ct), Ok(dt)) = (
                    std::str::from_utf8(&chosen_bytes),
                    std::str::from_utf8(&dup_bytes),
                ) {
                    let merged = merge_lines("", dt, ct);
                    if merged.as_bytes() != chosen_bytes.as_slice() {
                        let chosen_md5 = md5_of(&chosen_bytes);
                        match self.upload_bytes_to_drive_target(
                            rel,
                            merged.as_bytes(),
                            Some(&chosen_rf.id),
                            Some(&chosen_md5),
                        )? {
                            TargetUpload::Uploaded => {
                                self.res.merged += 1;
                            }
                            TargetUpload::RemoteChanged(st) => {
                                qlog_str(&format!(
                                    "gsync: skipping duplicate {dup_id} for {rel} (target changed meanwhile)"
                                ));
                                self.remote.insert(rel.to_string(), st);
                                return Ok(false);
                            }
                        }
                    }
                } else {
                    if category_of(rel).is_some_and(|c| !self.o.scope.policy(c).receive) {
                        return Ok(false);
                    }
                    match self.write_non_page_conflict_gated(
                        rel,
                        &self.o.root.join(rel),
                        &dup_bytes,
                        None,
                        &format!("write duplicate conflict {rel}"),
                    ) {
                        Ok(()) => self.record_conflict(notebook_id_of(rel)),
                        Err(SyncErr::Busy) => return Ok(false),
                        Err(SyncErr::Changed) => {
                            self.res.skipped_changed += 1;
                            return Ok(false);
                        }
                        Err(SyncErr::Drive(e)) => return Err(e),
                    }
                }
            }
            self.drive.move_to_trash(rel, dup_id, self.o.today)?;
            return Ok(true);
        }

        // Other files: keep chosen on Drive, preserve differing duplicate locally before trashing.
        let identical = if !chosen_rf.md5.is_empty() {
            md5_of(&dup_bytes).eq_ignore_ascii_case(&chosen_rf.md5)
        } else {
            let chosen_bytes = self.download_to_vec(&chosen_rf.id)?;
            dup_bytes == chosen_bytes
        };
        if !identical {
            if category_of(rel).is_some_and(|c| !self.o.scope.policy(c).receive) {
                return Ok(false);
            }
            match self.write_non_page_conflict_gated(
                rel,
                &self.o.root.join(rel),
                &dup_bytes,
                None,
                &format!("write duplicate conflict {rel}"),
            ) {
                Ok(()) => self.record_conflict(notebook_id_of(rel)),
                Err(SyncErr::Busy) => return Ok(false),
                Err(SyncErr::Changed) => {
                    self.res.skipped_changed += 1;
                    return Ok(false);
                }
                Err(SyncErr::Drive(e)) => return Err(e),
            }
        }
        self.drive.move_to_trash(rel, dup_id, self.o.today)?;

        Ok(true)
    }

    /// Stages a page conflict copy during the content phase: writes the local version as a new
    /// page `p<new_pid>.qpg` through the write gate right away, and defers `notebook.ini`/`nav.ini`
    /// registration and `p<orig_pid>.qpg` overwrite until after all page/content files commit.
    #[allow(clippy::too_many_arguments)]
    fn stage_page_conflict_copy(
        &mut self,
        nb_id: &str,
        orig_pid: u32,
        orig_expected: ExpectedLocal,
        local_bytes: &[u8],
        remote_bytes: &[u8],
        remote_rf: &RemoteFile,
        next_conflict_pid: &mut u32,
        cached_remote_ini: Option<&str>,
        deferred_conflicts: &mut Vec<DeferredConflict>,
    ) -> Result<u32, SyncErr> {
        let floor = self.conflict_page_id_floor(nb_id, cached_remote_ini)?;
        let new_pid = (*next_conflict_pid).max(floor);
        *next_conflict_pid = new_pid.saturating_add(1);

        let new_rel = format!("notebooks/{nb_id}/p{new_pid}.qpg");
        let new_abs = self.o.root.join(&new_rel);

        // 1. Write local version as new page first (never lose local ink on crash/interrupt).
        self.write_atomic_gated(
            &new_rel,
            &new_abs,
            local_bytes,
            &ExpectedLocal::Absent,
            &format!("write conflict page {new_rel}"),
        )?;

        deferred_conflicts.push(DeferredConflict {
            orig_pid,
            new_pid,
            orig_expected,
            local_bytes: local_bytes.to_vec(),
            remote_bytes: remote_bytes.to_vec(),
            remote_rf: remote_rf.clone(),
        });

        Ok(new_pid)
    }
    /// Uploads `abs` to `rel` with pre-upload and post-upload `stat_meta` verification.
    /// Before updating any existing Drive file (`existing.is_some()`), `stat_meta`s it and checks:
    /// 1. Parent folder matches the parent seen during `list_tree` and `trashed == false` (if the
    ///    file moved, was trashed, or returned 404, treat it as remote-deleted-after-listing: do
    ///    NOT update that id; forget it and upload our content as a new file at `rel`).
    /// 2. `md5` matches `expected_remote_md5`; if remote changed after listing (or races after our
    ///    upload), downloads + re-merges up to `MAX_RACE_ROUNDS` (2) times, else falls back to a
    ///    conflict copy.
    ///
    /// Note (design limit): Google Drive has no conditional media upload (`If-Match`), so a narrow
    /// race window remains between the pre-upload `stat` check and the upload request itself; the
    /// post-upload `stat` + re-merge loop mitigates but cannot eliminate that window.
    #[allow(clippy::too_many_arguments)]
    fn upload_verified(
        &mut self,
        rel: &str,
        abs: &Path,
        existing: Option<&str>,
        expected_remote_md5: Option<&str>,
        base_page: Option<&PageBase>,
        nb_id_for_ini: Option<&str>,
        local_files_for_ini: Option<&BTreeMap<String, FileSig>>,
        newly_created_pages: Option<&BTreeSet<u32>>,
        next_conflict_pid: Option<&mut u32>,
        cached_remote_ini: Option<&str>,
        mut deferred_conflicts: Option<&mut Vec<DeferredConflict>>,
    ) -> Result<UploadOutcome, SyncErr> {
        let (mut our_bytes, mut cur_local_snap) = read_local_with_snap(abs)
            .map_err(|e| DriveError::Other(format!("read {rel} for upload: {e}")))?;
        let mut sent_md5 = md5_of(&our_bytes);
        let mut cur_existing = existing.map(str::to_string);
        let mut cur_expected_md5 = expected_remote_md5.map(str::to_string);
        let mut next_pid_opt = next_conflict_pid;
        let mut did_remerge = false;
        let mut race_round: u32 = 0;

        loop {
            let mut pre_race_st: Option<RemoteFile> = None;
            if let Some(ref ex_id) = cur_existing {
                let expected_parent = self.drive.listed_parent(rel).map(str::to_string);
                match self.drive.stat_meta(ex_id) {
                    Ok(pre) => {
                        let parent_ok = expected_parent
                            .as_deref()
                            .is_none_or(|exp| pre.parents.iter().any(|p| p == exp));
                        if pre.trashed || !parent_ok {
                            qlog_str(&format!(
                                "gsync: remote moved or trashed before upload on {rel} (round {race_round}); uploading as new file"
                            ));
                            self.drive.forget_file(rel);
                            cur_existing = None;
                        } else {
                            let matches_expected = cur_expected_md5
                                .as_deref()
                                .is_some_and(|exp| pre.file.md5.eq_ignore_ascii_case(exp));
                            if !matches_expected {
                                qlog_str(&format!(
                                    "gsync: remote changed before upload on {rel} (round {race_round})"
                                ));
                                pre_race_st = Some(pre.file);
                            }
                        }
                    }
                    Err(DriveError::Http(404, _)) => {
                        qlog_str(&format!(
                            "gsync: remote deleted before upload on {rel} (round {race_round}); uploading as new file"
                        ));
                        self.drive.forget_file(rel);
                        cur_existing = None;
                    }
                    Err(e) => return Err(e.into()),
                }
            }

            let st = if let Some(pre) = pre_race_st {
                pre
            } else {
                let rf = self
                    .drive
                    .upload(rel, abs, cur_existing.as_deref())?;
                let expected_parent = self.drive.listed_parent(rel).map(str::to_string);
                let st_meta = match self.drive.stat_meta(&rf.id) {
                    Ok(meta) => meta,
                    Err(DriveError::Http(404, _)) => {
                        self.drive.forget_file(rel);
                        if race_round < MAX_RACE_ROUNDS {
                            race_round += 1;
                            cur_existing = None;
                            cur_expected_md5 = None;
                            continue;
                        }
                        return Err(DriveError::Http(
                            404,
                            format!("remote vanished after upload on {rel} after {MAX_RACE_ROUNDS} retries"),
                        )
                        .into());
                    }
                    Err(e) => return Err(e.into()),
                };
                let parent_ok = expected_parent
                    .as_deref()
                    .is_none_or(|exp| st_meta.parents.iter().any(|p| p == exp));
                if st_meta.trashed || !parent_ok {
                    self.drive.forget_file(rel);
                    if race_round < MAX_RACE_ROUNDS {
                        qlog_str(&format!(
                            "gsync: remote moved or trashed right after upload on {rel} (round {race_round}); re-uploading as new file"
                        ));
                        race_round += 1;
                        cur_existing = None;
                        cur_expected_md5 = None;
                        continue;
                    }
                    qlog_str(&format!(
                        "gsync: remote moved or trashed right after upload on {rel} after {MAX_RACE_ROUNDS} retries; failing file so next run retries"
                    ));
                    return Err(DriveError::Other(format!(
                        "remote moved or trashed after upload on {rel} after {MAX_RACE_ROUNDS} retries"
                    ))
                    .into());
                }
                let st = st_meta.file;

                if rf.md5.eq_ignore_ascii_case(&sent_md5) && st.md5.eq_ignore_ascii_case(&sent_md5)
                {
                    self.remote.insert(rel.to_string(), st.clone());
                    return Ok(if !did_remerge {
                        UploadOutcome::Clean(st)
                    } else {
                        UploadOutcome::Remerged(st)
                    });
                }

                qlog_str(&format!(
                    "gsync: racing upload detected on {rel} (round {race_round})"
                ));
                st
            };

            // SendOnly categories never modify local files on a race: retry uploading local bytes.
            let receive_ok = category_of(rel).is_none_or(|c| self.o.scope.policy(c).receive);
            if !receive_ok {
                if race_round >= MAX_RACE_ROUNDS {
                    return Err(DriveError::Other(format!(
                        "remote kept changing during send-only upload on {rel}"
                    ))
                    .into());
                }
                race_round += 1;
                cur_existing = Some(st.id.clone());
                cur_expected_md5 = Some(st.md5.clone());
                continue;
            }

            let r_bytes = self.download_to_vec(&st.id)?;
            let r_md5 = md5_of(&r_bytes);
            let mut st_actual = st;
            st_actual.md5 = r_md5.clone();
            cur_expected_md5 = Some(r_md5.clone());
            cur_existing = Some(st_actual.id.clone());

            if sent_md5.eq_ignore_ascii_case(&r_md5) {
                self.remote.insert(rel.to_string(), st_actual.clone());
                return Ok(UploadOutcome::Remerged(st_actual));
            }

            if race_round >= MAX_RACE_ROUNDS {
                if is_zotero_file(rel) && self.o.device == "kindle" {
                    self.write_atomic_gated(
                        rel,
                        abs,
                        &our_bytes,
                        &cur_local_snap,
                        &format!("write kindle zotero {rel}"),
                    )?;
                    let rf = self.drive.upload(rel, abs, cur_existing.as_deref())?;
                    self.remote.insert(rel.to_string(), rf.clone());
                    return Ok(UploadOutcome::Clean(rf));
                }
                return self.finish_race_conflict(
                    rel,
                    abs,
                    &cur_local_snap,
                    &our_bytes,
                    &r_bytes,
                    &st_actual,
                    next_pid_opt.as_deref_mut(),
                    cached_remote_ini,
                    deferred_conflicts.as_deref_mut(),
                );
            }

            race_round += 1;
            did_remerge = true;

            match self.remerge_race_bytes(
                rel,
                abs,
                &mut cur_local_snap,
                &our_bytes,
                &r_bytes,
                &st_actual,
                base_page,
                nb_id_for_ini,
                local_files_for_ini,
                newly_created_pages,
                next_pid_opt.as_deref_mut(),
                cached_remote_ini,
                deferred_conflicts.as_deref_mut(),
            )? {
                RaceMergeStep::Retry(new_bytes) => {
                    our_bytes = new_bytes;
                    sent_md5 = md5_of(&our_bytes);
                }
                RaceMergeStep::Done(outcome) => return Ok(outcome),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn remerge_race_bytes(
        &mut self,
        rel: &str,
        abs: &Path,
        cur_local_snap: &mut ExpectedLocal,
        our_bytes: &[u8],
        r_bytes: &[u8],
        st: &RemoteFile,
        base_page: Option<&PageBase>,
        nb_id_for_ini: Option<&str>,
        local_files_for_ini: Option<&BTreeMap<String, FileSig>>,
        newly_created_pages: Option<&BTreeSet<u32>>,
        next_conflict_pid: Option<&mut u32>,
        cached_remote_ini: Option<&str>,
        deferred_conflicts: Option<&mut Vec<DeferredConflict>>,
    ) -> Result<RaceMergeStep, SyncErr> {
        if let Some((nb_id, orig_pid)) = page_id_of(rel) {
            let merged = base_page
                .map(|bp| merge_page(bp, our_bytes, r_bytes))
                .unwrap_or(PageMerge::Conflict);
            return match merged {
                PageMerge::Merged(m_bytes) => {
                    *cur_local_snap = self.write_atomic_gated(
                        rel,
                        abs,
                        &m_bytes,
                        cur_local_snap,
                        &format!("write remerged {rel}"),
                    )?;
                    if md5_of(&m_bytes).eq_ignore_ascii_case(&st.md5) {
                        self.remote.insert(rel.to_string(), st.clone());
                        Ok(RaceMergeStep::Done(UploadOutcome::Remerged(st.clone())))
                    } else {
                        Ok(RaceMergeStep::Retry(m_bytes))
                    }
                }
                PageMerge::Conflict => {
                    let np = next_conflict_pid.ok_or_else(|| {
                        DriveError::Other(format!("missing page allocator for {nb_id}"))
                    })?;
                    let dc = deferred_conflicts.ok_or_else(|| {
                        DriveError::Other(format!("missing conflict queue for {nb_id}"))
                    })?;
                    let new_pid = self.stage_page_conflict_copy(
                        nb_id,
                        orig_pid,
                        cur_local_snap.clone(),
                        our_bytes,
                        r_bytes,
                        st,
                        np,
                        cached_remote_ini,
                        dc,
                    )?;
                    Ok(RaceMergeStep::Done(UploadOutcome::ConflictCopy(new_pid)))
                }
            };
        }

        if rel.ends_with("/notebook.ini") {
            let (Some(nb_id), Some(lf)) = (nb_id_for_ini, local_files_for_ini) else {
                return self
                    .finish_race_conflict(
                        rel,
                        abs,
                        cur_local_snap,
                        our_bytes,
                        r_bytes,
                        st,
                        next_conflict_pid,
                        cached_remote_ini,
                        deferred_conflicts,
                    )
                    .map(RaceMergeStep::Done);
            };
            if r_bytes.len() as u64 > NOTEBOOK_INI_MAX {
                return self
                    .finish_race_conflict(
                        rel,
                        abs,
                        cur_local_snap,
                        our_bytes,
                        r_bytes,
                        st,
                        next_conflict_pid,
                        cached_remote_ini,
                        deferred_conflicts,
                    )
                    .map(RaceMergeStep::Done);
            }
            let (Ok(our_text), Ok(r_text)) =
                (std::str::from_utf8(our_bytes), std::str::from_utf8(r_bytes))
            else {
                return self
                    .finish_race_conflict(
                        rel,
                        abs,
                        cur_local_snap,
                        our_bytes,
                        r_bytes,
                        st,
                        next_conflict_pid,
                        cached_remote_ini,
                        deferred_conflicts,
                    )
                    .map(RaceMergeStep::Done);
            };
            let empty_set = BTreeSet::new();
            let base_ini = reconstruct_base_notebook_ini(
                nb_id,
                our_text,
                r_text,
                lf,
                self.remote,
                self.state,
                newly_created_pages.unwrap_or(&empty_set),
            );
            return match merge_notebook_ini(&base_ini, our_text, r_text) {
                Ok(im) if im.text.len() as u64 <= NOTEBOOK_INI_MAX => {
                    for line in &im.log {
                        qlog_str(&format!("gsync: {line}"));
                    }
                    *cur_local_snap = self.write_atomic_gated(
                        rel,
                        abs,
                        im.text.as_bytes(),
                        cur_local_snap,
                        &format!("write remerged {rel}"),
                    )?;
                    let m_bytes = im.text.into_bytes();
                    if md5_of(&m_bytes).eq_ignore_ascii_case(&st.md5) {
                        self.remote.insert(rel.to_string(), st.clone());
                        Ok(RaceMergeStep::Done(UploadOutcome::Remerged(st.clone())))
                    } else {
                        Ok(RaceMergeStep::Retry(m_bytes))
                    }
                }
                _ => self
                    .finish_race_conflict(
                        rel,
                        abs,
                        cur_local_snap,
                        our_bytes,
                        r_bytes,
                        st,
                        next_conflict_pid,
                        cached_remote_ini,
                        deferred_conflicts,
                    )
                    .map(RaceMergeStep::Done),
            };
        }

        if is_list_file(rel) {
            let (Ok(our_text), Ok(r_text)) =
                (std::str::from_utf8(our_bytes), std::str::from_utf8(r_bytes))
            else {
                return self
                    .finish_race_conflict(
                        rel,
                        abs,
                        cur_local_snap,
                        our_bytes,
                        r_bytes,
                        st,
                        next_conflict_pid,
                        cached_remote_ini,
                        deferred_conflicts,
                    )
                    .map(RaceMergeStep::Done);
            };
            let merged = self.merge_list(rel, &st.id, our_text, r_text);
            *cur_local_snap = self.write_atomic_gated(
                rel,
                abs,
                merged.as_bytes(),
                cur_local_snap,
                &format!("write remerged {rel}"),
            )?;
            let m_bytes = merged.into_bytes();
            if md5_of(&m_bytes).eq_ignore_ascii_case(&st.md5) {
                self.remote.insert(rel.to_string(), st.clone());
                return Ok(RaceMergeStep::Done(UploadOutcome::Remerged(st.clone())));
            }
            return Ok(RaceMergeStep::Retry(m_bytes));
        }

        if is_zotero_file(rel) && self.o.device == "kindle" {
            return Ok(RaceMergeStep::Retry(our_bytes.to_vec()));
        }

        self.finish_race_conflict(
            rel,
            abs,
            cur_local_snap,
            our_bytes,
            r_bytes,
            st,
            next_conflict_pid,
            cached_remote_ini,
            deferred_conflicts,
        )
        .map(RaceMergeStep::Done)
    }
    #[allow(clippy::too_many_arguments)]
    fn finish_race_conflict(
        &mut self,
        rel: &str,
        abs: &Path,
        cur_local_snap: &ExpectedLocal,
        our_bytes: &[u8],
        remote_bytes: &[u8],
        remote_rf: &RemoteFile,
        next_conflict_pid: Option<&mut u32>,
        cached_remote_ini: Option<&str>,
        deferred_conflicts: Option<&mut Vec<DeferredConflict>>,
    ) -> Result<UploadOutcome, SyncErr> {
        if let Some((nb_id, orig_pid)) = page_id_of(rel) {
            let np = next_conflict_pid.ok_or_else(|| {
                DriveError::Other(format!("missing page allocator for {nb_id}"))
            })?;
            let dc = deferred_conflicts.ok_or_else(|| {
                DriveError::Other(format!("missing conflict queue for {nb_id}"))
            })?;
            let new_pid = self.stage_page_conflict_copy(
                nb_id,
                orig_pid,
                cur_local_snap.clone(),
                our_bytes,
                remote_bytes,
                remote_rf,
                np,
                cached_remote_ini,
                dc,
            )?;
            return Ok(UploadOutcome::ConflictCopy(new_pid));
        }

        self.write_non_page_conflict_gated(
            rel,
            abs,
            our_bytes,
            Some(cur_local_snap),
            &format!("write conflict copy for {rel}"),
        )?;
        self.write_atomic_gated(
            rel,
            abs,
            remote_bytes,
            cur_local_snap,
            &format!("write remote {rel}"),
        )?;
        self.remote.insert(rel.to_string(), remote_rf.clone());
        Ok(UploadOutcome::NonPageConflict(remote_rf.clone()))
    }

    /// Reconciles `state.files` when `plan()` produced `Action::Noop` for a non-skipped file
    /// that already matches on local and remote (e.g., after an interrupted run or seed).
    fn reconcile_noop(&mut self, rel: &str, local: &BTreeMap<String, FileSig>, skipped: &[String]) {
        if is_path_skipped(rel, skipped) {
            return;
        }
        let (Some(l), Some(r)) = (local.get(rel), self.remote.get(rel)) else {
            return;
        };
        if !l.md5.eq_ignore_ascii_case(&r.md5) {
            return;
        }
        let need_update = match self.state.files.get(rel) {
            None => true,
            Some(b) => {
                !b.md5.eq_ignore_ascii_case(&r.md5)
                    || b.drive_id != r.id
                    || (page_id_of(rel).is_some() && b.page.is_none())
            }
        };
        if need_update {
            let abs = self.o.root.join(rel);
            let pb = page_base_for_file(rel, &abs);
            self.state.files.insert(
                rel.to_string(),
                BaseEntry {
                    md5: r.md5.clone(),
                    drive_id: r.id.clone(),
                    page: pb,
                },
            );
        }
    }

    fn record_upload_outcome(
        &mut self,
        rel: &str,
        abs: &Path,
        outcome: UploadOutcome,
        was_merged: bool,
        created_conflicts: Option<&mut BTreeSet<u32>>,
    ) {
        match outcome {
            UploadOutcome::Clean(rf) => {
                let pb = page_base_for_file(rel, abs);
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: rf.md5,
                        drive_id: rf.id,
                        page: pb,
                    },
                );
                if was_merged {
                    self.res.merged += 1;
                } else {
                    self.res.uploaded += 1;
                }
                self.report_upload_done(rel);
            }
            UploadOutcome::Remerged(rf) => {
                let pb = page_base_for_file(rel, abs);
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: rf.md5,
                        drive_id: rf.id,
                        page: pb,
                    },
                );
                self.res.merged += 1;
                self.report_upload_done(rel);
            }
            UploadOutcome::ConflictCopy(new_pid) => {
                if let Some(copies) = created_conflicts {
                    copies.insert(new_pid);
                }
                self.record_conflict(notebook_id_of(rel));
            }
            UploadOutcome::NonPageConflict(rf) => {
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: rf.md5,
                        drive_id: rf.id,
                        page: None,
                    },
                );
                self.record_conflict(notebook_id_of(rel));
            }
        }
    }

    fn upload_meta_file(
        &mut self,
        rel: &str,
        abs: &Path,
        was_merged: bool,
        nb_id_for_ini: Option<&str>,
        local_files_for_ini: Option<&BTreeMap<String, FileSig>>,
        newly_created_pages: Option<&BTreeSet<u32>>,
    ) -> Result<(), SyncErr> {
        let cur_bytes = fs::read(abs)
            .map_err(|e| DriveError::Other(format!("read {rel}: {e}")))?;
        let remote_rf = self.remote.get(rel).cloned();
        if was_merged
            && remote_rf
                .as_ref()
                .is_some_and(|r| md5_of(&cur_bytes).eq_ignore_ascii_case(&r.md5))
        {
            let r = remote_rf.unwrap();
            self.state.files.insert(
                rel.to_string(),
                BaseEntry {
                    md5: r.md5,
                    drive_id: r.id,
                    page: None,
                },
            );
            self.res.merged += 1;
            return Ok(());
        }
        let existing = remote_rf.as_ref().map(|r| r.id.as_str());
        let expected_md5 = remote_rf.as_ref().map(|r| r.md5.as_str());
        let outcome = self.upload_verified(
            rel,
            abs,
            existing,
            expected_md5,
            None,
            nb_id_for_ini,
            local_files_for_ini,
            newly_created_pages,
            None,
            None,
            None,
        )?;
        self.record_upload_outcome(rel, abs, outcome, was_merged, None);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_generic_action(
        &mut self,
        rel: &str,
        action: Action,
        local: &BTreeMap<String, FileSig>,
        local_snaps: &BTreeMap<String, ExpectedLocal>,
        skipped: &[String],
        big_files_ok: bool,
        mut next_conflict_pid: Option<&mut u32>,
        created_conflicts: &mut BTreeSet<u32>,
        cached_remote_ini: Option<&str>,
        mut deferred_conflicts: Option<&mut Vec<DeferredConflict>>,
    ) -> Result<(), SyncErr> {
        let abs = self.o.root.join(rel);
        let zotero_non_kindle = is_zotero_file(rel) && self.o.device != "kindle";
        let policy = category_of(rel)
            .map(|c| self.o.scope.policy(c))
            .unwrap_or(CategoryPolicy::OFF);

        if matches!(action, Action::Upload | Action::Download | Action::Merge) {
            if self.defer_slow(rel) {
                return Ok(());
            }
        } else if self.slow.is_counted(rel) {
            self.drive.mark_settled(rel);
        }

        match action {
            Action::Noop => {
                self.reconcile_noop(rel, local, skipped);
            }
            Action::ForgetBase => {
                self.state.files.remove(rel);
            }
            Action::Upload => {
                if !policy.send {
                    self.state_diverged_from_remote = true;
                    return Ok(());
                }
                if zotero_non_kindle {
                    if let Some(sig) = local.get(rel) {
                        let drive_id = self
                            .remote
                            .get(rel)
                            .map(|r| r.id.clone())
                            .unwrap_or_default();
                        if !drive_id.is_empty() {
                            self.state_diverged_from_remote = true;
                        }
                        self.state.files.insert(
                            rel.to_string(),
                            BaseEntry {
                                md5: sig.md5.clone(),
                                drive_id,
                                page: None,
                            },
                        );
                    }
                    return Ok(());
                }
                let remote_rf = self.remote.get(rel).cloned();
                let existing = remote_rf.as_ref().map(|r| r.id.as_str());
                let expected_md5 = remote_rf.as_ref().map(|r| r.md5.as_str());
                let base_pb = self.state.files.get(rel).and_then(|b| b.page.clone());
                let outcome = self.upload_verified(
                    rel,
                    &abs,
                    existing,
                    expected_md5,
                    base_pb.as_ref(),
                    None,
                    None,
                    None,
                    next_conflict_pid.as_deref_mut(),
                    cached_remote_ini,
                    deferred_conflicts.as_deref_mut(),
                )?;
                self.record_upload_outcome(rel, &abs, outcome, false, Some(created_conflicts));
            }
            Action::Download => {
                if !policy.receive {
                    self.state_diverged_from_remote = true;
                    return Ok(());
                }
                let Some(rf) = self.remote.get(rel).cloned() else {
                    return Ok(());
                };
                if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                    self.record_deferred(rel);
                    return Ok(());
                }
                let expected = expected_from_scan(local_snaps, rel);
                self.download_gated(rel, &rf.id, &abs, &expected)?;
                let actual_md5 = md5_of_file(&abs)
                    .map_err(|e| DriveError::Other(format!("hash downloaded {rel}: {e}")))?;
                let pb = page_base_for_file(rel, &abs);
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: actual_md5,
                        drive_id: rf.id,
                        page: pb,
                    },
                );
                self.res.downloaded += 1;
                self.report_download_done(rel);
            }
            Action::TrashLocal => {
                if !policy.receive {
                    self.state_diverged_from_remote = true;
                    return Ok(());
                }
                if zotero_non_kindle
                    && self
                        .state
                        .files
                        .get(rel)
                        .is_some_and(|b| b.drive_id.is_empty())
                {
                    return Ok(());
                }
                let expected = expected_from_scan(local_snaps, rel);
                self.trash_local_file_checked(rel, &expected, &format!("trash local {rel}"))?;
                self.state.files.remove(rel);
                self.res.trashed += 1;
            }
            Action::TrashRemote => {
                if !policy.send {
                    self.state_diverged_from_remote = true;
                    return Ok(());
                }
                if zotero_non_kindle {
                    if self.remote.contains_key(rel) {
                        self.state_diverged_from_remote = true;
                    }
                    self.state.files.remove(rel);
                    return Ok(());
                }
                if let Some(rf) = self.remote.get(rel).cloned() {
                    self.drive.move_to_trash(rel, &rf.id, self.o.today)?;
                    self.remote.remove(rel);
                }
                self.state.files.remove(rel);
                self.res.trashed += 1;
            }
            Action::Merge => {
                self.apply_merge_action(
                    rel,
                    &abs,
                    local,
                    local_snaps,
                    skipped,
                    big_files_ok,
                    next_conflict_pid,
                    created_conflicts,
                    cached_remote_ini,
                    deferred_conflicts,
                )?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_merge_action(
        &mut self,
        rel: &str,
        abs: &Path,
        local: &BTreeMap<String, FileSig>,
        local_snaps: &BTreeMap<String, ExpectedLocal>,
        skipped: &[String],
        big_files_ok: bool,
        mut next_conflict_pid: Option<&mut u32>,
        created_conflicts: &mut BTreeSet<u32>,
        cached_remote_ini: Option<&str>,
        mut deferred_conflicts: Option<&mut Vec<DeferredConflict>>,
    ) -> Result<(), SyncErr> {
        let Some(rf) = self.remote.get(rel).cloned() else {
            return Ok(());
        };
        let policy = category_of(rel)
            .map(|c| self.o.scope.policy(c))
            .unwrap_or(CategoryPolicy::OFF);
        if !policy.is_enabled() {
            return Ok(());
        }

        // SendOnly (`send=true, receive=false`): local wins upload, never writes locally.
        if !policy.receive {
            if is_zotero_file(rel) && self.o.device != "kindle" {
                self.state_diverged_from_remote = true;
                return Ok(());
            }
            let outcome = self.upload_verified(
                rel,
                abs,
                Some(&rf.id),
                Some(&rf.md5),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )?;
            self.record_upload_outcome(rel, abs, outcome, false, None);
            return Ok(());
        }

        // ReceiveOnly (`send=false, receive=true`): remote wins with local conflict copy, never uploads.
        if !policy.send {
            if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                self.record_deferred(rel);
                return Ok(());
            }
            let (local_bytes, local_snap) = read_local_with_snap(abs)
                .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
            let remote_bytes = self.download_to_vec(&rf.id)?;
            let r_md5 = md5_of(&remote_bytes);
            let pb = page_id_of(rel).and_then(|_| page_base(&remote_bytes));
            if local_bytes != remote_bytes {
                self.write_non_page_conflict_gated(
                    rel,
                    abs,
                    &local_bytes,
                    Some(&local_snap),
                    &format!("write conflict copy for {rel}"),
                )?;
                self.write_atomic_gated(
                    rel,
                    abs,
                    &remote_bytes,
                    &local_snap,
                    &format!("write remote {rel}"),
                )?;
                self.record_conflict(notebook_id_of(rel));
            }
            self.state.files.insert(
                rel.to_string(),
                BaseEntry {
                    md5: r_md5,
                    drive_id: rf.id,
                    page: pb,
                },
            );
            return Ok(());
        }

        // Zotero ownership rule:
        // - non-kindle: remote wins, no conflict copy, no upload.
        // - kindle: kindle's local copy wins (upload).
        if is_zotero_file(rel) {
            if self.o.device != "kindle" {
                if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                    self.record_deferred(rel);
                    return Ok(());
                }
                let expected = expected_from_scan(local_snaps, rel);
                self.download_gated(rel, &rf.id, abs, &expected)?;
                let actual_md5 = md5_of_file(abs)
                    .map_err(|e| DriveError::Other(format!("hash downloaded {rel}: {e}")))?;
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: actual_md5,
                        drive_id: rf.id,
                        page: None,
                    },
                );
                self.res.downloaded += 1;
                self.report_download_done(rel);
                return Ok(());
            } else {
                return self.apply_generic_action(
                    rel,
                    Action::Upload,
                    local,
                    local_snaps,
                    skipped,
                    big_files_ok,
                    next_conflict_pid,
                    created_conflicts,
                    cached_remote_ini,
                    deferred_conflicts,
                );
            }
        }

        if !big_files_ok && rf.size > BIG_FILE_LIMIT {
            self.record_deferred(rel);
            return Ok(());
        }

        // Page merge (.qpg).
        if let Some((nb_id, orig_pid)) = page_id_of(rel) {
            let (local_bytes, local_snap) = read_local_with_snap(abs)
                .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
            let remote_bytes = self.download_to_vec(&rf.id)?;
            if local_bytes == remote_bytes {
                let pb = page_base(&remote_bytes);
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: md5_of(&remote_bytes),
                        drive_id: rf.id,
                        page: pb,
                    },
                );
                return Ok(());
            }
            let r_md5 = md5_of(&remote_bytes);
            let base_pb = self.state.files.get(rel).and_then(|b| {
                if !b.drive_id.is_empty() && b.drive_id != rf.id {
                    None
                } else {
                    b.page.clone()
                }
            });
            let merged = base_pb
                .as_ref()
                .map(|bp| merge_page(bp, &local_bytes, &remote_bytes))
                .unwrap_or(PageMerge::Conflict);
            match merged {
                PageMerge::Merged(m_bytes) => {
                    self.write_atomic_gated(
                        rel,
                        abs,
                        &m_bytes,
                        &local_snap,
                        &format!("write merged {rel}"),
                    )?;
                    let m_md5 = md5_of(&m_bytes);
                    if m_md5.eq_ignore_ascii_case(&r_md5) {
                        let pb = page_base(&m_bytes);
                        self.state.files.insert(
                            rel.to_string(),
                            BaseEntry {
                                md5: r_md5,
                                drive_id: rf.id,
                                page: pb,
                            },
                        );
                        self.res.merged += 1;
                        return Ok(());
                    }
                    let outcome = self.upload_verified(
                        rel,
                        abs,
                        Some(&rf.id),
                        Some(&r_md5),
                        base_pb.as_ref(),
                        None,
                        None,
                        None,
                        next_conflict_pid.as_deref_mut(),
                        cached_remote_ini,
                        deferred_conflicts.as_deref_mut(),
                    )?;
                    self.record_upload_outcome(rel, abs, outcome, true, Some(created_conflicts));
                }
                PageMerge::Conflict => {
                    let np = next_conflict_pid.ok_or_else(|| {
                        DriveError::Other(format!("missing page allocator for {nb_id}"))
                    })?;
                    let dc = deferred_conflicts.ok_or_else(|| {
                        DriveError::Other(format!("missing conflict queue for {nb_id}"))
                    })?;
                    let new_pid = self.stage_page_conflict_copy(
                        nb_id,
                        orig_pid,
                        local_snap,
                        &local_bytes,
                        &remote_bytes,
                        &rf,
                        np,
                        cached_remote_ini,
                        dc,
                    )?;
                    created_conflicts.insert(new_pid);
                    self.record_conflict(Some(nb_id));
                }
            }
            return Ok(());
        }

        // List file merge (union via merge_lines with base = "").
        if is_list_file(rel) {
            let (local_bytes, local_snap) = read_local_with_snap(abs)
                .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
            let remote_bytes = self.download_to_vec(&rf.id)?;
            if let (Ok(lt), Ok(rt)) =
                (std::str::from_utf8(&local_bytes), std::str::from_utf8(&remote_bytes))
            {
                let r_md5 = md5_of(&remote_bytes);
                let merged = self.merge_list(rel, &rf.id, lt, rt);
                self.write_atomic_gated(
                    rel,
                    abs,
                    merged.as_bytes(),
                    &local_snap,
                    &format!("write merged list {rel}"),
                )?;
                if md5_of(merged.as_bytes()).eq_ignore_ascii_case(&r_md5) {
                    self.state.files.insert(
                        rel.to_string(),
                        BaseEntry {
                            md5: r_md5,
                            drive_id: rf.id,
                            page: None,
                        },
                    );
                    self.res.merged += 1;
                    return Ok(());
                }
                let outcome = self.upload_verified(
                    rel,
                    abs,
                    Some(&rf.id),
                    Some(&r_md5),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )?;
                self.record_upload_outcome(rel, abs, outcome, true, None);
                return Ok(());
            }
        }

        // Any other non-page, non-list file: remote wins, local saved beside it as
        // `<file>.conflict-<device>-<YYYYMMDD-HHMMSS>`.
        let (local_bytes, local_snap) = read_local_with_snap(abs)
            .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
        let remote_bytes = self.download_to_vec(&rf.id)?;
        self.write_non_page_conflict_gated(
            rel,
            abs,
            &local_bytes,
            Some(&local_snap),
            &format!("write conflict copy for {rel}"),
        )?;
        self.write_atomic_gated(
            rel,
            abs,
            &remote_bytes,
            &local_snap,
            &format!("write remote {rel}"),
        )?;
        self.state.files.insert(
            rel.to_string(),
            BaseEntry {
                md5: md5_of(&remote_bytes),
                drive_id: rf.id,
                page: None,
            },
        );
        self.record_conflict(notebook_id_of(rel));
        Ok(())
    }

    fn download_remote_notebook_ini(
        &mut self,
        ini_rel: &str,
    ) -> Result<Result<String, String>, DriveError> {
        let Some(rf) = self.remote.get(ini_rel).cloned() else {
            return Ok(Err("missing remote notebook.ini".to_string()));
        };
        if rf.size > NOTEBOOK_INI_MAX {
            return Ok(Err(format!(
                "remote notebook.ini exceeds 1 MiB ({})",
                rf.size
            )));
        }
        let r_bytes = self.download_to_vec(&rf.id)?;
        let r_md5 = md5_of(&r_bytes);
        if let Some(entry) = self.remote.get_mut(ini_rel) {
            entry.md5 = r_md5;
        }
        if r_bytes.len() as u64 > NOTEBOOK_INI_MAX || r_bytes.contains(&0) {
            return Ok(Err("remote notebook.ini invalid or > 1 MiB".to_string()));
        }
        Ok(String::from_utf8(r_bytes)
            .map_err(|e| format!("remote notebook.ini invalid UTF-8: {e}")))
    }

    /// Step A0: Detect clashing newly-added page ids and renumber local pages BEFORE merging
    /// notebook.ini or any list file. Returns `Ok(false)` if the notebook must be skipped.
    fn nb_step_renumber_clashes(&mut self, nb: &mut NotebookSync) -> Result<bool, SyncErr> {
        if self.o.scope.notebooks != CategoryPolicy::BOTH {
            return Ok(true);
        }
        let ini_action = nb.action_for(&nb.ini_rel);
        let mut clash_set: BTreeSet<u32> = nb
            .actions
            .iter()
            .filter_map(|(rel, act)| {
                if *act != Action::Merge || self.state.files.contains_key(rel) {
                    return None;
                }
                page_id_of(rel).map(|(_, pid)| pid)
            })
            .collect();

        if ini_action != Some(Action::Merge) && clash_set.is_empty() {
            return Ok(true);
        }

        let local_ini_for_clash = read_notebook_ini_checked(&nb.dir.join("notebook.ini"));
        let remote_ini_for_clash = if ini_action == Some(Action::Noop) {
            local_ini_for_clash.clone()
        } else if self.remote.contains_key(&nb.ini_rel) {
            self.download_remote_notebook_ini(&nb.ini_rel)?
        } else {
            Err("no remote notebook.ini".to_string())
        };

        if ini_action == Some(Action::Merge) {
            if let Err(ref e) = local_ini_for_clash {
                qlog_str(&format!("gsync: skip notebook {}: {e}", nb.id));
                self.record_conflict(Some(&nb.id));
                return Ok(false);
            }
            if let Err(ref e) = remote_ini_for_clash {
                qlog_str(&format!("gsync: skip notebook {}: {e}", nb.id));
                self.record_conflict(Some(&nb.id));
                return Ok(false);
            }
        }

        if let Ok(ref r_ini) = remote_ini_for_clash {
            nb.remote_ini_cache = Some(r_ini.clone());
        }

        if let (Ok(ref l_ini), Ok(ref r_ini)) = (&local_ini_for_clash, &remote_ini_for_clash) {
            let base_ini = reconstruct_base_notebook_ini(
                &nb.id,
                l_ini,
                r_ini,
                &nb.local,
                self.remote,
                self.state,
                &nb.created_conflicts,
            );
            for pid in clashing_pages(&base_ini, l_ini, r_ini) {
                let p_rel = format!("notebooks/{}/p{pid}.qpg", nb.id);
                if self.state.files.contains_key(&p_rel) {
                    continue;
                }
                let is_clash = match (nb.local.get(&p_rel), self.remote.get(&p_rel)) {
                    (Some(l), Some(r)) => !l.md5.eq_ignore_ascii_case(&r.md5),
                    (Some(_), None) => true,
                    _ => false,
                };
                if is_clash {
                    clash_set.insert(pid);
                }
            }
        }

        if !clash_set.is_empty() {
            let mut next_free = max_page_id_in_notebook(
                &nb.id,
                local_ini_for_clash.as_deref().ok(),
                nb.remote_ini_cache.as_deref(),
                &nb.local,
                self.remote,
                self.state,
            )
            .saturating_add(1)
            .max(1);
            let gate = self.o.gate;
            for old_id in clash_set {
                let nb_id = &nb.id;
                match renumber_page_with(&nb.dir, old_id, next_free, |commit| match gate {
                    Some(g) => g.write(nb_id, commit),
                    None => {
                        commit()?;
                        Ok(true)
                    }
                }) {
                    Ok(RenumberOutcome::Committed) => {}
                    Ok(RenumberOutcome::Busy) => return Err(SyncErr::Busy),
                    Ok(RenumberOutcome::Changed) => return Err(SyncErr::Changed),
                    Err(e) => {
                        qlog_str(&format!(
                            "gsync: skip notebook {}: renumber p{old_id} -> p{next_free} failed: {e}",
                            nb.id
                        ));
                        self.record_conflict(Some(&nb.id));
                        return Ok(false);
                    }
                }
                next_free = next_free.saturating_add(1);
            }
            let mut cache = Md5Cache::load(self.o.state_dir);
            let rescanned = scan_local_scoped(self.o.root, &mut cache, &self.o.scope)
                .map_err(|e| DriveError::Other(format!("rescan after renumber: {e}")))?;
            nb.local = rescanned
                .files
                .into_iter()
                .filter(|(k, _)| k.starts_with(&nb.prefix))
                .collect();
            nb.local_snaps = capture_scan_snaps(self.o.root, &nb.local);
            nb.skipped = rescanned
                .skipped
                .into_iter()
                .filter(|s| s.starts_with(&nb.prefix) || s == "notebooks/")
                .collect();
            let nb_remote: BTreeMap<String, RemoteFile> = self
                .remote
                .iter()
                .filter(|(k, _)| k.starts_with(&nb.prefix))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut nb_base = SyncState::default();
            for (k, v) in &self.state.files {
                if k.starts_with(&nb.prefix) {
                    nb_base.files.insert(k.clone(), v.clone());
                }
            }
            nb.actions = plan_scoped(&nb.local, &nb.skipped, &nb_base, &nb_remote, &self.o.scope);
            self.asides.apply(&mut nb.actions, self.state, &nb_remote);
        }

        Ok(true)
    }

    /// Whole-notebook edit-beats-delete revival (I2): if `notebook.ini` would be trashed (whole
    /// notebook deleted on one side) while any file of the notebook was edited/added on the other
    /// side, revive the whole notebook instead of trashing it.
    fn nb_step_revive_if_edited(&self, nb: &mut NotebookSync) {
        let nb_policy = self.o.scope.notebooks;
        let ini_act = nb.action_for(&nb.ini_rel);
        let had_base_ini = self.state.files.contains_key(&nb.ini_rel);
        let remote_deleted_nb = ini_act == Some(Action::TrashLocal)
            || (had_base_ini
                && !self.remote.contains_key(&nb.ini_rel)
                && nb.local.contains_key(&nb.ini_rel));
        let local_deleted_nb = ini_act == Some(Action::TrashRemote)
            || (had_base_ini
                && !nb.local.contains_key(&nb.ini_rel)
                && self.remote.contains_key(&nb.ini_rel));

        // ReceiveOnly: if remote deleted the notebook while local edited any file (`ForgetBase`
        // while still present locally), keep the whole local notebook and only drop its base.
        if !nb_policy.send && remote_deleted_nb {
            let has_local_survivor = nb
                .actions
                .iter()
                .any(|(rel, act)| *act == Action::ForgetBase && nb.local.contains_key(rel));
            if has_local_survivor {
                for (_, act) in &mut nb.actions {
                    if *act == Action::TrashLocal {
                        *act = Action::ForgetBase;
                    }
                }
            }
            return;
        }

        let has_active_edit = nb.actions.iter().any(|(rel, act)| match act {
            Action::Download | Action::Merge => true,
            Action::Upload => !(is_zotero_file(rel) && self.o.device != "kindle"),
            _ => false,
        });
        if !has_active_edit {
            return;
        }

        if remote_deleted_nb && nb_policy.send {
            qlog_str(&format!(
                "gsync: reviving notebook {} (deleted remotely, edited locally)",
                nb.id
            ));
            for (_, act) in &mut nb.actions {
                if *act == Action::TrashLocal {
                    *act = Action::Upload;
                }
            }
        } else if local_deleted_nb && nb_policy.receive {
            qlog_str(&format!(
                "gsync: reviving notebook {} (deleted locally, edited remotely)",
                nb.id
            ));
            for (_, act) in &mut nb.actions {
                if *act == Action::TrashRemote {
                    *act = Action::Download;
                }
            }
        }
    }

    /// Resolves whether edit-beats-delete on any page file forces `notebook.ini` through
    /// `Action::Merge` (when a page is Upload/Download/Merge while missing from the other side's
    /// `pages=`).
    fn resolve_effective_ini_action(
        &mut self,
        nb: &mut NotebookSync,
        active_page_ids: &BTreeSet<u32>,
    ) -> Result<Option<Action>, DriveError> {
        let ini_action = nb.action_for(&nb.ini_rel);
        if self.o.scope.notebooks != CategoryPolicy::BOTH {
            return Ok(ini_action);
        }
        if active_page_ids.is_empty() {
            return Ok(ini_action);
        }
        let local_exists = nb.dir.join("notebook.ini").exists();
        let remote_exists = self.remote.contains_key(&nb.ini_rel);
        if !local_exists || !remote_exists {
            return Ok(ini_action);
        }

        match ini_action {
            Some(Action::Download) => {
                let remote_ini = if let Some(cached) = nb.remote_ini_cache.clone() {
                    Ok(cached)
                } else {
                    let res = self.download_remote_notebook_ini(&nb.ini_rel)?;
                    if let Ok(ref s) = res {
                        nb.remote_ini_cache = Some(s.clone());
                    }
                    res
                };
                if let Ok(r_ini) = remote_ini {
                    let r_pages: HashSet<u32> = parse_ini_pages(&r_ini).into_iter().collect();
                    if active_page_ids.iter().any(|pid| !r_pages.contains(pid)) {
                        return Ok(Some(Action::Merge));
                    }
                }
            }
            Some(Action::Upload) | Some(Action::Noop) => {
                if let Ok(l_ini) = read_notebook_ini_checked(&nb.dir.join("notebook.ini")) {
                    let l_pages: HashSet<u32> = parse_ini_pages(&l_ini).into_iter().collect();
                    if active_page_ids.iter().any(|pid| !l_pages.contains(pid)) {
                        return Ok(Some(Action::Merge));
                    }
                }
            }
            _ => {}
        }
        Ok(ini_action)
    }

    /// Step A: Validate and plan `notebook.ini` in memory WITHOUT writing it to disk yet, so page
    /// and content files commit before `notebook.ini`. Returns `Ok(false)` to skip the notebook.
    fn nb_plan_notebook_ini(&mut self, nb: &mut NotebookSync) -> Result<bool, SyncErr> {
        let active_page_ids: BTreeSet<u32> = nb
            .actions
            .iter()
            .filter_map(|(rel, act)| {
                if matches!(act, Action::Upload | Action::Download | Action::Merge) {
                    page_id_of(rel).map(|(_, pid)| pid)
                } else {
                    None
                }
            })
            .collect();
        let effective_action = self.resolve_effective_ini_action(nb, &active_page_ids)?;
        let nb_policy = self.o.scope.notebooks;

        nb.planned_ini = match effective_action {
            Some(Action::Merge) if !nb_policy.receive => {
                if let Err(e) = read_notebook_ini_checked(&nb.dir.join("notebook.ini")) {
                    qlog_str(&format!("gsync: skip notebook {}: {e}", nb.id));
                    self.record_conflict(Some(&nb.id));
                    return Ok(false);
                }
                PlannedIni::Upload
            }
            Some(Action::Merge) if !nb_policy.send => {
                if let Some(rf) = self.remote.get(&nb.ini_rel).cloned() {
                    if rf.size > NOTEBOOK_INI_MAX {
                        qlog_str(&format!(
                            "gsync: skip notebook {}: remote notebook.ini exceeds 1 MiB",
                            nb.id
                        ));
                        self.record_conflict(Some(&nb.id));
                        return Ok(false);
                    }
                    PlannedIni::ReceiveOnlyMerge(rf)
                } else {
                    PlannedIni::None
                }
            }
            Some(Action::Merge) => {
                let (effective_local_ini, local_ini_snap) =
                    match read_notebook_ini_checked_with_snap(&nb.dir.join("notebook.ini")) {
                        Ok(pair) => pair,
                        Err(e) => {
                            qlog_str(&format!("gsync: skip notebook {}: {e}", nb.id));
                            self.record_conflict(Some(&nb.id));
                            return Ok(false);
                        }
                    };
                let remote_ini = if let Some(cached) = nb.remote_ini_cache.clone() {
                    cached
                } else {
                    match self.download_remote_notebook_ini(&nb.ini_rel)? {
                        Ok(s) => {
                            nb.remote_ini_cache = Some(s.clone());
                            s
                        }
                        Err(e) => {
                            qlog_str(&format!("gsync: skip notebook {}: {e}", nb.id));
                            self.record_conflict(Some(&nb.id));
                            return Ok(false);
                        }
                    }
                };

                let base_ini = reconstruct_base_notebook_ini(
                    &nb.id,
                    &effective_local_ini,
                    &remote_ini,
                    &nb.local,
                    self.remote,
                    self.state,
                    &nb.created_conflicts,
                );
                let merged = match merge_notebook_ini(&base_ini, &effective_local_ini, &remote_ini)
                {
                    Ok(m) => m,
                    Err(msg) => {
                        qlog_str(&format!(
                            "gsync: notebook.ini conflict for {} ({msg}); keeping local",
                            nb.id
                        ));
                        self.record_conflict(Some(&nb.id));
                        return Ok(false);
                    }
                };
                for line in &merged.log {
                    qlog_str(&format!("gsync: {line}"));
                }

                // Edit beats delete: any page with Upload/Download/Merge that existed in either
                // side's pages= must stay in pages= (re-inserted after its predecessor if removed).
                let local_pages = parse_ini_pages(&effective_local_ini);
                let remote_pages = parse_ini_pages(&remote_ini);
                let mut final_text = merged.text;
                let mut removed_set: BTreeSet<u32> = merged.removed_pages.into_iter().collect();
                for &pid in &active_page_ids {
                    if !parse_ini_pages(&final_text).contains(&pid)
                        && (local_pages.contains(&pid) || remote_pages.contains(&pid))
                    {
                        let hint = if local_pages.contains(&pid) {
                            &local_pages
                        } else {
                            &remote_pages
                        };
                        final_text = reinsert_page_after_predecessor(&final_text, pid, hint);
                        removed_set.remove(&pid);
                        qlog_str(&format!(
                            "gsync: preserved edited page p{pid} in {}/notebook.ini (edit beats delete)",
                            nb.id
                        ));
                    }
                }

                if final_text.len() as u64 > NOTEBOOK_INI_MAX {
                    qlog_str(&format!(
                        "gsync: merged notebook.ini for {} exceeds 1 MiB; keeping local",
                        nb.id
                    ));
                    self.record_conflict(Some(&nb.id));
                    return Ok(false);
                }
                PlannedIni::Merge {
                    final_text,
                    removed_pages: removed_set,
                    local_snap: local_ini_snap,
                }
            }
            Some(Action::Download) => {
                if let Some(rf) = self.remote.get(&nb.ini_rel).cloned() {
                    if rf.size > NOTEBOOK_INI_MAX {
                        qlog_str(&format!(
                            "gsync: skip notebook {}: remote notebook.ini exceeds 1 MiB",
                            nb.id
                        ));
                        self.record_conflict(Some(&nb.id));
                        return Ok(false);
                    }
                    PlannedIni::Download(rf)
                } else {
                    PlannedIni::None
                }
            }
            Some(Action::Upload) => {
                if let Err(e) = read_notebook_ini_checked(&nb.dir.join("notebook.ini")) {
                    qlog_str(&format!("gsync: skip notebook {}: {e}", nb.id));
                    self.record_conflict(Some(&nb.id));
                    return Ok(false);
                }
                PlannedIni::Upload
            }
            Some(Action::Noop) => PlannedIni::Noop,
            Some(Action::TrashLocal) => PlannedIni::TrashLocal,
            Some(Action::TrashRemote) => PlannedIni::TrashRemote,
            Some(Action::ForgetBase) => PlannedIni::ForgetBase,
            None => PlannedIni::None,
        };
        Ok(true)
    }

    /// Step B: Commit all page and content files FIRST (non-list, non-`notebook.ini`, excluding
    /// local trash moves), so an interrupted notebook leaves at most extra unlisted page files.
    fn nb_step_content_files(
        &mut self,
        nb: &mut NotebookSync,
        big_files_ok: bool,
    ) -> Result<(), SyncErr> {
        if let Some(ref r_ini) = nb.remote_ini_cache {
            self.cache_nb_name_from_ini(&nb.id, r_ini);
        }
        let planned_ini_text = match &nb.planned_ini {
            PlannedIni::Merge { final_text, .. } => Some(final_text.as_str()),
            _ => None,
        };
        let local_ini_now = fs::read_to_string(nb.dir.join("notebook.ini")).ok();
        let mut next_conflict_pid = max_page_id_in_notebook(
            &nb.id,
            planned_ini_text.or(local_ini_now.as_deref()),
            nb.remote_ini_cache.as_deref(),
            &nb.local,
            self.remote,
            self.state,
        )
        .saturating_add(1)
        .max(1);

        let actions = nb.actions.clone();
        if self.effective_concurrency <= 1 {
            for (rel, action) in &actions {
                if rel == &nb.ini_rel || is_list_file(rel) || *action == Action::TrashLocal {
                    continue;
                }
                self.apply_generic_action(
                    rel,
                    *action,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    big_files_ok,
                    Some(&mut next_conflict_pid),
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
            }
            return Ok(());
        }

        let mut dl_tasks: Vec<ParallelDownloadTask> = Vec::new();
        let mut ul_tasks: Vec<ParallelUploadTask> = Vec::new();
        let mut serial_after: Vec<(String, Action)> = Vec::new();

        for (rel, action) in &actions {
            if rel == &nb.ini_rel || is_list_file(rel) || *action == Action::TrashLocal {
                continue;
            }
            match *action {
                Action::Noop | Action::ForgetBase => {
                    self.apply_generic_action(
                        rel,
                        *action,
                        &nb.local,
                        &nb.local_snaps,
                        &nb.skipped,
                        big_files_ok,
                        Some(&mut next_conflict_pid),
                        &mut nb.created_conflicts,
                        nb.remote_ini_cache.as_deref(),
                        Some(&mut nb.deferred_conflicts),
                    )?;
                }
                Action::Download => {
                    if self.defer_slow(rel) {
                        continue;
                    }
                    let Some(rf) = self.remote.get(rel).cloned() else {
                        continue;
                    };
                    if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                        self.record_deferred(rel);
                        continue;
                    }
                    dl_tasks.push(ParallelDownloadTask {
                        rel: rel.clone(),
                        abs: self.o.root.join(rel),
                        rf,
                        expected: nb.expected_from_scan(rel),
                    });
                }
                Action::Upload => {
                    if self.defer_slow(rel) {
                        continue;
                    }
                    if is_zotero_file(rel) && self.o.device != "kindle" {
                        self.apply_generic_action(
                            rel,
                            Action::Upload,
                            &nb.local,
                            &nb.local_snaps,
                            &nb.skipped,
                            big_files_ok,
                            Some(&mut next_conflict_pid),
                            &mut nb.created_conflicts,
                            nb.remote_ini_cache.as_deref(),
                            Some(&mut nb.deferred_conflicts),
                        )?;
                        continue;
                    }
                    let (dir, name) = match rel.rsplit_once('/') {
                        Some((d, n)) => (d.to_string(), n.to_string()),
                        None => (String::new(), rel.clone()),
                    };
                    let remote_rf = self.remote.get(rel).cloned();
                    ul_tasks.push(ParallelUploadTask {
                        rel: rel.clone(),
                        abs: self.o.root.join(rel),
                        dir,
                        name,
                        parent_id: String::new(),
                        existing: remote_rf.as_ref().map(|r| r.id.clone()),
                        expected_md5: remote_rf.as_ref().map(|r| r.md5.clone()),
                        expected_parent: self.drive.listed_parent(rel).map(str::to_string),
                    });
                }
                Action::Merge | Action::TrashRemote => {
                    serial_after.push((rel.clone(), *action));
                }
                Action::TrashLocal => {}
            }
        }

        if dl_tasks.len() <= 1 {
            for task in dl_tasks {
                self.apply_generic_action(
                    &task.rel,
                    Action::Download,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    big_files_ok,
                    Some(&mut next_conflict_pid),
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
            }
        } else {
            self.nb_parallel_downloads(&dl_tasks, nb, big_files_ok, &mut next_conflict_pid)?;
        }

        if ul_tasks.len() <= 1 {
            for task in ul_tasks {
                self.apply_generic_action(
                    &task.rel,
                    Action::Upload,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    big_files_ok,
                    Some(&mut next_conflict_pid),
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
            }
        } else {
            self.nb_parallel_uploads(&mut ul_tasks, nb, big_files_ok, &mut next_conflict_pid)?;
        }

        for (rel, action) in &serial_after {
            self.apply_generic_action(
                rel,
                *action,
                &nb.local,
                &nb.local_snaps,
                &nb.skipped,
                big_files_ok,
                Some(&mut next_conflict_pid),
                &mut nb.created_conflicts,
                nb.remote_ini_cache.as_deref(),
                Some(&mut nb.deferred_conflicts),
            )?;
        }
        Ok(())
    }

    fn nb_parallel_downloads(
        &mut self,
        tasks: &[ParallelDownloadTask],
        nb: &mut NotebookSync,
        big_files_ok: bool,
        next_conflict_pid: &mut u32,
    ) -> Result<(), SyncErr> {
        let mut parent_dirs: BTreeSet<PathBuf> = BTreeSet::new();
        for task in tasks {
            if let Some(parent) = task.abs.parent() {
                parent_dirs.insert(parent.to_path_buf());
            }
        }
        for dir in parent_dirs {
            fs::create_dir_all(&dir)
                .map_err(|e| DriveError::Other(format!("mkdir {}: {e}", dir.display())))?;
        }

        let token = self.drive.ensure_access_token()?;
        let concurrency = self.effective_concurrency.min(tasks.len()).max(1);
        let mut unauthorized_indices: Vec<usize> = Vec::new();
        let mut first_err: Option<SyncErr> = None;

        let mut completed_commits: Vec<usize> = Vec::new();
        let mut timed_out_indices: Vec<usize> = Vec::new();
        {
            let worker = self.drive.worker(&token);
            let o = self.o;
            let state = &mut *self.state;
            let res = &mut *self.res;
            let dl_done = &mut self.dl_done;
            let dl_total = &mut self.dl_total;
            let nb_names = &mut self.nb_names;
            let next_idx = AtomicUsize::new(0);
            let cancel = AtomicBool::new(false);
            let (tx, rx) = mpsc::channel::<ParallelDownloadMsg>();

            // Collect results incrementally on the main thread while workers download concurrently.
            std::thread::scope(|s| {
                for _ in 0..concurrency {
                    let tx_w = tx.clone();
                    let next_ref = &next_idx;
                    let cancel_ref = &cancel;
                    s.spawn(move || loop {
                        if cancel_ref.load(Ordering::Acquire) {
                            break;
                        }
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= tasks.len() {
                            break;
                        }
                        let task = &tasks[idx];
                        let tmp = unique_gsync_tmp_near(&task.abs, "gsync");
                        let outcome = match worker.download_to_tmp(&task.rf.id, &tmp) {
                            Ok(()) => match md5_of_file(&tmp) {
                                Ok(md5) => {
                                    let pb = page_base_for_file(&task.rel, &tmp);
                                    Ok((tmp, md5, pb))
                                }
                                Err(e) => {
                                    let _ = fs::remove_file(&tmp);
                                    Err(WorkerDriveError::Err(DriveError::Other(format!(
                                        "hash downloaded {}: {e}",
                                        task.rel
                                    ))))
                                }
                            },
                            Err(e) => {
                                let _ = fs::remove_file(&tmp);
                                Err(e)
                            }
                        };
                        if matches!(outcome, Err(WorkerDriveError::Err(_))) {
                            cancel_ref.store(true, Ordering::Release);
                        }
                        if tx_w.send(ParallelDownloadMsg { idx, outcome }).is_err() {
                            break;
                        }
                    });
                }
                drop(tx);

                for msg in rx {
                    let task = &tasks[msg.idx];
                    if first_err.is_some() {
                        if let Ok((tmp, _, _)) = msg.outcome {
                            let _ = fs::remove_file(&tmp);
                        }
                        continue;
                    }
                    match msg.outcome {
                        Ok((tmp, actual_md5, pb)) => {
                            let _tmp_guard = TempPath(tmp.clone());
                            match commit_tmp_gated_with(
                                o.gate,
                                &task.rel,
                                &tmp,
                                &task.abs,
                                &task.expected,
                            ) {
                                Ok(()) => {
                                    state.files.insert(
                                        task.rel.clone(),
                                        BaseEntry {
                                            md5: actual_md5,
                                            drive_id: task.rf.id.clone(),
                                            page: pb,
                                        },
                                    );
                                    res.downloaded += 1;
                                    completed_commits.push(msg.idx);
                                    let nb_name = nb_name_cached(nb_names, o.root, &task.rel);
                                    *dl_done = dl_done.saturating_add(1);
                                    *dl_total = (*dl_total).max(*dl_done);
                                    emit_progress(
                                        o,
                                        SyncPhase::Downloading,
                                        *dl_done,
                                        *dl_total,
                                        &nb_name,
                                    );
                                }
                                Err(err) => {
                                    cancel.store(true, Ordering::Release);
                                    first_err = Some(err);
                                }
                            }
                        }
                        Err(WorkerDriveError::Unauthorized) => {
                            unauthorized_indices.push(msg.idx);
                        }
                        Err(WorkerDriveError::Err(e)) => {
                            if matches!(e, DriveError::Timeout) {
                                timed_out_indices.push(msg.idx);
                            }
                            cancel.store(true, Ordering::Release);
                            first_err = Some(SyncErr::Drive(e));
                        }
                    }
                }
            });
        }
        for idx in completed_commits {
            self.drive.record_transfer_result(&tasks[idx].rel, true, false);
        }
        for idx in timed_out_indices {
            self.drive.record_transfer_result(&tasks[idx].rel, false, true);
        }
        if let Some(err) = first_err {
            return Err(err);
        }

        if !unauthorized_indices.is_empty() {
            unauthorized_indices.sort_unstable();
            self.drive.force_refresh_token()?;
            for idx in unauthorized_indices {
                self.apply_generic_action(
                    &tasks[idx].rel,
                    Action::Download,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    big_files_ok,
                    Some(next_conflict_pid),
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
            }
        }
        Ok(())
    }

    fn nb_parallel_uploads(
        &mut self,
        tasks: &mut [ParallelUploadTask],
        nb: &mut NotebookSync,
        big_files_ok: bool,
        next_conflict_pid: &mut u32,
    ) -> Result<(), SyncErr> {
        // Pre-create parent folders sequentially so concurrent uploads never create duplicate folders.
        let mut distinct_dirs: BTreeSet<String> = BTreeSet::new();
        for task in tasks.iter() {
            distinct_dirs.insert(task.dir.clone());
        }
        for dir in distinct_dirs {
            self.drive.ensure_folder(&dir)?;
        }
        for task in tasks.iter_mut() {
            task.parent_id = self
                .drive
                .folder_id_for(&task.dir)
                .ok_or_else(|| DriveError::Other(format!("missing folder id for {}", task.dir)))?
                .to_string();
        }

        let token = self.drive.ensure_access_token()?;
        let concurrency = self.effective_concurrency.min(tasks.len()).max(1);
        let mut unauthorized_indices: Vec<usize> = Vec::new();
        let mut serial_fallbacks: Vec<(usize, Option<RemoteFile>)> = Vec::new();
        let mut uploaded_records: Vec<(usize, RemoteFile, Option<String>)> = Vec::new();
        let mut timed_out_indices: Vec<usize> = Vec::new();
        let mut first_err: Option<SyncErr> = None;

        {
            let worker = self.drive.worker(&token);
            let o = self.o;
            let state = &mut *self.state;
            let remote = &mut *self.remote;
            let res = &mut *self.res;
            let ul_done = &mut self.ul_done;
            let ul_total = &mut self.ul_total;
            let nb_names = &mut self.nb_names;
            let tasks_ref: &[ParallelUploadTask] = tasks;
            let next_idx = AtomicUsize::new(0);
            let cancel = AtomicBool::new(false);
            let (tx, rx) = mpsc::channel::<ParallelUploadMsg>();

            std::thread::scope(|s| {
                for _ in 0..concurrency {
                    let tx_w = tx.clone();
                    let next_ref = &next_idx;
                    let cancel_ref = &cancel;
                    s.spawn(move || loop {
                        if cancel_ref.load(Ordering::Acquire) {
                            break;
                        }
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= tasks_ref.len() {
                            break;
                        }
                        let task = &tasks_ref[idx];
                        let outcome = run_parallel_upload_task(&worker, task);
                        if matches!(outcome, ParallelUploadWorkerOutcome::Err(WorkerDriveError::Err(_)))
                        {
                            cancel_ref.store(true, Ordering::Release);
                        }
                        if tx_w.send(ParallelUploadMsg { idx, outcome }).is_err() {
                            break;
                        }
                    });
                }
                drop(tx);

                for msg in rx {
                    let task = &tasks_ref[msg.idx];
                    if first_err.is_some() {
                        continue;
                    }
                    match msg.outcome {
                        ParallelUploadWorkerOutcome::Clean {
                            rf,
                            parents,
                            pb,
                            created,
                        } => {
                            let pid = if created {
                                Some(task.parent_id.clone())
                            } else {
                                parents.into_iter().next()
                            };
                            remote.insert(task.rel.clone(), rf.clone());
                            state.files.insert(
                                task.rel.clone(),
                                BaseEntry {
                                    md5: rf.md5.clone(),
                                    drive_id: rf.id.clone(),
                                    page: pb,
                                },
                            );
                            res.uploaded += 1;
                            uploaded_records.push((msg.idx, rf, pid));
                            let nb_name = nb_name_cached(nb_names, o.root, &task.rel);
                            *ul_done = ul_done.saturating_add(1);
                            *ul_total = (*ul_total).max(*ul_done);
                            emit_progress(
                                o,
                                SyncPhase::Uploading,
                                *ul_done,
                                *ul_total,
                                &nb_name,
                            );
                        }
                        ParallelUploadWorkerOutcome::RemoteChanged { rf } => {
                            serial_fallbacks.push((msg.idx, Some(rf)));
                        }
                        ParallelUploadWorkerOutcome::NeedsSerial => {
                            serial_fallbacks.push((msg.idx, None));
                        }
                        ParallelUploadWorkerOutcome::Err(WorkerDriveError::Unauthorized) => {
                            unauthorized_indices.push(msg.idx);
                        }
                        ParallelUploadWorkerOutcome::Err(WorkerDriveError::Err(e)) => {
                            if matches!(e, DriveError::Timeout) {
                                timed_out_indices.push(msg.idx);
                            }
                            cancel.store(true, Ordering::Release);
                            first_err = Some(SyncErr::Drive(e));
                        }
                    }
                }
            });
        }

        for (idx, rf, pid) in uploaded_records {
            self.drive
                .record_uploaded_file(&tasks[idx].rel, &rf, pid.as_deref());
            self.drive.record_transfer_result(&tasks[idx].rel, true, false);
        }
        for idx in timed_out_indices {
            self.drive.record_transfer_result(&tasks[idx].rel, false, true);
        }

        if let Some(err) = first_err {
            return Err(err);
        }

        if !unauthorized_indices.is_empty() {
            unauthorized_indices.sort_unstable();
            self.drive.force_refresh_token()?;
            for idx in unauthorized_indices {
                self.apply_generic_action(
                    &tasks[idx].rel,
                    Action::Upload,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    big_files_ok,
                    Some(next_conflict_pid),
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
            }
        }

        serial_fallbacks.sort_by_key(|(idx, _)| *idx);
        for (idx, raced_rf) in serial_fallbacks {
            let task = &tasks[idx];
            if let Some(rf) = raced_rf {
                let base_pb = self.state.files.get(&task.rel).and_then(|b| b.page.clone());
                let outcome = self.upload_verified(
                    &task.rel,
                    &task.abs,
                    Some(&rf.id),
                    None,
                    base_pb.as_ref(),
                    None,
                    None,
                    None,
                    Some(next_conflict_pid),
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
                self.record_upload_outcome(
                    &task.rel,
                    &task.abs,
                    outcome,
                    false,
                    Some(&mut nb.created_conflicts),
                );
            } else {
                self.apply_generic_action(
                    &task.rel,
                    Action::Upload,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    big_files_ok,
                    Some(next_conflict_pid),
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    Some(&mut nb.deferred_conflicts),
                )?;
            }
        }
        Ok(())
    }

    /// Step C: Commit non-`nav.ini` list files (`links.ini`, `weblinks.ini`, `doclinks.ini`,
    /// `bg/pages.ini`, `bg/index.ini`, `erased.txt`), then `nav.ini` (including any conflict
    /// sections queued by Step B).
    fn nb_step_list_files(
        &mut self,
        nb: &mut NotebookSync,
        big_files_ok: bool,
    ) -> Result<(), SyncErr> {
        let actions = nb.actions.clone();
        for (rel, action) in &actions {
            if rel == &nb.ini_rel
                || rel == &nb.nav_rel
                || !is_list_file(rel)
                || *action == Action::TrashLocal
            {
                continue;
            }
            self.apply_generic_action(
                rel,
                *action,
                &nb.local,
                &nb.local_snaps,
                &nb.skipped,
                big_files_ok,
                None,
                &mut nb.created_conflicts,
                nb.remote_ini_cache.as_deref(),
                None,
            )?;
        }

        // Now handle nav.ini (merging/downloading + appending any conflict copy sections).
        let title = format_conflict_nav_title(self.o.device);
        let has_conflicts = !nb.deferred_conflicts.is_empty();
        let append_conflicts = |base: &str, dcs: &[DeferredConflict]| -> String {
            let mut text = base.to_string();
            for dc in dcs {
                text = append_nav_section(&text, dc.new_pid, &title);
            }
            text
        };

        match nb.action_for(&nb.nav_rel) {
            Some(Action::Download) => {
                if let Some(rf) = self.remote.get(&nb.nav_rel).cloned() {
                    let nav_expected = nb.expected_from_scan(&nb.nav_rel);
                    if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                        self.record_deferred(&nb.nav_rel);
                    } else if has_conflicts {
                        let remote_bytes = self.download_to_vec(&rf.id)?;
                        let base_text = String::from_utf8_lossy(&remote_bytes);
                        let updated = append_conflicts(&base_text, &nb.deferred_conflicts);
                        let nav_abs = nb.dir.join("nav.ini");
                        self.write_atomic_gated(
                            &nb.nav_rel,
                            &nav_abs,
                            updated.as_bytes(),
                            &nav_expected,
                            &format!("write conflict {}", nb.nav_rel),
                        )?;
                        nb.nav_needs_upload = true;
                    } else {
                        let nav_abs = nb.dir.join("nav.ini");
                        self.download_gated(&nb.nav_rel, &rf.id, &nav_abs, &nav_expected)?;
                        let actual_md5 = md5_of_file(&nav_abs).map_err(|e| {
                            DriveError::Other(format!("hash downloaded {}: {e}", nb.nav_rel))
                        })?;
                        self.state.files.insert(
                            nb.nav_rel.clone(),
                            BaseEntry {
                                md5: actual_md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.downloaded += 1;
                        self.report_download_done(&nb.nav_rel);
                    }
                }
            }
            Some(Action::Merge) if !self.o.scope.notebooks.receive => {
                nb.nav_needs_upload = true;
            }
            Some(Action::Merge) if !self.o.scope.notebooks.send => {
                if let Some(rf) = self.remote.get(&nb.nav_rel).cloned() {
                    let abs = nb.dir.join("nav.ini");
                    let (local_bytes, local_snap) = read_local_with_snap(&abs).map_err(|e| {
                        DriveError::Other(format!("read local {}: {e}", nb.nav_rel))
                    })?;
                    let remote_bytes = self.download_to_vec(&rf.id)?;
                    let r_md5 = md5_of(&remote_bytes);
                    if local_bytes != remote_bytes {
                        self.write_non_page_conflict_gated(
                            &nb.nav_rel,
                            &abs,
                            &local_bytes,
                            Some(&local_snap),
                            &format!("conflict copy {}", nb.nav_rel),
                        )?;
                        self.write_atomic_gated(
                            &nb.nav_rel,
                            &abs,
                            &remote_bytes,
                            &local_snap,
                            &format!("write remote {}", nb.nav_rel),
                        )?;
                        self.record_conflict(Some(&nb.id));
                    }
                    self.state.files.insert(
                        nb.nav_rel.clone(),
                        BaseEntry {
                            md5: r_md5,
                            drive_id: rf.id,
                            page: None,
                        },
                    );
                }
            }
            Some(Action::Merge) => {
                if let Some(rf) = self.remote.get(&nb.nav_rel).cloned() {
                    let abs = nb.dir.join("nav.ini");
                    let (local_bytes, local_snap) = read_local_with_snap(&abs).map_err(|e| {
                        DriveError::Other(format!("read local {}: {e}", nb.nav_rel))
                    })?;
                    let remote_bytes = self.download_to_vec(&rf.id)?;
                    let r_md5 = md5_of(&remote_bytes);
                    if let Some(entry) = self.remote.get_mut(&nb.nav_rel) {
                        entry.md5 = r_md5.clone();
                    }
                    if let (Ok(lt), Ok(rt)) =
                        (std::str::from_utf8(&local_bytes), std::str::from_utf8(&remote_bytes))
                    {
                        let mut merged = self.merge_list(&nb.nav_rel, &rf.id, lt, rt);
                        if has_conflicts {
                            merged = append_conflicts(&merged, &nb.deferred_conflicts);
                        }
                        self.write_atomic_gated(
                            &nb.nav_rel,
                            &abs,
                            merged.as_bytes(),
                            &local_snap,
                            &format!("write merged {}", nb.nav_rel),
                        )?;
                        nb.nav_needs_upload = true;
                        nb.nav_was_merged = true;
                    } else {
                        self.write_non_page_conflict_gated(
                            &nb.nav_rel,
                            &abs,
                            &local_bytes,
                            Some(&local_snap),
                            &format!("conflict copy {}", nb.nav_rel),
                        )?;
                        if has_conflicts {
                            let base_text = String::from_utf8_lossy(&remote_bytes);
                            let updated = append_conflicts(&base_text, &nb.deferred_conflicts);
                            self.write_atomic_gated(
                                &nb.nav_rel,
                                &abs,
                                updated.as_bytes(),
                                &local_snap,
                                &format!("write conflict {}", nb.nav_rel),
                            )?;
                            nb.nav_needs_upload = true;
                        } else {
                            self.write_atomic_gated(
                                &nb.nav_rel,
                                &abs,
                                &remote_bytes,
                                &local_snap,
                                &format!("write remote {}", nb.nav_rel),
                            )?;
                            self.state.files.insert(
                                nb.nav_rel.clone(),
                                BaseEntry {
                                    md5: r_md5,
                                    drive_id: rf.id,
                                    page: None,
                                },
                            );
                        }
                        self.record_conflict(Some(&nb.id));
                    }
                }
            }
            Some(Action::Upload) => {
                if has_conflicts {
                    let nav_abs = nb.dir.join("nav.ini");
                    let (nav_text, nav_snap) = read_optional_string_with_snap(&nav_abs)
                        .map_err(|e| {
                            DriveError::Other(format!(
                                "read nav.ini for conflict copy in {}: {e}",
                                nb.id
                            ))
                        })?;
                    let updated = append_conflicts(&nav_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.nav_rel,
                        &nav_abs,
                        updated.as_bytes(),
                        &nav_snap,
                        "write conflict nav.ini",
                    )?;
                }
                nb.nav_needs_upload = true;
            }
            Some(Action::Noop) => {
                if has_conflicts {
                    let nav_abs = nb.dir.join("nav.ini");
                    let (nav_text, nav_snap) = read_optional_string_with_snap(&nav_abs)
                        .map_err(|e| {
                            DriveError::Other(format!(
                                "read nav.ini for conflict copy in {}: {e}",
                                nb.id
                            ))
                        })?;
                    let updated = append_conflicts(&nav_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.nav_rel,
                        &nav_abs,
                        updated.as_bytes(),
                        &nav_snap,
                        "write conflict nav.ini",
                    )?;
                    nb.nav_needs_upload = true;
                } else {
                    self.reconcile_noop(&nb.nav_rel, &nb.local, &nb.skipped);
                }
            }
            Some(Action::ForgetBase) => {
                self.state.files.remove(&nb.nav_rel);
                if has_conflicts {
                    let nav_abs = nb.dir.join("nav.ini");
                    let nav_expected = nb.expected_from_scan(&nb.nav_rel);
                    let updated = append_conflicts("", &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.nav_rel,
                        &nav_abs,
                        updated.as_bytes(),
                        &nav_expected,
                        "write conflict nav.ini",
                    )?;
                    nb.nav_needs_upload = true;
                }
            }
            Some(Action::TrashLocal) | Some(Action::TrashRemote) | None => {
                if has_conflicts {
                    let nav_abs = nb.dir.join("nav.ini");
                    let (nav_text, nav_snap) = read_optional_string_with_snap(&nav_abs)
                        .map_err(|e| {
                            DriveError::Other(format!(
                                "read nav.ini for conflict copy in {}: {e}",
                                nb.id
                            ))
                        })?;
                    let updated = append_conflicts(&nav_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.nav_rel,
                        &nav_abs,
                        updated.as_bytes(),
                        &nav_snap,
                        "write conflict nav.ini",
                    )?;
                    nb.nav_needs_upload = true;
                }
            }
        }
        Ok(())
    }

    /// Step D: Commit `notebook.ini` AFTER all page/content files and list files have committed.
    /// Applies any conflict-copy page insertions queued by Step B before writing.
    fn nb_commit_notebook_ini(&mut self, nb: &mut NotebookSync) -> Result<(), SyncErr> {
        let has_conflicts = !nb.deferred_conflicts.is_empty();
        let insert_conflicts = |base: &str, dcs: &[DeferredConflict]| -> String {
            let mut text = base.to_string();
            for dc in dcs {
                text = insert_page_in_notebook_ini(&text, dc.orig_pid, dc.new_pid);
            }
            text
        };
        let ini_abs = nb.dir.join("notebook.ini");

        match std::mem::replace(&mut nb.planned_ini, PlannedIni::None) {
            PlannedIni::Merge {
                final_text,
                removed_pages,
                local_snap,
            } => {
                let text = if has_conflicts {
                    insert_conflicts(&final_text, &nb.deferred_conflicts)
                } else {
                    final_text
                };
                self.write_atomic_gated(
                    &nb.ini_rel,
                    &ini_abs,
                    text.as_bytes(),
                    &local_snap,
                    "write merged notebook.ini",
                )?;
                for pid in removed_pages {
                    nb.removed_pages_by_ini.insert(pid);
                }
                nb.ini_needs_upload = true;
                nb.ini_was_merged = true;
            }
            PlannedIni::ReceiveOnlyMerge(rf) => {
                let (local_bytes, local_snap) = read_local_with_snap(&ini_abs).map_err(|e| {
                    DriveError::Other(format!("read local {}: {e}", nb.ini_rel))
                })?;
                let remote_bytes = if let Some(ref cached) = nb.remote_ini_cache {
                    cached.as_bytes().to_vec()
                } else {
                    self.download_to_vec(&rf.id)?
                };
                let r_md5 = md5_of(&remote_bytes);
                if local_bytes != remote_bytes {
                    self.write_non_page_conflict_gated(
                        &nb.ini_rel,
                        &ini_abs,
                        &local_bytes,
                        Some(&local_snap),
                        &format!("write conflict copy for {}", nb.ini_rel),
                    )?;
                    self.write_atomic_gated(
                        &nb.ini_rel,
                        &ini_abs,
                        &remote_bytes,
                        &local_snap,
                        &format!("write remote {}", nb.ini_rel),
                    )?;
                    self.record_conflict(Some(&nb.id));
                }
                self.state.files.insert(
                    nb.ini_rel.clone(),
                    BaseEntry {
                        md5: r_md5,
                        drive_id: rf.id,
                        page: None,
                    },
                );
                self.nb_names.remove(&nb.id);
            }
            PlannedIni::Download(rf) => {
                let ini_expected = nb.expected_from_scan(&nb.ini_rel);
                if has_conflicts {
                    let remote_text = if let Some(ref cached) = nb.remote_ini_cache {
                        cached.clone()
                    } else {
                        let bytes = self.download_to_vec(&rf.id)?;
                        String::from_utf8(bytes).map_err(|e| {
                            DriveError::Other(format!("remote notebook.ini invalid UTF-8: {e}"))
                        })?
                    };
                    let text = insert_conflicts(&remote_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.ini_rel,
                        &ini_abs,
                        text.as_bytes(),
                        &ini_expected,
                        "write conflict notebook.ini",
                    )?;
                    nb.ini_needs_upload = true;
                } else {
                    let actual_md5 = if let Some(ref cached) = nb.remote_ini_cache {
                        self.write_atomic_gated(
                            &nb.ini_rel,
                            &ini_abs,
                            cached.as_bytes(),
                            &ini_expected,
                            &format!("write downloaded {}", nb.ini_rel),
                        )?;
                        md5_of(cached.as_bytes())
                    } else {
                        self.download_gated(&nb.ini_rel, &rf.id, &ini_abs, &ini_expected)?;
                        md5_of_file(&ini_abs).map_err(|e| {
                            DriveError::Other(format!("hash downloaded {}: {e}", nb.ini_rel))
                        })?
                    };
                    self.state.files.insert(
                        nb.ini_rel.clone(),
                        BaseEntry {
                            md5: actual_md5,
                            drive_id: rf.id,
                            page: None,
                        },
                    );
                    self.res.downloaded += 1;
                    self.nb_names.remove(&nb.id);
                    self.report_download_done(&nb.ini_rel);
                }
            }
            PlannedIni::Upload => {
                if has_conflicts {
                    let (ini_text, ini_snap) = read_notebook_ini_checked_with_snap(&ini_abs)
                        .map_err(|e| {
                            DriveError::Other(format!(
                                "read notebook.ini for conflict copy in {}: {e}",
                                nb.id
                            ))
                        })?;
                    let updated = insert_conflicts(&ini_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.ini_rel,
                        &ini_abs,
                        updated.as_bytes(),
                        &ini_snap,
                        "write conflict notebook.ini",
                    )?;
                }
                nb.ini_needs_upload = true;
            }
            PlannedIni::Noop => {
                if has_conflicts {
                    let (ini_text, ini_snap) = read_notebook_ini_checked_with_snap(&ini_abs)
                        .map_err(|e| {
                            DriveError::Other(format!(
                                "read notebook.ini for conflict copy in {}: {e}",
                                nb.id
                            ))
                        })?;
                    let updated = insert_conflicts(&ini_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.ini_rel,
                        &ini_abs,
                        updated.as_bytes(),
                        &ini_snap,
                        "write conflict notebook.ini",
                    )?;
                    nb.ini_needs_upload = true;
                } else {
                    self.reconcile_noop(&nb.ini_rel, &nb.local, &nb.skipped);
                }
            }
            PlannedIni::TrashLocal => {
                let ini_expected = nb.expected_from_scan(&nb.ini_rel);
                self.trash_local_file_checked(
                    &nb.ini_rel,
                    &ini_expected,
                    &format!("trash local {}", nb.ini_rel),
                )?;
                self.state.files.remove(&nb.ini_rel);
                self.res.trashed += 1;
            }
            PlannedIni::TrashRemote => {
                if let Some(rf) = self.remote.get(&nb.ini_rel).cloned() {
                    self.drive.move_to_trash(&nb.ini_rel, &rf.id, self.o.today)?;
                    self.remote.remove(&nb.ini_rel);
                }
                self.state.files.remove(&nb.ini_rel);
                self.res.trashed += 1;
            }
            PlannedIni::ForgetBase => {
                self.state.files.remove(&nb.ini_rel);
            }
            PlannedIni::None => {
                if has_conflicts {
                    let (ini_text, ini_snap) = read_notebook_ini_checked_with_snap(&ini_abs)
                        .map_err(|e| {
                            DriveError::Other(format!(
                                "read notebook.ini for conflict copy in {}: {e}",
                                nb.id
                            ))
                        })?;
                    let updated = insert_conflicts(&ini_text, &nb.deferred_conflicts);
                    self.write_atomic_gated(
                        &nb.ini_rel,
                        &ini_abs,
                        updated.as_bytes(),
                        &ini_snap,
                        "write conflict notebook.ini",
                    )?;
                    nb.ini_needs_upload = true;
                }
            }
        }
        Ok(())
    }

    /// Step D2: Now that every conflict copy `p<new>` is on disk and registered in both
    /// `notebook.ini` and `nav.ini`, overwrite `p<orig>` with the remote bytes and upload `p<new>`.
    fn nb_finish_deferred_conflicts(&mut self, nb: &mut NotebookSync) -> Result<(), SyncErr> {
        let dcs = std::mem::take(&mut nb.deferred_conflicts);
        if dcs.is_empty() {
            return Ok(());
        }
        for dc in dcs {
            let orig_rel = format!("notebooks/{}/p{}.qpg", nb.id, dc.orig_pid);
            let new_rel = format!("notebooks/{}/p{}.qpg", nb.id, dc.new_pid);
            let orig_abs = self.o.root.join(&orig_rel);
            let new_abs = self.o.root.join(&new_rel);

            self.write_atomic_gated(
                &orig_rel,
                &orig_abs,
                &dc.remote_bytes,
                &dc.orig_expected,
                &format!("write remote page {orig_rel}"),
            )?;
            let orig_md5 = md5_of(&dc.remote_bytes);
            let orig_pb = page_base(&dc.remote_bytes);
            let mut orig_rf = dc.remote_rf.clone();
            orig_rf.md5 = orig_md5.clone();
            self.remote.insert(orig_rel.clone(), orig_rf);
            self.state.files.insert(
                orig_rel,
                BaseEntry {
                    md5: orig_md5,
                    drive_id: dc.remote_rf.id.clone(),
                    page: orig_pb,
                },
            );

            let new_rf = self.drive.upload(&new_rel, &new_abs, None)?;
            let new_st = self.drive.stat(&new_rf.id)?;
            let new_pb = page_base(&dc.local_bytes);
            self.remote.insert(new_rel.clone(), new_st.clone());
            self.state.files.insert(
                new_rel,
                BaseEntry {
                    md5: new_st.md5,
                    drive_id: new_st.id,
                    page: new_pb,
                },
            );
        }
        nb.ini_needs_upload = true;
        nb.nav_needs_upload = true;
        Ok(())
    }

    /// Step E0: Trash local files removed remotely AFTER `notebook.ini` has been updated so no
    /// listed page is ever removed before `notebook.ini` stops listing it.
    fn nb_step_local_trash(&mut self, nb: &mut NotebookSync) -> Result<(), SyncErr> {
        let nb_policy = self.o.scope.notebooks;
        if nb_policy.receive {
            let actions = nb.actions.clone();
            for (rel, action) in &actions {
                if *action != Action::TrashLocal || rel == &nb.ini_rel || rel == &nb.nav_rel {
                    continue;
                }
                self.apply_generic_action(
                    rel,
                    *action,
                    &nb.local,
                    &nb.local_snaps,
                    &nb.skipped,
                    true,
                    None,
                    &mut nb.created_conflicts,
                    nb.remote_ini_cache.as_deref(),
                    None,
                )?;
            }
        }

        if nb.created_conflicts.is_empty() {
            match nb.action_for(&nb.nav_rel) {
                Some(Action::TrashLocal) if nb_policy.receive => {
                    let nav_expected = nb.expected_from_scan(&nb.nav_rel);
                    self.trash_local_file_checked(
                        &nb.nav_rel,
                        &nav_expected,
                        &format!("trash local {}", nb.nav_rel),
                    )?;
                    self.state.files.remove(&nb.nav_rel);
                    self.res.trashed += 1;
                }
                Some(Action::TrashRemote) if nb_policy.send => {
                    if let Some(rf) = self.remote.get(&nb.nav_rel).cloned() {
                        self.drive.move_to_trash(&nb.nav_rel, &rf.id, self.o.today)?;
                        self.remote.remove(&nb.nav_rel);
                    }
                    self.state.files.remove(&nb.nav_rel);
                    self.res.trashed += 1;
                }
                _ => {}
            }
        }

        if nb_policy.receive {
            for &pid in &nb.removed_pages_by_ini {
                let p_rel = format!("notebooks/{}/p{pid}.qpg", nb.id);
                let p_abs = self.o.root.join(&p_rel);
                if p_abs.exists() {
                    let was_edited_locally =
                        match (nb.local.get(&p_rel), self.state.files.get(&p_rel)) {
                            (Some(l), Some(b)) => !l.md5.eq_ignore_ascii_case(&b.md5),
                            _ => false,
                        };
                    if !was_edited_locally {
                        let p_expected = nb.expected_from_scan(&p_rel);
                        self.trash_local_file_checked(
                            &p_rel,
                            &p_expected,
                            &format!("trash removed page {p_rel}"),
                        )?;
                        self.state.files.remove(&p_rel);
                        self.res.trashed += 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// Step E: Upload `nav.ini` and `notebook.ini` last (after all pages exist on Drive).
    fn nb_step_upload_meta(&mut self, nb: &NotebookSync) -> Result<(), SyncErr> {
        if !self.o.scope.notebooks.send {
            return Ok(());
        }
        if nb.nav_needs_upload {
            let nav_abs = nb.dir.join("nav.ini");
            self.upload_meta_file(&nb.nav_rel, &nav_abs, nb.nav_was_merged, None, None, None)?;
        }
        if nb.ini_needs_upload {
            let ini_abs = nb.dir.join("notebook.ini");
            self.upload_meta_file(
                &nb.ini_rel,
                &ini_abs,
                nb.ini_was_merged,
                Some(&nb.id),
                Some(&nb.local),
                Some(&nb.created_conflicts),
            )?;
        }
        Ok(())
    }

    fn sync_notebook(
        &mut self,
        nb_id: &str,
        initial_actions: Vec<(String, Action)>,
        local_all: &BTreeMap<String, FileSig>,
        snaps_all: &BTreeMap<String, ExpectedLocal>,
        skipped_all: &[String],
        big_files_ok: bool,
    ) -> Result<(), SyncErr> {
        // Whole-notebook remote delete -> move entire notebook folder to root/trash/<id>-<time>.
        if self.o.scope.notebooks.receive
            && initial_actions
                .iter()
                .any(|(_, a)| *a == Action::TrashLocal)
            && initial_actions
                .iter()
                .all(|(_, a)| matches!(a, Action::TrashLocal | Action::ForgetBase))
            && !initial_actions
                .iter()
                .any(|(rel, a)| *a == Action::ForgetBase && local_all.contains_key(rel))
        {
            let prefix = format!("notebooks/{nb_id}/");
            let nb_snaps: BTreeMap<String, ExpectedLocal> = snaps_all
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            match trash_local_notebook_gated(self.o.root, nb_id, &nb_snaps, self.o.gate)
                .map_err(|e| DriveError::Other(format!("trash local notebook {nb_id}: {e}")))?
            {
                GateCommit::Committed => {}
                GateCommit::Busy => return Err(SyncErr::Busy),
                GateCommit::Changed => return Err(SyncErr::Changed),
            }
            self.state.files.retain(|k, _| !k.starts_with(&prefix));
            self.res.trashed += 1;
            return Ok(());
        }

        let mut nb = NotebookSync::new(
            self.o.root,
            nb_id,
            initial_actions,
            local_all,
            snaps_all,
            skipped_all,
        );

        if !self.nb_step_renumber_clashes(&mut nb)? {
            return Ok(());
        }
        // After renumbering, which plans the actions anew.
        self.nb_step_revive_if_edited(&mut nb);
        if !self.nb_plan_notebook_ini(&mut nb)? {
            return Ok(());
        }
        self.nb_step_content_files(&mut nb, big_files_ok)?;
        self.nb_step_list_files(&mut nb, big_files_ok)?;
        self.nb_commit_notebook_ini(&mut nb)?;
        self.nb_finish_deferred_conflicts(&mut nb)?;
        self.nb_step_local_trash(&mut nb)?;
        self.nb_step_upload_meta(&nb)?;
        Ok(())
    }
}

struct NotebookSync {
    id: String,
    dir: PathBuf,
    ini_rel: String,
    nav_rel: String,
    prefix: String,
    local: BTreeMap<String, FileSig>,
    local_snaps: BTreeMap<String, ExpectedLocal>,
    skipped: Vec<String>,
    actions: Vec<(String, Action)>,
    planned_ini: PlannedIni,
    ini_needs_upload: bool,
    ini_was_merged: bool,
    nav_needs_upload: bool,
    nav_was_merged: bool,
    removed_pages_by_ini: BTreeSet<u32>,
    created_conflicts: BTreeSet<u32>,
    deferred_conflicts: Vec<DeferredConflict>,
    remote_ini_cache: Option<String>,
}

impl NotebookSync {
    fn new(
        root: &Path,
        nb_id: &str,
        actions: Vec<(String, Action)>,
        local_all: &BTreeMap<String, FileSig>,
        snaps_all: &BTreeMap<String, ExpectedLocal>,
        skipped_all: &[String],
    ) -> Self {
        let prefix = format!("notebooks/{nb_id}/");
        let local = local_all
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let local_snaps = snaps_all
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let skipped = skipped_all
            .iter()
            .filter(|s| s.starts_with(&prefix) || *s == "notebooks/")
            .cloned()
            .collect();
        Self {
            id: nb_id.to_string(),
            dir: root.join("notebooks").join(nb_id),
            ini_rel: format!("notebooks/{nb_id}/notebook.ini"),
            nav_rel: format!("notebooks/{nb_id}/nav.ini"),
            prefix,
            local,
            local_snaps,
            skipped,
            actions,
            planned_ini: PlannedIni::None,
            ini_needs_upload: false,
            ini_was_merged: false,
            nav_needs_upload: false,
            nav_was_merged: false,
            removed_pages_by_ini: BTreeSet::new(),
            created_conflicts: BTreeSet::new(),
            deferred_conflicts: Vec::new(),
            remote_ini_cache: None,
        }
    }

    fn action_for(&self, rel: &str) -> Option<Action> {
        self.actions
            .iter()
            .find(|(r, _)| r == rel)
            .map(|(_, a)| *a)
    }

    fn expected_from_scan(&self, rel: &str) -> ExpectedLocal {
        expected_from_scan(&self.local_snaps, rel)
    }
}

fn forget_md5(state_dir: &Path, prefix: &str) {
    let mut cache = Md5Cache::load(state_dir);
    cache.forget(prefix);
    if let Err(e) = cache.save(state_dir) {
        qlog_str(&format!("gsync: cannot save the md5 cache: {e}"));
    }
}

/// Keeps the text of each in-step list file under `prefix` ("" for the two root files), for the
/// next three-way merge. Called wherever the state is saved.
fn keep_list_bases(o: &RunOpts, state: &SyncState, prefix: &str) {
    for (rel, base) in &state.files {
        let wanted = if prefix.is_empty() {
            !rel.contains('/')
        } else {
            rel.starts_with(prefix)
        };
        if wanted && is_list_file(rel) {
            if let Err(e) = store_base_text(o.state_dir, o.root, rel, &base.md5) {
                qlog_str(&format!("gsync: cannot keep the base of {rel}: {e}"));
            }
        }
    }
}

fn commit_tmp_gated_with(
    gate: Option<&dyn WriteGate>,
    rel: &str,
    tmp: &Path,
    abs: &Path,
    expected: &ExpectedLocal,
) -> Result<(), SyncErr> {
    let mut changed = false;
    let mut do_rename = || -> io::Result<()> {
        if !local_matches_expected(abs, expected)? {
            changed = true;
            return Ok(());
        }
        fs::rename(tmp, abs)?;
        if let Some(parent) = abs.parent() {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    };
    let committed = match (notebook_id_of(rel), gate) {
        (Some(nb_id), Some(g)) => g
            .write(nb_id, &mut do_rename)
            .map_err(|e| DriveError::Other(format!("commit downloaded {rel}: {e}")))?,
        _ => {
            do_rename()
                .map_err(|e| DriveError::Other(format!("commit downloaded {rel}: {e}")))?;
            true
        }
    };
    if !committed {
        return Err(SyncErr::Busy);
    }
    if changed {
        return Err(SyncErr::Changed);
    }
    Ok(())
}

fn nb_name_cached(nb_names: &mut BTreeMap<String, String>, root: &Path, rel: &str) -> String {
    let Some(nb_id) = notebook_id_of(rel) else {
        return String::new();
    };
    if let Some(cached) = nb_names.get(nb_id) {
        return cached.clone();
    }
    let name = notebook_display_name(root, nb_id);
    nb_names.insert(nb_id.to_string(), name.clone());
    name
}

struct ParallelDownloadTask {
    rel: String,
    abs: PathBuf,
    rf: RemoteFile,
    expected: ExpectedLocal,
}

struct ParallelDownloadMsg {
    idx: usize,
    outcome: Result<(PathBuf, String, Option<PageBase>), WorkerDriveError>,
}

struct ParallelUploadTask {
    rel: String,
    abs: PathBuf,
    dir: String,
    name: String,
    parent_id: String,
    existing: Option<String>,
    expected_md5: Option<String>,
    expected_parent: Option<String>,
}

enum ParallelUploadWorkerOutcome {
    Clean {
        rf: RemoteFile,
        parents: Vec<String>,
        pb: Option<PageBase>,
        created: bool,
    },
    RemoteChanged {
        rf: RemoteFile,
    },
    NeedsSerial,
    Err(WorkerDriveError),
}

struct ParallelUploadMsg {
    idx: usize,
    outcome: ParallelUploadWorkerOutcome,
}

fn run_parallel_upload_task(
    worker: &crate::gsync_drive::DriveWorker<'_>,
    task: &ParallelUploadTask,
) -> ParallelUploadWorkerOutcome {
    let sent_md5 = match md5_of_file(&task.abs) {
        Ok(m) => m,
        Err(e) => {
            return ParallelUploadWorkerOutcome::Err(WorkerDriveError::Err(DriveError::Other(
                format!("read {} for upload: {e}", task.rel),
            )));
        }
    };

    if let Some(ref ex_id) = task.existing {
        match worker.stat_meta(ex_id) {
            Ok(pre) => {
                let parent_ok = task
                    .expected_parent
                    .as_deref()
                    .is_none_or(|exp| pre.parents.iter().any(|p| p == exp));
                let md5_ok = task
                    .expected_md5
                    .as_deref()
                    .is_some_and(|exp| pre.file.md5.eq_ignore_ascii_case(exp));
                if pre.trashed || !parent_ok || !md5_ok {
                    return ParallelUploadWorkerOutcome::NeedsSerial;
                }
            }
            Err(WorkerDriveError::Err(DriveError::Http(404, _))) => {
                return ParallelUploadWorkerOutcome::NeedsSerial;
            }
            Err(e) => return ParallelUploadWorkerOutcome::Err(e),
        }
    }

    let created = task.existing.is_none();
    let (rf, uploaded_parents) = match worker.upload_file(
        &task.name,
        if created { Some(&task.parent_id) } else { None },
        task.existing.as_deref(),
        &task.abs,
    ) {
        Ok(pair) => pair,
        Err(e) => return ParallelUploadWorkerOutcome::Err(e),
    };

    let st_meta = match worker.stat_meta(&rf.id) {
        Ok(meta) => meta,
        Err(WorkerDriveError::Err(DriveError::Http(404, _))) => {
            return ParallelUploadWorkerOutcome::NeedsSerial;
        }
        Err(e) => return ParallelUploadWorkerOutcome::Err(e),
    };

    let expected_parent = if created {
        Some(task.parent_id.as_str())
    } else {
        task.expected_parent.as_deref()
    };
    let parent_ok = expected_parent.is_none_or(|exp| st_meta.parents.iter().any(|p| p == exp));
    if st_meta.trashed || !parent_ok {
        return ParallelUploadWorkerOutcome::NeedsSerial;
    }

    if rf.md5.eq_ignore_ascii_case(&sent_md5) && st_meta.file.md5.eq_ignore_ascii_case(&sent_md5) {
        let pb = page_base_for_file(&task.rel, &task.abs);
        ParallelUploadWorkerOutcome::Clean {
            rf: st_meta.file,
            parents: uploaded_parents,
            pb,
            created,
        }
    } else {
        ParallelUploadWorkerOutcome::RemoteChanged { rf: st_meta.file }
    }
}

struct PreparedRun {
    remote: BTreeMap<String, RemoteFile>,
    scan: crate::gsync_state::ScanResult,
    scan_snaps: BTreeMap<String, ExpectedLocal>,
    asides: Asides,
    slow: SlowFiles,
    planned: Vec<(String, Action)>,
    root_error: Option<DriveError>,
    candidate_token: String,
    diverged: bool,
}

struct ScanPlan {
    scan: crate::gsync_state::ScanResult,
    scan_snaps: BTreeMap<String, ExpectedLocal>,
    asides: Asides,
    planned: Vec<(String, Action)>,
    policy_diverged: bool,
}

fn scan_and_plan(
    o: &RunOpts,
    state: &mut SyncState,
    remote: &BTreeMap<String, RemoteFile>,
    mut asides: Asides,
) -> Result<ScanPlan, DriveError> {
    emit_progress(o, SyncPhase::ScanningLocal, 0, 0, "");
    let mut md5_cache = Md5Cache::load(o.state_dir);
    let scan = scan_local_scoped(o.root, &mut md5_cache, &o.scope)
        .map_err(|e| DriveError::Other(format!("scan_local: {e}")))?;
    qlog_str(&format!(
        "gsync: read {} of {} local files",
        md5_cache.hashed(),
        scan.files.len()
    ));
    if let Err(e) = md5_cache.save(o.state_dir) {
        qlog_str(&format!("gsync: cannot save the md5 cache: {e}"));
    }
    let scan_snaps = capture_scan_snaps(o.root, &scan.files);
    asides.answer_settled(o.root, state);
    let (mut planned, mut policy_diverged) =
        plan_scoped_ex(&scan.files, &scan.skipped, state, remote, &o.scope);
    asides.apply(&mut planned, state, remote);
    for (rel, act) in &mut planned {
        if let Some(cat) = category_of(rel) {
            let p = o.scope.policy(cat);
            if !p.receive && matches!(*act, Action::Download | Action::TrashLocal) {
                *act = Action::Noop;
                policy_diverged = true;
            }
            if !p.send && matches!(*act, Action::Upload | Action::TrashRemote) {
                *act = Action::Noop;
                policy_diverged = true;
            }
        }
    }
    Ok(ScanPlan {
        scan,
        scan_snaps,
        asides,
        planned,
        policy_diverged,
    })
}

pub fn sync_run(http: &dyn Http, creds: GoogleCreds, o: &RunOpts) -> RunResult {
    let mut res = RunResult::default();

    if let Some(wd) = http.work_dir() {
        sweep_temp(wd);
    }
    sweep_local_gsync_tmp(o.root, o.busy, o.gate, &o.scope);

    emit_progress(o, SyncPhase::CheckingDrive, 0, 0, "");

    let effective_concurrency = if o.concurrency == 0 {
        http.max_concurrency().max(1)
    } else {
        o.concurrency
    };

    let mut state = SyncState::load(o.state_dir);
    state.device = o.device.to_string();

    let mut drive = Drive::new(http, creds);

    // 1. Ensure `Grimoire Sync/` root folder exists.
    // With several folders of that name every device takes the oldest; one that had synced with
    // another moves over once, below.
    let root_id = match drive.ensure_root_with_cached(DRIVE_ROOT_NAME, Some(&state.folder_id)) {
        Ok(id) => id,
        Err(e) => {
            res.error = Some(e);
            return res;
        }
    };
    // Another folder id (another account or OAuth client, or the folder was removed) means the
    // saved base describes files that are not there: forget it, so that an empty or different
    // tree is never read as "everything was deleted".
    let replaced = !state.folder_id.is_empty() && state.folder_id != root_id;
    state.folder_id = root_id.clone();
    if replaced {
        qlog_str("gsync: the Drive folder changed; starting from no sync base");
        state.files.clear();
        state.clear_changes_token();
        if let Err(e) = state.save(o.state_dir) {
            res.error = Some(DriveError::Other(format!("save state: {e}")));
            return res;
        }
    }

    // Forget base entries for any disabled category before planning so re-enabling it later
    // after local deletes never trashes Drive's copies.
    prune_disabled_categories(&mut state, &o.scope);

    // 2. Fast incremental path via Google Drive `changes.list` when a valid changes_token,
    //    folder map, and hydration coverage for every enabled category are persisted.
    let mut prepared: Option<PreparedRun> = None;
    let fast_eligible = !state.changes_token.is_empty()
        && !replaced
        && o.only.is_none()
        && !state.has_unloadable()
        && has_all_parent_folders(&state)
        && all_enabled_hydrated(&state, &o.scope);

    if fast_eligible {
        match drive.list_changes(&state.changes_token) {
            Ok(change_list) => {
                let delta_outcome = match try_apply_changes_delta(
                    &mut drive,
                    &root_id,
                    &state,
                    &change_list.changes,
                    &o.scope,
                ) {
                    Ok(out) => out,
                    Err(e) => {
                        res.error = Some(e);
                        return res;
                    }
                };

                match delta_outcome {
                    DeltaOutcome::Fallback(reason) => {
                        qlog_str(&format!(
                            "gsync: incremental fallback to full listing ({reason})"
                        ));
                    }
                    DeltaOutcome::Applied(delta) => {
                        let asides = Asides::load(o.root, o.state_dir);
                        let slow = SlowFiles::load(o.state_dir);
                        let ScanPlan {
                            scan,
                            scan_snaps,
                            mut asides,
                            planned,
                            policy_diverged,
                        } = match scan_and_plan(o, &mut state, &delta.remote, asides) {
                            Ok(sp) => sp,
                            Err(e) => {
                                res.error = Some(e);
                                return res;
                            }
                        };

                        let needs_full_for_unknown_size = planned.iter().any(|(rel, a)| {
                            matches!(a, Action::Download | Action::Merge)
                                && !delta.known_sizes.contains(rel)
                        });

                        if needs_full_for_unknown_size {
                            qlog_str(
                                "gsync: incremental fallback to full listing (unknown remote size / aside)",
                            );
                        } else {
                            let has_work = planned.iter().any(|(_, a)| *a != Action::Noop)
                                || state
                                    .files
                                    .iter()
                                    .any(|(rel, b)| page_id_of(rel).is_some() && b.page.is_none());
                            let any_nb_busy = planned.iter().any(|(rel, _)| {
                                notebook_id_of(rel).is_some_and(|nb_id| {
                                    o.busy.iter().any(|b| b == nb_id)
                                        || o.gate.is_some_and(|g| g.is_busy(nb_id))
                                })
                            });

                            if !has_work
                                && !policy_diverged
                                && !any_nb_busy
                                && scan.skipped.is_empty()
                                && slow.is_empty()
                            {
                                qlog_str(&format!(
                                    "gsync: incremental fast path (0 work, {} raw change(s))",
                                    change_list.changes.len()
                                ));
                                emit_progress(o, SyncPhase::Finalizing, 0, 0, "");
                                keep_list_bases(o, &state, "");
                                let nb_ids: BTreeSet<String> = state
                                    .files
                                    .keys()
                                    .filter_map(|rel| notebook_id_of(rel).map(str::to_string))
                                    .collect();
                                for nb_id in nb_ids {
                                    keep_list_bases(o, &state, &format!("notebooks/{nb_id}/"));
                                }
                                if !change_list.new_start_page_token.is_empty() {
                                    state.changes_token = change_list.new_start_page_token;
                                }
                                state.folders = delta.folders;
                                state.hydrated = o.scope.enabled_categories();
                                if let Err(e) = state.save(o.state_dir) {
                                    res.error =
                                        Some(DriveError::Other(format!("save state: {e}")));
                                }
                                asides.answer_settled(o.root, &state);
                                if let Err(e) = asides.save() {
                                    qlog_str(&format!(
                                        "gsync: cannot save the answered asides: {e}"
                                    ));
                                }
                                return res;
                            }

                            qlog_str(&format!(
                                "gsync: incremental delta fast path ({} remote change(s), {} new folder(s))",
                                delta.delta_changes, delta.new_subtrees
                            ));
                            drive.hydrate_from_remote(&root_id, &delta.folders, &delta.remote);
                            prepared = Some(PreparedRun {
                                remote: delta.remote,
                                scan,
                                scan_snaps,
                                asides,
                                slow,
                                planned,
                                root_error: None,
                                candidate_token: change_list.new_start_page_token,
                                diverged: policy_diverged,
                            });
                        }
                    }
                }
            }
            Err(DriveError::Http(400 | 404 | 410, _)) => {
                qlog_str("gsync: Drive changes token expired or invalid; falling back to full listing");
                state.clear_changes_token();
            }
            Err(e) => {
                res.error = Some(e);
                return res;
            }
        }
    }

    // 3. Full listing path when no fast path was taken (first run, structural fallback,
    //    expired token, `o.only`, unloadable state, or unanswered aside needing download/merge).
    let PreparedRun {
        mut remote,
        scan,
        scan_snaps,
        mut asides,
        slow,
        planned,
        mut root_error,
        candidate_token,
        diverged,
    } = match prepared {
        Some(p) => p,
        None => {
            // 3a. Sync version guard (`sync.ini`) — must run BEFORE any write!
            match drive.read_small(SYNC_INI_REL) {
                Ok(Some(bytes)) => match parse_sync_version(&bytes) {
                    Some(ver) if ver <= SYNC_VERSION => {}
                    _ => {
                        res.needs_update = true;
                        return res;
                    }
                },
                Ok(None) => {
                    let init = format!("sync_version={SYNC_VERSION}\n");
                    if let Err(e) = drive.write_small(SYNC_INI_REL, init.as_bytes()) {
                        res.error = Some(e);
                        return res;
                    }
                }
                Err(e) => {
                    res.error = Some(e);
                    return res;
                }
            }

            // 3b. Capture `startPageToken` BEFORE calling `list_tree` so no remote change
            //     occurring during or after listing can ever be skipped.
            let candidate_token = match drive.get_start_page_token() {
                Ok(tok) => tok,
                Err(e) if is_global(&e) => {
                    res.error = Some(e);
                    return res;
                }
                Err(e) => {
                    qlog_str(&format!("gsync: getStartPageToken ignored error: {e}"));
                    String::new()
                }
            };

            // 3c. List remote tree (bounded parallel BFS when concurrency > 1) and merge/preserve
            //     any duplicate Drive files before moving them to Drive trash.
            let progress_cb = o.progress;
            let list_cb = |done: u32, total: u32| {
                if let Some(cb) = progress_cb {
                    cb(&SyncProgress {
                        phase: SyncPhase::ListingDrive,
                        done,
                        total,
                        nb_name: String::new(),
                    });
                }
            };
            let mut remote = match drive.list_tree_ex(
                &root_id,
                effective_concurrency,
                progress_cb.map(|_| &list_cb as &(dyn Fn(u32, u32) + Sync)),
            ) {
                Ok(tree) => tree,
                Err(e) => {
                    res.error = Some(e);
                    return res;
                }
            };
            let duplicates: Vec<(String, String)> = drive.duplicates().to_vec();
            let asides = Asides::load(o.root, o.state_dir);
            let slow = SlowFiles::load(o.state_dir);
            // A root file's own failure does not hold up the notebooks; it is reported at the end.
            let mut root_error = None;
            let mut dup_diverged = false;
            if !duplicates.is_empty() {
                let mut ctx = SyncCtx {
                    drive: &mut drive,
                    state: &mut state,
                    remote: &mut remote,
                    o,
                    res: &mut res,
                    asides: &asides,
                    slow: &slow,
                    effective_concurrency,
                    dl_done: 0,
                    dl_total: 0,
                    ul_done: 0,
                    ul_total: 0,
                    nb_names: BTreeMap::new(),
                    state_diverged_from_remote: false,
                };
                let resolved = ctx.resolve_drive_duplicates(duplicates);
                ctx.save_slow();
                dup_diverged = ctx.state_diverged_from_remote;
                match resolved {
                    Ok(failed) => root_error = failed,
                    Err(e) => {
                        ctx.res.error = Some(e);
                        return res;
                    }
                }
            }

            let ScanPlan {
                scan,
                scan_snaps,
                asides,
                planned,
                policy_diverged,
            } = match scan_and_plan(o, &mut state, &remote, asides) {
                Ok(sp) => sp,
                Err(e) => {
                    res.error = Some(e);
                    return res;
                }
            };
            PreparedRun {
                remote,
                scan,
                scan_snaps,
                asides,
                slow,
                planned,
                root_error,
                candidate_token,
                diverged: dup_diverged || policy_diverged,
            }
        }
    };

    // 5. Partition planned actions into root-level files and per-notebook groups.
    let mut root_actions: Vec<(String, Action)> = Vec::new();
    let mut nb_groups: BTreeMap<String, Vec<(String, Action)>> = BTreeMap::new();
    for (rel, action) in planned {
        if let Some(nb_id) = notebook_id_of(&rel) {
            nb_groups
                .entry(nb_id.to_string())
                .or_default()
                .push((rel, action));
        } else {
            root_actions.push((rel, action));
        }
    }
    let (dl_total, ul_total) = count_planned_transfers(&root_actions, &nb_groups, o);

    // 6. Apply root-level files (unless `o.only` targets a single notebook).
    let state_diverged_from_remote;
    {
        let mut ctx = SyncCtx {
            drive: &mut drive,
            state: &mut state,
            remote: &mut remote,
            o,
            res: &mut res,
            asides: &asides,
            slow: &slow,
            effective_concurrency,
            dl_done: 0,
            dl_total,
            ul_done: 0,
            ul_total,
            nb_names: BTreeMap::new(),
            state_diverged_from_remote: diverged,
        };

        if o.only.is_none() {
            let mut unused_conflicts = BTreeSet::new();
            for (rel, action) in root_actions {
                let applied = ctx.apply_generic_action(
                    &rel,
                    action,
                    &scan.files,
                    &scan_snaps,
                    &scan.skipped,
                    o.big_files_ok,
                    None,
                    &mut unused_conflicts,
                    None,
                    None,
                );
                ctx.save_slow();
                // Changed here since the scan: left for the next run.
                if matches!(applied, Err(SyncErr::Changed)) {
                    qlog_str(&format!("gsync: {rel} changed on disk mid-run; skipping it"));
                    ctx.res.skipped_changed += 1;
                    forget_md5(o.state_dir, &rel);
                }
                if let Err(SyncErr::Drive(e)) = applied {
                    if is_global(&e) {
                        keep_list_bases(o, ctx.state, "");
                        ctx.res.error = Some(e);
                        let _ = ctx.state.save(o.state_dir);
                        return res;
                    }
                    qlog_str(&format!("gsync: {rel} failed: {e}"));
                    root_error.get_or_insert(e);
                }
            }
        }

        // 7. Apply per-notebook groups, re-checking busy via `o.busy` and `o.gate`, honoring `o.only`.
        for (nb_id, nb_actions) in nb_groups {
            if let Some(only_id) = o.only {
                if nb_id != only_id {
                    continue;
                }
            }
            if has_failed(ctx.res, &nb_id) {
                continue;
            }
            if ctx.is_nb_busy(&nb_id) {
                qlog_str(&format!("gsync: skip busy notebook {nb_id}"));
                ctx.res.skipped_busy += 1;
                continue;
            }
            let effective_big_ok = o.big_files_ok || o.only.is_some();
            let nb_res = ctx.sync_notebook(
                &nb_id,
                nb_actions,
                &scan.files,
                &scan_snaps,
                &scan.skipped,
                effective_big_ok,
            );
            ctx.save_slow();
            // Persist per-notebook progress immediately (resumable across interruptions).
            keep_list_bases(o, ctx.state, &format!("notebooks/{nb_id}/"));
            if let Err(io_err) = ctx.state.save_notebook(o.state_dir, &nb_id) {
                // The state directory is every notebook's: stop, with the sync error if any.
                qlog_str(&format!("gsync: save_notebook({nb_id}) failed: {io_err}"));
                ctx.res.error = Some(match nb_res {
                    Err(SyncErr::Drive(e)) => e,
                    _ => DriveError::Other(format!("save_notebook({nb_id}): {io_err}")),
                });
                return res;
            }
            match nb_res {
                Ok(()) => {}
                Err(SyncErr::Busy) => {
                    qlog_str(&format!(
                        "gsync: notebook {nb_id} became busy mid-run; stopping"
                    ));
                    ctx.res.skipped_busy += 1;
                }
                Err(SyncErr::Changed) => {
                    qlog_str(&format!(
                        "gsync: notebook {nb_id} changed on disk mid-run; stopping"
                    ));
                    ctx.res.skipped_changed += 1;
                    // The plan may have used a cached md5: read the notebook's files again.
                    forget_md5(o.state_dir, &format!("notebooks/{nb_id}/"));
                }
                Err(SyncErr::Drive(e)) if is_global(&e) => {
                    ctx.res.error = Some(e);
                    let _ = ctx.state.save(o.state_dir);
                    return res;
                }
                Err(SyncErr::Drive(e)) => record_failed(ctx.res, &nb_id, &e),
            }
        }
        state_diverged_from_remote = ctx.state_diverged_from_remote;
    }

    emit_progress(o, SyncPhase::Finalizing, 0, 0, "");

    // 8. Prune Drive trash older than 30 days once per run (errors ignored).
    if let Err(e) = drive.prune_trash(TRASH_KEEP_DAYS) {
        qlog_str(&format!("gsync: prune_trash ignored error: {e}"));
    }

    // 9. Final full state save.
    keep_list_bases(o, &state, "");
    res.error = root_error;
    if state_diverged_from_remote {
        state.clear_changes_token();
    }
    let can_advance = !state_diverged_from_remote
        && res.error.is_none()
        && !res.needs_update
        && res.failed_notebooks.is_empty()
        && res.skipped_busy == 0
        && res.skipped_changed == 0
        && res.deferred_big == 0
        && o.only.is_none()
        && scan.skipped.is_empty()
        && slow.is_empty()
        && !state.has_unloadable();
    if can_advance && !candidate_token.is_empty() {
        state.changes_token = candidate_token;
    }
    if state.changes_token.is_empty() {
        state.folders.clear();
        state.hydrated.clear();
    } else if can_advance {
        sync_state_folders_from_drive(&mut state, &drive, &o.scope);
        state.hydrated = o.scope.enabled_categories();
    }
    if let Err(e) = state.save(o.state_dir) {
        res.error = Some(DriveError::Other(format!("save state: {e}")));
    }
    // A run cut short answers its asides at the start of the next one.
    asides.answer_settled(o.root, &state);
    if let Err(e) = asides.save() {
        qlog_str(&format!("gsync: cannot save the answered asides: {e}"));
    }

    res
}

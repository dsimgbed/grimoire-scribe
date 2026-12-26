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

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::gsync_drive::{sweep_temp, Drive, DriveError, GoogleCreds};
use crate::gsync_http::Http;
use crate::gsync_ini::{clashing_pages, merge_lines, merge_notebook_ini, renumber_page};
use crate::gsync_page::{merge_page, page_base, PageBase, PageMerge};
use crate::gsync_state::{
    plan, scan_local, Action, BaseEntry, FileSig, RemoteFile, SyncState,
};
use crate::md5::md5_of;
use crate::util::qlog_str;

pub const SYNC_VERSION: u32 = 1;

const DRIVE_ROOT_NAME: &str = "Grimoire Sync";
const SYNC_INI_REL: &str = "sync.ini";
const BIG_FILE_LIMIT: u64 = 5 * 1024 * 1024;
const NOTEBOOK_INI_MAX: u64 = 1024 * 1024;
const TRASH_KEEP_DAYS: u32 = 30;
const MAX_RACE_ROUNDS: u32 = 2;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub struct RunOpts<'a> {
    pub root: &'a Path,
    pub state_dir: &'a Path,
    pub device: &'a str,
    pub busy: &'a [String],
    pub big_files_ok: bool,
    pub only: Option<&'a str>,
    pub today: &'a str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunResult {
    pub uploaded: u32,
    pub downloaded: u32,
    pub merged: u32,
    pub conflicts: u32,
    pub trashed: u32,
    pub skipped_busy: u32,
    pub deferred_big: u32,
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
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    TempPath(parent.join(format!(".{name}.{tag}.{pid}.{seq}.tmp")))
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

fn page_id_of(rel: &str) -> Option<(&str, u32)> {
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
    if rel == "folders.ini" || rel == "folder-looks.ini" {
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

fn read_notebook_ini_checked(path: &Path) -> Result<String, String> {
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
    let bytes =
        fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > NOTEBOOK_INI_MAX {
        return Err(format!("notebook.ini exceeds 1 MiB: {}", path.display()));
    }
    if bytes.contains(&0) {
        return Err(format!("notebook.ini contains NUL: {}", path.display()));
    }
    String::from_utf8(bytes).map_err(|e| format!("notebook.ini invalid UTF-8: {e}"))
}

fn parse_ini_pages(ini: &str) -> Vec<u32> {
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
) -> String {
    let ini_rel = format!("notebooks/{nb_id}/notebook.ini");
    let Some(base_entry) = state.files.get(&ini_rel) else {
        return String::new();
    };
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
    let min_next = pages
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .max(new_pid)
        .saturating_add(1);
    let cur_next = parse_ini_next_page_id(text);
    let new_next = cur_next.max(min_next);

    let mut out = String::with_capacity(text.len() + 32);
    let mut wrote_pages = false;
    let mut wrote_next = false;
    for seg in text.split_inclusive('\n') {
        let stripped = seg.trim_end_matches(['\r', '\n']);
        let eol = &seg[stripped.len()..];
        let eol_out = if eol.is_empty() { "\n" } else { eol };
        if stripped.starts_with("pages=") {
            out.push_str("pages=");
            out.push_str(&format_pages_csv(&pages));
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
        out.push_str(&format_pages_csv(&pages));
        out.push('\n');
    }
    if !wrote_next {
        out.push_str(&format!("next_page_id={new_next}\n"));
    }
    out
}

fn append_nav_section(existing: &str, pid: u32, title: &str) -> String {
    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!("name.{pid}={title}\n"));
    out
}

/// Moves a whole notebook folder `root/notebooks/<nb_id>` into `root/trash/<nb_id>-<time>`
/// (Grimoire's `TrashKind::Notebook` format, directly restorable by Files > Trash).
fn trash_local_notebook(root: &Path, nb_id: &str) -> io::Result<()> {
    let src = root.join("notebooks").join(nb_id);
    if !src.exists() {
        return Ok(());
    }
    let trash_dir = root.join("trash");
    fs::create_dir_all(&trash_dir)?;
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
}

/// Moves a single local file `root/<rel>` into `root/trash/` without unlinking:
/// - Pages (`notebooks/<nb>/p<pid>.qpg`) use `<nb>-p<pid>-<time>` (`TrashKind::Page`).
/// - Other files use `files-<YYYYMMDD-HHMMSS>-<4 hex>/` with a `.grimoire-trash` record
///   (`FORMAT.md` "The trash").
fn trash_local_file(root: &Path, rel: &str, today: &str) -> io::Result<()> {
    let src = root.join(rel);
    if !src.exists() {
        return Ok(());
    }
    let trash_dir = root.join("trash");
    fs::create_dir_all(&trash_dir)?;

    if let Some((nb_id, pid)) = page_id_of(rel) {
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
        return Ok(());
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

    let root_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty() && !s.contains('/') && !s.contains('\n'))
        .unwrap_or("grimoire");
    let record = format!(
        "# Grimoire: where this went from, for Restore (docs/FORMAT.md, The trash)\nfrom={root_name}/{rel}\ntime={ts}\n"
    );
    write_file_atomic(&wrapper.join(".grimoire-trash"), record.as_bytes())?;

    let file_name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
    fs::rename(&src, wrapper.join(file_name))?;
    if let Ok(d) = File::open(&wrapper) {
        let _ = d.sync_all();
    }
    if let Ok(d) = File::open(&trash_dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Saves `local_bytes` beside `path` as `<file>.conflict-<device>-<YYYYMMDD-HHMMSS>` (or `-N` if
/// that name already exists). Conflict names are out of sync scope (`gsync_state::in_scope`).
fn write_non_page_conflict_copy(
    path: &Path,
    local_bytes: &[u8],
    device: &str,
    today: &str,
) -> io::Result<PathBuf> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let dev = sanitize_device_segment(device);
    let stamp = format_stamp(today);
    for n in 0u32..1000 {
        let cand_name = if n == 0 {
            format!("{base_name}.conflict-{dev}-{stamp}")
        } else {
            format!("{base_name}.conflict-{dev}-{stamp}-{n}")
        };
        let cand = parent.join(cand_name);
        if !cand.exists() {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            match opts.open(&cand) {
                Ok(mut f) => {
                    f.write_all(local_bytes)?;
                    f.sync_all()?;
                    if let Ok(d) = File::open(parent) {
                        let _ = d.sync_all();
                    }
                    return Ok(cand);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot allocate conflict copy filename",
    ))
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

enum UploadOutcome {
    Clean(RemoteFile),
    Remerged(RemoteFile),
    ConflictCopy {
        orig_pid: u32,
        new_pid: u32,
    },
    NonPageConflict(RemoteFile),
}

struct SyncCtx<'a, 'h> {
    drive: &'a mut Drive<'h>,
    state: &'a mut SyncState,
    remote: &'a mut BTreeMap<String, RemoteFile>,
    o: &'a RunOpts<'a>,
    res: &'a mut RunResult,
}

impl<'a, 'h> SyncCtx<'a, 'h> {
    fn download_to_vec(&mut self, id: &str) -> Result<Vec<u8>, DriveError> {
        let tmp = unique_state_tmp(self.o.state_dir, "dl")
            .map_err(|e| DriveError::Other(format!("temp file: {e}")))?;
        self.drive.download(id, &tmp.0)?;
        fs::read(&tmp.0).map_err(|e| DriveError::Other(format!("read downloaded temp: {e}")))
    }

    fn create_page_conflict_copy(
        &mut self,
        nb_id: &str,
        orig_pid: u32,
        local_bytes: &[u8],
        remote_bytes: &[u8],
        remote_rf: &RemoteFile,
        next_conflict_pid: &mut u32,
    ) -> Result<u32, DriveError> {
        let new_pid = *next_conflict_pid;
        *next_conflict_pid = next_conflict_pid.saturating_add(1);

        let orig_rel = format!("notebooks/{nb_id}/p{orig_pid}.qpg");
        let new_rel = format!("notebooks/{nb_id}/p{new_pid}.qpg");
        let orig_abs = self.o.root.join(&orig_rel);
        let new_abs = self.o.root.join(&new_rel);

        // Write local version as new page first (never lose local ink on crash).
        write_file_atomic(&new_abs, local_bytes)
            .map_err(|e| DriveError::Other(format!("write conflict page {new_rel}: {e}")))?;
        // Write remote version to the original page slot.
        write_file_atomic(&orig_abs, remote_bytes)
            .map_err(|e| DriveError::Other(format!("write remote page {orig_rel}: {e}")))?;

        // Upload the new conflict-copy page.
        let new_rf = self.drive.upload(&new_rel, &new_abs, None)?;
        let new_st = self.drive.stat(&new_rf.id)?;
        let new_pb = page_base(local_bytes);
        self.remote.insert(new_rel.clone(), new_st.clone());
        self.state.files.insert(
            new_rel,
            BaseEntry {
                md5: new_st.md5,
                drive_id: new_st.id,
                page: new_pb,
            },
        );

        let orig_pb = page_base(remote_bytes);
        self.remote.insert(orig_rel.clone(), remote_rf.clone());
        self.state.files.insert(
            orig_rel,
            BaseEntry {
                md5: remote_rf.md5.clone(),
                drive_id: remote_rf.id.clone(),
                page: orig_pb,
            },
        );

        Ok(new_pid)
    }

    /// Uploads `abs` to `rel` and verifies the remote md5 via `stat`. If another device raced
    /// and modified the remote file before our `stat`, downloads + re-merges up to
    /// `MAX_RACE_ROUNDS` (2) times; if still racing or unmergeable, creates a conflict copy.
    #[allow(clippy::too_many_arguments)]
    fn upload_verified(
        &mut self,
        rel: &str,
        abs: &Path,
        existing: Option<&str>,
        base_page: Option<&PageBase>,
        nb_id_for_ini: Option<&str>,
        local_files_for_ini: Option<&BTreeMap<String, FileSig>>,
        next_conflict_pid: Option<&mut u32>,
    ) -> Result<UploadOutcome, DriveError> {
        let mut our_bytes = fs::read(abs)
            .map_err(|e| DriveError::Other(format!("read {rel} for upload: {e}")))?;
        let mut sent_md5 = md5_of(&our_bytes);
        let mut cur_existing = existing.map(str::to_string);
        let mut next_pid_opt = next_conflict_pid;

        for round in 0..=MAX_RACE_ROUNDS {
            let rf = self
                .drive
                .upload(rel, abs, cur_existing.as_deref())?;
            let st = self.drive.stat(&rf.id)?;
            cur_existing = Some(st.id.clone());

            if rf.md5.eq_ignore_ascii_case(&sent_md5) && st.md5.eq_ignore_ascii_case(&sent_md5) {
                self.remote.insert(rel.to_string(), st.clone());
                return Ok(if round == 0 {
                    UploadOutcome::Clean(st)
                } else {
                    UploadOutcome::Remerged(st)
                });
            }

            // Racing write detected!
            qlog_str(&format!(
                "gsync: racing upload detected on {rel} (round {round})"
            ));
            let r_bytes = self.download_to_vec(&st.id)?;

            if round == MAX_RACE_ROUNDS {
                return self.finish_race_conflict(
                    rel,
                    abs,
                    &our_bytes,
                    &r_bytes,
                    &st,
                    next_pid_opt.as_deref_mut(),
                );
            }

            // Attempt re-merge by file kind.
            if let Some((nb_id, orig_pid)) = page_id_of(rel) {
                let merged = base_page
                    .map(|bp| merge_page(bp, &our_bytes, &r_bytes))
                    .unwrap_or(PageMerge::Conflict);
                match merged {
                    PageMerge::Merged(m_bytes) => {
                        write_file_atomic(abs, &m_bytes)
                            .map_err(|e| DriveError::Other(format!("write remerged {rel}: {e}")))?;
                        our_bytes = m_bytes;
                        sent_md5 = md5_of(&our_bytes);
                        if sent_md5.eq_ignore_ascii_case(&st.md5) {
                            self.remote.insert(rel.to_string(), st.clone());
                            return Ok(UploadOutcome::Remerged(st));
                        }
                    }
                    PageMerge::Conflict => {
                        let np = next_pid_opt.as_deref_mut().ok_or_else(|| {
                            DriveError::Other(format!("missing page allocator for {nb_id}"))
                        })?;
                        let new_pid = self.create_page_conflict_copy(
                            nb_id, orig_pid, &our_bytes, &r_bytes, &st, np,
                        )?;
                        return Ok(UploadOutcome::ConflictCopy {
                            orig_pid,
                            new_pid,
                        });
                    }
                }
            } else if rel.ends_with("/notebook.ini") {
                let (Some(nb_id), Some(lf)) = (nb_id_for_ini, local_files_for_ini) else {
                    return self.finish_race_conflict(
                        rel,
                        abs,
                        &our_bytes,
                        &r_bytes,
                        &st,
                        next_pid_opt.as_deref_mut(),
                    );
                };
                if r_bytes.len() as u64 > NOTEBOOK_INI_MAX {
                    return self.finish_race_conflict(
                        rel,
                        abs,
                        &our_bytes,
                        &r_bytes,
                        &st,
                        next_pid_opt.as_deref_mut(),
                    );
                }
                let (Ok(our_text), Ok(r_text)) =
                    (std::str::from_utf8(&our_bytes), std::str::from_utf8(&r_bytes))
                else {
                    return self.finish_race_conflict(
                        rel,
                        abs,
                        &our_bytes,
                        &r_bytes,
                        &st,
                        next_pid_opt.as_deref_mut(),
                    );
                };
                let base_ini = reconstruct_base_notebook_ini(
                    nb_id,
                    our_text,
                    r_text,
                    lf,
                    self.remote,
                    self.state,
                );
                match merge_notebook_ini(&base_ini, our_text, r_text) {
                    Ok(im) if im.text.len() as u64 <= NOTEBOOK_INI_MAX => {
                        for line in &im.log {
                            qlog_str(&format!("gsync: {line}"));
                        }
                        write_file_atomic(abs, im.text.as_bytes()).map_err(|e| {
                            DriveError::Other(format!("write remerged {rel}: {e}"))
                        })?;
                        our_bytes = im.text.into_bytes();
                        sent_md5 = md5_of(&our_bytes);
                        if sent_md5.eq_ignore_ascii_case(&st.md5) {
                            self.remote.insert(rel.to_string(), st.clone());
                            return Ok(UploadOutcome::Remerged(st));
                        }
                    }
                    _ => {
                        return self.finish_race_conflict(
                            rel,
                            abs,
                            &our_bytes,
                            &r_bytes,
                            &st,
                            next_pid_opt.as_deref_mut(),
                        );
                    }
                }
            } else if is_list_file(rel) {
                let (Ok(our_text), Ok(r_text)) =
                    (std::str::from_utf8(&our_bytes), std::str::from_utf8(&r_bytes))
                else {
                    return self.finish_race_conflict(
                        rel,
                        abs,
                        &our_bytes,
                        &r_bytes,
                        &st,
                        next_pid_opt.as_deref_mut(),
                    );
                };
                let merged = merge_lines("", our_text, r_text);
                write_file_atomic(abs, merged.as_bytes())
                    .map_err(|e| DriveError::Other(format!("write remerged {rel}: {e}")))?;
                our_bytes = merged.into_bytes();
                sent_md5 = md5_of(&our_bytes);
                if sent_md5.eq_ignore_ascii_case(&st.md5) {
                    self.remote.insert(rel.to_string(), st.clone());
                    return Ok(UploadOutcome::Remerged(st));
                }
            } else if is_zotero_file(rel) && self.o.device == "kindle" {
                // Kindle owns zotero_* files; retry upload as-is.
                continue;
            } else {
                return self.finish_race_conflict(
                    rel,
                    abs,
                    &our_bytes,
                    &r_bytes,
                    &st,
                    next_pid_opt.as_deref_mut(),
                );
            }
        }

        unreachable!("race loop exits on round == MAX_RACE_ROUNDS")
    }

    fn finish_race_conflict(
        &mut self,
        rel: &str,
        abs: &Path,
        our_bytes: &[u8],
        remote_bytes: &[u8],
        remote_rf: &RemoteFile,
        next_conflict_pid: Option<&mut u32>,
    ) -> Result<UploadOutcome, DriveError> {
        if let Some((nb_id, orig_pid)) = page_id_of(rel) {
            let np = next_conflict_pid.ok_or_else(|| {
                DriveError::Other(format!("missing page allocator for {nb_id}"))
            })?;
            let new_pid = self.create_page_conflict_copy(
                nb_id,
                orig_pid,
                our_bytes,
                remote_bytes,
                remote_rf,
                np,
            )?;
            return Ok(UploadOutcome::ConflictCopy {
                orig_pid,
                new_pid,
            });
        }

        write_non_page_conflict_copy(abs, our_bytes, self.o.device, self.o.today)
            .map_err(|e| DriveError::Other(format!("write conflict copy for {rel}: {e}")))?;
        write_file_atomic(abs, remote_bytes)
            .map_err(|e| DriveError::Other(format!("write remote {rel}: {e}")))?;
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

    #[allow(clippy::too_many_arguments)]
    fn apply_generic_action(
        &mut self,
        rel: &str,
        action: Action,
        local: &BTreeMap<String, FileSig>,
        skipped: &[String],
        big_files_ok: bool,
        mut next_conflict_pid: Option<&mut u32>,
        conflict_copies: &mut Vec<(u32, u32)>,
    ) -> Result<(), DriveError> {
        let abs = self.o.root.join(rel);
        let zotero_non_kindle = is_zotero_file(rel) && self.o.device != "kindle";

        match action {
            Action::Noop => {
                self.reconcile_noop(rel, local, skipped);
            }
            Action::ForgetBase => {
                self.state.files.remove(rel);
            }
            Action::Upload => {
                if zotero_non_kindle {
                    return Ok(());
                }
                let existing = self
                    .remote
                    .get(rel)
                    .map(|r| r.id.clone())
                    .or_else(|| self.state.files.get(rel).map(|b| b.drive_id.clone()))
                    .filter(|s| !s.is_empty());
                let base_pb = self.state.files.get(rel).and_then(|b| b.page.clone());
                match self.upload_verified(
                    rel,
                    &abs,
                    existing.as_deref(),
                    base_pb.as_ref(),
                    None,
                    None,
                    next_conflict_pid.as_deref_mut(),
                )? {
                    UploadOutcome::Clean(rf) => {
                        let pb = page_base_for_file(rel, &abs);
                        self.state.files.insert(
                            rel.to_string(),
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: pb,
                            },
                        );
                        self.res.uploaded += 1;
                    }
                    UploadOutcome::Remerged(rf) => {
                        let pb = page_base_for_file(rel, &abs);
                        self.state.files.insert(
                            rel.to_string(),
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: pb,
                            },
                        );
                        self.res.merged += 1;
                    }
                    UploadOutcome::ConflictCopy { orig_pid, new_pid } => {
                        conflict_copies.push((orig_pid, new_pid));
                        self.res.conflicts += 1;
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
                        self.res.conflicts += 1;
                    }
                }
            }
            Action::Download => {
                let Some(rf) = self.remote.get(rel).cloned() else {
                    return Ok(());
                };
                if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                    self.res.deferred_big += 1;
                    return Ok(());
                }
                self.drive.download(&rf.id, &abs)?;
                let pb = page_base_for_file(rel, &abs);
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: rf.md5,
                        drive_id: rf.id,
                        page: pb,
                    },
                );
                self.res.downloaded += 1;
            }
            Action::TrashLocal => {
                trash_local_file(self.o.root, rel, self.o.today)
                    .map_err(|e| DriveError::Other(format!("trash local {rel}: {e}")))?;
                self.state.files.remove(rel);
                self.res.trashed += 1;
            }
            Action::TrashRemote => {
                if zotero_non_kindle {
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
                let Some(rf) = self.remote.get(rel).cloned() else {
                    return Ok(());
                };
                // Zotero ownership rule:
                // - non-kindle: remote wins, no conflict copy, no upload.
                // - kindle: kindle's local copy wins (upload).
                if is_zotero_file(rel) {
                    if self.o.device != "kindle" {
                        if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                            self.res.deferred_big += 1;
                            return Ok(());
                        }
                        self.drive.download(&rf.id, &abs)?;
                        self.state.files.insert(
                            rel.to_string(),
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.downloaded += 1;
                        return Ok(());
                    } else {
                        return self.apply_generic_action(
                            rel,
                            Action::Upload,
                            local,
                            skipped,
                            big_files_ok,
                            next_conflict_pid,
                            conflict_copies,
                        );
                    }
                }

                if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                    self.res.deferred_big += 1;
                    return Ok(());
                }

                // Page merge (.qpg).
                if let Some((nb_id, orig_pid)) = page_id_of(rel) {
                    let local_bytes = fs::read(&abs)
                        .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
                    let remote_bytes = self.download_to_vec(&rf.id)?;
                    if local_bytes == remote_bytes {
                        let pb = page_base(&remote_bytes);
                        self.state.files.insert(
                            rel.to_string(),
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: pb,
                            },
                        );
                        return Ok(());
                    }
                    let base_pb = self.state.files.get(rel).and_then(|b| b.page.clone());
                    let merged = base_pb
                        .as_ref()
                        .map(|bp| merge_page(bp, &local_bytes, &remote_bytes))
                        .unwrap_or(PageMerge::Conflict);
                    match merged {
                        PageMerge::Merged(m_bytes) => {
                            write_file_atomic(&abs, &m_bytes).map_err(|e| {
                                DriveError::Other(format!("write merged {rel}: {e}"))
                            })?;
                            let m_md5 = md5_of(&m_bytes);
                            if m_md5.eq_ignore_ascii_case(&rf.md5) {
                                let pb = page_base(&m_bytes);
                                self.state.files.insert(
                                    rel.to_string(),
                                    BaseEntry {
                                        md5: rf.md5,
                                        drive_id: rf.id,
                                        page: pb,
                                    },
                                );
                                self.res.merged += 1;
                                return Ok(());
                            }
                            match self.upload_verified(
                                rel,
                                &abs,
                                Some(&rf.id),
                                base_pb.as_ref(),
                                None,
                                None,
                                next_conflict_pid.as_deref_mut(),
                            )? {
                                UploadOutcome::Clean(new_rf) | UploadOutcome::Remerged(new_rf) => {
                                    let pb = page_base_for_file(rel, &abs);
                                    self.state.files.insert(
                                        rel.to_string(),
                                        BaseEntry {
                                            md5: new_rf.md5,
                                            drive_id: new_rf.id,
                                            page: pb,
                                        },
                                    );
                                    self.res.merged += 1;
                                }
                                UploadOutcome::ConflictCopy { orig_pid, new_pid } => {
                                    conflict_copies.push((orig_pid, new_pid));
                                    self.res.conflicts += 1;
                                }
                                UploadOutcome::NonPageConflict(new_rf) => {
                                    self.state.files.insert(
                                        rel.to_string(),
                                        BaseEntry {
                                            md5: new_rf.md5,
                                            drive_id: new_rf.id,
                                            page: None,
                                        },
                                    );
                                    self.res.conflicts += 1;
                                }
                            }
                        }
                        PageMerge::Conflict => {
                            let np = next_conflict_pid.ok_or_else(|| {
                                DriveError::Other(format!("missing page allocator for {nb_id}"))
                            })?;
                            let new_pid = self.create_page_conflict_copy(
                                nb_id,
                                orig_pid,
                                &local_bytes,
                                &remote_bytes,
                                &rf,
                                np,
                            )?;
                            conflict_copies.push((orig_pid, new_pid));
                            self.res.conflicts += 1;
                        }
                    }
                    return Ok(());
                }

                // List file merge (union via merge_lines with base = "").
                if is_list_file(rel) {
                    let local_bytes = fs::read(&abs)
                        .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
                    let remote_bytes = self.download_to_vec(&rf.id)?;
                    if let (Ok(lt), Ok(rt)) =
                        (std::str::from_utf8(&local_bytes), std::str::from_utf8(&remote_bytes))
                    {
                        let merged = merge_lines("", lt, rt);
                        write_file_atomic(&abs, merged.as_bytes()).map_err(|e| {
                            DriveError::Other(format!("write merged list {rel}: {e}"))
                        })?;
                        if md5_of(merged.as_bytes()).eq_ignore_ascii_case(&rf.md5) {
                            self.state.files.insert(
                                rel.to_string(),
                                BaseEntry {
                                    md5: rf.md5,
                                    drive_id: rf.id,
                                    page: None,
                                },
                            );
                            self.res.merged += 1;
                            return Ok(());
                        }
                        match self.upload_verified(
                            rel,
                            &abs,
                            Some(&rf.id),
                            None,
                            None,
                            None,
                            None,
                        )? {
                            UploadOutcome::Clean(new_rf) | UploadOutcome::Remerged(new_rf) => {
                                self.state.files.insert(
                                    rel.to_string(),
                                    BaseEntry {
                                        md5: new_rf.md5,
                                        drive_id: new_rf.id,
                                        page: None,
                                    },
                                );
                                self.res.merged += 1;
                            }
                            UploadOutcome::NonPageConflict(new_rf) => {
                                self.state.files.insert(
                                    rel.to_string(),
                                    BaseEntry {
                                        md5: new_rf.md5,
                                        drive_id: new_rf.id,
                                        page: None,
                                    },
                                );
                                self.res.conflicts += 1;
                            }
                            UploadOutcome::ConflictCopy { .. } => {}
                        }
                        return Ok(());
                    }
                }

                // Any other non-page, non-list file: remote wins, local saved beside it as
                // `<file>.conflict-<device>-<YYYYMMDD-HHMMSS>`.
                let local_bytes = fs::read(&abs)
                    .map_err(|e| DriveError::Other(format!("read local {rel}: {e}")))?;
                let remote_bytes = self.download_to_vec(&rf.id)?;
                write_non_page_conflict_copy(&abs, &local_bytes, self.o.device, self.o.today)
                    .map_err(|e| {
                        DriveError::Other(format!("write conflict copy for {rel}: {e}"))
                    })?;
                write_file_atomic(&abs, &remote_bytes)
                    .map_err(|e| DriveError::Other(format!("write remote {rel}: {e}")))?;
                self.state.files.insert(
                    rel.to_string(),
                    BaseEntry {
                        md5: rf.md5,
                        drive_id: rf.id,
                        page: None,
                    },
                );
                self.res.conflicts += 1;
            }
        }
        Ok(())
    }

    fn sync_notebook(
        &mut self,
        nb_id: &str,
        initial_actions: Vec<(String, Action)>,
        local_all: &BTreeMap<String, FileSig>,
        skipped_all: &[String],
        big_files_ok: bool,
    ) -> Result<(), DriveError> {
        // Whole-notebook remote delete -> move entire notebook folder to root/trash/<id>-<time>.
        if initial_actions
            .iter()
            .any(|(_, a)| *a == Action::TrashLocal)
            && initial_actions
                .iter()
                .all(|(_, a)| matches!(a, Action::TrashLocal | Action::ForgetBase))
        {
            trash_local_notebook(self.o.root, nb_id)
                .map_err(|e| DriveError::Other(format!("trash local notebook {nb_id}: {e}")))?;
            let prefix = format!("notebooks/{nb_id}/");
            self.state.files.retain(|k, _| !k.starts_with(&prefix));
            self.res.trashed += 1;
            return Ok(());
        }

        let nb_dir = self.o.root.join("notebooks").join(nb_id);
        let ini_rel = format!("notebooks/{nb_id}/notebook.ini");
        let nav_rel = format!("notebooks/{nb_id}/nav.ini");
        let nb_prefix = format!("notebooks/{nb_id}/");

        let mut nb_local: BTreeMap<String, FileSig> = local_all
            .iter()
            .filter(|(k, _)| k.starts_with(&nb_prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut nb_skipped: Vec<String> = skipped_all
            .iter()
            .filter(|s| s.starts_with(&nb_prefix) || *s == "notebooks/")
            .cloned()
            .collect();
        let mut nb_actions = initial_actions;

        let mut nb_ini_needs_upload = false;
        let mut nb_ini_was_merged = false;
        let mut nav_ini_needs_upload = false;
        let mut nav_ini_was_merged = false;
        let mut removed_pages_by_ini: BTreeSet<u32> = BTreeSet::new();
        let mut remote_ini_text_cache: Option<String> = None;

        // Step A0: Detect clashing newly-added page ids and renumber local pages BEFORE merging
        // notebook.ini or any list file. Handles both diverging notebook.ini (Action::Merge) and
        // byte-identical notebook.ini (Action::Noop when both sides added the same page id).
        let mut ini_action = nb_actions
            .iter()
            .find(|(r, _)| r == &ini_rel)
            .map(|(_, a)| *a);

        let mut clash_set: BTreeSet<u32> = nb_actions
            .iter()
            .filter_map(|(rel, act)| {
                if *act != Action::Merge || self.state.files.contains_key(rel) {
                    return None;
                }
                page_id_of(rel).map(|(_, pid)| pid)
            })
            .collect();

        if ini_action == Some(Action::Merge) || !clash_set.is_empty() {
            let local_ini_for_clash = read_notebook_ini_checked(&nb_dir.join("notebook.ini"));
            let remote_ini_for_clash = if ini_action == Some(Action::Merge) {
                match self.remote.get(&ini_rel).cloned() {
                    Some(rf) if rf.size <= NOTEBOOK_INI_MAX => {
                        let r_bytes = self.download_to_vec(&rf.id)?;
                        if r_bytes.len() as u64 > NOTEBOOK_INI_MAX || r_bytes.contains(&0) {
                            Err("remote notebook.ini invalid or > 1 MiB".to_string())
                        } else {
                            String::from_utf8(r_bytes)
                                .map_err(|e| format!("remote notebook.ini invalid UTF-8: {e}"))
                        }
                    }
                    Some(rf) => Err(format!(
                        "remote notebook.ini exceeds 1 MiB ({})",
                        rf.size
                    )),
                    None => Err("missing remote notebook.ini".to_string()),
                }
            } else if ini_action == Some(Action::Noop) {
                local_ini_for_clash.clone()
            } else if let Some(rf) = self.remote.get(&ini_rel).cloned() {
                if rf.size <= NOTEBOOK_INI_MAX {
                    let r_bytes = self.download_to_vec(&rf.id)?;
                    String::from_utf8(r_bytes)
                        .map_err(|e| format!("remote notebook.ini invalid UTF-8: {e}"))
                } else {
                    Err("remote notebook.ini exceeds 1 MiB".to_string())
                }
            } else {
                Err("no remote notebook.ini".to_string())
            };

            if ini_action == Some(Action::Merge) {
                if let Err(ref e) = local_ini_for_clash {
                    qlog_str(&format!("gsync: skip notebook {nb_id}: {e}"));
                    self.res.conflicts += 1;
                    return Ok(());
                }
                if let Err(ref e) = remote_ini_for_clash {
                    qlog_str(&format!("gsync: skip notebook {nb_id}: {e}"));
                    self.res.conflicts += 1;
                    return Ok(());
                }
            }

            if let Ok(ref r_ini) = remote_ini_for_clash {
                remote_ini_text_cache = Some(r_ini.clone());
            }

            if let (Ok(ref l_ini), Ok(ref r_ini)) = (&local_ini_for_clash, &remote_ini_for_clash) {
                let base_ini = reconstruct_base_notebook_ini(
                    nb_id,
                    l_ini,
                    r_ini,
                    &nb_local,
                    self.remote,
                    self.state,
                );
                for pid in clashing_pages(&base_ini, l_ini, r_ini) {
                    let p_rel = format!("notebooks/{nb_id}/p{pid}.qpg");
                    if self.state.files.contains_key(&p_rel) {
                        continue;
                    }
                    let is_clash = match (nb_local.get(&p_rel), self.remote.get(&p_rel)) {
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
                    nb_id,
                    local_ini_for_clash.as_deref().ok(),
                    remote_ini_text_cache.as_deref(),
                    &nb_local,
                    self.remote,
                    self.state,
                )
                .saturating_add(1)
                .max(1);
                for old_id in clash_set {
                    if let Err(e) = renumber_page(&nb_dir, old_id, next_free) {
                        qlog_str(&format!(
                            "gsync: skip notebook {nb_id}: renumber p{old_id} -> p{next_free} failed: {e}"
                        ));
                        self.res.conflicts += 1;
                        return Ok(());
                    }
                    next_free = next_free.saturating_add(1);
                }
                let rescanned = scan_local(self.o.root)
                    .map_err(|e| DriveError::Other(format!("rescan after renumber: {e}")))?;
                nb_local = rescanned
                    .files
                    .into_iter()
                    .filter(|(k, _)| k.starts_with(&nb_prefix))
                    .collect();
                nb_skipped = rescanned
                    .skipped
                    .into_iter()
                    .filter(|s| s.starts_with(&nb_prefix) || s == "notebooks/")
                    .collect();
                let nb_remote: BTreeMap<String, RemoteFile> = self
                    .remote
                    .iter()
                    .filter(|(k, _)| k.starts_with(&nb_prefix))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let mut nb_base = SyncState::default();
                for (k, v) in &self.state.files {
                    if k.starts_with(&nb_prefix) {
                        nb_base.files.insert(k.clone(), v.clone());
                    }
                }
                nb_actions = plan(&nb_local, &nb_skipped, &nb_base, &nb_remote);
                ini_action = nb_actions
                    .iter()
                    .find(|(r, _)| r == &ini_rel)
                    .map(|(_, a)| *a);
            }
        }

        // Step A: Handle notebook.ini first.
        match ini_action {
            Some(Action::Merge) => {
                let effective_local_ini =
                    match read_notebook_ini_checked(&nb_dir.join("notebook.ini")) {
                        Ok(s) => s,
                        Err(e) => {
                            qlog_str(&format!("gsync: skip notebook {nb_id}: {e}"));
                            self.res.conflicts += 1;
                            return Ok(());
                        }
                    };
                let remote_ini = if let Some(cached) = remote_ini_text_cache.clone() {
                    cached
                } else {
                    let Some(rf) = self.remote.get(&ini_rel).cloned() else {
                        return Ok(());
                    };
                    if rf.size > NOTEBOOK_INI_MAX {
                        qlog_str(&format!(
                            "gsync: skip notebook {nb_id}: remote notebook.ini exceeds 1 MiB ({})",
                            rf.size
                        ));
                        self.res.conflicts += 1;
                        return Ok(());
                    }
                    let r_bytes = self.download_to_vec(&rf.id)?;
                    if r_bytes.len() as u64 > NOTEBOOK_INI_MAX || r_bytes.contains(&0) {
                        qlog_str(&format!(
                            "gsync: skip notebook {nb_id}: remote notebook.ini invalid or > 1 MiB"
                        ));
                        self.res.conflicts += 1;
                        return Ok(());
                    }
                    match String::from_utf8(r_bytes) {
                        Ok(s) => {
                            remote_ini_text_cache = Some(s.clone());
                            s
                        }
                        Err(e) => {
                            qlog_str(&format!(
                                "gsync: skip notebook {nb_id}: remote notebook.ini invalid UTF-8: {e}"
                            ));
                            self.res.conflicts += 1;
                            return Ok(());
                        }
                    }
                };

                let base_ini2 = reconstruct_base_notebook_ini(
                    nb_id,
                    &effective_local_ini,
                    &remote_ini,
                    &nb_local,
                    self.remote,
                    self.state,
                );
                let merged = match merge_notebook_ini(&base_ini2, &effective_local_ini, &remote_ini) {
                    Ok(m) => m,
                    Err(msg) => {
                        qlog_str(&format!(
                            "gsync: notebook.ini conflict for {nb_id} ({msg}); keeping local"
                        ));
                        self.res.conflicts += 1;
                        return Ok(());
                    }
                };
                for line in &merged.log {
                    qlog_str(&format!("gsync: {line}"));
                }
                if merged.text.len() as u64 > NOTEBOOK_INI_MAX {
                    qlog_str(&format!(
                        "gsync: merged notebook.ini for {nb_id} exceeds 1 MiB; keeping local"
                    ));
                    self.res.conflicts += 1;
                    return Ok(());
                }
                write_file_atomic(&nb_dir.join("notebook.ini"), merged.text.as_bytes())
                    .map_err(|e| DriveError::Other(format!("write merged notebook.ini: {e}")))?;
                for pid in merged.removed_pages {
                    removed_pages_by_ini.insert(pid);
                }
                nb_ini_needs_upload = true;
                nb_ini_was_merged = true;
            }
            Some(Action::Download) => {
                if let Some(rf) = self.remote.get(&ini_rel).cloned() {
                    if rf.size > NOTEBOOK_INI_MAX {
                        qlog_str(&format!(
                            "gsync: skip notebook {nb_id}: remote notebook.ini exceeds 1 MiB"
                        ));
                        self.res.conflicts += 1;
                        return Ok(());
                    }
                    self.drive.download(&rf.id, &nb_dir.join("notebook.ini"))?;
                    self.state.files.insert(
                        ini_rel.clone(),
                        BaseEntry {
                            md5: rf.md5,
                            drive_id: rf.id,
                            page: None,
                        },
                    );
                    self.res.downloaded += 1;
                }
            }
            Some(Action::Upload) => {
                if let Err(e) = read_notebook_ini_checked(&nb_dir.join("notebook.ini")) {
                    qlog_str(&format!("gsync: skip notebook {nb_id}: {e}"));
                    self.res.conflicts += 1;
                    return Ok(());
                }
                nb_ini_needs_upload = true;
            }
            Some(Action::Noop) => {
                self.reconcile_noop(&ini_rel, &nb_local, &nb_skipped);
            }
            Some(Action::TrashLocal) => {
                trash_local_file(self.o.root, &ini_rel, self.o.today)
                    .map_err(|e| DriveError::Other(format!("trash local {ini_rel}: {e}")))?;
                self.state.files.remove(&ini_rel);
                self.res.trashed += 1;
            }
            Some(Action::TrashRemote) => {
                if let Some(rf) = self.remote.get(&ini_rel).cloned() {
                    self.drive.move_to_trash(&ini_rel, &rf.id, self.o.today)?;
                    self.remote.remove(&ini_rel);
                }
                self.state.files.remove(&ini_rel);
                self.res.trashed += 1;
            }
            Some(Action::ForgetBase) => {
                self.state.files.remove(&ini_rel);
            }
            None => {}
        }

        // Step B: Handle nav.ini download/merge before pages (deferring upload until after
        // conflict copies may append sections).
        let nav_action = nb_actions
            .iter()
            .find(|(r, _)| r == &nav_rel)
            .map(|(_, a)| *a);
        match nav_action {
            Some(Action::Download) => {
                if let Some(rf) = self.remote.get(&nav_rel).cloned() {
                    if !big_files_ok && rf.size > BIG_FILE_LIMIT {
                        self.res.deferred_big += 1;
                    } else {
                        self.drive.download(&rf.id, &nb_dir.join("nav.ini"))?;
                        self.state.files.insert(
                            nav_rel.clone(),
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.downloaded += 1;
                    }
                }
            }
            Some(Action::Merge) => {
                if let Some(rf) = self.remote.get(&nav_rel).cloned() {
                    let abs = nb_dir.join("nav.ini");
                    let local_bytes = fs::read(&abs)
                        .map_err(|e| DriveError::Other(format!("read local {nav_rel}: {e}")))?;
                    let remote_bytes = self.download_to_vec(&rf.id)?;
                    if let (Ok(lt), Ok(rt)) =
                        (std::str::from_utf8(&local_bytes), std::str::from_utf8(&remote_bytes))
                    {
                        let merged = merge_lines("", lt, rt);
                        write_file_atomic(&abs, merged.as_bytes()).map_err(|e| {
                            DriveError::Other(format!("write merged {nav_rel}: {e}"))
                        })?;
                        nav_ini_needs_upload = true;
                        nav_ini_was_merged = true;
                    } else {
                        write_non_page_conflict_copy(
                            &abs,
                            &local_bytes,
                            self.o.device,
                            self.o.today,
                        )
                        .map_err(|e| DriveError::Other(format!("conflict copy {nav_rel}: {e}")))?;
                        write_file_atomic(&abs, &remote_bytes)
                            .map_err(|e| DriveError::Other(format!("write remote {nav_rel}: {e}")))?;
                        self.state.files.insert(
                            nav_rel.clone(),
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.conflicts += 1;
                    }
                }
            }
            Some(Action::Upload) => {
                nav_ini_needs_upload = true;
            }
            Some(Action::Noop) => {
                self.reconcile_noop(&nav_rel, &nb_local, &nb_skipped);
            }
            Some(Action::ForgetBase) => {
                self.state.files.remove(&nav_rel);
            }
            Some(Action::TrashLocal) | Some(Action::TrashRemote) | None => {}
        }

        // Compute the next fresh page id for any conflict copies created during Step C.
        let local_ini_now = fs::read_to_string(nb_dir.join("notebook.ini")).ok();
        let mut next_conflict_pid = max_page_id_in_notebook(
            nb_id,
            local_ini_now.as_deref(),
            remote_ini_text_cache.as_deref(),
            &nb_local,
            self.remote,
            self.state,
        )
        .saturating_add(1)
        .max(1);

        // Step C: Process all other files in this notebook.
        let mut conflict_copies: Vec<(u32, u32)> = Vec::new();
        for (rel, action) in &nb_actions {
            if rel == &ini_rel || rel == &nav_rel {
                continue;
            }
            self.apply_generic_action(
                rel,
                *action,
                &nb_local,
                &nb_skipped,
                big_files_ok,
                Some(&mut next_conflict_pid),
                &mut conflict_copies,
            )?;
        }

        // Any page removed by merge_notebook_ini that still exists locally (and wasn't edited)
        // is moved to local trash, never unlinked.
        for pid in removed_pages_by_ini {
            let p_rel = format!("notebooks/{nb_id}/p{pid}.qpg");
            let p_abs = self.o.root.join(&p_rel);
            if p_abs.exists() {
                let was_edited_locally = match (nb_local.get(&p_rel), self.state.files.get(&p_rel))
                {
                    (Some(l), Some(b)) => !l.md5.eq_ignore_ascii_case(&b.md5),
                    _ => false,
                };
                if !was_edited_locally {
                    trash_local_file(self.o.root, &p_rel, self.o.today)
                        .map_err(|e| DriveError::Other(format!("trash removed page {p_rel}: {e}")))?;
                    self.state.files.remove(&p_rel);
                    self.res.trashed += 1;
                }
            }
        }

        // Step D: If any page conflict copies were created, insert them into notebook.ini and
        // add their "Conflict copy – <device>" sections to nav.ini.
        if !conflict_copies.is_empty() {
            let ini_abs = nb_dir.join("notebook.ini");
            if let Ok(mut ini_text) = read_notebook_ini_checked(&ini_abs) {
                for &(orig_pid, new_pid) in &conflict_copies {
                    ini_text = insert_page_in_notebook_ini(&ini_text, orig_pid, new_pid);
                }
                write_file_atomic(&ini_abs, ini_text.as_bytes())
                    .map_err(|e| DriveError::Other(format!("write conflict notebook.ini: {e}")))?;
                nb_ini_needs_upload = true;
            }
            let nav_abs = nb_dir.join("nav.ini");
            let mut nav_text = fs::read_to_string(&nav_abs).unwrap_or_default();
            let title = format_conflict_nav_title(self.o.device);
            for &(_, new_pid) in &conflict_copies {
                nav_text = append_nav_section(&nav_text, new_pid, &title);
            }
            write_file_atomic(&nav_abs, nav_text.as_bytes())
                .map_err(|e| DriveError::Other(format!("write conflict nav.ini: {e}")))?;
            nav_ini_needs_upload = true;
        } else {
            // No conflict copies added to nav.ini; apply deferred nav.ini TrashLocal / TrashRemote.
            match nav_action {
                Some(Action::TrashLocal) => {
                    trash_local_file(self.o.root, &nav_rel, self.o.today)
                        .map_err(|e| DriveError::Other(format!("trash local {nav_rel}: {e}")))?;
                    self.state.files.remove(&nav_rel);
                    self.res.trashed += 1;
                }
                Some(Action::TrashRemote) => {
                    if let Some(rf) = self.remote.get(&nav_rel).cloned() {
                        self.drive.move_to_trash(&nav_rel, &rf.id, self.o.today)?;
                        self.remote.remove(&nav_rel);
                    }
                    self.state.files.remove(&nav_rel);
                    self.res.trashed += 1;
                }
                _ => {}
            }
        }

        // Step E: Upload nav.ini and notebook.ini last (after all pages exist on Drive).
        if nav_ini_needs_upload {
            let nav_abs = nb_dir.join("nav.ini");
            let cur_bytes = fs::read(&nav_abs)
                .map_err(|e| DriveError::Other(format!("read {nav_rel}: {e}")))?;
            let remote_rf = self.remote.get(&nav_rel).cloned();
            if nav_ini_was_merged
                && remote_rf
                    .as_ref()
                    .is_some_and(|r| md5_of(&cur_bytes).eq_ignore_ascii_case(&r.md5))
            {
                let r = remote_rf.unwrap();
                self.state.files.insert(
                    nav_rel.clone(),
                    BaseEntry {
                        md5: r.md5,
                        drive_id: r.id,
                        page: None,
                    },
                );
                self.res.merged += 1;
            } else {
                let existing = remote_rf
                    .map(|r| r.id)
                    .or_else(|| self.state.files.get(&nav_rel).map(|b| b.drive_id.clone()))
                    .filter(|s| !s.is_empty());
                match self.upload_verified(
                    &nav_rel,
                    &nav_abs,
                    existing.as_deref(),
                    None,
                    None,
                    None,
                    None,
                )? {
                    UploadOutcome::Clean(rf) => {
                        self.state.files.insert(
                            nav_rel,
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        if nav_ini_was_merged {
                            self.res.merged += 1;
                        } else {
                            self.res.uploaded += 1;
                        }
                    }
                    UploadOutcome::Remerged(rf) => {
                        self.state.files.insert(
                            nav_rel,
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.merged += 1;
                    }
                    UploadOutcome::NonPageConflict(rf) => {
                        self.state.files.insert(
                            nav_rel,
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.conflicts += 1;
                    }
                    UploadOutcome::ConflictCopy { .. } => {}
                }
            }
        }

        if nb_ini_needs_upload {
            let ini_abs = nb_dir.join("notebook.ini");
            let cur_bytes = fs::read(&ini_abs)
                .map_err(|e| DriveError::Other(format!("read {ini_rel}: {e}")))?;
            let remote_rf = self.remote.get(&ini_rel).cloned();
            if nb_ini_was_merged
                && remote_rf
                    .as_ref()
                    .is_some_and(|r| md5_of(&cur_bytes).eq_ignore_ascii_case(&r.md5))
            {
                let r = remote_rf.unwrap();
                self.state.files.insert(
                    ini_rel.clone(),
                    BaseEntry {
                        md5: r.md5,
                        drive_id: r.id,
                        page: None,
                    },
                );
                self.res.merged += 1;
            } else {
                let existing = remote_rf
                    .map(|r| r.id)
                    .or_else(|| self.state.files.get(&ini_rel).map(|b| b.drive_id.clone()))
                    .filter(|s| !s.is_empty());
                match self.upload_verified(
                    &ini_rel,
                    &ini_abs,
                    existing.as_deref(),
                    None,
                    Some(nb_id),
                    Some(&nb_local),
                    None,
                )? {
                    UploadOutcome::Clean(rf) => {
                        self.state.files.insert(
                            ini_rel,
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        if nb_ini_was_merged {
                            self.res.merged += 1;
                        } else {
                            self.res.uploaded += 1;
                        }
                    }
                    UploadOutcome::Remerged(rf) => {
                        self.state.files.insert(
                            ini_rel,
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.merged += 1;
                    }
                    UploadOutcome::NonPageConflict(rf) => {
                        self.state.files.insert(
                            ini_rel,
                            BaseEntry {
                                md5: rf.md5,
                                drive_id: rf.id,
                                page: None,
                            },
                        );
                        self.res.conflicts += 1;
                    }
                    UploadOutcome::ConflictCopy { .. } => {}
                }
            }
        }

        Ok(())
    }
}

pub fn sync_run(http: &dyn Http, creds: GoogleCreds, o: &RunOpts) -> RunResult {
    let mut res = RunResult::default();

    if let Some(wd) = http.work_dir() {
        sweep_temp(wd);
    }

    let mut state = SyncState::load(o.state_dir);
    state.device = o.device.to_string();

    let mut drive = Drive::new(http, creds);

    // 1. Ensure `Grimoire Sync/` root folder exists.
    let root_id = match drive.ensure_root(DRIVE_ROOT_NAME) {
        Ok(id) => id,
        Err(e) => {
            res.error = Some(e);
            return res;
        }
    };
    state.folder_id = root_id.clone();

    // 2. Sync version guard (`sync.ini`) — must run BEFORE any write!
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

    // 3. List remote tree and move any duplicate Drive files to Drive trash (never delete).
    let mut remote = match drive.list_tree(&root_id) {
        Ok(tree) => tree,
        Err(e) => {
            res.error = Some(e);
            return res;
        }
    };
    let duplicates: Vec<(String, String)> = drive.duplicates().to_vec();
    for (rel, dup_id) in duplicates {
        let dup_nb = notebook_id_of(&rel);
        if let Some(only_id) = o.only {
            if dup_nb != Some(only_id) {
                continue;
            }
        }
        if let Some(nb) = dup_nb {
            if o.busy.iter().any(|b| b == nb) {
                continue;
            }
        }
        if let Err(e) = drive.move_to_trash(&rel, &dup_id, o.today) {
            res.error = Some(e);
            return res;
        }
    }

    // 4. Scan local root and compute deterministic plan.
    let scan = match scan_local(o.root) {
        Ok(s) => s,
        Err(e) => {
            res.error = Some(DriveError::Other(format!("scan_local: {e}")));
            return res;
        }
    };
    let planned = plan(&scan.files, &scan.skipped, &state, &remote);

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

    // 6. Apply root-level files (unless `o.only` targets a single notebook).
    {
        let mut ctx = SyncCtx {
            drive: &mut drive,
            state: &mut state,
            remote: &mut remote,
            o,
            res: &mut res,
        };

        if o.only.is_none() {
            let mut unused_conflicts = Vec::new();
            for (rel, action) in root_actions {
                if let Err(e) = ctx.apply_generic_action(
                    &rel,
                    action,
                    &scan.files,
                    &scan.skipped,
                    o.big_files_ok,
                    None,
                    &mut unused_conflicts,
                ) {
                    ctx.res.error = Some(e);
                    let _ = ctx.state.save(o.state_dir);
                    return res;
                }
            }
        }

        // 7. Apply per-notebook groups, skipping busy notebooks and honoring `o.only`.
        for (nb_id, nb_actions) in nb_groups {
            if let Some(only_id) = o.only {
                if nb_id != only_id {
                    continue;
                }
            }
            if o.busy.iter().any(|b| b == &nb_id) {
                qlog_str(&format!("gsync: skip busy notebook {nb_id}"));
                ctx.res.skipped_busy += 1;
                continue;
            }
            let effective_big_ok = o.big_files_ok || o.only.is_some();
            let nb_res = ctx.sync_notebook(
                &nb_id,
                nb_actions,
                &scan.files,
                &scan.skipped,
                effective_big_ok,
            );
            // Persist per-notebook progress immediately (resumable across interruptions).
            if let Err(io_err) = ctx.state.save_notebook(o.state_dir, &nb_id) {
                qlog_str(&format!("gsync: save_notebook({nb_id}) failed: {io_err}"));
                if nb_res.is_ok() {
                    ctx.res.error = Some(DriveError::Other(format!(
                        "save_notebook({nb_id}): {io_err}"
                    )));
                    return res;
                }
            }
            if let Err(e) = nb_res {
                ctx.res.error = Some(e);
                let _ = ctx.state.save(o.state_dir);
                return res;
            }
        }
    }

    // 8. Prune Drive trash older than 30 days once per run (errors ignored).
    if let Err(e) = drive.prune_trash(o.today, TRASH_KEEP_DAYS) {
        qlog_str(&format!("gsync: prune_trash ignored error: {e}"));
    }

    // 9. Final full state save.
    if let Err(e) = state.save(o.state_dir) {
        res.error = Some(DriveError::Other(format!("save state: {e}")));
    }

    res
}

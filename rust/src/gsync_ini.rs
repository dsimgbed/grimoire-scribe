//! Three-way merge for `notebook.ini` and line-list files (`nav.ini`, `links.ini`,
//! `doclinks.ini`, `bg/pages.ini`, `folders.ini`), plus page-id clash detection and
//! atomic, resumable page renumbering for Drive sync (docs/FORMAT.md).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::md5::{md5_hex, md5_of, Md5};

static GSYNC_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Maximum local file size for which the inside-gate check also hashes the current bytes
/// (Kindle `/mnt/us` is FAT with 2-second mtimes, so size+mtime alone is insufficient).
pub(crate) const LOCAL_CHECK_MD5_LIMIT: u64 = 4 * 1024 * 1024;

/// Snapshot of a local file captured when a sync or renumber decision was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalFileSnap {
    pub size: u64,
    pub mtime: SystemTime,
    /// Lowercase hex MD5 when `size <= LOCAL_CHECK_MD5_LIMIT`; `None` for larger files.
    pub md5: Option<String>,
}

/// Expected on-disk state of a local target file right before committing under the write gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExpectedLocal {
    /// The file did not exist when the decision was made.
    Absent,
    /// The file existed with this snapshot when the decision was made.
    Present(LocalFileSnap),
    /// The file existed at scan/read time but changed or could not be statted cleanly; always mismatches.
    Stale,
}

/// Result of a gated page renumber (`renumber_page_with`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenumberOutcome {
    Committed,
    Busy,
    Changed,
}

pub(crate) fn unique_gsync_tmp_near(path: &Path, tag: &str) -> PathBuf {
    let seq = GSYNC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    parent.join(format!(".{name}.{tag}.{pid}.{seq}.tmp"))
}

fn open_readonly_nofollow(path: &Path) -> io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    opts.open(path)
}

fn hash_file_checked_size(path: &Path, expected_size: u64) -> io::Result<Option<String>> {
    let mut f = match open_readonly_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !f.metadata()?.file_type().is_file() {
        return Ok(None);
    }
    let mut md5 = Md5::new();
    let mut buf = [0u8; 16 * 1024];
    let mut total: u64 = 0;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total = total.saturating_add(n as u64);
                if total > expected_size {
                    return Ok(None);
                }
                md5.update(&buf[..n]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    if total != expected_size {
        return Ok(None);
    }
    Ok(Some(md5_hex(&md5.finish())))
}

/// Captures a local file's current snapshot (`Absent` if missing; size + mtime + md5 for
/// `<= 4 MiB`, size + mtime for larger files).
pub(crate) fn snapshot_local_file(path: &Path) -> io::Result<ExpectedLocal> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(ExpectedLocal::Absent),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_file() {
        return Err(io::Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    if meta.len() > LOCAL_CHECK_MD5_LIMIT {
        return Ok(ExpectedLocal::Present(LocalFileSnap {
            size: meta.len(),
            mtime: meta.modified()?,
            md5: None,
        }));
    }
    let mut f = match open_readonly_nofollow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(ExpectedLocal::Stale),
        Err(e) => return Err(e),
    };
    let meta_before = f.metadata()?;
    if !meta_before.file_type().is_file() {
        return Ok(ExpectedLocal::Stale);
    }
    let mut md5 = Md5::new();
    let mut buf = [0u8; 16 * 1024];
    let mut size: u64 = 0;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                md5.update(&buf[..n]);
                size = size.saturating_add(n as u64);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let meta_after = f.metadata()?;
    let mtime = meta_after.modified()?;
    if meta_before.len() != size
        || meta_after.len() != size
        || meta_before.modified().ok() != Some(mtime)
    {
        return Ok(ExpectedLocal::Stale);
    }
    let digest = (size <= LOCAL_CHECK_MD5_LIMIT).then(|| md5_hex(&md5.finish()));
    Ok(ExpectedLocal::Present(LocalFileSnap {
        size,
        mtime,
        md5: digest,
    }))
}

/// Reads a local regular file into memory while capturing its exact snapshot from the same handle.
pub(crate) fn read_local_with_snap(path: &Path) -> io::Result<(Vec<u8>, ExpectedLocal)> {
    let mut f = open_readonly_nofollow(path)?;
    let meta_before = f.metadata()?;
    if !meta_before.file_type().is_file() {
        return Err(io::Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    let mut bytes = Vec::with_capacity((meta_before.len() as usize).min(1024 * 1024));
    f.read_to_end(&mut bytes)?;
    let meta_after = f.metadata()?;
    let size = bytes.len() as u64;
    let mtime = meta_after.modified()?;
    if meta_before.len() != size
        || meta_after.len() != size
        || meta_before.modified().ok() != Some(mtime)
    {
        return Ok((bytes, ExpectedLocal::Stale));
    }
    let md5 = (size <= LOCAL_CHECK_MD5_LIMIT).then(|| md5_of(&bytes));
    Ok((
        bytes,
        ExpectedLocal::Present(LocalFileSnap { size, mtime, md5 }),
    ))
}

/// Re-checks `path` against `expected` (intended to run inside the write gate commit closure):
/// - `Absent` matches iff `path` still does not exist.
/// - `Present` matches iff `path` is still a regular file with equal size and mtime, AND (for
///   files `<= 4 MiB`) equal MD5 of the current on-disk bytes.
/// - `Stale` never matches.
pub(crate) fn local_matches_expected(path: &Path, expected: &ExpectedLocal) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(matches!(expected, ExpectedLocal::Absent));
        }
        Err(e) => return Err(e),
    };
    let ExpectedLocal::Present(snap) = expected else {
        return Ok(false);
    };
    if !meta.file_type().is_file() || meta.len() != snap.size {
        return Ok(false);
    }
    let Ok(mtime) = meta.modified() else {
        return Ok(false);
    };
    if mtime != snap.mtime {
        return Ok(false);
    }
    if snap.size <= LOCAL_CHECK_MD5_LIMIT {
        let Some(exp_md5) = snap.md5.as_deref() else {
            return Ok(false);
        };
        let Some(cur_md5) = hash_file_checked_size(path, snap.size)? else {
            return Ok(false);
        };
        return Ok(cur_md5.eq_ignore_ascii_case(exp_md5));
    }
    Ok(true)
}

/// Result of three-way merging a `notebook.ini` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniMerge {
    pub text: String,
    pub removed_pages: Vec<u32>,
    pub log: Vec<String>,
}

/// Format cap for pages listed in `notebook.ini` (docs/FORMAT.md).
const MAX_NOTEBOOK_PAGES: usize = 2000;
/// Format cap for unknown carried lines in `notebook.ini` (docs/FORMAT.md).
const MAX_UNKNOWN_LINES_BYTES: usize = 2048;

const KNOWN_KEYS: &[&str] = &[
    "name",
    "folder",
    "paper",
    "created",
    "modified",
    "last_page",
    "next_page_id",
    "pages",
    "page_w",
    "page_h",
    "graph",
    "source",
];

fn is_known_key(key: &str) -> bool {
    KNOWN_KEYS.contains(&key)
}

enum IniItem<'a> {
    Kv {
        key: &'a str,
        raw: &'a str,
    },
    Raw(&'a str),
}

struct ParsedIni<'a> {
    header_comments: Vec<&'a str>,
    items: Vec<IniItem<'a>>,
    /// Last `(value, raw_line)` seen for each `key=value` key.
    kv: HashMap<&'a str, (&'a str, &'a str)>,
    /// Number of occurrences per key (detects multi-line unknown keys).
    key_counts: HashMap<&'a str, usize>,
    /// All non-header lines stored verbatim (for line-union fallback).
    raw_lines: HashSet<&'a str>,
}

fn parse_ini(text: &str) -> ParsedIni<'_> {
    let mut header_comments = Vec::new();
    let mut items = Vec::new();
    let mut kv = HashMap::new();
    let mut key_counts = HashMap::new();
    let mut raw_lines = HashSet::new();
    let mut in_header = true;

    for line in text.lines() {
        if in_header && line.starts_with('#') {
            header_comments.push(line);
            continue;
        }
        if line.is_empty() {
            continue;
        }
        in_header = false;
        raw_lines.insert(line);
        if let Some((key, val)) = line.split_once('=') {
            if !key.is_empty() && !line.starts_with('#') {
                *key_counts.entry(key).or_insert(0) += 1;
                kv.insert(key, (val, line));
                items.push(IniItem::Kv { key, raw: line });
                continue;
            }
        }
        items.push(IniItem::Raw(line));
    }

    ParsedIni {
        header_comments,
        items,
        kv,
        key_counts,
        raw_lines,
    }
}

fn parse_pages_list(val: &str) -> Vec<u32> {
    val.split(',')
        .filter_map(|tok| tok.trim().parse::<u32>().ok().filter(|&id| id > 0))
        .collect()
}

fn format_pages_list(pages: &[u32]) -> String {
    let mut out = String::new();
    for (i, id) in pages.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&id.to_string());
    }
    out
}

fn dedup_preserve_order(ids: &[u32]) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for &id in ids {
        if seen.insert(id) {
            out.push(id);
        }
    }
    out
}

/// Three-way merge of the `pages` id sequence.
///
/// If only one side changed relative to `base`, that side wins (preserving pure reorders).
/// Otherwise: start from `remote` order, drop ids removed locally since `base`, then insert
/// each local-added id after its nearest preceding id in `local` that exists in the result
/// (or at the start if none precedes it in the result).
/// `removed_pages` lists every id present in `base` that is absent from the merged result.
fn merge_page_sequences(base: &[u32], local: &[u32], remote: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let merged = if local == base {
        dedup_preserve_order(remote)
    } else if remote == base {
        dedup_preserve_order(local)
    } else {
        let base_set: HashSet<u32> = base.iter().copied().collect();
        let local_set: HashSet<u32> = local.iter().copied().collect();

        let mut result = Vec::with_capacity(remote.len() + local.len());
        let mut in_result = HashSet::new();
        for &id in remote {
            if base_set.contains(&id) && !local_set.contains(&id) {
                continue;
            }
            if in_result.insert(id) {
                result.push(id);
            }
        }

        for (i, &id) in local.iter().enumerate() {
            if base_set.contains(&id) || in_result.contains(&id) {
                continue;
            }
            let insert_at = local[..i]
                .iter()
                .rev()
                .find_map(|prev| result.iter().position(|&r| r == *prev).map(|p| p + 1))
                .unwrap_or(0);
            result.insert(insert_at, id);
            in_result.insert(id);
        }
        result
    };

    let merged_set: HashSet<u32> = merged.iter().copied().collect();
    let mut removed_seen = HashSet::new();
    let mut removed_pages = Vec::new();
    for &id in base {
        if !merged_set.contains(&id) && removed_seen.insert(id) {
            removed_pages.push(id);
        }
    }

    (merged, removed_pages)
}

fn merge_scalar<'a>(
    key: &str,
    base: Option<&'a str>,
    local: Option<&'a str>,
    remote: Option<&'a str>,
    log: &mut Vec<String>,
) -> Option<&'a str> {
    if local == remote || local == base {
        remote
    } else if remote == base {
        local
    } else {
        log.push(format!(
            "notebook.ini: key '{}' changed on both sides (local={:?}, remote={:?}); keeping remote",
            key, local, remote
        ));
        remote
    }
}

/// Three-way merge of `notebook.ini`.
///
/// Returns `Err` if `local` or `remote` lacks a `pages` key, or if a non-empty `base`
/// lacks a `pages` key (an empty `base` is valid and represents a first sync).
pub fn merge_notebook_ini(base: &str, local: &str, remote: &str) -> Result<IniMerge, String> {
    let b = parse_ini(base);
    let l = parse_ini(local);
    let r = parse_ini(remote);

    if !base.trim().is_empty() && !b.kv.contains_key("pages") {
        return Err("base notebook.ini is missing 'pages' key".to_string());
    }
    if !l.kv.contains_key("pages") {
        return Err("local notebook.ini is missing 'pages' key".to_string());
    }
    if !r.kv.contains_key("pages") {
        return Err("remote notebook.ini is missing 'pages' key".to_string());
    }

    let base_pages = b
        .kv
        .get("pages")
        .map(|(v, _)| parse_pages_list(v))
        .unwrap_or_default();
    let local_pages = l
        .kv
        .get("pages")
        .map(|(v, _)| parse_pages_list(v))
        .unwrap_or_default();
    let remote_pages = r
        .kv
        .get("pages")
        .map(|(v, _)| parse_pages_list(v))
        .unwrap_or_default();

    let (merged_pages, removed_pages) =
        merge_page_sequences(&base_pages, &local_pages, &remote_pages);
    let merged_pages_str = format_pages_list(&merged_pages);

    let min_next_page_id = merged_pages
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let local_next = l
        .kv
        .get("next_page_id")
        .and_then(|(v, _)| v.trim().parse::<u32>().ok());
    let remote_next = r
        .kv
        .get("next_page_id")
        .and_then(|(v, _)| v.trim().parse::<u32>().ok());
    let merged_next_page_id = local_next
        .unwrap_or(0)
        .max(remote_next.unwrap_or(0))
        .max(min_next_page_id);

    let mut log = Vec::new();
    let mut out_lines: Vec<String> = Vec::new();
    let mut unknown_bytes: usize = 0;

    // Header comments: keep once from remote (or local if remote has no content).
    let header_src = if r.header_comments.is_empty() && r.items.is_empty() {
        &l.header_comments
    } else {
        &r.header_comments
    };
    let mut seen_headers = HashSet::new();
    for &h in header_src {
        if seen_headers.insert(h) {
            out_lines.push(h.to_string());
        }
    }

    let mut emitted_keys: HashSet<&str> = HashSet::new();
    let mut emitted_raw: HashSet<&str> = HashSet::new();

    let is_multi_unknown = |key: &str| -> bool {
        !is_known_key(key)
            && (b.key_counts.get(key).copied().unwrap_or(0) > 1
                || l.key_counts.get(key).copied().unwrap_or(0) > 1
                || r.key_counts.get(key).copied().unwrap_or(0) > 1)
    };

    let emit_key = |key: &str,
                    out_lines: &mut Vec<String>,
                    log: &mut Vec<String>,
                    unknown_bytes: &mut usize| {
        match key {
            "pages" => {
                out_lines.push(format!("pages={merged_pages_str}"));
            }
            "next_page_id" => {
                out_lines.push(format!("next_page_id={merged_next_page_id}"));
            }
            "modified" => {
                let lm = l
                    .kv
                    .get("modified")
                    .and_then(|(v, _)| v.trim().parse::<i64>().ok());
                let rm = r
                    .kv
                    .get("modified")
                    .and_then(|(v, _)| v.trim().parse::<i64>().ok());
                match (lm, rm) {
                    (Some(lv), Some(rv)) => out_lines.push(format!("modified={}", lv.max(rv))),
                    (Some(lv), None) => out_lines.push(format!("modified={lv}")),
                    (None, Some(rv)) => out_lines.push(format!("modified={rv}")),
                    (None, None) => {
                        let bv = b.kv.get("modified").map(|(v, _)| *v);
                        let lv = l.kv.get("modified").map(|(v, _)| *v);
                        let rv = r.kv.get("modified").map(|(v, _)| *v);
                        if let Some(v) = merge_scalar("modified", bv, lv, rv, log) {
                            out_lines.push(format!("modified={v}"));
                        }
                    }
                }
            }
            "last_page" => {
                if let Some((v, _)) = r.kv.get("last_page").or_else(|| l.kv.get("last_page")) {
                    out_lines.push(format!("last_page={v}"));
                }
            }
            k if is_known_key(k) => {
                let bv = b.kv.get(k).map(|(v, _)| *v);
                let lv = l.kv.get(k).map(|(v, _)| *v);
                let rv = r.kv.get(k).map(|(v, _)| *v);
                if let Some(v) = merge_scalar(k, bv, lv, rv, log) {
                    out_lines.push(format!("{k}={v}"));
                }
            }
            k => {
                // Single-valued unknown key: preserve original text line verbatim.
                let br = b.kv.get(k).map(|(_, raw)| *raw);
                let lr = l.kv.get(k).map(|(_, raw)| *raw);
                let rr = r.kv.get(k).map(|(_, raw)| *raw);
                if let Some(raw) = merge_scalar(k, br, lr, rr, log) {
                    *unknown_bytes += raw.len() + 1;
                    out_lines.push(raw.to_string());
                }
            }
        }
    };

    // 1. Remote's keys and lines in remote's order.
    for item in &r.items {
        match *item {
            IniItem::Kv { key, .. } if !is_multi_unknown(key) => {
                if emitted_keys.insert(key) {
                    emit_key(key, &mut out_lines, &mut log, &mut unknown_bytes);
                }
            }
            IniItem::Kv { raw, .. } | IniItem::Raw(raw) => {
                if b.raw_lines.contains(raw) && !l.raw_lines.contains(raw) {
                    continue;
                }
                if emitted_raw.insert(raw) {
                    unknown_bytes += raw.len() + 1;
                    out_lines.push(raw.to_string());
                }
            }
        }
    }

    // 2. Keys and lines that only local has, in local's order.
    for item in &l.items {
        match *item {
            IniItem::Kv { key, .. } if !is_multi_unknown(key) => {
                if emitted_keys.insert(key) {
                    emit_key(key, &mut out_lines, &mut log, &mut unknown_bytes);
                }
            }
            IniItem::Kv { raw, .. } | IniItem::Raw(raw) => {
                if !b.raw_lines.contains(raw) && emitted_raw.insert(raw) {
                    unknown_bytes += raw.len() + 1;
                    out_lines.push(raw.to_string());
                }
            }
        }
    }

    if merged_pages.len() > MAX_NOTEBOOK_PAGES {
        log.push(format!(
            "notebook.ini: merged pages has {} ids (exceeds {} page limit)",
            merged_pages.len(),
            MAX_NOTEBOOK_PAGES
        ));
    }
    if unknown_bytes > MAX_UNKNOWN_LINES_BYTES {
        log.push(format!(
            "notebook.ini: unknown lines total {} bytes (exceeds {} byte limit)",
            unknown_bytes, MAX_UNKNOWN_LINES_BYTES
        ));
    }

    let mut text = out_lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }

    Ok(IniMerge {
        text,
        removed_pages,
        log,
    })
}

fn split_header_and_body(text: &str) -> (Vec<&str>, Vec<&str>) {
    let mut headers = Vec::new();
    let mut body = Vec::new();
    let mut in_header = true;
    for line in text.lines() {
        if in_header && line.starts_with('#') {
            headers.push(line);
            continue;
        }
        in_header = false;
        if !line.is_empty() {
            body.push(line);
        }
    }
    (headers, body)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LineId<'a> {
    Key(&'a str),
    Seeded(&'a str, &'a str),
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Identifies lines that represent the same logical record across `base`/`local`/`remote`:
/// - `link.<digits>=<seed>,...`, `area.<digits>=<seed>,...`, `outline.<digits>=<seed>,...`,
///   and `web.<digits>=<seed>,...` are identified by `(text before '=', seed)`
///   (`docs/FORMAT.md`: Links, Web links, Document links).
/// - `name.<digits>=...` and `p<digits>=...` are identified by text before '='.
/// - Every other line (bare folder names, comments, seedless/unknown lines) has no identity
///   and is merged by plain 3-way line union.
fn line_identity(line: &str) -> Option<LineId<'_>> {
    if line.starts_with('#') {
        return None;
    }
    let (key, val) = line.split_once('=')?;
    for prefix in ["link.", "area.", "outline.", "web."] {
        if let Some(rest) = key.strip_prefix(prefix) {
            if is_ascii_digits(rest) {
                if let Some((seed, _)) = val.split_once(',') {
                    if !seed.is_empty() {
                        return Some(LineId::Seeded(key, seed));
                    }
                }
            }
            return None;
        }
    }
    if let Some(rest) = key.strip_prefix("name.") {
        return is_ascii_digits(rest).then_some(LineId::Key(key));
    }
    if let Some(rest) = key.strip_prefix('p') {
        return is_ascii_digits(rest).then_some(LineId::Key(key));
    }
    None
}

fn index_identified_lines<'a>(body: &[&'a str]) -> HashMap<LineId<'a>, &'a str> {
    let mut map = HashMap::new();
    for &line in body {
        if let Some(id) = line_identity(line) {
            map.insert(id, line);
        }
    }
    map
}

/// The keys (sorted) that `local` and `remote` both changed, each in its own way, since `base`:
/// `merge_lines` settles these by taking remote's line, or dropping the line if remote did.
pub fn line_clashes(base: &str, local: &str, remote: &str) -> Vec<String> {
    let base_id = index_identified_lines(&split_header_and_body(base).1);
    let local_id = index_identified_lines(&split_header_and_body(local).1);
    let remote_id = index_identified_lines(&split_header_and_body(remote).1);
    let mut keys: Vec<String> = base_id
        .keys()
        .chain(local_id.keys())
        .chain(remote_id.keys())
        .filter(|id| {
            let (b, l, r) = (base_id.get(id), local_id.get(id), remote_id.get(id));
            l != r && l != b && r != b
        })
        .map(|id| match id {
            LineId::Key(key) | LineId::Seeded(key, _) => key.to_string(),
        })
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// Three-way line-level merge for independent-line files (`nav.ini`, `links.ini`,
/// `weblinks.ini`, `doclinks.ini`, `bg/pages.ini`, `folders.ini`): remote lines in order,
/// minus lines local removed since `base`, plus lines local added since `base`.
///
/// Lines with a structural identity (`link.`/`area.`/`outline.`/`web.` keyed by
/// `(key, seed)`, and `name.<digits>=`/`p<digits>=` keyed by `key`) are 3-way merged by
/// identity: if one side changed, the changed side wins; if both sides changed since
/// `base`, only remote's line is kept; distinct identities are all kept. Every other line
/// (including `folders.ini` bare names and comments) is merged by plain 3-way union.
/// Leading `#` comment header lines are kept once from remote (or from local when remote
/// is empty).
pub fn merge_lines(base: &str, local: &str, remote: &str) -> String {
    let (_, base_body) = split_header_and_body(base);
    let (local_headers, local_body) = split_header_and_body(local);
    let (remote_headers, remote_body) = split_header_and_body(remote);

    let base_set: HashSet<&str> = base_body.iter().copied().collect();
    let local_set: HashSet<&str> = local_body.iter().copied().collect();

    let base_id = index_identified_lines(&base_body);
    let local_id = index_identified_lines(&local_body);
    let remote_id = index_identified_lines(&remote_body);

    let mut out: Vec<&str> = Vec::new();

    let header_src = if remote_headers.is_empty() && remote_body.is_empty() {
        &local_headers
    } else {
        &remote_headers
    };
    let mut seen_headers = HashSet::new();
    for &h in header_src {
        if seen_headers.insert(h) {
            out.push(h);
        }
    }

    let mut seen_body = HashSet::new();
    let mut emitted_ids = HashSet::new();

    let choose_identified = |id: LineId<'_>| {
        let bk = base_id.get(&id).copied();
        let lk = local_id.get(&id).copied();
        let rk = remote_id.get(&id).copied();
        if lk == rk || lk == bk {
            rk
        } else if rk == bk {
            lk
        } else {
            rk
        }
    };

    for &line in &remote_body {
        if let Some(id) = line_identity(line) {
            if emitted_ids.insert(id) {
                if let Some(chosen) = choose_identified(id) {
                    if seen_body.insert(chosen) {
                        out.push(chosen);
                    }
                }
            }
            continue;
        }
        if base_set.contains(line) && !local_set.contains(line) {
            continue;
        }
        if seen_body.insert(line) {
            out.push(line);
        }
    }
    for &line in &local_body {
        if let Some(id) = line_identity(line) {
            if emitted_ids.insert(id) {
                if let Some(chosen) = choose_identified(id) {
                    if seen_body.insert(chosen) {
                        out.push(chosen);
                    }
                }
            }
            continue;
        }
        if !base_set.contains(line) && seen_body.insert(line) {
            out.push(line);
        }
    }

    if out.is_empty() {
        return String::new();
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// Returns sorted, deduplicated page ids added on both `local_ini` and `remote_ini`
/// since `base_ini`.
pub fn clashing_pages(base_ini: &str, local_ini: &str, remote_ini: &str) -> Vec<u32> {
    let extract = |ini: &str| -> Vec<u32> {
        parse_ini(ini)
            .kv
            .get("pages")
            .map(|(v, _)| parse_pages_list(v))
            .unwrap_or_default()
    };

    let base_set: HashSet<u32> = extract(base_ini).into_iter().collect();
    let remote_added: HashSet<u32> = extract(remote_ini)
        .into_iter()
        .filter(|id| !base_set.contains(id))
        .collect();

    let mut clash: Vec<u32> = extract(local_ini)
        .into_iter()
        .filter(|id| !base_set.contains(id) && remote_added.contains(id))
        .collect();
    clash.sort_unstable();
    clash.dedup();
    clash
}

fn split_line_eol(seg: &str) -> (&str, &str) {
    if let Some(stripped) = seg.strip_suffix("\r\n") {
        (stripped, "\r\n")
    } else if let Some(stripped) = seg.strip_suffix('\n') {
        (stripped, "\n")
    } else {
        (seg, "")
    }
}

fn rewrite_notebook_ini_page_id(text: &str, old: u32, new: u32) -> Option<String> {
    let old_str = old.to_string();
    let new_str = new.to_string();

    let mentions_old = text.lines().any(|line| {
        line.strip_prefix("pages=")
            .is_some_and(|val| val.split(',').any(|tok| tok.trim() == old_str))
    });
    if !mentions_old {
        return None;
    }

    let mut out = String::with_capacity(text.len());
    for seg in text.split_inclusive('\n') {
        let (line, eol) = split_line_eol(seg);
        if let Some(val) = line.strip_prefix("pages=") {
            out.push_str("pages=");
            for (i, tok) in val.split(',').enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if tok.trim() == old_str {
                    out.push_str(&new_str);
                } else {
                    out.push_str(tok);
                }
            }
            out.push_str(eol);
        } else if let Some(val) = line.strip_prefix("next_page_id=") {
            if let Ok(n) = val.trim().parse::<u32>() {
                if n <= new {
                    out.push_str("next_page_id=");
                    out.push_str(&new.saturating_add(1).to_string());
                    out.push_str(eol);
                    continue;
                }
            }
            out.push_str(seg);
        } else {
            out.push_str(seg);
        }
    }
    Some(out)
}

fn rewrite_prefixed_page_id(text: &str, prefix: &str, old: u32, new: u32) -> Option<String> {
    let old_key = format!("{prefix}{old}=");
    let new_key = format!("{prefix}{new}=");
    let mut out = String::with_capacity(text.len());
    let mut changed = false;

    for seg in text.split_inclusive('\n') {
        let (line, eol) = split_line_eol(seg);
        if let Some(val) = line.strip_prefix(&old_key) {
            changed = true;
            out.push_str(&new_key);
            out.push_str(val);
            out.push_str(eol);
        } else {
            out.push_str(seg);
        }
    }

    if changed { Some(out) } else { None }
}

fn rewrite_link_lines_page_id(text: &str, old: u32, new: u32) -> Option<String> {
    let old_str = old.to_string();
    let new_str = new.to_string();
    let old_target = format!("p{old}");
    let new_target = format!("p{new}");
    let mut out = String::with_capacity(text.len());
    let mut changed = false;

    for seg in text.split_inclusive('\n') {
        let (line, eol) = split_line_eol(seg);
        if let Some(rest) = line.strip_prefix("link.") {
            if let Some((pid_part, val)) = rest.split_once('=') {
                let pid_matches = pid_part == old_str;
                let new_val = match val.split_once(',') {
                    Some((seed, target)) if target == old_target => {
                        Some(format!("{seed},{new_target}"))
                    }
                    _ => None,
                };
                if pid_matches || new_val.is_some() {
                    changed = true;
                    out.push_str("link.");
                    out.push_str(if pid_matches { &new_str } else { pid_part });
                    out.push('=');
                    match new_val {
                        Some(v) => out.push_str(&v),
                        None => out.push_str(val),
                    }
                    out.push_str(eol);
                    continue;
                }
            }
        }
        out.push_str(seg);
    }

    if changed { Some(out) } else { None }
}

fn rewrite_links_ini_page_id(text: &str, old: u32, new: u32) -> Option<String> {
    let mut current = rewrite_link_lines_page_id(text, old, new);
    for prefix in ["area.", "outline."] {
        let src = current.as_deref().unwrap_or(text);
        if let Some(updated) = rewrite_prefixed_page_id(src, prefix, old, new) {
            current = Some(updated);
        }
    }
    current
}

fn rewrite_source_ini_page_id(text: &str, old: u32, new: u32) -> Option<String> {
    let old_str = old.to_string();
    let new_str = new.to_string();
    let mut out = String::with_capacity(text.len());
    let mut changed = false;

    for seg in text.split_inclusive('\n') {
        let (line, eol) = split_line_eol(seg);
        if let Some((key, val)) = line.split_once('=') {
            if let Some(rest) = key.strip_prefix("page.") {
                if let Some((book_page, page_count)) = rest.split_once('.') {
                    let valid_key = !book_page.is_empty()
                        && book_page.bytes().all(|b| b.is_ascii_digit())
                        && !page_count.is_empty()
                        && page_count.bytes().all(|b| b.is_ascii_digit());
                    if valid_key && val == old_str {
                        changed = true;
                        out.push_str(key);
                        out.push('=');
                        out.push_str(&new_str);
                        out.push_str(eol);
                        continue;
                    }
                }
            }
        }
        out.push_str(seg);
    }

    if changed { Some(out) } else { None }
}

fn rewrite_erased_txt_page_id(text: &str, old: u32, new: u32) -> Option<String> {
    let old_str = old.to_string();
    let new_str = new.to_string();
    let mut out = String::with_capacity(text.len());
    let mut changed = false;

    for seg in text.split_inclusive('\n') {
        let (line, eol) = split_line_eol(seg);
        if !line.starts_with('#') && line.trim() == old_str {
            changed = true;
            out.push_str(&new_str);
            out.push_str(eol);
        } else {
            out.push_str(seg);
        }
    }

    if changed { Some(out) } else { None }
}

/// Renumbers page `old` to `new` inside a notebook directory.
///
/// Fails without modifying any file if `old == 0`, `new == 0`, both `p<old>.qpg` and
/// `p<new>.qpg` exist (`AlreadyExists`), neither exists (`NotFound`), or any referenced
/// metadata file cannot be read.
///
/// Resumable if interrupted after renaming the page file: when `p<old>.qpg` is missing
/// and `p<new>.qpg` already exists, skips the rename and finishes rewriting any metadata
/// files that still reference `old`.
///
/// Atomically rewrites only those files among `notebook.ini`, `nav.ini`, `links.ini`,
/// `bg/pages.ini`, `doclinks.ini`, `weblinks.ini`, `source.ini`, and `erased.txt` that
/// actually reference `old` by page id.
pub fn renumber_page(nb_dir: &Path, old: u32, new: u32) -> io::Result<()> {
    match renumber_page_with(nb_dir, old, new, |commit| {
        commit()?;
        Ok(true)
    })? {
        RenumberOutcome::Committed => Ok(()),
        RenumberOutcome::Busy => Err(io::Error::other("notebook is busy")),
        RenumberOutcome::Changed => Err(io::Error::other("notebook changed during renumber")),
    }
}

/// Like `renumber_page`, preparing all temporary rewritten files outside `gate_commit` and
/// performing the final renames inside a single `gate_commit` call.
///
/// Inside the commit closure, re-checks `p<old>.qpg`, `p<new>.qpg`, and every metadata file to be
/// rewritten against the snapshot captured when they were inspected/read. Returns:
/// - `Ok(RenumberOutcome::Busy)` when `gate_commit` rejects (notebook became busy),
/// - `Ok(RenumberOutcome::Changed)` without modifying any target file when any target changed,
/// - `Ok(RenumberOutcome::Committed)` when all renames succeeded.
pub fn renumber_page_with<F>(
    nb_dir: &Path,
    old: u32,
    new: u32,
    mut gate_commit: F,
) -> io::Result<RenumberOutcome>
where
    F: FnMut(&mut dyn FnMut() -> io::Result<()>) -> io::Result<bool>,
{
    if old == 0 || new == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "page ids must be positive",
        ));
    }
    if old == new {
        return Ok(RenumberOutcome::Committed);
    }

    let src = nb_dir.join(format!("p{old}.qpg"));
    let dst = nb_dir.join(format!("p{new}.qpg"));

    let src_expected = snapshot_local_file(&src)?;
    let dst_expected = snapshot_local_file(&dst)?;

    let need_rename = match (&src_expected, &dst_expected) {
        (ExpectedLocal::Present(_), ExpectedLocal::Present(_)) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("target page file already exists: {}", dst.display()),
            ));
        }
        (ExpectedLocal::Absent, ExpectedLocal::Absent) => {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("source page file not found: {}", src.display()),
            ));
        }
        (ExpectedLocal::Stale, _) | (_, ExpectedLocal::Stale) => {
            return Ok(RenumberOutcome::Changed);
        }
        (ExpectedLocal::Present(_), ExpectedLocal::Absent) => true,
        (ExpectedLocal::Absent, ExpectedLocal::Present(_)) => false,
    };

    // Plan all text rewrites in memory before mutating disk so read failures leave no partial state.
    // Keep notebook.ini last so metadata referencing the new page id commits last.
    type PageRewriter = fn(&str, u32, u32) -> Option<String>;
    let candidates: [(PathBuf, PageRewriter); 8] = [
        (nb_dir.join("source.ini"), rewrite_source_ini_page_id),
        (nb_dir.join("erased.txt"), rewrite_erased_txt_page_id),
        (nb_dir.join("bg").join("pages.ini"), |t, o, n| {
            rewrite_prefixed_page_id(t, "p", o, n)
        }),
        (nb_dir.join("links.ini"), rewrite_links_ini_page_id),
        (nb_dir.join("doclinks.ini"), rewrite_links_ini_page_id),
        (nb_dir.join("weblinks.ini"), |t, o, n| {
            rewrite_prefixed_page_id(t, "web.", o, n)
        }),
        (nb_dir.join("nav.ini"), |t, o, n| {
            rewrite_prefixed_page_id(t, "name.", o, n)
        }),
        (nb_dir.join("notebook.ini"), rewrite_notebook_ini_page_id),
    ];

    let mut pending_writes: Vec<(PathBuf, String, ExpectedLocal)> = Vec::new();
    for (path, rewriter) in candidates {
        match read_local_with_snap(&path) {
            Ok((bytes, snap)) => {
                let content = String::from_utf8(bytes)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                if let Some(updated) = rewriter(&content, old, new) {
                    if matches!(snap, ExpectedLocal::Stale) {
                        return Ok(RenumberOutcome::Changed);
                    }
                    pending_writes.push((path, updated, snap));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }

    if !need_rename && pending_writes.is_empty() {
        return Ok(RenumberOutcome::Committed);
    }

    struct CleanupTmps(Vec<PathBuf>);
    impl Drop for CleanupTmps {
        fn drop(&mut self) {
            for p in &self.0 {
                let _ = fs::remove_file(p);
            }
        }
    }

    let mut tmps = CleanupTmps(Vec::with_capacity(pending_writes.len()));
    let mut prepared: Vec<(PathBuf, PathBuf, ExpectedLocal)> =
        Vec::with_capacity(pending_writes.len());
    for (path, updated, expected) in pending_writes {
        let tmp = unique_gsync_tmp_near(&path, "gsync");
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        tmps.0.push(tmp.clone());
        f.write_all(updated.as_bytes())?;
        f.sync_all()?;
        prepared.push((tmp, path, expected));
    }

    let wrote_any = !prepared.is_empty();
    let mut changed = false;
    let gate_ok = gate_commit(&mut || {
        if !local_matches_expected(&src, &src_expected)?
            || !local_matches_expected(&dst, &dst_expected)?
        {
            changed = true;
            return Ok(());
        }
        for (_tmp, path, expected) in &prepared {
            if !local_matches_expected(path, expected)? {
                changed = true;
                return Ok(());
            }
        }
        if need_rename {
            fs::rename(&src, &dst)?;
        }
        for (tmp, path, _expected) in &prepared {
            fs::rename(tmp, path)?;
            if let Some(parent) = path.parent() {
                if let Ok(dir) = fs::File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
        }
        if need_rename || wrote_any {
            if let Ok(dir) = fs::File::open(nb_dir) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })?;

    if !gate_ok {
        return Ok(RenumberOutcome::Busy);
    }
    if changed {
        return Ok(RenumberOutcome::Changed);
    }
    tmps.0.clear();
    Ok(RenumberOutcome::Committed)
}

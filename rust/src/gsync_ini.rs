//! Three-way merge for `notebook.ini` and line-list files (`nav.ini`, `links.ini`,
//! `doclinks.ini`, `bg/pages.ini`, `folders.ini`), plus page-id clash detection and
//! atomic page renumbering for Drive sync (docs/FORMAT.md).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Result of three-way merging a `notebook.ini` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniMerge {
    pub text: String,
    pub removed_pages: Vec<u32>,
    pub log: Vec<String>,
}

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
pub fn merge_notebook_ini(base: &str, local: &str, remote: &str) -> IniMerge {
    let b = parse_ini(base);
    let l = parse_ini(local);
    let r = parse_ini(remote);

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
        .max(if l.kv.contains_key("pages") || r.kv.contains_key("pages") {
            min_next_page_id
        } else {
            0
        });

    let mut log = Vec::new();
    let mut out_lines: Vec<String> = Vec::new();

    // Header comments: keep once from remote (or local if remote has no content).
    let header_src = if !r.header_comments.is_empty() {
        &r.header_comments
    } else if r.items.is_empty() {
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

    let emit_key = |key: &str, out_lines: &mut Vec<String>, log: &mut Vec<String>| {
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
                    emit_key(key, &mut out_lines, &mut log);
                }
            }
            IniItem::Kv { raw, .. } | IniItem::Raw(raw) => {
                if b.raw_lines.contains(raw) && !l.raw_lines.contains(raw) {
                    continue;
                }
                if emitted_raw.insert(raw) {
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
                    emit_key(key, &mut out_lines, &mut log);
                }
            }
            IniItem::Kv { raw, .. } | IniItem::Raw(raw) => {
                if !b.raw_lines.contains(raw) && emitted_raw.insert(raw) {
                    out_lines.push(raw.to_string());
                }
            }
        }
    }

    let mut text = out_lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }

    IniMerge {
        text,
        removed_pages,
        log,
    }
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

/// Three-way line-level union for independent-line files (`nav.ini`, `links.ini`,
/// `doclinks.ini`, `bg/pages.ini`, `folders.ini`): remote lines in order, minus lines
/// local removed since `base`, plus lines local added since `base`. Leading `#` comment
/// header lines are kept once from remote (or from local when remote is empty).
pub fn merge_lines(base: &str, local: &str, remote: &str) -> String {
    let (_, base_body) = split_header_and_body(base);
    let (local_headers, local_body) = split_header_and_body(local);
    let (remote_headers, remote_body) = split_header_and_body(remote);

    let base_set: HashSet<&str> = base_body.iter().copied().collect();
    let local_set: HashSet<&str> = local_body.iter().copied().collect();

    let mut out: Vec<&str> = Vec::new();

    let header_src = if !remote_headers.is_empty() {
        &remote_headers
    } else if remote_body.is_empty() {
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
    for &line in &remote_body {
        if base_set.contains(line) && !local_set.contains(line) {
            continue;
        }
        if seen_body.insert(line) {
            out.push(line);
        }
    }
    for &line in &local_body {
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

fn rewrite_links_ini_page_id(text: &str, old: u32, new: u32) -> Option<String> {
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
        } else if let Some(rest) = line.strip_prefix("area.") {
            if let Some((pid_part, val)) = rest.split_once('=') {
                if pid_part == old_str {
                    changed = true;
                    out.push_str("area.");
                    out.push_str(&new_str);
                    out.push('=');
                    out.push_str(val);
                    out.push_str(eol);
                    continue;
                }
            }
        } else if let Some(rest) = line.strip_prefix("outline.") {
            if let Some((pid_part, val)) = rest.split_once('=') {
                if pid_part == old_str {
                    changed = true;
                    out.push_str("outline.");
                    out.push_str(&new_str);
                    out.push('=');
                    out.push_str(val);
                    out.push_str(eol);
                    continue;
                }
            }
        }
        out.push_str(seg);
    }

    if changed { Some(out) } else { None }
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    {
        let mut f = fs::File::create(&tmp)?;
        if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// Renumbers page `old` to `new` inside a notebook directory.
///
/// Fails without modifying any file if `old == 0`, `new == 0`, `p<new>.qpg` already exists,
/// `p<old>.qpg` does not exist, or any referenced metadata file cannot be read.
/// Renames `p<old>.qpg` to `p<new>.qpg` and atomically rewrites only those files among
/// `notebook.ini`, `nav.ini`, `links.ini`, `bg/pages.ini`, and `doclinks.ini` that actually
/// reference `old` by page id.
pub fn renumber_page(nb_dir: &Path, old: u32, new: u32) -> io::Result<()> {
    if old == 0 || new == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "page ids must be positive",
        ));
    }
    if old == new {
        return Ok(());
    }

    let src = nb_dir.join(format!("p{old}.qpg"));
    let dst = nb_dir.join(format!("p{new}.qpg"));

    if fs::symlink_metadata(&dst).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("target page file already exists: {}", dst.display()),
        ));
    }
    fs::symlink_metadata(&src)?;

    // Plan all text rewrites in memory before mutating disk so read failures leave no partial state.
    type PageRewriter = fn(&str, u32, u32) -> Option<String>;
    let candidates: [(PathBuf, PageRewriter); 5] = [
        (nb_dir.join("notebook.ini"), rewrite_notebook_ini_page_id),
        (nb_dir.join("nav.ini"), |t, o, n| {
            rewrite_prefixed_page_id(t, "name.", o, n)
        }),
        (nb_dir.join("links.ini"), rewrite_links_ini_page_id),
        (nb_dir.join("bg").join("pages.ini"), |t, o, n| {
            rewrite_prefixed_page_id(t, "p", o, n)
        }),
        (nb_dir.join("doclinks.ini"), rewrite_links_ini_page_id),
    ];

    let mut pending_writes: Vec<(PathBuf, String)> = Vec::new();
    for (path, rewriter) in candidates {
        match fs::read_to_string(&path) {
            Ok(content) => {
                if let Some(updated) = rewriter(&content, old, new) {
                    pending_writes.push((path, updated));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }

    fs::rename(&src, &dst)?;
    for (path, updated) in pending_writes {
        write_file_atomic(&path, updated.as_bytes())?;
    }
    if let Ok(dir) = fs::File::open(nb_dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

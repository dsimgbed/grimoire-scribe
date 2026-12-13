//! "Send to…": the destinations a notebook can be sent to (`send/destinations.ini`), which folders
//! each applies to, and the upload path template. Pure text handling, no I/O beyond reading the file.
//! Design: docs/superpowers/specs/2026-11-30-grimoire-send-to-github-design.md, section 1.

use crate::prelude::*;
use std::path::Path;

pub const SEND_DESTINATIONS_FILE: &str = "destinations.ini";

/// Cap on destinations.ini, far above any real file.
const SEND_CONFIG_MAX: usize = 64 * 1024;
/// Cap handed to `export_safe_name` for each name placed in a path.
const SEND_NAME_CAP: usize = 96;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Destination {
    pub key: String,
    pub label: String,
    pub repo: String,
    pub branch: String,
    pub path: String,
    pub folders: Vec<String>,
    pub prompt: String,
    pub prompts: Vec<String>,
    pub ocr: bool,
    /// fork: Two-way GitHub: the repo folder fetched into the Library (`fetch = to-kindle/`), ending in `/`;
    /// empty: this destination never fetches (github_fetch.rs).
    pub fetch: String,
}

pub struct PathVars<'a> {
    pub folder: &'a str,
    pub notebook: &'a str,
    pub date: &'a str,
    pub id: &'a str,
}

/// A line without its inline comment (whitespace, then `;` or `#`), trimmed.
fn strip_inline(line: &str) -> &str {
    let b = line.as_bytes();
    for i in 1..b.len() {
        if (b[i] == b';' || b[i] == b'#') && b[i - 1].is_ascii_whitespace() {
            return line[..i].trim();
        }
    }
    line.trim()
}

fn split_list(v: &str) -> Vec<String> {
    v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

fn repo_ok(repo: &str) -> bool {
    let part = |p: &str| !p.is_empty() && p.bytes().any(|c| c != b'.') && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c));
    match repo.split_once('/') {
        Some((o, n)) => part(o) && part(n),
        None => false,
    }
}

/// fork: Two-way GitHub: a `fetch` folder as a relative repo path ending in `/` (empty and `.` segments
/// dropped), or None for one that is absolute, empty or has a `..` segment.
fn fetch_folder(v: &str) -> Option<String> {
    if v.starts_with('/') {
        return None;
    }
    let segs: Vec<&str> = v.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if segs.is_empty() || segs.contains(&"..") {
        return None;
    }
    Some(format!("{}/", segs.join("/")))
}

/// Why a section is unusable, if it is.
fn section_problem(d: &Destination) -> Option<&'static str> {
    if !repo_ok(&d.repo) {
        Some("repo must be owner/name")
    } else if d.path.is_empty() {
        Some("path is empty")
    } else if d.path.starts_with('/') {
        Some("path must be relative")
    } else if d.path.split('/').any(|s| s == "..") {
        Some("path must not contain '..'")
    } else {
        None
    }
}

/// Parses destinations.ini text: the valid destinations in file order, and a warning for each problem.
pub fn send_parse_destinations(text: &str) -> (Vec<Destination>, Vec<String>) {
    struct Raw {
        d: Destination,
        prompts_set: bool,
        ocr_set: bool,
        dup: bool,
    }
    let mut warns: Vec<String> = Vec::new();
    let mut secs: Vec<Raw> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let key = rest.split(']').next().unwrap_or("").trim().to_string();
            let dup = key.is_empty() || seen.contains(&key);
            if key.is_empty() {
                warns.push("destinations: empty section header [] ignored".to_string());
            } else if dup {
                warns.push(format!("destinations: duplicate section [{key}] ignored"));
            } else {
                seen.push(key.clone());
            }
            secs.push(Raw {
                d: Destination { label: key.clone(), key, branch: "main".into(), ocr: true, ..Default::default() },
                prompts_set: false,
                ocr_set: false,
                dup,
            });
            continue;
        }
        let Some(sec) = secs.last_mut() else {
            warns.push("destinations: line before any section ignored".to_string());
            continue;
        };
        if sec.dup {
            continue;
        }
        let line = strip_inline(line);
        let Some((k, v)) = line.split_once('=') else {
            warns.push(format!("destinations: [{}] line without '=' ignored", sec.d.key));
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "label" => sec.d.label = v.to_string(),
            "repo" => sec.d.repo = v.to_string(),
            "branch" => sec.d.branch = v.to_string(),
            "path" => sec.d.path = v.to_string(),
            "folders" => sec.d.folders = split_list(v),
            "prompt" => sec.d.prompt = v.to_string(),
            "prompts" => {
                sec.d.prompts = split_list(v);
                sec.prompts_set = true;
            }
            "fetch" => match fetch_folder(v) { // fork: Two-way GitHub
                Some(f) => sec.d.fetch = f,
                None => warns.push(format!("destinations: [{}] bad fetch folder '{v}' ignored", sec.d.key)),
            },
            "ocr" => match parse_bool(v) {
                Some(b) => {
                    sec.d.ocr = b;
                    sec.ocr_set = true;
                }
                None => warns.push(format!("destinations: [{}] bad ocr value '{v}'", sec.d.key)),
            },
            _ => warns.push(format!("destinations: [{}] unknown key '{k}'", sec.d.key)),
        }
    }
    let mut out = Vec::new();
    for mut s in secs {
        if s.dup {
            continue;
        }
        if s.d.label.is_empty() {
            s.d.label = s.d.key.clone();
        }
        if s.d.branch.is_empty() {
            s.d.branch = "main".into();
        }
        if let Some(why) = section_problem(&s.d) {
            warns.push(format!("destinations: [{}] dropped: {why}", s.d.key));
            continue;
        }
        let d = &mut s.d;
        if !s.prompts_set && !d.prompt.is_empty() {
            d.prompts = vec![d.prompt.clone()];
        } else if !d.prompt.is_empty() && !d.prompts.contains(&d.prompt) {
            d.prompts.insert(0, d.prompt.clone());
        }
        out.push(s.d);
    }
    (out, warns)
}

/// Loads `<send_dir>/destinations.ini`. A missing or unreadable file is no destinations; warnings are logged.
pub fn send_load_destinations(send_dir: &Path) -> Vec<Destination> {
    let (dests, warns) = send_read_destinations(send_dir);
    for w in &warns {
        qlog!("%s", w.as_str());
    }
    dests
}

/// destinations.ini's destinations and its warnings, nothing logged (the More menu reads it on every draw;
/// the sheet's open logs them once). A missing or unreadable file: none of either.
pub fn send_read_destinations(send_dir: &Path) -> (Vec<Destination>, Vec<String>) {
    let path = send_dir.join(SEND_DESTINATIONS_FILE);
    let Some(bytes) = crate::util::read_file_max(&path.to_string_lossy(), SEND_CONFIG_MAX) else {
        return (Vec::new(), Vec::new());
    };
    send_parse_destinations(&String::from_utf8_lossy(&bytes))
}

/// `*` matches any run of characters (`/` too); everything else is literal, case-sensitive.
fn glob_match(pat: &[char], s: &[char]) -> bool {
    let (mut p, mut i) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while i < s.len() {
        if p < pat.len() && pat[p] == '*' {
            star = Some((p, i));
            p += 1;
        } else if p < pat.len() && pat[p] == s[i] {
            p += 1;
            i += 1;
        } else if let Some((sp, si)) = star {
            p = sp + 1;
            i = si + 1;
            star = Some((sp, si + 1));
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|&c| c == '*')
}

/// No patterns matches every folder; otherwise any pattern matching the whole folder string does.
pub fn send_folder_matches(patterns: &[String], folder: &str) -> bool {
    if patterns.is_empty() {
        return true;
    }
    let f: Vec<char> = folder.chars().collect();
    patterns.iter().any(|p| glob_match(&p.chars().collect::<Vec<_>>(), &f))
}

pub fn send_destinations_for(dests: &[Destination], folder: &str) -> Vec<Destination> {
    dests.iter().filter(|d| send_folder_matches(&d.folders, folder)).cloned().collect()
}

fn safe(s: &str) -> String {
    let mut o = String::new();
    export_safe_name(s, &mut o, SEND_NAME_CAP);
    o
}

/// Expands `{folder}`, `{notebook}`, `{date}`, `{id}` in a path template into a relative repo path.
pub fn send_expand_path(template: &str, v: &PathVars) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return Err("unclosed '{' in path".into());
        };
        match &after[..close] {
            "notebook" => out.push_str(&safe(v.notebook)),
            "id" => out.push_str(&safe(v.id)),
            "date" => out.push_str(v.date),
            "folder" => {
                let segs: Vec<String> = v.folder.split('/').filter(|s| !s.is_empty()).map(safe).collect();
                out.push_str(&segs.join("/"));
            }
            other => return Err(format!("unknown placeholder {{{other}}}")),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    let joined: Vec<&str> = out.split('/').filter(|s| !s.is_empty()).collect();
    if joined.is_empty() {
        return Err("path is empty".into());
    }
    if joined.iter().any(|s| *s == "." || *s == "..") {
        return Err("path has a '.' or '..' segment".into());
    }
    Ok(joined.join("/"))
}

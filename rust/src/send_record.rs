//! "Send to…": which repo path a notebook was last sent to (sent.tsv), UTC/local date text and the
//! `.grimoire.json` info file that travels beside the PDF.

use crate::prelude::*;
use crate::zotero_bridge::{json_bool_field, json_field, json_int_field};
use std::path::Path;

/// Lines: `nb_id \t dest_key \t repo_path \n`, in the send dir.
pub const SEND_STATE_FILE: &str = "sent.tsv";

fn state_path(send_dir: &Path) -> String {
    send_dir.join(SEND_STATE_FILE).to_string_lossy().into_owned()
}

/// The state file's text: empty when there is no file, None when there is one that cannot be read
/// (over the cap, a symlink, unreadable), which must never be saved back over.
fn read_state(send_dir: &Path) -> Option<String> {
    let p = state_path(send_dir);
    if std::fs::symlink_metadata(&p).is_err() {
        return Some(String::new());
    }
    read_file_max(&p, 1 << 22).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// One parsed state line, or None for a line that is not `id \t key \t path` with all three set.
fn parse_line(line: &str) -> Option<(&str, &str, &str)> {
    let mut it = line.split('\t');
    let (a, b, c) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || a.is_empty() || b.is_empty() || c.is_empty() {
        return None;
    }
    Some((a, b, c))
}

/// The repo path this notebook was last sent to for this destination.
pub fn send_state_lookup(send_dir: &Path, nb_id: &str, dest_key: &str) -> Option<String> {
    let txt = read_state(send_dir)?;
    let mut found = None;
    for line in txt.lines() {
        if let Some((a, b, c)) = parse_line(line) {
            if a == nb_id && b == dest_key {
                found = Some(c.to_string());
            }
        }
    }
    found
}

/// Records the path (atomic rewrite, replacing any line for the same notebook and destination).
/// 0 on success; non-zero when a field is empty or holds a tab/newline, or the write fails.
pub fn send_state_remember(send_dir: &Path, nb_id: &str, dest_key: &str, path: &str) -> i32 {
    let bad = |s: &str| s.is_empty() || s.contains(['\t', '\n', '\r']);
    if bad(nb_id) || bad(dest_key) || bad(path) {
        return -1;
    }
    let dir = send_dir.to_string_lossy().into_owned();
    if mkdir_p(&dir) != 0 {
        return -1;
    }
    let Some(old) = read_state(send_dir) else {
        return -1;
    };
    let mut out = String::with_capacity(old.len() + 64);
    for line in old.lines() {
        match parse_line(line) {
            Some((a, b, _)) if a == nb_id && b == dest_key => {}
            Some(_) => {
                out.push_str(line);
                out.push('\n');
            }
            // (A line this version cannot parse is kept as it is.)
            None if !line.is_empty() => {
                out.push_str(line);
                out.push('\n');
            }
            None => {}
        }
    }
    out.push_str(&format!("{nb_id}\t{dest_key}\t{path}\n"));
    write_file_atomic(&state_path(send_dir), out.as_bytes())
}

/// A unix time as `YYYY-MM-DDTHH:MM:SSZ` (UTC), by the days-from-civil algorithm.
pub fn send_utc_iso(t: i64) -> String {
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m, d, secs / 3600, secs % 3600 / 60, secs % 60)
}

/// The local date of a unix time, `YYYY-MM-DD`.
pub fn send_local_date(t: i64) -> String {
    let tm = local_tm(t);
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

/// What the `.grimoire.json` info file says about a send.
pub struct SendInfo {
    pub notebook_id: String,
    pub notebook: String,
    pub folder: String,
    pub page_count: i32,
    // fork: Coach. The notebook's page ids and kinds, in PDF page order (the info file stays schema 1:
    // the OCR Action ignores keys it does not know).
    pub page_ids: Vec<u32>,
    pub page_kinds: Vec<String>,
    pub sent_at: String,
    pub destination: String,
    pub ocr: bool,
    pub prompt: String,
    pub grimoire_version: String,
}

// fork: Coach. `"name":[a, b]` for the info file's one-line arrays.
fn json_array(name: &str, items: impl Iterator<Item = String>) -> String {
    format!("\"{name}\":[{}]", items.collect::<Vec<_>>().join(", "))
}

/// What page `i` of `nb` is, for the info file's `page_kinds`: `"feedback"` when its picture is one a coach
/// feedback page was given (checked first: a feedback picture may also count as an answer paper), `"answer"`
/// when it is an Ask answer page, else `"ink"`. Re-reads the marks files: once per page.
pub fn page_kind(nb: &NotebookInfo, i: usize, fb_dir: &Path) -> &'static str {
    let paper = store_page_paper(nb, i as i32);
    if paper_is_image(paper) && !paper_is_document(paper) {
        if crate::coach_feedback::is_feedback_picture(fb_dir, nb.id.as_str(), paper_image_id(paper)) {
            return "feedback";
        }
        if crate::ai_job::ai_is_answer_paper(nb, paper) {
            return "answer";
        }
    }
    "ink"
}

/// The info file: schema first, one key per line, 2-space indent, trailing newline.
pub fn send_info_json(i: &SendInfo) -> String {
    let members = [
        json_int_field("schema", 1),
        json_field("notebook_id", &i.notebook_id),
        json_field("notebook", &i.notebook),
        json_field("folder", &i.folder),
        json_int_field("page_count", i.page_count as i64),
        json_array("page_ids", i.page_ids.iter().map(|id| id.to_string())),
        json_array("page_kinds", i.page_kinds.iter().map(|k| crate::zotero_bridge::json_quote(k))),
        json_field("sent_at", &i.sent_at),
        json_field("destination", &i.destination),
        json_bool_field("ocr", i.ocr),
        json_field("prompt", &i.prompt),
        json_field("grimoire_version", &i.grimoire_version),
    ];
    let mut out = String::from("{\n");
    for (n, m) in members.iter().enumerate() {
        // "name":value -> "name": value
        let at = m.find("\":").map(|p| p + 2).unwrap_or(0);
        out.push_str("  ");
        out.push_str(&m[..at]);
        out.push(' ');
        out.push_str(&m[at..]);
        out.push_str(if n + 1 < members.len() { ",\n" } else { "\n" });
    }
    out.push_str("}\n");
    out
}

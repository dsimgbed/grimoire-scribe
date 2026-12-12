//! Book digest: the per-PDF digest file (`<ai_dir>/digests/<key>.ini`), its store and the reading position. // fork: Digest
//!
//! One file per PDF, shared by every notebook on it. Values are single lines: a backslash is written `\\`
//! and a newline `\n`. Full-line comments are kept, as are unknown top keys, unknown keys inside a known
//! section and whole unknown sections, so a future format can add to the file without breaking old readers.
//!
//! The top key `auto = off` switches the automatic work for that PDF off (the Ask sheet's Auto digest row); no key
//! means on. It is kept by every rewrite, also by an older binary (an unknown top key), and read by the UI from the top
//! of the file only (`digest_auto_off`, at most 4 KiB). Built entries are never removed by it.

use crate::util::{read_file_max, write_file_atomic};
use std::path::{Path, PathBuf};

/// Cap on one digest file (256 KiB); a longer file is corrupt and is ignored.
pub const DIGEST_MAX: usize = 256 * 1024;
const READING_MAX: usize = 64 * 1024;
/// The first line `digest_to_text` writes; recognised on read so it is not kept as an extra comment.
const HEADER: &str = "# Grimoire book digest. One file per PDF, shared by every notebook on it.";
/// Internal marker for a remembered line: `marker + section id + marker + raw line`. Such a line can never
/// appear in a digest written by this module (a backslash is escaped as `\\`).
const EXTRA_MARK: char = '\u{1}';
/// Unknown sections are remembered under an id that cannot be a chapter range or `split`.
const UNKNOWN_SECTION: char = '\u{2}';

/// One chapter's digest. `first` and `last` are inclusive 1-based PDF page numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct DigestEntry {
    /// First PDF page of the chapter.
    pub first: u32,
    /// Last PDF page of the chapter (inclusive).
    pub last: u32,
    /// The chapter's title, as read or as given by Gemini.
    pub title: String,
    /// Where the chapter boundary came from: `links`, `names`, `outline`, `smart` or `chunk`.
    pub source: String,
    /// The model that built the entry.
    pub model: String,
    /// UTC time the entry was built.
    pub built: String,
    /// A few sentences about the chapter, on one line.
    pub summary: String,
    /// Key terms and people with a short gloss, on one line.
    pub terms: String,
    /// The chapter's main claim, on one line.
    pub argument: String,
}

/// A chapter range whose build failed (an answer that could not be read, or a Gemini error that a retry does not
/// cure): kept so a paid-for failure is not paid for again at every later chapter crossing and restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestFailure {
    /// First PDF page of the range.
    pub first: u32,
    /// Last PDF page of the range (inclusive).
    pub last: u32,
    /// How many builds of the range have failed.
    pub tries: u32,
    /// UTC time of the last failure.
    pub last_try: String,
}

/// Automatic builds (reading on) leave a range alone once it has failed this many times; a tap on Build digest, or a
/// Digest-level Ask, still tries it again.
pub const FAILED_TRIES_AUTO: u32 = 2;

/// A whole digest file. `extra` holds lines this version does not understand (see `digest_to_text`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Digest {
    /// The whole-PDF key (`sha256:…`, or `nb-<id>`); also the file name.
    pub key: String,
    /// The PDF identity, as `source.ini` records it.
    pub pdf: String,
    /// The PDF's page count.
    pub pages: u32,
    /// True when automatic digest work is switched off for this PDF (`auto = off`); // fork: Digest
    pub auto_off: bool,
    /// Built chapters, one per exact page range.
    pub entries: Vec<DigestEntry>,
    /// Ranges whose build failed (`[failed A-B]`), one per exact page range.
    pub failed: Vec<DigestFailure>,
    /// A smart-split proposal or accepted result: PDF start page and title.
    pub split: Vec<(u32, String)>,
    /// True once the reader took the proposal (`split_status = accepted`); until then the planner ignores `split`.
    pub split_accepted: bool,
    /// Unknown lines, kept verbatim for the next write.
    extra: Vec<String>,
}

impl Digest {
    /// An empty digest with `key` set (what a missing or corrupt file loads as).
    pub fn new(key: &str) -> Digest {
        Digest { key: key.to_string(), ..Digest::default() }
    }

    /// The entry for the exact page range `first..=last`, if it has been built.
    pub fn entry(&self, first: u32, last: u32) -> Option<&DigestEntry> {
        self.entries.iter().find(|e| e.first == first && e.last == last)
    }

    /// Stores `e`, replacing the entry for the same exact page range. Entries stay in page order.
    pub fn put(&mut self, e: DigestEntry) {
        self.clear_failure(e.first, e.last);
        if let Some(old) = self.entries.iter_mut().find(|x| x.first == e.first && x.last == e.last) {
            *old = e;
            return;
        }
        self.entries.push(e);
        self.entries.sort_by_key(|e| (e.first, e.last));
    }
}

impl Digest {
    /// The failure record of the exact page range `first..=last`, if a build of it has failed.
    pub fn failure(&self, first: u32, last: u32) -> Option<&DigestFailure> {
        self.failed.iter().find(|f| f.first == first && f.last == last)
    }

    /// Notes that a build of `first..=last` failed at `when` (UTC): one more try on its record.
    pub fn note_failure(&mut self, first: u32, last: u32, when: &str) {
        if let Some(f) = self.failed.iter_mut().find(|f| f.first == first && f.last == last) {
            f.tries = f.tries.saturating_add(1);
            f.last_try = when.to_string();
            return;
        }
        self.failed.push(DigestFailure { first, last, tries: 1, last_try: when.to_string() });
        self.failed.sort_by_key(|f| (f.first, f.last));
    }

    /// Forgets the failures of `first..=last` (it was built).
    pub fn clear_failure(&mut self, first: u32, last: u32) {
        self.failed.retain(|f| !(f.first == first && f.last == last));
    }

    /// Drops the entries and failure records whose exact range is not in `ranges`; how many entries went.
    pub fn retain_ranges(&mut self, ranges: &[(u32, u32)]) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| ranges.contains(&(e.first, e.last)));
        self.failed.retain(|f| ranges.contains(&(f.first, f.last)));
        before - self.entries.len()
    }
}

/// The last reading position of one notebook: UTC Unix seconds and the notebook's page id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingPos {
    /// When the notebook was closed, as UTC Unix seconds.
    pub last_read: i64,
    /// The notebook page id the reader was on.
    pub page_id: u32,
}

/// A key or notebook id that cannot point outside its folder.
fn safe_component(s: &str) -> bool {
    !s.is_empty() && !s.contains('/') && !s.contains('\\') && !s.contains("..") && !s.contains('\0')
}

/// `<ai_dir>/digests/<key>.ini`. `digest_load` and `digest_save` refuse a key that could leave that folder.
pub fn digest_path(ai_dir: &Path, key: &str) -> PathBuf {
    ai_dir.join("digests").join(format!("{key}.ini"))
}

/// One remembered line back as its section id and its verbatim text.
fn split_extra(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix(EXTRA_MARK)?;
    let (section, raw) = rest.split_once(EXTRA_MARK)?;
    Some((section, raw))
}

fn extra_line(section: &str, raw: &str) -> String {
    format!("{EXTRA_MARK}{section}{EXTRA_MARK}{raw}")
}

/// The section id used in `extra` for the entry being parsed.
fn entry_section(e: &DigestEntry) -> String {
    format!("chapter {}-{}", e.first, e.last)
}

fn failure_section(f: &DigestFailure) -> String {
    format!("failed {}-{}", f.first, f.last)
}

/// `A-B` read as a page range: both numbers at least 1 and the second not before the first.
fn parse_range(range: &str) -> Option<(u32, u32)> {
    let mut parts = range.split('-');
    let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else { return None };
    let (first, last) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (first >= 1 && last >= first).then_some((first, last))
}

/// A value as one line: `\` and newlines escaped.
fn escape_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

/// The value written by `escape_value`, back to its text. A stray escape is kept as it was.
fn unescape_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

// The section being read: before any header, one chapter, the split map, or an unknown section.
enum Sec {
    Top,
    Chapter(DigestEntry),
    Failed(DigestFailure),
    Split,
    Unknown(String),
}

impl Sec {
    /// The id used to keep full-line comments with their section.
    fn id(&self) -> String {
        match self {
            Sec::Top => String::new(),
            Sec::Chapter(e) => entry_section(e),
            Sec::Failed(f) => failure_section(f),
            Sec::Split => "split".to_string(),
            Sec::Unknown(name) => format!("{UNKNOWN_SECTION}{name}"),
        }
    }
}

fn blank_entry() -> DigestEntry {
    DigestEntry {
        first: 0,
        last: 0,
        title: String::new(),
        source: String::new(),
        model: String::new(),
        built: String::new(),
        summary: String::new(),
        terms: String::new(),
        argument: String::new(),
    }
}

/// Parses a digest file. A damaged line is skipped; a damaged section header is kept as an unknown section.
/// The returned digest has no `key`: the store sets it from the file name it read.
pub fn digest_parse(text: &str) -> Digest {
    let mut d = Digest::default();
    let mut sec = Sec::Top;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for raw in text.lines() {
        let raw = raw.trim_end_matches('\r');
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with(';') || line.starts_with('#') {
            if raw != HEADER {
                d.extra.push(extra_line(&sec.id(), raw));
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            // a new section: finish the one being read
            match std::mem::replace(&mut sec, Sec::Top) {
                Sec::Chapter(e) => d.entries.push(e),
                Sec::Failed(f) => d.failed.push(f),
                _ => {}
            }
            let name = rest.split(']').next().unwrap_or("").trim();
            if name == "split" {
                sec = Sec::Split;
            } else if let Some(range) = name.strip_prefix("chapter ") {
                let Some((first, last)) = parse_range(range) else {
                    sec = Sec::Unknown(name.to_string());
                    d.extra.push(extra_line(&sec.id(), raw));
                    continue;
                };
                let mut e = blank_entry();
                e.first = first;
                e.last = last;
                sec = Sec::Chapter(e);
            } else if let Some(range) = name.strip_prefix("failed ") {
                let Some((first, last)) = parse_range(range) else {
                    sec = Sec::Unknown(name.to_string());
                    d.extra.push(extra_line(&sec.id(), raw));
                    continue;
                };
                sec = Sec::Failed(DigestFailure { first, last, tries: 0, last_try: String::new() });
            } else {
                sec = Sec::Unknown(name.to_string());
                d.extra.push(extra_line(&sec.id(), raw));
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            // an unknown line: keep it where it was rather than guess at a value
            d.extra.push(extra_line(&sec.id(), raw));
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match &mut sec {
            Sec::Top => match k {
                "pdf" => d.pdf = unescape_value(v),
                "pages" => {
                    if let Ok(n) = v.parse::<u32>() {
                        d.pages = n;
                    }
                }
                "version" => {}
                "auto" => d.auto_off = v == "off",
                "split_status" => d.split_accepted = v == "accepted",
                _ => d.extra.push(extra_line("", raw)),
            },
            Sec::Chapter(e) => match k {
                "title" => e.title = unescape_value(v),
                "source" => e.source = unescape_value(v),
                "model" => e.model = unescape_value(v),
                "built" => e.built = unescape_value(v),
                "summary" => e.summary = unescape_value(v),
                "terms" => e.terms = unescape_value(v),
                "argument" => e.argument = unescape_value(v),
                _ => d.extra.push(extra_line(&entry_section(e), raw)),
            },
            Sec::Failed(f) => match k {
                "tries" => {
                    if let Ok(n) = v.parse::<u32>() {
                        f.tries = n;
                    }
                }
                "last" => f.last_try = unescape_value(v),
                _ => d.extra.push(extra_line(&failure_section(f), raw)),
            },
            Sec::Split => match k.parse::<u32>() {
                Ok(page) if page > 0 => d.split.push((page, unescape_value(v))),
                _ => d.extra.push(extra_line("split", raw)),
            },
            Sec::Unknown(_) => d.extra.push(extra_line(&sec.id(), raw)),
        }
    }
    match sec {
        Sec::Chapter(e) => d.entries.push(e),
        Sec::Failed(f) => d.failed.push(f),
        _ => {}
    }
    d.entries.sort_by_key(|e| (e.first, e.last));
    d.failed.sort_by_key(|f| (f.first, f.last));
    d.split.sort_by_key(|(page, _)| *page);
    d
}

/// Writes a digest as the ini text of spec §4. Unknown lines are written back where they belong.
pub fn digest_to_text(d: &Digest) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    out.push_str("version = 1\n");
    out.push_str(&format!("pdf = {}\n", escape_value(&d.pdf)));
    out.push_str(&format!("pages = {}\n", d.pages));
    if d.auto_off {
        out.push_str("auto = off\n");
    }
    if !d.split.is_empty() || d.split_accepted {
        out.push_str(&format!("split_status = {}\n", if d.split_accepted { "accepted" } else { "proposed" }));
    }
    for line in &d.extra {
        if let Some(("", raw)) = split_extra(line) {
            out.push_str(raw);
            out.push('\n');
        }
    }
    for e in &d.entries {
        let id = entry_section(e);
        out.push('\n');
        out.push_str(&format!("[{id}]\n"));
        for (k, v) in [
            ("title", &e.title),
            ("source", &e.source),
            ("model", &e.model),
            ("built", &e.built),
            ("summary", &e.summary),
            ("terms", &e.terms),
            ("argument", &e.argument),
        ] {
            out.push_str(&format!("{k} = {}\n", escape_value(v)));
        }
        for line in &d.extra {
            if let Some((sec, raw)) = split_extra(line) {
                if sec == id {
                    out.push_str(raw);
                    out.push('\n');
                }
            }
        }
    }
    for f in &d.failed {
        let id = failure_section(f);
        out.push('\n');
        out.push_str(&format!("[{id}]\n"));
        out.push_str(&format!("tries = {}\n", f.tries));
        out.push_str(&format!("last = {}\n", escape_value(&f.last_try)));
        for line in &d.extra {
            if let Some((sec, raw)) = split_extra(line) {
                if sec == id {
                    out.push_str(raw);
                    out.push('\n');
                }
            }
        }
    }
    let split_extras = d.extra.iter().any(|x| split_extra(x).is_some_and(|(s, _)| s == "split"));
    if !d.split.is_empty() || split_extras {
        out.push('\n');
        out.push_str("[split]\n");
        for (page, title) in &d.split {
            out.push_str(&format!("{page} = {}\n", escape_value(title)));
        }
        for line in &d.extra {
            if let Some(("split", raw)) = split_extra(line) {
                out.push_str(raw);
                out.push('\n');
            }
        }
    }
    // Whole unknown sections follow, each header and its lines exactly as read.
    let mut last_section = "";
    for line in &d.extra {
        if let Some((section, raw)) = split_extra(line) {
            if section.starts_with(UNKNOWN_SECTION) {
                if section != last_section {
                    out.push('\n');
                    last_section = section;
                }
                out.push_str(raw);
                out.push('\n');
            }
        }
    }
    out
}

/// Reads `<ai_dir>/digests/<key>.ini`. A missing, unreadable, over-cap or unreadable-as-text file is an
/// empty digest with `key` set, so a damaged file is never partly applied or rewritten.
pub fn digest_load(ai_dir: &Path, key: &str) -> Digest {
    let mut d = Digest::new(key);
    if !safe_component(key) {
        return d;
    }
    let path = digest_path(ai_dir, key);
    let Some(bytes) = read_file_max(&path.to_string_lossy(), DIGEST_MAX + 1) else { return d };
    digest_from_bytes(key, &bytes)
}

/// The digest `key` that file contents `bytes` hold: empty when they are over `DIGEST_MAX`.
pub fn digest_from_bytes(key: &str, bytes: &[u8]) -> Digest {
    let mut d = Digest::new(key);
    if bytes.len() > DIGEST_MAX {
        return d;
    }
    let text = String::from_utf8_lossy(bytes);
    let parsed = digest_parse(&text);
    d.pdf = parsed.pdf;
    d.pages = parsed.pages;
    d.auto_off = parsed.auto_off;
    d.entries = parsed.entries;
    d.failed = parsed.failed;
    d.split = parsed.split;
    d.split_accepted = parsed.split_accepted;
    d.extra = parsed.extra;
    d
}

/// Whether the digest file `key` has `auto = off` among its top keys. Reads only the first 4 KiB (the top keys come
/// first, before any section), so it is cheap enough for the UI thread. A missing or unreadable file is false.
pub fn digest_auto_off_at(ai_dir: &Path, key: &str) -> bool {
    use std::io::Read;
    if !safe_component(key) {
        return false;
    }
    let Ok(f) = std::fs::File::open(digest_path(ai_dir, key)) else { return false };
    let mut buf = Vec::new();
    if f.take(4096).read_to_end(&mut buf).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines.pop(); // (the last piece has no line end: a cut or empty line)
    for line in lines {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "auto" {
                return v.trim() == "off";
            }
        }
    }
    false
}

/// Writes a digest atomically (temp file, then rename), making `<ai_dir>/digests/` if needed. Refuses a
/// file over 256 KiB, and a key that could point outside that folder.
pub fn digest_save(ai_dir: &Path, d: &Digest) -> Result<(), String> {
    if !safe_component(&d.key) {
        return Err("bad digest key".to_string());
    }
    let text = digest_to_text(d);
    if text.len() > DIGEST_MAX {
        return Err("digest file is full".to_string());
    }
    let dir = ai_dir.join("digests");
    if std::fs::create_dir_all(&dir).is_err() {
        return Err("could not make the digests folder".to_string());
    }
    let path = digest_path(ai_dir, &d.key);
    if write_file_atomic(&path.to_string_lossy(), text.as_bytes()) != 0 {
        return Err("could not write the digest".to_string());
    }
    Ok(())
}

fn reading_path(ai_dir: &Path, nb_id: &str) -> Option<PathBuf> {
    if !safe_component(nb_id) {
        return None;
    }
    Some(ai_dir.join("reading").join(format!("{nb_id}.ini")))
}

/// Reads `<ai_dir>/reading/<nb_id>.ini`. None when it is missing, unreadable, over-cap or missing either value.
pub fn reading_load(ai_dir: &Path, nb_id: &str) -> Option<ReadingPos> {
    let path = reading_path(ai_dir, nb_id)?;
    let bytes = read_file_max(&path.to_string_lossy(), READING_MAX)?;
    let text = String::from_utf8_lossy(&bytes);
    let (mut last, mut page) = (None, None);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "last_read" => last = v.trim().parse::<i64>().ok(),
            "page" => page = v.trim().parse::<u32>().ok(),
            _ => {}
        }
    }
    Some(ReadingPos { last_read: last?, page_id: page? })
}

/// Writes a notebook's reading position atomically, making `<ai_dir>/reading/` if needed. Refuses an id
/// that could point outside that folder.
pub fn reading_save(ai_dir: &Path, nb_id: &str, r: &ReadingPos) -> Result<(), String> {
    let path = reading_path(ai_dir, nb_id).ok_or_else(|| "bad notebook id".to_string())?;
    let text = format!("; Grimoire reading position\nlast_read = {}\npage = {}\n", r.last_read, r.page_id);
    if text.len() > READING_MAX {
        return Err("reading position is full".to_string());
    }
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return Err("could not make the reading folder".to_string());
        }
    }
    if write_file_atomic(&path.to_string_lossy(), text.as_bytes()) != 0 {
        return Err("could not write the reading position".to_string());
    }
    Ok(())
}

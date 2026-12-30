//! Drive sync scope, local filesystem scanner, per-notebook state store, and three-way file plan.
//!
//! A scan reuses the md5 of files that have not changed (`Md5Cache`, `<state_dir>/md5cache.txt`).
//!
//! Sync scope matches the Global Constraints allowlist (`notebooks/<id>/**`, `folders.ini`,
//! `folder-looks.ini`) while excluding regenerated caches, previews, temp files, damaged files,
//! and thumbnails. All sync decisions are purely content-hash and base-state driven (no mtimes).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::gsync_page::PageBase;
use crate::md5::{md5_hex, md5_of, Md5};
use crate::util::qlog_str;

const STATE_HEADER: &str = "# Grimoire Drive sync state v1";
pub const FOLDERS_FILE: &str = "folders.txt";
const FOLDERS_HEADER: &str = "# Grimoire Drive sync folders v1";
pub const SCOPE_FILE: &str = "scope.ini";
const SCOPE_HEADER: &str = "# Grimoire Drive sync scope v1";

/// Selective Drive sync content category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncCategory {
    Notebooks,
    Stickers,
    Snips,
    Templates,
    Photos,
}

impl SyncCategory {
    pub const ALL: [SyncCategory; 5] = [
        SyncCategory::Notebooks,
        SyncCategory::Stickers,
        SyncCategory::Snips,
        SyncCategory::Templates,
        SyncCategory::Photos,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            SyncCategory::Notebooks => "notebooks",
            SyncCategory::Stickers => "stickers",
            SyncCategory::Snips => "snips",
            SyncCategory::Templates => "templates",
            SyncCategory::Photos => "photos",
        }
    }

    pub fn from_name(s: &str) -> Option<SyncCategory> {
        match s {
            "notebooks" => Some(SyncCategory::Notebooks),
            "stickers" => Some(SyncCategory::Stickers),
            "snips" => Some(SyncCategory::Snips),
            "templates" => Some(SyncCategory::Templates),
            "photos" => Some(SyncCategory::Photos),
            _ => None,
        }
    }
}

/// Per-category sync direction policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryPolicy {
    pub send: bool,
    pub receive: bool,
}

impl CategoryPolicy {
    pub const OFF: Self = Self {
        send: false,
        receive: false,
    };
    pub const BOTH: Self = Self {
        send: true,
        receive: true,
    };
    pub const SEND_ONLY: Self = Self {
        send: true,
        receive: false,
    };
    pub const RECEIVE_ONLY: Self = Self {
        send: false,
        receive: true,
    };

    pub const fn is_enabled(&self) -> bool {
        self.send || self.receive
    }

    const fn as_ini_val(self) -> &'static str {
        match (self.send, self.receive) {
            (true, true) => "rw",
            (true, false) => "w",
            (false, true) => "r",
            (false, false) => "off",
        }
    }

    fn parse_ini_val(v: &str) -> Option<Self> {
        if v.eq_ignore_ascii_case("rw") {
            Some(Self::BOTH)
        } else if v.eq_ignore_ascii_case("r") {
            Some(Self::RECEIVE_ONLY)
        } else if v.eq_ignore_ascii_case("w") {
            Some(Self::SEND_ONLY)
        } else if v.eq_ignore_ascii_case("off") {
            Some(Self::OFF)
        } else {
            None
        }
    }
}

/// Selective sync policy across all five Grimoire categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncScope {
    pub notebooks: CategoryPolicy,
    pub stickers: CategoryPolicy,
    pub snips: CategoryPolicy,
    pub templates: CategoryPolicy,
    pub photos: CategoryPolicy,
}

impl SyncScope {
    /// Only notebooks synced bidirectionally; all asset categories off.
    pub const fn notebooks_only() -> Self {
        Self {
            notebooks: CategoryPolicy::BOTH,
            stickers: CategoryPolicy::OFF,
            snips: CategoryPolicy::OFF,
            templates: CategoryPolicy::OFF,
            photos: CategoryPolicy::OFF,
        }
    }

    /// Default scope for real devices when `scope.ini` does not exist yet.
    pub const fn recommended() -> Self {
        Self {
            notebooks: CategoryPolicy::BOTH,
            stickers: CategoryPolicy::BOTH,
            snips: CategoryPolicy::BOTH,
            templates: CategoryPolicy::BOTH,
            photos: CategoryPolicy::OFF,
        }
    }

    pub const fn policy(&self, cat: SyncCategory) -> CategoryPolicy {
        match cat {
            SyncCategory::Notebooks => self.notebooks,
            SyncCategory::Stickers => self.stickers,
            SyncCategory::Snips => self.snips,
            SyncCategory::Templates => self.templates,
            SyncCategory::Photos => self.photos,
        }
    }

    pub fn enabled_categories(&self) -> BTreeSet<SyncCategory> {
        SyncCategory::ALL
            .into_iter()
            .filter(|&cat| self.policy(cat).is_enabled())
            .collect()
    }
}

impl Default for SyncScope {
    fn default() -> Self {
        Self::notebooks_only()
    }
}

/// Loads `<state_dir>/scope.ini`, returning [`SyncScope::recommended()`] when missing or unreadable.
pub fn load_sync_scope(state_dir: &Path) -> SyncScope {
    let mut scope = SyncScope::recommended();
    let Ok(text) = fs::read_to_string(state_dir.join(SCOPE_FILE)) else {
        return scope;
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let Some(policy) = CategoryPolicy::parse_ini_val(v.trim()) else {
            continue;
        };
        match k.trim() {
            "notebooks" => scope.notebooks = policy,
            "stickers" => scope.stickers = policy,
            "snips" => scope.snips = policy,
            "templates" => scope.templates = policy,
            "photos" => scope.photos = policy,
            _ => {}
        }
    }
    scope
}

/// Atomically writes `<state_dir>/scope.ini`.
pub fn save_sync_scope(state_dir: &Path, scope: &SyncScope) -> io::Result<()> {
    fs::create_dir_all(state_dir)?;
    let text = format!(
        "{SCOPE_HEADER}\nnotebooks={}\nstickers={}\nsnips={}\ntemplates={}\nphotos={}\n",
        scope.notebooks.as_ini_val(),
        scope.stickers.as_ini_val(),
        scope.snips.as_ini_val(),
        scope.templates.as_ini_val(),
        scope.photos.as_ini_val(),
    );
    write_file_atomic(&state_dir.join(SCOPE_FILE), text.as_bytes())
}

/// Local file signature produced by `scan_local`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSig {
    pub md5: String,
    pub size: u64,
}

/// Result of scanning in-scope local files under a Grimoire root.
///
/// `skipped` records relative paths that could not be scanned (unreadable files or
/// directories, bad directory entries, or a symlinked `notebooks/` root). Directory
/// entries in `skipped` end with `/` so `plan` can treat them as prefixes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanResult {
    pub files: BTreeMap<String, FileSig>,
    pub skipped: Vec<String>,
}

/// List files up to this size keep their last-synced text, for a three-way merge.
const BASE_TEXT_MAX: u64 = 256 * 1024;
/// Where those texts are, under the state directory, by relative path.
const BASE_TEXT_DIR: &str = "base";

/// The stored text of `rel` as it was when last in step, provided it still is the one the sync
/// base names (`base_md5`); else `None`, as for state written before texts were kept.
pub(crate) fn load_base_text(state_dir: &Path, rel: &str, base_md5: &str) -> Option<String> {
    let bytes = read_small_file(&state_dir.join(BASE_TEXT_DIR).join(rel))?;
    md5_of(&bytes)
        .eq_ignore_ascii_case(base_md5)
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
}

/// Stores the text of `root/rel` for `load_base_text` if the file is what the sync base names.
/// A larger file, or one already changed again, keeps none.
pub(crate) fn store_base_text(
    state_dir: &Path,
    root: &Path,
    rel: &str,
    base_md5: &str,
) -> io::Result<()> {
    if load_base_text(state_dir, rel, base_md5).is_some() {
        return Ok(());
    }
    let Some(bytes) = read_small_file(&root.join(rel)) else {
        return Ok(());
    };
    if !md5_of(&bytes).eq_ignore_ascii_case(base_md5) {
        return Ok(());
    }
    let path = state_dir.join(BASE_TEXT_DIR).join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_file_atomic(&path, &bytes)
}

/// A regular file of at most `BASE_TEXT_MAX` bytes.
fn read_small_file(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > BASE_TEXT_MAX {
        return None;
    }
    fs::read(path).ok()
}

/// Files whose transfers ran out of time, in the state directory: `<runs in a row>\t<rel>`.
pub const SLOW_FILE: &str = "slow.txt";
/// After this many runs in a row a file waits, like a big one.
const SLOW_RUNS: u32 = 2;

/// The counts of [`SLOW_FILE`] as a run found them: what it holds back, and what it counts from.
#[derive(Debug, Default)]
pub struct SlowFiles {
    at_start: BTreeMap<String, u32>,
}

impl SlowFiles {
    pub fn load(state_dir: &Path) -> SlowFiles {
        let text = fs::read_to_string(state_dir.join(SLOW_FILE)).unwrap_or_default();
        let at_start = text
            .lines()
            .filter_map(|line| {
                let (runs, rel) = line.split_once('\t')?;
                Some((rel.to_string(), runs.parse().ok()?))
            })
            .collect();
        SlowFiles { at_start }
    }

    pub fn is_counted(&self, rel: &str) -> bool {
        self.at_start.contains_key(rel)
    }

    pub fn is_slow(&self, rel: &str) -> bool {
        self.at_start.get(rel).is_some_and(|&runs| runs >= SLOW_RUNS)
    }

    pub fn is_empty(&self) -> bool {
        self.at_start.is_empty()
    }

    /// Writes the counts as this run leaves them: none for a file that went through, one more
    /// for a file that ran out of time. Safe to call again as the run goes on.
    pub fn save(
        &self,
        state_dir: &Path,
        done: &BTreeSet<String>,
        timed_out: &BTreeSet<String>,
    ) -> io::Result<()> {
        let mut now = self.at_start.clone();
        now.retain(|rel, _| !done.contains(rel));
        for rel in timed_out {
            let before = self.at_start.get(rel).copied().unwrap_or(0);
            now.insert(rel.clone(), before.saturating_add(1));
        }
        let path = state_dir.join(SLOW_FILE);
        if now.is_empty() && !path.exists() {
            return Ok(());
        }
        let text: String = now.iter().map(|(rel, runs)| format!("{runs}\t{rel}\n")).collect();
        fs::create_dir_all(state_dir)?;
        write_if_changed_atomic(&path, text.as_bytes())
    }
}

/// The md5 cache file in the state directory.
pub const MD5_CACHE_FILE: &str = "md5cache.txt";
const MD5_CACHE_HEADER: &str = "# Grimoire Drive sync md5 cache v2";
/// A file is cached only when its mtime is at least this old: FAT mtimes have 2 s steps, so a
/// younger file could change again without its mtime moving.
const MD5_CACHE_SETTLE_S: i64 = 3;

/// What tells one version of a file from another without reading it.
///
/// Inode numbers are omitted on purpose: the Kindle's `/mnt/us` (`fsp` FUSE) rotates synthetic
/// inodes between scans while keeping `size`, `mtime` (ns), and `ctime` (ns) stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl FileId {
    /// `None` when the file system leaves a field out: such a file is always hashed.
    #[cfg(unix)]
    fn of(m: &fs::Metadata) -> Option<FileId> {
        use std::os::unix::fs::MetadataExt;
        let id = FileId {
            size: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        };
        (id.mtime.0 != 0 && id.ctime.0 != 0).then_some(id)
    }

    #[cfg(not(unix))]
    fn of(_: &fs::Metadata) -> Option<FileId> {
        None
    }
}

/// The md5 of local files by relative path, reused while the file's identity (size, mtime, ctime)
/// is unchanged, so that a run does not read the whole tree. It feeds the plan only: the write
/// gate reads the file again before anything replaces it.
#[derive(Debug, Default)]
pub struct Md5Cache {
    entries: BTreeMap<String, (FileId, String)>,
    hashed: usize,
}

impl Md5Cache {
    /// Loads the cache of `state_dir`. Missing or damaged (its last line holds the md5 of the
    /// rest) gives an empty cache, which hashes everything again.
    pub fn load(state_dir: &Path) -> Md5Cache {
        let mut cache = Md5Cache::default();
        let Ok(text) = fs::read_to_string(state_dir.join(MD5_CACHE_FILE)) else {
            return cache;
        };
        let Some((body, end)) = text
            .strip_suffix('\n')
            .and_then(|t| t.rfind('\n').map(|i| t.split_at(i + 1)))
        else {
            return cache;
        };
        if end.strip_prefix("end ") != Some(md5_of(body.as_bytes()).as_str()) {
            qlog_str("gsync: the md5 cache is damaged; hashing everything again");
            return cache;
        }
        let mut lines = body.lines();
        if lines.next() != Some(MD5_CACHE_HEADER) {
            return cache;
        }
        for line in lines {
            if let Some((rel, entry)) = parse_cache_line(line) {
                cache.entries.insert(rel, entry);
            }
        }
        cache
    }

    /// Writes the cache to `state_dir`, atomically and only when it changed.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let mut out = format!("{MD5_CACHE_HEADER}\n");
        for (rel, (id, md5)) in &self.entries {
            let _ = writeln!(
                out,
                "{md5} {} {} {} {} {} {rel}",
                id.size, id.mtime.0, id.mtime.1, id.ctime.0, id.ctime.1
            );
        }
        let end = md5_of(out.as_bytes());
        let _ = writeln!(out, "end {end}");
        fs::create_dir_all(state_dir)?;
        write_if_changed_atomic(&state_dir.join(MD5_CACHE_FILE), out.as_bytes())
    }

    /// How many files the scans with this cache have had to read.
    pub fn hashed(&self) -> usize {
        self.hashed
    }

    /// Drops the entries under `prefix`, so those files are read again.
    pub fn forget(&mut self, prefix: &str) {
        self.entries.retain(|rel, _| !rel.starts_with(prefix));
    }

    /// The signature of the file at `path`: from the cache, else read from disk.
    fn sig(&mut self, rel: &str, path: &Path) -> io::Result<FileSig> {
        let meta = fs::symlink_metadata(path)?;
        let id = meta.file_type().is_file().then(|| FileId::of(&meta)).flatten();
        if let (Some(id), Some((known, md5))) = (id, self.entries.get(rel)) {
            if *known == id {
                return Ok(FileSig {
                    md5: md5.clone(),
                    size: id.size,
                });
            }
        }
        self.entries.remove(rel);
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let sig = hash_file_nofollow(path)?;
        self.hashed += 1;
        // Cached only if it held still while it was read, and has not just been written.
        let after = fs::symlink_metadata(path).ok().and_then(|m| FileId::of(&m));
        if let Some(id) = id {
            if after == Some(id) && id.size == sig.size && id.mtime.0 <= started - MD5_CACHE_SETTLE_S
            {
                self.entries.insert(rel.to_string(), (id, sig.md5.clone()));
            }
        }
        Ok(sig)
    }
}

fn parse_cache_line(line: &str) -> Option<(String, (FileId, String))> {
    let mut p = line.splitn(7, ' ');
    let md5 = p.next()?;
    if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let size = p.next()?.parse().ok()?;
    let mtime = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    let ctime = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    let rel = p.next()?;
    let id = FileId { size, mtime, ctime };
    Some((rel.to_string(), (id, md5.to_string())))
}

/// Last-synced base state for one tracked relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseEntry {
    pub md5: String,
    pub drive_id: String,
    pub page: Option<PageBase>,
}

/// Persisted Drive sync state stored across `<state_dir>/root.txt`, `<state_dir>/folders.txt`,
/// and `<state_dir>/nb/<id>.txt`.
#[derive(Debug, Clone, Default)]
pub struct SyncState {
    pub device: String,
    pub folder_id: String,
    pub changes_token: String,
    pub files: BTreeMap<String, BaseEntry>,
    /// Persisted Drive folder IDs keyed by relative directory path (excluding `""` and `trash`).
    pub folders: BTreeMap<String, String>,
    /// Categories whose existing Drive tree has been hydrated into `files`/`folders`.
    pub hydrated: BTreeSet<SyncCategory>,
    unloadable_nbs: BTreeSet<String>,
    nb_dir_unloadable: bool,
}

impl PartialEq for SyncState {
    fn eq(&self, other: &Self) -> bool {
        self.device == other.device
            && self.folder_id == other.folder_id
            && self.changes_token == other.changes_token
            && self.files == other.files
            && self.folders == other.folders
            && self.hydrated == other.hydrated
    }
}

impl Eq for SyncState {}

/// Remote file signature observed on Google Drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub id: String,
    pub md5: String,
    pub size: u64,
}

/// Per-file action planned from `(local, base, remote)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Upload,
    Download,
    Merge,
    TrashLocal,
    TrashRemote,
    ForgetBase,
    Noop,
}

fn is_valid_nb_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_excluded_segment(seg: &str) -> bool {
    seg == ".page-previews"
        || seg == ".cache"
        || seg.ends_with(".tmp")
        || seg.contains(".damaged-")
        || seg.contains(".conflict-")
        || seg.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r' || b == b'\\')
}

fn notebook_id_of(rel: &str) -> Option<&str> {
    let rest = rel.strip_prefix("notebooks/")?;
    let (id, tail) = rest.split_once('/')?;
    if !tail.is_empty() && is_valid_nb_id(id) {
        Some(id)
    } else {
        None
    }
}

fn is_valid_asset_segments(rest: &str, skip_bad: bool) -> bool {
    if rest.is_empty() {
        return false;
    }
    for seg in rest.split('/') {
        if seg.is_empty()
            || seg.starts_with('.')
            || is_excluded_segment(seg)
            || (skip_bad && seg.ends_with(".bad"))
        {
            return false;
        }
    }
    true
}

/// Returns the [`SyncCategory`] that owns `rel` (using `/` separators, relative to the Grimoire
/// root), or `None` if `rel` is never synced under any category.
pub fn category_of(rel: &str) -> Option<SyncCategory> {
    if rel.is_empty() || rel.starts_with('/') || rel.ends_with('/') {
        return None;
    }
    if rel
        .bytes()
        .any(|b| b == 0 || b == b'\n' || b == b'\r' || b == b'\\')
    {
        return None;
    }
    if rel == "folders.ini" || rel == "folder-looks.ini" {
        return Some(SyncCategory::Notebooks);
    }
    if rel == "snip-order.txt" {
        return Some(SyncCategory::Snips);
    }
    if let Some(rest) = rel.strip_prefix("notebooks/") {
        let mut segs = rest.split('/');
        let nb_id = segs.next()?;
        if !is_valid_nb_id(nb_id) {
            return None;
        }
        let mut last: Option<&str> = None;
        for seg in segs {
            if seg.is_empty() || seg == "." || seg == ".." || is_excluded_segment(seg) {
                return None;
            }
            last = Some(seg);
        }
        let filename = last?;
        // thumb.src (and its per-process temp) only says what the unsynced thumbnail was drawn from.
        if filename != "thumb.pgm" && !filename.starts_with("thumb.src") {
            return Some(SyncCategory::Notebooks);
        }
        return None;
    }
    if let Some(rest) = rel.strip_prefix("stickers/") {
        if !rest.is_empty()
            && !rest.contains('/')
            && !rest.starts_with('.')
            && !is_excluded_segment(rest)
            && rest
                .rsplit_once('.')
                .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("qpg"))
        {
            return Some(SyncCategory::Stickers);
        }
        return None;
    }
    if let Some(rest) = rel.strip_prefix("snips/") {
        if !rest.is_empty()
            && !rest.contains('/')
            && !rest.starts_with('.')
            && !is_excluded_segment(rest)
            && rest
                .rsplit_once('.')
                .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("png"))
        {
            return Some(SyncCategory::Snips);
        }
        return None;
    }
    if let Some(rest) = rel.strip_prefix("templates/") {
        return is_valid_asset_segments(rest, true).then_some(SyncCategory::Templates);
    }
    if let Some(rest) = rel.strip_prefix("photos/") {
        return is_valid_asset_segments(rest, false).then_some(SyncCategory::Photos);
    }
    None
}

/// Returns the [`SyncCategory`] that owns a relative directory path (e.g. `"notebooks/nb1"`,
/// `"stickers"`, `"templates/sub"`), or `None` for non-synced directories.
pub fn dir_category_of(rel_dir: &str) -> Option<SyncCategory> {
    if rel_dir.is_empty() || rel_dir.starts_with('/') || rel_dir.ends_with('/') {
        return None;
    }
    if rel_dir
        .bytes()
        .any(|b| b == 0 || b == b'\n' || b == b'\r' || b == b'\\')
    {
        return None;
    }
    if rel_dir == "notebooks" || rel_dir.starts_with("notebooks/") {
        return Some(SyncCategory::Notebooks);
    }
    if rel_dir == "stickers" {
        return Some(SyncCategory::Stickers);
    }
    if rel_dir == "snips" {
        return Some(SyncCategory::Snips);
    }
    if rel_dir == "templates" {
        return Some(SyncCategory::Templates);
    }
    if let Some(rest) = rel_dir.strip_prefix("templates/") {
        return is_valid_asset_segments(rest, true).then_some(SyncCategory::Templates);
    }
    if rel_dir == "photos" {
        return Some(SyncCategory::Photos);
    }
    if let Some(rest) = rel_dir.strip_prefix("photos/") {
        return is_valid_asset_segments(rest, false).then_some(SyncCategory::Photos);
    }
    None
}

/// Returns `true` if `rel` (using `/` separators, relative to the Grimoire root) is in Drive sync
/// scope for Notebooks per Global Constraints.
pub fn in_scope(rel: &str) -> bool {
    category_of(rel) == Some(SyncCategory::Notebooks)
}

/// Returns `true` if `rel` belongs to a category enabled in `scope`.
pub fn in_scope_with(rel: &str, scope: &SyncScope) -> bool {
    category_of(rel).is_some_and(|c| scope.policy(c).is_enabled())
}

fn hash_file_nofollow(path: &Path) -> io::Result<FileSig> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW);
    let mut f = opts.open(path)?;
    if !f.metadata()?.file_type().is_file() {
        return Err(io::Error::new(ErrorKind::InvalidInput, "not a regular file"));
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
    Ok(FileSig {
        md5: md5_hex(&md5.finish()),
        size,
    })
}

fn walk_notebook_dir(
    dir: &Path,
    rel_prefix: &str,
    cache: &mut Md5Cache,
    out: &mut BTreeMap<String, FileSig>,
    skipped: &mut Vec<String>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            qlog_str(&format!(
                "gsync: scan_local skip unreadable dir {}: {}",
                dir.display(),
                e
            ));
            skipped.push(format!("{rel_prefix}/"));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                qlog_str(&format!(
                    "gsync: scan_local skip bad dir entry in {}: {}",
                    dir.display(),
                    e
                ));
                skipped.push(format!("{rel_prefix}/"));
                continue;
            }
        };
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(e) => {
                qlog_str(&format!(
                    "gsync: scan_local skip entry {:?} in {}: {}",
                    entry.file_name(),
                    dir.display(),
                    e
                ));
                let file_name = entry.file_name();
                if let Some(name) = file_name.to_str() {
                    if !is_excluded_segment(name) {
                        let rel = format!("{rel_prefix}/{name}");
                        if in_scope(&rel) {
                            skipped.push(rel);
                        }
                        skipped.push(format!("{rel_prefix}/{name}/"));
                    }
                } else {
                    skipped.push(format!("{rel_prefix}/"));
                }
                continue;
            }
        };
        if ft.is_symlink() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            qlog_str(&format!(
                "gsync: scan_local skip non-utf8 entry in {}",
                dir.display()
            ));
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            if is_excluded_segment(name) {
                continue;
            }
            let sub_rel = format!("{rel_prefix}/{name}");
            walk_notebook_dir(&path, &sub_rel, cache, out, skipped);
        } else if ft.is_file() {
            let rel = format!("{rel_prefix}/{name}");
            if !in_scope(&rel) {
                continue;
            }
            match cache.sig(&rel, &path) {
                Ok(sig) => {
                    out.insert(rel, sig);
                }
                Err(e) => {
                    qlog_str(&format!(
                        "gsync: scan_local skip unreadable file {}: {}",
                        path.display(),
                        e
                    ));
                    skipped.push(rel);
                }
            }
        }
    }
}

fn scan_top_file(
    root: &Path,
    top_rel: &str,
    cache: &mut Md5Cache,
    out: &mut BTreeMap<String, FileSig>,
    skipped: &mut Vec<String>,
) {
    let p = root.join(top_rel);
    match fs::symlink_metadata(&p) {
        Ok(meta) if meta.file_type().is_file() => match cache.sig(top_rel, &p) {
            Ok(sig) => {
                out.insert(top_rel.to_string(), sig);
            }
            Err(e) => {
                qlog_str(&format!(
                    "gsync: scan_local skip unreadable file {}: {}",
                    p.display(),
                    e
                ));
                skipped.push(top_rel.to_string());
            }
        },
        Ok(meta) if meta.file_type().is_symlink() => {
            qlog_str(&format!(
                "gsync: scan_local refusing to follow symlink {}",
                p.display()
            ));
            skipped.push(top_rel.to_string());
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            qlog_str(&format!(
                "gsync: scan_local skip {}: {}",
                p.display(),
                e
            ));
            skipped.push(top_rel.to_string());
        }
    }
}

fn walk_asset_dir(
    dir: &Path,
    rel_prefix: &str,
    recursive: bool,
    scope: &SyncScope,
    cache: &mut Md5Cache,
    out: &mut BTreeMap<String, FileSig>,
    skipped: &mut Vec<String>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            qlog_str(&format!(
                "gsync: scan_local skip unreadable dir {}: {}",
                dir.display(),
                e
            ));
            skipped.push(format!("{rel_prefix}/"));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                qlog_str(&format!(
                    "gsync: scan_local skip bad dir entry in {}: {}",
                    dir.display(),
                    e
                ));
                skipped.push(format!("{rel_prefix}/"));
                continue;
            }
        };
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(e) => {
                qlog_str(&format!(
                    "gsync: scan_local skip entry {:?} in {}: {}",
                    entry.file_name(),
                    dir.display(),
                    e
                ));
                let file_name = entry.file_name();
                if let Some(name) = file_name.to_str() {
                    if !name.starts_with('.') && !is_excluded_segment(name) {
                        let rel = format!("{rel_prefix}/{name}");
                        if in_scope_with(&rel, scope) {
                            skipped.push(rel);
                        }
                        if recursive {
                            skipped.push(format!("{rel_prefix}/{name}/"));
                        }
                    }
                } else {
                    skipped.push(format!("{rel_prefix}/"));
                }
                continue;
            }
        };
        if ft.is_symlink() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            qlog_str(&format!(
                "gsync: scan_local skip non-utf8 entry in {}",
                dir.display()
            ));
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            if !recursive || name.starts_with('.') || is_excluded_segment(name) {
                continue;
            }
            let sub_rel = format!("{rel_prefix}/{name}");
            if dir_category_of(&sub_rel).is_some_and(|c| scope.policy(c).is_enabled()) {
                walk_asset_dir(&path, &sub_rel, true, scope, cache, out, skipped);
            }
        } else if ft.is_file() {
            let rel = format!("{rel_prefix}/{name}");
            if !in_scope_with(&rel, scope) {
                continue;
            }
            match cache.sig(&rel, &path) {
                Ok(sig) => {
                    out.insert(rel, sig);
                }
                Err(e) => {
                    qlog_str(&format!(
                        "gsync: scan_local skip unreadable file {}: {}",
                        path.display(),
                        e
                    ));
                    skipped.push(rel);
                }
            }
        }
    }
}

fn scan_asset_root(
    root: &Path,
    rel_dir: &str,
    recursive: bool,
    scope: &SyncScope,
    cache: &mut Md5Cache,
    out: &mut BTreeMap<String, FileSig>,
    skipped: &mut Vec<String>,
) -> io::Result<()> {
    let dir = root.join(rel_dir);
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            qlog_str(&format!(
                "gsync: scan_local refusing to follow symlink {}",
                dir.display()
            ));
            skipped.push(format!("{rel_dir}/"));
        }
        Ok(meta) if meta.file_type().is_dir() => {
            walk_asset_dir(&dir, rel_dir, recursive, scope, cache, out, skipped);
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Scans only in-scope paths under `root`, never following symlinks, recording any skipped files
/// or directories (ending with `/`) in `ScanResult::skipped`, and returning `/` relative keys
/// mapped to their MD5 and byte size.
pub fn scan_local(root: &Path) -> io::Result<ScanResult> {
    scan_local_cached(root, &mut Md5Cache::default())
}

/// `scan_local`, reading only the files `cache` does not already know. Entries of files that are
/// gone are dropped from the cache.
pub fn scan_local_cached(root: &Path, cache: &mut Md5Cache) -> io::Result<ScanResult> {
    scan_local_scoped(root, cache, &SyncScope::notebooks_only())
}

/// Scans local files enabled by `scope`, using `cache` to avoid re-hashing unchanged files.
pub fn scan_local_scoped(
    root: &Path,
    cache: &mut Md5Cache,
    scope: &SyncScope,
) -> io::Result<ScanResult> {
    let root_meta = fs::metadata(root)?;
    if !root_meta.is_dir() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("sync root is not a directory: {}", root.display()),
        ));
    }

    let mut out = BTreeMap::new();
    let mut skipped = Vec::new();

    if scope.notebooks.is_enabled() {
        for top_rel in ["folders.ini", "folder-looks.ini"] {
            scan_top_file(root, top_rel, cache, &mut out, &mut skipped);
        }

        let nb_root = root.join("notebooks");
        match fs::symlink_metadata(&nb_root) {
            Ok(meta) if meta.file_type().is_symlink() => {
                qlog_str(&format!(
                    "gsync: scan_local refusing to follow symlink {}",
                    nb_root.display()
                ));
                skipped.push("notebooks/".to_string());
            }
            Ok(meta) if meta.file_type().is_dir() => {
                for entry in fs::read_dir(&nb_root)? {
                    let entry = match entry {
                        Ok(e) => e,
                        Err(e) => {
                            qlog_str(&format!(
                                "gsync: scan_local skip bad entry in notebooks/: {}",
                                e
                            ));
                            skipped.push("notebooks/".to_string());
                            continue;
                        }
                    };
                    let ft = match entry.file_type() {
                        Ok(ft) => ft,
                        Err(e) => {
                            qlog_str(&format!(
                                "gsync: scan_local skip entry {:?} in notebooks/: {}",
                                entry.file_name(),
                                e
                            ));
                            let file_name = entry.file_name();
                            if let Some(nb_id) = file_name.to_str() {
                                if is_valid_nb_id(nb_id) {
                                    skipped.push(format!("notebooks/{nb_id}/"));
                                }
                            } else {
                                skipped.push("notebooks/".to_string());
                            }
                            continue;
                        }
                    };
                    if !ft.is_dir() {
                        continue;
                    }
                    let file_name = entry.file_name();
                    let Some(nb_id) = file_name.to_str() else {
                        qlog_str("gsync: scan_local skip non-utf8 entry in notebooks/");
                        continue;
                    };
                    if !is_valid_nb_id(nb_id) {
                        continue;
                    }
                    let rel_prefix = format!("notebooks/{nb_id}");
                    walk_notebook_dir(&entry.path(), &rel_prefix, cache, &mut out, &mut skipped);
                }
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }

    if scope.stickers.is_enabled() {
        scan_asset_root(root, "stickers", false, scope, cache, &mut out, &mut skipped)?;
    }

    if scope.snips.is_enabled() {
        scan_top_file(root, "snip-order.txt", cache, &mut out, &mut skipped);
        scan_asset_root(root, "snips", false, scope, cache, &mut out, &mut skipped)?;
    }

    if scope.templates.is_enabled() {
        scan_asset_root(root, "templates", true, scope, cache, &mut out, &mut skipped)?;
    }

    if scope.photos.is_enabled() {
        scan_asset_root(root, "photos", true, scope, cache, &mut out, &mut skipped)?;
    }

    cache.entries.retain(|rel, _| out.contains_key(rel));
    skipped.sort();
    skipped.dedup();
    Ok(ScanResult {
        files: out,
        skipped,
    })
}

fn parse_hex_u64(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(s, 16).ok()
}

fn parse_f_line(line: &str) -> Option<(String, String, String)> {
    let mut parts = line.splitn(4, ' ');
    let tag = parts.next()?;
    if tag != "f" {
        return None;
    }
    let md5 = parts.next()?;
    let drive_id = parts.next()?;
    let rel = parts.next()?;
    if md5.is_empty() || rel.is_empty() {
        return None;
    }
    Some((md5.to_string(), drive_id.to_string(), rel.to_string()))
}

fn parse_s_line(line: &str) -> Option<(String, PageBase)> {
    let mut parts = line.splitn(6, ' ');
    let tag = parts.next()?;
    if tag != "s" {
        return None;
    }
    let header = parse_hex_u64(parts.next()?)?;
    let critical = parse_hex_u64(parts.next()?)?;
    let safe = parse_hex_u64(parts.next()?)?;
    let strokes_tok = parts.next()?;
    let rel = parts.next()?;
    if rel.is_empty() {
        return None;
    }
    let strokes = if strokes_tok == "-" {
        Vec::new()
    } else {
        let mut out = Vec::new();
        for tok in strokes_tok.split(',') {
            out.push(parse_hex_u64(tok)?);
        }
        out
    };
    Some((
        rel.to_string(),
        PageBase {
            header,
            critical,
            safe,
            strokes,
        },
    ))
}

fn load_state_file(path: &Path, allow_meta: bool, state: &mut SyncState) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => {
            qlog_str(&format!(
                "gsync: state skip non-regular file {}",
                path.display()
            ));
            return false;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return true,
        Err(e) => {
            qlog_str(&format!(
                "gsync: state cannot stat {}: {}",
                path.display(),
                e
            ));
            return false;
        }
    }

    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            qlog_str(&format!(
                "gsync: state cannot read {}: {}",
                path.display(),
                e
            ));
            return false;
        }
    };

    let mut pending_pages: BTreeMap<String, PageBase> = BTreeMap::new();
    let mut loaded_entries: usize = 0;
    let mut had_errors = false;
    let mut saw_hydrated_line = false;
    for (idx, raw_line) in bytes.split(|&b| b == b'\n').enumerate() {
        let line_no = idx + 1;
        let raw_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let Ok(line) = std::str::from_utf8(raw_line) else {
            qlog_str(&format!(
                "gsync: state skip non-utf8 line {}:{}",
                path.display(),
                line_no
            ));
            had_errors = true;
            continue;
        };
        if line.is_empty() || line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if allow_meta {
            if line == "device" {
                state.device.clear();
                continue;
            }
            if let Some(val) = line.strip_prefix("device ") {
                state.device = val.to_string();
                continue;
            }
            if line == "folder_id" {
                state.folder_id.clear();
                continue;
            }
            if let Some(val) = line.strip_prefix("folder_id ") {
                state.folder_id = val.to_string();
                continue;
            }
            if line == "changes_token" {
                state.changes_token.clear();
                continue;
            }
            if let Some(val) = line.strip_prefix("changes_token ") {
                state.changes_token = val.to_string();
                continue;
            }
            if line == "hydrated" {
                saw_hydrated_line = true;
                state.hydrated.clear();
                continue;
            }
            if let Some(val) = line.strip_prefix("hydrated ") {
                saw_hydrated_line = true;
                state.hydrated.clear();
                for tok in val.split(',') {
                    if let Some(cat) = SyncCategory::from_name(tok.trim()) {
                        state.hydrated.insert(cat);
                    }
                }
                continue;
            }
        }
        if line.starts_with("f ") {
            if let Some((md5, drive_id, rel)) = parse_f_line(line) {
                let page = pending_pages.remove(&rel);
                state.files.insert(
                    rel,
                    BaseEntry {
                        md5,
                        drive_id,
                        page,
                    },
                );
                loaded_entries += 1;
            } else {
                qlog_str(&format!(
                    "gsync: state skip garbled f line {}:{}",
                    path.display(),
                    line_no
                ));
                had_errors = true;
            }
        } else if line.starts_with("s ") {
            if let Some((rel, pb)) = parse_s_line(line) {
                if let Some(entry) = state.files.get_mut(&rel) {
                    entry.page = Some(pb);
                } else {
                    pending_pages.insert(rel, pb);
                }
            } else {
                qlog_str(&format!(
                    "gsync: state skip garbled s line {}:{}",
                    path.display(),
                    line_no
                ));
                had_errors = true;
            }
        } else {
            qlog_str(&format!(
                "gsync: state skip unknown line {}:{}",
                path.display(),
                line_no
            ));
            had_errors = true;
        }
    }

    if allow_meta && !saw_hydrated_line && !state.changes_token.is_empty() {
        state.hydrated.insert(SyncCategory::Notebooks);
    }

    for rel in pending_pages.keys() {
        qlog_str(&format!(
            "gsync: state skip orphaned s line for {} in {}",
            rel,
            path.display()
        ));
    }

    allow_meta || loaded_entries > 0 || !had_errors
}

fn validate_no_newline(label: &str, value: &str) -> io::Result<()> {
    if value.contains('\n') || value.contains('\r') {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("state field {label} contains newline"),
        ));
    }
    Ok(())
}

fn validate_token_field(label: &str, value: &str, allow_empty: bool) -> io::Result<()> {
    if (!allow_empty && value.is_empty())
        || value.contains(' ')
        || value.contains('\n')
        || value.contains('\r')
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("state field {label} is invalid: {value:?}"),
        ));
    }
    Ok(())
}

fn append_entries(out: &mut String, entries: &[(&str, &BaseEntry)]) -> io::Result<()> {
    for &(rel, entry) in entries {
        if rel.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "state entry has empty rel path",
            ));
        }
        validate_no_newline("rel", rel)?;
        validate_token_field("md5", &entry.md5, false)?;
        validate_token_field("drive_id", &entry.drive_id, true)?;
        let _ = writeln!(out, "f {} {} {}", entry.md5, entry.drive_id, rel);
        if let Some(page) = &entry.page {
            let _ = write!(
                out,
                "s {:016x} {:016x} {:016x} ",
                page.header, page.critical, page.safe
            );
            if page.strokes.is_empty() {
                out.push('-');
            } else {
                for (i, stroke) in page.strokes.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{stroke:016x}");
                }
            }
            let _ = writeln!(out, " {rel}");
        }
    }
    Ok(())
}

fn format_root_state(state: &SyncState, entries: &[(&str, &BaseEntry)]) -> io::Result<String> {
    validate_no_newline("device", &state.device)?;
    validate_no_newline("folder_id", &state.folder_id)?;
    validate_no_newline("changes_token", &state.changes_token)?;

    let mut out = String::new();
    out.push_str(STATE_HEADER);
    out.push('\n');
    if !state.device.is_empty() {
        let _ = writeln!(out, "device {}", state.device);
    }
    if !state.folder_id.is_empty() {
        let _ = writeln!(out, "folder_id {}", state.folder_id);
    }
    if !state.changes_token.is_empty() {
        let _ = writeln!(out, "changes_token {}", state.changes_token);
    }
    if !state.hydrated.is_empty() {
        let cats: Vec<&str> = state.hydrated.iter().map(|c| c.as_str()).collect();
        let _ = writeln!(out, "hydrated {}", cats.join(","));
    } else if !state.changes_token.is_empty() {
        let _ = writeln!(out, "hydrated");
    }
    append_entries(&mut out, entries)?;
    Ok(out)
}

fn format_notebook_state(entries: &[(&str, &BaseEntry)]) -> io::Result<String> {
    let mut out = String::new();
    out.push_str(STATE_HEADER);
    out.push('\n');
    append_entries(&mut out, entries)?;
    Ok(out)
}

fn parse_d_line(line: &str) -> Option<(String, String)> {
    let mut parts = line.splitn(3, ' ');
    if parts.next()? != "d" {
        return None;
    }
    let drive_id = parts.next()?;
    let rel = parts.next()?;
    if drive_id.is_empty() || rel.is_empty() {
        return None;
    }
    Some((rel.to_string(), drive_id.to_string()))
}

fn load_folders_file(path: &Path, state: &mut SyncState) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => {
            qlog_str(&format!(
                "gsync: state skip non-regular file {}",
                path.display()
            ));
            return;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return,
        Err(e) => {
            qlog_str(&format!(
                "gsync: state cannot stat {}: {}",
                path.display(),
                e
            ));
            return;
        }
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            qlog_str(&format!(
                "gsync: state cannot read {}: {}",
                path.display(),
                e
            ));
            return;
        }
    };
    for (idx, raw_line) in bytes.split(|&b| b == b'\n').enumerate() {
        let line_no = idx + 1;
        let raw_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let Ok(line) = std::str::from_utf8(raw_line) else {
            qlog_str(&format!(
                "gsync: state skip non-utf8 line {}:{}",
                path.display(),
                line_no
            ));
            continue;
        };
        if line.is_empty() || line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some((rel, drive_id)) = parse_d_line(line) {
            state.folders.insert(rel, drive_id);
        } else {
            qlog_str(&format!(
                "gsync: state skip garbled folder line {}:{}",
                path.display(),
                line_no
            ));
        }
    }
}

fn format_folders_state(folders: &BTreeMap<String, String>) -> io::Result<String> {
    let mut out = String::new();
    out.push_str(FOLDERS_HEADER);
    out.push('\n');
    for (rel, drive_id) in folders {
        if rel.is_empty() {
            continue;
        }
        validate_no_newline("folder_rel", rel)?;
        validate_token_field("folder_drive_id", drive_id, false)?;
        let _ = writeln!(out, "d {drive_id} {rel}");
    }
    Ok(out)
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

fn write_if_changed_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let is_regular = fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false);
    if is_regular {
        if let Ok(existing) = fs::read(path) {
            if existing == bytes {
                return Ok(());
            }
        }
    }
    write_file_atomic(path, bytes)
}

impl SyncState {
    /// Returns `true` if any notebook state file (or the `nb/` directory itself) failed to load.
    pub fn has_unloadable(&self) -> bool {
        self.nb_dir_unloadable || !self.unloadable_nbs.is_empty()
    }

    /// Clears `changes_token` together with the persisted Drive folder map and hydration set.
    pub fn clear_changes_token(&mut self) {
        self.changes_token.clear();
        self.folders.clear();
        self.hydrated.clear();
    }

    /// Loads sync state from `<state_dir>/root.txt`, `<state_dir>/folders.txt`, and
    /// `<state_dir>/nb/<id>.txt`. Missing files/directories yield defaults; unknown or garbled
    /// lines are logged and skipped. Any `nb/<id>.txt` file that failed to load is tracked so a
    /// subsequent `save` does not delete it as stale.
    pub fn load(state_dir: &Path) -> SyncState {
        let mut state = SyncState::default();
        let _ = load_state_file(&state_dir.join("root.txt"), true, &mut state);
        load_folders_file(&state_dir.join(FOLDERS_FILE), &mut state);

        let nb_dir = state_dir.join("nb");
        match fs::symlink_metadata(&nb_dir) {
            Ok(meta) if meta.file_type().is_dir() => match fs::read_dir(&nb_dir) {
                Ok(rd) => {
                    let mut entries_to_load: Vec<(String, PathBuf)> = Vec::new();
                    for entry in rd {
                        let Ok(entry) = entry else {
                            state.nb_dir_unloadable = true;
                            continue;
                        };
                        let name = entry.file_name();
                        let ft = match entry.file_type() {
                            Ok(ft) => ft,
                            Err(_) => {
                                if let Some(stem) =
                                    name.to_str().and_then(|s| s.strip_suffix(".txt"))
                                {
                                    state.unloadable_nbs.insert(stem.to_string());
                                } else {
                                    state.nb_dir_unloadable = true;
                                }
                                continue;
                            }
                        };
                        if !ft.is_file() {
                            continue;
                        }
                        let Some(name_str) = name.to_str() else {
                            continue;
                        };
                        if let Some(stem) = name_str.strip_suffix(".txt") {
                            entries_to_load.push((stem.to_string(), entry.path()));
                        }
                    }
                    entries_to_load.sort_by(|a, b| a.1.cmp(&b.1));
                    for (stem, path) in entries_to_load {
                        if !load_state_file(&path, false, &mut state) {
                            state.unloadable_nbs.insert(stem);
                        }
                    }
                }
                Err(e) => {
                    qlog_str(&format!(
                        "gsync: state cannot read {}: {}",
                        nb_dir.display(),
                        e
                    ));
                    state.nb_dir_unloadable = true;
                }
            },
            Ok(_) => {
                qlog_str(&format!(
                    "gsync: state skip non-directory {}",
                    nb_dir.display()
                ));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                qlog_str(&format!(
                    "gsync: state cannot stat {}: {}",
                    nb_dir.display(),
                    e
                ));
                state.nb_dir_unloadable = true;
            }
        }

        state
    }

    /// Saves `<state_dir>/nb/<id>.txt` files first, cleans up stale notebook state files
    /// (preserving any `nb/<id>.txt` that failed to load), and writes `<state_dir>/root.txt`
    /// (carrying `changes_token`) last. Rewrites only files whose serialized bytes changed,
    /// each atomically via `.tmp`, `fsync`, and `rename`.
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let mut root_entries: Vec<(&str, &BaseEntry)> = Vec::new();
        let mut nb_entries: BTreeMap<&str, Vec<(&str, &BaseEntry)>> = BTreeMap::new();
        for (rel, entry) in &self.files {
            if let Some(nb_id) = notebook_id_of(rel) {
                nb_entries.entry(nb_id).or_default().push((rel, entry));
            } else {
                root_entries.push((rel, entry));
            }
        }

        let root_text = format_root_state(self, &root_entries)?;
        let mut nb_texts: Vec<(&str, String)> = Vec::with_capacity(nb_entries.len());
        for (&nb_id, entries) in &nb_entries {
            nb_texts.push((nb_id, format_notebook_state(entries)?));
        }

        let nb_dir = state_dir.join("nb");
        fs::create_dir_all(&nb_dir)?;
        for (nb_id, text) in &nb_texts {
            write_if_changed_atomic(&nb_dir.join(format!("{nb_id}.txt")), text.as_bytes())?;
        }

        if !self.nb_dir_unloadable {
            let mut removed_any = false;
            if let Ok(rd) = fs::read_dir(&nb_dir) {
                for entry in rd.flatten() {
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if !ft.is_file() {
                        continue;
                    }
                    let name = entry.file_name();
                    let Some(name_str) = name.to_str() else {
                        continue;
                    };
                    let Some(stem) = name_str.strip_suffix(".txt") else {
                        continue;
                    };
                    if !nb_entries.contains_key(stem) && !self.unloadable_nbs.contains(stem) {
                        match fs::remove_file(entry.path()) {
                            Ok(()) => removed_any = true,
                            Err(e) if e.kind() == ErrorKind::NotFound => {}
                            Err(e) => return Err(e),
                        }
                    }
                }
            }
            if removed_any {
                if let Ok(dir) = fs::File::open(&nb_dir) {
                    let _ = dir.sync_all();
                }
            }
        }

        let folders_path = state_dir.join(FOLDERS_FILE);
        if self.folders.is_empty() {
            match fs::remove_file(&folders_path) {
                Ok(()) => {
                    if let Ok(dir) = fs::File::open(state_dir) {
                        let _ = dir.sync_all();
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        } else {
            let folders_text = format_folders_state(&self.folders)?;
            write_if_changed_atomic(&folders_path, folders_text.as_bytes())?;
        }

        write_if_changed_atomic(&state_dir.join("root.txt"), root_text.as_bytes())?;
        Ok(())
    }

    /// Saves only `<state_dir>/nb/<nb_id>.txt` (atomically if changed, or removes it if no
    /// entries remain for `nb_id` and it was not tracked as unloadable), leaving `root.txt` and
    /// all other notebook files untouched.
    pub fn save_notebook(&self, state_dir: &Path, nb_id: &str) -> io::Result<()> {
        if !is_valid_nb_id(nb_id) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("invalid notebook id: {nb_id:?}"),
            ));
        }
        let entries: Vec<(&str, &BaseEntry)> = self
            .files
            .iter()
            .filter(|(rel, _)| notebook_id_of(rel) == Some(nb_id))
            .map(|(rel, entry)| (rel.as_str(), entry))
            .collect();

        let nb_dir = state_dir.join("nb");
        let nb_path = nb_dir.join(format!("{nb_id}.txt"));
        if entries.is_empty() {
            if self.nb_dir_unloadable || self.unloadable_nbs.contains(nb_id) {
                return Ok(());
            }
            match fs::remove_file(&nb_path) {
                Ok(()) => {
                    if let Ok(dir) = fs::File::open(&nb_dir) {
                        let _ = dir.sync_all();
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            return Ok(());
        }

        let text = format_notebook_state(&entries)?;
        fs::create_dir_all(&nb_dir)?;
        write_if_changed_atomic(&nb_path, text.as_bytes())
    }
}

/// Removes all entries from `state.files`, `state.folders`, and `state.hydrated` belonging to
/// categories disabled in `scope`.
///
/// Safety invariant: if a user disables a category, deletes local files, and re-enables it later,
/// old base entries must not remain or planning would trash Drive's copies.
pub fn prune_disabled_categories(state: &mut SyncState, scope: &SyncScope) {
    state.files.retain(|rel, _| {
        category_of(rel).is_none_or(|cat| scope.policy(cat).is_enabled())
    });
    state.folders.retain(|rel_dir, _| {
        dir_category_of(rel_dir).is_none_or(|cat| scope.policy(cat).is_enabled())
    });
    state.hydrated.retain(|cat| scope.policy(*cat).is_enabled());
}

fn is_skipped(rel: &str, skipped: &[String]) -> bool {
    skipped.iter().any(|s| {
        if s.ends_with('/') {
            rel.starts_with(s.as_str())
        } else {
            rel == s
        }
    })
}

/// Computes the deterministic per-file sync plan from `(local, skipped, base, remote)` using only
/// content hashes and base state (never mtimes). Any key for which `in_scope(rel)` is false is
/// ignored entirely. Any key equal to a skipped file or under a skipped `.../` prefix gets
/// `Action::Noop`. Edit beats delete in both directions.
pub fn plan(
    local: &BTreeMap<String, FileSig>,
    skipped: &[String],
    base: &SyncState,
    remote: &BTreeMap<String, RemoteFile>,
) -> Vec<(String, Action)> {
    plan_scoped(local, skipped, base, remote, &SyncScope::notebooks_only())
}

/// Like [`plan`], restricted to categories enabled in `scope` and enforcing each category's
/// `send`/`receive` [`CategoryPolicy`].
pub fn plan_scoped(
    local: &BTreeMap<String, FileSig>,
    skipped: &[String],
    base: &SyncState,
    remote: &BTreeMap<String, RemoteFile>,
    scope: &SyncScope,
) -> Vec<(String, Action)> {
    plan_scoped_ex(local, skipped, base, remote, scope).0
}

/// Internal variant of [`plan_scoped`] that also reports whether any one-way [`CategoryPolicy`]
/// suppressed an action (`Download`/`TrashLocal` under `SendOnly`, or `Upload`/`TrashRemote` under
/// `ReceiveOnly`) such that `base` may diverge from Drive.
pub(crate) fn plan_scoped_ex(
    local: &BTreeMap<String, FileSig>,
    skipped: &[String],
    base: &SyncState,
    remote: &BTreeMap<String, RemoteFile>,
    scope: &SyncScope,
) -> (Vec<(String, Action)>, bool) {
    let mut keys: BTreeSet<&str> = BTreeSet::new();
    for k in local.keys() {
        if in_scope_with(k, scope) {
            keys.insert(k.as_str());
        }
    }
    for k in base.files.keys() {
        if in_scope_with(k, scope) {
            keys.insert(k.as_str());
        }
    }
    for k in remote.keys() {
        if in_scope_with(k, scope) {
            keys.insert(k.as_str());
        }
    }

    let mut actions = Vec::with_capacity(keys.len());
    let mut policy_diverged = false;
    for rel in keys {
        if is_skipped(rel, skipped) {
            actions.push((rel.to_string(), Action::Noop));
            continue;
        }
        let loc = local.get(rel);
        let bas = base.files.get(rel);
        let rem = remote.get(rel);
        let raw_action = match (loc, bas, rem) {
            (Some(l), Some(b), Some(r)) => {
                let l_changed = !l.md5.eq_ignore_ascii_case(&b.md5);
                let r_changed = !r.md5.eq_ignore_ascii_case(&b.md5);
                let id_changed = !b.drive_id.is_empty() && b.drive_id != r.id;
                match (l_changed, r_changed) {
                    (false, false) => Action::Noop,
                    (true, false) => Action::Upload,
                    (false, true) => {
                        if id_changed {
                            Action::Merge
                        } else {
                            Action::Download
                        }
                    }
                    (true, true) => {
                        if l.md5.eq_ignore_ascii_case(&r.md5) {
                            Action::Noop
                        } else {
                            Action::Merge
                        }
                    }
                }
            }
            (Some(l), None, Some(r)) => {
                if l.md5.eq_ignore_ascii_case(&r.md5) {
                    Action::Noop
                } else {
                    Action::Merge
                }
            }
            (Some(_), None, None) => Action::Upload,
            (None, None, Some(_)) => Action::Download,
            (None, Some(b), Some(r)) => {
                if r.md5.eq_ignore_ascii_case(&b.md5) {
                    Action::TrashRemote
                } else {
                    Action::Download
                }
            }
            (Some(l), Some(b), None) => {
                if l.md5.eq_ignore_ascii_case(&b.md5) {
                    Action::TrashLocal
                } else {
                    Action::Upload
                }
            }
            (None, Some(_), None) => Action::ForgetBase,
            (None, None, None) => continue,
        };

        let policy = category_of(rel)
            .map(|c| scope.policy(c))
            .unwrap_or(CategoryPolicy::OFF);
        let action = match (policy.send, policy.receive) {
            (true, true) => raw_action,
            (false, true) => match raw_action {
                Action::Download | Action::TrashLocal | Action::ForgetBase | Action::Noop | Action::Merge => {
                    raw_action
                }
                Action::Upload => {
                    policy_diverged = true;
                    if loc.is_some() && bas.is_some() && rem.is_none() {
                        Action::ForgetBase
                    } else {
                        Action::Noop
                    }
                }
                Action::TrashRemote => {
                    policy_diverged = true;
                    Action::Noop
                }
            },
            (true, false) => match raw_action {
                Action::Upload | Action::TrashRemote | Action::ForgetBase | Action::Noop | Action::Merge => {
                    raw_action
                }
                Action::Download | Action::TrashLocal => {
                    policy_diverged = true;
                    Action::Noop
                }
            },
            (false, false) => continue,
        };
        actions.push((rel.to_string(), action));
    }
    (actions, policy_diverged)
}

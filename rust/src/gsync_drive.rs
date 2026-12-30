//! Google Drive v3 client over `gsync_http::Http`.
//!
//! Operates strictly inside the `Grimoire Sync/` root folder, caches OAuth access tokens until
//! 60 s before expiry, writes downloads atomically (`.tmp`, fsync, rename), uses multipart
//! upload for files up to 5 MiB and resumable 8 MiB chunked upload above, moves deleted files
//! into `trash/<YYYY-MM-DD>/...` (never Google's trash), and scrubs all credentials/tokens from
//! every error message.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub use crate::gsync_http::sweep_temp;
use crate::gsync_http::{Http, HttpBody, HttpReq, HttpResp};
use crate::gsync_state::{BaseEntry, RemoteFile};
use crate::json_min::{json_get, json_item, json_parse, json_string, JsonTok, JsonType};
use crate::net_curl::{scrub, NetError};

const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DRIVE_API: &str = "https://www.googleapis.com/drive/v3";
const DRIVE_UPLOAD_API: &str = "https://www.googleapis.com/upload/drive/v3";
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const MULTIPART_LIMIT: u64 = 5 * 1024 * 1024;
const RESUMABLE_CHUNK: usize = 8 * 1024 * 1024;
const TOKEN_REFRESH_MARGIN_SECS: u64 = 60;
const ERR_BODY_CUT: usize = 300;
const MAX_RESUMABLE_RETRIES: u32 = 3;
const API_TIMEOUT_S: u32 = 120;
const TRANSFER_TIMEOUT_S: u32 = 600;

static DL_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, PartialEq, Eq)]
pub struct GoogleCreds {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
}

impl fmt::Debug for GoogleCreds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleCreds")
            .field("client_id", &self.client_id)
            .field("client_secret", &"***")
            .field("refresh_token", &"***")
            .finish()
    }
}

/// Loads OAuth credentials from a `google.ini` file (`client_id=`, `client_secret=`,
/// `refresh_token=`). Returns `None` if unreadable or any field is missing/empty.
pub fn load_creds(path: &Path) -> Option<GoogleCreds> {
    let text = fs::read_to_string(path).ok()?;
    let mut client_id = String::new();
    let mut client_secret = String::new();
    let mut refresh_token = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with(';')
            || (line.starts_with('[') && line.ends_with(']'))
        {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim();
        match k.trim() {
            "client_id" => client_id = val.to_string(),
            "client_secret" => client_secret = val.to_string(),
            "refresh_token" => refresh_token = val.to_string(),
            _ => {}
        }
    }
    if client_id.is_empty() || client_secret.is_empty() || refresh_token.is_empty() {
        return None;
    }
    Some(GoogleCreds {
        client_id,
        client_secret,
        refresh_token,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveError {
    NeedsSignIn,
    NoNetwork,
    /// A download or upload ran out of time: that file's own trouble, not the network's.
    Timeout,
    Quota,
    Http(u16, String),
    Other(String),
}

impl fmt::Display for DriveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriveError::NeedsSignIn => write!(f, "Sync needs sign-in"),
            DriveError::NoNetwork => write!(f, "No network"),
            DriveError::Timeout => write!(f, "The transfer timed out"),
            DriveError::Quota => write!(f, "Google Drive storage quota exceeded"),
            DriveError::Http(code, msg) => write!(f, "HTTP {code}: {msg}"),
            DriveError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for DriveError {}

#[derive(Debug, Clone)]
struct DriveEntry {
    id: String,
    name: String,
    mime_type: String,
    md5: String,
    size: u64,
    modified_time: String,
    /// Only requested (and set) where `ensure_root` chooses between folders.
    created_time: String,
    parents: Vec<String>,
}

struct DownloadTmpGuard {
    path: PathBuf,
    armed: bool,
}

impl DownloadTmpGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DownloadTmpGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    pub file: RemoteFile,
    pub parents: Vec<String>,
    pub trashed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveChangeFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub md5: String,
    pub size: u64,
    pub modified_time: String,
    pub parents: Vec<String>,
    pub trashed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveChange {
    pub file_id: String,
    pub removed: bool,
    pub file: Option<DriveChangeFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeList {
    pub changes: Vec<DriveChange>,
    pub new_start_page_token: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtreeList {
    pub files: BTreeMap<String, RemoteFile>,
    pub folders: BTreeMap<String, String>,
    pub has_duplicates: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerDriveError {
    Unauthorized,
    Err(DriveError),
}

/// Stateless, `Sync` Drive worker handle sharing an already-fetched OAuth bearer token.
/// Used by bounded parallel listing and content transfers via `std::thread::scope`.
#[derive(Clone, Copy)]
pub struct DriveWorker<'a> {
    http: &'a dyn Http,
    creds: &'a GoogleCreds,
    token: &'a str,
    seen_tokens: &'a [String],
}

pub struct Drive<'h> {
    http: &'h dyn Http,
    creds: GoogleCreds,
    access_token: Option<String>,
    token_refresh_at: Option<Instant>,
    seen_tokens: Vec<String>,
    root_id: Option<String>,
    tree_listed: bool,
    folder_ids: BTreeMap<String, String>,
    file_ids: BTreeMap<String, String>,
    file_parents: BTreeMap<String, String>,
    listed_parents: BTreeMap<String, String>,
    duplicates: Vec<(String, String)>,
    /// Drive's own clock (the `Date` header) at the last list response, in unix seconds.
    server_time: Option<i64>,
    /// Relative paths that were downloaded or uploaded, and those whose transfer ran out of time.
    transferred: BTreeSet<String>,
    timed_out: BTreeSet<String>,
}

impl<'h> Drive<'h> {
    pub fn new(http: &'h dyn Http, creds: GoogleCreds) -> Self {
        if let Some(dir) = http.work_dir() {
            sweep_temp(dir);
        }
        Self {
            http,
            creds,
            access_token: None,
            token_refresh_at: None,
            seen_tokens: Vec::new(),
            root_id: None,
            tree_listed: false,
            folder_ids: BTreeMap::new(),
            file_ids: BTreeMap::new(),
            file_parents: BTreeMap::new(),
            listed_parents: BTreeMap::new(),
            duplicates: Vec::new(),
            server_time: None,
            transferred: BTreeSet::new(),
            timed_out: BTreeSet::new(),
        }
    }

    /// What this client's transfers did so far: (went through, ran out of time).
    pub fn transfers(&self) -> (&BTreeSet<String>, &BTreeSet<String>) {
        (&self.transferred, &self.timed_out)
    }

    /// Counts `rel` as gone through: it is in step with no transfer needed.
    pub fn mark_settled(&mut self, rel: &str) {
        self.transferred.insert(rel.to_string());
    }

    fn note_transfer<T>(&mut self, rel: Option<String>, done: &Result<T, DriveError>) {
        let Some(rel) = rel else { return };
        match done {
            Ok(_) => {
                self.transferred.insert(rel);
            }
            Err(DriveError::Timeout) => {
                self.timed_out.insert(rel);
            }
            Err(_) => {}
        }
    }

    /// Older duplicate `(rel, drive_id)` pairs found during the most recent `list_tree`.
    pub fn duplicates(&self) -> &[(String, String)] {
        &self.duplicates
    }

    /// Returns the parent folder id where `list_tree` (or a subsequent create-upload) placed `rel`.
    pub fn listed_parent(&self, rel: &str) -> Option<&str> {
        self.listed_parents.get(rel).map(String::as_str)
    }

    /// Evicts any cached file id and listed parent for `rel` so the next `upload(rel, _, None)`
    /// creates a new Drive file instead of updating a stale id.
    pub fn forget_file(&mut self, rel: &str) {
        self.file_ids.remove(rel);
        self.listed_parents.remove(rel);
    }

    /// Cached Drive folder IDs keyed by relative directory path (`""` is the sync root).
    pub fn folder_ids(&self) -> &BTreeMap<String, String> {
        &self.folder_ids
    }

    /// Cached Drive folder ID for `dir` (`""` is the sync root).
    pub fn folder_id_for(&self, dir: &str) -> Option<&str> {
        self.folder_ids.get(dir).map(String::as_str)
    }

    /// Ensures the folder path `dir` exists under the sync root and returns its Drive folder ID.
    pub fn ensure_folder(&mut self, dir: &str) -> Result<String, DriveError> {
        self.ensure_folder_path(dir)
    }

    /// Hydrates cached folder and file IDs from persisted `SyncState` so local-only uploads and
    /// moves can run without a full `list_tree`.
    pub fn hydrate_from_state(
        &mut self,
        root_id: &str,
        folders: &BTreeMap<String, String>,
        files: &BTreeMap<String, BaseEntry>,
    ) {
        self.root_id = Some(root_id.to_string());
        self.tree_listed = false;
        self.folder_ids.clear();
        self.file_ids.clear();
        self.file_parents.clear();
        self.listed_parents.clear();
        self.duplicates.clear();
        self.folder_ids.insert(String::new(), root_id.to_string());
        for (rel_dir, fid) in folders {
            if !rel_dir.is_empty() && !fid.is_empty() {
                self.folder_ids.insert(rel_dir.clone(), fid.clone());
            }
        }
        for (rel, entry) in files {
            if entry.drive_id.is_empty() {
                continue;
            }
            self.file_ids.insert(rel.clone(), entry.drive_id.clone());
            let dir = match rel.rsplit_once('/') {
                Some((d, _)) => d,
                None => "",
            };
            if let Some(pid) = self.folder_ids.get(dir).cloned() {
                self.file_parents.insert(entry.drive_id.clone(), pid.clone());
                self.listed_parents.insert(rel.clone(), pid);
            }
        }
    }

    /// Hydrates cached folder and file IDs from a delta-updated `(folders, remote)` view so
    /// incremental downloads, merges, uploads, and moves can run without a full `list_tree`.
    pub fn hydrate_from_remote(
        &mut self,
        root_id: &str,
        folders: &BTreeMap<String, String>,
        remote: &BTreeMap<String, RemoteFile>,
    ) {
        self.root_id = Some(root_id.to_string());
        self.tree_listed = false;
        self.folder_ids.clear();
        self.file_ids.clear();
        self.file_parents.clear();
        self.listed_parents.clear();
        self.duplicates.clear();
        self.folder_ids.insert(String::new(), root_id.to_string());
        for (rel_dir, fid) in folders {
            if !rel_dir.is_empty() && !fid.is_empty() {
                self.folder_ids.insert(rel_dir.clone(), fid.clone());
            }
        }
        for (rel, rf) in remote {
            if rf.id.is_empty() {
                continue;
            }
            self.file_ids.insert(rel.clone(), rf.id.clone());
            let dir = match rel.rsplit_once('/') {
                Some((d, _)) => d,
                None => "",
            };
            if let Some(pid) = self.folder_ids.get(dir).cloned() {
                self.file_parents.insert(rf.id.clone(), pid.clone());
                self.listed_parents.insert(rel.clone(), pid);
            }
        }
    }

    /// Ensures a non-expired OAuth access token is cached and returns it.
    pub fn ensure_access_token(&mut self) -> Result<String, DriveError> {
        self.ensure_token()
    }

    /// Forces an OAuth access token refresh (used when a parallel worker receives HTTP 401).
    pub fn force_refresh_token(&mut self) -> Result<String, DriveError> {
        self.token_refresh_at = None;
        self.refresh_token()
    }

    /// Creates a `Sync` worker handle bound to a pre-fetched bearer `token`.
    pub fn worker<'a>(&'a self, token: &'a str) -> DriveWorker<'a> {
        DriveWorker {
            http: self.http,
            creds: &self.creds,
            token,
            seen_tokens: &self.seen_tokens,
        }
    }

    /// Records the outcome of a parallel transfer in the same `SlowFiles` tracking sets used by
    /// `download` / `upload`.
    pub fn record_transfer_result(&mut self, rel: &str, ok: bool, timed_out: bool) {
        if ok {
            self.transferred.insert(rel.to_string());
        } else if timed_out {
            self.timed_out.insert(rel.to_string());
        }
    }

    /// Updates Drive's internal file-ID and parent caches after a parallel worker uploads `rel`.
    pub fn record_uploaded_file(&mut self, rel: &str, rf: &RemoteFile, parent_id: Option<&str>) {
        self.file_ids.insert(rel.to_string(), rf.id.clone());
        if let Some(pid) = parent_id {
            self.file_parents.insert(rf.id.clone(), pid.to_string());
            self.listed_parents.insert(rel.to_string(), pid.to_string());
        }
    }

    /// Fetches the current Google Drive changes startPageToken (`GET /drive/v3/changes/startPageToken`).
    /// Returns `Ok(String::new())` if the JSON response omits or leaves `startPageToken` empty.
    pub fn get_start_page_token(&mut self) -> Result<String, DriveError> {
        let url = format!("{DRIVE_API}/changes/startPageToken");
        let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
        let (toks, n) = parse_json(&resp.body).ok_or_else(|| {
            DriveError::Other("Drive startPageToken response is not valid JSON".into())
        })?;
        let tok = jstr(&resp.body, &toks[..n as usize], 0, "startPageToken", 4096)
            .unwrap_or_default();
        Ok(tok)
    }

    /// Lists all Google Drive changes since `page_token`, following pagination until
    /// `newStartPageToken` is returned.
    pub fn list_changes(&mut self, page_token: &str) -> Result<ChangeList, DriveError> {
        let fields = "nextPageToken,newStartPageToken,changes(fileId,removed,file(id,name,mimeType,md5Checksum,size,modifiedTime,parents,trashed))";
        let mut cur_token = page_token.to_string();
        let mut all_changes = Vec::new();
        loop {
            let url = format!(
                "{DRIVE_API}/changes?pageToken={}&pageSize=1000&includeRemoved=true&fields={}",
                url_encode(&cur_token),
                url_encode(fields)
            );
            let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
            if let Some(now) = find_header(&resp.headers, "date").and_then(parse_http_date) {
                self.server_time = Some(now);
            }
            let (changes, next_page, new_start) = parse_changes_page(&resp.body)?;
            all_changes.extend(changes);
            match next_page {
                Some(tok) if !tok.is_empty() => cur_token = tok,
                _ => {
                    let new_start_page_token = new_start
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            DriveError::Other(
                                "Drive changes response missing newStartPageToken".into(),
                            )
                        })?;
                    return Ok(ChangeList {
                        changes: all_changes,
                        new_start_page_token,
                    });
                }
            }
        }
    }

    /// Walks a single newly discovered folder `(root_rel, root_folder_id)` and all of its
    /// descendants without touching `Drive`'s cached tree maps. Sets `has_duplicates` if any
    /// duplicate same-name folder or file is encountered so the caller can fall back to a full
    /// `list_tree` + duplicate resolution.
    pub fn list_subtree(
        &mut self,
        root_rel: &str,
        root_folder_id: &str,
    ) -> Result<SubtreeList, DriveError> {
        let fields = "files(id,name,mimeType,md5Checksum,size,modifiedTime,parents),nextPageToken";
        let mut out = SubtreeList::default();
        if !root_rel.is_empty() {
            out.folders
                .insert(root_rel.to_string(), root_folder_id.to_string());
        }
        let mut queue: Vec<(String, String)> =
            vec![(root_rel.to_string(), root_folder_id.to_string())];
        let mut visited: BTreeSet<String> = BTreeSet::new();
        visited.insert(root_folder_id.to_string());

        while let Some((prefix, folder_id)) = queue.pop() {
            let q = format!("'{}' in parents and trashed=false", drive_q_escape(&folder_id));
            let entries = self.list_query(&q, fields)?;
            for entry in entries {
                if entry.id.is_empty()
                    || entry.name.is_empty()
                    || entry.name.contains('/')
                    || entry.name == "."
                    || entry.name == ".."
                {
                    continue;
                }
                let rel = if prefix.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{prefix}/{}", entry.name)
                };
                if entry.mime_type == FOLDER_MIME {
                    if prefix.is_empty() && entry.name == "trash" {
                        continue;
                    }
                    if let Some(existing) = out.folders.get(&rel) {
                        if existing != &entry.id {
                            out.has_duplicates = true;
                            return Ok(out);
                        }
                        continue;
                    }
                    out.folders.insert(rel.clone(), entry.id.clone());
                    if visited.insert(entry.id.clone()) {
                        queue.push((rel, entry.id));
                    }
                } else {
                    if out.files.contains_key(&rel) {
                        out.has_duplicates = true;
                        return Ok(out);
                    }
                    out.files.insert(
                        rel,
                        RemoteFile {
                            id: entry.id,
                            md5: entry.md5,
                            size: entry.size,
                        },
                    );
                }
            }
        }
        Ok(out)
    }

    /// Finds or creates the named sync root folder directly under Google Drive's `'root'`.
    /// Drive allows several folders of one name: the oldest (by `createdTime`, then id) is
    /// taken, so that every device ends up in the same one.
    pub fn ensure_root(&mut self, name: &str) -> Result<String, DriveError> {
        self.ensure_root_with_cached(name, None)
    }

    /// `ensure_root`, for a device that knows the folder it used last: a search that finds
    /// nothing (Drive's index can lag) takes that folder if it still is one, instead of
    /// creating a second.
    pub fn ensure_root_with_cached(
        &mut self,
        name: &str,
        cached: Option<&str>,
    ) -> Result<String, DriveError> {
        let q = format!(
            "'root' in parents and name='{}' and mimeType='{}' and trashed=false",
            drive_q_escape(name),
            FOLDER_MIME
        );
        let found = self.list_query(&q, "files(id,name,mimeType,createdTime,parents),nextPageToken")?;
        let id = if let Some(best) = pick_oldest(&found) {
            best.id.clone()
        } else {
            match cached.filter(|id| !id.is_empty()) {
                Some(id) if self.still_root_folder(id, name)? => id.to_string(),
                _ => self.create_folder("root", name)?,
            }
        };
        self.set_root_cache(&id);
        Ok(id)
    }

    /// Whether `id` still is a folder called `name`, not trashed, in My Drive's root. An error
    /// other than "not found" leaves that unknown and is returned: nothing is created then.
    fn still_root_folder(&mut self, id: &str, name: &str) -> Result<bool, DriveError> {
        let url = format!(
            "{DRIVE_API}/files/{}?fields={}",
            url_encode(id),
            url_encode("id,name,mimeType,trashed,parents")
        );
        let body = match self.call_api("GET", &url, &[], HttpBody::None, None) {
            Ok(resp) => resp.body,
            Err(DriveError::Http(404, _)) => return Ok(false),
            Err(e) => return Err(e),
        };
        let (toks, n) = parse_json(&body)
            .ok_or_else(|| DriveError::Other("Drive file response is not valid JSON".into()))?;
        let toks = &toks[..n as usize];
        if jstr(&body, toks, 0, "mimeType", 256).as_deref() != Some(FOLDER_MIME)
            || jstr(&body, toks, 0, "name", 4096).as_deref() != Some(name)
            || jbool(&body, toks, 0, "trashed") != Some(false)
        {
            return Ok(false);
        }
        let parents = jstr_array(&body, toks, 0, "parents");
        // `parents` carries the root folder's real id, not the alias.
        let url = format!("{DRIVE_API}/files/root?fields=id");
        let root_id = match self.call_api("GET", &url, &[], HttpBody::None, None) {
            Ok(resp) => parse_json(&resp.body)
                .and_then(|(toks, n)| jstr(&resp.body, &toks[..n as usize], 0, "id", 512)),
            // The app's scope may not see My Drive's root itself: the folder is then taken on
            // its name and state alone, which is better than a second folder.
            Err(DriveError::Http(403 | 404, _)) => None,
            Err(e) => return Err(e),
        };
        Ok(root_id.is_none_or(|root| parents.iter().any(|p| *p == root || p == "root")))
    }

    /// Walks all folders under `root` and returns every file keyed by `/`-joined path relative
    /// to `root`. Folders are excluded from the returned map. Duplicate same-name files keep the
    /// newest by `modifiedTime` and record the others in `duplicates()`.
    pub fn list_tree(&mut self, root: &str) -> Result<BTreeMap<String, RemoteFile>, DriveError> {
        self.list_tree_ex(root, 1, None)
    }

    /// Like [`Self::list_tree`], with bounded per-BFS-level concurrency and an optional per-folder
    /// progress callback `(folders_done, folders_total)`.
    pub fn list_tree_ex(
        &mut self,
        root: &str,
        concurrency: usize,
        on_folder: Option<&(dyn Fn(u32, u32) + Sync)>,
    ) -> Result<BTreeMap<String, RemoteFile>, DriveError> {
        self.root_id = Some(root.to_string());
        self.folder_ids.clear();
        self.file_ids.clear();
        self.file_parents.clear();
        self.listed_parents.clear();
        self.duplicates.clear();
        self.folder_ids.insert(String::new(), root.to_string());

        let concurrency = concurrency.max(1);
        let fields = "files(id,name,mimeType,md5Checksum,size,modifiedTime,parents),nextPageToken";
        let mut current_level: Vec<(String, String)> = vec![(String::new(), root.to_string())];
        let mut visited: BTreeSet<String> = BTreeSet::new();
        visited.insert(root.to_string());

        let mut folder_best: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut file_best: BTreeMap<String, (RemoteFile, String, String)> = BTreeMap::new();
        let mut folders_done: u32 = 0;
        let mut folders_total: u32 = 1;

        while !current_level.is_empty() {
            let level_entries = if concurrency <= 1 || current_level.len() == 1 {
                let mut out = Vec::with_capacity(current_level.len());
                for (_, folder_id) in &current_level {
                    let q = format!("'{}' in parents and trashed=false", drive_q_escape(folder_id));
                    let entries = self.list_query(&q, fields)?;
                    folders_done += 1;
                    if let Some(cb) = on_folder {
                        cb(folders_done, folders_total);
                    }
                    out.push(entries);
                }
                out
            } else {
                let (entries, new_done) = self.list_level_parallel(
                    &current_level,
                    fields,
                    concurrency,
                    folders_done,
                    folders_total,
                    on_folder,
                )?;
                folders_done = new_done;
                entries
            };

            let mut next_level: Vec<(String, String)> = Vec::new();
            for ((prefix, folder_id), entries) in current_level.into_iter().zip(level_entries) {
                for entry in entries {
                    if entry.id.is_empty()
                        || entry.name.is_empty()
                        || entry.name.contains('/')
                        || entry.name == "."
                        || entry.name == ".."
                    {
                        continue;
                    }
                    let rel = if prefix.is_empty() {
                        entry.name.clone()
                    } else {
                        format!("{prefix}/{}", entry.name)
                    };
                    if entry.mime_type == FOLDER_MIME {
                        let replace = match folder_best.get(&rel) {
                            None => true,
                            Some((cur_id, cur_mt)) => {
                                cmp_rfc3339(&entry.modified_time, cur_mt)
                                    .then_with(|| entry.id.cmp(cur_id))
                                    == Ordering::Greater
                            }
                        };
                        if replace {
                            folder_best
                                .insert(rel.clone(), (entry.id.clone(), entry.modified_time.clone()));
                        }
                        if !(prefix.is_empty() && entry.name == "trash")
                            && visited.insert(entry.id.clone())
                        {
                            folders_total += 1;
                            next_level.push((rel, entry.id));
                        }
                    } else {
                        let parent = entry
                            .parents
                            .first()
                            .cloned()
                            .unwrap_or_else(|| folder_id.clone());
                        self.file_parents.insert(entry.id.clone(), parent);
                        let rf = RemoteFile {
                            id: entry.id.clone(),
                            md5: entry.md5,
                            size: entry.size,
                        };
                        match file_best.get(&rel) {
                            None => {
                                file_best.insert(rel, (rf, entry.modified_time, folder_id.clone()));
                            }
                            Some((cur_rf, cur_mt, _)) => {
                                let newer = cmp_rfc3339(&entry.modified_time, cur_mt)
                                    .then_with(|| rf.id.cmp(&cur_rf.id))
                                    == Ordering::Greater;
                                if newer {
                                    let old_id = cur_rf.id.clone();
                                    self.duplicates.push((rel.clone(), old_id));
                                    file_best
                                        .insert(rel, (rf, entry.modified_time, folder_id.clone()));
                                } else {
                                    self.duplicates.push((rel, rf.id));
                                }
                            }
                        }
                    }
                }
            }
            current_level = next_level;
        }

        for (rel_dir, (id, _)) in folder_best {
            self.folder_ids.insert(rel_dir, id);
        }

        let mut result = BTreeMap::new();
        for (rel, (rf, _, parent_folder_id)) in file_best {
            self.file_ids.insert(rel.clone(), rf.id.clone());
            self.listed_parents.insert(rel.clone(), parent_folder_id);
            result.insert(rel, rf);
        }
        self.tree_listed = true;
        Ok(result)
    }

    fn list_level_parallel(
        &mut self,
        level: &[(String, String)],
        fields: &str,
        concurrency: usize,
        folders_done: u32,
        folders_total: u32,
        on_folder: Option<&(dyn Fn(u32, u32) + Sync)>,
    ) -> Result<(Vec<Vec<DriveEntry>>, u32), DriveError> {
        let mut token = self.ensure_token()?;
        let mut slots: Vec<Option<Vec<DriveEntry>>> = vec![None; level.len()];
        let mut pending: Vec<usize> = (0..level.len()).collect();
        let done_counter = AtomicU32::new(folders_done);
        let mut refreshed = false;

        loop {
            type ListBatchOutcome = (usize, Result<(Vec<DriveEntry>, Option<i64>), WorkerDriveError>);
            let worker = self.worker(&token);
            let next_pos = AtomicUsize::new(0);
            let cancel = AtomicBool::new(false);
            let outcomes: Mutex<Vec<ListBatchOutcome>> =
                Mutex::new(Vec::with_capacity(pending.len()));
            let worker_count = concurrency.min(pending.len()).max(1);

            std::thread::scope(|s| {
                for _ in 0..worker_count {
                    let pending_ref = &pending;
                    let next_ref = &next_pos;
                    let cancel_ref = &cancel;
                    let outcomes_ref = &outcomes;
                    let done_ref = &done_counter;
                    s.spawn(move || loop {
                        if cancel_ref.load(AtomicOrdering::Acquire) {
                            break;
                        }
                        let pos = next_ref.fetch_add(1, AtomicOrdering::Relaxed);
                        if pos >= pending_ref.len() {
                            break;
                        }
                        let idx = pending_ref[pos];
                        let folder_id = &level[idx].1;
                        let q = format!(
                            "'{}' in parents and trashed=false",
                            drive_q_escape(folder_id)
                        );
                        let res = worker.list_query(&q, fields);
                        match &res {
                            Ok(_) => {
                                let d = done_ref.fetch_add(1, AtomicOrdering::Relaxed) + 1;
                                if let Some(cb) = on_folder {
                                    cb(d, folders_total);
                                }
                            }
                            Err(WorkerDriveError::Unauthorized) => {}
                            Err(WorkerDriveError::Err(_)) => {
                                cancel_ref.store(true, AtomicOrdering::Release);
                            }
                        }
                        outcomes_ref.lock().unwrap().push((idx, res));
                    });
                }
            });

            let batch = outcomes.into_inner().unwrap();
            let mut retry_indices = Vec::new();
            let mut first_err: Option<DriveError> = None;
            for (idx, res) in batch {
                match res {
                    Ok((entries, srv_time)) => {
                        if let Some(t) = srv_time {
                            self.server_time = Some(t);
                        }
                        slots[idx] = Some(entries);
                    }
                    Err(WorkerDriveError::Unauthorized) => {
                        retry_indices.push(idx);
                    }
                    Err(WorkerDriveError::Err(e)) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }
            if let Some(e) = first_err {
                return Err(e);
            }
            if retry_indices.is_empty() {
                break;
            }
            if refreshed {
                return Err(DriveError::NeedsSignIn);
            }
            refreshed = true;
            retry_indices.sort_unstable();
            token = self.force_refresh_token()?;
            pending = retry_indices;
        }

        let mut out = Vec::with_capacity(level.len());
        for slot in slots {
            out.push(slot.unwrap_or_default());
        }
        Ok((out, done_counter.load(AtomicOrdering::Relaxed)))
    }

    /// Downloads file `id` atomically to `to` (writes to a sibling `.tmp`, fsyncs, then renames).
    pub fn download(&mut self, id: &str, to: &Path) -> Result<(), DriveError> {
        let done = self.fetch(id, to);
        let listed = self.file_ids.iter().find(|(_, v)| *v == id).map(|(rel, _)| rel);
        let rel = listed
            .or_else(|| self.duplicates.iter().find(|(_, d)| d == id).map(|(rel, _)| rel))
            .cloned();
        self.note_transfer(rel, &done);
        done
    }

    fn fetch(&mut self, id: &str, to: &Path) -> Result<(), DriveError> {
        if let Some(parent) = to.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    DriveError::Other(format!("cannot create dir {}: {e}", parent.display()))
                })?;
            }
        }
        let fname = to
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("download");
        let seq = DL_TMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let tmp = to.with_file_name(format!(".{fname}.{}.{seq}.tmp", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let mut guard = DownloadTmpGuard::new(tmp.clone());

        let url = format!("{DRIVE_API}/files/{}?alt=media", url_encode(id));
        let resp = self.call_api_with_timeout(
            "GET",
            &url,
            &[],
            HttpBody::None,
            Some(&tmp),
            TRANSFER_TIMEOUT_S,
        )?;

        if !resp.body.is_empty() || !tmp.exists() {
            let mut f = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|e| DriveError::Other(format!("cannot create tmp file: {e}")))?;
            f.write_all(&resp.body)
                .map_err(|e| DriveError::Other(format!("cannot write tmp file: {e}")))?;
            f.sync_all()
                .map_err(|e| DriveError::Other(format!("cannot fsync tmp file: {e}")))?;
        } else {
            let f = File::open(&tmp)
                .map_err(|e| DriveError::Other(format!("cannot open tmp file: {e}")))?;
            f.sync_all()
                .map_err(|e| DriveError::Other(format!("cannot fsync tmp file: {e}")))?;
        }

        fs::rename(&tmp, to)
            .map_err(|e| DriveError::Other(format!("cannot rename tmp to {}: {e}", to.display())))?;
        guard.disarm();
        if let Some(parent) = to.parent() {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }

    /// Uploads `from` to `rel` under the sync root. Uses multipart upload for files `<= 5 MiB`
    /// and resumable 8 MiB chunked upload above. Updates in place when `existing` is `Some(id)`
    /// or when `rel` is present in the listed-tree cache.
    pub fn upload(
        &mut self,
        rel: &str,
        from: &Path,
        existing: Option<&str>,
    ) -> Result<RemoteFile, DriveError> {
        let done = self.send_file(rel, from, existing);
        self.note_transfer(Some(rel.to_string()), &done);
        done
    }

    fn send_file(
        &mut self,
        rel: &str,
        from: &Path,
        existing: Option<&str>,
    ) -> Result<RemoteFile, DriveError> {
        let (dir, name) = split_rel(rel)?;
        let target_id = existing
            .map(str::to_string)
            .or_else(|| self.file_ids.get(rel).cloned());
        let parent_id = if target_id.is_none() {
            Some(self.ensure_folder_path(dir)?)
        } else {
            None
        };

        let meta = fs::metadata(from).map_err(|e| {
            DriveError::Other(format!("cannot stat {}: {e}", from.display()))
        })?;
        let total_size = meta.len();

        let rf = if total_size <= MULTIPART_LIMIT {
            let data = fs::read(from).map_err(|e| {
                DriveError::Other(format!("cannot read {}: {e}", from.display()))
            })?;
            self.upload_multipart(name, parent_id.as_deref(), target_id.as_deref(), &data)?
        } else {
            self.upload_resumable(
                name,
                parent_id.as_deref(),
                target_id.as_deref(),
                from,
                total_size,
            )?
        };

        self.file_ids.insert(rel.to_string(), rf.id.clone());
        if let Some(pid) = parent_id {
            self.file_parents.insert(rf.id.clone(), pid.clone());
            self.listed_parents.insert(rel.to_string(), pid);
        }
        Ok(rf)
    }

    /// Moves file `id` (formerly at `rel`) into `trash/<day>/<rel's dir>` inside Grimoire Sync
    /// via Drive `PATCH addParents/removeParents` (never Google's trash).
    pub fn move_to_trash(&mut self, rel: &str, id: &str, day: &str) -> Result<(), DriveError> {
        if day.is_empty() || day.contains('/') {
            return Err(DriveError::Other(format!("invalid trash day: {day:?}")));
        }
        let (rel_dir, _) = split_rel(rel)?;
        let trash_dir = if rel_dir.is_empty() {
            format!("trash/{day}")
        } else {
            format!("trash/{day}/{rel_dir}")
        };
        let dst_parent = self.ensure_folder_path(&trash_dir)?;

        let old_parents = if let Some(p) = self.file_parents.get(id) {
            p.clone()
        } else {
            let url = format!("{DRIVE_API}/files/{}?fields=parents", url_encode(id));
            let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
            let parents = parse_parents_field(&resp.body);
            parents.join(",")
        };

        let mut url = format!(
            "{DRIVE_API}/files/{}?addParents={}",
            url_encode(id),
            url_encode(&dst_parent)
        );
        if !old_parents.is_empty() {
            url.push_str("&removeParents=");
            url.push_str(&url_encode(&old_parents));
        }
        url.push_str("&fields=id,parents");

        let headers = vec!["Content-Type: application/json; charset=UTF-8".to_string()];
        let _ = self.call_api("PATCH", &url, &headers, HttpBody::Bytes(b"{}"), None)?;

        if self.file_ids.get(rel).map(String::as_str) == Some(id) {
            self.file_ids.remove(rel);
            self.listed_parents.remove(rel);
        }
        self.file_parents.insert(id.to_string(), dst_parent);
        Ok(())
    }

    /// Reads a small file at `rel` into memory, returning `Ok(None)` if it does not exist.
    pub fn read_small(&mut self, rel: &str) -> Result<Option<Vec<u8>>, DriveError> {
        let id = match self.find_file_id(rel)? {
            Some(id) => id,
            None => return Ok(None),
        };
        let url = format!("{DRIVE_API}/files/{}?alt=media", url_encode(&id));
        let resp = self
            .call_api_raw("GET", &url, &[], HttpBody::None, None, API_TIMEOUT_S)
            .map_err(network_timeout)?;
        if resp.status == 404 {
            self.file_ids.remove(rel);
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(self.map_http_error(resp.status, &resp.body));
        }
        Ok(Some(resp.body))
    }

    /// Writes `data` to a small file at `rel`, creating parent folders on demand and updating in
    /// place if `rel` already exists.
    pub fn write_small(&mut self, rel: &str, data: &[u8]) -> Result<(), DriveError> {
        let (dir, name) = split_rel(rel)?;
        let existing_id = if let Some(id) = self.file_ids.get(rel).cloned() {
            Some(id)
        } else if !self.tree_listed {
            self.find_file_id(rel)?
        } else {
            None
        };
        let parent_id = if existing_id.is_none() {
            Some(self.ensure_folder_path(dir)?)
        } else {
            None
        };
        let rf = self
            .upload_multipart(name, parent_id.as_deref(), existing_id.as_deref(), data)
            .map_err(network_timeout)?;
        self.file_ids.insert(rel.to_string(), rf.id.clone());
        if let Some(pid) = parent_id {
            self.file_parents.insert(rf.id, pid.clone());
            self.listed_parents.insert(rel.to_string(), pid);
        }
        Ok(())
    }

    /// Permanently deletes the `trash/<YYYY-MM-DD>` folders that Drive created more than
    /// `keep_days` ago, by Drive's clock. Neither the folder's name (a device with a wrong date
    /// chose it) nor this device's clock counts; without both of Drive's times nothing goes.
    pub fn prune_trash(&mut self, keep_days: u32) -> Result<(), DriveError> {
        let Some(trash_id) = self.find_folder_path("trash")? else {
            return Ok(());
        };
        let q = format!(
            "'{}' in parents and mimeType='{}' and trashed=false",
            drive_q_escape(&trash_id),
            FOLDER_MIME
        );
        self.server_time = None;
        let folders = self.list_query(&q, "files(id,name,mimeType,createdTime),nextPageToken")?;
        let Some(now) = self.server_time else {
            return Ok(());
        };
        let keep_secs = i64::from(keep_days) * 86_400;
        for folder in folders {
            // Only the day folders this code makes.
            if parse_ymd(&folder.name).is_none() {
                continue;
            }
            let Some((created, _)) = parse_rfc3339(&folder.created_time) else {
                continue;
            };
            if now - created > keep_secs {
                let url = format!("{DRIVE_API}/files/{}", url_encode(&folder.id));
                let _ = self.call_api("DELETE", &url, &[], HttpBody::None, None)?;
                let prefix = format!("trash/{}", folder.name);
                let prefix_slash = format!("{prefix}/");
                self.folder_ids
                    .retain(|k, _| k != &prefix && !k.starts_with(&prefix_slash));
                self.file_ids
                    .retain(|k, _| !k.starts_with(&prefix_slash));
                self.listed_parents
                    .retain(|k, _| !k.starts_with(&prefix_slash));
            }
        }
        Ok(())
    }

    /// Fetches metadata (`id`, `md5`, `size`, `parents`, `trashed`) for a single Drive file id.
    pub fn stat_meta(&mut self, id: &str) -> Result<FileStat, DriveError> {
        let url = format!(
            "{DRIVE_API}/files/{}?fields={}",
            url_encode(id),
            url_encode("id,md5Checksum,size,parents,trashed")
        );
        let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
        let st = parse_file_stat(&resp.body)?;
        if let Some(p) = st.parents.first() {
            self.file_parents.insert(st.file.id.clone(), p.clone());
        }
        Ok(st)
    }

    /// Fetches metadata (`id`, `md5`, `size`) for a single Drive file id.
    pub fn stat(&mut self, id: &str) -> Result<RemoteFile, DriveError> {
        self.stat_meta(id).map(|s| s.file)
    }

    // ---- Internal auth & HTTP helpers ----

    fn set_root_cache(&mut self, id: &str) {
        if self.root_id.as_deref() != Some(id) {
            self.root_id = Some(id.to_string());
            self.tree_listed = false;
            self.folder_ids.clear();
            self.file_ids.clear();
            self.file_parents.clear();
            self.listed_parents.clear();
            self.duplicates.clear();
        }
        self.folder_ids.insert(String::new(), id.to_string());
    }

    fn require_root(&self) -> Result<String, DriveError> {
        self.root_id
            .clone()
            .ok_or_else(|| DriveError::Other("Drive root folder not set".into()))
    }

    fn scrub_and_cut(&self, text: &str) -> String {
        let mut s = scrub_secret(text.to_string(), &self.creds.client_secret);
        s = scrub_secret(s, &self.creds.refresh_token);
        if let Some(tok) = &self.access_token {
            s = scrub_secret(s, tok);
        }
        for tok in &self.seen_tokens {
            s = scrub_secret(s, tok);
        }
        let mut end = s.len().min(ERR_BODY_CUT);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_string()
    }

    fn map_http_error(&self, status: u16, body: &[u8]) -> DriveError {
        if status == 403 && is_quota_exceeded(body) {
            return DriveError::Quota;
        }
        let text = String::from_utf8_lossy(body);
        DriveError::Http(status, self.scrub_and_cut(&text))
    }

    fn ensure_token(&mut self) -> Result<String, DriveError> {
        if let (Some(tok), Some(refresh_at)) = (&self.access_token, self.token_refresh_at) {
            if Instant::now() < refresh_at {
                return Ok(tok.clone());
            }
        }
        self.refresh_token()
    }

    fn refresh_token(&mut self) -> Result<String, DriveError> {
        let form = format!(
            "client_id={}&client_secret={}&refresh_token={}&grant_type=refresh_token",
            url_encode(&self.creds.client_id),
            url_encode(&self.creds.client_secret),
            url_encode(&self.creds.refresh_token),
        );
        let req = HttpReq {
            method: "POST",
            url: TOKEN_URL.to_string(),
            bearer: None,
            headers: vec!["Content-Type: application/x-www-form-urlencoded".to_string()],
            body: HttpBody::Bytes(form.as_bytes()),
            out: None,
            timeout_s: API_TIMEOUT_S,
        };
        let resp = match self.http.call(&req) {
            Ok(r) => r,
            Err(NetError::NoNetwork | NetError::Timeout) => return Err(DriveError::NoNetwork),
            Err(NetError::Http(status, msg)) => HttpResp {
                status,
                body: msg.into_bytes(),
                headers: Vec::new(),
            },
            Err(NetError::Setup(msg)) => return Err(DriveError::Other(self.scrub_and_cut(&msg))),
        };
        if !(200..300).contains(&resp.status) {
            if (resp.status == 400 || resp.status == 401) && is_invalid_grant(&resp.body) {
                return Err(DriveError::NeedsSignIn);
            }
            return Err(self.map_http_error(resp.status, &resp.body));
        }

        let (toks, n) = parse_json(&resp.body)
            .ok_or_else(|| DriveError::Other("token response is not valid JSON".into()))?;
        let toks = &toks[..n as usize];
        let access_token = jstr(&resp.body, toks, 0, "access_token", 4096)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DriveError::Other("token response missing access_token".into()))?;
        let expires_in = ju64(&resp.body, toks, 0, "expires_in").unwrap_or(3600);

        if !self.seen_tokens.iter().any(|t| t == &access_token) {
            self.seen_tokens.push(access_token.clone());
        }
        self.access_token = Some(access_token.clone());
        self.token_refresh_at = Some(
            Instant::now() + Duration::from_secs(expires_in.saturating_sub(TOKEN_REFRESH_MARGIN_SECS)),
        );
        Ok(access_token)
    }

    fn call_api_raw(
        &mut self,
        method: &str,
        url: &str,
        headers: &[String],
        body: HttpBody<'_>,
        out: Option<&Path>,
        timeout_s: u32,
    ) -> Result<HttpResp, DriveError> {
        let mut token = self.ensure_token()?;
        let mut retried = false;
        loop {
            let req = HttpReq {
                method,
                url: url.to_string(),
                bearer: Some(&token),
                headers: headers.to_vec(),
                body,
                out,
                timeout_s,
            };
            let resp = match self.http.call(&req) {
                Ok(r) => r,
                Err(NetError::NoNetwork) => return Err(DriveError::NoNetwork),
                Err(NetError::Timeout) => return Err(DriveError::Timeout),
                Err(NetError::Http(status, msg)) => HttpResp {
                    status,
                    body: msg.into_bytes(),
                    headers: Vec::new(),
                },
                Err(NetError::Setup(msg)) => {
                    return Err(DriveError::Other(self.scrub_and_cut(&msg)));
                }
            };
            if resp.status == 401 {
                if !retried {
                    retried = true;
                    if let Some(p) = out {
                        let _ = fs::remove_file(p);
                    }
                    self.token_refresh_at = None;
                    token = self.refresh_token()?;
                    continue;
                }
                return Err(DriveError::NeedsSignIn);
            }
            if resp.status == 403 && is_quota_exceeded(&resp.body) {
                return Err(DriveError::Quota);
            }
            return Ok(resp);
        }
    }

    /// A call that moves no file (listing, metadata, folders): running out of time there is
    /// the network's trouble. Transfers use [`Self::call_api_with_timeout`].
    fn call_api(
        &mut self,
        method: &str,
        url: &str,
        headers: &[String],
        body: HttpBody<'_>,
        out: Option<&Path>,
    ) -> Result<HttpResp, DriveError> {
        self.call_api_with_timeout(method, url, headers, body, out, API_TIMEOUT_S)
            .map_err(network_timeout)
    }

    fn call_api_with_timeout(
        &mut self,
        method: &str,
        url: &str,
        headers: &[String],
        body: HttpBody<'_>,
        out: Option<&Path>,
        timeout_s: u32,
    ) -> Result<HttpResp, DriveError> {
        let resp = self.call_api_raw(method, url, headers, body, out, timeout_s)?;
        if !(200..300).contains(&resp.status) {
            return Err(self.map_http_error(resp.status, &resp.body));
        }
        Ok(resp)
    }

    // ---- Drive queries & folder management ----

    fn list_query(&mut self, q: &str, fields: &str) -> Result<Vec<DriveEntry>, DriveError> {
        let mut out = Vec::new();
        let mut page_token: Option<String> = None;
        loop {
            let mut url = format!(
                "{DRIVE_API}/files?q={}&fields={}&pageSize=1000",
                url_encode(q),
                url_encode(fields)
            );
            if let Some(pt) = &page_token {
                url.push_str("&pageToken=");
                url.push_str(&url_encode(pt));
            }
            let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
            if let Some(now) = find_header(&resp.headers, "date").and_then(parse_http_date) {
                self.server_time = Some(now);
            }
            let (entries, next_page) = parse_file_list(&resp.body)?;
            out.extend(entries);
            match next_page {
                Some(tok) if !tok.is_empty() => page_token = Some(tok),
                _ => break,
            }
        }
        Ok(out)
    }

    fn create_folder(&mut self, parent_id: &str, name: &str) -> Result<String, DriveError> {
        let meta = format!(
            "{{\"name\":{},\"mimeType\":{},\"parents\":[{}]}}",
            json_quote(name),
            json_quote(FOLDER_MIME),
            json_quote(parent_id)
        );
        let url = format!("{DRIVE_API}/files?fields=id");
        let headers = vec!["Content-Type: application/json; charset=UTF-8".to_string()];
        let resp = self.call_api("POST", &url, &headers, HttpBody::Bytes(meta.as_bytes()), None)?;
        let (toks, n) = parse_json(&resp.body)
            .ok_or_else(|| DriveError::Other("create folder response is not valid JSON".into()))?;
        jstr(&resp.body, &toks[..n as usize], 0, "id", 512)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DriveError::Other("create folder response missing id".into()))
    }

    fn ensure_folder_path(&mut self, dir: &str) -> Result<String, DriveError> {
        let root_id = self.require_root()?;
        if dir.is_empty() {
            return Ok(root_id);
        }
        if let Some(id) = self.folder_ids.get(dir) {
            return Ok(id.clone());
        }
        let mut cur_path = String::new();
        let mut parent_id = root_id;
        for seg in dir.split('/').filter(|s| !s.is_empty()) {
            let next_path = if cur_path.is_empty() {
                seg.to_string()
            } else {
                format!("{cur_path}/{seg}")
            };
            if let Some(cached) = self.folder_ids.get(&next_path) {
                parent_id = cached.clone();
                cur_path = next_path;
                continue;
            }
            let q = format!(
                "'{}' in parents and name='{}' and mimeType='{}' and trashed=false",
                drive_q_escape(&parent_id),
                drive_q_escape(seg),
                FOLDER_MIME
            );
            let found = self.list_query(&q, "files(id,name,mimeType,modifiedTime),nextPageToken")?;
            let id = if let Some(best) = pick_newest(&found) {
                best.id.clone()
            } else {
                self.create_folder(&parent_id, seg)?
            };
            self.folder_ids.insert(next_path.clone(), id.clone());
            parent_id = id;
            cur_path = next_path;
        }
        Ok(parent_id)
    }

    fn find_folder_path(&mut self, dir: &str) -> Result<Option<String>, DriveError> {
        let root_id = self.require_root()?;
        if dir.is_empty() {
            return Ok(Some(root_id));
        }
        if let Some(id) = self.folder_ids.get(dir) {
            return Ok(Some(id.clone()));
        }
        let mut cur_path = String::new();
        let mut parent_id = root_id;
        for seg in dir.split('/').filter(|s| !s.is_empty()) {
            let next_path = if cur_path.is_empty() {
                seg.to_string()
            } else {
                format!("{cur_path}/{seg}")
            };
            if let Some(cached) = self.folder_ids.get(&next_path) {
                parent_id = cached.clone();
                cur_path = next_path;
                continue;
            }
            let q = format!(
                "'{}' in parents and name='{}' and mimeType='{}' and trashed=false",
                drive_q_escape(&parent_id),
                drive_q_escape(seg),
                FOLDER_MIME
            );
            let found = self.list_query(&q, "files(id,name,mimeType,modifiedTime),nextPageToken")?;
            let Some(best) = pick_newest(&found) else {
                return Ok(None);
            };
            let id = best.id.clone();
            self.folder_ids.insert(next_path.clone(), id.clone());
            parent_id = id;
            cur_path = next_path;
        }
        Ok(Some(parent_id))
    }

    fn find_file_id(&mut self, rel: &str) -> Result<Option<String>, DriveError> {
        if let Some(id) = self.file_ids.get(rel) {
            return Ok(Some(id.clone()));
        }
        let (dir, name) = split_rel(rel)?;
        let Some(parent_id) = self.find_folder_path(dir)? else {
            return Ok(None);
        };
        let q = format!(
            "'{}' in parents and name='{}' and mimeType!='{}' and trashed=false",
            drive_q_escape(&parent_id),
            drive_q_escape(name),
            FOLDER_MIME
        );
        let found = self.list_query(&q, "files(id,name,mimeType,modifiedTime,parents),nextPageToken")?;
        let Some(best) = pick_newest(&found) else {
            return Ok(None);
        };
        let id = best.id.clone();
        self.file_ids.insert(rel.to_string(), id.clone());
        self.file_parents.insert(id.clone(), parent_id);
        Ok(Some(id))
    }

    // ---- Upload implementations ----

    fn upload_multipart(
        &mut self,
        name: &str,
        parent_id: Option<&str>,
        target_id: Option<&str>,
        data: &[u8],
    ) -> Result<RemoteFile, DriveError> {
        let (method, url, meta_json) = match target_id {
            Some(id) => (
                "PATCH",
                format!(
                    "{DRIVE_UPLOAD_API}/files/{}?uploadType=multipart&fields={}",
                    url_encode(id),
                    url_encode("id,md5Checksum,size,parents")
                ),
                format!("{{\"name\":{}}}", json_quote(name)),
            ),
            None => {
                let pid = parent_id
                    .ok_or_else(|| DriveError::Other("missing parent_id for create".into()))?;
                (
                    "POST",
                    format!(
                        "{DRIVE_UPLOAD_API}/files?uploadType=multipart&fields={}",
                        url_encode("id,md5Checksum,size,parents")
                    ),
                    format!(
                        "{{\"name\":{},\"parents\":[{}]}}",
                        json_quote(name),
                        json_quote(pid)
                    ),
                )
            }
        };

        let boundary = choose_boundary(data);
        let mut body = Vec::with_capacity(meta_json.len() + data.len() + 256);
        body.extend_from_slice(b"--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n");
        body.extend_from_slice(meta_json.as_bytes());
        body.extend_from_slice(b"\r\n--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"\r\nContent-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"--\r\n");

        let headers = vec![format!("Content-Type: multipart/related; boundary={boundary}")];
        let resp = self.call_api_with_timeout(
            method,
            &url,
            &headers,
            HttpBody::Bytes(&body),
            None,
            API_TIMEOUT_S,
        )?;
        let (rf, parents) = parse_remote_file(&resp.body)?;
        if let Some(p) = parents.into_iter().next() {
            self.file_parents.insert(rf.id.clone(), p);
        }
        Ok(rf)
    }

    fn upload_resumable(
        &mut self,
        name: &str,
        parent_id: Option<&str>,
        target_id: Option<&str>,
        from: &Path,
        total_size: u64,
    ) -> Result<RemoteFile, DriveError> {
        let (method, url, meta_json) = match target_id {
            Some(id) => (
                "PATCH",
                format!(
                    "{DRIVE_UPLOAD_API}/files/{}?uploadType=resumable&fields={}",
                    url_encode(id),
                    url_encode("id,md5Checksum,size,parents")
                ),
                format!("{{\"name\":{}}}", json_quote(name)),
            ),
            None => {
                let pid = parent_id
                    .ok_or_else(|| DriveError::Other("missing parent_id for create".into()))?;
                (
                    "POST",
                    format!(
                        "{DRIVE_UPLOAD_API}/files?uploadType=resumable&fields={}",
                        url_encode("id,md5Checksum,size,parents")
                    ),
                    format!(
                        "{{\"name\":{},\"parents\":[{}]}}",
                        json_quote(name),
                        json_quote(pid)
                    ),
                )
            }
        };

        let init_headers = vec![
            "Content-Type: application/json; charset=UTF-8".to_string(),
            "X-Upload-Content-Type: application/octet-stream".to_string(),
            format!("X-Upload-Content-Length: {total_size}"),
        ];
        let init_resp = self.call_api_with_timeout(
            method,
            &url,
            &init_headers,
            HttpBody::Bytes(meta_json.as_bytes()),
            None,
            API_TIMEOUT_S,
        )?;
        let session_uri = find_header(&init_resp.headers, "location")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DriveError::Other("resumable upload missing Location header".into()))?
            .to_string();

        let mut file = File::open(from)
            .map_err(|e| DriveError::Other(format!("cannot open {}: {e}", from.display())))?;
        let mut buf = vec![0u8; RESUMABLE_CHUNK];
        let mut offset: u64 = 0;
        let mut retries: u32 = 0;

        while offset < total_size {
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| DriveError::Other(format!("cannot seek {}: {e}", from.display())))?;
            let want = (total_size - offset).min(RESUMABLE_CHUNK as u64) as usize;
            let got = read_exact_or_eof(&mut file, &mut buf[..want])
                .map_err(|e| DriveError::Other(format!("cannot read {}: {e}", from.display())))?;
            if got == 0 {
                return Err(DriveError::Other(format!(
                    "unexpected EOF reading {} at offset {offset}",
                    from.display()
                )));
            }
            let end = offset + got as u64 - 1;
            let chunk_headers = vec![
                format!("Content-Range: bytes {offset}-{end}/{total_size}"),
                "Content-Type: application/octet-stream".to_string(),
            ];

            let call_res = self.call_api_raw(
                "PUT",
                &session_uri,
                &chunk_headers,
                HttpBody::Bytes(&buf[..got]),
                None,
                TRANSFER_TIMEOUT_S,
            );
            let transient_err = match call_res {
                Ok(resp) if resp.status == 200 || resp.status == 201 => {
                    let (rf, parents) = parse_remote_file(&resp.body)?;
                    if let Some(p) = parents.into_iter().next() {
                        self.file_parents.insert(rf.id.clone(), p);
                    }
                    return Ok(rf);
                }
                Ok(resp) if resp.status == 308 => {
                    let next = parse_range_next_offset(&resp.headers).unwrap_or(0);
                    if next > total_size {
                        return Err(DriveError::Other(format!(
                            "resumable upload Range exceeded total size ({next} > {total_size})"
                        )));
                    }
                    if next > offset {
                        offset = next;
                        retries = 0;
                    } else {
                        if retries >= MAX_RESUMABLE_RETRIES {
                            return Err(DriveError::Other(format!(
                                "resumable upload made no progress at offset {offset}"
                            )));
                        }
                        retries += 1;
                        offset = next;
                    }
                    continue;
                }
                Ok(resp) if (500..600).contains(&resp.status) => {
                    self.map_http_error(resp.status, &resp.body)
                }
                Ok(resp) => return Err(self.map_http_error(resp.status, &resp.body)),
                Err(e @ (DriveError::NoNetwork | DriveError::Timeout)) => e,
                Err(e) => return Err(e),
            };

            if retries >= MAX_RESUMABLE_RETRIES {
                return Err(transient_err);
            }
            retries += 1;

            // Query server for the committed byte range before retrying.
            let query_headers = vec![
                format!("Content-Range: bytes */{total_size}"),
                "Content-Length: 0".to_string(),
            ];
            let q_resp = self.call_api_raw(
                "PUT",
                &session_uri,
                &query_headers,
                HttpBody::Bytes(&[]),
                None,
                API_TIMEOUT_S,
            )?;
            if q_resp.status == 200 || q_resp.status == 201 {
                let (rf, parents) = parse_remote_file(&q_resp.body)?;
                if let Some(p) = parents.into_iter().next() {
                    self.file_parents.insert(rf.id.clone(), p);
                }
                return Ok(rf);
            }
            if q_resp.status == 308 {
                let next = parse_range_next_offset(&q_resp.headers).unwrap_or(0);
                if next > total_size {
                    return Err(DriveError::Other(format!(
                        "resumable upload status Range exceeded total size ({next} > {total_size})"
                    )));
                }
                if next > offset {
                    retries = 0;
                }
                offset = next;
                continue;
            }
            return Err(self.map_http_error(q_resp.status, &q_resp.body));
        }

        Err(DriveError::Other(
            "resumable upload loop exited without final response".into(),
        ))
    }
}

impl<'a> DriveWorker<'a> {
    fn scrub_and_cut(&self, text: &str) -> String {
        let mut s = scrub_secret(text.to_string(), &self.creds.client_secret);
        s = scrub_secret(s, &self.creds.refresh_token);
        s = scrub_secret(s, self.token);
        for tok in self.seen_tokens {
            s = scrub_secret(s, tok);
        }
        let mut end = s.len().min(ERR_BODY_CUT);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_string()
    }

    fn map_http_error(&self, status: u16, body: &[u8]) -> DriveError {
        if status == 403 && is_quota_exceeded(body) {
            return DriveError::Quota;
        }
        let text = String::from_utf8_lossy(body);
        DriveError::Http(status, self.scrub_and_cut(&text))
    }

    fn call_raw(
        &self,
        method: &str,
        url: &str,
        headers: &[String],
        body: HttpBody<'_>,
        out: Option<&Path>,
        timeout_s: u32,
    ) -> Result<HttpResp, WorkerDriveError> {
        let req = HttpReq {
            method,
            url: url.to_string(),
            bearer: Some(self.token),
            headers: headers.to_vec(),
            body,
            out,
            timeout_s,
        };
        let resp = match self.http.call(&req) {
            Ok(r) => r,
            Err(NetError::NoNetwork) => return Err(WorkerDriveError::Err(DriveError::NoNetwork)),
            Err(NetError::Timeout) => return Err(WorkerDriveError::Err(DriveError::Timeout)),
            Err(NetError::Http(status, msg)) => HttpResp {
                status,
                body: msg.into_bytes(),
                headers: Vec::new(),
            },
            Err(NetError::Setup(msg)) => {
                return Err(WorkerDriveError::Err(DriveError::Other(
                    self.scrub_and_cut(&msg),
                )));
            }
        };
        if resp.status == 401 {
            if let Some(p) = out {
                let _ = fs::remove_file(p);
            }
            return Err(WorkerDriveError::Unauthorized);
        }
        if resp.status == 403 && is_quota_exceeded(&resp.body) {
            return Err(WorkerDriveError::Err(DriveError::Quota));
        }
        Ok(resp)
    }

    fn call_api_with_timeout(
        &self,
        method: &str,
        url: &str,
        headers: &[String],
        body: HttpBody<'_>,
        out: Option<&Path>,
        timeout_s: u32,
    ) -> Result<HttpResp, WorkerDriveError> {
        let resp = self.call_raw(method, url, headers, body, out, timeout_s)?;
        if !(200..300).contains(&resp.status) {
            return Err(WorkerDriveError::Err(
                self.map_http_error(resp.status, &resp.body),
            ));
        }
        Ok(resp)
    }

    fn call_api(
        &self,
        method: &str,
        url: &str,
        headers: &[String],
        body: HttpBody<'_>,
        out: Option<&Path>,
    ) -> Result<HttpResp, WorkerDriveError> {
        self.call_api_with_timeout(method, url, headers, body, out, API_TIMEOUT_S)
            .map_err(|e| match e {
                WorkerDriveError::Unauthorized => WorkerDriveError::Unauthorized,
                WorkerDriveError::Err(de) => WorkerDriveError::Err(network_timeout(de)),
            })
    }

    fn list_query(
        &self,
        q: &str,
        fields: &str,
    ) -> Result<(Vec<DriveEntry>, Option<i64>), WorkerDriveError> {
        let mut out = Vec::new();
        let mut page_token: Option<String> = None;
        let mut srv_time: Option<i64> = None;
        loop {
            let mut url = format!(
                "{DRIVE_API}/files?q={}&fields={}&pageSize=1000",
                url_encode(q),
                url_encode(fields)
            );
            if let Some(pt) = &page_token {
                url.push_str("&pageToken=");
                url.push_str(&url_encode(pt));
            }
            let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
            if let Some(now) = find_header(&resp.headers, "date").and_then(parse_http_date) {
                srv_time = Some(now);
            }
            let (entries, next_page) = parse_file_list(&resp.body).map_err(WorkerDriveError::Err)?;
            out.extend(entries);
            match next_page {
                Some(tok) if !tok.is_empty() => page_token = Some(tok),
                _ => break,
            }
        }
        Ok((out, srv_time))
    }

    /// Downloads file `id` to the caller-provided unique temp path `tmp` and `fsync`s it.
    pub fn download_to_tmp(&self, id: &str, tmp: &Path) -> Result<(), WorkerDriveError> {
        let _ = fs::remove_file(tmp);
        let mut guard = DownloadTmpGuard::new(tmp.to_path_buf());
        let url = format!("{DRIVE_API}/files/{}?alt=media", url_encode(id));
        let resp = self.call_api_with_timeout(
            "GET",
            &url,
            &[],
            HttpBody::None,
            Some(tmp),
            TRANSFER_TIMEOUT_S,
        )?;
        if !resp.body.is_empty() || !tmp.exists() {
            let mut f = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(tmp)
                .map_err(|e| {
                    WorkerDriveError::Err(DriveError::Other(format!("cannot create tmp file: {e}")))
                })?;
            f.write_all(&resp.body).map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!("cannot write tmp file: {e}")))
            })?;
            f.sync_all().map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!("cannot fsync tmp file: {e}")))
            })?;
        } else {
            let f = File::open(tmp).map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!("cannot open tmp file: {e}")))
            })?;
            f.sync_all().map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!("cannot fsync tmp file: {e}")))
            })?;
        }
        guard.disarm();
        Ok(())
    }

    /// Fetches metadata (`id`, `md5`, `size`, `parents`, `trashed`) for `id`.
    pub fn stat_meta(&self, id: &str) -> Result<FileStat, WorkerDriveError> {
        let url = format!(
            "{DRIVE_API}/files/{}?fields={}",
            url_encode(id),
            url_encode("id,md5Checksum,size,parents,trashed")
        );
        let resp = self.call_api("GET", &url, &[], HttpBody::None, None)?;
        parse_file_stat(&resp.body).map_err(WorkerDriveError::Err)
    }

    /// Uploads `from` as `name` (updating `target_id` if `Some`, else creating under `parent_id`).
    pub fn upload_file(
        &self,
        name: &str,
        parent_id: Option<&str>,
        target_id: Option<&str>,
        from: &Path,
    ) -> Result<(RemoteFile, Vec<String>), WorkerDriveError> {
        let meta = fs::metadata(from).map_err(|e| {
            WorkerDriveError::Err(DriveError::Other(format!(
                "cannot stat {}: {e}",
                from.display()
            )))
        })?;
        let total_size = meta.len();
        if total_size <= MULTIPART_LIMIT {
            let data = fs::read(from).map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!(
                    "cannot read {}: {e}",
                    from.display()
                )))
            })?;
            self.upload_multipart(name, parent_id, target_id, &data)
        } else {
            self.upload_resumable(name, parent_id, target_id, from, total_size)
        }
    }

    fn upload_multipart(
        &self,
        name: &str,
        parent_id: Option<&str>,
        target_id: Option<&str>,
        data: &[u8],
    ) -> Result<(RemoteFile, Vec<String>), WorkerDriveError> {
        let (method, url, meta_json) = match target_id {
            Some(id) => (
                "PATCH",
                format!(
                    "{DRIVE_UPLOAD_API}/files/{}?uploadType=multipart&fields={}",
                    url_encode(id),
                    url_encode("id,md5Checksum,size,parents")
                ),
                format!("{{\"name\":{}}}", json_quote(name)),
            ),
            None => {
                let pid = parent_id.ok_or_else(|| {
                    WorkerDriveError::Err(DriveError::Other("missing parent_id for create".into()))
                })?;
                (
                    "POST",
                    format!(
                        "{DRIVE_UPLOAD_API}/files?uploadType=multipart&fields={}",
                        url_encode("id,md5Checksum,size,parents")
                    ),
                    format!(
                        "{{\"name\":{},\"parents\":[{}]}}",
                        json_quote(name),
                        json_quote(pid)
                    ),
                )
            }
        };

        let boundary = choose_boundary(data);
        let mut body = Vec::with_capacity(meta_json.len() + data.len() + 256);
        body.extend_from_slice(b"--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n");
        body.extend_from_slice(meta_json.as_bytes());
        body.extend_from_slice(b"\r\n--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"\r\nContent-Type: application/octet-stream\r\n\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n--");
        body.extend_from_slice(boundary.as_bytes());
        body.extend_from_slice(b"--\r\n");

        let headers = vec![format!("Content-Type: multipart/related; boundary={boundary}")];
        let resp = self.call_api_with_timeout(
            method,
            &url,
            &headers,
            HttpBody::Bytes(&body),
            None,
            API_TIMEOUT_S,
        )?;
        parse_remote_file(&resp.body).map_err(WorkerDriveError::Err)
    }

    fn upload_resumable(
        &self,
        name: &str,
        parent_id: Option<&str>,
        target_id: Option<&str>,
        from: &Path,
        total_size: u64,
    ) -> Result<(RemoteFile, Vec<String>), WorkerDriveError> {
        let (method, url, meta_json) = match target_id {
            Some(id) => (
                "PATCH",
                format!(
                    "{DRIVE_UPLOAD_API}/files/{}?uploadType=resumable&fields={}",
                    url_encode(id),
                    url_encode("id,md5Checksum,size,parents")
                ),
                format!("{{\"name\":{}}}", json_quote(name)),
            ),
            None => {
                let pid = parent_id.ok_or_else(|| {
                    WorkerDriveError::Err(DriveError::Other("missing parent_id for create".into()))
                })?;
                (
                    "POST",
                    format!(
                        "{DRIVE_UPLOAD_API}/files?uploadType=resumable&fields={}",
                        url_encode("id,md5Checksum,size,parents")
                    ),
                    format!(
                        "{{\"name\":{},\"parents\":[{}]}}",
                        json_quote(name),
                        json_quote(pid)
                    ),
                )
            }
        };

        let init_headers = vec![
            "Content-Type: application/json; charset=UTF-8".to_string(),
            "X-Upload-Content-Type: application/octet-stream".to_string(),
            format!("X-Upload-Content-Length: {total_size}"),
        ];
        let init_resp = self.call_api_with_timeout(
            method,
            &url,
            &init_headers,
            HttpBody::Bytes(meta_json.as_bytes()),
            None,
            API_TIMEOUT_S,
        )?;
        let session_uri = find_header(&init_resp.headers, "location")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                WorkerDriveError::Err(DriveError::Other(
                    "resumable upload missing Location header".into(),
                ))
            })?
            .to_string();

        let mut file = File::open(from).map_err(|e| {
            WorkerDriveError::Err(DriveError::Other(format!(
                "cannot open {}: {e}",
                from.display()
            )))
        })?;
        let mut buf = vec![0u8; RESUMABLE_CHUNK];
        let mut offset: u64 = 0;
        let mut retries: u32 = 0;

        while offset < total_size {
            file.seek(SeekFrom::Start(offset)).map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!(
                    "cannot seek {}: {e}",
                    from.display()
                )))
            })?;
            let want = (total_size - offset).min(RESUMABLE_CHUNK as u64) as usize;
            let got = read_exact_or_eof(&mut file, &mut buf[..want]).map_err(|e| {
                WorkerDriveError::Err(DriveError::Other(format!(
                    "cannot read {}: {e}",
                    from.display()
                )))
            })?;
            if got == 0 {
                return Err(WorkerDriveError::Err(DriveError::Other(format!(
                    "unexpected EOF reading {} at offset {offset}",
                    from.display()
                ))));
            }
            let end = offset + got as u64 - 1;
            let chunk_headers = vec![
                format!("Content-Range: bytes {offset}-{end}/{total_size}"),
                "Content-Type: application/octet-stream".to_string(),
            ];

            let call_res = self.call_raw(
                "PUT",
                &session_uri,
                &chunk_headers,
                HttpBody::Bytes(&buf[..got]),
                None,
                TRANSFER_TIMEOUT_S,
            );
            let transient_err = match call_res {
                Ok(resp) if resp.status == 200 || resp.status == 201 => {
                    return parse_remote_file(&resp.body).map_err(WorkerDriveError::Err);
                }
                Ok(resp) if resp.status == 308 => {
                    let next = parse_range_next_offset(&resp.headers).unwrap_or(0);
                    if next > total_size {
                        return Err(WorkerDriveError::Err(DriveError::Other(format!(
                            "resumable upload Range exceeded total size ({next} > {total_size})"
                        ))));
                    }
                    if next > offset {
                        offset = next;
                        retries = 0;
                    } else {
                        if retries >= MAX_RESUMABLE_RETRIES {
                            return Err(WorkerDriveError::Err(DriveError::Other(format!(
                                "resumable upload made no progress at offset {offset}"
                            ))));
                        }
                        retries += 1;
                        offset = next;
                    }
                    continue;
                }
                Ok(resp) if (500..600).contains(&resp.status) => {
                    self.map_http_error(resp.status, &resp.body)
                }
                Ok(resp) => {
                    return Err(WorkerDriveError::Err(
                        self.map_http_error(resp.status, &resp.body),
                    ));
                }
                Err(WorkerDriveError::Err(e @ (DriveError::NoNetwork | DriveError::Timeout))) => e,
                Err(e) => return Err(e),
            };

            if retries >= MAX_RESUMABLE_RETRIES {
                return Err(WorkerDriveError::Err(transient_err));
            }
            retries += 1;

            let query_headers = vec![
                format!("Content-Range: bytes */{total_size}"),
                "Content-Length: 0".to_string(),
            ];
            let q_resp = self.call_raw(
                "PUT",
                &session_uri,
                &query_headers,
                HttpBody::Bytes(&[]),
                None,
                API_TIMEOUT_S,
            )?;
            if q_resp.status == 200 || q_resp.status == 201 {
                return parse_remote_file(&q_resp.body).map_err(WorkerDriveError::Err);
            }
            if q_resp.status == 308 {
                let next = parse_range_next_offset(&q_resp.headers).unwrap_or(0);
                if next > total_size {
                    return Err(WorkerDriveError::Err(DriveError::Other(format!(
                        "resumable upload status Range exceeded total size ({next} > {total_size})"
                    ))));
                }
                if next > offset {
                    retries = 0;
                }
                offset = next;
                continue;
            }
            return Err(WorkerDriveError::Err(
                self.map_http_error(q_resp.status, &q_resp.body),
            ));
        }

        Err(WorkerDriveError::Err(DriveError::Other(
            "resumable upload loop exited without final response".into(),
        )))
    }
}

// ---- Pure helpers ----

fn network_timeout(e: DriveError) -> DriveError {
    match e {
        DriveError::Timeout => DriveError::NoNetwork,
        other => other,
    }
}

fn split_rel(rel: &str) -> Result<(&str, &str), DriveError> {
    if rel.is_empty() || rel.starts_with('/') || rel.ends_with('/') {
        return Err(DriveError::Other(format!("invalid relative path: {rel:?}")));
    }
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(DriveError::Other(format!("invalid relative path: {rel:?}")));
        }
    }
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (d, n),
        None => ("", rel),
    };
    Ok((dir, name))
}

fn drive_q_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            _ => out.push(ch),
        }
    }
    out
}

fn url_encode(s: &str) -> String {
    url_encode_with_hex(s, b"0123456789ABCDEF")
}

fn url_encode_lower(s: &str) -> String {
    url_encode_with_hex(s, b"0123456789abcdef")
}

fn url_encode_with_hex(s: &str, hex: &[u8; 16]) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex[(b >> 4) as usize] as char);
            out.push(hex[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn scrub_secret(mut text: String, secret: &str) -> String {
    if secret.is_empty() {
        return text;
    }
    let encoded_upper = url_encode(secret);
    if encoded_upper != secret {
        text = scrub(&text, &encoded_upper);
        let encoded_lower = url_encode_lower(secret);
        if encoded_lower != encoded_upper {
            text = scrub(&text, &encoded_lower);
        }
    }
    scrub(&text, secret)
}

fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if c < '\u{20}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn choose_boundary(data: &[u8]) -> String {
    let mut candidate = "grimoire_drive_7f3a9c2e".to_string();
    let mut n = 0u32;
    while data
        .windows(candidate.len())
        .any(|w| w == candidate.as_bytes())
    {
        n += 1;
        candidate = format!("grimoire_drive_7f3a9c2e_{n}");
    }
    candidate
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn parse_range_next_offset(headers: &[(String, String)]) -> Option<u64> {
    let val = find_header(headers, "range")?;
    let rest = val.trim().strip_prefix("bytes=")?;
    let (_, end_str) = rest.split_once('-')?;
    let end: u64 = end_str.trim().parse().ok()?;
    end.checked_add(1)
}

fn read_exact_or_eof(r: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match r.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

fn is_invalid_grant(body: &[u8]) -> bool {
    if let Some((toks, n)) = parse_json(body) {
        if jstr(body, &toks[..n as usize], 0, "error", 128).as_deref() == Some("invalid_grant") {
            return true;
        }
    }
    String::from_utf8_lossy(body).contains("invalid_grant")
}

fn is_quota_exceeded(body: &[u8]) -> bool {
    String::from_utf8_lossy(body).contains("storageQuotaExceeded")
}

fn pick_oldest(entries: &[DriveEntry]) -> Option<&DriveEntry> {
    entries.iter().min_by(|a, b| {
        cmp_rfc3339(&a.created_time, &b.created_time).then_with(|| a.id.cmp(&b.id))
    })
}

fn pick_newest(entries: &[DriveEntry]) -> Option<&DriveEntry> {
    entries.iter().max_by(|a, b| {
        cmp_rfc3339(&a.modified_time, &b.modified_time).then_with(|| a.id.cmp(&b.id))
    })
}

/// Compares two RFC 3339 timestamps chronologically (handling optional fractional seconds and
/// timezone offsets), falling back to lexicographic order if either input is malformed.
fn cmp_rfc3339(a: &str, b: &str) -> Ordering {
    match (parse_rfc3339(a), parse_rfc3339(b)) {
        (Some(pa), Some(pb)) => pa.cmp(&pb),
        _ => a.cmp(b),
    }
}

fn parse_rfc3339(s: &str) -> Option<(i64, u32)> {
    let b = s.as_bytes();
    if b.len() < 20 || (b[10] != b'T' && b[10] != b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let days = parse_ymd(&s[0..10])?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    if !(0..24).contains(&hh) || !(0..60).contains(&mm) || !(0..=60).contains(&ss) {
        return None;
    }
    let mut pos = 19usize;
    let mut nanos: u32 = 0;
    if pos < b.len() && b[pos] == b'.' {
        pos += 1;
        let start = pos;
        let mut scale = 100_000_000u32;
        while pos < b.len() && b[pos].is_ascii_digit() {
            if scale > 0 {
                nanos += ((b[pos] - b'0') as u32) * scale;
                scale /= 10;
            }
            pos += 1;
        }
        if pos == start {
            return None;
        }
    }
    let tz_offset_secs: i64 = if pos + 1 == b.len() && (b[pos] == b'Z' || b[pos] == b'z') {
        0
    } else if pos + 6 == b.len() && (b[pos] == b'+' || b[pos] == b'-') && b[pos + 3] == b':' {
        let sign = if b[pos] == b'+' { 1i64 } else { -1i64 };
        let th: i64 = s[pos + 1..pos + 3].parse().ok()?;
        let tm: i64 = s[pos + 4..pos + 6].parse().ok()?;
        if !(0..24).contains(&th) || !(0..60).contains(&tm) {
            return None;
        }
        sign * (th * 3600 + tm * 60)
    } else {
        return None;
    };
    let secs = days * 86_400 + hh * 3600 + mm * 60 + ss - tz_offset_secs;
    Some((secs, nanos))
}

/// Parses the `Date` header's form (`Sun, 06 Nov 1994 08:49:37 GMT`) into unix seconds.
fn parse_http_date(s: &str) -> Option<i64> {
    let mut parts = s.split_ascii_whitespace();
    let (_weekday, day, month, year, clock, zone) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    if zone != "GMT" {
        return None;
    }
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|&m| m == month)?
        + 1;
    let day: u32 = day.parse().ok()?;
    parse_rfc3339(&format!("{year}-{month:02}-{day:02}T{clock}Z")).map(|(secs, _)| secs)
}

/// Parses `YYYY-MM-DD` strictly and returns days since 1970-01-01 (Howard Hinnant's algorithm).
fn parse_ymd(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if !b[0..4].iter().all(u8::is_ascii_digit)
        || !b[5..7].iter().all(u8::is_ascii_digit)
        || !b[8..10].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day < 1 || day > max_day {
        return None;
    }
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + (doe as i64) - 719_468)
}

// ---- JSON parsing over `json_min` ----

fn parse_json(text: &[u8]) -> Option<(Vec<JsonTok>, i32)> {
    if text.is_empty() || text.len() > (i32::MAX / 2) as usize {
        return None;
    }
    let max_cap = (text.len() + 16).clamp(128, 6_000_000);
    let mut cap = (text.len() / 2 + 128).clamp(128, max_cap);
    loop {
        let mut toks = vec![JsonTok::default(); cap];
        let n = json_parse(text, &mut toks);
        if n >= 0 {
            return Some((toks, n));
        }
        if cap >= max_cap {
            return None;
        }
        cap = max_cap;
    }
}

fn jstr(text: &[u8], toks: &[JsonTok], obj: i32, key: &str, cap: usize) -> Option<String> {
    let idx = json_get(text, toks, obj, key);
    if idx < 0 {
        return None;
    }
    let mut out = Vec::new();
    if !json_string(text, &toks[idx as usize], &mut out, cap) {
        return None;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn ju64(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<u64> {
    let idx = json_get(text, toks, obj, key);
    if idx < 0 {
        return None;
    }
    let t = &toks[idx as usize];
    match t.type_ {
        JsonType::Number => std::str::from_utf8(&text[t.start as usize..t.end as usize])
            .ok()?
            .parse()
            .ok(),
        JsonType::String => {
            let mut out = Vec::new();
            if !json_string(text, t, &mut out, 64) {
                return None;
            }
            std::str::from_utf8(&out).ok()?.parse().ok()
        }
        _ => None,
    }
}

fn jstr_array(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Vec<String> {
    let idx = json_get(text, toks, obj, key);
    if idx < 0 || toks[idx as usize].type_ != JsonType::Array {
        return Vec::new();
    }
    let len = toks[idx as usize].size;
    let mut out = Vec::new();
    for i in 0..len {
        let item = json_item(toks, idx, i);
        if item >= 0 {
            let mut buf = Vec::new();
            if json_string(text, &toks[item as usize], &mut buf, 1024) {
                out.push(String::from_utf8_lossy(&buf).into_owned());
            }
        }
    }
    out
}

fn parse_file_list(body: &[u8]) -> Result<(Vec<DriveEntry>, Option<String>), DriveError> {
    let (toks, n) = parse_json(body)
        .ok_or_else(|| DriveError::Other("Drive list response is not valid JSON".into()))?;
    let toks = &toks[..n as usize];
    let files_idx = json_get(body, toks, 0, "files");
    if files_idx < 0 || toks[files_idx as usize].type_ != JsonType::Array {
        return Err(DriveError::Other(
            "Drive list response missing files array".into(),
        ));
    }
    let next_page = jstr(body, toks, 0, "nextPageToken", 4096);
    let count = toks[files_idx as usize].size;
    let mut out = Vec::with_capacity(count.max(0) as usize);
    let mut cur = files_idx + 1;
    for _ in 0..count {
        if cur < 0 || (cur as usize) >= toks.len() {
            break;
        }
        let item = cur;
        cur = toks[cur as usize].next;
        if toks[item as usize].type_ != JsonType::Object {
            continue;
        }
        let id = jstr(body, toks, item, "id", 512).unwrap_or_default();
        let name = jstr(body, toks, item, "name", 4096).unwrap_or_default();
        let mime_type = jstr(body, toks, item, "mimeType", 256).unwrap_or_default();
        let md5 = jstr(body, toks, item, "md5Checksum", 128).unwrap_or_default();
        let size = ju64(body, toks, item, "size").unwrap_or(0);
        let modified_time = jstr(body, toks, item, "modifiedTime", 128).unwrap_or_default();
        let created_time = jstr(body, toks, item, "createdTime", 128).unwrap_or_default();
        let parents = jstr_array(body, toks, item, "parents");
        out.push(DriveEntry {
            id,
            name,
            mime_type,
            md5,
            size,
            modified_time,
            created_time,
            parents,
        });
    }
    Ok((out, next_page))
}

fn jbool(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<bool> {
    let idx = json_get(text, toks, obj, key);
    if idx < 0 {
        return None;
    }
    match toks[idx as usize].type_ {
        JsonType::True => Some(true),
        JsonType::False => Some(false),
        _ => None,
    }
}

fn parse_file_stat(body: &[u8]) -> Result<FileStat, DriveError> {
    let (toks, n) = parse_json(body)
        .ok_or_else(|| DriveError::Other("Drive file response is not valid JSON".into()))?;
    let toks = &toks[..n as usize];
    let id = jstr(body, toks, 0, "id", 512)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DriveError::Other("Drive file response missing id".into()))?;
    let md5 = jstr(body, toks, 0, "md5Checksum", 128).unwrap_or_default();
    let size = ju64(body, toks, 0, "size").unwrap_or(0);
    let parents = jstr_array(body, toks, 0, "parents");
    let trashed = jbool(body, toks, 0, "trashed").unwrap_or(false);
    Ok(FileStat {
        file: RemoteFile { id, md5, size },
        parents,
        trashed,
    })
}

fn parse_remote_file(body: &[u8]) -> Result<(RemoteFile, Vec<String>), DriveError> {
    let st = parse_file_stat(body)?;
    Ok((st.file, st.parents))
}

fn parse_parents_field(body: &[u8]) -> Vec<String> {
    let Some((toks, n)) = parse_json(body) else {
        return Vec::new();
    };
    jstr_array(body, &toks[..n as usize], 0, "parents")
}

type ChangesPage = (Vec<DriveChange>, Option<String>, Option<String>);

fn parse_changes_page(body: &[u8]) -> Result<ChangesPage, DriveError> {
    let (toks, n) = parse_json(body)
        .ok_or_else(|| DriveError::Other("Drive changes response is not valid JSON".into()))?;
    let toks = &toks[..n as usize];
    let next_page = jstr(body, toks, 0, "nextPageToken", 4096);
    let new_start = jstr(body, toks, 0, "newStartPageToken", 4096);
    let changes_idx = json_get(body, toks, 0, "changes");
    let mut out = Vec::new();
    if changes_idx >= 0 && toks[changes_idx as usize].type_ == JsonType::Array {
        let count = toks[changes_idx as usize].size;
        out.reserve(count.max(0) as usize);
        let mut cur = changes_idx + 1;
        for _ in 0..count {
            if cur < 0 || (cur as usize) >= toks.len() {
                break;
            }
            let item = cur;
            cur = toks[cur as usize].next;
            if toks[item as usize].type_ != JsonType::Object {
                continue;
            }
            let file_id = jstr(body, toks, item, "fileId", 512).unwrap_or_default();
            let removed = jbool(body, toks, item, "removed").unwrap_or(false);
            let file_idx = json_get(body, toks, item, "file");
            let file = if file_idx >= 0 && toks[file_idx as usize].type_ == JsonType::Object {
                Some(DriveChangeFile {
                    id: jstr(body, toks, file_idx, "id", 512).unwrap_or_default(),
                    name: jstr(body, toks, file_idx, "name", 4096).unwrap_or_default(),
                    mime_type: jstr(body, toks, file_idx, "mimeType", 256).unwrap_or_default(),
                    md5: jstr(body, toks, file_idx, "md5Checksum", 128).unwrap_or_default(),
                    size: ju64(body, toks, file_idx, "size").unwrap_or(0),
                    modified_time: jstr(body, toks, file_idx, "modifiedTime", 128)
                        .unwrap_or_default(),
                    parents: jstr_array(body, toks, file_idx, "parents"),
                    trashed: jbool(body, toks, file_idx, "trashed").unwrap_or(false),
                })
            } else {
                None
            };
            out.push(DriveChange {
                file_id,
                removed,
                file,
            });
        }
    }
    Ok((out, next_page, new_start))
}

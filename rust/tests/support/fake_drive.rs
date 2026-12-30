#![allow(dead_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::sync::Mutex;

use grimoire::gsync_http::{Http, HttpBody, HttpReq, HttpResp};
use grimoire::json_min::{json_get, json_item, json_parse, json_string, JsonTok, JsonType};
use grimoire::md5::md5_of;
use grimoire::net_curl::NetError;

const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const DEFAULT_ROOT_NAME: &str = "Grimoire Sync";
/// Google accepts the alias `root` in requests but answers with the folder's real id.
const MY_DRIVE_ID: &str = "0AFakeMyDriveRootId";

#[derive(Debug, Clone)]
pub struct RecordedReq {
    pub method: String,
    pub url: String,
    pub bearer: Option<String>,
    pub headers: Vec<String>,
    pub body_len: usize,
    pub timeout_s: u32,
}

#[derive(Debug, Clone)]
enum InjectedFailure {
    Status { status: u16, body: Vec<u8> },
    Net(NetError),
    PartialOut { partial: Vec<u8>, err: NetError },
}

#[derive(Debug, Clone)]
enum ResumableHook {
    PartialCommit(usize),
    NoRange,
}

#[derive(Debug, Clone)]
struct Node {
    id: String,
    name: String,
    mime_type: String,
    parents: Vec<String>,
    data: Vec<u8>,
    md5: String,
    modified_time: String,
    created_time: String,
    trashed: bool,
}

#[derive(Debug, Clone)]
struct UploadSession {
    target_id: Option<String>,
    name: String,
    parents: Vec<String>,
    total_len: Option<usize>,
    buf: Vec<u8>,
    completed_id: Option<String>,
}

#[derive(Debug, Clone)]
struct ChangeRecord {
    file_id: String,
    removed: bool,
}

struct State {
    root_name: String,
    next_id: u64,
    clock_secs: i64,
    next_token: u64,
    token_ttl: u64,
    active_tokens: BTreeSet<String>,
    last_token: Option<String>,
    token_error: Option<(u16, Vec<u8>)>,
    page_size: usize,
    nodes: BTreeMap<String, Node>,
    sessions: BTreeMap<String, UploadSession>,
    calls: Vec<String>,
    recorded: Vec<RecordedReq>,
    failures: BTreeMap<usize, InjectedFailure>,
    after_commit_failures: BTreeMap<usize, u16>,
    resumable_hooks: BTreeMap<usize, ResumableHook>,
    race_after_upload: BTreeMap<String, VecDeque<Vec<u8>>>,
    mutate_after_list: BTreeMap<String, VecDeque<Vec<u8>>>,
    mutate_after_download: BTreeMap<String, VecDeque<Option<Vec<u8>>>>,
    mutate_after_download_id: BTreeMap<String, VecDeque<Option<Vec<u8>>>>,
    trash_after_list: BTreeMap<String, VecDeque<TrashAfterList>>,
    trash_after_upload: BTreeMap<String, VecDeque<TrashAfterList>>,
    fail_after_upload: BTreeMap<String, VecDeque<u16>>,
    fail_next_call: Option<u16>,
    empty_root_searches: usize,
    /// The server's clock as list responses' `Date` header, when a test sets it.
    server_time: Option<i64>,
    no_date: bool,
    change_log: Vec<ChangeRecord>,
    change_token_base: usize,
    changes_token_expired_before: usize,
    max_concurrency: usize,
}

enum TrashAfterList {
    MoveToDriveTrash(String),
    GoogleTrash,
}

impl State {
    fn new() -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            "root".to_string(),
            Node {
                id: "root".to_string(),
                name: "My Drive".to_string(),
                mime_type: FOLDER_MIME.to_string(),
                parents: Vec::new(),
                data: Vec::new(),
                md5: String::new(),
                created_time: "2026-01-01T00:00:00Z".to_string(),
                modified_time: "2026-01-01T00:00:00Z".to_string(),
                trashed: false,
            },
        );
        Self {
            root_name: DEFAULT_ROOT_NAME.to_string(),
            next_id: 1,
            clock_secs: parse_rfc3339("2026-12-26T00:00:00Z").map(|(s, _)| s).unwrap_or(1_798_243_200),
            next_token: 1,
            token_ttl: 3600,
            active_tokens: BTreeSet::new(),
            last_token: None,
            token_error: None,
            page_size: 1000,
            nodes,
            sessions: BTreeMap::new(),
            calls: Vec::new(),
            recorded: Vec::new(),
            failures: BTreeMap::new(),
            after_commit_failures: BTreeMap::new(),
            resumable_hooks: BTreeMap::new(),
            race_after_upload: BTreeMap::new(),
            mutate_after_list: BTreeMap::new(),
            mutate_after_download: BTreeMap::new(),
            mutate_after_download_id: BTreeMap::new(),
            trash_after_list: BTreeMap::new(),
            trash_after_upload: BTreeMap::new(),
            fail_after_upload: BTreeMap::new(),
            fail_next_call: None,
            empty_root_searches: 0,
            server_time: None,
            no_date: false,
            change_log: Vec::new(),
            change_token_base: 1,
            changes_token_expired_before: 0,
            max_concurrency: 1,
        }
    }

    fn record_change(&mut self, file_id: &str, removed: bool) {
        self.change_log.push(ChangeRecord {
            file_id: file_id.to_string(),
            removed,
        });
    }

    fn alloc_id(&mut self) -> String {
        let id = format!("id_{}", self.next_id);
        self.next_id += 1;
        id
    }

    fn observe_mtime(&mut self, mtime: &str) {
        if let Some((secs, _nanos)) = parse_rfc3339(mtime) {
            if secs > self.clock_secs {
                self.clock_secs = secs;
            }
        }
    }

    fn next_mtime(&mut self) -> String {
        self.clock_secs += 1;
        format_rfc3339_utc(self.clock_secs)
    }

    fn ensure_folder(&mut self, parent_id: &str, name: &str) -> String {
        if let Some(id) = self
            .nodes
            .values()
            .find(|n| {
                !n.trashed
                    && n.mime_type == FOLDER_MIME
                    && n.name == name
                    && n.parents.iter().any(|p| p == parent_id)
            })
            .map(|n| n.id.clone())
        {
            return id;
        }
        let id = self.alloc_id();
        let mtime = self.next_mtime();
        self.nodes.insert(
            id.clone(),
            Node {
                id: id.clone(),
                name: name.to_string(),
                mime_type: FOLDER_MIME.to_string(),
                parents: vec![parent_id.to_string()],
                data: Vec::new(),
                md5: String::new(),
                created_time: mtime.clone(),
                modified_time: mtime,
                trashed: false,
            },
        );
        self.record_change(&id, false);
        id
    }

    fn ensure_sync_root(&mut self) -> String {
        let root_name = self.root_name.clone();
        self.ensure_folder("root", &root_name)
    }

    fn find_folder_path(&self, dir: &str) -> Option<String> {
        let sync_root = self
            .nodes
            .values()
            .find(|n| {
                !n.trashed
                    && n.mime_type == FOLDER_MIME
                    && n.name == self.root_name
                    && n.parents.iter().any(|p| p == "root")
            })?
            .id
            .clone();
        let mut cur = sync_root;
        for seg in dir.split('/').filter(|s| !s.is_empty()) {
            let next = self.nodes.values().find(|n| {
                !n.trashed
                    && n.mime_type == FOLDER_MIME
                    && n.name == seg
                    && n.parents.iter().any(|p| p == &cur)
            })?;
            cur = next.id.clone();
        }
        Some(cur)
    }

    fn ensure_folder_path(&mut self, dir: &str) -> String {
        let mut cur = self.ensure_sync_root();
        for seg in dir.split('/').filter(|s| !s.is_empty()) {
            cur = self.ensure_folder(&cur, seg);
        }
        cur
    }

    fn rel_path_of(&self, id: &str) -> Option<String> {
        let sync_root = self
            .nodes
            .values()
            .find(|n| {
                !n.trashed
                    && n.mime_type == FOLDER_MIME
                    && n.name == self.root_name
                    && n.parents.iter().any(|p| p == "root")
            })?
            .id
            .clone();
        let mut segs = Vec::new();
        let mut cur = id;
        for _ in 0..64 {
            let node = self.nodes.get(cur)?;
            segs.push(node.name.clone());
            let parent = node.parents.first()?;
            if parent == &sync_root {
                segs.reverse();
                return Some(segs.join("/"));
            }
            cur = parent.as_str();
        }
        None
    }

    fn delete_recursive(&mut self, id: &str) {
        let children: Vec<String> = self
            .nodes
            .values()
            .filter(|n| n.parents.iter().any(|p| p == id))
            .map(|n| n.id.clone())
            .collect();
        self.nodes.remove(id);
        self.record_change(id, true);
        for c in children {
            self.delete_recursive(&c);
        }
    }
}

pub struct FakeDrive {
    state: Mutex<State>,
}

impl FakeDrive {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State::new()),
        }
    }

    pub fn root_folder_id(&self) -> String {
        self.state.lock().unwrap().ensure_sync_root()
    }

    /// Sets the clock the server reports.
    pub fn set_server_time(&self, rfc3339: &str) {
        let (secs, _) = parse_rfc3339(rfc3339).expect("time");
        self.state.lock().unwrap().server_time = Some(secs);
    }

    /// Responses carry no `Date` header from now on.
    pub fn omit_date_header(&self) {
        self.state.lock().unwrap().no_date = true;
    }

    /// Sets the `createdTime` of the folder at `rel`.
    pub fn set_created_time(&self, rel: &str, rfc3339: &str) {
        let mut s = self.state.lock().unwrap();
        let id = s.find_folder_path(rel).expect("folder");
        s.nodes.get_mut(&id).expect("node").created_time = rfc3339.to_string();
    }

    /// The next search of My Drive's root comes back empty (a lagging search index).
    pub fn empty_next_root_search(&self) {
        self.state.lock().unwrap().empty_root_searches += 1;
    }

    /// Puts `id` in Google's trash.
    pub fn google_trash(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        s.nodes.get_mut(id).expect("node").trashed = true;
        s.record_change(id, false);
    }

    pub fn rename(&self, id: &str, name: &str) {
        let mut s = self.state.lock().unwrap();
        s.nodes.get_mut(id).expect("node").name = name.to_string();
        s.record_change(id, false);
    }

    /// Moves `id` out of My Drive's root into a new folder there.
    pub fn move_into_folder(&self, id: &str, folder: &str) {
        let mut s = self.state.lock().unwrap();
        let parent = s.ensure_folder("root", folder);
        s.nodes.get_mut(id).expect("node").parents = vec![parent];
        s.record_change(id, false);
    }

    /// Creates or updates a file directly under My Drive (outside `Grimoire Sync`).
    pub fn put_unrelated_file(&self, name: &str, bytes: &[u8]) -> String {
        let mut s = self.state.lock().unwrap();
        let mtime = s.next_mtime();
        if let Some(existing_id) = s
            .nodes
            .values()
            .find(|n| {
                !n.trashed
                    && n.mime_type != FOLDER_MIME
                    && n.name == name
                    && n.parents.iter().any(|p| p == "root")
            })
            .map(|n| n.id.clone())
        {
            let node = s.nodes.get_mut(&existing_id).unwrap();
            node.data = bytes.to_vec();
            node.md5 = md5_of(bytes);
            node.modified_time = mtime;
            s.record_change(&existing_id, false);
            return existing_id;
        }
        let id = s.alloc_id();
        s.nodes.insert(
            id.clone(),
            Node {
                id: id.clone(),
                name: name.to_string(),
                mime_type: "application/octet-stream".to_string(),
                parents: vec!["root".to_string()],
                data: bytes.to_vec(),
                md5: md5_of(bytes),
                created_time: mtime.clone(),
                modified_time: mtime,
                trashed: false,
            },
        );
        s.record_change(&id, false);
        id
    }

    /// Marks all currently issued `changes` tokens as expired (future calls return HTTP 410).
    /// Fresh tokens returned by subsequent `getStartPageToken` calls remain valid.
    pub fn expire_changes_tokens(&self) {
        let mut s = self.state.lock().unwrap();
        s.change_token_base += 1;
        s.changes_token_expired_before = s.change_token_base + s.change_log.len();
    }

    /// Sets the value returned by `Http::max_concurrency`.
    pub fn set_max_concurrency(&self, n: usize) {
        self.state.lock().unwrap().max_concurrency = n.max(1);
    }

    /// Non-trashed folders called `name`, wherever they are.
    pub fn folders_named(&self, name: &str) -> Vec<String> {
        let s = self.state.lock().unwrap();
        s.nodes
            .values()
            .filter(|n| !n.trashed && n.mime_type == FOLDER_MIME && n.name == name)
            .map(|n| n.id.clone())
            .collect()
    }

    /// Creates a second `Grimoire Sync` folder beside the first (Drive allows equal names).
    pub fn put_duplicate_root(&self, mtime: &str) -> String {
        let mut s = self.state.lock().unwrap();
        s.observe_mtime(mtime);
        let id = s.alloc_id();
        let name = s.root_name.clone();
        s.nodes.insert(
            id.clone(),
            Node {
                id: id.clone(),
                name,
                mime_type: FOLDER_MIME.to_string(),
                parents: vec!["root".to_string()],
                data: Vec::new(),
                md5: String::new(),
                created_time: mtime.to_string(),
                modified_time: mtime.to_string(),
                trashed: false,
            },
        );
        s.record_change(&id, false);
        id
    }

    /// Creates or replaces a file at `rel` under the `Grimoire Sync` root folder.
    pub fn put_file(&self, rel: &str, bytes: &[u8]) -> String {
        let mut s = self.state.lock().unwrap();
        let mtime = s.next_mtime();
        Self::put_file_inner(&mut s, rel, bytes, &mtime, false)
    }

    /// Creates or replaces a file at `rel` with an explicit RFC 3339 `modified_time`.
    pub fn put_file_with_time(&self, rel: &str, bytes: &[u8], mtime: &str) -> String {
        let mut s = self.state.lock().unwrap();
        Self::put_file_inner(&mut s, rel, bytes, mtime, false)
    }

    /// Always creates a new file node at `rel` (allowing same-name duplicates in one folder).
    pub fn put_duplicate(&self, rel: &str, bytes: &[u8], mtime: &str) -> String {
        let mut s = self.state.lock().unwrap();
        Self::put_file_inner(&mut s, rel, bytes, mtime, true)
    }

    fn put_file_inner(
        s: &mut State,
        rel: &str,
        bytes: &[u8],
        mtime: &str,
        allow_duplicate: bool,
    ) -> String {
        s.observe_mtime(mtime);
        let (dir, name) = match rel.rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", rel),
        };
        let parent_id = s.ensure_folder_path(dir);
        if !allow_duplicate {
            if let Some(existing_id) = s
                .nodes
                .values()
                .find(|n| {
                    !n.trashed
                        && n.mime_type != FOLDER_MIME
                        && n.name == name
                        && n.parents.iter().any(|p| p == &parent_id)
                })
                .map(|n| n.id.clone())
            {
                let node = s.nodes.get_mut(&existing_id).unwrap();
                node.data = bytes.to_vec();
                node.md5 = md5_of(bytes);
                node.modified_time = mtime.to_string();
                s.record_change(&existing_id, false);
                return existing_id;
            }
        }
        let id = s.alloc_id();
        s.nodes.insert(
            id.clone(),
            Node {
                id: id.clone(),
                name: name.to_string(),
                mime_type: "application/octet-stream".to_string(),
                parents: vec![parent_id],
                data: bytes.to_vec(),
                md5: md5_of(bytes),
                created_time: mtime.to_string(),
                modified_time: mtime.to_string(),
                trashed: false,
            },
        );
        s.record_change(&id, false);
        id
    }

    /// Reads the newest non-trashed file at `rel` under `Grimoire Sync`.
    pub fn file(&self, rel: &str) -> Option<Vec<u8>> {
        let s = self.state.lock().unwrap();
        let (dir, name) = match rel.rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", rel),
        };
        let parent_id = s.find_folder_path(dir)?;
        s.nodes
            .values()
            .filter(|n| {
                !n.trashed
                    && n.mime_type != FOLDER_MIME
                    && n.name == name
                    && n.parents.iter().any(|p| p == &parent_id)
            })
            .max_by(|a, b| cmp_rfc3339(&a.modified_time, &b.modified_time).then(a.id.cmp(&b.id)))
            .map(|n| n.data.clone())
    }

    pub fn file_by_id(&self, id: &str) -> Option<Vec<u8>> {
        let s = self.state.lock().unwrap();
        s.nodes
            .get(id)
            .filter(|n| !n.trashed && n.mime_type != FOLDER_MIME)
            .map(|n| n.data.clone())
    }

    pub fn files_at(&self, rel: &str) -> Vec<String> {
        let s = self.state.lock().unwrap();
        let (dir, name) = match rel.rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", rel),
        };
        let Some(parent_id) = s.find_folder_path(dir) else {
            return Vec::new();
        };
        s.nodes
            .values()
            .filter(|n| {
                !n.trashed
                    && n.mime_type != FOLDER_MIME
                    && n.name == name
                    && n.parents.iter().any(|p| p == &parent_id)
            })
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn is_google_trashed(&self, id: &str) -> Option<bool> {
        let s = self.state.lock().unwrap();
        s.nodes.get(id).map(|n| n.trashed)
    }

    pub fn folder_exists(&self, rel: &str) -> bool {
        let s = self.state.lock().unwrap();
        s.find_folder_path(rel).is_some()
    }

    pub fn ensure_folder(&self, rel: &str) -> String {
        let mut s = self.state.lock().unwrap();
        s.ensure_folder_path(rel)
    }

    /// Injects an HTTP error status on the 1-based Nth call.
    pub fn fail_call(&self, n: usize, status: u16) {
        self.fail_call_with(n, status, format!("{{\"error\":{{\"code\":{status}}}}}"));
    }

    /// Injects an HTTP error status and response body on the 1-based Nth call.
    pub fn fail_call_with(&self, n: usize, status: u16, body: impl Into<Vec<u8>>) {
        self.state.lock().unwrap().failures.insert(
            n,
            InjectedFailure::Status {
                status,
                body: body.into(),
            },
        );
    }

    /// Injects a `NetError` on the 1-based Nth call.
    pub fn fail_call_net(&self, n: usize, err: NetError) {
        self.state
            .lock()
            .unwrap()
            .failures
            .insert(n, InjectedFailure::Net(err));
    }

    /// Writes partial bytes to `r.out` (if set) then returns `err` on the 1-based Nth call.
    pub fn fail_call_partial_out(&self, n: usize, partial: &[u8], err: NetError) {
        self.state.lock().unwrap().failures.insert(
            n,
            InjectedFailure::PartialOut {
                partial: partial.to_vec(),
                err,
            },
        );
    }

    /// Applies the 1-based Nth call's state change, then returns `status` (simulates "server
    /// committed, response lost").
    pub fn fail_call_after_commit(&self, n: usize, status: u16) {
        self.state
            .lock()
            .unwrap()
            .after_commit_failures
            .insert(n, status);
    }

    /// On the 1-based Nth call (a resumable chunk PUT), commits only the first `keep_bytes` of
    /// the chunk and answers 308 with `Range: bytes=0-<committed-1>` (or no Range if 0 total).
    pub fn set_resumable_partial_commit(&self, n: usize, keep_bytes: usize) {
        self.state
            .lock()
            .unwrap()
            .resumable_hooks
            .insert(n, ResumableHook::PartialCommit(keep_bytes));
    }

    /// On the 1-based Nth call (a resumable chunk PUT), commits nothing (resets session buffer)
    /// and answers 308 without a `Range` header.
    pub fn set_resumable_no_range(&self, n: usize) {
        self.state
            .lock()
            .unwrap()
            .resumable_hooks
            .insert(n, ResumableHook::NoRange);
    }

    /// Forces the OAuth token endpoint to fail with `(status, body)`.
    pub fn set_token_error(&self, status: u16, body: impl Into<Vec<u8>>) {
        self.state.lock().unwrap().token_error = Some((status, body.into()));
    }

    pub fn clear_token_error(&self) {
        self.state.lock().unwrap().token_error = None;
    }

    pub fn set_page_size(&self, page_size: usize) {
        self.state.lock().unwrap().page_size = page_size.max(1);
    }

    pub fn set_token_ttl(&self, secs: u64) {
        self.state.lock().unwrap().token_ttl = secs;
    }

    /// Queues a simulated racing write to `rel`: immediately after the next upload to `rel`
    /// commits (and returns the uploader's response), the server node's content is replaced by
    /// `racer_bytes` so a subsequent `stat` / `download` sees the racer's version.
    pub fn race_after_next_upload(&self, rel: &str, racer_bytes: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .race_after_upload
            .entry(rel.to_string())
            .or_default()
            .push_back(racer_bytes);
    }

    /// Queues a simulated remote mutation to `rel` right after `rel` is returned by `list_tree`,
    /// before any subsequent `stat`, `download`, or `upload` runs.
    pub fn mutate_after_next_list(&self, rel: &str, new_bytes: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .mutate_after_list
            .entry(rel.to_string())
            .or_default()
            .push_back(new_bytes);
    }

    /// Moves the file at `rel` into `trash/<day>/<rel's dir>` right after `list_tree` returns it.
    pub fn move_to_trash_after_next_list(&self, rel: &str, day: &str) {
        self.state
            .lock()
            .unwrap()
            .trash_after_list
            .entry(rel.to_string())
            .or_default()
            .push_back(TrashAfterList::MoveToDriveTrash(day.to_string()));
    }

    /// Marks the file at `rel` as Google-trashed (`trashed=true`) right after `list_tree` returns it.
    pub fn google_trash_after_next_list(&self, rel: &str) {
        self.state
            .lock()
            .unwrap()
            .trash_after_list
            .entry(rel.to_string())
            .or_default()
            .push_back(TrashAfterList::GoogleTrash);
    }

    /// Queues a simulated remote mutation to `rel` immediately after the next media download of `rel`.
    pub fn mutate_after_next_download(&self, rel: &str, new_bytes: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .mutate_after_download
            .entry(rel.to_string())
            .or_default()
            .push_back(Some(new_bytes));
    }

    /// Queues a simulated remote mutation to file `id` immediately after its next media download.
    pub fn mutate_id_after_next_download(&self, id: &str, new_bytes: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .mutate_after_download_id
            .entry(id.to_string())
            .or_default()
            .push_back(Some(new_bytes));
    }

    /// Consumes one media download of file `id` without mutating, so a subsequent queued mutation fires later.
    pub fn skip_next_download_mutation_for_id(&self, id: &str) {
        self.state
            .lock()
            .unwrap()
            .mutate_after_download_id
            .entry(id.to_string())
            .or_default()
            .push_back(None);
    }

    /// Moves the file at `rel` into `trash/<day>/<rel's dir>` right after the next upload to `rel` commits.
    pub fn move_to_trash_after_next_upload(&self, rel: &str, day: &str) {
        self.state
            .lock()
            .unwrap()
            .trash_after_upload
            .entry(rel.to_string())
            .or_default()
            .push_back(TrashAfterList::MoveToDriveTrash(day.to_string()));
    }

    /// Marks the file at `rel` as Google-trashed (`trashed=true`) right after the next upload to `rel` commits.
    pub fn google_trash_after_next_upload(&self, rel: &str) {
        self.state
            .lock()
            .unwrap()
            .trash_after_upload
            .entry(rel.to_string())
            .or_default()
            .push_back(TrashAfterList::GoogleTrash);
    }

    /// Replaces the existing file at `rel` with a brand-new Drive file (new `id`) holding `bytes`.
    pub fn replace_file_with_new_id(&self, rel: &str, bytes: &[u8]) -> String {
        let mut s = self.state.lock().unwrap();
        let (dir, name) = match rel.rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", rel),
        };
        let parent_id = s.ensure_folder_path(dir);
        let old_ids: Vec<String> = s
            .nodes
            .values()
            .filter(|n| {
                !n.trashed
                    && n.mime_type != FOLDER_MIME
                    && n.name == name
                    && n.parents.iter().any(|p| p == &parent_id)
            })
            .map(|n| n.id.clone())
            .collect();
        for oid in old_ids {
            s.nodes.remove(&oid);
            s.record_change(&oid, true);
        }
        let mtime = s.next_mtime();
        Self::put_file_inner(&mut s, rel, bytes, &mtime, true)
    }

    /// After the next upload to `rel` commits, fails the very next HTTP call with `status`.
    pub fn fail_next_call_after_upload(&self, rel: &str, status: u16) {
        self.state
            .lock()
            .unwrap()
            .fail_after_upload
            .entry(rel.to_string())
            .or_default()
            .push_back(status);
    }

    pub fn last_issued_token(&self) -> Option<String> {
        self.state.lock().unwrap().last_token.clone()
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    pub fn recorded_requests(&self) -> Vec<RecordedReq> {
        self.state.lock().unwrap().recorded.clone()
    }
}

impl Http for FakeDrive {
    fn call(&self, r: &HttpReq) -> Result<HttpResp, NetError> {
        let body_bytes: Vec<u8> = match r.body {
            HttpBody::None => Vec::new(),
            HttpBody::Bytes(b) => b.to_vec(),
            HttpBody::File(p) => fs::read(p)
                .map_err(|e| NetError::Setup(format!("fake_drive read body: {e}")))?,
        };

        let mut s = self.state.lock().unwrap();
        let call_no = s.calls.len() + 1;
        s.calls.push(format!("{} {}", r.method, r.url));
        s.recorded.push(RecordedReq {
            method: r.method.to_string(),
            url: r.url.clone(),
            bearer: r.bearer.map(str::to_string),
            headers: r.headers.clone(),
            body_len: body_bytes.len(),
            timeout_s: r.timeout_s,
        });

        if let Some(status) = s.fail_next_call.take() {
            return Ok(HttpResp {
                status,
                body: format!("{{\"error\":{{\"code\":{status}}}}}").into_bytes(),
                headers: Vec::new(),
            });
        }

        if let Some(fail) = s.failures.remove(&call_no) {
            return match fail {
                InjectedFailure::Status { status, body } => Ok(HttpResp {
                    status,
                    body,
                    headers: Vec::new(),
                }),
                InjectedFailure::Net(err) => Err(err),
                InjectedFailure::PartialOut { partial, err } => {
                    if let Some(out) = r.out {
                        let _ = fs::write(out, &partial);
                    }
                    Err(err)
                }
            };
        }

        let res = dispatch_request(&mut s, call_no, r, &body_bytes);

        if let Some(status) = s.after_commit_failures.remove(&call_no) {
            return Ok(HttpResp {
                status,
                body: format!("{{\"error\":{{\"code\":{status}}}}}").into_bytes(),
                headers: Vec::new(),
            });
        }

        res
    }

    fn max_concurrency(&self) -> usize {
        self.state.lock().unwrap().max_concurrency
    }
}

fn dispatch_request(
    s: &mut State,
    call_no: usize,
    r: &HttpReq,
    body_bytes: &[u8],
) -> Result<HttpResp, NetError> {
        // Token endpoint.
        if r.url == "https://oauth2.googleapis.com/token" && r.method == "POST" {
            if let Some((status, body)) = &s.token_error {
                return Ok(HttpResp {
                    status: *status,
                    body: body.clone(),
                    headers: Vec::new(),
                });
            }
            let form = parse_form(body_bytes);
            if form.get("grant_type").map(String::as_str) != Some("refresh_token")
                || form.get("client_id").map(String::as_str).unwrap_or("").is_empty()
                || form.get("client_secret").map(String::as_str).unwrap_or("").is_empty()
                || form.get("refresh_token").map(String::as_str).unwrap_or("").is_empty()
            {
                return Ok(HttpResp {
                    status: 400,
                    body: br#"{"error":"invalid_request"}"#.to_vec(),
                    headers: Vec::new(),
                });
            }
            let tok = format!("ya29.fake-access-token-{}", s.next_token);
            s.next_token += 1;
            s.active_tokens.insert(tok.clone());
            s.last_token = Some(tok.clone());
            let resp_body = format!(
                "{{\"access_token\":{},\"expires_in\":{},\"token_type\":\"Bearer\"}}",
                json_quote(&tok),
                s.token_ttl
            );
            return Ok(HttpResp {
                status: 200,
                body: resp_body.into_bytes(),
                headers: vec![("Content-Type".into(), "application/json".into())],
            });
        }

        // All Drive endpoints require a valid bearer token.
        let authed = r
            .bearer
            .is_some_and(|b| s.active_tokens.contains(b));
        if !authed {
            return Ok(HttpResp {
                status: 401,
                body: br#"{"error":{"code":401,"message":"Invalid Credentials"}}"#.to_vec(),
                headers: Vec::new(),
            });
        }

        let (base_url, query_str) = match r.url.split_once('?') {
            Some((b, q)) => (b, q),
            None => (r.url.as_str(), ""),
        };
        let params = parse_query(query_str);

        // Resumable session PUT.
        if r.method == "PUT" {
            if let Some(sess_id) = params.get("upload_id") {
                let hook = s.resumable_hooks.remove(&call_no);
                return handle_resumable_put(s, sess_id, &r.headers, body_bytes, hook);
            }
        }

        // Upload endpoints: /upload/drive/v3/files or /upload/drive/v3/files/{id}
        if let Some(rest) = base_url.strip_prefix("https://www.googleapis.com/upload/drive/v3/files")
        {
            let target_id = rest.strip_prefix('/').filter(|id| !id.is_empty()).map(url_decode);
            let upload_type = params.get("uploadType").map(String::as_str).unwrap_or("");
            match (r.method, upload_type) {
                ("POST", "multipart") | ("PATCH", "multipart") => {
                    return handle_multipart_upload(
                        s,
                        target_id.as_deref(),
                        &r.headers,
                        body_bytes,
                    );
                }
                ("POST", "resumable") | ("PATCH", "resumable") => {
                    return handle_resumable_init(
                        s,
                        target_id.as_deref(),
                        &r.headers,
                        body_bytes,
                    );
                }
                _ => {
                    return Ok(HttpResp {
                        status: 400,
                        body: b"unsupported upload request".to_vec(),
                        headers: Vec::new(),
                    });
                }
            }
        }

        // Standard Drive v3 files endpoints.
        if let Some(rest) = base_url.strip_prefix("https://www.googleapis.com/drive/v3/files") {
            if rest.is_empty() {
                match r.method {
                    "GET" => return handle_list(s, &params),
                    "POST" => return handle_create_metadata(s, body_bytes),
                    _ => {}
                }
            } else if let Some(raw_id) = rest.strip_prefix('/') {
                let id = url_decode(raw_id);
                match r.method {
                    "GET" => {
                        if params.get("alt").map(String::as_str) == Some("media") {
                            return handle_download(s, &id, r.out);
                        }
                        return handle_stat(s, &id);
                    }
                    "PATCH" => return handle_patch(s, &id, &params, body_bytes),
                    "DELETE" => return handle_delete(s, &id),
                    _ => {}
                }
            }
        }

        // Drive v3 changes endpoints.
        if base_url == "https://www.googleapis.com/drive/v3/changes/startPageToken"
            && r.method == "GET"
        {
            return handle_changes_start_token(s);
        }
        if base_url == "https://www.googleapis.com/drive/v3/changes" && r.method == "GET" {
            return handle_changes_list(s, &params);
        }

        Ok(HttpResp {
            status: 404,
            body: format!("unmatched fake_drive route: {} {}", r.method, r.url).into_bytes(),
            headers: Vec::new(),
        })
}

fn handle_changes_start_token(s: &State) -> Result<HttpResp, NetError> {
    let tok = s.change_token_base + s.change_log.len();
    let body = format!("{{\"startPageToken\":\"{tok}\"}}");
    Ok(HttpResp {
        status: 200,
        body: body.into_bytes(),
        headers: vec![("Content-Type".into(), "application/json".into())],
    })
}

fn handle_changes_list(
    s: &mut State,
    params: &BTreeMap<String, String>,
) -> Result<HttpResp, NetError> {
    let tok_str = params.get("pageToken").map(String::as_str).unwrap_or("");
    let Ok(tok) = tok_str.parse::<usize>() else {
        return Ok(HttpResp {
            status: 400,
            body: br#"{"error":{"code":400,"message":"Invalid pageToken"}}"#.to_vec(),
            headers: Vec::new(),
        });
    };
    if tok < s.change_token_base || tok < s.changes_token_expired_before {
        return Ok(HttpResp {
            status: 410,
            body: br#"{"error":{"code":410,"message":"Expired pageToken"}}"#.to_vec(),
            headers: Vec::new(),
        });
    }

    let total = s.change_log.len();
    let start_idx = (tok - s.change_token_base).min(total);
    let req_page = params
        .get("pageSize")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1000);
    let limit = req_page.min(s.page_size);
    let end_idx = (start_idx + limit).min(total);

    let mut items = Vec::with_capacity(end_idx - start_idx);
    for rec in &s.change_log[start_idx..end_idx] {
        if rec.removed || !s.nodes.contains_key(&rec.file_id) {
            items.push(format!(
                "{{\"fileId\":{},\"removed\":true}}",
                json_quote(&rec.file_id)
            ));
        } else if let Some(node) = s.nodes.get(&rec.file_id) {
            items.push(format!(
                "{{\"fileId\":{},\"removed\":false,\"file\":{}}}",
                json_quote(&rec.file_id),
                node_to_json(node)
            ));
        }
    }

    let mut body = format!("{{\"changes\":[{}]", items.join(","));
    if end_idx < total {
        body.push_str(&format!(
            ",\"nextPageToken\":\"{}\"",
            s.change_token_base + end_idx
        ));
    } else {
        body.push_str(&format!(
            ",\"newStartPageToken\":\"{}\"",
            s.change_token_base + total
        ));
    }
    body.push('}');

    // Fire any `*_after_list` hooks on the final page of `changes.list` since incremental delta
    // sync skips `list_tree` and acts directly on the delta-updated remote view.
    if end_idx == total && (!s.mutate_after_list.is_empty() || !s.trash_after_list.is_empty()) {
        let node_ids: Vec<String> = s
            .nodes
            .values()
            .filter(|n| !n.trashed && n.mime_type != FOLDER_MIME)
            .map(|n| n.id.clone())
            .collect();
        for lid in node_ids {
            if let Some(rel) = s.rel_path_of(&lid) {
                let pending = s
                    .mutate_after_list
                    .get_mut(&rel)
                    .and_then(|q| q.pop_front());
                if let Some(new_bytes) = pending {
                    let mtime = s.next_mtime();
                    if let Some(node) = s.nodes.get_mut(&lid) {
                        node.md5 = md5_of(&new_bytes);
                        node.data = new_bytes;
                        node.modified_time = mtime;
                    }
                    s.record_change(&lid, false);
                }
                let pending_trash = s
                    .trash_after_list
                    .get_mut(&rel)
                    .and_then(|q| q.pop_front());
                if let Some(action) = pending_trash {
                    let mtime = s.next_mtime();
                    match action {
                        TrashAfterList::MoveToDriveTrash(day) => {
                            let rel_dir = match rel.rsplit_once('/') {
                                Some((d, _)) => d,
                                None => "",
                            };
                            let trash_dir = if rel_dir.is_empty() {
                                format!("trash/{day}")
                            } else {
                                format!("trash/{day}/{rel_dir}")
                            };
                            let dst_parent = s.ensure_folder_path(&trash_dir);
                            if let Some(node) = s.nodes.get_mut(&lid) {
                                node.parents = vec![dst_parent];
                                node.modified_time = mtime;
                            }
                        }
                        TrashAfterList::GoogleTrash => {
                            if let Some(node) = s.nodes.get_mut(&lid) {
                                node.trashed = true;
                                node.modified_time = mtime;
                            }
                        }
                    }
                    s.record_change(&lid, false);
                }
            }
        }
    }

    let mut headers = vec![("Content-Type".into(), "application/json".into())];
    if !s.no_date {
        let now = s.server_time.unwrap_or(s.clock_secs);
        headers.push(("date".into(), http_date(now)));
    }
    Ok(HttpResp {
        status: 200,
        body: body.into_bytes(),
        headers,
    })
}

fn handle_list(s: &mut State, params: &BTreeMap<String, String>) -> Result<HttpResp, NetError> {
    let q = params.get("q").map(String::as_str).unwrap_or("");
    let preds = match parse_q(q) {
        Ok(p) => p,
        Err(msg) => {
            return Ok(HttpResp {
                status: 400,
                body: format!("{{\"error\":{{\"code\":400,\"message\":\"{msg}\"}}}}").into_bytes(),
                headers: Vec::new(),
            });
        }
    };
    let root_search = preds
        .iter()
        .any(|p| matches!(p, Pred::InParents(parent) if parent == "root"));
    if root_search && s.empty_root_searches > 0 {
        s.empty_root_searches -= 1;
        return Ok(HttpResp {
            status: 200,
            body: b"{\"files\":[]}".to_vec(),
            headers: Vec::new(),
        });
    }
    let mut matched: Vec<&Node> = s
        .nodes
        .values()
        .filter(|n| n.id != "root" && matches_preds(n, &preds))
        .collect();
    matched.sort_by(|a, b| a.id.cmp(&b.id));

    let req_page = params
        .get("pageSize")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1000);
    let limit = req_page.min(s.page_size);
    let offset = params
        .get("pageToken")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);

    let slice = if offset >= matched.len() {
        &[][..]
    } else {
        let end = (offset + limit).min(matched.len());
        &matched[offset..end]
    };
    let next_tok = if offset + slice.len() < matched.len() {
        Some(offset + slice.len())
    } else {
        None
    };

    let listed_ids: Vec<String> = slice.iter().map(|n| n.id.clone()).collect();
    let asks_created = params.get("fields").is_some_and(|f| f.contains("createdTime"));
    let items: Vec<String> = slice
        .iter()
        .map(|n| {
            let mut n = (*n).clone();
            if !asks_created {
                n.created_time.clear();
            }
            node_to_json(&n)
        })
        .collect();
    let mut body = format!("{{\"files\":[{}]", items.join(","));
    for lid in listed_ids {
        if let Some(rel) = s.rel_path_of(&lid) {
            let pending = s
                .mutate_after_list
                .get_mut(&rel)
                .and_then(|q| q.pop_front());
            if let Some(new_bytes) = pending {
                let mtime = s.next_mtime();
                if let Some(node) = s.nodes.get_mut(&lid) {
                    node.md5 = md5_of(&new_bytes);
                    node.data = new_bytes;
                    node.modified_time = mtime;
                }
                s.record_change(&lid, false);
            }
            let pending_trash = s
                .trash_after_list
                .get_mut(&rel)
                .and_then(|q| q.pop_front());
            if let Some(action) = pending_trash {
                let mtime = s.next_mtime();
                match action {
                    TrashAfterList::MoveToDriveTrash(day) => {
                        let rel_dir = match rel.rsplit_once('/') {
                            Some((d, _)) => d,
                            None => "",
                        };
                        let trash_dir = if rel_dir.is_empty() {
                            format!("trash/{day}")
                        } else {
                            format!("trash/{day}/{rel_dir}")
                        };
                        let dst_parent = s.ensure_folder_path(&trash_dir);
                        if let Some(node) = s.nodes.get_mut(&lid) {
                            node.parents = vec![dst_parent];
                            node.modified_time = mtime;
                        }
                    }
                    TrashAfterList::GoogleTrash => {
                        if let Some(node) = s.nodes.get_mut(&lid) {
                            node.trashed = true;
                            node.modified_time = mtime;
                        }
                    }
                }
                s.record_change(&lid, false);
            }
        }
    }
    if let Some(nt) = next_tok {
        body.push_str(&format!(",\"nextPageToken\":\"{nt}\""));
    }
    body.push('}');
    let mut headers = vec![("Content-Type".into(), "application/json".into())];
    if !s.no_date {
        let now = s.server_time.unwrap_or(s.clock_secs);
        headers.push(("date".into(), http_date(now)));
    }
    Ok(HttpResp {
        status: 200,
        body: body.into_bytes(),
        headers,
    })
}

/// `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(secs: i64) -> String {
    let iso = format_rfc3339_utc(secs);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][iso[5..7].parse::<usize>().unwrap() - 1];
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]
        [secs.div_euclid(86_400).rem_euclid(7) as usize];
    format!(
        "{weekday}, {} {month} {} {} GMT",
        &iso[8..10],
        &iso[..4],
        &iso[11..19]
    )
}

fn handle_create_metadata(s: &mut State, body: &[u8]) -> Result<HttpResp, NetError> {
    let (toks, n) = parse_json(body).ok_or_else(|| NetError::Setup("bad json".into()))?;
    let toks = &toks[..n as usize];
    let name = jstr(body, toks, 0, "name").unwrap_or_default();
    let mime_type = jstr(body, toks, 0, "mimeType")
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let parents = jstr_array(body, toks, 0, "parents");
    let id = s.alloc_id();
    let mtime = s.next_mtime();
    let node = Node {
        id: id.clone(),
        name,
        mime_type,
        parents: if parents.is_empty() {
            vec!["root".to_string()]
        } else {
            parents
        },
        data: Vec::new(),
        md5: md5_of(&[]),
        created_time: mtime.clone(),
        modified_time: mtime,
        trashed: false,
    };
    let json = node_to_json(&node);
    s.nodes.insert(id.clone(), node);
    s.record_change(&id, false);
    Ok(HttpResp {
        status: 200,
        body: json.into_bytes(),
        headers: vec![("Content-Type".into(), "application/json".into())],
    })
}

fn handle_download(
    s: &mut State,
    id: &str,
    out: Option<&std::path::Path>,
) -> Result<HttpResp, NetError> {
    let data = match s.nodes.get(id).filter(|n| !n.trashed) {
        Some(node) => node.data.clone(),
        None => {
            return Ok(HttpResp {
                status: 404,
                body: br#"{"error":{"code":404,"message":"File not found"}}"#.to_vec(),
                headers: Vec::new(),
            });
        }
    };
    let resp = if let Some(path) = out {
        fs::write(path, &data)
            .map_err(|e| NetError::Setup(format!("fake_drive write out: {e}")))?;
        HttpResp {
            status: 200,
            body: Vec::new(),
            headers: Vec::new(),
        }
    } else {
        HttpResp {
            status: 200,
            body: data,
            headers: Vec::new(),
        }
    };
    let mut pending = s
        .mutate_after_download_id
        .get_mut(id)
        .and_then(|q| q.pop_front())
        .flatten();
    if pending.is_none() {
        if let Some(rel) = s.rel_path_of(id) {
            pending = s
                .mutate_after_download
                .get_mut(&rel)
                .and_then(|q| q.pop_front())
                .flatten();
        }
    }
    if let Some(new_bytes) = pending {
        let mtime = s.next_mtime();
        if let Some(node) = s.nodes.get_mut(id) {
            node.md5 = md5_of(&new_bytes);
            node.data = new_bytes;
            node.modified_time = mtime;
        }
        s.record_change(id, false);
    }
    Ok(resp)
}

fn handle_stat(s: &State, id: &str) -> Result<HttpResp, NetError> {
    let Some(node) = s.nodes.get(id) else {
        return Ok(HttpResp {
            status: 404,
            body: br#"{"error":{"code":404,"message":"File not found"}}"#.to_vec(),
            headers: Vec::new(),
        });
    };
    Ok(HttpResp {
        status: 200,
        body: node_to_json(node).into_bytes(),
        headers: vec![("Content-Type".into(), "application/json".into())],
    })
}

fn handle_patch(
    s: &mut State,
    id: &str,
    params: &BTreeMap<String, String>,
    body: &[u8],
) -> Result<HttpResp, NetError> {
    if !s.nodes.contains_key(id) {
        return Ok(HttpResp {
            status: 404,
            body: br#"{"error":{"code":404,"message":"File not found"}}"#.to_vec(),
            headers: Vec::new(),
        });
    }
    let mtime = s.next_mtime();
    let node = s.nodes.get_mut(id).unwrap();
    if let Some(rem) = params.get("removeParents") {
        let to_remove: BTreeSet<&str> = rem.split(',').filter(|p| !p.is_empty()).collect();
        node.parents.retain(|p| !to_remove.contains(p.as_str()));
    }
    if let Some(add) = params.get("addParents") {
        for p in add.split(',').filter(|p| !p.is_empty()) {
            if !node.parents.iter().any(|cur| cur == p) {
                node.parents.push(p.to_string());
            }
        }
    }
    if !body.is_empty() {
        if let Some((toks, n)) = parse_json(body) {
            let toks = &toks[..n as usize];
            if let Some(name) = jstr(body, toks, 0, "name") {
                node.name = name;
            }
            let trashed_tok = json_get(body, toks, 0, "trashed");
            if trashed_tok >= 0 {
                if toks[trashed_tok as usize].type_ == JsonType::True {
                    node.trashed = true;
                } else if toks[trashed_tok as usize].type_ == JsonType::False {
                    node.trashed = false;
                }
            }
        }
    }
    node.modified_time = mtime;
    let json = node_to_json(node);
    s.record_change(id, false);
    Ok(HttpResp {
        status: 200,
        body: json.into_bytes(),
        headers: vec![("Content-Type".into(), "application/json".into())],
    })
}

fn handle_delete(s: &mut State, id: &str) -> Result<HttpResp, NetError> {
    if !s.nodes.contains_key(id) {
        return Ok(HttpResp {
            status: 404,
            body: br#"{"error":{"code":404,"message":"File not found"}}"#.to_vec(),
            headers: Vec::new(),
        });
    }
    s.delete_recursive(id);
    Ok(HttpResp {
        status: 204,
        body: Vec::new(),
        headers: Vec::new(),
    })
}

fn handle_multipart_upload(
    s: &mut State,
    target_id: Option<&str>,
    headers: &[String],
    body: &[u8],
) -> Result<HttpResp, NetError> {
    let ct = header_value(headers, "content-type").unwrap_or("");
    let boundary = ct
        .split(';')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("boundary="))
        .map(|b| b.trim_matches('"'))
        .ok_or_else(|| NetError::Setup("multipart missing boundary".into()))?;

    let delim = format!("--{boundary}").into_bytes();
    let mut parts: Vec<&[u8]> = Vec::new();
    let mut pos = 0;
    while let Some(idx) = find_bytes(&body[pos..], &delim) {
        let start = pos + idx + delim.len();
        if body[start..].starts_with(b"--") {
            break;
        }
        let part_start = if body[start..].starts_with(b"\r\n") {
            start + 2
        } else if body[start..].starts_with(b"\n") {
            start + 1
        } else {
            start
        };
        let next_rel = find_bytes(&body[part_start..], &delim)
            .ok_or_else(|| NetError::Setup("unterminated multipart".into()))?;
        let mut part_end = part_start + next_rel;
        if part_end >= 2 && &body[part_end - 2..part_end] == b"\r\n" {
            part_end -= 2;
        } else if part_end >= 1 && body[part_end - 1] == b'\n' {
            part_end -= 1;
        }
        parts.push(&body[part_start..part_end]);
        pos = part_start + next_rel;
    }
    if parts.len() < 2 {
        return Ok(HttpResp {
            status: 400,
            body: b"multipart needs 2 parts".to_vec(),
            headers: Vec::new(),
        });
    }
    let meta = split_part_body(parts[0]).unwrap_or(&[]);
    let content = split_part_body(parts[1]).unwrap_or(&[]);
    let (toks, n) = parse_json(meta).ok_or_else(|| NetError::Setup("bad meta json".into()))?;
    let toks = &toks[..n as usize];
    let name = jstr(meta, toks, 0, "name");
    let parents = jstr_array(meta, toks, 0, "parents");

    let json = upsert_file_node(s, target_id, name, parents, content.to_vec())?;
    Ok(HttpResp {
        status: 200,
        body: json.into_bytes(),
        headers: vec![("Content-Type".into(), "application/json".into())],
    })
}

fn handle_resumable_init(
    s: &mut State,
    target_id: Option<&str>,
    headers: &[String],
    body: &[u8],
) -> Result<HttpResp, NetError> {
    let (toks, n) = parse_json(body).ok_or_else(|| NetError::Setup("bad meta json".into()))?;
    let toks = &toks[..n as usize];
    let name = jstr(body, toks, 0, "name").unwrap_or_default();
    let parents = jstr_array(body, toks, 0, "parents");
    let total_len = header_value(headers, "x-upload-content-length")
        .and_then(|v| v.trim().parse::<usize>().ok());
    let sess_id = format!("sess_{}", s.alloc_id());
    s.sessions.insert(
        sess_id.clone(),
        UploadSession {
            target_id: target_id.map(str::to_string),
            name,
            parents,
            total_len,
            buf: Vec::new(),
            completed_id: None,
        },
    );
    let loc = format!(
        "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&upload_id={sess_id}"
    );
    Ok(HttpResp {
        status: 200,
        body: Vec::new(),
        headers: vec![("Location".into(), loc)],
    })
}

fn handle_resumable_put(
    s: &mut State,
    sess_id: &str,
    headers: &[String],
    chunk: &[u8],
    hook: Option<ResumableHook>,
) -> Result<HttpResp, NetError> {
    let Some(sess) = s.sessions.get(sess_id).cloned() else {
        return Ok(HttpResp {
            status: 404,
            body: b"upload session not found".to_vec(),
            headers: Vec::new(),
        });
    };
    let cr = header_value(headers, "content-range").unwrap_or("");
    let rest = cr.trim().strip_prefix("bytes ").unwrap_or("");

    // Status query: "bytes */<total>"
    if let Some(total_str) = rest.strip_prefix("*/") {
        let _ = total_str;
        if let Some(done_id) = &sess.completed_id {
            if let Some(node) = s.nodes.get(done_id) {
                return Ok(HttpResp {
                    status: 200,
                    body: node_to_json(node).into_bytes(),
                    headers: vec![("Content-Type".into(), "application/json".into())],
                });
            }
        }
        let resp_hdrs = if sess.buf.is_empty() {
            Vec::new()
        } else {
            vec![("Range".into(), format!("bytes=0-{}", sess.buf.len() - 1))]
        };
        return Ok(HttpResp {
            status: 308,
            body: Vec::new(),
            headers: resp_hdrs,
        });
    }

    // Chunk upload: "bytes <start>-<end>/<total>"
    let Some((range_part, total_part)) = rest.split_once('/') else {
        return Ok(HttpResp {
            status: 400,
            body: b"bad Content-Range".to_vec(),
            headers: Vec::new(),
        });
    };
    let Some((start_s, end_s)) = range_part.split_once('-') else {
        return Ok(HttpResp {
            status: 400,
            body: b"bad Content-Range".to_vec(),
            headers: Vec::new(),
        });
    };
    let (Ok(start), Ok(end), Ok(total)) = (
        start_s.parse::<usize>(),
        end_s.parse::<usize>(),
        total_part.parse::<usize>(),
    ) else {
        return Ok(HttpResp {
            status: 400,
            body: b"bad Content-Range numbers".to_vec(),
            headers: Vec::new(),
        });
    };
    if end < start || end - start + 1 != chunk.len() || end >= total {
        return Ok(HttpResp {
            status: 400,
            body: b"Content-Range mismatch".to_vec(),
            headers: Vec::new(),
        });
    }

    let mut sess = sess;
    if start > sess.buf.len() {
        let resp_hdrs = if sess.buf.is_empty() {
            Vec::new()
        } else {
            vec![("Range".into(), format!("bytes=0-{}", sess.buf.len() - 1))]
        };
        return Ok(HttpResp {
            status: 308,
            body: Vec::new(),
            headers: resp_hdrs,
        });
    }
    if matches!(hook, Some(ResumableHook::NoRange)) {
        sess.buf.clear();
        s.sessions.insert(sess_id.to_string(), sess);
        return Ok(HttpResp {
            status: 308,
            body: Vec::new(),
            headers: Vec::new(),
        });
    }

    let take = match hook {
        Some(ResumableHook::PartialCommit(k)) => k.min(chunk.len()),
        _ => chunk.len(),
    };
    sess.buf.truncate(start);
    sess.buf.extend_from_slice(&chunk[..take]);
    sess.total_len = Some(total);

    if sess.buf.len() == total {
        let data = sess.buf.clone();
        let target_id = sess.target_id.clone();
        let name = if sess.name.is_empty() {
            None
        } else {
            Some(sess.name.clone())
        };
        let parents = sess.parents.clone();
        let json = upsert_file_node(s, target_id.as_deref(), name, parents, data)?;
        // Extract id to remember completion.
        let completed = parse_json(json.as_bytes()).and_then(|(toks, n)| {
            jstr(json.as_bytes(), &toks[..n as usize], 0, "id")
        });
        sess.completed_id = completed;
        s.sessions.insert(sess_id.to_string(), sess);
        Ok(HttpResp {
            status: 200,
            body: json.into_bytes(),
            headers: vec![("Content-Type".into(), "application/json".into())],
        })
    } else {
        let resp_hdrs = if sess.buf.is_empty() {
            Vec::new()
        } else {
            let last = sess.buf.len() - 1;
            vec![("Range".into(), format!("bytes=0-{last}"))]
        };
        s.sessions.insert(sess_id.to_string(), sess);
        Ok(HttpResp {
            status: 308,
            body: Vec::new(),
            headers: resp_hdrs,
        })
    }
}

fn upsert_file_node(
    s: &mut State,
    target_id: Option<&str>,
    name: Option<String>,
    parents: Vec<String>,
    data: Vec<u8>,
) -> Result<String, NetError> {
    let md5 = md5_of(&data);
    let mtime = s.next_mtime();
    if let Some(id) = target_id {
        let Some(node) = s.nodes.get_mut(id) else {
            return Err(NetError::Http(404, "File not found".into()));
        };
        if let Some(n) = name {
            if !n.is_empty() {
                node.name = n;
            }
        }
        node.data = data;
        node.md5 = md5;
        node.modified_time = mtime;
        let json = node_to_json(node);
        s.record_change(id, false);
        apply_race_hook(s, id);
        return Ok(json);
    }
    let id = s.alloc_id();
    let node = Node {
        id: id.clone(),
        name: name.unwrap_or_default(),
        mime_type: "application/octet-stream".to_string(),
        parents: if parents.is_empty() {
            vec!["root".to_string()]
        } else {
            parents
        },
        data,
        md5,
        created_time: mtime.clone(),
        modified_time: mtime,
        trashed: false,
    };
    let json = node_to_json(&node);
    s.nodes.insert(id.clone(), node);
    s.record_change(&id, false);
    apply_race_hook(s, &id);
    Ok(json)
}

fn apply_race_hook(s: &mut State, id: &str) {
    let Some(rel) = s.rel_path_of(id) else {
        return;
    };
    let racer = s
        .race_after_upload
        .get_mut(&rel)
        .and_then(|q| q.pop_front());
    if let Some(racer_bytes) = racer {
        let mtime = s.next_mtime();
        if let Some(node) = s.nodes.get_mut(id) {
            node.md5 = md5_of(&racer_bytes);
            node.data = racer_bytes;
            node.modified_time = mtime;
        }
        s.record_change(id, false);
    }
    let pending_trash = s
        .trash_after_upload
        .get_mut(&rel)
        .and_then(|q| q.pop_front());
    if let Some(action) = pending_trash {
        let mtime = s.next_mtime();
        match action {
            TrashAfterList::MoveToDriveTrash(day) => {
                let rel_dir = match rel.rsplit_once('/') {
                    Some((d, _)) => d,
                    None => "",
                };
                let trash_dir = if rel_dir.is_empty() {
                    format!("trash/{day}")
                } else {
                    format!("trash/{day}/{rel_dir}")
                };
                let dst_parent = s.ensure_folder_path(&trash_dir);
                if let Some(node) = s.nodes.get_mut(id) {
                    node.parents = vec![dst_parent];
                    node.modified_time = mtime;
                }
            }
            TrashAfterList::GoogleTrash => {
                if let Some(node) = s.nodes.get_mut(id) {
                    node.trashed = true;
                    node.modified_time = mtime;
                }
            }
        }
        s.record_change(id, false);
    }
    let fail_status = s
        .fail_after_upload
        .get_mut(&rel)
        .and_then(|q| q.pop_front());
    if let Some(status) = fail_status {
        s.fail_next_call = Some(status);
    }
}

fn node_to_json(n: &Node) -> String {
    let real_id = |id: &str| if id == "root" { MY_DRIVE_ID } else { id }.to_string();
    let parents: Vec<String> = n.parents.iter().map(|p| json_quote(&real_id(p))).collect();
    let mut parts = vec![
        format!("\"id\":{}", json_quote(&real_id(&n.id))),
        format!("\"name\":{}", json_quote(&n.name)),
        format!("\"mimeType\":{}", json_quote(&n.mime_type)),
        format!("\"modifiedTime\":{}", json_quote(&n.modified_time)),
        format!("\"createdTime\":{}", json_quote(&n.created_time)),
        format!("\"parents\":[{}]", parents.join(",")),
        format!("\"trashed\":{}", n.trashed),
    ];
    if n.mime_type != FOLDER_MIME {
        parts.push(format!("\"md5Checksum\":{}", json_quote(&n.md5)));
        parts.push(format!("\"size\":\"{}\"", n.data.len()));
    }
    format!("{{{}}}", parts.join(","))
}

// ---- Query & predicate parsing ----

#[derive(Debug)]
enum Pred {
    InParents(String),
    NameEq(String),
    MimeEq(String),
    MimeNe(String),
    Trashed(bool),
}

fn parse_q(q: &str) -> Result<Vec<Pred>, String> {
    let mut preds = Vec::new();
    let clauses = split_q_and(q)?;
    for raw in clauses {
        let c = raw.trim();
        if c.is_empty() {
            continue;
        }
        if let Some(rest) = c.strip_suffix(" in parents") {
            let val = unquote_q_literal(rest.trim())
                .ok_or_else(|| "invalid parents query literal".to_string())?;
            preds.push(Pred::InParents(val));
        } else if let Some(rest) = c.strip_prefix("name") {
            let rhs = rest
                .trim()
                .strip_prefix('=')
                .ok_or_else(|| "invalid name query".to_string())?;
            let val = unquote_q_literal(rhs.trim())
                .ok_or_else(|| "invalid name query literal".to_string())?;
            preds.push(Pred::NameEq(val));
        } else if let Some(rest) = c.strip_prefix("mimeType") {
            let t = rest.trim();
            if let Some(rhs) = t.strip_prefix("!=") {
                let val = unquote_q_literal(rhs.trim())
                    .ok_or_else(|| "invalid mimeType query literal".to_string())?;
                preds.push(Pred::MimeNe(val));
            } else if let Some(rhs) = t.strip_prefix('=') {
                let val = unquote_q_literal(rhs.trim())
                    .ok_or_else(|| "invalid mimeType query literal".to_string())?;
                preds.push(Pred::MimeEq(val));
            } else {
                return Err("invalid mimeType query".to_string());
            }
        } else if let Some(rest) = c.strip_prefix("trashed") {
            let rhs = rest
                .trim()
                .strip_prefix('=')
                .ok_or_else(|| "invalid trashed query".to_string())?;
            match rhs.trim() {
                "false" => preds.push(Pred::Trashed(false)),
                "true" => preds.push(Pred::Trashed(true)),
                _ => return Err("invalid trashed value".to_string()),
            }
        } else {
            return Err(format!("unsupported q clause: {c}"));
        }
    }
    Ok(preds)
}

fn split_q_and(q: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let bytes = q.as_bytes();
    let mut in_quote = false;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if in_quote {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'\'' {
                in_quote = false;
            }
            i += 1;
        } else {
            if bytes[i] == b'\'' {
                in_quote = true;
                i += 1;
                continue;
            }
            if i + 5 <= bytes.len() && bytes[i..i + 5].eq_ignore_ascii_case(b" and ") {
                out.push(q[start..i].to_string());
                i += 5;
                start = i;
                continue;
            }
            i += 1;
        }
    }
    if in_quote {
        return Err("unterminated single quote in q".to_string());
    }
    out.push(q[start..].to_string());
    Ok(out)
}

fn unquote_q_literal(s: &str) -> Option<String> {
    let inner = s.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(esc) = chars.next() {
                out.push(esc);
            } else {
                return None;
            }
        } else if ch == '\'' {
            // Unescaped single quote inside literal is a Drive query syntax error.
            return None;
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

fn matches_preds(n: &Node, preds: &[Pred]) -> bool {
    for p in preds {
        let ok = match p {
            Pred::InParents(pid) => n.parents.iter().any(|x| x == pid),
            Pred::NameEq(name) => n.name == *name,
            Pred::MimeEq(m) => n.mime_type == *m,
            Pred::MimeNe(m) => n.mime_type != *m,
            Pred::Trashed(t) => n.trashed == *t,
        };
        if !ok {
            return false;
        }
    }
    true
}

// ---- Small utilities ----

fn header_value<'a>(headers: &'a [String], name: &str) -> Option<&'a str> {
    for h in headers {
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                return Some(v.trim());
            }
        }
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn split_part_body(part: &[u8]) -> Option<&[u8]> {
    if let Some(i) = find_bytes(part, b"\r\n\r\n") {
        return Some(&part[i + 4..]);
    }
    if let Some(i) = find_bytes(part, b"\n\n") {
        return Some(&part[i + 2..]);
    }
    None
}

fn parse_query(q: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (url_decode(k), url_decode(v)),
            None => (url_decode(pair), String::new()),
        };
        out.insert(k, v);
    }
    out
}

fn parse_form(body: &[u8]) -> BTreeMap<String, String> {
    let s = String::from_utf8_lossy(body);
    let mut out = BTreeMap::new();
    for pair in s.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (form_decode(k), form_decode(v)),
            None => (form_decode(pair), String::new()),
        };
        out.insert(k, v);
    }
    out
}

fn form_decode(s: &str) -> String {
    url_decode(&s.replace('+', " "))
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (
                (b[i + 1] as char).to_digit(16),
                (b[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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

fn parse_json(text: &[u8]) -> Option<(Vec<JsonTok>, i32)> {
    if text.is_empty() {
        return None;
    }
    let cap = (text.len() + 16).min(1_000_000);
    let mut toks = vec![JsonTok::default(); cap];
    let n = json_parse(text, &mut toks);
    if n < 0 {
        None
    } else {
        Some((toks, n))
    }
}

fn jstr(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<String> {
    let idx = json_get(text, toks, obj, key);
    if idx < 0 {
        return None;
    }
    let mut out = Vec::new();
    if !json_string(text, &toks[idx as usize], &mut out, 65536) {
        return None;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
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
            if json_string(text, &toks[item as usize], &mut buf, 4096) {
                out.push(String::from_utf8_lossy(&buf).into_owned());
            }
        }
    }
    out
}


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
        2 => if leap { 29 } else { 28 },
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

fn format_rfc3339_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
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
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

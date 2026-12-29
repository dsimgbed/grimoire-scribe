#[path = "support/fake_drive.rs"]
mod fake_drive;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fake_drive::FakeDrive;
use grimoire::gsync_drive::{load_creds, sweep_temp, Drive, DriveError, GoogleCreds};
use grimoire::gsync_http::{CurlHttp, Http, HttpBody, HttpReq, HttpResp};
use grimoire::md5::md5_of;
use grimoire::net_curl::NetError;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "grimoire-test-gsync-drive-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&p, bytes).expect("write file");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn test_creds() -> GoogleCreds {
    GoogleCreds {
        client_id: "test-client-id-123".to_string(),
        client_secret: "SUPER_SECRET_CLIENT_XYZ".to_string(),
        refresh_token: "1//SUPER_SECRET_REFRESH_TOKEN_987".to_string(),
    }
}

#[test]
fn refresh_then_list() {
    let fd = FakeDrive::new();
    let p1 = b"page-one-bytes";
    let fi = b"folders-ini-bytes";
    let id1 = fd.put_file("notebooks/nb1/p1.qpg", p1);
    let id2 = fd.put_file("folders.ini", fi);

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let tree = drive.list_tree(&root).expect("list_tree");

    let calls = fd.calls();
    assert!(!calls.is_empty());
    assert_eq!(calls[0], "POST https://oauth2.googleapis.com/token");
    // Only one token refresh across ensure_root + list_tree.
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.starts_with("POST https://oauth2.googleapis.com/token"))
            .count(),
        1
    );

    assert_eq!(tree.len(), 2);
    assert_eq!(tree["notebooks/nb1/p1.qpg"].id, id1);
    assert_eq!(tree["notebooks/nb1/p1.qpg"].md5, md5_of(p1));
    assert_eq!(tree["notebooks/nb1/p1.qpg"].size, p1.len() as u64);
    assert_eq!(tree["folders.ini"].id, id2);
    assert_eq!(tree["folders.ini"].md5, md5_of(fi));
    assert_eq!(tree["folders.ini"].size, fi.len() as u64);
    assert!(drive.duplicates().is_empty());
}

#[test]
fn upload_small_and_large_use_right_protocol() {
    let tmp = TempDir::new("upload_protocols");
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");

    // Small file (<= 5 MiB) uses multipart.
    let small_data = b"small notebook page content";
    let small_path = tmp.write("p1.qpg", small_data);
    let rf_small = drive
        .upload("notebooks/nb1/p1.qpg", &small_path, None)
        .expect("upload small");
    assert_eq!(rf_small.md5, md5_of(small_data));
    assert_eq!(rf_small.size, small_data.len() as u64);
    assert_eq!(fd.file("notebooks/nb1/p1.qpg").as_deref(), Some(&small_data[..]));

    // Large file (> 5 MiB, e.g. 9 MiB so it spans 2 chunks of 8 MiB + 1 MiB) uses resumable.
    let large_len = 9 * 1024 * 1024 + 123;
    let large_data: Vec<u8> = (0..large_len).map(|i| ((i * 31 + 7) & 0xff) as u8).collect();
    let large_path = tmp.write("big.pdf", &large_data);
    let rf_large = drive
        .upload("notebooks/nb1/big.pdf", &large_path, None)
        .expect("upload large");
    assert_eq!(rf_large.md5, md5_of(&large_data));
    assert_eq!(rf_large.size, large_len as u64);
    assert_eq!(fd.file("notebooks/nb1/big.pdf"), Some(large_data));

    let calls = fd.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("POST ") && c.contains("uploadType=multipart")),
        "expected multipart POST, got: {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("POST ") && c.contains("uploadType=resumable")),
        "expected resumable POST, got: {calls:?}"
    );
    let put_count = calls.iter().filter(|c| c.starts_with("PUT ")).count();
    assert_eq!(put_count, 2, "9 MiB file must upload in 2 chunks (8 MiB + 1 MiB), got {put_count}");
}

#[test]
fn resumable_upload_resumes_after_failed_chunk() {
    let tmp = TempDir::new("resumable_retry");
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    // Pre-create parent folders so call numbering is deterministic.
    let small_path = tmp.write("seed.qpg", b"seed");
    drive
        .upload("notebooks/nb1/seed.qpg", &small_path, None)
        .expect("seed upload");

    let calls_before = fd.calls().len();
    // Next calls:
    // +1: POST uploadType=resumable (init session)
    // +2: PUT chunk 1 (0..8 MiB) -> 308
    // +3: PUT chunk 2 (8..9 MiB) -> FAIL with NoNetwork!
    // +4: PUT Content-Range: bytes */<total> -> 308 Range: bytes=0-8388607
    // +5: PUT chunk 2 retry (8..9 MiB) -> 200
    fd.fail_call_net(calls_before + 3, NetError::NoNetwork);

    let large_len = 9 * 1024 * 1024 + 55;
    let large_data: Vec<u8> = (0..large_len).map(|i| ((i * 17 + 3) & 0xff) as u8).collect();
    let large_path = tmp.write("resumed.bin", &large_data);

    let rf = drive
        .upload("notebooks/nb1/resumed.bin", &large_path, None)
        .expect("resumable upload should recover");
    assert_eq!(rf.md5, md5_of(&large_data));
    assert_eq!(rf.size, large_len as u64);
    assert_eq!(fd.file("notebooks/nb1/resumed.bin"), Some(large_data));

    let reqs = fd.recorded_requests();
    let status_queries: Vec<_> = reqs
        .iter()
        .filter(|r| {
            r.method == "PUT"
                && r.headers
                    .iter()
                    .any(|h| h.to_ascii_lowercase().contains(&format!("bytes */{large_len}")))
        })
        .collect();
    assert_eq!(
        status_queries.len(),
        1,
        "expected exactly one Content-Range: bytes */<total> resume query"
    );
}

#[test]
fn download_writes_atomically() {
    struct ProbeHttp<'a> {
        inner: &'a FakeDrive,
        target: PathBuf,
        saw_target_during_download: AtomicBool,
    }
    impl Http for ProbeHttp<'_> {
        fn call(&self, r: &HttpReq) -> Result<HttpResp, NetError> {
            let res = self.inner.call(r);
            if r.url.contains("alt=media") && self.target.exists() {
                self.saw_target_during_download.store(true, Ordering::SeqCst);
            }
            res
        }
    }

    let tmp = TempDir::new("atomic_dl");
    let fd = FakeDrive::new();
    let payload = b"important ink strokes payload 1234567890";
    let id = fd.put_file("notebooks/nb1/p1.qpg", payload);

    // 1. Mid-download failure leaves no file at `to` and no leftover `.tmp`.
    let dest_fail = tmp.path().join("notebooks/nb1/failed.qpg");
    fd.fail_call_partial_out(2, b"half-written-garbage", NetError::NoNetwork);
    {
        let mut drive = Drive::new(&fd, test_creds());
        let err = drive.download(&id, &dest_fail).unwrap_err();
        assert_eq!(err, DriveError::NoNetwork);
        assert!(
            !dest_fail.exists(),
            "destination file must not exist after failed download"
        );
        if let Some(parent) = dest_fail.parent() {
            if parent.exists() {
                let leftovers: Vec<_> = fs::read_dir(parent)
                    .unwrap()
                    .flatten()
                    .map(|e| e.file_name())
                    .collect();
                assert!(
                    leftovers.is_empty(),
                    "temp file must be cleaned up after failed download, found {leftovers:?}"
                );
            }
        }
    }

    // 2. Successful download does not create `to` until after HTTP call finishes, then has exact bytes.
    let dest_ok = tmp.path().join("notebooks/nb1/p1.qpg");
    let probe = ProbeHttp {
        inner: &fd,
        target: dest_ok.clone(),
        saw_target_during_download: AtomicBool::new(false),
    };
    let mut drive = Drive::new(&probe, test_creds());
    drive.download(&id, &dest_ok).expect("download ok");
    assert!(
        !probe.saw_target_during_download.load(Ordering::SeqCst),
        "destination file must not exist while HTTP call is still running"
    );
    assert_eq!(fs::read(&dest_ok).unwrap(), payload);
    let entries: Vec<_> = fs::read_dir(dest_ok.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["p1.qpg"]);
}

#[test]
fn invalid_grant_maps_to_needs_signin() {
    let fd = FakeDrive::new();
    fd.set_token_error(
        400,
        br#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
    );

    let mut drive = Drive::new(&fd, test_creds());
    let err = drive.ensure_root("Grimoire Sync").unwrap_err();
    assert_eq!(err, DriveError::NeedsSignIn);
    // Must not retry in a storm.
    assert_eq!(fd.calls().len(), 1);
}

#[test]
fn http_401_refreshes_once_then_retries() {
    let fd = FakeDrive::new();
    let root_id = fd.root_folder_id();
    fd.put_file("folders.ini", b"folder=a\n");

    // Call 1: POST /token -> 200 (token 1)
    // Call 2: GET /files -> injected 401
    // Call 3: POST /token -> 200 (token 2)
    // Call 4: GET /files -> 200
    fd.fail_call(2, 401);

    let mut drive = Drive::new(&fd, test_creds());
    let tree = drive.list_tree(&root_id).expect("401 should refresh and retry");
    assert!(tree.contains_key("folders.ini"));

    let calls = fd.calls();
    assert_eq!(calls.len(), 4, "expected token, 401, refresh, retry: {calls:?}");
    assert_eq!(calls[0], "POST https://oauth2.googleapis.com/token");
    assert_eq!(calls[2], "POST https://oauth2.googleapis.com/token");
}

#[test]
fn http_401_twice_maps_to_needs_signin() {
    let fd = FakeDrive::new();
    let root_id = fd.root_folder_id();

    // Call 1: POST /token -> 200
    // Call 2: GET /files -> 401
    // Call 3: POST /token -> 200
    // Call 4: GET /files -> 401 again -> NeedsSignIn (no further retries)
    fd.fail_call(2, 401);
    fd.fail_call(4, 401);

    let mut drive = Drive::new(&fd, test_creds());
    let err = drive.list_tree(&root_id).unwrap_err();
    assert_eq!(err, DriveError::NeedsSignIn);
    assert_eq!(fd.calls().len(), 4);
}

#[test]
fn duplicate_names_on_drive_are_merged_not_doubled() {
    let tmp = TempDir::new("duplicates");
    let fd = FakeDrive::new();
    let id_old = fd.put_duplicate(
        "notebooks/nb1/p3.qpg",
        b"older-version",
        "2026-12-26T10:00:00Z",
    );
    let id_new = fd.put_duplicate(
        "notebooks/nb1/p3.qpg",
        b"newer-version",
        "2026-12-26T10:00:00.500Z",
    );

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let tree = drive.list_tree(&root).expect("list_tree");

    // list_tree returns the newest and records the older duplicate for cleanup.
    let kept = tree.get("notebooks/nb1/p3.qpg").expect("p3.qpg in tree");
    assert_eq!(kept.id, id_new);
    assert_eq!(kept.md5, md5_of(b"newer-version"));
    assert_eq!(
        drive.duplicates(),
        &[("notebooks/nb1/p3.qpg".to_string(), id_old.clone())]
    );

    // upload with existing=Some(id) PATCHes in place and never creates a third file.
    let updated_path = tmp.write("p3.qpg", b"updated-via-explicit-id");
    let rf1 = drive
        .upload("notebooks/nb1/p3.qpg", &updated_path, Some(&id_new))
        .expect("patch existing");
    assert_eq!(rf1.id, id_new);
    assert_eq!(fd.files_at("notebooks/nb1/p3.qpg").len(), 2);
    assert_eq!(
        fd.file_by_id(&id_new).as_deref(),
        Some(&b"updated-via-explicit-id"[..])
    );

    // upload with existing=None checks listed tree cache and PATCHes id_new, not creating a third.
    let updated_path2 = tmp.write("p3_v2.qpg", b"updated-via-cache");
    let rf2 = drive
        .upload("notebooks/nb1/p3.qpg", &updated_path2, None)
        .expect("patch cached");
    assert_eq!(rf2.id, id_new);
    assert_eq!(fd.files_at("notebooks/nb1/p3.qpg").len(), 2);
    assert_eq!(
        fd.file_by_id(&id_new).as_deref(),
        Some(&b"updated-via-cache"[..])
    );

    // Re-listing after the PATCH must still choose the patched (newest) copy, not the older duplicate.
    let tree_after = drive.list_tree(&root).expect("re-list after patch");
    let kept_after = tree_after
        .get("notebooks/nb1/p3.qpg")
        .expect("p3.qpg after re-list");
    assert_eq!(
        kept_after.id, id_new,
        "patched copy must have a strictly newer modifiedTime than older seeded duplicate"
    );
    assert_eq!(kept_after.md5, md5_of(b"updated-via-cache"));
    assert_eq!(
        drive.duplicates(),
        &[("notebooks/nb1/p3.qpg".to_string(), id_old)]
    );
}

#[test]
fn queries_escape_quotes() {
    let tmp = TempDir::new("escape_quotes");
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());

    let root = drive
        .ensure_root("Grimoire's \\ Sync")
        .expect("ensure_root with quote and backslash");
    let path = tmp.write("note.qpg", b"quote-test-data");
    let rel = "notebooks/O'Brien\\notes/p'1.qpg";
    let uploaded = drive.upload(rel, &path, None).expect("upload quoted path");
    assert_eq!(uploaded.md5, md5_of(b"quote-test-data"));

    // Read back via read_small on a fresh Drive (forces folder/file query with escaped quotes).
    let mut drive2 = Drive::new(&fd, test_creds());
    let root2 = drive2
        .ensure_root("Grimoire's \\ Sync")
        .expect("ensure_root2");
    assert_eq!(root2, root);
    let got = drive2.read_small(rel).expect("read_small").expect("some");
    assert_eq!(got, b"quote-test-data");

    // Verify the query string actually escaped `\` and `'`.
    let q_calls: Vec<_> = fd
        .calls()
        .into_iter()
        .filter(|c| c.contains("drive/v3/files?q="))
        .collect();
    assert!(!q_calls.is_empty());
    // In URL-encoded form, `\'` is `%5C%27` and `\\` is `%5C%5C`.
    assert!(
        q_calls.iter().any(|c| c.contains("%5C%27") && c.contains("%5C%5C")),
        "expected escaped quote and backslash in query URLs: {q_calls:?}"
    );
}

#[test]
fn token_never_in_url_or_error_text() {
    let fd = FakeDrive::new();
    let root_id = fd.root_folder_id();
    let creds = test_creds();

    // Prime token, then inject a 500 error whose body echoes access_token, client_secret, and refresh_token.
    let mut drive = Drive::new(&fd, creds.clone());
    let _ = drive.list_tree(&root_id).expect("initial list");
    let access_tok = fd.last_issued_token().expect("token issued");

    let next_call = fd.calls().len() + 1;
    let leaked_body = format!(
        "server error echoing access={access_tok} secret={} refresh={}",
        creds.client_secret, creds.refresh_token
    );
    fd.fail_call_with(next_call, 500, leaked_body);

    let err = drive.list_tree(&root_id).unwrap_err();
    let err_str = format!("{err:?} {err}");
    assert!(
        !err_str.contains(&access_tok),
        "access token leaked into error: {err_str}"
    );
    assert!(
        !err_str.contains(&creds.client_secret),
        "client_secret leaked into error: {err_str}"
    );
    assert!(
        !err_str.contains(&creds.refresh_token),
        "refresh_token leaked into error: {err_str}"
    );
    assert!(err_str.contains("***"));

    // No request URL may ever contain any secret.
    for req in fd.recorded_requests() {
        assert!(!req.url.contains(&access_tok), "access token in URL: {}", req.url);
        assert!(
            !req.url.contains(&creds.client_secret),
            "client_secret in URL: {}",
            req.url
        );
        assert!(
            !req.url.contains(&creds.refresh_token),
            "refresh_token in URL: {}",
            req.url
        );
    }

    // Debug formatting of GoogleCreds must also redact secrets.
    let dbg = format!("{creds:?}");
    assert!(!dbg.contains(&creds.client_secret));
    assert!(!dbg.contains(&creds.refresh_token));
}

#[test]
fn quota_exceeded_maps_to_quota() {
    let tmp = TempDir::new("quota");
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");

    let next = fd.calls().len() + 1;
    fd.fail_call_with(
        next,
        403,
        br#"{"error":{"errors":[{"domain":"usageLimits","reason":"storageQuotaExceeded","message":"The user's Drive storage quota has been exceeded."}],"code":403,"message":"Quota exceeded"}}"#,
    );
    let p = tmp.write("a.qpg", b"hello");
    let err = drive.upload("folders.ini", &p, None).unwrap_err();
    assert_eq!(err, DriveError::Quota);

    // A non-quota 403 maps to DriveError::Http(403, ...).
    let next2 = fd.calls().len() + 1;
    fd.fail_call_with(next2, 403, br#"{"error":{"code":403,"message":"Forbidden"}}"#);
    let err2 = drive.upload("folders.ini", &p, None).unwrap_err();
    assert!(matches!(err2, DriveError::Http(403, _)));
}

#[test]
fn network_and_timeout_map_to_no_network() {
    let fd = FakeDrive::new();
    fd.fail_call_net(1, NetError::NoNetwork);
    let mut drive = Drive::new(&fd, test_creds());
    assert_eq!(
        drive.ensure_root("Grimoire Sync").unwrap_err(),
        DriveError::NoNetwork
    );

    let fd2 = FakeDrive::new();
    fd2.fail_call_net(1, NetError::Timeout);
    let mut drive2 = Drive::new(&fd2, test_creds());
    assert_eq!(
        drive2.ensure_root("Grimoire Sync").unwrap_err(),
        DriveError::NoNetwork
    );
}

#[test]
fn move_to_trash_and_prune_trash() {
    let fd = FakeDrive::new();
    let id = fd.put_file("notebooks/nb1/p1.qpg", b"trashed-page");
    fd.put_file("trash/2026-11-20/notebooks/nb1/old.qpg", b"old");
    fd.put_file("trash/2026-11-26/notebooks/nb1/boundary.qpg", b"boundary");
    fd.put_file("trash/2026-12-20/notebooks/nb1/recent.qpg", b"recent");

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let _tree = drive.list_tree(&root).expect("list_tree");

    drive
        .move_to_trash("notebooks/nb1/p1.qpg", &id, "2026-12-26")
        .expect("move_to_trash");

    // Must NOT be in Google's trash; must be moved under trash/<day>/<rel's dir>.
    assert_eq!(fd.is_google_trashed(&id), Some(false));
    assert!(fd.file("notebooks/nb1/p1.qpg").is_none());
    assert_eq!(
        fd.file("trash/2026-12-26/notebooks/nb1/p1.qpg").as_deref(),
        Some(&b"trashed-page"[..])
    );

    // Prune day folders Drive made more than 30 days before its own clock:
    // 36 days -> deleted; 30 days -> kept (not older than 30); 6 and 0 days -> kept.
    for day in ["2026-11-20", "2026-11-26", "2026-12-20", "2026-12-26"] {
        fd.set_created_time(&format!("trash/{day}"), &format!("{day}T00:00:00.000Z"));
    }
    fd.set_server_time("2026-12-26T00:00:00Z");
    drive.prune_trash(30).expect("prune_trash");
    assert!(!fd.folder_exists("trash/2026-11-20"));
    assert!(fd.folder_exists("trash/2026-11-26"));
    assert!(fd.folder_exists("trash/2026-12-20"));
    assert!(fd.folder_exists("trash/2026-12-26"));
}

#[test]
fn read_small_write_small_and_stat() {
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");

    assert_eq!(drive.read_small("sync.ini").expect("read missing"), None);

    drive
        .write_small("sync.ini", b"sync_version=1\n")
        .expect("write_small create");
    assert_eq!(
        drive.read_small("sync.ini").expect("read created"),
        Some(b"sync_version=1\n".to_vec())
    );

    // Updating via write_small must update in place, not create a duplicate.
    drive
        .write_small("sync.ini", b"sync_version=2\n")
        .expect("write_small update");
    assert_eq!(fd.files_at("sync.ini").len(), 1);
    let id = fd.files_at("sync.ini")[0].clone();
    let st = drive.stat(&id).expect("stat");
    assert_eq!(st.id, id);
    assert_eq!(st.md5, md5_of(b"sync_version=2\n"));
    assert_eq!(st.size, b"sync_version=2\n".len() as u64);
}

#[test]
fn list_tree_paginates_and_excludes_folders() {
    let fd = FakeDrive::new();
    fd.set_page_size(2);
    fd.put_file("a.ini", b"a");
    fd.put_file("b.ini", b"b");
    fd.put_file("c.ini", b"c");
    fd.put_file("notebooks/nb1/p1.qpg", b"1");
    fd.put_file("notebooks/nb1/p2.qpg", b"2");
    fd.put_file("notebooks/nb1/p3.qpg", b"3");
    fd.ensure_folder("notebooks/empty_nb");

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let tree = drive.list_tree(&root).expect("list_tree");

    assert_eq!(tree.len(), 6);
    assert!(!tree.contains_key("notebooks"));
    assert!(!tree.contains_key("notebooks/nb1"));
    assert!(!tree.contains_key("notebooks/empty_nb"));
    assert!(fd.calls().iter().any(|c| c.contains("pageToken=")));
}

#[test]
fn load_creds_parses_google_ini() {
    let tmp = TempDir::new("creds");
    let ini = tmp.write(
        "google.ini",
        b"# comment\n[google]\nclient_id = cid-123\nclient_secret=csec-456\nrefresh_token = rtok-789\n",
    );
    let creds = load_creds(&ini).expect("load_creds");
    assert_eq!(creds.client_id, "cid-123");
    assert_eq!(creds.client_secret, "csec-456");
    assert_eq!(creds.refresh_token, "rtok-789");

    // Missing field returns None.
    let bad = tmp.write("bad.ini", b"client_id=a\nclient_secret=b\n");
    assert!(load_creds(&bad).is_none());

    // Missing file returns None.
    assert!(load_creds(&tmp.path().join("nope.ini")).is_none());
}

#[cfg(unix)]
#[test]
fn curl_http_uses_secret_header_and_body_file_never_argv() {
    let tmp = TempDir::new("curl_http");
    let work_dir = tmp.path().join("work");
    fs::create_dir_all(&work_dir).unwrap();
    let capture_dir = tmp.path().join("cap");
    fs::create_dir_all(&capture_dir).unwrap();

    // A tiny fake curl script that inspects argv, -K config mode/contents, and --data-binary @file mode/contents.
    let script = format!(
        r#"#!/bin/sh
set -eu
CAP="{}"
printf '%s\n' "$@" > "$CAP/argv.txt"
OUT=""
HDR=""
CFG=""
DATA=""
while [ $# -gt 0 ]; do
    case "$1" in
        -o) OUT="$2"; shift 2 ;;
        -D) HDR="$2"; shift 2 ;;
        -K) CFG="$2"; shift 2 ;;
        --data-binary) DATA="$2"; shift 2 ;;
        *) shift ;;
    esac
done
if [ -n "$CFG" ] && [ -f "$CFG" ]; then
    stat -c '%a' "$CFG" > "$CAP/cfg_mode.txt"
    cp "$CFG" "$CAP/cfg.txt"
fi
case "$DATA" in
    @*)
        F="${{DATA#@}}"
        stat -c '%a' "$F" > "$CAP/body_mode.txt"
        cp "$F" "$CAP/body.txt"
        ;;
esac
if [ -n "$HDR" ]; then
    printf 'HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-1023\r\nLocation: https://example.invalid/sess\r\n\r\n' > "$HDR"
fi
if [ -n "$OUT" ]; then
    printf 'resp-payload' > "$OUT"
fi
printf '308'
"#,
        capture_dir.display()
    );
    let fake_curl = tmp.write("fake-curl.sh", script.as_bytes());
    fs::set_permissions(&fake_curl, fs::Permissions::from_mode(0o755)).unwrap();

    let http = CurlHttp {
        curl: fake_curl.to_string_lossy().into_owned(),
        work_dir: work_dir.clone(),
    };
    let secret_body = b"client_secret=MY_TOP_SECRET&refresh_token=MY_REFRESH";
    let bearer_tok = "MY_BEARER_TOKEN_42";
    let resp = http
        .call(&HttpReq {
            method: "POST",
            url: "https://example.invalid/upload".to_string(),
            bearer: Some(bearer_tok),
            headers: vec!["Content-Type: application/x-www-form-urlencoded".to_string()],
            body: HttpBody::Bytes(secret_body),
            out: None,
            timeout_s: 600,
        })
        .expect("CurlHttp::call");

    assert_eq!(resp.status, 308);
    assert_eq!(resp.body, b"resp-payload");
    assert!(resp
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("range") && v == "bytes=0-1023"));
    assert!(resp
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("location") && v == "https://example.invalid/sess"));

    // Neither bearer nor body secret may appear in argv.
    let argv = fs::read_to_string(capture_dir.join("argv.txt")).unwrap();
    assert!(!argv.contains(bearer_tok), "bearer leaked to argv: {argv}");
    assert!(!argv.contains("MY_TOP_SECRET"), "body secret leaked to argv: {argv}");
    assert!(!argv.contains("MY_REFRESH"), "refresh token leaked to argv: {argv}");
    assert!(
        argv.contains("--max-time
600
"),
        "CurlHttp must pass HttpReq::timeout_s to curl --max-time, got argv:
{argv}"
    );

    // Config file and body temp file must both be mode 600 and carry the secrets.
    assert_eq!(
        fs::read_to_string(capture_dir.join("cfg_mode.txt")).unwrap().trim(),
        "600"
    );
    assert!(fs::read_to_string(capture_dir.join("cfg.txt"))
        .unwrap()
        .contains(&format!("Authorization: Bearer {bearer_tok}")));
    assert_eq!(
        fs::read_to_string(capture_dir.join("body_mode.txt")).unwrap().trim(),
        "600"
    );
    assert_eq!(fs::read(capture_dir.join("body.txt")).unwrap(), secret_body);

    // All temp files in work_dir must be removed after the call.
    let leftovers: Vec<_> = fs::read_dir(&work_dir).unwrap().flatten().collect();
    assert!(leftovers.is_empty(), "work_dir must be clean: {leftovers:?}");
}

#[test]
fn token_expiry_within_60s_refreshes_again() {
    let fd = FakeDrive::new();
    fd.set_token_ttl(30); // within the 60s refresh margin
    let root_id = fd.root_folder_id();

    let mut drive = Drive::new(&fd, test_creds());
    let _ = drive.list_tree(&root_id).expect("first list");
    let _ = drive.list_tree(&root_id).expect("second list");

    let token_calls = fd
        .calls()
        .into_iter()
        .filter(|c| c == "POST https://oauth2.googleapis.com/token")
        .count();
    assert_eq!(token_calls, 2, "token with ttl <= 60s must refresh on next call");
}

#[test]
fn error_body_truncated_to_300_bytes_after_scrubbing() {
    let fd = FakeDrive::new();
    let root_id = fd.root_folder_id();
    let creds = test_creds();

    let mut drive = Drive::new(&fd, creds.clone());
    let _ = drive.list_tree(&root_id).expect("prime token");
    let access_tok = fd.last_issued_token().expect("token");

    // Place the secret straddling byte 300.
    let prefix = "x".repeat(290);
    let body = format!("{prefix}{access_tok}trailing-payload-{}", "y".repeat(200));
    let next = fd.calls().len() + 1;
    fd.fail_call_with(next, 502, body);

    let err = drive.list_tree(&root_id).unwrap_err();
    match err {
        DriveError::Http(502, msg) => {
            assert!(msg.len() <= 300, "error message must be <= 300 bytes, got {}", msg.len());
            assert!(!msg.contains(&access_tok), "straddling secret leaked: {msg}");
            assert!(!msg.contains("ya29."), "partial secret prefix leaked: {msg}");
            assert!(msg.contains("***"));
        }
        other => panic!("expected Http(502, _), got {other:?}"),
    }
}


#[test]
fn resumable_308_without_range_restarts_from_zero() {
    let tmp = TempDir::new("resumable_no_range");
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let seed = tmp.write("seed.qpg", b"seed");
    drive
        .upload("notebooks/nb1/seed.qpg", &seed, None)
        .expect("seed");

    let calls_before = fd.calls().len();
    // +1: POST uploadType=resumable
    // +2: PUT chunk 1 (0..8 MiB) -> 308 Range: bytes=0-8388607
    // +3: PUT chunk 2 (8..9 MiB) -> 308 WITHOUT Range (nothing received -> must restart at 0)
    // +4: PUT chunk 1 again (0..8 MiB) -> 308 Range: bytes=0-8388607
    // +5: PUT chunk 2 again (8..9 MiB) -> 200
    fd.set_resumable_no_range(calls_before + 3);

    let large_len = 9 * 1024 * 1024 + 77;
    let large_data: Vec<u8> = (0..large_len).map(|i| ((i * 29 + 11) & 0xff) as u8).collect();
    let large_path = tmp.write("restart.bin", &large_data);

    let rf = drive
        .upload("notebooks/nb1/restart.bin", &large_path, None)
        .expect("upload should restart from 0 after 308 without Range");
    assert_eq!(rf.md5, md5_of(&large_data));
    assert_eq!(rf.size, large_len as u64);
    assert_eq!(fd.file("notebooks/nb1/restart.bin"), Some(large_data));

    let puts: Vec<_> = fd
        .recorded_requests()
        .into_iter()
        .filter(|r| r.method == "PUT")
        .collect();
    assert_eq!(puts.len(), 4, "expected 4 PUTs (chunk1, chunk2->308 no Range, restart chunk1, chunk2): {puts:?}");
    assert!(
        puts[2]
            .headers
            .iter()
            .any(|h| h.starts_with("Content-Range: bytes 0-")),
        "PUT after 308 without Range must restart from byte 0, got {:?}",
        puts[2].headers
    );
}

#[test]
fn resumable_partial_commit_resumes_at_range() {
    let tmp = TempDir::new("resumable_partial");
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let seed = tmp.write("seed.qpg", b"seed");
    drive
        .upload("notebooks/nb1/seed.qpg", &seed, None)
        .expect("seed");

    let calls_before = fd.calls().len();
    let partial_k: usize = 2 * 1024 * 1024;
    // +1: POST uploadType=resumable
    // +2: PUT chunk 1 (0..8 MiB) -> server commits only first 2 MiB, returns 308 Range: bytes=0-2097151
    // +3: PUT chunk 2 (2 MiB..9 MiB+99, which is <= 8 MiB) -> 200
    fd.set_resumable_partial_commit(calls_before + 2, partial_k);

    let large_len = 9 * 1024 * 1024 + 99;
    let large_data: Vec<u8> = (0..large_len).map(|i| ((i * 13 + 5) & 0xff) as u8).collect();
    let large_path = tmp.write("partial.bin", &large_data);

    let rf = drive
        .upload("notebooks/nb1/partial.bin", &large_path, None)
        .expect("upload should resume at partial Range");
    assert_eq!(rf.md5, md5_of(&large_data));
    assert_eq!(rf.size, large_len as u64);
    assert_eq!(fd.file("notebooks/nb1/partial.bin"), Some(large_data));

    let puts: Vec<_> = fd
        .recorded_requests()
        .into_iter()
        .filter(|r| r.method == "PUT")
        .collect();
    assert_eq!(puts.len(), 2, "expected 2 PUTs: {puts:?}");
    let expected_prefix = format!("Content-Range: bytes {partial_k}-");
    assert!(
        puts[1].headers.iter().any(|h| h.starts_with(&expected_prefix)),
        "second PUT must resume at {partial_k}, got {:?}",
        puts[1].headers
    );
}

#[test]
fn resumable_no_progress_gives_up() {
    let tmp = TempDir::new("resumable_no_progress");

    // Case 1: server repeatedly answers 308 without Range -> counts against MAX_RESUMABLE_RETRIES (3) and gives up.
    {
        let fd = FakeDrive::new();
        let mut drive = Drive::new(&fd, test_creds());
        let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
        let seed = tmp.write("seed1.qpg", b"seed");
        drive
            .upload("notebooks/nb1/seed1.qpg", &seed, None)
            .expect("seed");

        let calls_before = fd.calls().len();
        for i in 0..10 {
            fd.set_resumable_no_range(calls_before + 2 + i);
        }

        let large_len = 9 * 1024 * 1024 + 10;
        let large_data = vec![0x42u8; large_len];
        let large_path = tmp.write("stall1.bin", &large_data);

        let err = drive
            .upload("notebooks/nb1/stall1.bin", &large_path, None)
            .unwrap_err();
        assert!(matches!(err, DriveError::Other(_)), "expected error on no-progress 308, got {err:?}");

        let puts: Vec<_> = fd
            .recorded_requests()
            .into_iter()
            .filter(|r| r.method == "PUT")
            .collect();
        // 1 initial attempt + 3 retries = 4 PUTs, all restarting at byte 0.
        assert_eq!(puts.len(), 4, "expected 1 + MAX_RESUMABLE_RETRIES = 4 PUTs, got {}", puts.len());
        for (idx, p) in puts.iter().enumerate() {
            assert!(
                p.headers.iter().any(|h| h.starts_with("Content-Range: bytes 0-")),
                "PUT #{idx} should start at 0, got {:?}",
                p.headers
            );
        }
    }

    // Case 2: chunk 1 makes partial progress (1 MiB), then server stalls returning the same Range -> gives up.
    {
        let fd = FakeDrive::new();
        let mut drive = Drive::new(&fd, test_creds());
        let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
        let seed = tmp.write("seed2.qpg", b"seed");
        drive
            .upload("notebooks/nb1/seed2.qpg", &seed, None)
            .expect("seed");

        let calls_before = fd.calls().len();
        let partial_k = 1024 * 1024;
        fd.set_resumable_partial_commit(calls_before + 2, partial_k);
        for i in 0..10 {
            fd.set_resumable_partial_commit(calls_before + 3 + i, 0);
        }

        let large_len = 9 * 1024 * 1024 + 10;
        let large_data = vec![0x55u8; large_len];
        let large_path = tmp.write("stall2.bin", &large_data);

        let err = drive
            .upload("notebooks/nb1/stall2.bin", &large_path, None)
            .unwrap_err();
        assert!(matches!(err, DriveError::Other(_)), "expected error on stalled Range 308, got {err:?}");

        let puts: Vec<_> = fd
            .recorded_requests()
            .into_iter()
            .filter(|r| r.method == "PUT")
            .collect();
        // 1 progress PUT + (1 initial + 3 retries) stalled PUTs = 5 PUTs total.
        assert_eq!(puts.len(), 5, "expected 5 PUTs (1 partial + 4 stalled), got {}", puts.len());
    }
}

#[test]
fn trash_folder_not_listed_nor_duplicates() {
    let fd = FakeDrive::new();
    let live_id = fd.put_file("notebooks/nb1/live.qpg", b"live-bytes");
    fd.put_file("trash/2026-12-25/notebooks/nb1/old.qpg", b"trashed-one");
    fd.put_duplicate(
        "trash/2026-12-25/notebooks/nb1/dup.qpg",
        b"trashed-dup-1",
        "2026-12-25T10:00:00Z",
    );
    fd.put_duplicate(
        "trash/2026-12-25/notebooks/nb1/dup.qpg",
        b"trashed-dup-2",
        "2026-12-25T11:00:00Z",
    );
    let trash_folder_id = fd.ensure_folder("trash");

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let tree = drive.list_tree(&root).expect("list_tree");

    assert_eq!(tree.len(), 1, "only live files should be listed, got {:?}", tree.keys().collect::<Vec<_>>());
    assert_eq!(tree["notebooks/nb1/live.qpg"].id, live_id);
    assert!(
        drive.duplicates().is_empty(),
        "duplicates() must not include anything under trash/, got {:?}",
        drive.duplicates()
    );
    // Verify list_tree never even queried inside the root trash/ folder.
    let calls = fd.calls();
    assert!(
        !calls.iter().any(|c| c.contains(&trash_folder_id)),
        "list_tree must not descend into root trash/ folder (id={trash_folder_id}), calls: {calls:?}"
    );
}

#[test]
fn upload_committed_but_response_lost_then_retry_does_not_duplicate() {
    let tmp = TempDir::new("lost_resp");
    let fd = FakeDrive::new();
    fd.ensure_folder("notebooks/nb1");

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let _ = drive.list_tree(&root).expect("initial list_tree");

    let calls_before = fd.calls().len();
    // Next call is the multipart POST to create notebooks/nb1/p1.qpg.
    // Server commits the upload, then the response is lost (503).
    fd.fail_call_after_commit(calls_before + 1, 503);

    let v1 = tmp.write("p1_v1.qpg", b"first-upload-bytes");
    let err = drive
        .upload("notebooks/nb1/p1.qpg", &v1, None)
        .unwrap_err();
    assert!(matches!(err, DriveError::Http(503, _)), "expected Http(503), got {err:?}");

    // Server actually committed the file.
    let ids_after_first = fd.files_at("notebooks/nb1/p1.qpg");
    assert_eq!(ids_after_first.len(), 1);
    let committed_id = ids_after_first[0].clone();
    assert_eq!(
        fd.file("notebooks/nb1/p1.qpg").as_deref(),
        Some(&b"first-upload-bytes"[..])
    );

    // Re-list finds the committed file; retrying upload with existing=None must PATCH it, not create a second.
    let tree = drive.list_tree(&root).expect("re-list");
    assert_eq!(tree["notebooks/nb1/p1.qpg"].id, committed_id);

    let calls_before_retry = fd.calls().len();
    let v2 = tmp.write("p1_v2.qpg", b"retry-upload-bytes");
    let rf = drive
        .upload("notebooks/nb1/p1.qpg", &v2, None)
        .expect("retry upload");
    assert_eq!(rf.id, committed_id);
    assert_eq!(fd.files_at("notebooks/nb1/p1.qpg").len(), 1, "must have only one file on Drive");
    assert_eq!(
        fd.file("notebooks/nb1/p1.qpg").as_deref(),
        Some(&b"retry-upload-bytes"[..])
    );

    let retry_calls = &fd.calls()[calls_before_retry..];
    assert!(
        retry_calls.iter().any(|c| c.starts_with("PATCH ")),
        "retry after re-list must PATCH, got {retry_calls:?}"
    );
}

#[test]
fn stale_secret_temp_files_swept() {
    let tmp = TempDir::new("sweep_tmp");
    let work_dir = tmp.path().join("work");
    fs::create_dir_all(&work_dir).unwrap();

    let stale_req = work_dir.join("gsync-req-9999-1.tmp");
    let stale_hdr = work_dir.join("gsync-hdr-9999-2.tmp");
    let stale_out = work_dir.join("gsync-out-9999-3.tmp");
    let keep_other = work_dir.join("other.tmp");
    let keep_txt = work_dir.join("gsync-notes.txt");
    fs::write(&stale_req, b"client_secret=leaked").unwrap();
    fs::write(&stale_hdr, b"headers").unwrap();
    fs::write(&stale_out, b"body").unwrap();
    fs::write(&keep_other, b"keep-other").unwrap();
    fs::write(&keep_txt, b"keep-txt").unwrap();

    // Drive::new sweeps stale gsync-*.tmp files in CurlHttp's work_dir.
    let http = CurlHttp {
        curl: "/nonexistent-curl".to_string(),
        work_dir: work_dir.clone(),
    };
    let _drive = Drive::new(&http, test_creds());

    assert!(!stale_req.exists(), "gsync-req-*.tmp must be swept by Drive::new");
    assert!(!stale_hdr.exists(), "gsync-hdr-*.tmp must be swept by Drive::new");
    assert!(!stale_out.exists(), "gsync-out-*.tmp must be swept by Drive::new");
    assert!(keep_other.exists(), "unrelated .tmp must not be removed");
    assert!(keep_txt.exists(), "non-.tmp file must not be removed");

    // Direct call to sweep_temp also removes stale gsync-*.tmp files and tolerates missing dirs.
    let stale_direct = work_dir.join("gsync-req-42-9.tmp");
    fs::write(&stale_direct, b"secret").unwrap();
    sweep_temp(&work_dir);
    assert!(!stale_direct.exists(), "direct sweep_temp must remove gsync-*.tmp");
    sweep_temp(&tmp.path().join("does-not-exist"));
}

#[test]
fn only_transfers_report_a_timeout_of_their_own() {
    let tmp = TempDir::new("transfer-timeout");
    let fd = FakeDrive::new();
    let dl_id = fd.put_file("notebooks/nb1/existing.qpg", b"download-me");
    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let _ = drive.list_tree(&root).expect("list_tree");
    let small = tmp.write("small.qpg", b"small");
    let large = tmp.write("large.bin", &vec![0x11u8; 6 * 1024 * 1024]);
    let next_times_out = || fd.fail_call_net(fd.calls().len() + 1, NetError::Timeout);

    next_times_out();
    let dl = drive.download(&dl_id, &tmp.path().join("dl.qpg"));
    assert_eq!(dl.unwrap_err(), DriveError::Timeout);
    next_times_out();
    let up = drive.upload("notebooks/nb1/existing.qpg", &small, None);
    assert_eq!(up.unwrap_err(), DriveError::Timeout);
    // The start of a resumable upload.
    next_times_out();
    let up = drive.upload("notebooks/nb1/existing.qpg", &large, None);
    assert_eq!(up.unwrap_err(), DriveError::Timeout);
    // A new folder is looked up first, and that is no transfer.
    next_times_out();
    let up = drive.upload("notebooks/nb9/new.qpg", &small, None);
    assert_eq!(up.unwrap_err(), DriveError::NoNetwork);
    next_times_out();
    assert_eq!(drive.read_small("notebooks/nb1/existing.qpg").unwrap_err(), DriveError::NoNetwork);
    next_times_out();
    assert_eq!(drive.stat(&dl_id).unwrap_err(), DriveError::NoNetwork);
}

#[test]
fn per_call_timeouts_are_set_correctly() {
    let tmp = TempDir::new("timeouts");
    let fd = FakeDrive::new();
    let dl_id = fd.put_file("notebooks/nb1/existing.qpg", b"download-me");

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("ensure_root");
    let _ = drive.list_tree(&root).expect("list_tree");

    // Download -> 600s
    let dl_dest = tmp.path().join("dl.qpg");
    drive.download(&dl_id, &dl_dest).expect("download");

    // Small multipart upload -> 120s
    let small_path = tmp.write("small.qpg", b"small");
    drive
        .upload("notebooks/nb1/small.qpg", &small_path, None)
        .expect("multipart upload");

    // Large resumable upload -> init POST 120s, chunk PUTs 600s, status query PUT 120s
    let calls_before = fd.calls().len();
    fd.fail_call_net(calls_before + 3, NetError::NoNetwork);
    let large_len = 9 * 1024 * 1024 + 17;
    let large_path = tmp.write("large.bin", &vec![0x11u8; large_len]);
    drive
        .upload("notebooks/nb1/large.bin", &large_path, None)
        .expect("resumable upload");

    let reqs = fd.recorded_requests();
    let mut saw_dl = false;
    let mut saw_chunk_put = false;
    let mut saw_status_put = false;
    let mut saw_other = false;

    for r in &reqs {
        let is_download = r.method == "GET" && r.url.contains("alt=media");
        let is_status_query = r.method == "PUT"
            && r.headers
                .iter()
                .any(|h| h.to_ascii_lowercase().contains("bytes */"));
        let is_chunk_put = r.method == "PUT" && !is_status_query;

        if is_download {
            saw_dl = true;
            assert_eq!(r.timeout_s, 600, "download must use 600s timeout: {r:?}");
        } else if is_chunk_put {
            saw_chunk_put = true;
            assert_eq!(r.timeout_s, 600, "upload chunk PUT must use 600s timeout: {r:?}");
        } else {
            if is_status_query {
                saw_status_put = true;
            } else {
                saw_other = true;
            }
            assert_eq!(r.timeout_s, 120, "non-transfer call must use 120s timeout: {r:?}");
        }
    }
    assert!(saw_dl && saw_chunk_put && saw_status_put && saw_other);
}

#[test]
fn http_body_debug_redacts_bytes() {
    let secret = b"SUPER_SECRET_FORM_PAYLOAD";
    let dbg_bytes = format!("{:?}", HttpBody::Bytes(secret));
    assert!(
        dbg_bytes.contains(&secret.len().to_string()),
        "HttpBody::Bytes Debug must print length, got: {dbg_bytes}"
    );
    assert!(
        !dbg_bytes.contains("SUPER_SECRET") && !dbg_bytes.contains("83, 85, 80"),
        "HttpBody::Bytes Debug must not print bytes, got: {dbg_bytes}"
    );
    let dbg_none = format!("{:?}", HttpBody::None);
    assert!(dbg_none.contains("None"));
    let dbg_file = format!("{:?}", HttpBody::File(Path::new("/tmp/x.bin")));
    assert!(dbg_file.contains("x.bin"));
}

#[test]
fn urlencoded_secret_scrubbed() {
    let creds = GoogleCreds {
        client_id: "cid-123".to_string(),
        client_secret: "sec/with+plus=eq&amp".to_string(),
        refresh_token: "1//ref+tok/987=xyz".to_string(),
    };
    let enc_secret = "sec%2Fwith%2Bplus%3Deq%26amp";
    let enc_refresh = "1%2F%2Fref%2Btok%2F987%3Dxyz";

    // 1. Token endpoint error echoing URL-encoded form body.
    let fd = FakeDrive::new();
    fd.set_token_error(
        500,
        format!("bad request: client_secret={enc_secret}&refresh_token={enc_refresh}"),
    );
    let mut drive = Drive::new(&fd, creds.clone());
    let err = drive.ensure_root("Grimoire Sync").unwrap_err();
    let msg = format!("{err:?} {err}");
    assert!(!msg.contains(enc_secret), "URL-encoded client_secret leaked: {msg}");
    assert!(!msg.contains(enc_refresh), "URL-encoded refresh_token leaked: {msg}");
    assert!(!msg.contains("with%2Bplus"), "partial URL-encoded client_secret leaked: {msg}");
    assert!(!msg.contains("ref%2Btok"), "partial URL-encoded refresh_token leaked: {msg}");
    assert!(msg.contains("***"));

    // 2. Drive API error echoing URL-encoded secrets (including lowercase hex percent-encoding).
    let fd2 = FakeDrive::new();
    let root_id = fd2.root_folder_id();
    let mut drive2 = Drive::new(&fd2, creds);
    let _ = drive2.list_tree(&root_id).expect("prime token");
    let next = fd2.calls().len() + 1;
    let enc_secret_lower = "sec%2fwith%2bplus%3deq%26amp";
    fd2.fail_call_with(
        next,
        502,
        format!("upstream echo: s={enc_secret} sl={enc_secret_lower} r={enc_refresh}"),
    );
    let err2 = drive2.list_tree(&root_id).unwrap_err();
    let msg2 = format!("{err2:?} {err2}");
    assert!(!msg2.contains(enc_secret), "URL-encoded client_secret leaked: {msg2}");
    assert!(!msg2.contains(enc_secret_lower), "lowercase URL-encoded client_secret leaked: {msg2}");
    assert!(!msg2.contains(enc_refresh), "URL-encoded refresh_token leaked: {msg2}");
    assert!(msg2.contains("***"));
}

#[test]
fn stat_meta_reports_parents_and_trashed_and_forget_file_creates_new() {
    let tmp = TempDir::new("stat_meta");
    let fd = FakeDrive::new();
    let id = fd.put_file("notebooks/nb1/p1.qpg", b"v1");
    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("root");
    let tree = drive.list_tree(&root).expect("list_tree");
    assert_eq!(tree.get("notebooks/nb1/p1.qpg").map(|f| f.id.as_str()), Some(id.as_str()));

    let listed_parent = drive
        .listed_parent("notebooks/nb1/p1.qpg")
        .expect("listed_parent")
        .to_string();
    let meta = drive.stat_meta(&id).expect("stat_meta live");
    assert!(!meta.trashed);
    assert!(meta.parents.iter().any(|p| p == &listed_parent));

    // Move into Drive trash after listing -> stat_meta sees a different parent.
    fd.move_to_trash_after_next_list("notebooks/nb1/p1.qpg", "2026-12-26");
    let _ = drive.list_tree(&root).expect("relist");
    let moved_meta = drive.stat_meta(&id).expect("stat_meta moved");
    assert!(!moved_meta.trashed);
    assert!(!moved_meta.parents.iter().any(|p| p == &listed_parent));

    // After forget_file, upload(rel, _, None) creates a new live file instead of updating old id.
    drive.forget_file("notebooks/nb1/p1.qpg");
    assert_eq!(drive.listed_parent("notebooks/nb1/p1.qpg"), None);
    let src_file = tmp.path().join("p1.qpg");
    fs::write(&src_file, b"v2").unwrap();
    let new_rf = drive
        .upload("notebooks/nb1/p1.qpg", &src_file, None)
        .expect("upload new");
    assert_ne!(new_rf.id, id);
    assert_eq!(fd.file("notebooks/nb1/p1.qpg").as_deref(), Some(&b"v2"[..]));
    assert_eq!(
        fd.file("trash/2026-12-26/notebooks/nb1/p1.qpg").as_deref(),
        Some(&b"v1"[..])
    );

    // Google-trashed file reports trashed=true via stat_meta.
    fd.google_trash_after_next_list("notebooks/nb1/p1.qpg");
    let _ = drive.list_tree(&root).expect("relist2");
    let trashed_meta = drive.stat_meta(&new_rf.id).expect("stat_meta trashed");
    assert!(trashed_meta.trashed);
}

#[test]
fn root_tie_broken_by_id() {
    let drive_fake = FakeDrive::new();
    let first = drive_fake.put_duplicate_root("2026-01-01T00:00:00Z");
    let second = drive_fake.put_duplicate_root("2026-01-01T00:00:00Z");
    assert!(first < second);

    let mut drive = Drive::new(&drive_fake, test_creds());
    assert_eq!(drive.ensure_root("Grimoire Sync").expect("ensure_root"), first);
}

#[test]
fn changes_api_start_token_pagination_and_expiry() {
    let fd = FakeDrive::new();
    let mut drive = Drive::new(&fd, test_creds());
    let _root = drive.ensure_root("Grimoire Sync").expect("ensure_root");

    let tok1 = drive.get_start_page_token().expect("start token");
    assert!(!tok1.is_empty());

    // No changes since tok1.
    let cl0 = drive.list_changes(&tok1).expect("empty changes");
    assert!(cl0.changes.is_empty());
    assert_eq!(cl0.new_start_page_token, tok1);

    // Mutate several files and force pagination (page_size=2).
    let id1 = fd.put_file("notebooks/nb1/p1.qpg", b"v1");
    let id2 = fd.put_file("notebooks/nb1/p2.qpg", b"v2");
    let id3 = fd.put_file("folders.ini", b"Work\n");
    fd.google_trash(&id2);
    fd.set_page_size(2);

    let cl1 = drive.list_changes(&tok1).expect("paginated changes");
    assert!(cl1.changes.len() >= 4, "expected paginated changes, got {}", cl1.changes.len());
    assert_ne!(cl1.new_start_page_token, tok1);
    assert!(cl1.changes.iter().any(|c| c.file_id == id1 && !c.removed));
    assert!(cl1.changes.iter().any(|c| {
        c.file_id == id2 && c.file.as_ref().is_some_and(|f| f.trashed)
    }));
    assert!(cl1.changes.iter().any(|c| c.file_id == id3));

    // Following up from new_start_page_token returns empty.
    let cl2 = drive
        .list_changes(&cl1.new_start_page_token)
        .expect("caught up");
    assert!(cl2.changes.is_empty());

    // Expiring tokens returns HTTP 410.
    fd.expire_changes_tokens();
    let err = drive.list_changes(&tok1).unwrap_err();
    assert!(matches!(err, DriveError::Http(410, _)), "expected 410, got {err:?}");
}

#[test]
fn list_tree_parallel_matches_serial_and_overlaps_requests() {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;
    use std::time::Duration;

    struct OverlapHttp<'a> {
        inner: &'a FakeDrive,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
    }
    impl Http for OverlapHttp<'_> {
        fn call(&self, r: &HttpReq) -> Result<HttpResp, NetError> {
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
            if r.url.contains("/drive/v3/files?q=") {
                std::thread::sleep(Duration::from_millis(25));
            }
            let res = self.inner.call(r);
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            res
        }
    }

    let fd = FakeDrive::new();
    for i in 1..=6 {
        fd.put_file(&format!("notebooks/nb{i}/notebook.ini"), format!("name=NB {i}\n").as_bytes());
        fd.put_file(&format!("notebooks/nb{i}/p1.qpg"), format!("page-{i}").as_bytes());
        fd.put_file(&format!("notebooks/nb{i}/bg/001.png"), b"png");
    }
    fd.put_duplicate("notebooks/nb1/p1.qpg", b"newer-dup", "2026-12-27T00:00:00Z");

    let mut serial_drive = Drive::new(&fd, test_creds());
    let root = serial_drive.ensure_root("Grimoire Sync").expect("root");
    let serial_tree = serial_drive.list_tree(&root).expect("serial list_tree");
    let serial_dups = serial_drive.duplicates().to_vec();

    let http = OverlapHttp {
        inner: &fd,
        in_flight: AtomicUsize::new(0),
        max_in_flight: AtomicUsize::new(0),
    };
    let mut par_drive = Drive::new(&http, test_creds());
    let root2 = par_drive.ensure_root("Grimoire Sync").expect("root2");
    let events: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
    let cb = |done: u32, total: u32| {
        events.lock().unwrap().push((done, total));
    };
    let par_tree = par_drive
        .list_tree_ex(&root2, 4, Some(&cb))
        .expect("parallel list_tree_ex");

    assert_eq!(par_tree, serial_tree);
    assert_eq!(par_drive.duplicates(), serial_dups.as_slice());
    assert!(
        http.max_in_flight.load(Ordering::SeqCst) > 1,
        "expected concurrent folder listing requests"
    );

    let evs = events.into_inner().unwrap();
    assert!(!evs.is_empty());
    let mut prev_done = 0;
    for &(done, total) in &evs {
        assert!(done >= prev_done, "done must be non-decreasing: {evs:?}");
        assert!(done <= total, "done must not exceed total: {evs:?}");
        prev_done = done;
    }
    let last = *evs.last().unwrap();
    assert_eq!(last.0, last.1, "final folder progress must reach done == total: {evs:?}");
}

#[test]
fn list_tree_parallel_401_refreshes_once_and_retries() {
    let fd = FakeDrive::new();
    for i in 1..=4 {
        fd.put_file(&format!("notebooks/nb{i}/p1.qpg"), b"data");
    }

    let mut drive = Drive::new(&fd, test_creds());
    let root = drive.ensure_root("Grimoire Sync").expect("root");
    // Next calls during list_tree_ex:
    // +1: list root (serial, 1 item)
    // +2: list notebooks (serial, 1 item)
    // +3..+6: parallel list of nb1..nb4 -> inject 401 on +4!
    let base = fd.calls().len();
    fd.fail_call(base + 4, 401);

    let tree = drive
        .list_tree_ex(&root, 4, None)
        .expect("parallel 401 should refresh and retry");
    assert_eq!(tree.len(), 4);

    let token_calls = fd
        .calls()
        .iter()
        .filter(|c| c.starts_with("POST https://oauth2.googleapis.com/token"))
        .count();
    assert_eq!(token_calls, 2, "expected initial token + exactly one refresh");
}


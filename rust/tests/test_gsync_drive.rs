#[path = "support/fake_drive.rs"]
mod fake_drive;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fake_drive::FakeDrive;
use grimoire::gsync_drive::{load_creds, Drive, DriveError, GoogleCreds};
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

    // Prune trash older than 30 days as of 2026-12-26:
    // 2026-11-20 is 36 days old -> deleted
    // 2026-11-26 is 30 days old -> kept (not older than 30)
    // 2026-12-20 is 6 days old -> kept
    // 2026-12-26 is 0 days old -> kept
    drive.prune_trash("2026-12-26", 30).expect("prune_trash");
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

use grimoire::gsync_run::WriteGate;
#[path = "support/fake_drive.rs"]
mod fake_drive;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fake_drive::FakeDrive;
use grimoire::bgjob::{bg_kind_count, bg_pending, BgKind};
use grimoire::drivesync_job::{
    drivesync_job_run, drivesync_note_open_at, drivesync_try_run_lock, FileLockGate,
    DRIVESYNC_EXIT_ALREADY_RUNNING,
    drivesync_decode_arg, drivesync_due, drivesync_encode_arg, drivesync_mark_busy,
    drivesync_offered, drivesync_parse_phone_payload, drivesync_phone_payload, drivesync_read_busy,
    drivesync_read_last, drivesync_result_message, drivesync_run_with, drivesync_tick_step,
    drivesync_write_last, DriveSyncGate, DriveSyncStep, DriveSyncToastState, LastSync,
    DRIVESYNC_INTERVAL_S, DRIVESYNC_STATUS_WAIT_MS,
};
use grimoire::drivesync_sheet::{
    drivesync_counts_line, drivesync_error_line, drivesync_relative_time,
};
use grimoire::gsync_drive::{DriveError, GoogleCreds};
use grimoire::net_curl::NetError;
use grimoire::qr::ui_qr_modules;

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "grimoire-drivesync-test-{}-{}-{n}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(path, bytes).expect("write file");
}

fn write_google_ini(sync_dir: &Path, creds: &GoogleCreds) {
    let body = format!(
        "client_id={}\nclient_secret={}\nrefresh_token={}\n",
        creds.client_id, creds.client_secret, creds.refresh_token
    );
    write_file(&sync_dir.join("google.ini"), body.as_bytes());
}

fn sample_creds() -> GoogleCreds {
    GoogleCreds {
        client_id: concat!("cid-123.apps", ".googleuserc", "ontent.com").to_string(),
        client_secret: "csec-xyz".to_string(),
        refresh_token: concat!("1//rtok-abc").to_string(),
    }
}

#[test]
fn due_every_15_min_with_wifi_only() {
    assert_eq!(DRIVESYNC_INTERVAL_S, 15 * 60);

    // Cadence: never due while a sync job is already queued/running.
    assert!(!drivesync_due(10_000, None, false, true));
    assert!(!drivesync_due(10_000, None, true, true));

    // Never synced before -> due immediately.
    assert!(drivesync_due(10_000, None, false, false));

    // Synced recently -> wait full 15 minutes.
    assert!(!drivesync_due(10_000, Some(10_000), false, false));
    assert!(!drivesync_due(10_899, Some(10_000), false, false));
    assert!(drivesync_due(10_900, Some(10_000), false, false));
    assert!(drivesync_due(12_000, Some(10_000), false, false));

    // Clock went backward -> counts as due.
    assert!(drivesync_due(9_000, Some(10_000), false, false));

    // Wi-Fi gate: asks status only when due, never turns Wi-Fi on, queues only when connected.
    assert_eq!(
        drivesync_tick_step(false, DriveSyncGate::Idle, false, Some(true), 100),
        DriveSyncStep::Wait
    );
    assert_eq!(
        drivesync_tick_step(true, DriveSyncGate::Idle, false, None, 100),
        DriveSyncStep::AskStatus
    );
    // Waiting while wifi helper is still running within timeout.
    assert_eq!(
        drivesync_tick_step(true, DriveSyncGate::Asked(100), true, None, 100 + DRIVESYNC_STATUS_WAIT_MS - 1),
        DriveSyncStep::Wait
    );
    // Timed out while wifi helper still busy -> Skip.
    assert_eq!(
        drivesync_tick_step(true, DriveSyncGate::Asked(100), true, None, 100 + DRIVESYNC_STATUS_WAIT_MS),
        DriveSyncStep::Skip
    );
    // Helper done, Wi-Fi connected -> Queue.
    assert_eq!(
        drivesync_tick_step(true, DriveSyncGate::Asked(100), false, Some(true), 250),
        DriveSyncStep::Queue
    );
    // Helper done, Wi-Fi offline or unknown -> Skip (never turn Wi-Fi on).
    assert_eq!(
        drivesync_tick_step(true, DriveSyncGate::Asked(100), false, Some(false), 250),
        DriveSyncStep::Skip
    );
    assert_eq!(
        drivesync_tick_step(true, DriveSyncGate::Asked(100), false, None, 250),
        DriveSyncStep::Skip
    );
}

#[test]
fn queued_on_notebook_close() {
    // Even if last sync was 5 seconds ago, closing a notebook makes sync due immediately.
    assert!(!drivesync_due(10_005, Some(10_000), false, false));
    assert!(drivesync_due(10_005, Some(10_000), true, false));
    // Still blocked while a sync is already running.
    assert!(!drivesync_due(10_005, Some(10_000), true, true));

    // Verify busy file is cleared on notebook close.
    let tmp = TempDir::new("close");
    let sync_dir = tmp.path().join("sync");
    fs::create_dir_all(&sync_dir).unwrap();
    drivesync_mark_busy(&sync_dir, Some("nb-open-1"));
    assert_eq!(drivesync_read_busy(&sync_dir), vec!["nb-open-1".to_string()]);
    drivesync_mark_busy(&sync_dir, None);
    assert!(drivesync_read_busy(&sync_dir).is_empty());

    // Sanity: no stray DriveSync job running/pending in test process.
    assert_eq!(bg_kind_count(BgKind::DriveSync), 0);
    assert!(!bg_pending(BgKind::DriveSync, "auto"));
}

#[test]
fn failed_run_waits_for_next_slot() {
    let tmp = TempDir::new("failed-slot");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());

    let drive = FakeDrive::new();
    drive.fail_call_net(1, NetError::NoNetwork);

    let failed_at: i64 = 1_766_790_000;
    let last = drivesync_run_with(&drive, root, &sync_dir, &[], failed_at);
    assert_eq!(last.error, "NoNetwork");
    assert_eq!(last.time, failed_at);

    // Persisted atomically to last.ini.
    let loaded = drivesync_read_last(&sync_dir).expect("last.ini written");
    assert_eq!(loaded, last);
    assert!(!sync_dir.join("last.ini.tmp").exists());

    // Next due is 15 minutes later — no immediate retry.
    assert!(!drivesync_due(failed_at + 1, Some(loaded.time), false, false));
    assert!(!drivesync_due(failed_at + 60, Some(loaded.time), false, false));
    assert!(!drivesync_due(failed_at + DRIVESYNC_INTERVAL_S - 1, Some(loaded.time), false, false));
    assert!(drivesync_due(failed_at + DRIVESYNC_INTERVAL_S, Some(loaded.time), false, false));
}

#[test]
fn open_notebook_passed_as_busy() {
    // 1. Job argument encoding/decoding preserves sync_dir and busy notebook id.
    let encoded = drivesync_encode_arg(Path::new("/mnt/us/grimoire-bridge/grimoire/sync"), Some("20261226-101112-abcd"));
    let (dir, busy) = drivesync_decode_arg(&encoded);
    assert_eq!(dir, Path::new("/mnt/us/grimoire-bridge/grimoire/sync"));
    assert_eq!(busy.as_deref(), Some("20261226-101112-abcd"));

    let plain = drivesync_encode_arg(Path::new("/mnt/us/grimoire-bridge/grimoire/sync"), None);
    let (dir2, busy2) = drivesync_decode_arg(&plain);
    assert_eq!(dir2, Path::new("/mnt/us/grimoire-bridge/grimoire/sync"));
    assert_eq!(busy2, None);

    // 2. End-to-end sync run with busy notebook skips the open notebook and syncs the closed one.
    let tmp = TempDir::new("busy-nb");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());

    // Local open notebook nb-open has local content; remote has conflicting different content.
    write_file(&root.join("notebooks/nb-open/notebook.ini"), b"name=Open Local\npages=1\nnext_page_id=2\n");
    write_file(&root.join("notebooks/nb-closed/notebook.ini"), b"name=Closed Local\npages=1\nnext_page_id=2\n");

    let drive = FakeDrive::new();
    drive.put_file("sync.ini", b"sync_version=1\n");
    drive.put_file("notebooks/nb-open/notebook.ini", b"name=Open Remote\npages=1\nnext_page_id=2\n");
    drive.put_file("notebooks/nb-remote/notebook.ini", b"name=From Phone\npages=1\nnext_page_id=2\n");

    let busy_list = vec!["nb-open".to_string()];
    let last = drivesync_run_with(&drive, root, &sync_dir, &busy_list, 1_766_790_100);
    assert_eq!(last.error, "");
    assert!(!last.needs_update);
    assert_eq!(last.skipped_busy, 1);
    assert!(last.uploaded >= 1, "closed local notebook should upload");
    assert!(last.downloaded >= 1, "remote notebook should download");

    // Open notebook on disk was NOT overwritten.
    let open_ini = fs::read_to_string(root.join("notebooks/nb-open/notebook.ini")).unwrap();
    assert!(open_ini.contains("Open Local"));
    assert!(!open_ini.contains("Open Remote"));

    // Remote notebook arrived locally.
    let remote_ini = fs::read_to_string(root.join("notebooks/nb-remote/notebook.ini")).unwrap();
    assert!(remote_ini.contains("From Phone"));
}

#[test]
fn phone_payload_roundtrips() {
    let tmp = TempDir::new("qr-payload");
    let sync_dir = tmp.path().join("sync");
    fs::create_dir_all(&sync_dir).unwrap();

    // Missing google.ini -> None.
    assert_eq!(drivesync_phone_payload(&sync_dir), None);

    // 1. Short google.ini -> full INI payload fits ui_qr and roundtrips.
    let creds = sample_creds();
    write_google_ini(&sync_dir, &creds);
    let payload = drivesync_phone_payload(&sync_dir).expect("payload produced");
    assert!(payload.starts_with("grimoire-sync:1:"));
    assert!(ui_qr_modules(&payload) > 0, "short payload fits ui_qr");
    assert_eq!(drivesync_parse_phone_payload(&payload), Some(creds.clone()));

    // 2. Verbose google.ini (with comments pushing raw INI past QR v10 capacity) ->
    //    automatically switches to compact 3-line payload that fits ui_qr and roundtrips!
    let verbose = format!(
        "# Lots of comments explaining how Google OAuth credentials work on Kindle\n\
         # {}\n\
         [google]\n\
         client_id={}\n\
         client_secret={}\n\
         refresh_token={}\n",
        "comment-padding-".repeat(12),
        creds.client_id,
        creds.client_secret,
        creds.refresh_token
    );
    write_file(&sync_dir.join("google.ini"), verbose.as_bytes());
    let compact_payload = drivesync_phone_payload(&sync_dir).expect("compact payload produced");
    assert!(compact_payload.starts_with("grimoire-sync:1:"));
    assert!(ui_qr_modules(&compact_payload) > 0, "compact payload fits ui_qr");
    assert!(compact_payload.len() < verbose.len(), "used compact form instead of comments");
    assert_eq!(drivesync_parse_phone_payload(&compact_payload), Some(creds));

    // Invalid payloads rejected.
    assert_eq!(drivesync_parse_phone_payload("wrong-prefix:abc"), None);
    assert_eq!(drivesync_parse_phone_payload("grimoire-sync:1:!!!not-base64!!!"), None);
    assert_eq!(drivesync_parse_phone_payload("grimoire-sync:1:"), None);
}

#[test]
fn last_ini_roundtrip_and_toasts() {
    let tmp = TempDir::new("last-ini");
    let sync_dir = tmp.path().join("sync");
    fs::create_dir_all(&sync_dir).unwrap();

    assert!(!drivesync_offered(&sync_dir));
    write_google_ini(&sync_dir, &sample_creds());
    assert!(drivesync_offered(&sync_dir));

    let sample = LastSync {
        time: 1_766_790_555,
        uploaded: 3,
        downloaded: 2,
        merged: 1,
        conflicts: 2,
        trashed: 1,
        skipped_busy: 1,
        deferred_big: 0,
        error: "Quota".to_string(),
        needs_update: true,
    };
    assert_eq!(drivesync_write_last(&sync_dir, &sample), 0);
    assert_eq!(drivesync_read_last(&sync_dir), Some(sample));

    // Toast rules:
    let mut ts = DriveSyncToastState::default();

    // Auto clean sync -> no toast.
    let ok = LastSync { time: 100, uploaded: 2, ..Default::default() };
    assert_eq!(drivesync_result_message(&ok, false, &mut ts), None);
    // Manual clean sync -> toast.
    assert!(drivesync_result_message(&ok, true, &mut ts).is_some());

    // Auto transient error -> no toast; manual -> toast.
    let net_err = LastSync { time: 200, error: "NoNetwork".into(), ..Default::default() };
    assert_eq!(drivesync_result_message(&net_err, false, &mut ts), None);
    assert!(drivesync_result_message(&net_err, true, &mut ts).is_some());

    // Conflicts -> toast even on auto run.
    let conf1 = LastSync { time: 300, conflicts: 1, ..Default::default() };
    let m1 = drivesync_result_message(&conf1, false, &mut ts).expect("conflict toast");
    assert!(m1.contains("1"));
    let conf2 = LastSync { time: 301, conflicts: 2, ..Default::default() };
    let m2 = drivesync_result_message(&conf2, false, &mut ts).expect("conflict toast");
    assert!(m2.contains("2"));

    // NeedsSignIn -> toasted once per state change on auto runs, always on manual.
    let signin = LastSync { time: 400, error: "NeedsSignIn".into(), ..Default::default() };
    assert!(drivesync_result_message(&signin, false, &mut ts).is_some());
    assert_eq!(drivesync_result_message(&signin, false, &mut ts), None);
    assert!(drivesync_result_message(&signin, true, &mut ts).is_some());
    // Recovery resets the state change gate.
    assert_eq!(drivesync_result_message(&ok, false, &mut ts), None);
    assert!(drivesync_result_message(&signin, false, &mut ts).is_some());

    // needs_update -> toasted once per state change on auto runs.
    let upd = LastSync { time: 500, needs_update: true, ..Default::default() };
    assert!(drivesync_result_message(&upd, false, &mut ts).is_some());
    assert_eq!(drivesync_result_message(&upd, false, &mut ts), None);
    assert_eq!(drivesync_result_message(&ok, false, &mut ts), None);
    assert!(drivesync_result_message(&upd, false, &mut ts).is_some());

    // Sheet text helpers.
    let now = 1_000_000;
    assert!(drivesync_relative_time(0, now).contains("never"));
    assert!(drivesync_relative_time(now - 30, now).contains("just now"));
    assert!(drivesync_relative_time(now - 300, now).contains("5"));
    assert!(drivesync_relative_time(now - 7200, now).contains("2"));
    assert!(drivesync_relative_time(now - 172_800, now).contains("2"));
    assert!(!drivesync_counts_line(&ok).is_empty());
    assert!(drivesync_error_line(&signin).is_some());
    assert!(drivesync_error_line(&upd).is_some());
    assert!(drivesync_error_line(&ok).is_none());
    let _ = DriveError::NoNetwork;
}


#[test]
fn file_lock_gate_respects_marker() {
    let tmp = TempDir::new("flock-gate");
    let sync_dir = tmp.path().join("sync");
    fs::create_dir_all(&sync_dir).unwrap();
    let gate = FileLockGate::new(&sync_dir);

    assert!(!gate.is_busy("nb1"));
    let mut ran = false;
    assert_eq!(gate.write("nb1", &mut || { ran = true; Ok(()) }).unwrap(), true);
    assert!(ran);

    drivesync_mark_busy(&sync_dir, Some("nb1"));
    assert!(gate.is_busy("nb1"));
    assert!(!gate.is_busy("nb2"));

    let mut ran_busy = false;
    assert_eq!(gate.write("nb1", &mut || { ran_busy = true; Ok(()) }).unwrap(), false);
    assert!(!ran_busy, "commit must not run for busy notebook");

    let mut ran_other = false;
    assert_eq!(gate.write("nb2", &mut || { ran_other = true; Ok(()) }).unwrap(), true);
    assert!(ran_other, "other notebook must still commit");

    drivesync_mark_busy(&sync_dir, None);
    assert!(!gate.is_busy("nb1"));
    let mut ran_after = false;
    assert_eq!(gate.write("nb1", &mut || { ran_after = true; Ok(()) }).unwrap(), true);
    assert!(ran_after);
}

#[test]
fn note_open_waits_for_lock() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let tmp = TempDir::new("note-open-wait");
    let sync_dir = tmp.path().join("sync");
    write_google_ini(&sync_dir, &sample_creds());

    let entered = Arc::new(AtomicBool::new(false));
    let still_holding = Arc::new(AtomicBool::new(false));
    let e2 = Arc::clone(&entered);
    let h2 = Arc::clone(&still_holding);
    let sd2 = sync_dir.clone();

    let worker = std::thread::spawn(move || {
        let gate = FileLockGate::new(&sd2);
        let ok = gate
            .write("nb1", &mut || {
                h2.store(true, Ordering::SeqCst);
                e2.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(220));
                h2.store(false, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        assert!(ok, "in-flight commit before marker must finish");
    });

    while !entered.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let t0 = Instant::now();
    let acquired = drivesync_note_open_at(&sync_dir, "nb1", Duration::from_secs(5));
    let elapsed = t0.elapsed();
    assert!(acquired, "note_open must acquire nb.lock after holder releases");
    assert!(
        !still_holding.load(Ordering::SeqCst),
        "note_open must not return while commit still holds nb.lock"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "expected note_open to wait for holder, elapsed={elapsed:?}"
    );
    worker.join().unwrap();

    // Marker is written and blocks any further writes for nb1.
    assert_eq!(drivesync_read_busy(&sync_dir), vec!["nb1".to_string()]);
    let gate = FileLockGate::new(&sync_dir);
    let mut ran = false;
    assert_eq!(gate.write("nb1", &mut || { ran = true; Ok(()) }).unwrap(), false);
    assert!(!ran);

    // Timeout path: returns false when lock stays held past timeout, but still marks busy.
    drivesync_mark_busy(&sync_dir, None);
    let entered2 = Arc::new(AtomicBool::new(false));
    let e3 = Arc::clone(&entered2);
    let sd3 = sync_dir.clone();
    let holder = std::thread::spawn(move || {
        let gate = FileLockGate::new(&sd3);
        let _ = gate.write("nb2", &mut || {
            e3.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(250));
            Ok(())
        });
    });
    while !entered2.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let got_timeout = drivesync_note_open_at(&sync_dir, "nb2", Duration::from_millis(60));
    assert!(!got_timeout, "expected timeout when lock held longer than deadline");
    assert_eq!(drivesync_read_busy(&sync_dir), vec!["nb2".to_string()]);
    holder.join().unwrap();
}

#[test]
fn second_run_exits_when_run_lock_held() {
    let tmp = TempDir::new("run-lock");
    let sync_dir = tmp.path().join("sync");
    write_google_ini(&sync_dir, &sample_creds());

    let prev = LastSync {
        time: 12_345,
        uploaded: 7,
        ..Default::default()
    };
    assert_eq!(drivesync_write_last(&sync_dir, &prev), 0);

    let guard = drivesync_try_run_lock(&sync_dir)
        .expect("run.lock io")
        .expect("first run.lock must succeed");

    let rc = drivesync_job_run("manual", &sync_dir.to_string_lossy());
    assert_eq!(rc, DRIVESYNC_EXIT_ALREADY_RUNNING);
    assert_eq!(
        drivesync_read_last(&sync_dir),
        Some(prev),
        "second run must not overwrite last.ini"
    );
    assert!(
        !sync_dir.join("state").exists(),
        "second run must not write sync state"
    );

    drop(guard);
    let guard2 = drivesync_try_run_lock(&sync_dir)
        .expect("run.lock io after drop")
        .expect("run.lock must be acquirable after release");
    drop(guard2);
}

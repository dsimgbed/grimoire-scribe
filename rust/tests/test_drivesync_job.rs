use grimoire::gsync_run::WriteGate;
#[path = "support/fake_drive.rs"]
mod fake_drive;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fake_drive::FakeDrive;
use std::sync::{Mutex, MutexGuard};

use grimoire::app::App;
use grimoire::bgjob::{
    bg_job_paths, bg_kind_count, bg_last_exit, bg_pending, bg_poll_job, BgKind,
};
use grimoire::canvas::{canvas_free, canvas_init, Canvas};
use grimoire::drivesync_job::{
    drivesync_decode_arg, drivesync_due, drivesync_encode_arg, drivesync_job_finished,
    drivesync_job_run, drivesync_manual, drivesync_mark_busy, drivesync_note_open_at,
    drivesync_notebook_name, drivesync_offered, drivesync_on_notebook_close,
    drivesync_parse_phone_payload, drivesync_phone_payload, drivesync_read_busy,
    drivesync_read_last, drivesync_record_job_start, drivesync_reset_ui_for_test,
    drivesync_result_message, drivesync_run_with, drivesync_tick, drivesync_tick_step,
    drivesync_set_last_start_for_test, drivesync_try_run_lock, drivesync_write_last,
    DriveSyncGate, DriveSyncStep, DriveSyncToastState, FileLockGate, LastSync,
    DRIVESYNC_CLOSE_DEBOUNCE_S, DRIVESYNC_EXIT_ALREADY_RUNNING, DRIVESYNC_INTERVAL_S,
    DRIVESYNC_STATUS_WAIT_MS,
};
use grimoire::drivesync_sheet::{
    drivesync_counts_line, drivesync_deferred_line, drivesync_draw_qr, drivesync_error_line,
    drivesync_qr_matches, drivesync_relative_time,
};
use grimoire::editor::editor_set_open_for_test;
use grimoire::prelude::{rect_contains, rect_is_empty, Rect};
use grimoire::util::wall_time;
use grimoire::wifi::{wifi_free, wifi_init, wifi_tick};

/// Serializes tests that mutate process-global bgjob/wifi/env state.
static GLOBAL_LOCK: Mutex<()> = Mutex::new(());

struct GlobalTestGuard {
    _lock: MutexGuard<'static, ()>,
}

impl GlobalTestGuard {
    fn acquire() -> Self {
        let lock = GLOBAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Self::drain_drivesync();
        drivesync_reset_ui_for_test();
        Self { _lock: lock }
    }

    fn drain_drivesync() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while bg_kind_count(BgKind::DriveSync) > 0 && std::time::Instant::now() < deadline {
            let mut done = -1;
            let _ = bg_poll_job(Some(&mut done), None);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

impl Drop for GlobalTestGuard {
    fn drop(&mut self) {
        Self::drain_drivesync();
        wifi_free();
        std::env::remove_var("GRIMOIRE_SYNC_DIR");
        std::env::remove_var("GRIMOIRE_SYNC_CURL");
        drivesync_reset_ui_for_test();
    }
}

fn write_connected_wifi_helper(dir: &Path) -> PathBuf {
    let p = dir.join("wifi-helper.sh");
    fs::write(&p, "printf 'wireless=1\nenabled=1\nconnected=1\n'
").unwrap();
    p
}

fn poll_until_queued(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while bg_kind_count(BgKind::DriveSync) == 0 && std::time::Instant::now() < deadline {
        wifi_tick();
        drivesync_tick(app);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn wait_reap_drivesync() -> i32 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while bg_kind_count(BgKind::DriveSync) > 0 && std::time::Instant::now() < deadline {
        let mut done = -1;
        let _ = bg_poll_job(Some(&mut done), None);
        if done == BgKind::DriveSync as i32 {
            return bg_last_exit();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    bg_last_exit()
}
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
    assert!(!drivesync_due(10_000, None, None, false, true));
    assert!(!drivesync_due(10_000, None, None, true, true));

    // Never synced before -> due immediately.
    assert!(drivesync_due(10_000, None, None, false, false));

    // Synced recently -> wait full 15 minutes.
    assert!(!drivesync_due(10_000, Some(10_000), Some(10_000), false, false));
    assert!(!drivesync_due(10_899, Some(10_000), Some(10_000), false, false));
    assert!(drivesync_due(10_900, Some(10_000), Some(10_000), false, false));
    assert!(drivesync_due(12_000, Some(10_000), Some(10_000), false, false));

    // Clock went backward -> counts as due.
    assert!(drivesync_due(9_000, Some(10_000), Some(10_000), false, false));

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
    let _g = GlobalTestGuard::acquire();
    // Closing a notebook makes sync due long before the 15 minutes are up.
    assert!(!drivesync_due(10_200, Some(10_000), Some(10_000), false, false));
    assert!(drivesync_due(10_200, Some(10_000), Some(10_000), true, false));
    // Still blocked while a sync is already running.
    assert!(!drivesync_due(10_200, Some(10_000), Some(10_000), true, true));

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
fn close_triggered_runs_are_debounced() {
    let _g = GlobalTestGuard::acquire();
    assert_eq!(DRIVESYNC_CLOSE_DEBOUNCE_S, 3 * 60);
    // A close within 3 minutes of the last run's start waits; after that it runs.
    assert!(!drivesync_due(10_010, Some(10_000), Some(10_000), true, false));
    assert!(!drivesync_due(10_179, Some(10_000), Some(10_000), true, false));
    assert!(drivesync_due(10_180, Some(10_000), Some(10_000), true, false));
    // Counted from the start of the run, not from when it finished.
    assert!(drivesync_due(10_180, Some(10_170), Some(10_000), true, false));
    // Never ran, or the clock went backward.
    assert!(drivesync_due(10_000, None, None, true, false));
    assert!(drivesync_due(9_000, Some(10_000), Some(10_000), true, false));

    let tmp = TempDir::new("debounce");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    let wifi_sh = write_connected_wifi_helper(root);
    wifi_init(wifi_sh.to_str());
    std::env::set_var("GRIMOIRE_SYNC_DIR", &sync_dir);
    std::env::set_var("GRIMOIRE_SYNC_CURL", "/bin/true");
    // The forked child exits at once: it cannot take run.lock.
    let _run_lock = drivesync_try_run_lock(&sync_dir).unwrap().expect("hold run.lock");

    let mut app = App::default();
    app.running = true;
    drivesync_on_notebook_close(&mut app);
    poll_until_queued(&mut app);
    assert_eq!(bg_kind_count(BgKind::DriveSync), 1, "the first close runs at once");
    assert_eq!(wait_reap_drivesync(), DRIVESYNC_EXIT_ALREADY_RUNNING);

    // A second close seconds later only marks a run as pending.
    drivesync_on_notebook_close(&mut app);
    let until = std::time::Instant::now() + std::time::Duration::from_millis(400);
    while std::time::Instant::now() < until {
        wifi_tick();
        drivesync_tick(&mut app);
        assert_eq!(bg_kind_count(BgKind::DriveSync), 0, "debounced");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Three minutes after that run started, the next tick runs the pending one.
    drivesync_set_last_start_for_test(wall_time() - DRIVESYNC_CLOSE_DEBOUNCE_S);
    poll_until_queued(&mut app);
    assert_eq!(bg_kind_count(BgKind::DriveSync), 1, "pending close runs after 3 min");
    assert_eq!(wait_reap_drivesync(), DRIVESYNC_EXIT_ALREADY_RUNNING);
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
    let last = drivesync_run_with(&drive, root, &sync_dir, &[], failed_at, false);
    assert_eq!(last.error, "NoNetwork");
    assert_eq!(last.time, failed_at);

    // Persisted atomically to last.ini.
    let loaded = drivesync_read_last(&sync_dir).expect("last.ini written");
    assert_eq!(loaded, last);
    assert!(!sync_dir.join("last.ini.tmp").exists());

    // Next due is 15 minutes later — no immediate retry.
    assert!(!drivesync_due(failed_at + 1, Some(loaded.time), Some(loaded.time), false, false));
    assert!(!drivesync_due(failed_at + 60, Some(loaded.time), Some(loaded.time), false, false));
    assert!(!drivesync_due(failed_at + DRIVESYNC_INTERVAL_S - 1, Some(loaded.time), Some(loaded.time), false, false));
    assert!(drivesync_due(failed_at + DRIVESYNC_INTERVAL_S, Some(loaded.time), Some(loaded.time), false, false));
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
    let last = drivesync_run_with(&drive, root, &sync_dir, &busy_list, 1_766_790_100, false);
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
        skipped_changed: 2,
        deferred_big: 0,
        error: "Quota".to_string(),
        needs_update: true,
        conflict_nb: "nb-42".to_string(),
        ..Default::default()
    };
    assert_eq!(drivesync_write_last(&sync_dir, &sample), 0);
    assert_eq!(drivesync_read_last(&sync_dir), Some(sample));

    // Toast rules:
    let mut ts = DriveSyncToastState::default();

    // Auto clean sync -> no toast.
    let ok = LastSync { time: 100, uploaded: 2, ..Default::default() };
    assert_eq!(drivesync_result_message(&ok, false, &mut ts, None), None);
    // Manual clean sync -> toast.
    assert!(drivesync_result_message(&ok, true, &mut ts, None).is_some());

    // Auto transient error -> no toast; manual -> toast.
    let net_err = LastSync { time: 200, error: "NoNetwork".into(), ..Default::default() };
    assert_eq!(drivesync_result_message(&net_err, false, &mut ts, None), None);
    assert!(drivesync_result_message(&net_err, true, &mut ts, None).is_some());

    // Conflicts -> toast even on auto run.
    let conf1 = LastSync { time: 300, conflicts: 1, ..Default::default() };
    let m1 = drivesync_result_message(&conf1, false, &mut ts, None).expect("conflict toast");
    assert!(m1.contains("1"));
    let conf2 = LastSync { time: 301, conflicts: 2, ..Default::default() };
    let m2 = drivesync_result_message(&conf2, false, &mut ts, None).expect("conflict toast");
    assert!(m2.contains("2"));

    // NeedsSignIn -> toasted once per state change on auto runs, always on manual.
    let signin = LastSync { time: 400, error: "NeedsSignIn".into(), ..Default::default() };
    assert!(drivesync_result_message(&signin, false, &mut ts, None).is_some());
    assert_eq!(drivesync_result_message(&signin, false, &mut ts, None), None);
    assert!(drivesync_result_message(&signin, true, &mut ts, None).is_some());
    // Recovery resets the state change gate.
    assert_eq!(drivesync_result_message(&ok, false, &mut ts, None), None);
    assert!(drivesync_result_message(&signin, false, &mut ts, None).is_some());

    // needs_update -> toasted once per state change on auto runs.
    let upd = LastSync { time: 500, needs_update: true, ..Default::default() };
    assert!(drivesync_result_message(&upd, false, &mut ts, None).is_some());
    assert_eq!(drivesync_result_message(&upd, false, &mut ts, None), None);
    assert_eq!(drivesync_result_message(&ok, false, &mut ts, None), None);
    assert!(drivesync_result_message(&upd, false, &mut ts, None).is_some());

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


#[test]
fn stale_last_ini_after_crash_reported_as_failure() {
    let _g = GlobalTestGuard::acquire();
    let tmp = TempDir::new("stale-last-ini");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    std::env::set_var("GRIMOIRE_SYNC_DIR", &sync_dir);

    let now = wall_time();
    // Stale last.ini from a previous successful run 10 minutes ago.
    let old_ok = LastSync {
        time: now - 600,
        uploaded: 5,
        error: String::new(),
        ..Default::default()
    };
    assert_eq!(drivesync_write_last(&sync_dir, &old_ok), 0);

    // Manual run starts at `now`, child crashes before updating last.ini.
    drivesync_record_job_start(now);
    let mut app = App::default();
    drivesync_job_finished(&mut app, "manual");

    assert!(
        app.toast.as_str().contains("Sync stopped unexpectedly"),
        "manual crash must toast unexpected stop, got {:?}",
        app.toast.as_str()
    );
    let after = drivesync_read_last(&sync_dir).expect("last.ini written on crash");
    assert_eq!(after.error, "Other", "sheet must show error=Other after crash");
    assert!(after.time >= now, "failure timestamp must be current");
    assert_eq!(after.uploaded, 0, "stale counters must not survive crash");

    // Auto run crash: updates last.ini to error=Other, stays silent (no toast).
    assert_eq!(drivesync_write_last(&sync_dir, &old_ok), 0);
    drivesync_record_job_start(now);
    let mut app2 = App::default();
    drivesync_job_finished(&mut app2, "auto");
    assert_eq!(app2.toast.as_str(), "", "auto crash should not toast");
    let after2 = drivesync_read_last(&sync_dir).expect("last.ini written on auto crash");
    assert_eq!(after2.error, "Other");

    // Fresh last.ini (time >= start) IS trusted.
    let fresh_ok = LastSync {
        time: now,
        uploaded: 2,
        error: String::new(),
        ..Default::default()
    };
    assert_eq!(drivesync_write_last(&sync_dir, &fresh_ok), 0);
    drivesync_record_job_start(now);
    let mut app3 = App::default();
    drivesync_job_finished(&mut app3, "manual");
    assert_eq!(app3.toast.as_str(), "Synced with Drive");
    assert_eq!(drivesync_read_last(&sync_dir).unwrap().error, "");
}

#[test]
fn conflict_toast_names_notebook() {
    let _g = GlobalTestGuard::acquire();
    let tmp = TempDir::new("conflict-toast");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    write_file(
        &root.join("notebooks/nb-phys/notebook.ini"),
        b"name=Physics Notes\npages=1,2\nnext_page_id=3\n",
    );
    std::env::set_var("GRIMOIRE_SYNC_DIR", &sync_dir);

    assert_eq!(
        drivesync_notebook_name(root, "nb-phys"),
        Some("Physics Notes".to_string())
    );
    assert_eq!(drivesync_notebook_name(root, "no-such-nb"), None);

    let mut ts = DriveSyncToastState::default();
    let one = LastSync {
        time: wall_time(),
        conflicts: 1,
        conflict_nb: "nb-phys".to_string(),
        ..Default::default()
    };
    assert_eq!(
        drivesync_result_message(&one, false, &mut ts, Some("Physics Notes")),
        Some("Sync: conflict copy in Physics Notes".to_string())
    );

    let many = LastSync {
        time: wall_time(),
        conflicts: 3,
        conflict_nb: "nb-phys".to_string(),
        ..Default::default()
    };
    assert_eq!(
        drivesync_result_message(&many, false, &mut ts, Some("Physics Notes")),
        Some("Sync: 3 conflict copies in Physics Notes".to_string())
    );

    // End-to-end through drivesync_job_finished reading last.ini and notebook.ini.
    let now = wall_time();
    let persisted = LastSync {
        time: now,
        conflicts: 1,
        conflict_nb: "nb-phys".to_string(),
        ..Default::default()
    };
    assert_eq!(drivesync_write_last(&sync_dir, &persisted), 0);
    drivesync_record_job_start(now);
    let mut app = App::default();
    drivesync_job_finished(&mut app, "auto");
    assert_eq!(app.toast.as_str(), "Sync: conflict copy in Physics Notes");
}

#[test]
fn close_notebook_queues_sync_with_busy_cleared() {
    let _g = GlobalTestGuard::acquire();
    let tmp = TempDir::new("close-nb-queue");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    drivesync_mark_busy(&sync_dir, Some("nb-open"));
    assert_eq!(drivesync_read_busy(&sync_dir), vec!["nb-open".to_string()]);

    let wifi_sh = write_connected_wifi_helper(root);
    wifi_init(wifi_sh.to_str());
    std::env::set_var("GRIMOIRE_SYNC_DIR", &sync_dir);
    std::env::set_var("GRIMOIRE_SYNC_CURL", "/bin/true");

    // Hold run.lock so the forked child exits immediately with code 2 without touching disk/net.
    let _run_lock = drivesync_try_run_lock(&sync_dir)
        .unwrap()
        .expect("hold run.lock");

    let mut app = App::default();
    app.running = true;
    drivesync_on_notebook_close(&mut app);

    // Busy marker is cleared immediately on close.
    assert!(
        drivesync_read_busy(&sync_dir).is_empty(),
        "busy marker must be cleared on notebook close"
    );

    poll_until_queued(&mut app);
    assert_eq!(
        bg_kind_count(BgKind::DriveSync),
        1,
        "closing a notebook must queue a DriveSync job once Wi-Fi status confirms connected"
    );
    let paths = bg_job_paths(&[BgKind::DriveSync]);
    assert_eq!(paths.len(), 1);
    let (decoded_dir, decoded_busy) = drivesync_decode_arg(&paths[0]);
    assert_eq!(decoded_dir, sync_dir);
    assert_eq!(decoded_busy, None, "closed notebook must not be passed as busy");

    let exit_code = wait_reap_drivesync();
    assert_eq!(exit_code, DRIVESYNC_EXIT_ALREADY_RUNNING);
}

#[test]
fn manual_and_tick_pass_open_notebook_as_busy() {
    let _g = GlobalTestGuard::acquire();
    let tmp = TempDir::new("manual-tick-busy");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());

    let wifi_sh = write_connected_wifi_helper(root);
    wifi_init(wifi_sh.to_str());
    std::env::set_var("GRIMOIRE_SYNC_DIR", &sync_dir);
    std::env::set_var("GRIMOIRE_SYNC_CURL", "/bin/true");

    let _run_lock = drivesync_try_run_lock(&sync_dir)
        .unwrap()
        .expect("hold run.lock");

    let mut app = App::default();
    app.running = true;
    editor_set_open_for_test(&mut app, Some("nb-editing"));

    // 1. Manual sync passes the open notebook as busy in both job arg and busy marker.
    drivesync_manual(&mut app);
    assert_eq!(bg_kind_count(BgKind::DriveSync), 1);
    let paths = bg_job_paths(&[BgKind::DriveSync]);
    assert_eq!(paths.len(), 1);
    let (dir1, busy1) = drivesync_decode_arg(&paths[0]);
    assert_eq!(dir1, sync_dir);
    assert_eq!(busy1.as_deref(), Some("nb-editing"));
    assert_eq!(drivesync_read_busy(&sync_dir), vec!["nb-editing".to_string()]);
    assert_eq!(wait_reap_drivesync(), DRIVESYNC_EXIT_ALREADY_RUNNING);

    // 2. Automatic tick sync also passes the open notebook as busy in both job arg and marker.
    drivesync_mark_busy(&sync_dir, None);
    drivesync_reset_ui_for_test();
    poll_until_queued(&mut app);
    assert_eq!(bg_kind_count(BgKind::DriveSync), 1);
    let paths2 = bg_job_paths(&[BgKind::DriveSync]);
    assert_eq!(paths2.len(), 1);
    let (dir2, busy2) = drivesync_decode_arg(&paths2[0]);
    assert_eq!(dir2, sync_dir);
    assert_eq!(busy2.as_deref(), Some("nb-editing"));
    assert_eq!(drivesync_read_busy(&sync_dir), vec!["nb-editing".to_string()]);
    assert_eq!(wait_reap_drivesync(), DRIVESYNC_EXIT_ALREADY_RUNNING);
}

#[test]
fn job_run_merges_marker_into_busy() {
    use std::os::unix::fs::PermissionsExt;

    let _g = GlobalTestGuard::acquire();
    let tmp = TempDir::new("job-run-merge-busy");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());

    // Local notebooks: nb-arg (passed via job arg), nb-marker (in <sync>/busy), nb-free (synced).
    write_file(
        &root.join("notebooks/nb-arg/notebook.ini"),
        b"name=Local Arg\npages=1\nnext_page_id=2\n",
    );
    write_file(
        &root.join("notebooks/nb-marker/notebook.ini"),
        b"name=Local Marker\npages=1\nnext_page_id=2\n",
    );
    drivesync_mark_busy(&sync_dir, Some("nb-marker"));

    // Local fake curl script (zero network): serves token + Drive list + downloads.
    let fake_curl = root.join("fake-curl.py");
    let script = r#"#!/usr/bin/env python3
import hashlib, json, sys, urllib.parse

args = sys.argv[1:]
out_file = None
hdr_file = None
url = args[-1]
i = 0
while i < len(args):
    if args[i] == "-o" and i + 1 < len(args):
        out_file = args[i + 1]; i += 2
    elif args[i] == "-D" and i + 1 < len(args):
        hdr_file = args[i + 1]; i += 2
    else:
        i += 1

FILES = {
    "id_sync_ini": b"sync_version=1\n",
    "id_arg_ini": b"name=Remote Arg\npages=1\nnext_page_id=2\n",
    "id_marker_ini": b"name=Remote Marker\npages=1\nnext_page_id=2\n",
    "id_free_ini": b"name=Remote Free\npages=1\nnext_page_id=2\n",
}

def md5(b): return hashlib.md5(b).hexdigest()

FOLDER = "application/vnd.google-apps.folder"
TREE = [
    {"id": "id_sync_ini", "name": "sync.ini", "mimeType": "text/plain", "parents": ["id_root"], "md5Checksum": md5(FILES["id_sync_ini"]), "size": str(len(FILES["id_sync_ini"]))},
    {"id": "id_notebooks", "name": "notebooks", "mimeType": FOLDER, "parents": ["id_root"]},
    {"id": "id_nb_arg", "name": "nb-arg", "mimeType": FOLDER, "parents": ["id_notebooks"]},
    {"id": "id_nb_marker", "name": "nb-marker", "mimeType": FOLDER, "parents": ["id_notebooks"]},
    {"id": "id_nb_free", "name": "nb-free", "mimeType": FOLDER, "parents": ["id_notebooks"]},
    {"id": "id_arg_ini", "name": "notebook.ini", "mimeType": "text/plain", "parents": ["id_nb_arg"], "md5Checksum": md5(FILES["id_arg_ini"]), "size": str(len(FILES["id_arg_ini"]))},
    {"id": "id_marker_ini", "name": "notebook.ini", "mimeType": "text/plain", "parents": ["id_nb_marker"], "md5Checksum": md5(FILES["id_marker_ini"]), "size": str(len(FILES["id_marker_ini"]))},
    {"id": "id_free_ini", "name": "notebook.ini", "mimeType": "text/plain", "parents": ["id_nb_free"], "md5Checksum": md5(FILES["id_free_ini"]), "size": str(len(FILES["id_free_ini"]))},
]

body = b"{}"
if "oauth2.googleapis.com/token" in url:
    body = json.dumps({"access_token": "tok", "expires_in": 3600}).encode()
elif "/drive/v3/files?" in url:
    qs = urllib.parse.parse_qs(urllib.parse.urlparse(url).query)
    q = qs.get("q", [""])[0]
    if "Grimoire Sync" in q:
        body = json.dumps({"files": [{"id": "id_root", "name": "Grimoire Sync", "mimeType": FOLDER}]}).encode()
    elif "trashed = true" in q or "trashed=true" in q:
        body = json.dumps({"files": []}).encode()
    else:
        import re
        m = re.search(r"'([^']+)' in parents", q)
        if m:
            pid = m.group(1)
            matched = [f for f in TREE if pid in f.get("parents", [])]
        else:
            matched = TREE
        body = json.dumps({"files": matched}).encode()
elif "/drive/v3/files/" in url:
    fid = urllib.parse.urlparse(url).path.rsplit("/", 1)[-1]
    if "alt=media" in url:
        body = FILES[fid]
    else:
        meta = next(f for f in TREE if f["id"] == fid)
        body = json.dumps(meta).encode()

if hdr_file:
    open(hdr_file, "wb").write(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n")
if out_file:
    open(out_file, "wb").write(body)
sys.stdout.write("200")
"#;
    fs::write(&fake_curl, script).unwrap();
    fs::set_permissions(&fake_curl, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("GRIMOIRE_SYNC_CURL", &fake_curl);

    let arg = drivesync_encode_arg(&sync_dir, Some("nb-arg"));
    let rc = drivesync_job_run("auto", &arg);
    assert_eq!(rc, 0, "drivesync_job_run should succeed");

    let last = drivesync_read_last(&sync_dir).expect("last.ini written");
    assert_eq!(last.error, "");
    assert_eq!(last.skipped_busy, 2, "both arg busy and marker busy must be skipped");
    assert!(last.downloaded >= 1, "unbusy notebook must download");

    assert!(fs::read_to_string(root.join("notebooks/nb-arg/notebook.ini")).unwrap().contains("Local Arg"));
    assert!(fs::read_to_string(root.join("notebooks/nb-marker/notebook.ini")).unwrap().contains("Local Marker"));
    assert!(fs::read_to_string(root.join("notebooks/nb-free/notebook.ini")).unwrap().contains("Remote Free"));
}

#[test]
fn realistic_length_qr_payload_matches_drawn_code() {
    let tmp = TempDir::new("qr-realistic");
    let sync_dir = tmp.path().join("sync");
    fs::create_dir_all(&sync_dir).unwrap();

    // Realistic Google OAuth lengths: 72 / 35 / 103 chars of random-looking ASCII.
    let creds = GoogleCreds {
        client_id: concat!("123456789012", "-aBcDeFgHiJk", "LmNoPqRsTuVw", "XyZ012345.ap", "ps.googleuse", "rcontent.com").to_string(),
        client_secret: concat!("GOCSPX-k9mP2", "xQ7vL4nR8wT1", "yB6cF3hJ5dA").to_string(),
        refresh_token: concat!("1//04gK9mP2x", "Q7vL4nR8wT1y", "B6cF3hJ5dA8z", "N2pV6rW9sX1q", "M4bC7eF0hJ3k", "L6nP9rT2vW5y", "Z8aB1cD4eG7i", "K0mN3pQ6sU9w", "Y2zA5bC").to_string(),
    };
    assert_eq!(creds.client_id.len(), 72);
    assert_eq!(creds.client_secret.len(), 35);
    assert_eq!(creds.refresh_token.len(), 103);

    write_google_ini(&sync_dir, &creds);
    let payload = drivesync_phone_payload(&sync_dir).expect("realistic payload produced");
    assert!(payload.starts_with("grimoire-sync:1:"));
    assert_eq!(
        drivesync_parse_phone_payload(&payload),
        Some(creds),
        "realistic payload must roundtrip back to exact credentials"
    );
    // Confirm this realistic payload exceeds ui_qr's v10 cap and exercises draw_fallback_qr.
    assert_eq!(
        ui_qr_modules(&payload),
        0,
        "realistic OAuth payload (~300 B) should exercise the v11-25 fallback encoder"
    );

    const MARK: u8 = 128;
    for negative in [false, true] {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, 1200, 1200), 0);
        c.px.fill(MARK);
        let box_ = Rect::new(50, 50, 1100, 1100);
        let sym = drivesync_draw_qr(&mut c, box_, &payload, negative);
        assert!(!rect_is_empty(sym), "fallback QR must draw cleanly in 1100x1100 box");
        assert_eq!(sym.w, sym.h);
        assert_eq!(sym.x - box_.x, (box_.w - sym.w) / 2);
        assert_eq!(sym.y - box_.y, (box_.h - sym.h) / 2);

        // Pure black/white inside sym, untouched outside.
        for y in 0..c.h {
            for x in 0..c.w {
                let px = c.px[(y * c.stride + x) as usize];
                if rect_contains(sym, x, y) {
                    assert!(px == 0 || px == 255, "non-bw pixel {px} inside QR at ({x},{y})");
                } else {
                    assert_eq!(px, MARK, "touched pixel outside QR at ({x},{y})");
                }
            }
        }

        // Drawn modules must match the encoder's output for the exact payload (and fail if mutated).
        assert!(
            drivesync_qr_matches(&c, sym, &payload, negative),
            "drawn QR (negative={negative}) must match payload module-for-module"
        );
        let mut mutated = payload.clone();
        mutated.push('X');
        assert!(
            !drivesync_qr_matches(&c, sym, &mutated, negative),
            "mutated payload must not match drawn QR"
        );
        canvas_free(&mut c);
    }
}

#[test]
fn failed_notebooks_reach_last_ini_toast_and_sheet() {
    let _g = GlobalTestGuard::acquire();
    let tmp = TempDir::new("failed-nb");
    let sync_dir = tmp.path().join("sync");
    fs::create_dir_all(&sync_dir).unwrap();
    let last = LastSync {
        time: 1_766_790_000,
        uploaded: 1,
        failed_nb: "nb-phys".to_string(),
        failed_count: 2,
        ..Default::default()
    };
    assert_eq!(drivesync_write_last(&sync_dir, &last), 0);
    let text = fs::read_to_string(sync_dir.join("last.ini")).unwrap();
    assert!(text.contains("failed_nb=nb-phys\n"), "{text}");
    assert!(text.contains("failed_count=2\n"), "{text}");
    assert_eq!(drivesync_read_last(&sync_dir), Some(last.clone()));

    let mut ts = DriveSyncToastState::default();
    assert_eq!(
        drivesync_result_message(&last, true, &mut ts, None),
        Some("Couldn't sync 2 notebooks".to_string())
    );
    assert_eq!(drivesync_result_message(&last, false, &mut ts, None), None);
    assert_eq!(
        drivesync_error_line(&last),
        Some("Couldn't sync 2 notebooks".to_string())
    );
    let one = LastSync {
        failed_count: 1,
        ..last
    };
    assert_eq!(
        drivesync_error_line(&one),
        Some("Couldn't sync 1 notebook".to_string())
    );

    // Nothing moved and a notebook was left behind: not "Up to date".
    let stuck = LastSync {
        time: 1_766_790_000,
        failed_count: 1,
        ..Default::default()
    };
    assert_eq!(drivesync_counts_line(&stuck), "");
    let clean = LastSync {
        failed_count: 0,
        ..stuck
    };
    assert_eq!(drivesync_counts_line(&clean), "Up to date");
}

#[test]
fn kindle_sync_now_retries_a_deferred_file() {
    let tmp = TempDir::new("slow-kindle");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    let drive = FakeDrive::new();
    drive.put_file("notebooks/nb1/notebook.ini", b"name=N\npages=1\nnext_page_id=2\n");
    drive.put_file("notebooks/nb1/p1.qpg", b"bytes");
    // p1 has run out of time in two runs.
    fs::create_dir_all(sync_dir.join("state")).unwrap();
    fs::write(sync_dir.join("state/slow.txt"), "2\tnotebooks/nb1/p1.qpg\n").unwrap();
    let page = root.join("notebooks/nb1/p1.qpg");

    let last = drivesync_run_with(&drive, root, &sync_dir, &[], 1_766_790_000, false);
    assert_eq!((last.error.as_str(), last.deferred_big, last.failed_count), ("", 1, 0));
    let text = fs::read_to_string(sync_dir.join("last.ini")).unwrap();
    assert!(text.contains("deferred_big=1\n"), "{text}");
    assert!(!page.exists());

    let last = drivesync_run_with(&drive, root, &sync_dir, &[], 1_766_790_900, true);
    assert_eq!(last.deferred_big, 0);
    assert!(page.is_file());
}

#[test]
fn run_records_the_failed_notebook_in_last_ini() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new("failed-run-nb");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    let drive = FakeDrive::new();
    drive.put_file("notebooks/nb1/notebook.ini", b"name=N\npages=1\nnext_page_id=2\n");
    drive.put_file("notebooks/nb1/p1.qpg", b"bytes");
    let nb = root.join("notebooks/nb1");
    fs::create_dir_all(&nb).unwrap();
    fs::set_permissions(&nb, fs::Permissions::from_mode(0o500)).unwrap();
    let last = drivesync_run_with(&drive, root, &sync_dir, &[], 1_766_790_000, false);
    fs::set_permissions(&nb, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(last.error, "");
    assert_eq!((last.failed_nb.as_str(), last.failed_count), ("nb1", 1));
}

#[test]
fn deferred_files_shown_not_up_to_date() {
    let clean = LastSync {
        time: 1_766_790_000,
        ..Default::default()
    };
    assert_eq!(drivesync_counts_line(&clean), "Up to date");
    assert_eq!(drivesync_deferred_line(&clean), None);

    let one = LastSync {
        deferred_big: 1,
        ..clean.clone()
    };
    assert_eq!(drivesync_counts_line(&one), "");
    assert_eq!(drivesync_deferred_line(&one), Some("1 file waits for Sync now".to_string()));

    // Other files moved: the counts stay, and the line is still there.
    let some = LastSync {
        uploaded: 2,
        deferred_big: 3,
        ..clean
    };
    assert_eq!(drivesync_counts_line(&some), "Uploaded 2");
    assert_eq!(drivesync_deferred_line(&some), Some("3 files wait for Sync now".to_string()));
}

/// A drive whose downloads run out of time; everything else goes through.
struct SlowDownloads<'a>(&'a FakeDrive);

impl grimoire::gsync_http::Http for SlowDownloads<'_> {
    fn call(
        &self,
        r: &grimoire::gsync_http::HttpReq,
    ) -> Result<grimoire::gsync_http::HttpResp, NetError> {
        if r.url.contains("alt=media") && !r.url.ends_with("sync.ini") {
            return Err(NetError::Timeout);
        }
        self.0.call(r)
    }
}

#[test]
fn root_file_timeout_reads_as_slow_drive() {
    let tmp = TempDir::new("root-timeout");
    let root = tmp.path();
    let sync_dir = root.join("sync");
    write_google_ini(&sync_dir, &sample_creds());
    let drive = FakeDrive::new();
    drive.put_file("folders.ini", b"Work\n");

    let last = drivesync_run_with(&SlowDownloads(&drive), root, &sync_dir, &[], 1_766_790_000, true);
    assert_eq!(last.error, "Timeout");
    assert_eq!(drivesync_read_last(&sync_dir), Some(last.clone()));
    let want = "Drive was too slow \u{2014} will retry".to_string();
    assert_eq!(drivesync_error_line(&last), Some(want.clone()));
    let mut ts = DriveSyncToastState::default();
    assert_eq!(drivesync_result_message(&last, true, &mut ts, None), Some(want));
    assert_eq!(drivesync_result_message(&last, false, &mut ts, None), None);
    assert_eq!(drivesync_counts_line(&last), "");
}

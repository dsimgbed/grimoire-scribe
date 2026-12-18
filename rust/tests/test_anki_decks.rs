// test_anki_decks.rs: the Anki deck modal's launcher cache (anki_decks.rs): `<store_root>/anki/anki.ini` is
// rewritten atomically, keeps keys it does not know, and the Home row's label reads it without the helper.
// (The screens themselves are the zz_anki_decks and zz_anki_fullsync scenarios.)
mod testlib;
use grimoire::anki_decks::*;
use grimoire::anki_sync::*;
use std::path::PathBuf;
use testlib::*;

fn cache_label_and_unknown_keys() {
    let root = PathBuf::from(tl_tmp()).join(format!("anki-decks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    check!(grimoire::store::store_init(root.to_str().unwrap()) == 0);
    let ini = root.join("anki/anki.ini");

    // No helper, no launcher (whatever the cache says).
    anki_set_test_config(Some(AnkiConfig { bin: "/nonexistent/anki-sync".to_string(), ..AnkiConfig::default() }));
    check!(anki_launcher_label().is_none());

    // The fake helper is there: "Anki" with nothing cached, "Anki · 7" after a Status's due.
    let fake = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/anki/fake-anki-sync.sh");
    anki_set_test_config(Some(AnkiConfig { bin: fake.to_string_lossy().into_owned(), ..AnkiConfig::default() }));
    check!(anki_available());
    check!(anki_launcher_label().as_deref() == Some("Anki"));
    check!(anki_cache_read() == (0, 0));
    anki_cache_update(Some(7), Some(1_765_900_000));
    check!(anki_cache_read() == (7, 1_765_900_000));
    check!(anki_launcher_label().as_deref() == Some("Anki · 7"));
    check!(!ini.with_extension("ini.tmp").exists());

    // A key someone else keeps (Task 7's keep_ink) survives a rewrite; a key is replaced, never doubled.
    let mut text = std::fs::read_to_string(&ini).unwrap();
    text.push_str("keep_ink=1\n");
    std::fs::write(&ini, text).unwrap();
    anki_cache_update(Some(0), None);
    let after = std::fs::read_to_string(&ini).unwrap();
    check!(after.lines().filter(|l| l.starts_with("due=")).count() == 1);
    check!(after.lines().any(|l| l == "keep_ink=1"));
    check!(after.lines().any(|l| l == "last_sync=1765900000"));
    check!(anki_cache_read() == (0, 1_765_900_000));
    check!(anki_launcher_label().as_deref() == Some("Anki"));
    // A garbled file reads as nothing cached.
    std::fs::write(&ini, "due=abc\nlast_sync=\n").unwrap();
    check!(anki_cache_read() == (0, 0));
}

#[test]
fn test_anki_decks() {
    run!(cache_label_and_unknown_keys);
    run!(reopen_while_a_job_runs);
    run!(sync_line_shows_counts);
    run!(up_to_date_when_nothing_moved);
    run!(failed_sync_clears_counts);
    run!(background_sync_after_a_review_keeps_counts);
    run!(background_sync_finishing_while_open_updates_the_line);
    run!(background_full_required_while_open_shows_the_choice);
    run!(background_full_required_before_open_shows_the_choice);
    done();
}

/// Closing the modal while its job still runs and opening it again must not leave it stuck on Checking: the old
/// job's answer is collected (its due count kept for the launcher) and the new visit's jobs run.
fn reopen_while_a_job_runs() {
    let root = PathBuf::from(tl_tmp()).join(format!("anki-decks-reopen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    check!(grimoire::store::store_init(root.to_str().unwrap()) == 0);
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/anki");
    let dir = root.join("fake");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["status.json", "decks.json", "sync.json"] {
        std::fs::copy(fixtures.join(f), dir.join(f)).unwrap();
    }
    std::env::set_var("FAKE_ANKI_DIR", &dir);
    let fake = fixtures.join("fake-anki-sync.sh");
    anki_set_test_config(Some(AnkiConfig { bin: fake.to_string_lossy().into_owned(), ..AnkiConfig::default() }));
    while anki_bg_poll().is_some() {}

    // The first visit's Status is slow; the modal closes before it answers.
    std::fs::write(dir.join("status.sleep"), "1").unwrap();
    let mut d = AnkiDecks::default();
    anki_decks_open(&mut d);
    check!(anki_bg_busy());
    anki_decks_close(&mut d);
    std::fs::remove_file(dir.join("status.sleep")).unwrap();

    // Opened again while it still runs: once it is over, this visit's own jobs get the worker.
    anki_decks_open(&mut d);
    let t0 = std::time::Instant::now();
    while anki_decks_probe(&d, "screen").as_deref() != Some("decks") && t0.elapsed().as_secs() < 15 {
        anki_decks_tick(&mut d);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    check!(anki_decks_probe(&d, "screen").as_deref() == Some("decks"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

// ---- what the last sync moved ----

/// A scratch store and a fake helper whose Status is recent enough that opening does not sync (unless asked).
fn counts_setup(name: &str) -> (PathBuf, PathBuf) {
    let root = PathBuf::from(tl_tmp()).join(format!("anki-decks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    check!(grimoire::store::store_init(root.to_str().unwrap()) == 0);
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/anki");
    let dir = root.join("fake");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["status.json", "decks.json", "sync.json"] {
        std::fs::copy(fixtures.join(f), dir.join(f)).unwrap();
    }
    std::env::set_var("FAKE_ANKI_DIR", &dir);
    let fake = fixtures.join("fake-anki-sync.sh");
    anki_set_test_config(Some(AnkiConfig { bin: fake.to_string_lossy().into_owned(), ..AnkiConfig::default() }));
    anki_bg_reset();
    (root, dir)
}

/// Opens the modal and ticks until the deck list is there and no sync runs (or 15 s).
fn open_and_settle(d: &mut AnkiDecks) {
    anki_decks_open(d);
    let t0 = std::time::Instant::now();
    loop {
        anki_decks_tick(d);
        let jobs = anki_decks_probe(d, "jobs").unwrap_or_default();
        let settled = anki_decks_probe(d, "screen").as_deref() == Some("decks")
            && anki_decks_probe(d, "status").as_deref() != Some("Syncing\u{2026}")
            && !jobs.is_empty()
            && !grimoire::anki_sync::anki_bg_busy();
        if settled || t0.elapsed().as_secs() >= 15 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // (the Decks job a sync queues)
    for _ in 0..50 {
        anki_decks_tick(d);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn old_status() -> String {
    r#"{"ok":true,"logged_in":true,"has_collection":true,"last_sync":1765900000,"due":37,"unsynced":4}"#.to_string()
}

/// The sync's numbers show under "Last sync: …" as changes (removals counted in their direction, never as
/// cards), and stay there when the modal is opened again, from the cache, without another sync.
fn sync_line_shows_counts() {
    let (_root, dir) = counts_setup("counts");
    let mut d = AnkiDecks::default();
    open_and_settle(&mut d);
    check!(anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("6 changes sent \u{b7} 5 changes received \u{b7} 2 media files"));
    // The cache keeps them.
    let ini = std::fs::read_to_string(_root.join("anki/anki.ini")).unwrap();
    check!(ini.lines().any(|l| l == "last_sent=6"));
    check!(ini.lines().any(|l| l == "last_received=5"));
    check!(ini.lines().any(|l| l == "last_media_up=0"));
    check!(ini.lines().any(|l| l == "last_media_down=2"));
    anki_decks_close(&mut d);

    // Opened again with a fresh Status: no sync runs, and the line is still there at once.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(dir.join("status.json"), old_status().replace("1765900000", &now.to_string())).unwrap();
    std::fs::remove_file(dir.join("sync.json")).unwrap();
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("6 changes sent \u{b7} 5 changes received \u{b7} 2 media files"));
    open_and_settle(&mut d);
    check!(!anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("6 changes sent \u{b7} 5 changes received \u{b7} 2 media files"));
    // Singular forms.
    anki_decks_close(&mut d);
    anki_cache_set("last_sent", "1");
    anki_cache_set("last_received", "0");
    anki_cache_set("last_media_up", "1");
    anki_cache_set("last_media_down", "0");
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("1 change sent \u{b7} 0 changes received \u{b7} 1 media file"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

fn up_to_date_when_nothing_moved() {
    let (_root, dir) = counts_setup("quiet");
    std::fs::write(dir.join("sync.json"), r#"{"ok":true,"result":"synced","server_message":"","media":"done","sent":0,"received":0,"removed_there":0,"removed_here":0,"media_up":0,"media_down":0}"#).unwrap();
    let mut d = AnkiDecks::default();
    open_and_settle(&mut d);
    check!(anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("Up to date"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

/// A sync that fails, and one from an older helper (no numbers), leave no stale numbers behind.
fn failed_sync_clears_counts() {
    let (root, dir) = counts_setup("failed");
    let mut d = AnkiDecks::default();
    open_and_settle(&mut d);
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("6 changes sent \u{b7} 5 changes received \u{b7} 2 media files"));
    anki_decks_close(&mut d);

    std::fs::write(dir.join("sync.json"), r#"{"ok":false,"error":"network","message":"offline"}"#).unwrap();
    std::fs::write(dir.join("sync.exit"), "2").unwrap();
    open_and_settle(&mut d);
    check!(anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    check!(anki_decks_probe(&d, "status").unwrap().starts_with("Not synced"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some(""));
    let ini = std::fs::read_to_string(root.join("anki/anki.ini")).unwrap();
    check!(!ini.contains("last_sent"));
    check!(!ini.contains("last_media_down"));
    anki_decks_close(&mut d);
    // And it stays gone when opened again.
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "summary").as_deref() == Some(""));
    anki_decks_close(&mut d);

    // An older helper: a good sync with no numbers shows none (not "Up to date").
    std::fs::remove_file(dir.join("sync.exit")).unwrap();
    std::fs::write(dir.join("sync.json"), r#"{"ok":true,"result":"synced","server_message":"","media":"done"}"#).unwrap();
    open_and_settle(&mut d);
    check!(anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some(""));
    check!(!std::fs::read_to_string(root.join("anki/anki.ini")).unwrap().contains("last_sent"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

/// The sync that ends a review session runs without the modal: its numbers land in the cache, and the modal
/// that opens next (its Status job collecting the answer first) shows them.
fn background_sync_after_a_review_keeps_counts() {
    let (_root, _dir) = counts_setup("bg");
    check!(anki_bg_start(AnkiBgJob::Sync));
    let t0 = std::time::Instant::now();
    while anki_bg_busy() && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // (finished, never collected)
    let mut d = AnkiDecks::default();
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("6 changes sent \u{b7} 5 changes received \u{b7} 2 media files"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

/// The sync that ends a review can still be running when the modal opens ("Checking Anki…"): when it finishes, the
/// modal shows its numbers at once (Kindle test 2026-12-17: one card went up, 4 changes, but the line kept the older
/// visit's "Up to date").
fn background_sync_finishing_while_open_updates_the_line() {
    let (_root, dir) = counts_setup("bg-open");
    for (k, v) in [("last_sent", "0"), ("last_received", "0"), ("last_media_up", "0"), ("last_media_down", "0")] {
        anki_cache_set(k, v);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(dir.join("status.json"), old_status().replace("1765900000", &now.to_string())).unwrap();
    std::fs::write(dir.join("sync.delay"), "1").unwrap();
    check!(anki_bg_start(AnkiBgJob::Sync));
    let mut d = AnkiDecks::default();
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("Up to date"));
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 10 {
        anki_decks_tick(&mut d);
        if anki_decks_probe(&d, "jobs").unwrap_or_default().contains("decks") && !anki_bg_busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for _ in 0..20 {
        anki_decks_tick(&mut d);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    check!(anki_decks_probe(&d, "summary").as_deref() == Some("6 changes sent \u{b7} 5 changes received \u{b7} 2 media files"));
    // (the modal's own Status found the sync fresh: no second sync)
    check!(!anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

const FULL_REQUIRED: &str = r#"{"ok":true,"result":"full_required","upload_ok":true,"download_ok":true,"unsynced":3,"server_message":""}"#;

/// Sets the four cached counts (what an earlier sync said), a fresh Status (so the modal does not sync itself) and
/// a helper whose sync wants a full sync.
fn full_required_setup(name: &str) -> (PathBuf, PathBuf) {
    let (root, dir) = counts_setup(name);
    for (k, v) in [("last_sent", "6"), ("last_received", "5"), ("last_media_up", "1"), ("last_media_down", "1")] {
        anki_cache_set(k, v);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(dir.join("status.json"), old_status().replace("1765900000", &now.to_string())).unwrap();
    std::fs::write(dir.join("sync.json"), FULL_REQUIRED).unwrap();
    (root, dir)
}

/// Ticks the modal until its Decks job has run and the worker is idle (or 10 s), then a few more times.
fn tick_until_decks_loaded(d: &mut AnkiDecks) {
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 10 {
        anki_decks_tick(d);
        if anki_decks_probe(d, "jobs").unwrap_or_default().contains("decks") && !anki_bg_busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for _ in 0..20 {
        anki_decks_tick(d);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The sync that ends a review can come back "full sync needed" while the modal is open: nothing synced, so the
/// line must not keep the earlier sync's numbers, and the owner must see the choice at once (reviews done since
/// would be lost if the full download were taken later without knowing).
fn background_full_required_while_open_shows_the_choice() {
    let (root, dir) = full_required_setup("bg-full-open");
    std::fs::write(dir.join("sync.delay"), "1").unwrap();
    check!(anki_bg_start(AnkiBgJob::Sync));
    let mut d = AnkiDecks::default();
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "screen").as_deref() != Some("fullsync"));
    tick_until_decks_loaded(&mut d);
    check!(anki_decks_probe(&d, "screen").as_deref() == Some("fullsync"));
    check!(anki_decks_probe(&d, "unsynced").as_deref() == Some("3"));
    check!(anki_decks_probe(&d, "upload").as_deref() == Some("yes"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some(""));
    check!(!anki_decks_probe(&d, "jobs").unwrap().contains("sync"));
    let ini = std::fs::read_to_string(root.join("anki/anki.ini")).unwrap();
    check!(!ini.contains("last_sent"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

/// The same answer collected by the next visit's open (the modal was closed when it came): that visit starts on the
/// choice too.
fn background_full_required_before_open_shows_the_choice() {
    let (_root, _dir) = full_required_setup("bg-full-closed");
    check!(anki_bg_start(AnkiBgJob::Sync));
    let t0 = std::time::Instant::now();
    while anki_bg_busy() && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut d = AnkiDecks::default();
    anki_decks_open(&mut d);
    check!(anki_decks_probe(&d, "screen").as_deref() == Some("fullsync"));
    check!(anki_decks_probe(&d, "summary").as_deref() == Some(""));
    tick_until_decks_loaded(&mut d);
    check!(anki_decks_probe(&d, "screen").as_deref() == Some("fullsync"));
    check!(anki_decks_probe(&d, "unsynced").as_deref() == Some("3"));
    check!(anki_decks_probe(&d, "decks").as_deref() == Some("3"));
    anki_decks_close(&mut d);
    anki_set_test_config(None);
}

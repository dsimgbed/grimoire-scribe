// test_anki_sync.rs: Grimoire's runner for the anki-sync helper (anki_sync.rs), against the fake
// helper tests/fixtures/anki/fake-anki-sync.sh. Nothing here contacts AnkiWeb or needs the real
// helper: the fake prints the JSON files of a scratch copy of the fixtures and logs what it was
// given (calls.log). The runner's config and its background worker are process-wide, so the checks
// run in one #[test], in order (testlib).
mod testlib;
use grimoire::anki_sync::*;
use std::path::{Path, PathBuf};
use testlib::*;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/anki")
}

/// A fresh scratch copy of the fixtures, with the runner pointed at the fake helper in it.
fn setup(name: &str) -> PathBuf {
    let dir = PathBuf::from(tl_tmp()).join(format!("anki-sync-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(fixtures()).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
        }
    }
    std::env::set_var("FAKE_ANKI_DIR", &dir);
    anki_set_test_config(Some(AnkiConfig {
        bin: dir.join("fake-anki-sync.sh").to_string_lossy().into_owned(),
        local_timeout_ms: 5_000,
        network_timeout_ms: 5_000,
        sync_timeout_ms: 5_000,
        full_timeout_ms: 5_000,
        reply_timeout_ms: 5_000,
        ..AnkiConfig::default()
    }));
    dir
}

/// A scripted reply, as the helper prints it: a line (JSON objects end in a newline).
fn put(dir: &Path, file: &str, text: &str) {
    let nl = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    std::fs::write(dir.join(file), format!("{text}{nl}")).unwrap();
}

fn calls(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default()
}

fn not_installed_when_bin_missing() {
    let dir = setup("missing");
    check!(anki_available());
    anki_set_test_config(Some(AnkiConfig { bin: dir.join("nope").to_string_lossy().into_owned(), ..AnkiConfig::default() }));
    check!(!anki_available());
    check!(anki_status() == Err(AnkiError::NotInstalled));
    check!(anki_decks().err() == Some(AnkiError::NotInstalled));
    check!(anki_sync().err() == Some(AnkiError::NotInstalled));
    check!(anki_login("a@b.c", "pw") == Err(AnkiError::NotInstalled));
    check!(AnkiSession::start(1).err() == Some(AnkiError::NotInstalled));
    check!(!AnkiError::NotInstalled.message().is_empty());
    // A symlink to a working helper is not the helper (zk-sync's rule), and neither is a plain file.
    let link = dir.join("link");
    std::os::unix::fs::symlink(dir.join("fake-anki-sync.sh"), &link).unwrap();
    anki_set_test_config(Some(AnkiConfig { bin: link.to_string_lossy().into_owned(), ..AnkiConfig::default() }));
    check!(!anki_available());
    put(&dir, "plain", "#!/bin/sh\n");
    anki_set_test_config(Some(AnkiConfig { bin: dir.join("plain").to_string_lossy().into_owned(), ..AnkiConfig::default() }));
    check!(!anki_available());
    check!(anki_status() == Err(AnkiError::NotInstalled));
    // Nothing was run.
    check!(calls(&dir).is_empty());
}

fn decks_parse() {
    let dir = setup("decks");
    let (decks, due) = anki_decks().expect("decks");
    check!(due == 37);
    check!(decks.len() == 3);
    check!(decks[0].name == "Default" && decks[0].level == 0);
    check!(decks[1].id == 1_700_000_000_001 && decks[1].name == "Pashto" && decks[1].review == 9);
    let d = &decks[2];
    check!(d.id == 1_700_000_000_002);
    check!(d.name == "Pashto::Words");
    check!(d.level == 2);
    check!((d.new, d.learn, d.review) == (12, 3, 20));
    check!(calls(&dir).trim() == "ARGV decks");

    // A reply of any other shape is refused, whole.
    put(&dir, "decks.json", r#"{"ok":true,"decks":"none","due_total":1}"#);
    check!(matches!(anki_decks(), Err(AnkiError::Bad(_))));
    put(&dir, "decks.json", "not json at all");
    check!(matches!(anki_decks(), Err(AnkiError::Bad(_))));
}

fn config_dirs_become_args() {
    let dir = setup("dirs");
    anki_set_test_config(Some(AnkiConfig {
        bin: dir.join("fake-anki-sync.sh").to_string_lossy().into_owned(),
        col_dir: "/x/col dir".to_string(),
        media_dir: "/x/media".to_string(),
        ..AnkiConfig::default()
    }));
    check!(anki_decks().is_ok());
    check!(calls(&dir).trim() == "ARGV --col-dir /x/col dir --media-dir /x/media decks");
    check!(anki_media_dir() == PathBuf::from("/x/media"));
    anki_set_test_config(None);
    check!(anki_media_dir().is_absolute());
}

fn status_and_sync_parse() {
    let dir = setup("status");
    let st = anki_status().expect("status");
    check!(st == AnkiStatus { logged_in: true, has_collection: true, last_sync: 1_765_900_000, due: 37, unsynced: 4 });

    check!(matches!(anki_sync(), Ok(SyncResult::Synced { media_ok: true, ref server_message, .. }) if server_message.is_empty()));
    put(&dir, "sync.json", r#"{"ok":true,"result":"synced","server_message":"Hello from AnkiWeb","media":"failed","new_endpoint":"https://x/"}"#);
    check!(anki_sync() == Ok(SyncResult::Synced { media_ok: false, server_message: "Hello from AnkiWeb".to_string(), counts: None }));

    // A full sync is only reported, never done: the choice is the owner's.
    put(&dir, "sync.json", &std::fs::read_to_string(dir.join("sync-full-required.json")).unwrap());
    check!(anki_sync() == Ok(SyncResult::FullRequired { upload_ok: true, download_ok: true, unsynced: 4 }));
    put(&dir, "sync.json", r#"{"ok":true,"result":"full_required","upload_ok":false,"download_ok":true,"unsynced":0}"#);
    check!(anki_sync() == Ok(SyncResult::FullRequired { upload_ok: false, download_ok: true, unsynced: 0 }));
    put(&dir, "sync.json", r#"{"ok":true,"result":"sideways"}"#);
    check!(matches!(anki_sync(), Err(AnkiError::Bad(_))));

    check!(anki_full_download().is_ok());
    check!(anki_full_upload_confirmed().is_ok());
    check!(anki_logout().is_ok());
    let log = calls(&dir);
    check!(log.lines().any(|l| l == "ARGV full-download"));
    check!(log.lines().any(|l| l == "ARGV full-upload --confirm-replace-ankiweb"));
    check!(log.lines().any(|l| l == "ARGV logout"));

    // Unknown fields are ignored; a failed media pass after a download is not an error.
    put(&dir, "full-download.json", r#"{"ok":true,"media":"failed","extra":[1,2,{"a":null}]}"#);
    check!(anki_full_download().is_ok());
}

/// The helper's counts (Task 12) come through as numbers, in a sync and in the two full syncs.
fn sync_counts_parsed() {
    let dir = setup("counts");
    check!(
        anki_sync()
            == Ok(SyncResult::Synced {
                media_ok: true,
                server_message: String::new(),
                counts: Some(SyncCounts { sent: 5, received: 3, removed_there: 1, removed_here: 2, media_up: 0, media_down: 2 })
            })
    );
    // A quiet sync is zeros, which is not the same as no numbers.
    put(&dir, "sync.json", r#"{"ok":true,"result":"synced","server_message":"","media":"done","sent":0,"received":0,"removed_there":0,"removed_here":0,"media_up":0,"media_down":0}"#);
    check!(matches!(anki_sync(), Ok(SyncResult::Synced { counts: Some(c), .. }) if c == SyncCounts::default()));
    check!(anki_full_download() == Ok(Some(FullCounts { cards: 120, media_up: 0, media_down: 4 })));
    check!(anki_full_upload_confirmed() == Ok(Some(FullCounts { cards: 118, media_up: 3, media_down: 0 })));
    // Through the background worker too.
    anki_bg_reset();
    check!(anki_bg_start(AnkiBgJob::FullDownload));
    check!(wait_bg() == Some(AnkiBgDone::Full(Ok(Some(FullCounts { cards: 120, media_up: 0, media_down: 4 })))));
    check!(anki_bg_start(AnkiBgJob::Sync));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Sync(Ok(SyncResult::Synced { counts: Some(_), .. })))));
}

/// An older helper sends no numbers: unknown, never zeros.
fn old_helper_has_no_counts() {
    let dir = setup("old-helper");
    put(&dir, "sync.json", r#"{"ok":true,"result":"synced","server_message":"","media":"done"}"#);
    check!(anki_sync() == Ok(SyncResult::Synced { media_ok: true, server_message: String::new(), counts: None }));
    put(&dir, "full-download.json", r#"{"ok":true,"media":"done"}"#);
    put(&dir, "full-upload.json", r#"{"ok":true,"media":"done"}"#);
    check!(anki_full_download() == Ok(None));
    check!(anki_full_upload_confirmed() == Ok(None));
    // Only one of the two main numbers: still unknown.
    put(&dir, "sync.json", r#"{"ok":true,"result":"synced","sent":2}"#);
    check!(matches!(anki_sync(), Ok(SyncResult::Synced { counts: None, .. })));
}

fn error_kinds_map() {
    let dir = setup("kinds");
    let table: [(&str, AnkiError); 7] = [
        ("auth", AnkiError::Auth),
        ("network", AnkiError::Network),
        ("busy", AnkiError::Busy),
        ("no_collection", AnkiError::NoCollection),
        ("no_login", AnkiError::NoLogin),
        ("refused", AnkiError::Refused),
        ("other", AnkiError::Bad("it broke".to_string())),
    ];
    put(&dir, "status.exit", "2");
    for (kind, want) in table.iter() {
        put(&dir, "status.json", &format!(r#"{{"ok":false,"error":"{kind}","message":"it broke"}}"#));
        let got = anki_status();
        check!(got == Err(want.clone()));
        // Every error has words for a toast.
        check!(!want.message().is_empty());
    }
    // A kind the runner does not know is the helper's own message.
    put(&dir, "status.json", r#"{"ok":false,"error":"brand_new","message":"Something new"}"#);
    check!(anki_status() == Err(AnkiError::Bad("Something new".to_string())));
    // Failure without a JSON object: the exit code (stderr is the next test's).
    put(&dir, "status.json", "");
    put(&dir, "status.exit", "1");
    check!(matches!(anki_status(), Err(AnkiError::Bad(m)) if !m.is_empty()));
    // A reply that says ok:false is a failure even when the exit code says success.
    put(&dir, "status.json", r#"{"ok":false,"error":"busy","message":"locked"}"#);
    put(&dir, "status.exit", "0");
    check!(anki_status() == Err(AnkiError::Busy));
    // The messages of the kinds differ, and a Bad one is its text.
    check!(AnkiError::Bad("Custom text".to_string()).message() == "Custom text");
    check!(AnkiError::Auth.message() != AnkiError::Network.message());
    check!(AnkiError::Busy.message() != AnkiError::NoLogin.message());
}

fn password_never_on_argv() {
    let dir = setup("login");
    check!(anki_login("me@example.com", "s3cret-pass") == Ok(()));
    let log = calls(&dir);
    check!(log.lines().any(|l| l == "ARGV login"));
    for l in log.lines().filter(|l| l.starts_with("ARGV")) {
        check!(!l.contains("s3cret-pass"));
        check!(!l.contains("me@example.com"));
    }
    check!(log.lines().any(|l| l == "STDIN me@example.com"));
    check!(log.lines().any(|l| l == "STDIN s3cret-pass"));
    // The message of a refused sign-in never has it either.
    put(&dir, "login.json", r#"{"ok":false,"error":"auth","message":"bad password s3cret-pass"}"#);
    put(&dir, "login.exit", "2");
    let e = anki_login("me@example.com", "s3cret-pass").unwrap_err();
    check!(e == AnkiError::Auth);
    check!(!e.message().contains("s3cret-pass"));
    // A line break would split the two lines the helper reads: refused before anything runs.
    let before = calls(&dir);
    check!(matches!(anki_login("me@example.com", "a\nb"), Err(AnkiError::Bad(_))));
    check!(matches!(anki_login("me\n@example.com", "ab"), Err(AnkiError::Bad(_))));
    check!(calls(&dir) == before);
}

fn stderr_is_scrubbed() {
    let dir = setup("scrub");
    std::fs::remove_file(dir.join("status.json")).unwrap();
    put(&dir, "status.stderr", "sync failed: hkey=abc123 and password=hunter2 at https://user:pw@sync.example/x?token=zzz9\n");
    put(&dir, "status.exit", "1");
    let e = anki_status().unwrap_err();
    let m = e.message();
    check!(matches!(e, AnkiError::Bad(_)));
    check!(!m.contains("abc123"));
    check!(!m.contains("hunter2"));
    check!(!m.contains("zzz9"));
    check!(m.contains("sync failed"));
    // The helper's own message field gets the same treatment.
    put(&dir, "status.stderr", "");
    put(&dir, "status.json", r#"{"ok":false,"error":"other","message":"bad \"hkey\": \"k-77\" skey=s-88 done"}"#);
    put(&dir, "status.exit", "2");
    let m = anki_status().unwrap_err().message();
    check!(!m.contains("k-77") && !m.contains("s-88"));
    check!(m.contains("done"));
    // Long output is cut to a toast's size.
    put(&dir, "status.stderr", &"x".repeat(5000));
    put(&dir, "status.json", "");
    put(&dir, "status.exit", "1");
    check!(anki_status().unwrap_err().message().len() <= 300);
}

fn timeout_kills_child() {
    let dir = setup("timeout");
    anki_set_test_config(Some(AnkiConfig {
        bin: dir.join("fake-anki-sync.sh").to_string_lossy().into_owned(),
        local_timeout_ms: 300,
        network_timeout_ms: 300,
        sync_timeout_ms: 300,
        full_timeout_ms: 300,
        reply_timeout_ms: 300,
        ..AnkiConfig::default()
    }));
    put(&dir, "status.sleep", "20");
    let t0 = std::time::Instant::now();
    check!(anki_status() == Err(AnkiError::Timeout));
    check!(t0.elapsed().as_millis() < 3000);
    check!(!AnkiError::Timeout.message().is_empty());
    // The same wall clock holds for a command that dribbles output forever.
    put(&dir, "sync.sleep", "20");
    let t0 = std::time::Instant::now();
    check!(anki_sync() == Err(AnkiError::Timeout));
    check!(t0.elapsed().as_millis() < 3000);
}

/// A sync may run far longer than a login (a big media transfer still progressing): its limit is its own, and the
/// default is as long as a full sync's.
fn sync_has_its_own_longer_limit() {
    let c = AnkiConfig::default();
    check!(c.sync_timeout_ms > c.network_timeout_ms);
    check!(c.sync_timeout_ms == ANKI_SYNC_TIMEOUT_MS && ANKI_SYNC_TIMEOUT_MS >= 600_000);
    // (a short network limit does not cut a sync that is still working)
    let dir = setup("synclimit");
    anki_set_test_config(Some(AnkiConfig {
        bin: dir.join("fake-anki-sync.sh").to_string_lossy().into_owned(),
        network_timeout_ms: 300,
        sync_timeout_ms: 5_000,
        ..AnkiConfig::default()
    }));
    put(&dir, "sync.delay", "1");
    check!(matches!(anki_sync(), Ok(SyncResult::Synced { .. })));
}

fn output_is_capped() {
    let dir = setup("cap");
    // More than 4 MiB of stdout is refused, not held.
    let big = format!(r#"{{"ok":true,"decks":[],"due_total":0,"pad":"{}"}}"#, "y".repeat(5 * 1024 * 1024));
    put(&dir, "decks.json", &big);
    check!(matches!(anki_decks(), Err(AnkiError::Bad(_))));
}

fn session_next_answer_undo() {
    let dir = setup("session");
    let mut s = AnkiSession::start(1_700_000_000_002).expect("start");
    let c = s.next().expect("next").expect("a card");
    check!(c.id == 1_700_000_000_101);
    check!(c.counts == [12, 3, 20]);
    check!(c.q.contains("\u{645}\u{627}\u{634}\u{648}\u{645}"));
    check!(c.a.contains("boy"));
    check!(c.sounds_q == vec!["a.mp3".to_string()] && c.sounds_a.is_empty());
    check!(c.buttons == ["<1m", "<6m", "1d", "4d"].map(String::from));

    check!(s.answer(c.id, 3, 4200).is_ok());
    check!(s.undo() == Ok(1_700_000_000_101));
    let again = s.next().expect("next after undo").expect("the same card");
    check!(again.id == c.id);
    check!(matches!(s.next(), Ok(None)));
    check!(matches!(s.answer(c.id, 0, 10), Err(AnkiError::Bad(_))));
    check!(matches!(s.answer(c.id, 5, 10), Err(AnkiError::Bad(_))));
    s.quit();

    let log = calls(&dir);
    check!(log.lines().next() == Some("ARGV serve --deck 1700000000002"));
    let stdin: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("STDIN ")).collect();
    check!(
        stdin
            == [
                r#"{"cmd":"next"}"#,
                r#"{"cmd":"answer","id":1700000000101,"rating":3,"ms":4200}"#,
                r#"{"cmd":"undo"}"#,
                r#"{"cmd":"next"}"#,
                r#"{"cmd":"next"}"#,
                r#"{"cmd":"quit"}"#,
            ]
    );
}

fn card_parses_autoplay() {
    // the deck's options: Anki's "don't play audio automatically" negated, and "skip question when replaying
    // answer" negated; both come with every card
    let dir = setup("autoplay");
    put(&dir, "serve-next-1.json", r#"{"ok":true,"card":{"id":3,"counts":[1,2,3],"q":"","a":"","sounds_q":["a.mp3"],"sounds_a":["b.mp3"],"buttons":["a","b","c","d"],"autoplay":false,"replay_q":false}}"#);
    put(&dir, "serve-next-2.json", r#"{"ok":true,"card":{"id":4,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"],"autoplay":true,"replay_q":true}}"#);
    let mut s = AnkiSession::start(1_700_000_000_002).expect("start");
    let c = s.next().expect("next").expect("a card");
    check!(!c.autoplay && !c.replay_q);
    let c = s.next().expect("next").expect("a card");
    check!(c.autoplay && c.replay_q);
    s.quit();
}

fn card_without_autoplay_keys_defaults_true() {
    // an older helper sends neither: Anki's own defaults (play, and replay the question with the answer)
    let dir = setup("autoplay_old");
    put(&dir, "serve-next-1.json", r#"{"ok":true,"card":{"id":3,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"]}}"#);
    let mut s = AnkiSession::start(1_700_000_000_002).expect("start");
    let c = s.next().expect("next").expect("a card");
    check!(c.autoplay && c.replay_q);
    s.quit();
}

fn card_reads_info_and_deck() {
    let dir = setup("info_deck");
    put(
        &dir,
        "serve-next-1.json",
        r#"{"ok":true,"card":{"id":3,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"],"info":[{"name":"Background Info","html":"<p>x</p>"}],"deck":"Pashto::Words"}}"#,
    );
    put(
        &dir,
        "serve-next-2.json",
        r#"{"ok":true,"card":{"id":4,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"],"info":[42,"str",null,{"name":"NoHtml"},{"html":"<p>no name</p>"},{"name":1,"html":"x"},{"name":"Note","html":"<p>ok</p>"}],"deck":""}}"#,
    );
    put(
        &dir,
        "serve-next-3.json",
        r#"{"ok":true,"card":{"id":5,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"],"info":"not-an-array"}}"#,
    );
    let mut s = AnkiSession::start(1_700_000_000_002).expect("start");
    let c = s.next().expect("next 1").expect("a card");
    check!(c.info == vec![("Background Info".to_string(), "<p>x</p>".to_string())]);
    check!(c.deck == Some("Pashto::Words".to_string()));
    let c = s.next().expect("next 2").expect("a card");
    check!(c.info == vec![("Note".to_string(), "<p>ok</p>".to_string())]);
    check!(c.deck.is_none());
    let c = s.next().expect("next 3").expect("a card");
    check!(c.info.is_empty());
    check!(c.deck.is_none());
    s.quit();
}

fn card_without_new_keys_has_no_info() {
    let _dir = setup("info_old");
    let mut s = AnkiSession::start(1_700_000_000_002).expect("start");
    let c = s.next().expect("next").expect("a card");
    check!(c.info.is_empty());
    check!(c.deck.is_none());
    s.quit();
}

fn card_info_is_capped() {
    use grimoire::anki_card::CARD_HTML_MAX;
    let dir = setup("info_cap");
    let entries: Vec<String> = (0..20).map(|i| format!(r#"{{"name":"f{i}","html":"<p>{i}</p>"}}"#)).collect();
    let card1 = format!(
        r#"{{"ok":true,"card":{{"id":3,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"],"info":[{}]}}}}"#,
        entries.join(",")
    );
    put(&dir, "serve-next-1.json", &card1);

    // 300 KiB HTML with a 3-byte UTF-8 char straddling CARD_HTML_MAX.
    let mut big = "a".repeat(CARD_HTML_MAX - 1);
    big.push('\u{20AC}'); // bytes at CARD_HTML_MAX-1 .. CARD_HTML_MAX+2
    big.push_str(&"b".repeat(300 * 1024 - CARD_HTML_MAX));
    let card2 = format!(
        r#"{{"ok":true,"card":{{"id":4,"counts":[1,2,3],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"],"info":[{{"name":"Big","html":"{big}"}}]}}}}"#
    );
    put(&dir, "serve-next-2.json", &card2);

    let mut s = AnkiSession::start(1_700_000_000_002).expect("start");
    let c = s.next().expect("next 1").expect("a card");
    check!(INFO_FIELDS_MAX == 16);
    check!(c.info.len() == INFO_FIELDS_MAX);
    check!(c.info[0] == ("f0".to_string(), "<p>0</p>".to_string()));
    check!(c.info[15] == ("f15".to_string(), "<p>15</p>".to_string()));

    let c = s.next().expect("next 2").expect("a card");
    check!(c.info.len() == 1);
    let html = &c.info[0].1;
    check!(html.len() <= CARD_HTML_MAX);
    check!(html.len() == CARD_HTML_MAX - 1);
    check!(std::str::from_utf8(html.as_bytes()).is_ok());
    check!(html.chars().all(|ch| ch == 'a'));
    s.quit();
}

fn decks_read_filtered() {
    let dir = setup("decks_filtered");
    let (decks, _) = anki_decks().expect("fixture decks");
    check!(decks.iter().all(|d| !d.filtered));

    put(
        &dir,
        "decks.json",
        r#"{"ok":true,"decks":[{"id":1,"name":"Custom","level":0,"new":0,"learn":0,"review":5,"filtered":true},{"id":2,"name":"Regular","level":0,"new":1,"learn":0,"review":0,"filtered":false},{"id":3,"name":"OldHelper","level":0,"new":0,"learn":0,"review":0}],"due_total":6}"#,
    );
    let (decks, _) = anki_decks().expect("scripted decks");
    check!(decks.len() == 3);
    check!(decks[0].filtered);
    check!(!decks[1].filtered);
    check!(!decks[2].filtered);
}

fn session_errors_and_drop() {
    // A helper that refuses the session (no deck, no collection, or the lock held) answers like a
    // one-shot and exits: the first request reports it.
    let dir = setup("session-err");
    put(&dir, "serve.json", r#"{"ok":false,"error":"no_collection","message":"no collection"}"#);
    let mut s = AnkiSession::start(5).expect("spawns");
    check!(s.next().err() == Some(AnkiError::NoCollection));
    check!(s.next().is_err());
    drop(s);
    put(&dir, "serve.json", r#"{"ok":false,"error":"busy","message":"locked"}"#);
    let mut s = AnkiSession::start(5).expect("spawns");
    check!(s.next().err() == Some(AnkiError::Busy));
    drop(s);
    std::fs::remove_file(dir.join("serve.json")).unwrap();

    // An error reply to a request is the request's error; the session lives on.
    put(&dir, "serve-next-1.json", r#"{"ok":false,"error":"other","message":"nothing to undo"}"#);
    let mut s = AnkiSession::start(5).expect("start");
    check!(s.undo() == Err(AnkiError::Bad("nothing to undo".to_string())));
    check!(s.answer(7, 3, 10).is_ok());
    // Dropping a session says quit, as quit() does.
    drop(s);
    let log = calls(&dir);
    check!(log.lines().filter(|l| *l == r#"STDIN {"cmd":"quit"}"#).count() >= 1);

    // A reply that never comes ends the session, in the time asked for.
    let dir = setup("session-slow");
    anki_set_test_config(Some(AnkiConfig {
        bin: dir.join("fake-anki-sync.sh").to_string_lossy().into_owned(),
        reply_timeout_ms: 300,
        ..AnkiConfig::default()
    }));
    put(&dir, "serve-next-1.sleep", "5");
    let mut s = AnkiSession::start(5).expect("start");
    let t0 = std::time::Instant::now();
    check!(s.next().err() == Some(AnkiError::Timeout));
    check!(t0.elapsed().as_millis() < 3000);
    check!(s.next().is_err());
    drop(s);

    // A reply that is not JSON, or a card that is not whole, is refused.
    let dir = setup("session-bad");
    put(&dir, "serve-next-1.json", "this is not json");
    let mut s = AnkiSession::start(5).expect("start");
    check!(matches!(s.next(), Err(AnkiError::Bad(_))));
    drop(s);
    put(&dir, "serve-next-1.json", r#"{"ok":true,"card":{"id":3,"counts":[1,2],"q":"","a":"","sounds_q":[],"sounds_a":[],"buttons":["a","b","c","d"]}}"#);
    let mut s = AnkiSession::start(5).expect("start");
    check!(matches!(s.next(), Err(AnkiError::Bad(_))));
    drop(s);
}

// Grimoire runs with SIGPIPE at its default action (mainloop.rs), which kills the process that
// writes to a pipe nobody reads. A helper that has left must cost a request, not the app.
fn dead_helper_does_not_raise_sigpipe() {
    let dir = setup("sigpipe");
    put(&dir, "serve.json", r#"{"ok":false,"error":"busy","message":"locked"}"#);
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let mut s = AnkiSession::start(5).expect("spawns");
    std::thread::sleep(std::time::Duration::from_millis(400)); // the fake has printed and gone
    check!(s.next().err() == Some(AnkiError::Busy));
    check!(s.answer(1, 3, 10).is_err());
    check!(s.undo().is_err());
    drop(s);
    // The same for a login whose helper does not read its stdin.
    put(&dir, "login.json", r#"{"ok":false,"error":"auth","message":"no"}"#);
    check!(anki_login("a@b.c", &"p".repeat(200_000)).is_err());
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
}

fn bg_single_flight() {
    let dir = setup("bg");
    anki_bg_reset();
    check!(!anki_bg_busy());
    check!(anki_bg_poll().is_none());
    put(&dir, "sync.sleep", "1");
    check!(anki_bg_start(AnkiBgJob::Sync));
    check!(anki_bg_busy());
    check!(!anki_bg_start(AnkiBgJob::Status));
    check!(!anki_bg_start(AnkiBgJob::Decks));
    check!(anki_bg_poll().is_none());
    let done = wait_bg();
    check!(matches!(done, Some(AnkiBgDone::Sync(Ok(SyncResult::Synced { .. })))) || matches!(done, Some(AnkiBgDone::Sync(Err(_)))));
    check!(!anki_bg_busy());
    check!(anki_bg_poll().is_none());

    std::fs::remove_file(dir.join("sync.sleep")).unwrap();
    check!(anki_bg_start(AnkiBgJob::Sync));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Sync(Ok(SyncResult::Synced { media_ok: true, .. })))));
    check!(anki_bg_start(AnkiBgJob::Status));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Status(Ok(s))) if s.due == 37));
    check!(anki_bg_start(AnkiBgJob::Decks));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Decks(Ok((d, 37)))) if d.len() == 3));
    check!(anki_bg_start(AnkiBgJob::FullDownload));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Full(Ok(_)))));
    check!(anki_bg_start(AnkiBgJob::FullUpload));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Full(Ok(_)))));
    check!(anki_bg_start(AnkiBgJob::Login { email: "me@example.com".to_string(), password: "pw-bg".to_string() }));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Done(Ok(())))));
    check!(anki_bg_start(AnkiBgJob::Logout));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Done(Ok(())))));
    let log = calls(&dir);
    check!(log.lines().any(|l| l == "ARGV full-upload --confirm-replace-ankiweb"));
    check!(log.lines().any(|l| l == "STDIN pw-bg"));
    check!(!log.lines().any(|l| l.starts_with("ARGV") && l.contains("pw-bg")));

    // A helper that is not there is an answer too, not a stuck worker.
    anki_set_test_config(Some(AnkiConfig { bin: "/nonexistent/anki-sync".to_string(), ..AnkiConfig::default() }));
    check!(anki_bg_start(AnkiBgJob::Status));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Status(Err(AnkiError::NotInstalled)))));
}

/// A finished job's answer is never dropped by a new job, a job's Debug leaves a password out, and a
/// job that is dropped (refused, never run) has wiped it.
fn bg_keeps_results_and_hides_the_password() {
    let dir = setup("bg-keep");
    anki_bg_reset();
    check!(anki_bg_start(AnkiBgJob::Status));
    let t0 = std::time::Instant::now();
    while anki_bg_busy() && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // (finished, not collected: nothing new starts over it)
    check!(!anki_bg_start(AnkiBgJob::Decks));
    check!(!anki_bg_start(AnkiBgJob::Login { email: "me@example.com".to_string(), password: "hunter-two".to_string() }));
    check!(matches!(wait_bg(), Some(AnkiBgDone::Status(Ok(_)))));
    check!(anki_bg_poll().is_none());
    check!(!calls(&dir).contains("hunter-two"));
    // Debug
    let job = AnkiBgJob::Login { email: "me@example.com".to_string(), password: "hunter-two".to_string() };
    let shown = format!("{job:?}");
    check!(shown.contains("me@example.com"));
    check!(!shown.contains("hunter-two"));
    check!(shown.contains("redacted"));
    // Dropped: the password is gone from the String's own bytes.
    let mut job = std::mem::ManuallyDrop::new(AnkiBgJob::Login { email: "e".to_string(), password: "hunter-two".to_string() });
    unsafe { std::mem::ManuallyDrop::drop(&mut job) };
    check!(matches!(&*job, AnkiBgJob::Login { password, .. } if password.is_empty()));
    check!(matches!(wait_after_nothing(), None));
}

fn wait_after_nothing() -> Option<AnkiBgDone> {
    anki_bg_poll()
}

fn wait_bg() -> Option<AnkiBgDone> {
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 10 {
        if let Some(d) = anki_bg_poll() {
            return Some(d);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    None
}

#[test]
fn test_anki_sync() {
    run!(not_installed_when_bin_missing);
    run!(decks_parse);
    run!(config_dirs_become_args);
    run!(status_and_sync_parse);
    run!(sync_counts_parsed);
    run!(old_helper_has_no_counts);
    run!(error_kinds_map);
    run!(password_never_on_argv);
    run!(stderr_is_scrubbed);
    run!(timeout_kills_child);
    run!(sync_has_its_own_longer_limit);
    run!(output_is_capped);
    run!(session_next_answer_undo);
    run!(card_parses_autoplay);
    run!(card_without_autoplay_keys_defaults_true);
    run!(card_reads_info_and_deck);
    run!(card_without_new_keys_has_no_info);
    run!(card_info_is_capped);
    run!(decks_read_filtered);
    run!(session_errors_and_drop);
    run!(dead_helper_does_not_raise_sigpipe);
    run!(bg_single_flight);
    run!(bg_keeps_results_and_hides_the_password);
    anki_set_test_config(None);
    done();
}

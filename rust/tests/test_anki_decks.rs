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
}

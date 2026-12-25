// test_anki_review.rs: the review's session notebook (editor/anki.rs `anki_session_notebook`): one page, whatever the
// owner's copy grew to (two-finger page turns once added pages to it). The rest of review mode (Back, the band, the
// reading history) is the zz_anki_back and zz_anki_review scenarios.
mod testlib;
use grimoire::anki_audio::{replay_sounds, sounds_for, Note, ReviewAudio, Toast};
use grimoire::anki_decks::anki_cache_get;
use grimoire::anki_sync::CardView;
use grimoire::editor::anki_session_notebook;
use grimoire::prelude::*;
use std::path::PathBuf;
use testlib::*;

fn session_notebook_keeps_one_page() {
    let root = PathBuf::from(tl_tmp()).join(format!("anki-review-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    check!(store_init(root.to_str().unwrap()) == 0);
    store_set_device(300.0, 600, 800);

    let id = anki_session_notebook().unwrap();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.npages() == 1);
    let first = nb.page_ids[0];
    check!(anki_cache_get("notebook").as_deref() == Some(id.as_str()));

    // the owner's notebook grew to three pages
    check!(store_add_page(&mut nb, 1, PAPER_BLANK) == 0);
    check!(store_add_page(&mut nb, 2, PAPER_BLANK) == 0);
    check!(nb.npages() == 3);

    // the next review start trims it back: the same notebook, its first page
    let again = anki_session_notebook().unwrap();
    check!(again == id);
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.npages() == 1);
    check!(nb.page_ids[0] == first);
}

// ---- the review's audio (anki_audio.rs): the rules of a session, against the audio thread with a fake player ----

fn card(q: &[&str], a: &[&str], replay_q: bool) -> CardView {
    CardView {
        id: 1,
        counts: [1, 0, 0],
        q: String::new(),
        a: String::new(),
        sounds_q: q.iter().map(|s| s.to_string()).collect(),
        sounds_a: a.iter().map(|s| s.to_string()).collect(),
        autoplay: true,
        replay_q,
        buttons: Default::default(),
        info: Vec::new(),
        deck: None,
    }
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn sounds_follow_the_deck() {
    // what plays by itself: each side's own sounds (Anki's Show answer plays only the answer's)
    let c = card(&["q.mp3"], &["a.mp3"], true);
    check!(sounds_for(&c, false) == names(&["q.mp3"]));
    check!(sounds_for(&c, true) == names(&["a.mp3"]));
    check!(sounds_for(&card(&["q.mp3"], &[], true), true).is_empty());
    check!(sounds_for(&card(&[], &["a.mp3"], true), false).is_empty());
    // what Play replays: on the answer, the question's first when the deck replays it (`replay_q`)
    check!(replay_sounds(&c, false) == names(&["q.mp3"]));
    check!(replay_sounds(&c, true) == names(&["q.mp3", "a.mp3"]));
    check!(replay_sounds(&card(&["q.mp3"], &["a.mp3"], false), true) == names(&["a.mp3"]));
    check!(replay_sounds(&card(&["q.mp3"], &[], true), true) == names(&["q.mp3"]));
    check!(replay_sounds(&card(&["q.mp3"], &[], false), true).is_empty());
}

fn audio_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
}

/// A fake player writing to a file of its own, earbuds as `hp`, the fixtures' media folder.
fn fake_player(name: &str, hp: &str) -> PathBuf {
    let out = PathBuf::from(tl_tmp()).join(format!("anki-audio-{}-{}.pcm", std::process::id(), name));
    let _ = std::fs::remove_file(&out);
    std::env::set_var("GRIMOIRE_AUDIO_SINK", audio_fixture("audio/fake-sink.sh"));
    std::env::set_var("GRIMOIRE_AUDIO_OUT", &out);
    std::env::set_var("GRIMOIRE_AUDIO_HEADPHONES", hp);
    std::env::remove_var("GRIMOIRE_AUDIO_DIE_AFTER");
    std::env::set_var("GRIMOIRE_ANKI_MEDIA_DIR", audio_fixture("anki/media"));
    out
}

/// Ticks until `done(audio)` or `secs` pass; every note the ticks gave, joined.
fn tick_until(a: &mut ReviewAudio, secs: u64, done: impl Fn(&ReviewAudio) -> bool) -> (bool, Vec<Toast>) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut toasts = Vec::new();
    loop {
        let Note { toast, .. } = a.tick();
        toasts.extend(toast);
        if done(a) {
            return (true, toasts);
        }
        if std::time::Instant::now() >= end {
            return (false, toasts);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn playing(a: &ReviewAudio) -> bool {
    a.state().starts_with("playing:")
}

fn alive(pid: &str) -> bool {
    std::path::Path::new(&format!("/proc/{}", pid.trim())).exists()
}

fn front_plays_and_end_leaves_no_player() {
    let out = fake_player("happy", "1");
    let mut a = ReviewAudio::new();
    check!(a.available() && a.state() == "off");
    // the first card has sounds: the earbuds are looked for, the stream armed, and the autoplay waits for the look
    a.start(true);
    let n = a.play(names(&["word1.mp3"]), false);
    check!(!n.changed); // (it waits for the look: nothing plays yet)
    check!(tick_until(&mut a, 5, playing).0);
    check!(a.plays() == 1 && a.last() == "word1.mp3");
    // the sound is heard after the warm-up and ends: the stream stays open, nothing is paused
    check!(tick_until(&mut a, 12, |a| a.state() == "armed").0);
    check!(!a.paused() && a.toasts() == 0);
    let bytes = std::fs::read(&out).unwrap_or_default();
    check!(bytes.len() > 44_100 * 4 * 3 && bytes.iter().any(|b| *b != 0));
    // the Play button again, then a stop of it (a grade): silence at once on the UI side, the stream open
    check!(a.play(names(&["word1.mp3", "word2.mp3"]), true).changed);
    check!(playing(&a) && a.plays() == 2 && a.last() == "word1.mp3,word2.mp3");
    check!(a.stop().changed);
    check!(a.state() == "armed");
    // (the replaced sound's late Finished is not the new sound's)
    check!(a.play(names(&["word2.mp3"]), false).changed);
    let t = a.state();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let _ = a.tick();
    check!(a.state() == t);
    let pid = std::fs::read_to_string(format!("{}.pid", out.display())).unwrap();
    check!(alive(&pid));
    // leaving: off at once, the player reaped soon
    let _ = a.end();
    check!(a.state() == "off");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while alive(&pid) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    check!(!alive(&pid));
}

fn missing_sound_skips_quietly() {
    let _ = fake_player("missing", "1");
    let mut a = ReviewAudio::new();
    a.start(true);
    let _ = a.play(names(&["gone.mp3", "word2.mp3"]), false);
    let (ok, toasts) = tick_until(&mut a, 5, playing);
    check!(ok && toasts.is_empty());
    let (ok, toasts) = tick_until(&mut a, 12, |a| a.state() == "armed");
    check!(ok && toasts.is_empty() && !a.paused() && a.toasts() == 0);
    // a card whose every sound is missing plays nothing and says nothing
    let _ = a.play(names(&["gone.mp3"]), false);
    let (ok, toasts) = tick_until(&mut a, 5, |a| a.state() == "armed" && a.plays() == 2);
    check!(ok && toasts.is_empty());
    let _ = a.end();
}

fn no_headphones_toasts_once() {
    let _ = fake_player("nohp", "0");
    let mut a = ReviewAudio::new();
    a.start(true);
    let _ = a.play(names(&["word1.mp3"]), false);
    let (ok, toasts) = tick_until(&mut a, 5, |a| a.toasts() == 1);
    check!(ok && toasts == vec![Toast::NoHeadphones]);
    check!(a.state() == "off" && a.plays() == 0);
    // the next card, and a Play tap: asked again, still none, no second toast, nothing opened
    let _ = a.play(names(&["word1.mp3"]), false);
    let _ = a.play(names(&["word1.mp3"]), true);
    let (_, toasts) = tick_until(&mut a, 1, |_| false);
    check!(toasts.is_empty() && a.toasts() == 1 && a.state() == "off" && a.plays() == 0);
    // the earbuds get connected meanwhile: the next Play plays
    std::env::set_var("GRIMOIRE_AUDIO_HEADPHONES", "1");
    let _ = a.play(names(&["word1.mp3"]), true);
    check!(tick_until(&mut a, 5, playing).0 && a.plays() == 1);
    let _ = a.end();
}

fn output_failure_pauses_session() {
    let _ = fake_player("die", "1");
    std::env::set_var("GRIMOIRE_AUDIO_DIE_AFTER", "100000");
    let mut a = ReviewAudio::new();
    a.start(true);
    let _ = a.play(names(&["word1.mp3"]), false);
    let (ok, toasts) = tick_until(&mut a, 8, |a| a.paused());
    check!(ok && toasts == vec![Toast::Stopped]);
    check!(a.state() == "paused" && a.toasts() == 1);
    // no automatic sound for the rest of the session
    let plays = a.plays();
    let n = a.play(names(&["word1.mp3"]), false);
    check!(!n.changed && a.plays() == plays);
    // a Play tap tries once; the player dies again: paused again
    let n = a.play(names(&["word1.mp3"]), true);
    check!(n.changed);
    let (ok, _) = tick_until(&mut a, 10, |a| a.plays() == plays + 1 && a.paused());
    check!(ok);
    std::env::remove_var("GRIMOIRE_AUDIO_DIE_AFTER");
    let _ = a.end();
}

#[test]
fn test_anki_review() {
    run!(session_notebook_keeps_one_page);
    run!(sounds_follow_the_deck);
    run!(front_plays_and_end_leaves_no_player);
    run!(missing_sound_skips_quietly);
    run!(no_headphones_toasts_once);
    run!(output_failure_pauses_session);
    done();
}

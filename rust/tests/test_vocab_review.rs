//! Vocabulary cards: the review screen's session (vocab_review.rs): due cards, Reveal, Knew it / Missed, the
//! repeat of a missed card, the end line, and the drawn controls' sizes.

mod testlib;
use grimoire::prelude::*;
use grimoire::vocab_deck::*;
use grimoire::vocab_review::*;
use std::path::PathBuf;
use testlib::*;

fn card(word: &str) -> NewCard {
    NewCard { word: word.into(), lemma: word.into(), pos: "noun".into(), sense: "a sense".into(), example: "An example.".into(), translation: String::new(), lang: "en".into(), nb_id: "nb1".into(), page_id: 4 }
}

fn deck_dir(tag: &str, words: &[&str], due: i64) -> PathBuf {
    let d = PathBuf::from(tl_tmp()).join(format!("vocab-review-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut deck = Deck::default();
    for w in words {
        deck_add(&mut deck, card(w), due);
    }
    deck_save(&d, &deck).unwrap();
    d
}

fn session_grades_and_repeats() {
    let dir = deck_dir("session", &["a", "b", "c"], 100);
    let mut r = VocabReview::default();
    review_start(&mut r, dir.clone(), 100);
    check!(r.open && r.queue.len() == 3 && review_current(&r).map(|c| c.word.as_str()) == Some("a"));
    check!(review_probe(&r, "revealed").as_deref() == Some("no"));
    check!(review_act(&mut r, 2) == VrResult::Changed && r.revealed);
    // Knew it: a is due tomorrow, saved at once
    review_answer(&mut r, true);
    check!(!r.revealed && r.reviewed == 1 && deck_load(&dir).cards[0].due_day == 101);
    // Missed: b comes back at the end, graded once only
    review_answer(&mut r, false);
    check!(r.queue.iter().map(|id| r.deck.cards.iter().find(|c| c.id == *id).unwrap().word.clone()).collect::<Vec<_>>() == vec!["c", "b"]);
    check!(deck_load(&dir).cards[1].lapses == 1 && deck_load(&dir).cards[1].due_day == 101);
    review_answer(&mut r, true); // c
    review_answer(&mut r, false); // b again: not graded again, and not queued a third time
    check!(deck_load(&dir).cards[1].lapses == 1 && r.reviewed == 3 && r.queue.is_empty());
    check!(review_done(&r) && deck_load(&dir).cards[1].due_day == 101 && deck_load(&dir).cards[1].reps == 1);
    check!(review_summary(&r) == "Done · 3 reviewed, 1 to repeat");
    check!(review_act(&mut r, 1) == VrResult::Close && !r.open);
}

fn cards_found_during_a_review_stay() {
    // a Vocab run finishes while the review is open: its cards must survive the session's next grade
    let dir = deck_dir("during", &["a", "b"], 100);
    let mut r = VocabReview::default();
    review_start(&mut r, dir.clone(), 100);
    inbox_write(&dir, "nb2", 7, &[card("new")]).unwrap();
    // the launcher (redrawn underneath) only counts: it merges and removes nothing
    vocab_due_invalidate();
    check!(vocab_due_cached(&dir, 100) == 3 && vocab_inbox_count(&dir) == 1);
    review_answer(&mut r, true);
    let d = deck_load(&dir);
    check!(d.cards.len() == 3 && d.cards[2].word == "new" && d.cards[0].due_day == 101);
    review_answer(&mut r, false);
    let d = deck_load(&dir);
    check!(d.cards.len() == 3 && d.cards[1].lapses == 1);
}

fn unreadable_deck_opens_empty() {
    let dir = PathBuf::from(tl_tmp()).join(format!("vocab-review-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(VOCAB_DECK_FILE)).unwrap();
    let mut r = VocabReview::default();
    review_start(&mut r, dir.clone(), 1);
    check!(r.open && review_done(&r) && r.save_failed);
    check!(dir.join(VOCAB_DECK_FILE).is_dir());
}

fn session_takes_thirty_at_most() {
    let words: Vec<String> = (0..40).map(|i| format!("w{i}")).collect();
    let refs: Vec<&str> = words.iter().map(|s| s.as_str()).collect();
    let dir = deck_dir("many", &refs, 10);
    let mut r = VocabReview::default();
    review_start(&mut r, dir.clone(), 9);
    check!(review_done(&r));
    review_start(&mut r, dir.clone(), 10);
    check!(r.queue.len() == SESSION_MAX);
    check!(vocab_due_now(&dir, 10) == 40);
    check!(vocab_launcher_label(0) == "Vocab" && vocab_launcher_label(7) == "Vocab · 7");
}

fn source_opens_the_page() {
    let dir = deck_dir("source", &["a"], 1);
    let mut r = VocabReview::default();
    review_start(&mut r, dir, 1);
    check!(review_act(&mut r, 5) == VrResult::OpenSource("nb1".into(), 4));
    check!(!r.open);
}

fn controls_are_finger_sized() {
    ui_init(300.0);
    check!(font_init() == 0);
    let dir = deck_dir("draw", &["کتاب", "b"], 1);
    let mut a = App { dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    a.w = 1860;
    a.h = 2480;
    let mut r = VocabReview::default();
    review_start(&mut r, dir, 1);
    let min = mm_to_px(9.0, 300.0) as i32;
    for revealed in [false, true] {
        r.revealed = revealed;
        check!(review_draw(&mut r, &mut a) == Rect::new(0, 0, 1860, 2480));
        let rects = review_hit_rects(&r);
        check!(rects.len() == if revealed { 5 } else { 3 });
        for (i, x) in rects.iter().enumerate() {
            check!(x.w >= min && x.h >= min && x.x >= 0 && x.y >= 0 && x.x + x.w <= 1860 && x.y + x.h <= 2480);
            for y in &rects[i + 1..] {
                check!(rect_is_empty(rect_intersect(*x, *y)));
            }
        }
        // named for the headless runner
        check!(review_control_point(&r, if revealed { "knew" } else { "reveal" }).is_some() && review_control_point(&r, "quiz").is_some());
    }
    // the end screen: the summary and one Close
    r.queue.clear();
    review_draw(&mut r, &mut a);
    check!(review_hit_rects(&r).len() == 3);
    check!(review_act(&mut r, 6) == VrResult::Quiz);
}

fn due_count_is_cached() {
    let dir = deck_dir("cache", &["a", "b"], 5);
    vocab_due_invalidate();
    check!(vocab_due_cached(&dir, 5) == 2);
    // a deck changed behind the cache's back within the same second (same mtime) is not read again...
    let mtime = std::fs::metadata(dir.join(VOCAB_DECK_FILE)).unwrap().modified().unwrap();
    let mut d = deck_load(&dir);
    grade(&mut d.cards[0], true, 5);
    deck_save(&dir, &d).unwrap();
    std::fs::File::options().write(true).open(dir.join(VOCAB_DECK_FILE)).unwrap().set_modified(mtime).unwrap();
    check!(vocab_due_cached(&dir, 5) == 2);
    // ...until a review says so, or the mtime moves, or the day turns
    vocab_due_invalidate();
    check!(vocab_due_cached(&dir, 5) == 1);
    check!(vocab_due_cached(&dir, 6) == 2);
    let t = mtime + std::time::Duration::from_secs(5);
    let mut d = deck_load(&dir);
    grade(&mut d.cards[1], true, 6);
    deck_save(&dir, &d).unwrap();
    std::fs::File::options().write(true).open(dir.join(VOCAB_DECK_FILE)).unwrap().set_modified(t).unwrap();
    check!(vocab_due_cached(&dir, 6) == 1);
    // a new inbox file is seen, even when the inbox dir's mtime does not move (vfat's 2 s grain)
    std::fs::create_dir_all(dir.join(VOCAB_INBOX_DIR)).unwrap();
    check!(vocab_due_cached(&dir, 6) == 1);
    let im = std::fs::metadata(dir.join(VOCAB_INBOX_DIR)).unwrap().modified().unwrap();
    inbox_write(&dir, "nb1", 1, &[card("c")]).unwrap();
    std::fs::File::open(dir.join(VOCAB_INBOX_DIR)).unwrap().set_modified(im).unwrap();
    check!(vocab_due_cached(&dir, 6) == 2);
    // counting left the inbox where it was
    check!(vocab_inbox_count(&dir) == 1);
}

#[test]
fn test_vocab_review() {
    run!(session_grades_and_repeats);
    run!(cards_found_during_a_review_stay);
    run!(unreadable_deck_opens_empty);
    run!(session_takes_thirty_at_most);
    run!(source_opens_the_page);
    run!(controls_are_finger_sized);
    run!(due_count_is_cached);
    done();
}

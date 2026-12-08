//! Vocabulary cards: the deck file, duplicates, the SM-2 lite schedule, due cards and the Ask inbox
//! (vocab_deck.rs).

mod testlib;
use grimoire::vocab_deck::*;
use std::path::PathBuf;
use testlib::*;

fn new_card(word: &str, lemma: &str, lang: &str) -> NewCard {
    NewCard {
        word: word.into(),
        lemma: lemma.into(),
        pos: "noun".into(),
        sense: "a sense, with a comma".into(),
        example: "line one\nline two = x".into(),
        translation: "tr".into(),
        lang: lang.into(),
        nb_id: "nb1".into(),
        page_id: 7,
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(tl_tmp()).join(format!("vocab-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn round_trip() {
    let mut d = Deck::default();
    check!(deck_add(&mut d, new_card("کتاب", "کتاب", "ps"), 100));
    check!(deck_add(&mut d, new_card("ephemeral", "ephemeral", "en"), 100));
    let text = deck_text(&d);
    check!(text.lines().filter(|l| l.starts_with("card=")).count() == 2);
    // untrusted text is hex: no comma or newline of the card's own reaches the line
    check!(!text.contains("a sense") && !text.contains("line two"));
    let back = deck_parse(&text);
    check!(back == d);
    check!(back.cards[0].word == "کتاب" && back.cards[0].example == "line one\nline two = x");
    check!(back.cards[0].id != back.cards[1].id);
    check!(back.cards[0].due_day == 100 && back.cards[0].added_day == 100 && back.cards[0].interval == 0);
    check!(back.cards[0].ease_x100 == 250 && back.cards[0].reps == 0 && back.cards[0].lapses == 0);
}

fn damaged_lines_are_kept() {
    let mut d = Deck::default();
    deck_add(&mut d, new_card("one", "one", "en"), 10);
    deck_add(&mut d, new_card("two", "two", "en"), 10);
    let good = deck_text(&d);
    let lines: Vec<&str> = good.lines().filter(|l| l.starts_with("card=")).collect();
    let f: Vec<&str> = lines[1]["card=".len()..].split(',').collect();
    let with = |k: usize, v: &str| {
        let mut g = f.clone();
        g[k] = v;
        format!("card={}", g.join(","))
    };
    let damaged = format!(
        "; a comment\n{}\ncard=1,2,3\n{}\n{}\n{}\n{},extra\nrubbish\n{}\n",
        lines[0],
        with(0, "x"),
        with(1, "zz"),
        with(9, "-3"),
        lines[1],
        lines[1]
    );
    let back = deck_parse(&damaged);
    check!(back.cards.len() == 2);
    check!(back.cards[0].word == "one" && back.cards[1].word == "two");
    // the damaged lines are written back as they were (the comment is the file's own)
    check!(back.damaged.len() == 6);
    let again = deck_text(&back);
    for l in damaged.lines().filter(|l| !l.starts_with(';')) {
        check!(again.lines().any(|x| x == l));
    }
    check!(deck_parse(&again) == back);
    // a line from before last_graded (16 fields) still reads, as never graded
    let old = lines[0].rsplit_once(',').map(|(a, _)| a.to_string()).unwrap();
    let back = deck_parse(&old);
    check!(back.cards.len() == 1 && back.damaged.is_empty() && back.cards[0].last_graded == 0);
}

fn ids_never_overflow() {
    let mut d = Deck::default();
    deck_add(&mut d, new_card("a", "a", "en"), 1);
    d.cards[0].id = u32::MAX;
    check!(!deck_add(&mut d, new_card("b", "b", "en"), 1));
    check!(d.cards.len() == 1);
}

fn unreadable_deck_is_never_written() {
    // a deck too big to read (or any read error) is an Err: nothing merged, nothing saved, the inbox kept
    let dir = tmp("big");
    let big = format!("card=1,61,61,,,,,,,1,1,1,0,250,0,0\n{}", ";".repeat(9 << 20));
    std::fs::write(dir.join(VOCAB_DECK_FILE), &big).unwrap();
    inbox_write(&dir, "nb1", 5, &[new_card("x", "x", "en")]).unwrap();
    check!(deck_read(&dir).is_err());
    check!(deck_load_merged(&dir, 1).is_err());
    check!(deck_grade(&dir, 1, true, 1).is_err());
    check!(std::fs::read_to_string(dir.join(VOCAB_DECK_FILE)).map(|t| t.len()) .unwrap_or(0) == big.len());
    check!(vocab_inbox_count(&dir) == 1);
    // no deck yet is an empty one
    check!(deck_read(&tmp("none")) == Ok(Deck::default()));
}

fn unreadable_inbox_files_stay() {
    let dir = tmp("badinbox");
    inbox_write(&dir, "nb1", 5, &[new_card("x", "x", "en")]).unwrap();
    // an inbox entry that cannot be read (here a directory) is neither applied nor removed
    std::fs::create_dir_all(dir.join(VOCAB_INBOX_DIR).join("broken.ini")).unwrap();
    let (d, added) = deck_load_merged(&dir, 1).unwrap();
    check!(added == 1 && d.cards.len() == 1);
    check!(dir.join(VOCAB_INBOX_DIR).join("broken.ini").exists() && vocab_inbox_count(&dir) == 1);
}

fn peek_writes_nothing() {
    let dir = tmp("peek");
    let mut d = Deck::default();
    deck_add(&mut d, new_card("a", "a", "en"), 1);
    deck_save(&dir, &d).unwrap();
    let before = std::fs::read_to_string(dir.join(VOCAB_DECK_FILE)).unwrap();
    inbox_write(&dir, "nb1", 5, &[new_card("b", "b", "en")]).unwrap();
    let p = deck_peek(&dir, 1);
    check!(p.cards.len() == 2 && due_count(&p, 1) == 2);
    check!(std::fs::read_to_string(dir.join(VOCAB_DECK_FILE)).unwrap() == before && vocab_inbox_count(&dir) == 1);
}

fn quiz_grades_apply_once() {
    let dir = tmp("grades");
    let mut d = Deck::default();
    for w in ["a", "b", "c"] {
        deck_add(&mut d, new_card(w, w, "en"), 10);
    }
    // c was graded in the daily review on day 12, after the quiz was made on day 11
    grade(&mut d.cards[2], true, 12);
    deck_save(&dir, &d).unwrap();
    check!(!quiz_is_graded(&dir, "quiz1"));
    check!(grades_inbox_write(&dir, "quiz1", 11, &[(1, true), (2, false), (3, false)]).is_ok());
    check!(quiz_is_graded(&dir, "quiz1"));
    // a second run writes over the same file, never a second one
    check!(grades_inbox_write(&dir, "quiz1", 11, &[(1, true), (2, false), (3, false)]).is_ok());
    check!(vocab_inbox_count(&dir) == 1);
    let saved = std::fs::read(dir.join(VOCAB_INBOX_DIR).join("quiz1.grades")).unwrap();
    let (d, _) = deck_load_merged(&dir, 13).unwrap();
    check!(d.graded == vec!["quiz1".to_string()] && quiz_is_graded(&dir, "quiz1"));
    check!(d.cards[0].reps == 1 && d.cards[0].last_graded == 13);
    check!(d.cards[1].lapses == 1);
    // the card graded since the quiz was made keeps its review grade
    check!(d.cards[2].reps == 1 && d.cards[2].lapses == 0 && d.cards[2].last_graded == 12);
    // replayed (a crash before the file went, or a rerun): skipped, and the file goes
    std::fs::write(dir.join(VOCAB_INBOX_DIR).join("quiz1.grades"), &saved).unwrap();
    let (again, _) = deck_load_merged(&dir, 14).unwrap();
    check!(again.cards == d.cards && again.graded == d.graded && vocab_inbox_count(&dir) == 0);
}

fn duplicates_keep_the_old_schedule() {
    let mut d = Deck::default();
    check!(deck_add(&mut d, new_card("Books", "book", "en"), 10));
    let id = d.cards[0].id;
    grade(&mut d.cards[0], true, 10);
    let due = d.cards[0].due_day;
    // same lemma (any case, spaces) and language: refused, nothing refreshed
    let mut again = new_card("book", " Book ", "en");
    again.sense = "new sense".into();
    check!(!deck_add(&mut d, again, 20));
    check!(d.cards.len() == 1 && d.cards[0].id == id && d.cards[0].due_day == due && d.cards[0].sense != "new sense");
    // another language is another card; an empty lemma falls back to the word
    check!(deck_add(&mut d, new_card("book", "book", "ps"), 20));
    check!(deck_add(&mut d, new_card("word", "", "en"), 20));
    check!(!deck_add(&mut d, new_card("Word", "word", "en"), 20));
    check!(d.cards.len() == 3);
    // nothing to learn: no word, no card
    check!(!deck_add(&mut d, new_card("  ", "", "en"), 20));
}

fn schedule_sm2_lite() {
    let mut d = Deck::default();
    deck_add(&mut d, new_card("a", "a", "en"), 100);
    let c = &mut d.cards[0];
    grade(c, true, 100);
    check!(c.interval == 1 && c.due_day == 101 && c.ease_x100 == 255 && c.reps == 1);
    grade(c, true, 101);
    check!(c.interval == 3 && c.due_day == 104 && c.ease_x100 == 260);
    grade(c, true, 104);
    // round(3 × 2.60) = 8
    check!(c.interval == 8 && c.due_day == 112 && c.ease_x100 == 265);
    grade(c, false, 112);
    check!(c.interval == 0 && c.due_day == 113 && c.ease_x100 == 245 && c.lapses == 1 && c.reps == 4);
    // ease stays within 1.30 and 3.00
    for _ in 0..20 {
        grade(c, false, 113);
    }
    check!(c.ease_x100 == 130);
    for _ in 0..40 {
        grade(c, true, 113);
    }
    check!(c.ease_x100 == 300);
    // an interval never overflows into the past
    check!(c.due_day > 113 && c.interval <= MAX_INTERVAL);
}

fn due_cards_in_order() {
    let mut d = Deck::default();
    for (w, day) in [("a", 10), ("b", 5), ("c", 30), ("d", 5)] {
        deck_add(&mut d, new_card(w, w, "en"), day);
    }
    let due = due_cards(&d, 10, 30);
    let words: Vec<&str> = due.iter().map(|&i| d.cards[i].word.as_str()).collect();
    check!(words == vec!["b", "d", "a"]);
    check!(due_count(&d, 10) == 3 && due_count(&d, 4) == 0 && due_count(&d, 30) == 4);
    check!(due_cards(&d, 30, 2).len() == 2);
}

fn save_and_load() {
    let dir = tmp("save");
    check!(deck_load(&dir) == Deck::default());
    let mut d = Deck::default();
    deck_add(&mut d, new_card("a", "a", "en"), 1);
    check!(deck_save(&dir, &d).is_ok());
    check!(dir.join("deck.ini").exists() && !dir.join("deck.ini.tmp").exists());
    check!(deck_load(&dir) == d);
    // ids keep growing after a reload
    let mut d2 = deck_load(&dir);
    deck_add(&mut d2, new_card("b", "b", "en"), 1);
    check!(d2.cards[1].id > d2.cards[0].id);
}

fn inbox_merges_once() {
    let dir = tmp("inbox");
    let mut d = Deck::default();
    deck_add(&mut d, new_card("old", "old", "en"), 1);
    deck_save(&dir, &d).unwrap();
    let cards = vec![new_card("new", "new", "en"), new_card("Old", "old", "en")];
    check!(inbox_write(&dir, "nb1", 1_797_336_000, &cards).is_ok());
    let inbox: Vec<_> = std::fs::read_dir(dir.join("inbox")).unwrap().collect();
    check!(inbox.len() == 1);
    let (merged, added) = deck_load_merged(&dir, 50).unwrap();
    check!(added == 1 && merged.cards.len() == 2 && merged.cards[1].word == "new" && merged.cards[1].due_day == 50);
    check!(std::fs::read_dir(dir.join("inbox")).unwrap().count() == 0);
    check!(deck_load(&dir) == merged);
    let (again, added) = deck_load_merged(&dir, 51).unwrap();
    check!(added == 0 && again == merged);
    // a bad notebook id never names a path outside the inbox
    check!(inbox_write(&dir, "../x", 1, &cards).is_err());
}

fn local_day_counts_days() {
    check!(local_day_of(86_400 * 3, 0) == 3);
    check!(local_day_of(86_400 * 3 - 1, 0) == 2);
    // two hours east: an hour before UTC midnight is already the next day
    check!(local_day_of(86_400 * 3 - 3600, 7200) == 3);
}

#[test]
fn test_vocab_deck() {
    run!(round_trip);
    run!(damaged_lines_are_kept);
    run!(ids_never_overflow);
    run!(unreadable_deck_is_never_written);
    run!(unreadable_inbox_files_stay);
    run!(peek_writes_nothing);
    run!(quiz_grades_apply_once);
    run!(duplicates_keep_the_old_schedule);
    run!(schedule_sm2_lite);
    run!(due_cards_in_order);
    run!(save_and_load);
    run!(inbox_merges_once);
    run!(local_day_counts_days);
    done();
}

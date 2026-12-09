//! Vocabulary cards: the written quiz (vocab_quiz.rs and its hooks in ai_job.rs and ai_sheet.rs): the quiz
//! notebook, the Grade quiz query offered only there, and a graded run over the fake curl with canned JSON
//! updating the deck. No real Gemini call is ever made.

mod testlib;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::ai_sheet::*;
use grimoire::prelude::*;
use grimoire::vocab_deck::*;
use grimoire::vocab_quiz::*;
use std::path::PathBuf;
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;
/// 2026-12-15 12:00:00 UTC
const NOW: i64 = 1_797_336_000;
const TODAY: i64 = 20_000;

fn card(word: &str, sense: &str) -> NewCard {
    NewCard { word: word.into(), lemma: word.into(), pos: "noun".into(), sense: sense.into(), example: String::new(), translation: String::new(), lang: "en".into(), nb_id: "src".into(), page_id: 1 }
}

fn reply(text: &str) -> String {
    let esc = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    format!(
        "{{\"candidates\":[{{\"content\":{{\"role\":\"model\",\"parts\":[{{\"text\":\"{esc}\"}}]}},\"finishReason\":\"STOP\"}}],\
         \"usageMetadata\":{{\"promptTokenCount\":3000,\"candidatesTokenCount\":200,\"thoughtsTokenCount\":50}}}}"
    )
}

struct Fx {
    env: AiEnv,
    base: PathBuf,
    dir: PathBuf,
}

/// A store with a deck of `n` words due today, and the fake curl answering `body` once.
fn fx(tag: &str, n: usize, body: &str) -> Fx {
    let base = PathBuf::from(tl_tmp()).join(format!("vocab-quiz-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    let dir = vocab_dir();
    let mut d = Deck::default();
    for i in 0..n {
        deck_add(&mut d, card(&format!("word{i}"), &format!("sense {i}")), TODAY);
    }
    deck_save(&dir, &d).unwrap();
    let ai_dir = base.join("ai");
    std::fs::create_dir_all(&ai_dir).unwrap();
    std::fs::write(ai_dir.join("gemini_key"), "AIzaTESTKEY\n").unwrap();
    let rd = base.join("replies");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::write(rd.join("1.json"), body).unwrap();
    std::fs::write(rd.join("1.status"), "200").unwrap();
    let curl = format!("{}/tests/fixtures/ai/fake_curl.py", env!("CARGO_MANIFEST_DIR"));
    // Safe: the test runs with --test-threads=1 and one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", base.join("calls.log"));
    std::env::set_var("FAKE_CURL_REPLY_DIR", &rd);
    std::env::set_var("GRIMOIRE_AI_CURL", &curl);
    std::env::set_var("GRIMOIRE_AI_DIR", &ai_dir);
    std::env::remove_var("GRIMOIRE_AI_DOCS");
    Fx { env: AiEnv { ai_dir, curl }, base, dir }
}

fn quiz_notebook_is_made() {
    let f = fx("make", 20, "");
    let id = quiz_create(&f.dir, TODAY, "2026-12-15");
    check!(id.is_ok());
    let id = id.unwrap_or_default();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.name.as_str() == "Vocab quiz 2026-12-15" && nb.folder.as_str() == QUIZ_FOLDER);
    // the quiz page is a template-role (0) picture: never a document page Zotero's ink sync counts
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 0, &mut p) == 0);
    let paper = p.map(|p| p.paper).unwrap_or_default();
    check!(paper_is_image(paper) && !paper_is_document(paper));
    let mut bgdir = String::new();
    check!(bgimage_dir(&id, &mut bgdir, 700) == 0);
    let mut file = String::new();
    bgimage_file(&bgdir, paper_image_id(paper), &mut file, 800);
    check!(std::path::Path::new(&file).exists());
    // one page only: the first due cards, in order, as many as fit (at most 15); the day it was made
    let ids = quiz_cards(&f.dir, &id).unwrap_or_default();
    let deck = deck_load(&f.dir);
    let words: Vec<&Card> = deck.cards.iter().take(QUIZ_MAX).collect();
    let n = quiz_fit("Vocab quiz 2026-12-15", &words, W, H, DPI);
    check!((1..=QUIZ_MAX).contains(&n) && ids == (1..=n as u32).collect::<Vec<u32>>());
    check!(nb.npages() == 1 && quiz_day(&f.dir, &id) == Some(TODAY));
    // (a small page holds fewer words than a Kindle page: the fit is measured, not assumed)
    let tall: Vec<&Card> = deck.cards.iter().take(QUIZ_MAX).collect();
    check!(quiz_fit("Vocab quiz 2026-12-15", &tall, 1860, 2480, 300.0) >= n);
    // the key the grading request carries
    let key = quiz_key(&f.dir, &id).unwrap_or_default();
    check!(key.contains("1. word0: sense 0") && key.contains(&format!("{n}. word{}: ", n - 1)) && !key.contains(&format!("word{n}:")));
    // nothing due: no notebook, a toast's text
    let g = fx("none", 0, "");
    check!(quiz_create(&g.dir, TODAY, "2026-12-15").is_err());
    check!(quiz_cards(&g.dir, "../x").is_none());
}

fn grade_quiz_only_in_quiz_notebooks() {
    let f = fx("sheet", 3, "");
    let id = quiz_create(&f.dir, TODAY, "2026-12-15").unwrap();
    let mut p: Vec<Preset> = vec![grade_quiz_preset(), handwritten_preset()];
    quiz_presets(&mut p, "not-a-quiz");
    check!(p.len() == 1 && p[0].id == HANDWRITTEN_ID);
    quiz_presets(&mut p, &id);
    check!(p.len() == 2 && p[0].id == GRADE_QUIZ_ID && p[0].output == OutputKind::Page && !p[0].web);
    // the Ask sheet picks it first in the quiz notebook
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    let mut s = AskSheet::default();
    ask_sheet_setup(&mut s, &f.env, &nb, 0, NOW, DPI);
    check!(ask_sheet_probe(&s, "query").as_deref() == Some(GRADE_QUIZ_ID));
}

fn parse_is_all_or_nothing() {
    let g = parse_quiz(r#"{"items":[{"n":1,"correct":true,"note":"Yes."},{"n":2,"correct":false,"note":"It means x."}]}"#).unwrap();
    check!(g.len() == 2 && g[0].correct && !g[1].correct && g[1].note == "It means x.");
    check!(parse_quiz("nope").is_err());
    check!(parse_quiz(r#"{"items":[{"n":1,"note":"x"}]}"#).is_err());
    check!(parse_quiz(r#"{"items":[{"correct":true}]}"#).is_err());
    check!(parse_quiz(r#"{"items":[3]}"#).is_err());
    // numbers outside the quiz, and a number graded twice, are dropped
    let g = parse_quiz(r#"{"items":[{"n":2,"correct":true,"note":""},{"n":9,"correct":true,"note":""},{"n":2,"correct":false,"note":""}]}"#).unwrap();
    check!(quiz_grade_ids(&[7, 8], &g) == vec![(8, true)]);
}

fn graded_run_updates_the_deck() {
    let body = reply(r#"{"items":[{"n":1,"correct":true,"note":"Right."},{"n":2,"correct":false,"note":"It means sense 1."},{"n":3,"correct":true,"note":""}]}"#);
    let f = fx("grade", 3, &body);
    let id = quiz_create(&f.dir, TODAY, "2026-12-15").unwrap();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    let page_id = nb.page_ids[0];
    let req = AskRequest { nb_id: id.clone(), at_page_id: page_id, preset_id: GRADE_QUIZ_ID.into(), pages: PagesSel::ThisPage, context: ContextLevel::Nearby, web: false, instruction: String::new() };
    check!(ai_write_request(&f.env, &req) == 0);
    let out = ai_run(&f.env, &id, NOW);
    let AskOutcome::Done { inserts, .. } = &out else {
        eprintln!("outcome: {out:?}");
        check!(false);
        return;
    };
    // the feedback: one answer page after the quiz page
    check!(!inserts.is_empty() && inserts[0].after_page_id == page_id && inserts[0].items.is_empty());
    // the request carried the key and the quiz schema
    let calls = std::fs::read_to_string(f.base.join("calls.log")).unwrap_or_default();
    check!(calls.contains("Answer key") && calls.contains("word1: sense 1") && calls.contains("correct"));
    // the grades wait in the inbox; merged, they are Knew it / Missed
    check!(std::fs::read_dir(f.dir.join(VOCAB_INBOX_DIR)).map(|r| r.count()).unwrap_or(0) == 1);
    check!(f.dir.join(VOCAB_INBOX_DIR).join(format!("{id}.grades")).exists());
    // graded: the Ask sheet no longer offers it, and a second run is refused before any call
    let mut p = vec![handwritten_preset()];
    quiz_presets(&mut p, &id);
    check!(p.len() == 1);
    ai_clear_work(&f.env, &id);
    check!(ai_write_request(&f.env, &req) == 0);
    check!(matches!(ai_run(&f.env, &id, NOW), AskOutcome::Failed(m) if m.starts_with("quiz_graded")));
    check!(ai_result_message(&AskOutcome::Failed("quiz_graded".into()), 0) == "This quiz is already graded");
    let (deck, added) = deck_load_merged(&f.dir, TODAY).unwrap();
    check!(added == 0 && deck.graded == vec![id.clone()]);
    check!(deck.cards[0].due_day == TODAY + 1 && deck.cards[0].reps == 1 && deck.cards[0].lapses == 0);
    check!(deck.cards[1].due_day == TODAY + 1 && deck.cards[1].lapses == 1);
    check!(deck.cards[2].interval == 1);
    check!(deck_load(&f.dir) == deck);
    ai_clear_work(&f.env, &id);
    // a Grade quiz run in a notebook that is not a quiz fails before any call
    let g = fx("notquiz", 1, &body);
    let mut nb = NotebookInfo::default();
    check!(store_create("Plain", "", PAPER_BLANK, &mut nb) == 0);
    let req = AskRequest { nb_id: nb.id.as_str().to_string(), at_page_id: nb.page_ids[0], ..req };
    check!(ai_write_request(&g.env, &req) == 0);
    check!(matches!(ai_run(&g.env, nb.id.as_str(), NOW), AskOutcome::Failed(_)));
}

#[test]
fn test_vocab_quiz() {
    run!(quiz_notebook_is_made);
    run!(grade_quiz_only_in_quiz_notebooks);
    run!(parse_is_all_or_nothing);
    run!(graded_run_updates_the_deck);
    done();
}

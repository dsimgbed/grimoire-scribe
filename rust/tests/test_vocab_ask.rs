//! Vocabulary cards: the Ask sheet's built-in Vocab query (vocab_ask.rs and its hooks in ai_presets.rs and
//! ai_job.rs), over the fake curl and the fixture notebook. No real Gemini call is ever made.

mod testlib;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::prelude::*;
use grimoire::vocab_ask::*;
use grimoire::vocab_deck::*;
use std::path::{Path, PathBuf};
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;
/// 2026-12-15 12:00:00 UTC
const NOW: i64 = 1_797_336_000;

const TWO_WORDS: &str = r#"{"items":[
 {"page":2,"box":[100,200,300,260],"word":"کتابونه","lemma":"کتاب","pos":"noun","sense":"books","example":"دا کتاب ښه دی.","translation":"books","language":"PS"},
 {"page":3,"box":[10,20,30,40],"word":"ephemeral","lemma":"ephemeral","pos":"adjective","sense":"lasting a very short time","example":"Fame is ephemeral.","translation":"","language":"en"}]}"#;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    let mut tp = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut tp);
    let mut s = stroke_new(TOOL_BALLPOINT, &tp, 7);
    for (i, (x, y)) in [(100.0, y), (200.0, y + 10.0), (300.0, y)].iter().enumerate() {
        let q = PenSample { x: *x, y: *y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 };
        stroke_append(&mut s, &q, DPI);
    }
    page_add(&mut p, s);
    assert_eq!(store_save_page(nb, index, &p), 0);
}

fn esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c => o.push(c),
        }
    }
    o
}

fn reply(text: &str) -> String {
    format!(
        "{{\"candidates\":[{{\"content\":{{\"role\":\"model\",\"parts\":[{{\"text\":\"{}\"}}]}},\"finishReason\":\"STOP\"}}],\
         \"usageMetadata\":{{\"promptTokenCount\":6200,\"candidatesTokenCount\":900,\"thoughtsTokenCount\":100}}}}",
        esc(text)
    )
}

/// The fixture notebook with marks on pages 2 and 3, and the fake curl answering `body` once.
fn fx(tag: &str, body: &str) -> (AiEnv, PathBuf) {
    let base = PathBuf::from(tl_tmp()).join(format!("vocab-ask-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain"), &root.join("notebooks").join("spain"));
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    draw_line(&nb, 1, 200.0);
    draw_line(&nb, 2, 300.0);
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
    (AiEnv { ai_dir, curl }, base)
}

fn vocab_req() -> AskRequest {
    AskRequest { nb_id: "spain".into(), at_page_id: 1, preset_id: VOCAB_ID.into(), pages: PagesSel::NewMarks, context: ContextLevel::Nearby, web: false, instruction: String::new() }
}

fn built_in_preset() {
    let d = PathBuf::from(tl_tmp()).join(format!("vocab-preset-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (p, _, _) = ai_load_or_init(&d.join("ai"));
    let v = p.iter().find(|x| x.id == VOCAB_ID).cloned();
    check!(v.is_some());
    let v = v.unwrap_or_else(vocab_preset);
    check!(v.output == OutputKind::Marks && v.pages == PagesSel::NewMarks && v.context == ContextLevel::Nearby && !v.web);
    check!(v.thinking.as_deref() == Some("low") && v.model.is_none() && v.label == "Vocab");
    for k in ["bare circle", "underline alone is not", "lemma", "Pashto script", "items"] {
        check!(v.prompt.contains(k));
    }
    // an owner's queries.ini that predates Vocab still gets it; one with its own [vocab] wins
    let d2 = d.join("own");
    std::fs::create_dir_all(&d2).unwrap();
    std::fs::write(d2.join("queries.ini"), "[vocab]\nlabel = Words\nprompt = x\n").unwrap();
    let (p, _, _) = ai_load_or_init(&d2);
    check!(p.iter().filter(|x| x.id == VOCAB_ID).count() == 1 && p[0].label == "Words");
    // the schema asks for every card field
    for k in ["\"word\"", "\"lemma\"", "\"pos\"", "\"sense\"", "\"example\"", "\"translation\"", "\"language\"", "\"box\""] {
        check!(VOCAB_SCHEMA.contains(k));
    }
}

fn parse_reads_cards() {
    let v = parse_vocab(TWO_WORDS).unwrap();
    check!(v.len() == 2);
    check!(v[0].word == "کتابونه" && v[0].lemma == "کتاب" && v[0].pos == "noun" && v[0].language == "ps");
    check!(v[0].page == 2 && v[0].box4 == [200, 100, 260, 300]);
    check!(v[1].translation.is_empty() && v[1].sense == "lasting a very short time");
    // all or nothing
    check!(parse_vocab("not json").is_err());
    check!(parse_vocab(r#"{"cards":[]}"#).is_err());
    check!(parse_vocab(r#"{"items":[1]}"#).is_err());
    check!(parse_vocab(r#"{"items":[{"page":1,"lemma":"x"}]}"#).is_err());
    // an empty word is skipped; no circles is an empty list, not an error
    check!(parse_vocab(r#"{"items":[{"word":"  "},{"word":"a"}]}"#).map(|v| v.len()) == Ok(1));
    check!(parse_vocab(r#"{"items":[]}"#).map(|v| v.is_empty()) == Ok(true));
}

fn answer_text() {
    let v = parse_vocab(TWO_WORDS).unwrap();
    check!(vocab_heading(&v[0]) == "کتابونه (noun)");
    let t = vocab_answer_text(&v[0]);
    check!(t.starts_with("books") && t.contains("**Dictionary form:** کتاب") && t.contains("**Example:**\n\nدا کتاب ښه دی.") && t.contains("**Translation:** books"));
    let t = vocab_answer_text(&v[1]);
    // no translation, and the lemma is the word: neither line is there
    check!(!t.contains("Translation") && !t.contains("Dictionary form") && t.contains("**Example:** Fame is ephemeral."));
    // (a Pashto example puts its label on a line of its own: the typesetter would turn a mostly Arabic-script
    // paragraph right to left, label and all; an English one keeps the label inline)
}

fn job_makes_pages_and_cards() {
    let (env, base) = fx("job", &reply(TWO_WORDS));
    check!(ai_write_request(&env, &vocab_req()) == 0);
    let out = ai_run(&env, "spain", NOW);
    let AskOutcome::Done { inserts, .. } = &out else {
        eprintln!("outcome: {out:?}");
        check!(false);
        return;
    };
    // the usual answer pages, one per marked page, with badges at the circles
    check!(inserts.len() == 2 && inserts[0].after_page_id == 2 && inserts[1].after_page_id == 3);
    check!(inserts[0].items.len() == 1 && inserts[0].items[0].quote == "کتابونه" && inserts[0].items[0].box_k == [200, 100, 260, 300]);
    // the request carried the Vocab schema and prompt
    let calls = std::fs::read_to_string(base.join("calls.log")).unwrap_or_default();
    check!(calls.contains("lemma") && calls.contains("translation"));
    // the ledger has the run under the vocab preset
    let usage = std::fs::read_to_string(env.ai_dir.join("usage.tsv")).unwrap_or_default();
    check!(usage.lines().count() == 1 && usage.contains("\tvocab\t"));
    // the cards wait in the inbox until the UI merges them into the deck
    let dir = vocab_dir();
    check!(dir.starts_with(base.join("root")));
    check!(std::fs::read_dir(dir.join(VOCAB_INBOX_DIR)).map(|r| r.count()).unwrap_or(0) == 1);
    check!(!dir.join(VOCAB_DECK_FILE).exists());
    let (deck, added) = deck_load_merged(&dir, 20_000).unwrap();
    check!(added == 2 && deck.cards.len() == 2);
    check!(deck.cards[0].word == "کتابونه" && deck.cards[0].nb_id == "spain" && deck.cards[0].page_id == 2 && deck.cards[0].lang == "ps");
    check!(deck.cards[1].page_id == 3 && deck.cards[1].due_day == 20_000);
    ai_clear_work(&env, "spain");
}

fn bad_reply_makes_no_cards() {
    let (env, _base) = fx("bad", &reply(r#"{"items":[{"page":2}]}"#));
    check!(ai_write_request(&env, &vocab_req()) == 0);
    let out = ai_run(&env, "spain", NOW);
    check!(matches!(&out, AskOutcome::Failed(m) if m.starts_with("bad_answer")));
    check!(!vocab_dir().join(VOCAB_INBOX_DIR).exists());
    ai_clear_work(&env, "spain");
}

#[test]
fn test_vocab_ask() {
    run!(built_in_preset);
    run!(parse_reads_cards);
    run!(answer_text);
    run!(job_makes_pages_and_cards);
    run!(bad_reply_makes_no_cards);
    done();
}

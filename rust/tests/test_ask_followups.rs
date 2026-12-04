//! Ask (Gemini from the Kindle): follow-up questions on answer pages. Ink on an answer page is a question
//! about that answer: ai_answers.rs (`answer_chain`, `followup_anchor`), ai_context.rs (plan, request text)
//! and ai_job.rs (the name and the place of the answer).

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_context::*;
use grimoire::ai_gemini::Part;
use grimoire::ai_job::*;
use grimoire::ai_presets::*;
use grimoire::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain")
}

fn fake_curl() -> String {
    format!("{}/tests/fixtures/ai/fake_curl.py", env!("CARGO_MANIFEST_DIR"))
}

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

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = PathBuf::from(tl_tmp()).join(format!("ask_fu_{}_{}_{}", std::process::id(), tag, N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The fixture notebook (pages 1 to 4, ids 1..=4) copied into a fresh store; the store root is returned too.
fn open_fixture(tag: &str) -> (NotebookInfo, PathBuf) {
    let root = tmp(tag);
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    copy_dir(&fixture_dir(), &root.join("notebooks").join("spain"));
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    (nb, root)
}

fn reload(id: &str) -> NotebookInfo {
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info(id, &mut nb), 0);
    nb
}

fn preset() -> Preset {
    Preset {
        id: "t".into(),
        label: "T".into(),
        output: OutputKind::Marks,
        pages: PagesSel::ThisPage,
        context: ContextLevel::Nearby,
        web: false,
        placement: Placement::After,
        model: None,
        thinking: None,
        prompt: "p".into(),
    }
}

fn stroke_at(pts: &[(f32, f32)]) -> Box<Stroke> {
    let mut tp = ToolParams::default();
    tool_params_default(TOOL_BALLPOINT, &mut tp);
    let mut s = stroke_new(TOOL_BALLPOINT, &tp, 7);
    for (i, (x, y)) in pts.iter().enumerate() {
        let q = PenSample { x: *x, y: *y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(100.0, y), (200.0, y + 10.0), (300.0, y)]));
    assert_eq!(store_save_page(nb, index, &p), 0);
}

fn state(answer_pages: &[(u32, u32)]) -> NotebookAnswers {
    let mut a = NotebookAnswers::default();
    for &(ans, of) in answer_pages {
        a.answer_pages.insert(ans, of);
    }
    a
}

fn item(n: u32, page_id: u32, answer_page_id: u32) -> MarkItem {
    MarkItem { n, page_id, box_k: [10, 10, 20, 20], answer_page_id, quote: String::new() }
}

fn ids(v: &[PageRef]) -> Vec<u32> {
    v.iter().map(|r| r.page_id).collect()
}

fn text_of(parts: &[Part]) -> String {
    match &parts[0] {
        Part::Text(t) => t.clone(),
        _ => panic!("first part is text"),
    }
}

fn chain_walks_to_the_book_page() {
    let a = state(&[(20, 2), (30, 20)]);
    check!(answer_chain(&a, 30) == vec![20, 2]);
    check!(answer_chain(&a, 20) == vec![2]);
    check!(answer_chain(&a, 2).is_empty());
    check!(answer_chain(&a, 99).is_empty());
    // a brief page put before the document answers no page (0): its chain is empty
    check!(answer_chain(&state(&[(7, 0)]), 7).is_empty());
}

fn chain_survives_a_loop() {
    let a = state(&[(20, 30), (30, 20)]);
    check!(answer_chain(&a, 20) == vec![30]);
    check!(answer_chain(&a, 30) == vec![20]);
    // a page that answers itself
    check!(answer_chain(&state(&[(5, 5)]), 5).is_empty());
    // a chain longer than 16 steps is cut there
    let long: Vec<(u32, u32)> = (1..=40).map(|i| (100 + i, 100 + i - 1)).collect();
    check!(answer_chain(&state(&long), 140).len() == 16);
}

fn chain_with_missing_book_page() {
    let (mut nb, root) = open_fixture("missing");
    // the book page (id 2) was deleted; the answer page (id 3) is left with ink on it
    check!(store_delete_page(&mut nb, 1) == 0 && nb.page_ids == vec![1, 3, 4]);
    draw_line(&nb, 1, 200.0);
    let a = state(&[(3, 2)]);
    let plan = plan_ask(&nb, 1, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    check!(ids(&plan.targets) == vec![3]);
    check!(plan.followups == vec![FollowUp { target: 3, chain: Vec::new() }]);
    let parts = build_parts(&nb, &plan, &preset(), &a, &root.join("w")).unwrap();
    let t = text_of(&parts);
    // it is still said to be an answer page, but no page is named for it to be about
    check!(t.contains("is an answer page Grimoire printed") && !t.contains("which is about") && !t.contains("earlier answers on"));
}

fn anchor_skips_continuation_pages() {
    let a = {
        let mut a = state(&[(20, 2), (21, 2), (22, 2)]);
        a.items.push(item(1, 2, 20));
        a.items.push(item(2, 2, 22));
        // 21 goes on with the answer of 20 (recorded when it was put in)
        a.continuations.insert(21);
        a
    };
    let pages = [2, 20, 21, 22, 3];
    check!(followup_anchor(&a, &pages, 20) == 21);
    check!(followup_anchor(&a, &pages, 22) == 22);
    check!(followup_anchor(&a, &pages, 2) == 2);
    // a page that is not in the list, and a page of no answer
    check!(followup_anchor(&a, &pages, 99) == 99);
    check!(followup_anchor(&a, &pages, 3) == 3);
    // a follow-up answer put after a continuation page answers another page: the walk stops at it
    let mut b = a.clone();
    b.answer_pages.insert(40, 20);
    check!(followup_anchor(&b, &[2, 20, 21, 40, 22, 3], 20) == 21);
    // a recorded answer of several pages is skipped whole
    let mut c = state(&[(20, 2), (21, 2), (22, 2)]);
    c.items.push(item(1, 2, 20));
    c.continuations.extend([21, 22]);
    check!(followup_anchor(&c, &[2, 20, 21, 22, 3], 20) == 22);
}

fn anchor_stops_at_a_page_output_answer() {
    // [2, 20 (marks), 30 (a brief of page 2: no mark either, but an answer of its own), 3]
    let mut a = state(&[(20, 2), (30, 2)]);
    a.items.push(item(1, 2, 20));
    check!(followup_anchor(&a, &[2, 20, 30, 3], 20) == 20);
    // a brief put before the document answers page 0: never a continuation
    let b = state(&[(20, 0), (30, 0)]);
    check!(followup_anchor(&b, &[20, 30, 2], 20) == 20);
    // a Marks answer of two pages followed by a brief: the follow-up lands after the second page, before the brief
    let mut c = state(&[(20, 2), (21, 2), (30, 2)]);
    c.items.push(item(1, 2, 20));
    c.continuations.insert(21);
    check!(followup_anchor(&c, &[2, 20, 21, 30, 3], 20) == 21);
}

fn anchor_guesses_for_a_state_with_no_record() {
    // a state written before continuations were recorded: the old rule, a following page of the same answer with no mark
    let mut a = state(&[(20, 2), (21, 2), (22, 2)]);
    a.items.push(item(1, 2, 20));
    a.items.push(item(2, 2, 22));
    a.legacy_continuations = true;
    check!(followup_anchor(&a, &[2, 20, 21, 22, 3], 20) == 21);
    check!(followup_anchor(&a, &[2, 20, 21, 22, 3], 22) == 22);
    check!(guess_continuations(&a, &[2, 20, 21, 22, 3]) == [21].into_iter().collect());
    // a file with no [continuations] section loads as one
    let ai = tmp("legacy-anchor");
    check!(answers_save(&ai, "spain", &a) == 0);
    let path = ai.join("answers/spain.ini");
    let text = std::fs::read_to_string(&path).unwrap();
    check!(text.contains("[continuations]"));
    std::fs::write(&path, text.split("\n[continuations]").next().unwrap()).unwrap();
    let l = answers_load(&ai, "spain");
    check!(l.legacy_continuations && l.continuations.is_empty());
    check!(followup_anchor(&l, &[2, 20, 21, 22, 3], 20) == 21);
    // and a file with the section (even an empty one) is recorded
    check!(answers_save(&ai, "spain", &l) == 0);
    let l = answers_load(&ai, "spain");
    check!(!l.legacy_continuations && followup_anchor(&l, &[2, 20, 21, 22, 3], 20) == 20);
}

fn answer_page_with_ink_is_a_target() {
    let (nb, _root) = open_fixture("target");
    let a = state(&[(3, 2)]);
    let s = AiSettings::default();
    // no ink anywhere: the answer page is not a target
    let plan = plan_ask(&nb, 0, &preset(), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty() && plan.followups.is_empty());
    // a pen stroke on the answer page (id 3, index 2), none on page 4
    draw_line(&nb, 2, 300.0);
    let plan = plan_ask(&nb, 0, &preset(), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(ids(&plan.targets) == vec![3]);
    check!(plan.followups == vec![FollowUp { target: 3, chain: vec![2] }]);
    check!(ids(&plan.context_pages).contains(&2) && !ids(&plan.context_pages).contains(&3));
    check!(plan.est_images as usize == plan.targets.len() + plan.context_pages.len());
    // the same for the page asked from the sheet
    let plan = plan_ask(&nb, 2, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    check!(ids(&plan.targets) == vec![3] && ids(&plan.context_pages).contains(&2));
}

fn nearby_is_taken_around_the_book_page() {
    let (nb, _root) = open_fixture("around");
    // page 4 answers page 1 (the answer sits far from it in this notebook)
    let a = state(&[(4, 1)]);
    let mut s = AiSettings::default();
    s.nearby_radius = 1;
    draw_line(&nb, 3, 300.0);
    let plan = plan_ask(&nb, 3, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    // around page 1 (the book page): page 2; plus the chain's book page 1 itself; page 3 is not near it
    check!(ids(&plan.targets) == vec![4]);
    check!(ids(&plan.context_pages) == vec![1, 2]);
    // a target that is no answer page takes its own neighbours, as before
    let plan = plan_ask(&nb, 3, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &s, &NotebookAnswers::default());
    check!(ids(&plan.context_pages) == vec![3] && plan.followups.is_empty());
}

fn chain_is_cut_to_the_nearest_three() {
    let (mut nb, _root) = open_fixture("cut");
    check!(FOLLOWUP_CHAIN_MAX == 3);
    // a short chain is kept whole: 4 answers 3 answers 2 answers 1
    let a = state(&[(2, 1), (3, 2), (4, 3)]);
    draw_line(&nb, 3, 300.0);
    let plan = plan_ask(&nb, 3, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    check!(plan.followups == vec![FollowUp { target: 4, chain: vec![3, 2, 1] }]);
    // seven pages in a row, each answering the one before: the answers are cut to the nearest three, the book page stays last
    let paper = nb.paper;
    for _ in 0..3 {
        let at = nb.npages();
        check!(store_add_page(&mut nb, at, paper) == 0);
    }
    check!(nb.page_ids == vec![1, 2, 3, 4, 5, 6, 7]);
    let long = state(&[(2, 1), (3, 2), (4, 3), (5, 4), (6, 5), (7, 6)]);
    draw_line(&nb, 6, 300.0);
    let plan = plan_ask(&nb, 6, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &long);
    check!(plan.followups == vec![FollowUp { target: 7, chain: vec![6, 5, 4, 1] }]);
    check!(ids(&plan.context_pages).contains(&1) && ids(&plan.context_pages).contains(&4) && !ids(&plan.context_pages).contains(&3));
}

fn followup_text_names_the_chain() {
    let (nb, root) = open_fixture("text");
    // page 4 (named "2. The Reconquista") answers page 3, which answers page 2
    let a = state(&[(3, 2), (4, 3)]);
    draw_line(&nb, 3, 300.0);
    let plan = plan_ask(&nb, 3, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    let parts = build_parts(&nb, &plan, &preset(), &a, &root.join("w")).unwrap();
    let t = text_of(&parts);
    check!(t.contains("p.4 (2. The Reconquista) is an answer page Grimoire printed: its printed text is an earlier answer."));
    check!(t.contains("The reader's pen marks on it are follow-up questions about that answer, which is about p.2, after the earlier answers on p.3. Answer them like other marks.\n"));
    // the sentence comes after the image lines
    check!(t.find("Image 1 is").unwrap() < t.find("is an answer page Grimoire printed").unwrap());
    // a follow-up of a first answer has no earlier answers to name
    let a1 = state(&[(4, 2)]);
    let plan = plan_ask(&nb, 3, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a1);
    let t = text_of(&build_parts(&nb, &plan, &preset(), &a1, &root.join("w2")).unwrap());
    check!(t.contains("follow-up questions about that answer, which is about p.2. Answer them like other marks."));
    check!(!t.contains("earlier answers on"));
    // a plain page gets no such sentence
    let none = NotebookAnswers::default();
    let plan = plan_ask(&nb, 3, &preset(), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &none);
    let t = text_of(&build_parts(&nb, &plan, &preset(), &none, &root.join("w3")).unwrap());
    check!(!t.contains("answer page Grimoire printed"));
    // a query that makes a page (no marks to answer) is not told to answer follow-up marks
    let page_q = Preset { output: OutputKind::Page, ..preset() };
    let plan = plan_ask(&nb, 3, &page_q, PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a1);
    let t = text_of(&build_parts(&nb, &plan, &page_q, &a1, &root.join("w4")).unwrap());
    check!(!t.contains("answer page Grimoire printed") && !t.contains("Answer them like other marks"));
}

/// A grey picture of the page size with a bar at `y`, as a typeset answer page's PNG.
fn write_pic(path: &Path, y: usize) {
    let mut px = vec![255u8; (W * H) as usize];
    for row in y..y + 20 {
        for x in 50..400 {
            px[row * W as usize + x] = 0;
        }
    }
    let png = encode_png_gray(&px, W, H);
    assert!(!png.is_empty());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, png).unwrap();
}

fn page_name(nb: &NotebookInfo, pid: u32) -> String {
    let mut nav = Nav::default();
    nav_init(&mut nav);
    let _ = nav_load(nb.id.as_str(), &mut nav);
    nav_name(&nav, pid).to_string()
}

fn env_for(root: &Path) -> AiEnv {
    let ai_dir = root.join("ai");
    std::fs::create_dir_all(&ai_dir).unwrap();
    // (the store's answer-picture check finds the state through ai_env())
    std::env::set_var("GRIMOIRE_AI_DIR", &ai_dir);
    AiEnv { ai_dir, curl: fake_curl() }
}

fn put_result(env: &AiEnv, inserts: &[(u32, &Path, &str, &str)], pages: &[u32]) {
    let mut t = format!("status = done\nsent = {}\ninserts = {}\n", pages.len(), inserts.len());
    for (i, (after, png, name, items)) in inserts.iter().enumerate() {
        t.push_str(&format!("insert.{i}.after = {after}\ninsert.{i}.png = {}\ninsert.{i}.name = {name}\ninsert.{i}.items = {items}\n", png.display()));
    }
    t.push_str(&format!("pages = {}\n", pages.len()));
    for (i, p) in pages.iter().enumerate() {
        t.push_str(&format!("page.{i} = {p},{:x},0,0\n", 0xabcdu64 + *p as u64));
    }
    std::fs::create_dir_all(env.ai_dir.join("jobs")).unwrap();
    std::fs::write(env.ai_dir.join("jobs").join("spain.result"), t).unwrap();
}

fn followup_insert_goes_after_the_answer() {
    let (mut nb, root) = open_fixture("insert");
    let env = env_for(&root);
    // [1, 2, 3, 4, 5]: 3 answers 2, 4 is the second page of that answer, 5 is an ordinary page
    let paper = nb.paper;
    check!(store_add_page(&mut nb, 4, paper) == 0 && nb.page_ids == vec![1, 2, 3, 4, 5]);
    let mut st = state(&[(3, 2), (4, 2)]);
    st.items.push(MarkItem { n: 1, page_id: 2, box_k: [1, 2, 3, 4], answer_page_id: 3, quote: "q".into() });
    st.continuations.insert(4);
    st.next_n = 2;
    check!(answers_save(&env.ai_dir, "spain", &st) == 0);
    let (pic1, pic2) = (root.join("w/a1.png"), root.join("w/a2.png"));
    write_pic(&pic1, 100);
    write_pic(&pic2, 200);
    // a follow-up on page 3, two pages long: both go after the continuation page 4, in order
    put_result(&env, &[(3, &pic1, "Follow-up · p.{p:3}", "2,3,5,6,7,8"), (3, &pic2, "Follow-up · p.{p:3} (2)", "")], &[3]);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &env) == Ok(2));
    check!(nb.page_ids.len() == 7 && nb.page_ids[..4] == [1, 2, 3, 4] && nb.page_ids[6] == 5);
    let (f1, f2) = (nb.page_ids[4], nb.page_ids[5]);
    let st = answers_load(&env.ai_dir, "spain");
    check!(st.answer_pages.get(&f1) == Some(&3) && st.answer_pages.get(&f2) == Some(&3));
    check!(st.items.iter().any(|i| i.n == 2 && i.page_id == 3 && i.answer_page_id == f1));
    check!(page_name(&nb, f1) == "Follow-up · p.3" && page_name(&nb, f2) == "Follow-up · p.3 (2)");
    // the follow-up's own chain goes back through the marked answer page to the book page
    check!(answer_chain(&st, f1) == vec![3, 2]);
    // the second page of the follow-up is recorded as a continuation, the first is not
    check!(st.continuations.contains(&4) && st.continuations.contains(&f2) && !st.continuations.contains(&f1));
    // and a later follow-up of the same answer goes after the continuation again (not after the first follow-up)
    check!(followup_anchor(&st, &nb.page_ids, 3) == 4);
    // a follow-up on the first follow-up page goes after its own second page
    check!(followup_anchor(&st, &nb.page_ids, f1) == f2);
}

fn legacy_state_is_recorded_on_apply() {
    let (mut nb, root) = open_fixture("legacy-apply");
    let env = env_for(&root);
    let paper = nb.paper;
    check!(store_add_page(&mut nb, 4, paper) == 0 && nb.page_ids == vec![1, 2, 3, 4, 5]);
    let mut st = state(&[(3, 2), (4, 2)]);
    st.items.push(MarkItem { n: 1, page_id: 2, box_k: [1, 2, 3, 4], answer_page_id: 3, quote: "q".into() });
    st.next_n = 2;
    check!(answers_save(&env.ai_dir, "spain", &st) == 0);
    // written before continuations were recorded: no section
    let path = env.ai_dir.join("answers/spain.ini");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.split("\n[continuations]").next().unwrap()).unwrap();
    let pic = root.join("w/a1.png");
    write_pic(&pic, 100);
    put_result(&env, &[(3, &pic, "Follow-up · p.{p:3}", "2,3,5,6,7,8")], &[3]);
    let mut nb = reload("spain");
    check!(ai_apply_pending(&mut nb, &env) == Ok(1));
    // the guess (4 goes on with 3) was recorded, and the follow-up went after it
    check!(nb.page_ids[..4] == [1, 2, 3, 4] && nb.page_ids.len() == 6);
    let st = answers_load(&env.ai_dir, "spain");
    check!(!st.legacy_continuations && st.continuations.contains(&4) && st.continuations.len() == 1);
}

const FOLLOWUP_ITEM: &str = r#"{"items":[
 {"page":3,"box":[100,200,300,260],"quote":"printed claim","question":"Why?","answer":"Because.","source_kind":"text","sources":[]}],
 "sources":[]}"#;

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn reply(text: &str) -> String {
    format!(
        "{{\"candidates\":[{{\"content\":{{\"role\":\"model\",\"parts\":[{{\"text\":\"{}\"}}]}},\"finishReason\":\"STOP\"}}],\
         \"usageMetadata\":{{\"promptTokenCount\":6200,\"candidatesTokenCount\":900,\"thoughtsTokenCount\":1400}}}}",
        esc(text)
    )
}

fn run_names_the_followup_page() {
    let (nb, root) = open_fixture("run");
    let env = env_for(&root);
    std::fs::write(env.ai_dir.join("gemini_key"), "AIzaTESTKEY\n").unwrap();
    let rd = root.join("replies");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::write(rd.join("1.json"), reply(FOLLOWUP_ITEM)).unwrap();
    std::fs::write(rd.join("1.status"), "200").unwrap();
    std::env::set_var("FAKE_CURL_LOG", root.join("calls.log"));
    std::env::set_var("FAKE_CURL_REPLY_DIR", &rd);
    std::env::set_var("GRIMOIRE_AI_CURL", fake_curl());
    std::env::remove_var("GRIMOIRE_AI_DOCS");
    // page 3 is an answer page (to page 2) and the reader wrote on it
    draw_line(&nb, 2, 300.0);
    check!(answers_save(&env.ai_dir, "spain", &state(&[(3, 2)])) == 0);
    let r = AskRequest { nb_id: "spain".into(), at_page_id: 3, preset_id: "explain-marks".into(), pages: PagesSel::NewMarks, context: ContextLevel::Nearby, web: false, instruction: String::new() };
    check!(ai_write_request(&env, &r) == 0);
    let out = ai_run(&env, "spain", 1_797_336_000);
    let AskOutcome::Done { inserts, .. } = &out else {
        eprintln!("outcome: {out:?}");
        check!(false);
        return;
    };
    check!(inserts.len() == 1 && inserts[0].after_page_id == 3);
    check!(inserts[0].name == "Follow-up · p.{p:3}");
    check!(inserts[0].items.len() == 1 && inserts[0].items[0].page_id == 3);
}

#[test]
fn test_ask_followups() {
    run!(chain_walks_to_the_book_page);
    run!(chain_survives_a_loop);
    run!(chain_with_missing_book_page);
    run!(anchor_skips_continuation_pages);
    run!(anchor_stops_at_a_page_output_answer);
    run!(anchor_guesses_for_a_state_with_no_record);
    run!(legacy_state_is_recorded_on_apply);
    run!(answer_page_with_ink_is_a_target);
    run!(nearby_is_taken_around_the_book_page);
    run!(chain_is_cut_to_the_nearest_three);
    run!(followup_text_names_the_chain);
    run!(followup_insert_goes_after_the_answer);
    run!(run_names_the_followup_page);
    done();
}

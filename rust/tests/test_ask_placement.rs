//! Ask: answers at the end of the notebook (fork: Ask). The answer section's boundary in the answer state
//! (ai_answers.rs), and where new answer pages go (ai_job.rs).
//! Design: docs/superpowers/specs/2026-12-24-ask-formulas-and-answers-at-end-design.md (workspace), section 5.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_job::*;
use grimoire::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;

fn state_with_answers(ids: &[u32]) -> NotebookAnswers {
    let mut a = NotebookAnswers::default();
    for &id in ids {
        a.answer_pages.insert(id, 1);
    }
    a
}

fn generated(a: &NotebookAnswers) -> HashSet<u32> {
    generated_pages(a, &HashSet::new())
}

// ---- the boundary (Task 7) ----

fn boundary_roundtrip() {
    let dir = tl_tmp();
    let ai = std::path::Path::new(&dir);
    let mut a = state_with_answers(&[8]);
    a.section_start = Some(8);
    check!(answers_save(ai, "20261224-000000-0001", &a) == 0);
    check!(answers_load(ai, "20261224-000000-0001").section_start == Some(8));
    a.section_start = None;
    check!(answers_save(ai, "20261224-000000-0002", &a) == 0);
    check!(answers_load(ai, "20261224-000000-0002").section_start.is_none());
    let text = std::fs::read_to_string(ai.join("answers/20261224-000000-0002.ini")).unwrap();
    check!(!text.contains("section_start"));
}

/// The owner's Thermodynamics notebook: its answers moved to the end by hand are the section, with nothing stored.
fn boundary_thermo() {
    let a = state_with_answers(&[2, 3, 5, 6, 8]);
    check!(answers_boundary(&a, &[1, 4, 7, 8, 6, 3, 2, 5], &generated(&a)) == Some(8));
}

/// A stored boundary holds with a notes page the owner added among the answers.
fn boundary_stored_survives_user_pages() {
    let mut a = state_with_answers(&[2, 3, 5, 6, 8]);
    a.section_start = Some(8);
    check!(answers_boundary(&a, &[1, 4, 7, 8, 6, 9, 3], &generated(&a)) == Some(8));
    // worked out instead, the notes page would end the trailing run
    a.section_start = None;
    check!(answers_boundary(&a, &[1, 4, 7, 8, 6, 9, 3], &generated(&a)) == Some(3));
}

fn boundary_stored_deleted_falls_back() {
    let mut a = state_with_answers(&[2, 3, 5, 6, 8]);
    a.section_start = Some(8);
    check!(answers_boundary(&a, &[1, 4, 7, 6, 3], &generated(&a)) == Some(6));
    // stored on a page that is no longer an answer page
    let mut b = state_with_answers(&[6, 3]);
    b.section_start = Some(7);
    check!(answers_boundary(&b, &[1, 4, 7, 6, 3], &generated(&b)) == Some(6));
}

fn boundary_none_when_last_is_notes() {
    let a = state_with_answers(&[2]);
    check!(answers_boundary(&a, &[1, 2, 7], &generated(&a)).is_none());
}

fn boundary_none_all_generated() {
    let a = state_with_answers(&[2, 3]);
    check!(answers_boundary(&a, &[2, 3], &generated(&a)).is_none());
    // a stored boundary on the first page has nothing before it either
    let mut b = state_with_answers(&[2, 3]);
    b.section_start = Some(2);
    check!(answers_boundary(&b, &[2, 3], &generated(&b)).is_none());
}

fn generated_includes_digest_and_feedback() {
    let mut a = state_with_answers(&[2]);
    a.digest_pages = HashMap::from([(5, "recap".to_string())]);
    let g = generated_pages(&a, &HashSet::from([9]));
    check!(g == HashSet::from([2, 5, 9]));
}

// ---- where new answers go (Task 8) ----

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

/// The Spain fixture (a PDF document, pages 1 to 4) in a fresh store, its AI dir beside it.
fn open_fixture(tag: &str) -> (NotebookInfo, PathBuf, AiEnv) {
    static N: AtomicU32 = AtomicU32::new(0);
    let base = PathBuf::from(tl_tmp()).join(format!("ask_pl_{}_{}_{}", std::process::id(), tag, N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain"), &root.join("notebooks").join("spain"));
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    let ai_dir = base.join("ai");
    std::fs::create_dir_all(&ai_dir).unwrap();
    // (the store's answer-picture check finds the state through ai_env())
    std::env::set_var("GRIMOIRE_AI_DIR", &ai_dir);
    (nb, base, AiEnv { ai_dir, curl: String::new() })
}

fn reload() -> NotebookInfo {
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    nb
}

fn write_pic(path: &Path, y: usize) {
    let mut px = vec![255u8; (W * H) as usize];
    for row in y..y + 20 {
        for x in 50..400 {
            px[row * W as usize + x] = 0;
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, encode_png_gray(&px, W, H)).unwrap();
}

/// A Done result of `inserts` (after, picture y, name, items) for the Spain notebook.
fn put_result(env: &AiEnv, base: &Path, inserts: &[(u32, usize, &str, &str)]) {
    let mut t = format!("status = done\nsent = 1\ninserts = {}\n", inserts.len());
    for (i, (after, y, name, items)) in inserts.iter().enumerate() {
        let png = base.join(format!("w/a{i}-{y}.png"));
        write_pic(&png, *y);
        t.push_str(&format!("insert.{i}.after = {after}\ninsert.{i}.png = {}\ninsert.{i}.name = {name}\ninsert.{i}.items = {items}\n", png.display()));
    }
    t.push_str("pages = 0\n");
    std::fs::create_dir_all(env.ai_dir.join("jobs")).unwrap();
    std::fs::write(env.ai_dir.join("jobs").join("spain.result"), t).unwrap();
}

/// The pages that were there before keep their order.
fn kept_order(nb: &NotebookInfo, before: &[u32]) -> bool {
    let at: Vec<usize> = before.iter().filter_map(|id| nb.page_ids.iter().position(|p| p == id)).collect();
    at.len() == before.len() && at.windows(2).all(|w| w[0] < w[1])
}

/// Adds `n` blank pages at the end (ids 5, 6, …).
fn add_pages(nb: &mut NotebookInfo, n: usize) {
    for _ in 0..n {
        let (paper, at) = (nb.paper, nb.npages());
        assert_eq!(store_add_page(nb, at, paper), 0);
    }
}

/// An answer to a mark on document page 1 goes after the document's last page, and starts the section.
fn answer_goes_to_end() {
    let (_, base, env) = open_fixture("end");
    put_result(&env, &base, &[(1, 100, "Answers · p.{p:1}", "1,1,1,2,3,4")]);
    let mut nb = reload();
    check!(ai_apply_pending(&mut nb, &env) == Ok(1));
    check!(nb.page_ids.len() == 5 && nb.page_ids[..4] == [1, 2, 3, 4]);
    let a = nb.page_ids[4];
    let st = answers_load(&env.ai_dir, "spain");
    check!(st.answer_pages.get(&a) == Some(&1));
    check!(st.section_start == Some(a));
    check!(st.items.iter().any(|i| i.n == 1 && i.answer_page_id == a));
}

/// One run's answers go to the end in the order the result lists them, a long one's pages together.
fn run_keeps_order() {
    let (_, base, env) = open_fixture("order");
    put_result(&env, &base, &[(1, 100, "Answers · p.{p:1}", "1,1,1,2,3,4"), (3, 200, "Answers · p.{p:3}", "2,3,1,2,3,4"), (3, 300, "Answers · p.{p:3} (2)", "")]);
    let mut nb = reload();
    check!(ai_apply_pending(&mut nb, &env) == Ok(3));
    check!(nb.page_ids.len() == 7 && nb.page_ids[..4] == [1, 2, 3, 4]);
    let st = answers_load(&env.ai_dir, "spain");
    let (a1, a3, a3b) = (nb.page_ids[4], nb.page_ids[5], nb.page_ids[6]);
    check!(st.answer_pages.get(&a1) == Some(&1) && st.answer_pages.get(&a3) == Some(&3) && st.answer_pages.get(&a3b) == Some(&3));
    check!(st.continuations.contains(&a3b) && !st.continuations.contains(&a3));
    check!(st.section_start == Some(a1));
}

/// A follow-up (a question marked on an answer page) goes right after that answer, not at the end.
fn followup_after_its_answer() {
    let (mut nb, base, env) = open_fixture("followup");
    add_pages(&mut nb, 2);
    check!(nb.page_ids == vec![1, 2, 3, 4, 5, 6]);
    let mut st = NotebookAnswers::default();
    st.answer_pages.insert(5, 1);
    st.answer_pages.insert(6, 3);
    st.section_start = Some(5);
    check!(answers_save(&env.ai_dir, "spain", &st) == 0);
    put_result(&env, &base, &[(5, 100, "Follow-up · p.{p:5}", "1,5,1,2,3,4")]);
    let mut nb = reload();
    check!(ai_apply_pending(&mut nb, &env) == Ok(1));
    check!(nb.page_ids.len() == 7 && nb.page_ids[..5] == [1, 2, 3, 4, 5] && nb.page_ids[6] == 6);
    check!(answers_load(&env.ai_dir, "spain").section_start == Some(5));
}

/// The Background brief still goes before the document's first page.
fn before_document_unchanged() {
    let (_, base, env) = open_fixture("brief");
    put_result(&env, &base, &[(0, 100, "Background brief", "")]);
    let mut nb = reload();
    check!(ai_apply_pending(&mut nb, &env) == Ok(1));
    check!(nb.page_ids.len() == 5 && nb.page_ids[1..] == [1, 2, 3, 4]);
}

/// The owner's case: answers already at the end (by hand, or from before) are the section; a new answer goes after
/// them, and the section starts at the first of them.
fn thermo_boundary_from_trailing_run() {
    let (mut nb, base, env) = open_fixture("thermo");
    add_pages(&mut nb, 4);
    check!(nb.page_ids == vec![1, 2, 3, 4, 5, 6, 7, 8]);
    let mut st = NotebookAnswers::default();
    for (a, of) in [(6, 1), (7, 2), (8, 2)] {
        st.answer_pages.insert(a, of);
    }
    check!(answers_save(&env.ai_dir, "spain", &st) == 0);
    put_result(&env, &base, &[(4, 100, "Answers · p.{p:4}", "1,4,1,2,3,4")]);
    let mut nb = reload();
    check!(ai_apply_pending(&mut nb, &env) == Ok(1));
    check!(nb.page_ids.len() == 9 && nb.page_ids[..8] == [1, 2, 3, 4, 5, 6, 7, 8]);
    check!(answers_load(&env.ai_dir, "spain").section_start == Some(6));
}

/// The book digest's pages keep their own placement (after the page they go after).
fn digest_still_anchored() {
    let (_, base, env) = open_fixture("digest");
    let png = base.join("w/recap.png");
    write_pic(&png, 100);
    let ins = PendingInsert { after_page_id: 1, png, name: "Recap".into(), bg_key: None, items: Vec::new() };
    let mut nb = reload();
    check!(ai_apply_inserts(&mut nb, &env, &[ins], Some("recap")) == Ok(1));
    check!(nb.page_ids.len() == 5 && nb.page_ids[0] == 1 && nb.page_ids[2..] == [2, 3, 4]);
    check!(answers_load(&env.ai_dir, "spain").section_start.is_none());
}

/// Whatever goes in, the pages already there keep their order.
fn existing_pages_never_move() {
    let (mut nb, base, env) = open_fixture("order-kept");
    add_pages(&mut nb, 2);
    let before = nb.page_ids.clone();
    let mut st = NotebookAnswers::default();
    st.answer_pages.insert(6, 1);
    check!(answers_save(&env.ai_dir, "spain", &st) == 0);
    put_result(&env, &base, &[(0, 100, "Background brief", ""), (2, 200, "Answers · p.{p:2}", "1,2,1,2,3,4"), (6, 300, "Follow-up · p.{p:6}", "2,6,1,2,3,4")]);
    let mut nb = reload();
    check!(ai_apply_pending(&mut nb, &env) == Ok(3));
    check!(kept_order(&nb, &before));
}

/// Storing the boundary (the editor's turn before the answers) keeps an old state's guessed continuation pages:
/// written down, as applying a result does, never dropped.
fn storing_boundary_keeps_legacy_continuations() {
    let dir = tl_tmp();
    let ai = std::path::Path::new(&dir);
    // [1, 2, A, A2]: A2 goes on with A (same answered page, no item of its own), in a file from before continuations
    let mut a = state_with_answers(&[3, 4]);
    a.items.push(MarkItem { n: 1, page_id: 1, box_k: [1, 2, 3, 4], answer_page_id: 3, quote: String::new() });
    check!(answers_save(ai, "20261224-000000-0003", &a) == 0);
    let path = ai.join("answers/20261224-000000-0003.ini");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.split("\n[continuations]").next().unwrap()).unwrap();
    check!(answers_load(ai, "20261224-000000-0003").legacy_continuations);
    check!(answers_set_section(ai, "20261224-000000-0003", &[1, 2, 3, 4], 3) == 0);
    let st = answers_load(ai, "20261224-000000-0003");
    check!(st.section_start == Some(3));
    check!(!st.legacy_continuations && st.continuations.contains(&4));
}

#[test]
fn test_ask_placement() {
    run!(boundary_roundtrip);
    run!(boundary_thermo);
    run!(boundary_stored_survives_user_pages);
    run!(boundary_stored_deleted_falls_back);
    run!(boundary_none_when_last_is_notes);
    run!(boundary_none_all_generated);
    run!(generated_includes_digest_and_feedback);
    run!(answer_goes_to_end);
    run!(run_keeps_order);
    run!(followup_after_its_answer);
    run!(before_document_unchanged);
    run!(thermo_boundary_from_trailing_run);
    run!(digest_still_anchored);
    run!(existing_pages_never_move);
    run!(storing_boundary_keeps_legacy_continuations);
    done();
}

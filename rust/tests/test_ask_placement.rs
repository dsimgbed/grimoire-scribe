//! Ask: answers at the end of the notebook (fork: Ask). The answer section's boundary in the answer state
//! (ai_answers.rs), and where new answer pages go (ai_job.rs).
//! Design: docs/superpowers/specs/2026-12-24-ask-formulas-and-answers-at-end-design.md (workspace), section 5.

mod testlib;
use grimoire::ai_answers::*;
use std::collections::{HashMap, HashSet};
use testlib::*;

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

#[test]
fn test_ask_placement() {
    run!(boundary_roundtrip);
    run!(boundary_thermo);
    run!(boundary_stored_survives_user_pages);
    run!(boundary_stored_deleted_falls_back);
    run!(boundary_none_when_last_is_notes);
    run!(boundary_none_all_generated);
    run!(generated_includes_digest_and_feedback);
    done();
}

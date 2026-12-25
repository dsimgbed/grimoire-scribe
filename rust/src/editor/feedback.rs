//! Coach (fork): the editor's end of a study coach's remarks coming back into a notebook (coach_feedback.rs).
//! What the thin `// fork: Coach` hooks in editor.rs call is here: queued feedback goes into the notebook as it
//! is opened, the numbered square badges on the marked text of each remark, and the taps on them. A feedback
//! page is a template-role picture page like Ask's answer page, and its badge is a square where Ask's is a
//! circle. Never touches `Page.strokes`: a badge is painted onto the screen over the page, as Ask's is. These
//! run whether or not Ask is set up (its key and curl): no `ask_on()` anywhere here.

use super::*;
use crate::ai_answers::{badge_rects, NotebookAnswers};
use crate::coach_feedback::{feedback_apply_queued, feedback_store_dir, marks_all, queue_list};
use std::cell::RefCell;

// The marks of the open notebook (one state per applied feedback file), kept so a paint reads no file.
thread_local! {
    static MARKS: RefCell<Option<(String, Vec<NotebookAnswers>)>> = const { RefCell::new(None) };
}

fn marks_reload(nb_id: &str) {
    let all = marks_all(&feedback_store_dir(), nb_id);
    MARKS.with(|c| *c.borrow_mut() = Some((nb_id.to_string(), all)));
}

fn with_marks<R>(nb_id: &str, f: impl FnOnce(&[NotebookAnswers]) -> R) -> Option<R> {
    MARKS.with(|c| c.borrow().as_ref().filter(|(id, _)| id == nb_id).map(|(_, st)| f(st)))
}

/// A notebook has just opened: the feedback queued for it goes in (the page list and names are read again, the open
/// page kept by its id, as after an Ask answer), and the marks are read for the badges. A notebook with nothing
/// queued is not touched.
pub(super) fn feedback_on_open(a: &mut App) {
    if !ed_ref(a).open {
        return;
    }
    let nb_id = ed_ref(a).nb.id.as_str().to_string();
    let dir = feedback_store_dir();
    let queue = queue_list(&dir, &nb_id);
    // (an entry with no page to insert, damaged for good, stays queued but must not save, reload and log at every open)
    if queue.iter().any(|q| !q.inserts.is_empty()) {
        // (the marks are read inside, before the editor composes the new pages: the badges are there at once)
        let done = ask::apply_open(a, |nb, _env| {
            let r = feedback_apply_queued(nb, &dir, &queue);
            marks_reload(nb.id.as_str());
            r
        });
        match done {
            Ok(n) if n > 0 => app_toast(a, &feedback_added_message(n), 4000),
            Ok(_) => {}
            Err(e) => qlog!("coach: could not add the waiting feedback: %s", e.as_str()),
        }
    } else if queue.iter().any(|q| q.remarks > 0) {
        qlog!("coach: the feedback waiting for %s has no readable page; left in the queue", nb_id.as_str());
    }
    marks_reload(&nb_id);
}

/// The toast for feedback pages that were put into the open notebook.
fn feedback_added_message(pages: u32) -> String {
    // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the study coach's remarks were added to the notebook as new pages (%d of them), each after the page it is about.
    cformat!(ng_("%d coach feedback page added", "%d coach feedback pages added", pages as i64), pages as i32)
}

/// The page badge `n` of `st` leads to, when the notebook still has it.
fn badge_page(st: &NotebookAnswers, nb: &NotebookInfo, n: u32) -> Option<u32> {
    st.items.iter().find(|it| it.n == n).map(|it| it.answer_page_id).filter(|id| nb.page_ids.contains(id))
}

/// The open page's feedback badges, in draw order (the files' states oldest first): the page a badge leads to
/// and its place on the page. One whose feedback page is gone from the notebook is left out.
fn page_badges(a: &App, pid: u32) -> Vec<(u32, Rect)> {
    let s = ed_ref(a);
    let (pw, ph, dpi) = (s.pgw, s.pgh, a.dpi);
    with_marks(s.nb.id.as_str(), |states| {
        states.iter().flat_map(|st| badge_rects(st, pid, pw, ph, dpi).into_iter().filter_map(move |(n, pr)| badge_page(st, &s.nb, n).map(|to| (n, to, pr)))).map(|(n, _, pr)| (n, pr)).collect()
    })
    .unwrap_or_default()
}

/// Rightmost x edge (page px) of any feedback badge overlapping the top band `[0, band_bottom)`, or 0. // fork: Sessions
pub(super) fn feedback_top_right(a: &App, pid: u32, band_bottom: i32) -> i32 { // fork: Sessions
    page_badges(a, pid).into_iter().filter(|(_, r)| r.y < band_bottom).map(|(_, r)| r.x + r.w).max().unwrap_or(0) // fork: Sessions
} // fork: Sessions

/// The numbered square badges of the remarks on the open page, over the strokes (never into them): a black
/// square, a white one inside it, the number in bold. The same size and place as Ask's disc would have.
pub(super) fn feedback_badges_paint(a: &mut App, r: Rect) {
    let s = ed_ref(a);
    let pid = s.open_pid();
    if !s.open || pid == 0 {
        return;
    }
    let (pw, ph) = (s.pgw, s.pgh);
    let rects = page_badges(a, pid);
    if rects.is_empty() {
        return;
    }
    let page_clip = page_to_screen(a, Rect { x: 0, y: 0, w: pw, h: ph });
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, rect_intersect(r, rect_intersect(clip, page_clip)));
    for (n, pr) in rects {
        let sr = page_to_screen(a, pr);
        if !rect_overlaps(a.screen.clip, sr) {
            continue;
        }
        let side = sr.w.min(sr.h);
        let ring = (side / 8).max(2);
        canvas_fill(&mut a.screen, sr, 0);
        canvas_fill(&mut a.screen, Rect { x: sr.x + ring, y: sr.y + ring, w: sr.w - 2 * ring, h: sr.h - 2 * ring }, 255);
        let label = n.to_string();
        font_draw_centered(&mut a.screen, FontFace::Bold, side as f32 / 2.0 * 1.1, sr, &label, 0);
    }
    a.screen.clip = clip;
}

/// A badge is tapped within this many mm (a finger's reach, as Ask's).
const BADGE_HIT_MM: f32 = 9.0;
/// A tap in the top of a feedback page this high goes back to the page it is about.
const BACK_MM: f32 = 20.0;

/// A finger's tap at (x, y) on the page: a badge goes to the feedback page it numbers; the top of a feedback page
/// goes back to the page it is about. True when it did either.
pub(super) fn feedback_follow(a: &mut App, x: f32, y: f32) -> bool {
    feedback_follow_in(a, x, y, true)
}

/// `feedback_follow`, the top of a feedback page going back only when `back` (a corner's tap gives way to a
/// badge, not to that unmarked band: fork: Edge gestures).
pub(super) fn feedback_follow_in(a: &mut App, x: f32, y: f32, back: bool) -> bool {
    let s = ed_ref(a);
    let pid = s.open_pid();
    // (a tap while a selection is up belongs to the selection, as it does for an Ask badge)
    if !s.open || pid == 0 || s.sel.state != crate::editor::select::SelState::Off {
        return false;
    }
    let (pw, dpi) = (s.pgw, a.dpi);
    let id = s.nb.id.as_str().to_string();
    let hit = mm_to_px(BADGE_HIT_MM, dpi).round() as i32;
    // (the topmost badge: the last one drawn)
    let badge_to = {
        let states_to: Vec<(u32, Rect)> = with_marks(&id, |states| {
            states
                .iter()
                .flat_map(|st| badge_rects(st, pid, pw, s.pgh, dpi).into_iter().filter_map(move |(n, pr)| badge_page(st, &s.nb, n).map(|to| (to, pr))))
                .collect()
        })
        .unwrap_or_default();
        states_to.into_iter().rev().find_map(|(to, pr)| {
            let sr = page_to_screen(a, pr);
            let grow = ((hit - sr.w.min(sr.h)) / 2).max(0);
            rect_contains(rect_inflate(sr, grow), x as i32, y as i32).then_some(to)
        })
    };
    let (mut px, mut py) = (0.0, 0.0);
    to_page(ed_ref(a), x, y, &mut px, &mut py);
    let back_to = || {
        if !back || px < 0.0 || px >= pw as f32 || py < 0.0 || py >= mm_to_px(BACK_MM, dpi) {
            return None;
        }
        with_marks(&id, |states| states.iter().find_map(|st| st.answer_pages.get(&pid).copied())).flatten()
    };
    let Some(to) = badge_to.or_else(back_to).filter(|&p| p != 0) else { return false };
    let Some(i) = ed_ref(a).nb.page_ids.iter().position(|&p| p == to) else { return false };
    go_to_page_pushing(a, i as i32)
}

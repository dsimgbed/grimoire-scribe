//! Pure replay model for ink + audio sessions (fork: Sessions).
//!
//! Consumes decoded [`Rec`] records from `session_log` and answers queries about what any page
//! looked like at log time `t`, which page was being viewed at `t`, what changed between two
//! timestamps, and which logged stroke is nearest a tap. Never reads or modifies live `.qpg` page
//! files or editor state.
//!
//! Base-snapshot rule: for each page, `Add` records at the exact timestamp `t` of that page's
//! very first record in the session (before any `Remove`, later timestamp, or second `View` on
//! that page) are marked `base = true`. They are included in `page_at`/`stroke_at`/`steps_between`
//! so replay reproduces pre-session ink, and skipped by `ink_time_at` so tapping pre-session ink
//! never jumps the audio.

use crate::page::{Page, Stroke};
use crate::paper::PaperKind;
use crate::session_log::{Rec, StrokeKey};
use std::collections::HashMap;

#[derive(Clone, Debug)]
struct TimedStroke {
    add_t: u32,
    remove_t: Option<u32>,
    base: bool,
    stroke: Box<Stroke>,
}

#[derive(Clone, Debug, Default)]
struct PageTimeline {
    /// Strokes added to this page in chronological (log) order of `add_t`.
    strokes: Vec<TimedStroke>,
}

/// Pre-indexed timeline of a decoded session log.
#[derive(Clone, Debug)]
pub struct Replay {
    pages_order: Vec<u32>,
    pages: HashMap<u32, PageTimeline>,
    views: Vec<(u32, u32)>,
    end_t: u32,
}

/// Incremental change on one page across the half-open time window `(from_t, to_t]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub page: u32,
    /// Indices into `page_at(r, page, to_t, ..).strokes` for strokes added in `(from_t, to_t]`
    /// that are still present at `to_t`.
    pub added: Vec<usize>,
    /// True when any stroke on `page` was removed in `(from_t, to_t]`.
    pub removed: bool,
}

fn rec_t(rec: &Rec) -> u32 {
    match *rec {
        Rec::Anchor { t, .. }
        | Rec::View { t, .. }
        | Rec::Add { t, .. }
        | Rec::Remove { t, .. }
        | Rec::Stop { t } => t,
    }
}

fn note_page<'a>(
    pages_order: &mut Vec<u32>,
    pages: &'a mut HashMap<u32, PageTimeline>,
    page: u32,
) -> &'a mut PageTimeline {
    pages.entry(page).or_insert_with(|| {
        pages_order.push(page);
        PageTimeline::default()
    })
}

/// Builds a [`Replay`] from decoded session records.
///
/// Records are stably ordered by `t` (ties keep log order). Each `Remove` matches one stroke with
/// the same key on that page using LIFO multiset semantics (removing the most recently added copy
/// still present).
pub fn replay_load(mut recs: Vec<Rec>) -> Replay {
    recs.sort_by_key(rec_t);
    let end_t = recs.last().map(rec_t).unwrap_or(0);

    let mut pages_order = Vec::new();
    let mut pages: HashMap<u32, PageTimeline> = HashMap::new();
    let mut views = Vec::new();
    let mut live_by_page: HashMap<u32, HashMap<StrokeKey, Vec<usize>>> = HashMap::new();
    // Per-page first-sight snapshot tracker: `(first_t, snapshot_open)`.
    let mut snap_by_page: HashMap<u32, (u32, bool)> = HashMap::new();

    for rec in recs {
        match rec {
            Rec::Anchor { .. } | Rec::Stop { .. } => {}
            Rec::View { t, page } => {
                note_page(&mut pages_order, &mut pages, page);
                snap_by_page
                    .entry(page)
                    .and_modify(|(_, open)| *open = false)
                    .or_insert((t, true));
                views.push((t, page));
            }
            Rec::Add { t, page, key, stroke } => {
                let tl = note_page(&mut pages_order, &mut pages, page);
                let snap = snap_by_page.entry(page).or_insert((t, true));
                let base = if snap.1 && t == snap.0 {
                    true
                } else {
                    snap.1 = false;
                    false
                };
                let idx = tl.strokes.len();
                tl.strokes.push(TimedStroke { add_t: t, remove_t: None, base, stroke });
                live_by_page.entry(page).or_default().entry(key).or_default().push(idx);
            }
            Rec::Remove { t, page, key } => {
                let tl = note_page(&mut pages_order, &mut pages, page);
                snap_by_page
                    .entry(page)
                    .and_modify(|(_, open)| *open = false)
                    .or_insert((t, false));
                if let Some(idx) = live_by_page
                    .get_mut(&page)
                    .and_then(|m| m.get_mut(&key))
                    .and_then(Vec::pop)
                {
                    tl.strokes[idx].remove_t = Some(t);
                }
            }
        }
    }

    Replay { pages_order, pages, views, end_t }
}

/// Returns all pages seen in the session log, in first-seen order without duplicates.
pub fn replay_pages(r: &Replay) -> Vec<u32> {
    r.pages_order.clone()
}

/// Returns the final timestamp `t` (ms since session start) across all records, or `0` if empty.
pub fn replay_end_t(r: &Replay) -> u32 {
    r.end_t
}

/// Reconstructs `page` as of log time `t` (including records with `rec.t <= t`), in drawing order.
pub fn page_at(r: &Replay, page: u32, t: u32, w: i32, h: i32, paper: PaperKind) -> Page {
    let mut out = Page { w, h, paper, ..Default::default() };
    let Some(tl) = r.pages.get(&page) else {
        return out;
    };
    for entry in &tl.strokes {
        if entry.add_t > t {
            break;
        }
        if entry.remove_t.is_none_or(|rt| rt > t) {
            out.strokes.push(entry.stroke.clone());
        }
    }
    out
}

/// Returns the page of the last `Rec::View` with `rec.t <= t`, or `None` before the first `View`.
pub fn view_at(r: &Replay, t: u32) -> Option<u32> {
    let idx = r.views.partition_point(|&(vt, _)| vt <= t);
    if idx == 0 {
        None
    } else {
        Some(r.views[idx - 1].1)
    }
}

/// Returns a borrowed reference to the `index`-th stroke present on `page` at log time `t`
/// (same indexing as `page_at(r, page, t, ..).strokes` and `Step.added`).
pub fn stroke_at(r: &Replay, page: u32, t: u32, index: usize) -> Option<&Stroke> {
    let tl = r.pages.get(&page)?;
    let mut live_idx = 0usize;
    for entry in &tl.strokes {
        if entry.add_t > t {
            break;
        }
        if entry.remove_t.is_none_or(|rt| rt > t) {
            if live_idx == index {
                return Some(&entry.stroke);
            }
            live_idx += 1;
        }
    }
    None
}

/// Reports what changed on `page` in `(from_t, to_t]`: indices into `page_at(r, page, to_t, ..)`
/// of newly added strokes still present at `to_t`, and whether any stroke was removed in that window.
pub fn steps_between(r: &Replay, page: u32, from_t: u32, to_t: u32) -> Step {
    let mut added = Vec::new();
    let mut removed = false;
    if from_t >= to_t {
        return Step { page, added, removed };
    }
    let Some(tl) = r.pages.get(&page) else {
        return Step { page, added, removed };
    };
    let mut live_idx = 0usize;
    for entry in &tl.strokes {
        if entry.add_t > to_t {
            break;
        }
        if entry.remove_t.is_some_and(|rt| rt > from_t && rt <= to_t) {
            removed = true;
        }
        if entry.remove_t.is_none_or(|rt| rt > to_t) {
            if entry.add_t > from_t {
                added.push(live_idx);
            }
            live_idx += 1;
        }
    }
    Step { page, added, removed }
}

/// Among strokes present on `page` at `replay_end_t(r)`, returns the add timestamp `t` of the
/// stroke with a point nearest `(x, y)` within `radius_px` (ties prefer the later-added stroke).
pub fn ink_time_at(r: &Replay, page: u32, x: f32, y: f32, radius_px: f32) -> Option<u32> {
    if !x.is_finite() || !y.is_finite() || !radius_px.is_finite() || radius_px < 0.0 {
        return None;
    }
    let tl = r.pages.get(&page)?;
    let xf = x as f64;
    let yf = y as f64;
    let r2 = (radius_px as f64) * (radius_px as f64);
    let mut best: Option<(f64, u32)> = None;
    for entry in &tl.strokes {
        if entry.remove_t.is_some() || entry.base {
            continue;
        }
        for pt in &entry.stroke.pts {
            let dx = (pt.x as f64) - xf;
            let dy = (pt.y as f64) - yf;
            let d2 = dx * dx + dy * dy;
            if d2 <= r2 && best.is_none_or(|(best_d2, _)| d2 <= best_d2) {
                best = Some((d2, entry.add_t));
            }
        }
    }
    best.map(|(_, t)| t)
}

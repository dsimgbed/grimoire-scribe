//! Session replay model tests (src/session_replay.rs): page reconstruction at any log timestamp,
//! backward scrubbing over erased strokes, view tracking across page turns, incremental step
//! diffs, and tap-to-ink time lookup.

use grimoire::prelude::*;
use grimoire::session_log::{stroke_key, Rec};
use grimoire::session_replay::{
    ink_time_at, page_at, replay_end_t, replay_load, replay_pages, steps_between, stroke_at, view_at, Step,
};

fn make_stroke(tool: ToolKind, seed: u32, pts: &[(f32, f32)]) -> Box<Stroke> {
    let mut params = ToolParams::default();
    tool_params_default(tool, &mut params);
    let mut s = stroke_new(tool, &params, seed);
    for (i, &(x, y)) in pts.iter().enumerate() {
        let q = PenSample {
            x,
            y,
            pressure: 0.5,
            tilt_x: 0.0,
            tilt_y: 0.0,
            t_ms: (i as u32) * 16,
        };
        stroke_append(&mut s, &q, 300.0);
    }
    s
}

#[test]
fn page_at_follows_adds_and_removes() {
    let empty = replay_load(Vec::new());
    assert!(replay_pages(&empty).is_empty());
    assert_eq!(replay_end_t(&empty), 0);
    let blank = page_at(&empty, 1, 0, 1860, 2480, PAPER_MEDIUM);
    assert_eq!((blank.w, blank.h, blank.paper), (1860, 2480, PAPER_MEDIUM));
    assert!(blank.strokes.is_empty());

    let s1 = make_stroke(TOOL_INK_PEN, 1, &[(10.0, 20.0), (30.0, 40.0)]);
    let k1 = stroke_key(&s1);

    // Two distinct strokes sharing the same StrokeKey (same tool, seed, ext, len, first & last pts;
    // distinct middle point) to verify LIFO multiset removal takes the most recently added copy.
    let dup_first = make_stroke(TOOL_PENCIL, 7, &[(50.0, 50.0), (60.0, 70.0), (90.0, 90.0)]);
    let dup_second = make_stroke(TOOL_PENCIL, 7, &[(50.0, 50.0), (80.0, 55.0), (90.0, 90.0)]);
    let k_dup = stroke_key(&dup_first);
    assert_eq!(k_dup, stroke_key(&dup_second));

    let s_other_page = make_stroke(TOOL_MARKER, 9, &[(200.0, 200.0), (240.0, 220.0)]);
    let k_other = stroke_key(&s_other_page);

    let s_replaced = make_stroke(TOOL_BALLPOINT, 11, &[(15.0, 25.0), (35.0, 45.0)]);
    let k_replaced = stroke_key(&s_replaced);

    let recs = vec![
        Rec::Anchor { t: 0, boot_ms: 10_000, real_ms: 1_766_670_000_000 },
        Rec::View { t: 0, page: 3 },
        Rec::Add { t: 0, page: 3, key: k1, stroke: s1.clone() },
        Rec::Add { t: 100, page: 3, key: k_dup, stroke: dup_first.clone() },
        Rec::View { t: 150, page: 1 },
        Rec::Add { t: 160, page: 1, key: k_other, stroke: s_other_page.clone() },
        Rec::View { t: 180, page: 3 },
        Rec::Add { t: 200, page: 3, key: k_dup, stroke: dup_second.clone() },
        Rec::Remove { t: 300, page: 3, key: k_dup },
        // Same-timestamp Remove then Add (lasso move / undo pattern) keeps the new stroke at t=400.
        Rec::Remove { t: 400, page: 3, key: k1 },
        Rec::Add { t: 400, page: 3, key: k_replaced, stroke: s_replaced.clone() },
        Rec::Stop { t: 500 },
    ];

    let r = replay_load(recs);
    assert_eq!(replay_pages(&r), vec![3, 1]);
    assert_eq!(replay_end_t(&r), 500);

    let p0 = page_at(&r, 3, 0, 1860, 2480, PAPER_GRID);
    assert_eq!((p0.w, p0.h, p0.paper), (1860, 2480, PAPER_GRID));
    assert_eq!(p0.strokes.len(), 1);
    assert_eq!(p0.strokes[0].seed, 1);

    let p200 = page_at(&r, 3, 200, 1860, 2480, PAPER_BLANK);
    assert_eq!(p200.strokes.len(), 3);
    assert_eq!(p200.strokes[0].seed, 1);
    assert_eq!(p200.strokes[1].pts[1].x, 60.0);
    assert_eq!(p200.strokes[2].pts[1].x, 80.0);

    // At t = 300, removing k_dup removes the most recently added copy (dup_second), keeping dup_first.
    let p300 = page_at(&r, 3, 300, 1860, 2480, PAPER_BLANK);
    assert_eq!(p300.strokes.len(), 2);
    assert_eq!(p300.strokes[0].seed, 1);
    assert_eq!(p300.strokes[1].pts[1].x, 60.0);

    // At t = 400, k1 is gone and s_replaced is appended in drawing order.
    let p400 = page_at(&r, 3, 400, 1860, 2480, PAPER_BLANK);
    assert_eq!(p400.strokes.len(), 2);
    assert_eq!(p400.strokes[0].pts[1].x, 60.0);
    assert_eq!(p400.strokes[1].seed, 11);

    // Page 1 is isolated from page 3's edits.
    let p1_before = page_at(&r, 1, 159, 1860, 2480, PAPER_BLANK);
    assert!(p1_before.strokes.is_empty());
    let p1_after = page_at(&r, 1, 500, 1860, 2480, PAPER_BLANK);
    assert_eq!(p1_after.strokes.len(), 1);
    assert_eq!(p1_after.strokes[0].seed, 9);
}

#[test]
fn erased_ink_reappears_before_erase_time() {
    let sa = make_stroke(TOOL_INK_PEN, 10, &[(10.0, 10.0), (20.0, 20.0)]);
    let sb = make_stroke(TOOL_INK_PEN, 20, &[(30.0, 30.0), (40.0, 40.0)]);
    let sc = make_stroke(TOOL_INK_PEN, 30, &[(50.0, 50.0), (60.0, 60.0)]);
    let (ka, kb, kc) = (stroke_key(&sa), stroke_key(&sb), stroke_key(&sc));

    let r = replay_load(vec![
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 100, page: 1, key: ka, stroke: sa },
        Rec::Add { t: 200, page: 1, key: kb, stroke: sb },
        Rec::Remove { t: 500, page: 1, key: ka },
        Rec::Add { t: 700, page: 1, key: kc, stroke: sc },
    ]);

    assert_eq!(replay_end_t(&r), 700);

    // At the end of the session, A is gone and [B, C] remain.
    let end = page_at(&r, 1, 700, 1000, 1400, PAPER_BLANK);
    let end_seeds: Vec<u32> = end.strokes.iter().map(|s| s.seed).collect();
    assert_eq!(end_seeds, vec![20, 30]);

    // At exact erase time (500), A is already erased; only B is present.
    let at_erase = page_at(&r, 1, 500, 1000, 1400, PAPER_BLANK);
    let at_erase_seeds: Vec<u32> = at_erase.strokes.iter().map(|s| s.seed).collect();
    assert_eq!(at_erase_seeds, vec![20]);

    // Scrubbing back before erase time (499) brings A back in original drawing order [A, B].
    let before_erase = page_at(&r, 1, 499, 1000, 1400, PAPER_BLANK);
    let before_seeds: Vec<u32> = before_erase.strokes.iter().map(|s| s.seed).collect();
    assert_eq!(before_seeds, vec![10, 20]);

    // Scrubbing further back to 100 shows [A], and 99 shows nothing.
    let at_100 = page_at(&r, 1, 100, 1000, 1400, PAPER_BLANK);
    assert_eq!(at_100.strokes.len(), 1);
    assert_eq!(at_100.strokes[0].seed, 10);

    let at_99 = page_at(&r, 1, 99, 1000, 1400, PAPER_BLANK);
    assert!(at_99.strokes.is_empty());
}

#[test]
fn view_at_follows_page_turns() {
    let r = replay_load(vec![
        Rec::Anchor { t: 0, boot_ms: 1000, real_ms: 2000 },
        Rec::View { t: 100, page: 1 },
        Rec::View { t: 500, page: 3 },
        // Tie at t = 500 keeps log order, so page 2 is the last View at t <= 500.
        Rec::View { t: 500, page: 2 },
        Rec::View { t: 900, page: 1 },
        Rec::Stop { t: 1200 },
    ]);

    assert_eq!(view_at(&r, 0), None);
    assert_eq!(view_at(&r, 99), None);
    assert_eq!(view_at(&r, 100), Some(1));
    assert_eq!(view_at(&r, 499), Some(1));
    assert_eq!(view_at(&r, 500), Some(2));
    assert_eq!(view_at(&r, 899), Some(2));
    assert_eq!(view_at(&r, 900), Some(1));
    assert_eq!(view_at(&r, 5000), Some(1));

    let no_views = replay_load(vec![Rec::Anchor { t: 0, boot_ms: 1, real_ms: 2 }]);
    assert_eq!(view_at(&no_views, 0), None);
    assert_eq!(view_at(&no_views, 100), None);
}

#[test]
fn steps_between_reports_adds_only() {
    let s0 = make_stroke(TOOL_INK_PEN, 1, &[(10.0, 10.0)]);
    let s1 = make_stroke(TOOL_INK_PEN, 2, &[(20.0, 20.0)]);
    let s2 = make_stroke(TOOL_INK_PEN, 3, &[(30.0, 30.0)]);
    let s3 = make_stroke(TOOL_INK_PEN, 4, &[(40.0, 40.0)]);
    let s_other = make_stroke(TOOL_INK_PEN, 5, &[(50.0, 50.0)]);

    let r = replay_load(vec![
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 0, page: 1, key: stroke_key(&s0), stroke: s0 },
        Rec::Add { t: 100, page: 1, key: stroke_key(&s1), stroke: s1 },
        Rec::Add { t: 200, page: 2, key: stroke_key(&s_other), stroke: s_other },
        Rec::Add { t: 250, page: 1, key: stroke_key(&s2), stroke: s2 },
        Rec::Add { t: 400, page: 1, key: stroke_key(&s3), stroke: s3 },
    ]);

    // Window (0, 250] covers s1 and s2; their indices in page_at(1, 250) are 1 and 2 (after base s0).
    let step = steps_between(&r, 1, 0, 250);
    assert_eq!(step, Step { page: 1, added: vec![1, 2], removed: false });
    let p250 = page_at(&r, 1, 250, 1000, 1400, PAPER_BLANK);
    assert_eq!(p250.strokes[step.added[0]].seed, 2);
    assert_eq!(p250.strokes[step.added[1]].seed, 3);

    // Next window (250, 400] adds only s3 at index 3.
    let step2 = steps_between(&r, 1, 250, 400);
    assert_eq!(step2, Step { page: 1, added: vec![3], removed: false });

    // Empty / reversed / unknown-page windows report no changes.
    assert_eq!(steps_between(&r, 1, 100, 100), Step { page: 1, added: vec![], removed: false });
    assert_eq!(steps_between(&r, 1, 250, 100), Step { page: 1, added: vec![], removed: false });
    assert_eq!(steps_between(&r, 99, 0, 400), Step { page: 99, added: vec![], removed: false });
}

#[test]
fn steps_between_flags_removal() {
    let s0 = make_stroke(TOOL_INK_PEN, 1, &[(10.0, 10.0)]);
    let s1 = make_stroke(TOOL_INK_PEN, 2, &[(20.0, 20.0)]);
    let s2 = make_stroke(TOOL_INK_PEN, 3, &[(30.0, 30.0)]);
    let s3 = make_stroke(TOOL_INK_PEN, 4, &[(40.0, 40.0)]);
    let s4 = make_stroke(TOOL_INK_PEN, 5, &[(50.0, 50.0)]);
    let s_p2 = make_stroke(TOOL_INK_PEN, 6, &[(60.0, 60.0)]);
    let (k0, k1, k2, k3, k4, kp2) = (
        stroke_key(&s0),
        stroke_key(&s1),
        stroke_key(&s2),
        stroke_key(&s3),
        stroke_key(&s4),
        stroke_key(&s_p2),
    );

    let r = replay_load(vec![
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 0, page: 1, key: k0, stroke: s0 },
        Rec::Add { t: 100, page: 1, key: k1, stroke: s1 },
        Rec::Add { t: 200, page: 1, key: k2, stroke: s2 },
        Rec::Remove { t: 300, page: 1, key: k1 },
        Rec::Add { t: 350, page: 1, key: k3, stroke: s3 },
        // Added and removed inside (350, 500]: removed=true, not in added at to_t=500.
        Rec::Add { t: 400, page: 1, key: k4, stroke: s4 },
        Rec::Remove { t: 450, page: 1, key: k4 },
        // Removal on page 2 must not affect page 1.
        Rec::Add { t: 520, page: 2, key: kp2, stroke: s_p2 },
        Rec::Remove { t: 600, page: 2, key: kp2 },
    ]);

    let step1 = steps_between(&r, 1, 200, 350);
    assert!(step1.removed);
    assert_eq!(step1.page, 1);
    // At t = 350, page 1 has [s0, s2, s3], so s3 is at index 2.
    assert_eq!(step1.added, vec![2]);
    let p350 = page_at(&r, 1, 350, 1000, 1400, PAPER_BLANK);
    assert_eq!(p350.strokes[step1.added[0]].seed, 4);

    let step2 = steps_between(&r, 1, 350, 500);
    assert_eq!(step2, Step { page: 1, added: vec![], removed: true });

    let step3 = steps_between(&r, 1, 500, 700);
    assert_eq!(step3, Step { page: 1, added: vec![], removed: false });
}

#[test]
fn ink_time_at_finds_nearest_within_radius() {
    let sa = make_stroke(TOOL_INK_PEN, 1, &[(100.0, 100.0), (140.0, 100.0)]);
    let sb = make_stroke(TOOL_INK_PEN, 2, &[(200.0, 200.0), (220.0, 200.0)]);
    let sc = make_stroke(TOOL_INK_PEN, 3, &[(100.0, 100.0)]);
    let sd = make_stroke(TOOL_INK_PEN, 4, &[(300.0, 300.0)]);
    let se = make_stroke(TOOL_INK_PEN, 5, &[(310.0, 300.0)]);
    let kd = stroke_key(&sd);

    let r = replay_load(vec![
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 100, page: 1, key: stroke_key(&sa), stroke: sa },
        Rec::Add { t: 250, page: 1, key: stroke_key(&sb), stroke: sb },
        Rec::Add { t: 400, page: 1, key: stroke_key(&sc), stroke: sc },
        Rec::Add { t: 500, page: 1, key: kd, stroke: sd },
        Rec::Add { t: 550, page: 1, key: stroke_key(&se), stroke: se },
        Rec::Remove { t: 600, page: 1, key: kd },
        Rec::Stop { t: 700 },
    ]);

    // Distance 5.0 from (200, 200) is within exact radius 5.0 -> stroke B (t=250).
    assert_eq!(ink_time_at(&r, 1, 203.0, 204.0, 5.0), Some(250));

    // Exact distance tie between A (t=100) and C (t=400) -> later-added stroke C wins.
    assert_eq!(ink_time_at(&r, 1, 100.0, 100.0, 10.0), Some(400));

    // Near A's second point (140, 100): A is nearest.
    assert_eq!(ink_time_at(&r, 1, 143.0, 104.0, 10.0), Some(100));

    // Points-only distance (no segment projection): midpoint (120, 100) is 20px from A's endpoints.
    assert_eq!(ink_time_at(&r, 1, 120.0, 100.0, 10.0), None);

    // Erased stroke D at (300, 300) is ignored; nearest surviving stroke within 20px is E (t=550).
    assert_eq!(ink_time_at(&r, 1, 300.0, 300.0, 20.0), Some(550));
}

#[test]
fn ink_time_at_none_when_far() {
    let sa = make_stroke(TOOL_INK_PEN, 1, &[(100.0, 100.0)]);
    let sb = make_stroke(TOOL_INK_PEN, 2, &[(50.0, 50.0)]);
    let kb = stroke_key(&sb);

    let r = replay_load(vec![
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 100, page: 1, key: stroke_key(&sa), stroke: sa },
        Rec::Add { t: 120, page: 2, key: kb, stroke: sb },
        Rec::Remove { t: 200, page: 2, key: kb },
    ]);

    // Far away on page 1.
    assert_eq!(ink_time_at(&r, 1, 200.0, 200.0, 20.0), None);
    // Just outside radius (distance 10.1 > 10.0).
    assert_eq!(ink_time_at(&r, 1, 100.0, 110.1, 10.0), None);
    // Page where all strokes were erased before replay_end_t.
    assert_eq!(ink_time_at(&r, 2, 50.0, 50.0, 50.0), None);
    // Unknown page.
    assert_eq!(ink_time_at(&r, 99, 100.0, 100.0, 50.0), None);
    // Negative radius.
    assert_eq!(ink_time_at(&r, 1, 100.0, 100.0, -1.0), None);
    // Empty replay.
    let empty = replay_load(Vec::new());
    assert_eq!(ink_time_at(&empty, 1, 100.0, 100.0, 50.0), None);
}

#[test]
fn stroke_at_borrows_live_stroke_by_index() {
    let s0 = make_stroke(TOOL_INK_PEN, 11, &[(10.0, 10.0), (20.0, 10.0)]);
    let s1 = make_stroke(TOOL_INK_PEN, 22, &[(30.0, 30.0), (40.0, 30.0)]);
    let s2 = make_stroke(TOOL_INK_PEN, 33, &[(50.0, 50.0), (60.0, 50.0)]);
    let s3 = make_stroke(TOOL_INK_PEN, 44, &[(70.0, 70.0), (80.0, 70.0)]);
    let k1 = stroke_key(&s1);

    let r = replay_load(vec![
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 100, page: 1, key: stroke_key(&s0), stroke: s0 },
        Rec::Add { t: 200, page: 1, key: k1, stroke: s1 },
        Rec::Add { t: 300, page: 1, key: stroke_key(&s2), stroke: s2 },
        Rec::Remove { t: 400, page: 1, key: k1 },
        Rec::Add { t: 500, page: 1, key: stroke_key(&s3), stroke: s3 },
    ]);

    // Before first stroke.
    assert!(stroke_at(&r, 1, 50, 0).is_none());
    // Unknown page.
    assert!(stroke_at(&r, 99, 500, 0).is_none());

    // At t = 300, live strokes are [s0, s1, s2].
    let p300 = page_at(&r, 1, 300, 1000, 1400, PAPER_BLANK);
    for (idx, expected) in p300.strokes.iter().enumerate() {
        let got = stroke_at(&r, 1, 300, idx).expect("expected live stroke");
        assert_eq!(got.seed, expected.seed);
        assert_eq!(got.pts.len(), expected.pts.len());
    }
    assert!(stroke_at(&r, 1, 300, 3).is_none());

    // After s1 removed at t = 400 and s3 added at t = 500, live strokes are [s0, s2, s3].
    let step = steps_between(&r, 1, 300, 500);
    assert!(step.removed);
    assert_eq!(step.added, vec![2]);
    let p500 = page_at(&r, 1, 500, 1000, 1400, PAPER_BLANK);
    assert_eq!(p500.strokes.len(), 3);
    for (idx, expected) in p500.strokes.iter().enumerate() {
        let got = stroke_at(&r, 1, 500, idx).expect("expected live stroke at 500");
        assert_eq!(got.seed, expected.seed);
    }
    assert_eq!(stroke_at(&r, 1, 500, step.added[0]).unwrap().seed, 44);
    assert!(stroke_at(&r, 1, 500, 3).is_none());
}

#[test]
fn ink_time_at_skips_pre_session_base_snapshot_ink() {
    let b1 = make_stroke(TOOL_INK_PEN, 101, &[(100.0, 100.0), (110.0, 100.0)]);
    let b2 = make_stroke(TOOL_INK_PEN, 102, &[(150.0, 100.0), (160.0, 100.0)]);
    let b2_moved = make_stroke(TOOL_INK_PEN, 102, &[(150.0, 200.0), (160.0, 200.0)]);
    let s1 = make_stroke(TOOL_INK_PEN, 103, &[(300.0, 300.0), (310.0, 300.0)]);
    let b3 = make_stroke(TOOL_INK_PEN, 201, &[(200.0, 200.0), (210.0, 200.0)]);
    let s2 = make_stroke(TOOL_INK_PEN, 202, &[(400.0, 400.0), (410.0, 400.0)]);
    let kb2 = stroke_key(&b2);

    let r = replay_load(vec![
        Rec::Anchor { t: 0, boot_ms: 1000, real_ms: 2000 },
        Rec::View { t: 0, page: 1 },
        Rec::Add { t: 0, page: 1, key: stroke_key(&b1), stroke: b1 },
        Rec::Add { t: 0, page: 1, key: kb2, stroke: b2 },
        Rec::Add { t: 1500, page: 1, key: stroke_key(&s1), stroke: s1 },
        Rec::Remove { t: 2000, page: 1, key: kb2 },
        Rec::Add { t: 2000, page: 1, key: stroke_key(&b2_moved), stroke: b2_moved },
        Rec::View { t: 5000, page: 2 },
        Rec::Add { t: 5000, page: 2, key: stroke_key(&b3), stroke: b3 },
        Rec::Add { t: 6200, page: 2, key: stroke_key(&s2), stroke: s2 },
        Rec::Stop { t: 7000 },
    ]);

    // Base snapshot strokes still render in replay.
    assert_eq!(page_at(&r, 1, 0, 1000, 1400, PAPER_BLANK).strokes.len(), 2);
    assert_eq!(page_at(&r, 2, 5000, 1000, 1400, PAPER_BLANK).strokes.len(), 1);

    // Tapping pre-session base ink on page 1 (t=0) or page 2 (first visit t=5000) does NOT seek.
    assert_eq!(ink_time_at(&r, 1, 100.0, 100.0, 20.0), None);
    assert_eq!(ink_time_at(&r, 2, 200.0, 200.0, 20.0), None);

    // Tapping ink drawn or moved during the session still seeks to its timestamp.
    assert_eq!(ink_time_at(&r, 1, 300.0, 300.0, 20.0), Some(1500));
    assert_eq!(ink_time_at(&r, 1, 150.0, 200.0, 20.0), Some(2000));
    assert_eq!(ink_time_at(&r, 2, 400.0, 400.0, 20.0), Some(6200));
}

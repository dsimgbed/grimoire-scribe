// test_edgegest: edge-gestures.ini and the map over it (edgegest.rs; docs/FORMAT.md): the grammar it
// shares with gestures.ini, what is carried for a later version, and the file's load, save and reset.
mod testlib;
use grimoire::prelude::*;
use testlib::*;

fn fresh() -> EdgeMap {
    let mut m = EdgeMap::default();
    m.writable = true;
    m
}
fn parsed(text: &str) -> (EdgeMap, i32) {
    let mut m = fresh();
    let n = edgemap_parse(&mut m, text.as_bytes());
    (m, n)
}
fn formatted(m: &EdgeMap) -> String {
    let mut out = Vec::new();
    edgemap_format(m, &mut out);
    String::from_utf8(out).unwrap()
}
fn scratch(name: &str) -> String {
    let dir = format!("{}/edgegest-{name}-{}", tl_tmp(), std::process::id());
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse_assigns_by_action_name() {
    let (m, refused) = parsed("tap-top-right = next-page\nHOLD-Bottom-Right = snip\n");
    check!(refused == 0);
    check!(edgemap_action(&m, EdgeSlot::TapTR) == SHORTCUT_NEXT_PAGE);
    check!(edgemap_action(&m, EdgeSlot::HoldBR) == SHORTCUT_SNIP);
    for s in EDGE_SLOTS {
        if s != EdgeSlot::TapTR && s != EdgeSlot::HoldBR {
            check!(edgemap_action(&m, s) == 0);
        }
    }
    check!(edgemap_any(&m));
}

fn empty_and_nothing_unassign() {
    let (m, refused) = parsed("left-up = next-page\nleft-up =\nright-down = nothing\n");
    check!(refused == 0);
    check!(edgemap_action(&m, EdgeSlot::LeftUp) == 0 && edgemap_action(&m, EdgeSlot::RightDown) == 0);
    check!(!edgemap_any(&m));
}

fn comments_and_garbage_refused() {
    let (m, refused) = parsed("# c\n; c\nno equals sign\nleft-up = next-page\n");
    check!(refused == 1);
    check!(edgemap_action(&m, EdgeSlot::LeftUp) == SHORTCUT_NEXT_PAGE);
}

fn slot_keys_and_order() {
    check!(EDGE_SLOTS.len() == 16);
    for (i, s) in EDGE_SLOTS.into_iter().enumerate() {
        check!(edge_slot_index(s) == i);
        check!(edge_slot_key(s).chars().all(|c| c.is_ascii_lowercase() || c == '-'));
    }
    check!(edge_slot_key(EdgeSlot::TapTL) == "tap-top-left");
    check!(edge_slot_key(EdgeSlot::HoldBR) == "hold-bottom-right");
    check!(edge_slot_key(EdgeSlot::TopRight) == "top-right");
    check!(edge_slot_key(EdgeSlot::RightDown) == "right-down");
}

fn unknown_kept_on_write() {
    let (m, refused) = parsed("left-up = next-page\nfuture-key = x\nright-up = some-future-action\n");
    check!(refused == 0);
    check!(edgemap_action(&m, EdgeSlot::RightUp) == 0);
    let text = formatted(&m);
    check!(text.contains("future-key = x\n"));
    check!(text.contains("right-up = some-future-action\n"));
    check!(text.contains("left-up = next-page\n"));
    check!(text.contains("version = 1\n"));
    // and the carried lines survive a second round
    let (again, refused) = parsed(&text);
    check!(refused == 0 && formatted(&again) == text);
}

fn set_replaces_carried_line() {
    let (mut m, _) = parsed("right-up = some-future-action\n");
    edgemap_set(&mut m, EdgeSlot::RightUp, SHORTCUT_NEXT_PAGE);
    let text = formatted(&m);
    check!(!text.contains("some-future-action"));
    let (back, _) = parsed(&text);
    check!(edgemap_action(&back, EdgeSlot::RightUp) == SHORTCUT_NEXT_PAGE);
}

fn format_round_trip() {
    let mut m = fresh();
    edgemap_set(&mut m, EdgeSlot::TapBL, SHORTCUT_NEXT_PAGE);
    edgemap_set(&mut m, EdgeSlot::HoldTL, SHORTCUT_SNIP);
    edgemap_set(&mut m, EdgeSlot::BottomLeft, SHORTCUT_PREV_PAGE);
    let text = formatted(&m);
    check!(text.starts_with('#') && text.contains("\nversion = 1\n"));
    let (back, refused) = parsed(&text);
    check!(refused == 0 && back.act == m.act);
    // assigned slots are written in EDGE_SLOTS order
    let at = |k: &str| text.find(k).unwrap();
    check!(at("\ntap-bottom-left") < at("\nhold-top-left") && at("\nhold-top-left") < at("\nbottom-left"));
}

fn load_missing_is_empty_and_writable() {
    let dir = scratch("missing");
    let mut m = EdgeMap::default();
    check!(edgemap_load(&mut m, &format!("{dir}/{EDGE_FILE}")) == 0);
    check!(m.writable && !edgemap_any(&m));
    let _ = std::fs::remove_dir_all(&dir);
}

fn load_over_cap_is_unreadable() {
    let dir = scratch("cap");
    let path = format!("{dir}/{EDGE_FILE}");
    std::fs::write(&path, vec![b'#'; EDGE_CAP as usize + 1]).unwrap();
    let mut m = EdgeMap::default();
    check!(edgemap_load(&mut m, &path) == -1);
    check!(!m.writable && !edgemap_any(&m));
    check!(edgemap_save(&m, &path) == -1);
    check!(std::fs::metadata(&path).unwrap().len() == EDGE_CAP + 1); // untouched
    let _ = std::fs::remove_dir_all(&dir);
}

fn load_folder_is_unreadable() {
    let dir = scratch("folder");
    let mut m = EdgeMap::default();
    check!(edgemap_load(&mut m, &dir) == -1 && !m.writable);
    let _ = std::fs::remove_dir_all(&dir);
}

fn save_and_load_round_trip() {
    let dir = scratch("save");
    let path = format!("{dir}/{EDGE_FILE}");
    let mut m = EdgeMap::default();
    check!(edgemap_load(&mut m, &path) == 0);
    edgemap_set(&mut m, EdgeSlot::TopLeft, SHORTCUT_SNIP);
    check!(edgemap_save(&m, &path) >= 0);
    let mut back = EdgeMap::default();
    check!(edgemap_load(&mut back, &path) == 0);
    check!(back.act == m.act && back.writable);
    // nothing assigned and nothing carried removes the file
    edgemap_set(&mut back, EdgeSlot::TopLeft, 0);
    check!(edgemap_save(&back, &path) >= 0);
    check!(!std::path::Path::new(&path).exists());
    check!(edgemap_save(&back, &path) >= 0); // already gone is fine
    let _ = std::fs::remove_dir_all(&dir);
}

fn reset_recovers() {
    let dir = scratch("reset");
    let path = format!("{dir}/{EDGE_FILE}");
    std::fs::write(&path, vec![b'#'; EDGE_CAP as usize + 1]).unwrap();
    let mut m = EdgeMap::default();
    check!(edgemap_load(&mut m, &path) == -1 && !m.writable);
    check!(edgemap_reset(&mut m, &path) == 0);
    check!(m.writable && !edgemap_any(&m));
    check!(!std::path::Path::new(&path).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the recognizer

const G: EdgeGeom = EdgeGeom { w: 1860, h: 2480, dpi: 300.0, top: 78 };

/// Every slot bound, each to a different action.
fn full_map() -> EdgeMap {
    let mut m = fresh();
    for (i, s) in EDGE_SLOTS.into_iter().enumerate() {
        edgemap_set(&mut m, s, SHORTCUT_UNDO + i as i32);
    }
    m
}
fn only(slots: &[EdgeSlot]) -> EdgeMap {
    let mut m = fresh();
    for &s in slots {
        edgemap_set(&mut m, s, SHORTCUT_UNDO);
    }
    m
}
fn fired(v: EdgeVerdict) -> Option<EdgeSlot> {
    match v {
        EdgeVerdict::Fire(h) => Some(h.slot),
        _ => None,
    }
}
/// Down, up: the verdict of the lift.
fn lift(m: &EdgeMap, g: &EdgeGeom, from: (f32, f32), to: (f32, f32), ms: u32) -> EdgeVerdict {
    let mut t = EdgeTracker::default();
    let v = edge_begin(&mut t, m, g, from.0, from.1, 1000);
    if v == EdgeVerdict::Idle {
        return v;
    }
    edge_up(&mut t, to.0, to.1, 1000 + ms)
}
fn swipe(m: &EdgeMap, from: (f32, f32), to: (f32, f32)) -> Option<EdgeSlot> {
    fired(lift(m, &G, from, to, 300))
}

fn corner_taps() {
    let m = full_map();
    for (p, want) in [
        ((30.0, 108.0), EdgeSlot::TapTL),
        ((1830.0, 108.0), EdgeSlot::TapTR),
        ((30.0, 2450.0), EdgeSlot::TapBL),
        ((1830.0, 2450.0), EdgeSlot::TapBR),
    ] {
        let mut t = EdgeTracker::default();
        check!(edge_begin(&mut t, &m, &G, p.0, p.1, 5000) == EdgeVerdict::Follow);
        check!(edge_following(&t));
        let v = edge_up(&mut t, p.0, p.1, 5100);
        check!(v == EdgeVerdict::Fire(EdgeHit { slot: want, x: p.0, y: p.1 }));
        check!(!edge_following(&t));
    }
}

fn top_corner_starts_below_strip() {
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &full_map(), &G, 30.0, 40.0, 0) == EdgeVerdict::Idle);
    check!(!edge_following(&t));
    // the page path never starts a top-edge swipe, even from a top corner square
    let m = only(&[EdgeSlot::TopRight]);
    check!(edge_begin(&mut t, &m, &G, 30.0, 108.0, 0) == EdgeVerdict::Idle);
    check!(edge_begin(&mut t, &m, &G, 900.0, 100.0, 0) == EdgeVerdict::Idle);
}

fn slow_tap_is_not_tap() {
    let mut m = full_map();
    edgemap_set(&mut m, EdgeSlot::HoldBL, 0);
    check!(lift(&m, &G, (30.0, 2450.0), (30.0, 2450.0), 400) == EdgeVerdict::Idle);
    check!(fired(lift(&m, &G, (30.0, 2450.0), (30.0, 2450.0), 350)) == Some(EdgeSlot::TapBL));
    // 3 mm (35 px) or more is a move, not a tap
    check!(lift(&m, &G, (30.0, 2450.0), (30.0, 2410.0), 100) == EdgeVerdict::Idle);
}

fn corner_hold_fires_once() {
    let m = full_map();
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &m, &G, 30.0, 2450.0, 2000) == EdgeVerdict::Follow);
    check!(edge_tick(&mut t, 2449) == EdgeVerdict::Follow);
    check!(edge_tick(&mut t, 2450) == EdgeVerdict::Fire(EdgeHit { slot: EdgeSlot::HoldBL, x: 30.0, y: 2450.0 }));
    // the rest of the contact is swallowed: no second hold, no move, no tap or swipe at the lift
    check!(edge_following(&t));
    check!(edge_tick(&mut t, 2500) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 400.0, 2450.0, 2600) == EdgeVerdict::Follow);
    check!(edge_up(&mut t, 900.0, 2450.0, 2900) == EdgeVerdict::Idle);
    check!(!edge_following(&t));
    // a quick lift after the hold is no tap either
    check!(edge_begin(&mut t, &m, &G, 30.0, 2450.0, 0) == EdgeVerdict::Follow);
    check!(fired(edge_tick(&mut t, 450)) == Some(EdgeSlot::HoldBL));
    check!(edge_up(&mut t, 30.0, 2450.0, 460) == EdgeVerdict::Idle);
}

fn moving_hold_does_not_fire() {
    let m = only(&[EdgeSlot::HoldBL]);
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &m, &G, 30.0, 2450.0, 0) == EdgeVerdict::Follow);
    // 5 mm is 59 px; a hold only has a corner, so nothing is left to become
    check!(edge_move(&mut t, 30.0, 2391.0, 200) == EdgeVerdict::Idle);
    check!(!edge_following(&t));
    check!(fired(edge_tick(&mut t, 500)).is_none());
    // a swipe still possible from the same corner keeps following, but the hold is gone
    let m = full_map();
    check!(edge_begin(&mut t, &m, &G, 30.0, 2450.0, 0) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 30.0, 2391.0, 200) == EdgeVerdict::Follow);
    check!(fired(edge_tick(&mut t, 500)).is_none());
}

fn edge_swipes() {
    let m = full_map();
    check!(swipe(&m, (40.0, 1200.0), (40.0, 800.0)) == Some(EdgeSlot::LeftUp));
    check!(swipe(&m, (40.0, 800.0), (40.0, 1200.0)) == Some(EdgeSlot::LeftDown));
    check!(swipe(&m, (1820.0, 1200.0), (1820.0, 800.0)) == Some(EdgeSlot::RightUp));
    check!(swipe(&m, (1820.0, 800.0), (1820.0, 1200.0)) == Some(EdgeSlot::RightDown));
    check!(swipe(&m, (600.0, 2450.0), (1100.0, 2450.0)) == Some(EdgeSlot::BottomRight));
    check!(swipe(&m, (1100.0, 2450.0), (600.0, 2450.0)) == Some(EdgeSlot::BottomLeft));
}

fn swipe_from_corner_square() {
    let m = full_map();
    check!(swipe(&m, (30.0, 2450.0), (500.0, 2450.0)) == Some(EdgeSlot::BottomRight));
    check!(swipe(&m, (30.0, 2450.0), (30.0, 2000.0)) == Some(EdgeSlot::LeftUp));
    check!(swipe(&m, (1830.0, 2450.0), (1300.0, 2450.0)) == Some(EdgeSlot::BottomLeft));
    check!(swipe(&m, (1830.0, 2450.0), (1830.0, 2000.0)) == Some(EdgeSlot::RightUp));
    // a top corner square starts the side swipes, never a top-edge one
    check!(swipe(&m, (30.0, 108.0), (30.0, 600.0)) == Some(EdgeSlot::LeftDown));
    check!(swipe(&m, (30.0, 108.0), (600.0, 108.0)).is_none());
    // within the square but past the strip (10 mm = 118 px in): still a corner square's swipe
    check!(swipe(&m, (118.0, 2450.0), (118.0, 2000.0)) == Some(EdgeSlot::LeftUp));
}

fn top_swipes_on_strip() {
    let m = full_map();
    let top = |from: (f32, f32), to: (f32, f32)| {
        let mut t = EdgeTracker::default();
        if edge_begin_top(&mut t, &m, &G, from.0, from.1, 0) != EdgeVerdict::Follow {
            return EdgeVerdict::Idle;
        }
        edge_up(&mut t, to.0, to.1, 300)
    };
    check!(fired(top((300.0, 40.0), (900.0, 50.0))) == Some(EdgeSlot::TopRight));
    check!(fired(top((900.0, 50.0), (300.0, 40.0))) == Some(EdgeSlot::TopLeft));
    // down the strip's own height and 160 px past it: within the drift of the strip's bottom
    check!(fired(top((300.0, 40.0), (900.0, 200.0))) == Some(EdgeSlot::TopRight));
    let mut t = EdgeTracker::default();
    check!(edge_begin_top(&mut t, &m, &G, 300.0, 40.0, 0) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 600.0, 200.0, 100) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 700.0, 240.0, 150) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 800.0, 300.0, 200) == EdgeVerdict::Idle);
    // a page-path contact never gets this; the strip hook never gets a page contact
    check!(edge_begin_top(&mut t, &m, &G, 300.0, 100.0, 0) == EdgeVerdict::Idle);
    // short and unassigned
    check!(top((300.0, 40.0), (500.0, 40.0)) == EdgeVerdict::Idle);
    let m1 = only(&[EdgeSlot::TopLeft]);
    check!(edge_begin_top(&mut t, &m1, &G, 300.0, 40.0, 0) == EdgeVerdict::Follow);
    check!(edge_up(&mut t, 900.0, 40.0, 300) == EdgeVerdict::Idle);
    check!(edge_begin_top(&mut t, &only(&[EdgeSlot::LeftUp]), &G, 300.0, 40.0, 0) == EdgeVerdict::Idle);
}

fn short_swipe_not_ours() {
    let m = full_map();
    // 20 mm is 236 px; 25 mm is 295 px
    check!(swipe(&m, (40.0, 1200.0), (40.0, 964.0)).is_none());
    check!(swipe(&m, (40.0, 1200.0), (40.0, 900.0)) == Some(EdgeSlot::LeftUp));
}

fn leaving_the_band_drops() {
    let m = only(&[EdgeSlot::LeftUp, EdgeSlot::LeftDown]);
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &m, &G, 40.0, 1200.0, 0) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 150.0, 1100.0, 50) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 250.0, 1000.0, 100) == EdgeVerdict::Idle);
    check!(!edge_following(&t));
    // it stays dropped even if it comes back
    check!(edge_up(&mut t, 40.0, 700.0, 200) == EdgeVerdict::Idle);
    // coming back before the lift does not help once the band was left
    check!(edge_begin(&mut t, &m, &G, 40.0, 1200.0, 0) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 250.0, 1100.0, 50) == EdgeVerdict::Idle);
    check!(edge_move(&mut t, 40.0, 700.0, 100) == EdgeVerdict::Idle);
    check!(edge_up(&mut t, 40.0, 700.0, 150) == EdgeVerdict::Idle);
}

fn page_turn_from_right_edge_not_ours() {
    let m = full_map();
    check!(swipe(&m, (1820.0, 1200.0), (1200.0, 1200.0)).is_none());
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &m, &G, 1820.0, 1200.0, 0) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 1500.0, 1200.0, 100) == EdgeVerdict::Idle);
    // and the same across the left edge, and across the bottom
    check!(swipe(&m, (40.0, 1200.0), (700.0, 1200.0)).is_none());
    check!(swipe(&m, (900.0, 2450.0), (900.0, 1500.0)).is_none());
}

fn crooked_swipe_not_ours() {
    let m = full_map();
    check!(swipe(&m, (40.0, 1200.0), (200.0, 900.0)).is_none());
    check!(swipe(&m, (0.0, 1200.0), (160.0, 900.0)).is_none());
    // exactly twice is straight enough
    check!(swipe(&m, (0.0, 1200.0), (150.0, 900.0)) == Some(EdgeSlot::LeftUp));
}

fn unassigned_slot_ignored() {
    let m = only(&[EdgeSlot::LeftUp]);
    check!(swipe(&m, (40.0, 800.0), (40.0, 1200.0)).is_none());
    check!(swipe(&m, (40.0, 1200.0), (40.0, 800.0)) == Some(EdgeSlot::LeftUp));
    // nothing assigned for the right edge or the bottom corner: not followed at all
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &m, &G, 1830.0, 108.0, 0) == EdgeVerdict::Idle);
    check!(edge_begin(&mut t, &m, &G, 1830.0, 2450.0, 0) == EdgeVerdict::Idle);
    check!(edge_begin(&mut t, &m, &G, 900.0, 2450.0, 0) == EdgeVerdict::Idle);
    check!(edge_begin(&mut t, &m, &G, 900.0, 1200.0, 0) == EdgeVerdict::Idle);
    // the top-left square is on the left strip, which has a slot, but a tap there is not assigned
    check!(edge_begin(&mut t, &m, &G, 30.0, 108.0, 0) == EdgeVerdict::Follow);
    check!(edge_up(&mut t, 30.0, 108.0, 50) == EdgeVerdict::Idle);
    // an empty map follows nothing
    check!(edge_begin(&mut t, &fresh(), &G, 30.0, 108.0, 0) == EdgeVerdict::Idle);
    // a hold or tap alone is not a swipe's slot
    let m = only(&[EdgeSlot::TapTL]);
    check!(edge_begin(&mut t, &m, &G, 30.0, 108.0, 0) == EdgeVerdict::Follow);
    check!(edge_move(&mut t, 30.0, 700.0, 100) == EdgeVerdict::Idle);
}

fn landscape_geometry() {
    let g = EdgeGeom { w: 2480, h: 1860, dpi: 300.0, top: 78 };
    let m = full_map();
    check!(fired(lift(&m, &g, (2450.0, 1830.0), (2450.0, 1830.0), 100)) == Some(EdgeSlot::TapBR));
    check!(fired(lift(&m, &g, (1000.0, 1830.0), (1500.0, 1830.0), 300)) == Some(EdgeSlot::BottomRight));
    check!(fired(lift(&m, &g, (2450.0, 1000.0), (2450.0, 600.0), 300)) == Some(EdgeSlot::RightUp));
}

fn time_wraps() {
    let m = full_map();
    let t0 = u32::MAX - 100;
    let mut t = EdgeTracker::default();
    check!(edge_begin(&mut t, &m, &G, 30.0, 2450.0, t0) == EdgeVerdict::Follow);
    check!(edge_tick(&mut t, t0.wrapping_add(449)) == EdgeVerdict::Follow);
    check!(fired(edge_tick(&mut t, t0.wrapping_add(450))) == Some(EdgeSlot::HoldBL));
    // a tap across the wrap
    check!(edge_begin(&mut t, &m, &G, 30.0, 2450.0, t0) == EdgeVerdict::Follow);
    check!(fired(edge_up(&mut t, 30.0, 2450.0, t0.wrapping_add(200))) == Some(EdgeSlot::TapBL));
}

fn action_registered() {
    check!(action_by_name("edge-gestures") == 204);
    check!(action_places(204) == PL_ALL);
    check!(action_sources(204) & SRC_TOUCH != 0);
    check!(action_label(204) == "Corner & edge gestures");
}

#[test]
fn test_edgegest() {
    run!(action_registered);
    run!(parse_assigns_by_action_name);
    run!(empty_and_nothing_unassign);
    run!(comments_and_garbage_refused);
    run!(slot_keys_and_order);
    run!(unknown_kept_on_write);
    run!(set_replaces_carried_line);
    run!(format_round_trip);
    run!(load_missing_is_empty_and_writable);
    run!(load_over_cap_is_unreadable);
    run!(load_folder_is_unreadable);
    run!(save_and_load_round_trip);
    run!(reset_recovers);
    run!(corner_taps);
    run!(top_corner_starts_below_strip);
    run!(slow_tap_is_not_tap);
    run!(corner_hold_fires_once);
    run!(moving_hold_does_not_fire);
    run!(edge_swipes);
    run!(swipe_from_corner_square);
    run!(top_swipes_on_strip);
    run!(short_swipe_not_ours);
    run!(leaving_the_band_drops);
    run!(page_turn_from_right_edge_not_ours);
    run!(crooked_swipe_not_ours);
    run!(unassigned_slot_ignored);
    run!(landscape_geometry);
    run!(time_wraps);
    done();
}

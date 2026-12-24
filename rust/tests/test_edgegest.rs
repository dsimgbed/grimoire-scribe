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

#[test]
fn test_edgegest() {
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
    done();
}

//! Unit tests for the Back/Forward reading history model (`navhistory`).

use grimoire::navhistory::{
    nav_history_load, nav_history_path, nav_history_save, Dir, NavHistory, Place, NAV_CAP,
};
use grimoire::store::store_init;

fn p(nb: &str, pid: u32) -> Place {
    Place {
        nb: nb.to_string(),
        pid,
        zoom: 0.0,
        ox: 0.0,
        oy: 0.0,
        view_w: 0,
        view_h: 0,
    }
}

fn all(_: &Place) -> bool {
    true
}

#[test]
fn jump_appends_and_moves_cursor() {
    let mut h = NavHistory::default();
    assert_eq!(h.len(), 0);
    assert_eq!(h.cursor(), 0);
    assert_eq!(h.current(), None);

    h.jump(p("A", 1));
    h.jump(p("B", 1));
    h.jump(p("C", 1));

    assert_eq!(h.len(), 3);
    assert_eq!(h.cursor(), 2);
    assert_eq!(h.current(), Some(&p("C", 1)));
    assert_eq!(h.place(0), Some(&p("A", 1)));
    assert_eq!(h.place(1), Some(&p("B", 1)));
    assert_eq!(h.place(2), Some(&p("C", 1)));
    assert_eq!(h.place(3), None);
}

#[test]
fn back_then_forward() {
    let mut h = NavHistory::default();
    let (a1, b1, c1) = (p("A", 1), p("B", 1), p("C", 1));
    h.jump(a1.clone());
    h.jump(b1.clone());
    h.jump(c1.clone());

    assert_eq!(h.target(Dir::Back, &c1, &all), Some(1));
    h.move_to(1);
    assert_eq!(h.cursor(), 1);
    assert_eq!(h.current(), Some(&b1));

    assert_eq!(h.target(Dir::Back, &b1, &all), Some(0));
    h.move_to(0);
    assert_eq!(h.cursor(), 0);
    assert_eq!(h.current(), Some(&a1));
    assert_eq!(h.target(Dir::Back, &a1, &all), None);

    assert_eq!(h.target(Dir::Forward, &a1, &all), Some(1));
    h.move_to(1);
    assert_eq!(h.target(Dir::Forward, &b1, &all), Some(2));
    h.move_to(2);
    assert_eq!(h.target(Dir::Forward, &c1, &all), None);
}

#[test]
fn browser_rule_drops_forward() {
    let mut h = NavHistory::default();
    h.jump(p("A", 1));
    h.jump(p("B", 1));
    h.jump(p("C", 1));
    h.move_to(1);
    h.jump(p("D", 1));

    assert_eq!(h.len(), 3);
    assert_eq!(h.cursor(), 2);
    assert_eq!(h.place(0), Some(&p("A", 1)));
    assert_eq!(h.place(1), Some(&p("B", 1)));
    assert_eq!(h.place(2), Some(&p("D", 1)));
}

#[test]
fn footnote_example() {
    let mut h = NavHistory::default();
    let (a1, b1, b9, c1) = (p("A", 1), p("B", 1), p("B", 9), p("C", 1));
    h.jump(a1.clone());
    h.jump(b1.clone());
    h.jump(b9.clone());
    h.jump(c1.clone());

    let i1 = h.target(Dir::Back, &c1, &all).unwrap();
    assert_eq!(h.place(i1), Some(&b9));
    h.move_to(i1);

    let i2 = h.target(Dir::Back, &b9, &all).unwrap();
    assert_eq!(h.place(i2), Some(&b1));
    h.move_to(i2);

    let i3 = h.target(Dir::Back, &b1, &all).unwrap();
    assert_eq!(h.place(i3), Some(&a1));
    h.move_to(i3);

    assert_eq!(h.target(Dir::Back, &a1, &all), None);
}

#[test]
fn note_here_overwrites_same_notebook() {
    let mut h = NavHistory::default();
    h.jump(p("B", 1));
    h.note_here(p("B", 5));

    assert_eq!(h.len(), 1);
    assert_eq!(h.cursor(), 0);
    assert_eq!(h.current().map(|x| x.pid), Some(5));
}

#[test]
fn note_here_other_notebook_is_a_jump() {
    let mut h = NavHistory::default();
    h.jump(p("B", 1));
    h.note_here(p("C", 1));

    assert_eq!(h.len(), 2);
    assert_eq!(h.cursor(), 1);
    assert_eq!(h.place(0), Some(&p("B", 1)));
    assert_eq!(h.place(1), Some(&p("C", 1)));
}

#[test]
fn same_spot_jump_adds_nothing() {
    let mut h = NavHistory::default();
    h.jump(p("B", 1));
    h.jump(p("B", 1));
    assert_eq!(h.len(), 1);
    assert_eq!(h.cursor(), 0);

    // Same-spot jump when forward places exist updates view without dropping forward.
    h.jump(p("C", 1));
    h.move_to(0);
    let b1_zoomed = Place {
        nb: "B".to_string(),
        pid: 1,
        zoom: 1.5,
        ox: 10.0,
        oy: 20.0,
        view_w: 1860,
        view_h: 2480,
    };
    h.jump(b1_zoomed.clone());
    assert_eq!(h.len(), 2);
    assert_eq!(h.cursor(), 0);
    assert_eq!(h.current(), Some(&b1_zoomed));
    assert_eq!(h.place(1), Some(&p("C", 1)));
}

#[test]
fn skips_here() {
    let mut h = NavHistory::default();
    let b1 = p("B", 1);
    h.jump(b1.clone());
    h.jump(p("B", 9));
    // Turned back to B1 by hand.
    h.note_here(b1.clone());

    assert_eq!(h.target(Dir::Back, &b1, &all), None);
    assert_eq!(h.peek(Dir::Back, &b1), None);
}

#[test]
fn prunes_missing() {
    let mut h = NavHistory::default();
    h.jump(p("A", 1));
    h.jump(p("B", 1));
    h.jump(p("C", 1));

    let exists = |pl: &Place| pl.nb != "B";
    assert_eq!(h.target(Dir::Back, &p("C", 1), &exists), Some(0));
    assert_eq!(h.len(), 2);
    assert_eq!(h.cursor(), 1);
    assert_eq!(h.place(0), Some(&p("A", 1)));
    assert_eq!(h.current(), Some(&p("C", 1)));
}

#[test]
fn prunes_missing_forward() {
    let mut h = NavHistory::default();
    h.jump(p("A", 1));
    h.jump(p("B", 1));
    h.jump(p("C", 1));
    h.jump(p("D", 1));
    h.move_to(0);

    let exists = |pl: &Place| pl.nb != "B" && pl.nb != "C";
    assert_eq!(h.target(Dir::Forward, &p("A", 1), &exists), Some(1));
    assert_eq!(h.len(), 2);
    assert_eq!(h.cursor(), 0);
    assert_eq!(h.place(1), Some(&p("D", 1)));
}

#[test]
fn cap_drops_oldest() {
    let mut h = NavHistory::default();
    for i in 1..=60u32 {
        h.jump(p("N", i));
    }

    assert_eq!(h.len(), NAV_CAP);
    assert_eq!(NAV_CAP, 50);
    assert_eq!(h.cursor(), 49);
    assert_eq!(h.place(0), Some(&p("N", 11)));
    assert_eq!(h.current(), Some(&p("N", 60)));
}

#[test]
fn peek_reads_without_mutating() {
    let mut h = NavHistory::default();
    let (a1, b1, c1) = (p("A", 1), p("B", 1), p("C", 1));
    assert_eq!(h.peek(Dir::Back, &a1), None);
    assert_eq!(h.peek(Dir::Forward, &a1), None);

    h.jump(a1.clone());
    h.jump(b1.clone());
    h.jump(c1.clone());
    h.move_to(1);

    assert_eq!(h.peek(Dir::Back, &b1), Some(&a1));
    assert_eq!(h.peek(Dir::Forward, &b1), Some(&c1));
    assert_eq!(h.len(), 3);
    assert_eq!(h.cursor(), 1);
}

#[test]
fn ini_round_trip() {
    let mut h = NavHistory::default();
    h.jump(Place {
        nb: "nb_alpha".to_string(),
        pid: 3,
        zoom: 1.25,
        ox: -12.5,
        oy: 44.75,
        view_w: 1860,
        view_h: 2480,
    });
    h.jump(Place {
        nb: "nb_beta".to_string(),
        pid: 17,
        zoom: 2.0,
        ox: 0.125,
        oy: -0.5,
        view_w: 2480,
        view_h: 1860,
    });
    h.jump(p("nb_gamma", 1));
    h.move_to(1);

    let text = h.to_ini();
    assert!(text.starts_with("cursor=1\n"));

    let back = NavHistory::from_ini(&text);
    assert_eq!(back.len(), h.len());
    assert_eq!(back.cursor(), 1);
    for i in 0..h.len() {
        assert_eq!(back.place(i), h.place(i));
    }
}

#[test]
fn ini_garbage() {
    let h = NavHistory::from_ini("x\n\0\n1 2\ncursor=99");
    assert_eq!(h.len(), 0);
    assert_eq!(h.cursor(), 0);

    // Mixed valid and invalid lines, out-of-range cursor clamped to len - 1.
    let mixed = "cursor=99\nbad line\nA 1 1.0 0 0 100 200\nB 2 NaN 0 0 100 200\nC 3 1.5 2 3 400 500 extra\nD 4 0 0 0 0 0\n";
    let h2 = NavHistory::from_ini(mixed);
    assert_eq!(h2.len(), 2);
    assert_eq!(h2.cursor(), 1);
    assert_eq!(h2.place(0), Some(&Place { nb: "A".into(), pid: 1, zoom: 1.0, ox: 0.0, oy: 0.0, view_w: 100, view_h: 200 }));
    assert_eq!(h2.place(1), Some(&p("D", 4)));
}

#[test]
fn ini_over_cap_keeps_newest_and_clamps_cursor() {
    let mut text = String::from("cursor=55\n");
    for i in 1..=60u32 {
        text.push_str(&format!("N {i} 0 0 0 0 0\n"));
    }
    let h = NavHistory::from_ini(&text);
    assert_eq!(h.len(), NAV_CAP);
    assert_eq!(h.place(0), Some(&p("N", 11)));
    assert_eq!(h.place(49), Some(&p("N", 60)));
    assert_eq!(h.cursor(), 45);
}

#[test]
fn disk_save_load_and_size_limit() {
    let root = std::env::temp_dir().join(format!(
        "grimoire-navhistory-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    assert_eq!(store_init(root.to_str().unwrap()), 0);

    let expected_path = format!("{}/nav-history.ini", root.to_str().unwrap());
    assert_eq!(nav_history_path(), expected_path);

    // Missing file -> empty default.
    let empty = nav_history_load();
    assert_eq!(empty.len(), 0);
    assert_eq!(empty.cursor(), 0);

    // Save and reload.
    let mut h = NavHistory::default();
    h.jump(p("A", 1));
    h.jump(p("B", 2));
    h.move_to(0);
    nav_history_save(&h);

    let loaded = nav_history_load();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded.cursor(), 0);
    assert_eq!(loaded.place(0), Some(&p("A", 1)));
    assert_eq!(loaded.place(1), Some(&p("B", 2)));

    // Oversized (> 64 KiB) file -> empty default.
    let big = "A 1 0 0 0 0 0\n".repeat(6000);
    assert!(big.len() > 64 * 1024);
    std::fs::write(&expected_path, big).unwrap();
    let from_big = nav_history_load();
    assert_eq!(from_big.len(), 0);
    assert_eq!(from_big.cursor(), 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn forget_nb_drops_one_notebooks_places() {
    let mut h = NavHistory::default();
    h.jump(p("A", 1));
    h.jump(p("R", 1));
    h.jump(p("B", 1));
    h.jump(p("R", 2));
    h.jump(p("C", 1));
    h.move_to(3); // on R2
    assert!(h.forget_nb("R"));
    assert_eq!(h.len(), 3);
    assert_eq!(h.place(0), Some(&p("A", 1)));
    assert_eq!(h.place(1), Some(&p("B", 1)));
    assert_eq!(h.place(2), Some(&p("C", 1)));
    // the cursor sits on the nearest kept place before where it was
    assert_eq!(h.cursor(), 1);
    // nothing of it left: nothing to do
    assert!(!h.forget_nb("R"));
    // only that notebook's places: a history of it alone empties
    let mut r = NavHistory::default();
    r.jump(p("R", 1));
    assert!(r.forget_nb("R"));
    assert!(r.is_empty());
    assert_eq!(r.cursor(), 0);
}

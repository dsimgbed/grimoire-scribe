//! Session recorder tests (src/session.rs): lifecycle, base snapshot + ini, timed add/erase,
//! lasso + undo logging, notebook isolation, tick flush interval & size threshold, 2h auto-stop,
//! wall-clock jump anchors, and dense-page latency.

use grimoire::prelude::*;
use grimoire::session::{
    session_active, session_ini_read, session_ini_write, session_note_page, session_note_view,
    session_start, session_stop, session_stop_if, session_tick, sessions_dir, test_clock_set,
    SessionErr, SessionIni, SESSION_MAX_MS,
};
use grimoire::session_log::{log_decode, stroke_key, Rec};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct TestEnv {
    root: PathBuf,
}

impl TestEnv {
    fn new(tag: &str) -> Self {
        session_stop();
        let base = std::env::var("GRIMOIRE_TEST_TMP")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("grimoire-session-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        Self { root }
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        session_stop();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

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

fn read_log(nb_id: &str, sid: &str) -> (Vec<Rec>, bool) {
    let path = sessions_dir(nb_id).join(format!("{sid}.log"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    log_decode(&bytes)
}

#[test]
fn start_writes_base_and_ini() {
    let _env = TestEnv::new("start_base_ini");
    let nb = "nb-start-1";
    let boot0 = 100_000u64;
    let real0 = 1_766_670_000_000i64;
    test_clock_set(boot0, real0, "boot-uuid-alpha");

    let mut page = page_new(1860, 2480, PAPER_BLANK);
    let s1 = make_stroke(TOOL_PENCIL, 1, &[(10.0, 20.0), (50.0, 60.0)]);
    let s2 = make_stroke(TOOL_BALLPOINT, 2, &[(80.0, 90.0), (120.0, 140.0)]);
    let (k1, k2) = (stroke_key(&s1), stroke_key(&s2));
    page_add(&mut page, s1);
    page_add(&mut page, s2);

    let info = session_start(nb, 3, &page).expect("session_start");
    assert_eq!(info.nb_id, nb);
    assert_eq!(info.start_real_ms, real0);
    assert_eq!(info.elapsed_ms, 0);
    assert_eq!(info.sid.len(), 15, "sid should be YYYYMMDD-HHMMSS: {}", info.sid);
    assert_eq!(&info.sid[8..9], "-");

    // Second start while running returns AlreadyRunning.
    assert_eq!(session_start(nb, 3, &page), Err(SessionErr::AlreadyRunning));

    // Active info reflects elapsed boot time.
    test_clock_set(boot0 + 750, real0 + 750, "boot-uuid-alpha");
    let active = session_active().expect("session_active");
    assert_eq!(active.sid, info.sid);
    assert_eq!(active.elapsed_ms, 750);

    // Log on disk has Anchor, View, and two base Adds at t = 0.
    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean, "clean decode");
    assert_eq!(recs.len(), 4);
    assert!(matches!(recs[0], Rec::Anchor { t: 0, boot_ms, real_ms } if boot_ms == boot0 && real_ms == real0));
    assert!(matches!(recs[1], Rec::View { t: 0, page: 3 }));
    assert!(matches!(recs[2], Rec::Add { t: 0, page: 3, key, .. } if key == k1));
    assert!(matches!(recs[3], Rec::Add { t: 0, page: 3, key, .. } if key == k2));

    // Ini on disk has start metadata and pages=3, with empty stop fields.
    let ini_path = sessions_dir(nb).join(format!("{}.ini", info.sid));
    let ini = session_ini_read(&ini_path).expect("session_ini_read");
    assert_eq!(ini.version, 1);
    assert_eq!(ini.notebook, nb);
    assert_eq!(ini.start_boot_ms, boot0);
    assert_eq!(ini.start_real_ms, real0);
    assert_eq!(ini.stop_boot_ms, None);
    assert_eq!(ini.stop_real_ms, None);
    assert_eq!(ini.boot_id, "boot-uuid-alpha");
    assert_eq!(ini.pages, vec![3]);
    assert_eq!(ini.audio, None);
    assert_eq!(ini.audio_ms, 0);
    assert_eq!(ini.offset_ms, 0);
    assert_eq!(ini.nudge_ms, 0);
    assert!(!ini.approx);

    // Stop updates ini and appends Stop; starting again in the same second gets -2, then -3.
    test_clock_set(boot0 + 1000, real0 + 1000, "boot-uuid-alpha");
    session_stop();
    assert!(session_active().is_none());
    let ini_stopped = session_ini_read(&ini_path).expect("ini after stop");
    assert_eq!(ini_stopped.stop_boot_ms, Some(boot0 + 1000));
    assert_eq!(ini_stopped.stop_real_ms, Some(real0 + 1000));

    test_clock_set(boot0 + 1000, real0, "boot-uuid-alpha");
    let info2 = session_start(nb, 3, &page).expect("second session same second");
    assert_eq!(info2.sid, format!("{}-2", info.sid));
    session_stop();
    let info3 = session_start(nb, 3, &page).expect("third session same second");
    assert_eq!(info3.sid, format!("{}-3", info.sid));
    session_stop();
}

#[test]
fn note_logs_add_then_erase_with_times() {
    let _env = TestEnv::new("add_then_erase");
    let nb = "nb-add-erase";
    let boot0 = 10_000u64;
    let real0 = 1_766_670_010_000i64;
    test_clock_set(boot0, real0, "boot-1");

    let mut page = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start(nb, 1, &page).expect("start");

    let s1 = make_stroke(TOOL_FOUNTAIN, 11, &[(20.0, 30.0), (60.0, 70.0)]);
    let s2 = make_stroke(TOOL_MARKER, 22, &[(100.0, 110.0), (140.0, 150.0)]);
    let (k1, k2) = (stroke_key(&s1), stroke_key(&s2));

    test_clock_set(boot0 + 500, real0 + 500, "boot-1");
    page_add(&mut page, s1);
    session_note_page(nb, 1, &page);

    test_clock_set(boot0 + 1250, real0 + 1250, "boot-1");
    page_add(&mut page, s2);
    session_note_page(nb, 1, &page);

    test_clock_set(boot0 + 2000, real0 + 2000, "boot-1");
    page.strokes.remove(0);
    session_note_page(nb, 1, &page);

    test_clock_set(boot0 + 2500, real0 + 2500, "boot-1");
    session_stop();

    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean);
    let adds_and_removes: Vec<(u32, &str, u64)> = recs
        .iter()
        .filter_map(|r| match r {
            Rec::Add { t, page: 1, key, .. } => Some((*t, "add", *key)),
            Rec::Remove { t, page: 1, key } => Some((*t, "rem", *key)),
            _ => None,
        })
        .collect();
    assert_eq!(
        adds_and_removes,
        vec![
            (500, "add", k1),
            (1250, "add", k2),
            (2000, "rem", k1),
        ]
    );
    assert!(matches!(recs.last(), Some(Rec::Stop { t: 2500 })));
}

#[test]
fn undo_of_lasso_logs_remove_and_add() {
    let _env = TestEnv::new("undo_lasso");
    let nb = "nb-lasso";
    let boot0 = 50_000u64;
    let real0 = 1_766_670_050_000i64;
    test_clock_set(boot0, real0, "boot-lasso");

    let sa = make_stroke(TOOL_PENCIL, 10, &[(10.0, 10.0), (30.0, 30.0)]);
    let sb = make_stroke(TOOL_FOUNTAIN, 20, &[(100.0, 100.0), (150.0, 150.0)]);
    let mut sb_moved = sb.clone();
    for p in &mut sb_moved.pts {
        p.x += 200.0;
        p.y += 120.0;
    }
    let (_ka, kb, kb_prime) = (stroke_key(&sa), stroke_key(&sb), stroke_key(&sb_moved));
    assert_ne!(kb, kb_prime);

    let mut page = page_new(1860, 2480, PAPER_BLANK);
    page_add(&mut page, sa.clone());
    page_add(&mut page, sb.clone());

    let info = session_start(nb, 1, &page).expect("start");

    // Lasso move: [a, b] -> [a, b']
    test_clock_set(boot0 + 1000, real0 + 1000, "boot-lasso");
    page.strokes[1] = sb_moved;
    session_note_page(nb, 1, &page);

    // Undo of lasso move: [a, b'] -> [a, b]
    test_clock_set(boot0 + 2000, real0 + 2000, "boot-lasso");
    page.strokes[1] = sb;
    session_note_page(nb, 1, &page);

    test_clock_set(boot0 + 2500, real0 + 2500, "boot-lasso");
    session_stop();

    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean);
    let post_start: Vec<(u32, &str, u64)> = recs
        .iter()
        .filter_map(|r| match r {
            Rec::Remove { t, page: 1, key } if *t > 0 => Some((*t, "rem", *key)),
            Rec::Add { t, page: 1, key, .. } if *t > 0 => Some((*t, "add", *key)),
            _ => None,
        })
        .collect();
    assert_eq!(
        post_start,
        vec![
            (1000, "rem", kb),
            (1000, "add", kb_prime),
            (2000, "rem", kb_prime),
            (2000, "add", kb),
        ]
    );
}

#[test]
fn other_notebook_is_ignored() {
    let _env = TestEnv::new("other_nb");
    let boot0 = 30_000u64;
    let real0 = 1_766_670_030_000i64;
    test_clock_set(boot0, real0, "boot-other");

    let page1 = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start("nb-one", 1, &page1).expect("start");

    let mut other_page = page_new(1860, 2480, PAPER_BLANK);
    page_add(&mut other_page, make_stroke(TOOL_PENCIL, 7, &[(5.0, 5.0), (15.0, 15.0)]));

    test_clock_set(boot0 + 1000, real0 + 1000, "boot-other");
    session_note_page("nb-two", 1, &other_page);
    session_note_view("nb-two", 2, &other_page);
    session_stop_if("nb-two");
    assert!(session_active().is_some(), "stop_if on other notebook must not stop active session");

    test_clock_set(boot0 + 1500, real0 + 1500, "boot-other");
    session_stop_if("nb-one");
    assert!(session_active().is_none());

    let (recs, clean) = read_log("nb-one", &info.sid);
    assert!(clean);
    assert!(!recs.iter().any(|r| matches!(r, Rec::Add { .. } | Rec::Remove { .. })));
    assert!(!recs.iter().any(|r| matches!(r, Rec::View { page: 2, .. })));

    let ini = session_ini_read(&sessions_dir("nb-one").join(format!("{}.ini", info.sid))).expect("ini");
    assert_eq!(ini.pages, vec![1]);
}

#[test]
fn tick_flushes_after_2s_only() {
    let _env = TestEnv::new("tick_flush_2s");
    let nb = "nb-flush";
    let boot0 = 100_000u64;
    let real0 = 1_766_670_100_000i64;
    test_clock_set(boot0, real0, "boot-flush");

    let mut page = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start(nb, 1, &page).expect("start");
    let log_path = sessions_dir(nb).join(format!("{}.log", info.sid));
    let initial_len = std::fs::metadata(&log_path).expect("meta").len();

    // Note a stroke at t = 500 ms: buffers only, no disk write.
    test_clock_set(boot0 + 500, real0 + 500, "boot-flush");
    let s1 = make_stroke(TOOL_PENCIL, 1, &[(10.0, 10.0), (50.0, 50.0)]);
    let k1 = stroke_key(&s1);
    page_add(&mut page, s1);
    session_note_page(nb, 1, &page);
    assert_eq!(std::fs::metadata(&log_path).unwrap().len(), initial_len, "note must not write to disk");

    // Tick at 1999 ms (< 2 s): still no flush.
    test_clock_set(boot0 + 1999, real0 + 1999, "boot-flush");
    session_tick();
    assert_eq!(std::fs::metadata(&log_path).unwrap().len(), initial_len, "tick before 2s must not flush");

    // Tick at 2000 ms (== 2 s): flushes buffered Add.
    test_clock_set(boot0 + 2000, real0 + 2000, "boot-flush");
    session_tick();
    let after_flush = std::fs::metadata(&log_path).unwrap().len();
    assert!(after_flush > initial_len, "tick at 2s must flush");
    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean);
    assert!(recs.iter().any(|r| matches!(r, Rec::Add { t: 500, page: 1, key, .. } if *key == k1)));

    // Second stroke at t = 2500, tick at 3500 (< 2 s since last flush): still no flush.
    test_clock_set(boot0 + 2500, real0 + 2500, "boot-flush");
    page_add(&mut page, make_stroke(TOOL_PENCIL, 2, &[(60.0, 60.0), (90.0, 90.0)]));
    session_note_page(nb, 1, &page);
    test_clock_set(boot0 + 3500, real0 + 3500, "boot-flush");
    session_tick();
    assert_eq!(std::fs::metadata(&log_path).unwrap().len(), after_flush, "tick < 2s after previous flush must not flush");

    // Tick at 4000 ms (2 s after previous flush): flushes.
    test_clock_set(boot0 + 4000, real0 + 4000, "boot-flush");
    session_tick();
    assert!(std::fs::metadata(&log_path).unwrap().len() > after_flush);
}

#[test]
fn auto_stop_at_2h() {
    let _env = TestEnv::new("auto_stop_2h");
    let nb = "nb-2h";
    let boot0 = 1_000u64;
    let real0 = 1_766_670_000_000i64;
    test_clock_set(boot0, real0, "boot-2h");

    let page = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start(nb, 1, &page).expect("start");

    test_clock_set(boot0 + SESSION_MAX_MS - 1, real0 + (SESSION_MAX_MS - 1) as i64, "boot-2h");
    session_tick();
    assert!(session_active().is_some(), "must still run 1 ms before 2h");

    test_clock_set(boot0 + SESSION_MAX_MS, real0 + SESSION_MAX_MS as i64, "boot-2h");
    session_tick();
    assert!(session_active().is_none(), "must auto-stop at 2h");

    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean);
    assert!(matches!(recs.last(), Some(Rec::Stop { t }) if *t == SESSION_MAX_MS as u32));

    let ini = session_ini_read(&sessions_dir(nb).join(format!("{}.ini", info.sid))).expect("ini");
    assert_eq!(ini.stop_boot_ms, Some(boot0 + SESSION_MAX_MS));
    assert_eq!(ini.stop_real_ms, Some(real0 + SESSION_MAX_MS as i64));
}

#[test]
fn wall_clock_jump_writes_anchor() {
    let _env = TestEnv::new("wall_jump");
    let nb = "nb-jump";
    let boot0 = 20_000u64;
    let real0 = 1_766_670_000_000i64;
    test_clock_set(boot0, real0, "boot-jump");

    let page = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start(nb, 1, &page).expect("start");

    // Small drift (500 ms <= 1000 ms): must not add an Anchor.
    test_clock_set(boot0 + 2_500, real0 + 3_000, "boot-jump");
    session_tick();
    let (recs1, clean1) = read_log(nb, &info.sid);
    assert!(clean1);
    let anchors1 = recs1.iter().filter(|r| matches!(r, Rec::Anchor { .. })).count();
    assert_eq!(anchors1, 1, "drift <= 1000 ms must not write a new Anchor");

    // Jump > 1000 ms (+5000 ms wall clock relative to boot): writes a new Anchor.
    let boot_jump = boot0 + 5_000;
    let real_jump = real0 + 10_000;
    test_clock_set(boot_jump, real_jump, "boot-jump");
    session_tick();

    let (recs2, clean2) = read_log(nb, &info.sid);
    assert!(clean2);
    let anchors2: Vec<(u32, u64, i64)> = recs2
        .iter()
        .filter_map(|r| match r {
            Rec::Anchor { t, boot_ms, real_ms } => Some((*t, *boot_ms, *real_ms)),
            _ => None,
        })
        .collect();
    assert_eq!(anchors2, vec![(0, boot0, real0), (5_000, boot_jump, real_jump)]);
}

#[test]
fn dense_page_note_is_fast() {
    let _env = TestEnv::new("dense_page");
    let nb = "nb-dense";
    let boot0 = 500_000u64;
    let real0 = 1_766_670_500_000i64;
    test_clock_set(boot0, real0, "boot-dense");

    let mut page = page_new(1860, 2480, PAPER_BLANK);
    for i in 0..5_000u32 {
        let x0 = (i % 100) as f32 * 15.0 + 10.0;
        let y0 = (i / 100) as f32 * 40.0 + 10.0;
        let s = make_stroke(
            TOOL_FOUNTAIN,
            i + 1,
            &[(x0, y0), (x0 + 4.0, y0 + 2.0), (x0 + 8.0, y0 + 5.0), (x0 + 12.0, y0 + 7.0)],
        );
        page_add(&mut page, s);
    }
    assert_eq!(page.strokes.len(), 5_000);

    let info = session_start(nb, 1, &page).expect("start on 5000 strokes");

    test_clock_set(boot0 + 123, real0 + 123, "boot-dense");
    let extra = make_stroke(TOOL_PENCIL, 99_999, &[(900.0, 900.0), (920.0, 930.0)]);
    let extra_key = stroke_key(&extra);
    page_add(&mut page, extra);

    let t0 = Instant::now();
    session_note_page(nb, 1, &page);
    let elapsed = t0.elapsed();
    eprintln!("dense_page_note_is_fast: {:.3} ms", elapsed.as_secs_f64() * 1000.0);
    assert!(
        elapsed < Duration::from_millis(20),
        "session_note_page on 5,000 strokes took {:.3} ms (limit < 20 ms)",
        elapsed.as_secs_f64() * 1000.0
    );

    session_stop();
    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean);
    assert!(recs.iter().any(|r| matches!(r, Rec::Add { t: 123, page: 1, key, .. } if *key == extra_key)));
}

#[test]
fn view_second_page_and_ini_roundtrip() {
    let _env = TestEnv::new("view_and_ini");
    let nb = "nb-multi";
    let boot0 = 10_000u64;
    let real0 = 1_766_670_000_000i64;
    test_clock_set(boot0, real0, "boot-multi");

    let page1 = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start(nb, 1, &page1).expect("start");

    let mut page2 = page_new(1860, 2480, PAPER_BLANK);
    let s = make_stroke(TOOL_INK_PEN, 42, &[(10.0, 20.0), (30.0, 40.0)]);
    let ks = stroke_key(&s);
    page_add(&mut page2, s);

    test_clock_set(boot0 + 1500, real0 + 1500, "boot-multi");
    session_note_view(nb, 2, &page2);

    // Turning back to page 1 logs View only (no duplicate base adds, no duplicate in ini pages).
    test_clock_set(boot0 + 2500, real0 + 2500, "boot-multi");
    session_note_view(nb, 1, &page1);

    test_clock_set(boot0 + 3000, real0 + 3000, "boot-multi");
    session_stop();

    let (recs, clean) = read_log(nb, &info.sid);
    assert!(clean);
    assert!(recs.iter().any(|r| matches!(r, Rec::View { t: 1500, page: 2 })));
    assert!(recs.iter().any(|r| matches!(r, Rec::Add { t: 1500, page: 2, key, .. } if *key == ks)));
    assert!(recs.iter().any(|r| matches!(r, Rec::View { t: 2500, page: 1 })));

    let ini_path = sessions_dir(nb).join(format!("{}.ini", info.sid));
    let mut ini = session_ini_read(&ini_path).expect("ini");
    assert_eq!(ini.pages, vec![1, 2]);

    // Round-trip Task 6 audio fields through session_ini_write/read.
    ini.audio = Some("20261225-120000.m4a".into());
    ini.audio_ms = 123_456;
    ini.offset_ms = -1_200;
    ini.nudge_ms = 500;
    ini.approx = true;
    session_ini_write(&ini_path, &ini).expect("write ini with audio");
    let got: SessionIni = session_ini_read(&ini_path).expect("read ini with audio");
    assert_eq!(got, ini);
}

#[test]
fn flush_updates_ini_pages_when_new_page_visited() {
    let _env = TestEnv::new("flush_ini_pages");
    let nb = "nb-flush-pages";
    let boot0 = 10_000u64;
    let real0 = 1_766_670_000_000i64;
    test_clock_set(boot0, real0, "boot-fp");

    let page1 = page_new(1860, 2480, PAPER_BLANK);
    let info = session_start(nb, 1, &page1).expect("start");
    let ini_path = sessions_dir(nb).join(format!("{}.ini", info.sid));
    assert_eq!(session_ini_read(&ini_path).unwrap().pages, vec![1]);

    let page2 = page_new(1860, 2480, PAPER_BLANK);
    test_clock_set(boot0 + 2_500, real0 + 2_500, "boot-fp");
    session_note_view(nb, 2, &page2);
    session_tick();

    // Even before session_stop(), the flushed ini must list both pages.
    let mid = session_ini_read(&ini_path).expect("ini mid-session");
    assert_eq!(mid.pages, vec![1, 2], "flush must update ini pages= when page list grew");
    assert!(mid.stop_boot_ms.is_none());

    session_stop();
}

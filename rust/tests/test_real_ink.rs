// Not a port of a C test: real ink (issue #388). The marker's TIP_MARKER_INK and the Ink pen's TIP_INK_PEN_WET pool
// where the pen dwells, from the points' own times (the marker's a slight, bounded pool); the marker's line is 2.3's
// solid one (the owner's pick of 2026-12-08); the Spray's blots come with time along the path and
// build up where the pen stands still. Each draws the same every time, what brush_add returns holds all it drew, and
// white ink in their textures erases whole (no dots left behind).
mod testlib;
use grimoire::prelude::*;
use testlib::*;

const W: i32 = 400;
const H: i32 = 300;

fn blank() -> Canvas {
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, W, H) == 0);
    c.px.iter_mut().for_each(|v| *v = 255);
    c
}
/// A pen standing at (x, y) for ms milliseconds, a sample every 4 ms.
fn hold(x: f32, y: f32, ms: u32) -> Vec<PenSample> {
    (0..=ms / 4).map(|i| PenSample { x, y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i * 4 }).collect()
}
/// A line from x0 to x1 at y, at speed px per ms, a sample every 4 ms.
fn line(x0: f32, x1: f32, y: f32, speed: f32) -> Vec<PenSample> {
    let n = ((x1 - x0) / (speed * 4.0)).ceil() as u32;
    (0..=n).map(|i| PenSample { x: x0 + (x1 - x0) * i as f32 / n as f32, y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i * 4 }).collect()
}
/// Tool t's pen feel at its defaults.
fn params_of(t: ToolKind) -> ToolParams {
    let mut p = ToolParams::default();
    tool_params_default(t, &mut p);
    p
}
fn draw_on(c: &mut Canvas, t: ToolKind, tip: u8, pts: &[PenSample], seed: u32) -> Rect {
    let p = params_of(t);
    let mut b = BrushState::default();
    brush_begin(&mut b, t, &p, seed, 300.0);
    b.tip = tip;
    let mut dirty = RECT_EMPTY;
    for s in pts {
        dirty = rect_union(dirty, brush_add(&mut b, c, s));
    }
    dirty
}
fn draw(t: ToolKind, tip: u8, pts: &[PenSample], seed: u32) -> Canvas {
    let mut c = blank();
    draw_on(&mut c, t, tip, pts, seed);
    c
}
fn inked(c: &Canvas) -> usize {
    c.px.iter().filter(|&&v| v < 200).count()
}
fn darkest(c: &Canvas) -> u8 {
    *c.px.iter().min().unwrap()
}

// The new strokes of the marker and the Ink pen get real ink (the marker's a solid line since the owner's pick of
// 2026-12-08, the same variant 2.4's test builds drew stippled, then in a haze); this version knows the tips, and no
// other marker variant but the Spray's, which is the marker's variant in page files only.
fn new_strokes_get_real_ink() {
    check!(brush_tip_current(TOOL_MARKER) == TIP_MARKER_INK && brush_tip_current(TOOL_INK_PEN) == TIP_INK_PEN_WET);
    check!(brush_tip_known(TOOL_MARKER, TIP_MARKER_INK) && brush_tip_known(TOOL_INK_PEN, TIP_INK_PEN_WET));
    check!((7..16).all(|v| !brush_tip_known(TOOL_MARKER, v)));
    check!(brush_pools(TOOL_MARKER, TIP_MARKER_INK) && brush_pools(TOOL_INK_PEN, TIP_INK_PEN_WET));
    check!(!brush_pools(TOOL_MARKER, TIP_FIRST) && !brush_pools(TOOL_INK_PEN, TIP_FIRST) && !brush_pools(TOOL_FOUNTAIN, TIP_FIRST));
    check!(!TOOL_ORDER.contains(&TOOL_FOUNTAIN) && TOOL_ORDER.contains(&TOOL_SPRAY));
}

// A still pen pools: the longer it stands, the wider and darker the spot, to near black; the first tip does not.
fn a_still_pen_pools() {
    for (t, tip) in [(TOOL_MARKER, TIP_MARKER_INK), (TOOL_INK_PEN, TIP_INK_PEN_WET)] {
        let short = draw(t, tip, &hold(200.0, 150.0, 40), 7);
        let long = draw(t, tip, &hold(200.0, 150.0, 600), 7);
        check!(inked(&long) > inked(&short));
        check!(darkest(&long) <= 40);
        let first = draw(t, TIP_FIRST, &hold(200.0, 150.0, 600), 7);
        let first_short = draw(t, TIP_FIRST, &hold(200.0, 150.0, 40), 7);
        check!(first.px == first_short.px);
        // the pool stays within what the stroke's reach says
        let reach = brush_max_radius(t, tip, &params_of(t), 300.0);
        for y in 0..H {
            for x in 0..W {
                if long.px[(y * W + x) as usize] < 255 {
                    let (dx, dy) = (x as f32 + 0.5 - 200.0, y as f32 + 0.5 - 150.0);
                    check!((dx * dx + dy * dy).sqrt() <= reach + 1.5);
                }
            }
        }
    }
}

// A pen held still far longer than a hand holds one ends its stroke in bounded time, and keeps its pool's pace to the
// last sample: past 2^28 ms (three days, in samples a quarter second apart: the most a gap counts for) a sample still
// lays one dab per 12 ms of it, and no more. The clock is whole milliseconds; a float one stops counting there, and its
// loop never ends. (Dry, so the dabs cost their reckoning only; the brush moves on exactly as when it draws. The wet Ink
// pen's: the marker's stops pooling after MARKER_POOL_MS.)
fn a_pen_held_still_for_days_ends() {
    use std::time::Duration;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut p = ToolParams::default();
        tool_params_default(TOOL_INK_PEN, &mut p);
        let mut b = BrushState::default();
        brush_begin(&mut b, TOOL_INK_PEN, &p, 2, 300.0);
        b.tip = TIP_INK_PEN_WET;
        b.dry = true;
        let mut c = blank();
        let at = |i: u32| PenSample { x: 200.0, y: 150.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i * 250 };
        let n = (1u32 << 28) / 250 + 1000;
        for i in 0..n - 100 {
            brush_add(&mut b, &mut c, &at(i));
        }
        // the last 100 samples (25 s of standing) with their dabs counted
        b.dab_log = Some(Vec::new());
        for i in n - 100..n {
            brush_add(&mut b, &mut c, &at(i));
        }
        let _ = tx.send((b.dab_log.map_or(0, |l| l.len()), b.still_due));
    });
    match rx.recv_timeout(Duration::from_secs(300)) {
        Ok((dabs, due)) => {
            check!(due > 1u64 << 28);
            check!(dabs == 25_000 / 12 || dabs == 25_000 / 12 + 1);
        }
        Err(_) => check!(false), // (still standing after five minutes: the loop did not end)
    }
}

// A slow line is darker than a quick one over the same way.
fn a_slow_pen_is_darker() {
    let quick = draw(TOOL_MARKER, TIP_MARKER_INK, &line(40.0, 360.0, 150.0, 0.8), 3);
    let slow = draw(TOOL_MARKER, TIP_MARKER_INK, &line(40.0, 360.0, 150.0, 0.05), 3);
    check!(inked(&slow) > inked(&quick));
}

// The marker's real ink (TIP_MARKER_INK, the owner's pick of 2026-12-08, "A, the solid line"; "dark enough with
// slight pooling"): its line is 2.3's marker line, a solid pen as the first tip is (Solid where Ink edges says Solid,
// never dots at its darkness), so a quick stroke draws pixel for pixel as the first tip draws it. Held still it pools
// a little: as dark and a little wider than the line, at most MARKER_POOL_GROW x MARKER_POOL_MOST (0.18) wider, and
// held five times as long it is the same spot, not a bigger one.
fn the_marker_is_a_solid_line() {
    let quick = line(40.0, 360.0, 150.0, 0.8);
    let c = draw(TOOL_MARKER, TIP_MARKER_INK, &quick, 3);
    check!(c.px == draw(TOOL_MARKER, TIP_FIRST, &quick, 3).px);
    let col: Vec<u8> = (130..171).map(|y| c.px[(y * W + 200) as usize]).collect();
    let spine = col[20];
    let width = col.iter().filter(|&&v| v < 255).count();
    let p = params_of(TOOL_MARKER);
    // (drawn here as Smooth draws it: ink 22 at the pen's 0.90 to 0.98, measured 42 on the spine; Solid makes it black)
    check!(spine <= 50 && brush_ink_solid(TOOL_MARKER, TIP_MARKER_INK, &p, 0) && brush_ink_solid(TOOL_MARKER, TIP_FIRST, &p, 0));
    if spine > 50 {
        eprintln!("  the marker's column: {col:?}");
    }
    check!(!brush_ink_dots(TOOL_MARKER, TIP_MARKER_INK, &p, 0));
    // held: a little wider and as dark as the line, and no more for holding on
    let held = draw(TOOL_MARKER, TIP_MARKER_INK, &hold(200.0, 150.0, 600), 3);
    let longer = draw(TOOL_MARKER, TIP_MARKER_INK, &hold(200.0, 150.0, 3000), 3);
    check!(held.px == longer.px);
    let spot: Vec<u8> = (130..171).map(|y| held.px[(y * W + 200) as usize]).collect();
    let spot_width = spot.iter().filter(|&&v| v < 255).count();
    check!(spot[20] <= spine && spot_width >= width && (spot_width as f32) <= width as f32 * 1.18 + 3.0);
    if !(spot_width >= width && (spot_width as f32) <= width as f32 * 1.18 + 3.0) {
        eprintln!("  the marker held: {spot_width} px across, the line {width}");
    }
}

// The Spray: blots come with time (a longer hold has more ink, darker), along the path as it is drawn (the first half
// of a stroke draws a part of the whole one, nothing the whole one lacks), and from the seed (another seed, another
// spray; the same seed, the same).
fn spray_comes_with_time() {
    let short = draw(TOOL_SPRAY, TIP_FIRST, &hold(200.0, 150.0, 150), 11);
    let long = draw(TOOL_SPRAY, TIP_FIRST, &hold(200.0, 150.0, 900), 11);
    check!(inked(&long) > inked(&short) && darkest(&long) < darkest(&short).max(1) + 1);
    let pts = line(40.0, 360.0, 150.0, 0.3);
    let whole = draw(TOOL_SPRAY, TIP_FIRST, &pts, 5);
    let half = draw(TOOL_SPRAY, TIP_FIRST, &pts[..pts.len() / 2], 5);
    check!(inked(&half) > 0 && inked(&half) < inked(&whole));
    check!(half.px.iter().zip(whole.px.iter()).all(|(h, w)| w <= h));
    check!(draw(TOOL_SPRAY, TIP_FIRST, &pts, 5).px == whole.px);
    check!(draw(TOOL_SPRAY, TIP_FIRST, &pts, 6).px != whole.px);
}

// What brush_add says it drew holds every pixel it drew, pools and blots included (the editor redraws only those
// rects), for a stroke that moves and then stands.
fn the_dirty_rects_hold_the_ink() {
    let sprays = (0..SPRAY_PATTERNS).map(|v| (TOOL_SPRAY, v));
    for (t, tip) in [(TOOL_MARKER, TIP_MARKER_INK), (TOOL_INK_PEN, TIP_INK_PEN_WET)].into_iter().chain(sprays) {
        let mut pts = line(40.0, 200.0, 150.0, 0.3);
        let t0 = pts.last().unwrap().t_ms;
        pts.extend(hold(200.0, 150.0, 300).into_iter().map(|mut s| {
            s.t_ms += t0 + 4;
            s
        }));
        let whole = draw(t, tip, &pts, 9);
        let p = params_of(t);
        let mut b = BrushState::default();
        brush_begin(&mut b, t, &p, 9, 300.0);
        b.tip = tip;
        let mut c = blank();
        let mut dirty = RECT_EMPTY;
        for s in &pts {
            dirty = rect_union(dirty, brush_add(&mut b, &mut c, s));
        }
        check!(c.px == whole.px);
        // every pixel drawn lies in the rects brush_add returned
        for y in 0..H {
            for x in 0..W {
                if c.px[(y * W + x) as usize] < 255 {
                    check!(x >= dirty.x && x < dirty.x + dirty.w && y >= dirty.y && y < dirty.y + dirty.h);
                }
            }
        }
    }
}

// White ink in the marker's real-ink texture erases whole: no dots of the ink under it are left (a hard edge a pixel
// past the ink's).
fn white_ink_leaves_no_dots() {
    for tip in [TIP_MARKER_INK] {
        let mut c = blank();
        c.px.iter_mut().for_each(|v| *v = 0);
        let mut p = params_of(TOOL_MARKER);
        p.opacity_min = 1.0;
        p.opacity_max = 1.0;
        let mut b = BrushState::default();
        brush_begin(&mut b, TOOL_MARKER, &p, 4, 300.0);
        b.tip = tip;
        brush_set_erase(&mut b, None, 0, 0, 0);
        for s in &line(40.0, 360.0, 150.0, 0.3) {
            brush_add(&mut b, &mut c, s);
        }
        // (Smooth's faint trace at most, as the marker's first tip leaves: test_ink_edges)
        check!((60..340).all(|x| c.px[(150 * W + x) as usize] >= 180));
    }
}

// The Spray's patterns (issue #389): the pattern set is the one new Spray strokes take (one this version lacks: Mist, the default);
// each is known and draws its own way, the same every time from its seed, its ink within brush_max_radius of the path
// (the box the editor and the lasso reckon a stroke by), and building up where the pen holds still.
fn spray_patterns() {
    check!(brush_spray_pattern() == TIP_SPRAY_MIST && brush_tip_current(TOOL_SPRAY) == TIP_SPRAY_MIST);
    brush_spray_pattern_set(TIP_SPRAY_RINGS);
    check!(brush_tip_current(TOOL_SPRAY) == TIP_SPRAY_RINGS);
    brush_spray_pattern_set(SPRAY_PATTERNS);
    check!(brush_tip_current(TOOL_SPRAY) == TIP_SPRAY_MIST);
    check!(!brush_tip_known(TOOL_SPRAY, SPRAY_PATTERNS));
    let mut p = ToolParams::default();
    tool_params_default(TOOL_SPRAY, &mut p);
    let mut drawn: Vec<Vec<u8>> = Vec::new();
    for v in 0..SPRAY_PATTERNS {
        check!(brush_tip_known(TOOL_SPRAY, v));
        let mut pts = line(60.0, 320.0, 150.0, 0.3);
        let t0 = pts.last().unwrap().t_ms;
        pts.extend(hold(320.0, 150.0, 400).into_iter().map(|mut s| {
            s.t_ms += t0 + 4;
            s
        }));
        let c = draw(TOOL_SPRAY, v, &pts, 21);
        check!(inked(&c) > 200);
        check!(draw(TOOL_SPRAY, v, &pts, 21).px == c.px && draw(TOOL_SPRAY, v, &pts, 22).px != c.px);
        check!(drawn.iter().all(|d| *d != c.px));
        // within reach of the path (its widest dab, at full pressure: the line is drawn at 0.5)
        let reach = brush_max_radius(TOOL_SPRAY, v, &p, 300.0);
        for y in 0..H {
            for x in 0..W {
                if c.px[(y * W + x) as usize] < 255 {
                    let dx = (x as f32 + 0.5 - (x as f32 + 0.5).clamp(60.0, 320.0)).abs();
                    let dy = (y as f32 + 0.5 - 150.0).abs();
                    check!(dx * dx + dy * dy <= (reach + 1.5) * (reach + 1.5));
                }
            }
        }
        // a longer hold, more ink
        check!(inked(&draw(TOOL_SPRAY, v, &hold(200.0, 150.0, 600), 5)) > inked(&draw(TOOL_SPRAY, v, &hold(200.0, 150.0, 100), 5)));
        drawn.push(c.px);
    }
}

// The Spray's debt is capped: after samples that owe far more than a sample lays (jumps across the page, the most a gap
// counts for), points that do not move (no way, no time) lay at most one sample's blots more in all, not that many
// each until the debt is paid. (Dry: the blots counted, none drawn.)
fn spray_debt_is_capped() {
    for v in 0..SPRAY_PATTERNS {
        let mut p = ToolParams::default();
        tool_params_default(TOOL_SPRAY, &mut p);
        let mut b = BrushState::default();
        brush_begin(&mut b, TOOL_SPRAY, &p, 3, 300.0);
        b.tip = v;
        b.dry = true;
        b.dab_log = Some(Vec::new());
        let mut c = blank();
        let at = |x: f32, t_ms: u32| PenSample { x, y: 150.0, pressure: 1.0, tilt_x: 0.0, tilt_y: 0.0, t_ms };
        for i in 0..200u32 {
            brush_add(&mut b, &mut c, &at(if i % 2 == 0 { 10.0 } else { 19000.0 }, i * 250));
        }
        let owed = b.dab_log.as_ref().map_or(0, |l| l.len());
        // (Mist's jumps owe more than a sample lays: each laid the most, the rest carried)
        check!(owed > 0 && (v != TIP_SPRAY_MIST || owed >= 199 * 400));
        check!(b.spray_owed <= 400.0);
        let t = 199 * 250;
        for _ in 0..2000 {
            brush_add(&mut b, &mut c, &at(19000.0, t));
        }
        let still = b.dab_log.as_ref().map_or(0, |l| l.len()) - owed;
        check!(still <= 400);
    }
}

#[test]
fn test_real_ink() {
    run!(new_strokes_get_real_ink);
    run!(a_still_pen_pools);
    run!(a_pen_held_still_for_days_ends);
    run!(a_slow_pen_is_darker);
    run!(the_marker_is_a_solid_line);
    run!(spray_comes_with_time);
    run!(the_dirty_rects_hold_the_ink);
    run!(white_ink_leaves_no_dots);
    run!(spray_patterns);
    run!(spray_debt_is_capped);
    done();
}

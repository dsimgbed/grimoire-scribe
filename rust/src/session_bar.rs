//! Pure layout, drawing, and pointer handling for the bottom session audio player bar (fork: Sessions).

use crate::prelude::*;

/// Nudge step saved to `<sid>.ini`'s `nudge_ms` (ms).
pub const NUDGE_STEP_MS: i64 = 500;
/// Back / forward jump step on the player bar (ms).
pub const JUMP_STEP_MS: u64 = 10_000;

// Player bar hit ids.
pub(crate) const SB_BACK10: i32 = 1;
pub(crate) const SB_TOGGLE: i32 = 2;
pub(crate) const SB_FWD10: i32 = 3;
pub(crate) const SB_TRACK: i32 = 4;
pub(crate) const SB_REPLAY: i32 = 5;
pub(crate) const SB_NUDGE_MINUS: i32 = 6;
pub(crate) const SB_NUDGE_PLUS: i32 = 7;
pub(crate) const SB_CLOSE: i32 = 8;

/// What a tap on the player bar asks the editor to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SbResult {
    #[default]
    None,
    Close,
    Seek(u64),
    Toggle,
    Replay,
    Nudge(i64),
    /// A held finger drags the bar: draw it at its new place (fast, black and white).
    Moving,
    /// The drag ended: draw the bar where it landed (grays) and remember the place.
    Moved,
}

/// How long a finger rests on the bar before a drag moves the bar itself (as the Pages view's drag).
pub const BAR_HOLD_MS: u32 = HOLD_MS / 2;
/// The shortest time between two drawings of a moving bar (as the panel's drag).
pub const BAR_MOVE_STEP_MS: u32 = 50;

/// Pure layout and pointer state of the bottom audio player bar.
#[derive(Clone, Debug, Default)]
pub struct SessionBar {
    pub open: bool,
    pub pos_ms: u64,
    pub dur_ms: u64,
    pub playing: bool,
    pub replaying: bool,
    pub approx: bool,
    pub nudge_ms: i64,
    pub rect: Rect,
    pub track_rect: Rect,
    pub time_rect: Rect,
    pub progress_rect: Rect,
    pub hits: HitList,
    pub press: Press,
    pub pressed: Hit,
    pub has_pressed: bool,
    /// The bar's top in ten-thousandths of the screen height, when the owner moved it; None: at the bottom.
    pub top_10k: Option<u16>,
    /// A held finger is moving the bar.
    pub moving: bool,
    /// Where the finger took hold, below the bar's top (px).
    pub grab_dy: f32,
    /// Where the bar was when the drag began, and every place a fast frame drew it since.
    pub move_trail: Rect,
    pub last_move_paint: u32,
}

/// The `top_10k` that puts the bar's top at `top` px on a screen `h` px tall (rounded, so a place
/// read back lands on the same pixel).
pub fn bar_top_10k(top: f32, h: i32) -> u16 {
    ((top.max(0.0) as f64 * 10_000.0 / h.max(1) as f64).round() as i64).clamp(0, 10_000) as u16
}

fn format_mm_ss(ms: u64) -> String {
    let total_s = ms / 1000;
    format!("{:02}:{:02}", total_s / 60, total_s % 60)
}

/// Formats a non-zero alignment nudge in tenths of a second (e.g. `+1.5 s`, `−0.5 s`).
/// Returns `None` when `nudge_ms == 0`.
pub fn format_nudge(nudge_ms: i64) -> Option<String> {
    if nudge_ms == 0 {
        return None;
    }
    let sign = if nudge_ms > 0 { "+" } else { "\u{2212}" };
    let abs_tenths = (nudge_ms.unsigned_abs() + 50) / 100;
    let whole = abs_tenths / 10;
    let frac = abs_tenths % 10;
    Some(format!("{sign}{whole}.{frac} s"))
}

/// Formats the player bar clock (`mm:ss / mm:ss`), appending the signed nudge when non-zero.
pub fn bar_time_text(pos_ms: u64, dur_ms: u64, nudge_ms: i64) -> String {
    match format_nudge(nudge_ms) {
        Some(n) => format!("{} / {}  {n}", format_mm_ss(pos_ms), format_mm_ss(dur_ms)),
        None => format!("{} / {}", format_mm_ss(pos_ms), format_mm_ss(dur_ms)),
    }
}

fn play_label(playing: bool) -> &'static str {
    if playing {
        // TRANSLATORS: player bar button (about 180 px at 34 px in caps): pauses session audio playback.
        tr("Pause")
    } else {
        // TRANSLATORS: player bar button (about 180 px at 34 px in caps): starts or resumes session audio playback.
        tr("Play")
    }
}

fn replay_label() -> &'static str {
    // TRANSLATORS: player bar button (about 300 px at 34 px in caps): opens animated ink replay alongside the audio.
    tr("Replay ink")
}

fn nudge_minus_label() -> &'static str {
    // TRANSLATORS: player bar button (about 210 px at 34 px in caps): shifts ink-to-audio alignment earlier by 500 ms.
    tr("Nudge -")
}

fn approx_label() -> &'static str {
    // TRANSLATORS: small label beside the player bar clock (about 260 px at 34 px): tells the owner the audio lineup is approximate.
    tr("approximate")
}

/// Computes the player bar's screen rect, track rect, progress refresh rect, and >= 9 mm button hit boxes.
pub fn bar_layout(bar: &mut SessionBar, w: i32, h: i32, dpi: f32) {
    let dpi = dpi.max(72.0);
    let pad = mm_to_px(2.4, dpi).round() as i32;
    let gap = mm_to_px(1.4, dpi).round() as i32;
    let track_h = mm_to_px(9.5, dpi).ceil() as i32;
    let btn_h = mm_to_px(10.0, dpi).ceil() as i32;
    let bar_h = pad + track_h + gap + btn_h + pad;
    let margin = mm_to_px(2.0, dpi).round() as i32;

    let lowest = (h - bar_h - margin).max(0);
    let top = bar.top_10k.map_or(lowest, |p| ((h as f64 * p as f64 / 10_000.0).round() as i32).clamp(margin.min(lowest), lowest));
    bar.rect = Rect {
        x: margin,
        y: top,
        w: (w - 2 * margin).max(100),
        h: bar_h,
    };

    let inn_x = bar.rect.x + pad;
    let inn_w = (bar.rect.w - 2 * pad).max(100);
    let row1_y = bar.rect.y + pad;

    let ss = ui_small_size();
    let sample_time = "000:00 / 000:00  +10.0 s";
    let cur_time = bar_time_text(bar.pos_ms, bar.dur_ms, bar.nudge_ms);
    let approx_w = font_measure(FontFace::Regular, ss, approx_label());
    let need_w = font_measure(FontFace::Bold, ss, sample_time)
        .max(font_measure(FontFace::Bold, ss, &cur_time))
        .max(approx_w);
    let time_w = (need_w + mm_to_px(2.0, dpi).round() as i32)
        .min(inn_w * 42 / 100);
    let track_w = (inn_w - time_w - gap).max(mm_to_px(16.0, dpi).round() as i32);
    bar.track_rect = Rect { x: inn_x, y: row1_y, w: track_w, h: track_h };
    bar.time_rect = Rect { x: inn_x + track_w + gap, y: row1_y, w: (inn_w - track_w - gap).max(1), h: track_h };

    // Progress refresh covers the playhead knob at 0%/100%, the rail, and the time label, excluding row 2 buttons.
    let knob_pad = mm_to_px(2.0, dpi).max(8.0).ceil() as i32 + 2;
    let prog_x0 = (bar.track_rect.x - knob_pad).max(bar.rect.x);
    let prog_x1 = (bar.time_rect.x + bar.time_rect.w).min(bar.rect.x + bar.rect.w);
    bar.progress_rect = Rect {
        x: prog_x0,
        y: bar.track_rect.y,
        w: (prog_x1 - prog_x0).max(0),
        h: bar.track_rect.h,
    };

    let row2_y = row1_y + track_h + gap;
    let min_w = mm_to_px(9.5, dpi).ceil() as i32;
    let toggle_need = ui_button_need_w(btn_h, IconKind::None, play_label(false), ButtonStyle::Primary)
        .max(ui_button_need_w(btn_h, IconKind::None, play_label(true), ButtonStyle::Primary))
        .max(min_w);
    let specs: [(i32, i32); 7] = [
        (SB_BACK10, ui_button_need_w(btn_h, IconKind::Prev, "10", ButtonStyle::Plain).max(min_w)),
        (SB_TOGGLE, toggle_need),
        (SB_FWD10, ui_button_need_w(btn_h, IconKind::Next, "10", ButtonStyle::Plain).max(min_w)),
        (SB_REPLAY, ui_button_need_w(btn_h, IconKind::None, replay_label(), ButtonStyle::Plain).max(min_w)),
        (SB_NUDGE_MINUS, ui_button_need_w(btn_h, IconKind::None, nudge_minus_label(), ButtonStyle::Plain).max(min_w)),
        (SB_NUDGE_PLUS, min_w),
        (SB_CLOSE, min_w),
    ];

    let total_gaps = 6 * gap;
    let avail_w = (inn_w - total_gaps).max(7);
    let sum_need: i32 = specs.iter().map(|&(_, bw)| bw).sum();
    let mut widths = [0i32; 7];
    if sum_need <= avail_w {
        for (i, &(_, bw)) in specs.iter().enumerate() {
            widths[i] = bw;
        }
        let extra = avail_w - sum_need;
        // Give extra horizontal breathing room to Play/Pause and Replay ink.
        widths[1] += extra / 2;
        widths[3] += extra - extra / 2;
    } else {
        let mut used = 0;
        for (i, &(_, bw)) in specs.iter().enumerate() {
            let scaled = (bw as i64 * avail_w as i64 / sum_need.max(1) as i64).max(1) as i32;
            widths[i] = scaled;
            used += scaled;
        }
        widths[3] = (widths[3] + avail_w - used).max(1);
    }

    hits_clear(&mut bar.hits);
    // Allow taps right at the left/right edges of the track by padding the hit box slightly.
    let track_slop = mm_to_px(1.2, dpi).round() as i32;
    let track_hit = Rect {
        x: (bar.track_rect.x - track_slop).max(bar.rect.x),
        y: bar.track_rect.y,
        w: (bar.track_rect.w + 2 * track_slop).min(bar.time_rect.x - (bar.track_rect.x - track_slop).max(bar.rect.x)),
        h: bar.track_rect.h,
    };
    hits_add(&mut bar.hits, track_hit, SB_TRACK, 0);

    let mut cx = inn_x;
    for (i, &(id, _)) in specs.iter().enumerate() {
        let r = Rect { x: cx, y: row2_y, w: widths[i], h: btn_h };
        hits_add(&mut bar.hits, r, id, 0);
        cx += widths[i] + gap;
    }
}

/// Screen rect covering only the position track (with knob clearance) and time label for 1 Hz progress refreshes.
pub fn bar_progress_rect(bar: &SessionBar) -> Rect {
    if !rect_is_empty(bar.progress_rect) {
        return bar.progress_rect;
    }
    let u = rect_union(bar.track_rect, bar.time_rect);
    if !rect_is_empty(u) { u } else { bar.rect }
}

/// Draws `bar` into `a.screen`, clipped to `r`.
pub fn bar_draw_into(bar: &mut SessionBar, a: &mut App, r: Rect) {
    if !bar.open {
        return;
    }
    bar_layout(bar, a.w, a.h, a.dpi);
    a.toast_floor = bar.rect.y;
    if !rect_overlaps(r, bar.rect) {
        return;
    }

    let dpi = a.dpi.max(72.0);
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, rect_intersect(r, clip));

    let rad = mm_to_px(2.0, dpi).round() as i32;
    let border = mm_to_px(0.5, dpi).round().max(3.0) as i32;
    ui_frame(&mut a.screen, bar.rect, rad, 255, true, 0);
    ui_frame(&mut a.screen, bar.rect, rad, 0, false, border);

    // Position track + progress fill + playhead knob.
    let tr = bar.track_rect;
    let line_h = mm_to_px(1.2, dpi).round().max(6.0) as i32;
    let line_y = tr.y + (tr.h - line_h) / 2;
    let rail = Rect { x: tr.x, y: line_y, w: tr.w, h: line_h };
    ui_frame(&mut a.screen, rail, line_h / 2, 235, true, 0);
    ui_frame(&mut a.screen, rail, line_h / 2, 0, false, mm_to_px(0.25, dpi).round().max(2.0) as i32);

    let frac = if bar.dur_ms > 0 {
        (bar.pos_ms.min(bar.dur_ms) as f64 / bar.dur_ms as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill_w = (tr.w as f64 * frac).round() as i32;
    if fill_w > 0 {
        let filled = Rect { x: tr.x, y: line_y, w: fill_w.min(tr.w), h: line_h };
        ui_frame(&mut a.screen, filled, line_h / 2, 0, true, 0);
    }
    let knob_r = mm_to_px(2.0, dpi).max(8.0);
    let knob_x = (tr.x as f32 + tr.w as f32 * frac as f32).clamp(tr.x as f32, (tr.x + tr.w) as f32);
    let knob_y = tr.y as f32 + tr.h as f32 * 0.5;
    canvas_disc_aa(&mut a.screen, knob_x, knob_y, knob_r, 0, 1.0);
    canvas_disc_aa(&mut a.screen, knob_x, knob_y, (knob_r * 0.45).max(3.0), 255, 1.0);

    // Time text (`mm:ss / mm:ss` + optional nudge) + optional `approximate` label.
    let time_str = bar_time_text(bar.pos_ms, bar.dur_ms, bar.nudge_ms);
    let ss = ui_small_size();
    if bar.approx {
        let top_r = Rect { x: bar.time_rect.x, y: bar.time_rect.y, w: bar.time_rect.w, h: bar.time_rect.h / 2 };
        let bot_r = Rect {
            x: bar.time_rect.x,
            y: bar.time_rect.y + bar.time_rect.h / 2,
            w: bar.time_rect.w,
            h: bar.time_rect.h - bar.time_rect.h / 2,
        };
        font_draw_centered(&mut a.screen, FontFace::Bold, ss, top_r, &time_str, 0);
        font_draw_centered(&mut a.screen, FontFace::Regular, ss * 0.85, bot_r, approx_label(), 60);
    } else {
        font_draw_centered(&mut a.screen, FontFace::Bold, ss, bar.time_rect, &time_str, 0);
    }

    // Control buttons (skipped when a partial progress refresh does not touch row 2).
    for h in &bar.hits.h {
        if h.id == SB_TRACK || !rect_overlaps(a.screen.clip, h.r) {
            continue;
        }
        let is_pressed = bar.has_pressed && bar.pressed.id == h.id;
        let base_style = if h.id == SB_TOGGLE { ButtonStyle::Primary } else if h.id == SB_REPLAY && bar.replaying { ButtonStyle::Selected } else { ButtonStyle::Plain };
        let style = if is_pressed { ButtonStyle::Selected } else { base_style };
        match h.id {
            SB_BACK10 => ui_button(&mut a.screen, h.r, IconKind::Prev, "10", style),
            SB_TOGGLE => ui_button(&mut a.screen, h.r, IconKind::None, play_label(bar.playing), style),
            SB_FWD10 => ui_button(&mut a.screen, h.r, IconKind::Next, "10", style),
            SB_REPLAY => ui_button(&mut a.screen, h.r, IconKind::None, replay_label(), style),
            SB_NUDGE_MINUS => ui_button(&mut a.screen, h.r, IconKind::None, nudge_minus_label(), style),
            SB_NUDGE_PLUS => ui_button(&mut a.screen, h.r, IconKind::Plus, "", style),
            SB_CLOSE => ui_button(&mut a.screen, h.r, IconKind::Close, "", style),
            _ => {}
        }
    }

    a.screen.clip = clip;
}

/// Maps a screen x coordinate on the position track to an audio timestamp in `[0, bar.dur_ms]`.
pub fn track_ms_at_x(bar: &SessionBar, x: f32) -> u64 {
    if bar.dur_ms == 0 || bar.track_rect.w <= 0 {
        return 0;
    }
    let frac = ((x - bar.track_rect.x as f32) as f64 / bar.track_rect.w as f64).clamp(0.0, 1.0);
    (frac * bar.dur_ms as f64).round().clamp(0.0, bar.dur_ms as f64) as u64
}

/// Handles pointer phases (`0` down, `1` move, `2` lift/cancel) on the player bar.
pub fn bar_pointer(bar: &mut SessionBar, ph: i32, ev: &InEvent, dirty: &mut Rect) -> SbResult {
    *dirty = RECT_EMPTY;
    if !bar.open {
        return SbResult::None;
    }
    match ph {
        0 => {
            press_begin(&mut bar.press, ev.x, ev.y, ev.t_ms);
            bar.moving = false;
            bar.grab_dy = ev.y - bar.rect.y as f32;
            bar.move_trail = bar.rect;
            if let Some(hit) = hits_find(&bar.hits, ev.x, ev.y).copied() {
                bar.pressed = hit;
                bar.has_pressed = true;
                if hit.id != SB_TRACK {
                    *dirty = hit.r;
                }
            } else {
                bar.has_pressed = false;
            }
            SbResult::None
        }
        1 => {
            let was_moved = bar.press.moved;
            press_move(&mut bar.press, ev.x, ev.y);
            // A finger that rested BAR_HOLD_MS before it left its spot takes the bar along; one that
            // moved at once is a tap gone astray, as before.
            if !bar.moving && bar.press.down && !was_moved && bar.press.moved
                && ev.t_ms.wrapping_sub(bar.press.t0) >= BAR_HOLD_MS && !touch_cancelled(ev)
            {
                bar.moving = true;
                bar.has_pressed = false;
                bar.last_move_paint = 0;
            }
            if bar.moving && ev.t_ms.wrapping_sub(bar.last_move_paint) > BAR_MOVE_STEP_MS {
                bar.last_move_paint = ev.t_ms;
                return SbResult::Moving;
            }
            SbResult::None
        }
        2 => {
            if bar.moving {
                bar.moving = false;
                bar.press.down = false;
                // (a cancel's place is off the screen: the bar stays where it was last drawn)
                if !touch_cancelled(ev) {
                    bar.press.y = ev.y;
                }
                return SbResult::Moved;
            }
            if !bar.has_pressed {
                return SbResult::None;
            }
            let hit = bar.pressed;
            bar.has_pressed = false;
            if hit.id != SB_TRACK {
                *dirty = hit.r;
            }
            if touch_cancelled(ev) {
                return SbResult::None;
            }
            if hit.id == SB_TRACK {
                let inside = rect_contains(hit.r, ev.x as i32, ev.y as i32) || press_is_tap(&bar.press, hit.r);
                if inside {
                    *dirty = bar_progress_rect(bar);
                    return SbResult::Seek(track_ms_at_x(bar, ev.x));
                }
                return SbResult::None;
            }
            if !press_is_tap(&bar.press, hit.r) {
                return SbResult::None;
            }
            match hit.id {
                SB_BACK10 => SbResult::Seek(bar.pos_ms.saturating_sub(JUMP_STEP_MS)),
                SB_TOGGLE => SbResult::Toggle,
                SB_FWD10 => SbResult::Seek(bar.pos_ms.saturating_add(JUMP_STEP_MS).min(bar.dur_ms)),
                SB_REPLAY => SbResult::Replay,
                SB_NUDGE_MINUS => SbResult::Nudge(-NUDGE_STEP_MS),
                SB_NUDGE_PLUS => SbResult::Nudge(NUDGE_STEP_MS),
                SB_CLOSE => SbResult::Close,
                _ => SbResult::None,
            }
        }
        _ => SbResult::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_seek_maps_to_audio_ms() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut bar = SessionBar { open: true, pos_ms: 30_000, dur_ms: 120_000, ..Default::default() };
        bar_layout(&mut bar, 1860, 2480, 300.0);

        let min_target = mm_to_px(9.0, 300.0).floor() as i32;
        assert!(!bar.hits.h.is_empty(), "bar must register hit targets");
        for h in &bar.hits.h {
            assert!(h.r.h >= min_target, "hit {} height {} < 9 mm ({})", h.id, h.r.h, min_target);
        }

        let prog = bar_progress_rect(&bar);
        assert!(rect_overlaps(prog, bar.track_rect) && rect_overlaps(prog, bar.time_rect));
        assert!(prog.h < bar.rect.h);
        for h in &bar.hits.h {
            if h.id != SB_TRACK {
                assert!(!rect_overlaps(prog, h.r), "progress_rect should not overlap button {}", h.id);
            }
        }

        let tap_bar = |bar: &mut SessionBar, x: f32, y: f32| -> SbResult {
            let mut d = RECT_EMPTY;
            let down = InEvent { type_: InType::TouchDown, x, y, t_ms: 100, ..Default::default() };
            let up = InEvent { type_: InType::TouchUp, x, y, t_ms: 130, ..Default::default() };
            let r0 = bar_pointer(bar, 0, &down, &mut d);
            assert_eq!(r0, SbResult::None);
            bar_pointer(bar, 2, &up, &mut d)
        };

        // Tap position bar at 0%, 25%, 50%, 75%, 100%.
        let tr = bar.track_rect;
        assert!(tr.w > 100, "track_rect must have positive width: {tr:?}");
        let ty = tr.y as f32 + tr.h as f32 * 0.5;
        for (frac, expected) in [(0.0f32, 0u64), (0.25, 30_000), (0.5, 60_000), (0.75, 90_000), (1.0, 120_000)] {
            let tx = tr.x as f32 + tr.w as f32 * frac;
            let res = tap_bar(&mut bar, tx, ty);
            match res {
                SbResult::Seek(ms) => {
                    assert!(ms.abs_diff(expected) <= 500, "frac {frac}: got {ms}, expected ~{expected}");
                }
                other => panic!("expected Seek for frac {frac}, got {other:?}"),
            }
        }

        // Check button actions too.
        let hit_center = |bar: &SessionBar, id: i32| -> (f32, f32) {
            let h = bar.hits.h.iter().find(|h| h.id == id).expect("missing hit id");
            (h.r.x as f32 + h.r.w as f32 * 0.5, h.r.y as f32 + h.r.h as f32 * 0.5)
        };
        let (x, y) = hit_center(&bar, SB_BACK10);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Seek(20_000));
        let (x, y) = hit_center(&bar, SB_FWD10);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Seek(40_000));
        let (x, y) = hit_center(&bar, SB_TOGGLE);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Toggle);
        let (x, y) = hit_center(&bar, SB_REPLAY);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Replay);
        let (x, y) = hit_center(&bar, SB_NUDGE_MINUS);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Nudge(-NUDGE_STEP_MS));
        let (x, y) = hit_center(&bar, SB_NUDGE_PLUS);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Nudge(NUDGE_STEP_MS));
        let (x, y) = hit_center(&bar, SB_CLOSE);
        assert_eq!(tap_bar(&mut bar, x, y), SbResult::Close);
    }

    #[test]
    fn nudge_amount_changes_clock_rendering() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (w, h) = (1860, 2480);
        let mut a0 = App { w, h, dpi: 300.0, ..Default::default() };
        assert_eq!(canvas_init(&mut a0.screen, w, h), 0);
        canvas_fill(&mut a0.screen, Rect { x: 0, y: 0, w, h }, 255);
        let mut bar0 = SessionBar { open: true, pos_ms: 462_000, dur_ms: 1_390_000, nudge_ms: 0, ..Default::default() };
        bar_draw_into(&mut bar0, &mut a0, Rect { x: 0, y: 0, w, h });

        let mut a1 = App { w, h, dpi: 300.0, ..Default::default() };
        assert_eq!(canvas_init(&mut a1.screen, w, h), 0);
        canvas_fill(&mut a1.screen, Rect { x: 0, y: 0, w, h }, 255);
        let mut bar1 = SessionBar { open: true, pos_ms: 462_000, dur_ms: 1_390_000, nudge_ms: 1_500, ..Default::default() };
        bar_draw_into(&mut bar1, &mut a1, Rect { x: 0, y: 0, w, h });

        let r = rect_union(bar0.time_rect, bar1.time_rect);
        let mut diffs = 0usize;
        for y in r.y..(r.y + r.h) {
            for x in r.x..(r.x + r.w) {
                let i = (y * w + x) as usize;
                if a0.screen.px[i] != a1.screen.px[i] {
                    diffs += 1;
                }
            }
        }
        assert!(diffs > 0, "time label area must visually change when nudge_ms is non-zero");
        assert_eq!(bar_time_text(462_000, 1_390_000, 0), "07:42 / 23:10");
        assert_eq!(bar_time_text(462_000, 1_390_000, 1_500), "07:42 / 23:10  +1.5 s");
        assert_eq!(bar_time_text(462_000, 1_390_000, -500), "07:42 / 23:10  \u{2212}0.5 s");
    }
}

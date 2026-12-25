//! In-app UI for ink + audio sessions (fork: Sessions).
//!
//! Part A: session toggle action & toasts, top-left status pill, page speaker badge, bottom audio
//! player bar (`SbResult`, `bar_draw`, `bar_pointer`), audio event polling & earbuds check, nudge
//! persistence to `<sid>.ini`, and tap-on-ink seek with 3 s lead.
//!
//! Part B will wire `SbResult::Replay` to the non-destructive replay overlay.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::audio::{
    audio_arm, audio_available, audio_disarm, audio_events, audio_headphones, audio_headphones_query,
    audio_play_stream, audio_stop, AudioEvent, AudioFail,
};
use crate::editor::{
    ed, session_bar_blocked, session_coach_top_right, session_open_ctx, session_page_to_screen,
    session_redraw, session_screen_to_page, session_with_open_page, Owner,
};
use crate::prelude::*;
use crate::session::{
    session_active, session_ini_read, session_ini_write, session_start, session_stop, sessions_dir,
    SessionIni,
};
use crate::session_align::audio_pos_ms;
use crate::session_log::log_decode;
use crate::session_replay::{ink_time_at, replay_load, Replay};

/// Lead subtracted when tapping ink to jump audio (ms).
pub const SEEK_LEAD_MS: u64 = 3_000;
/// Nudge step saved to `<sid>.ini`'s `nudge_ms` (ms).
pub const NUDGE_STEP_MS: i64 = 500;
/// Back / forward jump step on the player bar (ms).
pub const JUMP_STEP_MS: u64 = 10_000;

/// Speaker badge dimensions and placement (page mm).
const BADGE_MM: f32 = 9.0;
const BADGE_TOP_MM: f32 = 8.0;
const BADGE_MARGIN_MM: f32 = 4.0;
const BADGE_GAP_MM: f32 = 2.0;
/// Tap-to-seek ink hit radius (page mm).
const INK_TAP_RADIUS_MM: f32 = 3.0;

// Player bar hit ids.
pub(crate) const SB_BACK10: i32 = 1;
pub(crate) const SB_TOGGLE: i32 = 2;
pub(crate) const SB_FWD10: i32 = 3;
pub(crate) const SB_TRACK: i32 = 4;
pub(crate) const SB_REPLAY: i32 = 5;
pub(crate) const SB_NUDGE_MINUS: i32 = 6;
pub(crate) const SB_NUDGE_PLUS: i32 = 7;
pub(crate) const SB_CLOSE: i32 = 8;

/// Monotonic tag generator for audio playback commands (high offset to stay clear of Anki tags).
static AUDIO_TAG: AtomicU64 = AtomicU64::new(100_000);

fn next_audio_tag() -> u64 {
    AUDIO_TAG.fetch_add(1, Ordering::Relaxed)
}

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
}

/// Pure layout and pointer state of the bottom audio player bar.
#[derive(Clone, Debug, Default)]
pub struct SessionBar {
    pub open: bool,
    pub pos_ms: u64,
    pub dur_ms: u64,
    pub playing: bool,
    pub approx: bool,
    pub nudge_ms: i64,
    pub rect: Rect,
    pub track_rect: Rect,
    pub time_rect: Rect,
    pub hits: HitList,
    pub press: Press,
    pub pressed: Hit,
    pub has_pressed: bool,
}

#[derive(Debug)]
struct ActivePlayback {
    sid: String,
    nb_id: String,
    ini_path: PathBuf,
    ini: SessionIni,
    audio_path: PathBuf,
    replay: Replay,
    avail: bool,
    hp: Option<bool>,
    asking: bool,
    armed: bool,
    hp_toasted: bool,
    failed_toasted: bool,
    playing_tag: Option<u64>,
    pending_from_ms: Option<u64>,
}

#[derive(Default)]
struct UiState {
    pill_shown: Option<(String, u32, Rect)>,
    bar: SessionBar,
    active: Option<ActivePlayback>,
}

thread_local! {
    static UI: RefCell<UiState> = RefCell::new(UiState::default());
}

// ---- action & status pill ----

/// Toggles an ink session for the open notebook: starts one if idle, or stops the running one.
pub fn session_action(a: &mut App) {
    if let Some(info) = session_active() {
        let mins = (info.elapsed_ms / 60_000) as i32;
        let old_rect = UI.with(|c| c.borrow_mut().pill_shown.take().map(|(_, _, r)| r));
        session_stop();
        if let Some(pr) = old_rect {
            session_redraw(a, pr, RefreshMode::Ui);
        }
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): an ink session just stopped; %d is its length in whole minutes.
        let msg = cformat!(tr("Session stopped (%d min)."), mins);
        app_toast(a, &msg, 4000);
        return;
    }

    let started = session_with_open_page(a, |nb_id, pid, page| session_start(nb_id, pid, page));
    match started {
        Some(Ok(info)) => {
            if let Some(pr) = compute_pill_rect(a, 0) {
                UI.with(|c| c.borrow_mut().pill_shown = Some((info.nb_id, 0, pr)));
                session_redraw(a, pr, RefreshMode::Ui);
            }
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): an ink session just started recording timestamps; reminds the owner to start their phone's audio recorder too.
            app_toast(a, tr("Session started. Start your phone's recorder too."), 4000);
        }
        Some(Err(why)) => {
            qlog!("session_ui: could not start session: %s", format!("{why:?}").as_str());
        }
        None => {}
    }
}

fn pill_label(mins: u32) -> String {
    // TRANSLATORS: a small status pill at the top-left of the page (about 420 px at 34 px in bold): an ink session is recording; %d is its elapsed time in whole minutes.
    cformat!(tr("Session %d min"), mins as i32)
}

fn compute_pill_rect(a: &App, mins: u32) -> Option<Rect> {
    let (nb_id, _, _, _, _) = session_open_ctx(a)?;
    let info = session_active()?;
    if info.nb_id != nb_id {
        return None;
    }
    let dpi = a.dpi.max(72.0);
    let top = if status_bar_visible(a) { crate::globalui::gui_status_h() } else { 0 };
    let x = mm_to_px(3.0, dpi).round() as i32;
    let y = top + mm_to_px(2.0, dpi).round() as i32;
    let h = mm_to_px(5.5, dpi).round().max(32.0) as i32;
    let pad_x = mm_to_px(2.2, dpi).round() as i32;
    let dot_r = mm_to_px(1.1, dpi).max(4.0);
    let dot_gap = mm_to_px(1.6, dpi).round() as i32;
    let text = pill_label(mins);
    let tw = font_measure(FontFace::Bold, ui_small_size(), &text);
    let need_w = pad_x + (dot_r * 2.0).ceil() as i32 + dot_gap + tw + pad_x;
    let max_w = (a.w - x - pad_x).max(h);
    let w = need_w.clamp(mm_to_px(16.0, dpi).round() as i32, max_w);
    Some(Rect { x, y, w, h })
}

/// Paints the top-left `● Session %d min` pill over the page while a session is recording.
pub fn pill_paint(a: &mut App, r: Rect) {
    let Some((nb_id, _, _, _, _)) = session_open_ctx(a) else { return };
    let Some(info) = session_active() else { return };
    if info.nb_id != nb_id {
        return;
    }
    let mins = (info.elapsed_ms / 60_000) as u32;
    let Some(pr) = compute_pill_rect(a, mins) else { return };
    UI.with(|c| c.borrow_mut().pill_shown = Some((nb_id, mins, pr)));
    if !rect_overlaps(r, pr) {
        return;
    }

    let dpi = a.dpi.max(72.0);
    let pad_x = mm_to_px(2.2, dpi).round() as i32;
    let dot_r = mm_to_px(1.1, dpi).max(4.0);
    let dot_gap = mm_to_px(1.6, dpi).round() as i32;
    let border = mm_to_px(0.35, dpi).round().max(2.0) as i32;
    let text = pill_label(mins);

    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, rect_intersect(r, clip));
    ui_frame(&mut a.screen, pr, pr.h / 2, 255, true, 0);
    ui_frame(&mut a.screen, pr, pr.h / 2, 0, false, border);
    let cx = pr.x as f32 + pad_x as f32 + dot_r;
    let cy = pr.y as f32 + pr.h as f32 * 0.5;
    canvas_disc_aa(&mut a.screen, cx, cy, dot_r, 0, 1.0);
    let tx = pr.x + pad_x + (dot_r * 2.0).ceil() as i32 + dot_gap;
    let text_r = Rect { x: tx, y: pr.y, w: (pr.x + pr.w - pad_x - tx).max(1), h: pr.h };
    font_draw_left_name(&mut a.screen, FontFace::Bold, ui_small_size(), text_r, &text, 0);
    a.screen.clip = clip;
}

// ---- speaker badge ----

fn session_with_audio_for_page(nb_id: &str, pid: u32) -> Option<(String, PathBuf, SessionIni)> {
    let dir = sessions_dir(nb_id);
    if dir.as_os_str().is_empty() {
        return None;
    }
    let entries = fs::read_dir(&dir).ok()?;
    let mut best: Option<(String, PathBuf, SessionIni)> = None;
    for ent in entries.flatten() {
        let path = ent.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ini") {
            continue;
        }
        let Some(sid) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if sid.is_empty() || sid.starts_with('.') {
            continue;
        }
        let Some(ini) = session_ini_read(&path) else { continue };
        if !ini.audio.as_deref().is_some_and(|s| !s.is_empty()) {
            continue;
        }
        if !ini.pages.contains(&pid) {
            continue;
        }
        let take = match &best {
            None => true,
            Some((b_sid, _, b_ini)) => (ini.start_real_ms, sid) > (b_ini.start_real_ms, b_sid.as_str()),
        };
        if take {
            best = Some((sid.to_string(), path, ini));
        }
    }
    best
}

fn page_badge_rect(a: &App) -> Option<(Rect, String, PathBuf, SessionIni)> {
    let (nb_id, pid, pw, ph, _) = session_open_ctx(a)?;
    let (sid, ini_path, ini) = session_with_audio_for_page(&nb_id, pid)?;
    let dpi = a.dpi.max(72.0);
    let d = (mm_to_px(BADGE_MM, dpi).round() as i32).max(1);
    let margin = mm_to_px(BADGE_MARGIN_MM, dpi).round() as i32;
    let gap = mm_to_px(BADGE_GAP_MM, dpi).round() as i32;
    let y = mm_to_px(BADGE_TOP_MM, dpi).round() as i32;
    let coach_right = session_coach_top_right(a, pid, y + d + gap);
    let mut x = if coach_right > 0 { coach_right + gap } else { margin };
    if let Some(pill_sr) = pill_rect_for_app(a) {
        let (px_end, _) = session_screen_to_page(a, (pill_sr.x + pill_sr.w) as f32, pill_sr.y as f32);
        x = x.max(px_end.ceil() as i32 + gap);
    }
    let x = x.min((pw - d - margin).max(0)).max(0);
    let y = y.min((ph - d).max(0)).max(0);
    Some((Rect { x, y, w: d, h: d }, sid, ini_path, ini))
}

fn draw_speaker_icon(c: &mut Canvas, sr: Rect) {
    let side = sr.w.min(sr.h).max(1);
    let ring = (side / 12).max(2);
    let rad = (side / 8).max(2);
    ui_frame(c, sr, rad, 255, true, 0);
    ui_frame(c, sr, rad, 0, false, ring);

    // Speaker body (small solid box on left) + expanding trapezoid cone + two sound wave arcs.
    let bx0 = sr.x + side * 18 / 100;
    let bx1 = sr.x + side * 34 / 100;
    let by0 = sr.y + side * 38 / 100;
    let by1 = sr.y + side * 62 / 100;
    canvas_fill(c, Rect { x: bx0, y: by0, w: (bx1 - bx0).max(1), h: (by1 - by0).max(1) }, 0);

    let cx1 = sr.x + side * 56 / 100;
    let cy0 = sr.y + side * 22 / 100;
    let cy1 = sr.y + side * 78 / 100;
    let span = (cx1 - bx1).max(1);
    for dx in 0..=span {
        let top = by0 + (cy0 - by0) * dx / span;
        let bot = by1 + (cy1 - by1) * dx / span;
        canvas_vline(c, bx1 + dx, top, bot, 1, 0);
    }

    let origin_x = (sr.x + side * 56 / 100) as f32;
    let origin_y = (sr.y + side / 2) as f32;
    let stroke_w = ((side as f32) * 0.055).max(2.0);
    for radius_frac in [0.16f32, 0.28f32] {
        let rad_px = side as f32 * radius_frac;
        let steps = 6;
        let a0 = -0.68f32;
        let a1 = 0.68f32;
        for i in 0..steps {
            let t0 = a0 + (a1 - a0) * (i as f32 / steps as f32);
            let t1 = a0 + (a1 - a0) * ((i + 1) as f32 / steps as f32);
            canvas_line_aa(
                c,
                origin_x + rad_px * t0.cos(),
                origin_y + rad_px * t0.sin(),
                origin_x + rad_px * t1.cos(),
                origin_y + rad_px * t1.sin(),
                stroke_w,
                0,
            );
        }
    }
}

/// Paints the 9 mm square speaker badge on the open page when any session with `audio=` covers it.
pub fn badges_paint(a: &mut App, r: Rect) {
    let Some((_, _, pw, ph, _)) = session_open_ctx(a) else { return };
    let Some((pr, _, _, _)) = page_badge_rect(a) else { return };
    let sr = session_page_to_screen(a, pr);
    let page_clip = session_page_to_screen(a, Rect { x: 0, y: 0, w: pw, h: ph });
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, rect_intersect(r, rect_intersect(clip, page_clip)));
    if rect_overlaps(a.screen.clip, sr) {
        draw_speaker_icon(&mut a.screen, sr);
    }
    a.screen.clip = clip;
}

// ---- player bar layout, draw, pointer ----

fn format_mm_ss(ms: u64) -> String {
    let total_s = ms / 1000;
    format!("{:02}:{:02}", total_s / 60, total_s % 60)
}

fn bar_time_text(pos_ms: u64, dur_ms: u64) -> String {
    format!("{} / {}", format_mm_ss(pos_ms), format_mm_ss(dur_ms))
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

/// Computes the player bar's screen rect, track rect, and ≥ 9 mm button hit boxes.
pub fn bar_layout(bar: &mut SessionBar, w: i32, h: i32, dpi: f32) {
    let dpi = dpi.max(72.0);
    let pad = mm_to_px(2.4, dpi).round() as i32;
    let gap = mm_to_px(1.4, dpi).round() as i32;
    let track_h = mm_to_px(9.5, dpi).ceil() as i32;
    let btn_h = mm_to_px(10.0, dpi).ceil() as i32;
    let bar_h = pad + track_h + gap + btn_h + pad;
    let margin = mm_to_px(2.0, dpi).round() as i32;

    bar.rect = Rect {
        x: margin,
        y: (h - bar_h - margin).max(0),
        w: (w - 2 * margin).max(100),
        h: bar_h,
    };

    let inn_x = bar.rect.x + pad;
    let inn_w = (bar.rect.w - 2 * pad).max(100);
    let row1_y = bar.rect.y + pad;

    let ss = ui_small_size();
    let sample_time = "000:00 / 000:00";
    let approx_w = font_measure(FontFace::Regular, ss, approx_label());
    let time_w = (font_measure(FontFace::Bold, ss, sample_time).max(approx_w) + mm_to_px(2.0, dpi).round() as i32)
        .min(inn_w * 35 / 100);
    let track_w = (inn_w - time_w - gap).max(mm_to_px(16.0, dpi).round() as i32);
    bar.track_rect = Rect { x: inn_x, y: row1_y, w: track_w, h: track_h };
    bar.time_rect = Rect { x: inn_x + track_w + gap, y: row1_y, w: (inn_w - track_w - gap).max(1), h: track_h };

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

fn bar_draw_into(bar: &mut SessionBar, a: &mut App, r: Rect) {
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

    // Time text (`mm:ss / mm:ss`) + optional `approximate` label.
    let time_str = bar_time_text(bar.pos_ms, bar.dur_ms);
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

    // Control buttons.
    for h in &bar.hits.h {
        if h.id == SB_TRACK {
            continue;
        }
        let is_pressed = bar.has_pressed && bar.pressed.id == h.id;
        let base_style = if h.id == SB_TOGGLE { ButtonStyle::Primary } else { ButtonStyle::Plain };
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

/// Draws the bottom session player bar when open.
pub fn bar_draw(a: &mut App, r: Rect) {
    UI.with(|c| {
        let mut st = c.borrow_mut();
        bar_draw_into(&mut st.bar, a, r);
    });
}

fn track_ms_at_x(bar: &SessionBar, x: f32) -> u64 {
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
            press_move(&mut bar.press, ev.x, ev.y);
            SbResult::None
        }
        2 => {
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
                    *dirty = bar.rect;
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

// ---- playback & audio helpers ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioToast {
    NoHeadphones,
    Stopped,
}

fn show_audio_toast(a: &mut App, toast: Option<AudioToast>) {
    match toast {
        Some(AudioToast::NoHeadphones) => {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): no Bluetooth headphones are connected to the Kindle, so session audio has nowhere to go.
            app_toast(a, tr("Connect headphones in the Kindle's Bluetooth settings"), 4000);
        }
        Some(AudioToast::Stopped) => {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the Kindle's sound output failed during session playback; turning Bluetooth off and on in the Kindle's settings usually brings it back.
            app_toast(a, tr("Audio stopped working: try turning Bluetooth off and on"), 4000);
        }
        None => {}
    }
}

impl ActivePlayback {
    fn start_play(&mut self, from_ms: u64, bar: &mut SessionBar) {
        bar.pos_ms = if bar.dur_ms > 0 { from_ms.min(bar.dur_ms) } else { from_ms };
        if !self.avail {
            return;
        }
        if self.hp == Some(true) {
            self.launch_stream(bar.pos_ms, bar);
        } else {
            // Retry headphones check on explicit user play/seek so newly connected earbuds work.
            self.hp = None;
            self.hp_toasted = false;
            self.failed_toasted = false;
            self.pending_from_ms = Some(bar.pos_ms);
            if !self.asking {
                self.asking = true;
                audio_headphones_query();
            }
        }
    }

    fn launch_stream(&mut self, from_ms: u64, bar: &mut SessionBar) {
        if !self.armed {
            audio_arm();
            self.armed = true;
        }
        let tag = next_audio_tag();
        audio_play_stream(&self.audio_path, from_ms, tag);
        self.playing_tag = Some(tag);
        bar.playing = true;
    }

    fn pause(&mut self, bar: &mut SessionBar) {
        self.pending_from_ms = None;
        if self.playing_tag.take().is_some() {
            audio_stop();
        }
        bar.playing = false;
    }

    fn shutdown(&mut self, bar: &mut SessionBar) {
        self.pause(bar);
        if self.avail && self.armed {
            audio_disarm();
        }
        self.armed = false;
        self.asking = false;
    }

    fn poll(&mut self, bar: &mut SessionBar) -> (bool, Option<AudioToast>) {
        if !self.avail {
            return (false, None);
        }
        let mut changed = false;
        let mut toast: Option<AudioToast> = None;

        for ev in audio_events() {
            match ev {
                AudioEvent::Position(tag, ms) if self.playing_tag == Some(tag) => {
                    let clamped = if bar.dur_ms > 0 { ms.min(bar.dur_ms) } else { ms };
                    if bar.pos_ms != clamped {
                        bar.pos_ms = clamped;
                        changed = true;
                    }
                }
                AudioEvent::Finished(tag) if self.playing_tag == Some(tag) => {
                    self.playing_tag = None;
                    bar.playing = false;
                    changed = true;
                }
                AudioEvent::Failed(_, AudioFail::Output) => {
                    self.playing_tag = None;
                    self.armed = false;
                    self.hp = None;
                    self.pending_from_ms = None;
                    if bar.playing {
                        bar.playing = false;
                        changed = true;
                    }
                    if !self.failed_toasted {
                        self.failed_toasted = true;
                        toast = toast.or(Some(AudioToast::Stopped));
                    }
                }
                AudioEvent::Failed(tag, why) => {
                    qlog!(
                        "session_ui: audio stream %s failed: %s",
                        tag.to_string().as_str(),
                        format!("{why:?}").as_str()
                    );
                    if self.playing_tag == Some(tag) {
                        self.playing_tag = None;
                        bar.playing = false;
                        changed = true;
                    }
                }
                AudioEvent::Closed => {
                    self.armed = false;
                }
                AudioEvent::Started(_) | AudioEvent::Finished(_) | AudioEvent::Position(_, _) => {}
            }
        }

        if self.asking {
            if let Some(hp) = audio_headphones() {
                self.asking = false;
                self.hp = Some(hp);
                if !hp {
                    self.pending_from_ms = None;
                    self.armed = false;
                    if bar.playing {
                        bar.playing = false;
                        changed = true;
                    }
                    if !self.hp_toasted {
                        self.hp_toasted = true;
                        toast = toast.or(Some(AudioToast::NoHeadphones));
                    }
                } else if let Some(from_ms) = self.pending_from_ms.take() {
                    self.launch_stream(from_ms, bar);
                    changed = true;
                }
            }
        }

        (changed, toast)
    }
}

fn load_replay(nb_id: &str, sid: &str) -> Replay {
    let log_path = sessions_dir(nb_id).join(format!("{sid}.log"));
    match fs::read(&log_path) {
        Ok(bytes) => {
            let (recs, _) = log_decode(&bytes);
            replay_load(recs)
        }
        Err(_) => replay_load(Vec::new()),
    }
}

fn open_bar(a: &mut App, nb_id: String, sid: String, ini_path: PathBuf, ini: SessionIni) {
    let audio_name = ini.audio.as_deref().unwrap_or("");
    let audio_path = sessions_dir(&nb_id).join(audio_name);
    let replay = load_replay(&nb_id, &sid);
    let avail = audio_available();
    let _ = audio_events();

    let bar_rect = UI.with(|c| {
        let mut st = c.borrow_mut();
        if let Some(mut old) = st.active.take() {
            old.shutdown(&mut st.bar);
        }
        st.bar = SessionBar {
            open: true,
            pos_ms: 0,
            dur_ms: ini.audio_ms,
            playing: false,
            approx: ini.approx,
            nudge_ms: ini.nudge_ms,
            ..Default::default()
        };
        bar_layout(&mut st.bar, a.w, a.h, a.dpi);
        st.active = Some(ActivePlayback {
            sid,
            nb_id,
            ini_path,
            ini,
            audio_path,
            replay,
            avail,
            hp: None,
            asking: false,
            armed: false,
            hp_toasted: false,
            failed_toasted: false,
            playing_tag: None,
            pending_from_ms: None,
        });
        st.bar.rect
    });

    session_redraw(a, bar_rect, RefreshMode::Ui);
}

fn close_bar(a: &mut App) {
    let old_rect = UI.with(|c| {
        let mut st = c.borrow_mut();
        let rect = if st.bar.open { st.bar.rect } else { RECT_EMPTY };
        if let Some(mut act) = st.active.take() {
            act.shutdown(&mut st.bar);
        }
        st.bar = SessionBar::default();
        rect
    });
    if !rect_is_empty(old_rect) {
        session_redraw(a, old_rect, RefreshMode::Ui);
    }
}

fn apply_bar_result(a: &mut App, res: SbResult, dirty: Rect) {
    match res {
        SbResult::None => {
            if !rect_is_empty(dirty) {
                session_redraw(a, dirty, RefreshMode::Ui);
            }
        }
        SbResult::Close => {
            close_bar(a);
        }
        SbResult::Toggle => {
            let rect = UI.with(|c| {
                let mut st = c.borrow_mut();
                let UiState { bar, active, .. } = &mut *st;
                if let Some(act) = active.as_mut() {
                    if bar.playing || act.pending_from_ms.is_some() {
                        act.pause(bar);
                    } else {
                        act.start_play(bar.pos_ms, bar);
                    }
                }
                bar.rect
            });
            session_redraw(a, rect, RefreshMode::Ui);
        }
        SbResult::Seek(target_ms) => {
            let rect = UI.with(|c| {
                let mut st = c.borrow_mut();
                let UiState { bar, active, .. } = &mut *st;
                let clamped = if bar.dur_ms > 0 { target_ms.min(bar.dur_ms) } else { target_ms };
                bar.pos_ms = clamped;
                if let Some(act) = active.as_mut() {
                    if bar.playing || act.pending_from_ms.is_some() {
                        act.start_play(clamped, bar);
                    }
                }
                bar.rect
            });
            session_redraw(a, rect, RefreshMode::Ui);
        }
        SbResult::Nudge(delta_ms) => {
            let rect = UI.with(|c| {
                let mut st = c.borrow_mut();
                let UiState { bar, active, .. } = &mut *st;
                if let Some(act) = active.as_mut() {
                    act.ini.nudge_ms = act.ini.nudge_ms.saturating_add(delta_ms);
                    bar.nudge_ms = act.ini.nudge_ms;
                    if session_ini_write(&act.ini_path, &act.ini).is_err() {
                        qlog!("session_ui: failed to save nudge_ms for %s", act.sid.as_str());
                    }
                }
                bar.rect
            });
            session_redraw(a, rect, RefreshMode::Ui);
        }
        SbResult::Replay => {
            // Part B wires the non-destructive replay overlay here.
            if !rect_is_empty(dirty) {
                session_redraw(a, dirty, RefreshMode::Ui);
            }
        }
    }
}

// ---- editor pointer, tap-to-seek, tick, lifecycle hooks ----

/// Takes pointer-down events landing on the open player bar (`editor_event_in`, `ph == 0`).
pub fn down(a: &mut App, ev: &InEvent) -> bool {
    let (x, y) = (ev.x as i32, ev.y as i32);
    if session_bar_blocked(a, x, y) {
        return false;
    }
    let hit = UI.with(|c| {
        let mut st = c.borrow_mut();
        if !st.bar.open {
            return None;
        }
        bar_layout(&mut st.bar, a.w, a.h, a.dpi);
        if !rect_contains(st.bar.rect, x, y) {
            return None;
        }
        let mut dirty = RECT_EMPTY;
        let _ = bar_pointer(&mut st.bar, 0, ev, &mut dirty);
        Some(dirty)
    });
    let Some(dirty) = hit else { return false };
    ed(a).owner = Owner::Session;
    if !rect_is_empty(dirty) {
        session_redraw(a, dirty, RefreshMode::Ui);
    }
    true
}

/// Handles pointer moves and lifts owned by `Owner::Session` (`owner_pointer`).
pub fn pointer(a: &mut App, ph: i32, ev: &InEvent) {
    let (res, dirty) = UI.with(|c| {
        let mut st = c.borrow_mut();
        let mut d = RECT_EMPTY;
        let r = bar_pointer(&mut st.bar, ph, ev, &mut d);
        (r, d)
    });
    if ph == 2 {
        ed(a).owner = Owner::None;
    }
    apply_bar_result(a, res, dirty);
}

/// Handles finger taps on the page (`link_follow`): speaker badge opens the bar; while the bar is
/// open, tapping near logged ink jumps the audio with `SEEK_LEAD_MS` lead and plays from there.
pub fn follow(a: &mut App, x: f32, y: f32) -> bool {
    let Some((nb_id, pid, _, _, sel_off)) = session_open_ctx(a) else { return false };
    if !sel_off {
        return false;
    }

    // 1. Speaker badge tap opens (or keeps open) the player bar for this page's session.
    if let Some((pr, sid, ini_path, ini)) = page_badge_rect(a) {
        let sr = session_page_to_screen(a, pr);
        let min_hit = mm_to_px(BADGE_MM, a.dpi.max(72.0)).round() as i32;
        let grow = ((min_hit - sr.w.min(sr.h)) / 2).max(0);
        if rect_contains(rect_inflate(sr, grow), x as i32, y as i32) {
            let same_open = UI.with(|c| {
                let st = c.borrow();
                st.bar.open && st.active.as_ref().is_some_and(|act| act.nb_id == nb_id && act.sid == sid)
            });
            if !same_open {
                open_bar(a, nb_id, sid, ini_path, ini);
            }
            return true;
        }
    }

    // 2. While the bar is open, tap on logged ink seeks with SEEK_LEAD_MS lead.
    let (px, py) = session_screen_to_page(a, x, y);
    let radius = mm_to_px(INK_TAP_RADIUS_MM, a.dpi.max(72.0));
    let seek_rect = UI.with(|c| {
        let mut st = c.borrow_mut();
        let UiState { bar, active, .. } = &mut *st;
        if !bar.open {
            return None;
        }
        let act = active.as_mut()?;
        if act.nb_id != nb_id {
            return None;
        }
        let ink_t = ink_time_at(&act.replay, pid, px, py, radius)?;
        let raw_ms = audio_pos_ms(ink_t, act.ini.offset_ms, act.ini.nudge_ms);
        let target_ms = raw_ms.saturating_sub(SEEK_LEAD_MS);
        let clamped = if bar.dur_ms > 0 { target_ms.min(bar.dur_ms) } else { target_ms };
        act.start_play(clamped, bar);
        Some(bar.rect)
    });

    if let Some(rect) = seek_rect {
        session_redraw(a, rect, RefreshMode::Ui);
        return true;
    }
    false
}

/// Per-frame tick (`editor_tick`): refreshes the recording status pill once a minute (or clears it
/// after auto-stop), and polls audio events / headphones status while the player bar is open.
pub fn tick(a: &mut App) {
    // 1. Status pill minute tick / auto-stop clear.
    let pill_redraw = match (session_open_ctx(a), session_active()) {
        (Some((nb_id, _, _, _, _)), Some(info)) if info.nb_id == nb_id => {
            let mins = (info.elapsed_ms / 60_000) as u32;
            let need = UI.with(|c| {
                let st = c.borrow();
                match &st.pill_shown {
                    Some((prev_nb, prev_min, prev_r)) if *prev_nb == nb_id && *prev_min == mins => None,
                    Some((_, _, prev_r)) => Some(Some(*prev_r)),
                    None => Some(None),
                }
            });
            need.and_then(|old_r| {
                let new_r = compute_pill_rect(a, mins)?;
                UI.with(|c| c.borrow_mut().pill_shown = Some((nb_id, mins, new_r)));
                Some(old_r.map_or(new_r, |or| rect_union(or, new_r)))
            })
        }
        _ => UI.with(|c| c.borrow_mut().pill_shown.take().map(|(_, _, r)| r)),
    };
    if let Some(pr) = pill_redraw {
        session_redraw(a, pr, RefreshMode::Ui);
    }

    // 2. Audio events + headphones polling while the player bar is open.
    let (bar_dirty, toast) = UI.with(|c| {
        let mut st = c.borrow_mut();
        let UiState { bar, active, .. } = &mut *st;
        if !bar.open {
            return (RECT_EMPTY, None);
        }
        let Some(act) = active.as_mut() else { return (RECT_EMPTY, None) };
        let (changed, toast) = act.poll(bar);
        (if changed { bar.rect } else { RECT_EMPTY }, toast)
    });
    if !rect_is_empty(bar_dirty) {
        session_redraw(a, bar_dirty, RefreshMode::Ui);
    }
    show_audio_toast(a, toast);
}

/// Called when a notebook closes (`close_notebook`): stops audio, disarms stream, closes the bar.
pub fn on_close() {
    UI.with(|c| {
        let mut st = c.borrow_mut();
        if let Some(mut act) = st.active.take() {
            act.shutdown(&mut st.bar);
        }
        st.bar = SessionBar::default();
        st.pill_shown = None;
    });
}

// ---- test / internal inspection helpers ----

pub(crate) fn pill_rect_for_app(a: &App) -> Option<Rect> {
    let info = session_active()?;
    let mins = (info.elapsed_ms / 60_000) as u32;
    compute_pill_rect(a, mins)
}

#[cfg(test)]
pub(crate) fn badge_rect_for_open_page(a: &App) -> Option<Rect> {
    page_badge_rect(a).map(|(r, _, _, _)| r)
}

#[cfg(test)]
pub(crate) fn bar_is_open() -> bool {
    UI.with(|c| c.borrow().bar.open)
}

#[cfg(test)]
pub(crate) fn bar_pos_ms() -> Option<u64> {
    UI.with(|c| {
        let st = c.borrow();
        st.bar.open.then_some(st.bar.pos_ms)
    })
}

#[cfg(test)]
pub(crate) fn bar_approx() -> Option<bool> {
    UI.with(|c| {
        let st = c.borrow();
        st.bar.open.then_some(st.bar.approx)
    })
}

#[cfg(test)]
pub(crate) fn bar_hit_center(id: i32) -> Option<(f32, f32)> {
    UI.with(|c| {
        let st = c.borrow();
        let h = st.bar.hits.h.iter().find(|h| h.id == id)?;
        Some((h.r.x as f32 + h.r.w as f32 * 0.5, h.r.y as f32 + h.r.h as f32 * 0.5))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{editor_event, editor_free, editor_init, editor_open_notebook, editor_shortcut, session_page_to_screen};
    use crate::session::{
        session_active, session_ini_read, session_ini_write, session_stop, sessions_dir, test_clock_clear,
        test_clock_set, SessionIni,
    };
    use crate::session_log::{rec_encode, stroke_key, Rec, LOG_MAGIC};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Mutex;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    struct Guard {
        _lock: std::sync::MutexGuard<'static, ()>,
        root: PathBuf,
        prev_root: String,
    }

    impl Guard {
        fn new(tag: &str) -> Self {
            let lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            session_stop();
            on_close();
            test_clock_clear();
            let prev_root = store_root();
            let base = std::env::var("GRIMOIRE_TEST_TMP")
                .map(PathBuf::from)
                .unwrap_or_else(|_| std::env::temp_dir());
            let root = base.join(format!("grimoire-session-ui-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            assert_eq!(store_init(root.to_str().unwrap()), 0);
            Self { _lock: lock, root, prev_root }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            session_stop();
            on_close();
            test_clock_clear();
            let _ = fs::remove_dir_all(&self.root);
            if !self.prev_root.is_empty() {
                let _ = store_init(&self.prev_root);
            }
        }
    }

    fn make_app() -> (App, NotebookInfo) {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (w, h) = (1860, 2480);
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Session UI Test", "", PAPER_BLANK, &mut nb), 0);
        assert!(store_add_page(&mut nb, 1, PAPER_BLANK) >= 0);
        assert_eq!(store_save_info(&mut nb), 0);

        let mut a = App { w, h, dpi: 300.0, scr: ScreenId::Editor, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, w, h), 0);
        settings_default(&mut a.settings);
        a.settings.status_on = false;
        crate::globalui::gui_status_shown(false);
        editor_init(&mut a);
        editor_open_notebook(&mut a, nb.id.as_str());
        (a, nb)
    }

    fn has_dark_pixel(c: &Canvas, r: Rect) -> bool {
        let r = rect_intersect(r, Rect { x: 0, y: 0, w: c.w, h: c.h });
        for y in r.y..(r.y + r.h) {
            for x in r.x..(r.x + r.w) {
                let idx = (y * c.w + x) as usize;
                if idx < c.px.len() && c.px[idx] < 200 {
                    return true;
                }
            }
        }
        false
    }

    fn finger_tap(a: &mut App, x: f32, y: f32, t0: u32) {
        let down = InEvent { type_: InType::TouchDown, x, y, t_ms: t0, ..Default::default() };
        let up = InEvent { type_: InType::TouchUp, x, y, t_ms: t0 + 40, ..Default::default() };
        editor_event(a, &down);
        editor_event(a, &up);
    }

    fn make_stroke(x0: f32, y0: f32) -> Stroke {
        let mut s = stroke_new(TOOL_BALLPOINT, &ToolParams::default(), 1);
        for i in 0..4u32 {
            stroke_append(
                &mut s,
                &PenSample {
                    x: x0 + i as f32 * 4.0,
                    y: y0 + i as f32 * 2.0,
                    pressure: 0.6,
                    t_ms: i * 10,
                    ..Default::default()
                },
                300.0,
            );
        }
        *s
    }

    #[test]
    fn action_toggles_session() {
        let _g = Guard::new("action_toggles");
        let (mut a, _nb) = make_app();
        test_clock_set(100_000, 1_766_670_100_000, "b1");

        assert!(session_active().is_none());
        assert!(editor_shortcut(&mut a, SHORTCUT_SESSION));
        assert!(session_active().is_some(), "action should start a session");
        assert_eq!(a.toast.as_str(), "Session started. Start your phone's recorder too.");

        // Pill should paint dark pixels on a white canvas while session is active.
        canvas_fill(&mut a.screen, Rect { x: 0, y: 0, w: a.w, h: a.h }, 255);
        let pr = pill_rect_for_app(&a).expect("pill rect must exist when session is active");
        let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
        pill_paint(&mut a, full);
        assert!(has_dark_pixel(&a.screen, pr), "pill should paint visible content");

        // Advance 2 min 5 s and toggle again -> stops session with elapsed minutes toast.
        test_clock_set(225_000, 1_766_670_225_000, "b1");
        assert!(editor_shortcut(&mut a, SHORTCUT_SESSION));
        assert!(session_active().is_none(), "second action should stop the session");
        assert_eq!(a.toast.as_str(), "Session stopped (2 min).");
        assert!(pill_rect_for_app(&a).is_none());

        editor_free(&mut a);
    }

    #[test]
    fn badge_shows_only_with_audio() {
        let _g = Guard::new("badge_audio");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s1.ini");

        // Session without audio -> no badge on pid1.
        let mut ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: None,
            audio_ms: 0,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        assert!(badge_rect_for_open_page(&a).is_none(), "no badge without audio=");

        // Attach audio -> badge shows on pid1, 9 mm square, and paints dark speaker icon.
        ini.audio = Some("s1.m4a".to_string());
        ini.audio_ms = 60_000;
        session_ini_write(&ini_path, &ini).unwrap();

        let br = badge_rect_for_open_page(&a).expect("badge should show when audio= is set");
        let expected_mm_px = mm_to_px(9.0, a.dpi).round() as i32;
        assert!((br.w - expected_mm_px).abs() <= 2 && (br.h - expected_mm_px).abs() <= 2, "badge should be 9 mm square: {br:?}");

        canvas_fill(&mut a.screen, Rect { x: 0, y: 0, w: a.w, h: a.h }, 255);
        let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
        badges_paint(&mut a, full);
        let sr = session_page_to_screen(&a, br);
        assert!(has_dark_pixel(&a.screen, sr), "speaker badge must paint dark pixels");

        // Tapping the badge opens the player bar.
        let cx = sr.x as f32 + sr.w as f32 * 0.5;
        let cy = sr.y as f32 + sr.h as f32 * 0.5;
        assert!(follow(&mut a, cx, cy), "tapping speaker badge should be handled");
        assert!(bar_is_open(), "tapping speaker badge should open player bar");

        // Turn to page 2 (not in session's pages=) -> no badge.
        assert!(editor_shortcut(&mut a, SHORTCUT_NEXT_PAGE));
        assert!(badge_rect_for_open_page(&a).is_none(), "no badge on page not in session pages=");

        editor_free(&mut a);
    }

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
    fn nudge_saves_to_ini() {
        let _g = Guard::new("nudge_ini");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s_nudge.ini");

        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_nudge.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 5_000,
            nudge_ms: 0,
            approx: true,
        };
        session_ini_write(&ini_path, &ini).unwrap();

        // Open bar by tapping the speaker badge.
        let br = badge_rect_for_open_page(&a).expect("badge present");
        let sr = session_page_to_screen(&a, br);
        assert!(follow(&mut a, sr.x as f32 + sr.w as f32 * 0.5, sr.y as f32 + sr.h as f32 * 0.5));
        assert!(bar_is_open());
        assert_eq!(bar_approx(), Some(true));

        // Tap [+] twice (+1000 ms) through editor_event.
        let (px, py) = bar_hit_center(SB_NUDGE_PLUS).expect("nudge + button");
        finger_tap(&mut a, px, py, 200);
        assert_eq!(session_ini_read(&ini_path).unwrap().nudge_ms, 500);
        finger_tap(&mut a, px, py, 300);
        assert_eq!(session_ini_read(&ini_path).unwrap().nudge_ms, 1000);

        // Tap [Nudge -] three times (-1500 ms -> -500 ms).
        let (mx, my) = bar_hit_center(SB_NUDGE_MINUS).expect("nudge - button");
        finger_tap(&mut a, mx, my, 400);
        finger_tap(&mut a, mx, my, 500);
        finger_tap(&mut a, mx, my, 600);
        assert_eq!(session_ini_read(&ini_path).unwrap().nudge_ms, -500);

        editor_free(&mut a);
    }

    #[test]
    fn tap_on_ink_seeks_with_lead() {
        let _g = Guard::new("tap_ink_seek");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();

        // Write log with two strokes: one at (300, 400) @ t=15_000, one at (700, 400) @ t=1_000.
        let s_late = make_stroke(300.0, 400.0);
        let s_early = make_stroke(700.0, 400.0);
        let mut log_bytes = Vec::new();
        log_bytes.extend_from_slice(LOG_MAGIC);
        rec_encode(&Rec::Anchor { t: 0, boot_ms: 1_000, real_ms: 1_766_670_001_000 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::View { t: 0, page: pid1 }, a.w, a.h, &mut log_bytes);
        rec_encode(
            &Rec::Add { t: 1_000, page: pid1, key: stroke_key(&s_early), stroke: Box::new(s_early) },
            a.w,
            a.h,
            &mut log_bytes,
        );
        rec_encode(
            &Rec::Add { t: 15_000, page: pid1, key: stroke_key(&s_late), stroke: Box::new(s_late) },
            a.w,
            a.h,
            &mut log_bytes,
        );
        rec_encode(&Rec::Stop { t: 30_000 }, a.w, a.h, &mut log_bytes);
        fs::write(dir.join("s_tap.log"), &log_bytes).unwrap();

        let ini_path = dir.join("s_tap.ini");
        let mut ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(31_000),
            stop_real_ms: Some(1_766_670_031_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_tap.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 10_000,
            nudge_ms: 500,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();

        // Open bar by tapping badge.
        let br = badge_rect_for_open_page(&a).expect("badge present");
        let sr = session_page_to_screen(&a, br);
        assert!(follow(&mut a, sr.x as f32 + sr.w as f32 * 0.5, sr.y as f32 + sr.h as f32 * 0.5));
        assert!(bar_is_open());

        // Tap on stroke at (300, 400): audio_pos_ms(15_000, 10_000, 500) - 3_000 = 22_500.
        let hit_sr = session_page_to_screen(&a, Rect { x: 300, y: 400, w: 1, h: 1 });
        let sx = hit_sr.x as f32 + hit_sr.w as f32 * 0.5;
        let sy = hit_sr.y as f32 + hit_sr.h as f32 * 0.5;
        assert!(follow(&mut a, sx, sy), "tap on logged ink should seek");
        assert_eq!(bar_pos_ms(), Some(22_500));

        // Tap on empty space far from ink -> no jump, returns false.
        let miss_sr = session_page_to_screen(&a, Rect { x: 1400, y: 1800, w: 1, h: 1 });
        assert!(!follow(&mut a, miss_sr.x as f32, miss_sr.y as f32));
        assert_eq!(bar_pos_ms(), Some(22_500));

        // Saturation at 0: offset=0, nudge=0, stroke at t=1_000 -> 1_000 - 3_000 = 0.
        on_close();
        ini.offset_ms = 0;
        ini.nudge_ms = 0;
        session_ini_write(&ini_path, &ini).unwrap();
        assert!(follow(&mut a, sr.x as f32 + sr.w as f32 * 0.5, sr.y as f32 + sr.h as f32 * 0.5));
        let early_sr = session_page_to_screen(&a, Rect { x: 700, y: 400, w: 1, h: 1 });
        assert!(follow(&mut a, early_sr.x as f32 + early_sr.w as f32 * 0.5, early_sr.y as f32 + early_sr.h as f32 * 0.5));
        assert_eq!(bar_pos_ms(), Some(0));

        editor_free(&mut a);
    }
}

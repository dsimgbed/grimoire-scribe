//! In-app UI for ink + audio sessions (fork: Sessions).
//!
//! State, editor hooks, top-left status pill, cached page speaker badge, audio playback polling,
//! nudge persistence to `<sid>.ini`, tap-on-ink seek with 3 s lead, and the non-destructive
//! "Replay ink" overlay canvas. Pure bar layout/draw/pointer live in `crate::session_bar`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;

use crate::audio::{
    audio_arm, audio_available, audio_disarm, audio_events, audio_headphones, audio_headphones_query,
    audio_play_stream, audio_stop, AudioEvent, AudioFail,
};
use crate::editor::{
    compose_all, ed, session_bar_blocked, session_blit_canvas, session_coach_top_right,
    session_drag_paint, session_open_ctx, session_page_to_screen, session_redraw, session_screen_to_page,
    session_with_open_page, Owner,
};
use crate::prelude::*;
use crate::session::{
    session_active, session_cache_bump, session_cache_gen, session_ini_read, session_ini_write,
    session_start, session_stop, session_take_auto_stop, sessions_dir, SessionErr, SessionIni,
    SessionStopReason,
};
use crate::session_align::audio_pos_ms;
pub use crate::session_bar::{
    bar_draw_into, bar_layout, bar_pointer, bar_progress_rect, bar_top_10k, track_ms_at_x, SbResult, SessionBar,
    JUMP_STEP_MS, NUDGE_STEP_MS,
};
use crate::session_bar::{
    SB_BACK10, SB_CLOSE, SB_FWD10, SB_NUDGE_MINUS, SB_NUDGE_PLUS, SB_REPLAY, SB_TOGGLE, SB_TRACK,
};
use crate::session_log::log_decode;
use crate::session_replay::{
    ink_time_at, page_at, replay_load, replay_pages, steps_between, stroke_at, view_at, Replay,
};

/// Minimum audio-time advance between incremental replay steps (ms, <= 300 ms limit; matches
/// `audio::POSITION_STEP_MS` so steady playback advances every 250 ms while bursts batch).
const REPLAY_BATCH_MS: u64 = 250;

/// Lead subtracted when tapping ink to jump audio (ms).
pub const SEEK_LEAD_MS: u64 = 3_000;

/// Speaker badge dimensions and placement (page mm).
const BADGE_MM: f32 = 9.0;
const BADGE_TOP_MM: f32 = 8.0;
const BADGE_MARGIN_MM: f32 = 4.0;
const BADGE_GAP_MM: f32 = 2.0;
/// Tap-to-seek ink hit radius (screen mm).
const INK_TAP_RADIUS_MM: f32 = 3.0;

/// Monotonic tag generator for audio playback commands (high offset to stay clear of Anki tags).
static AUDIO_TAG: AtomicU64 = AtomicU64::new(100_000);

#[cfg(test)]
static BADGE_DISK_SCANS: AtomicUsize = AtomicUsize::new(0);

fn next_audio_tag() -> u64 {
    AUDIO_TAG.fetch_add(1, Ordering::Relaxed)
}

struct ReplayOverlay {
    canvas: Canvas,
    page_id: u32,
    log_t: u32,
    last_audio_ms: u64,
    pgw: i32,
    pgh: i32,
    paper: PaperKind,
}

struct ActivePlayback {
    sid: String,
    nb_id: String,
    ini_path: PathBuf,
    ini: SessionIni,
    audio_path: PathBuf,
    replay: Replay,
    replay_ov: Option<ReplayOverlay>,
    avail: bool,
    hp: Option<bool>,
    asking: bool,
    armed: bool,
    hp_toasted: bool,
    failed_toasted: bool,
    playing_tag: Option<u64>,
    pending_from_ms: Option<u64>,
    cache_gen: u64,
}

fn has_active_session_audio(st: &UiState) -> bool {
    st.bar.open
        && st.active.as_ref().is_some_and(|act| {
            act.playing_tag.is_some()
                || act.pending_from_ms.is_some()
                || act.asking
                || act.armed
        })
}

fn audio_fields_changed(a: &SessionIni, b: &SessionIni) -> bool {
    a.audio != b.audio || a.audio_ms != b.audio_ms || a.offset_ms != b.offset_ms || a.approx != b.approx
}

/// Per-notebook cache of newest session with `audio=` per page id, keyed by `(nb_id, session_cache_gen())`.
struct BadgeCache {
    nb_id: String,
    gen: u64,
    by_page: HashMap<u32, (String, PathBuf, SessionIni)>,
}

#[derive(Default)]
struct UiState {
    pill_shown: Option<(String, u32, Rect)>,
    badge_cache: Option<BadgeCache>,
    bar: SessionBar,
    active: Option<ActivePlayback>,
    /// When the first Stop tap asked "Stop the session?"; a second tap within STOP_CONFIRM_MS stops it.
    stop_armed: Option<std::time::Instant>,
    /// Where the owner last put the player bar (`SESSION_BAR_FILE`), read once: None until read.
    bar_top: Option<Option<u16>>,
}

/// The player bar's place, as the owner last dragged it: `top_10k=N` (ten-thousandths of the screen height).
pub const SESSION_BAR_FILE: &str = "session-bar.txt";

fn bar_top_load() -> Option<u16> {
    let text = fs::read_to_string(format!("{}/{}", store_root(), SESSION_BAR_FILE)).ok()?;
    text.lines()
        .find_map(|l| l.trim().strip_prefix("top_10k="))
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&v| v <= 10_000)
}

fn bar_top_save(p: u16) {
    let path = format!("{}/{}", store_root(), SESSION_BAR_FILE);
    let tmp = format!("{path}.tmp");
    let ok = fs::write(&tmp, format!("top_10k={p}\n")).is_ok() && fs::rename(&tmp, &path).is_ok();
    if !ok {
        qlog!("session_ui: could not save the player bar's place");
    }
}

/// How long the "Stop the session?" question waits for the second Session tap.
const STOP_CONFIRM_MS: u64 = 4_000;

thread_local! {
    static UI: RefCell<UiState> = RefCell::new(UiState::default());
}

/// Invalidates the speaker-badge cache across threads and clears the current thread's cached map.
pub fn invalidate_badge_cache() {
    session_cache_bump();
    UI.with(|c| {
        c.borrow_mut().badge_cache = None;
    });
}

// ---- action & status pill ----

/// Toggles an ink session for the open notebook: starts one if idle, or stops the running one.
pub fn session_action(a: &mut App) {
    let open_nb_id = session_open_ctx(a).map(|(nb_id, ..)| nb_id);
    if let Some(info) = session_active().filter(|info| open_nb_id.as_deref() == Some(info.nb_id.as_str())) {
        // A stray tap must not split a session: the first tap only asks, a second one within
        // STOP_CONFIRM_MS stops it (Grimoire's "do it again" style, no sheet over the page).
        let confirmed = UI.with(|c| {
            let mut ui = c.borrow_mut();
            let armed = ui.stop_armed.take();
            let ok = armed.is_some_and(|t| t.elapsed() <= std::time::Duration::from_millis(STOP_CONFIRM_MS));
            if !ok {
                ui.stop_armed = Some(std::time::Instant::now());
            }
            ok
        });
        if !confirmed {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): asks the owner to confirm stopping the running ink session by choosing the Session action once more within a few seconds.
            app_toast(a, tr("Stop the session? Tap Session again to stop."), STOP_CONFIRM_MS as i32);
            return;
        }
        let mins = (info.elapsed_ms / 60_000) as i32;
        let old_rect = UI.with(|c| c.borrow_mut().pill_shown.take().map(|(_, _, r)| r));
        session_stop();
        invalidate_badge_cache();
        if let Some(pr) = old_rect {
            session_redraw(a, pr, RefreshMode::Ui);
        }
        #[cfg(feature = "sim")]
        maybe_attach_test_audio(a, &info.nb_id, &info.sid);
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): an ink session just stopped; %d is its length in whole minutes.
        let msg = cformat!(tr("Session stopped (%d min)."), mins);
        app_toast(a, &msg, 4000);
        return;
    }

    UI.with(|c| c.borrow_mut().stop_armed = None);
    let started = session_with_open_page(a, session_start);
    match started {
        Some(Ok(info)) => {
            if let Some(pr) = compute_pill_rect(a, 0) {
                UI.with(|c| c.borrow_mut().pill_shown = Some((info.nb_id, 0, pr)));
                session_redraw(a, pr, RefreshMode::Ui);
            }
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): an ink session just started recording timestamps; reminds the owner to start their phone's audio recorder too.
            app_toast(a, tr("Session started. Start your phone's recorder too."), 4000);
        }
        Some(Err(SessionErr::AlreadyRunning)) => {
            qlog!("session_ui: could not start session: AlreadyRunning");
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the owner tried to start a second ink session while another is already recording.
            app_toast(a, tr("A session is already running."), 4000);
        }
        Some(Err(why)) => {
            qlog!("session_ui: could not start session: %s", format!("{why:?}").as_str());
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): starting an ink session failed because its files could not be created on disk.
            app_toast(a, tr("Could not start a session."), 4000);
        }
        None => {}
    }
}

fn pill_label(mins: u32) -> String {
    // TRANSLATORS: a small status pill at the top-left of the page (about 420 px at 34 px in bold): an ink session is recording; %d is its elapsed time in whole minutes.
    cformat!(tr("Session %d min"), mins as i32)
}

fn compute_pill_rect(a: &App, mins: u32) -> Option<Rect> {
    let (nb_id, ..) = session_open_ctx(a)?;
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
    let Some((nb_id, ..)) = session_open_ctx(a) else { return };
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

// ---- speaker badge & cache ----

fn scan_notebook_sessions(nb_id: &str) -> HashMap<u32, (String, PathBuf, SessionIni)> {
    #[cfg(test)]
    BADGE_DISK_SCANS.fetch_add(1, Ordering::Relaxed);

    let mut by_page: HashMap<u32, (String, PathBuf, SessionIni)> = HashMap::new();
    let dir = sessions_dir(nb_id);
    if dir.as_os_str().is_empty() {
        return by_page;
    }
    let Ok(entries) = fs::read_dir(&dir) else { return by_page };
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
        for &pid in &ini.pages {
            let take = match by_page.get(&pid) {
                None => true,
                Some((b_sid, _, b_ini)) => (ini.start_real_ms, sid) > (b_ini.start_real_ms, b_sid.as_str()),
            };
            if take {
                by_page.insert(pid, (sid.to_string(), path.clone(), ini.clone()));
            }
        }
    }
    by_page
}

fn ensure_badge_cache(nb_id: &str) {
    let cur_gen = session_cache_gen();
    let fresh = UI.with(|c| {
        c.borrow()
            .badge_cache
            .as_ref()
            .is_some_and(|cache| cache.nb_id == nb_id && cache.gen == cur_gen)
    });
    if fresh {
        return;
    }
    let by_page = scan_notebook_sessions(nb_id);
    UI.with(|c| {
        c.borrow_mut().badge_cache = Some(BadgeCache {
            nb_id: nb_id.to_string(),
            gen: cur_gen,
            by_page,
        });
    });
}

fn cached_session_for_page(nb_id: &str, pid: u32) -> Option<(String, PathBuf, SessionIni)> {
    ensure_badge_cache(nb_id);
    UI.with(|c| {
        c.borrow()
            .badge_cache
            .as_ref()
            .filter(|cache| cache.nb_id == nb_id)
            .and_then(|cache| cache.by_page.get(&pid).cloned())
    })
}

fn page_badge_rect(a: &App) -> Option<(Rect, String, PathBuf, SessionIni)> {
    let (nb_id, pid, pw, ph, _, _) = session_open_ctx(a)?;
    let (sid, ini_path, ini) = cached_session_for_page(&nb_id, pid)?;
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
    let Some((_, _, pw, ph, _, _)) = session_open_ctx(a) else { return };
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

/// Draws the non-destructive replay overlay (when active) and the bottom session player bar.
pub fn bar_draw(a: &mut App, r: Rect) {
    UI.with(|c| {
        let mut st = c.borrow_mut();
        if let Some(ov) = st.active.as_ref().and_then(|act| act.replay_ov.as_ref()) {
            session_blit_canvas(a, &ov.canvas, r);
        }
        bar_draw_into(&mut st.bar, a, r);
    });
}

// ---- replay overlay rendering & stepping ----

/// Inverse of `audio_pos_ms`: maps an audio position back to session log time `t`
/// (`pos_ms - offset_ms - nudge_ms`, clamped to `[0, u32::MAX]`).
fn log_time_at_audio(pos_ms: u64, offset_ms: i64, nudge_ms: i64) -> u32 {
    let raw = i128::from(pos_ms) - i128::from(offset_ms) - i128::from(nudge_ms);
    if raw <= 0 {
        0
    } else {
        raw.min(i128::from(u32::MAX)) as u32
    }
}

fn replay_render_full(
    ov: &mut ReplayOverlay,
    replay: &Replay,
    page_id: u32,
    log_t: u32,
    audio_ms: u64,
    dpi: f32,
) {
    let page = page_at(replay, page_id, log_t, ov.pgw, ov.pgh, ov.paper);
    let full = Rect { x: 0, y: 0, w: ov.pgw, h: ov.pgh };
    page_render(&mut ov.canvas, &page, full, dpi);
    ov.page_id = page_id;
    ov.log_t = log_t;
    ov.last_audio_ms = audio_ms;
}

/// Draws a single non-erase stroke directly onto the off-screen replay canvas and returns its
/// page-space dirty bounding box.
fn replay_draw_stroke(c: &mut Canvas, s: &Stroke, dpi: f32) -> Rect {
    if (s.tool.0 as u32) >= TOOL_COUNT as u32 {
        return RECT_EMPTY;
    }
    let full = Rect { x: 0, y: 0, w: c.w, h: c.h };
    let clip = c.clip;
    canvas_set_clip(c, full);
    let mut b = BrushState::default();
    stroke_brush_begin(&mut b, s, dpi, None, 0, 0, 0);
    let mut dirty = s.bbox;
    for pt in &s.pts {
        dirty = rect_union(dirty, brush_add(&mut b, c, pt));
    }
    c.clip = clip;
    rect_intersect(dirty, full)
}

/// Advances the replay overlay to `audio_ms`.
///
/// Ordinary forward ticks on the same page without removals use `steps_between` + `stroke_at` and
/// paint ONLY the newly added strokes (`RefreshMode::Fast` on their combined bbox). Page turns,
/// removals, backward jumps, and erase strokes re-render with `page_at` (`RefreshMode::Ui`).
fn replay_advance(
    ov: &mut ReplayOverlay,
    replay: &Replay,
    offset_ms: i64,
    nudge_ms: i64,
    audio_ms: u64,
    dpi: f32,
    force: bool,
) -> (Rect, RefreshMode) {
    if !force && audio_ms >= ov.last_audio_ms && audio_ms - ov.last_audio_ms < REPLAY_BATCH_MS {
        return (RECT_EMPTY, RefreshMode::Fast);
    }
    let new_t = log_time_at_audio(audio_ms, offset_ms, nudge_ms);
    let target_pid = view_at(replay, new_t).unwrap_or(ov.page_id);
    let full = Rect { x: 0, y: 0, w: ov.pgw, h: ov.pgh };

    if target_pid != ov.page_id || new_t < ov.log_t {
        replay_render_full(ov, replay, target_pid, new_t, audio_ms, dpi);
        return (full, RefreshMode::Ui);
    }
    if new_t == ov.log_t {
        ov.last_audio_ms = audio_ms;
        return (RECT_EMPTY, RefreshMode::Fast);
    }

    let step = steps_between(replay, ov.page_id, ov.log_t, new_t);
    if step.removed {
        replay_render_full(ov, replay, ov.page_id, new_t, audio_ms, dpi);
        return (full, RefreshMode::Ui);
    }
    if step.added.is_empty() {
        ov.log_t = new_t;
        ov.last_audio_ms = audio_ms;
        return (RECT_EMPTY, RefreshMode::Fast);
    }

    let mut strokes: Vec<&Stroke> = Vec::with_capacity(step.added.len());
    for idx in step.added {
        if let Some(s) = stroke_at(replay, ov.page_id, new_t, idx) {
            if stroke_is_erase(s) {
                replay_render_full(ov, replay, ov.page_id, new_t, audio_ms, dpi);
                return (full, RefreshMode::Ui);
            }
            strokes.push(s);
        }
    }

    let mut dirty = RECT_EMPTY;
    for s in strokes {
        dirty = rect_union(dirty, replay_draw_stroke(&mut ov.canvas, s, dpi));
    }
    ov.log_t = new_t;
    ov.last_audio_ms = audio_ms;
    (dirty, RefreshMode::Fast)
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

    fn poll_events(&mut self, bar: &mut SessionBar, events: Vec<AudioEvent>) -> (Rect, Option<AudioToast>, bool) {
        if !self.avail {
            return (RECT_EMPTY, None, false);
        }
        let mut dirty = RECT_EMPTY;
        let mut toast: Option<AudioToast> = None;
        let mut finished = false;

        for ev in events {
            match ev {
                AudioEvent::Position(tag, ms) if self.playing_tag == Some(tag) => {
                    let clamped = if bar.dur_ms > 0 { ms.min(bar.dur_ms) } else { ms };
                    let prev_sec = bar.pos_ms / 1000;
                    if bar.pos_ms != clamped {
                        bar.pos_ms = clamped;
                        if clamped / 1000 != prev_sec {
                            dirty = rect_union(dirty, bar_progress_rect(bar));
                        }
                    }
                }
                AudioEvent::Finished(tag) if self.playing_tag == Some(tag) => {
                    self.playing_tag = None;
                    bar.playing = false;
                    bar.pos_ms = 0;
                    finished = true;
                    dirty = rect_union(dirty, bar.rect);
                }
                AudioEvent::Failed(_, AudioFail::Output) => {
                    self.playing_tag = None;
                    self.armed = false;
                    self.hp = None;
                    self.pending_from_ms = None;
                    if bar.playing {
                        bar.playing = false;
                        dirty = rect_union(dirty, bar.rect);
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
                        dirty = rect_union(dirty, bar.rect);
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
                        dirty = rect_union(dirty, bar.rect);
                    }
                    if !self.hp_toasted {
                        self.hp_toasted = true;
                        toast = toast.or(Some(AudioToast::NoHeadphones));
                    }
                } else if let Some(from_ms) = self.pending_from_ms.take() {
                    self.launch_stream(from_ms, bar);
                    dirty = rect_union(dirty, bar.rect);
                }
            }
        }

        (dirty, toast, finished)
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
    if UI.with(|c| has_active_session_audio(&c.borrow())) {
        let _ = audio_events();
    }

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
        let top = *st.bar_top.get_or_insert_with(bar_top_load);
        st.bar.top_10k = top;
        bar_layout(&mut st.bar, a.w, a.h, a.dpi);
        st.active = Some(ActivePlayback {
            sid,
            nb_id,
            ini_path,
            ini,
            audio_path,
            replay,
            replay_ov: None,
            avail,
            hp: None,
            asking: false,
            armed: false,
            hp_toasted: false,
            failed_toasted: false,
            playing_tag: None,
            pending_from_ms: None,
            cache_gen: session_cache_gen(),
        });
        st.bar.rect
    });

    session_redraw(a, bar_rect, RefreshMode::Ui);
}

fn close_bar(a: &mut App) {
    let (old_rect, was_replaying) = UI.with(|c| {
        let mut st = c.borrow_mut();
        let rect = if st.bar.open { st.bar.rect } else { RECT_EMPTY };
        let rep = st.active.as_ref().is_some_and(|act| act.replay_ov.is_some());
        if let Some(mut act) = st.active.take() {
            act.shutdown(&mut st.bar);
        }
        st.bar = SessionBar::default();
        (rect, rep)
    });
    if was_replaying {
        compose_all(a, RefreshMode::Ui);
    } else if !rect_is_empty(old_rect) {
        session_redraw(a, old_rect, RefreshMode::Ui);
    }
}

fn enter_or_toggle_replay(a: &mut App) {
    let already = UI.with(|c| {
        let mut st = c.borrow_mut();
        let Some(act) = st.active.as_mut() else { return false };
        if act.replay_ov.take().is_some() {
            st.bar.replaying = false;
            true
        } else {
            false
        }
    });
    if already {
        compose_all(a, RefreshMode::Ui);
        return;
    }

    let Some((open_pid, pw, ph, paper)) = session_with_open_page(a, |_, pid, page| (pid, page.w, page.h, page.paper))
        .or_else(|| session_open_ctx(a).map(|(_, pid, pw, ph, _, _)| (pid, pw, ph, PAPER_BLANK)))
    else {
        return;
    };
    let (pw, ph) = if pw > 0 && ph > 0 {
        (pw, ph)
    } else if let Some((_, _, cw, ch, _, _)) = session_open_ctx(a) {
        (cw, ch)
    } else {
        (a.w, a.h)
    };
    let mut canvas = Canvas::default();
    if canvas_init(&mut canvas, pw, ph) != 0 {
        qlog!("session_ui: could not allocate replay canvas (%dx%d)", pw, ph);
        return;
    }

    let dpi = a.dpi;
    let entered = UI.with(|c| {
        let mut st = c.borrow_mut();
        let UiState { bar, active, .. } = &mut *st;
        let Some(act) = active.as_mut() else { return false };
        if bar.dur_ms > 0 && bar.pos_ms >= bar.dur_ms {
            bar.pos_ms = 0;
        }
        let log_t = log_time_at_audio(bar.pos_ms, act.ini.offset_ms, act.ini.nudge_ms);
        let page_id = view_at(&act.replay, log_t)
            .or_else(|| replay_pages(&act.replay).into_iter().next())
            .unwrap_or(open_pid);
        let mut ov = ReplayOverlay {
            canvas,
            page_id,
            log_t,
            last_audio_ms: bar.pos_ms,
            pgw: pw,
            pgh: ph,
            paper,
        };
        replay_render_full(&mut ov, &act.replay, page_id, log_t, bar.pos_ms, dpi);
        act.replay_ov = Some(ov);
        bar.replaying = true;
        if !bar.playing && act.pending_from_ms.is_none() {
            act.start_play(bar.pos_ms, bar);
        }
        true
    });
    if entered {
        compose_all(a, RefreshMode::Ui);
    }
}

fn apply_bar_result(a: &mut App, res: SbResult, dirty: Rect) {
    let dpi = a.dpi;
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
            let (rect, full_redraw) = UI.with(|c| {
                let mut st = c.borrow_mut();
                let UiState { bar, active, .. } = &mut *st;
                let mut full = false;
                if let Some(act) = active.as_mut() {
                    if bar.playing || act.pending_from_ms.is_some() {
                        act.pause(bar);
                    } else {
                        let restarted = bar.dur_ms > 0 && bar.pos_ms >= bar.dur_ms;
                        let from_ms = if restarted { 0 } else { bar.pos_ms };
                        act.start_play(from_ms, bar);
                        if let Some(ov) = act.replay_ov.as_mut() {
                            let new_t = log_time_at_audio(bar.pos_ms, act.ini.offset_ms, act.ini.nudge_ms);
                            if restarted || new_t != ov.log_t {
                                let pid = view_at(&act.replay, new_t).unwrap_or(ov.page_id);
                                replay_render_full(ov, &act.replay, pid, new_t, bar.pos_ms, dpi);
                                full = true;
                            }
                        }
                    }
                }
                (bar.rect, full)
            });
            if full_redraw {
                compose_all(a, RefreshMode::Ui);
            } else {
                session_redraw(a, rect, RefreshMode::Ui);
            }
        }
        SbResult::Seek(target_ms) => {
            let (rect, full_redraw) = UI.with(|c| {
                let mut st = c.borrow_mut();
                let UiState { bar, active, .. } = &mut *st;
                let clamped = if bar.dur_ms > 0 { target_ms.min(bar.dur_ms) } else { target_ms };
                bar.pos_ms = clamped;
                let mut full = false;
                if let Some(act) = active.as_mut() {
                    if bar.playing || act.pending_from_ms.is_some() {
                        act.start_play(clamped, bar);
                    }
                    if let Some(ov) = act.replay_ov.as_mut() {
                        let new_t = log_time_at_audio(bar.pos_ms, act.ini.offset_ms, act.ini.nudge_ms);
                        let pid = view_at(&act.replay, new_t).unwrap_or(ov.page_id);
                        replay_render_full(ov, &act.replay, pid, new_t, bar.pos_ms, dpi);
                        full = true;
                    }
                }
                (bar.rect, full)
            });
            if full_redraw {
                compose_all(a, RefreshMode::Ui);
            } else {
                session_redraw(a, rect, RefreshMode::Ui);
            }
        }
        SbResult::Nudge(delta_ms) => {
            let (aw, ah) = (a.w, a.h);
            let (rect, full_redraw, audio_changed) = UI.with(|c| {
                let mut st = c.borrow_mut();
                let UiState { bar, active, .. } = &mut *st;
                let mut full = false;
                let mut changed = false;
                let mut redraw = dirty;
                if let Some(act) = active.as_mut() {
                    let mut disk = session_ini_read(&act.ini_path).unwrap_or_else(|| act.ini.clone());
                    changed = audio_fields_changed(&act.ini, &disk);
                    disk.nudge_ms = disk.nudge_ms.saturating_add(delta_ms);
                    if session_ini_write(&act.ini_path, &disk).is_err() {
                        qlog!("session_ui: failed to save nudge_ms for %s", act.sid.as_str());
                    }
                    if !changed {
                        let prev_time_rect = bar.time_rect;
                        act.ini.nudge_ms = disk.nudge_ms;
                        bar.nudge_ms = disk.nudge_ms;
                        act.cache_gen = session_cache_gen();
                        bar_layout(bar, aw, ah, dpi);
                        let label_r = if bar.time_rect != prev_time_rect {
                            bar_progress_rect(bar)
                        } else {
                            bar.time_rect
                        };
                        redraw = rect_union(dirty, label_r);
                        if let Some(ov) = act.replay_ov.as_mut() {
                            let new_t = log_time_at_audio(bar.pos_ms, act.ini.offset_ms, act.ini.nudge_ms);
                            let pid = view_at(&act.replay, new_t).unwrap_or(ov.page_id);
                            replay_render_full(ov, &act.replay, pid, new_t, bar.pos_ms, dpi);
                            full = true;
                        }
                    }
                }
                (redraw, full, changed)
            });
            invalidate_badge_cache();
            if audio_changed {
                close_bar(a);
            } else if full_redraw {
                compose_all(a, RefreshMode::Ui);
            } else if !rect_is_empty(rect) {
                session_redraw(a, rect, RefreshMode::Ui);
            }
        }
        SbResult::Replay => {
            enter_or_toggle_replay(a);
        }
        SbResult::Moving => {
            let (aw, ah) = (a.w, a.h);
            let (old, new) = UI.with(|c| {
                let mut st = c.borrow_mut();
                let bar = &mut st.bar;
                let old = bar.rect;
                bar.top_10k = Some(bar_top_10k(bar.press.y - bar.grab_dy, ah));
                bar_layout(bar, aw, ah, dpi);
                bar.move_trail = rect_union(bar.move_trail, bar.rect);
                (old, bar.rect)
            });
            if old != new {
                session_drag_paint(a, rect_union(old, new), new);
            }
        }
        SbResult::Moved => {
            let (aw, ah) = (a.w, a.h);
            let (trail, area, top) = UI.with(|c| {
                let mut st = c.borrow_mut();
                let bar = &mut st.bar;
                bar.top_10k = Some(bar_top_10k(bar.press.y - bar.grab_dy, ah));
                bar_layout(bar, aw, ah, dpi);
                let trail = rect_union(bar.move_trail, bar.rect);
                bar.move_trail = RECT_EMPTY;
                let (top, area) = (bar.top_10k, bar.rect.w as i64 * bar.rect.h as i64);
                st.bar_top = Some(top);
                (trail, area, top)
            });
            if let Some(p) = top {
                bar_top_save(p);
            }
            // In grays wherever it passed, without a flash; the faint traces count toward a later clean
            // (as the panel's drag does).
            session_redraw(a, trail, RefreshMode::Ui);
            du_wear_add(&mut a.du_wear, trail, area, now_ms());
        }
    }
}

// ---- editor pointer, tap-to-seek, tick, lifecycle hooks ----

/// Takes pointer-down events landing on the open player bar, and while replay is active also
/// takes (and ignores) every pen and finger contact on the page so no ink lands on the live page.
pub fn down(a: &mut App, ev: &InEvent) -> bool {
    let (x, y) = (ev.x as i32, ev.y as i32);
    let replaying = UI.with(|c| {
        c.borrow().active.as_ref().is_some_and(|act| act.replay_ov.is_some())
    });
    if !replaying && session_bar_blocked(a, x, y) {
        return false;
    }
    let hit = UI.with(|c| {
        let mut st = c.borrow_mut();
        if !st.bar.open {
            return None;
        }
        bar_layout(&mut st.bar, a.w, a.h, a.dpi);
        if rect_contains(st.bar.rect, x, y) {
            let mut dirty = RECT_EMPTY;
            let _ = bar_pointer(&mut st.bar, 0, ev, &mut dirty);
            return Some(dirty);
        }
        if st.active.as_ref().is_some_and(|act| act.replay_ov.is_some()) {
            st.bar.has_pressed = false;
            return Some(RECT_EMPTY);
        }
        None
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

/// Handles finger taps on the speaker badge first in `link_follow` (before other badges/links).
pub fn follow(a: &mut App, x: f32, y: f32) -> bool {
    let Some((nb_id, _, _, _, _, sel_off)) = session_open_ctx(a) else { return false };
    if !sel_off {
        return false;
    }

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
    false
}

/// Fallback finger tap handler at the end of `link_follow`: while the bar is open and no badge or
/// link matched, tapping within 3 mm (on screen) of logged ink seeks with `SEEK_LEAD_MS` lead.
pub fn follow_ink(a: &mut App, x: f32, y: f32) -> bool {
    let Some((nb_id, pid, _, _, zoom, sel_off)) = session_open_ctx(a) else { return false };
    if !sel_off {
        return false;
    }

    let (px, py) = session_screen_to_page(a, x, y);
    let radius = mm_to_px(INK_TAP_RADIUS_MM, a.dpi.max(72.0)) / zoom.max(0.01);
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

/// Per-frame tick (`editor_tick`): refreshes the badge cache if invalidated, refreshes the recording
/// status pill once a minute (or clears it after auto-stop), and polls audio events / headphones.
pub fn tick(a: &mut App) {
    if let Some((nb_id, ..)) = session_open_ctx(a) {
        ensure_badge_cache(&nb_id);
    }

    // 1. Status pill minute tick / auto-stop clear.
    let pill_redraw = match (session_open_ctx(a), session_active()) {
        (Some((nb_id, ..)), Some(info)) if info.nb_id == nb_id => {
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

    // 1b. Notify when session_tick auto-stopped a session on its 2 h or 64 MiB cap.
    if let Some(reason) = session_take_auto_stop() {
        invalidate_badge_cache();
        match reason {
            SessionStopReason::TimeLimit | SessionStopReason::SizeLimit => {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): an ink session stopped automatically because it hit its time or log size limit.
                app_toast(a, tr("Session stopped: time limit reached."), 4000);
            }
        }
    }

    // 1c. If the open player bar's recording was re-attached or removed on disk, close the bar.
    let stale_audio = UI.with(|c| {
        let mut st = c.borrow_mut();
        if !st.bar.open {
            return false;
        }
        let Some(act) = st.active.as_mut() else {
            return false;
        };
        let gen = session_cache_gen();
        if gen == act.cache_gen {
            return false;
        }
        act.cache_gen = gen;
        match session_ini_read(&act.ini_path) {
            Some(disk) => audio_fields_changed(&act.ini, &disk),
            None => true,
        }
    });
    if stale_audio {
        close_bar(a);
    }

    // 2. Audio events + headphones polling only while session audio is active (never drain Anki's events).
    if !UI.with(|c| has_active_session_audio(&c.borrow())) {
        return;
    }
    tick_audio_events(a, audio_events());
}

fn tick_audio_events(a: &mut App, events: Vec<AudioEvent>) {
    let dpi = a.dpi;
    let (bar_dirty, replay_page_dirty, replay_mode, toast) = UI.with(|c| {
        let mut st = c.borrow_mut();
        let UiState { bar, active, .. } = &mut *st;
        if !bar.open {
            return (RECT_EMPTY, RECT_EMPTY, RefreshMode::Fast, None);
        }
        let Some(act) = active.as_mut() else {
            return (RECT_EMPTY, RECT_EMPTY, RefreshMode::Fast, None);
        };
        let (bar_dirty, toast, finished) = act.poll_events(bar, events);
        let (rep_dirty, rep_mode) = if let Some(ov) = act.replay_ov.as_mut() {
            if finished {
                replay_advance(ov, &act.replay, act.ini.offset_ms, act.ini.nudge_ms, bar.dur_ms, dpi, true)
            } else {
                replay_advance(ov, &act.replay, act.ini.offset_ms, act.ini.nudge_ms, bar.pos_ms, dpi, false)
            }
        } else {
            (RECT_EMPTY, RefreshMode::Fast)
        };
        (bar_dirty, rep_dirty, rep_mode, toast)
    });
    let replay_screen_dirty = if rect_is_empty(replay_page_dirty) {
        RECT_EMPTY
    } else {
        session_page_to_screen(a, replay_page_dirty)
    };
    if !rect_is_empty(replay_screen_dirty) {
        session_redraw(a, replay_screen_dirty, replay_mode);
    }
    if !rect_is_empty(bar_dirty) {
        session_redraw(a, bar_dirty, RefreshMode::Ui);
    }
    show_audio_toast(a, toast);
}

/// Headless-only test hook: when `GRIMOIRE_TEST_SESSION_AUDIO=<path>` is set in the simulator,
/// stopping a session immediately copies and commits that fixture audio to the just-stopped
/// session with `offset_ms = 0` so `.qs` scenarios can exercise playback and replay end-to-end.
#[cfg(feature = "sim")]
fn maybe_attach_test_audio(a: &mut App, nb_id: &str, sid: &str) {
    let Ok(raw) = std::env::var("GRIMOIRE_TEST_SESSION_AUDIO") else { return };
    let raw = raw.trim();
    if raw.is_empty() {
        return;
    }
    let src = {
        let p = PathBuf::from(raw);
        if p.is_file() {
            p
        } else {
            let alt = PathBuf::from("rust").join(raw);
            if alt.is_file() { alt } else { p }
        }
    };
    let Ok(head) = fs::read(&src).map(|b| b.into_iter().take(12).collect::<Vec<u8>>()) else {
        qlog!("session_ui: GRIMOIRE_TEST_SESSION_AUDIO unreadable: %s", src.display().to_string().as_str());
        return;
    };
    let Some(ext) = crate::session_attach::audio_ext(&head) else {
        qlog!("session_ui: GRIMOIRE_TEST_SESSION_AUDIO unsupported format: %s", src.display().to_string().as_str());
        return;
    };
    let dir = sessions_dir(nb_id);
    let part = dir.join(format!("{sid}.test-part"));
    if fs::copy(&src, &part).is_err() {
        return;
    }
    let duration_ms = crate::audio_stream::probe(&part).unwrap_or(60_000);
    let offer = crate::session_attach::AttachOffer {
        sid: sid.to_string(),
        nb_id: nb_id.to_string(),
        nb_title: String::new(),
        start_real_ms: 0,
        stop_real_ms: 0,
        duration_ms,
        lineup: crate::session_align::LineUp {
            offset_ms: 0,
            approx: false,
            plausible: true,
            overlap_ms: duration_ms,
        },
        replaces: false,
        ambiguous: false,
    };
    if let Err(e) = crate::session_attach::attach_commit(&part, ext, &offer) {
        let _ = fs::remove_file(&part);
        qlog!("session_ui: GRIMOIRE_TEST_SESSION_AUDIO attach failed: %s", e.to_string().as_str());
        return;
    }
    invalidate_badge_cache();
    if let Some((pr, _, _, _)) = page_badge_rect(a) {
        let sr = session_page_to_screen(a, pr);
        session_redraw(a, sr, RefreshMode::Ui);
    }
}

/// Named tap targets for headless scenarios (`tap panel session.<name>`).
pub fn control_point(a: &App, name: &str) -> Option<(f32, f32)> {
    if name == "badge" {
        let (pr, _, _, _) = page_badge_rect(a)?;
        let sr = session_page_to_screen(a, pr);
        return Some((sr.x as f32 + sr.w as f32 * 0.5, sr.y as f32 + sr.h as f32 * 0.5));
    }
    let id = match name {
        "back10" => SB_BACK10,
        "play" => SB_TOGGLE,
        "fwd10" => SB_FWD10,
        "replay" => SB_REPLAY,
        "nudge_minus" => SB_NUDGE_MINUS,
        "nudge_plus" => SB_NUDGE_PLUS,
        "close" => SB_CLOSE,
        "track" => SB_TRACK,
        _ => return None,
    };
    UI.with(|c| {
        let mut st = c.borrow_mut();
        if !st.bar.open {
            return None;
        }
        bar_layout(&mut st.bar, a.w, a.h, a.dpi);
        let h = st.bar.hits.h.iter().find(|h| h.id == id)?;
        Some((h.r.x as f32 + h.r.w as f32 * 0.5, h.r.y as f32 + h.r.h as f32 * 0.5))
    })
}

/// State probes for headless scenarios (`expect editor.session.*`).
pub fn probe(a: &App, key: &str) -> Option<String> {
    let sub = key.strip_prefix("session.")?;
    let val = match sub {
        "active" => if session_active().is_some() { "1" } else { "0" }.to_string(),
        "badge" => if page_badge_rect(a).is_some() { "1" } else { "0" }.to_string(),
        "bar" => UI.with(|c| if c.borrow().bar.open { "1" } else { "0" }.to_string()),
        "playing" => UI.with(|c| {
            let st = c.borrow();
            if st.bar.open && st.bar.playing { "1" } else { "0" }.to_string()
        }),
        "pos_ms" => UI.with(|c| c.borrow().bar.pos_ms.to_string()),
        "replay" => UI.with(|c| {
            let active = c.borrow().active.as_ref().is_some_and(|act| act.replay_ov.is_some());
            if active { "1" } else { "0" }.to_string()
        }),
        "replay.page" => UI.with(|c| {
            c.borrow()
                .active
                .as_ref()
                .and_then(|act| act.replay_ov.as_ref())
                .map_or_else(String::new, |ov| ov.page_id.to_string())
        }),
        "replay.t" => UI.with(|c| {
            c.borrow()
                .active
                .as_ref()
                .and_then(|act| act.replay_ov.as_ref())
                .map_or_else(String::new, |ov| ov.log_t.to_string())
        }),
        _ => return None,
    };
    Some(val)
}

/// Called when a notebook opens (`editor_open_notebook`): pre-fills the speaker-badge cache so paint
/// paths never touch the disk.
pub fn on_open(a: &App) {
    UI.with(|c| {
        c.borrow_mut().badge_cache = None;
    });
    if let Some((nb_id, ..)) = session_open_ctx(a) {
        ensure_badge_cache(&nb_id);
    }
}

/// Called when a notebook closes (`close_notebook`): stops any session running on `nb_id` with
/// a toast notice, then stops audio, disarms stream, closes the bar, and clears badge caches.
pub fn on_notebook_close(a: &mut App, nb_id: &str) {
    if let Some(info) = session_active() {
        if info.nb_id == nb_id {
            let mins = (info.elapsed_ms / 60_000) as i32;
            session_stop();
            invalidate_badge_cache();
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): an ink session just stopped; %d is its length in whole minutes.
            let msg = cformat!(tr("Session stopped (%d min)."), mins);
            app_toast(a, &msg, 4000);
        }
    }
    on_close();
}

/// Called when a notebook closes (`close_notebook`): stops audio, disarms stream, closes the bar,
/// and clears cached badge metadata.
pub fn on_close() {
    UI.with(|c| c.borrow_mut().stop_armed = None);
    UI.with(|c| {
        let mut st = c.borrow_mut();
        if let Some(mut act) = st.active.take() {
            act.shutdown(&mut st.bar);
        }
        st.bar = SessionBar::default();
        st.pill_shown = None;
        st.badge_cache = None;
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
pub(crate) fn replay_is_active() -> bool {
    UI.with(|c| c.borrow().active.as_ref().is_some_and(|act| act.replay_ov.is_some()))
}

#[cfg(test)]
pub(crate) fn replay_page_id() -> Option<u32> {
    UI.with(|c| c.borrow().active.as_ref().and_then(|act| act.replay_ov.as_ref()).map(|ov| ov.page_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{
        editor_event, editor_free, editor_init, editor_open_notebook, editor_save_now, editor_shortcut,
        session_page_to_screen,
    };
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
        assert!(session_active().is_some(), "the first Stop tap only asks");
        assert!(editor_shortcut(&mut a, SHORTCUT_SESSION));
        assert!(session_active().is_none(), "the confirming tap should stop the session");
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
        assert!(follow_ink(&mut a, sx, sy), "tap on logged ink should seek");
        assert_eq!(bar_pos_ms(), Some(22_500));

        // Tap on empty space far from ink -> no jump, returns false.
        let miss_sr = session_page_to_screen(&a, Rect { x: 1400, y: 1800, w: 1, h: 1 });
        assert!(!follow_ink(&mut a, miss_sr.x as f32, miss_sr.y as f32));
        assert_eq!(bar_pos_ms(), Some(22_500));

        // Saturation at 0: offset=0, nudge=0, stroke at t=1_000 -> 1_000 - 3_000 = 0.
        on_close();
        ini.offset_ms = 0;
        ini.nudge_ms = 0;
        session_ini_write(&ini_path, &ini).unwrap();
        assert!(follow(&mut a, sr.x as f32 + sr.w as f32 * 0.5, sr.y as f32 + sr.h as f32 * 0.5));
        let early_sr = session_page_to_screen(&a, Rect { x: 700, y: 400, w: 1, h: 1 });
        assert!(follow_ink(&mut a, early_sr.x as f32 + early_sr.w as f32 * 0.5, early_sr.y as f32 + early_sr.h as f32 * 0.5));
        assert_eq!(bar_pos_ms(), Some(0));

        editor_free(&mut a);
    }

    #[test]
    fn bar_buttons_and_track_seek_through_editor_events() {
        let _g = Guard::new("bar_seek_events");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let mut log_bytes = Vec::new();
        log_bytes.extend_from_slice(LOG_MAGIC);
        rec_encode(&Rec::Anchor { t: 0, boot_ms: 1_000, real_ms: 1_766_670_001_000 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::View { t: 0, page: pid1 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Stop { t: 60_000 }, a.w, a.h, &mut log_bytes);
        fs::write(dir.join("s_bs.log"), &log_bytes).unwrap();
        let ini = SessionIni {
            version: 1, notebook: nb_id.clone(), start_boot_ms: 1_000, start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000), stop_real_ms: Some(1_766_670_061_000), boot_id: "b1".to_string(),
            pages: vec![pid1], audio: Some("s_bs.m4a".to_string()), audio_ms: 120_000, offset_ms: 0, nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&dir.join("s_bs.ini"), &ini).unwrap();
        let br = badge_rect_for_open_page(&a).expect("badge present");
        let sr = session_page_to_screen(&a, br);
        assert!(follow(&mut a, sr.x as f32 + sr.w as f32 * 0.5, sr.y as f32 + sr.h as f32 * 0.5));
        assert!(bar_is_open());
        UI.with(|c| {
            let mut st = c.borrow_mut();
            st.bar.pos_ms = 5_000;
            st.bar.playing = true;
            let act = st.active.as_mut().unwrap();
            act.avail = true;
            act.hp = Some(true);
            act.playing_tag = Some(1);
        });
        let (fx, fy) = bar_hit_center(SB_FWD10).unwrap();
        finger_tap(&mut a, fx, fy, 1_000);
        assert_eq!(bar_pos_ms(), Some(15_000), "+10 s while playing");
        let tag_after_fwd = UI.with(|c| c.borrow().active.as_ref().unwrap().playing_tag);
        assert_ne!(tag_after_fwd, Some(1), "+10 s must restart the stream");
        let (tx, ty) = bar_hit_center(SB_TRACK).unwrap();
        finger_tap(&mut a, tx, ty, 2_000);
        let mid = bar_pos_ms().unwrap();
        assert!((50_000..=70_000).contains(&mid), "tap mid track -> about 60 s, got {mid}");
        // Drag along the track from its middle to the right.
        let tr = UI.with(|c| c.borrow().bar.track_rect);
        let x1 = (tr.x + tr.w * 9 / 10) as f32;
        editor_event(&mut a, &InEvent { type_: InType::TouchDown, x: tx, y: ty, t_ms: 3_000, ..Default::default() });
        for i in 1..=10 {
            let x = tx + (x1 - tx) * i as f32 / 10.0;
            editor_event(&mut a, &InEvent { type_: InType::TouchMove, x, y: ty, t_ms: 3_000 + i * 30, ..Default::default() });
        }
        editor_event(&mut a, &InEvent { type_: InType::TouchUp, x: x1, y: ty, t_ms: 3_400, ..Default::default() });
        let dragged = bar_pos_ms().unwrap();
        assert!(dragged > 95_000, "drag to 90% -> about 108 s, got {dragged}");
        editor_free(&mut a);
    }

    #[test]
    fn holding_the_bar_drags_it_and_its_place_is_kept() {
        let _g = Guard::new("bar_move");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini = SessionIni {
            version: 1, notebook: nb_id.clone(), start_boot_ms: 1_000, start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000), stop_real_ms: Some(1_766_670_061_000), boot_id: "b1".to_string(),
            pages: vec![pid1], audio: Some("s_mv.m4a".to_string()), audio_ms: 120_000, offset_ms: 0, nudge_ms: 0,
            approx: false,
        };
        let ini_path = dir.join("s_mv.ini");
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id.clone(), "s_mv".to_string(), ini_path.clone(), ini.clone());
        let r0 = UI.with(|c| c.borrow().bar.rect);
        assert!(r0.y + r0.h > a.h * 9 / 10, "the bar starts at the bottom");
        let ev = |ty: InType, x: f32, y: f32, t: u32| InEvent { type_: ty, x, y, t_ms: t, ..Default::default() };
        let (tx, ty) = bar_hit_center(SB_TOGGLE).unwrap();

        // A quick drag (no hold) leaves the bar where it is and plays nothing.
        editor_event(&mut a, &ev(InType::TouchDown, tx, ty, 1_000));
        editor_event(&mut a, &ev(InType::TouchMove, tx, ty - 300.0, 1_050));
        editor_event(&mut a, &ev(InType::TouchUp, tx, ty - 300.0, 1_100));
        assert_eq!(UI.with(|c| c.borrow().bar.rect), r0, "a quick drag must not move the bar");
        assert!(!UI.with(|c| c.borrow().bar.playing));

        // Held, then dragged up: the bar follows, drawn in black and white while it moves.
        editor_event(&mut a, &ev(InType::TouchDown, tx, ty, 2_000));
        editor_event(&mut a, &ev(InType::TouchMove, tx, ty - 600.0, 2_000 + crate::session_bar::BAR_HOLD_MS + 50));
        let mid = UI.with(|c| c.borrow().bar.rect);
        assert_eq!(mid.y, r0.y - 600, "the bar follows the held finger");
        assert!(UI.with(|c| c.borrow().bar.moving));
        let px: Vec<u8> = (mid.y..mid.y + mid.h)
            .flat_map(|y| a.screen.px[(y * a.screen.stride + mid.x) as usize..][..mid.w as usize].to_vec())
            .collect();
        assert!(px.iter().all(|&v| v == 0 || v == 255), "black and white while it moves");
        editor_event(&mut a, &ev(InType::TouchMove, tx, ty - 1_000.0, 2_000 + crate::session_bar::BAR_HOLD_MS + 200));
        editor_event(&mut a, &ev(InType::TouchUp, tx, ty - 1_000.0, 2_000 + crate::session_bar::BAR_HOLD_MS + 260));
        let r1 = UI.with(|c| c.borrow().bar.rect);
        assert!((r1.y - (r0.y - 1_000)).abs() <= 3, "lands where the finger let go: {r1:?}");
        assert!(!UI.with(|c| c.borrow().bar.moving));
        assert!(!UI.with(|c| c.borrow().bar.playing), "the drag must not press Play");
        let saved = fs::read_to_string(format!("{}/{}", store_root(), SESSION_BAR_FILE)).unwrap();
        assert!(saved.starts_with("top_10k="), "{saved:?}");

        // Its buttons work at the new place.
        let (tx2, ty2) = bar_hit_center(SB_TOGGLE).unwrap();
        assert!((ty2 - (ty - 1_000.0)).abs() <= 4.0);

        // Closed and opened again (and read again from the file), it comes back where it was left.
        close_bar(&mut a);
        UI.with(|c| c.borrow_mut().bar_top = None);
        open_bar(&mut a, nb_id, "s_mv".to_string(), ini_path, ini);
        assert_eq!(UI.with(|c| c.borrow().bar.rect).y, r1.y);
        let _ = tx2;
        editor_free(&mut a);
    }

    #[test]
    fn badge_paint_does_no_disk_io_after_first_fill() {
        let _g = Guard::new("badge_cache");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s1.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&dir.join("s1.ini"), &ini).unwrap();

        // Re-open notebook: on_open fills the cache once, so subsequent paints do 0 disk scans.
        editor_open_notebook(&mut a, &nb_id);
        let scans_after_open = BADGE_DISK_SCANS.load(Ordering::Relaxed);

        let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
        let br = badge_rect_for_open_page(&a).expect("badge present from on_open cache");
        let sr = session_page_to_screen(&a, br);
        canvas_fill(&mut a.screen, full, 255);
        badges_paint(&mut a, full);
        assert!(has_dark_pixel(&a.screen, sr), "first paint draws badge");
        assert_eq!(BADGE_DISK_SCANS.load(Ordering::Relaxed), scans_after_open, "paint after open must not scan disk");

        // Remove the sessions directory from disk; subsequent paint must still serve from cache with 0 disk I/O.
        fs::remove_dir_all(&dir).unwrap();
        canvas_fill(&mut a.screen, full, 255);
        badges_paint(&mut a, full);
        assert!(has_dark_pixel(&a.screen, sr), "second paint must still draw badge from cache without disk I/O");
        assert_eq!(BADGE_DISK_SCANS.load(Ordering::Relaxed), scans_after_open);

        // After invalidation, the next lookup rescans and sees the directory is gone.
        invalidate_badge_cache();
        canvas_fill(&mut a.screen, full, 255);
        badges_paint(&mut a, full);
        assert!(!has_dark_pixel(&a.screen, sr), "after invalidation, removed sessions dir yields no badge");
        assert_eq!(BADGE_DISK_SCANS.load(Ordering::Relaxed), scans_after_open + 1);

        editor_free(&mut a);
    }

    #[test]
    fn coach_badge_on_ink_still_opens_while_bar_open() {
        let _g = Guard::new("coach_over_ink");
        let (mut a, mut nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        // Ensure a second page exists to serve as the coach feedback page.
        assert!(editor_shortcut(&mut a, SHORTCUT_NEXT_PAGE));
        assert_eq!(store_load_info(&nb_id, &mut nb), 0);
        let pid2 = nb.page_ids[1];
        assert!(editor_shortcut(&mut a, SHORTCUT_PREV_PAGE));

        // Place a coach feedback badge on pid1 pointing to pid2.
        let mut ans = crate::ai_answers::NotebookAnswers::default();
        ans.items.push(crate::ai_answers::MarkItem {
            n: 1,
            page_id: pid1,
            box_k: [250, 450, 350, 520],
            answer_page_id: pid2,
            quote: "test".to_string(),
        });
        ans.answer_pages.insert(pid2, pid1);
        assert_eq!(crate::coach_feedback::marks_save(&crate::coach_feedback::feedback_store_dir(), &nb_id, "s1", &ans), 0);
        editor_open_notebook(&mut a, &nb_id);
        let (_, cur_pid, pw, ph, _, _) = session_open_ctx(&a).unwrap();
        assert_eq!(cur_pid, pid1);

        let coach_pr = crate::ai_answers::badge_rects(&ans, pid1, pw, ph, a.dpi)[0].1;
        let cx = coach_pr.x as f32 + coach_pr.w as f32 * 0.5;
        let cy = coach_pr.y as f32 + coach_pr.h as f32 * 0.5;

        // Write session log with ink directly under the coach badge AND separate ink elsewhere.
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let s_under_badge = make_stroke(cx, cy);
        let s_free = make_stroke(1100.0, 1200.0);
        let mut log_bytes = Vec::new();
        log_bytes.extend_from_slice(LOG_MAGIC);
        rec_encode(&Rec::Anchor { t: 0, boot_ms: 1_000, real_ms: 1_766_670_001_000 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::View { t: 0, page: pid1 }, a.w, a.h, &mut log_bytes);
        rec_encode(
            &Rec::Add { t: 15_000, page: pid1, key: stroke_key(&s_under_badge), stroke: Box::new(s_under_badge) },
            a.w,
            a.h,
            &mut log_bytes,
        );
        rec_encode(
            &Rec::Add { t: 20_000, page: pid1, key: stroke_key(&s_free), stroke: Box::new(s_free) },
            a.w,
            a.h,
            &mut log_bytes,
        );
        rec_encode(&Rec::Stop { t: 30_000 }, a.w, a.h, &mut log_bytes);
        fs::write(dir.join("s_coach.log"), &log_bytes).unwrap();

        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(31_000),
            stop_real_ms: Some(1_766_670_031_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_coach.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 10_000,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&dir.join("s_coach.ini"), &ini).unwrap();

        // Open bar by tapping speaker badge.
        let br = badge_rect_for_open_page(&a).expect("speaker badge present");
        let bsr = session_page_to_screen(&a, br);
        finger_tap(&mut a, bsr.x as f32 + bsr.w as f32 * 0.5, bsr.y as f32 + bsr.h as f32 * 0.5, 100);
        assert!(bar_is_open());

        // Tap the coach badge (which sits right on top of logged ink): coach badge must win!
        let csr = session_page_to_screen(&a, coach_pr);
        finger_tap(&mut a, csr.x as f32 + csr.w as f32 * 0.5, csr.y as f32 + csr.h as f32 * 0.5, 200);
        assert_eq!(session_open_ctx(&a).map(|c| c.1), Some(pid2), "coach badge should open its feedback page");
        assert_eq!(bar_pos_ms(), Some(0), "ink-seek must not swallow the coach badge tap");

        // Return to pid1 and tap free ink -> ink-seek still works (20_000 + 10_000 - 3_000 = 27_000).
        assert!(editor_shortcut(&mut a, SHORTCUT_PREV_PAGE));
        let fsr = session_page_to_screen(&a, Rect { x: 1100, y: 1200, w: 1, h: 1 });
        finger_tap(&mut a, fsr.x as f32 + fsr.w as f32 * 0.5, fsr.y as f32 + fsr.h as f32 * 0.5, 300);
        assert_eq!(bar_pos_ms(), Some(27_000));

        // Zoom in ~2.44x: a tap 2 mm away in page coordinates is ~4.9 mm on screen (> 3 mm), so it must NOT hit;
        // a tap 1 mm away in page coordinates is ~2.44 mm on screen (< 3 mm), so it MUST hit.
        for _ in 0..4 {
            assert!(editor_shortcut(&mut a, SHORTCUT_ZOOM_IN));
        }
        let far_off = mm_to_px(2.0, a.dpi).round() as i32;
        let far_sr = session_page_to_screen(&a, Rect { x: 1100, y: 1200 + far_off, w: 1, h: 1 });
        UI.with(|c| c.borrow_mut().bar.pos_ms = 0);
        finger_tap(&mut a, far_sr.x as f32, far_sr.y as f32, 400);
        assert_eq!(bar_pos_ms(), Some(0), "tap > 3 mm on screen when zoomed in must not seek");

        let near_off = mm_to_px(1.0, a.dpi).round() as i32;
        let near_sr = session_page_to_screen(&a, Rect { x: 1100, y: 1200 + near_off, w: 1, h: 1 });
        finger_tap(&mut a, near_sr.x as f32, near_sr.y as f32, 500);
        assert_eq!(bar_pos_ms(), Some(27_000), "tap < 3 mm on screen when zoomed in must seek");

        editor_free(&mut a);
    }

    #[test]
    fn positions_within_one_second_do_not_redraw() {
        let _g = Guard::new("pos_1hz");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s_pos.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_pos.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id, "s_pos".to_string(), ini_path, ini);

        let tag = 100_555u64;
        let (bar_rect, track_rect, time_rect) = UI.with(|c| {
            let mut st = c.borrow_mut();
            st.bar.pos_ms = 1_000;
            st.bar.playing = true;
            let act = st.active.as_mut().unwrap();
            act.avail = true;
            act.playing_tag = Some(tag);
            (st.bar.rect, st.bar.track_rect, st.bar.time_rect)
        });

        for ms in [1_250u64, 1_500, 1_750, 1_999] {
            a.dirty = RECT_EMPTY;
            tick_audio_events(&mut a, vec![AudioEvent::Position(tag, ms)]);
            assert_eq!(bar_pos_ms(), Some(ms), "pos_ms must update on every Position");
            assert!(rect_is_empty(a.dirty), "Position({ms}) within same second must not redraw");
        }

        // Crossing to 2_000 ms must redraw only track + time (Ui), not the whole bar.
        a.dirty = RECT_EMPTY;
        tick_audio_events(&mut a, vec![AudioEvent::Position(tag, 2_000)]);
        assert_eq!(bar_pos_ms(), Some(2_000));
        assert!(!rect_is_empty(a.dirty), "Crossing second boundary must redraw");
        assert_eq!(a.dirty_mode, RefreshMode::Ui);
        assert!(rect_overlaps(a.dirty, track_rect) && rect_overlaps(a.dirty, time_rect));
        assert!(a.dirty.h < bar_rect.h, "progress redraw ({:?}) must be smaller than whole bar ({:?})", a.dirty, bar_rect);

        editor_free(&mut a);
    }

    #[test]
    fn action_start_failure_shows_toast() {
        let _g = Guard::new("start_fail_toast");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();

        // Force Io error by placing a regular file where sessions/ directory would be created.
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        fs::write(&dir, b"not a dir").unwrap();

        a.toast.clear();
        assert!(editor_shortcut(&mut a, SHORTCUT_SESSION));
        assert!(session_active().is_none());
        assert_eq!(a.toast.as_str(), "Could not start a session.");

        // Remove the blocker and start a session on another notebook to force AlreadyRunning.
        fs::remove_file(&dir).unwrap();
        let mut nb2 = NotebookInfo::default();
        assert_eq!(store_create("Other", "", PAPER_BLANK, &mut nb2), 0);
        let page2 = page_new(1860, 2480, PAPER_BLANK);
        session_start(nb2.id.as_str(), nb2.page_ids[0], &page2).unwrap();

        a.toast.clear();
        assert!(editor_shortcut(&mut a, SHORTCUT_SESSION));
        assert_eq!(session_active().unwrap().nb_id, nb2.id.as_str());
        assert_eq!(a.toast.as_str(), "A session is already running.");

        editor_free(&mut a);
    }

    #[test]
    fn finished_resets_pos_and_play_at_end_restarts_from_zero() {
        let _g = Guard::new("finished_reset");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s_fin.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_fin.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id, "s_fin".to_string(), ini_path, ini);

        let tag = 100_777u64;
        UI.with(|c| {
            let mut st = c.borrow_mut();
            st.bar.pos_ms = 59_500;
            st.bar.playing = true;
            let act = st.active.as_mut().unwrap();
            act.avail = true;
            act.playing_tag = Some(tag);
        });

        tick_audio_events(&mut a, vec![AudioEvent::Finished(tag)]);
        assert_eq!(bar_pos_ms(), Some(0), "Finished must reset pos_ms to 0");
        assert!(!UI.with(|c| c.borrow().bar.playing));

        // Also: if paused at pos >= dur, tapping Play (Toggle) restarts from 0.
        UI.with(|c| {
            let mut st = c.borrow_mut();
            st.bar.pos_ms = st.bar.dur_ms;
            st.bar.playing = false;
        });
        let (tx, ty) = bar_hit_center(SB_TOGGLE).expect("toggle button");
        finger_tap(&mut a, tx, ty, 500);
        assert_eq!(bar_pos_ms(), Some(0), "Play at end must restart from 0");

        editor_free(&mut a);
    }

    #[test]
    fn link_making_strip_blocks_bar_down() {
        let _g = Guard::new("lm_blocks_bar");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s_lm.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_lm.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id, "s_lm".to_string(), ini_path, ini);

        let (tx, ty) = bar_hit_center(SB_TOGGLE).expect("toggle button");
        let ev = InEvent { type_: InType::TouchDown, x: tx, y: ty, t_ms: 100, ..Default::default() };
        assert!(!session_bar_blocked(&a, tx as i32, ty as i32));

        // Arm link-making strip: session bar must yield so strip buttons stay reachable.
        assert!(editor_shortcut(&mut a, SHORTCUT_ADD_LINK));
        assert!(session_bar_blocked(&a, tx as i32, ty as i32));
        assert!(!down(&mut a, &ev));

        editor_free(&mut a);
    }

    fn pen_stroke(a: &mut App, x0: f32, y0: f32, x1: f32, y1: f32, t0: u32) {
        let down = InEvent { type_: InType::PenDown, x: x0, y: y0, pressure: 0.6, t_ms: t0, ..Default::default() };
        let m1 = InEvent {
            type_: InType::PenMove,
            x: (x0 + x1) * 0.5,
            y: (y0 + y1) * 0.5,
            pressure: 0.6,
            t_ms: t0 + 15,
            ..Default::default()
        };
        let m2 = InEvent { type_: InType::PenMove, x: x1, y: y1, pressure: 0.6, t_ms: t0 + 30, ..Default::default() };
        let up = InEvent { type_: InType::PenUp, x: x1, y: y1, pressure: 0.0, t_ms: t0 + 45, ..Default::default() };
        editor_event(a, &down);
        editor_event(a, &m1);
        editor_event(a, &m2);
        editor_event(a, &up);
    }

    fn make_long_stroke(x0: f32, y0: f32, seed: u32) -> Stroke {
        let mut params = ToolParams::default();
        tool_params_default(TOOL_BALLPOINT, &mut params);
        let mut s = stroke_new(TOOL_BALLPOINT, &params, seed);
        for i in 0..8u32 {
            stroke_append(
                &mut s,
                &PenSample {
                    x: x0 + i as f32 * 10.0,
                    y: y0 + i as f32 * 4.0,
                    pressure: 0.7,
                    t_ms: i * 10,
                    ..Default::default()
                },
                300.0,
            );
        }
        *s
    }

    #[test]
    fn replay_never_changes_page_strokes() {
        let _g = Guard::new("replay_non_destructive");
        let (mut a, mut nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        assert!(editor_shortcut(&mut a, SHORTCUT_NEXT_PAGE));
        assert_eq!(store_load_info(&nb_id, &mut nb), 0);
        let pid2 = nb.page_ids[1];
        assert!(editor_shortcut(&mut a, SHORTCUT_PREV_PAGE));

        // Draw 2 live strokes on pid1 and save to disk.
        pen_stroke(&mut a, 200.0, 400.0, 340.0, 420.0, 10);
        pen_stroke(&mut a, 200.0, 520.0, 340.0, 540.0, 100);
        editor_save_now(&mut a);

        let before_seeds: Vec<u32> = session_with_open_page(&a, |_, _, p| {
            p.strokes.iter().map(|s| s.seed).collect()
        })
        .expect("open page");
        assert_eq!(before_seeds.len(), 2);

        let page1_path = PathBuf::from(store_root())
            .join("notebooks")
            .join(&nb_id)
            .join(format!("p{pid1}.qpg"));
        let page2_path = PathBuf::from(store_root())
            .join("notebooks")
            .join(&nb_id)
            .join(format!("p{pid2}.qpg"));
        let page1_bytes_before = fs::read(&page1_path).expect("page1 qpg must exist");
        let page2_bytes_before = fs::read(&page2_path).ok();

        // Build a session log with adds, a removal, and a page turn to pid2.
        let s0 = make_long_stroke(600.0, 600.0, 101);
        let s1 = make_long_stroke(900.0, 900.0, 102);
        let s2 = make_long_stroke(700.0, 1200.0, 103);
        let s3 = make_long_stroke(1100.0, 1300.0, 104);
        let k0 = stroke_key(&s0);

        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let mut log_bytes = Vec::new();
        log_bytes.extend_from_slice(LOG_MAGIC);
        rec_encode(&Rec::Anchor { t: 0, boot_ms: 1_000, real_ms: 1_766_670_001_000 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::View { t: 0, page: pid1 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Add { t: 0, page: pid1, key: k0, stroke: Box::new(s0) }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Add { t: 500, page: pid1, key: stroke_key(&s1), stroke: Box::new(s1) }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Remove { t: 1_000, page: pid1, key: k0 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::View { t: 1_500, page: pid2 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Add { t: 1_500, page: pid2, key: stroke_key(&s2), stroke: Box::new(s2) }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Add { t: 1_800, page: pid2, key: stroke_key(&s3), stroke: Box::new(s3) }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Stop { t: 3_000 }, a.w, a.h, &mut log_bytes);
        fs::write(dir.join("s_rep.log"), &log_bytes).unwrap();

        let ini_path = dir.join("s_rep.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(4_000),
            stop_real_ms: Some(1_766_670_004_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1, pid2],
            audio: Some("s_rep.m4a".to_string()),
            audio_ms: 10_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id.clone(), "s_rep".to_string(), ini_path, ini);

        // Tap Replay ink button.
        let (rx, ry) = bar_hit_center(SB_REPLAY).expect("replay button");
        finger_tap(&mut a, rx, ry, 200);
        assert!(replay_is_active(), "Replay button must activate replay overlay");
        assert_eq!(replay_page_id(), Some(pid1));
        assert!(has_dark_pixel(&a.screen, Rect { x: 580, y: 580, w: 120, h: 80 }), "s0 must be visible at t=0");
        assert!(!has_dark_pixel(&a.screen, Rect { x: 880, y: 880, w: 120, h: 80 }), "s1 must not appear yet at t=0");

        // Drive playback with synthetic AudioEvent::Position events.
        let tag = 100_901u64;
        UI.with(|c| {
            let mut st = c.borrow_mut();
            st.bar.playing = true;
            let act = st.active.as_mut().unwrap();
            act.avail = true;
            act.playing_tag = Some(tag);
        });

        // Batching: a small advance (< 250 ms) is batched without refreshing.
        a.dirty = RECT_EMPTY;
        tick_audio_events(&mut a, vec![AudioEvent::Position(tag, 100)]);
        assert!(rect_is_empty(a.dirty), "sub-batch advance must not refresh");

        // Step 1: t=500 adds s1 -> Fast refresh on small bbox (no removal, same page).
        a.dirty = RECT_EMPTY;
        tick_audio_events(&mut a, vec![AudioEvent::Position(tag, 500)]);
        assert!(has_dark_pixel(&a.screen, Rect { x: 880, y: 880, w: 120, h: 80 }), "s1 must appear at t=500");
        assert!(!rect_is_empty(a.dirty));
        assert_eq!(a.dirty_mode, RefreshMode::Fast, "added ink must use Fast refresh");
        assert!(a.dirty.w < a.w / 2 && a.dirty.h < a.h / 2, "added ink refresh must be small bbox: {:?}", a.dirty);

        // Step 2: t=1000 removes s0 -> Ui refresh, s0 gone, s1 still present.
        a.dirty = RECT_EMPTY;
        tick_audio_events(&mut a, vec![AudioEvent::Position(tag, 1_000)]);
        assert!(!has_dark_pixel(&a.screen, Rect { x: 580, y: 580, w: 120, h: 80 }), "s0 must be erased at t=1000");
        assert!(has_dark_pixel(&a.screen, Rect { x: 880, y: 880, w: 120, h: 80 }), "s1 must remain at t=1000");
        assert_eq!(a.dirty_mode, RefreshMode::Ui, "removal must use Ui refresh");

        // Step 3: t=1500 turns view to pid2 -> overlay shows pid2 while live editor stays on pid1.
        a.dirty = RECT_EMPTY;
        tick_audio_events(&mut a, vec![AudioEvent::Position(tag, 1_500)]);
        assert_eq!(replay_page_id(), Some(pid2), "overlay must follow view_at to pid2");
        assert_eq!(session_open_ctx(&a).map(|c| c.1), Some(pid1), "live editor page must stay pid1");
        assert!(has_dark_pixel(&a.screen, Rect { x: 680, y: 1180, w: 120, h: 80 }), "s2 on pid2 must appear");
        assert_eq!(a.dirty_mode, RefreshMode::Ui, "page turn must use Ui refresh");

        // Step 4: t=1800 adds s3 on pid2 -> Fast refresh on small bbox (within second 1).
        a.dirty = RECT_EMPTY;
        tick_audio_events(&mut a, vec![AudioEvent::Position(tag, 1_800)]);
        assert!(has_dark_pixel(&a.screen, Rect { x: 1080, y: 1280, w: 120, h: 80 }), "s3 on pid2 must appear");
        assert_eq!(a.dirty_mode, RefreshMode::Fast, "incremental add on pid2 must use Fast refresh");

        // Close bar with X -> exits replay and restores live page with Ui refresh.
        a.dirty = RECT_EMPTY;
        let (cx, cy) = bar_hit_center(SB_CLOSE).expect("close button");
        finger_tap(&mut a, cx, cy, 400);
        assert!(!replay_is_active());
        assert!(!bar_is_open());
        assert_eq!(a.dirty_mode, RefreshMode::Ui);
        assert!(has_dark_pixel(&a.screen, Rect { x: 190, y: 390, w: 160, h: 50 }), "live stroke must be restored");

        // Live page strokes and on-disk page files must be untouched.
        let after_seeds: Vec<u32> = session_with_open_page(&a, |_, _, p| {
            p.strokes.iter().map(|s| s.seed).collect()
        })
        .expect("open page");
        assert_eq!(after_seeds, before_seeds, "live page strokes must be identical after replay");
        let page1_bytes_after = fs::read(&page1_path).expect("page1 qpg");
        assert_eq!(page1_bytes_after, page1_bytes_before, "page1 .qpg bytes must be identical");
        let page2_bytes_after = fs::read(&page2_path).ok();
        assert_eq!(page2_bytes_after, page2_bytes_before, "page2 .qpg bytes must be identical");

        editor_free(&mut a);
    }

    #[test]
    fn replay_pen_input_ignored() {
        let _g = Guard::new("replay_pen_ignored");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];

        // One live stroke before replay.
        pen_stroke(&mut a, 250.0, 450.0, 400.0, 470.0, 10);
        let count_before = session_with_open_page(&a, |_, _, p| p.strokes.len()).unwrap();
        assert_eq!(count_before, 1);

        let s0 = make_long_stroke(600.0, 600.0, 201);
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let mut log_bytes = Vec::new();
        log_bytes.extend_from_slice(LOG_MAGIC);
        rec_encode(&Rec::Anchor { t: 0, boot_ms: 1_000, real_ms: 1_766_670_001_000 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::View { t: 0, page: pid1 }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Add { t: 5_000, page: pid1, key: stroke_key(&s0), stroke: Box::new(s0) }, a.w, a.h, &mut log_bytes);
        rec_encode(&Rec::Stop { t: 10_000 }, a.w, a.h, &mut log_bytes);
        fs::write(dir.join("s_ign.log"), &log_bytes).unwrap();

        let ini_path = dir.join("s_ign.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(11_000),
            stop_real_ms: Some(1_766_670_011_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_ign.m4a".to_string()),
            audio_ms: 30_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id, "s_ign".to_string(), ini_path, ini);

        // Start replay.
        let (rx, ry) = bar_hit_center(SB_REPLAY).expect("replay button");
        finger_tap(&mut a, rx, ry, 200);
        assert!(replay_is_active());

        // Attempt a pen stroke on the page while replaying -> must be ignored.
        pen_stroke(&mut a, 500.0, 700.0, 900.0, 750.0, 300);
        let count_during = session_with_open_page(&a, |_, _, p| p.strokes.len()).unwrap();
        assert_eq!(count_during, 1, "pen input during replay must not add strokes to live page");

        // Attempt a finger tap directly on logged ink -> must be ignored (no seek).
        finger_tap(&mut a, 610.0, 604.0, 400);
        assert_eq!(bar_pos_ms(), Some(0), "finger tap on page during replay must be ignored");
        assert!(replay_is_active());

        // Bar controls (Close X) must still work while replaying.
        let (cx, cy) = bar_hit_center(SB_CLOSE).expect("close button");
        finger_tap(&mut a, cx, cy, 500);
        assert!(!replay_is_active());
        assert!(!bar_is_open());

        // After closing replay, normal pen input works again.
        pen_stroke(&mut a, 500.0, 900.0, 800.0, 920.0, 600);
        let count_after = session_with_open_page(&a, |_, _, p| p.strokes.len()).unwrap();
        assert_eq!(count_after, 2, "pen input must work again after closing replay");

        editor_free(&mut a);
    }

    #[test]
    fn tick_with_bar_closed_preserves_anki_audio_events() {
        let _g = Guard::new("anki_events");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s_anki.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_anki.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();

        let _ = audio_events();
        crate::audio::push_event_for_test(AudioEvent::Finished(42));
        tick(&mut a);
        assert_eq!(
            audio_events(),
            vec![AudioEvent::Finished(42)],
            "session_ui::tick must not drain shared audio events while bar is closed"
        );

        crate::audio::push_event_for_test(AudioEvent::Finished(43));
        open_bar(&mut a, nb_id, "s_anki".to_string(), ini_path, ini);
        tick(&mut a);
        assert_eq!(
            audio_events(),
            vec![AudioEvent::Finished(43)],
            "open_bar and idle bar tick must not drain Anki audio events when no session audio is active"
        );

        editor_free(&mut a);
    }

    #[test]
    fn nudge_preserves_reattached_audio_fields() {
        let _g = Guard::new("nudge_reattach");
        let (mut a, nb) = make_app();
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();
        let ini_path = dir.join("s_nr.ini");
        let ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 1_000,
            start_real_ms: 1_766_670_001_000,
            stop_boot_ms: Some(61_000),
            stop_real_ms: Some(1_766_670_061_000),
            boot_id: "b1".to_string(),
            pages: vec![pid1],
            audio: Some("s_nr.m4a".to_string()),
            audio_ms: 60_000,
            offset_ms: 1_000,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &ini).unwrap();
        open_bar(&mut a, nb_id, "s_nr".to_string(), ini_path.clone(), ini.clone());

        // Simulate re-attach changing audio fields on disk while the bar is open.
        let mut reattached = ini;
        reattached.audio = Some("s_nr.mp3".to_string());
        reattached.audio_ms = 90_000;
        reattached.offset_ms = -2_500;
        reattached.approx = true;
        reattached.nudge_ms = 0;
        session_ini_write(&ini_path, &reattached).unwrap();

        let (nx, ny) = bar_hit_center(SB_NUDGE_PLUS).expect("nudge+ hit");
        finger_tap(&mut a, nx, ny, 200);

        let on_disk = session_ini_read(&ini_path).expect("ini on disk");
        assert_eq!(on_disk.audio.as_deref(), Some("s_nr.mp3"), "nudge must not clobber re-attached audio");
        assert_eq!(on_disk.audio_ms, 90_000);
        assert_eq!(on_disk.offset_ms, -2_500);
        assert!(on_disk.approx);
        assert!(!bar_is_open(), "bar should close when re-attached audio changed on disk");

        // Also test normal nudge updates the rendered clock+nudge label.
        open_bar(&mut a, on_disk.notebook.clone(), "s_nr".to_string(), ini_path.clone(), on_disk.clone());
        let before_nudge = UI.with(|c| crate::session_bar::bar_time_text(c.borrow().bar.pos_ms, c.borrow().bar.dur_ms, c.borrow().bar.nudge_ms));
        let (nx, ny) = bar_hit_center(SB_NUDGE_PLUS).expect("nudge+ hit");
        finger_tap(&mut a, nx, ny, 250);
        let after_nudge = UI.with(|c| crate::session_bar::bar_time_text(c.borrow().bar.pos_ms, c.borrow().bar.dur_ms, c.borrow().bar.nudge_ms));
        assert_ne!(before_nudge, after_nudge, "nudge tap must change bar clock label text");
        assert!(after_nudge.contains("+1.0 s") || after_nudge.contains("+0.5 s"), "got {after_nudge:?}");

        editor_free(&mut a);
    }

    #[test]
    fn stop_needs_a_second_tap() {
        let _g = Guard::new("stop_confirm");
        let (mut a, _nb) = make_app();
        test_clock_set(100_000, 1_766_670_100_000, "b1");
        session_action(&mut a);
        assert!(session_active().is_some());

        // First tap only asks.
        a.toast.clear();
        session_action(&mut a);
        assert!(session_active().is_some(), "one tap must not stop the session");
        assert_eq!(a.toast.as_str(), "Stop the session? Tap Session again to stop.");

        // A late second tap asks again instead of stopping.
        UI.with(|c| {
            c.borrow_mut().stop_armed =
                Some(std::time::Instant::now() - std::time::Duration::from_millis(STOP_CONFIRM_MS + 500))
        });
        session_action(&mut a);
        assert!(session_active().is_some(), "a tap after the window must ask again");

        // A second tap within the window stops.
        session_action(&mut a);
        assert!(session_active().is_none());
        assert!(a.toast.as_str().starts_with("Session stopped"), "got {:?}", a.toast.as_str());

        // A new session starts unarmed: its first Stop tap asks again.
        session_action(&mut a);
        assert!(session_active().is_some());
        session_action(&mut a);
        assert!(session_active().is_some());
        session_action(&mut a);
        assert!(session_active().is_none());
        editor_free(&mut a);
    }

    #[test]
    fn auto_stop_shows_toast() {
        let _g = Guard::new("auto_stop_toast");
        let (mut a, _nb) = make_app();
        test_clock_set(100_000, 1_766_670_100_000, "b1");

        // 1. 2-hour cap auto-stop toast.
        session_action(&mut a);
        assert!(session_active().is_some());
        a.toast.clear();
        test_clock_set(100_000 + crate::session::SESSION_MAX_MS, 1_766_670_100_000 + crate::session::SESSION_MAX_MS as i64, "b1");
        crate::session::session_tick();
        tick(&mut a);
        assert!(session_active().is_none());
        assert_eq!(a.toast.as_str(), "Session stopped: time limit reached.");

        // 2. 64 MiB log size cap auto-stop toast.
        test_clock_set(8_500_000, 1_766_679_000_000, "b1");
        session_action(&mut a);
        assert!(session_active().is_some());
        a.toast.clear();
        crate::session::test_set_written_bytes(crate::session::SESSION_LOG_MAX_BYTES);
        crate::session::session_tick();
        tick(&mut a);
        assert!(session_active().is_none());
        assert_eq!(a.toast.as_str(), "Session stopped: time limit reached.");

        // 3. Notebook close while running toast.
        test_clock_set(9_000_000, 1_766_680_000_000, "b1");
        session_action(&mut a);
        assert!(session_active().is_some());
        a.toast.clear();
        test_clock_set(9_000_000 + 180_000, 1_766_680_180_000, "b1");
        editor_free(&mut a);
        assert!(session_active().is_none());
        assert_eq!(a.toast.as_str(), "Session stopped (3 min).");
    }
}

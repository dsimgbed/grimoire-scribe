//! In-app UI for ink + audio sessions (fork: Sessions).
//!
//! State, editor hooks, top-left status pill, cached page speaker badge, audio playback polling,
//! nudge persistence to `<sid>.ini`, and tap-on-ink seek with 3 s lead. Pure bar layout/draw/pointer
//! live in `crate::session_bar`.
//!
//! Part B will wire `SbResult::Replay` to the non-destructive replay overlay.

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
    ed, session_bar_blocked, session_coach_top_right, session_open_ctx, session_page_to_screen,
    session_redraw, session_screen_to_page, session_with_open_page, Owner,
};
use crate::prelude::*;
use crate::session::{
    session_active, session_cache_bump, session_cache_gen, session_ini_read, session_ini_write,
    session_start, session_stop, sessions_dir, SessionErr, SessionIni,
};
use crate::session_align::audio_pos_ms;
pub use crate::session_bar::{
    bar_draw_into, bar_layout, bar_pointer, bar_progress_rect, track_ms_at_x, SbResult, SessionBar,
    JUMP_STEP_MS, NUDGE_STEP_MS,
};
use crate::session_log::log_decode;
use crate::session_replay::{ink_time_at, replay_load, Replay};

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
}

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
        let mins = (info.elapsed_ms / 60_000) as i32;
        let old_rect = UI.with(|c| c.borrow_mut().pill_shown.take().map(|(_, _, r)| r));
        session_stop();
        invalidate_badge_cache();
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

/// Draws the bottom session player bar when open.
pub fn bar_draw(a: &mut App, r: Rect) {
    UI.with(|c| {
        let mut st = c.borrow_mut();
        bar_draw_into(&mut st.bar, a, r);
    });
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

    fn poll_events(&mut self, bar: &mut SessionBar, events: Vec<AudioEvent>) -> (Rect, Option<AudioToast>) {
        if !self.avail {
            return (RECT_EMPTY, None);
        }
        let mut dirty = RECT_EMPTY;
        let mut toast: Option<AudioToast> = None;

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

        (dirty, toast)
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
                        let from_ms = if bar.dur_ms > 0 && bar.pos_ms >= bar.dur_ms { 0 } else { bar.pos_ms };
                        act.start_play(from_ms, bar);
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
            invalidate_badge_cache();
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

    // 2. Audio events + headphones polling while the player bar is open.
    tick_audio_events(a, audio_events());
}

fn tick_audio_events(a: &mut App, events: Vec<AudioEvent>) {
    let (bar_dirty, toast) = UI.with(|c| {
        let mut st = c.borrow_mut();
        let UiState { bar, active, .. } = &mut *st;
        if !bar.open {
            return (RECT_EMPTY, None);
        }
        let Some(act) = active.as_mut() else { return (RECT_EMPTY, None) };
        act.poll_events(bar, events)
    });
    if !rect_is_empty(bar_dirty) {
        session_redraw(a, bar_dirty, RefreshMode::Ui);
    }
    show_audio_toast(a, toast);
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

/// Called when a notebook closes (`close_notebook`): stops audio, disarms stream, closes the bar,
/// and clears cached badge metadata.
pub fn on_close() {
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
mod tests {
    use super::*;
    use crate::editor::{
        editor_event, editor_free, editor_init, editor_open_notebook, editor_shortcut, session_page_to_screen,
    };
    use crate::session::{
        session_active, session_ini_read, session_ini_write, session_stop, sessions_dir, test_clock_clear,
        test_clock_set, SessionIni,
    };
    use crate::session_bar::{SB_NUDGE_MINUS, SB_NUDGE_PLUS, SB_TOGGLE};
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
}

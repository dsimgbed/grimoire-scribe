//! Google Drive sync sheet: last sync time (relative), counts, error line, "Sync now",
//! and "Phone sign-in" full-width QR code. // fork: Drive sync
//!
//! Security: the phone sign-in QR payload holds OAuth secrets. It is computed only when the user
//! taps "Phone sign-in", never logged or exposed through probes, and cleared immediately when
//! returning from the QR view or closing the sheet.

use crate::drivesync_job::{
    drivesync_env, drivesync_phone_payload, drivesync_read_last, LastSync,
};
use crate::ffi_qr::*;
use crate::prelude::*;
use std::path::{Path, PathBuf};

const DS_SYNC: i32 = 1;
const DS_PHONE: i32 = 2;
const DS_CLOSE: i32 = 3;
const DS_QR_BACK: i32 = 4;

const DS_NAMES: [(i32, &str); 4] = [
    (DS_SYNC, "sync.now"),
    (DS_PHONE, "sync.phone"),
    (DS_CLOSE, "sync.close"),
    (DS_QR_BACK, "sync.qr_back"),
];

/// Fallback max QR version when a real-world Google OAuth payload exceeds `ui_qr`'s v10 limit.
const QR_FALLBACK_MAX_VERSION: i32 = 25;
const QR_FALLBACK_QUIET: i32 = 4;
const QR_FALLBACK_BUF: usize = qrcodegen_buffer_len_for_version(QR_FALLBACK_MAX_VERSION as usize);

#[derive(Default)]
pub struct DriveSyncSheet {
    pub open: bool,
    pub sync_dir: PathBuf,
    pub last: Option<LastSync>,
    pub show_qr: bool,
    /// Populated only after tapping "Phone sign-in"; cleared on Back / Close. Never logged!
    qr_payload: Option<String>,
    /// Last drawn QR symbol rect (for `library.sync.qr` probe).
    pub qr_rect: Rect,
    /// Whether the last drawn QR matched `qr_payload` via `ui_qr_matches`.
    qr_matches: bool,
    /// Last rendered status strings (for probes).
    drawn_time: String,
    drawn_counts: String,
    drawn_deferred: String,
    drawn_error: String,
    pub rect: Rect,
    hits: HitList,
    press: Press,
    has_pressed: bool,
    pressed: Hit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DsResult {
    None,
    Close,
    Changed,
    SyncNow,
}

/// Formats `last_time` (unix seconds) relative to `now` (unix seconds) for the Sync sheet.
pub fn drivesync_relative_time(last_time: i64, now: i64) -> String {
    if last_time <= 0 {
        // TRANSLATORS: the Drive Sync sheet's status line (about 1500 px at 44 px) before any sync has run.
        return tr("Last sync: never").to_string();
    }
    let diff = now.saturating_sub(last_time).max(0);
    if diff < 60 {
        // TRANSLATORS: the Drive Sync sheet's status line (about 1500 px at 44 px) when the last sync was under a minute ago.
        tr("Last sync: just now").to_string()
    } else if diff < 3600 {
        let mins = (diff / 60) as i32;
        cformat!(
            // TRANSLATORS: the Drive Sync sheet's status line (about 1500 px at 44 px): %d is how many minutes ago the last sync ran.
            ng_("Last sync: %d minute ago", "Last sync: %d minutes ago", mins as i64),
            mins
        )
    } else if diff < 86_400 {
        let hours = (diff / 3600) as i32;
        cformat!(
            // TRANSLATORS: the Drive Sync sheet's status line (about 1500 px at 44 px): %d is how many hours ago the last sync ran.
            ng_("Last sync: %d hour ago", "Last sync: %d hours ago", hours as i64),
            hours
        )
    } else {
        let days = (diff / 86_400) as i32;
        cformat!(
            // TRANSLATORS: the Drive Sync sheet's status line (about 1500 px at 44 px): %d is how many days ago the last sync ran.
            ng_("Last sync: %d day ago", "Last sync: %d days ago", days as i64),
            days
        )
    }
}

/// Formats the counts summary line for the Sync sheet from `last`.
pub fn drivesync_counts_line(last: &LastSync) -> String {
    let mut parts: Vec<String> = Vec::new();
    if last.uploaded > 0 {
        // TRANSLATORS: part of the Drive Sync sheet's counts line: how many files were uploaded to Google Drive.
        parts.push(cformat!(tr("Uploaded %d"), last.uploaded as i32));
    }
    if last.downloaded > 0 {
        // TRANSLATORS: part of the Drive Sync sheet's counts line: how many files were downloaded from Google Drive.
        parts.push(cformat!(tr("Downloaded %d"), last.downloaded as i32));
    }
    if last.merged > 0 {
        // TRANSLATORS: part of the Drive Sync sheet's counts line: how many files were merged between Kindle and phone.
        parts.push(cformat!(tr("Merged %d"), last.merged as i32));
    }
    if last.conflicts > 0 {
        parts.push(cformat!(
            // TRANSLATORS: part of the Drive Sync sheet's counts line: how many conflict copies were created.
            ng_("%d conflict", "%d conflicts", last.conflicts as i64),
            last.conflicts as i32
        ));
    }
    if last.trashed > 0 {
        // TRANSLATORS: part of the Drive Sync sheet's counts line: how many deleted files were moved to trash.
        parts.push(cformat!(tr("Trashed %d"), last.trashed as i32));
    }
    if !parts.is_empty() {
        return parts.join(", ");
    }
    if last.skipped_busy > 0 {
        // TRANSLATORS: the Drive Sync sheet's counts line when no files transferred and the open notebook was skipped.
        return tr("Open notebook skipped").to_string();
    }
    if last.error.is_empty()
        && last.failed_count == 0
        && last.deferred_big == 0
        && !last.needs_update
        && last.time > 0
    {
        // TRANSLATORS: the Drive Sync sheet's counts line when the last sync found nothing to upload or download.
        return tr("Up to date").to_string();
    }
    String::new()
}

/// The Sync sheet's line about files held back for "Sync now", or `None` when there are none.
pub fn drivesync_deferred_line(last: &LastSync) -> Option<String> {
    (last.deferred_big > 0).then(|| {
        cformat!(
            // TRANSLATORS: a line on the Drive Sync sheet (about 1400 px at 44 px): %d is how many files the last sync held back; the "Sync now" button transfers them.
            ng_("%d file waits for Sync now", "%d files wait for Sync now", last.deferred_big as i64),
            last.deferred_big as i32
        )
    })
}

/// Formats the error line for the Sync sheet, or `None` when the last run had no error.
pub fn drivesync_error_line(last: &LastSync) -> Option<String> {
    if last.needs_update {
        // TRANSLATORS: error line on the Drive Sync sheet when Drive's sync.ini requires a newer Grimoire build.
        return Some(tr("Update Grimoire to keep syncing").to_string());
    }
    match last.error.as_str() {
        "" => (last.failed_count > 0)
            .then(|| crate::drivesync_job::drivesync_failed_line(last.failed_count)),
        // TRANSLATORS: error line on the Drive Sync sheet when OAuth credentials are invalid or revoked.
        "NeedsSignIn" => Some(tr("Sync needs sign-in").to_string()),
        // TRANSLATORS: error line on the Drive Sync sheet when the Kindle had no network connection.
        "NoNetwork" => Some(tr("No network").to_string()),
        "Timeout" => Some(crate::drivesync_job::drivesync_slow_line().to_string()),
        // TRANSLATORS: error line on the Drive Sync sheet when Google Drive storage quota is full.
        "Quota" => Some(tr("Google Drive storage full").to_string()),
        // TRANSLATORS: error line on the Drive Sync sheet when Google Drive returned an HTTP error.
        "Http" => Some(tr("Google Drive error").to_string()),
        // TRANSLATORS: error line on the Drive Sync sheet for any other sync failure; grimoire.log is a file name.
        _ => Some(tr("Sync failed (see grimoire.log)").to_string()),
    }
}

fn clear_qr_secret(s: &mut DriveSyncSheet) {
    s.show_qr = false;
    if let Some(mut p) = s.qr_payload.take() {
        // Overwrite buffer before drop so secrets do not linger.
        // SAFETY: replacing UTF-8 bytes with ASCII zeros keeps valid UTF-8.
        unsafe {
            for b in p.as_bytes_mut() {
                *b = b'0';
            }
        }
    }
    s.qr_rect = RECT_EMPTY;
    s.qr_matches = false;
}

/// Opens the Drive Sync sheet for the default `<store_root()>/sync` directory.
pub fn drivesync_sheet_open(s: &mut DriveSyncSheet) {
    drivesync_sheet_open_at(s, &drivesync_env().sync_dir);
}

/// Opens the Drive Sync sheet reading `last.ini` from `sync_dir` (QR always starts hidden).
pub fn drivesync_sheet_open_at(s: &mut DriveSyncSheet, sync_dir: &Path) {
    clear_qr_secret(s);
    s.sync_dir = sync_dir.to_path_buf();
    s.last = drivesync_read_last(sync_dir);
    s.open = true;
    s.has_pressed = false;
    s.drawn_time.clear();
    s.drawn_counts.clear();
    s.drawn_deferred.clear();
    s.drawn_error.clear();
}

/// Reloads `last.ini` while the sheet stays open (e.g. after a background sync completes).
pub fn drivesync_sheet_refresh(s: &mut DriveSyncSheet) {
    if !s.open {
        return;
    }
    s.last = drivesync_read_last(&s.sync_dir);
}

/// Closes the Drive Sync sheet and scrubs any loaded QR payload.
pub fn drivesync_sheet_close(s: &mut DriveSyncSheet) {
    clear_qr_secret(s);
    s.open = false;
    s.has_pressed = false;
    s.rect = RECT_EMPTY;
    hits_clear(&mut s.hits);
}

/// Handles a Back press while the sheet is open: returns from QR view to status view, or closes.
pub fn drivesync_sheet_back(s: &mut DriveSyncSheet) -> DsResult {
    if !s.open {
        return DsResult::None;
    }
    if s.show_qr {
        clear_qr_secret(s);
        DsResult::Changed
    } else {
        drivesync_sheet_close(s);
        DsResult::Close
    }
}

fn encode_fallback_qr(text: &str, qr: &mut [u8; QR_FALLBACK_BUF]) -> bool {
    let bytes = text.as_bytes();
    let cut = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let mut z = Vec::with_capacity(cut + 1);
    z.extend_from_slice(&bytes[..cut]);
    z.push(0);
    let mut tmp = [0u8; QR_FALLBACK_BUF];
    // SAFETY: z is NUL-terminated; tmp and qr have QR_FALLBACK_BUF bytes for QR_FALLBACK_MAX_VERSION.
    unsafe {
        qrcodegen_encodeText(
            z.as_ptr() as *const libc::c_char,
            tmp.as_mut_ptr(),
            qr.as_mut_ptr(),
            qrcodegen_Ecc_MEDIUM,
            3,
            QR_FALLBACK_MAX_VERSION,
            qrcodegen_Mask_AUTO,
            true,
        )
    }
}

fn draw_fallback_qr(c: &mut Canvas, box_: Rect, text: &str, negative: bool) -> Rect {
    let mut qr = [0u8; QR_FALLBACK_BUF];
    if !encode_fallback_qr(text, &mut qr) {
        return RECT_EMPTY;
    }
    // SAFETY: qr holds a symbol produced by qrcodegen_encodeText above.
    let n = unsafe { qrcodegen_getSize(qr.as_ptr()) };
    let across = n + 2 * QR_FALLBACK_QUIET;
    let m = box_.w.min(box_.h) / across;
    if m < 1 {
        return RECT_EMPTY;
    }
    let side = across * m;
    let sym = Rect::new(
        box_.x + (box_.w - side) / 2,
        box_.y + (box_.h - side) / 2,
        side,
        side,
    );
    let light: u8 = if negative { 0 } else { 255 };
    let dark: u8 = if negative { 255 } else { 0 };
    canvas_fill(c, sym, light);
    let x0 = sym.x + QR_FALLBACK_QUIET * m;
    let y0 = sym.y + QR_FALLBACK_QUIET * m;
    for y in 0..n {
        let mut x = 0;
        while x < n {
            // SAFETY: x and y are in 0..n for a valid symbol in qr.
            if !unsafe { qrcodegen_getModule(qr.as_ptr(), x, y) } {
                x += 1;
                continue;
            }
            let mut run = 1;
            while x + run < n && unsafe { qrcodegen_getModule(qr.as_ptr(), x + run, y) } {
                run += 1;
            }
            canvas_fill(c, Rect::new(x0 + x * m, y0 + y * m, run * m, m), dark);
            x += run;
        }
    }
    sym
}

/// Draws a Drive sync QR payload into `box_`, using `ui_qr` (v3-10) when it fits or the v11-25 fallback.
pub fn drivesync_draw_qr(c: &mut Canvas, box_: Rect, text: &str, negative: bool) -> Rect {
    let sym = ui_qr(c, box_, text, negative);
    if !rect_is_empty(sym) {
        return sym;
    }
    draw_fallback_qr(c, box_, text, negative)
}

/// Verifies module-for-module (including quiet zone) that `sym` on `c` matches the QR encoding of `text`
/// for both `ui_qr` (v3-10) and the v11-25 fallback encoder.
pub fn drivesync_qr_matches(c: &Canvas, sym: Rect, text: &str, negative: bool) -> bool {
    if ui_qr_modules(text) > 0 {
        return ui_qr_matches(c, sym, text, negative);
    }
    let mut qr = [0u8; QR_FALLBACK_BUF];
    if !encode_fallback_qr(text, &mut qr) {
        return false;
    }
    // SAFETY: qr holds a valid symbol produced by encode_fallback_qr.
    let n = unsafe { qrcodegen_getSize(qr.as_ptr()) };
    let across = n + 2 * QR_FALLBACK_QUIET;
    if sym.w != sym.h
        || sym.w < across
        || sym.w % across != 0
        || sym.x < 0
        || sym.y < 0
        || sym.x + sym.w > c.w
        || sym.y + sym.h > c.h
    {
        return false;
    }
    let m = sym.w / across;
    let (light, dark): (u8, u8) = if negative { (0, 255) } else { (255, 0) };
    for my in 0..across {
        for mx in 0..across {
            let (qx, qy) = (mx - QR_FALLBACK_QUIET, my - QR_FALLBACK_QUIET);
            // SAFETY: qx and qy are checked against 0..n before calling qrcodegen_getModule.
            let on = qx >= 0 && qy >= 0 && qx < n && qy < n && unsafe { qrcodegen_getModule(qr.as_ptr(), qx, qy) };
            let (px, py) = (sym.x + mx * m + m / 2, sym.y + my * m + m / 2);
            if c.px[(py * c.stride + px) as usize] != if on { dark } else { light } {
                return false;
            }
        }
    }
    true
}

fn act(s: &mut DriveSyncSheet, id: i32) -> DsResult {
    match id {
        DS_CLOSE => {
            drivesync_sheet_close(s);
            DsResult::Close
        }
        DS_SYNC => {
            if bg_kind_count(BgKind::DriveSync) > 0 {
                DsResult::None
            } else {
                DsResult::SyncNow
            }
        }
        DS_PHONE => {
            s.qr_payload = drivesync_phone_payload(&s.sync_dir);
            s.show_qr = true;
            s.qr_rect = RECT_EMPTY;
            DsResult::Changed
        }
        DS_QR_BACK => {
            clear_qr_secret(s);
            DsResult::Changed
        }
        _ => DsResult::None,
    }
}

/// Draws the Drive Sync sheet over screen area `r`; returns its card rect (`RECT_EMPTY` while closed).
pub fn drivesync_sheet_draw(s: &mut DriveSyncSheet, a: &mut App, r: Rect) -> Rect {
    hits_clear(&mut s.hits);
    if !s.open {
        s.rect = RECT_EMPTY;
        return RECT_EMPTY;
    }

    let rh = ui_px(130.0).max(mm_to_px(9.0, a.dpi).round() as i32);
    let gap = ui_px(20.0);
    let frame = ui_sheet_inner(Rect::new(0, 0, 1000, 10000), true);
    let frame_overhead = 10000 - frame.h;

    if s.show_qr {
        let hint_h = ui_px(90.0);
        let max_card_h = (r.h - ui_px(80.0)).max(ui_px(600.0));
        // Determine card width first (sheet_rect width depends only on r.w).
        let probe_card = crate::library::sheet_rect(r.w, r.h, ui_px(600.0));
        let inner_w = ui_sheet_inner(probe_card, true).w;
        let max_qr_h = (max_card_h - frame_overhead - hint_h - rh - 3 * gap).max(ui_px(320.0));
        let qr_side = inner_w.min(max_qr_h);
        let body = qr_side + gap + hint_h + gap + rh;
        let mut card = crate::library::sheet_rect(r.w, r.h, body + frame_overhead);
        card.x += r.x;
        card.y += r.y;

        let negative = a.settings.invert;
        let c = &mut a.screen;
        // TRANSLATORS: title of the Phone sign-in QR sheet (about 1400 px at 56 px).
        let inner = ui_sheet(c, card, tr("Phone sign-in"));
        let qr_box = Rect::new(inner.x, inner.y, inner.w, qr_side);
        s.qr_matches = false;
        s.qr_rect = match s.qr_payload.as_deref() {
            Some(payload) => {
                let sym = drivesync_draw_qr(c, qr_box, payload, negative);
                if !rect_is_empty(sym) {
                    s.qr_matches = drivesync_qr_matches(c, sym, payload, negative);
                }
                sym
            }
            None => {
                ui_text(
                    c,
                    FontFace::Regular,
                    ui_text_size(),
                    ui_small_size(),
                    qr_box,
                    // TRANSLATORS: shown instead of a QR code when sync/google.ini is missing or invalid.
                    tr("Google Drive credentials not found"),
                    2,
                    true,
                    0,
                );
                RECT_EMPTY
            }
        };
        let hint_y = inner.y + qr_side + gap;
        let hint_r = Rect::new(inner.x, hint_y, inner.w, hint_h);
        ui_text(
            c,
            FontFace::Regular,
            ui_text_size(),
            ui_small_size(),
            hint_r,
            // TRANSLATORS: one-line hint below the full-width Phone sign-in QR code (about 1500 px at 44 px).
            tr("Scan with Grimoire on your phone"),
            2,
            true,
            0,
        );
        let by = hint_y + hint_h + gap;
        let bw = (inner.w - gap) / 2;
        let br = Rect::new(inner.x, by, bw, rh);
        let cr = Rect::new(inner.x + inner.w - bw, by, bw, rh);
        // TRANSLATORS: button on the Phone sign-in QR sheet to return to the Drive Sync status sheet.
        ui_button(c, br, IconKind::Back, tr("Back"), ButtonStyle::Plain);
        // TRANSLATORS: button on the Drive Sync sheet to close it.
        ui_button(c, cr, IconKind::Close, tr("Close"), ButtonStyle::Plain);
        hits_add(&mut s.hits, br, DS_QR_BACK, 0);
        hits_add(&mut s.hits, cr, DS_CLOSE, 0);
        s.rect = card;
        return card;
    }

    // Status view.
    let running = bg_kind_count(BgKind::DriveSync) > 0;
    let now = wall_time();
    let time_line = if running {
        // TRANSLATORS: status line on the Drive Sync sheet while a sync job is running.
        tr("Syncing...").to_string()
    } else {
        let t = s.last.as_ref().map_or(0, |l| l.time);
        drivesync_relative_time(t, now)
    };
    let counts_line = s
        .last
        .as_ref()
        .map(drivesync_counts_line)
        .unwrap_or_default();
    let deferred_line = s
        .last
        .as_ref()
        .and_then(drivesync_deferred_line)
        .unwrap_or_default();
    let error_line = s
        .last
        .as_ref()
        .and_then(drivesync_error_line)
        .unwrap_or_default();
    s.drawn_time = time_line.clone();
    s.drawn_counts = counts_line.clone();
    s.drawn_deferred = deferred_line.clone();
    s.drawn_error = error_line.clone();

    let line_h = ui_px(84.0);
    let mut body = line_h + gap;
    if !counts_line.is_empty() {
        body += line_h + gap;
    }
    if !deferred_line.is_empty() {
        body += line_h + gap;
    }
    if !error_line.is_empty() {
        body += line_h + gap;
    }
    // Phone sign-in row + extra gap + bottom buttons row.
    body += rh + gap + gap + rh;

    let mut card = crate::library::sheet_rect(r.w, r.h, body + frame_overhead);
    card.x += r.x;
    card.y += r.y;

    let c = &mut a.screen;
    // TRANSLATORS: title of the Google Drive Sync sheet (about 1400 px at 56 px).
    let inner = ui_sheet(c, card, tr("Sync with Drive"));
    let mut y = inner.y;

    ui_text(
        c,
        FontFace::Bold,
        ui_text_size(),
        ui_small_size(),
        Rect::new(inner.x, y, inner.w, line_h),
        &time_line,
        2,
        false,
        0,
    );
    y += line_h + gap;

    if !counts_line.is_empty() {
        ui_text(
            c,
            FontFace::Regular,
            ui_text_size(),
            ui_small_size(),
            Rect::new(inner.x, y, inner.w, line_h),
            &counts_line,
            2,
            false,
            0,
        );
        y += line_h + gap;
    }

    if !deferred_line.is_empty() {
        ui_text(
            c,
            FontFace::Regular,
            ui_text_size(),
            ui_small_size(),
            Rect::new(inner.x, y, inner.w, line_h),
            &deferred_line,
            2,
            false,
            0,
        );
        y += line_h + gap;
    }

    if !error_line.is_empty() {
        let er = Rect::new(inner.x, y, inner.w, line_h);
        ui_text(
            c,
            FontFace::Bold,
            ui_text_size(),
            ui_small_size(),
            er,
            &error_line,
            2,
            false,
            0,
        );
        y += line_h + gap;
    }

    let pr = Rect::new(inner.x, y, inner.w, rh);
    // TRANSLATORS: row on the Drive Sync sheet (about 1400 px at 44 px): opens the full-width QR code to sign in on the Android companion app.
    ui_row(c, pr, &Row::new(IconKind::Share, tr("Phone sign-in")).named());
    hits_add(&mut s.hits, pr, DS_PHONE, 0);
    y += rh + 2 * gap;

    let bw = (inner.w - gap) / 2;
    let cr = Rect::new(inner.x, y, bw, rh);
    let sr = Rect::new(inner.x + inner.w - bw, y, bw, rh);
    ui_button(c, cr, IconKind::Close, tr("Close"), ButtonStyle::Plain);
    ui_button(
        c,
        sr,
        IconKind::Update,
        // TRANSLATORS: primary button on the Drive Sync sheet (about 700 px at 44 px): starts an immediate sync with Google Drive.
        tr("Sync now"),
        if running { ButtonStyle::Disabled } else { ButtonStyle::Primary },
    );
    hits_add(&mut s.hits, cr, DS_CLOSE, 0);
    if !running {
        hits_add(&mut s.hits, sr, DS_SYNC, 0);
    }

    s.rect = card;
    card
}

/// Handles pointer events while the Drive Sync sheet is open.
pub fn drivesync_sheet_pointer(
    s: &mut DriveSyncSheet,
    a: &mut App,
    ev: &InEvent,
    dirty: &mut Rect,
) -> DsResult {
    *dirty = RECT_EMPTY;
    let ph = app_pointer_phase(ev);
    if !s.open || ph < 0 {
        return DsResult::None;
    }
    if ph == 0 {
        press_begin(&mut s.press, ev.x, ev.y, ev.t_ms);
        let h = hits_find(&s.hits, ev.x, ev.y).copied();
        s.has_pressed = true;
        match h {
            Some(h) => {
                s.pressed = h;
                app_press_feedback(a, h.r);
            }
            None if !rect_contains(s.rect, ev.x as i32, ev.y as i32) => {
                s.pressed = Hit { id: -1, arg: 0, r: RECT_EMPTY };
            }
            None => s.has_pressed = false,
        }
        return DsResult::None;
    }
    if !s.has_pressed {
        return DsResult::None;
    }
    press_move(&mut s.press, ev.x, ev.y);
    if ph == 1 {
        return DsResult::None;
    }
    s.has_pressed = false;
    let h = s.pressed;
    if h.id == -1 {
        if !touch_cancelled(ev) && !s.press.moved {
            drivesync_sheet_close(s);
            return DsResult::Close;
        }
        return DsResult::None;
    }
    canvas_invert(&mut a.screen, h.r);
    *dirty = h.r;
    if touch_cancelled(ev) || !press_is_tap(&s.press, h.r) {
        return DsResult::None;
    }
    act(s, h.id)
}

/// Centre of a named control as last drawn (`tap library sync.NAME`).
pub fn drivesync_sheet_control_point(s: &DriveSyncSheet, name: &str) -> Option<(f32, f32)> {
    if !s.open {
        return None;
    }
    let id = DS_NAMES.iter().find(|(_, n)| *n == name)?.0;
    s.hits
        .h
        .iter()
        .find(|h| h.id == id)
        .map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

/// Name of the control at `(x, y)` (`library.ui_at.X.Y`).
pub fn drivesync_sheet_hit_name(s: &DriveSyncSheet, x: i32, y: i32) -> String {
    if !s.open {
        return String::new();
    }
    hits_find(&s.hits, x as f32, y as f32)
        .and_then(|h| DS_NAMES.iter().find(|(id, _)| *id == h.id))
        .map_or(String::new(), |(_, n)| (*n).to_string())
}

/// Scenario probes (`library.sync.KEY`): `mode`, `time`, `counts`, `deferred`, `error`,
/// `qr`, `qr_matches`.
/// Never exposes the secret QR payload itself.
pub fn drivesync_sheet_probe(s: &DriveSyncSheet, key: &str) -> Option<String> {
    if !s.open {
        return None;
    }
    match key {
        "mode" => Some(if s.show_qr { "qr" } else { "status" }.to_string()),
        "time" => Some(s.drawn_time.clone()),
        "counts" => Some(s.drawn_counts.clone()),
        "deferred" => Some(s.drawn_deferred.clone()),
        "error" => Some(s.drawn_error.clone()),
        "qr" => Some(if s.show_qr && !rect_is_empty(s.qr_rect) { "1" } else { "0" }.to_string()),
        "qr_matches" => Some(if s.show_qr && s.qr_matches { "1" } else { "0" }.to_string()),
        _ => None,
    }
}

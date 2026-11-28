//! status.rs: the battery reading and the numbers behind the shared top status bar (globalui.rs).
//!
//! The old floating clock-and-battery corner is retired: a notebook page keeps the one status bar the
//! whole app draws (globalui.rs), showing the time, date, connections and battery at the top of the
//! page. The settings.ini fields (status_on, status_size, status_corner) are still read and written so
//! an owner's file keeps its meaning: `status_on` is whether a notebook's bar is shown (a tap there
//! hides it, another brings it back, and the state is saved: the next notebook opened, the same one
//! opened again and a restart keep it), `status_size` scales the bar, and the corner has no place on
//! the page. A notebook draws its bar over the page on the bar's gray band (#337). The Display sheet's
//! "Status bar" page changes the size, the 12-hour clock, and whether a notebook hides the bar
//! (status_in_notebooks).
//!
//! The functions here that app.rs, editor.rs and the shortcuts still call are kept as no-ops
//! (status_cover and friends) so the editor's event and flush paths do not need a second flag for a
//! feature that no longer exists.
//!
//! One rule of the corner's is the bar's too: in a notebook the minute's refresh waits for the pen
//! (status_busy, which editor_tick asks). status_pen, status_touch and status_reset keep "the pen is
//! near" for it, as they did for the corner.

use crate::prelude::*;
use std::cell::Cell;

/// How many status bar sizes there are: settings.ini status_size 0 small, 1 medium, 2 large.
pub const STATUS_SIZES: i32 = 3;

/// What the power supply says now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    /// 0 to 100, or -1 when it cannot be read
    pub percent: i32,
    /// it takes charge now
    pub charging: bool,
}

impl Default for Battery {
    fn default() -> Self {
        Battery { percent: -1, charging: false }
    }
}

/// What a platform's own system last said of the battery and the radios (Platform::sys_status), for
/// the status bar where the core cannot read them itself: the kernel's power supply class, and
/// Grimoire's own Wi-Fi and Bluetooth helpers. Each part is None where the system does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemStatus {
    pub battery: Option<Battery>,
    /// Wi-Fi's radio is on
    pub wifi: Option<bool>,
    /// Bluetooth is on
    pub bluetooth: Option<bool>,
}

// ---- the text ----

/// "Oct 10, 14:32  87%" (or "Oct 10, 2:32 PM  87%" on the 12-hour clock): the time as the app writes
/// times (the language in use, local time), then the percent; just the time where the battery cannot be
/// read. The shared bar draws the same parts, the percent beside the battery art.
pub fn status_text(t: i64, b: &Battery, twelve: bool) -> String {
    let mut when = String::new();
    if twelve {
        format_time_short_12h(t, &mut when, 64);
    } else {
        format_time_short(t, &mut when, 64);
    }
    if b.percent >= 0 {
        cformat!("%s  %d%%", &when, b.percent)
    } else {
        when
    }
}

// ---- the battery, as the kernel tells it ----

/// A whole number in a file of the power supply class ("87\n"): None for anything else.
pub fn battery_parse_number(b: &[u8]) -> Option<i32> {
    let t = std::str::from_utf8(b).ok()?.trim();
    if t.is_empty() || t.len() > 9 {
        return None;
    }
    t.parse::<i32>().ok()
}

/// The supply's `status` file: "Charging" charges; "Discharging", "Full", "Not charging" and
/// "Unknown" do not.
pub fn battery_parse_charging(b: &[u8]) -> bool {
    std::str::from_utf8(b).is_ok_and(|t| t.trim().eq_ignore_ascii_case("charging"))
}

/// The battery among the supplies under root (/sys/class/power_supply): the one whose `type` is
/// Battery (the chargers and the USB port are supplies too, with no capacity), its `capacity` and
/// whether its `status` says it charges. None where there is no such supply or it has no readable
/// capacity.
pub fn battery_from_sysfs(root: &str) -> Option<Battery> {
    let mut names: Vec<String> =
        std::fs::read_dir(root).ok()?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        let dir = cformat!("%s/%s", root, &name);
        let is_battery =
            read_system_file(&cformat!("%s/type", &dir)).is_some_and(|t| String::from_utf8_lossy(&t).trim().eq_ignore_ascii_case("battery"));
        if !is_battery {
            continue;
        }
        let Some(percent) = read_system_file(&cformat!("%s/capacity", &dir)).and_then(|c| battery_parse_number(&c)) else {
            continue;
        };
        let charging = read_system_file(&cformat!("%s/status", &dir)).is_some_and(|s| battery_parse_charging(&s));
        return Some(Battery { percent: clampi(percent, 0, 100), charging });
    }
    None
}

// ---- the retired corner ----

/// No status strip is reserved: the shared bar is drawn over the page's top margin, and the page keeps
/// the full screen underneath it.
pub fn status_reserved(_a: &App) -> i32 {
    0
}

/// Compatibility for the retired status-mode action: it still toggles the stored switch, which no
/// longer puts a widget on the page.
pub fn status_cycle_mode(a: &mut App) {
    status_toggle(a);
}

/// Turns the shared status bar on or off inside a notebook's page. A shown bar hides (status_on off); a
/// hidden one comes back, whether a tap hid it or the Status bar page's "Hide status bar inside
/// Notebooks" row did (status_on and status_in_notebooks on, so that row is turned off). Either way the
/// state is saved, so the next notebook opened, this one opened again and a restart keep it. Only the
/// bar's strip is drawn again and refreshed, in grays, with no flash (#337, editor.rs editor_bar_toggled).
/// Taps elsewhere leave it alone: only a notebook's page, with nothing that covers the screen in front of
/// it (Settings, the Pages view, the Graph, a picker), can toggle the bar.
pub fn status_toggle(a: &mut App) {
    if a.scr != ScreenId::Editor || !crate::editor::editor_page_composed(a) {
        return;
    }
    a.settings.status_mode = 1;
    if status_bar_visible(a) {
        a.settings.status_on = false;
    } else {
        a.settings.status_on = true;
        a.settings.status_in_notebooks = true;
    }
    settings_save(&a.settings);
    crate::editor::editor_bar_toggled(a);
    qlog!("status: the shared bar is %s", if status_bar_visible(a) { "shown" } else { "hidden" });
}

/// Whether a notebook's page has its bar drawn over it (#337): unless a tap on the bar hid it (status_on
/// off, saved) or the Status bar page's "Hide status bar inside Notebooks" row is on (status_in_notebooks
/// off).
pub fn status_notebook_bar(a: &App) -> bool {
    a.settings.status_on && a.settings.status_in_notebooks
}

/// What a notebook's page has at its top now (#337).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarLook {
    /// No notebook page is composed (another screen, or Settings, the Pages view, the Graph or a picker over the
    /// notebook: each draws its own bar, or none).
    #[default]
    Off,
    /// The bar is hidden (a tap, or the Status bar page's "Hide status bar inside Notebooks").
    Hidden,
    /// The band across the top of the screen, over the page, its groups where the toolbar leaves them room
    /// (globalui.rs gui_status_band_layout, editor.rs editor_status_band).
    Band(crate::globalui::StatusBand),
    /// Side mode: sideways, the page leaving room on the desk at both sides, the time and the date at the top of
    /// the left margin and Wi-Fi, Bluetooth and the battery at the top of the right one, with no band
    /// (globalui.rs gui_status_side_layout, editor.rs editor_status_side).
    Side(crate::globalui::StatusSide),
}

impl BarLook {
    /// What the look draws on a screen aw wide: the band's strip, side mode's boxes and what lies between them, or
    /// nothing.
    pub fn zone(&self, aw: i32) -> Rect {
        match self {
            BarLook::Band(_) => Rect::new(0, 0, aw, crate::globalui::gui_status_h()),
            BarLook::Side(s) => s.zone(),
            BarLook::Off | BarLook::Hidden => RECT_EMPTY,
        }
    }
}

/// The look of a notebook's bar now. Side mode, and where the band's groups stand, are decided by the view at rest
/// and the toolbar where it was put (editor_status_side, editor_status_band), so a pinch or a drag of the toolbar keeps
/// the look it started with until it ends.
pub fn status_look(a: &App) -> BarLook {
    if a.scr != ScreenId::Editor || !crate::editor::editor_page_composed(a) {
        return BarLook::Off;
    }
    if !status_notebook_bar(a) {
        return BarLook::Hidden;
    }
    match crate::editor::editor_status_side(a) {
        Some(s) => BarLook::Side(s),
        None => BarLook::Band(crate::editor::editor_status_band(a)),
    }
}

/// The rows at the top of the screen a notebook's band covers now: its height while the band is drawn over the
/// page, 0 while the bar is hidden, in side mode (nothing covers the page then) or while a screen that covers the
/// page is in front (Settings, the Pages view, the Graph, a picker: they draw their own bar, or none). Ink and the
/// lasso there go under the band (editor.rs lasso_clip), and the Kindle's padded pen region keeps off them
/// (display_keep_top).
pub fn status_band_rows(a: &App) -> i32 {
    if matches!(status_look(a), BarLook::Band(_)) {
        crate::globalui::gui_status_h()
    } else {
        0
    }
}

/// What no fast refresh may reach now (#337), as rects that do not overlap: the band's strip but what stands above
/// it (the toolbar, a popup it opened: editor.rs editor_bar_above), or side mode's two boxes but what stands above
/// them; none while the bar is hidden or another screen is in front. A fast refresh is black and white only, and
/// would dither the bar's gray; the band's own refreshes leave the toolbar's rect to the toolbar.
pub fn status_keep(a: &App) -> Vec<Rect> {
    let look = status_look(a);
    let zones: Vec<Rect> = match look {
        BarLook::Band(_) => vec![look.zone(a.w)],
        BarLook::Side(s) => s.boxes().into_iter().filter(|b| !rect_is_empty(*b)).collect(),
        BarLook::Off | BarLook::Hidden => return Vec::new(),
    };
    let above = crate::editor::editor_bar_above(a);
    zones.into_iter().flat_map(|z| rect_subtract(z, &above)).collect()
}

/// Whether (x, y) lies under the band where it is drawn (the strip but what stands above it, status_keep): a pen
/// contact there is the page's, never a control's, and a finger's is the bar's (quick.rs, status_strip_at).
pub fn status_band_at(a: &App, x: i32, y: i32) -> bool {
    if y < 0 || y >= status_band_rows(a) {
        return false;
    }
    !crate::editor::editor_bar_above(a).iter().any(|r| rect_contains(*r, x, y))
}

/// The part of screen rect r a fast refresh (black and white only) in a notebook may have: r where it meets
/// nothing status_keep keeps, else the largest part of it that meets none, the part with the most of the page
/// first (editor.rs editor_page_on_screen). With the band drawn across the top that is the part of r below it (or
/// none, for an r within the band's rows); in side mode the part beside or below a box. A fast refresh keeps to it:
/// the pen's live frames (editor.rs show), a press look (app.rs app_press_feedback, the selection bar's
/// bar_press_show) and every other one at the flush (app.rs app_flush), so the bar's gray is never in one.
pub fn status_below_band(a: &App, r: Rect) -> Rect {
    if rect_is_empty(r) {
        return r;
    }
    let keep = status_keep(a);
    if keep.iter().all(|k| !rect_overlaps(*k, r)) {
        return r;
    }
    fast_cut(r, &keep, crate::editor::editor_page_on_screen(a))
}

/// What a fast refresh of `before`, cut to `after` (status_below_band), left out of what stands above the bar (the
/// toolbar, a popup it opened: editor.rs editor_bar_above), one rect for each: the part of its rect in `before` but not
/// in `after`, as one rect round it. Each lies inside the toolbar's or the popup's rect, and so clear of status_keep:
/// app.rs sends each as a fast refresh of its own, and a toolbar dragged through the bar's rows shows whole on the
/// panel, its head too.
pub fn status_cut_above(a: &App, before: Rect, after: Rect) -> Vec<Rect> {
    if rect_contains_rect(after, before) {
        return Vec::new();
    }
    crate::editor::editor_bar_above(a)
        .into_iter()
        .map(|t| rect_intersect(t, before))
        .filter(|q| !rect_is_empty(*q) && !rect_contains_rect(after, *q))
        .map(|q| rect_subtract(q, &[after]).into_iter().fold(RECT_EMPTY, rect_union))
        .filter(|r| !rect_is_empty(*r))
        .collect()
}

/// The largest part of r that meets none of `keep`, the most of `page` first, then the most pixels; at each rect of
/// keep r meets, the parts of r below it, right of it, left of it and above it are weighed in that order (a tie
/// keeps the earlier).
fn fast_cut(mut r: Rect, keep: &[Rect], page: Rect) -> Rect {
    let area = |r: Rect| if rect_is_empty(r) { 0i64 } else { r.w as i64 * r.h as i64 };
    // (each cut leaves r clear of one more rect of keep, never back into one it left)
    for _ in 0..=keep.len() {
        let Some(&k) = keep.iter().find(|k| rect_overlaps(**k, r)) else {
            return r;
        };
        let (x1, y1) = (r.x + r.w, r.y + r.h);
        let parts = [
            Rect::new(r.x, k.y + k.h, r.w, y1 - (k.y + k.h)),
            Rect::new(k.x + k.w, r.y, x1 - (k.x + k.w), r.h),
            Rect::new(r.x, r.y, k.x - r.x, r.h),
            Rect::new(r.x, r.y, r.w, k.y - r.y),
        ];
        let mut best = RECT_EMPTY;
        let mut score = (0i64, 0i64);
        for p in parts.into_iter().filter(|p| !rect_is_empty(*p)) {
            let s = (area(rect_intersect(p, page)), area(p));
            if rect_is_empty(best) || s > score {
                best = p;
                score = s;
            }
        }
        if rect_is_empty(best) {
            return RECT_EMPTY;
        }
        r = best;
    }
    if keep.iter().any(|k| rect_overlaps(*k, r)) {
        RECT_EMPTY
    } else {
        r
    }
}

/// Whether a finger coming down at (x, y) is the top strip's (quick.rs: a tap there hides or shows a notebook's
/// bar, a pull down opens Quick settings) rather than the screen's. Outside a notebook: the strip, the bar's rows
/// across the screen. In a notebook with the band drawn: the strip but what stands above the band (the toolbar, a
/// popup it opened: their controls take their own contacts there). In side mode, shown or hidden: each box where a
/// group is or would be, out to the screen's edge beside it (StatusSide::hits), but where a control of the notebook
/// is; the rest of the top is the page's (ink, a selection, a page turn) or the desk's. Otherwise (the bar hidden,
/// or a screen over the page): the strip, but where a control of the notebook is.
pub fn status_strip_at(a: &App, x: f32, y: f32) -> bool {
    let h = crate::globalui::gui_status_h() as f32;
    if a.scr != ScreenId::Editor {
        return y < h;
    }
    let (xi, yi) = (x as i32, y as i32);
    let look = status_look(a);
    if look != BarLook::Off {
        if let Some(s) = crate::editor::editor_status_side(a) {
            return s.hits(a.w).iter().any(|r| rect_contains(*r, xi, yi)) && !crate::editor::editor_control_at(a, x, y);
        }
    }
    if y < 0.0 || y >= h {
        return false;
    }
    if matches!(look, BarLook::Band(_)) {
        return !crate::editor::editor_bar_above(a).iter().any(|r| rect_contains(*r, xi, yi));
    }
    !crate::editor::editor_control_at(a, x, y)
}

/// Whether the shared bar is drawn on the screen in front. Only a notebook can hide it: a tap on it
/// (status_on) and the Status bar page's "Hide status bar inside Notebooks" row (its inverse, stored as
/// status_in_notebooks), both saved (status_notebook_bar). Every other screen keeps its bar, and so does
/// Settings over a notebook. An app that asks for no bar gets none.
pub fn status_bar_visible(a: &App) -> bool {
    match a.scr {
        ScreenId::Editor => crate::library::library_settings_active(a) || status_notebook_bar(a),
        ScreenId::Library if a.app_view.open => a.app_view.status_bar,
        _ => true,
    }
}

/// Settings > Sleep & Clock > Status bar > the size row: the next size, small to medium to large and
/// round. The shared bar's height and contents scale with it.
pub fn status_cycle_size(a: &mut App) {
    a.settings.status_size = (a.settings.status_size + 1) % STATUS_SIZES;
    crate::globalui::gui_status_style(a.settings.status_size, a.settings.clock_12h);
    settings_save(&a.settings);
}

/// The corner is retired: the shortcut leaves the stored corner alone too (the Display sheet no longer
/// offers it).
pub fn status_cycle_corner(_a: &mut App) {}

/// The status-corner shortcut: nothing, now that the corner is retired.
pub fn status_corner_shortcut(_a: &mut App) {}

/// The corner's square, empty: nothing on the page takes a tap for it.
pub fn status_square(_a: &App) -> Rect {
    RECT_EMPTY
}

/// The shared bar's room, where the old corner's zone used to be: top-docked cards and keyboards
/// keep below it while it is shown. Hidden in a notebook, the page has the top to itself; in side mode the room is
/// the two boxes and what lies between them (#337).
pub fn status_zone(a: &App) -> Rect {
    if !status_bar_visible(a) {
        return RECT_EMPTY;
    }
    if let BarLook::Side(s) = status_look(a) {
        return s.zone();
    }
    Rect { x: 0, y: 0, w: a.w, h: crate::globalui::gui_status_h() }
}

/// The bar's room that Live view sends as a layer of its own: a notebook's band only. The other screens'
/// bars are part of their chrome and stay in the page tiles, so the browser's switch cannot hide them; so do side
/// mode's items (#337), which stand on the desk beside the page and cover none of it.
pub(crate) fn status_live_zone(a: &App) -> Rect {
    if a.scr != ScreenId::Editor || matches!(status_look(a), BarLook::Side(_)) {
        return RECT_EMPTY;
    }
    status_zone(a)
}

/// Whether (x, y) is the corner's: never.
pub fn status_hit(_a: &App, _x: f32, _y: f32) -> bool {
    false
}

/// Whether the last touch was the corner's tap: never.
pub fn status_tapped() -> bool {
    false
}

thread_local! {
    /// The pen is in range: from its first event of any kind until it leaves (the main thread's alone).
    static PEN_NEAR: Cell<bool> = const { Cell::new(false) };
}

/// Every pen event, for "the pen is near": in range from its first event until it leaves.
pub fn status_pen(ev: &InEvent) {
    match ev.type_ {
        InType::PenDown | InType::PenMove | InType::PenHover | InType::PenUp => PEN_NEAR.with(|n| n.set(true)),
        InType::PenLeave => PEN_NEAR.with(|n| n.set(false)),
        _ => {}
    }
}

/// A finger's events: one the touch panel let through is never the pen's hand, so a finger coming down
/// takes back a "near" that the pen's leaving left behind. Nothing on the page takes a tap for the
/// retired corner.
pub fn status_touch(_a: &mut App, ev: &InEvent) {
    if ev.type_ == InType::TouchDown {
        PEN_NEAR.with(|n| n.set(false));
    }
}

/// Whether a notebook's bar holds its minute's refresh back (editor_tick): the pen is near, a stroke
/// or another gesture is in progress, or the driver is in pen mode. A grayscale refresh would end that
/// mode and wait for the pen's last frame (display_fbink.rs pen_leave), so the bar waits for the pen
/// to leave, as the clock corner it replaced did. Pen mode ends at the settle after writing: at its
/// grayscale refresh or, with Ink edges at Solid, at a pause that sends nothing
/// (display_settle_area), so the bar's minute comes after either. A widget frame's due redraw waits
/// by the same rule (editor.rs, widget_runtime_tick).
pub fn status_busy(a: &App) -> bool {
    PEN_NEAR.with(|n| n.get()) || editor_busy(a) || display_pen_mode_on()
}

thread_local! {
    /// The time a notebook's page last drew its whole bar with (0 before the first).
    static BAR_TIME: Cell<i64> = const { Cell::new(0) };
}

/// The time a notebook's page draws its bar with (editor.rs compose). A draw of the whole strip takes
/// the clock's and keeps it; a draw of part of the strip (a stroke's frame under the bar, its settle)
/// repeats the kept one. So while the minute's refresh waits for the pen (status_busy), a refresh of
/// the page under the bar never puts part of the next minute on the panel.
pub fn status_bar_time(whole: bool) -> i64 {
    BAR_TIME.with(|t| {
        if whole || t.get() == 0 {
            t.set(sys_wall_clock());
        }
        t.get()
    })
}

/// A status setting changed: the shared bar redraws with the next composition; there is no overlay to
/// refresh.
pub(crate) fn ask_change(_a: &App) {}

/// The Kindle went to sleep or woke: the pen's leaving may have gone unseen meanwhile. The retired
/// overlay held nothing else.
pub fn status_reset() {
    PEN_NEAR.with(|n| n.set(false));
}

/// A setting waits to be saved: nothing waits here now.
pub fn status_save_now(_a: &App) {}

/// The retired corner's minute and battery tick: nothing to draw or ask for.
pub fn status_tick(_a: &mut App, _now: u32) {}

/// The pixels a painted corner covered, for app_flush to put back: the shared bar is already in the
/// screen, so there is nothing to put back.
pub struct StatusCover;

/// Keeps Live view's status layer (the shared bar, when it is shown) in step with the screen: a refresh
/// that reaches the bar, or a bar that is now hidden, tells the layer again. The bar is painted into
/// a.screen by the screen itself, so there is nothing to cover and put back.
pub fn status_cover(a: &mut App, dirty: &mut Rect) -> Option<StatusCover> {
    let zone = status_live_zone(a);
    if rect_is_empty(zone) {
        crate::live::live_layer(crate::live::LIVE_LAYER_STATUS, &a.screen, RECT_EMPTY);
    } else if rect_overlaps(*dirty, zone) {
        crate::live::live_layer(crate::live::LIVE_LAYER_STATUS, &a.screen, zone);
    }
    None
}

/// Puts back what the retired corner covered: nothing.
pub fn status_uncover(_a: &mut App, _c: StatusCover) {}

/// A refresh was sent: the retired corner was not in it.
pub fn status_presented(_a: &App, _r: Rect) {}

/// Live view starts: the shared bar's layer, where it is shown.
pub fn status_live(a: &mut App) {
    let zone = status_live_zone(a);
    crate::live::live_layer(crate::live::LIVE_LAYER_STATUS, &a.screen, zone);
}

/// A refresh of the retired corner: nothing.
pub fn status_flush(_a: &mut App) {}

// ---- for the runner ----

/// The runner's status.* keys, kept so existing scripts still resolve. The shared bar has no runner
/// overlay state: "reserved" is 0, "front" still says whether the notebook page is in front, and the
/// retired corner's "shown", "text", "rect", "icon", "fill" and "charging" are empty. The settings
/// themselves are "settings.status_on", "settings.status_size", "settings.status_corner" and
/// "settings.clock_12h".
pub fn status_probe(a: &App, key: &str, out: &mut String, cap: usize) -> i32 {
    match key {
        "reserved" => csnprintf!(out, cap, "%d", status_reserved(a)),
        "live" | "controller" | "shown" => csnprintf!(out, cap, "0"),
        "visible" => csnprintf!(out, cap, "%d", status_bar_visible(a) as i32),
        // What the bar's right end shows (globalui.rs, status_items): the battery's percent and
        // whether it charges, then Wi-Fi and Bluetooth, each 1 on, 0 off and -1 not shown.
        "items" => {
            let (percent, charging, wifi, bluetooth) = crate::globalui::gui_status_items();
            csnprintf!(out, cap, "%d %d %d %d", percent, charging, wifi, bluetooth)
        }
        "text" | "rect" | "icon" | "fill" | "charging" => csnprintf!(out, cap, "%s", ""),
        "zone" => {
            let r = status_zone(a);
            csnprintf!(out, cap, "%d %d %d %d", r.x, r.y, r.w, r.h)
        }
        "front" => csnprintf!(out, cap, "%d", editor_page_in_front(a) as i32),
        // the look of a notebook's bar (#337): off, hidden, band, or side with its two boxes
        "look" => match status_look(a) {
            BarLook::Off => csnprintf!(out, cap, "off"),
            BarLook::Hidden => csnprintf!(out, cap, "hidden"),
            BarLook::Band(_) => csnprintf!(out, cap, "band"),
            BarLook::Side(s) => {
                let (l, r) = (s.left, s.right);
                csnprintf!(out, cap, "side %d %d %d %d %d %d %d %d", l.x, l.y, l.w, l.h, r.x, r.y, r.w, r.h)
            }
        },
        "widths" => {
            let (l, r) = crate::globalui::gui_status_side_widths();
            csnprintf!(out, cap, "%d %d", l, r)
        }
        // where the groups are drawn (#337): the band's two boxes, or side mode's but a box a popup leaves its group
        // out of, each "0 0 0 0" where its group is not drawn; empty for any other look
        "groups" => {
            let boxes = match status_look(a) {
                BarLook::Band(b) => Some(b.boxes()),
                BarLook::Side(s) => Some([0, 1].map(|k| if s.out[k] { RECT_EMPTY } else { s.boxes()[k] })),
                BarLook::Off | BarLook::Hidden => None,
            };
            match boxes.map(|b| b.map(|r| if rect_is_empty(r) { RECT_EMPTY } else { r })) {
                Some([l, r]) => csnprintf!(out, cap, "%d %d %d %d %d %d %d %d", l.x, l.y, l.w, l.h, r.x, r.y, r.w, r.h),
                None => csnprintf!(out, cap, "%s", ""),
            }
        }
        _ => return -1,
    };
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        ui_set_theme(UiTheme::Classic);
        i18n_apply("en");
    }

    extern "C" {
        // (the libc crate does not declare it on every target)
        fn tzset();
    }

    /// A time of day in UTC: the text tests set TZ for the process (they run one at a time).
    fn utc() {
        std::env::set_var("TZ", "UTC");
        // SAFETY: tzset takes no arguments and only rereads TZ.
        unsafe { tzset() }
    }

    #[test]
    fn the_text_is_the_time_then_the_percent() {
        utc();
        up();
        // 2023-11-14 22:13:20 UTC
        let b = Battery { percent: 87, charging: false };
        assert_eq!(status_text(1700000000, &b, false), "Nov 14, 22:13  87%");
        // charging does not change the text (the bar draws the battery art)
        assert_eq!(status_text(1700000000, &Battery { percent: 87, charging: true }, false), "Nov 14, 22:13  87%");
        assert_eq!(status_text(1700000000, &Battery { percent: 5, charging: false }, false), "Nov 14, 22:13  5%");
        assert_eq!(status_text(1700000000, &Battery { percent: 100, charging: false }, false), "Nov 14, 22:13  100%");
        // without a battery reading, the time alone
        assert_eq!(status_text(1700000000, &Battery::default(), false), "Nov 14, 22:13");
        // the 12-hour clock: the status bar's own setting, not every time the app writes
        assert_eq!(status_text(1700000000, &b, true), "Nov 14, 10:13 PM  87%");
        assert_eq!(status_text(1700000000, &Battery::default(), true), "Nov 14, 10:13 PM");
        // the language in use: Spanish writes the day first
        i18n_apply("es");
        assert_eq!(status_text(1700000000, &b, false), "14 nov, 22:13  87%");
        i18n_apply("en");
    }

    #[test]
    fn numbers_and_states_of_the_power_supply() {
        assert_eq!(battery_parse_number(b"87\n"), Some(87));
        assert_eq!(battery_parse_number(b" 100 "), Some(100));
        assert_eq!(battery_parse_number(b"0"), Some(0));
        assert_eq!(battery_parse_number(b""), None);
        assert_eq!(battery_parse_number(b"\n"), None);
        assert_eq!(battery_parse_number(b"87%"), None);
        assert_eq!(battery_parse_number(b"99999999999"), None);
        assert_eq!(battery_parse_number(b"\xff"), None);
        assert!(battery_parse_charging(b"Charging\n"));
        assert!(battery_parse_charging(b"charging"));
        assert!(!battery_parse_charging(b"Not charging\n"));
        assert!(!battery_parse_charging(b"Discharging\n"));
        assert!(!battery_parse_charging(b"Full\n"));
        assert!(!battery_parse_charging(b""));
    }

    fn supply(root: &std::path::Path, name: &str, files: &[(&str, &str)]) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            std::fs::write(d.join(f), v).unwrap();
        }
    }

    #[test]
    fn the_battery_is_the_supply_of_that_type() {
        let root = std::env::temp_dir().join(format!("grimoire-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let r = root.to_str().unwrap();
        // no supplies, or none that is a battery
        assert_eq!(battery_from_sysfs(r), None);
        assert_eq!(battery_from_sysfs("/nonexistent/power_supply"), None);
        supply(&root, "a_charger", &[("type", "Mains\n"), ("online", "1\n")]);
        supply(&root, "b_usb", &[("type", "USB\n"), ("online", "0\n")]);
        assert_eq!(battery_from_sysfs(r), None);
        // a battery among them, picked by its type whatever the name or the order
        supply(&root, "c_bat", &[("type", "Battery\n"), ("capacity", "64\n"), ("status", "Discharging\n")]);
        assert_eq!(battery_from_sysfs(r), Some(Battery { percent: 64, charging: false }));
        supply(&root, "c_bat", &[("type", "Battery\n"), ("capacity", "65\n"), ("status", "Charging\n")]);
        assert_eq!(battery_from_sysfs(r), Some(Battery { percent: 65, charging: true }));
        // a capacity past 100 reads as 100; one that does not read passes the supply by
        supply(&root, "c_bat", &[("type", "Battery\n"), ("capacity", "140\n"), ("status", "Full\n")]);
        assert_eq!(battery_from_sysfs(r), Some(Battery { percent: 100, charging: false }));
        supply(&root, "c_bat", &[("type", "Battery\n"), ("capacity", "n/a\n")]);
        assert_eq!(battery_from_sysfs(r), None);
        // a battery with no status file is not charging
        supply(&root, "c_bat", &[("type", "Battery\n"), ("capacity", "30\n")]);
        std::fs::remove_file(root.join("c_bat").join("status")).ok();
        assert_eq!(battery_from_sysfs(r), Some(Battery { percent: 30, charging: false }));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_pen_holds_the_bar_s_refresh_back() {
        status_reset();
        let mut a = App::default();
        let ev = |t| InEvent { type_: t, ..Default::default() };
        assert!(!status_busy(&a));
        // near from its first event of any kind, until it leaves
        for t in [InType::PenHover, InType::PenDown, InType::PenMove, InType::PenUp] {
            status_pen(&ev(t));
            assert!(status_busy(&a), "{t:?}");
            status_pen(&ev(InType::PenLeave));
            assert!(!status_busy(&a), "{t:?}");
        }
        // a finger or a power key is not the pen
        status_pen(&ev(InType::TouchDown));
        status_pen(&ev(InType::Power));
        assert!(!status_busy(&a));
        // a finger coming down takes back a "near" that nothing ended; its moves and its lift do not
        status_pen(&ev(InType::PenHover));
        status_touch(&mut a, &ev(InType::TouchMove));
        status_touch(&mut a, &ev(InType::TouchUp));
        assert!(status_busy(&a));
        status_touch(&mut a, &ev(InType::TouchDown));
        assert!(!status_busy(&a));
        // a pen that was near when the Kindle slept is not near after it
        status_pen(&ev(InType::PenHover));
        status_reset();
        assert!(!status_busy(&a));
        // the driver in pen mode holds it back too, where there is one that says so (the runner's)
        #[cfg(feature = "sim")]
        {
            display_pen_mode(true);
            assert!(status_busy(&a));
            display_pen_mode(false);
            assert!(!status_busy(&a));
        }
    }

    #[test]
    fn part_of_the_strip_is_drawn_with_the_time_the_whole_strip_was() {
        // (the clock here is the machine's, or the runner's, which follows it until a script sets it)
        let now = sys_wall_clock();
        let whole = status_bar_time(true);
        assert!((now..=now + 5).contains(&whole), "{now} {whole}");
        // an earlier whole draw: its time is repeated for a part, however often
        BAR_TIME.with(|t| t.set(now - 600));
        assert_eq!(status_bar_time(false), now - 600);
        assert_eq!(status_bar_time(false), now - 600);
        // the next whole draw takes the clock's again, and parts follow it
        let whole = status_bar_time(true);
        assert!((now..=now + 5).contains(&whole), "{now} {whole}");
        assert_eq!(status_bar_time(false), whole);
        // with no whole draw before it, a part takes the clock's too
        BAR_TIME.with(|t| t.set(0));
        let first = status_bar_time(false);
        assert!((now..=now + 5).contains(&first), "{now} {first}");
    }

    #[test]
    fn the_retired_corner_reserves_nothing_and_takes_no_tap() {
        up();
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, scr: ScreenId::Editor, ..Default::default() };
        a.settings.status_on = true;
        a.settings.status_in_notebooks = true;
        assert_eq!(status_reserved(&a), 0);
        assert!(rect_is_empty(status_square(&a)));
        assert_eq!(status_zone(&a), Rect { x: 0, y: 0, w: 1860, h: crate::globalui::gui_status_h() });
        assert!(!status_hit(&a, 70.0, 70.0));
        assert!(!status_tapped());
        let mut out = String::new();
        assert_eq!(status_probe(&a, "shown", &mut out, 32), 0);
        assert_eq!(out, "0");
        assert_eq!(status_probe(&a, "zone", &mut out, 32), 0);
        assert_eq!(out, format!("0 0 1860 {}", crate::globalui::gui_status_h()));
    }

    // A fast refresh keeps off what the bar keeps (#337): with the band across the top, the part of it below the band
    // (none for one within the band's rows), as before side mode; with the toolbar standing in the band, its own rect
    // is not cut, but the band beside it and above it is; in side mode, the part beside or below a box, the most of
    // the page first: a whole screen of fast frames keeps the page whole and leaves the boxes' columns.
    #[test]
    fn a_fast_refresh_keeps_off_the_band_and_the_boxes_the_page_first() {
        let page = Rect::new(0, 0, 1860, 2480);
        let band = [Rect::new(0, 0, 1860, 72)];
        assert_eq!(fast_cut(Rect::new(100, 10, 300, 100), &band, page), Rect::new(100, 72, 300, 38));
        assert_eq!(fast_cut(Rect::new(0, 0, 1860, 2480), &band, page), Rect::new(0, 72, 1860, 2408));
        assert_eq!(fast_cut(Rect::new(100, 0, 200, 72), &band, page), RECT_EMPTY);
        assert_eq!(fast_cut(Rect::new(100, 72, 200, 72), &band, page), Rect::new(100, 72, 200, 72));
        // the toolbar from row 41 on a sideways screen: the band left of it, above it, right of it
        let page = Rect::new(0, 0, 2480, 1860);
        let keep = rect_subtract(Rect::new(0, 0, 2480, 72), &[Rect::new(1962, 41, 128, 1819)]);
        assert_eq!(fast_cut(Rect::new(1976, 53, 74, 76), &keep, page), Rect::new(1976, 53, 74, 76), "a press on its collapse button");
        assert_eq!(fast_cut(Rect::new(1976, 20, 74, 76), &keep, page), Rect::new(1976, 41, 74, 55));
        assert_eq!(fast_cut(Rect::new(1900, 20, 300, 300), &keep, page), Rect::new(1900, 72, 300, 248));
        // and from row 0: none of its rect is cut
        let keep = rect_subtract(Rect::new(0, 0, 2480, 72), &[Rect::new(1962, 0, 128, 1734)]);
        assert_eq!(fast_cut(Rect::new(1962, 0, 128, 1734), &keep, page), Rect::new(1962, 0, 128, 1734));
        // side mode's boxes beside a fitted page (542 to 1938)
        let page = Rect::new(542, 0, 1396, 1860);
        let boxes = [Rect::new(50, 0, 263, 72), Rect::new(2168, 0, 262, 72)];
        assert_eq!(fast_cut(Rect::new(0, 0, 2480, 1860), &boxes, page), Rect::new(313, 0, 1855, 1860));
        assert_eq!(fast_cut(Rect::new(560, 10, 40, 40), &boxes, page), Rect::new(560, 10, 40, 40));
        assert_eq!(fast_cut(Rect::new(100, 50, 300, 100), &boxes, page), Rect::new(100, 72, 300, 78));
        assert_eq!(fast_cut(Rect::new(250, 0, 400, 60), &boxes, page), Rect::new(313, 0, 337, 60));
        assert_eq!(fast_cut(Rect::new(60, 10, 100, 40), &boxes, page), RECT_EMPTY);
    }

    #[test]
    fn the_size_row_still_scales_the_shared_bar() {
        up();
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        a.settings.status_size = 0;
        crate::globalui::gui_status_style(0, false);
        let small = crate::globalui::gui_status_h();
        status_cycle_size(&mut a);
        assert_eq!(a.settings.status_size, 1);
        let medium = crate::globalui::gui_status_h();
        status_cycle_size(&mut a);
        assert_eq!(a.settings.status_size, 2);
        let large = crate::globalui::gui_status_h();
        assert!(small < medium && medium < large, "{small} {medium} {large}");
        status_cycle_size(&mut a);
        assert_eq!(a.settings.status_size, 0);
        crate::globalui::gui_status_style(1, false);
    }
}

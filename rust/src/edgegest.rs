//! edgegest: corner and edge gestures (fork: Edge gestures). Sixteen slots (a tap and a hold at each
//! corner, a swipe along each edge in each direction) each bound to an action, kept in the owner's
//! `<root>/edge-gestures.ini` (docs/FORMAT.md). The grammar is gestures.ini's and shortcuts.ini's:
//! '#' and ';' comments, trimmed `key = value` lines, a later duplicate wins, keys in any case, an
//! empty value or `nothing` for no action, read through shortcuts.rs's bounded reader. Unknown keys
//! and unknown action names are carried and written back as they were.
//!
//! Design: docs/superpowers/specs/2026-12-24-corner-edge-gestures-design.md, section "Settings:
//! `<root>/edge-gestures.ini`". Pure apart from the file read/write; no App in this half.

use crate::prelude::*;

/// A place a corner or edge gesture can be bound. `TopRight` is the top edge swiped left to right,
/// `TopLeft` the same edge swiped right to left; `LeftUp` is the left edge swiped upward, and so on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeSlot {
    TapTL,
    TapTR,
    TapBL,
    TapBR,
    HoldTL,
    HoldTR,
    HoldBL,
    HoldBR,
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
    LeftUp,
    LeftDown,
    RightUp,
    RightDown,
}

/// Every slot, in the order the file writes them and `edge_slot_index` counts them.
pub const EDGE_SLOTS: [EdgeSlot; 16] = [
    EdgeSlot::TapTL, EdgeSlot::TapTR, EdgeSlot::TapBL, EdgeSlot::TapBR,
    EdgeSlot::HoldTL, EdgeSlot::HoldTR, EdgeSlot::HoldBL, EdgeSlot::HoldBR,
    EdgeSlot::TopRight, EdgeSlot::TopLeft, EdgeSlot::BottomRight, EdgeSlot::BottomLeft,
    EdgeSlot::LeftUp, EdgeSlot::LeftDown, EdgeSlot::RightUp, EdgeSlot::RightDown,
];

const K_KEYS: [&str; 16] = [
    "tap-top-left", "tap-top-right", "tap-bottom-left", "tap-bottom-right",
    "hold-top-left", "hold-top-right", "hold-bottom-left", "hold-bottom-right",
    "top-right", "top-left", "bottom-right", "bottom-left",
    "left-up", "left-down", "right-up", "right-down",
];

pub const EDGE_FILE: &str = "edge-gestures.ini";
/// edge-gestures.ini is read up to this size (shortcuts.ini's cap).
pub const EDGE_CAP: u64 = 65536;
/// Lines carried for a later version: each at most CARRY_LINE_MAX bytes, CARRY_MAX in all.
const CARRY_LINE_MAX: usize = 1024;
const CARRY_MAX: usize = 16384;

const HEADER: &str = "# Grimoire: corner and edge gestures (Settings > Corner & edge gestures). key = action name, empty for nothing.\nversion = 1\n";

/// The slot's position in EDGE_SLOTS (and in `EdgeMap::act`).
pub fn edge_slot_index(s: EdgeSlot) -> usize {
    s as usize
}

/// The slot's key in the file: "tap-top-left", "hold-bottom-right", "top-right", "left-up".
pub fn edge_slot_key(s: EdgeSlot) -> &'static str {
    K_KEYS[edge_slot_index(s)]
}

#[derive(Clone, Debug, Default)]
pub struct EdgeMap {
    /// The action of each slot, in EDGE_SLOTS order (0 nothing).
    pub act: [i32; 16],
    /// False after an unreadable file; Reset is the explicit recovery path.
    pub writable: bool,
    /// The lines carried for a later version, as they were (no newline).
    carried: Vec<String>,
}

fn isspace(c: u8) -> bool {
    c == b' ' || (b'\t'..=b'\r').contains(&c)
}

fn trim(s: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut n = s.len();
    while a < n && isspace(s[a]) {
        a += 1;
    }
    while n > a && isspace(s[n - 1]) {
        n -= 1;
    }
    &s[a..n]
}

/// A key or action name as a newer version may write one: letters, digits, ':', '_', '-', '.'.
fn name_like(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b':' | b'_' | b'-' | b'.'))
}

/// The key of a carried line.
fn line_key(line: &str) -> &str {
    line.split('=').next().unwrap_or("").trim()
}

impl EdgeMap {
    /// Drops a carried line with this key (a later line wins).
    fn uncarry(&mut self, key: &str) {
        self.carried.retain(|l| !line_key(l).eq_ignore_ascii_case(key));
    }

    /// Carries a line for a later version, in place of an earlier one with the same key: false when
    /// it does not fit.
    fn carry(&mut self, key: &str, line: &str) -> bool {
        let replaced: usize = self.carried.iter()
            .filter(|l| line_key(l).eq_ignore_ascii_case(key)).map(|l| l.len() + 1).sum();
        let total: usize = self.carried.iter().map(|l| l.len() + 1).sum();
        if line.len() > CARRY_LINE_MAX || total - replaced + line.len() + 1 > CARRY_MAX
            || self.carried.try_reserve(1).is_err()
        {
            return false;
        }
        self.uncarry(key);
        self.carried.push(line.to_string());
        true
    }

    /// One raw `key = value` line: false when refused.
    fn line(&mut self, line: &[u8]) -> bool {
        let Some(eq) = line.iter().position(|&c| c == b'=') else { return false };
        let (key, value) = (trim(&line[..eq]), trim(&line[eq + 1..]));
        let (Ok(line), Ok(key), Ok(value)) =
            (std::str::from_utf8(line), std::str::from_utf8(key), std::str::from_utf8(value))
        else {
            return false;
        };
        if !name_like(key.as_bytes()) {
            return false;
        }
        let slot = K_KEYS.iter().position(|k| k.eq_ignore_ascii_case(key));
        let action = match value {
            "" | "nothing" => Some(0),
            v => match action_by_name(v) {
                0 => None,
                a => Some(a),
            },
        };
        match (slot, action) {
            (Some(i), Some(a)) => {
                self.act[i] = a;
                self.uncarry(key);
                true
            }
            // an action a later version has: carried, and the slot does nothing meanwhile
            (Some(i), None) => {
                if !name_like(value.as_bytes()) || !self.carry(key, line.trim()) {
                    return false;
                }
                self.act[i] = 0;
                true
            }
            // the format's own version line: written afresh, never carried
            (None, _) if key.eq_ignore_ascii_case("version") => true,
            // a key a later version has
            (None, _) => self.carry(key, line.trim()),
        }
    }
}

/// edge-gestures.ini's lines over what m holds: how many lines were refused (comments, blank lines
/// and carried lines are not).
pub fn edgemap_parse(m: &mut EdgeMap, text: &[u8]) -> i32 {
    let mut refused = 0;
    for line in text.split(|&c| c == b'\n').filter(|l| !l.is_empty()) {
        let trimmed = trim(line);
        if trimmed.is_empty() || trimmed[0] == b'#' || trimmed[0] == b';' {
            continue;
        }
        if !m.line(line) {
            refused += 1;
        }
    }
    refused
}

/// The canonical file: the header, the assigned slots in EDGE_SLOTS order, then the carried lines.
pub fn edgemap_format(m: &EdgeMap, out: &mut Vec<u8>) {
    out.clear();
    out.extend_from_slice(HEADER.as_bytes());
    for s in EDGE_SLOTS {
        let a = m.act[edge_slot_index(s)];
        if a != 0 {
            let name = action_info(a).map_or("", |i| i.name);
            out.extend_from_slice(format!("{} = {}\n", edge_slot_key(s), name).as_bytes());
        }
    }
    for l in &m.carried {
        out.extend_from_slice(l.as_bytes());
        out.push(b'\n');
    }
}

/// An empty map, then the file at path over it: the lines refused, or -1 when the file is there but
/// cannot be read (not a file, over 64 KiB, a read error), which leaves it empty and unwritable until
/// Reset. A missing file is an empty map (0).
pub fn edgemap_load(m: &mut EdgeMap, path: &str) -> i32 {
    *m = EdgeMap { writable: true, ..EdgeMap::default() };
    match crate::shortcuts::ini_read_bounded(path, EDGE_CAP) {
        Ok(Some(text)) => edgemap_parse(m, &text),
        Ok(None) => 0,
        Err(()) => {
            m.writable = false;
            -1
        }
    }
}

/// Atomic; a map with nothing assigned and nothing carried removes the file. Refused (-1) for an
/// unreadable source until Reset.
pub fn edgemap_save(m: &EdgeMap, path: &str) -> i32 {
    if !m.writable {
        return -1;
    }
    let mut text = Vec::new();
    edgemap_format(m, &mut text);
    if text.len() > EDGE_CAP as usize {
        return -1;
    }
    if text.len() == HEADER.len() {
        return match std::fs::remove_file(path) {
            Ok(()) => 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 1,
            Err(_) => -1,
        };
    }
    write_file_atomic(path, &text)
}

/// Removes the file and empties the map: the way out of an unreadable one. -1 when it cannot be removed.
pub fn edgemap_reset(m: &mut EdgeMap, path: &str) -> i32 {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return -1,
    }
    *m = EdgeMap { writable: true, ..EdgeMap::default() };
    0
}

/// The action a slot does, 0 for nothing.
pub fn edgemap_action(m: &EdgeMap, s: EdgeSlot) -> i32 {
    m.act[edge_slot_index(s)]
}

/// Binds a slot (0 for nothing), dropping a carried line for the same key so the next load does not
/// read it over the pick.
pub fn edgemap_set(m: &mut EdgeMap, s: EdgeSlot, action: i32) {
    m.act[edge_slot_index(s)] = action;
    m.uncarry(edge_slot_key(s));
}

/// Whether any slot has an action.
pub fn edgemap_any(m: &EdgeMap) -> bool {
    m.act.iter().any(|&a| a != 0)
}

// ---- The recognizer: one finger's contact, followed from the down to the lift. Pure: no App, no I/O,
// no clock (the caller's times come in as arguments, compared with wrapping_sub: the PORTING timing
// rule, as touchgest.rs). Sizes are mm, turned to integer px once at the down (mm_to_px at the
// screen's dpi). Design: docs/superpowers/specs/2026-12-24-corner-edge-gestures-design.md, sections
// "Zones" and "Recognition".

/// A corner square is this many mm on a side.
pub const EDGE_CORNER_MM: f32 = 12.0;
/// An edge strip is this many mm deep.
pub const EDGE_STRIP_MM: f32 = 8.0;
/// A swipe may stray this far (mm) from its edge (the strip plus drift; for the top edge, from the
/// bottom of the status strip).
pub const EDGE_DRIFT_MM: f32 = 14.0;
/// A swipe is at least this long (mm) along its edge.
pub const EDGE_SWIPE_MM: f32 = 25.0;
/// A tap or hold moves less than this (mm).
pub const EDGE_STILL_MM: f32 = 3.0;
/// A tap lifts within this many ms.
pub const EDGE_TAP_MS: u32 = 350;
/// A hold fires at this many ms (before upstream's 600 ms hold can).
pub const EDGE_HOLD_MS: u32 = 450;
/// A swipe's travel along its edge is at least this times its net travel across it.
pub const EDGE_ALONG_RATIO: f32 = 2.0;

/// The screen as held (logical px): its size, its dpi and the height of the status strip.
#[derive(Clone, Copy, Debug)]
pub struct EdgeGeom {
    pub w: i32,
    pub h: i32,
    pub dpi: f32,
    /// The status strip's height: the top corner squares and the side strips start below it.
    pub top: i32,
}

/// A recognized gesture: the slot, and where the contact started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeHit {
    pub slot: EdgeSlot,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeVerdict {
    /// Not following (not ours, or nothing left to become).
    Idle,
    /// Following the contact; it may still become a gesture.
    Follow,
    /// It is a gesture: run its action.
    Fire(EdgeHit),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// An edge a contact may still swipe along: the slots of its two directions (the lesser coordinate
/// first: up, left) that have an action, and how far from the edge it may stray.
#[derive(Clone, Copy, Debug)]
struct Lane {
    edge: Edge,
    less: Option<EdgeSlot>,
    more: Option<EdgeSlot>,
    band: f32,
}

#[derive(Clone, Debug, Default)]
pub struct EdgeTracker {
    on: bool,
    /// A hold fired: the rest of the contact is ours and does nothing.
    swallow: bool,
    t0: u32,
    x0: f32,
    y0: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    still_px: f32,
    swipe_px: f32,
    /// The corner's tap and hold slots (None when unassigned), and whether the finger is still.
    tap: Option<EdgeSlot>,
    hold: Option<EdgeSlot>,
    still: bool,
    /// At most two edges (a corner square belongs to both of its edges' strips).
    lanes: [Option<Lane>; 2],
}

fn px(g: &EdgeGeom, mm: f32) -> f32 {
    mm_to_px(mm, g.dpi).round()
}

fn assigned(m: &EdgeMap, s: EdgeSlot) -> Option<EdgeSlot> {
    (edgemap_action(m, s) != 0).then_some(s)
}

/// How far a point is from an edge.
fn off_edge(e: Edge, x: f32, y: f32, w: f32, h: f32) -> f32 {
    match e {
        Edge::Left => x,
        Edge::Right => w - x,
        Edge::Top => y,
        Edge::Bottom => h - y,
    }
}

pub fn edge_reset(t: &mut EdgeTracker) {
    *t = EdgeTracker::default();
}

/// Whether a contact is being followed (a swallowed one too).
pub fn edge_following(t: &EdgeTracker) -> bool {
    t.on
}

fn edge_start(t: &mut EdgeTracker, g: &EdgeGeom, x: f32, y: f32, t_ms: u32) {
    *t = EdgeTracker {
        on: true,
        t0: t_ms,
        x0: x,
        y0: y,
        x,
        y,
        w: g.w as f32,
        h: g.h as f32,
        still_px: px(g, EDGE_STILL_MM),
        swipe_px: px(g, EDGE_SWIPE_MM),
        still: true,
        ..EdgeTracker::default()
    };
}

fn edge_settle(t: &mut EdgeTracker) -> EdgeVerdict {
    if t.tap.is_none() && t.hold.is_none() && t.lanes.iter().all(|l| l.is_none()) {
        edge_reset(t);
        EdgeVerdict::Idle
    } else {
        EdgeVerdict::Follow
    }
}

/// A page contact goes down. Follows when it lands in a corner square or an edge strip with a slot it
/// could still become (the top edge is only ever started by `edge_begin_top`).
pub fn edge_begin(t: &mut EdgeTracker, m: &EdgeMap, g: &EdgeGeom, x: f32, y: f32, t_ms: u32) -> EdgeVerdict {
    edge_reset(t);
    let (w, h, top) = (g.w as f32, g.h as f32, g.top as f32);
    if x < 0.0 || x >= w || y < top || y >= h {
        return EdgeVerdict::Idle;
    }
    edge_start(t, g, x, y, t_ms);
    let (c, s, d) = (px(g, EDGE_CORNER_MM), px(g, EDGE_STRIP_MM), px(g, EDGE_DRIFT_MM));
    let left = x < c;
    let right = x >= w - c;
    let upper = y < top + c;
    let lower = y >= h - c;
    let corner = match (left, right, upper, lower) {
        (true, _, true, _) => Some((EdgeSlot::TapTL, EdgeSlot::HoldTL)),
        (_, true, true, _) => Some((EdgeSlot::TapTR, EdgeSlot::HoldTR)),
        (true, _, _, true) => Some((EdgeSlot::TapBL, EdgeSlot::HoldBL)),
        (_, true, _, true) => Some((EdgeSlot::TapBR, EdgeSlot::HoldBR)),
        _ => None,
    };
    if let Some((tap, hold)) = corner {
        t.tap = assigned(m, tap);
        t.hold = assigned(m, hold);
    }
    let in_corner = corner.is_some();
    let mut lanes = [None; 4];
    if x < s || (in_corner && left) {
        lanes[0] = Some(Lane { edge: Edge::Left, less: assigned(m, EdgeSlot::LeftUp), more: assigned(m, EdgeSlot::LeftDown), band: d });
    }
    if x >= w - s || (in_corner && right) {
        lanes[1] = Some(Lane { edge: Edge::Right, less: assigned(m, EdgeSlot::RightUp), more: assigned(m, EdgeSlot::RightDown), band: d });
    }
    if y >= h - s || (in_corner && lower) {
        lanes[2] = Some(Lane { edge: Edge::Bottom, less: assigned(m, EdgeSlot::BottomLeft), more: assigned(m, EdgeSlot::BottomRight), band: d });
    }
    // two at most: a corner square is on two edges, a strip on one (a strip is shallower than a square)
    let mut n = 0;
    for l in lanes.into_iter().flatten().filter(|l| l.less.is_some() || l.more.is_some()) {
        if n < t.lanes.len() {
            t.lanes[n] = Some(l);
            n += 1;
        }
    }
    edge_settle(t)
}

/// A contact goes down on the status strip (`y < g.top`): follows for the top-edge swipes only.
pub fn edge_begin_top(t: &mut EdgeTracker, m: &EdgeMap, g: &EdgeGeom, x: f32, y: f32, t_ms: u32) -> EdgeVerdict {
    edge_reset(t);
    if x < 0.0 || x >= g.w as f32 || y < 0.0 || y >= g.top as f32 {
        return EdgeVerdict::Idle;
    }
    edge_start(t, g, x, y, t_ms);
    let (less, more) = (assigned(m, EdgeSlot::TopLeft), assigned(m, EdgeSlot::TopRight));
    if less.is_some() || more.is_some() {
        // the drift is measured from the bottom of the strip, which the swipe may leave
        t.lanes[0] = Some(Lane { edge: Edge::Top, less, more, band: g.top as f32 + px(g, EDGE_DRIFT_MM) });
    }
    edge_settle(t)
}

/// The finger moved: `Idle` (and reset) once nothing it could become is left.
pub fn edge_move(t: &mut EdgeTracker, x: f32, y: f32, _t_ms: u32) -> EdgeVerdict {
    if !t.on {
        return EdgeVerdict::Idle;
    }
    t.x = x;
    t.y = y;
    if t.swallow {
        return EdgeVerdict::Follow;
    }
    let (dx, dy) = (x - t.x0, y - t.y0);
    if t.still && dx * dx + dy * dy >= t.still_px * t.still_px {
        t.still = false;
        t.tap = None;
        t.hold = None;
    }
    let (w, h) = (t.w, t.h);
    for l in t.lanes.iter_mut() {
        if l.is_some_and(|l| off_edge(l.edge, x, y, w, h) > l.band) {
            *l = None;
        }
    }
    edge_settle(t)
}

/// The finger lifted: `Fire` for a tap or a swipe, else `Idle`; the tracker is reset either way.
pub fn edge_up(t: &mut EdgeTracker, x: f32, y: f32, t_ms: u32) -> EdgeVerdict {
    let done = std::mem::take(t);
    if !done.on || done.swallow {
        return EdgeVerdict::Idle;
    }
    let (dx, dy) = (x - done.x0, y - done.y0);
    if done.still && dx * dx + dy * dy < done.still_px * done.still_px {
        if let Some(slot) = done.tap.filter(|_| t_ms.wrapping_sub(done.t0) <= EDGE_TAP_MS) {
            return EdgeVerdict::Fire(EdgeHit { slot, x: done.x0, y: done.y0 });
        }
    }
    for l in done.lanes.iter().flatten() {
        if off_edge(l.edge, x, y, done.w, done.h) > l.band {
            continue;
        }
        let (along, across) = match l.edge {
            Edge::Left | Edge::Right => (dy, dx),
            Edge::Top | Edge::Bottom => (dx, dy),
        };
        if along.abs() < done.swipe_px || along.abs() < EDGE_ALONG_RATIO * across.abs() {
            continue;
        }
        if let Some(slot) = if along < 0.0 { l.less } else { l.more } {
            return EdgeVerdict::Fire(EdgeHit { slot, x: done.x0, y: done.y0 });
        }
    }
    EdgeVerdict::Idle
}

/// Time passes with the finger down: a still corner hold fires at 450 ms, once, and the rest of the
/// contact is then swallowed.
pub fn edge_tick(t: &mut EdgeTracker, t_ms: u32) -> EdgeVerdict {
    if !t.on || t.swallow {
        return if t.on { EdgeVerdict::Follow } else { EdgeVerdict::Idle };
    }
    if let Some(slot) = t.hold.filter(|_| t.still && t_ms.wrapping_sub(t.t0) >= EDGE_HOLD_MS) {
        t.swallow = true;
        return EdgeVerdict::Fire(EdgeHit { slot, x: t.x0, y: t.y0 });
    }
    EdgeVerdict::Follow
}

// ---- On the page: the App's side. The editor's hooks (editor.rs, each a line marked `fork: Edge
// gestures`) call these; the recognizer above does the deciding. A contact is observed in parallel with
// the page's own handling and claimed only when it is recognized (`Fire`): the hook then cancels the
// page's handling of that contact and runs the action. Design: the spec's "Fitting into the existing
// finger path" and "What firing looks like".

/// The map, the contact being followed, and what last fired (probes `edge.*`).
#[derive(Default)]
pub struct EdgeState {
    pub map: EdgeMap,
    pub tr: EdgeTracker,
    pub last: Option<EdgeSlot>,
    pub fired: u32,
    /// The tracker's contact started on the status strip (`edge_top_event`), not on the page.
    top: bool,
}

/// `<root>/edge-gestures.ini`.
pub fn edge_file_path() -> String {
    cformat!("%s/%s", &store_root(), EDGE_FILE)
}

/// `<root>/edge-gestures.ini` again (at the start, and where Settings reloads the gesture files).
pub fn app_edge_load(a: &mut App) {
    let path = edge_file_path();
    let n = edgemap_load(&mut a.edge.map, &path);
    edge_reset(&mut a.edge.tr);
    if n > 0 {
        qlog!("edge gestures: %d line(s) of edge-gestures.ini not used", n);
    } else if n < 0 {
        qlog!("edge gestures: edge-gestures.ini could not be read; no corner or edge gestures");
    }
}

/// Drops the contact being followed (sleep: the finger may be lifted while the app is not looking).
pub fn edge_forget(a: &mut App) {
    edge_reset(&mut a.edge.tr);
    a.edge.top = false;
}

/// The screen as held, for the recognizer.
pub fn edge_geom(a: &App) -> EdgeGeom {
    EdgeGeom { w: a.w, h: a.h, dpi: a.dpi, top: crate::globalui::gui_status_h() }
}

/// A contact on the page may be followed: gestures on, an action bound somewhere, the page awake and
/// open with nothing over it, and the contact not spoiled by the pen or a palm.
pub fn edge_page_ok(a: &App) -> bool {
    a.settings.gestures && a.scr == ScreenId::Editor && !a.asleep && edgemap_any(&a.edge.map)
        && crate::editor::edge::edge_page_free(a)
}

fn edge_time(ev: &InEvent) -> u32 {
    if ev.k_ms != 0 { ev.k_ms } else { ev.t_ms }
}

/// A finger came down on the page (the page's own tap, hold and shape handling go on regardless).
pub fn edge_page_down(a: &mut App, ev: &InEvent) {
    if !edge_page_ok(a) {
        edge_reset(&mut a.edge.tr);
        return;
    }
    let g = edge_geom(a);
    let (x, y, t) = (ev.x, ev.y, edge_time(ev));
    let e = &mut a.edge;
    if (y as i32) < g.top {
        edge_begin_top(&mut e.tr, &e.map, &g, x, y, t);
    } else {
        edge_begin(&mut e.tr, &e.map, &g, x, y, t);
    }
}

/// The rest of a contact the page's link owner holds (ph 1 a move, 2 the lift or the cancel). Some
/// once, with the tracker already reset, when it is a gesture; the cancel only resets.
pub fn edge_page_pointer(a: &mut App, ph: i32, ev: &InEvent) -> Option<EdgeHit> {
    if !edge_following(&a.edge.tr) {
        return None;
    }
    if !crate::editor::edge::edge_page_owns(a) {
        edge_reset(&mut a.edge.tr);
        return None;
    }
    if ph == 2 && touch_cancelled(ev) {
        edge_reset(&mut a.edge.tr);
        return None;
    }
    let t = edge_time(ev);
    let v = if ph == 1 { edge_move(&mut a.edge.tr, ev.x, ev.y, t) } else { edge_up(&mut a.edge.tr, ev.x, ev.y, t) };
    match v {
        EdgeVerdict::Fire(h) if edge_page_ok(a) => Some(h),
        _ => None,
    }
}

/// Time passes with a finger down: a still corner hold fires at 450 ms.
pub fn edge_page_tick(a: &mut App, now: u32) -> Option<EdgeHit> {
    if !edge_following(&a.edge.tr) || a.edge.top {
        return None; // (a status-strip contact is `edge_top_event`'s: the page's owner never holds it)
    }
    if !crate::editor::edge::edge_page_owns(a) {
        edge_reset(&mut a.edge.tr); // (the page let go of the contact without a lift: sleep, another screen, ...)
        return None;
    }
    match edge_tick(&mut a.edge.tr, now) {
        // (a hold on a link with a card is the link's: the page's own hold opens the card)
        EdgeVerdict::Fire(h) if edge_page_ok(a) && !crate::editor::edge::edge_card_under(a, h.x, h.y) => Some(h),
        _ => None,
    }
}

/// The status strip's contacts, before quick settings sees them (app.rs, `app_event_screens`): the top-edge
/// swipes. Quick settings owns the strip (a tap hides or shows the bar, a pull down opens the panel), so the
/// contact is only observed here: the down is never consumed, and neither is a move while quick settings is
/// still tracking it (the move on which it gives up for a sideways swipe is its own). The moves after that
/// and the lift are ours once the tracker is following; a tap or a pull down is not a swipe, and stays quick
/// settings'. True when the event is consumed.
pub fn edge_top_event(a: &mut App, ev: &InEvent) -> bool {
    match ev.type_ {
        InType::TouchDown => {
            if a.edge.top {
                edge_reset(&mut a.edge.tr);
                a.edge.top = false;
            }
            let g = edge_geom(a);
            if ev.y < g.top as f32 && !a.quick.open && !crate::quick::quick_tracking(a)
                && a.settings.gestures && !a.asleep && edgemap_any(&a.edge.map) && !crate::edgegest_sheet::es_is_open(a)
                && crate::editor::edge::edge_top_free(a, ev)
                && !crate::editor::editor_control_at(a, ev.x, ev.y)
            {
                let e = &mut a.edge;
                let v = edge_begin_top(&mut e.tr, &e.map, &g, ev.x, ev.y, edge_time(ev));
                e.top = v == EdgeVerdict::Follow;
            }
            false
        }
        InType::TouchMove if a.edge.top => {
            if a.quick.open {
                edge_reset(&mut a.edge.tr);
                a.edge.top = false;
                return false;
            }
            let v = edge_move(&mut a.edge.tr, ev.x, ev.y, edge_time(ev));
            a.edge.top = v != EdgeVerdict::Idle;
            a.edge.top && !crate::quick::quick_tracking(a)
        }
        InType::TouchUp if a.edge.top => {
            a.edge.top = false;
            if a.quick.open || touch_cancelled(ev) {
                edge_reset(&mut a.edge.tr);
                return false;
            }
            let v = edge_up(&mut a.edge.tr, ev.x, ev.y, edge_time(ev));
            match v {
                EdgeVerdict::Fire(h) if !crate::quick::quick_tracking(a) && edge_top_ok(a, ev) => {
                    edge_fire(a, h);
                    true
                }
                _ => false,
            }
        }
        // a pinch or the pen: the contact is no longer a lone finger's swipe (a second finger's down
        // resets it above)
        InType::PinchBegin | InType::PinchMove | InType::PinchEnd
        | InType::PenDown | InType::PenMove | InType::PenHover | InType::PenLeave if a.edge.top => {
            edge_reset(&mut a.edge.tr);
            a.edge.top = false;
            false
        }
        _ => false,
    }
}

fn edge_top_ok(a: &App, ev: &InEvent) -> bool {
    a.settings.gestures && !a.asleep && crate::editor::edge::edge_top_free(a, ev)
}

/// Runs the slot's action as a touch gesture would, at the contact's start. The action's name shows
/// only when it did something and raised no toast of its own (as a finger shape's does).
pub fn edge_fire(a: &mut App, hit: EdgeHit) {
    // (a corner's tap on a badge or a link opens that, as the page's own tap would, and is not the corner's)
    if matches!(hit.slot, EdgeSlot::TapTL | EdgeSlot::TapTR | EdgeSlot::TapBL | EdgeSlot::TapBR)
        && crate::editor::edge::edge_tap_follows(a, hit.x, hit.y)
    {
        return;
    }
    a.edge.last = Some(hit.slot);
    a.edge.fired = a.edge.fired.wrapping_add(1);
    let action = edgemap_action(&a.edge.map, hit.slot);
    if action == 0 {
        return;
    }
    let (changes, settings, toast_before, screen_before) = (a.changes, a.settings, a.toast_until, a.scr);
    let pages_before = crate::editor::edge::edge_pages_open(a);
    // (as fs_fire: no toast over a view that took the whole screen: another screen, sleep, the Pages view)
    if crate::editor::editor_shortcut_at(a, action, hit.x, hit.y, ActionSrc::Touch)
        && (a.changes != changes || a.settings != settings)
        && a.scr == screen_before && !a.asleep && (pages_before || !crate::editor::edge::edge_pages_open(a))
        && a.toast_until == toast_before
    {
        app_toast(a, action_label(action), 1200);
    }
}

/// `edge.last` (the slot's key or empty), `edge.fired` (how many), `edge.following` and `edge.writable`.
pub fn edge_probe(a: &App, key: &str, out: &mut String, cap: usize) -> i32 {
    match key {
        "edge.last" => csnprintf!(out, cap, "%s", a.edge.last.map_or("", edge_slot_key)),
        "edge.fired" => csnprintf!(out, cap, "%d", a.edge.fired as i32),
        "edge.following" => csnprintf!(out, cap, "%d", edge_following(&a.edge.tr) as i32),
        "edge.writable" => csnprintf!(out, cap, "%d", a.edge.map.writable as i32),
        _ => return -1,
    };
    0
}

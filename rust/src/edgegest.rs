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

//! Back/Forward reading history of places: `root/nav-history.ini` (fork).
//!
//! Pure model owning the list of visited places (notebook, page, view), the cursor,
//! browser-style truncation, missing-place pruning, and the `.ini` file format.
//! Only `nav_history_path`, `nav_history_load`, and `nav_history_save` touch the store.

use std::fmt::Write as _;
use std::io::Read as _;

/// Maximum number of places retained in the reading history; the oldest drop off.
pub const NAV_CAP: usize = 50;

/// Maximum size in bytes of `nav-history.ini` accepted on load.
const NAV_FILE_MAX: u64 = 64 * 1024;

/// One visited spot in a notebook together with the view it was left at.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Place {
    pub nb: String,
    pub pid: u32,
    pub zoom: f32,
    pub ox: f32,
    pub oy: f32,
    pub view_w: i32,
    pub view_h: i32,
}

impl Place {
    /// True when two places name the same notebook and page id (ignoring view).
    pub fn same_spot(&self, o: &Place) -> bool {
        self.nb == o.nb && self.pid == o.pid
    }
}

/// Direction to step through the reading history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Back,
    Forward,
}

/// Browser-style reading history: oldest-first list of places with a cursor at the current place.
#[derive(Clone, Debug, Default)]
pub struct NavHistory {
    places: Vec<Place>,
    cursor: usize,
}

impl NavHistory {
    /// Number of places currently recorded.
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// True when no places have been recorded.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// Index of the current place, or `0` when empty.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The place at the cursor, or `None` when empty.
    pub fn current(&self) -> Option<&Place> {
        self.places.get(self.cursor)
    }

    /// The place at index `i`, if in bounds.
    pub fn place(&self, i: usize) -> Option<&Place> {
        self.places.get(i)
    }

    /// Where the owner is now (page turns, view). Same notebook as the current place overwrites
    /// it in place (preserving any forward entries); a different notebook or empty history
    /// behaves as `jump(here)`.
    pub fn note_here(&mut self, here: Place) {
        if let Some(cur) = self.places.get_mut(self.cursor) {
            if cur.nb == here.nb {
                *cur = here;
                return;
            }
        }
        self.jump(here);
    }

    /// A jump arrived at `to`: drop every place after the cursor, then append `to` and point the
    /// cursor at it, unless `to.same_spot(current)` (then only the current place's view is
    /// updated). Oldest entries drop off past `NAV_CAP`.
    pub fn jump(&mut self, to: Place) {
        if let Some(cur) = self.places.get_mut(self.cursor) {
            if cur.same_spot(&to) {
                *cur = to;
                return;
            }
            self.places.truncate(self.cursor + 1);
        }
        self.places.push(to);
        if self.places.len() > NAV_CAP {
            let excess = self.places.len() - NAV_CAP;
            self.places.drain(0..excess);
        }
        self.cursor = self.places.len().saturating_sub(1);
    }

    /// Takes every place of notebook `nb` out of the history (the cursor stays on the place it was at, or the
    /// nearest one before it). True when any was removed.
    pub fn forget_nb(&mut self, nb: &str) -> bool {
        let before = self.places.len();
        if !self.places.iter().any(|p| p.nb == nb) {
            return false;
        }
        let kept_before_cursor = self.places.iter().take(self.cursor + 1).filter(|p| p.nb != nb).count();
        self.places.retain(|p| p.nb != nb);
        self.cursor = kept_before_cursor.saturating_sub(1).min(self.places.len().saturating_sub(1));
        self.places.len() != before
    }

    /// The index Back/Forward would go to from `here`: walks from the cursor in `dir`, removing
    /// places for which `exists` is false (keeping the cursor pointing at the same current place),
    /// skipping places with `same_spot(here)`. Returns `None` when nothing acceptable remains.
    pub fn target(
        &mut self,
        dir: Dir,
        here: &Place,
        exists: &dyn Fn(&Place) -> bool,
    ) -> Option<usize> {
        if self.places.is_empty() {
            return None;
        }
        match dir {
            Dir::Back => {
                let mut i = self.cursor;
                while i > 0 {
                    i -= 1;
                    if !exists(&self.places[i]) {
                        self.places.remove(i);
                        self.cursor -= 1;
                    } else if !self.places[i].same_spot(here) {
                        return Some(i);
                    }
                }
                None
            }
            Dir::Forward => {
                let mut i = self.cursor + 1;
                while i < self.places.len() {
                    if !exists(&self.places[i]) {
                        self.places.remove(i);
                    } else if self.places[i].same_spot(here) {
                        i += 1;
                    } else {
                        return Some(i);
                    }
                }
                None
            }
        }
    }

    /// Like `target`, read-only and without pruning: used for Links bar labels.
    pub fn peek(&self, dir: Dir, here: &Place) -> Option<&Place> {
        if self.places.is_empty() {
            return None;
        }
        match dir {
            Dir::Back => self
                .places
                .get(..self.cursor)?
                .iter()
                .rev()
                .find(|p| !p.same_spot(here)),
            Dir::Forward => self
                .places
                .get(self.cursor + 1..)?
                .iter()
                .find(|p| !p.same_spot(here)),
        }
    }

    /// Move the cursor to index `i` (ignored if `i >= len`).
    pub fn move_to(&mut self, i: usize) {
        if i < self.places.len() {
            self.cursor = i;
        }
    }

    /// Serialize the history to `nav-history.ini` text (oldest place first).
    pub fn to_ini(&self) -> String {
        let mut out = String::with_capacity(32 + self.places.len() * 48);
        let _ = writeln!(out, "cursor={}", self.cursor);
        for p in &self.places {
            let _ = writeln!(
                out,
                "{} {} {} {} {} {} {}",
                p.nb, p.pid, p.zoom, p.ox, p.oy, p.view_w, p.view_h
            );
        }
        out
    }

    /// Parse `nav-history.ini` text. Never panics on any input: malformed lines are skipped, at
    /// most `NAV_CAP` newest places are kept, and the cursor is clamped to `len - 1` (`0` when
    /// empty).
    pub fn from_ini(text: &str) -> NavHistory {
        let mut places: Vec<Place> = Vec::new();
        let mut cursor: usize = 0;

        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("cursor=") {
                if let Ok(c) = rest.trim().parse::<usize>() {
                    cursor = c;
                }
                continue;
            }
            if let Some(place) = parse_place_line(line) {
                places.push(place);
            }
        }

        if places.len() > NAV_CAP {
            let excess = places.len() - NAV_CAP;
            places.drain(0..excess);
            cursor = cursor.saturating_sub(excess);
        }
        if places.is_empty() {
            cursor = 0;
        } else if cursor >= places.len() {
            cursor = places.len() - 1;
        }

        NavHistory { places, cursor }
    }
}

fn parse_place_line(line: &str) -> Option<Place> {
    let mut parts = line.split_ascii_whitespace();
    let nb = parts.next()?;
    if nb.is_empty() || nb.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let pid = parts.next()?.parse::<u32>().ok()?;
    let zoom = parts.next()?.parse::<f32>().ok()?;
    let ox = parts.next()?.parse::<f32>().ok()?;
    let oy = parts.next()?.parse::<f32>().ok()?;
    let view_w = parts.next()?.parse::<i32>().ok()?;
    let view_h = parts.next()?.parse::<i32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if !zoom.is_finite() || !ox.is_finite() || !oy.is_finite() {
        return None;
    }
    Some(Place {
        nb: nb.to_string(),
        pid,
        zoom,
        ox,
        oy,
        view_w,
        view_h,
    })
}

/// Path to the saved reading history file inside the active store root.
pub fn nav_history_path() -> String {
    format!("{}/nav-history.ini", crate::store::store_root())
}

/// Load the reading history from disk; missing, unreadable, or over-64 KiB files yield an empty
/// default history.
pub fn nav_history_load() -> NavHistory {
    let path = nav_history_path();
    let Ok(md) = std::fs::symlink_metadata(&path) else {
        return NavHistory::default();
    };
    if !md.is_file() || md.len() > NAV_FILE_MAX {
        return NavHistory::default();
    }
    let Ok(file) = std::fs::File::open(&path) else {
        return NavHistory::default();
    };
    let mut buf = Vec::new();
    if file.take(NAV_FILE_MAX + 1).read_to_end(&mut buf).is_err() {
        return NavHistory::default();
    }
    if buf.len() as u64 > NAV_FILE_MAX {
        return NavHistory::default();
    }
    let Ok(text) = std::str::from_utf8(&buf) else {
        return NavHistory::default();
    };
    NavHistory::from_ini(text)
}

/// Atomically persist the reading history to `nav-history.ini`.
pub fn nav_history_save(h: &NavHistory) {
    let path = nav_history_path();
    let data = h.to_ini();
    let _ = crate::util::write_file_atomic(&path, data.as_bytes());
}

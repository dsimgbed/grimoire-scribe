//! Session log binary format (`notebooks/<id>/sessions/<sid>.log`, fork: Sessions).
//!
//! Why a separate log: Grimoire's `.qpg` page files hold only the current surviving strokes with
//! relative per-stroke timestamps, so erased ink, lasso moves and wall/boot clock times cannot be
//! reconstructed from the page file alone. A session records every ink change into an append-only
//! binary log that is completely self-contained (each added stroke carries its own serialized QPG1
//! blank page), so replay never touches or depends on the live page file and later edits cannot
//! break an existing session.
//!
//! On-disk layout (little-endian throughout):
//!   - 8-byte file header: `LOG_MAGIC` (`b"GRSESS01"`).
//!   - Zero or more framed records, each: `u8 kind` + `u32 payload_len` + `payload[payload_len]`.
//!     - Kind 1 (`Anchor`): `u32 t`, `u64 boot_ms`, `i64 real_ms` (20 bytes).
//!     - Kind 2 (`View`):   `u32 t`, `u32 page` (8 bytes).
//!     - Kind 3 (`Add`):    `u32 t`, `u32 page`, `u64 key`, followed by `page_serialize` bytes of
//!       a `PAPER_BLANK` page (`page_w × page_h`) containing only that stroke.
//!     - Kind 4 (`Remove`): `u32 t`, `u32 page`, `u64 key` (16 bytes).
//!     - Kind 5 (`Stop`):   `u32 t` (4 bytes).
//!
//! `t` is milliseconds since session start on the monotonic boot clock (`CLOCK_BOOTTIME`).
//! Base-snapshot convention: when a page is first seen in a session (`session_start` at `t = 0`,
//! or the first `View` / touch of a page at `t_first`), any pre-existing strokes on that page are
//! emitted as `Add` records at that exact same `t_first` before any `Remove`, later timestamp, or
//! subsequent `View` of the page. Replay renders those base strokes normally, while tap-to-seek
//! (`session_replay::ink_time_at`) skips them so tapping pre-session ink does not jump.
//! Decoding stops cleanly at the first truncated record, unknown kind, or unparseable payload and
//! returns all valid records decoded before it so a crash mid-write never discards earlier ink.

use crate::prelude::*;
use std::collections::HashMap;

/// Restart-stable stroke identity computed from the stroke's tool, seed, ext bytes, point count,
/// and first/last point coordinates (never its memory address).
pub type StrokeKey = u64;

/// Eight-byte magic header at the start of every v1 session log file.
pub const LOG_MAGIC: &[u8; 8] = b"GRSESS01";

const KIND_ANCHOR: u8 = 1;
const KIND_VIEW: u8 = 2;
const KIND_ADD: u8 = 3;
const KIND_REMOVE: u8 = 4;
const KIND_STOP: u8 = 5;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// One record in an ink session log. `t` is milliseconds since session start on the boot clock.
#[derive(Clone, Debug)]
pub enum Rec {
    Anchor { t: u32, boot_ms: u64, real_ms: i64 },
    View { t: u32, page: u32 },
    Add { t: u32, page: u32, key: StrokeKey, stroke: Box<Stroke> },
    Remove { t: u32, page: u32, key: StrokeKey },
    Stop { t: u32 },
}

#[inline]
fn fnv1a_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// Computes an O(1) restart-stable FNV-1a 64-bit key for `s` over `tool as u8`, `seed`, `ext`,
/// `pts.len() as u32`, and the `f32` bit patterns of `(x, y)` of the first and last point.
pub fn stroke_key(s: &Stroke) -> StrokeKey {
    let mut h = FNV_OFFSET_BASIS;
    h = fnv1a_bytes(h, &[s.tool.0 as u8]);
    h = fnv1a_bytes(h, &s.seed.to_le_bytes());
    h = fnv1a_bytes(h, &s.ext);
    h = fnv1a_bytes(h, &(s.pts.len() as u32).to_le_bytes());
    if let (Some(first), Some(last)) = (s.pts.first(), s.pts.last()) {
        h = fnv1a_bytes(h, &first.x.to_bits().to_le_bytes());
        h = fnv1a_bytes(h, &first.y.to_bits().to_le_bytes());
        h = fnv1a_bytes(h, &last.x.to_bits().to_le_bytes());
        h = fnv1a_bytes(h, &last.y.to_bits().to_le_bytes());
    }
    h
}

/// Appends one framed record (`u8 kind` + `u32 LE payload length` + little-endian payload) to `out`.
/// For `Rec::Add`, the payload ends with `page_serialize` bytes of a Blank `page_w × page_h` page
/// holding only that stroke.
pub fn rec_encode(r: &Rec, page_w: i32, page_h: i32, out: &mut Vec<u8>) {
    match r {
        Rec::Anchor { t, boot_ms, real_ms } => {
            out.push(KIND_ANCHOR);
            out.extend_from_slice(&20u32.to_le_bytes());
            out.extend_from_slice(&t.to_le_bytes());
            out.extend_from_slice(&boot_ms.to_le_bytes());
            out.extend_from_slice(&real_ms.to_le_bytes());
        }
        Rec::View { t, page } => {
            out.push(KIND_VIEW);
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend_from_slice(&t.to_le_bytes());
            out.extend_from_slice(&page.to_le_bytes());
        }
        Rec::Add { t, page, key, stroke } => {
            let mut one = page_new(page_w, page_h, PAPER_BLANK);
            one.strokes.push(stroke.clone());
            let mut qpg = Vec::new();
            if page_serialize(&one, &mut qpg) != 0 {
                return;
            }
            let Ok(plen) = u32::try_from(16usize.saturating_add(qpg.len())) else {
                return;
            };
            out.push(KIND_ADD);
            out.extend_from_slice(&plen.to_le_bytes());
            out.extend_from_slice(&t.to_le_bytes());
            out.extend_from_slice(&page.to_le_bytes());
            out.extend_from_slice(&key.to_le_bytes());
            out.extend_from_slice(&qpg);
        }
        Rec::Remove { t, page, key } => {
            out.push(KIND_REMOVE);
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(&t.to_le_bytes());
            out.extend_from_slice(&page.to_le_bytes());
            out.extend_from_slice(&key.to_le_bytes());
        }
        Rec::Stop { t } => {
            out.push(KIND_STOP);
            out.extend_from_slice(&4u32.to_le_bytes());
            out.extend_from_slice(&t.to_le_bytes());
        }
    }
}

#[inline]
fn read_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[inline]
fn read_u64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

#[inline]
fn read_i64(b: &[u8]) -> i64 {
    i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Decodes a session log buffer starting with `LOG_MAGIC`.
///
/// Returns `(records, clean_end)`. If the magic is missing or wrong, returns `(vec![], false)`.
/// Stops at the first record that is truncated, has an unknown kind, or whose payload does not
/// parse, returning all valid records decoded before it with `clean_end = false`.
pub fn log_decode(buf: &[u8]) -> (Vec<Rec>, bool) {
    if buf.len() < LOG_MAGIC.len() || &buf[..LOG_MAGIC.len()] != LOG_MAGIC {
        return (Vec::new(), false);
    }
    let mut recs = Vec::new();
    let mut pos = LOG_MAGIC.len();

    while pos < buf.len() {
        if buf.len() - pos < 5 {
            return (recs, false);
        }
        let kind = buf[pos];
        let plen = read_u32(&buf[pos + 1..pos + 5]) as usize;
        pos += 5;
        if plen > buf.len() - pos {
            return (recs, false);
        }
        let payload = &buf[pos..pos + plen];
        pos += plen;

        let rec = match kind {
            KIND_ANCHOR => {
                if payload.len() != 20 {
                    return (recs, false);
                }
                Rec::Anchor {
                    t: read_u32(&payload[0..4]),
                    boot_ms: read_u64(&payload[4..12]),
                    real_ms: read_i64(&payload[12..20]),
                }
            }
            KIND_VIEW => {
                if payload.len() != 8 {
                    return (recs, false);
                }
                Rec::View {
                    t: read_u32(&payload[0..4]),
                    page: read_u32(&payload[4..8]),
                }
            }
            KIND_ADD => {
                if payload.len() < 16 {
                    return (recs, false);
                }
                let t = read_u32(&payload[0..4]);
                let page = read_u32(&payload[4..8]);
                let key = read_u64(&payload[8..16]);
                let mut parsed: Option<Box<Page>> = None;
                if page_deserialize_quiet(&payload[16..], &mut parsed) != 0 {
                    return (recs, false);
                }
                let Some(mut p) = parsed else {
                    return (recs, false);
                };
                if p.readonly || p.strokes.len() != 1 {
                    return (recs, false);
                }
                let stroke = p.strokes.pop().unwrap();
                Rec::Add { t, page, key, stroke }
            }
            KIND_REMOVE => {
                if payload.len() != 16 {
                    return (recs, false);
                }
                Rec::Remove {
                    t: read_u32(&payload[0..4]),
                    page: read_u32(&payload[4..8]),
                    key: read_u64(&payload[8..16]),
                }
            }
            KIND_STOP => {
                if payload.len() != 4 {
                    return (recs, false);
                }
                Rec::Stop { t: read_u32(&payload[0..4]) }
            }
            _ => return (recs, false),
        };
        recs.push(rec);
    }

    (recs, true)
}

/// Computes the multiset diff between the previous stroke key list `prev` and `page.strokes`.
///
/// Returns `(added_indices, removed_keys, new_keys)`:
/// - `added_indices`: indices into `page.strokes` for strokes not accounted for by `prev`.
/// - `removed_keys`: keys from `prev` no longer accounted for by `page.strokes`.
/// - `new_keys`: `stroke_key` for every stroke in `page.strokes`, in draw order.
///
/// Duplicate keys are tracked by multiplicity (two strokes with the same key count twice).
pub fn page_diff(prev: &[StrokeKey], page: &Page) -> (Vec<usize>, Vec<StrokeKey>, Vec<StrokeKey>) {
    let mut new_keys = Vec::with_capacity(page.strokes.len());
    for s in &page.strokes {
        new_keys.push(stroke_key(s));
    }

    // Fast path: strip any matching prefix (the common case when appending strokes on dense pages).
    let common = prev.iter().zip(new_keys.iter()).take_while(|(a, b)| a == b).count();
    if common == prev.len() {
        let added = (common..new_keys.len()).collect();
        return (added, Vec::new(), new_keys);
    }
    if common == new_keys.len() {
        let removed = prev[common..].to_vec();
        return (Vec::new(), removed, new_keys);
    }

    let prev_tail = &prev[common..];
    let new_tail = &new_keys[common..];

    let mut counts: HashMap<StrokeKey, usize> = HashMap::with_capacity(prev_tail.len());
    for &k in prev_tail {
        *counts.entry(k).or_insert(0) += 1;
    }

    let mut added = Vec::new();
    for (offset, &k) in new_tail.iter().enumerate() {
        match counts.get_mut(&k) {
            Some(c) if *c > 0 => *c -= 1,
            _ => added.push(common + offset),
        }
    }

    let mut removed = Vec::new();
    for &k in prev_tail {
        if let Some(c) = counts.get_mut(&k) {
            if *c > 0 {
                *c -= 1;
                removed.push(k);
            }
        }
    }

    (added, removed, new_keys)
}

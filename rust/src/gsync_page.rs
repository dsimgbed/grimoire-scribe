//! Raw QPG1 page codec and three-way stroke merge for Drive sync (docs/FORMAT.md, "Pages").
//!
//! Operates directly on the on-disk byte layout so unknown tool ids, ext bytes, paper values and
//! chunks survive round-trips and merges byte for byte. Any unreadable page, conflicting header
//! or critical chunk edit, unsafe draw-order edit around erase strokes, size change with concurrent
//! strokes, critical chunk present with concurrent strokes, or concurrent erase overlapping the
//! other side's added strokes yields `PageMerge::Conflict` so sync keeps a conflict copy rather
//! than risking lost ink.

use std::collections::HashMap;

use crate::brush::{
    brush_max_radius, ToolKind, ToolParams, PAGE_TOOLS, SPRAY_PATTERNS, TIP_FINELINER_INK,
    TIP_FINELINER_INK_WET, TIP_HIGHLIGHTER_SHADER, TIP_INK_PEN_WET, TIP_MARKER_SPRAY, TOOL_ERASER,
    TOOL_FINELINER, TOOL_HIGHLIGHTER, TOOL_INK_PEN, TOOL_MARKER, TOOL_SHADER, TOOL_SPRAY,
};
use crate::sha256::{sha256, Sha256};

const MAGIC: &[u8; 4] = b"QPG1";
const HEADER_V1_BASE: usize = 16;
const STROKE_HEADER_BYTES: usize = 64;
const POINT_BYTES: usize = 18;
const PARAM_SIZE_MAX_OFFSET: usize = 8 + 4; // params[1] = size_max_mm
const MAX_PAGE_DIM: u32 = 20_000;
const TOOL_ERASE: u8 = 3;
const DPI: f32 = 300.0;
const MM_PER_INCH: f32 = 25.4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPage {
    pub version: u16,
    pub paper16: u16,
    pub w: u32,
    pub h: u32,
    pub paper32: Option<u32>,
    pub strokes: Vec<RawStroke>,
    pub chunks: Vec<RawChunk>,
    pub trailing_garbage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawStroke {
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawChunk {
    pub tag: [u8; 4],
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageBase {
    pub header: u64,
    pub critical: u64,
    pub safe: u64,
    pub strokes: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageMerge {
    Merged(Vec<u8>),
    Conflict,
}

impl RawStroke {
    pub fn tool(&self) -> u8 {
        self.bytes.first().copied().unwrap_or(0)
    }

    pub fn hash(&self) -> u64 {
        digest_u64(sha256(&self.bytes))
    }

    pub fn bbox(&self) -> Option<(f32, f32, f32, f32)> {
        if self.bytes.len() < STROKE_HEADER_BYTES {
            return None;
        }
        let npts = u32::from_le_bytes([
            self.bytes[60],
            self.bytes[61],
            self.bytes[62],
            self.bytes[63],
        ]) as usize;
        if npts == 0 {
            return None;
        }
        let mut pts = self.bytes[STROKE_HEADER_BYTES..]
            .chunks_exact(POINT_BYTES)
            .take(npts);
        let first = pts.next()?;
        let x0 = read_coord(&first[0..4]);
        let y0 = read_coord(&first[4..8]);
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (x0, y0, x0, y0);
        for pt in pts {
            let x = read_coord(&pt[0..4]);
            let y = read_coord(&pt[4..8]);
            if x < min_x {
                min_x = x;
            }
            if x > max_x {
                max_x = x;
            }
            if y < min_y {
                min_y = y;
            }
            if y > max_y {
                max_y = y;
            }
        }
        Some((min_x, min_y, max_x, max_y))
    }

    pub fn reach_px(&self) -> f32 {
        let raw = if self.bytes.len() >= PARAM_SIZE_MAX_OFFSET + 4 {
            read_f32_finite(&self.bytes[PARAM_SIZE_MAX_OFFSET..PARAM_SIZE_MAX_OFFSET + 4])
        } else {
            0.0
        };
        let size_max_mm = raw.clamp(0.10, 12.0);
        let base_reach = size_max_mm * (DPI / MM_PER_INCH) + 8.0;
        let Some((tool, tip, params)) = self.render_brush_info() else {
            return base_reach;
        };
        let real_reach = brush_max_radius(tool, tip, &params, DPI) + 8.0;
        base_reach.max(real_reach)
    }

    fn render_brush_info(&self) -> Option<(ToolKind, u8, ToolParams)> {
        if self.bytes.len() < STROKE_HEADER_BYTES {
            return None;
        }
        let raw_tool = self.bytes[0];
        let raw_tip = self.bytes[3] & 0x0F;
        let (tool, tip) = if raw_tool == TOOL_ERASE {
            let seed = u32::from_le_bytes([
                self.bytes[4],
                self.bytes[5],
                self.bytes[6],
                self.bytes[7],
            ]);
            let tex = (seed >> 24) as i32;
            let t = if tex >= 1 && tex <= PAGE_TOOLS as i32 && tex - 1 != TOOL_ERASER.0 {
                ToolKind(tex - 1)
            } else {
                TOOL_ERASER
            };
            (t, raw_tip)
        } else {
            let t = ToolKind(raw_tool as i32);
            if t == TOOL_FINELINER && raw_tip == TIP_FINELINER_INK {
                (TOOL_INK_PEN, 0)
            } else if t == TOOL_FINELINER && raw_tip == TIP_FINELINER_INK_WET {
                (TOOL_INK_PEN, TIP_INK_PEN_WET)
            } else if t == TOOL_MARKER
                && (TIP_MARKER_SPRAY..TIP_MARKER_SPRAY + SPRAY_PATTERNS).contains(&raw_tip)
            {
                (TOOL_SPRAY, raw_tip - TIP_MARKER_SPRAY)
            } else if t == TOOL_HIGHLIGHTER && raw_tip == TIP_HIGHLIGHTER_SHADER {
                (TOOL_SHADER, 0)
            } else {
                (t, raw_tip)
            }
        };
        Some((tool, tip, read_tool_params(&self.bytes)))
    }
}

impl RawChunk {
    pub fn critical(&self) -> bool {
        self.tag[0].is_ascii_uppercase()
    }
}

pub fn raw_parse(buf: &[u8]) -> Option<RawPage> {
    if buf.len() < HEADER_V1_BASE || &buf[0..4] != MAGIC {
        return None;
    }
    let version = u16::from_le_bytes([buf[4], buf[5]]);
    if version != 1 && version != 2 {
        return None;
    }
    let paper16 = u16::from_le_bytes([buf[6], buf[7]]);
    let w = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
    let h = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
    if w == 0 || h == 0 || w > MAX_PAGE_DIM || h > MAX_PAGE_DIM {
        return None;
    }

    let mut pos = HEADER_V1_BASE;
    let paper32 = if version == 2 {
        if buf.len() - pos < 4 {
            return None;
        }
        let v = u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
        pos += 4;
        Some(v)
    } else {
        None
    };

    if buf.len() - pos < 4 {
        return None;
    }
    let nstrokes = u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
    pos += 4;

    if nstrokes > (buf.len() - pos) / STROKE_HEADER_BYTES {
        return None;
    }

    let mut strokes = Vec::with_capacity(nstrokes);
    for _ in 0..nstrokes {
        if buf.len() - pos < STROKE_HEADER_BYTES {
            return None;
        }
        let npts = u32::from_le_bytes([
            buf[pos + 60],
            buf[pos + 61],
            buf[pos + 62],
            buf[pos + 63],
        ]) as usize;
        if npts > (buf.len() - pos - STROKE_HEADER_BYTES) / POINT_BYTES {
            return None;
        }
        let stroke_len = STROKE_HEADER_BYTES + npts * POINT_BYTES;
        strokes.push(RawStroke {
            bytes: buf[pos..pos + stroke_len].to_vec(),
        });
        pos += stroke_len;
    }

    let mut chunks = Vec::new();
    let mut trailing_garbage = false;
    while pos < buf.len() {
        if buf.len() - pos < 8 {
            trailing_garbage = true;
            break;
        }
        let tag = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
        if !valid_chunk_tag(&tag) {
            trailing_garbage = true;
            break;
        }
        let clen =
            u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]]) as usize;
        if clen > buf.len() - pos - 8 {
            trailing_garbage = true;
            break;
        }
        chunks.push(RawChunk {
            tag,
            data: buf[pos + 8..pos + 8 + clen].to_vec(),
        });
        pos += 8 + clen;
    }

    Some(RawPage {
        version,
        paper16,
        w,
        h,
        paper32,
        strokes,
        chunks,
        trailing_garbage,
    })
}

pub fn raw_serialize(p: &RawPage) -> Vec<u8> {
    let header_len = if p.version == 2 { 24 } else { 20 };
    let strokes_len: usize = p.strokes.iter().map(|s| s.bytes.len()).sum();
    let chunks_len: usize = p.chunks.iter().map(|c| 8 + c.data.len()).sum();
    let mut out = Vec::with_capacity(header_len + strokes_len + chunks_len);

    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&p.version.to_le_bytes());
    out.extend_from_slice(&p.paper16.to_le_bytes());
    out.extend_from_slice(&p.w.to_le_bytes());
    out.extend_from_slice(&p.h.to_le_bytes());
    if p.version == 2 {
        out.extend_from_slice(&p.paper32.unwrap_or(p.paper16 as u32).to_le_bytes());
    }
    out.extend_from_slice(&(p.strokes.len() as u32).to_le_bytes());
    for s in &p.strokes {
        out.extend_from_slice(&s.bytes);
    }
    for c in &p.chunks {
        out.extend_from_slice(&c.tag);
        out.extend_from_slice(&(c.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&c.data);
    }
    out
}

pub fn page_base(buf: &[u8]) -> Option<PageBase> {
    let page = raw_parse(buf)?;
    if page.trailing_garbage {
        return None;
    }
    Some(PageBase {
        header: header_hash(&page),
        critical: chunks_hash(&page, true),
        safe: chunks_hash(&page, false),
        strokes: page.strokes.iter().map(RawStroke::hash).collect(),
    })
}

pub fn merge_page(base: &PageBase, local: &[u8], remote: &[u8]) -> PageMerge {
    let (Some(lp), Some(rp)) = (raw_parse(local), raw_parse(remote)) else {
        return PageMerge::Conflict;
    };
    if lp.trailing_garbage || rp.trailing_garbage {
        return PageMerge::Conflict;
    }
    if local == remote {
        return PageMerge::Merged(remote.to_vec());
    }

    let l_hdr = header_hash(&lp);
    let r_hdr = header_hash(&rp);
    let header_from_local = if l_hdr == r_hdr || l_hdr == base.header {
        false
    } else if r_hdr == base.header {
        true
    } else {
        return PageMerge::Conflict;
    };

    let l_crit = chunks_hash(&lp, true);
    let r_crit = chunks_hash(&rp, true);
    let critical_from_local = if l_crit == r_crit || l_crit == base.critical {
        false
    } else if r_crit == base.critical {
        true
    } else {
        return PageMerge::Conflict;
    };

    let l_safe = chunks_hash(&lp, false);
    let r_safe = chunks_hash(&rp, false);

    let local_hashes: Vec<u64> = lp.strokes.iter().map(RawStroke::hash).collect();
    let remote_hashes: Vec<u64> = rp.strokes.iter().map(RawStroke::hash).collect();
    let local_strokes_unchanged = local_hashes == base.strokes;
    let remote_strokes_unchanged = remote_hashes == base.strokes;

    // If w or h differs from base on one side and the other side changed strokes -> Conflict.
    if (lp.w != rp.w || lp.h != rp.h)
        && ((header_from_local && !remote_strokes_unchanged)
            || (!header_from_local && !local_strokes_unchanged))
    {
        return PageMerge::Conflict;
    }

    // If either page carries any critical (uppercase) chunk and both sides changed strokes -> Conflict.
    let has_critical =
        lp.chunks.iter().any(RawChunk::critical) || rp.chunks.iter().any(RawChunk::critical);
    if has_critical && !local_strokes_unchanged && !remote_strokes_unchanged {
        return PageMerge::Conflict;
    }

    // If one side is completely unchanged relative to base, take the other side verbatim.
    if r_hdr == base.header
        && r_crit == base.critical
        && r_safe == base.safe
        && remote_strokes_unchanged
    {
        return PageMerge::Merged(local.to_vec());
    }
    if l_hdr == base.header
        && l_crit == base.critical
        && l_safe == base.safe
        && local_strokes_unchanged
    {
        return PageMerge::Merged(remote.to_vec());
    }

    let merged_strokes = if remote_strokes_unchanged {
        lp.strokes.clone()
    } else if local_strokes_unchanged {
        rp.strokes.clone()
    } else {
        let mut base_counts: HashMap<u64, usize> = HashMap::with_capacity(base.strokes.len());
        for &h in &base.strokes {
            *base_counts.entry(h).or_insert(0) += 1;
        }

        let mut local_counts: HashMap<u64, usize> = HashMap::with_capacity(local_hashes.len());
        for &h in &local_hashes {
            *local_counts.entry(h).or_insert(0) += 1;
        }

        // If any locally added stroke is not at local's tail (i.e. local is not "base strokes it
        // kept, in order, followed by its added strokes") and either side contains an erase stroke
        // -> Conflict.
        let kept_from_base: usize = base_counts
            .iter()
            .map(|(&h, &bc)| bc.min(local_counts.get(&h).copied().unwrap_or(0)))
            .sum();
        let local_preserves_base_prefix =
            is_subsequence(&local_hashes[..kept_from_base], &base.strokes);
        let either_has_erase = lp.strokes.iter().any(|s| s.tool() == TOOL_ERASE)
            || rp.strokes.iter().any(|s| s.tool() == TOOL_ERASE);
        if !local_preserves_base_prefix && either_has_erase {
            return PageMerge::Conflict;
        }

        let mut removed_local: HashMap<u64, usize> = HashMap::new();
        for (&h, &bc) in &base_counts {
            let lc = local_counts.get(&h).copied().unwrap_or(0);
            if bc > lc {
                removed_local.insert(h, bc - lc);
            }
        }

        let mut rem_base_local = base_counts.clone();
        let mut added_local: Vec<(&RawStroke, u64)> = Vec::new();
        for (s, &h) in lp.strokes.iter().zip(local_hashes.iter()) {
            if let Some(c) = rem_base_local.get_mut(&h) {
                if *c > 0 {
                    *c -= 1;
                    continue;
                }
            }
            added_local.push((s, h));
        }

        let mut rem_base_remote = base_counts;
        let mut added_remote: Vec<(&RawStroke, u64)> = Vec::new();
        for (s, &h) in rp.strokes.iter().zip(remote_hashes.iter()) {
            if let Some(c) = rem_base_remote.get_mut(&h) {
                if *c > 0 {
                    *c -= 1;
                    continue;
                }
            }
            added_remote.push((s, h));
        }

        // Strokes added identically on both sides are kept once, at their remote position.
        let mut added_remote_counts: HashMap<u64, usize> =
            HashMap::with_capacity(added_remote.len());
        for &(_, h) in &added_remote {
            *added_remote_counts.entry(h).or_insert(0) += 1;
        }
        let mut added_local_counts: HashMap<u64, usize> = HashMap::with_capacity(added_local.len());
        for &(_, h) in &added_local {
            *added_local_counts.entry(h).or_insert(0) += 1;
        }

        let mut only_added_local: Vec<&RawStroke> = Vec::with_capacity(added_local.len());
        for &(s, h) in &added_local {
            if let Some(c) = added_remote_counts.get_mut(&h) {
                if *c > 0 {
                    *c -= 1;
                    continue;
                }
            }
            only_added_local.push(s);
        }

        let mut only_added_remote: Vec<&RawStroke> = Vec::with_capacity(added_remote.len());
        for &(s, h) in &added_remote {
            if let Some(c) = added_local_counts.get_mut(&h) {
                if *c > 0 {
                    *c -= 1;
                    continue;
                }
            }
            only_added_remote.push(s);
        }

        if erase_conflicts(&only_added_local, &only_added_remote)
            || erase_conflicts(&only_added_remote, &only_added_local)
        {
            return PageMerge::Conflict;
        }

        let mut out = Vec::with_capacity(rp.strokes.len() + only_added_local.len());
        for (s, &h) in rp.strokes.iter().zip(remote_hashes.iter()) {
            if let Some(c) = removed_local.get_mut(&h) {
                if *c > 0 {
                    *c -= 1;
                    continue;
                }
            }
            out.push(s.clone());
        }
        for s in only_added_local {
            out.push(s.clone());
        }
        out
    };

    // Choose critical source first, then append safe chunks once (three-way on `base.safe`).
    let mut merged_chunks = Vec::new();
    let crit_src = if critical_from_local {
        &lp.chunks
    } else {
        &rp.chunks
    };
    for c in crit_src {
        if c.critical() {
            merged_chunks.push(c.clone());
        }
    }
    let safe_only_local = r_safe == base.safe && l_safe != base.safe && l_safe != r_safe;
    let safe_both_changed = l_safe != r_safe && l_safe != base.safe && r_safe != base.safe;
    let safe_src = if safe_only_local {
        &lp.chunks
    } else {
        &rp.chunks
    };
    for c in safe_src {
        if !c.critical() {
            merged_chunks.push(c.clone());
        }
    }
    if safe_both_changed {
        for c in &lp.chunks {
            if !c.critical() && !rp.chunks.contains(c) {
                merged_chunks.push(c.clone());
            }
        }
    }

    let hdr = if header_from_local { &lp } else { &rp };
    let merged = RawPage {
        version: hdr.version,
        paper16: hdr.paper16,
        w: hdr.w,
        h: hdr.h,
        paper32: hdr.paper32,
        strokes: merged_strokes,
        chunks: merged_chunks,
        trailing_garbage: false,
    };
    PageMerge::Merged(raw_serialize(&merged))
}

fn is_subsequence(needle: &[u64], haystack: &[u64]) -> bool {
    let mut i = 0;
    for &h in haystack {
        if i == needle.len() {
            return true;
        }
        if h == needle[i] {
            i += 1;
        }
    }
    i == needle.len()
}

fn digest_u64(d: [u8; 32]) -> u64 {
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

fn read_f32_finite(b: &[u8]) -> f32 {
    let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    if v.is_finite() { v } else { 0.0 }
}

fn read_tool_params(b: &[u8]) -> ToolParams {
    let f = |i: usize| read_f32_finite(&b[8 + i * 4..12 + i * 4]);
    ToolParams {
        size_min_mm: f(0),
        size_max_mm: f(1),
        opacity_min: f(2),
        opacity_max: f(3),
        pressure_floor: f(4),
        pressure_ceiling: f(5),
        pressure_gamma: f(6),
        tilt_min_deg: f(7),
        tilt_max_deg: f(8),
        tilt_size: f(9),
        tilt_opacity: f(10),
        grain: f(11),
        smoothing: f(12),
    }
}

fn read_coord(b: &[u8]) -> f32 {
    read_f32_finite(b).clamp(-10_000.0, 30_000.0)
}

fn valid_chunk_tag(tag: &[u8; 4]) -> bool {
    tag[0].is_ascii_alphabetic()
        && tag[1].is_ascii_alphanumeric()
        && tag[2].is_ascii_alphanumeric()
        && tag[3].is_ascii_alphanumeric()
}

fn header_hash(p: &RawPage) -> u64 {
    let mut h = Sha256::new();
    h.update(MAGIC);
    h.update(&p.version.to_le_bytes());
    h.update(&p.paper16.to_le_bytes());
    h.update(&p.w.to_le_bytes());
    h.update(&p.h.to_le_bytes());
    if p.version == 2 {
        h.update(&p.paper32.unwrap_or(p.paper16 as u32).to_le_bytes());
    }
    digest_u64(h.finish())
}

fn chunks_hash(p: &RawPage, critical: bool) -> u64 {
    let mut h = Sha256::new();
    for c in &p.chunks {
        if c.critical() == critical {
            h.update(&c.tag);
            h.update(&(c.data.len() as u32).to_le_bytes());
            h.update(&c.data);
        }
    }
    digest_u64(h.finish())
}

fn padded_bbox(s: &RawStroke) -> Option<(f32, f32, f32, f32)> {
    let (x0, y0, x1, y1) = s.bbox()?;
    let r = s.reach_px();
    Some((x0 - r, y0 - r, x1 + r, y1 + r))
}

fn boxes_overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

fn erase_conflicts(erases_side: &[&RawStroke], other_side: &[&RawStroke]) -> bool {
    let erase_boxes: Vec<(f32, f32, f32, f32)> = erases_side
        .iter()
        .filter(|s| s.tool() == TOOL_ERASE)
        .filter_map(|s| padded_bbox(s))
        .collect();
    if erase_boxes.is_empty() {
        return false;
    }
    for s in other_side {
        let Some(ob) = padded_bbox(s) else {
            continue;
        };
        if erase_boxes.iter().any(|&eb| boxes_overlap(eb, ob)) {
            return true;
        }
    }
    false
}

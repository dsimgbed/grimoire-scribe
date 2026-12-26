//! Raw QPG1 page codec and three-way stroke merge for Drive sync (docs/FORMAT.md, "Pages").
//!
//! Operates directly on the on-disk byte layout so unknown tool ids, ext bytes, paper values and
//! chunks survive round-trips and merges byte for byte. Any unreadable page, conflicting header
//! or critical chunk edit, or concurrent erase overlapping the other side's added strokes yields
//! `PageMerge::Conflict` so sync keeps a conflict copy rather than risking lost ink.

use std::collections::HashMap;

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
        size_max_mm * (DPI / MM_PER_INCH) + 8.0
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
        critical: critical_hash(&page),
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

    let l_crit = critical_hash(&lp);
    let r_crit = critical_hash(&rp);
    let critical_from_local = if l_crit == r_crit || l_crit == base.critical {
        false
    } else if r_crit == base.critical {
        true
    } else {
        return PageMerge::Conflict;
    };

    let mut base_counts: HashMap<u64, usize> = HashMap::with_capacity(base.strokes.len());
    for &h in &base.strokes {
        *base_counts.entry(h).or_insert(0) += 1;
    }

    let local_hashes: Vec<u64> = lp.strokes.iter().map(RawStroke::hash).collect();
    let mut local_counts: HashMap<u64, usize> = HashMap::with_capacity(local_hashes.len());
    for &h in &local_hashes {
        *local_counts.entry(h).or_insert(0) += 1;
    }

    let mut removed_local: HashMap<u64, usize> = HashMap::new();
    for (&h, &bc) in &base_counts {
        let lc = local_counts.get(&h).copied().unwrap_or(0);
        if bc > lc {
            removed_local.insert(h, bc - lc);
        }
    }

    let mut rem_base_local = base_counts.clone();
    let mut added_local: Vec<&RawStroke> = Vec::new();
    for (s, &h) in lp.strokes.iter().zip(local_hashes.iter()) {
        if let Some(c) = rem_base_local.get_mut(&h) {
            if *c > 0 {
                *c -= 1;
                continue;
            }
        }
        added_local.push(s);
    }

    let remote_hashes: Vec<u64> = rp.strokes.iter().map(RawStroke::hash).collect();
    let mut rem_base_remote = base_counts;
    let mut added_remote: Vec<&RawStroke> = Vec::new();
    for (s, &h) in rp.strokes.iter().zip(remote_hashes.iter()) {
        if let Some(c) = rem_base_remote.get_mut(&h) {
            if *c > 0 {
                *c -= 1;
                continue;
            }
        }
        added_remote.push(s);
    }

    if erase_conflicts(&added_local, &added_remote) || erase_conflicts(&added_remote, &added_local)
    {
        return PageMerge::Conflict;
    }

    let mut merged_strokes = Vec::with_capacity(rp.strokes.len() + added_local.len());
    for (s, &h) in rp.strokes.iter().zip(remote_hashes.iter()) {
        if let Some(c) = removed_local.get_mut(&h) {
            if *c > 0 {
                *c -= 1;
                continue;
            }
        }
        merged_strokes.push(s.clone());
    }
    for s in added_local {
        merged_strokes.push(s.clone());
    }

    let mut merged_chunks = Vec::new();
    if !critical_from_local {
        merged_chunks.extend(rp.chunks.iter().cloned());
        for c in &lp.chunks {
            if !c.critical() && !rp.chunks.contains(c) {
                merged_chunks.push(c.clone());
            }
        }
    } else {
        for c in &lp.chunks {
            if c.critical() {
                merged_chunks.push(c.clone());
            }
        }
        for c in &rp.chunks {
            if !c.critical() {
                merged_chunks.push(c.clone());
            }
        }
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

fn digest_u64(d: [u8; 32]) -> u64 {
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

fn read_f32_finite(b: &[u8]) -> f32 {
    let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    if v.is_finite() { v } else { 0.0 }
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

fn critical_hash(p: &RawPage) -> u64 {
    let mut h = Sha256::new();
    for c in &p.chunks {
        if c.critical() {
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

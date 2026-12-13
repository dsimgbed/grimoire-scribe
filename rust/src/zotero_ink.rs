//! Two-way Zotero ink sync (Phase 4): the coordinate maps between a Scribe page and a PDF page's user
//! space, the Grimoire-owned ink "buckets" that become Zotero `ink` annotations, the `zk-sync ink-pull`
//! / `ink-upsert` JSON (docs/unified-ink-sync-contract.md 3.3, 3.4), the `zotero_ink_sync.json` sidecar,
//! the pure reconciliation (plan + apply), and the non-destructive overlays (remote ink, highlights,
//! underlines) that are painted as part of an image paper, never stored in `Page.strokes`.

use crate::json_min::{JsonTok, JsonType};
use crate::zotero_sync::{ZkPdfPageGeometry, ZoteroNotebookSource};
use crate::lasso::{page_erasers, stroke_visible_runs, Erasers};
use crate::page::{page_floors, stroke_append, stroke_new, FloorTable};
use crate::prelude::{
    is_floor_marker, paper_is_document, paper_is_image, rect_intersect, rect_is_empty, stroke_is_erase, Canvas, Page,
    PaperKind, Rect, Stroke, ToolParams, TOOL_HIGHLIGHTER, TOOL_SHADER, TOOL_SPRAY,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

// ---------------------------------------------------------------------------------------------
// Coordinates
// ---------------------------------------------------------------------------------------------

pub const RDP_EPS_PT: f64 = 0.4;
pub const ZOTERO_HIGHLIGHTER_COLOR: &str = "#ffd400";
const BLACK: &str = "#000000";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageFit {
    pub scale: f64,
    pub ox: f64,
    pub oy: f64,
}

/// How the PDF page lands on a `page_w` x `page_h` Scribe page (the same fit the page renderer uses).
pub fn page_fit_for(geom: &ZkPdfPageGeometry, page_w: i32, page_h: i32) -> PageFit {
    let f = crate::pdfwork::fit_page(geom.width_pt, geom.height_pt, page_w, page_h);
    PageFit { scale: f.scale, ox: f.ox as f64, oy: f.oy as f64 }
}

/// Page px -> PDF user space.
pub fn grimoire_to_user(geom: &ZkPdfPageGeometry, fit: &PageFit, px: f64, py: f64) -> Option<(f64, f64)> {
    if !(fit.scale.is_finite() && fit.scale > 0.0) {
        return None;
    }
    let qx = (px - fit.ox) / fit.scale;
    let qy = (py - fit.oy) / fit.scale;
    geom.display_to_user(qx, qy)
}

/// PDF user space -> page px.
pub fn user_to_grimoire(geom: &ZkPdfPageGeometry, fit: &PageFit, ux: f64, uy: f64) -> (f64, f64) {
    let (qx, qy) = geom.user_to_display(ux, uy);
    (fit.ox + qx * fit.scale, fit.oy + qy * fit.scale)
}

/// Round to 2 decimals; None for NaN/Inf; never -0.0.
pub fn round2(v: f64) -> Option<f64> {
    if !v.is_finite() {
        return None;
    }
    let r = (v * 100.0).round() / 100.0;
    if !r.is_finite() {
        return None;
    }
    Some(if r == 0.0 { 0.0 } else { r })
}

fn point_seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    if l2 <= 1e-18 {
        return ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt();
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0);
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

/// Ramer-Douglas-Peucker with an explicit stack; endpoints always kept.
pub fn rdp_simplify(pts: &[(f64, f64)], eps: f64) -> Vec<(f64, f64)> {
    let n = pts.len();
    if n <= 2 {
        return pts.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((lo, hi)) = stack.pop() {
        if hi <= lo + 1 {
            continue;
        }
        let (mut best, mut at) = (-1.0f64, lo);
        for i in lo + 1..hi {
            let d = point_seg_dist(pts[i], pts[lo], pts[hi]);
            if d > best {
                best = d;
                at = i;
            }
        }
        if best > eps {
            keep[at] = true;
            stack.push((lo, at));
            stack.push((at, hi));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Mean pen width in page px.
pub fn stroke_width_px(params: &ToolParams, dpi: f32) -> f64 {
    ((params.size_min_mm as f64 + params.size_max_mm as f64) / 2.0) * dpi as f64 / 25.4
}

pub fn width_px_to_pt(px: f64, fit: &PageFit) -> f64 {
    let w = if fit.scale > 0.0 && px.is_finite() { px / fit.scale } else { 0.5 };
    round2(w.clamp(0.5, 200.0)).unwrap_or(0.5)
}

/// Whether s becomes Zotero ink. Not: erasing, floor markers, and (2.4) what a line in Zotero cannot show:
/// pixel art's cell strokes (a piece would arrive as thousands of short lines) and the Spray (a scatter of dots
/// along its path, which a line several millimetres wide would black out). They stay on the Kindle only.
pub fn stroke_exportable(s: &Stroke) -> bool {
    !stroke_is_erase(s) && !is_floor_marker(s) && !s.pts.is_empty() && !crate::lasso::stroke_cells(s) && s.tool != TOOL_SPRAY
}

/// The Shader's light gray wash (2.4, the Highlighter's shading tip) as Zotero ink, so its wide line does not
/// arrive black.
pub const ZOTERO_SHADER_COLOR: &str = "#aaaaaa";

/// The highlighter's Zotero yellow, the Shader's gray, else black. (ext[0] is documented as "colour" but this
/// version writes 0 and gives it no meaning, docs/FORMAT.md, so it is not read.)
pub fn stroke_color_hex(s: &Stroke) -> String {
    if s.tool == TOOL_HIGHLIGHTER {
        ZOTERO_HIGHLIGHTER_COLOR
    } else if s.tool == TOOL_SHADER {
        ZOTERO_SHADER_COLOR
    } else {
        BLACK
    }
    .to_string()
}

/// Bounding box (x0,y0,x1,y1) of the four transformed corners of a user-space rect.
pub fn rect_user_to_grimoire(geom: &ZkPdfPageGeometry, fit: &PageFit, r: [f64; 4]) -> [f64; 4] {
    let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])];
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (ux, uy) in corners {
        let (x, y) = user_to_grimoire(geom, fit, ux, uy);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    [x0, y0, x1, y1]
}

/// Page-px points -> flat user-space path `[x0,y0,x1,y1,...]` (round2, simplified), or None.
fn pts_user_path(src: &[(f64, f64)], geom: &ZkPdfPageGeometry, fit: &PageFit) -> Option<Vec<f64>> {
    let mut pts = Vec::with_capacity(src.len());
    for &(px, py) in src {
        let Some((ux, uy)) = grimoire_to_user(geom, fit, px, py) else { continue };
        let (Some(x), Some(y)) = (round2(ux), round2(uy)) else { continue };
        pts.push((x, y));
    }
    if pts.is_empty() {
        return None;
    }
    let mut pts = rdp_simplify(&pts, RDP_EPS_PT);
    if pts.len() == 1 {
        pts.push(pts[0]);
    }
    let mut flat = Vec::with_capacity(pts.len() * 2);
    for (x, y) in pts {
        flat.push(x);
        flat.push(y);
    }
    Some(flat)
}

/// What shows of stroke `i` as runs of page-px points: the whole stroke when no erase stroke reaches it,
/// none when nothing shows, else each visible run (lasso::stroke_visible_runs).
fn visible_runs_xy(
    page: &Page,
    floors: Option<&FloorTable>,
    erasers: &Erasers,
    s: &Stroke,
    i: usize,
    dpi: f32,
) -> Vec<Vec<(f64, f64)>> {
    match stroke_visible_runs(page, floors, s, i, dpi, erasers) {
        None => vec![s.pts.iter().map(|p| (p.x as f64, p.y as f64)).collect()],
        Some(runs) => runs
            .into_iter()
            .filter(|r| !r.is_empty())
            .map(|r| r.into_iter().map(|(x, y, _)| (x as f64, y as f64)).collect())
            .collect(),
    }
}

// ---------------------------------------------------------------------------------------------
// Local buckets
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct LocalBucket {
    pub page_id: u32,
    pub page_index: u32,
    pub bucket: String,
    pub width: f64,
    pub color: String,
    /// None = page unchanged since the last sync (stamp cache), paths not loaded
    pub paths: Option<Vec<Vec<f64>>>,
    pub hash: String,
    /// stroke keys (`stroke_key`) of the strokes this cluster exports, page order; empty = unknown (old stamp)
    pub members: Vec<String>,
    /// hash of the page's whole `<color>|<width>` pen as the pre-cluster export built it (one bucket, page stroke
    /// order): lets a legacy binding be recognised as unchanged. None = not computed (stamp cache).
    pub legacy_hash: Option<String>,
}

fn fnv1a(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn fmt2(v: f64) -> String {
    match round2(v) {
        Some(r) => format!("{r:.2}"),
        None => "nan".to_string(),
    }
}

/// FNV-1a 64 over a canonical text form of the round2 values: 16 lowercase hex digits.
pub fn canonical_hash(page_index: u32, width: f64, color: &str, paths: &[Vec<f64>]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a(&mut h, format!("{page_index}|{}|{color}", fmt2(width)).as_bytes());
    for p in paths {
        fnv1a(&mut h, b"|");
        for (i, v) in p.iter().enumerate() {
            if i > 0 {
                fnv1a(&mut h, b",");
            }
            fnv1a(&mut h, fmt2(*v).as_bytes());
        }
    }
    format!("{h:016x}")
}

fn is_highlighter(s: &Stroke) -> bool {
    s.tool == TOOL_HIGHLIGHTER
}

/// (quantized width in pt, color, "<color>|<width>") of an ink stroke.
fn stroke_bucket(s: &Stroke, fit: &PageFit, dpi: f32) -> (f64, String, String) {
    let wpt = width_px_to_pt(stroke_width_px(&s.params, dpi), fit);
    let q = round2((wpt / 0.25).round() * 0.25).unwrap_or(0.5).max(0.25);
    let color = stroke_color_hex(s);
    let bucket = format!("{color}|{q:.2}");
    (q, color, bucket)
}

/// Gap between two strokes of one cluster, in mm: strokes whose bboxes, each inflated by this, overlap are one
/// annotation.
pub const CLUSTER_GAP_MM: f64 = 3.0;

/// Identity of a stroke while the stroke itself is unchanged: 16 hex digits of FNV-1a over tool, seed and every
/// point's x/y bits. A precise-erase over it adds erase strokes elsewhere and leaves its key alone.
pub fn stroke_key(s: &Stroke) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a(&mut h, &s.tool.0.to_le_bytes());
    fnv1a(&mut h, &s.seed.to_le_bytes());
    for p in &s.pts {
        fnv1a(&mut h, &p.x.to_bits().to_le_bytes());
        fnv1a(&mut h, &p.y.to_bits().to_le_bytes());
    }
    format!("{h:016x}")
}

/// Is `b` a cluster bucket name (`<color>|<width>|c<id>`)?
pub fn is_cluster_bucket(b: &str) -> bool {
    bucket_split(b).1.is_some()
}

/// ("<color>|<width>", Some(id)) for a cluster bucket name, (b, None) for anything else.
fn bucket_split(b: &str) -> (&str, Option<u32>) {
    if let Some(i) = b.rfind("|c") {
        let rest = &b[i + 2..];
        if !rest.is_empty() && rest.len() <= 9 && rest.bytes().all(|c| c.is_ascii_digit()) {
            if let Ok(n) = rest.parse::<u32>() {
                return (&b[..i], Some(n));
            }
        }
    }
    (b, None)
}

/// A page's stamp can stand in for reading it only when it carries cluster names and their members.
pub fn stamp_has_clusters(st: &PageStamp) -> bool {
    st.members.len() == st.buckets.len() && st.buckets.iter().all(|b| is_cluster_bucket(&b.0))
}

/// Union-find clusters of `boxes` (x0,y0,x1,y1 in page px): two join when their boxes, each inflated by `gap`,
/// overlap. Clusters are ordered by their first index, members ascending.
fn cluster_boxes(boxes: &[(f64, f64, f64, f64)], gap: f64) -> Vec<Vec<usize>> {
    let n = boxes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..n {
        for j in (i + 1)..n {
            let (a, b) = (boxes[i], boxes[j]);
            if a.0 - gap < b.2 + gap && b.0 - gap < a.2 + gap && a.1 - gap < b.3 + gap && b.1 - gap < a.3 + gap {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                if ri != rj {
                    let (lo, hi) = (ri.min(rj), ri.max(rj));
                    parent[hi] = lo;
                }
            }
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut slot: HashMap<usize, usize> = HashMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        let at = *slot.entry(r).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[at].push(i);
    }
    out
}

fn stroke_pts_bbox(s: &Stroke) -> (f64, f64, f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in &s.pts {
        let (x, y) = (p.x as f64, p.y as f64);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    (x0, y0, x1, y1)
}

/// Does user-space point `p` lie within `tol` of some segment of `paths` (flat `[x,y,...]`)?
fn near_paths(p: (f64, f64), paths: &[Vec<f64>], tol: f64) -> bool {
    for path in paths {
        if path.len() == 2 {
            if point_seg_dist(p, (path[0], path[1]), (path[0], path[1])) <= tol {
                return true;
            }
            continue;
        }
        for w in path.chunks_exact(2).collect::<Vec<_>>().windows(2) {
            if point_seg_dist(p, (w[0][0], w[0][1]), (w[1][0], w[1][1])) <= tol {
                return true;
            }
        }
    }
    false
}

fn paths_len_pts(paths: &[Vec<f64>]) -> (f64, usize) {
    let (mut len, mut n) = (0.0, 0);
    for p in paths {
        n += p.len() / 2;
        for w in p.chunks_exact(2).collect::<Vec<_>>().windows(2) {
            len += ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
        }
    }
    (len, n)
}

/// Did Zotero only take ink away? Every remote point lies within `tol_pt` of some local segment and the remote
/// is strictly shorter (or has fewer points). Colour/width are not compared; an empty remote is not a removal.
pub fn remote_is_removal(local_paths: &[Vec<f64>], remote_paths: &[Vec<f64>], tol_pt: f64) -> bool {
    let (rl, rn) = paths_len_pts(remote_paths);
    if rn == 0 || local_paths.is_empty() {
        return false;
    }
    for path in remote_paths {
        for c in path.chunks_exact(2) {
            if !near_paths((c[0], c[1]), local_paths, tol_pt) {
                return false;
            }
        }
    }
    let (ll, ln) = paths_len_pts(local_paths);
    rl < ll - 1e-6 || rn < ln
}

/// Removes the strokes a confirmed remote edit erases from `page`; returns how many strokes were removed or changed.
/// `Bucket` removes exactly the strokes whose `stroke_key` is a member (a stroke drawn since is never one, and one
/// that joined the cluster blocks the erase); `Parts`
/// trims member strokes to what still lies on the remote paths.
pub fn page_erase_matching(page: &mut Page, page_id: u32, page_index: u32, geom: &ZkPdfPageGeometry, dpi: f32, what: &EraseWhat) -> usize {
    let fit = page_fit_for(geom, page.w, page.h);
    let doomed: Vec<usize> = match what {
        EraseWhat::Bucket { members, .. } => {
            let set: HashSet<&str> = members.iter().map(|m| m.as_str()).collect();
            // A stroke drawn next to the cluster since the sync read the page has joined it: that is a local
            // change the deletion knows nothing about, so nothing is erased (the cluster is uploaded again).
            let joined = page_local_buckets(page, page_id, page_index, geom, dpi)
                .iter()
                .any(|c| c.members.iter().any(|m| set.contains(m.as_str())) && c.members.iter().any(|m| !set.contains(m.as_str())));
            if joined {
                return 0;
            }
            page.strokes
                .iter()
                .enumerate()
                .filter(|(_, s)| stroke_exportable(s) && !is_highlighter(s) && set.contains(stroke_key(s).as_str()))
                .map(|(i, _)| i)
                .collect()
        }
        EraseWhat::Parts { members, remote_paths, tol_pt, .. } => {
            let set: HashSet<&str> = members.iter().map(|m| m.as_str()).collect();
            let mut changed = 0usize;
            for i in (0..page.strokes.len()).rev() {
                let s = &page.strokes[i];
                if !stroke_exportable(s) || is_highlighter(s) || !set.contains(stroke_key(s).as_str()) {
                    continue;
                }
                let keep: Vec<bool> = s
                    .pts
                    .iter()
                    .map(|p| match grimoire_to_user(geom, &fit, p.x as f64, p.y as f64) {
                        Some(u) => near_paths(u, remote_paths, *tol_pt),
                        None => true, // unmappable: never cut on a guess
                    })
                    .collect();
                if keep.iter().all(|k| *k) {
                    continue;
                }
                let mut runs: Vec<Vec<usize>> = Vec::new();
                let mut cur: Vec<usize> = Vec::new();
                for (k, kept) in keep.iter().enumerate() {
                    if *kept {
                        cur.push(k);
                    } else if !cur.is_empty() {
                        runs.push(std::mem::take(&mut cur));
                    }
                }
                if !cur.is_empty() {
                    runs.push(cur);
                }
                let mut pieces: Vec<Box<Stroke>> = Vec::new();
                for r in runs.iter().filter(|r| r.len() >= 2) {
                    let mut ns = stroke_new(s.tool, &s.params, s.seed);
                    ns.ext = s.ext;
                    for &k in r {
                        stroke_append(&mut ns, &s.pts[k], dpi);
                    }
                    pieces.push(ns);
                }
                page.strokes.splice(i..=i, pieces);
                changed += 1;
            }
            return changed;
        }
        EraseWhat::Highlight(hash) => (0..page.strokes.len())
            .filter(|&i| stroke_highlight_hash(page, i, page_index, geom, dpi).as_deref() == Some(hash.as_str()))
            .collect(),
    };
    for &i in doomed.iter().rev() {
        page.strokes.remove(i);
    }
    doomed.len()
}

/// Visible, exportable, non-highlighter ink as Zotero ink buckets, one per cluster of nearby strokes of one pen
/// (highlighter strokes are highlights: see page_local_highlights). Names are provisional (`...|c1`, `c2`, ... in
/// page order); `assign_cluster_names` makes them stable across syncs.
pub fn page_local_buckets(page: &Page, page_id: u32, page_index: u32, geom: &ZkPdfPageGeometry, dpi: f32) -> Vec<LocalBucket> {
    let fit = page_fit_for(geom, page.w, page.h);
    let floors = page_floors(page);
    let erasers = page_erasers(page);
    struct Item {
        bbox: (f64, f64, f64, f64),
        key: String,
        paths: Vec<Vec<f64>>,
    }
    let mut groups: BTreeMap<String, (f64, String, Vec<Item>)> = BTreeMap::new();
    for (i, s) in page.strokes.iter().enumerate() {
        if !stroke_exportable(s) || is_highlighter(s) {
            continue;
        }
        let (q, color, prefix) = stroke_bucket(s, &fit, dpi);
        let mut paths = Vec::new();
        for run in visible_runs_xy(page, floors.as_deref(), &erasers, s, i, dpi) {
            if let Some(path) = pts_user_path(&run, geom, &fit) {
                paths.push(path);
            }
        }
        if paths.is_empty() {
            continue;
        }
        groups
            .entry(prefix)
            .or_insert_with(|| (q, color, Vec::new()))
            .2
            .push(Item { bbox: stroke_pts_bbox(s), key: stroke_key(s), paths });
    }
    let gap = crate::util::mm_to_px(CLUSTER_GAP_MM as f32, dpi) as f64;
    let mut out = Vec::new();
    for (prefix, (width, color, items)) in groups {
        let boxes: Vec<_> = items.iter().map(|it| it.bbox).collect();
        let all_paths: Vec<Vec<f64>> = items.iter().flat_map(|it| it.paths.iter().cloned()).collect();
        let legacy = canonical_hash(page_index, width, &color, &all_paths);
        for (n, cl) in cluster_boxes(&boxes, gap).into_iter().enumerate() {
            let mut paths = Vec::new();
            let mut members = Vec::new();
            for &k in &cl {
                paths.extend(items[k].paths.iter().cloned());
                members.push(items[k].key.clone());
            }
            let hash = canonical_hash(page_index, width, &color, &paths);
            out.push(LocalBucket {
                page_id,
                page_index,
                bucket: format!("{prefix}|c{}", n + 1),
                width,
                color: color.clone(),
                paths: Some(paths),
                hash,
                members,
                legacy_hash: Some(legacy.clone()),
            });
        }
    }
    out
}

/// Gives the clusters of `page_id` (freshly read, provisional names) the names of the bindings they continue: per
/// cluster the binding of that page with the same `<color>|<width>` prefix sharing the most member keys (ties: larger
/// overlap ratio, then smaller bucket string), each binding once; the rest get the smallest unused id. Old-style
/// bindings (no `|c<id>`) never match.
pub fn assign_cluster_names(state: &InkSyncState, page_id: u32, mut clusters: Vec<LocalBucket>) -> Vec<LocalBucket> {
    let bindings: Vec<&InkBinding> = state.local.iter().filter(|b| b.page_id == page_id && is_cluster_bucket(&b.bucket)).collect();
    let mut cands: Vec<(usize, usize, usize, f64)> = Vec::new(); // (shared, ratio-ish) see sort
    for (ci, c) in clusters.iter().enumerate() {
        if c.page_id != page_id {
            continue;
        }
        let prefix = bucket_split(&c.bucket).0.to_string();
        let cset: HashSet<&str> = c.members.iter().map(|m| m.as_str()).collect();
        for (bi, b) in bindings.iter().enumerate() {
            if bucket_split(&b.bucket).0 != prefix {
                continue;
            }
            let shared = b.members.iter().filter(|m| cset.contains(m.as_str())).count();
            if shared == 0 {
                continue;
            }
            let union = cset.len() + b.members.len() - shared;
            cands.push((ci, bi, shared, shared as f64 / union.max(1) as f64));
        }
    }
    cands.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then(b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| bindings[a.1].bucket.cmp(&bindings[b.1].bucket))
            .then(a.0.cmp(&b.0))
    });
    let mut named: HashMap<usize, String> = HashMap::new();
    let mut used_binding: HashSet<usize> = HashSet::new();
    for (ci, bi, _, _) in cands {
        if named.contains_key(&ci) || used_binding.contains(&bi) {
            continue;
        }
        named.insert(ci, bindings[bi].bucket.clone());
        used_binding.insert(bi);
    }
    // ids already taken on this page: every binding / suppression of the page, every reused name
    let mut taken: HashSet<String> = state.local.iter().filter(|b| b.page_id == page_id).map(|b| b.bucket.clone()).collect();
    taken.extend(state.suppressed.iter().filter(|b| b.page_id == page_id).map(|b| b.bucket.clone()));
    taken.extend(named.values().cloned());
    for ci in 0..clusters.len() {
        if clusters[ci].page_id != page_id {
            continue;
        }
        let name = match named.remove(&ci) {
            Some(n) => n,
            None => {
                let prefix = bucket_split(&clusters[ci].bucket).0.to_string();
                let mut id = 1u32;
                while taken.contains(&format!("{prefix}|c{id}")) {
                    id += 1;
                }
                let n = format!("{prefix}|c{id}");
                taken.insert(n.clone());
                n
            }
        };
        clusters[ci].bucket = name;
    }
    clusters
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalHighlight {
    pub page_id: u32,
    pub page_index: u32,
    pub color: String,
    /// PDF user space; None = page unchanged since the last sync (stamp cache), rects not loaded
    pub rects: Option<Vec<[f64; 4]>>,
    pub hash: String,
}

/// FNV-1a 64 over ("hl", page_index, color, rects): 16 lowercase hex digits.
pub fn highlight_hash(page_index: u32, color: &str, rects: &[[f64; 4]]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a(&mut h, format!("hl|{page_index}|{color}").as_bytes());
    for r in rects {
        fnv1a(&mut h, b"|");
        let parts: Vec<String> = r.iter().map(|v| fmt2(*v)).collect();
        fnv1a(&mut h, parts.join(",").as_bytes());
    }
    format!("{h:016x}")
}

/// Highlight rects (PDF user space, round2) along the visible runs of a highlighter stroke: chunks of
/// consecutive points on one text line become one rect each (inflated by half the width vertically and a
/// quarter horizontally), neighbouring rects on the same line are merged.
fn highlight_rects(runs: &[Vec<(f64, f64)>], geom: &ZkPdfPageGeometry, fit: &PageFit, w_pt: f64) -> Vec<[f64; 4]> {
    if !(fit.scale.is_finite() && fit.scale > 0.0) {
        return Vec::new();
    }
    let max_h = (0.6 * w_pt).max(3.0);
    let mut disp: Vec<[f64; 4]> = Vec::new();
    for run in runs {
        // display space: top-down pt
        let pts: Vec<(f64, f64)> = run.iter().map(|&(x, y)| ((x - fit.ox) / fit.scale, (y - fit.oy) / fit.scale)).collect();
        let mut chunk: Option<[f64; 4]> = None;
        let mut prev: Option<(f64, f64)> = None;
        let flush = |c: [f64; 4], out: &mut Vec<[f64; 4]>| {
            let r = [c[0] - w_pt / 4.0, c[1] - w_pt / 2.0, c[2] + w_pt / 4.0, c[3] + w_pt / 2.0];
            // merge with the previous rect when they overlap on the same line
            if let Some(l) = out.last_mut() {
                let overlap = r[0] <= l[2] && l[0] <= r[2] && r[1] <= l[3] && l[1] <= r[3];
                let uh = r[3].max(l[3]) - r[1].min(l[1]);
                if overlap && uh <= max_h + w_pt {
                    *l = [l[0].min(r[0]), l[1].min(r[1]), l[2].max(r[2]), l[3].max(r[3])];
                    return;
                }
            }
            out.push(r);
        };
        for &(x, y) in &pts {
            match chunk {
                None => {
                    // a new chunk starts at the previous chunk's last point so neighbours touch
                    chunk = Some(match prev {
                        Some((px, py)) => [px.min(x), py.min(y), px.max(x), py.max(y)],
                        None => [x, y, x, y],
                    });
                }
                Some(c) => {
                    let n = [c[0].min(x), c[1].min(y), c[2].max(x), c[3].max(y)];
                    if n[3] - n[1] > max_h {
                        flush(c, &mut disp);
                        chunk = Some(match prev {
                            Some((px, py)) => [px.min(x), py.min(y), px.max(x), py.max(y)],
                            None => [x, y, x, y],
                        });
                    } else {
                        chunk = Some(n);
                    }
                }
            }
            prev = Some((x, y));
        }
        if let Some(c) = chunk {
            flush(c, &mut disp);
        }
    }
    let mut out = Vec::with_capacity(disp.len());
    for r in disp {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let mut ok = true;
        for (qx, qy) in [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])] {
            match geom.display_to_user(qx, qy) {
                Some((ux, uy)) => {
                    x0 = x0.min(ux);
                    y0 = y0.min(uy);
                    x1 = x1.max(ux);
                    y1 = y1.max(uy);
                }
                None => ok = false,
            }
        }
        if !ok {
            continue;
        }
        if let (Some(a), Some(b), Some(c), Some(d)) = (round2(x0), round2(y0), round2(x1), round2(y1)) {
            out.push([a, b, c, d]);
        }
    }
    out
}

fn stroke_highlight(
    page: &Page,
    floors: Option<&FloorTable>,
    erasers: &Erasers,
    i: usize,
    page_index: u32,
    geom: &ZkPdfPageGeometry,
    fit: &PageFit,
    dpi: f32,
) -> Option<(Vec<[f64; 4]>, String)> {
    let s = page.strokes.get(i)?;
    if !stroke_exportable(s) || !is_highlighter(s) {
        return None;
    }
    let runs = visible_runs_xy(page, floors, erasers, s, i, dpi);
    let w = width_px_to_pt(stroke_width_px(&s.params, dpi), fit);
    let rects = highlight_rects(&runs, geom, fit, w);
    if rects.is_empty() {
        return None;
    }
    let hash = highlight_hash(page_index, ZOTERO_HIGHLIGHTER_COLOR, &rects);
    Some((rects, hash))
}

/// Every visible highlighter stroke of the page as a highlight, in stroke order.
pub fn page_local_highlights(page: &Page, page_id: u32, page_index: u32, geom: &ZkPdfPageGeometry, dpi: f32) -> Vec<LocalHighlight> {
    let fit = page_fit_for(geom, page.w, page.h);
    let floors = page_floors(page);
    let erasers = page_erasers(page);
    (0..page.strokes.len())
        .filter_map(|i| stroke_highlight(page, floors.as_deref(), &erasers, i, page_index, geom, &fit, dpi))
        .map(|(rects, hash)| LocalHighlight { page_id, page_index, color: ZOTERO_HIGHLIGHTER_COLOR.to_string(), rects: Some(rects), hash })
        .collect()
}

/// Both exports of one page.
pub fn page_local_sync(page: &Page, page_id: u32, page_index: u32, geom: &ZkPdfPageGeometry, dpi: f32) -> (Vec<LocalBucket>, Vec<LocalHighlight>) {
    (page_local_buckets(page, page_id, page_index, geom, dpi), page_local_highlights(page, page_id, page_index, geom, dpi))
}

/// The highlight hash of highlighter stroke `i` (what a highlight binding refers to), None when it is not an
/// exportable highlighter stroke or nothing of it shows.
pub fn stroke_highlight_hash(page: &Page, i: usize, page_index: u32, geom: &ZkPdfPageGeometry, dpi: f32) -> Option<String> {
    let fit = page_fit_for(geom, page.w, page.h);
    let floors = page_floors(page);
    let erasers = page_erasers(page);
    stroke_highlight(page, floors.as_deref(), &erasers, i, page_index, geom, &fit, dpi).map(|(_, h)| h)
}

// ---------------------------------------------------------------------------------------------
// Pulled data / upsert payloads
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkInkAnnotation {
    pub key: String,
    pub version: u64,
    pub page_index: u32,
    pub paths: Vec<Vec<f64>>,
    pub width: f64,
    pub color: String,
    pub comment: String,
    pub tags: Vec<String>,
    pub sort_index: String,
    pub page_label: String,
    pub dirty: bool,
    pub conflict: bool,
    /// the key this local-only conflict copy was made from ("" = none)
    pub conflict_of: String,
    pub local_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkHighlight {
    pub key: String,
    pub version: u64,
    /// "highlight" | "underline"
    pub kind: String,
    pub page_index: u32,
    pub color: String,
    pub rects: Vec<[f64; 4]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkInkPull {
    pub attachment_key: String,
    pub synced: bool,
    pub ink: Vec<ZkInkAnnotation>,
    pub highlights: Vec<ZkHighlight>,
    pub other_counts: Vec<(String, u64)>,
    /// zk-sync confirmed `deleted_keys` (ink-pull --deleted-since ran)
    pub deleted_checked: bool,
    pub deleted_keys: Vec<String>,
}

// ---- JSON helpers ----

fn tok_f64(text: &[u8], tok: &JsonTok) -> Option<f64> {
    if tok.type_ != JsonType::Number {
        return None;
    }
    let s = std::str::from_utf8(&text[tok.start as usize..tok.end as usize]).ok()?;
    let v = s.parse::<f64>().ok()?;
    v.is_finite().then_some(if v == 0.0 { 0.0 } else { v })
}

fn tok_u64(text: &[u8], tok: &JsonTok) -> Option<u64> {
    if tok.type_ != JsonType::Number {
        return None;
    }
    let s = std::str::from_utf8(&text[tok.start as usize..tok.end as usize]).ok()?;
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn val(toks: &[JsonTok], obj: i32, key: &str, text: &[u8]) -> Option<i32> {
    let t = crate::json_min::json_get(text, toks, obj, key);
    (t >= 0).then_some(t)
}

fn o_f64(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<f64> {
    tok_f64(text, &toks[val(toks, obj, key, text)? as usize])
}

fn o_u64(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<u64> {
    tok_u64(text, &toks[val(toks, obj, key, text)? as usize])
}

fn o_u32(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<u32> {
    u32::try_from(o_u64(text, toks, obj, key)?).ok()
}

/// Missing or null -> Some(default); present but not a string -> None.
fn o_str_opt(text: &[u8], toks: &[JsonTok], obj: i32, key: &str, max: usize) -> Option<String> {
    match val(toks, obj, key, text) {
        None => Some(String::new()),
        Some(i) if toks[i as usize].type_ == JsonType::Null => Some(String::new()),
        Some(_) => crate::zotero_bridge::jstr_strict(text, toks, obj, key, max),
    }
}

fn o_bool_opt(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> bool {
    crate::zotero_bridge::jbool(text, toks, obj, key).unwrap_or(false)
}

fn valid_zkey(k: &str) -> bool {
    k.len() == 8 && k.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The value tokens of an array, in order.
fn children(toks: &[JsonTok], arr: i32) -> Vec<i32> {
    let mut out = Vec::new();
    let Some(a) = toks.get(arr as usize) else { return out };
    if a.type_ != JsonType::Array {
        return out;
    }
    let mut at = arr + 1;
    for _ in 0..a.size {
        if at < 0 || at as usize >= toks.len() {
            break;
        }
        out.push(at);
        at = toks[at as usize].next;
    }
    out
}

fn num_array(text: &[u8], toks: &[JsonTok], arr: i32) -> Option<Vec<f64>> {
    if toks.get(arr as usize)?.type_ != JsonType::Array {
        return None;
    }
    let kids = children(toks, arr);
    if kids.len() as i32 != toks[arr as usize].size {
        return None;
    }
    kids.into_iter().map(|k| tok_f64(text, &toks[k as usize])).collect()
}

fn parse_paths(text: &[u8], toks: &[JsonTok], obj: i32) -> Option<Vec<Vec<f64>>> {
    let a = val(toks, obj, "paths", text)?;
    if toks[a as usize].type_ != JsonType::Array {
        return None;
    }
    let mut paths = Vec::new();
    for k in children(toks, a) {
        let p = num_array(text, toks, k)?;
        if p.len() < 2 || p.len() % 2 != 0 {
            return None;
        }
        paths.push(p);
    }
    Some(paths)
}

fn parse_ink_entry(text: &[u8], toks: &[JsonTok], o: i32) -> Option<ZkInkAnnotation> {
    if toks.get(o as usize)?.type_ != JsonType::Object {
        return None;
    }
    let key = crate::zotero_bridge::jstr_strict(text, toks, o, "key", 16)?;
    if !valid_zkey(&key) {
        return None;
    }
    let paths = parse_paths(text, toks, o)?;
    if paths.is_empty() {
        return None;
    }
    let width = o_f64(text, toks, o, "width")?;
    let color = {
        let c = o_str_opt(text, toks, o, "color", 64)?;
        if c.is_empty() { BLACK.to_string() } else { c }
    };
    Some(ZkInkAnnotation {
        key,
        version: o_u64(text, toks, o, "version").unwrap_or(0),
        page_index: o_u32(text, toks, o, "pageIndex")?,
        paths,
        width,
        color,
        comment: o_str_opt(text, toks, o, "comment", 65536)?,
        tags: crate::zotero_bridge::jstrings(text, toks, o, "tags", 256, 256),
        sort_index: o_str_opt(text, toks, o, "sortIndex", 128)?,
        page_label: o_str_opt(text, toks, o, "pageLabel", 128)?,
        dirty: o_bool_opt(text, toks, o, "dirty"),
        conflict: o_bool_opt(text, toks, o, "conflict"),
        conflict_of: o_str_opt(text, toks, o, "conflictOf", 16).unwrap_or_default(),
        local_only: o_bool_opt(text, toks, o, "localOnly"),
    })
}

fn parse_highlight_entry(text: &[u8], toks: &[JsonTok], o: i32) -> Option<ZkHighlight> {
    if toks.get(o as usize)?.type_ != JsonType::Object {
        return None;
    }
    let key = crate::zotero_bridge::jstr_strict(text, toks, o, "key", 16)?;
    if !valid_zkey(&key) {
        return None;
    }
    let kind = crate::zotero_bridge::jstr_strict(text, toks, o, "type", 32)?;
    if kind != "highlight" && kind != "underline" {
        return None;
    }
    let ra = val(toks, o, "rects", text)?;
    if toks[ra as usize].type_ != JsonType::Array {
        return None;
    }
    let mut rects = Vec::new();
    for k in children(toks, ra) {
        let r = num_array(text, toks, k)?;
        if r.len() != 4 {
            return None;
        }
        rects.push([r[0], r[1], r[2], r[3]]);
    }
    if rects.is_empty() {
        return None;
    }
    let color = {
        let c = o_str_opt(text, toks, o, "color", 64)?;
        if c.is_empty() { ZOTERO_HIGHLIGHTER_COLOR.to_string() } else { c }
    };
    Some(ZkHighlight { key, version: o_u64(text, toks, o, "version").unwrap_or(0), kind, page_index: o_u32(text, toks, o, "pageIndex")?, color, rects })
}

/// Individually malformed entries are skipped, never fatal.
fn parse_ink_array(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Vec<ZkInkAnnotation> {
    let Some(a) = val(toks, obj, key, text) else { return Vec::new() };
    children(toks, a).into_iter().filter_map(|k| parse_ink_entry(text, toks, k)).collect()
}

fn parse_highlight_array(text: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Vec<ZkHighlight> {
    let Some(a) = val(toks, obj, key, text) else { return Vec::new() };
    children(toks, a).into_iter().filter_map(|k| parse_highlight_entry(text, toks, k)).collect()
}

pub fn parse_ink_pull(bytes: &[u8]) -> Result<ZkInkPull, String> {
    let (toks, _) = crate::zotero_bridge::parse_json(bytes).ok_or_else(|| "ink-pull: invalid JSON".to_string())?;
    if toks[0].type_ != JsonType::Object || !crate::zotero_bridge::schema_ok(bytes, &toks, 0) {
        return Err("ink-pull: unsupported schema_version".to_string());
    }
    let attachment_key = crate::zotero_bridge::jstr_strict(bytes, &toks, 0, "attachment_key", 32)
        .ok_or_else(|| "ink-pull: missing attachment_key".to_string())?;
    let synced = o_bool_opt(bytes, &toks, 0, "synced");
    let mut other_counts = Vec::new();
    if let Some(oc) = val(&toks, 0, "other_counts", bytes) {
        if toks[oc as usize].type_ == JsonType::Object {
            let mut at = oc + 1;
            for _ in 0..toks[oc as usize].size {
                if at < 0 || at as usize + 1 >= toks.len() {
                    break;
                }
                let (k, v) = (&toks[at as usize], &toks[at as usize + 1]);
                if let (Ok(name), Some(n)) = (std::str::from_utf8(&bytes[k.start as usize..k.end as usize]), tok_u64(bytes, v)) {
                    other_counts.push((name.to_string(), n));
                }
                at = v.next;
            }
        }
    }
    let deleted_checked = o_bool_opt(bytes, &toks, 0, "deleted_checked");
    let deleted_keys: Vec<String> = if deleted_checked {
        crate::zotero_bridge::jstrings(bytes, &toks, 0, "deleted_keys", 20000, 16).into_iter().filter(|k| valid_zkey(k)).collect()
    } else {
        Vec::new()
    };
    Ok(ZkInkPull {
        attachment_key,
        synced,
        ink: parse_ink_array(bytes, &toks, 0, "ink"),
        highlights: parse_highlight_array(bytes, &toks, 0, "highlights"),
        other_counts,
        deleted_checked,
        deleted_keys,
    })
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn json_num(v: f64) -> Result<String, String> {
    let r = round2(v).ok_or_else(|| "non-finite number".to_string())?;
    Ok(format!("{r:?}"))
}

fn json_paths(paths: &[Vec<f64>]) -> Result<String, String> {
    let mut o = String::from("[");
    for (i, p) in paths.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push('[');
        for (j, v) in p.iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            o.push_str(&json_num(*v)?);
        }
        o.push(']');
    }
    o.push(']');
    Ok(o)
}

fn json_rects(rects: &[[f64; 4]]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(rects.len());
    for r in rects {
        let mut n = Vec::with_capacity(4);
        for v in r {
            n.push(json_num(*v)?);
        }
        parts.push(format!("[{}]", n.join(",")));
    }
    Ok(format!("[{}]", parts.join(",")))
}

fn json_tags(tags: &[String]) -> String {
    format!("[{}]", tags.iter().map(|t| json_str(t)).collect::<Vec<_>>().join(","))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnnKind {
    #[default]
    Ink,
    Highlight,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkUpsertAnnotation {
    pub key: String,
    pub kind: AnnKind,
    /// highlights only: PDF user space
    pub rects: Vec<[f64; 4]>,
    /// highlights only; "" lets zk-sync fill it from the cached PDF
    pub text: String,
    pub page_index: u32,
    pub width: f64,
    pub color: String,
    pub comment: String,
    pub tags: Vec<String>,
    pub page_label: String,
    pub sort_index: String,
    pub paths: Vec<Vec<f64>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkUpsertPayload {
    pub annotations: Vec<ZkUpsertAnnotation>,
    pub delete_keys: Vec<String>,
}

impl ZkUpsertPayload {
    pub fn is_empty(&self) -> bool {
        self.annotations.is_empty() && self.delete_keys.is_empty()
    }
}

pub const ZK_UPSERT_MAX: usize = 10 * 1024 * 1024;

pub fn serialize_upsert_payload(p: &ZkUpsertPayload) -> Result<String, String> {
    let mut anns = Vec::with_capacity(p.annotations.len());
    for a in &p.annotations {
        if !a.key.is_empty() && !valid_zkey(&a.key) {
            return Err("invalid annotation key".to_string());
        }
        let mut o = match a.kind {
            AnnKind::Ink => format!(
                "{{\"key\":{},\"pageIndex\":{},\"width\":{},\"color\":{},\"comment\":{},\"tags\":{}",
                json_str(&a.key),
                a.page_index,
                json_num(a.width)?,
                json_str(&a.color),
                json_str(&a.comment),
                json_tags(&a.tags)
            ),
            AnnKind::Highlight => format!(
                "{{\"key\":{},\"type\":\"highlight\",\"pageIndex\":{},\"color\":{},\"comment\":{},\"tags\":{}",
                json_str(&a.key),
                a.page_index,
                json_str(&a.color),
                json_str(&a.comment),
                json_tags(&a.tags)
            ),
        };
        if !a.page_label.is_empty() {
            o.push_str(&format!(",\"pageLabel\":{}", json_str(&a.page_label)));
        }
        if !a.sort_index.is_empty() {
            o.push_str(&format!(",\"sortIndex\":{}", json_str(&a.sort_index)));
        }
        match a.kind {
            AnnKind::Ink => o.push_str(&format!(",\"paths\":{}}}", json_paths(&a.paths)?)),
            AnnKind::Highlight => {
                if !a.text.is_empty() {
                    o.push_str(&format!(",\"text\":{}", json_str(&a.text)));
                }
                o.push_str(&format!(",\"rects\":{}}}", json_rects(&a.rects)?));
            }
        }
        anns.push(o);
    }
    for k in &p.delete_keys {
        if !valid_zkey(k) {
            return Err("invalid delete key".to_string());
        }
    }
    let doc = format!(
        "{{\"schema_version\":1,\"annotations\":[{}],\"delete_keys\":{}}}",
        anns.join(","),
        json_tags(&p.delete_keys)
    );
    if doc.len() > ZK_UPSERT_MAX {
        return Err("ink-upsert payload exceeds 10 MiB".to_string());
    }
    Ok(doc)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkUpsertResultRow {
    /// index into the annotations array; u32::MAX when the row has none (a delete_keys row)
    pub index: u32,
    pub key: String,
    pub action: String,
    pub version: u64,
    pub dirty: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZkUpsertResult {
    pub attachment_key: String,
    pub created: u32,
    pub updated: u32,
    pub deleted: u32,
    pub unchanged: u32,
    pub results: Vec<ZkUpsertResultRow>,
}

pub fn parse_upsert_result(bytes: &[u8]) -> Result<ZkUpsertResult, String> {
    let (toks, _) = crate::zotero_bridge::parse_json(bytes).ok_or_else(|| "ink-upsert: invalid JSON".to_string())?;
    if toks[0].type_ != JsonType::Object || !crate::zotero_bridge::schema_ok(bytes, &toks, 0) {
        return Err("ink-upsert: unsupported schema_version".to_string());
    }
    let attachment_key = crate::zotero_bridge::jstr_strict(bytes, &toks, 0, "attachment_key", 32)
        .ok_or_else(|| "ink-upsert: missing attachment_key".to_string())?;
    let mut results = Vec::new();
    if let Some(a) = val(&toks, 0, "results", bytes) {
        for r in children(&toks, a) {
            if toks[r as usize].type_ != JsonType::Object {
                continue;
            }
            let Some(action) = crate::zotero_bridge::jstr_strict(bytes, &toks, r, "action", 32) else { continue };
            results.push(ZkUpsertResultRow {
                index: o_u32(bytes, &toks, r, "index").unwrap_or(u32::MAX),
                key: o_str_opt(bytes, &toks, r, "key", 16).unwrap_or_default(),
                action,
                version: o_u64(bytes, &toks, r, "version").unwrap_or(0),
                dirty: o_bool_opt(bytes, &toks, r, "dirty"),
            });
        }
    }
    Ok(ZkUpsertResult {
        attachment_key,
        created: o_u32(bytes, &toks, 0, "created").unwrap_or(0),
        updated: o_u32(bytes, &toks, 0, "updated").unwrap_or(0),
        deleted: o_u32(bytes, &toks, 0, "deleted").unwrap_or(0),
        unchanged: o_u32(bytes, &toks, 0, "unchanged").unwrap_or(0),
        results,
    })
}

// ---------------------------------------------------------------------------------------------
// Sidecar zotero_ink_sync.json
// ---------------------------------------------------------------------------------------------

pub const ZOTERO_INK_SYNC_FILE: &str = "zotero_ink_sync.json";
pub const ZOTERO_INK_SYNC_MAX: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InkBinding {
    pub key: String,
    pub page_id: u32,
    pub page_index: u32,
    pub bucket: String,
    pub hash: String,
    pub version: u64,
    /// stroke keys of the cluster as last synced (empty in an old sidecar: nothing is ever erased from it)
    pub members: Vec<String>,
}

/// The remote deleted a Grimoire-owned key: do not resurrect it while the local hash is unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InkSuppressed {
    pub page_id: u32,
    pub bucket: String,
    pub hash: String,
}

/// A highlight (highlighter stroke) bound to a Zotero highlight annotation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HlBinding {
    pub key: String,
    pub page_id: u32,
    pub page_index: u32,
    pub hash: String,
    pub version: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageStamp {
    pub page_id: u32,
    pub stamp: String,
    /// (bucket, hash, page_index, width, color)
    pub buckets: Vec<(String, String, u32, f64, String)>,
    /// stroke keys of each bucket, parallel to `buckets` (empty in an old sidecar: the stamp is not trusted)
    pub members: Vec<Vec<String>>,
    /// (hash, page_index) of each highlight
    pub highlights: Vec<(String, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InkSyncState {
    pub schema_version: u32,
    pub attachment_key: String,
    pub last_sync_ms: u64,
    pub local: Vec<InkBinding>,
    pub local_highlights: Vec<HlBinding>,
    pub suppressed: Vec<InkSuppressed>,
    pub page_stamps: Vec<PageStamp>,
    pub remote_ink: Vec<ZkInkAnnotation>,
    pub remote_highlights: Vec<ZkHighlight>,
}

fn ink_ann_json(a: &ZkInkAnnotation) -> Result<String, String> {
    Ok(format!(
        "{{\"key\":{},\"version\":{},\"pageIndex\":{},\"paths\":{},\"width\":{},\"color\":{},\"comment\":{},\"tags\":{},\"sortIndex\":{},\"pageLabel\":{},\"dirty\":{},\"conflict\":{},\"conflictOf\":{},\"localOnly\":{}}}",
        json_str(&a.key),
        a.version,
        a.page_index,
        json_paths(&a.paths)?,
        json_num(a.width)?,
        json_str(&a.color),
        json_str(&a.comment),
        json_tags(&a.tags),
        json_str(&a.sort_index),
        json_str(&a.page_label),
        a.dirty,
        a.conflict,
        json_str(&a.conflict_of),
        a.local_only
    ))
}

fn highlight_json(h: &ZkHighlight) -> Result<String, String> {
    Ok(format!(
        "{{\"key\":{},\"version\":{},\"type\":{},\"pageIndex\":{},\"color\":{},\"rects\":{}}}",
        json_str(&h.key),
        h.version,
        json_str(&h.kind),
        h.page_index,
        json_str(&h.color),
        json_rects(&h.rects)?
    ))
}

pub fn serialize_ink_sync_state(s: &InkSyncState) -> Result<String, String> {
    let local: Vec<String> = s
        .local
        .iter()
        .map(|b| {
            format!(
                "{{\"key\":{},\"page_id\":{},\"page_index\":{},\"bucket\":{},\"hash\":{},\"version\":{},\"members\":{}}}",
                json_str(&b.key),
                b.page_id,
                b.page_index,
                json_str(&b.bucket),
                json_str(&b.hash),
                b.version,
                json_tags(&b.members)
            )
        })
        .collect();
    let lhl: Vec<String> = s
        .local_highlights
        .iter()
        .map(|b| {
            format!(
                "{{\"key\":{},\"page_id\":{},\"page_index\":{},\"hash\":{},\"version\":{}}}",
                json_str(&b.key),
                b.page_id,
                b.page_index,
                json_str(&b.hash),
                b.version
            )
        })
        .collect();
    let supp: Vec<String> = s
        .suppressed
        .iter()
        .map(|x| format!("{{\"page_id\":{},\"bucket\":{},\"hash\":{}}}", x.page_id, json_str(&x.bucket), json_str(&x.hash)))
        .collect();
    let mut stamps = Vec::new();
    for p in &s.page_stamps {
        let mut bs = Vec::new();
        for (bi, (bucket, hash, pi, w, c)) in p.buckets.iter().enumerate() {
            let none: Vec<String> = Vec::new();
            bs.push(format!(
                "{{\"bucket\":{},\"hash\":{},\"page_index\":{},\"width\":{},\"color\":{},\"members\":{}}}",
                json_str(bucket),
                json_str(hash),
                pi,
                json_num(*w)?,
                json_str(c),
                json_tags(p.members.get(bi).unwrap_or(&none))
            ));
        }
        let hs: Vec<String> = p.highlights.iter().map(|(h, pi)| format!("{{\"hash\":{},\"page_index\":{}}}", json_str(h), pi)).collect();
        stamps.push(format!(
            "{{\"page_id\":{},\"stamp\":{},\"buckets\":[{}],\"highlights\":[{}]}}",
            p.page_id,
            json_str(&p.stamp),
            bs.join(","),
            hs.join(",")
        ));
    }
    let ink = s.remote_ink.iter().map(ink_ann_json).collect::<Result<Vec<_>, _>>()?;
    let hl = s.remote_highlights.iter().map(highlight_json).collect::<Result<Vec<_>, _>>()?;
    let doc = format!(
        "{{\"schema_version\":1,\"attachment_key\":{},\"last_sync_ms\":{},\"local\":[{}],\"local_highlights\":[{}],\"suppressed\":[{}],\"page_stamps\":[{}],\"remote_ink\":[{}],\"remote_highlights\":[{}]}}",
        json_str(&s.attachment_key),
        s.last_sync_ms,
        local.join(","),
        lhl.join(","),
        supp.join(","),
        stamps.join(","),
        ink.join(","),
        hl.join(",")
    );
    if doc.len() > ZOTERO_INK_SYNC_MAX {
        return Err("serialized zotero_ink_sync.json exceeds 8 MiB cap".to_string());
    }
    Ok(doc)
}

pub fn parse_ink_sync_state(bytes: &[u8]) -> Option<InkSyncState> {
    let (toks, _) = crate::zotero_bridge::parse_json(bytes)?;
    if toks[0].type_ != JsonType::Object || !crate::zotero_bridge::schema_ok(bytes, &toks, 0) {
        return None;
    }
    let attachment_key = crate::zotero_bridge::jstr_strict(bytes, &toks, 0, "attachment_key", 32)?;
    let objs = |key: &str| -> Vec<i32> { val(&toks, 0, key, bytes).map(|a| children(&toks, a)).unwrap_or_default() };
    let mut local = Vec::new();
    for o in objs("local") {
        let (Some(key), Some(bucket), Some(hash)) = (
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "key", 16),
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "bucket", 128),
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "hash", 64),
        ) else {
            continue;
        };
        let (Some(page_id), Some(page_index)) = (o_u32(bytes, &toks, o, "page_id"), o_u32(bytes, &toks, o, "page_index")) else { continue };
        if !valid_zkey(&key) {
            continue;
        }
        let members = crate::zotero_bridge::jstrings(bytes, &toks, o, "members", 16, 100_000);
        local.push(InkBinding { key, page_id, page_index, bucket, hash, version: o_u64(bytes, &toks, o, "version").unwrap_or(0), members });
    }
    let mut local_highlights = Vec::new();
    for o in objs("local_highlights") {
        let (Some(key), Some(hash)) = (
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "key", 16),
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "hash", 64),
        ) else {
            continue;
        };
        let (Some(page_id), Some(page_index)) = (o_u32(bytes, &toks, o, "page_id"), o_u32(bytes, &toks, o, "page_index")) else { continue };
        if !valid_zkey(&key) {
            continue;
        }
        local_highlights.push(HlBinding { key, page_id, page_index, hash, version: o_u64(bytes, &toks, o, "version").unwrap_or(0) });
    }
    let mut suppressed = Vec::new();
    for o in objs("suppressed") {
        let (Some(bucket), Some(hash), Some(page_id)) = (
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "bucket", 128),
            crate::zotero_bridge::jstr_strict(bytes, &toks, o, "hash", 64),
            o_u32(bytes, &toks, o, "page_id"),
        ) else {
            continue;
        };
        suppressed.push(InkSuppressed { page_id, bucket, hash });
    }
    let mut page_stamps = Vec::new();
    for o in objs("page_stamps") {
        let (Some(page_id), Some(stamp)) = (o_u32(bytes, &toks, o, "page_id"), crate::zotero_bridge::jstr_strict(bytes, &toks, o, "stamp", 256)) else {
            continue;
        };
        let mut buckets = Vec::new();
        let mut stamp_members: Vec<Vec<String>> = Vec::new();
        if let Some(a) = val(&toks, o, "buckets", bytes) {
            for b in children(&toks, a) {
                let (Some(bucket), Some(hash), Some(pi), Some(w), Some(c)) = (
                    crate::zotero_bridge::jstr_strict(bytes, &toks, b, "bucket", 128),
                    crate::zotero_bridge::jstr_strict(bytes, &toks, b, "hash", 64),
                    o_u32(bytes, &toks, b, "page_index"),
                    o_f64(bytes, &toks, b, "width"),
                    crate::zotero_bridge::jstr_strict(bytes, &toks, b, "color", 64),
                ) else {
                    continue;
                };
                buckets.push((bucket, hash, pi, w, c));
                stamp_members.push(crate::zotero_bridge::jstrings(bytes, &toks, b, "members", 16, 100_000));
            }
        }
        let mut highlights = Vec::new();
        if let Some(a) = val(&toks, o, "highlights", bytes) {
            for h in children(&toks, a) {
                if let (Some(hash), Some(pi)) = (crate::zotero_bridge::jstr_strict(bytes, &toks, h, "hash", 64), o_u32(bytes, &toks, h, "page_index")) {
                    highlights.push((hash, pi));
                }
            }
        }
        page_stamps.push(PageStamp { page_id, stamp, buckets, members: stamp_members, highlights });
    }
    Some(InkSyncState {
        schema_version: 1,
        attachment_key,
        last_sync_ms: o_u64(bytes, &toks, 0, "last_sync_ms").unwrap_or(0),
        local,
        local_highlights,
        suppressed,
        page_stamps,
        remote_ink: parse_ink_array(bytes, &toks, 0, "remote_ink"),
        remote_highlights: parse_highlight_array(bytes, &toks, 0, "remote_highlights"),
    })
}

pub fn ink_sync_load(nb_id: &str) -> Option<InkSyncState> {
    let dir = crate::zotero_sync::notebook_dir_verified(nb_id).ok()?;
    let path = format!("{dir}/{ZOTERO_INK_SYNC_FILE}");
    match crate::zotero_bridge::bridge_read(&path, ZOTERO_INK_SYNC_MAX) {
        Ok(Some(b)) => parse_ink_sync_state(&b),
        _ => None,
    }
}

pub fn ink_sync_save(nb_id: &str, s: &InkSyncState) -> Result<(), String> {
    let dir = crate::zotero_sync::notebook_dir_verified(nb_id)?;
    ink_sync_save_in_dir(&dir, s)
}

/// ink_sync_save into a notebook directory resolved earlier (`notebook_dir_verified` on the main thread): the
/// store's root is per thread, so a background sync cannot resolve it itself. The directory must still exist
/// and not be a symlink.
pub fn ink_sync_save_in_dir(dir: &str, s: &InkSyncState) -> Result<(), String> {
    if dir.is_empty() || !crate::zotero_bridge::check_dir_existing(dir) {
        return Err("notebook directory does not exist or is a symlink".to_string());
    }
    let doc = serialize_ink_sync_state(s)?;
    crate::zotero_sync::write_atomic_in_existing_dir(dir, ZOTERO_INK_SYNC_FILE, doc.as_bytes())
}

pub fn local_highlights_from_stamp(st: &PageStamp) -> Vec<LocalHighlight> {
    st.highlights
        .iter()
        .map(|(hash, pi)| LocalHighlight {
            page_id: st.page_id,
            page_index: *pi,
            color: ZOTERO_HIGHLIGHTER_COLOR.to_string(),
            rects: None,
            hash: hash.clone(),
        })
        .collect()
}

pub fn local_buckets_from_stamp(st: &PageStamp) -> Vec<LocalBucket> {
    st.buckets
        .iter()
        .enumerate()
        .map(|(bi, (bucket, hash, pi, w, c))| LocalBucket {
            page_id: st.page_id,
            page_index: *pi,
            bucket: bucket.clone(),
            width: *w,
            color: c.clone(),
            paths: None,
            hash: hash.clone(),
            members: st.members.get(bi).cloned().unwrap_or_default(),
            legacy_hash: None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Reconciliation
// ---------------------------------------------------------------------------------------------

/// What zk-sync can do (`zk-sync capabilities`); both false for an old zk-sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncCaps {
    /// ink-upsert accepts type "highlight"
    pub highlights: bool,
    /// ink-pull accepts --deleted-since
    pub deletions: bool,
}

/// Which local strokes a confirmed remote deletion erases.
#[derive(Clone, Debug, PartialEq)]
pub enum EraseWhat {
    /// exactly the ink strokes whose `stroke_key` is in `members` (what the deleted annotation was last synced
    /// with); `hash` is that sync's bucket hash
    Bucket { bucket: String, hash: String, members: Vec<String> },
    /// Zotero's eraser trimmed the annotation: cut the member strokes to what still lies within `tol_pt` of
    /// `remote_paths`. `bucket`/`prev_hash` name the binding whose hash moved to Zotero's version, so the caller
    /// can restore it when the trim could not be applied.
    Parts { bucket: String, prev_hash: String, members: Vec<String>, remote_paths: Vec<Vec<f64>>, tol_pt: f64 },
    /// the highlighter stroke whose stroke_highlight_hash is this
    Highlight(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct EraseTarget {
    pub page_id: u32,
    pub page_index: u32,
    pub what: EraseWhat,
}

/// One queued annotation, parallel to payload.annotations. `bucket` is empty for a highlight, whose `hash` is
/// its highlight hash.
#[derive(Clone, Debug, PartialEq)]
pub struct AnnTarget {
    pub page_id: u32,
    pub bucket: String,
    pub hash: String,
    pub page_index: u32,
    pub kind: AnnKind,
    pub members: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InkPlan {
    pub payload: ZkUpsertPayload,
    /// parallel to payload.annotations
    pub ann_targets: Vec<AnnTarget>,
    pub keep: Vec<InkBinding>,
    pub keep_highlights: Vec<HlBinding>,
    pub deleting: Vec<String>,
    pub preserved_remote: Vec<String>,
    /// local-only conflict copies of Grimoire-owned keys: deleted, never shown
    pub orphans: Vec<String>,
    pub suppressed: Vec<InkSuppressed>,
    pub conflicts: u32,
    pub stale_pages: Vec<u32>,
    pub erase: Vec<EraseTarget>,
    pub erased: u32,
    /// a follow-up pass is needed although the erased page is not stale (a legacy binding waits to be migrated)
    pub rerun: bool,
}

fn remote_hash(r: &ZkInkAnnotation) -> String {
    canonical_hash(r.page_index, r.width, &r.color, &r.paths)
}

/// The cluster's members: the local read's when it has them, else the binding's.
fn members_of(b: &InkBinding, l: &LocalBucket) -> Vec<String> {
    if l.members.is_empty() {
        b.members.clone()
    } else {
        l.members.clone()
    }
}

fn push_stale(plan: &mut InkPlan, page_id: u32) {
    if !plan.stale_pages.contains(&page_id) {
        plan.stale_pages.push(page_id);
    }
}

/// Queue an annotation for `l`; with `key` "" it is a create. Paths not loaded -> the page goes stale.
fn plan_push(plan: &mut InkPlan, l: &LocalBucket, key: &str, comment: &str, tags: &[String]) -> bool {
    let Some(paths) = &l.paths else {
        push_stale(plan, l.page_id);
        return false;
    };
    plan.payload.annotations.push(ZkUpsertAnnotation {
        key: key.to_string(),
        page_index: l.page_index,
        width: l.width,
        color: l.color.clone(),
        comment: comment.to_string(),
        tags: tags.to_vec(),
        paths: paths.clone(),
        ..Default::default()
    });
    plan.ann_targets.push(AnnTarget { page_id: l.page_id, bucket: l.bucket.clone(), hash: l.hash.clone(), page_index: l.page_index, kind: AnnKind::Ink, members: l.members.clone() });
    true
}

fn plan_push_highlight(plan: &mut InkPlan, l: &LocalHighlight) -> bool {
    let Some(rects) = &l.rects else {
        push_stale(plan, l.page_id);
        return false;
    };
    plan.payload.annotations.push(ZkUpsertAnnotation {
        kind: AnnKind::Highlight,
        page_index: l.page_index,
        color: l.color.clone(),
        rects: rects.clone(),
        ..Default::default()
    });
    plan.ann_targets.push(AnnTarget { page_id: l.page_id, bucket: String::new(), hash: l.hash.clone(), page_index: l.page_index, kind: AnnKind::Highlight, members: Vec::new() });
    true
}

fn plan_erase(plan: &mut InkPlan, page_id: u32, page_index: u32, what: EraseWhat) {
    plan.erase.push(EraseTarget { page_id, page_index, what });
    plan.erased += 1;
    push_stale(plan, page_id);
}

/// A legacy binding (pre-cluster bucket, no local match) whose annotation Zotero changed: while the page is still
/// what the binding was made from and Zotero only removed ink, the removal goes to the member strokes first; the
/// binding then sits on Zotero's version and the next pass migrates it (delete + clusters from the trimmed
/// strokes). True when handled here (binding kept); false = the plain migration applies.
fn plan_legacy_removal(plan: &mut InkPlan, b: &InkBinding, r: &ZkInkAnnotation, local: &[LocalBucket]) -> bool {
    if is_cluster_bucket(&b.bucket) || remote_hash(r) == b.hash {
        return false;
    }
    let cl: Vec<&LocalBucket> = local.iter().filter(|c| c.page_id == b.page_id && bucket_split(&c.bucket).0 == b.bucket).collect();
    if cl.is_empty() {
        return false;
    }
    if cl.iter().any(|c| c.legacy_hash.is_none() || c.paths.is_none()) {
        push_stale(plan, b.page_id); // the follow-up pass reads the page
        plan.keep.push(b.clone());
        return true;
    }
    let unchanged = cl.iter().all(|c| c.legacy_hash.as_deref() == Some(b.hash.as_str()));
    let paths: Vec<Vec<f64>> = cl.iter().flat_map(|c| c.paths.iter().flatten().cloned()).collect();
    let members: Vec<String> = cl.iter().flat_map(|c| c.members.iter().cloned()).collect();
    let tol = (0.6 * cl[0].width).max(1.0);
    if !(unchanged && !members.is_empty() && remote_is_removal(&paths, &r.paths, tol)) {
        return false;
    }
    plan_erase(plan, b.page_id, b.page_index, EraseWhat::Parts { bucket: b.bucket.clone(), prev_hash: b.hash.clone(), members, remote_paths: r.paths.clone(), tol_pt: tol });
    plan.keep.push(InkBinding { version: r.version, hash: remote_hash(r), ..b.clone() });
    plan.rerun = true;
    true
}

pub fn plan_ink_sync(
    state: &InkSyncState,
    pulled: &ZkInkPull,
    local: &[LocalBucket],
    local_highlights: &[LocalHighlight],
    caps: SyncCaps,
) -> InkPlan {
    let mut plan = InkPlan::default();
    let deleted: HashSet<&str> = if pulled.deleted_checked { pulled.deleted_keys.iter().map(|k| k.as_str()).collect() } else { HashSet::new() };
    let find_local = |pid: u32, bucket: &str| local.iter().find(|l| l.page_id == pid && l.bucket == bucket);

    // Orphan conflict copies: zk-sync turned a dirty Grimoire-owned key that was deleted remotely into a
    // local-only copy (new key, version 0, conflict); never show it, delete it.
    let bound_keys: HashSet<&str> = state.local.iter().map(|b| b.key.as_str()).collect();
    let mut known_hashes: HashSet<&str> = local.iter().map(|l| l.hash.as_str()).collect();
    known_hashes.extend(state.suppressed.iter().map(|s| s.hash.as_str()));
    let mut orphan_of: HashSet<&str> = HashSet::new();
    for x in &pulled.ink {
        if !(x.conflict && x.version == 0) {
            continue;
        }
        let by_of = !x.conflict_of.is_empty() && bound_keys.contains(x.conflict_of.as_str());
        if by_of || known_hashes.contains(remote_hash(x).as_str()) {
            plan.orphans.push(x.key.clone());
            plan.payload.delete_keys.push(x.key.clone());
            plan.deleting.push(x.key.clone());
            if by_of {
                orphan_of.insert(x.conflict_of.as_str());
            }
        }
    }
    let orphan_set: HashSet<String> = plan.orphans.iter().cloned().collect();
    let remote_ink: Vec<&ZkInkAnnotation> = pulled.ink.iter().filter(|r| !orphan_set.contains(&r.key)).collect();

    let mut bound: HashSet<(u32, &str)> = HashSet::new();
    // legacy pens waiting for their Zotero trim to reach the strokes: no clusters are created from them yet
    let mut deferred: HashSet<(u32, String)> = HashSet::new();
    for b in &state.local {
        bound.insert((b.page_id, b.bucket.as_str()));
        let l = find_local(b.page_id, &b.bucket);
        let r = remote_ink.iter().copied().find(|r| r.key == b.key);
        if l.is_none() {
            if let Some(r) = r {
                if plan_legacy_removal(&mut plan, b, r, local) {
                    deferred.insert((b.page_id, b.bucket.clone()));
                    continue;
                }
            }
        }
        match (l, r) {
            (Some(l), Some(r)) => {
                let changed = remote_hash(r) != b.hash;
                if !changed {
                    if l.hash == b.hash {
                        plan.keep.push(InkBinding { version: r.version, members: members_of(b, l), ..b.clone() });
                    } else if plan_push(&mut plan, l, &b.key, &r.comment, &r.tags) {
                        // rebound from the result row
                    } else {
                        plan.keep.push(InkBinding { version: r.version, ..b.clone() });
                    }
                } else if l.hash == b.hash {
                    // Zotero's eraser took ink away and nothing else changed: apply that removal to the member
                    // strokes (the caller backs the page up first) and make Zotero's version the baseline, so
                    // the next sync re-exports the trimmed strokes onto the same key without a conflict.
                    let parts = match &l.paths {
                        Some(lp) => {
                            let tol = (0.6 * l.width).max(1.0);
                            let members = members_of(b, l);
                            if !members.is_empty() && remote_is_removal(lp, &r.paths, tol) {
                                Some((members, tol))
                            } else {
                                None
                            }
                        }
                        None => {
                            push_stale(&mut plan, l.page_id);
                            None
                        }
                    };
                    if let Some((members, tol)) = parts {
                        plan_erase(
                            &mut plan,
                            b.page_id,
                            b.page_index,
                            EraseWhat::Parts { bucket: b.bucket.clone(), prev_hash: b.hash.clone(), members: members.clone(), remote_paths: r.paths.clone(), tol_pt: tol },
                        );
                        plan.keep.push(InkBinding { version: r.version, hash: remote_hash(r), members, ..b.clone() });
                    } else {
                        // moved / resized / added in Zotero (or not yet checkable): the binding stays as it is
                        // (its hash is the local content's), so the remote edit is never uploaded over and
                        // nothing is re-pushed while local stays untouched.
                        plan.keep.push(InkBinding { version: r.version, members: members_of(b, l), ..b.clone() });
                    }
                } else {
                    // Changed in Zotero and here: Grimoire wins (the user's decision of 2026-11-29). The same key
                    // takes the Grimoire strokes, so Zotero never holds two versions of a page's ink.
                    plan.conflicts += 1;
                    if !plan_push(&mut plan, l, &b.key, &r.comment, &r.tags) {
                        plan.keep.push(InkBinding { version: r.version, ..b.clone() });
                    }
                }
            }
            (Some(l), None) => {
                if deleted.contains(b.key.as_str()) {
                    if l.hash == b.hash && !b.members.is_empty() {
                        plan_erase(
                            &mut plan,
                            b.page_id,
                            b.page_index,
                            EraseWhat::Bucket { bucket: b.bucket.clone(), hash: b.hash.clone(), members: b.members.clone() },
                        );
                    } else if l.hash == b.hash {
                        // no recorded members: never erase on a guess, keep the ink and upload it again
                        plan_push(&mut plan, l, "", "", &[]);
                    } else {
                        plan.conflicts += 1;
                        plan_push(&mut plan, l, "", "", &[]);
                    }
                } else {
                    if orphan_of.contains(b.key.as_str()) {
                        // deleted remotely while edited here: keep the local ink
                        plan.conflicts += 1;
                    }
                    // key missing without confirmation: re-upload, never erase
                    plan_push(&mut plan, l, "", "", &[]);
                }
            }
            (None, Some(r)) => {
                // erased here: the annotation goes, even when Zotero edited it meanwhile (Grimoire wins)
                if remote_hash(r) != b.hash {
                    plan.conflicts += 1;
                }
                plan.deleting.push(r.key.clone());
                plan.payload.delete_keys.push(r.key.clone());
            }
            (None, None) => {}
        }
    }
    for l in local {
        if bound.contains(&(l.page_id, l.bucket.as_str())) || deferred.contains(&(l.page_id, bucket_split(&l.bucket).0.to_string())) {
            continue;
        }
        if let Some(s) = state.suppressed.iter().find(|s| s.page_id == l.page_id && s.bucket == l.bucket) {
            if s.hash == l.hash {
                plan.suppressed.push(s.clone());
                continue;
            }
        }
        plan_push(&mut plan, l, "", "", &[]);
    }
    // carried-over suppressions whose bucket is still unchanged were pushed above; avoid duplicates
    let mut seen = HashSet::new();
    plan.suppressed.retain(|s| seen.insert((s.page_id, s.bucket.clone(), s.hash.clone())));

    // Highlights. Without the capability nothing is created, bound highlights stay as they are.
    if !caps.highlights {
        plan.keep_highlights = state.local_highlights.clone();
    } else {
        let mut handled: HashSet<(u32, &str)> = HashSet::new();
        for b in &state.local_highlights {
            let l = local_highlights.iter().find(|l| l.page_id == b.page_id && l.hash == b.hash);
            let r = pulled.highlights.iter().find(|r| r.key == b.key);
            match (l, r) {
                (Some(_), Some(r)) => {
                    handled.insert((b.page_id, b.hash.as_str()));
                    plan.keep_highlights.push(HlBinding { version: r.version, ..b.clone() });
                }
                (Some(l), None) => {
                    handled.insert((b.page_id, b.hash.as_str()));
                    if deleted.contains(b.key.as_str()) {
                        plan_erase(&mut plan, b.page_id, b.page_index, EraseWhat::Highlight(b.hash.clone()));
                    } else {
                        plan_push_highlight(&mut plan, l);
                    }
                }
                (None, Some(r)) => {
                    plan.deleting.push(r.key.clone());
                    plan.payload.delete_keys.push(r.key.clone());
                }
                (None, None) => {}
            }
        }
        for l in local_highlights {
            if handled.contains(&(l.page_id, l.hash.as_str())) {
                continue;
            }
            handled.insert((l.page_id, l.hash.as_str()));
            plan_push_highlight(&mut plan, l);
        }
    }
    plan
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InkSyncSummary {
    pub up: u32,
    pub down: u32,
    pub conflicts: u32,
    pub erased: u32,
    pub offline: bool,
    pub pushed: bool,
}

pub const UP_ARROW: &str = "\u{2191}";
pub const DOWN_ARROW: &str = "\u{2193}";

pub fn summary_toast(s: &InkSyncSummary) -> String {
    if s.offline {
        return "Offline \u{2014} saved locally".to_string();
    }
    if s.up == 0 && s.down == 0 && s.conflicts == 0 && s.erased == 0 {
        return "Zotero: up to date".to_string();
    }
    let mut t = format!("Zotero synced: {UP_ARROW}{} {DOWN_ARROW}{}", s.up, s.down);
    match s.conflicts {
        0 => {}
        1 => t.push_str(" (1 conflict: kept Grimoire's)"),
        n => t.push_str(&format!(" ({n} conflicts: kept Grimoire's)")),
    }
    if s.erased > 0 {
        t.push_str(&format!(", {} erased (deleted in Zotero)", s.erased));
    }
    t
}

pub fn apply_ink_sync(
    state: &InkSyncState,
    pulled: &ZkInkPull,
    plan: &InkPlan,
    result: Option<&ZkUpsertResult>,
    local: &[LocalBucket],
    now_ms: u64,
) -> (InkSyncState, InkSyncSummary) {
    let _ = local;
    let mut next = InkSyncState {
        schema_version: 1,
        attachment_key: if pulled.attachment_key.is_empty() { state.attachment_key.clone() } else { pulled.attachment_key.clone() },
        last_sync_ms: now_ms,
        ..Default::default()
    };
    let mut up = 0;
    let settled = result.is_some() || plan.payload.is_empty();
    if settled {
        next.local = plan.keep.clone();
        next.local_highlights = plan.keep_highlights.clone();
        next.suppressed = plan.suppressed.clone();
        if let Some(res) = result {
            up = res.created + res.updated + res.deleted;
            for row in &res.results {
                let Some(t) = plan.ann_targets.get(row.index as usize) else { continue };
                if !matches!(row.action.as_str(), "created" | "updated" | "unchanged") || row.key.is_empty() {
                    continue;
                }
                match t.kind {
                    AnnKind::Ink => {
                        next.local.retain(|b| !(b.page_id == t.page_id && b.bucket == t.bucket) && b.key != row.key);
                        next.local.push(InkBinding {
                            key: row.key.clone(),
                            page_id: t.page_id,
                            page_index: t.page_index,
                            bucket: t.bucket.clone(),
                            hash: t.hash.clone(),
                            version: row.version,
                            members: t.members.clone(),
                        });
                    }
                    AnnKind::Highlight => {
                        next.local_highlights.retain(|b| !(b.page_id == t.page_id && b.hash == t.hash) && b.key != row.key);
                        next.local_highlights.push(HlBinding {
                            key: row.key.clone(),
                            page_id: t.page_id,
                            page_index: t.page_index,
                            hash: t.hash.clone(),
                            version: row.version,
                        });
                    }
                }
            }
        }
    } else {
        // the upsert failed or was skipped: bindings stay as they were, refreshed from `keep`
        next.local = state
            .local
            .iter()
            .map(|b| plan.keep.iter().find(|k| k.key == b.key).cloned().unwrap_or_else(|| b.clone()))
            .collect();
        next.local_highlights = state
            .local_highlights
            .iter()
            .map(|b| plan.keep_highlights.iter().find(|k| k.key == b.key).cloned().unwrap_or_else(|| b.clone()))
            .collect();
        next.suppressed = state.suppressed.clone();
    }
    // confirmed remote deletions are executed by the caller whatever the upsert did: drop their bindings
    for e in &plan.erase {
        match &e.what {
            EraseWhat::Bucket { bucket: b, .. } => next.local.retain(|x| !(x.page_id == e.page_id && &x.bucket == b)),
            EraseWhat::Parts { .. } => {} // the binding stays, on Zotero's version
            EraseWhat::Highlight(h) => next.local_highlights.retain(|x| !(x.page_id == e.page_id && &x.hash == h)),
        }
    }
    let bound: HashSet<&str> = next.local.iter().map(|b| b.key.as_str()).collect();
    let bound_hl: HashSet<&str> = next.local_highlights.iter().map(|b| b.key.as_str()).collect();
    let deleting: HashSet<&str> = if settled { plan.deleting.iter().map(|k| k.as_str()).collect() } else { HashSet::new() };
    next.remote_ink = pulled
        .ink
        .iter()
        .filter(|r| !bound.contains(r.key.as_str()) && !deleting.contains(r.key.as_str()) && !plan.orphans.contains(&r.key))
        .cloned()
        .collect();
    next.remote_highlights = pulled
        .highlights
        .iter()
        .filter(|r| !bound_hl.contains(r.key.as_str()) && !deleting.contains(r.key.as_str()))
        .cloned()
        .collect();
    next.page_stamps = state.page_stamps.iter().filter(|p| !plan.stale_pages.contains(&p.page_id)).cloned().collect();

    let old_ink: HashMap<&str, u64> = state.remote_ink.iter().map(|r| (r.key.as_str(), r.version)).collect();
    let old_hl: HashMap<&str, u64> = state.remote_highlights.iter().map(|r| (r.key.as_str(), r.version)).collect();
    let down = next.remote_ink.iter().filter(|r| old_ink.get(r.key.as_str()) != Some(&r.version)).count()
        + next.remote_highlights.iter().filter(|r| old_hl.get(r.key.as_str()) != Some(&r.version)).count();
    let summary = InkSyncSummary { up, down: down as u32, conflicts: plan.conflicts, erased: plan.erased, offline: false, pushed: false };
    (next, summary)
}

// ---------------------------------------------------------------------------------------------
// Page mapping
// ---------------------------------------------------------------------------------------------

/// Notebook page index -> 0-based PDF page index. When the number of document-role image papers equals
/// `page_count`, the k-th document page maps to k and every other page to None; otherwise page i maps
/// to Some(i) for i < page_count.
pub fn pdf_page_index_map(papers: &[PaperKind], page_count: u32) -> Vec<Option<u32>> {
    let docs = papers.iter().filter(|p| paper_is_document(**p)).count();
    if docs as u64 == page_count as u64 {
        let mut k = 0u32;
        papers
            .iter()
            .map(|p| {
                if paper_is_document(*p) {
                    k += 1;
                    Some(k - 1)
                } else {
                    None
                }
            })
            .collect()
    } else {
        (0..papers.len()).map(|i| (i < page_count as usize).then_some(i as u32)).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Overlays
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayPrim {
    /// px = px * mul / 255
    Wash { r: [f32; 4], mul: u8 },
    Underline { x0: f32, x1: f32, y: f32, thick: f32, level: u8 },
    /// darken-only (min) blending
    Ink { width_px: f32, level: u8, pts: Vec<(f32, f32)> },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageOverlay {
    pub page_w: i32,
    pub page_h: i32,
    pub prims: Vec<OverlayPrim>,
}

fn color_lum(hex: &str) -> f64 {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    if h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0) as f64;
        (0.299 * c(0) + 0.587 * c(2) + 0.114 * c(4)) / 255.0
    } else {
        0.0
    }
}

fn highlight_mul(color: &str) -> u8 {
    let lum = if color.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())) {
        color_lum(color)
    } else {
        color_lum(ZOTERO_HIGHLIGHTER_COLOR)
    };
    (196.0 + lum * 18.0).round().clamp(196.0, 214.0) as u8
}

pub fn build_page_overlays(
    state: &InkSyncState,
    src: &ZoteroNotebookSource,
    papers: &[PaperKind],
    page_w: i32,
    page_h: i32,
) -> Vec<(u32, PageOverlay)> {
    let map = pdf_page_index_map(papers, src.page_count);
    // paper value -> the PDF pages (None = a page that maps nowhere) it is used for
    let mut uses: BTreeMap<u32, HashSet<Option<u32>>> = BTreeMap::new();
    for (i, p) in papers.iter().enumerate() {
        if paper_is_image(*p) {
            uses.entry(p.0).or_default().insert(map.get(i).copied().flatten());
        }
    }
    let mut out = Vec::new();
    for (paper, set) in uses {
        if set.len() != 1 {
            continue;
        }
        let Some(Some(pi)) = set.into_iter().next() else { continue };
        let Some(geom) = src.pages.iter().find(|g| g.page_index == pi) else { continue };
        let fit = page_fit_for(geom, page_w, page_h);
        let mut prims = Vec::new();
        for h in state.remote_highlights.iter().filter(|h| h.page_index == pi) {
            for r in &h.rects {
                let g = rect_user_to_grimoire(geom, &fit, *r);
                if !g.iter().all(|v| v.is_finite()) {
                    continue;
                }
                if h.kind == "underline" {
                    let hgt = g[3] - g[1];
                    prims.push(OverlayPrim::Underline {
                        x0: g[0] as f32,
                        x1: g[2] as f32,
                        y: g[3] as f32,
                        thick: (0.08 * hgt).max(2.5) as f32,
                        level: 70,
                    });
                } else {
                    prims.push(OverlayPrim::Wash { r: [g[0] as f32, g[1] as f32, g[2] as f32, g[3] as f32], mul: highlight_mul(&h.color) });
                }
            }
        }
        for a in state.remote_ink.iter().filter(|a| a.page_index == pi) {
            let level = (color_lum(&a.color) * 110.0) as u8;
            let width_px = (a.width * fit.scale).max(1.5) as f32;
            for path in &a.paths {
                let pts: Vec<(f32, f32)> = path
                    .chunks_exact(2)
                    .map(|c| user_to_grimoire(geom, &fit, c[0], c[1]))
                    .filter(|p| p.0.is_finite() && p.1.is_finite())
                    .map(|p| (p.0 as f32, p.1 as f32))
                    .collect();
                if !pts.is_empty() {
                    prims.push(OverlayPrim::Ink { width_px, level, pts });
                }
            }
        }
        if !prims.is_empty() {
            out.push((paper, PageOverlay { page_w, page_h, prims }));
        }
    }
    out
}

struct OverlayRegistry {
    nb: String,
    map: HashMap<u32, PageOverlay>,
}

static OVERLAYS: Mutex<Option<OverlayRegistry>> = Mutex::new(None);
static OVERLAY_GEN: AtomicU64 = AtomicU64::new(0);

fn overlays_lock() -> std::sync::MutexGuard<'static, Option<OverlayRegistry>> {
    OVERLAYS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn overlay_set(nb_id: &str, overlays: Vec<(u32, PageOverlay)>) {
    *overlays_lock() = Some(OverlayRegistry { nb: nb_id.to_string(), map: overlays.into_iter().collect() });
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
}

pub fn overlay_clear() {
    *overlays_lock() = None;
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
}

pub fn overlay_generation() -> u64 {
    OVERLAY_GEN.load(Ordering::SeqCst)
}

pub fn overlay_prim_count(nb_id: &str, paper: u32) -> usize {
    overlays_lock().as_ref().filter(|r| r.nb == nb_id).and_then(|r| r.map.get(&paper)).map_or(0, |o| o.prims.len())
}

/// Blend one pixel toward `level` (darken only) by `cov` 0..1.
#[inline]
fn darken(c: &mut Canvas, x: i32, y: i32, level: u8, cov: f32) {
    let i = y as usize * c.stride.max(0) as usize + x as usize;
    if let Some(p) = c.px.get_mut(i) {
        let target = (*p).min(level) as f32;
        let cur = *p as f32;
        *p = (cur + (target - cur) * cov.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8;
    }
}

fn paint_prims(c: &mut Canvas, o: &PageOverlay, eff: Rect) {
    let sx = c.w as f32 / o.page_w.max(1) as f32;
    let sy = c.h as f32 / o.page_h.max(1) as f32;
    let (ex0, ey0, ex1, ey1) = (eff.x, eff.y, eff.x + eff.w, eff.y + eff.h);
    for prim in &o.prims {
        match prim {
            OverlayPrim::Wash { r, mul } => {
                let x0 = ((r[0] * sx).round() as i32).max(ex0);
                let y0 = ((r[1] * sy).round() as i32).max(ey0);
                let x1 = ((r[2] * sx).round() as i32).min(ex1);
                let y1 = ((r[3] * sy).round() as i32).min(ey1);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = y as usize * c.stride.max(0) as usize + x as usize;
                        if let Some(p) = c.px.get_mut(i) {
                            *p = ((*p as u32 * *mul as u32 + 127) / 255) as u8;
                        }
                    }
                }
            }
            OverlayPrim::Underline { x0, x1, y, thick, level } => {
                let (fx0, fx1) = (x0 * sx, x1 * sx);
                let (fy0, fy1) = ((y - thick) * sy, *y * sy);
                let xs = (fx0.floor() as i32).max(ex0);
                let xe = (fx1.ceil() as i32).min(ex1);
                let ys = (fy0.floor() as i32).max(ey0);
                let ye = (fy1.ceil() as i32).min(ey1);
                for py in ys..ye {
                    let cy = ((py + 1) as f32).min(fy1) - (py as f32).max(fy0);
                    for px in xs..xe {
                        let cx = ((px + 1) as f32).min(fx1) - (px as f32).max(fx0);
                        if cx > 0.0 && cy > 0.0 {
                            darken(c, px, py, *level, cx * cy);
                        }
                    }
                }
            }
            OverlayPrim::Ink { width_px, level, pts } => {
                let r = (width_px * sx.min(sy) * 0.5).max(0.5);
                let mut prev: Option<(f32, f32)> = None;
                for &(px, py) in pts {
                    let cur = (px * sx, py * sy);
                    let a = prev.unwrap_or(cur);
                    prev = Some(cur);
                    let xs = ((a.0.min(cur.0) - r - 1.0).floor() as i32).max(ex0);
                    let xe = ((a.0.max(cur.0) + r + 1.0).ceil() as i32).min(ex1);
                    let ys = ((a.1.min(cur.1) - r - 1.0).floor() as i32).max(ey0);
                    let ye = ((a.1.max(cur.1) + r + 1.0).ceil() as i32).min(ey1);
                    if xs >= xe || ys >= ye {
                        continue;
                    }
                    let (dx, dy) = (cur.0 - a.0, cur.1 - a.1);
                    let l2 = dx * dx + dy * dy;
                    for y in ys..ye {
                        for x in xs..xe {
                            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                            let t = if l2 > 1e-9 { (((fx - a.0) * dx + (fy - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                            let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
                            let d = ((fx - qx).powi(2) + (fy - qy).powi(2)).sqrt();
                            let cov = r + 0.5 - d;
                            if cov > 0.0 {
                                darken(c, x, y, *level, cov);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Paint the registered overlay for (nb, paper) into `c`, clipped to `region` and `c.clip`. A no-op
/// (one lock and one lookup) when nothing is registered for it.
pub fn overlay_paint(c: &mut Canvas, nb: &str, paper: PaperKind, region: Rect) {
    let guard = overlays_lock();
    let Some(reg) = guard.as_ref() else { return };
    if reg.nb != nb {
        return;
    }
    let Some(o) = reg.map.get(&paper.0) else { return };
    let eff = rect_intersect(rect_intersect(region, c.clip), Rect { x: 0, y: 0, w: c.w, h: c.h });
    if rect_is_empty(eff) || o.page_w <= 0 || o.page_h <= 0 {
        return;
    }
    paint_prims(c, o, eff);
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::{canvas_init, paper_image, PenSample, TOOL_ERASER, TOOL_PENCIL};

    fn geom(w: f64, h: f64, rot: i32, m: [f64; 6], crop: [f64; 4]) -> ZkPdfPageGeometry {
        ZkPdfPageGeometry { page_index: 0, width_pt: w, height_pt: h, rotation: rot, page_label: "1".into(), crop_box: crop, user_to_page: m }
    }

    fn all_geoms() -> Vec<(&'static str, ZkPdfPageGeometry)> {
        let (a4w, a4h) = (595.28, 841.89);
        vec![
            ("a4", geom(a4w, a4h, 0, [1.0, 0.0, 0.0, -1.0, 0.0, a4h], [0.0, 0.0, a4w, a4h])),
            ("letter-landscape", geom(792.0, 612.0, 0, [1.0, 0.0, 0.0, -1.0, 0.0, 612.0], [0.0, 0.0, 792.0, 612.0])),
            ("rot90", geom(792.0, 612.0, 90, [0.0, 1.0, 1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 612.0, 792.0])),
            ("rot180", geom(612.0, 792.0, 180, [-1.0, 0.0, 0.0, 1.0, 612.0, 0.0], [0.0, 0.0, 612.0, 792.0])),
            ("rot270", geom(792.0, 612.0, 270, [0.0, -1.0, -1.0, 0.0, 792.0, 612.0], [0.0, 0.0, 612.0, 792.0])),
            ("cropped", geom(400.0, 500.0, 0, [1.0, 0.0, 0.0, -1.0, -50.0, 600.0], [50.0, 100.0, 450.0, 600.0])),
        ]
    }

    #[test]
    fn rotation_matrices_map_corners() {
        // 612x792 page, /Rotate 90: user bottom-right (612,0) lands at display bottom-left (0,612)
        let g = &all_geoms()[2].1;
        assert_eq!(g.user_to_display(612.0, 0.0), (0.0, 612.0));
        assert_eq!(g.user_to_display(0.0, 0.0), (0.0, 0.0));
        // 180: user bottom-left -> display top-right; top-left -> bottom-right
        let g = &all_geoms()[3].1;
        assert_eq!(g.user_to_display(0.0, 0.0), (612.0, 0.0));
        assert_eq!(g.user_to_display(0.0, 792.0), (612.0, 792.0));
        // 270: user bottom-left -> display bottom-right (792,612); top-left -> bottom-left (0,612)
        let g = &all_geoms()[4].1;
        assert_eq!(g.user_to_display(0.0, 0.0), (792.0, 612.0));
        assert_eq!(g.user_to_display(0.0, 792.0), (0.0, 612.0));
        // crop origin: the crop's bottom-left is the display bottom-left
        let g = &all_geoms()[5].1;
        assert_eq!(g.user_to_display(50.0, 100.0), (0.0, 500.0));
        assert_eq!(g.user_to_display(450.0, 600.0), (400.0, 0.0));
    }

    #[test]
    fn roundtrip_px_user_px() {
        for (name, g) in all_geoms() {
            let (pw, ph) = (1860, 2480);
            let fit = page_fit_for(&g, pw, ph);
            for &(x, y) in &[(300.0, 400.0), (1000.5, 1500.25), (fit.ox + 10.0, fit.oy + 10.0), (1500.0, 2000.0)] {
                let (ux, uy) = grimoire_to_user(&g, &fit, x, y).unwrap();
                let (ux, uy) = (round2(ux).unwrap(), round2(uy).unwrap());
                let (bx, by) = user_to_grimoire(&g, &fit, ux, uy);
                assert!((bx - x).abs() < 0.5 && (by - y).abs() < 0.5, "{name}: ({x},{y}) -> ({bx},{by})");
            }
        }
    }

    #[test]
    fn round2_edges() {
        assert_eq!(round2(-0.0).unwrap().to_bits(), 0.0f64.to_bits());
        assert_eq!(round2(-0.001).unwrap().to_bits(), 0.0f64.to_bits());
        assert_eq!(round2(f64::NAN), None);
        assert_eq!(round2(f64::INFINITY), None);
        assert_eq!(round2(1.005 + 0.2349), Some(1.24));
    }

    #[test]
    fn rdp_endpoints_and_reduction() {
        let line: Vec<(f64, f64)> = (0..=200).map(|i| (i as f64, 2.0 * i as f64)).collect();
        let s = rdp_simplify(&line, RDP_EPS_PT);
        assert_eq!(s, vec![(0.0, 0.0), (200.0, 400.0)]);
        let bent = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        let s = rdp_simplify(&bent, 0.4);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0], bent[0]);
        assert_eq!(*s.last().unwrap(), bent[2]);
        assert_eq!(rdp_simplify(&[(1.0, 1.0)], 0.4).len(), 1);
    }

    #[test]
    fn width_clamp() {
        let fit = PageFit { scale: 3.0, ox: 0.0, oy: 0.0 };
        assert_eq!(width_px_to_pt(0.1, &fit), 0.5);
        assert_eq!(width_px_to_pt(1e6, &fit), 200.0);
        assert_eq!(width_px_to_pt(3.75, &fit), 1.25);
        let p = ToolParams { size_min_mm: 0.5, size_max_mm: 1.5, ..Default::default() };
        assert!((stroke_width_px(&p, 254.0) - 10.0).abs() < 1e-9);
    }

    fn stroke(tool: crate::prelude::ToolKind, pts: &[(f32, f32)]) -> Box<Stroke> {
        let p = ToolParams { size_min_mm: 0.4, size_max_mm: 0.4, ..Default::default() };
        let mut s = crate::prelude::stroke_new(tool, &p, 0);
        for &(x, y) in pts {
            s.pts.push(PenSample { x, y, pressure: 0.5, ..Default::default() });
        }
        s
    }

    #[test]
    fn new_pens_of_2_4_export_as_zotero_can_show_them() {
        use crate::prelude::{TOOL_BALLPOINT, TOOL_SHADER, TOOL_SPRAY};
        let line = [(10.0, 10.0), (40.0, 12.0)];
        assert!(stroke_exportable(&stroke(TOOL_BALLPOINT, &line)));
        // pixel art's cell strokes (the ballpoint's cells tip) and the Spray stay on the Kindle
        let mut cells = stroke(TOOL_BALLPOINT, &line);
        cells.ext[2] = (cells.ext[2] & 0xF0) | crate::brush::TIP_BALLPOINT_CELLS;
        assert!(!stroke_exportable(&cells));
        assert!(!stroke_exportable(&stroke(TOOL_SPRAY, &line)));
        // the Shader goes as light gray ink, not black
        let shader = stroke(TOOL_SHADER, &line);
        assert!(stroke_exportable(&shader));
        assert_eq!(stroke_color_hex(&shader), ZOTERO_SHADER_COLOR);
        assert_eq!(stroke_color_hex(&stroke(TOOL_BALLPOINT, &line)), BLACK);
    }

    fn a4() -> ZkPdfPageGeometry {
        all_geoms().remove(0).1
    }

    #[test]
    fn buckets_exclude_erase_and_floor() {
        let mut page = crate::prelude::page_new(1860, 2480, PaperKind(0));
        page.strokes.push(stroke(TOOL_PENCIL, &[(300.0, 300.0), (400.0, 300.0)]));
        page.strokes.push(stroke(TOOL_PENCIL, &[(300.0, 500.0), (400.0, 500.0)]));
        page.strokes.push(stroke(TOOL_ERASER, &[(310.0, 300.0), (320.0, 300.0)]));
        page.strokes.push(stroke(TOOL_ERASER, &[(-6000.0, -6000.0)]));
        page.strokes.push(stroke(TOOL_HIGHLIGHTER, &[(300.0, 700.0), (500.0, 700.0)]));
        let b = page_local_buckets(&page, 7, 3, &a4(), 300.0);
        // two pencil lines 200 px apart are two clusters; the highlighter is a highlight, never an ink bucket
        assert_eq!(b.len(), 2);
        assert!(b.windows(2).all(|w| w[0].bucket < w[1].bucket));
        let black = b.iter().find(|x| x.color == "#000000").unwrap();
        assert!(b.iter().map(|x| x.paths.as_ref().unwrap().len()).sum::<usize>() >= 2 && !black.paths.as_ref().unwrap().is_empty());
        assert_eq!(black.page_id, 7);
        assert_eq!(black.page_index, 3);
        assert_eq!(black.hash.len(), 16);
        assert!(black.bucket.starts_with("#000000|"));
        assert!(b.iter().all(|x| x.color != ZOTERO_HIGHLIGHTER_COLOR));
        assert_eq!(page_local_highlights(&page, 7, 3, &a4(), 300.0).len(), 1);
        // deterministic
        assert_eq!(b, page_local_buckets(&page, 7, 3, &a4(), 300.0));
    }

    #[test]
    fn single_point_stroke_is_two_points() {
        let mut page = crate::prelude::page_new(1860, 2480, PaperKind(0));
        page.strokes.push(stroke(TOOL_PENCIL, &[(500.0, 500.0)]));
        let b = page_local_buckets(&page, 1, 0, &a4(), 300.0);
        let p = &b[0].paths.as_ref().unwrap()[0];
        assert_eq!(p.len(), 4);
        assert_eq!(p[0], p[2]);
        assert_eq!(p[1], p[3]);
    }

    const PULL: &str = r##"{
  "schema_version": 1, "attachment_key": "EFGH5678", "synced": true,
  "ink": [
    {"key": "K9M2P4Q7", "version": 42, "pageIndex": 0, "paths": [[100.5, 700.25, 120.0, 695.5]], "width": 2.0,
     "color": "#000000", "comment": "", "tags": [], "sortIndex": "00000|000000|00091", "pageLabel": "1",
     "dirty": false, "conflict": false, "dateModified": "2026-11-24T05:00:00Z"},
    {"key": "bad", "version": 1, "pageIndex": 0, "paths": [[1,2]], "width": 1},
    {"key": "ODDPATH1", "version": 1, "pageIndex": 0, "paths": [[1,2,3]], "width": 1}
  ],
  "highlights": [
    {"key": "HL123456", "version": 12, "type": "highlight", "pageIndex": 0, "pageLabel": "1",
     "sortIndex": "x", "color": "#ffd400", "text": "Normal science...", "comment": "", "tags": ["epistemology"],
     "rects": [[72.0, 500.0, 300.0, 514.0]]},
    {"key": "NOTE1234", "version": 1, "type": "note", "pageIndex": 0, "rects": [[1,2,3,4]]}
  ],
  "other_counts": {"note": 0, "image": 2, "text": 0}
}"##;

    #[test]
    fn parse_pull_sample() {
        let p = parse_ink_pull(PULL.as_bytes()).unwrap();
        assert_eq!(p.attachment_key, "EFGH5678");
        assert!(p.synced);
        assert_eq!(p.ink.len(), 1, "malformed entries skipped");
        let a = &p.ink[0];
        assert_eq!((a.key.as_str(), a.version, a.page_index, a.width), ("K9M2P4Q7", 42, 0, 2.0));
        assert_eq!(a.paths, vec![vec![100.5, 700.25, 120.0, 695.5]]);
        assert_eq!(a.sort_index, "00000|000000|00091");
        assert_eq!(p.highlights.len(), 1);
        assert_eq!(p.highlights[0].rects, vec![[72.0, 500.0, 300.0, 514.0]]);
        assert_eq!(p.highlights[0].kind, "highlight");
        assert_eq!(p.other_counts, vec![("note".to_string(), 0), ("image".to_string(), 2), ("text".to_string(), 0)]);
        assert!(parse_ink_pull(br#"{"schema_version":2,"attachment_key":"EFGH5678"}"#).is_err());
        assert!(parse_ink_pull(b"nope").is_err());
    }

    #[test]
    fn upsert_payload_and_result() {
        let p = ZkUpsertPayload {
            annotations: vec![ZkUpsertAnnotation {
                key: String::new(),
                page_index: 2,
                width: 1.25,
                color: "#000000".into(),
                comment: "a \"q\"\n\\".into(),
                tags: vec!["t1".into()],
                page_label: String::new(),
                sort_index: String::new(),
                paths: vec![vec![1.0, 2.5, -0.0, 4.0]],
                ..Default::default()
            }],
            delete_keys: vec!["ABCD1234".into()],
        };
        assert!(!p.is_empty());
        let s = serialize_upsert_payload(&p).unwrap();
        let (toks, _) = crate::zotero_bridge::parse_json(s.as_bytes()).expect("valid json");
        assert_eq!(toks[0].type_, JsonType::Object);
        assert!(s.contains("\"comment\":\"a \\\"q\\\"\\n\\\\\""));
        assert!(s.contains("\"paths\":[[1.0,2.5,0.0,4.0]]"));
        assert!(!s.contains("pageLabel") && !s.contains("sortIndex"));
        assert!(s.contains("\"delete_keys\":[\"ABCD1234\"]"));
        let mut bad = p.clone();
        bad.annotations[0].width = f64::NAN;
        assert!(serialize_upsert_payload(&bad).is_err());
        assert!(ZkUpsertPayload::default().is_empty());

        let r = parse_upsert_result(
            br#"{"schema_version":1,"attachment_key":"EFGH5678","created":1,"updated":0,"deleted":1,"unchanged":0,
            "results":[{"index":0,"key":"K9M2P4Q7","action":"created","version":0,"dirty":true},
                       {"key":"ABCD1234","action":"deleted","version":3,"dirty":true}]}"#,
        )
        .unwrap();
        assert_eq!((r.created, r.deleted), (1, 1));
        assert_eq!(r.results.len(), 2);
        assert_eq!(r.results[0], ZkUpsertResultRow { index: 0, key: "K9M2P4Q7".into(), action: "created".into(), version: 0, dirty: true });
        assert_eq!(r.results[1].index, u32::MAX);
    }

    fn lb(pid: u32, bucket: &str, paths: Option<Vec<Vec<f64>>>, hash: &str) -> LocalBucket {
        LocalBucket { page_id: pid, page_index: pid, bucket: bucket.into(), width: 1.25, color: "#000000".into(), paths, hash: hash.into(), members: vec![format!("s{pid}")], legacy_hash: None }
    }

    fn remote_for(key: &str, l: &LocalBucket, paths: Vec<Vec<f64>>, version: u64) -> ZkInkAnnotation {
        ZkInkAnnotation { key: key.into(), version, page_index: l.page_index, paths, width: l.width, color: l.color.clone(), ..Default::default() }
    }

    fn pthz(v: f64) -> Vec<Vec<f64>> {
        vec![vec![v, v, v + 10.0, v + 10.0]]
    }

    fn bucket_of(pid: u32, v: f64) -> LocalBucket {
        let paths = pthz(v);
        let mut l = lb(pid, "#000000|1.25", Some(paths.clone()), "");
        l.hash = canonical_hash(l.page_index, l.width, &l.color, &paths);
        l
    }

    fn bind_for(key: &str, l: &LocalBucket) -> InkBinding {
        InkBinding { key: key.into(), page_id: l.page_id, page_index: l.page_index, bucket: l.bucket.clone(), hash: l.hash.clone(), version: 1, members: l.members.clone() }
    }

    fn st(bindings: Vec<InkBinding>) -> InkSyncState {
        InkSyncState { schema_version: 1, attachment_key: "EFGH5678".into(), local: bindings, ..Default::default() }
    }

    fn pull(ink: Vec<ZkInkAnnotation>) -> ZkInkPull {
        ZkInkPull { attachment_key: "EFGH5678".into(), synced: true, ink, ..Default::default() }
    }

    #[test]
    fn plan_case1_unchanged_and_update() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let r = remote_for("KEYAAAAA", &l, pthz(100.0), 5);
        let plan = plan3(&st(vec![b.clone()]), &pull(vec![r.clone()]), &[l.clone()]);
        assert!(plan.payload.is_empty());
        assert_eq!(plan.keep.len(), 1);
        assert_eq!(plan.keep[0].version, 5);
        // local edited: update the SAME key, carrying remote comment/tags
        let l2 = bucket_of(1, 200.0);
        let mut r2 = r.clone();
        r2.comment = "keep me".into();
        r2.tags = vec!["x".into()];
        let plan = plan3(&st(vec![b.clone()]), &pull(vec![r2]), &[l2.clone()]);
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "KEYAAAAA");
        assert_eq!(plan.payload.annotations[0].comment, "keep me");
        assert_eq!(plan.payload.annotations[0].tags, vec!["x".to_string()]);
        assert_eq!(plan.ann_targets[0], AnnTarget { page_id: 1, bucket: l2.bucket.clone(), hash: l2.hash.clone(), page_index: 1, kind: AnnKind::Ink, members: l2.members.clone() });
        assert!(plan.keep.is_empty());
        // needs paths but cached -> stale
        let mut cached = l2.clone();
        cached.paths = None;
        let plan = plan3(&st(vec![b]), &pull(vec![r]), &[cached]);
        assert_eq!(plan.stale_pages, vec![1]);
        assert!(plan.payload.is_empty());
        assert_eq!(plan.keep.len(), 1);
    }

    #[test]
    fn plan_case2_remote_edit_and_conflict() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let edited = remote_for("KEYAAAAA", &l, pthz(150.0), 9);
        // local unchanged: remote wins silently, nothing pushed, no conflict
        let plan = plan3(&st(vec![b.clone()]), &pull(vec![edited.clone()]), &[l.clone()]);
        assert!(plan.payload.is_empty());
        assert_eq!(plan.conflicts, 0);
        assert_eq!(plan.keep[0].version, 9);
        // both changed: conflict, Grimoire wins on the same key, nothing preserved
        let l2 = bucket_of(1, 300.0);
        let plan = plan3(&st(vec![b]), &pull(vec![edited]), &[l2]);
        assert_eq!(plan.conflicts, 1);
        assert!(plan.preserved_remote.is_empty());
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "KEYAAAAA");
        assert!(plan.keep.is_empty());
    }

    #[test]
    fn plan_case3_remote_deleted_and_suppressed() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let plan = plan3(&st(vec![b.clone()]), &pull(vec![]), &[l.clone()]);
        // key missing without confirmation: re-created fresh, never suppressed
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "");
        assert!(plan.suppressed.is_empty() && plan.keep.is_empty() && plan.erase.is_empty());
        // local changed + remote gone -> fresh create
        let l2 = bucket_of(1, 200.0);
        let plan = plan3(&st(vec![b]), &pull(vec![]), &[l2]);
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "");
        // a suppressed unchanged bucket is not resurrected; a changed one is created and the entry dropped
        let mut s = st(vec![]);
        s.suppressed = vec![InkSuppressed { page_id: 1, bucket: l.bucket.clone(), hash: l.hash.clone() }];
        let plan = plan3(&s, &pull(vec![]), &[l.clone()]);
        assert!(plan.payload.is_empty());
        assert_eq!(plan.suppressed.len(), 1);
        let plan = plan3(&s, &pull(vec![]), &[bucket_of(1, 400.0)]);
        assert_eq!(plan.payload.annotations.len(), 1);
        assert!(plan.suppressed.is_empty());
    }

    #[test]
    fn plan_case4_local_gone() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let r = remote_for("KEYAAAAA", &l, pthz(100.0), 5);
        let plan = plan3(&st(vec![b.clone()]), &pull(vec![r]), &[]);
        assert_eq!(plan.deleting, vec!["KEYAAAAA".to_string()]);
        assert_eq!(plan.payload.delete_keys, vec!["KEYAAAAA".to_string()]);
        // edited in Zotero, erased here: Grimoire wins, the annotation goes (a conflict)
        let edited = remote_for("KEYAAAAA", &l, pthz(150.0), 9);
        let plan = plan3(&st(vec![b.clone()]), &pull(vec![edited]), &[]);
        assert_eq!(plan.payload.delete_keys, vec!["KEYAAAAA".to_string()]);
        assert!(plan.preserved_remote.is_empty());
        assert_eq!(plan.conflicts, 1);
        let plan = plan3(&st(vec![b]), &pull(vec![]), &[]);
        assert!(plan.payload.is_empty() && plan.keep.is_empty() && plan.deleting.is_empty());
    }

    fn plan3(s: &InkSyncState, p: &ZkInkPull, l: &[LocalBucket]) -> InkPlan {
        plan_ink_sync(s, p, l, &[], SyncCaps::default())
    }

    fn created_result(key: &str) -> ZkUpsertResult {
        ZkUpsertResult {
            attachment_key: "EFGH5678".into(),
            created: 1,
            results: vec![ZkUpsertResultRow { index: 0, key: key.into(), action: "created".into(), version: 0, dirty: true }],
            ..Default::default()
        }
    }

    #[test]
    fn apply_create_rebind_unchanged_delete() {
        let l = bucket_of(1, 100.0);
        // create
        let s0 = st(vec![]);
        let p0 = pull(vec![]);
        let plan = plan3(&s0, &p0, &[l.clone()]);
        assert_eq!(plan.payload.annotations.len(), 1);
        let (s1, sum) = apply_ink_sync(&s0, &p0, &plan, Some(&created_result("KEYAAAAA")), &[l.clone()], 1000);
        assert_eq!(sum.up, 1);
        assert_eq!(s1.local, vec![InkBinding { key: "KEYAAAAA".into(), page_id: 1, page_index: 1, bucket: l.bucket.clone(), hash: l.hash.clone(), version: 0, members: l.members.clone() }]);
        assert_eq!(s1.last_sync_ms, 1000);
        // rebind: the pull now returns our own annotation (same content, new version): nothing to push, not "down"
        let r = remote_for("KEYAAAAA", &l, l.paths.clone().unwrap(), 11);
        let p1 = pull(vec![r.clone()]);
        let plan = plan3(&s1, &p1, &[l.clone()]);
        assert!(plan.payload.is_empty());
        let (s2, sum) = apply_ink_sync(&s1, &p1, &plan, None, &[l.clone()], 2000);
        assert_eq!((sum.up, sum.down, sum.conflicts), (0, 0, 0));
        assert_eq!(s2.local[0].version, 11);
        assert!(s2.remote_ink.is_empty(), "own annotation is not a remote overlay");
        // unchanged idempotency
        let plan = plan3(&s2, &p1, &[l.clone()]);
        let (s3, sum) = apply_ink_sync(&s2, &p1, &plan, None, &[l.clone()], 3000);
        assert!(plan.payload.is_empty());
        assert_eq!(s3.local, s2.local);
        assert_eq!(sum, InkSyncSummary::default());
        assert_eq!(summary_toast(&sum), "Zotero: up to date");
        // delete: bucket erased locally
        let plan = plan3(&s3, &p1, &[]);
        assert_eq!(plan.payload.delete_keys.len(), 1);
        let res = ZkUpsertResult {
            deleted: 1,
            results: vec![ZkUpsertResultRow { index: u32::MAX, key: "KEYAAAAA".into(), action: "deleted".into(), version: 12, dirty: true }],
            ..Default::default()
        };
        let (s4, sum) = apply_ink_sync(&s3, &p1, &plan, Some(&res), &[], 4000);
        assert!(s4.local.is_empty());
        assert!(s4.remote_ink.is_empty());
        assert_eq!(sum.up, 1);
        // failed upsert keeps bindings and remote
        let (s5, _) = apply_ink_sync(&s3, &p1, &plan, None, &[], 5000);
        assert_eq!(s5.local, s3.local);
    }

    #[test]
    fn apply_down_count_and_stamps() {
        let mut s0 = st(vec![]);
        s0.page_stamps = vec![PageStamp { page_id: 1, ..Default::default() }, PageStamp { page_id: 2, ..Default::default() }];
        let mut p = pull(vec![remote_for("REMOTE01", &bucket_of(0, 1.0), pthz(1.0), 3)]);
        p.highlights = vec![ZkHighlight { key: "HL123456".into(), version: 1, kind: "highlight".into(), page_index: 0, color: "#ffd400".into(), rects: vec![[0.0, 0.0, 1.0, 1.0]] }];
        let mut cached = bucket_of(1, 100.0);
        cached.paths = None;
        let plan = plan3(&s0, &p, &[cached.clone()]);
        assert_eq!(plan.stale_pages, vec![1]);
        let (s1, sum) = apply_ink_sync(&s0, &p, &plan, None, &[cached], 10);
        assert_eq!(sum.down, 2);
        assert_eq!(s1.page_stamps.len(), 1);
        assert_eq!(s1.page_stamps[0].page_id, 2);
        assert_eq!(s1.remote_ink.len(), 1);
        let plan = plan3(&s1, &p, &[]);
        let (_, sum) = apply_ink_sync(&s1, &p, &plan, None, &[], 20);
        assert_eq!(sum.down, 0);
    }

    #[test]
    fn toast_strings() {
        assert_eq!(summary_toast(&InkSyncSummary { offline: true, up: 3, ..Default::default() }), "Offline \u{2014} saved locally");
        assert_eq!(summary_toast(&InkSyncSummary { up: 1, down: 2, ..Default::default() }), "Zotero synced: \u{2191}1 \u{2193}2");
        assert!(summary_toast(&InkSyncSummary { up: 1, conflicts: 1, ..Default::default() }).ends_with("(1 conflict: kept Grimoire's)"));
        assert!(summary_toast(&InkSyncSummary { up: 1, conflicts: 2, ..Default::default() }).ends_with("(2 conflicts: kept Grimoire's)"));
    }

    #[test]
    fn sidecar_roundtrip() {
        let s = InkSyncState {
            schema_version: 1,
            attachment_key: "EFGH5678".into(),
            last_sync_ms: 1_732_350_000_123,
            local: vec![InkBinding { key: "KEYAAAAA".into(), page_id: 3, page_index: 2, bucket: "#000000|1.25".into(), hash: "00ff00ff00ff00ff".into(), version: 7, members: vec!["0123456789abcdef".into(), "fedcba9876543210".into()] }],
            local_highlights: vec![HlBinding { key: "HLKEY001".into(), page_id: 3, page_index: 2, hash: "1122334455667788".into(), version: 4 }],
            suppressed: vec![InkSuppressed { page_id: 4, bucket: "#ffd400|8.00".into(), hash: "abcdabcdabcdabcd".into() }],
            page_stamps: vec![PageStamp {
                page_id: 3,
                stamp: "12|34".into(),
                buckets: vec![("#000000|1.25|c1".into(), "00ff00ff00ff00ff".into(), 2, 1.25, "#000000".into())],
                members: vec![vec!["0123456789abcdef".into()]],
                highlights: vec![("1122334455667788".into(), 2)],
            }],
            remote_ink: vec![ZkInkAnnotation {
                key: "REMOTE01".into(),
                version: 9,
                page_index: 1,
                paths: vec![vec![1.5, 2.5, 3.5, 4.5]],
                width: 2.0,
                color: "#112233".into(),
                comment: "c\"x\n".into(),
                tags: vec!["a".into(), "b".into()],
                sort_index: "00000|000000|00001".into(),
                page_label: "ii".into(),
                dirty: true,
                conflict: true,
                conflict_of: "OLDKEY01".into(),
                local_only: true,
            }],
            remote_highlights: vec![ZkHighlight { key: "HL123456".into(), version: 2, kind: "underline".into(), page_index: 0, color: "#ffd400".into(), rects: vec![[1.0, 2.0, 3.0, 4.0]] }],
        };
        let json = serialize_ink_sync_state(&s).unwrap();
        assert_eq!(parse_ink_sync_state(json.as_bytes()), Some(s.clone()));
        assert_eq!(local_buckets_from_stamp(&s.page_stamps[0]).len(), 1);
        assert!(local_buckets_from_stamp(&s.page_stamps[0])[0].paths.is_none());
        assert!(parse_ink_sync_state(b"{}").is_none());
        assert!(parse_ink_sync_state(b"garbage").is_none());
    }

    #[test]
    fn page_map_modes() {
        let doc = |i| paper_image(crate::prelude::PAPER_ROLE_DOCUMENT, i);
        let other = paper_image(0, 99);
        let plain = PaperKind(0);
        // document-role count == page_count: k-th doc page -> k, others None
        let papers = [plain, doc(1), other, doc(2), doc(3)];
        assert_eq!(pdf_page_index_map(&papers, 3), vec![None, Some(0), None, Some(1), Some(2)]);
        // mismatch: index mapping for i < page_count
        assert_eq!(pdf_page_index_map(&papers, 4), vec![Some(0), Some(1), Some(2), Some(3), None]);
        assert_eq!(pdf_page_index_map(&[], 2), Vec::<Option<u32>>::new());
    }

    fn src_with(pages: u32) -> ZoteroNotebookSource {
        let g = a4();
        ZoteroNotebookSource {
            page_count: pages,
            pages: (0..pages).map(|i| ZkPdfPageGeometry { page_index: i, ..g.clone() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn overlays_build_and_ambiguity() {
        let doc = |i| paper_image(crate::prelude::PAPER_ROLE_DOCUMENT, i);
        let mut s = st(vec![]);
        s.remote_highlights = vec![
            ZkHighlight { key: "HL000001".into(), version: 1, kind: "highlight".into(), page_index: 0, color: "#ffd400".into(), rects: vec![[72.0, 500.0, 300.0, 514.0]] },
            ZkHighlight { key: "HL000002".into(), version: 1, kind: "underline".into(), page_index: 1, color: "#ffd400".into(), rects: vec![[72.0, 500.0, 300.0, 514.0]] },
        ];
        s.remote_ink = vec![remote_for("REMOTE01", &bucket_of(0, 1.0), vec![vec![100.0, 700.0, 150.0, 650.0]], 1)];
        let src = src_with(2);
        let ov = build_page_overlays(&s, &src, &[doc(5), doc(6)], 1860, 2480);
        assert_eq!(ov.len(), 2);
        let p0 = &ov.iter().find(|(p, _)| *p == doc(5).0).unwrap().1;
        assert!(matches!(p0.prims[0], OverlayPrim::Wash { .. }));
        assert!(matches!(p0.prims[1], OverlayPrim::Ink { .. }), "highlights first, then ink");
        let p1 = &ov.iter().find(|(p, _)| *p == doc(6).0).unwrap().1;
        assert!(matches!(p1.prims[0], OverlayPrim::Underline { .. }));
        // the same paper on two pages mapping to different PDF pages is skipped
        let ov = build_page_overlays(&s, &src, &[doc(5), doc(5)], 1860, 2480);
        assert!(ov.is_empty());
        // pages without prims are omitted
        let ov = build_page_overlays(&InkSyncState::default(), &src, &[doc(5), doc(6)], 1860, 2480);
        assert!(ov.is_empty());
    }

    #[test]
    fn overlay_paint_region_and_noop() {
        // registry is global: keep every assertion about it inside this one test
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, 100, 100), 0);
        let region = Rect { x: 0, y: 0, w: 100, h: 100 };
        overlay_clear();
        let g0 = overlay_generation();
        overlay_paint(&mut c, "nb1", PaperKind(42), region);
        assert!(c.px.iter().all(|&p| p == 255), "no-op when unregistered");
        let ov = PageOverlay {
            page_w: 100,
            page_h: 100,
            prims: vec![
                OverlayPrim::Wash { r: [20.0, 20.0, 60.0, 40.0], mul: 200 },
                OverlayPrim::Ink { width_px: 4.0, level: 0, pts: vec![(10.0, 80.0), (90.0, 80.0)] },
            ],
        };
        overlay_set("nb1", vec![(42, ov)]);
        assert!(overlay_generation() > g0);
        assert_eq!(overlay_prim_count("nb1", 42), 2);
        assert_eq!(overlay_prim_count("other", 42), 0);
        overlay_paint(&mut c, "other", PaperKind(42), region);
        assert!(c.px.iter().all(|&p| p == 255), "wrong notebook is a no-op");
        // only the washed rect (and the ink) change, restricted to the region
        overlay_paint(&mut c, "nb1", PaperKind(42), Rect { x: 0, y: 0, w: 100, h: 50 });
        fn at(c: &Canvas, x: usize, y: usize) -> u8 {
            c.px[y * 100 + x]
        }
        assert_eq!(at(&c, 30, 30), (255u32 * 200 / 255) as u8);
        assert_eq!(at(&c, 10, 30), 255);
        assert_eq!(at(&c, 60, 30), 255);
        assert_eq!(at(&c, 30, 45), 255);
        assert_eq!(at(&c, 50, 80), 255, "ink outside the region untouched");
        overlay_paint(&mut c, "nb1", PaperKind(42), region);
        assert!(at(&c, 50, 80) < 10, "ink darkens inside the region");
        assert_eq!(at(&c, 50, 90), 255);
        // Wash is multiplicative: painting twice darkens, never lightens
        let before = at(&c, 30, 30);
        overlay_paint(&mut c, "nb1", PaperKind(42), region);
        assert!(at(&c, 30, 30) <= before);
        overlay_clear();
        assert_eq!(overlay_prim_count("nb1", 42), 0);
    }

    // ---- visible ink / highlight rects ----

    fn poly(tool: crate::prelude::ToolKind, pts: &[(f32, f32)], size_mm: f32, seed: u32) -> Box<Stroke> {
        let mut prm = ToolParams::default();
        crate::prelude::tool_params_default(tool, &mut prm);
        prm.size_min_mm = size_mm;
        prm.size_max_mm = size_mm;
        let mut s = crate::prelude::stroke_new(tool, &prm, seed);
        let mut k = 0;
        for w in pts.windows(2) {
            for j in 0..16 {
                let f = j as f32 / 16.0;
                let pt = PenSample { x: w[0].0 + (w[1].0 - w[0].0) * f, y: w[0].1 + (w[1].1 - w[0].1) * f, pressure: 0.8, t_ms: k * 8, ..Default::default() };
                crate::prelude::stroke_append(&mut s, &pt, 300.0);
                k += 1;
            }
        }
        if let Some(l) = pts.last() {
            crate::prelude::stroke_append(&mut s, &PenSample { x: l.0, y: l.1, pressure: 0.8, t_ms: k * 8, ..Default::default() }, 300.0);
        }
        s
    }

    fn eraser(pts: &[(f32, f32)], size_mm: f32) -> Box<Stroke> {
        poly(TOOL_ERASER, pts, size_mm, crate::prelude::erase_seed(TOOL_ERASER, 3))
    }

    fn blank() -> Box<Page> {
        crate::prelude::page_new(1860, 2480, PaperKind(0))
    }

    #[test]
    fn visible_runs_split_omit_and_whole() {
        let line = [(300.0, 400.0), (900.0, 400.0)];
        let mut p = blank();
        crate::prelude::page_add(&mut p, poly(crate::prelude::TOOL_BALLPOINT, &line, 0.6, 1));
        let whole = page_local_buckets(&p, 1, 0, &a4(), 300.0);
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0].paths.as_ref().unwrap().len(), 1);
        // a cut across the middle splits it in two paths of one bucket
        crate::prelude::page_add(&mut p, eraser(&[(600.0, 300.0), (600.0, 500.0)], 3.0));
        let split = page_local_buckets(&p, 1, 0, &a4(), 300.0);
        assert_eq!(split.len(), 1);
        assert_eq!(split[0].paths.as_ref().unwrap().len(), 2);
        assert_ne!(split[0].hash, whole[0].hash);
        // erased wholly: no bucket at all
        crate::prelude::page_add(&mut p, eraser(&[(250.0, 400.0), (950.0, 400.0)], 5.0));
        assert!(page_local_buckets(&p, 1, 0, &a4(), 300.0).is_empty());
    }

    /// Every stroke point lies in one of the highlight's rects (seen on the page).
    fn rects_cover(g: &ZkPdfPageGeometry, page: &Page, rects: &[[f64; 4]], pts: &[(f32, f32)]) -> bool {
        let fit = page_fit_for(g, page.w, page.h);
        let boxes: Vec<[f64; 4]> = rects.iter().map(|r| rect_user_to_grimoire(g, &fit, *r)).collect();
        pts.iter().all(|&(x, y)| boxes.iter().any(|b| x as f64 >= b[0] - 1.0 && x as f64 <= b[2] + 1.0 && y as f64 >= b[1] - 1.0 && y as f64 <= b[3] + 1.0))
    }

    fn hl_pts(s: &Stroke) -> Vec<(f32, f32)> {
        s.pts.iter().map(|p| (p.x, p.y)).collect()
    }

    #[test]
    fn highlight_rects_straight_slanted_two_lines_rot0_and_rot90() {
        let shapes: Vec<(&str, Vec<(f32, f32)>)> = vec![
            ("straight", vec![(300.0, 700.0), (900.0, 700.0)]),
            ("slanted", vec![(300.0, 700.0), (900.0, 1100.0)]),
            ("two-line", vec![(300.0, 700.0), (900.0, 700.0), (900.0, 790.0), (300.0, 790.0)]),
        ];
        for (gname, gi) in [("a4", 0usize), ("rot90", 2usize)] {
            let g = all_geoms().remove(gi).1;
            for (name, pts) in &shapes {
                let mut p = blank();
                crate::prelude::page_add(&mut p, poly(TOOL_HIGHLIGHTER, pts, 6.0, 1));
                let hs = page_local_highlights(&p, 4, 2, &g, 300.0);
                assert_eq!(hs.len(), 1, "{gname}/{name}");
                let h = &hs[0];
                assert_eq!((h.page_id, h.page_index), (4, 2));
                assert_eq!(h.color, ZOTERO_HIGHLIGHTER_COLOR);
                assert_eq!(h.hash.len(), 16);
                let rects = h.rects.as_ref().unwrap();
                assert!(!rects.is_empty(), "{gname}/{name}");
                assert!(rects.iter().all(|r| r[0] <= r[2] && r[1] <= r[3] && r.iter().all(|v| round2(*v) == Some(*v))), "{gname}/{name}");
                assert!(rects_cover(&g, &p, rects, &hl_pts(&p.strokes[0])), "{gname}/{name}: rects cover the stroke");
                match *name {
                    "straight" => assert_eq!(rects.len(), 1, "{gname}: one rect along a text line"),
                    "slanted" => assert!(rects.len() > 1, "{gname}: a slanted stroke is a staircase"),
                    _ => assert!(rects.len() >= 2, "{gname}: two lines are two rects"),
                }
                // deterministic and addressable by stroke index
                assert_eq!(hs, page_local_highlights(&p, 4, 2, &g, 300.0));
                assert_eq!(stroke_highlight_hash(&p, 0, 2, &g, 300.0).as_deref(), Some(h.hash.as_str()));
                assert_eq!(highlight_hash(2, ZOTERO_HIGHLIGHTER_COLOR, rects), h.hash);
            }
        }
        // straight on rot0: the rect spans the stroke, inflated by w/4 horizontally and w/2 vertically
        let g = a4();
        let mut p = blank();
        crate::prelude::page_add(&mut p, poly(TOOL_HIGHLIGHTER, &shapes[0].1, 6.0, 1));
        let fit = page_fit_for(&g, p.w, p.h);
        let r = page_local_highlights(&p, 1, 0, &g, 300.0)[0].rects.clone().unwrap()[0];
        let w = width_px_to_pt(stroke_width_px(&p.strokes[0].params, 300.0), &fit);
        let (x0, x1) = ((300.0 - fit.ox) / fit.scale - w / 4.0, (900.0 - fit.ox) / fit.scale + w / 4.0);
        assert!((r[0] - x0).abs() < 0.05 && (r[2] - x1).abs() < 0.05, "{r:?} vs {x0} {x1} w={w}");
        assert!(((r[3] - r[1]) - w).abs() < 0.05);
    }

    #[test]
    fn highlighter_visible_runs_and_stroke_hash() {
        let g = a4();
        let mut p = blank();
        crate::prelude::page_add(&mut p, poly(crate::prelude::TOOL_BALLPOINT, &[(300.0, 400.0), (900.0, 400.0)], 0.6, 1));
        crate::prelude::page_add(&mut p, poly(TOOL_HIGHLIGHTER, &[(300.0, 700.0), (900.0, 700.0)], 6.0, 2));
        assert_eq!(stroke_highlight_hash(&p, 0, 0, &g, 300.0), None, "ink is no highlight");
        let h0 = stroke_highlight_hash(&p, 1, 0, &g, 300.0).unwrap();
        // a cut through the middle: two rects, another hash
        crate::prelude::page_add(&mut p, eraser(&[(600.0, 500.0), (600.0, 900.0)], 20.0));
        let hs = page_local_highlights(&p, 1, 0, &g, 300.0);
        assert_eq!(hs.len(), 1);
        assert_eq!(hs[0].rects.as_ref().unwrap().len(), 2);
        assert_ne!(hs[0].hash, h0);
        assert_eq!(stroke_highlight_hash(&p, 1, 0, &g, 300.0).as_deref(), Some(hs[0].hash.as_str()));
        // erased wholly: no highlight
        crate::prelude::page_add(&mut p, eraser(&[(250.0, 700.0), (950.0, 700.0)], 12.0));
        assert!(page_local_highlights(&p, 1, 0, &g, 300.0).is_empty());
        assert_eq!(stroke_highlight_hash(&p, 1, 0, &g, 300.0), None);
    }

    // ---- reconciliation: deletions, conflict copies, highlights ----

    fn lh(pid: u32, v: f64) -> LocalHighlight {
        let rects = vec![[v, v, v + 50.0, v + 12.0]];
        LocalHighlight { page_id: pid, page_index: pid, color: ZOTERO_HIGHLIGHTER_COLOR.into(), hash: highlight_hash(pid, ZOTERO_HIGHLIGHTER_COLOR, &rects), rects: Some(rects) }
    }

    fn hb(key: &str, l: &LocalHighlight) -> HlBinding {
        HlBinding { key: key.into(), page_id: l.page_id, page_index: l.page_index, hash: l.hash.clone(), version: 1 }
    }

    fn rh(key: &str, l: &LocalHighlight, version: u64) -> ZkHighlight {
        ZkHighlight { key: key.into(), version, kind: "highlight".into(), page_index: l.page_index, color: l.color.clone(), rects: l.rects.clone().unwrap_or_default() }
    }

    const HL_CAPS: SyncCaps = SyncCaps { highlights: true, deletions: true };

    fn confirmed(keys: &[&str]) -> ZkInkPull {
        ZkInkPull { deleted_checked: true, deleted_keys: keys.iter().map(|k| k.to_string()).collect(), ..pull(vec![]) }
    }

    #[test]
    fn plan_confirmed_delete_unchanged_erases() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let plan = plan_ink_sync(&st(vec![b.clone()]), &confirmed(&["KEYAAAAA"]), &[l.clone()], &[], HL_CAPS);
        assert_eq!(plan.erase, vec![EraseTarget { page_id: 1, page_index: 1, what: EraseWhat::Bucket { bucket: l.bucket.clone(), hash: l.hash.clone(), members: l.members.clone() } }]);
        assert_eq!(plan.erased, 1);
        assert!(plan.payload.is_empty() && plan.keep.is_empty() && plan.suppressed.is_empty());
        let (next, sum) = apply_ink_sync(&st(vec![b.clone()]), &confirmed(&["KEYAAAAA"]), &plan, None, &[l.clone()], 5);
        assert!(next.local.is_empty());
        assert_eq!(sum.erased, 1);
        assert!(summary_toast(&sum).ends_with(", 1 erased (deleted in Zotero)"), "{}", summary_toast(&sum));
        // not confirmed (deleted_checked false) -> never erased, re-created
        let mut unconf = confirmed(&["KEYAAAAA"]);
        unconf.deleted_checked = false;
        let plan = plan_ink_sync(&st(vec![b]), &unconf, &[l], &[], HL_CAPS);
        assert!(plan.erase.is_empty());
        assert_eq!(plan.payload.annotations.len(), 1);
    }

    #[test]
    fn plan_confirmed_delete_changed_is_conflict() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let l2 = bucket_of(1, 200.0);
        let plan = plan_ink_sync(&st(vec![b.clone()]), &confirmed(&["KEYAAAAA"]), &[l2.clone()], &[], HL_CAPS);
        assert!(plan.erase.is_empty());
        assert_eq!(plan.conflicts, 1);
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "");
        // local gone and confirmed deleted -> binding just dropped
        let plan = plan_ink_sync(&st(vec![b]), &confirmed(&["KEYAAAAA"]), &[], &[], HL_CAPS);
        assert!(plan.erase.is_empty() && plan.keep.is_empty() && plan.payload.is_empty());
    }

    #[test]
    fn plan_unconfirmed_missing_recreates() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        let plan = plan_ink_sync(&st(vec![b]), &pull(vec![]), &[l], &[], HL_CAPS);
        assert!(plan.erase.is_empty() && plan.suppressed.is_empty());
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "");
        assert_eq!(plan.erased, 0);
    }

    #[test]
    fn plan_orphan_conflict_copy_deleted() {
        let l = bucket_of(1, 100.0);
        let l2 = bucket_of(1, 200.0);
        let b = bind_for("KEYAAAAA", &l);
        // by conflictOf: our edit (l2) was turned into a local-only copy of the deleted key
        let mut orphan = remote_for("COPYCOPY", &l2, pthz(200.0), 0);
        orphan.conflict = true;
        orphan.dirty = false;
        orphan.local_only = true;
        orphan.conflict_of = "KEYAAAAA".into();
        let p = pull(vec![orphan.clone()]);
        let s = st(vec![b.clone()]);
        let plan = plan_ink_sync(&s, &p, &[l2.clone()], &[], HL_CAPS);
        assert_eq!(plan.payload.delete_keys, vec!["COPYCOPY".to_string()]);
        assert_eq!(plan.orphans, vec!["COPYCOPY".to_string()]);
        assert_eq!(plan.conflicts, 1, "deleted remotely while local changed");
        assert!(plan.erase.is_empty());
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].key, "");
        let res = ZkUpsertResult {
            created: 1,
            deleted: 1,
            results: vec![ZkUpsertResultRow { index: 0, key: "NEWKEY01".into(), action: "created".into(), version: 0, dirty: true }],
            ..Default::default()
        };
        let (next, _) = apply_ink_sync(&s, &p, &plan, Some(&res), &[l2.clone()], 9);
        assert!(next.remote_ink.is_empty(), "an orphan copy is never an overlay");
        assert_eq!(next.local.len(), 1);
        // not settled: still never shown
        let (next, _) = apply_ink_sync(&s, &p, &plan, None, &[l2.clone()], 9);
        assert!(next.remote_ink.is_empty());
        // by hash only (no conflictOf): content equals a local bucket
        let mut by_hash = remote_for("COPYCOP2", &l2, pthz(200.0), 0);
        by_hash.conflict = true;
        let plan = plan_ink_sync(&st(vec![]), &pull(vec![by_hash]), &[l2], &[], HL_CAPS);
        assert_eq!(plan.payload.delete_keys, vec!["COPYCOP2".to_string()]);
        // a real foreign conflict copy (unknown content, no binding) stays a remote overlay
        let mut foreign = remote_for("FOREIGN1", &bucket_of(1, 700.0), pthz(700.0), 0);
        foreign.conflict = true;
        let plan = plan_ink_sync(&st(vec![]), &pull(vec![foreign]), &[], &[], HL_CAPS);
        assert!(plan.payload.delete_keys.is_empty() && plan.orphans.is_empty());
    }

    #[test]
    fn plan_highlights_create_without_caps_never() {
        let h = lh(1, 100.0);
        let plan = plan_ink_sync(&st(vec![]), &pull(vec![]), &[], &[h.clone()], SyncCaps::default());
        assert!(plan.payload.is_empty() && plan.ann_targets.is_empty());
        // existing highlight bindings stay untouched, nothing erased
        let mut s = st(vec![]);
        s.local_highlights = vec![hb("HLKEY001", &h)];
        let plan = plan_ink_sync(&s, &confirmed(&["HLKEY001"]), &[], &[h.clone()], SyncCaps { highlights: false, deletions: true });
        assert!(plan.erase.is_empty() && plan.payload.is_empty());
        assert_eq!(plan.keep_highlights, s.local_highlights);
        // with the capability it is created as a highlight, never ink
        let plan = plan_ink_sync(&st(vec![]), &pull(vec![]), &[], &[h.clone()], HL_CAPS);
        assert_eq!(plan.payload.annotations.len(), 1);
        let a = &plan.payload.annotations[0];
        assert_eq!((a.kind, a.key.as_str(), a.text.as_str()), (AnnKind::Highlight, "", ""));
        assert_eq!(a.rects, h.rects.clone().unwrap());
        assert!(a.paths.is_empty());
        assert_eq!(plan.ann_targets[0].kind, AnnKind::Highlight);
        let json = serialize_upsert_payload(&plan.payload).unwrap();
        assert!(json.contains("\"type\":\"highlight\"") && json.contains("\"rects\":[[") && !json.contains("paths") && !json.contains("width"));
    }

    #[test]
    fn plan_old_yellow_ink_bucket_is_deleted_when_highlighter_is_no_bucket() {
        let mut old = bucket_of(1, 100.0);
        old.bucket = "#ffd400|6.00".into();
        old.color = ZOTERO_HIGHLIGHTER_COLOR.into();
        old.hash = canonical_hash(old.page_index, old.width, &old.color, old.paths.as_ref().unwrap());
        let b = bind_for("YELLOW01", &old);
        let r = remote_for("YELLOW01", &old, old.paths.clone().unwrap(), 4);
        // no capability: the highlighter is not an ink bucket any more, so the old ink upload is removed
        let plan = plan_ink_sync(&st(vec![b]), &pull(vec![r]), &[], &[lh(1, 100.0)], SyncCaps::default());
        assert_eq!(plan.payload.delete_keys, vec!["YELLOW01".to_string()]);
        assert!(plan.payload.annotations.is_empty());
    }

    #[test]
    fn plan_highlight_bound_unchanged_deleted_locally_and_remotely() {
        let h = lh(1, 100.0);
        let mut s = st(vec![]);
        s.local_highlights = vec![hb("HLKEY001", &h)];
        // bound + unchanged: kept, version refreshed, nothing uploaded, not drawn twice
        let p = ZkInkPull { highlights: vec![rh("HLKEY001", &h, 7)], ..pull(vec![]) };
        let plan = plan_ink_sync(&s, &p, &[], &[h.clone()], HL_CAPS);
        assert!(plan.payload.is_empty() && plan.erase.is_empty());
        assert_eq!(plan.keep_highlights.len(), 1);
        assert_eq!(plan.keep_highlights[0].version, 7);
        let (next, sum) = apply_ink_sync(&s, &p, &plan, None, &[], 1);
        assert!(next.remote_highlights.is_empty(), "own highlight is not an overlay");
        assert_eq!(next.local_highlights.len(), 1);
        assert_eq!((sum.up, sum.down), (0, 0));
        // deleted locally (stroke gone): the Zotero highlight is deleted
        let plan = plan_ink_sync(&s, &p, &[], &[], HL_CAPS);
        assert_eq!(plan.payload.delete_keys, vec!["HLKEY001".to_string()]);
        let (next, _) = apply_ink_sync(&s, &p, &plan, Some(&ZkUpsertResult { deleted: 1, ..Default::default() }), &[], 2);
        assert!(next.local_highlights.is_empty() && next.remote_highlights.is_empty());
        // deleted locally and already gone remotely: binding dropped, no delete
        let plan = plan_ink_sync(&s, &pull(vec![]), &[], &[], HL_CAPS);
        assert!(plan.payload.is_empty() && plan.keep_highlights.is_empty());
        // deleted remotely, confirmed, local unchanged: erase
        let plan = plan_ink_sync(&s, &confirmed(&["HLKEY001"]), &[], &[h.clone()], HL_CAPS);
        assert_eq!(plan.erase, vec![EraseTarget { page_id: 1, page_index: 1, what: EraseWhat::Highlight(h.hash.clone()) }]);
        assert_eq!(plan.erased, 1);
        assert!(plan.payload.is_empty() && plan.keep_highlights.is_empty());
        // missing, unconfirmed: re-created
        let plan = plan_ink_sync(&s, &pull(vec![]), &[], &[h.clone()], HL_CAPS);
        assert!(plan.erase.is_empty());
        assert_eq!(plan.payload.annotations.len(), 1);
        assert_eq!(plan.payload.annotations[0].kind, AnnKind::Highlight);
        // stamp-cached highlight (rects not loaded) that needs a create -> stale page
        let cached = LocalHighlight { rects: None, ..h.clone() };
        let plan = plan_ink_sync(&st(vec![]), &pull(vec![]), &[], &[cached], HL_CAPS);
        assert_eq!(plan.stale_pages, vec![1]);
        assert!(plan.payload.is_empty());
        // result rows bind highlights by hash
        let plan = plan_ink_sync(&st(vec![]), &pull(vec![]), &[], &[h.clone()], HL_CAPS);
        let res = ZkUpsertResult {
            created: 1,
            results: vec![ZkUpsertResultRow { index: 0, key: "HLNEW001".into(), action: "created".into(), version: 0, dirty: true }],
            ..Default::default()
        };
        let (next, _) = apply_ink_sync(&st(vec![]), &pull(vec![]), &plan, Some(&res), &[], 3);
        assert_eq!(next.local_highlights, vec![HlBinding { key: "HLNEW001".into(), page_id: 1, page_index: 1, hash: h.hash.clone(), version: 0 }]);
    }

    #[test]
    fn pull_parse_deletions_and_conflict_fields() {
        let p = parse_ink_pull(
            br##"{"schema_version":1,"attachment_key":"EFGH5678","synced":true,"deleted_checked":true,"deleted_keys":["ABCD1234","bad"],
            "ink":[{"key":"K9M2P4Q7","version":0,"pageIndex":0,"paths":[[1,2,3,4]],"width":2,"conflict":true,"conflictOf":"OLDKEY01","localOnly":true}]}"##,
        )
        .unwrap();
        assert!(p.deleted_checked);
        assert_eq!(p.deleted_keys, vec!["ABCD1234".to_string()]);
        assert_eq!((p.ink[0].conflict_of.as_str(), p.ink[0].local_only, p.ink[0].conflict), ("OLDKEY01", true, true));
        let q = parse_ink_pull(PULL.as_bytes()).unwrap();
        assert!(!q.deleted_checked && q.deleted_keys.is_empty());
        assert_eq!((q.ink[0].conflict_of.as_str(), q.ink[0].local_only), ("", false));
        // keys are only trusted when the check happened
        let r = parse_ink_pull(br#"{"schema_version":1,"attachment_key":"EFGH5678","deleted_checked":false,"deleted_keys":["ABCD1234"]}"#).unwrap();
        assert!(r.deleted_keys.is_empty());
    }

    #[test]
    fn old_sidecar_without_highlight_fields_loads() {
        let s = parse_ink_sync_state(
            br#"{"schema_version":1,"attachment_key":"EFGH5678","last_sync_ms":1,"local":[],"suppressed":[],
            "page_stamps":[{"page_id":3,"stamp":"a","buckets":[]}],"remote_ink":[],"remote_highlights":[]}"#,
        )
        .unwrap();
        assert!(s.local_highlights.is_empty());
        assert!(s.page_stamps[0].highlights.is_empty());
        assert!(local_highlights_from_stamp(&s.page_stamps[0]).is_empty());
        let st = PageStamp { page_id: 3, stamp: "a".into(), buckets: vec![], members: vec![], highlights: vec![("00".into(), 2)] };
        let from = local_highlights_from_stamp(&st);
        assert_eq!((from.len(), from[0].rects.is_none(), from[0].page_index), (1, true, 2));
    }

    fn cluster_page(strokes: Vec<Box<Stroke>>) -> Box<Page> {
        let mut p = blank();
        for s in strokes {
            crate::prelude::page_add(&mut p, s);
        }
        p
    }

    fn pencil(pts: &[(f32, f32)], seed: u32) -> Box<Stroke> {
        poly(crate::prelude::TOOL_BALLPOINT, pts, 0.6, seed)
    }

    #[test]
    fn clusters_group_nearby_strokes_deterministically() {
        // two strokes of one word (a few px apart), one far stroke, one more in the word's reach (< 3 mm = 35 px gap)
        let p = cluster_page(vec![
            pencil(&[(300.0, 400.0), (500.0, 400.0)], 1),
            pencil(&[(300.0, 1400.0), (500.0, 1400.0)], 2),
            pencil(&[(510.0, 420.0), (700.0, 420.0)], 3),
        ]);
        let b = page_local_buckets(&p, 1, 0, &a4(), 300.0);
        assert_eq!(b.len(), 2);
        assert!(b.iter().all(|x| x.bucket.ends_with("|c1") || x.bucket.ends_with("|c2")));
        assert_eq!(b[0].members.len(), 2);
        assert_eq!(b[1].members.len(), 1);
        assert_eq!(b[0].members[0], stroke_key(&p.strokes[0]));
        assert_eq!(b[0].members[1], stroke_key(&p.strokes[2]));
        assert_eq!(b, page_local_buckets(&p, 1, 0, &a4(), 300.0));
        // stroke order does not change the membership of a cluster
        let q = cluster_page(vec![
            pencil(&[(510.0, 420.0), (700.0, 420.0)], 3),
            pencil(&[(300.0, 1400.0), (500.0, 1400.0)], 2),
            pencil(&[(300.0, 400.0), (500.0, 400.0)], 1),
        ]);
        let c = page_local_buckets(&q, 1, 0, &a4(), 300.0);
        let mut m1: Vec<String> = b[0].members.clone();
        let mut m2: Vec<String> = c.iter().find(|x| x.members.len() == 2).unwrap().members.clone();
        m1.sort();
        m2.sort();
        assert_eq!(m1, m2);
        assert_eq!(b[0].hash.len(), 16);
    }

    #[test]
    fn stroke_key_is_stable_under_precise_erase() {
        let mut p = cluster_page(vec![pencil(&[(300.0, 400.0), (900.0, 400.0)], 1)]);
        let k = stroke_key(&p.strokes[0]);
        let before = page_local_buckets(&p, 1, 0, &a4(), 300.0);
        crate::prelude::page_add(&mut p, eraser(&[(600.0, 300.0), (600.0, 500.0)], 3.0));
        assert_eq!(stroke_key(&p.strokes[0]), k);
        let after = page_local_buckets(&p, 1, 0, &a4(), 300.0);
        assert_eq!(after[0].members, before[0].members);
        assert_ne!(after[0].hash, before[0].hash);
        let mut other = pencil(&[(300.0, 400.0), (900.0, 400.0)], 2);
        assert_ne!(stroke_key(&other), k);
        other.seed = 1;
        assert_eq!(stroke_key(&other), k);
    }

    fn cl(bucket: &str, members: &[&str]) -> LocalBucket {
        LocalBucket { members: members.iter().map(|m| m.to_string()).collect(), ..lb(1, bucket, Some(vec![]), "h") }
    }

    fn bind_m(key: &str, bucket: &str, members: &[&str]) -> InkBinding {
        InkBinding { key: key.into(), page_id: 1, page_index: 1, bucket: bucket.into(), hash: "h".into(), version: 1, members: members.iter().map(|m| m.to_string()).collect() }
    }

    #[test]
    fn cluster_names_follow_members_and_never_collide() {
        let state = st(vec![bind_m("KEYAAAAA", "#000000|1.25|c1", &["a", "b"]), bind_m("KEYBBBBB", "#000000|1.25|c2", &["x"]), bind_m("KEYCCCCC", "#000000|1.25", &["a", "x"])]);
        // provisional order is swapped relative to the bindings; names follow the shared members
        let out = assign_cluster_names(&state, 1, vec![cl("#000000|1.25|c1", &["x", "y"]), cl("#000000|1.25|c2", &["a", "b", "z"]), cl("#000000|1.25|c3", &["n"])]);
        assert_eq!(out[0].bucket, "#000000|1.25|c2");
        assert_eq!(out[1].bucket, "#000000|1.25|c1");
        assert_eq!(out[2].bucket, "#000000|1.25|c3"); // 1 and 2 are bound: smallest unused id
        // a binding is used at most once: both clusters share "a", the larger overlap wins, the other is new
        let out = assign_cluster_names(&state, 1, vec![cl("#000000|1.25|c1", &["a"]), cl("#000000|1.25|c2", &["a", "b"])]);
        assert_eq!(out[1].bucket, "#000000|1.25|c1");
        assert_eq!(out[0].bucket, "#000000|1.25|c3");
        // an old-style binding never matches; other pages / other pens are untouched
        let old = st(vec![bind_m("KEYCCCCC", "#000000|1.25", &["a"])]);
        let out = assign_cluster_names(&old, 1, vec![cl("#000000|1.25|c4", &["a"])]);
        assert_eq!(out[0].bucket, "#000000|1.25|c1");
        let out = assign_cluster_names(&state, 1, vec![cl("#000000|2.00|c1", &["a"])]);
        assert_eq!(out[0].bucket, "#000000|2.00|c1");
        assert!(is_cluster_bucket("#000000|1.25|c12") && !is_cluster_bucket("#000000|1.25") && !is_cluster_bucket("#000000|1.25|c"));
    }

    #[test]
    fn removal_detection() {
        let local = vec![vec![0.0, 0.0, 100.0, 0.0], vec![0.0, 50.0, 100.0, 50.0]];
        assert!(remote_is_removal(&local, &[vec![0.0, 0.0, 100.0, 0.0]], 1.0)); // a path gone
        assert!(remote_is_removal(&local, &[vec![0.0, 0.0, 40.0, 0.0], vec![0.0, 50.0, 100.0, 50.0]], 1.0)); // cut short
        assert!(remote_is_removal(&local, &[vec![0.0, 0.5, 100.0, 0.5], vec![0.0, 50.0, 60.0, 50.0]], 1.0)); // within tol
        assert!(!remote_is_removal(&local, &local, 1.0)); // identical
        assert!(!remote_is_removal(&local, &[vec![10.0, 0.0, 110.0, 0.0]], 1.0)); // moved
        assert!(!remote_is_removal(&local, &[vec![0.0, 0.0, 100.0, 0.0], vec![0.0, 80.0, 10.0, 80.0]], 1.0)); // added
        assert!(!remote_is_removal(&local, &[], 1.0)); // nothing left: not a removal we trust
        assert!(!remote_is_removal(&[], &local, 1.0));
    }

    #[test]
    fn parts_erase_cuts_and_removes_member_strokes_only() {
        let g = a4();
        let mut p = cluster_page(vec![
            pencil(&[(300.0, 400.0), (900.0, 400.0)], 1),
            pencil(&[(300.0, 440.0), (900.0, 440.0)], 2),
            pencil(&[(300.0, 1600.0), (900.0, 1600.0)], 3),
        ]);
        let b = page_local_buckets(&p, 1, 0, &g, 300.0);
        let (near, far) = (b.iter().find(|x| x.members.len() == 2).unwrap().clone(), b.iter().find(|x| x.members.len() == 1).unwrap().clone());
        let fit = page_fit_for(&g, p.w, p.h);
        // Zotero kept the first half of line 1 and nothing of line 2
        let (ux0, uy0) = grimoire_to_user(&g, &fit, 300.0, 400.0).unwrap();
        let (ux1, uy1) = grimoire_to_user(&g, &fit, 600.0, 400.0).unwrap();
        let what = EraseWhat::Parts { bucket: near.bucket.clone(), prev_hash: near.hash.clone(), members: near.members.clone(), remote_paths: vec![vec![ux0, uy0, ux1, uy1]], tol_pt: 1.0 };
        let n = page_erase_matching(&mut p, 1, 0, &g, 300.0, &what);
        assert_eq!(n, 2);
        assert_eq!(p.strokes.len(), 2); // line 1 cut (one piece), line 2 gone, the far stroke untouched
        assert_eq!(stroke_key(&p.strokes[1]), far.members[0]);
        let first = &p.strokes[0];
        assert_eq!(first.seed, 1);
        assert!(first.pts.len() >= 2 && first.pts.iter().all(|q| q.x <= 601.0));
        assert!(first.pts.len() < 16 * 1 + 1 || first.pts[first.pts.len() - 1].x > 590.0);
        // a trim whose paths cover every sample changes nothing
        let (ex, ey) = grimoire_to_user(&g, &fit, 900.0, 400.0).unwrap();
        let whole = EraseWhat::Parts { bucket: String::new(), prev_hash: String::new(), members: vec![stroke_key(&p.strokes[1])], remote_paths: vec![vec![ux0, uy0, ex, ey]], tol_pt: 1.0 };
        let (fx, fy) = grimoire_to_user(&g, &fit, 300.0, 1600.0).unwrap();
        let (gx, gy) = grimoire_to_user(&g, &fit, 900.0, 1600.0).unwrap();
        let whole = match whole {
            EraseWhat::Parts { bucket, prev_hash, members, tol_pt, .. } => EraseWhat::Parts { bucket, prev_hash, members, remote_paths: vec![vec![fx, fy, gx, gy]], tol_pt },
            w => w,
        };
        assert_eq!(page_erase_matching(&mut p, 1, 0, &g, 300.0, &whole), 0);
        assert_eq!(p.strokes.len(), 2);
    }

    #[test]
    fn bucket_erase_takes_exact_members_only() {
        let g = a4();
        let mut p = cluster_page(vec![pencil(&[(300.0, 400.0), (500.0, 400.0)], 1), pencil(&[(300.0, 1400.0), (500.0, 1400.0)], 2), pencil(&[(300.0, 420.0), (500.0, 420.0)], 3)]);
        let keys: Vec<String> = p.strokes.iter().map(|s| stroke_key(s)).collect();
        let none = EraseWhat::Bucket { bucket: "x".into(), hash: "h".into(), members: vec![] };
        assert_eq!(page_erase_matching(&mut p, 1, 0, &g, 300.0, &none), 0);
        // stroke 3 joined the cluster of stroke 1 after the sync: nothing is erased
        let one = EraseWhat::Bucket { bucket: "x".into(), hash: "h".into(), members: vec![keys[0].clone()] };
        assert_eq!(page_erase_matching(&mut p, 1, 0, &g, 300.0, &one), 0);
        assert_eq!(p.strokes.len(), 3);
        // the cluster's own members go, a far stroke stays
        let both = EraseWhat::Bucket { bucket: "x".into(), hash: "h".into(), members: vec![keys[0].clone(), keys[2].clone()] };
        assert_eq!(page_erase_matching(&mut p, 1, 0, &g, 300.0, &both), 2);
        assert_eq!(p.strokes.len(), 1);
        assert_eq!(stroke_key(&p.strokes[0]), keys[1]);
    }

    #[test]
    fn plan_zotero_eraser_applies_parts_and_rebases() {
        let l = bucket_of(1, 100.0);
        let b = bind_for("KEYAAAAA", &l);
        // Zotero cut the path short: a removal
        let r = remote_for("KEYAAAAA", &l, vec![vec![100.0, 100.0, 105.0, 105.0]], 9);
        let plan = plan_ink_sync(&st(vec![b.clone()]), &pull(vec![r.clone()]), &[l.clone()], &[], HL_CAPS);
        assert_eq!(plan.erase.len(), 1);
        assert!(matches!(&plan.erase[0].what, EraseWhat::Parts { members, .. } if members == &l.members));
        assert_eq!(plan.keep.len(), 1);
        assert_eq!((plan.keep[0].version, plan.keep[0].hash.clone()), (9, remote_hash(&r)));
        assert_eq!(plan.conflicts, 0);
        assert!(plan.payload.is_empty() && plan.stale_pages == vec![1]);
        // moved: untouched, nothing erased
        let moved = remote_for("KEYAAAAA", &l, pthz(110.0), 9);
        let plan = plan_ink_sync(&st(vec![b.clone()]), &pull(vec![moved]), &[l.clone()], &[], HL_CAPS);
        assert!(plan.erase.is_empty() && plan.payload.is_empty());
        assert_eq!(plan.keep[0].hash, l.hash);
        // cached local paths: the page is read first
        let mut cached = l.clone();
        cached.paths = None;
        let plan = plan_ink_sync(&st(vec![b.clone()]), &pull(vec![r]), &[cached], &[], HL_CAPS);
        assert!(plan.erase.is_empty() && plan.stale_pages == vec![1]);
    }

    #[test]
    fn plan_delete_without_members_never_erases() {
        let l = bucket_of(1, 100.0);
        let mut b = bind_for("KEYAAAAA", &l);
        b.members.clear();
        let plan = plan_ink_sync(&st(vec![b]), &confirmed(&["KEYAAAAA"]), &[l], &[], HL_CAPS);
        assert!(plan.erase.is_empty() && plan.erased == 0);
        assert_eq!(plan.payload.annotations.len(), 1); // re-uploaded
        // an old-style binding with no local match (its bucket has no cluster) erases nothing either
        let old = InkBinding { key: "KEYOLD11".into(), page_id: 1, page_index: 1, bucket: "#000000|1.25".into(), hash: "h".into(), version: 1, members: vec![] };
        let c = LocalBucket { bucket: "#000000|1.25|c1".into(), ..bucket_of(1, 50.0) };
        let plan = plan_ink_sync(&st(vec![old]), &confirmed(&["KEYOLD11"]), &[c], &[], HL_CAPS);
        assert!(plan.erase.is_empty());
    }
}

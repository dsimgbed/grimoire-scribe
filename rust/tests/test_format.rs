// test_format.c: carrying what a newer version writes (docs/FORMAT.md). Pages this version
// writes are checked against a frozen copy of the 1.0.0-beta reader and writer (beta_format.h):
// 1.0.0-beta must open every one of them, and its re-save must lose only what FORMAT.md says.
// This version must carry all of it through a save, open newer pages read-only instead of setting
// them aside, bring back pages 1.0.0-beta set aside, and keep ini lines it does not know.
//
// Index loops are written as the C test writes them.
#![allow(clippy::needless_range_loop, clippy::manual_range_contains)]
mod beta_format;
mod testlib;
use beta_format::*;
use grimoire::prelude::*;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use testlib::*;

static ROOT: OnceLock<String> = OnceLock::new();
fn root() -> &'static str {
    ROOT.get().map_or("", |s| s.as_str())
}
const DPI: f32 = 300.0;

fn exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}
fn unlink(path: &str) -> bool {
    std::fs::remove_file(path).is_ok()
}

// rand() and srand() are the C library's, so the fuzz is the C test's
fn srand(seed: u32) {
    // SAFETY: srand only sets the C library's generator state.
    unsafe { libc::srand(seed) }
}
fn rand() -> usize {
    // SAFETY: rand has no preconditions.
    unsafe { libc::rand() as usize }
}

// ---- building pages ----

fn wave(t: ToolKind, y: f32, seed: u32, ext: Option<&[u8; 3]>) -> Box<Stroke> {
    let mut p = ToolParams::default();
    tool_params_default(t, &mut p);
    let mut s = stroke_new(t, &p, seed);
    if let Some(e) = ext {
        s.ext = *e;
    }
    for i in 0..24 {
        let f = i as f32;
        let q = PenSample {
            x: fmla(f, 50.0, 200.0),
            y: fmla((i % 5) as f32, 9.0, y),
            pressure: 0.1 + f / 30.0,
            tilt_x: f - 12.0,
            tilt_y: fmla(-f, 0.5, 5.0),
            t_ms: i as u32 * 6,
        };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

/// A chunk: tag, u32 length, payload. Appended to out; returns its size.
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) -> usize {
    let n = payload.len();
    out.extend_from_slice(tag);
    out.extend_from_slice(&[n as u8, (n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8]);
    out.extend_from_slice(payload);
    8 + n
}

fn set_tail(p: &mut Page, d: &[u8]) {
    p.tail = d.to_vec();
}

const K_PLAIN: usize = 0;
const K_EMPTY: usize = 1;
const K_CUSTOM_MUSIC: usize = 2;
const K_PADS: usize = 3;
const K_ERASE_TEXTURE: usize = 4;
const K_SAFE_CHUNKS: usize = 5;
const K_CRITICAL_CHUNK: usize = 6;
const K_IMAGE_PAPER: usize = 7;
const K_MUSIC_NEWER: usize = 8;
const K_EMPTY_NEWER_PAPER: usize = 9;
const K_EVERYTHING: usize = 10;
const K_COUNT: usize = 11;
const K_KIND_NAME: [&str; K_COUNT] =
    ["plain", "empty", "custom music", "pad bytes", "eraser seeds", "safe chunks", "critical chunk", "image paper", "newer music part", "empty, newer paper", "everything"];

// An image paper (namespace 0x5) with the colour bits set: a later version's, which this one does
// not know (well-formed image papers are this version's own: tests/test_templates.c).
const IMAGE_PAPER: u32 = 0x5C000001;
const MUSIC_NEWER: u32 = 0x4100000D; // custom music with a part this version lacks (12, 8-line tab, came in rc.9)
/// the fixed kinds 1.0.0-beta knows: a page on one of them is version 1 (store.rs PAGE_V1_PAPERS)
const BETA_KINDS: u32 = 17;

fn custom_layout() -> MusicLayout {
    MusicLayout { systems: 4, n: 3, part: [PART_TREBLE, PART_BASS, PART_LYRICS, PART_NONE, PART_NONE, PART_NONE] }
}

// Whether the kind's page carries data 1.0.0-beta does not keep.
fn has_new_data(k: usize) -> bool {
    k != K_PLAIN && k != K_EMPTY && k != K_CUSTOM_MUSIC
}

fn kind_paper(kind: usize) -> PaperKind {
    let m = custom_layout();
    match kind {
        K_CUSTOM_MUSIC => music_encode(&m),
        K_IMAGE_PAPER | K_EMPTY_NEWER_PAPER | K_EVERYTHING => PaperKind(IMAGE_PAPER),
        K_MUSIC_NEWER => PaperKind(MUSIC_NEWER),
        _ => PAPER_MEDIUM,
    }
}

fn make_page(kind: usize) -> Box<Page> {
    const PADS: [[u8; 3]; 3] = [[3, 1, 0x80], [0, 2, 0], [255, 255, 255]];
    let mut p = page_new(1860, 2480, kind_paper(kind));
    if kind == K_EMPTY || kind == K_EMPTY_NEWER_PAPER {
        return p;
    }
    let pad = kind == K_PADS || kind == K_EVERYTHING;
    page_add(&mut p, wave(TOOL_PENCIL, 300.0, 11, if pad { Some(&PADS[0]) } else { None }));
    page_add(&mut p, wave(TOOL_BALLPOINT, 600.0, 22, if pad { Some(&PADS[1]) } else { None }));
    page_add(&mut p, wave(TOOL_HIGHLIGHTER, 900.0, 33, if pad { Some(&PADS[2]) } else { None }));
    if kind == K_ERASE_TEXTURE || kind == K_EVERYTHING {
        // Erase strokes: a white-ink texture in seed bits 24-31 (tool + 1), and a round tip (0).
        page_add(&mut p, wave(TOOL_ERASER, 1200.0, ((TOOL_CHARCOAL.0 + 1) as u32) << 24 | 0x123456, None));
        page_add(&mut p, wave(TOOL_ERASER, 1500.0, 0x00ABCDEF, None));
    }
    let mut tail: Vec<u8> = Vec::new();
    if kind == K_SAFE_CHUNKS || kind == K_EVERYTHING {
        chunk(&mut tail, b"layr", b"\x01\x00\x02\x00base");
        chunk(&mut tail, b"pal0", b"");
        chunk(&mut tail, b"zz99", b"0123456789abcdefXYZ");
    }
    if kind == K_CRITICAL_CHUNK {
        chunk(&mut tail, b"note", b"safe first");
        chunk(&mut tail, b"LAYR", b"\x02\x00");
    }
    if !tail.is_empty() {
        set_tail(&mut p, &tail);
    }
    p
}

// ---- reading the bytes back by hand ----

fn rd32(d: &[u8]) -> u32 {
    d[0] as u32 | (d[1] as u32) << 8 | (d[2] as u32) << 16 | (d[3] as u32) << 24
}
fn rd16(d: &[u8]) -> u16 {
    (d[0] as u16) | (d[1] as u16) << 8
}

// Offsets of each stroke record, and where the strokes end. Returns the stroke count.
fn walk(d: &[u8], rec: &mut [usize], end: &mut usize) -> u32 {
    let len = d.len();
    let mut pos = if rd16(&d[4..]) == 2 { 24 } else { 20 };
    let ns = rd32(&d[pos - 4..]);
    for i in 0..ns as usize {
        if i < rec.len() {
            rec[i] = pos;
        }
        let np = rd32(&d[pos + 60..]);
        pos += 64 + np as usize * 18;
        if pos > len {
            break;
        }
    }
    *end = pos;
    ns
}

fn count_files(dir: &str, prefix: &str) -> i32 {
    let mut n = 0;
    if let Ok(d) = std::fs::read_dir(dir) {
        for e in d.flatten() {
            if e.file_name().to_string_lossy().starts_with(prefix) {
                n += 1;
            }
        }
    }
    n
}

fn slurp(path: &str) -> Option<Vec<u8>> {
    read_file(path)
}

fn same_file(path: &str, d: &[u8]) -> bool {
    slurp(path).is_some_and(|f| f == d)
}

// ---- tests ----

fn papers_newer_than_this_version() {
    check!(paper_is_known(PAPER_NARROW) && paper_is_known(PAPER_BASS7));
    let m = custom_layout();
    check!(paper_is_known(music_encode(&m)));
    check!(!paper_is_known(PaperKind(PAPER_COUNT as u32)) && !paper_is_known(PaperKind(IMAGE_PAPER)));
    check!(!paper_is_known(PaperKind(MUSIC_NEWER)) && !paper_is_known(PaperKind(PAPER_CUSTOM_FLAG)));
    check!(!paper_is_known(PaperKind(0x60000123)) && !paper_is_known(PaperKind(0xFFFFFFFF)));
    check!(paper_name(PaperKind(IMAGE_PAPER)) == "Newer paper");
    check!(paper_name(PaperKind(MUSIC_NEWER)) == "Newer paper");
    check!(paper_name(music_encode(&m)) == "Custom music");
    // Picker choices and new notebooks still need a known kind.
    check!(paper_sanitize(IMAGE_PAPER, PAPER_MEDIUM) == PAPER_MEDIUM);
    check!(paper_sanitize(PAPER_GRID.0, PAPER_MEDIUM) == PAPER_GRID);
    // A page keeps whatever paper it is given, and draws an unknown one as blank paper.
    let p = page_new(186, 248, PaperKind(IMAGE_PAPER));
    check!(p.paper.0 == IMAGE_PAPER && !p.readonly && p.tail.is_empty());
    let mut a = Canvas::default();
    let mut b = Canvas::default();
    canvas_init(&mut a, 186, 248);
    canvas_init(&mut b, 186, 248);
    canvas_fill(&mut a, Rect { x: 0, y: 0, w: 186, h: 248 }, 0);
    page_render(&mut a, &p, Rect { x: 0, y: 0, w: 186, h: 248 }, 30.0);
    paper_render(&mut b, PAPER_BLANK, Rect { x: 0, y: 0, w: 186, h: 248 }, 30.0);
    check!(a.px[..186 * 248] == b.px[..186 * 248]);
    for k in PAPER_COUNT as u32..PAPER_COUNT as u32 + 40 {
        // every unknown kind: blank
        paper_render(&mut a, PaperKind(k.wrapping_mul(0x0F0F0F1)), Rect { x: 0, y: 0, w: 186, h: 248 }, 30.0);
        if !paper_is_known(PaperKind(k.wrapping_mul(0x0F0F0F1))) {
            check!(a.px[..186 * 248] == b.px[..186 * 248]);
        }
    }
    canvas_free(&mut a);
    canvas_free(&mut b);
    drop(p);
    let s = stroke_new(TOOL_PENCIL, &ToolParams::default(), 5);
    check!(s.ext[0] == 0 && s.ext[1] == 0 && s.ext[2] == 0);
    stroke_free(s);
}

// (a) 1.0.0-beta opens every page this version writes, with every stroke; (b) its re-save keeps
// the strokes and seeds, zeroes the pad bytes, drops the chunks and turns an unknown paper into
// version 1 blank; (c) this version reads it all back and writes the same bytes again.
fn beta_opens_what_we_write() {
    for k in 0..K_COUNT {
        let p = make_page(k);
        let mut d = Vec::new();
        check!(page_serialize(&p, &mut d) == 0);
        if d.is_empty() {
            continue;
        }
        let len = d.len();
        let ver = rd16(&d[4..]);
        check!(ver == 1 || ver == 2); // never a version 1.0.0-beta sets aside
        let known = paper_is_known(p.paper);
        check!(ver as u32 == if p.paper.0 >= BETA_KINDS { 2 } else { 1 });
        if ver == 2 {
            check!(rd16(&d[6..]) as u32 == if paper_is_custom(p.paper) { PAPER_MUSIC.0 } else { PAPER_BLANK.0 });
        }
        // (a)
        let mut bp = BetaPage::default();
        let rc = beta_page_deserialize(&d, &mut bp);
        check!(rc == 0);
        if rc == 0 {
            check!(bp.n as usize == p.strokes.len());
            check!(bp.paper == if known { p.paper.0 } else { BETA_PAPER_BLANK });
            for i in 0..(bp.n as usize).min(p.strokes.len()) {
                check!(bp.strokes[i].tool == p.strokes[i].tool.0 as u8);
                check!(bp.strokes[i].seed == p.strokes[i].seed);
                check!(bp.strokes[i].n as usize == p.strokes[i].pts.len());
            }
            beta_page_free(&mut bp);
        }
        // (b)
        let mut b2 = Vec::new();
        check!(beta_resave(&d, &mut b2) == 0);
        if !b2.is_empty() {
            let l2 = b2.len();
            check!(rd16(&b2[4..]) == if known && p.paper.0 >= BETA_KINDS { 2 } else { 1 });
            if !known {
                check!(rd16(&b2[6..]) as u32 == BETA_PAPER_BLANK);
            }
            let mut rec = [0usize; 16];
            let mut rec0 = [0usize; 16];
            let (mut end, mut end0) = (0, 0);
            let n2 = walk(&b2, &mut rec, &mut end);
            let n0 = walk(&d, &mut rec0, &mut end0);
            check!(n2 as usize == p.strokes.len() && n0 == n2 && end == l2); // nothing after the strokes
            check!(end0 + p.tail.len() == len);
            for i in 0..(n2 as usize).min(16) {
                check!(b2[rec[i] + 1] == 0 && b2[rec[i] + 2] == 0 && b2[rec[i] + 3] == 0);
                check!(rd32(&b2[rec[i] + 4..]) == p.strokes[i].seed);
                // The rest of each record (params, points) is what we wrote.
                let rl = (if i + 1 < n2 as usize { rec[i + 1] } else { end }) - rec[i];
                check!(b2[rec[i] + 4..rec[i] + rl] == d[rec0[i] + 4..rec0[i] + rl]);
            }
            // Without new data, 1.0.0-beta writes exactly what we wrote.
            if !has_new_data(k) {
                check!(l2 == len && b2 == d);
            }
        }
        // (c)
        let mut q = None;
        check!(page_deserialize(&d, &mut q) == 0 && q.is_some());
        if let Some(q) = q {
            check!(q.readonly == (k == K_CRITICAL_CHUNK));
            check!(q.strokes.len() == p.strokes.len() && q.paper == p.paper && q.tail.len() == p.tail.len());
            for i in 0..q.strokes.len().min(p.strokes.len()) {
                check!(q.strokes[i].ext == p.strokes[i].ext);
                check!(q.strokes[i].seed == p.strokes[i].seed);
            }
            let mut d2 = Vec::new();
            if !q.readonly {
                check!(page_serialize(&q, &mut d2) == 0);
                check!(d2.len() == len && d2 == d);
                if d2.len() != len || d2 != d {
                    eprintln!("  {}: not the same bytes", K_KIND_NAME[k]);
                }
            } else {
                check!(page_serialize(&q, &mut d2) != 0); // a read-only page is never written
            }
        }
    }
}

// (h) Pages with no new data come out byte for byte as 1.0.0-beta's own writer makes them.
fn plain_pages_match_beta_writer() {
    for k in 0..K_COUNT {
        if has_new_data(k) {
            continue;
        }
        let p = make_page(k);
        // The same page built for the frozen writer, field by field.
        let mut bp = BetaPage { paper: p.paper.0, w: p.w as u32, h: p.h as u32, n: p.strokes.len() as u32, strokes: Vec::new() };
        for s in p.strokes.iter() {
            let mut b = BetaStroke { tool: s.tool.0 as u8, seed: s.seed, params: [0.0; 13], n: s.pts.len() as u32, pts: Vec::new() };
            for j in 0..13 {
                b.params[j] = s.params.get(j);
            }
            for q in s.pts.iter() {
                b.pts.push(BetaPoint { x: q.x, y: q.y, pressure: q.pressure, tilt_x: q.tilt_x, tilt_y: q.tilt_y, t_ms: q.t_ms });
            }
            bp.strokes.push(b);
        }
        let mut mine = Vec::new();
        check!(page_serialize(&p, &mut mine) == 0);
        let mut theirs = Vec::new();
        check!(beta_page_serialize(&bp, &mut theirs) == 0);
        check!(!mine.is_empty() && mine == theirs);
        beta_page_free(&mut bp);
    }
}

// Bytes for the read-only cases, made from a plain page.
const RO_VERSION3: usize = 0;
const RO_VERSION3_ODD_SIZE: usize = 1;
const RO_TOOL10: usize = 2;
const RO_CRITICAL: usize = 3;
const RO_CUT_TAIL: usize = 4;
const RO_NOT_A_CHUNK: usize = 5;
const RO_LONG_CHUNK: usize = 6;
const RO_DIGIT_TAG: usize = 7;
const RO_COUNT: usize = 8;
const K_RO_NAME: [&str; RO_COUNT] = ["version 3", "version 3, odd size", "tool 10", "critical chunk", "cut-off tail", "not a chunk", "chunk past the end", "tag starting with a digit"];

fn readonly_bytes(which: usize) -> Vec<u8> {
    let p = make_page(if which == RO_CRITICAL { K_CRITICAL_CHUNK } else { K_PLAIN });
    let mut d = Vec::new();
    page_serialize(&p, &mut d);
    drop(p);
    let mut rec = [0usize; 4];
    let mut end = 0;
    walk(&d, &mut rec, &mut end);
    match which {
        RO_VERSION3 => d[4] = 3,
        RO_VERSION3_ODD_SIZE => {
            d[4] = 3;
            d[8..12].fill(0); // w = 0: the device's page size is used
        }
        RO_TOOL10 => d[rec[1]] = 10,
        RO_CUT_TAIL => d.extend_from_slice(b"lay"),
        RO_NOT_A_CHUNK => d.extend_from_slice(b"\x00\x01\x02\x03\x00\x00\x00\x00"),
        RO_LONG_CHUNK => {
            // says 9, has 4
            chunk(&mut d, b"layr", b"abcd");
            let at = d.len() - 8;
            d[at] = 9;
        }
        RO_DIGIT_TAG => {
            chunk(&mut d, b"1lay", b"abcd");
        }
        _ => {}
    }
    d
}

fn make_notebook(name: &str, nb: &mut NotebookInfo, pages: i32) {
    check!(store_create(name, "", PAPER_MEDIUM, nb) == 0);
    for _ in 1..pages {
        let at = nb.npages();
        check!(store_add_page(nb, at, PAPER_MEDIUM) == 0);
    }
}

fn page_file(nb: &NotebookInfo, pid: u32) -> String {
    format!("{}/notebooks/{}/p{}.qpg", root(), nb.id, pid)
}

// (d) A newer page opens read-only: never set aside, never counted as damage, never rewritten.
fn newer_pages_open_readonly() {
    let mut nb = NotebookInfo::default();
    make_notebook("Newer pages", &mut nb, 2);
    let dir = format!("{}/notebooks/{}", root(), nb.id);
    let path = page_file(&nb, nb.page_ids[1]);
    for w in 0..RO_COUNT {
        let d = readonly_bytes(w);
        let len = d.len();
        if w == RO_VERSION3_ODD_SIZE {
            store_set_device(300.0, 1404, 1872); // a screen of another size
        }
        let mut p = None;
        check!(page_deserialize(&d, &mut p) == 0 && p.as_ref().is_some_and(|p| p.readonly));
        if w == RO_VERSION3_ODD_SIZE {
            store_set_device(300.0, 1860, 2480);
        }
        let Some(pg) = p else { continue };
        if !pg.readonly {
            eprintln!("  {}: not read-only", K_RO_NAME[w]);
        }
        if w == RO_VERSION3 || w == RO_VERSION3_ODD_SIZE {
            check!(pg.strokes.is_empty() && pg.paper == PAPER_BLANK); // shown blank
            // Its own size from the frozen prefix, or the screen's when that makes no sense.
            check!(if w == RO_VERSION3 { pg.w == 1860 && pg.h == 2480 } else { pg.w == 1404 && pg.h == 1872 });
        }
        if w == RO_TOOL10 {
            check!(pg.strokes.len() == 2 && pg.strokes[0].tool == TOOL_PENCIL && pg.strokes[1].tool == TOOL_HIGHLIGHTER);
        }
        if w == RO_CRITICAL || w == RO_CUT_TAIL || w == RO_NOT_A_CHUNK || w == RO_LONG_CHUNK || w == RO_DIGIT_TAG {
            check!(pg.strokes.len() == 3); // every stroke is still shown
        }
        let mut out = Vec::new();
        check!(page_serialize(&pg, &mut out) != 0 && out.is_empty());
        drop(pg);
        // Through the store, as the editor opens it.
        check!(write_file_atomic(&path, &d) == 0);
        let mut p = None;
        check!(store_load_page(&nb, 1, 1860, 2480, &mut p) == 0 && p.as_ref().is_some_and(|p| p.readonly));
        check!(store_take_corrupt_count() == 0);
        check!(same_file(&path, &d) && count_files(&dir, "p2.qpg.damaged-") == 0);
        if let Some(mut pg) = p {
            // An edit that slipped through would still never reach the file.
            page_add(&mut pg, wave(TOOL_PENCIL, 1700.0, 1, None));
            check!(store_save_page(&nb, 1, &pg) == 0);
            check!(same_file(&path, &d));
        }
        // Scaled to another screen size, still read-only, still untouched on disk.
        let mut p = None;
        check!(store_load_page(&nb, 1, 930, 1240, &mut p) == 0 && p.as_ref().is_some_and(|p| p.readonly && p.w == 930));
        drop(p);
        check!(same_file(&path, &d) && store_take_corrupt_count() == 0);
        let _ = len;
    }
    // Damage is still damage: versions no Grimoire writes, impossible sizes, cut-off strokes.
    let d = readonly_bytes(RO_COUNT); // a plain page
    let len = d.len();
    struct Bad {
        name: &'static str,
        at: i32,
        v: u8,
        cut: usize,
    }
    let bad = [
        Bad { name: "version 0", at: 4, v: 0, cut: 0 },
        Bad { name: "version 256", at: 5, v: 1, cut: 0 },
        Bad { name: "bad magic", at: 0, v: b'X', cut: 0 },
        Bad { name: "zero width", at: 8, v: 0, cut: 0 },
        Bad { name: "cut in the strokes", at: -1, v: 0, cut: 100 },
        Bad { name: "only a prefix", at: -1, v: 0, cut: 16 },
    ];
    for i in 0..bad.len() {
        let mut m = d.clone();
        let mut ml = len;
        if bad[i].at >= 0 {
            m[bad[i].at as usize] = bad[i].v;
        }
        if bad[i].name == "version 256" {
            m[4] = 0;
        }
        if bad[i].name == "zero width" {
            m[8..12].fill(0);
        }
        if bad[i].cut != 0 {
            ml = bad[i].cut;
        }
        let mut p = None;
        check!(page_deserialize(&m[..ml], &mut p) != 0 && p.is_none());
        check!(write_file_atomic(&path, &m[..ml]) == 0);
        check!(store_load_page(&nb, 1, 1860, 2480, &mut p) == 0 && p.as_ref().is_some_and(|p| p.strokes.is_empty() && !p.readonly));
        drop(p);
        check!(store_take_corrupt_count() == 1);
        check!(std::fs::metadata(&path).is_err()); // set aside, as before
        if std::fs::metadata(&path).is_ok() {
            eprintln!("  {}: not set aside", bad[i].name);
        }
    }
    check!(count_files(&dir, "p2.qpg.damaged-") >= 1);
}

// Unknown papers and the pad bytes survive the store's own paths: a save, a scaled load.
fn store_carries_new_data() {
    let mut nb = NotebookInfo::default();
    make_notebook("Carried", &mut nb, 1);
    let p = make_page(K_EVERYTHING);
    check!(store_save_page(&nb, 0, &p) == 0);
    let mut want = Vec::new();
    page_serialize(&p, &mut want);
    let mut path = page_file(&nb, nb.page_ids[0]);
    check!(same_file(&path, &want));
    // Loaded at another size (points rescaled), the extras are all still there.
    let mut q = None;
    check!(store_load_page(&nb, 0, 930, 1240, &mut q) == 0 && q.as_ref().is_some_and(|q| !q.readonly));
    if let Some(q) = q.take() {
        check!(q.paper.0 == IMAGE_PAPER && q.strokes.len() == p.strokes.len() && q.tail.len() == p.tail.len());
        check!(q.tail == p.tail);
        for i in 0..q.strokes.len().min(p.strokes.len()) {
            check!(q.strokes[i].ext == p.strokes[i].ext);
        }
    }
    // Loaded at its own size and saved after an edit: the new stroke joins, nothing is lost.
    check!(store_load_page(&nb, 0, 1860, 2480, &mut q) == 0 && q.is_some());
    if let Some(mut q) = q.take() {
        page_add(&mut q, wave(TOOL_MARKER, 2000.0, 77, None));
        check!(store_save_page(&nb, 0, &q) == 0);
    }
    check!(store_load_page(&nb, 0, 1860, 2480, &mut q) == 0 && q.is_some());
    if let Some(q) = q.take() {
        check!(q.paper.0 == IMAGE_PAPER && q.strokes.len() == p.strokes.len() + 1 && q.tail.len() == p.tail.len());
        check!(q.strokes[0].ext[0] == 3 && q.strokes[2].ext[2] == 255 && q.strokes[3].seed >> 24 == (TOOL_CHARCOAL.0 + 1) as u32);
    }
    // The notebook's default paper may be a newer one too: new pages get it, version 2.
    nb.paper = PaperKind(IMAGE_PAPER);
    check!(store_save_info(&mut nb) == 0);
    let mut back = NotebookInfo::default();
    check!(store_load_info(nb.id.as_str(), &mut back) == 0 && back.paper.0 == IMAGE_PAPER);
    let at = back.npages();
    let bp = back.paper;
    check!(store_add_page(&mut back, at, bp) == 0);
    path = page_file(&back, back.page_ids[1]);
    let d = slurp(&path);
    check!(d.as_ref().is_some_and(|d| d.len() >= 24 && rd16(&d[4..]) == 2 && rd16(&d[6..]) as u32 == PAPER_BLANK.0 && rd32(&d[16..]) == IMAGE_PAPER));
    // A missing page file shows the notebook's paper.
    check!(unlink(&path));
    check!(store_load_page(&back, 1, 1860, 2480, &mut q) == 0 && q.as_ref().is_some_and(|q| q.paper.0 == IMAGE_PAPER));
    drop(q);
    // But a new notebook only ever starts on a paper this version offers.
    let mut fresh = NotebookInfo::default();
    check!(store_create("Fresh", "", PaperKind(IMAGE_PAPER), &mut fresh) == 0 && fresh.paper == PAPER_MEDIUM);
}

// (f) Pages 1.0.0-beta set aside come back when the notebook is opened.
fn set_aside_pages_come_back() {
    let mut nb = NotebookInfo::default();
    make_notebook("Set aside", &mut nb, 4);
    let dir = format!("{}/notebooks/{}", root(), nb.id);
    // Page 1: a version 3 page; 1.0.0-beta opens it and sets it aside.
    let v3 = readonly_bytes(RO_VERSION3);
    let t10 = readonly_bytes(RO_TOOL10);
    let mut path = page_file(&nb, nb.page_ids[0]);
    check!(write_file_atomic(&path, &v3) == 0);
    check!(beta_load_page_file(&path, 1792000100) != 0);
    check!(!exists(&path) && count_files(&dir, "p1.qpg.damaged-") == 1);
    // Page 2: set aside twice (two tool-10 versions); the newer copy is the one that comes back.
    path = page_file(&nb, nb.page_ids[1]);
    check!(write_file_atomic(&path, &v3) == 0);
    check!(beta_load_page_file(&path, 1792000100) != 0);
    check!(write_file_atomic(&path, &t10) == 0);
    check!(beta_load_page_file(&path, 1792000200) != 0);
    // Page 3: its newest copy is real damage, an older one is a newer version's page.
    path = page_file(&nb, nb.page_ids[2]);
    check!(write_file_atomic(&path, &t10) == 0);
    check!(beta_load_page_file(&path, 1792000100) != 0);
    check!(write_file_atomic(&path, b"QPG1 garbage") == 0);
    check!(beta_load_page_file(&path, 1792000300) != 0);
    // Page 4: set aside, then edited in 1.0.0-beta, which wrote a fresh page: both stay.
    path = page_file(&nb, nb.page_ids[3]);
    check!(write_file_atomic(&path, &v3) == 0);
    check!(beta_load_page_file(&path, 1792000100) != 0);
    let fresh = make_page(K_PLAIN);
    let mut fd = Vec::new();
    page_serialize(&fresh, &mut fd);
    check!(write_file_atomic(&path, &fd) == 0);
    // A page that is no longer in the notebook's list stays aside, and so does real damage.
    let aside9 = format!("{dir}/p9.qpg.damaged-1792000100");
    check!(write_file_atomic(&aside9, &v3) == 0);
    let aside = format!("{dir}/p8.qpg.damaged-1792000100");
    let garbage = b"QPG1 not a page at all";
    check!(write_file_atomic(&aside, garbage) == 0);

    check!(store_recover_pages(&nb) == 3); // pages 1, 2 and 3
    path = page_file(&nb, nb.page_ids[0]);
    check!(same_file(&path, &v3) && count_files(&dir, "p1.qpg.damaged-") == 0);
    path = page_file(&nb, nb.page_ids[1]);
    check!(same_file(&path, &t10) && count_files(&dir, "p2.qpg.damaged-") == 1); // the older copy stays
    path = page_file(&nb, nb.page_ids[2]);
    check!(same_file(&path, &t10) && count_files(&dir, "p3.qpg.damaged-") == 1); // the garbage stays
    path = page_file(&nb, nb.page_ids[3]);
    check!(same_file(&path, &fd) && count_files(&dir, "p4.qpg.damaged-") == 1); // both kept
    path = format!("{dir}/p9.qpg");
    check!(!exists(&path) && same_file(&aside9, &v3));
    check!(count_files(&dir, "p8.qpg.damaged-") == 1 && exists(&aside));
    // They open read-only, as pages from a newer version do; nothing is counted as damage.
    let mut p = None;
    check!(store_load_page(&nb, 0, 1860, 2480, &mut p) == 0 && p.as_ref().is_some_and(|p| p.readonly));
    drop(p.take());
    check!(store_load_page(&nb, 1, 1860, 2480, &mut p) == 0 && p.as_ref().is_some_and(|p| p.readonly && p.strokes.len() == 2));
    drop(p);
    check!(store_take_corrupt_count() == 0);
    // Opening it again changes nothing.
    check!(store_recover_pages(&nb) == 0);
}

/// stderr goes to a file between redirect_stderr and restore_stderr (qlog writes to fd 2).
fn redirect_stderr(path: &str) -> i32 {
    let cpath = std::ffi::CString::new(path).unwrap_or_default();
    // SAFETY: dup, open, dup2 and close on descriptors this function opens or duplicates itself.
    unsafe {
        let saved = libc::dup(2);
        let fd = libc::open(cpath.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, 0o644 as libc::c_uint);
        if fd >= 0 {
            libc::dup2(fd, 2);
            libc::close(fd);
        }
        saved
    }
}
fn restore_stderr(saved: i32) {
    if saved >= 0 {
        // SAFETY: dup2 puts back the descriptor redirect_stderr saved, and close drops that copy.
        unsafe {
            libc::dup2(saved, 2);
            libc::close(saved);
        }
    }
}

// Damaged and hostile bytes never crash the reader, and whatever it accepts as an editable page
// settles after one save: writing what it read back gives the same bytes every time after.
fn fuzz_new_paths() {
    let p = make_page(K_EVERYTHING);
    let mut d = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    drop(p);
    if d.is_empty() {
        return;
    }
    let len = d.len();
    let mut m = vec![0u8; len + 64];
    srand(7);
    let (mut editable, mut readonly) = (0, 0);
    let failed0 = FAILURES.load(Ordering::Relaxed);
    // The reader logs every read-only page it meets, over a thousand here: that log goes to a
    // file (kept if anything fails, an ASan report included).
    let logp = format!("{}/fuzz-{}.log", tl_tmp(), std::process::id());
    eprintln!("  (the reader's log for this test: {logp})");
    let saved = redirect_stderr(&logp);
    for it in 0..4000 {
        m[..len].copy_from_slice(&d);
        let mut ml = len;
        let mode = it % 4;
        if mode == 0 {
            ml = rand() % (len + 1); // cut anywhere
        } else if mode == 1 {
            m[len - 1 - rand() % 48] = rand() as u8; // in the chunks
        } else if mode == 2 {
            m[rand() % 24] = rand() as u8; // in the header
        } else {
            for _ in 0..4 {
                m[rand() % len] = rand() as u8;
            }
            let mut k = 0;
            while k < rand() % 40 {
                m[ml] = rand() as u8; // and a tail of noise
                ml += 1;
                k += 1;
            }
        }
        let mut q = None;
        if page_deserialize(&m[..ml], &mut q) != 0 {
            continue;
        }
        let Some(qp) = q.take() else { continue };
        if qp.readonly {
            readonly += 1;
            let mut o = Vec::new();
            check!(page_serialize(&qp, &mut o) != 0);
            continue;
        }
        editable += 1;
        let mut b1 = Vec::new();
        let mut b2 = Vec::new();
        check!(page_serialize(&qp, &mut b1) == 0);
        drop(qp);
        check!(!b1.is_empty() && page_deserialize(&b1, &mut q) == 0 && q.as_ref().is_some_and(|q| !q.readonly));
        if let Some(q) = &q {
            check!(page_serialize(q, &mut b2) == 0 && b1 == b2);
        }
    }
    restore_stderr(saved);
    check!(editable > 100 && readonly > 100);
    if FAILURES.load(Ordering::Relaxed) != failed0 {
        eprintln!("  fuzz: {} checks failed, see {}", FAILURES.load(Ordering::Relaxed) - failed0, logp);
    } else {
        unlink(&logp);
    }
}

fn file_text(path: &str) -> Option<String> {
    slurp(path).map(|b| String::from_utf8_lossy(&b).into_owned())
}

// The number of lines in `text` exactly equal to `line`.
fn has_line(text: &str, line: &str) -> i32 {
    text.split('\n').filter(|l| *l == line).count() as i32
}

// (g) settings.ini: lines this version does not know survive a save, and so do values it cannot
// use as written, unless the setting is changed.
fn settings_carry_unknown_lines() {
    let path = format!("{}/settings.ini", store_root());
    let mut longv = vec![b'x'; 20000];
    longv[10] = b'=';
    let longv = String::from_utf8(longv).unwrap_or_default();
    let f = format!(
        "# Grimoire settings\r\n\
         current_tool=2\r\n\
         ink_palette=sepia\r\n\
         side_button=4\n\
         theme=dark\n\
         sleep_minutes=500\n\
         pencil.size_max_mm=20\n\
         ballpoint.pressure_gamma=2.5\n\
         pencil.color=3\n\
         white.size_min_mm=0.5\n\
         pen.rotation=1\n\
         averyveryverylongheadthatisover32chars.k=v\n\
         url=http://host/?a=b&c=d==\n\
         empty=\n\
         music_layout={}\n\
         settings_version=7\n\
         http_port=80\n\
         long={}\n",
        MUSIC_NEWER, longv
    );
    // (ink_palette: a newer version's key, in a CRLF file; side_button=4: a value this version does
    // not have; pencil.size_max_mm=20: past this version's range; pencil.color: a tool setting this
    // version lacks; white: a tool this version lacks; pen.rotation: a calibration field it lacks;
    // url: '=' inside the value; music_layout: custom music with a part it lacks; http_port=80:
    // below the range, saved as used because the launcher reads it)
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0);
    check!(s.current_tool == TOOL_BALLPOINT && s.side_button == 3 && s.theme == 0 && s.sleep_minutes == 240);
    check_near!(s.tools[TOOL_PENCIL.0 as usize].size_max_mm, 12.0f32, 1e-4);
    check_near!(s.tools[TOOL_BALLPOINT.0 as usize].pressure_gamma, 2.5f32, 1e-4);
    check!(s.music_layout == music_default() && s.version == 7 && s.http_port == 1024);
    check!(settings_save(&s) == 0);
    let t = file_text(&path);
    check!(t.is_some());
    if let Some(t) = &t {
        check!(has_line(t, "ink_palette=sepia") == 1 && has_line(t, "pencil.color=3") == 1);
        check!(has_line(t, "white.size_min_mm=0.5") == 1 && has_line(t, "pen.rotation=1") == 1);
        check!(has_line(t, "averyveryverylongheadthatisover32chars.k=v") == 1);
        check!(has_line(t, "url=http://host/?a=b&c=d==") == 1 && has_line(t, "empty=") == 1);
        let ll = format!("long={longv}");
        check!(has_line(t, &ll) == 1);
        // Known keys this version could not use as written go back as they were.
        check!(has_line(t, "side_button=4") == 1 && has_line(t, "theme=dark") == 1);
        check!(has_line(t, "sleep_minutes=500") == 1 && has_line(t, "pencil.size_max_mm=20") == 1);
        let ml = format!("music_layout={MUSIC_NEWER}");
        check!(has_line(t, &ml) == 1);
        check!(has_line(t, "settings_version=7") == 1 && has_line(t, "current_tool=2") == 1);
        check!(has_line(t, "http_port=1024") == 1 && !t.contains("http_port=80\n"));
        check!(has_line(t, "ballpoint.pressure_gamma=2.5000") == 1);
        check!(!t.contains('\r'));
        // Known keys come first, the unknown lines after them.
        check!(t.find("ink_palette=sepia") > t.find("calligraphy.smoothing="));
    }
    // A second round trip writes the very same file.
    let mut s2 = Settings::default();
    check!(settings_load(&mut s2) == 0 && settings_save(&s2) == 0);
    let t2 = file_text(&path);
    check!(t.is_some() && t2.is_some() && t == t2);
    // A setting changed here is written as changed; the others keep their file values.
    s2.side_button = 0;
    s2.theme = 1;
    s2.tools[TOOL_PENCIL.0 as usize].size_max_mm = 0.5;
    check!(settings_save(&s2) == 0);
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "side_button=0") == 1 && has_line(t, "theme=classic") == 1));
    check!(t.as_ref().is_some_and(|t| has_line(t, "pencil.size_max_mm=0.5000") == 1 && has_line(t, "sleep_minutes=500") == 1));
    check!(t.as_ref().is_some_and(|t| has_line(t, "ink_palette=sepia") == 1));
    // The last line for a key counts: a later value this version has forgets the kept one.
    let dup = "side_button=4\nside_button=2\ntheme=dark\ntheme=gothic\n";
    check!(write_file_atomic(&path, dup.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && s.side_button == 2 && settings_save(&s) == 0);
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "side_button=2") == 1 && has_line(t, "theme=gothic") == 1 && !t.contains("dark")));
    // Far more unknown text than any real file: the known keys are all written (no fixed buffer),
    // and unknown lines are kept up to a bound.
    let big = 200000;
    let mut g = String::new();
    while g.len() + 40 < big {
        g.push_str(&format!("newer.key{:06}={}\n", g.len(), "some value or other"));
    }
    g.push_str("side_button=1\n");
    check!(write_file_atomic(&path, g.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && s.side_button == 1);
    check!(settings_save(&s) == 0);
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "side_button=1") == 1 && has_line(t, "newer.key000000=some value or other") == 1));
    check!(t.as_ref().is_some_and(|t| t.contains("calligraphy.smoothing=") && t.len() > 65536 && t.len() < 65536 + 8192));
    // A file with no settings at all, then defaults: nothing kept from before.
    unlink(&path);
    check!(settings_load(&mut s) != 0 && settings_save(&s) == 0);
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| !t.contains("newer.key") && has_line(t, "side_button=2") == 1));
}

// Saved pens (2.4, #397) are settings.ini lines that a version without them carries unread: none starts with a key
// such a version reads (a tool's `<tool>.`, `pen.`, `touch.`), so the rule of settings_carry_unknown_lines keeps
// them as lines it does not know; and a file with no saved pen gains no line at all. What this version cannot use
// of a later one's goes back as it was: a pen of a tool it lacks, the pens past its twelve, a field it lacks, a value
// past its range, a number it would not write, a pin of a pen it does not keep. (The tool no version has is `smudge`:
// the Spray, a later version's tool when this test was written, is one since 2.4, #388.)
fn saved_pens_carried() {
    let path = format!("{}/settings.ini", store_root());
    unlink(&path);
    let mut s = Settings::default();
    check!(settings_load(&mut s) != 0 && settings_save(&s) == 0);
    let t = file_text(&path).unwrap_or_default();
    check!(!t.contains("saved_pen") && !t.contains("panel_saved_pens"));
    // Every key of a saved pen as this version writes it is one a 2.3 build does not know.
    // (a pen the picker offers: since 2.4, #388, the Fountain pen is offered nowhere, so a saved pen cannot be one)
    s.current_tool = TOOL_CALLIGRAPHY;
    check!(settings_saved_add(&mut s, "Nib").is_some() && settings_toggle_saved_pin(&mut s, 1) && settings_save(&s) == 0);
    let t = file_text(&path).unwrap_or_default();
    let ours: Vec<&str> = t.lines().filter(|l| l.starts_with("saved_pen.") || l.starts_with("panel_saved_pens=")).collect();
    check!(ours.len() == 4 + ToolParams::COUNT + 1);
    for l in &ours {
        let head = l.split(['.', '=']).next().unwrap_or("");
        check!(head == "saved_pen" || head == "panel_saved_pens");
        check!(head != "pen" && head != "touch" && (0..TOOL_COUNT as i32).all(|k| app_probe_tool(ToolKind(k)) != Some(head)));
    }
    // A later version's file.
    let f = "saved_pen.3.name=Fog\n\
             saved_pen.3.tool=smudge\n\
             saved_pen.3.size_max_mm=4\n\
             saved_pen.1.name=Soft\n\
             saved_pen.1.tool=pencil\n\
             saved_pen.1.grain=7\n\
             saved_pen.1.colour=12\n\
             saved_pen.1.tip=20\n\
             saved_pen.1.white=2\n\
             saved_pen.01.name=Leading zero\n\
             saved_pen.x.name=No number\n\
             saved_pen.5.name=No tool\n\
             panel_saved_pens=3,1,1,44\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && settings_saved_count(&s) == 1);
    let p = s.saved[0];
    check!(p.id == 1 && p.name == "Soft" && p.tool == TOOL_PENCIL && p.tip == 15 && p.white);
    check_near!(p.params.grain, 1.0f32, 1e-6);
    let mut d = ToolParams::default();
    tool_params_default(TOOL_PENCIL, &mut d);
    check_near!(p.params.size_max_mm, d.size_max_mm, 1e-6); // (no line: the tool's default)
    check!(s.nsaved_pins == 1 && s.saved_pins[0] == 1);
    for _round in 0..2 {
        // written back as it was, on every save while untouched
        check!(settings_save(&s) == 0);
        let t = file_text(&path).unwrap_or_default();
        for l in ["saved_pen.3.name=Fog", "saved_pen.3.tool=smudge", "saved_pen.3.size_max_mm=4", "saved_pen.01.name=Leading zero",
                  "saved_pen.x.name=No number", "saved_pen.5.name=No tool", "saved_pen.1.grain=7", "saved_pen.1.colour=12",
                  "saved_pen.1.tip=20", "saved_pen.1.white=2", "panel_saved_pens=3,1,1,44", "saved_pen.1.name=Soft"] {
            check!(has_line(&t, l) == 1);
        }
        check!(t.find("saved_pen.1.colour=12") > t.find("saved_pen.1.smoothing=")); // (after the pen's own lines)
        check!(settings_load(&mut s) == 0 && settings_saved_count(&s) == 1);
    }
    // A new pen never takes the number of one kept unread (3, 5); the pins changed are written as they are.
    s.current_tool = TOOL_MARKER;
    check!(settings_saved_add(&mut s, "Wide") == Some(2) && settings_saved_add(&mut s, "Wider") == Some(4));
    check!(settings_toggle_saved_pin(&mut s, 4) && settings_save(&s) == 0);
    let t = file_text(&path).unwrap_or_default();
    check!(has_line(&t, "panel_saved_pens=1,4") == 1 && has_line(&t, "saved_pen.3.tool=smudge") == 1);
    // Deleted, its kept values and the field this version lacks go with it.
    check!(settings_saved_delete(&mut s, 1) && settings_save(&s) == 0);
    let t = file_text(&path).unwrap_or_default();
    check!(!t.contains("saved_pen.1.") && has_line(&t, "panel_saved_pens=4") == 1 && has_line(&t, "saved_pen.5.name=No tool") == 1);
    // Thirteen pens: the first twelve kept, the thirteenth carried as it was; its pin is not one.
    let mut f = String::new();
    for n in 1..=13 {
        f.push_str(&format!("saved_pen.{n}.name=P{n}\nsaved_pen.{n}.tool=inkpen\n"));
    }
    f.push_str("panel_saved_pens=13,12\n");
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && settings_saved_count(&s) == SAVED_PENS_MAX && s.saved[11].name == "P12");
    check!(s.nsaved_pins == 1 && s.saved_pins[0] == 12);
    check!(settings_save(&s) == 0);
    let t = file_text(&path).unwrap_or_default();
    check!(has_line(&t, "saved_pen.13.name=P13") == 1 && has_line(&t, "saved_pen.13.tool=inkpen") == 1 && has_line(&t, "panel_saved_pens=13,12") == 1);
    // The pins share the toolbar's places: three tools pinned (by a version without saved pens) leave none.
    let f = "panel_tools=pencil,marker,fountain\nsaved_pen.1.name=A\nsaved_pen.1.tool=pencil\npanel_saved_pens=1\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && s.npins == 3 && s.nsaved_pins == 0 && settings_save(&s) == 0);
    check!(file_text(&path).is_some_and(|t| has_line(&t, "panel_saved_pens=1") == 1));
    unlink(&path);
}

// (g) notebook.ini: lines this version does not know survive every save of the notebook.
fn notebook_ini_carries_unknown_lines() {
    let mut nb = NotebookInfo::default();
    make_notebook("Keys", &mut nb, 2);
    let path = format!("{}/notebooks/{}/notebook.ini", root(), nb.id);
    let t = file_text(&path);
    check!(t.is_some());
    let longv = "v".repeat(1000);
    let huge = "h".repeat(3000);
    let f = format!("{}page_w=1986\r\npage_h=2648\nlang=es\ntmpl=a=b=c\nlong={}\nhuge={}\nlast=1\npaper={}\n", t.as_deref().unwrap_or(""), longv, huge, IMAGE_PAPER);
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    let mut back = NotebookInfo::default();
    check!(store_load_info(nb.id.as_str(), &mut back) == 0 && back.npages() == 2 && back.paper.0 == IMAGE_PAPER);
    check!(store_save_info(&mut back) == 0);
    // Each of these writes the file from what it just read: every one must carry the lines on.
    check!(store_rename(nb.id.as_str(), "Keys, renamed") == 0); // load + save
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "lang=es") == 1 && has_line(t, "tmpl=a=b=c") == 1 && has_line(t, "name=Keys, renamed") == 1));
    check!(store_set_folder(nb.id.as_str(), "Somewhere") == 0); // load + save
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "lang=es") == 1 && has_line(t, "tmpl=a=b=c") == 1 && has_line(t, "folder=Somewhere") == 1));
    check!(t.as_ref().is_some_and(|t| has_line(t, "name=Keys, renamed") == 1));
    // The in-memory copy the editor would hold now: read again after those, a page added, saved.
    check!(store_load_info(nb.id.as_str(), &mut back) == 0);
    let at = back.npages();
    check!(store_add_page(&mut back, at, PAPER_GRID) == 0);
    let t = file_text(&path);
    check!(t.is_some());
    if let Some(t) = &t {
        check!(has_line(t, "page_w=1986") == 1 && has_line(t, "page_h=2648") == 1 && has_line(t, "lang=es") == 1);
        check!(has_line(t, "tmpl=a=b=c") == 1 && has_line(t, "last=1") == 1);
        let ll = format!("long={longv}");
        check!(has_line(t, &ll) == 1);
        check!(!t.contains("huge=")); // too long to keep: left out, the rest is intact
        let pl = format!("paper={IMAGE_PAPER}");
        check!(has_line(t, &pl) == 1);
        check!(!t.contains('\r'));
    }
    let mut again = NotebookInfo::default();
    check!(store_load_info(nb.id.as_str(), &mut again) == 0 && again.npages() == 3 && again.name == "Keys, renamed" && again.folder == "Somewhere");
    // And deleting a page saves them on as well.
    check!(store_delete_page(&mut again, 2) == 0 && again.npages() == 2);
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "lang=es") == 1 && has_line(t, "tmpl=a=b=c") == 1 && has_line(t, "last=1") == 1));
}

// Names longer than the 95 bytes notebook.ini keeps (1.0.0-beta's limit too, docs/FORMAT.md) are
// cut at the start of a character, never inside one: the cut name is written back, and becomes
// the mirror PDF's file name and the share pages' text.
fn valid_utf8(s: &[u8]) -> bool {
    std::str::from_utf8(s).is_ok()
}

fn long_names_cut_at_a_character() {
    let mut nb = NotebookInfo::default();
    let mut back = NotebookInfo::default();
    make_notebook("Short", &mut nb, 1);
    // 93 ASCII bytes, then n with a tilde (2 bytes) across the 95-byte limit, then more.
    let name = format!("{}ññ tail", "a".repeat(93));
    check!(store_rename(nb.id.as_str(), &name) == 0);
    check!(store_load_info(nb.id.as_str(), &mut back) == 0);
    check!(back.name.len() == 93 + 2 && valid_utf8(back.name.as_bytes()) && &back.name.as_bytes()[93..95] == "ñ".as_bytes());
    // The limit inside the second byte of a 2-byte letter: that letter goes.
    let name = format!("{}ñ tail", "b".repeat(94));
    check!(store_rename(nb.id.as_str(), &name) == 0);
    check!(store_load_info(nb.id.as_str(), &mut back) == 0);
    check!(back.name.len() == 94 && valid_utf8(back.name.as_bytes()) && back.name.as_bytes()[93] == b'b');
    // A 4-byte character (an emoji) across the limit, in a folder name.
    let name = format!("{}\u{1F3B5} tail", "c".repeat(92));
    check!(store_set_folder(nb.id.as_str(), &name) == 0);
    check!(store_load_info(nb.id.as_str(), &mut back) == 0);
    check!(back.folder.len() == 92 && valid_utf8(back.folder.as_bytes()));
    // folders.ini's lines the same.
    check!(store_add_folder(&name) == 0);
    let mut fs: Vec<String> = Vec::new();
    check!(store_list_folders(&mut fs) == 0);
    let mut all_valid = !fs.is_empty();
    for f in &fs {
        all_valid &= valid_utf8(f.as_bytes()) && f.len() <= 95;
    }
    check!(all_valid);
    // A name that fits is kept byte for byte, accents and all.
    let fits = "Música española €";
    check!(store_rename(nb.id.as_str(), fits) == 0 && store_load_info(nb.id.as_str(), &mut back) == 0 && back.name == fits);
    check!(store_set_folder(nb.id.as_str(), "") == 0);
}

// A value kept from settings.ini goes back only while the setting is untouched: once a save finds
// it changed, it is saved as set from then on, also when it is set back to the value used.
fn changed_settings_stay_changed() {
    let path = format!("{}/settings.ini", store_root());
    let f = format!("side_button=4\ntheme=dark\npencil.size_max_mm=20\nmusic_layout={MUSIC_NEWER}\nsleep_minutes=500\n");
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.side_button == 3 && s.theme == 0 && s.music_layout == music_default());
    // Changed (every settings change is saved as it is made), then set back to what was used.
    let m = custom_layout();
    s.side_button = 0;
    s.theme = 1;
    s.tools[TOOL_PENCIL.0 as usize].size_max_mm = 5.0;
    s.music_layout = music_encode(&m);
    check!(settings_save(&s) == 0);
    s.side_button = 3;
    s.theme = 0;
    s.tools[TOOL_PENCIL.0 as usize].size_max_mm = 12.0;
    s.music_layout = music_default();
    check!(settings_save(&s) == 0);
    let ml = format!("music_layout={}", music_default().0);
    for _round in 0..2 {
        // and the same again on the next save
        let t = file_text(&path);
        check!(t.as_ref().is_some_and(|t| has_line(t, "side_button=3") == 1 && has_line(t, "theme=gothic") == 1));
        check!(t.as_ref().is_some_and(|t| has_line(t, "pencil.size_max_mm=12.0000") == 1 && has_line(t, &ml) == 1));
        check!(t.as_ref().is_some_and(|t| has_line(t, "sleep_minutes=500") == 1)); // the setting nobody changed
        check!(settings_save(&s) == 0);
    }
}

// Symmetry (2.4, issue #401): `symmetry=` 0 to 3, no line at off (the default); a mode this version has not (a later
// one's) is used as four ways and written back as it was until the mode changes. A version before 2.4 does not know
// the key: like any line it does not know it carries it, after its own keys, unread (settings_carry_unknown_lines),
// so the mode is there again when this version reads the file. And this version carries a later one's keys beside it.
fn symmetry_setting_is_kept_and_carried() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    unlink(&path);
    check!(settings_load(&mut s) != 0 && s.symmetry == 0 && settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| !t.contains("symmetry")));
    for (line, used, back) in [("symmetry=2", 2, "symmetry=2"), ("symmetry=7", 3, "symmetry=7"), ("symmetry=-1", 0, "symmetry=-1")] {
        let f = format!("side_button=1\n{line}\nsymmetry_axis=diagonal\n");
        check!(write_file_atomic(&path, f.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.symmetry == used);
        check!(settings_save(&s) == 0);
        let t = file_text(&path);
        check!(t.as_ref().is_some_and(|t| has_line(t, back) == 1 && has_line(t, "symmetry_axis=diagonal") == 1));
    }
    // changed here: written as set, and gone at off
    s.symmetry = 3;
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| has_line(t, "symmetry=3") == 1));
    s.symmetry = 0;
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| !t.contains("symmetry=") && has_line(t, "symmetry_axis=diagonal") == 1));
    // the line as a version before 2.4 carries it (an unknown line, kept after its known keys) reads as the mode
    let f = "side_button=1\nink_edges=solid\nsymmetry=1\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && s.symmetry == SYMMETRY_LEFT_RIGHT);
    unlink(&path);
}

// Gray ink (2.4, #418): Dots for a fresh install (no settings.ini) and for an update (a settings.ini of an earlier
// version, which has no gray_ink line), and Dots is written as no line. Smooth is written as gray_ink=smooth and read
// back; a value this version does not know reads as Smooth and is written back as it was until the setting changes.
fn gray_ink_setting_is_dots_unless_set() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    unlink(&path);
    check!(settings_load(&mut s) != 0 && s.gray_ink == GrayInk::Dots as i32);
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| !t.contains("gray_ink")));
    // a 2.3 file: Ink edges and the rest, no gray_ink
    let f = "side_button=1\nink_edges=smooth\nstatus_bar=1\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.gray_ink == GrayInk::Dots as i32 && s.ink_edges == InkEdges::Smooth as i32);
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| !t.contains("gray_ink") && has_line(t, "ink_edges=smooth") == 1));
    // set to Smooth: written, and read back
    s.gray_ink = GrayInk::Smooth as i32;
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| has_line(t, "gray_ink=smooth") == 1));
    let mut back = Settings::default();
    check!(settings_load(&mut back) == 0 && back.gray_ink == GrayInk::Smooth as i32);
    // a later version's value: Smooth here, kept as it was
    let f = "side_button=1\ngray_ink=stipple\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && GrayInk::from_index(s.gray_ink) == GrayInk::Smooth);
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| has_line(t, "gray_ink=stipple") == 1));
    // gray_ink=dots as written by hand reads as Dots, and is written as no line
    let f = "side_button=1\ngray_ink=dots\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && s.gray_ink == GrayInk::Dots as i32);
    check!(settings_save(&s) == 0);
    check!(file_text(&path).as_deref().is_some_and(|t| !t.contains("gray_ink")));
    unlink(&path);
}

// A 0/1 setting holding another value (a newer version's third state) is used as on or off and
// written back as it was until the setting changes; calibration's valid and swap the same.
fn bool_settings_carry_other_values() {
    let path = format!("{}/settings.ini", store_root());
    let f = "invert=2\nmirror_pdf=2\nfollow_rotation=2\npinch_zoom=auto\npanel_collapsed=2\n\
             passcode_told=2\npen.valid=2\npen.swap=1\ntouch.valid=0\ntouch.swap=2\n";
    check!(write_file_atomic(&path, f.as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0);
    check!(s.invert && s.mirror_pdf && s.follow_rotation && !s.pinch_zoom && s.panel_collapsed && s.passcode_told);
    check!(s.pen_calib.valid && s.pen_calib.swap_xy && !s.touch_calib.valid && s.touch_calib.swap_xy);
    for _round in 0..2 {
        // kept on every save while unchanged
        check!(settings_save(&s) == 0);
        let t = file_text(&path);
        check!(t.as_ref().is_some_and(|t| has_line(t, "invert=2") == 1 && has_line(t, "mirror_pdf=2") == 1));
        check!(t.as_ref().is_some_and(|t| has_line(t, "follow_rotation=2") == 1 && has_line(t, "pinch_zoom=auto") == 1));
        check!(t.as_ref().is_some_and(|t| has_line(t, "panel_collapsed=2") == 1 && has_line(t, "passcode_told=2") == 1));
        check!(t.as_ref().is_some_and(|t| has_line(t, "pen.valid=2") == 1 && has_line(t, "pen.swap=1") == 1));
        check!(t.as_ref().is_some_and(|t| has_line(t, "touch.valid=0") == 1 && has_line(t, "touch.swap=2") == 1));
    }
    // Changed here: saved as set from then on, also when set back.
    s.invert = false;
    s.pen_calib.valid = false;
    check!(settings_save(&s) == 0);
    s.invert = true;
    s.pen_calib.valid = true;
    check!(settings_save(&s) == 0);
    let t = file_text(&path);
    check!(t.as_ref().is_some_and(|t| has_line(t, "invert=1") == 1 && has_line(t, "pen.valid=1") == 1 && has_line(t, "mirror_pdf=2") == 1));
    unlink(&path);
}

fn put_page_list_aside(dir: &str) {
    let ini = format!("{dir}/notebook.ini");
    let bare = "# Grimoire notebook\nname=Rebuilt\npaper=1\n"; // no page list, no next id
    check!(write_file_atomic(&ini, bare.as_bytes()) == 0);
}

// A set-aside copy of a page the notebook no longer lists stays aside, where no new page can take
// its number and write over it; and a new page never writes over a page file that is there.
fn recovery_never_loses_a_page() {
    let mut nb = NotebookInfo::default();
    make_notebook("Rebuilt", &mut nb, 3);
    let dir = format!("{}/notebooks/{}", root(), nb.id);
    let v3 = readonly_bytes(RO_VERSION3);
    // Page 4 was set aside by 1.0.0-beta, then notebook.ini lost its page list.
    let aside = format!("{dir}/p4.qpg.damaged-1792000000");
    check!(write_file_atomic(&aside, &v3) == 0);
    put_page_list_aside(&dir);
    let mut back = NotebookInfo::default();
    check!(store_load_info(nb.id.as_str(), &mut back) == 0 && back.npages() == 3 && back.next_page_id == 4); // rebuilt
    check!(store_recover_pages(&back) == 0);
    let mut path = format!("{dir}/p4.qpg");
    check!(!exists(&path) && same_file(&aside, &v3));
    // The next new page takes number 4; the copy is still there as it was, and then kept beside it.
    let at = back.npages();
    check!(store_add_page(&mut back, at, PAPER_GRID) == 0 && back.page_ids[3] == 4);
    check!(same_file(&aside, &v3));
    check!(store_recover_pages(&back) == 0 && same_file(&aside, &v3) && exists(&path));
    // A page file at the next number that the page list does not name is never written over.
    let taken = back.next_page_id;
    path = format!("{dir}/p{taken}.qpg");
    check!(write_file_atomic(&path, &v3) == 0);
    check!(store_add_page(&mut back, 0, PAPER_GRID) == 0);
    check!(back.page_ids[0] == taken + 1 && back.next_page_id == taken + 2 && same_file(&path, &v3));
    let mut again = NotebookInfo::default();
    check!(store_load_info(nb.id.as_str(), &mut again) == 0 && again.npages() == 5 && again.page_ids[0] == taken + 1);
}

// The log, for a while: stderr goes to a file between log_begin and log_end (which returns it).
fn log_path() -> String {
    format!("{}/log-{}.txt", tl_tmp(), std::process::id())
}

fn log_begin() -> i32 {
    redirect_stderr(&log_path())
}

fn log_end(saved: i32) -> Option<String> {
    restore_stderr(saved);
    let t = file_text(&log_path());
    unlink(&log_path());
    t
}

fn count_text(text: &str, what: &str) -> i32 {
    text.matches(what).count() as i32
}

// What stays as it is (a set-aside copy beside its page or of a page no longer listed, notebook.ini
// lines that do not fit) is logged once, not on every opening or listing; checking the copies
// logs no read-only reasons of its own.
fn lasting_states_logged_once() {
    let mut nb = NotebookInfo::default();
    make_notebook("Logged once", &mut nb, 2);
    let dir = format!("{}/notebooks/{}", root(), nb.id);
    let t10 = readonly_bytes(RO_TOOL10);
    let mut aside = format!("{dir}/p2.qpg.damaged-1792000000");
    check!(write_file_atomic(&aside, &t10) == 0); // p2.qpg is there too: both kept
    aside = format!("{dir}/p7.qpg.damaged-1792000000");
    check!(write_file_atomic(&aside, &t10) == 0); // not in the page list
    let ini = format!("{dir}/notebook.ini");
    let mut f = file_text(&ini).unwrap_or_default();
    for i in 0..40 {
        f.push_str(&format!("newer{:02}={:0100}\n", i, i)); // 4 KB
    }
    check!(write_file_atomic(&ini, f.as_bytes()) == 0);
    let mut ok = 0;
    let saved = log_begin();
    for _ in 0..3 {
        let mut back = NotebookInfo::default();
        ok += (store_load_info(nb.id.as_str(), &mut back) == 0 && back.npages() == 2) as i32;
        ok += (store_recover_pages(&back) == 0) as i32;
    }
    let log = log_end(saved);
    check!(ok == 6 && log.is_some());
    let l = log.as_deref().unwrap_or("");
    check!(count_text(l, "both kept") == 1 && count_text(l, "not in the page list") == 1);
    check!(count_text(l, "do not fit") == 1 && count_text(l, "read-only page") == 0);
    if log.is_some() && (count_text(l, "both kept") != 1 || count_text(l, "do not fit") != 1) {
        eprint!("{l}");
    }
}

// A stroke parameter past its range, as a later version that widened one would write it: this
// version and 1.0.0-beta both read it at the range's end, and both save the same narrowed bytes.
fn params_past_their_ranges() {
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_PENCIL, &mut prm);
    prm.size_min_mm = 0.01;
    prm.size_max_mm = 50.0;
    prm.pressure_gamma = 0.0;
    prm.tilt_max_deg = -3.0;
    prm.smoothing = 7.0;
    let mut s = stroke_new(TOOL_PENCIL, &prm, 9);
    for i in 0..12 {
        let q = PenSample { x: fmla(i as f32, 40.0, 300.0), y: 500.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 7 };
        stroke_append(&mut s, &q, DPI);
    }
    let mut p = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut p, s);
    let mut d = Vec::new();
    let mut mine = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0 && q.as_ref().is_some_and(|q| !q.readonly && q.strokes.len() == 1));
    if let Some(q) = &q {
        if q.strokes.len() == 1 {
            let r = &q.strokes[0].params;
            check!(r.size_min_mm == 0.10 && r.size_max_mm == 12.0 && r.pressure_gamma == 0.25);
            check!(r.tilt_max_deg == 5.0 && r.smoothing == 1.0 && r.opacity_max == prm.opacity_max);
            check!(page_serialize(q, &mut mine) == 0);
        }
    }
    let mut theirs = Vec::new();
    check!(beta_resave(&d, &mut theirs) == 0);
    check!(!mine.is_empty() && mine == theirs);
    check!(!mine.is_empty() && mine.len() == d.len() && mine != d); // narrowed for good
}

// Quick sizes (lane L1): every chip of every tool is written by settings_save in the two keys older versions read
// and comes back as the very same f32s; nothing but those two keys of the tool changes (the Pencil's grades, #393,
// write darkness and grain too, and those come back as written).
fn quick_sizes_round_trip() {
    for k in 0..TOOL_COUNT {
        let t = ToolKind(k as i32);
        for i in 0..QS_CHIPS {
            let mut s = Settings::default();
            for j in 0..TOOL_COUNT {
                tool_params_default(ToolKind(j as i32), &mut s.tools[j]);
            }
            let before = s.tools[k];
            quicksize_apply(t, &mut s.tools[k], i);
            check!(settings_save(&s) == 0);
            let mut back = Settings::default();
            check!(settings_load(&mut back) == 0);
            let p = back.tools[k];
            check!(p.size_min_mm.to_bits() == s.tools[k].size_min_mm.to_bits());
            check!(p.size_max_mm.to_bits() == s.tools[k].size_max_mm.to_bits());
            check!((2..ToolParams::COUNT).all(|f| (p.get(f) - s.tools[k].get(f)).abs() < 1e-4));
            if !quicksize_graded(t) {
                check!((2..ToolParams::COUNT).all(|f| (p.get(f) - before.get(f)).abs() < 1e-4));
            }
            check!(quicksize_current(t, &p) == Some(i));
            check!(p.size_max_mm == quicksize_presets(t)[i]);
        }
    }
}

// An Ink pen stroke in a page file (2.3.0-beta.2) is the fineliner's, tool id 6, with tip variant 1 in ext[2]'s low
// bits (FORMAT.md, Tip variants): no tool id past 9, which 1.0.0-beta sets aside as damage. It reads back as the Ink
// pen, with ext[2]'s flag bits as they were, and the page is an ordinary one, written again byte for byte. A
// fineliner stroke stays one, and a stroke of tool id 10 is still a newer version's (read-only). White ink with the
// Ink pen has the fineliner's texture.
fn ink_pen_strokes_are_the_fineliners_variant() {
    let mut pg = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut pg, wave(TOOL_INK_PEN, 300.0, 1, Some(&[0, 0, 0x50])));
    page_add(&mut pg, wave(TOOL_FINELINER, 600.0, 2, None));
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_INK_PEN, &mut prm);
    let white = stroke_new(TOOL_ERASER, &prm, erase_seed(TOOL_INK_PEN, 3));
    check!(white.seed >> 24 == TOOL_FINELINER.0 as u32 + 1);
    page_add(&mut pg, white);
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0 && d.len() > 20);
    // (the first stroke's record right after the 20-byte header: its tool, then the three ext bytes)
    check!(d[20] == TOOL_FINELINER.0 as u8 && d[21..24] == [0, 0, 0x50 | TIP_FINELINER_INK]);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(q) = q else { return };
    check!(!q.readonly && q.strokes.len() == 3);
    check!(q.strokes[0].tool == TOOL_INK_PEN && q.strokes[0].ext == [0, 0, 0x50] && q.strokes[0].params == pg.strokes[0].params);
    check!(q.strokes[1].tool == TOOL_FINELINER && stroke_tip(&q.strokes[1]) == TIP_FIRST);
    check!(stroke_is_erase(&q.strokes[2]) && stroke_render_tool(&q.strokes[2]) == TOOL_FINELINER);
    let mut again = Vec::new();
    check!(page_serialize(&q, &mut again) == 0 && again == d);
    let mut newer = d.clone();
    newer[20] = 10;
    let mut r = None;
    check!(page_deserialize(&newer, &mut r) == 0 && r.as_ref().is_some_and(|r| r.readonly && r.strokes.len() == 2));
}

// Real ink (2.4, issue #388) in a page file: a Spray stroke is the marker's, tool id 7, tip variant 2; an Ink pen
// stroke with the real-ink tip is the fineliner's variant 2; a real-ink marker stroke is the marker's variant 1. Each
// reads back as it was drawn, the flag bits kept, and the page is written again byte for byte.
fn real_ink_strokes_are_variants() {
    let mut pg = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut pg, wave(TOOL_SPRAY, 300.0, 1, Some(&[0, 0, 0x30])));
    page_add(&mut pg, wave(TOOL_INK_PEN, 600.0, 2, Some(&[0, 0, TIP_INK_PEN_WET])));
    page_add(&mut pg, wave(TOOL_MARKER, 900.0, 3, Some(&[0, 0, TIP_MARKER_INK])));
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0 && d.len() > 20);
    check!(d[20] == TOOL_MARKER.0 as u8 && d[21..24] == [0, 0, 0x30 | TIP_MARKER_SPRAY]);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(q) = q else { return };
    check!(!q.readonly && q.strokes.len() == 3);
    check!(q.strokes[0].tool == TOOL_SPRAY && q.strokes[0].ext == [0, 0, 0x30]);
    check!(q.strokes[1].tool == TOOL_INK_PEN && stroke_tip(&q.strokes[1]) == TIP_INK_PEN_WET);
    check!(q.strokes[2].tool == TOOL_MARKER && stroke_tip(&q.strokes[2]) == TIP_MARKER_INK);
    let mut again = Vec::new();
    check!(page_serialize(&q, &mut again) == 0 && again == d);
    // The Spray's patterns, the marker's variants after TIP_MARKER_SPRAY (issue #389), each read back as it was drawn.
    let mut pg = page_new(1860, 2480, PAPER_MEDIUM);
    for v in 0..SPRAY_PATTERNS {
        page_add(&mut pg, wave(TOOL_SPRAY, 300.0 + 200.0 * v as f32, 10 + v as u32, Some(&[0, 0, v])));
    }
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(q) = q else { return };
    check!(q.strokes.len() == SPRAY_PATTERNS as usize);
    for (v, s) in q.strokes.iter().enumerate() {
        check!(s.tool == TOOL_SPRAY && stroke_tip(s) == v as u8);
    }
    let mut again = Vec::new();
    check!(page_serialize(&q, &mut again) == 0 && again == d);
    // (a marker variant past them stays a marker's, drawn at its current tip)
    let mut pg = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut pg, wave(TOOL_MARKER, 300.0, 30, Some(&[0, 0, TIP_MARKER_SPRAY + SPRAY_PATTERNS])));
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    check!(q.is_some_and(|q| q.strokes[0].tool == TOOL_MARKER));
}

// The Shader in a page file (2.4, issue #400) is the highlighter's, tool id 4, tip variant 3 (FORMAT.md, Tip
// variants): no tool id past 9. 1.0.0-beta opens it as a highlighter stroke with its points and parameters, and its
// re-save (0 0 0 in the ext bytes) leaves a plain highlighter stroke, which reads back as one. This version reads it
// as the Shader, ext[2]'s flag bits kept, beside the highlighter's own variants, and writes the page again byte for
// byte. No version knows variant 3 as a highlighter's tip (brush_tip_known), so one that does not read it as the
// Shader draws the highlighter's current tip and leaves the page out of compaction, as a variant past it is here.
// White ink with the Shader has the highlighter's texture.
fn shader_strokes_are_the_highlighters_variant() {
    let mut pg = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut pg, wave(TOOL_SHADER, 300.0, 1, Some(&[0, 0, 0x30])));
    page_add(&mut pg, wave(TOOL_HIGHLIGHTER, 600.0, 2, Some(&[0, 0, TIP_HIGHLIGHTER_VERTICAL])));
    page_add(&mut pg, wave(TOOL_HIGHLIGHTER, 900.0, 3, Some(&[0, 0, TIP_HIGHLIGHTER_HORIZONTAL])));
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_SHADER, &mut prm);
    let white = stroke_new(TOOL_ERASER, &prm, erase_seed(TOOL_SHADER, 4));
    check!(white.seed >> 24 == TOOL_HIGHLIGHTER.0 as u32 + 1);
    page_add(&mut pg, white);
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0 && d.len() > 20);
    // (the first stroke's record right after the 20-byte header: its tool, then the three ext bytes)
    check!(d[20] == TOOL_HIGHLIGHTER.0 as u8 && d[21..24] == [0, 0, 0x30 | TIP_HIGHLIGHTER_SHADER]);
    // 1.0.0-beta: a highlighter stroke, the same seed, points and parameters
    let mut bp = BetaPage::default();
    check!(beta_page_deserialize(&d, &mut bp) == 0 && bp.n == 4);
    if bp.n == 4 {
        check!(bp.strokes[0].tool == TOOL_HIGHLIGHTER.0 as u8 && bp.strokes[0].seed == pg.strokes[0].seed);
        check!(bp.strokes[0].n as usize == pg.strokes[0].pts.len());
        check!((0..ToolParams::COUNT).all(|f| bp.strokes[0].params[f] == pg.strokes[0].params.get(f)));
    }
    beta_page_free(&mut bp);
    let mut b2 = Vec::new();
    check!(beta_resave(&d, &mut b2) == 0);
    let mut r = None;
    check!(page_deserialize(&b2, &mut r) == 0);
    check!(r.as_ref().is_some_and(|r| !r.readonly
        && r.strokes[0].tool == TOOL_HIGHLIGHTER
        && stroke_tip(&r.strokes[0]) == TIP_FIRST
        && r.strokes[0].params == pg.strokes[0].params));
    // this version: the Shader, and the highlighter's variants as they were
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(q) = q else { return };
    check!(!q.readonly && q.strokes.len() == 4);
    check!(q.strokes[0].tool == TOOL_SHADER && q.strokes[0].ext == [0, 0, 0x30] && q.strokes[0].params == pg.strokes[0].params);
    check!(q.strokes[1].tool == TOOL_HIGHLIGHTER && stroke_tip(&q.strokes[1]) == TIP_HIGHLIGHTER_VERTICAL);
    check!(q.strokes[2].tool == TOOL_HIGHLIGHTER && stroke_tip(&q.strokes[2]) == TIP_HIGHLIGHTER_HORIZONTAL);
    check!(stroke_is_erase(&q.strokes[3]) && stroke_render_tool(&q.strokes[3]) == TOOL_HIGHLIGHTER);
    let mut again = Vec::new();
    check!(page_serialize(&q, &mut again) == 0 && again == d);
    // (variant 3 is no highlighter tip to any version; a variant past it stays a highlighter's, drawn at its current
    // tip, and is data this version reads past)
    check!(!brush_tip_known(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_SHADER) && !brush_tip_known(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_SHADER + 1));
    let mut pg = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut pg, wave(TOOL_HIGHLIGHTER, 300.0, 30, Some(&[0, 0, TIP_HIGHLIGHTER_SHADER + 1])));
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    check!(q.is_some_and(|q| q.strokes[0].tool == TOOL_HIGHLIGHTER && stroke_tip(&q.strokes[0]) == TIP_HIGHLIGHTER_SHADER + 1));
}

// ---- user layers (docs/FORMAT.md, User layers; issue #408) ----

// A page of three user layers as the editor writes them: the bottom layer's ink and precise erasure (floor 0); layer 1's
// ink, its precise erasure scoped to floor 1 and white ink (unscoped: white is a colour); layer 2's ink, named and hidden.
// So its top layer is hidden, and a landing marker goes last in its file.
fn layered_page() -> Box<Page> {
    let mut p = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut p, wave(TOOL_PENCIL, 300.0, 11, None));
    page_add(&mut p, wave(TOOL_ERASER, 320.0, 0x00ABCDEF, None));
    page_add(&mut p, layer_marker_new(1));
    page_add(&mut p, wave(TOOL_BALLPOINT, 600.0, 22, None));
    page_add(&mut p, wave(TOOL_ERASER, 620.0, 0x00123456, Some(&[0, 1, 0])));
    page_add(&mut p, wave(TOOL_ERASER, 640.0, ((TOOL_CHARCOAL.0 + 1) as u32) << 24 | 0x77, None));
    page_add(&mut p, layer_marker_new(2));
    page_add(&mut p, wave(TOOL_MARKER, 900.0, 33, None));
    check!(page_layer_set_hidden(&mut p, 2, true) && page_layer_set_name(&mut p, 2, "Notes"));
    p
}

// A chunk's bytes alone.
fn chunk_bytes(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    chunk(&mut v, tag, payload);
    v
}

// What every version does with a layered page. The file: the layer markers with ext[2] bit 4, the landing marker last
// (bits 4 and 5, the first floor no stroke and no entry uses), then `layr`. 1.0.0-beta opens it with every stroke, and its
// re-save zeroes the ext bytes and drops `layr`: read back here it is one flat layer with dead markers, nothing hidden and
// no stroke lost. This version (as every version from 1.1.0-beta.1, which keeps ext bytes and safe chunks) carries the
// bits and the chunk byte for byte, and reads the layers, their eyes and names back, the landing marker left out. And
// compaction leaves the page as it is.
fn layers_through_every_version() {
    let p = layered_page();
    let n = p.strokes.len();
    let mut d = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    let mut rec = [0usize; 16];
    let mut end = 0;
    check!(walk(&d, &mut rec, &mut end) as usize == n + 1);
    check!(d[rec[2] + 1..rec[2] + 4] == [0, 1, LAYER_FLAG] && d[rec[6] + 1..rec[6] + 4] == [0, 2, LAYER_FLAG]);
    check!(d[rec[4] + 1..rec[4] + 4] == [0, 1, 0] && d[rec[5] + 1..rec[5] + 4] == [0, 0, 0]);
    check!(d[rec[n]] == TOOL_ERASER.0 as u8 && d[rec[n] + 1..rec[n] + 4] == [0, 3, LAYER_FLAG | LANDING_FLAG]);
    let layr = chunk_bytes(LAYR_TAG, &[LAYR_VERSION, 0, 1, 2, LAYER_HIDDEN, 255, 5, b'N', b'o', b't', b'e', b's']);
    check!(d[end..] == layr[..]);
    // 1.0.0-beta
    let mut bp = BetaPage::default();
    check!(beta_page_deserialize(&d, &mut bp) == 0 && bp.n as usize == n + 1);
    beta_page_free(&mut bp);
    let mut b2 = Vec::new();
    check!(beta_resave(&d, &mut b2) == 0);
    let mut end2 = 0;
    check!(walk(&b2, &mut rec, &mut end2) as usize == n + 1 && end2 == b2.len());
    let mut q = None;
    check!(page_deserialize(&b2, &mut q) == 0);
    if let Some(q) = q {
        check!(!q.readonly && q.layers.is_none() && page_stack(&q).len() == 1 && !page_layered(&q));
        check!(q.strokes.len() == n + 1 && q.strokes.iter().all(|s| s.ext == [0, 0, 0]));
        check!(is_floor_marker(&q.strokes[2]) && is_floor_marker(&q.strokes[6]) && is_floor_marker(&q.strokes[n]));
        check!(q.strokes.iter().zip(&p.strokes).all(|(a, b)| a.tool == b.tool && a.seed == b.seed && a.pts.len() == b.pts.len()));
    }
    // this version
    let mut r = None;
    check!(page_deserialize(&d, &mut r) == 0);
    let Some(r) = r else { return };
    check!(!r.readonly && r.strokes.len() == n && r.strokes.iter().zip(&p.strokes).all(|(a, b)| a.ext == b.ext));
    let st = page_stack(&r);
    check!(st.len() == 3 && !st[0].hidden && !st[1].hidden && st[2].hidden && st[2].name == "Notes" && st[2].start == 6);
    check!(r.tail == layr && !page_layers_locked(&r));
    let mut again = Vec::new();
    check!(page_serialize(&r, &mut again) == 0 && again == d);
    // compaction leaves it as it is (its markers' ext bytes and its chunk)
    let mut nb = NotebookInfo::default();
    make_notebook("Layers", &mut nb, 1);
    check!(store_save_page(&nb, 0, &r) == 0);
    let file = page_file(&nb, nb.page_ids[0]);
    let before = slurp(&file);
    check!(before.as_deref() == Some(&d[..]));
    check!(compact_note_page(nb.id.as_str(), nb.page_ids[0]) == 0);
    bg_compact_pages(nb.id.as_str(), DPI);
    check!(slurp(&file) == before);
}

// A `layr` chunk this version cannot read (another version; or bytes that do not read as version 1: cut short, a name
// longer than 48 bytes or not UTF-8, a byte after the last entry, nothing at all) is kept byte for byte in its place: the
// page opens writable, its layers drawn and unnamed, and hiding, naming and moving the bottom layer are refused.
fn layr_this_version_cannot_read() {
    let mut long = vec![LAYR_VERSION, 0, 1, 1, 0, 255, 49];
    long.extend_from_slice(&[b'a'; 49]);
    let cases: [&[u8]; 6] = [
        &[2, 0, 1, 1, 1, 255, 0],
        &long,
        &[LAYR_VERSION, 0, 2, 1, LAYER_HIDDEN, 255, 0],
        &[LAYR_VERSION, 0, 1, 1, LAYER_HIDDEN, 255, 0, 9],
        &[LAYR_VERSION, 0, 1, 1, LAYER_HIDDEN, 255, 2, 0xC3, 0x28],
        &[],
    ];
    for data in cases {
        let mut p = layered_page();
        p.layers = None;
        let mut tail = chunk_bytes(b"note", b"before");
        tail.extend_from_slice(&chunk_bytes(LAYR_TAG, data));
        tail.extend_from_slice(&chunk_bytes(b"zz99", b"after"));
        set_tail(&mut p, &tail);
        let mut d = Vec::new();
        check!(page_serialize(&p, &mut d) == 0);
        let mut q = None;
        check!(page_deserialize(&d, &mut q) == 0);
        let Some(mut q) = q else { continue };
        check!(!q.readonly && page_layers_locked(&q) && q.layers.as_deref().is_some_and(|t| t.unread.as_deref() == Some(data)));
        let st = page_stack(&q);
        check!(st.len() == 3 && st.iter().all(|r| !r.hidden && r.name.is_empty()));
        check!(!page_layer_set_hidden(&mut q, 1, true) && !page_layer_set_name(&mut q, 1, "x"));
        check!(!page_layers_give_bottom_marker(&mut q, 9) && q.strokes.len() == p.strokes.len());
        let mut again = Vec::new();
        check!(page_serialize(&q, &mut again) == 0 && again == d);
        check!(layr_parse(data).unread.is_some());
    }
    // (the 1.1-era test chunk above, `layr` with 01 00 02 00 "base", is such a chunk: carried, test (c))
    check!(layr_parse(b"\x01\x00\x02\x00base").unread.is_some());
}

// Entries of version 1 that say nothing true of the page: one whose floor opens no layer (its marker gone, or a lasso
// group's unflagged marker) is ignored and left out at the next write, unless the history holds its marker; a second
// entry of a floor is ignored (the first wins) and left out; an entry that says nothing is left out; the chunk goes once
// nothing is left (or stays for its page flags alone), and is written in its place among the other chunks.
fn layr_entries_that_say_nothing() {
    let mut p = layered_page();
    p.layers = None;
    page_insert(&mut p, 1, floor_marker_new(5)); // a lasso group's floor, unflagged
    let entries: &[u8] = &[
        LAYR_VERSION, 0, 5,
        1, LAYER_HIDDEN, 255, 0, // layer 1: hidden
        7, LAYER_HIDDEN, 255, 4, b'G', b'o', b'n', b'e', // floor 7: no marker
        1, 0, 255, 6, b'S', b'e', b'c', b'o', b'n', b'd', // layer 1 again: ignored
        5, LAYER_HIDDEN, 255, 0, // the lasso's floor 5: no layer
        0, 0, 255, 0, // the bottom layer: says nothing
    ];
    let note = chunk_bytes(b"note", b"before");
    let zz = chunk_bytes(b"zz99", b"after");
    let mut tail = note.clone();
    tail.extend_from_slice(&chunk_bytes(LAYR_TAG, entries));
    tail.extend_from_slice(&zz);
    set_tail(&mut p, &tail);
    let mut d = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(mut q) = q else { return };
    let st = page_stack(&q);
    check!(st.len() == 3 && !st[0].hidden && st[1].g == 1 && st[1].hidden && st[1].name.is_empty() && !st[2].hidden);
    check!(st[0].end == 3);
    // written: layer 1's entry alone, between the same chunks; no landing marker (the top layer is shown)
    let tail_of = |q: &Page| {
        let mut b = Vec::new();
        check!(page_serialize(q, &mut b) == 0);
        let mut rec = [0usize; 16];
        let mut end = 0;
        check!(walk(&b, &mut rec, &mut end) as usize == q.strokes.len());
        b[end..].to_vec()
    };
    let mut want = note.clone();
    want.extend_from_slice(&chunk_bytes(LAYR_TAG, &[LAYR_VERSION, 0, 1, 1, LAYER_HIDDEN, 255, 0]));
    want.extend_from_slice(&zz);
    check!(tail_of(&q) == want);
    // floor 7 held by an undo step: its entry stays
    let mut held = [false; FLOOR_LAYERS];
    held[7] = true;
    page_layers_hold(&mut q, &held);
    let mut want7 = note.clone();
    want7.extend_from_slice(&chunk_bytes(LAYR_TAG, &[LAYR_VERSION, 0, 2, 1, LAYER_HIDDEN, 255, 0, 7, LAYER_HIDDEN, 255, 4, b'G', b'o', b'n', b'e']));
    want7.extend_from_slice(&zz);
    check!(tail_of(&q) == want7);
    page_layers_hold(&mut q, &[false; FLOOR_LAYERS]);
    // layer 1 shown again: nothing left, no chunk
    check!(page_layer_set_hidden(&mut q, 1, false));
    let mut none = note.clone();
    none.extend_from_slice(&zz);
    check!(tail_of(&q) == none);
    // the page flags alone keep it (#405's bit, or a later version's)
    if let Some(t) = q.layers.as_deref_mut() {
        t.flags = 1;
    }
    let mut flags = note.clone();
    flags.extend_from_slice(&chunk_bytes(LAYR_TAG, &[LAYR_VERSION, 1, 0]));
    flags.extend_from_slice(&zz);
    check!(tail_of(&q) == flags);
    // a reserved flag or opacity is kept as read
    let mut r = layered_page();
    r.layers = Some(Box::new(layr_parse(&[LAYR_VERSION, 0x80, 2, 1, 0x40, 255, 0, 2, 0, 128, 0])));
    check!(layr_data(&r).as_deref() == Some(&[LAYR_VERSION, 0x80, 2, 1, 0x40, 255, 0, 2, 0, 128, 0][..]));
    check!(page_stack(&r).iter().all(|l| !l.hidden));
}

// The landing marker: written last only while the top layer is hidden, on a floor no stroke and no entry uses; left out
// of the page as it is read. Strokes a version before layers added after it (as 1.1 to 2.3 do: at the page's end, the
// ext bytes and `layr` kept) are a layer of their own, shown, the marker an ordinary layer marker from then on. A
// hidden bottom layer alone takes one too; with every floor taken, none is written.
fn landing_marker() {
    let p = layered_page();
    let n = p.strokes.len();
    let mut d = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    // an older version's ink after it
    let mut o = layered_page();
    let mut m = layer_marker_new(3);
    m.ext[2] |= LANDING_FLAG;
    page_add(&mut o, m);
    page_add(&mut o, wave(TOOL_FINELINER, 1200.0, 44, None));
    let mut e = Vec::new();
    check!(page_serialize(&o, &mut e) == 0);
    let mut rec = [0usize; 16];
    let mut end = 0;
    check!(walk(&e, &mut rec, &mut end) as usize == n + 2); // (its top layer is shown: no second marker)
    let mut q = None;
    check!(page_deserialize(&e, &mut q) == 0);
    if let Some(q) = q {
        check!(q.strokes.len() == n + 2 && q.strokes[n].ext == [0, 3, LAYER_FLAG]);
        let st = page_stack(&q);
        check!(st.len() == 4 && st[2].hidden && st[3].g == 3 && !st[3].hidden && st[3].start == n && st[3].end == n + 2);
    }
    // the floor: not one an entry names (a held layer's)
    let mut s = layered_page();
    check!(page_layer_set_name(&mut s, 3, "Held") && page_layer_set_name(&mut s, 4, "Held too"));
    let mut b = Vec::new();
    check!(page_serialize(&s, &mut b) == 0);
    check!(walk(&b, &mut rec, &mut end) as usize == n + 1 && b[rec[n] + 1..rec[n] + 4] == [0, 5, LAYER_FLAG | LANDING_FLAG]);
    // a hidden bottom layer alone
    let mut one = page_new(1860, 2480, PAPER_MEDIUM);
    page_add(&mut one, wave(TOOL_PENCIL, 300.0, 11, None));
    check!(page_layer_set_hidden(&mut one, 0, true));
    check!(page_serialize(&one, &mut b) == 0 && walk(&b, &mut rec, &mut end) == 2 && b[rec[1] + 1..rec[1] + 4] == [0, 1, LAYER_FLAG | LANDING_FLAG]);
    let mut q = None;
    check!(page_deserialize(&b, &mut q) == 0 && q.as_ref().is_some_and(|q| q.strokes.len() == 1 && page_stack(q)[0].hidden));
    // every floor taken (lasso groups on all 255): none, the hidden top layer takes what an older version adds
    let mut full = layered_page();
    for g in 3..=255u8 {
        page_insert(&mut full, 0, floor_marker_new(g));
    }
    check!(page_serialize(&full, &mut b) == 0);
    check!(u32::from_le_bytes([b[16], b[17], b[18], b[19]]) as usize == full.strokes.len());
}

// The Highlighter's Shader tip (2.4, issue #400) draws a Shader stroke: picked as the Highlighter with that tip
// (settings_tool_pen), the stroke is the Shader's in memory, with the Shader's own pen feel, and the highlighter's
// variant 3 in the page file, byte for byte as before the Shader was a tip. Read back it is the Shader's again and
// draws as it did: the wash (every pixel one of the panel's grays, a light gray however often the stroke crosses
// itself), not the highlighter's band, which the same points draw with its edge.
fn the_shader_tip_is_variant_3_and_draws_its_wash() {
    let mut st = Settings::default();
    settings_default(&mut st);
    st.tools[TOOL_SHADER.0 as usize].size_max_mm = 8.0; // (its own, the highlighter's untouched)
    settings_highlighter_tip_set(&mut st, TOOL_SHADER);
    let pen = settings_tool_pen(&st, TOOL_HIGHLIGHTER);
    check!(pen == TOOL_SHADER && st.tools[TOOL_HIGHLIGHTER.0 as usize].size_max_mm == 5.6);
    let mut pg = page_new(1860, 2480, PAPER_BLANK);
    let mut ink = stroke_new(pen, &st.tools[pen.0 as usize], 7);
    // (a path that doubles back over itself)
    for i in 0..40 {
        let f = (if i < 20 { i } else { 39 - i }) as f32;
        stroke_append(&mut ink, &PenSample { x: fmla(f, 30.0, 300.0), y: 400.0 + (i / 20) as f32 * 6.0, pressure: 0.6, t_ms: i as u32 * 8, ..Default::default() }, DPI);
    }
    check!(stroke_tip(&ink) == TIP_FIRST && ink.params.size_max_mm == 8.0);
    page_add(&mut pg, ink);
    let mut d = Vec::new();
    check!(page_serialize(&pg, &mut d) == 0 && d.len() > 24);
    check!(d[20] == TOOL_HIGHLIGHTER.0 as u8 && d[21..24] == [0, 0, TIP_HIGHLIGHTER_SHADER]);
    let mut q = None;
    check!(page_deserialize(&d, &mut q) == 0);
    let Some(q) = q else { return };
    check!(q.strokes[0].tool == TOOL_SHADER && stroke_tip(&q.strokes[0]) == TIP_FIRST && q.strokes[0].params == pg.strokes[0].params);
    let mut again = Vec::new();
    check!(page_serialize(&q, &mut again) == 0 && again == d);
    let r = Rect { x: 200, y: 300, w: 1000, h: 200 };
    let render = |p: &Page| {
        let mut c = Canvas::default();
        canvas_init(&mut c, 1860, 2480);
        page_render(&mut c, p, r, DPI);
        let px: Vec<u8> = (r.y..r.y + r.h).flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y))).map(|(x, y)| c.px[(y * c.stride + x) as usize]).collect();
        canvas_free(&mut c);
        px
    };
    let (drawn, read) = (render(&pg), render(&q));
    check!(drawn == read);
    let inked: Vec<u8> = read.iter().copied().filter(|&v| v != 255).collect();
    check!(inked.len() > 20_000 && inked.iter().all(|&v| v % 17 == 0 && v >= 153));
    // (the same points with the highlighter's edge: its band, not the wash)
    let mut hl = page_new(1860, 2480, PAPER_BLANK);
    let mut band = q.strokes[0].clone();
    band.tool = TOOL_HIGHLIGHTER;
    band.ext[2] = TIP_HIGHLIGHTER_VERTICAL;
    page_add(&mut hl, band);
    let other = render(&hl);
    check!(other != read && other.iter().any(|&v| v != 255 && v % 17 != 0));
}

#[test]
fn test_format() {
    let r = format!("{}/format-{}", tl_tmp(), std::process::id());
    let _ = ROOT.set(r.clone());
    let _ = std::fs::remove_dir_all(&r);
    check!(store_init(&r) == 0);
    run!(papers_newer_than_this_version);
    run!(beta_opens_what_we_write);
    run!(plain_pages_match_beta_writer);
    run!(newer_pages_open_readonly);
    run!(store_carries_new_data);
    run!(set_aside_pages_come_back);
    run!(fuzz_new_paths);
    run!(settings_carry_unknown_lines);
    run!(symmetry_setting_is_kept_and_carried);
    run!(gray_ink_setting_is_dots_unless_set);
    run!(notebook_ini_carries_unknown_lines);
    run!(changed_settings_stay_changed);
    run!(saved_pens_carried);
    run!(bool_settings_carry_other_values);
    run!(long_names_cut_at_a_character);
    run!(recovery_never_loses_a_page);
    run!(lasting_states_logged_once);
    run!(params_past_their_ranges);
    run!(quick_sizes_round_trip);
    run!(ink_pen_strokes_are_the_fineliners_variant);
    run!(real_ink_strokes_are_variants);
    run!(shader_strokes_are_the_highlighters_variant);
    run!(layers_through_every_version);
    run!(layr_this_version_cannot_read);
    run!(layr_entries_that_say_nothing);
    run!(landing_marker);
    run!(the_shader_tip_is_variant_3_and_draws_its_wash);
    let _ = std::fs::remove_dir_all(&r);
    done();
}

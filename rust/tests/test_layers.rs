// Not a port of a C test: user layers in the page renderer (page.rs, docs/FORMAT.md "User layers", issue #408). The
// file format's side (the `layr` chunk, the landing marker, the frozen 1.0.0-beta reader and writer) is in test_format.rs.
//
// - Older renderers: a frozen copy of the renderer before floors (1.1 to 2.0.0-beta.1) draws a layered page flat, as the
//   page with every floor byte zeroed draws here; a frozen copy of the renderer before user layers (render_from as
//   2.0.0-beta.2 to 2.3 have it) draws an unlayered page, and a layered page with every layer shown, exactly as this one.
// - Hidden layers draw, as in older renderers, until the editor's layer controls ship (LAYERS_HIDE off): a page whose
//   `layr` hides its top layer shows the ink after it. With the switch on (layers_hide_for_tests), a hidden layer is
//   left out here only, and the layers above it draw as over what is shown below them.
// - Merging a layer down (LAYER_FLAG cleared) and the bottom layer's normalisation draw the same bytes.
// - White ink in a layer paints the paper over the layers below; the precise eraser of a layer takes only its own ink
//   (the owner, 2026-12-07). The highlighter over a lower layer composites as on a page without layers.
// - Runs, the insertion point, floors never handed out twice, the capture at a marker and the redraw from a floor.
// - The editor's render API: the pointwise contract for every tool and tip; page_render_span from any first to any end
//   over any mask, with captures and kept pieces, against whole drawings; pieces told apart from a reused address; the
//   stack without allocation; the opacity rule; the masks' sets, runs and blocks, and the tile store.
// - Memory: the copies of the paper and of every floor take turns in rooms by the spans they are needed over, so a page
//   of 16 layers, each erased, takes what a page of one takes, and so does the page they leave merged down (two rooms
//   with white ink above the bottom layer, for 2 layers as for 16); no page takes more than two canvases.
//
// layers_bench (ignored) times a generated dense page split into 1, 4, 8 and 16 layers against the same strokes unlayered:
//   cargo test --release --test test_layers -- --ignored --nocapture layers_bench
#![allow(clippy::needless_range_loop)]
mod testlib;
use grimoire::prelude::*;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use testlib::*;

const DPI: f32 = 300.0;

/// f with hidden layers left out of this thread's drawings (layers_hide_for_tests), as they will be once the editor's
/// layer controls ship; drawn again after, as LAYERS_HIDE has them until then.
fn hiding<R>(f: impl FnOnce() -> R) -> R {
    layers_hide_for_tests(true);
    let r = f();
    layers_hide_for_tests(LAYERS_HIDE);
    r
}

static SEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn rnd() -> u32 {
    let s = SEED.load(Ordering::Relaxed).wrapping_mul(1664525).wrapping_add(1013904223);
    SEED.store(s, Ordering::Relaxed);
    s >> 8
}
fn frand(lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * (rnd() % 10001) as f32 / 10000.0
}
fn whole(p: &Page) -> Rect {
    Rect { x: 0, y: 0, w: p.w, h: p.h }
}
fn canvas(w: i32, h: i32) -> Canvas {
    let mut c = Canvas::default();
    assert!(canvas_init(&mut c, w, h) == 0);
    c
}

// A random stroke: ink of tool t, or for TOOL_ERASER white ink of a random texture, or the precise eraser when `round`.
fn wander(w: i32, h: i32, t: ToolKind, round: bool, n: u32) -> Box<Stroke> {
    let erase = t == TOOL_ERASER;
    let texture = if !erase || round {
        t
    } else {
        loop {
            let k = ToolKind((rnd() % PAGE_TOOLS as u32) as i32);
            if k != TOOL_ERASER {
                break k;
            }
        }
    };
    let mut prm = ToolParams::default();
    tool_params_default(texture, &mut prm);
    if erase && round {
        prm.size_min_mm = prm.size_max_mm.max(1.0); // (big enough to cover ink)
    }
    let seed = if erase { erase_seed(texture, rnd()) } else { rnd() & 0xFFFFFF };
    let mut s = stroke_new(t, &prm, seed);
    let (mut x, mut y) = (frand(0.0, w as f32), frand(0.0, h as f32));
    let mut ang = frand(0.0, 6.28);
    let step = frand(2.0, 14.0);
    for k in 0..n {
        let q = PenSample { x, y, pressure: frand(0.2, 1.0), tilt_x: frand(-40.0, 40.0), tilt_y: frand(-40.0, 40.0), t_ms: k * 6 };
        stroke_append(&mut s, &q, DPI);
        ang += frand(-0.5, 0.5);
        x = fmla(ang.cos(), step, x);
        y = fmla(ang.sin(), step, y);
    }
    s
}

fn ink(w: i32, h: i32) -> Box<Stroke> {
    let t = ToolKind((rnd() % PAGE_TOOLS as u32) as i32);
    let t = if t == TOOL_ERASER { TOOL_BALLPOINT } else { t };
    wander(w, h, t, false, 2 + rnd() % 40)
}

// A page of `layers` user layers, as the editor writes them: in each, ink, the precise eraser scoped to the layer (its
// floor in ext[1], 0 in the bottom layer), white ink unscoped now and then, and in some a lasso group (a floor marker of
// its own inside the layer, and erasure scoped to it). Floors are handed out in order, 1 up.
fn layered_page(w: i32, h: i32, paper: PaperKind, layers: usize, per: usize) -> Box<Page> {
    let mut p = page_new(w, h, paper);
    let mut next = 1u8;
    for l in 0..layers {
        let g = if l == 0 {
            0
        } else {
            next += 1;
            page_add(&mut p, layer_marker_new(next - 1));
            next - 1
        };
        for _ in 0..per {
            match rnd() % 6 {
                0 => {
                    let mut e = wander(w, h, TOOL_ERASER, true, 2 + rnd() % 30);
                    e.ext[1] = g;
                    page_add(&mut p, e);
                }
                1 => page_add(&mut p, wander(w, h, TOOL_ERASER, false, 2 + rnd() % 30)),
                _ => page_add(&mut p, ink(w, h)),
            }
        }
        if rnd() % 3 == 0 {
            let lg = next;
            next += 1;
            page_add(&mut p, floor_marker_new(lg));
            page_add(&mut p, ink(w, h));
            let mut e = wander(w, h, TOOL_ERASER, rnd() % 2 == 0, 2 + rnd() % 30);
            e.ext[1] = lg;
            page_add(&mut p, e);
        }
    }
    p
}

fn copy_stroke(s: &Stroke) -> Box<Stroke> {
    let mut c = stroke_new(s.tool, &s.params, s.seed);
    c.ext = s.ext;
    for q in &s.pts {
        stroke_append(&mut c, q, DPI);
    }
    c
}
fn copy_page(p: &Page) -> Box<Page> {
    let mut q = page_new(p.w, p.h, p.paper);
    for s in &p.strokes {
        page_add(&mut q, copy_stroke(s));
    }
    q.layers = p.layers.clone();
    q
}

fn render(p: &Page) -> Vec<u8> {
    let mut c = canvas(p.w, p.h);
    page_render(&mut c, p, whole(p), DPI);
    c.px
}

fn mask_of(p: &Page, which: &[usize]) -> Rc<TileMask> {
    let mut m = tile_mask_new(p.w, p.h).unwrap();
    for &i in which {
        stroke_mark_tiles(&mut m, &p.strokes[i], DPI);
    }
    tile_mask_seal(&mut m);
    Rc::new(m)
}

fn paper_tiles(c: &mut Canvas, p: &Page, r: Rect, dpi: f32, mask: Option<&Rc<TileMask>>) {
    match mask {
        None => page_paper_render(c, p, r, dpi),
        Some(m) => {
            let mut y = r.y;
            while y < r.y + r.h {
                let h = (y / MASK_TILE + 1) * MASK_TILE - y;
                let h = h.min(r.y + r.h - y);
                let mut from = r.x;
                while let Some((x0, x1)) = tile_mask_run(m, y, from, r.x + r.w) {
                    page_paper_render(c, p, Rect { x: x0, y, w: x1 - x0, h }, dpi);
                    from = x1;
                }
                y += h;
            }
        }
    }
}

// ---- render_layers as it was before floors (1.1 to 2.0.0-beta.1; test_lasso_render.rs keeps the same copy) ----
fn frozen_flat(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, layers: i32, mask: Option<&Rc<TileMask>>) {
    let saved = c.clip;
    let r = rect_intersect(region, saved);
    if rect_is_empty(r) {
        return;
    }
    let n = p.strokes.len();
    let meets = |s: &Stroke| mask.is_none_or(|m| tile_mask_hits(m, rect_intersect(s.bbox, r)));
    let mut u = RECT_EMPTY;
    if (layers & PAGE_LAYER_PAPER) != 0 && (layers & PAGE_LAYER_INK) != 0 {
        for i in 0..n {
            if stroke_is_erase(&p.strokes[i]) && meets(&p.strokes[i]) {
                u = rect_union(u, rect_intersect(p.strokes[i].bbox, r));
            }
        }
    }
    let mut copy: Option<Vec<u8>> = None;
    if !rect_is_empty(u) {
        copy = Some(Vec::with_capacity(u.w as usize * u.h as usize));
    }
    if (layers & PAGE_LAYER_PAPER) != 0 {
        paper_tiles(c, p, r, dpi, mask);
    }
    if (layers & PAGE_LAYER_INK) == 0 {
        return;
    }
    let copy: Option<Rc<Vec<u8>>> = copy.map(|mut room| {
        for y in 0..u.h {
            let at = ((u.y + y) * c.stride + u.x) as usize;
            room.extend_from_slice(&c.px[at..at + u.w as usize]);
        }
        Rc::new(room)
    });
    let mut b = BrushState::default();
    for i in 0..n {
        let s: &Stroke = &p.strokes[i];
        if (s.tool.0 as u32) >= TOOL_COUNT as u32 || !rect_overlaps(s.bbox, r) || !meets(s) {
            continue;
        }
        canvas_set_clip(c, if copy.is_some() && stroke_is_erase(s) { u } else { r });
        stroke_brush_begin(&mut b, s, dpi, copy.clone(), u.x, u.y, u.w);
        b.mask = mask.cloned();
        for k in 0..s.pts.len() {
            brush_add(&mut b, c, &s.pts[k]);
        }
    }
    c.clip = saved;
}

// ---- render_layers as it was before user layers (2.0.0-beta.2 to 2.3: floors, every stroke drawn, a room per floor),
// without the compaction pieces, the out-of-memory halves and page_render_from's start ----
fn frozen_23(c: &mut Canvas, p: &Page, region: Rect, dpi: f32, layers: i32, mask: Option<&Rc<TileMask>>) {
    let saved = c.clip;
    let r = rect_intersect(region, saved);
    if rect_is_empty(r) {
        return;
    }
    let n = p.strokes.len();
    let meets = |s: &Stroke| mask.is_none_or(|m| tile_mask_hits(m, rect_intersect(s.bbox, r)));
    let floors = page_floors(p);
    let fl = floors.as_deref();
    let mut u = RECT_EMPTY;
    if (layers & PAGE_LAYER_PAPER) != 0 && (layers & PAGE_LAYER_INK) != 0 {
        for i in 0..n {
            if stroke_is_erase(&p.strokes[i]) && meets(&p.strokes[i]) && floor_of(p, fl, i) == 0 {
                u = rect_union(u, rect_intersect(p.strokes[i].bbox, r));
            }
        }
    }
    let mut ug: Vec<Rect> = Vec::new();
    let mut snaps: Vec<Option<Rc<Vec<u8>>>> = Vec::new();
    if fl.is_some() && (layers & PAGE_LAYER_INK) != 0 {
        ug = vec![RECT_EMPTY; FLOOR_LAYERS];
        for i in 0..n {
            let g = floor_of(p, fl, i) as usize;
            if g != 0 && meets(&p.strokes[i]) {
                ug[g] = rect_union(ug[g], rect_intersect(p.strokes[i].bbox, r));
            }
        }
        snaps = vec![None; FLOOR_LAYERS];
    }
    let mut copy: Option<Vec<u8>> = None;
    if !rect_is_empty(u) {
        copy = Some(Vec::with_capacity(u.w as usize * u.h as usize));
    }
    if (layers & PAGE_LAYER_PAPER) != 0 {
        paper_tiles(c, p, r, dpi, mask);
    }
    if (layers & PAGE_LAYER_INK) == 0 {
        return;
    }
    let copy: Option<Rc<Vec<u8>>> = copy.map(|mut room| {
        for y in 0..u.h {
            let at = ((u.y + y) * c.stride + u.x) as usize;
            room.extend_from_slice(&c.px[at..at + u.w as usize]);
        }
        Rc::new(room)
    });
    let mut b = BrushState::default();
    for i in 0..n {
        let s: &Stroke = &p.strokes[i];
        if let Some(f) = fl {
            let g = s.ext[1] as usize;
            if g != 0 && f.at[g] == i as i32 && !rect_is_empty(ug[g]) {
                let q = ug[g];
                let mut room = Vec::with_capacity(q.w as usize * q.h as usize);
                for y in 0..q.h {
                    let at = ((q.y + y) * c.stride + q.x) as usize;
                    room.extend_from_slice(&c.px[at..at + q.w as usize]);
                }
                snaps[g] = Some(Rc::new(room));
            }
        }
        if (s.tool.0 as u32) >= TOOL_COUNT as u32 || !rect_overlaps(s.bbox, r) || !meets(s) {
            continue;
        }
        let g = floor_of(p, fl, i) as usize;
        let (clip, rest, rx, ry, rstride) = if g != 0 {
            let q = ug[g];
            (q, snaps[g].clone(), q.x, q.y, q.w)
        } else {
            (if copy.is_some() && stroke_is_erase(s) { u } else { r }, copy.clone(), u.x, u.y, u.w)
        };
        canvas_set_clip(c, clip);
        stroke_brush_begin(&mut b, s, dpi, rest, rx, ry, rstride);
        b.mask = mask.cloned();
        for k in 0..s.pts.len() {
            brush_add(&mut b, c, &s.pts[k]);
        }
    }
    c.clip = saved;
}

type Frozen = fn(&mut Canvas, &Page, Rect, f32, i32, Option<&Rc<TileMask>>);

// The three ways a page is drawn (whole, masked over a canvas of something else, the ink layer alone), by this renderer
// (None) or a frozen one.
fn draws(p: &Page, which: &[usize], old: Option<Frozen>) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (w, h) = (p.w, p.h);
    let m = mask_of(p, which);
    let mut a = canvas(w, h);
    let mut b = canvas(w, h);
    canvas_fill(&mut b, whole(p), 0x55);
    let mut c = canvas(w, h);
    match old {
        Some(f) => {
            f(&mut a, p, whole(p), DPI, PAGE_LAYER_ALL, None);
            f(&mut b, p, whole(p), DPI, PAGE_LAYER_ALL, Some(&m));
            f(&mut c, p, whole(p), DPI, PAGE_LAYER_INK, None);
        }
        None => {
            page_render(&mut a, p, whole(p), DPI);
            page_render_tiles(&mut b, p, whole(p), &m, DPI);
            page_render_layers(&mut c, p, whole(p), DPI, PAGE_LAYER_INK);
        }
    }
    (a.px, b.px, c.px)
}

const PAPERS: [PaperKind; 5] = [PAPER_BLANK, PAPER_NARROW, PAPER_DOTS, PAPER_MUSIC, PAPER_GRID];

// ---- tests ----

// Pages without user layers (the lasso's floors on some) draw as the renderer before layers draws them, and as
// page_render_every_layer does; their bytes go through the reader and the writer unchanged, with no stroke more.
fn unlayered_pages_as_before() {
    let mut same = 0;
    for k in 0..120u32 {
        SEED.store(0x408_000 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let mut p = layered_page(160, 200, paper, 1, 6 + (rnd() % 24) as usize);
        if k % 4 == 3 {
            // dead markers (floor 0) and a stray flag on one: no layer either
            let at = rnd() as i32 % (p.strokes.len() as i32 + 1);
            let mut m = layer_marker_new(1);
            m.ext[1] = 0;
            page_insert(&mut p, at, m);
        }
        check!(page_stack(&p).len() == 1 && p.layers.is_none());
        let which: Vec<usize> = (0..p.strokes.len()).filter(|_| rnd() % 5 == 0).collect();
        if draws(&p, &which, None) == draws(&p, &which, Some(frozen_23)) {
            same += 1;
        } else {
            eprintln!("  page {k} draws differently");
        }
        let mut e = canvas(p.w, p.h);
        page_render_every_layer(&mut e, &p, whole(&p), DPI);
        check!(e.px == render(&p));
        let mut a = Vec::new();
        check!(page_serialize(&p, &mut a) == 0);
        check!(u32::from_le_bytes([a[16], a[17], a[18], a[19]]) as usize == p.strokes.len());
        let mut back = None;
        check!(page_deserialize(&a, &mut back) == 0);
        let back = back.unwrap();
        check!(back.strokes.len() == p.strokes.len() && back.layers.is_none());
        let mut b = Vec::new();
        check!(page_serialize(&back, &mut b) == 0 && a == b);
    }
    check!(same == 120);
}

// With every layer shown, a layered page draws as 2.0.0-beta.2 to 2.3 draw it (their renderer, a frozen copy here): its
// erasing is the floor rule they know. And as 1.1 to 2.0.0-beta.1 draw it (the renderer before floors): flat, as this
// renderer draws the page with every floor byte zeroed (each layer's erasing reaching the layers below too), the layers in
// their order.
fn layered_pages_in_older_renderers() {
    let (mut same, mut flat) = (0, 0);
    for k in 0..120u32 {
        SEED.store(0x408_100 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let p = layered_page(160, 200, paper, 2 + (k as usize % 15), 3 + (rnd() % 6) as usize);
        check!(page_stack(&p).len() == 2 + (k as usize % 15));
        let which: Vec<usize> = (0..p.strokes.len()).filter(|_| rnd() % 5 == 0).collect();
        if draws(&p, &which, None) == draws(&p, &which, Some(frozen_23)) {
            same += 1;
        } else {
            eprintln!("  page {k}: not as 2.3 draws it");
        }
        let mut z = copy_page(&p);
        for s in z.strokes.iter_mut() {
            s.ext[1] = 0;
        }
        if draws(&z, &which, None) == draws(&p, &which, Some(frozen_flat)) {
            flat += 1;
        } else {
            eprintln!("  page {k}: not flat before floors");
        }
    }
    check!(same == 120 && flat == 120);
}

// Until the editor's layer controls ship, a hidden layer draws (LAYERS_HIDE off): every drawing (whole, tiles, ink
// layer) is page_render_every_layer's and the older renderer's, so nothing a `layr` chunk hides is out of sight. With
// the switch on, a hidden layer is left out of every drawing, and the layers above it draw as on the page without its
// strokes: their floors are what is shown below them. Older renderers show it (as page_render_every_layer draws it). The
// bottom layer hides too.
fn hidden_layers() {
    check!(!LAYERS_HIDE && !layers_hide());
    for k in 0..20u32 {
        SEED.store(0x408_210 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let mut p = layered_page(160, 200, paper, 2 + (k as usize % 6), 3 + (rnd() % 6) as usize);
        let st = page_stack(&p);
        let g = st[rnd() as usize % st.len()].g;
        let mut shown = canvas(p.w, p.h);
        page_render_every_layer(&mut shown, &p, whole(&p), DPI);
        let which: Vec<usize> = (0..p.strokes.len()).filter(|_| rnd() % 5 == 0).collect();
        let before = draws(&p, &which, None);
        check!(page_layer_set_hidden(&mut p, g, true) && page_stack(&p).iter().any(|r| r.hidden));
        let now = draws(&p, &which, None);
        let mut old = canvas(p.w, p.h);
        frozen_23(&mut old, &p, whole(&p), DPI, PAGE_LAYER_ALL, None);
        check!(now == before && now.0 == shown.px && old.px == shown.px);
    }
    hiding(hidden_layers_left_out);
}

fn hidden_layers_left_out() {
    let mut ok = 0;
    for k in 0..80u32 {
        SEED.store(0x408_200 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let mut p = layered_page(160, 200, paper, 2 + (k as usize % 6), 3 + (rnd() % 6) as usize);
        let stack = page_stack(&p);
        let h = &stack[rnd() as usize % stack.len()];
        check!(page_layer_set_hidden(&mut p, h.g, true));
        check!(page_stack(&p).iter().all(|r| r.hidden == (r.g == h.g)));
        // the page without its strokes (its marker kept, which draws nothing)
        let mut q = copy_page(&p);
        q.layers = None;
        let keep = if h.g == 0 { h.start..h.end } else { h.start + 1..h.end };
        let mut i = q.strokes.len();
        while i > 0 {
            i -= 1;
            if keep.contains(&i) {
                drop(page_remove(&mut q, i as i32));
            }
        }
        let which: Vec<usize> = (0..p.strokes.len()).filter(|_| rnd() % 5 == 0).collect();
        let which_q: Vec<usize> = which.iter().filter(|&&i| !keep.contains(&i)).map(|&i| if i >= keep.end { i - keep.len() } else { i }).collect();
        let now = draws(&p, &which, None);
        let mut shown = canvas(p.w, p.h);
        page_render_every_layer(&mut shown, &p, whole(&p), DPI);
        let mut old = canvas(p.w, p.h);
        frozen_23(&mut old, &p, whole(&p), DPI, PAGE_LAYER_ALL, None);
        // (the masked drawings differ by the tiles of the removed strokes, so the whole and ink drawings are compared)
        let without = draws(&q, &which_q, None);
        if now.0 == without.0 && now.2 == without.2 && old.px == shown.px {
            ok += 1;
        } else {
            eprintln!("  page {k}: hidden layer {} drawn wrong", h.g);
        }
        // tile-masked over the page as drawn, it gives the whole drawing
        let m = mask_of(&p, &which);
        let mut t = canvas(p.w, p.h);
        page_render(&mut t, &p, whole(&p), DPI);
        page_render_tiles(&mut t, &p, whole(&p), &m, DPI);
        check!(t.px == now.0);
    }
    check!(ok == 80);
}

// A page whose `layr` says its top layer is hidden, with ink added after it (where the editor and older versions add
// it): until the editor's layer controls ship every stroke draws, on the screen, in tiles and in the ink layer, as on
// the page with no `layr` chunk, and the page written and read back keeps its hidden flag and still draws it all.
fn ink_after_a_hidden_top_layer_shows() {
    for paper in PAPERS {
        let mut flat = page_new(200, 160, paper);
        page_add(&mut flat, line(TOOL_BALLPOINT, 20.0, 40.0, 180.0, 40.0, 1.0, 31));
        page_add(&mut flat, layer_marker_new(1));
        page_add(&mut flat, line(TOOL_FINELINER, 20.0, 80.0, 180.0, 80.0, 1.0, 32));
        let mut p = copy_page(&flat);
        check!(page_layer_set_hidden(&mut p, 1, true));
        page_add(&mut p, line(TOOL_MARKER, 100.0, 20.0, 100.0, 140.0, 3.0, 33));
        page_add(&mut flat, line(TOOL_MARKER, 100.0, 20.0, 100.0, 140.0, 3.0, 33));
        check!(page_stack(&p).last().is_some_and(|r| r.hidden && r.end == p.strokes.len()));
        let all: Vec<usize> = (0..p.strokes.len()).collect();
        check!(draws(&p, &all, None) == draws(&flat, &all, None));
        let mut b: Vec<u8> = Vec::new();
        let mut back: Option<Box<Page>> = None;
        check!(page_serialize(&p, &mut b) == 0 && page_deserialize(&b, &mut back) == 0);
        check!(back.as_ref().is_some_and(|q| page_stack(q).last().is_some_and(|r| r.hidden) && render(q) == render(&flat)));
        if let Some(q) = back {
            page_free(q);
        }
        // with the switch on, the new ink is in the hidden layer, and goes out of sight with it
        check!(hiding(|| render(&p)) != render(&flat));
    }
}

// Merging a layer into the one below (its marker's LAYER_FLAG cleared) and the bottom layer's normalisation (a marker put
// first and its precise erasure scoped to it; a first marker taken out and its erasure plain again) draw the same bytes.
fn merge_and_normalisation_draw_the_same() {
    let mut ok = 0;
    for k in 0..60u32 {
        SEED.store(0x408_300 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let p = layered_page(160, 200, paper, 2 + (k as usize % 5), 3 + (rnd() % 6) as usize);
        let before = render(&p);
        let n = page_stack(&p).len();
        let mut good = true;
        // merging, from the top down
        let mut m = copy_page(&p);
        for r in page_stack(&p).iter().rev().filter(|r| r.g != 0) {
            check!(page_layer_merge_down(&mut m, r.g));
            good &= render(&m) == before;
        }
        check!(page_stack(&m).len() == 1 && !page_layer_merge_down(&mut m, 0));
        // the bottom layer given a marker: the same, one layer more (an empty bottom), its precise erasure scoped
        let mut b = copy_page(&p);
        let g = 200u8;
        check!(page_layers_give_bottom_marker(&mut b, g));
        good &= render(&b) == before;
        let st = page_stack(&b);
        check!(st.len() == n + 1 && st[0].end == 0 && st[1].g == g && st[1].start == 0);
        // (its precise erasure that restored toward the paper now toward the marker's floor; the rest as it was, white
        // ink unscoped)
        check!(b.strokes[1..st[1].end].iter().zip(&p.strokes).all(|(x, y)| {
            if stroke_is_precise_erase(y) && y.ext[1] == 0 { x.ext[1] == g } else { x.ext == y.ext }
        }));
        // and taken out again: the page as it was
        check!(page_layers_drop_first_marker(&mut b));
        good &= render(&b) == before;
        check!(b.strokes.len() == p.strokes.len() && b.strokes.iter().zip(&p.strokes).all(|(x, y)| x.ext == y.ext));
        check!(!page_layers_drop_first_marker(&mut b));
        if good {
            ok += 1;
        } else {
            eprintln!("  page {k}: merged or normalised, it draws otherwise");
        }
    }
    check!(ok == 60);
}

fn line(t: ToolKind, x0: f32, y0: f32, x1: f32, y1: f32, size_mm: f32, seed: u32) -> Box<Stroke> {
    let mut prm = ToolParams::default();
    tool_params_default(t, &mut prm);
    prm.size_min_mm = size_mm;
    prm.size_max_mm = size_mm;
    let mut s = stroke_new(t, &prm, seed);
    for k in 0..=20 {
        let f = k as f32 / 20.0;
        stroke_append(&mut s, &PenSample { x: x0 + (x1 - x0) * f, y: y0 + (y1 - y0) * f, pressure: 0.8, t_ms: k * 8, ..Default::default() }, DPI);
    }
    s
}

// White ink in an upper layer is a colour: written unscoped, it paints the paper over the lower layer's ink, and the
// layers above it still draw over it. The precise eraser of that layer, in the same place, takes only its own layer's
// ink and shows the lower layer's again. Older versions draw the white ink the same.
fn white_ink_paints_the_eraser_erases() {
    for paper in [PAPER_BLANK, PAPER_NARROW] {
        let at = (100 * 240 + 120) as usize;
        let mut base = page_new(240, 200, paper);
        page_add(&mut base, line(TOOL_MARKER, 30.0, 100.0, 210.0, 100.0, 3.0, 11));
        page_add(&mut base, layer_marker_new(1));
        page_add(&mut base, line(TOOL_BALLPOINT, 120.0, 40.0, 120.0, 160.0, 1.0, 12));
        let mut paper_c = canvas(240, 200);
        page_paper_render(&mut paper_c, &base, whole(&base), DPI);
        let lower = {
            let mut q = page_new(240, 200, paper);
            page_add(&mut q, line(TOOL_MARKER, 30.0, 100.0, 210.0, 100.0, 3.0, 11));
            render(&q)
        };
        // white ink (the ballpoint's texture) across both lines, unscoped
        let mut w = copy_page(&base);
        page_add(&mut w, line(TOOL_ERASER, 60.0, 100.0, 180.0, 100.0, 4.0, erase_seed(TOOL_BALLPOINT, 7)));
        check!(!stroke_is_precise_erase(&w.strokes[3]) && w.strokes[3].ext[1] == 0);
        let wp = render(&w);
        check!(wp[at] == paper_c.px[at] && lower[at] < paper_c.px[at]);
        let mut old = canvas(240, 200);
        frozen_flat(&mut old, &w, whole(&w), DPI, PAGE_LAYER_ALL, None);
        check!(old.px == wp);
        // a layer above draws over the white
        let mut w2 = copy_page(&w);
        page_add(&mut w2, layer_marker_new(2));
        page_add(&mut w2, line(TOOL_FINELINER, 40.0, 100.0, 200.0, 100.0, 0.6, 13));
        check!(render(&w2)[at] < paper_c.px[at]);
        // the precise eraser of layer 1, the same path: the lower ink comes back, layer 1's ballpoint goes
        let mut e = copy_page(&base);
        let mut er = line(TOOL_ERASER, 60.0, 100.0, 180.0, 100.0, 4.0, erase_seed(TOOL_ERASER, 7));
        er.ext[1] = 1;
        check!(stroke_is_precise_erase(&er));
        page_add(&mut e, er);
        let ep = render(&e);
        check!(ep[at] == lower[at]);
        // (around the eraser's core every pixel is at least as dark as the lower layer alone draws it)
        check!(ep.iter().zip(&lower).all(|(a, b)| a <= b));
    }
}

// The highlighter and every darken-only ink over a lower layer composite over what is drawn below them, as on a page
// without layers (the marker draws nothing); over a hidden lower layer, over the paper alone.
fn darken_only_over_a_lower_layer() {
    for paper in PAPERS {
        let mut flat = page_new(200, 160, paper);
        page_add(&mut flat, line(TOOL_BALLPOINT, 20.0, 80.0, 180.0, 80.0, 1.0, 21));
        page_add(&mut flat, line(TOOL_HIGHLIGHTER, 30.0, 80.0, 170.0, 84.0, 5.0, 22));
        page_add(&mut flat, line(TOOL_MARKER, 100.0, 20.0, 100.0, 140.0, 3.0, 23));
        let mut p = copy_page(&flat);
        page_insert(&mut p, 1, layer_marker_new(1));
        check!(render(&p) == render(&flat));
        check!(page_layer_set_hidden(&mut p, 0, true));
        // (drawn while LAYERS_HIDE is off, as before it was hidden)
        check!(render(&p) == render(&flat));
        let mut upper = page_new(200, 160, paper);
        page_add(&mut upper, copy_stroke(&flat.strokes[1]));
        page_add(&mut upper, copy_stroke(&flat.strokes[2]));
        check!(hiding(|| render(&p)) == render(&upper));
    }
}

// The layers: the bottom one always, then one per layer marker that opens one (the first of its floor); a lasso marker,
// a dead marker or a second marker of a floor opens none. The insertion point is the next layer's marker, or the end.
fn runs_and_the_insertion_point() {
    let mut p = page_new(200, 200, PAPER_BLANK);
    check!(page_stack(&p) == vec![LayerRun { g: 0, start: 0, end: 0, hidden: false, opacity: 255, name: String::new() }]);
    check!(page_insertion_point(&p, 0) == 0);
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 10.0, 90.0, 10.0, 0.5, 1)); // 0
    page_add(&mut p, floor_marker_new(4)); // 1: a lasso group's
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 20.0, 90.0, 20.0, 0.5, 2)); // 2
    page_add(&mut p, layer_marker_new(7)); // 3: layer 7
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 30.0, 90.0, 30.0, 0.5, 3)); // 4
    let mut dead = layer_marker_new(9);
    dead.ext[1] = 0;
    page_add(&mut p, dead); // 5: dead
    page_add(&mut p, layer_marker_new(4)); // 6: a second marker of floor 4 opens nothing
    page_add(&mut p, layer_marker_new(2)); // 7: layer 2
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 40.0, 90.0, 40.0, 0.5, 4)); // 8
    check!(is_layer_marker(&p.strokes[3]) && !is_layer_marker(&p.strokes[1]) && !is_layer_marker(&p.strokes[5]));
    let st = page_stack(&p);
    let runs: Vec<(u8, usize, usize)> = st.iter().map(|r| (r.g, r.start, r.end)).collect();
    check!(runs == vec![(0, 0, 3), (7, 3, 7), (2, 7, 9)]);
    check!(page_insertion_point(&p, 0) == 3 && page_insertion_point(&p, 7) == 7 && page_insertion_point(&p, 2) == 9);
    check!(page_insertion_point(&p, 4) == 9 && page_insertion_point(&p, 99) == 9);
    // names and eyes from `layr`
    check!(page_layer_set_name(&mut p, 7, "Sketch") && page_layer_set_hidden(&mut p, 2, true));
    check!(!page_layer_set_name(&mut p, 7, &"x".repeat(LAYER_NAME_MAX + 1)));
    let st = page_stack(&p);
    check!(st[1].name == "Sketch" && !st[1].hidden && st[2].hidden && st[2].name.is_empty());
    check!(page_layer_entry(&p, 7).is_some_and(|e| e.opacity == 255));
    // the new marker
    let m = layer_marker_new(5);
    check!(is_floor_marker(&m) && m.ext == [0, 5, LAYER_FLAG] && m.seed == 0 && stroke_tip(&m) == 0);
    check!(LAYERS_MAX == 16 && FLOOR_LAYERS - 1 - (LAYERS_MAX - 1) >= 239);
}

// A layer's floor is never given to a lasso group or another layer: layers_in_use marks every marker on the page, and
// history_layers_in_use the marker of a layer deleted (held by its undo step).
fn floors_never_handed_out_twice() {
    let mut p = page_new(200, 200, PAPER_BLANK);
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 10.0, 90.0, 10.0, 0.5, 1));
    page_add(&mut p, layer_marker_new(3));
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 20.0, 90.0, 20.0, 0.5, 2));
    page_add(&mut p, layer_marker_new(8));
    page_add(&mut p, line(TOOL_PENCIL, 10.0, 30.0, 90.0, 30.0, 0.5, 3));
    let mut busy = [false; FLOOR_LAYERS];
    layers_in_use(&p, &mut busy);
    check!(busy[0] && busy[3] && busy[8] && busy.iter().filter(|&&b| b).count() == 3);
    // layer 8 deleted (its marker and run), one undo step: still taken
    let mut h = History::default();
    history_init(&mut h);
    let run = page_remove(&mut p, 4);
    let marker = page_remove(&mut p, 3);
    history_push_erase(&mut h, &[3, 4], vec![marker, run]);
    let mut busy = [false; FLOOR_LAYERS];
    layers_in_use(&p, &mut busy);
    check!(!busy[8]);
    history_layers_in_use(&h, &mut busy);
    check!(busy[3] && busy[8]);
    // and its `layr` entry outlives the marker while the step holds it
    check!(page_layer_set_hidden(&mut p, 8, true) && page_layer_set_name(&mut p, 3, "Top"));
    page_layers_hold(&mut p, &busy);
    check!(p.layers.as_deref().is_some_and(|t| layer_table_holds(t, 8) && !layer_table_holds(t, 9)));
    let d = layr_data(&p).unwrap();
    check!(d == [LAYR_VERSION, 0, 2, 8, LAYER_HIDDEN, 255, 0, 3, 0, 255, 3, b'T', b'o', b'p'] || d == [LAYR_VERSION, 0, 2, 3, 0, 255, 3, b'T', b'o', b'p', 8, LAYER_HIDDEN, 255, 0]);
    page_layers_hold(&mut p, &[false; FLOOR_LAYERS]);
    check!(layr_data(&p).unwrap() == [LAYR_VERSION, 0, 1, 3, 0, 255, 3, b'T', b'o', b'p']);
}

// The canvas under a layer, captured at its marker in the drawing of the page, and the page drawn again from it (the
// layer and the ones above alone) give a whole drawing's pixels, hidden layers and all.
fn capture_and_redraw_from_a_floor() {
    let mut ok = 0;
    for k in 0..40u32 {
        SEED.store(0x408_400 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let mut p = layered_page(160, 200, paper, 2 + (k as usize % 6), 3 + (rnd() % 6) as usize);
        if k % 2 == 1 {
            let st = page_stack(&p);
            let g = st[rnd() as usize % st.len()].g;
            page_layer_set_hidden(&mut p, g, true);
        }
        let full = render(&p);
        let mut paper_c = canvas(p.w, p.h);
        page_paper_render(&mut paper_c, &p, whole(&p), DPI);
        let pr = Rc::new(paper_c.px.clone());
        let mut good = true;
        for r in page_stack(&p) {
            let mut c = canvas(p.w, p.h);
            let mut under = canvas(p.w, p.h);
            page_render_capture(&mut c, &p, whole(&p), DPI, r.start, &mut under);
            good &= c.px == full;
            // under is the page without this layer and the ones above it
            let mut below = copy_page(&p);
            while below.strokes.len() > r.start {
                let last = below.strokes.len() as i32 - 1;
                drop(page_remove(&mut below, last));
            }
            good &= under.px == render(&below);
            let mut again = canvas(p.w, p.h);
            canvas_fill(&mut again, whole(&p), 0x33);
            good &= page_render_from_floor(&mut again, &p, whole(&p), DPI, &under, r.start, Some((&pr, p.w)));
            good &= again.px == full;
        }
        // past the last stroke: the whole drawing
        let mut c = canvas(p.w, p.h);
        let mut under = canvas(p.w, p.h);
        page_render_capture(&mut c, &p, whole(&p), DPI, usize::MAX, &mut under);
        good &= under.px == full;
        if good {
            ok += 1;
        } else {
            eprintln!("  page {k}: the capture or the redraw from a floor differs");
        }
    }
    check!(ok == 40);
}

// A page whose every layer erases the same place: the copies take turns in rooms by the spans they are needed over, so
// 16 layers take the bytes one layer takes, and so do the floors a merge down leaves (unflagged markers now, as the
// lasso's). A lasso group's floor inside a layer's span (its erasing before the layer's) takes a room more, the same
// for 2 layers as for 16; one after its layer's erasing takes turns with the rest. White ink in an upper layer
// restores toward the paper there, so then the paper copy and the floors need two rooms, the same for 2 layers as for
// 16. Floors whose spans all meet (groups pasted inside one another, each erased across the page) would need a room
// each: past two canvases the region is drawn in halves, so no page takes more. Every page draws as the renderer of a
// room per floor does.
fn layer_floors_share_one_room() {
    // (`group`: 0 none, 1 inside the middle layer's span, 2 after it)
    let page_of = |layers: usize, group: u32, white: bool| {
        let mut p = page_new(400, 400, PAPER_NARROW);
        for l in 0..layers {
            if l > 0 {
                page_add(&mut p, layer_marker_new(l as u8));
            }
            let y = 20.0 + 22.0 * l as f32;
            page_add(&mut p, line(TOOL_MARKER, 20.0, y, 380.0, y, 3.0, 100 + l as u32));
            let lasso = |p: &mut Page| {
                page_add(p, floor_marker_new(100));
                page_add(p, line(TOOL_BALLPOINT, 200.0, 20.0, 200.0, 380.0, 1.0, 9));
                let mut e = line(TOOL_ERASER, 150.0, 300.0, 250.0, 300.0, 4.0, erase_seed(TOOL_PENCIL, 8));
                e.ext[1] = 100;
                page_add(p, e);
            };
            if group == 1 && l == layers / 2 {
                lasso(&mut p);
            }
            let mut e = line(TOOL_ERASER, 40.0, 40.0, 360.0, 360.0, 6.0, erase_seed(TOOL_ERASER, 7));
            e.ext[1] = l as u8;
            page_add(&mut p, e);
            if group == 2 && l == layers / 2 {
                lasso(&mut p);
            }
        }
        if white {
            page_add(&mut p, line(TOOL_ERASER, 40.0, 360.0, 360.0, 40.0, 2.0, erase_seed(TOOL_BALLPOINT, 9)));
        }
        p
    };
    let rooms = |p: &Page| {
        let mut c = canvas(p.w, p.h);
        page_render(&mut c, p, whole(p), DPI);
        let mut old = canvas(p.w, p.h);
        frozen_23(&mut old, p, whole(p), DPI, PAGE_LAYER_ALL, None);
        check!(c.px == old.px);
        let bytes = page_render_room_bytes();
        check!(bytes <= 2 * (p.w * p.h) as usize);
        bytes
    };
    let one = rooms(&page_of(1, 0, false));
    let two = rooms(&page_of(2, 0, false));
    let sixteen = rooms(&page_of(LAYERS_MAX, 0, false));
    check!(one > 0 && two == one && sixteen == one);
    // merged down, every layer into the bottom one
    let mut merged = page_of(LAYERS_MAX, 0, false);
    for g in (1..LAYERS_MAX as u8).rev() {
        check!(page_layer_merge_down(&mut merged, g));
    }
    check!(page_stack(&merged).len() == 1 && page_layered(&merged));
    let merged_b = rooms(&merged);
    check!(merged_b == one);
    let two_n = rooms(&page_of(2, 1, false));
    let sixteen_n = rooms(&page_of(LAYERS_MAX, 1, false));
    check!(two_n > two && sixteen_n == two_n && sixteen_n - sixteen == two_n - two);
    check!(rooms(&page_of(2, 2, false)) == two && rooms(&page_of(LAYERS_MAX, 2, false)) == sixteen);
    let two_w = rooms(&page_of(2, 0, true));
    let sixteen_w = rooms(&page_of(LAYERS_MAX, 0, true));
    check!(two_w > two && sixteen_w == two_w);
    // six groups inside one another, each erased across the page: six page-size copies, past the budget, so drawn in
    // halves; their bytes are summed before any is taken (rooms() fails on the 960,000 bytes taking them first would take)
    let mut nest = page_new(400, 400, PAPER_NARROW);
    page_add(&mut nest, line(TOOL_MARKER, 20.0, 200.0, 380.0, 200.0, 3.0, 1));
    for g in 101..=106u8 {
        page_add(&mut nest, floor_marker_new(g));
        page_add(&mut nest, line(TOOL_FOUNTAIN, 20.0, 30.0 + 50.0 * (g - 100) as f32, 380.0, 60.0 * (g - 100) as f32, 1.5, g as u32));
    }
    for g in (101..=106u8).rev() {
        let mut e = line(TOOL_ERASER, 30.0, 30.0, 370.0, 370.0, 30.0, erase_seed(TOOL_ERASER, g as u32));
        e.ext[1] = g;
        page_add(&mut nest, e);
    }
    let nested = rooms(&nest);
    eprintln!("  rooms: 1 layer {one}, 2 layers {two}, 16 layers {sixteen}, 16 merged down {merged_b}; a group inside a layer {two_n} / {sixteen_n}; white ink on top {two_w} / {sixteen_w}; six groups inside one another {nested} bytes");
}

// ---- the editor's render API (S0): spans, captures, pieces, the stack, masks ----

// The pointwise contract the editor's layers stand on (and tile redraws, pieces and undo patches before them): a stroke
// changes a pixel by what that pixel was (and the stroke's own copy of it, its solid shadow, and the same pixel of what
// it restores toward), never by its neighbours. So a stroke drawn over two canvases that differ at scattered pixels
// leaves them differing at those pixels only: every tool at every tip, white ink of every texture, the precise eraser
// with no floor and with one (over ink drawn after its floor), at both Ink edges. A tool that reads its neighbours (a
// smudge, a blur, a fill) fails here.
fn pointwise_contract() {
    let (w, h) = (220, 160);
    let mut strokes: Vec<Box<Stroke>> = Vec::new();
    let path = |s: &mut Stroke, k0: u32| {
        for k in 0..40 {
            let f = k as f32 / 39.0;
            let q = PenSample { x: fmla(196.0, f, 12.0), y: fmla(30.0, (f * 11.0 + k0 as f32).sin(), 80.0), pressure: fmla(0.7, f, 0.25),
                tilt_x: fmla(50.0, f, -25.0), tilt_y: 12.0, t_ms: k * 7 };
            stroke_append(s, &q, DPI);
        }
    };
    for (k, &(t, tip)) in page_ink_fingerprint_strokes().iter().enumerate() {
        let mut prm = ToolParams::default();
        tool_params_default(t, &mut prm);
        let mut s = stroke_new(t, &prm, 0x5EED_0000 ^ k as u32);
        s.ext[2] = (s.ext[2] & 0xF0) | tip;
        path(&mut s, k as u32);
        strokes.push(s);
    }
    for k in 0..PAGE_TOOLS as i32 {
        let texture = ToolKind(k);
        let mut prm = ToolParams::default();
        tool_params_default(if texture == TOOL_ERASER { TOOL_ERASER } else { texture }, &mut prm);
        // (narrower than the ink line it crosses, so some of that line stays)
        (prm.size_min_mm, prm.size_max_mm) = (1.0, 2.0);
        let mut s = stroke_new(TOOL_ERASER, &prm, erase_seed(texture, 0x77 + k as u32));
        path(&mut s, 100 + k as u32);
        strokes.push(s);
    }
    let mut paper_c = canvas(w, h);
    let bg = page_new(w, h, PAPER_MEDIUM);
    page_paper_render(&mut paper_c, &bg, Rect { x: 0, y: 0, w, h }, DPI);
    let pr = Rc::new(paper_c.px.clone());
    // the canvas under: the paper and random ink; the other, the same with every 37th pixel or so another value
    SEED.store(0x408_5000, Ordering::Relaxed);
    let mut under = page_new(w, h, PAPER_MEDIUM);
    for _ in 0..30 {
        page_add(&mut under, ink(w, h));
    }
    let a0 = render(&under);
    let mut b0 = a0.clone();
    let mut differs = vec![false; a0.len()];
    for (i, px) in b0.iter_mut().enumerate() {
        if rnd() % 37 == 0 {
            *px = if *px > 128 { (rnd() % 100) as u8 } else { 155 + (rnd() % 100) as u8 };
            differs[i] = true;
        }
    }
    let mut bad = 0;
    for edges in [InkEdges::Smooth, InkEdges::Solid] {
        for (k, s) in strokes.iter().enumerate() {
            // with no floor, and (erase strokes) with one: a floor marker before it, the snapshot taken from the canvas
            for scoped in [false, true] {
                if scoped && !stroke_is_erase(s) {
                    continue;
                }
                let mut p = page_new(w, h, PAPER_MEDIUM);
                page_add(&mut p, line(TOOL_BALLPOINT, 1.0, 1.0, 2.0, 2.0, 0.3, 1)); // (stroke 0, never drawn: c holds it)
                let mut c = copy_stroke(s);
                if scoped {
                    // (and ink over the floor for it to take away again)
                    page_add(&mut p, floor_marker_new(9));
                    page_add(&mut p, line(TOOL_MARKER, 12.0, 80.0, 208.0, 80.0, 5.0, 3));
                    c.ext[1] = 9;
                }
                page_add(&mut p, c);
                let draw = |px: &[u8]| {
                    let mut cv = canvas(w, h);
                    cv.px.copy_from_slice(px);
                    let o = SpanOpts { first: 1, paper: Some((&pr, w)), ..Default::default() };
                    check!(ink_edges_as(edges, || page_render_span(&mut cv, &p, Rect { x: 0, y: 0, w, h }, DPI, o)).is_ok());
                    cv.px
                };
                let (a1, b1) = (draw(&a0), draw(&b0));
                let leaks = (0..a1.len()).filter(|&i| !differs[i] && a1[i] != b1[i]).count();
                let drew = (0..a1.len()).filter(|&i| a1[i] != a0[i]).count();
                if leaks != 0 || drew == 0 {
                    bad += 1;
                    eprintln!("  stroke {k} (tool {}, tip {}, scoped {scoped}, {edges:?}): {leaks} pixels changed by their neighbours, {drew} drawn", s.tool.0, s.ext[2] & 15);
                }
            }
        }
    }
    check!(bad == 0);
}

// The page as drawn up to stroke e (its first e strokes, the layers' table kept): what page_render_span must leave from
// first..end with end = e, and what a capture at e holds.
fn prefix(p: &Page, e: usize) -> Vec<u8> {
    let mut q = copy_page(p);
    while q.strokes.len() > e {
        let last = q.strokes.len() as i32 - 1;
        drop(page_remove(&mut q, last));
    }
    render(&q)
}

// page_render_span against whole drawings: on random layered pages, some with a layer hidden, from a random first (a
// layer's start or anywhere) to a random end, over a random mask of tiles or none, with kept pieces of a random span or
// none, with captures at random strokes (one before first and one past end, clamped) into a canvas, a buffer and tiles.
// Over the mask the canvas becomes the page drawn up to end and each capture the page drawn up to its stroke; every other
// pixel of either stays as it was. A span whose scoped erasure restores toward a floor taken before first is refused
// and leaves the canvas as it was.
fn span_and_captures() {
    let (mut drawn_n, mut refused) = (0, 0);
    let mut cache = piece_cache_new(DPI, 8.0);
    for k in 0..60u32 {
        SEED.store(0x408_5100 + k, Ordering::Relaxed);
        let paper = PAPERS[k as usize % PAPERS.len()];
        let mut p = layered_page(150, 190, paper, 1 + (k as usize % 6), 3 + (rnd() % 6) as usize);
        let st = page_stack(&p);
        if k % 3 == 1 {
            page_layer_set_hidden(&mut p, st[rnd() as usize % st.len()].g, true);
        }
        let (w, h, n) = (p.w, p.h, p.strokes.len());
        let end = if k % 5 == 0 { usize::MAX } else { rnd() as usize % (n + 1) };
        let e = end.min(n);
        let first = match k % 4 {
            0 => 0,
            1 | 2 => st.iter().map(|r| r.start).filter(|&s| s <= e).nth(rnd() as usize % st.len()).unwrap_or(0),
            _ => rnd() as usize % (e + 1),
        };
        let mask = if k % 6 == 5 {
            None
        } else {
            let which: Vec<usize> = (0..n).filter(|_| rnd() % 3 == 0).collect();
            let mut m = tile_mask_new(w, h).unwrap();
            for &i in &which {
                stroke_mark_tiles(&mut m, &p.strokes[i], DPI);
            }
            tile_mask_mark(&mut m, Rect { x: (rnd() % 120) as i32, y: (rnd() % 160) as i32, w: 30, h: 20 });
            tile_mask_seal(&mut m);
            Some(Rc::new(m))
        };
        let inside: Vec<bool> = match &mask {
            None => vec![true; (w * h) as usize],
            Some(m) => {
                let mut v = vec![false; (w * h) as usize];
                for q in tile_mask_runs(m, whole(&p)) {
                    for y in q.y..q.y + q.h {
                        v[(y * w + q.x) as usize..(y * w + q.x + q.w) as usize].fill(true);
                    }
                }
                v
            }
        };
        let mut paper_c = canvas(w, h);
        page_paper_render(&mut paper_c, &p, whole(&p), DPI);
        let pr = Rc::new(paper_c.px.clone());
        // the canvas: the page up to first over the mask, a pattern elsewhere
        let before = prefix(&p, first);
        let mut c = canvas(w, h);
        for (i, px) in c.px.iter_mut().enumerate() {
            *px = if inside[i] { before[i] } else { 0x5A ^ (i as u8) };
        }
        let start = c.px.clone();
        let ats = [first.saturating_sub(1), first + rnd() as usize % (e - first + 1), first + rnd() as usize % (e - first + 1), e + 3];
        let mut k0 = canvas(w, h);
        canvas_fill(&mut k0, whole(&p), 0x77);
        let mut k1 = canvas(w, h);
        canvas_fill(&mut k1, whole(&p), 0x77);
        let mut buf = Rc::new(vec![0x66u8; (w * h) as usize]);
        let mut tiles = tile_store_new(w, h).unwrap();
        let mut caps = [
            Capture { at: ats[0], to: CaptureTo::Canvas(&mut k0) },
            Capture { at: ats[1], to: CaptureTo::Buf(&mut buf, w) },
            Capture { at: ats[2], to: CaptureTo::Tiles(&mut tiles) },
            Capture { at: ats[3], to: CaptureTo::Canvas(&mut k1) },
        ];
        let o = SpanOpts { first, end, mask: mask.as_ref(), paper: Some((&pr, w)), pieces: if k % 2 == 0 { Some(&mut cache) } else { None }, captures: &mut caps, ..Default::default() };
        match page_render_span(&mut c, &p, whole(&p), DPI, o) {
            Err(Refused) => {
                refused += 1;
                check!(first > 0 && c.px == start);
                continue;
            }
            Ok(()) => drawn_n += 1,
        }
        let after = prefix(&p, e);
        let good = (0..c.px.len()).all(|i| c.px[i] == if inside[i] { after[i] } else { start[i] });
        if !good {
            eprintln!("  page {k}: strokes {first}..{e} over the mask differ from the page drawn to {e}");
        }
        check!(good);
        let want = |at: usize| prefix(&p, at.clamp(first, e));
        let (w0, w1, w2, w3) = (want(ats[0]), want(ats[1]), want(ats[2]), want(ats[3]));
        let mut from_tiles = canvas(w, h);
        canvas_fill(&mut from_tiles, whole(&p), 0x44);
        tile_store_get(&tiles, &mut from_tiles, whole(&p));
        let caught = [(&k0.px, &w0, 0x77u8), (&*buf, &w1, 0x66), (&from_tiles.px, &w2, 0x44), (&k1.px, &w3, 0x77)];
        for (j, (got, want, fill)) in caught.iter().enumerate() {
            let ok = (0..got.len()).all(|i| got[i] == if inside[i] { want[i] } else { *fill });
            if !ok {
                eprintln!("  page {k}: capture {j} at {} differs", ats[j]);
            }
            check!(ok);
        }
    }
    eprintln!("  {drawn_n} spans drawn, {refused} refused; pieces kept {} KB", piece_cache_bytes(&cache) / 1024);
    check!(drawn_n >= 40 && piece_cache_bytes(&cache) > 0);
}

// The kept pieces are told apart by more than the address: a stroke changed in place (moved, or turned half a turn
// about its middle, which keeps its box) is cut again, so the drawing stays the page's. Cutting in slices goes on where
// it stopped and marks the tiles stroke_mark_tiles marks; forgetting and pruning give the memory back.
fn kept_pieces() {
    SEED.store(0x408_5200, Ordering::Relaxed);
    let mut p = layered_page(200, 240, PAPER_MEDIUM, 3, 8);
    let n = p.strokes.len();
    // (pieces of 1 mm: a stroke of many, each drawn from its brush as it stood, which a stroke changed in place would
    // not match)
    let mut cache = piece_cache_new(DPI, 1.0);
    let draw = |p: &Page, cache: &mut PieceCache| {
        let mut c = canvas(p.w, p.h);
        check!(page_render_span(&mut c, p, whole(p), DPI, SpanOpts { pieces: Some(cache), ..Default::default() }).is_ok());
        c.px
    };
    check!(draw(&p, &mut cache) == render(&p));
    let held = piece_cache_bytes(&cache);
    check!(held > 0);
    // the longest ink stroke, moved in place, then turned half a turn about its box's middle
    let i = (0..n).filter(|&i| !stroke_is_erase(&p.strokes[i])).max_by_key(|&i| p.strokes[i].pts.len()).unwrap();
    let id = stroke_id(&p.strokes[i]);
    for q in p.strokes[i].pts.iter_mut() {
        q.x += 9.0;
    }
    p.strokes[i].bbox.x += 9;
    check!(stroke_id(&p.strokes[i]) == id && draw(&p, &mut cache) == render(&p));
    let b = p.strokes[i].bbox;
    let (cx, cy) = (b.x as f32 + b.w as f32 / 2.0, b.y as f32 + b.h as f32 / 2.0);
    let pts: Vec<PenSample> = p.strokes[i].pts.iter().map(|q| PenSample { x: 2.0 * cx - q.x, y: 2.0 * cy - q.y, ..*q }).collect();
    p.strokes[i].pts = pts;
    check!(p.strokes[i].bbox == b && draw(&p, &mut cache) == render(&p));
    // in slices, with marks
    let mut fresh = piece_cache_new(DPI, 6.0);
    let mut marks = tile_mask_new(p.w, p.h).unwrap();
    let mut at = 0;
    let mut slices = 0;
    while at < n {
        at = piece_cache_build(&mut fresh, &p, at, n, 60, Some(&mut marks));
        slices += 1;
    }
    check!(slices > 2);
    let mut want = tile_mask_new(p.w, p.h).unwrap();
    for s in &p.strokes {
        stroke_mark_tiles(&mut want, s, DPI);
    }
    tile_mask_seal(&mut want);
    let same = (0..p.h).step_by(MASK_TILE as usize).all(|y| (0..p.w).step_by(MASK_TILE as usize).all(|x| {
        let t = Rect { x, y, w: 1, h: 1 };
        tile_mask_hits(&marks, t) == tile_mask_hits(&want, t)
    }));
    check!(same && draw(&p, &mut fresh) == render(&p));
    let all = piece_cache_bytes(&fresh);
    piece_cache_forget(&mut fresh, &p.strokes[i]);
    check!(piece_cache_bytes(&fresh) < all);
    let gone = page_remove(&mut p, 0);
    piece_cache_prune(&mut fresh, &p);
    let pruned = piece_cache_bytes(&fresh);
    check!(pruned < all);
    drop(gone);
    piece_cache_clear(&mut fresh);
    check!(piece_cache_bytes(&fresh) == 0 && draw(&p, &mut fresh) == render(&p));
}

// page_stack_into gives page_stack's runs and, taken again, uses its runs and names again; the insertion point from the
// stack is page_insertion_point's.
fn stack_into() {
    SEED.store(0x408_5300, Ordering::Relaxed);
    let mut p = layered_page(120, 160, PAPER_MEDIUM, 5, 3);
    let st = page_stack(&p);
    page_layer_set_name(&mut p, st[2].g, "Sketch");
    page_layer_set_hidden(&mut p, st[3].g, true);
    let mut out = Vec::new();
    page_stack_into(&p, &mut out);
    check!(out == page_stack(&p) && out[2].name == "Sketch" && out[3].hidden && out.iter().all(|r| r.opacity == 255));
    let (ptr, name) = (out.as_ptr(), out[2].name.as_ptr());
    page_stack_into(&p, &mut out);
    check!(out.as_ptr() == ptr && out[2].name.as_ptr() == name && out == page_stack(&p));
    for r in &out {
        check!(layer_stack_insertion_point(&out, r.g) == page_insertion_point(&p, r.g));
    }
    check!(layer_stack_insertion_point(&out, 200) == p.strokes.len());
    // fewer layers: the stack shrinks
    page_layer_merge_down(&mut p, st[4].g);
    page_stack_into(&p, &mut out);
    check!(out.len() == 4 && out == page_stack(&p));
}

// The opacity rule (docs/FORMAT.md, User layers): a pixel the layer leaves as it was stays; 255 is the layer as drawn,
// 0 none of it; between, the pixel lies between floor and after, and over an 8 x 8 block the share comes out right.
fn opacity_rule() {
    let mut ok = true;
    for f in (0..=255u32).step_by(15) {
        for a in (0..=255u32).step_by(17) {
            for op in [0u8, 1, 64, 128, 200, 254, 255] {
                for (x, y) in [(0, 0), (3, 5), (7, 7), (1000, 2001)] {
                    let v = layer_opacity_blend(f as u8, a as u8, op, x, y);
                    ok &= (f != a || v == f as u8) && (op != 255 || v == a as u8) && (op != 0 || v == f as u8);
                    ok &= v >= f.min(a) as u8 && v <= f.max(a) as u8;
                }
            }
        }
    }
    check!(ok);
    // over a block, black at opacity 128 over white comes out half gray, within one level
    let sum: u32 = (0..64).map(|k| layer_opacity_blend(255, 0, 128, k % 8, k / 8) as u32).sum();
    check!((sum as f32 / 64.0 - 127.0).abs() <= 16.0);
}

// The masks' sets, their runs and block rounding, canvas_copy_tiles and the tile store, against plain arrays.
fn masks_and_tiles() {
    let (w, h) = (150, 100);
    let cols = (w + MASK_TILE - 1) / MASK_TILE;
    let rows = (h + MASK_TILE - 1) / MASK_TILE;
    let tiles = |m: &TileMask| -> Vec<bool> {
        (0..rows).flat_map(|ty| (0..cols).map(move |tx| (tx, ty))).map(|(tx, ty)| tile_mask_hits(m, Rect { x: tx * MASK_TILE, y: ty * MASK_TILE, w: 1, h: 1 })).collect()
    };
    let mut good = true;
    for k in 0..20u32 {
        SEED.store(0x408_5400 + k, Ordering::Relaxed);
        let mut a = tile_mask_new(w, h).unwrap();
        let mut b = tile_mask_new(w, h).unwrap();
        for _ in 0..4 {
            tile_mask_mark(&mut a, Rect { x: (rnd() % 150) as i32, y: (rnd() % 100) as i32, w: 1 + (rnd() % 40) as i32, h: 1 + (rnd() % 30) as i32 });
            tile_mask_mark(&mut b, Rect { x: (rnd() % 150) as i32, y: (rnd() % 100) as i32, w: 1 + (rnd() % 40) as i32, h: 1 + (rnd() % 30) as i32 });
        }
        tile_mask_seal(&mut a);
        tile_mask_seal(&mut b);
        let (ta, tb) = (tiles(&a), tiles(&b));
        for (op, f) in [(0, (|x: bool, y: bool| x | y) as fn(bool, bool) -> bool), (1, |x, y| x & y), (2, |x, y| x & !y)] {
            let mut m = a.clone();
            check!(match op {
                0 => tile_mask_or(&mut m, &b),
                1 => tile_mask_and(&mut m, &b),
                _ => tile_mask_andnot(&mut m, &b),
            });
            let want: Vec<bool> = ta.iter().zip(&tb).map(|(&x, &y)| f(x, y)).collect();
            good &= tiles(&m) == want && tile_mask_any(&m) == want.iter().any(|&t| t);
            // the runs cover exactly the marked pixels, once each
            let mut cover = vec![0u8; (w * h) as usize];
            for q in tile_mask_runs(&m, Rect { x: 0, y: 0, w, h }) {
                for y in q.y..q.y + q.h {
                    for x in q.x..q.x + q.w {
                        cover[(y * w + x) as usize] += 1;
                    }
                }
            }
            good &= (0..h).all(|y| (0..w).all(|x| cover[(y * w + x) as usize] == want[((y / MASK_TILE) * cols + x / MASK_TILE) as usize] as u8));
        }
        // block rounding: every tile of a 64 px block with a marked tile
        let mut r = a.clone();
        tile_mask_round_blocks(&mut r);
        let k4 = SHADOW_TILE / MASK_TILE;
        let want: Vec<bool> = (0..rows).flat_map(|ty| (0..cols).map(move |tx| (tx, ty))).map(|(tx, ty)| {
            let (bx, by) = (tx / k4 * k4, ty / k4 * k4);
            (by..(by + k4).min(rows)).any(|y| (bx..(bx + k4).min(cols)).any(|x| ta[(y * cols + x) as usize]))
        }).collect();
        good &= tiles(&r) == want;
        // copies: exactly the marked tiles' pixels
        let mut src = canvas(w, h);
        for (i, px) in src.px.iter_mut().enumerate() {
            *px = (i * 7 % 251) as u8;
        }
        let mut dst = canvas(w, h);
        canvas_fill(&mut dst, Rect { x: 0, y: 0, w, h }, 3);
        canvas_copy_tiles(&mut dst, &src, &a);
        let mut st = tile_store_new(w, h).unwrap();
        for q in tile_mask_runs(&a, Rect { x: 0, y: 0, w, h }) {
            check!(tile_store_put(&mut st, &src, q));
        }
        let mut back = canvas(w, h);
        canvas_fill(&mut back, Rect { x: 0, y: 0, w, h }, 3);
        tile_store_get(&st, &mut back, Rect { x: 0, y: 0, w, h });
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let on = ta[((y / MASK_TILE) * cols + x / MASK_TILE) as usize];
                good &= dst.px[i] == if on { src.px[i] } else { 3 } && back.px[i] == dst.px[i] && tile_store_holds(&st, x, y) == on;
            }
        }
        good &= tile_store_bytes(&st) == ta.iter().filter(|&&t| t).count() * (MASK_TILE * MASK_TILE) as usize;
        let mut cleared = a.clone();
        tile_mask_clear(&mut cleared);
        good &= !tile_mask_any(&cleared) && tiles(&cleared).iter().all(|&t| !t);
    }
    check!(good);
}

#[test]
fn test_layers() {
    run!(unlayered_pages_as_before);
    run!(layered_pages_in_older_renderers);
    run!(hidden_layers);
    run!(ink_after_a_hidden_top_layer_shows);
    run!(merge_and_normalisation_draw_the_same);
    run!(white_ink_paints_the_eraser_erases);
    run!(darken_only_over_a_lower_layer);
    run!(runs_and_the_insertion_point);
    run!(floors_never_handed_out_twice);
    hiding(|| run!(capture_and_redraw_from_a_floor));
    run!(layer_floors_share_one_room);
    run!(pointwise_contract);
    hiding(|| run!(span_and_captures));
    run!(kept_pieces);
    run!(stack_into);
    run!(opacity_rule);
    run!(masks_and_tiles);
    done();
}

// ---- the benchmark ----

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

// A dense page of the Scribe's size: `n` strokes of every tool, about 25 points each, a tenth of them precise eraser
// strokes, and as many white ink.
fn dense_page(n: usize) -> Box<Page> {
    let (w, h) = (1860, 2480);
    let mut p = page_new(w, h, PAPER_NARROW);
    for _ in 0..n {
        let s = match rnd() % 10 {
            0 => wander(w, h, TOOL_ERASER, true, 25),
            1 => wander(w, h, TOOL_ERASER, false, 25),
            _ => {
                let mut s = ink(w, h);
                while s.pts.len() < 25 {
                    let q = s.pts[s.pts.len() - 1];
                    stroke_append(&mut s, &PenSample { x: q.x + 3.0, y: q.y + 1.0, t_ms: q.t_ms + 6, ..q }, DPI);
                }
                s
            }
        };
        page_add(&mut p, s);
    }
    p
}

// The same strokes in `layers` layers of about equal length: a layer marker before each run but the first, and the run's
// precise eraser strokes scoped to its floor.
fn split(p: &Page, layers: usize) -> Box<Page> {
    let mut q = page_new(p.w, p.h, p.paper);
    let per = p.strokes.len().div_ceil(layers);
    for (i, s) in p.strokes.iter().enumerate() {
        let l = i / per;
        if l > 0 && i % per == 0 {
            page_add(&mut q, layer_marker_new(l as u8));
        }
        let mut c = copy_stroke(s);
        if stroke_is_precise_erase(&c) {
            c.ext[1] = l as u8;
        }
        page_add(&mut q, c);
    }
    q
}

// The best of 9 drawings of each page, the two taken in turn so that a busy machine slows both alike; and the room
// bytes of each.
fn timed(a: &Page, b: &Page) -> ((f64, usize), (f64, usize)) {
    let mut c = canvas(a.w, a.h);
    let mut best = [f64::MAX; 2];
    let mut rooms = [0usize; 2];
    for _ in 0..9 {
        for (k, p) in [a, b].into_iter().enumerate() {
            let t = Instant::now();
            page_render(&mut c, p, whole(p), DPI);
            best[k] = best[k].min(ms(t));
            rooms[k] = page_render_room_bytes();
        }
    }
    ((best[0], rooms[0]), (best[1], rooms[1]))
}

#[test]
#[ignore]
fn layers_bench() {
    SEED.store(0x408_B00, Ordering::Relaxed);
    let flat = dense_page(2400);
    let npts: usize = flat.strokes.iter().map(|s| s.pts.len()).sum();
    eprintln!("dense page {}x{}: {} strokes, {} points (best of 9, each against the same strokes unlayered)", flat.w, flat.h, flat.strokes.len(), npts);
    let report = |what: &str, base: (f64, usize), now: (f64, usize)| {
        eprintln!("  {what:<22} {:7.1} ms against {:7.1} ms ({:+5.1}%), rooms {:5.2} MB against {:5.2} MB",
            now.0, base.0, (now.0 / base.0 - 1.0) * 100.0, now.1 as f64 / 1e6, base.1 as f64 / 1e6);
    };
    // (and with no white ink above the bottom layer, whose paper copy then takes turns with the floors)
    let mut no_white = copy_page(&flat);
    let per = no_white.strokes.len().div_ceil(16);
    for s in no_white.strokes[per..].iter_mut() {
        if stroke_is_erase(s) && !stroke_is_precise_erase(s) {
            s.seed &= 0xFFFFFF; // (white ink made the precise eraser, its points and widths kept)
        }
    }
    for (name, base) in [("", &flat), (", no white ink up", &no_white)] {
        for layers in [1usize, 4, 8, 16] {
            let mut p = split(base, layers);
            let (b, t) = timed(base, &p);
            report(&format!("{layers} layers{name}"), b, t);
            if layers > 1 && name.is_empty() {
                let st = page_stack(&p);
                page_layer_set_hidden(&mut p, st[1].g, true);
                // (against the same strokes without that layer's)
                let mut without = copy_page(base);
                for _ in 0..st[1].end - st[1].start - 1 {
                    drop(page_remove(&mut without, st[1].start as i32));
                }
                let (b, t) = hiding(|| timed(&without, &p));
                report(&format!("{layers} layers, one hidden"), b, t);
            }
        }
    }
}

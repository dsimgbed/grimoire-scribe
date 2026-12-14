// Dense pages keep their drawing (store_save_page_render): read back only while it is current.
#[path = "testlib/mod.rs"]
mod testlib;
use grimoire::prelude::*;
use testlib::*;

fn page_with_ink(w: i32, h: i32) -> Box<Page> {
    page_with_ink_on(PAPER_NARROW, w, h)
}

fn page_with_ink_on(paper: PaperKind, w: i32, h: i32) -> Box<Page> {
    let mut p = page_new(w, h, paper);
    for t in [TOOL_MARKER, TOOL_CHARCOAL, TOOL_BALLPOINT] {
        let mut prm = ToolParams::default();
        tool_params_default(t, &mut prm);
        let mut s = stroke_new(t, &prm, 77 + t.0 as u32);
        for k in 0..60 {
            let f = k as f32 / 59.0;
            stroke_append(&mut s, &PenSample { x: 40.0 + f * (w as f32 - 80.0), y: 60.0 + 40.0 * t.0 as f32 + 30.0 * (f * 7.0).sin(), pressure: 0.6, t_ms: k * 5, ..Default::default() }, 300.0);
        }
        page_add(&mut p, s);
    }
    p
}

fn kept_drawings_are_exact_and_only_current() {
    let mut nb = NotebookInfo::default();
    check!(store_create("Dense", "", PAPER_NARROW, &mut nb) == 0);
    let (w, h) = (600, 800);
    let p = page_with_ink(w, h);
    check!(store_save_page(&nb, 0, &p) == 0);
    let pid = nb.page_ids[0];
    let mut drawn = Canvas::default();
    check!(canvas_init(&mut drawn, w, h) == 0);
    page_render(&mut drawn, &p, Rect { x: 0, y: 0, w, h }, 300.0);
    check!(!store_page_render_kept(&nb, pid, w, h, false));
    check!(store_save_page_render(&nb, pid, &drawn, false));
    check!(store_page_render_kept(&nb, pid, w, h, false));
    // Read back byte for byte, into a canvas of the page's size only.
    let mut back = Canvas::default();
    check!(canvas_init(&mut back, w, h) == 0);
    check!(store_load_page_render(&nb, pid, w, h, &mut back, false) && back.px == drawn.px);
    let mut other = Canvas::default();
    check!(canvas_init(&mut other, w, h + 1) == 0);
    check!(!store_load_page_render(&nb, pid, w, h + 1, &mut other, false));
    // A drawing kept with an unlayered tag (as 2.0.0-beta.1 keeps every page's) is not trusted for a
    // layered page, and a layered one ("|L") not for an unlayered page.
    check!(!store_page_render_kept(&nb, pid, w, h, true));
    check!(!store_load_page_render(&nb, pid, w, h, &mut other, true));
    check!(store_save_page_render(&nb, pid, &drawn, true));
    check!(store_page_render_kept(&nb, pid, w, h, true) && !store_page_render_kept(&nb, pid, w, h, false));
    check!(store_save_page_render(&nb, pid, &drawn, false));
    // The page file written again (new ink): the kept drawing no longer counts.
    let mut p2 = page_with_ink(w, h);
    let mut prm = ToolParams::default();
    tool_params_default(TOOL_PENCIL, &mut prm);
    let mut s = stroke_new(TOOL_PENCIL, &prm, 5);
    stroke_append(&mut s, &PenSample { x: 10.0, y: 10.0, pressure: 0.5, ..Default::default() }, 300.0);
    page_add(&mut p2, s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    check!(store_save_page(&nb, 0, &p2) == 0);
    check!(!store_page_render_kept(&nb, pid, w, h, false));
    let mut stale = Canvas::default();
    check!(canvas_init(&mut stale, w, h) == 0);
    check!(!store_load_page_render(&nb, pid, w, h, &mut stale, false));
    // The fingerprint is stable within a process.
    check!(page_render_fingerprint() == page_render_fingerprint() && page_render_fingerprint() != 0);
}

fn dir_of(nb: &NotebookInfo) -> String {
    let mut dir = String::new();
    check!(store_notebook_dir(nb.id.as_str(), &mut dir, 600) == 0);
    dir
}

// A drawing 2.0.0 or 2.0.1 kept: its tag is this build's without the version ("|k2") after the fingerprint.
fn kept_by_2_0_1(nb: &NotebookInfo, pid: u32) {
    let stamp = format!("{}/.page-previews/p{pid}.full.stamp", dir_of(nb));
    let tag = std::fs::read_to_string(&stamp).unwrap();
    check!(tag.contains("|k2"));
    std::fs::write(&stamp, tag.replace("|k2", "")).unwrap();
}

fn drawings_kept_by_2_0_1_are_never_read_and_retired_once() {
    // 2.0.0 and 2.0.1 could keep the old picture of a page just cleared or given a new paper under the new file's
    // stamp (editor.rs page_is_its_file): such a tag cannot be told from a true one, so none is read.
    let mut nb = NotebookInfo::default();
    check!(store_create("Before", "", PAPER_NARROW, &mut nb) == 0);
    let (w, h) = (600, 800);
    let p = page_with_ink(w, h);
    check!(store_save_page(&nb, 0, &p) == 0);
    let pid = nb.page_ids[0];
    let mut drawn = Canvas::default();
    check!(canvas_init(&mut drawn, w, h) == 0);
    page_render(&mut drawn, &p, Rect { x: 0, y: 0, w, h }, 300.0);
    for layered in [false, true] {
        check!(store_save_page_render(&nb, pid, &drawn, layered));
        kept_by_2_0_1(&nb, pid);
        let mut back = Canvas::default();
        check!(canvas_init(&mut back, w, h) == 0);
        check!(!store_page_render_kept(&nb, pid, w, h, layered));
        check!(!store_load_page_render(&nb, pid, w, h, &mut back, layered));
        // It goes, once (stamp and drawing)
        check!(store_retire_page_render(&nb, pid));
        check!(!store_retire_page_render(&nb, pid));
        check!(!std::path::Path::new(&format!("{}/.page-previews/p{pid}.full", dir_of(&nb))).exists());
    }
    // One of the page file as it was before (the file written again since, by an idle save inside the previews'
    // 30 s or a notebook closed before its idle save) goes too: the preview and the card made beside it may show
    // a Clear's old ink all the same.
    check!(store_save_page_render(&nb, pid, &drawn, true));
    kept_by_2_0_1(&nb, pid);
    std::thread::sleep(std::time::Duration::from_millis(20));
    check!(store_save_page(&nb, 0, &p) == 0);
    check!(store_retire_page_render(&nb, pid) && !store_retire_page_render(&nb, pid));
    // This build's drawing is never taken for one, current or not, nor one of a later version
    check!(store_save_page_render(&nb, pid, &drawn, false));
    check!(!store_retire_page_render(&nb, pid));
    check!(store_page_render_kept(&nb, pid, w, h, false));
    std::thread::sleep(std::time::Duration::from_millis(20));
    check!(store_save_page(&nb, 0, &p) == 0);
    check!(!store_retire_page_render(&nb, pid));
    let stamp = format!("{}/.page-previews/p{pid}.full.stamp", dir_of(&nb));
    let tag = std::fs::read_to_string(&stamp).unwrap();
    std::fs::write(&stamp, tag.replace("|k2", "|k3")).unwrap();
    check!(!store_retire_page_render(&nb, pid));
    check!(std::path::Path::new(&format!("{}/.page-previews/p{pid}.full", dir_of(&nb))).exists());
}

// The kept drawing's tag rewritten with another renderer's fingerprint, as that renderer would have written it.
fn kept_under(nb: &NotebookInfo, pid: u32, fp: u64) {
    let stamp = format!("{}/.page-previews/p{pid}.full.stamp", dir_of(nb));
    let tag = std::fs::read_to_string(&stamp).unwrap();
    let fp = format!("{fp:016x}");
    let mut parts: Vec<&str> = tag.split('|').collect();
    check!(parts.len() == 4 && parts[2].len() == 16);
    parts[2] = &fp;
    std::fs::write(&stamp, parts.join("|")).unwrap();
}

/// The renderer's fingerprint as 2.1.0 to 2.2.x wrote it, which hashed its page of ink alone (and the ink half of 2.3's
/// fingerprint): that page as page.rs made it until 2.4, ten rows on 240 x 160 px, a tool of page files each at its
/// first tip and at the defaults 2.1.0 to 2.3 share (2.0's sizes were others), drawn at Smooth and hashed. Those
/// strokes draw as they did then (test_golden's tables, test_brush, test_lasso_render's frozen renderer), so this is
/// what those versions stamped a kept drawing with on the same processor; on the recording host it is the value
/// recorded here. Since 2.4 the page has a row for every tip variant too (page.rs page_ink_fingerprint_strokes, issue
/// #375), so page_ink_fingerprint() is no value an earlier version wrote.
fn ink_fingerprint_before_2_4() -> u64 {
    let mut p = page_new(240, 160, PAPER_NARROW);
    for t in 0..PAGE_TOOLS as i32 {
        let mut prm = ToolParams::default();
        tool_params_default(ToolKind(t), &mut prm);
        if ToolKind(t) == TOOL_MARKER {
            pre24_marker(&mut prm); // (the marker's defaults before real ink, issue #388)
        }
        let mut s = stroke_new(ToolKind(t), &prm, 0x5EED_0000 ^ (t as u32).wrapping_mul(2654435761));
        for k in 0..24 {
            let f = k as f32 / 23.0;
            let pt = PenSample { x: 12.0 + 216.0 * f, y: 10.0 + 14.0 * t as f32 + 6.0 * (f * 9.0).sin(),
                pressure: 0.2 + 0.7 * f, tilt_x: 30.0 * f - 15.0, tilt_y: 10.0, t_ms: k * 8 };
            stroke_append(&mut s, &pt, 300.0);
        }
        page_add(&mut p, s);
    }
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, p.w, p.h) == 0);
    ink_edges_as(InkEdges::Smooth, || page_render(&mut c, &p, Rect { x: 0, y: 0, w: p.w, h: p.h }, 300.0));
    let fp = c.px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    if std::env::var_os("GRIMOIRE_GOLDEN_PRINT").is_some() {
        println!("    // INK_FINGERPRINT_BEFORE_2_4: 0x{fp:016x}");
    } else if RECORDING_HOST {
        check!(fp == INK_FINGERPRINT_BEFORE_2_4);
    }
    fp
}

/// ink_fingerprint_before_2_4 on the recording host (its libm decides the tilt's tan and atan, as in test_golden),
/// recorded in 2.4 from that page; another host draws it with its own floating point, as its builds did.
const INK_FINGERPRINT_BEFORE_2_4: u64 = 0x281f_f1f7_f551_d8c0;
const RECORDING_HOST: bool = cfg!(all(target_arch = "aarch64", target_os = "macos"));

fn every_paper_is_in_the_fingerprint() {
    // A drawing is kept under the renderer's fingerprint, which since 2.3.0 hashes every paper after the ink: a
    // build that draws any one paper differently has another, and its drawings are drawn again. (It hashed the ink
    // page alone before, whose paper has no line on it: a paper drawn differently kept its old drawings, #314.)
    let (fp, ink) = (page_render_fingerprint(), page_ink_fingerprint());
    check!(fp != 0 && ink != 0 && fp != ink && page_render_fingerprint_with(ink, &paper_render) == fp);
    for k in paper_every_drawing().into_iter().filter(|&k| k != PAPER_BLANK) {
        let as_blank = move |c: &mut Canvas, kk: PaperKind, r: Rect, dpi: f32| paper_render(c, if kk == k { PAPER_BLANK } else { kk }, r, dpi);
        check!(page_render_fingerprint_with(ink, &as_blank) != fp);
    }
    // A drawing kept under the fingerprint before 2.3.0 (the ink's alone, as 2.1.0 to 2.2.x wrote it) is not read; the
    // same file under this build's is.
    let before = ink_fingerprint_before_2_4();
    check!(before != 0 && before != ink && before != fp);
    // (and with this build's papers it was 2.3.0's whole fingerprint as test_golden recorded it then,
    // 0x3583_e261_89a3_8730: the page rebuilt here is the one 2.3 hashed. Since 2.4's Seyes, its margin of whole
    // squares (issue #394), one paper draws otherwise, and this is 2.3.0's ink with this build's papers; the rebuilt
    // page is still 2.3's by INK_FINGERPRINT_BEFORE_2_4, and every paper's own hash is test_golden's.)
    if RECORDING_HOST {
        check!(page_render_fingerprint_with(before, &paper_render) == 0x1d06_6c1c_5287_a0f7);
    }
    let mut nb = NotebookInfo::default();
    check!(store_create("Before 2.3.0", "", PAPER_NARROW, &mut nb) == 0);
    let (w, h) = (600, 800);
    let p = page_with_ink(w, h);
    check!(store_save_page(&nb, 0, &p) == 0);
    let pid = nb.page_ids[0];
    let mut drawn = Canvas::default();
    check!(canvas_init(&mut drawn, w, h) == 0);
    page_render(&mut drawn, &p, Rect { x: 0, y: 0, w, h }, 300.0);
    check!(store_save_page_render(&nb, pid, &drawn, false));
    kept_under(&nb, pid, before);
    let mut back = Canvas::default();
    check!(canvas_init(&mut back, w, h) == 0);
    check!(!store_page_render_kept(&nb, pid, w, h, false) && !store_load_page_render(&nb, pid, w, h, &mut back, false));
    kept_under(&nb, pid, fp);
    check!(store_page_render_kept(&nb, pid, w, h, false) && store_load_page_render(&nb, pid, w, h, &mut back, false) && back.px == drawn.px);
}

fn every_line_of_every_paper_is_in_the_fingerprint() {
    // Not only every paper but every line of each: a renderer that draws one paper with one of its grays a step
    // lighter, everything else as this build, has another fingerprint. So no line of a paper is left out of what
    // is hashed (the rules below a ruled page's header, Seyes's verticals, a staff's clef), and a later change to
    // that line alone retires the drawings kept before it.
    let (fp, ink) = (page_render_fingerprint(), page_ink_fingerprint());
    let mut tried = 0;
    for k in paper_every_drawing() {
        let (w, h) = paper_fingerprint_page(k);
        let mut c = Canvas::default();
        check!(canvas_init(&mut c, w, h) == 0);
        paper_render(&mut c, k, Rect { x: 0, y: 0, w, h }, 300.0);
        let mut grays = [false; 256];
        c.px[..(w * h) as usize].iter().for_each(|&g| grays[g as usize] = true);
        for g in (0..255u8).filter(|&g| grays[g as usize]) {
            let one_lighter = move |c: &mut Canvas, kk: PaperKind, r: Rect, dpi: f32| {
                paper_render(c, kk, r, dpi);
                if kk != k {
                    return;
                }
                let r = rect_intersect(r, c.clip);
                for y in r.y..r.y + r.h {
                    let row = (y * c.stride) as usize;
                    c.px[row + r.x as usize..row + (r.x + r.w) as usize].iter_mut().filter(|p| **p == g).for_each(|p| *p = g + 1);
                }
            };
            let other = page_render_fingerprint_with(ink, &one_lighter);
            check!(other != fp);
            if other == fp {
                eprintln!("  paper {:x}: gray {g} a step lighter keeps the fingerprint", k.0);
            }
            tried += 1;
        }
    }
    // (every paper but Blank has a line: Narrow rule alone has three grays)
    check!(tried > 3 * paper_every_drawing().len());
}

// Graph paper and Hexagon as main drew them before 2.3.0 (issue #314): lines of 200 at 1 px with every fifth 170
// at 2 px; edges of 175 at 1.5 px anti-aliased. Every other paper as this build draws it.
fn grid_before(c: &mut Canvas, dpi: f32) {
    let pitch = mm_to_px(5.0, dpi);
    let thick = |px: f32| ((px * dpi / 300.0).round_ties_even() as i32).max(1);
    let (w, h) = (c.w, c.h);
    let at = |i: i32| (pitch * i as f32).round_ties_even() as i32;
    let mut i = 0;
    while at(i) < w {
        let x = at(i);
        canvas_vline(c, x, 0, h, if i % 5 != 0 { thick(1.0) } else { thick(2.0) }, if i % 5 != 0 { 200 } else { 170 });
        i += 1;
    }
    let mut j = 0;
    while at(j) < h {
        let y = at(j);
        canvas_hline(c, 0, w, y, if j % 5 != 0 { thick(1.0) } else { thick(2.0) }, if j % 5 != 0 { 200 } else { 170 });
        j += 1;
    }
}
fn hex_before(c: &mut Canvas, dpi: f32) {
    let a = mm_to_px(4.0, dpi);
    let hh = a * 0.866_025_4;
    let (w, h) = (c.w as f32, c.h as f32);
    let lw = ((2.0 * dpi / 300.0).round_ties_even() as i32).max(1) as f32 * 0.75;
    let cols = (w / (1.5 * a)) as i32 + 2;
    let rows = (h / (2.0 * hh)) as i32 + 2;
    let x0 = (w - (cols - 1) as f32 * 1.5 * a) / 2.0;
    for i in 0..cols {
        let cx = fmla(i as f32, 1.5 * a, x0);
        let shift = if i % 2 != 0 { hh } else { 0.0 };
        for j in -1..rows {
            let cy = fmla(j as f32, 2.0 * hh, shift);
            let (l, top, bot) = (cx - a, cy - hh, cy + hh);
            canvas_line_aa(c, cx - a / 2.0, top, cx + a / 2.0, top, lw, 175);
            canvas_line_aa(c, l, cy, cx - a / 2.0, top, lw, 175);
            canvas_line_aa(c, l, cy, cx - a / 2.0, bot, lw, 175);
        }
    }
}
fn papers_before(c: &mut Canvas, k: PaperKind, region: Rect, dpi: f32) {
    if k != PAPER_GRID && k != PAPER_HEX {
        paper_render(c, k, region, dpi);
        return;
    }
    let saved = c.clip;
    canvas_set_clip(c, rect_intersect(region, saved));
    let clip = c.clip;
    canvas_fill(c, clip, 255);
    if k == PAPER_GRID {
        grid_before(c, dpi);
    } else {
        hex_before(c, dpi);
    }
    c.clip = saved;
}

fn drawings_kept_under_earlier_papers_are_drawn_again() {
    // 2.3.0 draws the ruled, grid, dot and pattern papers darker (#314): a page kept drawn with the lines before
    // must be drawn again. The fingerprint before 2.3.0 hashed the ink page alone (`main`, ink_fingerprint_before_2_4:
    // 2.4's ink half has a row for every tip variant more); and a renderer that draws ink as this one does but Graph
    // paper or Hexagon as main did has another fingerprint too, each paper alone (this build's ink half on both sides,
    // so that only the paper differs).
    let main = ink_fingerprint_before_2_4();
    let ink = page_ink_fingerprint();
    let papers_main = page_render_fingerprint_with(ink, &papers_before);
    check!(main != 0 && papers_main != 0);
    check!(page_render_fingerprint() != main && page_render_fingerprint() != papers_main);
    for k in [PAPER_GRID, PAPER_HEX] {
        let one = move |c: &mut Canvas, kk: PaperKind, r: Rect, dpi: f32| {
            if kk == k { papers_before(c, kk, r, dpi) } else { paper_render(c, kk, r, dpi) }
        };
        check!(page_render_fingerprint_with(ink, &one) != page_render_fingerprint());
    }
    let (w, h) = (600, 800);
    let whole = Rect { x: 0, y: 0, w, h };
    for paper in [PAPER_GRID, PAPER_HEX] {
        let mut nb = NotebookInfo::default();
        check!(store_create("Earlier paper", "", paper, &mut nb) == 0);
        let p = page_with_ink_on(paper, w, h);
        check!(store_save_page(&nb, 0, &p) == 0);
        let pid = nb.page_ids[0];
        // the page as main drew it: its paper, the ink over it
        let mut old = Canvas::default();
        check!(canvas_init(&mut old, w, h) == 0);
        papers_before(&mut old, paper, whole, 300.0);
        page_render_layers(&mut old, &p, whole, 300.0, PAGE_LAYER_INK);
        let mut back = Canvas::default();
        check!(canvas_init(&mut back, w, h) == 0);
        for fp in [main, papers_main] {
            check!(store_save_page_render(&nb, pid, &old, false));
            kept_under(&nb, pid, fp);
            check!(!store_page_render_kept(&nb, pid, w, h, false));
            check!(!store_load_page_render(&nb, pid, w, h, &mut back, false));
        }
        // (the same file under this build's fingerprint is read: the renderer is all that differs)
        kept_under(&nb, pid, page_render_fingerprint());
        check!(store_page_render_kept(&nb, pid, w, h, false) && store_load_page_render(&nb, pid, w, h, &mut back, false) && back.px == old.px);
        // Drawn again, the page has the darker lines and none of the lines before.
        let mut now = Canvas::default();
        check!(canvas_init(&mut now, w, h) == 0);
        page_render(&mut now, &p, whole, 300.0);
        check!(now.px != old.px);
        let (mut then, mut lines) = (Canvas::default(), Canvas::default());
        check!(canvas_init(&mut then, w, h) == 0 && canvas_init(&mut lines, w, h) == 0);
        papers_before(&mut then, paper, whole, 300.0);
        page_render_layers(&mut lines, &p, whole, 300.0, PAGE_LAYER_PAPER);
        let has = |c: &Canvas, g: u8| c.px.contains(&g);
        let darkest = |c: &Canvas| c.px.iter().copied().min().unwrap_or(255);
        if paper == PAPER_GRID {
            check!(has(&then, 200) && has(&then, 170) && has(&lines, 136) && has(&lines, 85) && !has(&lines, 200) && !has(&lines, 170));
        } else {
            check!(darkest(&then) == 175 && darkest(&lines) == 119);
        }
        check!(store_save_page_render(&nb, pid, &now, false) && store_page_render_kept(&nb, pid, w, h, false));
    }
}

// Ink edges (2.3, #320): a page's pictures for the screen are stamped with the renderer of the setting they are drawn
// under (page_render_fingerprint_screen): Smooth's stamp is as before, Solid's another, and a kept drawing or a Pages
// preview made under one setting is not shown under the other (a card's source, the page file's identity, differs
// too). A kept drawing's tag names that renderer in its fingerprint field as well. The fingerprint of Smooth does not
// depend on the setting.
fn pictures_follow_ink_edges() {
    let solid = InkEdges::Solid;
    let mut nb = NotebookInfo::default();
    check!(store_create("Edges", "", PAPER_NARROW, &mut nb) == 0);
    let (w, h) = (600, 800);
    let p = page_with_ink(w, h);
    check!(store_save_page(&nb, 0, &p) == 0);
    let pid = nb.page_ids[0];
    let smooth_id = store_page_source_identity(&nb, pid).unwrap_or_default();
    let solid_id = ink_edges_as(solid, || store_page_source_identity(&nb, pid)).unwrap_or_default();
    check!(smooth_id.ends_with(&format!(":{:016x}", page_render_fingerprint())));
    check!(solid_id.ends_with(&format!(":{:016x}", page_render_fingerprint_for(solid))));
    check!(solid_id != smooth_id && smooth_id.rsplit_once(':').map(|x| x.0) == solid_id.rsplit_once(':').map(|x| x.0));
    check!(ink_edges_as(solid, page_render_fingerprint) == page_render_fingerprint());
    let whole = Rect { x: 0, y: 0, w, h };
    let (mut drawn_solid, mut drawn_smooth) = (Canvas::default(), Canvas::default());
    check!(canvas_init(&mut drawn_solid, w, h) == 0 && canvas_init(&mut drawn_smooth, w, h) == 0);
    ink_edges_as(solid, || page_render(&mut drawn_solid, &p, whole, 300.0));
    page_render(&mut drawn_smooth, &p, whole, 300.0);
    check!(drawn_solid.px != drawn_smooth.px);
    let mut back = Canvas::default();
    check!(canvas_init(&mut back, w, h) == 0);
    // kept under Solid: read under Solid alone, its tag naming the renderer that drew it (stamp|WxH|fingerprint|k2)
    let tag_fingerprint = || {
        let tag = std::fs::read_to_string(format!("{}/.page-previews/p{pid}.full.stamp", dir_of(&nb))).unwrap_or_default();
        tag.split('|').nth(2).unwrap_or_default().to_string()
    };
    check!(ink_edges_as(solid, || store_save_page_render(&nb, pid, &drawn_solid, false)));
    check!(tag_fingerprint() == format!("{:016x}", page_render_fingerprint_for(solid)));
    check!(ink_edges_as(solid, || store_page_render_kept(&nb, pid, w, h, false)) && !store_page_render_kept(&nb, pid, w, h, false));
    check!(!store_load_page_render(&nb, pid, w, h, &mut back, false));
    check!(ink_edges_as(solid, || store_load_page_render(&nb, pid, w, h, &mut back, false)) && back.px == drawn_solid.px);
    // kept under Smooth: read under Smooth alone, its tag as before
    check!(store_save_page_render(&nb, pid, &drawn_smooth, false));
    check!(tag_fingerprint() == format!("{:016x}", page_render_fingerprint()));
    check!(!ink_edges_as(solid, || store_load_page_render(&nb, pid, w, h, &mut back, false)));
    check!(store_load_page_render(&nb, pid, w, h, &mut back, false) && back.px == drawn_smooth.px);
    // a Pages preview made under Solid is not current under Smooth, and the other way round
    ink_edges_as(solid, || store_save_page_preview(&nb, pid, &drawn_solid));
    check!(ink_edges_as(solid, || store_page_preview_ok(&nb, pid)) && !store_page_preview_ok(&nb, pid));
    store_save_page_preview(&nb, pid, &drawn_smooth);
    check!(store_page_preview_ok(&nb, pid) && !ink_edges_as(solid, || store_page_preview_ok(&nb, pid)));
    check!(ink_edges() == InkEdges::Smooth);
}

// Gray ink (2.4, #418): the same for its two values, with either Ink edges. Each of the four looks has a renderer of
// its own (page_render_fingerprint_look): Gray ink at Smooth keeps Ink edges' two as they were, and Dots gives each
// another, so a picture made at Dots is not shown at Smooth and the other way round, under either Ink edges. A kept
// drawing's tag names its look's renderer; Smooth's fingerprint does not depend on the settings.
fn pictures_follow_gray_ink() {
    let looks = [
        InkLook::SMOOTH,
        InkLook { edges: InkEdges::Solid, gray: GrayInk::Smooth },
        InkLook { edges: InkEdges::Smooth, gray: GrayInk::Dots },
        InkLook { edges: InkEdges::Solid, gray: GrayInk::Dots },
    ];
    let fps: Vec<u64> = looks.iter().map(|&l| page_render_fingerprint_look(l)).collect();
    check!(fps[0] == page_render_fingerprint() && fps[1] == page_render_fingerprint_for(InkEdges::Solid));
    for i in 0..4 {
        check!(fps[i] != 0 && ink_look_as(looks[i], page_render_fingerprint_screen) == fps[i]);
        check!(ink_look_as(looks[i], page_render_fingerprint) == fps[0]);
        for j in 0..i {
            check!(fps[i] != fps[j]);
        }
    }
    let mut nb = NotebookInfo::default();
    check!(store_create("Gray", "", PAPER_NARROW, &mut nb) == 0);
    let (w, h) = (600, 800);
    let p = page_with_ink(w, h);
    check!(store_save_page(&nb, 0, &p) == 0);
    let pid = nb.page_ids[0];
    let ids: Vec<String> = looks.iter().map(|&l| ink_look_as(l, || store_page_source_identity(&nb, pid)).unwrap_or_default()).collect();
    for i in 0..4 {
        check!(ids[i].ends_with(&format!(":{:016x}", fps[i])));
        check!(ids[i].rsplit_once(':').map(|x| x.0) == ids[0].rsplit_once(':').map(|x| x.0));
    }
    let whole = Rect { x: 0, y: 0, w, h };
    let drawn: Vec<Canvas> = looks
        .iter()
        .map(|&l| {
            let mut c = Canvas::default();
            check!(canvas_init(&mut c, w, h) == 0);
            ink_look_as(l, || page_render(&mut c, &p, whole, 300.0));
            c
        })
        .collect();
    // (the page's charcoal line is in dots at Dots: each Dots drawing differs from its Smooth one)
    check!(drawn[2].px != drawn[0].px && drawn[3].px != drawn[1].px);
    let tag_fingerprint = || {
        let tag = std::fs::read_to_string(format!("{}/.page-previews/p{pid}.full.stamp", dir_of(&nb))).unwrap_or_default();
        tag.split('|').nth(2).unwrap_or_default().to_string()
    };
    let mut back = Canvas::default();
    check!(canvas_init(&mut back, w, h) == 0);
    for i in 0..4 {
        // kept under look i: read under it alone, its tag naming its renderer
        check!(ink_look_as(looks[i], || store_save_page_render(&nb, pid, &drawn[i], false)));
        check!(tag_fingerprint() == format!("{:016x}", fps[i]));
        for j in 0..4 {
            check!(ink_look_as(looks[j], || store_page_render_kept(&nb, pid, w, h, false)) == (i == j));
            check!(ink_look_as(looks[j], || store_load_page_render(&nb, pid, w, h, &mut back, false)) == (i == j));
        }
        check!(ink_look_as(looks[i], || store_load_page_render(&nb, pid, w, h, &mut back, false)) && back.px == drawn[i].px);
        // a Pages preview made under look i is current under it alone
        ink_look_as(looks[i], || store_save_page_preview(&nb, pid, &drawn[i]));
        for j in 0..4 {
            check!(ink_look_as(looks[j], || store_page_preview_ok(&nb, pid)) == (i == j));
        }
    }
    check!(ink_look() == InkLook::SMOOTH);
}

#[test]
fn test_render_keep() {
    let root = format!("{}/render-keep-{}", tl_tmp(), std::process::id());
    let _ = std::fs::remove_dir_all(&root);
    check!(store_init(&root) == 0);
    // (before the fingerprint is first taken, as app_init loads them: the papers' text is in it, Cornell's headings,
    // the clefs and the TAB letters, and every_line_of_every_paper_is_in_the_fingerprint tries their grays too)
    check!(font_init() == 0);
    run!(kept_drawings_are_exact_and_only_current);
    run!(drawings_kept_by_2_0_1_are_never_read_and_retired_once);
    run!(every_paper_is_in_the_fingerprint);
    run!(every_line_of_every_paper_is_in_the_fingerprint);
    run!(drawings_kept_under_earlier_papers_are_drawn_again);
    run!(pictures_follow_ink_edges);
    run!(pictures_follow_gray_ink);
    let _ = std::fs::remove_dir_all(&root);
    done(); // (a failed check fails the test: it did not, without this)
}

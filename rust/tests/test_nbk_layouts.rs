// test_nbk_layouts.rs: a Kindle notebook's layouts (issue #480). Each page of a Scribe notebook names the
// template it was written on, and the notebook holds each template's drawing as a vector graphic: nbk.rs reads
// it, nbkpaper.rs draws it, and the import gives each page an image paper of its layout, placed where the ink
// was written. A layout that does not read, or is not in the notebook, leaves its pages blank, and the import
// says how many. The notebooks are made here (tests/nbkfix): nothing of a real one. The last test keeps the
// notebook the scenario z_import_5_kindle_layouts imports (tests/fixtures/scen-kindle) what scenario_notebook
// makes: GRIMOIRE_WRITE_NBK_FIXTURE=1 writes it.
mod nbkfix;
use grimoire::nbk::{nbk_open, NbkCap, NbkDoc, NbkJoin, NbkLayout, NbkLayoutRef, NbkPaint, NbkPen, NbkSeg, NbkShape, NBK_LAYOUT_BOUND, NBK_LAYOUT_OTHER, NBK_OVER_BUDGET};
use grimoire::nbkpaper::{layout_cost, layout_picture, layout_transform, NbkPaintBudget, NbkPaintCost, NBK_PAPER_BOUND, NBK_PAPER_BUDGET, NBK_PAPER_MAX_SHAPE_LINES};
use nbkfix::kvg::{self, GRAY};
use nbkfix::*;
use std::sync::Mutex;

/// One test at a time: the store and stderr are the process's.
static ONE: Mutex<()> = Mutex::new(());

/// The Scribe's canvas, and the page it is imported to (at 300 dpi).
const CW: f64 = 15624.0;
const CH: f64 = 20832.0;
const PW: i32 = 1860;
const PH: i32 = 2480;

/// The gray of the layouts' lines as a gray screen shows it (Rec. 709 luma of 0x888888).
const LINE: u8 = 136;

fn on(fr: &[(String, u32, Vec<u8>)]) -> Vec<(&str, u32, Vec<u8>)> {
    fr.iter().map(|(id, t, v)| (id.as_str(), *t, v.clone())).collect()
}

/// A page `id` with three strokes of its own story, on the layout `layout` names: its fragments.
fn page(id: &str, layout: Option<Vec<u8>>, rng: &mut Rng) -> Vec<(String, u32, Vec<u8>)> {
    page_sized(id, layout, ion::int(15624), ion::int(20832), rng)
}

/// The same on a canvas of the width and height given (Ion values).
fn page_sized(id: &str, layout: Option<Vec<u8>>, cw: Vec<u8>, ch: Vec<u8>, rng: &mut Rng) -> Vec<(String, u32, Vec<u8>)> {
    page_inked(id, layout, cw, ch, strokes_of(rng, 3).0)
}

/// A page with no ink.
fn inkless(id: &str, layout: Option<Vec<u8>>) -> Vec<(String, u32, Vec<u8>)> {
    page_inked(id, layout, ion::int(15624), ion::int(20832), Vec::new())
}

fn page_inked(id: &str, layout: Option<Vec<u8>>, cw: Vec<u8>, ch: Vec<u8>, strokes: Vec<Vec<u8>>) -> Vec<(String, u32, Vec<u8>)> {
    let sid = format!("{id}-s");
    let mut fields = vec![(local("nmdl.canvas_width"), cw), (local("nmdl.canvas_height"), ch)];
    if let Some(l) = layout {
        fields.push((local("nmdl.template_id"), l));
    }
    fields.push((141, ion::list(&[names(&sid)])));
    vec![(id.to_string(), 260, ion::structure(&fields)), (sid.clone(), 259, story(&sid, &strokes, None))]
}

fn named(id: &str) -> Option<Vec<u8>> {
    Some(ion::string(id))
}

/// The Scribe's own "none" (`$349`).
fn none() -> Option<Vec<u8>> {
    Some(ion::symbol(349))
}

/// A notebook of these fragments, its reading order the pages named, its templates and its own layout.
fn database(frags: &[(String, u32, Vec<u8>)], pages: &[&str], templates: &[&str], layout: Option<&str>) -> Vec<u8> {
    fingerprint(&small_notebook_on(&on(frags), pages, templates, layout).0)
}

fn opened(db: Vec<u8>) -> NbkDoc {
    nbk_open(db).unwrap_or_else(|e| panic!("the notebook opens: {e}"))
}

fn template(r: NbkLayoutRef) -> grimoire::nbk::NbkTemplate {
    match r {
        NbkLayoutRef::At(t) => t,
        other => panic!("a template page, not {other:?}"),
    }
}

fn px(p: &grimoire::bgimage::BgPicture, x: i32, y: i32) -> u8 {
    p.px[(y * p.w + x) as usize]
}

// ---- reading ----

// A page is on the template it names, a page that names none on the notebook's own, a page that names the
// Scribe's none on plain paper, and a page that names a template the notebook does not hold on a missing one.
// A template's drawing reads as it was written: its box, its shapes in order, their paths and paint.
#[test]
fn a_pages_layout_is_the_template_it_names() {
    let mut rng = Rng(0x4C41_5901);
    let mut frags = layout_rows(RULED, "ruled_1860x2480", kvg::ruled());
    frags.extend(layout_rows(DOTS, "dots_1860x2480", kvg::dots()));
    frags.extend(page("p-dots", named(DOTS), &mut rng));
    frags.extend(page("p-own", None, &mut rng));
    frags.extend(page("p-plain", none(), &mut rng));
    frags.extend(page("p-gone", named("lay-gone"), &mut rng));
    let mut doc = opened(database(&frags, &["p-dots", "p-own", "p-plain", "p-gone"], &[RULED, DOTS], Some(RULED)));
    assert_eq!(doc.page_count(), 4, "the template pages are not the notebook's");

    let pages: Vec<_> = (0..4).map(|i| doc.page(i).expect("the page reads")).collect();
    assert!(pages.iter().all(|p| p.strokes.len() == 3), "every page keeps its ink");
    let (dots, ruled) = (template(pages[0].layout), template(pages[1].layout));
    assert_eq!(pages[1].layout, doc.default_layout(), "a page that names none is on the notebook's own");
    assert_eq!(pages[2].layout, NbkLayoutRef::Plain);
    assert_eq!(pages[3].layout, NbkLayoutRef::Missing);
    assert_eq!((doc.layout_name(dots).as_str(), doc.layout_name(ruled).as_str()), ("dots", "ruled"), "the name, its size cut off");

    let l = doc.layout(ruled).expect("RULED reads");
    assert_eq!((l.w, l.h), (1860.0, 2480.0));
    assert_eq!(l.shapes.len(), kvg::RULE_LINES + 1, "its rules and its margin");
    let first = &l.shapes[0];
    assert_eq!(first.path, vec![NbkSeg::Move(0.0, kvg::RULE_TOP), NbkSeg::Line(1860.0, kvg::RULE_TOP)]);
    let pen = first.stroke.as_ref().expect("a rule is stroked");
    assert_eq!((pen.paint.argb, pen.width, pen.cap), (GRAY, kvg::RULE_WIDTH, NbkCap::Butt));
    assert!(first.fill.is_none(), "a stroked path with no fill is not filled (SVG)");

    let l = doc.layout(dots).expect("DOTS reads");
    assert_eq!(l.shapes.len(), 24 * 18, "a dot every DOT_STEP both ways");
    let dot = &l.shapes[0];
    assert!(matches!(dot.path[0], NbkSeg::Move(..)) && matches!(dot.path[1], NbkSeg::Cubic(..)) && dot.path[5] == NbkSeg::Close);
    assert_eq!((dot.fill.map(|f| f.argb), dot.stroke.is_none()), (Some(GRAY), true));

    // (and a notebook that names no layout of its own: a page that names none is on plain paper)
    let mut doc = opened(database(&frags, &["p-own"], &[RULED, DOTS], None));
    assert_eq!(doc.page(0).expect("the page reads").layout, NbkLayoutRef::Plain);
    assert_eq!(doc.default_layout(), NbkLayoutRef::Plain);
}

// A drawing holding anything this reader does not draw exactly (a shape of another kind, a property it does not
// know, a path that does not start with a move) does not read, nor does one past a bound.
#[test]
fn a_layout_holding_what_the_reader_does_not_draw_does_not_read() {
    let line = || kvg::line(0.0, 100.0, 1860.0, 100.0);
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("text", kvg::graphic(1860.0, 2480.0, &[ion::structure(&[(249, line()), (159, ion::symbol(274))])]), NBK_LAYOUT_OTHER),
        (
            "clip",
            kvg::graphic(1860.0, 2480.0, &[ion::structure(&[(249, line()), (75, ion::int(GRAY as u64)), (159, ion::symbol(273)), (local("nmdl.type"), ion::int(1))])]),
            NBK_LAYOUT_OTHER,
        ),
        ("nomove", kvg::graphic(1860.0, 2480.0, &[kvg::stroked(kvg::path(&[1.0, 5.0, 5.0]), GRAY, 4.0)]), NBK_LAYOUT_OTHER),
        ("far", kvg::graphic(1860.0, 2480.0, &[kvg::stroked(kvg::line(0.0, 0.0, 1e6, 0.0), GRAY, 4.0)]), NBK_LAYOUT_OTHER),
        ("nobox", kvg::graphic(0.0, 2480.0, &[kvg::stroked(line(), GRAY, 4.0)]), NBK_LAYOUT_OTHER),
        (
            "many",
            kvg::graphic(1860.0, 2480.0, &vec![kvg::stroked(line(), GRAY, 4.0); grimoire::nbk::NBK_LAYOUT_MAX_SHAPES + 1]),
            NBK_LAYOUT_BOUND,
        ),
    ];
    for (name, graphic, why) in cases {
        let id = format!("lay-{name}");
        let mut frags = layout_rows(&id, &format!("{name}_1860x2480"), graphic);
        frags.extend(page("p", named(&id), &mut Rng(7)));
        let mut doc = opened(database(&frags, &["p"], &[&id], None));
        let t = template(doc.page(0).expect("the page reads").layout);
        assert_eq!(doc.layout(t).err(), Some(why), "layout {name}");
    }
}

// A layout's paths hold at most NBK_LAYOUT_MAX_NUMBERS numbers in all (their instructions counted with them).
#[test]
fn a_layout_holds_at_most_its_bound_of_numbers() {
    let max = grimoire::nbk::NBK_LAYOUT_MAX_NUMBERS;
    // (a move and lines: three numbers each)
    let zigzag = |n: usize| {
        let mut items = vec![0.0, 0.0, 100.0];
        while items.len() < n {
            items.extend([1.0, (items.len() % 1860) as f64, 100.0]);
        }
        kvg::graphic(1860.0, 2480.0, &[kvg::stroked(kvg::path(&items), GRAY, 4.0)])
    };
    for (n, want) in [(max, None), (max + 3, Some(NBK_LAYOUT_BOUND))] {
        let mut frags = layout_rows("lay-n", "n_1860x2480", zigzag(n));
        frags.extend(page("p", named("lay-n"), &mut Rng(11)));
        let mut doc = opened(database(&frags, &["p"], &["lay-n"], None));
        let t = template(doc.page(0).expect("the page reads").layout);
        assert_eq!(doc.layout(t).err(), want, "{n} numbers");
    }
}

// Reading a layout is charged to the notebook's budget for what decoding it costs, not its bytes alone: a
// layout of many small numbers, read again and again, uses the budget up.
#[test]
fn reading_a_layout_is_charged_to_the_notebooks_budget() {
    let mut items = vec![0.0, 0.0, 100.0];
    while items.len() < 180_000 {
        items.extend([1.0, 7.0, 100.0]);
    }
    let graphic = kvg::graphic(1860.0, 2480.0, &[kvg::stroked(kvg::path(&items), GRAY, 4.0)]);
    let mut frags = layout_rows("lay-big", "big_1860x2480", graphic);
    frags.extend(page("p", named("lay-big"), &mut Rng(12)));
    let db = database(&frags, &["p"], &["lay-big"], None);
    assert!(db.len() < 1 << 20, "a file of {} bytes, its numbers a byte or two each", db.len());
    let mut doc = opened(db);
    let t = template(doc.page(0).expect("the page reads").layout);
    let read: Vec<_> = (0..4).map(|_| doc.layout(t).err()).collect();
    // (each read costs some 23 MB of decoding against a budget of 64 MB: the third does not fit, and what it
    // decoded before it stopped is charged too, so the notebook has nothing left for a page)
    assert_eq!(read, [None, None, Some(NBK_LAYOUT_BOUND), Some(NBK_LAYOUT_BOUND)]);
    assert_eq!(doc.page(0).err(), Some(NBK_OVER_BUDGET));
}

// A layout that does not read is not read again: here one decoded whole (some 25 MB of the notebook's 64 MB
// budget) and then past the bound on its numbers, asked for three times, is charged once, and leaves the
// notebook room for its page.
#[test]
fn a_layout_that_does_not_read_is_not_read_again() {
    let mut items = vec![0.0, 0.0, 100.0];
    while items.len() < 199_998 {
        items.extend([1.0, 7.0, 100.0]);
    }
    let graphic = kvg::graphic(1860.0, 2480.0, &[kvg::stroked(kvg::path(&items), GRAY, 4.0)]);
    let mut frags = layout_rows("lay-over", "over_1860x2480", graphic);
    frags.extend(page("p", named("lay-over"), &mut Rng(13)));
    let mut doc = opened(database(&frags, &["p"], &["lay-over"], None));
    let t = template(doc.page(0).expect("the page reads").layout);
    let at = std::time::Instant::now();
    assert_eq!(doc.layout(t).err(), Some(NBK_LAYOUT_BOUND));
    let first = at.elapsed();
    let at = std::time::Instant::now();
    for _ in 0..2 {
        assert_eq!(doc.layout(t).err(), Some(NBK_LAYOUT_BOUND));
    }
    assert!(at.elapsed() < first / 10, "not read again: {:?} after {first:?}", at.elapsed());
    assert_eq!(doc.page(0).map(|p| p.strokes.len()), Ok(3));
}

// A page's canvas that is not a finite size of at least a pixel is the Scribe's own, and the painter draws on no
// canvas but such a size.
#[test]
fn a_canvas_that_is_no_size_is_the_scribes() {
    let mut rng = Rng(0x4C41_5907);
    let mut frags = layout_rows(RULED, "ruled_1860x2480", kvg::ruled());
    frags.extend(page_sized("p-inf", named(RULED), ion::float(f64::INFINITY), ion::float(5e-324), &mut rng));
    frags.extend(page_sized("p-nan", named(RULED), ion::float(f64::NAN), ion::float(0.5), &mut rng));
    frags.extend(page_sized("p-far", named(RULED), ion::float(2e6), ion::float(1e300), &mut rng));
    frags.extend(page_sized("p-big", named(RULED), ion::float(1e6), ion::float(1.0), &mut rng));
    let mut doc = opened(database(&frags, &["p-inf", "p-nan", "p-far", "p-big"], &[RULED], None));
    for i in 0..3 {
        let pg = doc.page(i).expect("the page reads");
        assert_eq!((pg.canvas_w, pg.canvas_h), (CW, CH), "page {}", i + 1);
    }
    let pg = doc.page(3).expect("the page reads");
    assert_eq!((pg.canvas_w, pg.canvas_h), (1e6, 1.0), "the canvas sides allowed: 1 to NBK_CANVAS_MAX");
    let t = template(doc.page(0).unwrap().layout);
    let l = doc.layout(t).expect("RULED reads");
    let none = |cw: f64, ch: f64| layout_picture(&l, cw, ch, PW, PH, &mut NbkPaintBudget::default()).err();
    // (the last two: within the sides allowed, but the layout squeezed past NBK_PAPER_MIN_SCALE)
    for (cw, ch) in [(f64::INFINITY, CH), (CW, 5e-324), (f64::NAN, CH), (0.5, CH), (CW, -CH), (CW, 1e300), (2e6, CH), (1.0, 1e6), (1e6, 1.0)] {
        assert_eq!(none(cw, ch), Some(NBK_PAPER_BOUND), "a canvas of {cw} x {ch}");
    }
    assert!(none(CW, CH).is_none());
}

// ---- drawing ----

/// A black pen.
fn pen(width: f64, cap: NbkCap, join: NbkJoin, miter_limit: f64, dashes: &[f64]) -> NbkPen {
    NbkPen { paint: NbkPaint { argb: 0xFF00_0000, opacity: 1.0 }, width, cap, join, miter_limit, dashes: dashes.to_vec(), dash_offset: 0.0 }
}

fn stroked(path: Vec<NbkSeg>, p: NbkPen) -> NbkShape {
    NbkShape { path, fill: None, stroke: Some(p) }
}

/// A layout of the page's size (its box pixels the page's) or of a 1000 x 1000 box (fitted to the width: 1.86 page
/// pixels a box pixel).
fn page_box(shapes: Vec<NbkShape>) -> NbkLayout {
    NbkLayout { w: PW as f64, h: PH as f64, shapes }
}

fn square_box(shapes: Vec<NbkShape>) -> NbkLayout {
    NbkLayout { w: 1000.0, h: 1000.0, shapes }
}

/// The picture of l, in a time that is seconds at the most, or why it is not drawn.
fn timed(l: &NbkLayout) -> Result<grimoire::bgimage::BgPicture, &'static str> {
    let at = std::time::Instant::now();
    let r = layout_picture(l, CW, CH, PW, PH, &mut NbkPaintBudget::default());
    let took = at.elapsed();
    eprintln!("{} in {took:?}", if r.is_ok() { "drawn" } else { "not drawn" });
    assert!(took.as_secs_f64() < 5.0, "{took:?}");
    r
}

// A layout's picture has its lines where the template drew them on the Scribe's page: on a page the canvas's size
// at 300 dpi, pixel for pixel; on a page of another size, scaled as the ink is; a box of another shape than the
// page fitted inside it, centred.
#[test]
fn a_layouts_picture_has_its_lines_where_the_ink_is() {
    let mut rng = Rng(0x4C41_5902);
    let mut frags = layout_rows(RULED, "ruled_1860x2480", kvg::ruled());
    frags.extend(layout_rows(DOTS, "dots_1860x2480", kvg::dots()));
    frags.extend(layout_rows("lay-square", "square_1000x1000", kvg::graphic(1000.0, 1000.0, &[kvg::stroked(kvg::line(0.0, 500.0, 1000.0, 500.0), GRAY, 4.0)])));
    frags.extend(page("p-ruled", named(RULED), &mut rng));
    frags.extend(page("p-dots", named(DOTS), &mut rng));
    frags.extend(page("p-square", named("lay-square"), &mut rng));
    let mut doc = opened(database(&frags, &["p-ruled", "p-dots", "p-square"], &[RULED, DOTS, "lay-square"], None));
    let mut layout = |i| {
        let t = template(doc.page(i).expect("the page reads").layout);
        doc.layout(t).expect("the layout reads")
    };
    let (ruled, dots, square) = (layout(0), layout(1), layout(2));

    let p = layout_picture(&ruled, CW, CH, PW, PH, &mut NbkPaintBudget::default()).expect("RULED draws");
    assert_eq!((p.w, p.h, p.ch, p.px.len()), (PW, PH, 1, (PW * PH) as usize), "8-bit gray of the page's size");
    // (the first rule: 4 px about y 133.5, rows 132 to 134 wholly in it, 131 and 135 half)
    for y in 132..=134 {
        assert_eq!(px(&p, 1000, y), LINE, "row {y} is on the first rule");
    }
    for y in [131, 135] {
        assert!((LINE + 1..255).contains(&px(&p, 1000, y)), "row {y} is half on it");
    }
    for y in (126..=130).chain(136..=140) {
        assert_eq!(px(&p, 1000, y), 255, "row {y} is off it");
    }
    // (the margin, 4 px about x 270.5, between two rules)
    for x in 269..=271 {
        assert_eq!(px(&p, x, 1000), LINE, "column {x} is on the margin");
    }
    assert_eq!((px(&p, 266, 1000), px(&p, 274, 1000)), (255, 255));
    // (the last rule, at 133.5 + 20 x 111)
    assert_eq!((px(&p, 10, 2353), px(&p, 1850, 2353), px(&p, 10, 2348)), (LINE, LINE, 255));

    let p = layout_picture(&dots, CW, CH, PW, PH, &mut NbkPaintBudget::default()).expect("DOTS draws");
    assert_eq!(px(&p, 52, 52), LINE, "a dot's middle");
    assert_eq!(px(&p, 52 + 105 * 17, 52 + 105 * 23), LINE, "the last dot's");
    assert_eq!((px(&p, 105, 52), px(&p, 52, 105), px(&p, 0, 0)), (255, 255, 255), "between the dots");

    // A page of half the size: the rule at y 66.75, 2 px.
    let p = layout_picture(&ruled, CW, CH, PW / 2, PH / 2, &mut NbkPaintBudget::default()).expect("RULED draws at half the size");
    assert_eq!((p.w, p.h), (PW / 2, PH / 2));
    assert_eq!((px(&p, 500, 66), px(&p, 500, 63), px(&p, 500, 70)), (LINE, 255, 255));

    // A square box on a 3:4 page: fitted to the width and centred, its middle line at the page's middle.
    let p = layout_picture(&square, CW, CH, PW, PH, &mut NbkPaintBudget::default()).expect("the square box draws");
    assert_eq!((px(&p, 10, PH / 2), px(&p, 1850, PH / 2)), (LINE, LINE));
    assert_eq!((px(&p, 10, PH / 2 - 8), px(&p, 10, PH / 2 + 8)), (255, 255));
}

// A drawing whose outline or dashes are more than any template's is not drawn at all (NBK_PAPER_MAX_LENGTH,
// NBK_PAPER_MAX_DASHES): the bounds are reckoned before the first pixel.
#[test]
fn a_drawing_past_the_painters_bounds_is_not_drawn() {
    let long = kvg::graphic(1860.0, 2480.0, &vec![kvg::stroked(kvg::line(-9000.0, 0.0, 9000.0, 0.0), GRAY, 4.0); 300]);
    let fine = kvg::graphic(1860.0, 2480.0, &vec![kvg::dashed(kvg::line(0.0, 10.0, 1860.0, 10.0), GRAY, 4.0, &[0.01, 0.01]); 100]);
    for (name, graphic) in [("long", long), ("fine", fine)] {
        let id = format!("lay-{name}");
        let mut frags = layout_rows(&id, &format!("{name}_1860x2480"), graphic);
        frags.extend(page("p", named(&id), &mut Rng(9)));
        let mut doc = opened(database(&frags, &["p"], &[&id], None));
        let t = template(doc.page(0).expect("the page reads").layout);
        let l = doc.layout(t).expect("it reads: the reader's bounds are not the painter's");
        let at = std::time::Instant::now();
        assert_eq!(layout_picture(&l, CW, CH, PW, PH, &mut NbkPaintBudget::default()).err(), Some(NBK_PAPER_BOUND), "layout {name}");
        eprintln!("layout {name} refused in {:?}", at.elapsed());
    }
}

// A stroke is charged for each dash and each end (its caps), and each corner (its join, as far as the miter
// limit lets it reach): dashes much finer than the pen is wide, or many wide joins, are past a bound before any of
// it is drawn; within the bounds, the drawing takes a moment.
#[test]
fn a_strokes_dashes_ends_and_joins_are_charged() {
    let across = vec![NbkSeg::Move(-4000.0, 500.0), NbkSeg::Line(4000.0, 500.0)];
    for (width, dashes) in [(4000.0, [0.02005, 0.02005]), (1300.0, [0.02005, 0.02005]), (4000.0, [1.0, 1.0]), (40.0, [0.5, 0.5])] {
        let l = square_box(vec![stroked(across.clone(), pen(width, NbkCap::Round, NbkJoin::Miter, 4.0, &dashes))]);
        assert_eq!(timed(&l).err(), Some(NBK_PAPER_BOUND), "dashes {dashes:?} on a pen {width} wide");
    }
    // (wide round dashes within the bounds: drawn)
    let l = square_box(vec![stroked(across.clone(), pen(2000.0, NbkCap::Round, NbkJoin::Miter, 4.0, &[40.0, 40.0]))]);
    timed(&l).expect("a hundred wide dashes drawn");

    // A path back and forth: each turn a join. Miters reach out the miter limit's widths.
    let back_and_forth_over = |turns: usize, span: f64| {
        let mut p = vec![NbkSeg::Move(100.0, 500.0)];
        for k in 0..turns {
            p.push(NbkSeg::Line(if k % 2 == 0 { 100.0 + span } else { 100.0 }, 500.0 + (k % 3) as f64));
        }
        p
    };
    let back_and_forth = |turns: usize| back_and_forth_over(turns, 800.0);
    let spikes = square_box(vec![stroked(back_and_forth(40), pen(20.0, NbkCap::Butt, NbkJoin::Miter, 100.0, &[]))]);
    let c = layout_cost(&spikes, CW, CH, PW, PH).expect("within the bounds");
    assert!(c.length >= 40.0 * 100.0 * 20.0 * 1.86, "each join charged its miter's reach: {c:?}");
    let blunt = square_box(vec![stroked(back_and_forth(40), pen(20.0, NbkCap::Butt, NbkJoin::Miter, 4.0, &[]))]);
    let b = layout_cost(&blunt, CW, CH, PW, PH).expect("within the bounds");
    assert!(c.length - b.length >= 40.0 * (100.0 - 4.0) * 20.0 * 1.86, "{c:?} {b:?}");
    timed(&spikes).expect("drawn");
    for turns in [2000, 20_000] {
        let round = square_box(vec![stroked(back_and_forth(turns), pen(300.0, NbkCap::Round, NbkJoin::Round, 4.0, &[]))]);
        assert_eq!(timed(&round).err(), Some(NBK_PAPER_BOUND), "{turns} round joins");
    }
    // (round joins within the reckoned bounds whose outline, counted as it is made, is past its bound of lines)
    let round = square_box(vec![stroked(back_and_forth_over(2000, 50.0), pen(250.0, NbkCap::Round, NbkJoin::Round, 4.0, &[]))]);
    assert!(layout_cost(&round, CW, CH, PW, PH).is_ok());
    assert_eq!(timed(&round).err(), Some(NBK_PAPER_BOUND));
    let round = square_box(vec![stroked(back_and_forth(60), pen(300.0, NbkCap::Round, NbkJoin::Round, 4.0, &[]))]);
    let p = timed(&round).expect("60 round joins drawn");
    assert_eq!((px(&p, PW / 2, PH / 2), px(&p, 5, 5)), (0, 255));
}

// vello counts a row's winding in 16 bits. No fill here has more lines than NBK_PAPER_MAX_SHAPE_LINES, and a fill
// winds no more than its lines, so its winding stays within that count: at the bound, outlines overlapping as far
// as a fill's lines allow are drawn (this build checks every sum), and past it the drawing is not drawn.
#[test]
fn a_fill_winds_within_vellos_count() {
    // (triangles over the page's left side, every one over the others: three lines each)
    let overlapping = |n: usize| {
        let mut path = Vec::new();
        for _ in 0..n {
            path.extend([NbkSeg::Move(-2.0, 1000.0), NbkSeg::Line(2.0, 1005.0), NbkSeg::Line(-2.0, 1010.0), NbkSeg::Close]);
        }
        page_box(vec![NbkShape { path, fill: Some(NbkPaint { argb: 0xFF00_0000, opacity: 1.0 }), stroke: None }])
    };
    let most = NBK_PAPER_MAX_SHAPE_LINES / 3;
    let p = timed(&overlapping(most)).expect("drawn at the bound");
    assert_eq!((px(&p, 0, 1005), px(&p, 6, 1005), px(&p, 0, 990)), (0, 255, 255));
    assert_eq!(timed(&overlapping(most + 1)).err(), Some(NBK_PAPER_BOUND));
}

// What a drawing costs that takes no flattening (its outline's length, its dashes, its area) is reckoned before
// any of its curves is flattened, and the flattening that counts its lines stops once a shape has more than it
// may: a drawing past either is refused in moments, however many curves it holds.
#[test]
fn a_drawing_is_reckoned_before_it_is_flattened() {
    let black = Some(NbkPaint { argb: 0xFF00_0000, opacity: 1.0 });
    let curves = |r: f64, at: f64, n: usize| {
        let mut path = vec![NbkSeg::Move(at, at)];
        path.extend(std::iter::repeat_n(NbkSeg::Cubic(at + r, at + r, at - r, at + r, at, at), n));
        path
    };
    let shape = |path: Vec<NbkSeg>, fill: bool| {
        let stroke = (!fill).then(|| pen(1.0, NbkCap::Butt, NbkJoin::Miter, 4.0, &[]));
        NbkShape { path, fill: if fill { black } else { None }, stroke }
    };
    for fill in [true, false] {
        // (a box one pixel wide, its width scaled to the page's: curves far wider than it, on a canvas as tall as
        // the box and on the Scribe's own)
        let thin = |h: f64| NbkLayout { w: 1.0, h, shapes: vec![shape(curves(65535.0, 0.0, 27_000), fill)] };
        let cases = [
            ("wide, on a tall canvas", thin(16384.0), CW, 16384.0 * CW),
            ("wide", thin(1000.0), CW, CH),
            // (and on the page's own box: small curves, each flattened to a few lines, too many of them)
            ("small", page_box(vec![shape(curves(2.0, 100.0, 27_000), fill)]), CW, CH),
        ];
        for (name, l, cw, ch) in cases {
            let at = std::time::Instant::now();
            let r = layout_picture(&l, cw, ch, PW, PH, &mut NbkPaintBudget::default());
            let took = at.elapsed();
            eprintln!("{name} curves, {}: refused in {took:?}", if fill { "filled" } else { "stroked" });
            assert_eq!(r.err(), Some(NBK_PAPER_BOUND), "{name}");
            assert!(took.as_secs_f64() < 0.01, "{name}: {took:?}");
        }
    }
    // (the tall canvas is past the sides a canvas may have; the other two land on the page, and are refused by
    // their cost)
    assert!(layout_transform(&NbkLayout { w: 1.0, h: 16384.0, shapes: vec![] }, CW, 16384.0 * CW, PW, PH).is_none());
    assert!(layout_transform(&NbkLayout { w: 1.0, h: 1000.0, shapes: vec![] }, CW, CH, PW, PH).is_some());
    let wide = NbkLayout { w: 1.0, h: 1000.0, shapes: vec![shape(curves(65535.0, 0.0, 1), true)] };
    assert!(layout_cost(&wide, CW, CH, PW, PH).is_ok_and(|c| c.length > 100_000.0), "one such curve is within the bounds");
}

// A dash or a subpath of no length draws its caps, as SVG draws them: a round cap's dot, a square cap's square; a
// butt cap's nothing, and nothing of a move alone.
#[test]
fn a_dash_or_subpath_of_no_length_draws_its_caps() {
    let round = |d: &[f64]| pen(10.0, NbkCap::Round, NbkJoin::Miter, 4.0, d);
    let l = page_box(vec![
        stroked(vec![NbkSeg::Move(100.0, 300.0), NbkSeg::Line(400.0, 300.0)], round(&[0.0, 50.0])),
        stroked(vec![NbkSeg::Move(600.0, 300.0), NbkSeg::Line(600.0, 300.0)], round(&[])),
        stroked(vec![NbkSeg::Move(800.0, 300.0), NbkSeg::Close], pen(10.0, NbkCap::Square, NbkJoin::Miter, 4.0, &[])),
        stroked(vec![NbkSeg::Move(1000.0, 300.0), NbkSeg::Line(1000.0, 300.0)], pen(10.0, NbkCap::Butt, NbkJoin::Miter, 4.0, &[])),
        stroked(vec![NbkSeg::Move(1200.0, 300.0)], round(&[])),
    ]);
    let p = timed(&l).expect("drawn");
    let dark = |x, y| px(&p, x, y) < 64;
    assert!(dark(100, 300) && dark(150, 300) && dark(350, 300), "a dot at each dash");
    assert!(!dark(125, 300) && !dark(100, 307), "and nothing between them");
    assert!(dark(600, 300) && !dark(600, 307) && !dark(607, 300), "a dot");
    assert!(dark(800, 300) && dark(803, 303) && dark(796, 296) && !dark(807, 300), "a square");
    assert!(!dark(1000, 300) && !dark(1200, 300), "nothing");
}

// All of a notebook's drawings take their cost from one budget: a drawing it has no more room for is not drawn,
// and takes nothing from it.
#[test]
fn a_notebooks_drawings_share_one_budget() {
    let l = page_box(vec![stroked(vec![NbkSeg::Move(0.0, 100.0), NbkSeg::Line(1860.0, 100.0)], pen(4.0, NbkCap::Butt, NbkJoin::Miter, 4.0, &[]))]);
    let c = layout_cost(&l, CW, CH, PW, PH).expect("within the bounds");
    assert!(c.length >= 2.0 * 1860.0, "both sides of the line: {c:?}");
    let mut budget = NbkPaintBudget { left: NbkPaintCost { length: 2.5 * c.length, ..NbkPaintBudget::default().left } };
    for _ in 0..2 {
        layout_picture(&l, CW, CH, PW, PH, &mut budget).expect("drawn");
    }
    let left = budget;
    assert_eq!(layout_picture(&l, CW, CH, PW, PH, &mut budget).err(), Some(NBK_PAPER_BUDGET));
    assert_eq!(budget, left, "a drawing not drawn takes nothing");
    assert!((budget.left.length - 0.5 * c.length).abs() < 1e-6);
}

// ---- the import ----

/// What the code under test writes to stderr (grimoire.log) while f runs.
fn logged<R>(dir: &std::path::Path, f: impl FnOnce() -> R) -> (R, String) {
    let path = dir.join("captured.log");
    let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    // SAFETY: dup, open, dup2 and close on descriptor 2 and on descriptors this function opens and closes.
    let saved = unsafe {
        let saved = libc::dup(2);
        let fd = libc::open(c.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, 0o644 as libc::c_uint);
        assert!(fd >= 0, "the log file opens");
        libc::dup2(fd, 2);
        libc::close(fd);
        saved
    };
    let r = f();
    // SAFETY: puts descriptor 2 back from the copy made above, and closes the copy.
    unsafe {
        libc::dup2(saved, 2);
        libc::close(saved);
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    eprint!("{text}");
    (r, text)
}

/// The import of a folder holding `nbk`, as the import child runs it, into a fresh data root: its result, its
/// log, the notebook made (if any) and the temporary directory (for the caller to remove).
fn import(name: &str, nbk: &[u8]) -> (i32, String, Option<grimoire::prelude::NotebookInfo>, std::path::PathBuf) {
    let tmp = tmp_root(name);
    let root = tmp.join("grimoire");
    let folder = root.join("import").join("A Kindle notebook");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("nbk"), nbk).unwrap();
    assert_eq!(grimoire::prelude::store_init(root.to_str().unwrap()), 0);
    grimoire::prelude::store_set_device(300.0, PW, PH);
    let (rc, log) = logged(&tmp, || grimoire::bgwork_template::bg_import_folder(folder.to_str().unwrap(), 300.0));
    let mut list = Vec::new();
    grimoire::prelude::store_list(&mut list);
    (rc, log, list.into_iter().next(), tmp)
}

fn page_of(nb: &grimoire::prelude::NotebookInfo, i: usize) -> Box<grimoire::prelude::Page> {
    let mut page = None;
    assert_eq!(grimoire::prelude::store_load_page(nb, i as i32, nb.page_w, nb.page_h, &mut page), 0);
    page.unwrap_or_else(|| panic!("page {} reads", i + 1))
}

/// Page paper k of notebook nb as the editor draws it.
fn drawn(nb: &grimoire::prelude::NotebookInfo, k: grimoire::prelude::PaperKind) -> grimoire::bgimage::BgPicture {
    use grimoire::prelude::*;
    let mut c = Canvas::default();
    assert_eq!(canvas_init(&mut c, nb.page_w, nb.page_h), 0);
    bgimage_render(&mut c, nb.id.as_str(), k, Rect { x: 0, y: 0, w: nb.page_w, h: nb.page_h });
    assert!(!bgimage_take_missing(), "the picture is there");
    BgPicture { px: c.px, w: c.w, h: c.h, ch: 1 }
}

fn files(dir: &std::path::Path, ext: &str) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == ext)).count())
}

// A notebook's pages import on their layouts: each an image paper made once for each layout (role 0, a template:
// a page added after it is on it too), drawn as the Scribe drew it, the notebook's own layout its paper, and the
// ink as it was.
#[test]
fn a_notebooks_layouts_import_as_its_pages_papers() {
    use grimoire::prelude::*;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (file, expect) = notebook(&Plan { pages: 6, stories_per_page: 1, strokes_per_story: 3, layouts: true }, 0x4C41_5903);
    let (rc, log, nb, tmp) = import("grimoire-nbk-layouts", &file);
    assert_eq!(rc, 0, "the notebook imports");
    assert!(log.contains(": 6 page(s) keep their layout, 2 layout(s) drawn\n"), "the import says so");
    let nb = nb.expect("a notebook");
    assert_eq!(nb.npages() as usize, expect.pages);

    let papers: Vec<PaperKind> = (0..expect.pages).map(|i| page_of(&nb, i).paper).collect();
    for (i, (&k, want)) in papers.iter().zip(&expect.layouts).enumerate() {
        assert!(paper_is_image(k) && k.0 >> 24 == 0x50, "page {} is on a template's picture, not {:#x}", i + 1, k.0);
        for (j, other) in expect.layouts.iter().enumerate() {
            assert_eq!(papers[j] == k, other == want, "pages {} and {}: one picture for each layout", i + 1, j + 1);
        }
        assert_eq!(page_of(&nb, i).strokes.len(), expect.strokes_by_page[i], "page {}'s ink", i + 1);
    }
    let own = papers[expect.layouts.iter().position(|l| *l == Some(RULED)).unwrap()];
    assert_eq!(nb.paper, own, "the notebook's own layout is its paper");

    let mut nbdir = String::new();
    assert_eq!(store_notebook_dir(nb.id.as_str(), &mut nbdir, 600), 0);
    let bg = std::path::Path::new(&nbdir).join("bg");
    assert_eq!(files(&bg, "png"), 2, "a picture for each layout");
    assert!(bg.join("index.ini").exists());
    let list = std::fs::read_to_string(bg.join("pages.ini")).expect("bg/pages.ini");
    for (&pid, &k) in nb.page_ids.iter().zip(&papers) {
        assert!(list.contains(&format!("p{pid}={}\n", k.0)), "bg/pages.ini names page {pid}'s paper");
    }

    let ruled = drawn(&nb, own);
    assert_eq!((ruled.w, ruled.h), (PW, PH));
    assert_eq!((px(&ruled, 1000, 133), px(&ruled, 1000, 129), px(&ruled, 270, 1000)), (LINE, 255, LINE), "RULED's rule, and its margin");
    let dots = drawn(&nb, papers[expect.layouts.iter().position(|l| *l == Some(DOTS)).unwrap()]);
    assert_eq!((px(&dots, 52, 52), px(&dots, 105, 52), px(&dots, 1000, 133)), (LINE, 255, 255), "DOTS's dot, and no rule");

    // The Library's thumbnail is page 1 (on RULED) at a third of its size: its first rule on row 44, and the rows
    // between the rules white (but for the page's ink).
    assert_eq!(expect.layouts[0], Some(RULED));
    let pgm = std::fs::read(std::path::Path::new(&nbdir).join("thumb.pgm")).expect("thumb.pgm");
    let head = format!("P5\n{} {}\n255\n", PW / 3, PH / 3);
    assert!(pgm.starts_with(head.as_bytes()), "an 8-bit gray PGM of a third of the page");
    let row = |y: i32| &pgm[head.len() + (y * (PW / 3)) as usize..][..(PW / 3) as usize];
    let share = |y: i32, f: fn(u8) -> bool| row(y).iter().filter(|&&v| f(v)).count() as f64 / (PW / 3) as f64;
    assert!(share(44, |v| v <= LINE + 4) > 0.8, "row 44 is on the first rule");
    assert!(share(62, |v| v == 255) > 0.8, "row 62 is between the rules");

    // A page added after page 1 is on its layout too.
    let mut nb = nb;
    let k = store_new_page_paper(&nb, papers[0]);
    assert_eq!(k, papers[0], "a page added after a template's page is on the template");
    assert_eq!(store_add_page(&mut nb, 1, k), 0);
    assert_eq!(nb.npages() as usize, expect.pages + 1);
    assert_eq!((page_of(&nb, 1).paper, page_of(&nb, 1).strokes.len()), (papers[0], 0), "the added page");
    assert_eq!(px(&drawn(&nb, page_of(&nb, 1).paper), 1000, 133), LINE);
    let _ = std::fs::remove_dir_all(&tmp);
}

// A layout that does not read leaves its pages blank, as does one the notebook does not hold, and a page on the
// Scribe's none is blank: the notebook still imports, and the import says how many pages and which layout, by
// its name alone.
#[test]
fn a_layout_that_does_not_read_leaves_its_pages_blank() {
    use grimoire::prelude::*;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut rng = Rng(0x4C41_5904);
    let odd = kvg::graphic(1860.0, 2480.0, &[ion::structure(&[(249, kvg::line(0.0, 100.0, 1860.0, 100.0)), (159, ion::symbol(274))])]);
    let mut frags = layout_rows("lay-odd", "odd_1860x2480", odd);
    frags.extend(layout_rows(RULED, "ruled_1860x2480", kvg::ruled()));
    frags.extend(page("p1", named("lay-odd"), &mut rng));
    frags.extend(page("p2", None, &mut rng));
    frags.extend(page("p3", named(RULED), &mut rng));
    frags.extend(page("p4", named("lay-gone"), &mut rng));
    frags.extend(page("p5", none(), &mut rng));
    let db = database(&frags, &["p1", "p2", "p3", "p4", "p5"], &["lay-odd", RULED], Some("lay-odd"));
    let (rc, log, nb, tmp) = import("grimoire-nbk-layouts-blank", &db);
    assert_eq!(rc, 0, "the notebook imports");
    assert!(log.contains(": 1 page(s) keep their layout, 1 layout(s) drawn\n"), "{log}");
    assert!(log.contains(": 2 page(s) left blank: layout odd does not read (it holds what this reader does not draw)\n"), "{log}");
    assert!(log.contains(": 1 page(s) left blank: their layout is not in the notebook\n"), "{log}");
    let nb = nb.expect("a notebook");
    let papers: Vec<PaperKind> = (0..5).map(|i| page_of(&nb, i).paper).collect();
    assert!(paper_is_image(papers[2]), "page 3 is on RULED");
    for i in [0, 1, 3, 4] {
        assert_eq!(papers[i], PAPER_BLANK, "page {} is blank", i + 1);
        assert_eq!(page_of(&nb, i).strokes.len(), 3, "page {} keeps its ink", i + 1);
    }
    assert_eq!(nb.paper, PAPER_BLANK, "the notebook's own layout does not read: its paper is blank");
    let _ = std::fs::remove_dir_all(&tmp);
}

// A layout past a bound, the reader's or the painter's, leaves its pages blank and the notebook imports.
#[test]
fn a_layout_past_a_bound_leaves_its_pages_blank() {
    use grimoire::prelude::*;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut rng = Rng(0x4C41_5905);
    let line = kvg::stroked(kvg::line(0.0, 100.0, 1860.0, 100.0), GRAY, 4.0);
    let layouts = [
        ("many", kvg::graphic(1860.0, 2480.0, &vec![line.clone(); grimoire::nbk::NBK_LAYOUT_MAX_SHAPES + 1])),
        ("long", kvg::graphic(1860.0, 2480.0, &vec![kvg::stroked(kvg::line(-9000.0, 0.0, 9000.0, 0.0), GRAY, 4.0); 300])),
        ("fine", kvg::graphic(1860.0, 2480.0, &vec![kvg::dashed(kvg::line(0.0, 10.0, 1860.0, 10.0), GRAY, 4.0, &[0.01, 0.01]); 100])),
    ];
    let mut frags = Vec::new();
    let mut ids = Vec::new();
    for (name, graphic) in layouts {
        let id = format!("lay-{name}");
        frags.extend(layout_rows(&id, &format!("{name}_1860x2480"), graphic));
        frags.extend(page(&format!("p-{name}"), named(&id), &mut rng));
        ids.push(id);
    }
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let db = database(&frags, &["p-many", "p-long", "p-fine"], &ids, None);
    let at = std::time::Instant::now();
    let (rc, log, nb, tmp) = import("grimoire-nbk-layouts-bound", &db);
    eprintln!("imported in {:?}", at.elapsed());
    assert_eq!(rc, 0, "the notebook imports");
    assert!(log.contains(": 1 page(s) left blank: layout many does not read (its drawing is past a bound)\n"), "{log}");
    for name in ["long", "fine"] {
        assert!(log.contains(&format!(": 1 page(s) left blank: layout {name} is not drawn (its drawing is past a bound)\n")), "{log}");
    }
    let nb = nb.expect("a notebook");
    for i in 0..3 {
        assert_eq!(page_of(&nb, i).paper, PAPER_BLANK, "page {} is blank", i + 1);
    }
    let mut nbdir = String::new();
    assert_eq!(store_notebook_dir(nb.id.as_str(), &mut nbdir, 600), 0);
    assert!(!std::path::Path::new(&nbdir).join("bg").exists(), "no picture is written");
    let _ = std::fs::remove_dir_all(&tmp);
}

// A notebook's pages may each set their own canvas, and a layout is drawn for each canvas it is on: the drawings
// share one budget (a drawing past what is left of it is not drawn), and past NBK_MAX_DRAWINGS (16) no more are
// made. Their pages are blank, the notebook imports, and the import says how many.
#[test]
fn a_notebooks_drawings_are_bounded_together() {
    use grimoire::prelude::*;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut rng = Rng(0x4C41_5908);
    // (six fills over the whole page: six pages' area, of the budget's 64)
    let over = kvg::path(&[0.0, -100.0, -100.0, 1.0, 1960.0, -100.0, 1.0, 1960.0, 2580.0, 1.0, -100.0, 2580.0, 4.0]);
    let mut frags = layout_rows("lay-area", "area_1860x2480", kvg::graphic(1860.0, 2480.0, &vec![kvg::filled(over, 0xFFEE_EEEE); 6]));
    let ids: Vec<String> = (0..18).map(|k| format!("p{k}")).collect();
    for (k, id) in ids.iter().enumerate() {
        frags.extend(page_sized(id, named("lay-area"), ion::int(15624 + 8 * k as u64), ion::int(20832), &mut rng));
    }
    let order: Vec<&str> = ids.iter().map(String::as_str).collect();
    let at = std::time::Instant::now();
    let (rc, log, nb, tmp) = import("grimoire-nbk-layouts-many", &database(&frags, &order, &["lay-area"], None));
    eprintln!("imported in {:?}", at.elapsed());
    assert_eq!(rc, 0, "the notebook imports");
    assert!(log.contains(": 10 page(s) keep their layout, 1 layout(s) drawn\n"), "{log}");
    let refused = ": 1 page(s) left blank: layout area is not drawn (the notebook's layouts cost more to draw than an import allows)\n";
    assert_eq!(log.matches(refused).count(), 6, "{log}");
    assert!(log.contains(": 2 page(s) left blank: past the 16 layout drawings an import makes\n"), "{log}");
    let nb = nb.expect("a notebook");
    for i in 0..18 {
        let pg = page_of(&nb, i);
        assert_eq!(paper_is_image(pg.paper), i < 10, "page {}", i + 1);
        assert_eq!(pg.strokes.len(), 3, "page {} keeps its ink", i + 1);
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

// ---- the scenario's notebook ----

/// The notebook z_import_5_kindle_layouts imports: three pages, the first on the notebook's own layout (RULED,
/// naming none), the second on the Scribe's none, the third on GRID (naming it). Only the second has ink, so the
/// scenario sees the first and third as their layouts alone.
fn scenario_notebook() -> Vec<u8> {
    let mut rng = Rng(0x4C41_5906);
    let mut frags = layout_rows(RULED, "ruled_1860x2480", kvg::ruled());
    frags.extend(layout_rows("lay-grid", "grid_1860x2480", kvg::grid()));
    frags.extend(inkless("p1", None));
    frags.extend(page("p2", none(), &mut rng));
    frags.extend(inkless("p3", named("lay-grid")));
    database(&frags, &["p1", "p2", "p3"], &[RULED, "lay-grid"], Some(RULED))
}

#[test]
fn the_scenarios_kindle_notebook_is_what_the_generator_makes() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/scen-kindle/Layouts/nbk");
    let want = scenario_notebook();
    if std::env::var_os("GRIMOIRE_WRITE_NBK_FIXTURE").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &want).unwrap();
        return;
    }
    let have = std::fs::read(&path).unwrap_or_default();
    assert!(have == want, "{} is not what scenario_notebook makes now (GRIMOIRE_WRITE_NBK_FIXTURE=1 writes it)", path.display());
}

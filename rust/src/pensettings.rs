//! pensettings.c: per-tool pressure / tilt sensitivity. Tabs per tool, one slider per
//! tweakable parameter, a live pressure curve, a raw-vs-mapped readout, and a test pad that
//! draws with the tool being tuned.

use crate::globalui::{gui_gothic, gui_head_h, gui_margin, gui_page_title_px, gui_row_min_h, gui_status_h, gui_top_button_h};
use crate::prelude::*;
use std::f32::consts::PI;
use std::rc::Rc;

const H_BACK: i32 = 1;
const H_TAB: i32 = 2;
const H_RESET: i32 = 3;
const H_CLEAR: i32 = 4;
const H_SLIDER: i32 = 5;
const H_PAD: i32 = 6;
const H_ERASER_MODE: i32 = 7;
/// The X at the top right: back to the screen Settings was opened over, closing all of Settings.
const H_CLOSE: i32 = 8;
/// The sliders' page arrows, where they take more than one page (PenFit::Stacked, PenFit::Columns).
const H_PREV: i32 = 9;
const H_NEXT: i32 = 10;

/// How Pen feel lays itself out (#362). Roomy is the layout it always had: the curve and the test
/// pad side by side, 500 px high, the readout under them and every slider under that, sharing what
/// is left. Where that leaves a row less than a touch target (6 mm: sideways on a Scribe, either way
/// on a 1404 x 1872 screen, where the rows were 43 px and 7 px apart and the knobs lay over each
/// other), the sliders keep the smallest control's height and page instead: Stacked (upright) keeps
/// Roomy's order with a smaller curve and pad, Columns (sideways) puts the curve, the readout and the
/// pad in a column at the left and the sliders in a column at the right. The mode is the screen's,
/// decided by a drawing tool's thirteen sliders, so changing tabs never moves the curve or the pad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PenFit {
    #[default]
    Roomy,
    Stacked,
    Columns,
}

/// The screen's state (pensettings.c's, which app.h keeps opaque): pensettings_init makes it, in a.ps.
/// Its fields are the translator's, from the C struct, by the rules of PORTING.md.
#[derive(Default)]
pub struct PenSetState {
    pub tab: ToolKind,
    pub ret: ScreenId,
    pub hits: HitList,
    pub press: Press,
    pub pressed: Hit,
    pub has_pressed: bool,
    // slider drag
    /// param table index being dragged, -1 none
    pub active: i32,
    /// (unused in the C too)
    pub sl: Slider,
    pub slider_drag: SliderDrag,
    pub slider_dirty: bool,
    pub last_paint: u32,
    // test pad
    pub pad: Rect,
    pub graph: Rect,
    pub readout: Rect,
    pub drawing: bool,
    pub pen_owner: bool,
    pub bs: BrushState,
    pub sm: Smoother,
    // The precise eraser (eraser_mode 1) and white ink (white) on the pad: erase strokes, as in the
    // editor, restoring the pad as it was drawn bare (its lines and its Clear button), copied here
    // when it is. White on that shows nothing: the pad then has a black swatch to try it on.
    pub paper: Canvas,
    /// empty when there is none
    pub swatch: Rect,
    /// owned copy of the handwritten practice ink
    pub sample: Option<Box<Page>>,
    pub sample_box: Rect,
    pub wipe_x: f32,
    pub wipe_y: f32,
    /// the stroke on the pad is the precise eraser's
    pub erasing: bool,
    /// the stroke on the pad is white ink
    pub whiting: bool,
    /// whole-stroke eraser: hits practice ink on its tab, clears the other pads
    pub wiping: bool,
    /// last pen pressure seen on the pad (-1 none)
    pub live_raw: f32,
    pub live_tx: f32,
    pub live_ty: f32,
    pub last_readout: u32,
    pub slider_rows: [Rect; 16],
    pub slider_param: [i32; 16],
    pub nsliders: i32,
    // Where room is short (#362)
    pub fit: PenFit,
    /// the height each slider row is given (its hit is 10 px in from each edge)
    pub row_h: i32,
    /// the sliders' page shown, from 0, and how many the tab's sliders take (1 when they all fit)
    pub page: i32,
    pub pages: i32,
    /// the page arrows, empty with one page
    pub prev: Rect,
    pub next: Rect,
    /// the sliders' label and value part (Slider::text_w), 0 for the slider's own 42% (Roomy)
    pub text_w: i32,
    /// the Eraser row's two choices and the note under it, as drawn (empty on the other tabs)
    pub eraser_row: Rect,
    pub eraser_note: Rect,
    /// the size the title is drawn at here, 0 when the header draws it at its own
    pub title_px: f32,
}

/// The screen's state (the C's `S`, a->ps).
fn st(a: &mut App) -> &mut PenSetState {
    a.ps.as_deref_mut().expect("Pen feel's state: pensettings_init has not run")
}

fn visible_param(pi: &ParamInfo, t: ToolKind) -> bool {
    t != TOOL_ERASER || pi.eraser_uses
}

fn value_text(pi: &ParamInfo, v: f32, buf: &mut String, cap: usize) {
    if pi.unit == "deg" {
        // TRANSLATORS: an angle on Pen feel's sliders and in its readout ("45 deg"); "%d°" is fine.
        csnprintf!(buf, cap, tr("%d deg"), v.round_ties_even() as i32);
    } else if pi.unit == "mm" {
        csnprintf!(buf, cap, "%.2f mm", v);
    } else if pi.unit == "x" {
        // TRANSLATORS: the value of Pen feel's Tilt widens slider: how much wider the line gets with the
        // pen on its side, a percentage ("+35%"; in Spanish "+35 %", the usual spacing), up
        // to +400%. Right of its slider's name, at 44 px in bold: the two share 740 px, the value takes
        // what it needs (about 150 px for "+400 %" in Gothic, 120 in Classic) and the name the rest.
        csnprintf!(buf, cap, tr("+%.0f%%"), v * 100.0);
    } else {
        csnprintf!(buf, cap, "%.2f", v);
    }
}

fn draw_graph(a: &mut App) {
    let App { screen: c, settings, ps, .. } = &mut *a;
    let s = ps.as_deref().expect("Pen feel's state");
    let g = s.graph;
    let p = &settings.tools[s.tab.0 as usize];
    // Clear enough margin for the live dot (it can sit on the graph's edge).
    canvas_fill(c, rect_inflate(g, ui_px(26.0)), 255);
    canvas_rect_outline(c, g, ui_px(3.0), 0);
    // Quarter grid.
    for i in 1..4 {
        canvas_hline(c, g.x, g.x + g.w, g.y + g.h * i / 4, 1, 200);
        canvas_vline(c, g.x + g.w * i / 4, g.y, g.y + g.h, 1, 200);
    }
    // Deadzone + "full at" markers.
    let fx = g.x + (p.pressure_floor * g.w as f32) as i32;
    let cx = g.x + (p.pressure_ceiling * g.w as f32) as i32;
    let mut y = g.y;
    while y < g.y + g.h {
        canvas_vline(c, fx, y, y + ui_px(12.0), ui_px(3.0), 120);
        canvas_vline(c, cx, y, y + ui_px(12.0), ui_px(3.0), 120);
        y += ui_px(24.0);
    }
    let (mut px, mut py) = (0.0f32, 0.0f32);
    for i in 0..=64 {
        let x = i as f32 / 64.0;
        let y = brush_pressure(p, x);
        // (g.x + x * g.w and g.y + g.h - y * g.h: the product is contracted with the sum, see fmla)
        let sx = fmla(x, g.w as f32, g.x as f32);
        let sy = fmla(-y, g.h as f32, (g.y + g.h) as f32);
        if i != 0 {
            canvas_line_aa(c, px, py, sx, sy, ui_px(6.0) as f32, 0);
        }
        px = sx;
        py = sy;
    }
    if s.live_raw >= 0.0 {
        let y = brush_pressure(p, s.live_raw);
        canvas_disc_aa(c, fmla(s.live_raw, g.w as f32, g.x as f32), fmla(-y, g.h as f32, (g.y + g.h) as f32), ui_px(18.0) as f32, 0, 1.0);
        canvas_disc_aa(c, fmla(s.live_raw, g.w as f32, g.x as f32), fmla(-y, g.h as f32, (g.y + g.h) as f32), ui_px(8.0) as f32, 255, 1.0);
    }
    let ss = ui_small_size();
    // TRANSLATORS: the axes of Pen feel's pressure graph: under it, how hard the pen presses; over
    // it, how much ink that puts down. Up to 570 px at 34 px (the test pad starts there).
    font_draw(c, FontFace::Regular, ss, g.x, g.y + g.h + ui_px(44.0), tr("pen pressure"), 60);
    // TRANSLATORS: over Pen feel's pressure graph (see pen pressure): how much ink.
    font_draw(c, FontFace::Regular, ss, g.x, g.y - ui_px(14.0), tr("ink"), 60);
}

fn draw_readout(a: &mut App) {
    let dpi = a.dpi;
    let App { screen: c, settings, ps, .. } = &mut *a;
    let s = ps.as_deref().expect("Pen feel's state");
    canvas_fill(c, s.readout, 255);
    let p = &settings.tools[s.tab.0 as usize];
    let mut line = String::new();
    if s.live_raw < 0.0 {
        // TRANSLATORS: Pen feel's readout line, until the pen draws on the test pad (1760 px at
        // 34 px; the readings below take that room too).
        csnprintf!(&mut line, 200, "%s", tr("Draw on the pad to see live pressure and tilt."));
    } else {
        let smp = PenSample { x: 0.0, y: 0.0, pressure: s.live_raw, tilt_x: s.live_tx, tilt_y: s.live_ty, t_ms: 0 };
        let (mut r, mut op) = (0.0f32, 0.0f32);
        brush_dab(s.tab, p, &smp, dpi, &mut r, &mut op);
        let tilt_deg = (((s.live_tx * PI / 180.0).tan().powf(2.0) + (s.live_ty * PI / 180.0).tan().powf(2.0)).sqrt()).atan() * 180.0 / PI;
        let caps = input_caps();
        let mut tilt = String::new();
        if !caps.has_tilt {
            // TRANSLATORS: the tilt in Pen feel's readout (below), from a pen that does not report it.
            csnprintf!(&mut tilt, 96, "%s", tr("tilt: not reported"));
        } else {
            // TRANSLATORS: the tilt in Pen feel's readout (below): the pen's lean, and what it counts
            // for (0 to 1).
            csnprintf!(&mut tilt, 96, tr("tilt %d deg -> %.2f"), tilt_deg.round_ties_even() as i32, brush_tilt(p, s.live_tx, s.live_ty));
        }
        if s.tab == TOOL_CALLIGRAPHY {
            // TRANSLATORS: Pen feel's readout while the calligraphy pen draws on the test pad, two
            // spaces apart: the raw pressure and what the curve makes of it, the tilt (above), the
            // nib's width and angle (1760 px at 34 px).
            csnprintf!(&mut line, 200, tr("pressure %.2f -> %.2f  %s  nib %.2f mm at %d deg"), s.live_raw, brush_pressure(p, s.live_raw), &tilt, r * 2.0 * 25.4 / dpi, brush_nib_angle(p, s.live_tx, s.live_ty).round_ties_even() as i32);
        } else {
            // TRANSLATORS: Pen feel's readout while a tool draws on the test pad, two spaces apart:
            // the raw pressure and what the curve makes of it, the tilt (above), the line's width
            // and its ink (0 to 1) (1760 px at 34 px).
            csnprintf!(&mut line, 200, tr("pressure %.2f -> %.2f  %s  width %.2f mm  ink %.2f"), s.live_raw, brush_pressure(p, s.live_raw), &tilt, r * 2.0 * 25.4 / dpi, op);
        }
    }
    if s.fit == PenFit::Columns {
        // (beside the curve, in the left column: as many lines as the readings take, centred on it)
        let lh = (font_ascent(FontFace::Regular, ui_small_size()) + font_descent(FontFace::Regular, ui_small_size())).max(1);
        ui_text(c, FontFace::Regular, ui_small_size(), ui_small_size(), s.readout, &line, s.readout.h / lh, false, 0);
    } else {
        font_draw_left(c, FontFace::Regular, ui_small_size(), s.readout, &line, 0);
    }
}

/// A slider's name on a tab: its own, or the calligraphy pen's for the tilt sliders.
fn slider_label(p: &ParamInfo, tab: ToolKind) -> &'static str {
    // The calligraphy nib turns with the pen's lean once the pen tilts this far.
    // TRANSLATORS: the calligraphy pen's names for "Tilt starts at" and "Tilt full at" (570 px at
    // 44 px in Gothic, 600 in Classic, beside an angle).
    if tab == TOOL_CALLIGRAPHY && p.key == "tilt_min_deg" { return tr("Nib follows lean from"); }
    if tab == TOOL_CALLIGRAPHY && p.key == "tilt_max_deg" { return tr("Nib fully follows at"); }
    tr(p.label)
}

/// Where room is short, the sliders' label and value part: what the widest name and value of any
/// tab take (both the calligraphy pen's names and the plain ones, each slider's widest value), so a
/// name is never cut and the tracks start at one place on every tab; never less than the slider's
/// own 42% of the row, and leaving the track at least 300 px.
fn short_text_w(row_w: i32) -> i32 {
    let ts = ui_text_size();
    let mut need = 0;
    let mut vt = String::new();
    for p in tool_param_table() {
        let mut vw = 0;
        for v in [p.min, p.max] {
            vt.clear();
            value_text(p, v, &mut vt, 32);
            vw = vw.max(font_measure(FontFace::Bold, ts, &vt));
        }
        let lw = font_measure(FontFace::Regular, ts, slider_label(p, TOOL_PENCIL)).max(font_measure(FontFace::Regular, ts, slider_label(p, TOOL_CALLIGRAPHY)));
        // (ui_slider_draw keeps 16 px between the name and the value)
        need = need.max(lw + ui_px(16.0) + vw);
    }
    let own = row_w * 42 / 100;
    clampi(need + ui_px(8.0), own, (row_w - 2 * ui_px(26.0) - ui_px(300.0)).max(own))
}

fn draw_slider_row(a: &mut App, i: usize) {
    let App { screen, settings, ps, .. } = &mut *a;
    let s = ps.as_deref().expect("Pen feel's state");
    let p = &tool_param_table()[s.slider_param[i] as usize];
    let sl_label = slider_label(p, s.tab);
    let mut sl = Slider { min: p.min, max: p.max, step: p.step, label: sl_label, unit: p.unit, text_w: s.text_w, ..Default::default() };
    sl.value = settings.tools[s.tab.0 as usize].get(p.field);
    ui_slider_layout(&mut sl, s.slider_rows[i]);
    let mut vt = String::new();
    value_text(p, sl.value, &mut vt, 32);
    ui_slider_draw(screen, &sl, Some(&vt));
}

fn clear_rect(pad: Rect) -> Rect {
    Rect { x: pad.x + pad.w - ui_px(220.0), y: pad.y + ui_px(14.0), w: ui_px(206.0), h: ui_px(100.0) }
}

// White ink on the pad: while the drawing tools draw white (settings.white), the pen draws white
// on a drawing tool's tab, with its settings and texture, as in the editor.
fn pad_white(a: &mut App) -> bool {
    let tab = st(a).tab;
    a.settings.white && tab != TOOL_ERASER
}

fn pad_targets_free(a: &mut App) {
    let s = st(a);
    s.sample = None;
    s.sample_box = RECT_EMPTY;
}

// The pad's bare paper as the brush reads it: the C hands the brush the canvas's pixels, the
// brushes here keep a shared copy (PORTING.md, Ownership). None without a copy.
fn paper_px(paper: &Canvas) -> Option<Rc<Vec<u8>>> {
    if paper.px.is_empty() {
        None
    } else {
        Some(Rc::new(paper.px.clone()))
    }
}

fn pad_targets_draw(a: &mut App) {
    let dpi = a.dpi;
    let App { screen, ps, .. } = &mut *a;
    let s = ps.as_deref().expect("Pen feel's state");
    let Some(sample) = s.sample.as_deref() else {
        return;
    };
    let saved = screen.clip;
    canvas_set_clip(screen, s.pad);
    let paper = paper_px(&s.paper);
    for stroke in sample.strokes.iter() {
        let mut b = BrushState::default();
        stroke_brush_begin(&mut b, stroke, dpi, paper.clone(), s.pad.x, s.pad.y, s.paper.stride);
        for pt in stroke.pts.iter() {
            brush_add(&mut b, screen, pt);
        }
    }
    screen.clip = saved;
}

fn pad_targets_seed(a: &mut App) {
    let dpi = a.dpi;
    let mut p: Option<Box<Page>> = None;
    if page_deserialize(GRIMOIRE_ERASER_SAMPLE, &mut p) != 0 || p.as_ref().is_none_or(|p| p.readonly) {
        return;
    }
    let mut p = p.unwrap();
    // The source was written at 300 dpi. Fit its ink, without its page's empty margins or paper.
    let mut ink = RECT_EMPTY;
    for s in p.strokes.iter() {
        let r = brush_max_radius(stroke_render_tool(s), stroke_tip(s), &s.params, 300.0) + 2.0;
        for pt in s.pts.iter() {
            ink = rect_union(ink, rect_from_points(pt.x, pt.y, pt.x, pt.y, r));
        }
    }
    if rect_is_empty(ink) {
        return;
    }
    let pad = st(a).pad;
    let mut area = Rect { x: pad.x + ui_px(30.0), y: pad.y + ui_px(130.0), w: pad.w - ui_px(60.0), h: pad.h - ui_px(260.0) };
    if st(a).fit != PenFit::Roomy {
        // (a shorter pad: the ink takes the room under the Reset pad card down to the pad's foot, as
        // the white ink's swatch does)
        area.h = pad.h - ui_px(160.0);
    }
    let scale = (area.w as f32 / ink.w as f32).min(area.h as f32 / ink.h as f32);
    // (area.w - ink.w * scale: the product is contracted with the subtraction, see fmla)
    let x = area.x as f32 + fmla(-(ink.w as f32), scale, area.w as f32) / 2.0;
    let y = area.y as f32 + fmla(-(ink.h as f32), scale, area.h as f32) / 2.0;
    st(a).sample_box = Rect {
        x: x.round_ties_even() as i32,
        y: y.round_ties_even() as i32,
        w: (ink.w as f32 * scale).round_ties_even() as i32,
        h: (ink.h as f32 * scale).round_ties_even() as i32,
    };
    for s in p.strokes.iter_mut() {
        let n = s.pts.len();
        s.params.size_min_mm *= scale * 300.0 / dpi;
        s.params.size_max_mm *= scale * 300.0 / dpi;
        let old = std::mem::replace(&mut s.pts, Vec::with_capacity(n)); // (the C starts over in the same array)
        s.bbox = RECT_EMPTY;
        for mut q in old {
            q.x = fmla(q.x - ink.x as f32, scale, x);
            q.y = fmla(q.y - ink.y as f32, scale, y);
            stroke_append(s, &q, dpi);
        }
    }
    st(a).sample = Some(p);
    pad_targets_draw(a);
}

// With the precise eraser or white ink, the pad as just drawn bare is its paper: they restore it,
// lines and Clear button, as they restore a page's paper in the editor.
fn pad_paper_take(a: &mut App) {
    let white = pad_white(a);
    let eraser_mode = a.settings.eraser_mode;
    let App { screen, ps, .. } = &mut *a;
    let s = ps.as_deref_mut().expect("Pen feel's state");
    if eraser_mode != 1 && !white && s.tab != TOOL_ERASER {
        canvas_free(&mut s.paper);
        return;
    }
    if !s.paper.px.is_empty() && (s.paper.w != s.pad.w || s.paper.h != s.pad.h) {
        canvas_free(&mut s.paper);
    }
    if s.paper.px.is_empty() && canvas_init(&mut s.paper, s.pad.w, s.pad.h) != 0 {
        return;
    }
    canvas_blit(&mut s.paper, screen, s.pad, 0, 0);
}

fn draw_pad_bare(a: &mut App) {
    let dpi = a.dpi;
    let App { screen: c, ps, .. } = &mut *a;
    let s = ps.as_deref().expect("Pen feel's state");
    canvas_fill(c, s.pad, 255);
    // A few ruled lines so stroke widths read like they will on paper.
    let pitch = mm_to_px(7.14, dpi);
    let mut y = s.pad.y as f32 + pitch;
    while y < (s.pad.y + s.pad.h - 4) as f32 {
        canvas_hline(c, s.pad.x, s.pad.x + s.pad.w, y as i32, ui_px(2.0), 185);
        y += pitch;
    }
    ui_frame(c, rect_inflate(s.pad, ui_px(4.0)), ui_px(14.0), 0, false, ui_px(4.0));
    // The pad's action is a card of its own, as Reset tool is: filled white over the ruled paper.
    let clear = clear_rect(s.pad);
    ui_frame(c, clear, ui_px(16.0), 255, true, 0);
    crate::library::settings_card(c, clear, ButtonStyle::Plain);
    // TRANSLATORS: the button that wipes Pen feel's test pad (174 px at 44 px, or 34 px).
    // TRANSLATORS: on the eraser tab, restore the handwritten practice ink (174 px at 34 px).
    // (at 44 px, or down to 34 px where the word is longer than the card, as the button it replaced did)
    ui_text(
        c,
        FontFace::Caps,
        ui_text_size(),
        ui_small_size(),
        clear,
        if s.tab == TOOL_ERASER { tr("Reset pad") } else { tr("Clear") },
        1,
        true,
        0,
    );
}

// Capture the bare paper before seeding the eraser targets or white-ink swatch as ink.
// For white ink, a black swatch lies
// under the Clear button's row (white on the bare pad shows nothing: on the swatch it shows the
// tool's look, its grain and pressure, and the pad's lines it brings back).
fn draw_pad_frame(a: &mut App) {
    pad_targets_free(a);
    draw_pad_bare(a);
    pad_paper_take(a);
    st(a).swatch = RECT_EMPTY;
    let white = pad_white(a);
    let App { screen, ps, .. } = &mut *a;
    let s = ps.as_deref_mut().expect("Pen feel's state");
    if s.tab == TOOL_ERASER {
        pad_targets_seed(a);
    } else if white && !s.paper.px.is_empty() {
        s.swatch = Rect { x: s.pad.x + ui_px(30.0), y: s.pad.y + ui_px(130.0), w: s.pad.w - ui_px(60.0), h: s.pad.h - ui_px(160.0) };
        canvas_fill(screen, s.swatch, 0);
    }
}

/// The header's title room (gui_header's, with Back and the X alone at the right): a title too long
/// for it at the title size is drawn here, in it, at a smaller step (#362).
fn header_title_rect(aw: i32) -> Rect {
    let m = gui_margin();
    let bh = gui_top_button_h();
    let tx = m + bh + ui_px(22.0);
    let rx = aw - m - bh - ui_px(12.0);
    Rect::new(tx, gui_status_h(), (rx - tx - ui_px(20.0)).max(0), gui_head_h())
}

/// Where Pen feel's parts go (PenFit), from the screen's size and the page's frame.
struct PenLayout {
    fit: PenFit,
    graph: Rect,
    pad: Rect,
    readout: Rect,
    /// the sliders' column: its first row's top and the room down to the rows' foot
    list: Rect,
    /// the rule over the sliders (across the page), or between the columns (Columns)
    rule: Rect,
    /// short room only: each row's height and how many a page holds
    row_h: i32,
    per: i32,
}

fn pen_layout(aw: i32, ah: i32, m: i32, ty: i32, tabh: i32, pad_label: &str) -> PenLayout {
    // (the tools' strip runs the page's full width; the curve and pad leave a little room above
    // them for their labels)
    let top = ty + tabh + ui_px(60.0);
    let gs = ui_px(500.0);
    let foot = ah - ui_px(190.0); // (the foot: Reset tool, as Settings' pages leave it)
    let graph = Rect { x: m + ui_px(10.0), y: top, w: gs, h: gs };
    let pad = Rect { x: graph.x + gs + ui_px(70.0), y: top, w: aw - m - (graph.x + gs + ui_px(70.0)), h: gs };
    let readout = Rect { x: m, y: top + gs + ui_px(70.0), w: aw - 2 * m, h: ui_px(70.0) };
    let rule_y = readout.y + readout.h + ui_px(30.0);
    let list = Rect { x: m, y: rule_y + ui_px(16.0), w: aw - 2 * m, h: foot - (rule_y + ui_px(16.0)) };
    let roomy = PenLayout { fit: PenFit::Roomy, graph, pad, readout, list, rule: Rect::new(m, rule_y, aw - 2 * m, ui_px(3.0)), row_h: 0, per: 0 };
    // A drawing tool's tab has every slider: the layout is the one its rows fit.
    let n = tool_param_table().len() as i32;
    if list.h / n >= ui_px(72.0) {
        return roomy;
    }
    let rmin = gui_row_min_h();
    if aw <= ah {
        // Stacked: Roomy's order. The curve and the pad give up height (down to 300 px) for the
        // fewest pages of rows at the smallest control's height; room left over goes to the rows.
        let under = ui_px(70.0) + ui_px(70.0) + ui_px(30.0) + ui_px(16.0);
        let room = foot - top - under;
        let gmin = ui_px(300.0);
        let mut pages = 1;
        let mut per = n;
        while per > 1 && per * rmin + gmin > room {
            pages += 1;
            per = (n + pages - 1) / pages;
        }
        let g = clampi(room - per * rmin, gmin, gs);
        let row_h = ((room - g) / per).min(ui_px(118.0));
        let graph = Rect { x: m + ui_px(10.0), y: top, w: g, h: g };
        let px = graph.x + g + ui_px(70.0);
        let pad = Rect { x: px, y: top, w: aw - m - px, h: g };
        let readout = Rect { x: m, y: top + g + ui_px(70.0), w: aw - 2 * m, h: ui_px(70.0) };
        let rule_y = readout.y + readout.h + ui_px(30.0);
        let ly = rule_y + ui_px(16.0);
        let list = Rect { x: m, y: ly, w: aw - 2 * m, h: foot - ly };
        return PenLayout { fit: PenFit::Stacked, graph, pad, readout, list, rule: Rect::new(m, rule_y, aw - 2 * m, ui_px(3.0)), row_h, per };
    }
    // Columns: the sliders in the right 58% from under the strip to the foot, paged when they do not
    // all fit at the smallest control's height; the curve with the readout beside it and the pad
    // under them in the left 42% (the parts of a slider's row), a rule between.
    let gap = ui_px(40.0);
    let lw = (aw - 2 * m) * 42 / 100 - gap / 2;
    let rx = m + lw + gap;
    let ly = ty + tabh + ui_px(30.0);
    let list = Rect { x: rx, y: ly, w: aw - m - rx, h: foot - ly };
    let pages = (n + (list.h / rmin).max(1) - 1) / (list.h / rmin).max(1);
    let per = (n + pages - 1) / pages;
    let row_h = (list.h / per).min(ui_px(118.0));
    // (the curve's labels and the pad's take 110 px between them, a line more where the pad's label
    // takes two lines in the column)
    let mut labels = ui_px(110.0);
    if font_measure(FontFace::Regular, ui_small_size(), pad_label) > m + lw - (m + ui_px(10.0)) {
        labels += font_ascent(FontFace::Regular, ui_small_size()) + font_descent(FontFace::Regular, ui_small_size());
    }
    let g = clampi((foot - top - labels) / 2, 0, gs);
    let graph = Rect { x: m + ui_px(10.0), y: top, w: g, h: g };
    let ox = graph.x + g + gap;
    let readout = Rect { x: ox, y: top, w: m + lw - ox, h: g };
    let pad = Rect { x: graph.x, y: top + g + labels, w: m + lw - graph.x, h: (foot - (top + g + labels)).min(gs) };
    let rule = Rect::new(m + lw + gap / 2 - ui_px(1.0), ly, ui_px(3.0), foot - ly);
    PenLayout { fit: PenFit::Columns, graph, pad, readout, list, rule, row_h, per }
}

fn draw_all(a: &mut App) {
    let (aw, ah) = (a.w, a.h);
    hits_clear(&mut st(a).hits);
    let mut title = String::new();
    // TRANSLATORS: the title of the screen where each tool's pressure and tilt are tuned, with the
    // tool's name.
    csnprintf!(&mut title, 128, tr("Pen feel: %s"), tool_label(st(a).tab));
    // Gothic's header cuts a title too long for it with "...": this one, a tool's long name on a
    // narrow screen (or in a longer language), is drawn whole at the largest smaller step that holds
    // it, as Classic's header draws one (gui_page_title).
    let title_r = header_title_rect(aw);
    let mut title_px = 0.0;
    if gui_gothic() && font_measure(FontFace::Title, gui_page_title_px(), &title) > title_r.w {
        let px = font_fit_px(FontFace::Title, gui_page_title_px(), ui_small_size(), &title, title_r.w);
        title_px = if px > 0.0 { px } else { ui_small_size() };
    }
    let page = crate::library::settings_page(&mut a.screen, aw, ah, if title_px > 0.0 { "" } else { &title }, true, true);
    if title_px > 0.0 {
        font_draw_left_name(&mut a.screen, FontFace::Title, title_px, title_r, &title, 0);
    }
    let m = page.content.x;
    let ty = page.content.y;
    let tabh = ui_px(150.0);
    // TRANSLATORS: over Pen feel's test pad, which the pen draws on with the tool (1180 px at 34 px).
    let mut pad_label = tr("test pad");
    // TRANSLATORS: the same while the pens draw white ink, which shows only over ink: the pad then
    // has a black part to try it on (1180 px at 34 px).
    if pad_white(a) { pad_label = tr("test pad (white ink: try it on the black)"); }
    let lay = pen_layout(aw, ah, m, ty, tabh, pad_label);
    {
        let App { screen: c, ps, .. } = &mut *a;
        let s = ps.as_deref_mut().expect("Pen feel's state");
        s.title_px = title_px;
        s.fit = lay.fit;
        s.text_w = if lay.fit == PenFit::Roomy { 0 } else { short_text_w(lay.list.w - 2 * ui_px(10.0)) };
        s.prev = RECT_EMPTY;
        s.next = RECT_EMPTY;
        s.eraser_row = RECT_EMPTY;
        s.eraser_note = RECT_EMPTY;
        hits_add(&mut s.hits, page.back, H_BACK, 0);
        hits_add(&mut s.hits, page.close, H_CLOSE, 0);
        let pad = crate::library::settings_pad();
        let label = tr("Reset tool");
        // The footer's action is a card that fits its label, at the page's left (no room left over
        // at its right).
        let reset = Rect {
            x: page.footer.x,
            y: page.footer.y,
            w: font_measure(FontFace::Caps, ui_text_size(), label) + 2 * pad,
            h: page.footer.h,
        };
        crate::library::settings_card(c, reset, ButtonStyle::Plain);
        // TRANSLATORS: puts the tool's pen feel back as it came (328 px at 44 px, or 34 px).
        font_draw_left(
            c,
            FontFace::Caps,
            ui_text_size(),
            Rect::new(reset.x + pad, reset.y + ui_px(10.0), reset.w - 2 * pad, reset.h - ui_px(20.0)),
            label,
            0,
        );
        hits_add(&mut s.hits, reset, H_RESET, 0);
        // The tools are one card divided into segments, not a row of separate cards: the tool in
        // use is the strip's dark segment, and one rule separates each two.
        let strip = Rect { x: m, y: ty, w: aw - 2 * m, h: tabh };
        // (the Highlighter's tab is its tips', the Shader's among them: 2.4, #400; the title names the one shown)
        let sel = TOOL_ORDER.iter().position(|&t| t == picker_tool(s.tab)).map(|i| i as i32).unwrap_or(-1);
        let segs = crate::library::settings_strip(c, strip, TOOL_ORDER.len() as i32, sel);
        for (i, &t) in TOOL_ORDER.iter().enumerate() {
            let r = segs[i];
            // With this many tools the tabs are icons only; the title names the selected one.
            let on = picker_tool(s.tab) == t;
            ui_icon(c, ui_tool_icon(t.0), rect_inflate(r, -ui_px(14.0)), if on { 255 } else { 0 });
            hits_add(&mut s.hits, r, H_TAB, t.0);
        }
        // Graph + pad.
        s.graph = lay.graph;
        s.pad = lay.pad;
        s.readout = lay.readout;
    }
    draw_graph(a);
    draw_pad_frame(a);
    {
        let s = st(a);
        hits_add(&mut s.hits, s.pad, H_PAD, 0);
        hits_add(&mut s.hits, clear_rect(s.pad), H_CLEAR, 0);
    }
    let pad = st(a).pad;
    if lay.fit == PenFit::Columns {
        // (the left column's width: a longer label drops to two lines at most, over the pad)
        let lh = font_ascent(FontFace::Regular, ui_small_size()) + font_descent(FontFace::Regular, ui_small_size());
        let r = Rect { x: pad.x, y: pad.y - ui_px(14.0) - font_ascent(FontFace::Regular, ui_small_size()) - lh, w: pad.w, h: 2 * lh };
        let one = font_measure(FontFace::Regular, ui_small_size(), pad_label) <= pad.w;
        if one {
            font_draw(&mut a.screen, FontFace::Regular, ui_small_size(), pad.x, pad.y - ui_px(14.0), pad_label, 60);
        } else {
            ui_text(&mut a.screen, FontFace::Regular, ui_small_size(), ui_small_size(), r, pad_label, 2, false, 60);
        }
    } else {
        font_draw(&mut a.screen, FontFace::Regular, ui_small_size(), pad.x, pad.y - ui_px(14.0), pad_label, 60);
    }
    draw_readout(a);
    // Sliders.
    let pi = tool_param_table();
    let tab = st(a).tab;
    let mut y;
    if lay.fit == PenFit::Roomy {
        y = st(a).readout.y + st(a).readout.h + ui_px(30.0);
        canvas_hline(&mut a.screen, m, aw - m, y, ui_px(3.0), 0);
        y += ui_px(16.0);
        let avail = ah - y - ui_px(190.0); // (the foot: Reset tool, as Settings' pages leave it)
        let mut count = 0;
        for p in pi.iter() {
            count += visible_param(p, tab) as i32;
        }
        let mut rh = if count != 0 { avail / count } else { avail };
        if rh > ui_px(118.0) {
            rh = ui_px(118.0);
        }
        {
            let s = st(a);
            s.row_h = rh;
            s.page = 0;
            s.pages = 1;
        }
        st(a).nsliders = 0;
        let mut i = 0;
        while i < pi.len() && st(a).nsliders < 16 {
            if !visible_param(&pi[i], tab) {
                i += 1;
                continue;
            }
            let ns = st(a).nsliders;
            let outer = Rect { x: m, y, w: aw - 2 * m, h: rh };
            {
                let s = st(a);
                s.slider_rows[ns as usize] = rect_inflate(outer, -ui_px(10.0));
                s.slider_param[ns as usize] = i as i32;
            }
            draw_slider_row(a, ns as usize);
            {
                let s = st(a);
                hits_add(&mut s.hits, s.slider_rows[ns as usize], H_SLIDER, ns);
                s.nsliders += 1;
            }
            y += rh;
            i += 1;
        }
    } else {
        // Short room: a page of the tab's sliders, each at the layout's height, and the arrows at the
        // footer's right, under the sliders (ui_row_pager's, as a paged Settings list has them).
        canvas_fill(&mut a.screen, lay.rule, 0);
        let vis: Vec<usize> = (0..pi.len()).filter(|&i| visible_param(&pi[i], tab)).take(16).collect();
        let per = lay.per.max(1) as usize;
        let pages = vis.len().div_ceil(per).max(1) as i32;
        let pg = clampi(st(a).page, 0, pages - 1);
        {
            let s = st(a);
            s.row_h = lay.row_h;
            s.page = pg;
            s.pages = pages;
            s.nsliders = 0;
        }
        y = lay.list.y;
        for &i in vis.iter().skip(pg as usize * per).take(per) {
            let ns = st(a).nsliders;
            let outer = Rect { x: lay.list.x, y, w: lay.list.w, h: lay.row_h };
            {
                let s = st(a);
                s.slider_rows[ns as usize] = rect_inflate(outer, -ui_px(10.0));
                s.slider_param[ns as usize] = i as i32;
            }
            draw_slider_row(a, ns as usize);
            {
                let s = st(a);
                hits_add(&mut s.hits, s.slider_rows[ns as usize], H_SLIDER, ns);
                s.nsliders += 1;
            }
            y += lay.row_h;
        }
        if pages > 1 {
            let (bw, bh) = ui_row_pager_button();
            let f = page.footer;
            let by = f.y + (f.h - bh) / 2;
            let next = Rect::new(f.x + f.w - bw, by, bw, bh);
            let prev = Rect::new(next.x - bw - bw, by, bw, bh);
            let rp = RowPage { rows: Vec::new(), first: pg as usize * per, page: pg, pages, prev, next };
            ui_row_pager(&mut a.screen, &rp);
            let s = st(a);
            s.prev = prev;
            s.next = next;
            // (an arrow with no page that way is drawn disabled, with no hit)
            if pg > 0 {
                hits_add(&mut s.hits, prev, H_PREV, 0);
            }
            if pg + 1 < pages {
                hits_add(&mut s.hits, next, H_NEXT, 0);
            }
        }
    }
    if tab != TOOL_ERASER {
        return;
    }
    // What the eraser does (settings.ini eraser_mode; its button in the editor, the pen's eraser
    // end, the pen's button set to erase): three choices right of the row's name, where a slider row
    // has its name and its track (Area, the third, since 2.4).
    let eraser_mode = a.settings.eraser_mode;
    let App { screen: c, ps, .. } = &mut *a;
    let s = ps.as_deref_mut().expect("Pen feel's state");
    let short = lay.fit != PenFit::Roomy;
    let row = if short { Rect { x: lay.list.x, y: y + ui_px(24.0), w: lay.list.w, h: ui_px(120.0) } } else { Rect { x: m, y: y + ui_px(24.0), w: aw - 2 * m, h: ui_px(120.0) } };
    let name_w = row.w * 42 / 100;
    // TRANSLATORS: Pen feel's eraser tab: the name of the row that picks how the eraser works, left
    // of its three choices, as a slider's name is left of it (720 px at 44 px, or two lines at 34 px).
    let name = tr("Eraser:");
    ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), Rect { x: row.x, y: row.y, w: name_w - ui_px(16.0), h: row.h }, name, 2, false, 0);
    const MODES: [&str; 3] = [
        // TRANSLATORS: the first choice of Pen feel's Eraser row of three: the eraser takes every
        // stroke it touches away whole (as before 1.1). 308 px at 44 px on a Scribe upright, or two
        // lines at 34 px; 163 px in the narrowest window, two lines at 34 px.
        nc_("eraser", "Whole strokes"),
        // TRANSLATORS: the second choice of Pen feel's Eraser row: the eraser takes away only what
        // it touches, as white ink does, keeping the paper's lines (308 px at 44 px, 163 px narrowest).
        nc_("eraser", "Precise"),
        // TRANSLATORS: the third choice of Pen feel's Eraser row (2.4): the eraser draws a loop, and
        // what the loop goes around is erased when the pen lifts (308 px at 44 px, 163 px narrowest).
        nc_("eraser", "Area"),
    ];
    // The three choices are one card divided into segments, as the tools are: the one in use is its
    // dark segment, and a rule separates each from the next.
    let strip = Rect { x: row.x + name_w, y: row.y, w: row.w - name_w, h: row.h };
    let segs = crate::library::settings_strip(c, strip, MODES.len() as i32, eraser_mode);
    for i in 0..MODES.len() as i32 {
        let r = segs[i as usize];
        let on = eraser_mode == i;
        ui_text(
            c,
            FontFace::Caps,
            ui_text_size(),
            ui_small_size(),
            rect_inflate(r, -ui_px(16.0)),
            c_("eraser", MODES[i as usize]),
            2,
            true,
            if on { 255 } else { 0 },
        );
        hits_add(&mut s.hits, r, H_ERASER_MODE, i);
    }
    s.eraser_row = strip;
    y = row.y + row.h;
    let mut note = tr("The eraser removes whole strokes; harder pressure = bigger reach.");
    // TRANSLATORS: under Pen feel's Eraser row while the precise eraser is picked (1760 px at 44 px).
    if eraser_mode == 1 { note = tr("The eraser takes away only what it touches; harder pressure = bigger reach."); }
    // TRANSLATORS: under Pen feel's Eraser row while Area is picked (1760 px at 44 px): in a notebook the eraser
    // draws a loop, and what it goes around is erased when the pen lifts; this test pad tries it as Whole strokes.
    if eraser_mode == 2 { note = tr("The eraser erases what a loop drawn with it goes around; this pad takes whole strokes."); }
    if short {
        // (the sliders' column: a note longer than it drops to the smaller size, then to more lines)
        let lh = font_ascent(FontFace::Regular, ui_small_size()) + font_descent(FontFace::Regular, ui_small_size());
        let one = font_fit_px(FontFace::Regular, ui_text_size(), ui_small_size(), note, row.w) > 0.0;
        let r = Rect { x: row.x, y: y + ui_px(30.0), w: row.w, h: if one { ui_px(80.0) } else { 3 * lh } };
        ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), r, note, 3, false, 60);
        s.eraser_note = r;
    } else {
        font_draw_left(c, FontFace::Regular, ui_text_size(), Rect { x: m, y: y + ui_px(30.0), w: aw - 2 * m, h: ui_px(80.0) }, note, 60);
        s.eraser_note = Rect { x: m, y: y + ui_px(30.0), w: aw - 2 * m, h: ui_px(80.0) };
    }
}

/// switch to SCR_PENSET (returns to prev_scr)
pub fn pensettings_open(a: &mut App, tab: ToolKind) {
    let scr = a.scr;
    let s = st(a);
    s.tab = tab;
    s.ret = scr;
    s.page = 0; // (the sliders' first page; turning the Kindle keeps the page shown)
    app_switch(a, ScreenId::Penset);
}

pub fn pensettings_init(a: &mut App) {
    let mut s = Box::<PenSetState>::default();
    s.active = -1;
    s.live_raw = -1.0;
    a.ps = Some(s);
}
pub fn pensettings_free(a: &mut App) {
    if a.ps.is_some() {
        pad_targets_free(a);
        canvas_free(&mut st(a).paper);
    }
    a.ps = None;
}
pub fn pensettings_enter(a: &mut App) {
    {
        let s = st(a);
        s.active = -1;
        s.slider_dirty = false;
        s.drawing = false;
        s.erasing = false;
        s.whiting = false;
        s.wiping = false;
        s.has_pressed = false;
        s.live_raw = -1.0;
    }
    draw_all(a);
}
pub fn pensettings_leave(a: &mut App) {
    if st(a).drawing {
        display_live_ink(false); // left in the middle of a stroke on the pad
    }
    {
        let s = st(a);
        s.drawing = false;
        s.erasing = false;
        s.whiting = false;
        s.wiping = false;
        canvas_free(&mut s.paper);
    }
    pad_targets_free(a);
    st(a).swatch = RECT_EMPTY;
    settings_save(&a.settings);
}

fn repaint_sliders(a: &mut App, m: RefreshMode) {
    let n = st(a).nsliders;
    for i in 0..n {
        draw_slider_row(a, i as usize);
    }
    draw_graph(a);
    draw_readout(a);
    let s = st(a);
    let dirty = rect_union(rect_union(s.slider_rows[0], s.slider_rows[(s.nsliders - 1) as usize]), rect_inflate(s.graph, ui_px(70.0)));
    let r = rect_union(dirty, s.readout);
    app_invalidate(a, r, m);
    st(a).slider_dirty = false;
}

fn set_slider(a: &mut App, row: i32, ev: &InEvent, first: bool, m: RefreshMode) {
    {
        let App { settings, ps, .. } = &mut *a;
        let s = ps.as_deref_mut().expect("Pen feel's state");
        let p = &tool_param_table()[s.slider_param[row as usize] as usize];
        let mut sl = Slider { min: p.min, max: p.max, step: p.step, text_w: s.text_w, ..Default::default() };
        sl.value = settings.tools[s.tab.0 as usize].get(p.field);
        ui_slider_layout(&mut sl, s.slider_rows[row as usize]);
        let changed;
        if first {
            changed = ui_slider_set_from_x(&mut sl, ev.x);
            ui_slider_drag_begin(&sl, &mut s.slider_drag, ev.x, ev.t_ms);
        } else {
            changed = ui_slider_drag_to(&mut sl, &mut s.slider_drag, ev.x, ev.y, ev.t_ms);
        }
        s.slider_dirty |= changed;
        if !changed && !s.slider_dirty && m == RefreshMode::Fast {
            return;
        }
        let tp = &mut settings.tools[s.tab.0 as usize];
        *tp.get_mut(p.field) = sl.value;
        // Keep min <= max pairs sensible. (The C compares the slider's value pointer with the pair's
        // fields: p.field is that field's index in ToolParams.)
        if tp.size_min_mm > tp.size_max_mm {
            if p.field == 0 {
                tp.size_max_mm = tp.size_min_mm;
            } else {
                tp.size_min_mm = tp.size_max_mm;
            }
        }
        if tp.pressure_floor > tp.pressure_ceiling - 0.05 {
            if p.field == 4 {
                tp.pressure_ceiling = (1.0f32).min(tp.pressure_floor + 0.05);
            } else {
                tp.pressure_floor = (0.0f32).max(tp.pressure_ceiling - 0.05);
            }
        }
        if tp.tilt_min_deg > tp.tilt_max_deg - 1.0 {
            if p.field == 7 {
                tp.tilt_max_deg = (90.0f32).min(tp.tilt_min_deg + 1.0);
            } else {
                tp.tilt_min_deg = (0.0f32).max(tp.tilt_max_deg - 1.0);
            }
        }
        // Process every motion for fractional accuracy, but keep the existing display throttle.
        if !first && m == RefreshMode::Fast && ev.t_ms.wrapping_sub(s.last_paint) < 80 {
            return;
        }
        s.last_paint = ev.t_ms;
    }
    // Paired sliders may have moved too: repaint every row (cheap) + graph + readout.
    repaint_sliders(a, m);
}

fn pad_erase_targets(a: &mut App, smp: &PenSample, first: bool) {
    let dpi = a.dpi;
    let (x0, y0);
    {
        let s = st(a);
        x0 = if first { smp.x } else { s.wipe_x };
        y0 = if first { smp.y } else { s.wipe_y };
    }
    let (mut r, mut opacity) = (0.0f32, 0.0f32);
    brush_dab(TOOL_ERASER, &a.settings.tools[TOOL_ERASER.0 as usize], smp, dpi, &mut r, &mut opacity);
    let mut changed = false;
    let s = st(a);
    if let Some(sample) = s.sample.as_deref_mut() {
        let mut i = sample.strokes.len() as i32 - 1;
        while i >= 0 {
            if stroke_hit_segment(&sample.strokes[i as usize], x0, y0, smp.x, smp.y, r, dpi) {
                stroke_free(page_remove(sample, i));
                changed = true;
            }
            i -= 1;
        }
    }
    s.wipe_x = smp.x;
    s.wipe_y = smp.y;
    if changed {
        draw_pad_bare(a);
        pad_targets_draw(a);
        let pad = st(a).pad;
        app_invalidate(a, pad, RefreshMode::Fast);
    }
}

fn pad_sample(a: &mut App, ev: &InEvent, first: bool) {
    {
        let s = st(a);
        s.live_raw = ev.pressure;
        s.live_tx = ev.tilt_x;
        s.live_ty = ev.tilt_y;
    }
    let mut smp = PenSample { x: ev.x, y: ev.y, pressure: ev.pressure, tilt_x: ev.tilt_x, tilt_y: ev.tilt_y, t_ms: ev.t_ms };
    if st(a).wiping {
        if st(a).tab == TOOL_ERASER {
            pad_erase_targets(a, &smp, first);
        }
    } else {
        let dpi = a.dpi;
        let d;
        let pad;
        {
            let App { screen, settings, ps, .. } = &mut *a;
            let s = ps.as_deref_mut().expect("Pen feel's state");
            if first && (s.erasing || s.whiting) {
                // The precise eraser's round tip with its own settings (the pad is at 100%), or white ink
                // with the tool's texture and settings, restoring the pad's paper as the editor's erase
                // strokes restore a page's (their brush hashes the seed's low 24 bits).
                let t = if s.erasing { TOOL_ERASER } else { s.tab };
                brush_begin(&mut s.bs, t, &settings.tools[t.0 as usize], ev.t_ms & 0xFFFFFF, dpi);
                brush_set_erase(&mut s.bs, paper_px(&s.paper), s.pad.x, s.pad.y, s.paper.stride);
                smoother_reset(&mut s.sm);
            } else if first {
                let p = &settings.tools[s.tab.0 as usize];
                brush_begin(&mut s.bs, s.tab, p, ev.t_ms, dpi);
                smoother_reset(&mut s.sm);
            }
            smoother_apply(&mut s.sm, s.bs.params.smoothing, &mut smp);
            let saved = screen.clip;
            canvas_set_clip(screen, s.pad);
            d = brush_add(&mut s.bs, screen, &smp);
            screen.clip = saved;
            pad = s.pad;
        }
        app_invalidate(a, rect_intersect(d, pad), RefreshMode::Fast);
    }
    if ev.t_ms.wrapping_sub(st(a).last_readout) > 150 {
        st(a).last_readout = ev.t_ms;
        draw_readout(a);
        draw_graph(a);
        let s = st(a);
        let r = rect_union(s.readout, rect_inflate(s.graph, ui_px(70.0)));
        app_invalidate(a, r, RefreshMode::Fast);
    }
}

/// Pen feel's own button and Close menu: Back
/// A controller's Pen feel button (the editor's opened it) or Close menu: Back, while nothing is held.
// A keyboard's 1 to 9, 0 and E (2.0.0-beta.2): that pen's tab, the picker's order as on a page (the Highlighter's
// shows its tip in use; tool:shader, bound by name, the Shader's, 2.4, #400); Esc (back) as Back. Ctrl+S writes the
// settings now.
pub fn pensettings_shortcut(a: &mut App, action: i32) -> bool {
    let tool = (SHORTCUT_TOOL_BASE..SHORTCUT_TOOL_BASE + TOOL_COUNT as i32).contains(&action);
    if !tool && !matches!(action, SHORTCUT_PEN_FEEL | SHORTCUT_CLOSE_MENU | SHORTCUT_BACK | SHORTCUT_SAVE) {
        return false;
    }
    let s = st(a);
    if s.has_pressed || s.drawing || s.erasing || s.whiting || s.wiping || s.active >= 0 {
        return false;
    }
    if action == SHORTCUT_SAVE {
        settings_save(&a.settings);
        app_toast_dismiss(a); // (no "Saved": the owner, 2026-11-04; a toast left up from before goes)
        return true;
    }
    if tool {
        let t = ToolKind(action - SHORTCUT_TOOL_BASE);
        let t = if t == TOOL_SHADER { t } else { settings_tool_pen(&a.settings, t) };
        if st(a).tab != t {
            show_tab(a, t);
        }
        return true;
    }
    let to = if s.ret == ScreenId::Penset { ScreenId::Library } else { s.ret };
    app_switch(a, to);
    true
}

// A tab picked (its button, or its key): the screen drawn for that tool.
fn show_tab(a: &mut App, t: ToolKind) {
    {
        let s = st(a);
        s.tab = t;
        s.live_raw = -1.0;
    }
    draw_all(a);
    app_invalidate_all(a, RefreshMode::Ui);
}

pub fn pensettings_event(a: &mut App, ev: &InEvent) {
    let pen = ev.type_ == InType::PenDown || ev.type_ == InType::PenMove || ev.type_ == InType::PenUp;
    let ph = app_pointer_phase(ev);
    if ph < 0 {
        return;
    }
    if ph == 0 {
        {
            let s = st(a);
            if s.has_pressed || s.drawing || s.active >= 0 {
                return;
            }
            press_begin(&mut s.press, ev.x, ev.y, ev.t_ms);
        }
        let Some(&h) = hits_find(&st(a).hits, ev.x, ev.y) else {
            return;
        };
        st(a).pen_owner = pen;
        if h.id == H_PAD {
            if !pen {
                return; // fingers do not draw
            }
            // The eraser (its tab, or the pen's eraser end): the precise one erases what it
            // touches; the stroke eraser hits the practice strokes on its tab.
            let white = pad_white(a);
            let eraser_mode = a.settings.eraser_mode;
            let wiping_off_tab;
            {
                let s = st(a);
                let eraser = ev.eraser || s.tab == TOOL_ERASER;
                s.erasing = eraser && eraser_mode == 1 && !s.paper.px.is_empty();
                s.whiting = !eraser && white && !s.paper.px.is_empty();
                s.wiping = eraser && !s.erasing;
                wiping_off_tab = s.wiping && s.tab != TOOL_ERASER;
            }
            if wiping_off_tab {
                draw_pad_frame(a);
                let r = rect_inflate(st(a).pad, ui_px(6.0));
                app_invalidate(a, r, RefreshMode::Ui);
            }
            st(a).drawing = true;
            display_live_ink(true); // the pad's ink is live, as in the editor
            pad_sample(a, ev, true);
            return;
        }
        if h.id == H_SLIDER {
            {
                let s = st(a);
                s.active = h.arg;
                s.last_paint = ev.t_ms;
            }
            set_slider(a, h.arg, ev, true, RefreshMode::Fast);
            return;
        }
        {
            let s = st(a);
            s.pressed = h;
            s.has_pressed = true;
        }
        app_press_feedback(a, h.r);
        return;
    }
    if pen != st(a).pen_owner {
        return;
    }
    if st(a).drawing {
        if ph == 1 {
            pad_sample(a, ev, false);
        } else {
            {
                let s = st(a);
                s.drawing = false;
                s.erasing = false;
                s.whiting = false;
                s.wiping = false;
            }
            display_live_ink(false);
            draw_readout(a);
            draw_graph(a);
            let s = st(a);
            let r = rect_union(rect_union(s.readout, rect_inflate(s.graph, ui_px(70.0))), s.pad);
            app_invalidate(a, r, RefreshMode::Ui);
        }
        return;
    }
    if st(a).active >= 0 {
        let active = st(a).active;
        if ph == 1 {
            set_slider(a, active, ev, false, RefreshMode::Fast);
        } else if ph == 2 {
            if touch_cancelled(ev) {
                // (the pen came near, or a second finger: the slider keeps the value it has, never
                // one read from the cancel's off-screen place)
                repaint_sliders(a, RefreshMode::Ui);
            } else {
                set_slider(a, active, ev, false, RefreshMode::Ui);
            }
            st(a).active = -1;
            settings_save(&a.settings);
        }
        return;
    }
    if !st(a).has_pressed {
        return;
    }
    if ph == 1 {
        let s = st(a);
        press_move(&mut s.press, ev.x, ev.y);
        return;
    }
    let h;
    {
        let s = st(a);
        s.has_pressed = false;
        h = s.pressed;
    }
    canvas_invert(&mut a.screen, h.r);
    app_invalidate(a, h.r, RefreshMode::Ui);
    {
        let s = st(a);
        press_move(&mut s.press, ev.x, ev.y);
    }
    if !rect_contains(h.r, ev.x as i32, ev.y as i32) {
        return;
    }
    match h.id {
        H_BACK => {
            let s = st(a);
            let to = if s.ret == ScreenId::Penset { ScreenId::Library } else { s.ret };
            app_switch(a, to);
        }
        H_CLOSE => {
            // The X closes all of Settings too: nothing reopens behind Pen feel.
            crate::library::settings_skip_reopen(a);
            let s = st(a);
            let to = if s.ret == ScreenId::Penset { ScreenId::Library } else { s.ret };
            app_switch(a, to);
        }
        // (the Highlighter's tab: the values of its tip in use, its edge's or the Shader's, 2.4, #400)
        H_TAB => {
            let t = settings_tool_pen(&a.settings, ToolKind(h.arg));
            show_tab(a, t);
        }
        H_RESET => {
            let tab = st(a).tab;
            tool_params_default(tab, &mut a.settings.tools[tab.0 as usize]);
            if tab == TOOL_ERASER {
                a.settings.eraser_mode = 0;
            }
            settings_save(&a.settings);
            draw_all(a);
            app_invalidate_all(a, RefreshMode::Ui);
            app_toast_dismiss(a); // (no "Reset to defaults": the owner, 2026-11-04; the sliders show it)
        }
        H_CLEAR => {
            draw_pad_frame(a);
            let r = rect_inflate(st(a).pad, ui_px(6.0));
            app_invalidate(a, r, RefreshMode::Ui);
        }
        H_ERASER_MODE => {
            // Restore the test targets when changing what the eraser does to them.
            a.settings.eraser_mode = h.arg;
            settings_save(&a.settings);
            draw_all(a);
            app_invalidate_all(a, RefreshMode::Ui);
        }
        H_PREV | H_NEXT => {
            // The sliders' next or previous page (short room): the page stays as tabs change.
            st(a).page += if h.id == H_NEXT { 1 } else { -1 };
            draw_all(a);
            app_invalidate_all(a, RefreshMode::Ui);
        }
        _ => {}
    }
}

pub fn pensettings_tick(a: &mut App, now: u32) {
    let s = st(a);
    if s.active >= 0 && s.slider_dirty && now.wrapping_sub(s.last_paint) >= 80 {
        s.last_paint = now;
        repaint_sliders(a, RefreshMode::Fast);
    }
}

// sscanf(s, "%d.%d", &x, &y) == 2: two decimal integers (each after any white space, with an
// optional sign) around a '.'.
fn scan_dot_pair(s: &str) -> Option<(i32, i32)> {
    fn int(b: &[u8], mut i: usize) -> Option<(i32, usize)> {
        while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
            i += 1;
        }
        let mut neg = false;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            neg = b[i] == b'-';
            i += 1;
        }
        let start = i;
        let mut v: i64 = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            v = v.saturating_mul(10).saturating_add((b[i] - b'0') as i64);
            i += 1;
        }
        if i == start {
            return None;
        }
        Some(((if neg { -v } else { v }).clamp(i32::MIN as i64, i32::MAX as i64) as i32, i))
    }
    let b = s.as_bytes();
    let (x, i) = int(b, 0)?;
    if i >= b.len() || b[i] != b'.' {
        return None;
    }
    let (y, _) = int(b, i + 1)?;
    Some((x, y))
}

/// A control's name for the probes (penset.ui_at, penset.clash): back, close, tab.TOOL (as
/// editor.tool names it), reset, pad, clear, slider.PARAM (its settings.ini key), eraser.N (the Eraser
/// row's choice, as settings.ini eraser_mode), prev, next.
fn hit_name(s: &PenSetState, h: &Hit) -> String {
    match h.id {
        H_BACK => "back".into(),
        H_CLOSE => "close".into(),
        H_TAB => format!("tab.{}", app_probe_tool(ToolKind(h.arg)).unwrap_or("")),
        H_RESET => "reset".into(),
        H_PAD => "pad".into(),
        H_CLEAR => "clear".into(),
        H_SLIDER => format!("slider.{}", tool_param_table()[s.slider_param[h.arg as usize] as usize].key),
        H_ERASER_MODE => format!("eraser.{}", h.arg),
        H_PREV => "prev".into(),
        H_NEXT => "next".into(),
        _ => String::new(),
    }
}

/// The screen's controls, the curve, the readout and the Eraser row's note that overlap one another,
/// as "a/b", or leave the screen, as "a/screen" (Clear is on the pad by design, and not counted).
fn clashes(s: &PenSetState, w: i32, h: i32) -> Vec<String> {
    let mut parts: Vec<(String, Rect)> = s.hits.h.iter().filter(|x| x.id != H_CLEAR).map(|x| (hit_name(s, x), x.r)).collect();
    parts.push(("graph".into(), s.graph));
    parts.push(("readout".into(), s.readout));
    if !rect_is_empty(s.eraser_note) {
        parts.push(("note".into(), s.eraser_note));
    }
    // (the page arrows' places with one page are empty; a disabled arrow has no hit but is drawn)
    for (n, r) in [("prev", s.prev), ("next", s.next)] {
        if !rect_is_empty(r) && !parts.iter().any(|p| p.0 == n) {
            parts.push((n.into(), r));
        }
    }
    let screen = Rect::new(0, 0, w, h);
    let mut out = Vec::new();
    for (i, (a, ra)) in parts.iter().enumerate() {
        if ra.w <= 0 || ra.h <= 0 || !rect_contains_rect(screen, *ra) {
            out.push(format!("{a}/screen"));
        }
        for (b, rb) in parts.iter().skip(i + 1) {
            if rect_overlaps(*ra, *rb) {
                out.push(format!("{a}/{b}"));
            }
        }
    }
    out
}

/// "penset.*": the pen feel pad (app_probe's contract, without the prefix)
// Tests (app_probe's "penset." keys), while the pad keeps its copy of itself drawn bare (the precise
// eraser on, or white ink): "pad_ink" 1 while ink shows on the pad (a pixel darker than the bare
// pad there; white ink's swatch counts), "pad_lighter" 1 when a pixel is lighter than the bare pad
// (one of its lines, or its Clear button, erased away), "pad_ink_near.X.Y" 1 while ink shows
// within 12 px of the screen point X, Y. Empty without the copy. And "pad_white": 1 once white ink
// (or the precise eraser) went through the swatch (a pixel of it lighter than black), empty
// without a swatch.
pub fn pensettings_probe(a: &mut App, key: &str, out: &mut String, cap: usize) -> i32 {
    let App { screen, settings, ps, .. } = &mut *a;
    let s = ps.as_deref();
    if let Some(s) = s {
        if key == "tab" {
            csnprintf!(out, cap, "%s", app_probe_tool(s.tab).unwrap_or(""));
            return 0;
        }
        if key == "slider_pending" {
            csnprintf!(out, cap, "%d", s.slider_dirty);
            return 0;
        }
        if let Some(name) = key.strip_prefix("param.") {
            for pi in tool_param_table() {
                if name == pi.key {
                    csnprintf!(out, cap, "%.4f", settings.tools[s.tab.0 as usize].get(pi.field));
                    return 0;
                }
            }
        }
        // The layout (#362): "fit" roomy, stacked or columns; "rows" the slider rows shown, "row_h" the
        // height each is given, "page" the page shown of how many ("1/2"); "ui_at.X.Y" the control at a
        // screen point; "clash" the controls that overlap another or leave the screen, as "a/b" pairs
        // (empty for none); "title_cut" 1 when the title as drawn is cut short.
        if key == "fit" {
            csnprintf!(out, cap, "%s", match s.fit { PenFit::Roomy => "roomy", PenFit::Stacked => "stacked", PenFit::Columns => "columns" });
            return 0;
        }
        if key == "rows" {
            csnprintf!(out, cap, "%d", s.nsliders);
            return 0;
        }
        if key == "row_h" {
            csnprintf!(out, cap, "%d", s.row_h);
            return 0;
        }
        if key == "page" {
            csnprintf!(out, cap, "%d/%d", s.page + 1, s.pages.max(1));
            return 0;
        }
        if let Some(rest) = key.strip_prefix("ui_at.") {
            let name = scan_dot_pair(rest).and_then(|(x, y)| hits_find(&s.hits, x as f32, y as f32)).map(|h| hit_name(s, h)).unwrap_or_default();
            csnprintf!(out, cap, "%s", &name);
            return 0;
        }
        if key == "clash" {
            csnprintf!(out, cap, "%s", &clashes(s, screen.w, screen.h).join(", "));
            return 0;
        }
        if key == "title_cut" {
            let mut title = String::new();
            csnprintf!(&mut title, 128, tr("Pen feel: %s"), tool_label(s.tab));
            let px = if s.title_px > 0.0 { s.title_px } else { gui_page_title_px() };
            let cut = if s.title_px > 0.0 || gui_gothic() {
                font_measure(FontFace::Title, px, &title) > header_title_rect(screen.w).w
            } else {
                // (Classic's header takes a smaller step, down to the small size, before it cuts)
                font_fit_px(FontFace::Title, px, ui_small_size(), &title, header_title_rect(screen.w).w) <= 0.0
            };
            csnprintf!(out, cap, "%d", cut as i32);
            return 0;
        }
        if key == "pad_strokes" {
            csnprintf!(out, cap, "%d", s.sample.as_ref().map_or(0, |p| p.strokes.len() as i32));
            return 0;
        }
        if key == "pad_sample_rect" {
            csnprintf!(out, cap, "%d %d %d %d", s.sample_box.x, s.sample_box.y, s.sample_box.w, s.sample_box.h);
            return 0;
        }
        if key == "pad_white" {
            let mut lit = false;
            let mut y = s.swatch.y;
            while y < s.swatch.y + s.swatch.h && !lit {
                let mut x = s.swatch.x;
                while x < s.swatch.x + s.swatch.w && !lit {
                    lit = screen.px[y as usize * screen.stride as usize + x as usize] > 0;
                    x += 1;
                }
                y += 1;
            }
            if rect_is_empty(s.swatch) {
                csnprintf!(out, cap, "%s", "");
            } else {
                csnprintf!(out, cap, "%d", if lit { 1 } else { 0 });
            }
            return 0;
        }
    }
    let (mut px, mut py) = (0, 0);
    let mut near = false;
    if let Some(rest) = key.strip_prefix("pad_ink_near.") {
        if let Some((x, y)) = scan_dot_pair(rest) {
            near = true;
            px = x;
            py = y;
        }
    }
    let lighter = key == "pad_lighter";
    let Some(s) = s else {
        return -1;
    };
    if !near && !lighter && key != "pad_ink" {
        return -1;
    }
    if s.paper.px.is_empty() || s.paper.w != s.pad.w || s.paper.h != s.pad.h {
        csnprintf!(out, cap, "%s", "");
        return 0;
    }
    let mut r = s.pad;
    if near {
        r = rect_intersect(r, Rect { x: px - 12, y: py - 12, w: 25, h: 25 });
    }
    let mut found = false;
    let mut y = r.y;
    while y < r.y + r.h && !found {
        let srow = &screen.px[y as usize * screen.stride as usize + r.x as usize..];
        let brow = &s.paper.px[(y - s.pad.y) as usize * s.paper.stride as usize + (r.x - s.pad.x) as usize..];
        let mut x = 0;
        while x < r.w && !found {
            found = if lighter { srow[x as usize] > brow[x as usize] } else { srow[x as usize] < brow[x as usize] };
            x += 1;
        }
        y += 1;
    }
    csnprintf!(out, cap, "%d", if found { 1 } else { 0 });
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    // #362: the layout changes only where the rows would be short. Upright at the Scribe's sizes it is
    // the one it always was, at every status bar size; sideways there, and both ways at 1404 x 1872, the
    // rows keep the smallest control's height, the sliders take one page or two, and the curve, the pad,
    // the readout and the rows stay apart and on the screen.
    #[test]
    fn pen_feel_pages_its_sliders_only_where_room_is_short() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (m, tabh) = (gui_margin(), ui_px(150.0));
        for (w, h) in [(1860, 2480), (1920, 2560), (1986, 2648)] {
            for status in [72, 78, 92] {
                let ty = status + gui_head_h();
                assert_eq!(pen_layout(w, h, m, ty, tabh, "test pad").fit, PenFit::Roomy, "{w}x{h} status {status}");
                let side = pen_layout(h, w, m, ty, tabh, "test pad");
                assert_eq!((side.fit, side.per), (PenFit::Columns, 13), "{h}x{w} status {status}");
                assert!(side.row_h >= gui_row_min_h());
            }
        }
        for (w, h, fit) in [(1404, 1872, PenFit::Stacked), (1872, 1404, PenFit::Columns)] {
            for status in [72, 78, 92] {
                let l = pen_layout(w, h, m, status + gui_head_h(), tabh, "test pad");
                assert_eq!(l.fit, fit);
                assert!(l.row_h >= gui_row_min_h(), "{w}x{h}: rows of {}", l.row_h);
                assert_eq!(13usize.div_ceil(l.per as usize), 2, "{w}x{h}");
                let rows = Rect { h: l.per * l.row_h, ..l.list };
                let parts = [l.graph, l.pad, l.readout, rows];
                for (i, a) in parts.iter().enumerate() {
                    assert!(rect_contains_rect(Rect::new(0, 0, w, h - ui_px(190.0)), *a), "{w}x{h}: {a:?}");
                    for b in parts.iter().skip(i + 1) {
                        assert!(!rect_overlaps(*a, *b), "{w}x{h}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    // The Eraser row's three choices (Area since 2.4, issue #399) fit their segments, and the row's name and note
    // theirs, at every screen size the scenarios test, upright and sideways, in every look and language, with each
    // choice picked: drawn, the fit check (font_set_overflow_hook, make l10n-check's) hears of none of them cut
    // short, and nothing on the screen overlaps (clashes). The room each choice has prints with --nocapture.
    #[test]
    fn the_eraser_rows_three_choices_fit() {
        thread_local! {
            static CUTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        fn hear(text: &str, _need: i32, _have: i32) {
            CUTS.with(|c| c.borrow_mut().push(text.to_string()));
        }
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        font_set_overflow_hook(Some(hear));
        const STYLES: [(UiTheme, usize); 5] = [(UiTheme::Gothic, 0), (UiTheme::Classic, 0), (UiTheme::Classic, 1), (UiTheme::Classic, 2), (UiTheme::Classic, 3)];
        let langs: Vec<&str> = (0..crate::i18n::i18n_language_count()).filter_map(crate::i18n::i18n_language_code).collect();
        for (w, h) in [(1860, 2480), (1986, 2648), (1404, 1872)] {
            for (w, h) in [(w, h), (h, w)] {
                let mut a = App { w, h, dpi: 300.0, ..Default::default() };
                assert_eq!(canvas_init(&mut a.screen, w, h), 0);
                settings_default(&mut a.settings);
                pensettings_init(&mut a);
                st(&mut a).tab = TOOL_ERASER;
                for (theme, family) in STYLES {
                    ui_set_theme(theme);
                    font_set_family(family);
                    for &lang in &langs {
                        i18n_set(lang);
                        for mode in 0..3 {
                            a.settings.eraser_mode = mode;
                            CUTS.with(|c| c.borrow_mut().clear());
                            pensettings_enter(&mut a);
                            let s = st(&mut a);
                            let segs: Vec<Rect> = s.hits.h.iter().filter(|x| x.id == H_ERASER_MODE).map(|x| x.r).collect();
                            assert_eq!(segs.len(), 3, "{w}x{h}");
                            assert!(rect_contains_rect(s.eraser_row, segs[0]) && rect_contains_rect(s.eraser_row, segs[2]));
                            let clash = clashes(s, w, h);
                            assert!(clash.is_empty(), "{w}x{h} {theme:?} {family} {lang} mode {mode}: {clash:?}");
                            let mut ours: Vec<&str> = ["Whole strokes", "Precise", "Area"].iter().map(|m| c_("eraser", m)).collect();
                            ours.extend([
                                tr("Eraser:"),
                                tr("The eraser removes whole strokes; harder pressure = bigger reach."),
                                tr("The eraser takes away only what it touches; harder pressure = bigger reach."),
                                tr("The eraser erases what a loop drawn with it goes around; this pad takes whole strokes."),
                            ]);
                            let cut: Vec<String> = CUTS.with(|c| c.borrow().iter().filter(|t| ours.contains(&t.as_str())).cloned().collect());
                            assert!(cut.is_empty(), "{w}x{h} {theme:?} {family} {lang} mode {mode}: cut short {cut:?}");
                            if theme == UiTheme::Gothic && lang == "en" && mode == 0 {
                                println!("{w}x{h}: each choice {} px wide, its label {} px; {segs:?}", segs[0].w, segs[0].w - 2 * ui_px(16.0));
                            }
                        }
                    }
                }
                pensettings_free(&mut a);
            }
        }
        font_set_overflow_hook(None);
        font_set_family(0);
        ui_set_theme(UiTheme::Gothic);
        i18n_set("en");
    }

    // Ctrl+S in Pen feel writes the settings, with no toast since the owner's toast pass (2026-11-04): a setting
    // changed in memory is in settings.ini after it.
    #[test]
    fn ctrl_s_in_pen_feel_writes_the_settings_without_a_toast() {
        let root = std::env::temp_dir().join(format!("grimoire-penset-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        settings_default(&mut a.settings);
        pensettings_init(&mut a);
        a.settings.mirror_pdf = !a.settings.mirror_pdf; // (in memory only, so far)
        assert!(pensettings_shortcut(&mut a, SHORTCUT_SAVE));
        let mut on_disk = Settings::default();
        settings_load(&mut on_disk);
        assert_eq!(on_disk.mirror_pdf, a.settings.mirror_pdf);
        assert!(!a.toast_visible);
        pensettings_free(&mut a);
        let _ = std::fs::remove_dir_all(&root);
    }
}

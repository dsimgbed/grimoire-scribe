//! brush.h: drawing tools, their tweakable sensitivity, and the deterministic dab renderer.

use crate::prelude::*;
use std::f32::consts::PI;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

/// Stored on disk: never reorder. A newtype, not an enum: a stroke keeps a tool this build does not
/// know (it is never drawn), and settings.ini can name any number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ToolKind(pub i32);
pub const TOOL_PENCIL: ToolKind = ToolKind(0);
pub const TOOL_MECH_PENCIL: ToolKind = ToolKind(1);
pub const TOOL_BALLPOINT: ToolKind = ToolKind(2);
pub const TOOL_ERASER: ToolKind = ToolKind(3);
pub const TOOL_HIGHLIGHTER: ToolKind = ToolKind(4);
/// italic nib: thick/thin by stroke direction
pub const TOOL_FOUNTAIN: ToolKind = ToolKind(5);
/// constant thin crisp line. Since 2.3 it is no longer offered (the picker, Pen feel, the
/// buttons and gestures, next and previous tool have the Ink pen in its place): its strokes draw as
/// they always did, and every settings load moves a selected or pinned fineliner to the Ink pen.
pub const TOOL_FINELINER: ToolKind = ToolKind(6);
/// broad felt tip
pub const TOOL_MARKER: ToolKind = ToolKind(7);
/// soft stick: coarse grain, crumbly edges, broad on its side
pub const TOOL_CHARCOAL: ToolKind = ToolKind(8);
/// broad-edge nib held at 90 degrees to the pen's lean
pub const TOOL_CALLIGRAPHY: ToolKind = ToolKind(9);
/// pressure-led ink: a hairline at a light touch, a full line pressed, so a stroke tapers wherever
/// the pressure eases (its start, its end, a lift); the default tool since 2.3. Past PAGE_TOOLS: a
/// page file holds its strokes as the fineliner's with tip variant TIP_FINELINER_INK (store.rs),
/// which every version draws as this one does (the fineliner's look, the widths the stroke's own
/// parameters give), and white ink in its texture as white fineliner (erase_seed).
pub const TOOL_INK_PEN: ToolKind = ToolKind(10);
/// airbrush spray (2.4, issue #388): soft blots of mixed sizes that pop in along the path as time passes, and
/// build up where the pen stands still. Past PAGE_TOOLS: a page file holds its strokes as the marker's with tip
/// variant TIP_MARKER_SPRAY (store.rs), which a version that does not know it draws as a marker stroke.
pub const TOOL_SPRAY: ToolKind = ToolKind(11);
/// a translucent gray wash for shading and tone (2.4, issue #400): a broad soft round tip whose stroke lays one even
/// tone, however often it goes over itself, and darkens what is under it, so strokes that cross build up darker and
/// writing under it stays black. Past PAGE_TOOLS: a page file holds its strokes as the highlighter's with tip
/// variant TIP_HIGHLIGHTER_SHADER (store.rs), which a version that does not know it draws as a highlighter stroke.
/// The screens offer it as the Highlighter's tip (HIGHLIGHTER_TIPS), not a button of its own; in memory it stays a
/// tool of its own: its strokes, its pen feel (settings.ini's shader.* lines), the pen in use.
pub const TOOL_SHADER: ToolKind = ToolKind(12);
/// The tools this build knows: settings.ini's per-tool lines, the picker's pens, a stroke's tool in
/// memory.
pub const TOOL_COUNT: usize = 13;
/// The tool ids a page file holds, 0 to 9 for good (docs/FORMAT.md, Version policy): 1.0.0-beta sets
/// a page with any other aside as damaged, and every later version opens it read-only without
/// those strokes. A tool past them goes into a page file as one of them with a tip variant.
pub const PAGE_TOOLS: usize = 10;
/// The tools with a button of their own: TOOL_ORDER's, every known tool but the retired fineliner and fountain pen
/// (2.4, issue #388: the Spray has its place; its strokes draw as they always did) and the Shader, the Highlighter's
/// tip (2.4, issue #400: picker_tool).
pub const TOOL_PICKER: usize = TOOL_COUNT - 3;

/// "Pencil", "Mechanical pencil", "Ballpoint", "Eraser", "Highlighter"...
/// The English names go to grimoire.log too; tool_label is what the screens show.
pub fn tool_name(t: ToolKind) -> &'static str {
    match t {
        // TRANSLATORS: the drawing tools: in the editor's tool picker (268 px at 34 px in Gothic, 284 in
        // Classic, where the Mechanical pencil and the Calligraphy pen go by shorter names) and after
        // "Pen feel:".
        TOOL_PENCIL => nc_("tool", "Pencil"),
        TOOL_MECH_PENCIL => nc_("tool", "Mechanical pencil"),
        TOOL_BALLPOINT => nc_("tool", "Ballpoint"),
        TOOL_ERASER => nc_("tool", "Eraser"),
        TOOL_HIGHLIGHTER => nc_("tool", "Highlighter"),
        TOOL_FOUNTAIN => nc_("tool", "Fountain pen"),
        TOOL_FINELINER => nc_("tool", "Fineliner"),
        TOOL_MARKER => nc_("tool", "Marker"),
        TOOL_CHARCOAL => nc_("tool", "Charcoal"),
        TOOL_CALLIGRAPHY => nc_("tool", "Calligraphy pen"),
        TOOL_INK_PEN => nc_("tool", "Ink pen"),
        TOOL_SPRAY => nc_("tool", "Spray"),
        // TRANSLATORS: the drawing tool that lays a light, see-through gray wash for shading and tone (2.4), the
        // Highlighter's second tip: on the Highlighter's sizes card, beside "Highlighter", and after "Pen feel:";
        // as the other tools' names, 268 px at 34 px in Gothic, 284 in Classic.
        TOOL_SHADER => nc_("tool", "Shader"),
        _ => nc_("tool", "Tool"),
    }
}
/// the same in the language in use, for the screens
pub fn tool_label(t: ToolKind) -> &'static str {
    c_("tool", tool_name(t))
}

/// The tool picker's pens in its order, three to a row (dry media, then pens, then the nibs and the
/// highlighter), then the eraser: the order of next and previous in the picker (the first TOOL_PENS; next and
/// previous tool too, with fewer than two pens on the panel), Pen feel's tabs and the controller's Buttons sheet.
/// The Ink pen is the middle of the picker's three rows (the fineliner's place through 2.2). The Shader is no pen
/// of its own here: the Highlighter stands for it (picker_tool, HIGHLIGHTER_TIPS).
pub const TOOL_PENS: usize = TOOL_PICKER - 1;
pub static TOOL_ORDER: [ToolKind; TOOL_PICKER] = [
    TOOL_PENCIL,
    TOOL_MECH_PENCIL,
    TOOL_CHARCOAL,
    TOOL_BALLPOINT,
    TOOL_INK_PEN,
    TOOL_MARKER,
    TOOL_SPRAY,
    TOOL_CALLIGRAPHY,
    TOOL_HIGHLIGHTER,
    TOOL_ERASER,
];

/// The Highlighter's tips as the screens offer them (2.4, issue #400): its own fixed edge, then the Shader's wash.
/// Each is a tool in memory, with its own pen feel and its own strokes; the Highlighter's button (the picker's,
/// Pen feel's tab) stands for both, and the Highlighter's card (quicksize.rs) picks between them. Which one the
/// Highlighter draws with is settings.ini's highlighter_tip (store.rs settings_tool_pen).
pub const HIGHLIGHTER_TIPS: [ToolKind; 2] = [TOOL_HIGHLIGHTER, TOOL_SHADER];
/// Their names in settings.ini (highlighter_tip=), in order.
pub const HIGHLIGHTER_TIP_NAMES: [&str; 2] = ["edge", "shader"];
/// The tool with a button of its own (TOOL_ORDER's) that tool t is picked as: the Highlighter for the Shader, its
/// tip; every other tool itself.
pub fn picker_tool(t: ToolKind) -> ToolKind {
    if t == TOOL_SHADER {
        TOOL_HIGHLIGHTER
    } else {
        t
    }
}

/// Every field is user-tweakable per tool (pensettings.c draws one slider per entry of
/// tool_param_table). Stored in settings.ini and snapshotted into each stroke.
/// Thirteen f32 in this order, which page files and settings.ini also keep (docs/FORMAT.md): get and
/// get_mut reach them by that index (the C's offsetof).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolParams {
    /// width at zero (post-curve) pressure
    pub size_min_mm: f32,
    /// width at full pressure
    pub size_max_mm: f32,
    /// darkness 0..1 at zero pressure
    pub opacity_min: f32,
    /// darkness 0..1 at full pressure
    pub opacity_max: f32,
    /// raw pressure 0..1 below which the pen reads as 0 (deadzone)
    pub pressure_floor: f32,
    /// raw pressure 0..1 at/above which it reads as full
    pub pressure_ceiling: f32,
    /// curve: out = in^gamma (<1 = soft/sensitive, >1 = firm)
    pub pressure_gamma: f32,
    /// tilt from vertical below which tilt counts as 0
    pub tilt_min_deg: f32,
    /// tilt at/above which tilt counts as 1
    pub tilt_max_deg: f32,
    /// width *= 1 + tilt_size * tilt  (shading with the side)
    pub tilt_size: f32,
    /// opacity *= 1 - tilt_opacity * tilt
    pub tilt_opacity: f32,
    /// 0..1 paper-tooth texture
    pub grain: f32,
    /// 0..1 input smoothing (applied before storing points)
    pub smoothing: f32,
}

impl ToolParams {
    pub const COUNT: usize = 13;
    /// Field i in declaration order (0 size_min_mm .. 12 smoothing).
    pub fn get(&self, i: usize) -> f32 {
        let p = self;
        [
            p.size_min_mm,
            p.size_max_mm,
            p.opacity_min,
            p.opacity_max,
            p.pressure_floor,
            p.pressure_ceiling,
            p.pressure_gamma,
            p.tilt_min_deg,
            p.tilt_max_deg,
            p.tilt_size,
            p.tilt_opacity,
            p.grain,
            p.smoothing,
        ][i]
    }
    pub fn get_mut(&mut self, i: usize) -> &mut f32 {
        match i {
            0 => &mut self.size_min_mm,
            1 => &mut self.size_max_mm,
            2 => &mut self.opacity_min,
            3 => &mut self.opacity_max,
            4 => &mut self.pressure_floor,
            5 => &mut self.pressure_ceiling,
            6 => &mut self.pressure_gamma,
            7 => &mut self.tilt_min_deg,
            8 => &mut self.tilt_max_deg,
            9 => &mut self.tilt_size,
            10 => &mut self.tilt_opacity,
            11 => &mut self.grain,
            12 => &mut self.smoothing,
            _ => panic!("ToolParams has 13 fields, not {}", i + 1),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ParamInfo {
    /// settings.ini key, e.g. "pressure_gamma"
    pub key: &'static str,
    /// UI label, e.g. "Pressure curve"
    pub label: &'static str,
    /// "mm", "deg", "" ...
    pub unit: &'static str,
    /// the field, as ToolParams::get takes it (the C's offsetof(ToolParams, field))
    pub field: usize,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    /// shown on the eraser tab (size only)
    pub eraser_uses: bool,
}

const fn param(field: usize, key: &'static str, label: &'static str, unit: &'static str, min: f32, max: f32, step: f32, eraser_uses: bool) -> ParamInfo {
    ParamInfo { key, label, unit, field, min, max, step, eraser_uses }
}
// The labels are looked up where Pen feel draws them (pensettings.c); keys and units stay English.
// The field is the ToolParams index named in each row's comment (the C's offsetof).
static K_PARAMS: [ParamInfo; ToolParams::COUNT] = [
    // TRANSLATORS: Pen feel's sliders, each label left of its value, at 44 px: in Gothic about 530 px
    // beside a width (up to "12.00 mm"), 570 beside an angle, 630 beside a plain number ("1.25"); in
    // Classic 560, 600 and 640.
    param(0, "size_min_mm", n_("Min width"), "mm", 0.10, 12.0, 0.01, true), // size_min_mm
    param(1, "size_max_mm", n_("Max width"), "mm", 0.10, 12.0, 0.01, true), // size_max_mm
    param(2, "opacity_min", n_("Light darkness"), "", 0.0, 1.0, 0.01, false), // opacity_min
    param(3, "opacity_max", n_("Full darkness"), "", 0.0, 1.0, 0.01, false), // opacity_max
    param(4, "pressure_floor", n_("Pressure deadzone"), "", 0.0, 0.5, 0.01, false), // pressure_floor
    param(5, "pressure_ceiling", n_("Pressure full at"), "", 0.05, 1.0, 0.01, false), // pressure_ceiling
    param(6, "pressure_gamma", n_("Pressure curve"), "", 0.25, 4.0, 0.05, false), // pressure_gamma
    param(7, "tilt_min_deg", n_("Tilt starts at"), "deg", 0.0, 85.0, 1.0, false), // tilt_min_deg
    param(8, "tilt_max_deg", n_("Tilt full at"), "deg", 5.0, 90.0, 1.0, false), // tilt_max_deg
    param(9, "tilt_size", n_("Tilt widens"), "x", 0.0, 4.0, 0.05, false), // tilt_size
    param(10, "tilt_opacity", n_("Tilt lightens"), "", 0.0, 1.0, 0.01, false), // tilt_opacity
    param(11, "grain", n_("Grain"), "", 0.0, 1.0, 0.01, false), // grain
    param(12, "smoothing", n_("Smoothing"), "", 0.0, 1.0, 0.01, false), // smoothing
];
// (the C's _Static_assert: the param table covers every ToolParams field)
const _: () = assert!(ToolParams::COUNT * std::mem::size_of::<f32>() == std::mem::size_of::<ToolParams>());

pub fn tool_param_table() -> &'static [ParamInfo] {
    &K_PARAMS
}

/// ToolParams from its thirteen fields in declaration order, the way the C's initializers list them.
const fn tp(v: [f32; ToolParams::COUNT]) -> ToolParams {
    ToolParams {
        size_min_mm: v[0],
        size_max_mm: v[1],
        opacity_min: v[2],
        opacity_max: v[3],
        pressure_floor: v[4],
        pressure_ceiling: v[5],
        pressure_gamma: v[6],
        tilt_min_deg: v[7],
        tilt_max_deg: v[8],
        tilt_size: v[9],
        tilt_opacity: v[10],
        grain: v[11],
        smoothing: v[12],
    }
}

pub fn tool_params_default(t: ToolKind, out: &mut ToolParams) {
    *out = match t {
        TOOL_MECH_PENCIL => tp([0.3000, 0.3000, 0.5000, 0.9500, 0.0000, 1.0000, 1.5000, 0.0000, 90.0000, 0.0000, 0.0000, 0.5000, 0.0000]),
        TOOL_BALLPOINT => tp([0.3100, 0.5000, 0.8500, 1.0000, 0.0000, 1.0000, 1.5000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 0.5000]),
        TOOL_ERASER => tp([2.8600, 8.0000, 1.0000, 1.0000, 0.0000, 0.6000, 1.0000, 30.0000, 75.0000, 0.0000, 0.0000, 0.0000, 0.0000]),
        // Owner's 2026-10-30 settings: 0.25..1.00 mm; the angled nib makes it calligraphic.
        TOOL_FOUNTAIN => tp([0.2500, 1.0000, 1.0000, 1.0000, 0.0000, 1.0000, 1.0000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 0.0000]),
        TOOL_FINELINER => tp([0.2500, 0.2500, 1.0000, 1.0000, 0.0000, 1.0000, 1.0000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 1.0000]),
        // Real ink's marker (TIP_MARKER_INK, the owner's pick of 2026-12-08): a solid line, 0.9..1.2 mm with the
        // pressure, 0.90..0.98 of the way to black (Solid where Ink edges says Solid, as 2.3's marker), pooling a
        // little where the pen slows or stands (MARKER_*); broader on its side, no grain. In 2.4's test builds:
        // 0.4..0.9 mm, a gray of gray dots at 0.45..0.85, grain 0.15 (the same tip's stippled look, issue #388), then
        // these widths in a haze (a felt tip, never released). Through 2.3: a constant 1.0 mm at 0.91..1.0.
        TOOL_MARKER => tp([0.9000, 1.2000, 0.9000, 0.9800, 0.0100, 1.0000, 1.0000, 0.0000, 75.0000, 1.5000, 0.0000, 0.0000, 0.5000]),
        // 0.27..0.50 mm, pressure-led with broad shading as the pen leans.
        TOOL_CHARCOAL => tp([0.2700, 0.5000, 0.7500, 1.0000, 0.0000, 1.0000, 0.5000, 25.0000, 90.0000, 4.0000, 0.3500, 0.6500, 0.0000]),
        // A broad, flat nib with a constant 2.0 mm width. The tilt
        // range here says when the nib starts to follow the pen's lean (see brush_nib_angle).
        TOOL_CALLIGRAPHY => tp([2.0000, 2.0000, 0.7500, 1.0000, 0.0000, 1.0000, 1.0000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 0.5000]),
        // Broad and flat; darken-only blending keeps the writing underneath fully black.
        TOOL_HIGHLIGHTER => tp([5.6000, 5.6000, 0.2500, 0.7500, 0.0000, 1.0000, 1.0000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 0.0000]),
        // 0.15..0.55 mm on a pressure curve of 1.3, opaque black, no tilt: a hairline at a light touch, about
        // 0.33 mm at the median pressure of the owner's writing (0.55 on the Kindle's scale), the full 0.55 pressed
        // hard; light smoothing, as the ballpoint's. Fitted to a reference sample of pressure-led ink (300 dpi):
        // the core's brush drawing that sample's own points and pressures matches its stroke widths within 0.14 px
        // rms at every pressure, at this size and a size up (0.8).
        TOOL_INK_PEN => tp([0.1500, 0.5500, 1.0000, 1.0000, 0.0000, 1.0000, 1.3000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 0.5000]),
        // 4..8.5 mm across (the cloud the blots land in), gray at a light touch, the blots darker pressed; light
        // smoothing. Its pooling comes from time, not pressure (stamp_spray).
        TOOL_SPRAY => tp([4.0000, 8.5000, 0.5500, 1.0000, 0.0000, 1.0000, 1.0000, 0.0000, 90.0000, 0.0000, 0.0000, 0.0000, 0.3000]),
        // 4.0..5.6 mm across with the pressure, a pass a light gray (0.24 of the way to black at a light touch, 0.32
        // pressed: 194 and 173 on white paper), broader on its side (up to 1.5x leaning past 75 degrees), no grain,
        // light smoothing. Its soft edge and its even tone come from its look (look_of, stamp_wash).
        TOOL_SHADER => tp([4.0000, 5.6000, 0.2400, 0.3200, 0.0000, 1.0000, 1.0000, 40.0000, 75.0000, 0.5000, 0.0000, 0.0000, 0.3000]),
        // TOOL_PENCIL and any other: 0.13..0.35 mm: a sharp pencil; tilt still shades wider.
        _ => tp([0.1300, 0.3500, 0.8500, 0.9500, 0.0000, 1.0000, 1.0000, 25.0000, 55.0000, 4.0000, 0.7500, 0.7500, 0.0000]),
    };
}
#[inline]
pub fn tool_param_ptr<'a>(p: &'a mut ToolParams, pi: &ParamInfo) -> &'a mut f32 {
    p.get_mut(pi.field)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PenSample {
    /// page px
    pub x: f32,
    pub y: f32,
    /// raw normalized 0..1 (device ABS_PRESSURE / max)
    pub pressure: f32,
    /// degrees, 0 = vertical; 0,0 if the digitizer lacks tilt. In the page's frame: positive = the
    /// pen's top leans toward +x (right) / +y (down)
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub t_ms: u32,
}

/// -> 0..1
pub fn brush_pressure(p: &ToolParams, raw: f32) -> f32 {
    let lo = sane(p.pressure_floor, 0.0, 0.5, 0.0);
    let mut hi = sane(p.pressure_ceiling, 0.05, 1.0, 1.0);
    if hi <= lo + 0.01 {
        hi = lo + 0.01;
    }
    let x = clampf((sane(raw, 0.0, 1.0, 0.0) - lo) / (hi - lo), 0.0, 1.0);
    x.powf(sane(p.pressure_gamma, 0.25, 4.0, 1.0))
}
/// -> 0..1
pub fn brush_tilt(p: &ToolParams, tx: f32, ty: f32) -> f32 {
    let tx = sane(tx, -89.0, 89.0, 0.0) * PI / 180.0;
    let ty = sane(ty, -89.0, 89.0, 0.0) * PI / 180.0;
    let a = tx.tan();
    let b = ty.tan();
    let deg = fmla(a, a, b * b).sqrt().atan() * 180.0 / PI;
    let lo = sane(p.tilt_min_deg, 0.0, 85.0, 30.0);
    let mut hi = sane(p.tilt_max_deg, 5.0, 90.0, 70.0);
    if hi <= lo + 1.0 {
        hi = lo + 1.0;
    }
    let x = clampf((deg - lo) / (hi - lo), 0.0, 1.0);
    (x * x) * fmla(-2.0f32, x, 3.0) // smoothstep
}
/// Dab radius (px) and opacity (0..1) for a sample.
pub fn brush_dab(t: ToolKind, p: &ToolParams, s: &PenSample, dpi: f32, radius_px: &mut f32, opacity: &mut f32) {
    let floor_ = sane(p.pressure_floor, 0.0, 0.5, 0.0);
    let pr = brush_pressure(p, s.pressure);
    let ts = sane(p.tilt_size, 0.0, 4.0, 0.0);
    let to = sane(p.tilt_opacity, 0.0, 1.0, 0.0);
    let tl = if ts > 0.0 || to > 0.0 { brush_tilt(p, s.tilt_x, s.tilt_y) } else { 0.0 };
    let mut w = lerpf(sane(p.size_min_mm, 0.1, 12.0, 0.3), sane(p.size_max_mm, 0.1, 12.0, 0.5), pr);
    w *= fmla(ts, tl, 1.0);
    let r = mm_to_px(w, dpi) * 0.5;
    *radius_px = if r < 0.5 { 0.5 } else { r };
    let mut o = lerpf(sane(p.opacity_min, 0.0, 1.0, 0.5), sane(p.opacity_max, 0.0, 1.0, 1.0), pr);
    o *= fmla(-to, tl, 1.0);
    // Below the deadzone the pen is touching but does not mark.
    if s.pressure < floor_ {
        o = 0.0;
    }
    *opacity = clampf(o, 0.0, 1.0);
    let _ = t;
}
/// Largest radius any sample of this tool, drawn with tip variant `tip`, with these params can produce (for bbox
/// padding).
pub fn brush_max_radius(t: ToolKind, tip: u8, p: &ToolParams, dpi: f32) -> f32 {
    // (a cell stroke fills the whole cell its point is in, wherever in the cell the point lies: its far corner is
    // at most the cell's diagonal away, under 1.5 of its side)
    if brush_cells(t, tip) {
        return (1.5 * brush_cell_pitch(p, dpi)).max(0.5);
    }
    let mut w = sane(p.size_min_mm, 0.1, 12.0, 0.3).max(sane(p.size_max_mm, 0.1, 12.0, 0.5));
    w *= 1.0 + sane(p.tilt_size, 0.0, 4.0, 0.0);
    // + 30%: graphite edges follow the paper tooth slightly past the nominal radius. Charcoal
    // reaches further: a rougher edge, and loose specks beyond it.
    let grain = sane(p.grain, 0.0, 1.0, 0.0);
    let k = if t == TOOL_CHARCOAL { 1.0 + (0.5f32 * 0.95 * grain).max(0.40) } else { fmla(0.3f32, grain, 1.0) };
    let mut r = fmla(mm_to_px(w, dpi) * 0.5, k, if t == TOOL_CHARCOAL { 1.0 } else { 0.0 });
    // (a pool spreads past the line: stamp_as grows its dabs by up to pool_grow)
    if brush_pools(t, tip) {
        r *= 1.0 + pool_grow(t, tip);
    }
    // (a Spray blot lands up to 0.9 of the cloud's radius out and reaches 0.27 of it past that: stamp_spray)
    if t == TOOL_SPRAY {
        r *= spray_reach(tip);
    }
    if r < 0.5 {
        0.5
    } else {
        r
    }
}

// Default lean for a pen held nearly upright: toward the bottom right, the way a right hand
// holds a calligraphy pen (toward the bottom left in tip TIP_CALLIGRAPHY_LEANS_LEFT, a stroke turned a
// quarter or mirrored). As twice-the-edge-angle: the edge is at 90 degrees to the lean.
// Returns (cos, sin) of that angle (the C's c2 and s2 out-parameters).
fn nib_target(p: &ToolParams, tip: u8, tx: f32, ty: f32) -> (f32, f32) {
    // Lean direction on the page: the pen's top, projected (screen frame, y down).
    let lx = (sane(tx, -89.0, 89.0, 0.0) * PI / 180.0).tan();
    let ly = (sane(ty, -89.0, 89.0, 0.0) * PI / 180.0).tan();
    let w = brush_tilt(p, tx, ty); // 0 = too upright to trust the lean
    // lean 45 deg down-right -> edge at -45 deg -> 2x = -90 (down-left: edge at 45 deg -> 2x = 90)
    let def2 = if tip == TIP_CALLIGRAPHY_LEANS_LEFT { 0.5 * PI } else { -0.5 * PI };
    let mut a2 = def2;
    if w > 0.0 && (lx != 0.0 || ly != 0.0) {
        // Edge angle = lean + 90 deg, so twice it = 2 * lean + 180 deg.
        let lean2 = fmla(2.0f32, ly.atan2(lx), PI);
        let mut d = lean2 - def2;
        while d > PI {
            d -= 2.0 * PI;
        }
        while d <= -PI {
            d += 2.0 * PI;
        }
        a2 = fmla(w, d, def2); // along the shorter way round, so the blend never jumps
    }
    (a2.cos(), a2.sin())
}
/// Calligraphy: a tilt (degrees, as a pen sample holds it) whose nib target is the orientation (c2, s2)
/// (twice the edge angle, as BrushState.nib_c and nib_s), leaning far enough that the lean is trusted
/// whole (brush_tilt 1). The exact-area lasso starts a cut piece of a broad-edge stroke with it, so the
/// piece's nib starts where the stroke's smoothed nib was.
pub fn brush_tilt_for_nib(p: &ToolParams, c2: f32, s2: f32) -> (f32, f32) {
    let hi = sane(p.tilt_max_deg, 5.0, 90.0, 70.0).max(sane(p.tilt_min_deg, 0.0, 85.0, 30.0) + 1.0);
    let lean_deg = (hi + 1.0).min(88.0);
    let l = (lean_deg * PI / 180.0).tan();
    let th = 0.5 * (s2.atan2(c2) - PI);
    let (lx, ly) = (l * th.cos(), l * th.sin());
    (lx.atan() * 180.0 / PI, ly.atan() * 180.0 / PI)
}
/// Calligraphy: the nib's pen angle for a pen tilted (tilt_x, tilt_y), in degrees above the
/// horizontal (45 = the edge rises to the right at 45 degrees). The broad edge sits at 90
/// degrees to the pen's lean; a pen held nearly upright gets the default 45 (leaning bottom right).
pub fn brush_nib_angle(p: &ToolParams, tilt_x: f32, tilt_y: f32) -> f32 {
    let (c2, s2) = nib_target(p, TIP_FIRST, tilt_x, tilt_y);
    // Screen angle of the edge (y down) -> pen angle above the horizontal, in 0..180.
    let mut deg = -0.5 * s2.atan2(c2) * 180.0 / PI;
    while deg < 0.0 {
        deg += 180.0;
    }
    while deg >= 180.0 {
        deg -= 180.0;
    }
    deg
}

// ---- Ink edges: Smooth or Solid (2.3, #320) ----
//
// Smooth draws every stroke as this file always has: an anti-aliased rim, and the gray the pressure gives.
// Solid draws the strokes of the solid pens (brush_ink_solid: the opaque, untextured pens in a black or dark gray
// ink) in pure black with hard edges: a pixel such a stroke darkens by SOLID_STEP or more, against the value it
// had before the stroke, becomes 0, and every other pixel keeps its value. The stroke's Smooth deposit is worked
// out as ever, in a shadow of the pixels it touches (SolidShadow), and only the threshold reaches the canvas, so
// a stroke drawn live, sample by sample, and the same stroke replayed give the same pixels. The setting is read
// where a brush begins (brush_begin, stroke_brush_begin), so every drawing on screen follows it; exports draw
// inside ink_edges_as(InkEdges::Smooth, ..).

/// The two ways the solid pens draw (settings.ini `ink_edges`, by NAMES).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InkEdges {
    /// soft gray edges, as every version before 2.3 drew
    #[default]
    Smooth = 0,
    /// the solid pens in pure black, hard edged
    Solid = 1,
}
impl InkEdges {
    /// settings.ini's values, by index (absent at "solid", Settings' default since #329).
    pub const NAMES: [&'static str; 2] = ["smooth", "solid"];
    /// The setting at index i (Settings.ink_edges); any other index is Smooth.
    pub fn from_index(i: i32) -> InkEdges {
        if i == 1 {
            InkEdges::Solid
        } else {
            InkEdges::Smooth
        }
    }
    pub fn name(self) -> &'static str {
        InkEdges::NAMES[self as usize]
    }
}

thread_local! {
    // (each thread has its own, Smooth until set: the app's one thread, its forked children with it, and each
    // test's thread. app_init sets it from settings.ini, where Solid is the default (#329), before the first screen
    // is drawn and before any background job is forked, in the app and in the headless runner alike; the children
    // forked later (bgjob's, the share server's) start with the main thread's, and the sandbox's workers, a fresh
    // exec, draw no ink. A test or a golden that draws without settings draws at Smooth, as it always has.)
    static INK_EDGES: std::cell::Cell<InkEdges> = const { std::cell::Cell::new(InkEdges::Smooth) };
}
/// The Ink edges setting the brushes begun on this thread follow.
pub fn ink_edges() -> InkEdges {
    INK_EDGES.with(|c| c.get())
}
/// Sets it (app_init from settings.ini, and Settings > Pen > Ink edges).
pub fn ink_edges_set(e: InkEdges) {
    INK_EDGES.with(|c| c.set(e));
}
/// The setting while it lives, the one before it given back as it drops (a panic unwinding included).
pub struct InkEdgesScope(InkEdges);
impl InkEdgesScope {
    pub fn new(e: InkEdges) -> InkEdgesScope {
        let was = ink_edges();
        ink_edges_set(e);
        InkEdgesScope(was)
    }
}
impl Drop for InkEdgesScope {
    fn drop(&mut self) {
        ink_edges_set(self.0);
    }
}
/// f run with the setting at e, then the setting as it was (Gray ink left as it is: ink_look_as sets both).
pub fn ink_edges_as<R>(e: InkEdges, f: impl FnOnce() -> R) -> R {
    let _scope = InkEdgesScope::new(e);
    f()
}

// ---- Gray ink: Dots or Smooth (2.4, #418) ----
//
// Smooth draws the gray strokes (every stroke the per-stroke gate takes that is not a solid pen's: brush_ink_dots) as
// this file always has, in grays, which the live frames show as dots while the pen is down and the pause's settle
// then sends again in grays. Dots draws them in black dots on the page itself: a pixel such a stroke reaches becomes 0
// once the value Smooth would give it is at or below that pixel's threshold in the stroke's ordered dither (dots_black:
// one of DOTS_SCREENS, fixed to the page's pixels, the stroke's own by its seed: dots_screen), and
// keeps its value otherwise. It is Ink edges' Solid rule with a threshold per pixel in place of SOLID_STEP, the
// stroke's Smooth values kept in the same shadow (SolidShadow), so a stroke drawn live, replayed, in tiles, in
// compaction's pieces or pasted gives the same pixels; the live frames then put the page's own pixels on the panel and
// the settle finds nothing to send. Read where a brush begins, as Ink edges is; exports draw inside
// ink_look_as(InkLook::SMOOTH, ..).

/// The two ways the gray strokes draw (settings.ini `gray_ink`, by NAMES).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GrayInk {
    /// in grays, as every version before 2.4 drew
    #[default]
    Smooth = 0,
    /// in black dots of an ordered dither (each stroke its own of DOTS_SCREENS), with no second pass after the pen lifts
    Dots = 1,
}
impl GrayInk {
    /// settings.ini's values, by index (absent at "dots", Settings' default since #418).
    pub const NAMES: [&'static str; 2] = ["smooth", "dots"];
    /// The setting at index i (Settings.gray_ink); any other index is Smooth.
    pub fn from_index(i: i32) -> GrayInk {
        if i == 1 {
            GrayInk::Dots
        } else {
            GrayInk::Smooth
        }
    }
    pub fn name(self) -> &'static str {
        GrayInk::NAMES[self as usize]
    }
}

thread_local! {
    // (as INK_EDGES: Smooth until app_init sets it from settings.ini, where Dots is the default (#418), so a test or a
    // golden that draws without settings draws at Smooth, as it always has)
    static GRAY_INK: std::cell::Cell<GrayInk> = const { std::cell::Cell::new(GrayInk::Smooth) };
}
/// The Gray ink setting the brushes begun on this thread follow.
pub fn gray_ink() -> GrayInk {
    GRAY_INK.with(|c| c.get())
}
/// Sets it (app_init from settings.ini, and Settings > Pen > Gray ink).
pub fn gray_ink_set(g: GrayInk) {
    GRAY_INK.with(|c| c.set(g));
}
/// The setting while it lives, the one before it given back as it drops (a panic unwinding included).
pub struct GrayInkScope(GrayInk);
impl GrayInkScope {
    pub fn new(g: GrayInk) -> GrayInkScope {
        let was = gray_ink();
        gray_ink_set(g);
        GrayInkScope(was)
    }
}
impl Drop for GrayInkScope {
    fn drop(&mut self) {
        gray_ink_set(self.0);
    }
}
/// f run with the setting at g, then the setting as it was (Ink edges left as it is).
pub fn gray_ink_as<R>(g: GrayInk, f: impl FnOnce() -> R) -> R {
    let _scope = GrayInkScope::new(g);
    f()
}

/// Both ink settings together: how a page is drawn on this thread now. Pictures of a page are kept under the
/// fingerprint of the look they were drawn with (page.rs page_render_fingerprint_look).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InkLook {
    pub edges: InkEdges,
    pub gray: GrayInk,
}
impl InkLook {
    /// Every stroke in grays, as before 2.3: what exports, template pictures and the PDF cache draw with.
    pub const SMOOTH: InkLook = InkLook { edges: InkEdges::Smooth, gray: GrayInk::Smooth };
}
/// The look the brushes begun on this thread follow.
pub fn ink_look() -> InkLook {
    InkLook { edges: ink_edges(), gray: gray_ink() }
}
/// Both settings while it lives, the ones before it given back as it drops.
pub struct InkLookScope {
    _edges: InkEdgesScope,
    _gray: GrayInkScope,
}
impl InkLookScope {
    pub fn new(l: InkLook) -> InkLookScope {
        InkLookScope { _edges: InkEdgesScope::new(l.edges), _gray: GrayInkScope::new(l.gray) }
    }
}
/// f run with both settings at l, then as they were: exports draw so with InkLook::SMOOTH.
pub fn ink_look_as<R>(l: InkLook, f: impl FnOnce() -> R) -> R {
    let _scope = InkLookScope::new(l);
    f()
}
/// Whether some ink is drawn black or not at all now (Ink edges at Solid, Gray ink at Dots): then the pause's settle
/// is judged against what the panel shows (editor.rs settle_solid), a scaled view keeps a black pixel of the page black
/// (editor.rs solid_edges), and an erase stroke restores a black pixel whole or not at all (put_px).
pub fn ink_black_or_none() -> bool {
    ink_edges() == InkEdges::Solid || gray_ink() == GrayInk::Dots
}

/// Ink edges at Solid: a pixel a solid stroke darkens by this much or more (out of 255, against the pixel's value
/// before the stroke) becomes 0; any other pixel keeps its value.
pub const SOLID_STEP: i32 = 16;
/// The lightest a solid stroke's darkest ink may be (out of 255) and still be drawn Solid: black or a dark gray.
pub const SOLID_INK_DARKEST: f32 = 64.0;
/// The most grain (Pen feel's Grain) a pen may have and still be drawn Solid: the marker's own, whose tooth changes no
/// pixel a solid stroke draws. A pen given more is a textured one.
pub const SOLID_GRAIN_MOST: f32 = 0.15;

/// Which ink setting the per-stroke gate is asked for (brush_ink_ruled): Ink edges' Solid or Gray ink's Dots.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InkRule {
    Solid,
    Dots,
}

/// The per-stroke gate of both ink settings, its exclusions written here alone (2.4, #418): whether a stroke of tool
/// t, tip variant `tip` and colour byte (a stroke's ext[0]) may be drawn other than Smooth draws it, Solid
/// (InkRule::Solid, brush_ink_solid) or in dots (InkRule::Dots, brush_ink_dots). It leaves to Smooth, under every
/// setting:
/// - under both: the eraser, a tool this build does not know, a colour of a palette, and pixel art's cells (brush_cells:
///   the ballpoint's TIP_BALLPOINT_CELLS, issue #406, exact grays by design; their white runs are erase strokes, the
///   eraser's already);
/// - under Dots: ink feel (brush_ink_feel), the Ink pen's wet tip and the Spray, every pattern (the owner's ruling of
///   2026-12-07, "dot feel on everything that's not ink feel"). Ink edges keeps its own rule for them, as before: the
///   wet Ink pen is Solid at the defaults, the Spray never.
/// Every other stroke the Solid rule does not take is Dots's: the highlighter (every tip) and the Shader among them
/// (the owner's rulings of 2026-12-07). The marker, either tip (real ink's, issue #388, a solid line since the owner's
/// pick of 2026-12-08, and the first), is a solid pen, which follows Ink edges alone: dots only when turned down to a
/// light gray or given grain or Tilt lightens. docs/DESIGN.md, Gray ink, lists them.
pub fn brush_ink_ruled(t: ToolKind, tip: u8, colour: u8, rule: InkRule) -> bool {
    if t == TOOL_ERASER || (t.0 as u32) >= TOOL_COUNT as u32 || colour != 0 {
        return false;
    }
    // (pixel art's cells, issue #406, brush_cells: the one place either setting leaves them out)
    if brush_cells(t, tip) {
        return false;
    }
    rule == InkRule::Solid || !brush_ink_feel(t, tip)
}

/// Ink feel, which Gray ink's Dots leaves as Smooth draws it (brush_ink_ruled; the owner's ruling of 2026-12-07, "dot
/// feel on everything that's not ink feel"): the Ink pen's wet tip (TIP_INK_PEN_WET, issue #388: a pen of ink, Solid at
/// the defaults) and the Spray, every pattern (its blots its own dots already). Not the marker: its real-ink tip is a
/// solid pen as its first tip is (brush_ink_solid), Solid or Smooth by Ink edges, never dots at its darkness.
/// In page files: the fineliner's variant 2 (TIP_FINELINER_INK_WET) and the marker's variants 2 to 6 (TIP_MARKER_SPRAY
/// + pattern), which the reader gives back as these. (brush_pools, which says what pools, is another question and stays
/// as it is.)
pub fn brush_ink_feel(t: ToolKind, v: u8) -> bool {
    (t == TOOL_INK_PEN && v == TIP_INK_PEN_WET) || t == TOOL_SPRAY
}

/// The rule, written once: whether a stroke of tool t, tip variant `tip`, settings p and colour byte (a stroke's
/// ext[0]) is drawn Solid when Ink edges is Solid. A stroke the gate takes (brush_ink_ruled), of an opaque,
/// untextured pen (not the pencils' or charcoal's graphite, no more grain than SOLID_GRAIN_MOST, no shading by tilt),
/// and a darkest ink of black or a dark gray: at the defaults the ballpoint, fineliner, ink pen, fountain pen, marker
/// and calligraphy pen, never the pencils, charcoal, the highlighter or the eraser, nor a pen whose darkness was turned
/// down to a light gray or that was given grain or Tilt lightens.
pub fn brush_ink_solid(t: ToolKind, tip: u8, p: &ToolParams, colour: u8) -> bool {
    if !brush_ink_ruled(t, tip, colour, InkRule::Solid) {
        return false;
    }
    // (pixel art's cells, issue #406, never reach here: the gate leaves them out, as a dark cell, 51 or darker, would
    // pass the rule below and turn black)
    let lk = look_of(t, tip);
    // (the Spray's dots are its grays: never Solid, which would make them black; nor the Shader's wash, a light gray
    // by design, issue #400, however dark Pen feel makes it: Gray ink's alone)
    if lk.stipple || lk.wash {
        return false;
    }
    let dark = sane(p.opacity_min, 0.0, 1.0, 0.5).max(sane(p.opacity_max, 0.0, 1.0, 1.0));
    let untextured = sane(p.grain, 0.0, 1.0, 0.0) <= SOLID_GRAIN_MOST && sane(p.tilt_opacity, 0.0, 1.0, 0.0) <= 0.0;
    !lk.graphite && untextured && 255.0 - (255.0 - lk.ink as f32) * dark <= SOLID_INK_DARKEST
}

/// Gray ink's rule (2.4, #418): whether such a stroke is drawn in dots when Gray ink is Dots. Every stroke the gate
/// takes for Dots that the Solid rule does not: the pencils, charcoal, the highlighter (every tip), the Shader, and a
/// pen turned down to a light gray or given grain or Tilt lightens; never ink feel
/// (brush_ink_feel). A solid pen's stroke follows Ink edges alone, Smooth or Solid.
pub fn brush_ink_dots(t: ToolKind, tip: u8, p: &ToolParams, colour: u8) -> bool {
    brush_ink_ruled(t, tip, colour, InkRule::Dots) && !brush_ink_solid(t, tip, p, colour)
}

/// The page's 8x8 ordered dither (the Spray's halftone and the Shader's wash levels; Gray ink's first screen): entry
/// y * 8 + x for page pixel (x mod 8, y mod 8). page.rs OPACITY_DITHER is the same table.
const HALFTONE: [u8; 64] = [
    0, 32, 8, 40, 2, 34, 10, 42, 48, 16, 56, 24, 50, 18, 58, 26, 12, 44, 4, 36, 14, 46, 6, 38, 60, 28, 52, 20, 62, 30, 54, 22, 3, 35, 11, 43, 1, 33, 9,
    41, 51, 19, 59, 27, 49, 17, 57, 25, 15, 47, 7, 39, 13, 45, 5, 37, 63, 31, 55, 23, 61, 29, 53, 21,
];

// Gray ink's screens (2.4, #418; the owner's ruling of 2026-12-07, "let overlaps build up darker"). With one screen for
// the page, a second stroke of a gray over the first meets the same threshold at each pixel and adds no dot, where
// Smooth darkens. So each dotted stroke takes one of DOTS_SCREENS_N screens (dots_screen), each an 8x8 ordered dither
// made as HALFTONE is: a pixel's entry has six bits, each the parity of some of the bits of (x mod 8, y mod 8)
// (DOTS_SCREEN_FORMS; HALFTONE's are x0^y0, y0, x1^y1, y1, x2^y2, y2, most significant first), so every entry 0 to 63
// comes once in each 8x8 tile and a stroke alone has the share of black pixels it had. The screens were chosen so that
// any two of them are independent in their upper three bits: in a tile, the 64 pixels give the 64 pairs (one screen's
// entry / 8, the other's / 8) once each. Then two strokes of a gray s on two screens leave 1 - (1 - s)^2 of the pixels
// black where they cross, Smooth's composite, exactly where 64 s is a multiple of 8 and within 0.06 of it at every
// other level, and each screen stays a dispersed dither (HALFTONE's own first; seven in all, as far as such a set goes
// before its screens turn into stripes). Two strokes on the same screen (one pair in seven) cross as one did before.
const DOTS_SCREENS_N: usize = 7;
/// Each screen's six forms, most significant first: bit i of a form takes bit i of p = x0 | x1 << 1 | x2 << 2 |
/// y0 << 3 | y1 << 4 | y2 << 5 for page pixel (x, y), and the entry's bit is the parity of those bits.
const DOTS_SCREEN_FORMS: [[u8; 6]; DOTS_SCREENS_N] = [
    [9, 8, 18, 16, 36, 32], // HALFTONE
    [15, 3, 36, 1, 4, 16],
    [57, 10, 21, 24, 1, 2],
    [41, 11, 23, 19, 1, 2],
    [13, 20, 35, 23, 1, 4],
    [45, 17, 7, 9, 18, 1],
    [47, 14, 16, 3, 22, 1],
];
const fn dots_screen_table(forms: [u8; 6]) -> [u8; 64] {
    let mut t = [0u8; 64];
    let mut i = 0;
    while i < 64 {
        let (x, y) = (i & 7, i >> 3);
        let p = (x | (y << 3)) as u8;
        let mut b = 0u8;
        let mut k = 0;
        while k < 6 {
            b = (b << 1) | ((forms[k] & p).count_ones() as u8 & 1);
            k += 1;
        }
        t[i] = b;
        i += 1;
    }
    t
}
/// The screens, entry y * 8 + x for page pixel (x mod 8, y mod 8) as HALFTONE's (DOTS_SCREENS[0] is HALFTONE).
const DOTS_SCREENS: [[u8; 64]; DOTS_SCREENS_N] = {
    let mut s = [[0u8; 64]; DOTS_SCREENS_N];
    let mut k = 0;
    while k < DOTS_SCREENS_N {
        s[k] = dots_screen_table(DOTS_SCREEN_FORMS[k]);
        k += 1;
    }
    s
};
/// The screen a stroke's dots take (an index into DOTS_SCREENS): a hash of its seed alone, which the page file keeps
/// byte for byte and nothing changes when other strokes come or go (never its index). So it is the same screen live
/// and replayed, whole, in tiles, in compaction's pieces, read back from the file, after an undo, and in every piece the
/// exact-area lasso cuts it into (the pieces keep its seed: a piece left where it was keeps the stroke's dots, which a
/// screen from a piece's own first sample would not). Moved ink keeps its seed unless another stroke on the page has it;
/// pasted ink may get a fresh one: then it may take another screen, as it is drawn again there anyway. Strokes that share
/// a seed share a screen: the pieces of one stroke, and the ink of a link drawn before 2.0.0-beta.6.
pub fn dots_screen(seed: u32) -> u8 {
    (hash2(seed, 0x0418_D075) % DOTS_SCREENS_N as u32) as u8
}
/// Entry (x, y) of screen k (tests check strokes against it).
#[doc(hidden)]
pub fn dots_screen_entry(k: u8, x: i32, y: i32) -> u8 {
    DOTS_SCREENS[k as usize % DOTS_SCREENS_N][((y & 7) * 8 + (x & 7)) as usize]
}
/// The number of screens.
#[doc(hidden)]
pub const fn dots_screens() -> usize {
    DOTS_SCREENS_N
}

/// Gray ink at Dots (#418): whether a pixel that was `was` before the stroke, whose Smooth value is now `sm`, is black.
/// It is once sm is at or below the share (b + 0.5) / 64 of was, b the stroke's screen's entry at (x, y)
/// (DOTS_SCREENS, in whole numbers: sm x 128 <= (2b + 1) x was). Over white the share of black pixels is the share of
/// the way Smooth went toward black; over a gray (a ruled line, a picture) the share of the way from that gray, so a
/// stroke darkens a line no more than Smooth would. A pixel the stroke leaves as it was is never black (128 > 2b + 1
/// for every entry).
#[inline(always)]
fn dots_black(was: u8, sm: u8, x: i32, y: i32, screen: &[u8; 64]) -> bool {
    let b = screen[((y & 7) * 8 + (x & 7)) as usize] as u32;
    sm as u32 * 128 <= (2 * b + 1) * was as u32
}

// A solid stroke's shadow: its Smooth values over the pixels it has touched, in tiles of SHADOW_TILE square
// copied from the canvas as the stroke first reaches them (the pixel before the stroke, then what Smooth would
// have made of it so far).
const SHADOW_SHIFT: i32 = 6;
const SHADOW_TILE: i32 = 1 << SHADOW_SHIFT;
#[derive(Clone, Default)]
pub struct SolidShadow {
    /// tile key -> its index in tiles
    index: std::collections::HashMap<u32, usize>,
    tiles: Vec<Box<[u8; (SHADOW_TILE * SHADOW_TILE) as usize]>>,
    /// the last tile reached: its key + 1 (0 none) and index
    last: (u32, usize),
    /// a stroke drawn a pass at a time (the highlighter's, PASS_*): a word for each pixel of each tile, beside
    /// `tiles`; none for any other stroke
    pass: Vec<Box<[u32; (SHADOW_TILE * SHADOW_TILE) as usize]>>,
}
impl std::fmt::Debug for SolidShadow {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "SolidShadow({} tiles)", self.tiles.len())
    }
}
impl SolidShadow {
    // The shadow's pixel (x, y), a pixel of c inside its clip.
    #[inline(always)]
    fn px(&mut self, c: &Canvas, x: i32, y: i32) -> &mut u8 {
        let key = ((y >> SHADOW_SHIFT) as u32) << 16 | ((x >> SHADOW_SHIFT) as u32 & 0xFFFF);
        let slot = if self.last.0 == key + 1 {
            self.last.1
        } else {
            let n = self.tiles.len();
            let slot = *self.index.entry(key).or_insert(n);
            if slot == n {
                let mut t = Box::new([255u8; (SHADOW_TILE * SHADOW_TILE) as usize]);
                let (tx, ty) = ((x >> SHADOW_SHIFT) << SHADOW_SHIFT, (y >> SHADOW_SHIFT) << SHADOW_SHIFT);
                let (x0, x1) = (tx.max(0), (tx + SHADOW_TILE).min(c.w));
                for yy in 0..SHADOW_TILE {
                    let py = ty + yy;
                    if py < 0 || py >= c.h || x0 >= x1 {
                        continue;
                    }
                    let at = (py * c.stride + x0) as usize;
                    let to = (yy * SHADOW_TILE + (x0 - tx)) as usize;
                    t[to..to + (x1 - x0) as usize].copy_from_slice(&c.px[at..at + (x1 - x0) as usize]);
                }
                self.tiles.push(t);
            }
            self.last = (key + 1, slot);
            slot
        };
        &mut self.tiles[slot][(((y & (SHADOW_TILE - 1)) << SHADOW_SHIFT) | (x & (SHADOW_TILE - 1))) as usize]
    }
    // The shadow's pixel (x, y) for dab k of leg `leg` of a stroke drawn a pass at a time (PASS_*): px's, the pixel
    // before the stroke when the stroke first reaches it, and that again as a later pass begins over it, so each pass
    // composes from the pixel before the stroke and none over another.
    #[inline(always)]
    fn pass_px(&mut self, c: &Canvas, x: i32, y: i32, k: u32, leg: u8) -> &mut u8 {
        let _ = self.px(c, x, y);
        let slot = self.last.1;
        while self.pass.len() <= slot {
            self.pass.push(Box::new([0u32; (SHADOW_TILE * SHADOW_TILE) as usize]));
        }
        let at = (((y & (SHADOW_TILE - 1)) << SHADOW_SHIFT) | (x & (SHADOW_TILE - 1))) as usize;
        let k = k & PASS_DAB;
        let (sm, word) = (&mut self.tiles[slot][at], &mut self.pass[slot][at]);
        let me = (leg as u32) << 16 | PASS_REACHED | k;
        if *word & PASS_REACHED == 0 {
            *word = (*sm as u32) << 24 | me;
        } else {
            let later = (*word >> 16) as u8 != leg || k.wrapping_sub(*word & PASS_DAB) & PASS_DAB > PASS_GAP;
            if later {
                *sm = (*word >> 24) as u8;
            }
            *word = (*word & 0xFF00_0000) | me;
        }
        sm
    }
}

/// Incremental renderer. Live drawing and re-rendering both go through brush_add so the
/// results are pixel-identical. Ink color is fixed per tool (pencil graphite ~40,
/// mech ~30, ballpoint ~10).
#[derive(Clone, Debug, Default)]
pub struct BrushState {
    pub tool: ToolKind,
    pub params: ToolParams,
    pub seed: u32,
    pub dpi: f32,
    pub have_prev: bool,
    pub prev: PenSample,
    /// distance carried to the next dab
    pub carry: f32,
    pub dab_index: u32,
    /// calligraphy: smoothed nib orientation as (cos, sin) of twice the edge angle, so an edge
    /// and its reverse are the same orientation
    pub nib_init: bool,
    pub nib_c: f32,
    pub nib_s: f32,
    /// Erase mode (brush_set_erase): the dabs restore the paper instead of depositing ink.
    pub erase: bool,
    /// erase mode: a dab has lightened a pixel of the canvas drawn on so far.
    /// That canvas only: over ink the page's darker lines hide, an erase
    /// stroke can leave the page as it was and still change the ink layer,
    /// so whether a stroke may be left out is page_droppable's to say
    pub restored: bool,
    /// the paper under the canvas, one byte per pixel; None = white. Shared with whoever made it
    /// (the C's pointer into its caller's buffer): PORTING.md, Ownership.
    pub paper: Option<std::rc::Rc<Vec<u8>>>,
    /// the canvas pixel that paper[0] lies under
    pub paper_x0: i32,
    pub paper_y0: i32,
    pub paper_stride: i32,
    /// Dry (set by hand after begin): brush_add draws nothing and touches no pixel (the canvas may
    /// have none), but returns the rect each dab would draw into, clipped as ever, and the brush
    /// moves on exactly as when it draws. page_droppable measures strokes so.
    pub dry: bool,
    /// the tip variant (below): brush_begin sets the tool's current one,
    /// stroke_brush_begin the one its stroke was drawn with
    pub tip: u8,
    /// Set by hand after begin: the dabs draw only the pixels of the mask's marked tiles (inside the
    /// clip as ever), each as without it, and the brush moves on exactly as when it draws them all.
    /// page_render_tiles draws so. None = every pixel.
    pub mask: Option<std::rc::Rc<TileMask>>,
    /// Set by hand after begin, with `dry`: each dab's sample, radius and calligraphy nib (nib_c, nib_s
    /// after the dab) are pushed here (the exact-area lasso cuts a stroke at its own dabs, lasso.rs
    /// stroke_dabs). None = nothing kept (every draw).
    pub dab_log: Option<Vec<(PenSample, f32, f32, f32)>>,
    /// Ink edges at Solid and a solid pen's stroke (brush_ink_solid): set by brush_begin and stroke_brush_begin;
    /// on an erase brush (brush_set_erase), Ink edges at Solid or Gray ink at Dots: a black pixel is restored whole
    /// (put_px).
    pub solid: bool,
    /// Gray ink at Dots and a gray stroke (brush_ink_dots, 2.4, #418): set by brush_begin and stroke_brush_begin, never
    /// with `solid`; its pixels go black by its screen's dither (dots_black) and keep their value otherwise.
    pub dots: bool,
    /// the screen its dots take (DOTS_SCREENS): dots_screen of the seed, set by brush_begin, whether the brush draws in
    /// dots or not
    pub screen: u8,
    /// a solid or dotted stroke's Smooth values over the pixels it touched (made as it first draws); for the Shader's
    /// wash (stamp_wash), those pixels as they were before the stroke, only read
    pub shadow: Option<Box<SolidShadow>>,
    /// Real ink (brush_pools): the pool a dab adds, 0..1 (stamp_as grows and darkens the dab by it); how long the
    /// pen has stood within POOL_STILL_R of (pool_x, pool_y) and when the next still dab is due, in whole
    /// milliseconds (exact however long the pen stands); the last dab's radius.
    pub pool_k: f32,
    pub dwell_ms: u64,
    pub still_due: u64,
    pub pool_x: f32,
    pub pool_y: f32,
    pub last_r: f32,
    /// the Spray: blots owed (a fraction carried to the next sample), and the way the path last went (Flecks)
    pub spray_owed: f32,
    pub spray_dir: (f32, f32),
    /// A still pen (brush_add, every pen but the pooling ones and the Spray: DWELL_*): where the pen came to stand,
    /// how far its samples have wandered within dwell_r of it since, whether dabs were held back there, and the last
    /// dab laid (where the way starts again once the pen moves on).
    pub dwell_x: f32,
    pub dwell_y: f32,
    pub dwell_walk: f32,
    pub dwell_held: bool,
    pub dwell_dab: PenSample,
    /// A stroke drawn a pass at a time (brush_one_pass, PASS_*): its leg, counted up each time the way turns back on
    /// itself, the last point at least PASS_STEP from the one before (where the way was last measured), and a point
    /// trailing half a dab's radius behind it (the way it was going).
    pub pass_leg: u8,
    pub pass_q: (f32, f32),
    pub pass_t: (f32, f32),
}

/// Tip variants (a stroke's ext[2], low 4 bits; docs/FORMAT.md): 0 is a tool's first tip, the one
/// every version drew it with before variants existed. A tool's tip changes only by a new variant,
/// recorded on the strokes drawn with it, so a page already written keeps its look.
pub const TIP_FIRST: u8 = 0;
/// the highlighter's fixed vertical edge (1.2.0; its first tip is round)
pub const TIP_HIGHLIGHTER_VERTICAL: u8 = 1;
/// the fineliner's variant 1 (2.3.0-beta.2): an Ink pen stroke, as page files hold it. Its tip is
/// the fineliner's first, round, so a version that does not know it draws it the same. It lives in
/// page files only: the reader makes such a stroke the Ink pen's (tool TOOL_INK_PEN, tip 0) and the
/// writer gives it back, so no stroke in memory has it (brush_tip_known leaves it out).
pub const TIP_FINELINER_INK: u8 = 1;
/// The tips a turned or flipped lasso selection gives a stroke whose tip has a direction (2.4, issue #375),
/// so that it draws as the stroke turned: no pen draws them. The highlighter's fixed edge laid flat (its
/// vertical one turned a quarter).
pub const TIP_HIGHLIGHTER_HORIZONTAL: u8 = 2;
/// The fountain pen's italic nib, at 40 degrees in its first tip (the page's frame, y down): turned a quarter
/// (130 degrees), mirrored (140) and mirrored and turned (50). The four are what the eight turns and flips of a
/// square make of 40 degrees; a variant's bit 0 says the axes were swapped, bit 1 that it was mirrored
/// (brush_tip_turned).
pub const TIP_FOUNTAIN_TURNED: u8 = 1;
pub const TIP_FOUNTAIN_MIRRORED: u8 = 2;
pub const TIP_FOUNTAIN_MIRRORED_TURNED: u8 = 3;
/// The calligraphy pen whose pen held upright leans toward the bottom left (its first tip: the bottom right),
/// so its broad edge rises to the right at 45 degrees where the first tip's falls: the first tip turned a
/// quarter or mirrored. The lean the pen's tilt gives is the stroke's own (its points' tilt turns with them).
pub const TIP_CALLIGRAPHY_LEANS_LEFT: u8 = 1;
/// Real ink (2.4, issue #388): the marker's solid line (the owner's pick of 2026-12-08, "A, the solid line": 2.3's
/// marker, look_of, Solid where Ink edges says Solid), pooling a little where it stands still and a little wider where
/// the hand slows, the slight pool bounded (MARKER_POOL_*), and no more dabs from a still pen's wandering samples
/// (DWELL_*); the Ink pen's line pooling where it starts, stops and pauses; and both with smoother tails. The tip this
/// version gives new marker and Ink pen strokes (brush_tip_current). Test builds drew the marker's as a stippled gray
/// body pooling to near black, then as a dark core in a haze; its strokes draw as the solid line since (the owner's
/// ruling of 2026-12-08, "Reuse the 2.4 type"), and a version before 2.4 draws them with its current marker tip,
/// variant 0, the same line without the pool. An Ink pen stroke in memory
/// has it as its own variant 1; a page file holds that as the fineliner's TIP_FINELINER_INK_WET (store.rs), so the
/// reader and writer trade the two as they do TIP_FINELINER_INK.
pub const TIP_MARKER_INK: u8 = 1;
pub const TIP_INK_PEN_WET: u8 = 1;
/// A Spray stroke as page files hold it: the marker's variant 2 (store.rs maps it to TOOL_SPRAY, tip 0, and
/// back). A version that does not know it draws the stroke with its marker tip.
pub const TIP_MARKER_SPRAY: u8 = 2;
/// The Spray's patterns (issue #389), its tip variants in memory: the blot each of its sprays lays. A page file holds
/// a Spray stroke of pattern v as the marker's variant TIP_MARKER_SPRAY + v (store.rs), so 2 to 6.
pub const TIP_SPRAY_BLOTS: u8 = 0;
pub const TIP_SPRAY_MIST: u8 = 1;
pub const TIP_SPRAY_SPLATTER: u8 = 2;
pub const TIP_SPRAY_RINGS: u8 = 3;
pub const TIP_SPRAY_FLECKS: u8 = 4;
pub const SPRAY_PATTERNS: u8 = 5;
/// Their names in settings.ini (spray_pattern=), in order.
pub const SPRAY_PATTERN_NAMES: [&str; SPRAY_PATTERNS as usize] = ["blots", "mist", "splatter", "rings", "flecks"];
/// The pattern new Spray strokes take (settings.ini's spray_pattern; the Spray's hold sheet sets it), Mist until set.
static SPRAY_PATTERN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(TIP_SPRAY_MIST);
pub fn brush_spray_pattern() -> u8 {
    SPRAY_PATTERN.load(std::sync::atomic::Ordering::Relaxed)
}
/// Sets it (a pattern this version does not have: Mist, the default).
pub fn brush_spray_pattern_set(v: u8) {
    let v = if v < SPRAY_PATTERNS { v } else { TIP_SPRAY_MIST };
    SPRAY_PATTERN.store(v, std::sync::atomic::Ordering::Relaxed);
}
/// The pattern's name, for the screens.
pub fn spray_pattern_name(v: u8) -> &'static str {
    match v {
        // TRANSLATORS: the Spray's patterns, under their swatches when its icon is held: soft round blots, a fine
        // haze, ink splats, hollow circles, short dashes along the stroke.
        TIP_SPRAY_MIST => c_("spray pattern", "Mist"),
        TIP_SPRAY_SPLATTER => c_("spray pattern", "Splatter"),
        TIP_SPRAY_RINGS => c_("spray pattern", "Rings"),
        TIP_SPRAY_FLECKS => c_("spray pattern", "Flecks"),
        _ => c_("spray pattern", "Blots"),
    }
}
/// An Ink pen stroke with TIP_INK_PEN_WET as page files hold it: the fineliner's variant 2. A version that
/// does not know it draws it with the fineliner's round tip, as it draws TIP_FINELINER_INK.
pub const TIP_FINELINER_INK_WET: u8 = 2;
/// A Shader stroke as page files hold it (2.4, issue #400): the highlighter's variant 3 (its 0 to 2 are the round tip
/// and the fixed edges). store.rs maps it to TOOL_SHADER, tip 0, and back, so no stroke in memory has it
/// (brush_tip_known leaves it out of the highlighter's). A version that does not know it draws the stroke with the
/// highlighter's current tip, the vertical edge.
pub const TIP_HIGHLIGHTER_SHADER: u8 = 3;
/// Pixel art's cell strokes (2.4, issue #406): the ballpoint's variant 1, which no pen draws; the pixel editor
/// (pixelart.rs pixel_group) writes them. A cell stroke fills whole square cells of the page's one grid, anchored at
/// the page's origin, whose side is its width (a whole number n of CELL_MM, 1 to CELL_STEPS_MAX), each the panel's
/// gray of its darkness (level = opacity x 15, the cell 255 - 17 x level, darker only, as all ink); its points are
/// cell centres, and the cells between two of them are walked (an 8-connected line of cells) and filled too. White
/// ink with this tip (an erase stroke of the ballpoint's texture) paints its cells 255, solid white on any paper (other
/// white ink gives the paper back). A version that does not know it draws the stroke with the ballpoint's round tip:
/// bars through the cell centres, the white ones giving the paper back.
pub const TIP_BALLPOINT_CELLS: u8 = 1;
/// The grid's step (mm): a cell's side is n of them, 1 to CELL_STEPS_MAX, so the cells of every size share the
/// page's grid lines (2.5 mm cells sit on 1.25 mm ones, 5 mm cells in Graph paper's squares).
pub const CELL_MM: f32 = 0.625;
/// The largest n: 19 x 0.625 = 11.875 mm, under the 12 mm every reader clamps a width to.
pub const CELL_STEPS_MAX: i32 = 19;
/// Whether tool t (a stroke's render tool) with tip variant `tip` draws cells.
#[inline]
pub fn brush_cells(t: ToolKind, tip: u8) -> bool {
    t == TOOL_BALLPOINT && tip == TIP_BALLPOINT_CELLS
}
/// A cell stroke's n: its width in whole steps of CELL_MM (the nearest, 1 to CELL_STEPS_MAX). A resize scales the
/// width in memory (lasso.rs lasso_scale_widths), so the nearest step is what it means.
pub fn brush_cell_steps(p: &ToolParams) -> i32 {
    ((sane(p.size_max_mm, 0.1, 12.0, 0.5) / CELL_MM).round() as i32).clamp(1, CELL_STEPS_MAX)
}
/// A cell stroke's cell side in page px at dpi: n x CELL_MM, a float (the grid's one definition: cell i spans
/// i x pitch to (i + 1) x pitch from the page's origin).
pub fn brush_cell_pitch(p: &ToolParams, dpi: f32) -> f32 {
    brush_cell_steps(p) as f32 * mm_to_px(CELL_MM, if dpi > 50.0 && dpi < 2000.0 { dpi } else { 300.0 })
}
/// A cell stroke's level, 0 to 15: its darkness in the panel's sixteenths (0 draws nothing).
pub fn brush_cell_level(p: &ToolParams) -> i32 {
    ((sane(p.opacity_max, 0.0, 1.0, 1.0) * 15.0).round() as i32).clamp(0, 15)
}
/// The gray a cell of level l (0 to 15) is filled with: the panel's 16 grays, 255 to 0.
#[inline]
pub fn brush_cell_gray(l: i32) -> u8 {
    (255 - 17 * l.clamp(0, 15)) as u8
}
/// The panel level (1 to 15) of the darkest ink pen t draws with feel p: what Apply pen gives a cell stroke (lasso.rs
/// lasso_restyled), its cells keeping their size.
pub fn brush_pen_level(t: ToolKind, p: &ToolParams) -> i32 {
    let lk = look_of(t, brush_tip_current(t));
    let dark = sane(p.opacity_min, 0.0, 1.0, 0.5).max(sane(p.opacity_max, 0.0, 1.0, 1.0));
    let gray = fmla(-(255.0 - lk.ink as f32), dark, 255.0);
    (((255.0 - gray) / 17.0).round() as i32).clamp(1, 15)
}
// The cell of the grid of side `pitch` that page coordinate v is in (floor(v / pitch)), in f64 so that a cell's
// index and its edges come out the same wherever they are asked for. A coordinate past any page is held at 1e7.
#[inline]
fn cell_of(v: f32, pitch: f64) -> i64 {
    let v = if v.is_nan() { 0.0 } else { (v as f64).clamp(-1.0e7, 1.0e7) };
    (v / pitch).floor() as i64
}
// The first pixel column (or row) of cell i: the pixels whose centres lie in it, x + 0.5 in [i x pitch, (i + 1) x
// pitch). Two cells side by side share this edge, so the cells cover the page without a gap or an overlap.
#[inline]
fn cell_edge(i: i64, pitch: f64) -> i32 {
    (i as f64 * pitch - 0.5).ceil().clamp(-1.0e9, 1.0e9) as i32
}
fn cell_rect(i: i64, j: i64, pitch: f64) -> Rect {
    let (x0, y0) = (cell_edge(i, pitch), cell_edge(j, pitch));
    Rect { x: x0, y: y0, w: cell_edge(i + 1, pitch) - x0, h: cell_edge(j + 1, pitch) - y0 }
}
/// The page px of the cell that page point (x, y) is in, for a cell stroke with params p at dpi: what its point
/// there draws, and what its box covers (page.rs stroke_append).
pub fn brush_cell_rect(p: &ToolParams, dpi: f32, x: f32, y: f32) -> Rect {
    let pitch = brush_cell_pitch(p, dpi) as f64;
    cell_rect(cell_of(x, pitch), cell_of(y, pitch), pitch)
}
/// The tip this version gives new strokes of tool t.
pub fn brush_tip_current(t: ToolKind) -> u8 {
    match t {
        TOOL_HIGHLIGHTER => TIP_HIGHLIGHTER_VERTICAL,
        TOOL_MARKER => TIP_MARKER_INK,
        TOOL_INK_PEN => TIP_INK_PEN_WET,
        TOOL_SPRAY => brush_spray_pattern(),
        _ => TIP_FIRST,
    }
}
/// Whether this version knows tip variant v of tool t (it draws an unknown one with the current tip).
pub fn brush_tip_known(t: ToolKind, v: u8) -> bool {
    v == TIP_FIRST
        || (t == TOOL_HIGHLIGHTER && (v == TIP_HIGHLIGHTER_VERTICAL || v == TIP_HIGHLIGHTER_HORIZONTAL))
        || (t == TOOL_FOUNTAIN && v <= TIP_FOUNTAIN_MIRRORED_TURNED)
        || (t == TOOL_CALLIGRAPHY && v == TIP_CALLIGRAPHY_LEANS_LEFT)
        || (t == TOOL_MARKER && v == TIP_MARKER_INK)
        || (t == TOOL_INK_PEN && v == TIP_INK_PEN_WET)
        || (t == TOOL_SPRAY && v < SPRAY_PATTERNS)
        || brush_cells(t, v)
}
/// Real ink (issue #388): whether strokes of tool t drawn with tip v pool where the pen dwells. The ink
/// builds up with time, from the points' own t_ms, so a page draws the same every time: where the pen
/// moves slowly each dab is darker, and where it stands still dabs keep landing on the spot, wider and
/// darker, toward the ink's black (brush_add). The Spray pools its own way: its blots come with time.
pub fn brush_pools(t: ToolKind, v: u8) -> bool {
    (t == TOOL_MARKER && v == TIP_MARKER_INK) || (t == TOOL_INK_PEN && v == TIP_INK_PEN_WET)
}
/// The passes of a stroke drawn a pass at a time (brush_one_pass): a pass over a pixel is a run of the stroke's dabs
/// that reach it one after another along one leg of its way. A later pass begins where PASS_GAP or more dabs in a row
/// went by without reaching the pixel (the stroke went away and came back: a loop, a crossing, a zigzag's next leg),
/// or where the way turned back on itself, a new leg (pass_turn: back and forth over a word, whose turns a wide tip
/// never leaves). The dabs of one pass reach a pixel each in turn (one at the very rim, where a dab's coverage is
/// nothing to see, may miss one or two as the width changes), so no pass is taken for two. A pixel's word beside the
/// stroke's shadow (SolidShadow.pass): bits 24 to 31 the pixel before the stroke, 16 to 23 the leg of its pass, bit 15
/// set once the stroke has reached it, and bits 0 to 14 the number of the last dab that did (dab_index, modulo 2^15).
const PASS_GAP: u32 = 4;
const PASS_REACHED: u32 = 0x8000;
const PASS_DAB: u32 = 0x7FFF;
/// The way turns back where its next PASS_STEP or more of travel goes more than 120 degrees from the way it was going
/// over the last half of the dab's radius (at least PASS_STEP): pass_turn.
const PASS_STEP: f32 = 1.0;
const PASS_TURN_COS: f32 = -0.5;
/// Whether a stroke of tool t with tip v is drawn a pass at a time (the owner's ruling of 2026-12-08, issue #432:
/// "shader tool and highlighter should be exempt for now from the self stroke - crossing behavior"): the highlighter's,
/// every tip. Its dabs compose within a pass as every pen's do (PASS_*), so a stroke that never comes back over itself
/// draws as ever; where it does, crossing itself, looping or going back and forth over a word, a pixel is the darkest
/// of its passes, each composed from the pixel before the stroke, never one over another: one stroke keeps one tone.
/// (The Shader's wash takes the most any dab of its stroke gives a pixel, stamp_wash, so it never darkens itself
/// either.) Separate strokes still build up where they overlap (the owner's ruling of 2026-12-07, "let overlaps build
/// up darker").
pub fn brush_one_pass(t: ToolKind, _v: u8) -> bool {
    t == TOOL_HIGHLIGHTER
}
// (the tests' way to draw a highlighter stroke with every dab composing over every other, as before brush_one_pass)
#[cfg(test)]
thread_local! {
    static ONE_PASS_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[inline(always)]
fn one_pass_off() -> bool {
    #[cfg(test)]
    {
        ONE_PASS_OFF.with(|f| f.get())
    }
    #[cfg(not(test))]
    {
        false
    }
}
/// The marker's real ink (TIP_MARKER_INK), whose pool is a slight one (MARKER_POOL_*).
#[inline]
fn slight_pool(t: ToolKind, v: u8) -> bool {
    t == TOOL_MARKER && v == TIP_MARKER_INK
}
/// How much wider than the line a full pool spreads (x the dab's radius): the marker's a little (MARKER_POOL_*).
fn pool_grow(t: ToolKind, v: u8) -> f32 {
    if t == TOOL_INK_PEN {
        0.6
    } else if slight_pool(t, v) {
        MARKER_POOL_GROW
    } else {
        0.5
    }
}
/// The marker's pool is a slight one (TIP_MARKER_INK; the owner's ruling of 2026-12-08, "dark enough with slight
/// pooling"): a still pen's pool grows for MARKER_POOL_MS and no further, to MARKER_POOL_MOST of a full pool (its dabs
/// that much of the way from the pen's opacity to the ink's black, and MARKER_POOL_GROW x MARKER_POOL_MOST wider than
/// the line); a small bloom on a still tap, where the test builds' stippled look grew to a full pool, half again as
/// wide, its dabs landing for as long as the pen stood. (The wet Ink pen's pool is as it was.)
const MARKER_POOL_GROW: f32 = 0.3;
const MARKER_POOL_MOST: f32 = 0.6;
const MARKER_POOL_MS: u64 = 360;
/// A still pen's pool: one more dab every POOL_STEP_MS, full (as dark and wide as it gets) after POOL_FULL_MS. Its
/// clock counts whole milliseconds (a gap between samples counts for at most POOL_GAP_MOST_MS), so a sample lays at
/// most POOL_GAP_MOST_MS / POOL_STEP_MS + 1 still dabs however long the pen has stood: a float clock stops
/// counting once its step is lost to its size, and its loop never ends.
const POOL_STEP_MS: u64 = 12;
const POOL_FULL_MS: f32 = 450.0;
const POOL_GAP_MOST_MS: i64 = 250;
/// A moving pen's dabs darken as each takes longer: none below POOL_SLOW_MS a dab, up to POOL_SLOW_MOST of a full
/// pool at POOL_CRAWL_MS.
const POOL_SLOW_MS: f32 = 4.0;
const POOL_CRAWL_MS: f32 = 40.0;
const POOL_SLOW_MOST: f32 = 0.55;
/// The marker's dabs pool by the pen's pace on the page instead (its dabs are too close for a time per dab to tell):
/// none at MARKER_PACE_FAST mm/s and quicker, up to MARKER_SLOW_MOST of a full pool at MARKER_PACE_CRAWL and slower,
/// so its line is a little wider (and in Smooth grays darker) where the hand slowed. (0.8 in 2.4's test builds,
/// whose stippled gray showed it more.)
const MARKER_PACE_FAST: f32 = 50.0;
const MARKER_PACE_CRAWL: f32 = 8.0;
const MARKER_SLOW_MOST: f32 = 0.4;
/// The pen counts as still while it stays within this much of a dab's radius of where it stopped.
const POOL_STILL_R: f32 = 0.5;
/// A still pen, for every pen that does not pool (brush_pools) and is not the Spray: the owner's ruling of 2026-12-08,
/// "only the pooling tools and the Spray build up while the pen stands still". A pen held still is never quite still:
/// its samples wander by a pixel or so, and the walk lays a dab every spacing_for(r) of the way they wander, each on
/// the spot before it, so a held charcoal or pencil darkened and spread for as long as it stood (its broadest charcoal,
/// the samples wandering half a pixel either way 200 times a second, laid 60 dabs a second, and three seconds left 4
/// times the ink of the touch; leaning, 10 times). So the walk keeps where the pen came to stand and how far its
/// samples have wandered within dwell_r of it: the first DWELL_WALK x dwell_r of that (three quarters of the line's
/// width: every one of those dabs lands on the spot's middle, where a pass of the line lays a few more across its
/// spine, most of them off center, so the spot comes out about as dark as the line) is drawn as ever, and past it no
/// dab is laid until the pen leaves; then the way starts again from the last dab laid (the wandering was not the line),
/// so the line has no gap. A pen that moves on leaves the circle within one dwell_r of way, or about three where it
/// turns back on itself, so no stroke that moves is drawn otherwise; a later pass over the spot is a pass, and builds
/// up as ever. dwell_r is DWELL_R of the last dab's radius (across the nib, for a nib: that is the line's width there),
/// never under DWELL_R_MIN_MM (what a still pen's samples wander by).
const DWELL_R: f32 = 0.375;
const DWELL_R_MIN_MM: f32 = 0.2;
const DWELL_WALK: f32 = 4.0;
fn dwell_r(b: &BrushState) -> f32 {
    let across = match look_of(b.tool, b.tip).nib {
        NibKind::None => 1.0,
        NibKind::Italic => ITALIC_RATIO,
        _ => BROAD_RATIO,
    };
    (DWELL_R * across * b.last_r).max(mm_to_px(DWELL_R_MIN_MM, b.dpi))
}
/// The Spray's halftone threshold at pixel (x, y), 0..1: an 8x8 ordered dither fixed to the page, so a blot's
/// gray is a regular screen of dots, denser the darker the blot.
#[inline(always)]
fn halftone_at(x: i32, y: i32) -> f32 {
    (HALFTONE[((y & 7) * 8 + (x & 7)) as usize] as f32 + 0.5) / 64.0
}
/// The paper-fixed stipple threshold at pixel (x, y), 0..1: a dot's ink lands where a blot's coverage is past it (the
/// Spray's Mist). Two scales mixed, so the dots clump a little as ink's do on paper; fixed to the page, so the blots of
/// a stroke (and of strokes over it) build the same dots rather than a smear.
#[inline(always)]
fn stipple_at(x: i32, y: i32) -> f32 {
    let a = (hash2(x as u32, (y as u32) ^ 0x5717) & 0xFFFF) as f32 / 65535.0;
    let b = (hash2(((x >> 1) as u32) ^ 0x9E37, (y >> 1) as u32) & 0xFFFF) as f32 / 65535.0;
    fmla(0.6, a, 0.4 * b)
}
/// The tip variant a stroke of tool t drawn with tip v takes when its points are turned by m (a quarter turn, a
/// flip or both: a point (x, y) goes to (m[0][0] x + m[0][1] y, m[1][0] x + m[1][1] y), each row with one entry
/// of 1 or -1, the page's frame, y down), so that it draws as the stroke turned. A tip with no direction (round)
/// and one this version does not know stay as they are.
pub fn brush_tip_turned(t: ToolKind, v: u8, m: [[i8; 2]; 2]) -> u8 {
    if !brush_tip_known(t, v) {
        return v;
    }
    let swap = m[0][0] == 0;
    let mirror = (m[0][0] as i32 * m[1][1] as i32 - m[0][1] as i32 * m[1][0] as i32) < 0;
    match t {
        // (a fixed edge, vertical or flat: a quarter turn lays it the other way; a flip keeps it)
        TOOL_HIGHLIGHTER if swap && v == TIP_HIGHLIGHTER_VERTICAL => TIP_HIGHLIGHTER_HORIZONTAL,
        TOOL_HIGHLIGHTER if swap && v == TIP_HIGHLIGHTER_HORIZONTAL => TIP_HIGHLIGHTER_VERTICAL,
        // (the nib's axis is a line, so a half turn keeps it: what is left of the turn is whether the axes swap
        // and whether it mirrors, the variant's two bits)
        TOOL_FOUNTAIN => v ^ (swap as u8) ^ ((mirror as u8) << 1),
        // (the upright lean's line, y = x or y = -x: a quarter turn or a flip takes it to the other, a half turn
        // or a flip across that line keeps it)
        TOOL_CALLIGRAPHY => v ^ (swap != mirror) as u8,
        // (the ballpoint's cells, TIP_BALLPOINT_CELLS, are square: turned or flipped they are the same cells, and
        // the points turn with them)
        _ => v,
    }
}

// Per-tool look that is not user-tweakable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum NibKind {
    #[default]
    None, // NIB_NONE
    Italic,    // NIB_ITALIC
    BroadEdge, // NIB_BROAD_EDGE
    /// a square-cut flat nib at a fixed angle (NIB_VERTICAL: the highlighter's vertical edge, or flat since 2.4)
    FixedEdge,
}
#[derive(Clone, Copy, Debug, Default)]
struct ToolLook {
    ink: u8,
    /// fraction of the radius that fades out
    rim: f32,
    /// extra darkness toward the center (ballpoint)
    core: f32,
    /// per-dab darkness variation, scaled by grain
    jitter: f32,
    /// paper-tooth deposition with ragged edges (pencils, charcoal)
    graphite: bool,
    /// italic: an ellipse at a fixed 40 degrees (fountain pen); broad edge: a
    /// square-cut flat nib turned by the pen's lean (calligraphy)
    nib: NibKind,
    /// an italic or fixed edge's long axis, (cos, sin) of its angle in the page's frame (y down): the tip
    /// variant's (a turned stroke's, brush_tip_turned)
    axis: (f32, f32),
    // Graphite only (pencils use the defaults):
    /// tooth sampled at twice the scale: clumpy charcoal grit
    coarse: bool,
    /// how far the edge follows the tooth (x radius x grain)
    rough: f32,
    /// soft edge width (x radius)
    edge: f32,
    /// how much full pressure fills the tooth's valleys
    fill: f32,
    /// chance of a loose speck just outside the edge
    dust: f32,
    /// half-width of the tooth threshold's soft step (wider = grayer, less speckle)
    band: f32,
    /// the Spray's texture (issue #388): its blots are dots of ink (stamp_spray), so white ink in it erases with a hard
    /// edge (stamp_as)
    stipple: bool,
    /// the Shader's wash (issue #400): the stroke's own coverage sets each pixel, not each dab's, toward `ink` from
    /// what the pixel was before the stroke, in the panel's grays (stamp_wash)
    wash: bool,
}

/// The fraction of a dab's radius that fades out for tool t (its first tip): what is left inside it
/// is the dab's hard core. For estimates only (the lasso's visible spine); drawing uses look_of.
pub fn brush_rim(t: ToolKind) -> f32 {
    look_of(t, 0).rim
}

fn look_of(t: ToolKind, tip: u8) -> ToolLook {
    let z = ToolLook::default();
    let mut lk = match t {
        TOOL_MECH_PENCIL => ToolLook { ink: 32, rim: 0.20, core: 0.0, jitter: 0.06, graphite: true, ..z },
        TOOL_BALLPOINT => ToolLook { ink: 12, rim: 0.10, core: 0.35, jitter: 0.0, graphite: false, ..z },
        // Round (its first tip, through 1.1) or a fixed vertical edge (since 1.2.0).
        TOOL_HIGHLIGHTER => ToolLook {
            ink: 110,
            rim: 0.06,
            core: 0.0,
            jitter: 0.0,
            graphite: false,
            nib: if tip == TIP_HIGHLIGHTER_VERTICAL || tip == TIP_HIGHLIGHTER_HORIZONTAL { NibKind::FixedEdge } else { NibKind::None },
            axis: if tip == TIP_HIGHLIGHTER_HORIZONTAL { (1.0, 0.0) } else { (0.0, 1.0) },
            ..z
        },
        // (40 degrees in its first tip; turned or mirrored, the axis swapped or negated: brush_tip_turned)
        TOOL_FOUNTAIN => ToolLook { ink: 8, rim: 0.10, core: 0.0, jitter: 0.0, graphite: false, nib: NibKind::Italic, axis: italic_axis(tip), ..z },
        TOOL_CALLIGRAPHY => ToolLook { ink: 6, rim: 0.08, core: 0.0, jitter: 0.0, graphite: false, nib: NibKind::BroadEdge, ..z },
        // (the ink pen draws the fineliner's crisp black; its widths come from the pressure)
        TOOL_FINELINER | TOOL_INK_PEN => ToolLook { ink: 5, rim: 0.08, core: 0.0, jitter: 0.0, graphite: false, ..z },
        // (every tip: real ink's, TIP_MARKER_INK, draws 2.3's solid line, the owner's pick of 2026-12-08; its pool is
        // brush_add's)
        TOOL_MARKER => ToolLook { ink: 22, rim: 0.14, core: 0.0, jitter: 0.0, graphite: false, ..z },
        // (its blots: stamp_spray; this round tip only for white ink in its texture, an erase stroke)
        TOOL_SPRAY => ToolLook { ink: 14, rim: 0.30, stipple: true, ..z },
        // A broad round tip whose outer half fades (stamp_wash's smoothstep), its tone multiplied into what is under it:
        // toward black, so black stays black and each pass darkens the last.
        TOOL_SHADER => ToolLook { ink: 0, rim: 0.50, wash: true, ..z },
        TOOL_CHARCOAL => ToolLook {
            ink: 14,
            rim: 0.0,
            core: 0.0,
            jitter: 0.12,
            graphite: true,
            nib: NibKind::None,
            axis: (0.0, 0.0),
            coarse: true,
            rough: 0.95,
            edge: 0.32,
            fill: 0.50,
            dust: 0.05,
            band: 0.24,
            stipple: false,
            wash: false,
        },
        // The precise eraser's round hard tip, for erase strokes only (it never deposits ink).
        TOOL_ERASER => ToolLook { ink: 255, rim: 0.08, core: 0.0, jitter: 0.0, graphite: false, ..z },
        _ => ToolLook { ink: 38, rim: 0.35, core: 0.0, jitter: 0.10, graphite: true, ..z },
    };
    if lk.graphite && !lk.coarse {
        // the pencils
        lk.rough = 0.6;
        lk.edge = 0.22;
        lk.fill = 0.70;
        lk.band = 0.16;
    }
    lk
}

/// The fountain pen's italic nib axis for tip variant v: 40 degrees (cos, sin; y down) in its first tip, and what
/// a quarter turn clockwise (x, y) -> (-y, x), a mirror (x, y) -> (-x, y) and both make of it (the axis is a
/// line: its sign does not matter).
fn italic_axis(v: u8) -> (f32, f32) {
    let (c, s) = (0.7660444f32, 0.6427876f32);
    match v {
        TIP_FOUNTAIN_TURNED => (-s, c),
        TIP_FOUNTAIN_MIRRORED => (-c, s),
        TIP_FOUNTAIN_MIRRORED_TURNED => (s, c),
        _ => (c, s),
    }
}

// Nib shapes: long axis along the edge, the short one this fraction of it.
const ITALIC_RATIO: f32 = 0.22;
const BROAD_RATIO: f32 = 0.13;

fn sane(v: f32, lo: f32, hi: f32, dflt: f32) -> f32 {
    if v.is_nan() {
        return dflt; // NaN
    }
    clampf(v, lo, hi)
}

// ---- paper tooth: a fixed, tiled value-noise texture over absolute page pixels ----

const TOOTH_N: usize = 512;
/// g_tooth and g_tooth_ready: built once (brush_begin), then only read.
static TOOTH: OnceLock<Box<[u8]>> = OnceLock::new();

fn hash2(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(374761393).wrapping_add(y.wrapping_mul(668265263));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}

// Bilinear value noise in [0,1] with lattice cells of cw x ch pixels (wrapping on TOOTH_N).
fn vnoise(x: i32, y: i32, cw: i32, ch: i32, salt: u32) -> f32 {
    let gx = x / cw;
    let gy = y / ch;
    let fx = (x % cw) as f32 / cw as f32;
    let fy = (y % ch) as f32 / ch as f32;
    let nx = TOOTH_N as i32 / cw;
    let ny = TOOTH_N as i32 / ch;
    let lattice = |ax: i32, ay: i32| (hash2(ax as u32, (ay as u32).wrapping_add(salt)) & 0xFFFF) as f32 / 65535.0;
    let v00 = lattice(gx % nx, gy % ny);
    let v10 = lattice((gx + 1) % nx, gy % ny);
    let v01 = lattice(gx % nx, (gy + 1) % ny);
    let v11 = lattice((gx + 1) % nx, (gy + 1) % ny);
    lerpf(lerpf(v00, v10, fx), lerpf(v01, v11, fx), fy)
}

// Paper tooth: crisp per-pixel speckle, small grains and long horizontal fibers, contrast-
// stretched. A soft, blurry tooth is what made pencil look "bubbly"; graphite catches on fine,
// sharp-edged peaks of the paper.
fn tooth_init() -> Box<[u8]> {
    let mut tooth = vec![0u8; TOOTH_N * TOOTH_N].into_boxed_slice();
    for y in 0..TOOTH_N as i32 {
        for x in 0..TOOTH_N as i32 {
            let white = (hash2(x as u32, (y as u32).wrapping_add(0x7F4A)) & 0xFFFF) as f32 / 65535.0;
            let grains = vnoise(x, y, 3, 2, 0x9E37);
            let fibers = vnoise(x, y, 16, 2, 0x51ED);
            // (0.42f * white + 0.33f * grains + 0.25f * fibers: two fused multiply-adds)
            let mut n = fmla(0.25f32, fibers, fmla(0.42f32, white, 0.33 * grains));
            n = clampf((n - 0.18) / 0.64, 0.0, 1.0);
            n = (n * n) * fmla(-2.0f32, n, 3.0);
            tooth[y as usize * TOOTH_N + x as usize] = (n * 255.0).round_ties_even() as u8; // lrintf
        }
    }
    tooth
}

#[inline]
fn tooth_at(tooth: &[u8], x: i32, y: i32) -> f32 {
    TOOTH_LEVEL[tooth[((y as u32 as usize) & (TOOTH_N - 1)) * TOOTH_N + ((x as u32 as usize) & (TOOTH_N - 1))] as usize]
}
// The tooth's levels as fractions, b / 255 for each byte b, worked out once: the very quotients the
// pixel loop used to divide for (a float division is a slow, unpipelined instruction on the Kindle's
// Cortex-A7, and textured pens did one or two a pixel).
static TOOTH_LEVEL: [f32; 256] = {
    let mut t = [0.0f32; 256];
    let mut b = 0;
    while b < 256 {
        t[b] = b as f32 / 255.0;
        b += 1;
    }
    t
};

// ---- renderer ----

pub fn brush_begin(b: &mut BrushState, t: ToolKind, p: &ToolParams, seed: u32, dpi: f32) {
    TOOTH.get_or_init(tooth_init);
    *b = BrushState::default();
    b.tool = t;
    b.params = *p;
    b.seed = seed;
    b.screen = dots_screen(seed);
    b.dpi = if dpi > 50.0 && dpi < 2000.0 { dpi } else { 300.0 };
    b.tip = brush_tip_current(t);
    b.solid = ink_edges() == InkEdges::Solid && brush_ink_solid(t, b.tip, p, 0);
    b.dots = gray_ink() == GrayInk::Dots && brush_ink_dots(t, b.tip, p, 0);
}
/// Puts b (just begun) in erase mode, for an erase stroke: white ink with the tool's texture, or
/// the precise eraser's round hard tip (TOOL_ERASER). Its dabs lighten each pixel toward the paper
/// under it, never past it, and a pixel the dab covers fully lands exactly on the paper. The paper
/// under canvas pixel (x, y) is paper[(y - y0) * stride + (x - x0)], and it must cover every pixel
/// of the canvas's clip while b draws (the dabs stay inside the clip). NULL restores toward white:
/// right for a canvas of ink alone, wrong over paper with lines (it would wipe them).
pub fn brush_set_erase(b: &mut BrushState, paper: Option<std::rc::Rc<Vec<u8>>>, x0: i32, y0: i32, stride: i32) {
    b.erase = true;
    // (with Ink edges at Solid or Gray ink at Dots, a black pixel, a solid stroke's or a dot, comes back to its paper
    // whole or not at all: put_px; any other pixel is restored as with Smooth)
    b.solid = ink_black_or_none();
    b.dots = false;
    b.restored = false;
    b.paper = paper;
    b.paper_x0 = x0;
    b.paper_y0 = y0;
    b.paper_stride = stride;
}
/// The erase fast path (on unless cleared): a round dab with no grain at full opacity restores the
/// core of each row it covers in one pass. Its pixels are the per-pixel path's, byte for byte;
/// tests clear it to prove that, and measurements to time both.
pub static BRUSH_ERASE_SPANS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Renders dabs from the previous sample to s (the first call stamps one dab at s).
/// Returns the dirty rect touched (may be empty). A TOOL_ERASER brush draws only in erase mode.
pub fn brush_add(b: &mut BrushState, c: &mut Canvas, s: &PenSample) -> Rect {
    if b.tool == TOOL_ERASER && !b.erase {
        b.prev = *s;
        b.have_prev = true;
        return RECT_EMPTY;
    }
    if brush_cells(b.tool, b.tip) {
        return cells_add(b, c, s);
    }
    if b.tool == TOOL_SPRAY && !b.erase {
        return spray_add(b, c, s);
    }
    let wet = !b.erase && brush_pools(b.tool, b.tip);
    // (a still pen lays no more dabs on its way: DWELL_*; nor the marker's real ink, whose pool is its time's alone,
    // slight and bounded (MARKER_POOL_*); not the wet Ink pen, whose pool is as it was, nor an erase stroke)
    let slight = slight_pool(b.tool, b.tip);
    let dwells = !b.erase && (!wet || slight);
    let mut dirty = RECT_EMPTY;
    if !b.have_prev {
        let r;
        (dirty, r) = stamp(b, c, s);
        b.carry = spacing_for(r);
        b.prev = *s;
        b.have_prev = true;
        b.last_r = r;
        b.pool_x = s.x;
        b.pool_y = s.y;
        b.dwell_ms = 0;
        b.still_due = POOL_STEP_MS;
        dwell_at(b, s);
        b.dwell_dab = *s;
        b.pass_leg = 0;
        b.pass_q = (s.x, s.y);
        b.pass_t = (s.x, s.y);
        return dirty;
    }
    let dx = s.x - b.prev.x;
    let dy = s.y - b.prev.y;
    let len = fmla(dx, dx, dy * dy).sqrt();
    if len > 20000.0 {
        // corrupt data: do not bridge with ink
        b.prev = *s;
        dwell_at(b, s);
        b.dwell_dab = *s;
        return dirty;
    }
    if !b.erase && brush_one_pass(b.tool, b.tip) {
        pass_turn(b, s);
    }
    // (in signed 64-bit, as interp: times read from a file may run backwards; a long gap counts as a short one)
    let gap_ms = (s.t_ms as i64 - b.prev.t_ms as i64).clamp(0, POOL_GAP_MOST_MS);
    let dt = gap_ms as f32;
    // The way the dabs go: from the sample before, or, as a still pen moves on after dabs were held back, from the
    // last dab laid; nothing while it stands (DWELL_*).
    let (mut from, mut way, mut d) = (b.prev, len, b.carry);
    if dwells {
        let rr = dwell_r(b);
        let (ox, oy) = (s.x - b.dwell_x, s.y - b.dwell_y);
        if fmla(ox, ox, oy * oy) > rr * rr {
            if b.dwell_held {
                from = b.dwell_dab;
                let (fx, fy) = (s.x - from.x, s.y - from.y);
                way = fmla(fx, fx, fy * fy).sqrt();
                d = spacing_for(b.last_r);
            }
            dwell_at(b, s);
        } else {
            b.dwell_walk += len;
            if b.dwell_walk > DWELL_WALK * rr {
                b.dwell_held = true;
                way = -1.0; // (no dabs on this way, and the carry as it was)
            }
        }
    }
    while d <= way {
        let m = interp(&from, s, if way > 0.0 { d / way } else { 1.0 });
        if wet {
            let (k, most) = if b.tool == TOOL_MARKER {
                // the pen's pace in mm/s (no time between the samples: quick)
                let pace = if dt > 0.0 { len / dt * 1000.0 * 25.4 / b.dpi } else { f32::INFINITY };
                (clampf((MARKER_PACE_FAST - pace) / (MARKER_PACE_FAST - MARKER_PACE_CRAWL), 0.0, 1.0), MARKER_SLOW_MOST)
            } else {
                // the time this dab takes: the sample's time over its share of the way
                let per = dt * spacing_for(b.last_r) / len.max(1e-3);
                (clampf((per - POOL_SLOW_MS) / (POOL_CRAWL_MS - POOL_SLOW_MS), 0.0, 1.0), POOL_SLOW_MOST)
            };
            b.pool_k = most * (k * k) * fmla(-2.0f32, k, 3.0);
        }
        let (box_, r) = stamp(b, c, &m);
        b.last_r = r;
        b.dwell_dab = m;
        dirty = rect_union(dirty, box_);
        d += spacing_for(r);
    }
    if way >= 0.0 {
        b.carry = d - way;
    }
    if wet {
        let (px, py) = (s.x - b.pool_x, s.y - b.pool_y);
        let still_r = POOL_STILL_R * b.last_r.max(1.0);
        if fmla(px, px, py * py) > still_r * still_r {
            // moved on: a new spot to pool at
            b.pool_x = s.x;
            b.pool_y = s.y;
            b.dwell_ms = 0;
            b.still_due = POOL_STEP_MS;
        } else {
            // (whole milliseconds: dwell_ms was below still_due, so this lays at most gap_ms / POOL_STEP_MS + 1 dabs;
            // still_due as f32 is exact while a pool still grows, and pool_k is 1 past POOL_FULL_MS)
            b.dwell_ms += gap_ms as u64;
            while b.dwell_ms >= b.still_due && (!slight || b.still_due <= MARKER_POOL_MS) {
                b.pool_k = (b.still_due as f32 / POOL_FULL_MS).min(1.0) * if slight { MARKER_POOL_MOST } else { 1.0 };
                let (box_, r) = stamp(b, c, s);
                b.last_r = r / fmla(pool_grow(b.tool, b.tip), b.pool_k, 1.0); // (the line's own radius, not the pool's)
                dirty = rect_union(dirty, box_);
                b.still_due += POOL_STEP_MS;
            }
        }
        b.pool_k = 0.0;
    }
    b.prev = *s;
    dirty
}
// The way of a stroke drawn a pass at a time reaches s (PASS_*): once it is PASS_STEP or more from where it was last
// measured, the way from there to s turns back on itself if it goes more than 120 degrees from the way it was going
// (from the trailing point to there), and a new leg begins, its way from the turn; otherwise the trailing point
// follows half the dab's radius behind. From the points alone, so live, replayed and in pieces agree.
fn pass_turn(b: &mut BrushState, s: &PenSample) {
    let (qx, qy) = b.pass_q;
    let (ux, uy) = (s.x - qx, s.y - qy);
    let ul = fmla(ux, ux, uy * uy).sqrt();
    if !(ul >= PASS_STEP) {
        return;
    }
    let (tx, ty) = b.pass_t;
    let (hx, hy) = (qx - tx, qy - ty);
    let hl = fmla(hx, hx, hy * hy).sqrt();
    if hl >= PASS_STEP && fmla(ux, hx, uy * hy) < PASS_TURN_COS * ul * hl {
        b.pass_leg = b.pass_leg.wrapping_add(1);
        b.pass_t = (qx, qy);
    } else {
        let trail = (0.5 * b.last_r).max(PASS_STEP);
        let (wx, wy) = (s.x - tx, s.y - ty);
        let wl = fmla(wx, wx, wy * wy).sqrt();
        if wl > trail {
            b.pass_t = (s.x - wx * (trail / wl), s.y - wy * (trail / wl));
        }
    }
    b.pass_q = (s.x, s.y);
}
// The pen comes to stand at s: a new spot, nothing wandered there yet, nothing held back (DWELL_*).
fn dwell_at(b: &mut BrushState, s: &PenSample) {
    b.dwell_x = s.x;
    b.dwell_y = s.y;
    b.dwell_walk = 0.0;
    b.dwell_held = false;
}

/// The Spray (issue #388): blots land at the pen as time passes, SPRAY_PER_MS at full pressure, and a few more
/// for the way the pen moves, each at a spot of its own in the cloud. So they pop in along the path as it is
/// drawn, and build up where the pen stands still. Every blot comes from the stroke's seed and its number, so a
/// page draws the same every time. 0.32 since the owner's ruling of 2026-12-08 ("a little too fast to pool"): 0.45
/// through 2.4.0-beta.1, so a held spray takes about 1.4 times as long to pool, every pattern at its own share of it
/// (spray_rate). A stroke drawn before redraws at this rate: its blots are its seed's and its time's, not kept.
const SPRAY_PER_MS: f32 = 0.32;
/// Where the pen stands or crawls the blots come quicker, so a held spray pools sooner: up to SPRAY_POOL_BOOST more at
/// SPRAY_STILL_PACE mm/s and slower, none from SPRAY_MOVING_PACE mm/s.
const SPRAY_POOL_BOOST: f32 = 0.6;
const SPRAY_STILL_PACE: f32 = 2.0;
const SPRAY_MOVING_PACE: f32 = 15.0;
/// How far from the path a Spray blot of pattern `tip` can reach, as a share of the cloud's radius: its place (up to
/// 0.9 of it out) and its own reach past that (stamp_spray). brush_max_radius and the lasso's reach.
pub fn spray_reach(tip: u8) -> f32 {
    match tip {
        TIP_SPRAY_MIST => 1.05,
        // (a splat's ragged edge reaches 1.24 of its 0.24 at most, its drip three times it)
        TIP_SPRAY_SPLATTER => 1.7,
        _ => 1.2,
    }
}
/// The most blots one sample lays, and the most it carries on to the next: past them what the way owes is dropped, so
/// a point that does not move lays at most this many more, however much the samples before it owed. A real stroke owes
/// far less than this in a sample (its samples a few milliseconds and a few pixels apart).
const SPRAY_BLOTS_MOST: f32 = 400.0;
/// Blots a pattern lays, against Blots' SPRAY_PER_MS.
fn spray_rate(tip: u8) -> f32 {
    match tip {
        TIP_SPRAY_MIST => 9.0,
        TIP_SPRAY_SPLATTER => 0.3,
        TIP_SPRAY_RINGS => 0.5,
        TIP_SPRAY_FLECKS => 1.5,
        _ => 1.0,
    }
}
/// How far past its centre a Spray blot of pattern `tip` reaches at the most, less the pixel stamp_spray adds to it (what
/// the dab log holds), in a cloud whose radius is at most r: stamp_spray's sizes at their largest, a hundredth more for
/// rounding. A pattern this version does not know is drawn as Blots. brush_spray_work.
fn spray_blot_reach_most(tip: u8, r: f32, dpi: f32) -> f32 {
    let most = match if tip < SPRAY_PATTERNS { tip } else { TIP_SPRAY_BLOTS } {
        TIP_SPRAY_MIST => mm_to_px(0.13, dpi).max(0.6),
        TIP_SPRAY_SPLATTER => 3.0 * (r * 0.24).max(1.0),
        TIP_SPRAY_RINGS => (r * 0.2).max(2.0),
        TIP_SPRAY_FLECKS => r * 0.18 + 1.0,
        _ => (r * 0.27).max(0.8),
    };
    most + 0.01
}
fn spray_add(b: &mut BrushState, c: &mut Canvas, s: &PenSample) -> Rect {
    if !b.have_prev {
        b.prev = *s;
        b.have_prev = true;
        b.spray_owed = 1.0; // a touch leaves a blot
        b.spray_dir = (0.0, 0.0);
    }
    let dt = (s.t_ms as i64 - b.prev.t_ms as i64).clamp(0, 250) as f32;
    let (dx, dy) = (s.x - b.prev.x, s.y - b.prev.y);
    let len = fmla(dx, dx, dy * dy).sqrt();
    if len > 20000.0 {
        b.prev = *s;
        return RECT_EMPTY;
    }
    let mut r = 0.0f32;
    let mut op = 0.0f32;
    brush_dab(b.tool, &b.params, s, b.dpi, &mut r, &mut op);
    let mut dirty = RECT_EMPTY;
    if len > 0.5 {
        b.spray_dir = (dx / len, dy / len);
    }
    if op > 0.0 {
        let pr = brush_pressure(&b.params, s.pressure);
        let pace = if dt > 0.0 { len / dt * 1000.0 * 25.4 / b.dpi } else { f32::INFINITY };
        let still = clampf((SPRAY_MOVING_PACE - pace) / (SPRAY_MOVING_PACE - SPRAY_STILL_PACE), 0.0, 1.0);
        let per_ms = SPRAY_PER_MS * fmla(SPRAY_POOL_BOOST, still, 1.0);
        b.spray_owed += spray_rate(b.tip) * fmla(dt * per_ms, fmla(0.6, pr, 0.4), len / r.max(1.0));
        let n = b.spray_owed.floor().min(SPRAY_BLOTS_MOST);
        b.spray_owed = (b.spray_owed - n).min(SPRAY_BLOTS_MOST);
        let n = n as u32;
        for i in 0..n {
            let m = interp(&b.prev, s, (i + 1) as f32 / n as f32);
            dirty = rect_union(dirty, stamp_spray(b, c, &m));
        }
    }
    b.prev = *s;
    dirty
}

/// One Spray blot near m: a soft round blot of its own size, darkness and place in the cloud (brush_dab's radius),
/// dense in its middle and fading at its edge, its ink in the paper's stipple dots; overlapping blots darken.
fn stamp_spray(b: &mut BrushState, c: &mut Canvas, m: &PenSample) -> Rect {
    let mut r = 0.0f32;
    let mut op = 0.0f32;
    brush_dab(b.tool, &b.params, m, b.dpi, &mut r, &mut op);
    let k = b.dab_index;
    b.dab_index = b.dab_index.wrapping_add(1);
    let u = |j: u32| (hash2(b.seed, k.wrapping_mul(5).wrapping_add(j)) & 0xFFFF) as f32 / 65535.0;
    let (ua, ud, us, uo, ux) = (u(0), u(1), u(2), u(3), u(4));
    let u2 = |j: u32| (hash2(b.seed ^ 0x5A17, k.wrapping_mul(7).wrapping_add(j)) & 0xFFFF) as f32 / 65535.0;
    // (each blot's own offset into the halftone: blots that overlap fill each other's gaps, so a held spray pools)
    let hk = hash2(b.seed ^ 0xB10B, k);
    let (hx, hy) = ((hk & 7) as i32, ((hk >> 3) & 7) as i32);
    let pattern = if b.tip < SPRAY_PATTERNS { b.tip } else { TIP_SPRAY_BLOTS };
    let ang = ua * std::f32::consts::TAU;
    // (Mist gathers toward the path, a haze thinning outward; the others fill the cloud more evenly)
    let dist = if pattern == TIP_SPRAY_MIST { r * 0.95 * (0.5 * (ud + ux)).powf(1.3) } else { r * 0.9 * ud.powf(0.7) };
    let cx = fmla(ang.cos(), dist, m.x);
    let cy = fmla(ang.sin(), dist, m.y);
    // The blot: its size, its darkness, and how far past its centre it reaches.
    let (rb, bop, reach) = match pattern {
        TIP_SPRAY_MIST => {
            let rb = mm_to_px(fmla(0.08, us, 0.05), b.dpi).max(0.6);
            (rb, op * fmla(0.5, uo, 0.4), rb + 1.0)
        }
        TIP_SPRAY_SPLATTER => {
            let rb = (r * fmla(0.18, us * us * us, 0.06)).max(1.0);
            (rb, op, rb * 3.0 + 1.0)
        }
        TIP_SPRAY_RINGS => {
            let rb = (r * fmla(0.15, us * us.sqrt(), 0.05)).max(2.0);
            (rb, op * fmla(0.4, uo, 0.6), rb + 1.0)
        }
        TIP_SPRAY_FLECKS => {
            // (half the dash's length)
            let half = r * fmla(0.12, us, 0.06);
            (half, op * fmla(0.35, uo, 0.65), half + 2.0)
        }
        _ => ((r * fmla(0.2, us * us.sqrt(), 0.07)).max(0.8), op * fmla(0.75, uo * uo, 0.25), 0.0),
    };
    let reach = if pattern == TIP_SPRAY_BLOTS { rb + 1.0 } else { reach };
    let box_ = rect_intersect(rect_from_points(cx, cy, cx, cy, reach), c.clip);
    if b.dry {
        if let Some(log) = b.dab_log.as_mut() {
            let at = PenSample { x: cx, y: cy, ..*m };
            log.push((at, reach - 1.0, b.nib_c, b.nib_s));
        }
        return box_;
    }
    let mask_rc = b.mask.clone();
    let mask = mask_rc.as_deref();
    if rect_is_empty(box_) || mask.is_some_and(|mk| !tile_mask_hits(mk, box_)) {
        return box_;
    }
    // Splatter: a ragged edge, three small waves round the splat, and one splat in three trails a drip outward.
    let (p1, p2, p3) = (u2(0) * 6.283, u2(1) * 6.283, u2(2) * 6.283);
    let drip = pattern == TIP_SPRAY_SPLATTER && u2(3) < 0.33;
    let (ddx, ddy) = {
        let a = u2(4) * std::f32::consts::TAU;
        (a.cos(), a.sin())
    };
    let drip_len = rb * fmla(1.0, u2(5), 1.0);
    // Rings: the stroke of the circle. Flecks: the dash's way (the path's, turned a little either side) and width.
    let ring_w = (rb * 0.14).max(1.1);
    let (fx, fy) = {
        // (before the pen has moved, any way)
        let ((px, py), spread) = if b.spray_dir == (0.0, 0.0) { ((1.0, 0.0), std::f32::consts::TAU) } else { (b.spray_dir, 0.8) };
        let t = (u2(6) - 0.5) * spread;
        let (ct, st) = (t.cos(), t.sin());
        (fmla(px, ct, -py * st), fmla(px, st, py * ct))
    };
    let fleck_w = mm_to_px(0.12, b.dpi).max(1.0) * fmla(0.6, u2(7), 0.7);
    let lk = look_of(b.tool, b.tip);
    let paper_rc = b.paper.clone();
    let mut tg = DabTarget { ink: lk.ink, paper: paper_rc.as_deref().map(|v| &v[..]), x0: b.paper_x0, y0: b.paper_y0, stride: b.paper_stride, restored: false, screen: &DOTS_SCREENS[b.screen as usize % DOTS_SCREENS_N], pass: None };
    let solid = b.solid;
    let dots = b.dots;
    let mut shadow: Option<Box<SolidShadow>> = if solid || dots { Some(b.shadow.take().unwrap_or_default()) } else { None };
    let inv = 1.0 / (rb * rb);
    let deposit = match pattern {
        TIP_SPRAY_MIST => 0.7,
        TIP_SPRAY_SPLATTER => 0.95,
        TIP_SPRAY_RINGS | TIP_SPRAY_FLECKS => 0.9,
        _ => 0.85,
    };
    for y in box_.y..box_.y + box_.h {
        let mut from = box_.x;
        while from < box_.x + box_.w {
            let (rx0, rx1) = match mask {
                None => (box_.x, box_.x + box_.w),
                Some(mk) => match tile_mask_run(mk, y, from, box_.x + box_.w) {
                    Some(run) => run,
                    None => break,
                },
            };
            from = rx1;
            let dy = y as f32 + 0.5 - cy;
            for x in rx0..rx1 {
                if c.px[(y * c.stride + x) as usize] <= tg.ink {
                    continue;
                }
                let dx = x as f32 + 0.5 - cx;
                let on = match pattern {
                    TIP_SPRAY_MIST => {
                        // a tiny dot, in the paper's stipple
                        let d = fmla(dx, dx, dy * dy).sqrt();
                        let a = bop * clampf(rb - d + 0.5, 0.0, 1.0);
                        a > stipple_at(x, y)
                    }
                    TIP_SPRAY_SPLATTER => {
                        // solid ink: the ragged splat, and its drip thinning to a point
                        let d = fmla(dx, dx, dy * dy).sqrt();
                        let th = dy.atan2(dx);
                        let edge = rb * (1.0 + 0.1 * (3.0 * th + p1).sin() + 0.08 * (7.0 * th + p2).sin() + 0.06 * (13.0 * th + p3).sin());
                        let mut inside = d < edge;
                        if !inside && drip {
                            let along = fmla(dx, ddx, dy * ddy);
                            if along > 0.0 && along < rb + drip_len {
                                let across = fmla(-dx, ddy, dy * ddx).abs();
                                let half = 0.35 * rb * (1.0 - along / (rb + drip_len));
                                inside = across < half.max(0.5);
                            }
                        }
                        inside && bop > 0.0
                    }
                    TIP_SPRAY_RINGS => {
                        let d = fmla(dx, dx, dy * dy).sqrt();
                        let a = bop * clampf(fmla(0.5, ring_w, 0.5) - (d - (rb - 0.5 * ring_w)).abs(), 0.0, 1.0);
                        a > 0.35
                    }
                    TIP_SPRAY_FLECKS => {
                        // a dash: within its width of the segment through the centre along its way
                        let along = fmla(dx, fx, dy * fy).clamp(-rb, rb);
                        let (ex, ey) = (dx - along * fx, dy - along * fy);
                        let d = fmla(ex, ex, ey * ey).sqrt();
                        bop * clampf(0.5 * fleck_w + 0.5 - d, 0.0, 1.0) > 0.4
                    }
                    _ => {
                        let q = 1.0 - fmla(dx, dx, dy * dy) * inv;
                        if q <= 0.0 {
                            false
                        } else {
                            // an even disc, a little denser toward its middle, its round edge soft over its last pixel
                            let d = (1.0 - q).sqrt() * rb;
                            let a = bop * fmla(0.35, q, 0.65) * clampf(rb - d + 0.5, 0.0, 1.0);
                            a > halftone_at(x + hx, y + hy)
                        }
                    }
                };
                if !on {
                    continue;
                }
                if solid {
                    put_px::<false, true, false>(&mut tg, c, x, y, deposit, deposit, 255, shadow.as_deref_mut());
                } else if dots {
                    put_px::<false, true, true>(&mut tg, c, x, y, deposit, deposit, 255, shadow.as_deref_mut());
                } else {
                    put_px::<false, false, false>(&mut tg, c, x, y, deposit, deposit, 255, None);
                }
            }
        }
    }
    if solid || dots {
        b.shadow = shadow;
    }
    box_
}

fn spacing_for(r: f32) -> f32 {
    (0.15 * r).max(0.5)
}

/// An upper bound on the work a brush whose largest radius is r (brush_max_radius) does walking a path len px long (the
/// lengths of the segments it bridges: one past 20,000 px draws nothing, brush_add): its dabs, the first at the start,
/// each counted as the pixels of the square around it and 32 more for its own reckoning. The dabs follow one another
/// along the path at spacing_for their radius, the spacing carried from segment to segment; a smaller dab is spaced
/// closer but covers fewer pixels by more than that, so the bound holds at any pressure. strokes_work_bound uses it.
pub fn brush_walk_work(r: f32, len: f64) -> f64 {
    let r = if r.is_finite() { r.max(0.5) } else { 0.5 };
    (len.max(0.0) / spacing_for(r) as f64 + 2.0) * dab_work(r)
}
/// One dab's work as brush_walk_work counts it: the pixels of the square around a dab of radius r, and 32 more.
fn dab_work(r: f32) -> f64 {
    let r = if r.is_finite() { r.max(0.5) } else { 0.5 };
    let side = 2.0 * r as f64 + 3.0;
    side * side + 32.0
}
/// The time a sample adds after the one before it, as the pooling clock (brush_add) and the Spray (spray_add) count it:
/// in signed 64-bit, as times read from a file may run backwards, and from 0 to POOL_GAP_MOST_MS (the Spray's 250 ms
/// too). strokes_work_bound sums it over a stroke.
pub fn brush_gap_ms(prev_t: u32, t: u32) -> i64 {
    (t as i64 - prev_t as i64).clamp(0, POOL_GAP_MOST_MS)
}
/// An upper bound on the work of a pooling pen's still dabs (brush_pools; brush_add) over a stroke whose gaps
/// (brush_gap_ms) sum to `ms`: one still dab for every POOL_STEP_MS the pen has stood at its spot, which only the gaps
/// add to (a still dab takes that much of it, and a new spot starts from none), each at most the stroke's largest
/// radius r (brush_max_radius, which counts the pool's growth), counted as brush_walk_work counts a dab. The dabs
/// of the pen's way are brush_walk_work's: spaced by their own radius, the pool's growth with it.
pub fn brush_pool_work(r: f32, ms: f64) -> f64 {
    (ms.max(0.0) / POOL_STEP_MS as f64).floor() * dab_work(r)
}
/// An upper bound on the work of the Spray's blots (spray_add) over a stroke of `samples` samples, drawn with pattern
/// `tip` and params `p`, whose gaps (brush_gap_ms) sum to `ms` and whose way sums to `len`: the touch's blot, then all
/// the samples owe at the most (spray_rate of their time at SPRAY_PER_MS with all of SPRAY_POOL_BOOST, at full
/// pressure, and of their way over the cloud's smallest radius), and never more than SPRAY_BLOTS_MOST a sample (what
/// is owed past them is dropped, never laid); each blot counted as a dab of its farthest reach (spray_blot_reach_most)
/// in the cloud's largest radius, as brush_walk_work counts a dab.
pub fn brush_spray_work(tip: u8, p: &ToolParams, dpi: f32, ms: f64, len: f64, samples: usize) -> f64 {
    let dpi = if dpi > 50.0 && dpi < 2000.0 { dpi } else { 300.0 }; // (as brush_begin takes it)
    let (lo, hi) = (sane(p.size_min_mm, 0.1, 12.0, 0.3), sane(p.size_max_mm, 0.1, 12.0, 0.5));
    // brush_dab's radius: the width at a pressure between the two, grown by the tilt up to tilt_size, never below 0.5;
    // spray_add divides the way by it, never by less than 1
    let r_lo = (mm_to_px(lo.min(hi), dpi) * 0.5).max(1.0);
    let r_hi = (mm_to_px(lo.max(hi) * (1.0 + sane(p.tilt_size, 0.0, 4.0, 0.0)), dpi) * 0.5).max(0.5);
    let per_ms = (SPRAY_PER_MS * (1.0 + SPRAY_POOL_BOOST)) as f64;
    let owed = 1.0 + spray_rate(tip) as f64 * (ms.max(0.0) * per_ms + len.max(0.0) / r_lo as f64);
    owed.min(SPRAY_BLOTS_MOST as f64 * samples as f64) * dab_work(spray_blot_reach_most(tip, r_hi, dpi))
}

/// The work a cell stroke with feel p and these points does (cells_add, point by point), counted exactly as
/// brush_walk_work counts a dab: each cell filled as the square around a dab of half the cell's side, and 32 more.
/// The cells are the walk's own: the first point's, then for each next point the walk bridges (cells_bridged) the
/// cells of the line from the previous point's cell to its own, the previous one left out; a cell walked twice is
/// counted twice. A cell's pixels are at most its side rounded up and one more each way, inside that square.
/// strokes_work_bound uses it for cell strokes, whose reach (brush_max_radius) is not their dabs'.
pub fn brush_cells_work(p: &ToolParams, pts: &[PenSample], dpi: f32) -> f64 {
    let pitch = brush_cell_pitch(p, dpi) as f64;
    let mut cells = if pts.is_empty() { 0.0f64 } else { 1.0 };
    for q in pts.windows(2) {
        if cells_bridged(&q[0], &q[1]) {
            let (di, dj) = (cell_of(q[1].x, pitch) - cell_of(q[0].x, pitch), cell_of(q[1].y, pitch) - cell_of(q[0].y, pitch));
            cells += di.abs().max(dj.abs()) as f64;
        }
    }
    // (the side as the dab log has it: half the pitch in f32, doubled)
    let side = fmla(2.0, (0.5 * pitch) as f32 as f64, 3.0);
    cells * fmla(side, side, 32.0)
}

// ---- cells (pixel art, issue #406: TIP_BALLPOINT_CELLS) ----

// Whether a cell stroke's walk bridges the step from sample a to sample b: a jump past 20000 px is not bridged, as
// brush_add's. cells_add and brush_cells_work both ask it, so the work counted is the work done.
#[inline]
fn cells_bridged(a: &PenSample, b: &PenSample) -> bool {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    fmla(dx, dx, dy * dy).sqrt() <= 20000.0
}

// brush_add for a cell stroke: the first point fills its cell; each next one the cells of the 8-connected line from
// the previous point's cell to its own, that one left out (it is filled already). The walk depends on the cells
// alone, so a stroke drawn from any of its points on (a compaction piece's brush) fills what the whole stroke fills
// there. A jump past 20000 px is not bridged, as brush_add's.
fn cells_add(b: &mut BrushState, c: &mut Canvas, s: &PenSample) -> Rect {
    let pitch = brush_cell_pitch(&b.params, b.dpi) as f64;
    let to = (cell_of(s.x, pitch), cell_of(s.y, pitch));
    let mut dirty = RECT_EMPTY;
    if !b.have_prev {
        dirty = cell_fill(b, c, to.0, to.1, pitch, s);
    } else {
        if cells_bridged(&b.prev, s) {
            let from = (cell_of(b.prev.x, pitch), cell_of(b.prev.y, pitch));
            let (di, dj) = (to.0 - from.0, to.1 - from.1);
            let n = di.abs().max(dj.abs());
            // (k / n of the way, rounded half up, in whole cells: a row or a column is every cell along it)
            let step = |d: i64, k: i64| (2 * d * k + n).div_euclid(2 * n);
            for k in 1..=n {
                dirty = rect_union(dirty, cell_fill(b, c, from.0 + step(di, k), from.1 + step(dj, k), pitch, s));
            }
        }
    }
    b.prev = *s;
    b.have_prev = true;
    dirty
}

// One cell (i, j) of a cell stroke: its pixels inside the canvas's clip (and the mask's marked tiles) filled with
// the stroke's gray, darker only, or for white ink painted white (erase mode, whatever the paper). The rect it
// covers in the clip; nothing for a level of 0, as a dab of no opacity draws nothing. Dry: the rect alone (and the
// dab log, a dab the cell's size at its centre).
fn cell_fill(b: &mut BrushState, c: &mut Canvas, i: i64, j: i64, pitch: f64, s: &PenSample) -> Rect {
    let level = brush_cell_level(&b.params);
    if level == 0 {
        return RECT_EMPTY;
    }
    let r = rect_intersect(cell_rect(i, j, pitch), c.clip);
    if b.dry {
        if let Some(log) = b.dab_log.as_mut() {
            let m = PenSample { x: ((i as f64 + 0.5) * pitch) as f32, y: ((j as f64 + 0.5) * pitch) as f32, ..*s };
            log.push((m, (0.5 * pitch) as f32, b.nib_c, b.nib_s));
        }
        return r;
    }
    let mask_rc = b.mask.clone();
    let mask = mask_rc.as_deref();
    if rect_is_empty(r) || mask.is_some_and(|m| !tile_mask_hits(m, r)) {
        return r;
    }
    let gray = brush_cell_gray(level);
    let mut restored = false;
    for y in r.y..r.y + r.h {
        let mut from = r.x;
        while from < r.x + r.w {
            let (x0, x1) = match mask {
                None => (r.x, r.x + r.w),
                Some(m) => match tile_mask_run(m, y, from, r.x + r.w) {
                    Some(run) => run,
                    None => break,
                },
            };
            from = x1;
            let at = (y * c.stride + x0) as usize;
            let row = &mut c.px[at..at + (x1 - x0) as usize];
            if !b.erase {
                for v in row.iter_mut() {
                    *v = (*v).min(gray);
                }
                continue;
            }
            // White cells are solid white, the paper's lines and pictures included (the owner's ruling of 2026-12-07):
            // unlike other white ink, which gives the paper back, a cell stroke's paints 255, so a white cell, and
            // the white base under a gray one, is the same on any paper.
            restored |= row.iter().any(|&v| v != 255);
            row.fill(255);
        }
    }
    if restored {
        b.restored = true;
    }
    r
}

// Where a dab's pixels go: ink deposited, or for an erase stroke the paper restored.
struct DabTarget<'a> {
    ink: u8,
    /// erase: None = white
    paper: Option<&'a [u8]>,
    x0: i32,
    y0: i32,
    stride: i32,
    /// erase: set once a pixel is lightened
    restored: bool,
    /// a dotted stroke's screen (DOTS_SCREENS)
    screen: &'static [u8; 64],
    /// a stroke drawn a pass at a time (the highlighter's, issue #432: brush_one_pass): the dab's number and leg, so
    /// each pass of the stroke over a pixel composes from the pixel before the stroke (SolidShadow::pass_px)
    pass: Option<(u32, u8)>,
}

// One pixel of a dab, the only place a dab writes one: a is the dab's own coverage, ad its share
// once the spacing is compensated (what the deposit uses). An erase dab restores toward paper, the
// paper under the pixel (stamp_as reads it).
// A solid stroke's pixel (SOLID, with its shadow): the Smooth deposit goes into the shadow, by
// canvas_deposit_px_in's very arithmetic, and the pixel becomes 0 once that is SOLID_STEP or more below what the
// pixel was before the stroke (the canvas holds it until then); 0 stays 0.
// An erase stroke at Solid (ERASE and SOLID) over a solid stroke's black (0 where the paper is not): the mirror of
// it. The restore Smooth would make goes into the shadow, by canvas_restore_px_in's arithmetic, and the pixel takes
// its paper whole once that is SOLID_STEP or more above 0; until then it stays 0. So white ink or the precise
// eraser over solid ink leaves black or the paper, never a half restored gray rim. Every other pixel is restored as
// with Smooth.
// A dotted stroke's pixel (SOLID and DOTS, Gray ink at Dots, #418): the solid deposit with its screen's dither for its
// threshold, the pixel 0 once the shadow's Smooth value is at or below its share of the pixel before the stroke
// (dots_black). An erase stroke over dots is the one above: a dot is a black pixel like a solid stroke's.
#[inline(always)]
fn put_px<const ERASE: bool, const SOLID: bool, const DOTS: bool>(t: &mut DabTarget, c: &mut Canvas, x: i32, y: i32, ad: f32, a: f32, paper: u8, sh: Option<&mut SolidShadow>) {
    if SOLID && ERASE {
        let at = (y * c.stride + x) as usize;
        if c.px[at] == 0 && paper != 0 {
            let Some(sh) = sh else { return };
            let sm = sh.px(c, x, y);
            if *sm < paper {
                if a >= 0.999 {
                    *sm = paper;
                } else {
                    let v = (fmla((paper - *sm) as f32, ad, *sm as f32) + 0.5) as i32;
                    if v > *sm as i32 {
                        *sm = if v < paper as i32 { v as u8 } else { paper };
                    }
                }
            }
            if *sm as i32 >= SOLID_STEP {
                c.px[at] = paper;
                t.restored = true;
            }
            return;
        }
    }
    if SOLID && !ERASE {
        let at = (y * c.stride + x) as usize;
        let was = c.px[at];
        let Some(sh) = sh else { return };
        if was == 0 {
            return;
        }
        let sm = match t.pass {
            Some((k, leg)) => sh.pass_px(c, x, y, k, leg),
            None => sh.px(c, x, y),
        };
        if *sm <= t.ink {
            return;
        }
        let v = (fmla(-((*sm - t.ink) as f32), ad, *sm as f32) + 0.5) as i32;
        if v < *sm as i32 {
            *sm = v as u8;
        }
        let black = if DOTS { dots_black(was, *sm, x, y, t.screen) } else { was as i32 - *sm as i32 >= SOLID_STEP };
        if black {
            c.px[at] = 0;
        }
        return;
    }
    if !ERASE {
        if let (Some((k, leg)), Some(sh)) = (t.pass, sh) {
            // a stroke drawn a pass at a time: the pass composes in the shadow, from the pixel before the stroke, by
            // canvas_deposit_px_in's arithmetic, and the pixel is the darkest any pass made it
            let sm = sh.pass_px(c, x, y, k, leg);
            if *sm > t.ink {
                let v = (fmla(-((*sm - t.ink) as f32), ad, *sm as f32) + 0.5) as i32;
                if v < *sm as i32 {
                    *sm = v as u8;
                }
            }
            let at = (y * c.stride + x) as usize;
            if *sm < c.px[at] {
                c.px[at] = *sm;
            }
            return;
        }
        // (stamp_as clips the dab's box to the canvas's clip, so every pixel here is inside it)
        canvas_deposit_px_in(c, x, y, t.ink, ad);
        return;
    }
    let at = (y * c.stride + x) as usize;
    let was = c.px[at];
    // Full coverage lands exactly on the paper: the spacing-compensated share alone would leave
    // the pixel one level short of it.
    canvas_restore_px_in(c, x, y, paper, if a >= 0.999 { 1.0 } else { ad });
    if c.px[at] != was {
        t.restored = true;
    }
}

// The erase fast path's part of a row: pixels x0..x1 of row y become the lighter of themselves
// and the paper, which is what put_px makes of a pixel the dab covers fully.
fn restore_span(t: &mut DabTarget, c: &mut Canvas, y: i32, x0: i32, x1: i32) {
    let at = (y * c.stride + x0) as usize;
    let n = (x1 - x0 + 1) as usize;
    let row = &mut c.px[at..at + n];
    let mut changed: u8 = 0;
    match t.paper {
        None => {
            for v in row.iter_mut() {
                changed |= !*v;
                *v = 255;
            }
        }
        Some(paper) => {
            let pat = ((y - t.y0) as isize * t.stride as isize + (x0 - t.x0) as isize) as usize;
            let pp = &paper[pat..pat + n];
            for (v, p) in row.iter_mut().zip(pp) {
                let m = if *v > *p { *v } else { *p };
                changed |= m ^ *v;
                *v = m;
            }
        }
    }
    if changed != 0 {
        t.restored = true;
    }
}

// The fast path covers dabs up to this core radius: there the margin it leaves (below) is over
// twenty times the float rounding of the per-pixel distance. The largest dab the parameter ranges
// allow at 300 dpi has a radius of 354 px.
const SPAN_MAX_R: f32 = 512.0;

// The spacing-compensated share of a dab's opacity a when n dabs cover a pixel: 1 - (1 - a)^(1/n),
// remembered by its exact inputs. Within a dab most pixels repeat a few values (a textured core has
// one per tooth level), and the stroke's next dabs mostly share its 1/n, so powf runs a few hundred
// times a dab instead of once a pixel; the same inputs give the same bits, so pages draw byte for byte
// as before. On the Kindle a dense marker page drew 14% faster (Apple's powf is cheap enough that a
// Mac gains nothing; the Kindle's is not).
const SHARE_SLOTS: usize = 512;

struct ShareMemo {
    key: [u64; SHARE_SLOTS],
    val: [f32; SHARE_SLOTS],
}
thread_local! {
    // (each process and thread has its own: a forked child starts with a copy, still right)
    static SHARE: std::cell::UnsafeCell<ShareMemo> = const {
        std::cell::UnsafeCell::new(ShareMemo { key: [0; SHARE_SLOTS], val: [0.0; SHARE_SLOTS] })
    };
}
#[inline(always)]
fn share(m: &mut ShareMemo, a: f32, inv_n: f32) -> f32 {
    // (a > 0.002 here, so no key is 0, the empty slot's)
    let (ab, nb) = (a.to_bits(), inv_n.to_bits());
    let key = (ab as u64) << 32 | nb as u64;
    let i = ((ab ^ nb.rotate_left(13)).wrapping_mul(0x9E37_79B1) >> 23) as usize & (SHARE_SLOTS - 1);
    if m.key[i] == key {
        return m.val[i];
    }
    let v = 1.0 - (1.0 - a.min(0.999)).powf(inv_n);
    m.key[i] = key;
    m.val[i] = v;
    v
}

// One dab, and its radius (what spaces the next). `erase`, `dry`, `solid` and `dots` are constants at each call
// (stamp), so each gets a copy of its own: the ink copy is the dab as it was before erase strokes, with no erase
// test left in its pixel loop, and no solid or dotted one (Ink edges and Gray ink at Smooth: as before 2.3). DOTS
// comes only with SOLID (a dotted stroke is drawn as a solid one, its threshold the page's dither: put_px).
// (Every `a * b + c` of the C that clang contracts is an fmla: PORTING.md, Floating point. The sites
// were read off the C build's IR, one by one.)
#[inline(always)]
fn stamp_as<const ERASE: bool, const DRY: bool, const SOLID: bool, const DOTS: bool>(b: &mut BrushState, c: &mut Canvas, s: &PenSample) -> (Rect, f32) {
    let mut r = 0.0f32;
    let mut op = 0.0f32;
    brush_dab(b.tool, &b.params, s, b.dpi, &mut r, &mut op);
    if b.pool_k > 0.0 && op > 0.0 {
        // real ink pooling (brush_add): the dab spreads and darkens toward the ink's black
        r *= fmla(pool_grow(b.tool, b.tip), b.pool_k, 1.0);
        op = fmla(1.0 - op, b.pool_k, op);
    }
    let idx = b.dab_index;
    b.dab_index = b.dab_index.wrapping_add(1);
    let mut lk = look_of(b.tool, b.tip);
    // White ink in the Spray's texture: its tool's first tip with a hard edge a pixel past the ink's, at full strength
    // and with no grain, as the Spray lays its dots (each at full strength, out to the blot's very edge): so it takes
    // them out whole, where a soft rim or a lighter touch would leave the dots the fewest dabs reach.
    let hard = ERASE && lk.stipple;
    if hard {
        lk = ToolLook { rim: 0.0, ..look_of(b.tool, TIP_FIRST) };
        r += 1.0;
        if op > 0.0 {
            op = 1.0;
        }
    }
    // Calligraphy: the nib follows the pen's lean, lightly smoothed along the stroke (about
    // 1.5 mm), so sensor noise does not wobble the edge. Updated for every dab, inked or not.
    // (the italic nib at its fixed angle, 40 degrees in the fountain pen's first tip, and a fixed edge, the
    // highlighter's, independent of the pen's lean: the tip's axis)
    let (mut nca, mut nsa) = lk.axis;
    if lk.nib == NibKind::BroadEdge {
        let (c2, s2) = nib_target(&b.params, b.tip, s.tilt_x, s.tilt_y);
        if !b.nib_init {
            b.nib_init = true;
            b.nib_c = c2;
            b.nib_s = s2;
        } else {
            let k = 1.0 - (-spacing_for(r) / mm_to_px(1.5, b.dpi)).exp();
            let nc = fmla(c2 - b.nib_c, k, b.nib_c);
            let ns = fmla(s2 - b.nib_s, k, b.nib_s);
            let l = fmla(nc, nc, ns * ns).sqrt();
            if l > 1e-3 {
                b.nib_c = nc / l;
                b.nib_s = ns / l;
            } else {
                b.nib_c = c2;
                b.nib_s = s2;
            }
        }
        let a = 0.5 * b.nib_s.atan2(b.nib_c);
        nca = a.cos();
        nsa = a.sin();
    }
    if op <= 0.0 {
        return (RECT_EMPTY, r);
    }
    let grain = sane(b.params.grain, 0.0, 1.0, 0.0);
    let rough = r * lk.rough * grain;
    // Charcoal dust: loose specks up to this far past the edge, fixed to the paper.
    let dust_w = if lk.dust > 0.0 { r * 0.40 } else { 0.0 };
    let reach = if lk.graphite { (rough * 0.5).max(dust_w) } else { 0.0 };
    let box_ = rect_intersect(rect_from_points(s.x, s.y, s.x, s.y, r + 1.0 + reach), c.clip);
    if DRY {
        return (box_, r); // where it would draw, and nothing drawn (BrushState.dry)
    }
    // A dab outside the clip, or in no marked tile of a mask (BrushState.mask), draws nothing: what
    // only its pixels need is not worked out (a powf or two a dab, most of a page's dabs when a small
    // region is drawn again). With a mask, a dab draws a row's pixels in its tiles a run at a time.
    let mask_rc = b.mask.clone();
    let mask = mask_rc.as_deref();
    if rect_is_empty(box_) || mask.is_some_and(|m| !tile_mask_hits(m, box_)) {
        return (box_, r);
    }
    let pr = if grain > 0.0 { brush_pressure(&b.params, s.pressure) } else { 0.0 };
    if lk.jitter > 0.0 {
        let j = (hash2(b.seed, idx) & 0xFFFF) as f32 / 65535.0 - 0.5;
        op = clampf(op * fmla(2.0 * j * lk.jitter, grain, 1.0), 0.0, 1.0);
    }
    // Spacing compensation: about 2r/spacing dabs cover a pixel on the stroke's spine, so
    // each dab deposits the fraction that composes to `op` overall.
    // (A nib only overlaps itself across its narrow axis: its ratio of the round tip.)
    let nib_ratio = if lk.nib == NibKind::Italic { ITALIC_RATIO } else { BROAD_RATIO };
    let n = (2.0 * r * (if lk.nib != NibKind::None { nib_ratio } else { 1.0 }) / spacing_for(r)).max(1.0);
    let inv_n = 1.0 / n;
    let g_eff = if hard { 0.0 } else { grain * fmla(-0.5f32, pr, 1.0) };
    let r_in = fmla(r, 1.0 - lk.rim, -0.5).max(0.0);
    let r_out = r + 0.5;
    // Graphite: light pressure only reaches the peaks of the tooth, pressing harder fills the
    // valleys; the stroke edge follows the tooth too, so it is ragged instead of a smooth tube.
    let thr = grain * fmla(-lk.fill, pr, 0.80);
    let edge_w = (r * lk.edge).max(0.9);
    // (the paper is shared with whoever made it: a count taken for the dab, not a copy)
    let paper_rc = b.paper.clone();
    // (one stroke, one tone: the highlighter's passes, issue #432)
    let pass = if !ERASE && brush_one_pass(b.tool, b.tip) && !one_pass_off() { Some((idx, b.pass_leg)) } else { None };
    let mut tg = DabTarget { ink: lk.ink, paper: paper_rc.as_deref().map(|v| &v[..]), x0: b.paper_x0, y0: b.paper_y0, stride: b.paper_stride, restored: false, screen: &DOTS_SCREENS[b.screen as usize % DOTS_SCREENS_N], pass };
    let seed = b.seed;
    let tooth: &[u8] = TOOTH.get_or_init(tooth_init);
    // A smooth dab's fully covered pixels all have the same opacity. Work out their
    // spacing compensation once; edges and textured pixels keep the exact formula below.
    let core_ad = if !lk.graphite && g_eff <= 0.0 { 1.0 - (1.0 - op.min(0.999)).powf(inv_n) } else { 0.0 };
    // Erase fast path: a round dab (no nib, not graphite) with no grain at full opacity gives
    // every pixel of its core full coverage, so a row's core is restored in one pass (restore_span)
    // and the per-pixel loop skips it. The span stops a pixel short of the core's edge at both
    // ends, on rows whose core is wider than 4 px: its pixels are then at squared distance below
    // r_in^2 - 3, more than 1.4 / r_in inside the core, where the per-pixel path's float distance
    // cannot reach r_in, so it would have given each of them alpha 1 too. Byte for byte the same
    // (tests/test_erase.c compares the two).
    // SAFETY: the memo is this thread's own and stamp_as never runs inside itself, so this is the
    // only reference to it while the dab is drawn.
    let memo: &mut ShareMemo = SHARE.with(|m| unsafe { &mut *m.get() });
    // (a solid stroke's shadow, out of the brush while the dab draws, back at its end; a stroke drawn a pass at a time
    // has one too, whose pixels are each pass's)
    let mut shadow: Option<Box<SolidShadow>> = if SOLID || pass.is_some() { Some(b.shadow.take().unwrap_or_default()) } else { None };
    // A round dab draws nothing past this far from its centre (a textured one's tooth and dust reach
    // further, by at most half its roughness and the dust's width; a nib's shape is not round): each
    // row visits only the pixels within it, plus a pixel's margin that no rounding can cross, and the
    // pixels it skips are ones the test below would have skipped too.
    let round = lk.nib == NibKind::None;
    let reach_r = r_out + if lk.graphite { 0.5 * rough + dust_w } else { 0.0 } + 1.0;
    let spans = ERASE
        && BRUSH_ERASE_SPANS.load(Ordering::Relaxed)
        && !lk.graphite
        && lk.nib == NibKind::None
        && g_eff <= 0.0
        && op >= 0.999
        && r_in <= SPAN_MAX_R;
    'rows: for y in box_.y..box_.y + box_.h {
        // The row in one run, or with a mask a run of its marked tiles at a time (each pixel the same
        // either way: nothing below depends on where a run starts or ends).
        let mut from = box_.x;
        while from < box_.x + box_.w {
            let (rx0, rx1) = match mask {
                None => (box_.x, box_.x + box_.w),
                Some(m) => match tile_mask_run(m, y, from, box_.x + box_.w) {
                    Some(run) => run,
                    None => break,
                },
            };
            from = rx1;
            // Erase: the row, and the paper under it ((x, y) is inside the clip, stamp's box being
            // clipped to it, so the paper covers it).
            let row_at = y * c.stride;
            let prow: isize = if ERASE && tg.paper.is_some() { (y - tg.y0) as isize * tg.stride as isize } else { 0 };
            let dy = y as f32 + 0.5 - s.y;
            let mut sx0 = rx1; // the row's core span (none: x never gets there)
            let mut sx1 = sx0;
            let q = if spans { fmla(r_in, r_in, -(dy * dy)) } else { 0.0 };
            if q > 4.0 {
                let hw = q.sqrt();
                let mut a0 = (s.x - 0.5 - hw).ceil() as i32 + 1;
                let mut a1 = (s.x - 0.5 + hw).floor() as i32 - 1;
                if a0 < rx0 {
                    a0 = rx0;
                }
                if a1 > rx1 - 1 {
                    a1 = rx1 - 1;
                }
                if a0 <= a1 {
                    restore_span(&mut tg, c, y, a0, a1);
                    sx0 = a0;
                    sx1 = a1;
                }
            }
            // (the C moves x itself to hop over the span: here the hop is the next x to look at)
            let (mut xa, mut xb) = (rx0, rx1);
            if round {
                let q = fmla(reach_r, reach_r, -(dy * dy));
                if q <= 0.0 {
                    continue 'rows; // (the whole row is more than reach_r from the centre)
                }
                let hw = q.sqrt() + 1.0;
                xa = xa.max((s.x - 0.5 - hw).floor() as i32);
                xb = xb.min((s.x - 0.5 + hw).ceil() as i32 + 1);
            }
            let mut next_x = xa;
            for x in xa..xb {
                if x < next_x {
                    continue;
                }
                let mut paper: u8 = 255;
                if ERASE {
                    if x == sx0 {
                        next_x = sx1 + 1;
                        continue;
                    }
                    // A pixel already at its paper (or lighter) stays as it is (canvas_restore_px), so
                    // its coverage need not be worked out: most of a scrub goes over pixels its earlier
                    // dabs restored.
                    if let Some(pp) = tg.paper {
                        paper = pp[(prow + (x - tg.x0) as isize) as usize];
                    }
                    if c.px[(row_at + x) as usize] >= paper {
                        continue;
                    }
                } else if c.px[(row_at + x) as usize] <= tg.ink {
                    // Deposit only darkens toward the tool's ink. Existing black PDF marks and
                    // fully inked pixels cannot change, whatever the dab's shape or texture.
                    continue;
                }
                let dx = x as f32 + 0.5 - s.x;
                let mut d = fmla(dx, dx, dy * dy).sqrt();
                let a: f32;
                if lk.graphite {
                    let t = if lk.coarse {
                        fmla(0.78f32, tooth_at(tooth, x >> 1, y >> 1), 0.22 * tooth_at(tooth, x, y))
                    } else {
                        tooth_at(tooth, x, y)
                    };
                    let de = fmla(0.5 - t, rough, d); // peaks pick up graphite a little further out
                    if de >= r_out {
                        if dust_w <= 0.0 || de >= r_out + dust_w {
                            continue;
                        }
                        // A speck where the paper catches it: rarer further from the edge.
                        let chance = lk.dust * (1.0 - (de - r_out) / dust_w);
                        let h = (hash2((x as u32).wrapping_mul(7).wrapping_add(seed), (y as u32).wrapping_mul(13).wrapping_add(0xD057)) & 0xFFFF) as f32 / 65535.0;
                        if h >= chance {
                            continue;
                        }
                        let a = op * 0.75 * fmla(0.5f32, t, 0.5);
                        let ad = share(memo, a, inv_n);
                        put_px::<ERASE, SOLID, DOTS>(&mut tg, c, x, y, ad, a, paper, shadow.as_deref_mut());
                        continue;
                    }
                    let prof = clampf((r_out - de) / edge_w, 0.0, 1.0);
                    let lo = thr - lk.band;
                    let hi = thr + lk.band;
                    let mut k = clampf((t - lo) / (hi - lo), 0.0, 1.0);
                    k = (k * k) * fmla(-2.0f32, k, 3.0);
                    a = op * prof * lerpf(1.0, k, grain);
                } else {
                    if lk.nib == NibKind::Italic {
                        // Italic nib at 40 degrees, 4.5:1: the distance is measured in the nib's frame.
                        let u = fmla(dx, nca, dy * nsa);
                        let v = fmla(-dx, nsa, dy * nca) / ITALIC_RATIO;
                        d = fmla(u, u, v * v).sqrt();
                    } else if lk.nib == NibKind::BroadEdge || lk.nib == NibKind::FixedEdge {
                        // A flat, square-cut nib (a superellipse): crisp angled ends like a real
                        // broad-edge pen, hairlines along the edge, full width across it.
                        let u = fmla(dx, nca, dy * nsa);
                        let v = fmla(-dx, nsa, dy * nca) / BROAD_RATIO;
                        let u2 = u * u;
                        let v2 = v * v;
                        d = fmla(u2, u2, v2 * v2).sqrt().sqrt();
                    }
                    if d >= r_out {
                        continue;
                    }
                    let mut prof = if d <= r_in { 1.0 } else { (r_out - d) / (r_out - r_in) };
                    if lk.core > 0.0 {
                        prof = (prof * fmla(lk.core, 1.0 - d / r_out, 1.0)).min(1.0);
                    }
                    let mut aa = op * prof;
                    if g_eff > 0.0 {
                        let v = 1.0 - tooth_at(tooth, x, y);
                        aa *= clampf(fmla(-(g_eff * 1.4 * v), v, 1.0), 0.0, 1.0);
                    }
                    a = aa;
                }
                if a <= 0.002 {
                    continue;
                }
                let ad = if !lk.graphite && g_eff <= 0.0 && a == op { core_ad } else { share(memo, a, inv_n) };
                put_px::<ERASE, SOLID, DOTS>(&mut tg, c, x, y, ad, a, paper, shadow.as_deref_mut());
            }
        }
    }
    if tg.restored {
        b.restored = true;
    }
    if SOLID || pass.is_some() {
        b.shadow = shadow;
    }
    (box_, r)
}

/// The Shader's grays (issue #400): the panel shows 16, one every WASH_STEP of the canvas's 255 (a value v shows as
/// the level v >> 4), so the wash lays only those, a pixel's value v as the level below it or the one above, by an
/// ordered dither fixed to the page (halftone_at) in proportion: one even tone on the panel, where a smooth fade
/// would show bands a level apart, and in every picture of the page the same pixels.
const WASH_STEP: f32 = 17.0;
#[inline(always)]
fn wash_level(v: f32, x: i32, y: i32) -> u8 {
    let l = clampf(v, 0.0, 255.0) / WASH_STEP;
    let lo = l.floor();
    let k = if l - lo > halftone_at(x, y) { lo + 1.0 } else { lo };
    (k * WASH_STEP).min(255.0) as u8
}

/// One dab of the Shader (issue #400): a soft round tip, its outer `rim` of the radius fading on a smoothstep, whose
/// coverage a (the dab's opacity, the fade, and the paper's tooth where Pen feel gives it grain) takes a pixel from
/// what it was before the stroke, b, to b - (b - ink) a: a multiply toward black, so black stays black, writing
/// under the wash stays as dark as it was, and a stroke over another darkens it again. The value before the stroke
/// is the stroke's shadow's (SolidShadow, copied from the canvas as the stroke first reaches a tile), so a pixel
/// takes the most any dab of the stroke covers it, never their sum: a stroke that goes over itself, or a slow one
/// whose dabs crowd, keeps one even tone. Each pixel then becomes the darker of itself and that value in the panel's
/// grays (wash_level), so the dabs may come in any order, live or replayed, whole, in tiles or in compaction's
/// pieces (which share the shadow), and give the same pixels. Its box and radius are stamp_as's for the tool (what a
/// dry brush measures). With Gray ink at Dots (DOTS, #418) a pixel is black once the wash's gray there, b - (b - ink) a
/// before wash_level puts it in the panel's grays, is at its threshold against b in the stroke's screen (dots_black's
/// rule), and keeps its value otherwise: as a pixel takes the most any dab covers it, it is black once any dab's gray
/// is at the threshold, in any order. So the wash's share of black pixels is its coverage, a light wash sparse dots, a
/// firmer one denser, and a second wash on another screen darkens it again as Smooth's does. (Its panel grays are left
/// out of the rule: they are a dither of their own on the page's screen, and the dots would keep only their 16 steps.)
fn stamp_wash<const DOTS: bool>(b: &mut BrushState, c: &mut Canvas, s: &PenSample) -> (Rect, f32) {
    let mut r = 0.0f32;
    let mut op = 0.0f32;
    brush_dab(b.tool, &b.params, s, b.dpi, &mut r, &mut op);
    b.dab_index = b.dab_index.wrapping_add(1);
    if op <= 0.0 {
        return (RECT_EMPTY, r);
    }
    let box_ = rect_intersect(rect_from_points(s.x, s.y, s.x, s.y, r + 1.0), c.clip);
    let mask_rc = b.mask.clone();
    let mask = mask_rc.as_deref();
    if rect_is_empty(box_) || mask.is_some_and(|m| !tile_mask_hits(m, box_)) {
        return (box_, r);
    }
    let lk = look_of(b.tool, b.tip);
    let ink = lk.ink as f32;
    let r_in = fmla(r, 1.0 - lk.rim, -0.5).max(0.0);
    let r_out = r + 0.5;
    let grain = sane(b.params.grain, 0.0, 1.0, 0.0);
    let g_eff = if grain > 0.0 { grain * fmla(-0.5f32, brush_pressure(&b.params, s.pressure), 1.0) } else { 0.0 };
    let tooth: &[u8] = TOOTH.get_or_init(tooth_init);
    let screen = &DOTS_SCREENS[b.screen as usize % DOTS_SCREENS_N];
    let mut shadow = b.shadow.take().unwrap_or_default();
    for y in box_.y..box_.y + box_.h {
        let dy = y as f32 + 0.5 - s.y;
        let q = fmla(r_out + 1.0, r_out + 1.0, -(dy * dy));
        if q <= 0.0 {
            continue; // (the whole row is past the tip's reach)
        }
        let hw = q.sqrt() + 1.0;
        let (xa, xb) = ((s.x - 0.5 - hw).floor() as i32, (s.x - 0.5 + hw).ceil() as i32 + 1);
        let mut from = box_.x.max(xa);
        let end = (box_.x + box_.w).min(xb);
        while from < end {
            let (rx0, rx1) = match mask {
                None => (from, end),
                Some(m) => match tile_mask_run(m, y, from, end) {
                    Some(run) => run,
                    None => break,
                },
            };
            from = rx1;
            for x in rx0..rx1 {
                let at = (y * c.stride + x) as usize;
                let now = c.px[at];
                if now as f32 <= ink {
                    continue; // (as dark as the wash makes anything: black ink and fully inked pixels stay)
                }
                let dx = x as f32 + 0.5 - s.x;
                let d = fmla(dx, dx, dy * dy).sqrt();
                if d >= r_out {
                    continue;
                }
                let t = if d <= r_in { 1.0 } else { (r_out - d) / (r_out - r_in) };
                let mut a = op * (t * t) * fmla(-2.0f32, t, 3.0);
                if g_eff > 0.0 {
                    let v = 1.0 - tooth_at(tooth, x, y);
                    a *= clampf(fmla(-(g_eff * 1.4 * v), v, 1.0), 0.0, 1.0);
                }
                if a <= 0.002 {
                    continue;
                }
                let was = *shadow.px(c, x, y) as f32;
                if was <= ink {
                    continue;
                }
                let gray = fmla(-(was - ink), a, was);
                if DOTS {
                    let b = screen[((y & 7) * 8 + (x & 7)) as usize] as f32;
                    if gray * 128.0 <= fmla(2.0, b, 1.0) * was {
                        c.px[at] = 0;
                    }
                    continue;
                }
                let v = wash_level(gray, x, y);
                if v < now {
                    c.px[at] = v;
                }
            }
        }
    }
    b.shadow = Some(shadow);
    (box_, r)
}

fn stamp(b: &mut BrushState, c: &mut Canvas, s: &PenSample) -> (Rect, f32) {
    if b.dry {
        let out = stamp_as::<false, true, false, false>(b, c, s);
        let (nc, ns) = (b.nib_c, b.nib_s);
        if let Some(log) = b.dab_log.as_mut() {
            log.push((*s, out.1, nc, ns));
        }
        return out;
    }
    if b.erase && b.solid {
        stamp_as::<true, false, true, false>(b, c, s)
    } else if b.erase {
        stamp_as::<true, false, false, false>(b, c, s)
    } else if b.tool == TOOL_SHADER {
        if b.dots {
            stamp_wash::<true>(b, c, s)
        } else {
            stamp_wash::<false>(b, c, s)
        }
    } else if b.solid {
        stamp_as::<false, false, true, false>(b, c, s)
    } else if b.dots {
        // (Gray ink at Dots, #418: the solid deposit with the stroke's screen for its threshold)
        stamp_as::<false, false, true, true>(b, c, s)
    } else {
        stamp_as::<false, false, false, false>(b, c, s)
    }
}

fn interp(a: &PenSample, b: &PenSample, t: f32) -> PenSample {
    PenSample {
        x: lerpf(a.x, b.x, t),
        y: lerpf(a.y, b.y, t),
        pressure: lerpf(a.pressure, b.pressure, t),
        tilt_x: lerpf(a.tilt_x, b.tilt_x, t),
        tilt_y: lerpf(a.tilt_y, b.tilt_y, t),
        // In signed 64-bit: times read from a file may run backwards.
        t_ms: ((a.t_ms as i64) + (((b.t_ms as i64 - a.t_ms as i64) as f64) * t as f64) as i64) as u32,
    }
}

/// Input smoothing (exponential, distance-aware). amount = ToolParams.smoothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Smoother {
    pub init: bool,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
}
pub fn smoother_reset(s: &mut Smoother) {
    *s = Smoother::default();
}

pub fn smoother_apply(s: &mut Smoother, amount: f32, io: &mut PenSample) {
    let amount = clampf(amount, 0.0, 1.0);
    if !s.init || amount <= 0.0 {
        s.init = true;
        s.x = io.x;
        s.y = io.y;
        s.pressure = io.pressure;
        return;
    }
    let dx = io.x - s.x;
    let dy = io.y - s.y;
    let dist = fmla(dx, dx, dy * dy).sqrt();
    // Strong smoothing for slow, careful motion; quick strokes follow closely.
    let alpha = clampf(fmla(-0.85f32, amount, 1.0) + dist / 60.0, 0.08, 1.0);
    s.x = fmla(dx, alpha, s.x);
    s.y = fmla(dy, alpha, s.y);
    s.pressure = fmla(io.pressure - s.pressure, alpha.max(0.5), s.pressure);
    io.x = s.x;
    io.y = s.y;
    io.pressure = s.pressure;
}

#[cfg(test)]
mod tests {
    use super::*;

    // Gray ink's screens (#418, "let overlaps build up darker"): the first is HALFTONE; each holds every entry once a
    // tile; any two are independent in their upper three bits (each pair of eighths once a tile), so two strokes of a
    // gray s crossing leave Smooth's composite 1 - (1 - s)^2 black at every eighth and within 0.06 at every level; and
    // each is dispersed: below half black (the lightest half of the levels) at most a quarter of its dots on average
    // touch another (HALFTONE's touch none).
    #[test]
    fn the_screens_are_dithers_that_cross_as_smooth_does() {
        assert_eq!(DOTS_SCREENS[0], HALFTONE);
        for (k, sc) in DOTS_SCREENS.iter().enumerate() {
            let mut seen = [false; 64];
            for &e in sc.iter() {
                assert!(!seen[e as usize], "screen {k}");
                seen[e as usize] = true;
            }
            let mut touching = 0.0f64;
            for lv in 1..32u8 {
                let black = |x: i32, y: i32| sc[((y & 7) * 8 + (x & 7)) as usize] < lv;
                let mut n = 0;
                for y in 0..8 {
                    for x in 0..8 {
                        n += (black(x, y) && (black(x + 1, y) || black(x + 7, y) || black(x, y + 1) || black(x, y + 7))) as i32;
                    }
                }
                touching += n as f64 / lv as f64;
            }
            assert!(touching / 31.0 <= if k == 0 { 0.0 } else { 0.25 }, "screen {k}: {}", touching / 31.0);
        }
        for j in 0..DOTS_SCREENS_N {
            for k in j + 1..DOTS_SCREENS_N {
                let mut pairs = [false; 64];
                for i in 0..64 {
                    let pr = ((DOTS_SCREENS[j][i] >> 3) * 8 + (DOTS_SCREENS[k][i] >> 3)) as usize;
                    assert!(!pairs[pr], "screens {j} and {k}");
                    pairs[pr] = true;
                }
                for lv in 1..64u32 {
                    let both = (0..64).filter(|&i| (DOTS_SCREENS[j][i] as u32) < lv && (DOTS_SCREENS[k][i] as u32) < lv).count() as f64;
                    let union = (2.0 * lv as f64 - both) / 64.0;
                    let s = lv as f64 / 64.0;
                    assert!((union - (1.0 - (1.0 - s) * (1.0 - s))).abs() <= 0.06, "screens {j} and {k} at {lv}");
                }
            }
        }
        // the screen is the stroke's seed's, and every screen comes up, for spread seeds and for seeds one apart
        assert_eq!(dots_screen(7), dots_screen(7));
        let (mut spread, mut near) = ([0; DOTS_SCREENS_N], [0; DOTS_SCREENS_N]);
        for seed in 0..700u32 {
            spread[dots_screen(seed.wrapping_mul(2654435761)) as usize] += 1;
            near[dots_screen(0x5EED_0000 + seed) as usize] += 1;
        }
        assert!(spread.iter().chain(&near).all(|&n| n > 60), "{spread:?} {near:?}");
        let mut b = BrushState::default();
        brush_begin(&mut b, TOOL_PENCIL, &ToolParams::default(), 0x1234_5678, 300.0);
        assert_eq!(b.screen, dots_screen(0x1234_5678));
    }

    const W: i32 = 400;
    const H: i32 = 300;

    fn white() -> Canvas {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, W, H), 0);
        c.px.iter_mut().for_each(|v| *v = 255);
        c
    }
    fn defaults(t: ToolKind) -> ToolParams {
        let mut p = ToolParams::default();
        tool_params_default(t, &mut p);
        p
    }
    /// The way through (x, y) points, a sample every 2 px at pressure `pr`, 8 ms apart.
    fn path(way: &[(f32, f32)], pr: f32) -> Vec<PenSample> {
        let mut out = Vec::new();
        for w in way.windows(2) {
            let n = ((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) / 2.0).ceil().max(1.0) as usize;
            for i in 0..n {
                let f = i as f32 / n as f32;
                out.push(PenSample { x: lerpf(w[0].0, w[1].0, f), y: lerpf(w[0].1, w[1].1, f), pressure: pr, ..Default::default() });
            }
        }
        let &(x, y) = way.last().unwrap();
        out.push(PenSample { x, y, pressure: pr, ..Default::default() });
        for (k, s) in out.iter_mut().enumerate() {
            s.t_ms = k as u32 * 8;
        }
        out
    }
    fn draw(c: &mut Canvas, t: ToolKind, pts: &[PenSample], seed: u32) -> Rect {
        let mut b = BrushState::default();
        brush_begin(&mut b, t, &defaults(t), seed, 300.0);
        let mut dirty = RECT_EMPTY;
        for s in pts {
            dirty = rect_union(dirty, brush_add(&mut b, c, s));
        }
        dirty
    }
    fn mean(c: &Canvas, r: Rect) -> f32 {
        let mut s = 0u64;
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                s += c.px[(y * c.stride + x) as usize] as u64;
            }
        }
        s as f32 / (r.w * r.h) as f32
    }

    // The Shader is the Highlighter's tip on the screens (no button of its own: the picker's nine pens and the
    // eraser are TOOL_ORDER, the Highlighter its ninth) and a tool of its own in memory, with one tip (a page file's
    // highlighter variant is store.rs's to trade): round, so a turned or flipped selection keeps it, as it keeps the
    // page file's variant, which is none of the highlighter's own; never Solid.
    #[test]
    fn the_shader_is_the_highlighters_tip() {
        assert_eq!((TOOL_PENS, TOOL_ORDER.len()), (9, 10));
        assert_eq!(TOOL_ORDER[TOOL_PENS - 1], TOOL_HIGHLIGHTER);
        assert_eq!(TOOL_ORDER[TOOL_PENS], TOOL_ERASER);
        assert!(!TOOL_ORDER.contains(&TOOL_SHADER));
        assert_eq!(HIGHLIGHTER_TIPS, [TOOL_HIGHLIGHTER, TOOL_SHADER]);
        assert_eq!(HIGHLIGHTER_TIP_NAMES, ["edge", "shader"]);
        assert_eq!(picker_tool(TOOL_SHADER), TOOL_HIGHLIGHTER);
        assert!((0..TOOL_COUNT as i32).map(ToolKind).filter(|&t| t != TOOL_SHADER).all(|t| picker_tool(t) == t));
        assert!(HIGHLIGHTER_TIPS.iter().all(|&t| TOOL_ORDER.contains(&picker_tool(t))));
        assert_eq!(brush_tip_current(TOOL_SHADER), TIP_FIRST);
        assert!(brush_tip_known(TOOL_SHADER, TIP_FIRST) && !brush_tip_known(TOOL_SHADER, 1));
        assert!(!brush_tip_known(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_SHADER));
        for m in [[[0, -1], [1, 0]], [[0, 1], [-1, 0]], [[-1, 0], [0, -1]], [[-1, 0], [0, 1]], [[1, 0], [0, -1]], [[0, 1], [1, 0]], [[0, -1], [-1, 0]]] {
            assert_eq!(brush_tip_turned(TOOL_SHADER, TIP_FIRST, m), TIP_FIRST);
            // (the vertical and flat edges trade places on a quarter turn; the Shader's page-file variant stays)
            assert_eq!(brush_tip_turned(TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_SHADER, m), TIP_HIGHLIGHTER_SHADER);
        }
        let p = defaults(TOOL_SHADER);
        assert!(!brush_ink_solid(TOOL_SHADER, TIP_FIRST, &p, 0));
        // (not even turned darker in Pen feel: its gray is the point)
        let dark = ToolParams { opacity_min: 1.0, opacity_max: 1.0, ..p };
        assert!(!brush_ink_solid(TOOL_SHADER, TIP_FIRST, &dark, 0));
        let mut b = BrushState::default();
        let _solid = InkEdgesScope::new(InkEdges::Solid);
        brush_begin(&mut b, TOOL_SHADER, &p, 1, 300.0);
        assert!(!b.solid);
    }

    // Its grays are the panel's: every value it lays is a multiple of 17, and a value between two levels is the two
    // in proportion over the page's 8x8 screen, so the mean is the value asked for.
    #[test]
    fn the_wash_lays_the_panels_grays() {
        for v in [255.0f32, 238.0, 200.0, 183.6, 170.0, 100.5, 16.0, 0.0] {
            let mut s = 0u32;
            for y in 0..8 {
                for x in 0..8 {
                    let q = wash_level(v, x, y);
                    assert_eq!(q % 17, 0, "{v}: {q}");
                    assert!((q as f32 - v).abs() < 17.0);
                    s += q as u32;
                }
            }
            assert!((s as f32 / 64.0 - v).abs() <= 17.0 / 64.0 + 0.01, "{v}: mean {}", s as f32 / 64.0);
        }
    }

    // One pass on white paper is a light gray: about 0.29 of the way to black at a middle pressure (0.24 to 0.32
    // between a light touch and a pressed one), its edge fading to the paper over the outer half of its radius; only
    // the panel's grays, and nothing past the rect brush_add says it drew.
    #[test]
    fn one_pass_is_a_light_gray_with_a_soft_edge() {
        for (pr, lo, hi) in [(0.0f32, 188.0f32, 199.0f32), (0.5, 177.0, 188.0), (1.0, 168.0, 179.0)] {
            let mut c = white();
            let dirty = draw(&mut c, TOOL_SHADER, &path(&[(40.0, 150.0), (360.0, 150.0)], pr), 1);
            let m = mean(&c, Rect { x: 150, y: 146, w: 100, h: 8 });
            assert!((lo..=hi).contains(&m), "pressure {pr}: {m}");
            for y in 0..H {
                for x in 0..W {
                    let v = c.px[(y * W + x) as usize];
                    assert_eq!(v % 17, 0);
                    if v != 255 {
                        assert!(rect_contains(dirty, x, y), "({x}, {y}) outside {dirty:?}");
                    }
                }
            }
        }
        // the cross-section: even in the middle, then lighter step by step to the paper (means of 40 x 8 px, the
        // screen's height, around each place)
        let mut c = white();
        draw(&mut c, TOOL_SHADER, &path(&[(40.0, 150.0), (360.0, 150.0)], 1.0), 1);
        let row = |y: i32| mean(&c, Rect { x: 180, y: y - 4, w: 40, h: 8 });
        let r = mm_to_px(5.6, 300.0) * 0.5;
        assert!((row(150) - row(150 + (r * 0.4) as i32)).abs() < 3.0);
        let mut last = row(150 + (r * 0.5) as i32);
        for d in [0.65f32, 0.8, 0.9] {
            let v = row(150 + (r * d) as i32);
            assert!(v > last + 2.0, "{d}: {v} after {last}");
            last = v;
        }
        assert!(row(150 + r as i32 + 6) == 255.0);
    }

    // A stroke that goes over itself keeps one tone: there and back along a zigzag is no darker than the way there
    // (a pixel takes the most any dab covers it, so at most a level's dither apart where the dabs fall otherwise),
    // and a slow stroke whose samples crowd is no darker than a quick one.
    #[test]
    fn a_stroke_does_not_darken_itself() {
        let way = [(40.0, 100.0), (120.0, 200.0), (200.0, 100.0), (280.0, 200.0), (360.0, 100.0)];
        let mut there = white();
        draw(&mut there, TOOL_SHADER, &path(&way, 0.5), 3);
        let mut back = way.to_vec();
        back.extend(way.iter().rev().skip(1));
        let mut both = white();
        draw(&mut both, TOOL_SHADER, &path(&back, 0.5), 3);
        let all = Rect { x: 0, y: 0, w: W, h: H };
        assert!((mean(&there, all) - mean(&both, all)).abs() < 0.2, "{} {}", mean(&there, all), mean(&both, all));
        assert!(there.px.iter().zip(both.px.iter()).all(|(&a, &b)| (a as i32 - b as i32).abs() <= 17));
        // (crowded: the same line sampled every 0.2 px, each sample its own dabs)
        let mut slow = white();
        let pts: Vec<PenSample> = (0..=1600).map(|k| PenSample { x: 40.0 + k as f32 * 0.2, y: 150.0, pressure: 0.5, t_ms: k * 8, ..Default::default() }).collect();
        draw(&mut slow, TOOL_SHADER, &pts, 4);
        let mut quick = white();
        draw(&mut quick, TOOL_SHADER, &path(&[(40.0, 150.0), (360.0, 150.0)], 0.5), 4);
        let mid = Rect { x: 80, y: 120, w: 240, h: 60 };
        assert!((mean(&slow, mid) - mean(&quick, mid)).abs() < 0.5);
    }

    // The highlighter keeps one tone a stroke (the owner's ruling of 2026-12-08, brush_one_pass), every tip, in Smooth
    // and in dots. One stroke drawn as an X is no darker where it crosses itself than along a leg (in dots within the
    // dither's grain), where every dab composing made it as dark as the X drawn as two strokes, which still build up.
    // There and back along a zigzag, turning straight back at its end, takes back at least three quarters of the
    // darkening every dab composing gave it (the round tip all of it, within a third of a level over the canvas; the
    // edge's stripes, a dab's spacing apart, fall elsewhere on the way back). And a stroke that never comes back draws
    // as ever: byte for byte the pixels of every dab composing, its ends among them, at any pressure.
    #[test]
    fn a_highlighter_stroke_keeps_one_tone() {
        let x = [(40.0, 40.0), (360.0, 260.0), (360.0, 40.0), (40.0, 260.0)];
        let way = [(40.0, 100.0), (120.0, 200.0), (200.0, 100.0), (280.0, 200.0), (360.0, 100.0)];
        let mut back = way.to_vec();
        back.extend(way.iter().rev().skip(1));
        let with = |look: GrayInk, tip: u8, off: bool, strokes: &[&[(f32, f32)]]| {
            let _g = GrayInkScope::new(look);
            ONE_PASS_OFF.with(|f| f.set(off));
            let mut c = white();
            for (k, w) in strokes.iter().enumerate() {
                let mut b = brush_for(TOOL_HIGHLIGHTER, tip, &defaults(TOOL_HIGHLIGHTER));
                // (each stroke its own screen, as seeds give them: two strokes on one screen are the same dots)
                b.seed = 5 + k as u32;
                b.screen = k as u8;
                for q in path(w, 0.5) {
                    brush_add(&mut b, &mut c, &q);
                }
            }
            ONE_PASS_OFF.with(|f| f.set(false));
            c
        };
        let all = Rect { x: 0, y: 0, w: W, h: H };
        // (means of 16 x 16 px: a leg's spine and the crossing; in dots a dither's two periods each way)
        let (at_leg, at_cross) = (Rect { x: 72, y: 58, w: 16, h: 16 }, Rect { x: 192, y: 142, w: 16, h: 16 });
        for look in [GrayInk::Smooth, GrayInk::Dots] {
            for tip in [TIP_FIRST, TIP_HIGHLIGHTER_VERTICAL, TIP_HIGHLIGHTER_HORIZONTAL] {
                let one = with(look, tip, false, &[&x]);
                let (leg, cross) = (mean(&one, at_leg), mean(&one, at_cross));
                let was = mean(&with(look, tip, true, &[&x]), at_cross);
                let two = mean(&with(look, tip, false, &[&x[..2], &x[2..]]), at_cross);
                let near = if look == GrayInk::Dots { 10.0 } else { 2.0 };
                assert!((cross - leg).abs() <= near, "{look:?} tip {tip}: leg {leg}, crossing {cross}");
                assert!(was < leg - 25.0 && two < leg - 25.0, "{look:?} tip {tip}: leg {leg}, composed {was}, two strokes {two}");
                let there = mean(&with(look, tip, false, &[&way]), all);
                let both = mean(&with(look, tip, false, &[&back]), all);
                let composed = mean(&with(look, tip, true, &[&back]), all);
                assert!(there - both <= 0.25 * (there - composed) && there - composed > 5.0, "{look:?} tip {tip}: there {there}, and back {both}, composed {composed}");
                if tip == TIP_FIRST {
                    assert!((there - both).abs() < 0.3, "{look:?}: there {there}, and back {both}");
                }
            }
        }
        // a stroke that never comes back: the pixels of every dab composing, in Smooth and in dots, at any pressure
        let line: &[(f32, f32)] = &[(40.0, 150.0), (200.0, 120.0), (360.0, 180.0)];
        for look in [GrayInk::Smooth, GrayInk::Dots] {
            for tip in [TIP_FIRST, TIP_HIGHLIGHTER_VERTICAL] {
                for pr in [0.1f32, 0.5, 1.0] {
                    let draw_it = |off: bool| {
                        let _g = GrayInkScope::new(look);
                        ONE_PASS_OFF.with(|f| f.set(off));
                        let mut c = white();
                        let mut b = brush_for(TOOL_HIGHLIGHTER, tip, &defaults(TOOL_HIGHLIGHTER));
                        for q in path(line, pr) {
                            brush_add(&mut b, &mut c, &q);
                        }
                        ONE_PASS_OFF.with(|f| f.set(false));
                        c
                    };
                    assert!(draw_it(false).px == draw_it(true).px, "{look:?} tip {tip} pressure {pr}: drawn as ever");
                }
            }
        }
    }

    // Strokes build up: where two cross, the second darkens the first again by its own share (a multiply), so the
    // crossing is darker than either alone, toward the gray two passes make: 255 (1 - a)^2.
    #[test]
    fn crossing_strokes_build_up() {
        let mut c = white();
        draw(&mut c, TOOL_SHADER, &path(&[(40.0, 40.0), (360.0, 260.0)], 0.5), 5);
        draw(&mut c, TOOL_SHADER, &path(&[(40.0, 260.0), (360.0, 40.0)], 0.5), 6);
        let one = mean(&c, Rect { x: 76, y: 62, w: 8, h: 8 });
        let two = mean(&c, Rect { x: 196, y: 146, w: 8, h: 8 });
        assert!(two < one - 35.0, "one {one}, two {two}");
        let a = 1.0 - one / 255.0;
        assert!((two - 255.0 * (1.0 - a) * (1.0 - a)).abs() < 8.0, "one {one}, two {two}");
    }

    // Drawn live sample by sample over the page, replayed whole, in two halves, in the tiles it drew into, in
    // compaction's pieces (which share its shadow), or with Ink edges at Solid: the same pixels, over paper with its
    // lines and over other ink.
    #[test]
    fn the_wash_draws_the_same_every_way() {
        let mut p = page_new(W, H, PAPER_MEDIUM);
        let mut ink = stroke_new(TOOL_BALLPOINT, &defaults(TOOL_BALLPOINT), 11);
        for q in path(&[(30.0, 120.0), (370.0, 180.0)], 0.7) {
            stroke_append(&mut ink, &q, 300.0);
        }
        page_add(&mut p, ink);
        let mut wash = stroke_new(TOOL_SHADER, &defaults(TOOL_SHADER), 12);
        stroke_mark_tip(&mut wash);
        let way = [(30.0, 60.0), (110.0, 240.0), (190.0, 60.0), (270.0, 240.0), (370.0, 60.0), (30.0, 150.0)];
        for q in path(&way, 0.6) {
            stroke_append(&mut wash, &q, 300.0);
        }
        let all = Rect { x: 0, y: 0, w: W, h: H };
        let render = |p: &Page, f: &dyn Fn(&mut Canvas, &Page)| {
            let mut c = Canvas::default();
            assert_eq!(canvas_init(&mut c, W, H), 0);
            f(&mut c, p);
            c.px
        };
        let before = render(&p, &|c, p| page_render(c, p, all, 300.0));
        // live: the page without it, then its samples one by one, as the editor draws them
        let live = {
            let mut c = Canvas::default();
            assert_eq!(canvas_init(&mut c, W, H), 0);
            page_render(&mut c, &p, all, 300.0);
            let mut b = BrushState::default();
            stroke_brush_begin(&mut b, &wash, 300.0, None, 0, 0, 0);
            for q in &wash.pts {
                brush_add(&mut b, &mut c, q);
            }
            c.px
        };
        let mut m = tile_mask_new(W, H).unwrap();
        stroke_mark_tiles(&mut m, &wash, 300.0);
        tile_mask_seal(&mut m);
        let m = std::rc::Rc::new(m);
        page_add(&mut p, wash);
        let whole = render(&p, &|c, p| page_render(c, p, all, 300.0));
        assert!(whole != before);
        assert!(live == whole);
        let halves = render(&p, &|c, p| {
            page_render(c, p, Rect { x: 0, y: 0, w: W / 2 + 3, h: H }, 300.0);
            page_render(c, p, Rect { x: W / 2 + 3, y: 0, w: W - W / 2 - 3, h: H }, 300.0);
        });
        assert!(halves == whole);
        let tiles = render(&p, &|c, p| {
            c.px.copy_from_slice(&before);
            page_render_tiles(c, p, all, &m, 300.0);
        });
        assert!(tiles == whole);
        let pieces = render(&p, &|c, p| page_render_in_pieces(c, p, all, 300.0));
        assert!(pieces == whole);
        let solid = render(&p, &|c, p| ink_edges_as(InkEdges::Solid, || page_render(c, p, Rect { x: 0, y: 0, w: W, h: H }, 300.0)));
        let smooth_ink = render(&p, &|c, p| page_render(c, p, all, 300.0));
        // (the ballpoint under it is Solid there, the wash over it the same gray)
        let wash_px = |px: &[u8]| px.iter().zip(before.iter()).filter(|(a, b)| a != b).count();
        assert!(wash_px(&solid) > 1000 && smooth_ink == whole);
        let gray = |px: &[u8]| px.iter().filter(|&&v| v > 0 && v < 255 && v % 17 == 0).count();
        assert!(gray(&solid) > 1000);
    }

    // Writing under it stays: the ink's black stays black, every pixel only darkens, and a gray line goes a share
    // darker, as paper does.
    #[test]
    fn writing_under_the_wash_stays_black() {
        let mut c = white();
        draw(&mut c, TOOL_INK_PEN, &path(&[(40.0, 150.0), (360.0, 150.0)], 1.0), 7);
        draw(&mut c, TOOL_PENCIL, &path(&[(40.0, 165.0), (360.0, 165.0)], 0.6), 8);
        let before = c.px.clone();
        let ink_black = *before.iter().min().unwrap();
        assert!(ink_black <= 16);
        draw(&mut c, TOOL_SHADER, &path(&[(200.0, 40.0), (200.0, 260.0)], 0.5), 9);
        let mut black = 0;
        let mut darker = 0;
        for (i, (&was, &now)) in before.iter().zip(c.px.iter()).enumerate() {
            assert!(now <= was, "pixel {i}: {was} -> {now}");
            if was <= 16 {
                black += 1;
            }
            darker += (now < was) as i32;
        }
        assert!(black > 100 && darker > 2000, "{black} {darker}");
    }

    // ---- a still pen (DWELL_*: the owner's ruling of 2026-12-08) ----

    /// Sample k of a pen held at (x, y): as a held pen's samples on the devices, a few tenths of a pixel either way
    /// one sample to the next (the page's y, every other sample) and a little more at random, every 5 ms.
    fn held(x: f32, y: f32, k: u32, pressure: f32, tilt: f32) -> PenSample {
        let u = |salt: u32| (hash2(k, salt) & 0xFFFF) as f32 / 65535.0 - 0.5;
        let alt = if k % 2 == 1 { 0.3 } else { -0.3 };
        PenSample { x: x + 0.4 * u(1), y: y + alt + 0.2 * u(2), pressure, tilt_x: tilt, tilt_y: 0.0, t_ms: k * 5 }
    }
    /// Every pen that does not pool and is not the Spray, at its broadest chip (quicksize.rs; the pencil's every
    /// grade): a name, the tool, its tip and its feel.
    fn dry_pens() -> Vec<(String, ToolKind, u8, ToolParams)> {
        let mut out = Vec::new();
        for g in PENCIL_GRADES {
            let p = ToolParams { size_min_mm: g.size_min_mm, size_max_mm: g.size_max_mm, opacity_min: g.opacity_min, opacity_max: g.opacity_max, grain: g.grain, ..defaults(TOOL_PENCIL) };
            out.push((format!("pencil {}", g.name), TOOL_PENCIL, TIP_FIRST, p));
        }
        let tips = [
            (TOOL_MECH_PENCIL, TIP_FIRST),
            (TOOL_CHARCOAL, TIP_FIRST),
            (TOOL_BALLPOINT, TIP_FIRST),
            (TOOL_FINELINER, TIP_FIRST),
            (TOOL_INK_PEN, TIP_FIRST),
            (TOOL_MARKER, TIP_FIRST),
            (TOOL_FOUNTAIN, TIP_FIRST),
            (TOOL_CALLIGRAPHY, TIP_FIRST),
            (TOOL_HIGHLIGHTER, TIP_FIRST),
            (TOOL_HIGHLIGHTER, TIP_HIGHLIGHTER_VERTICAL),
            (TOOL_SHADER, TIP_FIRST),
        ];
        for (t, tip) in tips {
            assert!(!brush_pools(t, tip) && t != TOOL_SPRAY);
            let mut p = defaults(t);
            quicksize_apply(t, &mut p, QS_CHIPS - 1);
            out.push((format!("{} tip {tip}", tool_name(t)), t, tip, p));
        }
        out
    }
    fn brush_for(t: ToolKind, tip: u8, p: &ToolParams) -> BrushState {
        let mut b = BrushState::default();
        brush_begin(&mut b, t, p, 0x5711_0001, 300.0);
        b.tip = tip;
        b.solid = false;
        b.dots = gray_ink() == GrayInk::Dots && brush_ink_dots(t, tip, p, 0);
        b
    }
    /// The mean of the 5 x 5 pixels around (x, y).
    fn spot(c: &Canvas, x: i32, y: i32) -> f32 {
        mean(c, Rect { x: x - 2, y: y - 2, w: 5, h: 5 })
    }

    // Held still, every pen but the pooling ones and the Spray, at its broadest, upright and leaning, with Gray ink at
    // Smooth and at Dots: its touch inks the spot as one pass of the line would (as many dabs as the line lays over a
    // pixel, within the first 2 s here, well under 0.5 s for the narrower pens), and then nothing: not a pixel changes
    // over the rest of 5 s held, where before each tenth of a pixel the samples wandered laid another dab and the spot
    // darkened and spread for as long as it was held. The spot is about as dark as the line drawn through it (no more
    // than 16 levels darker in the middle: a pass whose dabs all fall in its middle).
    #[test]
    fn a_still_pen_adds_nothing_after_its_touch() {
        for look in [GrayInk::Smooth, GrayInk::Dots] {
            let _g = GrayInkScope::new(look);
            for (name, t, tip, p) in dry_pens() {
                for tilt in [0.0f32, 50.0] {
                    let mut c = white();
                    let mut b = brush_for(t, tip, &p);
                    let mut settled: Option<(u32, Vec<u8>)> = None;
                    for k in 0..1000 {
                        brush_add(&mut b, &mut c, &held(200.0, 150.0, k, 1.0, tilt));
                        if k == 400 {
                            settled = Some((b.dab_index, c.px.clone()));
                        }
                    }
                    let (dabs, at2s) = settled.unwrap();
                    assert!(b.dwell_held, "{look:?} {name} at {tilt}: still laying dabs after 5 s");
                    assert_eq!(b.dab_index, dabs, "{look:?} {name} at {tilt}: dabs after 2 s");
                    assert!(at2s == c.px, "{look:?} {name} at {tilt}: pixels changed after 2 s");
                    // the line through the spot
                    let mut line = white();
                    let mut bl = brush_for(t, tip, &p);
                    for k in 0..=150 {
                        brush_add(&mut bl, &mut line, &PenSample { x: 50.0 + 2.0 * k as f32, y: 150.0, pressure: 1.0, tilt_x: tilt, t_ms: k * 5, ..Default::default() });
                    }
                    // (in dots a pixel of the 25 is 10.2 of the mean: two and a half of them)
                    let (s, l) = (spot(&c, 200, 150), spot(&line, 200, 150));
                    assert!(s >= l - if look == GrayInk::Dots { 26.0 } else { 16.0 }, "{look:?} {name} at {tilt}: spot {s}, line {l}");
                }
            }
        }
    }

    // A later pass over a spot the pen was held at builds up darker there, as any pass over ink does: held, then away
    // and back across it in the same stroke, the spot is darker after (each pen whose spot is not already as dark as it
    // goes; the highlighter's and the Shader's, one pass a stroke, are as dark as they go after the first), and no pen
    // leaves it lighter. And the pens that do build up while held still do: the real-ink marker and the wet Ink pen
    // pool, and the Spray lays blots while held.
    #[test]
    fn a_pass_over_a_held_spot_builds_up() {
        for look in [GrayInk::Smooth, GrayInk::Dots] {
            let _g = GrayInkScope::new(look);
            for (name, t, tip, p) in dry_pens() {
                let mut c = white();
                let mut b = brush_for(t, tip, &p);
                let mut k = 0;
                for _ in 0..400 {
                    brush_add(&mut b, &mut c, &held(200.0, 150.0, k, 1.0, 0.0));
                    k += 1;
                }
                let before = spot(&c, 200, 150);
                for (x, n) in [(330.0f32, 40), (70.0, 80)] {
                    let from = b.prev;
                    for i in 1..=n {
                        let f = i as f32 / n as f32;
                        brush_add(&mut b, &mut c, &PenSample { x: lerpf(from.x, x, f), y: 150.0, pressure: 1.0, t_ms: k * 5, ..Default::default() });
                        k += 1;
                    }
                }
                let after = spot(&c, 200, 150);
                // (two passes: the pen's line drawn there and back over the spot in a stroke, no hold; the pass over
                // the held spot takes it at least half the way there, and a spot already there, as the 6B's and the
                // charcoal's are in dots, where the paper's tooth leaves the rest white, has nothing left to darken)
                let mut most = white();
                let mut bm = brush_for(t, tip, &p);
                let mut j = 0;
                for x in [70.0f32, 330.0, 70.0] {
                    let from = if j == 0 { PenSample { x, y: 150.0, ..Default::default() } } else { bm.prev };
                    for i in 0..=80 {
                        let f = i as f32 / 80.0;
                        brush_add(&mut bm, &mut most, &PenSample { x: lerpf(from.x, x, f), y: 150.0, pressure: 1.0, t_ms: j * 5, ..Default::default() });
                        j += 1;
                    }
                }
                let two = spot(&most, 200, 150);
                assert!(after <= before, "{look:?} {name}: {before} -> {after}");
                assert!(before - after >= 0.5 * (before - two) - 0.5, "{look:?} {name}: {before} -> {after}, two passes {two}");
            }
        }
        for (t, tip) in [(TOOL_MARKER, TIP_MARKER_INK), (TOOL_INK_PEN, TIP_INK_PEN_WET), (TOOL_SPRAY, TIP_SPRAY_MIST), (TOOL_SPRAY, TIP_SPRAY_BLOTS)] {
            let p = defaults(t);
            let mut b = brush_for(t, tip, &p);
            let mut c = white();
            let ink = |c: &Canvas| c.px.iter().map(|&v| 255 - v as u64).sum::<u64>();
            let mut at = 0;
            for k in 0..400 {
                brush_add(&mut b, &mut c, &held(200.0, 150.0, k, 1.0, 0.0));
                if k == 40 {
                    at = ink(&c);
                }
            }
            // (the marker's pool is a slight one: a twentieth more ink; the others' a fifth, the Spray's blots a
            // quarter)
            let more = if t == TOOL_SPRAY { at / 4 } else if t == TOOL_MARKER { at / 20 } else { at / 5 };
            assert!(ink(&c) > at + more, "{} tip {tip}: {at} at 0.2 s, {} at 2 s", tool_name(t), ink(&c));
        }
    }

    // The rule holds no stroke that moves: a pen that leaves the spot within a dwell_r draws as ever, so a quick line,
    // a slow one whose samples crowd (every 0.2 px), and a hairpin that turns straight back are drawn with every dab of
    // their way (the same dabs as a walk that never holds one back), and a pen held at a spot and then moved on draws
    // its line from there without a gap (every pixel of its spine inked).
    #[test]
    fn a_moving_pen_is_never_held() {
        let p = defaults(TOOL_PENCIL);
        let ways: Vec<Vec<PenSample>> = vec![
            path(&[(40.0, 150.0), (360.0, 150.0)], 0.6),
            (0..=1600).map(|k| PenSample { x: 40.0 + k as f32 * 0.2, y: 150.0, pressure: 0.6, t_ms: k * 8, ..Default::default() }).collect(),
            path(&[(40.0, 150.0), (200.0, 150.0), (40.0, 151.0)], 0.6),
            path(&[(200.0, 100.0), (202.0, 100.5), (200.0, 101.0), (202.0, 101.5), (360.0, 200.0)], 0.6),
        ];
        for (i, way) in ways.iter().enumerate() {
            let mut b = brush_for(TOOL_PENCIL, TIP_FIRST, &p);
            b.dry = true;
            let mut none = Canvas { px: Vec::new(), w: W, h: H, stride: W, clip: Rect { x: 0, y: 0, w: W, h: H } };
            let mut len = 0.0f32;
            for (k, q) in way.iter().enumerate() {
                brush_add(&mut b, &mut none, q);
                assert!(!b.dwell_held, "way {i}: held at sample {k}");
                if k > 0 {
                    len += (q.x - way[k - 1].x).hypot(q.y - way[k - 1].y);
                }
            }
            // (one dab at the touch, then one every spacing of the way)
            let r = b.last_r;
            assert!((b.dab_index as f32 - (1.0 + len / spacing_for(r))).abs() <= 2.0, "way {i}: {} dabs over {len} px", b.dab_index);
        }
        // held, then on: the line's spine inked all along, from the spot on (the ballpoint, whose line is solid)
        let p = defaults(TOOL_BALLPOINT);
        let mut c = white();
        let mut b = brush_for(TOOL_BALLPOINT, TIP_FIRST, &p);
        let mut k = 0;
        for _ in 0..300 {
            brush_add(&mut b, &mut c, &held(100.0, 150.0, k, 0.6, 0.0));
            k += 1;
        }
        assert!(b.dwell_held);
        for i in 1..=100 {
            brush_add(&mut b, &mut c, &PenSample { x: 100.0 + 2.0 * i as f32, y: 150.0, pressure: 0.6, t_ms: k * 5, ..Default::default() });
            k += 1;
        }
        for x in 100..300 {
            assert!(c.px[(150 * W + x) as usize] < 128, "a gap at {x}: {}", c.px[(150 * W + x) as usize]);
        }
    }

    // The Spray's rate (the owner's ruling of 2026-12-08, "a little too fast to pool"): held still a second at full
    // pressure, each pattern lays SPRAY_PER_MS x (1 + SPRAY_POOL_BOOST) blots a millisecond times its share
    // (spray_rate), and the touch's one: Blots 513, Mist 4609, Splatter 154, Rings 257, Flecks 769 (at 0.45 through
    // 2.4.0-beta.1: 721, 6481, 217, 361, 1081).
    #[test]
    fn a_held_spray_lays_its_rate() {
        let pats = [(TIP_SPRAY_BLOTS, 513), (TIP_SPRAY_MIST, 4609), (TIP_SPRAY_SPLATTER, 154), (TIP_SPRAY_RINGS, 257), (TIP_SPRAY_FLECKS, 769)];
        for (tip, want) in pats {
            let mut b = BrushState::default();
            brush_begin(&mut b, TOOL_SPRAY, &defaults(TOOL_SPRAY), 7, 300.0);
            b.tip = tip;
            b.dry = true;
            b.dab_log = Some(Vec::new());
            let mut c = white();
            for k in 0..=200u32 {
                brush_add(&mut b, &mut c, &PenSample { x: 200.0, y: 150.0, pressure: 1.0, t_ms: k * 5, ..Default::default() });
            }
            let n = b.dab_log.as_ref().map_or(0, |l| l.len()) as i32;
            assert!((n - want).abs() <= 1, "pattern {tip}: {n} blots in a second, wanted {want}");
        }
    }
}

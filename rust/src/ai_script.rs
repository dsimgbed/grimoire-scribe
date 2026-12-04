//! Ask: Arabic-script runs for answer pages (Pashto first), shaped, measured and drawn. Rust only; no C twin.
//!
//! Arabic-script letters change shape with their neighbours and join, so a run of them cannot be drawn one
//! character at a time as font.rs draws Latin text. Here rustybuzz (a pure-Rust HarfBuzz) shapes a run in the one
//! embedded face, Noto Naskh Arabic Regular (assets/NotoNaskhArabic-Regular.ttf, SIL OFL 1.1), as right-to-left
//! Arabic-script text in the language Pashto ("ps"), and the glyphs it picks are drawn by id through the safe
//! outline path of Your own fonts (fontcheck.rs: skrifa reads the outline, stb's rasterizer draws it), the way
//! an owner's font is drawn. The face is embedded and trusted, but one rasterizer path is simpler to keep right.
//!
//! What this module does not do: split a paragraph into runs, order runs on a line, or wrap (the answer
//! typesetter, ai_answers.rs, does). A run here is text that is all Arabic script and spaces between it
//! (`is_arabic_script`); anything the face lacks shapes to glyph 0, so the caller keeps other scripts out.
//!
//! Units: `px` is the font size in pixels per em (as the Latin faces' text size). Positions are whole pixels.

use crate::fontcheck::{rasterize, Bitmap, Outliner, FONT_PX_MAX, FONT_PX_MIN};
use crate::prelude::*;
use crate::util::{rect_intersect, Rect};
use rustybuzz::{Direction, Face, Language, UnicodeBuffer};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::OutlineGlyphCollection;
use skrifa::raw::FontRef;
use skrifa::MetadataProvider;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Whether `c` is in a block of Arabic script: Arabic (U+0600 to 06FF), Arabic Supplement (0750 to 077F),
/// Arabic Extended-B and -A (0870 to 08FF), and Presentation Forms-A (FB50 to FDFF) and -B (FE70 to FEFF).
pub fn is_arabic_script(c: char) -> bool {
    matches!(c as u32, 0x600..=0x6FF | 0x750..=0x77F | 0x870..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// One shaped glyph: its id in the Arabic face, and where it goes from the run's left edge and baseline, in
/// pixels (`y` down, as the screen's: a mark above the letter has a negative `y`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapedGlyph {
    pub gid: u16,
    pub x: i32,
    pub y: i32,
}

/// A shaped run, in visual order: the first glyph is the leftmost on the page, so for right-to-left text the
/// first glyph is the last letter of the text. `width` is the run's advance in pixels. A text the face is not
/// asked to draw (empty, or a size outside what is drawn) gives no glyphs and width 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShapedRun {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: i32,
}

/// Bitmaps kept at once; past it the cache starts over (a page uses a few hundred).
const CACHE_MAX: usize = 2048;

/// The face, opened once per thread, and the glyph bitmaps drawn so far.
struct Naskh {
    shaper: Face<'static>,
    glyphs: OutlineGlyphCollection<'static>,
    out: Outliner,
    upem: f32,
    /// the line box in font units: above the baseline, and below it (a magnitude)
    ascent: f32,
    descent: f32,
    /// the line height in font units: what the outline caps are measured against
    line: i32,
    cache: HashMap<(u16, u32), Option<Rc<Bitmap>>>,
}

impl Naskh {
    fn open() -> Option<Naskh> {
        let data: &'static [u8] = crate::assets::FONT_NOTO_NASKH_ARABIC;
        let shaper = Face::from_slice(data, 0)?;
        let font = FontRef::from_index(data, 0).ok()?;
        let glyphs = font.outline_glyphs();
        glyphs.format()?;
        let m = font.metrics(Size::unscaled(), LocationRef::default());
        let upem = m.units_per_em as f32;
        let (ascent, descent) = (m.ascent.max(0.0), (-m.descent).max(0.0));
        if !(upem >= 16.0 && ascent + descent > 0.0) {
            return None;
        }
        let line = ((ascent + descent).round() as i32).max(1);
        Some(Naskh { shaper, glyphs, out: Outliner::new()?, upem, ascent, descent, line, cache: HashMap::new() })
    }

    /// The glyph's bitmap at `px`: empty for one with no ink, None for one that does not pass the caps.
    fn bitmap(&mut self, gid: u16, px: f32) -> Option<Rc<Bitmap>> {
        let key = (gid, px.to_bits());
        if let Some(b) = self.cache.get(&key) {
            return b.clone();
        }
        let made = match self.out.outline(&self.glyphs, gid as u32, &[], self.line) {
            Ok(None) => Some(Bitmap::default()),
            Ok(Some(b)) => rasterize(&mut self.out.verts, b, px / self.upem),
            Err(_) => None,
        }
        .map(Rc::new);
        if self.cache.len() >= CACHE_MAX {
            self.cache.clear();
        }
        self.cache.insert(key, made.clone());
        made
    }
}

thread_local! {
    static NASKH: RefCell<Option<Naskh>> = const { RefCell::new(None) };
}

fn with_face<R>(f: impl FnOnce(&mut Naskh) -> R) -> Option<R> {
    NASKH.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Naskh::open();
        }
        slot.as_mut().map(f)
    })
}

/// A size the face is drawn at: a number, within the range every font here is drawn in.
fn size_ok(px: f32) -> bool {
    px.is_finite() && (FONT_PX_MIN..=FONT_PX_MAX).contains(&px)
}

/// Shapes `text`, a run of Arabic script, right to left, in the Arabic face at `px`: contextual forms, the
/// lam-alef ligature and marks as the face has them, in visual order (see `ShapedRun`).
pub fn shape_rtl(text: &str, px: f32) -> ShapedRun {
    if text.is_empty() || !size_ok(px) {
        return ShapedRun::default();
    }
    with_face(|f| {
        let mut buf = UnicodeBuffer::new();
        buf.push_str(text);
        buf.set_direction(Direction::RightToLeft);
        buf.set_script(rustybuzz::script::ARABIC);
        if let Ok(lang) = "ps".parse::<Language>() {
            buf.set_language(lang);
        }
        let shaped = rustybuzz::shape(&f.shaper, &[], buf);
        let scale = px / f.upem;
        let mut run = ShapedRun::default();
        let mut pen = 0.0f32;
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            run.glyphs.push(ShapedGlyph {
                gid: info.glyph_id.min(u16::MAX as u32) as u16,
                x: (pen + pos.x_offset as f32 * scale).round() as i32,
                y: (-(pos.y_offset as f32) * scale).round() as i32,
            });
            pen += pos.x_advance as f32 * scale;
        }
        run.width = pen.round().max(0.0) as i32;
        run
    })
    .unwrap_or_default()
}

/// Draws `run` (shaped at `px`) with its left edge at `x` and its baseline at `baseline`, as `gray` ink over what
/// is there: the blend the Latin text uses, clipped to the canvas's clip. A glyph that does not pass the
/// outline caps is left out, and so is glyph 0 (.notdef, the face's box for a letter it lacks): a stray character
/// the face does not have is a gap, never a box. A size outside the range draws nothing.
pub fn draw_run(c: &mut Canvas, run: &ShapedRun, px: f32, x: i32, baseline: i32, gray: u8) {
    if !size_ok(px) {
        return;
    }
    for g in &run.glyphs {
        if g.gid == 0 {
            continue;
        }
        let Some(bm) = with_face(|f| f.bitmap(g.gid, px)).flatten() else { continue };
        if bm.w <= 0 || bm.h <= 0 {
            continue;
        }
        let (gx, gy) = (x.saturating_add(g.x).saturating_add(bm.xoff), baseline.saturating_add(g.y).saturating_add(bm.yoff));
        let r = rect_intersect(Rect { x: gx, y: gy, w: bm.w, h: bm.h }, c.clip);
        for yy in r.y..r.y + r.h {
            let src = ((yy - gy) * bm.w) as usize;
            let dst = (yy * c.stride) as usize;
            for xx in r.x..r.x + r.w {
                let a = bm.px[src + (xx - gx) as usize] as i32;
                if a != 0 {
                    let d = &mut c.px[dst + xx as usize];
                    *d = (*d as i32 + ((gray as i32 - *d as i32) * a + 127) / 255) as u8;
                }
            }
        }
    }
}

/// The Arabic face's line box at `px`: (ascent, descent) in pixels, both whole and not negative (descent is the
/// depth below the baseline). (0, 0) for a size outside the range.
pub fn line_metrics(px: f32) -> (i32, i32) {
    if !size_ok(px) {
        return (0, 0);
    }
    with_face(|f| {
        let s = px / f.upem;
        ((f.ascent * s).ceil() as i32, (f.descent * s).ceil() as i32)
    })
    .unwrap_or((0, 0))
}

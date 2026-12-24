//! Ask: the math face answer pages draw formulas in, STIX Two Math (assets/STIXTwoMath-Regular.ttf, SIL OFL 1.1,
//! a subset with no MATH table), one character at a time. fork: Ask
//! Design: docs/superpowers/specs/2026-12-24-ask-formulas-and-answers-at-end-design.md (workspace), section 4.4.

use crate::canvas::Canvas;
use crate::fontcheck::{rasterize, Bitmap, Outliner, FONT_PX_MAX, FONT_PX_MIN};
use crate::util::{rect_intersect, Rect};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::OutlineGlyphCollection;
use skrifa::raw::FontRef;
use skrifa::{GlyphId, MetadataProvider};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const CACHE_MAX: usize = 2048;

/// The face, opened once per thread, and the glyph bitmaps drawn so far.
struct MathFace {
    font: FontRef<'static>,
    glyphs: OutlineGlyphCollection<'static>,
    out: Outliner,
    upem: f32,
    /// the line height in font units: what the outline caps are measured against
    line: i32,
    cache: HashMap<(u16, u32), Option<Rc<Bitmap>>>,
}

impl MathFace {
    fn open() -> Option<MathFace> {
        let data: &'static [u8] = crate::assets::FONT_STIX_TWO_MATH;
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
        Some(MathFace { font, glyphs, out: Outliner::new()?, upem, line, cache: HashMap::new() })
    }

    fn gid(&self, c: char) -> u16 {
        self.font.charmap().map(c).map_or(0, |g| g.to_u32().min(u16::MAX as u32) as u16)
    }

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
    static FACE: RefCell<Option<MathFace>> = const { RefCell::new(None) };
}

fn with_face<R>(f: impl FnOnce(&mut MathFace) -> R) -> Option<R> {
    FACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = MathFace::open();
        }
        slot.as_mut().map(f)
    })
}

fn size_ok(px: f32) -> bool {
    px.is_finite() && (FONT_PX_MIN..=FONT_PX_MAX).contains(&px)
}

/// Whether the face has a glyph for `c` (glyph 0, the face's box, does not count).
pub fn math_has(c: char) -> bool {
    with_face(|f| f.gid(c) != 0).unwrap_or(false)
}

/// The advance width of `c` at `px`, in whole pixels (0 for a character the face lacks).
pub fn math_advance(c: char, px: f32) -> i32 {
    if !size_ok(px) {
        return 0;
    }
    with_face(|f| {
        let gid = f.gid(c);
        if gid == 0 {
            return 0;
        }
        let gm = f.font.glyph_metrics(Size::new(px), LocationRef::default());
        gm.advance_width(GlyphId::new(gid as u32)).map_or(0, |w| w.round().max(0.0) as i32)
    })
    .unwrap_or(0)
}

/// The ink of `c` at `px`: how far it reaches above the baseline and below it (both whole, not negative).
pub fn math_ink_box(c: char, px: f32) -> (i32, i32) {
    if !size_ok(px) {
        return (0, 0);
    }
    with_face(|f| {
        let gid = f.gid(c);
        if gid == 0 {
            return (0, 0);
        }
        let gm = f.font.glyph_metrics(Size::new(px), LocationRef::default());
        gm.bounds(GlyphId::new(gid as u32)).map_or((0, 0), |b| (b.y_max.ceil().max(0.0) as i32, (-b.y_min).ceil().max(0.0) as i32))
    })
    .unwrap_or((0, 0))
}

/// Draws `ch` at `px` with its origin at (`x`, `baseline`), as `gray` ink blended over what is there, clipped
/// to the canvas's clip. A character the face lacks, or a size outside the range, draws nothing.
pub fn math_draw_char(c: &mut Canvas, ch: char, px: f32, x: i32, baseline: i32, gray: u8) {
    if !size_ok(px) {
        return;
    }
    let Some(bm) = with_face(|f| {
        let gid = f.gid(ch);
        if gid == 0 { None } else { f.bitmap(gid, px) }
    })
    .flatten() else {
        return;
    };
    if bm.w <= 0 || bm.h <= 0 {
        return;
    }
    let (gx, gy) = (x.saturating_add(bm.xoff), baseline.saturating_add(bm.yoff));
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

/// The math axis (where fraction bars and the middle of + and = sit) above the baseline at `px`: the middle
/// of the minus sign's ink, or a quarter of the size when that cannot be read.
pub fn math_axis(px: f32) -> i32 {
    if !size_ok(px) {
        return 0;
    }
    with_face(|f| {
        let gid = f.gid('\u{2212}');
        let gm = f.font.glyph_metrics(Size::new(px), LocationRef::default());
        gm.bounds(GlyphId::new(gid as u32)).filter(|_| gid != 0).map(|b| ((b.y_min + b.y_max) / 2.0).round() as i32)
    })
    .flatten()
    .unwrap_or((px * 0.25).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::canvas_init;

    #[test]
    fn has_the_symbols() {
        for c in "∫∂∑∏√∞≈≠≤≥±×·−→⇒∇Δδθηγ°𝑥𝑊𝑐()[]".chars() {
            assert!(math_has(c), "no glyph for {c:?}");
        }
        assert!(!math_has('\u{4e2d}'));
    }

    #[test]
    fn advance_scales() {
        let (a, b) = (math_advance('∫', 40.0), math_advance('∫', 80.0));
        assert!(a > 0);
        assert!((a * 2 - b).abs() <= 2, "{a} {b}");
    }

    #[test]
    fn draws_ink() {
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, 80, 80), 0);
        math_draw_char(&mut c, '∂', 40.0, 10, 50, 0);
        assert!(c.px.iter().any(|&p| p < 128));
    }

    #[test]
    fn axis_positive() {
        let a = math_axis(40.0);
        assert!((5..=15).contains(&a), "{a}");
    }

    #[test]
    fn ink_box_of_integral_is_tall() {
        let (asc, desc) = math_ink_box('∫', 40.0);
        assert!(asc > 20 && desc > 0, "{asc} {desc}");
    }
}

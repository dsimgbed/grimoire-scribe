//! snipcard.rs: the pinned snip card docked along the top or bottom of the page (fork: Snip).
//!
//! At most one snip is pinned at a time. Its band spans the full screen width so the writable
//! page area minus the card remains a single rectangle (`LiveStyle.clip`), and its height is
//! capped at `CARD_MAX_FRAC` of the page area so the writer always keeps room to write.

use crate::prelude::*;

/// Maximum fraction of the page area height that the pinned card may occupy.
pub const CARD_MAX_FRAC: f32 = 0.40;

/// Hit ids for the pinned card's header buttons.
pub const CH_SOURCE: i32 = 1;
pub const CH_SIDE: i32 = 2;
pub const CH_CLOSE: i32 = 3;

/// State of the pinned snip card (layout, scaled picture, button hit rects).
#[derive(Clone, Debug, Default)]
pub struct SnipCard {
    /// Pinned snip file name and dock edge (`top` when `bottom == false`, `bottom` when true).
    pub pin: Option<SnipPin>,
    /// Full-width dock strip in screen pixels; empty when no card is pinned.
    pub band: Rect,
    /// The snip picture scaled to fit the card.
    pub pic: Option<Canvas>,
    /// Hit rects for the card's header buttons (`CH_SOURCE`, `CH_SIDE`, `CH_CLOSE`).
    pub hits: HitList,
    /// Whether `snip_pin_load()` has been checked at least once for this editor session.
    pub loaded: bool,
    /// Source metadata parsed from the snip's PNG chunk, when present.
    pub meta: Option<SnipMeta>,
    /// True when the loaded snip PNG had no valid source metadata chunk (greys out Source).
    pub no_source: bool,
    /// Header row height in screen pixels from the last layout.
    pub header_h: i32,
    /// Currently pressed header button id (`CH_*`), or `0` when none is pressed.
    pub pressed_id: i32,
    /// `(screen_w, page_top, page_bottom, header_h)` from the last layout; `(0, 0, 0, 0)` if manual.
    pub(crate) layout_key: (i32, i32, i32, i32),
    /// Tick time (ms) the pinned file was last checked to still exist (`card_verify`).
    pub(crate) checked_at: u32,
    btn_source: Rect,
    btn_side: Rect,
    btn_close: Rect,
    name_rect: Rect,
}

fn card_source_label() -> &'static str {
    // TRANSLATORS: button on the pinned snip card's header (about 180 px at 44 px): jumps to the
    // snip's source notebook and page.
    c_("snip", "Source")
}

fn card_side_label(bottom: bool) -> &'static str {
    if bottom {
        // TRANSLATORS: button on the pinned snip card's header (about 160 px at 44 px): moves the
        // card from the bottom of the page to the top.
        c_("snip", "Top")
    } else {
        // TRANSLATORS: button on the pinned snip card's header (about 180 px at 44 px): moves the
        // card from the top of the page to the bottom.
        c_("snip", "Bottom")
    }
}

/// Lays out `c` for a screen of width `screen_w` and writable page strip `page_top..page_bottom`.
/// Scales `c.pic` down (keeping aspect, never upscaling) to fit `screen_w - 2 * ui_px(16.0)` and
/// the remaining height up to `CARD_MAX_FRAC * (page_bottom - page_top)`.
pub fn card_layout(c: &mut SnipCard, screen_w: i32, page_top: i32, page_bottom: i32, header_h: i32) {
    hits_clear(&mut c.hits);
    c.btn_source = RECT_EMPTY;
    c.btn_side = RECT_EMPTY;
    c.btn_close = RECT_EMPTY;
    c.name_rect = RECT_EMPTY;
    c.header_h = 0;
    c.layout_key = (screen_w, page_top, page_bottom, header_h);

    let Some(pin) = c.pin.as_ref() else {
        c.band = RECT_EMPTY;
        return;
    };
    let page_h = page_bottom - page_top;
    if screen_w <= 0 || page_h <= 0 {
        c.band = RECT_EMPTY;
        return;
    }

    let bottom = pin.bottom;
    let max_band_h = ((page_h as f32) * CARD_MAX_FRAC).floor() as i32;
    let hdr_h = header_h.clamp(1, max_band_h.max(1));
    let pad_x = ui_px(16.0);
    let max_pic_w = (screen_w - 2 * pad_x).max(1);
    let max_pic_h = (max_band_h - hdr_h).max(0);

    let pic_h = if let Some(src) = c.pic.as_ref().filter(|p| p.w > 0 && p.h > 0 && max_pic_h > 0) {
        let sc = (max_pic_w as f32 / src.w as f32).min(max_pic_h as f32 / src.h as f32).min(1.0);
        let fw = ((src.w as f32 * sc).round() as i32).clamp(1, max_pic_w);
        let fh = ((src.h as f32 * sc).round() as i32).clamp(1, max_pic_h);
        if src.w != fw || src.h != fh {
            let mut scaled = Canvas::default();
            if canvas_init(&mut scaled, fw, fh) == 0 {
                canvas_downsample(&mut scaled, src);
                c.pic = Some(scaled);
            }
        }
        fh
    } else {
        0
    };

    let band_h = (hdr_h + pic_h).min(max_band_h.max(hdr_h));
    let band_y = if bottom { page_bottom - band_h } else { page_top };
    c.band = Rect { x: 0, y: band_y, w: screen_w, h: band_h };
    c.header_h = hdr_h;

    let pad_y = ui_px(12.0).min(hdr_h / 6);
    let bh = (hdr_h - 2 * pad_y).max(1);
    let by = band_y + (hdr_h - bh) / 2;
    let gap = ui_px(12.0);
    let close_w = bh;

    let side_lbl = card_side_label(bottom);
    let src_lbl = card_source_label();
    let max_btn_w = ((screen_w - 2 * pad_x - close_w - 3 * gap) / 3).max(bh);
    let min_btn_w = ui_px(130.0).min(max_btn_w);
    let side_w = ui_button_need_w(bh, IconKind::None, side_lbl, ButtonStyle::Plain).clamp(min_btn_w, max_btn_w);
    let src_w = ui_button_need_w(bh, IconKind::None, src_lbl, ButtonStyle::Plain).clamp(min_btn_w, max_btn_w);

    c.btn_close = Rect { x: screen_w - pad_x - close_w, y: by, w: close_w, h: bh };
    c.btn_side = Rect { x: c.btn_close.x - gap - side_w, y: by, w: side_w, h: bh };
    c.btn_source = Rect { x: c.btn_side.x - gap - src_w, y: by, w: src_w, h: bh };
    c.name_rect = Rect { x: pad_x, y: band_y, w: (c.btn_source.x - gap - pad_x).max(0), h: hdr_h };

    if !c.no_source {
        hits_add(&mut c.hits, c.btn_source, CH_SOURCE, 0);
    }
    hits_add(&mut c.hits, c.btn_side, CH_SIDE, 0);
    hits_add(&mut c.hits, c.btn_close, CH_CLOSE, 0);
}

/// Paints the pinned card into `dst` clipped to `clip`.
pub fn card_paint(c: &SnipCard, dst: &mut Canvas, clip: Rect) {
    let Some(pin) = c.pin.as_ref() else { return };
    if rect_is_empty(c.band) || !rect_overlaps(clip, c.band) {
        return;
    }

    let prev_clip = dst.clip;
    let eff_clip = rect_intersect(prev_clip, clip);
    if rect_is_empty(eff_clip) {
        return;
    }
    canvas_set_clip(dst, eff_clip);

    let b = c.band;
    let border = ui_px(3.0).max(1);
    canvas_fill(dst, b, 255);

    // Header row: cut-short name on the left, Source / Top-or-Bottom / Close on the right.
    if c.header_h > 0 {
        let name = snip_name_shown(&pin.file);
        if !name.is_empty() && c.name_rect.w > 0 {
            ui_text_name(dst, FontFace::Bold, ui_text_size(), ui_small_size(), c.name_rect, &name, 1, 0);
        }

        let src_style = if c.no_source {
            ButtonStyle::Disabled
        } else if c.pressed_id == CH_SOURCE {
            ButtonStyle::Selected
        } else {
            ButtonStyle::Plain
        };
        let side_style = if c.pressed_id == CH_SIDE { ButtonStyle::Selected } else { ButtonStyle::Plain };
        let close_style = if c.pressed_id == CH_CLOSE { ButtonStyle::Selected } else { ButtonStyle::Plain };

        if !rect_is_empty(c.btn_source) {
            ui_button(dst, c.btn_source, IconKind::None, card_source_label(), src_style);
        }
        if !rect_is_empty(c.btn_side) {
            ui_button(dst, c.btn_side, IconKind::None, card_side_label(pin.bottom), side_style);
        }
        if !rect_is_empty(c.btn_close) {
            ui_button(dst, c.btn_close, IconKind::Close, "", close_style);
        }
    }

    // Picture centred under the header row.
    let pic_area_h = (b.h - c.header_h).max(0);
    if let Some(pic) = c.pic.as_ref().filter(|p| p.w > 0 && p.h > 0 && pic_area_h > 0) {
        let ox = b.x + (b.w - pic.w) / 2;
        let oy = b.y + c.header_h + (pic_area_h - pic.h) / 2;
        canvas_blit(dst, pic, Rect { x: 0, y: 0, w: pic.w, h: pic.h }, ox, oy);
    }

    // Hairline separating header and picture.
    if c.header_h > 0 && pic_area_h > 0 {
        let line_h = ui_line().max(1);
        canvas_fill(dst, Rect { x: b.x + border, y: b.y + c.header_h - line_h, w: (b.w - 2 * border).max(0), h: line_h }, 180);
    }

    // Solid 3 px border around the card band.
    canvas_fill(dst, Rect { x: b.x, y: b.y, w: b.w, h: border }, 0);
    canvas_fill(dst, Rect { x: b.x, y: b.y + b.h - border, w: b.w, h: border }, 0);
    canvas_fill(dst, Rect { x: b.x, y: b.y, w: border, h: b.h }, 0);
    canvas_fill(dst, Rect { x: b.x + b.w - border, y: b.y, w: border, h: b.h }, 0);

    dst.clip = prev_clip;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn band_is_at_most_forty_percent() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut src = Canvas::default();
        assert_eq!(canvas_init(&mut src, 1000, 3000), 0);
        canvas_fill(&mut src, Rect { x: 0, y: 0, w: 1000, h: 3000 }, 200);
        let mut c = SnipCard {
            pin: Some(SnipPin { file: "Tall.png".into(), bottom: false }),
            pic: Some(src),
            ..Default::default()
        };
        let header_h = ui_px(108.0);
        card_layout(&mut c, 1000, 0, 1400, header_h);
        assert_eq!(c.band.x, 0);
        assert_eq!(c.band.y, 0);
        assert_eq!(c.band.w, 1000);
        assert!(c.band.h <= 560, "band.h {} > 560", c.band.h);
        let pic = c.pic.as_ref().expect("scaled pic");
        assert_eq!(pic.h, c.band.h - header_h);
        // 1000:3000 = 1:3 aspect ratio.
        let want_w = ((pic.h as f32) * (1000.0 / 3000.0)).round() as i32;
        assert!((pic.w - want_w).abs() <= 1, "pic.w {} vs expected {} (pic.h {})", pic.w, want_w, pic.h);
    }

    #[test]
    fn bottom_band_ends_at_the_screen_bottom() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut src = Canvas::default();
        assert_eq!(canvas_init(&mut src, 600, 300), 0);
        canvas_fill(&mut src, Rect { x: 0, y: 0, w: 600, h: 300 }, 220);
        let mut c = SnipCard {
            pin: Some(SnipPin { file: "Wide.png".into(), bottom: true }),
            pic: Some(src),
            ..Default::default()
        };
        let header_h = ui_px(108.0);
        card_layout(&mut c, 1000, 78, 1400, header_h);
        assert_eq!(c.band.x, 0);
        assert_eq!(c.band.w, 1000);
        assert_eq!(c.band.y + c.band.h, 1400);
        assert!(c.band.h <= ((1400 - 78) as f32 * CARD_MAX_FRAC).floor() as i32);

        // Painting draws the border and picture inside the band and leaves pixels outside untouched.
        let mut dst = Canvas::default();
        assert_eq!(canvas_init(&mut dst, 1000, 1400), 0);
        canvas_fill(&mut dst, Rect { x: 0, y: 0, w: 1000, h: 1400 }, 123);
        card_paint(&c, &mut dst, Rect { x: 0, y: 0, w: 1000, h: 1400 });
        assert_eq!(dst.px[0], 123);
        assert_eq!(dst.px[(c.band.y * dst.stride + 500) as usize], 0);
        let mid_y = c.band.y + header_h + (c.band.h - header_h) / 2;
        assert_eq!(dst.px[(mid_y * dst.stride + 500) as usize], 220);
    }
}

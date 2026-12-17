//! Placing a snip onto the open page (fork: Snip, phase B).
//!
//! The Snips viewer's Place puts the snip over the open page, at the size it had on its source page (its capture
//! zoom undone) and in the middle of what the screen shows. A contact on the page moves it; Smaller and Larger size
//! it; Place makes it part of the page's paper and Cancel (or Back) leaves the page as it was.
//!
//! Placing draws the page's paper alone (lines, grid, template or an earlier placed snip, never the ink), puts the
//! snip's pixels over it and keeps the result as one of the notebook's pictures (bg/<id>.png, as a photo is
//! kept). The page then goes onto that picture, one paper change in the page's history, so Undo takes the snip off
//! again. The page's strokes stay strokes, over the snip. The picture has the template role, as Ask's answer pages
//! do, so nothing that counts a document's pages (Ask and Digest's book text, Zotero ink's page map) counts it; the
//! notebook's `snip-papers.txt` (crate::snip) lists such pictures, so a page added after one gets the notebook's
//! paper (store_new_page_paper) and not the snip. A page on a document's picture (a PDF's, a Zotero PDF's, a photo)
//! is refused. The page's picture is gray: a colour template under a placed snip loses its colour.

use super::*;

/// How much one tap on Smaller or Larger changes the snip's size.
const PLACE_STEP: f32 = 1.25;

/// Mixed into a placed page's content hash, so its bg/index.ini key is never a photo's of the same bytes.
const SNIP_PAPER_SALT: u64 = 0x736e_6970_2d70_6170;

/// Drops every placing field (the mode itself is the caller's).
pub(in crate::editor) fn place_clear(st: &mut SnipState) {
    st.place = None;
    st.place_rect = RECT_EMPTY;
    st.place_scale = 0.0;
    st.place_grab = None;
    st.place_moved = false;
    st.place_press = Press::default();
    st.place_base = None;
    st.place_file.clear();
}

/// Why the open page cannot take a snip on its paper (a toast), or None when it can. Read-only pages are
/// refuse_readonly's to say.
fn place_refusal(a: &App) -> Option<&'static str> {
    let s = ed_ref(a);
    let Some(p) = s.open_page().filter(|_| s.open) else {
        return Some(tr("No page open."));
    };
    if s.zotero_src.is_some() {
        // TRANSLATORS: a toast (one line): Place in the Snips viewer on a page of a Zotero PDF, whose paper is the
        // PDF's page (a snip would change what Zotero sync and its highlights rely on).
        return Some(tr("Snips can't go onto a Zotero PDF's pages."));
    }
    if paper_is_document(p.paper) {
        // TRANSLATORS: a toast (one line): Place in the Snips viewer on a page imported from a document (a PDF's
        // page, a photo), whose paper is that document's page.
        return Some(tr("Snips can't go onto an imported page."));
    }
    None
}

/// The snip's size on the page at `scale` (page px per snip px), at least 1 px a side.
fn place_size(pic: &Canvas, scale: f32) -> (i32, i32) {
    (((pic.w as f32 * scale).round() as i32).max(1), ((pic.h as f32 * scale).round() as i32).max(1))
}

/// The scales Smaller and Larger stay within: the smaller side at least `SNIP_MIN_MM`, the snip within the page.
fn scale_bounds(pic: &Canvas, pgw: i32, pgh: i32, dpi: f32) -> (f32, f32) {
    let hi = (pgw as f32 / pic.w.max(1) as f32).min(pgh as f32 / pic.h.max(1) as f32);
    let lo = (mm_to_px(SNIP_MIN_MM, dpi) / pic.w.min(pic.h).max(1) as f32).min(hi);
    (lo, hi)
}

/// `r` moved (never resized) to lie on the page.
fn clamp_to_page(r: Rect, pgw: i32, pgh: i32) -> Rect {
    Rect { x: clampi(r.x, 0, (pgw - r.w).max(0)), y: clampi(r.y, 0, (pgh - r.h).max(0)), w: r.w, h: r.h }
}

/// Puts the snip at page rect `r` and its outline at the matching screen rect. The screen rect both covered.
fn place_set(a: &mut App, r: Rect) -> Rect {
    let was = ed_ref(a).snip.box_;
    let s = ed(a);
    s.snip.place_rect = r;
    s.snip.box_ = snip_rect_on_screen(s, r);
    let now = s.snip.box_;
    box_dirty(a, was, now)
}

/// Starts placing snip `file` (its source `meta`) over the open page, from the Snips viewer's Place. A page that
/// cannot take it, or a snip that does not read, is said so and nothing changes.
pub(in crate::editor) fn snip_place_begin(a: &mut App, file: &str, meta: Option<&SnipMeta>) {
    if let Some(why) = place_refusal(a) {
        app_toast(a, why, 4000);
        return;
    }
    if refuse_readonly(a) || ed_ref(a).snip.mode == SnipMode::Saving {
        return;
    }
    let pic = match snip_read(file) {
        Ok((pic, _)) if pic.w > 0 && pic.h > 0 => pic,
        Ok(_) => {
            app_toast(a, &snip_err_text(SnipErr::NotRead), 4000);
            return;
        }
        Err(e) => {
            app_toast(a, &snip_err_text(e), 4000);
            return;
        }
    };
    let (pgw, pgh) = (ed_ref(a).pgw, ed_ref(a).pgh);
    // At the size it had on its source page: a snip taken at 2x zoom is twice its page size in pixels.
    let (lo, hi) = scale_bounds(&pic, pgw, pgh, a.dpi);
    let want = meta.filter(|m| m.zoom > 0.0).map_or(1.0, |m| 1.0 / m.zoom);
    let scale = want.clamp(lo, hi);
    let (w, h) = place_size(&pic, scale);
    // In the middle of the page area the screen shows (below a top card, above a bottom one).
    let view = page_bounds(a);
    let (mut top, mut bottom) = (view.y, view.y + view.h);
    {
        let c = &ed_ref(a).snip.card;
        if !rect_is_empty(c.band) {
            if c.pin.as_ref().is_some_and(|p| p.bottom) {
                bottom = bottom.min(c.band.y);
            } else {
                top = top.max(c.band.y + c.band.h);
            }
        }
    }
    if bottom <= top {
        (top, bottom) = (view.y, view.y + view.h);
    }
    let (mut cx, mut cy) = (0.0, 0.0);
    to_page(ed_ref(a), (view.x + view.w / 2) as f32, ((top + bottom) / 2) as f32, &mut cx, &mut cy);
    let r = clamp_to_page(Rect { x: cx.round() as i32 - w / 2, y: cy.round() as i32 - h / 2, w, h }, pgw, pgh);
    place_start(a, pic, file, r, scale, None);
    // TRANSLATORS: a toast (one line) when a snip is put over the page from the Snips viewer: it is moved with a
    // finger or the pen before Place makes it part of the page.
    app_toast(a, tr("Drag the snip where it goes, then tap Place."), 4000);
}

/// Placing begins: snip `pic` (file `file`) at page rect `r` and `scale`, to go onto `base` (a pick-up: the paper the
/// snip was first placed onto) or onto the page's paper as it is (None).
fn place_start(a: &mut App, pic: Canvas, file: &str, r: Rect, scale: f32, base: Option<PaperKind>) {
    if ed_ref(a).snip.mode != SnipMode::Off {
        snip_mode_leave(a);
    }
    sel_off(a);
    close_front(a, true);
    let pid = ed_ref(a).open_pid();
    let (aw, ah) = (a.w, a.h);
    {
        let s = ed(a);
        if s.owner == Owner::Snip {
            s.owner = Owner::None;
        }
        s.snip.mode = SnipMode::Placing;
        s.snip.page = pid;
        s.snip.notebook = s.nb.id.as_str().to_string();
        s.snip.screen = (aw, ah);
        s.snip.box_ = RECT_EMPTY;
        s.snip.bar = RECT_EMPTY;
        hits_clear(&mut s.snip.hits);
        s.snip.pressed = None;
        s.snip.pending = None;
        place_clear(&mut s.snip);
        s.snip.place = Some(pic);
        s.snip.place_scale = scale;
        s.snip.place_file = file.to_string();
        s.snip.place_base = base;
    }
    let d = place_set(a, r);
    layout_bar(a);
    let dirty = rect_union(d, ed_ref(a).snip.bar);
    compose(a, dirty);
    app_invalidate(a, dirty, RefreshMode::Ui);
    repaint_panel(a, RefreshMode::Ui);
}

/// Phase A (pick-up): a tap in Snip mode at page point (`px`, `py`) on the last snip placed on this page picks it
/// up again: placing begins with it where it is, and Place puts it onto the paper it was first placed onto (so it
/// is moved, not copied). Whether it did. Only the last snip placed on a page can be picked up (the ones before are
/// in its picture); a page whose record is gone (an earlier build's list, a copied notebook) has none.
pub(in crate::editor) fn place_pick_up(a: &mut App, px: f32, py: f32) -> bool {
    let (nb, k) = {
        let s = ed_ref(a);
        let Some(p) = s.open_page().filter(|_| s.open) else { return false };
        (s.nb.clone(), p.paper)
    };
    if !snip_is_placed_paper(&nb, k) {
        return false;
    }
    let Some(rec) = snip_placed_find(nb.id.as_str(), paper_image_id(k)) else { return false };
    let (x, y) = (px.floor() as i32, py.floor() as i32);
    if !rect_contains(rec.rect, x, y) || place_refusal(a).is_some() || refuse_readonly(a) {
        return false;
    }
    let pic = match snip_read(&rec.file) {
        Ok((pic, _)) if pic.w > 0 && pic.h > 0 => pic,
        _ => {
            // TRANSLATORS: a toast (one line): a tap on a placed snip in Snip mode, whose snip file is gone (renamed or
            // deleted in the Snips tray), so it cannot be picked up again.
            app_toast(a, tr("This snip's file is gone: it can't be moved."), 4000);
            return true;
        }
    };
    place_start(a, pic, &rec.file, rec.rect, rec.scale, Some(rec.base));
    // TRANSLATORS: a toast (one line) when a placed snip is picked up again in Snip mode: it is moved or sized, and
    // Place puts it down in its new place.
    app_toast(a, tr("Move the snip, then tap Place."), 4000);
    true
}

/// A contact down on the page (not the bar, not the panel) while placing: it moves the snip.
pub(in crate::editor) fn place_down(a: &mut App, ev: &InEvent) -> bool {
    let s = ed(a);
    s.owner = Owner::Snip;
    s.snip.place_grab = Some((ev.x, ev.y, s.snip.place_rect));
    s.snip.place_moved = false;
    s.snip.fast_dirty = RECT_EMPTY;
    press_begin(&mut s.snip.place_press, ev.x, ev.y, ev.t_ms);
    true
}

/// Move (`ph == 1`) and lift (`ph == 2`) of a contact moving the snip: its outline follows (fast refresh, the
/// pixels left out); on the lift the snip is drawn where it now is and the bar comes under it. A cancelled
/// contact puts it back.
pub(in crate::editor) fn place_pointer(a: &mut App, ph: i32, ev: &InEvent) {
    let Some((x0, y0, r0)) = ed_ref(a).snip.place_grab else { return };
    let (pgw, pgh, zoom) = {
        let s = ed_ref(a);
        (s.pgw, s.pgh, s.zoom.max(0.01))
    };
    let cancelled = touch_cancelled(ev);
    if !cancelled {
        press_move(&mut ed(a).snip.place_press, ev.x, ev.y);
    }
    // (a contact that stays within the tap slop moves nothing: a tap, a resting finger's jitter)
    let r = if cancelled || !ed_ref(a).snip.place_press.moved {
        r0
    } else {
        let dx = ((ev.x - x0) / zoom).round() as i32;
        let dy = ((ev.y - y0) / zoom).round() as i32;
        clamp_to_page(Rect { x: r0.x + dx, y: r0.y + dy, ..r0 }, pgw, pgh)
    };
    if ph != 2 {
        if r == ed_ref(a).snip.place_rect && ed_ref(a).snip.place_moved {
            return;
        }
        if r == r0 && !ed_ref(a).snip.place_moved {
            return;
        }
        ed(a).snip.place_moved = true;
        let d = place_set(a, r);
        if !rect_is_empty(d) {
            compose(a, d);
            app_invalidate(a, d, RefreshMode::Fast);
            let s = ed(a);
            s.snip.fast_dirty = rect_union(s.snip.fast_dirty, d);
        }
        return;
    }
    let moved = ed_ref(a).snip.place_moved;
    {
        let s = ed(a);
        s.snip.place_grab = None;
        s.snip.place_moved = false;
        s.owner = Owner::None;
    }
    if !moved {
        return;
    }
    let old_bar = ed_ref(a).snip.bar;
    let d = place_set(a, r);
    // the box the pixels were left out of, and all the move refreshed fast (place_set's dirty is only the last
    // step's: where the snip set out from would stay dithered)
    let d = rect_union(d, box_dirty(a, ed_ref(a).snip.box_, RECT_EMPTY));
    let d = rect_union(d, take_fast_dirty(a));
    layout_bar(a);
    let dirty = rect_union(rect_union(d, old_bar), ed_ref(a).snip.bar);
    compose(a, dirty);
    app_invalidate(a, dirty, RefreshMode::Ui);
}

/// Smaller or Larger: the snip a step smaller or larger about its middle, held to the page.
pub(in crate::editor) fn place_resize(a: &mut App, larger: bool) {
    let (pgw, pgh, dpi) = (ed_ref(a).pgw, ed_ref(a).pgh, a.dpi);
    let (scale, r) = {
        let s = ed_ref(a);
        let Some(pic) = s.snip.place.as_ref() else { return };
        let (lo, hi) = scale_bounds(pic, pgw, pgh, dpi);
        let want = if larger { s.snip.place_scale * PLACE_STEP } else { s.snip.place_scale / PLACE_STEP };
        let scale = want.clamp(lo, hi);
        let (w, h) = place_size(pic, scale);
        let old = s.snip.place_rect;
        let (cx, cy) = (old.x + old.w / 2, old.y + old.h / 2);
        (scale, clamp_to_page(Rect { x: cx - w / 2, y: cy - h / 2, w, h }, pgw, pgh))
    };
    if r == ed_ref(a).snip.place_rect {
        return;
    }
    ed(a).snip.place_scale = scale;
    let old_bar = ed_ref(a).snip.bar;
    let d = place_set(a, r);
    layout_bar(a);
    let dirty = rect_union(rect_union(d, old_bar), ed_ref(a).snip.bar);
    compose(a, dirty);
    app_invalidate(a, dirty, RefreshMode::Ui);
}

/// Draws the snip's pixels at its place (inside `compose`, the clip already `r`), on the page area only; not while
/// a contact moves it (its outline alone follows then).
pub(in crate::editor) fn place_draw_pixels(a: &mut App, r: Rect) {
    let area = rect_intersect(r, page_bounds(a));
    let Some(s) = a.ed.as_deref() else { return };
    if s.snip.place_moved || rect_is_empty(area) {
        return;
    }
    let Some(pic) = s.snip.place.as_ref() else { return };
    let on = snip_rect_on_screen(s, s.snip.place_rect);
    if rect_is_empty(on) || !rect_overlaps(on, area) {
        return;
    }
    let clip = a.screen.clip;
    for piece in place_pieces(s, area) {
        canvas_set_clip(&mut a.screen, piece);
        canvas_blit_fit(&mut a.screen, pic, on);
    }
    a.screen.clip = clip;
}

/// `r` less what `cut` covers: up to four rects.
fn rect_minus(r: Rect, cut: Rect) -> Vec<Rect> {
    let c = rect_intersect(r, cut);
    if rect_is_empty(c) {
        return if rect_is_empty(r) { Vec::new() } else { vec![r] };
    }
    let parts = [
        Rect { x: r.x, y: r.y, w: r.w, h: c.y - r.y },
        Rect { x: r.x, y: c.y + c.h, w: r.w, h: r.y + r.h - (c.y + c.h) },
        Rect { x: r.x, y: c.y, w: c.x - r.x, h: c.h },
        Rect { x: c.x + c.w, y: c.y, w: r.x + r.w - (c.x + c.w), h: c.h },
    ];
    parts.into_iter().filter(|p| !rect_is_empty(*p)).collect()
}

/// The parts of `area` (screen px) the snip and its outline may be drawn on while placing: not the panel, the
/// pinned card nor the widgets, which stay over it as they stay over the page.
pub(in crate::editor) fn place_pieces(s: &EditorState, area: Rect) -> Vec<Rect> {
    let mut out = vec![area];
    let widgets = s.widgets.frames.iter().map(|f| f.rect());
    for cut in [s.panel, s.snip.card.band].into_iter().chain(widgets) {
        if rect_is_empty(cut) {
            continue;
        }
        out = out.into_iter().flat_map(|p| rect_minus(p, cut)).collect();
    }
    out
}

/// The open page's paper alone (what page_render draws under the strokes), page size; None when it cannot be
/// drawn as it is (a picture not made yet, no memory).
fn paper_alone(a: &App) -> Option<Canvas> {
    let s = ed_ref(a);
    let k = s.snip.place_base.unwrap_or(s.open_page()?.paper);
    let mut full = Canvas::default();
    if canvas_init(&mut full, s.pgw, s.pgh) != 0 {
        return None;
    }
    let whole = Rect { x: 0, y: 0, w: s.pgw, h: s.pgh };
    if paper_is_image(k) {
        let was = bgimage_take_missing();
        bgimage_render(&mut full, s.nb.id.as_str(), k, whole);
        let missing = bgimage_take_missing();
        if was {
            bgimage_note_missing(); // (the editor's own flag, as it was)
        }
        if missing {
            return None;
        }
    } else {
        paper_render(&mut full, k, whole, a.dpi);
    }
    Some(full)
}

/// The page picture with the snip on it: its key (bg/index.ini) and its pixels.
fn placed_picture(paper: &Canvas, pic: &Canvas, at: Rect) -> (u64, BgPicture) {
    let mut out = Canvas::default();
    if canvas_init(&mut out, paper.w, paper.h) != 0 {
        return (0, BgPicture::default());
    }
    canvas_blit(&mut out, paper, Rect { x: 0, y: 0, w: paper.w, h: paper.h }, 0, 0);
    canvas_blit_fit(&mut out, pic, at);
    let mut px = Vec::with_capacity((out.w * out.h) as usize);
    for y in 0..out.h {
        let at = (y * out.stride) as usize;
        px.extend_from_slice(&out.px[at..at + out.w as usize]);
    }
    let content = bgimage_content_hash(&px) ^ SNIP_PAPER_SALT;
    let key = bgimage_photo_key(content, px.len(), out.w, out.h);
    (key, BgPicture { px, w: out.w, h: out.h, ch: 1 })
}

/// Keeps `p` as one of notebook `nb`'s pictures under `key`: its id, or None when it could not be written.
fn keep_picture(nb: &str, key: u64, p: &BgPicture) -> Option<u32> {
    let mut dir = String::new();
    if bgimage_dir(nb, &mut dir, 700) != 0 || mkdir_p(&dir) != 0 {
        return None;
    }
    let mut ix = BgIndex::default();
    let (mut id, mut added) = (0u32, false);
    let rc = bgindex_load(&dir, &mut ix);
    let rc = if rc == 0 { bgindex_claim(&mut ix, &dir, key, &mut id, &mut added) } else { rc };
    let saved = rc == 0 && (!added || bgindex_save(&dir, &ix) == 0);
    bgindex_free(&mut ix);
    if !saved {
        return None;
    }
    let mut file = String::new();
    bgimage_file(&dir, id, &mut file, 800);
    if std::fs::metadata(&file).is_err() {
        if bgimage_write_png(&file, p) != 0 {
            return None;
        }
        bgimage_retry_missing(); // (a failure remembered for this id would draw it white)
    }
    Some(id)
}

fn place_failed(a: &mut App) {
    // TRANSLATORS: a toast (one line): Place could not make the page's new paper (storage full or read-only).
    app_toast(a, tr("Couldn't place the snip."), 4000);
}

/// Place: the snip becomes part of the page's paper (one paper change: Undo takes it off) and placing ends.
pub(in crate::editor) fn place_commit(a: &mut App) {
    if let Some(why) = place_refusal(a) {
        app_toast(a, why, 4000);
        return;
    }
    if refuse_readonly(a) {
        return;
    }
    let Some(paper) = paper_alone(a) else {
        let nb = ed_ref(a).nb.id.as_str().to_string();
        if bg_pending(BgKind::Template, &nb) || bg_pending(BgKind::PageTemplate, &nb) {
            // TRANSLATORS: a toast (one line): Place while the page's own picture paper is still being made.
            app_toast(a, tr("The page isn't ready yet. Try again in a moment."), 4000);
        } else {
            qlog!("snip: %s: the open page's picture is missing or does not read: not placed", &nb);
            // TRANSLATORS: a toast (one line): Place on a page whose picture paper is gone or damaged (it draws white).
            app_toast(a, tr("Couldn't place the snip: the page's picture is missing."), 4000);
        }
        return;
    };
    let (key, pic) = {
        let s = ed_ref(a);
        let Some(snip) = s.snip.place.as_ref() else { return };
        placed_picture(&paper, snip, s.snip.place_rect)
    };
    drop(paper);
    if pic.px.is_empty() {
        place_failed(a);
        return;
    }
    let nb = ed_ref(a).nb.id.as_str().to_string();
    let Some(id) = keep_picture(&nb, key, &pic) else {
        place_failed(a);
        return;
    };
    drop(pic);
    // (listed before the page goes onto it: a page added after it then gets the notebook's paper, never the snip)
    let rec = {
        let s = ed_ref(a);
        SnipPlaced {
            id,
            base: s.snip.place_base.unwrap_or_else(|| s.open_page().map_or(PaperKind::default(), |p| p.paper)),
            rect: s.snip.place_rect,
            scale: s.snip.place_scale,
            file: s.snip.place_file.clone(),
        }
    };
    if !snip_papers_add_placed(&nb, id, Some(&rec)) {
        qlog!("snip: %s: snip-papers.txt not written (picture %06x)", &nb, id);
    }
    qlog!("snip: %s placed on %s as bg/%06x.png", &ed_ref(a).snip.place_file, &nb, id);
    // Placing ends without a refresh of its own: the new paper redraws the whole page.
    {
        let s = ed(a);
        if s.owner == Owner::Snip {
            s.owner = Owner::None;
        }
        s.snip.mode = SnipMode::Off;
        s.snip.page = 0;
        s.snip.screen = (0, 0);
        s.snip.box_ = RECT_EMPTY;
        s.snip.bar = RECT_EMPTY;
        hits_clear(&mut s.snip.hits);
        s.snip.pressed = None;
        place_clear(&mut s.snip);
    }
    let k = paper_image(PAPER_ROLE_TEMPLATE, id);
    if ed_ref(a).open_page().is_some_and(|p| p.paper != k) {
        apply_paper(a, k);
    } else {
        compose_all(a, RefreshMode::Full);
    }
    repaint_panel(a, RefreshMode::Ui);
    // TRANSLATORS: a toast (one line): a snip was placed onto the page's paper; Undo removes it again.
    app_toast(a, tr("Snip placed. Undo takes it off."), 3000);
}

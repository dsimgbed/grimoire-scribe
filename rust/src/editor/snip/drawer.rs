//! The Snips drawer in the editor (fork: Snip).
//!
//! The side panel's Snips drawer button (and the unbound `snips-drawer` action) shows or hides the drawer of
//! `crate::snipdrawer` over an edge of the page area. It is drawn in compose right after the pinned card and takes the
//! contacts that start on it before the card does; the page beside it stays writable (a stroke that reaches it ends
//! at its edge, see `drawer_cuts`). What it shows is remembered in `snip-drawer.txt`, so a hide and show again, another
//! notebook or a restart bring it back as it was. Its tile pictures are made one a tick, never in compose.

use super::*;
use crate::snipdrawer::*;

/// How long fresh tiles wait to be refreshed together (ms), as the Snips sheet's.
const DRAWER_SHOW_MS: u32 = 300;

thread_local! {
    /// Whether the library has a snip (the panel's drawer button shows then): None until first looked at.
    static SNIPS_ANY: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The panel's extra button for the drawer, in buttons (`panel_height`'s `pins`): 1 once there is a snip, so a
/// panel without snips is the panel as it was.
pub(in crate::editor) fn drawer_button_extra() -> i32 {
    (SNIPS_ANY.with(|c| c.get()) == Some(true)) as i32
}

/// Looks at the snips library again: when having snips changed (the first saved, the last deleted), the panel is
/// fitted again, with or without its drawer button, and placed and drawn again where it is once it has a place (a
/// notebook's first open places it before this first look).
pub(in crate::editor) fn drawer_snips_changed(a: &mut App) {
    let any = !snips_list().is_empty();
    // (not looked at yet and no snips are the same panel: only a button come or gone fits it again)
    if SNIPS_ANY.with(|c| c.replace(Some(any))).unwrap_or(false) == any {
        return;
    }
    if a.ed.is_some() && ed_ref(a).open && !rect_is_empty(ed_ref(a).panel) {
        panel_changed(a);
    } else {
        fit_panel_to(&a.settings, a.h);
    }
}

/// Draws the Snips drawer button under the panel's other buttons, once there is a snip (selected while the drawer
/// is open).
pub(in crate::editor) fn drawer_panel_button(c: &mut Canvas, s: &mut EditorState, x: i32, y: &mut i32, w: i32) {
    if drawer_button_extra() == 0 {
        return;
    }
    let r = Rect { x, y: *y, w, h: btn_h() };
    if s.snip.drawer.saved.open {
        snip_icon_button(c, r);
    } else {
        ui_button(c, r, IconKind::None, "", ButtonStyle::Plain);
        snip_icon(c, rect_inflate(r, -ui_px(8.0)), 0);
    }
    hits_add(&mut s.hits, r, P_SNIP_DRAWER, 0);
    s.panel_cells.push(r);
    *y += btn_h() + gap();
}

/// What the drawer is laid out against now: the page area less the pinned card's band and the Anki band, and the panel.
pub(in crate::editor) fn drawer_geom(a: &App) -> DrawerGeom {
    let s = ed_ref(a);
    let (top, bottom) = card_page_span(a);
    let (mut y0, mut y1) = (top, bottom);
    let mut cut = |b: Rect| {
        if rect_is_empty(b) {
            return;
        }
        if b.y + b.h / 2 < (y0 + y1) / 2 {
            y0 = y0.max(b.y + b.h);
        } else {
            y1 = y1.min(b.y);
        }
    };
    if s.snip.card.pin.is_some() {
        cut(s.snip.card.band);
    }
    if let Some(b) = anki::band_rect(a) {
        cut(b);
    }
    let panel_left = if s.view_w > 0 && s.panel.w > 0 {
        s.panel.x + s.panel.w / 2 < s.view_w / 2
    } else {
        a.settings.panel_x >= 0 && a.settings.panel_x < a.w / 2
    };
    DrawerGeom {
        area: Rect { x: 0, y: y0, w: a.w, h: (y1 - y0).max(0) },
        panel: s.panel,
        panel_left,
        px_per_mm: a.dpi / 25.4,
        header_h: card_header_h(),
    }
}

/// Lists the snips again, keeping the pictures already made, the held snip and the one shown large while they exist.
/// Returns whether the list changed.
fn drawer_relist(a: &mut App) -> bool {
    let list = snips_list();
    let d = &mut ed(a).snip.drawer;
    let same = list.len() == d.list.len() && list.iter().zip(&d.list).all(|(x, y)| x.file == y.file && x.mtime == y.mtime);
    if same {
        return false;
    }
    let held_file = d.held.and_then(|k| d.list.get(k)).map(|e| e.file.clone());
    let mut old: Vec<(String, (i64, i64), TilePic)> = std::mem::take(&mut d.list)
        .into_iter()
        .zip(std::mem::take(&mut d.pics))
        .map(|(e, p)| (e.file, e.mtime, p))
        .collect();
    d.sizes = list.iter().map(|e| snip_png_size(&e.file).unwrap_or((1, 1))).collect();
    d.pics = list
        .iter()
        .map(|e| match old.iter().position(|(f, m, _)| *f == e.file && *m == e.mtime) {
            Some(i) => old.swap_remove(i).2,
            None => TilePic::Waiting,
        })
        .collect();
    d.held = held_file.and_then(|f| list.iter().position(|e| e.file == f));
    let any = !list.is_empty();
    if !d.saved.view.is_empty() && !list.iter().any(|e| e.file == d.saved.view) {
        d.saved.view.clear();
        d.view_pic = None;
        d.view_meta = None;
    }
    d.list = list;
    if SNIPS_ANY.with(|c| c.get()).unwrap_or(false) != any {
        drawer_snips_changed(a);
    }
    true
}

/// Reads `snip-drawer.txt` once a run (and the snips, if open), then lays the drawer out for the screen as it is.
/// Touches the disk only on that first call; called where the pinned card is laid out again.
pub(in crate::editor) fn drawer_relayout(a: &mut App) {
    if a.ed.is_none() {
        return;
    }
    if !ed_ref(a).snip.drawer.loaded {
        drawer_snips_changed(a);
        let saved = drawer_saved_load();
        let d = &mut ed(a).snip.drawer;
        d.loaded = true;
        d.saved = saved;
        if d.saved.open {
            drawer_relist(a);
        }
    }
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
}

fn drawer_save(a: &App) {
    drawer_saved_save(&ed_ref(a).snip.drawer.saved);
}

/// Lays out again, composes the drawer's rect and `extra` and refreshes them (Ui), once.
fn drawer_redraw(a: &mut App, extra: Rect) {
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    let r = rect_union(ed_ref(a).snip.drawer.rect, extra);
    if !rect_is_empty(r) {
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

/// Shows the drawer as it was last (edge, page, a snip shown large) and repaints the panel's button.
pub(in crate::editor) fn drawer_show(a: &mut App) {
    if a.ed.is_none() || !ed_ref(a).open {
        return;
    }
    if !ed_ref(a).snip.drawer.loaded {
        drawer_relayout(a);
    }
    ed(a).snip.drawer.saved.open = true;
    drawer_relist(a);
    drawer_save(a);
    drawer_redraw(a, RECT_EMPTY);
    repaint_panel(a, RefreshMode::Ui);
}

/// Hides the drawer (what it showed is kept) and refreshes what it covered.
pub(in crate::editor) fn drawer_hide(a: &mut App) {
    let old = ed_ref(a).snip.drawer.rect;
    {
        let s = ed(a);
        s.snip.drawer.saved.open = false;
        s.snip.drawer.held = None;
        s.snip.drawer.pressed_id = 0;
        s.snip.drawer_pressed = None;
    }
    drawer_save(a);
    drawer_redraw(a, old);
    repaint_panel(a, RefreshMode::Ui);
}

/// Hides the drawer for a Go to source whose area it would cover, without composing what it covered (the caller
/// refreshes once). Returns the rect it covered.
pub(in crate::editor) fn drawer_hide_for_source(a: &mut App) -> Rect {
    let old = ed_ref(a).snip.drawer.rect;
    {
        let s = ed(a);
        s.snip.drawer.saved.open = false;
        s.snip.drawer.held = None;
    }
    drawer_save(a);
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    repaint_panel(a, RefreshMode::Ui);
    old
}

/// The panel button and the `snips-drawer` action.
pub(in crate::editor) fn drawer_toggle(a: &mut App) {
    if ed_ref(a).snip.drawer.saved.open {
        drawer_hide(a);
    } else {
        drawer_show(a);
    }
}

/// Draws the drawer where `r` reaches it (inside compose). Never reads the disk: a panel moved, a turn or a card
/// pinned only lay it out again, and what it covered before is composed away.
pub(in crate::editor) fn drawer_draw(a: &mut App, r: Rect) {
    if a.ed.is_none() || !ed_ref(a).snip.drawer.saved.open || !ed_ref(a).snip.drawer.loaded {
        return;
    }
    let g = drawer_geom(a);
    if g != ed_ref(a).snip.drawer.geom {
        let old = ed_ref(a).snip.drawer.rect;
        drawer_layout(&mut ed(a).snip.drawer, &g);
        // (a snip shown large is fitted again on the next tick, to the new body)
        ed(a).snip.drawer.view_pic = None;
        let now = ed_ref(a).snip.drawer.rect;
        if old != now {
            for x in [old, now] {
                if !rect_is_empty(x) && rect_intersect(x, r) != x {
                    compose(a, x);
                    app_invalidate(a, x, RefreshMode::Ui);
                }
            }
        }
    }
    let App { screen, ed, .. } = a;
    if let Some(s) = ed.as_deref() {
        drawer_paint(&s.snip.drawer, screen, r);
    }
}

/// Whether a contact at `ev` starts on the drawer and nothing drawn above it.
fn drawer_takes(a: &App, ev: &InEvent) -> bool {
    let s = ed_ref(a);
    if !s.snip.drawer.shown() || sheet_open(s) || s.sp_kb.open || (s.lm.state == LmState::Naming && s.lm.kb.open) {
        return false;
    }
    let (x, y) = (ev.x.floor() as i32, ev.y.floor() as i32);
    // Snip mode's bar, and a snip being placed, are drawn above the drawer: their contacts stay theirs.
    let mode = s.snip.mode;
    if matches!(mode, SnipMode::Boxed | SnipMode::Placing)
        && (hits_find(&s.snip.hits, ev.x, ev.y).is_some()
            || rect_contains(s.snip.bar, x, y)
            || (mode == SnipMode::Placing && rect_contains(s.snip.box_, x, y)))
    {
        return false;
    }
    rect_contains(s.snip.drawer.rect, x, y) && !controls_above(a, ev)
}

/// A contact coming down: one on the drawer is its own (a tap on a button acts at the lift; anywhere else on it does
/// nothing and never inks). Returns whether it took the contact.
pub(in crate::editor) fn drawer_down(a: &mut App, ev: &InEvent) -> bool {
    if !drawer_takes(a, ev) {
        return false;
    }
    let hit = hits_find(&ed_ref(a).snip.drawer.hits, ev.x, ev.y).copied();
    let s = ed(a);
    s.owner = Owner::Snip;
    s.snip.drawer_active = true;
    s.snip.drawer_pressed = hit.map(|h| (h.r, h.id, h.arg));
    s.snip.drawer_hold_fired = false;
    press_begin(&mut s.snip.drawer_press, ev.x, ev.y, ev.t_ms);
    if let Some(h) = hit.filter(|h| is_button(h.id)) {
        s.snip.drawer.pressed_id = h.id;
        compose(a, h.r);
        app_invalidate(a, h.r, RefreshMode::Fast);
    }
    true
}

fn is_button(id: i32) -> bool {
    !matches!(id, DH_TILE | DH_END)
}

/// The rest of a contact the drawer took: a tap acts at the lift; a header button let go elsewhere is redrawn.
pub(in crate::editor) fn drawer_pointer(a: &mut App, ph: i32, ev: &InEvent) {
    press_move(&mut ed(a).snip.drawer_press, ev.x, ev.y);
    if ph == 1 {
        return;
    }
    let pressed = ed_ref(a).snip.drawer_pressed;
    let p = ed_ref(a).snip.drawer_press;
    let cancelled = touch_cancelled(ev);
    let held_now = ed_ref(a).snip.drawer_hold_fired;
    {
        let s = ed(a);
        s.snip.drawer_active = false;
        s.snip.drawer_pressed = None;
        s.snip.drawer_hold_fired = false;
        s.snip.drawer.pressed_id = 0;
        s.owner = Owner::None;
    }
    if held_now {
        return;
    }
    let Some((r, id, arg)) = pressed else { return };
    let on = rect_contains(r, ev.x.floor() as i32, ev.y.floor() as i32);
    if !cancelled && on && press_is_tap(&p, r) {
        drawer_act(a, id, arg);
    } else if is_button(id) {
        compose(a, r);
        app_invalidate(a, r, if cancelled { RefreshMode::Fast } else { RefreshMode::Ui });
    }
}

/// What a tap on the drawer's `id` (`arg`: a tile's index) does.
fn drawer_act(a: &mut App, id: i32, arg: i32) {
    if let Some(from) = ed_ref(a).snip.drawer.held {
        match id {
            DH_TILE if arg.max(0) as usize == from => return drawer_unhold(a),
            DH_TILE => return drawer_drop(a, arg.max(0) as usize),
            DH_END => {
                let n = ed_ref(a).snip.drawer.list.len();
                return drawer_drop(a, n);
            }
            DH_CANCEL => return drawer_unhold(a),
            _ => {}
        }
    }
    match id {
        DH_CLOSE => drawer_hide(a),
        DH_TILE => drawer_view_open(a, arg.max(0) as usize),
        DH_BACK => drawer_view_close(a),
        DH_PIN => drawer_view_pin(a),
        DH_SOURCE => drawer_view_source(a),
        DH_EDGE => drawer_next_edge(a),
        DH_PREV | DH_NEXT => {
            let d = &mut ed(a).snip.drawer;
            let last = d.pages.len() as i32 - 1;
            d.saved.page = (d.saved.page + if id == DH_NEXT { 1 } else { -1 }).clamp(0, last.max(0));
            drawer_save(a);
            drawer_redraw(a, RECT_EMPTY);
        }
        _ => {
            let r = ed_ref(a).snip.drawer.rect;
            compose(a, r);
            app_invalidate(a, r, RefreshMode::Ui);
        }
    }
}

/// Fits the snip shown large into the drawer's body (reads its file). A snip that does not read goes back to the
/// list (with a toast when `toast`, the owner's tap). Returns whether it is shown.
fn drawer_view_fit(a: &mut App, toast: bool) -> bool {
    let (file, b) = {
        let d = &ed_ref(a).snip.drawer;
        (d.saved.view.clone(), d.body)
    };
    if file.is_empty() {
        return false;
    }
    let (pic, meta) = drawer_fit(&file, b.w, b.h);
    let d = &mut ed(a).snip.drawer;
    if let TilePic::Ready(c) = pic {
        d.view_pic = Some(c);
        d.view_meta = meta;
        return true;
    }
    d.saved.view.clear();
    d.view_pic = None;
    d.view_meta = None;
    if toast {
        app_toast(a, &snip_err_text(SnipErr::NotRead), 3000);
    }
    false
}

/// Shows snip `k` large, filling the drawer.
fn drawer_view_open(a: &mut App, k: usize) {
    let Some(file) = ed_ref(a).snip.drawer.list.get(k).map(|e| e.file.clone()) else { return };
    ed(a).snip.drawer.saved.view = file;
    // (laid out as the large view first: its body is what the snip is fitted to)
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    drawer_view_fit(a, true);
    drawer_save(a);
    drawer_redraw(a, RECT_EMPTY);
}

/// Back to the list, on the drawer page that holds the snip that was shown large.
fn drawer_view_close(a: &mut App) {
    let k = {
        let d = &ed_ref(a).snip.drawer;
        d.list.iter().position(|e| e.file == d.saved.view)
    };
    {
        let d = &mut ed(a).snip.drawer;
        d.saved.view.clear();
        d.view_pic = None;
        d.view_meta = None;
    }
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    if let Some(p) = k.and_then(|k| ed_ref(a).snip.drawer.page_of(k)) {
        ed(a).snip.drawer.saved.page = p;
    }
    drawer_save(a);
    drawer_redraw(a, RECT_EMPTY);
}

/// Pins the snip shown large as the pinned card; the drawer stays, laid out clear of the card.
fn drawer_view_pin(a: &mut App) {
    let (file, old) = {
        let d = &ed_ref(a).snip.drawer;
        (d.saved.view.clone(), d.rect)
    };
    card_pin(a, &file);
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    drawer_view_fit(a, false);
    drawer_redraw(a, old);
}

/// Opens the page the snip shown large came from.
fn drawer_view_source(a: &mut App) {
    let r = ed_ref(a).snip.drawer.rect;
    compose(a, r);
    app_invalidate(a, r, RefreshMode::Ui);
    match ed_ref(a).snip.drawer.view_meta.clone() {
        Some(m) => {
            snip_go_source(a, &m);
        }
        None => snip_source_gone(a),
    }
}

/// A finger or the pen held `HOLD_MS` on a tile without moving: that snip is picked up to be moved (the header asks
/// where it goes). Returns whether it picked one up.
fn drawer_hold_tick(a: &mut App, now: u32) -> bool {
    let k = {
        let s = ed_ref(a);
        match s.snip.drawer_pressed {
            Some((_, DH_TILE, k))
                if s.snip.drawer_active
                    && !s.snip.drawer_hold_fired
                    && !s.snip.drawer_press.moved
                    && s.snip.drawer.held.is_none()
                    && !s.snip.drawer.viewing()
                    && now.wrapping_sub(s.snip.drawer_press.t0) >= HOLD_MS =>
            {
                k
            }
            _ => return false,
        }
    };
    {
        let s = ed(a);
        s.snip.drawer_hold_fired = true;
        s.snip.drawer.held = Some(k.max(0) as usize);
    }
    drawer_redraw(a, RECT_EMPTY);
    true
}

/// Puts the held snip down: it takes the place of snip `to` (the others shift; `list.len()` is the end), the order
/// is saved, and the drawer shows the page that holds it now.
fn drawer_drop(a: &mut App, to: usize) {
    let Some(from) = ed_ref(a).snip.drawer.held else { return };
    let files: Vec<String> = ed_ref(a).snip.drawer.list.iter().map(|e| e.file.clone()).collect();
    let Some(moved) = files.get(from).cloned() else { return };
    ed(a).snip.drawer.held = None;
    if to != from {
        snip_order_save(&snip_order_moved(&files, from, to));
        drawer_relist(a);
    }
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    let k = ed_ref(a).snip.drawer.list.iter().position(|e| e.file == moved);
    if let Some(p) = k.and_then(|k| ed_ref(a).snip.drawer.page_of(k)) {
        ed(a).snip.drawer.saved.page = p;
    }
    drawer_save(a);
    drawer_redraw(a, RECT_EMPTY);
}

/// Puts the held snip back where it was.
fn drawer_unhold(a: &mut App) {
    ed(a).snip.drawer.held = None;
    drawer_redraw(a, RECT_EMPTY);
}

/// Docks the drawer at the next edge (side, top, bottom), showing the page that holds the first snip it showed.
fn drawer_next_edge(a: &mut App) {
    let old = ed_ref(a).snip.drawer.rect;
    let first = {
        let d = &ed_ref(a).snip.drawer;
        d.pages.get(d.saved.page as usize).and_then(|p| p.first()).map(|t| t.0)
    };
    {
        let d = &mut ed(a).snip.drawer;
        d.saved.edge = d.saved.edge.next();
    }
    let g = drawer_geom(a);
    drawer_layout(&mut ed(a).snip.drawer, &g);
    if let Some(p) = first.and_then(|k| ed_ref(a).snip.drawer.page_of(k)) {
        ed(a).snip.drawer.saved.page = p;
    }
    drawer_save(a);
    drawer_redraw(a, old);
}

/// Back with nothing above the page: puts a held snip back, goes from a snip shown large back to the list, else
/// hides the drawer. False while it is hidden.
pub(in crate::editor) fn drawer_back(a: &mut App) -> bool {
    if a.ed.is_none() || !ed_ref(a).snip.drawer.shown() {
        return false;
    }
    if ed_ref(a).snip.drawer.held.is_some() {
        drawer_unhold(a);
    } else if ed_ref(a).snip.drawer.viewing() {
        drawer_view_close(a);
    } else {
        drawer_hide(a);
    }
    true
}

/// Makes the shown page's tile pictures, one a tick while no contact is down, and refreshes them together; lists
/// the snips again now and then (a snip renamed, deleted or added elsewhere).
pub(in crate::editor) fn drawer_tick(a: &mut App, now: u32) {
    if a.ed.is_none() || !ed_ref(a).open || !ed_ref(a).snip.drawer.saved.open {
        return;
    }
    if !ed_ref(a).snip.drawer.loaded {
        drawer_relayout(a);
    }
    if drawer_hold_tick(a, now) {
        return;
    }
    // (nothing below while a contact is down: no disk under a stroke, no list moved under a press)
    if ed_ref(a).owner != Owner::None {
        return;
    }
    if now.wrapping_sub(ed_ref(a).snip.drawer.checked_at) >= CARD_CHECK_MS {
        ed(a).snip.drawer.checked_at = now;
        if drawer_relist(a) {
            drawer_redraw(a, RECT_EMPTY);
            return;
        }
    }
    // A snip shown large whose picture is not made yet (a restart, a turn): made now; gone, the list again.
    if ed_ref(a).snip.drawer.viewing() && ed_ref(a).snip.drawer.view_pic.is_none() {
        drawer_view_fit(a, false);
        drawer_save(a);
        drawer_redraw(a, RECT_EMPTY);
        return;
    }
    let next = {
        let d = &ed_ref(a).snip.drawer;
        d.pages
            .get(d.saved.page as usize)
            .and_then(|p| p.iter().find(|t| matches!(d.pics.get(t.0), Some(TilePic::Waiting))))
            .and_then(|&(k, r)| d.list.get(k).map(|e| (k, r, e.file.clone())))
    };
    if let Some((k, r, file)) = next {
        let (pic, _) = drawer_fit(&file, r.w, r.h);
        let d = &mut ed(a).snip.drawer;
        d.pics[k] = pic;
        d.fresh = rect_union(d.fresh, rect_inflate(r, ui_px(6.0)));
        compose(a, rect_inflate(r, ui_px(6.0)));
    }
    let (fresh, done) = {
        let d = &ed_ref(a).snip.drawer;
        let waiting = d.pages.get(d.saved.page as usize).is_some_and(|p| p.iter().any(|t| matches!(d.pics.get(t.0), Some(TilePic::Waiting))));
        (d.fresh, !waiting)
    };
    if !rect_is_empty(fresh) && (done || now.wrapping_sub(ed_ref(a).snip.drawer.shown_at) >= DRAWER_SHOW_MS) {
        let d = &mut ed(a).snip.drawer;
        d.fresh = RECT_EMPTY;
        d.shown_at = now;
        app_invalidate(a, fresh, RefreshMode::Ui);
    }
}

/// Whether `ev` falls on the open drawer (ends a draw or erase stroke there, as if the pen lifted).
pub(in crate::editor) fn drawer_cuts(a: &App, ev: &InEvent) -> bool {
    let Some(s) = a.ed.as_deref() else { return false };
    s.snip.drawer.shown() && rect_contains(s.snip.drawer.rect, ev.x.floor() as i32, ev.y.floor() as i32)
}

/// Whether a new two-finger pinch or pan starts with a finger on the open drawer (it is ignored then).
pub(in crate::editor) fn drawer_cuts_pinch(s: &EditorState, ev: &InEvent) -> bool {
    let r = s.snip.drawer.rect;
    !s.pinching
        && s.snip.drawer.shown()
        && (rect_contains(r, ev.x.floor() as i32, ev.y.floor() as i32) || rect_contains(r, ev.x2.floor() as i32, ev.y2.floor() as i32))
}

/// `clip` less the open drawer on its edge, keeping live fast ink off it. The drawer runs to the screen edge (and a
/// card is a full-width band), so what is left stays one rect.
pub(in crate::editor) fn drawer_live_clip(a: &App, clip: Rect) -> Rect {
    let Some(s) = a.ed.as_deref() else { return clip };
    let d = &s.snip.drawer;
    let r = d.rect;
    if !d.shown() || !rect_overlaps(clip, r) {
        return clip;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (clip.x, clip.y, clip.x + clip.w, clip.y + clip.h);
    match d.saved.edge {
        DrawerEdge::Side if d.geom.panel_left => x0 = x0.max(r.x + r.w),
        DrawerEdge::Side => x1 = x1.min(r.x),
        DrawerEdge::Top => y0 = y0.max(r.y + r.h),
        DrawerEdge::Bottom => y1 = y1.min(r.y),
    }
    if x1 <= x0 || y1 <= y0 {
        RECT_EMPTY
    } else {
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }
}

/// Probes `editor.snip.drawer*` (None for other keys): drawer, drawer_edge, drawer_page, drawer_view, drawer_names
/// (the snips' names in the owner's order, `|` between), drawer_held, drawer_ready, drawer_at.NAME.
pub(in crate::editor) fn drawer_probe(a: &App, key: &str) -> Option<String> {
    let d = &ed_ref(a).snip.drawer;
    Some(match key {
        "drawer" => {
            let r = d.rect;
            if d.shown() { format!("{} {} {} {}", r.x, r.y, r.w, r.h) } else { String::new() }
        }
        "drawer_edge" => d.saved.edge.name().to_string(),
        "drawer_page" => format!("{}/{}", d.saved.page + 1, d.pages.len().max(1)),
        "drawer_view" => d.saved.view.clone(),
        "drawer_names" => d.list.iter().map(|e| snip_name_shown(&e.file)).collect::<Vec<_>>().join("|"),
        "drawer_held" => d.held.and_then(|k| d.list.get(k)).map_or(String::new(), |e| e.file.clone()),
        "drawer_ready" => {
            let waiting = d.pages.get(d.saved.page as usize).is_some_and(|p| p.iter().any(|t| matches!(d.pics.get(t.0), Some(TilePic::Waiting))));
            ((d.shown() && !waiting) as i32).to_string()
        }
        _ => {
            // `drawer_at.NAME`: where `snip.drawer.NAME` is on screen ("x y"), for a script's held contact there.
            let (x, y) = drawer_point(ed_ref(a), key.strip_prefix("drawer_at.")?)?;
            format!("{} {}", x as i32, y as i32)
        }
    })
}

/// Named points `snip.drawer.edge|prev|next|close|back|pin|source|cancel|end|tile.N` (N: index in the owner's order).
pub(in crate::editor) fn drawer_point(s: &EditorState, name: &str) -> Option<(f32, f32)> {
    let d = &s.snip.drawer;
    if !d.shown() {
        return None;
    }
    let (id, arg) = if let Some(n) = name.strip_prefix("tile.") {
        (DH_TILE, n.parse::<i32>().ok()?)
    } else {
        let id = match name {
            "edge" => DH_EDGE,
            "prev" => DH_PREV,
            "next" => DH_NEXT,
            "close" => DH_CLOSE,
            "back" => DH_BACK,
            "pin" => DH_PIN,
            "source" => DH_SOURCE,
            "cancel" => DH_CANCEL,
            "end" => DH_END,
            _ => return None,
        };
        (id, 0)
    };
    let h = d.hits.h.iter().find(|h| h.id == id && (id != DH_TILE || h.arg == arg))?;
    Some(((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{card_test_app, source_app, source_meta, ui_refresh_covers, with_temp_root, write_test_snip};
    use super::*;

    fn dr(a: &App) -> &SnipDrawer {
        &ed_ref(a).snip.drawer
    }

    fn clear_dirty(a: &mut App) {
        a.dirty = RECT_EMPTY;
        a.dirty_mode = RefreshMode::Fast;
    }

    fn saved_text(root: &std::path::Path) -> String {
        std::fs::read_to_string(root.join(SNIP_DRAWER_FILE)).unwrap_or_default()
    }

    fn drawer_button(a: &mut App) -> Hit {
        drawer_snips_changed(a);
        let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
        compose(a, full);
        *ed_ref(a).hits.h.iter().find(|h| h.id == P_SNIP_DRAWER).expect("the panel's Snips drawer button")
    }

    fn tap(a: &mut App, (x, y): (f32, f32)) {
        editor_event(a, &InEvent { type_: InType::TouchDown, x, y, t_ms: 200, ..Default::default() });
        editor_event(a, &InEvent { type_: InType::TouchUp, x, y, t_ms: 240, ..Default::default() });
    }

    fn point(a: &App, name: &str) -> (f32, f32) {
        snip_point(ed_ref(a), name).unwrap_or_else(|| panic!("no point {name}"))
    }

    fn probe(a: &mut App, key: &str) -> String {
        let mut out = String::new();
        assert_eq!(snip_probe(a, key, &mut out, 256), 0, "probe {key}");
        out
    }

    fn open_with(a: &mut App, n: usize) {
        for _ in 0..n {
            write_test_snip(800, 600);
        }
        drawer_show(a);
    }

    #[test]
    fn the_panel_button_opens_and_hides_in_one_refresh() {
        with_temp_root("drawer-btn", |root| {
            let mut a = card_test_app();
            write_test_snip(400, 300);
            let h = drawer_button(&mut a);
            clear_dirty(&mut a);
            panel_act(&mut a, h);
            assert!(dr(&a).shown());
            assert!(ui_refresh_covers(&a, dr(&a).rect));
            assert!(saved_text(root).contains("open=1"));
            let old = dr(&a).rect;
            clear_dirty(&mut a);
            panel_act(&mut a, h);
            assert!(!dr(&a).shown());
            assert!(ui_refresh_covers(&a, old));
            assert!(saved_text(root).contains("open=0"));
        });
    }

    #[test]
    fn edge_button_cycles_and_is_remembered() {
        with_temp_root("drawer-edge", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            for want in [DrawerEdge::Top, DrawerEdge::Bottom, DrawerEdge::Side] {
                let old = dr(&a).rect;
                clear_dirty(&mut a);
                let p = point(&a, "drawer.edge");
                tap(&mut a, p);
                assert_eq!(dr(&a).saved.edge, want);
                assert_eq!(drawer_saved_load().edge, want);
                assert_eq!(probe(&mut a, "drawer_edge"), want.name());
                assert!(ui_refresh_covers(&a, rect_union(old, dr(&a).rect)));
            }
        });
    }

    #[test]
    fn next_and_prev_turn_pages_and_clamp() {
        with_temp_root("drawer-pages", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 12);
            let n = dr(&a).pages.len();
            assert!(n >= 2, "{n} pages");
            assert_eq!(probe(&mut a, "drawer_page"), format!("1/{n}"));
            assert!(snip_point(ed_ref(&a), "drawer.prev").is_none(), "no Prev on the first page");
            let p = point(&a, "drawer.next");
            tap(&mut a, p);
            assert_eq!(probe(&mut a, "drawer_page"), format!("2/{n}"));
            let p = point(&a, "drawer.prev");
            tap(&mut a, p);
            assert_eq!(probe(&mut a, "drawer_page"), format!("1/{n}"));
        });
    }

    #[test]
    fn it_redocks_when_the_panel_moves() {
        with_temp_root("drawer-redock", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            assert_eq!(dr(&a).rect.x + dr(&a).rect.w, a.w);
            ed(&mut a).panel = Rect { x: 20, y: 100, w: 100, h: 400 };
            let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
            compose(&mut a, full);
            assert_eq!(dr(&a).rect.x, 0);
        });
    }

    #[test]
    fn back_hides_it_only_with_nothing_above() {
        with_temp_root("drawer-back", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            assert!(drawer_back(&mut a));
            assert!(!dr(&a).shown());
            assert!(!drawer_back(&mut a));
        });
    }

    #[test]
    fn reopen_restores_edge_and_page() {
        with_temp_root("drawer-reopen", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 12);
            let p = point(&a, "drawer.edge");
            tap(&mut a, p);
            let p = point(&a, "drawer.edge");
            tap(&mut a, p);
            let p = point(&a, "drawer.next");
            tap(&mut a, p);
            let (edge, page) = (dr(&a).saved.edge, dr(&a).saved.page);
            assert_eq!(edge, DrawerEdge::Bottom);
            drawer_hide(&mut a);
            drawer_show(&mut a);
            assert_eq!((dr(&a).saved.edge, dr(&a).saved.page), (edge, page));
            // a new editor state (another notebook, a restart) finds it open as it was
            ed(&mut a).snip.drawer = SnipDrawer::default();
            card_relayout(&mut a);
            assert!(dr(&a).shown());
            assert_eq!((dr(&a).saved.edge, dr(&a).saved.page), (edge, page));
        });
    }

    #[test]
    fn a_hidden_drawer_takes_nothing() {
        with_temp_root("drawer-hidden", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            let r = dr(&a).body;
            drawer_hide(&mut a);
            let (x, y) = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
            editor_event(&mut a, &InEvent { type_: InType::PenDown, x, y, pressure: 0.5, t_ms: 100, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::PenMove, x: x + 5.0, y: y + 60.0, pressure: 0.5, t_ms: 120, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::PenUp, x: x + 5.0, y: y + 80.0, pressure: 0.0, t_ms: 140, ..Default::default() });
            assert_eq!(ed_ref(&a).open_page().unwrap().strokes.len(), 1);
        });
    }

    #[test]
    fn the_folded_panel_has_no_button() {
        with_temp_root("drawer-folded", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            ed(&mut a).collapsed = true;
            let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
            compose(&mut a, full);
            assert!(!ed_ref(&a).hits.h.iter().any(|h| h.id == P_SNIP_DRAWER));
            assert!(dr(&a).shown());
        });
    }

    #[test]
    fn the_action_toggles_it() {
        with_temp_root("drawer-action", |_| {
            let mut a = card_test_app();
            write_test_snip(400, 300);
            assert!(editor_shortcut(&mut a, SHORTCUT_SNIPS_DRAWER));
            assert!(dr(&a).shown());
            assert!(editor_shortcut(&mut a, SHORTCUT_SNIPS_DRAWER));
            assert!(!dr(&a).shown());
        });
    }

    fn open_at(a: &mut App, edge: DrawerEdge) {
        ed(a).snip.drawer.loaded = true;
        ed(a).snip.drawer.saved.edge = edge;
        drawer_show(a);
        assert!(dr(a).shown());
    }

    fn pen_stroke(a: &mut App, pts: &[(f32, f32)]) {
        let n = pts.len();
        for (i, &(x, y)) in pts.iter().enumerate() {
            let type_ = if i == 0 { InType::PenDown } else if i + 1 == n { InType::PenUp } else { InType::PenMove };
            let pressure = if i + 1 == n { 0.0 } else { 0.5 };
            editor_event(a, &InEvent { type_, x, y, pressure, t_ms: 100 + 20 * i as u32, ..Default::default() });
        }
    }

    #[test]
    fn a_stroke_into_the_drawer_ends_at_its_edge() {
        for edge in [DrawerEdge::Side, DrawerEdge::Top, DrawerEdge::Bottom] {
            with_temp_root("drawer-cut", |_| {
                let mut a = card_test_app();
                write_test_snip(400, 300);
                open_at(&mut a, edge);
                let r = dr(&a).rect;
                let pts: Vec<(f32, f32)> = match edge {
                    DrawerEdge::Side => vec![(r.x as f32 - 200.0, 900.0), (r.x as f32 - 50.0, 900.0), (r.x as f32 + 60.0, 900.0), (r.x as f32 + 120.0, 900.0)],
                    DrawerEdge::Top => {
                        let b = (r.y + r.h) as f32;
                        vec![(300.0, b + 200.0), (300.0, b + 50.0), (300.0, b - 60.0), (300.0, b - 120.0)]
                    }
                    DrawerEdge::Bottom => {
                        let t = r.y as f32;
                        vec![(300.0, t - 200.0), (300.0, t - 50.0), (300.0, t + 60.0), (300.0, t + 120.0)]
                    }
                };
                pen_stroke(&mut a, &pts);
                let s = ed_ref(&a);
                assert_eq!(s.owner, Owner::None, "{edge:?}");
                let page = s.open_page().expect("open page");
                assert_eq!(page.strokes.len(), 1, "{edge:?}");
                for p in &page.strokes[0].pts {
                    assert!(!rect_contains(r, p.x.floor() as i32, p.y.floor() as i32), "{edge:?}: a point under the drawer {:?}", (p.x, p.y));
                }
            });
        }
    }

    #[test]
    fn a_stroke_starting_on_the_drawer_makes_no_ink() {
        with_temp_root("drawer-noink", |_| {
            let mut a = card_test_app();
            write_test_snip(400, 300);
            open_at(&mut a, DrawerEdge::Bottom);
            let r = dr(&a).body;
            let (x, y) = ((r.x + 40) as f32, (r.y + r.h - 20) as f32);
            pen_stroke(&mut a, &[(x, y), (x + 100.0, y - 300.0), (x + 120.0, y - 600.0)]);
            assert_eq!(ed_ref(&a).open_page().unwrap().strokes.len(), 0);
            assert_eq!(ed_ref(&a).owner, Owner::None);
        });
    }

    #[test]
    fn live_clip_cuts_each_edge() {
        with_temp_root("drawer-clip", |_| {
            let mut a = card_test_app();
            let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
            open_at(&mut a, DrawerEdge::Side);
            let r = dr(&a).rect;
            assert_eq!(drawer_live_clip(&a, full), Rect { x: 0, y: 0, w: r.x, h: a.h });
            ed(&mut a).panel = Rect { x: 20, y: 100, w: 100, h: 400 };
            drawer_relayout(&mut a);
            let r = dr(&a).rect;
            assert_eq!(r.x, 0);
            assert_eq!(drawer_live_clip(&a, full), Rect { x: r.w, y: 0, w: a.w - r.w, h: a.h });
            drawer_hide(&mut a);
            open_at(&mut a, DrawerEdge::Top);
            let r = dr(&a).rect;
            assert_eq!(drawer_live_clip(&a, full), Rect { x: 0, y: r.y + r.h, w: a.w, h: a.h - r.y - r.h });
            drawer_hide(&mut a);
            open_at(&mut a, DrawerEdge::Bottom);
            let r = dr(&a).rect;
            assert_eq!(drawer_live_clip(&a, full), Rect { x: 0, y: 0, w: a.w, h: r.y });
            drawer_hide(&mut a);
            assert_eq!(drawer_live_clip(&a, full), full);
        });
    }

    #[test]
    fn a_pinch_starting_in_the_drawer_is_ignored() {
        with_temp_root("drawer-pinch", |_| {
            let mut a = card_test_app();
            open_at(&mut a, DrawerEdge::Bottom);
            let y = (dr(&a).body.y + 40) as f32;
            let view = (ed_ref(&a).zoom, ed_ref(&a).ox, ed_ref(&a).oy);
            editor_event(&mut a, &InEvent { type_: InType::PinchBegin, x: 200.0, y, x2: 300.0, y2: y, value: 1, t_ms: 300, ..Default::default() });
            assert!(!ed_ref(&a).pinching);
            editor_event(&mut a, &InEvent { type_: InType::PinchMove, x: 100.0, y, x2: 400.0, y2: y, value: 1, t_ms: 310, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::PinchEnd, t_ms: 320, ..Default::default() });
            assert_eq!((ed_ref(&a).zoom, ed_ref(&a).ox, ed_ref(&a).oy), view);
        });
    }

    #[test]
    fn a_capture_never_has_the_drawer() {
        with_temp_root("drawer-capture", |_| {
            let mut a = card_test_app();
            write_test_snip(400, 300);
            let bx = Rect { x: 100, y: 700, w: 700, h: 600 };
            let plain = snip_capture(&mut a, bx).expect("capture");
            open_at(&mut a, DrawerEdge::Bottom);
            assert!(rect_overlaps(dr(&a).rect, bx));
            let with = snip_capture(&mut a, bx).expect("capture");
            assert_eq!((plain.w, plain.h), (with.w, with.h));
            assert!(plain.px == with.px, "the capture has drawer pixels");
        });
    }

    #[test]
    fn source_hides_the_drawer_when_it_covers_the_area() {
        with_temp_root("drawer-source-hide", |root| {
            let (mut a, nb_a, _nb_b) = source_app();
            write_test_snip(300, 180);
            open_at(&mut a, DrawerEdge::Side);
            let r = dr(&a).inner;
            let rect = Rect { x: r.x + 40, y: 1000, w: 100, h: 100 };
            let m = source_meta(&nb_a, nb_a.page_ids[0], rect);
            assert!(snip_go_source(&mut a, &m));
            assert!(!dr(&a).shown());
            let saved = drawer_saved_load();
            assert!(!saved.open);
            assert_eq!(saved.edge, DrawerEdge::Side);
            assert!(std::fs::read_to_string(root.join(SNIP_DRAWER_FILE)).unwrap().contains("open=0"));
        });
    }

    #[test]
    fn source_keeps_it_when_it_does_not() {
        with_temp_root("drawer-source-keep", |_| {
            let (mut a, nb_a, _nb_b) = source_app();
            write_test_snip(300, 180);
            open_at(&mut a, DrawerEdge::Side);
            let m = source_meta(&nb_a, nb_a.page_ids[0], Rect { x: 50, y: 1000, w: 100, h: 100 });
            assert!(snip_go_source(&mut a, &m));
            assert!(dr(&a).shown());
        });
    }

    #[test]
    fn it_sits_inside_a_card_on_the_same_edge() {
        with_temp_root("drawer-card", |_| {
            let mut a = card_test_app();
            let file = write_test_snip(400, 200);
            card_pin(&mut a, &file);
            open_at(&mut a, DrawerEdge::Top);
            let band = ed_ref(&a).snip.card.band;
            assert_eq!(dr(&a).rect.y, band.y + band.h);
            drawer_hide(&mut a);
            open_at(&mut a, DrawerEdge::Side);
            assert_eq!(dr(&a).rect.y, band.y + band.h);
        });
    }

    fn tap_point(a: &mut App, name: &str) {
        let p = point(a, name);
        tap(a, p);
    }

    #[test]
    fn a_tap_opens_the_snip_large() {
        with_temp_root("drawer-view", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 2);
            let file = dr(&a).list[0].file.clone();
            clear_dirty(&mut a);
            tap_point(&mut a, "drawer.tile.0");
            assert_eq!(probe(&mut a, "drawer_view"), file);
            let pic = dr(&a).view_pic.as_ref().expect("the snip, large");
            assert!(pic.w <= dr(&a).body.w && pic.h <= dr(&a).body.h);
            assert!(ui_refresh_covers(&a, dr(&a).rect));
            assert!(snip_point(ed_ref(&a), "drawer.back").is_some());
            assert!(snip_point(ed_ref(&a), "drawer.tile.0").is_none());
        });
    }

    #[test]
    fn back_arrow_returns_to_its_page() {
        with_temp_root("drawer-view-back", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 12);
            tap_point(&mut a, "drawer.next");
            let k = dr(&a).pages[1][0].0;
            let page = probe(&mut a, "drawer_page");
            tap_point(&mut a, &format!("drawer.tile.{k}"));
            assert!(!probe(&mut a, "drawer_view").is_empty());
            tap_point(&mut a, "drawer.back");
            assert_eq!(probe(&mut a, "drawer_view"), "");
            assert_eq!(probe(&mut a, "drawer_page"), page);
        });
    }

    #[test]
    fn pin_from_the_drawer_pins_the_card() {
        with_temp_root("drawer-view-pin", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            let file = dr(&a).list[0].file.clone();
            tap_point(&mut a, "drawer.tile.0");
            tap_point(&mut a, "drawer.pin");
            assert_eq!(probe(&mut a, "pinned"), file);
            assert!(dr(&a).shown());
            let band = ed_ref(&a).snip.card.band;
            assert!(!rect_overlaps(band, dr(&a).rect), "the drawer sits clear of the card");
        });
    }

    #[test]
    fn source_from_the_drawer_opens_the_page() {
        with_temp_root("drawer-view-source", |_| {
            let (mut a, nb_a, _nb_b) = source_app();
            let mut c = Canvas::default();
            assert_eq!(canvas_init(&mut c, 200, 120), 0);
            canvas_fill(&mut c, Rect { x: 0, y: 0, w: 200, h: 120 }, 90);
            snip_write(&c, &source_meta(&nb_a, nb_a.page_ids[0], Rect { x: 50, y: 900, w: 200, h: 120 })).expect("write");
            ed(&mut a).snip.drawer.loaded = true;
            drawer_show(&mut a);
            tap_point(&mut a, "drawer.tile.0");
            tap_point(&mut a, "drawer.source");
            assert_eq!(ed_ref(&a).nb.id.as_str(), nb_a.id.as_str());
            assert!(dr(&a).shown());
        });
    }

    #[test]
    fn back_from_the_view_goes_to_the_list_not_hidden() {
        with_temp_root("drawer-view-esc", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            tap_point(&mut a, "drawer.tile.0");
            assert!(drawer_back(&mut a));
            assert!(dr(&a).shown());
            assert_eq!(probe(&mut a, "drawer_view"), "");
        });
    }

    #[test]
    fn a_viewed_snip_deleted_falls_back_to_the_list() {
        with_temp_root("drawer-view-gone", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 2);
            let file = dr(&a).list[0].file.clone();
            tap_point(&mut a, "drawer.tile.0");
            snip_trash(&file).expect("trash");
            let t = dr(&a).checked_at.wrapping_add(CARD_CHECK_MS + 1);
            drawer_tick(&mut a, t);
            assert_eq!(probe(&mut a, "drawer_view"), "");
            assert_eq!(dr(&a).list.len(), 1);
            assert!(dr(&a).shown());
        });
    }

    #[test]
    fn the_view_survives_hide_and_show() {
        with_temp_root("drawer-view-keep", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 1);
            let file = dr(&a).list[0].file.clone();
            tap_point(&mut a, "drawer.tile.0");
            drawer_hide(&mut a);
            drawer_show(&mut a);
            assert_eq!(probe(&mut a, "drawer_view"), file);
            // a new editor state finds the view again and makes its picture on a tick
            ed(&mut a).snip.drawer = SnipDrawer::default();
            card_relayout(&mut a);
            assert_eq!(probe(&mut a, "drawer_view"), file);
            drawer_tick(&mut a, 5);
            assert!(dr(&a).view_pic.is_some());
        });
    }

    fn hold(a: &mut App, name: &str) {
        let (x, y) = point(a, name);
        editor_event(a, &InEvent { type_: InType::TouchDown, x, y, t_ms: 1000, ..Default::default() });
        drawer_tick(a, 1000 + HOLD_MS + 10);
        editor_event(a, &InEvent { type_: InType::TouchUp, x, y, t_ms: 1000 + HOLD_MS + 20, ..Default::default() });
    }

    fn files_of(a: &App) -> Vec<String> {
        dr(a).list.iter().map(|e| e.file.clone()).collect()
    }

    #[test]
    fn hold_picks_a_snip_up() {
        with_temp_root("drawer-hold", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 3);
            let f1 = dr(&a).list[1].file.clone();
            clear_dirty(&mut a);
            hold(&mut a, "drawer.tile.1");
            assert_eq!(probe(&mut a, "drawer_held"), f1);
            assert!(ui_refresh_covers(&a, dr(&a).rect));
            assert!(snip_point(ed_ref(&a), "drawer.cancel").is_some());
            assert!(snip_point(ed_ref(&a), "drawer.edge").is_none());
        });
    }

    #[test]
    fn the_hold_lift_does_not_open_it() {
        with_temp_root("drawer-hold-lift", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 2);
            hold(&mut a, "drawer.tile.0");
            assert_eq!(probe(&mut a, "drawer_view"), "");
            assert!(!probe(&mut a, "drawer_held").is_empty());
        });
    }

    #[test]
    fn a_tap_drops_it_in_that_place() {
        with_temp_root("drawer-drop", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 4);
            let f = files_of(&a);
            hold(&mut a, "drawer.tile.2");
            tap_point(&mut a, "drawer.tile.0");
            let want = vec![f[2].clone(), f[0].clone(), f[1].clone(), f[3].clone()];
            assert_eq!(files_of(&a), want);
            assert_eq!(snip_order_load(), want);
            assert_eq!(probe(&mut a, "drawer_held"), "");
        });
    }

    #[test]
    fn drop_across_pages() {
        with_temp_root("drawer-drop-pages", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 12);
            let n = dr(&a).pages.len();
            assert!(n >= 3, "{n} pages");
            for _ in 1..n {
                tap_point(&mut a, "drawer.next");
            }
            let k = dr(&a).pages[n - 1][0].0;
            let file = dr(&a).list[k].file.clone();
            hold(&mut a, &format!("drawer.tile.{k}"));
            for _ in 1..n {
                tap_point(&mut a, "drawer.prev");
            }
            assert_eq!(probe(&mut a, "drawer_held"), file);
            tap_point(&mut a, "drawer.tile.0");
            assert_eq!(dr(&a).list[0].file, file);
            assert_eq!(probe(&mut a, "drawer_page"), format!("1/{n}"));
        });
    }

    #[test]
    fn drop_at_the_end() {
        with_temp_root("drawer-drop-end", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 3);
            let f0 = dr(&a).list[0].file.clone();
            hold(&mut a, "drawer.tile.0");
            while snip_point(ed_ref(&a), "drawer.next").is_some() {
                tap_point(&mut a, "drawer.next");
            }
            tap_point(&mut a, "drawer.end");
            assert_eq!(dr(&a).list.last().unwrap().file, f0);
            assert_eq!(snip_order_load().last(), Some(&f0));
        });
    }

    #[test]
    fn cancel_tap_on_itself_and_back_change_nothing() {
        with_temp_root("drawer-drop-cancel", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 3);
            let before = files_of(&a);
            hold(&mut a, "drawer.tile.1");
            tap_point(&mut a, "drawer.tile.1");
            assert_eq!(probe(&mut a, "drawer_held"), "");
            hold(&mut a, "drawer.tile.1");
            tap_point(&mut a, "drawer.cancel");
            assert_eq!(probe(&mut a, "drawer_held"), "");
            hold(&mut a, "drawer.tile.1");
            assert!(drawer_back(&mut a));
            assert_eq!(probe(&mut a, "drawer_held"), "");
            assert!(dr(&a).shown());
            assert_eq!(files_of(&a), before);
            assert!(snip_order_load().is_empty());
        });
    }

    #[test]
    fn the_tray_shows_the_new_order() {
        with_temp_root("drawer-drop-tray", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 3);
            hold(&mut a, "drawer.tile.2");
            tap_point(&mut a, "drawer.tile.0");
            let order = files_of(&a);
            snips_open(&mut a);
            let tray: Vec<String> = ed_ref(&a).snip.sheet.list.iter().map(|e| e.file.clone()).collect();
            assert_eq!(tray, order);
        });
    }

    #[test]
    fn the_button_comes_with_the_first_snip() {
        with_temp_root("drawer-first", |_| {
            let mut a = card_test_app();
            let full = Rect { x: 0, y: 0, w: a.w, h: a.h };
            drawer_snips_changed(&mut a);
            assert_eq!(drawer_button_extra(), 0);
            compose(&mut a, full);
            assert!(!ed_ref(&a).hits.h.iter().any(|h| h.id == P_SNIP_DRAWER), "no snips: the panel as it was");
            let h0 = ed_ref(&a).panel.h;
            write_test_snip(300, 200);
            drawer_snips_changed(&mut a);
            assert_eq!(drawer_button_extra(), 1);
            compose(&mut a, full);
            assert!(ed_ref(&a).hits.h.iter().any(|h| h.id == P_SNIP_DRAWER));
            assert!(ed_ref(&a).panel.h > h0, "the panel grew by the button");
        });
    }

    #[test]
    fn the_drawer_button_fits_a_two_column_panel() {
        with_temp_root("drawer-two-cols", |_| {
            let mut a = card_test_app();
            write_test_snip(300, 200);
            drawer_snips_changed(&mut a);
            a.settings.npins = 0;
            (a.w, a.h) = (1872, 1404);
            fit_panel_to(&a.settings, a.h);
            assert_eq!(g_fit().cols, 2);
            let p = panel_rect_at(&a, a.w - pw() - ui_px(28.0), ui_px(220.0));
            ed(&mut a).panel = p;
            draw_panel(&mut a);
            let s = ed_ref(&a);
            assert!(s.hits.h.iter().any(|h| h.id == P_SNIP_DRAWER));
            let low = s.panel_cells.iter().map(|r| r.y + r.h).max().unwrap();
            assert!(low + gap() <= p.y + p.h, "a button under the panel's end: {low} vs {}", p.y + p.h);
        });
    }

    #[test]
    fn the_first_open_with_snips_has_the_button_inside_the_panel() {
        with_temp_root("drawer-first-open", |_| {
            SNIPS_ANY.with(|c| c.set(None));
            write_test_snip(300, 200);
            let (a, _, _) = source_app();
            let s = ed_ref(&a);
            let h = s.hits.h.iter().find(|h| h.id == P_SNIP_DRAWER).expect("the drawer button");
            assert!(rect_contains(s.panel, h.r.x, h.r.y + h.r.h - 1), "button {:?} past the panel {:?}", h.r, s.panel);
        });
    }

    fn make_previews(a: &mut App) {
        for i in 0..40 {
            if probe(a, "drawer_ready") == "1" {
                return;
            }
            drawer_tick(a, 10_000 + i * 400);
        }
        panic!("previews not made");
    }

    #[test]
    fn tile_pictures_fit_again_after_an_edge_change() {
        with_temp_root("drawer-refit", |_| {
            let mut a = card_test_app();
            write_test_snip(1200, 800);
            open_at(&mut a, DrawerEdge::Side);
            make_previews(&mut a);
            tap_point(&mut a, "drawer.edge");
            assert_eq!(dr(&a).saved.edge, DrawerEdge::Top);
            make_previews(&mut a);
            let d = dr(&a);
            for &(k, r) in &d.pages[d.saved.page as usize] {
                if let Some(TilePic::Ready(c)) = d.pics.get(k) {
                    assert!(c.w <= r.w && c.h <= r.h, "picture {}x{} in a {}x{} tile", c.w, c.h, r.w, r.h);
                }
            }
        });
    }

    #[test]
    fn snip_modes_bar_over_the_drawer_keeps_its_taps() {
        with_temp_root("drawer-snipbar", |_| {
            let mut a = card_test_app();
            write_test_snip(400, 300);
            open_at(&mut a, DrawerEdge::Side);
            let dx = dr(&a).rect.x as f32;
            snip_mode_enter(&mut a);
            editor_event(&mut a, &InEvent { type_: InType::PenDown, x: 60.0, y: 600.0, t_ms: 100, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::PenMove, x: dx - 20.0, y: 700.0, t_ms: 120, ..Default::default() });
            editor_event(&mut a, &InEvent { type_: InType::PenUp, x: dx - 20.0, y: 800.0, t_ms: 140, ..Default::default() });
            assert_eq!(probe(&mut a, "mode"), "boxed");
            let (cx, cy) = point(&a, "cancel");
            assert!(rect_contains(dr(&a).rect, cx as i32, cy as i32), "the test wants Cancel over the drawer: {cx},{cy}");
            tap(&mut a, (cx, cy));
            assert_eq!(probe(&mut a, "mode"), "off");
            assert!(dr(&a).shown());
        });
    }

    #[test]
    fn a_relist_waits_for_the_lift() {
        with_temp_root("drawer-relist-press", |_| {
            let mut a = card_test_app();
            open_with(&mut a, 2);
            let first = dr(&a).list[0].file.clone();
            let (x, y) = point(&a, "drawer.tile.0");
            let t = dr(&a).checked_at.wrapping_add(CARD_CHECK_MS + 1);
            // (down just before the tick, so it is a tap, not a hold)
            editor_event(&mut a, &InEvent { type_: InType::TouchDown, x, y, t_ms: t - 20, ..Default::default() });
            write_test_snip(500, 300); // (a new snip comes first in the list)
            drawer_tick(&mut a, t);
            assert_eq!(dr(&a).list.len(), 2, "no listing while a contact is down");
            editor_event(&mut a, &InEvent { type_: InType::TouchUp, x, y, t_ms: t + 20, ..Default::default() });
            assert_eq!(probe(&mut a, "drawer_view"), first);
        });
    }
}

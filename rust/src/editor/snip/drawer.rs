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

/// The panel's extra button for the drawer, in buttons (`panel_height`'s `pins`): always 1.
pub(in crate::editor) fn drawer_button_extra() -> i32 {
    1
}

/// Draws the Snips drawer button under the panel's other buttons (selected while the drawer is open).
pub(in crate::editor) fn drawer_panel_button(c: &mut Canvas, s: &mut EditorState, x: i32, y: &mut i32, w: i32) {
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
    if !d.saved.view.is_empty() && !list.iter().any(|e| e.file == d.saved.view) {
        d.saved.view.clear();
        d.view_pic = None;
        d.view_meta = None;
    }
    d.list = list;
    true
}

/// Reads `snip-drawer.txt` once a run (and the snips, if open), then lays the drawer out for the screen as it is.
/// Touches the disk only on that first call; called where the pinned card is laid out again.
pub(in crate::editor) fn drawer_relayout(a: &mut App) {
    if a.ed.is_none() {
        return;
    }
    if !ed_ref(a).snip.drawer.loaded {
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
    rect_contains(s.snip.drawer.rect, ev.x.floor() as i32, ev.y.floor() as i32) && !controls_above(a, ev)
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
    {
        let s = ed(a);
        s.snip.drawer_active = false;
        s.snip.drawer_pressed = None;
        s.snip.drawer.pressed_id = 0;
        s.owner = Owner::None;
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
fn drawer_act(a: &mut App, id: i32, _arg: i32) {
    match id {
        DH_CLOSE => drawer_hide(a),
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

/// Back with nothing above the page: hides the drawer. False while it is hidden.
pub(in crate::editor) fn drawer_back(a: &mut App) -> bool {
    if a.ed.is_none() || !ed_ref(a).snip.drawer.shown() {
        return false;
    }
    drawer_hide(a);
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
    if now.wrapping_sub(ed_ref(a).snip.drawer.checked_at) >= CARD_CHECK_MS {
        ed(a).snip.drawer.checked_at = now;
        if drawer_relist(a) {
            drawer_redraw(a, RECT_EMPTY);
            return;
        }
    }
    if ed_ref(a).owner != Owner::None {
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

/// Probes `editor.snip.drawer*` (None for other keys).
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
        "drawer_held" => d.held.and_then(|k| d.list.get(k)).map_or(String::new(), |e| e.file.clone()),
        "drawer_ready" => {
            let waiting = d.pages.get(d.saved.page as usize).is_some_and(|p| p.iter().any(|t| matches!(d.pics.get(t.0), Some(TilePic::Waiting))));
            ((d.shown() && !waiting) as i32).to_string()
        }
        _ => return None,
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
    use super::super::tests::{card_test_app, ui_refresh_covers, with_temp_root, write_test_snip};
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
}

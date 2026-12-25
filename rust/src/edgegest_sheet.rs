//! edgegest_sheet: the Corner & edge gestures settings screen (fork: Edge gestures). Sixteen rows, one for each
//! slot of edgegest.rs (a tap and a hold in each corner, a swipe along each edge each way), a small page with a
//! spot for each, Reset and Done; a row or a spot opens the picker (the registry's groups, then a group's actions
//! that a touch can do on a page, and Nothing), and the pick is saved at once.
//!
//! Like linkui.rs's sheets it is the app's, not a screen's, so it opens over the Library, Settings and a notebook's
//! page alike (the Gestures sheet is reachable from the Library, so the screen must be too): its contacts and keys
//! come before the screen's, and app_flush overlays it for the present and puts the screen's own pixels back
//! afterwards. Each hook in app.rs is one line marked `fork: Edge gestures`. It draws in the Ui (GL16) refresh of its
//! own card only, never a Full, with no animation; a list longer than the card (a group's actions) is paged by
//! arrows, never scrolled.
//!
//! A pick is saved by copy: the map is cloned, the slot set in the copy, the copy written (edgemap_save: atomic),
//! and only a copy that was written becomes the live map, so a full storage leaves the old map in force and says so.
//! Reset empties the map and removes the file (asking first when anything is set); it is also the way out of a file
//! that could not be read, which keeps the map unwritable until then (edgegest.rs).

use crate::prelude::*;

const H_ROW: i32 = 1;
const H_SPOT: i32 = 2;
const H_RESET: i32 = 3;
const H_DONE: i32 = 4;
const H_RESET_YES: i32 = 5;
const H_RESET_NO: i32 = 6;
const H_GROUP: i32 = 7;
const H_PICK: i32 = 8;
const H_BACK: i32 = 9;
const H_PAGE: i32 = 10;

/// Which view of the screen is up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Level {
    /// the sixteen slots, their page and Reset / Done
    #[default]
    List,
    /// the registry's groups, for the slot being set
    Groups,
    /// one group's actions
    Rows,
    /// Reset's question
    Reset,
}

/// The screen's state (App.edge_sheet).
#[derive(Default)]
pub struct EdgeSheet {
    pub open: bool,
    level: Level,
    /// the slot being set (index in EDGE_SLOTS) and the group opened for it
    slot: usize,
    group: usize,
    /// the picker's page
    page: i32,
    rect: Rect,
    hits: HitList,
    /// the pixels the card covers for the present under way
    under: Canvas,
    /// the row a contact on the card came down on, and whether it came before the card was seen (app_asked_seen)
    down: Option<(i32, i32)>,
    swallow: bool,
}

// --- Words --------------------------------------------------------------------------------------------------------

/// A slot's name, as its row and the picker's title say it.
fn slot_label(i: usize) -> &'static str {
    match i {
        // TRANSLATORS: Corner & edge gestures: the slot for a quick tap in the top left corner of a page. A row's label,
        // about 520 px at 44 px; the picker's title, about 900 px at 64 px.
        0 => tr("Top-left tap"),
        // TRANSLATORS: Corner & edge gestures: a quick tap in the top right corner of a page. Same room as "Top-left tap".
        1 => tr("Top-right tap"),
        // TRANSLATORS: Corner & edge gestures: a quick tap in the bottom left corner of a page. Same room.
        2 => tr("Bottom-left tap"),
        // TRANSLATORS: Corner & edge gestures: a quick tap in the bottom right corner of a page. Same room.
        3 => tr("Bottom-right tap"),
        // TRANSLATORS: Corner & edge gestures: a finger held still in the top left corner of a page. Same room as
        // "Top-left tap".
        4 => tr("Top-left hold"),
        // TRANSLATORS: Corner & edge gestures: a finger held still in the top right corner of a page. Same room.
        5 => tr("Top-right hold"),
        // TRANSLATORS: Corner & edge gestures: a finger held still in the bottom left corner of a page. Same room.
        6 => tr("Bottom-left hold"),
        // TRANSLATORS: Corner & edge gestures: a finger held still in the bottom right corner of a page. Same room.
        7 => tr("Bottom-right hold"),
        // TRANSLATORS: Corner & edge gestures: a finger swept along the top edge of the screen (the status bar), from
        // the left side to the right. Same room as "Top-left tap"; longer names take a smaller size, then two lines.
        8 => tr("Top edge, left to right"),
        // TRANSLATORS: Corner & edge gestures: a finger swept along the top edge of the screen, from the right side to
        // the left. Same room.
        9 => tr("Top edge, right to left"),
        // TRANSLATORS: Corner & edge gestures: a finger swept along the bottom edge of the screen, from the left side to
        // the right. Same room.
        10 => tr("Bottom edge, left to right"),
        // TRANSLATORS: Corner & edge gestures: a finger swept along the bottom edge of the screen, from the right side to
        // the left. Same room.
        11 => tr("Bottom edge, right to left"),
        // TRANSLATORS: Corner & edge gestures: a finger swept up along the left edge of the screen. Same room.
        12 => tr("Left edge, up"),
        // TRANSLATORS: Corner & edge gestures: a finger swept down along the left edge of the screen. Same room.
        13 => tr("Left edge, down"),
        // TRANSLATORS: Corner & edge gestures: a finger swept up along the right edge of the screen. Same room.
        14 => tr("Right edge, up"),
        // TRANSLATORS: Corner & edge gestures: a finger swept down along the right edge of the screen. Same room.
        _ => tr("Right edge, down"),
    }
}

/// What a slot does now, as its row says it.
fn action_text(a: &App, i: usize) -> &'static str {
    match a.edge.map.act[i] {
        // TRANSLATORS: Corner & edge gestures: what a slot does when no action is set for it; also the picker's row
        // that clears a slot. About 400 px at 44 px in bold.
        0 => tr("Nothing"),
        id => action_label(id),
    }
}

fn title_text() -> &'static str {
    // TRANSLATORS: the title of the Corner & edge gestures screen (Settings > Gestures > Corner & edge gestures): where
    // a tap or a hold in a corner of a page, and a swipe along an edge of the screen, are given an action. About 900 px
    // at 64 px.
    tr("Corner & edge gestures")
}

fn failed_text() -> &'static str {
    // TRANSLATORS: a toast on the Corner & edge gestures screen when a change could not be written to the file; the old
    // setting stays. Up to two lines of about 1700 px at 44 px in bold.
    tr("Could not save corner and edge gestures.")
}

// --- Layout -------------------------------------------------------------------------------------------------------

/// The card, by the view: the whole height for the lists, a short one for Reset's question.
fn card_rect(a: &App) -> Rect {
    let s = &a.edge_sheet;
    let base = ui_px(120.0) + ui_px(72.0);
    let h = match s.level {
        Level::Reset => base + 2 * (ui_px(140.0) + ui_px(20.0)),
        _ => crate::library::sheet_room(a.h),
    };
    crate::library::sheet_rect(a.w, a.h, h)
}

/// A touch target: at least 8 mm (and ui_px's 100), the least a fingertip is asked to hit.
fn target_px(a: &App) -> i32 {
    ui_px(100.0).max(mm_to_px(8.0, a.dpi).ceil() as i32)
}

/// The list view's places: the page with its sixteen spots, the sixteen rows, the hint, Reset and Done.
struct ListLayout {
    diagram: Rect,
    spots: [Rect; 16],
    rows: [Rect; 16],
    hint: Rect,
    reset: Rect,
    done: Rect,
}

fn list_layout(a: &App) -> ListLayout {
    let card = card_rect(a);
    let inner = ui_sheet_inner(card, true);
    let (s, g) = (target_px(a), ui_px(8.0));
    let col_gap = ui_px(30.0);
    // (the left column: the page, a hint, Reset and Done; the rows take the rest)
    let dw = (6 * s + 6 * g + ui_px(30.0)).max(ui_px(700.0)).min(inner.w * 2 / 5);
    let dh = ui_px(560.0).min(inner.h / 3);
    let diagram = Rect::new(inner.x, inner.y, dw, dh);
    let (x0, y0) = (diagram.x + g, diagram.y + g);
    let (x1, y1) = (diagram.x + dw - g - s, diagram.y + dh - g - s);
    let (cx, cy) = (diagram.x + (dw - (2 * s + g)) / 2, diagram.y + (dh - (2 * s + g)) / 2);
    let sq = |x: i32, y: i32| Rect::new(x, y, s, s);
    let mut spots = [RECT_EMPTY; 16];
    // corners: the tap in the corner, the hold beside it toward the middle
    spots[0] = sq(x0, y0);
    spots[4] = sq(x0 + s + g, y0);
    spots[1] = sq(x1, y0);
    spots[5] = sq(x1 - s - g, y0);
    spots[2] = sq(x0, y1);
    spots[6] = sq(x0 + s + g, y1);
    spots[3] = sq(x1, y1);
    spots[7] = sq(x1 - s - g, y1);
    // the top edge: right to left (index 9), left to right (8), then the bottom's, then the sides, up over down
    spots[9] = sq(cx, y0);
    spots[8] = sq(cx + s + g, y0);
    spots[11] = sq(cx, y1);
    spots[10] = sq(cx + s + g, y1);
    spots[12] = sq(x0, cy);
    spots[13] = sq(x0, cy + s + g);
    spots[14] = sq(x1, cy);
    spots[15] = sq(x1, cy + s + g);
    let bh = ui_px(130.0);
    let done = Rect::new(inner.x, inner.y + inner.h - bh, dw, bh);
    let reset = Rect::new(inner.x, done.y - ui_px(20.0) - bh, dw, bh);
    let hint = Rect::new(inner.x, diagram.y + dh + ui_px(24.0), dw, (reset.y - diagram.y - dh - ui_px(48.0)).clamp(0, ui_px(170.0)));
    // the rows: one column when each keeps a comfortable touch target, else two (taps and holds, then the swipes)
    let rx = inner.x + dw + col_gap;
    let rw = inner.w - dw - col_gap;
    let gap = ui_px(10.0);
    let min_h = target_px(a);
    let one = (inner.h - 15 * gap) / 16;
    let mut rows = [RECT_EMPTY; 16];
    if one >= min_h {
        let rh = one.min(ui_px(130.0));
        for (i, r) in rows.iter_mut().enumerate() {
            *r = Rect::new(rx, inner.y + i as i32 * (rh + gap), rw, rh);
        }
    } else {
        let cw = (rw - col_gap) / 2;
        let rh = ((inner.h - 7 * gap) / 8).clamp(min_h, ui_px(150.0));
        for (i, r) in rows.iter_mut().enumerate() {
            let (col, row) = (i / 8, (i % 8) as i32);
            *r = Rect::new(rx + col as i32 * (cw + col_gap), inner.y + row * (rh + gap), cw, rh);
        }
    }
    ListLayout { diagram, spots, rows, hint, reset, done }
}

// --- Drawing ------------------------------------------------------------------------------------------------------

/// A spot of the page: the slot's mark (a dot for a tap, a ringed dot for a hold, an arrow for a swipe), filled when
/// the slot has an action.
fn draw_spot(c: &mut Canvas, r: Rect, i: usize, set: bool) {
    let (bg, fg) = if set { (0u8, 255u8) } else { (255u8, 0u8) };
    ui_frame(c, r, ui_px(14.0), bg, true, 0);
    ui_frame(c, r, ui_px(14.0), 0, false, ui_px(3.0));
    let (cx, cy) = ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    let rad = r.w as f32 * 0.17;
    match i {
        0..=3 => canvas_disc_aa(c, cx, cy, rad, fg, 1.0),
        4..=7 => {
            canvas_disc_aa(c, cx, cy, rad * 1.7, fg, 1.0);
            canvas_disc_aa(c, cx, cy, rad * 1.7 - ui_px(5.0) as f32, bg, 1.0);
            canvas_disc_aa(c, cx, cy, rad * 0.8, fg, 1.0);
        }
        _ => {
            let kind = match i {
                8 | 10 => IconKind::Next,
                9 | 11 => IconKind::Prev,
                12 | 14 => IconKind::Up,
                _ => IconKind::Down,
            };
            ui_icon(c, kind, rect_inflate(r, -ui_px(18.0)), fg);
        }
    }
}

fn draw_list(a: &mut App, hits: &mut HitList) {
    let lay = list_layout(a);
    let writable = a.edge.map.writable;
    let any = edgemap_any(&a.edge.map);
    let acts: Vec<(&'static str, bool)> = (0..16).map(|i| (action_text(a, i), a.edge.map.act[i] != 0)).collect();
    let c = &mut a.screen;
    ui_frame(c, lay.diagram, ui_px(22.0), 0, false, ui_px(4.0));
    for i in 0..16 {
        draw_spot(c, lay.spots[i], i, acts[i].1);
        hits_add(hits, lay.spots[i], H_SPOT, i as i32);
    }
    for i in 0..16 {
        let r = lay.rows[i];
        ui_card(c, r, ButtonStyle::Plain);
        let pad = ui_row_pad();
        let lw = (r.w - 2 * pad) * 13 / 20; // (wide enough for the longest slot name, "Bottom edge, left to right", at the normal size)
        let aw = r.w - 2 * pad - lw - ui_px(16.0);
        ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), Rect::new(r.x + pad, r.y, lw, r.h), slot_label(i), 2, false, 0);
        let (text, set) = acts[i];
        let (face, gray) = if set { (FontFace::Bold, 0) } else { (FontFace::Regular, 110) };
        ui_text(c, face, ui_text_size(), ui_small_size(), Rect::new(r.x + pad + lw + ui_px(16.0), r.y, aw, r.h), text, 2, false, gray);
        hits_add(hits, r, H_ROW, i as i32);
    }
    let hint = if writable {
        // TRANSLATORS: under the page picture on the Corner & edge gestures screen: how to give a slot an action. Up to
        // three lines of about 700 px at 34 px.
        tr("Tap a spot or a row to choose what it does.")
    } else {
        // TRANSLATORS: on the Corner & edge gestures screen when its file could not be read, so nothing can be saved
        // until Reset: what to do. Up to three lines of about 700 px at 34 px.
        tr("The settings file could not be read. Reset starts it again.")
    };
    font_draw_wrapped(c, FontFace::Regular, ui_small_size(), lay.hint, hint, 4, 0, false, 0);
    // (Reset has nothing to do for a map that is empty and readable)
    let st = if any || !writable { ButtonStyle::Plain } else { ButtonStyle::Disabled };
    ui_button(c, lay.reset, IconKind::Trash, tr("Reset"), st);
    if st != ButtonStyle::Disabled {
        hits_add(hits, lay.reset, H_RESET, 0);
    }
    ui_button(c, lay.done, IconKind::Check, tr("Done"), ButtonStyle::Primary);
    hits_add(hits, lay.done, H_DONE, 0);
}

/// The groups' actions a touch on a page can do, from the registry's rows: each member of a pair is a choice of its
/// own, and what the Gestures sheet offers a touch is all that is listed.
fn group_choices(group: usize) -> Vec<i32> {
    let mut out: Vec<i32> = Vec::new();
    for row in 0..group_row_count(group) {
        let Some(r) = learn_row_at(group, row) else { continue };
        for id in r.act {
            if id != 0 && !out.contains(&id) && action_sources(id) & SRC_TOUCH != 0 && action_places(id) & PL_PAGE != 0 && action_offered(id) {
                out.push(id);
            }
        }
    }
    out
}

/// The groups with something to pick in them.
fn open_groups() -> Vec<usize> {
    (0..N_GROUPS).filter(|&g| !group_choices(g).is_empty()).collect()
}

/// A picker row: its card, its icon and label; the slot's current choice filled.
fn draw_pick_row(c: &mut Canvas, hits: &mut HitList, r: Rect, icon: IconKind, label: &str, selected: bool, id: i32, arg: i32) {
    let mut row = Row::new(icon, label);
    if selected {
        row.style = ButtonStyle::Selected;
    }
    ui_row(c, r, &row);
    hits_add(hits, r, id, arg);
}

fn draw_picker(a: &mut App, hits: &mut HitList) {
    let card = card_rect(a);
    let inner = ui_sheet_inner(card, true);
    let bh = ui_px(130.0);
    let area = Rect::new(inner.x, inner.y, inner.w, inner.h - bh - ui_px(20.0));
    let back = Rect::new(inner.x, inner.y + inner.h - bh, inner.w, bh);
    let (level, slot, group) = (a.edge_sheet.level, a.edge_sheet.slot, a.edge_sheet.group);
    let current = a.edge.map.act[slot];
    // (a list of rows: Nothing first, then the groups or the group's actions)
    enum Item {
        Nothing,
        Group(usize),
        Pick(i32),
    }
    let mut items = vec![Item::Nothing];
    if level == Level::Groups {
        items.extend(open_groups().into_iter().map(Item::Group));
    } else {
        items.extend(group_choices(group).into_iter().map(Item::Pick));
    }
    let list = ui_row_page(area, items.len(), a.edge_sheet.page, ui_px(140.0), target_px(a));
    a.edge_sheet.page = list.page;
    let c = &mut a.screen;
    for (r, item) in list.rows.iter().zip(items[list.first..].iter()) {
        match item {
            // TRANSLATORS: (the picker's row that clears the slot; see "Nothing" above) About 400 px at 44 px.
            Item::Nothing => draw_pick_row(c, hits, *r, IconKind::Ban, tr("Nothing"), current == 0, H_PICK, 0),
            Item::Group(g) => {
                let grp = &ACTION_GROUPS[*g];
                draw_pick_row(c, hits, *r, grp.icon, tr(grp.label), false, H_GROUP, *g as i32);
            }
            Item::Pick(id) => {
                let icon = action_info(*id).map_or(IconKind::None, |i| i.icon);
                draw_pick_row(c, hits, *r, icon, action_label(*id), current == *id, H_PICK, *id);
            }
        }
    }
    ui_row_pager(c, &list);
    if list.page > 0 {
        hits_add(hits, list.prev, H_PAGE, -1);
    }
    if list.page + 1 < list.pages {
        hits_add(hits, list.next, H_PAGE, 1);
    }
    ui_button(c, back, IconKind::Back, tr("Back"), ButtonStyle::Plain);
    hits_add(hits, back, H_BACK, 0);
}

fn draw_reset(a: &mut App, hits: &mut HitList) {
    let card = card_rect(a);
    let c = &mut a.screen;
    // TRANSLATORS: the question on the Corner & edge gestures screen before Reset empties every slot (and removes its
    // file). The card's title, about 1400 px at 64 px.
    let inner = ui_sheet(c, card, tr("Reset all corner and edge gestures?"));
    let (rh, gap) = (ui_px(140.0), ui_px(20.0));
    let yes = Rect::new(inner.x, inner.y, inner.w, rh);
    let no = Rect::new(inner.x, yes.y + rh + gap, inner.w, rh);
    ui_button(c, yes, IconKind::Trash, tr("Reset"), ButtonStyle::Primary);
    ui_button(c, no, IconKind::Close, tr("Cancel"), ButtonStyle::Plain);
    hits_add(hits, yes, H_RESET_YES, 0);
    hits_add(hits, no, H_RESET_NO, 0);
}

fn draw(a: &mut App) {
    if !a.edge_sheet.open {
        return;
    }
    let card = card_rect(a);
    let mut hits = HitList::default();
    let level = a.edge_sheet.level;
    match level {
        Level::List => {
            ui_sheet(&mut a.screen, card, title_text());
            draw_list(a, &mut hits);
        }
        Level::Groups | Level::Rows => {
            let slot = a.edge_sheet.slot;
            ui_sheet(&mut a.screen, card, slot_label(slot));
            draw_picker(a, &mut hits);
        }
        Level::Reset => draw_reset(a, &mut hits),
    }
    let s = &mut a.edge_sheet;
    s.rect = card;
    s.hits = hits;
}

// --- Showing and hiding -------------------------------------------------------------------------------------------

/// The screen opens (the `edge-gestures` action, from the Library or a page), at its list.
pub fn es_open(a: &mut App) {
    if a.edge_sheet.open {
        return;
    }
    canvas_free(&mut a.edge_sheet.under);
    let s = &mut a.edge_sheet;
    s.open = true;
    s.level = Level::List;
    s.page = 0;
    s.down = None;
    s.swallow = false;
    let r = card_rect(a);
    a.edge_sheet.rect = r;
    app_ask(a);
    app_invalidate(a, r, RefreshMode::Ui);
}

/// The screen closes: its place is refreshed from the screen under it, which was never drawn over.
pub fn es_close(a: &mut App) {
    if !a.edge_sheet.open {
        return;
    }
    let r = a.edge_sheet.rect;
    es_silent(a);
    app_invalidate(a, r, RefreshMode::Ui);
}

/// Goes without a refresh (sleep, or a redraw of the whole screen coming anyway).
fn es_silent(a: &mut App) {
    let s = &mut a.edge_sheet;
    canvas_free(&mut s.under);
    s.open = false;
    s.level = Level::List;
    s.rect = RECT_EMPTY;
    s.down = None;
    s.swallow = false;
    hits_clear(&mut s.hits);
}

/// Shows another view of the card: both places are refreshed, and the new view has not been seen yet (app_ask), so
/// a contact that came down before its frame reached the panel answers nothing.
fn go(a: &mut App, level: Level) {
    let old = a.edge_sheet.rect;
    let s = &mut a.edge_sheet;
    s.level = level;
    s.page = 0;
    s.down = None;
    s.swallow = false;
    let r = card_rect(a);
    a.edge_sheet.rect = r;
    app_ask(a);
    app_invalidate(a, rect_union(old, r), RefreshMode::Ui);
}

/// One step back: the picker's group list, the list, the end.
fn back(a: &mut App) {
    match a.edge_sheet.level {
        Level::List => es_close(a),
        Level::Groups | Level::Reset => go(a, Level::List),
        Level::Rows => go(a, Level::Groups),
    }
}

/// The Kindle goes to sleep: the screen goes with no refresh (the wake redraws everything).
pub fn es_sleep(a: &mut App) {
    crate::edgegest::edge_forget(a); // (a contact followed before sleep is not carried over to the wake)
    es_silent(a);
}

pub fn es_free(a: &mut App) {
    canvas_free(&mut a.edge_sheet.under);
}

/// Whether the screen is up.
pub fn es_is_open(a: &App) -> bool {
    a.edge_sheet.open
}

// --- Doing --------------------------------------------------------------------------------------------------------

/// Sets the slot being picked to `action` (0 for nothing) and writes it: the live map is the copy that was written,
/// so a refused write changes nothing.
fn pick(a: &mut App, action: i32) {
    let mut m = a.edge.map.clone();
    edgemap_set(&mut m, EDGE_SLOTS[a.edge_sheet.slot], action);
    if edgemap_save(&m, &edge_file_path()) < 0 {
        app_toast(a, failed_text(), 3000);
    } else {
        a.edge.map = m;
    }
    go(a, Level::List);
}

/// Reset: asks first when a slot is set; a map that could not be read has nothing to lose, and is started again.
fn reset(a: &mut App) {
    if edgemap_any(&a.edge.map) {
        go(a, Level::Reset);
    } else if !a.edge.map.writable {
        reset_now(a);
    }
}

fn reset_now(a: &mut App) {
    let mut m = a.edge.map.clone();
    if edgemap_reset(&mut m, &edge_file_path()) < 0 {
        app_toast(a, failed_text(), 3000);
    } else {
        a.edge.map = m;
    }
    go(a, Level::List);
}

fn act(a: &mut App, id: i32, arg: i32) {
    match id {
        H_ROW | H_SPOT => {
            a.edge_sheet.slot = (arg as usize).min(15);
            go(a, Level::Groups);
        }
        H_GROUP => {
            a.edge_sheet.group = (arg as usize).min(N_GROUPS - 1);
            go(a, Level::Rows);
        }
        H_PICK => pick(a, arg),
        H_RESET => reset(a),
        H_RESET_YES => reset_now(a),
        H_RESET_NO | H_BACK => back(a),
        H_DONE => es_close(a),
        H_PAGE => {
            a.edge_sheet.page += arg;
            let r = a.edge_sheet.rect;
            app_invalidate(a, r, RefreshMode::Ui);
        }
        _ => {}
    }
}

// --- Contacts and keys --------------------------------------------------------------------------------------------

/// Every event, before the screen's: while the screen is up its contacts are its own. Only a tap that came down after
/// the card was seen and lifts on the row it came down on does anything; any other contact, on the card or off it,
/// does nothing, and no stroke starts under it. True when the event was the screen's (the screen under must not see it).
pub fn es_event(a: &mut App, ev: &InEvent) -> bool {
    if a.asleep || !a.edge_sheet.open {
        return false;
    }
    let ph = app_pointer_phase(ev);
    if ph < 0 {
        return matches!(ev.type_, InType::PinchBegin | InType::PinchMove | InType::PinchEnd | InType::Gesture);
    }
    if touch_cancelled(ev) {
        a.edge_sheet.down = None;
        return true;
    }
    let at = hits_find(&a.edge_sheet.hits, ev.x, ev.y).map(|h| (h.id, h.arg));
    if ph == 0 {
        a.edge_sheet.swallow = !app_asked_seen(a, ev);
        a.edge_sheet.down = at;
        return true;
    }
    if ph != 2 {
        return true;
    }
    let (swallow, down) = (a.edge_sheet.swallow, a.edge_sheet.down.take());
    a.edge_sheet.swallow = false;
    if swallow || at.is_none() || at != down {
        return true;
    }
    if let Some((id, arg)) = at {
        act(a, id, arg);
    }
    true
}

/// A key or a controller's button while the screen is up, before any shortcut: none reaches the page under it. Esc and
/// the device's Back step back (the picker's groups, the list, close); every other key does nothing. A key's release
/// is not taken. True when the screen took the key.
pub fn es_key(a: &mut App, ev: &InEvent) -> bool {
    const ESC: i32 = 1;
    const BACK: i32 = 158;
    if a.asleep || !a.edge_sheet.open || ev.type_ != InType::Key {
        return false;
    }
    if !ev.gamepad && (ev.value == ESC || ev.value == BACK) && app_asked_seen(a, ev) {
        back(a);
    }
    true
}

// --- The present --------------------------------------------------------------------------------------------------

/// The overlay for the present: copies what the card covers, draws it, and leaves the screen's own pixels for
/// es_uncover after the present. A card whose place moved (a turn, the bar shown or hidden) is drawn at its new place
/// and has not been seen there yet.
pub fn es_cover(a: &mut App, dirty: &mut Rect) -> bool {
    if !a.edge_sheet.open {
        return false;
    }
    let old = a.edge_sheet.rect;
    let now = card_rect(a);
    if now != old {
        *dirty = rect_union(*dirty, old);
        a.edge_sheet.rect = now;
        app_ask(a);
    }
    if !rect_overlaps(*dirty, now) {
        return false;
    }
    *dirty = rect_union(*dirty, now);
    canvas_free(&mut a.edge_sheet.under);
    if canvas_init(&mut a.edge_sheet.under, now.w, now.h) != 0 {
        return false;
    }
    canvas_blit(&mut a.edge_sheet.under, &a.screen, now, 0, 0);
    draw(a);
    true
}

pub fn es_uncover(a: &mut App) {
    if !a.edge_sheet.under.px.is_empty() {
        let (w, h) = (a.edge_sheet.under.w, a.edge_sheet.under.h);
        let r = a.edge_sheet.rect;
        canvas_blit(&mut a.screen, &a.edge_sheet.under, Rect::new(0, 0, w, h), r.x, r.y);
        canvas_free(&mut a.edge_sheet.under);
    }
}

/// What the card covers on the panel (the screen guard leaves it out of its comparison).
pub fn es_rect(a: &App) -> Rect {
    if a.edge_sheet.open { a.edge_sheet.rect } else { RECT_EMPTY }
}

// --- The runner ---------------------------------------------------------------------------------------------------

/// The runner's tap targets (`tap library edgesheet.NAME`, on any screen): row.N and spot.N (N the slot, 0 to 15),
/// reset, done, reset.yes, reset.no, group.N (N the registry's group), pick.NAME (an action's name, or nothing), back,
/// page.next, page.prev.
pub fn es_point(a: &App, name: &str) -> Option<(f32, f32)> {
    if !a.edge_sheet.open {
        return None;
    }
    let (id, arg) = match name {
        "reset" => (H_RESET, 0),
        "done" => (H_DONE, 0),
        "reset.yes" => (H_RESET_YES, 0),
        "reset.no" => (H_RESET_NO, 0),
        "back" => (H_BACK, 0),
        "page.next" => (H_PAGE, 1),
        "page.prev" => (H_PAGE, -1),
        "pick.nothing" => (H_PICK, 0),
        n => {
            if let Some(v) = n.strip_prefix("row.") {
                (H_ROW, v.parse::<i32>().ok()?)
            } else if let Some(v) = n.strip_prefix("spot.") {
                (H_SPOT, v.parse::<i32>().ok()?)
            } else if let Some(v) = n.strip_prefix("group.") {
                (H_GROUP, v.parse::<i32>().ok()?)
            } else {
                let id = action_by_name(n.strip_prefix("pick.")?);
                if id == 0 {
                    return None;
                }
                (H_PICK, id)
            }
        }
    };
    a.edge_sheet.hits.h.iter().find(|h| h.id == id && h.arg == arg).map(|h| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32))
}

/// The runner's keys (`edgesheet.*`): open (0 or 1), level (list, groups, rows, reset), row.N (the slot's name and what
/// it does now, as its row says it), rect (the card's place while it is up).
pub fn es_probe(a: &App, key: &str, out: &mut String, cap: usize) -> i32 {
    let s = &a.edge_sheet;
    let text: String = match key {
        "open" => (s.open as i32).to_string(),
        "level" => match (s.open, s.level) {
            (false, _) => "",
            (_, Level::List) => "list",
            (_, Level::Groups) => "groups",
            (_, Level::Rows) => "rows",
            (_, Level::Reset) => "reset",
        }
        .to_string(),
        "rect" if s.open => format!("{} {} {} {}", s.rect.x, s.rect.y, s.rect.w, s.rect.h),
        "rect" => String::new(),
        k => match k.strip_prefix("row.").and_then(|v| v.parse::<usize>().ok()) {
            Some(i) if i < 16 && s.open => format!("{}: {}", slot_label(i), action_text(a, i)),
            Some(_) => String::new(),
            None => return -1,
        },
    };
    csnprintf!(out, cap, "%s", text.as_str());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_has_its_own_label() {
        let labels: Vec<&str> = (0..16).map(slot_label).collect();
        for (i, l) in labels.iter().enumerate() {
            assert!(!l.is_empty());
            assert_eq!(labels.iter().filter(|x| *x == l).count(), 1, "slot {i}: {l}");
        }
        assert_eq!(slot_label(3), "Bottom-right tap");
        assert_eq!(slot_label(8), "Top edge, left to right");
    }

    /// Only what a touch can do on a page is offered, every pair's members one by one, none twice.
    #[test]
    fn the_picker_offers_touch_actions_for_a_page() {
        let mut seen: Vec<i32> = Vec::new();
        for g in 0..N_GROUPS {
            for id in group_choices(g) {
                assert!(action_sources(id) & SRC_TOUCH != 0 && action_places(id) & PL_PAGE != 0, "{}", action_label(id));
                seen.push(id);
            }
        }
        assert!(seen.contains(&SHORTCUT_NEXT_PAGE) && seen.contains(&SHORTCUT_PREV_PAGE));
        assert!(seen.contains(&SHORTCUT_SNIP) && seen.contains(&SHORTCUT_GO_FORWARD));
        let mut sorted = seen.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), seen.len(), "an action is in two groups");
        // (no Library-only action on a page)
        assert!(!seen.contains(&SHORTCUT_NEW_NOTEBOOK));
    }
}

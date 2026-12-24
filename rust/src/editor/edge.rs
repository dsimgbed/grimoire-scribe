//! The editor's side of the corner and edge gestures (fork: Edge gestures): the one question that needs
//! the editor's private state, whether the page is free for a contact on it to be followed (the same
//! "nothing over the page" list as `fs_can_arm`, without its shapes-or-one-finger-binding check). The
//! recognizer and the glue are edgegest.rs's.

use super::*;

/// The open page has nothing over it (no sheet, menu, keyboard, card, lasso naming, Links bar or Pages
/// view), and its contact was not spoiled by the pen or a palm (`link_spoiled`, set at the finger-down,
/// and the pen not near now, as upstream's own hold check has it).
pub(crate) fn edge_page_free(a: &App) -> bool {
    a.ed.as_deref().is_some_and(|s| !s.link_spoiled && !s.pen_near) && edge_nothing_over(a)
}

/// The page's link owner still holds a finger's contact that the page follows (not one that began inside a
/// selection, `link_quiet`, whose down never started the tracker). Upstream drops the owner on paths that
/// never reach `owner_pointer` (sleep, leaving the screen, an aborted view), so the tracker is only trusted
/// while this is true.
pub(crate) fn edge_page_owns(a: &App) -> bool {
    a.ed.as_deref().is_some_and(|s| s.owner == Owner::Link && !s.link_quiet)
}

/// The same for a contact on the status strip, which the page's finger-down never sees (`link_spoiled`
/// is set there): the pen near, gone under half a second, or a palm-broad contact spoils it likewise.
pub(crate) fn edge_top_free(a: &App, ev: &InEvent) -> bool {
    let Some(s) = a.ed.as_deref() else { return false };
    let pen_recent = s.pen_left != 0 && ev.t_ms.wrapping_sub(s.pen_left) < FHOLD_PEN_MS;
    !(s.pen_near || pen_recent || ev.value & TOUCH_F_BROAD != 0) && edge_nothing_over(a)
}

/// Keep in step with `fs_can_arm` (finger shapes): the flag list below is copied from its "nothing over the page"
/// part, so a new sheet, menu or keyboard added there must be added here too.
fn edge_nothing_over(a: &App) -> bool {
    let Some(s) = a.ed.as_deref() else { return false };
    if !s.open || a.scr != ScreenId::Editor {
        return false;
    }
    if s.pv.open || s.tools_open || s.widgets_open || s.mb.open || s.dm.open || s.paper_open || s.ts.open || s.stk.open || s.snip.sheet.open || s.find.open || s.zsheet.open || s.asheet.open || s.lt.open || s.card.open || s.qs.open
        || s.lm.state != LmState::Off || s.pv.kb.open || s.find.kb.open || s.zsheet.kb.open || s.lm.kb.open || s.card.kb.open || s.add_kb.open
    {
        return false;
    }
    !s.lb.open
}

/// The Pages view is open (an action that opened it took the whole screen: no toast over it).
pub(crate) fn edge_pages_open(a: &App) -> bool {
    a.ed.as_deref().is_some_and(|s| s.pv.open)
}

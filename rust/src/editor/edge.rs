//! The editor's side of the corner and edge gestures (fork: Edge gestures): the one question that needs
//! the editor's private state, whether the page is free for a contact on it to be followed (the same
//! "nothing over the page" list as `fs_can_arm`, without its shapes-or-one-finger-binding check). The
//! recognizer and the glue are edgegest.rs's.

use super::*;

/// The open page has nothing over it (no sheet, menu, keyboard, card, lasso naming, Links bar or Pages
/// view), and its contact was not spoiled by the pen or a palm (`link_spoiled`, set at the finger-down).
pub(crate) fn edge_page_free(a: &App) -> bool {
    let Some(s) = a.ed.as_deref() else { return false };
    if !s.open || a.scr != ScreenId::Editor || s.link_spoiled {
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

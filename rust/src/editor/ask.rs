//! Ask (fork): the editor's end of "Ask Gemini" (ai_sheet.rs, ai_job.rs). Everything the thin `// fork: Ask`
//! hooks in editor.rs call is here: the `?` panel button, the sheet's input and result, queueing a job,
//! putting a finished answer's pages into the open notebook (and reloading the editor's page list and page
//! names from disk, since ai_job writes them), the numbered badges on the answered marks, and the taps on them.
//! Never touches `Page.strokes`: a badge is painted onto the screen over the page, as a Zotero card is.

use super::*;
use crate::ai_answers::{answers_load, badge_rects, NotebookAnswers};
use crate::ai_job::{ai_added_message, ai_apply_pending, ai_available, ai_env, ai_queue, ai_retry_queued, AskRequest};
use crate::ai_sheet::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Whether the panel has the Ask button: 0 not asked yet, 1 no, 2 yes. Found when first needed and again at each
/// notebook open (the key may have been added since).
static ASK_ON: AtomicU8 = AtomicU8::new(0);

fn ask_available() -> bool {
    ai_available(&ai_env())
}

fn ask_on() -> bool {
    match ASK_ON.load(Ordering::Relaxed) {
        0 => {
            let on = ask_available();
            ASK_ON.store(if on { 2 } else { 1 }, Ordering::Relaxed);
            on
        }
        v => v == 2,
    }
}

/// The panel's extra button, in buttons: 1 while Ask is on offer, else 0 (panel_height's `pins`).
pub(super) fn ask_button_extra() -> i32 {
    ask_on() as i32
}

/// The `?` button, under the others (a text "?": the icon font has no question mark).
pub(super) fn ask_panel_button(c: &mut Canvas, s: &mut EditorState, x: i32, y: &mut i32, w: i32) {
    if !ask_on() {
        return;
    }
    let r = Rect { x, y: *y, w, h: btn_h() };
    ui_button(c, r, IconKind::None, "?", ButtonStyle::Plain);
    hits_add(&mut s.hits, r, P_ASK, 0);
    s.panel_cells.push(r);
    *y += btn_h() + gap();
}

// The answer state the badges and taps read, kept so a paint reads no file.
thread_local! {
    static ANSWERS: RefCell<Option<(String, NotebookAnswers)>> = const { RefCell::new(None) };
}

fn answers_reload(nb_id: &str) {
    let st = answers_load(&ai_env().ai_dir, nb_id);
    ANSWERS.with(|c| *c.borrow_mut() = Some((nb_id.to_string(), st)));
}

fn with_answers<R>(nb_id: &str, f: impl FnOnce(&NotebookAnswers) -> R) -> Option<R> {
    ANSWERS.with(|c| c.borrow().as_ref().filter(|(id, _)| id == nb_id).map(|(_, st)| f(st)))
}

// ---- opening, results ----

/// The panel's `?`: saves the page (its new ink counts as new marks), then opens the sheet over it.
pub(super) fn open_ask(a: &mut App) {
    if !ask_available() || !save_page(a) {
        return;
    }
    let (nb, at) = {
        let s = ed_ref(a);
        (s.nb.clone(), s.index)
    };
    with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_open(z, a, &nb, at));
    if !ed_ref(a).asheet.open {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): ai/queries.ini holds no query, so there is nothing to ask.
        app_toast(a, tr("Ask: no queries in ai/queries.ini"), 4000);
        return;
    }
    compose_all(a, RefreshMode::Ui);
}

/// What the sheet asked: a redraw, closing, or the job.
pub(super) fn ask_result(a: &mut App, r: AskResult, d: Rect) {
    if !rect_is_empty(d) {
        app_invalidate(a, d, RefreshMode::Ui);
    }
    match r {
        AskResult::None | AskResult::Changed => compose_all(a, RefreshMode::Ui),
        AskResult::Close => {
            with_modal(a, |s| &mut s.asheet, |z, _| ask_sheet_close(z));
            compose_all(a, RefreshMode::Ui);
        }
        AskResult::Ask(req) => {
            with_modal(a, |s| &mut s.asheet, |z, _| ask_sheet_close(z));
            compose_all(a, RefreshMode::Ui);
            ask_submit(a, &req);
        }
        // (Task 6 starts box mode for DrawBox; for now it closes the sheet like Close)
        AskResult::DrawBox => {
            with_modal(a, |s| &mut s.asheet, |z, _| ask_sheet_close(z));
            compose_all(a, RefreshMode::Ui);
        }
        AskResult::CloseWith(msg) => {
            with_modal(a, |s| &mut s.asheet, |z, _| ask_sheet_close(z));
            compose_all(a, RefreshMode::Ui);
            app_toast(a, &msg, 3000);
        }
        AskResult::Toast(msg) => {
            compose_all(a, RefreshMode::Ui);
            app_toast(a, &msg, 4000);
        }
    }
}

/// Set when a finished answer could not go in because the editor was busy or a view was up: `ask_idle` puts it
/// in at the next quiet moment.
static ASK_DEFERRED: AtomicBool = AtomicBool::new(false);

/// Whether answer pages may be put into the open notebook now: no stroke or gesture is under way, and no sheet
/// or view is up. The pages go in before later pages, and what the Pages view ticked, the Links bar's peek
/// and the Ask sheet's own page are all kept by page index, which an insert would move from under them.
pub(super) fn ask_can_apply(a: &App) -> bool {
    a.ed.as_deref().is_some_and(|s| !editor_busy(a) && !sheet_open(s))
}

/// A finished answer of the open notebook: put in now when `ask_can_apply`, else left (it is kept in its result
/// file) for `ask_idle`. Some(result) when it tried, None when it waits.
pub(super) fn ask_apply_when_idle(a: &mut App) -> Option<Result<u32, String>> {
    if !ask_can_apply(a) {
        ASK_DEFERRED.store(true, Ordering::Relaxed);
        return None;
    }
    Some(ask_apply_open(a))
}

/// editor_tick: an answer that waited for a quiet moment goes in once there is one.
pub(super) fn ask_idle(a: &mut App) {
    if !ASK_DEFERRED.load(Ordering::Relaxed) || !ask_can_apply(a) {
        return;
    }
    ASK_DEFERRED.store(false, Ordering::Relaxed);
    match ask_apply_open(a) {
        Ok(n) if n > 0 => app_toast(a, &ai_added_message(n), 4000),
        Ok(_) => {}
        Err(e) => {
            qlog!("ask: could not add the answers: %s", e.as_str());
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Gemini's answers came but could not be put into the notebook (the storage may be full); they are kept and tried again when the notebook is opened.
            app_toast(a, tr("Ask: couldn't add the answers, will retry"), 6000);
        }
    }
}

/// Queues the job and says so until the result's toast replaces it. An earlier answer still waiting to be put
/// in is put in first (ai_queue refuses while one waits).
fn ask_submit(a: &mut App, req: &AskRequest) {
    let env = ai_env();
    if let Some(Ok(n)) = ask_apply_when_idle(a) {
        if n > 0 {
            app_toast(a, &ai_added_message(n), 3000);
        }
    }
    if !ai_queue(&env, req) {
        if bg_pending(BgKind::AiQuery, &req.nb_id) {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Ask was tapped while Gemini is still working on an earlier question of this notebook.
            app_toast(a, tr("Gemini is still working on your last question"), 4000);
        } else {
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Ask was tapped while an earlier answer is still being put into the notebook.
            app_toast(a, tr("An earlier answer is still being added"), 4000);
        }
        return;
    }
    // TRANSLATORS: a toast (about 1700 px at 44 px in bold) while Gemini works on a question; the pen keeps working.
    app_toast(a, tr("Asking Gemini\u{2026}"), 120000);
}

/// Puts the finished answer of the open notebook into it, if there is one: the answer pages go in, and the
/// editor's page list and page names are read from disk again (ai_apply_pending writes them behind the editor's
/// back), the open page kept by its id. Ok(pages added); Ok(0) with nothing to put in, or no notebook open.
pub(super) fn ask_apply_open(a: &mut App) -> Result<u32, String> {
    if !ed_ref(a).open {
        return Ok(0);
    }
    let env = ai_env();
    // (the open page and its links are written first: the apply saves the notebook's info and page names)
    if !save_page(a) {
        return Err("cannot save the open page".to_string());
    }
    links_flush(a);
    let s = ed(a);
    let open = s.open_pid();
    s.nb.last_page = s.index;
    let added = ai_apply_pending(&mut s.nb, &env)?;
    let s = ed(a);
    if added > 0 {
        s.index = s.nb.page_ids.iter().position(|&p| p == open).map_or(s.index.min(s.nb.npages() - 1), |i| i as i32);
        s.nb.last_page = s.index;
        s.pv.current = s.index;
        nav_load(s.nb.id.as_str(), &mut s.nav);
        migration_reset(s); // (as after any nav_load that drops what memory held: the links are the file's again)
        s.changed = true;
    }
    let id = s.nb.id.as_str().to_string();
    answers_reload(&id);
    if added > 0 && a.scr == ScreenId::Editor && !a.asleep {
        compose_all(a, RefreshMode::Ui);
    }
    Ok(added)
}

/// A notebook has just opened: the panel button follows the key, answers waiting from earlier are put in, and
/// requests that were waiting for the Wi-Fi are queued again.
pub(super) fn ask_on_open(a: &mut App) {
    let before = ask_on();
    let now = ask_available();
    ASK_ON.store(if now { 2 } else { 1 }, Ordering::Relaxed);
    if now != before {
        fit_panel_to(&a.settings, a.h);
    }
    if !now || !ed_ref(a).open {
        return;
    }
    let env = ai_env();
    answers_reload(ed_ref(a).nb.id.as_str());
    ai_retry_queued(&env);
    match ask_apply_open(a) {
        Ok(n) if n > 0 => app_toast(a, &ai_added_message(n), 4000),
        Ok(_) => {}
        Err(e) => qlog!("ask: could not add the waiting answers: %s", e.as_str()),
    }
}

// ---- the sheet's input ----

/// A contact that began while the sheet is up: on the card it is the sheet's; outside it closes it (a finger at
/// the lift, a pen at its down).
pub(super) fn ask_down(a: &mut App, ev: &InEvent, pen: bool) {
    let s = ed(a);
    if rect_contains(s.asheet.rect, ev.x as i32, ev.y as i32) {
        s.owner = Owner::Ask;
        let mut d = RECT_EMPTY;
        let r = with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_pointer(z, a, ev, &mut d));
        ask_result(a, r, d);
    } else {
        s.owner = Owner::Outside;
        if pen {
            ask_result(a, AskResult::Close, RECT_EMPTY);
        } else {
            press_begin(&mut s.link_press, ev.x, ev.y, ev.t_ms);
        }
    }
}

/// The rest of a contact that began on the card.
pub(super) fn ask_move(a: &mut App, ph: i32, ev: &InEvent) {
    let mut d = RECT_EMPTY;
    let r = with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_pointer(z, a, ev, &mut d));
    if ph == 2 {
        ed(a).owner = Owner::None;
    }
    ask_result(a, r, d);
}

/// A finger's lift outside the card that was swallowed: closes the sheet. True when it did.
pub(super) fn ask_dismiss(a: &mut App) -> bool {
    if !ed_ref(a).asheet.open {
        return false;
    }
    ask_result(a, AskResult::Close, RECT_EMPTY);
    true
}

/// `editor.ask.KEY` (ai_sheet's probes).
pub(super) fn ask_probe(a: &App, key: &str, out: &mut String, cap: usize) -> i32 {
    match a.ed.as_deref().and_then(|s| ask_sheet_probe(&s.asheet, key)) {
        Some(v) => {
            csnprintf!(out, cap, "%s", &v);
            0
        }
        None => -1,
    }
}

// ---- badges ----

const BADGE_HIT_MM: f32 = 9.0;
/// A tap in the top of an answer page this high goes back to the page it answers.
const BACK_MM: f32 = 20.0;

/// The answer page badge `n` leads to, when the notebook still has it.
fn badge_page(st: &NotebookAnswers, nb: &NotebookInfo, n: u32) -> Option<u32> {
    st.items.iter().find(|it| it.n == n).map(|it| it.answer_page_id).filter(|id| nb.page_ids.contains(id))
}

/// The answered marks' numbered badges on the open page, over the strokes (never into them).
pub(super) fn ai_badges_paint(a: &mut App, r: Rect) {
    if !ask_on() {
        return;
    }
    let s = ed_ref(a);
    let pid = s.open_pid();
    if !s.open || pid == 0 {
        return;
    }
    let (pw, ph, dpi) = (s.pgw, s.pgh, a.dpi);
    // (a badge whose answer page is gone from the notebook is not shown: a tap on it would lead nowhere)
    let rects = with_answers(s.nb.id.as_str(), |st| badge_rects(st, pid, pw, ph, dpi).into_iter().filter(|(n, _)| badge_page(st, &s.nb, *n).is_some()).collect::<Vec<_>>()).unwrap_or_default();
    if rects.is_empty() {
        return;
    }
    let page_clip = page_to_screen(a, Rect { x: 0, y: 0, w: pw, h: ph });
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, rect_intersect(r, rect_intersect(clip, page_clip)));
    for (n, pr) in rects {
        let sr = page_to_screen(a, pr);
        if !rect_overlaps(a.screen.clip, sr) {
            continue;
        }
        let (cx, cy) = ((sr.x + sr.w / 2) as f32, (sr.y + sr.h / 2) as f32);
        let rad = sr.w.min(sr.h) as f32 / 2.0;
        let ring = (rad / 8.0).max(2.0);
        canvas_disc_aa(&mut a.screen, cx, cy, rad, 0, 1.0);
        canvas_disc_aa(&mut a.screen, cx, cy, rad - ring, 255, 1.0);
        let label = n.to_string();
        let inner = Rect { x: (cx - rad) as i32, y: (cy - rad) as i32, w: (rad * 2.0) as i32, h: (rad * 2.0) as i32 };
        font_draw_centered(&mut a.screen, FontFace::Bold, rad * 1.1, inner, &label, 0);
    }
    a.screen.clip = clip;
}

/// A finger's tap at (x, y) on the page: a badge goes to the answer it numbers; the top of an answer page goes
/// back to the page it answers. True when it did either.
pub(super) fn ask_follow(a: &mut App, x: f32, y: f32) -> bool {
    if !ask_on() {
        return false;
    }
    let s = ed_ref(a);
    let pid = s.open_pid();
    // (a tap while a selection is up belongs to the selection, as it does for a Zotero badge)
    if !s.open || pid == 0 || s.sel.state != crate::editor::select::SelState::Off {
        return false;
    }
    let (pw, ph, dpi) = (s.pgw, s.pgh, a.dpi);
    let id = s.nb.id.as_str().to_string();
    let hit = mm_to_px(BADGE_HIT_MM, dpi).round() as i32;
    let badge_to = with_answers(&id, |st| {
        badge_rects(st, pid, pw, ph, dpi).into_iter().rev().find_map(|(n, pr)| {
            let sr = page_to_screen(a, pr);
            let grow = ((hit - sr.w.min(sr.h)) / 2).max(0);
            let sr = rect_inflate(sr, grow);
            let on = rect_contains(sr, x as i32, y as i32);
            on.then(|| badge_page(st, &s.nb, n)).flatten()
        })
    })
    .flatten();
    let back_to = || {
        let s = ed_ref(a);
        let (mut px, mut py) = (0.0, 0.0);
        to_page(s, x, y, &mut px, &mut py);
        if px < 0.0 || px >= pw as f32 || py < 0.0 || py >= mm_to_px(BACK_MM, dpi) {
            return None;
        }
        with_answers(&id, |st| st.answer_pages.get(&pid).copied()).flatten()
    };
    let Some(to) = badge_to.or_else(back_to).filter(|&p| p != 0) else { return false };
    let Some(i) = ed_ref(a).nb.page_ids.iter().position(|&p| p == to) else { return false };
    go_to_page_pushing(a, i as i32)
}

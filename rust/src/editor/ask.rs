//! Ask (fork): the editor's end of "Ask Gemini" (ai_sheet.rs, ai_job.rs). Everything the thin `// fork: Ask`
//! hooks in editor.rs call is here: the `?` panel button, the sheet's input and result, queueing a job,
//! putting a finished answer's pages into the open notebook (and reloading the editor's page list and page
//! names from disk, since ai_job writes them), the numbered badges on the answered marks, and the taps on them.
//! Never touches `Page.strokes`: a badge is painted onto the screen over the page, as a Zotero card is.

use super::*;
use crate::ai_answers::{answers_boundary, answers_load, badge_rects, generated_pages, NotebookAnswers};
use crate::ai_job::{ai_added_message, ai_apply_pending, ai_available, ai_env, ai_queue, ai_retire_digest_pages, ai_retry_queued, AskRequest};
use crate::digest_job::{digest_accept_split, digest_added_message, digest_apply_pending, digest_discard_split, digest_leave, digest_open_check, digest_queue, digest_take_landed, DigestKind, DigestRequest};
use crate::ai_prompts::{prompt_box_paint, prompts_add, prompts_load, prompts_on_page, prompts_save};
use crate::ai_sheet::*;
use std::cell::{Cell, RefCell};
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

// The open notebook's Coach feedback pages, read with the answers: generated pages, like the answers (the answer
// section's boundary, `ask_next_adds`). fork: Ask
thread_local! {
    static FEEDBACK: RefCell<std::collections::HashSet<u32>> = RefCell::new(std::collections::HashSet::new());
}

fn answers_reload(nb_id: &str) {
    let st = answers_load(&ai_env().ai_dir, nb_id);
    let dir = crate::coach_feedback::feedback_store_dir();
    let fb = crate::coach_feedback::marks_all(&dir, nb_id).into_iter().flat_map(|a| a.answer_pages.into_keys()).collect();
    FEEDBACK.with(|c| *c.borrow_mut() = fb);
    ANSWERS.with(|c| *c.borrow_mut() = Some((nb_id.to_string(), st)));
}

/// The answer section's first page in the open notebook (`answers_boundary`), from the cached state, and whether
/// the open page is a generated one.
fn section_now(s: &EditorState) -> Option<(Option<u32>, bool, Option<u32>)> {
    let open = s.open_pid();
    FEEDBACK.with(|fb| {
        with_answers(s.nb.id.as_str(), |st| {
            let g = generated_pages(st, &fb.borrow());
            (answers_boundary(st, &s.nb.page_ids, &g), g.contains(&open), st.section_start)
        })
    })
}

// ---- the answers at the end ----

/// Whether the next-page turn on the open page adds a page there (fork: Ask): the open page is the last page of
/// notes, the answer section starting right after it. Then it acts as a last page: the panel's arrow is a +, and a
/// swipe adds a page before the answers.
pub(super) fn ask_next_adds(s: &EditorState) -> bool {
    if s.index < 0 {
        return false;
    }
    let Some(&next) = s.nb.page_ids.get(s.index as usize + 1) else { return false };
    matches!(section_now(s), Some((Some(b), false, _)) if b == next)
}

/// Stores the answer section's boundary as it stands now, when the state does not hold it yet, so pages added
/// before it (or among the answers later) do not move it. A small file write, as the prompt boxes make on the UI
/// thread. fork: Ask
pub(super) fn ask_store_boundary(a: &mut App) {
    let s = ed_ref(a);
    let Some((Some(b), _, stored)) = section_now(s) else { return };
    if stored == Some(b) {
        return;
    }
    let id = s.nb.id.as_str().to_string();
    if crate::ai_answers::answers_set_section(&ai_env().ai_dir, &id, &s.nb.page_ids, b) == 0 {
        answers_reload(&id);
    }
}

fn with_answers<R>(nb_id: &str, f: impl FnOnce(&NotebookAnswers) -> R) -> Option<R> {
    ANSWERS.with(|c| c.borrow().as_ref().filter(|(id, _)| id == nb_id).map(|(_, st)| f(st)))
}

// ---- opening, results ----

/// The panel's `?`: saves the page (its new ink counts as new marks), then opens the sheet over it.
pub(super) fn open_ask(a: &mut App) {
    open_sheet(a, 0);
}

/// Saves the page and opens the sheet over it: on prompt box `box_id`'s menu when that is not 0 (the notebook
/// having such a box), else on the main view.
fn open_sheet(a: &mut App, box_id: u32) {
    if !ask_available() || !save_page(a) {
        return;
    }
    let (nb, at) = {
        let s = ed_ref(a);
        (s.nb.clone(), s.index)
    };
    if box_id == 0 {
        with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_open(z, a, &nb, at));
    } else {
        with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_open_box(z, a, &nb, at, box_id));
    }
    if !ed_ref(a).asheet.open {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): ai/queries.ini holds no query, so there is nothing to ask.
        app_toast(a, tr("Ask: no queries in ai/queries.ini"), 4000);
        return;
    }
    compose_all(a, RefreshMode::Ui);
}

/// Closes the sheet (which ends box mode and the save card's keyboard) and reads the answer state again, so the
/// prompt boxes it changed are painted as they now are.
fn ask_close(a: &mut App) {
    with_modal(a, |s| &mut s.asheet, |z, _| ask_sheet_close(z));
    if ed_ref(a).open {
        answers_reload(ed_ref(a).nb.id.as_str());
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
        AskResult::Close => ask_close(a),
        AskResult::Ask(req) => {
            ask_close(a);
            ask_submit(a, &req);
        }
        AskResult::DrawBox => {
            ask_close(a);
            DRAG.with(|d| d.set(None));
            let s = ed(a);
            s.asheet.box_mode = true;
            BOX_PAGE.with(|p| p.set(s.open_pid()));
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the reader chose to draw a prompt box; the next pen drag on the page is its two corners.
            app_toast(a, tr("Drag a box with the pen"), 4000);
        }
        AskResult::CloseWith(msg) => {
            ask_close(a);
            app_toast(a, &msg, 3000);
        }
        AskResult::Toast(msg) => {
            compose_all(a, RefreshMode::Ui);
            app_toast(a, &msg, 4000);
        }
        AskResult::Digest(req) => {
            ask_close(a);
            digest_submit(a, &req);
        }
    }
}

/// The toast for pages that went into the open notebook: the digest's own words when the pages were a recap, an
/// outline or proposed chapters, else the number of answer pages. // fork: Digest
fn added_message(n: u32) -> String {
    match digest_take_landed() {
        Some(tag) => digest_added_message(&tag),
        None => ai_added_message(n),
    }
}

/// When the open page is one of the digest's pages tagged `tag`, the editor turns to the nearest other page (the
/// next one, else the one before), the way a page turn does, so that the page about to be replaced is not the one
/// it holds in memory (an open page is kept as the reader's). False when there is no other page. // fork: Digest
fn step_off_tagged(a: &mut App, tag: &str) -> bool {
    let s = ed_ref(a);
    let nb_id = s.nb.id.as_str().to_string();
    let tagged: Vec<u32> = with_answers(&nb_id, |st| st.digest_pages.iter().filter(|(_, t)| t.as_str() == tag).map(|(p, _)| *p).collect()).unwrap_or_default();
    let (ids, at) = (s.nb.page_ids.clone(), s.index);
    if !ids.get(at.max(0) as usize).is_some_and(|p| tagged.contains(p)) {
        return true;
    }
    let other = |i: &i32| ids.get(*i as usize).is_some_and(|p| !tagged.contains(p));
    match (at + 1..ids.len() as i32).find(other).or_else(|| (0..at).rev().find(other)) {
        Some(i) => {
            go_to_page(a, i);
            true
        }
        None => false,
    }
}

/// The Proposed chapters pages go once Use these chapters or Discard settled the proposal (the ones the reader
/// wrote on, linked or renamed stay, as theirs); the editor first turns off one that is open. // fork: Digest
fn retire_proposal(a: &mut App) {
    if !step_off_tagged(a, "split") {
        return;
    }
    if let Err(e) = apply_open(a, |nb, env| match ai_retire_digest_pages(nb, env, "split") {
        Ok(_) => (0, None),
        Err(e) => (0, Some(e)),
    }) {
        qlog!("digest: the proposed chapters page could not go: %s", e.as_str());
    }
}

/// A Book row was tapped (the sheet is closed): Use these chapters and Discard are done now (small files), the
/// other kinds are queued as a background job, after an earlier page that still waits to go in. // fork: Digest
fn digest_submit(a: &mut App, req: &DigestRequest) {
    let env = ai_env();
    match req.kind {
        DigestKind::AcceptSplit => {
            let nb_id = req.nb_id.clone();
            match apply_open(a, |nb, env| match digest_accept_split(nb, env) {
                Ok(n) => (n, None),
                Err(e) => (0, Some(e)),
            }) {
                Ok(n) => {
                    retire_proposal(a);
                    // (the plan is made again from the names, in the background, so the sheet's counts follow)
                    digest_queue(&env, &DigestRequest { nb_id, kind: DigestKind::Upto, upto_pdf_page: 0, auto: false });
                    if n > 0 {
                        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the proposed chapters were written as named sections (Index entries) of the book; %d is how many.
                        app_toast(a, &cformat!(ng_("%d chapter named", "%d chapters named", n as i64), n as i32), 4000);
                    } else {
                        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the reader took the proposed chapters, but every page they start on already had a name, so no name was written.
                        app_toast(a, tr("Chapters taken; every page already had a name"), 4000);
                    }
                }
                Err(e) => {
                    qlog!("digest: could not use the proposed chapters: %s", e.as_str());
                    // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the proposed chapters could not be written as names (the storage may be full, or the page names could not be read).
                    app_toast(a, tr("Couldn't use the proposed chapters"), 4000);
                }
            }
        }
        DigestKind::DiscardSplit => {
            let done = digest_discard_split(&ed_ref(a).nb, &env);
            if let Err(e) = &done {
                qlog!("digest: could not discard the proposal: %s", e.as_str());
            }
            if done.is_ok() {
                retire_proposal(a);
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the chapters Gemini proposed were thrown away.
                app_toast(a, tr("Proposed chapters discarded"), 3000);
            } else {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the proposed chapters could not be discarded (the storage may be full).
                app_toast(a, tr("Couldn't discard the proposed chapters"), 4000);
            }
        }
        kind => {
            if let Some(Ok(n)) = ask_apply_when_idle(a) {
                if n > 0 {
                    app_toast(a, &added_message(n), 3000);
                }
            }
            if !digest_queue(&env, req) {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): a Book row was tapped while the digest is still busy with an earlier one for this notebook.
                app_toast(a, tr("Digest is busy, try again in a moment"), 4000);
                return;
            }
            // (a new recap, outline or list replaces the old one when it comes, and an open page would stay: asked
            // from the old one, the editor turns off it now)
            match kind {
                DigestKind::Recap { .. } => {
                    step_off_tagged(a, "recap");
                }
                DigestKind::Outline => {
                    step_off_tagged(a, "outline");
                }
                DigestKind::Split { .. } => {
                    step_off_tagged(a, "split");
                }
                _ => {}
            }
            let msg = match kind {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold) while Gemini builds the digest of the book's chapters in the background; the pen keeps working.
                DigestKind::All | DigestKind::Upto => tr("Building the digest\u{2026}"),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold) while Gemini writes the "Where was I?" recap in the background; the pen keeps working.
                DigestKind::Recap { .. } => tr("Writing the recap\u{2026}"),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold) while the chapter outline page is made in the background; the pen keeps working.
                DigestKind::Outline => tr("Writing the outline\u{2026}"),
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold) while Gemini reads every page of the book to find where its chapters start; the pen keeps working.
                _ => tr("Finding chapters\u{2026}"),
            };
            app_toast(a, msg, 120000);
        }
    }
}

/// The notebook is being closed: its reading position is written (the time and the page), the book digest's
/// "Where was I?" reads it at the next open. // fork: Digest
pub(super) fn digest_on_close(a: &mut App) {
    let s = ed_ref(a);
    if s.open {
        digest_leave(&s.nb, s.index, wall_time());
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
    if ed_ref(a).open && DRAG.with(|d| d.get()).is_none() {
        box_mode_stale(ed(a));
    }
    // The save card's keyboard: a held delete repeats, and typing that paused gets its clean refresh.
    if ed_ref(a).asheet.open && ed_ref(a).asheet.kb.open {
        let now = now_ms();
        if with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_tick(z, a, now)) {
            ask_result(a, AskResult::Changed, RECT_EMPTY);
        }
    }
    if !ASK_DEFERRED.load(Ordering::Relaxed) || !ask_can_apply(a) {
        return;
    }
    ASK_DEFERRED.store(false, Ordering::Relaxed);
    match ask_apply_open(a) {
        Ok(n) if n > 0 => app_toast(a, &added_message(n), 4000),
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
            app_toast(a, &added_message(n), 3000);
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
/// back), the open page kept by its id. Ok(pages added); Ok(0) with nothing to put in, or no notebook open. A
/// recap, outline or list of proposed chapters of the book digest waiting for this notebook goes in with it
/// (`digest_apply_pending`).
pub(super) fn ask_apply_open(a: &mut App) -> Result<u32, String> {
    apply_open(a, |nb, env| {
        let ask = ai_apply_pending(nb, env);
        let digest = digest_apply_pending(nb, env); // fork: Digest
        match (ask, digest) {
            (Ok(n), Ok(m)) => (n + m, None),
            (Ok(n), Err(e)) => (n, Some(e)),
            (Err(e), Ok(m)) => (m, Some(e)),
            (Err(e), Err(_)) => (0, Some(e)),
        }
    })
}

/// What `ask_apply_open` and the digest's Use these chapters share: the open page and its links are written
/// first, `change` alters the notebook behind the editor's back (pages added or deleted, names written), and then
/// the editor's page list, names and history are read from disk again, the open page kept by its id. `change`
/// says how many pages (or names) it added and the error that stopped it, if one did. `pub(super)`: the coach
/// feedback (editor/feedback.rs) applies through it too. // fork: Coach
pub(super) fn apply_open(a: &mut App, change: impl FnOnce(&mut NotebookInfo, &crate::ai_job::AiEnv) -> (u32, Option<String>)) -> Result<u32, String> {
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
    let nb_id = s.nb.id.as_str().to_string();
    let boxes_before = with_answers(&nb_id, |st| st.prompts.clone());
    let ids_before = s.nb.page_ids.clone(); // fork: Digest
    let (added, failure) = change(&mut s.nb, &env);
    let s = ed(a);
    // (a change that failed half way still did what it did: a recap deleted before every insert failed leaves the
    // open page at another index, and names written before a later save failed are on disk) // fork: Digest
    let resync = added > 0 || failure.is_some() || s.nb.page_ids != ids_before;
    // (a page the change deleted, an old recap: its history and page in memory go too, as the Pages view's delete does)
    let gone: Vec<u32> = s.hist.iter().map(|e| e.page_id).filter(|p| !s.nb.page_ids.contains(p)).collect();
    for pid in &gone {
        forget_page(s, *pid);
    }
    if !gone.is_empty() {
        s.thumb_dirty = true;
        s.changed = true;
    }
    if resync {
        s.index = crate::digest_job::digest_open_index(&s.nb.page_ids, open, s.index); // fork: Digest (by id, as before)
        s.nb.last_page = s.index;
        s.pv.current = s.index;
        nav_load(s.nb.id.as_str(), &mut s.nav);
        migration_reset(s); // (as after any nav_load that drops what memory held: the links are the file's again)
        s.changed = true;
    }
    let id = s.nb.id.as_str().to_string();
    answers_reload(&id);
    // (boxes the apply marked asked are painted lighter, whether or not a page was added)
    let boxes_changed = boxes_before.is_some_and(|b| with_answers(&id, |st| st.prompts != b).unwrap_or(false));
    if (resync || boxes_changed) && a.scr == ScreenId::Editor && !a.asleep {
        compose_all(a, RefreshMode::Ui);
    }
    match failure {
        Some(e) => Err(e),
        None => Ok(added),
    }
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
    marks_repaint(a);
    ai_retry_queued(&env);
    crate::digest_job::digest_retry_queued(&env); // fork: Digest
    // (the automatic recap is decided from the position the last close left, which this open then replaces)
    digest_open_check(&ed_ref(a).nb, ed_ref(a).index, &env, wall_time()); // fork: Digest
    crate::digest_job::digest_note_open(&ed_ref(a).nb, ed_ref(a).index); // fork: Digest (opened at page N: plan or queue)
    match ask_apply_open(a) {
        Ok(n) if n > 0 => app_toast(a, &added_message(n), 4000),
        Ok(_) => {}
        Err(e) => qlog!("ask: could not add the waiting answers: %s", e.as_str()),
    }
}

// ---- the sheet's input ----

/// The prompt box being dragged (box mode, the pen down): its two corners in page px.
#[derive(Clone, Copy)]
struct Drag {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
    /// The id of the page box mode began on: it ends when another page is open (or another sheet comes up).
    static BOX_PAGE: Cell<u32> = const { Cell::new(0) };
}

/// Ends box mode (and a drag under way) when something else took the screen: another sheet or view is up, or
/// the open page is not the one the reader asked the box for. True when it did.
fn box_mode_stale(s: &mut EditorState) -> bool {
    if !s.asheet.box_mode || s.asheet.open {
        return false;
    }
    if sheet_open(s) || s.open_pid() != BOX_PAGE.with(|p| p.get()) {
        s.asheet.box_mode = false;
        DRAG.with(|d| d.set(None));
        if s.owner == Owner::Ask {
            s.owner = Owner::None;
        }
        return true;
    }
    false
}

/// A prompt box must be this wide and this high (mm) to be kept; a smaller drag is a tap.
const BOX_MIN_MM: f32 = 5.0;

/// The drag as a page-px rect, corners in order and held to the page.
fn drag_page_rect(d: &Drag, pw: i32, ph: i32) -> Rect {
    let (x0, x1) = (d.x0.min(d.x1).clamp(0.0, pw as f32), d.x0.max(d.x1).clamp(0.0, pw as f32));
    let (y0, y1) = (d.y0.min(d.y1).clamp(0.0, ph as f32), d.y0.max(d.y1).clamp(0.0, ph as f32));
    Rect { x: x0.round() as i32, y: y0.round() as i32, w: (x1 - x0).round() as i32, h: (y1 - y0).round() as i32 }
}

/// A page-px rect on the screen, exactly (page_to_screen widens by a few px for ink).
fn page_rect_to_screen(s: &EditorState, r: Rect) -> Rect {
    let (x0, y0) = ((r.x as f32 - s.ox) * s.zoom, (r.y as f32 - s.oy) * s.zoom);
    let (x1, y1) = (((r.x + r.w) as f32 - s.ox) * s.zoom, ((r.y + r.h) as f32 - s.oy) * s.zoom);
    Rect { x: x0.round() as i32, y: y0.round() as i32, w: ((x1 - x0).round() as i32).max(1), h: ((y1 - y0).round() as i32).max(1) }
}

/// A contact that began while the sheet is up: on the card (and the save card's keyboard) it is the sheet's;
/// outside it closes it (a finger at the lift, a pen at its down). With the sheet closed and box mode on (the
/// hook sends only the pen) it starts a prompt box's drag.
pub(super) fn ask_down(a: &mut App, ev: &InEvent, pen: bool) {
    let s = ed(a);
    if !s.asheet.open {
        if s.asheet.box_mode && pen && !box_mode_stale(s) {
            s.owner = Owner::Ask;
            let (mut px, mut py) = (0.0, 0.0);
            to_page(s, ev.x, ev.y, &mut px, &mut py);
            DRAG.with(|d| d.set(Some(Drag { x0: px, y0: py, x1: px, y1: py })));
        }
        return;
    }
    let (x, y) = (ev.x as i32, ev.y as i32);
    if rect_contains(s.asheet.rect, x, y) || (s.asheet.kb.open && rect_contains(s.asheet.kb.area, x, y)) {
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

/// The screen rect to refresh for a drag at its old and new place: both, with room for the dashes and the halo.
fn drag_dirty(a: &App, was: Option<Drag>, now: Option<Drag>) -> Rect {
    let s = ed_ref(a);
    let pad = mm_to_px(2.0, a.dpi).round() as i32;
    [was, now].iter().flatten().map(|d| rect_inflate(page_rect_to_screen(s, drag_page_rect(d, s.pgw, s.pgh)), pad)).fold(RECT_EMPTY, rect_union)
}

/// The rest of a contact that began on the card, or the pen's drag of a prompt box.
pub(super) fn ask_move(a: &mut App, ph: i32, ev: &InEvent) {
    if !ed_ref(a).asheet.open {
        ask_drag(a, ph, ev);
        return;
    }
    let mut d = RECT_EMPTY;
    let r = with_modal(a, |s| &mut s.asheet, |z, a| ask_sheet_pointer(z, a, ev, &mut d));
    if ph == 2 {
        ed(a).owner = Owner::None;
    }
    ask_result(a, r, d);
}

fn ask_drag(a: &mut App, ph: i32, ev: &InEvent) {
    let Some(was) = DRAG.with(|d| d.get()) else {
        ed(a).owner = Owner::None;
        return;
    };
    let s = ed(a);
    let (mut px, mut py) = (0.0, 0.0);
    to_page(s, ev.x, ev.y, &mut px, &mut py);
    let now = Drag { x1: px, y1: py, ..was };
    DRAG.with(|d| d.set(Some(now)));
    if ph != 2 {
        // (the old box's place is rebuilt from the layers, the new one painted over it)
        let r = drag_dirty(a, Some(was), Some(now));
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Fast);
        return;
    }
    DRAG.with(|d| d.set(None));
    let min = mm_to_px(BOX_MIN_MM, a.dpi);
    let s = ed(a);
    s.owner = Owner::None;
    s.asheet.box_mode = false;
    let (pw, ph_) = (s.pgw, s.pgh);
    let r = drag_page_rect(&now, pw, ph_);
    if (r.w as f32) < min || (r.h as f32) < min || touch_cancelled(ev) {
        compose_all(a, RefreshMode::Ui);
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the reader's pen drag in box mode was too small (a tap, or under 5 mm a side), so no prompt box was made.
        app_toast(a, tr("No prompt box drawn"), 3000);
        return;
    }
    let k = |v: i32, of: i32| ((v as i64 * 1000 + of as i64 / 2) / of.max(1) as i64).clamp(0, 1000) as u16;
    let box_k = [k(r.x, pw), k(r.y, ph_), k(r.x + r.w, pw), k(r.y + r.h, ph_)];
    let (pid, nb_id) = (s.open_pid(), s.nb.id.as_str().to_string());
    let env = ai_env();
    let mut p = prompts_load(&env.ai_dir, &nb_id);
    prompts_add(&mut p, pid, box_k);
    let saved = prompts_save(&env.ai_dir, &nb_id, &p) == 0;
    answers_reload(&nb_id);
    compose_all(a, RefreshMode::Ui);
    if !saved {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the prompt box could not be changed or removed because the file could not be written (the storage may be full).
        app_toast(a, tr("Could not save the prompt box"), 4000);
    }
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
    // `box_mode` (on|off) and `boxes` (the prompt boxes on the open page) are the editor's own; the rest are the sheet's
    let own = a.ed.as_deref().and_then(|s| match key {
        "box_mode" => Some((if s.asheet.box_mode { "on" } else { "off" }).to_string()),
        "boxes" => {
            let pid = s.open_pid();
            Some(with_answers(s.nb.id.as_str(), |st| prompts_on_page(&st.prompts, pid).len()).unwrap_or(0).to_string())
        }
        // the book digest's pages of the open notebook: `digest.pages` (all), `digest.recap`, `digest.outline`, `digest.split`
        // (by tag), and `page.name` (the open page's name, empty when it has none) // fork: Digest
        k if k.starts_with("digest.") => {
            let tag = &k["digest.".len()..];
            with_answers(s.nb.id.as_str(), |st| st.digest_pages.iter().filter(|(_, t)| tag == "pages" || t.as_str() == tag).count()).map(|n| n.to_string())
        }
        "page.name" => Some(crate::nav::nav_name(&s.nav, s.open_pid()).to_string()),
        // whether the next-page turn adds a page before the answers here (1 or 0) // fork: Ask
        "next_adds" => Some((if ask_next_adds(s) { "1" } else { "0" }).to_string()),
        // badge N of the open page: `badge.N` is where it is drawn and tapped ("x y w h" on the screen, empty when the
        // page has none), `badge.N.drawn` whether the screen shows ink there (1 or 0)
        k if k.starts_with("badge.") => {
            let rest = &k["badge.".len()..];
            let (num, drawn) = rest.strip_suffix(".drawn").map_or((rest, false), |n| (n, true));
            let r = num.parse().ok().and_then(|n| badge_screen_n(a, n));
            Some(match (r, drawn) {
                (Some(r), false) => format!("{} {} {} {}", r.x, r.y, r.w, r.h),
                (Some(r), true) => (if screen_has_ink(&a.screen, r) { "1" } else { "0" }).to_string(),
                (None, false) => String::new(),
                (None, true) => "0".to_string(),
            })
        }
        _ => None,
    });
    if let Some(v) = own {
        csnprintf!(out, cap, "%s", &v);
        return 0;
    }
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

/// Where the badge at page rect `pr` is drawn and tapped on the screen: just under the status bar when it would
/// start in it (a typed prompt's badge is at the page's top right corner), since the bar takes the taps there. fork: Ask
fn badge_screen(a: &App, pr: Rect) -> Rect {
    let mut sr = page_to_screen(a, pr);
    let bar = crate::status::status_zone(a);
    if bar.h > 0 && sr.y < bar.y + bar.h {
        sr.y = bar.y + bar.h;
    }
    sr
}

/// Whether any pixel of `r` on `c` is darker than mid grey (the badge probe's).
fn screen_has_ink(c: &Canvas, r: Rect) -> bool {
    let r = rect_intersect(r, Rect { x: 0, y: 0, w: c.w, h: c.h });
    (r.y..r.y + r.h).any(|y| c.px[(y * c.stride + r.x) as usize..][..r.w.max(0) as usize].iter().any(|&p| p < 128))
}

/// Badge `n` of the open page on the screen, as drawn and tapped; None when the page has no such badge.
fn badge_screen_n(a: &App, n: u32) -> Option<Rect> {
    let s = a.ed.as_deref()?;
    let pid = s.open_pid();
    let pr = with_answers(s.nb.id.as_str(), |st| badge_rects(st, pid, s.pgw, s.pgh, a.dpi).into_iter().find(|(m, _)| *m == n).map(|(_, r)| r))??;
    Some(badge_screen(a, pr))
}

/// The open page's badges and prompt boxes painted again: a notebook's first paint (app_switch) comes before
/// `ask_on_open` reads its answers, so they would not show until the page was painted again. fork: Ask
fn marks_repaint(a: &mut App) {
    let s = ed_ref(a);
    let pid = s.open_pid();
    if !s.open || pid == 0 {
        return;
    }
    let (pw, ph, dpi) = (s.pgw, s.pgh, a.dpi);
    let (badges, boxes) = with_answers(s.nb.id.as_str(), |st| {
        let badges: Vec<Rect> = badge_rects(st, pid, pw, ph, dpi).into_iter().map(|(_, r)| r).collect();
        let boxes: Vec<Rect> = prompts_on_page(&st.prompts, pid)
            .into_iter()
            .map(|b| {
                let k = b.box_k;
                let (x0, y0, x1, y1) = (k[0] as i32 * pw / 1000, k[1] as i32 * ph / 1000, k[2] as i32 * pw / 1000, k[3] as i32 * ph / 1000);
                page_rect_to_screen(s, Rect { x: x0, y: y0, w: (x1 - x0).max(1), h: (y1 - y0).max(1) })
            })
            .collect();
        (badges, boxes)
    })
    .unwrap_or_default();
    let mut dirty: Vec<Rect> = badges.into_iter().map(|pr| badge_screen(a, pr)).collect();
    dirty.extend(boxes);
    for r in dirty {
        let r = rect_inflate(r, 4);
        compose(a, r);
        app_invalidate(a, r, RefreshMode::Ui);
    }
}

/// The open page's prompt boxes (and the one being dragged), then the answered marks' numbered badges on it,
/// over the strokes (never into them).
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
    let mut boxes: Vec<(Rect, bool)> = with_answers(s.nb.id.as_str(), |st| {
        prompts_on_page(&st.prompts, pid)
            .into_iter()
            .map(|b| {
                let k = b.box_k;
                let (x0, y0, x1, y1) = (k[0] as i32 * pw / 1000, k[1] as i32 * ph / 1000, k[2] as i32 * pw / 1000, k[3] as i32 * ph / 1000);
                (page_rect_to_screen(s, Rect { x: x0, y: y0, w: (x1 - x0).max(1), h: (y1 - y0).max(1) }), b.asked)
            })
            .collect()
    })
    .unwrap_or_default();
    if s.owner == Owner::Ask && s.asheet.box_mode && !s.asheet.open {
        if let Some(d) = DRAG.with(|d| d.get()) {
            boxes.push((page_rect_to_screen(s, drag_page_rect(&d, pw, ph)), false));
        }
    }
    if rects.is_empty() && boxes.is_empty() {
        return;
    }
    let page_clip = page_to_screen(a, Rect { x: 0, y: 0, w: pw, h: ph });
    let clip = a.screen.clip;
    canvas_set_clip(&mut a.screen, rect_intersect(r, rect_intersect(clip, page_clip)));
    for (sr, asked) in boxes {
        if rect_overlaps(a.screen.clip, rect_inflate(sr, 4)) {
            prompt_box_paint(&mut a.screen, sr, asked, true, dpi);
        }
    }
    for (n, pr) in rects {
        let sr = badge_screen(a, pr);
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

/// A box's tag is this square (mm), as `prompt_box_paint` draws it.
const BOX_TAG_MM: f32 = 5.0;
/// A tap this near a box's border (mm), inside or outside it, is on the box.
const BOX_EDGE_MM: f32 = 4.0;

/// Whether a tap at (x, y) opens the menu of the prompt box drawn at screen rect `sr`: it is on the tag square
/// in the top-left corner, or within 4 mm of the border, inside or outside.
fn box_menu_hit(sr: Rect, x: i32, y: i32, dpi: f32) -> bool {
    let tag = (mm_to_px(BOX_TAG_MM, dpi).round() as i32).max(1);
    if rect_contains(Rect { x: sr.x, y: sr.y, w: tag.min(sr.w), h: tag.min(sr.h) }, x, y) {
        return true;
    }
    let e = mm_to_px(BOX_EDGE_MM, dpi).round() as i32;
    let inner = Rect { x: sr.x + e, y: sr.y + e, w: sr.w - 2 * e, h: sr.h - 2 * e };
    rect_contains(rect_inflate(sr, e), x, y) && (inner.w <= 0 || inner.h <= 0 || !rect_contains(inner, x, y))
}

/// A finger's tap at (x, y) on the page: a badge goes to the answer it numbers; the top of an answer page goes
/// back to the page it answers. True when it did either.
pub(super) fn ask_follow(a: &mut App, x: f32, y: f32) -> bool {
    ask_follow_in(a, x, y, true)
}

/// `ask_follow`, the top of an answer page going back only when `back` (a corner's tap gives way to a badge,
/// not to that unmarked band: fork: Edge gestures).
pub(super) fn ask_follow_in(a: &mut App, x: f32, y: f32, back: bool) -> bool {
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
            let sr = badge_screen(a, pr);
            let grow = ((hit - sr.w.min(sr.h)) / 2).max(0);
            let sr = rect_inflate(sr, grow);
            let on = rect_contains(sr, x as i32, y as i32);
            on.then(|| badge_page(st, &s.nb, n)).flatten()
        })
    })
    .flatten();
    let (mut px, mut py) = (0.0, 0.0);
    to_page(ed_ref(a), x, y, &mut px, &mut py);
    if badge_to.is_none() {
        // (only the tag or the border opens a box's menu: what is inside a box, a link or a badge, still works)
        let s = ed_ref(a);
        let hit = with_answers(&id, |st| {
            prompts_on_page(&st.prompts, pid).into_iter().rev().find_map(|b| {
                let k = b.box_k;
                let (x0, y0, x1, y1) = (k[0] as i32 * pw / 1000, k[1] as i32 * ph / 1000, k[2] as i32 * pw / 1000, k[3] as i32 * ph / 1000);
                let sr = page_rect_to_screen(s, Rect { x: x0, y: y0, w: (x1 - x0).max(1), h: (y1 - y0).max(1) });
                box_menu_hit(sr, x as i32, y as i32, dpi).then_some(b.id)
            })
        })
        .flatten();
        if let Some(b) = hit {
            open_sheet(a, b);
            return true;
        }
    }
    let back_to = || {
        if !back || px < 0.0 || px >= pw as f32 || py < 0.0 || py >= mm_to_px(BACK_MM, dpi) {
            return None;
        }
        with_answers(&id, |st| st.answer_pages.get(&pid).copied()).flatten()
    };
    let Some(to) = badge_to.or_else(back_to).filter(|&p| p != 0) else { return false };
    let Some(i) = ed_ref(a).nb.page_ids.iter().position(|&p| p == to) else { return false };
    go_to_page_pushing(a, i as i32)
}

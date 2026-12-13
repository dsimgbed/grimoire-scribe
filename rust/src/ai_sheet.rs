//! The Ask sheet (fork: Ask): one static card the editor's `?` panel button opens. Rows for the query, the
//! pages it looks at, the context sent with them and the web, a line with the cost, and Cancel / Ask. A tap on
//! a row cycles its value; choosing another query resets the other rows to that query's own. Choices that
//! cannot work are skipped (Section without an outline, Whole book without the PDF, New marks for a query
//! that makes one page). Like the Zotero sheet it draws itself, takes the taps and says what was asked
//! (`AskResult`); the editor queues the job.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, section 2.
//!
//! Prompt boxes and own presets (docs/superpowers/specs/2026-12-02-ask-prompt-boxes-design.md): a fifth row
//! starts drawing a prompt box; the Handwritten query is the default where the page has a new box; an own
//! preset can be deleted from the Query row; and the sheet has three more views, `AskView`: the menu of one
//! box (Ask / Ask again, Save as preset, Delete box), the save card (the name, typed on the keyboard docked
//! under the card) and the delete confirmation.
//!
//! The query list and the Auto digest switch (docs/superpowers/specs/2026-12-11-ask-sheet-query-list-and-auto-digest-switch-design.md):
//! a tap on the Query row opens a further view, `AskView::Queries(page)`, a card with one row per query (the chosen one
//! checked; a More row pages through the list when it is longer than `QUERIES_PER_PAGE + 1`); picking a row sets the
//! query and returns to the main card. The Book section has an Auto digest On/Off row, read on the UI thread from the
//! notebook's plan file (`digest_auto_off`) and written through `digest_set_auto`.

use crate::ai_answers::{answers_load, NotebookAnswers};
use crate::ai_context::{ask_options, plan_ask, AskOptions, AskPlan};
use crate::ai_job::{ai_env, cap_allows, month_spend, AiEnv, AskRequest};
use crate::digest_job::{digest_ask_upto, digest_auto_off, digest_estimate, digest_recap_estimate, digest_result_message, digest_set_auto, digest_split_estimate, plan_file_load, DigestKind, DigestOutcome, DigestRequest};
use crate::ai_presets::{ai_load_or_init, clean_instruction, my_preset_delete, my_preset_save, my_presets_load, preset_is_own, preset_name_from, typed_preset, AiSettings, ContextLevel, OutputKind, PagesSel, Preset, HANDWRITTEN_ID, TYPED_ID};
use crate::ai_prompts::{prompts_live, prompts_remove, prompts_save, NotebookPrompts, PromptBox};
use crate::prelude::*;
use std::path::PathBuf;

const AS_QUERY: i32 = 1;
const AS_PAGES: i32 = 2;
const AS_CONTEXT: i32 = 3;
const AS_WEB: i32 = 4;
const AS_CANCEL: i32 = 5;
const AS_ASK: i32 = 6;
const AS_BOX: i32 = 7;
const AS_DELETE: i32 = 8;
const AS_MENU_ASK: i32 = 9;
const AS_MENU_SAVE: i32 = 10;
const AS_MENU_DELETE: i32 = 11;
const AS_CONFIRM: i32 = 12;
const AS_TYPE: i32 = 13;
const AS_TYPE_SAVE: i32 = 14;
// The Book rows (books only): where was I, the outline, build the digest, find chapters, use or discard a proposal. // fork: Digest
const AS_BOOK_RECAP: i32 = 15;
const AS_BOOK_OUTLINE: i32 = 16;
const AS_BOOK_BUILD: i32 = 17;
const AS_BOOK_SPLIT: i32 = 18;
const AS_BOOK_USE: i32 = 19;
const AS_BOOK_DISCARD: i32 = 20;
const AS_BOOK_AUTO: i32 = 21; // fork: Digest
// The query list card: the More row, and one row per query (AS_PICK_BASE + its index in the presets). // fork: Ask
const AS_PICK_MORE: i32 = 22;
const AS_PICK_BASE: i32 = 100;
/// How many queries one page of the list shows (when more than `QUERIES_PER_PAGE + 1` exist, a More row follows). // fork: Ask
const QUERIES_PER_PAGE: usize = 9;

/// The sheet's controls by the names scripts and tests tap (`tap panel ask.query`). Each belongs to one view:
/// the first seven and `box`, `type`, `delete`, `book.*` (including `book.auto`) to the main one, `menu.*` to the box menu,
/// `confirm` (and `cancel`) to the delete confirmation, `type.save` to the Type a prompt view, and `queries.N` (the query
/// at index N of the presets, not of the page) and `queries.more` to the query list (named by `pick_id`, not in this table).
const AS_NAMES: [(i32, &str); 21] = [
    (AS_QUERY, "query"),
    (AS_PAGES, "pages"),
    (AS_CONTEXT, "context"),
    (AS_WEB, "web"),
    (AS_CANCEL, "cancel"),
    (AS_ASK, "ask"),
    (AS_BOX, "box"),
    (AS_DELETE, "delete"),
    (AS_MENU_ASK, "menu.ask"),
    (AS_MENU_SAVE, "menu.save"),
    (AS_MENU_DELETE, "menu.delete"),
    (AS_CONFIRM, "confirm"),
    (AS_TYPE, "type"),
    (AS_TYPE_SAVE, "type.save"),
    (AS_BOOK_RECAP, "book.recap"),
    (AS_BOOK_OUTLINE, "book.outline"),
    (AS_BOOK_BUILD, "book.build"),
    (AS_BOOK_SPLIT, "book.split"),
    (AS_BOOK_USE, "book.use"),
    (AS_BOOK_DISCARD, "book.discard"),
    (AS_BOOK_AUTO, "book.auto"),
];

/// Which card the sheet shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskView {
    /// the rows, the line, Cancel / Ask
    Main,
    /// one prompt box's menu (its id)
    BoxMenu(u32),
    /// the name for a new own preset, from that box's text (its id), the keyboard under the card
    Save(u32),
    /// "Delete the preset ...?" for the own preset chosen
    ConfirmDelete,
    /// a prompt typed on the keyboard docked under the card, asked about this page (typed prompts)
    Type,
    /// the list of queries to pick one from (the page shown, from 0) // fork: Ask
    Queries(u32),
}

/// What a tap on the sheet asks the editor to do.
#[derive(Debug, Clone, PartialEq)]
pub enum AskResult {
    None,
    /// a row changed: the sheet was drawn again
    Changed,
    Close,
    Ask(AskRequest),
    /// the sheet closed: the editor starts box mode (draw a prompt box)
    DrawBox,
    /// the sheet closed: show this toast
    CloseWith(String),
    /// the sheet stays: show this toast (why something could not be done)
    Toast(String),
    /// the sheet closed: queue (or, for Use these chapters and Discard, do) this book digest request // fork: Digest
    Digest(DigestRequest),
}

/// Why Ask is not on offer, if it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Open,
    NoNewMarks,
    /// Handwritten, and none of its pages has a prompt box not yet asked
    NoPromptBox,
    OverCap,
}

/// What the Book rows show, read once when the sheet opens (the plan file and the settings: two small files). // fork: Digest
#[derive(Debug, Clone, Default)]
struct BookInfo {
    /// chapters built, chapters in all (from the plan file; before one exists, 0 of the chunks a plan would make)
    built: u32,
    total: u32,
    /// what building the rest of the book costs, as estimated, and what a recap and a smart split cost
    build_est: f64,
    recap_est: f64,
    split_est: f64,
    /// the PDF page a recap builds the chapters through first (before the chapter this page is in)
    recap_upto: u32,
    /// a smart-split proposal waits for Use these chapters / Discard
    proposal: bool,
    /// the automatic digest of this book: on, off for this PDF, or off for every book (settings)
    auto: BookAuto,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum BookAuto {
    #[default]
    On,
    Off,
    AllOff,
}

pub struct AskSheet {
    pub open: bool,
    pub view: AskView,
    /// the editor is drawing a prompt box (it sets this after closing the sheet for `AskResult::DrawBox`;
    /// closing or opening the sheet clears it, so closing the notebook ends box mode)
    pub box_mode: bool,
    /// the save card's and the Type view's keyboard, docked under the card
    pub kb: Keyboard,
    nb: NotebookInfo,
    at: i32,
    at_page_id: u32,
    ai_dir: PathBuf,
    presets: Vec<Preset>,
    settings: AiSettings,
    answers: NotebookAnswers,
    opts: AskOptions,
    book: BookInfo,
    preset_ix: usize,
    pages: PagesSel,
    context: ContextLevel,
    web: bool,
    plan: Option<AskPlan>,
    over_cap: bool,
    /// the Type view: Also save as a preset is on
    type_save: bool,
    /// the Type view's This-page estimate (the typed query, no words yet), for its cost line
    type_est: f64,
    type_over_cap: bool,
    /// tests: Some(busy) stands in for whether a job of this notebook is running or waiting (else the background queue says)
    pub job_busy: Option<bool>,
    /// A box whose Ask again was tapped: counted as new while the sheet is up, but it is marked not asked in
    /// the file only when Ask is pressed on the Handwritten query (Cancel leaves it as it was).
    reask: Option<u32>,
    spend: f64,
    now: i64,
    dpi: f32,
    /// the card, and the keyboard under it while the save card is up
    pub rect: Rect,
    card: Rect,
    /// the rows' places (every row, the off ones too), as laid out
    row_rs: Vec<(i32, Rect)>,
    line_r: Rect,
    left_r: Rect,
    right_r: Rect,
    hits: HitList,
    press: Press,
    pressed: Hit,
    has_pressed: bool,
}

impl Default for AskSheet {
    fn default() -> Self {
        AskSheet {
            open: false,
            view: AskView::Main,
            box_mode: false,
            kb: Keyboard::default(),
            nb: NotebookInfo::default(),
            at: 0,
            at_page_id: 0,
            ai_dir: PathBuf::new(),
            presets: Vec::new(),
            settings: AiSettings::default(),
            answers: NotebookAnswers::default(),
            opts: AskOptions { section: None, whole_book: false, digest: false },
            book: BookInfo::default(),
            preset_ix: 0,
            pages: PagesSel::ThisPage,
            context: ContextLevel::Nearby,
            web: false,
            plan: None,
            over_cap: false,
            type_save: false,
            type_est: 0.0,
            type_over_cap: false,
            job_busy: None,
            reask: None,
            spend: 0.0,
            now: 0,
            dpi: 300.0,
            rect: RECT_EMPTY,
            card: RECT_EMPTY,
            row_rs: Vec::new(),
            line_r: RECT_EMPTY,
            left_r: RECT_EMPTY,
            right_r: RECT_EMPTY,
            hits: HitList::default(),
            press: Press::default(),
            pressed: Hit { id: -1, arg: 0, r: RECT_EMPTY },
            has_pressed: false,
        }
    }
}

// ---- the choices ----

fn preset(s: &AskSheet) -> Option<&Preset> {
    s.presets.get(s.preset_ix)
}

fn pages_ok(s: &AskSheet, p: PagesSel) -> bool {
    match p {
        PagesSel::ThisPage => true,
        // (new marks are for the queries that answer them: Handwritten answers its boxes, so it has none)
        PagesSel::NewMarks => preset(s).is_some_and(|q| q.output == OutputKind::Marks && q.id != HANDWRITTEN_ID),
        PagesSel::Section => s.opts.section.is_some(),
    }
}

fn context_ok(s: &AskSheet, c: ContextLevel) -> bool {
    match c {
        ContextLevel::Nearby => true,
        ContextLevel::Section => s.opts.section.is_some(),
        ContextLevel::Digest => s.opts.digest, // fork: Digest
        ContextLevel::WholeBook => s.opts.whole_book,
    }
}

const PAGES_ORDER: [PagesSel; 3] = [PagesSel::ThisPage, PagesSel::NewMarks, PagesSel::Section];
const CONTEXT_ORDER: [ContextLevel; 4] = [ContextLevel::Nearby, ContextLevel::Section, ContextLevel::Digest, ContextLevel::WholeBook];

fn pages_name(p: PagesSel) -> &'static str {
    match p {
        PagesSel::ThisPage => "this-page",
        PagesSel::NewMarks => "new-marks",
        PagesSel::Section => "section",
    }
}

fn context_name(c: ContextLevel) -> &'static str {
    match c {
        ContextLevel::Nearby => "nearby",
        ContextLevel::Section => "section",
        ContextLevel::Digest => "digest",
        ContextLevel::WholeBook => "whole-book",
    }
}

// The query's own choices, the nearest that can work where one cannot.
fn reset_to_preset(s: &mut AskSheet) {
    let Some(q) = preset(s).cloned() else { return };
    s.pages = if pages_ok(s, q.pages) { q.pages } else { PagesSel::ThisPage };
    s.context = if context_ok(s, q.context) { q.context } else { ContextLevel::Nearby };
    s.web = q.web;
}

/// What the Digest context level adds to the estimate: the chapters before this one that are not built yet. // fork: Digest
fn digest_extra(s: &AskSheet) -> f64 {
    if s.context != ContextLevel::Digest {
        return 0.0;
    }
    let upto = crate::digest_job::digest_ask_upto(&s.nb, s.at, &s.ai_dir);
    crate::digest_job::digest_estimate(&s.nb, upto, &s.settings, &s.ai_dir).1
}

fn replan(s: &mut AskSheet) {
    s.plan = preset(s).map(|q| plan_ask(&s.nb, s.at, q, s.pages, s.context, &s.settings, &s.answers));
    let extra = digest_extra(s);
    if let Some(p) = s.plan.as_mut() {
        p.est_cost += extra;
    }
    let est = s.plan.as_ref().map_or(0.0, |p| p.est_cost);
    let env = AiEnv { ai_dir: s.ai_dir.clone(), curl: String::new() };
    s.over_cap = !cap_allows(&env, &s.settings, est, s.now);
}

/// The estimate for a typed prompt about this page (the sheet's context), and whether the month's cap allows it.
fn type_plan_cap(s: &AskSheet, instruction: &str) -> (f64, bool) {
    let est = plan_ask(&s.nb, s.at, &typed_preset(instruction), PagesSel::ThisPage, s.context, &s.settings, &s.answers).est_cost + digest_extra(s);
    let env = AiEnv { ai_dir: s.ai_dir.clone(), curl: String::new() };
    (est, cap_allows(&env, &s.settings, est, s.now))
}

fn type_replan(s: &mut AskSheet) {
    let (est, ok) = type_plan_cap(s, "");
    s.type_est = est;
    s.type_over_cap = !ok;
}

fn cap_text(s: &AskSheet) -> String {
    // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): Ask is off because this month's Gemini budget would be passed; %s is that budget, in dollars.
    cformat!(tr("Monthly limit reached (%s)"), cap_money(s.settings.monthly_cap).as_str())
}

fn is_handwritten(s: &AskSheet) -> bool {
    preset(s).is_some_and(|q| q.id == HANDWRITTEN_ID)
}

/// The prompt boxes not yet asked (or about to be asked again) on the pages the query would send (a box of a page
/// no longer in the notebook is not counted).
fn new_boxes(s: &AskSheet) -> usize {
    let targets: Vec<u32> = s.plan.as_ref().map_or_else(Vec::new, |p| p.targets.iter().map(|t| t.page_id).collect());
    prompts_live(&s.answers.prompts, &s.nb.page_ids).into_iter().filter(|b| (!b.asked || s.reask == Some(b.id)) && targets.contains(&b.page_id)).count()
}

fn box_of(s: &AskSheet, id: u32) -> Option<&PromptBox> {
    s.answers.prompts.boxes.iter().find(|b| b.id == id)
}

/// Changes the prompt boxes and writes them: kept in the sheet only when the write worked.
fn prompts_commit(s: &mut AskSheet, change: impl FnOnce(&mut NotebookPrompts) -> bool) -> bool {
    let mut p = s.answers.prompts.clone();
    if !change(&mut p) || prompts_save(&s.ai_dir, s.nb.id.as_str(), &p) != 0 {
        return false;
    }
    s.answers.prompts = p;
    true
}

fn gate(s: &AskSheet) -> Gate {
    let none = s.pages == PagesSel::NewMarks && s.plan.as_ref().is_none_or(|p| p.targets.is_empty());
    if none {
        Gate::NoNewMarks
    } else if is_handwritten(s) && new_boxes(s) == 0 {
        Gate::NoPromptBox
    } else if s.over_cap {
        Gate::OverCap
    } else {
        Gate::Open
    }
}

fn cycle_pages(s: &mut AskSheet) -> bool {
    let from = PAGES_ORDER.iter().position(|&p| p == s.pages).unwrap_or(0);
    let next = (1..=PAGES_ORDER.len()).map(|k| PAGES_ORDER[(from + k) % PAGES_ORDER.len()]).find(|&p| pages_ok(s, p));
    match next {
        Some(p) if p != s.pages => {
            s.pages = p;
            true
        }
        _ => false,
    }
}

fn cycle_context(s: &mut AskSheet) -> bool {
    let from = CONTEXT_ORDER.iter().position(|&c| c == s.context).unwrap_or(0);
    let next = (1..=CONTEXT_ORDER.len()).map(|k| CONTEXT_ORDER[(from + k) % CONTEXT_ORDER.len()]).find(|&c| context_ok(s, c));
    match next {
        Some(c) if c != s.context => {
            s.context = c;
            true
        }
        _ => false,
    }
}

fn cycle_query(s: &mut AskSheet) -> bool {
    if s.presets.len() < 2 {
        return false;
    }
    s.preset_ix = (s.preset_ix + 1) % s.presets.len();
    reset_to_preset(s);
    true
}

/// Makes the query with this id the chosen one, with its own rows. False if there is none.
fn choose_query(s: &mut AskSheet, id: &str) -> bool {
    match s.presets.iter().position(|q| q.id == id) {
        Some(i) => {
            s.preset_ix = i;
            reset_to_preset(s);
            true
        }
        None => false,
    }
}

fn request(s: &AskSheet) -> Option<AskRequest> {
    let q = preset(s)?;
    Some(AskRequest { nb_id: s.nb.id.as_str().to_string(), at_page_id: s.at_page_id, preset_id: q.id.clone(), pages: s.pages, context: s.context, web: s.web, instruction: String::new() })
}

fn act(s: &mut AskSheet, id: i32) -> AskResult {
    match s.view {
        AskView::Main => act_main(s, id),
        AskView::BoxMenu(b) => act_menu(s, id, b),
        AskView::ConfirmDelete => act_confirm(s, id),
        AskView::Type => act_type(s, id),
        AskView::Queries(page) => act_queries(s, id, page),
        // (the save card's controls are the keyboard's: Cancel on the sheet is the keyboard's)
        AskView::Save(b) => {
            if id == AS_CANCEL {
                kb_result(s, KbResult::Cancel, b)
            } else {
                AskResult::None
            }
        }
    }
}

fn act_main(s: &mut AskSheet, id: i32) -> AskResult {
    let changed = match id {
        AS_QUERY => {
            // (one query: nothing to pick from) // fork: Ask
            if s.presets.len() < 2 {
                return AskResult::None;
            }
            let at = s.preset_ix.min(s.presets.len() - 1);
            s.view = AskView::Queries((at / queries_per_page(s.presets.len())) as u32);
            return AskResult::Changed;
        }
        AS_PAGES => cycle_pages(s),
        AS_CONTEXT => cycle_context(s),
        AS_WEB => {
            s.web = !s.web;
            true
        }
        AS_BOX => {
            s.open = false;
            return AskResult::DrawBox;
        }
        AS_TYPE => {
            s.type_save = false;
            type_replan(s);
            // TRANSLATORS: the title of the on-screen keyboard that asks for a prompt (about 700 px at 44 px): the question the reader types to ask Gemini about this page.
            keyboard_open(&mut s.kb, tr("Your prompt"), b"");
            s.view = AskView::Type;
            return AskResult::Changed;
        }
        AS_DELETE if preset(s).is_some_and(preset_is_own) => {
            s.view = AskView::ConfirmDelete;
            return AskResult::Changed;
        }
        AS_BOOK_RECAP..=AS_BOOK_AUTO if book_shown(s) => return book_tap(s, id), // fork: Digest
        AS_CANCEL => {
            s.open = false;
            return AskResult::Close;
        }
        AS_ASK if gate(s) == Gate::Open => {
            // (the box to ask again is marked not asked now, as the job is queued; the job reads the file)
            if let Some(box_id) = s.reask.filter(|_| is_handwritten(s)) {
                if !prompts_commit(s, |p| p.boxes.iter_mut().find(|b| b.id == box_id).map(|b| b.asked = false).is_some()) {
                    // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the prompt box could not be changed or removed because the file could not be written (the storage may be full).
                    return AskResult::Toast(tr("Could not save the prompt box").to_string());
                }
                s.reask = None;
            }
            return match request(s) {
                Some(r) => {
                    s.open = false;
                    AskResult::Ask(r)
                }
                None => AskResult::None,
            };
        }
        _ => false,
    };
    if !changed {
        return AskResult::None;
    }
    replan(s);
    AskResult::Changed
}

fn act_menu(s: &mut AskSheet, id: i32, box_id: u32) -> AskResult {
    let Some(text) = box_of(s, box_id).map(|b| b.text.clone()) else {
        // (a box that is gone: nothing to do to it)
        s.view = AskView::Main;
        return AskResult::Changed;
    };
    match id {
        AS_MENU_ASK => {
            // (kept in the sheet: the file says asked until Ask is pressed, so Cancel leaves the box as it was)
            s.reask = Some(box_id);
            s.view = AskView::Main;
            choose_query(s, HANDWRITTEN_ID);
            replan(s);
            AskResult::Changed
        }
        AS_MENU_SAVE if !text.is_empty() => {
            // TRANSLATORS: the title of the on-screen keyboard that asks for a name (about 700 px at 44 px): the name of a new preset, a saved question the reader can ask again.
            keyboard_open(&mut s.kb, tr("Preset name"), preset_name_from(&text).as_bytes());
            s.view = AskView::Save(box_id);
            AskResult::Changed
        }
        AS_MENU_DELETE => {
            if !prompts_commit(s, |p| prompts_remove(p, box_id)) {
                return AskResult::Toast(tr("Could not save the prompt box").to_string());
            }
            s.open = false;
            // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the prompt box was deleted.
            AskResult::CloseWith(tr("Prompt box deleted").to_string())
        }
        AS_CANCEL => {
            s.open = false;
            AskResult::Close
        }
        _ => AskResult::None,
    }
}

/// Whether the list needs More rows: more than ten queries show nine to a page.
fn queries_paged(n: usize) -> bool {
    n > QUERIES_PER_PAGE + 1
}

/// How many queries a page of the list shows.
fn queries_per_page(n: usize) -> usize {
    if queries_paged(n) {
        QUERIES_PER_PAGE
    } else {
        n
    }
}

fn queries_pages(n: usize) -> usize {
    n.div_ceil(queries_per_page(n).max(1)).max(1)
}

/// The presets' indexes the list shows on this page.
fn queries_on_page(s: &AskSheet, page: u32) -> std::ops::Range<usize> {
    let n = s.presets.len();
    let per = queries_per_page(n);
    let from = (page as usize * per).min(n);
    from..(from + per).min(n)
}

/// The list card: a query's row chooses it (the card goes back to the main one), More shows the next page, Cancel changes nothing. // fork: Ask
fn act_queries(s: &mut AskSheet, id: i32, page: u32) -> AskResult {
    match id {
        AS_PICK_MORE if queries_paged(s.presets.len()) => {
            s.view = AskView::Queries(((page as usize + 1) % queries_pages(s.presets.len())) as u32);
            AskResult::Changed
        }
        AS_CANCEL => {
            s.view = AskView::Main;
            AskResult::Changed
        }
        i if i >= AS_PICK_BASE && queries_on_page(s, page).contains(&((i - AS_PICK_BASE) as usize)) => {
            let ix = (i - AS_PICK_BASE) as usize;
            s.view = AskView::Main;
            if ix != s.preset_ix {
                s.preset_ix = ix;
                reset_to_preset(s);
                replan(s);
            }
            AskResult::Changed
        }
        _ => AskResult::None,
    }
}

fn act_confirm(s: &mut AskSheet, id: i32) -> AskResult {
    match id {
        AS_CONFIRM => {
            let Some(own) = preset(s).filter(|q| preset_is_own(q)).map(|q| q.id.clone()) else {
                s.view = AskView::Main;
                return AskResult::Changed;
            };
            my_preset_delete(&s.ai_dir, &own);
            let (mut presets, _, _) = ai_load_or_init(&s.ai_dir);
            crate::vocab_quiz::quiz_presets(&mut presets, s.nb.id.as_str()); // fork: Vocab
            if presets.iter().any(|q| q.id == own) {
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): a preset could not be deleted because the file could not be written (the storage may be full).
                return AskResult::Toast(tr("Could not delete the preset").to_string());
            }
            s.presets = presets;
            s.preset_ix = 0;
            reset_to_preset(s);
            s.view = AskView::Main;
            replan(s);
            AskResult::Changed
        }
        AS_CANCEL => {
            s.view = AskView::Main;
            AskResult::Changed
        }
        _ => AskResult::None,
    }
}

fn act_type(s: &mut AskSheet, id: i32) -> AskResult {
    match id {
        AS_TYPE_SAVE => {
            s.type_save = !s.type_save;
            AskResult::Changed
        }
        AS_CANCEL => type_result(s, KbResult::Cancel),
        _ => AskResult::None,
    }
}

/// The keyboard reopens with its text as it was after a refused Done (a Done key closed it).
fn kb_reopen(s: &mut AskSheet) {
    s.kb.open = true;
    s.kb.pressed_key = -1;
    s.kb.repeat_at = 0;
}

/// What the Type view's keyboard ended with: Done asks Gemini about this page with the words typed (cleaned: one
/// line, at most 1000 characters), and with the toggle on saves them as a preset first; an empty prompt or a
/// month's cap passed is refused with a toast and the keyboard stays. Cancel goes back to the main view.
fn type_result(s: &mut AskSheet, r: KbResult) -> AskResult {
    match r {
        KbResult::Done => {
            let text = clean_instruction(s.kb.text.as_str());
            if text.is_empty() {
                kb_reopen(s);
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the reader tapped Done on the keyboard without typing a prompt to ask Gemini.
                return AskResult::Toast(tr("Type a prompt first").to_string());
            }
            if !type_plan_cap(s, &text).1 {
                kb_reopen(s);
                return AskResult::Toast(cap_text(s));
            }
            if s.job_busy.unwrap_or_else(|| bg_pending(BgKind::AiQuery, s.nb.id.as_str())) {
                // (as the editor refuses a second job: the sheet stays, the typed words with it; nothing is saved)
                kb_reopen(s);
                // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): Ask was tapped while Gemini is still working on an earlier question of this notebook.
                return AskResult::Toast(tr("Gemini is still working on your last question").to_string());
            }
            if s.type_save {
                // (the ask goes on if the preset cannot be saved)
                if let Err(e) = my_preset_save(&s.ai_dir, &preset_name_from(&text), &text) {
                    qlog!("ask: could not save the typed prompt as a preset: %s", e.as_str());
                }
            }
            keyboard_close(&mut s.kb);
            s.open = false;
            AskResult::Ask(AskRequest { nb_id: s.nb.id.as_str().to_string(), at_page_id: s.at_page_id, preset_id: TYPED_ID.to_string(), pages: PagesSel::ThisPage, context: s.context, web: s.web, instruction: text })
        }
        KbResult::Cancel => {
            keyboard_close(&mut s.kb);
            s.type_save = false;
            s.view = AskView::Main;
            AskResult::Changed
        }
        _ => AskResult::None,
    }
}

/// What the keyboard of the save card or the Type view ended with.
fn kb_end(s: &mut AskSheet, r: KbResult) -> AskResult {
    match s.view {
        AskView::Save(box_id) => kb_result(s, r, box_id),
        AskView::Type => type_result(s, r),
        _ => AskResult::None,
    }
}

/// What the save card's keyboard ended with: Done saves the preset (the name as typed, the box's text as its
/// instruction), Cancel goes back to the box's menu.
fn kb_result(s: &mut AskSheet, r: KbResult, box_id: u32) -> AskResult {
    let name = s.kb.text.as_str().to_string();
    match r {
        KbResult::Done => {
            let text = box_of(s, box_id).map(|b| b.text.clone()).unwrap_or_default();
            match my_preset_save(&s.ai_dir, &name, &text) {
                Ok(id) => {
                    keyboard_close(&mut s.kb);
                    s.open = false;
                    let label = my_presets_load(&s.ai_dir).into_iter().find(|q| q.id == id).map_or(name, |q| q.label);
                    // TRANSLATORS: a toast (about 1700 px at 44 px in bold): a new preset was saved; %s is the name the reader gave it.
                    AskResult::CloseWith(cformat!(tr("Saved preset \u{201c}%s\u{201d}"), label.as_str()))
                }
                Err(e) => {
                    // (a Done key closed the keyboard: it opens again with the text as it was, so the name can be fixed)
                    kb_reopen(s);
                    if e == "the name is empty" {
                        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): the reader tapped Done on the keyboard without typing a name for the new preset.
                        return AskResult::Toast(tr("Give the preset a name").to_string());
                    }
                    let mut cs = e.chars();
                    AskResult::Toast(cs.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + cs.as_str()))
                }
            }
        }
        KbResult::Cancel => {
            keyboard_close(&mut s.kb);
            s.view = AskView::BoxMenu(box_id);
            AskResult::Changed
        }
        _ => AskResult::None,
    }
}


// ---- the Book rows (a book only: AskOptions.digest) ---- // fork: Digest

/// What the Book rows show for the notebook: the chapter counts and the three estimates, from the plan file (the
/// child wrote it) and the settings.
fn book_info(s: &AskSheet) -> BookInfo {
    if !s.opts.digest {
        return BookInfo::default();
    }
    let plan = plan_file_load(&s.ai_dir, s.nb.id.as_str());
    let (built, total) = match &plan {
        Some(p) if p.book => (p.chapters.iter().filter(|c| c.2).count() as u32, p.chapters.len() as u32),
        _ => (0, digest_estimate(&s.nb, u32::MAX, &s.settings, &s.ai_dir).0),
    };
    let doc_pages = plan.as_ref().filter(|p| p.book).map_or_else(|| crate::ai_context::document_pages(&s.nb).len() as u32, |p| p.doc_pages);
    let recap_upto = digest_ask_upto(&s.nb, s.at, &s.ai_dir);
    let auto = if !s.settings.digest_auto {
        BookAuto::AllOff
    } else if digest_auto_off(&AiEnv { ai_dir: s.ai_dir.clone(), curl: String::new() }, &s.nb) {
        BookAuto::Off
    } else {
        BookAuto::On
    };
    BookInfo {
        auto,
        built,
        total,
        build_est: digest_estimate(&s.nb, u32::MAX, &s.settings, &s.ai_dir).1,
        recap_est: digest_recap_estimate(&s.settings) + digest_estimate(&s.nb, recap_upto, &s.settings, &s.ai_dir).1,
        split_est: digest_split_estimate(doc_pages, &s.settings),
        recap_upto,
        proposal: plan.is_some_and(|p| p.split_proposed),
    }
}

/// Whether the main view has the Book rows: the notebook is a book.
fn book_shown(s: &AskSheet) -> bool {
    s.view == AskView::Main && s.opts.digest
}

/// How many lines the Book rows take (each a row, or two buttons side by side): 0 when they are not shown.
fn book_lines(s: &AskSheet) -> i32 {
    if !book_shown(s) {
        0
    } else if s.book.proposal {
        5
    } else {
        4
    }
}

/// There are chapters left to build.
fn book_build_on(s: &AskSheet) -> bool {
    s.book.built < s.book.total
}

fn book_build_label(s: &AskSheet) -> String {
    if !book_build_on(s) {
        // TRANSLATORS: the Ask sheet's Book row, grayed once every chapter is built (about 1500 px at 44 px); %d of %d is how many chapters are built of how many the book has.
        return cformat!(tr("Build digest (%d of %d built)"), s.book.built as i32, s.book.total as i32);
    }
    // TRANSLATORS: the Ask sheet's Book row (about 1500 px at 44 px): builds the digest, a short Gemini summary of every chapter not read yet, for the whole book; %d of %d is how many chapters are built of how many the book has, and %s what building the rest costs (like 2¢).
    cformat!(tr("Build digest (%d of %d built \u{b7} ~%s)"), s.book.built as i32, s.book.total as i32, est_money(s.book.build_est).as_str())
}

fn book_split_label(s: &AskSheet) -> String {
    // TRANSLATORS: the Ask sheet's Book row (about 1500 px at 44 px): Gemini looks at every page of the book and proposes where its chapters start; %s is what that costs (like 2¢).
    cformat!(tr("Find chapters with Gemini (~%s)"), est_money(s.book.split_est).as_str())
}

fn book_auto_label(s: &AskSheet) -> &'static str {
    match s.book.auto {
        // TRANSLATORS: the Ask sheet's Book row (about 1500 px at 44 px), a switch: when On, the book's digest is built automatically as the reader turns pages past a chapter.
        BookAuto::On => tr("Auto digest: On"),
        // TRANSLATORS: the Ask sheet's Book row (about 1500 px at 44 px), a switch: Off stops the automatic digest of this book; the manual rows still work.
        BookAuto::Off => tr("Auto digest: Off"),
        // TRANSLATORS: the Ask sheet's Book row (about 1500 px at 44 px), grayed: the automatic digest is switched off for every book in the settings, so this row cannot turn it on.
        BookAuto::AllOff => tr("Auto digest: Off (all books)"),
    }
}

fn book_recap_label() -> &'static str {
    // TRANSLATORS: the Ask sheet's Book row (about 700 px at 44 px, half a line): Gemini writes a short recap of the book so far on a page before this one.
    tr("Where was I?")
}

fn book_outline_label() -> &'static str {
    // TRANSLATORS: the Ask sheet's Book row (about 700 px at 44 px, half a line): makes a page at the start of the book that lists its chapters with their page numbers.
    tr("Chapter outline")
}

fn book_use_label() -> &'static str {
    // TRANSLATORS: the Ask sheet's Book row (about 700 px at 44 px, half a line): takes the chapters Gemini proposed and writes them as named sections (the Index) of the book.
    tr("Use these chapters")
}

fn book_discard_label() -> &'static str {
    // TRANSLATORS: the Ask sheet's Book row (about 700 px at 44 px, half a line): throws away the chapters Gemini proposed.
    tr("Discard")
}

/// A tap on a Book row: the request for the editor to queue, or a toast when this month's budget would not pay
/// for it (the sheet stays then). Outline, Use these chapters and Discard cost nothing.
fn book_tap(s: &mut AskSheet, id: i32) -> AskResult {
    if id == AS_BOOK_AUTO {
        if s.book.auto == BookAuto::AllOff {
            return AskResult::None;
        }
        let off = s.book.auto == BookAuto::On;
        let env = AiEnv { ai_dir: s.ai_dir.clone(), curl: String::new() };
        return match digest_set_auto(&env, &s.nb, !off) {
            Ok(()) => {
                s.book.auto = if off { BookAuto::Off } else { BookAuto::On };
                AskResult::Changed
            }
            // TRANSLATORS: a toast on the Ask sheet's Auto digest row: the book has no plan yet (it is prepared a moment after it is opened), so the switch cannot be saved; try again shortly.
            Err(e) if e == "no plan" => AskResult::Toast(tr("Try again in a moment: the book is still being prepared").to_string()),
            // TRANSLATORS: a toast on the Ask sheet's Auto digest row: the switch could not be written to the book's digest file.
            Err(_) => AskResult::Toast(tr("Could not save the auto digest setting").to_string()),
        };
    }
    let at_page_id = s.at_page_id;
    let (kind, upto, est) = match id {
        AS_BOOK_RECAP => (DigestKind::Recap { at_page_id }, s.book.recap_upto, s.book.recap_est),
        AS_BOOK_OUTLINE => (DigestKind::Outline, 0, 0.0),
        AS_BOOK_BUILD if book_build_on(s) => (DigestKind::All, u32::MAX, s.book.build_est),
        AS_BOOK_SPLIT => (DigestKind::Split { at_page_id }, 0, s.book.split_est),
        AS_BOOK_USE if s.book.proposal => (DigestKind::AcceptSplit, 0, 0.0),
        AS_BOOK_DISCARD if s.book.proposal => (DigestKind::DiscardSplit, 0, 0.0),
        _ => return AskResult::None,
    };
    if est > 0.0 {
        let env = AiEnv { ai_dir: s.ai_dir.clone(), curl: String::new() };
        if !cap_allows(&env, &s.settings, est, s.now) {
            return AskResult::Toast(digest_result_message(&DigestOutcome::Failed("cap".to_string())));
        }
    }
    s.open = false;
    AskResult::Digest(DigestRequest { nb_id: s.nb.id.as_str().to_string(), kind, upto_pdf_page: upto, auto: false })
}

// ---- the words ----

fn money(x: f64) -> String {
    format!("${:.2}", x.max(0.0))
}

fn cap_money(x: f64) -> String {
    if (x - x.round()).abs() < 0.005 {
        format!("${:.0}", x)
    } else {
        money(x)
    }
}

// The run's estimate: cents under a dollar (at least 1), else dollars.
fn est_money(x: f64) -> String {
    if x < 0.995 {
        format!("{}\u{a2}", ((x * 100.0).ceil() as i64).max(1))
    } else {
        money(x)
    }
}

fn section_span(s: &AskSheet) -> (i32, i32) {
    s.opts.section.map_or((0, 0), |(lo, hi)| (lo + 1, hi + 1))
}

fn query_row(s: &AskSheet) -> String {
    // TRANSLATORS: the Ask sheet's first row (about 1500 px at 44 px): %s is the query's name from ai/queries.ini
    // (English, as written there); tapping the row picks the next query.
    cformat!(tr("Query: %s"), preset(s).map_or("", |q| q.label.as_str()))
}

fn pages_row(s: &AskSheet) -> String {
    let (a, b) = section_span(s);
    let what = match s.pages {
        // TRANSLATORS: the Ask sheet's Pages value (about 1000 px at 44 px): the query reads only the page that is open.
        PagesSel::ThisPage => tr("This page").to_string(),
        // TRANSLATORS: the Ask sheet's Pages value (about 1000 px at 44 px): %d is how many pages have marks Gemini
        // has not answered yet.
        PagesSel::NewMarks => cformat!(tr("All pages with new marks (%d)"), s.plan.as_ref().map_or(0, |p| p.targets.len() as i32)),
        // TRANSLATORS: the Ask sheet's Pages value (about 1000 px at 44 px): the pages from %d to %d, the part of the book (up to the next
        // chapter or heading) the open page is in.
        PagesSel::Section => cformat!(tr("This section (pp. %d-%d)"), a, b),
    };
    // TRANSLATORS: the Ask sheet's second row (about 1500 px at 44 px): %s is which pages the query looks at; tapping the row picks the next choice.
    cformat!(tr("Pages: %s"), what.as_str())
}

fn context_row(s: &AskSheet) -> String {
    let (a, b) = section_span(s);
    let what = match s.context {
        // TRANSLATORS: the Ask sheet's Context value (about 1000 px at 44 px): %d is how many pages each side of the asked pages are sent too.
        ContextLevel::Nearby => cformat!(tr("Nearby pages (\u{b1} %d)"), s.settings.nearby_radius as i32),
        // TRANSLATORS: the Ask sheet's Context value (about 1000 px at 44 px): the pages from %d to %d, the part of the book the open page is in, are sent as reading.
        ContextLevel::Section => cformat!(tr("This section (pp. %d-%d)"), a, b),
        // TRANSLATORS: the Ask sheet's Context value (about 1000 px at 44 px): the nearby pages are sent as reading, plus the short digests of the chapters
        // before this one that Gemini wrote earlier, as "what came before".
        ContextLevel::Digest => tr("Nearby pages + book digest").to_string(),
        // TRANSLATORS: the Ask sheet's Context value (about 1000 px at 44 px): the whole book's PDF is sent as reading.
        ContextLevel::WholeBook => tr("Whole book").to_string(),
    };
    // TRANSLATORS: the Ask sheet's third row (about 1500 px at 44 px): %s is what is sent as reading around the asked pages; tapping the row picks the next choice.
    cformat!(tr("Context: %s"), what.as_str())
}

fn web_row(s: &AskSheet) -> String {
    // TRANSLATORS: the Ask sheet's Web value (about 300 px at 44 px): Gemini may search the web for the answer.
    let on = tr("On");
    // TRANSLATORS: the Ask sheet's Web value (about 300 px at 44 px): Gemini answers from the pages and what it knows, with no web search.
    let off = tr("Off");
    // TRANSLATORS: the Ask sheet's fourth row (about 1500 px at 44 px): %s is On or Off, whether Gemini may search the web; tapping the row switches it.
    cformat!(tr("Web: %s"), if s.web { on } else { off })
}

/// The line under the rows: the run's cost against the month's, or why Ask is off; in the other views the
/// words of the view (why Save as preset is off, what the save card read, what the confirmation asks).
fn cost_line(s: &AskSheet) -> String {
    match s.view {
        AskView::Main => main_line(s),
        AskView::BoxMenu(id) => match box_of(s, id) {
            // TRANSLATORS: the Ask sheet's line in a prompt box's menu (about 1500 px at 44 px): Save as preset is off because the box has not been asked yet, so Gemini has not read what was written in it.
            Some(b) if b.text.is_empty() => tr("Ask first to save as a preset").to_string(),
            _ => String::new(),
        },
        AskView::Save(id) => {
            let text = box_of(s, id).map_or(String::new(), |b| b.text.split_whitespace().collect::<Vec<_>>().join(" "));
            // TRANSLATORS: the Ask sheet's line on the save card (about 1500 px at 44 px, up to two lines): %s is the question as Gemini read it from the handwriting in the prompt box.
            cformat!(tr("Gemini read: \u{201c}%s\u{201d}"), text.as_str())
        }
        // TRANSLATORS: the Ask sheet's line asking whether to delete a preset the reader saved (about 1500 px at 44 px): %s is the preset's name.
        AskView::ConfirmDelete => cformat!(tr("Delete the preset \u{201c}%s\u{201d}?"), preset(s).map_or("", |q| q.label.as_str())),
        AskView::Queries(page) => {
            let n = s.presets.len();
            if queries_paged(n) {
                // TRANSLATORS: the Ask sheet's line on the query list (about 1500 px at 44 px): %d is the page shown, then %d how many pages the list has.
                cformat!(tr("Page %d of %d"), page as i32 + 1, queries_pages(n) as i32)
            } else {
                String::new()
            }
        }
        AskView::Type => {
            if s.type_over_cap {
                cap_text(s)
            } else {
                cost_text(s, s.type_est)
            }
        }
    }
}

/// "~2¢ · $1.42 of $8 this month".
fn cost_text(s: &AskSheet, est: f64) -> String {
    // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): what this question will cost, about (%s, like 2¢),
    // then what this month has cost so far (%s, like $1.42) of the month's budget (%s, like $8).
    cformat!(tr("~%s \u{b7} %s of %s this month"), est_money(est).as_str(), money(s.spend).as_str(), cap_money(s.settings.monthly_cap).as_str())
}

fn main_line(s: &AskSheet) -> String {
    match gate(s) {
        // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): the Handwritten prompt query is chosen but no prompt box on the pages it would read is waiting to be asked.
        Gate::NoPromptBox => tr("No prompt box on this page").to_string(),
        // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): Ask is off because every page with marks was already answered.
        Gate::NoNewMarks => tr("No new marks to explain").to_string(),
        Gate::OverCap => cap_text(s),
        Gate::Open => {
            let cost = cost_text(s, s.plan.as_ref().map_or(0.0, |p| p.est_cost));
            if is_handwritten(s) {
                let n = new_boxes(s);
                // TRANSLATORS: the first line of the Ask sheet's line for the Handwritten prompt query (about 1500 px at 44 px): %d is how many prompt boxes, drawn on the pages it reads, have not been asked yet.
                format!("{}\n{}", cformat!(ng_("%d handwritten prompt on this page", "%d handwritten prompts on this page", n as i64), n as i32), cost)
            } else {
                cost
            }
        }
    }
}

// ---- open, layout, draw ----

fn row_h(s: &AskSheet) -> i32 {
    // (rows at least 9 mm: a finger's target)
    ui_px(130.0).max(mm_to_px(9.0, s.dpi).round() as i32)
}

/// Opens the sheet for `nb`, asked from page `at` (an index): reads the queries and settings (writing the
/// defaults when the files are not there), the answer state and the month's spend.
pub fn ask_sheet_open(s: &mut AskSheet, a: &App, nb: &NotebookInfo, at: i32) {
    ask_sheet_setup(s, &ai_env(), nb, at, wall_time(), a.dpi);
    ask_sheet_layout(s, a.w, a.h);
}

/// `ask_sheet_open` on the menu of prompt box `box_id` (a tap on a box): the main view if the notebook has no
/// such box.
pub fn ask_sheet_open_box(s: &mut AskSheet, a: &App, nb: &NotebookInfo, at: i32, box_id: u32) {
    ask_sheet_setup_box(s, &ai_env(), nb, at, wall_time(), a.dpi, box_id);
    ask_sheet_layout(s, a.w, a.h);
}

/// `ask_sheet_open` with its inputs given (the environment, the time, the screen's dpi), and no layout: what
/// the tests call.
pub fn ask_sheet_setup(s: &mut AskSheet, env: &AiEnv, nb: &NotebookInfo, at: i32, now: i64, dpi: f32) {
    ask_sheet_setup_box(s, env, nb, at, now, dpi, 0);
}

/// `ask_sheet_open_box` with its inputs given, and no layout. Where the page `at` has a prompt box not yet asked,
/// the Handwritten query is the one chosen.
pub fn ask_sheet_setup_box(s: &mut AskSheet, env: &AiEnv, nb: &NotebookInfo, at: i32, now: i64, dpi: f32, box_id: u32) {
    let (mut presets, settings, warns) = ai_load_or_init(&env.ai_dir);
    crate::vocab_quiz::quiz_presets(&mut presets, nb.id.as_str()); // fork: Vocab — Grade quiz in a quiz notebook only
    for w in &warns {
        qlog!("ask: %s", w.as_str());
    }
    let at = at.clamp(0, (nb.npages() - 1).max(0));
    let answers = answers_load(&env.ai_dir, nb.id.as_str());
    let at_page_id = nb.page_ids.get(at as usize).copied().unwrap_or(0);
    let new_box_here = prompts_live(&answers.prompts, &nb.page_ids).iter().any(|b| b.page_id == at_page_id && !b.asked);
    let view = if answers.prompts.boxes.iter().any(|b| b.id == box_id) { AskView::BoxMenu(box_id) } else { AskView::Main };
    *s = AskSheet {
        open: !presets.is_empty(),
        view,
        at,
        at_page_id,
        opts: ask_options(nb, at, &answers, settings.digest_min_pages),
        nb: nb.clone(),
        now,
        spend: month_spend(env, now),
        ai_dir: env.ai_dir.clone(),
        presets,
        settings,
        answers,
        dpi,
        ..AskSheet::default()
    };
    if new_box_here {
        choose_query(s, HANDWRITTEN_ID);
    }
    reset_to_preset(s);
    replan(s);
    s.book = book_info(s);
}

pub fn ask_sheet_close(s: &mut AskSheet) {
    s.open = false;
    s.has_pressed = false;
    s.box_mode = false;
    keyboard_close(&mut s.kb);
}

/// What each view has: its rows, whether it has the Cancel / Ask buttons.
fn view_parts(s: &AskSheet) -> (i32, bool) {
    match s.view {
        AskView::Main => (6, true),
        AskView::BoxMenu(_) => (3, true),
        AskView::Save(_) => (0, false),
        AskView::ConfirmDelete => (0, true),
        AskView::Type => (1, false),
        AskView::Queries(page) => (queries_on_page(s, page).len() as i32 + i32::from(queries_paged(s.presets.len())), true), // fork: Ask
    }
}

/// The Delete button at the right end of the Query row (an own preset chosen).
fn delete_rect(row: Rect, gap: i32) -> Rect {
    let w = ui_px(300.0).min(row.w / 3);
    let h = row.h - gap;
    Rect::new(row.x + row.w - w - gap / 2, row.y + (row.h - h) / 2, w, h)
}

/// The card on an `aw x ah` screen, and where each control is.
pub fn ask_sheet_layout(s: &mut AskSheet, aw: i32, ah: i32) {
    hits_clear(&mut s.hits);
    s.row_rs.clear();
    if !s.open {
        s.rect = RECT_EMPTY;
        s.card = RECT_EMPTY;
        return;
    }
    let (rh, gap) = (row_h(s), ui_px(20.0));
    let line_h = ui_px(110.0);
    let (nrows, buttons) = view_parts(s);
    let nrows = nrows + book_lines(s); // fork: Digest
    let body = nrows * (rh + gap) + line_h + gap + if buttons { rh } else { 0 } + gap;
    let frame = ui_sheet_inner(Rect::new(0, 0, 1000, 10000), true);
    let mut card = crate::library::sheet_rect(aw, ah, body + 10000 - frame.h);
    let mut kb_area = RECT_EMPTY;
    if let (AskView::Save(_) | AskView::Type, true) = (s.view, s.kb.open) {
        // the card at the top, the keyboard docked right under it (where there is room the card stays clear of the clock)
        let screen = Rect::new(0, 0, aw, ah);
        let kb_h = keyboard_area(&s.kb, screen).h;
        card.y = ui_px(70.0).min((ah - kb_h - ui_px(20.0) - gap - card.h).max(0));
        keyboard_set_dock(&mut s.kb, card.y + card.h + gap);
        s.kb.area = keyboard_area(&s.kb, screen);
        kb_area = s.kb.area;
    }
    let inner = ui_sheet_inner(card, true);
    let mut y = inner.y;
    let ids: Vec<i32> = match s.view {
        AskView::Main => vec![AS_QUERY, AS_PAGES, AS_CONTEXT, AS_WEB, AS_BOX, AS_TYPE],
        AskView::Type => vec![AS_TYPE_SAVE],
        AskView::BoxMenu(_) => vec![AS_MENU_ASK, AS_MENU_SAVE, AS_MENU_DELETE],
        AskView::Queries(page) => queries_on_page(s, page).map(|i| AS_PICK_BASE + i as i32).chain(queries_paged(s.presets.len()).then_some(AS_PICK_MORE)).collect(), // fork: Ask
        _ => Vec::new(),
    };
    let save_ok = matches!(s.view, AskView::BoxMenu(id) if box_of(s, id).is_some_and(|b| !b.text.is_empty()));
    for id in ids {
        let r = Rect::new(inner.x, y, inner.w, rh);
        s.row_rs.push((id, r));
        if id != AS_MENU_SAVE || save_ok {
            hits_add(&mut s.hits, r, id, 0);
        }
        if id == AS_QUERY && preset(s).is_some_and(preset_is_own) {
            // (after the row: the topmost hit wins where the button is)
            hits_add(&mut s.hits, delete_rect(r, gap), AS_DELETE, 0);
        }
        y += rh + gap;
    }
    // The Book rows under the main ones (a book only): two buttons on a line, or one row.
    if book_shown(s) {
        let half = (inner.w - gap) / 2;
        let line = |s: &mut AskSheet, y: &mut i32, ids: &[(i32, bool)]| {
            let two = ids.len() == 2;
            for (k, &(id, on)) in ids.iter().enumerate() {
                let w = if two { half } else { inner.w };
                let x = if k == 0 { inner.x } else { inner.x + inner.w - w };
                let r = Rect::new(x, *y, w, rh);
                s.row_rs.push((id, r));
                if on {
                    hits_add(&mut s.hits, r, id, 0);
                }
            }
            *y += rh + gap;
        };
        line(s, &mut y, &[(AS_BOOK_RECAP, true), (AS_BOOK_OUTLINE, true)]);
        let build_on = book_build_on(s);
        line(s, &mut y, &[(AS_BOOK_BUILD, build_on)]);
        line(s, &mut y, &[(AS_BOOK_SPLIT, true)]);
        line(s, &mut y, &[(AS_BOOK_AUTO, s.book.auto != BookAuto::AllOff)]);
        if s.book.proposal {
            line(s, &mut y, &[(AS_BOOK_USE, true), (AS_BOOK_DISCARD, true)]);
        }
    }
    s.line_r = Rect::new(inner.x, y, inner.w, line_h);
    y += line_h + gap;
    let bw = (inner.w - gap) / 2;
    s.left_r = Rect::new(inner.x, y, bw, rh);
    s.right_r = Rect::new(inner.x + inner.w - bw, y, bw, rh);
    if buttons {
        hits_add(&mut s.hits, s.left_r, AS_CANCEL, 0);
        match s.view {
            AskView::Main if gate(s) == Gate::Open => hits_add(&mut s.hits, s.right_r, AS_ASK, 0),
            AskView::ConfirmDelete => hits_add(&mut s.hits, s.right_r, AS_CONFIRM, 0),
            _ => {}
        }
    }
    s.card = card;
    s.rect = if rect_is_empty(kb_area) { card } else { rect_union(card, kb_area) };
}

fn hit_rect(s: &AskSheet, id: i32) -> Option<Rect> {
    s.hits.h.iter().find(|h| h.id == id).map(|h| h.r)
}

/// The title of the card.
fn view_title(s: &AskSheet) -> &'static str {
    match s.view {
        // TRANSLATORS: the Ask sheet's title (about 1600 px at 64 px in bold): ask Gemini, Google's AI, about the pages.
        AskView::Main => tr("Ask Gemini"),
        // TRANSLATORS: the title of a prompt box's menu (about 1600 px at 64 px in bold): the box drawn on a page to ask Gemini about what is in it.
        AskView::BoxMenu(_) => tr("Prompt box"),
        AskView::Save(_) => menu_save_label(),
        AskView::ConfirmDelete => delete_label(),
        AskView::Type => type_label(),
        // TRANSLATORS: the title of the Ask sheet's list of queries (about 1600 px at 64 px in bold): the reader picks which query to ask Gemini.
        AskView::Queries(_) => tr("Choose a query"),
    }
}

fn menu_save_label() -> &'static str {
    // TRANSLATORS: a row of a prompt box's menu, and the title of the card that follows (about 1500 px at 44 px; about 1600 px at 64 px in bold there): saves what was written in the box as a preset, a named question the reader can ask again from the Query row.
    tr("Save as preset")
}

fn type_label() -> &'static str {
    // TRANSLATORS: the Ask sheet's sixth row (about 1500 px at 44 px), and the title of the card that follows (about 1600 px at 64 px in bold): the reader types a question on the keyboard and Gemini is asked about this page with it.
    tr("Type a prompt")
}

fn delete_label() -> &'static str {
    // TRANSLATORS: the button that deletes the reader's own preset (about 300 px at 44 px), and the title of the card that asks to confirm it (about 1600 px at 64 px in bold).
    tr("Delete")
}

/// Draws the card; returns it (RECT_EMPTY while closed), and with the save card's keyboard the card and the
/// keyboard together.
pub fn ask_sheet_draw(s: &mut AskSheet, a: &mut App, _r: Rect) -> Rect {
    ask_sheet_layout(s, a.w, a.h);
    if !s.open {
        return RECT_EMPTY;
    }
    let line = cost_line(s);
    let card = s.card;
    let title = view_title(s);
    let rows: Vec<(i32, IconKind, String, ButtonStyle)> = match s.view {
        AskView::Main => {
            // TRANSLATORS: the Ask sheet's fifth row (about 1500 px at 44 px): tapping it closes the sheet and lets the reader draw a dashed box on the page; Gemini is later asked about what is written in it.
            let draw_box = tr("Draw a prompt box").to_string();
            let mut rows = vec![
                (AS_QUERY, IconKind::Next, query_row(s), ButtonStyle::Plain),
                (AS_PAGES, IconKind::Next, pages_row(s), ButtonStyle::Plain),
                (AS_CONTEXT, IconKind::Next, context_row(s), ButtonStyle::Plain),
                (AS_WEB, IconKind::Search, web_row(s), ButtonStyle::Plain),
                (AS_BOX, IconKind::Plus, draw_box, ButtonStyle::Plain),
                (AS_TYPE, IconKind::Rename, type_label().to_string(), ButtonStyle::Plain),
            ];
            if book_shown(s) {
                // fork: Digest
                rows.push((AS_BOOK_RECAP, IconKind::Prev, book_recap_label().to_string(), ButtonStyle::Plain));
                rows.push((AS_BOOK_OUTLINE, IconKind::Notebook, book_outline_label().to_string(), ButtonStyle::Plain));
                rows.push((AS_BOOK_BUILD, IconKind::Down, book_build_label(s), if book_build_on(s) { ButtonStyle::Plain } else { ButtonStyle::Disabled }));
                rows.push((AS_BOOK_SPLIT, IconKind::Search, book_split_label(s), ButtonStyle::Plain));
                rows.push((AS_BOOK_AUTO, IconKind::Tune, book_auto_label(s).to_string(), if s.book.auto == BookAuto::AllOff { ButtonStyle::Disabled } else { ButtonStyle::Plain }));
                if s.book.proposal {
                    rows.push((AS_BOOK_USE, IconKind::Check, book_use_label().to_string(), ButtonStyle::Plain));
                    rows.push((AS_BOOK_DISCARD, IconKind::Close, book_discard_label().to_string(), ButtonStyle::Plain));
                }
            }
            rows
        }
        AskView::Type => {
            // TRANSLATORS: the Type a prompt card's toggle row (about 1500 px at 44 px): when On, the words typed are also kept as a preset of the reader's own, a named question to ask again from the Query row.
            let label = if s.type_save { tr("Also save as a preset: On") } else { tr("Also save as a preset: Off") };
            vec![(AS_TYPE_SAVE, if s.type_save { IconKind::Check } else { IconKind::None }, label.to_string(), ButtonStyle::Plain)]
        }
        AskView::Queries(page) => {
            // fork: Ask
            let mut rows: Vec<_> = queries_on_page(s, page)
                .map(|i| (AS_PICK_BASE + i as i32, if i == s.preset_ix { IconKind::Check } else { IconKind::None }, s.presets[i].label.clone(), ButtonStyle::Plain))
                .collect();
            if queries_paged(s.presets.len()) {
                // TRANSLATORS: the last row of the Ask sheet's list of queries (about 1500 px at 44 px): shows the next queries of the list; after the last ones it goes back to the first.
                rows.push((AS_PICK_MORE, IconKind::Down, tr("More queries").to_string(), ButtonStyle::Plain));
            }
            rows
        }
        AskView::BoxMenu(id) => {
            let b = box_of(s, id);
            let asked = b.is_some_and(|b| b.asked);
            let save_style = if b.is_some_and(|b| !b.text.is_empty()) { ButtonStyle::Plain } else { ButtonStyle::Disabled };
            vec![
                (AS_MENU_ASK, IconKind::Check, menu_ask_label(asked).to_string(), ButtonStyle::Plain),
                (AS_MENU_SAVE, IconKind::Plus, menu_save_label().to_string(), save_style),
                // TRANSLATORS: a row of a prompt box's menu (about 1500 px at 44 px): deletes the box from the page.
                (AS_MENU_DELETE, IconKind::Trash, tr("Delete box").to_string(), ButtonStyle::Plain),
            ]
        }
        _ => Vec::new(),
    };
    let (lr, rr) = (s.left_r, s.right_r);
    let ask_on = gate(s) == Gate::Open;
    let own_delete = hit_rect(s, AS_DELETE);
    let draw_kb = matches!(s.view, AskView::Save(_) | AskView::Type) && s.kb.open;
    let c = &mut a.screen;
    ui_sheet(c, card, title);
    for (id, icon, label, style) in &rows {
        let Some(&(_, r)) = s.row_rs.iter().find(|(i, _)| i == id) else { continue };
        // (the Delete button takes the Query row's right end: the row's words keep clear of it)
        let r = match own_delete {
            Some(d) if *id == AS_QUERY => Rect { w: d.x - r.x - ui_px(10.0), ..r },
            _ => r,
        };
        let mut row = Row::new(*icon, label);
        row.style = *style;
        if matches!(s.view, AskView::Queries(_)) && *icon == IconKind::None {
            // fork: Ask. (an empty icon slot, so every query's words start at the same x as the checked one's)
            crate::ui::ui_row_app_icon(c, r, &row.named(), &crate::appicon::AppIcon::glyph(IconKind::None));
        } else {
            ui_row(c, r, &row.named());
        }
    }
    if let Some(d) = own_delete {
        ui_button(c, d, IconKind::Trash, delete_label(), ButtonStyle::Plain);
    }
    let lines: Vec<&str> = line.split('\n').collect();
    if lines.len() == 2 {
        let h = s.line_r.h / 2;
        for (i, l) in lines.iter().enumerate() {
            ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), Rect::new(s.line_r.x, s.line_r.y + i as i32 * h, s.line_r.w, h), l, 1, true, 0);
        }
    } else {
        ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), s.line_r, &line, 2, true, 0);
    }
    match s.view {
        AskView::Main => {
            // TRANSLATORS: the Ask sheet's buttons (about 740 px at 44 px each): close the sheet, or ask Gemini.
            ui_button(c, lr, IconKind::Close, tr("Cancel"), ButtonStyle::Plain);
            // TRANSLATORS: (see "Cancel" above) asks Gemini the question the rows describe.
            ui_button(c, rr, IconKind::Check, tr("Ask"), if ask_on { ButtonStyle::Primary } else { ButtonStyle::Disabled });
        }
        AskView::BoxMenu(_) | AskView::Queries(_) => ui_button(c, lr, IconKind::Close, tr("Cancel"), ButtonStyle::Plain),
        AskView::ConfirmDelete => {
            ui_button(c, lr, IconKind::Close, tr("Cancel"), ButtonStyle::Plain);
            ui_button(c, rr, IconKind::Trash, delete_label(), ButtonStyle::Primary);
        }
        AskView::Save(_) | AskView::Type => {}
    }
    if draw_kb {
        let screen = Rect { x: 0, y: 0, w: a.w, h: a.h };
        keyboard_draw(&mut s.kb, &mut a.screen, screen);
        a.toast_floor = s.kb.area.y;
        return rect_union(card, s.kb.area);
    }
    card
}

fn menu_ask_label(asked: bool) -> &'static str {
    if asked {
        // TRANSLATORS: a row of a prompt box's menu (about 1500 px at 44 px) for a box that was already asked: asks Gemini about it once more.
        tr("Ask again")
    } else {
        // TRANSLATORS: a row of a prompt box's menu (about 1500 px at 44 px) for a box not asked yet: asks Gemini about it.
        tr("Ask")
    }
}

// ---- input ----

/// A contact on the screen while the sheet is up: its controls on a tap, a tap outside the card closes it.
/// `dirty`: what it drew, which the caller refreshes (Ui).
pub fn ask_sheet_pointer(s: &mut AskSheet, a: &mut App, ev: &InEvent, dirty: &mut Rect) -> AskResult {
    *dirty = RECT_EMPTY;
    let ph = app_pointer_phase(ev);
    if !s.open || ph < 0 {
        return AskResult::None;
    }
    // the save card's keyboard: its keys, and whatever began on one (as the Zotero sheet's search keyboard)
    if matches!(s.view, AskView::Save(_) | AskView::Type) && s.kb.open && !s.has_pressed && (s.kb.pressed_key >= 0 || s.kb.field_drag || a.kb_inject.is_some() || rect_contains(s.kb.area, ev.x as i32, ev.y as i32)) {
        let mut kb = std::mem::take(&mut s.kb);
        let (r, key_d) = app_keyboard_pointer_split(a, &mut kb, ph, ev);
        s.kb = kb;
        return match r {
            KbResult::Done | KbResult::Cancel => kb_end(s, r),
            _ => {
                app_invalidate(a, key_d, RefreshMode::Fast);
                AskResult::None
            }
        };
    }
    if ph == 0 {
        press_begin(&mut s.press, ev.x, ev.y, ev.t_ms);
        let h = hits_find(&s.hits, ev.x, ev.y).copied();
        s.has_pressed = true;
        match h {
            Some(h) => {
                s.pressed = h;
                app_press_feedback(a, h.r);
            }
            None if !rect_contains(s.card, ev.x as i32, ev.y as i32) => s.pressed = Hit { id: -1, arg: 0, r: RECT_EMPTY },
            None => s.has_pressed = false,
        }
        return AskResult::None;
    }
    if !s.has_pressed {
        return AskResult::None;
    }
    press_move(&mut s.press, ev.x, ev.y);
    if ph == 1 {
        return AskResult::None;
    }
    s.has_pressed = false;
    let h = s.pressed;
    if h.id == -1 {
        if !touch_cancelled(ev) && !s.press.moved {
            s.open = false;
            return AskResult::Close;
        }
        return AskResult::None;
    }
    canvas_invert(&mut a.screen, h.r);
    *dirty = h.r;
    if touch_cancelled(ev) || !press_is_tap(&s.press, h.r) {
        return AskResult::None;
    }
    act(s, h.id)
}

/// The save card's keyboard on a tick of the editor's loop: a held delete repeats, and a pause in typing gets
/// the keys their clean refresh (as the Zotero sheet's). True when the text changed, which the sheet draws.
pub fn ask_sheet_tick(s: &mut AskSheet, a: &mut App, now: u32) -> bool {
    if !s.open || !s.kb.open {
        return false;
    }
    let mut kb = std::mem::take(&mut s.kb);
    let r = app_keyboard_tick(a, &mut kb, now);
    s.kb = kb;
    r == KbResult::Changed
}

/// Drives the sheet without a pointer (the headless runner, tests): `query`, `pages`, `context` and `web`
/// cycle their row, or with a value set it (the query's id, `this-page`/`new-marks`/`section`,
/// `nearby`/`section`/`whole-book`, `on`/`off`) when that choice can work; `ask` and `cancel` press the buttons.
/// `box`, `delete` (the own preset's), `menu.ask`, `menu.save`, `menu.delete` and `confirm` press the other
/// views' controls (each only in its own view). On the save card `kb.text` sets what the keyboard holds, and
/// `kb.done` and `kb.cancel` press the keyboard's Done and Cancel.
pub fn ask_sheet_control(s: &mut AskSheet, _a: &App, key: &str, value: &str) -> AskResult {
    ask_sheet_set(s, key, value)
}

/// `ask_sheet_control` without the App (what the tests call).
pub fn ask_sheet_set(s: &mut AskSheet, key: &str, value: &str) -> AskResult {
    if !s.open {
        return AskResult::None;
    }
    if s.view == AskView::Type && key == "type.save" {
        match value.trim() {
            "" => s.type_save = !s.type_save,
            "on" => s.type_save = true,
            "off" => s.type_save = false,
            _ => return AskResult::None,
        }
        return AskResult::Changed;
    }
    if matches!(s.view, AskView::Save(_) | AskView::Type) {
        return match key {
            "kb.text" if s.kb.open => {
                s.kb.text.set_bytes(value.as_bytes());
                s.kb.caret = s.kb.text.len();
                s.kb.anchor = s.kb.caret;
                AskResult::Changed
            }
            "kb.done" if s.kb.open => {
                // (as the Done key: it closes the keyboard before the sheet hears of it)
                s.kb.open = false;
                kb_end(s, KbResult::Done)
            }
            "kb.cancel" | "cancel" | "close" => kb_end(s, KbResult::Cancel),
            _ => AskResult::None,
        };
    }
    if s.view != AskView::Main {
        // (the other views take their buttons by name: act ignores a control the view has not)
        let id = if key == "close" { Some(AS_CANCEL) } else { pick_id(key).or_else(|| AS_NAMES.iter().find(|(_, n)| *n == key).map(|(i, _)| *i)) };
        return id.map_or(AskResult::None, |id| act(s, id));
    }
    let value = value.trim();
    let changed = match (key, value) {
        // (the set key keeps cycling; only a tap opens the list)
        ("query", "") => cycle_query(s),
        ("pages", "") => return act(s, AS_PAGES),
        ("context", "") => return act(s, AS_CONTEXT),
        ("web", "") => return act(s, AS_WEB),
        ("ask", _) => return act(s, AS_ASK),
        ("box", _) => return act(s, AS_BOX),
        ("type", _) => return act(s, AS_TYPE),
        ("delete", _) => return act(s, AS_DELETE),
        (k, _) if k.starts_with("book.") => return AS_NAMES.iter().find(|(_, n)| *n == k).map_or(AskResult::None, |(i, _)| act(s, *i)), // fork: Digest
        ("cancel", _) | ("close", _) => return act(s, AS_CANCEL),
        ("query", id) => choose_query(s, id),
        ("pages", v) => match PAGES_ORDER.iter().find(|&&p| pages_name(p) == v) {
            Some(&p) if pages_ok(s, p) => {
                s.pages = p;
                true
            }
            _ => false,
        },
        ("context", v) => match CONTEXT_ORDER.iter().find(|&&c| context_name(c) == v) {
            Some(&c) if context_ok(s, c) => {
                s.context = c;
                true
            }
            _ => false,
        },
        ("web", v) if v == "on" || v == "off" => {
            s.web = v == "on";
            true
        }
        _ => false,
    };
    if !changed {
        return AskResult::None;
    }
    replan(s);
    AskResult::Changed
}

/// Leaves the sheet one query, the one with this id (the tests' way to reach the one-query case: the built-in
/// Handwritten and Vocab queries are always there). False if there is no such query. // fork: Ask
#[cfg(feature = "sim")]
pub fn ask_sheet_keep_only(s: &mut AskSheet, id: &str) -> bool {
    let Some(q) = s.presets.iter().find(|q| q.id == id).cloned() else { return false };
    s.presets = vec![q];
    s.preset_ix = 0;
    true
}

/// The id of a query list control by name: `queries.more`, or `queries.N` for the preset at index N. // fork: Ask
fn pick_id(name: &str) -> Option<i32> {
    let k = name.strip_prefix("queries.")?;
    if k == "more" {
        return Some(AS_PICK_MORE);
    }
    k.parse::<u32>().ok().map(|i| AS_PICK_BASE + i as i32)
}

/// The centre of a named control as last laid out (`tap panel ask.NAME`; on the save card also the keyboard's keys, `ask.kb.KEY`); None while closed, for a control the
/// view has not, or for a button that is off (a disabled Ask has no hit, as a human tap finds nothing).
pub fn ask_sheet_control_point(s: &AskSheet, name: &str) -> Option<(f32, f32)> {
    if !s.open {
        return None;
    }
    // the save card's keyboard keys: `kb.done`, `kb.del`, `kb.cancel`, or a character (`kb.a`)
    if let Some(k) = name.strip_prefix("kb.") {
        let code = match k {
            "done" => KB_KEY_DONE,
            "del" => KB_KEY_BKSP,
            "cancel" => KB_KEY_CANCEL,
            c if c.chars().count() == 1 => c.chars().next()? as u32,
            _ => return None,
        };
        let mut r = RECT_EMPTY;
        return (s.kb.open && keyboard_key_rect(&s.kb, code, &mut r)).then(|| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32));
    }
    let id = match pick_id(name) {
        Some(id) => id,
        None => AS_NAMES.iter().find(|(_, n)| *n == name)?.0,
    };
    hit_rect(s, id).map(|r| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32))
}

/// The sheet's probes (`editor.ask.KEY`): `state` (closed|open), `view` (main|box-menu|save|confirm|type|queries), `query`
/// (its id), `query.label`, `pages`, `context`, `web` (on|off), `ask` (enabled|disabled), `line` (the cost line,
/// or the view's words), `menu.ask` (the menu's first row: Ask or Ask again), `menu.save` (enabled|disabled), and
/// the save card's keyboard: `kb.title`, `kb.text`; in the query list `queries.page` (the page shown, from 0); and in the
/// Book section `book.auto` (on|off|all-off) and `rows.auto` (the Auto digest row's label). None for an unknown key, or any but `state` while closed.
pub fn ask_sheet_probe(s: &AskSheet, key: &str) -> Option<String> {
    if key == "state" {
        return Some(if s.open { "open" } else { "closed" }.to_string());
    }
    if !s.open {
        return None;
    }
    match key {
        "view" => Some(
            match s.view {
                AskView::Main => "main",
                AskView::BoxMenu(_) => "box-menu",
                AskView::Save(_) => "save",
                AskView::ConfirmDelete => "confirm",
                AskView::Type => "type",
                AskView::Queries(_) => "queries",
            }
            .to_string(),
        ),
        "queries.page" => match s.view {
            AskView::Queries(p) => Some(p.to_string()),
            _ => None,
        },
        "menu.ask" => match s.view {
            AskView::BoxMenu(id) => Some(menu_ask_label(box_of(s, id).is_some_and(|b| b.asked)).to_string()),
            _ => None,
        },
        "menu.save" => match s.view {
            AskView::BoxMenu(id) => Some(if box_of(s, id).is_some_and(|b| !b.text.is_empty()) { "enabled" } else { "disabled" }.to_string()),
            _ => None,
        },
        "type.save" if s.view == AskView::Type => Some(if s.type_save { "on" } else { "off" }.to_string()),
        "kb.title" if s.kb.open => Some(s.kb.title.as_str().to_string()),
        "kb.text" if s.kb.open => Some(s.kb.text.as_str().to_string()),
        "query" => Some(preset(s).map_or(String::new(), |q| q.id.clone())),
        "query.label" => Some(preset(s).map_or(String::new(), |q| q.label.clone())),
        "pages" => Some(pages_name(s.pages).to_string()),
        "context" => Some(context_name(s.context).to_string()),
        "web" => Some(if s.web { "on" } else { "off" }.to_string()),
        "ask" => Some(if gate(s) == Gate::Open { "enabled" } else { "disabled" }.to_string()),
        "line" => Some(cost_line(s)),
        "rows.pages" => Some(pages_row(s)),
        "rows.context" => Some(context_row(s)),
        // the Book rows (books only): `book` (shown|hidden), `rows.build`, `rows.split`, `book.proposal` (yes|no) // fork: Digest
        "book" => Some(if book_shown(s) { "shown" } else { "hidden" }.to_string()),
        "rows.build" if book_shown(s) => Some(book_build_label(s)),
        "rows.split" if book_shown(s) => Some(book_split_label(s)),
        "rows.auto" if book_shown(s) => Some(book_auto_label(s).to_string()),
        "book.auto" if book_shown(s) => Some(match s.book.auto { BookAuto::On => "on", BookAuto::Off => "off", BookAuto::AllOff => "all-off" }.to_string()),
        "book.proposal" if book_shown(s) => Some(if s.book.proposal { "yes" } else { "no" }.to_string()),
        _ => None,
    }
}

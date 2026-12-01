//! The Ask sheet (fork: Ask): one static card the editor's `?` panel button opens. Rows for the query, the
//! pages it looks at, the context sent with them and the web, a line with the cost, and Cancel / Ask. A tap on
//! a row cycles its value; choosing another query resets the other rows to that query's own. Choices that
//! cannot work are skipped (Section without an outline, Whole book without the PDF, New marks for a query
//! that makes one page). Like the Zotero sheet it draws itself, takes the taps and says what was asked
//! (`AskResult`); the editor queues the job.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, section 2.

use crate::ai_answers::{answers_load, NotebookAnswers};
use crate::ai_context::{ask_options, plan_ask, AskOptions, AskPlan};
use crate::ai_job::{ai_env, cap_allows, month_spend, AiEnv, AskRequest};
use crate::ai_presets::{ai_load_or_init, AiSettings, ContextLevel, OutputKind, PagesSel, Preset};
use crate::prelude::*;
use std::path::PathBuf;

const AS_QUERY: i32 = 1;
const AS_PAGES: i32 = 2;
const AS_CONTEXT: i32 = 3;
const AS_WEB: i32 = 4;
const AS_CANCEL: i32 = 5;
const AS_ASK: i32 = 6;

/// The sheet's controls by the names scripts and tests tap (`tap panel ask.query`).
const AS_NAMES: [(i32, &str); 6] = [(AS_QUERY, "query"), (AS_PAGES, "pages"), (AS_CONTEXT, "context"), (AS_WEB, "web"), (AS_CANCEL, "cancel"), (AS_ASK, "ask")];

/// What a tap on the sheet asks the editor to do.
#[derive(Debug, Clone, PartialEq)]
pub enum AskResult {
    None,
    /// a row changed: the sheet was drawn again
    Changed,
    Close,
    Ask(AskRequest),
}

/// Why Ask is not on offer, if it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Open,
    NoNewMarks,
    OverCap,
}

pub struct AskSheet {
    pub open: bool,
    nb: NotebookInfo,
    at: i32,
    at_page_id: u32,
    ai_dir: PathBuf,
    presets: Vec<Preset>,
    settings: AiSettings,
    answers: NotebookAnswers,
    opts: AskOptions,
    preset_ix: usize,
    pages: PagesSel,
    context: ContextLevel,
    web: bool,
    plan: Option<AskPlan>,
    over_cap: bool,
    spend: f64,
    now: i64,
    dpi: f32,
    pub rect: Rect,
    hits: HitList,
    press: Press,
    pressed: Hit,
    has_pressed: bool,
}

impl Default for AskSheet {
    fn default() -> Self {
        AskSheet {
            open: false,
            nb: NotebookInfo::default(),
            at: 0,
            at_page_id: 0,
            ai_dir: PathBuf::new(),
            presets: Vec::new(),
            settings: AiSettings::default(),
            answers: NotebookAnswers::default(),
            opts: AskOptions { section: None, whole_book: false },
            preset_ix: 0,
            pages: PagesSel::ThisPage,
            context: ContextLevel::Nearby,
            web: false,
            plan: None,
            over_cap: false,
            spend: 0.0,
            now: 0,
            dpi: 300.0,
            rect: RECT_EMPTY,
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
        PagesSel::NewMarks => preset(s).is_some_and(|q| q.output == OutputKind::Marks),
        PagesSel::Section => s.opts.section.is_some(),
    }
}

fn context_ok(s: &AskSheet, c: ContextLevel) -> bool {
    match c {
        ContextLevel::Nearby => true,
        ContextLevel::Section => s.opts.section.is_some(),
        ContextLevel::WholeBook => s.opts.whole_book,
    }
}

const PAGES_ORDER: [PagesSel; 3] = [PagesSel::ThisPage, PagesSel::NewMarks, PagesSel::Section];
const CONTEXT_ORDER: [ContextLevel; 3] = [ContextLevel::Nearby, ContextLevel::Section, ContextLevel::WholeBook];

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

fn replan(s: &mut AskSheet) {
    s.plan = preset(s).map(|q| plan_ask(&s.nb, s.at, q, s.pages, s.context, &s.settings, &s.answers));
    let est = s.plan.as_ref().map_or(0.0, |p| p.est_cost);
    let env = AiEnv { ai_dir: s.ai_dir.clone(), curl: String::new() };
    s.over_cap = !cap_allows(&env, &s.settings, est, s.now);
}

fn gate(s: &AskSheet) -> Gate {
    let none = s.pages == PagesSel::NewMarks && s.plan.as_ref().is_none_or(|p| p.targets.is_empty());
    if none {
        Gate::NoNewMarks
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

fn request(s: &AskSheet) -> Option<AskRequest> {
    let q = preset(s)?;
    Some(AskRequest { nb_id: s.nb.id.as_str().to_string(), at_page_id: s.at_page_id, preset_id: q.id.clone(), pages: s.pages, context: s.context, web: s.web })
}

fn act(s: &mut AskSheet, id: i32) -> AskResult {
    let changed = match id {
        AS_QUERY => cycle_query(s),
        AS_PAGES => cycle_pages(s),
        AS_CONTEXT => cycle_context(s),
        AS_WEB => {
            s.web = !s.web;
            true
        }
        AS_CANCEL => {
            s.open = false;
            return AskResult::Close;
        }
        AS_ASK if gate(s) == Gate::Open => {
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

/// The line under the rows: the run's cost against the month's, or why Ask is off.
fn cost_line(s: &AskSheet) -> String {
    match gate(s) {
        // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): Ask is off because every page with marks was already answered.
        Gate::NoNewMarks => tr("No new marks to explain").to_string(),
        // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): Ask is off because this month's Gemini budget would be passed; %s is that budget, in dollars.
        Gate::OverCap => cformat!(tr("Monthly limit reached (%s)"), cap_money(s.settings.monthly_cap).as_str()),
        Gate::Open => {
            let est = s.plan.as_ref().map_or(0.0, |p| p.est_cost);
            // TRANSLATORS: the Ask sheet's line (about 1500 px at 44 px): what this question will cost, about (%s, like 2¢),
            // then what this month has cost so far (%s, like $1.42) of the month's budget (%s, like $8).
            cformat!(tr("~%s \u{b7} %s of %s this month"), est_money(est).as_str(), money(s.spend).as_str(), cap_money(s.settings.monthly_cap).as_str())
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

/// `ask_sheet_open` with its inputs given (the environment, the time, the screen's dpi), and no layout: what
/// the tests call.
pub fn ask_sheet_setup(s: &mut AskSheet, env: &AiEnv, nb: &NotebookInfo, at: i32, now: i64, dpi: f32) {
    let (presets, settings, warns) = ai_load_or_init(&env.ai_dir);
    for w in &warns {
        qlog!("ask: %s", w.as_str());
    }
    let at = at.clamp(0, (nb.npages() - 1).max(0));
    let answers = answers_load(&env.ai_dir, nb.id.as_str());
    *s = AskSheet {
        open: !presets.is_empty(),
        at,
        at_page_id: nb.page_ids.get(at as usize).copied().unwrap_or(0),
        opts: ask_options(nb, at, &answers),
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
    reset_to_preset(s);
    replan(s);
}

pub fn ask_sheet_close(s: &mut AskSheet) {
    s.open = false;
    s.has_pressed = false;
}

/// The card on an `aw x ah` screen, and where each control is.
pub fn ask_sheet_layout(s: &mut AskSheet, aw: i32, ah: i32) {
    hits_clear(&mut s.hits);
    if !s.open {
        s.rect = RECT_EMPTY;
        return;
    }
    let (rh, gap) = (row_h(s), ui_px(20.0));
    let line_h = ui_px(110.0);
    let body = 4 * (rh + gap) + line_h + 2 * gap + rh;
    let frame = ui_sheet_inner(Rect::new(0, 0, 1000, 10000), true);
    let card = crate::library::sheet_rect(aw, ah, body + 10000 - frame.h);
    let inner = ui_sheet_inner(card, true);
    let mut y = inner.y;
    for id in [AS_QUERY, AS_PAGES, AS_CONTEXT, AS_WEB] {
        hits_add(&mut s.hits, Rect::new(inner.x, y, inner.w, rh), id, 0);
        y += rh + gap;
    }
    y += line_h + gap;
    let bw = (inner.w - gap) / 2;
    hits_add(&mut s.hits, Rect::new(inner.x, y, bw, rh), AS_CANCEL, 0);
    if gate(s) == Gate::Open {
        hits_add(&mut s.hits, Rect::new(inner.x + inner.w - bw, y, bw, rh), AS_ASK, 0);
    }
    s.rect = card;
}

fn hit_rect(s: &AskSheet, id: i32) -> Option<Rect> {
    s.hits.h.iter().find(|h| h.id == id).map(|h| h.r)
}

/// Draws the card; returns it (RECT_EMPTY while closed).
pub fn ask_sheet_draw(s: &mut AskSheet, a: &mut App, _r: Rect) -> Rect {
    ask_sheet_layout(s, a.w, a.h);
    if !s.open {
        return RECT_EMPTY;
    }
    let rows = [(AS_QUERY, IconKind::Next, query_row(s)), (AS_PAGES, IconKind::Next, pages_row(s)), (AS_CONTEXT, IconKind::Next, context_row(s)), (AS_WEB, IconKind::Search, web_row(s))];
    let line = cost_line(s);
    let ask_on = gate(s) == Gate::Open;
    let card = s.rect;
    let c = &mut a.screen;
    // TRANSLATORS: the Ask sheet's title (about 1600 px at 64 px in bold): ask Gemini, Google's AI, about the pages.
    let inner = ui_sheet(c, card, tr("Ask Gemini"));
    for (id, icon, label) in &rows {
        if let Some(r) = hit_rect(s, *id) {
            ui_row(c, r, &Row::new(*icon, label).named());
        }
    }
    let (rh, gap) = (row_h(s), ui_px(20.0));
    let ly = inner.y + 4 * (rh + gap);
    ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), Rect::new(inner.x, ly, inner.w, ui_px(110.0)), &line, 2, true, 0);
    let by = ly + ui_px(110.0) + gap;
    let bw = (inner.w - gap) / 2;
    let cr = Rect::new(inner.x, by, bw, rh);
    let sr = Rect::new(inner.x + inner.w - bw, by, bw, rh);
    // TRANSLATORS: the Ask sheet's buttons (about 740 px at 44 px each): close the sheet, or ask Gemini.
    ui_button(c, cr, IconKind::Close, tr("Cancel"), ButtonStyle::Plain);
    // TRANSLATORS: (see "Cancel" above) asks Gemini the question the rows describe.
    ui_button(c, sr, IconKind::Check, tr("Ask"), if ask_on { ButtonStyle::Primary } else { ButtonStyle::Disabled });
    card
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
    if ph == 0 {
        press_begin(&mut s.press, ev.x, ev.y, ev.t_ms);
        let h = hits_find(&s.hits, ev.x, ev.y).copied();
        s.has_pressed = true;
        match h {
            Some(h) => {
                s.pressed = h;
                app_press_feedback(a, h.r);
            }
            None if !rect_contains(s.rect, ev.x as i32, ev.y as i32) => s.pressed = Hit { id: -1, arg: 0, r: RECT_EMPTY },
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

/// Drives the sheet without a pointer (the headless runner, tests): `query`, `pages`, `context` and `web`
/// cycle their row, or with a value set it (the query's id, `this-page`/`new-marks`/`section`,
/// `nearby`/`section`/`whole-book`, `on`/`off`) when that choice can work; `ask` and `cancel` press the buttons.
pub fn ask_sheet_control(s: &mut AskSheet, _a: &App, key: &str, value: &str) -> AskResult {
    ask_sheet_set(s, key, value)
}

/// `ask_sheet_control` without the App (what the tests call).
pub fn ask_sheet_set(s: &mut AskSheet, key: &str, value: &str) -> AskResult {
    if !s.open {
        return AskResult::None;
    }
    let value = value.trim();
    let changed = match (key, value) {
        ("query", "") => return act(s, AS_QUERY),
        ("pages", "") => return act(s, AS_PAGES),
        ("context", "") => return act(s, AS_CONTEXT),
        ("web", "") => return act(s, AS_WEB),
        ("ask", _) => return act(s, AS_ASK),
        ("cancel", _) | ("close", _) => return act(s, AS_CANCEL),
        ("query", id) => match s.presets.iter().position(|q| q.id == id) {
            Some(i) => {
                s.preset_ix = i;
                reset_to_preset(s);
                true
            }
            None => false,
        },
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

/// The centre of a named control as last laid out (`tap panel ask.NAME`); None while closed, or for a button that
/// is off (a disabled Ask has no hit, as a human tap finds nothing).
pub fn ask_sheet_control_point(s: &AskSheet, name: &str) -> Option<(f32, f32)> {
    if !s.open {
        return None;
    }
    let id = AS_NAMES.iter().find(|(_, n)| *n == name)?.0;
    hit_rect(s, id).map(|r| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32))
}

/// The sheet's probes (`editor.ask.KEY`): `state` (closed|open), `query` (its id), `query.label`, `pages`,
/// `context`, `web` (on|off), `ask` (enabled|disabled) and `line` (the cost line). None for an unknown key, or
/// any but `state` while closed.
pub fn ask_sheet_probe(s: &AskSheet, key: &str) -> Option<String> {
    if key == "state" {
        return Some(if s.open { "open" } else { "closed" }.to_string());
    }
    if !s.open {
        return None;
    }
    match key {
        "query" => Some(preset(s).map_or(String::new(), |q| q.id.clone())),
        "query.label" => Some(preset(s).map_or(String::new(), |q| q.label.clone())),
        "pages" => Some(pages_name(s.pages).to_string()),
        "context" => Some(context_name(s.context).to_string()),
        "web" => Some(if s.web { "on" } else { "off" }.to_string()),
        "ask" => Some(if gate(s) == Gate::Open { "enabled" } else { "disabled" }.to_string()),
        "line" => Some(cost_line(s)),
        "rows.pages" => Some(pages_row(s)),
        "rows.context" => Some(context_row(s)),
        _ => None,
    }
}

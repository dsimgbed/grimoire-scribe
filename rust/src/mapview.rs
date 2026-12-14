//! The Index map. This view owns its raster and interaction; the editor owns navigation and names.
use crate::globalui::{gui_status_bar, gui_status_h};
use crate::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum MapResult {
    #[default]
    None,
    Open(u32),
    Target(FixedStr<NAV_TARGET_LEN>),
    /// a broken link (its page or notebook deleted): page id and seed, to open its card on its page
    Repair(u32, u32),
    Close,
    Rename(u32),
    Pages,
    List,
}
/// What the Graph shows (2.0.0-beta.2, docs/beta2/GRAPH-ALL.md): every notebook, what it always opens on
/// (mapview_open_scoped), or one notebook (MapView.id) only past the Graph of all notebooks' caps: the
/// editor's, or with no notebook open the one picked in the browser the Library opens then (the owner's
/// ruling of 2026-11-03 removed the Notebook choice). A blank view is one notebook's, as every view was before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapScope {
    All,
    #[default]
    One,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MapLayout {
    Seed,
    Running,
    #[default]
    Done,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MapHitKind {
    Control(u8),
    Node(usize),
    Link(usize),
    /// an anchor: another notebook's page at the plot's edge (index into foreign)
    Anchor(usize),
    /// a notebook's name in the Graph of all notebooks (its index in the model's notebooks): a tap fits the view to
    /// its pages
    Name(u16),
}
#[derive(Clone, Copy, Debug)]
struct MapHit {
    rect: Rect,
    kind: MapHitKind,
    centre: (f32, f32),
    radius: f32,
}
/// An anchor (2.0.0-beta.2): a page of another notebook that this notebook links to, or that links here (the
/// backlinks cache), boxed at the plot's right edge, grouped by notebook, with a line to each page here it is
/// linked with. Anchors are never nodes of the layout: they move no dot, and the map keeps its shape.
#[derive(Clone, Debug, Default)]
struct ForeignPlace {
    /// the other page, n:<notebook>:p<page>
    target: FixedStr<NAV_TARGET_LEN>,
    /// its notebook's id (the group) and name
    key: FixedStr<STORE_ID_LEN>,
    notebook: String,
    label: String,
    /// its page's number there (0 when gone): the order in its group
    number: usize,
    /// pages here link to it / it links to pages here
    out: bool,
    inc: bool,
    /// a link to it finds its page or notebook deleted
    broken: bool,
    /// the pages here it is linked with, either way, and for each whether its links go out to it (else they
    /// only come in from it): each line's own style
    here: Vec<u32>,
    here_out: Vec<bool>,
    /// the first link here to it (page id, seed): what a tap on a broken anchor repairs
    first: (u32, u32),
}
struct MapDrag {
    x: f32,
    y: f32,
    ox: f32,
    oy: f32,
    zoom: f32,
    distance: f32,
    moved: bool,
    last_present: u32,
    saved: Canvas,
}
#[derive(Default)]
pub struct MapView {
    pub open: bool,
    pub needs_redraw: bool,
    /// the last open failed past the Graph of all notebooks' caps with no notebook open (the Library's Graph):
    /// the Library opens the notebooks' browser instead, to show one
    pub too_big: bool,
    pub list: bool,
    list_offset: usize,
    /// the List tab's: the editor's notebook's links, its pages and its name, whatever the Graph shows
    list_rows: Vec<NavLink>,
    list_pages: Vec<u32>,
    list_name: String,
    /// the notebook shown (one notebook's view): its links (what its anchors come from) and name
    link_rows: Vec<NavLink>,
    notebook_name: String,
    /// every notebook, or one (2.0.0-beta.2)
    pub scope: MapScope,
    /// the editor's notebook, and its page the Graph was opened from
    editor_id: FixedStr<STORE_ID_LEN>,
    open_pid: u32,
    /// one notebook's view of another notebook than the editor's: its notebook.ini and its Nav (names,
    /// and links as the Graph reads them), read from its files when it was picked
    other: Option<Box<(NotebookInfo, Nav)>>,
    /// All: graph-all.ini as last read or written
    all_ini: GraphAllIni,
    /// All: each node's page name ("" for none), and each notebook's name (by GraphNode.book)
    node_names: Vec<String>,
    book_names: Vec<String>,
    /// All: the library index's generation the model was built from, and when it was last built again
    index_gen: u32,
    index_built_ms: u32,
    /// All: notebooks the index left out, broken links in all, the notebooks' names drawn by the last render
    left_out: usize,
    broken: usize,
    captions: usize,
    /// From the last render (the probes'): each name drawn (its notebook, rect, spot, and whether it went over a link
    /// line for want of a free spot that covers none) and the notebooks it was to name (each with a drawn page whose
    /// box touches the plot), in View: All of every notebook; each page label's node and rect, and the same flag
    caption_list: Vec<(u16, Rect, u8, bool)>,
    /// each name's spots as tried (what labels.cut tests again) and the group it names (-1: its notebook's groups)
    caption_spots: Vec<([Option<Rect>; 4], i32)>,
    caption_want: Vec<u16>,
    label_nodes: Vec<(usize, Rect, bool)>,
    /// All, View: All: where each group sits on the screen and each notebook's name goes (arrange), made with the fit
    arr: Arrange,
    /// the notebook a tap on its name fitted the view to: a second tap on it fits the whole map again. None once the
    /// view is moved or fitted otherwise.
    name_fit: Option<FixedStr<STORE_ID_LEN>>,
    /// when a tap on a name last changed the view (event ms): a pen's tap on a name or a dot sooner than PEN_REOPEN_MS
    /// after it is the stylus bouncing, not a second tap
    name_k: Option<u32>,
    foreign: Vec<ForeignPlace>,
    /// the backlinks generation the anchors were made at
    anchors_gen: u32,
    /// the zoterolinks.ini generation the Zotero anchors were made at
    zotero_gen: u32,
    link_count: usize,
    page_totals: Option<(usize,usize)>,
    canvas: Canvas,
    g: GraphModel,
    ini: GraphIni,
    id: FixedStr<STORE_ID_LEN>,
    pages: Vec<u32>,
    zoom: f32,
    ox: f32,
    oy: f32,
    mode: GraphMode,
    around: Vec<GraphRing>,
    centre: i32,
    /// the primary selected node (its card shows), -1 for none
    selected: i32,
    /// a selection of several (Select all), per node; empty when the
    /// selection is `selected` alone. When it is not empty it holds `selected` too (unless that is -1). Never
    /// saved, and no undo step.
    picked: Vec<bool>,
    /// when the selected node was selected (event ms): a pen's tap on it again sooner than PEN_REOPEN_MS is
    /// the stylus bouncing, not a second tap
    selected_k: u32,
    layout: MapLayout,
    hits: Vec<MapHit>,
    labels: Vec<Rect>,
    drag: Option<MapDrag>,
    last_input_ms: u32,
    job_done: bool,
    // the user panned or pinched since the view was last fitted: View fits again first
    view_touched: bool,
    w: i32,
    h: i32,
}
const BACK: u8 = 1;
const LIST: u8 = 2;
const OPEN: u8 = 10;
/// the selected node's card: Adjacent (View: Adjacent around it; "Around it" before 2.0.0-beta.2)
const ADJACENT: u8 = 11;
const RENAME: u8 = 12;
const VIEW: u8 = 16;
const GRAPH: u8 = 14;
const PAGES: u8 = 15;
/// Enter in the Graph (a fixed key, no action of the files'): opens the selected page when one is selected. An
/// id outside the registry's, so never bound.
pub const GRAPH_KEY_ENTER: i32 = 340;
// Keys zoom by this much a press, about the plot's centre.
const KEY_ZOOM: f32 = 1.25;
// The zoom a pinch stops at, out and in. Fitting the whole map may go further out (FIT_MIN), and a
// pinch from there goes no further out than where it started.
const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 6.0;
const FIT_MIN: f32 = 0.02;
// Every fit of the Graph of all notebooks (the open, a turn, View, the Fit key, an adopted layout, a refresh) zooms in
// no further than this: the dots at the size the layout gives them (graph_radius: 14 to 30 px radius, three quarters
// of that for an unnamed page), never magnified at first sight (the owner's report of 2026-12-01: big dots, "zoom out
// further at first so dots are smaller and names fit"; 2.3.1 opened small maps at up to 6x and the owner's at about
// 1.7x). Keys and pinches still reach ZOOM_MAX, and one notebook's view (past the caps) keeps ZOOM_MAX as its fit's
// ceiling.
const FIT_MAX: f32 = 1.0;
// A tap on a notebook's name fits the view to its pages, zooming in no further than this, so a small notebook's pages
// fill more of the plot without a pinch's 180 px dots.
const NAME_FIT_MAX: f32 = 3.0;
// A notebook's name in the Graph of all notebooks is a tag: the theme's button frame (Gothic's carved double octagon,
// as Back and View have it, scaled to the tag; Classic's rounded frame) round the name in the labels' bold 34 px, at
// most 420 px of it shown. Its height (56 px: a 64 px tag as the mockup had it gave the measured libraries no more
// names and a few page labels fewer, and a smaller first view where the height binds) and the room at its ends; the gap
// between it and the dots it names (clear of their rings, the selected one 12 px out, of the Index lozenge 8 px out and
// of a broken link's square, 16 px from 0.7 of the radius, with 3 px for a dot drawn at the 3 px floor over a smaller
// box); the band a fit keeps over them for it.
fn tag_h() -> i32 {
    u(56.0)
}
fn tag_pad() -> i32 {
    u(18.0)
}
fn caption_gap() -> i32 {
    u(16.0) + 3
}
// A dot's marks (render): a link to the Index (a lozenge at its upper right) and a broken link (a dashed square at its
// lower right).
const MARK_INDEX: u8 = 1;
const MARK_BROKEN: u8 = 2;
fn mark_flags(n: &GraphNode) -> u8 {
    (if n.index_links > 0 { MARK_INDEX } else { 0 }) | if n.broken > 0 { MARK_BROKEN } else { 0 }
}
// Whether the marks `flags` of a dot at (cx, cy), radius d on the screen, meet rect r with `air` px round them: the
// lozenge (a diamond u8 to each tip, centred at (cx + d, cy - d)) and the square (u16 a side, from (cx, cy) + 0.7 d), as
// render draws them.
fn marks_meet(cx: f32, cy: f32, d: f32, flags: u8, r: Rect, air: f32) -> bool {
    if flags & MARK_INDEX != 0 {
        let (lx, ly) = (cx + d, cy - d);
        let (nx, ny) = (lx.clamp(r.x as f32, (r.x + r.w) as f32), ly.clamp(r.y as f32, (r.y + r.h) as f32));
        if (lx - nx).abs() + (ly - ny).abs() < u(8.0) as f32 + air {
            return true;
        }
    }
    flags & MARK_BROKEN != 0
        && rect_overlaps(rect_inflate(Rect::new((cx + d * 0.7) as i32, (cy + d * 0.7) as i32, u(16.0), u(16.0)), air.ceil() as i32), r)
}
// The air kept round a dot's marks by a label or a name drawn near them.
fn mark_air() -> f32 {
    u(2.0) as f32
}
fn caption_band() -> i32 {
    tag_h() + caption_gap()
}
// No dot of another group comes within this many px of a name, so it reads as its own group's.
const CAPTION_CLEAR: f32 = 16.0;
// At most this many names drawn a render, and twice as many notebooks tried.
const NAMES_MAX: usize = 80;
fn u(px: f32) -> i32 {
    ui_px(px)
}
fn full(v: &MapView) -> Rect {
    Rect {
        x: 0,
        y: 0,
        w: v.w,
        h: v.h,
    }
}
fn plot(v: &MapView) -> Rect {
    plot_for(v, v.selected >= 0)
}
// The plot with the selected page's card up (200 px shorter) or without it.
fn plot_for(v: &MapView, card: bool) -> Rect {
    let bottom = if card { u(370.0) } else { u(170.0) };
    Rect {
        x: u(16.0),
        y: gui_status_h() + u(290.0),
        w: v.w - u(32.0) - if v.foreign.is_empty(){0}else{u(470.0)},
        h: v.h - gui_status_h() - u(290.0) - bottom,
    }
}
// The graph-all.ini this process last read or wrote (it is read once, then kept: the Graph opens without
// reading it again), for the store's root it belongs to.
std::thread_local! { static ALL_INI: std::cell::RefCell<Option<(String, GraphAllIni)>> = const { std::cell::RefCell::new(None) }; }
fn all_ini_load() -> GraphAllIni {
    let root = store_root();
    if let Some(ini) = ALL_INI.with(|c| c.borrow().as_ref().filter(|k| k.0 == root).map(|k| k.1.clone())) {
        return ini;
    }
    let mut ini = GraphAllIni::default();
    graph_all_ini_read_path(&graph_all_ini_path(), &mut ini);
    all_ini_keep(&ini);
    ini
}
fn all_ini_keep(ini: &GraphAllIni) {
    let root = store_root();
    ALL_INI.with(|c| *c.borrow_mut() = Some((root, ini.clone())));
}
/// The kept graph-all.ini forgotten: read from the file at the next open (a child wrote it, or a test).
pub fn mapview_forget_all_ini() {
    ALL_INI.with(|c| *c.borrow_mut() = None);
}
// Opened from the Library (2.0.0-beta.2, the owner's ruling of 2026-11-03): the Graph as a place of its own,
// with no notebook open. It has no List or Pages tab; every node is another
// notebook's page (Open opens that notebook), and nothing here names, renames or repairs the editor's pages.
fn no_notebook(v: &MapView) -> bool {
    v.editor_id.is_empty()
}
/// The Graph was opened with no notebook open (from the Library): no List or Pages tab.
pub fn mapview_no_notebook(v: &MapView) -> bool {
    v.open && no_notebook(v)
}
// The editor's notebook's index in an All model's notebooks (u16::MAX when it has no node there).
fn editor_book(v: &MapView) -> u16 {
    if no_notebook(v) {
        return u16::MAX;
    }
    v.g.books.iter().position(|b| *b == v.editor_id).map_or(u16::MAX, |b| b as u16)
}
// Node i is a page of the editor's notebook (Open opens it there; Rename names it).
fn editor_page(v: &MapView, i: usize) -> bool {
    match v.scope {
        MapScope::All => v.g.nodes[i].book == editor_book(v),
        MapScope::One => v.other.is_none() && !no_notebook(v),
    }
}
// Node i's notebook id.
fn node_notebook(v: &MapView, i: usize) -> FixedStr<STORE_ID_LEN> {
    if v.scope == MapScope::All { v.g.books.get(v.g.nodes[i].book as usize).copied().unwrap_or_default() } else { v.id }
}
fn save(v: &mut MapView) {
    if v.scope == MapScope::All {
        if !v.all_ini.writable {return;}
        if v.layout!=MapLayout::Done {
            // (a child is laying All out: only View's choice is written, the child's positions kept; the copy
            // in memory is not kept again, as the child may have written the file already)
            if v.all_ini.mode != v.mode {v.all_ini.mode = v.mode;graph_all_ini_update_mode(v.mode);mapview_forget_all_ini();}
            return;
        }
        let mode_changed = v.all_ini.mode != v.mode;
        v.all_ini.mode = v.mode;
        // (the store keeps the positions of a notebook the model lacks now; once every notebook has been
        // checked, those of a notebook the index no longer has, gone to the trash, are forgotten)
        let forgot = libindex_complete() && libindex_with(|e| {
            let books = &v.g.books;
            graph_all_ini_forget(&mut v.all_ini, |id| books.iter().any(|b| b.as_str() == id)
                || e.binary_search_by(|x| x.book.id.as_bytes().cmp(id.as_bytes())).is_ok())
        });
        // (graph-all.ini is written only when it changed: one file on the Kindle's slow storage)
        let stored = graph_all_ini_store(&mut v.all_ini, &v.g);
        if (stored || forgot || mode_changed || !v.all_ini.file) && v.all_ini.writable {
            graph_all_ini_write(&mut v.all_ini);
        }
        all_ini_keep(&v.all_ini);
        return;
    }
    if !v.ini.writable || v.id.is_empty(){return;}
    if v.layout!=MapLayout::Done {
        // Seeds are display-only. A child may already have written its finished layout while
        // the UI waits to adopt it; only view preferences may be changed in that interval.
        graph_ini_update_preferences(v.id.as_str(),v.mode,v.ini.show_unlinked);
        return;
    }
    v.ini.mode = v.mode;
    graph_ini_store(&mut v.ini, &v.g);
    if v.ini.writable {graph_ini_write(v.id.as_str(), &mut v.ini);}
}

fn reserve<T>(v: &mut Vec<T>, n: usize) -> bool {
    v.try_reserve_exact(n.saturating_sub(v.len())).is_ok()
}
fn location(v: &MapView, i: usize) -> Option<(f32, f32)> {
    let n = &v.g.nodes[i];
    if !n.linked { return None; }
    if v.mode == GraphMode::Around {
        return v.around.iter().find(|r| r.node == i as i32).map(|r| (r.x, r.y));
    }
    if n.tier == GraphTier::Tray || !n.placed {
        return None;
    }
    if n.tier == GraphTier::Satellite && (!v.ini.show_unlinked || (n.sat_rank >= GRAPH_SAT_DRAWN && v.zoom < 2.0)) {
        return None;
    }
    // (View: All of every notebook: each group moved whole to where the arrangement put it, graph-all.ini keeping the
    // layout's place. This is the one place a node's position is offset: whatever draws, hits or fits a node reads
    // its position here, never n.x and n.y.)
    if v.scope == MapScope::All {
        if let Some(&(dx, dy)) = usize::try_from(n.comp).ok().and_then(|c| v.arr.off.get(c)) {
            return Some((n.x + dx, n.y + dy));
        }
    }
    Some((n.x, n.y))
}
fn screen_point(v: &MapView, p: (f32, f32)) -> (f32, f32) {
    ((p.0 - v.ox) * v.zoom, (p.1 - v.oy) * v.zoom)
}
fn page_number(v: &MapView, i: usize) -> usize {
    v.g.nodes[i].number as usize
}
// The page names of the notebook shown: the editor's (nav), or another's picked in the Library's browser past
// the caps.
fn names<'a>(v: &'a MapView, nav: &'a Nav) -> &'a Nav {
    v.other.as_ref().map_or(nav, |o| &o.1)
}
fn label(v: &MapView, nav: &Nav, i: usize) -> String {
    if v.scope == MapScope::All {
        let name = v.node_names.get(i).map_or("", |s| s.as_str());
        return if name.is_empty() { cformat!(tr("Page %d"), page_number(v, i) as i32) } else { name.to_string() };
    }
    let name = nav_name(names(v, nav), v.g.nodes[i].pid);
    if name.is_empty() {
        cformat!(tr("Page %d"), page_number(v, i) as i32)
    } else {
        name.to_string()
    }
}
// Fits every drawn dot: the whole linked map in All, the rings in Around. In the Graph of all notebooks the zoom stops
// at FIT_MAX, and its View: All is the arrangement's (arrange: the groups placed for this plot, their names' bands
// kept); if nothing can be arranged, every dot is fitted under a band for the names. Pure: the same model, plot and
// mode give the same view, bit for bit.
fn fit_points(v: &mut MapView) {
    let r = plot(v);
    fit_points_in(v, r);
}
fn fit_points_in(v: &mut MapView, r: Rect) {
    let all = v.scope == MapScope::All;
    if all && v.mode == GraphMode::All && arrange(v, r) {
        v.zoom = v.arr.zoom;
        v.ox = 0.0;
        v.oy = 0.0;
        return;
    }
    let mut bounds = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut count = 0;
    for i in 0..v.g.nodes.len() {
        if let Some((x, y)) = location(v, i) {
            let pad = v.g.nodes[i].r + 12.0;
            bounds.0 = bounds.0.min(x - pad);
            bounds.1 = bounds.1.min(y - pad);
            bounds.2 = bounds.2.max(x + pad);
            bounds.3 = bounds.3.max(y + pad);
            count += 1;
        }
    }
    if count == 0 {
        v.zoom = 1.0;
        v.ox = -(r.x + r.w / 2) as f32;
        v.oy = -(r.y + r.h / 2) as f32;
        return;
    }
    let band = if all && v.mode == GraphMode::All { caption_band() } else { 0 };
    let z = ((r.w - u(80.0)) as f32 / (bounds.2 - bounds.0).max(1.0))
        .min((r.h - u(80.0) - band) as f32 / (bounds.3 - bounds.1).max(1.0))
        .clamp(FIT_MIN, if all { FIT_MAX } else { ZOOM_MAX });
    v.zoom = z;
    v.ox = (bounds.0 + bounds.2) * 0.5 - (r.x + r.w / 2) as f32 / z;
    v.oy = (bounds.1 + bounds.3) * 0.5 - (r.y + (r.h + band) / 2) as f32 / z;
}
fn default_fit(v: &mut MapView) {
    fit_points(v);
    v.view_touched = false;
    v.name_fit = None;
}
// The fit an untouched view gets again when the model changes under it (a rename, a refresh of the library, an adopted
// layout): View: All of every notebook is arranged for the plot it was arranged for (else the plot with no page's card
// up), so a page selected meanwhile neither cuts the rows again nor changes the zoom. Other views: default_fit.
fn refit(v: &mut MapView) {
    if v.scope != MapScope::All || v.mode != GraphMode::All {
        default_fit(v);
        return;
    }
    let r = arr_plot(v);
    fit_points_in(v, r);
    v.view_touched = false;
    v.name_fit = None;
}
// The plot View: All's groups were last arranged for, else (never arranged: a Graph opened in Adjacent) the plot with no
// page's card up.
fn arr_plot(v: &MapView) -> Rect {
    if v.arr.plot.w > 0 && v.arr.plot.h > 0 { v.arr.plot } else { plot_for(v, false) }
}

// ---- the arrangement (the Graph of all notebooks, View: All) ----
//
// graph-all.ini keeps each group's shape (a group: pages linked together, a component); where the groups sit on the
// screen is the view's, made again with every fit for the plot it fits, and never written. Each notebook's groups go
// side by side in one card, oldest first, wrapped into rows no wider than its share of the plot, with a band over them
// for its one name. The cards go in rows across the plot in the notebooks' order, which is the order they were made
// in (a notebook's id is the time it was made), so a notebook that grows moves no other notebook to another row and a
// new notebook comes after the newest. A row holds as many cards as make a grid of like cards the plot's shape (fewer
// when their names would not fit across), so a turn may cut the rows again. The zoom is the largest at which every card
// fits, at most FIT_MAX. A group is moved whole and no link joins two groups, so no line changes.

// The room around and between groups: world units at zoom z held between two sizes in px (through u()): around a
// group's dots (the selected ring reaches r + 12), between the groups of one notebook (half a rest length), between two
// cards side by side and between two rows (a rest length, the layout's COMP_GAP). A margin inside the plot's edge,
// with ARR_PAD the 40 px the fit always left.
const ARR_PAD: (f32, f32, f32) = (12.0, 3.0, 12.0);
const ARR_GAP_IN: (f32, f32, f32) = (55.0, 8.0, 64.0);
const ARR_GAP_X: (f32, f32, f32) = (110.0, 16.0, 96.0);
const ARR_GAP_Y: (f32, f32, f32) = (110.0, 16.0, 48.0);
const ARR_MARGIN: f32 = 28.0;
// Room the plot has to spare is spread between the cards of a row and between the rows, up to these gaps (px), so the
// pages at a card's edge have room for their labels; what is left stays round the block, which is centred.
const ARR_SPREAD_X: f32 = 300.0;
const ARR_SPREAD_Y: f32 = 160.0;
fn arr_gap(g: (f32, f32, f32), z: f32) -> f32 {
    (g.0 * z).clamp(u(g.1) as f32, u(g.2) as f32)
}
// Room for the names may cost the first view this share of its zoom at most; past it the biggest notebooks get room
// for theirs, as many as stay within it, and the other names show where there is room (zoomed in).
const NAMES_COST: f32 = 0.5;
#[derive(Clone, Debug, Default)]
struct Arrange {
    /// the plot it was made for, and the zoom it was made at (the fit's)
    plot: Rect,
    zoom: f32,
    /// each group's move, by GraphNode.comp, world units
    off: Vec<(f32, f32)>,
    /// the cards in the notebooks' order, `per_row` a row
    cards: Vec<Card>,
    per_row: usize,
}
#[derive(Clone, Copy, Debug, Default)]
struct Card {
    book: u16,
    /// its placed pages
    nodes: u32,
    /// the box of its groups' dots, and of its biggest group's (the oldest of the biggest), as arranged (world units)
    bx: [f32; 4],
    main: [f32; 4],
    /// the arrangement kept a band over it for its name
    room: bool,
}
// The tag's width for notebook b's name (0 for a notebook with no name).
fn name_tag_w(v: &MapView, b: u16) -> i32 {
    match v.book_names.get(b as usize).filter(|s| !s.is_empty()) {
        Some(name) => font_measure(FontFace::Bold, u(34.0) as f32, name).min(u(420.0)) + 2 * tag_pad(),
        None => 0,
    }
}
struct Packer<'a> {
    groups: &'a [GraphGroup],
    // the cards: notebook, its groups (oldest first), its placed pages
    cards: &'a [(u16, Vec<usize>, u32)],
    // each card's name tag's width, px (0: no name)
    tag_w: &'a [f32],
    // the plot less its margins, px
    uw: f32,
    uh: f32,
    // cards a row
    k: usize,
    band: f32,
}
impl Packer<'_> {
    fn size(&self, c: usize, z: f32) -> (f32, f32) {
        let b = self.groups[c].bx;
        let pad = 2.0 * arr_gap(ARR_PAD, z);
        ((b[2] - b[0]) * z + pad, (b[3] - b[1]) * z + pad)
    }
    // How wide a row of card i's groups may be: its share of the plot's width, never narrower than its widest group.
    fn lim(&self, i: usize, z: f32) -> f32 {
        let share = (self.uw - (self.k - 1) as f32 * arr_gap(ARR_GAP_X, z)) / self.k as f32;
        self.cards[i].1.iter().map(|&c| self.size(c, z).0).fold(share, f32::max)
    }
    // Card i's groups in rows no wider than lim (each: first, end, width, height).
    fn rows(&self, i: usize, z: f32) -> Vec<(usize, usize, f32, f32)> {
        let (gin, lim) = (arr_gap(ARR_GAP_IN, z), self.lim(i, z));
        let list = &self.cards[i].1;
        let mut out = Vec::new();
        let (mut start, mut w, mut h) = (0usize, 0.0f32, 0.0f32);
        for (k, &c) in list.iter().enumerate() {
            let (cw, ch) = self.size(c, z);
            if k > start && w + gin + cw > lim {
                out.push((start, k, w, h));
                (start, w, h) = (k, 0.0, 0.0);
            }
            w = if k > start { w + gin + cw } else { cw };
            h = h.max(ch);
        }
        out.push((start, list.len(), w, h));
        out
    }
    // Card i's groups' width and height in those rows (without keeping them).
    fn content(&self, i: usize, z: f32) -> (f32, f32) {
        let list = &self.cards[i].1;
        if list.len() == 1 {
            return self.size(list[0], z);
        }
        let (gin, lim) = (arr_gap(ARR_GAP_IN, z), self.lim(i, z));
        let (mut w, mut h, mut tw, mut th, mut first) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, true);
        for &c in list {
            let (cw, ch) = self.size(c, z);
            if !first && w + gin + cw > lim {
                tw = tw.max(w);
                th += h + gin;
                (w, h, first) = (0.0, 0.0, true);
            }
            w = if first { cw } else { w + gin + cw };
            h = h.max(ch);
            first = false;
        }
        (tw.max(w), th + h)
    }
    // Card i's width and height (its name's band included when it has room for it), and its groups'.
    fn card(&self, i: usize, z: f32, room: bool) -> (f32, f32, f32, f32) {
        let (w, h) = self.content(i, z);
        if room && self.tag_w[i] > 0.0 { (w.max(self.tag_w[i]), h + self.band, w, h) } else { (w, h, w, h) }
    }
    // Whether the cards fit the plot at zoom z, `k` a row, those in `room` with room for their names.
    fn fits(&self, z: f32, room: &[bool]) -> bool {
        let (gx, gy) = (arr_gap(ARR_GAP_X, z), arr_gap(ARR_GAP_Y, z));
        let n = self.cards.len();
        let mut total = 0.0f32;
        for s in (0..n).step_by(self.k) {
            let e = (s + self.k).min(n);
            let (mut w, mut h) = ((e - s - 1) as f32 * gx, 0.0f32);
            for i in s..e {
                let (cw, ch, _, _) = self.card(i, z, room[i]);
                w += cw;
                h = h.max(ch);
            }
            total += h + if s > 0 { gy } else { 0.0 };
            if w > self.uw || total > self.uh {
                return false;
            }
        }
        true
    }
    // The largest zoom at which they fit, at most FIT_MAX, to 0.03% (0 when none does).
    fn best(&self, room: &[bool]) -> f32 {
        if self.fits(FIT_MAX, room) {
            return FIT_MAX;
        }
        if !self.fits(FIT_MIN, room) {
            return 0.0;
        }
        let (mut lo, mut hi) = (FIT_MIN, FIT_MAX);
        for _ in 0..14 {
            let mid = (lo * hi).sqrt();
            if self.fits(mid, room) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }
}
// The arrangement's plan for plot pr: the groups, the cards (each notebook with groups at home, in the notebooks' order:
// its groups oldest first, its placed pages), their name tags' widths, the cards a row, which cards have room kept for
// their names, the zoom, and the zoom the same rows would have with no room for names. None when there is nothing to
// arrange or nothing fits even at FIT_MIN.
struct Plan {
    groups: Vec<GraphGroup>,
    cards: Vec<(u16, Vec<usize>, u32)>,
    tag_w: Vec<f32>,
    k: usize,
    room: Vec<bool>,
    zoom: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    bare: f32,
}
fn arrange_plan(v: &MapView, pr: Rect) -> Option<Plan> {
    let groups = graph_groups(&v.g);
    let nb = v.g.books.len();
    let mut lists: Vec<Vec<usize>> = Vec::new();
    if groups.is_empty() || lists.try_reserve_exact(nb).is_err() {
        return None;
    }
    lists.resize(nb, Vec::new());
    for (c, gr) in groups.iter().enumerate() {
        if gr.nodes > 0 && (gr.book as usize) < nb {
            lists[gr.book as usize].push(c);
        }
    }
    let mut cards: Vec<(u16, Vec<usize>, u32)> = Vec::new();
    for (b, mut list) in lists.into_iter().enumerate() {
        if list.is_empty() || cards.try_reserve(1).is_err() {
            continue;
        }
        list.sort_by_key(|&c| (groups[c].first, c));
        let pages = list.iter().map(|&c| groups[c].nodes).sum();
        cards.push((b as u16, list, pages));
    }
    let n = cards.len();
    let margin = u(ARR_MARGIN) as f32;
    let (uw, uh) = (pr.w as f32 - 2.0 * margin, pr.h as f32 - 2.0 * margin);
    if n == 0 || uw <= 0.0 || uh <= 0.0 {
        return None;
    }
    let tag_w: Vec<f32> = cards.iter().map(|e| name_tag_w(v, e.0) as f32).collect();
    // Cards a row: as many as make a grid of like cards the plot's shape, fewer when a row's names would not fit across.
    // (Pages and groups play no part in it: a notebook that grows moves no other notebook to another row.)
    let mut k = ((n as f32 * uw / uh).sqrt().round() as usize).clamp(1, n);
    let gx_min = u(ARR_GAP_X.1) as f32;
    while k > 1 && (0..n).step_by(k).any(|s| {
        let e = (s + k).min(n);
        tag_w[s..e].iter().sum::<f32>() + (e - s - 1) as f32 * gx_min > uw
    }) {
        k -= 1;
    }
    let p = Packer { groups: &groups, cards: &cards, tag_w: &tag_w, uw, uh, k, band: caption_band() as f32 };
    let named: Vec<bool> = tag_w.iter().map(|&w| w > 0.0).collect();
    let bare = p.best(&vec![false; n]);
    if bare <= 0.0 {
        return None;
    }
    // (room for no more names than a render draws, NAMES_MAX, in the order it draws them: the open notebook's first (one
    // fewer when that notebook has no card of its own and is named all the same), then the biggest notebooks)
    let mine = editor_book(v);
    let mut by_size: Vec<usize> = (0..n).filter(|&i| named[i]).collect();
    by_size.sort_by_key(|&i| (cards[i].0 != mine, std::cmp::Reverse(cards[i].2), i));
    let guest_named = mine != u16::MAX && !cards.iter().any(|e| e.0 == mine)
        && v.book_names.get(mine as usize).is_some_and(|s| !s.is_empty());
    by_size.truncate(NAMES_MAX - guest_named as usize);
    let mut room = vec![false; n];
    for &i in &by_size {
        room[i] = true;
    }
    let mut z = p.best(&room);
    if z < NAMES_COST * bare {
        // (the most names, biggest notebooks first, that still fit at NAMES_COST x bare; then the best zoom with them)
        let with = |m: usize| {
            let mut r = vec![false; n];
            for &i in &by_size[..m] {
                r[i] = true;
            }
            r
        };
        let zt = NAMES_COST * bare;
        let (mut lo, mut hi) = (0usize, by_size.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if p.fits(zt, &with(mid)) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        room = with(lo);
        z = p.best(&room).max(if p.fits(zt, &room) { zt } else { 0.0 });
    }
    (z > 0.0).then_some(Plan { groups, cards, tag_w, k, room, zoom: z, bare })
}
// Arranges the groups for plot pr (see above) into v.arr, which it clears first. False when there is nothing to arrange
// or nothing fits even at FIT_MIN: the layout's own places are then fitted as they were before 2.4.0.
fn arrange(v: &mut MapView, pr: Rect) -> bool {
    v.arr = Arrange { plot: pr, ..Default::default() };
    let Some(Plan { groups, cards, tag_w, k, room, zoom: z, .. }) = arrange_plan(v, pr) else { return false };
    let n = cards.len();
    let margin = u(ARR_MARGIN) as f32;
    let (uw, uh) = (pr.w as f32 - 2.0 * margin, pr.h as f32 - 2.0 * margin);
    let p = Packer { groups: &groups, cards: &cards, tag_w: &tag_w, uw, uh, k, band: caption_band() as f32 };
    let (gx, gy, gin, pad) = (arr_gap(ARR_GAP_X, z), arr_gap(ARR_GAP_Y, z), arr_gap(ARR_GAP_IN, z), arr_gap(ARR_PAD, z));
    let mut rows: Vec<(f32, f32)> = Vec::new();
    for s in (0..n).step_by(k) {
        let e = (s + k).min(n);
        let (mut w, mut h) = ((e - s - 1) as f32 * gx, 0.0f32);
        for i in s..e {
            let (cw, ch, _, _) = p.card(i, z, room[i]);
            w += cw;
            h = h.max(ch);
        }
        rows.push((w, h));
    }
    let total = rows.iter().map(|r| r.1).sum::<f32>() + gy * (rows.len() - 1) as f32;
    let nrows = rows.len();
    let dy = if nrows > 1 { ((uh - total).max(0.0) / (nrows - 1) as f32).min((u(ARR_SPREAD_Y) as f32 - gy).max(0.0)) } else { 0.0 };
    let mut y = pr.y as f32 + margin + (uh - total - dy * (nrows - 1) as f32).max(0.0) / 2.0;
    let mut off = Vec::new();
    let mut out = Vec::new();
    if off.try_reserve_exact(groups.len()).is_err() || out.try_reserve_exact(n).is_err() {
        return false;
    }
    off.resize(groups.len(), (0.0f32, 0.0f32));
    const EMPTY: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (j, s) in (0..n).step_by(k).enumerate() {
        let cnt = (s + k).min(n) - s;
        let dx = if cnt > 1 { ((uw - rows[j].0).max(0.0) / (cnt - 1) as f32).min((u(ARR_SPREAD_X) as f32 - gx).max(0.0)) } else { 0.0 };
        let mut x = pr.x as f32 + margin + (uw - rows[j].0 - dx * (cnt - 1) as f32).max(0.0) / 2.0;
        for i in s..(s + k).min(n) {
            // (cards top-aligned, so the names in a row line up; each card's groups centred under its name)
            let (cw, _, conw, _) = p.card(i, z, room[i]);
            let top = y + if room[i] && tag_w[i] > 0.0 { p.band } else { 0.0 };
            let left = x + (cw - conw) / 2.0;
            let (mut bx, mut main) = (EMPTY, (0u32, EMPTY));
            let mut iy = top;
            for &(b0, b1, iw, ih) in &p.rows(i, z) {
                let mut ix = left + (conw - iw) / 2.0;
                for &c in &cards[i].1[b0..b1] {
                    let (w, h) = p.size(c, z);
                    let g = &groups[c];
                    let o = ((ix + pad) / z - g.bx[0], (iy + (ih - h) / 2.0 + pad) / z - g.bx[1]);
                    off[c] = o;
                    let ab = [g.bx[0] + o.0, g.bx[1] + o.1, g.bx[2] + o.0, g.bx[3] + o.1];
                    bx = [bx[0].min(ab[0]), bx[1].min(ab[1]), bx[2].max(ab[2]), bx[3].max(ab[3])];
                    if g.nodes > main.0 {
                        main = (g.nodes, ab);
                    }
                    ix += w + gin;
                }
                iy += ih + gin;
            }
            out.push(Card { book: cards[i].0, nodes: cards[i].2, bx, main: main.1, room: room[i] && tag_w[i] > 0.0 });
            x += cw + gx + dx;
        }
        y += rows[j].1 + gy + dy;
    }
    v.arr = Arrange { plot: pr, zoom: z, off, cards: out, per_row: k };
    true
}
// The dot a view is anchored on (view_anchor) as its notebook, page and screen point: what a model built again finds.
fn anchor_key(v: &MapView) -> Option<(FixedStr<STORE_ID_LEN>, u32, (f32, f32))> {
    view_anchor(v).map(|(i, x, y)| (node_notebook(v, i), v.g.nodes[i].pid, screen_point(v, (x, y))))
}
// That dot put back under its screen point, at the zoom the view has (nothing when it is gone or not drawn).
fn anchor_put(v: &mut MapView, key: Option<(FixedStr<STORE_ID_LEN>, u32, (f32, f32))>) {
    let Some((id, pid, (sx, sy))) = key else { return };
    let i = node_spec(v, &format!("{}:{}", id.as_str(), pid));
    if let Some(p) = usize::try_from(i).ok().and_then(|i| location(v, i)) {
        let (nx, ny) = screen_point(v, p);
        v.ox += (nx - sx) / v.zoom;
        v.oy += (ny - sy) / v.zoom;
    }
}
// The groups arranged again after the model under a moved view changed (an adopted layout, a rebuild): for the plot
// they were arranged for (arr_plot), the view keeping its zoom.
fn rearrange(v: &mut MapView) {
    if v.scope == MapScope::All && v.mode == GraphMode::All {
        let pr = arr_plot(v);
        arrange(v, pr);
    }
}
fn around_centre(v:&MapView)->i32 {
    if v.selected>=0 {return v.selected;}
    if v.g.open>=0 && v.g.nodes[v.g.open as usize].linked {return v.g.open;}
    v.g.nodes.iter().enumerate().filter(|(_,n)|n.linked).max_by_key(|(_,n)|n.degree).map_or(-1,|(i,_)|i as i32)
}
fn around(v: &mut MapView, centre: i32) -> bool {
    if centre<0 || !v.g.nodes.get(centre as usize).is_some_and(|n|n.linked) || graph_around(&v.g, centre, 2, &mut v.around) < 0 {
        return false;
    }
    v.mode = GraphMode::Around;
    v.centre = centre;
    true
}
// ---- the selection ----
fn is_selected(v: &MapView, i: usize) -> bool {
    if v.picked.is_empty() { v.selected == i as i32 } else { v.picked.get(i).copied().unwrap_or(false) }
}
fn selection_count(v: &MapView) -> usize {
    if v.picked.is_empty() { (v.selected >= 0) as usize } else { v.picked.iter().filter(|&&p| p).count() }
}
fn selection_clear(v: &mut MapView) {
    v.selected = -1;
    v.picked.clear();
}
fn select_only(v: &mut MapView, i: usize) {
    v.picked.clear();
    v.selected = i as i32;
}
// The selection as a bit per node (from `selected` alone when it was that); false when there is no memory for it.
fn picked_spread(v: &mut MapView) -> bool {
    if !v.picked.is_empty() {
        return true;
    }
    if !reserve(&mut v.picked, v.g.nodes.len()) {
        return false;
    }
    v.picked.resize(v.g.nodes.len(), false);
    if v.selected >= 0 {
        v.picked[v.selected as usize] = true;
    }
    true
}
// A selection of one or none is `selected` alone again: the one left is the primary (its card shows).
fn picked_settle(v: &mut MapView) {
    if v.picked.is_empty() {
        return;
    }
    let mut on = v.picked.iter().enumerate().filter(|(_, &p)| p).map(|(i, _)| i);
    let first = on.next();
    if on.next().is_none() {
        v.picked.clear();
        v.selected = first.map_or(-1, |i| i as i32);
    }
}
// Nodes added to the selection (Select all's); the primary stays what it was.
fn select_add(v: &mut MapView, nodes: &[usize]) {
    if nodes.is_empty() || !picked_spread(v) {
        return;
    }
    for &i in nodes {
        v.picked[i] = true;
    }
    picked_settle(v);
}
// Select all: every node drawn.
fn select_all(v: &mut MapView) {
    let drawn: Vec<usize> = (0..v.g.nodes.len()).filter(|&i| location(v, i).is_some()).collect();
    select_add(v, &drawn);
}
// The selection's pages as <notebook id>:<page id>, to find again in a model built anew.
fn picked_keys(v: &MapView) -> Vec<String> {
    let on = v.picked.iter().enumerate().filter(|(_, &p)| p).map(|(i, _)| i);
    on.map(|i| format!("{}:{}", node_notebook(v, i).as_str(), v.g.nodes[i].pid)).collect()
}
fn picked_find(v: &mut MapView, keys: &[String]) {
    v.picked.clear();
    let found: Vec<usize> = keys.iter().filter_map(|k| usize::try_from(node_spec(v, k)).ok()).collect();
    select_add(v, &found);
}
// The view button's and V's switch: All and Adjacent in turn, always the other one, fitted.
fn switch_view(v: &mut MapView) {
    if v.mode == GraphMode::Around {
        v.mode = GraphMode::All;
    } else {
        around(v, around_centre(v));
    }
    default_fit(v);
    save(v);
}
// The view's word: "All" or "Adjacent" (graph.ini still writes mode=around for Adjacent).
fn view_word(mode: GraphMode) -> &'static str {
    // TRANSLATORS: the Graph's view button says which view it shows, "View: All" or "View: Adjacent" (with
    // "View: %s"): every page, or the pages adjacent to one (linked to it, and theirs). Also the selected page's
    // card button that shows its adjacent pages, a third of the card (up to 360 px at 34 px).
    if mode == GraphMode::Around { tr("Adjacent") } else { tr("All") }
}
// The view moved by keys: one Ui refresh of the Graph, as a pan by finger.
fn moved(v: &mut MapView, a: &mut App, nav: &Nav) {
    v.view_touched = true;
    v.name_fit = None;
    paint(v, a, nav, RefreshMode::Ui);
}

/// A key's or a controller button's action in the Graph, before its hosts' (editor.rs, library.rs): the arrows'
/// pans, zoom out and in about the plot's centre, Fit, View: All / Adjacent, Select all, Enter
/// (GRAPH_KEY_ENTER), and Esc's `back` (the selection; then MapResult::Close for the host to close the Graph).
/// None when the Graph does not take the action (the host goes on with it); one press, one step, each a Ui
/// refresh at most.
pub fn mapview_action(v: &mut MapView, a: &mut App, nav: &Nav, action: i32) -> Option<MapResult> {
    if !v.open {
        return None;
    }
    if !mapview_takes(action) && action != SHORTCUT_BACK && action != GRAPH_KEY_ENTER {
        return None;
    }
    if v.drag.is_some() {
        return Some(MapResult::None); // (keys do nothing while a drag or a pinch is under way)
    }
    if v.list {
        // (the List tab: Esc closes the Graph as its Back does; the plot's keys have nothing to move)
        return Some(if action == SHORTCUT_BACK { MapResult::Close } else { MapResult::None });
    }
    let pr = plot(v);
    match action {
        SHORTCUT_BACK => {
            if selection_count(v) == 0 {
                return Some(MapResult::Close);
            }
            selection_clear(v);
            paint(v, a, nav, RefreshMode::Ui);
        }
        SHORTCUT_PAN_LEFT | SHORTCUT_PAN_RIGHT => {
            let step = pr.w as f32 / 6.0 / v.zoom;
            v.ox += if action == SHORTCUT_PAN_LEFT { -step } else { step };
            moved(v, a, nav);
        }
        SHORTCUT_PAN_UP | SHORTCUT_PAN_DOWN => {
            let step = pr.h as f32 / 6.0 / v.zoom;
            v.oy += if action == SHORTCUT_PAN_UP { -step } else { step };
            moved(v, a, nav);
        }
        SHORTCUT_ZOOM_IN | SHORTCUT_ZOOM_OUT => {
            let f = if action == SHORTCUT_ZOOM_IN { KEY_ZOOM } else { 1.0 / KEY_ZOOM };
            // (as a pinch: no further out than ZOOM_MIN, or than a fit that was already further out)
            let z = (v.zoom * f).clamp(ZOOM_MIN.min(v.zoom), ZOOM_MAX);
            if z != v.zoom {
                let (cx, cy) = ((pr.x + pr.w / 2) as f32, (pr.y + pr.h / 2) as f32);
                v.ox += cx / v.zoom - cx / z;
                v.oy += cy / v.zoom - cy / z;
                v.zoom = z;
                moved(v, a, nav);
            }
        }
        SHORTCUT_FIT_PAGE => {
            default_fit(v);
            paint(v, a, nav, RefreshMode::Ui);
        }
        SHORTCUT_GRAPH_VIEW => {
            switch_view(v);
            paint(v, a, nav, RefreshMode::Ui);
        }
        SHORTCUT_SELECT_ALL => {
            select_all(v);
            paint(v, a, nav, RefreshMode::Ui);
        }
        GRAPH_KEY_ENTER => {
            if selection_count(v) == 1 && v.selected >= 0 {
                return Some(open_result(v, v.selected as usize));
            }
        }
        _ => return None,
    }
    Some(MapResult::None)
}
/// The actions the Graph takes from a key: in the Graph a key bound to one of them does it
/// (shortcuts_lookup_graph: and a file that binds no Graph action has the starter's arrows and V there, which
/// keep their meaning elsewhere). index-map, close-menu and go-back stay their hosts'.
pub fn mapview_takes(action: i32) -> bool {
    matches!(
        action,
        SHORTCUT_PAN_LEFT | SHORTCUT_PAN_RIGHT | SHORTCUT_PAN_UP | SHORTCUT_PAN_DOWN | SHORTCUT_GRAPH_VIEW
            | SHORTCUT_ZOOM_IN | SHORTCUT_ZOOM_OUT | SHORTCUT_FIT_PAGE | SHORTCUT_SELECT_ALL
    )
}

// Places the map from graph.ini: kept positions stay, a few new pages go beside their neighbours,
// a new link between far pages moves only its ends' neighbourhood, and a map that changed a lot is
// laid out again from where its dots were (graph_layout_warm), in a bgjob child when it is big.
fn layout(v: &mut MapView, a: &mut App) -> bool {
    let mut plan = graph_apply_ini(&mut v.g, &v.ini);
    if plan != GraphPlan::Full {
        if graph_place_new(&mut v.g, &mut work_pump) < 0 {
            return false;
        }
        if v.ini.has_gen && v.ini.gen != graph_gen(&v.g) {
            match graph_relax_stressed(&mut v.g, &mut work_pump) {
                -1 => return false,
                -2 => plan = GraphPlan::Full,
                _ => {}
            }
        }
    }
    let warm = v.g.force.iter().any(|&i| v.g.nodes[i as usize].placed);
    let ok = if plan == GraphPlan::Full {
        if graph_layout_in_process(&v.g) {
            graph_layout_warm(&mut v.g, &mut work_pump)
        } else {
            v.layout = MapLayout::Seed;
            if !(if warm { graph_seed_kept(&mut v.g, &mut work_pump) } else { graph_seed(&mut v.g, &mut work_pump) }) {
                return false;
            }
            let mut path = String::new();
            if graph_ini_path(v.id.as_str(), &mut path) != 0 {
                return false;
            }
            v.layout = MapLayout::Running;
            // Save the seed and view choices before the child reads the cache.
            save(v);
            if !bg_pending(BgKind::GraphLayout,v.id.as_str()) {
                bg_queue(BgKind::GraphLayout, Some(v.id.as_str()), Some(&path), a.dpi, false);
            }
            true
        }
    } else {
        true
    };
    if ok && v.layout != MapLayout::Running {
        // A cached map can be reopened while its layout job is still running or queued.
        v.layout = if bg_pending(BgKind::GraphLayout,v.id.as_str()){MapLayout::Running}else{MapLayout::Done};
    }
    ok
}
// The library's pages and notebooks for the panel, from the index (never a walk of every notebook.ini),
// the editor's notebook counted as it is now; None while the index knows no notebook yet.
fn library_totals(nb: &NotebookInfo) -> Option<(usize, usize)> {
    let (pages, books) = libindex_page_totals();
    if books == 0 {
        return None;
    }
    // (no notebook open, or the editor's left out of the Graph: the index's totals are the Graph's; they
    // count no notebook left out)
    if nb.id.is_empty() || libindex_omits(&graph_book_of(nb, &Nav::default())) {
        return Some((pages, books));
    }
    let indexed = libindex_with(|e| e.iter().find(|e| e.book.id == nb.id && e.readable()).map(|e| e.book.clone()));
    let indexed = indexed.filter(|b| !libindex_omits(b)).map(|b| b.pages.len());
    Some(match indexed {
        Some(n) => (pages - n + nb.page_ids.len(), books),
        None => (pages + nb.page_ids.len(), books + 1),
    })
}
// What every open does first: the view reset for the editor's notebook nb, its List tab's rows, the raster.
fn begin(v: &mut MapView, a: &mut App, nb: &NotebookInfo, nav: &Nav, open_pid: u32) -> bool {
    *v = MapView::default();
    #[cfg(feature = "sim")]
    if std::env::var_os("GRIMOIRE_SIM_MAP_NOMEM").is_some_and(|s| s == "1") {
        app_toast(a, tr("Not enough memory for the Graph."), 3000);
        return false;
    }
    v.w = a.w;
    v.h = a.h;
    v.editor_id = nb.id;
    v.open_pid = open_pid;
    v.selected = -1;
    v.centre = -1;
    if canvas_init(&mut v.canvas, a.w, a.h) != 0 || !reserve(&mut v.list_pages, nb.page_ids.len()) {
        app_toast(a, tr("Not enough memory for the Graph."), 3000);
        return false;
    }
    v.list_pages.extend_from_slice(&nb.page_ids);
    v.list_rows = nav.links.iter().filter(|l| nb.page_ids.contains(&l.pid)).copied().collect();
    // (cached: the key parses the target and allocates its notebook id, so it is made once a row;
    // sort_by_key would make it at every comparison, O(n log n) parses and allocations)
    v.list_rows.sort_by_cached_key(|l| (nav_external_target(l.target.as_str()).map_or(String::new(), |(id, _)| id.to_string()), l.pid, l.seed));
    v.list_name = nb.name.as_str().to_string();
    libindex_load(); // (one file, if the first idle tick has not read it yet)
    true
}
// The view of one notebook, `shown` (the editor's nb, or another's) with its Nav: today's Graph, its
// graph.ini, View: All or Around, and lane C's anchors.
fn build_one(v: &mut MapView, a: &mut App, nb: &NotebookInfo, shown: &NotebookInfo, shown_nav: &Nav, open_pid: u32, around_open: bool) -> bool {
    v.scope = MapScope::One;
    v.id = shown.id;
    v.g = GraphModel::default();
    v.pages.clear();
    v.foreign.clear();
    v.ini = GraphIni::default();
    let n = shown.page_ids.len();
    let graph_nav = nav_for_graph(shown_nav);
    if !reserve(&mut v.pages, n) || !reserve(&mut v.hits, n + 32) || !reserve(&mut v.labels, n)
        || graph_build(&mut v.g, shown, &graph_nav, open_pid, true) != 0
    {
        return false;
    }
    v.pages.extend_from_slice(&shown.page_ids);
    graph_ini_read(shown.id.as_str(), &mut v.ini);
    v.mode = v.ini.mode;
    if !layout(v, a) {
        return false;
    }
    if (around_open || v.mode == GraphMode::Around) && !around(v, around_centre(v)) {v.mode=GraphMode::All;}
    save(v);
    v.link_rows=shown_nav.links.iter().filter(|l|shown.page_ids.contains(&l.pid)).copied().collect();
    // (the same cached key as list_rows's sort: one parse and allocation a row, not one a comparison)
    v.link_rows.sort_by_cached_key(|l| (nav_external_target(l.target.as_str()).map_or(String::new(),|(id,_)|id.to_string()),l.pid,l.seed));
    v.notebook_name=shown.name.as_str().to_string();
    v.link_count=graph_nav.links.iter().filter(|l|shown.page_ids.contains(&l.pid) &&
        (l.target=="index" || nav_external_target(l.target.as_str()).is_some() || nav_link_page(l,shown)>=0)).count();
    v.page_totals=library_totals(nb);
    v.index_gen = libindex_generation();
    anchors_build(v, shown);
    true
}
// What every open does last: shown, fitted, drawn whole.
fn finish(v: &mut MapView, a: &mut App, nav: &Nav) {
    v.open = true;
    default_fit(v);
    v.last_input_ms = now_ms();
    mapview_draw(v, a, nav, full(v));
    app_invalidate(a, full(v), RefreshMode::Full);
}
/// The Graph of one notebook, the editor's nb: what the editor's Graph falls back to past the Graph of all
/// notebooks' caps.
pub fn mapview_open(
    v: &mut MapView,
    a: &mut App,
    nb: &NotebookInfo,
    nav: &Nav,
    open_pid: u32,
    around_open: bool,
) -> bool {
    if nb.id.is_empty() {
        return false; // (no notebook open: no notebook's own Graph)
    }
    if !begin(v, a, nb, nav, open_pid) {
        return false;
    }
    if !build_one(v, a, nb, nb, nav, open_pid, around_open) {
        app_toast(a, tr("Not enough memory for the Graph."), 3000);
        return false;
    }
    finish(v, a, nav);
    true
}
// The Graph of all notebooks' model from the library index, the editor's notebook live (unsaved links
// included), with each node's page name and each notebook's name. graph_build_all's result.
fn build_all(v: &mut MapView, nb: &NotebookInfo, nav: &Nav, open_pid: u32) -> i32 {
    let live = graph_book_of(nb, nav);
    let mut g = GraphModel::default();
    // (no notebook open: every notebook from the index, no page "here")
    let rc = if nb.id.is_empty() { libindex_graph(&mut g, None, None) } else { libindex_graph(&mut g, Some(&live), Some((nb.id.as_str(), open_pid))) };
    if rc != 0 {
        return rc;
    }
    let n = g.nodes.len();
    let mut node_names = Vec::new();
    let mut book_names = Vec::new();
    if !reserve(&mut node_names, n) || !reserve(&mut book_names, g.books.len()) || !reserve(&mut v.hits, n + 32) || !reserve(&mut v.labels, n) {
        return -1;
    }
    libindex_with(|entries| {
        let book = |b: usize| -> Option<&GraphBook> {
            let id = g.books[b];
            if id == live.id && !live.id.is_empty() {
                return Some(&live);
            }
            entries.binary_search_by(|e| e.book.id.as_bytes().cmp(id.as_bytes())).ok().map(|k| &entries[k].book)
        };
        for b in 0..g.books.len() {
            book_names.push(book(b).map_or_else(String::new, |b| b.name.clone()));
        }
        for nd in &g.nodes {
            let name = if nd.named { book(nd.book as usize).and_then(|b| b.names.binary_search_by_key(&nd.pid, |e| e.0).ok().map(|k| b.names[k].1.clone())) } else { None };
            node_names.push(name.unwrap_or_default());
        }
    });
    v.broken = g.nodes.iter().map(|n| n.broken.max(0) as usize).sum();
    v.left_out = libindex_left_out();
    v.index_gen = libindex_generation();
    v.node_names = node_names;
    v.book_names = book_names;
    v.link_count = g.edges.iter().map(|e| e.mult.max(0) as usize).sum::<usize>()
        + g.nodes.iter().map(|n| (n.index_links + n.self_links).max(0) as usize).sum::<usize>();
    v.g = g;
    0
}
// The Graph of all notebooks for the editor's nb: built, placed from graph-all.ini, Around when asked.
// 0, -1 (memory) or GRAPH_ALL_TOO_BIG.
fn open_all_in(v: &mut MapView, a: &mut App, nb: &NotebookInfo, nav: &Nav, open_pid: u32, around_open: bool) -> i32 {
    v.scope = MapScope::All;
    v.id = FixedStr::new();
    v.other = None;
    v.foreign.clear();
    v.pages.clear();
    v.link_rows.clear();
    v.notebook_name.clear();
    let rc = build_all(v, nb, nav, open_pid);
    if rc != 0 {
        return rc;
    }
    v.all_ini = all_ini_load();
    v.mode = v.all_ini.mode;
    if !layout_all(v, a) {
        return -1;
    }
    if (around_open || v.mode == GraphMode::Around) && !around(v, around_centre(v)) {v.mode=GraphMode::All;}
    save(v);
    v.page_totals = library_totals(nb);
    v.index_built_ms = now_ms();
    0
}
/// The Graph as it opens (2.0.0-beta.2): every notebook (`pick` None). Past the caps of the Graph of all
/// notebooks it says so and opens the editor's notebook; with no notebook open the Library then opens the
/// notebooks' browser, and the one picked there opens with `pick` (Back to the Graph comes back to it).
pub fn mapview_open_scoped(v: &mut MapView, a: &mut App, nb: &NotebookInfo, nav: &Nav, open_pid: u32, around_open: bool, pick: Option<&str>) -> bool {
    match pick {
        Some(id) if id == nb.id.as_str() => return mapview_open(v, a, nb, nav, open_pid, around_open),
        Some(id) => {
            if !begin(v, a, nb, nav, open_pid) {
                return false;
            }
            if build_other(v, a, nb, id) {
                finish(v, a, nav);
                return true;
            }
            // (it does not read: the editor's notebook, or with none open every notebook)
            if !nb.id.is_empty() {
                return mapview_open(v, a, nb, nav, open_pid, around_open);
            }
        }
        None => {}
    }
    if !begin(v, a, nb, nav, open_pid) {
        return false;
    }
    let t0 = now_ms();
    match open_all_in(v, a, nb, nav, open_pid, around_open) {
        0 => {
            let built = now_ms().wrapping_sub(t0);
            finish(v, a, nav);
            // (what an open costs on the device: the model and kept positions, then the first draw)
            qlog!("graph: All notebooks open, %d notebooks, %d nodes, %d edges: built %u ms, drawn %u ms", v.g.books.len() as i32,
                v.g.nodes.len() as i32, v.g.edges.len() as i32, built, now_ms().wrapping_sub(t0).wrapping_sub(built));
            true
        }
        GRAPH_ALL_TOO_BIG if nb.id.is_empty() => {
            // TRANSLATORS: the Graph opened from the Library cannot draw every notebook: the library has more
            // linked pages or links than it can draw at once; the notebooks' browser opens under it to show
            // one (a toast, 2 lines at most).
            app_toast(a, tr("Too many linked pages to draw all notebooks."), 4000);
            v.too_big = true;
            false
        }
        GRAPH_ALL_TOO_BIG => {
            if !build_one(v, a, nb, nb, nav, open_pid, around_open) {
                app_toast(a, tr("Not enough memory for the Graph."), 3000);
                return false;
            }
            finish(v, a, nav);
            // TRANSLATORS: the Graph (Index, Graph tab) opens on the notebook instead of every notebook: the
            // library has more linked pages or links than it can draw at once (a toast, 2 lines at most).
            app_toast(a, tr("Too many linked pages: showing this notebook only."), 4000);
            true
        }
        _ => {
            app_toast(a, tr("Not enough memory for the Graph."), 3000);
            false
        }
    }
}
// One notebook's view of notebook id, another than the editor's: its notebook.ini and Nav read (three
// files, on the tap). False when it does not read.
fn build_other(v: &mut MapView, a: &mut App, nb: &NotebookInfo, id: &str) -> bool {
    let mut info = NotebookInfo::default();
    if store_load_info(id, &mut info) != 0 {
        return false;
    }
    let mut onav = Nav::default();
    nav_init(&mut onav);
    nav_load(id, &mut onav);
    let shown = info.clone();
    v.other = Some(Box::new((info, onav)));
    let other_nav = v.other.as_ref().map(|o| o.1.clone()).unwrap_or_default();
    if !build_one(v, a, nb, &shown, &other_nav, 0, false) {
        v.other = None;
        return false;
    }
    true
}
/// The notebook the Graph shows when it shows one (None for every notebook): what the Library's Graph keeps
/// while a notebook it opened is in front (MapKeep), so Back comes back to it.
pub fn mapview_pick(v: &MapView) -> Option<FixedStr<STORE_ID_LEN>> {
    (v.open && v.scope == MapScope::One).then_some(v.id)
}
// layout() for the Graph of all notebooks: graph-all.ini's positions, new pages and new components placed,
// a stretched new link relaxed, and a library that changed a lot laid out again from where its dots were,
// in a bgjob child (GraphLayoutAll) when it is big.
fn layout_all(v: &mut MapView, a: &mut App) -> bool {
    let mut plan = graph_all_apply_ini(&mut v.g, &v.all_ini);
    // (links changed between kept pages only when the kept part's gen is not the file's: new pages and new
    // notebooks alone stretch no kept edge, and move no kept dot)
    let kept_changed = v.all_ini.has_gen && v.all_ini.gen != graph_gen_of(&v.g, |n| n.placed);
    if plan != GraphPlan::Full {
        if graph_place_new(&mut v.g, &mut work_pump) < 0 {
            return false;
        }
        if kept_changed {
            match graph_relax_stressed(&mut v.g, &mut work_pump) {
                -1 => return false,
                -2 => plan = GraphPlan::Full,
                _ => {}
            }
        }
    }
    let warm = v.g.force.iter().any(|&i| v.g.nodes[i as usize].placed);
    let ok = if plan == GraphPlan::Full {
        if graph_layout_in_process(&v.g) {
            graph_layout_warm(&mut v.g, &mut work_pump)
        } else {
            v.layout = MapLayout::Seed;
            if !(if warm { graph_seed_kept(&mut v.g, &mut work_pump) } else { graph_seed(&mut v.g, &mut work_pump) }) {
                return false;
            }
            v.layout = MapLayout::Running;
            save(v);
            // (the child builds the model from the index as this process has it: written first)
            libindex_flush();
            if !bg_pending(BgKind::GraphLayoutAll, "") {
                bg_queue(BgKind::GraphLayoutAll, None, Some(&graph_all_ini_path()), a.dpi, false);
            }
            true
        }
    } else {
        true
    };
    if ok && v.layout != MapLayout::Running {
        v.layout = if bg_pending(BgKind::GraphLayoutAll, "") { MapLayout::Running } else { MapLayout::Done };
    }
    ok
}
// The anchors: other notebooks' pages linked from here (the links), and linking here (the backlinks cache),
// one box per page. Each other notebook is looked at once (backlinks_book: its notebook.ini and page names,
// kept between builds, never its links.ini), and where each target goes is worked out from that; a link
// whose page or notebook is gone is a broken anchor.
fn anchors_build(v: &mut MapView, nb: &NotebookInfo) {
    v.foreign.clear();
    v.anchors_gen = backlinks_generation();
    v.zotero_gen = crate::zotero_bridge::zoterolinks_generation(nb.id.as_str());
    let mut books: Vec<(FixedStr<STORE_ID_LEN>, Option<std::rc::Rc<BlBook>>)> = Vec::new();
    fn book(books: &mut Vec<(FixedStr<STORE_ID_LEN>, Option<std::rc::Rc<BlBook>>)>, id: &str) -> Option<std::rc::Rc<BlBook>> {
        if let Some((_, b)) = books.iter().find(|(k, _)| *k == id) {
            return b.clone();
        }
        let b = backlinks_book(id);
        if books.try_reserve(1).is_ok() {
            books.push((FixedStr::from_str(id), b.clone()));
        }
        b
    }
    let add = |v: &mut MapView, books: &mut Vec<_>, target: &str, here: u32, out: bool, first: (u32, u32)| {
        let Some((id, pid)) = nav_external_target(target) else { return };
        if let Some(f) = v.foreign.iter_mut().find(|f| f.target == target) {
            f.out |= out;
            f.inc |= !out;
            match f.here.iter().position(|&p| p == here) {
                Some(k) => f.here_out[k] |= out,
                None => {
                    f.here.push(here);
                    f.here_out.push(out);
                }
            }
            return;
        }
        if v.foreign.try_reserve(1).is_err() {
            return;
        }
        let other = book(books, id);
        let state = nav_target_state_in(target, other.as_ref().map(|b| &b.info));
        let broken = state.as_ref().is_some_and(nav_target_broken);
        let (notebook, number, label) = match other.as_deref().map(|b| (&b.info, &b.names)) {
            Some((other, names)) => {
                let number = other.page_ids.iter().position(|&p| p == pid).map_or(0, |n| n + 1);
                let name = nav_name(names, pid);
                let label = if number == 0 { tr("Page gone").to_string() } else if name.is_empty() { cformat!(tr("Page %d"), number as i32) } else { format!("{number} · {name}") };
                (if other.name.is_empty() { tr("Notebook unavailable").to_string() } else { other.name.as_str().to_string() }, number, label)
            }
            None => (state.as_ref().map_or_else(|| tr("Notebook unavailable").to_string(), nav_target_state_label), 0, String::new()),
        };
        // (a page that links here and is gone since is the cache being behind: no anchor for it)
        if !out && number == 0 {
            return;
        }
        v.foreign.push(ForeignPlace { target: FixedStr::from_str(target), key: FixedStr::from_str(id), notebook, label, number, out, inc: !out, broken, here: vec![here], here_out: vec![out], first });
    };
    let links = std::mem::take(&mut v.link_rows);
    for l in &links {
        if nav_external_target(l.target.as_str()).is_some() {
            add(v, &mut books, l.target.as_str(), l.pid, true, (l.pid, l.seed));
        }
    }
    v.link_rows = links;
    for (here, id, src) in backlinks_into(nb.id.as_str()) {
        if !nb.page_ids.contains(&here) {
            continue;
        }
        if let Some(t) = nav_notebook_target(id.as_str(), src) {
            add(v, &mut books, &t, here, false, (0, 0));
        }
    }
    // Zotero references are their own group in the foreign column: one box per cited item, with a
    // line to every page that cites it. They are never layout nodes and never break a link.
    zotero_anchors_build(v, nb);
    // Grouped by notebook (their ids' order, as the List groups them), pages in their order there, the
    // broken ones last in each group.
    v.foreign.sort_by(|a, b| (a.key, a.broken, a.number, a.target).cmp(&(b.key, b.broken, b.number, b.target)));
}

/// The Zotero group of the foreign column. zoterolinks.ini is a paper's own sidecar, so it is read
/// here only; an absent file adds no anchors, no lines and no pixel of layout change.
fn zotero_anchors_build(v: &mut MapView, nb: &NotebookInfo) {
    let links = crate::zotero_bridge::zoterolinks_load(nb.id.as_str());
    if links.links.is_empty() {
        return;
    }
    for node in crate::zotero_bridge::zotero_references(&links) {
        let Some(first) = links.links.iter().find(|l| l.item_key == node.item_key) else { continue };
        let Some(target) = crate::zotero_bridge::zotero_target(first) else { continue };
        if v.foreign.iter().any(|f| f.target.as_str() == target) || v.foreign.try_reserve(1).is_err() {
            continue;
        }
        let mut here = Vec::new();
        let mut here_out = Vec::new();
        for &pid in &node.pages {
            if nb.page_ids.contains(&pid) {
                here.push(pid);
                here_out.push(true);
            }
        }
        if here.is_empty() {
            continue;
        }
        let label = if node.short_cite.is_empty() { node.item_key.clone() } else { node.short_cite.clone() };
        v.foreign.push(ForeignPlace {
            target: FixedStr::from_str(&target),
            key: FixedStr::from_str(crate::zotero_bridge::ZOTERO_NOTEBOOK_KEY),
            notebook: tr("Zotero").to_string(),
            label,
            number: 0,
            out: true,
            inc: false,
            broken: false,
            here,
            here_out,
            first: (0, 0),
        });
    }
}

/// The backlinks cache learned more since the map opened (its idle check): the anchors made again and the
/// map drawn again. No dot moves. True when it changed.
pub fn mapview_anchors_refresh(v: &mut MapView, nb: &NotebookInfo, _nav: &Nav) -> bool {
    let shown = v.other.as_ref().map_or_else(|| nb.clone(), |o| o.0.clone());
    let zotero_gen = crate::zotero_bridge::zoterolinks_generation(shown.id.as_str());
    if !v.open
        || v.scope == MapScope::All
        || (v.anchors_gen == backlinks_generation() && v.zotero_gen == zotero_gen)
    {
        return false;
    }
    let before: Vec<(FixedStr<NAV_TARGET_LEN>, bool, bool)> = v.foreign.iter().map(|f| (f.target, f.out, f.inc)).collect();
    anchors_build(v, &shown);
    let changed = before != v.foreign.iter().map(|f| (f.target, f.out, f.inc)).collect::<Vec<_>>();
    if changed {
        v.needs_redraw = true;
    }
    changed
}

// A List row's link (the editor's notebook's) goes to another notebook's page that was deleted, or to a
// notebook that was: what anchors_build calls a broken anchor, worked out from the target alone, so the List
// repairs it in every scope (All notebooks has no anchors; another notebook's view has that notebook's).
// That notebook is looked at as the anchors look at it (backlinks_book: kept between taps).
fn link_broken(target: &str) -> bool {
    let Some((id, _)) = nav_external_target(target) else { return false };
    let other = backlinks_book(id);
    nav_target_state_in(target, other.as_ref().map(|b| &b.info)).as_ref().is_some_and(nav_target_broken)
}

fn live_anchors(v: &MapView) -> usize {
    v.foreign.iter().filter(|f| !f.broken).count()
}

/// What the Graph opened from the Library keeps while a notebook it opened is in front (2.0.0-beta.2): the
/// notebook picked in the browser past the caps (None: every notebook), the view where the user left it, and the page the
/// Open went to, selected again when Back comes back to the Graph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapKeep {
    pub pick: Option<FixedStr<STORE_ID_LEN>>,
    zoom: f32,
    ox: f32,
    oy: f32,
    touched: bool,
    w: i32,
    h: i32,
    selected: Option<(FixedStr<STORE_ID_LEN>, u32)>,
    /// View: All of every notebook: the plot the groups were arranged for, and the dot the view was anchored on (its
    /// notebook, page and world point, and its screen point), so a moved view comes back over the same arrangement
    /// with that dot where it was, though the library changed meanwhile
    arr_plot: Rect,
    anchor: Option<KeptDot>,
}
/// The dot a kept view was anchored on: its notebook and page, and its world and screen points then.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeptDot {
    id: FixedStr<STORE_ID_LEN>,
    pid: u32,
    world: (f32, f32),
    screen: (f32, f32),
}
/// The Graph's MapKeep now (its notebook pick, view and selected page).
pub fn mapview_keep(v: &MapView) -> MapKeep {
    let selected = (v.open && v.selected >= 0 && (v.selected as usize) < v.g.nodes.len())
        .then(|| (node_notebook(v, v.selected as usize), v.g.nodes[v.selected as usize].pid));
    let anchor = if v.open && v.scope == MapScope::All && v.mode == GraphMode::All {
        view_anchor(v).map(|(i, x, y)| KeptDot { id: node_notebook(v, i), pid: v.g.nodes[i].pid, world: (x, y), screen: screen_point(v, (x, y)) })
    } else {
        None
    };
    MapKeep { pick: mapview_pick(v), zoom: v.zoom, ox: v.ox, oy: v.oy, touched: v.view_touched, w: v.w, h: v.h, selected, arr_plot: v.arr.plot, anchor }
}
/// A Graph just opened again as `keep` had it: the page selected again when it is there, and a view the user
/// had moved put back when the screen is the size it was (else the open's fit stays). Drawn whole.
pub fn mapview_restore(v: &mut MapView, a: &mut App, nav: &Nav, keep: &MapKeep) {
    if !v.open {
        return;
    }
    if let Some((id, pid)) = keep.selected {
        let i = node_spec(v, &format!("{}:{}", id.as_str(), pid));
        if i >= 0 && location(v, i as usize).is_some() {
            v.selected = i;
        }
    }
    if keep.touched && keep.w == v.w && keep.h == v.h && keep.zoom > 0.0 {
        let arranged = v.scope == MapScope::All && v.mode == GraphMode::All;
        if arranged && keep.arr_plot != v.arr.plot {
            arrange(v, keep.arr_plot);
        }
        v.zoom = keep.zoom;
        v.ox = keep.ox;
        v.oy = keep.oy;
        // (the library changed meanwhile, so the groups moved: the dot looked at goes back under its point)
        if let (true, Some(dot)) = (arranged, keep.anchor) {
            let i = node_spec(v, &format!("{}:{}", dot.id.as_str(), dot.pid));
            if let Some(p) = usize::try_from(i).ok().and_then(|i| location(v, i)).filter(|&p| p != dot.world) {
                v.ox = p.0 - dot.screen.0 / v.zoom;
                v.oy = p.1 - dot.screen.1 / v.zoom;
            }
        }
        v.view_touched = true;
    }
    paint(v, a, nav, RefreshMode::Full);
}

pub fn mapview_close(v: &mut MapView) {
    // Failed opens have not read the cache or established a complete model.
    if v.open {save(v);}
    *v = MapView::default();
}
fn button(v: &mut MapView, c: &mut Canvas, r: Rect, id: u8, text: &str, icon: IconKind, active: bool) {
    ui_button(
        c,
        r,
        icon,
        text,
        if active {
            ButtonStyle::Plain
        } else {
            ButtonStyle::Disabled
        },
    );
    if active {
        v.hits.push(MapHit {
            rect: r,
            kind: MapHitKind::Control(id),
            centre: (0.0, 0.0),
            radius: 0.0,
        });
    }
}
fn ring(c: &mut Canvas, x: f32, y: f32, r: f32, t: f32) {
    canvas_disc_aa(c, x, y, r, 0, 1.0);
    if r > t {
        canvas_disc_aa(c, x, y, r - t, 255, 1.0);
    }
}
// Node i's radius on screen. In the Graph of all notebooks a dot is never drawn under 3 px, so a whole
// library's fit reads as a shape and not as white speckle.
fn dot_r(v: &MapView, i: usize) -> f32 {
    let r = v.g.nodes[i].r * v.zoom;
    if v.scope == MapScope::All { r.max(3.0) } else { r }
}
// The white knockout around a dot: 4 px, and in the Graph of all notebooks no wider than the dot itself
// (it scales with the dot, so small dots keep their black).
fn knockout(v: &MapView, r: f32) -> f32 {
    if v.scope == MapScope::All { 4.0f32.min(r) } else { 4.0 }
}
fn visible_rect(v: &MapView, i: usize) -> Rect {
    location(v, i).map_or(RECT_EMPTY, |p| {
        let (x, y) = screen_point(v, p);
        let radius = dot_r(v, i) + 12.0;
        rect_from_points(x, y, x, y, radius)
    })
}
fn render(v: &mut MapView, c: &mut Canvas, nav: &Nav) {
    canvas_reset_clip(c);
    canvas_fill(c, full(v), 255);
    gui_status_bar(c, v.w, sys_wall_clock());
    v.hits.clear();
    v.labels.clear();
    // (the names and labels of this render only: the probes read 0 on the List tab and in Adjacent)
    v.captions = 0;
    v.caption_list.clear();
    v.caption_spots.clear();
    v.caption_want.clear();
    v.label_nodes.clear();
    if v.list {render_list(v,c,nav);return;}
    let pr = plot(v);
    render_foreign(v,c);
    canvas_set_clip(c, pr);
    for k in 0..v.g.edges.len() {
        if k & 63 == 0 {
            work_pump();
        }
        let e = v.g.edges[k];
        let (Some(pa), Some(pb)) = (location(v, e.a as usize), location(v, e.b as usize)) else {
            continue;
        };
        let (a, b) = (screen_point(v, pa), screen_point(v, pb));
        let selected = is_selected(v, e.a as usize) || is_selected(v, e.b as usize);
        let width = if selected {
            5.0
        } else {
            (2.5 + (e.mult - 1) as f32).min(5.0)
        };
        let incoming = selected
            && if v.selected == e.a {
                e.dir & GRAPH_DIR_AB == 0
            } else {
                e.dir & GRAPH_DIR_BA == 0
            };
        if incoming {
            canvas_dash_poly(c, &[a, b], u(5.0), u(20.0), u(14.0), 0, 0);
        } else {
            canvas_line_aa(c, a.0, a.1, b.0, b.1, width, 0);
        }
    }
    // All knockouts precede all dots, so a neighbouring dot cannot erase another dot's ring.
    for i in 0..v.g.nodes.len() {
        if i & 63 == 0 {
            work_pump();
        }
        if let Some(p) = location(v, i) {
            let (x, y) = screen_point(v, p);
            let r = dot_r(v, i);
            canvas_disc_aa(c, x, y, r + knockout(v, r), 255, 1.0);
        }
    }
    // The selected node's notebook (in the Graph of all notebooks): each of its dots gets a thin outer ring.
    let same_book = (v.scope == MapScope::All && v.selected >= 0).then(|| v.g.nodes[v.selected as usize].book);
    for i in 0..v.g.nodes.len() {
        if i & 63 == 0 {
            work_pump();
        }
        let Some(p) = location(v, i) else {
            continue;
        };
        let (x, y) = screen_point(v, p);
        let n = v.g.nodes[i];
        let r = dot_r(v, i);
        if !rect_overlaps(visible_rect(v, i), pr) {
            continue;
        }
        // Outer rings first: their white interiors must not erase the dot's fill or inner ring. Every selected
        // node has the selected ring.
        if is_selected(v, i) {
            ring(c, x, y, r + 12.0, 8.0);
        } else if same_book == Some(n.book) {
            ring(c, x, y, r + 5.0, 1.5);
        }
        if n.open {
            // ("you are here": at least 8 px across even at a whole library's fit)
            let o = if v.scope == MapScope::All { (r + 6.0).max(8.0) } else { r + 6.0 };
            ring(c, x, y, o, 2.0);
        }
        let level = match n.degree {
            0 => 0,
            1 => 1,
            2 | 3 => 2,
            _ => 4,
        };
        canvas_disc_pattern(c, x, y, r, level);
        if level < 4 {
            ring(c, x, y, r, 3.0);
            canvas_disc_pattern(c, x, y, (r - 3.0).max(0.0), level);
        }
        if n.index_links > 0 {
            canvas_lozenge(c, x + r, y - r, u(8.0) as f32, 0);
        }
        if n.broken > 0 {
            // (a link of it goes to a page or notebook that is gone: lane C's dashed language)
            let side = u(16.0);
            canvas_dash_rect(c, Rect::new((x + r * 0.7) as i32, (y + r * 0.7) as i32, side, side), u(2.0), u(5.0), u(4.0), 0);
        }
        v.hits.push(MapHit {
            rect: rect_from_points(x, y, x, y, r.max(u(59.0) as f32)),
            kind: MapHitKind::Node(i),
            centre: (x, y),
            radius: r.max(u(59.0) as f32),
        });
    }
    // Priority order is selected, open, neighbours, then named pages by degree.
    let mut candidates = Vec::new();
    if reserve(&mut candidates, v.g.nodes.len()) {
        for i in 0..v.g.nodes.len() {
            if location(v, i).is_some()
                && (v.g.nodes[i].named
                    || v.zoom >= 2.0
                    || v.mode == GraphMode::Around
                    || is_selected(v, i)
                    || v.g.nodes[i].open)
            {
                candidates.push(i);
            }
        }
        candidates.sort_unstable_by_key(|&i| {
            (
                if i as i32 == v.selected {
                    0
                } else if is_selected(v, i) {
                    1
                } else if v.g.nodes[i].open {
                    2
                } else if v.selected >= 0 && graph_edge_between(&v.g, v.selected, i as i32) >= 0 {
                    3
                } else {
                    4
                },
                std::cmp::Reverse(v.g.nodes[i].degree),
                v.g.nodes[i].pid,
            )
        });
        // The Graph of all notebooks places at most LABELS_ALL page labels at fit, and tests a label against the dots
        // near it (a coarse screen grid), never against every dot: 2000 names x 8000 dots is 16 million tests.
        // The selected pages' and the open page's labels come first, then the notebooks' names (View: All of every
        // notebook), then the other pages' labels, which go round them.
        let all = v.scope == MapScope::All;
        let grid = if all { dot_grid(v) } else { DotGrid::default() };
        let mut edges = None;
        let first = candidates.iter().take_while(|&&i| is_selected(v, i) || v.g.nodes[i].open).count();
        let mut pages = 0usize;
        // (the names once, after the selected and open pages' labels: after the loop when there are no others, or
        // when the page labels' cap was reached among the selected pages' own)
        let mut named = !(all && v.mode == GraphMode::All);
        // (the bands the arrangement kept for the names: the labels placed before the names keep off them if they can)
        let bands = if named { Vec::new() } else { name_bands(v, pr) };
        for (k, &i) in candidates.iter().enumerate() {
            if k == first && !named {
                render_captions(v, c, &grid, &mut edges, pr, &bands);
                named = true;
            }
            if k & 63 == 63 {
                work_pump();
            }
            if all && v.zoom < 2.0 && pages >= LABELS_ALL {
                break;
            }
            pages += place_label(v, c, nav, &grid, &mut edges, pr, i, if named { &[] } else { &bands }) as usize;
        }
        if !named {
            render_captions(v, c, &grid, &mut edges, pr, &bands);
        }
    }
    canvas_reset_clip(c);
    if no_notebook(v) {
        let tabs=graph_navigation(c,v.w);
        for (i,id) in [BACK,GRAPH].into_iter().enumerate() {
            v.hits.push(MapHit{rect:tabs[i],kind:MapHitKind::Control(id),centre:(0.0,0.0),radius:0.0});
        }
    } else {
        let tabs=index_navigation(c,v.w,0);
        for (i,id) in [BACK,GRAPH,LIST,PAGES].into_iter().enumerate() {
            v.hits.push(MapHit{rect:tabs[i],kind:MapHitKind::Control(id),centre:(0.0,0.0),radius:0.0});
        }
    }
    let panel=Rect::new(u(20.0),v.h-u(150.0),v.w-u(40.0),u(130.0));
    ui_frame(c,panel,u(12.0),255,true,0);ui_frame(c,panel,u(12.0),0,false,u(2.0));
    // The view shown now, "View: All" or "View: Adjacent": a tap switches to the other, fitted, after a pan or
    // pinch too.
    let text=cformat!(tr("View: %s"),view_word(v.mode));
    let width=u(420.0).min(v.w/3);
    button(v,c,Rect::new(panel.x+u(12.0),panel.y+u(15.0),width,u(100.0)),VIEW,&text,IconKind::None,true);
    let nodes=v.g.nodes.iter().enumerate().filter(|(i,_)|location(v,*i).is_some()).count()+live_anchors(v);
    let orphans=orphan_count(v);
    let mut stats=cformat!(tr("Nodes: %d · Orphans: %d · Links: %d"),nodes as i32,orphans as i32,v.link_count as i32);
    if v.scope == MapScope::All && v.broken > 0 {
        // TRANSLATORS: after the Graph's counts (Nodes, Orphans, Links), the links in all notebooks that go to a
        // page or notebook that is gone; also the card of a page that has such links (small text).
        stats = format!("{stats} · {}", cformat!(ng_("%d broken link", "%d broken links", v.broken as i64), v.broken as i32));
    }
    if v.scope == MapScope::All {
        if let Some((at, of)) = libindex_building() {
            // TRANSLATORS: after the Graph's counts (Nodes, Orphans, Links) while the Graph of all notebooks reads
            // every notebook for the first time: how many it has read (small text, about 500 px).
            stats = format!("{stats} · {}", cformat!(tr("Reading notebooks: %d of %d"), at as i32, of as i32));
        }
    }
    let here = if v.scope == MapScope::All { v.list_pages.len() } else { v.pages.len() };
    let mut pages=match v.page_totals {
        // TRANSLATORS: the Graph opened from the Library (no notebook open): every page of the notebooks it
        // shows, and how many notebooks (small text, about 1000 px at 30 px).
        Some((total,books)) if no_notebook(v) => cformat!(tr("Pages: %d across %d notebooks"),total as i32,books as i32),
        Some((total,books)) => cformat!(tr("Pages: %d here · %d across %d notebooks"),here as i32,total as i32,books as i32),
        None if no_notebook(v) => String::new(),
        None => cformat!(tr("Pages in this notebook: %d"),here as i32),
    };
    if v.scope == MapScope::All && v.left_out > 0 {
        // TRANSLATORS: after the Graph's page counts: notebooks the Graph of all notebooks could not take in (its
        // limit of links), shown when there are some (small text).
        pages = format!("{pages} · {}", cformat!(ng_("%d notebook left out", "%d notebooks left out", v.left_out as i64), v.left_out as i32));
    }
    let sx=panel.x+width+u(40.0);let sw=panel.x+panel.w-sx-u(16.0);
    for (row,text) in [stats,pages].iter().enumerate() {
        ui_text(c,FontFace::Regular,u(30.0)as f32,u(24.0)as f32,Rect::new(sx,panel.y+u(12.0)+row as i32*u(52.0),sw,u(52.0)),text,1,true,0);
    }
    if v.selected>=0 {
        let i=v.selected as usize;let n=v.g.nodes[i];
        font_draw_left_name(c,FontFace::Bold,u(40.0)as f32,Rect::new(u(30.0),v.h-u(350.0),v.w-u(60.0),u(55.0)),&label(v,nav,i),0);
        let mine = editor_page(v, i);
        let mut details = if v.scope == MapScope::All && !mine {
            let book = v.book_names.get(n.book as usize).map_or("", |s| s.as_str());
            // TRANSLATORS: the Graph of all notebooks' card for a page of another notebook than the open one: its
            // notebook's name, its page number there, then its links (small text, the screen's width).
            cformat!(tr("%s, page %d. Links to %d, linked from %d."), book, page_number(v,i) as i32, n.links_to, n.linked_from)
        } else {
            cformat!(tr("Page %d. Links to %d, linked from %d."),page_number(v,i)as i32,n.links_to,n.linked_from)
        };
        if n.broken > 0 {
            details = format!("{details} {}", cformat!(ng_("%d broken link", "%d broken links", n.broken as i64), n.broken));
        }
        font_draw_left_name(c,FontFace::Regular,u(28.0)as f32,Rect::new(u(30.0),v.h-u(295.0),v.w-u(60.0),u(45.0)),&details,0);
        let gap=u(12.0);let bw=((v.w-u(64.0))/3).min(u(360.0));
        for (k,id,text) in [(0,OPEN,tr("Open")),(1,ADJACENT,view_word(GraphMode::Around)),(2,RENAME,tr("Rename"))] {
            button(v,c,Rect::new(u(20.0)+k*(bw+gap),v.h-u(240.0),bw,u(80.0)),id,text,IconKind::None,id!=RENAME||(nav.writable&&mine));
        }
    }
}

// The pages with no link: in one notebook's view its own, in the Graph of all notebooks every notebook's
// (the library's pages less the linked ones).
fn orphan_count(v: &MapView) -> usize {
    if v.scope == MapScope::All {
        return v.page_totals.map_or(0, |t| t.0.saturating_sub(v.g.nodes.len()));
    }
    v.g.nodes.iter().filter(|n|!n.linked).count()
}

/// The Graph of all notebooks' cap on the page labels placed at fit (the highest priority first); the notebooks' names
/// have their own (NAMES_MAX).
const LABELS_ALL: usize = 80;
const GRID_CELL: f32 = 96.0;
// A page label is closer to its own dot than to any other by at least this many px: it reads as that dot's.
const LABEL_NEAR: f32 = 4.0;
// The drawn dots by screen cell, and the largest of them: what a label or a name is tested against.
#[derive(Default)]
struct DotGrid {
    /// each dot: node, centre, radius with its knockout, its marks (mark_flags)
    cells: std::collections::HashMap<(i32, i32), Vec<(usize, f32, f32, f32, u8)>>,
    reach: f32,
}
impl DotGrid {
    // Whether rect r overlaps a dot (its knockout included) other than `skip`.
    fn hits(&self, r: Rect, skip: Option<usize>) -> bool {
        self.near(r, 0.0, |i| Some(i) != skip)
    }
    // Whether a dot that `counts` comes within `more` px of rect r, its knockout included.
    fn near(&self, r: Rect, more: f32, counts: impl Fn(usize) -> bool) -> bool {
        let pad = self.reach + more;
        let (x0, y0) = (((r.x as f32 - pad) / GRID_CELL).floor() as i32, ((r.y as f32 - pad) / GRID_CELL).floor() as i32);
        let (x1, y1) = ((((r.x + r.w) as f32 + pad) / GRID_CELL).floor() as i32, (((r.y + r.h) as f32 + pad) / GRID_CELL).floor() as i32);
        for gy in y0..=y1 {
            for gx in x0..=x1 {
                let Some(list) = self.cells.get(&(gx, gy)) else { continue };
                for &(i, cx, cy, radius, _) in list {
                    if !counts(i) {
                        continue;
                    }
                    let nx = cx.clamp(r.x as f32, (r.x + r.w) as f32);
                    let ny = cy.clamp(r.y as f32, (r.y + r.h) as f32);
                    if (cx - nx).hypot(cy - ny) < radius + more {
                        return true;
                    }
                }
            }
        }
        false
    }
    // Whether rect r, with mark_air() round it, covers the marks (marks_meet) of a dot that `counts`.
    fn marks(&self, r: Rect, counts: impl Fn(usize) -> bool) -> bool {
        let pad = self.reach * 1.5 + u(24.0) as f32;
        let (x0, y0) = (((r.x as f32 - pad) / GRID_CELL).floor() as i32, ((r.y as f32 - pad) / GRID_CELL).floor() as i32);
        let (x1, y1) = ((((r.x + r.w) as f32 + pad) / GRID_CELL).floor() as i32, (((r.y + r.h) as f32 + pad) / GRID_CELL).floor() as i32);
        for gy in y0..=y1 {
            for gx in x0..=x1 {
                let Some(list) = self.cells.get(&(gx, gy)) else { continue };
                if list.iter().any(|&(i, cx, cy, radius, f)| f != 0 && counts(i) && marks_meet(cx, cy, radius - 4.0, f, r, mark_air())) {
                    return true;
                }
            }
        }
        false
    }
}
fn dot_grid(v: &MapView) -> DotGrid {
    let mut g = DotGrid::default();
    for i in 0..v.g.nodes.len() {
        if let Some(p) = location(v, i) {
            let (cx, cy) = screen_point(v, p);
            let radius = dot_r(v, i) + 4.0;
            g.reach = g.reach.max(radius);
            let f = mark_flags(&v.g.nodes[i]);
            g.cells.entry(((cx / GRID_CELL).floor() as i32, (cy / GRID_CELL).floor() as i32)).or_default().push((i, cx, cy, radius, f));
        }
    }
    g
}
// The link lines drawn in the plot, by the screen cells their boxes cover (GRID_CELL): what a page label is tested
// against so that it covers none where it need not. A line whose box covers many cells is tested whole.
#[derive(Default)]
struct EdgeGrid {
    cells: std::collections::HashMap<(i32, i32), Vec<u32>>,
    segs: Vec<[f32; 4]>,
    long: Vec<u32>,
}
fn edge_grid(v: &MapView, pr: Rect) -> EdgeGrid {
    let mut g = EdgeGrid::default();
    let (px0, py0, px1, py1) = (pr.x as f32, pr.y as f32, (pr.x + pr.w) as f32, (pr.y + pr.h) as f32);
    for (k, e) in v.g.edges.iter().enumerate() {
        if k & 255 == 255 {
            work_pump();
        }
        let (Some(pa), Some(pb)) = (location(v, e.a as usize), location(v, e.b as usize)) else { continue };
        let (a, b) = (screen_point(v, pa), screen_point(v, pb));
        let (x0, x1, y0, y1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
        if x1 < px0 || x0 > px1 || y1 < py0 || y0 > py1 || g.segs.try_reserve(1).is_err() {
            continue;
        }
        let s = g.segs.len() as u32;
        g.segs.push([a.0, a.1, b.0, b.1]);
        let (cx0, cy0) = ((x0.max(px0) / GRID_CELL).floor() as i32, (y0.max(py0) / GRID_CELL).floor() as i32);
        let (cx1, cy1) = ((x1.min(px1) / GRID_CELL).floor() as i32, (y1.min(py1) / GRID_CELL).floor() as i32);
        if (cx1 - cx0 + 1) * (cy1 - cy0 + 1) > 64 {
            g.long.push(s);
            continue;
        }
        for gy in cy0..=cy1 {
            for gx in cx0..=cx1 {
                g.cells.entry((gx, gy)).or_default().push(s);
            }
        }
    }
    g
}
impl EdgeGrid {
    // Whether rect r, with half a line's width round it, covers a link line.
    fn crosses(&self, r: Rect) -> bool {
        let m = u(3.0) as f32;
        let (x0, y0, x1, y1) = (r.x as f32 - m, r.y as f32 - m, (r.x + r.w) as f32 + m, (r.y + r.h) as f32 + m);
        let hit = |s: u32| seg_meets_box(self.segs[s as usize], (x0, y0, x1, y1));
        if self.long.iter().any(|&s| hit(s)) {
            return true;
        }
        for gy in (y0 / GRID_CELL).floor() as i32..=(y1 / GRID_CELL).floor() as i32 {
            for gx in (x0 / GRID_CELL).floor() as i32..=(x1 / GRID_CELL).floor() as i32 {
                if self.cells.get(&(gx, gy)).is_some_and(|list| list.iter().any(|&s| hit(s))) {
                    return true;
                }
            }
        }
        false
    }
}
// Whether the segment (x0, y0, x1, y1) meets the box (left, top, right, bottom): Liang and Barsky's clip.
fn seg_meets_box(s: [f32; 4], b: (f32, f32, f32, f32)) -> bool {
    let (dx, dy) = (s[2] - s[0], s[3] - s[1]);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-dx, s[0] - b.0), (dx, b.2 - s[0]), (-dy, s[1] - b.1), (dy, b.3 - s[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return false;
                }
                t1 = t1.min(t);
            }
        }
    }
    t0 <= t1
}

// Node i's label spots, w x h, u16 from the edge of its dot (radius d at (x, y)): right of it, at its upper and lower
// right, left of it, at its upper and lower left, above, below (a label goes right of its dot when it can).
fn label_spots(x: f32, y: f32, d: f32, w: i32, h: i32) -> [Rect; 8] {
    let r = d + u(16.0) as f32;
    let e = r * std::f32::consts::FRAC_1_SQRT_2;
    [
        Rect { x: (x + r) as i32, y: y as i32 - h / 2, w, h },
        Rect { x: (x + e) as i32, y: (y - e) as i32 - h, w, h },
        Rect { x: (x + e) as i32, y: (y + e) as i32, w, h },
        Rect { x: (x - r) as i32 - w, y: y as i32 - h / 2, w, h },
        Rect { x: (x - e) as i32 - w, y: (y - e) as i32 - h, w, h },
        Rect { x: (x - e) as i32 - w, y: (y + e) as i32, w, h },
        Rect { x: x as i32 - w / 2, y: (y - r) as i32 - h, w, h },
        Rect { x: x as i32 - w / 2, y: (y + r) as i32, w, h },
    ]
}
// Whether spot r of node i's label is free: wholly inside plot pr, over no label or name drawn (`me` aside: the probes
// test a drawn label's other spots), no other dot nearer it than its own (by LABEL_NEAR more: the label reads as its
// dot's), and over no dot's marks (its own Index lozenge and broken link's square included: the label is opaque).
fn label_free(v: &MapView, grid: &DotGrid, pr: Rect, i: usize, r: Rect, me: Option<Rect>) -> bool {
    // (another dot's edge no nearer than u16 + LABEL_NEAR; the dots' radii here have their 4 px knockouts)
    let near = u(16.0) as f32 + LABEL_NEAR - 4.0;
    let (x, y) = screen_point(v, location(v, i).unwrap());
    rect_intersect(r, pr) == r
        && !v.labels.iter().any(|&old| Some(old) != me && rect_overlaps(old, r))
        && !marks_meet(x, y, dot_r(v, i), mark_flags(&v.g.nodes[i]), r, mark_air())
        && if v.scope == MapScope::All { !grid.near(r, near, |j| j != i) && !grid.marks(r, |j| j != i) } else { !(0..v.g.nodes.len()).any(|other| {
            other != i
                && location(v, other).is_some_and(|p| {
                    let (cx, cy) = screen_point(v, p);
                    let radius = v.g.nodes[other].r * v.zoom + 4.0 + near;
                    let nearest_x = cx.clamp(r.x as f32, (r.x + r.w) as f32);
                    let nearest_y = cy.clamp(r.y as f32, (r.y + r.h) as f32);
                    (cx - nearest_x).hypot(cy - nearest_y) < radius
                        || marks_meet(cx, cy, dot_r(v, other), mark_flags(&v.g.nodes[other]), r, mark_air())
                })
        }) }
}
// Node i's label at the first of its spots (label_spots) that is free (label_free) and covers no link line, else at the
// first free one. Spots over `keep_out` (the bands kept for the names, while the selected and open pages' labels go
// before the names) are taken only when no other spot is free. True when the label was drawn.
fn place_label(v: &mut MapView, c: &mut Canvas, nav: &Nav, grid: &DotGrid, edges: &mut Option<EdgeGrid>, pr: Rect, i: usize, keep_out: &[(u16, Rect)]) -> bool {
    let all = v.scope == MapScope::All;
    let (x, y) = screen_point(v, location(v, i).unwrap());
    let mut name = if v.g.nodes[i].named {label(v,nav,i)} else {cformat!(tr("p. %d"),page_number(v,i) as i32)};
    if all && v.mode == GraphMode::Around && v.centre >= 0 && v.g.nodes[v.centre as usize].book != v.g.nodes[i].book {
        // (in Around, a page of another notebook than the centre's says which)
        name = format!("{name} ({})", v.book_names.get(v.g.nodes[i].book as usize).map_or("", |s| s.as_str()));
    }
    let w = font_measure(FontFace::Bold, u(34.0) as f32, &name).min(u(320.0)) + u(16.0);
    let spots = label_spots(x, y, dot_r(v, i), w, u(48.0));
    // (the spots in order, each tested only while no free spot clear of the lines was found: the first such spot, else
    // the first free one; the lines' grid is made at the first free spot of the render. Off the names' bands first.)
    let (mut first_free, mut clear) = (None, None);
    for avoid in [true, false] {
        if !avoid && (keep_out.is_empty() || first_free.is_some()) {
            break;
        }
        for (k, &s) in spots.iter().enumerate() {
            if avoid && keep_out.iter().any(|b| rect_overlaps(b.1, s)) || !label_free(v, grid, pr, i, s, None) {
                continue;
            }
            first_free.get_or_insert(k);
            if !edges.get_or_insert_with(|| edge_grid(v, pr)).crosses(s) {
                clear = Some(k);
                break;
            }
        }
    }
    let Some(k) = clear.or(first_free) else {
        return false;
    };
    let r = spots[k];
    v.labels.push(r);
    v.label_nodes.push((i, r, clear.is_none()));
    canvas_fill(c, r, if is_selected(v, i) { 0 } else { 255 });
    font_draw_left_name(c, FontFace::Bold, u(34.0) as f32, r, &name, if is_selected(v, i) { 255 } else { 0 });
    true
}

// A notebook's name in its tag (tag_h): the theme's button frame, white inside, the name in black from its left.
fn name_tag(c: &mut Canvas, r: Rect, name: &str) {
    let gothic = ui_theme() == UiTheme::Gothic;
    let rad = if gothic { u(10.0) } else { u(14.0) };
    ui_frame(c, r, rad, 255, true, 0);
    ui_frame(c, r, rad, 0, false, u(3.0));
    if gothic {
        // (the carved inner line of Gothic's buttons, scaled to the tag)
        let inset = u(5.0);
        canvas_chamfer_rect(c, rect_inflate(r, -inset), rad - inset / 3, 0, false, u(2.0));
    }
    let pad = tag_pad();
    font_draw_left_name(c, FontFace::Bold, u(34.0) as f32, Rect::new(r.x + pad, r.y, r.w - 2 * pad, r.h), name, 0);
}
// The spots a name is tried at, as the caption.K probe names them.
const SPOT_WORDS: [&str; 8] = ["over", "main-over", "under", "main-under", "pages-over", "pages-under", "right", "left"];

// A name's spot over (or under) edge y of what it names, centred on x and slid sideways to stay in plot pr: none when x
// is off the plot (an island off the plot pins no name to its edge).
fn name_spot(pr: Rect, w: i32, x: f32, y: f32, over: bool) -> Option<Rect> {
    if x < pr.x as f32 || x > (pr.x + pr.w) as f32 || w > pr.w {
        return None;
    }
    let (h, gap) = (tag_h(), caption_gap());
    let left = (x as i32 - w / 2).clamp(pr.x, pr.x + pr.w - w);
    Some(Rect::new(left, if over { y.floor() as i32 - gap - h } else { y.ceil() as i32 + gap }, w, h))
}
// The band each card with room (arrange) kept for its notebook's name: the spot over the card its name takes first.
fn name_bands(v: &MapView, pr: Rect) -> Vec<(u16, Rect)> {
    v.arr.cards.iter().filter(|d| d.room).filter_map(|d| {
        let (b0, b1) = (screen_point(v, (d.bx[0], d.bx[1])), screen_point(v, (d.bx[2], d.bx[3])));
        name_spot(pr, name_tag_w(v, d.book), (b0.0 + b1.0) * 0.5, b0.1, true).map(|r| (d.book, r))
    }).collect()
}
// Whether spot r of notebook `book`'s name is free: wholly inside plot pr, over no label or name drawn (`me` aside: the
// probes test a drawn name's other spots), no other notebook's band (`bands`), no dot and no dot's marks, and no dot it
// does not name (`named`) within CAPTION_CLEAR of it.
fn name_free(v: &MapView, grid: &DotGrid, pr: Rect, bands: &[(u16, Rect)], book: u16, r: Rect, me: Option<Rect>, named: impl Fn(usize) -> bool) -> bool {
    let clear = (u(CAPTION_CLEAR) as f32 - 4.0).max(0.0);
    rect_intersect(r, pr) == r
        && !v.labels.iter().any(|&l| Some(l) != me && rect_overlaps(l, r))
        && !bands.iter().any(|b| b.0 != book && rect_overlaps(b.1, r))
        && !grid.hits(r, None)
        && !grid.marks(r, |_| true)
        && !grid.near(r, clear, |i| !named(i))
}
// The dots a name names: a notebook's, those of its groups (their home is it); a notebook named by its pages in another's
// group (`comp` >= 0), that group's.
fn name_names(v: &MapView, groups: &[GraphGroup], book: u16, comp: i32, i: usize) -> bool {
    let c = v.g.nodes[i].comp;
    if comp >= 0 { c == comp } else { usize::try_from(c).ok().and_then(|c| groups.get(c)).is_some_and(|g| g.book == book) }
}

// Each notebook's name (the Graph of all notebooks, View: All), in its tag, placed after the selected and open pages'
// labels (which keep off the bands kept for the names when they can) and before the other pages' (render):
// - a notebook with groups at home (most of their pages are its): over them, in the band the arrangement kept (else
//   over its biggest group, under them, under that group);
// - a notebook whose pages are all in other notebooks' groups (a link across notebooks joined them): over its own
//   pages in the group that holds the most of them (the first such group), else right or left of them, or under them.
// A spot is centred on what it names (name_spot), and taken when it is free (name_free: no other notebook's band
// either). The open notebook's name first, then the names with room kept, then by pages; at most NAMES_MAX drawn and
// twice that tried. Of the spots taken so, the first that covers no link line wins, else the first. A name is a
// control: a tap fits the view to its notebook's pages (name_tap).
fn render_captions(v: &mut MapView, c: &mut Canvas, grid: &DotGrid, edges: &mut Option<EdgeGrid>, pr: Rect, bands: &[(u16, Rect)]) {
    struct Cand {
        book: u16,
        nodes: u32,
        room: bool,
        guest: bool,
        // (a guest's: the group it is named in)
        comp: i32,
        bx: [f32; 4],
        main: [f32; 4],
    }
    const EMPTY: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let groups = graph_groups(&v.g);
    let nb = v.g.books.len();
    let mut cands: Vec<Cand> = Vec::new();
    let mut homed: Vec<bool> = Vec::new();
    if groups.is_empty() || homed.try_reserve_exact(nb).is_err() || cands.try_reserve(nb).is_err() {
        return;
    }
    homed.resize(nb, false);
    if !v.arr.cards.is_empty() {
        for d in &v.arr.cards {
            homed[d.book as usize] = true;
            cands.push(Cand { book: d.book, nodes: d.nodes, room: d.room, guest: false, comp: -1, bx: d.bx, main: d.main });
        }
    } else {
        // (nothing arranged: each notebook's groups where the layout put them, its biggest the oldest of the biggest)
        let mut isl: Vec<Cand> = (0..nb).map(|b| Cand { book: b as u16, nodes: 0, room: false, guest: false, comp: -1, bx: EMPTY, main: EMPTY }).collect();
        let mut biggest: Vec<(u32, u32)> = vec![(0, u32::MAX); nb];
        for gr in groups.iter().filter(|g| g.nodes > 0 && (g.book as usize) < nb) {
            let (e, m) = (&mut isl[gr.book as usize], &mut biggest[gr.book as usize]);
            e.nodes += gr.nodes;
            e.bx = [e.bx[0].min(gr.bx[0]), e.bx[1].min(gr.bx[1]), e.bx[2].max(gr.bx[2]), e.bx[3].max(gr.bx[3])];
            if gr.nodes > m.0 || (gr.nodes == m.0 && gr.first < m.1) {
                *m = (gr.nodes, gr.first);
                e.main = gr.bx;
            }
        }
        for e in isl.into_iter().filter(|e| e.nodes > 0) {
            homed[e.book as usize] = true;
            cands.push(e);
        }
    }
    // (the notebooks with drawn pages and no group at home: guests in other notebooks' groups, each named by its pages in
    // the group that holds the most of them, the first such group)
    let mut guests: Vec<(u16, i32, f32, f32, f32)> = Vec::new();
    for i in 0..v.g.nodes.len() {
        let n = &v.g.nodes[i];
        if (n.book as usize) < nb && !homed[n.book as usize] {
            if let Some((x, y)) = location(v, i) {
                if guests.try_reserve(1).is_err() {
                    break;
                }
                guests.push((n.book, n.comp, x, y, n.r));
            }
        }
    }
    guests.sort_unstable_by_key(|e| (e.0, e.1));
    let mut k = 0;
    while k < guests.len() {
        let book = guests[k].0;
        let (mut total, mut best) = (0u32, (0u32, -1i32, EMPTY));
        while k < guests.len() && guests[k].0 == book {
            let comp = guests[k].1;
            let (mut cnt, mut bx) = (0u32, EMPTY);
            while k < guests.len() && guests[k].0 == book && guests[k].1 == comp {
                let (_, _, x, y, r) = guests[k];
                bx = [bx[0].min(x - r), bx[1].min(y - r), bx[2].max(x + r), bx[3].max(y + r)];
                cnt += 1;
                k += 1;
            }
            total += cnt;
            if cnt > best.0 {
                best = (cnt, comp, bx);
            }
        }
        cands.push(Cand { book, nodes: total, room: false, guest: true, comp: best.1, bx: best.2, main: best.2 });
    }
    let mine = editor_book(v);
    cands.sort_by_key(|d| (d.book != mine, d.guest, !d.room, std::cmp::Reverse(d.nodes), d.book));
    let (h, gap) = (tag_h(), caption_gap());
    let mut tried = 0usize;
    for d in &cands {
        let (b0, b1) = (screen_point(v, (d.bx[0], d.bx[1])), screen_point(v, (d.bx[2], d.bx[3])));
        if b1.0 < pr.x as f32 || b0.0 > (pr.x + pr.w) as f32 || b1.1 < pr.y as f32 || b0.1 > (pr.y + pr.h) as f32 {
            continue;
        }
        let Some(name) = v.book_names.get(d.book as usize).filter(|s| !s.is_empty()) else { continue };
        if v.caption_want.try_reserve(1).is_err() {
            break;
        }
        v.caption_want.push(d.book);
        if tried >= 2 * NAMES_MAX || v.captions >= NAMES_MAX {
            continue;
        }
        tried += 1;
        if tried & 63 == 63 {
            work_pump();
        }
        let w = name_tag_w(v, d.book);
        if w > pr.w {
            continue;
        }
        let (m0, m1) = (screen_point(v, (d.main[0], d.main[1])), screen_point(v, (d.main[2], d.main[3])));
        let at = |x: f32, y: f32, over: bool| name_spot(pr, w, x, y, over);
        // (a spot beside the box, level with its middle: none when that is off the plot)
        let beside = |right: bool| -> Option<Rect> {
            let y = (b0.1 + b1.1) * 0.5;
            if y < pr.y as f32 || y > (pr.y + pr.h) as f32 {
                return None;
            }
            let left = if right { b1.0.ceil() as i32 + gap } else { b0.0.floor() as i32 - gap - w };
            Some(Rect::new(left, (y as i32 - h / 2).clamp(pr.y, pr.y + pr.h - h), w, h))
        };
        let (bmid, mmid) = ((b0.0 + b1.0) * 0.5, (m0.0 + m1.0) * 0.5);
        let spots: [(u8, Option<Rect>); 4] = if d.guest {
            [(4, at(bmid, b0.1, true)), (6, beside(true)), (7, beside(false)), (5, at(bmid, b1.1, false))]
        } else if !v.arr.cards.is_empty() {
            [(0, at(bmid, b0.1, true)), (1, at(mmid, m0.1, true)), (2, at(bmid, b1.1, false)), (3, at(mmid, m1.1, false))]
        } else {
            [(1, at(mmid, m0.1, true)), (3, at(mmid, m1.1, false)), (0, at(bmid, b0.1, true)), (2, at(bmid, b1.1, false))]
        };
        let free = spots.map(|(k, r)| r.filter(|&r| name_free(v, grid, pr, bands, d.book, r, None, |i| name_names(v, &groups, d.book, d.comp, i))).map(|r| (k, r)));
        if free.iter().all(|f| f.is_none()) {
            continue;
        }
        // (the first free spot that covers no link line, else the first free one)
        let lines = edges.get_or_insert_with(|| edge_grid(v, pr));
        let clear_of_lines = free.iter().flatten().find(|&&(_, r)| !lines.crosses(r)).copied();
        let Some((spot, r)) = clear_of_lines.or_else(|| free.iter().flatten().next().copied()) else { continue };
        if v.labels.try_reserve(1).is_err() || v.caption_list.try_reserve(1).is_err() || v.caption_spots.try_reserve(1).is_err() || v.hits.try_reserve(1).is_err() {
            break;
        }
        name_tag(c, r, name);
        v.labels.push(r);
        v.caption_list.push((d.book, r, spot, clear_of_lines.is_none()));
        v.caption_spots.push((spots.map(|s| s.1), d.comp));
        v.hits.push(MapHit { rect: r, kind: MapHitKind::Name(d.book), centre: ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32), radius: 0.0 });
        v.captions += 1;
    }
}

// A tap on notebook b's name: the view fitted to its drawn pages with the band for its name over them, zoomed in no
// further than NAME_FIT_MAX (one view change and no undo step, as the Fit key's); a second tap on it while the view is
// still that one fits the whole map again.
fn name_tap(v: &mut MapView, b: u16) {
    let id = v.g.books.get(b as usize).copied().unwrap_or_default();
    if v.name_fit == Some(id) {
        default_fit(v);
        return;
    }
    let mut bounds = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for i in 0..v.g.nodes.len() {
        if v.g.nodes[i].book != b {
            continue;
        }
        if let Some((x, y)) = location(v, i) {
            let pad = v.g.nodes[i].r + 12.0;
            bounds = (bounds.0.min(x - pad), bounds.1.min(y - pad), bounds.2.max(x + pad), bounds.3.max(y + pad));
        }
    }
    if bounds.0 > bounds.2 {
        return;
    }
    let r = plot(v);
    let band = caption_band();
    let z = ((r.w - u(80.0)) as f32 / (bounds.2 - bounds.0).max(1.0))
        .min((r.h - u(80.0) - band) as f32 / (bounds.3 - bounds.1).max(1.0))
        .clamp(FIT_MIN, NAME_FIT_MAX);
    v.zoom = z;
    v.ox = (bounds.0 + bounds.2) * 0.5 - (r.x + r.w / 2) as f32 / z;
    v.oy = (bounds.1 + bounds.3) * 0.5 - (r.y + (r.h + band) / 2) as f32 / z;
    v.view_touched = true;
    v.name_fit = Some(id);
}

pub fn mapview_draw(v: &mut MapView, a: &mut App, nav: &Nav, r: Rect) {
    if !v.open {
        return;
    }
    v.w = a.w;
    v.h = a.h;
    if v.canvas.w != a.w || v.canvas.h != a.h {
        v.drag = None;
        if canvas_init(&mut v.canvas, a.w, a.h) != 0 {
            return;
        }
        default_fit(v);
    }
    let mut canvas = std::mem::take(&mut v.canvas);
    render(v, &mut canvas, nav);
    v.canvas = canvas;
    canvas_blit(&mut a.screen, &v.canvas, r, r.x, r.y);
    v.needs_redraw = false;
}
fn hit(v: &MapView, x: f32, y: f32) -> Option<MapHitKind> {
    if let Some(h) = v
        .hits
        .iter()
        .rev()
        .find(|h| !matches!(h.kind, MapHitKind::Node(_)) && rect_contains(h.rect, x as i32, y as i32))
    {
        return Some(h.kind);
    }
    v.hits
        .iter()
        .filter_map(|h| {
            if matches!(h.kind, MapHitKind::Node(_)) {
                let d = (h.centre.0 - x).hypot(h.centre.1 - y);
                (d <= h.radius).then_some((d, h.kind))
            } else {
                None
            }
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|p| p.1)
}
fn snapshot(v: &MapView) -> Canvas {
    let mut c = Canvas::default();
    if canvas_init(&mut c, v.w, v.h) == 0 {
        canvas_blit(&mut c, &v.canvas, full(v), 0, 0);
    }
    c
}
fn paint(v: &mut MapView, a: &mut App, nav: &Nav, mode: RefreshMode) {
    mapview_draw(v, a, nav, full(v));
    app_invalidate(a, full(v), mode);
}
/// A pen's second tap on the node it selected counts after this long (a stylus bounce is shorter). The one time
/// the app waits before a second tap at one place counts: a question that asks before something is deleted takes
/// its answer this long after its frame, too (app.rs app_asked_seen).
pub const PEN_REOPEN_MS: u32 = 450;

pub fn mapview_pointer(v: &mut MapView, a: &mut App, nav: &Nav, phase: i32, e: &InEvent) -> MapResult {
    v.last_input_ms = e.t_ms;
    if phase == 0 && e.y < gui_status_h() as f32 {
        return MapResult::None;
    }
    if phase == 0 {
        v.drag = Some(MapDrag {
            x: e.x,
            y: e.y,
            ox: v.ox,
            oy: v.oy,
            zoom: v.zoom,
            distance: 0.0,
            moved: false,
            last_present: e.t_ms,
            saved: snapshot(v),
        });
        return MapResult::None;
    }
    if phase == 1 && v.list {
        if let Some(d)=&mut v.drag {
            if (e.y-d.y).abs()>u(50.0) as f32 {d.moved=true;}
        }
        return MapResult::None;
    }
    if phase == 1 {
        let pr = plot(v);
        let Some(d) = v.drag.as_mut() else {
            return MapResult::None;
        };
        // A pen tip slides a millimetre or two on a tap, a fingertip rolls: a tap until TAP_SLOP_MM,
        // as on every other screen (at 1 mm the pen's taps on dots and Back turned into small pans).
        if (e.x - d.x).hypot(e.y - d.y) > mm_to_px(TAP_SLOP_MM, a.dpi) {
            d.moved = true;
        }
        if d.moved {
            v.ox = d.ox - (e.x - d.x) / v.zoom;
            v.oy = d.oy - (e.y - d.y) / v.zoom;
            if e.t_ms.wrapping_sub(d.last_present) >= 180 && !d.saved.px.is_empty() {
                d.last_present = e.t_ms;
                let (dx, dy) = ((e.x - d.x) as i32, (e.y - d.y) as i32);
                canvas_set_clip(&mut a.screen, pr);
                canvas_fill(&mut a.screen, pr, 255);
                canvas_blit(&mut a.screen, &d.saved, pr, pr.x + dx, pr.y + dy);
                canvas_reset_clip(&mut a.screen);
                app_invalidate(a, pr, RefreshMode::Fast);
            }
        }
        return MapResult::None;
    }
    let Some(d) = v.drag.take() else {
        return MapResult::None;
    };
    if touch_cancelled(e) {
        v.ox = d.ox;
        v.oy = d.oy;
        paint(v, a, nav, RefreshMode::Ui);
        return MapResult::None;
    }
    // A press that starts and ends on the same control is its tap, however it slid between.
    let same_control = match (hit(v, d.x, d.y), hit(v, e.x, e.y)) {
        (Some(MapHitKind::Control(p)), Some(MapHitKind::Control(q))) => p == q,
        _ => false,
    };
    if d.moved && same_control {
        v.ox = d.ox;
        v.oy = d.oy;
    } else if d.moved {
        if v.list {let rows=((d.y-e.y)/u(130.0) as f32) as i32;v.list_offset=(v.list_offset as i32+rows).clamp(0,v.list_rows.len().saturating_sub(1) as i32) as usize;}
        else {v.view_touched=true;v.name_fit=None;}
        paint(v, a, nav, RefreshMode::Ui);
        return MapResult::None;
    }
    let selected = v.selected;
    let had_picked = !v.picked.is_empty();
    let mut label_dirty = v.labels.iter().fold(RECT_EMPTY, |r, &l| rect_union(r, l));
    let old_bounds = if selected >= 0 {
        visible_rect(v, selected as usize)
    } else {
        RECT_EMPTY
    };
    let pen = e.type_ == InType::PenUp || e.type_ == InType::PenLeave;
    let kind = hit(v, e.x, e.y);
    if pen && matches!(kind, Some(MapHitKind::Node(_) | MapHitKind::Name(_))) && v.name_k.is_some_and(|t| e.t_ms.wrapping_sub(t) < PEN_REOPEN_MS) {
        // (a pen's tap on a name reaching the app as two, as on the Kindle: the second, on the view the first made, is
        // the stylus bouncing, neither a second tap on the name nor a tap on a dot now under it)
        return MapResult::None;
    }
    match kind {
        Some(MapHitKind::Node(i)) => {
            // A tap selects, a tap on the selected node opens it, by pen as by finger (2.0.0-rc.12: a pen's
            // tap often reached the Kindle as two, which selected and opened at once).
            // A tap on the primary of a selection of several selects it alone first.
            let alone = selected == i as i32 && !had_picked;
            if alone && !(pen && e.t_ms.wrapping_sub(v.selected_k) < PEN_REOPEN_MS) {
                return open_result(v, i);
            }
            if !alone {
                v.selected_k = e.t_ms;
            }
            select_only(v, i);
        }
        Some(MapHitKind::Link(i)) if !no_notebook(v) => {
            let l = v.list_rows[i];
            if link_broken(l.target.as_str()) {return MapResult::Repair(l.pid, l.seed);}
            return MapResult::Target(l.target);
        }
        Some(MapHitKind::Link(_)) => {}
        Some(MapHitKind::Name(b)) => {
            name_tap(v, b);
            v.name_k = Some(e.t_ms);
        }
        Some(MapHitKind::Anchor(i)) => {
            let f = &v.foreign[i];
            // (a broken link of another notebook than the editor's is repaired from that notebook)
            if f.broken && (v.other.is_some() || no_notebook(v)) {return MapResult::None;}
            if f.broken {return MapResult::Repair(f.first.0, f.first.1);}
            return MapResult::Target(f.target);
        }
        Some(MapHitKind::Control(id)) => match id {
            BACK => return MapResult::Close,
            LIST if !no_notebook(v) => {v.list=true;v.list_offset=0;},
            PAGES if !no_notebook(v) => return MapResult::Pages,
            GRAPH => {v.list=false;},
            ADJACENT => {
                if around(v, around_centre(v)) {save(v);default_fit(v);}
            }
            OPEN if v.selected >= 0 => return open_result(v, v.selected as usize),
            RENAME if v.selected >= 0 && editor_page(v, v.selected as usize) => return MapResult::Rename(v.g.nodes[v.selected as usize].pid),
            // All and Adjacent in turn, always (a moved view no longer fits first).
            VIEW => switch_view(v),
            _ => {}
        },
        None => selection_clear(v),
    }
    if had_picked {
        paint(v, a, nav, RefreshMode::Ui); // (a selection of several: its rings anywhere)
        return MapResult::None;
    }
    if selected != v.selected {
        let new_bounds = if v.selected >= 0 {
            visible_rect(v, v.selected as usize)
        } else {
            RECT_EMPTY
        };
        for edge in &v.g.edges {
            if edge.a == selected || edge.b == selected || edge.a == v.selected || edge.b == v.selected {
                if let (Some(a), Some(b)) = (location(v, edge.a as usize), location(v, edge.b as usize)) {
                    let (a, b) = (screen_point(v, a), screen_point(v, b));
                    label_dirty = rect_union(label_dirty, rect_from_points(a.0, a.1, b.0, b.1, 8.0));
                }
            }
        }
        // (anchors' lines, and in the Graph of all notebooks the selected page's notebook's rings, reach anywhere)
        if !v.foreign.is_empty() || v.scope == MapScope::All {paint(v,a,nav,RefreshMode::Ui);return MapResult::None;}
        mapview_draw(v, a, nav, full(v));
        label_dirty = v.labels.iter().fold(label_dirty, |r, &l| rect_union(r, l));
        let card = Rect {
            x: 0,
            y: v.h - u(370.0),
            w: v.w,
            h: u(370.0),
        };
        app_invalidate(
            a,
            rect_intersect(
                rect_union(rect_union(rect_union(old_bounds, new_bounds), card), label_dirty),
                full(v),
            ),
            RefreshMode::Ui,
        );
    } else {
        paint(v, a, nav, RefreshMode::Ui);
    }
    MapResult::None
}
// What opening node i is: a page of the editor's notebook opens there; another notebook's page is that
// notebook's target, so the editor opens it there and Back comes back here.
fn open_result(v: &MapView, i: usize) -> MapResult {
    let pid = v.g.nodes[i].pid;
    if editor_page(v, i) {
        return MapResult::Open(pid);
    }
    match nav_notebook_target(node_notebook(v, i).as_str(), pid) {
        Some(t) => MapResult::Target(FixedStr::from_str(&t)),
        None => MapResult::None,
    }
}
pub fn mapview_pinch(v: &mut MapView, a: &mut App, e: &InEvent) {
    if v.list{return;}
    v.last_input_ms = e.t_ms;
    let (x, y) = ((e.x + e.x2) * 0.5, (e.y + e.y2) * 0.5);
    let distance = (e.x2 - e.x).hypot(e.y2 - e.y).max(1.0);
    if e.type_ == InType::PinchBegin {
        v.drag = Some(MapDrag {
            x,
            y,
            ox: v.ox,
            oy: v.oy,
            zoom: v.zoom,
            distance,
            moved: true,
            last_present: e.t_ms,
            saved: snapshot(v),
        });
        return;
    }
    if e.type_ == InType::PinchEnd {
        v.drag = None;
        v.needs_redraw = true;
        return;
    }
    let pr = plot(v);
    let Some(d) = v.drag.as_mut() else {
        return;
    };
    v.view_touched = true;
    v.name_fit = None;
    let z = (d.zoom * distance / d.distance).clamp(ZOOM_MIN.min(d.zoom), ZOOM_MAX);
    v.ox = d.ox + d.x / d.zoom - x / z;
    v.oy = d.oy + d.y / d.zoom - y / z;
    v.zoom = z;
    if e.t_ms.wrapping_sub(d.last_present) < 180 || d.saved.px.is_empty() {
        return;
    }
    d.last_present = e.t_ms;
    canvas_set_clip(&mut a.screen, pr);
    for yy in pr.y..pr.y + pr.h {
        for xx in pr.x..pr.x + pr.w {
            let sx = (((xx as f32 / z + v.ox - d.ox) * d.zoom).round()) as i32;
            let sy = (((yy as f32 / z + v.oy - d.oy) * d.zoom).round()) as i32;
            a.screen.px[(yy * a.screen.stride + xx) as usize] = if rect_contains(pr, sx, sy) {
                d.saved.px[(sy * d.saved.stride + sx) as usize]
            } else {
                255
            };
        }
    }
    canvas_reset_clip(&mut a.screen);
    app_invalidate(a, pr, RefreshMode::Fast);
}
pub fn mapview_background_done(v: &mut MapView,id:&str, ok: bool) {
    if v.open && v.scope == MapScope::One && v.id.as_str()==id && v.layout == MapLayout::Running {
        if ok {
            v.job_done = true;
        } else {
            v.layout = MapLayout::Seed;
            v.job_done = false;
            v.needs_redraw = true;
        }
    }
}
/// The Graph of all notebooks' layout child (BgKind::GraphLayoutAll) ended: its positions are adopted at the
/// next quiet tick (mapview_tick). A notebook's own layout child never ends All's. The graph-all.ini kept in
/// memory is forgotten whether All is shown or not (closed, or one notebook picked): the child wrote the file,
/// and the next open of All reads it.
pub fn mapview_all_background_done(v: &mut MapView, ok: bool) {
    if ok {
        mapview_forget_all_ini();
    }
    if v.open && v.scope == MapScope::All && v.layout == MapLayout::Running {
        if ok {
            v.job_done = true;
        } else {
            v.layout = MapLayout::Seed;
            v.job_done = false;
            v.needs_redraw = true;
        }
    }
}
// The dot a moved view is anchored on while the layout under it changes: the selected one when it is
// drawn, else the drawn dot nearest the plot's centre; with its world point.
fn view_anchor(v: &MapView) -> Option<(usize, f32, f32)> {
    if v.selected >= 0 {
        if let Some((x, y)) = location(v, v.selected as usize) {
            return Some((v.selected as usize, x, y));
        }
    }
    let r = plot(v);
    let (cx, cy) = ((r.x + r.w / 2) as f32 / v.zoom + v.ox, (r.y + r.h / 2) as f32 / v.zoom + v.oy);
    let mut best: Option<(f32, usize, f32, f32)> = None;
    for i in 0..v.g.nodes.len() {
        if let Some((x, y)) = location(v, i) {
            let d = (x - cx).hypot(y - cy);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i, x, y));
            }
        }
    }
    best.map(|b| (b.1, b.2, b.3))
}
pub fn mapview_tick(v: &mut MapView, _a: &mut App, now: u32) -> MapResult {
    if v.open && v.job_done && v.drag.is_none() && now.wrapping_sub(v.last_input_ms) >= 500 && v.scope == MapScope::All {
        // The child's positions are kept positions: what changed here meanwhile (a notebook read, a link) is
        // placed beside them, never thrown away.
        let mut ini = GraphAllIni::default();
        if graph_all_ini_read_path(&graph_all_ini_path(), &mut ini) == 0 {
            let anchor = if v.view_touched { anchor_key(v) } else { None };
            v.all_ini = ini;
            all_ini_keep(&v.all_ini);
            graph_all_apply_ini(&mut v.g, &v.all_ini);
            graph_place_new(&mut v.g, &mut work_pump);
            if v.mode == GraphMode::Around {
                around(v, v.centre);
            }
            if v.view_touched {
                // (the groups' new shapes arranged again; the dot looked at stays under the same point)
                rearrange(v);
                anchor_put(v, anchor);
            } else {
                refit(v);
            }
            v.layout = MapLayout::Done;
        } else {
            v.layout = MapLayout::Seed;
        }
        v.needs_redraw = true;
        v.job_done = false;
    }
    if v.open && v.job_done && v.drag.is_none() && now.wrapping_sub(v.last_input_ms) >= 500 {
        let mut ini = GraphIni::default();
        if graph_ini_read(v.id.as_str(), &mut ini) == 0 {
            // A view the user moved keeps the dot they were looking at under the same point;
            // otherwise the finished layout is fitted, as the seed was.
            let anchor = if v.view_touched { view_anchor(v) } else { None };
            v.ini = ini;
            graph_apply_ini(&mut v.g, &v.ini);
            graph_place_new(&mut v.g, &mut work_pump);
            if v.mode == GraphMode::Around {
                around(v, v.centre);
            }
            match anchor {
                None => default_fit(v),
                Some((i, x, y)) => {
                    if let Some((nx, ny)) = location(v, i) {
                        v.ox += nx - x;
                        v.oy += ny - y;
                    }
                }
            }
            v.layout = MapLayout::Done;
            v.needs_redraw = true;
        } else {
            v.layout = MapLayout::Seed;
            v.needs_redraw = true;
        }
        v.job_done = false;
    }
    MapResult::None
}
// The Graph of all notebooks built again (the index learned more, a page was named), every dot it had kept
// where it was: the new pages and notebooks placed beside them. False when it could not be built (the old
// one stays).
fn rebuild_all(v: &mut MapView, a: &mut App, nb: &NotebookInfo, nav: &Nav, open_pid: u32) -> bool {
    save(v);
    let picked = picked_keys(v);
    // (a moved view of View: All: the dot looked at, kept under its point once the groups are arranged again)
    let look = if v.view_touched && v.mode == GraphMode::All { anchor_key(v) } else { None };
    let old = std::mem::take(&mut v.g);
    let keep = (std::mem::take(&mut v.node_names), std::mem::take(&mut v.book_names));
    let selected = (v.selected >= 0).then(|| (node_notebook_of(&old, v.selected as usize), old.nodes[v.selected as usize].pid));
    let centre = (v.centre >= 0 && (v.centre as usize) < old.nodes.len()).then(|| (node_notebook_of(&old, v.centre as usize), old.nodes[v.centre as usize].pid));
    v.g = old.clone();
    if build_all(v, nb, nav, open_pid) != 0 || !layout_all(v, a) {
        v.g = old;
        (v.node_names, v.book_names) = keep;
        return false;
    }
    let find = |g: &GraphModel, k: Option<(FixedStr<STORE_ID_LEN>, u32)>| k.map_or(-1, |(id, pid)| g.books.iter().position(|b| *b == id).map_or(-1, |b| graph_node_in(g, b as u16, pid)));
    v.selected = find(&v.g, selected);
    v.centre = find(&v.g, centre);
    picked_find(v, &picked);
    let was_around = v.mode == GraphMode::Around;
    if was_around && !around(v, v.centre) {
        v.mode = GraphMode::All;
    }
    // (View: All: the groups arranged again for the new model; an untouched view is its fit (refit: for the plot it was
    // arranged for, whatever is selected), a moved one keeps its dot; Adjacent turned to View: All, its centre gone, is
    // fitted, as the View button's turn is)
    if v.mode == GraphMode::All {
        if was_around {
            default_fit(v);
        } else if v.view_touched {
            rearrange(v);
            anchor_put(v, look);
        } else {
            refit(v);
        }
    }
    save(v);
    v.page_totals = library_totals(nb);
    v.index_built_ms = now_ms();
    v.needs_redraw = true;
    true
}
fn node_notebook_of(g: &GraphModel, i: usize) -> FixedStr<STORE_ID_LEN> {
    g.books.get(g.nodes[i].book as usize).copied().unwrap_or_default()
}
/// The Graph of all notebooks while it is open and untouched: when the library index has learned more (its
/// first build reading notebook after notebook, another version's changes), the model is built again and the
/// new nodes join beside the kept ones (at most every 2 s while the index is first being built, so the
/// screen is not refreshed for every notebook read). True when it was drawn again.
pub fn mapview_library_refresh(v: &mut MapView, a: &mut App, nb: &NotebookInfo, nav: &Nav, now: u32) -> bool {
    if !v.open || v.list || v.drag.is_some() || v.layout == MapLayout::Running
        || now.wrapping_sub(v.last_input_ms) < 500 || libindex_generation() == v.index_gen {
        return false;
    }
    if v.scope == MapScope::One {
        // (one notebook's view: only the panel's library totals come from the index)
        v.index_gen = libindex_generation();
        let totals = library_totals(nb);
        if totals != v.page_totals {
            v.page_totals = totals;
            v.needs_redraw = true;
        }
        return v.needs_redraw;
    }
    if libindex_building().is_some() && now.wrapping_sub(v.index_built_ms) < 2000 {
        return false;
    }
    let before = (graph_gen(&v.g), v.g.nodes.len(), v.left_out, v.broken);
    let open_pid = v.open_pid;
    if !rebuild_all(v, a, nb, nav, open_pid) {
        v.index_gen = libindex_generation(); // (not tried again until it learns more)
        return false;
    }
    if before == (graph_gen(&v.g), v.g.nodes.len(), v.left_out, v.broken) && libindex_building().is_some() {
        v.needs_redraw = false;
    }
    if !v.view_touched {
        refit(v);
    }
    v.needs_redraw
}
pub fn mapview_rebuild(v: &mut MapView, a: &mut App, nb: &NotebookInfo, nav: &Nav, open_pid: u32) -> bool {
    if v.scope == MapScope::All {
        return rebuild_all(v, a, nb, nav, open_pid);
    }
    if v.other.is_some() {
        return false;
    }
    save(v);
    let mut g = GraphModel::default();
    if graph_build(&mut g, nb, &nav_for_graph(nav), open_pid, true) != 0 {
        return false;
    }
    let picked = picked_keys(v);
    let primary = (v.selected >= 0 && (v.selected as usize) < v.g.nodes.len()).then(|| v.g.nodes[v.selected as usize].pid);
    // save kept every dot the user has seen in v.ini, so layout starts from them: a rename moves
    // nothing but a dot that grew into its neighbour, and a new link only its far ends' neighbours.
    let old = std::mem::replace(&mut v.g, g);
    if !layout(v, a) {
        v.g = old;
        return false;
    }
    // (the selection found again by page: a page added before it moved its index)
    v.selected = primary.map_or(-1, |pid| graph_node_of(&v.g, pid));
    picked_find(v, &picked);
    if v.mode == GraphMode::Around {
        around(v, v.centre);
    }
    save(v);
    v.needs_redraw = true;
    true
}
// The page labels and names the last render drew over a link line while another of their spots was free (label_free,
// name_free: tested against every label and name drawn, so free then too) and covered none. The render's own flag
// (forced) plays no part.
fn labels_cut(v: &MapView) -> usize {
    let pr = plot(v);
    let lines = edge_grid(v, pr);
    let grid = if v.scope == MapScope::All { dot_grid(v) } else { DotGrid::default() };
    let pages = v.label_nodes.iter().filter(|&&(i, r, _)| {
        let Some((x, y)) = location(v, i).map(|p| screen_point(v, p)) else { return false };
        lines.crosses(r) && label_spots(x, y, dot_r(v, i), r.w, r.h).iter().any(|&s| s != r && label_free(v, &grid, pr, i, s, Some(r)) && !lines.crosses(s))
    }).count();
    let bands = name_bands(v, pr);
    let groups = graph_groups(&v.g);
    let names = v.caption_list.iter().zip(&v.caption_spots).filter(|&(&(b, r, _, _), &(spots, comp))| {
        lines.crosses(r) && spots.iter().flatten().any(|&s| s != r && !lines.crosses(s)
            && name_free(v, &grid, pr, &bands, b, s, Some(r), |i| name_names(v, &groups, b, comp, i)))
    }).count();
    pages + names
}
// The page labels the last render drew nearer another dot than their own (dot edge to label, px).
fn labels_far(v: &MapView) -> usize {
    let gap = |j: usize, r: Rect| -> Option<f32> {
        let (cx, cy) = screen_point(v, location(v, j)?);
        let (nx, ny) = (cx.clamp(r.x as f32, (r.x + r.w) as f32), cy.clamp(r.y as f32, (r.y + r.h) as f32));
        Some((cx - nx).hypot(cy - ny) - dot_r(v, j))
    };
    v.label_nodes.iter().filter(|&&(i, r, _)| {
        let own = gap(i, r).unwrap_or(f32::MAX);
        (0..v.g.nodes.len()).any(|j| j != i && gap(j, r).is_some_and(|d| d <= own))
    }).count()
}
pub fn mapview_probe(v: &MapView, key: &str, out: &mut String) -> bool {
    out.clear();
    match key {
        "" => out.push_str(if v.open { "graph" } else { "0" }),
        "stats"=>{let here=if v.scope==MapScope::All{v.list_pages.len()}else{v.pages.len()};
            out.push_str(&format!("{} {} {} {} {}",v.g.nodes.iter().filter(|n|n.linked).count()+live_anchors(v),orphan_count(v),v.link_count,here,v.page_totals.map_or(0,|p|p.0)));},
        // (the view button's word: all or adjacent; touched when the view was moved since it was fitted)
        "view"=>out.push_str(if v.mode==GraphMode::Around{"adjacent"}else{"all"}),
        "touched"=>out.push_str(if v.view_touched{"1"}else{"0"}),
        // (how many nodes are selected, and their page numbers in order)
        "selection"=>out.push_str(&selection_count(v).to_string()),
        "selection.pages"=>{let mut p:Vec<usize>=(0..v.g.nodes.len()).filter(|&i|is_selected(v,i)).map(|i|page_number(v,i)).collect();p.sort_unstable();out.push_str(&p.iter().map(|n|n.to_string()).collect::<Vec<_>>().join(" "));},
        // (the drawn dots as <notebook id>:<page id>, sorted: the Graph of all notebooks' pages repeat page ids)
        "visible.ids"=>{let mut ids:Vec<String>=v.g.nodes.iter().enumerate().filter(|(i,_)|location(v,*i).is_some()).map(|(i,n)|format!("{}:{}",node_notebook(v,i).as_str(),n.pid)).collect();ids.sort();out.push_str(&ids.join(" "));},
        "visible"=>{let mut ids:Vec<_>=v.g.nodes.iter().enumerate().filter(|(i,_)|location(v,*i).is_some()).map(|(_,n)|n.pid).collect();ids.sort_unstable();out.push_str(&ids.iter().map(|p|p.to_string()).collect::<Vec<_>>().join(" "));},
        "nodes" => out.push_str(&v.g.nodes.len().to_string()),
        "edges" => out.push_str(&v.g.edges.len().to_string()),
        "force" => out.push_str(&v.g.force.len().to_string()),
        "satellites" => out.push_str(
            &v.g.nodes
                .iter()
                .filter(|n| n.tier == GraphTier::Satellite)
                .count()
                .to_string(),
        ),
        "tray" => out.push_str(&v.g.tray.len().to_string()),
        // (the footer's: pages without a link)
        "orphans" => out.push_str(&v.g.nodes.iter().filter(|n| !n.linked).count().to_string()),
        "selected" => {
            if v.selected >= 0 {
                out.push_str(&page_number(v, v.selected as usize).to_string());
            }
        }
        // (2.0.0-beta.2) all or one (past the caps); the notebook shown; the Graph of all notebooks'
        // notebooks, captions drawn, broken links and whether the index is still first being built
        "scope" => out.push_str(if v.scope == MapScope::All { "all" } else { "one" }),
        "scope.id" => out.push_str(v.id.as_str()),
        "books" => out.push_str(&v.g.books.len().to_string()),
        "captions" => out.push_str(&v.captions.to_string()),
        // (2.4.0, View: All of every notebook, from the last render: the notebooks it was to name, those it did not
        // name, sorted by name and joined by |, and the K-th name drawn as x y w h, its spot and its notebook's name)
        "islands" => out.push_str(&v.caption_want.len().to_string()),
        "captions.missing" => {
            let mut gone: Vec<&str> = v.caption_want.iter().filter(|b| !v.caption_list.iter().any(|c| c.0 == **b))
                .filter_map(|&b| v.book_names.get(b as usize).map(|s| s.as_str())).collect();
            gone.sort_unstable();
            out.push_str(&gone.join("|"));
        }
        // (overlapping pairs of labels and names, those not wholly inside the plot, names on a dot)
        "labels.faults" => {
            let pr = plot(v);
            let overlaps: usize = (0..v.labels.len()).map(|k| v.labels[k + 1..].iter().filter(|&&b| rect_overlaps(v.labels[k], b)).count()).sum();
            let off = v.labels.iter().filter(|&&l| rect_intersect(l, pr) != l).count();
            let grid = dot_grid(v);
            let dots = v.caption_list.iter().filter(|c| grid.hits(c.1, None)).count();
            out.push_str(&format!("{overlaps} {off} {dots}"));
        }
        // (page labels and names over a link line where a free spot covered none: 0; those over one for want of such a
        // spot)
        "labels.cut" => out.push_str(&labels_cut(v).to_string()),
        "labels.forced" => out.push_str(&(v.label_nodes.iter().filter(|l| l.2).count() + v.caption_list.iter().filter(|c| c.3).count()).to_string()),
        // (page labels nearer another dot than their own: 0)
        "labels.far" => out.push_str(&labels_far(v).to_string()),
        // (the notebook a tap on its name fitted the view to; the arrangement's rows, each its notebooks' ids)
        "fitted" => out.push_str(v.name_fit.as_ref().map_or("", |id| id.as_str())),
        "rows" => {
            let ids: Vec<&str> = v.arr.cards.iter().map(|d| v.g.books.get(d.book as usize).map_or("", |b| b.as_str())).collect();
            out.push_str(&ids.chunks(v.arr.per_row.max(1)).map(|r| r.join(",")).collect::<Vec<_>>().join(" | "));
        }
        "broken" => out.push_str(&v.broken.to_string()),
        "building" => out.push_str(if libindex_building().is_some() { "1" } else { "0" }),
        "selected.id" => {
            if v.selected >= 0 {
                out.push_str(node_notebook(v, v.selected as usize).as_str());
            }
        }
        "list" => out.push_str(if v.list{"1"}else{"0"}),
        // (the Index's tabs drawn: graph list pages, or graph alone when opened from the Library)
        "tabs" => out.push_str(if no_notebook(v) { "graph" } else { "graph list pages" }),
        "no_notebook" => out.push_str(if no_notebook(v) { "1" } else { "0" }),
        // (anchors: other notebooks' pages; foreign counts those whose page is there)
        "foreign"=>out.push_str(&live_anchors(v).to_string()),
        "anchors"=>out.push_str(&v.foreign.len().to_string()),
        "anchors.in"=>out.push_str(&v.foreign.iter().filter(|f|f.inc).count().to_string()),
        "anchors.broken"=>out.push_str(&v.foreign.iter().filter(|f|f.broken).count().to_string()),
        "mode" => out.push_str(if v.mode == GraphMode::All { "all" } else { "around" }),
        "layout" => out.push_str(match v.layout {
            MapLayout::Seed => "seed",
            MapLayout::Running => "running",
            MapLayout::Done => "done",
        }),
        "labels" => out.push_str(&v.labels.len().to_string()),
        "zoom" => out.push_str(&format!("{:.2}", v.zoom)),
        _ => {
            if let Some(id) = key.strip_prefix("name.") {
                // Notebook ID's name in the last render: x y w h and its spot; empty when it was not drawn.
                let b = v.g.books.iter().position(|b| *b == id).map(|b| b as u16);
                if let Some(&(_, r, spot, _)) = v.caption_list.iter().find(|c| Some(c.0) == b) {
                    out.push_str(&format!("{} {} {} {} {}", r.x, r.y, r.w, r.h, SPOT_WORDS[spot as usize % 8]));
                }
            } else if let Some(k) = key.strip_prefix("caption.").and_then(|s| s.parse::<usize>().ok()) {
                // Name K (from 1, in the order they were placed): x y w h, its spot, its notebook's name.
                if let Some(&(b, r, spot, _)) = k.checked_sub(1).and_then(|k| v.caption_list.get(k)) {
                    out.push_str(&format!("{} {} {} {} {} {}", r.x, r.y, r.w, r.h, SPOT_WORDS[spot as usize % 8],
                        v.book_names.get(b as usize).map_or("", |s| s.as_str())));
                }
            } else if let Some(k) = key.strip_prefix("anchor.").and_then(|s| s.parse::<usize>().ok()) {
                // Anchor K (from 1): `out`, `in` or `both`, then ` gone` for a broken one, then its target.
                if let Some(f) = k.checked_sub(1).and_then(|k| v.foreign.get(k)) {
                    out.push_str(match (f.out, f.inc) { (true, true) => "both", (true, false) => "out", _ => "in" });
                    if f.broken {out.push_str(" gone");}
                    out.push(' ');
                    out.push_str(f.target.as_str());
                }
            } else if let Some(spec) = key.strip_prefix("node.") {
                let i = node_spec(v, spec);
                if i >= 0 {
                    let n = v.g.nodes[i as usize];
                    let p = location(v, i as usize).map(|p| screen_point(v, p));
                    let (x, y) = p.unwrap_or((0.0, 0.0));
                    out.push_str(&format!(
                        "{} {:.0} {:.0} {:.0} {}",
                        match n.tier {
                            GraphTier::Force => "force",
                            GraphTier::Satellite => "satellite",
                            GraphTier::Tray => "tray",
                            GraphTier::Hidden => "hidden",
                        },
                        n.r * v.zoom,
                        x,
                        y,
                        p.is_some() as i32
                    ));
                }
            } else if let Some(xy) = key.strip_prefix("ui_at.") {
                let Some((x, y)) = xy
                    .split_once('.')
                    .and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))
                else {
                    return false;
                };
                match hit(v, x, y) {
                    Some(MapHitKind::Node(i)) => out.push_str(&format!("node.{}", v.g.nodes[i].pid)),
                    Some(MapHitKind::Link(i)) => out.push_str(&format!("link.{}", i+1)),
                    Some(MapHitKind::Anchor(i)) => out.push_str(&format!("anchor.{}", i+1)),
                    Some(MapHitKind::Name(b)) => out.push_str(&format!("name.{}", v.g.books.get(b as usize).map_or("", |id| id.as_str()))),
                    Some(MapHitKind::Control(id)) => out.push_str(match id {
                        BACK => "back",
                        GRAPH => "graph",
                        LIST => "list",
                        PAGES => "pages",
                        VIEW => "view",
                        OPEN => "card.open",
                        ADJACENT => "card.adjacent",
                        RENAME => "card.rename",
                        _ => "tray.show",
                    }),
                    None => {}
                }
            } else {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    // The Notebook chip is gone (the owner's ruling of 2026-11-03, "remove it"): where it was, under the Index's
    // tabs at the left, there is no control, and a tap there selects nothing and changes no scope or view.
    fn assert_no_notebook_chip(v: &mut MapView, a: &mut App, nav: &Nav) {
        let (x, y) = (u(400.0) as f32, gui_status_h() as f32 + u(215.0) as f32);
        assert!(!matches!(hit(v, x, y), Some(MapHitKind::Control(_))), "a control where the Notebook chip was");
        let (scope, mode, id, list) = (v.scope, v.mode, v.id, v.list);
        let down = InEvent { type_: InType::TouchDown, x, y, t_ms: 100, ..Default::default() };
        let up = InEvent { type_: InType::TouchUp, x, y, t_ms: 150, ..Default::default() };
        mapview_pointer(v, a, nav, 0, &down);
        assert_eq!(mapview_pointer(v, a, nav, 2, &up), MapResult::None);
        assert_eq!((v.scope, v.mode, v.id, v.list), (scope, mode, id, list));
        let mut out = String::new();
        assert!(!mapview_probe(v, "menu", &mut out) && !mapview_probe(v, "menu.rows", &mut out));
        for name in ["scope", "scope.all", "scope.this", "scope.other"] {
            assert!(mapview_control_point(v, name).is_none(), "{name}");
        }
    }
    fn view(w: i32, h: i32, n: u32, linked: bool) -> (MapView, Nav) {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut nb = NotebookInfo::default();
        nb.page_ids = (1..=n).collect();
        let mut nav = Nav::default();
        nav_init(&mut nav);
        if linked {
            nav_set_name(&mut nav, 1, "Start");
            nav_set_name(&mut nav, 2, "Destination");
            nav_link_set(&mut nav, 1, 5, "p2");
        }
        let mut v = MapView {
            open: true,
            w,
            h,
            selected: -1,
            centre: -1,
            ..Default::default()
        };
        v.pages = nb.page_ids.clone();
        assert_eq!(graph_build(&mut v.g, &nb, &nav, if linked { 1 } else { 0 }, true), 0);
        assert!(graph_layout(&mut v.g, &mut || {}));
        assert!(reserve(&mut v.hits, n as usize + 32));
        assert!(reserve(&mut v.labels, n as usize));
        default_fit(&mut v);
        (v, nav)
    }
    #[test]
    fn fitted_nodes_and_labels_stay_in_the_viewport() {
        for (w, h) in [(1860, 2480), (2480, 1860)] {
            let (mut v, nav) = view(w, h, 4, true);
            v.selected = 1;
            default_fit(&mut v);
            let mut c = Canvas::default();
            canvas_init(&mut c, w, h);
            render(&mut v, &mut c, &nav);
            assert!((0.25..=6.0).contains(&v.zoom));
            assert!(v.labels.len() >= 2);
            for (i, &a) in v.labels.iter().enumerate() {
                assert_eq!(rect_intersect(a, plot(&v)), a);
                assert!(!v.labels[i + 1..].iter().any(|&b| rect_overlaps(a, b)));
            }
            for &i in &v.g.force {
                assert!(rect_overlaps(visible_rect(&v, i as usize), plot(&v)));
            }
        }
    }
    #[test]
    fn an_open_selected_dot_keeps_both_its_pattern_and_rings() {
        let (mut v, nav) = view(1860, 2480, 2, true);
        v.selected = 0;
        let mut c = Canvas::default();
        canvas_init(&mut c, v.w, v.h);
        render(&mut v, &mut c, &nav);
        let n = v.g.nodes[0];
        let (x, y) = screen_point(&v, (n.x, n.y));
        let r = n.r * v.zoom;
        let pixel = |xx: f32| c.px[y.round() as usize * c.stride as usize + xx.round() as usize];
        // Hollowing an outer ring used to erase the inner one and all of the dither.
        assert_eq!(pixel(x + r - 1.0), 0);
        assert_eq!(pixel(x + r + 5.0), 0);
        let inside = Rect { x: x.round() as i32 - 10, y: y.round() as i32 - 10, w: 20, h: 20 };
        let mut black = 0;
        for yy in inside.y..inside.y + inside.h {
            for xx in inside.x..inside.x + inside.w {
                black += (c.px[(yy * c.stride + xx) as usize] == 0) as i32;
            }
        }
        assert!(black > 0 && black < 400);
    }
    #[test]
    fn pan_and_pinch_preserve_the_world_anchor_and_settle_on_release() {
        let (mut v,nav)=view(1860,2480,4,true);
        let mut a=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut a.screen,a.w,a.h);
        mapview_draw(&mut v,&mut a,&nav,Rect::new(0,0,1860,2480));
        let (z,ox,oy)=(v.zoom,v.ox,v.oy);
        mapview_pointer(&mut v,&mut a,&nav,0,&InEvent{x:900.0,y:1000.0,t_ms:0,..Default::default()});
        mapview_pointer(&mut v,&mut a,&nav,1,&InEvent{x:1100.0,y:1100.0,t_ms:200,..Default::default()});
        assert!((v.ox-(ox-200.0/z)).abs()<0.001);assert!((v.oy-(oy-100.0/z)).abs()<0.001);
        mapview_pointer(&mut v,&mut a,&nav,2,&InEvent{x:1100.0,y:1100.0,t_ms:240,..Default::default()});
        assert!(v.drag.is_none());
        v.zoom=1.0;v.ox=0.0;v.oy=0.0;
        mapview_pinch(&mut v,&mut a,&InEvent{type_:InType::PinchBegin,x:800.0,y:1000.0,x2:1000.0,y2:1000.0,t_ms:300,..Default::default()});
        mapview_pinch(&mut v,&mut a,&InEvent{type_:InType::PinchMove,x:700.0,y:1000.0,x2:1100.0,y2:1000.0,t_ms:500,..Default::default()});
        assert_eq!(v.zoom,2.0);assert!((v.ox+900.0/v.zoom-900.0).abs()<0.001);assert!((v.oy+1000.0/v.zoom-1000.0).abs()<0.001);
        mapview_pinch(&mut v,&mut a,&InEvent{type_:InType::PinchEnd,t_ms:540,..Default::default()});
        assert!(v.drag.is_none()&&v.needs_redraw);
    }
    #[test]
    fn a_pen_tap_that_slides_a_little_still_selects_its_dot() {
        let (mut v,nav)=view(1860,2480,4,true);
        let mut a=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut a.screen,a.w,a.h);
        mapview_draw(&mut v,&mut a,&nav,Rect::new(0,0,1860,2480));
        let i=(0..v.g.nodes.len()).find(|&i| v.g.nodes[i].linked && i as i32!=v.selected).unwrap();
        let n=v.g.nodes[i];let (x,y)=screen_point(&v,(n.x,n.y));
        // ~2 mm of slide, as a pen tip does on a tap: still the dot's tap, not a pan.
        mapview_pointer(&mut v,&mut a,&nav,0,&InEvent{x,y,t_ms:0,..Default::default()});
        mapview_pointer(&mut v,&mut a,&nav,1,&InEvent{x:x+18.0,y:y+12.0,t_ms:60,..Default::default()});
        mapview_pointer(&mut v,&mut a,&nav,2,&InEvent{x:x+18.0,y:y+12.0,t_ms:90,..Default::default()});
        assert_eq!(v.selected,i as i32);
        assert!(!v.view_touched);
    }
    #[test]
    fn background_completion_belongs_only_to_its_notebook() {
        let mut v=MapView{open:true,layout:MapLayout::Running,..Default::default()};v.id.set("B");
        mapview_background_done(&mut v,"A",true);assert!(!v.job_done);assert_eq!(v.layout,MapLayout::Running);
        mapview_background_done(&mut v,"A",false);assert_eq!(v.layout,MapLayout::Running);
        mapview_background_done(&mut v,"B",true);assert!(v.job_done);
    }
    #[test]
    fn failed_open_and_pending_seed_never_replace_a_finished_cache() {
        let root=std::env::temp_dir().join(format!("grimoire-map-cache-{}",std::process::id()));
        store_init(root.to_str().unwrap());let mut nb=NotebookInfo::default();assert_eq!(store_create("Map","",PAPER_BLANK,&mut nb),0);
        let mut path=String::new();assert_eq!(graph_ini_path(nb.id.as_str(),&mut path),0);
        let original=b"# Grimoire graph\ngen=12345678\npos.1=1234,876\npin.1=1\nfuture=kept\n";
        assert_eq!(write_file_atomic(&path,original),0);
        let mut failed=MapView{id:nb.id,..Default::default()};mapview_close(&mut failed);
        assert_eq!(read_file(&path).unwrap(),original);
        let (mut v,_)=view(1860,2480,2,true);v.id=nb.id;v.layout=MapLayout::Running;
        let mut before=GraphIni::default();assert_eq!(graph_ini_read(nb.id.as_str(),&mut before),0);
        v.mode=GraphMode::Around;v.ini.show_unlinked=false;save(&mut v);
        let mut after=GraphIni::default();assert_eq!(graph_ini_read(nb.id.as_str(),&mut after),0);
        assert_eq!(after.pos,before.pos);assert_eq!(after.pins,before.pins);assert_eq!(after.unknown,before.unknown);
        assert_eq!(after.mode,GraphMode::Around);assert!(!after.show_unlinked);
        mapview_close(&mut v);graph_ini_read(nb.id.as_str(),&mut after);assert_eq!(after.pos,before.pos);
        std::fs::remove_file(&path).unwrap();
        let (mut seed,_)=view(1860,2480,2,true);seed.id=nb.id;seed.layout=MapLayout::Running;save(&mut seed);
        graph_ini_read(nb.id.as_str(),&mut after);assert!(after.pos.is_empty()&&!after.has_gen);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cached_map_layout_survives_close_reopen_completion_and_close() {
        let root=std::env::temp_dir().join(format!("grimoire-map-reopen-{}",std::process::id()));
        store_init(root.to_str().unwrap());let mut nb=NotebookInfo::default();assert_eq!(store_create("Map","",PAPER_BLANK,&mut nb),0);
        nb.page_ids=(1..=400).collect();nb.next_page_id=401;assert_eq!(store_save_info(&mut nb),0);
        let mut nav=Nav::default();nav_init(&mut nav);for pid in 1..400{assert_eq!(nav_link_set(&mut nav,pid,1,&format!("p{}",pid+1)),0);}
        assert_eq!(nav_save_links(nb.id.as_str(),&mut nav,&nb),0);
        let mut a=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut a.screen,a.w,a.h);
        let mut v=MapView{id:nb.id,open:true,w:a.w,h:a.h,..Default::default()};v.pages=nb.page_ids.clone();
        assert_eq!(graph_build(&mut v.g,&nb,&nav,1,true),0);assert_eq!(v.g.force.len(),400);
        assert!(layout(&mut v,&mut a));assert_eq!(v.layout,MapLayout::Running);assert_eq!(v.g.laid,GraphLaid::Seed);
        mapview_close(&mut v);
        assert!(mapview_open(&mut v,&mut a,&nb,&nav,1,false));assert_eq!(v.layout,MapLayout::Running);
        let until=now_ms().wrapping_add(10000);
        while bg_busy() && (now_ms().wrapping_sub(until) as i32)<0 {
            let mut kind=-1;let mut id=FixedStr::new();let result=bg_poll_job(Some(&mut kind),Some(&mut id));
            if kind==BgKind::GraphLayout as i32 {mapview_background_done(&mut v,id.as_str(),result>0);}
            sleep_ms(2);
        }
        assert!(!bg_busy());assert!(v.job_done);
        mapview_tick(&mut v,&mut a,now_ms().wrapping_add(600));assert_eq!(v.layout,MapLayout::Done);
        let mut before=GraphIni::default();graph_ini_read(nb.id.as_str(),&mut before);assert_eq!(before.pos.len(),400);
        mapview_close(&mut v);let mut after=GraphIni::default();graph_ini_read(nb.id.as_str(),&mut after);
        assert_eq!(after.pos,before.pos);assert_eq!(after.gen,before.gen);
        std::fs::remove_dir_all(root).unwrap();
    }
    // The Graph of all notebooks' layout child: its completion is All's (a notebook's own layout child, whatever
    // its id string, never ends it), and its positions are adopted as kept positions, so a model that changed
    // while it ran (a notebook read meanwhile) has the difference placed beside them.
    #[test]
    fn all_completion_is_alls_and_a_changed_model_is_placed_incrementally() {
        let mut v=MapView{open:true,scope:MapScope::All,layout:MapLayout::Running,..Default::default()};
        mapview_background_done(&mut v,"",true);assert!(!v.job_done);
        let same=v.id.as_str().to_string();mapview_background_done(&mut v,&same,true);assert!(!v.job_done);
        mapview_all_background_done(&mut v,true);assert!(v.job_done);
        let mut one=MapView{open:true,layout:MapLayout::Running,..Default::default()};
        mapview_all_background_done(&mut one,true);assert!(!one.job_done);
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-all-job-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        let mk=|name:&str,n:u32,chain:bool|{let mut nb=NotebookInfo::default();assert_eq!(store_create(name,"",PAPER_BLANK,&mut nb),0);
            nb.page_ids=(1..=n).collect();nb.next_page_id=n+1;assert_eq!(store_save_info(&mut nb),0);
            let mut nav=Nav::default();nav_init(&mut nav);
            if chain {for pid in 1..n{assert_eq!(nav_link_set(&mut nav,pid,1,&format!("p{}",1+(pid*7+3)%n)),0);assert_eq!(nav_link_set(&mut nav,pid,2,&format!("p{}",pid+1)),0);}assert_eq!(nav_save_links(nb.id.as_str(),&mut nav,&nb),0);}
            (nb,nav)};
        // Two notebooks of 200 linked pages: 400, past what lays out in the app's process.
        let (a,anav)=mk("A",200,true);let _b=mk("B",200,true);
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        let mut v=MapView::default();
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.scope,MapScope::All);assert_eq!(v.g.nodes.len(),400);assert_eq!(v.g.books.len(),2);
        assert_eq!(v.layout,MapLayout::Running);
        assert!(bg_pending(BgKind::GraphLayoutAll,""));
        // A third notebook comes while the child runs (its pages chained: a new component).
        let _c=mk("C",30,true);
        let until=now_ms().wrapping_add(20000);
        while bg_busy() && (now_ms().wrapping_sub(until) as i32)<0 {
            let mut kind=-1;let result=bg_poll_job(Some(&mut kind),None);
            if kind==BgKind::GraphLayoutAll as i32 {mapview_all_background_done(&mut v,result>0);}
            if kind==BgKind::GraphLayout as i32 {mapview_background_done(&mut v,"",result>0);}
            sleep_ms(2);
        }
        assert!(v.job_done);
        mapview_tick(&mut v,&mut app,now_ms().wrapping_add(600));
        assert_eq!(v.layout,MapLayout::Done);
        let kept: Vec<(FixedStr<STORE_ID_LEN>,u32,u32,u32)> = v.g.nodes.iter().map(|n|(v.g.books[n.book as usize],n.pid,n.x.to_bits(),n.y.to_bits())).collect();
        assert!(v.g.nodes.iter().all(|n|n.placed));
        // The index learns of C: the model is built again, C's pages placed as a block, no kept dot moving.
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        assert!(mapview_library_refresh(&mut v,&mut app,&a,&anav,now_ms().wrapping_add(5000)));
        assert_eq!(v.g.books.len(),3);assert_eq!(v.g.nodes.len(),430);
        assert!(v.g.nodes.iter().all(|n|n.placed));
        for (id,pid,x,y) in kept {
            let i=node_spec(&v,&format!("{}:{pid}",id.as_str()));assert!(i>=0);let i=i as usize;
            assert_eq!((v.g.nodes[i].x.to_bits(),v.g.nodes[i].y.to_bits()),(x,y));
        }
        assert_eq!(v.layout,MapLayout::Done,"a new notebook is placed as a block: the library is not laid out again");
        mapview_close(&mut v);
        let mut back=GraphAllIni::default();
        assert_eq!(graph_all_ini_read_path(&graph_all_ini_path(),&mut back),0);
        assert_eq!(back.pos.len(),430);
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }
    // All's layout child that ends while the Graph is closed, or shows one notebook, wrote graph-all.ini: the next
    // open of All reads it (not the copy kept from before the child ran), so it shows the child's layout and lays
    // nothing out again.
    #[test]
    fn an_all_child_that_ends_while_all_is_not_shown_is_read_at_the_next_open() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-all-closed-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        let mk=|name:&str,n:u32|{let mut nb=NotebookInfo::default();assert_eq!(store_create(name,"",PAPER_BLANK,&mut nb),0);
            nb.page_ids=(1..=n).collect();nb.next_page_id=n+1;assert_eq!(store_save_info(&mut nb),0);
            let mut nav=Nav::default();nav_init(&mut nav);
            for pid in 1..n{assert_eq!(nav_link_set(&mut nav,pid,1,&format!("p{}",1+(pid*7+3)%n)),0);assert_eq!(nav_link_set(&mut nav,pid,2,&format!("p{}",pid+1)),0);}
            assert_eq!(nav_save_links(nb.id.as_str(),&mut nav,&nb),0);
            (nb,nav)};
        // Two notebooks of 200 linked pages: 400, past what lays out in the app's process.
        let (a,anav)=mk("A",200);let _b=mk("B",200);
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        // (the child run to its end, its completion handed to the view as the app does)
        let finish=|v:&mut MapView|{
            let until=now_ms().wrapping_add(20000);
            while bg_busy() && (now_ms().wrapping_sub(until) as i32)<0 {
                let mut kind=-1;let result=bg_poll_job(Some(&mut kind),None);
                if kind==BgKind::GraphLayoutAll as i32 {mapview_all_background_done(v,result>0);}
                sleep_ms(2);
            }
            assert!(!bg_busy());
            let mut back=GraphAllIni::default();
            assert_eq!(graph_all_ini_read_path(&graph_all_ini_path(),&mut back),0);
            assert_eq!(back.pos.len(),400);
        };
        let mut v=MapView::default();
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.layout,MapLayout::Running);assert!(bg_pending(BgKind::GraphLayoutAll,""));
        // Closed while the child runs; it ends; All opens on its layout.
        mapview_close(&mut v);
        finish(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.all_ini.pos.len(),400);
        assert_eq!(v.layout,MapLayout::Done);assert!(!bg_pending(BgKind::GraphLayoutAll,""));
        mapview_close(&mut v);
        // The same with one notebook shown while the child runs (a notebook picked past the caps), then All again.
        std::fs::remove_file(graph_all_ini_path()).unwrap();
        mapview_forget_all_ini();
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.layout,MapLayout::Running);
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,Some(a.id.as_str())));
        assert_eq!(v.scope,MapScope::One);
        finish(&mut v);
        // (this notebook's own layout child, queued by its view, ended too)
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.scope,MapScope::All);assert_eq!(v.all_ini.pos.len(),400);
        assert_eq!(v.layout,MapLayout::Done);assert!(!bg_pending(BgKind::GraphLayoutAll,""));
        mapview_close(&mut v);
        while bg_busy() {let mut k=-1;bg_poll_job(Some(&mut k),None);sleep_ms(2);}
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }
    // A broken link's row in the List repairs it (its card) in every scope: the Graph opens on All notebooks, which
    // has no other-notebook boxes to say which links are broken, and in another notebook's view the boxes are
    // that notebook's. A live link's row follows it.
    #[test]
    fn a_broken_rows_tap_in_the_list_repairs_it_in_every_scope() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-all-list-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        let mk=|name:&str,n:u32|{let mut nb=NotebookInfo::default();assert_eq!(store_create(name,"",PAPER_BLANK,&mut nb),0);
            nb.page_ids=(1..=n).collect();nb.next_page_id=n+1;assert_eq!(store_save_info(&mut nb),0);nb};
        let (a,b)=(mk("A",3),mk("B",3));
        let mut gone=NotebookInfo::default();assert_eq!(store_create("Gone","",PAPER_BLANK,&mut gone),0);
        let mut anav=Nav::default();nav_init(&mut anav);
        let live=nav_notebook_target(b.id.as_str(),2).unwrap();
        assert_eq!(nav_link_set(&mut anav,1,7,&live),0);
        assert_eq!(nav_link_set(&mut anav,2,8,&nav_notebook_target(b.id.as_str(),99).unwrap()),0);
        assert_eq!(nav_link_set(&mut anav,3,9,&nav_notebook_target(gone.id.as_str(),1).unwrap()),0);
        assert_eq!(nav_save_links(a.id.as_str(),&mut anav,&a),0);
        // (the notebook the third link goes to is deleted)
        let mut dir=String::new();assert_eq!(store_notebook_dir(gone.id.as_str(),&mut dir,600),0);std::fs::remove_dir_all(&dir).unwrap();
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        let tap=|v:&mut MapView,app:&mut App,name:&str|{
            let (x,y)=mapview_control_point(v,name).unwrap_or_else(||panic!("no {name}"));
            let down=InEvent{type_:InType::TouchDown,x,y,t_ms:100,..Default::default()};
            let up=InEvent{type_:InType::TouchUp,x,y,t_ms:150,..Default::default()};
            mapview_pointer(v,app,&anav,0,&down);
            mapview_pointer(v,app,&anav,2,&up)
        };
        let mut v=MapView::default();
        for pick in [None,Some(b.id.as_str()),Some(a.id.as_str())] {
            assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,pick));
            assert_eq!(tap(&mut v,&mut app,"list"),MapResult::None);assert!(v.list);
            // (rows by the notebook they go to, then by page: B's page 2 from page 1, B's gone page from page 2,
            // then the deleted notebook's)
            let rows:Vec<u32>=v.list_rows.iter().map(|l|l.pid).collect();
            let want:Vec<(u32,MapResult)>=vec![(1,MapResult::Target(FixedStr::from_str(&live))),(2,MapResult::Repair(2,8)),(3,MapResult::Repair(3,9))];
            for (pid,result) in want {
                let k=rows.iter().position(|&p|p==pid).unwrap();
                assert_eq!(tap(&mut v,&mut app,&format!("link.{}",k+1)),result,"{pick:?} page {pid}");
            }
            mapview_close(&mut v);
        }
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }
    // Past the Graph of all notebooks' caps (here 10000 linked pages) the Graph says so and opens this notebook.
    #[test]
    fn past_the_caps_it_says_so_and_opens_this_notebook() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-all-caps-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        for k in 0..5 {
            let dir=root.join(format!("notebooks/cap{k}"));std::fs::create_dir_all(&dir).unwrap();
            let pages=(1..=2000).map(|p|p.to_string()).collect::<Vec<_>>().join(",");
            std::fs::write(dir.join("notebook.ini"),format!("name=Cap {k}\nfolder=\npaper=4\ncreated=1\nmodified=1\nlast_page=0\nnext_page_id=2001\npage_w=1860\npage_h=2480\npages={pages}\n")).unwrap();
            let links:String=(1..2000).map(|p|format!("link.{p}=00000001,p{}\n",p+1)).collect();
            std::fs::write(dir.join("links.ini"),links).unwrap();
        }
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        let mut nb=NotebookInfo::default();assert_eq!(store_load_info("cap0",&mut nb),0);
        let mut nav=Nav::default();nav_init(&mut nav);nav_load("cap0",&mut nav);
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        let mut v=MapView::default();
        assert!(mapview_open_scoped(&mut v,&mut app,&nb,&nav,1,false,None));
        assert_eq!(v.scope,MapScope::One);assert_eq!(v.id.as_str(),"cap0");
        assert_eq!(app.toast.as_str(),"Too many linked pages: showing this notebook only.");
        mapview_close(&mut v);
        while bg_busy() {let mut k=-1;bg_poll_job(Some(&mut k),None);sleep_ms(2);}
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }
    // A node of another notebook opens there (a target, so Back returns here); Rename is the editor's notebook's
    // alone; there is no Notebook choice (the owner's ruling of 2026-11-03: "remove it"), and a notebook shown
    // alone (past the caps) behaves as its own Graph.
    #[test]
    fn another_notebooks_node_opens_there_and_there_is_no_notebook_choice() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-all-taps-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        let mk=|name:&str,n:u32|{let mut nb=NotebookInfo::default();assert_eq!(store_create(name,"",PAPER_BLANK,&mut nb),0);
            nb.page_ids=(1..=n).collect();nb.next_page_id=n+1;assert_eq!(store_save_info(&mut nb),0);nb};
        let (a,b)=(mk("A",3),mk("B",3));
        let mut anav=Nav::default();nav_init(&mut anav);
        assert_eq!(nav_link_set(&mut anav,1,1,&nav_notebook_target(b.id.as_str(),2).unwrap()),0);
        assert_eq!(nav_save_links(a.id.as_str(),&mut anav,&a),0);
        let mut bnav=Nav::default();nav_init(&mut bnav);
        assert_eq!(nav_link_set(&mut bnav,2,1,"p3"),0);
        assert_eq!(nav_save_links(b.id.as_str(),&mut bnav,&b),0);
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        // An unsaved link of the editor's notebook is in All at once (its live Nav): A's page 2 to its page 3.
        assert_eq!(nav_link_set(&mut anav,2,2,"p3"),0);
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        let mut v=MapView::default();
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.g.nodes.len(),5);
        let a2=node_spec(&v,"2");let a3=node_spec(&v,"3");assert!(a2>=0&&a3>=0&&graph_edge_between(&v.g,a2,a3)>=0);
        let b2=node_spec(&v,&format!("{}:2",b.id.as_str()));assert!(b2>=0);
        assert_eq!(open_result(&v,b2 as usize),MapResult::Target(FixedStr::from_str(&nav_notebook_target(b.id.as_str(),2).unwrap())));
        assert_eq!(open_result(&v,a2 as usize),MapResult::Open(2));
        assert!(!editor_page(&v,b2 as usize)&&editor_page(&v,a2 as usize));
        // Where the Notebook chip was (under the tabs, at the left): no control, and a tap there changes nothing.
        assert_no_notebook_chip(&mut v,&mut app,&anav);
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,Some(a.id.as_str())));
        assert_eq!(v.scope,MapScope::One);assert_eq!(mapview_pick(&v),Some(a.id));
        // Another notebook's view: its dots open it there, Rename is off.
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,Some(b.id.as_str())));
        assert_eq!(v.scope,MapScope::One);assert!(v.other.is_some());
        let b2=node_spec(&v,"2");assert!(b2>=0);
        assert!(matches!(open_result(&v,b2 as usize),MapResult::Target(_)));
        assert!(!editor_page(&v,b2 as usize));
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&a,&anav,1,false,None));
        assert_eq!(v.scope,MapScope::All);assert_eq!(mapview_pick(&v),None);
        mapview_close(&mut v);
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }
    // The Graph opened from the Library (2.0.0-beta.2): no notebook open (an empty NotebookInfo and Nav). Every
    // node is another notebook's (Open is a target), nothing names, renames or repairs a page, there is no List,
    // Pages or Notebook choice to tap, a picked notebook that does not read leaves every notebook (never a view of
    // the empty notebook), the panel counts the library, and its view comes back as it was kept.
    #[test]
    fn with_no_notebook_open_the_graph_is_every_notebooks_and_names_none() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-no-notebook-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        let mk=|name:&str,n:u32|{let mut nb=NotebookInfo::default();assert_eq!(store_create(name,"",PAPER_BLANK,&mut nb),0);
            nb.page_ids=(1..=n).collect();nb.next_page_id=n+1;assert_eq!(store_save_info(&mut nb),0);nb};
        let (a,b,c)=(mk("A",3),mk("B",3),mk("C",2));
        let save=|nb:&NotebookInfo,links:&[(u32,String)]|{let mut nav=Nav::default();nav_init(&mut nav);
            for (k,(pid,t)) in links.iter().enumerate() {assert_eq!(nav_link_set(&mut nav,*pid,k as u32+1,t),0);}
            assert_eq!(nav_save_links(nb.id.as_str(),&mut nav,nb),0);};
        save(&a,&[(1,nav_notebook_target(b.id.as_str(),2).unwrap())]);
        save(&b,&[(2,"p3".into()),(1,nav_notebook_target(c.id.as_str(),9).unwrap())]);
        // C is left out of the Graph, and links to A's page 3: neither is drawn.
        save(&c,&[(1,nav_notebook_target(a.id.as_str(),3).unwrap())]);
        assert_eq!(store_set_graph_omit(c.id.as_str(),true),0);
        let mut n=0;while libindex_step() {n+=1;assert!(n<10_000);}
        let (none,nonav)=(NotebookInfo::default(),Nav::default());
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        let mut v=MapView::default();
        assert!(!mapview_open(&mut v,&mut app,&none,&nonav,0,false),"no notebook: no notebook's own Graph");
        assert!(mapview_open_scoped(&mut v,&mut app,&none,&nonav,0,false,None));
        assert!(mapview_no_notebook(&v));
        assert_eq!(v.scope,MapScope::All);
        let mut ids:Vec<String>=(0..v.g.nodes.len()).map(|i|format!("{}:{}",node_notebook(&v,i).as_str(),v.g.nodes[i].pid)).collect();ids.sort();
        let want={let mut w=vec![format!("{}:1",a.id.as_str()),format!("{}:2",b.id.as_str()),format!("{}:3",b.id.as_str())];w.sort();w};
        assert_eq!(ids,want,"C and A's page 3 (linked only from C) are not drawn");
        assert!(v.g.nodes.iter().all(|n|!n.open),"no page is here");
        for i in 0..v.g.nodes.len() {
            assert!(!editor_page(&v,i));
            assert!(matches!(open_result(&v,i),MapResult::Target(_)));
        }
        assert_eq!(v.page_totals,Some((6,2)),"the library's pages, C left out");
        let mut out=String::new();
        assert!(mapview_probe(&v,"tabs",&mut out));assert_eq!(out,"graph");
        let tap=|v:&mut MapView,app:&mut App,x:f32,y:f32|{
            let down=InEvent{type_:InType::TouchDown,x,y,t_ms:100,..Default::default()};
            let up=InEvent{type_:InType::TouchUp,x,y,t_ms:150,..Default::default()};
            mapview_pointer(v,app,&Nav::default(),0,&down);
            mapview_pointer(v,app,&Nav::default(),2,&up)
        };
        let at=|v:&MapView,name:&str|mapview_control_point(v,name);
        assert!(at(&v,"list").is_none()&&at(&v,"pages").is_none(),"no List or Pages tab");
        // Where List and Pages would be (index_navigation's second and third tabs): nothing.
        let mut c=Canvas::default();canvas_init(&mut c,app.w,app.h);
        let tabs=index_navigation(&mut c,app.w,0);
        for t in [tabs[2],tabs[3]] {
            assert_eq!(tap(&mut v,&mut app,(t.x+t.w/2) as f32,(t.y+t.h/2) as f32),MapResult::None);
            assert!(!v.list);
        }
        // No Notebook chip.
        assert_no_notebook_chip(&mut v,&mut app,&nonav);
        // A node selected: Rename is off (nothing returns Rename), Open is the target.
        let b2=node_spec(&v,&format!("{}:2",b.id.as_str()));assert!(b2>=0);
        let (x,y)=mapview_node_point(&v,&format!("{}:2",b.id.as_str())).unwrap();
        assert_eq!(tap(&mut v,&mut app,x,y),MapResult::None);assert_eq!(v.selected,b2);
        assert!(at(&v,"rename").is_none(),"Rename is greyed out: no hit");
        let (x,y)=at(&v,"open").unwrap();
        assert_eq!(tap(&mut v,&mut app,x,y),MapResult::Target(FixedStr::from_str(&nav_notebook_target(b.id.as_str(),2).unwrap())));
        // The view kept and given back: the page selected again.
        let keep=mapview_keep(&v);
        assert_eq!(keep.pick,None);
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&none,&nonav,0,false,keep.pick.as_ref().map(|p|p.as_str())));
        assert_eq!(v.selected,-1);
        mapview_restore(&mut v,&mut app,&nonav,&keep);
        assert_eq!(v.selected,node_spec(&v,&format!("{}:2",b.id.as_str())));
        // Ticks and the index's refresh, with no notebook: nothing assumes one.
        mapview_tick(&mut v,&mut app,now_ms().wrapping_add(1000));
        assert!(!mapview_anchors_refresh(&mut v,&none,&nonav),"All has no anchors");
        assert!(mapview_rebuild(&mut v,&mut app,&none,&nonav,0));
        assert_eq!(v.g.nodes.len(),3);
        // Another notebook picked (the browser past the caps): B's own Graph; its broken anchor (to C's missing
        // page 9) repairs nothing here.
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&none,&nonav,0,false,Some(b.id.as_str())));
        assert_eq!(v.scope,MapScope::One);assert!(v.other.is_some());
        assert!(v.g.nodes.iter().enumerate().all(|(i,_)|!editor_page(&v,i)));
        assert!(!mapview_rebuild(&mut v,&mut app,&none,&nonav,0),"another notebook's view is not rebuilt from the editor's");
        mapview_anchors_refresh(&mut v,&none,&nonav);
        if let Some(k)=v.foreign.iter().position(|f|f.broken) {
            let (x,y)=at(&v,&format!("anchor.{}",k+1)).unwrap();
            assert_eq!(tap(&mut v,&mut app,x,y),MapResult::None);
        }
        assert_eq!(mapview_pick(&v),Some(b.id));
        // A pick that does not read: every notebook, never the empty notebook's view.
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v,&mut app,&none,&nonav,0,false,Some("gone")));
        assert_eq!(v.scope,MapScope::All);assert!(v.id.is_empty());
        mapview_close(&mut v);
        while bg_busy() {let mut k=-1;bg_poll_job(Some(&mut k),None);sleep_ms(2);}
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn anchors_never_move_a_dot_and_sit_beside_the_plot() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root=std::env::temp_dir().join(format!("grimoire-map-anchors-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        let mk=|name:&str,n:u32|{let mut nb=NotebookInfo::default();assert_eq!(store_create(name,"",PAPER_BLANK,&mut nb),0);
            nb.page_ids=(1..=n).collect();nb.next_page_id=n+1;assert_eq!(store_save_info(&mut nb),0);nb};
        let (a,b)=(mk("A",6),mk("B",3));
        let mut nav=Nav::default();nav_init(&mut nav);
        for pid in 1..5 {assert_eq!(nav_link_set(&mut nav,pid,1,&format!("p{}",pid+1)),0);}
        assert_eq!(nav_save_links(a.id.as_str(),&mut nav,&a),0);
        let mut app=App{w:1860,h:2480,dpi:300.0,..Default::default()};canvas_init(&mut app.screen,app.w,app.h);
        let mut v=MapView::default();
        assert!(mapview_open(&mut v,&mut app,&a,&nav,1,false));
        let dots=|v:&MapView|v.g.nodes.iter().map(|n|(n.pid,n.x.to_bits(),n.y.to_bits(),n.tier)).collect::<Vec<_>>();
        let (before,gen)=(dots(&v),graph_gen(&v.g));
        assert!(v.foreign.is_empty());
        mapview_close(&mut v);
        // B links to A's pages 2 and 6 (6 is linked nowhere in A), A's page 3 links to B's page 1 and to a page
        // of B that is gone.
        let mut bn=Nav::default();nav_init(&mut bn);
        assert_eq!(nav_link_set(&mut bn,1,7,&nav_notebook_target(a.id.as_str(),2).unwrap()),0);
        assert_eq!(nav_link_set(&mut bn,2,8,&nav_notebook_target(a.id.as_str(),6).unwrap()),0);
        assert_eq!(nav_save_links(b.id.as_str(),&mut bn,&b),0);
        assert_eq!(nav_link_set(&mut nav,3,9,&nav_notebook_target(b.id.as_str(),1).unwrap()),0);
        assert_eq!(nav_link_set(&mut nav,3,10,&nav_notebook_target(b.id.as_str(),99).unwrap()),0);
        assert_eq!(nav_save_links(a.id.as_str(),&mut nav,&a),0);
        // (the cache read and its check done, as the idle ticks do)
        let mut n=0;while backlinks_step() {n+=1;assert!(n<1000);}
        assert!(mapview_open(&mut v,&mut app,&a,&nav,1,false));
        // The same dots, in the same places, with the same tiers (page 6 stays hidden) and graph.ini's gen.
        assert_eq!(dots(&v),before);assert_eq!(graph_gen(&v.g),gen);
        // (B's page 1 links to A's page 2 and A's page 3 links to it: one box, both ways)
        assert_eq!(v.foreign.len(),3,"{:?}",v.foreign);
        assert!(v.foreign[0].out && v.foreign[0].inc);
        // Each page's line has its own style: page 3 links out to B's page 1 (solid), page 2 only has a link
        // in from it (dashed).
        assert_eq!(v.foreign[0].here,vec![3,2]);
        assert_eq!(v.foreign[0].here_out,vec![true,false]);
        // B is looked at once for its two targets, and a build again reads nothing: no notebook.ini per target,
        // and B's names are kept between builds (never its links.ini).
        let (infos,books)=(store_info_reads(),backlinks_books_read());
        anchors_build(&mut v,&a);
        assert_eq!((store_info_reads()-infos,backlinks_books_read()-books),(0,0));
        assert_eq!(v.foreign.len(),3);
        let bb=backlinks_book(b.id.as_str()).unwrap();
        assert!(bb.names.links.is_empty() && !bb.names.links_writable);
        // A rename in B (its nav.ini written again) is read once, at the next build.
        let mut names=Nav::default();nav_init(&mut names);nav_load(b.id.as_str(),&mut names);
        nav_set_name(&mut names,1,"Renamed");assert_eq!(nav_save(b.id.as_str(),&mut names,&b),0);
        anchors_build(&mut v,&a);
        assert_eq!(backlinks_books_read()-books,1);
        assert!(v.foreign[0].label.ends_with("Renamed"),"{}",v.foreign[0].label);
        // Every arrow is one the fonts draw (Terminess has no two-way arrow: it would be a box).
        for (o,i) in [(true,true),(true,false),(false,true)] {
            assert!(anchor_arrow(o,i).chars().all(|ch|font_has_glyph(FontFace::Regular,ch as u32)),"{:?}",anchor_arrow(o,i));
        }
        assert_eq!(v.foreign.iter().filter(|f|f.inc).count(),2);
        assert_eq!(v.foreign.iter().filter(|f|f.broken).count(),1);
        assert!(v.foreign.last().unwrap().broken,"broken anchors last in their notebook's group");
        assert_eq!(v.foreign.last().unwrap().first,(3,10));
        // Each anchor's box is right of the plot, never over a dot.
        let pr=plot(&v);
        for h in v.hits.iter().filter(|h|matches!(h.kind,MapHitKind::Anchor(_))) {
            assert!(h.rect.x>=pr.x+pr.w,"{:?} {:?}",h.rect,pr);
        }
        assert_eq!(v.hits.iter().filter(|h|matches!(h.kind,MapHitKind::Anchor(_))).count(),3);
        // A broken anchor's tap repairs its link; a live one follows it.
        let at=|v:&MapView,k:usize|v.hits.iter().find(|h|h.kind==MapHitKind::Anchor(k)).map(|h|h.rect).unwrap();
        for (k,want) in [(2,MapResult::Repair(3,10)),(0,MapResult::Target(v.foreign[0].target))] {
            let r=at(&v,k);let (x,y)=((r.x+r.w/2) as f32,(r.y+r.h/2) as f32);
            let e=InEvent{x,y,type_:InType::TouchDown,..Default::default()};
            mapview_pointer(&mut v,&mut app,&nav,0,&e);
            let e=InEvent{x,y,type_:InType::TouchUp,..Default::default()};
            assert_eq!(mapview_pointer(&mut v,&mut app,&nav,2,&e),want);
        }
        mapview_close(&mut v);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_background_layout_preserves_retry_state() {
        let mut v=MapView{open:true,layout:MapLayout::Running,..Default::default()};
        mapview_background_done(&mut v,"",false);
        assert_eq!(v.layout,MapLayout::Seed);assert!(v.needs_redraw);assert!(!v.job_done);
    }
    #[test]
    fn the_nearest_dot_wins_and_controls_take_their_own_taps() {
        let mut v = MapView::default();
        for (i, x) in [(0, 100.0), (1, 160.0)] {
            v.hits.push(MapHit {
                rect: Rect {
                    x: 0,
                    y: 0,
                    w: 220,
                    h: 220,
                },
                kind: MapHitKind::Node(i),
                centre: (x, 100.0),
                radius: 59.0,
            });
        }
        assert_eq!(hit(&v, 141.0, 100.0), Some(MapHitKind::Node(1)));
        assert_eq!(hit(&v, 110.0, 100.0), Some(MapHitKind::Node(0)));
        assert_eq!(hit(&v, 240.0, 100.0), None);
        v.hits.push(MapHit {
            rect: Rect {
                x: 100,
                y: 90,
                w: 50,
                h: 30,
            },
            kind: MapHitKind::Control(BACK),
            centre: (0.0, 0.0),
            radius: 0.0,
        });
        assert_eq!(hit(&v, 110.0, 100.0), Some(MapHitKind::Control(BACK)));
    }
    // A notebook of n pages, `linked` of them linked in a chain from page 1, laid out and fitted.
    fn chain_view(n: u32, linked: u32) -> (MapView, Nav, NotebookInfo) {
        let (mut v, mut nav) = view(1860, 2480, n, false);
        for pid in 1..linked {
            assert_eq!(nav_link_set(&mut nav, pid, 1, &format!("p{}", pid + 1)), 0);
        }
        let nb = NotebookInfo { page_ids: (1..=n).collect(), ..Default::default() };
        assert_eq!(graph_build(&mut v.g, &nb, &nav, 0, true), 0);
        assert!(graph_layout(&mut v.g, &mut || {}));
        default_fit(&mut v);
        (v, nav, nb)
    }
    #[test]
    fn view_cycles_all_and_adjacent_and_a_moved_view_still_switches() {
        let (mut v, nav, _) = chain_view(40, 12);
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        canvas_init(&mut a.screen, a.w, a.h);
        let r = full(&v);
        mapview_draw(&mut v, &mut a, &nav, r);
        let press = |v: &mut MapView, a: &mut App| {
            let (x, y) = mapview_control_point(v, "view").unwrap();
            mapview_pointer(v, a, &nav, 0, &InEvent { x, y, t_ms: 0, ..Default::default() });
            mapview_pointer(v, a, &nav, 2, &InEvent { x, y, t_ms: 40, ..Default::default() });
        };
        let mut probe = String::new();
        // All fits every linked dot: each one inside the plot
        let fitted = |v: &MapView| (0..v.g.nodes.len()).filter(|&i| location(v, i).is_some()).all(|i| rect_overlaps(visible_rect(v, i), plot(v)));
        assert!(fitted(&v));
        press(&mut v, &mut a);
        mapview_probe(&v, "view", &mut probe);
        assert_eq!(probe, "adjacent");
        press(&mut v, &mut a);
        mapview_probe(&v, "view", &mut probe);
        assert_eq!(probe, "all");
        assert!(fitted(&v));
        // a pan: the next press switches to Adjacent all the same (no "Fit:" first), fitted
        let (z, ox, oy) = (v.zoom, v.ox, v.oy);
        mapview_pointer(&mut v, &mut a, &nav, 0, &InEvent { x: 900.0, y: 1000.0, t_ms: 100, ..Default::default() });
        mapview_pointer(&mut v, &mut a, &nav, 1, &InEvent { x: 1500.0, y: 1600.0, t_ms: 300, ..Default::default() });
        mapview_pointer(&mut v, &mut a, &nav, 2, &InEvent { x: 1500.0, y: 1600.0, t_ms: 340, ..Default::default() });
        mapview_probe(&v, "view", &mut probe);
        assert_eq!(probe, "all");
        mapview_probe(&v, "touched", &mut probe);
        assert_eq!(probe, "1");
        press(&mut v, &mut a);
        mapview_probe(&v, "view", &mut probe);
        assert_eq!(probe, "adjacent");
        let around_view = (v.zoom, v.ox, v.oy);
        // a pinch in Adjacent: the next press goes to All, fitted as it was first
        mapview_pinch(&mut v, &mut a, &InEvent { type_: InType::PinchBegin, x: 800.0, y: 1000.0, x2: 1000.0, y2: 1000.0, t_ms: 400, ..Default::default() });
        mapview_pinch(&mut v, &mut a, &InEvent { type_: InType::PinchMove, x: 700.0, y: 1000.0, x2: 1100.0, y2: 1000.0, t_ms: 700, ..Default::default() });
        mapview_pinch(&mut v, &mut a, &InEvent { type_: InType::PinchEnd, t_ms: 740, ..Default::default() });
        assert!((v.zoom, v.ox, v.oy) != around_view);
        press(&mut v, &mut a);
        mapview_probe(&v, "view", &mut probe);
        assert_eq!(probe, "all");
        assert_eq!((v.zoom, v.ox, v.oy), (z, ox, oy));
        assert_eq!(v.mode, GraphMode::All);
    }
    #[test]
    fn all_fits_the_whole_map_when_opened_from_an_unlinked_page() {
        // 250 linked pages: the fit is far below the old tiny-dot limit, and the open page is plain
        let (mut v, _, nb) = chain_view(300, 250);
        let nav = { let mut n = Nav::default(); nav_init(&mut n); for pid in 1..250 { nav_link_set(&mut n, pid, 1, &format!("p{}", pid + 1)); } n };
        assert_eq!(graph_build(&mut v.g, &nb, &nav, 290, true), 0);
        assert!(graph_layout(&mut v.g, &mut || {}));
        assert_eq!(v.g.nodes[289].tier, GraphTier::Hidden);
        default_fit(&mut v);
        let drawn: Vec<usize> = (0..v.g.nodes.len()).filter(|&i| location(&v, i).is_some()).collect();
        assert_eq!(drawn.len(), 250);
        let pr = plot(&v);
        for &i in &drawn {
            let (x, y) = screen_point(&v, location(&v, i).unwrap());
            assert!(rect_contains(pr, x as i32, y as i32), "page {} off the plot", i + 1);
        }
    }
    #[test]
    fn a_finished_background_layout_is_fitted_unless_the_view_was_moved() {
        let (mut v, _, _) = chain_view(20, 20);
        let root=std::env::temp_dir().join(format!("grimoire-map-adopt-{}",std::process::id()));
        store_init(root.to_str().unwrap());let mut nb=NotebookInfo::default();assert_eq!(store_create("Map","",PAPER_BLANK,&mut nb),0);
        v.id = nb.id;
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        // the child's layout: the same map, twice as wide
        let mut wide = v.g.clone();
        for n in &mut wide.nodes { n.x *= 2.0; n.y *= 2.0; }
        let mut ini = GraphIni::default();
        graph_ini_store(&mut ini, &wide);
        assert_eq!(graph_ini_write(nb.id.as_str(), &mut ini), 0);
        v.layout = MapLayout::Running;
        v.job_done = true;
        mapview_tick(&mut v, &mut a, 10_000);
        assert_eq!(v.layout, MapLayout::Done);
        let adopted = (v.zoom, v.ox, v.oy);
        default_fit(&mut v);
        assert_eq!(adopted, (v.zoom, v.ox, v.oy));
        // moved: the selected dot stays under the same screen point
        for n in &mut wide.nodes { n.x *= 2.0; n.y *= 2.0; }
        graph_ini_store(&mut ini, &wide);
        assert_eq!(graph_ini_write(nb.id.as_str(), &mut ini), 0);
        v.selected = 7;
        v.view_touched = true;
        v.ox += 50.0;
        let before = screen_point(&v, location(&v, 7).unwrap());
        v.layout = MapLayout::Running;
        v.job_done = true;
        mapview_tick(&mut v, &mut a, 20_000);
        let after = screen_point(&v, location(&v, 7).unwrap());
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
        assert!(v.view_touched);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unlinked_named_open_and_plain_pages_never_draw_or_hit() {
        for (w,h) in [(1860,2480),(2480,1860)] {
            let (mut v,mut nav)=view(w,h,250,false);
            nav_set_name(&mut nav,13,"Named but unlinked");
            let nb=NotebookInfo{page_ids:(1..=250).collect(),..Default::default()};
            graph_build(&mut v.g,&nb,&nav,14,true);
            graph_layout(&mut v.g,&mut ||{});
            for show in [true,false] {
                v.ini.show_unlinked=show;
                for mode in [GraphMode::All,GraphMode::Around] {
                    v.mode=mode;if mode==GraphMode::Around {around(&mut v,13);}
                    let mut c=Canvas::default();canvas_init(&mut c,w,h);render(&mut v,&mut c,&nav);
                    assert!(!v.hits.iter().any(|h|matches!(h.kind,MapHitKind::Node(_))));
                    assert!(!v.hits.iter().any(|h|matches!(h.kind,MapHitKind::Control(6..=9|13))));
                }
            }
        }
    }

    // ---- the Graph's keys, its selection, View: All / Adjacent ----

    // n pages, each linked to the next (every node drawn), the editor's notebook "nb", on a screen drawn once.
    fn chain(n: u32) -> (MapView, Nav, App) {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut nb = NotebookInfo::default();
        nb.page_ids = (1..=n).collect();
        nb.id = FixedStr::from_str("nb");
        let mut nav = Nav::default();
        nav_init(&mut nav);
        nav.writable = true;
        for p in 1..n {
            nav_link_set(&mut nav, p, p, &format!("p{}", p + 1));
        }
        let mut v = MapView { open: true, w: 1860, h: 2480, selected: -1, centre: -1, ..Default::default() };
        v.editor_id = nb.id;
        v.id = nb.id;
        v.pages = nb.page_ids.clone();
        v.list_pages = nb.page_ids.clone();
        v.list_rows = nav.links.clone();
        assert_eq!(graph_build(&mut v.g, &nb, &nav, 1, true), 0);
        assert!(graph_layout(&mut v.g, &mut || {}));
        default_fit(&mut v);
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        canvas_init(&mut a.screen, a.w, a.h);
        mapview_draw(&mut v, &mut a, &nav, Rect::new(0, 0, 1860, 2480));
        (v, nav, a)
    }
    fn node_xy(v: &MapView, i: usize) -> (f32, f32) {
        screen_point(v, location(v, i).unwrap())
    }
    fn probe(v: &MapView, key: &str) -> String {
        let mut out = String::new();
        assert!(mapview_probe(v, key, &mut out), "{key}");
        out
    }

    #[test]
    fn the_arrows_pan_a_sixth_of_the_plot_and_zoom_keys_step_about_its_centre() {
        let (mut v, nav, mut a) = chain(6);
        let pr = plot(&v);
        let (z, ox, oy) = (v.zoom, v.ox, v.oy);
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_LEFT), Some(MapResult::None));
        assert!((v.ox - (ox - pr.w as f32 / 6.0 / z)).abs() < 0.01 && v.oy == oy);
        assert_eq!(probe(&v, "touched"), "1");
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_RIGHT);
        assert!((v.ox - ox).abs() < 0.01);
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_DOWN);
        assert!((v.oy - (oy + pr.h as f32 / 6.0 / z)).abs() < 0.01);
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_UP);
        assert!((v.oy - oy).abs() < 0.01);
        // Zoom in and out by 1.25, the world point at the plot's centre staying there.
        v.zoom = 1.0;
        let (cx, cy) = ((pr.x + pr.w / 2) as f32, (pr.y + pr.h / 2) as f32);
        let world = (cx / v.zoom + v.ox, cy / v.zoom + v.oy);
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_ZOOM_IN);
        assert!((v.zoom - 1.25).abs() < 0.001);
        assert!((cx / v.zoom + v.ox - world.0).abs() < 0.01 && (cy / v.zoom + v.oy - world.1).abs() < 0.01);
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_ZOOM_OUT);
        assert!((v.zoom - 1.0).abs() < 0.001);
        // At the limit nothing changes (and nothing is drawn again).
        v.zoom = ZOOM_MAX;
        a.dirty = RECT_EMPTY;
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_ZOOM_IN), Some(MapResult::None));
        assert_eq!(v.zoom, ZOOM_MAX);
        assert!(rect_is_empty(a.dirty));
        // Fit: the view as it opened.
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_FIT_PAGE);
        assert!((v.zoom - z).abs() < 0.001 && (v.ox - ox).abs() < 0.01 && (v.oy - oy).abs() < 0.01);
        assert_eq!(probe(&v, "touched"), "0");
        // Not the Graph's: its hosts go on with it.
        for other in [SHORTCUT_INDEX_MAP, SHORTCUT_GO_BACK, SHORTCUT_PREV_PAGE, SHORTCUT_UNDO, SHORTCUT_TOOL_BASE] {
            assert_eq!(mapview_action(&mut v, &mut a, &nav, other), None, "{other}");
        }
        // Close menu with no card: the host closes the Graph.
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_CLOSE_MENU), None);
    }

    #[test]
    fn view_reads_all_or_adjacent_and_always_switches_fitted() {
        let (mut v, nav, mut a) = chain(6);
        assert_eq!(probe(&v, "view"), "all");
        // The view button switches even after a pan (no "Fit:" first), and fits.
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_LEFT);
        let (x, y) = mapview_control_point(&v, "view").unwrap();
        mapview_pointer(&mut v, &mut a, &nav, 0, &InEvent { type_: InType::TouchDown, x, y, t_ms: 10, ..Default::default() });
        mapview_pointer(&mut v, &mut a, &nav, 2, &InEvent { type_: InType::TouchUp, x, y, t_ms: 60, ..Default::default() });
        assert_eq!((probe(&v, "view").as_str(), probe(&v, "mode").as_str(), probe(&v, "touched").as_str()), ("adjacent", "around", "0"));
        // V: the other again, fitted.
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_UP);
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_GRAPH_VIEW);
        assert_eq!((probe(&v, "view").as_str(), probe(&v, "touched").as_str()), ("all", "0"));
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_GRAPH_VIEW);
        assert_eq!(probe(&v, "view"), "adjacent");
        // The words: the view's and the card's are the same msgid (Adjacent); Around and Fit: are gone.
        assert_eq!(view_word(GraphMode::Around), "Adjacent");
        assert_eq!(view_word(GraphMode::All), "All");
        let src = include_str!("mapview.rs");
        for gone in ["n_(\"Around\")", "tr(\"Around it\")", "tr(\"Fit: %s\")"] {
            assert!(!src.contains(gone), "{gone}");
        }
        // The docs say it too.
        let docs = [
            ("KINDLE.md", include_str!("../../docs/KINDLE.md")),
            ("DESIGN.md", include_str!("../../docs/DESIGN.md")),
            ("TESTING.md", include_str!("../../docs/TESTING.md")),
        ];
        for (name, text) in docs {
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for gone in ["choose Around", "opens Around", "and Around (", "reads Fit", "cycles All, Around and Fit;"] {
                assert!(!flat.contains(gone), "{name}: {gone}");
            }
        }
    }

    #[test]
    fn select_all_back_and_enter_in_the_graph() {
        let (mut v, nav, mut a) = chain(5);
        mapview_action(&mut v, &mut a, &nav, SHORTCUT_SELECT_ALL);
        assert_eq!(probe(&v, "selection"), "5");
        assert_eq!(probe(&v, "selection.pages"), "1 2 3 4 5");
        // Enter opens only one selected page.
        assert_eq!(mapview_action(&mut v, &mut a, &nav, GRAPH_KEY_ENTER), Some(MapResult::None));
        // Esc: the selection first, then the Graph.
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_BACK), Some(MapResult::None));
        assert_eq!(probe(&v, "selection"), "0");
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_BACK), Some(MapResult::Close));
        select_only(&mut v, 2);
        assert_eq!(mapview_action(&mut v, &mut a, &nav, GRAPH_KEY_ENTER), Some(MapResult::Open(v.g.nodes[2].pid)));
        // The List tab: Esc closes the Graph; the plot's keys move nothing.
        v.list = true;
        let ox = v.ox;
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_PAN_LEFT), Some(MapResult::None));
        assert_eq!(v.ox, ox);
        assert_eq!(mapview_action(&mut v, &mut a, &nav, SHORTCUT_BACK), Some(MapResult::Close));
    }

    #[test]
    fn a_selection_of_several_survives_a_rebuild_by_page() {
        let (mut v, _nav, _a) = chain(6);
        select_add(&mut v, &[1, 3, 4]);
        assert_eq!(selection_count(&v), 3);
        assert_eq!(v.selected, -1);
        let selected = |v: &MapView| (0..v.g.nodes.len()).filter(|&i| is_selected(v, i)).map(|i| v.g.nodes[i].pid).collect::<Vec<u32>>();
        let pids: Vec<u32> = [1, 3, 4].iter().map(|&i| v.g.nodes[i].pid).collect();
        assert_eq!(selected(&v), pids);
        let keys = picked_keys(&v);
        v.picked.clear();
        picked_find(&mut v, &keys);
        assert_eq!(selected(&v), pids);
    }

    // The eraser end's tap and a paired keyboard's Ctrl change nothing a tap does.
    #[test]
    fn a_pen_with_the_eraser_or_ctrl_taps_as_before() {
        let (mut v, nav, mut a) = chain(5);
        let (x, y) = node_xy(&v, 2);
        for (eraser, mods) in [(true, 0), (false, KEYMOD_CTRL as u32)] {
            selection_clear(&mut v);
            let ev = |t, ty| InEvent { type_: ty, x, y, t_ms: t, eraser, key_mods: mods, ..Default::default() };
            mapview_pointer(&mut v, &mut a, &nav, 0, &ev(1000, InType::PenDown));
            mapview_pointer(&mut v, &mut a, &nav, 2, &ev(1050, InType::PenUp));
            assert_eq!((v.selected, selection_count(&v)), (2, 1));
        }
    }

}

// ---- the notebooks' names and the arrangement (2.4.0, issue #381) ----
#[cfg(test)]
mod names_tests {
    use super::*;

    // Every screen the Graph opens on: the Kindle Scribe's, the Scribe 3's, the Manta's and the Nomad's, each upright and
    // sideways.
    const SCREENS: [(i32, i32); 8] =
        [(1860, 2480), (2480, 1860), (1986, 2648), (2648, 1986), (1920, 2560), (2560, 1920), (1404, 1872), (1872, 1404)];

    fn book(id: &str, name: &str, pages: u32, names: &[(u32, &str)], links: &[(u32, u32)]) -> GraphBook {
        let mut b = GraphBook { id: FixedStr::from_str(id), name: name.to_string(), pages: (1..=pages).collect(), ..GraphBook::default() };
        b.names = names.iter().map(|&(p, n)| (p, n.to_string())).collect();
        b.names.sort_unstable_by_key(|e| e.0);
        b.links = links.iter().map(|&(s, t)| GraphLink { src: s, to: GraphTo::Page(t) }).collect();
        b.links.sort_unstable();
        b
    }
    fn to_other(b: &mut GraphBook, src: u32, id: &str, p: u32) {
        b.links.push(GraphLink { src, to: GraphTo::Other(FixedStr::from_str(id), p) });
        b.links.sort_unstable();
    }
    // The libraries of tests/map_fixture.py --groups (made-up names).
    fn daily() -> GraphBook {
        book("20261020-210011-77d0", "Daily Journal", 20, &[], &[])
    }
    fn thesis() -> GraphBook {
        book("20261102-083015-3f2a", "Thesis Research Journal", 14, &[(2, "Overview"), (3, "Literature review"), (5, "Methods"), (7, "Results"), (9, "Open questions")],
            &[(2, 3), (2, 5), (2, 7), (5, 7), (7, 9), (9, 2), (3, 12), (12, 5)])
    }
    fn garden() -> GraphBook {
        book("20261115-174402-9c41", "Garden Plans 2027", 9, &[(1, "Layout"), (2, "Seeds to buy"), (4, "Raised beds"), (6, "Watering")],
            &[(1, 2), (1, 4), (4, 6), (2, 6), (6, 8), (8, 1)])
    }
    fn physics(second_group: bool) -> GraphBook {
        let mut links = vec![(1, 2), (2, 3), (3, 4), (4, 1), (2, 6), (6, 3)];
        if second_group {
            links.extend_from_slice(&[(10, 11), (10, 13), (11, 13), (13, 15)]);
        }
        book("20261108-130944-5e1b", "Physics Lecture Notes", 18,
            &[(1, "Kinematics"), (2, "Forces"), (3, "Energy"), (4, "Momentum"), (10, "Optics"), (11, "Lenses"), (13, "Mirrors")], &links)
    }
    fn meal(links: &[(u32, u32)]) -> GraphBook {
        book("20261112-071230-c0d4", "Weekly Meal Planner", 7, &[(1, "Recipes"), (2, "Shopping list")], links)
    }
    // Shaped like a real library: 6 notebooks, 22 linked pages in 6 groups. Sketchbook's two pages are in Physics Lecture
    // Notes' chain (one link across), so it has no group of its own; Garden Plans 2027 has two groups.
    const SKETCH: &str = "20260614-101500-5a7e";
    const TRAVEL: &str = "20260903-191200-8b21";
    fn mixed(grown: bool) -> Vec<GraphBook> {
        let mut physics = book("20261108-130944-5e1b", "Physics Lecture Notes", 18, &[(1, "Kinematics"), (2, "Forces"), (4, "Energy")], &[(1, 2), (2, 4)]);
        to_other(&mut physics, 4, SKETCH, 3);
        let travel = if grown {
            book(TRAVEL, "Travel 2026", 12, &[(1, "Itinerary"), (5, "Packing list"), (6, "Day 1"), (7, "Day 2")], &[(1, 5), (1, 6), (6, 7)])
        } else {
            book(TRAVEL, "Travel 2026", 12, &[(1, "Itinerary"), (5, "Packing list")], &[(1, 5)])
        };
        vec![
            book(SKETCH, "Sketchbook", 24, &[(3, "Pendulum"), (4, "Spring")], &[(3, 4)]),
            travel,
            book("20261102-083015-3f2a", "Thesis Research Journal", 16, &[(2, "Overview"), (3, "Literature review"), (5, "Methods"), (7, "Results"), (9, "Sources")],
                &[(2, 3), (2, 5), (2, 7), (2, 9), (2, 12), (5, 7)]),
            physics,
            book("20261112-071230-c0d4", "Weekly Meal Planner", 7, &[(1, "Recipes"), (2, "Shopping list"), (3, "Week 3")], &[(1, 2), (2, 3), (3, 1)]),
            book("20261115-174402-9c41", "Garden Plans 2027", 10, &[(1, "Layout"), (2, "Tomatoes"), (4, "Seeds to buy"), (6, "Raised beds"), (8, "Compost"), (9, "Watering")],
                &[(1, 2), (1, 4), (1, 6), (8, 9)]),
        ]
    }
    // n notebooks of one linked pair each, made one a minute apart.
    fn many(n: u32) -> Vec<GraphBook> {
        (0..n).map(|k| book(&format!("2026{:02}{:02}-{:02}{:02}00-{:04x}", 1 + k / 600 % 12, 1 + k / 24 % 25, k % 24, k % 60, k), &format!("Notebook {k}"), 4,
            &[(1, "First"), (2, "Second")], &[(1, 2)])).collect()
    }
    fn laid(lib: &[GraphBook], open: Option<(&str, u32)>) -> GraphModel {
        let refs: Vec<&GraphBook> = lib.iter().collect();
        let mut g = GraphModel::default();
        assert_eq!(graph_build_all(&mut g, &refs, &[], open), 0);
        assert!(graph_layout(&mut g, &mut || {}));
        g
    }
    // One visit of the Graph over the kept graph-all.ini, placed as layout_all places it, then kept for the next.
    fn visit(lib: &[GraphBook], ini: &mut GraphAllIni) -> GraphModel {
        let refs: Vec<&GraphBook> = lib.iter().collect();
        let mut g = GraphModel::default();
        assert_eq!(graph_build_all(&mut g, &refs, &[], None), 0);
        let mut plan = graph_all_apply_ini(&mut g, ini);
        let kept_changed = ini.has_gen && ini.gen != graph_gen_of(&g, |n| n.placed);
        if plan != GraphPlan::Full {
            assert!(graph_place_new(&mut g, &mut || {}) >= 0);
            if kept_changed && graph_relax_stressed(&mut g, &mut || {}) == -2 {
                plan = GraphPlan::Full;
            }
        }
        if plan == GraphPlan::Full {
            assert!(graph_layout_warm(&mut g, &mut || {}));
        }
        graph_all_ini_store(ini, &g);
        g
    }
    // The Graph of all notebooks over model g, View: All, at a screen size, opened from `editor` ("": the Library).
    fn all_view(g: &GraphModel, lib: &[GraphBook], (w, h): (i32, i32), editor: &str) -> MapView {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let mut v = MapView { open: true, scope: MapScope::All, mode: GraphMode::All, w, h, selected: -1, centre: -1, ..Default::default() };
        v.g = g.clone();
        v.editor_id = FixedStr::from_str(editor);
        v.book_names = v.g.books.iter().map(|id| lib.iter().find(|b| b.id == *id).map_or(String::new(), |b| b.name.clone())).collect();
        v.node_names = v.g.nodes.iter().map(|n| {
            let b = lib.iter().find(|b| b.id == v.g.books[n.book as usize]).unwrap();
            b.names.iter().find(|e| e.0 == n.pid).map_or(String::new(), |e| e.1.clone())
        }).collect();
        v
    }
    fn draw(v: &mut MapView) {
        let mut nav = Nav::default();
        nav_init(&mut nav);
        let mut c = Canvas::default();
        assert_eq!(canvas_init(&mut c, v.w, v.h), 0);
        render(v, &mut c, &nav);
    }
    fn probe(v: &MapView, key: &str) -> String {
        let mut out = String::new();
        assert!(mapview_probe(v, key, &mut out), "{key}");
        out
    }
    fn screen_box(v: &MapView, b: [f32; 4]) -> [f32; 4] {
        let (p, q) = (screen_point(v, (b[0], b[1])), screen_point(v, (b[2], b[3])));
        [p.0, p.1, q.0, q.1]
    }
    // The first view: every notebook with a drawn page named, no label or name over another or off the plot, no name on
    // a dot, no page label nearer another dot than its own or over a link line, at most 1x, every dot inside the plot.
    fn assert_first_sight(v: &MapView, what: &str) {
        let pr = plot(v);
        assert_eq!(probe(v, "captions.missing"), "", "{what}");
        assert!(!v.caption_want.is_empty() && v.captions == v.caption_want.len(), "{what}");
        assert_eq!(probe(v, "labels.faults"), "0 0 0", "{what}");
        assert_eq!(probe(v, "labels.far"), "0", "{what}");
        assert_eq!(probe(v, "labels.cut"), "0", "{what}");
        assert!(v.zoom <= FIT_MAX, "{what}: zoom {}", v.zoom);
        for i in 0..v.g.nodes.len() {
            let (x, y) = screen_point(v, location(v, i).unwrap());
            assert!(rect_contains(pr, x as i32, y as i32), "{what}: node {i} at {x},{y}, plot {pr:?}");
        }
    }

    // (a) Every notebook is named at first sight on every screen, the history of a kept layout included; with the busiest
    // page selected (its card shortens the plot, with no fit again) nothing overlaps and its label is drawn.
    #[test]
    fn every_notebook_is_named_at_first_sight_on_every_screen() {
        let mut cases: Vec<(String, GraphModel, Vec<GraphBook>)> = Vec::new();
        for (what, lib) in [
            ("two notebooks", vec![thesis(), garden(), daily()]),
            ("one notebook, two groups", vec![physics(true), daily()]),
            ("a group of 3", vec![meal(&[(1, 2), (2, 3), (3, 1)]), daily()]),
            ("a linked pair", vec![meal(&[(1, 2)]), daily()]),
            ("three notebooks", vec![thesis(), garden(), meal(&[(1, 2), (2, 3), (3, 1)])]),
            ("a real library's shape", mixed(false)),
        ] {
            cases.push((what.to_string(), laid(&lib, None), lib));
        }
        let mut ini = GraphAllIni::default();
        visit(&[thesis(), daily()], &mut ini);
        let lib = vec![thesis(), garden(), daily()];
        cases.push(("a notebook added to a kept layout".into(), visit(&lib, &mut ini), lib));
        let mut ini = GraphAllIni::default();
        visit(&[physics(false), daily()], &mut ini);
        let lib = vec![physics(true), daily()];
        cases.push(("a group added to a kept layout".into(), visit(&lib, &mut ini), lib));
        let mut ini = GraphAllIni::default();
        let mut log = book("20261101-100000-aaaa", "Daily log", 30, &[(1, "Day 1")], &[(1, 2), (1, 3), (1, 4), (1, 5), (1, 6)]);
        visit(std::slice::from_ref(&log), &mut ini);
        for n in 2..=10u32 {
            for p in 12..=10 + n {
                if !log.links.iter().any(|l| l.src == p) {
                    log.links.push(GraphLink { src: p, to: GraphTo::Page(if p % 3 == 0 { 11 } else { p - 1 }) });
                }
            }
            log.links.sort_unstable();
            let g = visit(std::slice::from_ref(&log), &mut ini);
            if n == 10 {
                cases.push(("a second group grown a page a visit for 10 visits".into(), g, vec![log.clone()]));
            }
        }
        for (what, g, lib) in &cases {
            for size in SCREENS {
                let mut v = all_view(g, lib, size, "");
                default_fit(&mut v);
                draw(&mut v);
                assert_first_sight(&v, &format!("{what} at {size:?}"));
                if what.starts_with("a real library") {
                    assert_eq!(probe(&v, "labels.forced"), "0", "{what} at {size:?}: no label over a line at all");
                }
                let top = (0..v.g.nodes.len()).max_by_key(|&i| (v.g.nodes[i].degree, std::cmp::Reverse(i))).unwrap();
                v.selected = top as i32;
                draw(&mut v);
                assert_eq!(probe(&v, "labels.faults"), "0 0 0", "{what} at {size:?}, selected");
                assert!(v.label_nodes.iter().any(|l| l.0 == top), "{what} at {size:?}: the selected page's label");
            }
        }
    }

    // (b) One notebook's two groups sit side by side under its one name, which sits caption_gap over them and centred;
    // panned to the plot's edge the name slides to stay inside it, and once the groups' middle is off the plot no name
    // is pinned to the edge.
    #[test]
    fn a_notebooks_groups_sit_side_by_side_under_its_one_name() {
        let lib = vec![physics(true), daily()];
        let g = laid(&lib, None);
        let groups = graph_groups(&g);
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            draw(&mut v);
            assert_eq!((v.arr.cards.len(), v.caption_list.len()), (1, 1), "{size:?}");
            let b = screen_box(&v, v.arr.cards[0].bx);
            let (_, r, spot, _) = v.caption_list[0];
            assert_eq!(spot, 0, "{size:?}: over its groups, in the band kept for it");
            assert_eq!(r.y + r.h, b[1].floor() as i32 - caption_gap(), "{size:?}");
            let mid = ((b[0] + b[2]) * 0.5) as i32;
            assert!(r.x <= mid && mid <= r.x + r.w, "{size:?}");
            let boxes: Vec<[f32; 4]> = groups.iter().enumerate().filter(|(_, gr)| gr.nodes > 0).map(|(c, gr)| {
                let o = v.arr.off[c];
                screen_box(&v, [gr.bx[0] + o.0, gr.bx[1] + o.1, gr.bx[2] + o.0, gr.bx[3] + o.1])
            }).collect();
            assert_eq!(boxes.len(), 2);
            let (p, q) = (boxes[0], boxes[1]);
            assert!(p[2] < q[0] || q[2] < p[0], "{size:?}: side by side");
            assert!(p[1] < q[3] && q[1] < p[3], "{size:?}: level");
            assert!(p[1] > (r.y + r.h) as f32 && q[1] > (r.y + r.h) as f32, "{size:?}: under the name");
        }
        let mut v = all_view(&g, &lib, (1860, 2480), "");
        default_fit(&mut v);
        let pr = plot(&v);
        let card = v.arr.cards[0];
        let mid = (card.bx[0] + card.bx[2]) * 0.5;
        v.ox = mid - (pr.x as f32 + 60.0) / v.zoom;
        draw(&mut v);
        let r = v.caption_list.first().map(|c| c.1).expect("a name at the plot's edge");
        assert_eq!(r.x, pr.x);
        assert!(r.x < pr.x + 60 && pr.x + 60 < r.x + r.w);
        // (both middles off the plot, its right side still on it: no spot, no name, and not one at the edge)
        let main_mid = (card.main[0] + card.main[2]) * 0.5;
        v.ox = mid.max(main_mid) - (pr.x as f32 - 20.0) / v.zoom;
        draw(&mut v);
        assert!(screen_box(&v, card.bx)[2] > pr.x as f32);
        assert_eq!((v.captions, v.caption_want.len()), (0, 1));
    }

    // (c) The Graph of all notebooks opens at most 1x (a linked pair at exactly 1x, dots of at most 30 px; the library
    // shaped like the owner's too), with the names' band inside the plot; Adjacent stops at 1x too; one notebook's view keeps its own ceiling; and All, then
    // Adjacent, then All again, the Fit key, and a turn and back give the same view and arrangement, bit for bit.
    #[test]
    fn the_first_view_opens_at_most_1x_and_comes_back_bit_for_bit() {
        let lib = vec![meal(&[(1, 2)]), daily()];
        let g = laid(&lib, None);
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            assert_eq!(v.zoom, FIT_MAX, "{size:?}");
            assert!((0..v.g.nodes.len()).all(|i| dot_r(&v, i) <= GRAPH_R_MIN + GRAPH_R_SPAN), "{size:?}");
        }
        // (the library shaped like the owner's: its dots at the size the layout gives them, never larger, where 2.3.1
        // opened it at 1.6 to 1.7x)
        let lib = mixed(false);
        let g = laid(&lib, None);
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            let big = (0..v.g.nodes.len()).map(|i| dot_r(&v, i)).fold(0.0f32, f32::max);
            assert!(big <= GRAPH_R_MIN + GRAPH_R_SPAN, "{size:?}: a dot of {big} px");
        }
        let lib = vec![thesis(), garden(), daily()];
        let g = laid(&lib, None);
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            let pr = plot(&v);
            let top = (0..v.g.nodes.len()).map(|i| screen_point(&v, location(&v, i).unwrap()).1 - dot_r(&v, i)).fold(f32::MAX, f32::min);
            assert!(top - caption_band() as f32 >= pr.y as f32, "{size:?}: the band over the top dots is inside the plot");
            let first = (v.zoom, v.ox, v.oy, v.arr.off.clone());
            let centre = around_centre(&v);
            assert!(around(&mut v, centre));
            default_fit(&mut v);
            assert!(v.zoom <= FIT_MAX && v.arr.plot == pr, "{size:?}: Adjacent");
            v.mode = GraphMode::All;
            default_fit(&mut v);
            assert_eq!((v.zoom, v.ox, v.oy, v.arr.off.clone()), first.clone(), "{size:?}: All, Adjacent, All");
            v.ox += 300.0;
            v.zoom *= 1.5;
            default_fit(&mut v);
            assert_eq!((v.zoom, v.ox, v.oy, v.arr.off.clone()), first.clone(), "{size:?}: the Fit key");
            (v.w, v.h) = (size.1, size.0);
            default_fit(&mut v);
            (v.w, v.h) = size;
            default_fit(&mut v);
            assert_eq!((v.zoom, v.ox, v.oy, v.arr.off.clone()), first, "{size:?}: a turn and back");
        }
        // One notebook's view (past the caps) still fits a two-page map past 1x.
        let nb = NotebookInfo { page_ids: vec![1, 2], ..Default::default() };
        let mut nav = Nav::default();
        nav_init(&mut nav);
        assert_eq!(nav_link_set(&mut nav, 1, 5, "p2"), 0);
        let mut one = MapView { open: true, w: 1860, h: 2480, selected: -1, centre: -1, ..Default::default() };
        assert_eq!(graph_build(&mut one.g, &nb, &nav, 1, true), 0);
        assert!(graph_layout(&mut one.g, &mut || {}));
        default_fit(&mut one);
        assert!(one.zoom > FIT_MAX && one.arr.off.is_empty());
    }

    // (d) The open page's label comes before the names, the open notebook's name first among them; page labels go round
    // the names; and names never count against the page labels' cap.
    #[test]
    fn the_open_pages_label_then_the_names_then_the_other_labels() {
        let lib = mixed(false);
        let g = laid(&lib, Some(("20261102-083015-3f2a", 7)));
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "20261102-083015-3f2a");
            default_fit(&mut v);
            draw(&mut v);
            assert_first_sight(&v, &format!("from Thesis at {size:?}"));
            let open = (0..v.g.nodes.len()).find(|&i| v.g.nodes[i].open).unwrap();
            let at = |r: Rect| v.labels.iter().position(|&l| l == r).unwrap();
            let open_label = v.label_nodes.iter().find(|l| l.0 == open).map(|l| at(l.1)).expect("the open page's label");
            assert!(v.caption_list.iter().all(|c| at(c.1) > open_label), "{size:?}");
            assert!(v.label_nodes.iter().filter(|l| l.0 != open).all(|l| at(l.1) > at(v.caption_list[0].1)), "{size:?}");
            assert_eq!(v.caption_list[0].0, editor_book(&v), "{size:?}: the open notebook's name first");
        }
        let lib = many(120);
        let g = laid(&lib, None);
        let mut v = all_view(&g, &lib, (1860, 2480), "");
        default_fit(&mut v);
        draw(&mut v);
        assert!(v.zoom < 2.0);
        assert_eq!(v.labels.len(), v.captions + v.label_nodes.len());
        assert!(v.captions <= NAMES_MAX && v.label_nodes.len() <= LABELS_ALL);
        assert!(v.captions + v.label_nodes.len() > LABELS_ALL, "names count apart from the page labels' cap");
    }

    // The names come after the selected pages' labels even when those fill the page labels' cap below 2x (a lasso of
    // more pages than LABELS_ALL): they are drawn all the same.
    #[test]
    fn the_names_are_drawn_when_the_selected_pages_fill_the_labels_cap() {
        // (one notebook's 132 pages in a chain down 6 columns of 22, the last 20 named, the rest selected)
        let (cols, rows) = (6u32, 22u32);
        let n = cols * rows;
        let names: Vec<(u32, String)> = (n - 19..=n).map(|p| (p, format!("Named {p}"))).collect();
        let named: Vec<(u32, &str)> = names.iter().map(|(p, s)| (*p, s.as_str())).collect();
        let links: Vec<(u32, u32)> = (1..n).map(|p| (p, p + 1)).collect();
        let lib = vec![book("20261101-100000-aaaa", "Long chain", n, &named, &links)];
        let mut g = laid(&lib, None);
        for p in 1..=n {
            let i = graph_node_in(&g, 0, p) as usize;
            let (col, k) = ((p - 1) / rows, (p - 1) % rows);
            let row = if col % 2 == 0 { k } else { rows - 1 - k };
            (g.nodes[i].x, g.nodes[i].y) = (col as f32 * 300.0, row as f32 * 87.0);
        }
        let mut v = all_view(&g, &lib, (1860, 2480), "");
        default_fit(&mut v);
        assert!(v.zoom < 2.0, "{}", v.zoom);
        v.picked = v.g.nodes.iter().map(|nd| nd.pid <= n - 20).collect();
        draw(&mut v);
        assert_eq!(v.label_nodes.len(), LABELS_ALL, "the cap reached among the selected pages' labels");
        assert!(v.label_nodes.iter().all(|l| is_selected(&v, l.0)));
        assert_eq!((v.captions, v.caption_want.len()), (1, 1), "the name drawn all the same");
        assert_eq!(probe(&v, "labels.faults"), "0 0 0");
    }

    // (e) At most NAMES_MAX names a render; once the view is panned, only names of notebooks on the plot, none at its
    // edge for a notebook whose pages are off it.
    #[test]
    fn names_stop_at_the_cap_and_none_is_pinned_to_the_edge() {
        let lib = many(200);
        let g = laid(&lib, None);
        let mut v = all_view(&g, &lib, (1920, 2560), "");
        default_fit(&mut v);
        draw(&mut v);
        assert!(v.captions <= NAMES_MAX && v.caption_list.len() == v.captions);
        let pr = plot(&v);
        v.ox += pr.w as f32 * 0.5 / v.zoom;
        v.oy += pr.h as f32 * 0.5 / v.zoom;
        draw(&mut v);
        assert_eq!(probe(&v, "labels.faults"), "0 0 0");
        for &(b, r, _, _) in &v.caption_list {
            let card = v.arr.cards.iter().find(|d| d.book == b).unwrap();
            let s = screen_box(&v, card.bx);
            let mid = (s[0] + s[2]) * 0.5;
            assert!(mid >= pr.x as f32 && mid <= (pr.x + pr.w) as f32 && r.x < s[2] as i32 && s[0] < (r.x + r.w) as f32);
        }
    }

    // (f) The name probes read 0 in Adjacent and on the List tab.
    #[test]
    fn the_name_probes_read_0_outside_view_all() {
        let lib = mixed(false);
        let g = laid(&lib, None);
        let mut v = all_view(&g, &lib, (1860, 2480), "");
        default_fit(&mut v);
        draw(&mut v);
        assert_eq!((probe(&v, "captions"), probe(&v, "islands")), ("6".to_string(), "6".to_string()));
        let centre = around_centre(&v);
        assert!(around(&mut v, centre));
        default_fit(&mut v);
        draw(&mut v);
        assert_eq!((probe(&v, "captions"), probe(&v, "islands"), probe(&v, "captions.missing")), ("0".into(), "0".into(), String::new()));
        v.mode = GraphMode::All;
        default_fit(&mut v);
        v.list = true;
        draw(&mut v);
        assert_eq!((probe(&v, "captions"), probe(&v, "islands")), ("0".into(), "0".into()));
    }

    // The store's own graph-all.ini, in a scratch root: two notebooks and one linked into the second's group.
    fn library_root(tag: &str) -> (std::path::PathBuf, NotebookInfo, Nav) {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let root = std::env::temp_dir().join(format!("grimoire-map-names-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        store_init(root.to_str().unwrap());
        mapview_forget_all_ini();
        let mk = |name: &str, n: u32, links: &[(u32, String)]| {
            let mut nb = NotebookInfo::default();
            assert_eq!(store_create(name, "", PAPER_BLANK, &mut nb), 0);
            nb.page_ids = (1..=n).collect();
            nb.next_page_id = n + 1;
            assert_eq!(store_save_info(&mut nb), 0);
            let mut nav = Nav::default();
            nav_init(&mut nav);
            for (k, (pid, t)) in links.iter().enumerate() {
                assert_eq!(nav_link_set(&mut nav, *pid, k as u32 + 1, t), 0);
            }
            assert_eq!(nav_save_links(nb.id.as_str(), &mut nav, &nb), 0);
            (nb, nav)
        };
        let (a, anav) = mk("Field notes", 6, &[(1, "p2".into()), (2, "p3".into()), (3, "p4".into())]);
        let (b, _) = mk("Recipes", 4, &[(1, "p2".into()), (2, "p3".into()), (3, "p1".into())]);
        sleep_ms(1100); // (ids are times to the second: the third is newer)
        let _c = mk("Sketches", 3, &[(1, nav_notebook_target(b.id.as_str(), 2).unwrap())]);
        let mut n = 0;
        while libindex_step() {
            n += 1;
            assert!(n < 10_000);
        }
        (root, a, anav)
    }

    // (g) A layout kept from before is named at every size and never written: graph-all.ini's bytes and time stay, and
    // every position in the model is the file's.
    #[test]
    fn a_kept_layout_is_named_and_never_written() {
        let (root, a, anav) = library_root("kept");
        let mut app = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        canvas_init(&mut app.screen, app.w, app.h);
        let mut v = MapView::default();
        assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, false, None));
        mapview_close(&mut v);
        let path = graph_all_ini_path();
        let (bytes, time) = (std::fs::read(&path).unwrap(), std::fs::metadata(&path).unwrap().modified().unwrap());
        let mut kept = GraphAllIni::default();
        assert_eq!(graph_all_ini_read_path(&path, &mut kept), 0);
        sleep_ms(20);
        for size in SCREENS {
            mapview_forget_all_ini();
            (app.w, app.h) = size;
            canvas_init(&mut app.screen, app.w, app.h);
            assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, false, None));
            assert_eq!(v.layout, MapLayout::Done);
            assert_eq!(probe(&v, "captions.missing"), "", "{size:?}");
            assert_eq!(v.captions, 3, "{size:?}: Field notes, Recipes, and Sketches by its page in Recipes' group");
            for n in &v.g.nodes {
                let p = kept.pos.iter().find(|p| p.id == v.g.books[n.book as usize] && p.pid == n.pid).expect("kept");
                assert_eq!((n.x, n.y), (p.x as f32, p.y as f32));
            }
            mapview_close(&mut v);
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), time);
        while bg_busy() {
            let mut k = -1;
            bg_poll_job(Some(&mut k), None);
            sleep_ms(2);
        }
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }

    // A moved view keeps the dot it was anchored on (the selected one) under the same point when the library is built
    // again (a notebook added) and when a layout is adopted, though the groups are arranged again.
    #[test]
    fn a_moved_view_keeps_its_dot_through_a_rebuild_and_an_adopted_layout() {
        let (root, a, anav) = library_root("moved");
        let mut app = App { w: 1920, h: 2560, dpi: 300.0, ..Default::default() };
        canvas_init(&mut app.screen, app.w, app.h);
        let mut v = MapView::default();
        assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, false, None));
        let key = format!("{}:3", a.id.as_str());
        v.selected = node_spec(&v, &key);
        assert!(v.selected >= 0);
        v.ox -= 120.0;
        v.view_touched = true;
        let at = |v: &MapView| screen_point(v, location(v, node_spec(v, &key) as usize).unwrap());
        let before = at(&v);
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Later", "", PAPER_BLANK, &mut nb), 0);
        nb.page_ids = vec![1, 2];
        nb.next_page_id = 3;
        assert_eq!(store_save_info(&mut nb), 0);
        let mut nav = Nav::default();
        nav_init(&mut nav);
        assert_eq!(nav_link_set(&mut nav, 1, 1, "p2"), 0);
        assert_eq!(nav_save_links(nb.id.as_str(), &mut nav, &nb), 0);
        let mut n = 0;
        while libindex_step() {
            n += 1;
            assert!(n < 10_000);
        }
        assert!(mapview_library_refresh(&mut v, &mut app, &a, &anav, now_ms().wrapping_add(5000)));
        assert_eq!(v.arr.cards.len(), 3, "the new notebook's card");
        let after = at(&v);
        assert!((after.0 - before.0).abs() < 0.01 && (after.1 - before.1).abs() < 0.01, "{before:?} {after:?}");
        // (a layout child's positions: the kept ones, twice as far apart)
        let mut ini = GraphAllIni::default();
        assert_eq!(graph_all_ini_read_path(&graph_all_ini_path(), &mut ini), 0);
        for p in &mut ini.pos {
            (p.x, p.y) = (p.x * 2, p.y * 2);
        }
        assert_eq!(graph_all_ini_write_path(&graph_all_ini_path(), &mut ini), 0);
        v.layout = MapLayout::Running;
        v.job_done = true;
        mapview_tick(&mut v, &mut app, now_ms().wrapping_add(10_000));
        assert_eq!(v.layout, MapLayout::Done);
        let adopted = at(&v);
        assert!((adopted.0 - before.0).abs() < 0.01 && (adopted.1 - before.1).abs() < 0.01, "{before:?} {adopted:?}");
        assert!(v.view_touched);
        mapview_close(&mut v);
        while bg_busy() {
            let mut k = -1;
            bg_poll_job(Some(&mut k), None);
            sleep_ms(2);
        }
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }

    // A view the user moved comes back over the arrangement it was made with: after a Fit with the selection card up
    // (a shorter plot), kept, closed and opened again, its dot is back under the same point.
    #[test]
    fn a_moved_view_comes_back_over_its_own_arrangement() {
        let (root, a, anav) = library_root("restore");
        let mut app = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        canvas_init(&mut app.screen, app.w, app.h);
        let mut v = MapView::default();
        assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, false, None));
        let key = format!("{}:2", a.id.as_str());
        v.selected = node_spec(&v, &key);
        default_fit(&mut v);
        let short = v.arr.plot;
        v.ox += 40.0;
        v.view_touched = true;
        let at = |v: &MapView| screen_point(v, location(v, node_spec(v, &key) as usize).unwrap());
        let before = at(&v);
        let keep = mapview_keep(&v);
        mapview_close(&mut v);
        assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, false, None));
        assert!(v.arr.plot != short, "the open arranges for the whole plot");
        mapview_restore(&mut v, &mut app, &anav, &keep);
        assert_eq!(v.arr.plot, short);
        let after = at(&v);
        assert!((after.0 - before.0).abs() < 0.01 && (after.1 - before.1).abs() < 0.01, "{before:?} {after:?}");
        mapview_close(&mut v);
        while bg_busy() {
            let mut k = -1;
            bg_poll_job(Some(&mut k), None);
            sleep_ms(2);
        }
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }

    // A tap on a notebook's name fits the view to its pages, with its name over them (one view change: no selection,
    // the view marked moved); a second tap fits the whole map again, as it opened; after a pan the next tap fits the
    // notebook again. A notebook named over its pages in another's group answers too.
    #[test]
    fn a_tap_on_a_name_fits_its_notebook_and_a_second_tap_the_whole_map() {
        let lib = mixed(false);
        let g = laid(&lib, None);
        let mut v = all_view(&g, &lib, (1920, 2560), "");
        let mut a = App { w: 1920, h: 2560, dpi: 300.0, ..Default::default() };
        canvas_init(&mut a.screen, a.w, a.h);
        canvas_init(&mut v.canvas, a.w, a.h);
        let mut nav = Nav::default();
        nav_init(&mut nav);
        default_fit(&mut v);
        let whole = full(&v);
        mapview_draw(&mut v, &mut a, &nav, whole);
        let first = (v.zoom, v.ox, v.oy);
        let mut t = 1000;
        let mut tap = |v: &mut MapView, a: &mut App, name: &str| {
            let (x, y) = mapview_control_point(v, &format!("name.{name}")).unwrap_or_else(|| panic!("{name}'s name is a control"));
            assert_eq!(probe(v, &format!("ui_at.{x}.{y}")), format!("name.{name}"));
            t += 1000;
            mapview_pointer(v, a, &nav, 0, &InEvent { type_: InType::TouchDown, x, y, t_ms: t, ..Default::default() });
            mapview_pointer(v, a, &nav, 2, &InEvent { type_: InType::TouchUp, x, y, t_ms: t + 50, ..Default::default() })
        };
        for name in [TRAVEL, SKETCH] {
            assert_eq!(tap(&mut v, &mut a, name), MapResult::None);
            assert_eq!((probe(&v, "fitted").as_str(), probe(&v, "touched").as_str(), v.selected), (name, "1", -1));
            assert!(v.zoom > first.0 && v.zoom <= NAME_FIT_MAX, "{name}: {}", v.zoom);
            let pr = plot(&v);
            let b = v.g.books.iter().position(|b| *b == name).unwrap() as u16;
            for i in (0..v.g.nodes.len()).filter(|&i| v.g.nodes[i].book == b) {
                let (x, y) = screen_point(&v, location(&v, i).unwrap());
                assert!(rect_contains(pr, x as i32, y as i32), "{name}: its pages in the plot");
            }
            assert!(v.caption_list.iter().any(|c| c.0 == b), "{name}: its name over them");
            assert_eq!((probe(&v, "labels.cut").as_str(), probe(&v, "labels.faults").as_str()), ("0", "0 0 0"), "{name}");
            tap(&mut v, &mut a, name);
            assert_eq!((v.zoom, v.ox, v.oy), first, "{name}: a second tap, the whole map");
            assert_eq!((probe(&v, "fitted").as_str(), probe(&v, "touched").as_str()), ("", "0"));
        }
        tap(&mut v, &mut a, TRAVEL);
        let fitted = (v.zoom, v.ox, v.oy);
        mapview_pointer(&mut v, &mut a, &nav, 0, &InEvent { type_: InType::TouchDown, x: 900.0, y: 1400.0, t_ms: 50_000, ..Default::default() });
        mapview_pointer(&mut v, &mut a, &nav, 1, &InEvent { type_: InType::TouchMove, x: 1000.0, y: 1500.0, t_ms: 50_200, ..Default::default() });
        mapview_pointer(&mut v, &mut a, &nav, 2, &InEvent { type_: InType::TouchUp, x: 1000.0, y: 1500.0, t_ms: 50_240, ..Default::default() });
        assert_eq!(probe(&v, "fitted"), "");
        tap(&mut v, &mut a, TRAVEL);
        assert_eq!((v.zoom, v.ox, v.oy), fitted, "after a pan the tap fits the notebook again");
    }

    // A notebook whose pages are all in another notebook's group (one link across) is named next to its own pages there.
    #[test]
    fn a_notebook_inside_another_notebooks_group_is_named_by_its_own_pages() {
        let lib = mixed(false);
        let g = laid(&lib, None);
        let sketch = g.books.iter().position(|b| *b == SKETCH).unwrap() as u16;
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            draw(&mut v);
            assert!(v.arr.cards.iter().all(|d| d.book != sketch), "{size:?}: no group at home");
            let (_, r, spot, _) = *v.caption_list.iter().find(|c| c.0 == sketch).unwrap_or_else(|| panic!("{size:?}: Sketchbook named"));
            assert!(spot >= 4, "{size:?}: by its own pages");
            let mut own = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for i in (0..v.g.nodes.len()).filter(|&i| v.g.nodes[i].book == sketch) {
                let (x, y) = screen_point(&v, location(&v, i).unwrap());
                let d = dot_r(&v, i);
                own = [own[0].min(x - d), own[1].min(y - d), own[2].max(x + d), own[3].max(y + d)];
            }
            let gap_x = (own[0] - (r.x + r.w) as f32).max(r.x as f32 - own[2]).max(0.0);
            let gap_y = (own[1] - (r.y + r.h) as f32).max(r.y as f32 - own[3]).max(0.0);
            assert!(gap_x.hypot(gap_y) <= (caption_gap() + 1) as f32, "{size:?}: {r:?} beside {own:?}");
        }
    }

    // The cards go in the notebooks' order (the order they were made in): a notebook that grows moves no other notebook to
    // another row, and a notebook made later comes after the others.
    #[test]
    fn a_growing_notebook_keeps_the_rows_and_a_new_one_comes_last() {
        let mut ini = GraphAllIni::default();
        let g0 = visit(&mixed(false), &mut ini);
        let grown = visit(&mixed(true), &mut ini.clone());
        let mut later = mixed(false);
        later.push(book("20261201-090000-4d2e", "Field Recordings", 6, &[(1, "Harbour"), (2, "Market")], &[(1, 2)]));
        let added = visit(&later, &mut ini.clone());
        for size in SCREENS {
            let rows = |g: &GraphModel, lib: &[GraphBook]| {
                let mut v = all_view(g, lib, size, "");
                default_fit(&mut v);
                (v.arr.per_row, probe(&v, "rows"), v.arr.cards.iter().map(|d| v.g.books[d.book as usize]).collect::<Vec<_>>())
            };
            let (k0, rows0, order0) = rows(&g0, &mixed(false));
            assert!(order0.windows(2).all(|w| w[0] < w[1]), "{size:?}: the notebooks' order");
            let (k1, rows1, _) = rows(&grown, &mixed(true));
            assert_eq!((k1, rows1), (k0, rows0.clone()), "{size:?}: Travel 2026 grew");
            let (k2, rows2, order2) = rows(&added, &later);
            assert_eq!(&order2[..order0.len()], &order0[..], "{size:?}");
            assert_eq!(order2.last().unwrap().as_str(), "20261201-090000-4d2e");
            if k2 == k0 {
                assert!(rows2.starts_with(&rows0), "{size:?}: {rows0} then {rows2}");
            }
        }
    }

    // Each group moves whole (one offset for all its pages, so its shape and lines are the layout's), the model's
    // positions are never changed, and no two groups' dots touch on the screen.
    #[test]
    fn groups_move_whole_and_never_touch() {
        for lib in [mixed(false), vec![physics(true), daily()], many(30)] {
            let g = laid(&lib, None);
            let before: Vec<(u32, u32)> = g.nodes.iter().map(|n| (n.x.to_bits(), n.y.to_bits())).collect();
            for size in SCREENS {
                let mut v = all_view(&g, &lib, size, "");
                default_fit(&mut v);
                draw(&mut v);
                assert_eq!(v.g.nodes.iter().map(|n| (n.x.to_bits(), n.y.to_bits())).collect::<Vec<_>>(), before);
                let mut moves: Vec<Option<(f32, f32)>> = vec![None; v.g.ncomp.max(0) as usize];
                let mut boxes = vec![[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; moves.len()];
                for (i, n) in v.g.nodes.iter().enumerate() {
                    let p = location(&v, i).unwrap();
                    let c = n.comp as usize;
                    let d = (p.0 - n.x, p.1 - n.y);
                    let m = *moves[c].get_or_insert(d);
                    assert!((m.0 - d.0).abs() < 0.01 && (m.1 - d.1).abs() < 0.01, "{size:?}: group {c} moved whole");
                    let (x, y) = screen_point(&v, p);
                    let r = dot_r(&v, i) + knockout(&v, dot_r(&v, i));
                    boxes[c] = [boxes[c][0].min(x - r), boxes[c][1].min(y - r), boxes[c][2].max(x + r), boxes[c][3].max(y + r)];
                }
                for p in 0..boxes.len() {
                    for q in p + 1..boxes.len() {
                        let (s, t) = (boxes[p], boxes[q]);
                        assert!(s[2] <= t[0] || t[2] <= s[0] || s[3] <= t[1] || t[3] <= s[1], "{size:?}: groups {p} and {q} touch");
                    }
                }
            }
        }
    }

    // Names cost the first view half its zoom at most: past that, the notebooks with the most pages get room for theirs.
    #[test]
    fn names_cost_at_most_half_the_zoom_and_go_to_the_biggest_first() {
        let mut lib = many(60);
        for b in lib.iter_mut().take(5) {
            b.links.extend((2..6).map(|p| GraphLink { src: p, to: GraphTo::Page(p + 1) }));
            b.links.sort_unstable();
            b.pages = (1..=8).collect();
        }
        let g = laid(&lib, None);
        let mut kept_some = false;
        for size in SCREENS {
            let v = all_view(&g, &lib, size, "");
            let plan = arrange_plan(&v, plot(&v)).unwrap();
            assert!(plan.zoom >= NAMES_COST * plan.bare - 1e-4, "{size:?}: {} against {}", plan.zoom, plan.bare);
            if plan.room.iter().any(|&r| !r) {
                kept_some = true;
                let least = (0..plan.cards.len()).filter(|&i| plan.room[i]).map(|i| plan.cards[i].2).min().unwrap_or(0);
                assert!((0..plan.cards.len()).filter(|&i| !plan.room[i]).all(|i| plan.cards[i].2 <= least), "{size:?}: the biggest first");
            }
        }
        assert!(kept_some, "names that would cost more than half the zoom: room for the biggest notebooks' only");
        // (with room for every name, the rows the plan made have the cards in the notebooks' order, k a row)
        let lib = mixed(false);
        let g = laid(&lib, None);
        let v = all_view(&g, &lib, (1920, 2560), "");
        let plan = arrange_plan(&v, plot(&v)).unwrap();
        assert!(plan.room.iter().all(|&r| r) && plan.zoom == FIT_MAX && plan.k == 2);
    }

    // A page label goes where it covers no link line when it can (a page in the middle of a straight chain, its right
    // and left spots free but on the line: above or on a diagonal), and stays nearer its own dot than any other.
    #[test]
    fn a_label_covers_no_line_where_it_need_not() {
        let lib = vec![book("20261101-100000-aaaa", "Chain", 5, &[(1, "First page"), (2, "Middle page"), (3, "Last page")], &[(1, 2), (2, 3)])];
        let mut g = laid(&lib, None);
        let order: Vec<usize> = [1u32, 2, 3].iter().map(|&p| graph_node_in(&g, 0, p) as usize).collect();
        for (k, &i) in order.iter().enumerate() {
            (g.nodes[i].x, g.nodes[i].y) = (k as f32 * 400.0, 0.0);
        }
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            draw(&mut v);
            assert_eq!((probe(&v, "labels.cut").as_str(), probe(&v, "labels.forced").as_str(), probe(&v, "labels.far").as_str()), ("0", "0", "0"), "{size:?}");
            let (x, y) = screen_point(&v, location(&v, order[1]).unwrap());
            let r = v.label_nodes.iter().find(|l| l.0 == order[1]).map(|l| l.1).expect("the middle page's label");
            assert!((r.y + r.h) as f32 <= y - 2.0 || r.y as f32 >= y + 2.0, "{size:?}: {r:?} clear of the line through {x},{y}");
        }
    }

    // DotGrid::near counts only the dots it is told to: a name keeps clear of another group's dots, not of its own.
    #[test]
    fn a_name_keeps_clear_of_other_groups_dots_but_not_its_own() {
        let mut g = DotGrid::default();
        g.cells.entry((0, 0)).or_default().push((0, 50.0, 50.0, 10.0, 0));
        g.reach = 10.0;
        let r = Rect::new(70, 40, 100, 20);
        assert!(!g.hits(r, None));
        assert!(g.near(r, (CAPTION_CLEAR - 4.0).max(0.0), |_| true));
        assert!(!g.near(r, (CAPTION_CLEAR - 4.0).max(0.0), |i| i != 0));
    }

    // The arrangement is cheap: a library at the caps' size (8000 linked pages in 4000 groups across 100 notebooks).
    #[test]
    fn the_arrangement_is_cheap_at_the_caps() {
        let mut lib = Vec::new();
        for k in 0..100u32 {
            let mut b = book(&format!("2026{:02}{:02}-100000-{k:04x}", 1 + k / 28 % 12, 1 + k % 28), &format!("Notebook {k}"), 80, &[(1, "First")], &[]);
            b.links = (0..40).map(|j| GraphLink { src: 2 * j + 1, to: GraphTo::Page(2 * j + 2) }).collect();
            lib.push(b);
        }
        let refs: Vec<&GraphBook> = lib.iter().collect();
        let mut g = GraphModel::default();
        assert_eq!(graph_build_all(&mut g, &refs, &[], None), 0);
        assert!(graph_seed(&mut g, &mut || {}));
        assert_eq!((g.nodes.len(), g.ncomp), (8000, 4000));
        let mut v = all_view(&g, &lib, (1860, 2480), "");
        let pr = plot(&v);
        let mut best = f64::MAX;
        for _ in 0..3 {
            let t = std::time::Instant::now();
            assert!(arrange(&mut v, pr));
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        eprintln!("  arrange: 8000 pages in 4000 groups, {best:.1} ms");
        assert!(best < 50.0, "{best} ms");
    }

    // ---- the review's findings (PR #382) ----

    // Whether a dot's marks (its Index lozenge, its broken link's square, as render draws them) meet rect r.
    fn mark_meets(v: &MapView, i: usize, r: Rect) -> bool {
        let Some(p) = location(v, i) else { return false };
        let (x, y) = screen_point(v, p);
        let (n, d) = (v.g.nodes[i], dot_r(v, i));
        let lozenge = n.index_links > 0 && {
            let (cx, cy) = (x + d, y - d);
            let (nx, ny) = (cx.clamp(r.x as f32, (r.x + r.w) as f32), cy.clamp(r.y as f32, (r.y + r.h) as f32));
            (cx - nx).abs() + (cy - ny).abs() < u(8.0) as f32
        };
        let square = n.broken > 0 && rect_overlaps(Rect::new((x + d * 0.7) as i32, (y + d * 0.7) as i32, u(16.0), u(16.0)), r);
        lozenge || square
    }

    // The open page's label, and a selected page's, keep out of the band the arrangement kept for a notebook's name when
    // they can. A card's top page with a link going down to its right at 20 degrees: its label's right spot is on the
    // line and its upper right in the band; the card is tall, so its bottom is at the plot's and there is no room under
    // it. The name still shows in its band, from the notebook and with that page selected.
    #[test]
    fn the_open_and_selected_pages_labels_leave_the_names_band_to_the_name() {
        const ID: &str = "20261101-100000-aaaa";
        let lib = vec![book(ID, "A notebook with a long name", 6, &[(1, "Top page"), (2, "Side page"), (3, "Bottom page")], &[(1, 2), (1, 3)])];
        let place = |g: &mut GraphModel| {
            for (p, x, y) in [(1u32, 0.0f32, 0.0f32), (2, 300.0, 109.0), (3, 0.0, 2400.0)] {
                let i = graph_node_in(g, 0, p) as usize;
                (g.nodes[i].x, g.nodes[i].y) = (x, y);
            }
        };
        let mut opened = laid(&lib, Some((ID, 1)));
        place(&mut opened);
        let mut plain = laid(&lib, None);
        place(&mut plain);
        for size in SCREENS {
            let mut v = all_view(&opened, &lib, size, ID);
            default_fit(&mut v);
            draw(&mut v);
            assert_eq!(probe(&v, "captions.missing"), "", "{size:?}: from the notebook");
            assert_eq!(v.caption_list[0].2, 0, "{size:?}: from the notebook, in its band");
            assert_eq!(probe(&v, "labels.faults"), "0 0 0", "{size:?}");
            let mut v = all_view(&plain, &lib, size, "");
            default_fit(&mut v);
            v.selected = graph_node_in(&v.g, 0, 1);
            draw(&mut v);
            assert_eq!(probe(&v, "captions.missing"), "", "{size:?}: selected");
            assert_eq!(v.caption_list[0].2, 0, "{size:?}: selected, in its band");
        }
    }

    // A notebook whose pages are in two other notebooks' groups (one link into each) is named next to one of its pages,
    // not over the gap between the groups.
    #[test]
    fn a_notebook_with_pages_in_two_groups_is_named_by_one_of_them() {
        const A: &str = "20261001-100000-0a0a";
        const B: &str = "20261002-100000-0b0b";
        const C: &str = "20261003-100000-0c0c";
        let mut gamma = book(C, "Gamma", 4, &[(1, "Gamma one"), (2, "Gamma two")], &[]);
        to_other(&mut gamma, 1, A, 1);
        to_other(&mut gamma, 2, B, 3);
        let lib = vec![
            book(A, "Alpha", 3, &[(1, "Alpha one"), (2, "Alpha two"), (3, "Alpha three")], &[(1, 2), (2, 3)]),
            book(B, "Beta", 3, &[(1, "Beta one"), (2, "Beta two"), (3, "Beta three")], &[(1, 2), (2, 3)]),
            gamma,
        ];
        let g = laid(&lib, None);
        let c = g.books.iter().position(|b| *b == C).unwrap() as u16;
        let comps: std::collections::BTreeSet<i32> = g.nodes.iter().filter(|n| n.book == c).map(|n| n.comp).collect();
        assert_eq!(comps.len(), 2, "Gamma's pages in two groups");
        for size in SCREENS {
            let mut v = all_view(&g, &lib, size, "");
            default_fit(&mut v);
            draw(&mut v);
            assert!(v.arr.cards.iter().all(|d| d.book != c), "{size:?}: no group at home");
            assert_eq!(probe(&v, "captions.missing"), "", "{size:?}");
            let (_, r, spot, _) = *v.caption_list.iter().find(|e| e.0 == c).unwrap();
            assert!(spot >= 4, "{size:?}: by its own pages");
            let near = (0..v.g.nodes.len()).filter(|&i| v.g.nodes[i].book == c).any(|i| {
                let (x, y) = screen_point(&v, location(&v, i).unwrap());
                let d = dot_r(&v, i);
                let gx = ((x - d) - (r.x + r.w) as f32).max(r.x as f32 - (x + d)).max(0.0);
                let gy = ((y - d) - (r.y + r.h) as f32).max(r.y as f32 - (y + d)).max(0.0);
                gx.hypot(gy) <= (caption_gap() + 1) as f32
            });
            assert!(near, "{size:?}: {r:?} next to one of Gamma's pages");
        }
    }

    // An untouched view is not arranged anew for the shorter plot a selected page's card leaves: a rename (the model built
    // again with the page selected), a refresh of the library and an adopted layout keep the arrangement, the zoom and
    // the offsets the open made, bit for bit.
    #[test]
    fn an_untouched_view_keeps_its_arrangement_through_a_rename_a_refresh_and_an_adopted_layout() {
        let (root, a, anav) = library_root("untouched");
        let mut app = App { w: 2480, h: 1860, dpi: 300.0, ..Default::default() };
        canvas_init(&mut app.screen, app.w, app.h);
        let mut v = MapView::default();
        assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, false, None));
        let seen = |v: &MapView| {
            let off: Vec<(u32, u32)> = v.arr.off.iter().map(|o| (o.0.to_bits(), o.1.to_bits())).collect();
            (v.arr.plot, v.arr.per_row, v.zoom.to_bits(), v.ox.to_bits(), v.oy.to_bits(), off)
        };
        let first = seen(&v);
        assert!(!v.view_touched && !v.arr.cards.is_empty());
        v.selected = node_spec(&v, &format!("{}:2", a.id.as_str()));
        assert!(v.selected >= 0 && plot(&v) != first.0, "the card shortens the plot");
        assert!(mapview_rebuild(&mut v, &mut app, &a, &anav, 1));
        assert!(v.selected >= 0 && !v.view_touched);
        assert_eq!(seen(&v), first, "a rename");
        v.index_gen = libindex_generation().wrapping_add(1);
        mapview_library_refresh(&mut v, &mut app, &a, &anav, now_ms().wrapping_add(5000));
        assert_eq!(v.index_gen, libindex_generation(), "refreshed");
        assert_eq!(seen(&v), first, "a refresh");
        v.layout = MapLayout::Running;
        v.job_done = true;
        mapview_tick(&mut v, &mut app, now_ms().wrapping_add(10_000));
        assert_eq!(v.layout, MapLayout::Done);
        assert_eq!(seen(&v), first, "an adopted layout");
        mapview_close(&mut v);
        while bg_busy() {
            let mut k = -1;
            bg_poll_job(Some(&mut k), None);
            sleep_ms(2);
        }
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }

    // A name keeps clear of every dot's rings (the selected ring reaches 12 px out) and of every dot's marks (the Index
    // lozenge, a broken link's square), and so does every page label.
    #[test]
    fn names_and_labels_keep_clear_of_every_dots_rings_and_marks() {
        for lib in [mixed(false), vec![physics(true), daily()], vec![thesis(), garden(), daily()]] {
            let mut g = laid(&lib, None);
            for n in &mut g.nodes {
                (n.index_links, n.broken) = (1, 1);
            }
            for size in SCREENS {
                let mut v = all_view(&g, &lib, size, "");
                default_fit(&mut v);
                draw(&mut v);
                assert_eq!(probe(&v, "captions.missing"), "", "{size:?}");
                for i in 0..v.g.nodes.len() {
                    let (x, y) = screen_point(&v, location(&v, i).unwrap());
                    for &(b, r, _, _) in &v.caption_list {
                        let (nx, ny) = (x.clamp(r.x as f32, (r.x + r.w) as f32), y.clamp(r.y as f32, (r.y + r.h) as f32));
                        assert!((x - nx).hypot(y - ny) >= dot_r(&v, i) + 12.0, "{size:?}: notebook {b}'s name {r:?} over node {i}'s ring");
                        assert!(!mark_meets(&v, i, r), "{size:?}: notebook {b}'s name {r:?} over node {i}'s marks");
                    }
                    for &(j, r, _) in &v.label_nodes {
                        assert!(!mark_meets(&v, i, r), "{size:?}: node {j}'s label {r:?} over node {i}'s marks");
                    }
                }
            }
        }
    }

    // A page label keeps clear of its own dot's Index lozenge and broken link's square: a chain's middle page, its right
    // and left spots on the line, takes neither the diagonal over its lozenge nor the one over its square.
    #[test]
    fn a_label_keeps_clear_of_its_dots_marks() {
        // (notebooks with no name, so no name over the middle page takes its upper right first)
        let lib = vec![
            book("20261101-100000-aaaa", "", 5, &[(1, "First page"), (2, "Middle page"), (3, "Last page")], &[(1, 2), (2, 3)]),
            book("20261102-100000-bbbb", "", 5, &[(1, "First page"), (2, "Middle page"), (3, "Last page"), (4, "Far page")], &[(1, 2), (2, 3), (2, 4)]),
        ];
        for (b, marks) in [(0usize, (1, 0)), (1, (0, 1)), (1, (1, 1))] {
            let one = vec![lib[b].clone()];
            let mut g = laid(&one, None);
            let at = |g: &GraphModel, p: u32| graph_node_in(g, 0, p) as usize;
            for (p, x, y) in [(1u32, 0.0f32, 0.0f32), (2, 400.0, 0.0), (3, 800.0, 0.0), (4, 683.0, -283.0)] {
                if p <= one[0].pages.len() as u32 && graph_node_in(&g, 0, p) >= 0 {
                    let i = at(&g, p);
                    (g.nodes[i].x, g.nodes[i].y) = (x, y);
                }
            }
            let mid = at(&g, 2);
            (g.nodes[mid].index_links, g.nodes[mid].broken) = marks;
            for size in SCREENS {
                for zoomed in [false, true] {
                    let mut v = all_view(&g, &one, size, "");
                    default_fit(&mut v);
                    if zoomed {
                        // (zoomed in 2x about the middle page, as the keys do)
                        let pr = plot(&v);
                        let (cx, cy) = location(&v, mid).unwrap();
                        v.zoom = 2.0;
                        v.ox = cx - (pr.x + pr.w / 2) as f32 / v.zoom;
                        v.oy = cy - (pr.y + pr.h / 2) as f32 / v.zoom;
                    }
                    draw(&mut v);
                    let r = v.label_nodes.iter().find(|l| l.0 == mid).map(|l| l.1).expect("the middle page's label");
                    assert!(!mark_meets(&v, mid, r), "notebook {b} {marks:?} at {size:?}, zoomed {zoomed}: {r:?}");
                }
            }
        }
    }

    // A pen's tap on a name that reaches the app as two taps (the stylus bouncing, sooner than PEN_REOPEN_MS) is one tap:
    // the second neither fits the whole map again nor selects a dot under it; a later tap does.
    #[test]
    fn a_pen_bounce_after_a_tap_on_a_name_is_not_a_second_tap() {
        let lib = mixed(false);
        let g = laid(&lib, None);
        let mut v = all_view(&g, &lib, (1920, 2560), "");
        let mut a = App { w: 1920, h: 2560, dpi: 300.0, ..Default::default() };
        canvas_init(&mut a.screen, a.w, a.h);
        canvas_init(&mut v.canvas, a.w, a.h);
        let mut nav = Nav::default();
        nav_init(&mut nav);
        default_fit(&mut v);
        let whole = full(&v);
        mapview_draw(&mut v, &mut a, &nav, whole);
        let pen = |v: &mut MapView, a: &mut App, (x, y): (f32, f32), t: u32| {
            mapview_pointer(v, a, &nav, 0, &InEvent { type_: InType::PenDown, x, y, t_ms: t, ..Default::default() });
            mapview_pointer(v, a, &nav, 2, &InEvent { type_: InType::PenUp, x, y, t_ms: t + 30, ..Default::default() })
        };
        let name = format!("name.{TRAVEL}");
        let at = mapview_control_point(&v, &name).unwrap();
        pen(&mut v, &mut a, at, 1000);
        assert_eq!(probe(&v, "fitted"), TRAVEL);
        let fitted = (v.zoom, v.ox, v.oy);
        let at = mapview_control_point(&v, &name).unwrap();
        pen(&mut v, &mut a, at, 1100);
        assert_eq!((probe(&v, "fitted").as_str(), (v.zoom, v.ox, v.oy)), (TRAVEL, fitted), "the bounce on the name");
        let at = mapview_node_point(&v, &format!("{TRAVEL}:1")).unwrap();
        pen(&mut v, &mut a, at, 1200);
        assert_eq!(v.selected, -1, "the bounce on a dot");
        let at = mapview_control_point(&v, &name).unwrap();
        pen(&mut v, &mut a, at, 1030 + PEN_REOPEN_MS);
        assert_eq!(probe(&v, "fitted"), "", "a second tap, later");
    }

    // The arrangement keeps a band for no more names than a render draws (NAMES_MAX): every band kept has its name.
    #[test]
    fn room_is_kept_for_no_more_names_than_a_render_draws() {
        let lib: Vec<GraphBook> = many(100).into_iter().enumerate().map(|(k, mut b)| {
            b.name = format!("N{k}");
            b
        }).collect();
        let g = laid(&lib, None);
        let mut v = all_view(&g, &lib, (1920, 2560), "");
        let plan = arrange_plan(&v, plot(&v)).unwrap();
        assert!(plan.room.iter().filter(|&&r| r).count() <= NAMES_MAX, "{} bands", plan.room.iter().filter(|&&r| r).count());
        default_fit(&mut v);
        draw(&mut v);
        let bands = v.arr.cards.iter().filter(|d| d.room).count();
        assert!(bands > 0);
        assert!(v.arr.cards.iter().filter(|d| d.room).all(|d| v.caption_list.iter().any(|c| c.0 == d.book)), "every band kept has its name");
    }

    // A Graph opened in Adjacent and moved, whose centre loses its links in a refresh, turns to View: All arranged (and
    // fitted), not to the layout's own places under Adjacent's zoom.
    #[test]
    fn a_view_opened_in_adjacent_is_arranged_when_it_turns_to_view_all() {
        let (root, a, mut anav) = library_root("adjacent");
        let mut app = App { w: 1920, h: 2560, dpi: 300.0, ..Default::default() };
        canvas_init(&mut app.screen, app.w, app.h);
        let mut v = MapView::default();
        assert!(mapview_open_scoped(&mut v, &mut app, &a, &anav, 1, true, None));
        assert_eq!((v.mode, v.arr.plot), (GraphMode::Around, Rect::default()));
        v.ox -= 50.0;
        v.view_touched = true;
        nav_link_remove(&mut anav, 1, 1);
        assert_eq!(nav_save_links(a.id.as_str(), &mut anav, &a), 0);
        libindex_note_links(a.id.as_str(), &anav.links);
        assert!(mapview_library_refresh(&mut v, &mut app, &a, &anav, now_ms().wrapping_add(5000)));
        assert_eq!(v.mode, GraphMode::All);
        assert_eq!(v.arr.cards.len(), 2, "arranged");
        assert!(!v.view_touched, "fitted");
        assert_eq!(v.arr.plot, plot(&v));
        // (rearranging a View: All that was never arranged arranges it for the plot)
        v.arr = Arrange::default();
        rearrange(&mut v);
        assert_eq!((v.arr.cards.len(), v.arr.plot), (2, plot(&v)));
        mapview_close(&mut v);
        while bg_busy() {
            let mut k = -1;
            bg_poll_job(Some(&mut k), None);
            sleep_ms(2);
        }
        mapview_forget_all_ini();
        std::fs::remove_dir_all(root).unwrap();
    }

    // labels.cut counts a page label or a name over a link line where a free spot clear of lines was there to take,
    // whatever the placement flagged: the chain's middle page's label moved onto the line and flagged forced, then the
    // notebook's name the same.
    #[test]
    fn labels_cut_counts_a_label_or_name_over_a_line_where_a_clear_spot_was_free() {
        let lib = vec![book("20261101-100000-aaaa", "Chain", 5, &[(1, "First page"), (2, "Middle page"), (3, "Last page")], &[(1, 2), (2, 3)])];
        let mut g = laid(&lib, None);
        let order: Vec<usize> = [1u32, 2, 3].iter().map(|&p| graph_node_in(&g, 0, p) as usize).collect();
        for (k, &i) in order.iter().enumerate() {
            (g.nodes[i].x, g.nodes[i].y) = (k as f32 * 400.0, 0.0);
        }
        let mut v = all_view(&g, &lib, (1860, 2480), "");
        default_fit(&mut v);
        draw(&mut v);
        assert_eq!((probe(&v, "labels.cut").as_str(), probe(&v, "labels.forced").as_str()), ("0", "0"));
        let mid = order[1];
        let k = v.label_nodes.iter().position(|l| l.0 == mid).unwrap();
        let old = v.label_nodes[k].1;
        let (x, y) = screen_point(&v, location(&v, mid).unwrap());
        let right = Rect { x: (x + dot_r(&v, mid) + u(16.0) as f32) as i32, y: y as i32 - old.h / 2, w: old.w, h: old.h };
        let at = v.labels.iter().position(|&l| l == old).unwrap();
        v.labels[at] = right;
        v.label_nodes[k] = (mid, right, true);
        assert_eq!(probe(&v, "labels.cut"), "1", "the label");
        let (b, r, _, _) = v.caption_list[0];
        let (x0, _) = screen_point(&v, location(&v, order[0]).unwrap());
        let on = Rect { x: x0 as i32 + 60, y: y as i32 - r.h / 2, w: r.w, h: r.h };
        let at = v.labels.iter().position(|&l| l == r).unwrap();
        v.labels[at] = on;
        v.caption_list[0] = (b, on, 0, true);
        assert_eq!(probe(&v, "labels.cut"), "2", "and the name");
    }

    // A notebook's name is in the theme's button frame: solid black lines on all four sides with white inside, the
    // corners cut (Gothic, with its carved inner line 5 px in) or rounded (Classic, with no inner line).
    #[test]
    fn a_names_tag_is_the_themes_button_frame() {
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let r = Rect::new(20, 20, 320, tag_h());
        for theme in [UiTheme::Gothic, UiTheme::Classic] {
            ui_set_theme(theme);
            let mut c = Canvas::default();
            assert_eq!(canvas_init(&mut c, 360, 100), 0);
            canvas_fill(&mut c, Rect::new(0, 0, 360, 100), 255);
            name_tag(&mut c, r, "Ab");
            let px = |x: i32, y: i32| c.px[(y * c.stride + x) as usize];
            let column: Vec<u8> = (r.y..r.y + 10).map(|y| px(r.x + r.w - 40, y)).collect();
            let (mx, my) = (r.x + r.w - 40, r.y + r.h / 2);
            for (x, y) in [(mx, r.y + 1), (mx, r.y + r.h - 2), (r.x + 1, my), (r.x + r.w - 2, my)] {
                assert_eq!(px(x, y), 0, "{theme:?}: the frame at ({x}, {y}); the top's column {column:?}");
            }
            for (x, y) in [(mx, r.y + 4), (mx, my), (r.x + 4, my)] {
                assert_eq!(px(x, y), 255, "{theme:?}: white at ({x}, {y}); the top's column {column:?}");
            }
            for (x, y) in [(r.x + 1, r.y + 1), (r.x + r.w - 2, r.y + 1), (r.x + 1, r.y + r.h - 2), (r.x + r.w - 2, r.y + r.h - 2)] {
                assert_eq!(px(x, y), 255, "{theme:?}: the corner ({x}, {y}) is outside");
            }
            if theme == UiTheme::Gothic {
                assert_eq!((px(mx, r.y + 5), px(mx, r.y + 6)), (0, 0), "Gothic: the inner line 5 px in; {column:?}");
                assert_eq!(px(r.x + 3, r.y + 3), 255, "Gothic: the corner cut");
            } else {
                assert!((r.y + 3..r.y + 12).all(|y| px(mx, y) == 255), "Classic: no inner line; {column:?}");
            }
            canvas_free(&mut c);
        }
        ui_set_theme(UiTheme::Gothic);
    }

    // Names alone can make the rows fewer cards: the same 30 notebooks, five of them with names long enough that a row's
    // tags no longer fit across, have fewer cards a row, though their count crossed no step of the grid.
    #[test]
    fn long_names_alone_can_make_the_rows_fewer_cards() {
        let short = many(30);
        let mut long = short.clone();
        for b in long.iter_mut().take(5) {
            b.name = format!("{} with a name long enough to reach the cap", b.name);
        }
        let g = laid(&short, None);
        let (vs, vl) = (all_view(&g, &short, (1920, 2560), ""), all_view(&g, &long, (1920, 2560), ""));
        let (ks, kl) = (arrange_plan(&vs, plot(&vs)).unwrap().k, arrange_plan(&vl, plot(&vl)).unwrap().k);
        assert!(kl < ks, "{kl} against {ks}");
    }
}

/// Runner taps resolve the node on this host instead of hard-coding layout coordinates.
pub fn mapview_node_point(v: &MapView, spec: &str) -> Option<(f32, f32)> {
    let i = node_spec(v, spec);
    if !v.open || i < 0 {
        return None;
    }
    let i = i as usize;
    v.hits.iter().find_map(|h| match h.kind {
        MapHitKind::Node(n) if n == i => Some(h.centre),
        _ => None,
    })
}

// A node named as the runner and the probes name one: "<page id>" (a page of the notebook shown, the editor's
// in the Graph of all notebooks) or "<notebook id>:<page id>". -1 for none.
fn node_spec(v: &MapView, spec: &str) -> i32 {
    match spec.split_once(':') {
        Some((id, pid)) => {
            let Ok(pid) = pid.parse::<u32>() else { return -1 };
            if v.scope == MapScope::One {
                return if v.id == id { graph_node_of(&v.g, pid) } else { -1 };
            }
            v.g.books.iter().position(|b| *b == id).map_or(-1, |b| graph_node_in(&v.g, b as u16, pid))
        }
        None => {
            let Ok(pid) = spec.parse::<u32>() else { return -1 };
            if v.scope == MapScope::All { graph_node_in(&v.g, editor_book(v), pid) } else { graph_node_of(&v.g, pid) }
        }
    }
}

/// One navigation bar for the three Index views. Back always returns to the notebook.
pub fn index_navigation(c:&mut Canvas,w:i32,selected:usize)->[Rect;4] {
    let u=ui_px;let top=gui_status_h();let back=Rect::new(u(20.0),top+u(20.0),u(150.0),u(150.0));
    let gap=u(20.0);let first=u(200.0);let width=(w-first-u(20.0)-2*gap)/3;
    let mut tabs=[back;4];ui_button(c,back,IconKind::Back,"",ButtonStyle::Plain);
    for (i,text) in [tr("Graph"),tr("List"),tr("Pages")].into_iter().enumerate(){
        tabs[i+1]=Rect::new(first+i as i32*(width+gap),top+u(20.0),width,u(150.0));
        ui_button(c,tabs[i+1],IconKind::None,text,if i==selected{ButtonStyle::Selected}else{ButtonStyle::Plain});
    }
    canvas_hline(c,0,w,top+u(190.0),u(3.0),0);tabs
}
/// The Graph's bar when it was opened from the Library (no notebook open): Back, and the Graph tab alone, as
/// wide as index_navigation's (there is no List or Pages to go to).
pub fn graph_navigation(c:&mut Canvas,w:i32)->[Rect;2] {
    let u=ui_px;let top=gui_status_h();let back=Rect::new(u(20.0),top+u(20.0),u(150.0),u(150.0));
    let gap=u(20.0);let first=u(200.0);let width=(w-first-u(20.0)-2*gap)/3;
    ui_button(c,back,IconKind::Back,"",ButtonStyle::Plain);
    let tab=Rect::new(first,top+u(20.0),width,u(150.0));
    ui_button(c,tab,IconKind::None,tr("Graph"),ButtonStyle::Selected);
    canvas_hline(c,0,w,top+u(190.0),u(3.0),0);[back,tab]
}
fn render_list(v:&mut MapView,c:&mut Canvas,nav:&Nav) {
    let tabs=index_navigation(c,v.w,1);
    for (i,id) in [BACK,GRAPH,LIST,PAGES].into_iter().enumerate(){v.hits.push(MapHit{rect:tabs[i],kind:MapHitKind::Control(id),centre:(0.0,0.0),radius:0.0});}
    let heading=cformat!(tr("Links from %s"),&v.list_name);
    font_draw_left_name(c,FontFace::Bold,ui_text_size(),Rect::new(u(40.0),gui_status_h()+u(205.0),v.w-u(80.0),u(65.0)),&heading,0);
    let mut y=gui_status_h()+u(290.0);let mut group=String::new();
    if v.list_rows.is_empty(){font_draw_left_name(c,FontFace::Regular,ui_text_size(),Rect::new(u(50.0),y,v.w-u(100.0),u(120.0)),tr("No links in this notebook yet."),0);return;}
    for i in v.list_offset..v.list_rows.len(){
        let l=v.list_rows[i];let key=nav_external_target(l.target.as_str()).map_or(String::new(),|(id,_)|id.to_string());
        let title=if key.is_empty(){v.list_name.clone()}else{let mut nb=NotebookInfo::default();if store_load_info(&key,&mut nb)==0{nb.name.as_str().to_string()}else{tr("Notebook unavailable").to_string()}};
        if i==v.list_offset||key!=group {if y+u(210.0)>v.h{break;}canvas_fill(c,Rect::new(u(30.0),y,v.w-u(60.0),u(70.0)),225);font_draw_left_name(c,FontFace::Bold,ui_text_size(),Rect::new(u(50.0),y,v.w-u(100.0),u(70.0)),&title,0);y+=u(85.0);group=key;}
        if y+u(120.0)>v.h{break;}
        let from=v.list_pages.iter().position(|&p|p==l.pid).map_or(0,|n|n+1);
        let destination=v.foreign.iter().find(|f|f.target==l.target).map(|f|if f.label.is_empty(){f.notebook.clone()}else{f.label.clone()}).or_else(||nav_target_label(l.target.as_str())).unwrap_or_else(||if l.target=="index"{tr("The Index").to_string()}else{let pid=l.target.as_str().strip_prefix('p').and_then(|p|p.parse().ok()).unwrap_or(0);let name=nav_name(nav,pid);if name.is_empty(){cformat!(tr("Page %d"),v.list_pages.iter().position(|&p|p==pid).map_or(0,|n|n+1)as i32)}else{name.to_string()}});
        let text=format!("{}  →  {}",cformat!(tr("Page %d"),from as i32),destination);
        let r=Rect::new(u(45.0),y,v.w-u(90.0),u(115.0));font_draw_left_name(c,FontFace::Regular,ui_text_size(),r,&text,0);canvas_hline(c,r.x,r.w,r.y+r.h,u(2.0),180);
        v.hits.push(MapHit{rect:r,kind:MapHitKind::Link(i),centre:(0.0,0.0),radius:0.0});y+=u(130.0);
    }
}
pub fn mapview_set_list(v:&mut MapView,a:&mut App,nav:&Nav) {v.list=true;paint(v,a,nav,RefreshMode::Full);}
pub fn mapview_control_point(v:&MapView,name:&str)->Option<(f32,f32)> {
    if let Some(n)=name.strip_prefix("anchor."){let i=n.parse::<usize>().ok()?.checked_sub(1)?;return v.hits.iter().find(|h|h.kind==MapHitKind::Anchor(i)).map(|h|((h.rect.x+h.rect.w/2)as f32,(h.rect.y+h.rect.h/2)as f32));}
    if let Some(n)=name.strip_prefix("link."){let i=n.parse::<usize>().ok()?.checked_sub(1)?;return v.hits.iter().find(|h|h.kind==MapHitKind::Link(i)).map(|h|((h.rect.x+h.rect.w/2)as f32,(h.rect.y+h.rect.h/2)as f32));}
    // (a notebook's name, by its id: name.<notebook id>)
    if let Some(id)=name.strip_prefix("name."){let b=v.g.books.iter().position(|b|*b==id)? as u16;return v.hits.iter().find(|h|h.kind==MapHitKind::Name(b)).map(|h|((h.rect.x+h.rect.w/2)as f32,(h.rect.y+h.rect.h/2)as f32));}
    let id=match name{"view"=>VIEW,"back"=>BACK,"graph"=>GRAPH,"list"=>LIST,"pages"=>PAGES,"rename"=>RENAME,"open"=>OPEN,
        "around"|"adjacent"=>ADJACENT,_=>return None};
    v.hits.iter().find(|h|h.kind==MapHitKind::Control(id)).map(|h|((h.rect.x+h.rect.w/2) as f32,(h.rect.y+h.rect.h/2) as f32))
}

fn render_foreign(v:&mut MapView,c:&mut Canvas) {
    if v.foreign.is_empty(){return;}
    let pr=plot(v);let x=pr.x+pr.w+u(15.0);let width=u(440.0);let mut y=u(220.0);let mut group=None;
    for i in 0..v.foreign.len(){
        let key=v.foreign[i].key;
        if group!=Some(key) {
            if y+u(210.0)>pr.y+pr.h {break;}
            group=Some(key);
            let header=Rect::new(x,y,width,u(90.0));canvas_fill(c,header,225);ui_frame(c,header,u(8.0),0,false,u(3.0));
            font_draw_left_name(c,FontFace::Bold,u(34.0)as f32,Rect::new(x+u(12.0),y,width-u(24.0),header.h),&v.foreign[i].notebook,0);y+=u(100.0);
        }
        if y+u(95.0)>pr.y+pr.h {
            button(v,c,Rect::new(x,y,width,u(90.0)),LIST,tr("List"),IconKind::None,true);break;
        }
        let f=v.foreign[i].clone();
        let r=Rect::new(x,y,width,u(85.0));
        // An arrow says which way its links go: into this notebook, out of it, or both. A broken one is dashed.
        let arrow=anchor_arrow(f.out,f.inc);
        let mut label=if f.label.is_empty(){f.notebook.clone()}else{f.label.clone()};
        // A page here linked only from other notebooks has no dot (the map shows this notebook's links): the
        // box says which page it is, where no line can.
        let drawn=f.here.iter().any(|&pid|v.g.nodes.iter().position(|n|n.pid==pid).is_some_and(|at|location(v,at).is_some()));
        if !drawn {
            if let Some(n)=f.here.first().and_then(|&pid|v.pages.iter().position(|&p|p==pid)) {
                label=format!("{label}  →  {}",cformat!(c_("bar","p. %d"),n as i32+1));
            }
        }
        if f.broken {canvas_dash_rect(c,r,u(3.0),u(14.0),u(10.0),0);} else {ui_frame(c,r,u(8.0),0,false,u(2.0));}
        let text_r=Rect::new(x+u(10.0),y,width-u(20.0),r.h);
        font_draw_left_name(c,FontFace::Regular,u(32.0)as f32,text_r,&format!("{arrow}{label}"),0);
        if f.broken {dim_rect(c,text_r);}
        // Separate notebook boxes retain their own page identities; equal page IDs never merge. Incoming lines
        // are dashed, as the map draws a selected page's incoming edges: each page's line by its own links (a
        // box linked both ways has a solid line to a page that links out to it, a dashed one to a page it only
        // links in to).
        for (k,&pid) in f.here.iter().enumerate() {
            if let Some(at)=v.g.nodes.iter().position(|n|n.pid==pid){if let Some(p)=location(v,at){
                let (sx,sy)=screen_point(v,p);let end=(x as f32,(y+r.h/2)as f32);
                canvas_set_clip(c,pr);
                if f.here_out.get(k).copied().unwrap_or(f.out) && !f.broken {canvas_line_aa(c,sx,sy,end.0,end.1,2.0,110);}
                else {canvas_dash_poly(c,&[(sx,sy),end],u(3.0),u(14.0),u(10.0),0,0);}
                canvas_reset_clip(c);
            }}
        }
        v.hits.push(MapHit{rect:r,kind:MapHitKind::Anchor(i),centre:(0.0,0.0),radius:0.0});y+=u(100.0);
    }
}

// The arrow at the start of an anchor box: which way its links go, out of this notebook, into it, or both.
// (Terminess has the single arrows, not a two-way one: both is the pair.)
fn anchor_arrow(out:bool,inc:bool)->&'static str {
    match (out,inc) {(true,true)=>"←→ ",(true,false)=>"→ ",_=>"← "}
}

// Every other dark pixel of r cleared: drawn as off (the Links bar dims a gone page's chip the same way).
fn dim_rect(c:&mut Canvas,r:Rect) {
    let r=rect_intersect(r,c.clip);
    for y in r.y..r.y+r.h {for x in r.x..r.x+r.w {
        let p=&mut c.px[(y*c.stride+x) as usize];if *p<128 && ((x^y)&1)==1 {*p=255;}
    }}
}

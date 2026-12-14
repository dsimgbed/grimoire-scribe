//! The text note screen (Rust only, issue #405, Phase 0): a plain `.md` or `.txt` file typed and read on the Kindle.
//! Files opens one (a text file's row), and its header's New text note makes one in Grimoire's own `notes` folder
//! (never the Kindle's documents folder, which the Kindle's own reader lists). The file stays plain text: the screen
//! styles each line as basic markdown as it is typed (notemd.rs), headings larger in the bold face, list items with
//! a hanging indent, tasks with a box a tap checks, `**bold**` in the bold face, `code` and code fences in the fixed
//! face (nothing in a fence read as markdown), a rule (`---`, `* * *`) drawn as a line, the markers kept on screen in
//! a lighter gray so what the caret edits is what is seen. The text and its layout are textedit.rs's.
//!
//! - Typing: a paired keyboard types straight into the note (its key hook in app.rs comes before every keyboard and
//!   shortcut): the characters, Enter a line break (carrying a list's marker on, outside a code fence), Tab four
//!   spaces (on a list item, or with lines selected, the lines indented a level; Shift+Tab takes a level away),
//!   Backspace and Delete, the arrows by character and visual line, Home and End (the visual line's ends), Page Up and
//!   Page Down, with Shift selecting. Ctrl or Alt (Option) with Left and Right moves by word, with Backspace and Delete deletes
//!   a word; Meta (Cmd, or a PC's Windows key) with Left and Right goes to the visual line's ends as Home and End do,
//!   with Up and Down to the note's ends as Ctrl with Home and End do. Ctrl (or Cmd) with A, C, X, V and S; with Z
//!   undoes, with Shift and Z or with Y redoes; with B and I puts the selection's `**` or `*` on or takes it off (a
//!   pair at the caret with nothing selected). A held key repeats as the on-screen keyboard's delete does (hidkeys
//!   drops the kernel's own repeat): the key's press starts it, its release ends it. On the Kindle a paired keyboard
//!   is read only while Settings > Shortcuts is on; the note reads it while it is open whatever that says, and gives
//!   the setting back on leaving.
//! - Find (Ctrl+F): the on-screen keyboard up as the find line, holding the selection (or what was found last). What
//!   is typed there (by either keyboard) is found as it is typed, case ignored, the match selected and kept on screen;
//!   Enter, F3, Ctrl+G and the keyboard's Done go to the next match, with Shift to the one before, round past either
//!   end; Esc (or Cancel) closes it, the match left selected. "No matches" is told when there are none.
//! - Undo (textedit.rs's History): every edit, by key, pen, finger or the on-screen keyboard, is an undo step, a run
//!   of typing one step a word (a pause of UNDO_PAUSE_MS, a caret move or a word begun after a space starts the
//!   next), a run of Backspace or of Delete one step, Tab or Shift+Tab over lines, Ctrl+B and Ctrl+I one step each.
//!   Undo puts back the text, the caret and the selection; a new edit drops what redo could make again; undo back to
//!   the text last written reads as saved. The history is dropped as the note closes, and keeps at most
//!   UNDO_MAX_BYTES (1 MiB) while it is open. A read-only note has none.
//! - The on-screen keyboard is the one every name is typed on, as a line to compose: its Done puts the line in at the
//!   caret and starts a new line (the keyboard stays up for the next), its Cancel closes it, putting in first what
//!   is still on its line, so nothing typed is lost. The header's keyboard button opens and closes it.
//! - Pen or finger: a tap puts the caret there (on a task's box, checks or unchecks it); the pen dragged selects; a
//!   finger swiped up or down turns a screen of the note.
//! - Refresh: a key redraws only the visual lines it changed, each run of them one fast refresh, and once typing
//!   pauses one grayscale refresh cleans what the fast ones left, as every keyboard does.
//! - Saving: atomic (a temporary file, fsync, rename), a moment after the last edit, and on leaving, at sleep, at the
//!   power key and when Grimoire leaves. A file outside Grimoire's folders for the user's files, or one that is not
//!   UTF-8, is opened read only (Files writes nowhere else).

use crate::fsview::StoragePath;
use crate::notemd::{md_emphasis, md_enter, md_indent, md_line_after, md_toggle, Block, Edits, Enter, Fence, Span, INDENT};
use crate::prelude::*;
use crate::textedit::{move_home_end, move_line, EditKind, History, LineRef, Sel, Shaper, TextBuf, TextLayout, TEXT_MAX};

// Hit ids.
const H_BACK: i32 = 1;
const H_KEYS: i32 = 2;

/// Typing paused this long: the note is written.
const SAVE_IDLE_MS: u32 = 2000;
/// A save that failed is tried again this long after.
const SAVE_RETRY_MS: u32 = 10000;
/// Typing paused this long: one grayscale refresh of what the fast ones drew (the keyboard's KB_SETTLE_MS).
const SETTLE_MS: u32 = 900;
/// The gray a marker is drawn in (`#`, `- `, `**`): lighter than the text, still read.
const MARKER_GRAY: u8 = 0x80;
/// What Tab types where it does not indent a list item.
const TAB: &str = INDENT;

/// What a paragraph of a note looks like: what it is, its heading level (0 for none), its parts as drawn, where a list
/// item's own text starts (its later lines are indented to it; 0 for none), a task's box (its place, checked), and
/// the code fence open after it (what the paragraph after it is read with).
#[derive(Clone, Debug, PartialEq)]
pub struct NoteFmt {
    block: Block,
    level: u8,
    spans: Vec<Span>,
    hang: usize,
    task: Option<(usize, bool)>,
    fence: Option<Fence>,
}

/// The size of a paragraph's text: the body text's, a heading's larger (levels 4 to 6 are the body's size, bold).
fn px_of(level: u8) -> f32 {
    let t = ui_text_size();
    match level {
        1 => t * 1.6,
        2 => t * 1.3,
        3 => t * 1.15,
        _ => t,
    }
}

/// The width of each of a task box's three characters (`[`, the space or `x`, `]`): a third of what `[ ]` measures,
/// so a box checked is as wide as one unchecked and a tap on it moves nothing after it.
fn box_char_w(px: f32) -> i32 {
    font_measure(FontFace::Regular, px, "[ ]") / 3
}

/// A part's face: code in the fixed face (Terminess, whatever the font), bold where what holds it is.
fn face_of(bold: bool, code: bool) -> FontFace {
    match (code, bold) {
        (true, true) => FontFace::FixedBold,
        (true, false) => FontFace::Fixed,
        (false, true) => FontFace::Bold,
        (false, false) => FontFace::Regular,
    }
}

/// The layout's measures: the theme's text faces (as every screen's text, they follow the theme and the font
/// chosen), markdown's styles from each paragraph's own text and the code fence open above it.
struct NoteShaper;

impl Shaper for NoteShaper {
    type Fmt = NoteFmt;
    fn format(&self, para: &str, prev: Option<&NoteFmt>) -> NoteFmt {
        let m = md_line_after(para, prev.and_then(|f| f.fence));
        let (level, hang, task) = match m.block {
            Block::Heading(n) => (n, 0, None),
            Block::Item => (0, m.marker_end, None),
            Block::Task(done) => (0, m.marker_end, Some((m.box_at, done))),
            Block::Plain | Block::Rule | Block::Fence | Block::Code => (0, 0, None),
        };
        NoteFmt { block: m.block, level, spans: m.spans(para.len()), hang, task, fence: m.fence }
    }
    fn same_after(&self, a: &NoteFmt, b: &NoteFmt) -> bool {
        a.fence == b.fence
    }
    fn line_h(&self, f: &NoteFmt) -> i32 {
        (px_of(f.level) * 1.45).round_ties_even() as i32
    }
    fn indent(&self, para: &str, f: &NoteFmt, first: bool) -> i32 {
        if first || f.hang == 0 {
            0
        } else {
            self.width(para, f, 0, f.hang)
        }
    }
    fn width(&self, para: &str, f: &NoteFmt, from: usize, to: usize) -> i32 {
        let px = px_of(f.level);
        let mut w = 0;
        // (the spans are in order and do not overlap: those before `from` are passed over by a search, and the walk
        // stops at `to`, so a width costs its own spans and not the paragraph's)
        let first = f.spans.partition_point(|sp| sp.end <= from);
        for sp in f.spans[first..].iter().take_while(|sp| sp.start < to) {
            let (a, b) = (sp.start.max(from), sp.end.min(to));
            if a < b && sp.boxed {
                // (the box's characters are one byte each)
                w += box_char_w(px) * (b - a) as i32;
            } else if a < b {
                w += font_measure(face_of(sp.bold, sp.code), px, &para[a..b]);
            }
        }
        w
    }
}

/// What a key does on a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    /// what keyboard_key_input says: a character, Backspace, Left, Right, Home, End (Shift: selecting), Ctrl with A,
    /// C, X and V, Esc (Cancel) and Enter (Done, a line break here)
    Kb(KbInput),
    Up(bool),
    Down(bool),
    WordLeft(bool),
    WordRight(bool),
    DocStart(bool),
    DocEnd(bool),
    PageUp,
    PageDown,
    Tab,
    Delete,
    DeleteWordBack,
    DeleteWordForward,
    Save,
    Undo,
    Redo,
    /// Shift+Tab: the lines touched one level out
    Outdent,
    /// Ctrl+B and Ctrl+I: the selection's `**` or `*` on or off
    Bold,
    Italic,
    /// Ctrl+F: the find line
    Find,
}

impl Key {
    /// A held key acts again (hidkeys drops the kernel's repeat): what types, deletes, indents or moves the caret, and
    /// undo and redo (as a desktop's do).
    fn repeats(self) -> bool {
        match self {
            Key::Kb(k) => matches!(k, KbInput::Char(_) | KbInput::Backspace | KbInput::Left(_) | KbInput::Right(_) | KbInput::Done),
            Key::Save | Key::DocStart(_) | Key::DocEnd(_) | Key::Bold | Key::Italic | Key::Find => false,
            _ => true,
        }
    }
}

/// What a paired keyboard's key (Linux evdev code, KEYMOD_* bits) does on a note: keyboard_key_input's keys, and the
/// note's own: Up and Down (103, 108), Page Up and Page Down (104, 109), Tab and Shift+Tab (15), Delete (111); Ctrl or
/// Alt with Left and Right (105, 106) a word, and with Backspace and Delete (14, 111) a word (Meta too, as Cmd); Meta
/// alone with Left and Right the visual line's start and end (Home's and End's), and with Up and Down the note's start
/// and end; Ctrl (or Cmd) with Home and End (102, 107) the note's start and end, with S (31) a save, with Z (44) undo,
/// with Shift and Z, or with Y (21), redo, with B (48) and I (23) bold and italic, with F (33) the find line. Ctrl and
/// Alt together (AltGr on many layouts) is none of these. None for any other key, which goes on to the shortcuts.
fn note_key(code: i32, mods: u32) -> Option<Key> {
    let has = |m: i32| mods & m as u32 != 0;
    let (shift, ctrl, alt, meta) = (has(KEYMOD_SHIFT), has(KEYMOD_CTRL), has(KEYMOD_ALT), has(KEYMOD_META));
    let plain = !ctrl && !alt && !meta;
    // Ctrl or Cmd: the edit keys, as every keyboard of Grimoire's has them
    let cmd = (ctrl || meta) && !alt;
    // by word: Ctrl, or Alt as a Mac's Option (not both: AltGr), and Ctrl with Cmd as before
    let word = (ctrl != alt && !meta) || (ctrl && meta && !alt);
    // by line: Meta alone, as a Mac's Cmd
    let line = meta && !ctrl && !alt;
    Some(match code {
        103 if plain => Key::Up(shift),
        108 if plain => Key::Down(shift),
        103 if line => Key::DocStart(shift),
        108 if line => Key::DocEnd(shift),
        104 if plain => Key::PageUp,
        109 if plain => Key::PageDown,
        15 if plain && !shift => Key::Tab,
        15 if plain => Key::Outdent,
        111 if word || line => Key::DeleteWordForward,
        111 if plain => Key::Delete,
        14 if word || line => Key::DeleteWordBack,
        105 if line => Key::Kb(KbInput::Home(shift)),
        106 if line => Key::Kb(KbInput::End(shift)),
        105 if word => Key::WordLeft(shift),
        106 if word => Key::WordRight(shift),
        102 if cmd => Key::DocStart(shift),
        107 if cmd => Key::DocEnd(shift),
        31 if cmd => Key::Save,
        44 if cmd && !shift => Key::Undo,
        44 if cmd => Key::Redo,
        21 if cmd && !shift => Key::Redo,
        48 if cmd && !shift => Key::Bold,
        23 if cmd && !shift => Key::Italic,
        33 if cmd && !shift => Key::Find,
        _ => return keyboard_key_input(code, mods).map(Key::Kb),
    })
}

/// What an edit made by `key` from the caret and selection `before` is to undo: typing, a run of Backspace or of
/// Delete (each with nothing selected), or a step of its own.
fn edit_kind(key: Key, before: Sel) -> EditKind {
    let none = before.caret == before.anchor;
    match key {
        Key::Kb(KbInput::Char(_)) => EditKind::Type,
        Key::Kb(KbInput::Backspace) if none => EditKind::Back,
        Key::Delete if none => EditKind::Forward,
        _ => EditKind::Other,
    }
}

/// A held key: its code (its release ends it), what it does, and when it acts next.
#[derive(Clone, Copy, Debug)]
struct Hold {
    code: i32,
    key: Key,
    at: u32,
}

/// What a contact in progress is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Drag {
    #[default]
    None,
    /// on a header button (its id), pressed
    Header(i32),
    /// the pen selecting from where it came down
    Select,
    /// a finger: a tap or a swipe, decided at its lift
    Finger,
    /// on a task's box: its paragraph's start
    Box(usize),
    /// on the on-screen keyboard
    Keys,
}

/// One visual line as drawn: what decides its pixels (compared to draw again only what changed).
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    y: i32,
    h: i32,
    text: String,
    spans: Vec<Span>,
    block: Block,
    level: u8,
    indent: i32,
    caret: Option<i32>,
    sel: Option<(i32, i32)>,
}

/// The screen's state, which textnote_init makes (a.tn).
#[derive(Default)]
pub struct TextNoteState {
    pub open: bool,
    /// the file (an absolute path), the folder Files listed it in (opened again on Back), and its name
    path: String,
    folder: Option<StoragePath>,
    name: String,
    readonly: bool,
    /// the file's line breaks were CR LF: written back so
    crlf: bool,
    /// made by New text note in this visit: still empty on leaving, it is removed
    fresh: bool,
    buf: TextBuf,
    /// undo and redo of buf's edits (dropped as the note closes; a read-only note has none)
    hist: History,
    lay: TextLayout<NoteFmt>,
    /// the visual line at the top of the body
    first: usize,
    /// edits not written yet, and when the last was made (a failed save moves it on)
    dirty: bool,
    edited_at: u32,
    save_told: bool,
    /// Back once found the note could not be saved: a second within a minute leaves anyway
    leave_warned_at: u32,
    /// the on-screen keyboard, as a line to compose
    kb: Keyboard,
    hits: HitList,
    pressed: Option<Rect>,
    press: Press,
    drag: Drag,
    /// where the note's lines are drawn, the rows as last drawn, and the scroll bar's thumb as last drawn
    body: Rect,
    rows: Vec<Row>,
    bar: Option<(i32, i32)>,
    /// the task boxes on screen: where (a tap's target), and their paragraph's start
    boxes: Vec<(Rect, usize)>,
    hold: Option<Hold>,
    /// the grayscale refresh due once typing pauses, and what it covers
    settle_at: u32,
    settle_rect: Rect,
    /// the paired keyboard is read because the note asked (Settings > Shortcuts is off)
    keys_forced: bool,
    /// written so far in this visit (the runner's)
    saves: u32,
    /// the on-screen keyboard is the find line (Ctrl+F), not the composer; what it last found (Ctrl+F's line again),
    /// the match selected (its number from 1, how many: the runner's), "No matches" told for what is on the line now,
    /// and the note as find compares it (fold) with the buf's edit count it was made at
    find: bool,
    find_query: String,
    find_count: (usize, usize),
    find_none: bool,
    folded: Option<(u64, String)>,
}

fn st(a: &mut App) -> &mut TextNoteState {
    a.tn.as_deref_mut().unwrap()
}

/// The shaper's generation: what lays the whole note out again when it changes (the theme, the font, the size).
fn generation() -> u64 {
    ((ui_theme() as u64) << 48) ^ ((font_look() as u64) << 32) ^ ui_text_size().to_bits() as u64
}

// ---- opening, saving, leaving ----

/// Opens the note on `bytes`, the file at `path` (absolute) as Files read it, from Files' folder `folder` (opened
/// again on Back). `writable`: inside Grimoire's folders for the user's files, where Files writes; anything else,
/// and a file that is not UTF-8, opens read only. `fresh`: New text note made it just now (empty). False, with a
/// toast, for a file larger than a note may be.
pub fn textnote_open(a: &mut App, path: &str, folder: Option<StoragePath>, bytes: &[u8], writable: bool, fresh: bool) -> bool {
    if bytes.len() > TEXT_MAX {
        // TRANSLATORS: a toast when a text file tapped in Files is larger than a text note may be (256 KB). One line
        // of about 1500 px at 44 px.
        app_toast(a, tr("File too large to open."), 3000);
        return false;
    }
    let (text, utf8) = match std::str::from_utf8(bytes) {
        Ok(t) => (t.to_string(), true),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), false),
    };
    let crlf = text.contains("\r\n");
    let text = if crlf { text.replace("\r\n", "\n") } else { text };
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    let readonly = !writable || !utf8;
    let mut buf = TextBuf::new(&text);
    buf.set_journal(!readonly);
    let s = st(a);
    *s = TextNoteState { open: true, path: path.to_string(), folder, name, readonly, crlf, fresh, buf, ..Default::default() };
    qlog!("text note: opened (%d bytes%s%s)", bytes.len() as i32, if s.readonly { ", read only" } else { "" }, if crlf { ", CR LF" } else { "" });
    app_switch(a, ScreenId::Text);
    true
}

/// The name a new note takes in `dir`: "Note" and the date, then " 2" up to " 99" while that is taken.
fn new_name(dir: &str) -> Option<String> {
    let tm = local_tm(sys_wall_clock());
    let base = cformat!("Note %04d-%02d-%02d", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday);
    (1..100).map(|n| if n == 1 { format!("{base}.md") } else { format!("{base} {n}.md") }).find(|n| std::fs::symlink_metadata(format!("{dir}/{n}")).is_err())
}

/// New text note (Files' header): an empty `.md` made in Grimoire's `notes` folder (made first when it is not
/// there), never over a file that is (the name is taken with O_EXCL), and opened. `folder`: that folder as Files
/// names it (opened again on Back). False, with a toast, when it could not be made.
pub fn textnote_new(a: &mut App, folder: Option<StoragePath>) -> bool {
    let dir = format!("{}/notes", store_root().trim_end_matches('/'));
    // (a real folder only: a link put there is not followed, as Files' walk follows none)
    let _ = std::fs::create_dir(&dir);
    let made = std::fs::symlink_metadata(&dir)
        .is_ok_and(|m| m.is_dir())
        .then(|| new_name(&dir))
        .flatten()
        .and_then(|n| {
            let p = format!("{dir}/{n}");
            std::fs::OpenOptions::new().write(true).create_new(true).open(&p).ok().map(|_| p)
        });
    let Some(path) = made else {
        qlog!("text note: a new note could not be made");
        // TRANSLATORS: a toast when Files' New text note could not make the file (a full storage). One line of about
        // 1000 px at 44 px.
        app_toast(a, tr("Couldn't make note."), 3000);
        return false;
    };
    textnote_open(a, &path, folder, b"", true, true)
}

/// The note written now if it has edits not written yet. True when nothing is left unwritten.
pub fn textnote_save_now(a: &mut App) -> bool {
    let Some(s) = a.tn.as_deref_mut() else { return true };
    if !s.open || !s.dirty || s.readonly {
        return true;
    }
    let data = if s.crlf { s.buf.text().replace('\n', "\r\n") } else { s.buf.text().to_string() };
    if write_file_atomic(&s.path, data.as_bytes()) != 0 {
        qlog!("text note: could not be saved (%d bytes)", data.len() as i32);
        s.edited_at = now_ms().wrapping_add(SAVE_RETRY_MS - SAVE_IDLE_MS);
        return false;
    }
    s.dirty = false;
    s.save_told = false;
    s.saves += 1;
    s.hist.mark_saved();
    true
}

/// At sleep, a wake Grimoire did not see the sleep of, and the power key: the note written, and a held key let go
/// (its release may never come).
pub fn textnote_suspend(a: &mut App) -> bool {
    if let Some(s) = a.tn.as_deref_mut() {
        s.hold = None;
    }
    textnote_save_now(a)
}

/// Back (and Esc): the note written, then back to Files at its folder. A note that cannot be written stays, with a
/// toast, once; Back again within a minute leaves without it.
pub fn textnote_back(a: &mut App) {
    if !textnote_save_now(a) {
        let now = now_ms();
        let s = st(a);
        if s.leave_warned_at == 0 || now.wrapping_sub(s.leave_warned_at) > 60000 {
            s.leave_warned_at = now | 1;
            // TRANSLATORS: a toast when Back on a text note could not write it (a full storage): Back again leaves
            // without the latest changes. One line of about 1700 px at 44 px, or two.
            app_toast(a, tr("Couldn't save note. Back again to leave anyway."), 6000);
            return;
        }
        qlog!("text note: left without its last changes");
        st(a).dirty = false;
    }
    let folder = st(a).folder.clone();
    crate::library::library_files_return(a, folder);
    app_switch(a, ScreenId::Library);
}

pub fn textnote_init(a: &mut App) {
    a.tn = Some(Box::default());
}

pub fn textnote_free(a: &mut App) {
    a.tn = None;
}

pub fn textnote_enter(a: &mut App) {
    if !app_shortcuts_on(a) && !st(a).keys_forced {
        // (the paired keyboard is read while a note is open, Shortcuts on or off: given back on leaving)
        input_shortcuts_enable(true);
        st(a).keys_forced = true;
    }
    touch_context(a);
    draw_all(a);
}

pub fn textnote_leave(a: &mut App) {
    if a.relayout {
        return;
    }
    textnote_save_now(a);
    let s = st(a);
    s.hold = None;
    if s.fresh && s.buf.is_empty() && !s.readonly {
        // (New text note left with nothing typed: the empty file it made goes)
        let _ = std::fs::remove_file(&s.path);
        qlog!("text note: an empty new note was removed");
    }
    if std::mem::take(&mut s.keys_forced) {
        let on = app_shortcuts_on(a);
        input_shortcuts_enable(on);
    }
    let s = st(a);
    keyboard_close(&mut s.kb);
    s.find = false;
    s.open = false;
    s.rows.clear();
    // (the history goes with the visit: a note opened again starts with none)
    s.hist = History::default();
}

/// The on-screen keyboard's area while it is up (app_keyboard_area): None when it is closed.
pub fn textnote_keyboard_area(a: &App) -> Option<Rect> {
    a.tn.as_deref().filter(|s| s.open && s.kb.open).map(|s| s.kb.area)
}

/// What touchgest needs of the screen: no gestures (a finger's swipe turns a screen of the note, as one finger),
/// and the keyboard's keys while it is up (typing rolls over).
fn touch_context(a: &mut App) {
    let s = st(a);
    input_touch_context(TgView { keyboard_open: s.kb.open, keys: if s.kb.open { s.kb.area } else { RECT_EMPTY }, ..TgView::default() });
}

// ---- drawing ----

/// The whole screen drawn into a.screen (the caller refreshes it): the header with the file's name, Back and the
/// keyboard button, the note's lines, and the keyboard while it is up.
fn draw_all(a: &mut App) {
    let (aw, ah) = (a.w, a.h);
    let full = Rect::new(0, 0, aw, ah);
    canvas_fill(&mut a.screen, full, 255);
    let (readonly, name) = (st(a).readonly, st(a).name.clone());
    let title = if readonly {
        // TRANSLATORS: a text note's title (the header, about 1200 px at 56 px) for a file it cannot change (outside
        // Grimoire's folders, or not UTF-8 text): %s is the file's name.
        cformat!(tr("%s (read only)"), name.as_str())
    } else {
        name
    };
    let actions: &[(IconKind, i32)] = if readonly { &[] } else { &[(IconKind::Keyboard, H_KEYS)] };
    let (head, acts) = crate::globalui::gui_header(&mut a.screen, aw, &title, true, actions);
    let m = crate::globalui::gui_margin();
    let s = st(a);
    hits_clear(&mut s.hits);
    hits_add(&mut s.hits, head.back, H_BACK, 0);
    for (r, id) in acts {
        hits_add(&mut s.hits, r, id, 0);
    }
    let kb_top = if s.kb.open { keyboard_area(&s.kb, full).y } else { ah };
    let top = head.foot + ui_px(20.0);
    let bottom = if s.kb.open { kb_top - ui_px(16.0) } else { ah - m };
    s.body = Rect::new(m, top, aw - 2 * m, (bottom - top).max(ui_px(60.0)));
    s.rows.clear();
    s.bar = None;
    paint(a, true, true);
    let App { screen, tn, .. } = a;
    let s = tn.as_deref_mut().unwrap();
    let floor = if s.kb.open {
        keyboard_draw(&mut s.kb, screen, full);
        s.kb.area.y
    } else {
        0
    };
    a.toast_floor = floor;
}

/// The scroll bar's track: a thin strip at the body's right edge, inside the margin.
fn bar_track(body: Rect) -> Rect {
    Rect::new(body.x + body.w + ui_px(8.0), body.y, ui_px(10.0), body.h)
}

/// The visual line g's rect on screen, its top `y0` below the body's top (the first line shown's y).
fn row_rect(body: Rect, l: &LineRef, y0: i32) -> Rect {
    Rect::new(body.x, body.y + l.y - y0, body.w, l.h)
}

/// The note's lines drawn as they are now: the layout follows the text, the caret is kept on screen (`follow`), and
/// each line whose pixels would change is drawn again. `full`: every line drawn (the caller refreshes the screen);
/// otherwise each run of changed lines is refreshed on the fast waveform, on its own, and the grayscale refresh
/// that cleans them is due once typing pauses.
fn paint(a: &mut App, full: bool, follow: bool) {
    let sh = NoteShaper;
    let gen = generation();
    let s = st(a);
    let body = s.body;
    s.lay.sync(&mut s.buf, &sh, body.w, gen);
    let text = s.buf.text();
    let lines = s.lay.lines.max(1);
    s.first = s.first.min(lines - 1);
    // the caret on screen: the first line moved just enough
    if follow {
        let g = s.lay.line_of(s.buf.caret(), s.buf.at_end);
        if g < s.first {
            s.first = g;
        } else {
            let lg = s.lay.line(&sh, text, g);
            let top = s.lay.line(&sh, text, s.first).y;
            if lg.y + lg.h - top > body.h {
                let need = lg.y + lg.h - body.h;
                let mut f = s.lay.line_at_y(need);
                if s.lay.line(&sh, text, f).y < need {
                    f += 1;
                }
                s.first = f.min(g);
            }
        }
    }
    // the rows: from the first, every line that fits whole
    let y0 = s.lay.line(&sh, text, s.first).y;
    let (sel0, sel1) = s.buf.selection();
    let caret_g = (!s.readonly && sel0 == sel1).then(|| s.lay.line_of(s.buf.caret(), s.buf.at_end));
    let mut want: Vec<(Row, LineRef)> = Vec::new();
    let mut boxes = Vec::new();
    for g in s.first..lines {
        let l = s.lay.line(&sh, text, g);
        if l.y + l.h - y0 > body.h && !want.is_empty() {
            break;
        }
        let p = &s.lay.paras[l.para];
        let pt = &text[p.start..p.end];
        let (ls, le) = (l.start - p.start, l.end - p.start);
        let col = |off: usize| l.indent + sh.width(pt, &p.fmt, ls, off.clamp(l.start, l.end) - p.start);
        let caret = (caret_g == Some(g)).then(|| col(s.buf.caret()));
        let sel = (sel0 < sel1 && sel0 <= l.end && sel1 > l.start).then(|| {
            let x0 = col(sel0.max(l.start));
            let mut x1 = col(sel1.min(l.end));
            // (a selection that goes on past this line: the line's end shown selected too)
            if sel1 > l.end {
                x1 += ui_px(12.0);
            }
            (x0, x1)
        });
        let spans = p.fmt.spans.iter().filter(|sp| sp.end > ls && sp.start < le).map(|sp| Span { start: sp.start.max(ls) - ls, end: sp.end.min(le) - ls, ..*sp }).collect();
        if let Some((at, _)) = p.fmt.task.filter(|&(at, _)| at >= ls && at + 3 <= le) {
            let x = body.x + col(p.start + at);
            let w = sh.width(pt, &p.fmt, at, at + 3);
            boxes.push((rect_inflate(Rect::new(x, body.y + l.y - y0, w, l.h), ui_px(20.0)), p.start));
        }
        let row = Row { y: l.y - y0, h: l.h, text: text[l.start..l.end].to_string(), spans, block: p.fmt.block, level: p.fmt.level, indent: l.indent, caret, sel };
        want.push((row, l));
    }
    s.boxes = boxes;
    // the scroll bar: its thumb as the share of the note shown, where it is (none while the note fits)
    let shown = want.last().map_or(0, |(r, _)| r.y + r.h);
    let total = s.lay.height.max(1);
    let bar = (total > body.h).then(|| {
        let track = bar_track(body);
        let h = ((track.h as i64 * shown as i64) / total as i64).max(ui_px(40.0) as i64) as i32;
        let y = track.y + ((track.h - h) as i64 * y0 as i64 / (total - shown).max(1) as i64) as i32;
        (y, h.min(track.h))
    });
    // what to draw again: every row in full, else the rows that differ from what was drawn (and those gone)
    let old = std::mem::take(&mut s.rows);
    let mut dirty: Vec<(i32, i32)> = Vec::new();
    let App { screen, tn, .. } = a;
    let s = tn.as_deref_mut().unwrap();
    let text = s.buf.text();
    if full {
        canvas_fill(screen, rect_union(body, bar_track(body)), 255);
    }
    for (k, (row, l)) in want.iter().enumerate() {
        if !full && old.get(k) == Some(row) {
            continue;
        }
        let r = row_rect(body, l, y0);
        let p = &s.lay.paras[l.para];
        draw_row(screen, r, row, &text[l.start..l.end], &p.fmt);
        dirty.push((r.y, r.y + r.h));
    }
    // (rows drawn before below the last now: cleared)
    let end_y = want.last().map_or(body.y, |(r, _)| body.y + r.y + r.h);
    if !full {
        if let Some(last) = old.iter().filter(|r| body.y + r.y + r.h > end_y).map(|r| body.y + r.y + r.h).max() {
            canvas_fill(screen, Rect::new(body.x, end_y, body.w, last - end_y), 255);
            dirty.push((end_y, last));
        }
    }
    let bar_changed = full || bar != s.bar;
    if bar_changed {
        let track = bar_track(body);
        canvas_fill(screen, track, 255);
        if let Some((y, h)) = bar {
            canvas_fill(screen, Rect::new(track.x + ui_px(3.0), y, track.w - ui_px(6.0), h), 0);
        }
    }
    s.rows = want.into_iter().map(|(r, _)| r).collect();
    s.bar = bar;
    if full {
        return;
    }
    // runs of changed rows, each one fast refresh of its own, the bar's strip with the run beside it
    dirty.sort_unstable();
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for (y, e) in dirty {
        match runs.last_mut() {
            Some(last) if y <= last.1 => last.1 = last.1.max(e),
            _ => runs.push((y, e)),
        }
    }
    let mut rects: Vec<Rect> = runs.iter().map(|&(y, e)| Rect::new(body.x, y, body.w, e - y)).collect();
    if bar_changed {
        let track = bar_track(body);
        if bar.is_some() || s.bar.is_some() || full {
            rects.push(track);
        }
    }
    for r in rects {
        let s = st(a);
        s.settle_rect = rect_union(s.settle_rect, r);
        app_invalidate(a, r, RefreshMode::Fast);
        app_flush(a);
    }
    let s = st(a);
    if !rect_is_empty(s.settle_rect) {
        s.settle_at = now_ms().wrapping_add(SETTLE_MS).max(1);
    }
}

/// One visual line drawn into its rect: cleared, its parts in their faces (markers lighter, a task's box as a box, code
/// in the fixed face), a rule's line, the selection inverted, the caret.
fn draw_row(c: &mut Canvas, r: Rect, row: &Row, text: &str, fmt: &NoteFmt) {
    canvas_fill(c, r, 255);
    canvas_set_clip(c, r);
    let px = px_of(fmt.level);
    let (asc, desc) = (font_ascent(FontFace::Regular, px), font_descent(FontFace::Regular, px));
    let base = r.y + (r.h - asc - desc) / 2 + asc;
    let mut x = r.x + row.indent;
    for sp in &row.spans {
        let (a, b, marker, boxed) = (sp.start, sp.end, sp.marker, sp.boxed);
        let part = &text[a..b];
        let face = face_of(sp.bold, sp.code);
        let w = if boxed { box_char_w(px) * (b - a) as i32 } else { font_measure(face, px, part) };
        if boxed && b - a == 3 {
            // a task's box, the side of the text's capitals, centred in the room its three characters take
            let side = asc.min(w).max(ui_px(16.0));
            let bx = Rect::new(x + (w - side) / 2, base - side, side, side);
            let t = ui_px(4.0).max(2);
            canvas_rect_outline(c, bx, t, 0);
            if fmt.task.is_some_and(|(_, done)| done) {
                let (x0, y0, s) = (bx.x as f32, bx.y as f32, side as f32);
                let (ax, ay) = (fmla(s, 0.2, x0), fmla(s, 0.5, y0));
                let (bx, by) = (fmla(s, 0.42, x0), fmla(s, 0.75, y0));
                let (cx, cy) = (fmla(s, 0.82, x0), fmla(s, 0.22, y0));
                canvas_line_aa(c, ax, ay, bx, by, t as f32, 0);
                canvas_line_aa(c, bx, by, cx, cy, t as f32, 0);
            }
        } else {
            font_draw(c, face, px, x, base, part, if marker { MARKER_GRAY } else { 0 });
        }
        x += w;
    }
    if row.block == Block::Rule {
        // a rule: its marks kept (what the caret edits), and a line from after them to the line's end, at its middle
        let t = ui_px(3.0).max(2);
        let x0 = x + ui_px(16.0);
        if x0 < r.x + r.w {
            canvas_fill(c, Rect::new(x0, r.y + r.h / 2 - t / 2, r.x + r.w - x0, t), 0);
        }
    }
    if let Some((x0, x1)) = row.sel {
        canvas_invert(c, rect_intersect(Rect::new(r.x + x0, r.y, x1 - x0, r.h), r));
    }
    if let Some(cx) = row.caret {
        let bar = Rect::new((r.x + cx - ui_px(2.0)).min(r.x + r.w - ui_px(4.0)), r.y + r.h / 8, ui_px(4.0).max(2), r.h - r.h / 4);
        canvas_fill(c, bar, 0);
    }
    canvas_reset_clip(c);
}

// ---- editing ----

/// The caret's paragraph: where it starts and ends in the text.
fn para_around(text: &str, at: usize) -> (usize, usize) {
    let s = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let e = text[at..].find('\n').map_or(text.len(), |i| at + i);
    (s, e)
}

/// The code fence open above the paragraph that holds `at`, the layout as the text is now (None outside any).
fn fence_above(lay: &TextLayout<NoteFmt>, at: usize) -> Option<Fence> {
    lay.para_of(at).checked_sub(1).and_then(|i| lay.paras.get(i)).and_then(|p| p.fmt.fence)
}

/// Enter: a line break at the caret (in place of a selection), a list's marker carried on to the new line, or on
/// an empty item its marker taken away (ending the list); inside a code fence (`open`, the fence open above the
/// caret's paragraph) a plain line break.
fn newline(buf: &mut TextBuf, open: Option<Fence>) -> bool {
    if buf.has_selection() {
        return buf.replace_selection("\n");
    }
    let at = buf.caret();
    let (ps, pe) = para_around(buf.text(), at);
    match md_enter(&buf.text()[ps..pe], at - ps, open) {
        Enter::Plain => buf.replace_selection("\n"),
        Enter::Continue(m) => buf.replace_selection(&format!("\n{m}")),
        Enter::End => {
            buf.set_caret(ps, false);
            buf.set_caret(pe, true);
            buf.replace_selection("")
        }
    }
}

/// Edits of notemd's (Tab, Shift+Tab, Ctrl+B, Ctrl+I: from the text's end to its start) made to buf, each a
/// replacement of its own (one undo step together, History::record), and the selection they leave set. False, and
/// nothing changed, when there are none or they would take the text past TEXT_MAX.
fn apply_edits(buf: &mut TextBuf, e: Option<Edits>) -> bool {
    let Some(e) = e else { return false };
    let grow: i64 = e.edits.iter().map(|d| d.ins.len() as i64 - d.del as i64).sum();
    if buf.text().len() as i64 + grow > TEXT_MAX as i64 {
        return false;
    }
    for d in &e.edits {
        buf.set_caret(d.at, false);
        buf.set_caret(d.at + d.del, true);
        buf.replace_selection(d.ins);
    }
    buf.set_sel(Sel { caret: e.caret, anchor: e.anchor, at_end: false });
    true
}

/// What a key did: nothing, an edit, an undo or a redo, a move of the caret (or the selection), or the note's Esc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Did {
    Nothing,
    Edited,
    Undone,
    Moved,
    Esc,
}

/// A key applied to the note at `t` (ms, the key's own time): an edit it makes is an undo step (or goes on with the
/// last, History::record), and a move of the caret ends the step typing was making.
fn apply(a: &mut App, key: Key, t: u32) -> Did {
    let before = st(a).buf.sel();
    let did = act(a, key);
    let s = st(a);
    match did {
        Did::Edited => s.hist.record(&mut s.buf, before, edit_kind(key, before), t),
        Did::Moved => s.hist.seal(),
        _ => {}
    }
    did
}

/// What a key does to the note.
fn act(a: &mut App, key: Key) -> Did {
    let sh = NoteShaper;
    let s = st(a);
    let ro = s.readonly;
    let edited = |changed: bool| if changed { Did::Edited } else { Did::Nothing };
    let undone = |changed: bool| if changed { Did::Undone } else { Did::Nothing };
    let moved = |changed: bool| if changed { Did::Moved } else { Did::Nothing };
    // (the layout as the text is now, for the moves by visual line)
    let gen = generation();
    s.lay.sync(&mut s.buf, &sh, s.body.w, gen);
    let buf = &mut s.buf;
    match key {
        Key::Kb(KbInput::Cancel) => Did::Esc,
        Key::Kb(KbInput::Char(c)) if !ro => edited(char::from_u32(c).is_some_and(|ch| buf.replace_selection(ch.encode_utf8(&mut [0u8; 4])))),
        Key::Kb(KbInput::Backspace) if !ro => edited(buf.backspace()),
        Key::Kb(KbInput::Done) if !ro => {
            let open = fence_above(&s.lay, buf.selection().0);
            edited(newline(buf, open))
        }
        Key::Tab if !ro => {
            // (a list item, or lines selected: indented; anywhere else four spaces typed)
            let (anchor, caret) = (buf.anchor(), buf.caret());
            let item = matches!(s.lay.paras[s.lay.para_of(caret)].fmt.block, Block::Item | Block::Task(_));
            if anchor == caret && !item {
                edited(buf.replace_selection(TAB))
            } else {
                let e = md_indent(buf.text(), anchor, caret, false);
                edited(apply_edits(buf, e))
            }
        }
        Key::Outdent if !ro => {
            let e = md_indent(buf.text(), buf.anchor(), buf.caret(), true);
            edited(apply_edits(buf, e))
        }
        Key::Bold | Key::Italic if !ro => {
            let e = md_emphasis(buf.text(), buf.anchor(), buf.caret(), if key == Key::Bold { "**" } else { "*" });
            edited(apply_edits(buf, e))
        }
        Key::Delete if !ro => edited(buf.delete_forward()),
        Key::DeleteWordBack if !ro => edited(buf.delete_word(false)),
        Key::DeleteWordForward if !ro => edited(buf.delete_word(true)),
        Key::Undo if !ro => undone(s.hist.undo(buf)),
        Key::Redo if !ro => undone(s.hist.redo(buf)),
        Key::Kb(KbInput::Left(x)) => moved(buf.move_char(true, false, x)),
        Key::Kb(KbInput::Right(x)) => moved(buf.move_char(false, false, x)),
        Key::WordLeft(x) => moved(buf.move_char(true, true, x)),
        Key::WordRight(x) => moved(buf.move_char(false, true, x)),
        Key::DocStart(x) => moved(buf.move_doc(false, x)),
        Key::DocEnd(x) => moved(buf.move_doc(true, x)),
        Key::Kb(KbInput::Home(x)) => moved(move_home_end(buf, &s.lay, &sh, false, x)),
        Key::Kb(KbInput::End(x)) => moved(move_home_end(buf, &s.lay, &sh, true, x)),
        Key::Up(x) => moved(move_line(buf, &s.lay, &sh, false, x)),
        Key::Down(x) => moved(move_line(buf, &s.lay, &sh, true, x)),
        Key::Kb(KbInput::SelectAll) => {
            let was = buf.selection();
            buf.select_all();
            moved(was != buf.selection())
        }
        Key::Kb(KbInput::Copy) => {
            if buf.has_selection() {
                keyboard_clipboard_set(buf.selected());
            }
            Did::Nothing
        }
        Key::Kb(KbInput::Cut) => {
            if !buf.has_selection() {
                return Did::Nothing;
            }
            keyboard_clipboard_set(buf.selected());
            if ro {
                Did::Nothing
            } else {
                edited(buf.replace_selection(""))
            }
        }
        Key::Kb(KbInput::Paste) if !ro => edited(buf.replace_selection(&keyboard_clipboard())),
        Key::PageUp | Key::PageDown => moved(page(a, key == Key::PageDown, true)),
        Key::Save => {
            if textnote_save_now(a) && !st(a).readonly {
                // TRANSLATORS: a toast when Ctrl+S saved a text note. One line of about 600 px at 44 px.
                app_toast(a, tr("Saved."), 1500);
            }
            Did::Nothing
        }
        Key::Find => {
            find_open(a);
            Did::Nothing
        }
        _ => Did::Nothing,
    }
}

/// A screen of the note on (`down`) or back: the line after the last shown at the top, or the screen above it,
/// one line of the last kept. With `caret` the caret goes along, to the same x on the new top line (Page Up and
/// Page Down); a swipe leaves it. False when the note did not move.
fn page(a: &mut App, down: bool, caret: bool) -> bool {
    let sh = NoteShaper;
    let s = st(a);
    let text = s.buf.text();
    let lines = s.lay.lines.max(1);
    let shown = s.rows.len().max(1);
    let to = if down {
        (s.first + shown.saturating_sub(1).max(1)).min(lines - 1)
    } else {
        let top = s.lay.line(&sh, text, s.first).y;
        let last = s.lay.line(&sh, text, (s.first + shown.saturating_sub(1)).min(lines - 1));
        let need = top - (s.body.h - (last.y + last.h - top).min(s.body.h)) - (s.body.h - last.h).max(0);
        let mut f = s.lay.line_at_y(need.max(0));
        if s.lay.line(&sh, text, f).y < need {
            f += 1;
        }
        f.min(s.first.saturating_sub(1))
    };
    if to == s.first {
        return false;
    }
    s.first = to;
    if caret {
        let x = s.buf.goal_x.unwrap_or_else(|| s.lay.x_of(&sh, s.buf.text(), s.buf.caret(), s.buf.at_end));
        let (off, at_end) = s.lay.offset_at(&sh, s.buf.text(), to, x);
        s.buf.set_caret_at(off, at_end, false);
        s.buf.goal_x = Some(x);
    }
    true
}

/// After a key: the edit noted for the save (an undo or a redo back to the text last written needs none), and the
/// lines drawn again (the caret kept on screen).
fn after(a: &mut App, did: Did) {
    match did {
        Did::Nothing | Did::Esc => return,
        Did::Edited => {
            let s = st(a);
            s.dirty = true;
            s.edited_at = now_ms();
        }
        Did::Undone => {
            let s = st(a);
            s.dirty = !s.hist.is_saved();
            s.edited_at = now_ms();
        }
        Did::Moved => {}
    }
    paint(a, false, true);
}

/// A paired keyboard's key on the note (app.rs calls it before every keyboard and shortcut while the note is in
/// front): true when the note took it. Esc closes the on-screen keyboard when it is up, else leaves the note.
pub fn textnote_key(a: &mut App, ev: &InEvent) -> bool {
    if a.scr != ScreenId::Text || !st(a).open {
        return false;
    }
    if st(a).find {
        find_key(a, ev);
        return true;
    }
    let Some(key) = note_key(ev.value, ev.key_mods) else { return false };
    // (a new key ends a hold, and a key that repeats starts its own)
    st(a).hold = key.repeats().then(|| Hold { code: ev.value, key, at: now_ms().wrapping_add(KB_HOLD_MS).max(1) });
    let did = apply(a, key, if ev.t_ms != 0 { ev.t_ms } else { now_ms() });
    if did == Did::Esc {
        st(a).hold = None;
        if st(a).kb.open {
            composer_close(a);
        } else {
            textnote_back(a);
        }
        return true;
    }
    after(a, did);
    true
}

/// A key let go: the hold it started ends.
pub fn textnote_key_up(a: &mut App, ev: &InEvent) {
    if let Some(s) = a.tn.as_deref_mut() {
        if s.hold.is_some_and(|h| h.code == ev.value) {
            s.hold = None;
        }
    }
}

// ---- the on-screen keyboard as a composer ----

/// The header's keyboard button: the keyboard up (empty, on its letters page) or, while it is up, closed as its
/// Cancel closes it.
fn composer_toggle(a: &mut App) {
    if st(a).find {
        find_close(a);
        return;
    }
    if st(a).kb.open {
        composer_close(a);
        return;
    }
    // TRANSLATORS: the label at the left of the on-screen keyboard's text line on a text note: the line typed there
    // goes into the note at the caret when Done is tapped (keep it short: about 200 px at 44 px in bold).
    let title = c_("keyboard", "Line");
    keyboard_open(&mut st(a).kb, title, b"");
    draw_all(a);
    touch_context(a);
    app_invalidate_all(a, RefreshMode::Ui);
}

/// The keyboard's Done: its line put in at the caret with a line break after it (Enter's, a list's marker carried
/// on), the line emptied for the next, the keyboard kept up on the page it was on.
fn composer_done(a: &mut App) {
    let s = st(a);
    let line = s.kb.text.as_str().to_string();
    if !s.readonly {
        // (the line and its break one undo step; the fence open above the line's paragraph read before it goes in)
        let gen = generation();
        s.lay.sync(&mut s.buf, &NoteShaper, s.body.w, gen);
        let open = fence_above(&s.lay, s.buf.selection().0);
        let before = s.buf.sel();
        s.buf.replace_selection(&line);
        newline(&mut s.buf, open);
        s.hist.record(&mut s.buf, before, EditKind::Other, now_ms());
        s.dirty = true;
        s.edited_at = now_ms();
    }
    s.kb.open = true;
    s.kb.text.clear();
    s.kb.caret = 0;
    s.kb.anchor = 0;
    s.kb.scroll = 0;
    paint(a, false, true);
    let full = Rect::new(0, 0, a.w, a.h);
    let App { screen, tn, .. } = a;
    let s = tn.as_deref_mut().unwrap();
    keyboard_draw(&mut s.kb, screen, full);
    let field = keyboard_field_rect(s.kb.area);
    s.kb.settle_at = now_ms().wrapping_add(SETTLE_MS).max(1);
    app_invalidate(a, field, RefreshMode::Fast);
    app_flush(a);
}

/// The keyboard closed (its Cancel, Esc, the header's button): what is still on its line is put in at the caret
/// first (no line break), and the note's lines take the room it leaves.
fn composer_close(a: &mut App) {
    let s = st(a);
    keyboard_close(&mut s.kb);
    let line = s.kb.text.as_str().to_string();
    s.kb.text.clear();
    if !line.is_empty() && !s.readonly {
        let before = s.buf.sel();
        s.buf.replace_selection(&line);
        s.hist.record(&mut s.buf, before, EditKind::Other, now_ms());
        s.dirty = true;
        s.edited_at = now_ms();
    }
    draw_all(a);
    touch_context(a);
    app_invalidate_all(a, RefreshMode::Ui);
}

// ---- find ----

/// A character as find compares it: its lower case when that is one character of as many bytes, else itself, so a
/// match's place in the note folded is its place in the note.
fn fold_char(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) if x.len_utf8() == c.len_utf8() => x,
        _ => c,
    }
}

/// Text as find compares it (fold_char), byte for byte as long.
fn fold(t: &str) -> String {
    t.chars().map(fold_char).collect()
}

/// Where find goes from the selection: on as the find line is typed (a match where the selection starts stays), to
/// the next match, or to the one before; past the last or the first, round to the other end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seek {
    Typed,
    Next,
    Prev,
}

/// The match of `q` in `folded` (both folded: case is not compared) that `seek` from the selection s0..s1 lands on:
/// its start, its number from 1, and how many there are. None when there are none (or `q` is empty). One pass, the
/// matches not overlapping.
fn find_in(folded: &str, q: &str, s0: usize, s1: usize, seek: Seek) -> Option<(usize, usize, usize)> {
    if q.is_empty() {
        return None;
    }
    let (mut n, mut pick, mut first, mut last) = (0, None, None, None);
    for (m, _) in folded.match_indices(q) {
        n += 1;
        first = first.or(Some((m, n)));
        last = Some((m, n));
        match seek {
            Seek::Typed if pick.is_none() && m >= s0 => pick = Some((m, n)),
            Seek::Next if pick.is_none() && m >= s1 => pick = Some((m, n)),
            Seek::Prev if m < s0 => pick = Some((m, n)),
            _ => {}
        }
    }
    let (m, k) = pick.or(if seek == Seek::Prev { last } else { first })?;
    Some((m, k, n))
}

/// Ctrl+F: the on-screen keyboard up as the find line (the composer's line, when it was up, put in at the caret
/// first, as its Cancel puts it), holding the selection when that is text on one line, else what was found last, all
/// of it selected so a key typed replaces it. A read-only note is found in too.
fn find_open(a: &mut App) {
    let s = st(a);
    if s.kb.open {
        let line = s.kb.text.as_str().to_string();
        if !line.is_empty() && !s.readonly {
            let before = s.buf.sel();
            s.buf.replace_selection(&line);
            s.hist.record(&mut s.buf, before, EditKind::Other, now_ms());
            s.dirty = true;
            s.edited_at = now_ms();
        }
    }
    let sel = s.buf.selected();
    let seed = if !sel.is_empty() && !sel.contains('\n') && sel.len() <= KB_TEXT_MAX { sel.to_string() } else { s.find_query.clone() };
    // TRANSLATORS: the label at the left of the on-screen keyboard's text line while it finds text in a text note
    // (Ctrl+F): what is typed there is found in the note, Done (or Enter) goes to the next match (keep it short:
    // about 200 px at 44 px in bold).
    let title = c_("keyboard", "Find");
    keyboard_open(&mut s.kb, title, seed.as_bytes());
    keyboard_select_all(&mut s.kb);
    s.find = true;
    s.find_none = false;
    s.find_count = (0, 0);
    s.hold = None;
    draw_all(a);
    touch_context(a);
    app_invalidate_all(a, RefreshMode::Ui);
}

/// The find line closed (Esc, its Cancel, the header's keyboard button): what it held kept for Ctrl+F again, the match
/// left selected, and the note's lines take the room it leaves.
fn find_close(a: &mut App) {
    let s = st(a);
    s.find_query = s.kb.text.as_str().to_string();
    s.kb.text.clear();
    keyboard_close(&mut s.kb);
    s.find = false;
    draw_all(a);
    touch_context(a);
    app_invalidate_all(a, RefreshMode::Ui);
}

/// The find line's Done key: the next match, the keyboard kept up (its Done closes it).
fn find_done(a: &mut App) {
    st(a).kb.open = true;
    find_seek(a, Seek::Next);
    let full = Rect::new(0, 0, a.w, a.h);
    let App { screen, tn, .. } = a;
    let s = tn.as_deref_mut().unwrap();
    keyboard_draw(&mut s.kb, screen, full);
    let field = keyboard_field_rect(s.kb.area);
    s.kb.settle_at = now_ms().wrapping_add(SETTLE_MS).max(1);
    app_invalidate(a, field, RefreshMode::Fast);
    app_flush(a);
}

/// What the find line holds found in the note, from the selection as `seek` says: the match selected (the caret at
/// its end, kept on screen; a caret moved, so the undo step typing was making ends), or, with none, the selection
/// left as it was and "No matches" told once for what the line holds (again at each next or previous).
fn find_seek(a: &mut App, seek: Seek) {
    let s = st(a);
    let q = fold(s.kb.text.as_str());
    let edits = s.buf.edits;
    if s.folded.as_ref().map(|f| f.0) != Some(edits) {
        s.folded = Some((edits, fold(s.buf.text())));
    }
    let folded = s.folded.as_ref().map_or("", |f| f.1.as_str());
    let (s0, s1) = s.buf.selection();
    match find_in(folded, &q, s0, s1, seek) {
        Some((m, k, n)) => {
            s.find_count = (k, n);
            s.find_none = false;
            let before = s.buf.sel();
            s.buf.set_sel(Sel { caret: m + q.len(), anchor: m, at_end: false });
            if before != s.buf.sel() {
                s.hist.seal();
            }
            paint(a, false, true);
        }
        None => {
            s.find_count = (0, 0);
            let tell = !q.is_empty() && (seek != Seek::Typed || !s.find_none);
            s.find_none = !q.is_empty();
            if tell {
                // TRANSLATORS: (also) a toast when a text note's find line (Ctrl+F) finds nothing in the note.
                app_toast(a, tr("No matches"), 1500);
            }
        }
    }
}

/// A paired keyboard's key while the find line is up: what types and edits text goes to the line (keyboard_key_input:
/// the characters, Backspace, the arrows, Home, End, Ctrl with A, C, X and V), as every keyboard of Grimoire's takes
/// it (app_type_text); Enter, F3 (61) and Ctrl+G (34) go to the next match, with Shift to the one before; Esc closes
/// the line; Ctrl+F (33) selects what it holds; Ctrl+S saves and Page Up and Page Down turn the note. No other key
/// does anything, so nothing typed for the line edits the note.
fn find_key(a: &mut App, ev: &InEvent) {
    let mods = ev.key_mods;
    let has = |m: i32| mods & m as u32 != 0;
    let (shift, ctrl, alt, meta) = (has(KEYMOD_SHIFT), has(KEYMOD_CTRL), has(KEYMOD_ALT), has(KEYMOD_META));
    let plain = !ctrl && !alt && !meta;
    let cmd = (ctrl || meta) && !alt;
    let step = if shift { Seek::Prev } else { Seek::Next };
    st(a).hold = None;
    match ev.value {
        1 if plain => find_close(a),
        28 | 96 | 61 if plain => find_seek(a, step),
        34 if cmd => find_seek(a, step),
        33 if cmd && !shift => {
            app_type_text(a, KbInput::SelectAll);
        }
        31 if cmd => {
            act(a, Key::Save);
        }
        104 | 109 if plain => {
            if page(a, ev.value == 109, false) {
                paint(a, false, false);
            }
        }
        code => {
            if let Some(input) = keyboard_key_input(code, mods) {
                app_type_text(a, input);
            }
        }
    }
}

// ---- pen and finger ----

/// The caret's place under (x, y) on the body: the visual line there (the last shown below them), the nearest
/// boundary on it.
fn place_at(s: &mut TextNoteState, x: f32, y: f32, extend: bool) -> bool {
    let sh = NoteShaper;
    let text = s.buf.text();
    let top = s.lay.line(&sh, text, s.first).y;
    let last_shown = s.first + s.rows.len().saturating_sub(1);
    let g = s.lay.line_at_y(top + (y as i32 - s.body.y).max(0)).clamp(s.first, last_shown.max(s.first));
    let (off, at_end) = s.lay.offset_at(&sh, text, g, x as i32 - s.body.x);
    let before = s.buf.sel();
    s.buf.set_caret_at(off, at_end, extend);
    let moved = before != s.buf.sel();
    if moved {
        // (a caret put somewhere ends the undo step typing was making)
        s.hist.seal();
    }
    moved
}

/// A tap on a task's box (the paragraph that starts at `ps`): `[ ]` becomes `[x]` and back, an edit of one byte
/// that leaves the caret where it was.
fn toggle_box(a: &mut App, ps: usize) {
    let s = st(a);
    if s.readonly {
        return;
    }
    let (_, pe) = para_around(s.buf.text(), ps);
    let Some((off, to)) = md_toggle(&s.buf.text()[ps..pe]) else { return };
    let before = s.buf.sel();
    s.buf.set_caret(ps + off, false);
    s.buf.set_caret(ps + off + 1, true);
    s.buf.replace_selection(to);
    s.buf.set_sel(before);
    // (one undo step, the caret and selection where they were on either side of it)
    s.hist.record(&mut s.buf, before, EditKind::Other, now_ms());
    s.dirty = true;
    s.edited_at = now_ms();
    paint(a, false, false);
}

pub fn textnote_event(a: &mut App, ev: &InEvent) {
    let phase = app_pointer_phase(ev);
    if phase < 0 || !st(a).open {
        return;
    }
    let pen = matches!(ev.type_, InType::PenDown | InType::PenMove | InType::PenUp);
    let (x, y) = (ev.x, ev.y);
    if phase == 0 {
        let s = st(a);
        s.drag = Drag::None;
        press_begin(&mut s.press, x, y, ev.t_ms);
        if s.kb.open && rect_contains(s.kb.area, x as i32, y as i32) {
            s.drag = Drag::Keys;
        } else if let Some(h) = hits_find(&s.hits, x, y).copied() {
            s.drag = Drag::Header(h.id);
            s.pressed = Some(h.r);
            app_press_feedback(a, h.r);
            return;
        } else if let Some(&(_, ps)) = s.boxes.iter().find(|(r, _)| rect_contains(*r, x as i32, y as i32)) {
            s.drag = Drag::Box(ps);
            return;
        } else if rect_contains(rect_inflate(s.body, ui_px(20.0)), x as i32, y as i32) {
            if pen {
                s.drag = Drag::Select;
                let shift = ev.key_mods & KEYMOD_SHIFT as u32 != 0;
                if place_at(s, x, y, shift) {
                    paint(a, false, false);
                }
            } else {
                s.drag = Drag::Finger;
            }
            return;
        }
    }
    let drag = st(a).drag;
    if drag == Drag::Keys {
        let mut kb = std::mem::take(&mut st(a).kb);
        // (the key's own refresh after the note's lines a find moved, never one span with them)
        let (r, key) = app_keyboard_pointer_split(a, &mut kb, phase, ev);
        st(a).kb = kb;
        if phase == 2 {
            st(a).drag = Drag::None;
        }
        let find = st(a).find;
        match r {
            KbResult::Done if find => find_done(a),
            KbResult::Done => composer_done(a),
            KbResult::Cancel if find => find_close(a),
            KbResult::Cancel => composer_close(a),
            KbResult::Changed if find => find_seek(a, Seek::Typed),
            _ => {}
        }
        if !rect_is_empty(key) {
            app_invalidate(a, key, RefreshMode::Fast);
        }
        return;
    }
    press_move(&mut st(a).press, x, y);
    match drag {
        Drag::Select if phase == 1 => {
            if place_at(st(a), x, y, true) {
                paint(a, false, false);
            }
        }
        _ if phase != 2 => {}
        Drag::Header(id) => {
            let mut p = st(a).pressed.take();
            let r = app_press_release(a, &mut p);
            if !rect_is_empty(r) {
                app_invalidate(a, r, RefreshMode::Ui);
            }
            let hit = hits_find(&st(a).hits, x, y).is_some_and(|h| h.id == id);
            st(a).drag = Drag::None;
            if hit {
                match id {
                    H_BACK => textnote_back(a),
                    H_KEYS => composer_toggle(a),
                    _ => {}
                }
            }
        }
        Drag::Box(ps) => {
            st(a).drag = Drag::None;
            let s = st(a);
            if !s.press.moved && s.boxes.iter().any(|(r, b)| *b == ps && rect_contains(*r, x as i32, y as i32)) {
                toggle_box(a, ps);
            }
        }
        Drag::Finger => {
            st(a).drag = Drag::None;
            let p = st(a).press;
            let (dx, dy) = (p.x - p.x0, p.y - p.y0);
            if dy.abs() > ui_px(150.0) as f32 && dy.abs() > dx.abs() {
                // (up: on through the note, as a page is turned forward; down: back)
                if page(a, dy < 0.0, false) {
                    paint(a, false, false);
                }
            } else if !p.moved && place_at(st(a), p.x0, p.y0, false) {
                paint(a, false, false);
            }
        }
        _ => st(a).drag = Drag::None,
    }
}

pub fn textnote_tick(a: &mut App, now: u32) {
    if !st(a).open {
        return;
    }
    // a held key: again when due, as many as came due up to the keyboard's batch, never while the panel is still
    // busy with the last fast refresh (the text shown is never more than one refresh behind)
    if let Some(h) = st(a).hold {
        let late = now.wrapping_sub(h.at);
        if (late as i32) >= 0 && !display_fast_busy() {
            let due = 1 + late / KB_REPEAT_MS;
            let mut did = Did::Nothing;
            for _ in 0..due.min(KB_REPEAT_BATCH) {
                match apply(a, h.key, now) {
                    d @ (Did::Edited | Did::Undone) => did = d,
                    Did::Moved if did == Did::Nothing => did = Did::Moved,
                    _ => {}
                }
            }
            if let Some(hh) = st(a).hold.as_mut() {
                hh.at = h.at.wrapping_add(due * KB_REPEAT_MS).max(1);
            }
            if did == Did::Nothing {
                st(a).hold = None; // (nothing more to do: the start, the end, the cap)
            }
            after(a, did);
        }
    }
    // the on-screen keyboard's own: its held delete, and its grayscale refresh once typing pauses
    if st(a).kb.open {
        let mut kb = std::mem::take(&mut st(a).kb);
        let r = app_keyboard_tick(a, &mut kb, now);
        st(a).kb = kb;
        if r == KbResult::Changed && st(a).find {
            find_seek(a, Seek::Typed);
        }
    }
    let s = st(a);
    if s.settle_at != 0 && (now.wrapping_sub(s.settle_at) as i32) >= 0 && st(a).hold.is_none() {
        let s = st(a);
        s.settle_at = 0;
        let r = std::mem::replace(&mut s.settle_rect, RECT_EMPTY);
        app_invalidate(a, r, RefreshMode::Ui);
    }
    let s = st(a);
    if s.dirty && now.wrapping_sub(s.edited_at) >= SAVE_IDLE_MS && (now.wrapping_sub(s.edited_at) as i32) >= 0 && !textnote_save_now(a) && !st(a).save_told {
        st(a).save_told = true;
        // TRANSLATORS: a toast when a text note could not be written (a full storage); it is tried again. One line of
        // about 1000 px at 44 px.
        app_toast(a, tr("Couldn't save note."), 4000);
    }
}

// ---- the runner's ----

/// What the runner's `textnote.*` checks read (docs/SIM.md): open, name, readonly, dirty, saves, keys (the paired
/// keyboard read because the note asked), keyboard and keyboard.text (the on-screen keyboard's line), text and file
/// (the note as typed, and the file as it is on the storage; a line break as `\n`, a tab as `\t`), caret, anchor,
/// selection, line (the caret's visual line), lines, first (the first line shown), rows (lines shown), body (where
/// the lines are drawn, `x y w h`), hold (the code of the key held down that repeats, 0 for none), undo and redo
/// (the steps each can take now), find (the find line up) and find.count (the match selected, its number and how
/// many: `2/5`, `0/0` for none), line.N.text and line.N.style (`plain`, `h1` to `h6`, `item`, `task`, `done`,
/// `rule`, `fence`, `code`), line.N.bold and line.N.code (its bold parts and its code parts, each joined by `|`).
pub fn textnote_probe(a: &mut App, key: &str, out: &mut String, cap: usize) -> i32 {
    let sh = NoteShaper;
    let Some(s) = a.tn.as_deref_mut() else { return -1 };
    let esc = |t: &str| t.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t");
    let gen = generation();
    if s.open && s.body.w > 0 {
        s.lay.sync(&mut s.buf, &sh, s.body.w, gen);
    }
    let text = s.buf.text();
    let v: String = match key {
        "open" => (s.open as i32).to_string(),
        "name" => s.name.clone(),
        "readonly" => (s.readonly as i32).to_string(),
        "dirty" => (s.dirty as i32).to_string(),
        "saves" => s.saves.to_string(),
        "keys" => (s.keys_forced as i32).to_string(),
        "keyboard" => (s.kb.open as i32).to_string(),
        "keyboard.text" => s.kb.text.as_str().to_string(),
        "text" => esc(text),
        "file" => std::fs::read(&s.path).map_or("-".to_string(), |b| esc(&String::from_utf8_lossy(&b))),
        "caret" => s.buf.caret().to_string(),
        "anchor" => s.buf.anchor().to_string(),
        "selection" => esc(s.buf.selected()),
        "line" => s.lay.line_of(s.buf.caret(), s.buf.at_end).to_string(),
        "lines" => s.lay.lines.to_string(),
        "first" => s.first.to_string(),
        "rows" => s.rows.len().to_string(),
        "hold" => s.hold.map_or(0, |h| h.code).to_string(),
        "undo" => s.hist.steps().0.to_string(),
        "redo" => s.hist.steps().1.to_string(),
        "find" => (s.find as i32).to_string(),
        "find.count" => format!("{}/{}", s.find_count.0, s.find_count.1),
        "body" => format!("{} {} {} {}", s.body.x, s.body.y, s.body.w, s.body.h),
        _ => {
            let Some(rest) = key.strip_prefix("line.") else { return -1 };
            let (n, what) = rest.split_once('.').unwrap_or((rest, ""));
            let Ok(g) = n.parse::<usize>() else { return -1 };
            if g >= s.lay.lines {
                String::new()
            } else {
                let l = s.lay.line(&sh, text, g);
                let p = &s.lay.paras[l.para];
                match what {
                    "text" => esc(&text[l.start..l.end]),
                    "style" => match (p.fmt.level, p.fmt.task, p.fmt.hang) {
                        _ if p.fmt.block == Block::Rule => "rule".into(),
                        _ if p.fmt.block == Block::Fence => "fence".into(),
                        _ if p.fmt.block == Block::Code => "code".into(),
                        (1..=6, _, _) => format!("h{}", p.fmt.level),
                        (_, Some((_, true)), _) => "done".into(),
                        (_, Some(_), _) => "task".into(),
                        (_, _, h) if h > 0 => "item".into(),
                        _ => "plain".into(),
                    },
                    "bold" => {
                        let pt = &text[p.start..p.end];
                        let parts: Vec<&str> = p.fmt.spans.iter().filter(|sp| sp.bold && !sp.marker && !sp.code && p.fmt.level == 0).map(|sp| &pt[sp.start..sp.end]).collect();
                        parts.join("|")
                    }
                    "code" => {
                        let pt = &text[p.start..p.end];
                        let parts: Vec<&str> = p.fmt.spans.iter().filter(|sp| sp.code && !sp.marker).map(|sp| &pt[sp.start..sp.end]).collect();
                        parts.join("|")
                    }
                    _ => return -1,
                }
            }
        }
    };
    csnprintf!(out, cap, "%s", &v);
    0
}

/// Where the runner's `tap text NAME` taps (docs/SIM.md): `back`, `keyboard` (the header's), `line.N` (visual line
/// N's start, while shown) and `line.N.end` (past its end), `box.N` (the Nth task box shown, from 1). None for a
/// control not on the screen now.
pub fn textnote_control_point(a: &App, name: &str) -> Option<(f32, f32)> {
    let s = a.tn.as_deref().filter(|s| s.open)?;
    let mid = |r: Rect| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    let id = match name {
        "back" => Some(H_BACK),
        "keyboard" => Some(H_KEYS),
        _ => None,
    };
    if let Some(id) = id {
        return s.hits.h.iter().find(|h| h.id == id).map(|h| mid(h.r));
    }
    if let Some(k) = name.strip_prefix("box.") {
        let k: usize = k.parse().ok()?;
        return s.boxes.get(k.checked_sub(1)?).map(|(r, _)| mid(*r));
    }
    let rest = name.strip_prefix("line.")?;
    let (n, end) = match rest.strip_suffix(".end") {
        Some(n) => (n, true),
        None => (rest, false),
    };
    let g: usize = n.parse().ok()?;
    let row = s.rows.get(g.checked_sub(s.first)?)?;
    let y = (s.body.y + row.y + row.h / 2) as f32;
    Some((if end { (s.body.x + s.body.w - ui_px(4.0)) as f32 } else { (s.body.x + row.indent) as f32 }, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The keys by word, by line and of undo: Ctrl or Alt by word (Shift selecting) and deleting a word; Meta (Cmd, a
    // PC's Windows key) to the visual line's ends as Home and End, and with Up and Down to the note's ends, as Ctrl
    // with Home and End; Ctrl or Cmd with Z undo, with Shift and Z or with Y redo. Ctrl with Alt (AltGr) is none of
    // them, and Alt with Up, Down or a letter goes on to the shortcuts.
    #[test]
    fn keys_by_word_by_line_and_of_undo() {
        let (ctrl, shift, alt, meta) = (KEYMOD_CTRL as u32, KEYMOD_SHIFT as u32, KEYMOD_ALT as u32, KEYMOD_META as u32);
        let k = note_key;
        for m in [ctrl, alt, ctrl | meta] {
            assert_eq!(k(105, m), Some(Key::WordLeft(false)), "mods {m}");
            assert_eq!(k(106, m), Some(Key::WordRight(false)), "mods {m}");
            assert_eq!(k(105, m | shift), Some(Key::WordLeft(true)), "mods {m}");
            assert_eq!(k(106, m | shift), Some(Key::WordRight(true)), "mods {m}");
        }
        for m in [ctrl, alt, meta, ctrl | shift, alt | shift] {
            assert_eq!(k(14, m), Some(Key::DeleteWordBack), "mods {m}");
            assert_eq!(k(111, m), Some(Key::DeleteWordForward), "mods {m}");
        }
        assert_eq!(k(105, meta), Some(Key::Kb(KbInput::Home(false))));
        assert_eq!(k(106, meta), Some(Key::Kb(KbInput::End(false))));
        assert_eq!(k(105, meta | shift), Some(Key::Kb(KbInput::Home(true))));
        assert_eq!(k(106, meta | shift), Some(Key::Kb(KbInput::End(true))));
        assert_eq!(k(102, shift), Some(Key::Kb(KbInput::Home(true))));
        assert_eq!(k(107, shift), Some(Key::Kb(KbInput::End(true))));
        assert_eq!(k(103, meta), Some(Key::DocStart(false)));
        assert_eq!(k(108, meta | shift), Some(Key::DocEnd(true)));
        for m in [ctrl, meta] {
            assert_eq!(k(102, m), Some(Key::DocStart(false)));
            assert_eq!(k(107, m | shift), Some(Key::DocEnd(true)));
            assert_eq!(k(44, m), Some(Key::Undo));
            assert_eq!(k(44, m | shift), Some(Key::Redo));
            assert_eq!(k(21, m), Some(Key::Redo));
            assert_eq!(k(31, m), Some(Key::Save));
        }
        // the plain keys as they were
        assert_eq!(k(105, 0), Some(Key::Kb(KbInput::Left(false))));
        assert_eq!(k(106, shift), Some(Key::Kb(KbInput::Right(true))));
        assert_eq!(k(103, shift), Some(Key::Up(true)));
        assert_eq!(k(14, 0), Some(Key::Kb(KbInput::Backspace)));
        assert_eq!(k(111, 0), Some(Key::Delete));
        assert_eq!(k(44, 0), Some(Key::Kb(KbInput::Char('z' as u32))));
        assert_eq!(k(21, shift), Some(Key::Kb(KbInput::Char('Y' as u32))));
        // AltGr (Ctrl with Alt) moves by a character and deletes nothing as a word; Alt with what is no edit key, and
        // Ctrl with Up, Down or Shift and Y, go on to the shortcuts
        assert_eq!(k(105, ctrl | alt), Some(Key::Kb(KbInput::Left(false))));
        assert_eq!(k(14, ctrl | alt), None);
        assert_eq!(k(44, ctrl | alt), None);
        for (code, m) in [(103, alt), (108, alt), (103, ctrl), (108, ctrl), (44, alt), (21, ctrl | shift), (30, alt)] {
            assert_eq!(k(code, m), None, "key {code} mods {m}");
        }
        // undo and redo repeat while held, as typing does; a save does not
        assert!(Key::Undo.repeats() && Key::Redo.repeats() && !Key::Save.repeats());
        // what each edit is to undo
        let none = Sel { caret: 3, anchor: 3, at_end: false };
        let some = Sel { caret: 3, anchor: 1, at_end: false };
        assert_eq!(edit_kind(Key::Kb(KbInput::Char('a' as u32)), some), EditKind::Type);
        assert_eq!(edit_kind(Key::Kb(KbInput::Backspace), none), EditKind::Back);
        assert_eq!(edit_kind(Key::Kb(KbInput::Backspace), some), EditKind::Other);
        assert_eq!(edit_kind(Key::Delete, none), EditKind::Forward);
        for key in [Key::Kb(KbInput::Done), Key::Kb(KbInput::Paste), Key::Kb(KbInput::Cut), Key::Tab, Key::DeleteWordBack, Key::Outdent, Key::Bold, Key::Italic] {
            assert_eq!(edit_kind(key, none), EditKind::Other, "{key:?}");
        }
    }

    // A width costs the spans it meets, not the paragraph's (they are in order: a search finds the first): a paragraph
    // of bold words as long as a text may be (four spans a word) and one unbroken word as long each lay out, and lay out
    // again after a key typed in the middle, in bounded time; and a width over part of a paragraph is what walking
    // every span gives.
    #[test]
    fn a_long_paragraph_lays_out_in_bounded_time() {
        assert_eq!(font_init(), 0);
        let sh = NoteShaper;
        let n = TEXT_MAX - 64;
        let bold = "**bo** ".repeat(n / 7);
        let word = "a".repeat(n);
        for text in [&bold, &word] {
            let t = std::time::Instant::now();
            let mut b = TextBuf::new(text);
            let mut l = TextLayout::default();
            l.sync(&mut b, &sh, 1200, 1);
            assert!(l.lines > 100);
            assert!(text == &word || l.paras[0].fmt.spans.len() >= 4 * (n / 7), "{}", l.paras[0].fmt.spans.len());
            b.set_caret(text.len() / 2, false);
            assert!(b.replace_selection("x"));
            l.sync(&mut b, &sh, 1200, 1);
            assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
        }
        let p = "- [ ] **one** two **three** four";
        let f = sh.format(p, None);
        let px = px_of(f.level);
        for (a, z) in [(0, p.len()), (2, 9), (6, 20), (9, 9), (12, p.len()), (0, 1), (p.len(), p.len())] {
            let mut every = 0;
            for sp in &f.spans {
                let (x, y) = (sp.start.max(a), sp.end.min(z));
                if x < y && sp.boxed {
                    every += box_char_w(px) * (y - x) as i32;
                } else if x < y {
                    every += font_measure(face_of(sp.bold, sp.code), px, &p[x..y]);
                }
            }
            assert_eq!(sh.width(p, &f, a, z), every, "{a}..{z}");
        }
    }

    // The markdown keys: Tab and Shift+Tab, Ctrl (or Cmd) with B, I and F; with Alt, or Shift with B, I or F, none of
    // them (on to the shortcuts). Bold, italic and find do not repeat while held; Tab and Shift+Tab do.
    #[test]
    fn keys_of_markdown_and_find() {
        let (ctrl, shift, alt, meta) = (KEYMOD_CTRL as u32, KEYMOD_SHIFT as u32, KEYMOD_ALT as u32, KEYMOD_META as u32);
        let k = note_key;
        assert_eq!(k(15, 0), Some(Key::Tab));
        assert_eq!(k(15, shift), Some(Key::Outdent));
        assert_eq!(k(15, ctrl), None);
        for m in [ctrl, meta] {
            assert_eq!(k(48, m), Some(Key::Bold));
            assert_eq!(k(23, m), Some(Key::Italic));
            assert_eq!(k(33, m), Some(Key::Find));
            for code in [48, 23, 33] {
                assert_eq!(k(code, m | shift), None, "{code}");
                assert_eq!(k(code, m | alt), None, "{code}");
            }
        }
        // the letters themselves, typed
        assert_eq!(k(48, 0), Some(Key::Kb(KbInput::Char('b' as u32))));
        assert_eq!(k(23, shift), Some(Key::Kb(KbInput::Char('I' as u32))));
        assert!(!Key::Bold.repeats() && !Key::Italic.repeats() && !Key::Find.repeats());
        assert!(Key::Tab.repeats() && Key::Outdent.repeats());
    }

    // Find ignores case (a character's lower case when it is one character of as many bytes, so a match's place is
    // its place in the note), goes on from the selection as it is typed (a match where it starts stays), next from the
    // match's end and back from its start, round past either end, and counts every match.
    #[test]
    fn find_ignores_case_and_goes_round() {
        let t = fold("Milk, eggs, MILK and milky Ägg");
        assert_eq!(t.len(), "Milk, eggs, MILK and milky Ägg".len());
        assert!(t.starts_with("milk, eggs, milk and milky ägg"));
        // (a lower case of more characters, or of other bytes, stays as it was)
        assert_eq!(fold("\u{130}x"), "\u{130}x");
        let q = fold("MILK");
        assert_eq!(find_in(&t, &q, 0, 0, Seek::Typed), Some((0, 1, 3)));
        assert_eq!(find_in(&t, &q, 0, 4, Seek::Next), Some((12, 2, 3)));
        assert_eq!(find_in(&t, &q, 12, 16, Seek::Next), Some((21, 3, 3)));
        assert_eq!(find_in(&t, &q, 21, 25, Seek::Next), Some((0, 1, 3)));
        assert_eq!(find_in(&t, &q, 0, 4, Seek::Prev), Some((21, 3, 3)));
        assert_eq!(find_in(&t, &q, 21, 25, Seek::Prev), Some((12, 2, 3)));
        // typed on: the match where the selection starts stays, else the next after it, else round to the first
        assert_eq!(find_in(&t, &fold("milky"), 12, 16, Seek::Typed), Some((21, 1, 1)));
        assert_eq!(find_in(&t, &fold("eggs"), 30, 30, Seek::Typed), Some((6, 1, 1)));
        assert_eq!(find_in(&t, &fold("äGG"), 0, 0, Seek::Typed), Some((27, 1, 1)));
        assert_eq!(find_in(&t, "", 0, 0, Seek::Next), None);
        assert_eq!(find_in(&t, "bread", 0, 0, Seek::Next), None);
    }

    // A code fence typed above lines of markdown makes them code, the paragraphs after it laid out again as laying the
    // whole note out afresh lays them, and taken away makes them markdown again; a fence never closed runs to the end.
    #[test]
    fn a_fence_typed_and_taken_away_lays_out_as_a_fresh_layout() {
        assert_eq!(font_init(), 0);
        let sh = NoteShaper;
        let mut b = TextBuf::new("# Head\n- item\n**bold** `x`\n* * *\nend");
        let mut l = TextLayout::default();
        l.sync(&mut b, &sh, 1200, 1);
        let blocks = |l: &TextLayout<NoteFmt>| l.paras.iter().map(|p| p.fmt.block).collect::<Vec<_>>();
        assert_eq!(blocks(&l), [Block::Heading(1), Block::Item, Block::Plain, Block::Rule, Block::Plain]);
        let check = |b: &mut TextBuf, l: &mut TextLayout<NoteFmt>| {
            l.sync(b, &sh, 1200, 1);
            let mut whole = TextLayout::default();
            whole.sync(&mut TextBuf::new(b.text()), &sh, 1200, 1);
            assert_eq!((&l.paras, l.height), (&whole.paras, whole.height), "{:?}", b.text());
        };
        b.set_caret(7, false);
        assert!(b.replace_selection("```\n"));
        check(&mut b, &mut l);
        assert_eq!(blocks(&l), [Block::Heading(1), Block::Fence, Block::Code, Block::Code, Block::Code, Block::Code]);
        // every part of a line in the fence is code (the fixed face), none of it bold
        let code = &l.paras[3];
        assert!(code.fmt.spans.iter().all(|sp| sp.code && !sp.bold));
        // closed before the rule: what follows is markdown again
        b.set_caret(b.text().find("* * *").unwrap(), false);
        assert!(b.replace_selection("```\n"));
        check(&mut b, &mut l);
        assert_eq!(blocks(&l), [Block::Heading(1), Block::Fence, Block::Code, Block::Code, Block::Fence, Block::Rule, Block::Plain]);
        // the opening fence taken away: the closing one opens a fence to the end
        b.set_caret(7, false);
        b.set_caret(11, true);
        assert!(b.replace_selection(""));
        check(&mut b, &mut l);
        assert_eq!(blocks(&l), [Block::Heading(1), Block::Item, Block::Plain, Block::Fence, Block::Code, Block::Code]);
        assert_eq!(l.paras[2].fmt.spans.iter().filter(|sp| sp.code && !sp.marker).count(), 1);
    }
}

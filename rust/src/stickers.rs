//! stickers.rs: the sticker library, `root/stickers/` (issue #403; docs/FORMAT.md, Stickers).
//!
//! A sticker is a lasso selection kept to be placed again on any page: one file a sticker, `<Name>.qpg`, in the
//! clipboard file's layout (clipboard.rs): a version-1 page the size of the sticker's box, Blank paper, its strokes
//! moved to the origin (floor markers left where they are, as every move leaves them), and the critical `CLIP` chunk
//! with an empty source id, page id 0, the box at the origin and no links (the owner, 2026-12-07: a sticker keeps no
//! link of the selection it was saved from; a placed copy is ordinary ink, which a link can be made on).
//!
//! Unlike the clipboard, which every start deletes, sticker files outlive the session, and so cross versions both
//! ways. The rules for that (FORMAT.md, Stickers): a sticker with a stroke whose tool this version does not know is
//! refused whole (page_parse leaves such a stroke out, so its file holds more strokes than the page read: the header's
//! count tells), never placed with ink missing; a tip variant this version does not know is placed as it is, its ext
//! bytes kept (the page it lands on is then left out of compaction, as for any such stroke); chunks a later version
//! adds after `CLIP` that are safe to copy are passed over. A sticker need not come from the lasso: pixel art pieces
//! (issue #406) will be saved here as ordinary sticker files too.
//!
//! Names are the owner's: never logged. They are cleaned up for the Kindle's storage (FAT: no `/ \ : * ? " < > |` or
//! control characters, no leading dot, no trailing dot or space), and a name taken there, compared without regard to
//! case, gets " 2" to " 99". The Stickers sheet's Edit renames and deletes them (sticker_rename, sticker_trash),
//! through the storage layer Files writes with (`stickers` is one of Grimoire's folders for the user's files:
//! fsview.rs), so a sticker deleted there goes to Grimoire's trash and Files' Trash restores it; Files with All files
//! renames and deletes them too. The library lists whatever plain `*.qpg` files the folder holds, newest first.
//!
//! Five stickers come with Grimoire (issue #470: sticker_defaults_at_start): written into the library once, the first
//! time a version that has them starts on a data root, and stickers like any other after that.

use crate::fsview::{fsview_name_check, FsStat, FsStorage, FsWriteErr, NameRule, StoragePath};
use crate::prelude::*;

/// The library's folder in the data root.
pub const STICKERS_DIR: &str = "stickers";
/// At most this many stickers: a save past it is refused (the owner, 2026-12-07: "be a bit more generous").
pub const STICKERS_MAX: usize = 500;
/// A sticker file larger than this is not saved or read (the owner, 2026-12-07): under the clipboard's 16 MiB, so a
/// preview's read and parse stay short on the Kindle. The clipboard's 20,000 strokes stay the stroke cap, which the
/// largest pixel art piece planned (issue #406, 128 x 128) fits.
pub const STICKER_MAX_BYTES: usize = 4 << 20;
/// A sticker's name is at most this many bytes, as a name typed on the keyboard is.
pub const STICKER_NAME_MAX: usize = KB_TEXT_MAX;
/// Its file's extension (any case reads).
pub const STICKER_EXT: &str = ".qpg";
/// A sticker with more floor markers than this does not read, a user layer's marker (issue #408) counted as one. A lasso
/// group carries one for each floor its erasing is scoped to, a few at most; each takes one of the page's layers when
/// it is placed, and a copy of what is under it while it is drawn.
pub const STICKER_FLOORS_MAX: usize = 16;
/// The most drawing work a sticker may take (page.rs strokes_work_bound, at the storage's dpi), read before anything is
/// drawn: about twice the heaviest of 159 pages of handwriting measured (8.8e8). A sticker past it is "Too large for a
/// sticker.": its tile crossed out and not placed, rather than the sheet held up while it draws.
pub const STICKER_WORK_MAX: f64 = 2e9;

/// Why a sticker was not saved or placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickerErr {
    /// a selection with no ink left to save (all of it erased)
    Empty,
    /// larger than STICKER_MAX_BYTES, or more than the clipboard's strokes; or, read, more work to draw than
    /// STICKER_WORK_MAX
    TooLarge,
    /// STICKERS_MAX stickers already
    Full,
    /// no free name (the name and " 2" to " 99" all taken)
    NameTaken,
    /// the folder or the file could not be written
    Write,
    /// not there any more, or not a sticker this version reads
    NotRead,
    /// holds strokes of a tool this version does not have (a later version's): refused whole
    NewerPen,
}

/// The toast for a sticker not saved or not placed.
pub fn sticker_err_text(e: StickerErr) -> String {
    let t = |s: &str| s.to_string();
    match e {
        // TRANSLATORS: a toast: Save sticker found no ink in the selection to save (all of it erased).
        StickerErr::Empty => t(tr("Nothing to save as a sticker.")),
        // TRANSLATORS: a toast: Save sticker refused a selection too large for a sticker (4 MB, or 20,000 strokes), or
        // a sticker tapped on the Stickers sheet would take too long to draw.
        StickerErr::TooLarge => t(tr("Too large for a sticker.")),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the sticker library holds the most
        // stickers it can (%d, 500); the Stickers sheet's Edit deletes some.
        StickerErr::Full => cformat!(tr("Stickers full (%d). Delete some first."), STICKERS_MAX as i32),
        // TRANSLATORS: a toast: a sticker could not be saved under its name or any numbered one.
        StickerErr::NameTaken => t(tr("Couldn't save sticker: name taken.")),
        // TRANSLATORS: a toast: the sticker file could not be written (the storage full, say).
        StickerErr::Write => t(tr("Couldn't save sticker.")),
        // TRANSLATORS: a toast: a sticker tapped on the Stickers sheet could not be read (gone, damaged, or saved
        // in a form this version does not know).
        StickerErr::NotRead => t(tr("Couldn't read sticker.")),
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): a sticker tapped on the Stickers
        // sheet holds ink of a pen this version of Grimoire does not have (saved by a newer one), so it is not
        // placed rather than placed with ink missing.
        StickerErr::NewerPen => t(tr("Couldn't place: this sticker uses a pen this version doesn't have.")),
    }
}

/// Its name in grimoire.log.
pub fn sticker_err_name(e: StickerErr) -> &'static str {
    match e {
        StickerErr::Empty => "no ink",
        StickerErr::TooLarge => "too large",
        StickerErr::Full => "the library is full",
        StickerErr::NameTaken => "no free name",
        StickerErr::Write => "not written",
        StickerErr::NotRead => "does not read",
        StickerErr::NewerPen => "a tool this version does not have",
    }
}

pub fn stickers_dir() -> String {
    format!("{}/{}", store_root(), STICKERS_DIR)
}

/// A sticker as the library lists it: its file's name, the name shown (the file's without the extension), and its
/// time (seconds and nanoseconds), the order's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickerEntry {
    pub file: String,
    pub name: String,
    pub mtime: (i64, i64),
}

/// The stem of a sticker file's name: the name without its `.qpg` (any case), None for any other name.
fn sticker_stem(file: &str) -> Option<&str> {
    let n = file.len().checked_sub(STICKER_EXT.len())?;
    (n > 0 && file.is_char_boundary(n) && file[n..].eq_ignore_ascii_case(STICKER_EXT)).then(|| &file[..n])
}

/// The library: the plain `*.qpg` files of the folder (a link, a folder or anything else is not a sticker), newest
/// first (equal times: the higher name first, by name_cmp, so "Sticker 2" before "Sticker 1" on a storage whose
/// times are whole seconds), at most STICKERS_MAX of them. A name the storage's zones refuse (a dot-name, one that
/// ends in a dot or a space: fsview.rs part_refused) or that is not UTF-8 is not listed. No folder: none.
pub fn stickers_list() -> Vec<StickerEntry> {
    let Ok(dir) = std::fs::read_dir(stickers_dir()) else { return Vec::new() };
    let mut v: Vec<StickerEntry> = Vec::new();
    for e in dir.flatten() {
        let Ok(file) = e.file_name().into_string() else { continue };
        let Some(stem) = sticker_stem(&file) else { continue };
        if crate::fsview::part_refused(file.as_bytes()) || crate::fsview::part_refused(stem.as_bytes()) {
            continue;
        }
        // (the entry itself: a link is not followed)
        let Ok(md) = e.metadata() else { continue };
        if !md.file_type().is_file() {
            continue;
        }
        use std::os::unix::fs::MetadataExt;
        v.push(StickerEntry { name: stem.to_string(), mtime: (md.mtime(), md.mtime_nsec()), file });
    }
    v.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| name_cmp(&b.name, &a.name)));
    v.truncate(STICKERS_MAX);
    v
}

/// A sticker's name as it is shown (its tile, Rename's keyboard): a character that draws as nothing or turns text
/// (upload.rs unseen: format characters, direction marks, invisible fillers, joiners, selectors) left out, and a line
/// or paragraph separator a space, so the name shown is the characters it draws.
pub fn sticker_name_shown(name: &str) -> String {
    name.chars().filter(|&c| !crate::upload::unseen(c)).map(|c| if matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect()
}

/// A name made fit for a sticker's file on the Kindle's storage: what sticker_name_shown leaves out goes, the
/// characters FAT refuses (`/ \ : * ? " < > |`) and control characters become "-", dots and spaces at either end go,
/// and it is cut to STICKER_NAME_MAX bytes on a character's edge. Empty when nothing is left.
pub fn sticker_name_clean(name: &str) -> String {
    let mut out = String::new();
    for ch in sticker_name_shown(name).chars() {
        let bad = matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control();
        let ch = if bad { '-' } else { ch };
        if out.len() + ch.len_utf8() > STICKER_NAME_MAX {
            break;
        }
        out.push(ch);
    }
    out.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string()
}

/// The names in the folder now, lowercased (every entry's: a folder at a name takes it as well), for a name's
/// test as a case-insensitive storage makes it.
fn names_taken() -> Vec<String> {
    std::fs::read_dir(stickers_dir()).map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).map(|n| n.to_lowercase()).collect()).unwrap_or_default()
}

fn taken(names: &[String], stem: &str) -> bool {
    let want = format!("{stem}{STICKER_EXT}").to_lowercase();
    names.iter().any(|n| *n == want)
}

/// The name a new sticker takes: `name` cleaned (sticker_name_clean), or " 2" to " 99" after it where that is taken;
/// with no name (or none left once cleaned) the first "Sticker N" free, N from 1. None when every one is taken.
pub fn sticker_free_name(names: &[String], name: Option<&str>) -> Option<String> {
    let base = name.map(sticker_name_clean).unwrap_or_default();
    if base.is_empty() {
        for n in 1..=10_000 {
            let mut s = String::new();
            // TRANSLATORS: the name a sticker is saved under (Save sticker in Select mode), a file name in
            // grimoire/stickers that the Stickers sheet's Rename changes: %d counts from 1, the first number no sticker has.
            csnprintf!(&mut s, 128, tr("Sticker %d"), n);
            let s = sticker_name_clean(&s);
            if !s.is_empty() && !taken(names, &s) {
                return Some(s);
            }
        }
        return None;
    }
    if !taken(names, &base) {
        return Some(base);
    }
    (2..=99).map(|n| format!("{base} {n}")).find(|s| !taken(names, s))
}

/// Whether stroke s shows in a sticker's box: ink, and pixel art's white runs (issue #406: its white cells and the base
/// under its gray ones), which paint white where they are, so a piece whose edge is white is placed centred on all of
/// it, and one of white cells alone is a sticker too.
fn sticker_shows(s: &Stroke) -> bool {
    stroke_is_content(s) && !is_floor_marker(s)
}

/// Group g (a lifted selection, at its page's coordinates) as a sticker: the box of what it shows (sticker_shows)
/// moved to the origin (every stroke's points by the same whole pixels; floor markers left where they are, as lasso.rs
/// translated leaves them), the page the box's size, no links, no source. None when it shows nothing.
pub fn sticker_group(g: &Group, dpi: f32) -> Option<Group> {
    let mut b = RECT_EMPTY;
    for s in g.strokes.iter().filter(|s| sticker_shows(s)) {
        b = rect_union(b, s.bbox);
    }
    if g.w > 0 && g.h > 0 {
        b = rect_intersect(b, Rect { x: 0, y: 0, w: g.w, h: g.h });
    }
    if rect_is_empty(b) {
        return None;
    }
    let spot = Spot { dx: -b.x as f32, dy: -b.y as f32, scale: 1.0 };
    let strokes = g.strokes.iter().map(|s| translated(s, spot, dpi)).collect();
    Some(Group {
        w: b.w,
        h: b.h,
        strokes,
        links: Vec::new(),
        zlinks: Vec::new(), // fork: Zotero citation badges (a sticker carries none)
        box_: Rect { x: 0, y: 0, w: b.w, h: b.h },
        src_nb: String::new(),
        src_pid: 0,
        ink: g.ink,
        carried: g.carried,
    })
}

/// The bytes of sticker group g (sticker_group's): the clipboard file's layout, at most STICKER_MAX_BYTES.
pub fn sticker_bytes(g: &Group) -> Result<Vec<u8>, StickerErr> {
    let b = clipboard_bytes(g).ok_or(StickerErr::TooLarge)?;
    if b.len() > STICKER_MAX_BYTES {
        return Err(StickerErr::TooLarge);
    }
    Ok(b)
}

/// A sticker made ready to be written (sticker_prepare): its file's bytes, and how many strokes it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickerReady {
    bytes: Vec<u8>,
    pub strokes: usize,
}

/// The lifted selection g made ready to be saved as a sticker (sticker_group, sticker_bytes), and the library's room
/// for one more looked at, before a name is asked for (2.4, the owner on 2.4.0-beta.1: a sticker is named as it is
/// made): what would refuse the save says so now, never after the name is typed.
pub fn sticker_prepare(g: &Group, dpi: f32) -> Result<StickerReady, StickerErr> {
    let sg = sticker_group(g, dpi).ok_or(StickerErr::Empty)?;
    let bytes = sticker_bytes(&sg)?;
    if stickers_list().len() >= STICKERS_MAX {
        return Err(StickerErr::Full);
    }
    Ok(StickerReady { bytes, strokes: sg.strokes.len() })
}

/// The name a sticker saved now with none of its own would take: the first "Sticker N" free (sticker_free_name).
/// None when every one is taken.
pub fn sticker_next_name() -> Option<String> {
    sticker_free_name(&names_taken(), None)
}

/// Saves the lifted selection g as a new sticker, under `name` (cleaned, numbered where taken) or the next free
/// "Sticker N" (sticker_prepare, then sticker_write). The name it was saved under.
pub fn sticker_save(g: &Group, name: Option<&str>, dpi: f32) -> Result<String, StickerErr> {
    let ready = sticker_prepare(g, dpi)?;
    sticker_write(&ready, name)
}

/// Writes the sticker made ready as a new one, under `name` (cleaned, numbered where taken) or the next free
/// "Sticker N": the folder made if it is not there, the file written atomically (tmp, fsync, rename). The name it
/// was saved under.
pub fn sticker_write(ready: &StickerReady, name: Option<&str>) -> Result<String, StickerErr> {
    let dir = sticker_dir_made()?;
    if stickers_list().len() >= STICKERS_MAX {
        return Err(StickerErr::Full);
    }
    let stem = sticker_free_name(&names_taken(), name).ok_or(StickerErr::NameTaken)?;
    sticker_write_as(&dir, ready, &stem)?;
    Ok(stem)
}

/// The library's folder, made if it is not there.
fn sticker_dir_made() -> Result<String, StickerErr> {
    let dir = stickers_dir();
    match std::fs::create_dir(&dir) {
        Ok(()) => qlog!("stickers: made the sticker folder"),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            qlog!("stickers: the folder could not be made (%s)", &e.to_string());
            return Err(StickerErr::Write);
        }
    }
    Ok(dir)
}

/// Writes the sticker made ready as `dir`/`stem`.qpg, atomically (tmp, fsync, rename): `stem` a name already cleaned
/// and free, the library's room already looked at (sticker_write, sticker_defaults_write).
fn sticker_write_as(dir: &str, ready: &StickerReady, stem: &str) -> Result<(), StickerErr> {
    let bytes = &ready.bytes;
    if write_file_atomic(&format!("{dir}/{stem}{STICKER_EXT}"), bytes) != 0 {
        return Err(StickerErr::Write);
    }
    qlog!("stickers: saved one (%d strokes, %d bytes)", ready.strokes as i32, bytes.len() as i32);
    Ok(())
}

// ---- the stickers that come with Grimoire (2.4, issue #470) ----
//
// Five pixel art pieces the maintainer drew (assets/stickers/, built in: assets.rs STICKERS), so the Stickers sheet is
// not empty at first. They are written into the library once, the first time a version that has them starts on a
// data root, and from then on are stickers like any other: renamed, deleted and placed as the user's own are. The
// data root's record (STICKER_DEFAULTS_MARK) says which set was given, so a sticker deleted afterwards never comes
// back: each entry of the table belongs to a set (2.4's five are set 1), and a start writes only those of a set higher
// than the record's, so a later version that adds a set 2 writes set 2 alone. Their names are the files' as the
// maintainer gave them, the same in every language.

/// The data root's record that the stickers that come with Grimoire were given: one line, the number of the highest
/// set written (docs/FORMAT.md, Stickers).
pub const STICKER_DEFAULTS_MARK: &str = ".default-stickers";
/// The stickers that come with Grimoire are written only while this much stays free on the storage after them (the
/// margin a PDF import keeps, pdfimport.rs ROOM_MARGIN): written unasked at a start, they must not take the room a
/// page's save needs. With less, none is written and no record, and the next start looks again.
pub const STICKER_DEFAULTS_ROOM: u64 = 16 << 20;

#[cfg(test)]
thread_local! {
    /// A test's free space on the storage for the stickers that come with Grimoire (None: the storage's own).
    static DEFAULTS_FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The bytes free on the data root's storage (statvfs's f_bavail), None when the system cannot tell.
fn sticker_defaults_free() -> Option<u64> {
    #[cfg(test)]
    if let Some(v) = DEFAULTS_FREE.with(|f| f.get()) {
        return Some(v);
    }
    crate::pdfimport::storage_space().map(|(_, free)| free)
}

/// The set the data root's record says was given: 0 with no record, or with one that is no plain file of at most 64
/// bytes holding a number.
fn sticker_defaults_given() -> i64 {
    let Some(b) = read_file_max(&format!("{}/{STICKER_DEFAULTS_MARK}", store_root()), 64) else { return 0 };
    std::str::from_utf8(&b).ok().and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0)
}

/// The stickers that come with Grimoire (assets.rs STICKERS), written into the library once: from app_init, at every
/// start (sticker_defaults_write). How many were written.
pub fn sticker_defaults_at_start() -> usize {
    sticker_defaults_write(&crate::assets::STICKERS)
}

/// Writes those of `all` (set, name, file) whose set is higher than the data root's record says was given, each under
/// its own name (sticker_write_as, the writer sticker_write uses): nothing when the record says the highest set of
/// `all` or later. Unless STICKER_DEFAULTS_ROOM stays free on the storage after them, none is written and no record
/// (a storage that cannot tell its free space is written to: each write fails as any other would). One whose name the
/// folder already has, without regard to case, is left out (the entry there is left as it is, and no " 2" is made),
/// and once the library is full (STICKERS_MAX) the rest are. Then the record says `all`'s highest set, when no write
/// failed: a start that could not write one (the storage full) tries again at the next. Nothing here stops the start:
/// what failed is logged, and these lines name no sticker (sticker names are the user's). How many were written.
fn sticker_defaults_write(all: &[(i64, &str, &[u8])]) -> usize {
    let given = sticker_defaults_given();
    let set = all.iter().map(|d| d.0).max().unwrap_or(0);
    if given >= set {
        return 0;
    }
    let due: Vec<&(i64, &str, &[u8])> = all.iter().filter(|d| d.0 > given).collect();
    let need = due.iter().map(|d| d.2.len() as u64).sum::<u64>();
    if sticker_defaults_free().is_some_and(|free| free < need.saturating_add(STICKER_DEFAULTS_ROOM)) {
        qlog!("stickers: too little room on the storage for the ones that come with Grimoire: they are tried again at the next start");
        return 0;
    }
    let Ok(dir) = sticker_dir_made() else {
        qlog!("stickers: the ones that come with Grimoire are tried again at the next start");
        return 0;
    };
    // (looked at once: each one written is counted in as it goes)
    let mut names = names_taken();
    let mut have = stickers_list().len();
    let (mut wrote, mut named, mut full, mut failed) = (0usize, 0usize, 0usize, false);
    for (i, (_, name, bytes)) in due.iter().enumerate() {
        if taken(&names, name) {
            named += 1;
            continue;
        }
        if have >= STICKERS_MAX {
            // (none of the rest fits either)
            full = due.len() - i;
            break;
        }
        let ready = StickerReady { bytes: bytes.to_vec(), strokes: header_strokes(bytes).unwrap_or(0) as usize };
        match sticker_write_as(&dir, &ready, name) {
            Ok(()) => {
                wrote += 1;
                have += 1;
                names.push(format!("{name}{STICKER_EXT}").to_lowercase());
            }
            Err(e) => {
                failed = true;
                qlog!("stickers: one that comes with Grimoire was not written (%s)", sticker_err_name(e));
            }
        }
    }
    qlog!(
        "stickers: %d of the %d that come with Grimoire written (%d names taken already, %d past the library's cap)",
        wrote as i32,
        due.len() as i32,
        named as i32,
        full as i32
    );
    if failed {
        qlog!("stickers: the ones that come with Grimoire are tried again at the next start");
    } else if write_file_atomic(&format!("{}/{STICKER_DEFAULTS_MARK}", store_root()), format!("{set}\n").as_bytes()) != 0 {
        qlog!("stickers: the record that they were given was not written: they are tried again at the next start");
    }
    wrote
}

/// How many strokes a page file's header says it holds (version 1 and 2), None for anything else.
fn header_strokes(buf: &[u8]) -> Option<u32> {
    if buf.get(..4)? != b"QPG1" {
        return None;
    }
    let at = match u16::from_le_bytes(buf.get(4..6)?.try_into().ok()?) {
        1 => 16,
        2 => 20,
        _ => return None,
    };
    Some(u32::from_le_bytes(buf.get(at..at + 4)?.try_into().ok()?))
}

/// A sticker file's bytes read back as a group (clip_group_parse, later safe-to-copy chunks passed over), with no
/// links and no source whatever its `CLIP` chunk says, so placing it never adds a link. NewerPen when the page read
/// holds fewer strokes than its header says: page_parse leaves out a stroke of a tool this version does not have, and
/// a sticker placed so would have ink missing. TooLarge when drawing it would take more than STICKER_WORK_MAX. NotRead
/// for anything else that does not read: larger than STICKER_MAX_BYTES, not a page of version 1 or 2, no `CLIP` chunk
/// or one this version does not know (another format), a critical chunk after it, a box that is not the page's at the
/// origin over some of what it shows (its ink, or pixel art's white runs), more than STICKER_FLOORS_MAX floor markers
/// (a user layer's marker is one), a landing marker.
pub fn sticker_parse(buf: &[u8]) -> Result<Group, StickerErr> {
    if buf.len() > STICKER_MAX_BYTES {
        return Err(StickerErr::NotRead);
    }
    let ns = header_strokes(buf).ok_or(StickerErr::NotRead)?;
    let mut g = clip_group_parse(buf, true).ok_or(StickerErr::NotRead)?;
    if (g.strokes.len() as u64) < ns as u64 {
        return Err(StickerErr::NewerPen);
    }
    let ink = g.strokes.iter().filter(|s| sticker_shows(s)).fold(RECT_EMPTY, |b, s| rect_union(b, s.bbox));
    if g.box_ != (Rect { x: 0, y: 0, w: g.w, h: g.h }) || !rect_overlaps(ink, g.box_) {
        return Err(StickerErr::NotRead);
    }
    // (a user layer's marker is a floor marker, and counts with them: issue #408. A landing marker, which only a page's
    // writer puts last while its top layer is hidden, is in no group the lasso makes: clip_group_parse reads a
    // sticker's markers as written, and one holding a landing marker does not read.)
    if g.strokes.iter().filter(|s| s.ext[1] != 0 && is_floor_marker(s)).count() > STICKER_FLOORS_MAX
        || g.strokes.iter().any(|s| is_layer_marker(s) && s.ext[2] & LANDING_FLAG != 0)
    {
        return Err(StickerErr::NotRead);
    }
    if strokes_work_bound(&g.strokes, store_dpi()) > STICKER_WORK_MAX {
        return Err(StickerErr::TooLarge);
    }
    g.links.clear();
    g.src_nb.clear();
    g.src_pid = 0;
    Ok(g)
}

/// The sticker in file `file` of the folder (a name stickers_list gave), read: a plain file only (a link is not
/// followed), at most STICKER_MAX_BYTES.
pub fn sticker_read(file: &str) -> Result<Group, StickerErr> {
    if file.contains('/') || crate::fsview::part_refused(file.as_bytes()) || sticker_stem(file).is_none() {
        return Err(StickerErr::NotRead);
    }
    let buf = read_file_max(&format!("{}/{}", stickers_dir(), file), STICKER_MAX_BYTES).ok_or(StickerErr::NotRead)?;
    sticker_parse(&buf)
}

/// The storage layer Files writes with, opened on the storage that holds the data root (the Kindle's /mnt/us; off the
/// Kindle GRIMOIRE_STORAGE, or the folder around the data root when that is not inside it), so a sticker renamed or
/// trashed here is renamed or trashed as Files would, its trash record naming the path Files' Restore reads.
fn sticker_storage() -> Option<FsStorage> {
    let g = store_root();
    let root = crate::pdfimport::grimoire_rel()
        .and_then(|_| crate::pdfimport::storage_root())
        .or_else(|| std::path::Path::new(&g).parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()).map(str::to_string))?;
    FsStorage::open(&root, &g).ok()
}

/// Sticker `file`'s path on that storage, and its stat as it is now (what a write compares with before it acts).
fn sticker_at(st: &FsStorage, file: &str) -> Option<(StoragePath, FsStat)> {
    let p = st.grimoire_rel()?.join(STICKERS_DIR.as_bytes())?.join(file.as_bytes())?;
    let stat = st.stat(&p, false).ok()?;
    Some((p, stat))
}

/// What a rename did: the sticker's new file, or nothing (no name typed, or the name it had).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StickerRenamed {
    To(String),
    Unchanged,
}

/// Why a rename was refused: the toast, and whether the keyboard stays up with the name typed, to be changed (a name
/// the rules refuse, one taken), or closes (the sticker gone or changed, an import at work, a write that failed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickerRenameErr {
    pub text: String,
    pub keep_typing: bool,
}

/// Renames sticker `file` to `name` (the name shown: its file's is `name` and the extension it had), as Files'
/// Rename does (FsStorage::rename: never over an entry, only while it is the file listed): a name FAT cannot hold is
/// refused (fsview_name_check, Files' rules and words), and so is one another sticker has, compared without regard
/// to case (a rename of its own case goes through). Nothing typed, or the name it has: nothing done.
pub fn sticker_rename(file: &str, name: &str) -> Result<StickerRenamed, StickerRenameErr> {
    let refuse = |text: String, keep_typing: bool| Err(StickerRenameErr { text, keep_typing });
    let Some(stem) = sticker_stem(file).filter(|_| !file.contains('/')) else {
        // TRANSLATORS: a toast on the Stickers sheet: the sticker could not be renamed (gone since the sheet opened,
        // or the storage refused). One line.
        return refuse(tr("Couldn't rename.").to_string(), false);
    };
    if name.is_empty() || name == stem {
        return Ok(StickerRenamed::Unchanged);
    }
    let new_file = format!("{name}{}", &file[stem.len()..]);
    if name.len() > STICKER_NAME_MAX {
        return refuse(crate::browser::name_refusal(NameRule::TooLong, file.as_bytes(), new_file.as_bytes()), true);
    }
    // (the name shown by the folder's rules, as the list reads it: no dot or space at its end either, and then the
    // file's with its extension)
    let rule = fsview_name_check(stem.as_bytes(), name.as_bytes(), true).and_then(|_| fsview_name_check(file.as_bytes(), new_file.as_bytes(), false));
    if let Err(rule) = rule {
        return refuse(crate::browser::name_refusal(rule, file.as_bytes(), new_file.as_bytes()), true);
    }
    if crate::fsview::part_refused(name.as_bytes()) {
        return refuse(tr("Couldn't rename.").to_string(), true);
    }
    let own = file.to_lowercase();
    if names_taken().iter().any(|n| *n != own && *n == new_file.to_lowercase()) {
        // TRANSLATORS: a toast over the rename keyboard on the Stickers sheet: another sticker has the name typed
        // (compared without regard to capitals), and nothing is ever replaced. One line of about 1500 px at 44 px.
        return refuse(tr("That name is taken.").to_string(), true);
    }
    let Some(st) = sticker_storage() else { return refuse(tr("Couldn't rename.").to_string(), false) };
    let Some((p, stat)) = sticker_at(&st, file) else { return refuse(tr("Couldn't rename.").to_string(), false) };
    match st.rename(&p, &stat, new_file.as_bytes()) {
        Ok(_) => {
            qlog!("stickers: renamed one");
            Ok(StickerRenamed::To(new_file))
        }
        Err(FsWriteErr::Name(rule)) => refuse(crate::browser::name_refusal(rule, file.as_bytes(), new_file.as_bytes()), true),
        Err(FsWriteErr::Exists) => refuse(tr("That name is taken.").to_string(), true),
        Err(FsWriteErr::TooLong) => refuse(crate::browser::name_refusal(NameRule::TooLong, file.as_bytes(), new_file.as_bytes()), true),
        Err(e) => {
            qlog!("stickers: a rename was refused (%s)", &format!("{e:?}"));
            refuse(tr("Couldn't rename.").to_string(), false)
        }
    }
}

/// Moves sticker `file` to Grimoire's trash as Files' Delete does (FsStorage::trash: one rename beside its record,
/// never deleted, so Files' Trash lists it and restores it to grimoire/stickers). The trash entry's name.
pub fn sticker_trash(file: &str) -> Result<Vec<u8>, FsWriteErr> {
    if sticker_stem(file).is_none() || file.contains('/') {
        return Err(FsWriteErr::Refused);
    }
    let st = sticker_storage().ok_or(FsWriteErr::Refused)?;
    let (p, stat) = sticker_at(&st, file).ok_or(FsWriteErr::Changed)?;
    let entry = st.trash(&p, &stat)?;
    qlog!("stickers: one went to the trash");
    Ok(entry)
}

/// The trash as the texts that name Grimoire's folders name it ("grimoire/trash" on the Kindle).
pub fn sticker_trash_label() -> String {
    crate::pdfimport::own_folder_shown("trash")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DPI: f32 = 300.0;

    fn stroke(tool: ToolKind, pts: &[(f32, f32)], seed: u32) -> Box<Stroke> {
        let mut s = stroke_new(tool, &ToolParams::default(), seed);
        for &(x, y) in pts {
            stroke_append(&mut s, &PenSample { x, y, pressure: 0.6, ..Default::default() }, DPI);
        }
        s
    }

    // A group as the lasso lifts it from a 1000 x 800 page: a ballpoint line and a pencil one, a precise eraser's
    // mark scoped to the group's first floor (its marker first), and a link.
    fn lifted() -> Group {
        let mut erase = stroke(TOOL_ERASER, &[(320.0, 280.0), (320.0, 340.0)], 9);
        erase.ext[1] = 1;
        let strokes = vec![
            floor_marker_new(1),
            stroke(TOOL_BALLPOINT, &[(300.0, 300.0), (500.0, 320.0)], 11),
            stroke(TOOL_PENCIL, &[(310.0, 400.0), (450.0, 380.0)], 12),
            erase,
        ];
        let link = NavLink { pid: 3, seed: 77, has_area: true, area: Rect { x: 200, y: 200, w: 40, h: 40 }, ..Default::default() };
        let mut box_ = RECT_EMPTY;
        for s in strokes.iter().filter(|s| stroke_is_ink(s) && !is_floor_marker(s)) {
            box_ = rect_union(box_, s.bbox);
        }
        box_ = rect_union(box_, link.area);
        Group { w: 1000, h: 800, strokes, links: vec![link], zlinks: Vec::new(), box_, src_nb: "20261207-101010-ab12".into(), src_pid: 3, ink: 2, carried: 1 }
    }

    // A data root of the test's own (the store's root is the thread's).
    fn with_root(tag: &str) -> std::path::PathBuf {
        let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let r = base.join(format!("grimoire-stickers-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        assert_eq!(store_init(r.to_str().unwrap()), 0);
        r
    }

    // A sticker is the group moved to the origin by its ink's box, whole pixels, every point by the same amount; a
    // floor marker's points stay where they are; the links and the source go; the box is at the origin, the page its
    // size.
    #[test]
    fn group_moves_to_the_origin() {
        let g = lifted();
        let ink = rect_union(g.strokes[1].bbox, g.strokes[2].bbox);
        let sg = sticker_group(&g, DPI).unwrap();
        assert_eq!((sg.w, sg.h), (ink.w, ink.h));
        assert_eq!(sg.box_, Rect { x: 0, y: 0, w: ink.w, h: ink.h });
        assert!(sg.links.is_empty(), "links are not carried (the owner, 2026-12-07)");
        assert_eq!((sg.src_nb.as_str(), sg.src_pid), ("", 0));
        assert_eq!(sg.strokes.len(), g.strokes.len());
        // the marker untouched, bit for bit
        assert!(is_floor_marker(&sg.strokes[0]));
        for (a, b) in sg.strokes[0].pts.iter().zip(&g.strokes[0].pts) {
            assert_eq!((a.x.to_bits(), a.y.to_bits()), (b.x.to_bits(), b.y.to_bits()));
        }
        // every other point moved by (-ink.x, -ink.y), its ext kept (the eraser's layer)
        for k in 1..g.strokes.len() {
            for (a, b) in sg.strokes[k].pts.iter().zip(&g.strokes[k].pts) {
                assert_eq!((a.x, a.y), (b.x - ink.x as f32, b.y - ink.y as f32));
            }
            assert_eq!(sg.strokes[k].ext, g.strokes[k].ext);
        }
        // no ink: nothing to save
        let only_erase = Group { strokes: vec![g.strokes[3].clone()], ..g.clone() };
        assert!(sticker_group(&only_erase, DPI).is_none());
    }

    // Saved and read back: the very strokes of the sticker group, no links even when the selection had some, and the
    // file in the clipboard's layout with an empty source.
    #[test]
    fn round_trip() {
        let _root = with_root("stickers_round_trip");
        let g = lifted();
        assert_eq!(sticker_save(&g, None, DPI), Ok("Sticker 1".to_string()));
        let list = stickers_list();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].file.as_str(), list[0].name.as_str()), ("Sticker 1.qpg", "Sticker 1"));
        let back = sticker_read(&list[0].file).unwrap();
        let sg = sticker_group(&g, DPI).unwrap();
        assert_eq!(back.strokes.len(), sg.strokes.len());
        for (a, b) in back.strokes.iter().zip(&sg.strokes) {
            assert_eq!((a.tool, a.seed, a.ext, a.pts.len()), (b.tool, b.seed, b.ext, b.pts.len()));
            for (p, q) in a.pts.iter().zip(&b.pts) {
                assert_eq!((p.x, p.y), (q.x, q.y));
            }
        }
        assert!(back.links.is_empty());
        assert_eq!((back.src_nb.as_str(), back.src_pid, back.box_), ("", 0, sg.box_));
        assert_eq!((back.ink, back.carried), (2, 1));
        // the clipboard's reader takes the same bytes (the layout is the clipboard's)
        let bytes = std::fs::read(format!("{}/Sticker 1.qpg", stickers_dir())).unwrap();
        assert!(clipboard_parse(&bytes).is_some());
    }

    // Names: cleaned for FAT, "Sticker N" the first free N, a taken name numbered " 2" on, compared without regard to
    // case; the list newest first, only plain *.qpg files whose names the zones take.
    #[test]
    fn names_and_list() {
        assert_eq!(sticker_name_clean("  a/b:c*d?e\"f<g>h|i\u{7}  "), "a-b-c-d-e-f-g-h-i-");
        assert_eq!(sticker_name_clean("..hidden. "), "hidden");
        assert_eq!(sticker_name_clean(" . "), "");
        // what draws as nothing or turns text goes (as from a PDF's name: upload.rs), on the tile and in Rename too
        assert_eq!(sticker_name_clean("Star\u{202e}gpj.\u{200b}exe"), "Stargpj.exe");
        assert_eq!(sticker_name_clean("\u{2066}\u{feff}\u{200d} Moon \u{2069}"), "Moon");
        assert_eq!(sticker_name_clean("\u{200b}\u{2060}"), "");
        assert_eq!(sticker_name_clean("a\u{2028}b"), "a b");
        assert_eq!(sticker_name_shown("Star\u{202e}gpj.\u{200b}exe"), "Stargpj.exe");
        assert_eq!(sticker_name_shown("Star 2"), "Star 2");
        let long = "é".repeat(80);
        let c = sticker_name_clean(&long);
        assert!(c.len() <= STICKER_NAME_MAX && c.chars().all(|ch| ch == 'é'));
        let names: Vec<String> = ["sticker 1.qpg", "STAR.QPG", "star 2.qpg", "Sticker 3.qpg"].iter().map(|s| s.to_lowercase()).collect();
        assert_eq!(sticker_free_name(&names, None).as_deref(), Some("Sticker 2"));
        assert_eq!(sticker_free_name(&names, Some("Star")).as_deref(), Some("Star 3"));
        assert_eq!(sticker_free_name(&names, Some("Moon")).as_deref(), Some("Moon"));
        assert_eq!(sticker_free_name(&names, Some(" ... ")).as_deref(), Some("Sticker 2"));
        let full: Vec<String> = std::iter::once("x.qpg".to_string()).chain((2..=99).map(|n| format!("x {n}.qpg"))).collect();
        assert_eq!(sticker_free_name(&full, Some("X")), None);

        let _root = with_root("stickers_names");
        let g = lifted();
        assert_eq!(sticker_save(&g, None, DPI).as_deref(), Ok("Sticker 1"));
        assert_eq!(sticker_save(&g, Some("Star"), DPI).as_deref(), Ok("Star"));
        assert_eq!(sticker_save(&g, Some("STAR"), DPI).as_deref(), Ok("STAR 2"));
        assert_eq!(sticker_save(&g, None, DPI).as_deref(), Ok("Sticker 2"));
        let dir = stickers_dir();
        // what is not listed: a dot-name, another extension, a folder, a link
        std::fs::write(format!("{dir}/.hidden.qpg"), b"x").unwrap();
        std::fs::write(format!("{dir}/notes.txt"), b"x").unwrap();
        std::fs::create_dir(format!("{dir}/Folder.qpg")).unwrap();
        std::os::unix::fs::symlink(format!("{dir}/Star.qpg"), format!("{dir}/Link.qpg")).unwrap();
        // the order: newest first; equal times, the higher name first
        let t = |f: &str, s: i64| {
            let c = std::ffi::CString::new(format!("{dir}/{f}")).unwrap();
            let tv = [libc::timeval { tv_sec: s as _, tv_usec: 0 }; 2];
            // SAFETY: a NUL-terminated path and two timevals.
            assert_eq!(unsafe { libc::utimes(c.as_ptr(), tv.as_ptr()) }, 0);
        };
        t("Sticker 1.qpg", 1_700_000_100);
        t("Star.qpg", 1_700_000_300);
        t("STAR 2.qpg", 1_700_000_200);
        t("Sticker 2.qpg", 1_700_000_100);
        let names: Vec<String> = stickers_list().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Star", "STAR 2", "Sticker 2", "Sticker 1"]);
        // a file of another case is still the sticker's name
        assert!(sticker_read("Star.qpg").is_ok());
        assert_eq!(sticker_read("../Star.qpg").err(), Some(StickerErr::NotRead));
        assert_eq!(sticker_read("Link.qpg").err(), Some(StickerErr::NotRead));
        assert_eq!(sticker_read("Gone.qpg").err(), Some(StickerErr::NotRead));
    }

    // The caps (the owner, 2026-12-07): 500 stickers, and a sticker past 4 MiB (or the clipboard's strokes) is not
    // saved; nothing is written either way.
    #[test]
    fn caps() {
        let _root = with_root("stickers_caps");
        let g = lifted();
        let dir = stickers_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = sticker_bytes(&sticker_group(&g, DPI).unwrap()).unwrap();
        for n in 0..STICKERS_MAX {
            std::fs::write(format!("{dir}/s{n}.qpg"), &bytes).unwrap();
        }
        assert_eq!(sticker_save(&g, None, DPI), Err(StickerErr::Full));
        assert_eq!(stickers_list().len(), STICKERS_MAX);
        std::fs::remove_file(format!("{dir}/s0.qpg")).unwrap();
        assert!(sticker_save(&g, None, DPI).is_ok());
        assert_eq!((STICKERS_MAX, STICKER_MAX_BYTES), (500, 4 << 20), "the owner's caps, 2026-12-07");
        // too large: three strokes of many points, together past 4 MiB (18 bytes a point)
        let pts: Vec<(f32, f32)> = (0..STICKER_MAX_BYTES / 18 / 2).map(|k| (100.0 + (k % 500) as f32, fmla((k / 500) as f32, 0.01, 100.0))).collect();
        let big = Group { strokes: (0..3).map(|k| stroke(TOOL_BALLPOINT, &pts, 5 + k)).collect(), ..g.clone() };
        assert_eq!(sticker_save(&big, None, DPI), Err(StickerErr::TooLarge));
        // a file past the cap is not read
        let mut huge = bytes.clone();
        huge.resize(STICKER_MAX_BYTES + 1, 0);
        assert_eq!(sticker_parse(&huge).err(), Some(StickerErr::NotRead));
    }

    // Save sticker in two steps (2.4: its naming keyboard comes between): sticker_prepare makes the bytes, and refuses
    // at once what would not be saved (nothing to save, too large, the library full); sticker_next_name is the name it
    // offers, the one sticker_write gives it with none; sticker_write writes it then under the name chosen, numbered
    // where taken, and again under another (a sticker made ready is kept until written), or refuses when the library
    // filled up in between. Nothing is written by sticker_prepare.
    #[test]
    fn a_sticker_made_ready_is_written_under_the_name_chosen() {
        let _root = with_root("stickers_ready");
        let g = lifted();
        let ready = sticker_prepare(&g, DPI).unwrap();
        assert_eq!(ready.strokes, sticker_group(&g, DPI).unwrap().strokes.len());
        assert!(stickers_list().is_empty(), "nothing written yet");
        assert_eq!(sticker_next_name().as_deref(), Some("Sticker 1"));
        assert_eq!(sticker_write(&ready, None).as_deref(), Ok("Sticker 1"));
        assert_eq!(sticker_next_name().as_deref(), Some("Sticker 2"));
        assert_eq!(sticker_write(&ready, Some("Moon")).as_deref(), Ok("Moon"));
        assert_eq!(sticker_write(&ready, Some("moon")).as_deref(), Ok("moon 2"));
        assert_eq!(sticker_write(&ready, Some("a/b")).as_deref(), Ok("a-b"));
        let back = sticker_read("Moon.qpg").unwrap();
        assert_eq!(back.strokes.len(), ready.strokes);
        assert_eq!(std::fs::read(format!("{}/Moon.qpg", stickers_dir())).unwrap(), std::fs::read(format!("{}/Sticker 1.qpg", stickers_dir())).unwrap());
        // refused at once
        assert_eq!(sticker_prepare(&Group::default(), DPI), Err(StickerErr::Empty));
        let dir = stickers_dir();
        let bytes = std::fs::read(format!("{dir}/Moon.qpg")).unwrap();
        for n in stickers_list().len()..STICKERS_MAX {
            std::fs::write(format!("{dir}/s{n}.qpg"), &bytes).unwrap();
        }
        assert_eq!(sticker_prepare(&g, DPI), Err(StickerErr::Full));
        // full in between: the write refuses, nothing written
        std::fs::remove_file(format!("{dir}/s{}.qpg", STICKERS_MAX - 1)).unwrap();
        let late = sticker_prepare(&g, DPI).unwrap();
        std::fs::write(format!("{dir}/late.qpg"), &bytes).unwrap();
        assert_eq!(sticker_write(&late, Some("Sun")), Err(StickerErr::Full));
        assert!(sticker_read("Sun.qpg").is_err());
    }

    // Sticker group sg's bytes in the clipboard's layout, sg changed by f first: what a sticker file made some other
    // way may say.
    fn bytes_as(sg: &Group, f: impl FnOnce(&mut Group)) -> Vec<u8> {
        let mut sg = sg.clone();
        f(&mut sg);
        clipboard_bytes(&sg).unwrap()
    }

    // What a sticker file may say: whatever links and source its CLIP chunk names (the open notebook's id, say), it
    // reads with none, so placing it adds no link (the clipboard's reader still sees them); its box is the page's at
    // the origin over some of its ink, or it does not read; and so with more than STICKER_FLOORS_MAX floor markers.
    #[test]
    fn a_sticker_reads_with_no_links_its_box_and_floors_checked() {
        let g = lifted();
        let sg = sticker_group(&g, DPI).unwrap();
        assert!(sticker_parse(&bytes_as(&sg, |_| {})).is_ok());
        let mut l = g.links[0];
        l.target.set("n:20261207-101010-ab12:p3");
        let linked = bytes_as(&sg, |x| {
            x.links = vec![l, NavLink { seed: 78, ..l }];
            x.src_nb = "20261207-101010-ab12".into();
            x.src_pid = 3;
        });
        let c = clipboard_parse(&linked).unwrap();
        assert_eq!((c.links.len(), c.src_nb.as_str(), c.src_pid), (2, "20261207-101010-ab12", 3), "the file names them");
        let back = sticker_parse(&linked).unwrap();
        assert!(back.links.is_empty());
        assert_eq!((back.src_nb.as_str(), back.src_pid), ("", 0));
        assert_eq!(back.strokes.len(), sg.strokes.len());
        // link text that is no link at all is passed over unread: a sticker has none
        let mut odd = linked.clone();
        let at = odd.windows(4).rposition(|w| w == b"n:20").unwrap();
        odd[at] = 0xff;
        assert!(clipboard_parse(&odd).is_none());
        assert!(sticker_parse(&odd).is_ok_and(|x| x.links.is_empty()));
        // the box: the page's, at the origin, over some ink
        let (w, h) = (sg.w, sg.h);
        for b in [Rect { x: 1, y: 0, w, h }, Rect { x: 0, y: -1, w, h }, Rect { x: 0, y: 0, w: w - 1, h }, Rect { x: 0, y: 0, w, h: h + 1 }, Rect { x: 0, y: 0, w: 20000, h: 20000 }] {
            assert_eq!(sticker_parse(&bytes_as(&sg, |x| x.box_ = b)).err(), Some(StickerErr::NotRead), "{b:?}");
        }
        let away = bytes_as(&sg, |x| {
            for s in x.strokes.iter_mut().filter(|s| !is_floor_marker(s)) {
                for p in s.pts.iter_mut() {
                    p.x += 5000.0;
                }
            }
        });
        assert_eq!(sticker_parse(&away).err(), Some(StickerErr::NotRead), "its ink away from its box");
        let no_ink = bytes_as(&sg, |x| x.strokes.retain(|s| !stroke_is_ink(s)));
        assert_eq!(sticker_parse(&no_ink).err(), Some(StickerErr::NotRead));
        // floors: STICKER_FLOORS_MAX markers read, one more does not (a dead marker, layer 0, is no floor)
        let floors = |n: usize| {
            bytes_as(&sg, |x| {
                x.strokes.retain(|s| !is_floor_marker(s));
                for k in 0..n {
                    x.strokes.insert(0, floor_marker_new(k as u8 + 2));
                }
                x.strokes.insert(0, floor_marker_new(0));
            })
        };
        assert_eq!(STICKER_FLOORS_MAX, 16);
        assert!(sticker_parse(&floors(STICKER_FLOORS_MAX)).is_ok());
        assert_eq!(sticker_parse(&floors(STICKER_FLOORS_MAX + 1)).err(), Some(StickerErr::NotRead));
        assert_eq!(sticker_parse(&floors(200)).err(), Some(StickerErr::NotRead));
        // a user layer's markers (issue #408) are floor markers: they count with the lasso's
        let layered = |n: usize, layers: usize| {
            bytes_as(&sg, |x| {
                x.strokes.retain(|s| !is_floor_marker(s));
                for k in 0..n {
                    x.strokes.insert(0, if k < layers { layer_marker_new(k as u8 + 2) } else { floor_marker_new(k as u8 + 2) });
                }
            })
        };
        assert!(sticker_parse(&layered(STICKER_FLOORS_MAX, 4)).is_ok_and(|x| x.strokes.iter().filter(|s| is_layer_marker(s)).count() == 4));
        assert_eq!(sticker_parse(&layered(STICKER_FLOORS_MAX + 1, 4)).err(), Some(StickerErr::NotRead));
        assert_eq!(sticker_parse(&layered(STICKER_FLOORS_MAX + 1, STICKER_FLOORS_MAX + 1)).err(), Some(StickerErr::NotRead));
        // a landing marker (a layer marker with LANDING_FLAG) is in no sticker: one does not read, last or not
        let landing = |last: bool| {
            bytes_as(&sg, |x| {
                let mut m = layer_marker_new(40);
                m.ext[2] |= LANDING_FLAG;
                if last {
                    x.strokes.push(m);
                } else {
                    x.strokes.insert(0, m);
                }
            })
        };
        assert_eq!(sticker_parse(&landing(true)).err(), Some(StickerErr::NotRead));
        assert_eq!(sticker_parse(&landing(false)).err(), Some(StickerErr::NotRead));
        // (the clipboard's reader, a page's, takes it out or makes it a layer marker, as for a page)
        assert!(clipboard_parse(&landing(false)).is_some_and(|c| !c.strokes.iter().any(|s| s.ext[2] & LANDING_FLAG != 0)));
    }

    // A sticker whose drawing would take more than STICKER_WORK_MAX (page.rs strokes_work_bound) is TooLarge, found
    // from its points before anything is drawn: a few broad charcoal strokes back and forth across a large box, a few
    // KB of file. The heaviest real page measured is well under the cap.
    #[test]
    fn a_sticker_too_heavy_to_draw_is_refused_before_it_draws() {
        let mut prm = ToolParams::default();
        tool_params_default(TOOL_CHARCOAL, &mut prm);
        (prm.size_min_mm, prm.size_max_mm) = (12.0, 12.0);
        let heavy = |n: usize| {
            let mut s = stroke_new(TOOL_CHARCOAL, &prm, 3);
            for k in 0..n {
                let x = if k % 2 == 0 { 50.0 } else { 3950.0 };
                stroke_append(&mut s, &PenSample { x, y: 50.0 + (k % 300) as f32 * 10.0, pressure: 1.0, ..Default::default() }, DPI);
            }
            let g = Group { w: 4000, h: 4000, strokes: vec![s], box_: Rect { x: 0, y: 0, w: 4000, h: 4000 }, ink: 1, ..Default::default() };
            clipboard_bytes(&g).unwrap()
        };
        let light = heavy(2);
        assert!(sticker_parse(&light).is_ok());
        let bytes = heavy(400);
        assert!(bytes.len() < 64 << 10);
        let mut out = None;
        assert_eq!(page_deserialize_quiet(&bytes, &mut out), 0);
        assert!(strokes_work_bound(&out.unwrap().strokes, store_dpi()) > STICKER_WORK_MAX);
        let t = std::time::Instant::now();
        assert_eq!(sticker_parse(&bytes).err(), Some(StickerErr::TooLarge));
        assert!(t.elapsed().as_secs() < 5, "refused from its points, not drawn");
        assert_eq!(sticker_err_text(StickerErr::TooLarge), "Too large for a sticker.");
    }

    // Rename (the Stickers sheet's Edit): through the storage layer, Files' rules for a name, a name another sticker
    // has refused without regard to case (the keyboard stays up), its own case changed, nothing typed or its own name
    // a rename of nothing. Delete: to Grimoire's trash with a record, and Files' Restore puts it back.
    #[test]
    fn rename_and_trash() {
        let root = with_root("stickers_rename");
        let g = lifted();
        assert_eq!(sticker_save(&g, None, DPI).as_deref(), Ok("Sticker 1"));
        assert_eq!(sticker_save(&g, None, DPI).as_deref(), Ok("Sticker 2"));
        let names = || stickers_list().into_iter().map(|e| e.name).collect::<Vec<_>>();
        let taken = Err(StickerRenameErr { text: "That name is taken.".into(), keep_typing: true });
        assert_eq!(sticker_rename("Sticker 2.qpg", "sticker 1"), taken);
        assert_eq!(sticker_rename("Sticker 2.qpg", "STICKER 1"), taken);
        assert_eq!(sticker_rename("Sticker 2.qpg", "Sticker 2"), Ok(StickerRenamed::Unchanged));
        assert_eq!(sticker_rename("Sticker 2.qpg", ""), Ok(StickerRenamed::Unchanged));
        let r = sticker_rename("Sticker 2.qpg", "a:b").unwrap_err();
        assert!(r.keep_typing && r.text == "Name can't contain :", "{r:?}");
        assert!(sticker_rename("Sticker 2.qpg", " Star").unwrap_err().keep_typing);
        assert!(sticker_rename("Sticker 2.qpg", "Star.").unwrap_err().keep_typing);
        assert!(sticker_rename("Sticker 2.qpg", &"x".repeat(STICKER_NAME_MAX + 1)).unwrap_err().keep_typing);
        let mut both = names();
        both.sort();
        assert_eq!(both, ["Sticker 1", "Sticker 2"], "nothing renamed");
        assert_eq!(sticker_rename("Sticker 2.qpg", "Star"), Ok(StickerRenamed::To("Star.qpg".into())));
        assert_eq!(sticker_rename("Star.qpg", "STAR"), Ok(StickerRenamed::To("STAR.qpg".into())), "its own case");
        let mut now = names();
        now.sort();
        assert_eq!(now, ["STAR", "Sticker 1"]);
        assert!(sticker_read("STAR.qpg").is_ok());
        assert_eq!(sticker_rename("Gone.qpg", "Moon").map_err(|e| e.keep_typing), Err(false));
        // to the trash, and back
        let entry = sticker_trash("STAR.qpg").unwrap();
        assert_eq!(names(), ["Sticker 1"]);
        assert!(root.join("trash").join(String::from_utf8(entry.clone()).unwrap()).join("STAR.qpg").is_file());
        assert_eq!(sticker_trash("STAR.qpg"), Err(FsWriteErr::Changed));
        let st = sticker_storage().unwrap();
        assert!(st.restore(&entry).is_ok());
        let mut back = names();
        back.sort();
        assert_eq!(back, ["STAR", "Sticker 1"]);
        // (the storage named from the environment, which other tests set: only its end is the test's)
        assert!(sticker_trash_label().ends_with("/trash"));
    }

    // Across versions: a sticker holding a stroke of a tool this version does not have is refused whole (the page
    // reader leaves such a stroke out, so the header's count is more than the strokes read); a tip variant it does not
    // know reads, its byte kept; a later version's safe-to-copy chunk after CLIP is passed over, a critical one or
    // another CLIP format refuses the file.
    #[test]
    fn later_versions() {
        let g = lifted();
        let mut sg = sticker_group(&g, DPI).unwrap();
        // an unknown tip variant of the ballpoint
        sg.strokes[1].ext[2] = (sg.strokes[1].ext[2] & 0xF0) | 0x0E;
        let bytes = sticker_bytes(&sg).unwrap();
        let back = sticker_parse(&bytes).unwrap();
        assert_eq!(back.strokes[1].ext[2] & 0x0F, 0x0E, "an unknown tip variant is kept as it is");
        // the first ink stroke's tool byte made 12 (a tool id past PAGE_TOOLS): after the header and the stroke count
        // (20 bytes) and the marker's record (64 bytes, its point count the last 4, then 18 bytes a point)
        let n0 = u32::from_le_bytes(bytes[20 + 60..20 + 64].try_into().unwrap()) as usize;
        let at = 20 + 64 + 18 * n0;
        let mut newer = bytes.clone();
        assert_eq!(newer[at], sg.strokes[1].tool.0 as u8);
        newer[at] = 12;
        assert_eq!(sticker_parse(&newer).err(), Some(StickerErr::NewerPen));
        // the clipboard's reader would have taken it, a stroke short
        assert_eq!(clipboard_parse(&newer).map(|g| g.strokes.len()), Some(sg.strokes.len() - 1));
        // a later chunk, safe to copy: read; critical: refused; the clipboard takes neither
        let chunk = |tag: &[u8; 4]| [&bytes[..], tag, &3u32.to_le_bytes(), b"abc"].concat();
        assert!(sticker_parse(&chunk(b"name")).is_ok());
        assert!(clipboard_parse(&chunk(b"name")).is_none());
        assert_eq!(sticker_parse(&chunk(b"NAME")).err(), Some(StickerErr::NotRead));
        assert_eq!(sticker_parse(&[&bytes[..], b"nam"].concat()).err(), Some(StickerErr::NotRead));
        // another CLIP format
        let clip = bytes.windows(4).rposition(|w| w == CLIP_TAG).unwrap();
        let mut other = bytes.clone();
        other[clip + 8] = 2;
        assert_eq!(sticker_parse(&other).err(), Some(StickerErr::NotRead));
        // not a page at all
        assert_eq!(sticker_parse(b"QPG9....").err(), Some(StickerErr::NotRead));
    }

    // The stickers that come with Grimoire (issue #470), in the order they are written, under the names the maintainer
    // gave them (names a sticker keeps as they are): each file reads with the sticker reader, every stroke its header
    // counts read, within the library's limits (STICKER_MAX_BYTES, STICKER_WORK_MAX).
    #[test]
    fn the_stickers_that_come_with_grimoire_read() {
        let _root = with_root("defaults_read");
        let names: Vec<&str> = crate::assets::STICKERS.iter().map(|(_, n, _)| *n).collect();
        assert_eq!(names, ["Apple", "Eye", "Flower Pot", "Fountain Pen", "Guitar"]);
        for (set, name, bytes) in crate::assets::STICKERS.iter() {
            assert_eq!(*set, 1, "{name}: 2.4's set");
            assert_eq!(sticker_name_clean(name), *name);
            assert!(bytes.len() <= STICKER_MAX_BYTES, "{name}: {} bytes", bytes.len());
            let g = sticker_parse(bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(Some(g.strokes.len() as u32), header_strokes(bytes), "{name}: every stroke read");
            assert!(g.strokes.iter().any(|s| sticker_shows(s)), "{name} shows something");
            let work = strokes_work_bound(&g.strokes, store_dpi());
            assert!(work <= STICKER_WORK_MAX, "{name}: work {work}");
        }
    }

    // Written once (issue #470): a fresh data root gets all five, as built in, newest first (the order written, turned
    // around), and the record; a second start writes none and touches none; one deleted afterwards is not written
    // again, nor is one renamed.
    #[test]
    fn the_stickers_that_come_with_grimoire_are_written_once() {
        let root = with_root("defaults_once");
        let names = || stickers_list().into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(sticker_defaults_at_start(), 5);
        assert_eq!(names(), ["Guitar", "Fountain Pen", "Flower Pot", "Eye", "Apple"]);
        for (_, name, bytes) in crate::assets::STICKERS.iter() {
            assert_eq!(std::fs::read(root.join(format!("stickers/{name}.qpg"))).unwrap(), *bytes, "{name}: its bytes");
        }
        assert_eq!(std::fs::read_to_string(root.join(STICKER_DEFAULTS_MARK)).unwrap(), "1\n");
        let before = stickers_list();
        assert_eq!(sticker_defaults_at_start(), 0, "a second start writes none");
        assert_eq!(stickers_list(), before, "and touches none");
        std::fs::remove_file(root.join("stickers/Eye.qpg")).unwrap();
        std::fs::rename(root.join("stickers/Apple.qpg"), root.join("stickers/Red.qpg")).unwrap();
        assert_eq!(sticker_defaults_at_start(), 0);
        assert_eq!(names(), ["Guitar", "Fountain Pen", "Flower Pot", "Red"], "deleted or renamed, it stays so");
        // (a record of a set below this version's, or one that is no number, is no record)
        std::fs::write(root.join(STICKER_DEFAULTS_MARK), "0\n").unwrap();
        assert_eq!(sticker_defaults_given(), 0);
        std::fs::write(root.join(STICKER_DEFAULTS_MARK), "x").unwrap();
        assert_eq!(sticker_defaults_given(), 0);
        std::fs::write(root.join(STICKER_DEFAULTS_MARK), "2\n").unwrap();
        assert_eq!((sticker_defaults_given(), sticker_defaults_at_start()), (2, 0), "a later version's set");
    }

    // A name the folder has already, in any case, is left as it is (issue #470): that sticker is not written, nor
    // numbered " 2", and the file there keeps its bytes; the others are written. A library with room for two takes two
    // (STICKERS_MAX) and the record is written all the same: what did not fit is not tried again.
    #[test]
    fn a_taken_name_or_a_full_library_leaves_one_out() {
        let mine = sticker_bytes(&sticker_group(&lifted(), DPI).unwrap()).unwrap();
        let root = with_root("defaults_taken");
        std::fs::create_dir_all(root.join("stickers")).unwrap();
        std::fs::write(root.join("stickers/apple.QPG"), &mine).unwrap();
        std::fs::create_dir_all(root.join("stickers/GUITAR.qpg")).unwrap();
        assert_eq!(sticker_defaults_at_start(), 3);
        assert_eq!(std::fs::read(root.join("stickers/apple.QPG")).unwrap(), mine, "left as it is");
        let mut files: Vec<String> = std::fs::read_dir(root.join("stickers")).unwrap().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        files.sort();
        assert_eq!(files, ["Eye.qpg", "Flower Pot.qpg", "Fountain Pen.qpg", "GUITAR.qpg", "apple.QPG"]);
        assert_eq!(sticker_defaults_given(), 1);
        let root = with_root("defaults_full");
        std::fs::create_dir_all(root.join("stickers")).unwrap();
        for i in 0..STICKERS_MAX - 2 {
            std::fs::write(root.join(format!("stickers/S{i}.qpg")), &mine).unwrap();
        }
        assert_eq!(sticker_defaults_at_start(), 2);
        assert_eq!(stickers_list().len(), STICKERS_MAX);
        assert!(root.join("stickers/Apple.qpg").is_file() && root.join("stickers/Eye.qpg").is_file());
        assert!(!root.join("stickers/Flower Pot.qpg").exists() && !root.join("stickers/Guitar.qpg").exists());
        assert_eq!(sticker_defaults_given(), 1, "the record: what did not fit is not tried again");
    }

    // A write that fails (the storage full) stops nothing and writes no record (issue #470): the next start writes what
    // is missing, and then the record.
    #[test]
    fn a_failed_write_is_tried_again_at_the_next_start() {
        let root = with_root("defaults_failed");
        crate::util::FAIL_WRITE_AT.with(|n| n.set(2)); // (the second write fails: Eye's)
        let wrote = sticker_defaults_at_start();
        crate::util::FAIL_WRITE_AT.with(|n| n.set(0));
        assert_eq!(wrote, 4);
        assert!(!root.join("stickers/Eye.qpg").exists() && !root.join(STICKER_DEFAULTS_MARK).exists());
        assert_eq!(sticker_defaults_at_start(), 1);
        assert_eq!(stickers_list().len(), 5);
        assert_eq!(sticker_defaults_given(), 1);
    }

    // Written unasked at a start, they must not take the room a page's save needs (issue #470): unless 16 MB
    // (STICKER_DEFAULTS_ROOM) stays free on the storage after them, none is written, nor the folder, nor the record,
    // and the next start with the room writes all five.
    #[test]
    fn too_little_room_on_the_storage_writes_none_until_there_is() {
        let root = with_root("defaults_room");
        let need = crate::assets::STICKERS.iter().map(|d| d.2.len() as u64).sum::<u64>();
        DEFAULTS_FREE.with(|f| f.set(Some(need + STICKER_DEFAULTS_ROOM - 1)));
        let wrote = sticker_defaults_at_start();
        assert!(!root.join("stickers").exists() && !root.join(STICKER_DEFAULTS_MARK).exists());
        DEFAULTS_FREE.with(|f| f.set(Some(need + STICKER_DEFAULTS_ROOM)));
        let then = sticker_defaults_at_start();
        DEFAULTS_FREE.with(|f| f.set(None));
        assert_eq!((wrote, then), (0, 5));
        assert_eq!(sticker_defaults_given(), 1);
    }

    // A later set (issue #470): a version that adds stickers puts them in a higher set, and a data root given set 1
    // gets only the new set's, so a set-1 sticker deleted stays deleted; the record then says the new set. A data root
    // never given any gets both sets.
    #[test]
    fn a_later_set_writes_only_its_own() {
        let [apple, eye, ..] = crate::assets::STICKERS;
        let later: [(i64, &str, &[u8]); 3] = [apple, eye, (2, "Star", eye.2)];
        let root = with_root("defaults_later");
        assert_eq!(sticker_defaults_at_start(), 5);
        std::fs::remove_file(root.join("stickers/Apple.qpg")).unwrap();
        assert_eq!(sticker_defaults_write(&later), 1);
        let names: Vec<String> = stickers_list().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Star", "Guitar", "Fountain Pen", "Flower Pot", "Eye"], "Apple stays deleted");
        assert_eq!(std::fs::read_to_string(root.join(STICKER_DEFAULTS_MARK)).unwrap(), "2\n");
        assert_eq!(sticker_defaults_write(&later), 0, "given");
        let _root = with_root("defaults_later_fresh");
        assert_eq!(sticker_defaults_write(&later), 3);
        assert_eq!(sticker_defaults_given(), 2);
    }
}

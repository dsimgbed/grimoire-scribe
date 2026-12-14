//! The file browser (the picker since 2.1.0-beta.2, Files since 2.2, issue #124; DESIGN.md 2.2, 2.8, 3.2 and
//! 3.6), hosted by the Library as a mode the way it hosts the Graph. Two modes. Pick mode: Library > New > From a
//! file... asks for a PDF or a folder of pictures; its root has four places (Import, Documents, Downloads, All
//! storage), the folders under them and, in them, the PDFs and folders a task can use: a tap on a folder enters
//! it, a tap on a PDF opens its card (the one place a tap offers choices: an import can be 400 pages, and the card
//! is the confirmation), a hold on a folder (or its `...`) opens the card that imports its pictures. The Import
//! place lists `grimoire/import` with a status on each row and a Look again row. Place mode (2.2): Files, opened
//! from the Library's Files card or the `files` action, where the user browses: its root adds Grimoire's own
//! places (Templates, Photos, Fonts, PDF copies, Trash) and the Kindle's fonts. Inside Grimoire's folders for the
//! user's files (import, templates, photos, fonts) a card renames a file or folder, with the rename keyboard, or
//! moves it to the trash after asking as the Library asks before a notebook goes (the font Settings names is not
//! deleted, and renamed it stays the font); the Trash place puts an entry back (Restore) and shows each entry's
//! size and the trash's own (issue #144), and its Empty trash chip deletes every entry it lists for good, after its
//! question, in a background job (2.3, issue #330: bgwork_empty.rs). After such a write the rows follow from the
//! listing held: the folder shown is not read again (a font renamed has its check's results and its setting follow, and
//! a notebook restored has the Library read: DESIGN.md says what each reads). A picture's card copies it into
//! Grimoire's templates or photos (Use as template, Use as photo: the copy job, bgwork_copy.rs), and the Templates and
//! Photos sheets' From a file... tile opens the picture pick (2.2, issue #146): pictures only, its card offering that
//! sheet's copy. A font's card copies it into Grimoire's fonts the same way (Add to fonts), and the Font sheet's Add a
//! font... opens the font pick (2.2, issue #161): fonts only, from the Kindle's own fonts folder first. A font is
//! listed here by its name, size and date: nothing in this file opens one, and a font copied in is used only once its
//! check has passed (userfonts.rs). Everything else is read only.
//!
//! Everything it reads of the storage goes through fsview.rs: the walk (no link anywhere, one device, Grimoire's
//! notebooks refused by identity, and in pick mode its PDFs and trash too), listings of names and kinds only in
//! slices of at most 20 ms, stats and book keys only for the rows on screen. The storage outside Grimoire's folders
//! is read only, here and in the jobs that follow a pick. No file or folder name reaches grimoire.log.
//!
//! The model (`Browser`'s rows, listing and statuses) needs no screen: the tests drive it with `list_now`.

use crate::bgwork_copy::{copy_refusal, copy_request, CopyFail, CopyTo};
use crate::bgwork_previews::{CoverTiles, TileShow, PREVIEW_H, PREVIEW_W};
use crate::fsview::*;
use crate::globalui::{gui_header, gui_margin};
use crate::home::{home_folder_ok, Home};
use crate::prelude::*;

// Hit ids.
const B_BACK: i32 = 1;
const B_ROW: i32 = 2;
const B_MORE: i32 = 3;
const B_PREV: i32 = 4;
const B_NEXT: i32 = 5;
const B_CARD_IMPORT: i32 = 6;
const B_CARD_OPEN: i32 = 7;
const B_CARD_PICTURES: i32 = 8;
const B_CARD_NOTEBOOK: i32 = 9;
const B_CARD_CANCEL: i32 = 10;
// Files (2.2): the path bar's crumbs (arg: the crumb's index in crumb_list), its Sort and Show chips, and a row of
// the Go to sheet (arg: its index in goto).
const B_CRUMB: i32 = 11;
const B_SORT: i32 = 12;
const B_SHOW: i32 = 13;
const B_GOTO: i32 = 14;
// A picture's card (#146): Use as template, Use as photo. (The ids are used by name only, here and by the runner,
// which taps `card.template` and `card.photo`: to move them, change the one number. No two ids may be equal.)
const B_CARD_TEMPLATE: i32 = 15;
const B_CARD_PHOTO: i32 = B_CARD_TEMPLATE + 1;
// Files (2.2, issue #144): a card's Rename and Delete (inside Grimoire's folders for the user's files), a trash
// entry's Restore, and the Delete question's Delete. They are numbered from a base of their own, away from the ids
// above: an id added after B_GOTO by another change does not meet them, and they all move by changing B_WRITE.
const B_WRITE: i32 = 40;
const B_CARD_RENAME: i32 = B_WRITE;
const B_CARD_TRASH: i32 = B_WRITE + 1;
const B_CARD_RESTORE: i32 = B_WRITE + 2;
const B_DELETE_YES: i32 = B_WRITE + 3;
// Files' View chip (2.2, issue #145): List or Covers. The ids of the Covers work are a block of their own, from 60:
// other Files work adds ids beside the ones above, and a hit id must be one thing only (a branch that finds a number
// taken moves its own).
const B_COVERS: i32 = 60;
const B_VIEW: i32 = B_COVERS;
// Home (2.2, issue #160): the Go to sheet's Home row; Set as home (the Go to sheet's is for the folder shown, a
// folder's card's for that folder); Reset home to Notebooks. A block of their own, from 80.
const B_HOME: i32 = 80;
const B_HOME_GO: i32 = B_HOME;
const B_HOME_SET: i32 = B_HOME + 1;
const B_HOME_RESET: i32 = B_HOME + 2;
// A font's card (2.2, issue #161): Add to fonts. This work's ids are numbered from 90 (the runner taps `card.add`).
const B_CARD_FONT: i32 = 90;
// Empty trash (2.3, issue #330): the Trash place's chip, and its question's Empty trash. A block of their own, from 100
// (the runner taps `empty` and `card.empty`).
const B_EMPTY: i32 = 100;
const B_EMPTY_YES: i32 = B_EMPTY + 1;
// Text notes (#405): Files' header button New text note. A block of its own, from 110 (the runner taps `newtext`).
const B_NEW_TEXT: i32 = 110;
// Selection (2.4, issue #481): the header's Select, a card's Select, the selection bar's chips (Select all or Select
// none, Delete, Restore, Delete for good, Done; Stop in Done's place while a batch is at work), and the questions'
// acts (Delete, Delete for good). A block of their own, from 120 (the runner taps `select`, `card.select`, `sel.all`,
// `sel.delete`, `sel.restore`, `sel.purge`, `sel.done`, `sel.stop`, `card.delete` and `card.purge`).
const B_SELECT: i32 = 120;
const B_CARD_SELECT: i32 = B_SELECT + 1;
const B_SEL_ALL: i32 = B_SELECT + 2;
const B_SEL_DELETE: i32 = B_SELECT + 3;
const B_SEL_RESTORE: i32 = B_SELECT + 4;
const B_SEL_PURGE: i32 = B_SELECT + 5;
const B_SEL_DONE: i32 = B_SELECT + 6;
const B_SEL_YES: i32 = B_SELECT + 7;
const B_PURGE_YES: i32 = B_SELECT + 8;
const B_SEL_STOP: i32 = B_SELECT + 9;
/// A batch's slice a tick (ms of the machine's clock): at least one item each, then as many as fit. On the Kindle one
/// item to the trash takes about 100 ms (its record and three folders synced), so a batch of many goes on a tick at a
/// time, the screen and the pens served between, rather than holding the UI for all of it.
const BATCH_SLICE_MS: u32 = 60;
/// How long a batch may go on once Files is left in a way that cannot wait (Grimoire quits or updates, the home folder
/// is lost): its items go on for at most this long more, then it stops, the items not reached left where they are.
const BATCH_LEAVE_MS: u32 = 1000;
/// Select all reads the stats of the rows it selects that the listing has not read (rows on screens never shown) for
/// at most this long at once, then on in the ticks: Delete and Restore wait until every item has its stat.
const SEL_SCAN_FIRST_MS: u32 = 30;

/// What a task can pick, or Files lists as usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKind {
    Pdf,
    PictureFolder,
    /// a picture file (.png, .jpg, .jpeg, .pgm, as templates take them)
    Picture,
    /// a font file (.ttf, .otf)
    Font,
    /// a text file (.md, .txt): Files opens it as a text note (textnote.rs, #405)
    Text,
}

/// Pick mode (a task asks for a file) or place mode (Files: the user browses).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowseMode {
    #[default]
    Pick,
    Place,
}

/// What the browser was asked for: the kinds it offers, its title (translated by the caller), the folder it opens
/// at (None: its root), its mode, and for the picture pick and the font pick the folder a file picked is copied
/// into (its card's one copy).
#[derive(Clone, Debug)]
pub struct PickSpec {
    pub kinds: &'static [PickKind],
    pub title: &'static str,
    pub start: Option<StoragePath>,
    pub mode: BrowseMode,
    pub to: Option<CopyTo>,
}

/// What the Library's settings say of Files (settings.ini files_card, files_sort, files_show), handed to the
/// browser as it opens. (files_view is not here: `Browser::set_view`.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilesPrefs {
    /// the Files card is in the Library (the root then has no "Show Files in Library" row)
    pub card: bool,
    /// FILES_SORT_NAMES's index
    pub sort: i32,
    /// FILES_SHOW_NAMES's index: 1 every file
    pub show: i32,
}

impl PickSpec {
    /// New notebook's From a file...: a PDF or a folder of pictures to import.
    pub fn import() -> PickSpec {
        PickSpec {
            kinds: &[PickKind::Pdf, PickKind::PictureFolder],
            // TRANSLATORS: the title of the file picker opened by New notebook's From a file... (the Library's header,
            // about 1400 px at 56 px).
            title: tr("Import a PDF or pictures"),
            start: None,
            mode: BrowseMode::Pick,
            to: None,
        }
    }

    /// Files, the place (2.2): every kind Grimoire can use, from its root.
    pub fn place() -> PickSpec {
        PickSpec {
            kinds: &[PickKind::Pdf, PickKind::PictureFolder, PickKind::Picture, PickKind::Font, PickKind::Text],
            title: tr("Files"),
            start: None,
            mode: BrowseMode::Place,
            to: None,
        }
    }

    /// The Templates or Photos sheet's From a file... (2.2, #146): a picture, copied into grimoire/templates or
    /// grimoire/photos.
    pub fn picture(to: CopyTo) -> PickSpec {
        PickSpec {
            kinds: &[PickKind::Picture],
            // TRANSLATORS: (also) the title of the file picker the Templates and Photos sheets' From a file... tile
            // opens, to pick a picture to copy in (the Library's header, about 1400 px at 56 px).
            title: tr("From a file..."),
            start: None,
            mode: BrowseMode::Pick,
            to: Some(to),
        }
    }

    /// The Font sheet's Add a font... (2.2, #161): a font file (.ttf, .otf), copied into grimoire/fonts, where it
    /// is checked as every font put there is before anything reads it.
    pub fn font() -> PickSpec {
        PickSpec {
            kinds: &[PickKind::Font],
            // TRANSLATORS: the last row of Settings > Font's list of your own fonts (a row of about 800 px at 44 px
            // in bold), and the title of the file picker it opens (the Library's header, about 1400 px at 56 px):
            // pick a font file anywhere on the Kindle, its own fonts folder too, and it is copied into
            // grimoire/fonts.
            title: tr("Add a font..."),
            start: None,
            mode: BrowseMode::Pick,
            to: Some(CopyTo::Fonts),
        }
    }
}

/// What a step of the picker says to its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserResult {
    None,
    /// Back at the picker's root: nothing picked
    Cancel,
    /// Import as notebook, on this PDF
    Pdf(StoragePath),
    /// Import pictures as notebook, on this folder
    Pictures(StoragePath),
    /// Open its notebook (the PDF's notes): this notebook's id
    OpenNotebook(String),
    /// the Import place's Look again row
    LookAgain,
    /// the root's "Show Files in Library" row: the host puts the Files card in the Library (files_card=1)
    ShowInLibrary,
    /// Files' Sort, Show or View chip changed `prefs` or the view: the host saves them (files_sort, files_show, and
    /// files_view from `Browser::view`)
    Prefs,
    /// A picture's Use as template or Use as photo (#146), or a font's Add to fonts (#161): the copy job was asked
    /// to copy it into this folder (the app's tick says when it ends); the picture pick, or the font pick, is done
    Copying(CopyTo),
    /// Files' Restore put this notebook (its id) back: the host reads the Library again at once
    NotebookBack(String),
    /// Home (2.2, issue #160), each for the host to do, which keeps the setting: the Go to sheet's Home row (go
    /// home, wherever it is); Set as home on this folder (the folder shown, from the Go to sheet, or a folder's
    /// card's); Reset home to Notebooks
    GoHome,
    SetHome(StoragePath),
    ResetHome,
    /// A text file's tap, or its card's Open (#405): the host opens it as a text note, which may write it when
    /// `writable` (inside Grimoire's folders for the user's files; not in documents, where Files renames and deletes
    /// only)
    OpenText(StoragePath, bool),
    /// Files' header button New text note: the host makes a note in grimoire/notes (this folder, as Files names it,
    /// None when Grimoire's folder is outside the storage) and opens it
    NewText(Option<StoragePath>),
}

/// What follows a refused act of a card (its toast said why): the keyboard stays up with the name, to be put right;
/// the folder is read again (the item changed since it was listed); or nothing more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Keyboard,
    Relist,
    Nothing,
}

/// Which act a storage write's refusal answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Rename,
    Trash,
    Restore,
}

/// The file or folder the rename keyboard is up for: its path, its stat when its card opened, and whether it is a
/// folder.
#[derive(Clone, Debug)]
struct Renaming {
    path: StoragePath,
    stat: FsStat,
    dir: bool,
}

/// The first control character in a name (U+0000 to U+001F, U+007F to U+009F: what the keyboard leaves out of a
/// text it is opened with, and what a name on the Kindle's storage should not hold), None for a name with none.
fn control_in(name: &[u8]) -> Option<u32> {
    String::from_utf8_lossy(name).chars().find(|c| c.is_control()).map(|c| c as u32)
}

/// What the screen says of a name the rules refuse (`fsview_name_check`'s first rule broken; `old` the name it had,
/// `new` the one typed).
pub fn name_refusal(rule: NameRule, old: &[u8], new: &[u8]) -> String {
    match rule {
        // TRANSLATORS: a toast over the rename keyboard in Files: the name holds something a name in Grimoire's
        // folders on the Kindle's storage cannot (%s: a character, one of / \ : * ? " < > |; a control character
        // written as U+0009; or the ending .sdr, which the Kindle's reader keeps for a book's own folder). One line
        // of about 1500 px at 44 px.
        NameRule::Char(c) => cformat!(tr("Name can't contain %s"), (c as char).to_string().as_str()),
        NameRule::Control => cformat!(tr("Name can't contain %s"), format!("U+{:04X}", control_in(new).unwrap_or(0)).as_str()),
        // TRANSLATORS: a toast over the rename keyboard in Files: the name typed begins or ends with a space. One line
        // of about 1500 px at 44 px.
        NameRule::LeadingSpace | NameRule::TrailingSpace => tr("Name can't start or end with a space.").to_string(),
        // TRANSLATORS: a toast over the rename keyboard in Files: the name typed begins with a dot (which hides a file)
        // or ends with one. One line of about 1500 px at 44 px.
        NameRule::LeadingDot | NameRule::TrailingDot => tr("Name can't start or end with a dot.").to_string(),
        NameRule::Extension => {
            let ext = old.iter().rposition(|&c| c == b'.').map_or(String::new(), |i| String::from_utf8_lossy(&old[i..]).into_owned());
            // TRANSLATORS: a toast over the rename keyboard in Files: a file's new name must end as its old one did
            // (%s: its extension with the dot, such as .png). One line of about 1500 px at 44 px.
            cformat!(tr("Keep the extension %s."), ext.as_str())
        }
        // TRANSLATORS: a toast in Files: the name is longer than a name can be there (255 bytes), or, as Rename is
        // tapped, longer than Grimoire's keyboard can hold to edit (95 bytes). One line of about 1000 px at 44 px.
        NameRule::TooLong => tr("Name too long.").to_string(),
        // (an empty name is no rename: the keyboard closes and nothing is done)
        NameRule::Empty => tr("Couldn't rename.").to_string(),
    }
}

/// What the screen says of a new name the rules allow and Grimoire's folders do not (fsview's allow-list): a name
/// ending in `.sdr` (the Kindle's reader keeps a book's data in such a folder, and no listing shows one), else a
/// name Grimoire keeps for itself there (`done` in `import`, where imports file their originals).
fn zone_refusal(new: &[u8]) -> String {
    if new.len() >= 4 && new[new.len() - 4..].eq_ignore_ascii_case(b".sdr") {
        return cformat!(tr("Name can't contain %s"), ".sdr");
    }
    tr("That name is taken.").to_string()
}

/// What the screen says of a storage write's refusal, and what follows it.
fn refusal(e: FsWriteErr, act: Act, old: &[u8], new: &[u8]) -> (String, Then) {
    let s = |t: &str| t.to_string();
    match (e, act) {
        (FsWriteErr::Changed, _) => (s(tr("File changed. Try again.")), Then::Relist),
        // TRANSLATORS: a toast in Files: an import is working on this file or folder (or the folder it is in), so it
        // is not renamed, moved to the trash or put back now. One line of about 1000 px at 44 px.
        (FsWriteErr::Busy, _) => (s(tr("Importing now.")), Then::Nothing),
        (FsWriteErr::Name(rule), _) => (name_refusal(rule, old, new), Then::Keyboard),
        // TRANSLATORS: a toast over the rename keyboard in Files: another file or folder in this folder has the name
        // typed (nothing is ever replaced), or Grimoire or the Kindle keeps that name for itself there. One line of
        // about 1500 px at 44 px.
        (FsWriteErr::Exists, Act::Rename) => (s(tr("That name is taken.")), Then::Keyboard),
        (FsWriteErr::TooLong, Act::Rename) => (s(tr("Path too long.")), Then::Keyboard),
        // (a place or a name the allow-list refuses: the typed name stays, to be changed)
        (FsWriteErr::Refused, Act::Rename) => (s(tr("Couldn't rename.")), Then::Keyboard),
        // TRANSLATORS: a toast in Files' Trash: the item could not go back, as every name it could take there (its
        // own, then with " 2" up to " 99"), or its notebook's id, is taken. One line of about 1500 px at 44 px.
        (FsWriteErr::Exists, Act::Restore) => (s(tr("Couldn't restore. Name taken.")), Then::Relist),
        // TRANSLATORS: a toast in Files' Trash: the folder the item came from is not there any more. One line of
        // about 1500 px at 44 px.
        (FsWriteErr::FolderGone, _) => (s(tr("Couldn't restore. Folder gone.")), Then::Nothing),
        // TRANSLATORS: a toast in Files: renaming the file or folder failed (grimoire.log says why). One line.
        (_, Act::Rename) => (s(tr("Couldn't rename.")), Then::Relist),
        // TRANSLATORS: a toast in Files: moving the file or folder to the trash failed (grimoire.log says why). One line.
        (_, Act::Trash) => (s(tr("Couldn't move to trash.")), Then::Relist),
        // TRANSLATORS: a toast in Files' Trash: the entry could not be put back (its record does not read, or the
        // place it names is not one Grimoire writes in). One line.
        (_, Act::Restore) => (s(tr("Couldn't restore.")), Then::Relist),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// a root row: Import, Documents, Downloads, All storage
    Place,
    Dir,
    Pdf,
    /// the Import place's last row
    Look,
    /// the root's last row while the Files card is not in the Library: "Show Files in Library"
    ShowCard,
    /// Files (2.2): a picture, a font, any other file (Show all), and a link (Show all: "link, not followed", never
    /// entered or opened)
    Picture,
    Font,
    Other,
    Link,
    /// an entry of Grimoire's trash, listed by the time in its name (a notebook by its name) with its size: never
    /// entered; a file's, a folder's or a notebook's card offers Restore alone (2.2, issue #144), a page has none
    Trashed,
    /// Files (#405): a text file (.md, .txt), which a tap opens as a text note
    Text,
}

/// A root row's place. Pick mode's root has Import, Documents, Downloads and All storage (the font pick's: the
/// Kindle's fonts in Import's place); place mode's has them all (Grimoire's and the Kindle's folders only when they
/// are there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlaceKind {
    Import,
    Documents,
    Downloads,
    Templates,
    Photos,
    Fonts,
    KindleFonts,
    PdfCopies,
    Trash,
    All,
    /// grimoire/notes, where New text note makes its notes (#405)
    Notes,
}

/// The root's places in order, each with its folder: in Grimoire's folder (`true`) or at the storage root (there by the
/// Kindle's name, or off the Kindle by the one its variable gives: `place_path`).
const PLACES: [(PlaceKind, bool, &str); 11] = [
    (PlaceKind::Import, true, "import"),
    (PlaceKind::Documents, false, "documents"),
    (PlaceKind::Downloads, false, "Downloads"),
    (PlaceKind::Notes, true, "notes"),
    (PlaceKind::Templates, true, "templates"),
    (PlaceKind::Photos, true, "photos"),
    (PlaceKind::Fonts, true, "fonts"),
    (PlaceKind::KindleFonts, false, "fonts"),
    (PlaceKind::PdfCopies, true, "PDFs"),
    (PlaceKind::Trash, true, "trash"),
    (PlaceKind::All, false, ""),
];

/// A root row's name for the runner's `files.item.NAME` (the label drawn is translated): English, and the Kindle's
/// folders by their own names.
fn place_name(k: PlaceKind) -> &'static str {
    match k {
        PlaceKind::Import => "Import",
        PlaceKind::Documents => "documents",
        PlaceKind::Downloads => "Downloads",
        PlaceKind::Templates => "Templates",
        PlaceKind::Photos => "Photos",
        PlaceKind::Fonts => "Fonts",
        PlaceKind::KindleFonts => "Kindle fonts",
        PlaceKind::PdfCopies => "PDF copies",
        PlaceKind::Trash => "Trash",
        PlaceKind::All => "All storage",
        PlaceKind::Notes => "Notes",
    }
}

/// Whether `p` is `base` or inside it, comparing names without regard to ASCII case (as a case-insensitive
/// storage finds them), name by name.
fn path_under(p: &StoragePath, base: &StoragePath) -> bool {
    let (pb, bb) = (p.as_bytes(), base.as_bytes());
    bb.is_empty() || (pb.len() >= bb.len() && pb[..bb.len()].eq_ignore_ascii_case(bb) && (pb.len() == bb.len() || pb[bb.len()] == b'/'))
}

/// What an Import place row says (its probe name in parentheses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowStatus {
    None,
    /// ("waiting")
    Waiting,
    /// ("importing")
    Importing(u32, u32),
    /// ("failed")
    Failed,
    /// ("imported")
    Imported,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: RowKind,
    /// the name as shown (UTF-8: a name that is not is never listed)
    pub name: String,
    pub path: StoragePath,
    place: Option<PlaceKind>,
    /// its place in the listing's entries (for its stat)
    ix: usize,
    pub stat: Option<FsStat>,
    /// its stat was asked for (a file gone since the listing never gets one, and is not asked again at every tick)
    stat_tried: bool,
    /// a folder's pictures: None until counted
    pub pictures: Option<usize>,
    /// a PDF's book key: None until read; Some("") when it could not be
    key: Option<String>,
    /// the notebook that holds this PDF (its id), once the key is known
    pub notebook: Option<String>,
    /// that notebook was found by a record of this file's size (not by the key alone): only the whole file can
    /// say it is the same, so the card offers Import as notebook as well, and the import gives the answer
    pub also_import: bool,
    pub status: RowStatus,
    /// Files (2.2): the name a row shows in place of its file's (a trashed notebook's own, a trashed file's from its
    /// record; None until looked up, "" when there is none), the time in a trash entry's name, whether the entry is a
    /// folder, and what fsview's trash listing read from its name
    title: Option<String>,
    when: i64,
    dir: bool,
    trash: Option<TrashEntry>,
    /// what the card's details say of the file beyond its size and date, once known without reading it here (a
    /// font's family, from its check's verdict): None until looked, "" for nothing
    detail: Option<String>,
    /// a trash entry's bytes, and the root's Trash row's (the whole trash), once the trash's size walk has them
    size: Option<u64>,
}

impl Row {
    fn new(kind: RowKind, name: &str, path: StoragePath) -> Row {
        Row {
            kind,
            name: name.to_string(),
            path,
            place: None,
            ix: usize::MAX,
            stat: None,
            stat_tried: false,
            pictures: None,
            key: None,
            notebook: None,
            also_import: false,
            status: RowStatus::None,
            title: None,
            when: 0,
            dir: kind == RowKind::Dir,
            trash: None,
            detail: None,
            size: None,
        }
    }
}

/// Which question the items selected have (2.4, issue #481): none, Delete (into the trash), Delete for good (in the
/// Trash place, the Empty trash job on them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SelAsk {
    #[default]
    None,
    Trash,
    Purge,
}

/// What a batch does to each item selected (2.4, issue #481): moves it to the trash, or puts a trash entry back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BatchAct {
    Trash,
    Restore,
}

/// What a batch did, item by item: moved (or put back), an import holds it, not the item listed (changed since it was
/// selected, or gone), a font Settings names (or the folder that holds one), refused or failed otherwise; and a trash
/// entry that held nothing to put back (removed, as Restore removes one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub done: usize,
    pub busy: usize,
    pub changed: usize,
    pub in_use: usize,
    pub failed: usize,
    pub nothing: usize,
    /// items not reached: the batch stopped as Files was left in a way that cannot wait (`batch_leave`)
    pub left: usize,
}

/// A batch at work on the items selected (2.4, issue #481), a slice a tick (`BATCH_SLICE_MS`), each item through the
/// one-item path (fsview's trash or restore, which check it and the imports again as they act).
struct Batch {
    act: BatchAct,
    /// the items, in the rows' order: path, stat when it was selected (None: the listing had not read it), and whether
    /// it was listed as a folder
    items: Vec<(StoragePath, Option<FsStat>, bool)>,
    next: usize,
    tally: Tally,
    /// the names of the folder shown's entries that went (into the trash, or back out of it), for the rows
    gone: Vec<Vec<u8>>,
    /// an item was not the item listed: the folder is read again at the end
    relist: bool,
    /// one item alone says what its own card would have said: its refusal's words, and where a Restore put it
    said: Option<String>,
    back_to: Option<String>,
    /// the notebooks Restore put back (the host reads the Library again)
    notebooks: Vec<String>,
    /// when it began, and when its staying notice was last asked (0: not yet)
    began: u32,
    notice_at: u32,
    /// how many items were selected (the toast's count; `items` grows by the Restores tried again)
    total: usize,
    /// Restore: the entries whose folder was gone, tried once more after the rest (a folder put back first), and
    /// whether that second round is under way
    retry: Vec<(StoragePath, Option<FsStat>, bool)>,
    retrying: bool,
    /// Restore: the Library was read once for the names taken (the first notebook's), and is kept up to date since
    listed: bool,
    /// a test hook: each item takes at least this long (ms), as on a slow storage (GRIMOIRE_FILES_ITEM_MS, sim)
    item_ms: u32,
    /// ended by its Stop: the items not reached are the owner's choice, not counted with the ones that could not be
    /// moved or restored (the log still counts them)
    stopped: bool,
}

/// The item card: what a PDF or a folder offers (popout.rs places it beside its row).
#[derive(Clone, Debug, Default)]
struct Card {
    /// the row (an index into rows) it is drawn beside, and the file it was opened for: its path and its stat then.
    /// When the rows are made again (a new order, Show) the card follows that file to its row, or closes; what it
    /// acts on is that file, checked against that stat.
    row: usize,
    path: StoragePath,
    stat: Option<FsStat>,
    /// Files' Go to sheet (2.2) in place of a row's card
    goto: bool,
    /// Set as home is offered (2.2, issue #160): as the card or the sheet opened, its folder (the card's, or the
    /// folder shown) was one that can be home, by the walk (`home_folder_ok`)
    home_ok: bool,
    /// the Delete question in place of the row's card (issue #144): `Delete "name"?`, asked as the Library asks it
    /// of a notebook, after the card's Delete and before anything is moved
    confirm: bool,
    /// the Empty trash question (2.3, issue #330), from the Trash place's chip: no row's; how many entries the place
    /// lists and their bytes, as it opened
    empty: bool,
    empty_n: usize,
    empty_bytes: u64,
    /// a question about the items selected (2.4, issue #481), in place of a row's card: their Delete (into the trash),
    /// or in the Trash place their Delete for good (`empty_n` and `empty_bytes` count them then)
    ask: SelAsk,
    /// the question: the card row whose tap opened it (the card's Delete, where the finger was; empty when no tap
    /// did), which the question's Delete is never drawn under; and where the question was when the app was last
    /// told it had been drawn (app_ask: it takes no answer before it has been shown), empty before
    opener: Rect,
    asked: Rect,
    rect: Rect,
    hits: HitList,
    /// the pointer went down inside it
    inside: bool,
    pressed: Option<Rect>,
}

#[derive(Default)]
pub struct Browser {
    pub open: bool,
    /// pick mode or place mode (Files), and the header's title
    pub mode: BrowseMode,
    title: &'static str,
    kinds: Vec<PickKind>,
    /// the picture pick's folder (PickSpec.to)
    to: Option<CopyTo>,
    /// the Library's settings for Files, as it opened (and as changed since)
    pub prefs: FilesPrefs,
    /// the rows were made from the listing (and, once ready, are the rows shown)
    built: bool,
    /// Files (2.2): the rows being made ready, stat-ed in slices for Sort by newest or size and then sorted, while
    /// the rows on screen stay as they are; how far their stats are
    next: Option<Vec<Row>>,
    next_from: usize,
    /// the Go to sheet's rows: label, folder, icon, and whether it is a place of the root
    goto: Vec<(String, StoragePath, IconKind, bool)>,
    /// where the path bar was drawn (the Go to sheet hangs from it), and the rows' names as last drawn (a probe's)
    path_bar: Rect,
    drawn: Vec<String>,
    /// None: the root's four rows; else the folder shown
    at: Option<StoragePath>,
    /// the folder the way in started at (a root row's), whose Back is the root's rows
    place_root: Option<StoragePath>,
    pub rows: Vec<Row>,
    storage: Option<FsStorage>,
    listing: Option<FsListing>,
    /// the listing is read, and the rows built
    ready: bool,
    capped: bool,
    pub too_long: usize,
    pub hidden: usize,
    /// listing began (now_ms), and the Loading notice asked
    loading_since: u32,
    loading_notice: bool,
    screen: usize,
    /// rows a screen, as last drawn (a card that follows its file goes to that file's screen)
    per_last: usize,
    hits: HitList,
    press: Press,
    pressed: Option<Hit>,
    pressed_rect: Option<Rect>,
    pressed_at: u32,
    card: Option<Card>,
    free: Option<(u64, u64)>,
    /// the notebooks, for "has notes"
    books: Vec<NotebookInfo>,
    /// the keys they hold and the records of their files (pdfimport::key_holders), read once for the picker's
    /// session
    book_keys: Option<Vec<crate::pdfimport::KeyHolder>>,
    /// the Import place's statuses are due (its rows were just built), and when they were last looked at: the
    /// PDF rows' when the import's progress changes, every row's every few seconds
    status_due: bool,
    status_at: u32,
    status_stamp: u32,
    /// how far the listing's entries of no known kind have been stat-ed (in slices, before the rows are built)
    stat_from: usize,
    /// the lift of a contact that opened the card by a hold is not a tap on anything; nor is a contact that came
    /// down on the Delete question before it had been shown (app_asked_seen)
    swallow: bool,
    /// where each row on screen was last drawn (a status or count that arrives redraws only that row)
    row_rects: Vec<(usize, Rect)>,
    /// where the rows (or Covers tiles) go, between the path band and the pager's rule, as last drawn: a finger
    /// swiped across it turns the page (`swipe_area`, 2.4, issue #440)
    list_area: Rect,
    /// something to say to the user once drawn (a toast)
    pub toast: Option<&'static str>,
    /// Files (2.2, issue #144): the rename keyboard, and the item it is up for
    kb: Keyboard,
    renaming: Option<Renaming>,
    /// the trash's size walk (the root's Trash row, the Trash place's rows), begun when first wanted and read a slice
    /// a tick; begun once (a trash that cannot be read gives no sizes), and again after each write
    sizes: Option<TrashSizes>,
    sizes_tried: bool,
    /// the fonts Settings names (issue #144): Classic's own font and its Bold file, each a path under grimoire/fonts
    /// as settings.ini keeps it ("" for none). The host's, noted before a card acts: Delete refuses such a file (and
    /// a folder that holds one), and Rename takes the names along
    pub fonts_named: [String; 2],
    /// a rename inside grimoire/fonts just done: the item's path under that folder before and after, for the host
    /// (`font_follows`: what its check found goes with it, and Settings has `fonts_named` as it is now)
    font_renamed: Option<(String, String)>,
    /// Covers (2.2, issue #145): Files' View setting (FILES_VIEW_NAMES's index: 1 Covers, the previews in a grid),
    /// set by the host once Files is open (`set_view`); the previews of the files on screen; the screen's width as
    /// last drawn (the grid's columns); since when a preview of the screen is being made, and whether the notice
    /// says so
    view: i32,
    covers: CoverTiles,
    aw: i32,
    making_since: Option<u32>,
    making_notice: bool,
    /// what each tile on screen was drawn saying under its name (the Import place's status), by its row
    tile_said: Vec<(usize, String)>,
    /// when the tiles were last drawn for the panel (the screen, or the tiles that had changed): COVERS_REFRESH_MS
    /// counts from it, by the tick's clock (a whole draw is timed by the tick after it: `tiles_drawn`)
    tiles_at: u32,
    tiles_drawn: bool,
    /// the tiles the last whole draw found changed since they were drawn before (a card opened or closed over
    /// them refreshes them with its own rect)
    tiles_stale: Rect,
    /// Home (2.2, issue #160) as settings.ini has it, given by the host once Files is open and whenever it changes
    /// (`set_home`): the folder that is home has no Back button and nothing further up for Back, and the Go to
    /// sheet and a folder's card offer Set as home and Reset home to Notebooks by it. A rename or a delete of the
    /// home folder, or of a folder it is in, done here: where home is now (Notebooks after a delete), for the host
    /// (`home_follows`)
    home: Home,
    home_moved: Option<Home>,
    /// Empty trash (2.3, issue #330): whether its chip was on the path bar as last drawn (it comes once the trash's
    /// size is known, and goes while the job runs: the bar is drawn again then), and whether the staying notice says
    /// the job is at work
    empty_drawn: bool,
    empty_notice: bool,
    /// Selection (2.4, issue #481): None while Files is not selecting; else the items selected, each by its path's
    /// bytes with its stat when it was selected (None when the listing had not read it yet: read as the batch reaches
    /// it). An item no longer listed leaves it; a folder entered, or the root, ends it
    sel: Option<std::collections::HashMap<Vec<u8>, Option<FsStat>>>,
    /// the selection bar as last drawn: its count, then each chip's word and whether it could be tapped
    sel_drawn: Vec<(String, bool)>,
    /// a batch at work on the items selected (Delete, Restore), a slice a tick
    batch: Option<Batch>,
    /// what the host does once a batch has ended in a tick (a notebook put back: the Library read again), taken by it
    pub done: Option<BrowserResult>,
    /// the batch's staying notice was asked (cleared at its end, or at the next tick once no batch is at work)
    batch_notice: bool,
    /// Select all is still reading the stats of the rows it selected: the row it reads next (Delete and Restore wait)
    sel_scan: Option<usize>,
}

/// Covers: while a screen's previews are still coming, the tiles that changed are drawn together at most once this
/// often (the staying notice's own interval, app.rs NOTICE_EVERY_MS); once the screen's set is complete, at once.
pub const COVERS_REFRESH_MS: u32 = 2000;

fn root_dir() -> Option<(String, String)> {
    let root = crate::pdfimport::storage_root()?;
    Some((root, store_root()))
}

pub(crate) fn is_pdf(n: &[u8]) -> bool {
    n.len() > 4 && n[n.len() - 4..].eq_ignore_ascii_case(b".pdf")
}

/// A text file Files opens as a text note (#405): `.md` or `.txt`.
pub(crate) fn is_text(n: &[u8]) -> bool {
    [b".md".as_slice(), b".txt"].iter().any(|e| n.len() > e.len() && n[n.len() - e.len()..].eq_ignore_ascii_case(e))
}

pub(crate) fn is_font(n: &[u8]) -> bool {
    [b".ttf".as_slice(), b".otf"].iter().any(|e| n.len() > e.len() && n[n.len() - e.len()..].eq_ignore_ascii_case(e))
}

/// Files' order (2.2) of two rows (is a folder, name, stat): folders before files; then by name
/// (name_cmp: accents folded, digit runs read as numbers), the newest first (sort 1), or the largest first (sort 2;
/// folders by name); ties by name. A row with no stat (a link, a file gone since its folder was read) comes after
/// those with one.
pub fn files_cmp(a: (bool, &str, Option<FsStat>), b: (bool, &str, Option<FsStat>), sort: i32) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if a.0 != b.0 {
        return if a.0 { Ordering::Less } else { Ordering::Greater };
    }
    let key = match sort {
        1 => b.2.map(|s| s.mtime).cmp(&a.2.map(|s| s.mtime)),
        2 if !a.0 => b.2.map(|s| s.size).cmp(&a.2.map(|s| s.size)),
        _ => Ordering::Equal,
    };
    key.then_with(|| name_cmp(a.1, b.1))
}

/// Sorts rows: `how` 0 by name, 1 and 2 as files_cmp (the newest or the largest first). Every row sort goes through
/// here: one sort in the binary (the Trash place keeps the order of fsview's trash listing).
fn sort_rows(rows: &mut [Row], how: i32) {
    rows.sort_by(|a, b| match how {
        0 => name_cmp(&a.name, &b.name),
        _ => files_cmp((a.kind == RowKind::Dir, &a.name, a.stat), (b.kind == RowKind::Dir, &b.name, b.stat), how),
    });
}

pub(crate) fn is_picture(n: &[u8]) -> bool {
    [b".png".as_slice(), b".jpg", b".jpeg", b".pgm"].iter().any(|e| n.len() > e.len() && n[n.len() - e.len()..].eq_ignore_ascii_case(e))
}

/// A size as the rows show it: "%d KB", "%.1f MB" or "%.1f GB".
pub fn size_label(b: u64) -> String {
    if b < 1 << 20 {
        // TRANSLATORS: a file's size in kilobytes, in the file picker's rows and cards (small text).
        cformat!(tr("%d KB"), ((b + 1023) >> 10).max(1) as i32)
    } else if b < 1 << 30 {
        // TRANSLATORS: a file's size in megabytes with one decimal ("14.2 MB"), in the file picker's rows and cards.
        cformat!(tr("%.1f MB"), b as f64 / (1u64 << 20) as f64)
    } else {
        // TRANSLATORS: a size in gigabytes with one decimal ("9.8 GB"), in the file picker's rows, cards and free space line.
        cformat!(tr("%.1f GB"), b as f64 / (1u64 << 30) as f64)
    }
}

/// A size as Empty trash says it (2.3, issue #330), in its question and in its toast: 0 KB for nothing, where a size
/// label rounds every size up to at least 1 KB; any other size as the rows show it.
pub(crate) fn empty_size(b: u64) -> String {
    if b == 0 {
        // TRANSLATORS: (also) Empty trash's question and its toast, for a size of nothing: "0 KB".
        cformat!(tr("%d KB"), 0)
    } else {
        size_label(b)
    }
}

fn u(v: f32) -> i32 {
    ui_px(v)
}

/// The free space line: free of the whole storage.
fn free_line(free: u64, total: u64) -> String {
    // TRANSLATORS: the file picker's free space line: free of the whole storage ("Free: 9.8 GB of 14.5 GB"), at 44 px, right-aligned.
    cformat!(tr("Free: %s of %s"), size_label(free).as_str(), size_label(total).as_str())
}

/// The longest the Go to sheet's tap waits for the storage root's folders.
const GOTO_MS: u32 = 200;

/// The storage root for the Go to sheet, read at once (the tap waits for it) and all of it within GOTO_MS by
/// `clock`: names and kinds, and a stat only for an entry whose kind the folder did not say. A root that takes
/// longer gives the folders read by then (All storage lists them all).
fn root_listing(st: &FsStorage, pick: bool, clock: &mut dyn FnMut() -> u32) -> Option<FsListing> {
    let mut l = FsListing::start(st, &StoragePath::root(), pick).ok()?;
    let t0 = clock();
    loop {
        let left = GOTO_MS.saturating_sub(clock().wrapping_sub(t0));
        if left == 0 || l.step_clocked(FS_SLICE_MS.min(left), clock) {
            break;
        }
    }
    for i in 0..l.entries.len() {
        if l.entries[i].kind == FsKind::Unknown {
            let left = GOTO_MS.saturating_sub(clock().wrapping_sub(t0));
            if !l.stat_clocked(i..i + 1, left, clock) {
                break;
            }
        }
    }
    Some(l)
}

// (how many times this thread asked for the Files card's free space, and began reading a folder: the tests')
#[cfg(test)]
thread_local! {
    pub static FREE_LINE_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static FOLDER_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The storage's free space as Files' root says it, for the Library's Files card (2.2); None with no storage to
/// tell (one statvfs of the storage root: nothing is listed).
pub fn files_free_line() -> Option<String> {
    #[cfg(test)]
    FREE_LINE_READS.with(|n| n.set(n.get() + 1));
    let (root, _) = root_dir()?;
    let c = std::ffi::CString::new(root).ok()?;
    // SAFETY: sv is written by statvfs before it is read; c is NUL-terminated.
    let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut sv) } != 0 {
        return None;
    }
    Some(free_line(sv.f_bavail as u64 * sv.f_frsize as u64, sv.f_blocks as u64 * sv.f_frsize as u64))
}

impl Browser {
    // ---- opening and listing ----

    /// The folder shown (None at the root): where a text note opened from it comes back to (#405).
    pub fn folder(&self) -> Option<StoragePath> {
        self.at.clone()
    }

    /// Files at folder `p` again, from its root, as `open` enters a spec's start (a place's folder entered as its
    /// row would be, so Back goes up to the root from it): Back from a text note (#405). False when it does not open.
    pub fn reopen_at(&mut self, p: StoragePath) -> bool {
        self.batch_stop();
        let from_root = self.rows.iter().any(|r| r.kind == RowKind::Place && r.path == p);
        let ok = self.enter(p, from_root, now_ms());
        self.list_now();
        ok
    }

    /// A text file's bytes, read through the walk (no link on the way, a plain file, never waited on), at most
    /// `max` + 1 of them (more says it is too large), with its absolute path: what a text note opens (#405). None
    /// when it does not open.
    pub fn read_text(&self, p: &StoragePath, max: usize) -> Option<(String, Vec<u8>)> {
        use std::io::Read;
        let fd = self.storage.as_ref()?.open_file(p, false).ok()?;
        let mut bytes = Vec::new();
        std::fs::File::from(fd).take(max as u64 + 1).read_to_end(&mut bytes).ok()?;
        let (root, _) = root_dir()?;
        Some((format!("{}/{}", root.trim_end_matches('/'), p.to_string_lossy()), bytes))
    }

    /// Opens the browser at its root with the Files card not in the Library (the tests'): open's.
    pub fn open_pick(&mut self, spec: PickSpec) -> bool {
        self.open(spec, FilesPrefs::default())
    }

    /// Opens the browser at its root, or at the spec's start when that opens, with the Library's settings for
    /// Files. False when there is no storage to browse.
    pub fn open(&mut self, spec: PickSpec, prefs: FilesPrefs) -> bool {
        self.batch_stop(); // (for safety: the host ends a batch as it leaves Files)
        self.covers.forget();
        *self = Browser::default();
        self.prefs = prefs;
        let Some((root, grimoire)) = root_dir() else { return false };
        // Files deletes into Grimoire's trash, which its Trash place empties (or the owner over USB). A trash removed
        // whole over USB is made again as Files opens, as every start makes it: without it each Delete (the Library's
        // too) would fail until Grimoire started again. Made only where nothing stands (a link there is left alone,
        // and refused later).
        if spec.mode == BrowseMode::Place {
            let _ = std::fs::create_dir(format!("{}/trash", grimoire.trim_end_matches('/')));
        }
        let Ok(st) = FsStorage::open(&root, &grimoire) else { return false };
        self.free = st.free_bytes().zip(st.total_bytes());
        self.storage = Some(st);
        self.kinds = spec.kinds.to_vec();
        self.mode = spec.mode;
        self.title = spec.title;
        self.to = spec.to;
        self.open = true;
        store_list(&mut self.books);
        self.show_root();
        if let Some(p) = spec.start {
            let from_root = self.rows.iter().any(|r| r.kind == RowKind::Place && r.path == p);
            if !self.enter(p, from_root, now_ms()) {
                self.toast = None; // (a start that does not open is the root, said by nothing)
            }
        }
        true
    }

    /// The walk's pick flag: pick mode also refuses Grimoire's PDFs and trash, which Files shows read only.
    /// Files' View setting (settings.ini files_view, FILES_VIEW_NAMES's index: 0 the list, 1 Covers), given by the
    /// host once Files is open and read back when the View chip changes it (`BrowserResult::Prefs`). It is the
    /// browser's own, not a field of `FilesPrefs`: a picker opened anywhere is a list, whatever it is given.
    pub fn set_view(&mut self, view: i32) {
        self.view = view.clamp(0, 1);
        if self.view == 0 {
            // (the list: the previews still queued are taken back; the one running ends by itself in seconds)
            self.covers.forget();
        }
    }

    pub fn view(&self) -> i32 {
        self.view
    }

    /// Home as settings.ini has it now (2.2, issue #160): the host's, given once Files is open and whenever the
    /// setting changes.
    pub fn set_home(&mut self, home: Home) {
        self.home = home;
    }

    /// Covers' previews held (the cache read, no job asked for) or let go: the host's, for a start's first screen at a
    /// home inside Files, until the user first reaches the main menu (2.2, issue #160). A new visit lets go by itself.
    pub fn hold_previews(&mut self, on: bool) {
        self.covers.hold(on);
    }

    /// The folder that is home, while home is inside Files and this is Files (a picker has no home).
    fn home_path(&self) -> Option<&StoragePath> {
        match &self.home {
            Home::Files(p) if self.mode == BrowseMode::Place => Some(p),
            _ => None,
        }
    }

    /// Whether the folder shown is the home folder: the screen then has no Back button, and where Back or Esc would
    /// go further up the host asks "Exit Grimoire?" (`at_home_root`), as at the Library's top. The path bar's parts
    /// still open the folders above.
    pub fn at_home(&self) -> bool {
        self.at.is_some() && self.at.as_ref() == self.home_path()
    }

    /// At the home folder with nothing over its rows (no card, no keyboard, no selection or batch: Back ends those
    /// first), and the folder still opens as a home (`home_folder_ok`, walked again now): Back and Esc have nothing to
    /// close and nowhere to go up to. A home folder gone or swapped while it was shown (over USB) is not: Esc goes up
    /// from it as from any folder that is gone.
    pub fn at_home_root(&self) -> bool {
        self.at_home() && self.card.is_none() && !self.kb.open && self.sel.is_none() && self.batch.is_none() && self.storage.as_ref().zip(self.at.as_ref()).is_some_and(|(st, p)| home_folder_ok(st, p))
    }

    /// Enters the folder `p` that is home (the host's: as Grimoire starts, the `home` action, the Go to sheet's Home
    /// row), from wherever Files is: checked first as a home is (`home_folder_ok`: Files' own walk, never the
    /// trash), then entered as a tap on it would be. False, with nothing changed and nothing said, when it is
    /// refused or gone: the host then goes to Notebooks, and says so.
    pub fn enter_home(&mut self, p: &StoragePath) -> bool {
        self.batch_stop();
        if !self.storage.as_ref().is_some_and(|st| home_folder_ok(st, p)) {
            return false;
        }
        // (a place of the root is entered as its row enters it: Back's way up from the folders in it ends there. Any
        // other folder as at a start, with no place the way in began at: the path bar reads the same however home was
        // reached, from the nearest place that holds it)
        let from_root = self.mode_places().iter().any(|&k| self.place_path(k).as_ref() == Some(p));
        let began = self.place_root.take();
        if !self.enter(p.clone(), from_root, now_ms()) {
            self.place_root = began;
            self.toast = None;
            return false;
        }
        keyboard_close(&mut self.kb);
        self.renaming = None;
        true
    }

    /// What the Go to sheet's Home row names: Notebooks, a Library folder by its own name, a folder of the storage
    /// by its own (a place of the root by the place's).
    fn home_name(&self) -> String {
        match &self.home {
            Home::Notebooks => tr("Notebooks").to_string(),
            Home::Library(f) => store_folder_leaf(f).to_string(),
            Home::Files(p) => match self.mode_places().iter().find(|&&k| self.place_path(k).as_ref() == Some(p)) {
                Some(&k) => Self::place_label(k).to_string(),
                None => p.split_last().map_or_else(String::new, |(_, n)| String::from_utf8_lossy(n).into_owned()),
            },
        }
    }

    /// The home rows of the Go to sheet (for the folder shown) and of a folder's card (for that folder), 2.2, issue
    /// #160. Set as home, unless the folder is home already or cannot be (`Card.home_ok`). Reset home to Notebooks:
    /// in the Go to sheet while home is anything else; on a card only on the folder that is home, where Set as home
    /// would be. None in a picker.
    fn home_rows(&self, card: &Card, rows: &mut Vec<(i32, i32, IconKind, String)>) {
        if self.mode != BrowseMode::Place {
            return;
        }
        let folder = if card.goto { self.at.as_ref() } else { Some(&card.path) };
        let is_home = folder.is_some() && folder == self.home_path();
        if card.home_ok && !is_home {
            // TRANSLATORS: a row of Files' Go to sheet (for the folder shown) and of a folder's card there, and of a
            // folder's menu in the Library: Grimoire opens at this folder from now on, each time it starts (a row
            // of about 800 px at 44 px in bold, on two lines at 34 px if it must).
            rows.push((B_HOME_SET, 0, IconKind::Home, tr("Set as home").to_string()));
        }
        let reset = if card.goto { self.home != Home::Notebooks } else { is_home };
        if reset {
            // TRANSLATORS: a row of Files' Go to sheet while a folder is set as home, and of the home folder's own
            // card or menu: Grimoire opens at the Library's top level again, as before a home was set (Notebooks as
            // translated in the notebook picker; a row of about 800 px at 44 px in bold, on two lines at 34 px if it
            // must).
            rows.push((B_HOME_RESET, 0, IconKind::Library, tr("Reset home to Notebooks").to_string()));
        }
    }

    fn pick(&self) -> bool {
        self.mode == BrowseMode::Pick
    }

    pub fn close(&mut self) {
        self.batch_stop();
        self.select_end();
        self.covers.forget();
        self.listing = None;
        self.sizes = None;
        self.storage = None;
        self.card = None;
        keyboard_close(&mut self.kb);
        self.renaming = None;
        self.open = false;
        self.rows = Vec::new();
    }

    fn import_path(&self) -> Option<StoragePath> {
        self.place_path(PlaceKind::Import)
    }

    /// A place's folder: in Grimoire's folder (when it is inside the storage) or at the storage root, where Documents,
    /// Downloads and the Kindle's fonts have the folder that GRIMOIRE_PLACE_DOCUMENTS, GRIMOIRE_PLACE_DOWNLOADS and
    /// GRIMOIRE_PLACE_FONTS name off the Kindle, when set (None, no such place, when set empty:
    /// `fsview_place_folder`). The labels and the runner's names stay the same.
    /// Grimoire's Notes folder as Files names it, where New text note makes its notes (#405; the new-note action's,
    /// 2.4): None when Grimoire's folder is outside the storage, or Files has not opened on one.
    pub fn notes_path(&self) -> Option<StoragePath> {
        self.place_path(PlaceKind::Notes)
    }

    fn place_path(&self, k: PlaceKind) -> Option<StoragePath> {
        let &(_, own, name) = PLACES.iter().find(|p| p.0 == k)?;
        if !own {
            return match k {
                PlaceKind::Documents => fsview_place_folder("GRIMOIRE_PLACE_DOCUMENTS", name),
                PlaceKind::Downloads => fsview_place_folder("GRIMOIRE_PLACE_DOWNLOADS", name),
                PlaceKind::KindleFonts => fsview_place_folder("GRIMOIRE_PLACE_FONTS", name),
                _ => StoragePath::new(name.as_bytes()),
            };
        }
        StoragePath::new(format!("{}/{name}", self.storage.as_ref()?.grimoire_rel()?.to_string_lossy()).as_bytes())
    }

    /// Whether this browser offers what an import takes (a PDF, a folder of pictures): the picture pick does not.
    fn imports(&self) -> bool {
        self.kinds.contains(&PickKind::Pdf) || self.kinds.contains(&PickKind::PictureFolder)
    }

    /// The root's places in this mode, in order. (The picture pick has no Import: that place is the imports', its rows
    /// their statuses and Look again. The font pick's first place is the Kindle's own fonts folder, where the fonts
    /// of its reader are: read only, as every place of a pick is, and no row where the Kindle has no such folder.)
    fn mode_places(&self) -> &'static [PlaceKind] {
        match self.mode {
            BrowseMode::Pick if self.kinds.contains(&PickKind::Font) => &[PlaceKind::KindleFonts, PlaceKind::Documents, PlaceKind::Downloads, PlaceKind::All],
            BrowseMode::Pick if !self.imports() => &[PlaceKind::Documents, PlaceKind::Downloads, PlaceKind::All],
            BrowseMode::Pick => &[PlaceKind::Import, PlaceKind::Documents, PlaceKind::Downloads, PlaceKind::All],
            BrowseMode::Place => &[
                PlaceKind::Import,
                PlaceKind::Documents,
                PlaceKind::Downloads,
                PlaceKind::Notes,
                PlaceKind::Templates,
                PlaceKind::Photos,
                PlaceKind::Fonts,
                PlaceKind::KindleFonts,
                PlaceKind::PdfCopies,
                PlaceKind::Trash,
                PlaceKind::All,
            ],
        }
    }

    /// Enters the folder `p` as a tap on it would (the tests'): false, with the toast, when the walk refuses it.
    pub fn go(&mut self, p: StoragePath) -> bool {
        let ok = self.enter(p, false, now_ms());
        self.list_now();
        ok
    }

    /// Reads the folder shown again (Look again: the scan may have moved files).
    pub fn relist(&mut self, now: u32) {
        self.card = None;
        match self.at.clone() {
            Some(p) => {
                let keep = self.screen;
                self.enter(p, false, now);
                self.list_now();
                self.screen = keep;
            }
            None => self.show_root(),
        }
    }

    fn show_root(&mut self) {
        self.covers.forget();
        self.select_end();
        self.at = None;
        self.place_root = None;
        self.listing = None;
        self.next = None;
        self.built = true;
        self.card = None;
        self.drop_press();
        self.screen = 0;
        self.capped = false;
        self.too_long = 0;
        self.hidden = 0;
        let mut rows = Vec::new();
        let pick = self.pick();
        let Some(st) = self.storage.as_ref() else { return };
        // Import and All storage always; every other place when its folder is there (and opens: a link is no place)
        for &k in self.mode_places() {
            let Some(p) = self.place_path(k) else { continue };
            let always = matches!(k, PlaceKind::Import | PlaceKind::All);
            if always || st.stat(&p, pick).is_ok_and(|s| s.mode & libc::S_IFMT as u32 == libc::S_IFDIR as u32) {
                let mut r = Row::new(RowKind::Place, place_name(k), p);
                r.place = Some(k);
                rows.push(r);
            }
        }
        // (the way to the Files card, hidden at first: in either mode, while it is not in the Library)
        if !self.prefs.card {
            rows.push(Row::new(RowKind::ShowCard, "Show Files in Library", StoragePath::root()));
        }
        self.rows = rows;
        self.ready = true;
        self.free = st.free_bytes().zip(st.total_bytes());
    }

    /// Enters folder `p` (a root row's place when `from_root`). False, with the toast "Couldn't open folder.", when
    /// the walk refuses it (a link, another device, one of Grimoire's own folders, gone).
    fn enter(&mut self, p: StoragePath, from_root: bool, now: u32) -> bool {
        let pick = self.pick();
        let Some(st) = self.storage.as_ref() else { return false };
        #[cfg(test)]
        FOLDER_READS.with(|n| n.set(n.get() + 1));
        // (the Trash place: its listing keeps the newest entries past the cap, so what was just deleted is listed)
        let trash = !pick && self.place_path(PlaceKind::Trash).is_some_and(|t| t == p);
        match if trash { FsListing::start_trash(st) } else { FsListing::start(st, &p, pick) } {
            Ok(l) => {
                if from_root {
                    self.place_root = Some(p.clone());
                }
                // (a visit begins: what the last asked for is forgotten, its queued previews with it)
                self.covers.forget();
                self.select_end();
                self.listing = Some(l);
                self.at = Some(p);
                self.rows = Vec::new();
                self.ready = false;
                self.built = false;
                self.next = None;
                self.card = None;
                self.drop_press();
                self.screen = 0;
                self.capped = false;
                self.too_long = 0;
                self.hidden = 0;
                self.loading_since = now;
                self.stat_from = 0;
                self.step_listing(FS_SLICE_MS);
                true
            }
            Err(_) => {
                // TRANSLATORS: a toast in the file picker: the folder tapped could not be opened (gone since it was
                // listed, or one Grimoire never opens). One line of about 1000 px at 44 px.
                self.toast = Some(tr("Couldn't open folder."));
                false
            }
        }
    }

    /// Reads the listing for at most `budget_ms`; the rows are built once it is read. An entry whose kind the
    /// directory did not say (d_type unknown) is its stat's, within the same budget a tick: thousands of them never
    /// hold the UI past the 20 ms rule.
    fn step_listing(&mut self, budget_ms: u32) {
        if self.built {
            return;
        }
        let Some(l) = self.listing.as_mut() else { return };
        let t0 = real_now_ms();
        if !l.step(budget_ms) {
            return;
        }
        while self.stat_from < l.entries.len() {
            if real_now_ms().wrapping_sub(t0) >= budget_ms {
                return;
            }
            let i = self.stat_from;
            if l.entries[i].kind == FsKind::Unknown {
                l.stat(i..i + 1, u32::MAX);
            }
            self.stat_from += 1;
        }
        self.build_rows();
    }

    /// The tests': the folder read to its end at once.
    pub fn list_now(&mut self) {
        while self.listing.is_some() && !self.built {
            self.step_listing(FS_SLICE_MS * 50);
        }
        while self.next.is_some() {
            self.sort_step(FS_SLICE_MS * 50);
        }
    }

    fn build_rows(&mut self) {
        let place = self.mode == BrowseMode::Place;
        let show_all = place && self.prefs.show == 1;
        let pdfs = self.kinds.contains(&PickKind::Pdf);
        let pictures = self.kinds.contains(&PickKind::Picture);
        let fonts = self.kinds.contains(&PickKind::Font);
        let texts = self.kinds.contains(&PickKind::Text) && self.at.as_ref().is_some_and(|p| self.texts_here(p));
        let (Some(l), Some(at)) = (self.listing.as_mut(), self.at.clone()) else { return };
        self.capped = l.capped;
        self.hidden = l.hidden;
        self.too_long = l.too_long;
        // (a kind d_type left unknown was its stat's: step_listing)
        let mut dirs: Vec<Row> = Vec::new();
        let mut files: Vec<Row> = Vec::new();
        let mut odd = 0;
        for (ix, e) in l.entries.iter().enumerate() {
            let Ok(name) = std::str::from_utf8(&e.name) else {
                odd += 1;
                continue;
            };
            // pick mode: folders and its kinds (PDFs, or pictures, or fonts); Files: all of them, and with Show all
            // every file and link. A font is a row by its name alone (.ttf, .otf): its file is not opened here
            let kind = match e.kind {
                FsKind::Dir => RowKind::Dir,
                FsKind::File if pdfs && is_pdf(&e.name) => RowKind::Pdf,
                FsKind::File if pictures && is_picture(&e.name) => RowKind::Picture,
                FsKind::File if fonts && is_font(&e.name) => RowKind::Font,
                FsKind::File if texts && is_text(&e.name) => RowKind::Text,
                FsKind::File if show_all => RowKind::Other,
                FsKind::Link if show_all => RowKind::Link,
                _ => continue,
            };
            // (a row whose path an import cannot keep, pdfimport::name_storable, is no row either: counted with the
            // odd names)
            if !crate::pdfimport::name_storable(name) {
                odd += 1;
                continue;
            }
            let Some(path) = at.join(&e.name) else { continue };
            let mut r = Row::new(kind, name, path);
            r.ix = ix;
            r.stat = e.stat;
            if kind == RowKind::Dir {
                dirs.push(r);
            } else {
                files.push(r);
            }
        }
        // (the links the listing left out, by name: Show all lists them, never entered or opened, within the listing's
        // cap of 5,000 rows; a full list of links may have left more out: "Showing the first 5000." either way)
        if show_all {
            self.capped |= l.links.len() >= FS_LIST_MAX;
            for n in &l.links {
                if dirs.len() + files.len() >= FS_LIST_MAX {
                    self.capped = true;
                    break;
                }
                let (Ok(name), Some(path)) = (std::str::from_utf8(n), at.join(n)) else { continue };
                if crate::pdfimport::name_storable(name) {
                    files.push(Row::new(RowKind::Link, name, path));
                }
            }
        }
        sort_rows(&mut dirs, 0);
        sort_rows(&mut files, 0);
        if odd > 0 || l.hidden > 0 {
            qlog!("files: %d names left out (links, refused folders, odd names, long paths: %d, %d of them odd)", (odd + l.hidden) as i32, l.hidden as i32, odd as i32);
        }
        if l.too_long > 0 {
            // TRANSLATORS: a toast in the file picker: some names in this folder are left out because their path
            // would be too long for Grimoire to hand to its import (one line).
            self.toast = Some(tr("Path too long."));
        }
        dirs.extend(files);
        self.built = true;
        if place && self.in_trash_place() {
            // Grimoire's trash, read only, in the order of fsview's trash listing (no stat)
            let rows = self.trash_rows();
            self.set_rows(rows);
            return;
        }
        if place && self.prefs.sort != 0 && !dirs.is_empty() {
            // (by newest or size: every row's stat first, in slices; the rows shown stay as they are meanwhile)
            self.next = Some(dirs);
            self.next_from = 0;
        } else {
            self.set_rows(dirs);
        }
    }

    /// Whether folder `p` lists its .md and .txt files as text notes (#405): anywhere outside Grimoire's own folder,
    /// and in its `notes`. Grimoire's other folders hold their own kinds (imports, templates, photos, fonts), and the
    /// README.txt Grimoire made each of them with is no note: there such a file is another file, as it was.
    fn texts_here(&self, p: &StoragePath) -> bool {
        match self.storage.as_ref().and_then(|st| st.grimoire_rel()) {
            Some(g) if path_under(p, g) => self.place_path(PlaceKind::Notes).is_some_and(|n| path_under(p, &n)),
            _ => true,
        }
    }

    /// Whether the folder shown is Grimoire's trash itself (Files lists its entries read only).
    fn in_trash_place(&self) -> bool {
        self.at.as_ref().is_some_and(|p| self.place_path(PlaceKind::Trash).is_some_and(|t| *p == t))
    }

    /// The trash's entries as rows, read and ordered by fsview's trash listing (`fsview_trash_entries`: the newest
    /// first by the time in each name, a name of no known form last): a file or folder of Grimoire's folders
    /// (`files-<stamp>-<4 hex>`, beside its record), a notebook (`<id>-<time>`) and a page (`<id>-p<page>-<time>`),
    /// each with the time in its name. A name of another form is listed as it is, with no time.
    fn trash_rows(&self) -> Vec<Row> {
        let (Some(l), Some(at)) = (self.listing.as_ref(), self.at.as_ref()) else { return Vec::new() };
        let ix: std::collections::HashMap<&[u8], usize> = l.entries.iter().enumerate().map(|(i, e)| (e.name.as_slice(), i)).collect();
        let mut rows = Vec::new();
        for t in fsview_trash_entries(&l.entries) {
            let Some(&i) = ix.get(t.name.as_slice()) else { continue };
            let e = &l.entries[i];
            if !matches!(e.kind, FsKind::Dir | FsKind::File) {
                continue;
            }
            let (Ok(name), Some(path)) = (std::str::from_utf8(&e.name), at.join(&e.name)) else { continue };
            if !crate::pdfimport::name_storable(name) {
                continue;
            }
            let mut r = Row::new(RowKind::Trashed, name, path);
            r.ix = i;
            r.dir = e.kind == FsKind::Dir;
            r.when = t.time;
            r.trash = Some(t);
            rows.push(r);
        }
        rows
    }

    /// A trash entry's name as Files shows it: a file's or folder's own name (the last part of where its record says
    /// it was, `FsStorage::trash_record`, read for the rows on screen only), a notebook's own name (its notebook.ini in
    /// the trash, Grimoire's own small file, opened through the walk as the listing was: no link on the way, a plain
    /// file, never waited on; the name cut as the store cuts one), a page's notebook's name, else "" (the entry's
    /// name shows).
    fn trash_title(&self, r: &Row) -> String {
        use std::io::Read;
        let Some(t) = r.trash.as_ref() else { return String::new() };
        match t.kind {
            TrashKind::Page => {
                let nb = self.books.iter().find(|b| b.id.as_str() == t.id.as_str());
                return nb.map_or(String::new(), |b| b.name.as_str().to_string());
            }
            TrashKind::File => {
                let rec = self.storage.as_ref().and_then(|st| st.trash_record(&t.name).ok());
                let name = rec.and_then(|rec| rec.from.split_last().map(|(_, n)| String::from_utf8_lossy(n).into_owned()));
                return name.filter(|n| crate::pdfimport::name_storable(n)).unwrap_or_default();
            }
            TrashKind::Other => return String::new(),
            TrashKind::Notebook => {}
        }
        let ini = r.path.join(b"notebook.ini").filter(|_| r.dir);
        let fd = ini.and_then(|p| self.storage.as_ref()?.open_file(&p, self.pick()).ok());
        let Some(fd) = fd else { return String::new() };
        let mut text = Vec::new();
        if std::fs::File::from(fd).take(16 << 10).read_to_end(&mut text).is_err() {
            return String::new();
        }
        String::from_utf8_lossy(&text)
            .lines()
            .find_map(|l| l.strip_prefix("name="))
            .map(|n| cut_at_bytes(n.trim(), STORE_NAME_LEN - 1).to_string())
            .unwrap_or_default()
    }

    /// The rows shown from now on (the Import place's Look again after them), from the first screen. A press on the
    /// rows before is dropped (its row number names another file now); an open card follows the file it was opened
    /// for to its row (and its screen), with what was read of it since, or closes when that file is not listed now.
    fn set_rows(&mut self, mut rows: Vec<Row>) {
        if self.in_import_place() && self.imports() {
            if let Some(at) = self.at.clone() {
                rows.push(Row::new(RowKind::Look, "Look again", at));
            }
        }
        self.drop_press();
        self.screen = 0;
        if let Some(mut c) = self.card.take() {
            let old = self.card_row(&c).cloned();
            let same = |r: &Row| r.path == c.path && c.stat.zip(r.stat).is_none_or(|(a, b)| (a.dev, a.ino) == (b.dev, b.ino));
            match rows.iter().position(same) {
                _ if c.goto || c.empty || c.ask != SelAsk::None => self.card = Some(c),
                Some(j) => {
                    if let Some(o) = old {
                        let stat = rows[j].stat.or(o.stat);
                        rows[j] = Row { stat, ..o };
                    }
                    c.row = j;
                    self.screen = j / self.per_last.max(1);
                    self.card = Some(c);
                }
                None => {}
            }
        }
        self.rows = rows;
        self.ready = true;
        self.status_due = true;
        self.sel_prune();
    }

    /// A press under way is let go of without acting (the rows under it changed).
    fn drop_press(&mut self) {
        self.pressed = None;
        self.pressed_rect = None;
    }

    /// The row the open card is for, while that row is still its file's (the Go to sheet and the Empty trash question
    /// have none).
    fn card_row(&self, c: &Card) -> Option<&Row> {
        self.rows.get(c.row).filter(|r| !c.goto && !c.empty && c.ask == SelAsk::None && r.path == c.path)
    }

    /// One slice of stats for the rows being made ready (Sort by newest or size, at most `budget_ms`); once each has
    /// its stat they are sorted and become the rows shown. True when they did.
    fn sort_step(&mut self, budget_ms: u32) -> bool {
        let t0 = real_now_ms();
        if let (Some(next), Some(l)) = (self.next.as_mut(), self.listing.as_mut()) {
            while self.next_from < next.len() {
                let r = &mut next[self.next_from];
                if r.ix != usize::MAX && r.stat.is_none() && !r.stat_tried {
                    if !l.stat(r.ix..r.ix + 1, budget_ms) {
                        return false; // (out of time: this row's stat at the next tick)
                    }
                    r.stat = l.entries.get(r.ix).and_then(|e| e.stat);
                    r.stat_tried = true;
                }
                self.next_from += 1;
                if real_now_ms().wrapping_sub(t0) >= budget_ms {
                    return false;
                }
            }
        }
        let Some(mut rows) = self.next.take() else { return false };
        let sort = self.prefs.sort;
        sort_rows(&mut rows, sort.clamp(0, 2));
        qlog!("files: %d rows sorted (%d) in %u ms", rows.len() as i32, sort, real_now_ms().wrapping_sub(t0));
        self.set_rows(rows);
        true
    }

    /// Sort or Show changed: the rows made again from the folder's listing (nothing is read again), and sorted.
    fn rebuild(&mut self) {
        if self.at.is_none() || !self.built {
            return; // (the root has no listing; a listing still being read builds with the new settings)
        }
        self.next = None;
        self.built = false;
        self.build_rows();
    }

    /// A card's act changed one entry of the folder shown (issue #144): the listing is told, and the rows are made
    /// again from it as Sort and Show make them. Nothing is read again: reading and stat-ing a folder of thousands at
    /// one go would hold the UI. `new` is the entry's new name, None when it is gone (into the trash, or back out of
    /// it). The rows keep what they had read of their files, and the screen stays where it was. False when the
    /// listing does not hold the entry (`reread` then reads the folder again, in its slices).
    fn entry_changed(&mut self, old: &[u8], new: Option<&[u8]>) -> bool {
        if !self.built {
            return false;
        }
        let (Some(l), Some(at)) = (self.listing.as_mut(), self.at.clone()) else { return false };
        let Some(i) = l.entries.iter().position(|e| e.name == old) else { return false };
        match new {
            Some(n) => l.entries[i].name = n.to_vec(),
            // (no row is made of this kind: build_rows and the trash's rows pass over it; its stat is known, so it
            // is never asked again)
            None => l.entries[i].kind = FsKind::Other,
        }
        // a row is its entry in the listing (`ix`): what the others had read stays theirs
        let had: std::collections::HashMap<usize, Row> = self.rows.iter().filter(|r| r.ix != usize::MAX && r.ix != i).map(|r| (r.ix, r.clone())).collect();
        // (the rows on screen meanwhile, should another order's stats take a tick more: without the item, or with
        // its new name)
        match new.and_then(|n| Some((std::str::from_utf8(n).ok()?, at.join(n)?))) {
            Some((name, path)) => {
                if let Some(r) = self.rows.iter_mut().find(|r| r.ix == i) {
                    r.name = name.to_string();
                    r.path = path;
                    r.detail = None;
                }
            }
            None => self.rows.retain(|r| r.ix != i),
        }
        let (keep, said) = (self.screen, self.toast.take());
        self.card = None;
        self.rebuild();
        if self.next.is_some() {
            self.sort_step(FS_SLICE_MS);
        }
        for r in self.rows.iter_mut().chain(self.next.iter_mut().flatten()) {
            if let Some(o) = had.get(&r.ix) {
                let stat = r.stat.or(o.stat);
                *r = Row { stat, ..o.clone() };
            }
        }
        self.screen = keep;
        self.toast = said;
        true
    }

    /// The folder shown read again from the storage, in the listing's slices (a tick at a time, with its notice):
    /// after an act that found the item changed, or that the listing could not follow. Never at one go. A folder
    /// that is itself gone gives way to the nearest one above that opens, as Back finds it.
    fn reread(&mut self) {
        self.card = None;
        match self.at.clone() {
            Some(p) => {
                let said = self.toast.take();
                if !self.enter(p, false, now_ms()) {
                    self.up(now_ms());
                }
                self.toast = said;
            }
            None => self.show_root(),
        }
    }

    fn in_import_place(&self) -> bool {
        self.at.as_ref().is_some_and(|p| self.import_path().is_some_and(|i| *p == i))
    }

    /// Under grimoire/import (the Import place or a folder in it), where rows carry statuses.
    fn under_import(&self) -> bool {
        match (self.at.as_ref(), self.import_path()) {
            (Some(p), Some(i)) => path_under(p, &i),
            _ => false,
        }
    }

    /// Whether the Import place (not a folder of it) is the screen: the staying notice stays off it, as its rows say it.
    pub fn import_place_up(&self) -> bool {
        self.open && self.in_import_place()
    }

    /// Up one level: false at the root rows (the host cancels).
    pub fn up(&mut self, now: u32) -> bool {
        if self.card.is_some() {
            self.card = None;
            return true;
        }
        let Some(mut at) = self.at.clone() else { return false };
        self.listing = None;
        // up to the first folder above that still opens (one renamed or deleted over USB is passed by), else the
        // root's rows: Back and Esc always leave
        loop {
            if self.place_root.as_ref() == Some(&at) {
                self.show_root();
                return true;
            }
            match at.split_last() {
                Some((parent, _)) => {
                    if self.enter(parent.clone(), false, now) {
                        return true;
                    }
                    at = parent;
                }
                None => {
                    self.show_root();
                    return true;
                }
            }
        }
    }

    // ---- what a row says ----

    /// The band under the header: the path line (100 px), in Files the path bar (120 px).
    fn band_h(&self) -> i32 {
        if self.mode == BrowseMode::Place {
            u(120.0)
        } else {
            u(100.0)
        }
    }

    fn per_page(&self, a_h: i32) -> usize {
        if self.in_covers() {
            let (cols, rows) = self.grid(a_h);
            return (cols * rows) as usize;
        }
        let top = u(190.0) + u(40.0) + self.band_h() + u(10.0);
        let room = a_h - top - u(170.0) - u(20.0);
        (room / u(150.0)).max(1) as usize
    }

    /// Whether the folder shown is in the Covers view (2.2): Files' View says so, inside a place, not the trash (which
    /// keeps its own list). The picker's pick mode and Files' root are always lists.
    fn in_covers(&self) -> bool {
        self.mode == BrowseMode::Place && self.view == 1 && self.at.is_some() && !self.in_trash_place()
    }

    /// The Covers grid's area (where the rows go) for a screen `aw` x `a_h`: its top, width and height.
    fn grid_room(&self, aw: i32, a_h: i32) -> (i32, i32, i32) {
        let top = u(190.0) + u(40.0) + self.band_h() + u(10.0);
        (top, aw - 2 * u(50.0), a_h - top - u(170.0) - u(20.0))
    }

    /// The Covers grid (columns, rows) for a screen `a_h` tall, as wide as last drawn (before the first draw, a page's
    /// shape): tiles of at least 440 x 520 px, a 300 x 400 preview and its name under it.
    fn grid(&self, a_h: i32) -> (i32, i32) {
        let aw = if self.aw > 0 { self.aw } else { a_h * 3 / 4 };
        let (_, w, h) = self.grid_room(aw, a_h);
        let gap = u(30.0);
        (((w + gap) / (u(440.0) + gap)).max(1), ((h + gap) / (u(520.0) + gap)).max(1))
    }

    /// The rect of the k-th tile of the screen in the Covers grid.
    fn tile_rect(&self, k: usize, aw: i32, a_h: i32) -> Rect {
        let (cols, rows) = self.grid(a_h);
        let (top, w, h) = self.grid_room(aw, a_h);
        let gap = u(30.0);
        let (tw, th) = ((w - (cols - 1) * gap) / cols, (h - (rows - 1) * gap) / rows);
        let (c, r) = (k as i32 % cols, k as i32 / cols);
        Rect::new(u(50.0) + c * (tw + gap), top + r * (th + gap), tw, th)
    }

    pub fn pages(&self, a_h: i32) -> usize {
        self.rows.len().div_ceil(self.per_page(a_h)).max(1)
    }

    fn place_label(k: PlaceKind) -> &'static str {
        match k {
            // TRANSLATORS: the file picker's first row, the folder Grimoire watches (grimoire/import): PDFs and pictures
            // dropped in it become notebooks. Also the first word of its path line (a row of 150 px at 44 px).
            PlaceKind::Import => tr("Import"),
            // TRANSLATORS: the file picker's row for the Kindle's documents folder (44 px in a row).
            PlaceKind::Documents => tr("Documents"),
            // TRANSLATORS: the file picker's row for the Kindle's Downloads folder (44 px in a row).
            PlaceKind::Downloads => tr("Downloads"),
            // TRANSLATORS: Files' row for grimoire/notes, where text notes are kept and New text note makes them (44 px
            // in a row of 150 px).
            PlaceKind::Notes => tr("Notes"),
            // TRANSLATORS: the file picker's row for the whole Kindle storage, less Grimoire's own notebooks (44 px in a row).
            PlaceKind::All => tr("All storage"),
            PlaceKind::Templates => tr("Templates"),
            PlaceKind::Photos => tr("Photos"),
            // TRANSLATORS: Files' row for grimoire/fonts, the fonts copied for Classic's text (44 px in a row of 150 px).
            PlaceKind::Fonts => tr("Fonts"),
            // TRANSLATORS: Files' row for the Kindle's own fonts folder (the fonts its reader uses), which Grimoire
            // only looks in (44 px in a row of 150 px).
            PlaceKind::KindleFonts => tr("Kindle fonts"),
            PlaceKind::PdfCopies => tr("PDF copies"),
            // TRANSLATORS: Files' row for grimoire/trash, where deleted notebooks and pages go (44 px in a row of 150 px).
            PlaceKind::Trash => tr("Trash"),
        }
    }

    /// A row's name as it is drawn.
    pub fn row_label(&self, r: &Row) -> String {
        match (r.kind, r.place) {
            (RowKind::Place, Some(k)) => Self::place_label(k).to_string(),
            // TRANSLATORS: the Import place's last row: it looks in grimoire/import for new files now (44 px in a row).
            (RowKind::Look, _) => tr("Look again").to_string(),
            // TRANSLATORS: the last row of the file picker's first screen (and of Files'): puts a Files card at the end
            // of the Library, which opens these places to browse (44 px in a row of about 1500 px).
            (RowKind::ShowCard, _) => tr("Show Files in Library").to_string(),
            (RowKind::Trashed, _) => r.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| r.name.clone()),
            _ => r.name.clone(),
        }
    }

    /// The second line of a row: a place's real path, a PDF's size and date, a folder's pictures, an Import row's status.
    pub fn row_sub(&self, r: &Row) -> String {
        match r.kind {
            RowKind::Place => match r.place {
                Some(PlaceKind::Import) => format!("{}", String::from_utf8_lossy(r.path.as_bytes())),
                Some(PlaceKind::All) => String::new(),
                // (the trash's size beside its path, once its walk is through: what its Empty trash frees; an empty
                // trash has none to say, where a size label would round it up to "1 KB")
                Some(PlaceKind::Trash) if r.size.is_some_and(|b| b > 0) => format!("{}, {}", r.path.to_string_lossy(), size_label(r.size.unwrap_or(0))),
                _ => String::from_utf8_lossy(r.path.as_bytes()).into_owned(),
            },
            RowKind::Look | RowKind::ShowCard => String::new(),
            RowKind::Pdf | RowKind::Dir if self.under_import() && r.status != RowStatus::None => self.status_text(&r.status),
            RowKind::Pdf | RowKind::Picture | RowKind::Font | RowKind::Other | RowKind::Text => self.row_sub_plain(r),
            // TRANSLATORS: Files with Show all: the second line of a row that is a link, which Grimoire never follows
            // (34 px, under the link's name).
            RowKind::Link => tr("link, not followed").to_string(),
            // (its size once the trash's walk has it, and the date in its name)
            RowKind::Trashed => {
                let mut parts = Vec::new();
                // (an entry that holds no bytes, an empty page file or a name of another form, shows no size)
                if let Some(b) = r.size.filter(|&b| b > 0) {
                    parts.push(size_label(b));
                }
                if r.when > 0 {
                    let mut day = String::new();
                    format_date_short(r.when, &mut day, 64);
                    parts.push(day);
                }
                parts.join(", ")
            }
            RowKind::Dir => match r.pictures {
                Some(n) if n > 0 => {
                    // TRANSLATORS: a folder in the file picker that holds pictures; %d is how many (small text under its name).
                    cformat!(ng_("%d picture", "%d pictures", n as i64), n as i32)
                }
                _ => String::new(),
            },
        }
    }

    fn status_text(&self, s: &RowStatus) -> String {
        match s {
            RowStatus::None => String::new(),
            // TRANSLATORS: a row of the Import place: this file is not imported yet (small text under its name).
            RowStatus::Waiting => tr("Waiting").to_string(),
            // TRANSLATORS: a row of the Import place while its PDF becomes a notebook: the page it is on, of how many.
            RowStatus::Importing(p, n) => cformat!(tr("Importing: page %d of %d"), *p as i32, *n as i32),
            // TRANSLATORS: a row of the Import place: this PDF could not become a notebook; %s is the log that says why.
            RowStatus::Failed => cformat!(tr("Couldn't import PDF (see %s)."), "grimoire.log"),
            // TRANSLATORS: a row of the Import place: this file became a notebook.
            RowStatus::Imported => tr("Imported").to_string(),
        }
    }

    fn status_key(s: &RowStatus) -> &'static str {
        match s {
            RowStatus::None => "",
            RowStatus::Waiting => "waiting",
            RowStatus::Importing(..) => "importing",
            RowStatus::Failed => "failed",
            RowStatus::Imported => "imported",
        }
    }

    /// The path's parts, each with the folder a tap on it opens: Files (its root: None), the place the folder is in,
    /// then the folders below it.
    fn crumb_list(&self) -> Vec<(String, Option<StoragePath>)> {
        let Some(at) = self.at.as_ref() else { return Vec::new() };
        let mut out = vec![(tr("Files").to_string(), None)];
        // the place: in Files the one the way in started at (Back goes up to it), else the one of this mode whose
        // folder holds this one, the nearest (All storage holds every one); the picker's path line always the nearest,
        // as before Files
        let places: Vec<(PlaceKind, StoragePath)> = self.mode_places().iter().filter_map(|&k| self.place_path(k).map(|p| (k, p))).collect();
        let started = self.place_root.as_ref().filter(|r| !self.pick() && path_under(at, r));
        let started = started.and_then(|r| places.iter().find(|(_, p)| p == r).cloned());
        let (k, base) = started
            .or_else(|| places.iter().filter(|(_, p)| path_under(at, p)).max_by_key(|(_, p)| p.as_bytes().len()).cloned())
            .unwrap_or((PlaceKind::All, StoragePath::root()));
        out.push((Self::place_label(k).to_string(), Some(base.clone())));
        let mut p = base;
        for c in at.components().skip(p.components().count()) {
            let Some(next) = p.join(c) else { break };
            out.push((String::from_utf8_lossy(c).into_owned(), Some(next.clone())));
            p = next;
        }
        out
    }

    /// The path line: Files, the place, then the folders below it.
    fn crumbs(&self) -> String {
        self.crumb_list().into_iter().map(|c| c.0).collect::<Vec<_>>().join(" > ")
    }

    // ---- the idle tick: stats, counts, keys and statuses for the rows on screen ----

    /// Rows on the current screen.
    fn visible(&self, a_h: i32) -> std::ops::Range<usize> {
        let per = self.per_page(a_h);
        let first = (self.screen * per).min(self.rows.len());
        first..(first + per).min(self.rows.len())
    }

    /// One tick of work: the listing read on, then (once it is read) one row's stat, picture count or book key,
    /// each at most a slice of 20 ms, the rows on screen only. Returns the rows (indices) that changed.
    pub fn work(&mut self, a_h: i32, now: u32) -> Vec<usize> {
        let mut changed = Vec::new();
        if self.next.is_some() {
            self.sort_step(FS_SLICE_MS);
            return changed;
        }
        if !self.ready {
            self.step_listing(FS_SLICE_MS);
            return changed;
        }
        let vis = self.visible(a_h);
        // stats first (they give a PDF its size and date), in one slice
        if let Some(l) = self.listing.as_mut() {
            let t0 = real_now_ms();
            for i in vis.clone() {
                let r = &mut self.rows[i];
                if matches!(r.kind, RowKind::Place | RowKind::Look | RowKind::ShowCard) || r.stat.is_some() || r.stat_tried || r.ix == usize::MAX {
                    continue;
                }
                if !l.stat(r.ix..r.ix + 1, FS_SLICE_MS) {
                    return changed; // (out of time: this row's stat at the next tick)
                }
                r.stat = l.entries.get(r.ix).and_then(|e| e.stat);
                r.stat_tried = true;
                changed.push(i);
                if real_now_ms().wrapping_sub(t0) >= FS_SLICE_MS {
                    return changed;
                }
            }
        }
        // Covers: the screen's PDFs, pictures and fonts looked up in the cache once their stats are in, and asked for
        // when it has nothing, each its own job, in the listed order; never another screen's (one turned away from
        // takes its queued jobs back)
        if self.in_covers() {
            let on: Vec<(StoragePath, FsStat)> = vis
                .clone()
                .filter_map(|i| {
                    let r = &self.rows[i];
                    matches!(r.kind, RowKind::Pdf | RowKind::Picture | RowKind::Font).then_some(())?;
                    Some((r.path.clone(), r.stat?))
                })
                .collect();
            self.covers.screen(&on);
            // (read from the cache, or asked for, a slice a tick: a screen back from another is read again)
            self.covers.step(FS_SLICE_MS);
        }
        // Files: a trash entry's name, a font's family (from its check's verdict), one a tick
        for i in vis.clone() {
            if self.rows[i].kind == RowKind::Trashed && self.rows[i].title.is_none() {
                let t = self.trash_title(&self.rows[i]);
                self.rows[i].title = Some(t);
                changed.push(i);
                return changed;
            }
        }
        // Files: the trash's sizes, a slice a tick, for the root's Trash row and the Trash place's rows on screen
        if self.sizes_step(vis.clone(), &mut changed) {
            return changed;
        }
        // picture counts, one folder a tick
        if self.kinds.contains(&PickKind::PictureFolder) {
            for i in vis.clone() {
                if self.rows[i].kind == RowKind::Dir && self.rows[i].pictures.is_none() {
                    let p = self.rows[i].path.clone();
                    let n = self.count_pictures(&p);
                    self.rows[i].pictures = Some(n);
                    if n > 0 {
                        changed.push(i);
                    }
                    return changed;
                }
            }
        }
        // book keys, one PDF a tick
        for i in vis {
            if self.rows[i].kind == RowKind::Pdf && self.rows[i].key.is_none() && self.rows[i].stat.is_some() {
                let p = self.rows[i].path.clone();
                let (key, size) = self.book_key(&p);
                let (nb, also) = self.notebook_of_key(&key, size);
                let r = &mut self.rows[i];
                r.notebook = nb;
                r.also_import = also;
                r.key = Some(key);
                if r.notebook.is_some() {
                    changed.push(i);
                }
                return changed;
            }
        }
        // the Import place's statuses: every row's when the rows are first known and then every 5 s (a folder's
        // lists it), the PDF rows' as soon as the import's progress changes (looked at at most once a second)
        if self.under_import() && (self.status_due || now.wrapping_sub(self.status_at) >= 1000) {
            let stamp = crate::pdfimport::import_progress_stamp();
            let all = self.status_due || now.wrapping_sub(self.status_at) >= 5000;
            if !all && stamp == self.status_stamp {
                return changed;
            }
            self.status_due = false;
            self.status_stamp = stamp;
            if all {
                self.status_at = now;
            }
            for i in self.visible(a_h) {
                if !all && self.rows[i].kind != RowKind::Pdf {
                    continue;
                }
                let s = self.status_of(i);
                if self.rows[i].status != s {
                    self.rows[i].status = s;
                    changed.push(i);
                }
            }
        }
        changed
    }

    /// The pictures a folder holds (counted through the walk).
    fn count_pictures(&self, p: &StoragePath) -> usize {
        let Some(st) = self.storage.as_ref() else { return 0 };
        let Ok(mut l) = FsListing::start(st, p, self.pick()) else { return 0 };
        let t0 = real_now_ms();
        while !l.step(FS_SLICE_MS) {
            if real_now_ms().wrapping_sub(t0) > 200 {
                break;
            }
        }
        l.entries.iter().filter(|e| matches!(e.kind, FsKind::File | FsKind::Unknown) && is_picture(&e.name)).count().min(STORE_MAX_PAGES + 1)
    }

    /// The notebook that holds a PDF of this key and size ("has notes"), and whether it was found by a record of
    /// that size. The notebooks' keys and records are read once for the picker's session (one small read each),
    /// not once a row, and no file is read whole here: a notebook whose record has this size is the PDF's and the
    /// card also offers the import (which compares the whole file); one without a record goes by the key, as
    /// before; one whose record is of another size was made from another file and does not count.
    fn notebook_of_key(&mut self, key: &str, size: u64) -> (Option<String>, bool) {
        use crate::pdfimport::{key_holders, key_match, KeyHolder, KeyMatch};
        if key.is_empty() {
            return (None, false);
        }
        let all = self.book_keys.get_or_insert_with(|| key_holders(&self.books, None));
        let of_key: Vec<KeyHolder> = all.iter().filter(|h| h.key == key).cloned().collect();
        match key_match(&of_key, size, None) {
            KeyMatch::SizeOnly(id) => (Some(id), true),
            KeyMatch::KeyOnly(id) | KeyMatch::Same(id) => (Some(id), false),
            KeyMatch::None => (None, false),
        }
    }

    /// A PDF's book key (KOReader's partial MD5, 12 reads of 1 KiB) and its size, from one descriptor; "" when
    /// the file cannot be read.
    fn book_key(&self, p: &StoragePath) -> (String, u64) {
        let Some(st) = self.storage.as_ref() else { return (String::new(), 0) };
        let Ok(fd) = st.open_file(p, self.pick()) else { return (String::new(), 0) };
        use std::os::fd::AsRawFd;
        // SAFETY: md is written by fstat before it is read; the descriptor is this function's.
        let mut md: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd.as_raw_fd(), &mut md) } != 0 {
            return (String::new(), 0);
        }
        (crate::md5::partial_md5_fd(fd.as_raw_fd()).unwrap_or_default(), md.st_size as u64)
    }

    /// What the Import place says of row `i`, from the marks, the queue and the attempts.
    fn status_of(&self, i: usize) -> RowStatus {
        let r = &self.rows[i];
        let in_import = self.in_import_place();
        let done_dir = self.at.as_ref().is_some_and(|p| {
            self.import_path().is_some_and(|ip| {
                let done = format!("{}/done", String::from_utf8_lossy(ip.as_bytes()));
                let pb = p.as_bytes();
                pb.len() >= done.len() && pb[..done.len()].eq_ignore_ascii_case(done.as_bytes()) && (pb.len() == done.len() || pb[done.len()] == b'/')
            })
        });
        match r.kind {
            RowKind::Pdf => {
                if done_dir {
                    return RowStatus::Imported;
                }
                let Some(s) = r.stat else { return RowStatus::None };
                use crate::pdfimport::ImportStatus as S;
                match crate::pdfimport::import_status(&String::from_utf8_lossy(r.path.as_bytes()), s.size, s.mtime) {
                    S::Waiting => RowStatus::Waiting,
                    S::Importing(p, n) => RowStatus::Importing(p, n),
                    S::Failed => RowStatus::Failed,
                    S::Imported => RowStatus::Imported,
                }
            }
            RowKind::Dir if in_import => {
                if r.name.eq_ignore_ascii_case("done") {
                    return RowStatus::Imported;
                }
                match r.pictures {
                    Some(n) if n > 0 => {
                        let abs = root_dir().map(|(root, _)| format!("{}/{}", root.trim_end_matches('/'), String::from_utf8_lossy(r.path.as_bytes())));
                        if abs.is_some_and(|p| crate::bgwork_template::folder_failed(&p)) {
                            RowStatus::Failed
                        } else {
                            RowStatus::Waiting
                        }
                    }
                    _ => RowStatus::None,
                }
            }
            _ => RowStatus::None,
        }
    }

    // ---- the item card ----

    /// A row's card, as a tap on a PDF or a hold on a folder opens it (the tests' too: it needs no screen).
    pub fn open_card(&mut self, row: usize) {
        if !self.has_card(row) {
            return;
        }
        let Some(r) = self.rows.get(row) else { return };
        // a PDF's book key is read now if the tick has not yet
        if r.kind == RowKind::Pdf && r.key.is_none() {
            let p = r.path.clone();
            let (key, size) = self.book_key(&p);
            let (nb, also) = self.notebook_of_key(&key, size);
            let r = &mut self.rows[row];
            r.notebook = nb;
            r.also_import = also;
            r.key = Some(key);
        }
        if self.rows[row].kind == RowKind::Dir && self.rows[row].pictures.is_none() && self.kinds.contains(&PickKind::PictureFolder) {
            let p = self.rows[row].path.clone();
            let n = self.count_pictures(&p);
            self.rows[row].pictures = Some(n);
        }
        // the row's stat, if the tick has not read it yet (its size and date are the details' first words)
        if self.rows[row].stat.is_none() && self.rows[row].ix != usize::MAX {
            if let Some(l) = self.listing.as_mut() {
                let ix = self.rows[row].ix;
                l.stat(ix..ix + 1, FS_SLICE_MS);
                self.rows[row].stat = l.entries.get(ix).and_then(|e| e.stat);
                self.rows[row].stat_tried = true;
            }
        }
        if self.mode == BrowseMode::Place && self.rows[row].detail.is_none() {
            let d = self.detail_of(row);
            self.rows[row].detail = Some(d);
        }
        // a PDF of the PDF copies: the notebook it was written from
        if self.rows[row].kind == RowKind::Pdf && self.rows[row].notebook.is_none() {
            if let Some(id) = self.mirror_notebook(row) {
                self.rows[row].notebook = Some(id);
            }
        }
        let r = &self.rows[row];
        // (a folder's card in Files offers Set as home when the walk reaches the folder as one that can be home)
        let home_ok = self.mode == BrowseMode::Place && r.kind == RowKind::Dir && self.storage.as_ref().is_some_and(|st| home_folder_ok(st, &r.path));
        self.card = Some(Card { row, path: r.path.clone(), stat: r.stat, home_ok, ..Default::default() });
    }

    /// Files' Go to sheet (2.2): Home (a row that goes there), every place of the root that is there, then the
    /// storage's other top folders, by name (each a row that opens it), then the folder shown as home, home back
    /// to Notebooks (`home_rows`), and Cancel.
    fn open_goto(&mut self) {
        let mut rows: Vec<(String, StoragePath, IconKind, bool)> = Vec::new();
        let pick = self.pick();
        let Some(st) = self.storage.as_ref() else { return };
        // (a top folder is no row of its own when a place is that folder, the whole path compared, or when it is
        // Grimoire's own folder, one name, and a place of this mode is in it: never a folder that only holds
        // Grimoire's, which is a folder of the storage as any other)
        let mut taken: Vec<Vec<u8>> = Vec::new();
        for &k in self.mode_places() {
            let Some(p) = self.place_path(k) else { continue };
            taken.push(p.as_bytes().to_ascii_lowercase());
            if PLACES.iter().any(|q| q.0 == k && q.1) {
                taken.extend(st.grimoire_rel().map(|g| g.as_bytes().to_ascii_lowercase()));
            }
            let always = matches!(k, PlaceKind::Import | PlaceKind::All);
            if always || st.stat(&p, pick).is_ok_and(|s| s.mode & libc::S_IFMT as u32 == libc::S_IFDIR as u32) {
                rows.push((Self::place_label(k).to_string(), p, Self::place_icon(k), true));
            }
        }
        // the storage's top folders that are no place, but a name a row would not take either (a line break)
        if let Some(l) = root_listing(st, pick, &mut real_now_ms) {
            let mut tops: Vec<(String, StoragePath)> = l
                .entries
                .iter()
                .filter(|e| e.kind == FsKind::Dir && !taken.contains(&e.name.to_ascii_lowercase()))
                .filter_map(|e| {
                    let n = std::str::from_utf8(&e.name).ok().filter(|n| crate::pdfimport::name_storable(n))?;
                    Some((n.to_string(), StoragePath::new(&e.name)?))
                })
                .collect();
            // (name_cmp is a total order: the unstable sort gives the same order, in less code)
            tops.sort_unstable_by(|a, b| name_cmp(&a.0, &b.0));
            rows.extend(tops.into_iter().map(|(n, p)| (n, p, IconKind::Folder, false)));
        }
        self.goto = rows;
        let home_ok = self.mode == BrowseMode::Place && self.at.as_ref().is_some_and(|p| home_folder_ok(st, p));
        self.card = Some(Card { goto: true, home_ok, ..Default::default() });
    }

    fn place_icon(k: PlaceKind) -> IconKind {
        match k {
            PlaceKind::Import | PlaceKind::Downloads => IconKind::Download,
            PlaceKind::Documents => IconKind::Folder,
            PlaceKind::Templates => IconKind::Paper,
            PlaceKind::Photos => IconKind::Image,
            PlaceKind::Fonts | PlaceKind::KindleFonts => IconKind::Font,
            PlaceKind::PdfCopies => IconKind::Pdf,
            PlaceKind::Trash => IconKind::Trash,
            PlaceKind::All => IconKind::Files,
            PlaceKind::Notes => IconKind::Rename,
        }
    }

    /// The card's lines: details (the Go to sheet's title), then its rows (hit id, its arg, icon, label).
    fn card_lines(&self, card: &Card) -> (String, Vec<(i32, i32, IconKind, String)>) {
        if card.goto {
            // TRANSLATORS: the first row of Files' Go to sheet: it goes to the home folder, the place Grimoire opens
            // at when it starts (%s: Notebooks, or the name of the folder set as home; a row of about 800 px at
            // 44 px in bold, a long name cut short).
            let mut rows = vec![(B_HOME_GO, 0, IconKind::Home, cformat!(tr("Home: %s"), self.home_name().as_str()))];
            rows.extend(self.goto.iter().enumerate().map(|(i, g)| (B_GOTO, i as i32, g.2, g.0.clone())));
            self.home_rows(card, &mut rows);
            rows.push((B_CARD_CANCEL, 0, IconKind::Close, tr("Cancel").to_string()));
            // TRANSLATORS: the title of Files' Go to sheet, which a tap on the folder shown in its path bar opens: its
            // places and the Kindle's top folders, one a row (34 px, at the sheet's top).
            return (tr("Go to").to_string(), rows);
        }
        if card.ask != SelAsk::None {
            return self.sel_question(card);
        }
        if card.empty {
            // the Empty trash question (2.3, issue #330): its title, then (drawn under it) what goes and how much
            // (`empty_text`), the act named for what it does, and Cancel
            let rows = vec![(B_EMPTY_YES, 0, IconKind::Trash, Self::empty_word().to_string()), (B_CARD_CANCEL, 0, IconKind::Close, tr("Cancel").to_string())];
            // TRANSLATORS: the title of the question Files' Trash asks before Empty trash deletes its entries for good
            // (the sheet's title, at most about 1400 px at 56 px in bold).
            return (tr("Empty the trash?").to_string(), rows);
        }
        let Some(r) = self.card_row(card) else { return (String::new(), Vec::new()) };
        let mut rows: Vec<(i32, i32, IconKind, String)> = Vec::new();
        if card.confirm {
            // the Delete question, in the Library's own words for a notebook: where it goes, or keep it
            // TRANSLATORS: in Files too, the answers to the question before a file or folder of Grimoire's own folders
            // is deleted: into the trash folder on the Kindle's storage (%s), from where Files' Trash can put it back,
            // or keep it (1470 px at 44 px in bold).
            rows.push((B_DELETE_YES, 0, IconKind::Trash, cformat!(tr("Delete (moves it to %s)"), self.trash_label().as_str())));
            rows.push((B_CARD_CANCEL, 0, IconKind::Close, tr("Keep it").to_string()));
            // TRANSLATORS: in Files too, the title of the question before a file or folder is deleted, with its name.
            return (cformat!(tr("Delete \"%s\"?"), r.name.as_str()), rows);
        }
        let details;
        // (Files: no import from Grimoire's PDF copies or trash, as the picker never offers them)
        let importable = self.pick() || self.storage.as_ref().is_some_and(|st| st.zone(&r.path, true) != FsZone::Refused);
        match r.kind {
            // a picture (#146): its copies into Grimoire's templates and photos (the picture pick's one, first)
            RowKind::Picture => {
                details = if self.pick() { self.row_sub_plain(r) } else { self.card_details(r) };
                for to in [CopyTo::Templates, CopyTo::Photos] {
                    if importable && self.offers_copy(r, to) {
                        let (id, icon, label) = if to == CopyTo::Templates {
                            // TRANSLATORS: a picture's card in Files (and in the picker the Templates sheet's From a
                            // file... opens): this copies it into grimoire/templates, to write on as paper (a row of
                            // about 800 px at 44 px).
                            (B_CARD_TEMPLATE, IconKind::Paper, tr("Use as template"))
                        } else {
                            // TRANSLATORS: a picture's card in Files (and in the picker the Photos sheet's From a
                            // file... opens): this copies it into grimoire/photos, to be a page's own picture (a row
                            // of about 800 px at 44 px).
                            (B_CARD_PHOTO, IconKind::Image, tr("Use as photo"))
                        };
                        rows.push((id, 0, icon, label.to_string()));
                    }
                }
            }
            // a font (#161): what it is, its size and date (in Files its family too, for a font of Grimoire's whose
            // check passed: read from the check's result, never from the font), and its copy into Grimoire's fonts.
            // No sample of it is drawn here: the card opens no font file
            RowKind::Font => {
                details = if self.pick() { self.row_sub_plain(r) } else { self.card_details(r) };
                if importable && self.offers_copy(r, CopyTo::Fonts) {
                    // TRANSLATORS: a font's card in Files (and in the picker Settings > Font's Add a font... opens):
                    // this copies the font file into grimoire/fonts, where Grimoire checks it and then lists it
                    // under Your fonts in Settings > Font (a row of about 800 px at 44 px).
                    rows.push((B_CARD_FONT, 0, IconKind::Font, tr("Add to fonts").to_string()));
                }
            }
            // Files (2.2): any other file says what it is, its size and date
            RowKind::Other => {
                details = self.card_details(r);
            }
            // a text file (#405): what it is, its size and date, and Open (a tap on its row opens it too)
            RowKind::Text => {
                details = self.card_details(r);
                // TRANSLATORS: a card's row in Files (a folder's, and a text file's, which it opens as a text note; a
                // row of about 800 px at 44 px).
                rows.push((B_CARD_OPEN, 0, IconKind::Rename, tr("Open").to_string()));
            }
            RowKind::Pdf => {
                details = if self.pick() { self.row_sub_plain(r) } else { self.card_details(r) };
                if r.notebook.is_some() {
                    // TRANSLATORS: a PDF's card in the file picker: a notebook already holds this book, and this opens it
                    // (a row of about 800 px at 44 px).
                    rows.push((B_CARD_NOTEBOOK, 0, IconKind::Notebook, tr("Open its notebook").to_string()));
                }
                // (with a notebook found by its record's size, both: the import says "PDF already imported." of the
                // same file, and makes a notebook of another)
                if importable && !self.is_mirror(r) && (r.notebook.is_none() || r.also_import) {
                    // TRANSLATORS: a PDF's card in the file picker: this makes a notebook of its pages (a row of about 800 px at 44 px).
                    rows.push((B_CARD_IMPORT, 0, IconKind::Download, tr("Import as notebook").to_string()));
                }
                // (2.2, issue #172: in Files, its copy into Grimoire's templates, where each of its pages is a template;
                // the copy job takes it as a picture, within the templates folder's 16 MB. The pickers offer only what
                // they pick)
                if !self.pick() && importable && !self.is_mirror(r) && self.offers_copy(r, CopyTo::Templates) {
                    // TRANSLATORS: (also) a PDF's card in Files: this copies the PDF into grimoire/templates, where each of
                    // its pages becomes a template, to write on as paper (a row of about 800 px at 44 px).
                    rows.push((B_CARD_TEMPLATE, 0, IconKind::Paper, tr("Use as template").to_string()));
                }
            }
            // a trash entry's (2.2, issue #144): what it is, its size and date, and Restore alone (no delete of one
            // entry: the Trash place's Empty trash deletes them all, 2.3, issue #330)
            RowKind::Trashed => {
                let sub = self.row_sub(r);
                let label = self.row_label(r);
                details = if sub.is_empty() { label } else { format!("{label}, {sub}") };
                // TRANSLATORS: a trash entry's card in Files: puts the file, folder or notebook back where it was (a row
                // of about 800 px at 44 px).
                rows.push((B_CARD_RESTORE, 0, IconKind::Undo, tr("Restore").to_string()));
            }
            _ => {
                details = r.name.clone();
                rows.push((B_CARD_OPEN, 0, IconKind::Folder, tr("Open").to_string()));
                let n = r.pictures.unwrap_or(0);
                if n > 0 && importable {
                    // TRANSLATORS: a folder's card in the file picker: this makes one notebook of the %d pictures in it,
                    // in their order (a row of about 800 px at 44 px).
                    rows.push((B_CARD_PICTURES, 0, IconKind::Download, cformat!(ng_("Import %d picture as notebook", "Import %d pictures as notebook", n as i64), n as i32)));
                }
                // (Files, 2.2, issue #160: the folder as home, or on the folder that is home, home back to Notebooks)
                self.home_rows(card, &mut rows);
            }
        }
        // inside Grimoire's folders for the user's files (2.2, issue #144): Rename, and Delete into the trash
        if self.writable(r) {
            rows.push((B_CARD_RENAME, 0, IconKind::Rename, tr("Rename").to_string()));
            // (it asks first, as the Library's Delete does: `Delete "name"?`, above)
            // TRANSLATORS: in Files too, a card's row for a file or folder of Grimoire's own folders: it asks, then
            // moves it to the trash (a row of about 800 px at 44 px).
            rows.push((B_CARD_TRASH, 0, IconKind::Trash, tr("Delete").to_string()));
        }
        // (2.4, issue #481: on a row that can be selected, Select begins a selection with this row selected)
        if self.selectable(r) {
            // TRANSLATORS: a card's row in Files (a file's or folder's in Grimoire's folders for your files, an entry's
            // in its Trash): it begins selecting files and folders, this one first, to delete several together (or, in
            // the Trash, restore them or delete them for good). A row of about 800 px at 44 px.
            rows.push((B_CARD_SELECT, 0, IconKind::Check, tr("Select").to_string()));
        }
        rows.push((B_CARD_CANCEL, 0, IconKind::Close, tr("Cancel").to_string()));
        (details, rows)
    }

    /// Whether a picture's card offers its copy into `to` (#146), or a font's its copy into Grimoire's fonts (#161):
    /// in the picture pick and the font pick only the pick's own, and never into the folder the file is in already
    /// (there it is a template, or a photo, as it is). A font is in Grimoire's fonts already where the Font sheet
    /// lists it: in that folder, or in a folder of it one level down.
    fn offers_copy(&self, r: &Row, to: CopyTo) -> bool {
        let place = match to {
            CopyTo::Templates => PlaceKind::Templates,
            CopyTo::Photos => PlaceKind::Photos,
            CopyTo::Fonts => PlaceKind::Fonts,
        };
        let there = match (r.path.split_last(), self.place_path(place)) {
            (Some((dir, _)), Some(p)) => {
                let in_it = |d: &StoragePath| d.as_bytes().eq_ignore_ascii_case(p.as_bytes());
                in_it(&dir) || (to == CopyTo::Fonts && dir.split_last().is_some_and(|(up, _)| in_it(&up)))
            }
            _ => false,
        };
        self.to.is_none_or(|t| t == to) && !there
    }

    /// A Files card's details: what the file is, then its size and date, and what is known of it without reading
    /// it here ("PDF, 14.2 MB, Oct 30"; "Font, Inter, 120 KB, Sep 9").
    fn card_details(&self, r: &Row) -> String {
        let kind = match r.kind {
            RowKind::Pdf => "PDF",
            RowKind::Picture => tr("Picture"),
            RowKind::Font => tr("Font"),
            // TRANSLATORS: a Files card's first line for a text file (.md or .txt), which opens as a text note, before
            // its size and date ("Text, 2 KB, Oct 3"; 34 px).
            RowKind::Text => tr("Text"),
            // TRANSLATORS: a Files card's first line for a file Grimoire cannot use, before its size and date ("File,
            // 2 KB, Oct 3"; 34 px).
            _ => tr("File"),
        };
        let mut parts = vec![kind.to_string()];
        if let Some(d) = r.detail.as_ref().filter(|d| !d.is_empty()) {
            parts.push(d.clone());
        }
        let plain = self.row_sub_plain(r);
        if !plain.is_empty() {
            parts.push(plain);
        }
        parts.join(", ")
    }

    /// What is known of a file without reading it in the UI (never a user's file parsed here: the worker or
    /// nothing): a font of grimoire/fonts whose check passed, its family; else "".
    fn detail_of(&self, row: usize) -> String {
        let r = &self.rows[row];
        let (Some(fonts), Some(s)) = (self.place_path(PlaceKind::Fonts), r.stat) else { return String::new() };
        if r.kind != RowKind::Font || !path_under(&r.path, &fonts) {
            return String::new();
        }
        let rel = String::from_utf8_lossy(&r.path.as_bytes()[fonts.as_bytes().len()..]).trim_start_matches('/').to_string();
        crate::userfonts::userfont_family(&rel, s.size, s.mtime).unwrap_or_default()
    }

    /// Whether a row is in Grimoire's PDF copies (a notebook's mirror PDF: opened as its notebook, never imported).
    fn is_mirror(&self, r: &Row) -> bool {
        self.place_path(PlaceKind::PdfCopies).is_some_and(|m| path_under(&r.path, &m))
    }

    /// The notebook a mirror PDF was written from: the one whose mirror path (export.rs) is this file's.
    fn mirror_notebook(&self, row: usize) -> Option<String> {
        let r = &self.rows[row];
        if !self.is_mirror(r) {
            return None;
        }
        let (root, _) = root_dir()?;
        let abs = format!("{}/{}", root.trim_end_matches('/'), r.path.to_string_lossy());
        let dir = crate::app::app_mirror_dir();
        self.books
            .iter()
            .find(|nb| {
                let mut p = String::new();
                crate::export::export_mirror_path(nb, &dir, &mut p, 1200);
                p == abs
            })
            .map(|nb| nb.id.as_str().to_string())
    }

    fn row_sub_plain(&self, r: &Row) -> String {
        let Some(s) = r.stat else { return String::new() };
        let mut day = String::new();
        format_date_short(s.mtime, &mut day, 64);
        format!("{}, {}", size_label(s.size), day)
    }

    /// Checks the file or folder a card was opened for again before acting on it ("File changed. Try again."): by
    /// its path and its identity. A file: its device, inode, size and time now against its stat then. A folder: the
    /// same folder (device and inode), not just some folder at that path (its size and time change with what is put
    /// in it). False once its row is not listed, or when its stat then is not known.
    fn unchanged(&self, c: &Card) -> bool {
        let (Some(st), Some(_)) = (self.storage.as_ref(), self.card_row(c)) else { return false };
        let (Some(was), Ok(now)) = (c.stat, st.stat(&c.path, self.pick())) else { return false };
        // (the rule fsview's writes check again by as they act)
        was.same_item(&now)
    }

    /// Which part of the font `rel` (a path under grimoire/fonts as Settings names it: `Mine.ttf`, `Inter/Mine.ttf`)
    /// the item at `p` is: 0 its first name (the file itself, or the folder it is in), 1 the file in that folder.
    /// None when the item is neither. By identity (device and inode), as a card knows its item: on a storage that
    /// folds case the setting may spell the name another way, and on one that does not, a name that differs only
    /// by case is another file.
    fn font_part(&self, p: &StoragePath, stat: &FsStat, rel: &str) -> Option<usize> {
        let (st, fonts) = (self.storage.as_ref()?, self.place_path(PlaceKind::Fonts)?);
        if rel.is_empty() || !path_under(p, &fonts) {
            return None;
        }
        let mut at = fonts;
        for (i, name) in rel.split('/').enumerate() {
            at = at.join(name.as_bytes())?;
            if st.stat(&at, false).is_ok_and(|s| (s.dev, s.ino) == (stat.dev, stat.ino)) {
                return Some(i);
            }
        }
        None
    }

    /// Whether the item is a font Settings names (Classic's own font, or its Bold file), or the folder that holds
    /// one: not deleted ("Font in use."), since Settings would be left naming a file that is gone.
    fn font_in_use(&self, p: &StoragePath, stat: &FsStat) -> bool {
        self.fonts_named.iter().any(|rel| self.font_part(p, stat, rel).is_some())
    }

    /// An item's path under grimoire/fonts (`Inter/Mine.ttf`), None for one that is not inside that folder.
    fn font_rel(&self, p: &StoragePath) -> Option<String> {
        let fonts = self.place_path(PlaceKind::Fonts)?;
        let rest = p.as_bytes().get(fonts.as_bytes().len() + 1..).filter(|r| !r.is_empty() && path_under(p, &fonts))?;
        String::from_utf8(rest.to_vec()).ok()
    }

    /// Whether a row's card offers Rename and Delete: Files only, a file or folder inside Grimoire's folders for the
    /// user's files or the Kindle's documents folder (fsview's allow-list: what is inside import, templates, photos,
    /// fonts, stickers, notes and, since 2.4, documents; never elsewhere).
    fn writable(&self, r: &Row) -> bool {
        self.mode == BrowseMode::Place
            && matches!(r.kind, RowKind::Pdf | RowKind::Dir | RowKind::Picture | RowKind::Font | RowKind::Other | RowKind::Text)
            && self.storage.as_ref().is_some_and(|st| st.can_write(&r.path))
    }

    /// Whether a text note opened from a row may write what is in it (#405): Files only, inside Grimoire's folders for
    /// the user's files (fsview's `can_edit`). A text file in documents opens read only: there Files renames and
    /// deletes (2.4, issue #484), and never changes what a file holds.
    fn editable(&self, r: &Row) -> bool {
        self.writable(r) && self.storage.as_ref().is_some_and(|st| st.can_edit(&r.path))
    }

    /// Why a Files card offers no Rename and Delete (issue #476: the rows were left out with nothing said), one line
    /// drawn above its Cancel: a folder the Kindle uses (documents itself, and its `dictionaries` and `Downloads`:
    /// 2.4, issue #484), a folder Grimoire uses (its own folder, a folder of it, such as `import`, `templates`, `PDFs`
    /// or `trash`, and `import/done`, where imports file their originals), or anything else outside documents and
    /// Grimoire's folders for the user's files (the allow-list). None where the card offers them, in a pick (which
    /// offers none of it), and for a row whose kind never has them (a trash entry restores, a link has no card).
    fn card_why(&self, r: &Row) -> Option<&'static str> {
        let kinds = matches!(r.kind, RowKind::Pdf | RowKind::Dir | RowKind::Picture | RowKind::Font | RowKind::Other | RowKind::Text);
        if self.pick() || !kinds || self.writable(r) {
            return None;
        }
        let st = self.storage.as_ref()?;
        if st.kindle_folder(&r.path) {
            // TRANSLATORS: a line on a folder's card in Files, above Cancel, where the card has no Rename and Delete:
            // the folder is one the Kindle itself uses (its documents folder, and the dictionaries and Downloads folders
            // in it), so Files never deletes or renames it; what is inside it can be. (A file at one of those names in
            // documents has this line too.) One or two lines of about 930 px at 34 px.
            return Some(tr("Files does not delete a folder the Kindle uses."));
        }
        let own = r.kind == RowKind::Dir
            && (st.zone(&r.path, false) == FsZone::Writable
                || st.grimoire_rel().is_some_and(|g| path_under(&r.path, g) && r.path.components().count() <= g.components().count() + 1));
        Some(if own {
            // TRANSLATORS: a line on a folder's card in Files, above Cancel, where the card has no Rename and Delete:
            // the folder is one Grimoire itself uses (its own folder, or a folder of it such as grimoire/import,
            // grimoire/templates, grimoire/PDFs or grimoire/trash), so Files never deletes or renames it. One or two
            // lines of about 930 px at 34 px.
            tr("Files does not delete a folder Grimoire uses.")
        } else {
            // TRANSLATORS: a line on a card in Files, above Cancel, where the card has no Rename and Delete: Files
            // renames and deletes only what is inside the Kindle's Documents folder (the place Files calls Documents) and
            // inside Grimoire's folders for your files (grimoire/import, templates, photos, fonts, stickers and notes),
            // never elsewhere on the Kindle. One or two lines of about 930 px at 34 px.
            tr("Files deletes only in Documents and in Grimoire's folders for your files.")
        })
    }

    /// Whether a row is a trash entry Restore can put back: a file's or folder's (`files-...`) or a notebook's. A
    /// page, and a name of no known form, are listed only.
    fn restorable(r: &Row) -> bool {
        r.kind == RowKind::Trashed && r.trash.as_ref().is_some_and(|t| matches!(t.kind, TrashKind::File | TrashKind::Notebook))
    }

    // ---- selection (2.4, issue #481) ----

    /// Whether row `r` can be selected: in Files only, a file or folder whose card offers Rename and Delete (the
    /// allow-list, `writable`), or in the Trash place any entry it lists (what Empty trash deletes; Restore is offered
    /// when every entry selected is one a card restores), while no Empty trash is queued or running. A pick never
    /// selects.
    fn selectable(&self, r: &Row) -> bool {
        self.mode == BrowseMode::Place
            && (self.writable(r) || (r.kind == RowKind::Trashed && self.in_trash_place() && !crate::bgwork_empty::empty_pending()))
    }

    /// Whether Files is selecting (the selection bar in the path bar's place).
    pub fn selecting(&self) -> bool {
        self.sel.is_some()
    }

    fn is_selected(&self, r: &Row) -> bool {
        self.sel.as_ref().is_some_and(|s| s.contains_key(r.path.as_bytes()))
    }

    /// How many items are selected.
    pub fn selected_count(&self) -> usize {
        self.sel.as_ref().map_or(0, |s| s.len())
    }

    /// The rows selected (indices), in the rows' order.
    fn selected_rows(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.is_selected(&self.rows[i])).collect()
    }

    /// Whether a row of the folder shown can be selected: the header offers Select then.
    fn any_selectable(&self) -> bool {
        self.ready && self.at.is_some() && self.rows.iter().any(|r| self.selectable(r))
    }

    /// Whether every row that can be selected is, and there is one: the bar's chip reads Select none then.
    fn all_selected(&self) -> bool {
        let mut any = false;
        for r in self.rows.iter().filter(|r| self.selectable(r)) {
            if !self.is_selected(r) {
                return false;
            }
            any = true;
        }
        any
    }

    /// Selection begins (the header's Select, or a card's Select with its row `row`, which is selected at once): the
    /// card closes. Inside a folder of Files only.
    pub fn select_begin(&mut self, row: Option<usize>) {
        if self.mode != BrowseMode::Place || self.at.is_none() {
            return;
        }
        self.card = None;
        self.sel = Some(std::collections::HashMap::new());
        self.sel_scan = None;
        if let Some(i) = row {
            let _ = self.select_toggle(i);
        }
    }

    /// Selection ends (Done, Back): nothing selected, the path bar back.
    pub fn select_end(&mut self) {
        self.sel = None;
        self.sel_scan = None;
    }

    /// A tap on row `i` while selecting: selected, or no longer (Ok: whether it is now). Err: why it cannot be, for the
    /// toast (None: nothing to say). Its stat is read now when the listing has not yet, as a card's is when it opens:
    /// the batch acts on the item only while it is still that one.
    pub fn select_toggle(&mut self, i: usize) -> Result<bool, Option<&'static str>> {
        let Some(r) = self.rows.get(i) else { return Err(None) };
        if self.sel.is_none() || !self.selectable(r) {
            return Err(self.select_why(r));
        }
        let key = r.path.as_bytes().to_vec();
        if let Some(s) = self.sel.as_mut().filter(|s| s.contains_key(&key)) {
            s.remove(&key);
            return Ok(false);
        }
        let stat = self.row_stat(i);
        if let Some(s) = self.sel.as_mut() {
            s.insert(key, stat);
        }
        Ok(true)
    }

    /// Row `i`'s stat, read from the listing now when it has not been (and was not tried).
    fn row_stat(&mut self, i: usize) -> Option<FsStat> {
        let r = &self.rows[i];
        if r.stat.is_none() && !r.stat_tried && r.ix != usize::MAX {
            if let Some(l) = self.listing.as_mut() {
                let ix = r.ix;
                l.stat(ix..ix + 1, FS_SLICE_MS);
                let st = l.entries.get(ix).and_then(|e| e.stat);
                self.rows[i].stat = st;
                self.rows[i].stat_tried = true;
            }
        }
        self.rows[i].stat
    }

    /// Why row `r` cannot be selected, the toast of a tap on it while selecting: the line its card says (issue #476),
    /// a link's own, or nothing (a trash entry while Empty trash is at work; a row that is no file).
    fn select_why(&self, r: &Row) -> Option<&'static str> {
        if r.kind == RowKind::Link && self.mode == BrowseMode::Place {
            // TRANSLATORS: a toast in Files while files are being selected, after a tap on a link (listed with Show
            // all, greyed): Files never deletes, renames or follows a link, so it cannot be selected. One line of
            // about 1500 px at 44 px.
            return Some(tr("Files does not delete a link."));
        }
        self.card_why(r)
    }

    /// The bar's Select all: every row that can be selected, on every screen, or, when every one is, none. Each item
    /// is held with its stat as it is when Select all is tapped, as a tap's is: the rows whose stat the listing has
    /// not read (on screens never shown) are read now, for SEL_SCAN_FIRST_MS at most, then on in the ticks
    /// (`sel_scan_step`); Delete and Restore wait until every item has its stat, so a batch never takes an item for
    /// the one selected because it was never looked at.
    pub fn select_all_or_none(&mut self) {
        if self.sel.is_none() {
            return;
        }
        if self.all_selected() {
            if let Some(s) = self.sel.as_mut() {
                s.clear();
            }
            self.sel_scan = None;
            return;
        }
        let add: Vec<(Vec<u8>, Option<FsStat>)> = self.rows.iter().filter(|r| self.selectable(r)).map(|r| (r.path.as_bytes().to_vec(), r.stat)).collect();
        if let Some(s) = self.sel.as_mut() {
            for (k, st) in add {
                s.entry(k).or_insert(st);
            }
        }
        self.sel_scan = Some(0);
        self.sel_scan_step(SEL_SCAN_FIRST_MS);
    }

    /// Select all's stats, read on from `sel_scan` for about `budget` ms: each item selected whose stat is not known
    /// gets the listing's (read now; one that cannot be read stays unknown, and a batch counts that item as changed).
    /// True once every row has been looked at (`sel_scan` is None then).
    fn sel_scan_step(&mut self, budget: u32) -> bool {
        let Some(mut i) = self.sel_scan else { return true };
        let t0 = real_now_ms();
        while i < self.rows.len() {
            let key = self.rows[i].path.as_bytes();
            let wants = self.sel.as_ref().is_some_and(|s| s.get(key).is_some_and(|st| st.is_none()));
            if wants {
                let st = self.row_stat(i);
                let key = self.rows[i].path.as_bytes().to_vec();
                if let Some(s) = self.sel.as_mut() {
                    s.insert(key, st);
                }
            }
            i += 1;
            if real_now_ms().wrapping_sub(t0) >= budget {
                break;
            }
        }
        self.sel_scan = (i < self.rows.len()).then_some(i);
        self.sel_scan.is_none()
    }

    /// The items no longer listed leave the selection (the rows were made again).
    fn sel_prune(&mut self) {
        let Some(s) = self.sel.as_mut() else { return };
        if s.is_empty() {
            return;
        }
        let listed: std::collections::HashSet<&[u8]> = self.rows.iter().map(|r| r.path.as_bytes()).collect();
        s.retain(|k, _| listed.contains(k.as_slice()));
        // (Select all's stats still being read: from the first row again, the rows being new)
        if self.sel_scan.is_some() {
            self.sel_scan = Some(0);
        }
    }

    /// Whether Restore applies to the items selected: in the Trash place, every one an entry its card restores (a
    /// file's, a folder's, a notebook's), while no Empty trash is at work.
    fn sel_restorable(&self) -> bool {
        let picked = self.selected_rows();
        self.in_trash_place() && !picked.is_empty() && !crate::bgwork_empty::empty_pending() && picked.iter().all(|&i| Self::restorable(&self.rows[i]))
    }

    /// Whether Delete for good applies to the items selected: in the Trash place, once the trash's size is known (its
    /// question says how much goes, as Empty trash's does), while no Empty trash is at work.
    fn sel_purgeable(&self) -> bool {
        self.in_trash_place() && self.selected_count() > 0 && self.sizes.as_ref().is_some_and(|s| s.done) && !crate::bgwork_empty::empty_pending()
    }

    /// The Trash place's word for Delete for good: its chip, and its question's act.
    fn purge_word() -> &'static str {
        // TRANSLATORS: Files' Trash while entries are being selected: the chip on the selection bar (one or two words
        // of at most about 400 px at 34 px in bold), and the first answer of the question it opens (1470 px at 44 px
        // in bold): the entries selected are deleted for good, they cannot be restored.
        tr("Delete for good")
    }

    /// The bar's Delete (outside the Trash place): the question, as a card's Delete asks it. One item: its own words
    /// (`Delete "name"?`), after the card's own checks (an import holds it, a font in use, changed since it was
    /// selected: said instead, as the card says it); several: how many. Nothing is moved before its Delete. Ok(false)
    /// with nothing selected.
    fn sel_delete_ask(&mut self, opener: Rect) -> Result<bool, (String, Then)> {
        let picked = self.selected_rows();
        if picked.is_empty() || self.in_trash_place() || self.sel_scan.is_some() || self.batch.is_some() {
            return Ok(false);
        }
        if let [i] = picked[..] {
            let path = self.rows[i].path.clone();
            let was = self.sel.as_ref().and_then(|s| s.get(path.as_bytes()).copied().flatten());
            let st = self.storage.as_ref().ok_or((tr("Couldn't move to trash.").to_string(), Then::Nothing))?;
            if st.busy(&path) {
                return Err((tr("Importing now.").to_string(), Then::Nothing));
            }
            // (an item whose stat was never read is not taken for the one selected)
            let now = st.stat(&path, false).ok();
            if !was.is_some_and(|w| now.is_some_and(|n| n.same_item(&w))) {
                return Err((tr("File changed. Try again.").to_string(), Then::Relist));
            }
            if now.is_some_and(|n| self.font_in_use(&path, &n)) {
                return Err((Self::in_use_words(), Then::Nothing));
            }
        }
        self.card = Some(Card { ask: SelAsk::Trash, opener, ..Default::default() });
        Ok(true)
    }

    /// The bar's Delete for good (the Trash place): its question, with how many entries are selected and their bytes
    /// (the size walk's). False when it does not apply.
    fn sel_purge_ask(&mut self, opener: Rect) -> bool {
        if !self.sel_purgeable() {
            return false;
        }
        let picked = self.selected_rows();
        let bytes = self.sizes.as_ref().and_then(|s| s.sum_of(picked.iter().map(|&i| self.rows[i].name.as_bytes()))).unwrap_or(0);
        self.card = Some(Card { ask: SelAsk::Purge, empty_n: picked.len(), empty_bytes: bytes, opener, ..Default::default() });
        true
    }

    /// Delete for good's question answered: the entries selected, by name, asked of Empty trash's job (bgwork_empty.rs:
    /// those entries and nothing else), and the selection ends. The rows stay, with no card, until the job has ended
    /// (`trash_emptied`), whose toast says what went. False when nothing was asked.
    fn sel_purge_confirm(&mut self) -> bool {
        self.card = None;
        if !self.sel_purgeable() {
            return false;
        }
        let names: Vec<Vec<u8>> = self.selected_rows().into_iter().map(|i| self.rows[i].name.as_bytes().to_vec()).collect();
        let n = names.len();
        let asked = crate::bgwork_empty::empty_request(names);
        if asked {
            self.select_end();
            qlog!("files: %d entries selected to be deleted for good", n as i32);
        }
        asked
    }

    /// The questions about the items selected: Delete's (one item: a card's own words for it; several: how many, and
    /// where they go) and, in the Trash place, Delete for good's (Empty trash's, for them: what goes and how much is
    /// drawn under its title).
    fn sel_question(&self, card: &Card) -> (String, Vec<(i32, i32, IconKind, String)>) {
        if card.ask == SelAsk::Purge {
            let rows = vec![(B_PURGE_YES, 0, IconKind::Trash, Self::purge_word().to_string()), (B_CARD_CANCEL, 0, IconKind::Close, tr("Cancel").to_string())];
            // TRANSLATORS: the title of the question Files' Trash asks before the entries selected are deleted for good
            // (the sheet's title, at most about 1400 px at 56 px in bold; how many and their size are said under it).
            return (tr("Delete for good?").to_string(), rows);
        }
        let picked = self.selected_rows();
        let place = self.trash_label();
        if let [i] = picked[..] {
            let rows = vec![
                (B_SEL_YES, 0, IconKind::Trash, cformat!(tr("Delete (moves it to %s)"), place.as_str())),
                (B_CARD_CANCEL, 0, IconKind::Close, tr("Keep it").to_string()),
            ];
            return (cformat!(tr("Delete \"%s\"?"), self.rows[i].name.as_str()), rows);
        }
        let n = picked.len() as i64;
        let rows = vec![
            // TRANSLATORS: in Files, the answer to "Delete 3 items?" (the files and folders selected, more than one) that
            // moves them into the trash folder on the Kindle's storage (%s), from where Files' Trash can put them back
            // (1470 px at 44 px in bold).
            (B_SEL_YES, 0, IconKind::Trash, cformat!(tr("Delete (moves them to %s)"), place.as_str())),
            (B_CARD_CANCEL, 0, IconKind::Close, tr("Keep them").to_string()),
        ];
        // TRANSLATORS: in Files, the title of the question before the files and folders selected go to the trash, %d
        // how many (from 2; the sheet's title, at most about 1400 px at 56 px in bold).
        (cformat!(ng_("Delete %d item?", "Delete %d items?", n), n as i32), rows)
    }

    /// A batch on the items selected begins (the Delete question's Delete, or the bar's Restore), in the rows' order:
    /// the question closed, the selection drawn as it is until the batch ends. False when nothing is selected, or the
    /// act does not apply to them.
    fn batch_begin(&mut self, act: BatchAct) -> bool {
        self.card = None;
        let ok = self.batch.is_none()
            && self.sel_scan.is_none()
            && match act {
                BatchAct::Trash => !self.in_trash_place(),
                BatchAct::Restore => self.sel_restorable(),
            };
        let sel = self.sel.as_ref();
        let items: Vec<(StoragePath, Option<FsStat>, bool)> =
            self.rows.iter().filter_map(|r| sel.and_then(|s| s.get(r.path.as_bytes())).map(|st| (r.path.clone(), *st, r.dir))).collect();
        if !ok || items.is_empty() {
            return false;
        }
        qlog!("files: %d items selected %s", items.len() as i32, if act == BatchAct::Trash { "go to the trash" } else { "are put back" });
        self.drop_press();
        let total = items.len();
        self.batch = Some(Batch {
            act,
            items,
            next: 0,
            tally: Tally::default(),
            gone: Vec::new(),
            relist: false,
            said: None,
            back_to: None,
            notebooks: Vec::new(),
            began: now_ms(),
            notice_at: 0,
            total,
            retry: Vec::new(),
            retrying: false,
            listed: false,
            item_ms: Self::item_ms_hook(),
            stopped: false,
        });
        true
    }

    /// The test hook's per-item time (GRIMOIRE_FILES_ITEM_MS, simulator only): 0 elsewhere.
    fn item_ms_hook() -> u32 {
        #[cfg(feature = "sim")]
        if let Some(ms) = std::env::var("GRIMOIRE_FILES_ITEM_MS").ok().and_then(|v| v.parse::<u32>().ok()) {
            return ms;
        }
        0
    }

    /// Whether a batch on the items selected is at work (the host leaves Files only through `batch_leave` then, and
    /// takes no key that would leave it).
    pub fn batch_running(&self) -> bool {
        self.batch.is_some()
    }

    /// Tests (the host's): a Delete of the items selected begins, each item taking at least `item_ms`.
    #[cfg(test)]
    pub(crate) fn test_trash_selected(&mut self, item_ms: u32) -> bool {
        let ok = self.batch_begin(BatchAct::Trash);
        if let Some(b) = self.batch.as_mut() {
            b.item_ms = item_ms;
        }
        ok
    }

    /// One slice of the batch: its items one after another through the one-item path, at least one, until `budget` ms
    /// are spent. True once the last is done (`batch_end` then).
    fn batch_step(&mut self, budget: u32) -> bool {
        let t0 = real_now_ms();
        loop {
            let Some(b) = self.batch.as_mut() else { return true };
            // (Restore: the entries whose folder was gone are tried once more, after the rest)
            if b.next >= b.items.len() && !b.retrying && !b.retry.is_empty() {
                b.retrying = true;
                let again = std::mem::take(&mut b.retry);
                b.items.extend(again);
            }
            let Some((path, stat, dir)) = b.items.get(b.next).cloned() else { return true };
            let (act, slow) = (b.act, b.item_ms);
            if slow > 0 {
                sleep_ms(slow as i32);
            }
            match act {
                BatchAct::Trash => self.batch_trash(&path, stat, dir),
                BatchAct::Restore => self.batch_restore(&path, stat, dir),
            }
            if let Some(b) = self.batch.as_mut() {
                b.next += 1;
            }
            if real_now_ms().wrapping_sub(t0) >= budget {
                break;
            }
        }
        self.batch.as_ref().is_none_or(|b| b.next >= b.items.len() && (b.retrying || b.retry.is_empty()))
    }

    /// One item of a Delete batch, as the card's Delete moves it: its stat as selected (a file or folder as listed; an
    /// item whose stat was never read is counted as changed, never read now and taken as it is), not held by an
    /// import, not a font Settings names, then fsview's trash, which checks the item and the imports again.
    fn batch_trash(&mut self, path: &StoragePath, stat: Option<FsStat>, dir: bool) {
        enum Out {
            Done,
            Busy,
            Changed,
            InUse,
            Failed(String, Then),
        }
        // (the stat as selected, of a file or a folder as listed: an item whose stat was never read, or that was a link
        // or another kind when it was, is not taken for the one selected)
        let fmt = |s: &FsStat| s.mode & libc::S_IFMT as u32;
        let stat = stat.filter(|s| if dir { fmt(s) == libc::S_IFDIR as u32 } else { fmt(s) == libc::S_IFREG as u32 });
        let out = match (self.storage.as_ref(), stat) {
            (None, _) => Out::Failed(tr("Couldn't move to trash.").to_string(), Then::Nothing),
            (_, None) => Out::Changed,
            (Some(st), Some(_)) if st.busy(path) => Out::Busy,
            (Some(_), Some(s)) if self.font_in_use(path, &s) => Out::InUse,
            (Some(st), Some(s)) => match st.trash(path, &s) {
                Ok(_) => Out::Done,
                Err(FsWriteErr::Busy) => Out::Busy,
                Err(FsWriteErr::Changed) => Out::Changed,
                Err(e) => {
                    let (said, then) = refusal(e, Act::Trash, b"", b"");
                    Out::Failed(said, then)
                }
            },
        };
        // (home, when it is the folder deleted or inside it, is Notebooks from now on: `home_follows`)
        if matches!(out, Out::Done) && self.home_path().is_some_and(|h| path_under(h, path)) {
            self.home = Home::Notebooks;
            self.home_moved = Some(Home::Notebooks);
        }
        let Some(b) = self.batch.as_mut() else { return };
        match out {
            Out::Done => {
                b.tally.done += 1;
                b.gone.extend(path.split_last().map(|(_, n)| n.to_vec()));
            }
            Out::Busy => {
                b.tally.busy += 1;
                b.said = Some(tr("Importing now.").to_string());
            }
            Out::Changed => {
                b.tally.changed += 1;
                b.relist = true;
                b.said = Some(tr("File changed. Try again.").to_string());
            }
            Out::InUse => {
                b.tally.in_use += 1;
                b.said = Some(Self::in_use_words());
            }
            Out::Failed(said, then) => {
                b.tally.failed += 1;
                b.relist |= then == Then::Relist;
                b.said = Some(said);
            }
        }
    }

    /// One item of a Restore batch, as the card's Restore puts it back: the entry checked against its stat as selected
    /// (as `unchanged` checks a card's: an entry whose stat was never read counts as changed), then fsview's restore.
    /// An entry whose folder is gone is tried once more after the rest (`retry`: a folder selected with it, put back
    /// in the meantime, takes it). A notebook is told to the store; the Library is read once a batch for the names
    /// taken (the first notebook's), and kept up to date since (`store_restored_listed`).
    fn batch_restore(&mut self, path: &StoragePath, stat: Option<FsStat>, dir: bool) {
        let entry = path.split_last().map(|(_, n)| n.to_vec()).unwrap_or_default();
        let (retrying, listed) = self.batch.as_ref().map_or((false, false), |b| (b.retrying, b.listed));
        let same = match (self.storage.as_ref(), stat) {
            (Some(st), Some(was)) => st.stat(path, false).is_ok_and(|now| now.same_item(&was)),
            _ => false,
        };
        let done = match self.storage.as_ref() {
            _ if crate::bgwork_empty::empty_pending() => Err(FsWriteErr::Io(libc::EWOULDBLOCK)),
            None => Err(FsWriteErr::Refused),
            Some(_) if !same => Err(FsWriteErr::Changed),
            Some(st) => st.restore(&entry),
        };
        if matches!(done, Err(FsWriteErr::FolderGone)) && !retrying {
            if let Some(b) = self.batch.as_mut() {
                b.retry.push((path.clone(), stat, dir));
            }
            return;
        }
        let mut back_to = None;
        let mut notebook = None;
        match &done {
            Ok(Restored::File(p) | Restored::Parted(p)) => back_to = Some(p.split_last().map_or_else(String::new, |(f, _)| f.to_string_lossy())),
            Ok(Restored::Notebook(id)) => {
                let mut nb = NotebookInfo::default();
                let rc = store_restored_listed(id, &mut nb, &mut self.books, listed);
                if let Some(b) = self.batch.as_mut() {
                    b.listed = true;
                }
                self.book_keys = None;
                match rc {
                    -1 => qlog!("files: notebook %s is back, its notebook.ini did not read", id),
                    -2 => qlog!("files: notebook %s is back under a name another notebook of its folder has: the new name could not be written", id),
                    _ => {}
                }
                for r in self.rows.iter_mut().filter(|r| r.trash.as_ref().is_some_and(|t| t.kind == TrashKind::Page)) {
                    r.title = None;
                }
                back_to = (rc != -1).then(|| if nb.folder.is_empty() { tr("Notebooks").to_string() } else { nb.folder.as_str().to_string() });
                notebook = Some(id.clone());
            }
            _ => {}
        }
        let Some(b) = self.batch.as_mut() else { return };
        match done {
            Ok(Restored::Nothing) => {
                b.tally.nothing += 1;
                b.gone.push(entry);
            }
            // (a book back without its sidecar, which stays in the entry: the trash is read again, and lists the entry as
            // the sidecar's)
            Ok(Restored::Parted(_)) => {
                b.tally.done += 1;
                b.relist = true;
                b.back_to = back_to;
            }
            Ok(_) => {
                b.tally.done += 1;
                b.gone.push(entry);
                b.back_to = back_to;
                b.notebooks.extend(notebook);
            }
            Err(FsWriteErr::Changed) => {
                b.tally.changed += 1;
                b.relist = true;
                b.said = Some(tr("File changed. Try again.").to_string());
            }
            Err(e) => {
                let (said, then) = refusal(e, Act::Restore, b"", b"");
                b.tally.failed += 1;
                b.relist |= then == Then::Relist;
                b.said = Some(said);
            }
        }
    }

    /// The batch's end: the rows follow (the entries that went leave the listing at once, as one card's write does:
    /// `entries_gone`; the folder is read again in its slices when an item was not the item listed, or the listing
    /// does not hold one), the trash's sizes are read again, the selection ends, the log has the counts (never a
    /// name), and a notebook put back is the host's (`done`). Its toast (`batch_said`).
    fn batch_end(&mut self) -> String {
        let Some(b) = self.batch.take() else { return String::new() };
        let mut t = b.tally;
        // (the items not reached, the batch stopped: what neither went nor was refused)
        let reached = t.done + t.busy + t.changed + t.in_use + t.failed + t.nothing;
        t.left = b.total.saturating_sub(reached);
        qlog!(
            "files: a batch of %d items ended: %d done, %d held by an import, %d changed, %d fonts in use, %d failed, %d held nothing, %d not reached",
            b.total as i32,
            t.done as i32,
            t.busy as i32,
            t.changed as i32,
            t.in_use as i32,
            t.failed as i32,
            t.nothing as i32,
            t.left as i32
        );
        if t.done + t.nothing > 0 {
            self.sizes_again();
        }
        self.select_end();
        // (stopped by its Stop: the items not reached were kept by choice, so the toast does not count them as failed;
        // left by the host's way out of Files, they are counted, as nobody chose to keep them)
        if b.stopped {
            t.left = 0;
        }
        let said = Self::batch_said(b.act, b.total, &t, b.said.as_deref(), b.back_to.as_deref(), &self.trash_label());
        if b.relist || !self.entries_gone(&b.gone) {
            self.reread();
        }
        self.done = b.notebooks.last().cloned().map(BrowserResult::NotebookBack);
        self.drop_press();
        said
    }

    /// What a batch's toast says. One item: what its card would have said (where it went; or its refusal's words, as
    /// "Importing now."). Several: how many went, then one sentence for each reason the others did not (counts, never
    /// names). Empty when there is nothing to say (an entry that held nothing to put back).
    fn batch_said(act: BatchAct, n: usize, t: &Tally, said: Option<&str>, back_to: Option<&str>, trash: &str) -> String {
        if n == 1 {
            return match act {
                BatchAct::Trash if t.done == 1 => cformat!(tr("Moved to %s"), trash),
                BatchAct::Restore if t.done == 1 => back_to.map_or_else(String::new, |w| cformat!(tr("Restored to %s."), w)),
                _ if t.nothing == 1 => String::new(),
                _ => said.unwrap_or("").to_string(),
            };
        }
        let mut parts: Vec<String> = Vec::new();
        match act {
            BatchAct::Trash if t.done == n => {
                // TRANSLATORS: a toast in Files: every file and folder selected (%d of them, from 2) went to the trash
                // folder on the Kindle's storage (%s, "grimoire/trash"). One line of about 1700 px at 44 px in bold.
                return cformat!(ng_("Moved %d item to %s", "Moved %d items to %s", n as i64), n as i32, trash);
            }
            BatchAct::Trash => {
                // TRANSLATORS: a toast in Files, before why the others were not moved (the sentences that follow it): how
                // many of the files and folders selected went to the trash folder (%s), of how many (the second %d,
                // from 2). Two lines at most with what follows, of about 1700 px at 44 px in bold.
                parts.push(cformat!(ng_("Moved %d of %d item to %s.", "Moved %d of %d items to %s.", n as i64), t.done as i32, n as i32, trash));
            }
            // (an entry that held nothing to put back is gone from the trash, its item never having left its folder:
            // counted with the ones put back, so the counts add up)
            BatchAct::Restore if t.done + t.nothing == n => {
                // TRANSLATORS: a toast in Files' Trash: every entry selected (%d, from 2) is back where it was (files and
                // folders in their folders, notebooks in the Library). One line of about 1700 px at 44 px in bold.
                return cformat!(ng_("Restored %d item.", "Restored %d items.", n as i64), n as i32);
            }
            BatchAct::Restore => {
                // TRANSLATORS: a toast in Files' Trash, before how many could not be put back (the sentence that follows
                // it): how many of the entries selected are back, of how many (the second %d, from 2). Two lines at most
                // with what follows, of about 1700 px at 44 px in bold.
                parts.push(cformat!(ng_("Restored %d of %d item.", "Restored %d of %d items.", n as i64), (t.done + t.nothing) as i32, n as i32));
            }
        }
        if t.busy > 0 {
            // TRANSLATORS: in a toast in Files, after "Moved 3 of 5 items to grimoire/trash.": how many were not moved
            // because an import is working on them (or on the folder they are in), as "Importing now." says of one.
            parts.push(cformat!(ng_("%d is in use by an import.", "%d are in use by an import.", t.busy as i64), t.busy as i32));
        }
        if t.changed > 0 {
            // TRANSLATORS: in a toast in Files, after "Moved 3 of 5 items to grimoire/trash.": how many were not moved
            // because they changed (or were replaced, or are gone) since they were listed, as "File changed. Try
            // again." says of one; the folder is read again.
            parts.push(cformat!(ng_("%d changed since it was listed.", "%d changed since they were listed.", t.changed as i64), t.changed as i32));
        }
        if t.in_use > 0 {
            // TRANSLATORS: in a toast in Files, after "Moved 3 of 5 items to grimoire/trash.": how many were not moved
            // because Settings has them as the font Grimoire is read in, or its Bold file (or they are a folder that
            // holds one), as "Font in use." says of one.
            parts.push(cformat!(ng_("%d is a font in use.", "%d are fonts in use.", t.in_use as i64), t.in_use as i32));
        }
        // (the items a stopped batch did not reach are counted with the ones that failed: they stay where they were)
        let failed = t.failed + t.left;
        if failed > 0 {
            parts.push(if act == BatchAct::Trash {
                // TRANSLATORS: in a toast in Files, after "Moved 3 of 5 items to grimoire/trash.": how many could not be
                // moved for another reason (grimoire.log says why), as "Couldn't move to trash." says of one.
                cformat!(ng_("%d could not be moved.", "%d could not be moved.", failed as i64), failed as i32)
            } else {
                // TRANSLATORS: in a toast in Files' Trash, after "Restored 3 of 5 items.": how many could not be put back
                // (the folder they came from is gone, their names are taken, or their record does not read), as
                // "Couldn't restore." says of one.
                cformat!(ng_("%d could not be restored.", "%d could not be restored.", failed as i64), failed as i32)
            });
        }
        parts.join(" ")
    }

    /// Entries of the folder shown went (a batch's: into the trash, or back out of it), as `entry_changed` does for one,
    /// all in one: the listing is told, and the rows made again from it once, keeping what each had read. Nothing is
    /// read again. False when the listing does not hold one of them (`reread` then).
    fn entries_gone(&mut self, names: &[Vec<u8>]) -> bool {
        if names.is_empty() {
            return true;
        }
        if !self.built {
            return false;
        }
        let Some(l) = self.listing.as_mut() else { return false };
        let ix: Option<Vec<usize>> = {
            let pos: std::collections::HashMap<&[u8], usize> = l.entries.iter().enumerate().map(|(i, e)| (e.name.as_slice(), i)).collect();
            names.iter().map(|n| pos.get(n.as_slice()).copied()).collect()
        };
        let Some(ix) = ix else { return false };
        for &i in &ix {
            l.entries[i].kind = FsKind::Other;
        }
        let gone: std::collections::HashSet<usize> = ix.into_iter().collect();
        let had: std::collections::HashMap<usize, Row> = self.rows.iter().filter(|r| r.ix != usize::MAX && !gone.contains(&r.ix)).map(|r| (r.ix, r.clone())).collect();
        self.rows.retain(|r| !gone.contains(&r.ix));
        let (keep, said) = (self.screen, self.toast.take());
        self.card = None;
        self.rebuild();
        if self.next.is_some() {
            self.sort_step(FS_SLICE_MS);
        }
        for r in self.rows.iter_mut().chain(self.next.iter_mut().flatten()) {
            if let Some(o) = had.get(&r.ix) {
                let stat = r.stat.or(o.stat);
                *r = Row { stat, ..o.clone() };
            }
        }
        self.screen = keep;
        self.toast = said;
        true
    }

    /// The batch's first slice, at once (a few items end in it): the end's toast then; otherwise the screen drawn as it
    /// is (the question gone, the rows as they were until the end) and the ticks go on with it (`tick`).
    fn batch_run(&mut self, a: &mut App) -> BrowserResult {
        if self.batch_step(BATCH_SLICE_MS) {
            return self.batch_finish(a);
        }
        self.redraw(a, RefreshMode::Ui);
        BrowserResult::None
    }

    /// The batch has done its last item: its end (`batch_end`), its staying notice gone, home where it is now, the
    /// screen drawn whole, the toast. What the host does after it (a notebook put back), else None.
    fn batch_finish(&mut self, a: &mut App) -> BrowserResult {
        let said = self.batch_end();
        app_notice_clear(a, NoticeKey::Batch);
        self.batch_notice = false;
        self.home_follows(a);
        self.redraw_full(a);
        if !said.is_empty() {
            let all = !said.contains(". ");
            app_toast(a, &said, if all { 2500 } else { 4000 });
        }
        self.done.take().unwrap_or(BrowserResult::None)
    }

    /// A batch at each tick: a slice, then its end; meanwhile, once it has gone on for a second, the staying notice
    /// with how far it is (its text asked again at most every NOTICE_EVERY_MS, which is as often as the panel redraws
    /// it). What the host does after its end is left in `done`.
    fn batch_tick(&mut self, a: &mut App, now: u32) {
        if self.batch_step(BATCH_SLICE_MS) {
            let r = self.batch_finish(a);
            if r != BrowserResult::None {
                self.done = Some(r);
            }
            return;
        }
        let Some(b) = self.batch.as_mut() else { return };
        if now.wrapping_sub(b.began) < 1000 || (b.notice_at != 0 && now.wrapping_sub(b.notice_at) < NOTICE_EVERY_MS) {
            return;
        }
        b.notice_at = now.max(1);
        let t = &b.tally;
        let k = (t.done + t.busy + t.changed + t.in_use + t.failed + t.nothing).min(b.total);
        let (k, n) = (k as i32, b.total as i32);
        let text = if b.act == BatchAct::Trash {
            // TRANSLATORS: the staying notice while Files moves the files and folders selected to the trash: how many it
            // has done (the first %d) of how many (the second). One line of about 900 px at 44 px.
            cformat!(tr("Moving to the trash: %d of %d..."), k, n)
        } else {
            // TRANSLATORS: the staying notice while Files' Trash puts the entries selected back: how many it has done
            // (the first %d) of how many (the second). One line of about 900 px at 44 px.
            cformat!(tr("Restoring: %d of %d..."), k, n)
        };
        app_notice(a, NoticeKey::Batch, &text);
        self.batch_notice = true;
    }

    /// A batch is hurried to its end (Files is left while it is at work): its items go on for at most `limit` ms more,
    /// then it stops, each item not reached left where it is (each one is moved whole or not at all), and the log says
    /// so with its counts. `batch_end` follows.
    fn batch_hurry(&mut self, limit: u32) {
        let t0 = real_now_ms();
        loop {
            let Some(b) = self.batch.as_ref() else { return };
            if b.next >= b.items.len() && (b.retrying || b.retry.is_empty()) {
                return; // (at its end already)
            }
            if real_now_ms().wrapping_sub(t0) < limit {
                if self.batch_step(BATCH_SLICE_MS) {
                    return;
                }
                continue;
            }
            if let Some(b) = self.batch.as_mut() {
                let t = &b.tally;
                let k = (t.done + t.busy + t.changed + t.in_use + t.failed + t.nothing).min(b.total);
                qlog!("files: batch stopped: %d of %d done", k as i32, b.total as i32);
                b.items.truncate(b.next);
                b.retry.clear();
                b.retrying = true;
            }
            break;
        }
    }

    /// Files is left while a batch is at work (the host's every way out of it: Files closed, the Library left as
    /// Grimoire quits, updates or opens something else, the home folder lost; it takes no key that would leave Files
    /// while one is at work): the batch goes on for at most BATCH_LEAVE_MS more and stops (`batch_hurry`), then ends as
    /// one that ran to its end does, the App's part too: its staying notice gone, home where it is now
    /// (`home_follows`: settings.ini never names a home folder that went to the trash), the toast. What the host does
    /// after it (a notebook put back: the Library read again), else None.
    pub fn batch_leave(&mut self, a: &mut App) -> BrowserResult {
        if self.batch.is_none() {
            return BrowserResult::None;
        }
        self.batch_hurry(BATCH_LEAVE_MS);
        let said = self.batch_end();
        app_notice_clear(a, NoticeKey::Batch);
        self.batch_notice = false;
        self.home_follows(a);
        if !said.is_empty() {
            app_toast(a, &said, if said.contains(". ") { 4000 } else { 2500 });
        }
        self.done.take().unwrap_or(BrowserResult::None)
    }

    /// A batch still at work where there is no App at hand (Files closed or opened again elsewhere: the host has
    /// called `batch_leave` first on each of its ways out, so this is for safety only): hurried and ended as there;
    /// home's move stays noted for the next `home_follows`.
    fn batch_stop(&mut self) {
        if self.batch.is_none() {
            return;
        }
        self.batch_hurry(BATCH_LEAVE_MS);
        let _ = self.batch_end();
    }

    /// The trash, as the Delete row and its toast name it (Grimoire's own folder's, relative to the storage): the
    /// Trash place's path, else the name the Library's Delete gives it (pdfimport::own_folder_shown), so the two
    /// never name one folder two ways.
    fn trash_label(&self) -> String {
        self.place_path(PlaceKind::Trash).map_or_else(|| crate::pdfimport::own_folder_shown("trash"), |p| p.to_string_lossy())
    }

    /// The open card's item, checked again before an act: its path and its stat then. Err: what the toast says, and
    /// the folder is read again.
    fn card_item(&self) -> Result<(StoragePath, FsStat), (String, Then)> {
        let changed = || (tr("File changed. Try again.").to_string(), Then::Relist);
        let c = self.card.as_ref().filter(|c| !c.goto).ok_or_else(changed)?;
        if !self.unchanged(c) {
            return Err(changed());
        }
        Ok((c.path.clone(), c.stat.ok_or_else(changed)?))
    }

    /// Rename on the open card (the tests' as the row's): the item checked again, not held by an import, and then
    /// the keyboard's item from now on. A name the keyboard cannot show exactly as it is is not offered to it, and
    /// the toast says why: one too long for it to hold (its end would be cut away), or one with a control character
    /// (which it leaves out), so a Done can never rename a file to a name nobody typed. Err: what the toast says,
    /// and what follows.
    fn rename_begin(&mut self) -> Result<Vec<u8>, (String, Then)> {
        let (path, stat) = self.card_item()?;
        let st = self.storage.as_ref().ok_or((tr("Couldn't rename.").to_string(), Then::Nothing))?;
        if st.busy(&path) {
            return Err((tr("Importing now.").to_string(), Then::Nothing));
        }
        let name = path.split_last().map(|(_, n)| n.to_vec()).unwrap_or_default();
        if name.len() >= KB_TEXT_MAX {
            return Err((name_refusal(NameRule::TooLong, &name, &name), Then::Nothing));
        }
        let mut shown = Keyboard::default();
        keyboard_open(&mut shown, "", &name);
        if shown.text.as_bytes() != name.as_slice() {
            let why = if control_in(&name).is_some() { name_refusal(NameRule::Control, &name, &name) } else { tr("Couldn't rename.").to_string() };
            return Err((why, Then::Nothing));
        }
        let dir = stat.mode & libc::S_IFMT as u32 == libc::S_IFDIR as u32;
        self.renaming = Some(Renaming { path, stat, dir });
        Ok(name)
    }

    /// The keyboard's name `new` for the item it is up for. The name it has (Done with nothing typed) renames
    /// nothing and checks nothing: None. Else the name rules first (their words), then the allow-list for the new
    /// name (its words: the keyboard stays), then fsview's rename, which never replaces and checks the item and
    /// the imports again: its new path, and its row under the new name (`entry_changed`).
    pub fn rename_to(&mut self, new: &[u8]) -> Result<Option<StoragePath>, (String, Then)> {
        let rn = self.renaming.clone().ok_or((tr("Couldn't rename.").to_string(), Then::Nothing))?;
        let (folder, old) = rn.path.split_last().map(|(f, n)| (f, n.to_vec())).unwrap_or_default();
        if new == old.as_slice() {
            return Ok(None);
        }
        if let Err(rule) = fsview_name_check(&old, new, rn.dir) {
            return Err((name_refusal(rule, &old, new), Then::Keyboard));
        }
        let st = self.storage.as_ref().ok_or((tr("Couldn't rename.").to_string(), Then::Nothing))?;
        if folder.join(new).is_some_and(|to| !st.can_write(&to)) {
            return Err((zone_refusal(new), Then::Keyboard));
        }
        // a font Settings names (or the folder it is in) takes its setting along: the names as they will be, which
        // Settings must be able to keep (a path too long for it is refused before anything is renamed)
        let mut named = self.fonts_named.clone();
        for rel in named.iter_mut() {
            let Some(part) = self.font_part(&rn.path, &rn.stat, rel) else { continue };
            let mut names: Vec<&str> = rel.split('/').collect();
            let Ok(name) = std::str::from_utf8(new) else { continue };
            names[part] = name;
            let moved = names.join("/");
            if !crate::userfonts::userfont_rel_ok(&moved) {
                return Err((name_refusal(NameRule::TooLong, &old, new), Then::Keyboard));
            }
            *rel = moved;
        }
        let to = st.rename(&rn.path, &rn.stat, new).map_err(|e| refusal(e, Act::Rename, &old, new))?;
        self.fonts_named = named;
        self.font_renamed = self.font_rel(&rn.path).zip(self.font_rel(&to));
        // (home, when it is the folder renamed or inside it, is where that folder is now: `home_follows`)
        if let Some(h) = self.home_path().filter(|h| path_under(h, &rn.path)) {
            let moved = StoragePath::new(&[to.as_bytes(), &h.as_bytes()[rn.path.as_bytes().len()..]].concat());
            if let Some(m) = moved.filter(|m| Home::parse(Home::Files(m.clone()).value().as_bytes()).is_some()) {
                self.home = Home::Files(m);
                self.home_moved = Some(self.home.clone());
            }
        }
        if !self.entry_changed(&old, Some(new)) {
            self.reread();
        }
        Ok(Some(to))
    }

    /// The host's part of a rename inside grimoire/fonts (`font_renamed`): what the font check found of the file
    /// (of a folder's files) goes to its new name, so that it is not checked again; and when Settings named it,
    /// settings.ini has the new path (`fonts_named`) and the font is applied from it, still drawing.
    fn font_follows(&mut self, a: &mut App) {
        let Some((old, new)) = self.font_renamed.take() else { return };
        crate::userfonts::userfonts_renamed(&old, &new);
        let [font, bold] = &self.fonts_named;
        if a.settings.font_file.as_str() != font || a.settings.font_bold.as_str() != bold {
            a.settings.font_file.set(font);
            a.settings.font_bold.set(bold);
            settings_save(&a.settings);
            crate::userfonts::userfonts_apply(a);
        }
    }

    /// The host's part of a rename or a delete of the home folder, or of a folder it is in (`home_moved`, 2.2, issue
    /// #160): settings.ini has home where that folder is now, so Grimoire still opens there; after a delete, no home
    /// line (Notebooks), with nothing said.
    fn home_follows(&mut self, a: &mut App) {
        let Some(to) = self.home_moved.take() else { return };
        a.settings.home.set(&to.value());
        settings_save(&a.settings);
    }

    /// The fonts Settings names, noted before a card or the rename keyboard acts (`fonts_named`).
    fn note_fonts(&mut self, a: &App) {
        self.fonts_named = [a.settings.font_file.as_str().to_string(), a.settings.font_bold.as_str().to_string()];
    }

    /// Delete on the open card: the item checked again and not held; then the card asks, as the Library asks before a
    /// notebook goes (`Delete "name"?`, with the Library's two answers). Nothing is moved until its Delete is tapped
    /// (`trash_card`). Err: what the toast says, and what follows.
    fn delete_ask(&mut self) -> Result<(), (String, Then)> {
        let (path, stat) = self.card_item()?;
        let st = self.storage.as_ref().ok_or((tr("Couldn't move to trash.").to_string(), Then::Nothing))?;
        if st.busy(&path) {
            return Err((tr("Importing now.").to_string(), Then::Nothing));
        }
        if self.font_in_use(&path, &stat) {
            return Err((Self::in_use_words(), Then::Nothing));
        }
        if let Some(c) = self.card.as_mut() {
            c.confirm = true;
        }
        Ok(())
    }

    fn in_use_words() -> String {
        // TRANSLATORS: a toast in Files: this font file (or a folder that holds it) is not deleted, because Settings
        // has it as the font Grimoire is read in, or as that font's Bold file (pick another font in Settings > Font
        // first). One line of about 1000 px at 44 px.
        tr("Font in use.").to_string()
    }

    /// The Delete question's title for a sheet whose title has `w` px: `Delete "name"?`, the name cut with "..."
    /// until the whole fits in either face a sheet's title is drawn in (a file's name can be 255 bytes).
    fn delete_title(name: &str, w: i32) -> String {
        let title = |n: &str| cformat!(tr("Delete \"%s\"?"), n);
        let wide = |t: &str| font_measure(FontFace::Title, ui_title_size(), t).max(font_measure(FontFace::Bold, ui_title_size(), t));
        let mut t = title(name);
        let mut n = name.chars().count();
        while n > 1 && wide(&t) > w {
            n -= 1;
            t = title(&format!("{}...", name.chars().take(n).collect::<String>()));
        }
        t
    }

    /// The Delete question's Delete: the item checked again, then into the trash with its record (fsview's trash,
    /// which checks the item and the imports again), and its row gone from the rows (`entry_changed`). The toast:
    /// where it went.
    fn trash_card(&mut self) -> Result<String, (String, Then)> {
        let (path, stat) = self.card_item()?;
        // (asked again here: the question may have stood a while, and nothing of a font in use is ever moved)
        if self.font_in_use(&path, &stat) {
            return Err((Self::in_use_words(), Then::Nothing));
        }
        let st = self.storage.as_ref().ok_or((tr("Couldn't move to trash.").to_string(), Then::Nothing))?;
        st.trash(&path, &stat).map_err(|e| refusal(e, Act::Trash, b"", b""))?;
        self.sizes_again();
        // (home, when it is the folder deleted or inside it, is Notebooks from now on: `home_follows`)
        if self.home_path().is_some_and(|h| path_under(h, &path)) {
            self.home = Home::Notebooks;
            self.home_moved = Some(Home::Notebooks);
        }
        if !path.split_last().is_some_and(|(_, name)| self.entry_changed(name, None)) {
            self.reread();
        }
        // TRANSLATORS: a toast in Files: the file or folder went to the trash folder on the Kindle's storage (%s).
        Ok(cformat!(tr("Moved to %s"), self.trash_label().as_str()))
    }

    /// Restore on the open card of a trash entry: the entry checked again, then put back by fsview's restore (a file
    /// or folder where its record says, " 2" when the name is taken; a notebook to the Library, given " 2" there by
    /// the store when its name is taken); its row is gone from the Trash place's rows (`entry_changed`). The toast
    /// (none when the entry held nothing to put back), and the notebook put back, for the host.
    fn restore_card(&mut self) -> Result<(Option<String>, Option<String>), (String, Then)> {
        // (never while Empty trash is at work on the rows: the screen offers no card then)
        if crate::bgwork_empty::empty_pending() {
            return Err((tr("Couldn't restore.").to_string(), Then::Relist));
        }
        let (path, _) = self.card_item()?;
        let entry = path.split_last().map(|(_, n)| n.to_vec()).unwrap_or_default();
        let st = self.storage.as_ref().ok_or((tr("Couldn't restore.").to_string(), Then::Nothing))?;
        let done = st.restore(&entry).map_err(|e| refusal(e, Act::Restore, b"", b""))?;
        self.sizes_again();
        // (a book back without its sidecar: the entry stays, listed as the sidecar's once the trash is read again)
        if matches!(done, Restored::Parted(_)) || !self.entry_changed(&entry, None) {
            self.reread();
        }
        // TRANSLATORS: a toast in Files' Trash: the item is back; %s is where (a folder on the Kindle's storage, such
        // as grimoire/photos, or the Library folder of a notebook). One line.
        let back_to = |w: &str| cformat!(tr("Restored to %s."), w);
        Ok(match done {
            Restored::File(p) | Restored::Parted(p) => (Some(back_to(&p.split_last().map_or_else(String::new, |(f, _)| f.to_string_lossy()))), None),
            Restored::Notebook(id) => {
                // (the store reads the Library once for the names taken, and that is the list here from now on)
                let mut nb = NotebookInfo::default();
                let rc = store_restored(&id, &mut nb, &mut self.books);
                self.book_keys = None;
                match rc {
                    -1 => qlog!("files: notebook %s is back, its notebook.ini did not read", &id),
                    -2 => qlog!("files: notebook %s is back under a name another notebook of its folder has: the new name could not be written", &id),
                    _ => {}
                }
                // (a page in the trash is listed by its notebook's name, which is known again now)
                for r in self.rows.iter_mut().filter(|r| r.trash.as_ref().is_some_and(|t| t.kind == TrashKind::Page)) {
                    r.title = None;
                }
                // (one whose notebook.ini did not read has no Library folder to name, and the Library does not list
                // it: nothing is claimed)
                let folder = if nb.folder.is_empty() { tr("Notebooks").to_string() } else { nb.folder.as_str().to_string() };
                ((rc != -1).then(|| back_to(&folder)), Some(id))
            }
            Restored::Nothing => (None, None),
        })
    }

    /// The trash's sizes are read again (a write changed the trash).
    fn sizes_again(&mut self) {
        self.sizes = None;
        self.sizes_tried = false;
    }

    /// Whether the screen shows sizes of the trash: Files' root with its Trash row, or the Trash place.
    fn wants_sizes(&self) -> bool {
        self.mode == BrowseMode::Place && ((self.at.is_none() && self.rows.iter().any(|r| r.place == Some(PlaceKind::Trash))) || self.in_trash_place())
    }

    /// One slice of the trash's size walk, and the rows in `vis` whose size it has now (into `changed`). True when it
    /// read (the tick's slice is spent).
    fn sizes_step(&mut self, vis: std::ops::Range<usize>, changed: &mut Vec<usize>) -> bool {
        if !self.wants_sizes() {
            return false;
        }
        if self.sizes.is_none() && !self.sizes_tried {
            self.sizes_tried = true;
            self.sizes = self.storage.as_ref().and_then(|st| st.trash_sizes().ok());
        }
        let Some(s) = self.sizes.as_mut() else { return false };
        let read = !s.done;
        if read {
            s.step(FS_SLICE_MS);
        }
        for i in vis {
            let r = &self.rows[i];
            let size = match (r.kind, r.place) {
                (RowKind::Trashed, _) if r.size.is_none() => s.size_of(r.name.as_bytes()),
                (RowKind::Place, Some(PlaceKind::Trash)) if r.size.is_none() && s.done => Some(s.total),
                _ => None,
            };
            if size.is_some() {
                self.rows[i].size = size;
                changed.push(i);
            }
        }
        read
    }

    // ---- Empty trash (2.3, issue #330) ----

    /// Whether the Trash place offers Empty trash now: Files, the Trash place read, an entry listed, the trash's size
    /// known (the question says it), and no Empty trash queued or running (the rows are being deleted then). An empty
    /// trash has none.
    fn empty_offered(&self) -> bool {
        self.mode == BrowseMode::Place
            && self.in_trash_place()
            && self.ready
            && self.rows.iter().any(|r| r.kind == RowKind::Trashed)
            && self.sizes.as_ref().is_some_and(|s| s.done)
            && !crate::bgwork_empty::empty_pending()
    }

    /// The chip's word, and the question's act.
    fn empty_word() -> &'static str {
        // TRANSLATORS: Files' Trash: the chip on its path bar (one or two words of at most about 400 px at 34 px in
        // bold), and the first answer of the question it opens (1470 px at 44 px in bold): every entry the Trash
        // lists is deleted for good, it cannot be restored.
        tr("Empty trash")
    }

    /// What the question says under its title: how many entries go, and their bytes.
    fn empty_text(card: &Card) -> String {
        let size = empty_size(card.empty_bytes);
        // TRANSLATORS: Files' Trash: the line under the title of the question Empty trash asks (on two lines at most
        // of about 1400 px at 44 px): %d is how many entries it lists, %s their size ("12 entries (3.4 MB) will be
        // deleted for good."); they cannot be restored after.
        let text = ng_("%d entry (%s) will be deleted for good.", "%d entries (%s) will be deleted for good.", card.empty_n as i64);
        cformat!(text, card.empty_n as i32, size.as_str())
    }

    /// The chip's tap: the question, with the entries the place lists now and their bytes (the size walk's). Nothing
    /// when Empty trash is not offered. False when it did nothing.
    fn empty_ask(&mut self, opener: Rect) -> bool {
        if !self.empty_offered() {
            return false;
        }
        let names: Vec<&[u8]> = self.rows.iter().filter(|r| r.kind == RowKind::Trashed).map(|r| r.name.as_bytes()).collect();
        let bytes = self.sizes.as_ref().and_then(|s| s.sum_of(names.iter().copied())).unwrap_or(0);
        self.card = Some(Card { empty: true, empty_n: names.len(), empty_bytes: bytes, opener, ..Default::default() });
        true
    }

    /// The question's Empty trash: the entries the place lists now, by name (the rows the question counted: nothing
    /// else, and nothing that comes into the trash after), asked of the job (bgwork_empty.rs). The question closes;
    /// the rows stay, with no card and no chip, until the job has ended (`trash_emptied`). False when nothing was
    /// asked (not offered any more, or one is queued already).
    fn empty_confirm(&mut self) -> bool {
        self.card = None;
        if !self.empty_offered() {
            return false;
        }
        let names: Vec<Vec<u8>> = self.rows.iter().filter(|r| r.kind == RowKind::Trashed).map(|r| r.name.as_bytes().to_vec()).collect();
        crate::bgwork_empty::empty_request(names)
    }

    /// Empty trash has ended (the host's, from the job's end, whatever screen Files is on): the trash's sizes are read
    /// again, the free space, and the folder shown (the Trash place's rows, in its listing's slices; the root's Trash
    /// row's size). Drawn when the Library is in front.
    pub fn trash_emptied(&mut self, a: &mut App) {
        if !self.open {
            return;
        }
        self.sizes_again();
        if let Some(st) = self.storage.as_ref() {
            self.free = st.free_bytes().zip(st.total_bytes());
        }
        if self.in_trash_place() {
            self.reread();
        }
        // (the root's Trash row says the trash's size again once the new walk is through)
        for r in self.rows.iter_mut().filter(|r| r.place == Some(PlaceKind::Trash)) {
            r.size = None;
        }
        if a.scr == ScreenId::Library && !a.asleep && !self.kb.open {
            self.redraw_full(a);
        }
    }

    // ---- drawing ----

    /// The screen: header, path line, rows, pager, and the card when one is open.
    pub fn draw(&mut self, a: &mut App) {
        hits_clear(&mut self.hits);
        self.row_rects.clear();
        self.drawn.clear();
        self.empty_drawn = false;
        let (aw, ah) = (a.w, a.h);
        self.aw = aw;
        let per = self.per_page(ah);
        self.per_last = per;
        self.screen = self.screen.min(self.rows.len().saturating_sub(1) / per);
        let c = &mut a.screen;
        canvas_fill(c, Rect::new(0, 0, aw, ah), 255);
        let m = gui_margin();
        // (no Back at the folder that is home, 2.2, issue #160: nothing is further up for it, as at the Library's
        // top, and the title stands where the Library's does; the path bar's parts still open the folders above)
        let home = self.at_home();
        // (Files' header buttons: Select where a row of the folder shown can be selected, 2.4, issue #481, and New text
        // note, #405; none while selecting, when Back leaves the selection, at home too. The picker has none)
        let selecting = self.sel.is_some();
        let mut actions: Vec<(IconKind, i32)> = Vec::new();
        if self.mode == BrowseMode::Place && !selecting {
            if self.any_selectable() {
                actions.push((IconKind::Check, B_SELECT));
            }
            actions.push((IconKind::Plus, B_NEW_TEXT));
        }
        let back = !home || selecting;
        let (head, acts) = gui_header(c, aw, self.title, back, &actions);
        if back {
            hits_add(&mut self.hits, head.back, B_BACK, 0);
        }
        for (r, id) in acts {
            hits_add(&mut self.hits, r, id, 0);
        }
        let th = head.foot;
        // the band: Files and the free space at the root, else the path (in Files the path bar)
        let band = Rect::new(m, th + u(24.0), aw - 2 * m, self.band_h());
        self.path_bar = band;
        self.sel_drawn.clear();
        if self.at.is_some() && self.mode == BrowseMode::Place && selecting {
            self.draw_select_bar(c, band);
        } else if self.at.is_some() && self.mode == BrowseMode::Place {
            self.draw_path_bar(c, band);
        } else if self.at.is_none() {
            let free = self.free;
            let low = free.is_some_and(|(f, _)| fsview_nearly_full(f));
            let left = if low {
                // TRANSLATORS: the file picker's top line when the Kindle has under 200 MB free (one line, about 800 px at 44 px).
                tr("Kindle storage nearly full.")
            } else {
                // TRANSLATORS: the file picker's name, the first word of its path line (small, in a band of 100 px).
                tr("Files")
            };
            font_draw_left(c, FontFace::Bold, ui_text_size(), Rect::new(band.x, band.y, band.w / 2, band.h), left, 0);
            if let Some((f, t)) = free {
                let line = free_line(f, t);
                let w = font_measure(FontFace::Regular, ui_text_size(), &line).min(band.w - u(40.0));
                font_draw_left(c, FontFace::Regular, ui_text_size(), Rect::new(band.x + band.w - w, band.y, w, band.h), &line, 0);
            }
        } else {
            let crumbs = self.crumbs();
            let cw = if self.capped { band.w * 55 / 100 } else { band.w };
            font_draw_left_name(c, FontFace::Bold, ui_text_size(), Rect::new(band.x, band.y, cw, band.h), &crumbs, 0);
            if self.capped {
                // TRANSLATORS: a folder in the file picker held more than it lists; %d is how many it shows (5000), at 34 px, right of the path.
                let line = cformat!(tr("Showing the first %d."), FS_LIST_MAX as i32);
                let r = Rect::new(band.x + cw, band.y, band.w - cw, band.h);
                ui_text(c, FontFace::Regular, ui_small_size(), ui_small_size() * 0.8, r, &line, 2, false, 0);
            }
        }
        // rows
        let first = self.screen * per;
        let y0 = band.y + band.h + u(10.0);
        // (down to the pager's rule, below)
        self.list_area = Rect::new(0, y0, aw, (ah - u(170.0) - u(10.0) - y0).max(0));
        let c = &mut a.screen;
        if let Some(none) = self.none_text() {
            font_draw_centered(c, FontFace::Bold, ui_text_size(), Rect::new(m, y0 + u(120.0), aw - 2 * m, u(100.0)), none, 0);
        }
        let covers = self.in_covers();
        // (Covers: what the tiles were drawn showing before this draw; the ones that changed are its stale ones)
        let before = (self.covers.take_shown(), std::mem::take(&mut self.tile_said));
        self.tiles_stale = RECT_EMPTY;
        self.tiles_drawn = true;
        for k in 0..per {
            let i = first + k;
            if i >= self.rows.len() {
                break;
            }
            // (Covers: a tile of the grid, tapped and held as a row is; no "..." of its own)
            let r = if covers { self.tile_rect(k, aw, ah) } else { Rect::new(m, y0 + k as i32 * u(150.0), aw - 2 * m, u(150.0) - u(12.0)) };
            if covers {
                self.draw_tile(&mut a.screen, r, i);
                let was = before.0.iter().find(|(p, _)| *p == self.rows[i].path).map(|(_, show)| (*show, before.1.iter().find(|(j, _)| *j == i).map_or("", |(_, t)| t.as_str())));
                if was.is_some_and(|w| w != (self.tile_show(i), self.tile_says(i).as_str())) {
                    self.tiles_stale = rect_union(self.tiles_stale, rect_inflate(r, u(4.0)));
                }
            } else {
                self.draw_row(&mut a.screen, r, i);
            }
            self.row_rects.push((i, r));
            self.drawn.push(self.rows[i].name.clone());
            hits_add(&mut self.hits, r, B_ROW, i as i32);
            // (no "..." while selecting: a tap anywhere on the row selects it)
            if !covers && !selecting && self.has_card(i) {
                let mr = Rect::new(r.x + r.w - u(130.0), r.y + u(14.0), u(110.0), r.h - u(28.0));
                hits_add(&mut self.hits, mr, B_MORE, i as i32);
            }
        }
        // pager
        let pages = self.pages(ah);
        let y = ah - u(170.0);
        let c = &mut a.screen;
        ui_rule(c, 0, aw, y - u(10.0), u(3.0), 0);
        let pr = Rect::new(m, y + u(15.0), u(220.0), u(170.0) - u(30.0));
        let nr = Rect::new(aw - m - u(220.0), pr.y, u(220.0), pr.h);
        ui_button(c, pr, IconKind::Prev, "", if self.screen > 0 { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        ui_button(c, nr, IconKind::Next, "", if self.screen + 1 < pages { ButtonStyle::Plain } else { ButtonStyle::Disabled });
        if self.screen > 0 {
            hits_add(&mut self.hits, pr, B_PREV, 0);
        }
        if self.screen + 1 < pages {
            hits_add(&mut self.hits, nr, B_NEXT, 0);
        }
        // TRANSLATORS: between the Library's page buttons (1320 px at 44 px).
        let pl = cformat!(tr("Page %d of %d"), self.screen as i32 + 1, pages as i32);
        font_draw_centered(c, FontFace::Bold, ui_text_size(), Rect::new(pr.x + pr.w, pr.y, nr.x - pr.x - pr.w, pr.h), &pl, 0);
        if self.card.is_some() {
            self.draw_card(a);
        }
        a.toast_floor = 0;
        // the rename keyboard over it all (2.2, issue #144); a toast stays above its keys
        if self.kb.open {
            keyboard_draw(&mut self.kb, &mut a.screen, Rect::new(0, 0, aw, ah));
            a.toast_floor = self.kb.area.y;
        }
    }

    /// What the screen says in place of rows when the folder shown, read, has none: the Trash place that the trash is
    /// empty (2.3, issue #330: after Empty trash, or before anything was deleted), any other folder that it holds
    /// nothing to use. None while there are rows, or the folder is still being read.
    fn none_text(&self) -> Option<&'static str> {
        if !self.rows.is_empty() || !self.ready {
            return None;
        }
        Some(if self.in_trash_place() {
            // TRANSLATORS: Files' Trash with no entry in it (after Empty trash, or before anything was deleted): one
            // line, 44 px in bold, centred, at most about 1400 px.
            tr("The trash is empty.")
        } else {
            // TRANSLATORS: a folder in the file picker with nothing in it a PDF import can use (one line, 44 px,
            // centred).
            tr("Nothing here to use.")
        })
    }

    /// The rename keyboard's area while it is up (where a hardware key's input goes, app_type_text), None otherwise.
    pub fn keyboard_area(&self) -> Option<Rect> {
        (self.open && self.kb.open && !rect_is_empty(self.kb.area)).then_some(self.kb.area)
    }

    /// Files' path bar (2.2): the path's parts on the left, each a target the bar's height (a tap on one opens it;
    /// on the last, the folder shown, the Go to sheet), and the Sort and Show chips on the right. A path too long for
    /// its room loses the parts after Files first, to one "...", which opens the last of them.
    fn draw_path_bar(&mut self, c: &mut Canvas, band: Rect) {
        let fs = ui_text_size();
        let small = ui_small_size();
        // the chips, right to left: Show, then Sort
        let chip = |c: &mut Canvas, x_right: i32, icon: IconKind, label: &str| -> Rect {
            let iw = u(70.0);
            let w = (u(30.0) + iw + u(14.0) + font_measure(FontFace::Bold, small, label) + u(30.0)).clamp(u(220.0), band.w / 3);
            let r = Rect::new(x_right - w, band.y + u(10.0), w, band.h - u(20.0));
            ui_frame(c, r, u(16.0), 255, true, 0);
            ui_frame(c, r, u(16.0), 0, false, u(3.0));
            ui_icon(c, icon, Rect::new(r.x + u(24.0), r.y + (r.h - iw) / 2, iw, iw), 0);
            let tx = r.x + u(24.0) + iw + u(14.0);
            // (a word, not a name: the fit check hears of one cut short; one too long for a third of a narrow
            // screen's bar, #365, takes two lines)
            ui_text(c, FontFace::Bold, small, small, Rect::new(tx, r.y, r.x + r.w - tx - u(20.0), r.h), label, 2, false, 0);
            r
        };
        // (none in the trash: it keeps its own order, by the time in each name, and lists all it holds. Its one chip
        // there is Empty trash, 2.3, issue #330, once there is an entry and the trash's size is known)
        self.empty_drawn = self.empty_offered();
        let room_end = if self.in_trash_place() {
            if self.empty_drawn {
                let empty = chip(c, band.x + band.w, IconKind::Trash, Self::empty_word());
                hits_add(&mut self.hits, empty, B_EMPTY, 0);
                empty.x - u(30.0)
            } else {
                band.x + band.w
            }
        } else {
            let show = chip(c, band.x + band.w, IconKind::Eye, self.show_label());
            let sort = chip(c, show.x - u(20.0), IconKind::Sort, self.sort_label());
            let view = chip(c, sort.x - u(20.0), IconKind::Grid, self.view_label());
            hits_add(&mut self.hits, show, B_SHOW, 0);
            hits_add(&mut self.hits, sort, B_SORT, 0);
            hits_add(&mut self.hits, view, B_VIEW, 0);
            view.x - u(30.0)
        };
        // the path's parts in the room left
        let room = Rect::new(band.x, band.y, room_end - band.x, band.h);
        let parts = self.crumb_list();
        if parts.is_empty() || room.w <= 0 {
            return;
        }
        let sep = " > ";
        let sep_w = font_measure(FontFace::Regular, fs, sep);
        let cap = (room.w * 2 / 5).max(u(200.0));
        let widths: Vec<i32> = parts.iter().map(|p| font_measure(FontFace::Bold, fs, &p.0).min(cap)).collect();
        let more_w = font_measure(FontFace::Bold, fs, "...");
        // all of them, else Files, "..." (for the parts from 1 to from - 1: it opens the last of them) and the parts
        // from `from` on; the folder shown is always there
        let n = parts.len();
        let width_of = |from: usize| -> i32 {
            if from == 0 {
                widths.iter().sum::<i32>() + sep_w * (n as i32 - 1)
            } else {
                widths[0] + more_w + widths[from..].iter().sum::<i32>() + sep_w * (n - from + 1) as i32
            }
        };
        let mut from = 0;
        while width_of(from) > room.w {
            let next = if from == 0 { 2 } else { from + 1 };
            if next > n - 1 {
                break;
            }
            from = next;
        }
        let mut shown: Vec<(usize, i32, String)> = Vec::new();
        if from == 0 {
            shown.extend(parts.iter().enumerate().map(|(i, p)| (i, widths[i], p.0.clone())));
        } else {
            shown.push((0, widths[0], parts[0].0.clone()));
            shown.push((from - 1, more_w, "...".to_string()));
            shown.extend(parts.iter().enumerate().skip(from).map(|(i, p)| (i, widths[i], p.0.clone())));
        }
        let mut x = room.x;
        let last = shown.len() - 1;
        for (k, (i, w, label)) in shown.into_iter().enumerate() {
            let w = w.min(room.x + room.w - x).max(0);
            font_draw_left_name(c, FontFace::Bold, fs, Rect::new(x, band.y, w, band.h), &label, 0);
            // (its target reaches half way into the separators either side, the bar's height)
            let pad = if k == 0 { 0 } else { sep_w / 2 };
            let hit_w = w + pad + if k == last { 0 } else { sep_w / 2 };
            hits_add(&mut self.hits, Rect::new(x - pad, band.y, hit_w, band.h), B_CRUMB, i as i32);
            x += w;
            if k != last {
                font_draw_left(c, FontFace::Regular, fs, Rect::new(x, band.y, sep_w, band.h), sep, 0);
                x += sep_w;
            }
        }
        if self.capped {
            let line = cformat!(tr("Showing the first %d."), FS_LIST_MAX as i32);
            font_draw_left(c, FontFace::Regular, small * 0.8, Rect::new(room.x, band.y + band.h - u(36.0), room.w, u(36.0)), &line, 0);
        }
    }

    /// The selection bar's count and chips (id, icon, word, whether it takes a tap), as drawn, and as the ticks compare
    /// with what was drawn (`sel_tick`). Delete and Restore wait for Select all's stats (`sel_scan`); while a batch is
    /// at work, Stop is in Done's place and the one chip that takes a tap (Done ends nothing then, and the bar keeps
    /// its width).
    fn sel_chips(&self) -> (String, Vec<(i32, IconKind, &'static str, bool)>) {
        let n = self.selected_count();
        // TRANSLATORS: Files' selection bar, at its left while files and folders are being selected: how many are
        // selected (%d from 0). At 44 px in bold, about 500 px (it gets smaller where the chips beside it are wide).
        let count = cformat!(ng_("%d selected", "%d selected", n as i64), n as i32);
        let word = if self.all_selected() {
            // TRANSLATORS: Files' selection bar: the chip that takes every file and folder out of the selection, once
            // every one that can be selected is (one or two words of at most about 400 px at 34 px in bold). The
            // context: Files ticks items (files, folders, trash entries), where the Pages view's Select none ticks pages.
            c_("files", "Select none")
        } else {
            // TRANSLATORS: Files' selection bar: the chip that selects every file and folder of the folder shown that
            // can be selected, on every screen (one or two words of at most about 400 px at 34 px in bold). The context:
            // Files ticks items (files, folders, trash entries), where the Pages view's Select all ticks pages.
            c_("files", "Select all")
        };
        let mut chips: Vec<(i32, IconKind, &'static str, bool)> = vec![(B_SEL_ALL, IconKind::Check, word, true)];
        if self.in_trash_place() {
            chips.push((B_SEL_RESTORE, IconKind::Undo, tr("Restore"), self.sel_restorable()));
            chips.push((B_SEL_PURGE, IconKind::Trash, Self::purge_word(), self.sel_purgeable()));
        } else {
            chips.push((B_SEL_DELETE, IconKind::Trash, tr("Delete"), n > 0));
        }
        if self.batch.is_some() {
            // (a batch at work: Stop in Done's place, the one chip that takes a tap)
            // TRANSLATORS: also Files' selection bar while it moves or restores the items selected: ends that at once,
            // the items not reached staying where they are (a chip of one or two words, at most about 400 px at 34 px
            // in bold).
            chips.push((B_SEL_STOP, IconKind::None, tr("Stop"), true));
        } else {
            chips.push((B_SEL_DONE, IconKind::None, tr("Done"), true));
        }
        let ready = self.sel_scan.is_none();
        for ch in chips.iter_mut() {
            ch.3 &= ch.0 == B_SEL_STOP || (self.batch.is_none() && (ready || !matches!(ch.0, B_SEL_DELETE | B_SEL_RESTORE)));
        }
        (count, chips)
    }

    /// The selection bar (2.4, issue #481), in the path bar's place while Files is selecting: how many are selected at
    /// the left, and at the right, chips as the path bar's: Select all (Select none once every row that can be
    /// selected is), what applies to every item selected (Delete; in the Trash place Restore and Delete for good), and
    /// Done. A chip that does not apply now is grey and takes no tap. Chips too wide together for the bar share what it
    /// leaves the count, their words on two lines.
    fn draw_select_bar(&mut self, c: &mut Canvas, band: Rect) {
        let small = ui_small_size();
        let (count, chips) = self.sel_chips();
        let (iw, gap) = (u(70.0), u(20.0));
        let mut ws: Vec<i32> = chips
            .iter()
            .map(|ch| (u(60.0) + if ch.1 == IconKind::None { 0 } else { iw + u(14.0) } + font_measure(FontFace::Bold, small, ch.2)).max(u(220.0)))
            .collect();
        let count_w = font_measure(FontFace::Bold, ui_text_size(), &count).min(band.w / 4) + u(30.0);
        let room = band.w - count_w - gap * (chips.len() as i32 - 1);
        let total: i32 = ws.iter().sum();
        if total > room && total > 0 {
            for w in ws.iter_mut() {
                *w = (*w as i64 * room as i64 / total as i64) as i32;
            }
        }
        let mut x = band.x + band.w;
        let mut drawn: Vec<(String, bool)> = Vec::new();
        for (k, &(id, icon, label, on)) in chips.iter().enumerate().rev() {
            let r = Rect::new(x - ws[k], band.y + u(10.0), ws[k], band.h - u(20.0));
            let ink = if on { 0 } else { 160 };
            ui_frame(c, r, u(16.0), 255, true, 0);
            ui_frame(c, r, u(16.0), ink, false, u(3.0));
            if icon == IconKind::None {
                ui_text(c, FontFace::Bold, small, small, Rect::new(r.x + u(20.0), r.y, r.w - u(40.0), r.h), label, 2, true, ink);
            } else {
                ui_icon(c, icon, Rect::new(r.x + u(24.0), r.y + (r.h - iw) / 2, iw, iw), ink);
                let tx = r.x + u(24.0) + iw + u(14.0);
                ui_text(c, FontFace::Bold, small, small, Rect::new(tx, r.y, r.x + r.w - tx - u(20.0), r.h), label, 2, false, ink);
            }
            if on {
                hits_add(&mut self.hits, r, id, 0);
            }
            drawn.push((label.to_string(), on));
            x = r.x - gap;
        }
        drawn.reverse();
        ui_text(c, FontFace::Bold, ui_text_size(), small, Rect::new(band.x, band.y, (x + gap - u(10.0) - band.x).max(0), band.h), &count, 2, false, 0);
        self.sel_drawn = std::iter::once((count, true)).chain(drawn).collect();
    }

    /// A row's check box while selecting (2.4, issue #481), in its "..."'s place: empty, or filled with a check when
    /// the row is selected.
    fn draw_check_box(c: &mut Canvas, place: Rect, on: bool) {
        let s = u(76.0).min(place.w).min(place.h);
        let b = Rect::new(place.x + (place.w - s) / 2, place.y + (place.h - s) / 2, s, s);
        ui_frame(c, b, u(10.0), if on { 0 } else { 255 }, true, 0);
        ui_frame(c, b, u(10.0), 0, false, u(4.0));
        if on {
            ui_icon(c, IconKind::Check, rect_inflate(b, -u(12.0)), 255);
        }
    }

    /// The Sort chip's word: the order in use (a tap takes the next: name, newest, size).
    fn sort_label(&self) -> &'static str {
        match self.prefs.sort {
            // TRANSLATORS: Files' Sort chip on its path bar while the newest files come first (one word of about
            // 220 px at 34 px in bold; a tap sorts by size, the largest first).
            1 => tr("Newest"),
            2 => tr("Size"),
            // TRANSLATORS: Files' Sort chip on its path bar while the rows go by name (one word of about 220 px at
            // 34 px in bold; a tap puts the newest first).
            _ => tr("Name"),
        }
    }

    /// The View chip's word: the view in use (a tap takes the other).
    fn view_label(&self) -> &'static str {
        if self.view == 1 {
            // TRANSLATORS: Files' View chip on its path bar while the files show as a grid of their previews (one word
            // of about 220 px at 34 px in bold; a tap shows them as a list).
            tr("Covers")
        } else {
            // TRANSLATORS: Files' View chip on its path bar while the files show as a list of rows (one word of about
            // 220 px at 34 px in bold; a tap shows a grid of their previews). Also the Graph's List tab.
            tr("List")
        }
    }

    fn show_label(&self) -> &'static str {
        if self.prefs.show == 1 {
            // TRANSLATORS: Files' Show chip on its path bar: every file is listed (others greyed, never opened), at
            // 34 px in bold, about 360 px. A tap shows only the files Grimoire can use.
            tr("All files")
        } else {
            // TRANSLATORS: Files' Show chip on its path bar: only the files Grimoire can use are listed, at 34 px in
            // bold, about 360 px. A tap lists every file.
            tr("PDFs, pictures, fonts")
        }
    }

    /// Whether row `i` has a card (its `...`, a tap or a hold opens it). A trash entry's (Restore) none while an Empty
    /// trash is queued or running (2.3, issue #330): its rows are being deleted.
    fn has_card(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(|r| {
            matches!(r.kind, RowKind::Pdf | RowKind::Dir | RowKind::Picture | RowKind::Font | RowKind::Other | RowKind::Text) || (Self::restorable(r) && !crate::bgwork_empty::empty_pending())
        })
    }

    /// A row's icon (a list row's, a Covers tile's without a preview).
    fn row_icon(row: &Row) -> IconKind {
        match (row.kind, row.place) {
            (RowKind::Place, Some(PlaceKind::Import)) => IconKind::Download,
            (RowKind::Place, Some(PlaceKind::Documents)) => IconKind::Folder,
            (RowKind::Place, Some(PlaceKind::Downloads)) => IconKind::Download,
            (RowKind::Place, Some(PlaceKind::Templates)) => IconKind::Paper,
            (RowKind::Place, Some(PlaceKind::Photos)) => IconKind::Image,
            (RowKind::Place, Some(PlaceKind::Fonts | PlaceKind::KindleFonts)) => IconKind::Font,
            (RowKind::Place, Some(PlaceKind::PdfCopies)) => IconKind::Pdf,
            (RowKind::Place, Some(PlaceKind::Trash)) => IconKind::Trash,
            (RowKind::Place, Some(PlaceKind::Notes)) => IconKind::Rename,
            (RowKind::Place, _) => IconKind::Files,
            (RowKind::Dir, _) => IconKind::Folder,
            (RowKind::Pdf, _) => IconKind::Pdf,
            (RowKind::Look, _) => IconKind::Update,
            (RowKind::ShowCard, _) => IconKind::Pin,
            (RowKind::Picture, _) => IconKind::Image,
            (RowKind::Font, _) => IconKind::Font,
            (RowKind::Other, _) => IconKind::FileOther,
            (RowKind::Text, _) => IconKind::Rename,
            (RowKind::Link, _) => IconKind::LinkOff,
            (RowKind::Trashed, _) if row.trash.as_ref().is_some_and(|t| t.kind == TrashKind::File) => IconKind::FileOther,
            (RowKind::Trashed, _) if row.dir => IconKind::Notebook,
            (RowKind::Trashed, _) => IconKind::Paper,
        }
    }

    fn draw_row(&self, c: &mut Canvas, r: Rect, i: usize) {
        let row = &self.rows[i];
        // (while selecting, 2.4, issue #481: a row that can be selected has a check box in its "..."'s place, and a
        // row selected a heavier frame too; a row that cannot be has neither, and no "...")
        let selecting = self.sel.is_some();
        let boxed = selecting && self.selectable(row);
        let picked = boxed && self.is_selected(row);
        let more = !selecting && self.has_card(i);
        canvas_fill(c, Rect::new(r.x - u(4.0), r.y - u(4.0), r.w + u(8.0), r.h + u(8.0)), 255);
        ui_frame(c, r, u(12.0), 0, false, if picked { u(9.0) } else { u(3.0) });
        // (a file Grimoire cannot use, and a link, greyed: Show all lists them so the folder is seen whole)
        let ink = if matches!(row.kind, RowKind::Other | RowKind::Link) { 110 } else { 0 };
        ui_icon(c, Self::row_icon(row), Rect::new(r.x + u(20.0), r.y + u(20.0), u(90.0), r.h - u(40.0)), ink);
        let right = if more || boxed { u(150.0) } else { u(30.0) };
        let tx = r.x + u(140.0);
        let tw = r.w - u(140.0) - right;
        let label = self.row_label(row);
        let sub = self.row_sub(row);
        let notes = row.kind == RowKind::Pdf && row.notebook.is_some();
        let (name_r, sub_r) = if sub.is_empty() && !notes {
            (Rect::new(tx, r.y, tw, r.h), RECT_EMPTY)
        } else {
            (Rect::new(tx, r.y + u(10.0), tw, r.h * 55 / 100), Rect::new(tx, r.y + r.h * 55 / 100, tw, r.h * 40 / 100))
        };
        if matches!(row.kind, RowKind::Place | RowKind::Look | RowKind::ShowCard) {
            font_draw_left(c, FontFace::Bold, ui_text_size(), name_r, &label, 0);
        } else {
            font_draw_left_name(c, FontFace::Bold, ui_text_size(), name_r, &label, ink);
        }
        if !rect_is_empty(sub_r) {
            let mut sw = sub_r.w;
            if notes {
                // TRANSLATORS: a PDF in the file picker that a notebook already holds (its notes are there); a tag at the
                // right of the row under its name (about 260 px at 34 px).
                let t = tr("has notes");
                let w = (font_measure(FontFace::Bold, ui_small_size(), t) + u(20.0)).min(sub_r.w / 2);
                font_draw_left(c, FontFace::Bold, ui_small_size(), Rect::new(sub_r.x + sub_r.w - w, sub_r.y, w, sub_r.h), t, 0);
                sw = sub_r.w - w - u(20.0);
            }
            let r2 = Rect::new(sub_r.x, sub_r.y, sw, sub_r.h);
            if row.kind == RowKind::Place || row.kind == RowKind::Dir {
                font_draw_left_name(c, FontFace::Regular, ui_small_size(), r2, &sub, 0);
            } else {
                font_draw_left(c, FontFace::Regular, ui_small_size(), r2, &sub, ink);
            }
        }
        let mr = Rect::new(r.x + r.w - u(130.0), r.y + u(14.0), u(110.0), r.h - u(28.0));
        if boxed {
            Self::draw_check_box(c, mr, picked);
        } else if more {
            ui_button(c, mr, IconKind::More, "", ButtonStyle::Plain);
        }
    }

    /// What row `i`'s Covers tile shows now: a PDF's, a picture's or a font's preview once it is there, the hourglass
    /// until then (its stat still to come, its file to be looked up, its job queued or running), else its kind's icon
    /// (a folder, any other file, a file gone, one whose job ended without a preview).
    fn tile_show(&self, i: usize) -> TileShow {
        let r = &self.rows[i];
        if !matches!(r.kind, RowKind::Pdf | RowKind::Picture | RowKind::Font) {
            return TileShow::Icon;
        }
        match r.stat {
            Some(s) => self.covers.show(&r.path, &s),
            None if !r.stat_tried && r.ix != usize::MAX => TileShow::Loading,
            None => TileShow::Icon,
        }
    }

    /// What row `i`'s Covers tile says under its name: the Import place's status, as the list's row says it under
    /// its name (waiting, the page an import is on, failed, imported); nothing anywhere else.
    fn tile_says(&self, i: usize) -> String {
        let r = &self.rows[i];
        if matches!(r.kind, RowKind::Pdf | RowKind::Dir) && self.under_import() && r.status != RowStatus::None {
            self.status_text(&r.status)
        } else {
            String::new()
        }
    }

    /// A Covers tile (2.2): the file's preview in a box of its shape (at most its size, so a preview is drawn pixel for
    /// pixel), the hourglass while it is to come, else the kind's icon; its name under it, and under that what the
    /// list's row says of an import.
    fn draw_tile(&mut self, c: &mut Canvas, r: Rect, i: usize) {
        canvas_fill(c, rect_inflate(r, u(4.0)), 255);
        let name_h = u(70.0);
        let pic = Rect::new(r.x, r.y, r.w, r.h - name_h - u(10.0));
        let s = (pic.w as f32 / PREVIEW_W as f32).min(pic.h as f32 / PREVIEW_H as f32).min(1.0);
        let (bw, bh) = ((PREVIEW_W as f32 * s) as i32, (PREVIEW_H as f32 * s) as i32);
        // (the box and its name together, in the middle of the tile)
        let bx = Rect::new(pic.x + (pic.w - bw) / 2, pic.y + ((pic.h - bh) / 2).max(0), bw, bh);
        let show = self.tile_show(i);
        let says = self.tile_says(i);
        let row = &self.rows[i];
        let ink = if matches!(row.kind, RowKind::Other | RowKind::Link) { 110 } else { 0 };
        match show {
            TileShow::Preview => {
                if let Some(p) = row.stat.and_then(|st| self.covers.preview(&row.path, &st)) {
                    canvas_blit_fit(c, p, bx);
                }
            }
            TileShow::Loading => ui_tile_loading(c, bx),
            TileShow::Icon => {
                let s = bx.w.min(bx.h) / 2;
                ui_icon(c, Self::row_icon(row), Rect::new(bx.x + (bx.w - s) / 2, bx.y + (bx.h - s) / 2, s, s), ink);
            }
        }
        ui_frame(c, bx, u(8.0), 0, false, u(3.0));
        // (while selecting, 2.4, issue #481: a tile that can be selected has a round box in its corner, filled with a
        // check and its frame heavier when it is selected)
        if self.sel.is_some() && self.selectable(row) {
            let picked = self.is_selected(row);
            if picked {
                ui_frame(c, bx, u(8.0), 0, false, u(9.0));
            }
            let m = u(64.0).min(bx.w / 3).max(1);
            let cr = Rect::new(bx.x + bx.w - m - u(10.0), bx.y + u(10.0), m, m);
            ui_frame(c, cr, m / 2, if picked { 0 } else { 255 }, true, 0);
            ui_frame(c, cr, m / 2, 0, false, u(4.0));
            if picked {
                ui_icon(c, IconKind::Check, rect_inflate(cr, -u(10.0)), 255);
            }
        }
        // the name right under its box: centred on it when it fits the tile, else cut as names are
        let label = self.row_label(row);
        let lw = font_measure(FontFace::Bold, ui_small_size(), &label);
        let lx = if lw <= r.w { (bx.x + bx.w / 2 - lw / 2).clamp(r.x, r.x + r.w - lw) } else { r.x };
        let name = Rect::new(lx, bx.y + bx.h + u(10.0), lw.min(r.w), name_h);
        font_draw_left_name(c, FontFace::Bold, ui_small_size(), name, &label, ink);
        // (the status in what is left of the tile under the name, on two lines at most)
        let under = Rect::new(r.x, name.y + name.h, r.w, r.y + r.h - name.y - name.h);
        if !says.is_empty() && under.h > 0 {
            ui_text(c, FontFace::Regular, ui_small_size(), ui_small_size() * 0.8, under, &says, 2, false, ink);
        }
        let p = row.path.clone();
        self.covers.note(&p, show);
        self.tile_said.retain(|(j, _)| *j != i);
        self.tile_said.push((i, says));
    }

    /// Row `i` again, alone (a count, status or key arrived; in Covers, its preview): the rect to refresh, empty when
    /// it is not on screen.
    pub fn redraw_row(&mut self, a: &mut App, i: usize) -> Rect {
        let Some(&(_, r)) = self.row_rects.iter().find(|(k, _)| *k == i) else { return RECT_EMPTY };
        if self.card.is_some() || self.kb.open {
            return RECT_EMPTY; // (the card or the keyboard covers it: the next draw has it right)
        }
        if self.in_covers() {
            self.draw_tile(&mut a.screen, r, i);
        } else {
            self.draw_row(&mut a.screen, r, i);
        }
        // (a press under way on it keeps its pressed look, so the lift that takes the look off leaves it plain)
        if let Some(p) = self.pressed_rect.filter(|p| rect_overlaps(*p, r)) {
            canvas_invert(&mut a.screen, p);
        }
        rect_inflate(r, u(4.0))
    }

    fn draw_card(&mut self, a: &mut App) {
        let Some(card) = self.card.take() else { return };
        if !card.goto && !card.empty && card.ask == SelAsk::None && self.card_row(&card).is_none() {
            return; // (its file is not listed now: no card)
        }
        let (details, mut lines) = self.card_lines(&card);
        let (aw, ah) = (a.w, a.h);
        if card.confirm || card.empty || card.ask != SelAsk::None {
            // the Delete question, drawn as the Library draws it for a notebook: its sheet, its title, its two rows;
            // the Empty trash question (2.3, issue #330) the same, with what goes and how much under its title; and the
            // questions about the items selected (2.4, issue #481), Delete's as Delete's, Delete for good's as Empty
            // trash's
            let (rh, gap) = (u(140.0), u(20.0));
            let says = if card.empty || card.ask == SelAsk::Purge { Self::empty_text(&card) } else { String::new() };
            let says_h = if says.is_empty() { 0 } else { u(150.0) };
            let mut rect = crate::library::sheet_rect(aw, ah, u(120.0) + u(72.0) + says_h + lines.len() as i32 * (rh + gap));
            // (its Delete, the first row, clear of the card row that opened it: question_dy)
            let first = ui_sheet_inner(rect, true);
            rect.y += Self::question_dy(rect, Rect::new(first.x, first.y + says_h, first.w, rh), card.opener, ah);
            // Drawn for the first time, or at a new place (the screen turned): not shown yet, and no contact answers
            // it until it has been (card_pointer). Every draw of it is invalidated in the same call.
            if rect != card.asked {
                app_ask(a);
            }
            let one = match (card.ask, &self.selected_rows()[..]) {
                (SelAsk::None, _) => self.card_row(&card).map(|r| r.name.clone()),
                (SelAsk::Trash, [i]) => Some(self.rows[*i].name.clone()),
                _ => None,
            };
            let title = match one {
                Some(name) if !card.empty => Self::delete_title(&name, rect.w - u(160.0)),
                _ => details.clone(),
            };
            let c = &mut a.screen;
            let mut inner = ui_sheet(c, rect, &title);
            if says_h > 0 {
                ui_text(c, FontFace::Regular, ui_text_size(), ui_small_size(), Rect::new(inner.x, inner.y, inner.w, says_h - u(20.0)), &says, 2, false, 0);
                inner.y += says_h;
            }
            let mut hits = HitList::default();
            for (i, (id, arg, icon, label)) in lines.iter().enumerate() {
                let r = Rect::new(inner.x, inner.y + i as i32 * (rh + gap), inner.w, rh);
                ui_frame(c, r, u(16.0), 255, true, 0);
                ui_frame(c, r, u(16.0), 0, false, if matches!(*id, B_DELETE_YES | B_EMPTY_YES | B_SEL_YES | B_PURGE_YES) { u(6.0) } else { u(3.0) });
                ui_icon(c, *icon, Rect::new(r.x + u(20.0), r.y + u(15.0), rh - u(30.0), rh - u(30.0)), 0);
                font_draw_left(c, FontFace::Bold, ui_text_size(), Rect::new(r.x + rh + u(10.0), r.y, r.w - rh - u(30.0), r.h), label, 0);
                hits_add(&mut hits, r, *id, *arg);
            }
            self.card = Some(Card { rect, hits, asked: rect, ..card });
            return;
        }
        let cw = (aw - 2 * u(40.0)).min(u(980.0));
        let rh = u(130.0);
        let gap = u(12.0);
        // (why the card has no Rename and Delete, issue #476: a line above Cancel)
        let why = if card.goto { None } else { self.card_row(&card).and_then(|r| self.card_why(r)) };
        let why_h = if why.is_some() { u(100.0) } else { 0 };
        // (the Go to sheet's folders that do not fit the screen are left out, from their end: Files' root lists
        // every place, and All storage every folder. The rows after them are kept: Set as home, Reset home to
        // Notebooks and Cancel)
        let fit = ((ah - 2 * u(40.0) - 2 * u(24.0) - u(80.0) - why_h + gap) / (rh + gap)).max(2) as usize;
        if lines.len() > fit {
            let tail = lines.iter().rev().take_while(|l| l.0 != B_GOTO).count();
            let keep = fit.saturating_sub(tail).min(lines.len() - tail);
            lines.drain(keep..lines.len() - tail);
        }
        let ch = u(24.0) * 2 + u(80.0) + lines.len() as i32 * (rh + gap) - gap + why_h;
        let anchor = if card.goto {
            Rect::new(self.path_bar.x, self.path_bar.y, self.path_bar.w, self.path_bar.h)
        } else {
            self.row_rects.iter().find(|(k, _)| *k == card.row).map_or(Rect::new(aw / 4, ah / 3, aw / 2, u(138.0)), |x| x.1)
        };
        let rect = popout_place(cw, ch, anchor, Rect::new(0, 0, aw, ah), &[]);
        let c = &mut a.screen;
        ui_frame(c, rect, u(24.0), 255, true, 0);
        ui_frame(c, rect, u(24.0), 0, false, u(6.0));
        let inner = rect_inflate(rect, -u(24.0));
        let mut hits = HitList::default();
        font_draw_left_name(c, FontFace::Regular, ui_small_size(), Rect::new(inner.x + u(8.0), inner.y, inner.w - u(16.0), u(80.0)), &details, 0);
        let mut y = inner.y + u(80.0);
        for (id, arg, icon, label) in &lines {
            if let Some(w) = why.filter(|_| *id == B_CARD_CANCEL) {
                ui_text(c, FontFace::Regular, ui_small_size(), ui_small_size(), Rect::new(inner.x + u(8.0), y, inner.w - u(16.0), why_h - gap), w, 2, false, 0);
                y += why_h;
            }
            let r = Rect::new(inner.x, y, inner.w, rh);
            // (a picture's copy is the task's action in the picture pick, a font's in the font pick; in Files neither
            // of a picture's two is first, and a font's one is a row as the others)
            let primary = matches!(*id, B_CARD_IMPORT | B_CARD_PICTURES | B_CARD_NOTEBOOK | B_CARD_RESTORE) || (self.pick() && matches!(*id, B_CARD_TEMPLATE | B_CARD_PHOTO | B_CARD_FONT));
            ui_frame(c, r, u(16.0), 255, true, 0);
            ui_frame(c, r, u(16.0), 0, false, if primary { u(6.0) } else { u(3.0) });
            ui_icon(c, *icon, Rect::new(r.x + u(20.0), r.y + u(15.0), rh - u(30.0), rh - u(30.0)), 0);
            let text = Rect::new(r.x + rh + u(10.0), r.y, r.w - rh - u(30.0), r.h);
            if *id == B_HOME_GO {
                // (it ends in a folder's name, which is cut short as names are)
                ui_text_name(c, FontFace::Bold, ui_text_size(), ui_small_size(), text, label, 2, 0);
            } else {
                ui_text(c, FontFace::Bold, ui_text_size(), ui_small_size(), text, label, 2, false, 0);
            }
            hits_add(&mut hits, r, *id, *arg);
            y += rh + gap;
        }
        self.card = Some(Card { rect, hits, ..card });
    }

    /// How far down (negative: up) the Delete question's sheet moves from the Library's place for it, so that its
    /// Delete row `row` is clear of `opener`, the card row whose tap opened the question, by a tap's slop (ui.rs
    /// press_move's): the second of two taps at one place then lands on no Delete, wherever the card was drawn. The
    /// smaller of the two moves that keep the sheet on a screen `ah` tall; 0 when the row is clear where it is,
    /// when no tap opened the question, or when neither move fits.
    fn question_dy(sheet: Rect, row: Rect, opener: Rect, ah: i32) -> i32 {
        let keep = rect_inflate(opener, u(30.0));
        if rect_is_empty(opener) || !rect_overlaps(row, keep) {
            return 0;
        }
        let (down, up) = (keep.y + keep.h - row.y, keep.y - (row.y + row.h));
        // (never up into the status bar's rows, over its items: #337)
        let fits = |dy: i32| sheet.y + dy >= crate::globalui::gui_sheet_top() && sheet.y + sheet.h + dy <= ah - u(40.0);
        match (fits(down), fits(up)) {
            (true, true) if down <= -up => down,
            (true, false) => down,
            (_, true) => up,
            _ => 0,
        }
    }

    /// Where the card is (to refresh it alone), empty with none.
    pub fn card_rect(&self) -> Rect {
        self.card.as_ref().map_or(RECT_EMPTY, |c| c.rect)
    }

    // ---- contacts ----

    /// A pen or finger on the screen (phase 0 down, 1 move, 2 up). `swipes`: the host turns the page with a finger
    /// swiped across the rows (the Library's Files, 2.4, issue #440: its files_swipe), so a row shows no pressed look.
    pub fn pointer(&mut self, a: &mut App, ph: i32, ev: &InEvent, swipes: bool) -> BrowserResult {
        // (a batch at work on the items selected: nothing is tapped until it ends but the bar's Stop, a tap that begins
        // and ends on it)
        if self.batch.is_some() {
            let on_stop = hits_find(&self.hits, ev.x, ev.y).is_some_and(|h| h.id == B_SEL_STOP);
            if ph == 0 && !on_stop {
                self.pressed = None;
                return BrowserResult::None;
            }
            if ph != 0 && !self.pressed.is_some_and(|h| h.id == B_SEL_STOP) {
                return BrowserResult::None;
            }
        }
        if self.kb.open {
            // (a key costs what it does on the Library's keyboard: what it changed, refreshed alone)
            match app_keyboard_pointer(a, &mut self.kb, ph, ev) {
                KbResult::Done => self.rename_done(a),
                KbResult::Cancel => self.rename_close(a),
                _ => {}
            }
            return BrowserResult::None;
        }
        if self.card.is_some() {
            return self.card_pointer(a, ph, ev);
        }
        if ph == 0 {
            self.swallow = false;
            press_begin(&mut self.press, ev.x, ev.y, ev.t_ms);
            self.pressed_at = now_ms();
            self.pressed = hits_find(&self.hits, ev.x, ev.y).copied();
            self.pressed_rect = None;
            // (where a swipe can start, a row or a Covers tile is quiet at its touch, for the pen as for a finger, as
            // the Pages view's tiles are: the finger may yet swipe, and the look would flash the row it began on,
            // issue #469; its tap or hold draws what follows. The pager, the chips and a row's "..." keep their look,
            // as the whole picture pick over a notebook's page does, where no swipe turns its rows.)
            if let Some(h) = self.pressed.filter(|h| !(swipes && h.id == B_ROW)) {
                app_press_feedback(a, h.r);
                self.pressed_rect = Some(h.r);
            }
            return BrowserResult::None;
        }
        press_move(&mut self.press, ev.x, ev.y);
        if ph != 2 {
            return BrowserResult::None;
        }
        // (the pressed look comes off before what the tap does draws)
        let rect = app_press_release(a, &mut self.pressed_rect);
        if !rect_is_empty(rect) {
            app_invalidate(a, rect, RefreshMode::Ui);
        }
        let Some(h) = self.pressed.take() else { return BrowserResult::None };
        if !(press_is_tap(&self.press, h.r) || rect_contains(h.r, ev.x as i32, ev.y as i32)) {
            return BrowserResult::None;
        }
        self.act(a, h)
    }

    fn act(&mut self, a: &mut App, h: Hit) -> BrowserResult {
        let now = now_ms();
        let ah = a.h;
        match h.id {
            // (while selecting, Back leaves the selection, as Done does)
            B_BACK if self.sel.is_some() => {
                self.select_end();
                self.redraw(a, RefreshMode::Ui);
            }
            B_BACK => {
                if !self.up(now) {
                    return BrowserResult::Cancel;
                }
                self.redraw_full(a);
            }
            B_NEW_TEXT => return BrowserResult::NewText(self.place_path(PlaceKind::Notes)),
            // Selection (2.4, issue #481): the header's Select begins it with nothing selected; the bar's chips
            B_SELECT => {
                self.select_begin(None);
                self.redraw(a, RefreshMode::Ui);
            }
            B_SEL_ALL => {
                self.select_all_or_none();
                self.redraw(a, RefreshMode::Ui);
            }
            B_SEL_DONE => {
                self.select_end();
                self.redraw(a, RefreshMode::Ui);
            }
            // Stop: the batch ends now, each item not reached left where it is (`batch_hurry`'s log); its end as any
            // batch's, its toast saying how many of how many went and nothing of the rest, which the owner chose to keep
            B_SEL_STOP => {
                if let Some(b) = self.batch.as_mut() {
                    b.stopped = true;
                    self.batch_hurry(0);
                    return self.batch_finish(a);
                }
            }
            // Delete asks first (one item as its card does, after the card's checks); only its Delete moves them
            B_SEL_DELETE => {
                self.note_fonts(a);
                match self.sel_delete_ask(h.r) {
                    Ok(true) => self.show_card(a),
                    Ok(false) => {}
                    Err((msg, then)) => self.refused(a, &msg, then),
                }
            }
            // Restore puts them back at once, as a card's Restore does
            B_SEL_RESTORE => {
                if self.batch_begin(BatchAct::Restore) {
                    return self.batch_run(a);
                }
            }
            B_SEL_PURGE => {
                if self.sel_purge_ask(h.r) {
                    self.show_card(a);
                }
            }
            // a tap on a row while selecting: selected or not (the row and the bar drawn again, alone), or why it
            // cannot be; the Import place's Look again is still itself
            B_ROW if self.sel.is_some() && self.rows.get(h.arg.max(0) as usize).is_some_and(|r| r.kind != RowKind::Look) => {
                let i = h.arg as usize;
                match self.select_toggle(i) {
                    Ok(_) => {
                        self.draw(a);
                        // (the row and the bar: one refresh of the rect around both. The App keeps one dirty rect a
                        // flush (`invalidate_in` unions what is asked), and a Ui (GL16) refresh leaves alone the pixels
                        // that do not change, so the rows between them do not flash and the panel spends one waveform on
                        // it; two separate refreshes would cost two)
                        let row = self.row_rects.iter().find(|(k, _)| *k == i).map_or(RECT_EMPTY, |(_, r)| rect_inflate(*r, u(6.0)));
                        app_invalidate(a, rect_union(row, rect_inflate(self.path_bar, u(4.0))), RefreshMode::Ui);
                    }
                    Err(Some(why)) => app_toast(a, why, 3000),
                    Err(None) => {}
                }
            }
            B_PREV | B_NEXT => {
                self.turn(h.id == B_NEXT, ah);
                self.redraw(a, RefreshMode::Ui);
            }
            // the path bar: a part opens its folder (Files, the root), the folder shown the Go to sheet
            B_CRUMB => {
                let parts = self.crumb_list();
                let i = h.arg.max(0) as usize;
                if i + 1 >= parts.len() {
                    self.open_goto();
                    self.show_card(a);
                    return BrowserResult::None;
                }
                match parts[i].1.clone() {
                    None => {
                        self.show_root();
                        self.redraw_full(a);
                    }
                    Some(p) => {
                        if self.enter(p, i == 1, now) {
                            self.redraw_full(a);
                        } else {
                            self.folder_failed(a);
                        }
                    }
                }
            }
            // the View chip: List or Covers, the first row on screen kept on screen
            B_VIEW => {
                let first = self.screen * self.per_page(ah);
                self.set_view(if self.view == 1 { 0 } else { 1 });
                self.card = None;
                self.drop_press();
                self.screen = first / self.per_page(ah);
                self.redraw(a, RefreshMode::Ui);
                return BrowserResult::Prefs;
            }
            // the Trash place's Empty trash (2.3, issue #330): it asks first, in the question's sheet
            B_EMPTY => {
                if self.empty_ask(h.r) {
                    self.show_card(a);
                }
            }
            B_SORT | B_SHOW => {
                if h.id == B_SORT {
                    self.prefs.sort = (self.prefs.sort.clamp(0, 2) + 1) % 3;
                } else {
                    self.prefs.show = if self.prefs.show == 1 { 0 } else { 1 };
                }
                self.card = None;
                self.loading_since = now;
                self.rebuild();
                // (the chip shows its new word now; rows sorted by newest or size come once their stats are in)
                self.redraw(a, RefreshMode::Ui);
                return BrowserResult::Prefs;
            }
            B_ROW | B_MORE => {
                let i = h.arg as usize;
                let Some(row) = self.rows.get(i).cloned() else { return BrowserResult::None };
                match row.kind {
                    RowKind::Place => {
                        if self.enter(row.path.clone(), true, now) {
                            self.redraw_full(a);
                        } else {
                            self.flush_toast(a);
                        }
                    }
                    RowKind::Dir if h.id == B_ROW => {
                        if self.enter(row.path.clone(), false, now) {
                            self.redraw_full(a);
                        } else {
                            self.folder_failed(a);
                        }
                    }
                    // a PDF's tap, and any `...`: the card (the exception to "a tap acts": two taps to import)
                    RowKind::Pdf | RowKind::Dir => {
                        self.open_card(i);
                        self.show_card(a);
                    }
                    RowKind::Look => {
                        self.status_at = 0;
                        return BrowserResult::LookAgain;
                    }
                    // (the row goes once the card is in the Library: the host saves the setting)
                    RowKind::ShowCard => {
                        self.prefs.card = true;
                        self.show_root();
                        self.redraw(a, RefreshMode::Ui);
                        return BrowserResult::ShowInLibrary;
                    }
                    // a text file's tap (#405): opened as a text note, which writes it only inside Grimoire's folders
                    // for the user's files (`editable`)
                    RowKind::Text if h.id == B_ROW => {
                        let w = self.editable(&row);
                        return BrowserResult::OpenText(row.path.clone(), w);
                    }
                    // a picture's, a font's or another file's card (Files): what it is, and what can be done today
                    RowKind::Picture | RowKind::Font | RowKind::Other | RowKind::Text => {
                        self.open_card(i);
                        self.show_card(a);
                    }
                    // a trash entry Restore can put back: its card (a page, and a name of no known form, do nothing;
                    // nor any entry while Empty trash is at work)
                    RowKind::Trashed if self.has_card(i) => {
                        self.open_card(i);
                        self.show_card(a);
                    }
                    RowKind::Link | RowKind::Trashed => {}
                }
            }
            _ => {}
        }
        BrowserResult::None
    }

    /// The card opened or changed: the screen drawn into the panel's buffer, and the card's rect alone refreshed
    /// (with the Covers tiles that draw found changed since they were last drawn: a preview that came).
    fn show_card(&mut self, a: &mut App) {
        self.draw(a);
        let r = rect_union(self.card_rect(), self.tiles_stale);
        app_invalidate(a, r, RefreshMode::Ui);
    }

    fn card_pointer(&mut self, a: &mut App, ph: i32, ev: &InEvent) -> BrowserResult {
        if self.swallow && ph >= 0 {
            // (the contact that held a row open the card, or came down on a question not shown yet: its lift is nothing)
            if ph == 2 {
                self.swallow = false;
            }
            return BrowserResult::None;
        }
        let Some(card) = self.card.as_mut() else { return BrowserResult::None };
        if ph == 0 && (card.confirm || card.empty || card.ask != SelAsk::None) && !app_asked_seen(a, ev) {
            // The Delete question (or Empty trash's) has not been shown, or only just: this contact came down on what
            // was there before it (the second of two taps on the card's Delete). It answers nothing, down to its lift,
            // wherever it landed: not Delete, not Keep it, and outside the sheet it does not close the question.
            self.swallow = true;
            return BrowserResult::None;
        }
        if ph == 0 {
            press_begin(&mut self.press, ev.x, ev.y, ev.t_ms);
            card.inside = rect_contains(card.rect, ev.x as i32, ev.y as i32);
            card.pressed = None;
            if let Some(h) = hits_find(&card.hits, ev.x, ev.y).copied() {
                app_press_feedback(a, h.r);
                if let Some(c) = self.card.as_mut() {
                    c.pressed = Some(h.r);
                }
            }
            return BrowserResult::None;
        }
        press_move(&mut self.press, ev.x, ev.y);
        if ph != 2 {
            return BrowserResult::None;
        }
        let was_inside = card.inside;
        let rect = {
            let c = self.card.as_mut().unwrap();
            let mut p = c.pressed;
            let r = app_press_release(a, &mut p);
            c.pressed = None;
            r
        };
        if !rect_is_empty(rect) {
            app_invalidate(a, rect, RefreshMode::Ui);
        }
        if !was_inside {
            // outside the card a lift closes it and does nothing else
            return self.close_card(a);
        }
        let card = self.card.as_ref().unwrap();
        let Some(h) = hits_find(&card.hits, self.press.x0, self.press.y0).copied() else { return BrowserResult::None };
        if !(press_is_tap(&self.press, h.r) || rect_contains(h.r, ev.x as i32, ev.y as i32)) {
            return BrowserResult::None;
        }
        let path = card.path.clone();
        self.note_fonts(a);
        match h.id {
            B_CARD_CANCEL => self.close_card(a),
            B_GOTO => {
                let Some((_, p, _, place)) = self.goto.get(h.arg.max(0) as usize).cloned() else { return self.close_card(a) };
                self.card = None;
                if self.enter(p, place, now_ms()) {
                    self.redraw_full(a);
                } else {
                    self.flush_toast(a);
                }
                BrowserResult::None
            }
            B_CARD_OPEN => {
                let c = self.card.take();
                if let Some(r) = c.as_ref().and_then(|c| self.card_row(c)).filter(|r| r.kind == RowKind::Text).cloned() {
                    let w = self.editable(&r);
                    return BrowserResult::OpenText(path, w);
                }
                if self.enter(path, false, now_ms()) {
                    self.redraw_full(a);
                } else {
                    self.folder_failed(a);
                }
                BrowserResult::None
            }
            B_CARD_IMPORT | B_CARD_PICTURES | B_CARD_NOTEBOOK | B_CARD_TEMPLATE | B_CARD_PHOTO | B_CARD_FONT => {
                let Some(c) = self.card.take() else { return BrowserResult::None };
                if !self.unchanged(&c) {
                    return self.changed_since(a);
                }
                match h.id {
                    B_CARD_IMPORT => BrowserResult::Pdf(path),
                    B_CARD_PICTURES => BrowserResult::Pictures(path),
                    B_CARD_TEMPLATE => self.copy_in(a, &c, CopyTo::Templates),
                    B_CARD_PHOTO => self.copy_in(a, &c, CopyTo::Photos),
                    B_CARD_FONT => self.copy_in(a, &c, CopyTo::Fonts),
                    _ => self.card_row(&c).and_then(|r| r.notebook.clone()).map_or(BrowserResult::None, BrowserResult::OpenNotebook),
                }
            }
            // Rename: the keyboard with the name, its caret before a file's extension (which the rules keep)
            B_CARD_RENAME => {
                match self.rename_begin() {
                    Ok(name) => {
                        self.card = None;
                        let dir = self.renaming.as_ref().is_some_and(|r| r.dir);
                        let title = if dir { c_("keyboard", "Folder") } else { c_("keyboard", "Name") };
                        keyboard_open(&mut self.kb, title, &name);
                        if !dir {
                            if let Some(i) = name.iter().rposition(|&c| c == b'.').filter(|&i| i > 0 && i + 1 < name.len()) {
                                self.kb.caret = i;
                                self.kb.anchor = i;
                            }
                        }
                        self.redraw(a, RefreshMode::Ui);
                    }
                    Err((msg, then)) => self.refused(a, &msg, then),
                }
                BrowserResult::None
            }
            // Delete asks first: the card becomes the question, and only its Delete moves the item
            B_CARD_TRASH => {
                match self.delete_ask() {
                    Ok(()) => {
                        // (where the finger is: the question's Delete is drawn clear of this row)
                        if let Some(c) = self.card.as_mut() {
                            c.opener = h.r;
                        }
                        self.redraw(a, RefreshMode::Ui);
                    }
                    Err((msg, then)) => self.refused(a, &msg, then),
                }
                BrowserResult::None
            }
            B_DELETE_YES => {
                match self.trash_card() {
                    Ok(msg) => {
                        self.home_follows(a);
                        self.redraw_full(a);
                        app_toast(a, &msg, 2500);
                    }
                    Err((msg, then)) => self.refused(a, &msg, then),
                }
                BrowserResult::None
            }
            // Selection (2.4, issue #481): a card's Select begins it with its row selected; the Delete question's
            // Delete moves the items selected, a batch; Delete for good's asks Empty trash's job for them
            B_CARD_SELECT => {
                let row = self.card.as_ref().and_then(|c| self.card_row(c).map(|_| c.row));
                self.select_begin(row);
                self.redraw(a, RefreshMode::Ui);
                BrowserResult::None
            }
            B_SEL_YES => {
                if self.batch_begin(BatchAct::Trash) {
                    return self.batch_run(a);
                }
                self.close_card(a)
            }
            B_PURGE_YES => {
                self.sel_purge_confirm();
                self.redraw(a, RefreshMode::Ui);
                BrowserResult::None
            }
            // Empty trash's question answered (2.3, issue #330): the job asked for; the rows stay, with no card and
            // no chip, and the staying notice says it is at work (`tick`) until its end reads the trash again
            B_EMPTY_YES => {
                self.empty_confirm();
                self.redraw(a, RefreshMode::Ui);
                BrowserResult::None
            }
            // Home (2.2, issue #160), each the host's to do and to draw: go home (the Go to sheet's first row); the
            // folder shown (the sheet's) or the card's folder as home, the card's checked again first; home back to
            // Notebooks
            B_HOME_GO | B_HOME_SET | B_HOME_RESET => {
                let Some(c) = self.card.take() else { return BrowserResult::None };
                match h.id {
                    B_HOME_GO => BrowserResult::GoHome,
                    B_HOME_RESET => BrowserResult::ResetHome,
                    _ if !c.goto && !self.unchanged(&c) => self.changed_since(a),
                    _ => BrowserResult::SetHome(if c.goto { self.at.clone().unwrap_or_default() } else { path }),
                }
            }
            B_CARD_RESTORE => match self.restore_card() {
                Ok((msg, nb)) => {
                    self.redraw_full(a);
                    if let Some(m) = msg {
                        app_toast(a, &m, 2500);
                    }
                    nb.map_or(BrowserResult::None, BrowserResult::NotebookBack)
                }
                Err((msg, then)) => {
                    self.refused(a, &msg, then);
                    BrowserResult::None
                }
            },
            _ => BrowserResult::None,
        }
    }

    /// What a refused act says and does after it: the toast (above the keyboard while it stays), then the keyboard
    /// kept up with the name, the folder read again, or nothing more.
    fn refused(&mut self, a: &mut App, msg: &str, then: Then) {
        match then {
            Then::Keyboard if self.renaming.is_some() => {
                self.kb.open = true;
                keyboard_draw(&mut self.kb, &mut a.screen, Rect::new(0, 0, a.w, a.h));
                app_invalidate(a, self.kb.area, RefreshMode::Fast);
                a.toast_floor = self.kb.area.y;
            }
            Then::Relist => {
                keyboard_close(&mut self.kb);
                self.renaming = None;
                self.reread();
                self.redraw_full(a);
            }
            _ => {
                keyboard_close(&mut self.kb);
                self.renaming = None;
                self.card = None;
                self.redraw(a, RefreshMode::Ui);
            }
        }
        app_toast(a, msg, 3000);
    }

    /// The rename keyboard's Done: an empty name is no rename (the keyboard closes, as the Library's do), and neither
    /// is the name as it was (nothing typed: nothing is checked or done); else the name is checked and the item
    /// renamed, and its row has its new name in the rows' order (`entry_changed`: the folder is not read again). A
    /// name the rules refuse, or one taken, keeps the keyboard up with it.
    fn rename_done(&mut self, a: &mut App) {
        let text = self.kb.text.as_bytes().to_vec();
        if text.is_empty() {
            self.rename_close(a);
            return;
        }
        self.note_fonts(a);
        match self.rename_to(&text) {
            Ok(None) => self.rename_close(a),
            Ok(Some(_)) => {
                keyboard_close(&mut self.kb);
                self.renaming = None;
                // (a font renamed: its check's result and, if Settings named it, its setting go with it)
                self.font_follows(a);
                // (the home folder renamed, or a folder it is in: home goes with it)
                self.home_follows(a);
                self.redraw_full(a);
            }
            Err((msg, then)) => self.refused(a, &msg, then),
        }
    }

    /// The rename keyboard's Cancel (and Esc, Back): it closes, nothing renamed.
    fn rename_close(&mut self, a: &mut App) {
        keyboard_close(&mut self.kb);
        self.renaming = None;
        self.redraw(a, RefreshMode::Ui);
    }

    /// The file a card acts on changed since its folder was listed: said, and the folder read again (`reread`: a
    /// folder that is itself gone gives way to the nearest one above that opens).
    fn changed_since(&mut self, a: &mut App) -> BrowserResult {
        // TRANSLATORS: a toast in the file picker: the file tapped was changed or replaced since its
        // folder was listed; the folder is read again. One line of about 1000 px at 44 px.
        self.toast = Some(tr("File changed. Try again."));
        self.reread();
        self.redraw_full(a);
        self.flush_toast(a);
        BrowserResult::None
    }

    /// Use as template, Use as photo (#146), Add to fonts (#161): the file card `c` was opened for, checked again,
    /// asked of the copy job into Grimoire's templates, photos or fonts (`copy_request`: the walk, the file as listed,
    /// its name, its size, the free-space floor). The card is closed; a refusal is said now (`copy_refusal`, or the
    /// rule its name breaks: nothing was copied, and no job runs), the copy's end by the app's tick when the job
    /// ends. The card's rect goes out with the Covers tiles that changed while it was open, as when Cancel closes it
    /// (`close_card`).
    fn copy_in(&mut self, a: &mut App, c: &Card, to: CopyTo) -> BrowserResult {
        let asked = match (self.storage.as_ref(), c.stat) {
            (Some(st), Some(listed)) => copy_request(st, &c.path, &listed, to),
            _ => Err(FsWriteErr::Changed),
        };
        match asked {
            Ok(()) => {
                // (the picture pick, or the font pick, ends here: its host closes it; Files stays, the card gone)
                if !self.pick() {
                    self.draw(a);
                    app_invalidate(a, rect_union(c.rect, self.tiles_stale), RefreshMode::Ui);
                }
                BrowserResult::Copying(to)
            }
            // (changed since it was listed: said, and the folder read again; every other refusal by its own sentence)
            Err(FsWriteErr::Changed) => self.changed_since(a),
            Err(e) => {
                let why = match e {
                    FsWriteErr::NoRoom => "no room: the storage would keep less than 100 MB".to_string(),
                    FsWriteErr::Refused => "a place it is not taken from".to_string(),
                    FsWriteErr::TooLong => "its path is too long for a job".to_string(),
                    FsWriteErr::TooBig => format!("it is over {} MB", to.max_bytes() >> 20),
                    FsWriteErr::Name(_) => "its name is not one a file in Grimoire's folders can have".to_string(),
                    FsWriteErr::Io(n) => strerror(n),
                    other => format!("{other:?}"),
                };
                qlog!("files: a copy into %s was refused: %s", to.folder(), &why);
                self.draw(a);
                app_invalidate(a, rect_union(c.rect, self.tiles_stale), RefreshMode::Ui);
                // (a name the rules refuse: the rename's words for that rule; the file keeps its name where it is)
                let name = c.path.split_last().map(|(_, n)| n.to_vec()).unwrap_or_default();
                let said = match e {
                    FsWriteErr::Name(rule) => name_refusal(rule, &name, &name),
                    _ => copy_refusal(CopyFail::of_request(e), to),
                };
                app_toast(a, &said, 3000);
                BrowserResult::None
            }
        }
    }

    /// A folder tapped in the folder shown (its row, its card's Open, a part of the path bar) that did not open: said
    /// ("Couldn't open folder."), and the folder shown read again (`reread`), so the rows are the storage's as it is
    /// now, and a folder shown that is itself gone (renamed, deleted or swapped over USB, the home folder too) gives
    /// way to the nearest one above that opens.
    fn folder_failed(&mut self, a: &mut App) {
        self.reread();
        self.redraw_full(a);
        self.flush_toast(a);
    }

    fn close_card(&mut self, a: &mut App) -> BrowserResult {
        let r = self.card_rect();
        self.card = None;
        self.draw(a);
        // (the previews that landed while the card was open are in this draw: their tiles go out with its rect)
        app_invalidate(a, rect_union(r, self.tiles_stale), RefreshMode::Ui);
        BrowserResult::None
    }

    /// A finger held on a row (HOLD_MS, not moved): a folder's card, as its `...`. Called by the tick.
    pub fn hold_check(&mut self, a: &mut App, now: u32) -> bool {
        let Some(h) = self.pressed else { return false };
        // (while selecting a row has no card: its hold is a tap, at the lift)
        if self.card.is_some() || self.sel.is_some() || h.id != B_ROW || self.press.moved || now.wrapping_sub(self.pressed_at) < HOLD_MS {
            return false;
        }
        let i = h.arg as usize;
        if !self.has_card(i) {
            return false;
        }
        // (the lift after a hold never acts: the press is let go now)
        self.pressed = None;
        self.swallow = true;
        let rect = app_press_release(a, &mut self.pressed_rect);
        if !rect_is_empty(rect) {
            app_invalidate(a, rect, RefreshMode::Ui);
        }
        self.open_card(i);
        self.show_card(a);
        true
    }

    /// The pager's turn (Prev or Next) for a screen `ah` tall; the tests' too (it needs no screen).
    pub fn turn(&mut self, next: bool, ah: i32) {
        let pages = self.pages(ah);
        self.card = None;
        if next && self.screen + 1 < pages {
            self.screen += 1;
        } else if !next && self.screen > 0 {
            self.screen -= 1;
        }
    }

    /// Where a finger swiped turns the page (the host's files_swipe, 2.4, issue #440): the rows (or Covers tiles) as
    /// last drawn, while no card, question, Go to sheet or rename keyboard is over them. None while one is.
    pub fn swipe_area(&self) -> Option<Rect> {
        (self.open && self.card.is_none() && !self.kb.open && self.batch.is_none() && !rect_is_empty(self.list_area)).then_some(self.list_area)
    }

    /// A finger's swipe took the contact (the host turns the page): the row it began on is let go, its pressed look
    /// taken off, and nothing is tapped.
    pub fn let_go(&mut self, a: &mut App) {
        let rect = app_press_release(a, &mut self.pressed_rect);
        if !rect_is_empty(rect) {
            app_invalidate(a, rect, RefreshMode::Ui);
        }
        self.pressed = None;
    }

    /// Left and Right (the pager's keys).
    pub fn turn_key(&mut self, a: &mut App, next: bool) {
        if self.kb.open || self.batch.is_some() {
            return; // (the rows under the keyboard stay as they are, and under a batch at work)
        }
        let before = self.screen;
        self.turn(next, a.h);
        if self.screen != before {
            self.redraw(a, RefreshMode::Ui);
        }
    }

    fn redraw(&mut self, a: &mut App, m: RefreshMode) {
        self.draw(a);
        app_invalidate_all(a, m);
    }

    fn redraw_full(&mut self, a: &mut App) {
        self.redraw(a, RefreshMode::Full);
    }

    fn flush_toast(&mut self, a: &mut App) {
        if let Some(t) = self.toast.take() {
            app_toast(a, t, 3000);
        }
    }

    /// The `files` action while the browser is up (2.2): its root, the card closed.
    pub fn to_root(&mut self, a: &mut App) {
        // (the host takes no files key while a batch is at work: for safety, its end as a way out's)
        let r = self.batch_leave(a);
        if r != BrowserResult::None {
            self.done = Some(r);
        }
        self.card = None;
        keyboard_close(&mut self.kb);
        self.renaming = None;
        self.show_root();
        self.redraw_full(a);
    }

    /// Esc: the rename keyboard (its Cancel), else the card, else up one level. False at the root rows (the host
    /// cancels).
    pub fn back(&mut self, a: &mut App) -> bool {
        if self.batch.is_some() {
            return true; // (a batch at work goes on to its end, a few ticks)
        }
        if self.kb.open {
            self.rename_close(a);
            return true;
        }
        if self.card.is_some() {
            self.close_card(a);
            return true;
        }
        // (while selecting, Back leaves the selection first, as Done does)
        if self.sel.is_some() {
            self.select_end();
            self.redraw(a, RefreshMode::Ui);
            return true;
        }
        if !self.up(now_ms()) {
            return false;
        }
        self.redraw_full(a);
        true
    }

    /// The idle tick: the listing read on, the rows on screen filled in, statuses, the Loading notice, a hold.
    pub fn tick(&mut self, a: &mut App, now: u32) {
        if !self.open {
            return;
        }
        if self.kb.open {
            // (delete held down, and the keys' grayscale refresh after a pause in typing, as the Library's keyboard)
            app_keyboard_tick(a, &mut self.kb, now);
        }
        // (a batch on the items selected, 2.4, issue #481: a slice a tick, nothing else until it ends)
        if self.batch.is_some() {
            self.batch_tick(a, now);
            return;
        }
        if std::mem::take(&mut self.batch_notice) {
            app_notice_clear(a, NoticeKey::Batch); // (one ended without a screen: Files left the folder meanwhile)
        }
        self.hold_check(a, now);
        let was_ready = self.ready;
        let was_sorting = self.next.is_some();
        let changed = self.work(a.h, now);
        if self.toast.is_some() {
            self.flush_toast(a);
        }
        self.previews_notice(a, now);
        self.empty_tick(a);
        self.sel_tick(a);
        // (busy: a folder being read, or Files' rows being sorted by newest or size)
        let busy = !self.ready || self.next.is_some();
        // (the Loading notice goes once a folder is read, whichever: Back during a slow listing shows another)
        if !busy && self.loading_notice {
            self.loading_notice = false;
            app_notice_clear(a, NoticeKey::Loading);
        }
        if !was_ready && self.ready {
            self.redraw_full(a);
            return;
        }
        // (the rows on screen stayed while a new order's stats came in: they change at once now)
        if was_sorting && !busy {
            self.redraw(a, RefreshMode::Ui);
            return;
        }
        if busy {
            if now.wrapping_sub(self.loading_since) >= 1000 && !self.loading_notice {
                self.loading_notice = true;
                // TRANSLATORS: the staying notice while the file picker reads a big folder (one line, about 600 px at 44 px).
                app_notice(a, NoticeKey::Loading, tr("Loading..."));
            }
            return;
        }
        // Covers: the tiles that changed (a preview that came, a job that ended without one, a status) are drawn
        // together, never one refresh a file: at once when the screen's set is complete, else at most once every
        // COVERS_REFRESH_MS; each time as one Ui of their union that fills in by itself (app_invalidate_filling:
        // counted, and never the refresh that becomes the cleaning flash).
        if self.in_covers() {
            if std::mem::take(&mut self.tiles_drawn) {
                self.tiles_at = now;
            }
            if let Some(due) = self.tiles_due(now) {
                let mut d = RECT_EMPTY;
                for i in due {
                    d = rect_union(d, self.redraw_row(a, i));
                }
                self.tiles_at = now;
                app_invalidate_filling(a, d);
            }
            return;
        }
        let mut d = RECT_EMPTY;
        for i in changed {
            d = rect_union(d, self.redraw_row(a, i));
        }
        if !rect_is_empty(d) {
            app_invalidate(a, d, RefreshMode::Ui);
        }
    }

    /// Empty trash at each tick (2.3, issue #330): the staying notice while its job is queued or running (between two
    /// of its runs too), and the path bar drawn again when its chip comes (the trash's size is known now) or goes.
    fn empty_tick(&mut self, a: &mut App) {
        let working = crate::bgwork_empty::empty_pending();
        if working && !self.empty_notice {
            self.empty_notice = true;
            // TRANSLATORS: the staying notice while Empty trash deletes the entries of Files' Trash for good (one line,
            // about 700 px at 44 px).
            app_notice(a, NoticeKey::Trash, tr("Emptying the trash..."));
        } else if !working && self.empty_notice {
            self.empty_notice = false;
            app_notice_clear(a, NoticeKey::Trash);
        }
        // (not while selecting: the selection bar is in the path bar's place, and `sel_tick` keeps it)
        if self.at.is_some() && self.mode == BrowseMode::Place && self.card.is_none() && !self.kb.open && self.sel.is_none() && self.empty_offered() != self.empty_drawn {
            self.draw(a);
            app_invalidate(a, rect_inflate(self.path_bar, u(4.0)), RefreshMode::Ui);
        }
    }

    /// The selection at each tick (2.4, issue #481): Select all's stats read on (`sel_scan_step`), and the bar drawn
    /// again, alone, only when what it would show is not what it shows (a chip that applies now, or no longer: the
    /// stats all read, the trash's size known, Empty trash at work or done). The bar is never drawn again for nothing:
    /// each Ui refresh counts toward the cleaning Full.
    fn sel_tick(&mut self, a: &mut App) {
        if self.sel.is_none() || self.at.is_none() || self.batch.is_some() {
            return;
        }
        if self.sel_scan.is_some() {
            self.sel_scan_step(FS_SLICE_MS);
        }
        if self.card.is_some() || self.kb.open || self.sel_drawn.is_empty() {
            return;
        }
        let (count, chips) = self.sel_chips();
        let now: Vec<(String, bool)> = std::iter::once((count, true)).chain(chips.iter().map(|c| (c.2.to_string(), c.3))).collect();
        if now != self.sel_drawn {
            self.draw(a);
            app_invalidate(a, rect_inflate(self.path_bar, u(4.0)), RefreshMode::Ui);
        }
    }

    /// Covers: the rows whose tiles are to be drawn again now, None when there is nothing to draw yet. A tile has
    /// changed when it would show or say something else than it was last drawn with. The changed ones are due all
    /// together: once the screen's set is complete (no file of it whose stat is still to come or that is still to be
    /// looked up, no job of it queued or running), or COVERS_REFRESH_MS after the tiles were last drawn. Never under an open card (its close draws
    /// them).
    pub fn tiles_due(&self, now: u32) -> Option<Vec<usize>> {
        if !self.in_covers() || self.card.is_some() {
            return None;
        }
        let changed: Vec<usize> = self
            .row_rects
            .iter()
            .filter_map(|&(i, _)| {
                let row = self.rows.get(i)?;
                let was = (self.covers.shown(&row.path)?, self.tile_said.iter().find(|(j, _)| *j == i).map_or("", |(_, t)| t.as_str()));
                (was != (self.tile_show(i), self.tile_says(i).as_str())).then_some(i)
            })
            .collect();
        // (not complete: a file whose stat is still to come, one to be looked up, or a job queued or running)
        let coming = |r: &Row| matches!(r.kind, RowKind::Pdf | RowKind::Picture | RowKind::Font) && r.stat.is_none() && !r.stat_tried && r.ix != usize::MAX;
        let pending = self.covers.pending() || self.row_rects.iter().any(|&(i, _)| self.rows.get(i).is_some_and(coming));
        if changed.is_empty() || (pending && now.wrapping_sub(self.tiles_at) < COVERS_REFRESH_MS) {
            return None;
        }
        Some(changed)
    }

    /// The staying notice "Making previews..." while a preview of the Covers screen is being made, once that has gone
    /// on for a second (a screen whose previews come at once says nothing), and away when none is. Not while the
    /// screen's jobs only wait behind other work (an import, an export, a font check: that work's own notice shows).
    fn previews_notice(&mut self, a: &mut App, now: u32) {
        let making = self.in_covers() && self.covers.making() && bg_kind_running(BgKind::FilePreviews);
        if !making {
            self.making_since = None;
        } else if self.making_since.is_none() {
            self.making_since = Some(now);
        }
        if making && !self.making_notice && self.making_since.is_some_and(|t| now.wrapping_sub(t) >= 1000) {
            self.making_notice = true;
            // TRANSLATORS: the staying notice while Files makes the previews of the files on screen in its Covers view
            // (one line, about 700 px at 44 px).
            app_notice(a, NoticeKey::Previews, tr("Making previews..."));
        } else if !making && self.making_notice {
            self.making_notice = false;
            app_notice_clear(a, NoticeKey::Previews);
        }
    }

    // ---- the runner's probes ----

    /// The runner's "files.*" keys (docs/SIM.md), the key without "files.".
    pub fn probe(&self, a_h: i32, key: &str, out: &mut String) -> bool {
        let per = self.per_page(a_h);
        let vis = self.visible(a_h);
        let nth = |n: &str| -> Option<&Row> {
            let n: usize = n.parse().ok()?;
            (n >= 1 && n <= vis.len()).then(|| &self.rows[vis.start + n - 1])
        };
        match key {
            "open" => out.push_str(if self.open { "1" } else { "0" }),
            "mode" => out.push_str(if self.mode == BrowseMode::Place { "place" } else { "pick" }),
            "place" => out.push_str(&match &self.at {
                None => "root".to_string(),
                Some(p) => String::from_utf8_lossy(p.as_bytes()).into_owned(),
            }),
            "ready" => out.push_str(if self.ready { "1" } else { "0" }),
            "rows" => out.push_str(&self.rows.len().to_string()),
            "page" => out.push_str(&(self.screen + 1).to_string()),
            "pages" => out.push_str(&self.pages_for(per).to_string()),
            "per_page" => out.push_str(&per.to_string()),
            "hidden" => out.push_str(&self.hidden.to_string()),
            "capped" => out.push_str(if self.capped { "1" } else { "0" }),
            "crumbs" => out.push_str(&self.crumbs()),
            "free" => out.push_str(&self.free.map_or(0, |(f, _)| f).to_string()),
            "card" => out.push_str(&match &self.card {
                None => String::new(),
                Some(c) if c.goto => "goto".to_string(),
                Some(c) if c.empty => "empty".to_string(),
                Some(c) if c.ask == SelAsk::Trash => "delete".to_string(),
                Some(c) if c.ask == SelAsk::Purge => "purge".to_string(),
                Some(c) if c.confirm && self.card_row(c).is_some() => "delete".to_string(),
                Some(c) => match self.card_row(c).map(|r| r.kind) {
                    None => String::new(),
                    Some(RowKind::Pdf) => "pdf".to_string(),
                    Some(RowKind::Picture) => "picture".to_string(),
                    Some(RowKind::Font) => "font".to_string(),
                    Some(RowKind::Other) => "other".to_string(),
                    Some(RowKind::Trashed) => "trashed".to_string(),
                    Some(RowKind::Text) => "text".to_string(),
                    _ => "folder".to_string(),
                },
            }),
            // (the rename keyboard, 2.2: up or not, and its text)
            "keyboard" => out.push_str(if self.kb.open { "1" } else { "0" }),
            "text" => out.push_str(if self.kb.open { self.kb.text.as_str() } else { "" }),
            "card.details" => {
                if let Some(c) = &self.card {
                    out.push_str(&self.card_lines(c).0);
                }
            }
            "card.rows" => {
                if let Some(c) = &self.card {
                    out.push_str(&self.card_lines(c).1.iter().map(|l| l.3.clone()).collect::<Vec<_>>().join("|"));
                }
            }
            // (why the card has no Rename and Delete, issue #476; empty where it has them, or says nothing)
            "card.why" => {
                if let Some(w) = self.card.as_ref().filter(|c| !c.goto && !c.confirm && !c.empty).and_then(|c| self.card_row(c)).and_then(|r| self.card_why(r)) {
                    out.push_str(w);
                }
            }
            // Empty trash (2.3, issue #330): what its question says under its title, and whether its chip was on the
            // path bar as last drawn
            "card.text" => {
                if let Some(c) = self.card.as_ref().filter(|c| c.empty || c.ask == SelAsk::Purge) {
                    out.push_str(&Self::empty_text(c));
                }
            }
            // Selection (2.4, issue #481): whether Files is selecting, how many are selected and their names in the
            // rows' order, each row on screen as last drawn for it (x selected, o one that can be, - one that cannot),
            // the selection bar as last drawn (its count, then each chip's word, a chip that takes no tap in
            // brackets), and whether a batch is at work
            "selecting" => out.push_str(if self.sel.is_some() { "1" } else { "0" }),
            "selected" => out.push_str(&self.selected_count().to_string()),
            "selected.names" => out.push_str(&self.selected_rows().iter().map(|&i| self.rows[i].name.as_str()).collect::<Vec<_>>().join("|")),
            "marks" => {
                if self.sel.is_some() {
                    for (i, _) in &self.row_rects {
                        let Some(r) = self.rows.get(*i) else { continue };
                        out.push(if !self.selectable(r) { '-' } else if self.is_selected(r) { 'x' } else { 'o' });
                    }
                }
            }
            "bar" => out.push_str(&self.sel_drawn.iter().map(|(t, on)| if *on { t.clone() } else { format!("[{t}]") }).collect::<Vec<_>>().join("|")),
            "batch" => out.push_str(if self.batch.is_some() { "1" } else { "0" }),
            "empty" => out.push_str(if self.empty_drawn { "1" } else { "0" }),
            // (what the screen says in place of rows: "The trash is empty." in the Trash place)
            "none" => out.push_str(self.none_text().unwrap_or("")),
            "sort" => out.push_str(FILES_SORT_NAMES[self.prefs.sort.clamp(0, 2) as usize]),
            "show" => out.push_str(FILES_SHOW_NAMES[self.prefs.show.clamp(0, 1) as usize]),
            "sorting" => out.push_str(if self.next.is_some() { "1" } else { "0" }),
            "order" => out.push_str(&self.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join("|")),
            // (the rows as last drawn on the screen, by name: Sort's rows change on screen once, when ready)
            "drawn" => out.push_str(&self.drawn.join("|")),
            // Covers (2.2): the view, what each tile on screen was last drawn showing (p a preview, l the hourglass, i
            // an icon; empty in the list), whether a preview of the screen is being made, and the files asked for
            "view" => out.push_str(FILES_VIEW_NAMES[self.view.clamp(0, 1) as usize]),
            "tiles" => {
                if self.in_covers() {
                    let shown: String = self.row_rects.iter().map(|(i, _)| self.rows.get(*i).and_then(|r| self.covers.shown(&r.path)).map_or('-', |t| t.letter())).collect();
                    out.push_str(&shown);
                }
            }
            // (what each tile on screen would show now, drawn yet or not: the tiles that changed are drawn together)
            "covers" => {
                if self.in_covers() {
                    let now: String = self.visible(a_h).map(|i| self.tile_show(i).letter()).collect();
                    out.push_str(&now);
                }
            }
            "making" => out.push_str(if self.covers.making() { "1" } else { "0" }),
            // Home (2.2, issue #160): home as Files was told it (the settings.ini value, empty for Notebooks), and
            // whether the folder shown is the home folder (no Back button there)
            "home" => out.push_str(&self.home.value()),
            "at_home" => out.push_str(if self.at_home() { "1" } else { "0" }),
            "asked" => out.push_str(&self.covers.asked().to_string()),
            _ => {
                let Some((what, n)) = key.split_once('.') else { return false };
                // (Covers: what the tile of the N-th row on screen was last drawn saying under its name; empty in the list)
                if what == "says" {
                    let Some(i) = n.parse::<usize>().ok().filter(|&k| k >= 1).map(|k| self.screen * per + k - 1) else { return true };
                    if self.in_covers() {
                        out.push_str(self.tile_said.iter().find(|(j, _)| *j == i).map_or("", |(_, t)| t.as_str()));
                    }
                    return true;
                }
                if !matches!(what, "row" | "sub" | "status" | "notes" | "keyed" | "kind" | "item" | "pictures") {
                    return false;
                }
                // (a row by its number on screen, or anywhere by its name: item.NAME, and sub.NAME for a row's second line)
                let by_name = what == "item" || (what == "sub" && n.parse::<usize>().is_err());
                let r = if by_name { self.rows.iter().find(|r| r.name == n || r.name == n.replace('_', " ")) } else { nth(n) };
                let Some(r) = r else { return true };
                match what {
                    "row" | "item" => out.push_str(&self.row_label(r)),
                    "sub" => out.push_str(&self.row_sub(r)),
                    "status" => out.push_str(Self::status_key(&r.status)),
                    "notes" => out.push_str(if r.notebook.is_some() { "1" } else { "0" }),
                    "keyed" => out.push_str(if r.key.is_some() { "1" } else { "0" }),
                    "pictures" => out.push_str(&r.pictures.map_or(String::new(), |n| n.to_string())),
                    _ => out.push_str(match r.kind {
                        RowKind::Place => "place",
                        RowKind::Dir => "folder",
                        RowKind::Pdf => "pdf",
                        RowKind::Look => "look",
                        RowKind::ShowCard => "show",
                        RowKind::Picture => "picture",
                        RowKind::Font => "font",
                        RowKind::Other => "other",
                        RowKind::Link => "link",
                        RowKind::Trashed => "trashed",
                        RowKind::Text => "text",
                    }),
                }
            }
        }
        true
    }

    fn pages_for(&self, per: usize) -> usize {
        self.rows.len().div_ceil(per).max(1)
    }

    /// The point a runner tap on a control named so lands on (docs/SIM.md): back, prev, next, row.N, more.N,
    /// item.NAME, and the card's import, open, pictures, notebook, template, photo, add (a font's Add to fonts),
    /// rename, trash, restore and cancel; the Delete question's delete (its Keep it is cancel) and, while the
    /// question is up, opener: where the card's Delete that opened it was tapped (a second tap at the first's place).
    /// Home's rows: the Go to sheet's goto.home, and card.sethome and card.resethome (the sheet's and a folder's
    /// card's). Empty trash: the Trash place's chip, empty, and its question's card.empty (its Cancel is cancel).
    pub fn point(&self, name: &str) -> Option<(f32, f32)> {
        let centre = |h: &Hit| ((h.r.x + h.r.w / 2) as f32, (h.r.y + h.r.h / 2) as f32);
        if let Some(c) = &self.card {
            if name == "card.opener" {
                return ((c.confirm || c.ask != SelAsk::None) && !rect_is_empty(c.opener)).then(|| centre(&Hit { r: c.opener, ..Default::default() }));
            }
            // (the Delete question's Delete: a card's, or the items selected's)
            if name == "card.delete" {
                return c.hits.h.iter().find(|h| h.id == B_DELETE_YES || h.id == B_SEL_YES).map(centre);
            }
            let id = match name {
                "card.import" => B_CARD_IMPORT,
                "card.open" => B_CARD_OPEN,
                "card.pictures" => B_CARD_PICTURES,
                "card.notebook" => B_CARD_NOTEBOOK,
                "card.template" => B_CARD_TEMPLATE,
                "card.photo" => B_CARD_PHOTO,
                "card.cancel" => B_CARD_CANCEL,
                "card.rename" => B_CARD_RENAME,
                "card.trash" => B_CARD_TRASH,
                "card.restore" => B_CARD_RESTORE,
                "card.sethome" => B_HOME_SET,
                "card.resethome" => B_HOME_RESET,
                "goto.home" => B_HOME_GO,
                "card.add" => B_CARD_FONT,
                "card.empty" => B_EMPTY_YES,
                "card.select" => B_CARD_SELECT,
                "card.purge" => B_PURGE_YES,
                _ => 0,
            };
            if id != 0 {
                return c.hits.h.iter().find(|h| h.id == id).map(centre);
            }
            if let Some(n) = name.strip_prefix("goto.") {
                let i = n.parse::<i32>().ok()? - 1;
                return c.hits.h.iter().find(|h| h.id == B_GOTO && h.arg == i).map(centre);
            }
        }
        let find = |id: i32, arg: i32| self.hits.h.iter().find(|h| h.id == id && h.arg == arg).map(centre);
        match name {
            "back" => find(B_BACK, 0),
            "prev" => find(B_PREV, 0),
            "next" => find(B_NEXT, 0),
            "sort" => find(B_SORT, 0),
            "show" => find(B_SHOW, 0),
            "view" => find(B_VIEW, 0),
            "empty" => find(B_EMPTY, 0),
            "newtext" => find(B_NEW_TEXT, 0),
            "select" => find(B_SELECT, 0),
            "sel.all" => find(B_SEL_ALL, 0),
            "sel.delete" => find(B_SEL_DELETE, 0),
            "sel.restore" => find(B_SEL_RESTORE, 0),
            "sel.purge" => find(B_SEL_PURGE, 0),
            "sel.done" => find(B_SEL_DONE, 0),
            "sel.stop" => find(B_SEL_STOP, 0),
            _ => {
                let (what, n) = name.split_once('.')?;
                // the rows on screen, in order: their B_ROW hits
                let rows: Vec<&Hit> = self.hits.h.iter().filter(|h| h.id == B_ROW).collect();
                if what == "crumb" {
                    // (the Nth part of the path, from 1: Files, the place, then its folders)
                    return find(B_CRUMB, n.parse::<i32>().ok()? - 1);
                }
                let i = match what {
                    "row" | "more" => rows.get(n.parse::<usize>().ok()?.checked_sub(1)?)?.arg,
                    "item" => self.rows.iter().position(|r| r.name == n || r.name == n.replace('_', " "))? as i32,
                    _ => return None,
                };
                find(if what == "more" { B_MORE } else { B_ROW }, i)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdfimport::{import_status, ImportStatus};

    // A storage root with Grimoire's folder in it, set as the app's (the process's: one test at a time).
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn storage(name: &str) -> (String, std::sync::MutexGuard<'static, ()>) {
        let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("grimoire-browser-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("grimoire");
        std::fs::create_dir_all(root.join("import")).unwrap();
        std::env::set_var("GRIMOIRE_STORAGE", &base);
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        crate::pdfimport::ui_reset();
        (base.to_str().unwrap().to_string(), g)
    }

    // What an Import row says: Waiting for a file nothing knows, Waiting for a pick that waits for the lock,
    // Imported for a done mark, Failed once its attempts are used up and it has not changed.
    #[test]
    fn an_import_row_says_waiting_imported_or_failed() {
        let (base, _g) = storage("status");
        let f = format!("{base}/grimoire/import/A.pdf");
        std::fs::write(&f, b"%PDF-1.4\n").unwrap();
        let src = "grimoire/import/A.pdf";
        let md = std::fs::metadata(&f).unwrap();
        use std::os::unix::fs::MetadataExt;
        let (size, mtime) = (md.len(), md.mtime());
        assert_eq!(import_status(src, size, mtime), ImportStatus::Waiting);
        let m = |state| crate::pdfimport::Mark { state, src: src.into(), pick: false, at: 1, size, mtime, ..Default::default() };
        assert!(crate::pdfimport::mark_write_public(&m(crate::pdfimport::MarkState::Waiting)));
        assert_eq!(import_status(src, size, mtime), ImportStatus::Waiting);
        assert!(crate::pdfimport::mark_write_public(&m(crate::pdfimport::MarkState::Done)));
        assert_eq!(import_status(src, size, mtime), ImportStatus::Imported);
        // a done mark is that file's: another file of the name since is not imported
        assert_eq!(import_status(src, size + 1, mtime), ImportStatus::Waiting);
        crate::pdfimport::mark_drop(src);
        // three tries with these very contents: Failed, until the file changes
        let h = {
            let mut h: u64 = 14695981039346656037;
            for b in size.to_ne_bytes().iter().chain(mtime.to_ne_bytes().iter()) {
                h = (h ^ *b as u64).wrapping_mul(1099511628211);
            }
            h
        };
        for _ in 0..3 {
            crate::bgwork_template::attempts_note_public(src, h, 0);
        }
        assert_eq!(import_status(src, size, mtime), ImportStatus::Failed);
        assert_eq!(import_status(src, size + 1, mtime), ImportStatus::Waiting);
    }

    // The Import place is the screen only at grimoire/import itself (the staying notice stays off it there).
    #[test]
    fn the_notice_stays_off_the_import_place_only() {
        let (base, _g) = storage("place");
        std::fs::create_dir_all(format!("{base}/grimoire/import/Sub")).unwrap();
        std::fs::create_dir_all(format!("{base}/documents")).unwrap();
        let mut b = Browser::default();
        assert!(b.open_pick(PickSpec::import()));
        assert!(!b.import_place_up());
        assert!(b.go(StoragePath::new(b"grimoire/import").unwrap()));
        assert!(b.import_place_up());
        assert!(b.go(StoragePath::new(b"grimoire/import/Sub").unwrap()));
        assert!(!b.import_place_up());
        assert!(b.go(StoragePath::new(b"documents").unwrap()));
        assert!(!b.import_place_up());
    }

    // Where a Files card has no Rename and Delete it says why, in one line above Cancel (issue #476): a folder the
    // Kindle uses (documents itself, and its dictionaries and Downloads in any case: 2.4, issue #484), a folder
    // Grimoire uses (its own folder, a folder of it, `import/done`), or anything else outside documents and Grimoire's
    // folders for the user's files, a file as a folder. Nothing where the card has them, in a pick, or on a trash
    // entry. Every folder inside the allow-list has them, at any depth and whatever its name: in documents too, and
    // inside the Kindle's two folders there.
    #[test]
    fn a_card_without_delete_says_why() {
        let (base, _g) = storage("why");
        for d in [
            "documents/Books/Series", "documents/dictionaries/Extra", "documents/DOWNLOADS/Saved", "Downloads/Got", "fonts/Mine",
            "grimoire/import/done/Old", "grimoire/import/Trip/One/Two",
            "grimoire/templates/Planners/2026/Q1", "grimoire/templates/a&b; c'd %e #f", "grimoire/templates/Ünïcode é",
            "grimoire/templates/Hidden", "grimoire/photos/Trip", "grimoire/fonts/Inter", "grimoire/stickers/Sub",
            "grimoire/notes/Work", "grimoire/PDFs/School", "grimoire/packages/widgets",
        ] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        put_files(&format!("{base}/documents"), &[("a.pdf", 10)]);
        std::fs::write(format!("{base}/grimoire/templates/Hidden/.DS_Store"), b"x").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        let card = |b: &mut Browser, name: &str| -> (Vec<String>, Option<&'static str>) {
            let i = b.rows.iter().position(|r| r.name == name).unwrap_or_else(|| panic!("{name}"));
            b.open_card(i);
            let c = b.card.clone().expect("a card");
            let rows = b.card_lines(&c).1.into_iter().map(|r| r.3).collect();
            let why = b.card_why(&b.rows[i]);
            b.card = None;
            (rows, why)
        };
        let uses = Some("Files does not delete a folder Grimoire uses.");
        let kindle = Some("Files does not delete a folder the Kindle uses.");
        let only = Some("Files deletes only in Documents and in Grimoire's folders for your files.");
        let no_delete = |rows: &[String]| !rows.iter().any(|r| r == "Delete" || r == "Rename");
        for (folder, name, why) in [
            ("", "documents", kindle),
            ("documents", "dictionaries", kindle),
            ("documents", "DOWNLOADS", kindle),
            ("Downloads", "Got", only),
            ("", "fonts", only),
            ("fonts", "Mine", only),
            ("", "grimoire", uses),
            ("grimoire", "import", uses),
            ("grimoire", "templates", uses),
            ("grimoire", "PDFs", uses),
            ("grimoire", "packages", uses),
            ("grimoire", "trash", uses),
            ("grimoire/import", "done", uses),
            ("grimoire/PDFs", "School", only),
            ("grimoire/packages", "widgets", only),
        ] {
            assert!(b.go(if folder.is_empty() { StoragePath::root() } else { sp(folder) }), "{folder}");
            let (rows, w) = card(&mut b, name);
            assert_eq!(w, why, "{folder}/{name}");
            assert!(no_delete(&rows), "{folder}/{name}: {rows:?}");
        }
        for (folder, name) in [
            ("documents", "Books"),
            ("documents/Books", "Series"),
            ("documents/dictionaries", "Extra"),
            ("documents/DOWNLOADS", "Saved"),
            ("grimoire/import", "Trip"),
            ("grimoire/import/Trip/One", "Two"),
            ("grimoire/import/done", "Old"),
            ("grimoire/templates/Planners/2026", "Q1"),
            ("grimoire/templates", "a&b; c'd %e #f"),
            ("grimoire/templates", "Ünïcode é"),
            ("grimoire/templates", "Hidden"),
            ("grimoire/photos", "Trip"),
            ("grimoire/fonts", "Inter"),
            ("grimoire/stickers", "Sub"),
            ("grimoire/notes", "Work"),
        ] {
            assert!(b.go(sp(folder)), "{folder}");
            let (rows, w) = card(&mut b, name);
            assert_eq!(w, None, "{folder}/{name}");
            assert!(rows.ends_with(&["Rename".to_string(), "Delete".to_string(), "Select".to_string(), "Cancel".to_string()]), "{folder}/{name}: {rows:?}");
        }
        // (a pick offers none of it, and says nothing of it)
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), FilesPrefs::default()));
        assert!(p.go(sp("documents")));
        let (rows, w) = card(&mut p, "Books");
        assert_eq!((rows.as_slice(), w), (&["Open".to_string(), "Cancel".to_string()][..], None));
    }

    // A folder whose contents changed after Files listed it is still the folder its card was opened for (issue #476):
    // its Delete moves it to the trash, and its Rename renames it, where both said "File changed. Try again.".
    #[test]
    fn a_folder_changed_after_its_listing_is_renamed_and_deleted() {
        let (base, _g) = storage("changed");
        let t = format!("{base}/grimoire/templates");
        std::fs::create_dir_all(format!("{t}/Planners")).unwrap();
        std::fs::create_dir_all(format!("{t}/Sets")).unwrap();
        std::fs::write(format!("{t}/Planners/a.png"), b"x").unwrap();
        std::fs::write(format!("{t}/b.png"), b"x").unwrap();
        std::fs::write(format!("{t}/c.png"), b"x").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/templates")));
        let at = |b: &Browser, n: &str| b.rows.iter().position(|r| r.name == n).unwrap();
        b.open_card(at(&b, "Planners"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::rename(format!("{t}/b.png"), format!("{t}/Planners/b.png")).unwrap();
        assert_eq!(b.delete_ask(), Ok(()));
        assert_eq!(b.trash_card(), Ok("Moved to grimoire/trash".to_string()));
        assert!(!std::path::Path::new(&format!("{t}/Planners")).exists());
        b.open_card(at(&b, "Sets"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::rename(format!("{t}/c.png"), format!("{t}/Sets/c.png")).unwrap();
        assert_eq!(b.rename_begin(), Ok(b"Sets".to_vec()));
        assert_eq!(b.rename_to(b"Sets 2026"), Ok(Some(sp("grimoire/templates/Sets 2026"))));
        assert!(std::path::Path::new(&format!("{t}/Sets 2026/c.png")).exists());
    }

    // The card and its line fit the screen, upright and turned (issue #476): every row of the tallest folder cards, with
    // Delete or with the line in its place, is on the screen and clear of the line.
    #[test]
    fn a_folder_card_and_its_why_fit_the_screen() {
        let (base, _g) = storage("whyfit");
        for d in ["Downloads/Pics", "grimoire/import/Pics"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
            std::fs::write(format!("{base}/{d}/p.png"), b"x").unwrap();
        }
        i18n_set("en");
        assert_eq!(font_init(), 0);
        ui_init(300.0);
        for (w, h) in [(1860, 2480), (2480, 1860)] {
            let mut a = App { w, h, dpi: 300.0, ..Default::default() };
            assert_eq!(canvas_init(&mut a.screen, w, h), 0);
            for (folder, n, last) in [("Downloads", 4, B_CARD_CANCEL), ("grimoire/import", 7, B_CARD_TRASH)] {
                let mut b = Browser::default();
                assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
                assert!(b.go(sp(folder)));
                b.draw(&mut a);
                // (the Import place's Look again has no card)
                let with_card: Vec<usize> = (0..b.row_rects.len()).filter(|&i| b.has_card(i)).collect();
                for i in with_card {
                    b.open_card(i);
                    b.draw(&mut a);
                    let at = format!("{w}x{h} {folder} row {i}");
                    let c = b.card.as_ref().expect(&at);
                    assert_eq!(c.hits.h.len(), n, "{at}");
                    assert!(c.hits.h.iter().any(|x| x.id == last), "{at}");
                    let screen = Rect::new(0, 0, w, h);
                    assert!(rect_contains_rect(screen, c.rect), "{at}: {:?}", c.rect);
                    assert!(c.hits.h.iter().all(|x| rect_contains_rect(c.rect, x.r)), "{at}");
                    b.card = None;
                }
            }
        }
    }

    fn sp(s: &str) -> StoragePath {
        StoragePath::new(s.as_bytes()).unwrap()
    }

    fn row_names(b: &Browser) -> Vec<String> {
        b.rows.iter().map(|r| r.name.clone()).collect()
    }

    // Files' root (2.2): place mode lists Import, the Kindle's folders, Grimoire's places and the Kindle's fonts that
    // are there, and All storage, in that order; pick mode keeps its own four. Grimoire's PDFs and trash open in
    // place mode (read only), never in pick mode; the path line names the place.
    #[test]
    fn the_place_root_lists_grimoire_places_and_the_kindles_folders() {
        let (base, _g) = storage("placeroot");
        for d in ["documents/Books", "grimoire/templates", "grimoire/photos", "grimoire/fonts", "fonts", "grimoire/PDFs/School", "grimoire/trash"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        std::fs::write(format!("{base}/grimoire/PDFs/School/x.pdf"), b"%PDF-1.4\n").unwrap();
        i18n_set("en");
        let card = FilesPrefs { card: true, ..Default::default() };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), card));
        assert_eq!(b.mode, BrowseMode::Place);
        assert_eq!(row_names(&b), ["Import", "documents", "Templates", "Photos", "Fonts", "Kindle fonts", "PDF copies", "Trash", "All storage"]);
        let labels: Vec<String> = b.rows.iter().map(|r| b.row_label(r)).collect();
        assert_eq!(labels[5], "Kindle fonts");
        assert_eq!(b.row_sub(&b.rows[5]), "fonts");
        assert_eq!(b.row_sub(&b.rows[4]), "grimoire/fonts");
        assert!(b.go(sp("grimoire/PDFs/School")));
        assert_eq!(row_names(&b), ["x.pdf"]);
        assert_eq!(b.crumbs(), "Files > PDF copies > School");
        assert!(b.go(sp("documents/Books")));
        assert_eq!(b.crumbs(), "Files > Documents > Books");
        assert!(b.go(sp("grimoire/trash")));
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), card));
        assert_eq!(p.mode, BrowseMode::Pick);
        assert_eq!(row_names(&p), ["Import", "documents", "All storage"]);
        assert!(!p.go(sp("grimoire/PDFs/School")));
        assert!(!p.go(sp("grimoire/trash")));
    }

    // Text notes (#405): Files lists .md and .txt files as text rows (Show or not; never in a pick), and grimoire/notes
    // as its Notes place once the folder is there. A text row's tap opens it, writable only where Rename may write
    // (inside Grimoire's folders for the user's files, notes among them); its card says "Text" and offers Open. The
    // header's New text note asks for a note in grimoire/notes. The bytes are read through the walk, `max` + 1 at most.
    #[test]
    fn text_files_open_as_notes_and_notes_is_a_writable_place() {
        let (base, _g) = storage("texts");
        put_files(&format!("{base}/documents/T"), &[("a.md", 10), ("b.TXT", 10), ("c.markdown", 10)]);
        put_files(&format!("{base}/grimoire/notes"), &[("n.md", 10)]);
        put_files(&format!("{base}/grimoire/import"), &[("README.txt", 10)]);
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert_eq!(row_names(&b), ["Import", "documents", "Notes", "Trash", "All storage"]);
        assert_eq!(b.row_label(&b.rows[2]), "Notes");
        assert_eq!(b.row_sub(&b.rows[2]), "grimoire/notes");
        assert!(b.go(sp("documents/T")));
        assert_eq!(row_names(&b), ["a.md", "b.TXT"]);
        assert!(b.rows.iter().all(|r| r.kind == RowKind::Text));
        let lines = |b: &mut Browser, i: usize| -> (String, Vec<String>) {
            b.open_card(i);
            let c = b.card.clone().expect("a card");
            let (d, rows) = b.card_lines(&c);
            b.card = None;
            (d, rows.into_iter().map(|r| r.3).collect())
        };
        let (d, rows) = lines(&mut b, 0);
        assert!(d.starts_with("Text, "), "{d}");
        assert_eq!(rows, ["Open", "Rename", "Delete", "Select", "Cancel"]);
        let mut a = screen_app();
        let tap = |b: &mut Browser, a: &mut App, id: i32, arg: i32| b.act(a, Hit { id, arg, ..Default::default() });
        assert_eq!(tap(&mut b, &mut a, B_ROW, 1), BrowserResult::OpenText(sp("documents/T/b.TXT"), false));
        assert!(b.go(sp("grimoire/notes")));
        assert_eq!(b.crumbs(), "Files > Notes");
        let (_, rows) = lines(&mut b, 0);
        assert_eq!(rows, ["Open", "Rename", "Delete", "Select", "Cancel"]);
        assert_eq!(tap(&mut b, &mut a, B_ROW, 0), BrowserResult::OpenText(sp("grimoire/notes/n.md"), true));
        assert_eq!(tap(&mut b, &mut a, B_NEW_TEXT, 0), BrowserResult::NewText(Some(sp("grimoire/notes"))));
        let (path, bytes) = b.read_text(&sp("grimoire/notes/n.md"), 1 << 10).expect("it reads");
        assert_eq!(path, format!("{base}/grimoire/notes/n.md"));
        assert_eq!(bytes.len(), 19);
        assert_eq!(b.read_text(&sp("grimoire/notes/n.md"), 4).map(|(_, b)| b.len()), Some(5));
        assert!(b.read_text(&sp("grimoire/notes/gone.md"), 4).is_none());
        // (back from a note: Files at the place's folder, entered as its row is, so Back goes to the root)
        // (in Grimoire's other folders a text file is another file: its README.txt is no note)
        assert!(b.go(sp("grimoire/import")));
        assert!(!b.rows.iter().any(|r| r.kind == RowKind::Text), "{:?}", row_names(&b));
        let mut r = Browser::default();
        assert!(r.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(r.reopen_at(sp("grimoire/notes")));
        assert!(r.up(now_ms()));
        assert!(r.at.is_none());
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), FilesPrefs { card: true, ..Default::default() }));
        assert!(p.go(sp("documents/T")));
        assert!(p.rows.is_empty(), "{:?}", row_names(&p));
    }

    // The way to the Files card is the root's last row, in either mode, while the card is not in the Library;
    // once it is, the row is not there.
    #[test]
    fn show_files_in_library_is_the_roots_last_row_until_the_card_is_shown() {
        let (_base, _g) = storage("showcard");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::import(), FilesPrefs::default()));
        assert_eq!(row_names(&b), ["Import", "All storage", "Show Files in Library"]);
        assert_eq!(b.rows.last().map(|r| r.kind), Some(RowKind::ShowCard));
        assert!(b.open(PickSpec::place(), FilesPrefs::default()));
        assert_eq!(b.rows.last().map(|r| r.kind), Some(RowKind::ShowCard));
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.rows.iter().all(|r| r.kind != RowKind::ShowCard));
        assert_eq!(b.rows.last().map(|r| r.name.as_str()), Some("All storage"));
    }

    // Files' order (2.2): folders first; by name (digit runs as numbers, accents folded), by the newest, by the
    // largest (folders by name); ties by name; a row with no stat (a link) after those with one.
    #[test]
    fn files_sort_by_name_newest_and_size() {
        let st = |mtime: i64, size: u64| Some(FsStat { mtime, size, ..Default::default() });
        let items = [
            (false, "b.pdf", st(900, 3000)),
            (true, "Sub", st(995, 0)),
            (false, "a 10.pdf", st(700, 1000)),
            (false, "a 2.pdf", st(700, 2000)),
            (false, "\u{c1}caro.png", st(950, 2000)),
            (false, "link.pdf", None),
            (true, "Archive", st(100, 0)),
        ];
        let order = |sort: i32| -> Vec<&str> {
            let mut v: Vec<usize> = (0..items.len()).collect();
            v.sort_by(|&x, &y| files_cmp(items[x], items[y], sort));
            v.into_iter().map(|i| items[i].1).collect()
        };
        assert_eq!(order(0), ["Archive", "Sub", "a 2.pdf", "a 10.pdf", "\u{c1}caro.png", "b.pdf", "link.pdf"]);
        assert_eq!(order(1), ["Sub", "Archive", "\u{c1}caro.png", "b.pdf", "a 2.pdf", "a 10.pdf", "link.pdf"]);
        assert_eq!(order(2), ["Archive", "Sub", "b.pdf", "a 2.pdf", "\u{c1}caro.png", "a 10.pdf", "link.pdf"]);
    }

    // Files (2.2) in a folder: pictures and fonts listed beside PDFs and folders; Sort by newest or size stats every
    // row first (the rows shown stay until then, and a folder entered so shows no row before); Show all adds the
    // files Grimoire cannot use and the links, "link, not followed". The path's parts open their folders; the Go to
    // sheet has the places and the storage's other top folders.
    #[test]
    fn files_lists_every_kind_sorts_shows_links_and_goes_to() {
        let (base, _g) = storage("sorted");
        let d = format!("{base}/documents/Sorted");
        std::fs::create_dir_all(format!("{d}/Sub")).unwrap();
        std::fs::create_dir_all(format!("{base}/audible")).unwrap();
        let put = |n: &str, size: usize, age: u64| {
            let p = format!("{d}/{n}");
            std::fs::write(&p, vec![b'x'; size]).unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000 - age)).unwrap();
        };
        put("a.pdf", 1000, 300);
        put("b.pdf", 3000, 100);
        put("c.png", 2000, 50);
        put("d.ttf", 500, 200);
        put("e.bin", 4000, 10);
        std::os::unix::fs::symlink("a.pdf", format!("{d}/f.pdf")).unwrap();
        i18n_set("en");
        let kinds = |b: &Browser| -> Vec<RowKind> { b.rows.iter().map(|r| r.kind).collect() };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents/Sorted")));
        assert_eq!(row_names(&b), ["Sub", "a.pdf", "b.pdf", "c.png", "d.ttf"]);
        assert_eq!(kinds(&b), [RowKind::Dir, RowKind::Pdf, RowKind::Pdf, RowKind::Picture, RowKind::Font]);
        b.prefs.sort = 1;
        b.rebuild();
        assert!(b.next.is_some() && b.ready, "the rows shown stay while the stats come in");
        assert_eq!(row_names(&b), ["Sub", "a.pdf", "b.pdf", "c.png", "d.ttf"]);
        b.list_now();
        assert_eq!(row_names(&b), ["Sub", "c.png", "b.pdf", "d.ttf", "a.pdf"]);
        b.prefs.sort = 2;
        b.rebuild();
        b.list_now();
        assert_eq!(row_names(&b), ["Sub", "b.pdf", "c.png", "a.pdf", "d.ttf"]);
        b.prefs.sort = 0;
        b.prefs.show = 1;
        b.rebuild();
        assert_eq!(row_names(&b), ["Sub", "a.pdf", "b.pdf", "c.png", "d.ttf", "e.bin", "f.pdf"]);
        assert_eq!(kinds(&b)[5..], [RowKind::Other, RowKind::Link]);
        assert_eq!(b.row_sub(&b.rows[6]), "link, not followed");
        // entered by newest: no row shows until every stat is in
        let mut e = Browser::default();
        assert!(e.open(PickSpec::place(), FilesPrefs { card: true, sort: 1, show: 0 }));
        assert!(e.enter(sp("documents/Sorted"), false, now_ms()));
        while e.next.is_none() && !e.ready {
            e.step_listing(FS_SLICE_MS);
        }
        assert!(!e.ready && e.rows.is_empty());
        e.list_now();
        assert_eq!(row_names(&e), ["Sub", "c.png", "b.pdf", "d.ttf", "a.pdf"]);
        // the path's parts and where each opens
        assert!(b.go(sp("documents/Sorted/Sub")));
        let parts: Vec<(String, Option<Vec<u8>>)> = b.crumb_list().into_iter().map(|(l, p)| (l, p.map(|p| p.as_bytes().to_vec()))).collect();
        assert_eq!(
            parts,
            [
                ("Files".to_string(), None),
                ("Documents".to_string(), Some(b"documents".to_vec())),
                ("Sorted".to_string(), Some(b"documents/Sorted".to_vec())),
                ("Sub".to_string(), Some(b"documents/Sorted/Sub".to_vec())),
            ]
        );
        b.open_goto();
        let labels: Vec<&str> = b.goto.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(labels, ["Import", "Documents", "Trash", "All storage", "audible"]);
        assert!(b.goto[4].1 == sp("audible") && !b.goto[4].3 && b.goto[1].3);
    }

    // Files' item cards (2.2): a picture, a font and another file say what they are, with their size and date; a
    // picture offers Use as template and Use as photo (#146), a font Add to fonts (#161), another file nothing but
    // Cancel; a PDF offers its import; a PDF of the PDF copies opens the notebook it was written from and is never imported; a link
    // has no card. The trash lists its entries, the newest first, a notebook by its own name and a page by its
    // notebook's; a notebook's has a card (Restore, issue #144), a page's none.
    #[test]
    fn files_cards_say_what_a_file_is_and_the_trash_lists_its_entries() {
        let (base, _g) = storage("cards");
        let d = format!("{base}/documents/Sorted");
        std::fs::create_dir_all(&d).unwrap();
        for (n, size) in [("a.pdf", 1000), ("c.png", 2000), ("d.ttf", 500), ("e.bin", 4000)] {
            std::fs::write(format!("{d}/{n}"), vec![b'x'; size]).unwrap();
        }
        std::os::unix::fs::symlink("a.pdf", format!("{d}/f.pdf")).unwrap();
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Gamma", "School", PAPER_BLANK, &mut nb), 0);
        let mut mirror = String::new();
        crate::export::export_mirror_path(&nb, &crate::app::app_mirror_dir(), &mut mirror, 1200);
        std::fs::create_dir_all(std::path::Path::new(&mirror).parent().unwrap()).unwrap();
        std::fs::write(&mirror, b"%PDF-1.4\n").unwrap();
        for (entry, name) in [("20261101-000000-0001-1700000000", "Old"), ("20261101-000000-0002-1790000000", "Newer")] {
            std::fs::create_dir_all(format!("{base}/grimoire/trash/{entry}")).unwrap();
            std::fs::write(format!("{base}/grimoire/trash/{entry}/notebook.ini"), format!("name={name}\nfolder=\n")).unwrap();
        }
        std::fs::write(format!("{base}/grimoire/trash/{}-p3-1750000000", nb.id.as_str()), b"").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, sort: 0, show: 1 }));
        assert!(b.go(sp("documents/Sorted")));
        assert_eq!(row_names(&b), ["a.pdf", "c.png", "d.ttf", "e.bin", "f.pdf"]);
        let card = |b: &mut Browser, i: usize| -> (String, Vec<String>) {
            b.open_card(i);
            let c = b.card.clone().expect("a card");
            let (d, rows) = b.card_lines(&c);
            (d, rows.into_iter().map(|r| r.3).collect())
        };
        let (d0, r0) = card(&mut b, 0);
        assert!(d0.starts_with("PDF, 1 KB, "), "{d0}");
        assert_eq!(r0, ["Import as notebook", "Use as template", "Rename", "Delete", "Select", "Cancel"]);
        let (d1, r1) = card(&mut b, 1);
        assert!(d1.starts_with("Picture, 2 KB, "), "{d1}");
        assert_eq!(r1, ["Use as template", "Use as photo", "Rename", "Delete", "Select", "Cancel"]);
        let (d2, r2) = card(&mut b, 2);
        assert!(d2.starts_with("Font, 1 KB, "), "{d2}");
        assert_eq!(r2, ["Add to fonts", "Rename", "Delete", "Select", "Cancel"]);
        let (d3, r3) = card(&mut b, 3);
        assert!(d3.starts_with("File, 4 KB, "), "{d3}");
        assert_eq!(r3, ["Rename", "Delete", "Select", "Cancel"]);
        b.card = None;
        assert!(!b.has_card(4));
        b.open_card(4);
        assert!(b.card.is_none(), "a link has no card");
        assert!(b.go(sp("grimoire/PDFs/School")));
        assert_eq!(row_names(&b), ["Gamma.pdf"]);
        let (_, rm) = card(&mut b, 0);
        assert_eq!(rm, ["Open its notebook", "Cancel"]);
        assert_eq!(b.rows[0].notebook.as_deref(), Some(nb.id.as_str()));
        b.card = None;
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        let labels: Vec<String> = b.rows.iter().map(|r| b.row_label(r)).collect();
        assert_eq!(labels, ["Newer", "Gamma", "Old"]);
        assert!(b.rows.iter().all(|r| r.kind == RowKind::Trashed));
        assert!(b.has_card(0) && !b.has_card(1) && b.has_card(2), "notebooks have a card, a page none");
        assert!(b.rows[0].dir && !b.rows[1].dir);
    }

    // A screen to draw the browser on (1860 x 2480, upright), for the tests that draw.
    fn screen_app() -> App {
        assert_eq!(font_init(), 0);
        ui_init(300.0);
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, a.w, a.h), 0);
        a
    }

    fn put_files(d: &str, files: &[(&str, usize)]) {
        std::fs::create_dir_all(d).unwrap();
        for (n, size) in files {
            std::fs::write(format!("{d}/{n}"), [b"%PDF-1.4\n".to_vec(), vec![b'x'; *size]].concat()).unwrap();
        }
    }

    // A card opened on a row while a new order is being made (Sort by size: the rows on screen stay, and can be
    // tapped, while the stats come in) stays on the file it was opened for when the new order takes their place: it
    // follows that file to its new row, says the same, and checks and acts on that file, against its stat when the
    // card opened. A press on the old rows is dropped.
    #[test]
    fn a_card_opened_while_sorting_follows_its_file() {
        let (base, _g) = storage("sortcard");
        let d = format!("{base}/documents/S");
        put_files(&d, &[("a.pdf", 1000), ("b.pdf", 3000), ("c.pdf", 2000)]);
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, sort: 0, show: 0 }));
        assert!(b.go(sp("documents/S")));
        assert_eq!(row_names(&b), ["a.pdf", "b.pdf", "c.pdf"]);
        b.prefs.sort = 2;
        b.rebuild();
        assert!(b.next.is_some(), "the new order is being made");
        b.open_card(0);
        let labels = |b: &Browser, c: &Card| -> (String, Vec<String>) {
            let (d, rows) = b.card_lines(c);
            (d, rows.into_iter().map(|r| r.3).collect())
        };
        let before = labels(&b, &b.card.clone().unwrap());
        assert!(before.0.starts_with("PDF, 1 KB, "), "{before:?}");
        b.pressed = Some(Hit { id: B_ROW, arg: 1, ..Default::default() });
        b.list_now();
        assert_eq!(row_names(&b), ["b.pdf", "c.pdf", "a.pdf"]);
        let c = b.card.clone().expect("the card stays open");
        assert_eq!(b.rows[c.row].name, "a.pdf", "the card follows its file");
        assert_eq!(labels(&b, &c), before);
        assert!(b.pressed.is_none(), "a press on the old rows is dropped");
        assert!(c.path == sp("documents/S/a.pdf") && b.unchanged(&c));
        // (the check is against the file the card was opened for: a.pdf changed, nothing acts)
        std::fs::write(format!("{d}/a.pdf"), b"%PDF-1.4\nlonger than it was").unwrap();
        assert!(!b.unchanged(&c));
    }

    // The same while Show narrows the rows (every file to the usable ones) under a card on a file that is not listed
    // then: the card closes, and nothing reads past the rows (drawing the card read them by its number, past the end).
    #[test]
    fn a_card_whose_file_is_no_longer_listed_closes() {
        let (base, _g) = storage("showcard2");
        put_files(&format!("{base}/documents/S"), &[("a.pdf", 1000), ("b.pdf", 3000), ("e.bin", 4000), ("f.bin", 10)]);
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, sort: 0, show: 1 }));
        assert!(b.go(sp("documents/S")));
        assert_eq!(row_names(&b), ["a.pdf", "b.pdf", "e.bin", "f.bin"]);
        b.prefs.sort = 2;
        b.rebuild();
        b.prefs.show = 0;
        b.rebuild();
        assert!(b.next.is_some());
        b.open_card(3);
        assert!(b.card.is_some());
        b.list_now();
        assert_eq!(row_names(&b), ["b.pdf", "a.pdf"]);
        let mut out = String::new();
        assert!(b.probe(2480, "card", &mut out) && out.is_empty(), "{out}");
        assert!(b.card.is_none(), "its file is not listed now");
        let mut a = screen_app();
        b.draw(&mut a);
        canvas_free(&mut a.screen);
    }

    // The Go to sheet reads the storage root at once on the tap, and all of it within GOTO_MS (by a clock that runs
    // a millisecond a call: names and kinds, a stat only where the kind is not known), and it leaves out a top folder
    // whose name holds a line break, as the rows do.
    #[test]
    fn go_to_reads_the_root_within_its_time_and_leaves_out_odd_names() {
        let (base, _g) = storage("gotoroot");
        for i in 0..400 {
            std::fs::create_dir_all(format!("{base}/F{i:03}")).unwrap();
        }
        std::fs::create_dir_all(format!("{base}/Top\nX")).unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        let mut t = 0u32;
        let mut clock = || {
            t += 1;
            t
        };
        let l = root_listing(b.storage.as_ref().unwrap(), false, &mut clock).unwrap();
        assert!(!l.entries.is_empty());
        assert!(t <= GOTO_MS + 5, "the tap waited {t} ms");
        b.open_goto();
        let labels: Vec<&str> = b.goto.iter().map(|g| g.0.as_str()).collect();
        assert!(labels.contains(&"F000") && labels.contains(&"F399"), "{labels:?}");
        assert!(!labels.iter().any(|l| l.contains('\n')), "a name with a line break is no row");
    }

    // The Trash place reads a notebook's name through the walk: an entry that was a folder when listed and is a link
    // to another folder when its name is read gives no name (the entry's own shows), and a name is cut as the store
    // cuts one. A file's entry with no record beside it shows its own name, with the time in it.
    #[test]
    fn trash_names_are_read_through_the_walk() {
        let (base, _g) = storage("trashwalk");
        let t = format!("{base}/grimoire/trash");
        let other = format!("{base}/elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(format!("{other}/notebook.ini"), "name=FROM-ELSEWHERE\n").unwrap();
        let swapped = "20261101-000000-0007-1790000700";
        let long = "20261101-000000-0006-1790000600";
        for (entry, name) in [(swapped, "Real".to_string()), (long, "N".repeat(300))] {
            std::fs::create_dir_all(format!("{t}/{entry}")).unwrap();
            std::fs::write(format!("{t}/{entry}/notebook.ini"), format!("name={name}\n")).unwrap();
        }
        std::fs::create_dir_all(format!("{t}/files-20261115-120000-1234")).unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/trash")));
        assert_eq!(row_names(&b), ["files-20261115-120000-1234", swapped, long]);
        // (after the listing, the folder is swapped for a link to another)
        std::fs::remove_dir_all(format!("{t}/{swapped}")).unwrap();
        std::os::unix::fs::symlink(&other, format!("{t}/{swapped}")).unwrap();
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        let labels: Vec<String> = b.rows.iter().map(|r| b.row_label(r)).collect();
        assert_eq!(labels[0], "files-20261115-120000-1234", "no record: the entry's own name");
        assert_eq!(labels[1], swapped, "nothing read through the link");
        assert_eq!(labels[2], "N".repeat(STORE_NAME_LEN - 1));
        assert!(b.rows[0].when > 0 && !b.row_sub(&b.rows[0]).is_empty());
    }

    // The Trash place reads the trash through fsview's trash listing (`fsview_trash_entries`), as the storage writes
    // define it: a trash holding both forms side by side, a file trashed now by fsview's own trash and one trashed
    // earlier (`files-<stamp>-<4 hex>`, each beside its record), a `files-` entry with no record, a notebook
    // (`<id>-<time>`), a page (`<id>-p<page>-<time>`) and a name of another form. The rows are the listing's entries in
    // its order (the newest first by the time in each name, the other form last), with its times; a file shows the
    // name its record holds, a notebook its own, a page its notebook's; the entry with no record and the other form
    // show their own names, and only the other form has no date (nor a size: it is empty). A card (Restore, issue #144) on
    // the files' entries and the notebook's, none on the page's or the other form's.
    #[test]
    fn the_trash_place_lists_both_forms_through_fsviews_listing() {
        let (base, _g) = storage("trashforms");
        let t = format!("{base}/grimoire/trash");
        std::fs::create_dir_all(format!("{base}/grimoire/templates")).unwrap();
        std::fs::write(format!("{base}/grimoire/templates/Grid.png"), b"a template").unwrap();
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Gamma", "", PAPER_BLANK, &mut nb), 0);
        // (a file trashed now, by the storage writes' own trash)
        let st = FsStorage::open(&base, &format!("{base}/grimoire")).unwrap();
        let grid = sp("grimoire/templates/Grid.png");
        let listed = st.stat(&grid, false).unwrap();
        let made = String::from_utf8(st.trash(&grid, &listed).unwrap()).unwrap();
        assert!(made.starts_with("files-") && !std::path::Path::new(&format!("{base}/grimoire/templates/Grid.png")).exists());
        // (the older entries: a notebook of 2026-10-26, a file's of 2026-10-20 with its record, one of 2026-10-10
        // with none, a page of 2026-09-21, and a name of another form)
        let kept = "20261001-000000-0001-1793000000";
        std::fs::create_dir_all(format!("{t}/{kept}")).unwrap();
        std::fs::write(format!("{t}/{kept}/notebook.ini"), "name=Kept\n").unwrap();
        let beach = "files-20261020-090000-00ff";
        std::fs::create_dir_all(format!("{t}/{beach}")).unwrap();
        std::fs::write(format!("{t}/{beach}/beach.jpg"), b"a photo").unwrap();
        std::fs::write(format!("{t}/{beach}/{TRASH_RECORD}"), "# a record\nfrom=grimoire/photos/beach.jpg\ntime=1792483200\n").unwrap();
        let bare = "files-20261010-080000-0abc";
        std::fs::create_dir_all(format!("{t}/{bare}")).unwrap();
        let page = format!("{}-p3-1790000500", nb.id.as_str());
        std::fs::write(format!("{t}/{page}"), b"").unwrap();
        std::fs::write(format!("{t}/notes"), b"").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/trash")));
        let mut l = FsListing::start(&st, &st.trash_dir().unwrap(), false).unwrap();
        while !l.step(FS_SLICE_MS) {}
        let listing: Vec<(String, i64)> =
            fsview_trash_entries(&l.entries).into_iter().map(|e| (String::from_utf8(e.name).unwrap(), e.time)).collect();
        let rows: Vec<(String, i64)> = b.rows.iter().map(|r| (r.name.clone(), r.when)).collect();
        assert_eq!(rows, listing, "the rows are fsview's listing, in its order, with its times");
        assert_eq!(row_names(&b), [made.as_str(), kept, beach, bare, page.as_str(), "notes"]);
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        let labels: Vec<String> = b.rows.iter().map(|r| b.row_label(r)).collect();
        assert_eq!(labels, ["Grid.png", "Kept", "beach.jpg", bare, "Gamma", "notes"]);
        assert!(b.rows[..5].iter().all(|r| r.when > 0 && !b.row_sub(r).is_empty()));
        assert!(b.rows[5].when == 0 && b.rows[5].size == Some(0) && b.row_sub(&b.rows[5]).is_empty(), "no date, and no bytes to say");
        assert!(b.rows.iter().all(|r| r.kind == RowKind::Trashed));
        let cards: Vec<bool> = (0..b.rows.len()).map(|i| b.has_card(i)).collect();
        assert_eq!(cards, [true, true, true, true, false, false]);
    }

    // Empty trash (2.3, issue #330) is offered in the Trash place only, with an entry listed and once the trash's size
    // is known (its question says it): an empty trash has no Empty trash, nor does a trash whose walk is still to come,
    // nor any other place.
    #[test]
    fn an_empty_trash_has_no_empty_trash() {
        let (base, _g) = storage("emptyoffer");
        let t = format!("{base}/grimoire/trash");
        std::fs::create_dir_all(&t).unwrap();
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert!(b.ready && b.rows.is_empty() && b.sizes.as_ref().is_some_and(|s| s.done));
        assert!(!b.empty_offered(), "an empty trash");
        assert!(!b.empty_ask(RECT_EMPTY) && b.card.is_none());
        // an entry, the place read again: not before its size is known, then offered
        std::fs::write(format!("{t}/20261101-000000-0001-p3-1790000500"), vec![b'p'; 2048]).unwrap();
        b.sizes_again();
        b.relist(now_ms());
        assert_eq!(b.rows.len(), 1);
        assert!(!b.empty_offered(), "the trash's size is not known yet");
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert!(b.empty_offered());
        // (never anywhere else: the root, another place)
        b.show_root();
        assert!(!b.empty_offered());
        std::fs::create_dir_all(format!("{base}/grimoire/templates")).unwrap();
        std::fs::write(format!("{base}/grimoire/templates/a.png"), b"x").unwrap();
        assert!(b.go(sp("grimoire/templates")));
        assert!(!b.empty_offered());
    }

    // Empty trash's question counts the entries the place lists and their bytes, and says so; closing it (its Cancel,
    // or a tap outside, each once the question was shown) asks nothing of the job and deletes nothing. Its Empty trash
    // asks the job for the names listed, and while that is queued the place offers no Empty trash and no entry's card
    // (Restore). Everything is tapped as the user taps it: the chip, Cancel, outside, Empty trash. No child is forked:
    // the first child counts as busy (bg_test_hold), so the job waits in the queue.
    #[test]
    fn cancel_deletes_nothing_and_the_job_is_asked_for_the_rows() {
        let (base, _g) = storage("emptyask");
        let t = format!("{base}/grimoire/trash");
        std::fs::create_dir_all(format!("{t}/20261001-000000-0001-1793000000")).unwrap();
        std::fs::write(format!("{t}/20261001-000000-0001-1793000000/notebook.ini"), vec![b'n'; 5 * 1024]).unwrap();
        std::fs::write(format!("{t}/20261101-000000-0001-p3-1790000500"), vec![b'p'; 2048]).unwrap();
        std::fs::write(format!("{t}/notes"), b"").unwrap();
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        crate::bgjob::bg_test_hold(true);
        b.draw(&mut a);
        // (the chip opens the question; the question answers once it has been shown, as the Delete question does)
        let ask = |b: &mut Browser, a: &mut App| -> u32 {
            let chip = b.point("empty").expect("the chip");
            tap_at(b, a, chip, now_ms(), 0);
            assert!(b.card.as_ref().is_some_and(|c| c.empty), "the chip asks");
            app_flush(a);
            let Asked::Shown(shown) = a.asked else { panic!("the flush presents it: {:?}", a.asked) };
            shown.wrapping_add(PEN_REOPEN_MS)
        };
        let seen = ask(&mut b, &mut a);
        let card = b.card.clone().unwrap();
        assert!(card.empty && card.empty_n == 3 && card.empty_bytes == 7 * 1024);
        assert_eq!(Browser::empty_text(&card), "3 entries (7 KB) will be deleted for good.");
        let (title, rows) = b.card_lines(&card);
        assert_eq!(title, "Empty the trash?");
        assert_eq!(rows.iter().map(|r| (r.0, r.3.as_str())).collect::<Vec<_>>(), [(B_EMPTY_YES, "Empty trash"), (B_CARD_CANCEL, "Cancel")]);
        // Cancel: the question goes, and nothing else happens
        let cancel = b.point("card.cancel").expect("its Cancel");
        tap_at(&mut b, &mut a, cancel, seen, 0);
        assert!(b.card.is_none(), "Cancel closes it");
        assert_eq!(bg_kind_count(BgKind::EmptyTrash), 0);
        assert_eq!(names_in(&t).len(), 3);
        assert!(b.empty_offered() && b.has_card(0));
        // a tap outside the question: the same
        b.draw(&mut a);
        let seen = ask(&mut b, &mut a);
        tap_at(&mut b, &mut a, (930.0, 60.0), seen, 0);
        assert!(b.card.is_none(), "a tap outside closes it");
        assert_eq!(bg_kind_count(BgKind::EmptyTrash), 0);
        assert_eq!(names_in(&t).len(), 3);
        // Empty trash: the job, for the names listed, and the place waits on it
        b.draw(&mut a);
        let seen = ask(&mut b, &mut a);
        let yes = b.point("card.empty").expect("its Empty trash");
        tap_at(&mut b, &mut a, yes, seen, 0);
        assert!(b.card.is_none());
        assert_eq!(bg_kind_count(BgKind::EmptyTrash), 1);
        assert!(!b.empty_offered() && !b.has_card(0));
        b.draw(&mut a);
        assert!(b.point("empty").is_none(), "no chip while it is queued");
        assert!(!b.empty_ask(RECT_EMPTY) && !b.empty_confirm(), "one at a time");
        crate::bgjob::bg_test_hold(false);
        assert!(b.empty_offered() && b.has_card(0));
        assert_eq!(names_in(&t).len(), 3);
        canvas_free(&mut a.screen);
    }

    fn names_in(dir: &str) -> Vec<String> {
        std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
    }

    // Show all in a folder of 6,000 links (the listing keeps 5,000 of their names): no more than 5,000 rows, and
    // "Showing the first 5000." is said, as for 5,000 entries. With the usable files shown, the links are not rows
    // and nothing is said.
    #[test]
    fn show_all_past_5000_links_says_so_and_keeps_the_cap() {
        let (base, _g) = storage("links6000");
        let d = format!("{base}/documents/Links");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(format!("{d}/a.pdf"), b"%PDF-1.4\n").unwrap();
        for i in 0..6000 {
            std::os::unix::fs::symlink("a.pdf", format!("{d}/l{i}")).unwrap();
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, sort: 0, show: 1 }));
        assert!(b.go(sp("documents/Links")));
        assert_eq!(b.rows.len(), FS_LIST_MAX);
        assert!(b.capped, "Showing the first 5000.");
        b.prefs.show = 0;
        b.rebuild();
        assert!(b.rows.len() == 1 && !b.capped);
    }

    // The picker's path line names a folder by the place that holds it however it was reached (All storage, then
    // documents/Books: "Files > Documents > Books", as before Files); Files' path bar names the place the way in
    // started at, as its Back goes up to it.
    #[test]
    fn the_pickers_path_line_names_the_place_that_holds_the_folder() {
        let (base, _g) = storage("pickcrumbs");
        std::fs::create_dir_all(format!("{base}/documents/Books")).unwrap();
        i18n_set("en");
        let cases = [(PickSpec::import(), "Files > Documents > Books"), (PickSpec::place(), "Files > All storage > documents > Books")];
        for (spec, want) in cases {
            let mut b = Browser::default();
            assert!(b.open(spec, FilesPrefs { card: true, ..Default::default() }));
            assert!(b.enter(StoragePath::root(), true, now_ms()));
            b.list_now();
            assert!(b.go(sp("documents/Books")));
            assert_eq!(b.crumbs(), want);
        }
    }

    // The Trash place has no Sort or Show chip on its path bar (its order is the time in each name, and it lists all
    // it holds); a folder elsewhere in Files has both.
    #[test]
    fn the_trash_place_has_no_sort_or_show_chip() {
        let (base, _g) = storage("trashchips");
        std::fs::create_dir_all(format!("{base}/grimoire/trash/20261101-000000-0001-1790000000")).unwrap();
        std::fs::create_dir_all(format!("{base}/documents")).unwrap();
        i18n_set("en");
        let mut a = screen_app();
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents")));
        b.draw(&mut a);
        assert!(b.point("sort").is_some() && b.point("show").is_some());
        assert!(b.go(sp("grimoire/trash")));
        b.draw(&mut a);
        assert!(b.point("sort").is_none() && b.point("show").is_none());
        assert!(b.point("crumb.2").is_some(), "the path's parts are there");
        canvas_free(&mut a.screen);
    }

    // A trash past the listing's cap (every deleted page is an entry, and the trash only grows): the Trash place lists
    // the newest 5,000 by the time in each name, never the first 5,000 the storage gives, so the photo deleted a moment
    // ago is its first row and can be restored; the entries let go are the oldest, and "Showing the first 5000." is
    // said.
    #[test]
    fn the_trash_place_keeps_the_newest_past_the_cap() {
        let (base, _g) = storage("trashcap");
        let (t, ph) = (format!("{base}/grimoire/trash"), format!("{base}/grimoire/photos"));
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), b"a photo").unwrap();
        let old = FS_LIST_MAX + 200;
        for i in 0..old {
            std::fs::write(format!("{t}/20261101-000000-0001-p{}-{}", i + 1, 1_700_000_000 + i), b"").unwrap();
        }
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "beach.jpg"));
        assert!(b.trash_card().is_ok());
        assert!(b.go(sp("grimoire/trash")));
        assert_eq!(b.rows.len(), FS_LIST_MAX);
        assert!(b.capped, "Showing the first 5000.");
        assert!(b.rows[0].name.starts_with("files-") && b.has_card(0), "the photo just deleted is the first row: {}", b.rows[0].name);
        let oldest_kept = b.rows.iter().map(|r| r.when).min().unwrap();
        assert_eq!(oldest_kept, 1_700_000_000 + 201, "the 201 oldest entries are the ones let go");
        b.open_card(0);
        assert_eq!(b.restore_card(), Ok((Some("Restored to grimoire/photos.".to_string()), None)));
        assert!(std::path::Path::new(&format!("{ph}/beach.jpg")).exists());
    }

    // The card a row opens, in the tests: its details and the labels of its rows.
    fn card_of(b: &mut Browser, i: usize) -> (String, Vec<String>) {
        b.open_card(i);
        let c = b.card.clone().expect("a card");
        let (d, rows) = b.card_lines(&c);
        (d, rows.into_iter().map(|r| r.3).collect())
    }

    fn row_of(b: &Browser, name: &str) -> usize {
        b.rows.iter().position(|r| r.name == name).unwrap_or_else(|| panic!("no row {name}: {:?}", row_names(b)))
    }

    fn card_named(b: &mut Browser, name: &str) -> (String, Vec<String>) {
        let i = row_of(b, name);
        card_of(b, i)
    }

    // A folder card's check before acting is by identity (issue #144; #132's final verify): the folder the card was
    // opened for, swapped for another folder of the same name (removed, and another renamed to it), is refused, as a
    // file is; the same folder with a file put in it since (its size and time changed) is still the one.
    #[test]
    fn a_folder_cards_check_is_by_the_folders_identity() {
        let (base, _g) = storage("swapfolder");
        let imp = format!("{base}/grimoire/import");
        for d in ["Trip", "Other"] {
            std::fs::create_dir_all(format!("{imp}/{d}")).unwrap();
            std::fs::write(format!("{imp}/{d}/p1.png"), b"a picture").unwrap();
        }
        i18n_set("en");
        for spec in [PickSpec::place(), PickSpec::import()] {
            let mut b = Browser::default();
            assert!(b.open(spec, FilesPrefs { card: true, ..Default::default() }));
            assert!(b.go(sp("grimoire/import")));
            let i = row_of(&b, "Trip");
            b.open_card(i);
            let c = b.card.clone().expect("a folder's card");
            assert!(b.unchanged(&c), "nothing changed yet");
            std::fs::write(format!("{imp}/Trip/p2.png"), b"another").unwrap();
            assert!(b.unchanged(&c), "the same folder, with a file more");
            std::fs::rename(format!("{imp}/Trip"), format!("{imp}/Was")).unwrap();
            std::fs::rename(format!("{imp}/Other"), format!("{imp}/Trip")).unwrap();
            assert!(!b.unchanged(&c), "another folder at the path is not the one the card was opened for");
            // (back as it was, for the other mode)
            std::fs::rename(format!("{imp}/Trip"), format!("{imp}/Other")).unwrap();
            std::fs::rename(format!("{imp}/Was"), format!("{imp}/Trip")).unwrap();
            std::fs::remove_file(format!("{imp}/Trip/p2.png")).unwrap();
        }
    }

    // What the screen says of each refusal (pure): a rule broken names its rule, the character for one a name cannot
    // hold; each storage refusal its words and what follows (the keyboard stays for a name, the folder is read again
    // for a change).
    #[test]
    fn each_refusal_has_its_words() {
        i18n_set("en");
        let n = |r: NameRule, new: &[u8]| name_refusal(r, b"Grid.png", new);
        assert_eq!(n(NameRule::Char(b':'), b"a:b.png"), "Name can't contain :");
        assert_eq!(n(NameRule::Char(b'"'), b"a\"b.png"), "Name can't contain \"");
        assert_eq!(n(NameRule::Control, b"a\tb.png"), "Name can't contain U+0009");
        assert_eq!(n(NameRule::Control, "a\u{85}b.png".as_bytes()), "Name can't contain U+0085");
        assert_eq!(n(NameRule::LeadingSpace, b" a.png"), "Name can't start or end with a space.");
        assert_eq!(n(NameRule::TrailingSpace, b"a.png "), "Name can't start or end with a space.");
        assert_eq!(n(NameRule::LeadingDot, b".a.png"), "Name can't start or end with a dot.");
        assert_eq!(n(NameRule::TrailingDot, b"a.png."), "Name can't start or end with a dot.");
        assert_eq!(n(NameRule::Extension, b"a.jpg"), "Keep the extension .png.");
        assert_eq!(n(NameRule::TooLong, b"x"), "Name too long.");
        assert_eq!(zone_refusal(b"Sub.SDR"), "Name can't contain .sdr");
        assert_eq!(zone_refusal(b"done"), "That name is taken.");
        let r = |e: FsWriteErr, act: Act| refusal(e, act, b"Grid.png", b"Lines.png");
        assert_eq!(r(FsWriteErr::Changed, Act::Rename), ("File changed. Try again.".to_string(), Then::Relist));
        assert_eq!(r(FsWriteErr::Busy, Act::Trash), ("Importing now.".to_string(), Then::Nothing));
        assert_eq!(r(FsWriteErr::Busy, Act::Rename), ("Importing now.".to_string(), Then::Nothing));
        assert_eq!(r(FsWriteErr::Exists, Act::Rename), ("That name is taken.".to_string(), Then::Keyboard));
        assert_eq!(r(FsWriteErr::Refused, Act::Rename), ("Couldn't rename.".to_string(), Then::Keyboard));
        assert_eq!(r(FsWriteErr::Name(NameRule::Char(b'*')), Act::Rename), ("Name can't contain *".to_string(), Then::Keyboard));
        assert_eq!(r(FsWriteErr::TooLong, Act::Rename), ("Path too long.".to_string(), Then::Keyboard));
        assert_eq!(r(FsWriteErr::Io(5), Act::Rename), ("Couldn't rename.".to_string(), Then::Relist));
        assert_eq!(r(FsWriteErr::Refused, Act::Trash), ("Couldn't move to trash.".to_string(), Then::Relist));
        assert_eq!(r(FsWriteErr::Exists, Act::Restore), ("Couldn't restore. Name taken.".to_string(), Then::Relist));
        assert_eq!(r(FsWriteErr::FolderGone, Act::Restore), ("Couldn't restore. Folder gone.".to_string(), Then::Nothing));
        assert_eq!(r(FsWriteErr::BadRecord, Act::Restore), ("Couldn't restore.".to_string(), Then::Relist));
    }

    // Rename on a template's card (issue #144): Rename and Delete only inside Grimoire's folders for the user's files
    // (and in Files, not the picker); each name rule refused with its words and nothing renamed, a name taken refused
    // (nothing replaced), an empty name nothing, a good name renamed in place; the card's check comes first.
    #[test]
    fn rename_on_a_card_keeps_the_rules_and_never_replaces() {
        let (base, _g) = storage("rename");
        let t = format!("{base}/grimoire/templates");
        std::fs::create_dir_all(format!("{t}/Sub")).unwrap();
        std::fs::create_dir_all(format!("{base}/Downloads")).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/import/done")).unwrap();
        std::fs::write(format!("{t}/Grid.png"), b"grid").unwrap();
        std::fs::write(format!("{t}/Lines.png"), b"lines").unwrap();
        std::fs::write(format!("{base}/Downloads/a.pdf"), b"%PDF-1.4\n").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        // read-only places and Grimoire's own folders themselves: no Rename, no Delete
        assert!(b.go(sp("Downloads")));
        assert_eq!(card_of(&mut b, 0).1, ["Import as notebook", "Use as template", "Cancel"]);
        assert!(b.go(sp("grimoire/import")));
        assert_eq!(card_named(&mut b, "done").1, ["Open", "Set as home", "Cancel"]);
        assert!(b.go(sp("grimoire")));
        assert_eq!(card_named(&mut b, "import").1, ["Open", "Set as home", "Cancel"]);
        // a template's card (a picture's: its copy into photos first, #146), and a folder's in templates
        assert!(b.go(sp("grimoire/templates")));
        assert_eq!(card_named(&mut b, "Sub").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        assert_eq!(card_named(&mut b, "Grid.png").1, ["Use as photo", "Rename", "Delete", "Select", "Cancel"]);
        assert_eq!(b.rename_begin(), Ok(b"Grid.png".to_vec()));
        assert_eq!(b.rename_to(b"Grid.png"), Ok(None), "Done with nothing typed renames nothing");
        for (bad, says) in [
            (&b"Gr:id.png"[..], "Name can't contain :"),
            (b"Grid/2.png", "Name can't contain /"),
            (b"Gr\x01id.png", "Name can't contain U+0001"),
            (b" Grid.png", "Name can't start or end with a space."),
            (b"Grid.png ", "Name can't start or end with a space."),
            (b".Grid.png", "Name can't start or end with a dot."),
            (b"Grid.png.", "Name can't start or end with a dot."),
            (b"Grid.jpg", "Keep the extension .png."),
            (b"Grid", "Keep the extension .png."),
        ] {
            assert_eq!(b.rename_to(bad), Err((says.to_string(), Then::Keyboard)), "{}", String::from_utf8_lossy(bad));
        }
        let long = [vec![b'x'; 252], b".png".to_vec()].concat();
        assert_eq!(b.rename_to(&long), Err(("Name too long.".to_string(), Then::Keyboard)));
        assert_eq!(b.rename_to(b"Lines.png"), Err(("That name is taken.".to_string(), Then::Keyboard)));
        assert_eq!(std::fs::read(format!("{t}/Lines.png")).unwrap(), b"lines", "nothing replaced");
        assert_eq!(b.rename_to(b"Grid 2.PNG"), Ok(Some(sp("grimoire/templates/Grid 2.PNG"))));
        assert_eq!(std::fs::read(format!("{t}/Grid 2.PNG")).unwrap(), b"grid");
        assert!(!std::path::Path::new(&format!("{t}/Grid.png")).exists());
        // a card on a file changed since it was listed: nothing, and the folder is read again
        b.relist(now_ms());
        b.open_card(row_of(&b, "Lines.png"));
        std::fs::write(format!("{t}/Lines.png"), b"lines, longer now").unwrap();
        assert_eq!(b.rename_begin(), Err(("File changed. Try again.".to_string(), Then::Relist)));
        // the picker (pick mode) offers no Rename or Delete, even in Grimoire's import
        std::fs::write(format!("{base}/grimoire/import/Book.pdf"), b"%PDF-1.4\n").unwrap();
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), FilesPrefs { card: true, ..Default::default() }));
        assert!(p.go(sp("grimoire/import")));
        assert_eq!(card_named(&mut p, "Book.pdf").1, ["Import as notebook", "Cancel"]);
    }

    // The font in use (issue #144). Settings names Classic's own font, and its Bold file, by their paths under
    // grimoire/fonts. Delete of such a file, or of the folder that holds one, is refused ("Font in use.") before its
    // question and at the question's Delete, and nothing is moved; another font is deleted as any file. Rename
    // takes the names along: the font's own file, its Bold file, and the folder they are in each leave
    // `fonts_named` with the new path, and say what was renamed for the host. A new name that would make a path
    // Settings cannot keep is refused before anything is renamed.
    #[test]
    fn the_font_in_use_is_not_deleted_and_a_rename_takes_its_setting_along() {
        let (base, _g) = storage("fontinuse");
        let f = format!("{base}/grimoire/fonts");
        std::fs::create_dir_all(format!("{f}/Fam")).unwrap();
        for n in ["Mine.ttf", "Mine-Bold.ttf", "Other.ttf", "Fam/In.ttf", "Fam/In-Bold.ttf"] {
            std::fs::write(format!("{f}/{n}"), format!("the bytes of {n}")).unwrap();
        }
        let names = |d: &str| {
            let mut v: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        b.fonts_named = ["Mine.ttf".to_string(), "Mine-Bold.ttf".to_string()];
        assert!(b.go(sp("grimoire/fonts")));
        let in_use = Err(("Font in use.".to_string(), Then::Nothing));
        for name in ["Mine.ttf", "Mine-Bold.ttf"] {
            b.open_card(row_of(&b, name));
            assert_eq!(b.delete_ask(), in_use, "{name}: refused before its question");
            assert!(b.card.as_ref().is_some_and(|c| !c.confirm));
            assert_eq!(b.trash_card(), Err(("Font in use.".to_string(), Then::Nothing)), "{name}: and at the question's Delete");
        }
        assert_eq!(names(&f), ["Fam", "Mine-Bold.ttf", "Mine.ttf", "Other.ttf"], "nothing moved");
        assert!(names(&format!("{base}/grimoire/trash")).is_empty());
        // a font Settings does not name goes as any file
        b.open_card(row_of(&b, "Other.ttf"));
        assert!(b.delete_ask().is_ok() && b.trash_card().is_ok());
        // rename: the font's own file, then its Bold file
        b.open_card(row_of(&b, "Mine.ttf"));
        assert_eq!(b.rename_begin(), Ok(b"Mine.ttf".to_vec()));
        assert!(b.rename_to(b"Yours.ttf").is_ok());
        assert_eq!(b.fonts_named, ["Yours.ttf", "Mine-Bold.ttf"]);
        assert_eq!(b.font_renamed.take(), Some(("Mine.ttf".to_string(), "Yours.ttf".to_string())));
        b.open_card(row_of(&b, "Mine-Bold.ttf"));
        assert_eq!(b.rename_begin(), Ok(b"Mine-Bold.ttf".to_vec()));
        assert!(b.rename_to(b"Yours-Bold.ttf").is_ok());
        assert_eq!(b.fonts_named, ["Yours.ttf", "Yours-Bold.ttf"]);
        assert_eq!(b.font_renamed.take(), Some(("Mine-Bold.ttf".to_string(), "Yours-Bold.ttf".to_string())));
        // under its new name it is still the font in use
        b.open_card(row_of(&b, "Yours.ttf"));
        assert_eq!(b.delete_ask(), in_use);
        // a font in a folder: the folder that holds it is not deleted, and renamed it takes both names along
        b.fonts_named = ["Fam/In.ttf".to_string(), "Fam/In-Bold.ttf".to_string()];
        b.open_card(row_of(&b, "Fam"));
        assert_eq!(b.delete_ask(), in_use, "the folder holds the font in use");
        assert_eq!(b.rename_begin(), Ok(b"Fam".to_vec()));
        let long = "F".repeat(95);
        assert!(b.rename_to(b"Family").is_ok());
        assert_eq!(b.fonts_named, ["Family/In.ttf", "Family/In-Bold.ttf"]);
        assert_eq!(b.font_renamed.take(), Some(("Fam".to_string(), "Family".to_string())));
        assert!(b.go(sp("grimoire/fonts/Family")));
        b.open_card(row_of(&b, "In.ttf"));
        assert_eq!(b.rename_begin(), Ok(b"In.ttf".to_vec()));
        assert!(b.rename_to(b"Inner.ttf").is_ok());
        assert_eq!(b.fonts_named, ["Family/Inner.ttf", "Family/In-Bold.ttf"]);
        assert_eq!(b.font_renamed.take(), Some(("Family/In.ttf".to_string(), "Family/Inner.ttf".to_string())));
        // a path Settings cannot keep (over 200 bytes): refused, the keyboard kept, nothing renamed
        assert!(b.go(sp("grimoire/fonts")));
        let deep = format!("{}.ttf", "D".repeat(120));
        std::fs::write(format!("{f}/Family/{deep}"), b"a font of a long name").unwrap();
        b.fonts_named = [format!("Family/{deep}"), String::new()];
        b.open_card(row_of(&b, "Family"));
        assert_eq!(b.rename_begin(), Ok(b"Family".to_vec()));
        assert_eq!(b.rename_to(long.as_bytes()), Err(("Name too long.".to_string(), Then::Keyboard)));
        assert_eq!(names(&f), ["Family", "Yours-Bold.ttf", "Yours.ttf"]);
        assert!(b.font_renamed.is_none());
        // a file elsewhere of a font's name is no font in use
        std::fs::create_dir_all(format!("{base}/grimoire/templates")).unwrap();
        std::fs::write(format!("{base}/grimoire/templates/Yours.ttf"), b"not in fonts").unwrap();
        b.fonts_named = ["Yours.ttf".to_string(), String::new()];
        b.prefs.show = 1;
        assert!(b.go(sp("grimoire/templates")));
        b.open_card(row_of(&b, "Yours.ttf"));
        assert_eq!(b.delete_ask(), Ok(()));
    }

    // The trash folder removed whole over USB (the way the trash is cleaned) is made again as Files opens (issue
    // #144): Delete works, where it said "Couldn't move to trash." until Grimoire started again. A link standing at
    // its name is left as it is, and nothing is moved through it.
    #[test]
    fn a_trash_removed_over_usb_is_made_again_as_files_opens() {
        let (base, _g) = storage("notrash");
        let (ph, trash) = (format!("{base}/grimoire/photos"), format!("{base}/grimoire/trash"));
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), b"a photo").unwrap();
        std::fs::write(format!("{ph}/hill.jpg"), b"a hill").unwrap();
        let _ = std::fs::remove_dir_all(&trash);
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(std::path::Path::new(&trash).is_dir());
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "beach.jpg"));
        assert!(b.delete_ask().is_ok());
        assert_eq!(b.trash_card(), Ok("Moved to grimoire/trash".to_string()));
        // a link at its name: not followed, not replaced, and Delete is refused
        let elsewhere = format!("{base}/elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::remove_dir_all(&trash).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &trash).unwrap();
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(std::fs::symlink_metadata(&trash).unwrap().file_type().is_symlink());
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "hill.jpg"));
        assert!(b.delete_ask().is_ok());
        assert_eq!(b.trash_card(), Err(("Couldn't move to trash.".to_string(), Then::Relist)));
        assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none() && std::path::Path::new(&format!("{ph}/hill.jpg")).exists());
        std::fs::remove_file(&trash).unwrap();
    }

    // An empty trash says no size (issue #144): the root's Trash row shows its path alone once the walk is through
    // (a size label rounds 0 up to "1 KB", which read as something left after the trash was cleaned over USB), and
    // an entry of no bytes shows no size; with something in it, the size is there.
    #[test]
    fn an_empty_trash_says_no_size() {
        let (base, _g) = storage("emptytrash");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/trash")).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), vec![b'b'; 3000]).unwrap();
        i18n_set("en");
        // (the screen's measures, so that the root's rows are all on its first screen)
        let mut a = screen_app();
        canvas_free(&mut a.screen);
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        let trash = row_of(&b, "Trash");
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.rows[trash].size, Some(0), "the walk is through");
        assert_eq!(b.row_sub(&b.rows[trash]), "grimoire/trash");
        // a page's empty file in it: still nothing to say, on the root's row and on its own
        std::fs::write(format!("{base}/grimoire/trash/20261101-000000-0001-p3-1790000500"), b"").unwrap();
        b.sizes_again();
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.rows[0].size, Some(0));
        let mut day = String::new();
        format_date_short(1790000500, &mut day, 64);
        assert_eq!(b.row_sub(&b.rows[0]), day, "its date alone");
        // with a photo in it, the size shows
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "beach.jpg"));
        assert!(b.delete_ask().is_ok() && b.trash_card().is_ok());
        b.show_root();
        let trash = row_of(&b, "Trash");
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.row_sub(&b.rows[trash]), "grimoire/trash, 3 KB");
    }

    // No freeze after a write (issue #144): a rename, a delete and a restore change their one row from the listing
    // Files holds, as Sort and Show remake the rows, and the folder is not read again (reading and stat-ing a folder
    // of thousands at one go held the UI). So no folder is begun to be read by the three acts, a file put there
    // behind Files' back is not listed by them, the renamed row sits where its new name belongs (by name, and by
    // size once sorted so), the rows keep what they had read, and the screen stays where it was.
    #[test]
    fn a_write_changes_its_row_without_reading_the_folder_again() {
        let (base, _g) = storage("inplace");
        let t = format!("{base}/grimoire/templates");
        std::fs::create_dir_all(format!("{t}/Sub")).unwrap();
        for (n, size) in [("Grid.png", 1000), ("Lines.png", 3000), ("Zeta.png", 2000)] {
            std::fs::write(format!("{t}/{n}"), vec![b'x'; size]).unwrap();
        }
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/templates")));
        assert_eq!(row_names(&b), ["Sub", "Grid.png", "Lines.png", "Zeta.png"]);
        let reads = FOLDER_READS.with(|n| n.get());
        std::fs::write(format!("{t}/Behind.png"), b"put there over USB, after the listing").unwrap();
        let zeta = row_of(&b, "Zeta.png");
        b.rows[zeta].detail = Some("read before".to_string());
        // rename: the row moves to where its name belongs
        b.open_card(row_of(&b, "Grid.png"));
        assert_eq!(b.rename_begin(), Ok(b"Grid.png".to_vec()));
        assert_eq!(b.rename_to(b"Omega.png"), Ok(Some(sp("grimoire/templates/Omega.png"))));
        assert_eq!(row_names(&b), ["Sub", "Lines.png", "Omega.png", "Zeta.png"]);
        assert!(b.card.is_none() && b.ready && b.next.is_none());
        assert_eq!(b.rows[row_of(&b, "Omega.png")].path, sp("grimoire/templates/Omega.png"));
        assert_eq!(b.rows[row_of(&b, "Zeta.png")].detail.as_deref(), Some("read before"), "the other rows keep what they read");
        // its card acts on the renamed file
        b.open_card(row_of(&b, "Omega.png"));
        assert!(b.unchanged(&b.card.clone().unwrap()));
        // delete: the row goes
        assert_eq!(b.delete_ask(), Ok(()));
        assert!(b.trash_card().is_ok());
        assert_eq!(row_names(&b), ["Sub", "Lines.png", "Zeta.png"]);
        // sorted by size, a rename keeps that order (every row had its stat: the new order is there at once)
        b.prefs.sort = 2;
        b.rebuild();
        b.list_now();
        assert_eq!(row_names(&b), ["Sub", "Lines.png", "Zeta.png"]);
        b.open_card(row_of(&b, "Zeta.png"));
        assert_eq!(b.rename_begin(), Ok(b"Zeta.png".to_vec()));
        assert!(b.rename_to(b"Alpha.png").is_ok());
        assert_eq!(row_names(&b), ["Sub", "Lines.png", "Alpha.png"]);
        assert!(b.next.is_none(), "no order is left being made");
        // Show remakes the rows from the same listing: the deleted file does not come back, the new names stay
        b.prefs.sort = 0;
        b.prefs.show = 1;
        b.rebuild();
        assert_eq!(row_names(&b), ["Sub", "Alpha.png", "Lines.png"]);
        assert_eq!(FOLDER_READS.with(|n| n.get()), reads, "no folder was read again");
        // the screen stays where it was (a second screen of rows)
        b.per_last = 2;
        b.screen = 1;
        b.open_card(row_of(&b, "Lines.png"));
        assert_eq!(b.rename_begin(), Ok(b"Lines.png".to_vec()));
        assert!(b.rename_to(b"Lines2.png").is_ok());
        assert_eq!(b.screen, 1);
        // the Trash place: Restore takes its row away, the others keep their names and sizes
        std::fs::write(format!("{t}/Extra.png"), vec![b'e'; 500]).unwrap();
        b.relist(now_ms());
        b.open_card(row_of(&b, "Extra.png"));
        assert!(b.delete_ask().is_ok() && b.trash_card().is_ok());
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        // (both went within one second: their order in the trash is by their names there, which end in random digits)
        let labels = |b: &Browser| {
            let mut v = b.rows.iter().map(|r| (b.row_label(r), r.size)).collect::<Vec<_>>();
            v.sort();
            v
        };
        assert_eq!(labels(&b), [("Extra.png".to_string(), Some(500)), ("Omega.png".to_string(), Some(1000))]);
        let reads = FOLDER_READS.with(|n| n.get());
        let extra = b.rows.iter().position(|r| b.row_label(r) == "Extra.png").unwrap();
        b.open_card(extra);
        assert_eq!(b.restore_card(), Ok((Some("Restored to grimoire/templates.".to_string()), None)));
        assert_eq!(labels(&b), [("Omega.png".to_string(), Some(1000))], "its name and size were not read again");
        assert_eq!(FOLDER_READS.with(|n| n.get()), reads, "the trash was not listed again");
        // an act the listing cannot follow reads the folder again, in slices: never at one go
        assert!(!b.entry_changed(b"no such entry", None));
        b.reread();
        assert_eq!(FOLDER_READS.with(|n| n.get()), reads + 1);
        // and when the folder shown is itself gone, the nearest one above that opens is shown
        assert!(b.go(sp("grimoire/templates/Sub")));
        std::fs::remove_dir(format!("{t}/Sub")).unwrap();
        b.reread();
        assert_eq!(b.at, Some(sp("grimoire/templates")));
        assert!(b.toast.is_none());
    }

    // Rename never changes a name nobody typed (issue #144). A name the keyboard cannot show as it is is not offered
    // to it, and the toast says why: a control character (which the keyboard leaves out of its text: before, Done
    // then renamed the file to the name without it), or 96 bytes and more (its end would be cut away). Done with the
    // name as it was renames nothing and checks nothing, even on a file changed since. A name the rules allow and
    // Grimoire's folders do not says which (an ending the Kindle's reader keeps, a name Grimoire keeps) and keeps the
    // keyboard up; a folder's name taken says so in words that fit a folder.
    #[test]
    fn rename_never_changes_a_name_nobody_typed() {
        let (base, _g) = storage("renameshown");
        let t = format!("{base}/grimoire/templates");
        std::fs::create_dir_all(format!("{t}/Sub")).unwrap();
        std::fs::create_dir_all(format!("{t}/Other")).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/import/Work")).unwrap();
        let (long, fits) = (format!("{}.png", "L".repeat(92)), format!("{}.png", "F".repeat(91)));
        for n in ["a\tb.png", "c\u{85}d.png", "Grid.png", long.as_str(), fits.as_str()] {
            std::fs::write(format!("{t}/{n}"), b"a picture").unwrap();
        }
        let names = |d: &str| {
            let mut v: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        let before = names(&t);
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/templates")));
        for (name, says) in [("a\tb.png", "Name can't contain U+0009"), ("c\u{85}d.png", "Name can't contain U+0085"), (long.as_str(), "Name too long.")] {
            b.open_card(row_of(&b, name));
            assert_eq!(b.rename_begin(), Err((says.to_string(), Then::Nothing)), "{name:?}");
            assert!(b.renaming.is_none());
        }
        b.open_card(row_of(&b, &fits));
        assert_eq!(b.rename_begin(), Ok(fits.clone().into_bytes()), "95 bytes: the keyboard holds it whole");
        // nothing typed: nothing renamed, nothing checked (the file changed since its card opened)
        b.open_card(row_of(&b, "Grid.png"));
        assert_eq!(b.rename_begin(), Ok(b"Grid.png".to_vec()));
        std::fs::write(format!("{t}/Grid.png"), b"a picture, longer now").unwrap();
        assert_eq!(b.rename_to(b"Grid.png"), Ok(None));
        assert_eq!(b.rename_to(b"Grid2.png"), Err(("File changed. Try again.".to_string(), Then::Relist)));
        // the allow-list's refusals say which rule, and keep the keyboard
        b.relist(now_ms());
        b.open_card(row_of(&b, "Sub"));
        assert_eq!(b.rename_begin(), Ok(b"Sub".to_vec()));
        assert_eq!(b.rename_to(b"Sub.sdr"), Err(("Name can't contain .sdr".to_string(), Then::Keyboard)));
        assert_eq!(b.rename_to(b"Sub.SDR"), Err(("Name can't contain .sdr".to_string(), Then::Keyboard)));
        assert_eq!(b.rename_to(b"Other"), Err(("That name is taken.".to_string(), Then::Keyboard)));
        assert!(b.go(sp("grimoire/import")));
        b.open_card(row_of(&b, "Work"));
        assert_eq!(b.rename_begin(), Ok(b"Work".to_vec()));
        assert_eq!(b.rename_to(b"done"), Err(("That name is taken.".to_string(), Then::Keyboard)));
        assert_eq!(b.rename_to(b"Done"), Err(("That name is taken.".to_string(), Then::Keyboard)));
        assert_eq!(names(&t), before, "nothing was renamed");
        assert_eq!(names(&format!("{base}/grimoire/import")), ["Work"]);
    }

    // Delete asks first (issue #144): the card's Delete moves nothing; the card becomes the Library's question for a
    // notebook (`Delete "name"?`, "Delete (moves it to grimoire/trash)", "Keep it"), drawn as the Library's sheet, and
    // only its Delete moves the item. Keep it, a tap outside and Back leave the file where it was. A file changed
    // since its card opened is refused before anything is asked.
    #[test]
    fn delete_asks_first_and_only_its_delete_moves_the_item() {
        let (base, _g) = storage("deleteasks");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), vec![b'b'; 3000]).unwrap();
        std::fs::write(format!("{ph}/hill.jpg"), vec![b'h'; 100]).unwrap();
        i18n_set("en");
        let mut a = screen_app();
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        // (a photo's card: its copy into templates first, #146)
        assert_eq!(card_named(&mut b, "beach.jpg").1, ["Use as template", "Rename", "Delete", "Select", "Cancel"]);
        b.draw(&mut a);
        assert!(b.point("card.trash").is_some() && b.point("card.delete").is_none());
        let card_rect = b.card_rect();
        assert_eq!(b.delete_ask(), Ok(()));
        assert!(std::path::Path::new(&format!("{ph}/beach.jpg")).exists(), "asked: nothing moved yet");
        let c = b.card.clone().expect("the question");
        let (title, rows) = b.card_lines(&c);
        assert_eq!(title, "Delete \"beach.jpg\"?");
        assert_eq!(rows.iter().map(|r| r.3.as_str()).collect::<Vec<_>>(), ["Delete (moves it to grimoire/trash)", "Keep it"]);
        let mut out = String::new();
        assert!(b.probe(2480, "card", &mut out) && out == "delete", "{out}");
        b.draw(&mut a);
        assert!(b.point("card.delete").is_some() && b.point("card.cancel").is_some() && b.point("card.trash").is_none());
        assert!(b.card_rect().w > card_rect.w, "a sheet as the Library's, wider than a row's card");
        // Keep it (the card closed): the photo stays
        b.card = None;
        assert!(std::path::Path::new(&format!("{ph}/beach.jpg")).exists());
        // asked again, and its Delete: into the trash
        b.open_card(row_of(&b, "beach.jpg"));
        assert_eq!(b.delete_ask(), Ok(()));
        assert_eq!(b.trash_card(), Ok("Moved to grimoire/trash".to_string()));
        assert!(!std::path::Path::new(&format!("{ph}/beach.jpg")).exists());
        // a file changed since its card opened: refused before the question
        b.relist(now_ms());
        b.open_card(row_of(&b, "hill.jpg"));
        std::fs::write(format!("{ph}/hill.jpg"), b"another hill, longer").unwrap();
        assert_eq!(b.delete_ask(), Err(("File changed. Try again.".to_string(), Then::Relist)));
        assert!(b.card.as_ref().is_some_and(|c| !c.confirm));
        // a name too long for a sheet's title is cut, the question mark kept
        let long = Browser::delete_title(&"m".repeat(200), 1500);
        assert!(long.starts_with("Delete \"mmm") && long.ends_with("...\"?") && font_measure(FontFace::Bold, ui_title_size(), &long) <= 1500, "{long}");
        canvas_free(&mut a.screen);
    }

    // Delete on a photo's card, then Restore on its entry in the Trash place (issue #144): the photo goes to the trash
    // with its record ("Moved to grimoire/trash"), the Trash place lists it by its own name with a card that offers
    // Restore alone, and Restore puts it back ("Restored to grimoire/photos."), with " 2" when the name was taken
    // meanwhile. A page in the trash has no card.
    #[test]
    fn delete_then_restore_from_the_trash_place() {
        let (base, _g) = storage("trashrestore");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/trash")).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), vec![b'b'; 3000]).unwrap();
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Gamma", "", PAPER_BLANK, &mut nb), 0);
        std::fs::write(format!("{base}/grimoire/trash/{}-p3-1790000500", nb.id.as_str()), b"").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "beach.jpg"));
        assert_eq!(b.trash_card(), Ok("Moved to grimoire/trash".to_string()));
        assert!(!std::path::Path::new(&format!("{ph}/beach.jpg")).exists());
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        let labels: Vec<String> = b.rows.iter().map(|r| b.row_label(r)).collect();
        assert_eq!(labels, ["beach.jpg", "Gamma"]);
        assert!(b.has_card(0) && !b.has_card(1), "a page has no card");
        let (d, rows) = card_of(&mut b, 0);
        assert!(d.starts_with("beach.jpg, 3 KB, "), "its size is the photo's, not its record's: {d}");
        assert_eq!(rows, ["Restore", "Select", "Cancel"]);
        assert_eq!(b.restore_card(), Ok((Some("Restored to grimoire/photos.".to_string()), None)));
        assert_eq!(std::fs::read(format!("{ph}/beach.jpg")).unwrap().len(), 3000);
        // again, with a photo of that name come in meanwhile: " 2"
        b.relist(now_ms());
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "beach.jpg"));
        assert!(b.trash_card().is_ok());
        std::fs::write(format!("{ph}/beach.jpg"), b"another").unwrap();
        assert!(b.go(sp("grimoire/trash")));
        b.open_card(0);
        assert_eq!(b.restore_card(), Ok((Some("Restored to grimoire/photos.".to_string()), None)));
        assert_eq!(std::fs::read(format!("{ph}/beach 2.jpg")).unwrap().len(), 3000);
        assert_eq!(std::fs::read(format!("{ph}/beach.jpg")).unwrap(), b"another");
    }

    // A notebook the Library deleted (store_delete's name, `<id>-<time>`) comes back through Files' Restore (issue
    // #144): its card offers Restore, and the host is told the id (it reads the Library again); its name taken in its
    // Library folder meanwhile, it comes back as " 2" there, and keeps its place in the Library's order.
    #[test]
    fn a_notebook_the_library_deleted_comes_back() {
        let (base, _g) = storage("nbrestore");
        std::fs::create_dir_all(format!("{base}/grimoire/trash")).unwrap();
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Alpha", "School", PAPER_BLANK, &mut nb), 0);
        let id = nb.id.as_str().to_string();
        let modified = nb.modified;
        assert_eq!(store_delete(&id), 0);
        let mut again = NotebookInfo::default();
        assert_eq!(store_create("alpha", "School", PAPER_BLANK, &mut again), 0);
        // (a page of it, deleted earlier: listed by its notebook's name once that is in the Library again)
        let page = format!("{id}-p3-1700000000");
        std::fs::write(format!("{base}/grimoire/trash/{page}"), b"").unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.row_label(&b.rows[0]), "Alpha");
        assert_eq!(b.row_label(&b.rows[1]), page, "its notebook is not in the Library: the entry's own name");
        assert_eq!(card_of(&mut b, 0).1, ["Restore", "Select", "Cancel"]);
        assert_eq!(b.restore_card(), Ok((Some("Restored to School.".to_string()), Some(id.clone()))));
        for _ in 0..8 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.rows.iter().map(|r| b.row_label(r)).collect::<Vec<_>>(), ["Alpha 2"], "the page by its notebook's name now");
        let mut all = Vec::new();
        store_list(&mut all);
        let back = all.iter().find(|n| n.id.as_str() == id).expect("in the Library again");
        assert_eq!((back.name.as_str(), back.folder.as_str(), back.modified), ("Alpha 2", "School", modified));
    }

    // A restored notebook the store could not finish (issue #144): one whose notebook.ini does not read is back in
    // notebooks/ and the Library does not list it, so no toast names a folder for it (it said "Restored to
    // Notebooks." whatever its folder had been); one whose " 2" name could not be written is back under its own name,
    // and the toast names its own folder. The Library is read once for it, by the store.
    #[test]
    fn a_restore_the_store_could_not_finish_says_what_is_true() {
        let (base, _g) = storage("nbhalf");
        let trash = format!("{base}/grimoire/trash");
        let mut made = |name: &str| {
            let mut nb = NotebookInfo::default();
            assert_eq!(store_create(name, "School", PAPER_BLANK, &mut nb), 0);
            nb.id.as_str().to_string()
        };
        let (broken, twin) = (made("Broken"), made("Twin"));
        assert_eq!(store_delete(&broken), 0);
        assert_eq!(store_delete(&twin), 0);
        let again = made("Twin");
        let entry = |id: &str| std::fs::read_dir(&trash).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.starts_with(id)).unwrap();
        std::fs::remove_file(format!("{trash}/{}/notebook.ini", entry(&broken))).unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/trash")));
        b.open_card(row_of(&b, &entry(&broken)));
        assert_eq!(b.restore_card(), Ok((None, Some(broken.clone()))), "no folder is claimed for it");
        assert!(std::path::Path::new(&format!("{base}/grimoire/notebooks/{broken}")).is_dir(), "it is back in notebooks/ all the same");
        assert_eq!(b.books.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), [again.as_str()]);
        // the " 2" cannot be written (the store's next write fails): back under its own name, in its own folder
        b.open_card(row_of(&b, &entry(&twin)));
        crate::util::FAIL_WRITE_AT.with(|n| n.set(1));
        let r = b.restore_card();
        crate::util::FAIL_WRITE_AT.with(|n| n.set(0));
        assert_eq!(r, Ok((Some("Restored to School.".to_string()), Some(twin.clone()))));
        let twins: Vec<(&str, &str)> = b.books.iter().filter(|n| n.name.as_str() == "Twin").map(|n| (n.name.as_str(), n.folder.as_str())).collect();
        assert_eq!(twins, [("Twin", "School"), ("Twin", "School")], "the browser's list is the store's, read once");
    }

    // A finger's tap at (x, y): its down, come down at `k` by the kernel's time (0: nobody says, as on the runner) and
    // read at `t`, and its lift, through the browser's contacts.
    fn tap_at(b: &mut Browser, a: &mut App, (x, y): (f32, f32), t: u32, k: u32) -> BrowserResult {
        let ev = |type_| InEvent { type_, x, y, t_ms: t, k_ms: k, ..Default::default() };
        b.pointer(a, 0, &ev(InType::TouchDown), true);
        b.pointer(a, 2, &ev(InType::TouchUp), true)
    }

    // A row shows no pressed look at its touch where the host turns the rows with a finger's swipe (the Library's
    // Files, 2.4, issue #469), for the pen as for a finger: nothing is drawn at the down or at a lift away from it, and
    // a folder's row tapped opens it all the same. A row's "..." keeps its look, and so does every row of the picture
    // pick over a notebook's page, where no swipe turns them.
    #[test]
    fn a_row_is_quiet_at_its_touch_where_a_swipe_can_start() {
        let (base, _g) = storage("quietrow");
        put_files(&format!("{base}/documents/Q"), &[("a.pdf", 1000), ("b.pdf", 2000)]);
        put_files(&format!("{base}/documents/Q/Sub"), &[("x.pdf", 10)]);
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents/Q")));
        b.draw(&mut a);
        let rest = a.screen.px.clone();
        let ev = |type_, (x, y): (f32, f32)| InEvent { type_, x, y, t_ms: now_ms(), ..Default::default() };
        let away = (930.0, 60.0);
        // a contact on `at` lifted away from it, the host swiping or not: whether its down showed a look, and that the
        // lift left the screen as it was
        let pressed_away = |b: &mut Browser, a: &mut App, at, (down, mv, up), swipes| -> bool {
            assert_eq!(b.pointer(a, 0, &ev(down, at), swipes), BrowserResult::None);
            let looked = a.screen.px != rest;
            b.pointer(a, 1, &ev(mv, away), swipes);
            assert_eq!(b.pointer(a, 2, &ev(up, away), swipes), BrowserResult::None);
            assert!(a.screen.px == rest, "the lift leaves the screen as it was");
            looked
        };
        let finger = (InType::TouchDown, InType::TouchMove, InType::TouchUp);
        let pen = (InType::PenDown, InType::PenMove, InType::PenUp);
        let row = b.point("item.a.pdf").expect("a.pdf's row");
        let more = b.point("more.2").expect("a row's \"...\"");
        assert!(!pressed_away(&mut b, &mut a, row, finger, true), "a finger's touch on a row: no look");
        assert!(!pressed_away(&mut b, &mut a, row, pen, true), "the pen's: none either");
        assert!(pressed_away(&mut b, &mut a, more, finger, true), "a row's \"...\" keeps its look");
        assert!(pressed_away(&mut b, &mut a, row, finger, false), "no swipe there: the row's look");
        // a folder's row tapped, quiet at its touch, opens it
        let sub = b.point("item.Sub").expect("Sub's row");
        b.pointer(&mut a, 0, &ev(InType::TouchDown, sub), true);
        assert!(a.screen.px == rest);
        b.pointer(&mut a, 2, &ev(InType::TouchUp, sub), true);
        assert_eq!(b.at, Some(sp("documents/Q/Sub")), "tapped open");
    }

    // Delete's question must be seen before it is answered (issue #144: the second of two taps at one place on the
    // card's Delete had moved the item with the question never seen). The tap on the card's Delete opens the question
    // and moves nothing. Until the question's frame has gone to the panel no contact answers it, wherever it lands:
    // where the first tap was, on its Delete, on Keep it, outside the sheet. Nor does one that came down sooner than
    // PEN_REOPEN_MS after the frame, by the kernel's time of the contact where it says (a contact read late came down
    // when the kernel saw it). The question stays up and the item where it was. A tap after that answers as before:
    // Keep it and a tap outside close it, its Delete moves the item. On a folder's card (Open and Import above its
    // Delete), a picture's (its copies above its Rename, #146: both in a folder of photos, one in templates) and a
    // font's (Rename, Delete and Cancel alone), each on a first row; and the question's Delete is not where the first
    // tap was.
    #[test]
    fn the_delete_question_is_answered_only_once_it_has_been_shown() {
        let (base, _g) = storage("deleteseen");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(format!("{ph}/Atlas")).unwrap();
        std::fs::write(format!("{ph}/Atlas/p1.png"), b"p").unwrap();
        for (d, n) in [("templates", "Grid.png"), ("fonts", "Plain.ttf")] {
            std::fs::create_dir_all(format!("{base}/grimoire/{d}")).unwrap();
            std::fs::write(format!("{base}/grimoire/{d}/{n}"), b"x").unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let there = |p: &str| std::path::Path::new(p).exists();
        let up = |b: &Browser| b.card.as_ref().is_some_and(|c| c.confirm);
        for (folder, name, rows) in [
            ("grimoire/photos", "Atlas", &["Open", "Import 1 picture as notebook", "Set as home", "Rename", "Delete", "Select", "Cancel"][..]),
            ("grimoire/photos/Atlas", "p1.png", &["Use as template", "Use as photo", "Rename", "Delete", "Select", "Cancel"][..]),
            ("grimoire/templates", "Grid.png", &["Use as photo", "Rename", "Delete", "Select", "Cancel"][..]),
            ("grimoire/fonts", "Plain.ttf", &["Rename", "Delete", "Select", "Cancel"][..]),
        ] {
            let item = format!("{base}/{folder}/{name}");
            let mut b = Browser::default();
            assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
            assert!(b.go(sp(folder)));
            assert_eq!(row_of(&b, name), 0, "a first row");
            b.draw(&mut a);
            b.open_card(0);
            b.draw(&mut a);
            assert_eq!(b.card_lines(&b.card.clone().unwrap()).1.iter().map(|r| r.3.as_str()).collect::<Vec<_>>(), rows);
            let first = b.point("card.trash").expect("the card's Delete");
            let row = b.card.as_ref().unwrap().hits.h.iter().find(|h| h.id == B_CARD_TRASH).unwrap().r;
            assert_eq!(b.point("card.opener"), None, "no question yet");
            let t0 = now_ms();
            tap_at(&mut b, &mut a, first, t0, 0);
            assert!(up(&b) && there(&item), "{name}: the first tap asks");
            assert_eq!(a.asked, Asked::Drawn, "drawn, and not on the panel yet");
            assert_eq!((b.card.as_ref().unwrap().opener, b.point("card.opener")), (row, Some(first)));
            let (yes, keep, outside) = (b.point("card.delete").unwrap(), b.point("card.cancel").unwrap(), (930.0, 60.0));
            let yes_row = b.card.as_ref().unwrap().hits.h.iter().find(|h| h.id == B_DELETE_YES).unwrap().r;
            assert!(!rect_contains(yes_row, first.0 as i32, first.1 as i32), "{name}: its Delete is not where the first tap was");
            // before its frame went out: nothing, whenever the contact says it came down
            for at in [first, yes, keep, outside] {
                for t in [t0, t0.wrapping_add(60_000)] {
                    assert_eq!(tap_at(&mut b, &mut a, at, t, 0), BrowserResult::None);
                    assert!(up(&b) && there(&item) && !b.swallow, "{name}: a tap at {at:?} before the question was shown");
                }
            }
            // the frame goes to the panel
            app_flush(&mut a);
            let Asked::Shown(shown) = a.asked else { panic!("the flush presents it: {:?}", a.asked) };
            let soon = shown.wrapping_add(PEN_REOPEN_MS - 1);
            let seen = shown.wrapping_add(PEN_REOPEN_MS);
            for at in [first, yes, keep, outside] {
                // too soon after it; and read late, having come down before the frame by the kernel's time
                for (t, k) in [(shown, 0), (soon, 0), (shown.wrapping_add(9_000), shown.wrapping_sub(5)), (shown.wrapping_add(9_000), soon)] {
                    assert_eq!(tap_at(&mut b, &mut a, at, t, k), BrowserResult::None);
                    assert!(up(&b) && there(&item) && !b.swallow, "{name}: a tap at {at:?}, {t} (kernel {k}), shown at {shown}");
                }
            }
            assert_eq!(a.asked, Asked::Shown(shown), "drawn again where it was, it is not asked anew");
            // seen: a tap outside closes it, Keep it too, and nothing moved
            tap_at(&mut b, &mut a, outside, seen, 0);
            assert!(b.card.is_none() && there(&item), "{name}: a tap outside, once shown");
            b.open_card(0);
            b.draw(&mut a);
            tap_at(&mut b, &mut a, first, seen, 0);
            assert!(up(&b) && a.asked == Asked::Drawn, "{name}: asked again, drawn anew");
            app_flush(&mut a);
            let Asked::Shown(shown) = a.asked else { panic!("{:?}", a.asked) };
            tap_at(&mut b, &mut a, keep, shown.wrapping_add(9_000), shown.wrapping_add(PEN_REOPEN_MS));
            assert!(b.card.is_none() && there(&item), "{name}: Keep it, once shown");
            // and its Delete, once shown, moves the item
            b.open_card(0);
            b.draw(&mut a);
            tap_at(&mut b, &mut a, first, seen, 0);
            app_flush(&mut a);
            let Asked::Shown(shown) = a.asked else { panic!("{:?}", a.asked) };
            assert!(up(&b) && there(&item));
            tap_at(&mut b, &mut a, yes, shown.wrapping_add(PEN_REOPEN_MS), 0);
            assert!(b.card.is_none() && !there(&item), "{name}: its Delete, once shown, moves it");
            assert_eq!(a.toast.as_str(), "Moved to grimoire/trash");
            // (the next folder's item is inside this one: back out of the trash)
            let entry = std::fs::read_dir(format!("{base}/grimoire/trash")).unwrap().next().unwrap().unwrap().file_name();
            assert!(b.storage.as_ref().unwrap().restore(entry.as_encoded_bytes()).is_ok() && there(&item));
        }
        canvas_free(&mut a.screen);
    }

    // The question's Delete is never drawn under the card row that opened it (issue #144), wherever the card was and
    // however many rows it has above its Delete: for every row of a screen, upright and sideways, of a folder of fonts
    // (cards of three rows: Rename, Delete, Cancel), of one of pictures (four: their copy above Rename, #146), of one
    // that begins with two folders (one with pictures to import, so its card has a row more) and of one of pictures
    // with both copies (five), the card's Delete lies a tap's slop clear of the question's Delete, and the sheet is
    // the Library's, on the screen, moved up or down by no more than that takes. Some cards lie over the Library's
    // place for the question's Delete, or within the slop of it, and there the sheet has moved; a question no tap
    // opened (a test's) is in the Library's place.
    #[test]
    fn the_delete_questions_delete_is_not_under_the_row_that_opened_it() {
        let (base, _g) = storage("deleteplace");
        let g = format!("{base}/grimoire");
        std::fs::create_dir_all(format!("{g}/photos/Atlas")).unwrap();
        std::fs::create_dir_all(format!("{g}/photos/Birds")).unwrap();
        std::fs::create_dir_all(format!("{g}/templates")).unwrap();
        std::fs::create_dir_all(format!("{g}/fonts")).unwrap();
        for i in 0..12 {
            std::fs::write(format!("{g}/photos/c{i:02}.jpg"), b"x").unwrap();
            std::fs::write(format!("{g}/photos/Birds/p{i:02}.png"), b"x").unwrap();
            std::fs::write(format!("{g}/templates/t{i:02}.png"), b"x").unwrap();
            std::fs::write(format!("{g}/fonts/f{i:02}.ttf"), b"x").unwrap();
        }
        i18n_set("en");
        assert_eq!(font_init(), 0);
        ui_init(300.0);
        let mut moved = Vec::new();
        let mut heights = std::collections::BTreeSet::new();
        for (w, h) in [(1860, 2480), (2480, 1860)] {
            let mut a = App { w, h, dpi: 300.0, ..Default::default() };
            assert_eq!(canvas_init(&mut a.screen, w, h), 0);
            for folder in ["grimoire/fonts", "grimoire/templates", "grimoire/photos", "grimoire/photos/Birds"] {
                let mut b = Browser::default();
                assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
                assert!(b.go(sp(folder)));
                b.draw(&mut a);
                let on_screen = b.row_rects.len();
                assert!(on_screen >= 8, "{on_screen} rows");
                for i in 0..on_screen {
                    b.open_card(i);
                    b.draw(&mut a);
                    let opener = b.card.as_ref().unwrap().hits.h.iter().find(|h| h.id == B_CARD_TRASH).expect("the card's Delete").r;
                    heights.insert(b.card.as_ref().unwrap().hits.h.len());
                    assert_eq!(b.delete_ask(), Ok(()));
                    b.draw(&mut a);
                    let place = b.card_rect();
                    assert_eq!(place, crate::library::sheet_rect(w, h, place.h), "no tap opened it: the Library's place");
                    // (as the tap on the card's Delete notes it: card_pointer)
                    b.card.as_mut().unwrap().opener = opener;
                    b.draw(&mut a);
                    let c = b.card.as_ref().unwrap();
                    let yes = c.hits.h.iter().find(|h| h.id == B_DELETE_YES).unwrap().r;
                    let at = format!("{w}x{h} {folder} row {i}");
                    assert!(!rect_overlaps(yes, rect_inflate(opener, u(30.0))), "{at}: Delete {yes:?} under the card's {opener:?}");
                    assert!(c.rect.y >= crate::globalui::gui_sheet_top() && c.rect.y + c.rect.h <= h - u(40.0), "{at}: {:?}", c.rect);
                    assert_eq!((c.rect.x, c.rect.w, c.rect.h), (place.x, place.w, place.h));
                    if c.rect.y != place.y {
                        let was = Rect { y: yes.y - (c.rect.y - place.y), ..yes };
                        assert!(rect_overlaps(was, rect_inflate(opener, u(30.0))), "{at}: moved for nothing");
                        assert!(yes.y == opener.y + opener.h + u(30.0) || yes.y + yes.h == opener.y - u(30.0), "{at}: moved by more than it takes");
                        moved.push((w, folder, i));
                    }
                    b.card = None;
                }
            }
            canvas_free(&mut a.screen);
        }
        assert_eq!(heights.into_iter().collect::<Vec<_>>(), [4, 5, 6, 7], "cards of four to seven rows were asked (Select, 2.4)");
        // (where it moves today: upright, for the cards of the first two rows of fonts and of a first row's picture,
        // which lie over the Library's place for it (a first row's folder no longer: Set as home, 2.2, puts its
        // Delete a row lower), and for an eighth row's picture with both copies, whose card is drawn above its row;
        // sideways, for the cards drawn above their rows from the fifth and sixth rows, whose Delete lies over that
        // place or within the slop of it since Select, 2.4, made each card a row taller)
        let today = [
            (1860, "grimoire/fonts", 0),
            (1860, "grimoire/fonts", 1),
            (1860, "grimoire/templates", 0),
            (1860, "grimoire/photos/Birds", 7),
            (2480, "grimoire/fonts", 5),
            (2480, "grimoire/templates", 4),
            (2480, "grimoire/templates", 5),
            (2480, "grimoire/photos", 4),
            (2480, "grimoire/photos", 5),
            (2480, "grimoire/photos/Birds", 5),
        ];
        assert_eq!(moved, today);
        // neither way fits (a screen too short for the sheet to move): where it was
        let (sheet, row) = (Rect::new(70, 50, 1720, 512), Rect::new(110, 220, 1640, 140));
        assert_eq!(Browser::question_dy(sheet, row, Rect::new(400, 200, 900, 130), 620), 0);
        assert_eq!(Browser::question_dy(sheet, row, RECT_EMPTY, 2480), 0);
        assert_eq!(Browser::question_dy(sheet, row, Rect::new(400, 500, 900, 130), 2480), 0, "clear as it is");
        // never up into the status bar's rows (#337): a move up that would start the card above gui_sheet_top, though
        // the shorter way and on the screen, gives way to the move down; one that starts it there exactly is taken
        let top = crate::globalui::gui_sheet_top();
        let (row, opener) = (Rect::new(110, top + 200, 1640, 140), Rect::new(400, top + 280, 900, 130));
        assert_eq!(Browser::question_dy(Rect::new(70, top + 50, 1720, 512), row, opener, 2480), 240, "down, not into the bar");
        assert_eq!(Browser::question_dy(Rect::new(70, top + 90, 1720, 512), row, opener, 2480), -90, "up, to the bar's gap");
    }

    // A picture's card copies it into Grimoire's templates or photos (2.2, #146). In Files: Use as template and Use as
    // photo, but never the copy into the folder the picture is already in, and neither in a place a pick never takes
    // from (Grimoire's PDF copies). Inside Grimoire's folders for the user's files Rename and Delete follow the copies
    // (issue #144): a template's card is Use as photo, Rename, Delete, Cancel, and a picture in a folder of its own
    // there has both copies above them. In the picture pick a Templates or Photos sheet's From a file... opens: that
    // sheet's copy alone, then Cancel, in Grimoire's folders too (the pick renames and deletes nothing).
    #[test]
    fn a_pictures_card_offers_the_copies_into_templates_and_photos() {
        let (base, _g) = storage("useas");
        for d in ["documents/Pics", "grimoire/templates", "grimoire/photos", "grimoire/photos/Trip", "grimoire/PDFs"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        for f in ["documents/Pics/a.png", "grimoire/templates/t.png", "grimoire/photos/p.jpg", "grimoire/photos/Trip/q.png", "grimoire/PDFs/odd.png"] {
            std::fs::write(format!("{base}/{f}"), b"a picture").unwrap();
        }
        i18n_set("en");
        let rows = |b: &mut Browser, i: usize| -> Vec<String> {
            b.open_card(i);
            let c = b.card.clone().expect("a card");
            b.card_lines(&c).1.into_iter().map(|r| r.3).collect()
        };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents/Pics")));
        assert_eq!(rows(&mut b, 0), ["Use as template", "Use as photo", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/templates")));
        assert_eq!(rows(&mut b, 0), ["Use as photo", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/photos")));
        assert_eq!(row_names(&b), ["Trip", "p.jpg"]);
        assert_eq!(rows(&mut b, 1), ["Use as template", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/photos/Trip")));
        assert_eq!(rows(&mut b, 0), ["Use as template", "Use as photo", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/PDFs")));
        assert_eq!(rows(&mut b, 0), ["Cancel"]);
        for (to, want, own) in [(CopyTo::Templates, "Use as template", "grimoire/photos/Trip"), (CopyTo::Photos, "Use as photo", "grimoire/templates")] {
            let mut p = Browser::default();
            assert!(p.open(PickSpec::picture(to), FilesPrefs { card: true, ..Default::default() }));
            assert!(p.go(sp("documents/Pics")));
            assert_eq!(rows(&mut p, 0), [want, "Cancel"]);
            assert!(p.go(sp(own)));
            assert_eq!(rows(&mut p, 0), [want, "Cancel"], "the pick in {own}: no Rename, no Delete");
        }
        // the card's file is checked again before either copy is asked ("File changed. Try again."): a picture
        // written again since its folder was listed is no longer the card's
        assert!(b.go(sp("documents/Pics")));
        b.open_card(0);
        let c = b.card.clone().expect("a card");
        assert!(b.unchanged(&c));
        std::fs::write(format!("{base}/documents/Pics/a.png"), b"another picture, a longer one").unwrap();
        assert!(!b.unchanged(&c));
    }

    // A PDF's card in Files copies it into Grimoire's templates too (2.2, issue #172: there each of its pages is a
    // template), after Import as notebook; never in a PDF already there, never out of Grimoire's PDF copies, and never in
    // a picker (the import pick imports, the picture pick lists no PDF). The copy is the pictures' own: refused past the
    // templates folder's 16 MB, as "Too big (over 16 MB)." says.
    #[test]
    fn a_pdfs_card_in_files_offers_its_copy_into_templates() {
        let (base, _g) = storage("pdfuseas");
        for d in ["documents/Pics", "grimoire/templates", "grimoire/PDFs"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        for f in ["documents/Pics/a.png", "documents/Pics/b.pdf", "grimoire/templates/t.pdf", "grimoire/PDFs/m.pdf"] {
            std::fs::write(format!("{base}/{f}"), b"%PDF-1.4\n").unwrap();
        }
        let big = std::fs::File::create(format!("{base}/documents/Pics/c.pdf")).unwrap();
        big.set_len(crate::bgwork_template::TEMPLATE_MAX_BYTES as u64 + 1).unwrap();
        i18n_set("en");
        let rows = |b: &mut Browser, name: &str| -> Vec<String> { card_named(b, name).1 };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents/Pics")));
        assert_eq!(rows(&mut b, "b.pdf"), ["Import as notebook", "Use as template", "Rename", "Delete", "Select", "Cancel"]);
        assert_eq!(rows(&mut b, "a.png"), ["Use as template", "Use as photo", "Rename", "Delete", "Select", "Cancel"]);
        // the copy asked for a PDF past the folder's limit: refused at the request, with the pictures' sentence
        b.open_card(row_of(&b, "c.pdf"));
        let c = b.card.clone().expect("a card");
        let st = b.storage.as_ref().expect("the storage");
        assert_eq!(copy_request(st, &c.path, &c.stat.expect("listed"), CopyTo::Templates), Err(FsWriteErr::TooBig));
        assert_eq!(copy_refusal(CopyFail::of_request(FsWriteErr::TooBig), CopyTo::Templates), "Too big (over 16 MB).");
        assert!(b.go(sp("grimoire/templates")));
        assert_eq!(rows(&mut b, "t.pdf"), ["Import as notebook", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/PDFs")));
        assert_eq!(rows(&mut b, "m.pdf"), ["Cancel"]);
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), FilesPrefs { card: true, ..Default::default() }));
        assert!(p.go(sp("documents/Pics")));
        assert_eq!(rows(&mut p, "b.pdf"), ["Import as notebook", "Cancel"]);
        let mut p = Browser::default();
        assert!(p.open(PickSpec::picture(CopyTo::Templates), FilesPrefs { card: true, ..Default::default() }));
        assert!(p.go(sp("documents/Pics")));
        assert_eq!(row_names(&p), ["a.png"]);
    }

    // The picture pick (2.2, #146): its root has no Import (that place is the imports', with their statuses and Look
    // again), and a folder lists its folders and the pictures the template job takes (.png, .jpg, .jpeg, .pgm, in any
    // case), nothing else.
    #[test]
    fn the_picture_pick_lists_folders_and_pictures() {
        let (base, _g) = storage("picpick");
        let d = format!("{base}/documents/Pics");
        std::fs::create_dir_all(format!("{d}/Sub")).unwrap();
        for n in ["a.png", "B.JPG", "c.jpeg", "d.pgm", "e.pdf", "f.ttf", "g.txt"] {
            std::fs::write(format!("{d}/{n}"), b"x").unwrap();
        }
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::picture(CopyTo::Photos), FilesPrefs { card: true, ..Default::default() }));
        assert_eq!(b.mode, BrowseMode::Pick);
        assert_eq!(row_names(&b), ["documents", "All storage"]);
        assert!(b.go(sp("documents/Pics")));
        assert_eq!(row_names(&b), ["Sub", "a.png", "B.JPG", "c.jpeg", "d.pgm"]);
        assert!(b.rows[1..].iter().all(|r| r.kind == RowKind::Picture));
    }

    // A font's card copies it into Grimoire's fonts (2.2, #161): Add to fonts, in Files, for a font that is not one
    // of grimoire/fonts already (in that folder or in a folder of it one level down, which is what the Font sheet
    // lists; one deeper is not listed there, and is offered), and never out of a place a pick never takes from
    // (Grimoire's PDF copies). Files offers the kinds the picker's rows always had, .ttf and .otf: a collection
    // (.ttc, .otc) and a web font are other files, with no such row. In the Kindle's own fonts folder the card is
    // that row and Cancel: no Rename and no Delete, and the storage layer refuses both there whatever a card would
    // offer. The card names no family for a file outside grimoire/fonts and reads no font: these files are no fonts
    // at all, and their cards are the same.
    #[test]
    fn a_fonts_card_offers_the_copy_into_grimoires_fonts() {
        let (base, _g) = storage("addtofonts");
        for d in ["documents/Type", "fonts", "grimoire/fonts/Family/Deeper", "grimoire/PDFs"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        let files = [
            "documents/Type/a.ttf",
            "documents/Type/B.OTF",
            "documents/Type/c.ttc",
            "documents/Type/d.otc",
            "documents/Type/e.woff2",
            "fonts/Kindle.ttf",
            "grimoire/fonts/own.ttf",
            "grimoire/fonts/Family/in.otf",
            "grimoire/fonts/Family/Deeper/far.ttf",
            "grimoire/PDFs/odd.ttf",
        ];
        for f in files {
            std::fs::write(format!("{base}/{f}"), b"no font at all").unwrap();
        }
        i18n_set("en");
        let card = |b: &mut Browser, name: &str| -> (String, Vec<String>) {
            let i = b.rows.iter().position(|r| r.name == name).unwrap_or_else(|| panic!("{name} is not listed"));
            b.open_card(i);
            let c = b.card.clone().expect("a card");
            let (d, rows) = b.card_lines(&c);
            (d, rows.into_iter().map(|r| r.3).collect())
        };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents/Type")));
        assert_eq!(row_names(&b), ["a.ttf", "B.OTF"]);
        let (d, rows) = card(&mut b, "a.ttf");
        assert!(d.starts_with("Font, 1 KB, "), "{d}");
        assert_eq!(rows, ["Add to fonts", "Rename", "Delete", "Select", "Cancel"]);
        assert_eq!(card(&mut b, "B.OTF").1, ["Add to fonts", "Rename", "Delete", "Select", "Cancel"]);
        // Show all: a collection and a web font are listed as other files, with nothing to do
        b.prefs.show = 1;
        b.rebuild();
        assert_eq!(row_names(&b), ["a.ttf", "B.OTF", "c.ttc", "d.otc", "e.woff2"]);
        for other in ["c.ttc", "d.otc", "e.woff2"] {
            assert_eq!(card(&mut b, other).1, ["Rename", "Delete", "Select", "Cancel"], "{other}");
        }
        b.prefs.show = 0;
        // the Kindle's own fonts folder: read only
        assert!(b.go(sp("fonts")));
        assert_eq!(b.crumbs(), "Files > Kindle fonts");
        let (d, rows) = card(&mut b, "Kindle.ttf");
        assert!(d.starts_with("Font, 1 KB, "), "{d}");
        assert_eq!(rows, ["Add to fonts", "Cancel"]);
        assert!(!b.writable(&b.rows[0]));
        let st = b.storage.as_ref().unwrap();
        let k = sp("fonts/Kindle.ttf");
        let listed = st.stat(&k, false).unwrap();
        assert!(!st.can_write(&k) && st.zone(&k, false) == FsZone::ReadOnly);
        assert_eq!(st.rename(&k, &listed, b"Other.ttf"), Err(FsWriteErr::Refused));
        assert_eq!(st.trash(&k, &listed), Err(FsWriteErr::Refused));
        assert_eq!(std::fs::read(format!("{base}/fonts/Kindle.ttf")).unwrap(), b"no font at all");
        // inside grimoire/fonts: no copy of what is a font of it already, in the folder or one level down
        assert!(b.go(sp("grimoire/fonts")));
        assert_eq!(card(&mut b, "own.ttf").1, ["Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/fonts/Family")));
        assert_eq!(card(&mut b, "in.otf").1, ["Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/fonts/Family/Deeper")));
        assert_eq!(card(&mut b, "far.ttf").1, ["Add to fonts", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("grimoire/PDFs")));
        assert_eq!(card(&mut b, "odd.ttf").1, ["Cancel"]);
        // the card's file is checked again before the copy is asked: a font written again since its folder was
        // listed is no longer the card's
        assert!(b.go(sp("fonts")));
        b.open_card(0);
        let c = b.card.clone().expect("a card");
        assert!(b.unchanged(&c));
        std::fs::write(format!("{base}/fonts/Kindle.ttf"), b"another file under that name").unwrap();
        assert!(!b.unchanged(&c));
    }

    // The font pick (2.2, #161), which the Font sheet's Add a font... opens. Its root has the Kindle's own fonts
    // folder first, when the Kindle has one (no row without it, nor for a link in its place), then Documents,
    // Downloads and All storage, and no Import. A folder lists its folders and the font files by their names (.ttf
    // and .otf, in any case) and nothing else: no collection, no web font, no picture, no PDF. A font's card is Add
    // to fonts and Cancel, with its size and date and no more, inside Grimoire's folders too (the pick renames and
    // deletes nothing); a font that is one of grimoire/fonts already has Cancel alone. The picker for an import and
    // the picture pick list no font.
    #[test]
    fn the_font_pick_lists_the_kindles_fonts_first_and_fonts_only() {
        let (base, _g) = storage("fontpick");
        let d = format!("{base}/documents/Type");
        std::fs::create_dir_all(format!("{d}/Sub")).unwrap();
        for n in ["a.ttf", "B.OTF", "c.ttc", "d.otc", "e.woff", "f.woff2", "g.png", "h.pdf", "i.txt", ".hidden.ttf"] {
            std::fs::write(format!("{d}/{n}"), b"x").unwrap();
        }
        i18n_set("en");
        let prefs = FilesPrefs { card: true, ..Default::default() };
        let rows = |b: &mut Browser, i: usize| -> (String, Vec<String>) {
            b.open_card(i);
            let c = b.card.clone().expect("a card");
            let (d, rows) = b.card_lines(&c);
            (d, rows.into_iter().map(|r| r.3).collect())
        };
        // no fonts folder on the Kindle: no row; a link of that name is no place either
        let mut b = Browser::default();
        assert!(b.open(PickSpec::font(), prefs));
        assert_eq!(b.mode, BrowseMode::Pick);
        assert_eq!(b.title, "Add a font...");
        assert_eq!(row_names(&b), ["documents", "All storage"]);
        std::os::unix::fs::symlink(&d, format!("{base}/fonts")).unwrap();
        assert!(b.open(PickSpec::font(), prefs));
        assert_eq!(row_names(&b), ["documents", "All storage"]);
        std::fs::remove_file(format!("{base}/fonts")).unwrap();
        std::fs::create_dir_all(format!("{base}/fonts")).unwrap();
        std::fs::create_dir_all(format!("{base}/Downloads")).unwrap();
        std::fs::write(format!("{base}/fonts/Kindle.otf"), b"x").unwrap();
        assert!(b.open(PickSpec::font(), prefs));
        assert_eq!(row_names(&b), ["Kindle fonts", "documents", "Downloads", "All storage"]);
        assert_eq!(b.row_label(&b.rows[0]), "Kindle fonts");
        assert_eq!(b.row_sub(&b.rows[0]), "fonts");
        // a folder: its folders and its fonts
        assert!(b.go(sp("documents/Type")));
        assert_eq!(row_names(&b), ["Sub", "a.ttf", "B.OTF"]);
        assert!(b.rows[1..].iter().all(|r| r.kind == RowKind::Font));
        let (details, r) = rows(&mut b, 1);
        assert_eq!(r, ["Add to fonts", "Cancel"]);
        assert!(details.starts_with("1 KB, "), "size and date alone: {details}");
        // the Kindle's fonts: the same card, and the path line names the place
        assert!(b.open(PickSpec::font(), prefs));
        assert!(b.enter(sp("fonts"), true, now_ms()));
        b.list_now();
        assert_eq!(b.crumbs(), "Files > Kindle fonts");
        assert_eq!(row_names(&b), ["Kindle.otf"]);
        assert_eq!(rows(&mut b, 0).1, ["Add to fonts", "Cancel"]);
        assert!(!b.writable(&b.rows[0]));
        // Grimoire's own fonts, reached through All storage: nothing to add, and nothing renamed or deleted
        std::fs::create_dir_all(format!("{base}/grimoire/fonts/Family/Deeper")).unwrap();
        for f in ["own.ttf", "Family/in.ttf", "Family/Deeper/far.ttf"] {
            std::fs::write(format!("{base}/grimoire/fonts/{f}"), b"x").unwrap();
        }
        assert!(b.go(sp("grimoire/fonts")));
        assert_eq!(row_names(&b), ["Family", "own.ttf"]);
        assert_eq!(rows(&mut b, 1).1, ["Cancel"]);
        assert!(b.go(sp("grimoire/fonts/Family")));
        assert_eq!(rows(&mut b, 1).1, ["Cancel"]);
        assert!(b.go(sp("grimoire/fonts/Family/Deeper")));
        assert_eq!(rows(&mut b, 0).1, ["Add to fonts", "Cancel"]);
        // the other picks list no font
        for spec in [PickSpec::import(), PickSpec::picture(CopyTo::Templates)] {
            let mut p = Browser::default();
            assert!(p.open(spec, prefs));
            assert!(!row_names(&p).iter().any(|n| n == "Kindle fonts"));
            assert!(p.go(sp("documents/Type")));
            assert!(p.rows.iter().all(|r| r.kind != RowKind::Font), "{:?}", row_names(&p));
        }
    }

    #[test]
    fn sizes_read_in_kb_mb_and_gb() {
        i18n_set("en");
        assert_eq!(size_label(0), "1 KB");
        assert_eq!(size_label(1500), "2 KB");
        assert_eq!(size_label(14_900_000), "14.2 MB");
        assert_eq!(size_label(5 << 30), "5.0 GB");
    }

    #[test]
    fn no_em_dash() {
        assert!(!include_str!("browser.rs").contains('\u{2014}'));
    }

    // ---- home (2.2, issue #160) ----

    fn files_home(p: &str) -> Home {
        Home::Files(sp(p))
    }

    fn goto_rows(b: &mut Browser) -> Vec<String> {
        b.open_goto();
        let c = b.card.clone().expect("the Go to sheet");
        b.card_lines(&c).1.into_iter().map(|r| r.3).collect()
    }

    // The Go to sheet names home in its first row and offers the folder shown as home after its folders, unless that
    // folder is home already or can never be (the storage's root, the trash); Reset home to Notebooks is there while
    // home is anything else. A folder's card offers Set as home, and on the folder that is home Reset home to
    // Notebooks in its place. A picker offers none of it.
    #[test]
    fn the_go_to_sheet_and_a_folders_card_set_and_reset_home() {
        let (base, _g) = storage("homerows");
        for d in ["documents/Planners/2026", "grimoire/photos/Trip", "grimoire/trash", "Notes"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("documents/Planners")));
        assert!(!b.at_home());
        assert_eq!(goto_rows(&mut b), ["Home: Notebooks", "Import", "Documents", "Photos", "Trash", "All storage", "Notes", "Set as home", "Cancel"]);
        assert_eq!(card_named(&mut b, "2026").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        // home is a Library folder: named by its own name, and the sheet can put home back
        b.set_home(Home::Library("School/Maths".into()));
        let rows = goto_rows(&mut b);
        assert_eq!(rows[0], "Home: Maths");
        assert_eq!(rows[rows.len() - 3..], ["Set as home", "Reset home to Notebooks", "Cancel"]);
        assert_eq!(card_named(&mut b, "2026").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        // home is the folder shown: no Set as home there, and its card (in the folder above) resets
        b.set_home(files_home("documents/Planners"));
        b.card = None;
        assert!(b.at_home() && b.at_home_root());
        let rows = goto_rows(&mut b);
        assert_eq!(rows[0], "Home: Planners");
        assert_eq!(rows[rows.len() - 2..], ["Reset home to Notebooks", "Cancel"]);
        assert!(!rows.contains(&"Set as home".to_string()));
        assert!(b.at_home() && !b.at_home_root(), "the sheet is over its rows");
        assert_eq!(card_named(&mut b, "2026").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.go(sp("documents")));
        assert!(!b.at_home());
        assert_eq!(card_named(&mut b, "Planners").1, ["Open", "Reset home to Notebooks", "Rename", "Delete", "Select", "Cancel"]);
        // a place of the root that is home is named as the place
        b.set_home(files_home("documents"));
        assert_eq!(goto_rows(&mut b)[0], "Home: Documents");
        // where nothing can be home: the storage's root (All storage) and the trash
        b.set_home(Home::Notebooks);
        for at in ["", "grimoire/trash"] {
            assert!(b.go(sp(at)));
            let rows = goto_rows(&mut b);
            assert!(!rows.contains(&"Set as home".to_string()) && !rows.contains(&"Reset home to Notebooks".to_string()), "{at}: {rows:?}");
        }
        // inside Grimoire's folders the card keeps its Rename and Delete after it
        assert!(b.go(sp("grimoire/photos")));
        assert_eq!(card_named(&mut b, "Trip").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        // a picker has no home, whatever it is told
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), FilesPrefs { card: true, ..Default::default() }));
        p.set_home(files_home("documents/Planners"));
        assert!(p.go(sp("documents/Planners")));
        assert!(!p.at_home());
        assert_eq!(card_named(&mut p, "2026").1, ["Open", "Cancel"]);
    }

    // A folder whose path settings.ini could not keep as it is (a control character in a name) is not offered as
    // home; nor is one the walk does not reach as a folder (a link is no row with a card at all).
    #[test]
    fn a_folder_home_cannot_keep_is_not_offered() {
        let (base, _g) = storage("homeodd");
        std::fs::create_dir_all(format!("{base}/documents/Plain")).unwrap();
        // (a storage that takes no tab in a name has no such folder to offer)
        let odd = std::fs::create_dir_all(format!("{base}/documents/Ta\tb")).is_ok();
        std::os::unix::fs::symlink("Plain", format!("{base}/documents/Linked")).unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, show: 1, ..Default::default() }));
        assert!(b.go(sp("documents")));
        assert_eq!(card_named(&mut b, "Plain").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        if odd {
            assert_eq!(card_named(&mut b, "Ta\tb").1, ["Open", "Rename", "Delete", "Select", "Cancel"]);
        }
        let link = row_of(&b, "Linked");
        assert!(b.rows[link].kind == RowKind::Link && !b.has_card(link));
        assert!(!b.enter_home(&sp("documents/Linked")), "a link is never entered as home");
    }

    // Files goes to the folder that is home only through the walk, and only to a folder that can be home: a folder
    // gone, a file where it was, a link, the trash and the storage's root leave Files where it was, with nothing said
    // (the host says "Home folder not found." and goes to Notebooks).
    #[test]
    fn files_enters_home_only_through_the_walk() {
        let (base, _g) = storage("homeenter");
        for d in ["documents/Planners", "grimoire/trash/files-20261101-000000-abcd", "Notes"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        std::fs::write(format!("{base}/documents/file.pdf"), b"%PDF-1.4\n").unwrap();
        std::os::unix::fs::symlink("Planners", format!("{base}/documents/Linked")).unwrap();
        std::os::unix::fs::symlink("/etc", format!("{base}/documents/etc")).unwrap();
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("Notes")));
        for bad in ["documents/Nowhere", "documents/file.pdf", "documents/Linked", "documents/etc", "documents/Linked/x", "grimoire/trash", "grimoire/trash/files-20261101-000000-abcd", "grimoire/notebooks", ""] {
            assert!(!b.enter_home(&sp(bad)), "{bad}");
            assert_eq!(b.at, Some(sp("Notes")), "{bad}: Files stays where it was");
            assert!(b.toast.is_none(), "{bad}: nothing is said here");
        }
        assert!(!std::path::Path::new(&format!("{base}/documents/Nowhere")).exists(), "nothing is made at a home that is gone");
        // a folder that is there: entered, as a tap on it would
        b.set_home(files_home("documents/Planners"));
        assert!(b.enter_home(&sp("documents/Planners")));
        assert!(b.at_home());
        assert_eq!(b.crumbs(), "Files > Documents > Planners");
    }

    // The folder that is home has no Back button (nothing is further up for it, as at the Library's top), its title
    // stands at the margin, and a folder inside it has Back again, which leads to it.
    #[test]
    fn the_home_folder_has_no_back_button() {
        let (base, _g) = storage("homeback");
        std::fs::create_dir_all(format!("{base}/documents/Planners/2026")).unwrap();
        i18n_set("en");
        let mut a = screen_app();
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        b.set_home(files_home("documents/Planners"));
        assert!(b.enter_home(&sp("documents/Planners")));
        b.list_now();
        b.draw(&mut a);
        assert!(b.point("back").is_none() && b.hits.h.iter().all(|h| h.id != B_BACK));
        assert!(b.point("crumb.1").is_some() && b.point("crumb.2").is_some(), "the path bar still leads up");
        assert!(b.go(sp("documents/Planners/2026")));
        b.draw(&mut a);
        assert!(b.point("back").is_some());
        assert!(b.up(now_ms()));
        assert_eq!(b.at, Some(sp("documents/Planners")));
        // home elsewhere, or none: Back as ever
        b.set_home(Home::Notebooks);
        b.draw(&mut a);
        assert!(b.point("back").is_some());
        canvas_free(&mut a.screen);
    }

    // Sideways the Go to sheet has room for fewer rows than it has folders: the folders are left out from their end,
    // and the rows after them stay, Set as home, Reset home to Notebooks and Cancel, with Home first.
    #[test]
    fn the_go_to_sheet_keeps_its_home_rows_when_folders_are_left_out() {
        let (base, _g) = storage("homefit");
        for d in ["documents/Planners", "Downloads", "grimoire/templates", "grimoire/photos", "grimoire/fonts", "fonts", "grimoire/PDFs", "grimoire/trash", "Notes", "Music", "Zines"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        (a.w, a.h) = (2480, 1860);
        canvas_free(&mut a.screen);
        assert_eq!(canvas_init(&mut a.screen, a.w, a.h), 0);
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        b.set_home(files_home("Notes"));
        assert!(b.go(sp("documents/Planners")));
        b.draw(&mut a);
        let all = goto_rows(&mut b);
        assert_eq!(all.len(), 17, "Home, ten places, three folders, Set as home, Reset and Cancel: {all:?}");
        b.draw(&mut a);
        let c = b.card.as_ref().unwrap();
        let ids: Vec<i32> = c.hits.h.iter().map(|h| h.id).collect();
        assert!(ids.len() < all.len() && ids.len() >= 8, "{ids:?}");
        assert_eq!(ids[0], B_HOME_GO);
        assert_eq!(ids[ids.len() - 3..], [B_HOME_SET, B_HOME_RESET, B_CARD_CANCEL]);
        assert!(ids[1..ids.len() - 3].iter().all(|&i| i == B_GOTO));
        assert!(c.rect.y >= 0 && c.rect.y + c.rect.h <= a.h, "the sheet is on the screen: {:?}", c.rect);
        canvas_free(&mut a.screen);
    }

    // A rename of the home folder in Files, or of a folder it is in, takes home along: Files knows it under its new
    // path at once, and settings.ini has it (the host's part, home_follows). A folder whose name only begins the same
    // is another folder. A delete of the home folder, or of a folder it is in, puts home back to Notebooks at once
    // (no line in settings.ini); a Restore puts the folder back, not home.
    #[test]
    fn a_rename_in_files_takes_home_along_and_a_delete_resets_it() {
        let (base, _g) = storage("homerename");
        let ph = format!("{base}/grimoire/photos");
        for d in ["Trip/Day 1", "Trips"] {
            std::fs::create_dir_all(format!("{ph}/{d}")).unwrap();
        }
        std::fs::create_dir_all(format!("{base}/grimoire/trash")).unwrap();
        i18n_set("en");
        let mut a = screen_app();
        settings_default(&mut a.settings);
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        b.set_home(files_home("grimoire/photos/Trip"));
        assert!(b.go(sp("grimoire/photos")));
        // another folder renamed: home stays
        b.open_card(row_of(&b, "Trips"));
        assert!(b.rename_begin().is_ok());
        assert_eq!(b.rename_to(b"Tours"), Ok(Some(sp("grimoire/photos/Tours"))));
        assert!(b.home == files_home("grimoire/photos/Trip") && b.home_moved.is_none());
        // the home folder renamed
        b.open_card(row_of(&b, "Trip"));
        assert_eq!(card_named(&mut b, "Trip").1, ["Open", "Reset home to Notebooks", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.rename_begin().is_ok());
        assert_eq!(b.rename_to(b"Voyage"), Ok(Some(sp("grimoire/photos/Voyage"))));
        assert_eq!(b.home, files_home("grimoire/photos/Voyage"));
        b.home_follows(&mut a);
        assert_eq!(a.settings.home.as_str(), "files/grimoire/photos/Voyage");
        let mut on_disk = Settings::default();
        settings_load(&mut on_disk);
        assert_eq!(on_disk.home.as_str(), "files/grimoire/photos/Voyage");
        assert!(b.home_moved.is_none());
        // a folder home is in, renamed: the rest of home's path stays
        b.set_home(files_home("grimoire/photos/Voyage/Day 1"));
        b.open_card(row_of(&b, "Voyage"));
        assert_eq!(card_named(&mut b, "Voyage").1, ["Open", "Set as home", "Rename", "Delete", "Select", "Cancel"]);
        assert!(b.rename_begin().is_ok());
        assert!(b.rename_to(b"Trip").is_ok());
        assert_eq!(b.home, files_home("grimoire/photos/Trip/Day 1"));
        b.home_follows(&mut a);
        assert_eq!(a.settings.home.as_str(), "files/grimoire/photos/Trip/Day 1");
        assert!(b.enter_home(&sp("grimoire/photos/Trip/Day 1")));
        // another folder into the trash: home stays
        std::fs::create_dir_all(format!("{ph}/Other")).unwrap();
        b.set_home(files_home("grimoire/photos/Trip"));
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "Other"));
        assert!(b.trash_card().is_ok());
        assert!(b.home == files_home("grimoire/photos/Trip") && b.home_moved.is_none());
        // the home folder into the trash: home is Notebooks at once; put back, the folder is there, and not home
        b.open_card(row_of(&b, "Trip"));
        assert!(b.trash_card().is_ok());
        assert_eq!(b.home, Home::Notebooks);
        b.home_follows(&mut a);
        assert!(a.settings.home.is_empty());
        let mut on_disk = Settings::default();
        settings_load(&mut on_disk);
        assert!(on_disk.home.is_empty(), "settings.ini has no home line");
        assert_eq!(b.at, Some(sp("grimoire/photos")));
        assert!(b.go(sp("grimoire/trash")));
        while !b.rows.is_empty() {
            b.open_card(0);
            assert!(b.restore_card().is_ok());
        }
        assert!(b.enter_home(&sp("grimoire/photos/Trip")) && !b.at_home() && b.home == Home::Notebooks);
        // a folder home is in, into the trash: the same
        b.set_home(files_home("grimoire/photos/Trip/Day 1"));
        a.settings.home.set("files/grimoire/photos/Trip/Day 1");
        assert!(b.go(sp("grimoire/photos")));
        b.open_card(row_of(&b, "Trip"));
        assert!(b.trash_card().is_ok());
        assert_eq!(b.home, Home::Notebooks);
        b.home_follows(&mut a);
        assert!(a.settings.home.is_empty());
        canvas_free(&mut a.screen);
    }

    // ---- a storage that names its places otherwise (issue #278) ----

    // The place hooks (GRIMOIRE_PLACE_*, off the Kindle) set for one test, under its storage's lock, and unset again
    // as it ends, passed or failed.
    // The Kindle's folders by name (2.4, issue #484, review): a file at one of their names in documents is refused as the
    // folder would be, and says so. On a storage that names its own Documents place (GRIMOIRE_PLACE_DOCUMENTS set: a
    // port), documents and that place stay read only, and no card says the Kindle uses them.
    #[test]
    fn the_kindles_folders_are_the_kindles_layout_only() {
        let (base, _g) = storage("kindlelayout");
        for d in ["documents/Books", "Document/Mine"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        std::fs::write(format!("{base}/documents/dictionaries"), b"a file").unwrap();
        i18n_set("en");
        let kindle = Some("Files does not delete a folder the Kindle uses.");
        let only = Some("Files deletes only in Documents and in Grimoire's folders for your files.");
        let why = |b: &mut Browser, name: &str| -> (bool, Option<&'static str>) {
            let i = b.rows.iter().position(|r| r.name == name).unwrap_or_else(|| panic!("{name}"));
            (b.writable(&b.rows[i]), b.card_why(&b.rows[i]))
        };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, show: 1, ..Default::default() }));
        assert!(b.go(sp("documents")));
        assert_eq!(why(&mut b, "dictionaries"), (false, kindle));
        assert_eq!(why(&mut b, "Books"), (true, None));
        b.close();
        let vars = PlaceVars::set(&[("GRIMOIRE_PLACE_DOCUMENTS", "Document")]);
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, show: 1, ..Default::default() }));
        assert!(b.go(StoragePath::root()));
        assert_eq!(why(&mut b, "documents"), (false, only));
        assert_eq!(why(&mut b, "Document"), (false, only));
        assert!(b.go(sp("documents")));
        assert_eq!(why(&mut b, "Books"), (false, only));
        assert_eq!(why(&mut b, "dictionaries"), (false, only));
        assert!(b.go(sp("Document")));
        assert_eq!(why(&mut b, "Mine"), (false, only));
        b.close();
        drop(vars);
    }

    struct PlaceVars;

    impl PlaceVars {
        fn set(vars: &[(&str, &str)]) -> PlaceVars {
            for (k, v) in vars {
                std::env::set_var(k, v);
            }
            PlaceVars
        }
    }

    impl Drop for PlaceVars {
        fn drop(&mut self) {
            for k in ["GRIMOIRE_PLACE_DOCUMENTS", "GRIMOIRE_PLACE_DOWNLOADS", "GRIMOIRE_PLACE_FONTS"] {
                std::env::remove_var(k);
            }
        }
    }

    // Off the Kindle a storage that names its folders otherwise gives Documents, Downloads and the Kindle's fonts the
    // folders GRIMOIRE_PLACE_DOCUMENTS, GRIMOIRE_PLACE_DOWNLOADS and GRIMOIRE_PLACE_FONTS name: the same labels and
    // runner names, their own folders (a folder of the Kindle's name is then a folder like any other, in Go to by its
    // name); set empty, no such place, whatever is at the root. A value that is no one name is no place either, and
    // unset the Kindle's names are back.
    #[test]
    fn the_storage_roots_places_take_the_folders_their_variables_name() {
        let (base, _g) = storage("placevars");
        for d in ["Document/Books", "Download", "documents", "fonts", "Notes"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        std::fs::write(format!("{base}/fonts/Kindle.otf"), b"x").unwrap();
        i18n_set("en");
        let prefs = FilesPrefs { card: true, ..Default::default() };
        let vars = PlaceVars::set(&[("GRIMOIRE_PLACE_DOCUMENTS", "Document"), ("GRIMOIRE_PLACE_DOWNLOADS", "Download"), ("GRIMOIRE_PLACE_FONTS", "")]);
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), prefs));
        assert_eq!(row_names(&b), ["Import", "documents", "Downloads", "Trash", "All storage"]);
        let labels: Vec<String> = b.rows.iter().map(|r| b.row_label(r)).collect();
        assert_eq!(labels[1..3], ["Documents", "Downloads"]);
        assert_eq!(b.row_sub(&b.rows[1]), "Document");
        assert_eq!(b.row_sub(&b.rows[2]), "Download");
        assert!(b.go(sp("Document/Books")));
        assert_eq!(b.crumbs(), "Files > Documents > Books");
        // Go to: Document once, as the Documents place; the Kindle's names are folders by their own names
        let rows = goto_rows(&mut b);
        assert_eq!(rows, ["Home: Notebooks", "Import", "Documents", "Downloads", "Trash", "All storage", "documents", "fonts", "Notes", "Set as home", "Cancel"]);
        assert!(b.goto[1].1 == sp("Document") && b.goto[1].3);
        assert!(b.goto[5].1 == sp("documents") && !b.goto[5].3);
        // the picks: no Kindle fonts row where the variable says there is none
        let mut p = Browser::default();
        assert!(p.open(PickSpec::font(), prefs));
        assert_eq!(row_names(&p), ["documents", "Downloads", "All storage"]);
        assert_eq!(p.row_sub(&p.rows[0]), "Document");
        assert!(p.open(PickSpec::import(), prefs));
        assert_eq!(row_names(&p), ["Import", "documents", "Downloads", "All storage"]);
        // a value that is no one name: no place
        for bad in ["Document/Books", ".", ".."] {
            std::env::set_var("GRIMOIRE_PLACE_DOWNLOADS", bad);
            assert!(p.open(PickSpec::import(), prefs));
            assert_eq!(row_names(&p), ["Import", "documents", "All storage"], "{bad}");
        }
        // unset: the Kindle's names
        drop(vars);
        assert!(p.open(PickSpec::font(), prefs));
        assert_eq!(row_names(&p), ["Kindle fonts", "documents", "All storage"]);
        assert_eq!(p.row_sub(&p.rows[1]), "documents");
    }

    // Grimoire's folder two levels down in the storage (Shelf/Grimoire): the Go to sheet leaves out only what a place
    // is, never the folder that holds Grimoire's, which is listed by its name as any other top folder; Grimoire's
    // places are in its folder there.
    #[test]
    fn the_go_to_sheet_keeps_the_folder_that_holds_grimoires() {
        let (base, _g) = storage("deepgoto");
        let root = format!("{base}/Shelf/Grimoire");
        std::fs::create_dir_all(format!("{root}/import")).unwrap();
        assert_eq!(store_init(&root), 0);
        std::fs::remove_dir_all(format!("{base}/grimoire")).unwrap();
        for d in ["Shelf/Books", "documents", "Notes"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        i18n_set("en");
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert_eq!(b.rows[0].path, sp("Shelf/Grimoire/import"));
        assert!(b.go(sp("documents")));
        assert_eq!(goto_rows(&mut b), ["Home: Notebooks", "Import", "Documents", "Trash", "All storage", "Notes", "Shelf", "Set as home", "Cancel"]);
        let shelf = b.goto.iter().find(|g| g.0 == "Shelf").unwrap();
        assert!(shelf.1 == sp("Shelf") && !shelf.3);
        assert!(b.go(sp("Shelf")));
        assert_eq!(row_names(&b), ["Books", "Grimoire"]);
        assert!(b.go(sp("Shelf/Grimoire/import")));
        assert_eq!(b.crumbs(), "Files > Import");
    }

    // Both at once, the layout of a platform whose data root sits inside a larger storage: the Documents place's
    // folder holds Grimoire's (GRIMOIRE_PLACE_DOCUMENTS=Document, Grimoire's folder Document/Grimoire). Go to lists
    // that folder once, as the Documents place, and neither it nor Grimoire's folder as a top row, in Files and in a
    // pick; Grimoire's places are in its folder there, and the Documents place lists Grimoire's folder as a folder.
    // Without a Documents place the folder that holds Grimoire's is in Go to by its name.
    #[test]
    fn the_documents_place_may_hold_grimoires_folder() {
        let (base, _g) = storage("docholds");
        let root = format!("{base}/Document/Grimoire");
        std::fs::create_dir_all(format!("{root}/import")).unwrap();
        assert_eq!(store_init(&root), 0);
        std::fs::remove_dir_all(format!("{base}/grimoire")).unwrap();
        for d in ["Document/Books", "Notes"] {
            std::fs::create_dir_all(format!("{base}/{d}")).unwrap();
        }
        i18n_set("en");
        let _vars = PlaceVars::set(&[("GRIMOIRE_PLACE_DOCUMENTS", "Document")]);
        let prefs = FilesPrefs { card: true, ..Default::default() };
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), prefs));
        assert_eq!(row_names(&b), ["Import", "documents", "Trash", "All storage"]);
        assert_eq!(b.rows[0].path, sp("Document/Grimoire/import"));
        assert_eq!(b.rows[1].path, sp("Document"));
        assert!(b.go(sp("Notes")));
        assert_eq!(goto_rows(&mut b), ["Home: Notebooks", "Import", "Documents", "Trash", "All storage", "Notes", "Set as home", "Cancel"]);
        assert!(b.goto[1].1 == sp("Document") && b.goto[1].3);
        assert!(b.go(sp("Document")));
        assert_eq!(b.crumbs(), "Files > Documents");
        assert_eq!(row_names(&b), ["Books", "Grimoire"]);
        assert!(b.go(sp("Document/Grimoire/import")));
        assert_eq!(b.crumbs(), "Files > Import");
        // a pick's Go to: the same, with the pick's places
        let mut p = Browser::default();
        assert!(p.open(PickSpec::import(), prefs));
        p.open_goto();
        let names: Vec<&str> = p.goto.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(names, ["Import", "Documents", "All storage", "Notes"]);
        // no Documents place (set empty): the folder that holds Grimoire's is a top folder by its name
        std::env::set_var("GRIMOIRE_PLACE_DOCUMENTS", "");
        assert!(b.open(PickSpec::place(), prefs));
        assert!(b.go(sp("Notes")));
        assert_eq!(goto_rows(&mut b), ["Home: Notebooks", "Import", "Trash", "All storage", "Document", "Notes", "Set as home", "Cancel"]);
    }

    // ---- selection (2.4, issue #481) ----

    fn probe_of(b: &Browser, key: &str) -> String {
        let mut out = String::new();
        assert!(b.probe(2480, key, &mut out), "{key}");
        out
    }

    // Only the rows Files may act on can be selected (issue #481): inside Grimoire's folders for the user's files, a
    // file or folder whose card offers Rename and Delete (and Select); not a link, nothing in documents, nothing in a
    // pick. A tap on another row says why, as its card does (#476). The header offers Select where a row can be
    // selected; a card's Select begins with its row. Select all takes every row that can be, on every screen, and then
    // reads Select none. The selection is kept across the screens, and ends with Done, Back, or another folder.
    #[test]
    fn only_the_rows_files_may_act_on_are_selected() {
        let (base, _g) = storage("select");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(format!("{ph}/Trip")).unwrap();
        for k in 0..20 {
            std::fs::write(format!("{ph}/p{k:02}.jpg"), b"jpg").unwrap();
        }
        std::os::unix::fs::symlink("p00.jpg", format!("{ph}/link.jpg")).unwrap();
        std::fs::create_dir_all(format!("{base}/documents")).unwrap();
        std::fs::write(format!("{base}/documents/a.pdf"), b"%PDF-1.4\n").unwrap();
        std::fs::create_dir_all(format!("{base}/Downloads")).unwrap();
        std::fs::write(format!("{base}/Downloads/b.pdf"), b"%PDF-1.4\n").unwrap();
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, show: 1, ..Default::default() }));
        // the storage's Downloads: nothing to select, so no Select in the header
        assert!(b.go(sp("Downloads")));
        b.draw(&mut a);
        assert!(b.point("select").is_none() && !b.any_selectable());
        assert_eq!(card_named(&mut b, "b.pdf").1, ["Import as notebook", "Use as template", "Cancel"]);
        b.card = None;
        // documents (2.4, issue #484): Select in the header
        assert!(b.go(sp("documents")));
        b.draw(&mut a);
        assert!(b.point("select").is_some() && b.any_selectable());
        // grimoire/photos: Select in the header, and on each card; a card's Select begins with its row
        assert!(b.go(sp("grimoire/photos")));
        b.draw(&mut a);
        assert!(b.point("select").is_some() && b.point("newtext").is_some());
        let (_, rows) = card_named(&mut b, "p03.jpg");
        assert_eq!(rows, ["Use as template", "Rename", "Delete", "Select", "Cancel"]);
        b.draw(&mut a);
        let sel = b.point("card.select").expect("the card's Select");
        tap_at(&mut b, &mut a, sel, now_ms(), 0);
        assert!(b.selecting() && b.card.is_none());
        assert_eq!(probe_of(&b, "selected.names"), "p03.jpg");
        // while selecting: no Select, no New text note, no "..."; Back is drawn even at home, and leaves the selection
        assert!(b.point("select").is_none() && b.point("newtext").is_none() && b.point("more.1").is_none());
        assert_eq!(probe_of(&b, "bar"), "1 selected|Select all|Delete|Done");
        let per = b.per_page(a.h);
        let marks = probe_of(&b, "marks");
        assert_eq!(marks.len(), per);
        assert!(marks.starts_with("o-ooox") && marks.chars().all(|m| "ox-".contains(m)), "{marks}");
        // a tap on a row selects it, again lets it go: the row and the bar refreshed alone
        let p05 = b.point("item.p05.jpg").expect("p05 on screen");
        app_flush(&mut a);
        tap_at(&mut b, &mut a, p05, now_ms(), 0);
        assert_eq!(probe_of(&b, "selected.names"), "p03.jpg|p05.jpg");
        assert!(a.dirty.y >= b.path_bar.y - u(10.0) && a.dirty.y + a.dirty.h < a.h - u(170.0), "the bar down to the row: {:?}", a.dirty);
        app_flush(&mut a);
        tap_at(&mut b, &mut a, p05, now_ms(), 0);
        assert_eq!(probe_of(&b, "selected.names"), "p03.jpg");
        // a hold is a tap: no card while selecting
        let tr_ = b.point("item.Trip").expect("Trip");
        let ev = |type_| InEvent { type_, x: tr_.0, y: tr_.1, ..Default::default() };
        b.pointer(&mut a, 0, &ev(InType::TouchDown), true);
        b.pressed_at = now_ms().wrapping_sub(HOLD_MS + 10);
        assert!(!b.hold_check(&mut a, now_ms()) && b.card.is_none());
        b.pointer(&mut a, 2, &ev(InType::TouchUp), true);
        assert_eq!(probe_of(&b, "selected.names"), "Trip|p03.jpg", "the folder is selected, not entered");
        assert_eq!(b.at, Some(sp("grimoire/photos")));
        // the link is listed (Show all) and cannot be selected: its tap says why
        let link = row_of(&b, "link.jpg");
        assert_eq!(b.select_toggle(link), Err(Some("Files does not delete a link.")));
        // the selection is kept across the screens; Select all takes every row that can be, on all of them
        b.turn(true, a.h);
        b.draw(&mut a);
        let last = row_of(&b, "p19.jpg");
        assert_eq!(b.select_toggle(last), Ok(true));
        b.turn(false, a.h);
        assert_eq!(b.selected_count(), 3);
        b.select_all_or_none();
        assert_eq!(b.selected_count(), 21, "Trip and the 20 photos, not the link");
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "21 selected|Select none|Delete|Done");
        b.select_all_or_none();
        assert_eq!(b.selected_count(), 0);
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "0 selected|Select all|[Delete]|Done");
        assert!(b.point("sel.delete").is_none(), "nothing selected: no Delete");
        // Done ends it; Back too; and another folder
        let done = b.point("sel.done").unwrap();
        tap_at(&mut b, &mut a, done, now_ms(), 0);
        assert!(!b.selecting());
        b.select_begin(Some(row_of(&b, "p01.jpg")));
        assert!(b.back(&mut a) && !b.selecting() && b.at == Some(sp("grimoire/photos")), "Back leaves the selection first");
        b.select_begin(Some(row_of(&b, "p01.jpg")));
        assert!(b.go(sp("grimoire/photos/Trip")) && !b.selecting());
        // documents (2.4, issue #484): its rows are selected as Grimoire's folders' are
        assert!(b.go(sp("documents")));
        b.select_begin(None);
        assert_eq!(b.select_toggle(0), Ok(true));
        // the storage's Downloads: a row that cannot be selected says what its card says
        assert!(b.go(sp("Downloads")));
        b.select_begin(None);
        assert_eq!(b.select_toggle(0), Err(Some("Files deletes only in Documents and in Grimoire's folders for your files.")));
        // a pick never selects
        let mut p = Browser::default();
        assert!(p.open_pick(PickSpec::import()));
        assert!(p.go(sp("grimoire/photos")));
        p.select_begin(None);
        assert!(!p.selecting() && !p.rows.iter().any(|r| p.selectable(r)));
        canvas_free(&mut a.screen);
    }

    // Delete on several (issue #481): one question for all of them ("Delete 4 items?"), then each item through the
    // card's own path, one after another, a slice a tick (one item each here): what an import holds stays, as does an
    // item changed since it was selected and a font Settings names; the rest go to the trash. One toast with how many
    // went and why the others did not, by count; the log has counts only. The folder is read again (an item changed),
    // the selection ends.
    #[test]
    fn delete_several_counts_what_stayed_and_why() {
        let (base, _g) = storage("seldelete");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(format!("{ph}/Album")).unwrap();
        std::fs::create_dir_all(format!("{ph}/Trip")).unwrap();
        for n in ["a.jpg", "b.jpg", "c.jpg"] {
            std::fs::write(format!("{ph}/{n}"), b"jpg").unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        // (the rows on screen have their stats, as the ticks read them: Select all keeps each one's)
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        b.select_begin(None);
        b.select_all_or_none();
        assert_eq!(probe_of(&b, "selected.names"), "Album|Trip|a.jpg|b.jpg|c.jpg");
        // the question: how many, and where they go; nothing moved yet
        b.draw(&mut a);
        let del = b.point("sel.delete").expect("Delete");
        tap_at(&mut b, &mut a, del, now_ms(), 0);
        assert_eq!(probe_of(&b, "card"), "delete");
        let c = b.card.clone().unwrap();
        let (title, rows) = b.card_lines(&c);
        assert_eq!(title, "Delete 5 items?");
        assert_eq!(rows.iter().map(|r| r.3.as_str()).collect::<Vec<_>>(), ["Delete (moves them to grimoire/trash)", "Keep them"]);
        assert_eq!(names_in(&ph).len(), 5);
        // Keep them: nothing moved, still selected
        b.card = None;
        assert_eq!(b.selected_count(), 5);
        // meanwhile: an import holds Album, another file takes c.jpg's name (a new inode, as a writer over USB puts
        // one), and Trip holds the font Settings names (by its folder)
        crate::bgjob::bg_test_hold(true);
        bg_queue(BgKind::ImportFolder, None, Some("grimoire/photos/Album"), 0.0, false);
        std::fs::write(format!("{ph}/c.new"), b"another picture").unwrap();
        std::fs::rename(format!("{ph}/c.new"), format!("{ph}/c.jpg")).unwrap();
        b.fonts_named = ["Trip/Mine.ttf".to_string(), String::new()];
        std::fs::create_dir_all(format!("{base}/grimoire/fonts/Trip")).unwrap();
        std::fs::write(format!("{base}/grimoire/fonts/Trip/Mine.ttf"), b"ttf").unwrap();
        // (a font in use in this folder's terms: Trip here is not grimoire/fonts/Trip, so it goes)
        assert!(b.batch_begin(BatchAct::Trash));
        assert!(b.card.is_none() && probe_of(&b, "batch") == "1");
        let mut steps = 0;
        while !b.batch_step(0) {
            steps += 1;
            assert_eq!(b.batch.as_ref().unwrap().next, steps, "one item a slice");
        }
        assert_eq!(steps, 4);
        let said = b.batch_end();
        crate::bgjob::bg_test_hold(false);
        assert_eq!(said, "Moved 3 of 5 items to grimoire/trash. 1 is in use by an import. 1 changed since it was listed.");
        assert!(!b.selecting() && b.batch.is_none());
        b.list_now();
        assert_eq!(row_names(&b), ["Album", "c.jpg"]);
        assert_eq!(names_in(&format!("{base}/grimoire/trash")).iter().filter(|n| n.starts_with("files-")).count(), 3);
        // a font in use, in grimoire/fonts: it stays, and the others go; no item changed, so the rows follow at once
        let fo = format!("{base}/grimoire/fonts");
        std::fs::write(format!("{fo}/Other.ttf"), b"ttf").unwrap();
        assert!(b.go(sp("grimoire/fonts")));
        b.select_begin(None);
        b.select_all_or_none();
        assert_eq!(probe_of(&b, "selected.names"), "Trip|Other.ttf");
        assert!(b.batch_begin(BatchAct::Trash));
        while !b.batch_step(0) {}
        assert_eq!(b.batch_end(), "Moved 1 of 2 items to grimoire/trash. 1 is a font in use.");
        assert_eq!(row_names(&b), ["Trip"], "the rows follow without reading the folder again");
        // all of them: one line; one item: what its card says
        assert!(b.go(sp("grimoire/photos")));
        b.select_begin(None);
        b.select_all_or_none();
        b.draw(&mut a);
        assert!(b.batch_begin(BatchAct::Trash));
        while !b.batch_step(0) {}
        assert_eq!(b.batch_end(), "Moved 2 items to grimoire/trash");
        std::fs::write(format!("{ph}/d.jpg"), b"jpg").unwrap();
        b.relist(now_ms());
        b.select_begin(Some(row_of(&b, "d.jpg")));
        assert!(b.batch_begin(BatchAct::Trash));
        assert!(b.batch_step(BATCH_SLICE_MS));
        assert_eq!(b.batch_end(), "Moved to grimoire/trash");
        canvas_free(&mut a.screen);
    }

    // The toasts of a batch (issue #481): one item says what its card would have; several, how many went, then one
    // sentence for each reason others did not, counts only.
    #[test]
    fn a_batchs_toast_counts_and_never_names() {
        i18n_set("en");
        let t = |done, busy, changed, in_use, failed| Tally { done, busy, changed, in_use, failed, nothing: 0, left: 0 };
        let tr_ = "grimoire/trash";
        assert_eq!(Browser::batch_said(BatchAct::Trash, 1, &t(0, 1, 0, 0, 0), Some("Importing now."), None, tr_), "Importing now.");
        assert_eq!(Browser::batch_said(BatchAct::Trash, 1, &t(1, 0, 0, 0, 0), None, None, tr_), "Moved to grimoire/trash");
        assert_eq!(Browser::batch_said(BatchAct::Trash, 7, &t(7, 0, 0, 0, 0), None, None, tr_), "Moved 7 items to grimoire/trash");
        assert_eq!(
            Browser::batch_said(BatchAct::Trash, 9, &t(0, 2, 3, 1, 3), None, None, tr_),
            "Moved 0 of 9 items to grimoire/trash. 2 are in use by an import. 3 changed since they were listed. 1 is a font in use. 3 could not be moved."
        );
        assert_eq!(Browser::batch_said(BatchAct::Restore, 1, &t(1, 0, 0, 0, 0), None, Some("grimoire/photos"), tr_), "Restored to grimoire/photos.");
        assert_eq!(Browser::batch_said(BatchAct::Restore, 3, &t(3, 0, 0, 0, 0), None, Some("School"), tr_), "Restored 3 items.");
        assert_eq!(Browser::batch_said(BatchAct::Restore, 3, &t(2, 0, 0, 0, 1), None, None, tr_), "Restored 2 of 3 items. 1 could not be restored.");
        let nothing = Tally { nothing: 1, ..Default::default() };
        assert_eq!(Browser::batch_said(BatchAct::Restore, 1, &nothing, None, None, tr_), "");
        // (the counts add up: an entry that held nothing to put back is gone from the trash with the ones put back,
        // its item never having left its folder; the items a stopped batch did not reach stay, with the failed)
        let t2 = Tally { done: 2, nothing: 1, ..Default::default() };
        assert_eq!(Browser::batch_said(BatchAct::Restore, 3, &t2, None, None, tr_), "Restored 3 items.");
        let t3 = Tally { done: 2, nothing: 1, failed: 1, changed: 1, ..Default::default() };
        assert_eq!(
            Browser::batch_said(BatchAct::Restore, 5, &t3, None, None, tr_),
            "Restored 3 of 5 items. 1 changed since it was listed. 1 could not be restored."
        );
        let stopped = Tally { done: 2, busy: 1, left: 3, ..Default::default() };
        assert_eq!(
            Browser::batch_said(BatchAct::Trash, 6, &stopped, None, None, tr_),
            "Moved 2 of 6 items to grimoire/trash. 1 is in use by an import. 3 could not be moved."
        );
    }

    // In the Trash place (issue #481): every entry can be selected (Empty trash deletes any it lists), Restore is
    // offered when every entry selected is one a card restores (not a page), and puts them back at once, a notebook
    // told to the host; Delete for good asks first, with how many and their size, then asks Empty trash's job for
    // those entries alone, and the selection ends.
    #[test]
    fn the_trash_restores_several_and_deletes_some_for_good() {
        let (base, _g) = storage("seltrash");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/trash")).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), vec![b'b'; 3000]).unwrap();
        std::fs::write(format!("{ph}/hill.jpg"), vec![b'h'; 2000]).unwrap();
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Gamma", "", PAPER_BLANK, &mut nb), 0);
        let id = nb.id.as_str().to_string();
        assert_eq!(store_delete(&id), 0);
        std::fs::write(format!("{base}/grimoire/trash/{id}-p3-1790000500"), vec![b'p'; 1024]).unwrap();
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        b.select_begin(None);
        b.select_all_or_none();
        assert!(b.batch_begin(BatchAct::Trash));
        while !b.batch_step(BATCH_SLICE_MS) {}
        assert_eq!(b.batch_end(), "Moved 2 items to grimoire/trash");
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.rows.len(), 4);
        b.select_begin(None);
        b.select_all_or_none();
        assert_eq!(b.selected_count(), 4, "every entry, the page too");
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "4 selected|Select none|[Restore]|Delete for good|Done", "a page cannot be restored");
        let page = b.rows.iter().position(|r| r.trash.as_ref().is_some_and(|t| t.kind == TrashKind::Page)).unwrap();
        assert_eq!(b.select_toggle(page), Ok(false));
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "3 selected|Select all|Restore|Delete for good|Done");
        let restore = b.point("sel.restore").expect("Restore");
        let r = tap_at(&mut b, &mut a, restore, now_ms(), 0);
        assert_eq!(r, BrowserResult::NotebookBack(id.clone()), "the host reads the Library again");
        assert!(!b.selecting());
        assert_eq!(b.rows.len(), 1, "the page alone is left");
        assert_eq!(std::fs::read(format!("{ph}/beach.jpg")).unwrap().len(), 3000);
        assert_eq!(std::fs::read(format!("{ph}/hill.jpg")).unwrap().len(), 2000);
        assert!(std::path::Path::new(&format!("{base}/grimoire/notebooks/{id}")).is_dir());
        // Delete for good: its question says how many and how much, then the job is asked for that entry alone
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        b.select_begin(Some(0));
        b.draw(&mut a);
        let purge = b.point("sel.purge").expect("Delete for good");
        tap_at(&mut b, &mut a, purge, now_ms(), 0);
        assert_eq!(probe_of(&b, "card"), "purge");
        assert_eq!(probe_of(&b, "card.details"), "Delete for good?");
        assert_eq!(probe_of(&b, "card.text"), "1 entry (1 KB) will be deleted for good.");
        assert_eq!(probe_of(&b, "card.rows"), "Delete for good|Cancel");
        crate::bgjob::bg_test_hold(true);
        assert!(b.sel_purge_confirm());
        assert!(!b.selecting() && bg_kind_count(BgKind::EmptyTrash) == 1);
        b.draw(&mut a);
        assert!(b.point("select").is_none(), "nothing to select while the job is at work");
        crate::bgjob::bg_test_hold(false);
        canvas_free(&mut a.screen);
    }

    // The selection bar and the marks fit (issue #481): upright and sideways, in the Trash place (its four chips) and
    // elsewhere, every chip inside the bar and clear of the next, the count with room of its own; a row's check box
    // inside its row, a tile's inside its tile.
    #[test]
    fn the_selection_bar_and_its_marks_fit() {
        let (base, _g) = storage("selfit");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/trash/files-20261201-000000-0001")).unwrap();
        std::fs::write(format!("{ph}/beach.jpg"), b"jpg").unwrap();
        i18n_set("en");
        assert_eq!(font_init(), 0);
        ui_init(300.0);
        for (w, h) in [(1860, 2480), (2480, 1860)] {
            let mut a = App { w, h, dpi: 300.0, ..Default::default() };
            assert_eq!(canvas_init(&mut a.screen, w, h), 0);
            for (folder, chips) in [("grimoire/photos", 3), ("grimoire/trash", 4)] {
                for view in [0, 1] {
                    let mut b = Browser::default();
                    assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
                    b.set_view(view);
                    assert!(b.go(sp(folder)));
                    for _ in 0..16 {
                        b.work(h, now_ms());
                    }
                    b.select_begin(Some(0));
                    b.draw(&mut a);
                    let at = format!("{w}x{h} {folder} view {view}");
                    let bar: Vec<Rect> = b.hits.h.iter().filter(|x| (B_SEL_ALL..=B_SEL_DONE).contains(&x.id)).map(|x| x.r).collect();
                    assert_eq!(b.sel_drawn.len(), chips + 1, "{at}: {:?}", b.sel_drawn);
                    assert!(bar.iter().all(|r| rect_contains_rect(b.path_bar, *r)), "{at}");
                    for (i, r) in bar.iter().enumerate() {
                        assert!(bar.iter().skip(i + 1).all(|q| !rect_overlaps(*r, *q)), "{at}");
                    }
                    let first = bar.iter().map(|r| r.x).min().unwrap();
                    assert!(first - b.path_bar.x >= font_measure(FontFace::Bold, ui_small_size(), "1 selected"), "{at}: the count's room");
                    assert_eq!(probe_of(&b, "marks").chars().next(), Some('x'), "{at}");
                }
            }
            canvas_free(&mut a.screen);
        }
    }

    // Selecting refreshes nothing at rest (2.4, issue #481, the review's). Ticks while selecting, in the Trash place
    // (whose path bar Empty trash's tick drew again at every tick once the selection bar was in its place: a Ui a
    // tick, and every 30th of them the cleaning Full) and in another folder, dirty nothing once the rows are in. The
    // bar is drawn again when what it shows changes, and then only: the trash's size read again greys Delete for good
    // until it is known, and the tick that knows it draws the bar.
    #[test]
    fn selecting_refreshes_nothing_at_rest() {
        let (base, _g) = storage("selquiet");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        std::fs::create_dir_all(format!("{base}/grimoire/trash/files-20261201-000000-0001")).unwrap();
        std::fs::write(format!("{base}/grimoire/trash/20261101-000000-0001-p3-1790000500"), vec![b'p'; 2048]).unwrap();
        for k in 0..5 {
            std::fs::write(format!("{ph}/p{k}.jpg"), b"jpg").unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        for folder in ["grimoire/trash", "grimoire/photos"] {
            let mut b = Browser::default();
            assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
            assert!(b.go(sp(folder)));
            b.draw(&mut a);
            for _ in 0..40 {
                b.tick(&mut a, now_ms());
            }
            a.dirty = RECT_EMPTY;
            b.tick(&mut a, now_ms());
            assert!(rect_is_empty(a.dirty), "{folder}: at rest before: {:?}", a.dirty);
            b.select_begin(Some(0));
            b.draw(&mut a);
            for k in 0..5 {
                a.dirty = RECT_EMPTY;
                b.tick(&mut a, now_ms());
                assert!(rect_is_empty(a.dirty), "{folder}: tick {k} while selecting: {:?}", a.dirty);
            }
            if folder == "grimoire/trash" {
                assert_eq!(probe_of(&b, "bar"), "1 selected|Select all|Restore|Delete for good|Done");
                b.sizes_again();
                b.draw(&mut a);
                assert_eq!(probe_of(&b, "bar"), "1 selected|Select all|Restore|[Delete for good]|Done");
                let mut drawn = 0;
                for _ in 0..40 {
                    a.dirty = RECT_EMPTY;
                    b.tick(&mut a, now_ms());
                    drawn += usize::from(rect_overlaps(a.dirty, b.path_bar));
                }
                assert_eq!(drawn, 1, "the bar drawn again once, as the size came");
                assert_eq!(probe_of(&b, "bar"), "1 selected|Select all|Restore|Delete for good|Done");
            }
        }
        canvas_free(&mut a.screen);
    }

    // Select all holds each item with its stat as it is when tapped (the review's): the rows on screens never shown
    // are read then (past SEL_SCAN_FIRST_MS in the ticks, Delete grey until done and the bar drawn again once it is), so
    // a file put in an item's place before Delete is not taken for it, nor a link put there: each counts as changed,
    // and stays where it is.
    #[test]
    fn select_all_holds_each_item_as_it_was() {
        let (base, _g) = storage("selall");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        for k in 1..=30 {
            std::fs::write(format!("{ph}/p{k:02}.jpg"), b"jpg").unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        b.draw(&mut a);
        assert!(b.rows.iter().filter(|r| r.stat.is_some()).count() < 30, "the later screens' stats not read yet");
        b.select_begin(None);
        b.select_all_or_none();
        assert!(b.sel_scan.is_none() && b.sel.as_ref().unwrap().values().all(|s| s.is_some()), "read as Select all is tapped");
        // read in slices: Delete waits, and the bar is drawn again once every item has its stat
        for v in b.sel.as_mut().unwrap().values_mut() {
            *v = None;
        }
        for r in b.rows.iter_mut() {
            r.stat = None;
            r.stat_tried = false;
        }
        b.sel_scan = Some(0);
        assert!(!b.sel_scan_step(0) && b.sel_scan == Some(1), "a row a slice at the least");
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "30 selected|Select none|[Delete]|Done");
        assert_eq!(b.sel_delete_ask(RECT_EMPTY), Ok(false));
        assert!(!b.batch_begin(BatchAct::Trash));
        a.dirty = RECT_EMPTY;
        b.tick(&mut a, now_ms());
        assert!(b.sel_scan.is_none() && b.sel.as_ref().unwrap().values().all(|s| s.is_some()));
        assert!(rect_overlaps(a.dirty, b.path_bar), "the bar drawn again: {:?}", a.dirty);
        assert_eq!(probe_of(&b, "bar"), "30 selected|Select none|Delete|Done");
        // a new file in p28's place (a screen never shown), a link in p05's
        std::fs::write(format!("{ph}/p28.new"), b"another").unwrap();
        std::fs::rename(format!("{ph}/p28.new"), format!("{ph}/p28.jpg")).unwrap();
        std::fs::remove_file(format!("{ph}/p05.jpg")).unwrap();
        std::os::unix::fs::symlink("p06.jpg", format!("{ph}/p05.jpg")).unwrap();
        assert!(b.batch_begin(BatchAct::Trash));
        while !b.batch_step(BATCH_SLICE_MS) {}
        assert_eq!(b.batch_end(), "Moved 28 of 30 items to grimoire/trash. 2 changed since they were listed.");
        let mut stayed = names_in(&ph);
        stayed.sort();
        assert_eq!(stayed, ["p05.jpg", "p28.jpg"]);
        assert!(std::fs::symlink_metadata(format!("{ph}/p05.jpg")).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(format!("{ph}/p28.jpg")).unwrap(), b"another");
        canvas_free(&mut a.screen);
    }

    // Files left while a batch is at work (the review's): `batch_leave`, the host's every way out, ends it with the
    // App's part. Meanwhile nothing a finger or a key does acts, and the chips are grey but Stop; its staying notice comes once
    // it has gone on for a second. Left, a batch that would take long goes on for at most BATCH_LEAVE_MS more and
    // stops, the items not reached left where they were and counted in its toast; its notice is gone, and home, the
    // folder it trashed first, is Notebooks in settings.ini at once. A Restore left puts its notebook to the host.
    #[test]
    fn leaving_files_mid_batch_ends_it_with_the_app() {
        let (base, _g) = storage("selleave");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(format!("{ph}/Trip")).unwrap();
        for k in 1..=12 {
            std::fs::write(format!("{ph}/q{k:02}.jpg"), b"jpg").unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        b.home = files_home("grimoire/photos/Trip");
        a.settings.home.set(&b.home.value());
        assert!(b.go(sp("grimoire/photos")));
        b.draw(&mut a);
        b.select_begin(None);
        b.select_all_or_none();
        assert!(b.batch_begin(BatchAct::Trash));
        b.batch.as_mut().unwrap().item_ms = 200;
        // a tick's slice (one item: Trip, the rows' first), a second after it began: the staying notice
        let began = b.batch.as_ref().unwrap().began;
        b.batch_tick(&mut a, began.wrapping_add(1500));
        assert_eq!(app_notice_asked(&a, NoticeKey::Batch), "Moving to the trash: 1 of 13...");
        // nothing a finger or a key does acts meanwhile
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "13 selected|[Select none]|[Delete]|Stop");
        let row = b.point("item.q03.jpg").expect("q03 on screen");
        assert_eq!(tap_at(&mut b, &mut a, row, now_ms(), 0), BrowserResult::None);
        assert_eq!(b.selected_count(), 13);
        assert!(b.back(&mut a) && b.batch_running() && b.selecting());
        let screen = b.screen;
        b.turn_key(&mut a, true);
        assert_eq!(b.screen, screen);
        assert!(b.swipe_area().is_none());
        // left: a second more at most, then it stops
        let t0 = real_now_ms();
        let r = b.batch_leave(&mut a);
        let spent = real_now_ms().wrapping_sub(t0);
        assert!((BATCH_LEAVE_MS..3000).contains(&spent), "{spent} ms");
        assert_eq!(r, BrowserResult::None);
        assert!(!b.batch_running() && !b.selecting());
        assert_eq!(app_notice_asked(&a, NoticeKey::Batch), "", "its notice gone");
        assert_eq!(a.settings.home.as_str(), Home::Notebooks.value(), "home followed its folder to the trash");
        let left = names_in(&ph).len();
        let moved = 13 - left;
        assert!((5..13).contains(&moved), "{moved} moved");
        assert_eq!(a.toast.as_str(), format!("Moved {moved} of 13 items to grimoire/trash. {left} could not be moved."));
        // a Restore left: what it put back is the host's
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Gamma", "", PAPER_BLANK, &mut nb), 0);
        let id = nb.id.as_str().to_string();
        assert_eq!(store_delete(&id), 0);
        assert!(b.go(sp("grimoire/trash")));
        let gone = b.rows.iter().position(|r| r.trash.as_ref().is_some_and(|t| t.kind == TrashKind::Notebook)).unwrap();
        b.select_begin(Some(gone));
        assert!(b.batch_begin(BatchAct::Restore));
        assert_eq!(b.batch_leave(&mut a), BrowserResult::NotebookBack(id.clone()));
        assert!(std::path::Path::new(&format!("{base}/grimoire/notebooks/{id}")).is_dir());
        canvas_free(&mut a.screen);
    }

    // The bar's Stop (the re-review's): while a batch is at work it is in Done's place, the one chip that takes a tap
    // (a tap that begins elsewhere and ends on it does nothing). Tapped, the batch ends at once, no item more: the items
    // not reached stay where they are, and its toast says how many of how many went and nothing of the rest (kept by
    // choice, not failed), its notice gone and the selection ended, as a batch's end. A Restore stopped says the same.
    #[test]
    fn stop_ends_a_batch_at_once() {
        let (base, _g) = storage("selstop");
        let ph = format!("{base}/grimoire/photos");
        std::fs::create_dir_all(&ph).unwrap();
        for k in 1..=12 {
            std::fs::write(format!("{ph}/s{k:02}.jpg"), b"jpg").unwrap();
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        assert!(b.go(sp("grimoire/photos")));
        b.draw(&mut a);
        b.select_begin(None);
        b.select_all_or_none();
        b.draw(&mut a);
        assert!(b.point("sel.stop").is_none() && b.point("sel.done").is_some(), "Done while no batch is at work");
        assert!(b.batch_begin(BatchAct::Trash));
        b.batch.as_mut().unwrap().item_ms = 200;
        b.batch_tick(&mut a, now_ms());
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "12 selected|[Select none]|[Delete]|Stop");
        let stop = b.point("sel.stop").expect("Stop on the bar");
        let row = b.point("item.s05.jpg").expect("s05 on screen");
        // a tap that begins on a row and ends on Stop: nothing
        let ev = |type_, (x, y): (f32, f32)| InEvent { type_, x, y, t_ms: now_ms(), ..Default::default() };
        b.pointer(&mut a, 0, &ev(InType::TouchDown, row), true);
        assert_eq!(b.pointer(&mut a, 2, &ev(InType::TouchUp, stop), true), BrowserResult::None);
        assert!(b.batch_running());
        assert_eq!(names_in(&ph).len(), 11);
        // Stop: at once, no item more
        app_notice(&mut a, NoticeKey::Batch, "Moving to the trash: 1 of 12...");
        assert_eq!(tap_at(&mut b, &mut a, stop, now_ms(), 0), BrowserResult::None);
        assert!(!b.batch_running() && !b.selecting());
        assert_eq!(names_in(&ph).len(), 11, "no item more");
        assert_eq!(a.toast.as_str(), "Moved 1 of 12 items to grimoire/trash.");
        assert_eq!(app_notice_asked(&a, NoticeKey::Batch), "", "its notice gone");
        // a Restore of the one that went and of three more, stopped after its first slice: "Restored 1 of 4 items."
        for k in 1..=3 {
            let p = format!("{ph}/s{:02}.jpg", k + 1);
            assert!(std::path::Path::new(&p).exists());
            b.select_begin(Some(row_of(&b, &format!("s{:02}.jpg", k + 1))));
            assert!(b.batch_begin(BatchAct::Trash));
            while !b.batch_step(BATCH_SLICE_MS) {}
            b.batch_end();
        }
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        b.draw(&mut a);
        b.select_begin(None);
        b.select_all_or_none();
        assert_eq!(b.selected_count(), 4);
        assert!(b.batch_begin(BatchAct::Restore));
        b.batch.as_mut().unwrap().item_ms = 200;
        b.batch_tick(&mut a, now_ms());
        b.draw(&mut a);
        assert_eq!(probe_of(&b, "bar"), "4 selected|[Select none]|[Restore]|[Delete for good]|Stop");
        let stop = b.point("sel.stop").expect("Stop on the bar");
        b.pointer(&mut a, 0, &ev(InType::TouchDown, stop), true);
        b.pointer(&mut a, 2, &ev(InType::TouchUp, stop), true);
        assert!(!b.batch_running());
        assert_eq!(names_in(&ph).len(), 9);
        assert_eq!(a.toast.as_str(), "Restored 1 of 4 items.");
        canvas_free(&mut a.screen);
    }

    // Restore on several (the review's): each entry checked against its stat as selected, as a card's is; an entry
    // whose folder is gone is tried again after the rest, so a folder put back with it takes it, whatever their order;
    // two notebooks of one name come back as two names, the Library read once; and one that fails is counted.
    #[test]
    fn restore_several_puts_folders_back_first_and_counts_what_failed() {
        let (base, _g) = storage("selrestore");
        let ph = format!("{base}/grimoire/photos");
        let tr_dir = format!("{base}/grimoire/trash");
        std::fs::create_dir_all(format!("{ph}/Trip")).unwrap();
        std::fs::create_dir_all(&tr_dir).unwrap();
        std::fs::write(format!("{ph}/Trip/p1.png"), b"png").unwrap();
        std::fs::write(format!("{ph}/Trip/p2.png"), b"png").unwrap();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let mut nb = NotebookInfo::default();
            assert_eq!(store_create("Gamma", "", PAPER_BLANK, &mut nb), 0);
            ids.push(nb.id.as_str().to_string());
            assert_eq!(store_delete(nb.id.as_str()), 0);
        }
        i18n_set("en");
        let mut a = screen_app();
        #[cfg(feature = "sim")]
        {
            let (mut w, mut h) = (a.w, a.h);
            crate::sim_sdl::display_set_orientation(0, &mut w, &mut h);
        }
        let mut b = Browser::default();
        assert!(b.open(PickSpec::place(), FilesPrefs { card: true, ..Default::default() }));
        // p1 goes to the trash on its own, then Trip (with p2)
        assert!(b.go(sp("grimoire/photos/Trip")));
        b.select_begin(Some(row_of(&b, "p1.png")));
        assert!(b.batch_begin(BatchAct::Trash));
        while !b.batch_step(BATCH_SLICE_MS) {}
        b.batch_end();
        let p1_entry = names_in(&tr_dir).into_iter().find(|n| n.starts_with("files-")).unwrap();
        assert!(b.go(sp("grimoire/photos")));
        b.select_begin(Some(row_of(&b, "Trip")));
        assert!(b.batch_begin(BatchAct::Trash));
        while !b.batch_step(BATCH_SLICE_MS) {}
        b.batch_end();
        // and an entry whose record is gone (its item still in it: an entry with nothing but its record, or nothing
        // at all, is let go of as one that held nothing to put back)
        std::fs::create_dir_all(format!("{tr_dir}/files-20261201-000000-00ff")).unwrap();
        std::fs::write(format!("{tr_dir}/files-20261201-000000-00ff/x.png"), b"png").unwrap();
        assert!(b.go(sp("grimoire/trash")));
        for _ in 0..16 {
            b.work(2480, now_ms());
        }
        assert_eq!(b.rows.len(), 5);
        b.select_begin(None);
        b.select_all_or_none();
        assert!(b.batch_begin(BatchAct::Restore));
        // p1's entry first: its folder is not there yet
        let items = &mut b.batch.as_mut().unwrap().items;
        let k = items.iter().position(|(p, _, _)| p.as_bytes().ends_with(p1_entry.as_bytes())).unwrap();
        let first = items.remove(k);
        items.insert(0, first);
        while !b.batch_step(0) {}
        assert_eq!(b.batch_end(), "Restored 4 of 5 items. 1 could not be restored.");
        let mut back = names_in(&format!("{ph}/Trip"));
        back.sort();
        assert_eq!(back, ["p1.png", "p2.png"], "p1 tried again once Trip was back");
        let mut all = Vec::new();
        store_list(&mut all);
        let mut names: Vec<String> = all.iter().filter(|n| ids.contains(&n.id.as_str().to_string())).map(|n| n.name.as_str().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Gamma", "Gamma 2"]);
        assert!(matches!(b.done.take(), Some(BrowserResult::NotebookBack(ref x)) if ids.contains(x)));
        assert_eq!(names_in(&tr_dir), ["files-20261201-000000-00ff"]);
        canvas_free(&mut a.screen);
    }
}

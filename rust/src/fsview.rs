//! One storage layer (the 2.1 plan, DESIGN.md "One storage layer"; browser.md 8 and 9): the only code that
//! touches the Kindle's storage for the file browser and for every consumer of a user's file. Lane L0 built
//! its reading side: the root, the walk, Grimoire's own folders by identity, StoragePath, zones, the
//! time-sliced listing, stats and free space; the picker (L8) and the PDF import (L5) read through it. Since
//! 2.2 (issue #117) it also writes, inside Grimoire's folders for the user's files only: a rename that never
//! replaces an entry, the trash with its record, restore, and the name rules (the copy job is
//! bgwork_copy.rs). Files' cards call rename and trash, and its Trash place restore and the trash's sizes
//! (browser.rs, issue #144). Since 2.3 (issue #330) the Trash place's Empty trash deletes the entries it listed,
//! inside the trash only, in a background job (`FsStorage::empty_trash`, bgwork_empty.rs).
//!
//! - One root: /mnt/us on the Kindle (when Grimoire's own folder is inside it); elsewhere GRIMOIRE_STORAGE,
//!   a hook compiled out of the Kindle build. Never "/". Off the Kindle four more hooks say what that storage
//!   names otherwise: the folders of Files' three places at its root (GRIMOIRE_PLACE_DOCUMENTS,
//!   GRIMOIRE_PLACE_DOWNLOADS, GRIMOIRE_PLACE_FONTS: `fsview_place_folder`) and more of the system's folders
//!   (GRIMOIRE_STORAGE_SYSTEM, `is_system`).
//! - One walk, no links: each component opened with openat(O_DIRECTORY|O_NOFOLLOW) from the one before, the
//!   file with O_NOFOLLOW, so a link anywhere fails (O_NOFOLLOW covers the last component only; the Scribe's
//!   kernel, 4.9, has no openat2). Each directory must be on the root's device, and none may be Grimoire's
//!   notebooks, a system folder or one of Grimoire's own refused folders (nor, for a pick, its PDFs or trash),
//!   compared by st_dev and st_ino as well as by name: a path spelled differently, which the storage takes for
//!   one of them (another case on a case-insensitive storage, another name of the same folder), cannot reach them.
//! - Zones: lists hide by a deny-list (dot-entries, *.sdr, a name ending in a dot or a space, the system's
//!   folders, Grimoire's own); writes go by an allow-list (what is inside Grimoire's import, templates, photos
//!   and fonts), so safety never depends on the deny-list being complete.
//! - Never a hard delete outside the trash, never an overwrite: delete is a rename into the trash, and every
//!   rename is renameat2(RENAME_NOREPLACE), or where the storage refuses that call (and on the Mac) renameat over a
//!   reservation of the new name made first (an O_EXCL create, or mkdirat), so nothing another writer puts
//!   there is replaced. Each write checks the item is still the one listed (FsStat::same) and that no import
//!   holds it. What is removed for good is removed inside the trash, by Empty trash, never through a link.
//! - Time-sliced: a listing reads names and d_type only (at most 5,000), and stats only the rows asked for,
//!   each in slices of at most 20 ms a tick with the folder kept open between ticks.
//! - Privacy: the log has counts, zones and timings, never a name.

use crate::prelude::*;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// The Kindle's storage, the root of every StoragePath there.
pub const FS_KINDLE_ROOT: &str = "/mnt/us";
/// A StoragePath is shorter than this (a job's path, JOB_PATH_MAX in bgwork_template.rs).
pub const FS_PATH_MAX: usize = 600;
/// A listing stops here ("Showing the first 5,000.").
pub const FS_LIST_MAX: usize = 5000;
/// A slice of listing or stats: at most this long a tick.
pub const FS_SLICE_MS: u32 = 20;
/// A job that writes a lot is refused when less than this would be left after it.
pub const FS_FREE_FLOOR: u64 = 100 << 20;
/// Under this, Files says "Kindle storage nearly full."
pub const FS_FREE_LOW: u64 = 200 << 20;

/// The system's folders at the storage root, never listed or entered (and off the Kindle GRIMOIRE_STORAGE_SYSTEM's:
/// `is_system`).
const SYSTEM: [&[u8]; 9] =
    [b"system", b"extensions", b"koreader", b"mrpackages", b"usbnet", b"libkh", b"linkss", b"linkfonts", b"kindle_hid_passthrough"];
/// Grimoire's folders that are its own business, never listed or entered.
const OWN_REFUSED: [&[u8]; 4] = [b"app", b"notebooks", b"bluetooth", b".cache"];
/// Grimoire's folders a pick never offers from (a mirror PDF, a trashed notebook).
const OWN_NOT_PICKED: [&[u8]; 2] = [b"PDFs", b"trash"];
/// Grimoire's folders that hold the user's files (writes go only to what is inside them). The sticker library (2.4,
/// issue #403): Files renames its stickers and moves them to the trash, and Restore puts them back. `notes` holds the
/// text notes New text note makes (#405).
/// (fork: Snip) the snip library: Files lists snips as pictures, renames and trashes them. // fork: Snip
const OWN_WRITABLE: [&[u8]; 7] = [b"import", b"templates", b"photos", b"fonts", b"stickers", b"notes", b"snips"]; // fork: Snip
/// The Kindle's documents folder at the storage root (2.4, issue #484): what is inside it, at any depth, is renamed and
/// moved to the trash as what is inside Grimoire's folders for the user's files is (`FsStorage::write_zone`); never the
/// folder itself, nor the folders the Kindle keeps in it (`KINDLE_KEPT`).
const DOCUMENTS: &[u8] = b"documents";
/// The folders the Kindle keeps directly in documents, by name in any case: what is inside them is the user's, the
/// folders are the Kindle's.
const KINDLE_KEPT: [&[u8]; 2] = [b"dictionaries", b"Downloads"];
/// The ending of a book's sidecar folder: `Name.sdr` beside `Name.epub`, where the Kindle's reader and KOReader keep
/// its reading data (positions, notes; for some Kindle books part of the book itself).
const SIDECAR: &[u8] = b".sdr";

/// The storage root for the browser: /mnt/us on the Kindle when Grimoire's own folder is inside it; elsewhere
/// GRIMOIRE_STORAGE (an absolute path, not "/"), the simulator's and the tests' hook, compiled out of the Kindle
/// build. None: no storage to browse (the browser shows only Grimoire's folders).
pub fn fsview_root() -> Option<String> {
    #[cfg(feature = "kindle")]
    {
        let r = store_root();
        r.starts_with("/mnt/us/").then(|| FS_KINDLE_ROOT.to_string())
    }
    #[cfg(not(feature = "kindle"))]
    {
        let s = std::env::var("GRIMOIRE_STORAGE").ok()?;
        (s.starts_with('/') && !s.trim_end_matches('/').is_empty()).then_some(s)
    }
}

/// The folder of one of Files' places at the storage root (Documents, Downloads, the Kindle's fonts): `kindle`, the
/// Kindle's name for it; off the Kindle the variable `var`'s when it is set, for a platform whose data root sits
/// inside a larger storage that names these folders otherwise (one name: no "/", not "." or ".."; empty, or no one
/// name, and there is no such place). A hook compiled out of the Kindle build, as GRIMOIRE_STORAGE is.
pub fn fsview_place_folder(var: &str, kindle: &str) -> Option<StoragePath> {
    #[cfg(feature = "kindle")]
    {
        let _ = var;
        StoragePath::root().join(kindle.as_bytes())
    }
    #[cfg(not(feature = "kindle"))]
    {
        use std::os::unix::ffi::OsStrExt;
        match std::env::var_os(var) {
            Some(v) if v.is_empty() => None,
            Some(v) => StoragePath::root().join(v.as_bytes()),
            None => StoragePath::root().join(kindle.as_bytes()),
        }
    }
}

/// Whether the storage has the Kindle's documents folder for Files to write in (2.4, issue #484): the Kindle's build
/// always; off the Kindle while GRIMOIRE_PLACE_DOCUMENTS is unset, as `fsview_place_folder` then names the Kindle's
/// `documents` too. A port that names its own Documents place (a platform whose storage holds a `Documents` of its
/// system's) has no documents zone and no Kindle folders: Files stays read only there until the port decides. Read
/// once, when the storage opens (`FsStorage::open`).
fn kindle_documents() -> bool {
    #[cfg(feature = "kindle")]
    {
        true
    }
    #[cfg(not(feature = "kindle"))]
    {
        std::env::var_os("GRIMOIRE_PLACE_DOCUMENTS").is_none()
    }
}

/// More of the system's folders at the storage root, off the Kindle: GRIMOIRE_STORAGE_SYSTEM's names, separated by
/// "/" (the one byte no name holds; an empty name and one that begins with a dot are left out, a dot-entry being
/// refused anyway). Read once. A hook compiled out of the Kindle build, as GRIMOIRE_STORAGE is.
#[cfg(not(feature = "kindle"))]
fn system_extra() -> &'static [Vec<u8>] {
    static EXTRA: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    EXTRA.get_or_init(|| {
        use std::os::unix::ffi::OsStrExt;
        let v = std::env::var_os("GRIMOIRE_STORAGE_SYSTEM").unwrap_or_default();
        v.as_bytes().split(|&c| c == b'/').filter(|n| n.first().is_some_and(|&c| c != b'.')).map(<[u8]>::to_vec).collect()
    })
}

#[cfg(feature = "kindle")]
fn system_extra() -> &'static [Vec<u8>] {
    &[]
}

/// Whether `n`, a name at the storage root, is one of the system's folders (SYSTEM, and off the Kindle
/// GRIMOIRE_STORAGE_SYSTEM's), in any ASCII case.
fn is_system(n: &[u8]) -> bool {
    SYSTEM.iter().any(|s| eq_nocase(n, s)) || system_extra().iter().any(|s| eq_nocase(n, s))
}

/// A path relative to the storage root, checked: shorter than 600 bytes, no empty, "." or ".." component, no
/// leading or trailing "/", no NUL. Its names are bytes (a name need not be UTF-8). What every job and setting
/// will carry. The empty path is the root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoragePath(Vec<u8>);

impl StoragePath {
    pub fn new(rel: &[u8]) -> Option<StoragePath> {
        if rel.len() >= FS_PATH_MAX || rel.contains(&0) {
            return None;
        }
        if !rel.is_empty() && rel.split(|&c| c == b'/').any(|n| n.is_empty() || n == b"." || n == b"..") {
            return None;
        }
        Some(StoragePath(rel.to_vec()))
    }
    /// The root.
    pub fn root() -> StoragePath {
        StoragePath(Vec::new())
    }
    /// This folder's entry `name` (one component), checked as new is.
    pub fn join(&self, name: &[u8]) -> Option<StoragePath> {
        if name.contains(&b'/') {
            return None;
        }
        let mut v = self.0.clone();
        if !v.is_empty() {
            v.push(b'/');
        }
        v.extend_from_slice(name);
        StoragePath::new(&v)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    /// As text for a screen or a job (a name that is not UTF-8 is shown with U+FFFD).
    pub fn to_string_lossy(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }
    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }
    pub fn components(&self) -> impl Iterator<Item = &[u8]> {
        self.0.split(|&c| c == b'/').filter(|n| !n.is_empty())
    }
    /// Whether the walk takes this path's names wherever it starts (`zone_of`, with none of Grimoire's folders on
    /// the way): no part that begins with a dot, ends in a dot or a space or in `.sdr`, and no system folder's
    /// name first. What is asked of a path before it is kept to be read through the walk later (a widget
    /// package's module, widgetpkg.rs), so that what was accepted can be opened.
    pub fn walked(&self) -> bool {
        zone_of(None, self, false) != FsZone::Refused
    }
    /// Its folder and its last name; None for the root.
    pub fn split_last(&self) -> Option<(StoragePath, &[u8])> {
        if self.0.is_empty() {
            return None;
        }
        Some(match self.0.iter().rposition(|&c| c == b'/') {
            Some(i) => (StoragePath(self.0[..i].to_vec()), &self.0[i + 1..]),
            None => (StoragePath::root(), &self.0[..]),
        })
    }
}

/// What may be done in a place (DESIGN.md 3.5, rule 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsZone {
    /// Grimoire's folders for the user's files: import, templates, photos, fonts (writes only to what is inside)
    Writable,
    /// documents, Downloads, the storage's fonts, the rest: looked at and picked from, never written
    ReadOnly,
    /// never listed or entered: the system's folders, dot-entries, *.sdr, Grimoire's own (and, for a pick,
    /// its PDFs and trash)
    Refused,
}

/// Why a walk stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsErr {
    /// a component is a link
    Link,
    /// a folder on another device than the root
    OtherDevice,
    /// one of Grimoire's own folders (by identity), or a refused zone
    Refused,
    NotFound,
    /// a component that should be a folder is not
    NotDir,
    /// the end is not a regular file (a FIFO, a device, a folder)
    NotFile,
    /// any other errno
    Io(i32),
}

/// A listed entry's kind: from d_type, or from its stat when d_type said nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsKind {
    Dir,
    File,
    /// a link (shown, never entered or opened)
    Link,
    /// a FIFO, a socket, a device
    Other,
    /// d_type said nothing: its stat will tell
    Unknown,
}

/// What a stat says, and what an action compares with the listing before it acts ("File changed.").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FsStat {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime: i64,
    pub mtime_nsec: i64,
    pub mode: u32,
}

impl FsStat {
    fn of(st: &libc::stat) -> FsStat {
        FsStat { dev: st.st_dev as u64, ino: st.st_ino as u64, size: st.st_size as u64, mtime: st.st_mtime as i64, mtime_nsec: st.st_mtime_nsec as i64, mode: st.st_mode as u32 }
    }
    fn kind(&self) -> FsKind {
        match self.mode & libc::S_IFMT as u32 {
            m if m == libc::S_IFDIR as u32 => FsKind::Dir,
            m if m == libc::S_IFREG as u32 => FsKind::File,
            m if m == libc::S_IFLNK as u32 => FsKind::Link,
            _ => FsKind::Other,
        }
    }
    /// The same file as when it was listed: device, inode, size and time (to the nanosecond).
    pub fn same(&self, o: &FsStat) -> bool {
        (self.dev, self.ino, self.size, self.mtime, self.mtime_nsec) == (o.dev, o.ino, o.size, o.mtime, o.mtime_nsec)
    }

    /// The same item as when it was listed, as a write acts on it (Files' Rename and Delete): a file by `same`, a folder
    /// by its device and inode alone, since its size and time change with what is put in it or taken out (issue #476:
    /// a folder whose contents changed after it was listed was refused with "File changed. Try again."). A folder and a
    /// file are never the same item.
    pub fn same_item(&self, o: &FsStat) -> bool {
        let dir = |s: &FsStat| s.kind() == FsKind::Dir;
        if dir(self) || dir(o) {
            return dir(self) && dir(o) && (self.dev, self.ino) == (o.dev, o.ino);
        }
        self.same(o)
    }
}

/// A listed entry: its name's bytes, its kind, and its stat once asked for (rows on screen only).
#[derive(Clone, Debug)]
pub struct FsEntry {
    pub name: Vec<u8>,
    pub kind: FsKind,
    pub stat: Option<FsStat>,
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO)
}

fn eq_nocase(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Whether the zones refuse a path with the name n in it, whatever folder it is in: a dot-name, a name that ends in a
/// dot or a space, and a KOReader sidecar (`.sdr`). The sticker library lists no such name either (stickers.rs).
pub(crate) fn part_refused(n: &[u8]) -> bool {
    n.first() == Some(&b'.') || matches!(n.last(), Some(b'.' | b' ')) || (n.len() >= 4 && eq_nocase(&n[n.len() - 4..], b".sdr"))
}

/// Whether `p` is documents itself or a folder the Kindle keeps in it (`KINDLE_KEPT`), by name in any case: the
/// names a Files card says the Kindle uses (2.4, issue #484; `FsStorage::kindle_folder`, for the Kindle's layout).
fn kindle_folder_path(p: &StoragePath) -> bool {
    let comps: Vec<&[u8]> = p.components().collect();
    match comps.as_slice() {
        [d] => eq_nocase(d, DOCUMENTS),
        [d, k] => eq_nocase(d, DOCUMENTS) && KINDLE_KEPT.iter().any(|n| eq_nocase(k, n)),
        _ => false,
    }
}

/// A book's sidecar name, as the Kindle's reader and KOReader name it: the name before its last dot, then `.sdr`
/// (`Name.sdr` for `Name.epub`, `Name.azw3`, `Name.pdf`, `Name.txt`). None for a name with no extension.
pub(crate) fn sidecar_name(book: &[u8]) -> Option<Vec<u8>> {
    let ext = extension(book)?;
    Some([&book[..book.len() - ext.len() - 1], SIDECAR].concat())
}

/// The zone of a path, given where Grimoire's own folder is (relative to the root). Names compare without
/// regard to ASCII case, as a case-insensitive storage finds them. A part that ends in a dot or a space is
/// refused: no name on the Kindle's storage ends so (vfat drops both), and such a part would name another entry.
/// (The system's folders and Grimoire's own are refused by identity too: `FsStorage::open_dir`.)
fn zone_of(grimoire: Option<&StoragePath>, p: &StoragePath, pick: bool) -> FsZone {
    let comps: Vec<&[u8]> = p.components().collect();
    if comps.iter().any(|n| part_refused(n)) {
        return FsZone::Refused;
    }
    if comps.first().is_some_and(|n| is_system(n)) {
        return FsZone::Refused;
    }
    if let Some(g) = grimoire {
        let gc: Vec<&[u8]> = g.components().collect();
        if !gc.is_empty() && comps.len() > gc.len() && gc.iter().zip(&comps).all(|(a, b)| eq_nocase(a, b)) {
            let n = comps[gc.len()];
            if OWN_REFUSED.iter().any(|s| eq_nocase(n, s)) || (pick && OWN_NOT_PICKED.iter().any(|s| eq_nocase(n, s))) {
                return FsZone::Refused;
            }
            if OWN_WRITABLE.iter().any(|s| eq_nocase(n, s)) {
                return FsZone::Writable;
            }
            // (its settings and lists, in Grimoire's folder itself)
            if comps.len() == gc.len() + 1 && n.len() >= 4 && eq_nocase(&n[n.len() - 4..], b".ini") {
                return FsZone::Refused;
            }
        }
    }
    FsZone::ReadOnly
}

/// The storage, opened once: the root's descriptor and device, and the identity of Grimoire's own folders.
pub struct FsStorage {
    root: OwnedFd,
    dev: u64,
    /// Grimoire's folder relative to the root, when it is inside it
    grimoire: Option<StoragePath>,
    /// (dev, ino) of Grimoire's notebooks, and of its PDFs and trash (refused to a pick)
    notebooks: Option<(u64, u64)>,
    not_picked: Vec<(u64, u64)>,
    /// (dev, ino) of Grimoire's trash, where the writes put what is deleted
    trash: Option<(u64, u64)>,
    /// (dev, ino) of the refused folders that are there as the storage is opened: the system's at the root (SYSTEM,
    /// and GRIMOIRE_STORAGE_SYSTEM's) and Grimoire's own (OWN_REFUSED). The walk refuses them by identity as well as by name, so no other spelling
    /// of a name that the storage takes for one of them reaches it.
    refused: Vec<(u64, u64)>,
    /// (dev, ino) of Grimoire's folder itself, its notebooks, PDFs and trash: a write in documents (2.4, issue #484)
    /// never walks through one nor acts on one, whatever path reaches it (a bind mount is on the same device)
    own: Vec<(u64, u64)>,
    /// (dev, ino) of each folder Grimoire's folder is inside, below the root: a write in documents never acts on one
    /// (renamed or trashed, it would take Grimoire's folder along), whatever path reaches it
    above: Vec<(u64, u64)>,
    /// Whether the storage has the Kindle's documents folder (`kindle_documents`, read once here): else no documents
    /// zone and no Kindle folders
    kindle_docs: bool,
    /// The root's path and the trash's, as given (for the mount points under them: `mounts_under`)
    root_path: Vec<u8>,
    trash_path: Vec<u8>,
}

fn open_dir_at(dirfd: i32, name: &[u8]) -> Result<OwnedFd, FsErr> {
    let c = CString::new(name).map_err(|_| FsErr::NotFound)?;
    // SAFETY: c is a NUL-terminated name; the descriptor returned is owned by the OwnedFd.
    let fd = unsafe { libc::openat(dirfd, c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if fd >= 0 {
        // SAFETY: fd was just opened and is owned by no one else.
        return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    Err(classify(dirfd, &c, errno()))
}

/// Why opening `name` in `dirfd` failed: a link (whatever errno the system chose for it), else by errno.
fn classify(dirfd: i32, name: &CString, e: i32) -> FsErr {
    // SAFETY: st is written by fstatat before it is read; name is NUL-terminated.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::fstatat(dirfd, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
    if r == 0 && (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
        return FsErr::Link;
    }
    match e {
        libc::ELOOP => FsErr::Link,
        libc::ENOENT => FsErr::NotFound,
        libc::ENOTDIR => FsErr::NotDir,
        _ => FsErr::Io(e),
    }
}

fn fstat_fd(fd: i32) -> Result<FsStat, FsErr> {
    // SAFETY: st is written by fstat before it is read.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return Err(FsErr::Io(errno()));
    }
    Ok(FsStat::of(&st))
}

/// (dev, ino) of a folder of Grimoire's own, by its path (its own root, which it trusts).
fn identity(path: &str) -> Option<(u64, u64)> {
    let c = CString::new(path).ok()?;
    // SAFETY: c is NUL-terminated; st is written by stat before it is read.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    (unsafe { libc::stat(c.as_ptr(), &mut st) } == 0).then_some((st.st_dev as u64, st.st_ino as u64))
}

impl FsStorage {
    /// Opens the storage at `root` (O_DIRECTORY|O_NOFOLLOW), with Grimoire's own folder at `grimoire` (its store
    /// root, an absolute path: inside `root` or not), whose notebooks, PDFs and trash it notes by identity.
    pub fn open(root: &str, grimoire: &str) -> Result<FsStorage, FsErr> {
        let c = CString::new(root).map_err(|_| FsErr::NotFound)?;
        // SAFETY: c is NUL-terminated; the descriptor is owned by the OwnedFd.
        let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(if errno() == libc::ELOOP { FsErr::Link } else { FsErr::Io(errno()) });
        }
        // SAFETY: fd was just opened and is owned by no one else.
        let root_fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let dev = fstat_fd(root_fd.as_raw_fd())?.dev;
        let base = root.trim_end_matches('/');
        let rel = grimoire.strip_prefix(base).and_then(|r| r.strip_prefix('/')).map(|r| r.trim_end_matches('/'));
        let g = grimoire.trim_end_matches('/');
        let trash = identity(&format!("{g}/trash"));
        // (the system's folders as the root has them, no link followed; Grimoire's own by its own root, which it trusts)
        let names = SYSTEM.iter().copied().chain(system_extra().iter().map(Vec::as_slice));
        let system = names.filter_map(|n| CString::new(n).ok().and_then(|c| stat_at(root_fd.as_raw_fd(), &c).ok()));
        let mut refused: Vec<(u64, u64)> = system.filter(|s| s.kind() == FsKind::Dir).map(|s| (s.dev, s.ino)).collect();
        refused.extend(OWN_REFUSED.iter().filter_map(|n| identity(&format!("{g}/{}", String::from_utf8_lossy(n)))));
        Ok(FsStorage {
            root: root_fd,
            dev,
            grimoire: rel.and_then(|r| StoragePath::new(r.as_bytes())),
            notebooks: identity(&format!("{g}/notebooks")),
            not_picked: [identity(&format!("{g}/PDFs")), trash].into_iter().flatten().collect(),
            own: [identity(g), identity(&format!("{g}/notebooks")), identity(&format!("{g}/PDFs")), trash].into_iter().flatten().collect(),
            above: rel.map_or_else(Vec::new, |r| {
                let parts: Vec<&str> = r.split('/').collect();
                (1..parts.len()).filter_map(|k| identity(&format!("{base}/{}", parts[..k].join("/")))).collect()
            }),
            kindle_docs: kindle_documents(),
            root_path: base.as_bytes().to_vec(),
            trash_path: format!("{g}/trash").into_bytes(),
            trash,
            refused,
        })
    }

    /// Grimoire's own folder relative to the root, when it is inside it.
    pub fn grimoire_rel(&self) -> Option<&StoragePath> {
        self.grimoire.as_ref()
    }

    /// The zone of `p` (a pick also refuses Grimoire's PDFs and trash).
    pub fn zone(&self, p: &StoragePath, pick: bool) -> FsZone {
        zone_of(self.grimoire.as_ref(), p, pick)
    }

    /// The folder at `p`, opened one component at a time from the root, never through a link, each on the
    /// root's device and none of Grimoire's own folders; a refused zone is not entered, and a refused folder is
    /// known by its identity as well as by its name (`refused`).
    pub fn open_dir(&self, p: &StoragePath, pick: bool) -> Result<OwnedFd, FsErr> {
        self.walk(p, pick, false)
    }

    /// The walk of `open_dir`; `own`: Grimoire's own folders (`own`, by identity) are refused on the way too, as a
    /// write in documents walks.
    fn walk(&self, p: &StoragePath, pick: bool, own: bool) -> Result<OwnedFd, FsErr> {
        if self.zone(p, pick) == FsZone::Refused {
            return Err(FsErr::Refused);
        }
        let mut fd = open_dir_at(self.root.as_raw_fd(), b".")?;
        for name in p.components() {
            let next = open_dir_at(fd.as_raw_fd(), name)?;
            let st = fstat_fd(next.as_raw_fd())?;
            if st.dev != self.dev {
                return Err(FsErr::OtherDevice);
            }
            let id = Some((st.dev, st.ino));
            if id == self.notebooks || self.refused.iter().any(|&o| Some(o) == id) || (pick && self.not_picked.iter().any(|&o| Some(o) == id)) {
                return Err(FsErr::Refused);
            }
            if own && self.own.iter().any(|&o| Some(o) == id) {
                return Err(FsErr::Refused);
            }
            fd = next;
        }
        Ok(fd)
    }

    /// The regular file at `p`, for reading: its folder by the walk, the file O_NOFOLLOW (and O_NONBLOCK, so a
    /// FIFO never waits for a writer), on the root's device.
    pub fn open_file(&self, p: &StoragePath, pick: bool) -> Result<OwnedFd, FsErr> {
        let (folder, name) = p.split_last().ok_or(FsErr::NotFile)?;
        if self.zone(p, pick) == FsZone::Refused {
            return Err(FsErr::Refused);
        }
        let dir = self.open_dir(&folder, pick)?;
        let c = CString::new(name).map_err(|_| FsErr::NotFound)?;
        // SAFETY: c is NUL-terminated; the descriptor is owned by the OwnedFd.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(classify(dir.as_raw_fd(), &c, errno()));
        }
        // SAFETY: fd was just opened and is owned by no one else.
        let file = unsafe { OwnedFd::from_raw_fd(fd) };
        let st = fstat_fd(file.as_raw_fd())?;
        if st.kind() != FsKind::File {
            return Err(FsErr::NotFile);
        }
        if st.dev != self.dev {
            return Err(FsErr::OtherDevice);
        }
        // (reads block again, as a file's do)
        // SAFETY: fcntl on a descriptor this function owns.
        unsafe {
            let fl = libc::fcntl(file.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(file.as_raw_fd(), libc::F_SETFL, fl & !libc::O_NONBLOCK);
        }
        Ok(file)
    }

    /// The entry at `p` as it is now (a link is its own stat, never followed): what an action compares with
    /// the listing before it acts.
    pub fn stat(&self, p: &StoragePath, pick: bool) -> Result<FsStat, FsErr> {
        let Some((folder, name)) = p.split_last() else {
            return fstat_fd(self.root.as_raw_fd());
        };
        let dir = self.open_dir(&folder, pick)?;
        let c = CString::new(name).map_err(|_| FsErr::NotFound)?;
        stat_at(dir.as_raw_fd(), &c)
    }

    /// The folder at `p` for a setting that names one to open at (home, 2.2, issue #160): reached by the walk Files
    /// itself enters folders with (`open_dir`, not as a pick: no link on the way, the root's device, no refused
    /// zone, not Grimoire's notebooks), never the storage root itself, and never Grimoire's trash or what is in it
    /// (nothing is entered there). Its stat. Nothing is listed, read or made.
    pub fn folder(&self, p: &StoragePath) -> Result<FsStat, FsErr> {
        if p.is_root() {
            return Err(FsErr::Refused);
        }
        let fd = self.open_dir(p, false)?;
        // (the trash by its identity: with no link on the way, only the path's first parts can lead to it, as many
        // as its own path has)
        if let (Some(t), Some(id)) = (self.trash_dir(), self.trash) {
            let n = t.components().count();
            let head: Vec<&[u8]> = p.components().take(n).collect();
            if head.len() == n && StoragePath::new(&head.join(&b'/')).is_none_or(|q| self.stat(&q, false).is_ok_and(|s| (s.dev, s.ino) == id)) {
                return Err(FsErr::Refused);
            }
        }
        fstat_fd(fd.as_raw_fd())
    }

    /// The size of the storage in bytes, None when it cannot tell.
    pub fn total_bytes(&self) -> Option<u64> {
        // SAFETY: sv is written by fstatvfs before it is read.
        let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstatvfs(self.root.as_raw_fd(), &mut sv) } == 0).then(|| sv.f_blocks as u64 * sv.f_frsize as u64)
    }

    /// The bytes free on the storage for this user (statvfs's f_bavail), None when it cannot tell.
    pub fn free_bytes(&self) -> Option<u64> {
        // SAFETY: sv is written by fstatvfs before it is read.
        let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstatvfs(self.root.as_raw_fd(), &mut sv) } == 0).then(|| sv.f_bavail as u64 * sv.f_frsize as u64)
    }
}

fn stat_at(dirfd: i32, name: &CString) -> Result<FsStat, FsErr> {
    // SAFETY: st is written by fstatat before it is read; name is NUL-terminated.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatat(dirfd, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(if errno() == libc::ENOENT { FsErr::NotFound } else { FsErr::Io(errno()) });
    }
    Ok(FsStat::of(&st))
}

/// A job that writes `need` bytes leaves the floor (100 MB) free.
pub fn fsview_room_for(free: u64, need: u64) -> bool {
    free.saturating_sub(need) >= FS_FREE_FLOOR && free >= need
}

/// Files says "Kindle storage nearly full." under 200 MB.
pub fn fsview_nearly_full(free: u64) -> bool {
    free < FS_FREE_LOW
}

/// A folder being listed a slice at a time: names and kinds (d_type, no stat) up to 5,000, the deny-list's
/// entries and links left out; its folder kept open between ticks for the stats of the rows on screen.
pub struct FsListing {
    dir: *mut libc::DIR,
    pub path: StoragePath,
    pub entries: Vec<FsEntry>,
    /// entries left out: the deny-list's, links, and names that would make a path of 600 bytes or more
    pub hidden: usize,
    /// of those, the names whose path would be too long ("Path too long.")
    pub too_long: usize,
    /// stopped at FS_LIST_MAX
    pub capped: bool,
    /// the names of the links left out (counted in hidden too), not in a refused zone, at most FS_LIST_MAX: Files'
    /// Show all lists them as "link, not followed" (2.2), never entered or opened
    pub links: Vec<Vec<u8>>,
    pub done: bool,
    grimoire: Option<StoragePath>,
    pick: bool,
    spent_ms: u32,
    /// the trash's own listing (`start_trash`): an order key for each entry, as `fsview_trash_entries` orders them
    /// (a name of no known form after the others, then the newest first), and how many entries were let go past
    /// the cap
    keys: Option<Vec<(bool, std::cmp::Reverse<i64>)>>,
    over: usize,
}

impl Drop for FsListing {
    fn drop(&mut self) {
        if !self.dir.is_null() {
            // SAFETY: dir came from fdopendir and is closed once, here.
            unsafe { libc::closedir(self.dir) };
        }
    }
}

impl FsListing {
    /// Opens the folder `p` by the walk; nothing is read yet (step reads).
    pub fn start(st: &FsStorage, p: &StoragePath, pick: bool) -> Result<FsListing, FsErr> {
        let fd = st.open_dir(p, pick)?;
        let raw = std::os::fd::IntoRawFd::into_raw_fd(fd);
        // SAFETY: raw is an open folder descriptor; fdopendir takes it over (closedir closes it).
        let dir = unsafe { libc::fdopendir(raw) };
        if dir.is_null() {
            let e = errno();
            // SAFETY: fdopendir failed, so raw is still ours to close.
            unsafe { libc::close(raw) };
            return Err(FsErr::Io(e));
        }
        Ok(FsListing {
            dir,
            path: p.clone(),
            entries: Vec::new(),
            hidden: 0,
            too_long: 0,
            capped: false,
            links: Vec::new(),
            done: false,
            grimoire: st.grimoire.clone(),
            pick,
            spent_ms: 0,
            keys: None,
            over: 0,
        })
    }

    /// Opens Grimoire's trash to be listed (Files' Trash place). The trash only grows (every deleted page is an
    /// entry), so past FS_LIST_MAX entries this listing reads on to the folder's end and keeps the newest by the
    /// time in each name, never just the first the storage gives: what was deleted last is always listed, and can
    /// be restored. `capped` says entries were let go.
    pub fn start_trash(st: &FsStorage) -> Result<FsListing, FsErr> {
        let mut l = FsListing::start(st, &st.trash_dir().ok_or(FsErr::NotFound)?, false)?;
        l.keys = Some(Vec::new());
        Ok(l)
    }

    /// Reads entries for at most `budget_ms` (FS_SLICE_MS a tick); true once the folder is read.
    pub fn step(&mut self, budget_ms: u32) -> bool {
        self.step_clocked(budget_ms, &mut real_now_ms)
    }

    /// The same by `clock` (the tests' own).
    pub fn step_clocked(&mut self, budget_ms: u32, clock: &mut dyn FnMut() -> u32) -> bool {
        if self.done {
            return true;
        }
        let t0 = clock();
        loop {
            if self.entries.len() >= FS_LIST_MAX && self.keys.is_none() {
                self.capped = true;
                self.finish();
                break;
            }
            // (the trash: twice the cap read, the older half is let go, and the reading goes on)
            if self.entries.len() >= 2 * FS_LIST_MAX {
                self.keep_newest();
            }
            // SAFETY: dir is open; readdir's entry is read before the next call.
            let e = unsafe { libc::readdir(self.dir) };
            if e.is_null() {
                if self.entries.len() > FS_LIST_MAX {
                    self.keep_newest();
                }
                self.finish();
                break;
            }
            // SAFETY: e points at a dirent whose d_name is NUL-terminated.
            let (name, dtype) = unsafe { (std::ffi::CStr::from_ptr((*e).d_name.as_ptr()).to_bytes().to_vec(), (*e).d_type) };
            if name != b"." && name != b".." {
                self.take(name, dtype);
            }
            if clock().wrapping_sub(t0) >= budget_ms {
                break;
            }
        }
        self.spent_ms = self.spent_ms.wrapping_add(clock().wrapping_sub(t0));
        self.done
    }

    fn take(&mut self, name: Vec<u8>, dtype: u8) {
        let kind = match dtype {
            libc::DT_DIR => FsKind::Dir,
            libc::DT_REG => FsKind::File,
            libc::DT_LNK => FsKind::Link,
            libc::DT_UNKNOWN => FsKind::Unknown,
            _ => FsKind::Other,
        };
        let joined = self.path.join(&name);
        if joined.is_none() {
            self.too_long += 1;
        }
        let refused = joined.is_none_or(|p| zone_of(self.grimoire.as_ref(), &p, self.pick) == FsZone::Refused);
        if kind == FsKind::Link || refused {
            self.hidden += 1;
            if kind == FsKind::Link && !refused && self.links.len() < FS_LIST_MAX {
                self.links.push(name);
            }
            return;
        }
        if let Some(keys) = self.keys.as_mut() {
            let t = trash_parse(&name);
            keys.push((t.kind == TrashKind::Other, std::cmp::Reverse(t.time)));
        }
        self.entries.push(FsEntry { name, kind, stat: None });
    }

    /// The trash's listing past its cap: the FS_LIST_MAX entries that `fsview_trash_entries` puts first stay (the
    /// newest by the time in each name, names in byte order where times are equal, a name of no known form last),
    /// in the order they were read; the others are let go.
    fn keep_newest(&mut self) {
        let Some(keys) = self.keys.as_mut() else { return };
        let n = self.entries.len();
        if n <= FS_LIST_MAX {
            return;
        }
        let mut ix: Vec<usize> = (0..n).collect();
        ix.sort_unstable_by(|&a, &b| keys[a].cmp(&keys[b]).then_with(|| self.entries[a].name.cmp(&self.entries[b].name)));
        let mut keep = vec![false; n];
        for &i in &ix[..FS_LIST_MAX] {
            keep[i] = true;
        }
        let mut at = keep.iter();
        self.entries.retain(|_| *at.next().unwrap_or(&false));
        let mut at = keep.iter();
        keys.retain(|_| *at.next().unwrap_or(&false));
        self.over += n - FS_LIST_MAX;
        self.capped = true;
    }

    fn finish(&mut self) {
        self.done = true;
        // (counts and timings only: never a name)
        qlog!("files: listed %d entries (%d usable) in %u ms", (self.entries.len() + self.hidden + self.over) as i32, self.entries.len() as i32, self.spent_ms);
    }

    /// Stats the entries in `range` that have none yet (fstatat on the open folder, no link followed), for at
    /// most `budget_ms`; true once each has one. A kind d_type left unknown comes from it.
    pub fn stat(&mut self, range: std::ops::Range<usize>, budget_ms: u32) -> bool {
        self.stat_clocked(range, budget_ms, &mut real_now_ms)
    }

    pub fn stat_clocked(&mut self, range: std::ops::Range<usize>, budget_ms: u32, clock: &mut dyn FnMut() -> u32) -> bool {
        let t0 = clock();
        let end = range.end.min(self.entries.len());
        // SAFETY: dir is open while self lives.
        let dirfd = unsafe { libc::dirfd(self.dir) };
        for i in range.start..end {
            if self.entries[i].stat.is_some() {
                continue;
            }
            if clock().wrapping_sub(t0) >= budget_ms {
                return false;
            }
            let Ok(c) = CString::new(self.entries[i].name.clone()) else { continue };
            if let Ok(st) = stat_at(dirfd, &c) {
                let e = &mut self.entries[i];
                e.kind = st.kind();
                e.stat = Some(st);
            }
        }
        true
    }
}

// ---- writes (2.2, issue #117): only inside Grimoire's folders for the user's files ----

/// The record beside a trashed file or folder: `trash/files-<YYYYMMDD-HHMMSS>-<4 hex>/.grimoire-trash`.
pub const TRASH_RECORD: &str = ".grimoire-trash";
/// A trash entry's record written anew goes here first (`rewrite_record`), then over the record.
const TRASH_RECORD_NEW: &str = ".grimoire-trash-new";
/// The folder inside the trash where Empty trash (issue #330) moves an entry before it deletes it: a dot-name, so no
/// listing shows it and nothing is ever restored from it (`FsStorage::empty_trash`).
pub const TRASH_EMPTYING: &str = ".grimoire-emptying";
/// How deep Empty trash goes inside an entry (a notebook's folder holds two levels; a folder trashed from Grimoire's
/// folders as many as the user made). What is deeper stays in `TRASH_EMPTYING`, and the log says so.
pub const EMPTY_DEPTH: usize = 64;
/// A record longer than this is not read (it holds one path under 600 bytes and a time).
pub const TRASH_RECORD_MAX: usize = 4096;
/// A name is at most this many bytes (browser.md 8.8).
pub const FS_NAME_MAX: usize = 255;
/// The folder a trashed file or folder goes into begins so: `files-<YYYYMMDD-HHMMSS>-<4 hex>`.
const TRASH_FILES: &[u8] = b"files-";
/// Where a restore finds its name taken: " 2" up to this; every one taken, it refuses.
const NUMBERED_MAX: u32 = 99;

/// Why a write was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsWriteErr {
    /// outside what is inside Grimoire's writable folders, one of Grimoire's own names there, a page in the
    /// trash, or an entry the trash does not know
    Refused,
    /// the walk to it failed (a link, another device, a folder that is not there...)
    Walk(FsErr),
    /// it is no longer the item listed: device, inode, size or time ("File changed. Try again.")
    Changed,
    /// an import holds it, or a page still waits for its picture ("Importing now.")
    Busy,
    /// the new name breaks a rule
    Name(NameRule),
    /// an entry of that name is there: nothing is ever replaced
    Exists,
    /// the path would be 600 bytes or more, or a name longer than 255
    TooLong,
    /// restore: the folder it came from is gone
    FolderGone,
    /// restore: its record is not there or does not read (strictly)
    BadRecord,
    /// copy: less than the floor would be left
    NoRoom,
    /// copy: the file is bigger than the folder it would go into takes ("Too big (over %d MB).")
    TooBig,
    /// a call failed with this errno
    Io(i32),
}

/// The rule a new name breaks (`fsview_name_check`): browser.md 8.8, the strictest of vfat and MTP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameRule {
    Empty,
    /// longer than 255 bytes
    TooLong,
    /// one of / \ : * ? " < > |, the first in the name ("Name can't contain %s")
    Char(u8),
    /// a control character
    Control,
    LeadingSpace,
    TrailingSpace,
    TrailingDot,
    /// a name beginning with a dot is hidden: Files never lists it
    LeadingDot,
    /// a file's extension changed or went (the keyboard edits the stem)
    Extension,
}

/// The rules a new name keeps, as one function: not empty, at most 255 bytes, none of / \ : * ? " < > |, no
/// control character, no leading or trailing space, no trailing dot, no leading dot, and for a file (`dir`
/// false) the extension `old` has, in any case. The first rule broken.
pub fn fsview_name_check(old: &[u8], new: &[u8], dir: bool) -> Result<(), NameRule> {
    let (Some(&first), Some(&last)) = (new.first(), new.last()) else { return Err(NameRule::Empty) };
    if new.len() > FS_NAME_MAX {
        return Err(NameRule::TooLong);
    }
    if let Some(&c) = new.iter().find(|c| b"/\\:*?\"<>|".contains(c)) {
        return Err(NameRule::Char(c));
    }
    if new.iter().any(|&c| c < 0x20 || c == 0x7f) {
        return Err(NameRule::Control);
    }
    if first == b' ' {
        return Err(NameRule::LeadingSpace);
    }
    if last == b' ' {
        return Err(NameRule::TrailingSpace);
    }
    if last == b'.' {
        return Err(NameRule::TrailingDot);
    }
    if first == b'.' {
        return Err(NameRule::LeadingDot);
    }
    if let (false, Some(ext)) = (dir, extension(old)) {
        if !extension(new).is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            return Err(NameRule::Extension);
        }
    }
    Ok(())
}

/// A name's extension: what follows its last dot, when that dot is neither its first byte nor its last.
fn extension(name: &[u8]) -> Option<&[u8]> {
    let i = name.iter().rposition(|&c| c == b'.')?;
    (i > 0 && i + 1 < name.len()).then(|| &name[i + 1..])
}

/// `name` with " n" before a file's extension ("a 2.png"), or at the end of a folder's name ("Work 2").
pub(crate) fn numbered(name: &[u8], n: u32, dir: bool) -> Vec<u8> {
    let at = if dir { None } else { extension(name).map(|e| name.len() - e.len() - 1) };
    let (stem, ext) = name.split_at(at.unwrap_or(name.len()));
    [stem, format!(" {n}").as_bytes(), ext].concat()
}

/// Whether two paths are one, or one is inside the other (components compared without regard to ASCII case,
/// as a case-insensitive storage finds them).
fn related(a: &[u8], b: &[u8]) -> bool {
    let (x, y): (Vec<&[u8]>, Vec<&[u8]>) = (a.split(|&c| c == b'/').collect(), b.split(|&c| c == b'/').collect());
    x.iter().zip(&y).all(|(p, q)| eq_nocase(p, q))
}

/// Pure: whether an import holds `p` (a storage path's bytes). `held`: the paths the imports queued or running
/// work on (a PDF, a folder of pictures); one of them is `p`, or inside `p`, or `p` is inside one. `detached`: a
/// previous run's import still holds the lock, and what it works on is not known here, so all of `import` (Grimoire's
/// import folder) counts as held.
fn holds(p: &[u8], held: &[Vec<u8>], detached: bool, import: Option<&[u8]>) -> bool {
    held.iter().any(|h| !h.is_empty() && related(p, h)) || (detached && import.is_some_and(|i| related(p, i)))
}

/// What a trash entry is, by its name alone (no stat).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashKind {
    /// a file or folder of Grimoire's folders, in `files-<stamp>-<4 hex>/` with its record (2.2)
    File,
    /// a notebook, `<id>-<time>` (store_delete, every version)
    Notebook,
    /// a page, `<id>-p<page id>-<time>` (store_delete_page): listed only, its place in the notebook is kept nowhere
    Page,
    /// a name of none of these forms
    Other,
}

/// One entry of the trash, read from its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    /// its name in the trash
    pub name: Vec<u8>,
    pub kind: TrashKind,
    /// when it went there, unix seconds, from its name (0 for Other)
    pub time: i64,
    /// a notebook's id (a page's: its notebook's)
    pub id: String,
    /// a page's id
    pub page: u32,
}

fn digits(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(u8::is_ascii_digit)
}

/// A notebook id as the store takes it (store.rs's rule: letters, digits, '-' and '_', under 24 bytes).
fn notebook_id_ok(id: &str) -> bool {
    store_notebook_dir(id, &mut String::new(), FS_PATH_MAX) == 0
}

/// The unix time of a local `YYYYMMDD-HHMMSS` (a trash wrapper's stamp), None for no such time.
#[allow(deprecated)] // (libc's time_t on 32-bit musl, as util.rs's local_tm)
fn stamp_time(s: &[u8]) -> Option<i64> {
    if s.len() != 15 || s[8] != b'-' || !digits(&s[..8]) || !digits(&s[9..]) {
        return None;
    }
    let n = |a: usize, b: usize| std::str::from_utf8(&s[a..b]).ok().and_then(|t| t.parse::<i32>().ok());
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(9, 11)?, n(11, 13)?, n(13, 15)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // SAFETY: tm is plain data, zeroed then filled; mktime reads and normalizes our local.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = y - 1900;
        tm.tm_mon = mo - 1;
        tm.tm_mday = d;
        tm.tm_hour = h;
        tm.tm_min = mi;
        tm.tm_sec = se;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        (t != -1).then_some(t as i64)
    }
}

/// A trash entry from its name: `files-<YYYYMMDD-HHMMSS>-<4 hex>` (a file or folder, 2.2), `<id>-<time>` (a
/// notebook) or `<id>-p<page id>-<time>` (a page), else Other.
fn trash_parse(name: &[u8]) -> TrashEntry {
    let other = TrashEntry { name: name.to_vec(), kind: TrashKind::Other, time: 0, id: String::new(), page: 0 };
    if let Some(rest) = name.strip_prefix(TRASH_FILES) {
        let hex = |s: &[u8]| s.len() == 4 && s.iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c));
        return match (rest.len() == 20 && rest[15] == b'-' && hex(&rest[16..])).then(|| stamp_time(&rest[..15])).flatten() {
            Some(time) => TrashEntry { kind: TrashKind::File, time, ..other },
            None => other,
        };
    }
    let Some((head, t)) = std::str::from_utf8(name).ok().and_then(|s| s.rsplit_once('-')) else { return other };
    let Some(time) = (digits(t.as_bytes()) && t.len() <= 18).then(|| t.parse::<i64>().ok()).flatten() else { return other };
    if let Some((id, p)) = head.rsplit_once('-') {
        let page = p.strip_prefix('p').filter(|d| digits(d.as_bytes()) && d.len() <= 9).and_then(|d| d.parse::<u32>().ok());
        if let Some(page) = page.filter(|&n| n > 0 && notebook_id_ok(id)) {
            return TrashEntry { kind: TrashKind::Page, time, id: id.to_string(), page, ..other };
        }
    }
    if notebook_id_ok(head) {
        return TrashEntry { kind: TrashKind::Notebook, time, id: head.to_string(), ..other };
    }
    other
}

/// The trash's entries from a listing of it (FsListing over `FsStorage::trash_dir`, in its slices), each read
/// from its name alone, newest first (those of no known form last), names in byte order where times are equal.
pub fn fsview_trash_entries(entries: &[FsEntry]) -> Vec<TrashEntry> {
    let mut v: Vec<TrashEntry> = entries.iter().map(|e| trash_parse(&e.name)).collect();
    v.sort_by(|a, b| ((a.kind == TrashKind::Other), std::cmp::Reverse(a.time), &a.name).cmp(&((b.kind == TrashKind::Other), std::cmp::Reverse(b.time), &b.name)));
    v
}

/// A trashed file's or folder's record: where it was (a storage path) and when it went (unix seconds); and for a book
/// whose sidecar went with it (2.4, issue #484), the sidecar's name in the entry (`with=`, its `sidecar_name`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashRecord {
    pub from: StoragePath,
    pub time: i64,
    pub with: Option<Vec<u8>>,
}

fn trash_record_text(from: &StoragePath, time: i64, with: Option<&[u8]>) -> Vec<u8> {
    let mut t = b"# Grimoire: where this went from, for Restore (docs/FORMAT.md, The trash)\nfrom=".to_vec();
    t.extend_from_slice(from.as_bytes());
    t.extend_from_slice(format!("\ntime={time}\n").as_bytes());
    if let Some(w) = with {
        t.extend_from_slice(b"with=");
        t.extend_from_slice(w);
        t.push(b'\n');
    }
    t
}

/// A record read strictly: at most TRASH_RECORD_MAX bytes, every line ended by a line feed (no carriage return),
/// a line that begins with '#' passed over, `from=` (a storage path, not the root) and `time=` (digits) once each,
/// `with=` at most once (exactly the `sidecar_name` of `from`'s last part, in any case: one name, nothing else), and
/// no other line. None for anything else.
fn trash_record_parse(t: &[u8]) -> Option<TrashRecord> {
    if t.len() > TRASH_RECORD_MAX || t.last() != Some(&b'\n') || t.contains(&b'\r') || t.contains(&0) {
        return None;
    }
    let (mut from, mut time, mut with) = (None, None, None);
    for line in t[..t.len() - 1].split(|&c| c == b'\n') {
        if line.first() == Some(&b'#') {
            continue;
        }
        if let Some(v) = line.strip_prefix(b"from=") {
            if from.is_some() {
                return None;
            }
            from = Some(StoragePath::new(v).filter(|p| !p.is_root())?);
        } else if let Some(v) = line.strip_prefix(b"time=") {
            if time.is_some() || !digits(v) || v.len() > 18 {
                return None;
            }
            time = Some(std::str::from_utf8(v).ok()?.parse::<i64>().ok()?);
        } else if let Some(v) = line.strip_prefix(b"with=") {
            if with.is_some() {
                return None;
            }
            with = Some(v.to_vec());
        } else {
            return None;
        }
    }
    let from: StoragePath = from?;
    if let Some(w) = with.as_ref() {
        let side = from.split_last().and_then(|(_, n)| sidecar_name(n))?;
        if !eq_nocase(w, &side) || w.contains(&b'/') {
            return None;
        }
    }
    Some(TrashRecord { from, time: time?, with })
}

#[cfg(any(test, feature = "sim"))]
static FORCE_FALLBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tests (never the Kindle's build): every rename takes the fallback (the new name reserved, then renameat over
/// the reservation), as on a storage that refuses renameat2's flag, so a run on Linux tries it too.
#[cfg(any(test, feature = "sim"))]
pub fn fsview_rename_fallback_force(on: bool) {
    FORCE_FALLBACK.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(target_os = "linux")]
fn fallback_forced() -> bool {
    #[cfg(any(test, feature = "sim"))]
    if FORCE_FALLBACK.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    false
}

/// What a test runs in the fallback between its check and its renameat (fsview_rename_seam).
#[cfg(any(test, feature = "sim"))]
type RenameSeam = Box<dyn FnOnce() + Send>;
#[cfg(any(test, feature = "sim"))]
static RENAME_SEAM: std::sync::Mutex<Option<RenameSeam>> = std::sync::Mutex::new(None);

/// Tests (never the Kindle's build): `f` runs once, in the next fallback rename, between its check (the new name
/// reserved, or looked at for a folder of the trash's own) and its renameat: what another writer does at that
/// moment.
#[cfg(any(test, feature = "sim"))]
pub fn fsview_rename_seam(f: Option<RenameSeam>) {
    *RENAME_SEAM.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

fn rename_seam() {
    #[cfg(any(test, feature = "sim"))]
    {
        let f = RENAME_SEAM.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(f) = f {
            f();
        }
    }
}

/// The moments a test can stop a write at, as a crash would (fsview_stop_at): nothing after it runs, no undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsStop {
    /// a rename through a temporary name, between its two renames
    RenameHalfway = 1,
    /// the trash: its record written, the item not moved yet
    TrashRecorded = 2,
}

#[cfg(any(test, feature = "sim"))]
static STOP_AT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Tests (never the Kindle's build): the next writes stop at `at` (None: nowhere), returning Io(EINTR).
#[cfg(any(test, feature = "sim"))]
pub fn fsview_stop_at(at: Option<FsStop>) {
    STOP_AT.store(at.map_or(0, |s| s as u8), std::sync::atomic::Ordering::Relaxed);
}

fn stopped(at: FsStop) -> bool {
    #[cfg(any(test, feature = "sim"))]
    if STOP_AT.load(std::sync::atomic::Ordering::Relaxed) == at as u8 {
        return true;
    }
    let _ = at;
    false
}

/// Renames `old` in `ofd` to `new` in `nfd`, never over an entry: renameat2(RENAME_NOREPLACE) on Linux; where the
/// storage refuses the flag or the kernel has no such call (EINVAL, ENOSYS), and on the Mac, the fallback
/// (`rename_fallback`) reserves `new` first, atomically, and renames over its own reservation only. Err(errno):
/// EEXIST when taken.
pub(crate) fn rename_noreplace(ofd: i32, old: &CString, nfd: i32, new: &CString) -> Result<(), i32> {
    rename_at(ofd, old, nfd, new, true)
}

fn rename_at(ofd: i32, old: &CString, nfd: i32, new: &CString, reserve: bool) -> Result<(), i32> {
    #[cfg(target_os = "linux")]
    if !fallback_forced() {
        // SAFETY: renameat2 through syscall (a C library may lack the wrapper) on our descriptors and two
        // NUL-terminated names.
        let r = unsafe { libc::syscall(libc::SYS_renameat2, ofd, old.as_ptr(), nfd, new.as_ptr(), libc::RENAME_NOREPLACE) };
        if r == 0 {
            return Ok(());
        }
        let e = errno();
        if e != libc::EINVAL && e != libc::ENOSYS {
            return Err(e);
        }
        static NOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !NOTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            qlog!("files: the storage refused the no-replace rename (%s); a rename reserves the name first", &strerror(e));
        }
    }
    rename_fallback(ofd, old, nfd, new, reserve)
}

/// The fallback. Grimoire is not the only writer while it runs (files come over USB, the copy job renames into the
/// same folders), so a look for the name and then renameat could replace what came in between. Instead the new
/// name is reserved, atomically: an O_EXCL create for a file, mkdirat for a folder, either of which fails when
/// anything is there. Just before renameat over it, the reservation must still be its own (the same device and
/// inode, a file still empty; a folder the kernel will not replace once something is in it). On any failure the
/// reservation goes, only while it is still its own. `reserve` false: a folder the caller made a moment ago (the
/// trash's own, under a random name), where a look is enough and a crash can leave no empty file beside the item.
fn rename_fallback(ofd: i32, old: &CString, nfd: i32, new: &CString, reserve: bool) -> Result<(), i32> {
    // SAFETY: a stat is plain data; zeroed, then written by fstatat before it is read.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if !reserve {
        // SAFETY: fstatat on our descriptor and a NUL-terminated name, into st.
        if unsafe { libc::fstatat(nfd, new.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } == 0 {
            return Err(libc::EEXIST);
        }
        let e = errno();
        if e != libc::ENOENT {
            return Err(e);
        }
        rename_seam();
        // SAFETY: renameat on our descriptors and two NUL-terminated names.
        return if unsafe { libc::renameat(ofd, old.as_ptr(), nfd, new.as_ptr()) } == 0 { Ok(()) } else { Err(errno()) };
    }
    // SAFETY: as above, for the item.
    if unsafe { libc::fstatat(ofd, old.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(errno());
    }
    let dir = st.st_mode & libc::S_IFMT == libc::S_IFDIR;
    let mine = reserve_name(nfd, new, dir)?;
    rename_seam();
    if !still_reserved(nfd, new, mine, dir) {
        return Err(libc::EEXIST);
    }
    // SAFETY: renameat on our descriptors and two NUL-terminated names.
    if unsafe { libc::renameat(ofd, old.as_ptr(), nfd, new.as_ptr()) } == 0 {
        return Ok(());
    }
    let e = errno();
    if still_reserved(nfd, new, mine, dir) {
        unlink_at(nfd, new, if dir { libc::AT_REMOVEDIR } else { 0 });
    }
    Err(e)
}

/// Makes `new` in `nfd`, a folder or an empty file, failing when anything is there: its device and inode.
fn reserve_name(nfd: i32, new: &CString, dir: bool) -> Result<(u64, u64), i32> {
    // SAFETY: a stat is plain data; zeroed, then written before it is read.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if dir {
        // SAFETY: mkdirat on our descriptor and a NUL-terminated name.
        if unsafe { libc::mkdirat(nfd, new.as_ptr(), 0o755) } != 0 {
            return Err(errno());
        }
        // SAFETY: fstatat on our descriptor and a NUL-terminated name, into st.
        if unsafe { libc::fstatat(nfd, new.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(errno());
        }
    } else {
        // SAFETY: openat on our descriptor and a NUL-terminated name; the descriptor is closed here, after fstat
        // (closed before the rename, so no storage renames over a file still open).
        let fd = unsafe { libc::openat(nfd, new.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o600 as libc::c_uint) };
        if fd < 0 {
            return Err(errno());
        }
        // SAFETY: fstat on the descriptor just opened, into st.
        let r = unsafe { libc::fstat(fd, &mut st) };
        let e = errno();
        // SAFETY: closes the descriptor this function opened, once.
        unsafe { libc::close(fd) };
        if r != 0 {
            unlink_at(nfd, new, 0);
            return Err(e);
        }
    }
    Ok((st.st_dev as u64, st.st_ino as u64))
}

/// Whether `new` in `nfd` is still the reservation `mine`: the same device and inode, a folder, or a file nothing
/// has written into.
fn still_reserved(nfd: i32, new: &CString, mine: (u64, u64), dir: bool) -> bool {
    // SAFETY: a stat is plain data; zeroed, then written by fstatat before it is read.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fstatat on our descriptor and a NUL-terminated name, into st.
    if unsafe { libc::fstatat(nfd, new.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return false;
    }
    let kind = st.st_mode & libc::S_IFMT;
    (st.st_dev as u64, st.st_ino as u64) == mine && if dir { kind == libc::S_IFDIR } else { kind == libc::S_IFREG && st.st_size == 0 }
}

fn cname(name: &[u8]) -> Result<CString, FsWriteErr> {
    CString::new(name).map_err(|_| FsWriteErr::Refused)
}

/// Four hex digits from the system's randomness (the clock and a count where there is none).
fn hex4() -> String {
    let mut b = [0u8; 2];
    if !crate::util::random_fill(&mut b) {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let x = real_now_ms() ^ std::process::id().rotate_left(8) ^ COUNT.fetch_add(0x9e37, std::sync::atomic::Ordering::Relaxed);
        b = [(x >> 8) as u8, x as u8];
    }
    format!("{:02x}{:02x}", b[0], b[1])
}

/// Best effort: what was renamed in or out of the folder open at `fd` is on the storage. The pens are read after
/// it (work_pump, as util's atomic write does between its steps: on the Kindle each fsync waits 15-25 ms); in a
/// background child that does nothing.
pub(crate) fn sync_dir(fd: i32) {
    // SAFETY: fsync on a descriptor the caller owns.
    unsafe { libc::fsync(fd) };
    crate::util::work_pump();
}

/// Opens `name` in `dirfd` as a folder (O_DIRECTORY|O_NOFOLLOW).
fn open_sub(dirfd: i32, name: &CString) -> Result<OwnedFd, i32> {
    // SAFETY: openat on our descriptor and a NUL-terminated name; the descriptor returned is owned by the OwnedFd.
    let fd = unsafe { libc::openat(dirfd, name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(errno());
    }
    // SAFETY: fd was just opened and is owned by no one else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn unlink_at(dirfd: i32, name: &CString, flags: i32) {
    // SAFETY: unlinkat on our descriptor and a NUL-terminated name.
    unsafe { libc::unlinkat(dirfd, name.as_ptr(), flags) };
}

/// unlinkat that says whether the entry went: a file or a link (`flags` 0: the link itself, never what it points at),
/// or an empty folder (AT_REMOVEDIR).
fn unlinked(dirfd: i32, name: &CString, flags: i32) -> bool {
    // SAFETY: unlinkat on our descriptor and a NUL-terminated name.
    unsafe { libc::unlinkat(dirfd, name.as_ptr(), flags) == 0 }
}

/// A trash entry's lock (issue #330): flock(LOCK_EX|LOCK_NB) on the entry's folder, open at `fd`. A restore, a delete
/// writing its `files-` folder, and Empty trash each take it before they work on the entry and hold it to the end, so
/// none of them acts on an entry another is at work on, in this process or in another (the detached child Grimoire
/// leaves at exit, a run started after it). The lock goes with the descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryLock {
    Taken,
    /// another descriptor holds it: the entry is busy
    Held,
    /// the storage has no advisory locks (flock refused for another reason): nothing is held, and the work goes on as
    /// before (the screens offer no Restore while an Empty trash of their run is queued or running)
    None,
}

fn entry_lock(fd: i32) -> EntryLock {
    // SAFETY: flock only takes the open descriptor.
    if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return EntryLock::Taken;
    }
    match errno() {
        e if e == libc::EWOULDBLOCK || e == libc::EINTR => EntryLock::Held,
        e => {
            static NOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !NOTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                qlog!("files: the storage keeps no advisory locks on the trash's entries (%s)", &strerror(e));
            }
            EntryLock::None
        }
    }
}

/// The names in the folder open at `dfd` (but `.` and `..`), read whole before anything in it is removed (a folder
/// read while its entries go may skip some). None when it cannot be read.
fn names_in(dfd: i32) -> Option<Vec<Vec<u8>>> {
    // SAFETY: dup of our descriptor; fdopendir takes the duplicate and closedir closes it; rewinddir starts from the
    // first entry (a duplicate shares the offset of a folder read before); each name is copied before the next readdir.
    unsafe {
        let d2 = libc::dup(dfd);
        if d2 < 0 {
            return None;
        }
        let dir = libc::fdopendir(d2);
        if dir.is_null() {
            libc::close(d2);
            return None;
        }
        libc::rewinddir(dir);
        let mut names = Vec::new();
        let ok = loop {
            crate::util::set_errno(0);
            let e = libc::readdir(dir);
            if e.is_null() {
                break errno() == 0;
            }
            let n = std::ffi::CStr::from_ptr((*e).d_name.as_ptr()).to_bytes();
            if n != b"." && n != b".." {
                names.push(n.to_vec());
            }
        };
        libc::closedir(dir);
        ok.then_some(names)
    }
}

/// How a clearing of a folder ended (`clear_dir`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cleared {
    /// all of it went: the folder is empty
    Done,
    /// something could not go (another device, too deep, a removal refused): it stays
    Left,
    /// the run's time was up: what is left goes in the next run
    OutOfTime,
}

/// The time a run of Empty trash may take, by `clock` from `t0`.
struct Budget<'a> {
    clock: &'a mut dyn FnMut() -> u32,
    t0: u32,
    ms: u32,
}

impl Budget<'_> {
    fn up(&mut self) -> bool {
        (self.clock)().wrapping_sub(self.t0) >= self.ms
    }
}

/// Removes everything inside the folder open at `dfd` (`depth` folders down from the trash), never through a link: each
/// name looked at with no link followed, a folder entered by its descriptor (O_DIRECTORY|O_NOFOLLOW, on `dev` only, at
/// most EMPTY_DEPTH down, never one of `mounts`: a mount point, `trash_mounts`) and removed once empty, anything else (a
/// file, a link, a pipe) unlinked as itself. The bytes
/// of the regular files removed go into `bytes`, but for the record of a `files-...` entry (`record`: the folder is
/// that entry's own), which the trash's size walk leaves out too, so the toast frees what the question said. The time
/// is looked at after each name (each run removes something).
fn clear_dir(dfd: i32, depth: usize, dev: u64, mounts: &[(u64, u64)], record: bool, bytes: &mut u64, budget: &mut Budget) -> Cleared {
    let Some(names) = names_in(dfd) else { return Cleared::Left };
    let mut left = false;
    for (i, n) in names.into_iter().enumerate() {
        if i > 0 && budget.up() {
            return Cleared::OutOfTime;
        }
        let counted = !(record && n == TRASH_RECORD.as_bytes());
        let Ok(c) = CString::new(n) else {
            left = true;
            continue;
        };
        match stat_at(dfd, &c) {
            Err(FsErr::NotFound) => {}
            Err(_) => left = true,
            Ok(st) if st.kind() == FsKind::Dir => {
                // (another file system, or a mount point of this one, such as a bind mount: never reached into)
                if st.dev != dev || mounts.contains(&(st.dev, st.ino)) || depth >= EMPTY_DEPTH {
                    left = true;
                    continue;
                }
                match open_sub(dfd, &c) {
                    Ok(sub) if fstat_fd(sub.as_raw_fd()).is_ok_and(|s| s.dev == dev && !mounts.contains(&(s.dev, s.ino))) => match clear_dir(sub.as_raw_fd(), depth + 1, dev, mounts, false, bytes, budget) {
                        Cleared::Done => left |= !unlinked(dfd, &c, libc::AT_REMOVEDIR),
                        Cleared::Left => left = true,
                        Cleared::OutOfTime => return Cleared::OutOfTime,
                    },
                    Ok(_) => left = true,
                    Err(libc::ENOENT) => {}
                    // (a link or a file at the name since its stat: it goes as what it is now, never followed)
                    Err(_) => left |= !unlinked(dfd, &c, 0),
                }
            }
            Ok(st) => {
                if unlinked(dfd, &c, 0) {
                    if st.kind() == FsKind::File && counted {
                        *bytes += st.size;
                    }
                } else {
                    left = true;
                }
            }
        }
    }
    if left {
        Cleared::Left
    } else {
        Cleared::Done
    }
}

/// What one run of Empty trash did (`FsStorage::empty_trash`): the entries it took out of the trash, the bytes of the
/// regular files it removed, the names it left (busy, changed under it, not one of the trash's own, or not all of it
/// could go), the first name it did not look at (the next run's `from`), and whether its time was up with work left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Emptied {
    pub entries: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub next: usize,
    pub more: bool,
}

/// Whether `n` may be a name Empty trash acts on: one name (no `/`, not empty, not `.` or `..`, no NUL) that is not a
/// dot-name (no listing shows one: not the staging folder, nor anything hidden).
fn empty_name_ok(n: &[u8]) -> bool {
    !n.is_empty() && n[0] != b'.' && !n.contains(&b'/') && !n.contains(&0)
}

/// Writes a trashed item's record into the new folder open at `wfd`: created there (O_CREAT|O_EXCL|O_NOFOLLOW, the
/// descriptor form of create_fresh_nofollow: the folder is new, so nothing stands at the name), written whole and
/// synced, or removed again.
fn write_record(wfd: i32, from: &StoragePath, time: i64, with: Option<&[u8]>) -> Result<(), i32> {
    write_record_at(wfd, TRASH_RECORD, from, time, with)
}

/// The record written at `name` in the folder open at `wfd` (`write_record`'s body).
fn write_record_at(wfd: i32, name: &str, from: &StoragePath, time: i64, with: Option<&[u8]>) -> Result<(), i32> {
    let c = CString::new(name).map_err(|_| libc::EINVAL)?;
    // SAFETY: openat on our descriptor and a NUL-terminated name; the descriptor is closed below.
    let fd = unsafe { libc::openat(wfd, c.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644 as libc::c_uint) };
    if fd < 0 {
        return Err(errno());
    }
    // SAFETY: fd was just opened and is owned by no one else; the File closes it.
    let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
    use std::io::Write;
    let r = f.write_all(&trash_record_text(from, time, with)).and_then(|_| f.sync_all());
    drop(f);
    crate::util::work_pump();
    r.map_err(|e| {
        unlink_at(wfd, &c, 0);
        e.raw_os_error().unwrap_or(libc::EIO)
    })
}

/// A trash entry's record written anew (2.4, issue #484: a book back under a numbered name whose sidecar stayed in
/// the entry is recorded under the book's new name): the new text at a dot-name of the entry's own
/// (`TRASH_RECORD_NEW`, a leftover of a crash removed first), synced, then renamed over the record, so the entry
/// has the old record or the new one whole. The entry is Grimoire's, held by its lock: the one rename here that
/// replaces.
fn rewrite_record(wfd: i32, from: &StoragePath, time: i64, with: Option<&[u8]>) -> Result<(), i32> {
    let (cn, cr) = (CString::new(TRASH_RECORD_NEW).map_err(|_| libc::EINVAL)?, CString::new(TRASH_RECORD).map_err(|_| libc::EINVAL)?);
    unlink_at(wfd, &cn, 0);
    write_record_at(wfd, TRASH_RECORD_NEW, from, time, with)?;
    // SAFETY: renameat on our descriptor and two NUL-terminated names.
    if unsafe { libc::renameat(wfd, cn.as_ptr(), wfd, cr.as_ptr()) } != 0 {
        let e = errno();
        unlink_at(wfd, &cn, 0);
        return Err(e);
    }
    sync_dir(wfd);
    Ok(())
}

/// Whether the trash entry open at `wfd` holds nothing but its record (or nothing at all): only then do the record
/// and the entry go after a restore. False when it cannot be read.
fn left_only_record(wfd: i32) -> bool {
    names_in(wfd).is_some_and(|names| names.iter().all(|n| n == TRASH_RECORD.as_bytes()))
}

/// What a test runs once, just before a book's sidecar is moved (fsview_sidecar_seam): another writer swapping
/// something in at its name, or taking the name it goes to.
#[cfg(any(test, feature = "sim"))]
static SIDECAR_SEAM: std::sync::Mutex<Option<RenameSeam>> = std::sync::Mutex::new(None);

/// Tests (never the Kindle's build): `f` runs once, just before the next move of a book's sidecar (into the trash, back
/// from it, or to a renamed book's stem).
#[cfg(any(test, feature = "sim"))]
pub fn fsview_sidecar_seam(f: Option<RenameSeam>) {
    *SIDECAR_SEAM.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

fn sidecar_seam() {
    #[cfg(any(test, feature = "sim"))]
    {
        let f = SIDECAR_SEAM.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(f) = f {
            f();
        }
    }
}

/// Moves a book's sidecar `old` (in the folder open at `ofd`) to `new` (in `nfd`) while it is the folder `id` (dev,
/// ino) that was checked: renamed, never over an entry (`new_entry`: into the trash's own new folder, where the name
/// is only looked for, as the item's own move does), then looked at where it went. Anything swapped in at its name
/// meanwhile (a link, another folder) goes back where it was. Err(ESTALE) for such a swap, else the rename's errno.
fn move_sidecar(ofd: i32, old: &[u8], nfd: i32, new: &[u8], id: (u64, u64), new_entry: bool) -> Result<(), i32> {
    let (Ok(co), Ok(cn)) = (cname(old), cname(new)) else { return Err(libc::EINVAL) };
    sidecar_seam();
    rename_at(ofd, &co, nfd, &cn, !new_entry)?;
    if stat_at(nfd, &cn).is_ok_and(|s| s.kind() == FsKind::Dir && (s.dev, s.ino) == id) {
        return Ok(());
    }
    if rename_noreplace(nfd, &cn, ofd, &co).is_err() {
        qlog!("files: what was swapped in at a book's sidecar could not go back where it was");
    }
    Err(libc::ESTALE)
}

/// The most of /proc/self/mountinfo read (a Kindle has a few dozen mounts, a few KB).
const MOUNTINFO_MAX: u64 = 1 << 20;

/// The mount points a /proc/self/mountinfo text lists (its fifth field, with the kernel's octal escapes undone:
/// `\040` a space, `\011` a tab, `\012` a line feed, `\134` a backslash). Complete lines only.
fn mountinfo_points(text: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for line in text.split(|&c| c == b'\n') {
        let Some(field) = line.split(|&c| c == b' ').nth(4) else { continue };
        let mut p = Vec::with_capacity(field.len());
        let mut i = 0;
        while i < field.len() {
            let oct = field.get(i + 1..i + 4).filter(|o| field[i] == b'\\' && o.iter().all(|c| (b'0'..=b'7').contains(c)));
            match oct {
                Some(o) => {
                    let v = (u32::from(o[0] - b'0') << 6) | (u32::from(o[1] - b'0') << 3) | u32::from(o[2] - b'0');
                    p.push(v as u8);
                    i += 4;
                }
                None => {
                    p.push(field[i]);
                    i += 1;
                }
            }
        }
        out.push(p);
    }
    out
}

/// Of `points`, the ones at `under` or inside it (an absolute path; names compared without regard to ASCII case, as
/// a case-insensitive storage finds them).
fn points_under(points: Vec<Vec<u8>>, under: &[u8]) -> Vec<Vec<u8>> {
    let under = under.strip_suffix(b"/").unwrap_or(under);
    points.into_iter().filter(|m| m.len() >= under.len() && eq_nocase(&m[..under.len()], under) && (m.len() == under.len() || m[under.len()] == b'/')).collect()
}

/// The mount points at `under` or inside it, from /proc/self/mountinfo (read once a call, at most MOUNTINFO_MAX
/// bytes, complete lines only). Empty where it cannot be read (no /proc: the Mac), where a check by mount points is
/// not made: the device checks remain.
fn mounts_under(under: &[u8]) -> Vec<Vec<u8>> {
    use std::io::Read;
    let mut text = Vec::new();
    let Ok(f) = std::fs::File::open("/proc/self/mountinfo") else { return Vec::new() };
    if f.take(MOUNTINFO_MAX).read_to_end(&mut text).is_err() {
        return Vec::new();
    }
    if text.len() as u64 >= MOUNTINFO_MAX {
        // (cut short: the last line may be half of one)
        let end = text.iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
        text.truncate(end);
    }
    points_under(mountinfo_points(&text), under)
}

/// Reads the record in the folder open at `wfd`: a plain file at the name (O_NOFOLLOW, and O_NONBLOCK so nothing
/// else ever waits), at most TRASH_RECORD_MAX bytes (the descriptor form of open_read_nofollow and its limit), read
/// strictly.
fn read_record(wfd: i32) -> Option<TrashRecord> {
    use std::io::Read;
    let c = CString::new(TRASH_RECORD).ok()?;
    // SAFETY: openat on our descriptor and a NUL-terminated name; the descriptor is owned by the File.
    let fd = unsafe { libc::openat(wfd, c.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    // SAFETY: fd was just opened and is owned by no one else.
    let f = unsafe { std::fs::File::from_raw_fd(fd) };
    let md = f.metadata().ok()?;
    if !md.is_file() || md.len() > TRASH_RECORD_MAX as u64 {
        return None;
    }
    let mut t = Vec::new();
    f.take(TRASH_RECORD_MAX as u64 + 1).read_to_end(&mut t).ok()?;
    trash_record_parse(&t)
}

/// What a restore put back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Restored {
    /// a file or folder, at this storage path now
    File(StoragePath),
    /// a notebook, as `notebooks/<id>` again
    Notebook(String),
    /// nothing: the entry held nothing but its record (a trash cut off before its item moved, so the item never
    /// left its folder) or nothing at all, and is gone from the trash
    Nothing,
    /// a book, at this storage path now, whose sidecar could not follow (its name taken there since the name was
    /// chosen, or a failure): the entry stays in the trash with the sidecar and a record naming the book as it went
    /// back, listed as the sidecar's (2.4, issue #484). Also a file or folder put back from an entry that still holds
    /// anything else (what its record does not name): the entry keeps its record
    Parted(StoragePath),
}

/// Where the sidecar alone in the trash entry open at `wfd` goes back (`from`'s folder, at the sidecar's name), when
/// the entry holds it and not its book (the book went back while the sidecar could not follow). None otherwise.
fn sidecar_alone(wfd: i32, rec: &TrashRecord) -> Option<StoragePath> {
    let with = rec.with.as_deref()?;
    let (folder, name) = rec.from.split_last()?;
    let here = |n: &[u8]| cname(n).ok().and_then(|c| stat_at(wfd, &c).ok());
    if here(name).is_some() || !here(with).is_some_and(|s| s.kind() == FsKind::Dir) {
        return None;
    }
    folder.join(with)
}

/// A sidecar that could not follow its book back stays in the entry open at `wfd` for that book as it went back
/// (`to`, its sidecar name `want`): renamed there to `want` when the book came back numbered, then the record
/// rewritten to name the book's new path. Never left to go back at the original stem, beside a book that is not its
/// own: when its rename in the entry fails, the record is written without `with=` (the entry then restores nothing,
/// and Empty trash or Delete for good removes it); when the record cannot be written anew, the record's `with=` names
/// nothing in the entry, with the same end. Logged, no names.
fn park_sidecar(wfd: i32, rec: &TrashRecord, side: &[u8], to: &StoragePath, want: &[u8]) {
    if to == &rec.from && side == want {
        return;
    }
    let renamed = side == want || (cname(side).ok()).zip(cname(want).ok()).is_some_and(|(cs, cw)| rename_noreplace(wfd, &cs, wfd, &cw).is_ok());
    let with = renamed.then_some(want);
    if let Err(e) = rewrite_record(wfd, to, rec.time, with) {
        qlog!("files: a book's sidecar in the trash could not be recorded under its book's new name: %s", &strerror(e));
    } else if !renamed {
        qlog!("files: a book's sidecar in the trash could not take its book's new name: it stays, and restores nothing");
    }
}

/// Whether the folder open at `wfd` holds nothing but a trash record (or nothing at all). False at any other entry,
/// or when it cannot be read.
fn holds_only_record(wfd: i32) -> bool {
    // SAFETY: dup of our descriptor; fdopendir takes the duplicate and closedir closes it; each entry's name is read
    // before the next readdir.
    unsafe {
        let d2 = libc::dup(wfd);
        if d2 < 0 {
            return false;
        }
        let dir = libc::fdopendir(d2);
        if dir.is_null() {
            libc::close(d2);
            return false;
        }
        let mut only = true;
        loop {
            crate::util::set_errno(0);
            let e = libc::readdir(dir);
            if e.is_null() {
                // (the end, or a read that failed: then nothing is known, and nothing is removed)
                only = only && errno() == 0;
                break;
            }
            let n = std::ffi::CStr::from_ptr((*e).d_name.as_ptr()).to_bytes();
            if n != b"." && n != b".." && n != TRASH_RECORD.as_bytes() {
                only = false;
                break;
            }
        }
        libc::closedir(dir);
        only
    }
}

/// An errno of a rename as a refusal: taken, gone since it was looked at, or another failure.
fn rename_err(e: i32) -> FsWriteErr {
    match e {
        libc::EEXIST | libc::ENOTEMPTY => FsWriteErr::Exists,
        libc::ENOENT => FsWriteErr::Changed,
        _ => FsWriteErr::Io(e),
    }
}

fn log_failed(what: &str, e: FsWriteErr) -> FsWriteErr {
    if let FsWriteErr::Io(n) = e {
        qlog!("files: %s failed: %s", what, &strerror(n));
    }
    e
}

impl FsStorage {
    /// Which of Grimoire's folders for the user's files `p` is inside ("import", "templates", "photos", "fonts",
    /// "stickers", "notes"), None when it may not be written: the allow-list. Only what is inside one of them, never the
    /// folder itself, nor `import/done` (where imports file their originals), nor a dot-name or anything else the zones
    /// refuse.
    /// Since 2.4 (issue #484) also what is inside the Kindle's documents folder (`documents_zone`).
    fn write_zone(&self, p: &StoragePath) -> Option<&'static str> {
        self.own_zone(p).or_else(|| self.documents_zone(p))
    }

    /// The allow-list's part in Grimoire's folders for the user's files (`write_zone`).
    fn own_zone(&self, p: &StoragePath) -> Option<&'static str> {
        let g = self.grimoire.as_ref()?;
        if zone_of(Some(g), p, false) != FsZone::Writable {
            return None;
        }
        let gl = g.components().count();
        let comps: Vec<&[u8]> = p.components().collect();
        if comps.len() < gl + 2 || (comps.len() == gl + 2 && eq_nocase(comps[gl], b"import") && eq_nocase(comps[gl + 1], b"done")) {
            return None;
        }
        // (fork: Snip) the snip library: Files lists snips as pictures, renames and trashes them // fork: Snip
        ["import", "templates", "photos", "fonts", "stickers", "notes", "snips"].into_iter().find(|w| eq_nocase(comps[gl], w.as_bytes())) // fork: Snip
    }

    /// The allow-list's part in the Kindle's documents folder (2.4, issue #484): what is inside `documents` at the
    /// storage root, at any depth, by the zones' rules (no dot-name, no sidecar, no name ending in a dot or a space);
    /// never `documents` itself, nor `dictionaries` or `Downloads` directly in it (in any case), though what is inside
    /// those is; and never Grimoire's own folder, what is in it (which keeps its own rules) or a folder it is inside
    /// (`related`). Only for the Kindle's layout (`kindle_docs`). A write here walks with Grimoire's own folders
    /// refused by identity too (`write_dir`), and never acts on one nor on a folder Grimoire's is inside (`own_item`).
    fn documents_zone(&self, p: &StoragePath) -> Option<&'static str> {
        if !self.kindle_docs || zone_of(self.grimoire.as_ref(), p, false) == FsZone::Refused {
            return None;
        }
        let comps: Vec<&[u8]> = p.components().collect();
        if comps.len() < 2 || !eq_nocase(comps[0], DOCUMENTS) || (comps.len() == 2 && KINDLE_KEPT.iter().any(|k| eq_nocase(comps[1], k))) {
            return None;
        }
        if self.grimoire.as_ref().is_some_and(|g| !g.as_bytes().is_empty() && related(p.as_bytes(), g.as_bytes())) {
            return None;
        }
        Some("documents")
    }

    /// The folder a write in `zone` acts in, by the walk: in documents with Grimoire's own folders refused by identity
    /// on the way as well (`own`).
    fn write_dir(&self, folder: &StoragePath, zone: &str) -> Result<OwnedFd, FsErr> {
        self.walk(folder, false, zone == "documents")
    }

    /// Whether the item a write in `zone` would act on is one of Grimoire's own folders or a folder Grimoire's folder
    /// is inside (by identity: in documents, what a bind mount or another spelling of the name would show there).
    fn own_item(&self, zone: &str, st: &FsStat) -> bool {
        zone == "documents" && (self.own.contains(&(st.dev, st.ino)) || self.above.contains(&(st.dev, st.ino)))
    }

    /// Whether a Files card says of `p` that the Kindle uses it: documents itself, or its dictionaries or Downloads
    /// (by name in any case), on the Kindle's layout only (`kindle_docs`).
    pub fn kindle_folder(&self, p: &StoragePath) -> bool {
        self.kindle_docs && kindle_folder_path(p)
    }

    /// The sidecar of the book `name` (a file) in the folder open at `d`, when it goes with the book (2.4, issue #484):
    /// a folder at `sidecar_name` (no link), on the storage's device, none of Grimoire's own, that no other entry of the
    /// folder shares. Another entry of the same stem (`Name.pdf` beside `Name.epub`) may keep its data there too
    /// (KOReader keeps one `Name.sdr` for both), so the sidecar then stays with it, as it does when the folder cannot
    /// be read. None when there is no such folder. With its identity (dev, ino), which each move checks again
    /// (`move_sidecar`).
    fn sidecar_of(&self, d: i32, name: &[u8]) -> Option<(Vec<u8>, (u64, u64))> {
        let side = sidecar_name(name)?;
        let st = stat_at(d, &cname(&side).ok()?).ok()?;
        if st.kind() != FsKind::Dir || st.dev != self.dev || self.own.contains(&(st.dev, st.ino)) {
            return None;
        }
        let stem = &side[..side.len() - SIDECAR.len()];
        let shares = |n: &Vec<u8>| !eq_nocase(n, name) && !eq_nocase(n, &side) && extension(n).is_some_and(|e| eq_nocase(&n[..n.len() - e.len() - 1], stem));
        match names_in(d) {
            Some(names) if !names.iter().any(shares) => Some((side, (st.dev, st.ino))),
            Some(_) => {
                qlog!("files: a sidecar another entry shares stayed where it was");
                None
            }
            None => None,
        }
    }

    /// After a book's rename in the folder open at `d`, its sidecar `old` (the folder `id`) takes the book's new stem
    /// (`new_book`'s `sidecar_name`), never over an entry: when that name is taken (`New.sdr` there already), the
    /// sidecar keeps its name and the log says so. A change of case only, on a storage that folds case, goes through
    /// a temporary dot-name of the sidecar's (`.New.sdr`), which no listing shows and the Kindle's reader passes over;
    /// put back when the second step fails. Not one step with the book's: the log says the book went first, so that a
    /// sidecar a crash left at the old stem is known by the line that does not follow.
    fn sidecar_rename(&self, d: i32, old: &[u8], id: (u64, u64), new_book: &[u8]) {
        let Some(new) = sidecar_name(new_book) else { return };
        if new == old {
            return;
        }
        qlog!("files: a book took its new name: its sidecar follows");
        match move_sidecar(d, old, d, &new, id, false) {
            Ok(()) => qlog!("files: a book's sidecar took its new name"),
            Err(libc::EEXIST) if cname(&new).ok().and_then(|cn| stat_at(d, &cn).ok()).is_some_and(|a| (a.dev, a.ino) == id) => {
                // (the same folder: a storage that folds case. Through a temporary dot-name, put back when the second
                // step fails)
                let tmp = [&b"."[..], &new].concat();
                if move_sidecar(d, old, d, &tmp, id, false).is_err() {
                    qlog!("files: a book's sidecar kept its name");
                    return;
                }
                let (Ok(ct), Ok(cn), Ok(co)) = (cname(&tmp), cname(&new), cname(old)) else { return };
                if rename_noreplace(d, &ct, d, &cn).is_ok() {
                    qlog!("files: a book's sidecar took its new name");
                } else if rename_noreplace(d, &ct, d, &co).is_ok() {
                    qlog!("files: a book's sidecar kept its name");
                } else {
                    qlog!("files: a book's sidecar was left at a hidden temporary name: its own, with a dot before it");
                }
            }
            Err(libc::EEXIST) => qlog!("files: a book's sidecar kept its name: its new name is taken"),
            Err(libc::ESTALE) => qlog!("files: a book's sidecar kept its name: it changed on the way"),
            Err(e) => qlog!("files: a book's sidecar kept its name: %s", &strerror(e)),
        }
    }

    /// Whether rename and trash may act on `p` (the allow-list, `write_zone`): what Files' cards offer Rename and
    /// Delete on.
    pub fn can_write(&self, p: &StoragePath) -> bool {
        self.write_zone(p).is_some()
    }

    /// Whether a text note may write what is in the file at `p` (#405): inside Grimoire's folders for the user's files
    /// only. Not in documents (2.4, issue #484), where Files renames and deletes but never changes what a file holds.
    pub fn can_edit(&self, p: &StoragePath) -> bool {
        self.own_zone(p).is_some()
    }

    /// Whether an import holds `p` (browser.md 8.14, "Importing now."): a PDF import or a picture import queued or
    /// running in this process works on it, inside it, or on the folder it is in (the job table's paths, and the
    /// PDF import's own list); or a previous run's import still holds the lock (pdfimport's detached state), and
    /// then everything in Grimoire's import folder counts as held, since what that one works on is not known here.
    /// A template or photo picked for a page counts the same until the job that copies its picture into the
    /// notebook has ended (`bg_job_pictures`): renamed or trashed before, the page would draw white.
    pub fn busy(&self, p: &StoragePath) -> bool {
        if std::str::from_utf8(p.as_bytes()).is_ok_and(crate::pdfimport::is_queued) {
            return true;
        }
        let g = self.grimoire.as_ref().map(|g| g.as_bytes().to_vec());
        let own = store_root();
        let held: Vec<Vec<u8>> = bg_job_paths(&[BgKind::PdfImport, BgKind::ImportFolder])
            .into_iter()
            .chain(bg_job_pictures())
            .filter_map(|j| match j.strip_prefix(own.trim_end_matches('/')).and_then(|r| r.strip_prefix('/')) {
                // (a folder of import/ a scan queued: its absolute path, under Grimoire's own folder)
                Some(rel) if j.starts_with('/') => g.as_ref().map(|g| [&g[..], b"/", rel.as_bytes()].concat()),
                None if j.starts_with('/') => None,
                // (a PDF, a folder picked in place: a storage path)
                _ => Some(j.into_bytes()),
            })
            .collect();
        let import = g.map(|g| [&g[..], b"/import"].concat());
        holds(p.as_bytes(), &held, crate::pdfimport::detached_running(), import.as_deref())
    }

    /// Grimoire's trash as a storage path (to list it with FsListing), None when Grimoire's folder is not inside
    /// the root.
    pub fn trash_dir(&self) -> Option<StoragePath> {
        self.grimoire.as_ref()?.join(b"trash")
    }

    /// The trash, opened by the walk and known by its identity.
    fn trash_fd(&self) -> Result<OwnedFd, FsWriteErr> {
        let p = self.trash_dir().ok_or(FsWriteErr::Refused)?;
        let fd = self.open_dir(&p, false).map_err(FsWriteErr::Walk)?;
        let st = fstat_fd(fd.as_raw_fd()).map_err(FsWriteErr::Walk)?;
        if self.trash != Some((st.dev, st.ino)) {
            return Err(FsWriteErr::Refused);
        }
        Ok(fd)
    }

    /// The trash's sizes, to be read from now on a slice at a time (`TrashSizes::step`), from the trash opened by
    /// the walk and known by its identity.
    pub fn trash_sizes(&self) -> Result<TrashSizes, FsWriteErr> {
        let fd = self.trash_fd()?;
        let raw = std::os::fd::IntoRawFd::into_raw_fd(fd);
        // SAFETY: raw is an open folder descriptor; fdopendir takes it over (closedir closes it).
        let dir = unsafe { libc::fdopendir(raw) };
        if dir.is_null() {
            let e = errno();
            // SAFETY: fdopendir failed, so raw is still ours to close.
            unsafe { libc::close(raw) };
            return Err(FsWriteErr::Io(e));
        }
        Ok(TrashSizes { entries: Vec::new(), total: 0, done: false, open: vec![(dir, usize::MAX)], dev: self.dev, files: 0, spent_ms: 0 })
    }

    /// Grimoire's notebooks folder, opened from its own folder (by the walk) and known by its identity: the one
    /// place a restore writes outside the allow-list, and only a notebook's folder, by its id.
    fn notebooks_fd(&self) -> Result<OwnedFd, FsWriteErr> {
        let g = self.grimoire.as_ref().ok_or(FsWriteErr::Refused)?;
        let gfd = self.open_dir(g, false).map_err(FsWriteErr::Walk)?;
        let fd = open_sub(gfd.as_raw_fd(), &cname(b"notebooks")?).map_err(|e| FsWriteErr::Walk(if e == libc::ENOENT { FsErr::NotFound } else { FsErr::Io(e) }))?;
        let st = fstat_fd(fd.as_raw_fd()).map_err(FsWriteErr::Walk)?;
        if self.notebooks != Some((st.dev, st.ino)) {
            return Err(FsWriteErr::Refused);
        }
        Ok(fd)
    }

    /// Renames the file or folder at `p` (as listed: `listed`) to `new_name` in the same folder, never over an
    /// entry: inside Grimoire's folders for the user's files only, not while an import holds it, only while it is
    /// the item listed (`FsStat::same_item`: a folder by its identity), and only to a name the rules allow (`fsview_name_check`). A rename that changes only the
    /// case, or that the storage says would land on the item itself (a storage that folds case), goes through a
    /// temporary name in the same folder, the new name numbered (" 2"; TooLong when that passes 255 bytes), and is
    /// undone when its second step fails. Its new path.
    pub fn rename(&self, p: &StoragePath, listed: &FsStat, new_name: &[u8]) -> Result<StoragePath, FsWriteErr> {
        let zone = self.write_zone(p).ok_or(FsWriteErr::Refused)?;
        let (folder, old) = p.split_last().ok_or(FsWriteErr::Refused)?;
        if self.busy(p) {
            return Err(FsWriteErr::Busy);
        }
        let dir = self.write_dir(&folder, zone).map_err(FsWriteErr::Walk)?;
        let d = dir.as_raw_fd();
        let c_old = cname(old)?;
        let now = stat_at(d, &c_old).map_err(|e| if e == FsErr::NotFound { FsWriteErr::Changed } else { FsWriteErr::Walk(e) })?;
        if !now.same_item(listed) {
            return Err(FsWriteErr::Changed);
        }
        if self.own_item(zone, &now) {
            return Err(FsWriteErr::Refused);
        }
        let dir_item = match now.kind() {
            FsKind::Dir => true,
            FsKind::File => false,
            _ => return Err(FsWriteErr::Refused),
        };
        fsview_name_check(old, new_name, dir_item).map_err(FsWriteErr::Name)?;
        let to = folder.join(new_name).ok_or(FsWriteErr::TooLong)?;
        if self.write_zone(&to).is_none() {
            return Err(FsWriteErr::Refused);
        }
        if new_name == old {
            return Ok(to);
        }
        // (a book's sidecar takes its new stem once the book has its new name: `sidecar_rename`)
        let side = if dir_item { None } else { self.sidecar_of(d, old) };
        let c_new = cname(new_name)?;
        let folded = new_name.eq_ignore_ascii_case(old);
        let direct = if folded { Err(libc::EEXIST) } else { rename_noreplace(d, &c_old, d, &c_new) };
        match direct {
            Ok(()) => {}
            Err(libc::EEXIST) if folded || stat_at(d, &c_new).is_ok_and(|s| (s.dev, s.ino) == (now.dev, now.ino)) => {
                // The temporary name is the new one numbered (" 2", before a file's extension): a name every
                // listing shows, so a rename cut off half way (a crash, an undo that fails) leaves the item in
                // sight under nearly the name asked for, never hidden with its name kept nowhere.
                let mut parked = None;
                for n in 2..=NUMBERED_MAX {
                    let t = numbered(new_name, n, dir_item);
                    if t.len() > FS_NAME_MAX {
                        return Err(FsWriteErr::TooLong);
                    }
                    let ct = cname(&t)?;
                    match rename_noreplace(d, &c_old, d, &ct) {
                        Ok(()) => {
                            parked = Some(ct);
                            break;
                        }
                        Err(libc::EEXIST) => continue,
                        Err(e) => return Err(log_failed("a rename", rename_err(e))),
                    }
                }
                let tmp = parked.ok_or(FsWriteErr::Exists)?;
                if stopped(FsStop::RenameHalfway) {
                    return Err(FsWriteErr::Io(libc::EINTR));
                }
                if let Err(e) = rename_noreplace(d, &tmp, d, &c_new) {
                    if rename_noreplace(d, &tmp, d, &c_old).is_err() {
                        qlog!("files: a rename through a temporary name could not be undone; the item has the new name numbered, in %s", zone);
                    }
                    return Err(log_failed("a rename", rename_err(e)));
                }
            }
            Err(e) => return Err(log_failed("a rename", rename_err(e))),
        }
        if let Some((side, id)) = side {
            self.sidecar_rename(d, &side, id, new_name);
        }
        sync_dir(d);
        qlog!("files: an item of %s was renamed", zone);
        Ok(to)
    }

    /// Moves the file or folder at `p` (as listed: `listed`) to the trash, never deleting it: one rename into a new
    /// folder `trash/files-<YYYYMMDD-HHMMSS>-<4 hex>/`, beside its record (`.grimoire-trash`: where it was and
    /// when), written and synced first. Inside Grimoire's folders for the user's files only, not while an import
    /// holds it, only while it is the item listed (`FsStat::same_item`: a folder by its identity). Nothing is left
    /// behind when it fails. Cut off between its record and its rename (a crash), the item never left: the trash lists
    /// the entry, and Restore removes it (`Restored::Nothing`). The new entry's name in the trash.
    pub fn trash(&self, p: &StoragePath, listed: &FsStat) -> Result<Vec<u8>, FsWriteErr> {
        let zone = self.write_zone(p).ok_or(FsWriteErr::Refused)?;
        let (folder, name) = p.split_last().ok_or(FsWriteErr::Refused)?;
        // (a record is lines: a path with a line break in it cannot be kept, so it is not trashed)
        if p.as_bytes().iter().any(|&c| c == b'\n' || c == b'\r') {
            return Err(FsWriteErr::Refused);
        }
        if self.busy(p) {
            return Err(FsWriteErr::Busy);
        }
        let dir = self.write_dir(&folder, zone).map_err(FsWriteErr::Walk)?;
        let c = cname(name)?;
        let now = stat_at(dir.as_raw_fd(), &c).map_err(|e| if e == FsErr::NotFound { FsWriteErr::Changed } else { FsWriteErr::Walk(e) })?;
        if !now.same_item(listed) {
            return Err(FsWriteErr::Changed);
        }
        if !matches!(now.kind(), FsKind::File | FsKind::Dir) || now.dev != self.dev || self.own_item(zone, &now) {
            return Err(FsWriteErr::Refused);
        }
        // (a folder that holds a mount point, or is one, stays: the trash would take another file system along, and
        // Empty trash would reach into it. Where the mount points cannot be read, the device checks remain)
        if now.kind() == FsKind::Dir && !mounts_under(&[&self.root_path[..], b"/", p.as_bytes()].concat()).is_empty() {
            qlog!("files: a folder that holds a mount point stayed where it was");
            return Err(FsWriteErr::Refused);
        }
        // (a book's sidecar goes with it, into the same entry, named in its record: `with=`)
        let side = if now.kind() == FsKind::File { self.sidecar_of(dir.as_raw_fd(), name) } else { None };
        let trash = self.trash_fd()?;
        let t = trash.as_raw_fd();
        // a folder of its own, at a name nothing has
        let mut made = None;
        for _ in 0..8 {
            let tm = local_tm(wall_time());
            let w = format!(
                "files-{:04}{:02}{:02}-{:02}{:02}{:02}-{}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec,
                hex4()
            );
            let cw = cname(w.as_bytes())?;
            // SAFETY: mkdirat on our descriptor and a NUL-terminated name.
            if unsafe { libc::mkdirat(t, cw.as_ptr(), 0o755) } == 0 {
                made = Some((w, cw));
                break;
            }
            let e = errno();
            if e != libc::EEXIST {
                return Err(log_failed("the trash", FsWriteErr::Io(e)));
            }
        }
        let Some((w, cw)) = made else { return Err(log_failed("the trash", FsWriteErr::Io(libc::EEXIST))) };
        let undo = |wfd: Option<i32>| {
            if let (Some(wfd), Ok(rc)) = (wfd, cname(TRASH_RECORD.as_bytes())) {
                unlink_at(wfd, &rc, 0);
            }
            unlink_at(t, &cw, libc::AT_REMOVEDIR);
        };
        let wrapper = match open_sub(t, &cw) {
            Ok(fd) => fd,
            Err(e) => {
                undo(None);
                return Err(log_failed("the trash", FsWriteErr::Io(e)));
            }
        };
        let wfd = wrapper.as_raw_fd();
        // (its lock, held while the record and the item go in: Empty trash leaves an entry a delete is writing)
        if entry_lock(wfd) == EntryLock::Held {
            undo(None);
            return Err(FsWriteErr::Io(libc::EWOULDBLOCK));
        }
        if let Err(e) = write_record(wfd, p, wall_time(), side.as_ref().map(|s| s.0.as_slice())) {
            undo(None);
            return Err(log_failed("the trash's record", FsWriteErr::Io(e)));
        }
        if stopped(FsStop::TrashRecorded) {
            return Err(FsWriteErr::Io(libc::EINTR));
        }
        // (into the folder made above, holding only the record: no reservation is needed there)
        if let Err(e) = rename_at(dir.as_raw_fd(), &c, wfd, &c, false) {
            undo(Some(wfd));
            return Err(log_failed("the trash", rename_err(e)));
        }
        // then its sidecar: one that cannot follow stays beside where the book was (the book went all the same, and
        // its Restore finds the sidecar there), and the log counts it
        if let Some((side, id)) = side {
            match move_sidecar(dir.as_raw_fd(), &side, wfd, &side, id, true) {
                Ok(()) => qlog!("files: a book's sidecar went to the trash with it"),
                Err(libc::ESTALE) => qlog!("files: a book's sidecar stayed where it was: it changed on the way"),
                Err(e) => qlog!("files: a book's sidecar stayed where it was: %s", &strerror(e)),
            }
        }
        sync_dir(wfd);
        sync_dir(dir.as_raw_fd());
        sync_dir(t);
        qlog!("files: an item of %s went to the trash", zone);
        Ok(w.into_bytes())
    }

    /// The record of the trash entry `entry` (a file's or folder's, `files-...`), for a row on screen: where it
    /// came from and when. An entry that holds a book's sidecar alone (its book put back while the sidecar could not
    /// follow, `Restored::Parted`) is told as the sidecar's: `from` is where the sidecar goes back, beside the book.
    /// BadRecord when there is none, or it does not read strictly.
    pub fn trash_record(&self, entry: &[u8]) -> Result<TrashRecord, FsWriteErr> {
        if trash_parse(entry).kind != TrashKind::File {
            return Err(FsWriteErr::Refused);
        }
        let trash = self.trash_fd()?;
        let w = open_sub(trash.as_raw_fd(), &cname(entry)?).map_err(|_| FsWriteErr::BadRecord)?;
        let rec = read_record(w.as_raw_fd()).ok_or(FsWriteErr::BadRecord)?;
        Ok(match sidecar_alone(w.as_raw_fd(), &rec) {
            Some(at) => TrashRecord { from: at, time: rec.time, with: None },
            None => rec,
        })
    }

    /// Puts the trash entry `entry` back. A file or folder (`files-...`) goes back where its record says it was,
    /// when that folder is still there, inside Grimoire's folders for the user's files and not held by an import; a
    /// name taken there gets " 2", " 3" and so on (before a file's extension). A notebook goes back to `notebooks/<id>`, from the name
    /// store_delete gives it (`<id>-<time>`) or from a record whose `from=` is that folder; refused when the id is
    /// taken. A page is not restored here (its place in its notebook was never kept). Its folder in the trash goes
    /// once empty: the record, then the folder, the only removal in these writes but Empty trash's. A `files-...` entry
    /// that holds nothing but its record, or nothing (a trash cut off before its item moved), is removed:
    /// `Restored::Nothing`. The entry's lock is held throughout (`EntryLock`): one Empty trash is at work on is not
    /// restored (Io(EWOULDBLOCK)).
    pub fn restore(&self, entry: &[u8]) -> Result<Restored, FsWriteErr> {
        if entry.is_empty() || entry.contains(&b'/') || entry == b"." || entry == b".." {
            return Err(FsWriteErr::Refused);
        }
        let e = trash_parse(entry);
        let trash = self.trash_fd()?;
        let t = trash.as_raw_fd();
        let ce = cname(entry)?;
        match e.kind {
            TrashKind::Notebook => {
                let st = stat_at(t, &ce).map_err(FsWriteErr::Walk)?;
                if st.kind() != FsKind::Dir {
                    return Err(FsWriteErr::Refused);
                }
                // its lock, held to the end (Empty trash and a restore each leave an entry the other is at work on)
                let held = open_sub(t, &ce).map_err(|e| FsWriteErr::Walk(if e == libc::ENOENT { FsErr::NotFound } else { FsErr::Io(e) }))?;
                if entry_lock(held.as_raw_fd()) == EntryLock::Held {
                    return Err(FsWriteErr::Io(libc::EWOULDBLOCK));
                }
                self.restore_notebook(t, &ce, &e.id)?;
                Ok(Restored::Notebook(e.id))
            }
            TrashKind::File => {
                let w = open_sub(t, &ce).map_err(|_| FsWriteErr::BadRecord)?;
                let wfd = w.as_raw_fd();
                if entry_lock(wfd) == EntryLock::Held {
                    return Err(FsWriteErr::Io(libc::EWOULDBLOCK));
                }
                if holds_only_record(wfd) {
                    // A trash cut off before its item moved (a crash after the folder or the record): the item never
                    // left, so there is nothing to put back. The record, then the emptied folder, go.
                    unlink_at(wfd, &cname(TRASH_RECORD.as_bytes())?, 0);
                    drop(w);
                    // SAFETY: unlinkat on our descriptor and a NUL-terminated name (a folder: removed only empty).
                    if unsafe { libc::unlinkat(t, ce.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
                        return Err(FsWriteErr::BadRecord);
                    }
                    sync_dir(t);
                    qlog!("files: a trash entry that held nothing was removed");
                    return Ok(Restored::Nothing);
                }
                let rec = read_record(wfd).ok_or(FsWriteErr::BadRecord)?;
                let (folder, name) = rec.from.split_last().ok_or(FsWriteErr::BadRecord)?;
                // where it goes first: a notebook's folder, or inside Grimoire's folders for the user's files or the
                // Kindle's documents (the allow-list)
                let zone = match self.is_notebook_path(&rec.from) {
                    true => None,
                    false => Some(self.write_zone(&rec.from).ok_or(FsWriteErr::Refused)?),
                };
                // a book's sidecar left alone in its entry (its book went back before, `Restored::Parted`, and the record
                // names the book as it went back): it goes back beside the book, at the stem of the book's name, or not
                // at all (a numbered sidecar belongs to no book); while that name is taken it stays, as an entry Empty
                // trash and Delete for good remove
                if let (Some(zone), Some(at)) = (zone, sidecar_alone(wfd, &rec)) {
                    if self.busy(&rec.from) {
                        return Err(FsWriteErr::Busy);
                    }
                    let dest = match self.write_dir(&folder, zone) {
                        Ok(fd) => fd,
                        Err(FsErr::NotFound | FsErr::NotDir) => return Err(FsWriteErr::FolderGone),
                        Err(e) => return Err(FsWriteErr::Walk(e)),
                    };
                    let with = rec.with.as_deref().unwrap_or_default();
                    let id = stat_at(wfd, &cname(with)?).map(|s| (s.dev, s.ino)).map_err(|_| FsWriteErr::BadRecord)?;
                    move_sidecar(wfd, with, dest.as_raw_fd(), with, id, false).map_err(|e| log_failed("a sidecar's restore", rename_err(e)))?;
                    sync_dir(dest.as_raw_fd());
                    qlog!("files: a book's sidecar went back to %s", zone);
                    if !left_only_record(wfd) {
                        qlog!("files: a trash entry kept its record: it holds more than the item put back");
                        return Ok(Restored::Parted(at));
                    }
                    unlink_at(wfd, &cname(TRASH_RECORD.as_bytes())?, 0);
                    drop(w);
                    unlink_at(t, &ce, libc::AT_REMOVEDIR);
                    sync_dir(t);
                    return Ok(Restored::File(at));
                }
                // then the item, at the name the record gives it
                let cn = cname(name)?;
                let st = stat_at(wfd, &cn).map_err(|_| FsWriteErr::BadRecord)?;
                let dir_item = match st.kind() {
                    FsKind::Dir => true,
                    FsKind::File => false,
                    _ => return Err(FsWriteErr::Refused),
                };
                let mut parted = false;
                let done = if let Some(zone) = zone {
                    // (never into what an import holds: a picture put back into a folder being imported)
                    if self.busy(&rec.from) {
                        return Err(FsWriteErr::Busy);
                    }
                    let dest = match self.write_dir(&folder, zone) {
                        Ok(fd) => fd,
                        Err(FsErr::NotFound | FsErr::NotDir) => return Err(FsWriteErr::FolderGone),
                        Err(e) => return Err(FsWriteErr::Walk(e)),
                    };
                    // a book's sidecar in the entry (named in the record, a folder there, no link): the pair goes back
                    // together, at the first name free for both
                    let side_in = rec.with.as_deref().filter(|_| !dir_item).and_then(|w| {
                        let s = stat_at(wfd, &cname(w).ok()?).ok().filter(|s| s.kind() == FsKind::Dir)?;
                        Some((w.to_vec(), (s.dev, s.ino)))
                    });
                    let taken = |n: &[u8]| cname(n).is_ok_and(|c| stat_at(dest.as_raw_fd(), &c).is_ok());
                    let mut back = None;
                    for n in 1..=NUMBERED_MAX {
                        let want = if n == 1 { name.to_vec() } else { numbered(name, n, dir_item) };
                        let to = folder.join(&want).filter(|_| want.len() <= FS_NAME_MAX).ok_or(FsWriteErr::TooLong)?;
                        if side_in.is_some() && sidecar_name(&want).is_some_and(|w| taken(&w)) {
                            continue;
                        }
                        match rename_noreplace(wfd, &cn, dest.as_raw_fd(), &cname(&want)?) {
                            Ok(()) => {
                                back = Some(to);
                                break;
                            }
                            Err(libc::EEXIST) => continue,
                            Err(e) => return Err(log_failed("a restore", rename_err(e))),
                        }
                    }
                    let to = back.ok_or(FsWriteErr::Exists)?;
                    // then its sidecar, at the stem the book has now ("Name 2.sdr" for "Name 2.epub"), never over an
                    // entry. One that cannot follow (another writer took the name since, or a failure) stays in the
                    // entry under that stem, and the record names the book as it went back (`park_sidecar`): the trash
                    // lists the entry as the sidecar's (`trash_record`), and its Restore puts it beside this book only
                    if let Some((side, id)) = side_in {
                        let want = to.split_last().and_then(|(_, n)| sidecar_name(n)).unwrap_or_default();
                        match move_sidecar(wfd, &side, dest.as_raw_fd(), &want, id, false) {
                            Ok(()) => qlog!("files: a book's sidecar went back with it"),
                            Err(e) => {
                                parted = true;
                                match e {
                                    libc::ESTALE => qlog!("files: a book's sidecar stayed in the trash: it changed on the way"),
                                    _ => qlog!("files: a book's sidecar stayed in the trash: %s", &strerror(e)),
                                }
                                park_sidecar(wfd, &rec, &side, &to, &want);
                            }
                        }
                    }
                    sync_dir(dest.as_raw_fd());
                    qlog!("files: an item went back to %s", zone);
                    if parted {
                        Restored::Parted(to)
                    } else {
                        Restored::File(to)
                    }
                } else {
                    let id = std::str::from_utf8(name).ok().filter(|id| dir_item && notebook_id_ok(id)).ok_or(FsWriteErr::Refused)?;
                    self.restore_notebook(wfd, &cn, id)?;
                    Restored::Notebook(id.to_string())
                };
                // its folder in the trash, now holding the record alone: both go. One that still holds anything (the
                // sidecar that could not follow, or what the record does not name) keeps its record, so no entry is
                // ever left without one; a file or folder put back from such an entry is told as Parted
                if left_only_record(wfd) {
                    unlink_at(wfd, &cname(TRASH_RECORD.as_bytes())?, 0);
                    drop(w);
                    unlink_at(t, &ce, libc::AT_REMOVEDIR);
                } else if !parted {
                    qlog!("files: a trash entry kept its record: it holds more than the item put back");
                    parted = true;
                }
                sync_dir(t);
                Ok(match done {
                    Restored::File(to) if parted => Restored::Parted(to),
                    other => other,
                })
            }
            TrashKind::Page | TrashKind::Other => Err(FsWriteErr::Refused),
        }
    }

    /// Whether `p` is `<Grimoire's folder>/notebooks/<one name>`.
    fn is_notebook_path(&self, p: &StoragePath) -> bool {
        let Some(g) = self.grimoire.as_ref() else { return false };
        let (gc, pc): (Vec<&[u8]>, Vec<&[u8]>) = (g.components().collect(), p.components().collect());
        pc.len() == gc.len() + 2 && gc.iter().zip(&pc).all(|(a, b)| eq_nocase(a, b)) && eq_nocase(pc[gc.len()], b"notebooks")
    }

    /// Renames the notebook folder `name` in `from_fd` to `notebooks/<id>`, never over a notebook there.
    fn restore_notebook(&self, from_fd: i32, name: &CString, id: &str) -> Result<(), FsWriteErr> {
        if !notebook_id_ok(id) {
            return Err(FsWriteErr::Refused);
        }
        let nb = self.notebooks_fd()?;
        rename_noreplace(from_fd, name, nb.as_raw_fd(), &cname(id.as_bytes())?).map_err(|e| log_failed("a notebook's restore", rename_err(e)))?;
        sync_dir(nb.as_raw_fd());
        qlog!("files: notebook %s came back from the trash", id);
        Ok(())
    }

    /// Empty trash (issue #330): deletes the trash entries named in `names` (the Trash place's rows when the user
    /// confirmed), from the name at `from` on (the run before's `next`: each name is looked at once), for at most
    /// `budget_ms` by `clock` (each run removes something, or looks at a name), inside the trash only: the trash opened
    /// by the walk and known by its identity, every name one of its own (`empty_name_ok`), and nothing else touched.
    /// Never the trash itself, and never an entry not named: one that came into the trash since is left. A name no
    /// longer there (restored meanwhile, or done by a run before) is passed over. A folder entry is opened
    /// (O_DIRECTORY|O_NOFOLLOW, on the storage's device), its lock taken (`EntryLock`: an entry a restore or a delete
    /// is at work on is left), moved into the staging folder `TRASH_EMPTYING` (one rename, checked to be the folder
    /// opened, else put back and left), and only there emptied by its descriptor (`clear_dir`: no link followed, links
    /// removed as links) and removed. Any other entry (a page's file, a link) is one unlink of the name itself. So a
    /// run cut short (the power, a killed child) leaves a trash with fewer entries, every one listed whole; what was
    /// half removed is in the staging folder, which no listing shows and nothing restores from, and the next run
    /// removes it first. One run at a time holds the staging folder's lock; another finds it held and does nothing
    /// (`Busy`).
    pub fn empty_trash(&self, names: &[Vec<u8>], from: usize, budget_ms: u32, clock: &mut dyn FnMut() -> u32) -> Result<Emptied, FsWriteErr> {
        let trash = self.trash_fd()?;
        let t = trash.as_raw_fd();
        let t0 = clock();
        let mut budget = Budget { clock, t0, ms: budget_ms };
        let cs = cname(TRASH_EMPTYING.as_bytes())?;
        // the staging folder: the one a run before left, or made now (a file or a link at its name goes, as itself)
        let staging = match open_sub(t, &cs) {
            Ok(fd) => fd,
            Err(e) => {
                if e != libc::ENOENT {
                    unlink_at(t, &cs, 0);
                }
                // SAFETY: mkdirat on our descriptor and a NUL-terminated name.
                if unsafe { libc::mkdirat(t, cs.as_ptr(), 0o700) } != 0 && errno() != libc::EEXIST {
                    return Err(log_failed("the trash's emptying", FsWriteErr::Io(errno())));
                }
                open_sub(t, &cs).map_err(|e| log_failed("the trash's emptying", FsWriteErr::Io(e)))?
            }
        };
        let s = staging.as_raw_fd();
        if fstat_fd(s).map_err(FsWriteErr::Walk)?.dev != self.dev {
            return Err(FsWriteErr::Refused);
        }
        if entry_lock(s) == EntryLock::Held {
            return Err(FsWriteErr::Busy);
        }
        let mut done = Emptied { next: from.min(names.len()), ..Emptied::default() };
        // what a run before left in it (cut short, or out of time inside an entry) goes first
        let mounts = self.trash_mounts();
        if clear_dir(s, 1, self.dev, &mounts, false, &mut done.bytes, &mut budget) == Cleared::OutOfTime {
            done.more = true;
            sync_dir(s);
            return Ok(done);
        }
        let mut staged = 0u32;
        while done.next < names.len() {
            if done.next > from && budget.up() {
                done.more = true;
                break;
            }
            let name = &names[done.next];
            done.next += 1;
            if !empty_name_ok(name) {
                done.skipped += 1;
                continue;
            }
            let c = cname(name)?;
            if self.empty_entry(t, s, &c, &mounts, &mut staged, &mut done, &mut budget) == Cleared::OutOfTime {
                done.more = true;
                break;
            }
        }
        sync_dir(s);
        if !done.more {
            // (it holds nothing now, unless something in it could not go: then it stays, and the next run tries again)
            unlink_at(t, &cs, libc::AT_REMOVEDIR);
        }
        sync_dir(t);
        Ok(done)
    }

    /// The identities (dev, ino) of the mount points inside the trash (`mounts_under`): what Empty trash never reaches
    /// into, whatever its device (a bind mount of the storage's own is on its device). Empty where the mount points
    /// cannot be read.
    fn trash_mounts(&self) -> Vec<(u64, u64)> {
        mounts_under(&self.trash_path).iter().filter_map(|m| std::str::from_utf8(m).ok().and_then(identity)).collect()
    }

    /// One named entry of the trash open at `t`, for `empty_trash` (the staging folder open at `s`, its next free
    /// name from `next`; `mounts`, `trash_mounts`): Done when it is gone or was not there, Left when it stays,
    /// OutOfTime when the run's time was up inside it (it is in the staging folder then, out of every listing).
    fn empty_entry(&self, t: i32, s: i32, c: &CString, mounts: &[(u64, u64)], next: &mut u32, done: &mut Emptied, budget: &mut Budget) -> Cleared {
        let st = match stat_at(t, c) {
            Ok(st) => st,
            Err(FsErr::NotFound) => return Cleared::Done,
            Err(_) => {
                done.skipped += 1;
                return Cleared::Left;
            }
        };
        if st.kind() != FsKind::Dir {
            // a page's file, a link (the link itself), anything else: one unlink of the name
            if unlinked(t, c, 0) {
                done.entries += 1;
                if st.kind() == FsKind::File {
                    done.bytes += st.size;
                }
                return Cleared::Done;
            }
            done.skipped += 1;
            return Cleared::Left;
        }
        let fd = match open_sub(t, c) {
            Ok(fd) => fd,
            Err(libc::ENOENT) => return Cleared::Done,
            // (a link or a file at the name since its stat: it goes as what it is now, never followed)
            Err(_) if unlinked(t, c, 0) => {
                done.entries += 1;
                return Cleared::Done;
            }
            Err(_) => {
                done.skipped += 1;
                return Cleared::Left;
            }
        };
        let f = fd.as_raw_fd();
        let id = match fstat_fd(f) {
            Ok(now) if now.dev == self.dev => (now.dev, now.ino),
            _ => {
                done.skipped += 1;
                return Cleared::Left;
            }
        };
        // busy: a restore, or a delete writing it, is at work on it
        if entry_lock(f) == EntryLock::Held {
            done.skipped += 1;
            return Cleared::Left;
        }
        // into the staging folder, under a name of its own there
        let to = loop {
            let Ok(to) = cname(next.to_string().as_bytes()) else { return Cleared::Left };
            *next += 1;
            match rename_noreplace(t, c, s, &to) {
                Ok(()) => break to,
                Err(libc::EEXIST) => continue,
                Err(libc::ENOENT) => return Cleared::Done,
                Err(e) => {
                    log_failed("an entry of the trash", FsWriteErr::Io(e));
                    done.skipped += 1;
                    return Cleared::Left;
                }
            }
        };
        // what was moved must be the folder opened and locked: anything else (swapped in meanwhile) goes back
        if !stat_at(s, &to).is_ok_and(|m| (m.dev, m.ino) == id) {
            if rename_noreplace(s, &to, t, c).is_err() {
                qlog!("files: an entry swapped in the trash while it was emptied stays in its emptying folder");
            }
            done.skipped += 1;
            return Cleared::Left;
        }
        done.entries += 1;
        match clear_dir(f, 1, self.dev, mounts, c.as_bytes().starts_with(TRASH_FILES), &mut done.bytes, budget) {
            Cleared::Done if unlinked(s, &to, libc::AT_REMOVEDIR) => Cleared::Done,
            Cleared::OutOfTime => Cleared::OutOfTime,
            _ => {
                qlog!("files: part of an entry of the trash could not be removed: it stays in the trash's emptying folder");
                Cleared::Left
            }
        }
    }
}

/// How deep a size walk goes inside a trash entry (a notebook's folder holds two levels).
const SIZE_DEPTH: usize = 16;

/// The bytes the trash holds, entry by entry (what the Trash place's rows say, and its Empty trash question): the
/// regular files at any depth in each entry, by their size (a `files-...` entry's record left out: its size
/// is its item's), read a slice at a time with the folders being read kept open between ticks. Nothing is opened but
/// folders (O_DIRECTORY|O_NOFOLLOW, from the one above), no link is followed or counted, and no folder on another
/// device, or deeper than 16, is entered.
pub struct TrashSizes {
    /// (an entry's name in the trash, its bytes so far), in the order the trash gives them
    entries: Vec<(Vec<u8>, u64)>,
    /// every entry's bytes so far
    pub total: u64,
    /// the trash is read to its end: `total` is its size
    pub done: bool,
    /// the folders being read, the trash's own first, each with the entry it counts for
    open: Vec<(*mut libc::DIR, usize)>,
    dev: u64,
    files: u32,
    spent_ms: u32,
}

impl Drop for TrashSizes {
    fn drop(&mut self) {
        for &(d, _) in &self.open {
            // SAFETY: each came from fdopendir and is closed once, here.
            unsafe { libc::closedir(d) };
        }
    }
}

impl TrashSizes {
    /// Reads on for at most `budget_ms` (FS_SLICE_MS a tick); true once the trash is read.
    pub fn step(&mut self, budget_ms: u32) -> bool {
        self.step_clocked(budget_ms, &mut real_now_ms)
    }

    /// The same by `clock` (the tests' own).
    pub fn step_clocked(&mut self, budget_ms: u32, clock: &mut dyn FnMut() -> u32) -> bool {
        if self.done {
            return true;
        }
        let t0 = clock();
        while let Some(&(dir, owner)) = self.open.last() {
            // SAFETY: dir is open while it is in `open`; readdir's entry is read before the next call.
            let e = unsafe { libc::readdir(dir) };
            if e.is_null() {
                // SAFETY: dir came from fdopendir; it leaves `open` here, so it is closed once.
                unsafe { libc::closedir(dir) };
                self.open.pop();
                continue;
            }
            // SAFETY: e points at a dirent whose d_name is NUL-terminated.
            let name = unsafe { std::ffi::CStr::from_ptr((*e).d_name.as_ptr()).to_bytes().to_vec() };
            if name == b"." || name == b".." {
                continue;
            }
            // (an entry of the trash itself counts for itself; what is inside one, for the entry it is in)
            let ix = if self.open.len() == 1 {
                self.entries.push((name.clone(), 0));
                self.entries.len() - 1
            } else {
                owner
            };
            // (a file's or folder's entry counts the item, not the few bytes of its record beside it)
            if self.open.len() == 2 && name == TRASH_RECORD.as_bytes() && self.entries[ix].0.starts_with(TRASH_FILES) {
                continue;
            }
            // SAFETY: dir is open; its descriptor stays its own.
            let dfd = unsafe { libc::dirfd(dir) };
            if let Ok(c) = CString::new(name) {
                match stat_at(dfd, &c) {
                    Ok(st) if st.kind() == FsKind::File => {
                        self.entries[ix].1 += st.size;
                        self.total += st.size;
                        self.files += 1;
                    }
                    Ok(st) if st.kind() == FsKind::Dir && st.dev == self.dev && self.open.len() <= SIZE_DEPTH => {
                        if let Some(d) = open_sub(dfd, &c).ok().filter(|fd| fstat_fd(fd.as_raw_fd()).is_ok_and(|s| s.dev == self.dev)) {
                            let raw = std::os::fd::IntoRawFd::into_raw_fd(d);
                            // SAFETY: raw is an open folder descriptor; fdopendir takes it over (closedir closes it).
                            let sub = unsafe { libc::fdopendir(raw) };
                            if sub.is_null() {
                                // SAFETY: fdopendir failed, so raw is still ours to close.
                                unsafe { libc::close(raw) };
                            } else {
                                self.open.push((sub, ix));
                            }
                        }
                    }
                    _ => {}
                }
            }
            if clock().wrapping_sub(t0) >= budget_ms {
                break;
            }
        }
        self.spent_ms = self.spent_ms.wrapping_add(clock().wrapping_sub(t0));
        if self.open.is_empty() {
            self.done = true;
            // (counts and timings only: never a name)
            qlog!("files: the trash holds %d entries, %d files, %s KB (read in %u ms)", self.entries.len() as i32, self.files as i32, &(self.total >> 10).to_string(), self.spent_ms);
        }
        self.done
    }

    /// The bytes of the trash entry `name`, once it is read to its end (None before, and for no such entry).
    pub fn size_of(&self, name: &[u8]) -> Option<u64> {
        let i = self.entries.iter().position(|e| e.0 == name)?;
        let reading = !self.done && self.open.len() > 1 && i + 1 == self.entries.len();
        (!reading).then_some(self.entries[i].1)
    }

    /// The bytes of the entries named in `names` together, once the trash is read to its end (None before): what Empty
    /// trash's question says of the rows (issue #330). One look through the entries, however many are named.
    pub fn sum_of<'a>(&self, names: impl Iterator<Item = &'a [u8]>) -> Option<u64> {
        if !self.done {
            return None;
        }
        let of: std::collections::HashMap<&[u8], u64> = self.entries.iter().map(|e| (e.0.as_slice(), e.1)).collect();
        Some(names.filter_map(|n| of.get(n)).sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The name rules, each refused on its own and the first broken named; a file keeps its extension in any case,
    // a folder has none to keep.
    #[test]
    fn the_name_rules() {
        let ok = |old: &[u8], new: &[u8], dir: bool| fsview_name_check(old, new, dir);
        assert_eq!(ok(b"a.png", b"b.png", false), Ok(()));
        assert_eq!(ok(b"a.png", b"Holiday 2026.PNG", false), Ok(()));
        assert_eq!(ok(b"a.png", b"caf\xc3\xa9.png", false), Ok(()));
        assert_eq!(ok(b"a.png", b"", false), Err(NameRule::Empty));
        let long = [vec![b'x'; 252], b".png".to_vec()].concat();
        assert_eq!(ok(b"a.png", &long, false), Err(NameRule::TooLong));
        assert_eq!(ok(b"a.png", &long[1..], false), Ok(()));
        for c in b"/\\:*?\"<>|" {
            assert_eq!(ok(b"a.png", &[b'x', *c, b'.', b'p', b'n', b'g'], false), Err(NameRule::Char(*c)));
        }
        assert_eq!(ok(b"a.png", b"a:b*c.png", false), Err(NameRule::Char(b':')));
        assert_eq!(ok(b"a.png", b"a\tb.png", false), Err(NameRule::Control));
        assert_eq!(ok(b"a.png", b"a\x7f.png", false), Err(NameRule::Control));
        assert_eq!(ok(b"a.png", b" a.png", false), Err(NameRule::LeadingSpace));
        assert_eq!(ok(b"Work", b"Work ", true), Err(NameRule::TrailingSpace));
        assert_eq!(ok(b"Work", b"Work.", true), Err(NameRule::TrailingDot));
        assert_eq!(ok(b"Work", b".Work", true), Err(NameRule::LeadingDot));
        assert_eq!(ok(b"a.png", b"a.jpg", false), Err(NameRule::Extension));
        assert_eq!(ok(b"a.png", b"a", false), Err(NameRule::Extension));
        assert_eq!(ok(b"a.png", b"png", false), Err(NameRule::Extension));
        // a file with no extension may take any name; a folder keeps none
        assert_eq!(ok(b"notes", b"notes 2", false), Ok(()));
        assert_eq!(ok(b"Work.2026", b"School", true), Ok(()));
    }

    // " 2" goes before a file's extension and at the end of a folder's name.
    #[test]
    fn numbered_names() {
        assert_eq!(numbered(b"a.png", 2, false), b"a 2.png");
        assert_eq!(numbered(b"notes", 3, false), b"notes 3");
        assert_eq!(numbered(b"Work.2026", 2, true), b"Work.2026 2");
        assert_eq!(numbered(b"archive.tar.gz", 2, false), b"archive.tar 2.gz");
    }

    // The trash's names: a file's folder (2.2), a notebook and a page (every version), and anything else.
    #[test]
    fn trash_names() {
        let tm = local_tm(1_700_000_000);
        let stamp = format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec);
        let f = trash_parse(format!("files-{stamp}-0a9f").as_bytes());
        assert_eq!((f.kind, f.time), (TrashKind::File, 1_700_000_000));
        let n = trash_parse(b"20261115-101010-ab12-1763200000");
        assert_eq!((n.kind, n.time, n.id.as_str()), (TrashKind::Notebook, 1_763_200_000, "20261115-101010-ab12"));
        let p = trash_parse(b"20261115-101010-ab12-p7-1763200001");
        assert_eq!((p.kind, p.time, p.id.as_str(), p.page), (TrashKind::Page, 1_763_200_001, "20261115-101010-ab12", 7));
        for bad in [
            &b"files-20261115-101010-0A9F"[..],
            b"files-20261115-101010-0a9",
            b"files-20261315-101010-0a9f",
            b"files-2026111-1010100-0a9f",
            b"files-",
            b"notes.txt",
            b"20261115-101010-ab12-",
            b"a b-123",
            b"-123",
            b"20261115-101010-ab12-x",
        ] {
            assert_eq!(trash_parse(bad).kind, TrashKind::Other, "{}", String::from_utf8_lossy(bad));
        }
        // a page's id 0 is no page: the name reads as a notebook's id with "-p0" in it
        assert_eq!(trash_parse(b"abc-p0-12").kind, TrashKind::Notebook);
        // newest first, the unknown last
        let e = |n: &[u8]| FsEntry { name: n.to_vec(), kind: FsKind::Dir, stat: None };
        let list = fsview_trash_entries(&[e(b"zzz"), e(b"a-100"), e(format!("files-{stamp}-0001").as_bytes()), e(b"a-p2-200")]);
        let order: Vec<&[u8]> = list.iter().map(|t| &t.name[..]).collect();
        assert_eq!(order, vec![format!("files-{stamp}-0001").as_bytes(), b"a-p2-200", b"a-100", b"zzz"]);
    }

    // The record, read strictly: what the writer writes reads back; a missing or doubled key, another line, a
    // carriage return, no last line feed, a path that is no storage path, a time that is no number, or more than
    // 4 KiB, each refused.
    #[test]
    fn the_record_reads_strictly() {
        let from = StoragePath::new(b"grimoire/templates/a b.png").unwrap();
        let t = trash_record_text(&from, 1_763_200_000, None);
        assert_eq!(trash_record_parse(&t), Some(TrashRecord { from: from.clone(), time: 1_763_200_000, with: None }));
        assert_eq!(trash_record_parse(b"time=5\nfrom=grimoire/import/x.pdf\n").map(|r| r.time), Some(5));
        // a book's sidecar (2.4, issue #484): its name, the book's stem then .sdr, in any case, once
        let book = StoragePath::new(b"documents/Books/My Book.v2.epub").unwrap();
        let t = trash_record_text(&book, 7, Some(b"My Book.v2.sdr"));
        assert_eq!(trash_record_parse(&t), Some(TrashRecord { from: book.clone(), time: 7, with: Some(b"My Book.v2.sdr".to_vec()) }));
        assert!(trash_record_parse(b"from=documents/a.pdf\ntime=5\nwith=A.SDR\n").is_some());
        for bad in [
            &b""[..],
            b"from=grimoire/import/x.pdf\n",
            b"time=5\n",
            b"from=grimoire/import/x.pdf\ntime=5",
            b"from=grimoire/import/x.pdf\r\ntime=5\n",
            b"from=grimoire/import/x.pdf\ntime=5\ntime=6\n",
            b"from=a\nfrom=b\ntime=5\n",
            b"from=grimoire/import/x.pdf\ntime=5\nkind=file\n",
            b"from=grimoire/import/x.pdf\n\ntime=5\n",
            b"from=/etc/passwd\ntime=5\n",
            b"from=grimoire/../etc\ntime=5\n",
            b"from=\ntime=5\n",
            b"from=grimoire/import/x.pdf\ntime=-5\n",
            b"from=grimoire/import/x.pdf\ntime=5s\n",
            b"from=grimoire/import/x.pdf\ntime=\n",
            b"from=grimoire/im\0port\ntime=5\n",
            b"from=documents/a.pdf\ntime=5\nwith=b.sdr\n",
            b"from=documents/a.pdf\ntime=5\nwith=a.sdr\nwith=a.sdr\n",
            b"from=documents/a.pdf\ntime=5\nwith=../a.sdr\n",
            b"from=documents/a.pdf\ntime=5\nwith=a\n",
            b"from=documents/a.pdf\ntime=5\nwith=\n",
            b"from=documents/Books\ntime=5\nwith=Books.sdr\n",
        ] {
            assert_eq!(trash_record_parse(bad), None, "{:?}", String::from_utf8_lossy(bad));
        }
        let big = [b"# ".to_vec(), vec![b'x'; TRASH_RECORD_MAX], b"\nfrom=a\ntime=1\n".to_vec()].concat();
        assert_eq!(trash_record_parse(&big), None);
    }

    // The mount points of /proc/self/mountinfo (2.4, issue #484): the fifth field with its octal escapes undone, and
    // those at a path or inside it, in any ASCII case, never a mere prefix of a name.
    #[test]
    fn mount_points_are_read_and_matched() {
        let text = b"22 1 179:2 / / rw,relatime - ext4 /dev/root rw\n\
40 22 0:33 / /mnt/us rw - vfat /dev/loop0 rw\n\
41 40 0:33 /documents /mnt/us/documents/My\\040Books rw - vfat /dev/loop0 rw\n\
42 40 0:34 / /mnt/us/Documents2 rw - tmpfs none rw\n\
43 22 0:35 / /mnt/usb rw - tmpfs none rw\n\
short line\n";
        let points = mountinfo_points(text);
        assert_eq!(points.len(), 5);
        assert_eq!(points[2], b"/mnt/us/documents/My Books");
        let under = |p: &str| points_under(points.clone(), p.as_bytes());
        assert_eq!(under("/mnt/us/documents"), [b"/mnt/us/documents/My Books".to_vec()]);
        assert_eq!(under("/mnt/us/DOCUMENTS/my books/"), [b"/mnt/us/documents/My Books".to_vec()]);
        assert_eq!(under("/mnt/us").len(), 3);
        assert!(under("/mnt/us/documents/My").is_empty() && under("/mnt/us/Documents2/x").is_empty());
        assert_eq!(under("/mnt/us/Documents"), [b"/mnt/us/documents/My Books".to_vec()]);
        assert_eq!(under("/mnt/usb"), [b"/mnt/usb".to_vec()]);
        assert!(mountinfo_points(b"").is_empty());
    }

    // A book's sidecar name (2.4, issue #484): its name before the last dot, then .sdr, as the Kindle's reader and
    // KOReader name it; none for a name with no extension. And the folders a card says the Kindle uses: documents
    // itself and its dictionaries and Downloads, by name in any case, and nothing deeper or elsewhere.
    #[test]
    fn sidecar_names_and_the_kindles_folders() {
        assert_eq!(sidecar_name(b"Name.azw3").as_deref(), Some(&b"Name.sdr"[..]));
        assert_eq!(sidecar_name(b"Name.epub").as_deref(), Some(&b"Name.sdr"[..]));
        assert_eq!(sidecar_name(b"My Book.v2.pdf").as_deref(), Some(&b"My Book.v2.sdr"[..]));
        assert_eq!(sidecar_name(b"notes.txt").as_deref(), Some(&b"notes.sdr"[..]));
        assert_eq!(sidecar_name(b"README"), None);
        assert_eq!(sidecar_name(b"trailing."), None);
        let k = |p: &str| kindle_folder_path(&StoragePath::new(p.as_bytes()).unwrap());
        for p in ["documents", "Documents", "documents/dictionaries", "documents/DICTIONARIES", "documents/Downloads", "DOCUMENTS/downloads"] {
            assert!(k(p), "{p}");
        }
        for p in ["Downloads", "dictionaries", "documents/Books", "documents/dictionaries/x", "documents/Downloads/y", "fonts", "grimoire"] {
            assert!(!k(p), "{p}");
        }
    }

    // What an import holds: the paths it works on, what is inside them and the folders they are in; any case of
    // the names; and everything in the import folder while a previous run's import holds the lock.
    #[test]
    fn what_an_import_holds() {
        let held = vec![b"grimoire/import/Book.pdf".to_vec(), b"grimoire/import/Trip".to_vec()];
        let imp: &[u8] = b"grimoire/import";
        assert!(holds(b"grimoire/import/Book.pdf", &held, false, Some(imp)));
        assert!(holds(b"grimoire/import/book.PDF", &held, false, Some(imp)));
        assert!(holds(b"grimoire/import/Trip/p1.png", &held, false, Some(imp)));
        assert!(holds(b"grimoire/import/Trip", &held, false, Some(imp)));
        assert!(!holds(b"grimoire/import/Other.pdf", &held, false, Some(imp)));
        assert!(!holds(b"grimoire/import/Trip 2", &held, false, Some(imp)));
        assert!(!holds(b"grimoire/templates/a.png", &held, false, Some(imp)));
        let work = vec![b"grimoire/import/Work/A.pdf".to_vec()];
        assert!(holds(b"grimoire/import/Work", &work, false, Some(imp)));
        assert!(!holds(b"grimoire/import/Other.pdf", &[], false, Some(imp)));
        assert!(holds(b"grimoire/import/Other.pdf", &[], true, Some(imp)));
        assert!(!holds(b"grimoire/templates/a.png", &[], true, Some(imp)));
    }

    // (fork: Snip) the snip library: what is inside grimoire/snips is writable, never snips itself. // fork: Snip
    #[test]
    fn snips_is_an_own_writable_folder() {
        let base = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("grimoire-fsview-snips-{}", std::process::id()));
        let g = root.join("grimoire");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(g.join("snips")).unwrap();
        let st = FsStorage::open(root.to_str().unwrap(), g.to_str().unwrap()).unwrap();
        let file = StoragePath::new(b"grimoire/snips/x.png").unwrap();
        let dir = StoragePath::new(b"grimoire/snips").unwrap();
        assert!(st.can_write(&file));
        assert_eq!(st.own_zone(&file), Some("snips"));
        assert!(!st.can_write(&dir));
        assert_eq!(st.own_zone(&dir), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}

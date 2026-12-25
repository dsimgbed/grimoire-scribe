//! snip.rs: the snip library, `root/snips/` (fork: Snip).
//!
//! A snip is a rectangular capture of part of a page (paper, book or PDF text, highlights and ink,
//! flattened as seen) kept as an 8-bit grayscale PNG so it can be viewed in the Snips tray, pinned
//! as a reference card while writing elsewhere, or opened directly as an ordinary picture on a PC
//! and in Files.
//!
//! Each snip is one file, `root/snips/<Name>.png`. Its source facts (version, capture timestamp,
//! notebook id, stable page id, notebook title, 1-based page number, page-coordinate rect, zoom)
//! live in a PNG `tEXt` chunk with keyword `grimoire-snip`, spliced right after `IHDR`. Its payload
//! is `key=value` lines in ASCII/Latin-1 with `nbname` percent-encoded (`%`, control bytes and
//! non-ASCII UTF-8 bytes as `%XX`). A PNG without that chunk, or with a later version (`v > 1`),
//! still lists and decodes as a picture with `None` metadata.
//!
//! A snip's name is its file name (without `.png`), just as a sticker's is in `stickers.rs`: the
//! Snips tray's Rename and Files' Rename are the same act, and renaming never rewrites the PNG.
//! Names are the owner's and are never written to `grimoire.log`. Rename and delete go through
//! Files' storage layer (`FsStorage`, with `snips` in `OWN_WRITABLE`), so deleted snips go to
//! Grimoire's trash and Files' Trash restores them.
//!
//! The currently pinned card (at most one at a time) is persisted in `root/snip-pinned.txt`; if
//! that file is renamed or deleted outside the tray, `snip_pin_load` drops the stale pin file.
//!
//! The owner's order of the snips (the drawer's pick-up and drop, followed by the tray too) is
//! `root/snip-order.txt`, one file name a line, first shown first. Snips not listed there (new
//! captures, files added in Files or on a PC) come before the listed ones, newest first.

use crate::fsview::{fsview_name_check, FsStat, FsStorage, FsWriteErr, NameRule, StoragePath};
use crate::prelude::*;

/// The library's folder in the data root.
pub const SNIPS_DIR: &str = "snips";
/// At most this many snips in the library; a capture at the limit is refused.
pub const SNIPS_MAX: usize = 500;
/// Largest snip file read into memory (8 MiB).
pub const SNIP_READ_MAX: usize = 8 << 20;
/// File extension for snip pictures (any ASCII case lists and reads).
pub const SNIP_EXT: &str = ".png";
/// PNG `tEXt` chunk keyword carrying a snip's source metadata.
pub const SNIP_CHUNK_KEY: &str = "grimoire-snip";
/// Pin state file in `store_root()`, storing the pinned snip's file name and dock edge.
pub const SNIP_PIN_FILE: &str = "snip-pinned.txt";
/// The owner's order of the snips in `store_root()`: one file name a line, first shown first.
pub const SNIP_ORDER_FILE: &str = "snip-order.txt";

/// Notebook-folder file listing the pictures a placed snip made (phase B): one 6-hex-digit id a line.
pub const SNIP_PAPERS_FILE: &str = "snip-papers.txt";

/// A snip's name is at most this many bytes, matching the on-screen rename keyboard.
const SNIP_NAME_MAX: usize = KB_TEXT_MAX;
/// Standard 8-byte PNG file signature.
const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

/// Source facts embedded in a snip PNG's `grimoire-snip` `tEXt` chunk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnipMeta {
    pub v: u32,
    /// Capture timestamp in local time, `"YYYY-MM-DDTHH:MM:SS"`.
    pub created: String,
    pub nb: String,
    pub page: u32,
    pub nbname: String,
    /// 1-based page number at capture.
    pub pageno: i32,
    /// Captured area in page coordinates (pixels).
    pub rect: Rect,
    pub zoom: f32,
}

/// A snip as the library lists it: file name, display stem, and mtime `(sec, nsec)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnipEntry {
    pub file: String,
    pub name: String,
    pub mtime: (i64, i64),
}

/// Why a snip could not be saved or read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnipErr {
    /// Already at `SNIPS_MAX` snips (or no free default name).
    Full,
    /// Folder creation, PNG encoding, or atomic write failed.
    Write,
    /// Missing, not a PNG, damaged, or could not be decoded.
    NotRead,
    /// File exceeds `SNIP_READ_MAX`.
    TooLarge,
}

/// Pinned card state stored in `store_root()/snip-pinned.txt`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnipPin {
    pub file: String,
    pub bottom: bool,
}

/// User-facing toast text for a `SnipErr`.
pub fn snip_err_text(e: SnipErr) -> String {
    match e {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold, or two lines): the snip library holds
        // the most snips it can (%d, 500); the Snips sheet's Edit deletes some.
        SnipErr::Full => cformat!(tr("Snips full (%d). Delete some first."), SNIPS_MAX as i32),
        // TRANSLATORS: a toast (one line): saving a captured snip failed (for instance, storage full or read-only).
        SnipErr::Write => tr("Couldn't save the snip.").to_string(),
        // TRANSLATORS: a toast (one line): a snip file could not be read (gone, damaged, or not a PNG).
        SnipErr::NotRead => tr("Couldn't read the snip.").to_string(),
        // TRANSLATORS: a toast (one line): a snip file is larger than the 8 MB read limit.
        SnipErr::TooLarge => tr("Snip is too large.").to_string(),
    }
}

/// Path to the snips folder in the current data root (`store_root()/snips`).
pub fn snips_dir() -> String {
    format!("{}/{}", store_root(), SNIPS_DIR)
}

/// Stem of a snip file name without its `.png` extension (any ASCII case), or `None` otherwise.
fn snip_stem(file: &str) -> Option<&str> {
    let n = file.len().checked_sub(SNIP_EXT.len())?;
    (n > 0 && file.is_char_boundary(n) && file[n..].eq_ignore_ascii_case(SNIP_EXT)).then(|| &file[..n])
}

/// The snips in the owner's order (`snip-order.txt`, applied by `snip_order_apply` to `snips_by_time`).
pub fn snips_list() -> Vec<SnipEntry> {
    snip_order_apply(snips_by_time(), &snip_order_load())
}

/// Plain `*.png` files in `snips_dir()`, newest first (ties broken by higher `name_cmp`, so
/// "Snip 2" precedes "Snip 1" on whole-second filesystems), at most `SNIPS_MAX`. Symlinks,
/// subdirectories, non-UTF-8 names and names refused by `fsview::part_refused` are skipped.
fn snips_by_time() -> Vec<SnipEntry> {
    let Ok(dir) = std::fs::read_dir(snips_dir()) else { return Vec::new() };
    let mut v: Vec<SnipEntry> = Vec::new();
    for e in dir.flatten() {
        let Ok(file) = e.file_name().into_string() else { continue };
        let Some(stem) = snip_stem(&file) else { continue };
        if crate::fsview::part_refused(file.as_bytes()) || crate::fsview::part_refused(stem.as_bytes()) {
            continue;
        }
        // DirEntry::metadata uses lstat on Unix, so symlinks are not followed.
        let Ok(md) = e.metadata() else { continue };
        if !md.file_type().is_file() {
            continue;
        }
        use std::os::unix::fs::MetadataExt;
        v.push(SnipEntry { name: stem.to_string(), mtime: (md.mtime(), md.mtime_nsec()), file });
    }
    v.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| name_cmp(&b.name, &a.name)));
    v.truncate(SNIPS_MAX);
    v
}

/// All entry names currently in `snips_dir()`, lowercased for case-insensitive FAT collision checks.
fn names_taken() -> Vec<String> {
    std::fs::read_dir(snips_dir())
        .map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).map(|n| n.to_lowercase()).collect())
        .unwrap_or_default()
}

/// Whether `stem` (as either a stem or `<stem>.png`, compared without ASCII/Unicode case) is already in `names`.
fn taken(names: &[String], stem: &str) -> bool {
    let want_stem = stem.to_lowercase();
    let want_file = format!("{stem}{SNIP_EXT}").to_lowercase();
    names.iter().any(|n| {
        let low = n.to_lowercase();
        low == want_stem || low == want_file
    })
}

/// First free default snip stem (`tr("Snip %d")`, counting from 1), comparing against `names`
/// without regard to case. `None` if every number up to 10,000 is taken.
pub fn snip_free_name(names: &[String]) -> Option<String> {
    for n in 1..=10_000 {
        let mut s = String::new();
        // TRANSLATORS: the name a snip is saved under, a file name in grimoire/snips that the Snips
        // sheet's Rename changes: %d counts from 1, the first number no snip has.
        csnprintf!(&mut s, 128, tr("Snip %d"), n);
        let s = crate::stickers::sticker_name_clean(&s);
        if !s.is_empty() && !taken(names, &s) {
            return Some(s);
        }
    }
    None
}

/// A snip's name as shown on tiles and dialogs: its stem without `.png`, cleaned of invisible
/// format/direction characters as `stickers::sticker_name_shown` does.
pub fn snip_name_shown(file: &str) -> String {
    crate::stickers::sticker_name_shown(snip_stem(file).unwrap_or(file))
}

// ---- PNG CRC-32 and tEXt metadata chunk ----

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB88320u32 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();

fn crc32_png(parts: &[&[u8]]) -> u32 {
    let mut c = 0xFFFFFFFFu32;
    for part in parts {
        for &b in *part {
            c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        }
    }
    c ^ 0xFFFFFFFFu32
}

/// Percent-encodes `%`, control characters (including newline) and every non-ASCII UTF-8 byte
/// so the `tEXt` chunk payload stays pure single-line ASCII (valid PNG Latin-1).
fn pct_encode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b < 0x20 || b == b'%' || b >= 0x7F {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        } else {
            out.push(b as char);
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodes `%XX` sequences written by `pct_encode` back to UTF-8.
fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Serializes `SnipMeta` to the `key=value` lines stored in the `grimoire-snip` `tEXt` chunk.
pub fn snip_meta_text(m: &SnipMeta) -> String {
    let v = if m.v == 0 { 1 } else { m.v };
    let nbname = pct_encode(&m.nbname);
    format!(
        "v={v}\ncreated={}\nnb={}\npage={}\nnbname={nbname}\npageno={}\nrect={},{},{},{}\nzoom={}\n",
        m.created, m.nb, m.page, m.pageno, m.rect.x, m.rect.y, m.rect.w, m.rect.h, m.zoom
    )
}

/// Parses `key=value` metadata from a `grimoire-snip` chunk. Returns `None` for `v > 1`, missing
/// or zero `v`, missing/empty `nb`, or missing `page`. Unknown keys are ignored for forward compatibility.
pub fn snip_meta_parse(text: &str) -> Option<SnipMeta> {
    let mut v: Option<u32> = None;
    let mut created = String::new();
    let mut nb: Option<String> = None;
    let mut page: Option<u32> = None;
    let mut nbname = String::new();
    let mut pageno: i32 = 0;
    let mut rect = Rect::default();
    let mut zoom: f32 = 0.0;

    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let Some((k, val)) = line.split_once('=') else { continue };
        match k {
            "v" => v = Some(val.parse::<u32>().ok()?),
            "created" => created = val.to_string(),
            "nb" => nb = Some(val.to_string()),
            "page" => page = Some(val.parse::<u32>().ok()?),
            "nbname" => nbname = pct_decode(val),
            "pageno" => pageno = val.parse::<i32>().ok()?,
            "rect" => {
                let mut it = val.split(',');
                let x = it.next()?.parse::<i32>().ok()?;
                let y = it.next()?.parse::<i32>().ok()?;
                let w = it.next()?.parse::<i32>().ok()?;
                let h = it.next()?.parse::<i32>().ok()?;
                if it.next().is_some() {
                    return None;
                }
                rect = Rect { x, y, w, h };
            }
            "zoom" => {
                let z = val.parse::<f32>().ok()?;
                if !z.is_finite() {
                    return None;
                }
                zoom = z;
            }
            _ => {}
        }
    }

    let v = v?;
    if v == 0 || v > 1 {
        return None;
    }
    let nb = nb.filter(|s| !s.is_empty())?;
    let page = page?;
    Some(SnipMeta { v, created, nb, page, nbname, pageno, rect, zoom })
}

/// Splices a `grimoire-snip` `tEXt` chunk right after `IHDR` in a PNG byte slice.
pub fn snip_png_with_meta(png: &[u8], meta: &SnipMeta) -> Option<Vec<u8>> {
    if png.len() < 20 || png[..8] != PNG_SIG {
        return None;
    }
    let ihdr_len = u32::from_be_bytes(png[8..12].try_into().ok()?) as usize;
    if &png[12..16] != b"IHDR" {
        return None;
    }
    let after_ihdr = 16usize.checked_add(ihdr_len)?.checked_add(4)?;
    if after_ihdr > png.len() {
        return None;
    }

    let text = snip_meta_text(meta);
    let data_len = SNIP_CHUNK_KEY.len().checked_add(1)?.checked_add(text.len())?;
    let data_len_u32 = u32::try_from(data_len).ok()?;
    let crc = crc32_png(&[b"tEXt", SNIP_CHUNK_KEY.as_bytes(), &[0u8], text.as_bytes()]);

    let mut out = Vec::with_capacity(png.len() + 12 + data_len);
    out.extend_from_slice(&png[..after_ihdr]);
    out.extend_from_slice(&data_len_u32.to_be_bytes());
    out.extend_from_slice(b"tEXt");
    out.extend_from_slice(SNIP_CHUNK_KEY.as_bytes());
    out.push(0);
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&png[after_ihdr..]);
    Some(out)
}

/// Walks a PNG's chunks up to the first `IDAT` (or `IEND`) and parses the `grimoire-snip` `tEXt`
/// chunk if present. Returns `None` when the chunk is absent, malformed, or of a later version.
pub fn snip_png_meta(png: &[u8]) -> Option<SnipMeta> {
    if png.len() < 8 || png[..8] != PNG_SIG {
        return None;
    }
    let mut at = 8usize;
    while at.checked_add(12).is_some_and(|e| e <= png.len()) {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().ok()?) as usize;
        let ctype = &png[at + 4..at + 8];
        let data_start = at + 8;
        let data_end = data_start.checked_add(len)?;
        let next = data_end.checked_add(4)?;
        if next > png.len() {
            return None;
        }
        if ctype == b"IDAT" || ctype == b"IEND" {
            return None;
        }
        if ctype == b"tEXt" {
            let data = &png[data_start..data_end];
            if let Some(nul) = data.iter().position(|&b| b == 0) {
                if &data[..nul] == SNIP_CHUNK_KEY.as_bytes() {
                    // PNG tEXt values are ISO-8859-1 (Latin-1); widen bytes directly to Unicode scalars.
                    let text: String = data[nul + 1..].iter().map(|&b| b as char).collect();
                    return snip_meta_parse(&text);
                }
            }
        }
        at = next;
    }
    None
}

// ---- encode, write, read ----

/// Encodes grayscale `Canvas` `c` as a 1-channel PNG in memory via `stbi_write_png_to_mem`.
pub fn snip_encode(c: &Canvas) -> Option<Vec<u8>> {
    if c.w <= 0 || c.h <= 0 || c.stride < c.w {
        return None;
    }
    let need = (c.h as usize).checked_mul(c.stride as usize)?;
    if c.px.len() < need {
        return None;
    }
    let mut len: libc::c_int = 0;
    // SAFETY: px holds at least h rows of stride bytes (verified above), which stb reads for
    // w x h one-component gray pixels; len receives the size of the malloc block it returns.
    let p = unsafe { crate::ffi_stb::stbi_write_png_to_mem(c.px.as_ptr(), c.stride, c.w, c.h, 1, &mut len) };
    if p.is_null() {
        return None;
    }
    if len <= 0 {
        // SAFETY: p came from stb's malloc; free once.
        unsafe { libc::free(p as *mut libc::c_void) };
        return None;
    }
    // SAFETY: p points at len bytes that stb wrote; they are copied out and the block is freed once.
    let png = unsafe { std::slice::from_raw_parts(p, len as usize).to_vec() };
    // SAFETY: see above; nothing uses p after this.
    unsafe { libc::free(p as *mut libc::c_void) };
    Some(png)
}

/// Ensures `snips_dir()` exists.
fn snip_dir_made() -> Result<String, SnipErr> {
    let dir = snips_dir();
    match std::fs::create_dir(&dir) {
        Ok(()) => qlog!("snips: made the snips folder"),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            qlog!("snips: the folder could not be made (%s)", &e.to_string());
            return Err(SnipErr::Write);
        }
    }
    Ok(dir)
}

/// Encodes `c` with `meta` and writes it atomically to `snips_dir()` under the first free
/// default name (`"Snip 1.png"`, ...). Returns the file name written.
pub fn snip_write(c: &Canvas, meta: &SnipMeta) -> Result<String, SnipErr> {
    if snips_list().len() >= SNIPS_MAX {
        return Err(SnipErr::Full);
    }
    let dir = snip_dir_made()?;
    let stem = snip_free_name(&names_taken()).ok_or(SnipErr::Full)?;
    let raw = snip_encode(c).ok_or(SnipErr::Write)?;
    let png = snip_png_with_meta(&raw, meta).ok_or(SnipErr::Write)?;
    let file = format!("{stem}{SNIP_EXT}");
    if write_file_atomic(&format!("{dir}/{file}"), &png) != 0 {
        return Err(SnipErr::Write);
    }
    // Size only: never log a user-visible file or notebook name.
    qlog!("snips: saved one (%d bytes)", png.len() as i32);
    Ok(file)
}

/// Reads snip `file` from `snips_dir()` (plain file, at most `SNIP_READ_MAX`), parses any
/// `grimoire-snip` metadata chunk, and decodes its pixels to a grayscale `Canvas`.
pub fn snip_read(file: &str) -> Result<(Canvas, Option<SnipMeta>), SnipErr> {
    if file.contains('/') || crate::fsview::part_refused(file.as_bytes()) || snip_stem(file).is_none() {
        return Err(SnipErr::NotRead);
    }
    let path = format!("{}/{}", snips_dir(), file);
    let Some(data) = bgimage_read(&path, SNIP_READ_MAX) else {
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EFBIG) {
            return Err(SnipErr::TooLarge);
        }
        return Err(SnipErr::NotRead);
    };
    if data.len() < 8 || data[..8] != PNG_SIG {
        return Err(SnipErr::NotRead);
    }
    let meta = snip_png_meta(&data);
    let mut pic = BgPicture::default();
    let mut why: &'static str = "";
    if bgimage_decode(&data, &mut pic, &mut why) != 0 {
        return Err(SnipErr::NotRead);
    }
    let mut c = Canvas::default();
    if bgimage_luma(&pic, &mut c) != 0 {
        return Err(SnipErr::NotRead);
    }
    Ok((c, meta))
}

// ---- rename and trash through Files' storage layer ----

/// Opens Files' storage layer on the storage holding `store_root()` so rename and trash match
/// Files' rules and trash records restore back to `grimoire/snips`.
fn snip_storage() -> Option<FsStorage> {
    let g = store_root();
    let root = crate::pdfimport::grimoire_rel()
        .and_then(|_| crate::pdfimport::storage_root())
        .or_else(|| std::path::Path::new(&g).parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()).map(str::to_string))?;
    FsStorage::open(&root, &g).ok()
}

fn snip_at(st: &FsStorage, file: &str) -> Option<(StoragePath, FsStat)> {
    let p = st.grimoire_rel()?.join(SNIPS_DIR.as_bytes())?.join(file.as_bytes())?;
    let stat = st.stat(&p, false).ok()?;
    Some((p, stat))
}

/// Renames snip `file` to `name` (keeping its original extension) through `FsStorage::rename`.
/// Returns `Ok(Some(new_file))` when renamed, `Ok(None)` when `name` is empty or unchanged.
pub fn snip_rename(file: &str, name: &str) -> Result<Option<String>, crate::stickers::StickerRenameErr> {
    let refuse = |text: String, keep_typing: bool| Err(crate::stickers::StickerRenameErr { text, keep_typing });
    let Some(stem) = snip_stem(file).filter(|_| !file.contains('/')) else {
        // TRANSLATORS: a toast on the Snips sheet: the snip could not be renamed. One line.
        return refuse(tr("Couldn't rename.").to_string(), false);
    };
    if name.is_empty() || name == stem {
        return Ok(None);
    }
    let new_file = format!("{name}{}", &file[stem.len()..]);
    if name.len() > SNIP_NAME_MAX {
        return refuse(crate::browser::name_refusal(NameRule::TooLong, file.as_bytes(), new_file.as_bytes()), true);
    }
    let rule = fsview_name_check(stem.as_bytes(), name.as_bytes(), true).and_then(|_| fsview_name_check(file.as_bytes(), new_file.as_bytes(), false));
    if let Err(rule) = rule {
        return refuse(crate::browser::name_refusal(rule, file.as_bytes(), new_file.as_bytes()), true);
    }
    if crate::fsview::part_refused(name.as_bytes()) {
        return refuse(tr("Couldn't rename.").to_string(), true);
    }
    let own = file.to_lowercase();
    if names_taken().iter().any(|n| *n != own && *n == new_file.to_lowercase()) {
        // TRANSLATORS: a toast over the rename keyboard on the Snips sheet: another snip has that name
        // (compared without regard to capitals). One line of about 1500 px at 44 px.
        return refuse(tr("That name is taken.").to_string(), true);
    }
    let Some(st) = snip_storage() else { return refuse(tr("Couldn't rename.").to_string(), false) };
    let Some((p, stat)) = snip_at(&st, file) else { return refuse(tr("Couldn't rename.").to_string(), false) };
    match st.rename(&p, &stat, new_file.as_bytes()) {
        Ok(_) => {
            qlog!("snips: renamed one");
            snip_order_rename(file, &new_file);
            Ok(Some(new_file))
        }
        Err(FsWriteErr::Name(rule)) => refuse(crate::browser::name_refusal(rule, file.as_bytes(), new_file.as_bytes()), true),
        Err(FsWriteErr::Exists) => refuse(tr("That name is taken.").to_string(), true),
        Err(FsWriteErr::TooLong) => refuse(crate::browser::name_refusal(NameRule::TooLong, file.as_bytes(), new_file.as_bytes()), true),
        Err(e) => {
            qlog!("snips: a rename was refused (%s)", &format!("{e:?}"));
            refuse(tr("Couldn't rename.").to_string(), false)
        }
    }
}

/// Moves snip `file` to Grimoire's trash through `FsStorage::trash` so Files' Trash can restore it.
pub fn snip_trash(file: &str) -> Result<Vec<u8>, FsWriteErr> {
    if snip_stem(file).is_none() || file.contains('/') {
        return Err(FsWriteErr::Refused);
    }
    let st = snip_storage().ok_or(FsWriteErr::Refused)?;
    let (p, stat) = snip_at(&st, file).ok_or(FsWriteErr::Changed)?;
    let entry = st.trash(&p, &stat)?;
    qlog!("snips: one went to the trash");
    Ok(entry)
}

// ---- the owner's order ----

fn order_file_path() -> String {
    format!("{}/{}", store_root(), SNIP_ORDER_FILE)
}

/// Whether `f` is a name a snip file can have here (one path part, `.png`, no line breaks).
fn snip_file_name_ok(f: &str) -> bool {
    !f.is_empty()
        && !f.contains(['/', '\n', '\r', '\0'])
        && snip_stem(f).is_some()
        && !crate::fsview::part_refused(f.as_bytes())
}

/// The saved order (`snip-order.txt`): file names, first shown first. Missing or unreadable: empty.
pub fn snip_order_load() -> Vec<String> {
    let Some(bytes) = read_file_max(&order_file_path(), 64 * 1024) else { return Vec::new() };
    let Ok(text) = std::str::from_utf8(&bytes) else { return Vec::new() };
    text.lines().map(str::trim).filter(|l| snip_file_name_ok(l)).map(str::to_string).collect()
}

/// Saves the order atomically (invalid names left out). Returns `0` on success.
pub fn snip_order_save(files: &[String]) -> i32 {
    let mut text = String::new();
    for f in files.iter().filter(|f| snip_file_name_ok(f)) {
        text.push_str(f);
        text.push('\n');
    }
    write_file_atomic(&order_file_path(), text.as_bytes())
}

/// `by_time` (newest first) in the owner's order: entries not in `order` first, as they come, then
/// the listed ones in `order`'s order. Names in `order` with no entry are ignored.
pub fn snip_order_apply(by_time: Vec<SnipEntry>, order: &[String]) -> Vec<SnipEntry> {
    let (mut listed, mut out): (Vec<SnipEntry>, Vec<SnipEntry>) = by_time.into_iter().partition(|e| order.contains(&e.file));
    listed.sort_by_key(|e| order.iter().position(|f| *f == e.file));
    out.append(&mut listed);
    out
}

/// `files` with the one at `from` now at index `to` (it takes the tapped one's place, the others shift;
/// `to == files.len()` is the end).
pub fn snip_order_moved(files: &[String], from: usize, to: usize) -> Vec<String> {
    let mut v = files.to_vec();
    if from >= v.len() {
        return v;
    }
    let f = v.remove(from);
    v.insert(to.min(v.len()), f);
    v
}

/// Replaces `old` by `new` in the saved order, if it is listed there.
fn snip_order_rename(old: &str, new: &str) {
    let mut order = snip_order_load();
    if let Some(i) = order.iter().position(|f| f == old) {
        order[i] = new.to_string();
        snip_order_save(&order);
    }
}

/// A snip's width and height from its PNG header (no decode), or `None`.
pub fn snip_png_size(file: &str) -> Option<(i32, i32)> {
    use std::io::Read;
    if !snip_file_name_ok(file) {
        return None;
    }
    let mut head = [0u8; 24];
    std::fs::File::open(format!("{}/{}", snips_dir(), file)).ok()?.read_exact(&mut head).ok()?;
    if head[..8] != PNG_SIG || &head[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    (w > 0 && h > 0 && w <= i32::MAX as u32 && h <= i32::MAX as u32).then_some((w as i32, h as i32))
}

// ---- pinned card persistence ----

fn pin_file_path() -> String {
    format!("{}/{}", store_root(), SNIP_PIN_FILE)
}

/// Loads the pinned snip from `store_root()/snip-pinned.txt`. If the pin file is invalid or its
/// target snip no longer exists as a regular file in `snips_dir()`, removes the pin file and returns `None`.
pub fn snip_pin_load() -> Option<SnipPin> {
    let path = pin_file_path();
    let bytes = read_file_max(&path, 1024)?;
    let text = std::str::from_utf8(&bytes).ok();
    let mut file: Option<String> = None;
    let mut bottom = false;
    if let Some(text) = text {
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "file" => file = Some(v.to_string()),
                "pos" => bottom = v == "bottom",
                "bottom" => bottom = v == "1" || v == "true",
                _ => {}
            }
        }
    }
    let valid_file = file.filter(|f| !f.is_empty() && !f.contains('/') && snip_stem(f).is_some() && !crate::fsview::part_refused(f.as_bytes()));
    if let Some(f) = valid_file {
        let target = format!("{}/{}", snips_dir(), f);
        if std::fs::symlink_metadata(&target).is_ok_and(|md| md.file_type().is_file()) {
            return Some(SnipPin { file: f, bottom });
        }
    }
    let _ = std::fs::remove_file(&path);
    None
}

/// Saves `p` atomically to `store_root()/snip-pinned.txt`, or removes the pin file when `p` is `None`.
/// Returns `0` on success.
pub fn snip_pin_save(p: Option<&SnipPin>) -> i32 {
    let path = pin_file_path();
    let Some(pin) = p else {
        return match std::fs::remove_file(&path) {
            Ok(()) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(_) => -1,
        };
    };
    if pin.file.is_empty()
        || pin.file.contains('/')
        || pin.file.contains('\n')
        || pin.file.contains('\r')
        || pin.file.contains('\0')
        || snip_stem(&pin.file).is_none()
        || crate::fsview::part_refused(pin.file.as_bytes())
    {
        return -1;
    }
    let pos = if pin.bottom { "bottom" } else { "top" };
    let text = format!("file={}\npos={pos}\n", pin.file);
    write_file_atomic(&path, text.as_bytes())
}

// ---- placed snips (phase B): the pictures a placed snip made, per notebook ----

fn snip_papers_path(nb: &str) -> Option<String> {
    let mut dir = String::new();
    if store_notebook_dir(nb, &mut dir, 600) != 0 {
        return None;
    }
    Some(format!("{dir}/{SNIP_PAPERS_FILE}"))
}

fn snip_papers_parse(text: &str) -> Vec<u32> {
    text.lines()
        .filter_map(|l| u32::from_str_radix(l.split_whitespace().next().unwrap_or(""), 16).ok())
        .filter(|&id| id != 0 && id <= 0xFF_FFFF)
        .collect()
}

/// The picture ids a placed snip made in notebook `nb` (empty when none, or the list does not read).
pub fn snip_papers_load(nb: &str) -> Vec<u32> {
    let Some(path) = snip_papers_path(nb) else { return Vec::new() };
    match std::fs::read(&path) {
        Ok(data) => snip_papers_parse(&String::from_utf8_lossy(&data)),
        Err(_) => Vec::new(),
    }
}

/// What the list says of a placed picture (phase A, pick-up): the paper it was placed onto, where the snip went (page
/// px), its scale and its file. A line of only the id (an earlier build's) has none of it.
#[derive(Clone, Debug, PartialEq)]
pub struct SnipPlaced {
    pub id: u32,
    pub base: PaperKind,
    pub rect: Rect,
    pub scale: f32,
    pub file: String,
}

/// The line `<id> <base, 8 hex> <x>,<y>,<w>,<h> <scale> <file>` (the file last: it may hold spaces).
pub fn snip_placed_line(p: &SnipPlaced) -> String {
    format!("{:06x} {:08x} {},{},{},{} {} {}", p.id, p.base.0, p.rect.x, p.rect.y, p.rect.w, p.rect.h, p.scale, p.file)
}

fn snip_placed_parse(line: &str) -> Option<SnipPlaced> {
    let mut it = line.splitn(5, ' ');
    let id = u32::from_str_radix(it.next()?, 16).ok()?;
    let base = PaperKind(u32::from_str_radix(it.next()?, 16).ok()?);
    let r: Vec<i32> = it.next()?.split(',').map(|v| v.parse().ok()).collect::<Option<_>>()?;
    let scale: f32 = it.next()?.parse().ok()?;
    let file = it.next()?.trim_end().to_string();
    if r.len() != 4 || r[2] < 1 || r[3] < 1 || !(scale > 0.0) || file.is_empty() || file.contains('/') {
        return None;
    }
    Some(SnipPlaced { id, base, rect: Rect { x: r[0], y: r[1], w: r[2], h: r[3] }, scale, file })
}

/// The list's record of placed picture `id` in notebook `nb` (its last), or None.
pub fn snip_placed_find(nb: &str, id: u32) -> Option<SnipPlaced> {
    let path = snip_papers_path(nb)?;
    let data = std::fs::read(&path).ok()?;
    String::from_utf8_lossy(&data).lines().filter_map(snip_placed_parse).filter(|p| p.id == id).last()
}

/// Adds picture `id` to notebook `nb`'s list (atomically, the lines already there kept as they are), with its
/// record when given. Whether the list holds it now: false, and the file left alone, when it is there but does not
/// read.
pub fn snip_papers_add_placed(nb: &str, id: u32, rec: Option<&SnipPlaced>) -> bool {
    let Some(path) = snip_papers_path(nb) else { return false };
    let mut text = match std::fs::read(&path) {
        Ok(data) => String::from_utf8_lossy(&data).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return false,
    };
    if snip_papers_parse(&text).contains(&id) {
        return true;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    match rec {
        Some(r) => text.push_str(&snip_placed_line(&SnipPlaced { id, ..r.clone() })),
        None => text.push_str(&format!("{id:06x}")),
    }
    text.push('\n');
    write_file_atomic(&path, text.as_bytes()) == 0
}

/// Adds picture `id` to notebook `nb`'s list with no record (see snip_papers_add_placed).
pub fn snip_papers_add(nb: &str, id: u32) -> bool {
    snip_papers_add_placed(nb, id, None)
}

/// Whether `paper` is a picture a placed snip made in notebook `nb`: a page added after such a page gets the
/// notebook's paper, not the snip (store_new_page_paper). One small read for an image paper of the template role,
/// nothing for any other paper.
pub fn snip_is_placed_paper(nb: &NotebookInfo, paper: PaperKind) -> bool {
    paper_is_image(paper) && !paper_is_document(paper) && snip_papers_load(nb.id.as_str()).contains(&paper_image_id(paper))
}

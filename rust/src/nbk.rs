//! Kindle Scribe notebooks: the `.notebooks/<id>/nbk` files imported as Grimoire notebooks.
//!
//! An `nbk` is a SQLite database wrapped in 1 KiB "fingerprint" records every 1 MiB (Amazon's
//! wrapping: SQLite sees a corrupt file until they are removed). Its tables hold Ion fragments:
//! `$ion_symbol_table` names the local symbols, and each other row is one annotated Ion value.
//! A notebook's pages are `$260` fragments (`nmdl.canvas_width/height`), their ink hangs off the
//! page's content (`$141`) and the stories it refers to (`$176`), and each stroke is a struct with
//! `nmdl.type = "nmdl.stroke"`: bounds, thickness, brush, and the point arrays in Amazon's
//! delta-of-delta encoding (docs/KINDLE.md, Kindle notebooks).
//!
//! This module is pure: bytes in, pages out. `bgwork_template.rs` writes the notebook in the
//! import child (the import-folder pipeline), a page at a time (`nbk_open`, `NbkDoc::page`).
//!
//! Memory (issue #467): an `nbk` can be 100 MB and the import child's address space is capped
//! (childcaps.rs), so the file is held once. Its fingerprint records are taken out in place; the
//! tables are walked for where each row lies, not for copies of the rows; each fragment is read
//! from the database, looked at and let go of; and a page's fragments are read again when that
//! page is asked for. What is held besides the file is an index of the fragments and one page.
//!
//! Cost: a file not as the Scribe writes it is refused, not followed for long. A table's walk visits
//! each page once and its rows claim no more bytes than the file holds; an Ion value nests at most
//! ION_MAX_DEPTH deep; a page's story walk has a budget (NBK_MAX_VISITS), and all the pages together
//! have one too, a multiple of the file (NBK_WORK_TIMES). So reading a notebook costs a bounded
//! multiple of its size, whatever is in it.

use crate::prelude::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

/// the fingerprint record at offset 1024 and after every 1 MiB + 1 KiB of file
const FP_OFFSET: usize = 1024;
const FP_RECORD_LEN: usize = 1024;
const FP_DATA_LEN: usize = 1024 * 1024;
const FP_SIG: [u8; 4] = [0xFA, 0x50, 0x0A, 0x5F];

/// an `nbk` bigger than this is not read (the Scribe's notebooks are far smaller: 512 MiB is the
/// PDF import's own ceiling, and this is held in memory whole)
pub const NBK_MAX_BYTES: usize = 256 << 20;
/// a page keeps no more ink than this from an import (a page of the Scribe's own holds far fewer)
const NBK_MAX_STROKES: usize = 20_000;
const NBK_MAX_POINTS: usize = 400_000;
/// the recursion through a page's stories is stopped here
const NBK_MAX_DEPTH: usize = 12;
/// A page's walk through its content and the stories it names looks at no more values than this, ten
/// times the strokes a page may keep: past it the page is not read (the depth alone does not keep a walk
/// short when stories name one another).
const NBK_MAX_VISITS: usize = 10 * NBK_MAX_STROKES;
/// What the pages may cost in all, a page at a time: the fragments they read again and the stroke points
/// they decode, in bytes, and NBK_VISIT_COST for each value they look at; at most this many times the
/// database's size (never less than NBK_WORK_FLOOR). In a notebook of the Scribe's own each story is one
/// page's, so its pages cost less than the database once over.
const NBK_WORK_TIMES: usize = 8;
const NBK_WORK_FLOOR: usize = 64 << 20;
const NBK_VISIT_COST: usize = 64;
/// A layout's drawing holds at most this many shapes, and its paths this many numbers in all (the
/// Scribe's busiest template holds about a fifth of the shapes and a quarter of the numbers); its box
/// is 1 to NBK_LAYOUT_MAX_SIDE pixels a side, and its numbers lie within NBK_LAYOUT_REACH boxes of it.
/// One past any of them does not read.
pub const NBK_LAYOUT_MAX_SHAPES: usize = 4096;
pub const NBK_LAYOUT_MAX_NUMBERS: usize = 192_000;
pub const NBK_LAYOUT_MAX_SIDE: f64 = 16384.0;
pub const NBK_LAYOUT_REACH: f64 = 4.0;
/// a stroke's dash pattern has at most this many lengths
pub const NBK_LAYOUT_MAX_DASHES: usize = 16;

/// The Scribe's canvas: 15624 x 20832 at 2520 units per inch (a page of ours is that at the
/// device's dpi: 1860 x 2480 at 300).
const NBK_CANVAS_W: f64 = 15624.0;
const NBK_CANVAS_H: f64 = 20832.0;
/// A page's canvas sides are 1 to this (the Scribe's are some 20,000): one outside it, or not a finite
/// number, is the Scribe's own.
pub const NBK_CANVAS_MAX: f64 = 1e6;
const NBK_PPI: f64 = 2520.0;

#[derive(Clone, Debug, Default)]
pub struct NbkStroke {
    /// canvas units, absolute (bounds already added)
    pub points: Vec<(f64, f64)>,
    /// 0..1, one per point (empty when the notebook stores none)
    pub pressure: Vec<f32>,
    /// canvas units
    pub thickness: f64,
    /// Amazon's brush: 0 original pen, 1 highlighter, 5 pencil, 6 fountain pen, 7 pen/marker, 9 shader
    pub brush: i64,
}

#[derive(Clone, Debug, Default)]
pub struct NbkPage {
    pub canvas_w: f64,
    pub canvas_h: f64,
    pub strokes: Vec<NbkStroke>,
    /// the layout the Scribe drew the page on (its template)
    pub layout: NbkLayoutRef,
}

/// Which layout a page is on: none (plain paper), one the notebook names but does not hold, or one of
/// its template pages (NbkDoc::layout reads it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NbkLayoutRef {
    #[default]
    Plain,
    Missing,
    At(NbkTemplate),
}

/// One of a notebook's template pages (an index into its fragments: only its NbkDoc reads it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NbkTemplate(usize);

/// A layout's drawing as the notebook holds it (a Scribe template's vector graphic): its box, in the
/// template's own pixels, and its shapes in the order they are drawn. A page's layout covers the page:
/// the box is fitted to the page's canvas, keeping its aspect, and centred (as an SVG viewer draws it).
#[derive(Clone, Debug, Default)]
pub struct NbkLayout {
    pub w: f64,
    pub h: f64,
    pub shapes: Vec<NbkShape>,
}

/// One shape of a layout: its outline (the box's pixels), filled and/or stroked as SVG draws a path.
#[derive(Clone, Debug, Default)]
pub struct NbkShape {
    pub path: Vec<NbkSeg>,
    pub fill: Option<NbkPaint>,
    pub stroke: Option<NbkPen>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NbkSeg {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

/// A colour (ARGB, as the notebook stores it) and an opacity (0 to 1) over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NbkPaint {
    pub argb: u32,
    pub opacity: f64,
}

/// How a shape's outline is stroked (SVG's stroke properties; widths and dashes in the box's pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct NbkPen {
    pub paint: NbkPaint,
    pub width: f64,
    pub cap: NbkCap,
    pub join: NbkJoin,
    pub miter_limit: f64,
    /// dash and gap lengths, in turn (empty: solid)
    pub dashes: Vec<f64>,
    pub dash_offset: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NbkCap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NbkJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, Default)]
pub struct NbkNotebook {
    /// the notebook's own title, when its metadata holds one
    pub title: String,
    pub pages: Vec<NbkPage>,
    pub strokes: usize,
    pub points: usize,
}

// ---- the container ----

/// Whether `data` carries Amazon's fingerprint records, each where this build expects one. A file that
/// is a plain SQLite database, is too short to carry one, or is wrapped some other way is not.
fn fingerprinted(data: &[u8]) -> bool {
    if data.len() < FP_OFFSET + FP_RECORD_LEN || data[FP_OFFSET..FP_OFFSET + 4] != FP_SIG {
        return false;
    }
    let mut off = FP_OFFSET;
    while data.len() >= off + FP_RECORD_LEN {
        if data[off..off + 4] != FP_SIG {
            // not the wrapping this build knows: leave the file alone rather than cut good bytes
            return false;
        }
        off += FP_DATA_LEN + FP_RECORD_LEN;
    }
    true
}

/// Strips Amazon's KDF fingerprint records. A file that is already a plain SQLite database (or is
/// too short to carry a fingerprint) is returned as it is.
pub fn unwrap_fingerprints(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    unwrap_fingerprints_in_place(&mut out);
    out
}

/// unwrap_fingerprints in the file's own buffer: each 1 MiB of data moves down over the record before
/// it, and the end is cut. (A second buffer would be a second copy of a file that can be 100 MB.)
fn unwrap_fingerprints_in_place(data: &mut Vec<u8>) {
    if !fingerprinted(data) {
        return;
    }
    let mut to = FP_OFFSET;
    let mut off = FP_OFFSET;
    while data.len() >= off + FP_RECORD_LEN {
        let next = off + FP_DATA_LEN + FP_RECORD_LEN;
        let end = next.min(data.len());
        data.copy_within(off + FP_RECORD_LEN..end, to);
        to += end - (off + FP_RECORD_LEN);
        off = next;
    }
    data.truncate(to);
}

// ---- a read-only SQLite reader (just what a table of blobs needs) ----

struct Sqlite<'a> {
    b: &'a [u8],
    page: usize,
    usable: usize,
}

/// Where a table row's payload lies: the cell's bytes on its leaf page from the payload on (to the
/// page's end), and the payload's whole length (more than those bytes when it overflows).
#[derive(Clone, Copy, Debug)]
struct Cell {
    start: usize,
    end: usize,
    len: usize,
}

/// The pages a table's walk has been through, by number: in a SQLite file each page has one place, a
/// B-tree page or one cell's overflow page, so a walk that comes to a page twice is not reading a table.
struct PageSet(Vec<u64>);

impl PageSet {
    fn new(pages: usize) -> PageSet {
        PageSet(vec![0; pages / 64 + 1])
    }

    /// Notes page n (one page_off found in the file); false when it was noted before.
    fn first(&mut self, n: u32) -> bool {
        let (word, bit) = (n as usize / 64, 1u64 << (n % 64));
        let Some(w) = self.0.get_mut(word) else { return false };
        let new = *w & bit == 0;
        *w |= bit;
        new
    }
}

/// A table's walk: the rows found so far (at most max_rows), the bytes their payloads claim, and the
/// pages it has been through.
struct Walk {
    out: Vec<Cell>,
    max_rows: usize,
    claimed: usize,
    seen: PageSet,
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some((*b.get(at)? as usize) << 8 | *b.get(at + 1)? as usize)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some((*b.get(at)? as u32) << 24 | (*b.get(at + 1)? as u32) << 16 | (*b.get(at + 2)? as u32) << 8 | *b.get(at + 3)? as u32)
}

impl<'a> Sqlite<'a> {
    fn new(b: &'a [u8]) -> Option<Sqlite<'a>> {
        if b.get(..16)? != b"SQLite format 3\0" {
            return None;
        }
        let mut page = be16(b, 16)?;
        if page == 1 {
            page = 65536;
        }
        if page < 512 || page > 65536 {
            return None;
        }
        let reserved = *b.get(20)? as usize;
        if reserved >= page {
            return None;
        }
        Some(Sqlite { b, page, usable: page - reserved })
    }

    fn page_off(&self, n: u32) -> Option<usize> {
        let off = (n as usize).checked_sub(1)?.checked_mul(self.page)?;
        if off.checked_add(self.page)? > self.b.len() {
            return None;
        }
        Some(off)
    }

    /// How many whole pages the file holds.
    fn pages(&self) -> usize {
        self.b.len() / self.page
    }

    /// SQLite's big-endian 7-bit varint (up to nine bytes).
    fn varint(&self, at: &mut usize) -> Option<u64> {
        let mut v: u64 = 0;
        for i in 0..9 {
            let byte = *self.b.get(*at)?;
            *at += 1;
            if i == 8 {
                v = (v << 8) | byte as u64;
                return Some(v);
            }
            v = (v << 7) | (byte & 0x7F) as u64;
            if byte & 0x80 == 0 {
                return Some(v); // SQLite: the high bit says more bytes follow
            }
        }
        None
    }

    /// A cell's payload, its local bytes and then its overflow chain's, piece by piece to `piece` with the
    /// page each lies on (0 for the local bytes). None when it does not read, or when `piece` refuses a
    /// piece (some pieces may have gone to `piece` by then).
    fn payload_pieces(&self, c: Cell, mut piece: impl FnMut(u32, &'a [u8]) -> Option<()>) -> Option<()> {
        let raw = self.b.get(c.start..c.end)?;
        let payload_len = c.len;
        if payload_len > self.b.len() {
            return None;
        }
        let max_local = self.usable.checked_sub(35)?;
        let mut local = payload_len;
        if payload_len > max_local {
            let min_local = ((self.usable - 12) * 32 / 255).saturating_sub(23);
            let k = min_local + (payload_len - min_local) % (self.usable - 4);
            local = if k <= max_local { k } else { min_local };
        }
        // (a cell cut short by its page's end gives what is there)
        let head = raw.get(..local.min(raw.len()))?;
        piece(0, head)?;
        if payload_len <= max_local {
            return Some(());
        }
        // an overflow page: its next page number, then usable-4 bytes of the payload
        let mut got = head.len();
        let mut next = be32(raw, local)?;
        // (a chain longer than the file has pages goes round)
        let mut guard = 0;
        while got < payload_len {
            guard += 1;
            if guard > self.pages() {
                return None;
            }
            let off = self.page_off(next)?;
            let avail = (self.usable - 4).min(payload_len - got);
            piece(next, self.b.get(off + 4..off + 4 + avail)?)?;
            got += avail;
            if got >= payload_len {
                break;
            }
            next = be32(self.b, off)?;
        }
        Some(())
    }

    /// A cell's payload: where it lies in the file when it fits its page, else gathered with its
    /// overflow chain into a buffer of its own.
    fn payload(&self, c: Cell) -> Option<Cow<'a, [u8]>> {
        if c.len <= self.usable.checked_sub(35)? {
            let mut head = None;
            self.payload_pieces(c, |_, p| {
                head = Some(p);
                Some(())
            })?;
            return head.map(Cow::Borrowed);
        }
        if c.len > self.b.len() {
            return None;
        }
        let mut out = Vec::with_capacity(c.len);
        self.payload_pieces(c, |_, p| {
            out.extend_from_slice(p);
            Some(())
        })?;
        Some(Cow::Owned(out))
    }

    fn walk_leaf(&self, base: usize, hdr: usize, w: &mut Walk) -> Option<()> {
        let ncell = be16(self.b, hdr + 3)?;
        let ptr = hdr + 8;
        let page_end = (base + self.usable).min(self.b.len());
        // (a page's cell pointers lie on the page)
        if ptr + 2 * ncell > page_end {
            return None;
        }
        for i in 0..ncell {
            if w.out.len() >= w.max_rows {
                return Some(());
            }
            // (a cell's pointer is from the start of its page, the file header included on page 1)
            let cell = base + be16(self.b, ptr + 2 * i)?;
            let mut at = cell;
            let payload_len = usize::try_from(self.varint(&mut at)?).ok()?;
            let _rowid = self.varint(&mut at)?;
            // Every payload byte has a place of its own in the file: rows that claim more bytes in all
            // than the file holds are not a table's.
            w.claimed = w.claimed.checked_add(payload_len)?;
            if w.claimed > self.b.len() {
                return None;
            }
            let c = Cell { start: at.min(page_end), end: page_end, len: payload_len };
            // (its overflow chain is followed now, copying nothing: a row that does not read fails the
            // whole table here, before any of its rows is used)
            let seen = &mut w.seen;
            self.payload_pieces(c, |page, _| (page == 0 || seen.first(page)).then_some(()))?;
            w.out.push(c);
        }
        Some(())
    }

    fn walk(&self, page: u32, w: &mut Walk, depth: usize) -> Option<()> {
        if depth > 64 {
            return None;
        }
        let base = self.page_off(page)?;
        // (each page is walked once: a B-tree that reaches one twice is no table)
        if !w.seen.first(page) {
            return None;
        }
        // page 1 holds SQLite's 100-byte file header before its B-tree page header
        let hdr = base + if page == 1 { 100 } else { 0 };
        let kind = *self.b.get(hdr)?;
        match kind {
            0x0D => self.walk_leaf(base, hdr, w),
            0x05 => {
                let ncell = be16(self.b, hdr + 3)?;
                if hdr + 12 + 2 * ncell > base + self.usable {
                    return None;
                }
                for i in 0..ncell {
                    let cell = base + be16(self.b, hdr + 12 + 2 * i)?;
                    let child = be32(self.b, cell)?;
                    self.walk(child, w, depth + 1)?;
                }
                let right = be32(self.b, hdr + 8)?;
                self.walk(right, w, depth + 1)
            }
            _ => None,
        }
    }

    /// Where each of a table's rows lies (at most max_rows), in the table's order; none when any of
    /// it does not read.
    fn cells_of(&self, root: u32, max_rows: usize) -> Vec<Cell> {
        let mut w = Walk { out: Vec::new(), max_rows, claimed: 0, seen: PageSet::new(self.pages()) };
        if self.walk(root, &mut w, 0).is_none() {
            return Vec::new();
        }
        w.out
    }

    /// A table's rows, one payload at a time: each is let go of before the next is gathered.
    fn rows_of(&self, root: u32, max_rows: usize) -> impl Iterator<Item = Cow<'a, [u8]>> + '_ {
        // (cells_of read every one through: this cannot fail now)
        self.cells_of(root, max_rows).into_iter().map(|c| self.payload(c).unwrap_or_default())
    }

    /// The root page and CREATE statement of the table called `name`.
    fn table(&self, name: &str) -> Option<(u32, String)> {
        // sqlite_master: type, name, tbl_name, rootpage, sql
        for rec in self.rows_of(1, 64) {
            let r = Record::new(&rec);
            if r.text(0)? == "table" && r.text(1)? == name {
                return Some((r.int(3)? as u32, r.text(4)?.to_string()));
            }
        }
        None
    }

    /// The root page of the table called `name`.
    fn root_of(&self, name: &str) -> Option<u32> {
        self.table(name).map(|(root, _)| root)
    }
}

struct Record<'a> {
    b: &'a [u8],
    hdr: usize,
    body: usize,
}

impl<'a> Record<'a> {
    fn new(b: &'a [u8]) -> Record<'a> {
        let mut r = Record { b, hdr: 0, body: 0 };
        let mut at = 0usize;
        let hdr_len = varint_slice(b, &mut at).map_or(0, |v| usize::try_from(v).unwrap_or(usize::MAX));
        r.hdr = at.min(b.len());
        r.body = hdr_len.min(b.len());
        r
    }

    /// the serial type of column i
    fn serial(&self, i: usize) -> Option<u64> {
        let mut at = 0usize;
        let _hdr_len = varint_slice(self.b, &mut at)?;
        for _ in 0..i {
            let _ = varint_slice(self.b, &mut at)?;
        }
        varint_slice(self.b, &mut at)
    }

    fn offset_of(&self, i: usize) -> Option<usize> {
        let mut at = 0usize;
        let _hdr_len = varint_slice(self.b, &mut at)?;
        let mut off = self.body;
        for _ in 0..i {
            let t = varint_slice(self.b, &mut at)?;
            off = off.checked_add(serial_len(t)?)?;
        }
        Some(off)
    }

    fn int(&self, i: usize) -> Option<i64> {
        let t = self.serial(i)?;
        let off = self.offset_of(i)?;
        let n = serial_len(t)?;
        let d = self.b.get(off..off.checked_add(n)?)?;
        Some(match t {
            8 => 0,
            9 => 1,
            1..=6 => {
                let mut v: i64 = 0;
                for &x in d {
                    v = (v << 8) | x as i64;
                }
                let bits = n * 8;
                if bits < 64 && d.first().is_some_and(|x| x & 0x80 != 0) {
                    v |= -1 << bits;
                }
                v
            }
            7 => 0,
            _ => 0,
        })
    }

    fn text(&self, i: usize) -> Option<&'a str> {
        let t = self.serial(i)?;
        if t < 13 || t % 2 == 0 {
            return None;
        }
        let off = self.offset_of(i)?;
        let n = serial_len(t)?;
        std::str::from_utf8(self.b.get(off..off.checked_add(n)?)?).ok()
    }

    fn blob(&self, i: usize) -> Option<&'a [u8]> {
        let t = self.serial(i)?;
        if t < 12 || t % 2 != 0 {
            return None;
        }
        let off = self.offset_of(i)?;
        let n = serial_len(t)?;
        self.b.get(off..off.checked_add(n)?)
    }
}

fn serial_len(t: u64) -> Option<usize> {
    Some(match t {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 6,
        6 => 8,
        7 => 8,
        8 | 9 => 0,
        10 | 11 => 0,
        n => usize::try_from((n - 12) / 2).ok()?,
    })
}

fn varint_slice(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let byte = *b.get(*at)?;
        *at += 1;
        if i == 8 {
            return Some((v << 8) | byte as u64);
        }
        v = (v << 7) | (byte & 0x7F) as u64;
        if byte & 0x80 == 0 {
            return Some(v); // SQLite's varint: its high bit says another byte follows
        }
    }
    None
}

// ---- the Kindle's notebook catalog ----

/// A standalone notebook in the Kindle's `ksdk.content.db` catalog. Its `id` is the notebook's
/// UUID and the name of its folder under `.notebooks/`; the title is the name the Kindle shows.
/// Notebooks that exist only in Amazon's cloud stay in this catalog without an `nbk` on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindleCatalogNotebook {
    pub id: String,
    pub title: String,
}

/// Reads the Kindle's `Nodes` catalog. `None` when it is not a catalog this build understands.
pub fn catalog_notebooks(data: &[u8]) -> Option<Vec<KindleCatalogNotebook>> {
    let sql = Sqlite::new(data)?;
    let (root, schema) = sql.table("Nodes")?;
    let cols = create_columns(&schema);
    let at = |name: &str| cols.iter().position(|c| c == name);
    let (i_uuid, i_title, i_type) = (at("uuid")?, at("title_collation")?, at("node_type")?);
    let i_extra = at("additional_data");
    let mut out = Vec::new();
    for rec in sql.rows_of(root, 100_000) {
        let r = Record::new(&rec);
        let Some(id) = r.text(i_uuid).filter(|s| !s.is_empty()) else { continue };
        if r.text(i_type) != Some("STANDALONE_NOTEBOOK") {
            continue; // (a book's or personal document's annotation notebook is not one of these)
        }
        let extra = i_extra.and_then(|i| r.text(i)).unwrap_or("");
        if json_number(extra, "delete_state").unwrap_or(0) != 0 {
            continue;
        }
        let title = r
            .text(i_title)
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string)
            .or_else(|| json_string(extra, "title"))
            .unwrap_or_default();
        out.push(KindleCatalogNotebook { id: id.to_string(), title });
    }
    Some(out)
}

/// Column names of a simple `CREATE TABLE` statement, in order.
fn create_columns(sql: &str) -> Vec<String> {
    let (Some(open), Some(close)) = (sql.find('('), sql.rfind(')')) else { return Vec::new() };
    if close <= open {
        return Vec::new();
    }
    sql[open + 1..close]
        .split(',')
        .filter_map(|part| {
            let name = part.trim().split_whitespace().next()?.trim_matches(['"', '`', '[', ']']);
            let lower = name.to_ascii_lowercase();
            if matches!(lower.as_str(), "constraint" | "primary" | "unique" | "check" | "foreign") {
                return None;
            }
            (!lower.is_empty()).then_some(lower)
        })
        .collect()
}

/// A top-level `"key"` value in the catalog's flat JSON `additional_data`.
fn json_after_key<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let at = json.find(&needle)? + needle.len();
    Some(json[at..].trim_start().strip_prefix(':')?.trim_start())
}

fn json_string(json: &str, key: &str) -> Option<String> {
    let mut chars = json_after_key(json, key)?.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('\u{FFFD}'));
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

fn json_number(json: &str, key: &str) -> Option<i64> {
    let rest = json_after_key(json, key)?;
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '-')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

// ---- Amazon Ion (binary), the subset a notebook holds ----

#[derive(Clone, Debug)]
enum Ion {
    Null,
    Bool,
    Int(i64),
    Float(f64),
    Symbol(String),
    Str(String),
    Blob(Vec<u8>),
    List(Vec<Ion>),
    Struct(Vec<(String, Ion)>),
}

impl Ion {
    fn get(&self, key: &str) -> Option<&Ion> {
        match self {
            Ion::Struct(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    /// A field that names another fragment: kfx writes it as a symbol or as a string.
    fn as_ref_name(&self) -> Option<&str> {
        match self {
            Ion::Symbol(s) | Ion::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_int(&self) -> Option<i64> {
        match self {
            Ion::Int(v) => Some(*v),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            Ion::Int(v) => Some(*v as f64),
            Ion::Float(v) => Some(*v),
            _ => None,
        }
    }
    fn as_symbol(&self) -> Option<&str> {
        match self {
            Ion::Symbol(s) => Some(s),
            Ion::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_blob(&self) -> Option<&[u8]> {
        match self {
            Ion::Blob(b) => Some(b),
            _ => None,
        }
    }
    fn as_list(&self) -> Option<&[Ion]> {
        match self {
            Ion::List(v) => Some(v),
            _ => None,
        }
    }
}

/// Ion values nest no deeper than this here (a notebook's go a handful deep): the reader recurses into
/// a value's values, and so does letting go of one, so a deeper one is not read.
const ION_MAX_DEPTH: usize = 64;

/// What reading a value costs, counted as it is read (IonReader::limit): each value ION_VALUE_COST,
/// more than the memory it is held in (its place in a list or struct, room for the list to grow, and
/// a field name's allocation), and the bytes of every string, symbol name and blob it copies. A
/// value of one byte in the file can take a hundred in memory, so a fragment is read against a limit
/// and not read whole first: at most ION_READ_FLOOR over its own size (read_cap), and
/// never more than what its page or the notebook has left of its budget.
const ION_VALUE_COST: usize = 128;
const ION_READ_FLOOR: usize = 32 << 20;

/// Why a value was not read: it does not read as Ion (or nests too deep), or reading it would cost
/// more than its limit (what it had cost when it stopped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IonMiss {
    Bad,
    Over(usize),
}

/// symbols 1..=9 are Ion's, 10..=imported_max are `$<id>` (KFX's shared YJ_symbols table), and the
/// rest are the local table's names in order.
struct SymTab {
    imported_max: u32,
    local: Vec<Option<String>>,
}

impl SymTab {
    fn new() -> SymTab {
        SymTab { imported_max: 0, local: Vec::new() }
    }

    fn name(&self, id: u32) -> String {
        const SYSTEM: [&str; 9] = [
            "$ion",
            "$ion_1_0",
            "$ion_symbol_table",
            "name",
            "version",
            "imports",
            "symbols",
            "max_id",
            "$ion_shared_symbol_table",
        ];
        if (1..=9).contains(&id) {
            return SYSTEM[id as usize - 1].to_string();
        }
        if id <= 9 + self.imported_max {
            return format!("${}", id);
        }
        let i = (id - 10 - self.imported_max) as usize;
        self.local.get(i).and_then(|s| s.clone()).unwrap_or_else(|| format!("${}", id))
    }

    fn apply(&mut self, table: &Ion) -> bool {
        let Ion::Struct(_) = table else {
            return false;
        };
        let mut imported = 0u32;
        if let Some(Ion::List(imports)) = table.get("imports") {
            for im in imports {
                let name = im.get("name").and_then(Ion::as_symbol).unwrap_or("");
                let max = im.get("max_id").and_then(Ion::as_int).unwrap_or(0).max(0) as u32;
                if name == "YJ_symbols" {
                    imported = imported.max(max);
                }
            }
        }
        let mut local = Vec::new();
        if let Some(Ion::List(symbols)) = table.get("symbols") {
            for s in symbols {
                local.push(s.as_symbol().map(|x| x.to_string()));
            }
        }
        self.imported_max = imported;
        self.local = local;
        true
    }

    fn is_ready(&self) -> bool {
        self.imported_max != 0 || !self.local.is_empty()
    }
}

struct IonReader<'a> {
    b: &'a [u8],
    i: usize,
    sym: &'a SymTab,
    /// what the values read so far cost (ION_VALUE_COST), and the most they may
    cost: usize,
    limit: usize,
    /// the limit was reached: the value being read is not had
    over: bool,
}

impl<'a> IonReader<'a> {
    fn new(b: &'a [u8], sym: &'a SymTab, limit: usize) -> IonReader<'a> {
        IonReader { b, i: 0, sym, cost: 0, limit, over: false }
    }

    /// Adds n to what the reading costs; false (and the reading over) past its limit.
    fn spend(&mut self, n: usize) -> bool {
        self.cost = self.cost.saturating_add(n);
        if self.cost > self.limit {
            self.over = true;
        }
        !self.over
    }

    /// The stream's first value, or why not.
    fn first(&mut self) -> Result<(Vec<String>, Ion), IonMiss> {
        match self.read_first() {
            Some(v) => Ok(v),
            None if self.over => Err(IonMiss::Over(self.cost)),
            None => Err(IonMiss::Bad),
        }
    }

    fn byte(&mut self) -> Option<u8> {
        let b = *self.b.get(self.i)?;
        self.i += 1;
        Some(b)
    }

    fn var_uint(&mut self) -> Option<u64> {
        let mut v: u64 = 0;
        for _ in 0..10 {
            let byte = self.byte()?;
            v = (v << 7) | (byte & 0x7F) as u64;
            if byte & 0x80 != 0 {
                return Some(v);
            }
            if v > (1 << 50) {
                return None;
            }
        }
        None
    }

    /// A length: a VarUInt that fits this machine's numbers (on 32 bits too, so the same file reads the
    /// same everywhere).
    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.var_uint()?).ok()
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.i.checked_add(n)?;
        let s = self.b.get(self.i..end)?;
        self.i = end;
        Some(s)
    }

    /// The stream's first value (past any version markers), or None. A fragment is its first value:
    /// what follows it is not read.
    fn read_first(&mut self) -> Option<(Vec<String>, Ion)> {
        while self.i < self.b.len() {
            if self.b.get(self.i) == Some(&0xE0) {
                if self.b.get(self.i..self.i + 4) != Some(&[0xE0, 0x01, 0x00, 0xEA]) {
                    return None;
                }
                self.i += 4;
                continue;
            }
            return self.read(0);
        }
        None
    }

    /// One value at nesting `depth` (0 for a stream's own values). One nested deeper than ION_MAX_DEPTH
    /// does not read, nor does the value holding it.
    fn read(&mut self, depth: usize) -> Option<(Vec<String>, Ion)> {
        if depth > ION_MAX_DEPTH || !self.spend(ION_VALUE_COST) {
            return None;
        }
        loop {
            let d = self.byte()?;
            let t = d >> 4;
            let l = d & 0x0F;
            if d == 0x00 {
                continue; // NOP padding
            }
            return match t {
                0 => Some((Vec::new(), Ion::Null)),
                1 => Some((Vec::new(), Ion::Bool)),
                2 | 3 => {
                    if l == 15 {
                        return Some((Vec::new(), Ion::Null));
                    }
                    let n = if l == 14 { self.len()? } else { l as usize };
                    let data = self.take(n)?;
                    let mut v: i128 = 0;
                    for &x in data {
                        v = (v << 8) | x as i128;
                    }
                    let v = if t == 3 { -v } else { v };
                    Some((Vec::new(), Ion::Int(v.clamp(i64::MIN as i128, i64::MAX as i128) as i64)))
                }
                4 => {
                    let n = if l == 14 { self.len()? } else { l as usize };
                    let data = self.take(n)?;
                    let v = match n {
                        0 => 0.0,
                        4 => f32::from_be_bytes([data[0], data[1], data[2], data[3]]) as f64,
                        8 => f64::from_be_bytes([data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7]]),
                        _ => return None,
                    };
                    Some((Vec::new(), Ion::Float(v)))
                }
                5 | 6 => {
                    let n = if l == 14 { self.len()? } else { l as usize };
                    self.take(n)?;
                    Some((Vec::new(), Ion::Null))
                }
                7 => {
                    if l == 15 {
                        return Some((Vec::new(), Ion::Null));
                    }
                    let id = if l == 0 {
                        0
                    } else {
                        let data = self.take(l as usize)?;
                        let mut v: u32 = 0;
                        for &x in data {
                            v = (v << 8) | x as u32;
                        }
                        v
                    };
                    let name = self.sym.name(id);
                    if !self.spend(name.len()) {
                        return None;
                    }
                    Some((Vec::new(), Ion::Symbol(name)))
                }
                8 | 9 | 10 => {
                    let n = if l == 14 { self.len()? } else { l as usize };
                    let data = self.take(n)?;
                    if !self.spend(n) {
                        return None;
                    }
                    match t {
                        8 => Some((Vec::new(), Ion::Str(String::from_utf8_lossy(data).into_owned()))),
                        _ => Some((Vec::new(), Ion::Blob(data.to_vec()))),
                    }
                }
                11 | 12 => {
                    let n = if l == 14 { self.len()? } else { l as usize };
                    let end = self.i.checked_add(n)?;
                    if end > self.b.len() {
                        return None;
                    }
                    let mut v = Vec::new();
                    while self.i < end {
                        if self.b.get(self.i) == Some(&0x00) {
                            self.i += 1;
                            continue;
                        }
                        v.push(self.read(depth + 1)?.1);
                    }
                    Some((Vec::new(), Ion::List(v)))
                }
                13 => {
                    if l == 15 {
                        return Some((Vec::new(), Ion::Null));
                    }
                    let n = if l == 14 || l == 1 { self.len()? } else { l as usize };
                    let end = self.i.checked_add(n)?;
                    if end > self.b.len() {
                        return None;
                    }
                    let mut fields = Vec::new();
                    while self.i < end {
                        if self.b.get(self.i) == Some(&0x00) {
                            self.i += 1;
                            continue;
                        }
                        let id = self.var_uint()? as u32;
                        let name = self.sym.name(id);
                        if !self.spend(name.len()) {
                            return None;
                        }
                        let (_, v) = self.read(depth + 1)?;
                        fields.push((name, v));
                    }
                    Some((Vec::new(), Ion::Struct(fields)))
                }
                14 => {
                    let n = if l == 14 { self.len()? } else { l as usize };
                    let end = self.i.checked_add(n)?;
                    if end > self.b.len() {
                        return None;
                    }
                    let alen = self.len()?;
                    let adata = self.take(alen)?;
                    let mut a = IonReader::new(adata, self.sym, usize::MAX);
                    let mut anns = Vec::new();
                    while a.i < a.b.len() {
                        let name = a.sym.name(a.var_uint()? as u32);
                        if !self.spend(ION_VALUE_COST + name.len()) {
                            return None;
                        }
                        anns.push(name);
                    }
                    let (_, v) = self.read(depth + 1)?;
                    if self.i != end {
                        return None;
                    }
                    Some((anns, v))
                }
                _ => Some((Vec::new(), Ion::Null)),
            };
        }
    }
}

// ---- fragments and pages ----

/// A fragment read whole, as reading_order and page_title look at it.
struct Frag {
    /// (they look at its type and value only)
    #[allow(dead_code)]
    id: String,
    ftype: String,
    value: Ion,
}

/// A fragment as the index keeps it: its id, its type (its first annotation), the story name it
/// carries (`$176`, which find_by_name also looks for), and where its row lies. Its value is read
/// again from the database when it is wanted (NbkDoc::value_at).
struct FragAt {
    id: String,
    ftype: String,
    named: Option<String>,
    cell: Cell,
}

/// A row of a fragments table, by where it lies: its id, whether its payload_type is "blob", and
/// whether a delta deleted it.
struct Row {
    id: String,
    blob_type: bool,
    deleted: bool,
    cell: Cell,
}

/// A fragment row's value: its payload gathered, its blob column read as Ion (the first value), at most
/// `limit` (ION_VALUE_COST) of it, or at most ION_READ_FLOOR over the blob's size for no limit; and
/// what reading it cost.
fn row_value(sql: &Sqlite, cell: Cell, sym: &SymTab, limit: Option<usize>) -> Result<(Vec<String>, Ion, usize), IonMiss> {
    let rec = sql.payload(cell).ok_or(IonMiss::Bad)?;
    let blob = Record::new(&rec).blob(2).ok_or(IonMiss::Bad)?;
    let cap = read_cap(blob.len());
    let mut rd = IonReader::new(blob, sym, limit.map_or(cap, |l| l.min(cap)));
    let (anns, v) = rd.first()?;
    Ok((anns, v, rd.cost))
}

/// The most reading a fragment of n bytes may cost (ION_READ_FLOOR over its size).
fn read_cap(n: usize) -> usize {
    ION_READ_FLOOR.saturating_add(n)
}

fn index_fragments(sql: &Sqlite) -> Option<(SymTab, Vec<FragAt>)> {
    let mut sym = SymTab::new();

    // (id -> its row): the deltas over the fragments they replace. Each row is read for its columns
    // and let go of; its blob is read again below, from where the row lies.
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (table, delta) in [("fragments", false), ("local_delta_fragments", true)] {
        let Some(root) = sql.root_of(table) else {
            continue;
        };
        for cell in sql.cells_of(root, 1_000_000) {
            let Some(rec) = sql.payload(cell) else { continue };
            let r = Record::new(&rec);
            let Some(id) = r.text(0) else { continue };
            let Some(ptype) = r.text(1) else { continue };
            if r.blob(2).is_none() {
                continue;
            }
            let deleted = delta && r.int(3).unwrap_or(0) != 0;
            let row = Row { id: id.to_string(), blob_type: ptype == "blob", deleted, cell };
            if let Some(&i) = seen.get(id) {
                if delta {
                    rows[i] = row;
                }
            } else {
                seen.insert(id.to_string(), rows.len());
                rows.push(row);
            }
        }
    }
    drop(seen);

    // the symbol table first (by its id, wherever it sits), then every fragment in the file's order
    let sym_at = rows.iter().position(|r| r.id == "$ion_symbol_table");
    if let Some(i) = sym_at {
        if rows[i].blob_type {
            if let Ok((_, v, _)) = row_value(sql, rows[i].cell, &sym, None) {
                sym.apply(&v);
            }
        }
    }
    if !sym.is_ready() {
        return None;
    }

    // Every fragment is read whole once (one that does not read, costs more than its size allows, or
    // has no annotation, is not one), and only what the index needs of it is kept.
    let mut frags = Vec::new();
    for row in rows {
        if row.deleted || row.id == "$ion_symbol_table" || !row.blob_type {
            continue;
        }
        let Some(rec) = sql.payload(row.cell) else { continue };
        let Some(blob) = Record::new(&rec).blob(2) else { continue };
        if !blob.starts_with(&[0xE0, 0x01, 0x00, 0xEA]) {
            continue;
        }
        let mut rd = IonReader::new(blob, &sym, read_cap(blob.len()));
        let Some((anns, value)) = rd.read_first() else { continue };
        let Some(ftype) = anns.into_iter().next() else { continue };
        let named = value.get("$176").and_then(Ion::as_ref_name).map(str::to_string);
        frags.push(FragAt { id: row.id, ftype, named, cell: row.cell });
    }
    Some((sym, frags))
}

/// A Kindle notebook opened for its pages, one at a time (nbk_open). It holds the file's database (once,
/// unwrapped in place) and an index of its fragments; a page's fragments are read from the database when
/// the page is asked for, and let go of with it.
pub struct NbkDoc {
    db: Vec<u8>,
    page: usize,
    usable: usize,
    sym: SymTab,
    frags: Vec<FragAt>,
    /// fragments by id (ids are one row each), and by the story name they carry (the first that does)
    by_id: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
    /// the page fragments, in the notebook's order (indexes into frags)
    pages: Vec<usize>,
    title: String,
    /// the layout a page that names none is on (the metadata's `nmdl.template_id`)
    default_layout: Option<String>,
    /// what the pages read so far have cost (NBK_WORK_TIMES)
    worked: usize,
    /// the template pages whose drawing did not read, and why: read once, never again
    unread: Vec<(usize, &'static str)>,
}

/// Why a notebook whose pages ran out of their budgets (NBK_MAX_VISITS, NBK_WORK_TIMES) is not read, as the
/// import logs it.
pub const NBK_OVER_BUDGET: &str = "its pages refer to their ink too many times";

impl NbkDoc {
    fn sql(&self) -> Sqlite<'_> {
        Sqlite { b: &self.db, page: self.page, usable: self.usable }
    }

    /// Fragment i's value, read again from the database. (It read when the index was made, and the same
    /// bytes read the same way: Null is for a value that no longer reads, which cannot happen.)
    fn value_at(&self, i: usize) -> Ion {
        row_value(&self.sql(), self.frags[i].cell, &self.sym, None).map_or(Ion::Null, |(_, v, _)| v)
    }

    /// Fragment i's value read against what a page or the notebook has left of its budget (`left`), and
    /// what reading it cost: Over when it would cost more, Bad when it does not read.
    fn value_within(&self, i: usize, left: usize) -> Result<(Ion, usize), IonMiss> {
        row_value(&self.sql(), self.frags[i].cell, &self.sym, Some(left)).map(|(_, v, cost)| (v, cost))
    }

    /// The first fragment of type `ftype`, read whole.
    fn first_of(&self, ftype: &str) -> Option<Frag> {
        let i = self.frags.iter().position(|f| f.ftype == ftype)?;
        Some(Frag { id: self.frags[i].id.clone(), ftype: self.frags[i].ftype.clone(), value: self.value_at(i) })
    }

    /// The fragment a content entry names: by its id, else by the story name it carries.
    fn find_by_name(&self, name: &str) -> Option<usize> {
        self.by_id.get(name).or_else(|| self.by_name.get(name)).copied()
    }

    /// The most all the pages together may cost: the database NBK_WORK_TIMES over, and never less than
    /// NBK_WORK_FLOOR.
    fn work_budget(&self) -> usize {
        self.db.len().saturating_mul(NBK_WORK_TIMES).max(NBK_WORK_FLOOR)
    }

    /// How many pages the notebook has.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The notebook's own title, when its metadata holds one.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Page i (0 to page_count - 1): its canvas and its ink. An error when the page's walk through what it
    /// names runs out of its budget, or the pages so far have cost too much in all (a notebook of the
    /// Scribe's own does neither).
    pub fn page(&mut self, i: usize) -> Result<NbkPage, &'static str> {
        self.page_and_points(i).map(|(page, _)| page)
    }

    /// Page i and how many points its ink kept.
    fn page_and_points(&mut self, i: usize) -> Result<(NbkPage, usize), &'static str> {
        let Some(&at) = self.pages.get(i) else { return Ok((NbkPage::default(), 0)) };
        let budget = self.work_budget().saturating_sub(self.worked);
        // (the page's own fragment is read against its budget too, and charged what that cost)
        let (value, cost) = match self.value_within(at, budget) {
            Ok(v) => v,
            Err(IonMiss::Over(cost)) => {
                self.worked = self.worked.saturating_add(cost);
                return Err(NBK_OVER_BUDGET);
            }
            Err(IonMiss::Bad) => (Ion::Null, 0),
        };
        // (a canvas side outside 1 to NBK_CANVAS_MAX, or not a finite number, is the Scribe's)
        let side = |key: &str, default: f64| value.get(key).and_then(Ion::as_f64).filter(|v| (1.0..=NBK_CANVAS_MAX).contains(v)).unwrap_or(default);
        let (cw, ch) = (side("nmdl.canvas_width", NBK_CANVAS_W), side("nmdl.canvas_height", NBK_CANVAS_H));
        let mut walk = PageWalk {
            doc: self,
            stories: HashMap::new(),
            visits: 0,
            work: 0,
            budget,
            over: false,
            out: Vec::new(),
            points: 0,
        };
        if walk.charge(cost.max(self.frags[at].cell.len)) {
            if let Some(Ion::List(content)) = value.get("$141") {
                for c in content {
                    walk.collect(c, 0);
                }
            }
        }
        let (over, work, strokes, points) = (walk.over, walk.work, walk.out, walk.points);
        self.worked = self.worked.saturating_add(work);
        if over {
            return Err(NBK_OVER_BUDGET);
        }
        let named = value.get("nmdl.template_id").and_then(Ion::as_ref_name).or(self.default_layout.as_deref());
        let layout = self.layout_named(named);
        let page = NbkPage { canvas_w: cw, canvas_h: ch, strokes, layout };
        Ok((page, points))
    }
}

impl NbkDoc {
    /// The layout a template id names: plain paper for none (or `$349`, the Scribe's none), one of the
    /// notebook's template pages, or one it does not hold.
    fn layout_named(&self, id: Option<&str>) -> NbkLayoutRef {
        let Some(id) = id.filter(|id| !id.is_empty() && *id != "$349") else { return NbkLayoutRef::Plain };
        match self.by_id.get(id) {
            Some(&i) if self.frags[i].ftype == "$260" => NbkLayoutRef::At(NbkTemplate(i)),
            _ => NbkLayoutRef::Missing,
        }
    }

    /// The layout a page that names none is on: the notebook's own (what its metadata names).
    pub fn default_layout(&self) -> NbkLayoutRef {
        self.layout_named(self.default_layout.as_deref())
    }

    /// A template page's own name for its layout (`nmdl.template_type`, its size cut off), when it is a
    /// plain one of letters, digits and underscores: what the import logs of a layout that does not read.
    pub fn layout_name(&self, t: NbkTemplate) -> String {
        let v = self.value_at(t.0);
        let name = v.get("nmdl.template_type").and_then(Ion::as_ref_name).unwrap_or("");
        let name = name.rfind('_').filter(|&k| name[k + 1..].contains('x') && name[k + 1..].bytes().all(|b| b == b'x' || b.is_ascii_digit())).map_or(name, |k| &name[..k]);
        if name.is_empty() || name.len() > 48 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return "unnamed".to_string();
        }
        name.to_string()
    }

    /// Template page t's drawing: the vector graphic its stories hold. An error when it holds anything
    /// else (text, a picture, a shape or property this reader does not draw exactly), when a number does
    /// not read or lies outside its reach, or when it is past a bound (NBK_LAYOUT_MAX_*, or what its
    /// reading may cost). What it reads counts against the notebook's budget (NBK_WORK_TIMES), as a
    /// page's reading does, a reading that stops at its limit included; a drawing that did not read is
    /// not read again.
    pub fn layout(&mut self, t: NbkTemplate) -> Result<NbkLayout, &'static str> {
        if let Some(&(_, why)) = self.unread.iter().find(|u| u.0 == t.0) {
            return Err(why);
        }
        let r = self.read_layout(t);
        if let Err(why) = r {
            self.unread.push((t.0, why));
        }
        r
    }

    fn read_layout(&mut self, t: NbkTemplate) -> Result<NbkLayout, &'static str> {
        let budget = self.work_budget().saturating_sub(self.worked);
        let (value, cost) = match self.value_within(t.0, budget) {
            Ok(v) => v,
            Err(IonMiss::Over(cost)) => {
                self.worked = self.worked.saturating_add(cost);
                return Err(NBK_LAYOUT_BOUND);
            }
            Err(IonMiss::Bad) => return Err(NBK_LAYOUT_OTHER),
        };
        let mut work = cost.max(self.frags[t.0].cell.len);
        let mut out = NbkLayout::default();
        let mut numbers = 0usize;
        let mut drew = false;
        let r = (|| {
            let Some(Ion::List(content)) = value.get("$141") else { return Err(NBK_LAYOUT_EMPTY) };
            for c in content {
                let story = c.get("$176").and_then(Ion::as_ref_name).and_then(|n| self.find_by_name(n)).ok_or(NBK_LAYOUT_OTHER)?;
                let (sv, cost) = match self.value_within(story, budget.saturating_sub(work)) {
                    Ok(v) => v,
                    Err(IonMiss::Over(cost)) => {
                        work = work.saturating_add(cost);
                        return Err(NBK_LAYOUT_BOUND);
                    }
                    Err(IonMiss::Bad) => return Err(NBK_LAYOUT_OTHER),
                };
                work = work.saturating_add(cost.max(self.frags[story].cell.len));
                if work > budget {
                    return Err(NBK_LAYOUT_BOUND);
                }
                let Some(Ion::List(items)) = sv.get("$146") else { return Err(NBK_LAYOUT_OTHER) };
                for item in items {
                    read_kvg(item, &mut out, &mut numbers)?;
                    drew = true;
                }
            }
            if drew {
                Ok(())
            } else {
                Err(NBK_LAYOUT_EMPTY)
            }
        })();
        self.worked = self.worked.saturating_add(work);
        r.map(|()| out)
    }
}

/// Why a layout does not read, as the import logs it.
pub const NBK_LAYOUT_EMPTY: &str = "it holds no drawing";
pub const NBK_LAYOUT_OTHER: &str = "it holds what this reader does not draw";
pub const NBK_LAYOUT_BOUND: &str = "its drawing is past a bound";

/// A number of a layout: an int or a float, finite.
fn kvg_number(v: &Ion) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

/// A colour: an ARGB int that fits 32 bits.
fn kvg_colour(v: &Ion) -> Option<u32> {
    v.as_int().and_then(|c| u32::try_from(c).ok())
}

/// An ARGB colour whose alpha is 0 is written without one: it is opaque.
fn opaque_if_no_alpha(c: u32) -> u32 {
    if c >> 24 == 0 {
        c | 0xFF00_0000
    } else {
        c
    }
}

/// One item of a template's story: a vector graphic (`$272`) of shapes, read into `out` (its box the
/// first graphic's; a later one of another box does not read).
fn read_kvg(item: &Ion, out: &mut NbkLayout, numbers: &mut usize) -> Result<(), &'static str> {
    let Ion::Struct(fields) = item else { return Err(NBK_LAYOUT_OTHER) };
    if item.get("$159").and_then(Ion::as_symbol) != Some("$272") {
        return Err(NBK_LAYOUT_OTHER);
    }
    // (an id, its box twice over and its shapes: a field that could move or clip it is not read)
    if fields.iter().any(|(k, _)| !matches!(k.as_str(), "$598" | "$159" | "$56" | "$57" | "$66" | "$67" | "$250")) {
        return Err(NBK_LAYOUT_OTHER);
    }
    let side = |fixed: &str, sized: &str| -> Option<f64> {
        let v = item.get(fixed).and_then(kvg_number);
        // ($56/$57: a value in pixels, `$308`)
        let s = item.get(sized).and_then(|d| (d.get("$306").and_then(Ion::as_symbol) == Some("$308")).then(|| d.get("$307").and_then(kvg_number)).flatten());
        v.or(s).filter(|&x| (1.0..=NBK_LAYOUT_MAX_SIDE).contains(&x))
    };
    let (w, h) = (side("$66", "$56").ok_or(NBK_LAYOUT_OTHER)?, side("$67", "$57").ok_or(NBK_LAYOUT_OTHER)?);
    if out.shapes.is_empty() && out.w == 0.0 {
        (out.w, out.h) = (w, h);
    } else if (out.w, out.h) != (w, h) {
        return Err(NBK_LAYOUT_OTHER);
    }
    let Some(Ion::List(shapes)) = item.get("$250") else { return Err(NBK_LAYOUT_EMPTY) };
    let reach = NBK_LAYOUT_REACH * w.max(h);
    for shape in shapes {
        if out.shapes.len() >= NBK_LAYOUT_MAX_SHAPES {
            return Err(NBK_LAYOUT_BOUND);
        }
        let s = read_shape(shape, reach, numbers)?;
        out.shapes.push(s);
    }
    Ok(())
}

/// One shape (`$273`, a path): its outline and its paint, as SVG reads a path's properties (a stroke
/// without a fill is not filled; a shape with neither is filled black).
fn read_shape(shape: &Ion, reach: f64, numbers: &mut usize) -> Result<NbkShape, &'static str> {
    let Ion::Struct(fields) = shape else { return Err(NBK_LAYOUT_OTHER) };
    if shape.get("$159").and_then(Ion::as_symbol) != Some("$273") {
        return Err(NBK_LAYOUT_OTHER);
    }
    let mut s = NbkShape::default();
    let (mut fill, mut fill_opacity, mut stroke, mut width) = (None, 1.0, None, 1.0);
    let (mut cap, mut join, mut miter, mut dashes, mut dash_offset) = (NbkCap::Butt, NbkJoin::Miter, 4.0, Vec::new(), 0.0);
    for (k, v) in fields {
        match k.as_str() {
            "$598" | "$159" => {}
            "$249" => s.path = read_path(v, reach, numbers)?,
            // (a colour with no alpha is opaque, as kfxlib reads a fill's, and a stroke's alike)
            "$70" => fill = Some(kvg_colour(v).map(opaque_if_no_alpha).ok_or(NBK_LAYOUT_OTHER)?),
            "$72" => fill_opacity = kvg_number(v).filter(|o| (0.0..=1.0).contains(o)).ok_or(NBK_LAYOUT_OTHER)?,
            "$75" => stroke = Some(kvg_colour(v).map(opaque_if_no_alpha).ok_or(NBK_LAYOUT_OTHER)?),
            "$76" => width = kvg_number(v).filter(|&x| (0.0..=reach).contains(&x)).ok_or(NBK_LAYOUT_OTHER)?,
            "$77" => {
                cap = match v.as_symbol() {
                    Some("$534") => NbkCap::Butt,
                    Some("$533") => NbkCap::Round,
                    Some("$341") => NbkCap::Square,
                    _ => return Err(NBK_LAYOUT_OTHER),
                }
            }
            "$529" => {
                join = match v.as_symbol() {
                    Some("$535") => NbkJoin::Miter,
                    Some("$533") => NbkJoin::Round,
                    Some("$536") => NbkJoin::Bevel,
                    _ => return Err(NBK_LAYOUT_OTHER),
                }
            }
            "$530" => miter = kvg_number(v).filter(|&m| (1.0..=100.0).contains(&m)).ok_or(NBK_LAYOUT_OTHER)?,
            "$531" => {
                let Ion::List(l) = v else { return Err(NBK_LAYOUT_OTHER) };
                if l.len() > NBK_LAYOUT_MAX_DASHES {
                    return Err(NBK_LAYOUT_BOUND);
                }
                for d in l {
                    dashes.push(kvg_number(d).filter(|&x| (0.0..=reach).contains(&x)).ok_or(NBK_LAYOUT_OTHER)?);
                }
            }
            "$532" => dash_offset = kvg_number(v).filter(|x| x.abs() <= reach).ok_or(NBK_LAYOUT_OTHER)?,
            _ => return Err(NBK_LAYOUT_OTHER),
        }
    }
    if s.path.is_empty() {
        return Err(NBK_LAYOUT_OTHER);
    }
    // (SVG: dashes that add up to nothing, or an odd count, are as SVG reads them: none, or the list twice)
    if dashes.iter().sum::<f64>() <= 0.0 {
        dashes.clear();
    } else if dashes.len() % 2 == 1 {
        dashes.extend_from_within(..);
    }
    if let Some(argb) = stroke {
        s.stroke = Some(NbkPen { paint: NbkPaint { argb, opacity: 1.0 }, width, cap, join, miter_limit: miter, dashes, dash_offset });
    }
    s.fill = match (fill, &s.stroke) {
        (Some(argb), _) => Some(NbkPaint { argb, opacity: fill_opacity }),
        (None, Some(_)) => None,
        (None, None) => Some(NbkPaint { argb: 0xFF00_0000, opacity: fill_opacity }),
    };
    Ok(s)
}

/// A path's instructions (KVG, as the open kfxlib reads them): 0 move to x y, 1 line to x y, 2 quadratic
/// to x1 y1 x y, 3 cubic to x1 y1 x2 y2 x y, 4 close; each number an int or a float.
fn read_path(v: &Ion, reach: f64, numbers: &mut usize) -> Result<Vec<NbkSeg>, &'static str> {
    let Ion::List(l) = v else { return Err(NBK_LAYOUT_OTHER) };
    *numbers = numbers.saturating_add(l.len());
    if *numbers > NBK_LAYOUT_MAX_NUMBERS {
        return Err(NBK_LAYOUT_BOUND);
    }
    let mut out = Vec::new();
    let mut i = 0;
    let arg = |i: &mut usize| -> Result<f64, &'static str> {
        let x = l.get(*i).and_then(kvg_number).filter(|x| x.abs() <= reach).ok_or(NBK_LAYOUT_OTHER)?;
        *i += 1;
        Ok(x)
    };
    while i < l.len() {
        let op = l[i].as_f64().filter(|x| x.fract() == 0.0).ok_or(NBK_LAYOUT_OTHER)?;
        i += 1;
        let seg = match op as i64 {
            0 => NbkSeg::Move(arg(&mut i)?, arg(&mut i)?),
            1 => NbkSeg::Line(arg(&mut i)?, arg(&mut i)?),
            2 => NbkSeg::Quad(arg(&mut i)?, arg(&mut i)?, arg(&mut i)?, arg(&mut i)?),
            3 => NbkSeg::Cubic(arg(&mut i)?, arg(&mut i)?, arg(&mut i)?, arg(&mut i)?, arg(&mut i)?, arg(&mut i)?),
            4 => NbkSeg::Close,
            _ => return Err(NBK_LAYOUT_OTHER),
        };
        // (SVG: a path starts with a move)
        if out.is_empty() && !matches!(seg, NbkSeg::Move(..)) {
            return Err(NBK_LAYOUT_OTHER);
        }
        out.push(seg);
    }
    Ok(out)
}

/// A page's walk through its content and the stories it names: its ink so far, and what the walk has
/// cost against its budgets.
struct PageWalk<'d> {
    doc: &'d NbkDoc,
    /// the stories this page names, each read once for the page however often it is named
    stories: HashMap<usize, Rc<Ion>>,
    /// values looked at (NBK_MAX_VISITS)
    visits: usize,
    /// what the page has cost (NBK_WORK_TIMES), and what was left of the notebook's budget for it
    work: usize,
    budget: usize,
    /// a budget ran out: the walk stops, and the page is not had
    over: bool,
    out: Vec<NbkStroke>,
    points: usize,
}

impl PageWalk<'_> {
    /// Adds n to what the page costs; false (and the walk over) once that is more than its budget.
    fn charge(&mut self, n: usize) -> bool {
        self.work = self.work.saturating_add(n);
        if self.work > self.budget {
            self.over = true;
        }
        !self.over
    }

    fn collect(&mut self, v: &Ion, depth: usize) {
        if self.over || depth > NBK_MAX_DEPTH || self.out.len() >= NBK_MAX_STROKES {
            return;
        }
        self.visits += 1;
        if self.visits > NBK_MAX_VISITS {
            self.over = true;
            return;
        }
        if !self.charge(NBK_VISIT_COST) {
            return;
        }
        if v.get("nmdl.type").and_then(Ion::as_symbol) == Some("nmdl.stroke") || v.get("nmdl.stroke_points").is_some() {
            if self.points < NBK_MAX_POINTS {
                // (its points are decoded from its blobs each time it is reached: that costs too)
                if !self.charge(stroke_bytes(v)) {
                    return;
                }
                if let Some(s) = stroke_from_ion(v) {
                    self.points += s.points.len();
                    self.out.push(s);
                }
            }
            return;
        }
        // a content entry names the story fragment its ink lives in (`$176`, a symbol or a string)
        if let Some(name) = v.get("$176").and_then(Ion::as_ref_name) {
            if let Some(i) = self.doc.find_by_name(name) {
                let story = match self.stories.get(&i) {
                    Some(s) => s.clone(),
                    None => {
                        // (read against what the page has left, and charged what reading it cost: a
                        // story of many small values costs far more than its bytes)
                        let s = match self.doc.value_within(i, self.budget.saturating_sub(self.work)) {
                            Ok((v, cost)) => {
                                if !self.charge(cost.max(self.doc.frags[i].cell.len)) {
                                    return;
                                }
                                Rc::new(v)
                            }
                            Err(IonMiss::Over(cost)) => {
                                self.work = self.work.saturating_add(cost);
                                self.over = true;
                                return;
                            }
                            Err(IonMiss::Bad) => Rc::new(Ion::Null),
                        };
                        self.stories.insert(i, s.clone());
                        s
                    }
                };
                if let Some(Ion::List(children)) = story.get("$146") {
                    for c in children {
                        self.collect(c, depth + 1);
                    }
                }
            }
        }
        for key in ["$146", "$141"] {
            if let Some(Ion::List(children)) = v.get(key) {
                for c in children {
                    self.collect(c, depth + 1);
                }
            }
        }
    }
}

/// The bytes of a stroke's point blobs, which stroke_from_ion decodes.
fn stroke_bytes(s: &Ion) -> usize {
    let Some(pts) = s.get("nmdl.stroke_points") else { return 0 };
    ["nmdl.position_x", "nmdl.position_y", "nmdl.pressure"].iter().filter_map(|k| pts.get(k).and_then(Ion::as_blob)).map(<[u8]>::len).sum()
}

fn stroke_from_ion(s: &Ion) -> Option<NbkStroke> {
    let t = s.get("nmdl.thickness").and_then(Ion::as_f64).unwrap_or(23.625);
    let brush = s.get("nmdl.brush_type").and_then(Ion::as_int).unwrap_or(7);
    let bounds = s.get("nmdl.stroke_bounds").and_then(Ion::as_list)?;
    let bx = bounds.first().and_then(Ion::as_int).unwrap_or(0) as f64;
    let by = bounds.get(1).and_then(Ion::as_int).unwrap_or(0) as f64;
    let pts = s.get("nmdl.stroke_points")?;
    let n = pts.get("nmdl.num_points").and_then(Ion::as_int).unwrap_or(0);
    if n <= 0 || n as usize > NBK_MAX_POINTS {
        return None;
    }
    let n = n as usize;
    let xs = decode_values(pts.get("nmdl.position_x")?.as_blob()?, n)?;
    let ys = decode_values(pts.get("nmdl.position_y")?.as_blob()?, n)?;
    let pressure = pts
        .get("nmdl.pressure")
        .and_then(Ion::as_blob)
        .and_then(|b| decode_values(b, n))
        .map(|v| v.iter().map(|&p| (p as f32 / 4096.0).clamp(0.0, 1.0)).collect())
        .unwrap_or_default();
    let mut points = Vec::with_capacity(n);
    for i in 0..n {
        points.push((xs[i] + bx, ys[i] + by));
    }
    Some(NbkStroke { points, pressure, thickness: t, brush })
}

/// Amazon's delta-of-delta point arrays: `01 01`, a count, packed 4-bit instructions, then the
/// operands. Each instruction's bit 3 negates, bit 2 makes the low two bits the step, and the low
/// two bits select 0, 1, 2 or 3 operand bytes (little-endian).
fn decode_values(data: &[u8], n: usize) -> Option<Vec<f64>> {
    if data.len() < 6 || data[..2] != [0x01, 0x01] {
        return None;
    }
    let stored = u32::from_le_bytes([data[2], data[3], data[4], data[5]]) as usize;
    if stored == 0 && n != 0 {
        return None;
    }
    let mut at = 6usize;
    // (two values a byte at most: room for more than that is never filled)
    let room = n.min(2 * data.len());
    let mut instrs: Vec<u8> = Vec::with_capacity(room);
    while instrs.len() < n {
        let b = *data.get(at)?;
        at += 1;
        instrs.push(b >> 4);
        if instrs.len() < n {
            instrs.push(b & 0x0F);
        }
    }
    let mut vals = Vec::with_capacity(room);
    let mut change: i64 = 0;
    let mut value: i64 = 0;
    for (i, &instr) in instrs.iter().enumerate() {
        let nib = instr & 3;
        let mut inc: i64 = if instr & 4 != 0 {
            nib as i64
        } else {
            match nib {
                0 => 0,
                1 => {
                    let v = *data.get(at)? as i64;
                    at += 1;
                    v
                }
                2 => {
                    let v = u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]) as i64;
                    at += 2;
                    v
                }
                _ => {
                    let v = *data.get(at)? as i64 | ((u16::from_le_bytes([*data.get(at + 1)?, *data.get(at + 2)?]) as i64) << 8);
                    at += 3;
                    v
                }
            }
        };
        if instr & 8 != 0 {
            inc = -inc;
        }
        if i == 0 {
            change = 0;
            value = inc;
        } else {
            change += inc;
            value += change;
        }
        vals.push(value as f64);
    }
    Some(vals)
}

fn reading_order(frags: &[Frag]) -> Vec<String> {
    let Some(f) = frags.iter().find(|f| f.ftype == "$538").or_else(|| frags.iter().find(|f| f.ftype == "$258")) else {
        return Vec::new();
    };
    let Some(Ion::List(entries)) = f.value.get("$169") else { return Vec::new() };
    for e in entries {
        // (the template collection is a string-named entry; the notebook's is a symbol)
        if matches!(e.get("$178"), Some(Ion::Symbol(_))) {
            if let Some(Ion::List(ids)) = e.get("$170") {
                return ids.iter().filter_map(|v| v.as_ref_name().map(str::to_string)).collect();
            }
        }
    }
    Vec::new()
}

fn page_title(frags: &[Frag]) -> String {
    // book_metadata: a `kindle_title_metadata` entry's `title` (when the Scribe holds one)
    let Some(f) = frags.iter().find(|f| f.ftype == "$490") else { return String::new() };
    // (the metadata hangs off an empty-named field of book_metadata)
    let root = if f.value.get("$491").is_some() { &f.value } else { f.value.get("").unwrap_or(&f.value) };
    let Some(Ion::List(entries)) = root.get("$491") else { return String::new() };
    for e in entries {
        if e.get("$495").and_then(Ion::as_ref_name) != Some("kindle_title_metadata") {
            continue;
        }
        let Some(Ion::List(kv)) = e.get("$258") else { continue };
        for pair in kv {
            if pair.get("$492").and_then(Ion::as_ref_name) == Some("title") {
                if let Some(t) = pair.get("$307").and_then(Ion::as_ref_name) {
                    return t.trim().to_string();
                }
            }
        }
    }
    String::new()
}

/// Opens an `nbk` file (as it lies on the Kindle, fingerprint wrapping included) for its pages: the
/// file's own buffer becomes the database (nothing else as big is made), its fragments are indexed,
/// and its reading order and title are found.
pub fn nbk_open(mut data: Vec<u8>) -> Result<NbkDoc, &'static str> {
    if data.len() > NBK_MAX_BYTES {
        return Err("the notebook is too big");
    }
    unwrap_fingerprints_in_place(&mut data);
    let (page, usable, sym, frags) = {
        let sql = Sqlite::new(&data).ok_or("its fragments do not read")?;
        let (sym, frags) = index_fragments(&sql).ok_or("its fragments do not read")?;
        (sql.page, sql.usable, sym, frags)
    };
    if frags.is_empty() {
        return Err("it holds no fragments");
    }
    let mut by_id = HashMap::with_capacity(frags.len());
    let mut by_name = HashMap::new();
    for (i, f) in frags.iter().enumerate() {
        by_id.entry(f.id.clone()).or_insert(i);
        if let Some(name) = &f.named {
            by_name.entry(name.clone()).or_insert(i);
        }
    }
    let mut doc = NbkDoc { db: data, page, usable, sym, frags, by_id, by_name, pages: Vec::new(), title: String::new(), default_layout: None, worked: 0, unread: Vec::new() };
    // `$169` gives the notebook's reading order; `note_template_collection` holds blank templates,
    // not pages the owner wrote. Without it, the database's own order is all there is.
    let meta = doc.first_of("$538").or_else(|| doc.first_of("$258"));
    doc.default_layout = meta.as_ref().and_then(|f| f.value.get("nmdl.template_id")).and_then(Ion::as_ref_name).map(str::to_string);
    let order = meta.map_or_else(Vec::new, |f| reading_order(std::slice::from_ref(&f)));
    for id in order {
        if let Some(&i) = doc.by_id.get(&id).filter(|&&i| doc.frags[i].ftype == "$260") {
            doc.pages.push(i);
        }
    }
    if doc.pages.is_empty() {
        doc.pages = doc.frags.iter().enumerate().filter(|(_, f)| f.ftype == "$260").map(|(i, _)| i).collect();
    }
    if doc.pages.is_empty() {
        return Err("it holds no pages");
    }
    doc.title = doc.first_of("$490").map_or_else(String::new, |f| page_title(std::slice::from_ref(&f)));
    Ok(doc)
}

/// Reads an `nbk` file (as it lies on the Kindle, fingerprint wrapping included) into its pages, all of
/// them at once (the import takes them one at a time: nbk_open).
pub fn nbk_notebook(data: &[u8]) -> Result<NbkNotebook, &'static str> {
    if data.len() > NBK_MAX_BYTES {
        return Err("the notebook is too big");
    }
    let mut doc = nbk_open(data.to_vec())?;
    let mut pages = Vec::with_capacity(doc.page_count());
    let mut total_strokes = 0;
    let mut total_points = 0;
    for i in 0..doc.page_count() {
        let (page, points) = doc.page_and_points(i)?;
        total_strokes += page.strokes.len();
        total_points += points;
        pages.push(page);
    }
    Ok(NbkNotebook { title: doc.title, pages, strokes: total_strokes, points: total_points })
}

/// The Grimoire tool and ink settings for Amazon's brush and thickness, at the device's dpi.
pub fn brush_for(brush: i64, thickness: f64) -> (ToolKind, ToolParams) {
    let t = match brush {
        1 => TOOL_HIGHLIGHTER,
        5 => TOOL_PENCIL,
        6 => TOOL_FOUNTAIN,
        7 => TOOL_BALLPOINT,
        9 => TOOL_MARKER,
        _ => TOOL_BALLPOINT,
    };
    let mut p = ToolParams::default();
    tool_params_default(t, &mut p);
    // Amazon's thickness is in the canvas's units: 2520 to the inch
    let mm = (thickness / NBK_PPI * 25.4).clamp(0.05, 12.0) as f32;
    p.size_min_mm = mm;
    p.size_max_mm = mm;
    (t, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_are_removed_and_a_plain_file_is_left_alone() {
        let plain = vec![7u8; 4096];
        assert_eq!(unwrap_fingerprints(&plain), plain);
        let mut wrapped = vec![1u8; 1024];
        wrapped.extend_from_slice(&FP_SIG);
        wrapped.resize(2048, 2);
        wrapped.extend_from_slice(&[3u8; 100]);
        let out = unwrap_fingerprints(&wrapped);
        assert_eq!(out.len(), 1024 + 100);
        assert_eq!(&out[1024..], &[3u8; 100]);
    }

    #[test]
    fn reading_order_takes_the_notebook_and_skips_template_pages() {
        let page = |id: &str| Frag { id: id.into(), ftype: "$260".into(), value: Ion::Struct(Vec::new()) };
        let meta = Frag {
            id: "metadata".into(),
            ftype: "$258".into(),
            value: Ion::Struct(vec![(
                "$169".into(),
                Ion::List(vec![
                    Ion::Struct(vec![
                        ("$178".into(), Ion::Str("note_template_collection".into())),
                        ("$170".into(), Ion::List(vec![Ion::Str("t1".into()), Ion::Str("t2".into())])),
                    ]),
                    Ion::Struct(vec![
                        ("$178".into(), Ion::Symbol("$351".into())),
                        ("$170".into(), Ion::List(vec![Ion::Str("p2".into()), Ion::Str("p1".into())])),
                    ]),
                ]),
            )]),
        };
        let frags = vec![meta, page("p1"), page("p2"), page("t1"), page("t2")];
        assert_eq!(reading_order(&frags), vec!["p2".to_string(), "p1".to_string()]);
    }

    #[test]
    fn catalog_schema_and_json_fields_are_read() {
        assert_eq!(
            create_columns("CREATE TABLE Nodes (uuid TEXT PRIMARY KEY, title_collation TEXT, node_type TEXT, additional_data TEXT)"),
            ["uuid", "title_collation", "node_type", "additional_data"]
        );
        let j = r#"{"title":"Caf\u00e9 \"notes\"","delete_state":0}"#;
        assert_eq!(json_string(j, "title").as_deref(), Some("Caf\u{e9} \"notes\""));
        assert_eq!(json_number(j, "delete_state"), Some(0));
        assert_eq!(json_string(j, "missing"), None);
    }

    #[test]
    fn stroke_values_decode_a_delta_of_delta_stream() {
        // 3 values: 10, 10+3=13, 13+(3-1)=15 (nibbles 1, 1, 9, packed 11 90)
        let mut d = vec![1, 1, 3, 0, 0, 0];
        d.extend_from_slice(&[0x11, 0x90]);
        d.extend_from_slice(&[10, 3, 1]);
        assert_eq!(decode_values(&d, 3), Some(vec![10.0, 13.0, 15.0]));
    }
}

//! EPUB import: a minimal ZIP reader for the sandboxed worker (fork: EPUB import).
//!
//! An EPUB is a ZIP archive. This reads only what an EPUB needs: the central directory (no ZIP64, no
//! multi-disk, no encryption), entries stored or deflated (raw deflate through flate2, already in the
//! build for hayro and png). Every figure a hostile file could inflate is capped before memory is taken:
//! the entry count, each entry's inflated size, the archive's total inflated size; a deflate stream that
//! runs past the size its header declared is corrupt, so a zip bomb fails at the cap, not at the OOM
//! killer. Names must be plain relative paths (no `..`, no leading `/`, no backslash, no NUL).

use flate2::{Crc, Decompress, FlushDecompress, Status};

/// The caps one archive is read under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub max_entries: usize,
    pub max_entry: u64,
    pub max_total: u64,
}

/// The caps the worker uses: generous for any real book, small next to the worker's address space.
pub const CAPS: Caps = Caps { max_entries: 10_000, max_entry: 32 << 20, max_total: 160 << 20 };

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZipErr {
    /// no end-of-central-directory record
    NotZip,
    /// a record runs past the end of the file
    Truncated,
    TooManyEntries,
    /// an entry's name is not a plain relative path
    BadPath(String),
    /// a ZIP feature EPUBs never need (ZIP64, encryption, a method other than stored or deflate)
    Unsupported,
    /// an entry, or the archive in total, inflates past the cap
    TooBig,
    /// the deflate stream or the sizes disagree
    Corrupt,
    Crc,
    NotFound,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    method: u16,
    flags: u16,
    csize: u64,
    pub size: u64,
    crc: u32,
    local: u64,
}

pub struct Zip<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
    caps: Caps,
    inflated: u64,
}

fn u16_at(d: &[u8], at: usize) -> Result<u16, ZipErr> {
    d.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or(ZipErr::Truncated)
}

fn u32_at(d: &[u8], at: usize) -> Result<u32, ZipErr> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(ZipErr::Truncated)
}

/// A name an entry may have: relative, no `..` component, no backslash or NUL, not empty.
pub fn sane_path(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains('\0')
        && !name.split('/').any(|c| c == "..")
        && !(name.len() >= 2 && name.as_bytes()[1] == b':')
}

impl<'a> Zip<'a> {
    pub fn open(data: &'a [u8], caps: Caps) -> Result<Zip<'a>, ZipErr> {
        // the end-of-central-directory record: in the last 22 + 65535 bytes
        if data.len() < 22 {
            return Err(ZipErr::NotZip);
        }
        let lo = data.len().saturating_sub(22 + 0xffff);
        let eocd = (lo..=data.len() - 22).rev().find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or(ZipErr::NotZip)?;
        let count = u16_at(data, eocd + 10)? as usize;
        let cd_size = u32_at(data, eocd + 12)? as usize;
        let cd_off = u32_at(data, eocd + 16)? as usize;
        if count == 0xffff || cd_off == 0xffff_ffff || cd_size == 0xffff_ffff {
            return Err(ZipErr::Unsupported);
        }
        if count > caps.max_entries {
            return Err(ZipErr::TooManyEntries);
        }
        if cd_off.checked_add(cd_size).is_none_or(|e| e > eocd) {
            return Err(ZipErr::Truncated);
        }
        let mut entries = Vec::with_capacity(count);
        let mut p = cd_off;
        for _ in 0..count {
            if u32_at(data, p)? != 0x0201_4b50 {
                return Err(ZipErr::Corrupt);
            }
            let flags = u16_at(data, p + 8)?;
            let method = u16_at(data, p + 10)?;
            let crc = u32_at(data, p + 16)?;
            let csize = u32_at(data, p + 20)? as u64;
            let size = u32_at(data, p + 24)? as u64;
            let nlen = u16_at(data, p + 28)? as usize;
            let xlen = u16_at(data, p + 30)? as usize;
            let clen = u16_at(data, p + 32)? as usize;
            let local = u32_at(data, p + 42)? as u64;
            let raw = data.get(p + 46..p + 46 + nlen).ok_or(ZipErr::Truncated)?;
            let name = String::from_utf8_lossy(raw).into_owned();
            if !sane_path(&name) {
                return Err(ZipErr::BadPath(name));
            }
            if csize == 0xffff_ffff || size == 0xffff_ffff || local == 0xffff_ffff {
                return Err(ZipErr::Unsupported);
            }
            entries.push(Entry { name, method, flags, csize, size, crc, local });
            p += 46 + nlen + xlen + clen;
        }
        Ok(Zip { data, entries, caps, inflated: 0 })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    /// The entry's bytes, inflated and checked against its CRC, counted toward the archive's total cap.
    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, ZipErr> {
        let e = self.entries.iter().find(|e| e.name == name).ok_or(ZipErr::NotFound)?.clone();
        if e.flags & 1 != 0 {
            return Err(ZipErr::Unsupported);
        }
        if e.size > self.caps.max_entry || self.inflated + e.size > self.caps.max_total {
            return Err(ZipErr::TooBig);
        }
        let l = e.local as usize;
        if u32_at(self.data, l)? != 0x0403_4b50 {
            return Err(ZipErr::Corrupt);
        }
        let start = l + 30 + u16_at(self.data, l + 26)? as usize + u16_at(self.data, l + 28)? as usize;
        let src = self.data.get(start..start.checked_add(e.csize as usize).ok_or(ZipErr::Truncated)?).ok_or(ZipErr::Truncated)?;
        let out = match e.method {
            0 => {
                if e.csize != e.size {
                    return Err(ZipErr::Corrupt);
                }
                src.to_vec()
            }
            8 => inflate(src, e.size as usize)?,
            _ => return Err(ZipErr::Unsupported),
        };
        self.inflated += out.len() as u64;
        let mut crc = Crc::new();
        crc.update(&out);
        if crc.sum() != e.crc {
            return Err(ZipErr::Crc);
        }
        Ok(out)
    }

    /// `read` as text (lossy UTF-8, a BOM dropped).
    pub fn read_text(&mut self, name: &str) -> Result<String, ZipErr> {
        let b = self.read(name)?;
        let b = b.strip_prefix(&[0xef, 0xbb, 0xbf][..]).unwrap_or(&b);
        Ok(String::from_utf8_lossy(b).into_owned())
    }
}

/// Raw deflate into exactly `size` bytes: a stream that wants more room than its header declared, or ends
/// short of it, is corrupt.
fn inflate(src: &[u8], size: usize) -> Result<Vec<u8>, ZipErr> {
    let mut out = vec![0u8; size];
    let mut d = Decompress::new(false);
    loop {
        let (i, o) = (d.total_in() as usize, d.total_out() as usize);
        let st = d.decompress(&src[i..], &mut out[o..], FlushDecompress::Finish).map_err(|_| ZipErr::Corrupt)?;
        let (ni, no) = (d.total_in() as usize, d.total_out() as usize);
        match st {
            Status::StreamEnd => break,
            _ if no == size => {
                // full: the stream must end here (a one-byte probe tells a bomb from a tail of end markers)
                let mut probe = [0u8; 1];
                let st = d.decompress(&src[ni..], &mut probe, FlushDecompress::Finish).map_err(|_| ZipErr::Corrupt)?;
                if st == Status::StreamEnd && d.total_out() as usize == size {
                    break;
                }
                return Err(ZipErr::TooBig);
            }
            _ if ni == i && no == o => return Err(ZipErr::Corrupt),
            _ => {}
        }
    }
    if d.total_out() as usize != size {
        return Err(ZipErr::Corrupt);
    }
    Ok(out)
}

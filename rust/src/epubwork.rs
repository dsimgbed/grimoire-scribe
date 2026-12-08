//! EPUB import: the worker's side (fork: EPUB import). Runs inside the sandbox as `--work epub`, the book's
//! bytes on fd 3, commands on fd 5, records on fd 4, and speaks the PDF worker's protocol (pdfwork.rs) so the
//! importer's sessions, slices and commit serve both:
//!
//! - `SIZE w h` (optional, first): the page size to lay out at (default the Scribe's 1860 x 2480)
//! - `PROBE` → `P <pages>` `K`
//! - `LINKS w h` → `L src dst x y w h index` (internal links and TOC targets), `W src x y w h index address`
//!   (web links), `O page hex(name)` (the TOC's first name on a page), `K`
//! - `R p w h bands` → per band of ceil(h / bands) rows `G p y0 w rows 1` and its gray bytes, then `D p`
//! - `TEXT` → `X page hex(text)` for every page with text, `K` (the Ask text layer, epubtext.ini)
//! - `Q` → exit
//!
//! Any failure to read the book is `E invalid`; a DRM'd book is `E password` (the protocol's "cannot be read
//! without a key"), which the importer tells the owner as "EPUB is DRM-protected".

use crate::epublayout::{layout, render_page, Laid, Target};
use crate::epubparse::{parse_book, Book, EpubErr};
use crate::epubzip::{Caps, Zip};
use crate::sandbox::{Limits, FD_IN, FD_OUT, FD_SOURCE};

/// The archive's caps in the worker: inside the address space the writer gives it (sandbox.rs, AS_MARGIN_WHOLE).
pub const WORK_CAPS: Caps = Caps { max_entries: 10_000, max_entry: 24 << 20, max_total: 64 << 20 };
/// The largest EPUB file the worker reads.
pub const EPUB_MAX_READ: u64 = 64 << 20;
const PAGE_PX_MAX: u32 = 6000;

fn write_all(fd: i32, mut b: &[u8]) {
    while !b.is_empty() {
        // SAFETY: write from a slice we own.
        let n = unsafe { libc::write(fd, b.as_ptr() as *const libc::c_void, b.len()) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            // SAFETY: the writer is gone; end at once.
            unsafe { libc::_exit(6) };
        }
        b = &b[n as usize..];
    }
}

fn say(s: &str) {
    write_all(FD_OUT, s.as_bytes());
}

fn read_line(fd: i32) -> Option<String> {
    let mut line = Vec::new();
    loop {
        let mut b = [0u8; 1];
        // SAFETY: read one byte into a buffer we own.
        let n = unsafe { libc::read(fd, b.as_mut_ptr() as *mut libc::c_void, 1) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            return None;
        }
        if b[0] == b'\n' {
            return String::from_utf8(line).ok();
        }
        if line.len() > 200 {
            return None;
        }
        line.push(b[0]);
    }
}

fn read_source(len: u64) -> Option<Vec<u8>> {
    if len == 0 || len > EPUB_MAX_READ {
        return None;
    }
    let len = len as usize;
    let mut v = Vec::new();
    v.try_reserve_exact(len).ok()?;
    v.resize(len, 0);
    let mut got = 0;
    while got < len {
        // SAFETY: read into the part of v not yet filled.
        let n = unsafe { libc::read(FD_SOURCE, v[got..].as_mut_ptr() as *mut libc::c_void, len - got) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            break;
        }
        got += n as usize;
    }
    v.truncate(got);
    Some(v)
}

fn number(t: &str) -> Option<u32> {
    if t.is_empty() || t.len() > 9 || !t.bytes().all(|c| c.is_ascii_digit()) || (t.len() > 1 && t.starts_with('0')) {
        return None;
    }
    t.parse().ok()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect()
}

/// The book read from its bytes (the worker's whole parse, also what tests call directly).
pub fn open_book(bytes: &[u8]) -> Result<Book, EpubErr> {
    let mut z = Zip::open(bytes, WORK_CAPS)?;
    parse_book(&mut z)
}

/// The LINKS reply's records for a laid-out book.
pub fn links_records(laid: &Laid) -> String {
    let mut out = String::new();
    let mut idx: std::collections::HashMap<(u32, bool), u32> = std::collections::HashMap::new();
    for l in &laid.links {
        let (x, y, w, h) = l.rect;
        match &l.target {
            Target::Page(dst) => {
                let i = idx.entry((l.page, false)).or_insert(0);
                out.push_str(&format!("L {} {} {x} {y} {w} {h} {}\n", l.page, dst, *i));
                *i += 1;
            }
            Target::Web(a) => {
                if a.contains(char::is_whitespace) || a.len() > 2000 {
                    continue;
                }
                let i = idx.entry((l.page, true)).or_insert(0);
                if (*i as usize) < crate::weblinks::WEBLINKS_PER_PAGE {
                    out.push_str(&format!("W {} {x} {y} {w} {h} {} {a}\n", l.page, *i));
                    *i += 1;
                }
            }
        }
    }
    let mut named = std::collections::HashSet::new();
    for (label, _, page) in &laid.outline {
        if named.insert(*page) && !label.is_empty() {
            out.push_str(&format!("O {page} {}\n", hex(label.as_bytes())));
        }
    }
    out
}

/// The TEXT reply's records.
pub fn text_records(laid: &Laid) -> String {
    laid.text.iter().enumerate().filter(|(_, t)| !t.is_empty()).map(|(i, t)| format!("X {} {}\n", i + 1, hex(t.as_bytes()))).collect()
}

/// The worker's loop after the sandbox. Returns the exit status.
pub fn worker_run(l: &Limits) -> i32 {
    let Some(bytes) = read_source(l.file_len) else {
        say("E invalid\n");
        return 1;
    };
    let book = match open_book(&bytes) {
        Ok(b) => b,
        Err(EpubErr::Drm) => {
            say("E password\n");
            return 1;
        }
        Err(_) => {
            say("E invalid\n");
            return 1;
        }
    };
    drop(bytes);
    let (mut w, mut h) = (1860u32, 2480u32);
    let mut laid: Option<Laid> = None;
    let ok_size = |w: u32, h: u32| w >= 200 && h >= 200 && w <= PAGE_PX_MAX && h <= PAGE_PX_MAX;
    loop {
        let Some(line) = read_line(FD_IN) else { return 0 };
        let words: Vec<&str> = line.split(' ').collect();
        // a size other than the one laid out at lays the book out again
        let at = |nw: u32, nh: u32, laid: &mut Option<Laid>| {
            if laid.as_ref().is_none_or(|x| (x.w as u32, x.h as u32) != (nw, nh)) {
                *laid = Some(layout(&book, nw as i32, nh as i32));
            }
        };
        match words.as_slice() {
            ["SIZE", a, b] => match (number(a), number(b)) {
                (Some(a), Some(b)) if ok_size(a, b) => (w, h) = (a, b),
                _ => {
                    say("E protocol\n");
                    return 1;
                }
            },
            ["PROBE"] => {
                at(w, h, &mut laid);
                let n = laid.as_ref().map_or(0, |x| x.pages.len());
                if n == 0 {
                    say("E empty\n");
                    return 1;
                }
                say(&format!("P {n}\nK\n"));
            }
            ["LINKS", a, b] => {
                let (Some(a), Some(b)) = (number(a), number(b)) else {
                    say("E protocol\n");
                    return 1;
                };
                if !ok_size(a, b) {
                    say("E protocol\n");
                    return 1;
                }
                at(a, b, &mut laid);
                say(&laid.as_ref().map(links_records).unwrap_or_default());
                say("K\n");
            }
            ["TEXT"] => {
                at(w, h, &mut laid);
                say(&laid.as_ref().map(text_records).unwrap_or_default());
                say("K\n");
            }
            ["R", p, a, b, bands] => {
                let (Some(p), Some(a), Some(b), Some(bands)) = (number(p), number(a), number(b), number(bands)) else {
                    say("E protocol\n");
                    return 1;
                };
                if !ok_size(a, b) || bands == 0 || bands > 64 {
                    say("E protocol\n");
                    return 1;
                }
                at(a, b, &mut laid);
                let Some(px) = laid.as_ref().and_then(|x| render_page(x, p as usize, &book.images)) else {
                    say("E render\n");
                    return 1;
                };
                let band = b.div_ceil(bands) as usize;
                for (i, rows) in px.chunks(band * a as usize).enumerate() {
                    say(&format!("G {p} {} {a} {} 1\n", i * band, rows.len() / a as usize));
                    write_all(FD_OUT, rows);
                }
                say(&format!("D {p}\n"));
            }
            ["Q"] => return 0,
            _ => {
                say("E protocol\n");
                return 1;
            }
        }
    }
}

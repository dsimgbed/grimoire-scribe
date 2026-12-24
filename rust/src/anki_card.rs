//! Anki review (fork): one side of a card, drawn as gray pixels for the review screen.
//!
//! `anki-sync` hands over each card side as rendered HTML (`CardView.q` / `.a`). This module lays it
//! out with the EPUB import's parser and layout (epubparse.rs, epublayout.rs: Literata text, Arabic-script
//! words shaped for Pashto, table rows, rules, bold) at the size of the card area, and draws one page of it
//! without the EPUB's page number. The card's own CSS is not applied, except that a cloze span is bold.
//!
//! Safety, as the cards of a shared deck are not the owner's:
//! - the HTML is cut at [`CARD_HTML_MAX`] before it is read, and at most [`CARD_IMAGES_MAX`] pictures are drawn;
//! - a picture is a plain file name in the media folder ([`media_name_ok`]: no `/`, no `\`, nothing like `..`),
//!   read as a regular file (a symlink is not followed) of at most 4 MiB, never anything outside the folder;
//! - a picture is decoded **only by the picture worker** (`picwork::PicPool::small`, a sandboxed process; never in
//!   the writer). What the worker sends back is one-channel gray pixels no wider than the card; this module
//!   encodes them as a plain 8-bit gray PNG of its own making, the form the layout draws from, and that PNG is the
//!   only picture the layout decodes. A picture the worker refuses, or that is missing, is a `[picture]` line;
//! - nothing here runs on the UI thread: the review screen calls [`card_render`] from a background thread and
//!   hands the result to [`paper_set`].
//!
//! The picture is the page's paper (never stored in the page), as the Zotero overlays are: [`paper_set`]
//! registers it for one notebook's paper, and `bgimage_render` calls [`paper_paint`] under the strokes.

use crate::canvas::Canvas;
use crate::epublayout::{layout_at_dpi, render_page_with, Laid};
use crate::epubparse::{blocks_of, tokenize, Align, Block, Book, Chapter, Css, Kind, Span, Tok};
use crate::i18n::tr;
use crate::paper::PaperKind;
use crate::picwork::{PicOut, PicPool, SMALL_PICTURE, SMALL_SIDE_MAX};
use crate::util::{rect_intersect, rect_is_empty, Rect};
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

/// A card side's HTML is read to this many bytes; the rest is dropped.
pub const CARD_HTML_MAX: usize = 256 << 10;
/// Pictures drawn on one card side, at most; the others are `[picture]` lines.
pub const CARD_IMAGES_MAX: usize = 8;
/// A picture file is read to this many bytes.
const PICTURE_FILE_MAX: usize = 4 << 20;

/// One card side laid out at `w` x `h`: 8-bit gray, top row first, `w * h` bytes.
/// `pages` is how many pages the side takes (`pages > 1` when it overflows: the control band's ‹ › turn them).
#[derive(Clone, Debug)]
pub struct CardPicture {
    pub w: i32,
    pub h: i32,
    pub gray: Vec<u8>,
    pub pages: usize,
}

/// A card side after layout, before any pixels: the display list, and the gray PNGs its pictures draw from
/// (by the key their `Op::Image` names). The tests read it; `card_render` draws it.
#[derive(Debug)]
pub struct CardLayout {
    pub laid: Laid,
    pub images: HashMap<String, Vec<u8>>,
}

/// Whether `name` can be a file in the media folder: not empty, at most 255 bytes, no `/`, `\` or NUL, and
/// not `.` or `..`.
pub fn media_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.contains(['/', '\\', '\0']) && name != "." && name != ".."
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A media file's bytes: a regular file named `name` straight in `dir` (a link is not followed), at most 4 MiB.
fn read_media(dir: &Path, name: &str) -> Option<Vec<u8>> {
    if !media_name_ok(name) {
        return None;
    }
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(dir.join(name)).ok()?;
    let md = f.metadata().ok()?;
    if !md.is_file() || md.len() > PICTURE_FILE_MAX as u64 {
        return None;
    }
    let mut buf = Vec::new();
    f.take(PICTURE_FILE_MAX as u64 + 1).read_to_end(&mut buf).ok()?;
    (buf.len() <= PICTURE_FILE_MAX).then_some(buf)
}

/// One picture of the card as the gray PNG the layout draws: its file from the media folder, decoded by the
/// picture worker and fitted inside `max` x `max`. None when the name is not a media file's, the file is
/// not there, or the worker refuses it or is not to be had.
fn load_picture(src: &str, dir: &Path, max: i32, pool: &mut PicPool) -> Option<Vec<u8>> {
    // (the name as written, then as a browser would have it percent-decoded: a name with a space)
    let decoded = pct_decode(src);
    let data = read_media(dir, src).or_else(|| if decoded != src { read_media(dir, &decoded) } else { None })?;
    match pool.small(&data, SMALL_PICTURE, max.clamp(1, SMALL_SIDE_MAX as i32)) {
        PicOut::Pic { fit, .. } if fit.ch == 1 && fit.w > 0 && fit.h > 0 && fit.px.len() == fit.w as usize * fit.h as usize => gray_png(&fit.px, fit.w as u32, fit.h as u32),
        _ => None,
    }
}

/// `px` (w x h bytes) as an 8-bit gray PNG.
fn gray_png(px: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().ok()?.write_image_data(px).ok()?;
    Some(out)
}

/// The line that stands for a picture that is not drawn: its alt text in brackets, or `[picture]`.
fn picture_box(alt: &str) -> Block {
    let text = if alt.trim().is_empty() {
        // TRANSLATORS: A placeholder line on a flashcard in place of a picture that cannot be shown (the
        // file is missing or damaged). Keep the square brackets. About 12 characters.
        tr("[picture]").to_string()
    } else {
        format!("[{}]", alt.trim())
    };
    Block {
        kind: Kind::Para,
        spans: vec![Span { text, italic: true, ..Span::default() }],
        align: Align::Left,
        indent: 0,
        quote: false,
        ids: Vec::new(),
    }
}

/// Lays the HTML out at `w` x `h`. The pictures it names are read from `media_dir` and decoded through `pool`.
pub fn card_layout(html: &str, media_dir: &Path, w: i32, h: i32, pool: &mut PicPool) -> CardLayout {
    let mut end = html.len().min(CARD_HTML_MAX);
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let mut toks = tokenize(&html[..end]);
    // every picture's source is taken out of the tag: the tag names it by its number, and the card's own
    // text never reaches a path (the media folder is the only place a picture is looked for)
    let mut srcs: Vec<String> = Vec::new();
    for t in toks.iter_mut() {
        if let Tok::Start(n, attrs, _) = t {
            if n == "img" || n == "image" {
                let get = |k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
                if let Some(src) = get("src").or_else(|| get("href")) {
                    let alt = get("alt").unwrap_or_default();
                    *attrs = vec![("src".to_string(), format!("i{}", srcs.len())), ("alt".to_string(), alt)];
                    srcs.push(src);
                }
            }
        }
    }
    // (a cloze span is bold; the card's CSS is not applied)
    let mut css = Css::default();
    css.add(".cloze{font-weight:bold}");
    let mut blocks = blocks_of("", &toks, &mut css);
    let mut images: HashMap<String, Vec<u8>> = HashMap::new();
    // (file name -> the key its PNG is under, None when it could not be had)
    let mut by_name: HashMap<String, Option<String>> = HashMap::new();
    let mut drawn = 0;
    for b in blocks.iter_mut() {
        let Kind::Image(key, alt) = &b.kind else { continue };
        let src = key.strip_prefix('i').and_then(|n| n.parse::<usize>().ok()).and_then(|n| srcs.get(n));
        let got = match src {
            Some(src) if drawn < CARD_IMAGES_MAX => {
                let k = by_name.entry(src.clone()).or_insert_with(|| {
                    load_picture(src, media_dir, w, pool).map(|png| {
                        let k = format!("m{}", images.len());
                        images.insert(k.clone(), png);
                        k
                    })
                });
                k.clone()
            }
            _ => None,
        };
        match got {
            Some(k) => {
                drawn += 1;
                b.kind = Kind::Image(k, alt.clone());
            }
            None => *b = picture_box(alt),
        }
    }
    let book = Book { title: String::new(), chapters: vec![Chapter { path: "card".to_string(), blocks }], toc: Vec::new(), images };
    // text at the page's size: the dpi from the width (the card spans the page's width, 1860 px at 300 dpi), not
    // from the card area's height, which is a fraction of a page
    let laid = layout_at_dpi(&book, w, h, (w as f32 / 1860.0 * 300.0).max(72.0));
    CardLayout { laid, images: book.images }
}

/// Page `page` (from 0; the last one when it is past the end) of an already laid-out card, as gray pixels.
/// The picture is the size the layout used (at least 200 x 200).
pub fn card_page(l: &CardLayout, page: usize) -> CardPicture {
    let pages = l.laid.pages.len().max(1);
    let n = page.min(pages - 1) + 1;
    let gray = render_page_with(&l.laid, n, &l.images, false).unwrap_or_else(|| vec![255; (l.laid.w.max(0) as usize).saturating_mul(l.laid.h.max(0) as usize).min(64 << 20)]);
    CardPicture { w: l.laid.w, h: l.laid.h, gray, pages }
}

/// Page `page` (from 0; the last one when it is past the end) of the HTML laid out at `w` x `h`, as gray pixels.
/// The picture is the size the layout used (at least 200 x 200). Blocks: reads files and runs the picture
/// worker, so it belongs on a background thread.
pub fn card_render(html: &str, media_dir: &Path, w: i32, h: i32, page: usize, pool: &mut PicPool) -> CardPicture {
    card_page(&card_layout(html, media_dir, w, h, pool), page)
}

// ---- the paper ----

struct Paper {
    nb: String,
    kind: u32,
    pic: CardPicture,
}

static PAPER: Mutex<Option<Paper>> = Mutex::new(None);

fn paper_lock() -> std::sync::MutexGuard<'static, Option<Paper>> {
    PAPER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Registers `pic` as what paper `page_paper` of notebook `nb_id` shows; `None` clears it (when it is that
/// notebook's). One card at a time: a new one replaces the last.
pub fn paper_set(nb_id: &str, page_paper: PaperKind, pic: Option<CardPicture>) {
    let mut g = paper_lock();
    match pic {
        Some(pic) => *g = Some(Paper { nb: nb_id.to_string(), kind: page_paper.0, pic }),
        None => {
            if g.as_ref().is_some_and(|p| p.nb == nb_id) {
                *g = None;
            }
        }
    }
}

/// Paints the registered card for (nb, k) into `c` from the page's top left, within `region` and `c.clip`.
/// A no-op (one lock and one compare) when nothing is registered for it.
pub fn paper_paint(c: &mut Canvas, nb: &str, k: PaperKind, region: Rect) {
    let g = paper_lock();
    let Some(p) = g.as_ref().filter(|p| p.nb == nb && p.kind == k.0) else { return };
    let pic = &p.pic;
    if pic.w <= 0 || pic.h <= 0 || pic.gray.len() < pic.w as usize * pic.h as usize {
        return;
    }
    let bounds = Rect { x: 0, y: 0, w: c.w.min(pic.w), h: c.h.min(pic.h) };
    let r = rect_intersect(rect_intersect(region, c.clip), bounds);
    if rect_is_empty(r) {
        return;
    }
    for y in r.y..r.y + r.h {
        let src = y as usize * pic.w as usize + r.x as usize;
        let dst = y as usize * c.stride as usize + r.x as usize;
        c.px[dst..dst + r.w as usize].copy_from_slice(&pic.gray[src..src + r.w as usize]);
    }
}

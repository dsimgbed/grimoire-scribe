//! EPUB import: the book's blocks laid out once into fixed pages (fork: EPUB import).
//!
//! Layout makes a display list per page (text runs, rules, images) plus the records an imported PDF has:
//! the outline (TOC labels to pages), links (an area of a page to another page, or to a web address) and
//! each page's plain text (the Ask text layer). `render_page` draws one page's list into 8-bit gray pixels
//! on demand, so a long book never holds more than one page of pixels. Literata body text, the bundled bold
//! faces, a synthetic oblique (a shear) for italics since no italic face is bundled, Terminess for
//! preformatted text, Arabic-script words shaped by ai_script. Each spine item starts a page; a heading is
//! kept with what follows it; a footer carries the page number.

use crate::ai_script::{draw_run, is_arabic_script, line_metrics, shape_rtl};
use crate::canvas::{canvas_hline, canvas_init, Canvas};
use crate::epubparse::{Align, Book, Href, Kind};
use crate::font::{font_ascent, font_descent, font_draw, font_family_find, font_gothic, font_init, font_measure, font_set_gothic, font_with_family, FontFace};
use std::collections::HashMap;

/// An image larger than this on a side is not laid out (its alt text is).
pub const IMG_SIDE_MAX: u32 = 16384;
/// An image of more pixels than this is not decoded: a box stands in for it (a decoded RGBA picture takes four
/// bytes a pixel in the worker, whose address space is the PDF worker's whole-page allowance).
pub const IMG_PIXELS_MAX: u64 = 8_000_000;
/// Pages a book lays out into at most: a notebook's limit and one more, so the importer sees it is too long and
/// refuses it ("This book is too long") without the layout going on past it.
pub const MAX_PAGES: usize = crate::pdfimport::PDF_MAX_PAGES as usize + 1;
/// A page's text in the text layer, at most (bytes).
pub const PAGE_TEXT_MAX: usize = 32 << 10;
const SHEAR: f32 = 0.2;

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Text { x: i32, base: i32, px: f32, face: FontFace, italic: bool, text: String },
    Arabic { x: i32, base: i32, px: f32, text: String },
    Rule { x0: i32, x1: i32, y: i32, t: i32 },
    Image { key: String, x: i32, y: i32, w: i32, h: i32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Page(u32),
    Web(String),
}

/// A link: page (from 1), the area in page pixels (x, y, w, h), where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub page: u32,
    pub rect: (i32, i32, i32, i32),
    pub target: Target,
}

#[derive(Debug, Default)]
pub struct Laid {
    pub w: i32,
    pub h: i32,
    pub pages: Vec<Vec<Op>>,
    /// (label, depth, page from 1)
    pub outline: Vec<(String, u8, u32)>,
    pub links: Vec<Link>,
    /// each page's plain text
    pub text: Vec<String>,
}

struct Geom {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
    body: f32,
}

fn mm(mm: f32, dpi: f32) -> i32 {
    (mm * dpi / 25.4).round() as i32
}

fn literata<R>(f: impl FnOnce() -> R) -> R {
    font_init();
    let was = font_gothic();
    font_set_gothic(false);
    let r = font_with_family(font_family_find(b"literata").unwrap_or(0), f);
    font_set_gothic(was);
    r
}

/// An image's size from its header (PNG or JPEG), None when it is neither or too large.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    let (w, h) = if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() >= 24 {
        (u32::from_be_bytes([b[16], b[17], b[18], b[19]]), u32::from_be_bytes([b[20], b[21], b[22], b[23]]))
    } else if b.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        loop {
            if i + 9 >= b.len() || b[i] != 0xff {
                return None;
            }
            let m = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if (0xc0..=0xcf).contains(&m) && m != 0xc4 && m != 0xc8 && m != 0xcc {
                break (u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32, u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32);
            }
            i += 2 + len;
        }
    } else {
        return None;
    };
    (w > 0 && h > 0 && w <= IMG_SIDE_MAX && h <= IMG_SIDE_MAX).then_some((w, h))
}

/// An image as gray pixels (w, h, px), PNG through png and JPEG through zune-jpeg (both already linked).
pub fn decode_gray(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = image_size(b)?;
    if w as u64 * h as u64 > IMG_PIXELS_MAX {
        return None;
    }
    if b.starts_with(b"\x89PNG") {
        let mut dec = png::Decoder::new(std::io::Cursor::new(b));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut r = dec.read_info().ok()?;
        let mut buf = vec![0u8; r.output_buffer_size()?];
        let f = r.next_frame(&mut buf).ok()?;
        let n = f.color_type.samples();
        let (fw, fh) = (f.width as usize, f.height as usize);
        if (fw, fh) != (w as usize, h as usize) || buf.len() < fw * fh * n {
            return None;
        }
        let px = buf[..fw * fh * n]
            .chunks_exact(n)
            .map(|p| {
                let (g, a) = match n {
                    1 => (p[0] as u32, 255),
                    2 => (p[0] as u32, p[1] as u32),
                    3 => ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8, 255),
                    _ => ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8, p[3] as u32),
                };
                ((g * a + 255 * (255 - a)) / 255) as u8
            })
            .collect();
        Some((w, h, px))
    } else {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let o = DecoderOptions::default()
            .jpeg_set_out_colorspace(ColorSpace::Luma)
            .set_max_width(IMG_SIDE_MAX as usize)
            .set_max_height(IMG_SIDE_MAX as usize);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(b), o);
        let px = d.decode().ok()?;
        let (dw, dh) = d.dimensions()?;
        (px.len() == dw * dh).then_some((dw as u32, dh as u32, px))
    }
}

/// One word piece: text of one style.
struct Atom {
    text: String,
    face: FontFace,
    italic: bool,
    arabic: bool,
    link: Option<Href>,
    width: i32,
}

struct Word {
    atoms: Vec<Atom>,
    width: i32,
    /// a forced line break after this word
    brk: bool,
    arabic: bool,
    /// in preformatted text, the spaces before it (its line's indent, or the gap after the word before)
    lead: u16,
}

fn face_of(bold: bool, mono: bool) -> FontFace {
    match (bold, mono) {
        (false, false) => FontFace::Regular,
        (true, false) => FontFace::Bold,
        (false, true) => FontFace::Fixed,
        (true, true) => FontFace::FixedBold,
    }
}

fn words_of(spans: &[crate::epubparse::Span], px: f32, pre: bool) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut cur: Vec<Atom> = Vec::new();
    // (preformatted text keeps its spaces: how many came before the word being read)
    let mut sp: u16 = 0;
    let end_word = |cur: &mut Vec<Atom>, words: &mut Vec<Word>, brk: bool, sp: &mut u16| {
        if cur.is_empty() {
            if brk {
                if let Some(w) = words.last_mut() {
                    w.brk = true;
                } else {
                    words.push(Word { atoms: Vec::new(), width: 0, brk: true, arabic: false, lead: 0 });
                }
            }
            return;
        }
        let atoms = std::mem::take(cur);
        let width = atoms.iter().map(|a| a.width).sum();
        let arabic = atoms.iter().any(|a| a.arabic);
        words.push(Word { atoms, width, brk, arabic, lead: if pre { *sp } else { 0 } });
        *sp = 0;
    };
    for s in spans {
        let face = face_of(s.bold, s.mono || pre);
        let mut piece = String::new();
        let push_piece = |piece: &mut String, cur: &mut Vec<Atom>| {
            if piece.is_empty() {
                return;
            }
            let text = std::mem::take(piece);
            let arabic = text.chars().any(is_arabic_script);
            let width = if arabic { shape_rtl(&text, px).width } else { font_measure(face, px, &text) };
            cur.push(Atom { text, face, italic: s.italic, arabic, link: s.link.clone(), width });
        };
        for c in s.text.chars() {
            if c == '\n' {
                push_piece(&mut piece, &mut cur);
                end_word(&mut cur, &mut words, true, &mut sp);
                sp = 0;
            } else if c == ' ' || (c.is_whitespace() && c != '\u{a0}') {
                push_piece(&mut piece, &mut cur);
                end_word(&mut cur, &mut words, false, &mut sp);
                sp = sp.saturating_add(if c == '\t' { 4 } else { 1 });
            } else {
                piece.push(c);
            }
        }
        push_piece(&mut piece, &mut cur);
    }
    end_word(&mut cur, &mut words, false, &mut sp);
    words
}

/// A link before its target is known: page, area, where it points.
type PendingLink = (u32, (i32, i32, i32, i32), Href);

struct Pager<'a> {
    g: &'a Geom,
    pages: Vec<Vec<Op>>,
    text: Vec<String>,
    links: Vec<PendingLink>,
    y: i32,
    /// the page cap is reached: nothing more is laid out
    full: bool,
}

impl Pager<'_> {
    fn fresh(&self) -> bool {
        self.y == self.g.top
    }
    fn new_page(&mut self) {
        if self.pages.len() < MAX_PAGES {
            self.pages.push(Vec::new());
            self.text.push(String::new());
        } else {
            self.full = true;
        }
        self.y = self.g.top;
    }
    fn page_no(&self) -> u32 {
        self.pages.len() as u32
    }
    fn room(&self) -> i32 {
        self.g.bottom - self.y
    }
    fn op(&mut self, o: Op) {
        if self.full {
            return;
        }
        if let Some(p) = self.pages.last_mut() {
            p.push(o);
        }
    }
    /// Text for the text layer, on the page being laid out: a block's first line after a line break, its other
    /// lines after a space.
    fn say(&mut self, s: &str, new_block: bool) {
        if self.full || s.is_empty() {
            return;
        }
        if let Some(t) = self.text.last_mut() {
            if t.len() + s.len() + 1 > PAGE_TEXT_MAX {
                return;
            }
            if !t.is_empty() {
                t.push(if new_block { '\n' } else { ' ' });
            }
            t.push_str(s);
        }
    }
    /// A link's area: joined to the one just before it when that was the atom before it on this line, with the
    /// same target (one rectangle for the words of one <a>, not one a word).
    fn link(&mut self, rect: (i32, i32, i32, i32), href: &Href, joins: bool) {
        if self.full {
            return;
        }
        let n = self.page_no();
        if let Some(last) = self.links.last_mut().filter(|l| joins && l.0 == n && l.1 .1 == rect.1 && l.2 == *href) {
            let x0 = last.1 .0.min(rect.0);
            let x1 = (last.1 .0 + last.1 .2).max(rect.0 + rect.2);
            last.1 .0 = x0;
            last.1 .2 = x1 - x0;
            return;
        }
        if self.links.len() < crate::pdfwork::LINKS_MAX {
            self.links.push((n, rect, href.clone()));
        }
    }
}

/// Lays the book out at w x h pixels (dpi from the height: 2480 px is the Scribe's 300 dpi).
pub fn layout(book: &Book, w: i32, h: i32) -> Laid {
    let (w, h) = (w.max(200), h.max(200));
    literata(|| layout_in(book, w, h, (h as f32 / 2480.0 * 300.0).max(72.0)))
}

/// Lays the book out at w x h pixels with text sized for `dpi`, whatever the height: an area shorter than a page
/// (an Anki card's) keeps the text a page has. // fork: Anki
pub fn layout_at_dpi(book: &Book, w: i32, h: i32, dpi: f32) -> Laid {
    literata(|| layout_in(book, w.max(200), h.max(200), dpi.max(72.0)))
}

fn layout_in(book: &Book, w: i32, h: i32, dpi: f32) -> Laid {
    let margin = mm(12.0, dpi);
    let g = Geom { left: margin, right: w - margin, top: mm(11.0, dpi), bottom: h - mm(14.0, dpi), body: mm(3.3, dpi) as f32 };
    let mut pg = Pager { g: &g, pages: Vec::new(), text: Vec::new(), links: Vec::new(), y: g.top, full: false };
    pg.new_page();
    let mut anchors: HashMap<(String, Option<String>), u32> = HashMap::new();
    for ch in &book.chapters {
        if pg.full {
            break;
        }
        if !pg.fresh() {
            pg.new_page();
        }
        anchors.entry((ch.path.clone(), None)).or_insert(pg.page_no());
        let mut prev_heading = true;
        for (bi, b) in ch.blocks.iter().enumerate() {
            if pg.full {
                break;
            }
            let (px, gap_before) = match b.kind {
                Kind::Heading(1) => (g.body * 1.9, 2.0),
                Kind::Heading(2) => (g.body * 1.55, 1.6),
                Kind::Heading(3) => (g.body * 1.3, 1.3),
                Kind::Heading(_) => (g.body * 1.1, 1.0),
                Kind::Pre => (g.body * 0.85, 0.5),
                _ => (g.body, 0.0),
            };
            let indent_px = b.indent as i32 * mm(5.0, dpi) + if b.quote { mm(3.0, dpi) } else { 0 };
            let left = g.left + indent_px;
            let right = g.right - if b.quote { mm(3.0, dpi) } else { 0 };
            let col = (right - left).max(10);
            let pitch = (px * 1.42) as i32;
            let mark_ids = |pg: &Pager, anchors: &mut HashMap<(String, Option<String>), u32>| {
                for id in &b.ids {
                    anchors.entry((ch.path.clone(), Some(id.clone()))).or_insert(pg.page_no());
                }
            };
            match &b.kind {
                Kind::Rule => {
                    if pg.room() < pitch {
                        pg.new_page();
                    }
                    mark_ids(&pg, &mut anchors);
                    let y = pg.y + pitch / 2;
                    let (x0, x1) = (g.left + col / 4, g.right - col / 4);
                    pg.op(Op::Rule { x0, x1, y, t: (dpi / 150.0).max(1.0) as i32 });
                    pg.y += pitch;
                    prev_heading = false;
                    continue;
                }
                Kind::Image(key, alt) => {
                    let size = book.images.get(key).and_then(|b| image_size(b));
                    if let Some((iw, ih)) = size {
                        let max_h = g.bottom - g.top;
                        let scale = (col as f32 / iw as f32).min(max_h as f32 / ih as f32).min(dpi / 96.0 * 1.5);
                        let (dw, dh) = (((iw as f32 * scale) as i32).max(1), ((ih as f32 * scale) as i32).max(1));
                        if pg.room() < dh && !pg.fresh() {
                            pg.new_page();
                        }
                        mark_ids(&pg, &mut anchors);
                        let x = g.left + (col - dw) / 2;
                        let y = pg.y;
                        pg.op(Op::Image { key: key.clone(), x, y, w: dw, h: dh });
                        pg.y += dh + pitch / 3;
                        if !alt.is_empty() {
                            pg.say(&format!("[{alt}]"), true);
                        }
                        prev_heading = false;
                        continue;
                    }
                    // not drawable: its alt text, as a paragraph
                    if alt.is_empty() {
                        continue;
                    }
                }
                _ => {}
            }
            let alt_span;
            let spans: &[crate::epubparse::Span] = match &b.kind {
                Kind::Image(_, alt) => {
                    alt_span = [crate::epubparse::Span { text: format!("[{alt}]"), italic: true, ..Default::default() }];
                    &alt_span
                }
                _ => &b.spans,
            };
            let heading = matches!(b.kind, Kind::Heading(_));
            let pre = b.kind == Kind::Pre;
            let words = words_of(spans, px, pre);
            // (preformatted text: its own spaces, in the monospace face it is drawn in)
            let space = font_measure(if pre { FontFace::Fixed } else { FontFace::Regular }, px, " ").max(1);
            let gap_of = |w: &Word| if pre { w.lead as i32 * space } else { space };
            let indent = |w: &Word| if pre { w.lead as i32 * space } else { 0 };
            let label = if let Kind::Item(m) = &b.kind { Some(m.clone()) } else { None };
            let first_indent = if b.kind == Kind::Para && !prev_heading && bi > 0 && b.align == Align::Justify { (px * 1.5) as i32 } else { 0 };
            let item_indent = if label.is_some() { (px * 1.6) as i32 } else { 0 };
            // greedy lines: (word range, forced break)
            let mut lines: Vec<(usize, usize, bool)> = Vec::new();
            let mut s = 0;
            while s < words.len() {
                let avail = col - item_indent - if lines.is_empty() { first_indent } else { 0 };
                let mut e = s;
                let mut wsum = 0;
                while e < words.len() {
                    let add = words[e].width + if e > s { gap_of(&words[e]) } else { indent(&words[e]) };
                    if e > s && wsum + add > avail {
                        break;
                    }
                    wsum += add;
                    e += 1;
                    if words[e - 1].brk {
                        break;
                    }
                }
                let forced = words[e - 1].brk;
                lines.push((s, e, forced));
                s = e;
            }
            if lines.is_empty() {
                lines.push((0, 0, true));
            }
            let gap = (gap_before * g.body) as i32;
            // keep a heading with two lines of what follows it
            let need = if heading { gap + pitch * lines.len() as i32 + (g.body * 1.42) as i32 * 2 } else { pitch };
            if !pg.fresh() && pg.room() < need {
                pg.new_page();
            }
            if !pg.fresh() {
                pg.y += gap;
            }
            mark_ids(&pg, &mut anchors);
            let rtl = words.iter().filter(|w| w.arabic).count() * 2 > words.len();
            let face0 = if heading { FontFace::Bold } else { FontFace::Regular };
            let asc = font_ascent(face0, px).max(if words.iter().any(|w| w.arabic) { line_metrics(px).0 } else { 0 });
            for (li, &(s, e, forced)) in lines.iter().enumerate() {
                if pg.room() < pitch {
                    pg.new_page();
                }
                if pg.full {
                    break;
                }
                let base = pg.y + asc + (pitch - (px * 1.2) as i32) / 2;
                let ind = item_indent + if li == 0 { first_indent } else { 0 };
                if let (0, Some(m)) = (li, &label) {
                    pg.op(Op::Text { x: left, base, px, face: FontFace::Regular, italic: false, text: m.clone() });
                }
                let ws = &words[s..e];
                // the text layer: this line's words, in reading order, on the page the line lands on
                let mut said = label.as_ref().filter(|_| li == 0).map(|m| format!("{m} ")).unwrap_or_default();
                for (k, wd) in ws.iter().enumerate() {
                    if k > 0 {
                        said.push(' ');
                    }
                    wd.atoms.iter().for_each(|a| said.push_str(&a.text));
                }
                pg.say(&said, li == 0);
                let natural: i32 = ws.iter().map(|w| w.width).sum::<i32>() + ws.iter().skip(1).map(gap_of).sum::<i32>() + ws.first().map_or(0, indent);
                let last = li + 1 == lines.len() || forced;
                let avail = col - ind;
                let (mut x, extra) = match b.align {
                    Align::Justify if !last && ws.len() > 1 => (left + ind, (avail - natural).max(0) as f32 / (ws.len() - 1) as f32),
                    Align::Center => (left + ind + (avail - natural).max(0) / 2, 0.0),
                    Align::Right => (left + ind + (avail - natural).max(0), 0.0),
                    _ if rtl => (left + ind + (avail - natural).max(0), 0.0),
                    _ => (left + ind + ws.first().map_or(0, indent), 0.0),
                };
                // visual order: runs of Arabic-script words read right to left
                let mut order: Vec<usize> = (0..ws.len()).collect();
                let mut i = 0;
                while i < order.len() {
                    if ws[i].arabic {
                        let mut j = i;
                        while j + 1 < ws.len() && ws[j + 1].arabic {
                            j += 1;
                        }
                        order[i..=j].reverse();
                        i = j + 1;
                    } else {
                        i += 1;
                    }
                }
                let mut acc = 0.0f32;
                let mut joins = false;
                for (k, &wi) in order.iter().enumerate() {
                    let wd = &ws[wi];
                    let mut ax = x;
                    for a in &wd.atoms {
                        if a.arabic {
                            pg.op(Op::Arabic { x: ax, base, px, text: a.text.clone() });
                        } else {
                            pg.op(Op::Text { x: ax, base, px, face: a.face, italic: a.italic, text: a.text.clone() });
                        }
                        match &a.link {
                            Some(l) => {
                                pg.link((ax, pg.y, a.width.max(1), pitch), l, joins);
                                joins = true;
                            }
                            None => joins = false,
                        }
                        ax += a.width;
                    }
                    x += wd.width + order.get(k + 1).map_or(space, |&n| gap_of(&ws[n]));
                    if k + 1 < order.len() {
                        acc += extra;
                        let whole = acc as i32;
                        x += whole;
                        acc -= whole as f32;
                    }
                }
                pg.y += pitch;
            }
            prev_heading = heading;
        }
    }
    let mut laid = Laid { w, h, pages: pg.pages, text: pg.text, ..Laid::default() };
    let find = |path: &str, frag: &Option<String>| anchors.get(&(path.to_string(), frag.clone())).or_else(|| anchors.get(&(path.to_string(), None))).copied();
    for (page, rect, href) in pg.links {
        let target = match href {
            Href::Web(u) => Some(Target::Web(u)),
            Href::Book(p, f) => find(&p, &f).map(Target::Page),
        };
        if let Some(target) = target {
            laid.links.push(Link { page, rect, target });
        }
    }
    for t in &book.toc {
        if let Some(p) = find(&t.path, &t.frag) {
            let label = if t.label.is_empty() { format!("{p}") } else { t.label.clone() };
            laid.outline.push((label, t.depth, p));
        }
    }
    laid
}

/// Page `n` (from 1) as w x h gray pixels; None past the last page or without the memory.
pub fn render_page(laid: &Laid, n: usize, images: &HashMap<String, Vec<u8>>) -> Option<Vec<u8>> {
    render_page_with(laid, n, images, true)
}

/// `render_page`, with or without the page number in the footer (an Anki card's area has none). // fork: Anki
pub fn render_page_with(laid: &Laid, n: usize, images: &HashMap<String, Vec<u8>>, footer: bool) -> Option<Vec<u8>> {
    let ops = laid.pages.get(n.checked_sub(1)?)?;
    let mut c = Canvas::default();
    if canvas_init(&mut c, laid.w, laid.h) != 0 {
        return None;
    }
    literata(|| {
        for o in ops {
            match o {
                Op::Text { x, base, px, face, italic: false, text } => {
                    font_draw(&mut c, *face, *px, *x, *base, text, 0);
                }
                Op::Text { x, base, px, face, italic: true, text } => oblique(&mut c, *face, *px, *x, *base, text),
                Op::Arabic { x, base, px, text } => draw_run(&mut c, &shape_rtl(text, *px), *px, *x, *base, 0),
                Op::Rule { x0, x1, y, t } => canvas_hline(&mut c, *x0, *x1, *y, *t, 0),
                Op::Image { key, x, y, w, h } => {
                    match images.get(key).and_then(|b| decode_gray(b)) {
                        Some((iw, ih, px)) => blit_scaled(&mut c, &px, iw as i32, ih as i32, *x, *y, *w, *h),
                        // too large to decode, or broken: a box keeps its place
                        None => crate::canvas::canvas_rect_outline(&mut c, crate::util::Rect { x: *x, y: *y, w: *w, h: *h }, 3, 120),
                    }
                }
            }
        }
        if footer {
            let dpi = (laid.h as f32 / 2480.0 * 300.0).max(72.0);
            let fpx = mm(2.6, dpi) as f32;
            let label = format!("{n}");
            let fw = font_measure(FontFace::Regular, fpx, &label);
            font_draw(&mut c, FontFace::Regular, fpx, (laid.w - fw) / 2, laid.h - mm(7.0, dpi), &label, 80);
        }
    });
    Some(c.px)
}

/// Text drawn upright on a scratch canvas, then sheared onto the page (darkest wins).
fn oblique(c: &mut Canvas, face: FontFace, px: f32, x: i32, base: i32, text: &str) {
    let asc = font_ascent(face, px);
    let desc = font_descent(face, px);
    let tw = font_measure(face, px, text);
    let (sw, sh) = (tw + (asc as f32 * SHEAR) as i32 + 4, asc + desc + 2);
    let mut s = Canvas::default();
    if sw <= 0 || sh <= 0 || canvas_init(&mut s, sw, sh) != 0 {
        font_draw(c, face, px, x, base, text, 0);
        return;
    }
    font_draw(&mut s, face, px, 0, asc, text, 0);
    for r in 0..sh {
        let dy = base - asc + r;
        if dy < c.clip.y || dy >= c.clip.y + c.clip.h || dy < 0 || dy >= c.h {
            continue;
        }
        let shift = ((asc - r) as f32 * SHEAR).round() as i32;
        for col in 0..sw {
            let v = s.px[(r * s.stride + col) as usize];
            if v == 255 {
                continue;
            }
            let dx = x + col + shift;
            if dx < c.clip.x || dx >= c.clip.x + c.clip.w || dx < 0 || dx >= c.w {
                continue;
            }
            let d = &mut c.px[(dy * c.stride + dx) as usize];
            *d = (*d).min(v);
        }
    }
}

/// Nearest-neighbour scaling (box-averaged when shrinking by more than 2) into the page.
#[allow(clippy::too_many_arguments)]
fn blit_scaled(c: &mut Canvas, src: &[u8], sw: i32, sh: i32, x: i32, y: i32, w: i32, h: i32) {
    for r in 0..h {
        let dy = y + r;
        if dy < 0 || dy >= c.h {
            continue;
        }
        let sy0 = (r as i64 * sh as i64 / h as i64) as i32;
        let sy1 = (((r + 1) as i64 * sh as i64 / h as i64) as i32).max(sy0 + 1).min(sh);
        for col in 0..w {
            let dx = x + col;
            if dx < 0 || dx >= c.w {
                continue;
            }
            let sx0 = (col as i64 * sw as i64 / w as i64) as i32;
            let sx1 = (((col + 1) as i64 * sw as i64 / w as i64) as i32).max(sx0 + 1).min(sw);
            let (mut sum, mut n) = (0u32, 0u32);
            for yy in sy0..sy1 {
                for xx in sx0..sx1 {
                    sum += src[(yy * sw + xx) as usize] as u32;
                    n += 1;
                }
            }
            c.px[(dy * c.stride + dx) as usize] = (sum / n.max(1)) as u8;
        }
    }
}

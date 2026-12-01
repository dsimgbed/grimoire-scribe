//! Ask (Gemini from the Kindle): typesetting. An answer, as light Markdown blocks, becomes 8-bit grey
//! page pictures (white paper, black text) that the answer pages carry as their template-role image paper.
//! Body text is Literata and headings Atkinson Hyperlegible Next, whatever font the owner has set for the
//! UI: the pictures are the same on every device and theme. Anything a face lacks is drawn by font.rs's
//! normal chain (a box at worst), and a word wider than the line is broken where it stops fitting.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, section 7.

use crate::canvas::*;
use crate::cformat;
use crate::font::*;
use crate::i18n::tr;
use crate::util::{mm_to_px, Rect};

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(String),
    Para(String),
    Bullet(String),
    Numbered(u32, String),
    Rule,
    /// (display number, title, uri), as the grounding gave them
    Sources(Vec<(u32, String, String)>),
    /// the search queries the model ran
    Searched(Vec<String>),
}

// ---- Markdown ----

/// The few Markdown shapes an answer uses: `#`..`###` headings, `-`/`*`/`+` bullets, `1.` numbered items,
/// `---` rules, and paragraphs (their lines joined; an indented line continues the bullet above it).
/// Inline `**bold**` stays in the text.
pub fn parse_light_markdown(md: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    // the last block an unindented text line may extend: a paragraph. Indented lines extend a list item.
    let mut open_para = false;
    for raw in md.lines() {
        let line = raw.trim_end();
        let t = line.trim_start();
        if t.is_empty() {
            open_para = false;
            continue;
        }
        let indented = line.len() - t.len() >= 2;
        if is_rule(t) {
            out.push(Block::Rule);
            open_para = false;
        } else if let Some(h) = heading_text(t) {
            out.push(Block::Heading(h.to_string()));
            open_para = false;
        } else if let Some(b) = bullet_text(t) {
            out.push(Block::Bullet(b.to_string()));
            open_para = false;
        } else if let Some((n, b)) = numbered_text(t) {
            out.push(Block::Numbered(n, b.to_string()));
            open_para = false;
        } else if open_para || (indented && matches!(out.last(), Some(Block::Bullet(_) | Block::Numbered(..)))) {
            match out.last_mut() {
                Some(Block::Para(s) | Block::Bullet(s) | Block::Numbered(_, s)) => {
                    s.push(' ');
                    s.push_str(t);
                }
                _ => unreachable!("open_para or a list item is the last block"),
            }
        } else {
            out.push(Block::Para(t.to_string()));
            open_para = true;
        }
    }
    out
}

fn is_rule(t: &str) -> bool {
    let c = match t.chars().next() {
        Some(c @ ('-' | '*' | '_')) => c,
        _ => return false,
    };
    t.chars().filter(|&x| x == c).count() >= 3 && t.chars().all(|x| x == c || x == ' ')
}

fn heading_text(t: &str) -> Option<&str> {
    let n = t.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&n) && t[n..].starts_with(' ') {
        Some(t[n..].trim())
    } else {
        None
    }
}

fn bullet_text(t: &str) -> Option<&str> {
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = t.strip_prefix(m) {
            return Some(r.trim());
        }
    }
    None
}

fn numbered_text(t: &str) -> Option<(u32, &str)> {
    let d = t.bytes().take_while(u8::is_ascii_digit).count();
    if d == 0 || d > 6 || !t[d..].starts_with(". ") {
        return None;
    }
    Some((t[..d].parse().ok()?, t[d + 2..].trim()))
}

/// Text split at its `**` marks: (piece, bold). An unmatched last mark stays literal text.
fn bold_runs(s: &str) -> Vec<(String, bool)> {
    let parts: Vec<&str> = s.split("**").collect();
    let marks = parts.len() - 1;
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut bold = false;
    for (i, p) in parts.iter().enumerate() {
        let mut piece = String::new();
        if i > 0 && marks % 2 == 1 && i == marks && !bold {
            // the unmatched mark: literal
            piece.push_str("**");
        } else if i > 0 {
            bold = !bold;
        }
        piece.push_str(p);
        if !piece.is_empty() {
            out.push((piece, bold));
        }
    }
    out
}

// ---- sources ----

const REDIRECT_HOST: &str = "vertexaisearch.cloud.google.com";

fn uri_host(uri: &str) -> String {
    let rest = uri.split_once("://").map_or(uri, |(_, r)| r);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or("");
    let host = auth.split(':').next().unwrap_or("").to_lowercase();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

fn looks_like_domain(s: &str) -> bool {
    let s = s.trim();
    let tld = match s.rsplit_once('.') {
        Some((a, t)) if !a.is_empty() => t,
        _ => return false,
    };
    tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        && !s.starts_with('.')
        && !s.contains("..")
}

/// One printed line for each source: `[n] Title — domain`. A Google redirect carries no domain of its
/// own, so it is taken from the title when that looks like one (and not repeated), else left out.
pub fn source_lines(blocks: &[Block]) -> Vec<String> {
    let mut v = Vec::new();
    for b in blocks {
        if let Block::Sources(list) = b {
            for (n, title, uri) in list {
                let title = title.trim();
                let host = uri_host(uri);
                let domain = if host == REDIRECT_HOST {
                    if looks_like_domain(title) { title.to_lowercase() } else { String::new() }
                } else {
                    host
                };
                let line = if title.is_empty() {
                    if domain.is_empty() { format!("[{n}] {uri}") } else { format!("[{n}] {domain}") }
                } else if domain.is_empty() || domain == title.to_lowercase() {
                    format!("[{n}] {title}")
                } else {
                    format!("[{n}] {title} \u{2014} {domain}")
                };
                v.push(line);
            }
        }
    }
    v
}

// ---- layout ----

/// Which family a piece of text is drawn in: the body's Literata or the headings' Atkinson.
#[derive(Clone, Copy, PartialEq)]
enum Fam {
    Body,
    Head,
}

const MARGIN_MM: f32 = 14.0;
const BODY_MM: f32 = 3.6;
const HEAD_MM: f32 = 5.0;
const SMALL_MM: f32 = 3.1;
/// leading: a line's pitch is its text size times this
const LEADING: f32 = 1.32;
const INK: u8 = 0;
/// secondary text and rules: dark enough to read on e-ink (never thin light grey)
const SOFT: u8 = 55;
/// the footer, a little lighter
const FOOT: u8 = 80;

/// One block, ready to wrap: what it is drawn in and how, and the space around it.
struct Item {
    fam: Fam,
    px: f32,
    gray: u8,
    /// whole-item bold (headings, the sources' label) on top of any `**` runs
    all_bold: bool,
    /// drawn at the left, the text indented past it
    label: Option<String>,
    indent: i32,
    /// a hanging indent: the first line starts at the left and the rest at `indent` (a source)
    hang: bool,
    runs: Vec<(String, bool)>,
    before: i32,
    after: i32,
    /// a rule instead of text
    rule: bool,
    /// the last line may not be the last on a page (a heading with nothing under it)
    keep_next: bool,
}

/// A wrapped line: pieces to draw one after the other, each (text, bold, width, space before it). A piece
/// with no space before it (the `.` in `**word**.`) is drawn flush against the one before.
struct Line {
    item: usize,
    first: bool,
    words: Vec<(String, bool, i32, bool)>,
}

fn face(bold: bool) -> FontFace {
    if bold { FontFace::Bold } else { FontFace::Regular }
}

fn fam_index(f: Fam) -> usize {
    let id: &[u8] = if f == Fam::Body { b"literata" } else { b"atkinson" };
    font_family_find(id).unwrap_or(0)
}

/// `f` run with the answer's faces: Classic (not Gothic), the family for `fam`, whatever the UI has set.
fn in_fam<R>(fam: Fam, f: impl FnOnce() -> R) -> R {
    font_with_family(fam_index(fam), f)
}

fn items_of(blocks: &[Block], dpi: f32) -> Vec<Item> {
    let body = mm_to_px(BODY_MM, dpi);
    let head = mm_to_px(HEAD_MM, dpi);
    let small = mm_to_px(SMALL_MM, dpi);
    let list_indent = mm_to_px(7.0, dpi) as i32;
    let gap = (body * 0.7) as i32;
    let mut items = Vec::new();
    let text = |fam, px, label: Option<String>, indent, s: &str, before, after| Item {
        fam,
        px,
        gray: INK,
        all_bold: false,
        label,
        indent,
        hang: false,
        runs: bold_runs(s),
        before,
        after,
        rule: false,
        keep_next: false,
    };
    for b in blocks {
        match b {
            Block::Heading(s) => {
                let mut it = text(Fam::Head, head, None, 0, s, gap * 2, gap / 2);
                it.all_bold = true;
                it.keep_next = true;
                items.push(it);
            }
            Block::Para(s) => items.push(text(Fam::Body, body, None, 0, s, 0, gap)),
            Block::Bullet(s) => items.push(text(Fam::Body, body, Some("\u{2022}".into()), list_indent, s, 0, gap / 2)),
            Block::Numbered(n, s) => items.push(text(Fam::Body, body, Some(format!("{n}.")), list_indent, s, 0, gap / 2)),
            Block::Rule => items.push(Item {
                fam: Fam::Body,
                px: body,
                gray: SOFT,
                all_bold: false,
                label: None,
                indent: 0,
                hang: false,
                runs: Vec::new(),
                before: gap / 2,
                after: gap,
                rule: true,
                keep_next: false,
            }),
            Block::Searched(qs) => {
                if qs.is_empty() {
                    continue;
                }
                let mut it = text(Fam::Body, small, None, 0, "", gap, gap / 2);
                // TRANSLATORS: label of the line of search queries under a typeset answer page; one short word
                // and a colon, bold at 37 px, in a 1500 px line shared with the queries (about 300 px at most).
                it.runs = vec![(tr("Searched:").to_string(), true), (format!(" {}", qs.join("; ")), false)];
                it.gray = SOFT;
                items.push(it);
            }
            Block::Sources(_) => {
                let mut first = true;
                for line in source_lines(std::slice::from_ref(b)) {
                    let mut it = text(Fam::Body, small, None, list_indent, &line, if first { gap } else { 0 }, gap / 3);
                    it.gray = SOFT;
                    it.hang = true;
                    items.push(it);
                    first = false;
                }
            }
        }
    }
    items
}

/// The widest prefix of `w` (in whole characters, at least one) that fits `max` px.
fn fit_prefix(f: FontFace, px: f32, w: &str, max: i32) -> usize {
    let ends: Vec<usize> = w.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
    let (mut lo, mut hi) = (1usize, ends.len());
    // the largest k in lo..=hi whose prefix fits, or lo when even one does not
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if font_measure(f, px, &w[..ends[mid - 1]]) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    ends[lo - 1]
}

/// Greedy wrap of one item into lines no wider than `width`.
fn wrap_item(ix: usize, it: &Item, width: i32) -> Vec<Line> {
    if it.rule {
        return vec![Line { item: ix, first: true, words: Vec::new() }];
    }
    // the pieces, each with whether a space comes before it; pieces with none between them (`word` and
    // the `.` after it) make one cluster, which is never split between lines
    let mut clusters: Vec<Vec<(&str, bool)>> = Vec::new();
    let mut pending = false;
    for (run, bold) in &it.runs {
        let bold = *bold || it.all_bold;
        if run.starts_with(char::is_whitespace) {
            pending = true;
        }
        for word in run.split_whitespace() {
            if pending || clusters.is_empty() {
                clusters.push(Vec::new());
            }
            clusters.last_mut().unwrap().push((word, bold));
            pending = true;
        }
        pending = run.ends_with(char::is_whitespace) || (pending && run.trim().is_empty() && !run.is_empty());
    }
    in_fam(it.fam, || {
        let avail = |first: bool| width - if first && it.hang { 0 } else { it.indent };
        let mut lines: Vec<Line> = Vec::new();
        let mut cur: Vec<(String, bool, i32, bool)> = Vec::new();
        let mut used = 0i32;
        let mut first = true;
        macro_rules! flush {
            () => {{
                lines.push(Line { item: ix, first, words: std::mem::take(&mut cur) });
                first = false;
                used = 0;
            }};
        }
        for cl in clusters {
            let widths: Vec<i32> = cl.iter().map(|(w, b)| font_measure(face(*b), it.px, w)).collect();
            let total: i32 = widths.iter().sum();
            let gap = |b: bool| font_measure(face(b), it.px, " ");
            // fits after what is on the line (a space between), or alone on a fresh one
            let lead = if cur.is_empty() { 0 } else { gap(cl[0].1) };
            if used + lead + total > avail(first) && !cur.is_empty() {
                flush!();
            }
            let lead = if cur.is_empty() { 0 } else { gap(cl[0].1) };
            if used + lead + total <= avail(first) {
                for (k, ((w, b), ww)) in cl.iter().zip(&widths).enumerate() {
                    cur.push((w.to_string(), *b, *ww, k == 0 && lead > 0));
                }
                used += lead + total;
                continue;
            }
            // alone on a line and still too wide: break its pieces where they stop fitting
            for (w, b) in cl {
                let f = face(b);
                let mut rest = w;
                while !rest.is_empty() {
                    let ww = font_measure(f, it.px, rest);
                    if used + ww <= avail(first) {
                        used += ww;
                        cur.push((rest.to_string(), b, ww, false));
                        break;
                    }
                    if !cur.is_empty() {
                        flush!();
                        continue;
                    }
                    let cut = fit_prefix(f, it.px, rest, avail(first));
                    let piece = &rest[..cut];
                    cur.push((piece.to_string(), b, font_measure(f, it.px, piece), false));
                    rest = &rest[cut..];
                    flush!();
                }
            }
        }
        if !cur.is_empty() || lines.is_empty() {
            lines.push(Line { item: ix, first, words: cur });
        }
        lines
    })
}

/// Where a line goes: its item, its top (px from the page's top) and the page it is on.
struct Placed {
    line: usize,
    y: i32,
}

struct Geom {
    w: i32,
    h: i32,
    margin: i32,
    /// the lines' column
    inner_w: i32,
    /// the lowest a line's bottom may reach (the footer lives below it)
    bottom: i32,
    footer_px: f32,
}

fn pitch(it: &Item) -> i32 {
    (it.px * LEADING).ceil() as i32
}

/// Lays the lines out on pages: each a list of (line, top).
fn paginate(items: &[Item], lines: &[Line], g: &Geom) -> Vec<Vec<Placed>> {
    let top = g.margin;
    let mut pages: Vec<Vec<Placed>> = vec![Vec::new()];
    let mut y = top;
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        let it = &items[l.item];
        let rule_h = if it.rule { 2.max((it.px / 14.0) as i32) } else { 0 };
        let h = if it.rule { rule_h } else { pitch(it) };
        let at_top = y == top;
        // the item's space before it, kept off the top of a page
        let before = if l.first && !at_top { it.before } else { 0 };
        // a heading keeps company with the line under it
        let mut need = before + h;
        if it.keep_next && l.first {
            let run = lines[i..].iter().take_while(|x| x.item == l.item).count() as i32;
            let next_h = lines.get(i + run as usize).map_or(0, |n| pitch(&items[n.item]));
            need += (run - 1) * h + next_h;
        }
        if y + need > g.bottom && !at_top {
            pages.push(Vec::new());
            y = top;
            continue;
        }
        y += before;
        pages.last_mut().unwrap().push(Placed { line: i, y });
        y += h;
        let last = lines.get(i + 1).is_none_or(|n| n.item != l.item);
        if last {
            y += it.after;
        }
        i += 1;
    }
    pages
}

fn draw_page(items: &[Item], lines: &[Line], placed: &[Placed], g: &Geom, n: usize, total: usize) -> Vec<u8> {
    let mut c = Canvas::default();
    if canvas_init(&mut c, g.w, g.h) != 0 {
        return vec![255u8; (g.w.max(0) as usize) * (g.h.max(0) as usize)];
    }
    // nothing, however long or wide, reaches the margins
    canvas_set_clip(&mut c, Rect { x: g.margin, y: g.margin, w: g.inner_w.max(0), h: (g.h - 2 * g.margin).max(0) });
    for p in placed {
        let l = &lines[p.line];
        let it = &items[l.item];
        if it.rule {
            canvas_hline(&mut c, g.margin, g.margin + g.inner_w, p.y, 2.max((it.px / 14.0) as i32), it.gray);
            continue;
        }
        in_fam(it.fam, || {
            let text_x = g.margin + if l.first && it.hang { 0 } else { it.indent };
            let line_h = pitch(it);
            let (asc, desc) = (font_ascent(face(it.all_bold), it.px), font_descent(face(it.all_bold), it.px));
            let base = p.y + (line_h - (asc + desc)) / 2 + asc;
            if let (true, Some(lab)) = (l.first, &it.label) {
                font_draw(&mut c, face(it.all_bold), it.px, g.margin, base, lab, it.gray);
            }
            let mut x = text_x;
            for (k, (w, bold, width, spaced)) in l.words.iter().enumerate() {
                // (the space before a word is the width of a space in its face, as wrap_item measured it)
                if k > 0 && *spaced {
                    x += font_measure(face(*bold), it.px, " ");
                }
                font_draw(&mut c, face(*bold), it.px, x, base, w, it.gray);
                x += width;
            }
        });
    }
    // the footer, centred in the column under the text
    in_fam(Fam::Head, || {
        // TRANSLATORS: footer of a typeset answer page, centred at 37 px in a 1500 px line: the page
        // number and the page count (the first %d is the page, the second the count), e.g. "Answers · 2/3".
        let label = cformat!(tr("Answers · %d/%d"), n as i32, total as i32);
        let w = font_measure(FontFace::Regular, g.footer_px, &label);
        let desc = font_descent(FontFace::Regular, g.footer_px);
        let base = g.h - g.margin - desc - (g.footer_px * 0.1) as i32;
        font_draw(&mut c, FontFace::Regular, g.footer_px, g.margin + (g.inner_w - w) / 2, base, &label, FOOT);
    });
    std::mem::take(&mut c.px)
}

/// The answer as pages of `w` x `h` 8-bit grey pixels (white paper): blocks flow down a column with 14 mm
/// margins and continue on the next page when one runs out; each page has a footer "Answers · n/total".
/// Always at least one page.
pub fn typeset_pages(blocks: &[Block], w: i32, h: i32, dpi: f32) -> Vec<Vec<u8>> {
    let (w, h) = (w.max(1), h.max(1));
    font_init();
    let was_gothic = font_gothic();
    font_set_gothic(false);
    let margin = (mm_to_px(MARGIN_MM, dpi) as i32).min(w / 3).min(h / 3);
    let footer_px = mm_to_px(SMALL_MM, dpi);
    let g = Geom {
        w,
        h,
        margin,
        inner_w: w - 2 * margin,
        bottom: h - margin - (footer_px * 1.9) as i32,
        footer_px,
    };
    let items = items_of(blocks, dpi);
    let mut lines: Vec<Line> = Vec::new();
    for (ix, it) in items.iter().enumerate() {
        lines.extend(wrap_item(ix, it, g.inner_w));
    }
    let pages = paginate(&items, &lines, &g);
    let total = pages.len();
    let out = pages.iter().enumerate().map(|(i, p)| draw_page(&items, &lines, p, &g, i + 1, total)).collect();
    font_set_gothic(was_gothic);
    out
}

/// The text of each wrapped line, as laid out for a page `w` px wide (a space only where one is drawn):
/// for tests of the line breaking.
pub fn layout_text(blocks: &[Block], w: i32, dpi: f32) -> Vec<String> {
    font_init();
    let was_gothic = font_gothic();
    font_set_gothic(false);
    let margin = (mm_to_px(MARGIN_MM, dpi) as i32).min(w / 3);
    let items = items_of(blocks, dpi);
    let mut out = Vec::new();
    for (ix, it) in items.iter().enumerate() {
        for l in wrap_item(ix, it, w - 2 * margin) {
            let mut t = String::new();
            for (k, (word, _, _, spaced)) in l.words.iter().enumerate() {
                if k > 0 && *spaced {
                    t.push(' ');
                }
                t.push_str(word);
            }
            out.push(t);
        }
    }
    font_set_gothic(was_gothic);
    out
}

/// An 8-bit grey picture as a PNG file's bytes (empty when `px` is not `w * h` long).
pub fn encode_png_gray(px: &[u8], w: i32, h: i32) -> Vec<u8> {
    if w < 1 || h < 1 || px.len() != (w as usize) * (h as usize) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(px.len() / 8 + 1024);
    let ok = (|| -> Result<(), png::EncodingError> {
        let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Balanced);
        e.set_filter(png::Filter::Adaptive);
        e.write_header()?.write_image_data(px)
    })();
    if ok.is_err() {
        out.clear();
    }
    out
}

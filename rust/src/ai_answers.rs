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
use crate::page::Page;
use crate::util::{mm_to_px, Rect};
use std::collections::{HashMap, HashSet};
use std::path::Path;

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

// ---- text Grimoire cannot draw ----

/// Combining mark + base letter -> the one precomposed letter, for the few the Pashto tutor's key uses
/// (macron vowels, ṭ ḍ ṇ, ǵ) and their capitals. The answer fonts have no ṛ or ẍ (they would draw as
/// boxes), so the key's ړ is ř and its ښ is ĥ, and r + dot below, x + diaeresis and x + caron (the old
/// key's ښ) compose to those.
fn compose_pair(base: char, mark: char) -> Option<char> {
    Some(match (base, mark) {
        ('a', '\u{304}') => 'ā',
        ('e', '\u{304}') => 'ē',
        ('i', '\u{304}') => 'ī',
        ('o', '\u{304}') => 'ō',
        ('u', '\u{304}') => 'ū',
        ('A', '\u{304}') => 'Ā',
        ('E', '\u{304}') => 'Ē',
        ('I', '\u{304}') => 'Ī',
        ('O', '\u{304}') => 'Ō',
        ('U', '\u{304}') => 'Ū',
        ('t', '\u{323}') => 'ṭ',
        ('d', '\u{323}') => 'ḍ',
        ('r', '\u{323}') => 'ř',
        ('n', '\u{323}') => 'ṇ',
        ('T', '\u{323}') => 'Ṭ',
        ('D', '\u{323}') => 'Ḍ',
        ('R', '\u{323}') => 'Ř',
        ('N', '\u{323}') => 'Ṇ',
        ('g', '\u{301}') => 'ǵ',
        ('G', '\u{301}') => 'Ǵ',
        ('x', '\u{308}') | ('x', '\u{30C}') => 'ĥ',
        ('X', '\u{308}') | ('X', '\u{30C}') => 'Ĥ',
        _ => return None,
    })
}

/// A precomposed letter the answer fonts lack, as the one they have (see `compose_pair`).
fn drawable_letter(c: char) -> char {
    match c {
        'ṛ' => 'ř',
        'Ṛ' => 'Ř',
        'ẍ' | 'ẋ' => 'ĥ',
        'Ẍ' | 'Ẋ' => 'Ĥ',
        other => other,
    }
}

/// Characters of the Arabic script blocks (Arabic, Supplement, Extended-A, Presentation Forms A and B) and
/// the joiners and direction marks that go with them.
fn is_arabic_script(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF | 0x200C..=0x200F)
}

fn is_open_mark(c: char) -> bool {
    matches!(c, '\'' | '"' | '\u{2018}' | '\u{201C}' | '\u{AB}' | '\u{2039}' | '(' | '[' | '{')
}

fn close_of(open: char) -> char {
    match open {
        '\u{2018}' => '\u{2019}',
        '\u{201C}' => '\u{201D}',
        '\u{AB}' => '\u{BB}',
        '\u{2039}' => '\u{203A}',
        '(' => ')',
        '[' => ']',
        '{' => '}',
        other => other,
    }
}

/// One line with its Arabic-script characters already gone: drops quote and bracket pairs (and empty `**`
/// bold) that hold only spaces and punctuation, then trims the spaces that leaves.
fn tidy_line(line: &str) -> String {
    let mut cs: Vec<char> = line.chars().collect();
    loop {
        let mut cut: Option<(usize, usize)> = None;
        'scan: for i in 0..cs.len() {
            if cs[i] == '*' && cs.get(i + 1) == Some(&'*') {
                let mut j = i + 2;
                while j < cs.len() && cs[j] == ' ' {
                    j += 1;
                }
                if cs.get(j) == Some(&'*') && cs.get(j + 1) == Some(&'*') {
                    cut = Some((i, j + 2));
                    break 'scan;
                }
                continue;
            }
            if !is_open_mark(cs[i]) {
                continue;
            }
            // a straight quote closes at the next one; an apostrophe inside a word is not an opener
            if matches!(cs[i], '\'' | '"') && i > 0 && cs[i - 1].is_alphanumeric() {
                continue;
            }
            let close = close_of(cs[i]);
            let mut j = i + 1;
            while j < cs.len() && cs[j] != close && !is_open_mark(cs[j]) && !cs[j].is_alphanumeric() && !(cs[j] == '*') {
                j += 1;
            }
            if cs.get(j) == Some(&close) {
                cut = Some((i, j + 1));
                break 'scan;
            }
        }
        match cut {
            Some((a, b)) => {
                cs.drain(a..b);
            }
            None => break,
        }
    }
    let mut out = String::new();
    for &c in &cs {
        let space_before = out.ends_with(' ');
        // (a quote that opens: at the start, or after a space or an opening bracket)
        let opening_quote = {
            let mut r = out.chars().rev();
            matches!(r.next(), Some('\'' | '"' | '\u{2018}' | '\u{201C}' | '\u{AB}' | '\u{2039}')) && matches!(r.next(), None | Some(' ' | '(' | '[' | '{'))
        };
        if c == ' ' && (out.is_empty() || space_before || opening_quote || out.ends_with(['(', '[', '{'])) {
            continue;
        }
        if space_before && matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}') {
            out.pop();
        }
        out.push(c);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Text as the answer pages can draw it. Grimoire's fonts have no Arabic script, and the typesetter has no
/// shaping and does not attach combining marks, so: composes the combining marks it can (macron, dot below,
/// acute, diaeresis, `x` + caron), swaps the ṛ and ẍ the fonts lack for ř and ĥ, removes the ones it cannot
/// (U+0300..U+036F) and all Arabic-script characters, and, on a line where something was removed, drops the quote and bracket pairs that held only
/// those, collapses doubled spaces and trims the spaces before punctuation and inside an opening bracket or quote. Other text, and the line breaks
/// and indents of Markdown, are untouched.
/// Delete this when real Arabic-script rendering lands: see the workspace's docs/future-ideas.md, "Pashto
/// (Arabic-script) text on answer pages".
pub fn strip_undrawable(s: &str) -> String {
    s.split('\n')
        .map(|line| {
            let mut kept = String::with_capacity(line.len());
            let mut removed = false;
            for c in line.chars() {
                if is_arabic_script(c) {
                    removed = true;
                } else if ('\u{300}'..='\u{36F}').contains(&c) {
                    match kept.pop() {
                        Some(base) => match compose_pair(base, c) {
                            Some(one) => kept.push(one),
                            None => {
                                kept.push(base);
                                removed = true;
                            }
                        },
                        None => removed = true,
                    }
                } else {
                    kept.push(drawable_letter(c));
                }
            }
            if !removed {
                return kept;
            }
            let indent = kept.len() - kept.trim_start().len();
            format!("{}{}", &kept[..indent], tidy_line(&kept[indent..]))
        })
        .collect::<Vec<_>>()
        .join("\n")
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

/// 18 mm: clears the editor's left-docked panel (about 15 mm) so a heading's first characters stay visible
const MARGIN_MM: f32 = 18.0;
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

/// The answer as pages of `w` x `h` 8-bit grey pixels (white paper): blocks flow down a column with 18 mm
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

// ---- answer state ----
//
// Kept per notebook in `<ai_dir>/answers/<notebook id>.ini`, outside the notebook folder so the on-disk
// format is untouched. Strokes have no ids or times, so what was answered is remembered per page: a hash
// of its ink as of the last run that covered it, and the boxes (0-1000 page units) of the marks answered.

/// One answered mark: its badge number, the page it is on, its box and the answer page that holds the reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkItem {
    pub n: u32,
    pub page_id: u32,
    /// x0, y0, x1, y1 in 0..=1000 page units (x scaled by 1000/w, y by 1000/h)
    pub box_k: [u16; 4],
    pub answer_page_id: u32,
    /// the marked text as the model quoted it (empty when unknown: a state written before quotes were kept)
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookAnswers {
    /// page id -> `ink_fingerprint` of the page at the last run that covered it (a page where the model
    /// found nothing is recorded too, so it is not sent again until its ink changes)
    pub fingerprints: HashMap<u32, u64>,
    pub items: Vec<MarkItem>,
    /// answer page id -> the page it answers
    pub answer_pages: HashMap<u32, u32>,
    /// the badge number the next answered mark gets
    pub next_n: u32,
    /// page id -> (file length, modified time in ns) of the page file when its fingerprint was recorded. A
    /// page whose file still has this length and time is unchanged, found without opening it (the UI
    /// thread never reads page files). Written by `record_page`; a state file without it loads empty.
    pub stats: HashMap<u32, (u64, i64)>,
    /// The ids of the pictures (`bg/<id>.png`, role 0) the answer pages were given. A page added after one of
    /// them takes the notebook's paper, not the answer (`store_new_page_paper`): an answer is no template.
    pub pictures: HashSet<u32>,
}

impl Default for NotebookAnswers {
    fn default() -> Self {
        NotebookAnswers { fingerprints: HashMap::new(), items: Vec::new(), answer_pages: HashMap::new(), next_n: 1, stats: HashMap::new(), pictures: HashSet::new() }
    }
}

/// Length and modified time (ns since the epoch, 0 when the system gives none) of a plain file, by a stat.
/// None for a file that is not there or is no plain file (a link is not followed).
pub fn file_stat(path: &Path) -> Option<(u64, i64)> {
    let md = std::fs::symlink_metadata(path).ok()?;
    if !md.is_file() {
        return None;
    }
    let ns = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos().min(i64::MAX as u128) as i64);
    Some((md.len(), ns))
}

/// Records that a page was covered by a run: its ink fingerprint and the stat of its file at that time.
pub fn record_page(a: &mut NotebookAnswers, page_id: u32, fp: u64, len: u64, mtime: i64) {
    a.fingerprints.insert(page_id, fp);
    a.stats.insert(page_id, (len, mtime));
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// What `ink_fingerprint` gives a page with no strokes. Such a page has nothing to answer.
pub const EMPTY_INK_FINGERPRINT: u64 = FNV_OFFSET;

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(FNV_PRIME);
    }
}

/// FNV-1a over each stroke's tool, colour (its spare record bytes), width and points, in draw order: the
/// same ink gives the same value, and adding, removing or moving a stroke changes it.
pub fn ink_fingerprint(p: &Page) -> u64 {
    let mut h = EMPTY_INK_FINGERPRINT;
    for s in &p.strokes {
        fnv(&mut h, &s.tool.0.to_le_bytes());
        fnv(&mut h, &s.ext);
        fnv(&mut h, &s.params.size_min_mm.to_bits().to_le_bytes());
        fnv(&mut h, &s.params.size_max_mm.to_bits().to_le_bytes());
        // (the count keeps one stroke's points apart from the next stroke's)
        fnv(&mut h, &(s.pts.len() as u32).to_le_bytes());
        for q in &s.pts {
            fnv(&mut h, &q.x.to_bits().to_le_bytes());
            fnv(&mut h, &q.y.to_bits().to_le_bytes());
        }
    }
    h
}

/// A page-px rectangle (a stroke's `bbox`) as a box in 0..=1000 page units.
pub fn stroke_box_k(r: Rect, w: i32, h: i32) -> [u16; 4] {
    let (w, h) = (w.max(1) as i64, h.max(1) as i64);
    let sx = |x: i32| (x as i64 * 1000 / w).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    let sy = |y: i32| (y as i64 * 1000 / h).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    clamp_box([sx(r.x), sy(r.y), sx(r.x.saturating_add(r.w)), sy(r.y.saturating_add(r.h))])
}

/// Orders a box's corners (x0, y0, x1, y1) and clamps each to 0..=1000. A model can name a box outside the
/// page or with its corners swapped.
pub fn clamp_box(b: [i32; 4]) -> [u16; 4] {
    let c = |v: i32| v.clamp(0, 1000) as u16;
    let (x0, x1) = (b[0].min(b[2]), b[0].max(b[2]));
    let (y0, y1) = (b[1].min(b[3]), b[1].max(b[3]));
    [c(x0), c(y0), c(x1), c(y1)]
}

/// The pages worth sending: those whose ink differs from the recorded fingerprint (or has none recorded),
/// in the order given. Answer pages and pages without ink are never candidates.
pub fn pages_with_new_marks(a: &NotebookAnswers, pages: &[(u32, u64)]) -> Vec<u32> {
    pages
        .iter()
        .filter(|(id, fp)| *fp != EMPTY_INK_FINGERPRINT && !a.answer_pages.contains_key(id) && a.fingerprints.get(id) != Some(fp))
        .map(|(id, _)| *id)
        .collect()
}

const ANSWERED_GROW_K: i32 = 25;

/// True when the stroke's box touches some answered mark's box on `page_id`, that box grown by 25 units. A
/// model's box often covers only part of a mark (the "?" and not the circle round the text), so a stroke that
/// merely reaches the box counts: the rest of the mark stays black otherwise and reads as new. A stroke with no
/// width or height (a straight line) counts as one unit thick.
pub fn stroke_is_answered(a: &NotebookAnswers, page_id: u32, stroke_bounds_k: [u16; 4]) -> bool {
    let s = stroke_bounds_k.map(|v| v as i64);
    let (sw, sh) = ((s[2] - s[0]).max(1), (s[3] - s[1]).max(1));
    a.items.iter().filter(|it| it.page_id == page_id).any(|it| {
        let g = it.box_k.map(|v| v as i64);
        let grow = ANSWERED_GROW_K as i64;
        let (gx0, gy0, gx1, gy1) = (g[0] - grow, g[1] - grow, g[2] + grow, g[3] + grow);
        let iw = (s[0] + sw).min(gx1) - s[0].max(gx0);
        let ih = (s[1] + sh).min(gy1) - s[1].max(gy0);
        iw > 0 && ih > 0
    })
}

const BADGE_MM: f32 = 6.0;
const BADGE_GAP_MM: f32 = 0.8;

/// Where each answered mark's numbered badge goes on a page of `w` x `h` px: a 6 mm circle's square just
/// outside the box's top-right corner (up and to the right), moved inside the page where it would fall off.
pub fn badge_rects(a: &NotebookAnswers, page_id: u32, w: i32, h: i32, dpi: f32) -> Vec<(u32, Rect)> {
    let d = (mm_to_px(BADGE_MM, dpi).round() as i32).max(1);
    let gap = mm_to_px(BADGE_GAP_MM, dpi).round() as i32;
    a.items
        .iter()
        .filter(|it| it.page_id == page_id)
        .map(|it| {
            let cx = (it.box_k[2] as i64 * w as i64 / 1000) as i32;
            let cy = (it.box_k[1] as i64 * h as i64 / 1000) as i32;
            // (max(0) last: on a page smaller than the badge, the top-left stays on it)
            let x = (cx + gap).min(w - d).max(0);
            let y = (cy - gap - d).min(h - d).max(0);
            (it.n, Rect::new(x, y, d, d))
        })
        .collect()
}

/// A quote as lower-case hex of its UTF-8 bytes: no comma, newline or `=` can break the item line.
pub fn hex_encode(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// The text `hex_encode` made; None for anything else.
pub fn hex_decode(h: &str) -> Option<String> {
    if h.len() % 2 != 0 || !h.is_ascii() {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

const ANSWERS_FILE_MAX: usize = 4 << 20;

/// `<ai_dir>/answers/<nb_id>.ini`, or None for an id that could point outside that dir.
fn answers_path(ai_dir: &Path, nb_id: &str) -> Option<std::path::PathBuf> {
    if nb_id.is_empty() || nb_id.contains('/') || nb_id.contains('\\') || nb_id.contains("..") || nb_id.contains('\0') {
        return None;
    }
    Some(ai_dir.join("answers").join(format!("{nb_id}.ini")))
}

/// Reads a notebook's answer state. A missing or unreadable file, or a bad id, is the empty state; a damaged
/// line is skipped. `next_n` is never left at or below a number already used.
pub fn answers_load(ai_dir: &Path, nb_id: &str) -> NotebookAnswers {
    let mut a = NotebookAnswers::default();
    let Some(path) = answers_path(ai_dir, nb_id) else { return a };
    let Some(bytes) = crate::util::read_file_max(&path.to_string_lossy(), ANSWERS_FILE_MAX) else { return a };
    let text = String::from_utf8_lossy(&bytes);
    let mut next_n = 1u32;
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = match name {
                "fingerprints" | "items" | "answer_pages" | "stats" | "pictures" => name,
                _ => "",
            };
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match section {
            "" if k == "next_n" => next_n = v.parse().unwrap_or(1),
            "fingerprints" => {
                if let (Ok(id), Ok(fp)) = (k.parse::<u32>(), u64::from_str_radix(v, 16)) {
                    a.fingerprints.insert(id, fp);
                }
            }
            "stats" => {
                let f: Vec<&str> = v.split(',').map(str::trim).collect();
                if let (Ok(id), Some(Ok(len)), Some(Ok(mt))) = (k.parse::<u32>(), f.first().map(|x| x.parse::<u64>()), f.get(1).map(|x| x.parse::<i64>())) {
                    if f.len() == 2 {
                        a.stats.insert(id, (len, mt));
                    }
                }
            }
            "pictures" => {
                if let Ok(id) = k.parse::<u32>() {
                    a.pictures.insert(id);
                }
            }
            "answer_pages" => {
                if let (Ok(id), Ok(of)) = (k.parse::<u32>(), v.parse::<u32>()) {
                    a.answer_pages.insert(id, of);
                }
            }
            "items" if k == "item" => {
                let f: Vec<&str> = v.split(',').map(str::trim).collect();
                let num = |i: usize| f.get(i).and_then(|x| x.parse::<u32>().ok());
                if f.len() == 7 || f.len() == 8 {
                    if let (Some(n), Some(page_id), Some(x0), Some(y0), Some(x1), Some(y1), Some(answer_page_id)) =
                        (num(0), num(1), num(2), num(3), num(4), num(5), num(6))
                    {
                        let box_k = clamp_box([x0.min(1000) as i32, y0.min(1000) as i32, x1.min(1000) as i32, y1.min(1000) as i32]);
                        a.items.push(MarkItem { n, page_id, box_k, answer_page_id, quote: f.get(7).and_then(|h| hex_decode(h)).unwrap_or_default() });
                    }
                }
            }
            _ => {}
        }
    }
    let used = a.items.iter().map(|it| it.n).max().unwrap_or(0);
    a.next_n = next_n.max(used.saturating_add(1)).max(1);
    a
}

/// Writes a notebook's answer state (the `answers/` dir is made if missing), atomically. 0 on success, -1
/// on a bad id or a failed write.
pub fn answers_save(ai_dir: &Path, nb_id: &str, a: &NotebookAnswers) -> i32 {
    let Some(path) = answers_path(ai_dir, nb_id) else { return -1 };
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return -1;
        }
    }
    let mut out = format!("next_n={}\n\n[fingerprints]\n", a.next_n);
    let mut fps: Vec<(&u32, &u64)> = a.fingerprints.iter().collect();
    fps.sort();
    for (id, fp) in fps {
        out.push_str(&format!("{id}={fp:x}\n"));
    }
    out.push_str("\n[items]\n");
    for it in &a.items {
        let b = it.box_k;
        out.push_str(&format!("item={},{},{},{},{},{},{}", it.n, it.page_id, b[0], b[1], b[2], b[3], it.answer_page_id));
        if !it.quote.is_empty() {
            out.push(',');
            out.push_str(&hex_encode(&it.quote));
        }
        out.push('\n');
    }
    out.push_str("\n[stats]\n");
    let mut sts: Vec<(&u32, &(u64, i64))> = a.stats.iter().collect();
    sts.sort();
    for (id, (len, mt)) in sts {
        out.push_str(&format!("{id}={len},{mt}\n"));
    }
    out.push_str("\n[answer_pages]\n");
    let mut aps: Vec<(&u32, &u32)> = a.answer_pages.iter().collect();
    aps.sort();
    for (id, of) in aps {
        out.push_str(&format!("{id}={of}\n"));
    }
    out.push_str("\n[pictures]\n");
    let mut pics: Vec<&u32> = a.pictures.iter().collect();
    pics.sort();
    for id in pics {
        out.push_str(&format!("{id}=1\n"));
    }
    crate::util::write_file_atomic(&path.to_string_lossy(), out.as_bytes())
}

//! Ask (Gemini from the Kindle): typesetting. An answer, as light Markdown blocks, becomes 8-bit grey
//! page pictures (white paper, black text) that the answer pages carry as their template-role image paper.
//! Body text is Literata and headings Atkinson Hyperlegible Next, whatever font the owner has set for the
//! UI: the pictures are the same on every device and theme. Anything a face lacks is drawn by font.rs's
//! normal chain (a box at worst), and a word wider than the line is broken where it stops fitting.
//!
//! Arabic script (Pashto) is drawn in Noto Naskh Arabic by ai_script.rs, never by font.rs: a paragraph is
//! split into pieces ("atoms") of one face and one direction level, wrapped on logical order at spaces,
//! and each line is then put in visual order and drawn, a right-to-left paragraph right-aligned. The bidi
//! rules are a small subset of UAX #9 (no explicit embeddings or isolates): see `resolve_levels`.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, section 7, and
//! docs/superpowers/specs/2026-12-01-ask-pashto-script-design.md.

use crate::ai_math::{math_draw, math_layout, math_plain, math_ranges, math_spans, math_split_top, MathBox, Span};
use crate::ai_script::{draw_run, is_arabic_script, line_metrics, shape_rtl, ShapedRun};
use crate::canvas::*;
use crate::cformat;
use crate::font::*;
use crate::i18n::tr;
use crate::page::Page;
use crate::util::{mm_to_px, Rect};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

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
    /// a display formula (`$$…$$`, `\[…\]`): its LaTeX, without the delimiters. fork: Ask
    Math(String),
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

/// One line after undrawable marks were taken out of it: drops quote and bracket pairs (and empty `**`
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

/// `tidy_line` on the words of `line` only: its formulas (`$…$`, `$$…$$`, `\(…\)`) stand as written, LaTeX's empty
/// groups (`{}^{14}C`, `&{}=`) with them, and the space on each side of a formula stays. fork: Ask
fn tidy_outside_math(line: &str) -> String {
    let ranges = math_ranges(line, true);
    if ranges.is_empty() {
        return tidy_line(line);
    }
    let mut out = String::new();
    let mut at = 0;
    let words = |out: &mut String, t: &str| {
        let lead = t.starts_with(char::is_whitespace) && !out.is_empty();
        let tidy = tidy_line(t);
        if lead && !tidy.is_empty() && !tidy.starts_with([',', '.', ';', ':', '!', '?', ')', ']', '}']) {
            out.push(' ');
        }
        out.push_str(&tidy);
        tidy.is_empty()
    };
    for (a, _, _, d) in ranges {
        let gap = &line[at..a];
        let empty = words(&mut out, gap);
        if (empty && gap.chars().any(char::is_whitespace) || !empty && gap.ends_with(char::is_whitespace)) && !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(&line[a..d]);
        at = d;
    }
    words(&mut out, &line[at..]);
    out
}

/// Text as the answer pages can draw it. Arabic script is kept: ai_script.rs shapes and draws it. What the
/// Latin faces cannot draw is the combining marks, which the typesetter does not attach to a letter, so:
/// composes the ones it can (macron, dot below, acute, diaeresis, `x` + caron), swaps the ṛ and ẍ the fonts
/// lack for ř and ĥ, removes the combining marks it cannot compose (U+0300..U+036F), and, on a line where one
/// was removed, drops the quote and bracket pairs that held only spaces and punctuation as a result,
/// collapses doubled spaces and trims the spaces before punctuation and inside an opening bracket or quote.
/// Other text, and the line breaks and indents of Markdown, are untouched.
pub fn strip_undrawable(s: &str) -> String {
    s.split('\n')
        .map(|line| {
            let mut kept = String::with_capacity(line.len());
            let mut removed = false;
            for c in line.chars() {
                if ('\u{300}'..='\u{36F}').contains(&c) {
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
            format!("{}{}", &kept[..indent], tidy_outside_math(&kept[indent..]))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- Markdown ----

/// The few Markdown shapes an answer uses: `#`..`###` headings, `-`/`*`/`+` bullets, `1.` numbered items,
/// `---` rules, and paragraphs (their lines joined; an indented line continues the bullet above it).
/// Inline `**bold**` stays in the text.
pub fn parse_light_markdown(md: &str) -> Vec<Block> {
    // (display math first, so a formula's lines are never read as list items or paragraphs) // fork: Ask
    let mut out: Vec<Block> = Vec::new();
    for (math, piece) in display_math_split(md) {
        if math {
            out.push(Block::Math(piece));
        } else {
            out.extend(parse_markdown_lines(&piece));
        }
    }
    out
}

/// `md` cut into Markdown and display formulas (`$$…$$`, `\[…\]`, the LaTeX between them trimmed, possibly over
/// several lines): (true, formula) or (false, Markdown). A delimiter that does not close, or holds nothing, stays
/// in the text. fork: Ask
fn display_math_split(md: &str) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let (mut i, mut start) = (0usize, 0usize);
    while i < md.len() {
        let rest = &md[i..];
        let close = if rest.starts_with("$$") {
            Some(("$$", 2))
        } else if rest.starts_with("\\[") && md[..i].rsplit('\n').next().is_some_and(|l| l.trim().is_empty()) {
            Some(("\\]", 2))
        } else {
            None
        };
        if let Some((end, open_len)) = close {
            if let Some(k) = rest[open_len..].find(end) {
                let inner = rest[open_len..open_len + k].trim();
                if !inner.is_empty() {
                    out.push((false, md[start..i].to_string()));
                    out.push((true, inner.to_string()));
                    i += open_len + k + end.len();
                    start = i;
                    continue;
                }
            }
            i += open_len;
            continue;
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    out.push((false, md[start..].to_string()));
    out.retain(|(m, t)| *m || !t.trim().is_empty());
    out
}

/// The line-by-line part of `parse_light_markdown`, for Markdown with no display math in it.
fn parse_markdown_lines(md: &str) -> Vec<Block> {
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
/// Formulas are set at this much of the text's size: STIX Two Math's letters are larger than Literata's at one size,
/// and this matches their x-heights on the page. fork: Ask
const MATH_SIZE: f32 = 0.93;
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
    /// the formulas the runs hold, each as one placeholder character (`math_ph`): its LaTeX and the scale it is
    /// drawn at (below 1 when it had to shrink to fit the line). fork: Ask
    maths: Vec<(String, f32)>,
    /// a display formula: its lines centred, the formulas in display style. fork: Ask
    display: bool,
}

/// Which face draws an atom: the Latin family in force, Noto Naskh Arabic, or nothing (the space between words).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Latin,
    Naskh,
    Space,
    /// a formula (ai_math.rs), drawn as laid out; its `text` is the formula as words. fork: Ask
    Math,
}

/// A piece of a line drawn as one unit: text of one face, one bold setting (Latin only: the Naskh face has
/// one weight) and one direction level (even: left to right, odd: right to left; see `resolve_levels`).
/// `text` is the logical text; a Latin atom at an odd level is drawn mirrored and reversed (`latin_visual`)
/// and a Naskh one is shaped as it reads (`naskh_run`).
struct Atom {
    text: String,
    bold: bool,
    kind: Kind,
    level: u8,
    width: i32,
    /// the shaped glyphs of a Naskh atom
    run: Option<ShapedRun>,
    /// the laid-out formula of a Math atom. fork: Ask
    math: Option<Rc<MathBox>>,
}

/// A wrapped line: atoms in logical order, a space atom between two words. Atoms joined without a space
/// (the `.` in `**word**.`) are drawn flush against each other.
struct Line {
    item: usize,
    first: bool,
    atoms: Vec<Atom>,
    /// the paragraph runs right to left: the line is right-aligned, its starting side the right
    rtl: bool,
    /// the line's pitch (its height with the space under it): the item's, or more for Arabic script
    pitch: i32,
}

/// The placeholder character a run holds for its item's formula `k`: one of Supplementary Private Use Area-A, which
/// no answer text has (strip_undrawable keeps it, and the bidi pass reads it as left to right). fork: Ask
fn math_ph(k: usize) -> char {
    char::from_u32(0xF0000 + k.min(0xFFFD) as u32).unwrap_or('\u{F0000}')
}

fn ph_index(c: char) -> Option<usize> {
    let v = c as u32;
    (0xF0000..=0xFFFFD).contains(&v).then(|| (v - 0xF0000) as usize)
}

/// `s` with each inline formula replaced by its placeholder, the formulas pushed onto `maths`. fork: Ask
fn with_placeholders(s: &str, maths: &mut Vec<(String, f32)>) -> String {
    let mut out = String::with_capacity(s.len());
    for sp in math_spans(s) {
        match sp {
            Span::Text(t) => out.push_str(&t),
            Span::Inline(m) => {
                out.push(math_ph(maths.len()));
                maths.push((m, 1.0));
            }
        }
    }
    out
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
    let text = |fam, px, label: Option<String>, indent, s: &str, before, after| {
        let mut maths = Vec::new();
        let s = with_placeholders(s, &mut maths);
        Item {
            fam,
            px,
            gray: INK,
            all_bold: false,
            label,
            indent,
            hang: false,
            runs: bold_runs(&s),
            before,
            after,
            rule: false,
            keep_next: false,
            maths,
            display: false,
        }
    };
    let mut prev_list = false;
    for b in blocks {
        let list = matches!(b, Block::Bullet(_) | Block::Numbered(..)) || (prev_list && matches!(b, Block::Math(_)));
        match b {
            Block::Heading(s) => {
                let mut it = text(Fam::Head, head, None, 0, s, gap * 2, gap / 2);
                it.all_bold = true;
                it.keep_next = true;
                items.push(it);
            }
            Block::Para(s) => items.push(text(Fam::Body, body, None, 0, s, 0, gap)),
            Block::Math(s) => {
                // fork: Ask — a display formula, under a list item indented as it
                items.push(Item {
                    fam: Fam::Body,
                    px: body,
                    gray: INK,
                    all_bold: false,
                    label: None,
                    indent: if prev_list { list_indent } else { 0 },
                    hang: false,
                    runs: vec![(math_ph(0).to_string(), false)],
                    before: gap / 2,
                    after: gap,
                    rule: false,
                    keep_next: false,
                    maths: vec![(s.clone(), 1.0)],
                    display: true,
                });
            }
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
                maths: Vec::new(),
                display: false,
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
        prev_list = list;
    }
    items
}

/// Formulas too wide for their item's line made to fit (fork: Ask): cut at top-level relations (else `+`/`-`) into
/// pieces, a space between them so the lines can break there, and a piece still too wide drawn smaller, down to
/// 70%; past that the page's clip cuts it. `width` is the column's.
fn fit_math(items: &mut [Item], width: i32) {
    for it in items.iter_mut().filter(|it| !it.maths.is_empty()) {
        let avail = (width - it.indent).max(1);
        let (fam, px, display) = (it.fam, it.px, it.display);
        let width_of = |src: &str| in_fam(fam, || math_layout(src, px * MATH_SIZE, display).width);
        let scale_for = |w: i32| if w > avail { (avail as f32 / w as f32).max(0.7) } else { 1.0 };
        let n = it.maths.len();
        for k in 0..n {
            let w = width_of(&it.maths[k].0);
            if w <= avail {
                continue;
            }
            let pieces = math_split_top(&it.maths[k].0);
            if pieces.len() < 2 {
                it.maths[k].1 = scale_for(w);
                continue;
            }
            let mut phs = Vec::new();
            for (j, piece) in pieces.iter().enumerate() {
                let scale = scale_for(width_of(piece));
                if j == 0 {
                    it.maths[k] = (piece.clone(), scale);
                    phs.push(math_ph(k));
                } else {
                    phs.push(math_ph(it.maths.len()));
                    it.maths.push((piece.clone(), scale));
                }
            }
            let joined: String = phs.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
            let ph = math_ph(k);
            for (run, _) in it.runs.iter_mut() {
                if run.contains(ph) {
                    *run = run.replacen(ph, &joined, 1);
                    break;
                }
            }
        }
    }
}

// ---- bidi, the small subset ----

/// The Naskh face is drawn at the item's text size times this (1: on the sample page it sits well beside
/// Literata and Atkinson at the same size).
const NASKH_SCALE: f32 = 1.0;

/// The bidi class of a character, as far as the typesetter distinguishes: Latin-font letters (L), Arabic-script
/// letters and marks (R), digits (D) and everything else (N: spaces, punctuation, the joiners and direction marks).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Bidi {
    L,
    R,
    D,
    N,
}

/// Characters the Naskh face draws: Arabic script, and the joiners and direction marks that go with it.
fn is_naskh(c: char) -> bool {
    is_arabic_script(c) || matches!(c, '\u{200C}'..='\u{200F}')
}

fn classify(c: char) -> Bidi {
    if is_naskh(c) {
        match c as u32 {
            // Arabic-Indic digits
            0x660..=0x669 | 0x6F0..=0x6F9 => Bidi::D,
            // joiners and direction marks, the Arabic comma and percent sign, the decimal and thousands separators,
            // the ornate parentheses (the Arabic semicolon and question mark are right-to-left letters in Unicode: AL)
            0x200C..=0x200F | 0x61C | 0x60C | 0x66A..=0x66C | 0xFD3E | 0xFD3F => Bidi::N,
            _ => Bidi::R,
        }
    } else if c.is_ascii_digit() {
        Bidi::D
    } else if c.is_alphanumeric() || ph_index(c).is_some() {
        Bidi::L
    } else {
        Bidi::N
    }
}

/// A closing guillemet, bracket or quotation mark (not the straight `"`, which opens quotes as well).
fn is_closer(c: char) -> bool {
    matches!(c, '\u{BB}' | ')' | ']' | '}' | '\u{203A}' | '\u{201D}')
}

/// A mark that stays inside a number between two digits (`3.14`, `1,000`, the Arabic decimal separator).
fn is_number_mark(c: char) -> bool {
    matches!(c, '.' | ',' | ':' | '/' | '\u{66B}' | '\u{66C}')
}

/// The paragraph reads right to left when most of its letters are Arabic script; with no letter, or as many
/// Latin letters, left to right. (Not UAX #9's first strong letter: an answer explains in English and often
/// opens a sentence with a quoted Pashto word, which must not turn the English around.)
fn paragraph_is_rtl(text: &[char]) -> bool {
    let (mut l, mut r) = (0usize, 0usize);
    for &c in text {
        match classify(c) {
            Bidi::L => l += 1,
            Bidi::R => r += 1,
            _ => {}
        }
    }
    r > l
}

/// The embedding level of each character of one paragraph (`rtl`: its direction). A small subset of UAX #9:
/// Arabic-script letters are at level 1; Latin letters at 0, or 2 in a right-to-left paragraph; digits after
/// an Arabic letter stay left to right at level 2 (after a Latin letter, or in a left-to-right paragraph, they
/// are Latin letters); a run of neutrals (spaces, punctuation) between two characters of one direction takes
/// it, any other takes the paragraph's, except that in a left-to-right paragraph the punctuation after an
/// Arabic letter and before a closing guillemet or bracket in the same run belongs to the quoted Arabic
/// (`«... دی.»`: the full stop ends the Pashto sentence, at its left). No explicit embeddings, overrides or
/// isolates. Never panics.
fn resolve_levels(text: &[char], rtl: bool) -> Vec<u8> {
    let n = text.len();
    let mut cls: Vec<Bidi> = text.iter().map(|&c| classify(c)).collect();
    let mut last = None;
    for b in cls.iter_mut() {
        match *b {
            Bidi::L | Bidi::R => last = Some(*b),
            Bidi::D => {
                if !rtl || last == Some(Bidi::L) {
                    *b = Bidi::L;
                }
            }
            Bidi::N => {}
        }
    }
    for i in 1..n.saturating_sub(1) {
        if cls[i] == Bidi::N && is_number_mark(text[i]) && cls[i - 1] == Bidi::D && cls[i + 1] == Bidi::D {
            cls[i] = Bidi::D;
        }
    }
    let left_to_right_level = if rtl { 2 } else { 0 };
    // (a neutral takes the direction of its neighbours, digits counting as right to left)
    let reads_rtl = |b: Bidi| matches!(b, Bidi::R | Bidi::D);
    let mut levels = vec![0u8; n];
    let mut i = 0;
    while i < n {
        match cls[i] {
            Bidi::R => levels[i] = 1,
            Bidi::D => levels[i] = 2,
            Bidi::L => levels[i] = left_to_right_level,
            Bidi::N => {
                let mut j = i;
                while j < n && cls[j] == Bidi::N {
                    j += 1;
                }
                let before = if i == 0 { rtl } else { reads_rtl(cls[i - 1]) };
                let after = if j == n { rtl } else { reads_rtl(cls[j]) };
                let level = if before == after && before { 1 } else if before == after { left_to_right_level } else if rtl { 1 } else { 0 };
                levels[i..j].fill(level);
                if !rtl && i > 0 && cls[i - 1] == Bidi::R && level == 0 {
                    if let Some(k) = (i..j).find(|&k| is_closer(text[k])) {
                        levels[i..k].fill(1);
                    }
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    levels
}

/// The order, left to right, in which a line's atoms are drawn: UAX #9's rule L2, on whole atoms (each
/// atom is drawn in its own direction, so only the sequence needs reversing).
fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let (Some(&top), Some(low)) = (levels.iter().max(), levels.iter().copied().filter(|l| l % 2 == 1).min()) else {
        return order;
    };
    for level in (low..=top).rev() {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] < level {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < order.len() && levels[order[j]] >= level {
                j += 1;
            }
            order[i..j].reverse();
            i = j;
        }
    }
    order
}

/// The brackets that face the other way in a right-to-left run.
fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '\u{AB}' => '\u{BB}',
        '\u{BB}' => '\u{AB}',
        '\u{2039}' => '\u{203A}',
        '\u{203A}' => '\u{2039}',
        other => other,
    }
}

/// Latin-face text as drawn at `level`: as written at an even level; reversed, brackets mirrored, at an odd one
/// (only punctuation is ever at an odd level in a Latin atom).
fn latin_visual(text: &str, level: u8) -> String {
    if level.is_multiple_of(2) {
        text.to_string()
    } else {
        text.chars().rev().map(mirror).collect()
    }
}

fn naskh_px(px: f32) -> f32 {
    px * NASKH_SCALE
}

/// Naskh-face text shaped for drawing at `level`: as it reads at an odd level; at an even one (a number, an Arabic
/// punctuation mark in English text) its characters are reversed first so the shaped run, always right to left,
/// comes out in reading order from the left.
fn naskh_run(text: &str, level: u8, px: f32) -> ShapedRun {
    if level % 2 == 1 {
        shape_rtl(text, naskh_px(px))
    } else {
        shape_rtl(&text.chars().rev().collect::<String>(), naskh_px(px))
    }
}

impl Atom {
    /// An atom of `text`, measured in the face in force (call inside `in_fam`).
    fn new(text: &str, bold: bool, kind: Kind, level: u8, px: f32) -> Atom {
        let (width, run) = match kind {
            // (a formula is made by `Atom::formula`; one made here is its words)
            Kind::Latin | Kind::Math => (font_measure(face(bold), px, &latin_visual(text, level)), None),
            Kind::Space => (font_measure(face(bold), px, " "), None),
            Kind::Naskh => {
                let run = naskh_run(text, level, px);
                (run.width, Some(run))
            }
        };
        Atom { text: text.to_string(), bold, kind, level, width, run, math: None }
    }

    /// A formula's atom: `src` laid out at `px` times `scale`, display or inline. fork: Ask
    fn formula(src: &str, scale: f32, display: bool, level: u8, px: f32) -> Atom {
        let b = math_layout(src, px * scale * MATH_SIZE, display);
        Atom { text: math_plain(src), bold: false, kind: Kind::Math, level, width: b.width, run: None, math: Some(Rc::new(b)) }
    }

    fn space(bold: bool, level: u8, px: f32) -> Atom {
        Atom { text: " ".into(), ..Atom::new(" ", bold, Kind::Space, level, px) }
    }
}

/// The atoms of one piece of text (`levels`: one per character of it): maximal runs of one face and level, and each
/// formula placeholder an atom of its own (`maths`: the item's formulas; `display`: the item is a display formula).
fn atoms_of(text: &str, bold: bool, levels: &[u8], px: f32, maths: &[(String, f32)], display: bool) -> Vec<Atom> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut key: Option<(Kind, u8)> = None;
    for ((at, c), &level) in text.char_indices().zip(levels) {
        if let Some((src, scale)) = ph_index(c).and_then(|k| maths.get(k)) {
            // fork: Ask — a formula
            if let Some((kind, lv)) = key.take() {
                out.push(Atom::new(&text[start..at], bold, kind, lv, px));
            }
            out.push(Atom::formula(src, *scale, display, level, px));
            start = at + c.len_utf8();
            continue;
        }
        let k = (if is_naskh(c) { Kind::Naskh } else { Kind::Latin }, level);
        if key != Some(k) {
            if let Some((kind, lv)) = key {
                out.push(Atom::new(&text[start..at], bold, kind, lv, px));
            }
            start = at;
            key = Some(k);
        }
    }
    if let Some((kind, lv)) = key {
        out.push(Atom::new(&text[start..], bold, kind, lv, px));
    }
    out
}

/// `a` cut after its widest prefix (whole characters, at least one) that fits `max` px: the prefix, and what is
/// left (None when nothing is).
fn split_atom(a: Atom, px: f32, max: i32) -> (Atom, Option<Atom>) {
    let ends: Vec<usize> = a.text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
    let make = |end: usize| Atom::new(&a.text[..end], a.bold, a.kind, a.level, px);
    let (mut lo, mut hi) = (1usize, ends.len());
    // the largest k in lo..=hi whose prefix fits, or lo when even one does not
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if make(ends[mid - 1]).width <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let end = ends[lo - 1];
    let head = make(end);
    let tail = (end < a.text.len()).then(|| Atom::new(&a.text[end..], a.bold, a.kind, a.level, px));
    (head, tail)
}

/// Greedy wrap of one item into lines no wider than `width`, on logical order.
fn wrap_item(ix: usize, it: &Item, width: i32) -> Vec<Line> {
    if it.rule {
        return vec![Line { item: ix, first: true, atoms: Vec::new(), rtl: false, pitch: pitch(it) }];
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
    // the paragraph's text, a space between clusters, and the direction level of each of its characters
    let mut flat: Vec<char> = Vec::new();
    for (k, cl) in clusters.iter().enumerate() {
        if k > 0 {
            flat.push(' ');
        }
        for (w, _) in cl {
            flat.extend(w.chars());
        }
    }
    let rtl = paragraph_is_rtl(&flat);
    let levels = resolve_levels(&flat, rtl);
    in_fam(it.fam, || {
        // each cluster as atoms, and the level of the space before it
        let mut at = 0;
        let mut spaced: Vec<(u8, Vec<Atom>)> = Vec::new();
        for (k, cl) in clusters.iter().enumerate() {
            let space_level = if k > 0 {
                at += 1;
                levels[at - 1]
            } else {
                0
            };
            let mut atoms = Vec::new();
            for (w, b) in cl {
                let n = w.chars().count();
                atoms.extend(atoms_of(w, *b, &levels[at..at + n], it.px, &it.maths, it.display));
                at += n;
            }
            spaced.push((space_level, atoms));
        }
        let avail = |first: bool| width - if first && it.hang { 0 } else { it.indent };
        let mut lines: Vec<Line> = Vec::new();
        let mut cur: Vec<Atom> = Vec::new();
        let mut used = 0i32;
        let mut first = true;
        macro_rules! flush {
            () => {{
                lines.push(Line { item: ix, first, atoms: std::mem::take(&mut cur), rtl, pitch: 0 });
                first = false;
                used = 0;
            }};
        }
        for (space_level, atoms) in spaced {
            let Some(head) = atoms.first() else { continue };
            let total: i32 = atoms.iter().map(|a| a.width).sum();
            let gap = Atom::space(head.bold, space_level, it.px);
            // fits after what is on the line (a space between), or alone on a fresh one
            let lead = if cur.is_empty() { 0 } else { gap.width };
            if used + lead + total > avail(first) && !cur.is_empty() {
                flush!();
            }
            let lead = if cur.is_empty() { 0 } else { gap.width };
            if used + lead + total <= avail(first) {
                if lead > 0 {
                    cur.push(gap);
                }
                cur.extend(atoms);
                used += lead + total;
                continue;
            }
            // alone on a line and still too wide: break its atoms where they stop fitting
            for a in atoms {
                let mut rest = a;
                loop {
                    // (a formula is never cut between letters: fit_math made it fit, or the clip cuts it)
                    if used + rest.width <= avail(first) || (rest.kind == Kind::Math && cur.is_empty()) {
                        used += rest.width;
                        cur.push(rest);
                        break;
                    }
                    if !cur.is_empty() {
                        flush!();
                        continue;
                    }
                    let (head, tail) = split_atom(rest, it.px, avail(first));
                    cur.push(head);
                    flush!();
                    match tail {
                        Some(t) => rest = t,
                        None => break,
                    }
                }
            }
        }
        if !cur.is_empty() || lines.is_empty() {
            lines.push(Line { item: ix, first, atoms: cur, rtl, pitch: 0 });
        }
        for l in lines.iter_mut() {
            l.pitch = line_pitch(it, &l.atoms);
        }
        lines
    })
}

/// A line's pitch: the item's, or, for a line with Arabic script, at least the Naskh face's own line box (its
/// ascent and descent at the size it is drawn at), which is taller than Latin text's.
fn line_pitch(it: &Item, atoms: &[Atom]) -> i32 {
    let p = if atoms.iter().any(|a| a.kind == Kind::Naskh) {
        let (asc, desc) = line_metrics(naskh_px(it.px));
        pitch(it).max(asc + desc)
    } else {
        pitch(it)
    };
    // fork: Ask — a formula taller than the text: the line grows by what it reaches past the text's ascent and descent
    let (ma, md) = math_extent(atoms);
    if ma == 0 && md == 0 {
        return p;
    }
    let (fa, fd) = (font_ascent(face(it.all_bold), it.px), font_descent(face(it.all_bold), it.px));
    let gap = if it.display { (it.px * 0.3) as i32 } else { 0 };
    p + (ma - fa).max(0) + (md - fd).max(0) + gap
}

/// The tallest formula's ascent and deepest depth on a line ((0, 0) with none). fork: Ask
fn math_extent(atoms: &[Atom]) -> (i32, i32) {
    atoms.iter().filter_map(|a| a.math.as_ref()).fold((0, 0), |(a, d), b| (a.max(b.ascent), d.max(b.depth)))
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
        let h = if it.rule { rule_h } else { l.pitch };
        let at_top = y == top;
        // the item's space before it, kept off the top of a page
        let before = if l.first && !at_top { it.before } else { 0 };
        // a heading keeps company with the line under it
        let mut need = before + h;
        if it.keep_next && l.first {
            let run = lines[i..].iter().take_while(|x| x.item == l.item).count();
            let rest_h: i32 = lines[i + 1..i + run].iter().map(|x| x.pitch).sum();
            let next_h = lines.get(i + run).map_or(0, |n| n.pitch);
            need += rest_h + next_h;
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

fn draw_page(items: &[Item], lines: &[Line], placed: &[Placed], g: &Geom, n: usize, total: usize, footer: &dyn Fn(usize, usize) -> String) -> Vec<u8> {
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
            // the column's edge on the paragraph's starting side, and the indent from it
            let inset = if l.first && it.hang { 0 } else { it.indent };
            let (mut asc, mut desc) = (font_ascent(face(it.all_bold), it.px), font_descent(face(it.all_bold), it.px));
            if l.atoms.iter().any(|a| a.kind == Kind::Naskh) {
                let (a, d) = line_metrics(naskh_px(it.px));
                asc = asc.max(a);
                desc = desc.max(d);
            }
            let (ma, md) = math_extent(&l.atoms); // fork: Ask
            asc = asc.max(ma);
            desc = desc.max(md);
            let base = p.y + (l.pitch - (asc + desc)) / 2 + asc;
            if let (true, Some(lab)) = (l.first, &it.label) {
                let lab_x = if l.rtl { g.margin + g.inner_w - font_measure(face(it.all_bold), it.px, lab) } else { g.margin };
                font_draw(&mut c, face(it.all_bold), it.px, lab_x, base, lab, it.gray);
            }
            let levels: Vec<u8> = l.atoms.iter().map(|a| a.level).collect();
            let total: i32 = l.atoms.iter().map(|a| a.width).sum();
            let mut x = if l.rtl { g.margin + g.inner_w - inset - total } else { g.margin + inset };
            if it.display {
                // fork: Ask — a display formula's lines are centred in what the indent leaves
                x = g.margin + inset + (g.inner_w - inset - total).max(0) / 2;
            }
            for &k in &visual_order(&levels) {
                let a = &l.atoms[k];
                match (a.kind, &a.run) {
                    (Kind::Latin, _) => {
                        font_draw(&mut c, face(a.bold), it.px, x, base, &latin_visual(&a.text, a.level), it.gray);
                    }
                    (Kind::Naskh, Some(run)) => draw_run(&mut c, run, naskh_px(it.px), x, base, it.gray),
                    (Kind::Math, _) => {
                        if let Some(b) = &a.math {
                            math_draw(&mut c, b, x, base, it.gray);
                        }
                    }
                    _ => {}
                }
                x += a.width;
            }
        });
    }
    // the footer, centred in the column under the text
    in_fam(Fam::Head, || {
        let label = footer(n, total);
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
    typeset_pages_with(blocks, w, h, dpi, &|n, total| {
        // TRANSLATORS: footer of a typeset answer page, centred at 37 px in a 1500 px line: the page
        // number and the page count (the first %d is the page, the second the count), e.g. "Answers · 2/3".
        cformat!(tr("Answers · %d/%d"), n as i32, total as i32)
    })
}

/// `typeset_pages` with the footer's words given: `footer(page, pages)` (the book digest's pages have their own). // fork: Digest
pub fn typeset_pages_with(blocks: &[Block], w: i32, h: i32, dpi: f32, footer: &dyn Fn(usize, usize) -> String) -> Vec<Vec<u8>> {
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
    let mut items = items_of(blocks, dpi);
    fit_math(&mut items, g.inner_w); // fork: Ask
    let mut lines: Vec<Line> = Vec::new();
    for (ix, it) in items.iter().enumerate() {
        lines.extend(wrap_item(ix, it, g.inner_w));
    }
    let pages = paginate(&items, &lines, &g);
    let total = pages.len();
    let out = pages.iter().enumerate().map(|(i, p)| draw_page(&items, &lines, p, &g, i + 1, total, footer)).collect();
    font_set_gothic(was_gothic);
    out
}

/// The text of each wrapped line, as laid out for a page `w` px wide (a space only where one is drawn), in
/// logical order (the order it reads in, not the order it is drawn in): for tests of the line breaking.
pub fn layout_text(blocks: &[Block], w: i32, dpi: f32) -> Vec<String> {
    font_init();
    let was_gothic = font_gothic();
    font_set_gothic(false);
    let margin = (mm_to_px(MARGIN_MM, dpi) as i32).min(w / 3);
    let mut items = items_of(blocks, dpi);
    fit_math(&mut items, w - 2 * margin); // fork: Ask
    let mut out = Vec::new();
    for (ix, it) in items.iter().enumerate() {
        for l in wrap_item(ix, it, w - 2 * margin) {
            let t: String = l.atoms.iter().map(|a| a.text.as_str()).collect();
            out.push(t);
        }
    }
    font_set_gothic(was_gothic);
    out
}

/// The pitch of each wrapped line, as `layout_text` lays them out: for tests of the line heights. fork: Ask
pub fn layout_pitches(blocks: &[Block], w: i32, dpi: f32) -> Vec<i32> {
    font_init();
    let was_gothic = font_gothic();
    font_set_gothic(false);
    let margin = (mm_to_px(MARGIN_MM, dpi) as i32).min(w / 3);
    let mut items = items_of(blocks, dpi);
    fit_math(&mut items, w - 2 * margin);
    let mut out = Vec::new();
    for (ix, it) in items.iter().enumerate() {
        out.extend(wrap_item(ix, it, w - 2 * margin).iter().map(|l| l.pitch));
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
    /// the notebook's prompt boxes (`prompts/<nb_id>.ini`): filled by `answers_load`, never written by `answers_save`
    pub prompts: crate::ai_prompts::NotebookPrompts, // fork: Ask
    /// The answer pages that go on an answer of the page before them (the 2nd, 3rd .. page of a long answer):
    /// `[continuations]` in the file, written by `ai_apply_pending` as it chains an insert on the one before.
    /// `followup_anchor` skips these and nothing else. // fork: Ask
    pub continuations: HashSet<u32>,
    /// True for a state loaded from a file that has no `[continuations]` section (written before it existed):
    /// `followup_anchor` then guesses the continuation pages (`guess_continuations`). `ai_apply_pending` turns
    /// the guess into a recorded set the first time it changes such a state. // fork: Ask
    pub legacy_continuations: bool,
    /// The pages the book digest made (`[digest]` in the file): page id -> `recap`, `outline` or `split`. They are
    /// no answers (no follow-up goes on them, no badge leads to them), so they are not in `answer_pages`, but
    /// every place that skips an answer page as the reader's own (Ask's context, new marks, chapter planning)
    /// skips these too. Their pictures are also in `pictures`. // fork: Digest
    pub digest_pages: HashMap<u32, String>,
    /// The first page of the answer section at the end of the notebook, once one was stored (`section_start=` in
    /// the file): where new answers stack up after, and the page before it is the last notes page. A stored page
    /// that is gone or no answer page is ignored (`answers_boundary` works it out again). // fork: Ask
    pub section_start: Option<u32>,
}

impl Default for NotebookAnswers {
    fn default() -> Self {
        NotebookAnswers { fingerprints: HashMap::new(), items: Vec::new(), answer_pages: HashMap::new(), next_n: 1, stats: HashMap::new(), pictures: HashSet::new(), prompts: crate::ai_prompts::NotebookPrompts { next_id: 1, boxes: Vec::new() }, continuations: HashSet::new(), legacy_continuations: false, digest_pages: HashMap::new(), section_start: None }
    }
}

/// The pages Ask and its neighbours made, which are no notes: the answer pages, the digest's pages and the Coach
/// feedback pages (`feedback`, from the feedback store). fork: Ask
pub fn generated_pages(a: &NotebookAnswers, feedback: &HashSet<u32>) -> HashSet<u32> {
    a.answer_pages.keys().chain(a.digest_pages.keys()).chain(feedback.iter()).copied().collect()
}

/// Where the answer section starts in `page_ids`: the stored `section_start` while that page is there, is a
/// generated page and has a page before it; else the first page of the run of generated pages the notebook ends
/// with, when a page comes before that run; else None (no section: the last page is a notes page, or every page
/// is generated). fork: Ask
pub fn answers_boundary(a: &NotebookAnswers, page_ids: &[u32], generated: &HashSet<u32>) -> Option<u32> {
    if let Some(id) = a.section_start {
        if page_ids.iter().position(|&p| p == id).is_some_and(|i| i > 0) && generated.contains(&id) {
            return Some(id);
        }
    }
    let notes = page_ids.iter().rposition(|p| !generated.contains(p))?;
    page_ids.get(notes + 1).copied()
}

/// Stores `boundary` as the answer section's start in `nb_id`'s state (`page_ids`: the notebook's pages now). fork: Ask
/// An old state's guessed continuation pages are written down with it (as `ai_apply_pending` does), so saving never
/// drops them. 0 on success, -1 on a failed write.
pub fn answers_set_section(ai_dir: &Path, nb_id: &str, page_ids: &[u32], boundary: u32) -> i32 {
    let mut st = answers_load(ai_dir, nb_id);
    if st.legacy_continuations {
        st.continuations = guess_continuations(&st, page_ids);
        st.legacy_continuations = false;
    }
    st.section_start = Some(boundary);
    answers_save(ai_dir, nb_id, &st)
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
/// in the order given. Pages without ink are never candidates. An answer page is one like any other: ink on
/// it is a follow-up question about the answer (an answer page nobody wrote on has no ink and no candidate).
pub fn pages_with_new_marks(a: &NotebookAnswers, pages: &[(u32, u64)]) -> Vec<u32> {
    pages.iter().filter(|(id, fp)| *fp != EMPTY_INK_FINGERPRINT && a.fingerprints.get(id) != Some(fp)).map(|(id, _)| *id).collect()
}

/// The longest chain `answer_chain` walks.
const ANSWER_CHAIN_STEPS: usize = 16;

/// The pages `page_id` answers, nearest first, the book page last: for an answer page of an answer page,
/// `[the page it answers, the page that answers, .., the book page]`. Empty for a page that is no answer page
/// (a book page). Stops at a page already seen (a damaged state that loops) or after 16 steps. A page that
/// answers page 0 (a brief put before the document) answers no page.
pub fn answer_chain(a: &NotebookAnswers, page_id: u32) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut cur = page_id;
    while chain.len() < ANSWER_CHAIN_STEPS {
        let Some(&of) = a.answer_pages.get(&cur) else { break };
        if of == 0 || of == page_id || chain.contains(&of) {
            break;
        }
        chain.push(of);
        cur = of;
    }
    chain
}

/// Where the answer to a question marked on `marked` goes: after the last page of the answer that `marked`
/// belongs to. A long answer is several pages, the first holding the marks' badges and the others (a
/// continuation page) going on with it, so a follow-up on the first is put after them, not between them.
/// Walks forward from `marked` over the pages in `a.continuations` that answer the same page as `marked`
/// (a state with no such record, `legacy_continuations`, guesses them: `guess_continuations`). Any other next
/// page ends the walk: a Page-output answer (a brief, a quiz) has no mark either, but is an answer of its own.
/// `marked` itself for a page that is no answer page or is not in `page_ids`.
pub fn followup_anchor(a: &NotebookAnswers, page_ids: &[u32], marked: u32) -> u32 {
    let (Some(&of), Some(mut i)) = (a.answer_pages.get(&marked), page_ids.iter().position(|&p| p == marked)) else { return marked };
    let guessed = if a.legacy_continuations { guess_continuations(a, page_ids) } else { HashSet::new() };
    let conts = if a.legacy_continuations { &guessed } else { &a.continuations };
    while let Some(&next) = page_ids.get(i + 1) {
        if a.answer_pages.get(&next) != Some(&of) || !conts.contains(&next) {
            break;
        }
        i += 1;
    }
    page_ids[i]
}

/// The continuation pages of a state written before they were recorded: a page right after an answer page of
/// the same answered page, with no `MarkItem` of its own.
pub fn guess_continuations(a: &NotebookAnswers, page_ids: &[u32]) -> HashSet<u32> {
    let mut out = HashSet::new();
    for w in page_ids.windows(2) {
        let (prev, next) = (w[0], w[1]);
        let of = a.answer_pages.get(&next);
        if of.is_some() && (a.answer_pages.get(&prev) == of) && !a.items.iter().any(|it| it.answer_page_id == next) {
            out.insert(next);
        }
    }
    out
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
    let prompts = crate::ai_prompts::prompts_load(ai_dir, nb_id); // fork: Ask (on every path: a box can exist before any answer)
    let mut a = match answers_path(ai_dir, nb_id) {
        Some(path) => answers_load_file(&path),
        None => NotebookAnswers::default(),
    };
    a.prompts = prompts;
    a
}

/// Reads an answer state from `path` (no prompts: they are `answers_load`'s). A missing or unreadable file is
/// the empty state; a damaged line is skipped. `next_n` is never left at or below a number already used.
/// fork: Coach (the feedback store keeps one such file per feedback file)
pub fn answers_load_file(path: &Path) -> NotebookAnswers {
    let mut a = NotebookAnswers::default();
    let Some(bytes) = crate::util::read_file_max(&path.to_string_lossy(), ANSWERS_FILE_MAX) else { return a };
    let text = String::from_utf8_lossy(&bytes);
    let mut next_n = 1u32;
    let mut section = "";
    let mut seen_continuations = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            seen_continuations |= name == "continuations";
            section = match name {
                "fingerprints" | "items" | "answer_pages" | "stats" | "pictures" | "continuations" | "digest" => name,
                _ => "",
            };
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match section {
            "" if k == "next_n" => next_n = v.parse().unwrap_or(1),
            "" if k == "section_start" => a.section_start = v.parse().ok(), // fork: Ask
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
            "continuations" => {
                if let Ok(id) = k.parse::<u32>() {
                    a.continuations.insert(id);
                }
            }
            "answer_pages" => {
                if let (Ok(id), Ok(of)) = (k.parse::<u32>(), v.parse::<u32>()) {
                    a.answer_pages.insert(id, of);
                }
            }
            "digest" => {
                if let (Ok(id), true) = (k.parse::<u32>(), matches!(v, "recap" | "outline" | "split")) {
                    a.digest_pages.insert(id, v.to_string());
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
    a.legacy_continuations = !seen_continuations;
    let used = a.items.iter().map(|it| it.n).max().unwrap_or(0);
    a.next_n = next_n.max(used.saturating_add(1)).max(1);
    a
}

/// Writes a notebook's answer state (the `answers/` dir is made if missing), atomically. 0 on success, -1
/// on a bad id or a failed write.
pub fn answers_save(ai_dir: &Path, nb_id: &str, a: &NotebookAnswers) -> i32 {
    let Some(path) = answers_path(ai_dir, nb_id) else { return -1 };
    answers_save_file(&path, a)
}

/// Writes an answer state to `path` (its dir is made if missing), atomically. 0 on success, -1 on a failed
/// write. fork: Coach
pub fn answers_save_file(path: &Path, a: &NotebookAnswers) -> i32 {
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return -1;
        }
    }
    let mut out = format!("next_n={}\n", a.next_n);
    if let Some(id) = a.section_start {
        out.push_str(&format!("section_start={id}\n")); // fork: Ask
    }
    out.push_str("\n[fingerprints]\n");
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
    out.push_str("\n[continuations]\n");
    let mut conts: Vec<&u32> = a.continuations.iter().collect();
    conts.sort();
    for id in conts {
        out.push_str(&format!("{id}=1\n"));
    }
    out.push_str("\n[digest]\n"); // fork: Digest
    let mut dps: Vec<(&u32, &String)> = a.digest_pages.iter().collect();
    dps.sort();
    for (id, tag) in dps {
        out.push_str(&format!("{id}={tag}\n"));
    }
    crate::util::write_file_atomic(&path.to_string_lossy(), out.as_bytes())
}

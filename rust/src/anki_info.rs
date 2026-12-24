//! Anki review (fork): a note's info fields assembled into one HTML document for the Info sheet.
//!
//! `CardView.info` carries the note's non-card reference fields (name, HTML) — for example a long
//! "Background Info" or "Grammar" field. This module turns them into a single HTML document
//! ([`info_html`]) with Wikipedia-style footnote marks stripped ([`strip_footnote_marks`]) and picks
//! the sheet's title ([`info_title`]), ready for [`crate::anki_card::card_layout`] and
//! [`crate::anki_card::card_page`].

use crate::i18n::tr;

/// Whether `s` (trimmed) is one or more `[digits]` groups (`[1]`, `[12][13]`; `[ 3 ]` is not).
fn is_footnote_text(s: &str) -> bool {
    let mut rest = s.trim();
    if rest.is_empty() {
        return false;
    }
    while let Some(after_open) = rest.strip_prefix('[') {
        let digits = after_open.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return false;
        }
        let Some(after_close) = after_open[digits..].strip_prefix(']') else {
            return false;
        };
        rest = after_close;
    }
    rest.is_empty()
}

/// Byte index of the closing `>` of the tag starting at `i` (outside quotes), when what follows `<`
/// can start a tag.
fn tag_end(b: &[u8], i: usize) -> Option<usize> {
    let c = *b.get(i + 1)?;
    if !(c.is_ascii_alphabetic() || c == b'/' || c == b'_') {
        return None;
    }
    let mut q = 0u8;
    for (j, &c) in b.iter().enumerate().skip(i + 1) {
        match (q, c) {
            (0, b'"' | b'\'') => q = c,
            (0, b'>') => return Some(j),
            (0, b'<') => return None,
            (q0, c) if q0 == c => q = 0,
            _ => {}
        }
    }
    None
}

/// Removes each `<sup …>…</sup>` whose text (tags removed, trimmed) is one or more `[digits]` groups
/// (`[1]`, `[12][13]`; `[ 3 ]` is not); other `<sup>` elements are kept.
pub fn strip_footnote_marks(html: &str) -> String {
    struct SupFrame {
        out_start: usize,
        text_start: usize,
    }
    let b = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut text_buf = String::new();
    let mut stack: Vec<SupFrame> = Vec::new();
    let mut pos = 0;

    while pos < b.len() {
        if b[pos] != b'<' {
            let next = b[pos..].iter().position(|&c| c == b'<').map(|d| pos + d).unwrap_or(b.len());
            let chunk = &html[pos..next];
            out.push_str(chunk);
            if !stack.is_empty() {
                text_buf.push_str(chunk);
            }
            pos = next;
            continue;
        }
        if html[pos..].starts_with("<!--") {
            let end = html[pos + 4..].find("-->").map(|d| pos + 4 + d + 3).unwrap_or(b.len());
            out.push_str(&html[pos..end]);
            pos = end;
            continue;
        }
        let Some(gt) = tag_end(b, pos) else {
            out.push('<');
            if !stack.is_empty() {
                text_buf.push('<');
            }
            pos += 1;
            continue;
        };
        let end = gt + 1;
        let inner = &html[pos + 1..gt];
        if let Some(after_slash) = inner.strip_prefix('/') {
            if after_slash.trim().eq_ignore_ascii_case("sup") {
                if let Some(frame) = stack.pop() {
                    if is_footnote_text(&text_buf[frame.text_start..]) {
                        out.truncate(frame.out_start);
                        text_buf.truncate(frame.text_start);
                    } else {
                        out.push_str(&html[pos..end]);
                        if stack.is_empty() {
                            text_buf.clear();
                        }
                    }
                    pos = end;
                    continue;
                }
            }
        } else if inner.as_bytes().get(..3).is_some_and(|t| t.eq_ignore_ascii_case(b"sup")) {
            let rest = &inner[3..];
            let boundary = rest.as_bytes().first().copied();
            if boundary.is_none() || boundary == Some(b'/') || boundary.is_some_and(|c| c.is_ascii_whitespace()) {
                if !rest.trim_end().ends_with('/') {
                    stack.push(SupFrame { out_start: out.len(), text_start: text_buf.len() });
                }
                out.push_str(&html[pos..end]);
                pos = end;
                continue;
            }
        }
        out.push_str(&html[pos..end]);
        pos = end;
    }

    out
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Assembles a note's info fields into one HTML document, with footnote marks stripped:
/// one field has no heading; several get an `<h2>{escaped name}</h2>` before each field's HTML.
pub fn info_html(fields: &[(String, String)]) -> String {
    match fields {
        [] => String::new(),
        [(_, html)] => strip_footnote_marks(html),
        many => {
            let mut out = String::new();
            for (name, html) in many {
                out.push_str("<h2>");
                out.push_str(&escape_html(name));
                out.push_str("</h2>");
                out.push_str(&strip_footnote_marks(html));
            }
            out
        }
    }
}

/// The Info sheet's title: the field's name when there is one field, otherwise `"Card info"`.
pub fn info_title(fields: &[(String, String)]) -> String {
    match fields {
        [(name, _)] if !name.trim().is_empty() => name.clone(),
        _ => {
            // TRANSLATORS: the title of the Anki card info sheet (a heading, about 900 px at 54 px),
            // shown when a note has several info fields or none.
            tr("Card info").to_string()
        }
    }
}

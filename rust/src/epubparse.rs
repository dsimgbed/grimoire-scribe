//! EPUB import: the book's structure, read in the sandboxed worker (fork: EPUB import).
//!
//! container.xml names the package (OPF); its manifest and spine give the chapters in reading order, the
//! EPUB 3 nav document or the EPUB 2 NCX gives the table of contents, and each chapter's XHTML becomes a
//! list of blocks (headings, paragraphs, list items, quotes, preformatted text, rules, images, table rows)
//! made of styled spans. XML is read by a small tokenizer here (smaller than an XML crate, and an EPUB
//! needs no DTDs, namespaces beyond their local names, or validation). CSS is read only for what the
//! layout uses: font-weight, font-style, text-align and display:none, from simple selectors (`tag`,
//! `.class`, `tag.class`) and style attributes. A book whose encryption.xml names anything but font
//! obfuscation is DRM'd and refused.

use crate::epubzip::{Zip, ZipErr};
use std::collections::HashMap;

/// Elements deeper than this are read as if they were their parent's text (a hostile file's nesting).
pub const MAX_DEPTH: usize = 200;
pub const MAX_SPINE: usize = 3000;
pub const MAX_BLOCKS: usize = 400_000;
/// CSS rules one chapter keeps, from all its sheets and <style> elements together.
pub const CSS_RULES_MAX: usize = 20_000;

#[derive(Debug, PartialEq, Eq)]
pub enum EpubErr {
    Zip(ZipErr),
    /// no container.xml, no package, or an empty spine
    NotEpub,
    /// encrypted content (DRM)
    Drm,
    TooBig,
}

impl From<ZipErr> for EpubErr {
    fn from(e: ZipErr) -> Self {
        match e {
            ZipErr::TooBig | ZipErr::TooManyEntries => EpubErr::TooBig,
            e => EpubErr::Zip(e),
        }
    }
}

// ---- the XML tokenizer ----

#[derive(Debug, PartialEq, Eq)]
pub enum Tok {
    /// a start tag: local name lowercased, attributes (local names lowercased, values unescaped), self-closing
    Start(String, Vec<(String, String)>, bool),
    End(String),
    Text(String),
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let v = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(v).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "shy" => '\u{ad}',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "bull" => '•',
        "middot" => '·',
        "times" => '×',
        "deg" => '°',
        "eacute" => 'é',
        "egrave" => 'è',
        "agrave" => 'à',
        "uuml" => 'ü',
        "ouml" => 'ö',
        "auml" => 'ä',
        "szlig" => 'ß',
        "ccedil" => 'ç',
        "zwnj" => '\u{200c}',
        "zwj" => '\u{200d}',
        _ => return None,
    })
}

/// Text with its entities replaced (an unknown entity stays as written).
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // (the `;` is looked for within the next 12 bytes only: a text of many `&` stays linear)
        let semi = rest.as_bytes()[1..rest.len().min(13)].iter().position(|&c| c == b';');
        match semi.filter(|&j| j <= 10).and_then(|j| entity(&rest[1..1 + j]).map(|c| (c, j))) {
            Some((c, j)) => {
                out.push(c);
                rest = &rest[j + 2..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Splits XML into tokens. Comments, processing instructions and the doctype are dropped; CDATA is text.
/// Malformed input never fails: what cannot be a tag is text.
pub fn tokenize(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    let mut text_from = 0;
    let flush = |out: &mut Vec<Tok>, from: usize, to: usize| {
        if to > from {
            out.push(Tok::Text(unescape(&s[from..to])));
        }
    };
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let r = &s[i..];
        let skip_to = |pat: &str, from: usize| r[from..].find(pat).map(|j| i + from + j + pat.len()).unwrap_or(b.len());
        if r.starts_with("<!--") {
            flush(&mut out, text_from, i);
            i = skip_to("-->", 4);
            text_from = i;
        } else if let Some(body) = r.strip_prefix("<![CDATA[") {
            flush(&mut out, text_from, i);
            let end = body.find("]]>").map(|j| i + 9 + j).unwrap_or(b.len());
            out.push(Tok::Text(s[i + 9..end].to_string()));
            i = (end + 3).min(b.len());
            text_from = i;
        } else if r.starts_with("<?") || r.starts_with("<!") {
            flush(&mut out, text_from, i);
            i = skip_to(">", 2);
            text_from = i;
        } else if let Some(end) = tag_end(b, i) {
            flush(&mut out, text_from, i);
            let inner = &s[i + 1..end];
            if let Some(n) = inner.strip_prefix('/') {
                out.push(Tok::End(local(n.trim())));
            } else {
                let self_closing = inner.ends_with('/');
                let inner = inner.trim_end_matches('/');
                let name_end = inner.find(|c: char| c.is_ascii_whitespace()).unwrap_or(inner.len());
                let name = local(&inner[..name_end]);
                if !name.is_empty() {
                    out.push(Tok::Start(name, attrs(&inner[name_end..]), self_closing));
                }
            }
            i = end + 1;
            text_from = i;
        } else {
            i += 1;
        }
    }
    flush(&mut out, text_from, b.len());
    out
}

/// Where the tag starting at `i` ends (its `>`, outside quotes), when what follows `<` can be a tag.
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

fn attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut r = s.trim_start();
    while !r.is_empty() {
        let n_end = r.find(|c: char| c == '=' || c.is_ascii_whitespace()).unwrap_or(r.len());
        let name = local(&r[..n_end]);
        r = r[n_end..].trim_start();
        let mut val = String::new();
        if let Some(rest) = r.strip_prefix('=') {
            let rest = rest.trim_start();
            if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let end = rest[1..].find(q).map(|j| j + 1).unwrap_or(rest.len());
                val = unescape(&rest[1..end]);
                r = rest.get(end + 1..).unwrap_or("").trim_start();
            } else {
                let end = rest.find(|c: char| c.is_ascii_whitespace()).unwrap_or(rest.len());
                val = unescape(&rest[..end]);
                r = rest[end..].trim_start();
            }
        }
        let stray = n_end == 0 && val.is_empty();
        if !name.is_empty() {
            out.push((name, val));
        }
        if stray {
            // a stray character: step over it
            r = r.get(1..).unwrap_or("");
        }
    }
    out
}

fn attr<'a>(a: &'a [(String, String)], name: &str) -> Option<&'a str> {
    a.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

// ---- paths ----

fn dir_of(p: &str) -> &str {
    p.rfind('/').map(|i| &p[..=i]).unwrap_or("")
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

/// `rel` (percent-encoded, relative to the file `base`) as a path in the archive; None if it leaves it.
pub fn resolve(base: &str, rel: &str) -> Option<String> {
    let joined = format!("{}{}", dir_of(base), pct_decode(rel));
    let mut parts: Vec<&str> = Vec::new();
    for c in joined.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/"))
}

/// A link's target: an outside address, or a chapter path and fragment in the book.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Href {
    Web(String),
    Book(String, Option<String>),
}

pub fn href(base: &str, h: &str) -> Option<Href> {
    let h = h.trim();
    let lower = h.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(Href::Web(h.to_string()));
    }
    if lower.contains(':') && !lower.starts_with('#') {
        return None;
    }
    let (p, frag) = match h.split_once('#') {
        Some((p, f)) => (p, Some(pct_decode(f)).filter(|f| !f.is_empty())),
        None => (h, None),
    };
    let path = if p.is_empty() { base.to_string() } else { resolve(base, p)? };
    Some(Href::Book(path, frag))
}

// ---- CSS ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CssProps {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub align: Option<Align>,
    pub hidden: Option<bool>,
}

impl CssProps {
    fn over(&mut self, o: &CssProps) {
        self.bold = o.bold.or(self.bold);
        self.italic = o.italic.or(self.italic);
        self.align = o.align.or(self.align);
        self.hidden = o.hidden.or(self.hidden);
    }
}

pub fn css_decls(s: &str) -> CssProps {
    let mut p = CssProps::default();
    for d in s.split(';') {
        let Some((k, v)) = d.split_once(':') else { continue };
        let v = v.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
        match k.trim().to_ascii_lowercase().as_str() {
            "font-weight" => {
                p.bold = Some(match v.as_str() {
                    "bold" | "bolder" => true,
                    n => n.parse::<u32>().map(|w| w >= 600).unwrap_or(false),
                })
            }
            "font-style" => p.italic = Some(v == "italic" || v == "oblique"),
            "text-align" => {
                p.align = match v.as_str() {
                    "center" => Some(Align::Center),
                    "right" | "end" => Some(Align::Right),
                    "left" | "start" => Some(Align::Left),
                    "justify" => Some(Align::Justify),
                    _ => None,
                }
            }
            "display" => p.hidden = Some(v == "none"),
            _ => {}
        }
    }
    p
}

/// Rules from simple selectors only: (tag or "", class or "") → properties.
#[derive(Default, Debug)]
pub struct Css {
    rules: Vec<(String, String, CssProps)>,
}

impl Css {
    pub fn add(&mut self, sheet: &str) {
        // comments out, then `selectors { decls }`; @-rules' blocks are skipped whole
        let mut s = String::with_capacity(sheet.len());
        let mut r = sheet;
        while let Some(i) = r.find("/*") {
            s.push_str(&r[..i]);
            r = r[i + 2..].find("*/").map(|j| &r[i + 2 + j + 2..]).unwrap_or("");
        }
        s.push_str(r);
        let mut r = s.as_str();
        loop {
            // a `;`-terminated at-rule (@charset, @import, @namespace) before the next block: skipped alone
            let t = r.trim_start();
            if t.starts_with('@') {
                if let Some(semi) = t.find(';').filter(|&k| t.find('{').is_none_or(|b| k < b)) {
                    r = &t[semi + 1..];
                    continue;
                }
            }
            let Some(open) = r.find('{') else { break };
            let sel = r[..open].trim();
            let Some(close) = r[open..].find('}').map(|j| open + j) else { break };
            if sel.starts_with('@') {
                // skip the nested block: to the matching brace
                let mut depth = 0;
                let mut end = r.len();
                for (j, c) in r[open..].char_indices() {
                    match c {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                end = open + j + 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                r = &r[end..];
                continue;
            }
            let props = css_decls(&r[open + 1..close]);
            for one in sel.split(',') {
                let one = one.trim();
                if one.is_empty() || one.contains(|c: char| c.is_ascii_whitespace() || ">+~[:#*".contains(c)) {
                    continue;
                }
                let (tag, class) = one.split_once('.').unwrap_or((one, ""));
                if class.contains('.') {
                    continue;
                }
                // (the cap holds across every sheet and <style> a chapter adds)
                if self.rules.len() >= CSS_RULES_MAX {
                    return;
                }
                self.rules.push((tag.to_ascii_lowercase(), class.to_string(), props));
            }
            r = &r[close + 1..];
        }
    }

    /// How many rules are kept.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn props(&self, tag: &str, classes: &str) -> CssProps {
        // one pass: tag rules under class rules under tag.class rules (specificity, roughly)
        let mut by = [CssProps::default(); 3];
        let has = |c: &str| classes.split_ascii_whitespace().any(|x| x == c);
        for (t, c, pr) in &self.rules {
            let slot = match (t.is_empty(), c.is_empty()) {
                (false, true) if t == tag => 0,
                (true, false) if has(c) => 1,
                (false, false) if t == tag && has(c) => 2,
                _ => continue,
            };
            by[slot].over(pr);
        }
        let mut p = by[0];
        p.over(&by[1]);
        p.over(&by[2]);
        p
    }
}

// ---- the book ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Justify,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub link: Option<Href>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading(u8),
    Para,
    /// a list item's first block carries its marker ("•", "3.")
    Item(String),
    Pre,
    Rule,
    /// an image's path in the archive and its alt text
    Image(String, String),
    /// a table row: its cells' text joined
    Row,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub spans: Vec<Span>,
    pub align: Align,
    /// nesting: lists and quotes indent
    pub indent: u8,
    pub quote: bool,
    /// the ids of elements that start in this block (link targets)
    pub ids: Vec<String>,
}

impl Block {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    pub path: String,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocEntry {
    pub label: String,
    pub path: String,
    pub frag: Option<String>,
    pub depth: u8,
}

#[derive(Debug, Default)]
pub struct Book {
    pub title: String,
    pub chapters: Vec<Chapter>,
    pub toc: Vec<TocEntry>,
    /// the images the chapters name, by path (read under the archive's caps)
    pub images: HashMap<String, Vec<u8>>,
}

/// Font obfuscation (IDPF, Adobe) is not DRM: every other algorithm is.
pub fn drm_in(encryption_xml: &str) -> bool {
    tokenize(encryption_xml).iter().any(|t| match t {
        Tok::Start(n, a, _) if n == "encryptionmethod" => {
            let alg = attr(a, "algorithm").unwrap_or("");
            alg != "http://www.idpf.org/2008/embedding" && alg != "http://ns.adobe.com/pdf/enc#RC"
        }
        _ => false,
    })
}

struct Item {
    href: String,
    media: String,
    props: String,
}

pub fn parse_book(z: &mut Zip) -> Result<Book, EpubErr> {
    if z.has("META-INF/encryption.xml") && drm_in(&z.read_text("META-INF/encryption.xml")?) {
        return Err(EpubErr::Drm);
    }
    let container = z.read_text("META-INF/container.xml").map_err(|_| EpubErr::NotEpub)?;
    let opf_path = tokenize(&container)
        .into_iter()
        .find_map(|t| match t {
            Tok::Start(n, a, _) if n == "rootfile" => attr(&a, "full-path").map(str::to_string),
            _ => None,
        })
        .ok_or(EpubErr::NotEpub)?;
    let opf = z.read_text(&opf_path).map_err(|_| EpubErr::NotEpub)?;
    let toks = tokenize(&opf);
    let mut items: HashMap<String, Item> = HashMap::new();
    let mut spine: Vec<String> = Vec::new();
    let mut ncx_id = None;
    let mut title = String::new();
    let mut in_title = false;
    for t in &toks {
        match t {
            Tok::Start(n, a, _) if n == "item" => {
                if let (Some(id), Some(h)) = (attr(a, "id"), attr(a, "href")) {
                    if let Some(href) = resolve(&opf_path, h) {
                        let media = attr(a, "media-type").unwrap_or("").to_string();
                        let props = attr(a, "properties").unwrap_or("").to_string();
                        items.insert(id.to_string(), Item { href, media, props });
                    }
                }
            }
            Tok::Start(n, a, _) if n == "spine" => ncx_id = attr(a, "toc").map(str::to_string),
            Tok::Start(n, a, _) if n == "itemref" => {
                if attr(a, "linear") != Some("no") {
                    if let Some(id) = attr(a, "idref") {
                        spine.push(id.to_string());
                    }
                }
            }
            Tok::Start(n, _, sc) if n == "title" && title.is_empty() => in_title = !sc,
            Tok::Text(s) if in_title => title.push_str(s),
            Tok::End(n) if n == "title" => in_title = false,
            _ => {}
        }
    }
    if spine.is_empty() {
        return Err(EpubErr::NotEpub);
    }
    if spine.len() > MAX_SPINE {
        return Err(EpubErr::TooBig);
    }
    let mut book = Book { title: collapse(&title).trim().to_string(), ..Book::default() };
    // the table of contents: EPUB 3 nav first, else the NCX
    let nav = items.values().find(|i| i.props.split_ascii_whitespace().any(|p| p == "nav")).map(|i| i.href.clone());
    if let Some(nav) = nav {
        if let Ok(s) = z.read_text(&nav) {
            book.toc = toc_from_nav(&nav, &s);
        }
    }
    if book.toc.is_empty() {
        let ncx = ncx_id
            .and_then(|id| items.get(&id))
            .or_else(|| items.values().find(|i| i.media == "application/x-dtbncx+xml"))
            .map(|i| i.href.clone());
        if let Some(ncx) = ncx {
            if let Ok(s) = z.read_text(&ncx) {
                book.toc = toc_from_ncx(&ncx, &s);
            }
        }
    }
    let mut sheets: HashMap<String, String> = HashMap::new();
    let mut nblocks = 0;
    for id in &spine {
        let Some(it) = items.get(id) else { continue };
        if !(it.media.contains("html") || it.href.ends_with("html") || it.href.ends_with(".htm")) {
            continue;
        }
        let Ok(x) = z.read_text(&it.href) else { continue };
        let toks = tokenize(&x);
        let mut css = Css::default();
        for t in &toks {
            if let Tok::Start(n, a, _) = t {
                if n == "link" && attr(a, "rel").is_some_and(|r| r.to_ascii_lowercase().contains("stylesheet")) {
                    if let Some(p) = attr(a, "href").and_then(|h| resolve(&it.href, h)) {
                        if !sheets.contains_key(&p) {
                            let s = z.read_text(&p).unwrap_or_default();
                            sheets.insert(p.clone(), s);
                        }
                        css.add(&sheets[&p]);
                    }
                }
            }
        }
        let blocks = blocks_of(&it.href, &toks, &mut css);
        nblocks += blocks.len();
        if nblocks > MAX_BLOCKS {
            return Err(EpubErr::TooBig);
        }
        book.chapters.push(Chapter { path: it.href.clone(), blocks });
    }
    for c in &book.chapters {
        for b in &c.blocks {
            if let Kind::Image(p, _) = &b.kind {
                if !book.images.contains_key(p) {
                    match z.read(p) {
                        Ok(v) => {
                            book.images.insert(p.clone(), v);
                        }
                        Err(ZipErr::TooBig) => return Err(EpubErr::TooBig),
                        Err(_) => {}
                    }
                }
            }
        }
    }
    Ok(book)
}

fn toc_from_nav(base: &str, s: &str) -> Vec<TocEntry> {
    let toks = tokenize(s);
    let mut out = Vec::new();
    let mut in_toc = 0usize; // depth of <nav> once inside the toc nav
    let mut depth = 0usize;
    let mut ol = 0u8;
    let mut cur: Option<(String, String)> = None; // href, label
    for t in &toks {
        match t {
            Tok::Start(n, a, sc) => {
                if !sc {
                    depth += 1;
                }
                if n == "nav" && in_toc == 0 && attr(a, "type").is_some_and(|v| v.split_ascii_whitespace().any(|w| w == "toc")) {
                    in_toc = depth;
                } else if in_toc > 0 && n == "ol" && !sc {
                    ol += 1;
                } else if in_toc > 0 && n == "a" && !sc {
                    cur = Some((attr(a, "href").unwrap_or("").to_string(), String::new()));
                }
            }
            Tok::Text(x) => {
                if let Some((_, l)) = cur.as_mut() {
                    l.push_str(x);
                }
            }
            Tok::End(n) => {
                if in_toc > 0 && n == "a" {
                    if let Some((h, l)) = cur.take() {
                        if let Some(Href::Book(path, frag)) = href(base, &h) {
                            out.push(TocEntry { label: collapse(&l).trim().to_string(), path, frag, depth: ol.saturating_sub(1) });
                        }
                    }
                } else if in_toc > 0 && n == "ol" {
                    ol = ol.saturating_sub(1);
                }
                if n == "nav" && depth == in_toc {
                    in_toc = 0;
                }
                depth = depth.saturating_sub(1);
            }
        }
    }
    out
}

fn toc_from_ncx(base: &str, s: &str) -> Vec<TocEntry> {
    let mut out = Vec::new();
    let mut depth = 0u8;
    let mut label = String::new();
    let mut in_text = false;
    for t in tokenize(s) {
        match t {
            Tok::Start(n, _, false) if n == "navpoint" => {
                depth = depth.saturating_add(1);
                label.clear();
            }
            Tok::Start(n, _, false) if n == "text" => in_text = true,
            Tok::Text(x) if in_text => label.push_str(&x),
            Tok::End(n) if n == "text" => in_text = false,
            Tok::Start(n, a, _) if n == "content" => {
                if let Some(Href::Book(path, frag)) = attr(&a, "src").and_then(|h| href(base, h)) {
                    out.push(TocEntry { label: collapse(&label).trim().to_string(), path, frag, depth: depth.saturating_sub(1) });
                }
            }
            Tok::End(n) if n == "navpoint" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    out
}

/// Runs of white space as one space.
pub fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut sp = false;
    for c in s.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            if !sp {
                out.push(' ');
            }
            sp = true;
        } else {
            out.push(c);
            sp = false;
        }
    }
    out
}

#[derive(Clone, Default)]
struct Ctx {
    tag: String,
    bold: bool,
    italic: bool,
    mono: bool,
    hidden: bool,
    align: Option<Align>,
    link: Option<Href>,
}

struct Builder {
    out: Vec<Block>,
    spans: Vec<Span>,
    ids: Vec<String>,
    marker: Option<String>,
    stack: Vec<Ctx>,
    /// ordered lists' counters (None: a bullet list)
    lists: Vec<Option<u32>>,
}

const BLOCK_TAGS: &[&str] = &[
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote", "pre", "tr", "ul", "ol", "dl", "dt", "dd",
    "section", "article", "header", "footer", "aside", "figure", "figcaption", "table", "body", "nav", "main",
    "caption", "address", "center",
];

impl Builder {
    fn top(&self) -> Ctx {
        self.stack.last().cloned().unwrap_or_default()
    }

    fn in_tag(&self, t: &str) -> bool {
        self.stack.iter().any(|c| c.tag == t)
    }

    fn flush(&mut self) {
        let pre = self.in_tag("pre");
        let mut spans = std::mem::take(&mut self.spans);
        if !pre {
            // collapse white space across spans, trim the block's ends
            let mut prev_space = true;
            for s in spans.iter_mut() {
                let mut t = String::with_capacity(s.text.len());
                for c in s.text.chars() {
                    if c == '\n' && s.text.len() == 1 {
                        t.push('\n');
                        prev_space = true;
                    } else if c.is_whitespace() && c != '\u{a0}' {
                        if !prev_space {
                            t.push(' ');
                        }
                        prev_space = true;
                    } else {
                        t.push(c);
                        prev_space = false;
                    }
                }
                s.text = t;
            }
            while spans.last().is_some_and(|s| s.text.trim_end_matches(' ').is_empty() && s.text != "\n") {
                spans.pop();
            }
            if let Some(l) = spans.last_mut() {
                let n = l.text.trim_end_matches(' ').len();
                l.text.truncate(n);
            }
            spans.retain(|s| !s.text.is_empty());
        }
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return; // ids and a list marker wait for the next block
        }
        let level = self.stack.iter().rev().find_map(|c| c.tag.strip_prefix('h').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=6).contains(n)));
        let kind = if let Some(l) = level {
            Kind::Heading(l)
        } else if pre {
            Kind::Pre
        } else if let Some(m) = self.marker.take() {
            Kind::Item(m)
        } else if self.in_tag("tr") {
            Kind::Row
        } else {
            Kind::Para
        };
        let align = self.stack.iter().rev().find_map(|c| c.align).unwrap_or(match kind {
            Kind::Heading(_) => Align::Center,
            Kind::Pre | Kind::Row | Kind::Item(_) => Align::Left,
            _ => Align::Justify,
        });
        let indent = (self.lists.len().saturating_sub(1) + self.stack.iter().filter(|c| c.tag == "blockquote").count()).min(6) as u8;
        let quote = self.in_tag("blockquote");
        self.out.push(Block { kind, spans, align, indent, quote, ids: std::mem::take(&mut self.ids) });
    }

    fn push_block(&mut self, kind: Kind) {
        self.flush();
        let ids = std::mem::take(&mut self.ids);
        self.out.push(Block { kind, spans: Vec::new(), align: Align::Center, indent: 0, quote: false, ids });
    }

    fn text(&mut self, t: &str) {
        let c = self.top();
        if c.hidden || t.is_empty() {
            return;
        }
        match self.spans.last_mut() {
            Some(s) if s.bold == c.bold && s.italic == c.italic && s.mono == c.mono && s.link == c.link && s.text != "\n" => s.text.push_str(t),
            _ => self.spans.push(Span { text: t.to_string(), bold: c.bold, italic: c.italic, mono: c.mono, link: c.link }),
        }
    }
}

/// A chapter's XHTML tokens as blocks. `css` gains the chapter's own <style> sheets.
pub fn blocks_of(base: &str, toks: &[Tok], css: &mut Css) -> Vec<Block> {
    for (i, t) in toks.iter().enumerate() {
        if matches!(t, Tok::Start(n, _, false) if n == "style") {
            if let Some(Tok::Text(s)) = toks.get(i + 1) {
                css.add(s);
            }
        }
    }
    let mut b = Builder { out: Vec::new(), spans: Vec::new(), ids: Vec::new(), marker: None, stack: Vec::new(), lists: Vec::new() };
    let mut in_body = !toks.iter().any(|t| matches!(t, Tok::Start(n, _, _) if n == "body"));
    let mut skip = 0usize; // inside head, script, style
    for t in toks {
        match t {
            Tok::Start(n, a, sc) => {
                if n == "body" {
                    in_body = true;
                }
                if !in_body || skip > 0 || matches!(n.as_str(), "head" | "script" | "style" | "title") {
                    if !sc && matches!(n.as_str(), "head" | "script" | "style" | "title") {
                        skip += 1;
                    }
                    continue;
                }
                if b.stack.len() >= MAX_DEPTH {
                    continue;
                }
                let block = BLOCK_TAGS.contains(&n.as_str());
                if block || matches!(n.as_str(), "br" | "hr" | "img" | "image" | "td" | "th") {
                    match n.as_str() {
                        "br" => {
                            b.spans.push(Span { text: "\n".into(), ..Span::default() });
                        }
                        "td" | "th" => {
                            if !b.spans.is_empty() {
                                b.text(" | ");
                            }
                        }
                        "hr" => b.push_block(Kind::Rule),
                        "img" | "image" => {
                            let src = attr(a, "src").or_else(|| attr(a, "href"));
                            if let Some(p) = src.and_then(|s| resolve(base, s)) {
                                if !b.top().hidden {
                                    b.push_block(Kind::Image(p, attr(a, "alt").unwrap_or("").to_string()));
                                }
                            }
                        }
                        _ => b.flush(),
                    }
                }
                if let Some(id) = attr(a, "id") {
                    b.ids.push(id.to_string());
                }
                if *sc {
                    continue;
                }
                let mut c = b.top();
                c.tag = n.clone();
                c.align = if block { None } else { c.align };
                match n.as_str() {
                    "b" | "strong" | "th" => c.bold = true,
                    "i" | "em" | "cite" | "var" | "dfn" => c.italic = true,
                    "code" | "tt" | "kbd" | "samp" | "pre" => c.mono = true,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => c.bold = true,
                    "a" => {
                        if let Some(h) = attr(a, "href").and_then(|h| href(base, h)) {
                            c.link = Some(h);
                        }
                    }
                    "ul" => b.lists.push(None),
                    "ol" => b.lists.push(Some(attr(a, "start").and_then(|s| s.parse().ok()).unwrap_or(1))),
                    "li" => {
                        b.marker = Some(match b.lists.last_mut() {
                            Some(Some(n)) => {
                                let cur = *n;
                                *n = n.saturating_add(1);
                                format!("{cur}.")
                            }
                            _ => "•".to_string(),
                        })
                    }
                    _ => {}
                }
                let p = css.props(n, attr(a, "class").unwrap_or(""));
                let mut p2 = p;
                p2.over(&css_decls(attr(a, "style").unwrap_or("")));
                if let Some(v) = p2.bold {
                    c.bold = v;
                }
                if let Some(v) = p2.italic {
                    c.italic = v;
                }
                if block {
                    c.align = p2.align;
                }
                if p2.hidden == Some(true) || attr(a, "hidden").is_some() {
                    c.hidden = true;
                }
                if matches!(n.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") && p2.bold == Some(false) {
                    c.bold = false;
                }
                b.stack.push(c);
            }
            Tok::End(n) => {
                if matches!(n.as_str(), "head" | "script" | "style" | "title") {
                    skip = skip.saturating_sub(1);
                    continue;
                }
                if !in_body || skip > 0 {
                    continue;
                }
                // pop to the matching element (a stray end tag closes nothing)
                let Some(pos) = b.stack.iter().rposition(|c| &c.tag == n) else { continue };
                let block = BLOCK_TAGS.contains(&n.as_str());
                if block {
                    b.flush();
                }
                while b.stack.len() > pos {
                    let c = b.stack.pop().unwrap_or_default();
                    if c.tag == "ul" || c.tag == "ol" {
                        b.lists.pop();
                    }
                }
                if n == "li" {
                    b.marker = None;
                }
            }
            Tok::Text(s) => {
                if in_body && skip == 0 {
                    b.text(s);
                }
            }
        }
    }
    b.flush();
    if !b.ids.is_empty() {
        if let Some(l) = b.out.last_mut() {
            l.ids.append(&mut b.ids);
        }
    }
    b.out
}

//! Book digest: chapter boundaries from links, names, the PDF outline, a smart split or fixed
//! chunks (everything here is pure: no files, no rendering, no network). // fork: Digest

use crate::nav::NavLink;
use crate::nav::target_page;
use crate::util::Rect;
use std::collections::HashMap;

/// Where a chapter's boundaries came from. The order is the priority order of the sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChapterSource {
    /// Three or more hand-drawn links on one or more consecutive contents pages.
    Links,
    /// The reader's own named sections (nav.ini, with import names removed).
    Names,
    /// The PDF's outline (its table of contents).
    Outline,
    /// An accepted smart-split proposal.
    Smart,
    /// Fixed-size page chunks.
    Chunk,
}

impl ChapterSource {
    /// The value written in a digest file's `source` key.
    pub fn as_str(self) -> &'static str {
        match self {
            ChapterSource::Links => "links",
            ChapterSource::Names => "names",
            ChapterSource::Outline => "outline",
            ChapterSource::Smart => "smart",
            ChapterSource::Chunk => "chunk",
        }
    }
}

/// One chapter: an inclusive range of 1-based PDF page numbers, counting document pages only.
#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    /// First PDF page of the chapter (1-based, inclusive).
    pub first: u32,
    /// Last PDF page of the chapter (1-based, inclusive).
    pub last: u32,
    /// Chapter title. For links chapters this is provisional until the title ink is read.
    pub title: String,
    /// Which source produced this chapter.
    pub source: ChapterSource,
    /// Notebook page id of `first`.
    pub start_page_id: u32,
    /// Contents page id and link area holding the handwritten title (links source only).
    pub title_ink: Option<(u32, Rect)>,
}

/// Everything the planner needs from a notebook and its PDF. `names` are already the reader's own
/// names (see [`user_names`]); `links` is links.ini; `outline` is the PDF's outline in notebook order;
/// `split` is an accepted smart-split proposal. All PDF pages are 1-based.
pub struct PlanInput<'a> {
    /// The notebook's page ids, in notebook order.
    pub page_ids: &'a [u32],
    /// Per notebook index: is this a document (imported PDF) page?
    pub doc_pages: &'a [bool],
    /// Per notebook index: is this an Ask answer or digest page (never a chapter edge)?
    pub skip_pages: &'a [bool],
    /// Named sections by page id (already filtered to the reader's own names).
    pub names: &'a [(u32, String)],
    /// Links from links.ini.
    pub links: &'a [NavLink],
    /// PDF outline entries: (1-based PDF page, title), or None when the PDF was not found.
    pub outline: Option<&'a [(u32, String)]>,
    /// Smart split entries: (1-based PDF page, title).
    pub split: &'a [(u32, String)],
    /// Pages per fixed chunk (from `digest_chunk`).
    pub chunk: u32,
    /// The source PDF could not be found, so `names` could not be filtered of the names the PDF import wrote
    /// (its sub-sections). The Names source then gets the same short-section merge the Outline source has, so its
    /// ranges match what the outline gives once the PDF is found again.
    pub names_unfiltered: bool,
}

/// A chapter start as found in one source, before its end is known.
struct Start {
    pdf: u32,
    page_id: u32,
    title: String,
    ink: Option<(u32, Rect)>,
}

/// A contents page's qualifying links, in link order.
type Contents = Vec<Start>;

/// 1-based PDF page of notebook page `index`, or None when it is not a document page. The k-th
/// document page is PDF page k, so answer pages and notes between documents do not shift it.
pub fn pdf_page_of(doc_pages: &[bool], index: usize) -> Option<u32> {
    if !doc_pages.get(index).copied().unwrap_or(false) {
        return None;
    }
    Some(doc_pages[..=index].iter().filter(|&&d| d).count() as u32)
}

/// Notebook index of the k-th document page (1-based), or None when there is no such page.
pub fn index_of_pdf_page(doc_pages: &[bool], pdf_page: u32) -> Option<usize> {
    if pdf_page == 0 {
        return None;
    }
    let mut k = 0u32;
    for (i, &doc) in doc_pages.iter().enumerate() {
        if doc {
            k += 1;
            if k == pdf_page {
                return Some(i);
            }
        }
    }
    None
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The reader's names from `names`, dropping any whose page has an outline entry with the same
/// title (after trimming and lowercasing): that name came from the PDF import. With no PDF outline,
/// every name is the reader's.
pub fn user_names(
    names: &[(u32, String)],
    pdf_page_of_pid: &dyn Fn(u32) -> Option<u32>,
    outline: Option<&[(u32, String)]>,
) -> Vec<(u32, String)> {
    names
        .iter()
        .filter(|(pid, name)| match (pdf_page_of_pid(*pid), outline) {
            (Some(page), Some(outline)) => {
                !outline.iter().any(|&(p, ref title)| p == page && same_name(name, title))
            }
            _ => true,
        })
        .cloned()
        .collect()
}

/// The index of the chapter holding 1-based PDF page `pdf_page`, or None if no chapter does.
pub fn chapter_at(chs: &[Chapter], pdf_page: u32) -> Option<usize> {
    chs.iter().position(|c| c.first <= pdf_page && pdf_page <= c.last)
}

/// Whether the notebook is a book: at least `min_pages` document pages.
pub fn is_book(doc_pages: &[bool], min_pages: u32) -> bool {
    doc_pages.iter().filter(|&&d| d).count() >= min_pages as usize
}

fn add_start(out: &mut Vec<Start>, pdf: u32, page_id: u32, title: String, ink: Option<(u32, Rect)>) {
    if pdf == 0 || out.iter().any(|s| s.pdf == pdf) {
        return;
    }
    out.push(Start { pdf, page_id, title, ink });
}

fn is_edge(i: &PlanInput, index: usize) -> bool {
    i.doc_pages.get(index).copied().unwrap_or(false)
        && !i.skip_pages.get(index).copied().unwrap_or(false)
}

// The name of page `pid` in the reader's names, if it has a nonblank one.
fn name_of(i: &PlanInput, pid: u32) -> Option<String> {
    i.names
        .iter()
        .find(|(p, _)| *p == pid)
        .map(|(_, n)| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

// One contents page: at least 3 links to document pages of this notebook ("p<id>" targets).
fn contents_of(i: &PlanInput, index: &HashMap<u32, usize>, pid: u32) -> Contents {
    let mut starts = Vec::new();
    for l in i.links.iter().filter(|l| l.pid == pid) {
        let target = target_page(l.target.as_bytes());
        if target == 0 {
            continue;
        }
        let Some(&to) = index.get(&target) else { continue };
        if !is_edge(i, to) {
            continue;
        }
        let Some(pdf) = pdf_page_of(i.doc_pages, to) else { continue };
        let title = name_of(i, target).unwrap_or_else(|| format!("p.{}", to + 1));
        let ink = if l.has_area { Some((pid, l.area)) } else { None };
        starts.push(Start { pdf, page_id: target, title, ink });
    }
    if starts.len() >= 3 { starts } else { Vec::new() }
}

// Consecutive contents pages are one section. When there are several sections, the one with the
// most links wins (ties go to the first), and each of its links is a chapter start.
fn links_starts(i: &PlanInput, index: &HashMap<u32, usize>) -> Vec<Start> {
    let mut best: Vec<Contents> = Vec::new(); // one group of consecutive contents pages
    let mut group: Vec<Contents> = Vec::new();
    for (at, &pid) in i.page_ids.iter().enumerate() {
        // An answer page never holds a contents section: it also breaks a run of them.
        let contents = if i.skip_pages.get(at).copied().unwrap_or(false) {
            Vec::new()
        } else {
            contents_of(i, index, pid)
        };
        if contents.is_empty() {
            if !group.is_empty() && (best.is_empty()
                || group.iter().map(Vec::len).sum::<usize>() > best.iter().map(Vec::len).sum::<usize>()) {
                best = std::mem::take(&mut group);
            }
            // A gap ends the section, even when the next page also qualifies.
            group.clear();
        } else {
            group.push(contents);
        }
    }
    if !group.is_empty() && (best.is_empty()
        || group.iter().map(Vec::len).sum::<usize>() > best.iter().map(Vec::len).sum::<usize>()) {
        best = group;
    }
    let mut out = Vec::new();
    for contents in best {
        for s in contents {
            add_start(&mut out, s.pdf, s.page_id, s.title, s.ink);
        }
    }
    out.sort_by_key(|s| s.pdf);
    out
}

fn named_starts(i: &PlanInput, index: &HashMap<u32, usize>) -> Vec<Start> {
    let mut out = Vec::new();
    for (pid, title) in i.names {
        let Some(&at) = index.get(pid) else { continue };
        if !is_edge(i, at) || title.trim().is_empty() {
            continue;
        }
        let Some(pdf) = pdf_page_of(i.doc_pages, at) else { continue };
        add_start(&mut out, pdf, *pid, title.trim().to_string(), None);
    }
    out.sort_by_key(|s| s.pdf);
    out
}

// PDF outline and smart split share the same (pdf page, title) shape. Outline entries whose page has
// no document paper are ignored; the rest are starts on that PDF page.
fn pdf_starts(i: &PlanInput, entries: &[(u32, String)]) -> Vec<Start> {
    let mut out = Vec::new();
    for (pdf, title) in entries {
        let Some(at) = index_of_pdf_page(i.doc_pages, *pdf) else { continue };
        let Some(&page_id) = i.page_ids.get(at) else { continue };
        add_start(&mut out, *pdf, page_id, title.trim().to_string(), None);
    }
    out.sort_by_key(|s| s.pdf);
    out
}

fn chunk_starts(i: &PlanInput, n: u32, chunk: u32) -> Vec<Start> {
    let mut out = Vec::new();
    if chunk == 0 {
        return out;
    }
    let mut first = 1u32;
    while first <= n {
        let last = (first + chunk - 1).min(n);
        // TRANSLATORS: a chapter title when the book has no links, names or outline: "Pages 21–40".
        let page_id = page_id_at(i, first, 0);
        add_start(&mut out, first, page_id, format!("Pages {}\u{2013}{}", first, last), None);
        first = last.saturating_add(1);
    }
    out
}

fn page_id_at(i: &PlanInput, pdf: u32, fallback: u32) -> u32 {
    index_of_pdf_page(i.doc_pages, pdf)
        .and_then(|at| i.page_ids.get(at).copied())
        .unwrap_or(fallback)
}

// Chapters between their starts; each ends on the page before the next start, the last on the book's
// last document page.
fn chapters_from_starts(starts: &[Start], n: u32, source: ChapterSource) -> Vec<Chapter> {
    let mut out = Vec::with_capacity(starts.len());
    for (k, s) in starts.iter().enumerate() {
        let last = starts.get(k + 1).map_or(n, |next| next.pdf - 1);
        if s.pdf > last {
            continue;
        }
        out.push(Chapter {
            first: s.pdf,
            last,
            title: s.title.clone(),
            source,
            start_page_id: s.page_id,
            title_ink: s.ink,
        });
    }
    out
}

// Pages before the first chapter are front matter (with the winning source), and overlong chapters
// are split. Done after any outline merging so front matter never absorbs a chapter.
fn finish(i: &PlanInput, mut chs: Vec<Chapter>) -> Vec<Chapter> {
    if chs.first().is_some_and(|c| c.first > 1) {
        let source = chs[0].source;
        let page_id = page_id_at(i, 1, 0);
        chs.insert(0, Chapter {
            first: 1,
            last: chs[0].first - 1,
            title: "Front matter".to_string(),
            source,
            start_page_id: page_id,
            title_ink: None,
        });
    }
    split_long(&mut chs, i);
    chs
}

// A chapter longer than 60 PDF pages is split into near-equal parts, each small enough for one
// Gemini call. The first remainder pages take one page more, so the parts differ by at most one.
fn split_long(chs: &mut Vec<Chapter>, i: &PlanInput) {
    let mut out = Vec::with_capacity(chs.len());
    for c in chs.drain(..) {
        let len = c.last.saturating_sub(c.first) + 1;
        if len <= 60 {
            out.push(c);
            continue;
        }
        let parts = len.div_ceil(60);
        let base = len / parts;
        let extra = len % parts;
        let mut at = c.first;
        for k in 1..=parts {
            let take = base + u32::from(k <= extra);
            let last = at + take - 1;
            out.push(Chapter {
                first: at,
                last,
                title: format!("{} ({}/{})", c.title, k, parts),
                source: c.source,
                start_page_id: page_id_at(i, at, c.start_page_id),
                title_ink: if k == 1 { c.title_ink } else { None },
            });
            at = last + 1;
        }
    }
    *chs = out;
}

// Outline sections are often sub-sections: one shorter than 8 pages joins the chapter before it
// (keeping its title), and a short first chapter joins the one after it.
fn merge_short(mut chs: Vec<Chapter>) -> Vec<Chapter> {
    loop {
        let mut changed = false;
        let mut at = 1;
        while at < chs.len() {
            if chs[at].last + 1 - chs[at].first < 8 {
                let short = chs.remove(at);
                chs[at - 1].last = short.last;
                changed = true;
            } else {
                at += 1;
            }
        }
        if chs.len() > 1 && chs[0].last + 1 - chs[0].first < 8 {
            let short = chs.remove(0);
            chs[0].first = short.first;
            chs[0].start_page_id = short.start_page_id;
            changed = true;
        }
        if !changed {
            return chs;
        }
    }
}

/// The book's chapters. The first source with at least two distinct starts wins: links, the
/// reader's names, the PDF outline (short sections merged), a smart split, then fixed chunks. Starts
/// are deduplicated (the first title wins) and sorted; pages before the first start are "Front
/// matter", and chapters over 60 pages are split into near-equal parts.
pub fn plan_chapters(i: &PlanInput) -> Vec<Chapter> {
    let n = i.doc_pages.iter().filter(|&&d| d).count() as u32;
    if n == 0 {
        return Vec::new();
    }
    let index: HashMap<u32, usize> = i.page_ids.iter().enumerate().map(|(at, &pid)| (pid, at)).collect();

    let mut links = links_starts(i, &index);
    links.dedup_by_key(|s| s.pdf);
    let names = named_starts(i, &index);
    let mut outline = i.outline.map(|o| pdf_starts(i, o)).unwrap_or_default();
    outline.dedup_by_key(|s| s.pdf);
    let split = pdf_starts(i, i.split);
    let chunks = chunk_starts(i, n, i.chunk);

    let sources = [
        (ChapterSource::Links, links),
        (ChapterSource::Names, names),
        (ChapterSource::Outline, outline),
        (ChapterSource::Smart, split),
        (ChapterSource::Chunk, chunks),
    ];
    for (source, starts) in sources {
        // Chunks are the last resort: one chunk (a book shorter than `chunk`) is still a plan.
        if starts.len() >= 2 || (source == ChapterSource::Chunk && !starts.is_empty()) {
            let mut chs = chapters_from_starts(&starts, n, source);
            if source == ChapterSource::Outline || (source == ChapterSource::Names && i.names_unfiltered) {
                chs = merge_short(chs);
            }
            return finish(i, chs);
        }
    }
    Vec::new()
}

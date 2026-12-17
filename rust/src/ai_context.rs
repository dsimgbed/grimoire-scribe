//! Ask (Gemini from the Kindle): from a notebook to the parts of a request. Works out which pages a query
//! reads and which only give context (nearby pages, a section, the whole book), where the source PDF is,
//! renders pages as grey pictures with the marks already answered drawn light grey, and keeps the inline
//! request under its size limit. No network: `build_parts` only writes files into the job's work dir.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, sections 2 and 4.

use crate::ai_answers::*;
use crate::ai_gemini::Part;
use crate::ai_presets::*;
use crate::ai_prompts::{prompt_box_paint, prompts_on_page};
use crate::prelude::*;
use crate::send_record::send_utc_iso;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

/// A section is never longer than this many pages.
pub const SECTION_CAP: i32 = 60;
/// One inline request stays at or under this many bytes (the docs conflict on 20 MB or 100 MB: assume 20).
pub const INLINE_MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Downscaling never goes narrower than this (the model reads a page at about this size).
pub const MIN_WIDTH_PX: i32 = 1240;
/// The grey an answered mark is drawn in.
const ANSWERED_GREY: u32 = 170;
/// The height of a prompt box's `PROMPT <id>` label on a page picture.
const PROMPT_LABEL_MM: f32 = 2.5;
/// Input tokens a page picture costs at high media resolution, and the fixed part of a request.
const TOKENS_PER_IMAGE: f64 = 1120.0;
const TOKENS_FIXED: f64 = 1500.0;
/// Output tokens a reply is assumed to take (thinking included).
const TOKENS_OUT: f64 = 3000.0;
/// find_source_pdf looks this deep, and at this many directory entries at most.
const FIND_DEPTH: u32 = 4;
const FIND_ENTRIES: u32 = 5000;
/// Largest source.ini that is read.
const SOURCE_INI_MAX: usize = 1 << 20;

/// A notebook page in a request: its place, its id (which survives moves) and the name the model sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRef {
    pub index: i32,
    pub page_id: u32,
    /// `p.2`, or `p.2 (Introduction)` for a named page. It starts with the page number, which is what
    /// the model answers with (`page`).
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AskPlan {
    /// the pages the query looks at, in notebook order
    pub targets: Vec<PageRef>,
    /// extra reading as page pictures, in notebook order (empty when the whole book is sent)
    pub context_pages: Vec<PageRef>,
    /// Some: the whole book is sent as its PDF. At plan time this is only "the Zotero path exists";
    /// `resolve_source_pdf` adds the hash search, in the child.
    pub whole_book: Option<PathBuf>,
    pub est_images: u32,
    pub est_cost: f64,
    /// The source PDF when it is known, whatever the context: the stand-in for context pages that do not
    /// fit inline. (An addition to the interface, with `want_whole_book`.)
    pub source_pdf: Option<PathBuf>,
    /// The context asked for is the whole book. While no PDF is known, `context_pages` holds the nearby
    /// pages that stand in for it.
    pub want_whole_book: bool,
    /// The targets are candidates for new marks, found by stat alone: `build_parts` reads each and drops
    /// the ones whose ink is what was recorded. (Set when the pages asked for are "pages with new marks".)
    pub confirm_new: bool,
    /// one per target that is an answer page: what its follow-up question is about
    pub followups: Vec<FollowUp>,
}

/// The most answer pages of a follow-up's chain that go along as context (the nearest ones).
pub const FOLLOWUP_CHAIN_MAX: usize = 3;

/// A target that is an answer page: ink on it is a follow-up question about the answer printed there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp {
    /// the answer page that was written on
    pub target: u32,
    /// The pages it follows, nearest first: up to `FOLLOWUP_CHAIN_MAX` answer pages, then the book page last
    /// (`answer_chain`). Pages the notebook no longer has are left out, so it is empty for an answer whose
    /// page was deleted.
    pub chain: Vec<u32>,
}

/// What `build_parts` says when a plan that is not a search for new marks has no page to send.
pub const ERR_NO_PAGES: &str = "no pages to send";

/// A target page that was sent: what to record for it once the answer is in (`record_page`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentPage {
    pub page_id: u32,
    pub fingerprint: u64,
    /// the page file's stat from before it was read
    pub len: u64,
    pub mtime: i64,
}

/// The parts of a request, and what the pages that were looked at tell the caller to record.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltParts {
    /// empty when there was nothing new to ask about (`sent` is then empty too)
    pub parts: Vec<Part>,
    /// the target pages that were sent
    pub sent: Vec<SentPage>,
    /// candidates for new marks that were read and found with the ink already answered, with their file's
    /// stat as it is now: recording them (`record_page`) stops them being candidates again. Recorded with
    /// `sent`, whether or not anything was sent.
    pub confirmed: Vec<SentPage>,
    /// the ids of the context pages whose pictures went along (not the target pages): a mark the model
    /// reports on one of them is not to be answered
    pub context_sent: Vec<u32>,
    /// the prompt boxes a handwritten request asked the model to follow (empty for any other query)
    pub prompt_ids: Vec<u32>,
}

impl BuiltParts {
    /// Nothing was sent: every candidate had the ink that was already answered.
    pub fn nothing_new(&self) -> bool {
        self.parts.is_empty()
    }
}

// ---- sections ----

/// "This section": from the nearest document page at or before `at` that has an outline name, up to the
/// page before the next such page, at most `cap` pages. `names` are (page index, name); a page counts as
/// an edge only when it is a document page and not an answer page, so a named answer page, a named notes
/// page or a document page without a name never cut a section. None when no named page lies at or before
/// `at`. A section longer than `cap` is cut to `cap` pages from its start, or around `at` when `at` is
/// further in.
pub fn section_range(names: &[(i32, String)], doc_pages: &[bool], answer_pages: &[bool], at: i32, cap: i32) -> Option<(i32, i32)> {
    let n = doc_pages.len() as i32;
    if n == 0 || cap < 1 {
        return None;
    }
    let at = at.clamp(0, n - 1);
    let named: HashSet<i32> = names.iter().filter(|(_, s)| !s.trim().is_empty()).map(|(i, _)| *i).collect();
    let edge = |i: i32| named.contains(&i) && doc_pages[i as usize] && !answer_pages.get(i as usize).copied().unwrap_or(false);
    let start = (0..=at).rev().find(|&i| edge(i))?;
    let end = (start + 1..n).find(|&i| edge(i)).map_or(n - 1, |i| i - 1);
    if end - start + 1 <= cap {
        return Some((start, end));
    }
    let lo = if at > start + cap - 1 { (at - cap / 2).clamp(start, end - cap + 1) } else { start };
    Some((lo, lo + cap - 1))
}

// ---- the notebook as the planner sees it ----

/// The ids of the pages whose paper is a document page's picture (an imported PDF page), from the notebook's
/// `bg/pages.ini` (`p<page id>=<paper value>` for every page with an image paper): one small file, and no
/// page file is opened. A page that is not listed has no image paper.
pub(crate) fn document_pages(nb: &NotebookInfo) -> HashSet<u32> { // fork: Digest — shared with the digest job
    let mut out = HashSet::new();
    let Some(dir) = nb_dir_of(nb) else { return out };
    let Some(bytes) = crate::util::read_file_max(&dir.join("bg").join("pages.ini").to_string_lossy(), 1 << 20) else { return out };
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Some((k, v)) = line.trim().strip_prefix('p').and_then(|l| l.split_once('=')) else { continue };
        if let (Ok(pid), Ok(kind)) = (k.parse::<u32>(), v.trim().parse::<u32>()) {
            if paper_is_document(PaperKind(kind)) {
                out.insert(pid);
            }
        }
    }
    out
}

struct Book {
    ids: Vec<u32>,
    doc: Vec<bool>,
    answer: Vec<bool>,
    /// outline names by page index (what nav.ini holds)
    names: Vec<(i32, String)>,
}

impl Book {
    fn load(nb: &NotebookInfo, a: &NotebookAnswers) -> Book {
        let mut nav = Nav::default();
        nav_init(&mut nav);
        let _ = nav_load_names(nb.id.as_str(), &mut nav);
        let n = nb.npages();
        let docs = document_pages(nb);
        let fb = crate::coach_feedback::feedback_page_ids(nb, &crate::coach_feedback::feedback_store_dir()); // fork: Coach (coach feedback pages are not the reader's)
        let mut b = Book { ids: nb.page_ids.clone(), doc: Vec::new(), answer: Vec::new(), names: Vec::new() };
        for i in 0..n {
            let pid = nb.page_ids[i as usize];
            b.doc.push(docs.contains(&pid));
            b.answer.push(a.answer_pages.contains_key(&pid) || a.digest_pages.contains_key(&pid) || fb.contains(&pid)); // fork: Digest (the digest's own pages are not the reader's) // fork: Coach
            let name = nav_name(&nav, pid);
            if !name.is_empty() {
                b.names.push((i, name.to_string()));
            }
        }
        b
    }

    fn n(&self) -> i32 {
        self.ids.len() as i32
    }

    fn index_of(&self, pid: u32) -> Option<i32> {
        self.ids.iter().position(|&p| p == pid).map(|i| i as i32)
    }

    fn label(&self, i: i32) -> String {
        match self.names.iter().find(|(j, _)| *j == i) {
            Some((_, name)) => format!("p.{} ({})", i + 1, name),
            None => format!("p.{}", i + 1),
        }
    }

    fn page_ref(&self, i: i32) -> PageRef {
        PageRef { index: i, page_id: self.ids[i as usize], label: self.label(i) }
    }

    fn section(&self, at: i32) -> Option<(i32, i32)> {
        section_range(&self.names, &self.doc, &self.answer, at, SECTION_CAP)
    }

    /// The pages of `lo..=hi` that are not answer pages.
    fn plain_in(&self, lo: i32, hi: i32) -> Vec<i32> {
        (lo.max(0)..=hi.min(self.n() - 1)).filter(|&i| !self.answer[i as usize]).collect()
    }

    /// Up to `radius` pages each side of `i`, counting only pages that are not answer pages.
    fn around(&self, i: i32, radius: i32) -> Vec<i32> {
        let mut out = Vec::new();
        for dir in [-1, 1] {
            let (mut j, mut got) = (i + dir, 0);
            while j >= 0 && j < self.n() && got < radius {
                if !self.answer[j as usize] {
                    out.push(j);
                    got += 1;
                }
                j += dir;
            }
        }
        out
    }
}

/// The size of a page file that holds no strokes: what the store writes for an empty page, on the paper
/// with the longest header (an image paper). A file this small has no ink.
pub fn empty_page_file_len() -> u64 {
    let mut longest = 0;
    for paper in [PAPER_BLANK, paper_image(PAPER_ROLE_DOCUMENT, 1)] {
        let p = page_new(1, 1, paper);
        let mut out = Vec::new();
        if page_serialize(&p, &mut out) == 0 {
            longest = longest.max(out.len() as u64);
        }
    }
    longest
}

/// The page ids that may hold new marks, by a stat of each page file alone (nothing is opened, so this is
/// safe on the UI thread): a page is left out when its file is not there or no bigger than an empty page's
/// (an answer page nobody wrote on is such a page), or when its file still has the length and time recorded
/// with its fingerprint. An answer page with ink is a candidate: a follow-up question.
fn new_mark_candidates(nb: &NotebookInfo, a: &NotebookAnswers) -> HashSet<u32> {
    let empty = empty_page_file_len();
    let mut out = HashSet::new();
    let fb = crate::coach_feedback::feedback_page_ids(nb, &crate::coach_feedback::feedback_store_dir()); // fork: Coach
    for &pid in &nb.page_ids {
        if fb.contains(&pid) {
            continue; // fork: Coach (a coach feedback page with a note on it is not a new mark to explain)
        }
        if a.digest_pages.contains_key(&pid) {
            continue; // fork: Digest (a recap or an outline with a note on it is not a new mark to explain)
        }
        let Some((len, mtime)) = file_stat(Path::new(&store_page_file_path(nb, pid))) else { continue };
        if len <= empty {
            continue;
        }
        if a.fingerprints.contains_key(&pid) && a.stats.get(&pid) == Some(&(len, mtime)) {
            continue;
        }
        out.insert(pid);
    }
    out
}

// ---- the source PDF ----

pub(crate) struct ZoteroMeta { // fork: Digest — the digest key needs the same source record
    pub(crate) title: String,
    pub(crate) authors: String,
    pub(crate) year: String,
    pub(crate) pdf_local_path: String,
}

/// `zotero_source.json` of a notebook directory, read leniently: the fields Ask uses.
pub(crate) fn read_zotero_meta(nb_dir: &Path) -> Option<ZoteroMeta> { // fork: Digest
    let path = nb_dir.join("zotero_source.json");
    let bytes = match bridge_read(path.to_str()?, 2 * 1024 * 1024) {
        Ok(Some(b)) => b,
        _ => return None,
    };
    let (toks, _) = crate::zotero_bridge::parse_json(&bytes)?;
    let s = |key: &str, max: usize| crate::zotero_bridge::jstr_strict(&bytes, &toks, 0, key, max).unwrap_or_default();
    let pdf = crate::zotero_bridge::jclean_path(&bytes, &toks, 0, "pdf_local_path", 1024).unwrap_or_default();
    Some(ZoteroMeta { title: s("title", 512), authors: s("authors", 256), year: s("year", 256), pdf_local_path: pdf })
}

pub(crate) fn nb_dir_of(nb: &NotebookInfo) -> Option<PathBuf> { // fork: Digest
    let mut d = String::new();
    (store_notebook_dir(nb.id.as_str(), &mut d, 600) == 0).then(|| PathBuf::from(d))
}

/// The Zotero path alone, as a plan reads it (a stat, no search).
pub(crate) fn zotero_pdf(nb: &NotebookInfo) -> Option<PathBuf> { // fork: Digest
    let m = read_zotero_meta(&nb_dir_of(nb)?)?;
    let p = PathBuf::from(&m.pdf_local_path);
    (!m.pdf_local_path.is_empty() && p.is_file()).then_some(p)
}

/// The notebook's source `file=sha256:..` record (source.ini), if it has one.
pub(crate) fn source_record(nb_dir: &Path) -> Option<crate::pdfimport::FileRecord> { // fork: Digest
    let (mut f, md) = open_read_nofollow(nb_dir.join("source.ini").to_str()?).ok()?;
    if !md.is_file() || md.len() > SOURCE_INI_MAX as u64 {
        return None;
    }
    let mut b = Vec::new();
    f.read_to_end(&mut b).ok()?;
    // (each line on its own, as bytes: a line that is no UTF-8 does not hide a record beside it)
    b.split(|&c| c == b'\n').filter_map(|l| std::str::from_utf8(l).ok()).find_map(|l| crate::pdfimport::file_record_parse(l.trim()))
}

/// Files of exactly `size` bytes under `dir`: depth at most FIND_DEPTH, at most FIND_ENTRIES directory entries
/// in all (`left` is what remains). Links are not followed.
fn files_of_size(dir: &Path, size: u64, depth: u32, left: &mut u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let Ok(md) = std::fs::symlink_metadata(e.path()) else { continue };
        if md.is_file() && md.len() == size {
            out.push(e.path());
        } else if md.is_dir() && depth < FIND_DEPTH {
            files_of_size(&e.path(), size, depth + 1, left, out);
        }
    }
}

/// SHA-256 of a file, hex, read in pieces. None on a read error.
pub(crate) fn file_sha256_hex(path: &Path) -> Option<String> { // fork: Digest
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = crate::sha256::Sha256::new();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(crate::sha256::sha256_hex(&h.finish()))
}

/// The file begins as a PDF does (`%PDF`). // fork: EPUB import
fn starts_pdf(p: &Path) -> bool {
    let mut b = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"%PDF"
}

/// The bytes of whole-book text an imported EPUB's Ask sends (epubtext.ini, capped), 0 for none. Cheap: one stat. // fork: EPUB import
fn book_text_bytes(nb: &NotebookInfo) -> u64 {
    nb_dir_of(nb).and_then(|d| std::fs::metadata(d.join(crate::epubtext::EPUBTEXT_FILE)).ok()).filter(|m| m.is_file()).map_or(0, |m| m.len().min(crate::epubtext::EPUB_ASK_TEXT_MAX as u64))
}

/// The PDF a notebook was made from: Zotero's `pdf_local_path` if that file exists; else the file matching
/// `source.ini`'s `file=sha256:<hash>:<size>:<key>` record, found by size and then SHA-256 under
/// `<store_root>/import/done/` and `docs_dir`. Reads whole files: call it from the job child only.
pub fn find_source_pdf(nb_dir: &Path, store_root: &Path, docs_dir: &Path) -> Option<PathBuf> {
    find_source_pdf_cached(nb_dir, store_root, docs_dir, None)
}

/// `find_source_pdf`, remembering the path the hash search found in `cache_file` (one line): a remembered
/// path is used again, with no search, while that file is still there with the recorded size.
pub fn find_source_pdf_cached(nb_dir: &Path, store_root: &Path, docs_dir: &Path, cache_file: Option<&Path>) -> Option<PathBuf> {
    // an imported EPUB's record names the EPUB, never to be sent as a PDF: its text layer goes instead (build_parts) // fork: EPUB import
    if nb_dir.join(crate::epubtext::EPUBTEXT_FILE).is_file() {
        return None;
    }
    if let Some(m) = read_zotero_meta(nb_dir) {
        let p = PathBuf::from(&m.pdf_local_path);
        if !m.pdf_local_path.is_empty() && p.is_file() {
            return Some(p);
        }
    }
    let rec = source_record(nb_dir)?;
    if let Some(f) = cache_file {
        let held = std::fs::read_to_string(f).ok().map(|t| PathBuf::from(t.trim())).filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == rec.size));
        if held.is_some() {
            return held;
        }
    }
    let mut left = FIND_ENTRIES;
    let mut cands = Vec::new();
    for root in [store_root.join("import").join("done"), docs_dir.to_path_buf()] {
        files_of_size(&root, rec.size, 0, &mut left, &mut cands);
    }
    // (only a PDF: the record of an imported EPUB names the EPUB, which is never sent as a PDF) // fork: EPUB import
    let found = cands.into_iter().filter(|c| starts_pdf(c)).find(|c| file_sha256_hex(c).is_some_and(|h| h == rec.sha256));
    if let (Some(f), Some(p)) = (cache_file, &found) {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, p.to_string_lossy().as_bytes());
    }
    found
}

// ---- the plan ----

/// The prices of `model` (also what the job's ledger charges a run by).
pub fn price_of(s: &AiSettings, model: &str) -> Prices {
    if let Some(p) = s.prices.get(model) {
        return *p;
    }
    // A model with no price listed is charged as the dearest one listed: an estimate must not be low.
    let dear = s.prices.values().copied().max_by(|a, b| (a.input_per_m + a.output_per_m).total_cmp(&(b.input_per_m + b.output_per_m)));
    dear.or_else(|| AiSettings::default().prices.values().copied().next()).unwrap_or(Prices { input_per_m: 0.75, output_per_m: 3.75, search_per_k: 14.0, free_searches: 5000 })
}

/// The model's name for a preset: its own, else the settings'.
pub fn model_for<'a>(p: &'a Preset, s: &'a AiSettings) -> &'a str {
    p.model.as_deref().unwrap_or(&s.model)
}

/// The cost of a request of `images` page pictures: `(images * 1120 + 1500)` input tokens and 3,000 output
/// tokens at the model's prices (searches are not in it).
pub fn estimate_cost(images: u32, p: &Preset, s: &AiSettings) -> f64 {
    let pr = price_of(s, model_for(p, s));
    (images as f64 * TOKENS_PER_IMAGE + TOKENS_FIXED) * pr.input_per_m / 1e6 + TOKENS_OUT * pr.output_per_m / 1e6
}

/// What a query reads and what it takes along. Cheap: it stats the page files (for new marks) and reads a few
/// small ini files, never a page file or a picture, so the sheet can call it for its cost line. The pages
/// with new marks are candidates here; `build_parts` confirms them.
pub fn plan_ask(nb: &NotebookInfo, at: i32, p: &Preset, pages: PagesSel, ctx: ContextLevel, s: &AiSettings, a: &NotebookAnswers) -> AskPlan {
    let book = Book::load(nb, a);
    let n = book.n();
    let at = at.clamp(0, (n - 1).max(0));
    let mut tix: Vec<i32> = Vec::new();
    if n > 0 {
        tix = match pages {
            PagesSel::ThisPage => vec![at],
            PagesSel::Section => book.section(at).map_or(vec![at], |(lo, hi)| book.plain_in(lo, hi)),
            PagesSel::NewMarks => {
                let new = new_mark_candidates(nb, a);
                (0..n).filter(|&i| new.contains(&book.ids[i as usize])).collect()
            }
        };
    }
    tix.sort_unstable();
    tix.dedup();
    // a target that is an answer page is a follow-up: the answers before it and the book page go along
    let followups: Vec<FollowUp> = tix.iter().filter(|&&i| a.answer_pages.contains_key(&book.ids[i as usize])).map(|&i| followup_of(&book, a, book.ids[i as usize])).collect();
    // the page the context is taken around: for a follow-up, the book page its chain ends in
    let centre = |i: i32| -> i32 { followups.iter().find(|f| f.target == book.ids[i as usize]).and_then(|f| f.chain.last()).filter(|&&p| !a.answer_pages.contains_key(&p)).and_then(|&p| book.index_of(p)).unwrap_or(i) };
    let source_pdf = zotero_pdf(nb);
    let want_whole_book = ctx == ContextLevel::WholeBook;
    let whole_book = if want_whole_book { source_pdf.clone() } else { None };
    // an imported EPUB's text is its whole book: no nearby pages stand in for it (fork: EPUB import)
    let text_bytes = if want_whole_book && whole_book.is_none() { book_text_bytes(nb) } else { 0 };
    let mut cix: Vec<i32> = Vec::new();
    // (the whole book with no known PDF reads the nearby pages instead, until the child finds one)
    if whole_book.is_none() && text_bytes == 0 {
        let by_section = (ctx == ContextLevel::Section).then(|| book.section(centre(at))).flatten();
        match by_section {
            Some((lo, hi)) => cix = book.plain_in(lo, hi),
            None => {
                for &t in &tix {
                    cix.extend(book.around(centre(t), s.nearby_radius as i32));
                }
            }
        }
    }
    // (the chain's pages are read with the whole book too: the PDF holds no earlier answer)
    for f in &followups {
        cix.extend(f.chain.iter().filter_map(|&p| book.index_of(p)));
    }
    cix.sort_unstable();
    cix.dedup();
    cix.retain(|i| !tix.contains(i));
    let mut est_images = tix.len() as u32 + cix.len() as u32;
    if whole_book.is_some() {
        // a PDF page is about half a picture's tokens
        est_images += (book.doc.iter().filter(|&&d| d).count() as u32).div_ceil(2);
    }
    AskPlan {
        targets: tix.iter().map(|&i| book.page_ref(i)).collect(),
        context_pages: cix.iter().map(|&i| book.page_ref(i)).collect(),
        whole_book,
        est_images,
        // (the book's text at about four bytes a token, so the sheet and the monthly cap see it)
        est_cost: estimate_cost(est_images, p, s) + (text_bytes as f64 / 4.0) * price_of(s, model_for(p, s)).input_per_m / 1e6,
        source_pdf,
        want_whole_book,
        confirm_new: pages == PagesSel::NewMarks,
        followups,
    }
}

/// What the follow-up question on the answer page `target` is about: `answer_chain` with the answer pages cut
/// to the nearest `FOLLOWUP_CHAIN_MAX`, the book page (the chain's last page when it is no answer page) kept
/// last, and the pages the notebook does not have left out.
fn followup_of(book: &Book, a: &NotebookAnswers, target: u32) -> FollowUp {
    let mut chain = answer_chain(a, target);
    let book_page = chain.last().copied().filter(|p| !a.answer_pages.contains_key(p));
    if book_page.is_some() {
        chain.pop();
    }
    chain.truncate(FOLLOWUP_CHAIN_MAX);
    chain.extend(book_page);
    chain.retain(|&p| book.index_of(p).is_some());
    FollowUp { target, chain }
}

/// What the Ask sheet may offer for a notebook, found without opening a page file: the section the page
/// `at` is in (first and last page index) and whether "Whole book" can work (a Zotero PDF that is there, or a
/// `file=` record in source.ini that the job's search can look for).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AskOptions {
    pub section: Option<(i32, i32)>,
    pub whole_book: bool,
    /// The notebook is a book (at least `digest_min_pages` document pages): the Digest level can be offered. // fork: Digest
    pub digest: bool,
}

pub fn ask_options(nb: &NotebookInfo, at: i32, a: &NotebookAnswers, digest_min_pages: u32) -> AskOptions {
    let book = Book::load(nb, a);
    let at = at.clamp(0, (book.n() - 1).max(0));
    let whole_book = zotero_pdf(nb).is_some() || nb_dir_of(nb).and_then(|d| source_record(&d)).is_some();
    let digest = crate::digest_plan::is_book(&book.doc, digest_min_pages); // fork: Digest
    AskOptions { section: book.section(at), whole_book, digest }
}

/// In the child, before `build_parts`: for a whole-book plan, finds the source PDF by hash when the Zotero
/// path did not give it, and sends the book instead of the nearby pages that stood in for it. Any other plan
/// is left alone (the search reads files): `build_parts_report_with` asks for the PDF only if the context
/// pictures turn out too big.
pub fn resolve_source_pdf(nb: &NotebookInfo, plan: &mut AskPlan, docs_dir: &Path) {
    resolve_source_pdf_cached(nb, plan, docs_dir, None)
}

/// `resolve_source_pdf` with `find_source_pdf_cached`'s path memory.
pub fn resolve_source_pdf_cached(nb: &NotebookInfo, plan: &mut AskPlan, docs_dir: &Path, cache_file: Option<&Path>) {
    if plan.source_pdf.is_none() && plan.want_whole_book {
        plan.source_pdf = source_pdf_of(nb, docs_dir, cache_file);
    }
    if plan.want_whole_book && plan.whole_book.is_none() && plan.source_pdf.is_some() {
        plan.whole_book = plan.source_pdf.clone();
        // (the nearby pages stood in for the book; a follow-up's chain is not in the PDF and stays)
        let chain: Vec<u32> = plan.followups.iter().flat_map(|f| f.chain.iter().copied()).collect();
        plan.context_pages.retain(|r| chain.contains(&r.page_id));
    }
}

/// The source PDF of `nb` (Zotero's path, or the hash search under the import folder and `docs_dir`).
pub fn source_pdf_of(nb: &NotebookInfo, docs_dir: &Path, cache_file: Option<&Path>) -> Option<PathBuf> {
    find_source_pdf_cached(&nb_dir_of(nb)?, Path::new(&store_root()), docs_dir, cache_file)
}

// ---- pictures ----

/// A page as the owner sees it (and the ink fingerprint of the page as read), 8-bit grey, with the strokes the answers record cover drawn at grey 170.
/// Erase strokes go to both passes, so they cut whichever ink they cut on the page.
fn render_grey(nb: &NotebookInfo, index: i32, a: &NotebookAnswers, dpi: f32) -> Result<(Vec<u8>, i32, i32, u64), String> {
    let mut p: Option<Box<Page>> = None;
    if store_read_page(nb, index, &mut p) != 0 {
        return Err(format!("page {} cannot be read", index + 1));
    }
    let Some(mut p) = p else { return Err(format!("page {} cannot be read", index + 1)) };
    if p.w < 1 || p.h < 1 || p.w > 6000 || p.h > 6000 {
        return Err(format!("page {} has an unusable size", index + 1));
    }
    let pid = nb.page_ids[index as usize];
    let fp = ink_fingerprint(&p);
    let (w, h) = (p.w, p.h);
    let whole = Rect { x: 0, y: 0, w, h };
    let answered: Vec<bool> = p.strokes.iter().map(|s| !stroke_is_erase(s) && stroke_is_answered(a, pid, stroke_box_k(s.bbox, w, h))).collect();
    let mut c = Canvas::default();
    if canvas_init(&mut c, w, h) != 0 {
        return Err("no memory for a page".to_string());
    }
    if !answered.contains(&true) {
        page_render_layers(&mut c, &p, whole, dpi, PAGE_LAYER_ALL);
        let px = std::mem::take(&mut c.px);
        return Ok((paint_prompt_boxes(px, w, h, a, pid, dpi), w, h, fp));
    }
    // paper and unanswered ink, then the answered ink alone on white, laid over as grey
    let all = std::mem::take(&mut p.strokes);
    let mut other = (*p).clone();
    for (s, &ans) in all.iter().zip(&answered) {
        if !ans {
            other.strokes.push(s.clone());
        }
        if ans || stroke_is_erase(s) {
            p.strokes.push(s.clone());
        }
    }
    drop(all);
    page_render_layers(&mut c, &other, whole, dpi, PAGE_LAYER_ALL);
    let mut ink = Canvas::default();
    if canvas_init(&mut ink, w, h) != 0 {
        return Err("no memory for a page".to_string());
    }
    page_render_layers(&mut ink, &p, whole, dpi, PAGE_LAYER_INK);
    let mut px = std::mem::take(&mut c.px);
    for (o, &i) in px.iter_mut().zip(&ink.px) {
        let cover = 255 - i as u32;
        let grey = 255 - cover * (255 - ANSWERED_GREY) / 255;
        *o = (*o).min(grey as u8);
    }
    Ok((paint_prompt_boxes(px, w, h, a, pid, dpi), w, h, fp))
}

/// The page's paper/background alone, 8-bit grey, with no strokes, prompt boxes or other overlays: the book
/// digest sends the same picture of a page from every notebook on a PDF, whatever its owner wrote. // fork: Digest
pub fn render_paper_grey(nb: &NotebookInfo, index: i32, dpi: f32) -> Result<(Vec<u8>, i32, i32), String> {
    let mut p: Option<Box<Page>> = None;
    if store_read_page(nb, index, &mut p) != 0 {
        return Err(format!("page {} cannot be read", index + 1));
    }
    let Some(p) = p else { return Err(format!("page {} cannot be read", index + 1)) };
    if p.w < 1 || p.h < 1 || p.w > 6000 || p.h > 6000 {
        return Err(format!("page {} has an unusable size", index + 1));
    }
    let (w, h) = (p.w, p.h);
    let mut c = Canvas::default();
    if canvas_init(&mut c, w, h) != 0 {
        return Err("no memory for a page".to_string());
    }
    page_render_layers(&mut c, &p, Rect { x: 0, y: 0, w, h }, dpi, PAGE_LAYER_PAPER);
    Ok((c.px, w, h))
}

/// `px` (a w x h grey page) with the page's prompt boxes drawn on it, each new-style (not asked, and with no
/// corner tag: it would hide handwriting) with a bold `PROMPT <id>` label about 2.5 mm high on a white fill
/// just above its top-left corner, below the box when there is no room above, left of it when there is none
/// below either, right of it as the last choice, never inside it: the text part names the boxes by these
/// numbers. (A box that fills the page leaves no room at all: its label is cut off at the left edge.) Boxes are
/// overlays, not ink, so they are drawn on the final pixels, over the greyed answered ink. Every query's
/// pictures get them.
fn paint_prompt_boxes(px: Vec<u8>, w: i32, h: i32, a: &NotebookAnswers, page_id: u32, dpi: f32) -> Vec<u8> { // fork: Ask
    let boxes = prompts_on_page(&a.prompts, page_id);
    if boxes.is_empty() {
        return px;
    }
    let mut c = Canvas { px, w, h, stride: w, clip: Rect { x: 0, y: 0, w, h } };
    let lh = (mm_to_px(PROMPT_LABEL_MM, dpi).round() as i32).max(8);
    for b in boxes {
        let k = b.box_k;
        let (x0, y0) = (k[0] as i32 * w / 1000, k[1] as i32 * h / 1000);
        let (x1, y1) = (k[2] as i32 * w / 1000, k[3] as i32 * h / 1000);
        let r = Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1));
        prompt_box_paint(&mut c, r, false, false, dpi);
        let label = format!("PROMPT {}", b.id);
        let size = lh as f32 * 0.8;
        let lw = font_measure(FontFace::Bold, size, &label) + lh / 2;
        let x_in = x0.min(w - lw).max(0);
        let y_in = y0.min(h - lh).max(0);
        let at = if y0 - lh >= 0 {
            Rect::new(x_in, y0 - lh, lw, lh)
        } else if y1 + lh <= h {
            Rect::new(x_in, y1, lw, lh)
        } else if x0 - lw >= 0 {
            Rect::new(x0 - lw, y_in, lw, lh)
        } else if x1 + lw <= w {
            Rect::new(x1, y_in, lw, lh)
        } else {
            Rect::new(x0 - lw, y_in, lw, lh)
        };
        canvas_fill(&mut c, at, 255);
        font_draw_centered(&mut c, FontFace::Bold, size, at, &label, 0);
    }
    c.px
}

/// `src` (sw x sh) averaged down to dw x dh: each pixel the mean of the box of source pixels it covers.
pub(crate) fn resize_gray(src: &[u8], sw: i32, sh: i32, dw: i32, dh: i32) -> Vec<u8> { // fork: Digest
    let (sw, sh, dw, dh) = (sw as i64, sh as i64, dw as i64, dh as i64);
    let mut out = Vec::with_capacity((dw * dh) as usize);
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
            let mut sum = 0u64;
            for j in y0..y1 {
                let row = (j * sw) as usize;
                sum += src[row + x0 as usize..row + x1 as usize].iter().map(|&v| v as u64).sum::<u64>();
            }
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            out.push(((sum + n / 2) / n) as u8);
        }
    }
    out
}

struct Img {
    r: PageRef,
    target: bool,
    full: PathBuf,
    cur: PathBuf,
    bytes: u64,
    w: i32,
    h: i32,
}

/// `img` written again `tw` px wide (never wider than it is), from its full-size file.
fn downscale(img: &mut Img, tw: i32, work: &Path, k: usize) -> Result<(), String> {
    if tw >= img.w && img.cur == img.full {
        return Ok(());
    }
    let data = std::fs::read(&img.full).map_err(|e| format!("cannot read a page picture: {e}"))?;
    let mut pic = BgPicture { px: Vec::new(), w: 0, h: 0, ch: 0 };
    let mut why = "";
    if bgimage_decode(&data, &mut pic, &mut why) != 0 || pic.ch != 1 {
        return Err("cannot decode a page picture".to_string());
    }
    let tw = tw.min(pic.w).max(1);
    let th = ((pic.h as i64 * tw as i64 + pic.w as i64 / 2) / pic.w as i64).max(1) as i32;
    let small = resize_gray(&pic.px, pic.w, pic.h, tw, th);
    let png = encode_png_gray(&small, tw, th);
    if png.is_empty() {
        return Err("cannot encode a page picture".to_string());
    }
    let path = work.join(format!("ask-{}-w{}.png", k + 1, tw));
    std::fs::write(&path, &png).map_err(|e| format!("cannot write a page picture: {e}"))?;
    if img.cur != img.full && img.cur != path {
        let _ = std::fs::remove_file(&img.cur);
    }
    img.cur = path;
    img.bytes = png.len() as u64;
    img.w = tw;
    img.h = th;
    Ok(())
}

fn remove_files(i: &Img) {
    let _ = std::fs::remove_file(&i.cur);
    let _ = std::fs::remove_file(&i.full);
}

/// How big one inline request may be, and how narrow a page picture may be made to fit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineBudget {
    pub max_bytes: u64,
    pub min_width: i32,
}

impl Default for InlineBudget {
    fn default() -> Self {
        InlineBudget { max_bytes: INLINE_MAX_BYTES, min_width: MIN_WIDTH_PX }
    }
}

/// The request's parts, in order: one text part (the notebook, the Zotero title, which image is which
/// page), the PDF when one goes along, then the page pictures (the pages to answer, then the context).
/// An empty list means a search for new marks found none (`build_parts_report` says which pages to record).
/// Runs in the child only.
pub fn build_parts(nb: &NotebookInfo, plan: &AskPlan, p: &Preset, a: &NotebookAnswers, work: &Path) -> Result<Vec<Part>, String> {
    build_parts_with(nb, plan, p, a, work, &InlineBudget::default())
}

/// `build_parts` with another size limit (the tests').
pub fn build_parts_with(nb: &NotebookInfo, plan: &AskPlan, p: &Preset, a: &NotebookAnswers, work: &Path, budget: &InlineBudget) -> Result<Vec<Part>, String> {
    build_parts_report(nb, plan, p, a, work, budget).map(|b| b.parts)
}

/// The ink fingerprint of a page as the file has it now.
fn read_fingerprint(nb: &NotebookInfo, index: i32) -> Result<u64, String> {
    let mut p: Option<Box<Page>> = None;
    if store_read_page(nb, index, &mut p) != 0 {
        return Err(format!("page {} cannot be read", index + 1));
    }
    p.map(|p| ink_fingerprint(&p)).ok_or_else(|| format!("page {} cannot be read", index + 1))
}

/// `build_parts`, and what to record. For a plan of pages with new marks (`confirm_new`), each candidate
/// with a recorded fingerprint is read first and, when its ink is what was recorded, left out and listed in
/// `confirmed` (only its file's stat had changed: compaction, say). When no target is left that way, this is
/// `Ok` with no parts, nothing in `sent` and the pages in `confirmed`. The caller records `sent` and
/// `confirmed` (`record_page`) once the answer is in, or at once when nothing was sent.
///
/// While the pictures are over `budget.max_bytes` it takes these steps in turn, logging each: it makes
/// every picture narrower (down to `min_width`); it replaces the context pictures with the source PDF,
/// when one is known; it drops the context pages farthest from a page to answer, one at a time. A
/// `Part::Pdf` counts as 0 bytes here: the job uploads a PDF that would push the inline total over the
/// limit (a whole book always) and swaps it for a `Part::FileUri`.
pub fn build_parts_report(nb: &NotebookInfo, plan: &AskPlan, p: &Preset, a: &NotebookAnswers, work: &Path, budget: &InlineBudget) -> Result<BuiltParts, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    build_parts_report_with(nb, plan, p, a, work, budget, &|| None, &today_utc(now))
}

/// `YYYY-MM-DD` (UTC) of a Unix time.
pub fn today_utc(now: i64) -> String {
    send_utc_iso(now).chars().take(10).collect()
}

/// Longest quote kept in the already-answered list, and the length of the whole list, in characters.
const ANSWERED_QUOTE_MAX: usize = 80;
const ANSWERED_LIST_MAX: usize = 1500;

/// A recorded quote on one line, without double quotes, cut to `ANSWERED_QUOTE_MAX` characters.
fn clean_quote(q: &str) -> String {
    let one: String = q.split_whitespace().collect::<Vec<_>>().join(" ").replace('"', "'");
    if one.chars().count() <= ANSWERED_QUOTE_MAX {
        return one;
    }
    let mut cut: String = one.chars().take(ANSWERED_QUOTE_MAX - 1).collect();
    cut.push('\u{2026}');
    cut
}

/// `build_parts_report`, with `find_pdf` asked for the source PDF when the plan has none and the context
/// pictures do not fit (step 2), so a search that reads files runs only then. `today` (`YYYY-MM-DD`, UTC) is
/// the date the text part opens with: the model has no clock, and "recent" depends on it.
pub fn build_parts_report_with(nb: &NotebookInfo, plan: &AskPlan, p: &Preset, a: &NotebookAnswers, work: &Path, budget: &InlineBudget, find_pdf: &dyn Fn() -> Option<PathBuf>, today: &str) -> Result<BuiltParts, String> {
    let stat_of = |r: &PageRef| nb.page_ids.get(r.index.max(0) as usize).and_then(|&pid| file_stat(Path::new(&store_page_file_path(nb, pid))));
    // the targets that are really new (stat before the read: a page that changes meanwhile then differs
    // from this stat next time)
    let mut targets: Vec<(&PageRef, Option<(u64, i64)>)> = Vec::new();
    let mut confirmed: Vec<SentPage> = Vec::new();
    for r in &plan.targets {
        let stat = stat_of(r);
        if let (true, Some(&recorded)) = (plan.confirm_new, a.fingerprints.get(&r.page_id)) {
            if recorded == read_fingerprint(nb, r.index)? {
                qlog!("ask: page %d has the ink already answered; left out", r.index + 1);
                let (len, mtime) = stat.unwrap_or((0, 0));
                confirmed.push(SentPage { page_id: r.page_id, fingerprint: recorded, len, mtime });
                continue;
            }
        }
        targets.push((r, stat));
    }
    if targets.is_empty() {
        if plan.confirm_new {
            return Ok(BuiltParts { parts: Vec::new(), sent: Vec::new(), confirmed, context_sent: Vec::new(), prompt_ids: Vec::new() });
        }
        return Err(ERR_NO_PAGES.to_string());
    }
    std::fs::create_dir_all(work).map_err(|e| format!("cannot make the work folder: {e}"))?;
    let dpi = store_dpi();
    let mut imgs: Vec<Img> = Vec::new();
    let mut sent: Vec<SentPage> = Vec::new();
    let all = targets.iter().map(|(r, st)| (*r, Some(*st))).chain(plan.context_pages.iter().map(|r| (r, None)));
    for (r, target_stat) in all {
        let target = target_stat.is_some();
        let (px, w, h, fp) = render_grey(nb, r.index, a, dpi)?;
        let png = encode_png_gray(&px, w, h);
        if png.is_empty() {
            return Err("cannot encode a page picture".to_string());
        }
        let k = imgs.len();
        let path = work.join(format!("ask-{}.png", k + 1));
        std::fs::write(&path, &png).map_err(|e| format!("cannot write a page picture: {e}"))?;
        imgs.push(Img { r: r.clone(), target, full: path.clone(), cur: path, bytes: png.len() as u64, w, h });
        if let Some(stat) = target_stat {
            let (len, mtime) = stat.unwrap_or((0, 0));
            sent.push(SentPage { page_id: r.page_id, fingerprint: fp, len, mtime });
        }
    }
    let total = |v: &[Img]| v.iter().map(|i| i.bytes).sum::<u64>();
    let mut pdf_for_context: Option<PathBuf> = None;
    qlog!("ask: %d page pictures, %u bytes inline", imgs.len() as i32, total(&imgs) as u32);

    // 1. narrower pictures
    if total(&imgs) > budget.max_bytes {
        let w0 = imgs.iter().map(|i| i.w).max().unwrap_or(0);
        let mut tiers = Vec::new();
        for tw in [w0 * 4 / 5, budget.min_width] {
            if tw >= budget.min_width && tw < w0 && !tiers.contains(&tw) {
                tiers.push(tw);
            }
        }
        for tw in tiers {
            for (k, img) in imgs.iter_mut().enumerate() {
                downscale(img, tw, work, k)?;
            }
            qlog!("ask: page pictures made %d px wide: %u bytes", tw, total(&imgs) as u32);
            if total(&imgs) <= budget.max_bytes {
                break;
            }
        }
    }
    // 2. the context as the source PDF
    if total(&imgs) > budget.max_bytes && plan.whole_book.is_none() && imgs.iter().any(|i| !i.target) {
        if let Some(pdf) = plan.source_pdf.clone().or_else(find_pdf) {
            for gone in imgs.iter().filter(|i| !i.target) {
                remove_files(gone);
            }
            imgs.retain(|i| i.target);
            pdf_for_context = Some(pdf);
            qlog!("ask: context pages replaced by the source PDF (%u bytes inline)", total(&imgs) as u32);
        }
    }
    // 3. fewer context pages, the farthest first
    while total(&imgs) > budget.max_bytes {
        let near = |i: &Img| targets.iter().map(|(t, _)| (t.index - i.r.index).abs()).min().unwrap_or(0);
        let Some(at) = imgs.iter().enumerate().filter(|(_, i)| !i.target).max_by_key(|(_, i)| near(i)).map(|(k, _)| k) else {
            return Err("the pages are too big to send in one request".to_string());
        };
        let gone = imgs.remove(at);
        remove_files(&gone);
        qlog!("ask: dropped the context page %d (%u bytes inline)", gone.r.index + 1, total(&imgs) as u32);
    }

    // the text part, now that it is known what goes along
    let mut text = format!("Today's date is {today}.\n");
    text.push_str(&format!("Notebook: \"{}\".", nb.name.as_str()));
    if let Some(m) = nb_dir_of(nb).and_then(|d| read_zotero_meta(&d)) {
        if !m.title.is_empty() {
            text.push_str(&format!(" Source: \"{}\"", m.title));
            if !m.authors.is_empty() {
                text.push_str(&format!(" by {}", m.authors));
            }
            if !m.year.is_empty() {
                text.push_str(&format!(" ({})", m.year));
            }
            text.push('.');
        }
    }
    text.push('\n');
    let book_pdf = plan.whole_book.as_ref().or(pdf_for_context.as_ref());
    if plan.whole_book.is_some() {
        text.push_str("The attached PDF is the whole source book. Its page numbers are the book's own, not the notebook's.\n");
    } else if pdf_for_context.is_some() {
        text.push_str("The attached PDF is the source book, for context. Its page numbers are the book's own, not the notebook's.\n");
    }
    // an imported EPUB has no PDF: its text layer is the whole book (capped: EPUB_ASK_TEXT_MAX) // fork: EPUB import
    let book_text = if plan.want_whole_book && book_pdf.is_none() { nb_dir_of(nb).and_then(|d| crate::epubtext::whole_text(&d.to_string_lossy())) } else { None };
    if book_text.is_some() {
        text.push_str("The whole source book's text follows at the end, from the imported EPUB; [Page N] marks the notebook's page N.\n");
    }
    for (k, i) in imgs.iter().enumerate() {
        text.push_str(&format!("Image {} is {}{}.\n", k + 1, i.r.label, if i.target { "" } else { " (context)" }));
    }
    // a follow-up: the printed text of the answer page is an earlier answer, not the reader's writing (said
    // for a query that answers marks only: a page-output query makes no answer to a mark)
    let label_of = |pid: u32| plan.targets.iter().chain(&plan.context_pages).find(|r| r.page_id == pid).map(|r| r.label.as_str());
    for f in plan.followups.iter().filter(|_| p.output == OutputKind::Marks) {
        let Some(me) = imgs.iter().find(|i| i.target && i.r.page_id == f.target) else { continue };
        let book_page = f.chain.last().filter(|&&p| !a.answer_pages.contains_key(&p)).copied();
        let earlier: Vec<&str> = f.chain.iter().filter(|&&p| Some(p) != book_page).filter_map(|&p| label_of(p)).collect();
        text.push_str(&format!("{} is an answer page Grimoire printed: its printed text is an earlier answer. The reader's pen marks on it are follow-up questions about that answer", me.r.label));
        if let Some(book_label) = book_page.and_then(label_of) {
            text.push_str(&format!(", which is about {book_label}"));
        }
        if !earlier.is_empty() {
            text.push_str(&format!(", after the earlier answers on {}", earlier.join(", ")));
        }
        text.push_str(". Answer them like other marks.\n");
    }
    // prompt boxes on the pages to answer: a handwritten query follows the ones not asked yet (the boxes
    // are listed with their place so a box's own answer can be anchored to it); any other query is told
    // to leave the handwriting inside them alone
    let mut prompt_ids = Vec::new();
    let handwritten = p.id == HANDWRITTEN_ID;
    let mut boxed = false;
    for i in imgs.iter().filter(|i| i.target) {
        for b in prompts_on_page(&a.prompts, i.r.page_id) {
            boxed = true;
            if !handwritten {
                continue;
            }
            if b.asked {
                text.push_str(&format!("PROMPT {} on {} was already followed: skip it.\n", b.id, i.r.label));
            } else {
                let k = b.box_k;
                text.push_str(&format!("PROMPT {} on {} is at [ymin, xmin, ymax, xmax] = [{}, {}, {}, {}]: follow the handwritten instruction inside it.\n", b.id, i.r.label, k[1], k[0], k[3], k[2]));
                prompt_ids.push(b.id);
            }
        }
    }
    if boxed && !handwritten {
        text.push_str("Handwriting inside the dashed boxes labelled PROMPT is an instruction for another query: do not answer it.\n");
    }
    if p.output == OutputKind::Marks {
        // which images hold the marks to answer, and what was answered already (the greying alone is not enough:
        // a mark the model's box only partly covered leaves some of its ink black)
        let targets: Vec<&str> = imgs.iter().filter(|i| i.target).map(|i| i.r.label.as_str()).collect();
        text.push_str(&format!("Answer marks only on: {}.", targets.join(", ")));
        if imgs.iter().any(|i| !i.target) {
            text.push_str(" The other images are context only \u{2014} do not answer marks on them.");
        }
        text.push('\n');
        let mut room = ANSWERED_LIST_MAX;
        for i in &imgs {
            let quotes: Vec<String> = a.items.iter().filter(|it| it.page_id == i.r.page_id).map(|it| clean_quote(&it.quote)).filter(|q| !q.is_empty()).collect();
            let (mut shown, mut line) = (0, format!("Already answered on p.{} (do not answer again): ", i.r.index + 1));
            for q in &quotes {
                let piece = format!("\"{q}\"");
                if room < piece.chars().count() {
                    break;
                }
                room -= piece.chars().count();
                line.push_str(if shown == 0 { "" } else { "; " });
                line.push_str(&piece);
                shown += 1;
            }
            if shown > 0 {
                line.push_str(".\n");
                text.push_str(&line);
            }
        }
    }
    if let Some(mut t) = book_text {
        if t.len() > crate::epubtext::EPUB_ASK_TEXT_MAX {
            let mut cut = crate::epubtext::EPUB_ASK_TEXT_MAX;
            while !t.is_char_boundary(cut) {
                cut -= 1;
            }
            t.truncate(cut);
        }
        text.push_str("\n--- The source book ---\n");
        text.push_str(&t);
    }
    let mut parts = vec![Part::Text(text)];
    if let Some(pdf) = book_pdf {
        parts.push(Part::Pdf(pdf.clone()));
    }
    for i in &imgs {
        parts.push(Part::Png(i.cur.clone()));
    }
    // (the full-size files a smaller picture replaced are not sent)
    for i in &imgs {
        if i.cur != i.full {
            let _ = std::fs::remove_file(&i.full);
        }
    }
    let context_sent = imgs.iter().filter(|i| !i.target).map(|i| i.r.page_id).collect();
    Ok(BuiltParts { parts, sent, confirmed, context_sent, prompt_ids })
}

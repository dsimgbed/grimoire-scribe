//! Anki review (fork): a note's info fields assembled into one HTML document and the paged [`InfoSheet`].
//!
//! `CardView.info` carries the note's non-card reference fields (name, HTML) — for example a long
//! "Background Info" or "Grammar" field. This module turns them into a single HTML document
//! ([`info_html`]) with Wikipedia-style footnote marks stripped ([`strip_footnote_marks`]), picks
//! the sheet's title ([`info_title`]), and displays the resulting pages in [`InfoSheet`] via
//! [`crate::anki_card::card_layout`] and [`crate::anki_card::card_page`].

use crate::anki_card::{card_layout, card_page};
use crate::picwork::PicPool;
use crate::prelude::*;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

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

// ---- the Info sheet ----

const I_BACK: i32 = 1;
const I_PREV: i32 = 2;
const I_NEXT: i32 = 3;

/// What a tap, page turn or poll on the Info sheet asks of the review screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IsResult {
    #[default]
    None,
    Close,
    Changed,
}

struct PageReady {
    page: usize,
    pages: usize,
    pic: Canvas,
}

fn worker(fields: Vec<(String, String)>, media_dir: PathBuf, w: i32, h: i32, rx: Receiver<usize>, tx: Sender<PageReady>) {
    let html = info_html(&fields);
    let mut pool = PicPool::new();
    let laid = card_layout(&html, &media_dir, w, h, &mut pool);
    let first = card_page(&laid, 0);
    let pages = first.pages.max(1);
    let pic = Canvas {
        px: first.gray,
        w: first.w,
        h: first.h,
        stride: first.w,
        clip: Rect { x: 0, y: 0, w: first.w, h: first.h },
    };
    if tx.send(PageReady { page: 0, pages, pic }).is_err() {
        return;
    }
    while let Ok(mut want) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            want = newer;
        }
        let p = card_page(&laid, want);
        let pages = p.pages.max(1);
        let pic = Canvas {
            px: p.gray,
            w: p.w,
            h: p.h,
            stride: p.w,
            clip: Rect { x: 0, y: 0, w: p.w, h: p.h },
        };
        if tx.send(PageReady { page: want.min(pages - 1), pages, pic }).is_err() {
            return;
        }
    }
}

/// Paged, read-only sheet over the review screen showing a card's extra info fields.
/// Lays out `info_html(fields)` once on a background thread (with its own `PicPool`) and renders pages on request.
#[derive(Default)]
pub struct InfoSheet {
    pub open: bool,
    rect: Rect,
    area: Rect,
    body: Rect,
    title: String,
    page: usize,
    pages: usize,
    laid_ready: bool,
    current: Option<(usize, Canvas)>,
    ctrls: Vec<(i32, Rect)>,
    req_tx: Option<Sender<usize>>,
    res_rx: Option<Receiver<PageReady>>,
    dpi: f32,
}

impl InfoSheet {
    /// Opens the sheet over `area` and lays out `fields` on its worker thread.
    pub fn open(&mut self, area: Rect, dpi: f32, fields: Vec<(String, String)>, media_dir: PathBuf) {
        self.close();
        self.open = true;
        self.dpi = dpi;
        self.title = info_title(&fields);
        self.pages = 1;
        self.layout(area);
        let (w, h) = (self.body.w.max(200), self.body.h.max(200));
        let (rtx, rrx) = channel::<usize>();
        let (stx, srx) = channel::<PageReady>();
        let ok = std::thread::Builder::new()
            .name("anki-info-load".into())
            .spawn(move || worker(fields, media_dir, w, h, rrx, stx))
            .is_ok();
        if ok {
            self.req_tx = Some(rtx);
            self.res_rx = Some(srx);
        } else {
            self.close();
        }
    }

    /// Shuts the sheet; dropping the channels ends the worker thread.
    pub fn close(&mut self) {
        *self = InfoSheet::default();
    }

    pub fn rect(&self) -> Rect {
        if self.open {
            self.rect
        } else {
            RECT_EMPTY
        }
    }

    /// The sheet's controls: `(id, rect)`.
    pub fn controls(&self) -> &[(i32, Rect)] {
        &self.ctrls
    }

    /// `"back"`, `"prev"`, `"next"`: the control's id.
    pub fn id_of(name: &str) -> Option<i32> {
        Some(match name {
            "back" => I_BACK,
            "prev" => I_PREV,
            "next" => I_NEXT,
            _ => return None,
        })
    }

    /// The centre of a control by its name.
    pub fn point(&self, name: &str) -> Option<(f32, f32)> {
        let id = Self::id_of(name)?;
        self.ctrls
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, r)| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32))
    }

    fn layout(&mut self, area: Rect) {
        self.area = area;
        let m = ui_px(30.0);
        self.rect = rect_inflate(area, -m);
        let inner = ui_sheet_inner(self.rect, true);
        let min_hit = mm_to_px(9.0, self.dpi.max(72.0)).round() as i32;
        let bh = ui_px(120.0).max(min_hit);
        let gap = ui_px(16.0);
        let btn_row = Rect { x: inner.x, y: inner.y + inner.h - bh, w: inner.w, h: bh };
        self.body = Rect { x: inner.x, y: inner.y, w: inner.w, h: (btn_row.y - gap - inner.y).max(0) };
        self.ctrls.clear();
        let back_w = ui_px(280.0).max(min_hit).min(btn_row.w);
        self.ctrls.push((I_BACK, Rect { x: btn_row.x, y: btn_row.y, w: back_w, h: btn_row.h }));
        if self.pages > 1 {
            let nav_w = ui_px(180.0).max(min_hit);
            let mid_w = ui_px(180.0).min((btn_row.w - back_w - 2 * nav_w - gap).max(ui_px(80.0)));
            let right = btn_row.x + btn_row.w;
            let next_r = Rect { x: right - nav_w, y: btn_row.y, w: nav_w, h: btn_row.h };
            let prev_r = Rect { x: next_r.x - mid_w - nav_w, y: btn_row.y, w: nav_w, h: btn_row.h };
            self.ctrls.push((I_PREV, prev_r));
            self.ctrls.push((I_NEXT, next_r));
        }
    }

    /// A tap on control `id`.
    pub fn tap(&mut self, id: i32) -> IsResult {
        if !self.open {
            return IsResult::None;
        }
        match id {
            I_BACK => IsResult::Close,
            I_PREV => self.turn(-1),
            I_NEXT => self.turn(1),
            _ => IsResult::None,
        }
    }

    /// Turns the Info sheet by `delta` pages (from the pager buttons or page-turn gestures/keys).
    pub fn turn(&mut self, delta: i32) -> IsResult {
        if !self.open || !self.laid_ready || self.pages <= 1 || delta == 0 {
            return IsResult::None;
        }
        let next = (self.page as i32 + delta).clamp(0, self.pages as i32 - 1) as usize;
        if next == self.page {
            return IsResult::None;
        }
        self.page = next;
        if let Some(tx) = &self.req_tx {
            let _ = tx.send(next);
        }
        IsResult::None
    }

    /// Collects rendered pages from the worker thread.
    pub fn poll(&mut self) -> IsResult {
        if !self.open {
            return IsResult::None;
        }
        let mut stored = false;
        while let Some(res) = self.res_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.pages = res.pages.max(1);
            self.page = self.page.min(self.pages - 1);
            self.laid_ready = true;
            if res.page == self.page || self.current.is_none() {
                self.current = Some((res.page, res.pic));
                stored = true;
            }
        }
        if stored {
            self.layout(self.area);
            IsResult::Changed
        } else {
            IsResult::None
        }
    }

    /// `"page"` (1-based), `"pages"`, `"title"`, `"ready"` (0/1).
    pub fn probe(&self, key: &str) -> Option<String> {
        Some(match key {
            "page" => (self.page + 1).to_string(),
            "pages" => self.pages.to_string(),
            "title" => self.title.clone(),
            "ready" => u8::from(self.current.as_ref().is_some_and(|(p, _)| *p == self.page)).to_string(),
            _ => return None,
        })
    }

    /// Draws the sheet where `r` meets it; `pressed` is the control a finger is on now.
    pub fn draw(&self, c: &mut Canvas, r: Rect, pressed: Option<Rect>) {
        if !self.open || !rect_overlaps(r, self.rect) {
            return;
        }
        let clip = c.clip;
        canvas_set_clip(c, r);
        let _inner = ui_sheet(c, self.rect, &self.title);
        if let Some((_, pic)) = &self.current {
            let bw = pic.w.min(self.body.w);
            let bh = pic.h.min(self.body.h);
            if bw > 0 && bh > 0 {
                canvas_blit(c, pic, Rect { x: 0, y: 0, w: bw, h: bh }, self.body.x, self.body.y);
            }
        } else {
            // TRANSLATORS: shown in the Anki card info sheet while its pages are being laid out (about 600 px at 44 px).
            let loading = tr("Loading...");
            ui_text(
                c,
                FontFace::Regular,
                ui_text_size(),
                ui_text_size() * 0.7,
                Rect { y: self.body.y + ui_px(40.0), h: ui_px(120.0), ..self.body },
                loading,
                1,
                true,
                0,
            );
        }
        for (id, rr) in &self.ctrls {
            if *id == I_BACK {
                let style = if pressed == Some(*rr) { ButtonStyle::Selected } else { ButtonStyle::Primary };
                // TRANSLATORS: a button of the Anki card info sheet (about 280 px at 44 px): closes the sheet and returns to the card.
                let back = tr("Back");
                ui_button(c, *rr, IconKind::None, back, style);
            }
        }
        if self.pages > 1 {
            let p = self.ctrls.iter().find(|(i, _)| *i == I_PREV);
            let n = self.ctrls.iter().find(|(i, _)| *i == I_NEXT);
            if let (Some((_, pr)), Some((_, nr))) = (p, n) {
                let prev_on = self.page > 0;
                let next_on = self.page + 1 < self.pages;
                let prev_st = if !prev_on {
                    ButtonStyle::Disabled
                } else if pressed == Some(*pr) {
                    ButtonStyle::Selected
                } else {
                    ButtonStyle::Plain
                };
                let next_st = if !next_on {
                    ButtonStyle::Disabled
                } else if pressed == Some(*nr) {
                    ButtonStyle::Selected
                } else {
                    ButtonStyle::Plain
                };
                ui_button(c, *pr, IconKind::Prev, "", prev_st);
                ui_button(c, *nr, IconKind::Next, "", next_st);
                let small = ui_small_size();
                let mid = Rect { x: pr.x + pr.w, y: pr.y, w: (nr.x - pr.x - pr.w).max(0), h: pr.h };
                ui_text(
                    c,
                    FontFace::Regular,
                    small,
                    small * 0.7,
                    mid,
                    &cformat!("%d/%d", (self.page + 1) as i32, self.pages as i32),
                    1,
                    true,
                    0,
                );
            }
        }
        c.clip = clip;
    }
}

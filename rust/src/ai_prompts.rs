//! Ask: prompt boxes. A prompt box is a dashed rectangle the reader draws on a page to say "ask about
//! this": an overlay, not ink, kept per notebook beside the answer state in `<ai_dir>/prompts/<nb_id>.ini`.
//! This is the store (load, save, add, remove, hit test) and the one painting helper the screen and the
//! page pictures share. Boxes are in the same 0..=1000 page units as the answer marks' boxes.
//! Design: docs/superpowers/specs/2026-12-02-ask-prompt-boxes-design.md.

use crate::ai_answers::{clamp_box, hex_decode, hex_encode};
use crate::canvas::*;
use crate::font::{font_draw_centered, FontFace};
use crate::util::{mm_to_px, Rect};
use std::path::Path;

/// One prompt box on a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptBox { // fork: Ask
    pub id: u32,
    pub page_id: u32,
    /// x0, y0, x1, y1 in 0..=1000 page units
    pub box_k: [u16; 4],
    /// the box has been sent (it is painted lighter)
    pub asked: bool,
    /// the handwriting in the box as the model transcribed it when the box was asked (empty: not asked yet, or
    /// nothing was read); never a typed question
    pub text: String,
}

/// A notebook's prompt boxes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotebookPrompts { // fork: Ask
    /// the id the next box gets: never at or below an id in use (1 when loaded empty)
    pub next_id: u32,
    pub boxes: Vec<PromptBox>,
}

const PROMPTS_FILE_MAX: usize = 1 << 20; // fork: Ask

/// `<ai_dir>/prompts/<nb_id>.ini`, or None for an id that could point outside that dir.
fn prompts_path(ai_dir: &Path, nb_id: &str) -> Option<std::path::PathBuf> { // fork: Ask
    if nb_id.is_empty() || nb_id.contains('/') || nb_id.contains('\\') || nb_id.contains("..") || nb_id.contains('\0') {
        return None;
    }
    Some(ai_dir.join("prompts").join(format!("{nb_id}.ini")))
}

/// Reads a notebook's prompt boxes. A missing or unreadable file, or a bad id, is the empty set (`next_id` 1);
/// a damaged line is skipped. `next_id` is never left at or below an id already used.
pub fn prompts_load(ai_dir: &Path, nb_id: &str) -> NotebookPrompts { // fork: Ask
    let mut p = NotebookPrompts { next_id: 1, boxes: Vec::new() };
    let Some(path) = prompts_path(ai_dir, nb_id) else { return p };
    let Some(bytes) = crate::util::read_file_max(&path.to_string_lossy(), PROMPTS_FILE_MAX) else { return p };
    let text = String::from_utf8_lossy(&bytes);
    let mut next_id = 1u32;
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = if name == "boxes" { name } else { "" };
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match section {
            "" if k == "next_id" => next_id = v.parse().unwrap_or(1),
            "boxes" if k == "box" => {
                let f: Vec<&str> = v.split(',').map(str::trim).collect();
                let num = |i: usize| f.get(i).and_then(|x| x.parse::<u32>().ok());
                if f.len() == 7 || f.len() == 8 {
                    if let (Some(id), Some(page_id), Some(x0), Some(y0), Some(x1), Some(y1), Some(asked @ (0 | 1))) =
                        (num(0), num(1), num(2), num(3), num(4), num(5), num(6))
                    {
                        if p.boxes.iter().any(|b| b.id == id) {
                            continue;
                        }
                        let box_k = clamp_box([x0.min(1000) as i32, y0.min(1000) as i32, x1.min(1000) as i32, y1.min(1000) as i32]);
                        p.boxes.push(PromptBox { id, page_id, box_k, asked: asked == 1, text: f.get(7).and_then(|h| hex_decode(h)).unwrap_or_default() });
                    }
                }
            }
            _ => {}
        }
    }
    let used = p.boxes.iter().map(|b| b.id).max().unwrap_or(0);
    p.next_id = next_id.max(used.saturating_add(1)).max(1);
    p
}

/// Writes a notebook's prompt boxes (the `prompts/` dir is made if missing), atomically. 0 on success, -1 on a
/// bad id or a failed write.
pub fn prompts_save(ai_dir: &Path, nb_id: &str, p: &NotebookPrompts) -> i32 { // fork: Ask
    let Some(path) = prompts_path(ai_dir, nb_id) else { return -1 };
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return -1;
        }
    }
    let mut out = format!("next_id={}\n\n[boxes]\n", p.next_id);
    for b in &p.boxes {
        let k = b.box_k;
        out.push_str(&format!("box={},{},{},{},{},{},{}", b.id, b.page_id, k[0], k[1], k[2], k[3], b.asked as u8));
        if !b.text.is_empty() {
            out.push(',');
            out.push_str(&hex_encode(&b.text));
        }
        out.push('\n');
    }
    crate::util::write_file_atomic(&path.to_string_lossy(), out.as_bytes())
}

/// Adds a box (corners ordered and clamped to 0..=1000) on a page; returns its new id.
pub fn prompts_add(p: &mut NotebookPrompts, page_id: u32, box_k: [u16; 4]) -> u32 { // fork: Ask
    let used = p.boxes.iter().map(|b| b.id).max().unwrap_or(0);
    let id = p.next_id.max(used.saturating_add(1)).max(1);
    p.next_id = id.saturating_add(1);
    let k = clamp_box([box_k[0] as i32, box_k[1] as i32, box_k[2] as i32, box_k[3] as i32]);
    p.boxes.push(PromptBox { id, page_id, box_k: k, asked: false, text: String::new() });
    id
}

/// Removes a box; false when there is none with that id. Its id is not handed out again.
pub fn prompts_remove(p: &mut NotebookPrompts, id: u32) -> bool { // fork: Ask
    let n = p.boxes.len();
    p.boxes.retain(|b| b.id != id);
    p.boxes.len() != n
}

/// The boxes on one page, in the order they were added.
pub fn prompts_on_page(p: &NotebookPrompts, page_id: u32) -> Vec<&PromptBox> { // fork: Ask
    p.boxes.iter().filter(|b| b.page_id == page_id).collect()
}

/// The boxes whose page is still in the notebook (`page_ids`); a box of a deleted page is ignored.
pub fn prompts_live<'a>(p: &'a NotebookPrompts, page_ids: &[u32]) -> Vec<&'a PromptBox> { // fork: Ask
    p.boxes.iter().filter(|b| page_ids.contains(&b.page_id)).collect()
}

/// The topmost (last added) box on the page that contains the point (0..=1000 units, edges inside).
pub fn prompt_at(p: &NotebookPrompts, page_id: u32, xk: i32, yk: i32) -> Option<u32> { // fork: Ask
    p.boxes
        .iter()
        .rev()
        .find(|b| b.page_id == page_id && xk >= b.box_k[0] as i32 && xk <= b.box_k[2] as i32 && yk >= b.box_k[1] as i32 && yk <= b.box_k[3] as i32)
        .map(|b| b.id)
}

/// Paints a prompt box into `r` (pixels on `c`): a thick dashed outline with a white halo, a new box with long
/// dashes and an asked box with short dots so it reads lighter while staying 1-bit, and, with `tag`, a black 5 mm
/// tag inside the top-left corner with a white bold `?` (the Ask button's sign). The screen has the tag (it is
/// what the reader taps); the pictures sent to the model do not, as the tag would hide handwriting. Clipped to
/// the canvas's clip.
pub fn prompt_box_paint(c: &mut Canvas, r: Rect, asked: bool, tag: bool, dpi: f32) { // fork: Ask
    let px = |mm: f32| (mm_to_px(mm, dpi).round() as i32).max(1);
    let (on, off) = if asked { (px(0.7), px(2.0)) } else { (px(2.0), px(1.2)) };
    canvas_dash_rect(c, r, px(0.35), on, off, px(0.2));
    if !tag {
        return;
    }
    let side = px(5.0).min(r.w).min(r.h);
    let inset = px(0.35);
    let t = Rect::new(r.x + inset, r.y + inset, (side - inset).max(1), (side - inset).max(1));
    canvas_fill(c, t, 0);
    font_draw_centered(c, FontFace::Bold, t.h as f32 * 0.8, t, "?", 255);
}

//! fork: Coach (docs/superpowers/specs/2026-12-15-coach-feedback-to-scribe-design.md §5): a study
//! coach's remarks come back as a small JSON file under a destination's `to-kindle/feedback/`. This is
//! the pure part: parse and validate such a file. Nothing here reads the network or the disk, and a
//! file that breaks any rule is refused as a whole (an `Err` that names the rule), never half-read.

use crate::prelude::*;
use crate::zotero_bridge::{jint, jstr_strict, jtok, parse_json};

/// A feedback file is at most this big (256 KB).
pub const FEEDBACK_MAX_BYTES: u64 = 262_144;
/// At most this many remarks per file.
pub const REMARKS_MAX: usize = 20;
/// A remark's heading, in characters.
pub const HEADING_MAX: usize = 160;
/// A remark's body, in characters.
pub const BODY_MAX: usize = 4000;

/// The only `schema` this reads. (`.grimoire.json` stays at schema 1 too.)
const SCHEMA: i32 = 1;
/// A UTF-8 character is at most 4 bytes: the byte cap the tokenizer gets before the character cap is checked.
const UTF8_MAX: usize = 4;

/// One remark: where it points and what it says. `box_k` is `[x0, y0, x1, y1]` on the same 0..=1000
/// scale Ask's marks use.
#[derive(Debug, Clone, PartialEq)]
pub struct Remark {
    /// 1-based page in the PDF the coach read
    pub page: u32,
    /// the notebook page's stable id
    pub page_id: u32,
    pub box_k: [u16; 4],
    pub quote: String,
    pub heading: String,
    pub body_md: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Feedback {
    pub notebook_id: String,
    pub notebook: String,
    pub sent_at: String,
    /// the notebook's page ids, in the order they had when it was sent
    pub page_order: Vec<u32>,
    pub title: String,
    pub remarks: Vec<Remark>,
}

/// `[ymin, xmin, ymax, xmax]` (the coach's order, as in `ocr.json`'s `box_2d`) to `[xmin, ymin, xmax, ymax]`.
/// None unless every value is in 0..=1000 and each min is below its max.
pub fn box_to_k(b: [i64; 4]) -> Option<[u16; 4]> {
    let [ymin, xmin, ymax, xmax] = b;
    if b.iter().any(|v| !(0..=1000).contains(v)) || ymin >= ymax || xmin >= xmax {
        return None;
    }
    Some([xmin as u16, ymin as u16, xmax as u16, ymax as u16])
}

/// Whether `rel` (a path under a destination's fetch folder) is a feedback file waiting to be
/// fetched: `feedback/<name>.feedback.json` (the suffix in any case), directly in `feedback/` and
/// not under `done/`.
pub fn is_feedback_blob(rel: &str) -> bool {
    const SUFFIX: &str = ".feedback.json";
    let Some(name) = rel.strip_prefix("feedback/") else { return false };
    name.len() > SUFFIX.len()
        && !name.contains('/')
        && name.as_bytes()[name.len() - SUFFIX.len()..].eq_ignore_ascii_case(SUFFIX.as_bytes())
}

/// The id check `answers_path` (ai_answers.rs) makes: the id becomes a file name, so no separator,
/// no `..`, no NUL, and not empty.
fn notebook_id_ok(id: &str) -> bool {
    !(id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") || id.contains('\0'))
}

/// A string field of at most `max_chars` characters. Missing, not a string, NUL inside or too long: None.
fn text(bytes: &[u8], toks: &[JsonTok], obj: i32, key: &str, max_chars: usize) -> Option<String> {
    let s = jstr_strict(bytes, toks, obj, key, max_chars.saturating_mul(UTF8_MAX))?;
    (s.chars().count() <= max_chars).then_some(s)
}

/// A non-negative integer field.
fn uint(bytes: &[u8], toks: &[JsonTok], obj: i32, key: &str) -> Option<u32> {
    u32::try_from(jint(bytes, toks, obj, key)?).ok()
}

/// The `i`-th value of the array at token `arr`, when it is an item of type `want`.
fn item(toks: &[JsonTok], arr: i32, i: i32, want: JsonType) -> Option<i32> {
    let at = json_item(toks, arr, i);
    (at >= 0 && toks.get(at as usize)?.type_ == want).then_some(at)
}

fn remark_parse(bytes: &[u8], toks: &[JsonTok], obj: i32, n: usize) -> Result<Remark, String> {
    let bad = |what: &str| format!("remark {n}: {what}");
    let page = uint(bytes, toks, obj, "page").filter(|p| *p >= 1).ok_or_else(|| bad("page must be a whole number from 1"))?;
    let page_id = uint(bytes, toks, obj, "page_id").ok_or_else(|| bad("page_id must be a whole number"))?;
    let (arr, at) = jtok(bytes, toks, obj, "box").ok_or_else(|| bad("box is missing"))?;
    if at.type_ != JsonType::Array || at.size != 4 {
        return Err(bad("box must be 4 numbers [ymin, xmin, ymax, xmax]"));
    }
    let mut b = [0i64; 4];
    for (i, v) in b.iter_mut().enumerate() {
        let t = item(toks, arr, i as i32, JsonType::Number).ok_or_else(|| bad("box must be 4 whole numbers"))?;
        let mut x = 0;
        if !json_int(bytes, &toks[t as usize], &mut x) {
            return Err(bad("box must be 4 whole numbers"));
        }
        *v = x as i64;
    }
    let box_k = box_to_k(b).ok_or_else(|| bad("box must be within 0..1000 with ymin < ymax and xmin < xmax"))?;
    let quote = text(bytes, toks, obj, "quote", usize::MAX / UTF8_MAX).ok_or_else(|| bad("quote must be text"))?;
    let heading = text(bytes, toks, obj, "heading", HEADING_MAX).ok_or_else(|| bad("heading must be text of at most 160 characters"))?;
    let body_md = text(bytes, toks, obj, "body_md", BODY_MAX).ok_or_else(|| bad("body_md must be text of at most 4000 characters"))?;
    Ok(Remark { page, page_id, box_k, quote, heading, body_md })
}

/// Parses and validates a feedback file. Any broken rule refuses the whole file.
pub fn feedback_parse(bytes: &[u8]) -> Result<Feedback, String> {
    if bytes.len() as u64 > FEEDBACK_MAX_BYTES {
        return Err(format!("feedback file is over {FEEDBACK_MAX_BYTES} bytes"));
    }
    let (toks, n) = parse_json(bytes).ok_or("feedback file is not valid JSON")?;
    let toks = &toks[..n.max(0) as usize];
    if toks.first().map(|t| t.type_) != Some(JsonType::Object) {
        return Err("feedback file is not a JSON object".into());
    }
    if jint(bytes, toks, 0, "schema") != Some(SCHEMA) {
        return Err("feedback file has an unknown schema (expected 1)".into());
    }
    let notebook_id = text(bytes, toks, 0, "notebook_id", 256).filter(|id| notebook_id_ok(id)).ok_or("notebook_id is missing or not a safe id")?;
    let notebook = text(bytes, toks, 0, "notebook", 1024).unwrap_or_default();
    let sent_at = text(bytes, toks, 0, "sent_at", 64).unwrap_or_default();
    let title = text(bytes, toks, 0, "title", 1024).unwrap_or_default();

    let (po, at) = jtok(bytes, toks, 0, "page_order").ok_or("page_order is missing")?;
    if at.type_ != JsonType::Array {
        return Err("page_order must be a list".into());
    }
    let mut page_order = Vec::with_capacity(at.size.max(0) as usize);
    for i in 0..at.size {
        let t = item(toks, po, i, JsonType::Number).ok_or("page_order must hold whole numbers")?;
        let mut x = 0;
        if !json_int(bytes, &toks[t as usize], &mut x) {
            return Err("page_order must hold whole numbers".into());
        }
        page_order.push(u32::try_from(x).map_err(|_| "page_order must hold whole numbers")?);
    }

    let (rs, at) = jtok(bytes, toks, 0, "remarks").ok_or("remarks is missing")?;
    if at.type_ != JsonType::Array {
        return Err("remarks must be a list".into());
    }
    if at.size as usize > REMARKS_MAX {
        return Err(format!("feedback file has more than {REMARKS_MAX} remarks"));
    }
    let mut remarks = Vec::with_capacity(at.size.max(0) as usize);
    for i in 0..at.size {
        let t = item(toks, rs, i, JsonType::Object).ok_or_else(|| format!("remark {}: not an object", i + 1))?;
        remarks.push(remark_parse(bytes, toks, t, i as usize + 1)?);
    }
    Ok(Feedback { notebook_id, notebook, sent_at, page_order, title, remarks })
}

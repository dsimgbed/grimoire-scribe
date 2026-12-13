//! Ask (Gemini from the Kindle): the query presets (`ai/queries.ini`) and settings (`ai/settings.ini`),
//! their defaults, and the JSON Schema for the `marks` output. Pure text handling, no network.
//! Design: docs/superpowers/specs/2026-12-01-grimoire-ask-gemini-design.md, sections 3, 4 and 6.

use std::collections::HashMap;
use std::path::Path;

pub const AI_QUERIES_FILE: &str = "queries.ini";
pub const AI_SETTINGS_FILE: &str = "settings.ini";
/// The reader's own presets (saved from the Ask sheet), apart from queries.ini so that resetting one keeps the other.
pub const MY_QUERIES_FILE: &str = "my_queries.ini";
/// The built-in query that follows the instructions the reader handwrote in PROMPT boxes.
pub const HANDWRITTEN_ID: &str = "handwritten";
/// The id of the one-off query the reader types on the Ask sheet (built from the request's text, never saved).
pub const TYPED_ID: &str = "typed";
/// Own presets' ids start with this; queries.ini may not use it.
const MY_PREFIX: &str = "my-";
const MY_LABEL_MAX: usize = 40;
const MY_INSTRUCTION_MAX: usize = 1000;
const MY_SLUG_MAX: usize = 30;

/// Cap on either file, far above any real one.
const AI_CONFIG_MAX: usize = 64 * 1024;
/// A nearby radius above this is cut back to it (each page is an image, and is billed).
const NEARBY_RADIUS_MAX: u32 = 5;
const DEFAULT_MODEL: &str = "gemini-3.8-flash";
const DEFAULT_MONTHLY_CAP: f64 = 8.0;
const DEFAULT_SEARCH_PER_K: f64 = 14.0;
const DEFAULT_FREE_SEARCHES: u32 = 5000;
const DEFAULT_THINKING: &str = "low";
// fork: Digest — book settings, defaults from spec §6.
const DEFAULT_DIGEST_MODEL: &str = "gemini-3.1-flash-lite";
const DEFAULT_DIGEST_AUTO: bool = true;
const DEFAULT_DIGEST_MIN_PAGES: u32 = 60;
const DEFAULT_DIGEST_CHUNK: u32 = 20;
const DIGEST_CHUNK_MAX: u32 = 200;
const DEFAULT_RECAP_AFTER_DAYS: u32 = 3;
const RECAP_AFTER_DAYS_MAX: u32 = 365;
/// The values `thinking` may take (the API's `thinkingLevel`s).
const THINKING_LEVELS: [&str; 4] = ["minimal", "low", "medium", "high"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// One item per mark: an answer page after each marked page, and badges.
    Marks,
    /// One typeset page.
    Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagesSel {
    ThisPage,
    NewMarks,
    Section,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextLevel {
    Nearby,
    Section,
    /// The nearby pages plus the chapter digests of the book before the current chapter. // fork: Digest
    Digest,
    WholeBook,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    After,
    BeforeDocument,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub id: String,
    pub label: String,
    pub output: OutputKind,
    pub pages: PagesSel,
    pub context: ContextLevel,
    pub web: bool,
    pub placement: Placement,
    /// None: the settings' model.
    pub model: Option<String>,
    /// None: the settings' thinking level.
    pub thinking: Option<String>,
    pub prompt: String,
}

/// US dollars: tokens per million, searches per thousand after the free ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prices {
    pub input_per_m: f64,
    pub output_per_m: f64,
    pub search_per_k: f64,
    pub free_searches: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AiSettings {
    pub model: String,
    pub monthly_cap: f64,
    pub prices: HashMap<String, Prices>,
    pub nearby_radius: u32,
    /// The default `thinkingLevel`: minimal, low, medium or high.
    pub thinking: String,
    // fork: Digest — the book digest's own settings.
    /// The model used for a chapter digest, recap or split call.
    pub digest_model: String,
    /// Whether reading past a chapter queues its digest in the background.
    pub digest_auto: bool,
    /// A notebook needs this many document pages to count as a book.
    pub digest_min_pages: u32,
    /// Pages per chapter when nothing marks chapter starts (1 to 200).
    pub digest_chunk: u32,
    /// Days since `last_read` before an automatic recap; 0 turns it off (0 to 365).
    pub recap_after_days: u32,
}

impl Default for AiSettings {
    fn default() -> Self {
        let mut prices = HashMap::new();
        prices.insert(
            DEFAULT_MODEL.to_string(),
            Prices { input_per_m: 0.75, output_per_m: 3.75, search_per_k: DEFAULT_SEARCH_PER_K, free_searches: DEFAULT_FREE_SEARCHES },
        );
        // fork: Digest — built-in prices, so Flash-Lite estimates are right without editing the file;
        // a [price <model>] section in settings.ini overrides just that model.
        prices.insert(
            "gemini-3.5-flash-lite".to_string(),
            Prices { input_per_m: 0.30, output_per_m: 2.50, search_per_k: DEFAULT_SEARCH_PER_K, free_searches: DEFAULT_FREE_SEARCHES },
        );
        prices.insert(
            DEFAULT_DIGEST_MODEL.to_string(),
            Prices { input_per_m: 0.25, output_per_m: 1.50, search_per_k: DEFAULT_SEARCH_PER_K, free_searches: DEFAULT_FREE_SEARCHES },
        );
        AiSettings {
            model: DEFAULT_MODEL.to_string(),
            monthly_cap: DEFAULT_MONTHLY_CAP,
            prices,
            nearby_radius: 1,
            thinking: DEFAULT_THINKING.to_string(),
            // fork: Digest
            digest_model: DEFAULT_DIGEST_MODEL.to_string(),
            digest_auto: DEFAULT_DIGEST_AUTO,
            digest_min_pages: DEFAULT_DIGEST_MIN_PAGES,
            digest_chunk: DEFAULT_DIGEST_CHUNK,
            recap_after_days: DEFAULT_RECAP_AFTER_DAYS,
        }
    }
}

/// A line without its inline comment (whitespace, then `;` or `#`), trimmed.
fn strip_inline(line: &str) -> &str {
    let b = line.as_bytes();
    for i in 1..b.len() {
        if (b[i] == b';' || b[i] == b'#') && b[i - 1].is_ascii_whitespace() {
            return line[..i].trim();
        }
    }
    line.trim()
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

fn parse_output(v: &str) -> Option<OutputKind> {
    match v {
        "marks" => Some(OutputKind::Marks),
        "page" => Some(OutputKind::Page),
        _ => None,
    }
}

fn parse_pages(v: &str) -> Option<PagesSel> {
    match v {
        "this-page" => Some(PagesSel::ThisPage),
        "new-marks" => Some(PagesSel::NewMarks),
        "section" => Some(PagesSel::Section),
        _ => None,
    }
}

fn parse_context(v: &str) -> Option<ContextLevel> {
    match v {
        "nearby" => Some(ContextLevel::Nearby),
        "section" => Some(ContextLevel::Section),
        "digest" => Some(ContextLevel::Digest),
        "whole-book" => Some(ContextLevel::WholeBook),
        _ => None,
    }
}

fn parse_placement(v: &str) -> Option<Placement> {
    match v {
        "after" => Some(Placement::After),
        "before-document" => Some(Placement::BeforeDocument),
        _ => None,
    }
}

/// One `[section]` of queries.ini as read, before it is judged.
struct RawPreset {
    p: Preset,
    prompt_lines: Vec<String>,
    has_prompt: bool,
    /// The first problem with a value; the section is dropped for it.
    problem: Option<String>,
    dup: bool,
}

/// Parses queries.ini text: the valid presets in file order, and a warning for each problem.
/// A prompt may continue over indented lines (joined with `\n`; a blank line between them is kept).
pub fn parse_queries(text: &str) -> (Vec<Preset>, Vec<String>) {
    let mut warns: Vec<String> = Vec::new();
    let mut secs: Vec<RawPreset> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut in_prompt = false;
    let mut blanks = 0usize;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for raw in text.lines() {
        let raw = raw.trim_end();
        let indented = raw.starts_with(|c: char| c.is_ascii_whitespace());
        let line = raw.trim();
        if line.is_empty() {
            blanks += 1;
            continue;
        }
        if !indented && (line.starts_with(';') || line.starts_with('#')) {
            continue;
        }
        if in_prompt && indented {
            if let Some(sec) = secs.last_mut() {
                for _ in 0..blanks {
                    sec.prompt_lines.push(String::new());
                }
                sec.prompt_lines.push(line.to_string());
            }
            blanks = 0;
            continue;
        }
        in_prompt = false;
        blanks = 0;
        if let Some(rest) = line.strip_prefix('[') {
            let id = rest.split(']').next().unwrap_or("").trim().to_string();
            let reserved = id.starts_with(MY_PREFIX);
            let dup = id.is_empty() || reserved || seen.contains(&id);
            if id.is_empty() {
                warns.push("queries: empty section header [] ignored".to_string());
            } else if reserved {
                warns.push(format!("queries: [{id}] is reserved for your own presets; ignored"));
            } else if dup {
                warns.push(format!("queries: duplicate section [{id}] ignored"));
            } else {
                seen.push(id.clone());
            }
            secs.push(RawPreset {
                p: Preset {
                    label: id.clone(),
                    id,
                    output: OutputKind::Page,
                    pages: PagesSel::ThisPage,
                    context: ContextLevel::Nearby,
                    web: false,
                    placement: Placement::After,
                    model: None,
                    thinking: None,
                    prompt: String::new(),
                },
                prompt_lines: Vec::new(),
                has_prompt: false,
                problem: None,
                dup,
            });
            continue;
        }
        let Some(sec) = secs.last_mut() else {
            warns.push("queries: line before any section ignored".to_string());
            continue;
        };
        if sec.dup {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            warns.push(format!("queries: [{}] line without '=' ignored", sec.p.id));
            continue;
        };
        let k = k.trim();
        if k == "prompt" {
            // (No inline comments in a prompt: it is prose, and uses ';' and '#'.)
            sec.has_prompt = true;
            sec.prompt_lines.clear();
            sec.prompt_lines.push(v.trim().to_string());
            in_prompt = true;
            continue;
        }
        let v = strip_inline(v);
        let id = sec.p.id.clone();
        let mut bad = |what: &str| {
            if sec.problem.is_none() {
                sec.problem = Some(format!("queries: [{id}] dropped: bad {what} value '{v}'"));
            }
        };
        match k {
            "label" => {
                if !v.is_empty() {
                    sec.p.label = v.to_string();
                }
            }
            "output" => match parse_output(v) {
                Some(x) => sec.p.output = x,
                None => bad("output"),
            },
            "pages" => match parse_pages(v) {
                Some(x) => sec.p.pages = x,
                None => bad("pages"),
            },
            "context" => match parse_context(v) {
                Some(x) => sec.p.context = x,
                None => bad("context"),
            },
            "web" => match parse_bool(v) {
                Some(x) => sec.p.web = x,
                None => bad("web"),
            },
            "placement" => match parse_placement(v) {
                Some(x) => sec.p.placement = x,
                None => bad("placement"),
            },
            "model" => sec.p.model = if v.is_empty() { None } else { Some(v.to_string()) },
            "thinking" => match v {
                "" => sec.p.thinking = None,
                _ if THINKING_LEVELS.contains(&v) => sec.p.thinking = Some(v.to_string()),
                // (a typo here costs the setting, not the whole query)
                _ => warns.push(format!("queries: [{id}] bad thinking value '{v}' ignored (minimal, low, medium or high)")),
            },
            _ => warns.push(format!("queries: [{id}] unknown key '{k}'")),
        }
    }
    let mut out = Vec::new();
    for mut s in secs {
        if s.dup {
            continue;
        }
        s.p.prompt = s.prompt_lines.join("\n").trim().to_string();
        if let Some(why) = s.problem {
            warns.push(why);
        } else if !s.has_prompt || s.p.prompt.is_empty() {
            warns.push(format!("queries: [{}] dropped: no prompt", s.p.id));
        } else if s.p.output == OutputKind::Page && s.p.pages == PagesSel::NewMarks {
            warns.push(format!("queries: [{}] dropped: pages = new-marks needs output = marks", s.p.id));
        } else {
            out.push(s.p);
        }
    }
    (out, warns)
}

/// settings.ini: `model`, `monthly_cap`, `nearby_radius`, `thinking` before any section (or in `[settings]`), and one
/// `[price <model>]` section per model. Missing keys keep the defaults; a bad value is warned about and ignored.
pub fn parse_settings(text: &str) -> (AiSettings, Vec<String>) {
    #[derive(PartialEq)]
    enum Sec {
        Top,
        Price(String),
        Other,
    }
    #[derive(Default)]
    struct RawPrice {
        input: Option<f64>,
        output: Option<f64>,
        search: Option<f64>,
        free: Option<u32>,
        bad: bool,
    }
    let mut warns: Vec<String> = Vec::new();
    let mut s = AiSettings::default();
    let mut raw: Vec<(String, RawPrice)> = Vec::new();
    let mut sec = Sec::Top;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let money = |v: &str| v.parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let head = rest.split(']').next().unwrap_or("").trim();
            if head == "settings" {
                sec = Sec::Top;
            } else if let Some(m) = head.strip_prefix("price").filter(|m| m.starts_with(|c: char| c.is_ascii_whitespace())) {
                let m = m.trim().to_string();
                if m.is_empty() || raw.iter().any(|(n, _)| *n == m) {
                    warns.push(format!("settings: bad or duplicate section [{head}] ignored"));
                    sec = Sec::Other;
                } else {
                    raw.push((m.clone(), RawPrice::default()));
                    sec = Sec::Price(m);
                }
            } else {
                warns.push(format!("settings: unknown section [{head}] ignored"));
                sec = Sec::Other;
            }
            continue;
        }
        if sec == Sec::Other {
            continue;
        }
        let line = strip_inline(line);
        let Some((k, v)) = line.split_once('=') else {
            warns.push("settings: line without '=' ignored".to_string());
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match &sec {
            Sec::Top => match k {
                "model" if !v.is_empty() => s.model = v.to_string(),
                "monthly_cap" => match money(v) {
                    Some(x) => s.monthly_cap = x,
                    None => warns.push(format!("settings: bad monthly_cap '{v}'")),
                },
                "nearby_radius" => match v.parse::<u32>() {
                    Ok(n) if n <= NEARBY_RADIUS_MAX => s.nearby_radius = n,
                    Ok(_) => {
                        s.nearby_radius = NEARBY_RADIUS_MAX;
                        warns.push(format!("settings: nearby_radius '{v}' cut to {NEARBY_RADIUS_MAX}"));
                    }
                    Err(_) => warns.push(format!("settings: bad nearby_radius '{v}'")),
                },
                "thinking" if THINKING_LEVELS.contains(&v) => s.thinking = v.to_string(),
                "thinking" => warns.push(format!("settings: bad thinking '{v}' (minimal, low, medium or high), using {DEFAULT_THINKING}")),
                // fork: Digest — bad values keep the default and say which key was bad.
                "digest_model" if !v.is_empty() => s.digest_model = v.to_string(),
                "digest_model" => warns.push(format!("settings: bad digest_model '{v}'")),
                "digest_auto" => match parse_bool(v) {
                    Some(x) => s.digest_auto = x,
                    None => warns.push(format!("settings: bad digest_auto '{v}'")),
                },
                "digest_min_pages" => match v.parse::<u32>() {
                    Ok(0) => {
                        s.digest_min_pages = 1;
                        warns.push("settings: digest_min_pages 0 is too small, using 1".to_string());
                    }
                    Ok(n) => s.digest_min_pages = n,
                    Err(_) => warns.push(format!("settings: bad digest_min_pages '{v}'")),
                },
                "digest_chunk" => match v.parse::<u32>() {
                    Ok(n) if (1..=DIGEST_CHUNK_MAX).contains(&n) => s.digest_chunk = n,
                    Ok(_) => warns.push(format!("settings: digest_chunk '{v}' out of range (1..{DIGEST_CHUNK_MAX}), using {DEFAULT_DIGEST_CHUNK}")),
                    Err(_) => warns.push(format!("settings: bad digest_chunk '{v}'")),
                },
                "recap_after_days" => match v.parse::<u32>() {
                    Ok(n) if n <= RECAP_AFTER_DAYS_MAX => s.recap_after_days = n,
                    Ok(_) => warns.push(format!("settings: recap_after_days '{v}' out of range (0..{RECAP_AFTER_DAYS_MAX}), using {DEFAULT_RECAP_AFTER_DAYS}")),
                    Err(_) => warns.push(format!("settings: bad recap_after_days '{v}'")),
                },
                _ => warns.push(format!("settings: unknown key '{k}'")),
            },
            Sec::Price(m) => {
                let Some((_, p)) = raw.iter_mut().find(|(n, _)| n == m) else { continue };
                let mut note = |what: &str| {
                    p.bad = true;
                    warns.push(format!("settings: [price {m}] bad {what} '{v}'"));
                };
                match k {
                    "input_per_m" => match money(v) {
                        Some(x) => p.input = Some(x),
                        None => note(k),
                    },
                    "output_per_m" => match money(v) {
                        Some(x) => p.output = Some(x),
                        None => note(k),
                    },
                    "search_per_k" => match money(v) {
                        Some(x) => p.search = Some(x),
                        None => note(k),
                    },
                    "free_searches" => match v.parse::<u32>() {
                        Ok(x) => p.free = Some(x),
                        Err(_) => note(k),
                    },
                    _ => warns.push(format!("settings: [price {m}] unknown key '{k}'")),
                }
            }
            Sec::Other => {}
        }
    }
    for (m, p) in raw {
        if p.bad {
            warns.push(format!("settings: [price {m}] dropped"));
            continue;
        }
        let (Some(input_per_m), Some(output_per_m)) = (p.input, p.output) else {
            warns.push(format!("settings: [price {m}] dropped: needs input_per_m and output_per_m"));
            continue;
        };
        s.prices.insert(
            m,
            Prices {
                input_per_m,
                output_per_m,
                search_per_k: p.search.unwrap_or(DEFAULT_SEARCH_PER_K),
                free_searches: p.free.unwrap_or(DEFAULT_FREE_SEARCHES),
            },
        );
    }
    (s, warns)
}

/// Reads `<ai_dir>/queries.ini` and `settings.ini`, writing the defaults first for a file that is missing
/// (never over an existing one, an emptied one included). A file that cannot be written or read is the
/// defaults, with a warning. The warnings are for the caller to log.
pub fn ai_load_or_init(ai_dir: &Path) -> (Vec<Preset>, AiSettings, Vec<String>) {
    let mut warns: Vec<String> = Vec::new();
    let mut load = |name: &str, default: &str| -> String {
        let path = ai_dir.join(name);
        let _ = std::fs::create_dir_all(ai_dir);
        {
            use std::io::Write;
            // (create_new: a file that is there is never opened for writing)
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                if f.write_all(default.as_bytes()).is_err() {
                    warns.push(format!("ai: could not write {name}"));
                }
            }
        }
        match crate::util::read_file_max(&path.to_string_lossy(), AI_CONFIG_MAX) {
            Some(b) => String::from_utf8_lossy(&b).into_owned(),
            None => {
                warns.push(format!("ai: could not read {name}, using the defaults"));
                default.to_string()
            }
        }
    };
    let q = load(AI_QUERIES_FILE, DEFAULT_QUERIES);
    let s = load(AI_SETTINGS_FILE, DEFAULT_SETTINGS);
    let (mut presets, w1) = parse_queries(&q);
    let (settings, w2) = parse_settings(&s);
    warns.extend(w1);
    warns.extend(w2);
    // the built-in Handwritten prompt (unless queries.ini has its own), then the reader's own presets
    if !presets.iter().any(|p| p.id == HANDWRITTEN_ID) {
        presets.push(handwritten_preset());
    }
    // fork: Vocab — the built-in Vocab query, unless queries.ini has its own [vocab]
    if !presets.iter().any(|p| p.id == crate::vocab_ask::VOCAB_ID) {
        presets.push(crate::vocab_ask::vocab_preset());
    }
    presets.extend(my_presets_load(ai_dir));
    (presets, settings, warns)
}

/// The shared paragraphs of the Handwritten prompt and own-preset prompts, as macros so `concat!` can use them.
macro_rules! answer_rules {
    () => {
        "Answer in the language the reader's question is written in; default to English. Words from languages written in Arabic script (Pashto, Urdu, Arabic, Persian) may be written in their own script, with a transliteration in brackets on first mention. Prefer what the text itself says, then the web, then general knowledge, and say which in source_kind (text, web or background). For anything about current events, recent results, or facts that may have changed, run a Google search before answering; if you did not search, do not label the answer web. Never invent a source. Say \"not sure\" rather than guess on recent events."
    };
}
macro_rules! marks_json_rules {
    () => {
        "Each item has page (the page number given for that image), box ([ymin, xmin, ymax, xmax], each 0 to 1000), quote (the text the answer is about), question (the instruction or the mark's question), answer, source_kind and sources (positions, from 0, in the top-level sources list, whose entries have a title and a url). If there is nothing to answer, items and sources are empty."
    };
}
macro_rules! reader_intro {
    () => {
        "You are helping a reader who reads PDFs and handwritten notes on an e-ink tablet. The images show the pages with the reader's pen marks on top. Marks in light grey are already answered: skip them."
    };
}

pub const ANSWER_RULES: &str = answer_rules!();
pub const MARKS_JSON_RULES: &str = marks_json_rules!();

/// The Handwritten prompt query's prompt: the reader's instructions are the handwriting inside PROMPT boxes.
pub const HANDWRITTEN_PROMPT: &str = concat!(
    reader_intro!(),
    "\n\n",
    "The reader drew dashed boxes labelled PROMPT and wrote an instruction inside each. The request lists the boxes to follow. Read the handwriting inside each such box and follow it, even if it is grey. If the instruction is about the reader's marks (\"answer my circles simply\"), answer those marks, one item per mark, with the box around the mark. Otherwise apply it to the text near the box, or to the page if it says so, and give one item whose box is the PROMPT box's own box, as the request gives it. Handwriting outside the boxes is not an instruction.",
    "\n\n",
    answer_rules!(),
    "\n\n",
    "Reply with JSON only: {\"items\": [...], \"sources\": [...], \"prompts\": [...]}. ",
    marks_json_rules!(),
    " prompts has one entry per box followed: id (the number after PROMPT) and text (the instruction exactly as handwritten, spelling kept, on one line)."
);

/// The built-in Handwritten prompt query (not in queries.ini, so a reset never loses it).
pub fn handwritten_preset() -> Preset {
    marks_preset(HANDWRITTEN_ID, "Handwritten prompt", HANDWRITTEN_PROMPT.to_string())
}

/// The one-off Typed prompt query: the reader's typed text as an own preset's instruction, made one line and cut
/// as `my_preset_save` cuts it.
pub fn typed_preset(instruction: &str) -> Preset {
    marks_preset(TYPED_ID, "Typed prompt", own_preset_prompt(&clean_instruction(instruction)))
}

fn marks_preset(id: &str, label: &str, prompt: String) -> Preset {
    Preset {
        id: id.to_string(),
        label: label.to_string(),
        output: OutputKind::Marks,
        pages: PagesSel::ThisPage,
        context: ContextLevel::Nearby,
        web: true,
        placement: Placement::After,
        model: None,
        thinking: Some("medium".to_string()),
        prompt,
    }
}

/// The prompt of an own preset: the reader's instruction wrapped in the same rules as the built-in queries.
pub fn own_preset_prompt(instruction: &str) -> String {
    let mut s = String::from(reader_intro!());
    s.push_str("\n\nThe reader's instruction for these pages: \"");
    s.push_str(instruction);
    s.push_str("\"\n\nFollow it. If it is about the reader's marks, answer those marks, one item per mark, with the box around the mark. Otherwise give one item about the pages, whose box is around the heading or first lines of the text the answer is about.\n\n");
    s.push_str(ANSWER_RULES);
    s.push_str("\n\nReply with JSON only: {\"items\": [...], \"sources\": [...]}. ");
    s.push_str(MARKS_JSON_RULES);
    s
}

/// An own preset's id is `my-`, then this.
pub fn preset_is_own(p: &Preset) -> bool {
    p.id.starts_with(MY_PREFIX)
}

/// The save card's prefilled name: the first four words of what the reader wrote, cut to 40 characters.
pub fn preset_name_from(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(4).collect();
    let name: String = words.join(" ").chars().take(MY_LABEL_MAX).collect();
    name.trim_end().to_string()
}

/// A label for the file: no control characters or `[]=` (which would break the format), cut to 40 characters.
fn clean_label(label: &str) -> String {
    let s: String = label.chars().filter(|c| !c.is_control() && !"[]=".contains(*c)).collect();
    s.trim().chars().take(MY_LABEL_MAX).collect::<String>().trim().to_string()
}

/// An instruction as one line, cut to 1000 characters.
pub(crate) fn clean_instruction(text: &str) -> String {
    let s: String = text
        .replace("\r\n", " ")
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    s.trim().chars().take(MY_INSTRUCTION_MAX).collect::<String>().trim().to_string()
}

/// `my-` and a lowercase ASCII slug of the label (`preset` if nothing is left of it).
fn my_slug_id(label: &str) -> String {
    let mut slug = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.chars().take(MY_SLUG_MAX).collect();
    let slug = slug.trim_matches('-');
    format!("{MY_PREFIX}{}", if slug.is_empty() { "preset" } else { slug })
}

/// The ids of the `[section]` headers in my_queries.ini text.
fn my_section_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix('['))
        .map(|rest| rest.split(']').next().unwrap_or("").trim().to_string())
        .collect()
}

/// my_queries.ini's text: `Ok("")` when it is not there, `Err` when it is there and cannot be read.
fn my_queries_read(ai_dir: &Path) -> Result<String, String> {
    let path = ai_dir.join(MY_QUERIES_FILE);
    if !path.exists() {
        return Ok(String::new());
    }
    match crate::util::read_file_max(&path.to_string_lossy(), AI_CONFIG_MAX) {
        Some(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        None => Err(format!("could not read {MY_QUERIES_FILE}")),
    }
}

fn my_queries_write(ai_dir: &Path, text: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(ai_dir);
    if crate::util::write_file_atomic(&ai_dir.join(MY_QUERIES_FILE).to_string_lossy(), text.as_bytes()) == 0 {
        Ok(())
    } else {
        Err(format!("could not write {MY_QUERIES_FILE}"))
    }
}

/// The reader's own presets from `<ai_dir>/my_queries.ini`: a `[my-…]` section with a `label` and an `instruction`
/// each. Marks output on this page with the nearby pages, web on. A section missing either is skipped.
pub fn my_presets_load(ai_dir: &Path) -> Vec<Preset> {
    let Ok(text) = my_queries_read(ai_dir) else { return Vec::new() };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut out: Vec<Preset> = Vec::new();
    // (id, label, instruction) of the section being read
    let mut cur: Option<(String, Option<String>, Option<String>)> = None;
    let mut flush = |cur: &mut Option<(String, Option<String>, Option<String>)>| {
        if let Some((id, Some(label), Some(ins))) = cur.take() {
            if id.starts_with(MY_PREFIX) && !out.iter().any(|p| p.id == id) {
                out.push(marks_preset(&id, &label, own_preset_prompt(&ins)));
            }
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            flush(&mut cur);
            cur = Some((rest.split(']').next().unwrap_or("").trim().to_string(), None, None));
            continue;
        }
        let (Some(c), Some((k, v))) = (cur.as_mut(), line.split_once('=')) else { continue };
        let v = v.trim();
        match k.trim() {
            "label" if !v.is_empty() => c.1 = Some(v.to_string()),
            "instruction" if !v.is_empty() => c.2 = Some(v.to_string()),
            _ => {}
        }
    }
    flush(&mut cur);
    out
}

/// Saves an own preset (appended to my_queries.ini, written atomically) and returns its new id. The label and the
/// instruction are cleaned first (see `clean_label`); either empty is an `Err`.
pub fn my_preset_save(ai_dir: &Path, label: &str, instruction: &str) -> Result<String, String> {
    let label = clean_label(label);
    if label.is_empty() {
        return Err("the name is empty".to_string());
    }
    let instruction = clean_instruction(instruction);
    if instruction.is_empty() {
        return Err("the instruction is empty".to_string());
    }
    let mut text = my_queries_read(ai_dir)?;
    let taken = my_section_ids(&text);
    let base = my_slug_id(&label);
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&format!("[{id}]\nlabel = {label}\ninstruction = {instruction}\n"));
    if text.len() > AI_CONFIG_MAX {
        return Err(format!("{MY_QUERIES_FILE} is full"));
    }
    my_queries_write(ai_dir, &text)?;
    Ok(id)
}

/// Deletes the own preset `id` (its whole section) from my_queries.ini. False if there was none, or it could not be
/// written.
pub fn my_preset_delete(ai_dir: &Path, id: &str) -> bool {
    if !id.starts_with(MY_PREFIX) {
        return false;
    }
    let Ok(text) = my_queries_read(ai_dir) else { return false };
    let mut out = String::new();
    let mut skipping = false;
    let mut found = false;
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.trim().strip_prefix('[') {
            skipping = rest.split(']').next().unwrap_or("").trim() == id;
            found |= skipping;
        }
        if !skipping {
            out.push_str(line);
        }
    }
    if !found {
        return false;
    }
    let out = out.trim_end();
    let out = if out.is_empty() { String::new() } else { format!("{out}\n") };
    my_queries_write(ai_dir, &out).is_ok()
}

/// The two `marks` schemas differ by one top-level property, so one macro writes both (`concat!` takes literals and
/// macro calls, not consts).
macro_rules! marks_schema {
    ($extra:literal, $required:literal) => {
        concat!(
            r#"{
  "type": "object",
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "page": {"type": "integer"},
          "box": {"type": "array", "description": "[ymin, xmin, ymax, xmax] around the whole mark (its circle or bracket and any handwritten words), each 0 to 1000, from the top left of the page", "items": {"type": "integer", "minimum": 0, "maximum": 1000}, "minItems": 4, "maxItems": 4},
          "quote": {"type": "string"},
          "question": {"type": "string"},
          "answer": {"type": "string"},
          "source_kind": {"type": "string", "enum": ["text", "web", "background"]},
          "sources": {"type": "array", "items": {"type": "integer"}}
        },
        "required": ["page", "box", "quote", "question", "answer", "source_kind", "sources"]
      }
    },
    "sources": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "title": {"type": "string"},
          "url": {"type": "string"}
        },
        "required": ["title", "url"]
      }
    }"#,
            $extra,
            r#"
  },
  "required": "#,
            $required,
            "\n}"
        )
    };
}

/// The JSON Schema (as JSON text) for the `marks` output: `GeminiRequest.json_schema`, sent as
/// `responseJsonSchema`. `source_kind` and `sources` (indexes into the top-level `sources`, from 0) say where
/// an answer's facts come from. Keep the Explain prompt's description of the JSON in step with it.
pub const MARKS_SCHEMA: &str = marks_schema!("", r#"["items", "sources"]"#);

/// `MARKS_SCHEMA` plus a required top-level `prompts`: one entry per PROMPT box the Handwritten prompt query
/// followed, with its number and the instruction as read.
pub const PROMPT_MARKS_SCHEMA: &str = marks_schema!(
    r#",
    "prompts": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "id": {"type": "integer"},
          "text": {"type": "string"}
        },
        "required": ["id", "text"]
      }
    }"#,
    r#"["items", "sources", "prompts"]"#
);

/// Written to `ai/settings.ini` when it is missing. Prices are US dollars; edit them when Google's change.
pub const DEFAULT_SETTINGS: &str = "\
; Grimoire Ask settings.
; model: used by every query that has no model of its own in queries.ini.
model = gemini-3.8-flash
; monthly_cap: a soft limit in US dollars; Ask refuses new runs once the month's estimate reaches it.
monthly_cap = 8.00
; nearby_radius: how many pages on each side of a page the \"nearby\" context adds (0 to 5).
nearby_radius = 1
; thinking: how hard the model thinks before it answers: minimal, low, medium or high (more is slower and dearer).
thinking = low
; Book digest settings.
; digest_model: the model used for each chapter digest, recap and split.
digest_model = gemini-3.1-flash-lite
; digest_auto: on builds the digest of a chapter as you read past it.
digest_auto = on
; digest_min_pages: a notebook needs this many document pages to count as a book.
digest_min_pages = 60
; digest_chunk: pages per chapter when nothing marks chapter starts (1 to 200).
digest_chunk = 20
; recap_after_days: 0 turns off the automatic \"Where was I?\" recap (0 to 365).
recap_after_days = 3

; Prices per model: input_per_m and output_per_m are dollars per million tokens (thinking counts as output);
; search_per_k is dollars per thousand web searches after the free_searches of each month.
; gemini-3.8-flash doubles on 2027-01-01 (1.50 and 7.50): change them then.
; The Flash-Lite models have built-in prices; add [price <model>] to change one.
[price gemini-3.8-flash]
input_per_m = 0.75
output_per_m = 3.75
search_per_k = 14
free_searches = 5000
";

/// Written to `ai/queries.ini` when it is missing. A prompt continues over the indented lines below it.
pub const DEFAULT_QUERIES: &str = "\
; Grimoire Ask queries. Edit the prompts, or add a [section] of your own.
; label     what the Ask sheet shows
; output    marks (one answer per mark, with badges) | page (one typeset page)
; pages     this-page | new-marks (marks output only) | section
; context   nearby | section | digest (books only) | whole-book
; web       on | off (Google search)
; placement after (right after the page asked about) | before-document
; model     optional; defaults to the model in settings.ini
; thinking  optional; minimal | low | medium | high, defaults to settings.ini
; prompt    the instructions; continue it over indented lines

[explain-marks]
label = Explain my marks
output = marks
pages = new-marks
context = nearby
web = on
thinking = medium
prompt = You are helping a student who reads news and history PDFs on an e-ink tablet and marks
  what they do not understand. The images show the PDF with the reader's pen marks on top.
  Marks in light grey are already answered: skip them.

  Answer every unanswered mark. A mark is a question about the text it touches: a \"?\", a handwritten
  question, \"explain\" or \"need explanation\" (also bracketing several lines), or a bare circle with
  no words. A bare circle counts as a question: explain the circled text. Underlines and highlights
  alone are emphasis, not questions. Skip a mark you cannot read.

  Answer in the language the reader's question is written in; default to English. Words from languages written in Arabic
  script (Pashto, Urdu, Arabic, Persian) may be written in their own script, with a transliteration in
  brackets on first mention. Prefer what the text itself explains, then the web, then general
  knowledge, and say which in source_kind (text, web or background). For anything about current events, recent results, or facts that may have changed, run a Google
  search before answering; if you did not search, do not label the answer web. Keep each answer short: a
  definition, then why it matters here. Never invent a source. On recent events, say
  \"not sure\" rather than guess.

  Reply with JSON only: {\"items\": [...], \"sources\": [...]}. Each item has page (the page number
  given for that image), box ([ymin, xmin, ymax, xmax], each 0 to 1000, around
  the WHOLE mark: the circle, bracket or \"?\" and any handwritten words that belong to it), quote
  (the marked text), question (what was asked), answer,
  source_kind and sources (positions, from 0, in the top-level sources list, whose entries have a
  title and a url). If there is nothing to answer, items and sources are empty.

[check-notes]
label = Check my notes
output = page
pages = this-page
context = nearby
web = off
placement = after
prompt = You are helping a student who reads news and history PDFs and writes handwritten notes
  about them. The first image is the reader's notes page; the pages around it are the source.

  Compare the notes with the source and list what is wrong, unclear or missing. Quote the note or
  say which item it is, then give the correction or the missing point and where the source says so.
  Start with what is right, in one line. Mark bracketed or \"?\" items for a fuller explanation.

  Answer in the language the reader's question is written in; default to English. Words from languages written in Arabic
  script (Pashto, Urdu, Arabic, Persian) may be written in their own script, with a transliteration in
  brackets on first mention. Prefer the source text, then general knowledge, and say which.
  Be brief and plain. Never invent a source. Say \"not sure\" rather than guess on recent events.
  Use light Markdown only: short headings, bullets, bold and numbered lists. No tables.

[background-brief]
label = Background brief
output = page
pages = this-page
context = nearby
web = on
placement = before-document
prompt = You are helping a student who is about to read the pages shown, from a news or history PDF.
  Write a short brief to read before the text, with these headings: Who's who (people, parties and
  places, one line each), Timeline (the dates that matter, oldest first) and Key terms (a plain
  definition and why it matters here).

  Answer in the language the reader's question is written in; default to English. Words from languages written in Arabic
  script (Pashto, Urdu, Arabic, Persian) may be written in their own script, with a transliteration in
  brackets on first mention. Say what the text assumes the reader knows. Prefer the text,
  then the web, then general knowledge, and say which for each fact. For anything about current events, recent results, or facts that may have changed, run a Google
  search before answering; if you did not search, do not label the answer web. Never invent a source. On
  recent events, say \"not sure\" rather than guess. Keep it to one page.
  Use light Markdown only: short headings, bullets, bold and numbered lists. No tables.

[quiz-me]
label = Quiz me
output = page
pages = this-page
context = nearby
web = off
placement = after
prompt = You are helping a student who reads news and history PDFs and wants to check they
  remember what they read. Write 5 to 8 recall questions about the pages shown, in the order the text
  gives its points. Ask for facts, causes and meanings the reader can answer in a sentence.

  Then a line with only three dashes (---), then the answers, numbered the same, each in a line or two
  and naming where the text says it.

  Answer in the language the reader's question is written in; default to English. Words from languages written in Arabic
  script (Pashto, Urdu, Arabic, Persian) may be written in their own script, with a transliteration in
  brackets on first mention. Use only what the text says or well-known background, and say
  \"not sure\" rather than guess on recent events. Never invent a source.
  Use light Markdown only: bold and numbered lists. No tables.

[pashto]
label = Pashto tutor
output = marks
pages = new-marks
context = nearby
web = off
thinking = medium
prompt = Act as a professional, encouraging Pashto guide for a student who is learning Pashto from Pashto
  books and from their own writing. The images show the pages with the reader's pen marks on top.
  Marks in light grey are already answered: skip them. Only answer marks the reader made with the
  pen; printed headings and printed text are not marks. Always be kind, patient and encouraging.

  Script: write all Pashto words, sentences, corrections and the standard version in Pashto script,
  with Pashto letter forms (ی ې ۍ ئ, ک, ه, ټ ډ ړ ڼ ښ ږ ځ څ), never Arabic ي or ك. Add vowel marks
  (zabar, zer, pesh) only where they tell two words apart or where the book prints them. In each
  answer, on first mention of a Pashto word or sentence add its transliteration in round brackets
  right after it as a pronunciation aid; use this one scheme every time for the transliteration. Long vowels ā ē ī ō
  ū; schwa ə; retroflex ṭ ḍ ř ṇ; ts and dz; ښ as ĥ (northern speakers say kh) and ږ as ǵ (northern
  speakers say g): note it when relevant; other letters as in English. Use only the letters in this
  key; never combining accents. Point out confusable pairs (ř vs r, ṭ vs t, ḍ vs d) when they matter. Pronunciation follows standard central written Pashto; when northern
  (Peshawari, Yusufzai) or southern (Kandahari) speech differs, give that variant too.

  Two kinds of mark. (1) A word or phrase of printed Pashto that is circled, or underlined with a
  \"?\" (a bare circle counts): give its meaning in English, its pronunciation in the scheme above
  (mark the stress when it changes the meaning), its root or dictionary form and part of speech, one
  grammar note if useful (gender, number, case or oblique, verb tense or aspect, ergative past), and
  one short example sentence in Pashto script with its English. For a verb, the dictionary form is
  the infinitive: also give the imperfective (present) and perfective stems, and say if it is a
  compound with a light verb (kawəl, kedəl). For a noun or adjective, give the gender with the
  plural and oblique forms together.
  (2) Pashto the reader wrote by hand (a sentence to check, a question, a description, anything): if
  the handwriting is ambiguous, first state how you read it. Then the answer has three short
  labelled paragraphs, each starting on a new paragraph (after a blank line) with its label in bold
  (**Corrections:**). \"Corrections:\" point out spelling, grammar and colloquial or non-standard
  words in what they wrote, and give the standard form; whenever you replace a colloquial word with
  a literary one, add its simple meaning in the same brackets after an equals sign, as in
  (mafkūra = idea), so they need no dictionary; if all is correct,
  say so. Describe letter-level spelling mistakes in words, such as \"wrote ت where ټ is needed\",
  because a small difference of dots or marks is easy to miss. \"Standard version:\" their whole message rewritten in
  correct, standard literary Pashto. \"Answer:\" then answer their actual question or request clearly
  and in detail. Follow any handwritten instruction the reader wrote. For a printed word with no
  handwritten Pashto, leave out Corrections and Standard version.

  Skip a mark you cannot read, and say \"not sure\" rather than guess a meaning. Explain in English
  unless the reader wrote their question in another language.

  Reply with JSON only: {\"items\": [...], \"sources\": []}. Each item has page (the page number
  given for that image), box ([ymin, xmin, ymax, xmax], each 0 to 1000, around
  the WHOLE mark: the circle, bracket or \"?\" and any handwritten words that belong to it), quote
  (the marked Pashto, in Pashto script, exactly as written in the book, including its marks, without
  correcting it), question (what was asked), answer,
  source_kind (text or background) and sources (an empty list). If there is nothing to answer,
  items is empty.
";

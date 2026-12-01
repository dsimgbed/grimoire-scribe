//! Ask: the Gemini `generateContent` request body and its response, without the network. The body
//! is streamed to a writer (a page image or a PDF is base64 in a small buffer, never whole in
//! memory); the reply is read with `json_min` into a fixed token array, and anything it cannot
//! hold, or that is not a whole answer (cut off, blocked, empty), is an error, never half an answer.

use crate::json_min::{json_get, json_int, json_parse, json_string, JsonTok, JsonType};
use crate::net_curl::{base64_encode_to, NetError};
use std::io::{self, Write};
use std::path::PathBuf;

/// One piece of the user turn, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// A PNG file, sent inline at high media resolution.
    Png(PathBuf),
    /// A PDF file, sent inline.
    Pdf(PathBuf),
    /// A file already uploaded through the Files API.
    FileUri { uri: String, mime: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeminiRequest {
    pub model: String,
    pub system: String,
    pub parts: Vec<Part>,
    /// Ground the answer with Google Search.
    pub web_search: bool,
    /// JSON text put verbatim as `responseJsonSchema` (and the answer is then JSON).
    pub json_schema: Option<String>,
    /// `thinkingLevel`: "minimal", "low", "medium" or "high".
    pub thinking: Option<String>,
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub title: String,
    pub uri: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub prompt: u32,
    pub cached: u32,
    pub output: u32,
    pub thoughts: u32,
    pub tool_prompt: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeminiAnswer {
    pub text: String,
    pub sources: Vec<Source>,
    pub queries: Vec<String>,
    pub usage: Usage,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GeminiError {
    Net(NetError),
    /// 401/403, or a 400 that says the API key is not valid.
    KeyRejected,
    /// 429: out of quota or rate limited.
    Quota,
    /// The request is bigger than the API takes inline.
    TooLarge,
    /// The prompt or the answer was stopped by a safety filter: the reason as the API gives it.
    Blocked(String),
    /// The answer hit the output-token cap (`MAX_TOKENS`): it is cut off, so it is not used.
    Truncated,
    BadResponse(String),
    /// Search grounding cannot be combined with a JSON schema on this model (the caller retries
    /// without one of them).
    SchemaWithSearchUnsupported,
}

// ---------------------------------------------------------------------------------------------
// The request body

/// `s` as a JSON string literal.
fn json_str(s: &str, out: &mut dyn Write) -> io::Result<()> {
    let mut buf = String::with_capacity(s.len() + 2);
    buf.push('"');
    for c in s.chars() {
        match c {
            '"' => buf.push_str("\\\""),
            '\\' => buf.push_str("\\\\"),
            '\n' => buf.push_str("\\n"),
            '\r' => buf.push_str("\\r"),
            '\t' => buf.push_str("\\t"),
            c if (c as u32) < 0x20 => buf.push_str(&format!("\\u{:04x}", c as u32)),
            c => buf.push(c),
        }
    }
    buf.push('"');
    out.write_all(buf.as_bytes())
}

fn inline_part(path: &PathBuf, mime: &str, resolution: bool, out: &mut dyn Write) -> io::Result<()> {
    let mut f = std::fs::File::open(path)?;
    write!(out, "{{\"inline_data\":{{\"mime_type\":\"{mime}\",\"data\":\"")?;
    base64_encode_to(&mut f, out)?;
    out.write_all(b"\"}")?;
    if resolution {
        out.write_all(b",\"media_resolution\":{\"level\":\"MEDIA_RESOLUTION_HIGH\"}")?;
    }
    out.write_all(b"}")
}

/// Writes the request's JSON body. Images and PDFs are read from their files and encoded as they go.
pub fn write_request_body(r: &GeminiRequest, out: &mut dyn Write) -> io::Result<()> {
    out.write_all(b"{")?;
    if !r.system.is_empty() {
        out.write_all(b"\"systemInstruction\":{\"parts\":[{\"text\":")?;
        json_str(&r.system, out)?;
        out.write_all(b"}]},")?;
    }
    out.write_all(b"\"contents\":[{\"role\":\"user\",\"parts\":[")?;
    for (i, p) in r.parts.iter().enumerate() {
        if i > 0 {
            out.write_all(b",")?;
        }
        match p {
            Part::Text(t) => {
                out.write_all(b"{\"text\":")?;
                json_str(t, out)?;
                out.write_all(b"}")?;
            }
            Part::Png(path) => inline_part(path, "image/png", true, out)?,
            Part::Pdf(path) => inline_part(path, "application/pdf", false, out)?,
            Part::FileUri { uri, mime } => {
                out.write_all(b"{\"file_data\":{\"mime_type\":")?;
                json_str(mime, out)?;
                out.write_all(b",\"file_uri\":")?;
                json_str(uri, out)?;
                out.write_all(b"}}")?;
            }
        }
    }
    out.write_all(b"]}]")?;
    if r.web_search {
        out.write_all(b",\"tools\":[{\"google_search\":{}}]")?;
    }
    let mut cfg: Vec<String> = Vec::new();
    if let Some(schema) = &r.json_schema {
        cfg.push("\"responseMimeType\":\"application/json\"".to_string());
        cfg.push(format!("\"responseJsonSchema\":{}", schema.trim()));
    }
    if let Some(level) = &r.thinking {
        let mut lv = Vec::new();
        json_str(level, &mut lv)?;
        cfg.push(format!("\"thinkingConfig\":{{\"thinkingLevel\":{}}}", String::from_utf8_lossy(&lv)));
    }
    if r.max_output_tokens > 0 {
        cfg.push(format!("\"maxOutputTokens\":{}", r.max_output_tokens));
    }
    if !cfg.is_empty() {
        write!(out, ",\"generationConfig\":{{{}}}", cfg.join(","))?;
    }
    out.write_all(b"}")
}

// ---------------------------------------------------------------------------------------------
// The response

/// How many JSON tokens a reply may hold (a token is 20 bytes: 1.25 MB on the heap while parsing).
const MAX_TOKENS: usize = 65_536;
/// How much of an error message is kept for an unknown failure.
const MSG_CUT: usize = 300;

struct Doc<'a> {
    text: &'a [u8],
    toks: &'a [JsonTok],
}

impl Doc<'_> {
    fn get(&self, obj: i32, key: &str) -> i32 {
        json_get(self.text, self.toks, obj, key)
    }
    fn path(&self, mut at: i32, keys: &[&str]) -> i32 {
        for k in keys {
            at = self.get(at, k);
            if at < 0 {
                return -1;
            }
        }
        at
    }
    fn string(&self, t: i32) -> Option<String> {
        if t < 0 {
            return None;
        }
        let mut out = Vec::new();
        if json_string(self.text, &self.toks[t as usize], &mut out, self.text.len() + 1) {
            Some(String::from_utf8_lossy(&out).into_owned())
        } else {
            None
        }
    }
    fn uint(&self, t: i32) -> u32 {
        let mut v = 0;
        if t >= 0 && json_int(self.text, &self.toks[t as usize], &mut v) {
            v.max(0) as u32
        } else {
            0
        }
    }
    /// The items of the array at `t` (none for a missing or non-array token).
    fn items(&self, t: i32) -> Vec<i32> {
        let mut v = Vec::new();
        if t < 0 || self.toks[t as usize].type_ != JsonType::Array {
            return v;
        }
        let mut at = t + 1;
        for _ in 0..self.toks[t as usize].size {
            if at as usize >= self.toks.len() {
                break;
            }
            v.push(at);
            at = self.toks[at as usize].next;
        }
        v
    }
}

fn with_doc<T>(body: &[u8], f: impl FnOnce(&Doc) -> T) -> Option<T> {
    let mut toks = vec![JsonTok::default(); MAX_TOKENS];
    let n = json_parse(body, &mut toks);
    if n <= 0 || toks[0].type_ != JsonType::Object {
        return None;
    }
    toks.truncate(n as usize);
    Some(f(&Doc { text: body, toks: &toks }))
}

fn cut(s: &str) -> String {
    s.chars().take(MSG_CUT).collect()
}

/// A non-2xx reply, from its status and the `error.message` it carries.
fn parse_error(status: u16, body: &[u8]) -> GeminiError {
    let msg = with_doc(body, |d| d.string(d.path(0, &["error", "message"]))).flatten().unwrap_or_else(|| {
        let head = &body[..body.len().min(4096)];
        String::from_utf8_lossy(head).into_owned()
    });
    let low = msg.to_lowercase();
    if status == 401 || status == 403 || low.contains("api key not valid") || low.contains("api_key_invalid") {
        GeminiError::KeyRejected
    } else if status == 429 {
        GeminiError::Quota
    } else if status == 413 || low.contains("payload size") || low.contains("request is too large") {
        GeminiError::TooLarge
    } else if status == 400 && low.contains("tool") && (low.contains("mime") || low.contains("responsejsonschema") || low.contains("response schema")) {
        GeminiError::SchemaWithSearchUnsupported
    } else {
        GeminiError::Net(NetError::Http(status, cut(msg.trim())))
    }
}

/// Reads a `generateContent` reply. `status` is the HTTP status; `body` is the reply's bytes.
pub fn parse_response(status: u16, body: &[u8]) -> Result<GeminiAnswer, GeminiError> {
    if !(200..300).contains(&status) {
        return Err(parse_error(status, body));
    }
    let parsed = with_doc(body, |d| -> Result<GeminiAnswer, GeminiError> {
        let bad = |why: &str| GeminiError::BadResponse(why.to_string());
        if let Some(why) = d.string(d.path(0, &["promptFeedback", "blockReason"])) {
            return Err(GeminiError::Blocked(why));
        }
        let cand = d.items(d.get(0, "candidates")).first().copied().ok_or_else(|| bad("no candidates"))?;
        match d.string(d.get(cand, "finishReason")).as_deref() {
            None | Some("STOP") | Some("FINISH_REASON_UNSPECIFIED") => {}
            Some("MAX_TOKENS") => return Err(GeminiError::Truncated),
            Some(
                why @ ("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY" | "IMAGE_PROHIBITED_CONTENT"
                | "IMAGE_RECITATION" | "LANGUAGE"),
            ) => return Err(GeminiError::Blocked(why.to_string())),
            Some(other) => return Err(GeminiError::BadResponse(format!("finishReason {}", cut(other)))),
        }
        let mut text = String::new();
        for p in d.items(d.path(cand, &["content", "parts"])) {
            let is_thought = d.get(p, "thought");
            if is_thought >= 0 && d.toks[is_thought as usize].type_ == JsonType::True {
                continue;
            }
            if let Some(t) = d.string(d.get(p, "text")) {
                text.push_str(&t);
            }
        }
        if text.trim().is_empty() {
            return Err(bad("empty answer"));
        }
        let g = d.get(cand, "groundingMetadata");
        let queries = d.items(d.get(g, "webSearchQueries")).into_iter().filter_map(|t| d.string(t)).collect();
        let sources = d
            .items(d.get(g, "groundingChunks"))
            .into_iter()
            .filter_map(|c| {
                let w = d.get(c, "web");
                let uri = d.string(d.get(w, "uri"))?;
                Some(Source { title: d.string(d.get(w, "title")).unwrap_or_default(), uri })
            })
            .collect();
        let u = d.get(0, "usageMetadata");
        let usage = Usage {
            prompt: d.uint(d.get(u, "promptTokenCount")),
            cached: d.uint(d.get(u, "cachedContentTokenCount")),
            output: d.uint(d.get(u, "candidatesTokenCount")),
            thoughts: d.uint(d.get(u, "thoughtsTokenCount")),
            tool_prompt: d.uint(d.get(u, "toolUsePromptTokenCount")),
        };
        Ok(GeminiAnswer { text, sources, queries, usage })
    });
    parsed.unwrap_or_else(|| Err(GeminiError::BadResponse("the reply is not a JSON object this reader can hold".to_string())))
}

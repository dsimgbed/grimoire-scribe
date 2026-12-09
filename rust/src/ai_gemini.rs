//! Ask: the Gemini `generateContent` request body and its response, without the network. The body
//! is streamed to a writer (a page image or a PDF is base64 in a small buffer, never whole in
//! memory); the reply is read with `json_min` into a fixed token array, and anything it cannot
//! hold, or that is not a whole answer (cut off, blocked, empty), is an error, never half an answer.

use crate::json_min::{json_get, json_int, json_parse, json_string, JsonTok, JsonType};
use crate::net_curl::{base64_encode_to, NetError};
use crate::net_curl::{curl_run, scrub, CurlCall};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Gemini's `media_resolution` for an inline picture (digest pages use Medium, title crops Low). // fork: Digest
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaRes {
    /// `MEDIA_RESOLUTION_LOW`: about 280 tokens a page.
    Low,
    /// `MEDIA_RESOLUTION_MEDIUM`: about 560 tokens a page, for document text.
    Medium,
    /// `MEDIA_RESOLUTION_HIGH`: the level Ask's pages have always used.
    High,
}

/// One piece of the user turn, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// A PNG file, sent inline at high media resolution.
    Png(PathBuf),
    /// A PNG file sent inline at the given media resolution. // fork: Digest
    PngAt(PathBuf, MediaRes),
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

fn inline_part(path: &PathBuf, mime: &str, resolution: Option<MediaRes>, out: &mut dyn Write) -> io::Result<()> {
    let mut f = std::fs::File::open(path)?;
    write!(out, "{{\"inline_data\":{{\"mime_type\":\"{mime}\",\"data\":\"")?;
    base64_encode_to(&mut f, out)?;
    out.write_all(b"\"}")?;
    if let Some(res) = resolution {
        // fork: Digest — Ask's Part::Png still emits HIGH; the digest's pages emit Low or Medium.
        let level = match res {
            MediaRes::Low => "MEDIA_RESOLUTION_LOW",
            MediaRes::Medium => "MEDIA_RESOLUTION_MEDIUM",
            MediaRes::High => "MEDIA_RESOLUTION_HIGH",
        };
        write!(out, ",\"media_resolution\":{{\"level\":\"{level}\"}}")?;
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
            Part::Png(path) => inline_part(path, "image/png", Some(MediaRes::High), out)?,
            Part::PngAt(path, res) => inline_part(path, "image/png", Some(*res), out)?, // fork: Digest
            Part::Pdf(path) => inline_part(path, "application/pdf", None, out)?,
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

/// Whether a JSON string's raw bytes decode to a NUL: a raw 0 byte or an escaped `\u0000` (an
/// escaped backslash followed by `u0000` is not one).
fn has_nul(raw: &[u8]) -> bool {
    let mut i = 0;
    while i < raw.len() {
        match raw[i] {
            0 => return true,
            b'\\' => {
                if raw.get(i + 1) == Some(&b'u') && raw.get(i + 2..i + 6) == Some(b"0000") {
                    return true;
                }
                i += 2;
            }
            _ => i += 1,
        }
    }
    false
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
    // (a 403 that is about a file, as a deleted upload gets, is not a refused key)
    let about_file = low.contains("file") && !low.contains("api key") && !low.contains("api_key");
    if (status == 401 || status == 403) && about_file {
        GeminiError::Net(NetError::Http(status, cut(msg.trim())))
    } else if status == 401 || status == 403 || low.contains("api key not valid") || low.contains("api_key_invalid") {
        GeminiError::KeyRejected
    } else if status == 429 {
        GeminiError::Quota
    } else if status == 413 || low.contains("payload size") || low.contains("request is too large") {
        GeminiError::TooLarge
    } else if status == 400 && low.contains("tool") && (low.contains("mime") || low.contains("responsejsonschema") || low.contains("response schema")) {
        // Matches the API's current error wording ("Tool use with a response mime type ... is unsupported"); it may need widening.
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
            let tt = d.get(p, "text");
            if tt >= 0 && has_nul(&d.text[d.toks[tt as usize].start as usize..d.toks[tt as usize].end as usize]) {
                // json_string would stop at the NUL and hand back a silently shortened answer.
                return Err(bad("the answer text holds a NUL"));
            }
            if let Some(t) = d.string(tt) {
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

// ---------------------------------------------------------------------------------------------
// The transport

const API: &str = "https://generativelanguage.googleapis.com";
/// A model call can think and search for a while.
const GENERATE_TIMEOUT_S: u32 = 480;
const UPLOAD_START_TIMEOUT_S: u32 = 60;
/// The bytes of a big PDF over a slow link.
const UPLOAD_BYTES_TIMEOUT_S: u32 = 900;
const POLL_TIMEOUT_S: u32 = 30;
/// How often the Files API is asked whether an uploaded file is ready, and for how long.
const POLL_EVERY: Duration = Duration::from_secs(2);
const POLL_FOR: Duration = Duration::from_secs(60);
/// The most of a reply that is read (the token cap rejects most of what is bigger anyway).
const MAX_REPLY: u64 = 16 << 20;

/// What the transport needs: the curl to run, the API key (sent only as a secret header) and a
/// directory for the per-call files. Two calls must not use one work dir at the same time.
pub struct AiNet {
    pub curl: String,
    pub key: String,
    pub work_dir: PathBuf,
}

static CALL_SEQ: AtomicU32 = AtomicU32::new(0);

/// The request, reply and header files of one call: fresh names (so a stale reply can never be
/// read), removed again when this is dropped.
struct Scratch {
    req: PathBuf,
    resp: PathBuf,
    hdr: PathBuf,
}

impl Scratch {
    fn new(n: &AiNet) -> Scratch {
        let _ = std::fs::create_dir_all(&n.work_dir);
        let id = format!("ask-{}-{}", std::process::id(), CALL_SEQ.fetch_add(1, Ordering::Relaxed));
        let s = Scratch {
            req: n.work_dir.join(format!("{id}.req")),
            resp: n.work_dir.join(format!("{id}.resp")),
            hdr: n.work_dir.join(format!("{id}.hdr")),
        };
        s.clean();
        s
    }
    fn clean(&self) {
        for p in [&self.req, &self.resp, &self.hdr] {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.clean();
    }
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    /// The response headers (empty unless asked for).
    headers: String,
}

fn io_err(what: &str, e: io::Error) -> GeminiError {
    GeminiError::Net(NetError::Setup(format!("{what}: {e}")))
}

fn read_capped(p: &Path) -> Vec<u8> {
    let mut v = Vec::new();
    if let Ok(f) = std::fs::File::open(p) {
        let _ = f.take(MAX_REPLY).read_to_end(&mut v);
    }
    v
}

/// One curl call with the key as the secret header; an HTTP error is read as the API's error.
fn exec(
    n: &AiNet,
    s: &Scratch,
    url: &str,
    method: &str,
    headers: Vec<String>,
    body: Option<&Path>,
    want_headers: bool,
    timeout_s: u32,
) -> Result<Reply, GeminiError> {
    let call = CurlCall {
        curl: &n.curl,
        url,
        method,
        secret_header: Some(("x-goog-api-key", &n.key)),
        headers,
        body_file: body,
        out_file: &s.resp,
        header_out_file: if want_headers { Some(&s.hdr) } else { None },
        work_dir: &n.work_dir,
        timeout_s,
        max_filesize: None,
    };
    match curl_run(&call) {
        Ok(r) => {
            let headers = if want_headers { String::from_utf8_lossy(&read_capped(&s.hdr)).into_owned() } else { String::new() };
            Ok(Reply { status: r.status, body: read_capped(&s.resp), headers })
        }
        // (the key is taken out of the body before parse_error cuts the message: a cut must not leave its front)
        Err(NetError::Http(status, _)) => Err(parse_error(status, scrub(&String::from_utf8_lossy(&read_capped(&s.resp)), &n.key).as_bytes())),
        Err(e) => Err(GeminiError::Net(e)),
    }
}

fn json_headers() -> Vec<String> {
    vec!["Content-Type: application/json".to_string()]
}

/// One `generateContent` call.
fn generate_once(n: &AiNet, r: &GeminiRequest) -> Result<GeminiAnswer, GeminiError> {
    let s = Scratch::new(n);
    {
        let f = std::fs::File::create(&s.req).map_err(|e| io_err("cannot write the request", e))?;
        let mut w = io::BufWriter::new(f);
        write_request_body(r, &mut w).and_then(|_| w.flush()).map_err(|e| io_err("cannot write the request", e))?;
    }
    let url = format!("{API}/v1beta/models/{}:generateContent", r.model);
    let reply = exec(n, &s, &url, "POST", json_headers(), Some(&s.req), false, GENERATE_TIMEOUT_S)?;
    parse_response(reply.status, &reply.body)
}

fn add_usage(a: Usage, b: Usage) -> Usage {
    Usage {
        prompt: a.prompt.saturating_add(b.prompt),
        cached: a.cached.saturating_add(b.cached),
        output: a.output.saturating_add(b.output),
        thoughts: a.thoughts.saturating_add(b.thoughts),
        tool_prompt: a.tool_prompt.saturating_add(b.tool_prompt),
    }
}

/// Asks the model. When search grounding and a JSON schema are both wanted and the model refuses
/// the pair, it asks twice: first grounded without the schema, then (no tools) for the schema'd
/// answer, given the grounded text before the original parts. The sources and queries are the first
/// call's; the usage is both calls'.
pub fn gemini_generate(n: &AiNet, r: &GeminiRequest) -> Result<GeminiAnswer, GeminiError> {
    match generate_once(n, r) {
        Err(GeminiError::SchemaWithSearchUnsupported) if r.web_search && r.json_schema.is_some() => {}
        other => return other,
    }
    let grounded = generate_once(n, &GeminiRequest { json_schema: None, ..r.clone() })?;
    let mut parts = vec![Part::Text(grounded.text.clone())];
    parts.extend(r.parts.iter().cloned());
    let shaped = generate_once(n, &GeminiRequest { web_search: false, parts, ..r.clone() })?;
    Ok(GeminiAnswer {
        text: shaped.text,
        sources: grounded.sources,
        queries: grounded.queries,
        usage: add_usage(grounded.usage, shaped.usage),
    })
}

/// A file in the Files API, as a request part refers to it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRef {
    pub uri: String,
    pub mime: String,
}

/// The value of response header `name` (any case), the last one if repeated.
fn header_value(headers: &str, name: &str) -> Option<String> {
    headers
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
        .next_back()
        .filter(|v| !v.is_empty())
}

/// A file object as the Files API gives it (`{"file":{...}}` or the bare object): its name, uri,
/// mime type and state.
struct FileInfo {
    name: String,
    uri: String,
    mime: Option<String>,
    state: String,
}

fn parse_file(body: &[u8]) -> Result<FileInfo, GeminiError> {
    with_doc(body, |d| {
        let f = match d.get(0, "file") {
            t if t >= 0 => t,
            _ => 0,
        };
        FileInfo {
            name: d.string(d.get(f, "name")).unwrap_or_default(),
            uri: d.string(d.get(f, "uri")).unwrap_or_default(),
            mime: d.string(d.get(f, "mimeType")),
            state: d.string(d.get(f, "state")).unwrap_or_default(),
        }
    })
    .ok_or_else(|| GeminiError::BadResponse("the file reply is not a JSON object".to_string()))
}

/// A file name the poll URL may safely be built from (`files/abc-1`).
fn file_name_ok(name: &str) -> bool {
    name.starts_with("files/") && name.len() > 6 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '/') && !name.contains("//")
}

/// Uploads `path` through the resumable Files API and waits until it is ready (polls every 2 s,
/// for at most 60 s, else `BadResponse("file not ready")`).
pub fn gemini_upload_file(n: &AiNet, path: &Path, mime: &str, display_name: &str) -> Result<FileRef, GeminiError> {
    gemini_upload_file_with_poll(n, path, mime, display_name, POLL_EVERY, POLL_FOR)
}

/// `gemini_upload_file` with its poll interval and total wait given (for tests).
#[doc(hidden)]
pub fn gemini_upload_file_with_poll(
    n: &AiNet,
    path: &Path,
    mime: &str,
    display_name: &str,
    poll_every: Duration,
    poll_for: Duration,
) -> Result<FileRef, GeminiError> {
    let len = std::fs::metadata(path).map_err(|e| io_err("cannot read the file to upload", e))?.len();
    // 1. start: the size and type up front, the upload URL in a reply header.
    let upload_url = {
        let s = Scratch::new(n);
        let mut body = Vec::new();
        body.extend_from_slice(b"{\"file\":{\"display_name\":");
        json_str(display_name, &mut body).map_err(|e| io_err("cannot write the request", e))?;
        body.extend_from_slice(b"}}");
        std::fs::write(&s.req, &body).map_err(|e| io_err("cannot write the request", e))?;
        let mut headers = vec![
            "X-Goog-Upload-Protocol: resumable".to_string(),
            "X-Goog-Upload-Command: start".to_string(),
            format!("X-Goog-Upload-Header-Content-Length: {len}"),
            format!("X-Goog-Upload-Header-Content-Type: {mime}"),
        ];
        headers.extend(json_headers());
        let url = format!("{API}/upload/v1beta/files");
        let reply = exec(n, &s, &url, "POST", headers, Some(&s.req), true, UPLOAD_START_TIMEOUT_S)?;
        match header_value(&reply.headers, "x-goog-upload-url") {
            // The key goes to this URL too, so never over plain http.
            Some(u) if u.starts_with("https://") => u,
            _ => return Err(GeminiError::BadResponse("no upload URL in the reply".to_string())),
        }
    };
    // 2. the bytes, finalizing.
    let mut file = {
        let s = Scratch::new(n);
        let headers = vec!["X-Goog-Upload-Offset: 0".to_string(), "X-Goog-Upload-Command: upload, finalize".to_string()];
        let reply = exec(n, &s, &upload_url, "POST", headers, Some(path), false, UPLOAD_BYTES_TIMEOUT_S)?;
        parse_file(&reply.body)?
    };
    // 3. wait until it is ACTIVE.
    let began = Instant::now();
    loop {
        match file.state.as_str() {
            "ACTIVE" if !file.uri.is_empty() => {
                return Ok(FileRef { uri: file.uri, mime: file.mime.unwrap_or_else(|| mime.to_string()) });
            }
            "FAILED" => return Err(GeminiError::BadResponse("file processing failed".to_string())),
            _ => {}
        }
        if began.elapsed() >= poll_for {
            return Err(GeminiError::BadResponse("file not ready".to_string()));
        }
        if !file_name_ok(&file.name) {
            return Err(GeminiError::BadResponse("the file reply has no usable name".to_string()));
        }
        std::thread::sleep(poll_every);
        let s = Scratch::new(n);
        let reply = exec(n, &s, &format!("{API}/v1beta/{}", file.name), "GET", Vec::new(), None, false, POLL_TIMEOUT_S)?;
        let name = file.name;
        file = parse_file(&reply.body)?;
        if file.name.is_empty() {
            file.name = name;
        }
    }
}

/// Whether trying the same call again later can help: the network is down or slow, the quota is
/// spent for now, or the server failed (5xx).
/// Whether the API refused a request because a file it names (an uploaded PDF) is gone or no longer usable: a
/// 4xx whose message mentions the file. (A 403 about a file that "may not exist" is how a deleted file is
/// reported; `parse_error` keeps such a reply apart from a refused key.)
pub fn gemini_file_gone(e: &GeminiError) -> bool {
    matches!(e, GeminiError::Net(NetError::Http(status, msg)) if (400..500).contains(status) && *status != 429 && msg.to_lowercase().contains("file"))
}

pub fn gemini_retryable(e: &GeminiError) -> bool {
    match e {
        GeminiError::Net(NetError::NoNetwork) | GeminiError::Net(NetError::Timeout) | GeminiError::Quota => true,
        GeminiError::Net(NetError::Http(status, _)) => *status >= 500,
        _ => false,
    }
}

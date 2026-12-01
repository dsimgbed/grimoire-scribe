//! Ask (Gemini from the Kindle): the request body and the response parser, ai_gemini.rs. Pure: no network.

mod testlib;
use grimoire::ai_gemini::*;
use grimoire::json_min::*;
use grimoire::net_curl::NetError;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use testlib::*;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/ai/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// A parsed JSON text with a path lookup: keys, and array indexes written as "0".
struct Doc {
    text: Vec<u8>,
    toks: Vec<JsonTok>,
}

impl Doc {
    fn new(text: Vec<u8>) -> Doc {
        let mut toks = vec![JsonTok::default(); 4096];
        let n = json_parse(&text, &mut toks);
        assert!(n > 0, "body does not parse: {}", String::from_utf8_lossy(&text));
        toks.truncate(n as usize);
        Doc { text, toks }
    }
    fn at(&self, path: &str) -> i32 {
        let mut t = 0;
        for k in path.split('.').filter(|k| !k.is_empty()) {
            t = match k.parse::<i32>() {
                Ok(i) => json_item(&self.toks, t, i),
                Err(_) => json_get(&self.text, &self.toks, t, k),
            };
            if t < 0 {
                return -1;
            }
        }
        t
    }
    fn has(&self, path: &str) -> bool {
        self.at(path) >= 0
    }
    fn s(&self, path: &str) -> String {
        let t = self.at(path);
        let mut out = Vec::new();
        if t >= 0 && json_string(&self.text, &self.toks[t as usize], &mut out, 1 << 20) {
            String::from_utf8_lossy(&out).into_owned()
        } else {
            String::new()
        }
    }
    fn n(&self, path: &str) -> i32 {
        let t = self.at(path);
        let mut v = -1;
        if t >= 0 {
            json_int(&self.text, &self.toks[t as usize], &mut v);
        }
        v
    }
}

fn req(parts: Vec<Part>) -> GeminiRequest {
    GeminiRequest {
        model: "gemini-3.8-flash".into(),
        system: "You are a reading assistant.".into(),
        parts,
        web_search: false,
        json_schema: None,
        thinking: None,
        max_output_tokens: 8192,
    }
}

fn body(r: &GeminiRequest) -> Doc {
    let mut out = Vec::new();
    write_request_body(r, &mut out).unwrap();
    Doc::new(out)
}

fn tmp_file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = PathBuf::from(tl_tmp()).join("ask-gemini");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn body_has_parts_and_tools() {
    let png = tmp_file("p.png", &[1, 2, 3]);
    let mut r = req(vec![Part::Text("Explain \"my\" marks\n".into()), Part::Png(png)]);
    r.web_search = true;
    r.thinking = Some("medium".into());
    r.json_schema = Some("{\"type\":\"object\"}".into());
    let d = body(&r);
    check!(d.s("systemInstruction.parts.0.text") == "You are a reading assistant.");
    check!(d.s("contents.0.role") == "user");
    check!(d.s("contents.0.parts.0.text") == "Explain \"my\" marks\n");
    check!(d.s("contents.0.parts.1.inline_data.mime_type") == "image/png");
    check!(d.s("contents.0.parts.1.inline_data.data") == "AQID");
    check!(d.s("contents.0.parts.1.media_resolution.level") == "MEDIA_RESOLUTION_HIGH");
    check!(d.has("tools.0.google_search"));
    check!(d.s("generationConfig.responseMimeType") == "application/json");
    check!(d.s("generationConfig.responseJsonSchema.type") == "object");
    check!(d.s("generationConfig.thinkingConfig.thinkingLevel") == "medium");
    check!(d.n("generationConfig.maxOutputTokens") == 8192);
}

fn body_pdf_and_file_uri() {
    let pdf = tmp_file("p.pdf", b"%PDF-1");
    let r = req(vec![
        Part::Pdf(pdf),
        Part::FileUri { uri: "https://generativelanguage.googleapis.com/v1beta/files/abc".into(), mime: "application/pdf".into() },
    ]);
    let d = body(&r);
    check!(d.s("contents.0.parts.0.inline_data.mime_type") == "application/pdf");
    check!(d.s("contents.0.parts.0.inline_data.data") == "JVBERi0x");
    check!(!d.has("contents.0.parts.0.media_resolution"));
    check!(d.s("contents.0.parts.1.file_data.mime_type") == "application/pdf");
    check!(d.s("contents.0.parts.1.file_data.file_uri") == "https://generativelanguage.googleapis.com/v1beta/files/abc");
    check!(!d.has("tools"));
}

fn body_schema_only_when_given() {
    let d = body(&req(vec![Part::Text("hi".into())]));
    check!(!d.has("generationConfig.responseJsonSchema"));
    check!(!d.has("generationConfig.responseMimeType"));
    check!(!d.has("generationConfig.thinkingConfig"));
    check!(!d.has("tools"));
    check!(d.n("generationConfig.maxOutputTokens") == 8192);
    let mut r = req(vec![Part::Text("hi".into())]);
    r.json_schema = Some("{\"type\":\"array\"}".into());
    let d = body(&r);
    check!(d.s("generationConfig.responseMimeType") == "application/json");
    check!(d.s("generationConfig.responseJsonSchema.type") == "array");
}

fn body_escapes_text() {
    let r = req(vec![Part::Text("tab\t quote\" back\\ ctl\u{1} urdu \u{0627}\u{0644} 汉字".into())]);
    let d = body(&r);
    check!(d.s("contents.0.parts.0.text") == "tab\t quote\" back\\ ctl\u{1} urdu \u{0627}\u{0644} 汉字");
}

fn body_missing_file_is_error() {
    let mut out = Vec::new();
    let r = req(vec![Part::Png(PathBuf::from("/nonexistent/ask/x.png"))]);
    check!(write_request_body(&r, &mut out).is_err());
}

fn parse_plain() {
    let a = parse_response(200, &fixture("resp_plain.json")).unwrap();
    check!(a.text == "Snap elections are…");
    check!(a.usage == Usage { prompt: 6200, cached: 0, output: 900, thoughts: 1400, tool_prompt: 0 });
    check!(a.sources.is_empty() && a.queries.is_empty());
}

fn parse_grounded() {
    let a = parse_response(200, &fixture("resp_grounded.json")).unwrap();
    check!(a.text == "Centre-left parties lead in four member states.");
    check!(a.sources.len() == 2);
    check!(a.sources[0].title == "politico.eu" && a.sources[0].uri.contains("vertexaisearch"));
    check!(a.sources[1].title == "Reuters" && a.sources[1].uri.ends_with("BBB"));
    check!(a.queries == vec!["EU center-left governments 2026".to_string()]);
    check!(a.usage == Usage { prompt: 3100, cached: 500, output: 220, thoughts: 300, tool_prompt: 640 });
}

fn err_of(status: u16, body: &str) -> GeminiError {
    parse_response(status, body.as_bytes()).unwrap_err()
}

fn parse_errors() {
    let e = |code: u32, msg: &str, st: &str| format!("{{\"error\":{{\"code\":{code},\"message\":\"{msg}\",\"status\":\"{st}\"}}}}");
    check!(err_of(403, &e(403, "API key rejected", "PERMISSION_DENIED")) == GeminiError::KeyRejected);
    check!(err_of(400, &e(400, "API key not valid. Please pass a valid API key.", "INVALID_ARGUMENT")) == GeminiError::KeyRejected);
    check!(err_of(429, &e(429, "Resource has been exhausted", "RESOURCE_EXHAUSTED")) == GeminiError::Quota);
    check!(err_of(400, &e(400, "Request payload size exceeds the limit: 20971520 bytes.", "INVALID_ARGUMENT")) == GeminiError::TooLarge);
    check!(err_of(413, "") == GeminiError::TooLarge);
    check!(
        err_of(400, &e(400, "Tool use with a response mime type: 'application/json' is unsupported", "INVALID_ARGUMENT"))
            == GeminiError::SchemaWithSearchUnsupported
    );
    check!(err_of(400, &e(400, "Something else is wrong", "INVALID_ARGUMENT")) == GeminiError::Net(NetError::Http(400, "Something else is wrong".into())));
    check!(matches!(err_of(503, "not json at all"), GeminiError::Net(NetError::Http(503, _))));
    // a deleted upload: a 403 or 404 that names the file is that, and no refused key
    let gone = err_of(403, &e(403, "You do not have permission to access the File abc or it may not exist.", "PERMISSION_DENIED"));
    check!(matches!(gone, GeminiError::Net(NetError::Http(403, _))) && gemini_file_gone(&gone) && !gemini_retryable(&gone));
    check!(gemini_file_gone(&err_of(404, &e(404, "File files/abc not found", "NOT_FOUND"))));
    check!(!gemini_file_gone(&err_of(400, &e(400, "Something else is wrong", "INVALID_ARGUMENT"))));
    check!(!gemini_file_gone(&err_of(403, &e(403, "API key rejected", "PERMISSION_DENIED"))));
    check!(!gemini_file_gone(&err_of(429, &e(429, "Resource has been exhausted: the file quota", "RESOURCE_EXHAUSTED"))));
    check!(!gemini_file_gone(&err_of(503, &e(503, "file service unavailable", "UNAVAILABLE"))));
    match parse_response(200, &fixture("resp_blocked.json")) {
        Err(GeminiError::Blocked(why)) => check!(why == "PROHIBITED_CONTENT"),
        _ => check!(false),
    }
    // A candidate stopped by a safety filter is blocked too.
    let safety = "{\"candidates\":[{\"finishReason\":\"SAFETY\"}]}";
    check!(matches!(err_of(200, safety), GeminiError::Blocked(w) if w == "SAFETY"));
}

fn parse_truncated_is_error() {
    check!(parse_response(200, &fixture("resp_truncated.json")) == Err(GeminiError::Truncated));
}

fn parse_empty_or_malformed_is_bad_response() {
    check!(matches!(err_of(200, "{}"), GeminiError::BadResponse(_)));
    check!(matches!(err_of(200, "{\"candidates\":[]}"), GeminiError::BadResponse(_)));
    check!(matches!(err_of(200, "{\"candidates\":[{\"finishReason\":\"STOP\",\"content\":{\"parts\":[]}}]}"), GeminiError::BadResponse(_)));
    check!(matches!(err_of(200, "{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"x\""), GeminiError::BadResponse(_)));
    check!(matches!(err_of(200, ""), GeminiError::BadResponse(_)));
    check!(matches!(err_of(200, "[1,2]"), GeminiError::BadResponse(_)));
}

fn parse_text_with_nul_is_bad_response() {
    let reply = |text: &str| format!("{{\"candidates\":[{{\"finishReason\":\"STOP\",\"content\":{{\"parts\":[{{\"text\":\"{text}\"}}]}}}}]}}");
    // The text holds a NUL: never a silently shortened Ok.
    check!(matches!(err_of(200, &reply("before\\u0000after")), GeminiError::BadResponse(_)));
    check!(matches!(err_of(200, &reply("\\u0000")), GeminiError::BadResponse(_)));
    // An escaped backslash followed by the characters u0000 is plain text.
    check!(parse_response(200, reply("a\\\\u0000b").as_bytes()).unwrap().text == "a\\u0000b");
}

fn parse_oversized_is_bad_response() {
    // An object, so the token cap is the only reason to refuse it.
    let big = format!("{{\"candidates\":[{}1]}}", "1,".repeat(1_000_000));
    check!(big.len() > 2_000_000);
    check!(matches!(parse_response(200, big.as_bytes()), Err(GeminiError::BadResponse(_))));
    // Deeply nested input is refused the same way, without a panic.
    let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
    check!(matches!(parse_response(200, deep.as_bytes()), Err(GeminiError::BadResponse(_))));
}

// ---------------------------------------------------------------------------------------------
// The transport, over the fake curl

fn fake_curl() -> String {
    format!("{}/tests/fixtures/ai/fake_curl.py", env!("CARGO_MANIFEST_DIR"))
}

const KEY: &str = "AIzaTESTKEY123";

struct Env {
    net: AiNet,
    log: PathBuf,
}

/// A fresh work dir and reply dir; `replies` is (n.json body, n.status, n.exit, n.headers), 1-based.
fn env(name: &str, replies: &[(&str, &str, &str, &str)]) -> Env {
    let base = PathBuf::from(tl_tmp()).join(format!("ask-gemini-{name}"));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("work");
    let rd = base.join("replies");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&rd).unwrap();
    for (i, (body, status, exit, headers)) in replies.iter().enumerate() {
        for (ext, v) in [("json", body), ("status", status), ("exit", exit), ("headers", headers)] {
            if !v.is_empty() {
                std::fs::write(rd.join(format!("{}.{ext}", i + 1)), v).unwrap();
            }
        }
    }
    let log = base.join("calls.log");
    // Safe: the tests of this binary run in one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", &log);
    std::env::set_var("FAKE_CURL_REPLY_DIR", &rd);
    Env { net: AiNet { curl: fake_curl(), key: KEY.into(), work_dir: work }, log }
}

/// The logged call `line` (0-based) as a document.
fn logged(e: &Env, line: usize) -> Doc {
    let text = std::fs::read_to_string(&e.log).unwrap_or_default();
    Doc::new(text.lines().nth(line).unwrap_or("{}").as_bytes().to_vec())
}

fn log_count(e: &Env) -> usize {
    std::fs::read_to_string(&e.log).map(|t| t.lines().count()).unwrap_or(0)
}

fn leftovers(e: &Env) -> Vec<String> {
    std::fs::read_dir(&e.net.work_dir).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

fn reply_text(text: &str, prompt: u32) -> String {
    format!(
        "{{\"candidates\":[{{\"finishReason\":\"STOP\",\"content\":{{\"parts\":[{{\"text\":{}}}]}}}}],\"usageMetadata\":{{\"promptTokenCount\":{prompt},\"candidatesTokenCount\":10}}}}",
        json_quote(text)
    )
}

fn json_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn generate_posts_to_model_url() {
    let e = env("url", &[(&fixture_str("resp_plain.json"), "200", "", "")]);
    let a = gemini_generate(&e.net, &req(vec![Part::Text("hi".into())])).unwrap();
    check!(a.text == "Snap elections are…");
    check!(log_count(&e) == 1);
    let url = logged(&e, 0).s("url");
    check!(url.ends_with("/v1beta/models/gemini-3.8-flash:generateContent"));
    check!(url.starts_with("https://generativelanguage.googleapis.com/"));
    let d = logged(&e, 0);
    // The key goes only through the secret header, never argv; the body is the request body.
    check!(d.s("headers").contains(&format!("x-goog-api-key: {KEY}")));
    check!(!d.s("argv").contains(KEY));
    check!(d.s("method") == "POST");
    check!(d.s("cfg_mode") == "0o600");
    let sent = Doc::new(d.s("body").into_bytes());
    check!(sent.s("contents.0.parts.0.text") == "hi");
    // Scratch files are gone again.
    check!(leftovers(&e).is_empty());
}

fn fixture_str(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap()
}

fn fallback_two_calls() {
    let schema_err = "{\"error\":{\"code\":400,\"message\":\"Tool use with a response mime type: 'application/json' is unsupported\",\"status\":\"INVALID_ARGUMENT\"}}";
    let grounded = fixture_str("resp_grounded.json"); // prompt 3100, 2 sources, 1 query
    let json_answer = reply_text("{\"items\":[]}", 400);
    let e = env("fallback", &[(schema_err, "400", "", ""), (&grounded, "200", "", ""), (&json_answer, "200", "", "")]);
    let mut r = req(vec![Part::Text("Fact-check this".into())]);
    r.web_search = true;
    r.json_schema = Some("{\"type\":\"object\"}".into());
    let a = gemini_generate(&e.net, &r).unwrap();
    check!(a.text == "{\"items\":[]}");
    check!(a.sources.len() == 2 && a.queries.len() == 1);
    check!(a.usage.prompt == 3100 + 400);
    check!(a.usage.output == 220 + 10 && a.usage.tool_prompt == 640 && a.usage.thoughts == 300 && a.usage.cached == 500);
    check!(log_count(&e) == 3);
    // Call 1 had both; call 2 is grounded without a schema; call 3 is the schema without tools.
    let b1 = Doc::new(logged(&e, 0).s("body").into_bytes());
    check!(b1.has("tools") && b1.has("generationConfig.responseJsonSchema"));
    let b2 = Doc::new(logged(&e, 1).s("body").into_bytes());
    check!(b2.has("tools") && !b2.has("generationConfig.responseJsonSchema") && !b2.has("generationConfig.responseMimeType"));
    let b3 = Doc::new(logged(&e, 2).s("body").into_bytes());
    check!(!b3.has("tools"));
    check!(b3.has("generationConfig.responseJsonSchema"));
    check!(b3.s("contents.0.parts.0.text") == "Centre-left parties lead in four member states.");
    check!(b3.s("contents.0.parts.1.text") == "Fact-check this");
    check!(leftovers(&e).is_empty());

    // Without search, or without a schema, that error is returned as is (one call).
    let e = env("nofallback", &[(schema_err, "400", "", "")]);
    check!(gemini_generate(&e.net, &req(vec![Part::Text("x".into())])) == Err(GeminiError::SchemaWithSearchUnsupported));
    check!(log_count(&e) == 1);
    // A failing grounded call ends the run with its error.
    let e = env("fallback-fails", &[(schema_err, "400", "", ""), ("{}", "429", "", "")]);
    check!(gemini_generate(&e.net, &r) == Err(GeminiError::Quota));
    check!(log_count(&e) == 2);
}

const FILE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/files/abc";

fn file_reply(state: &str) -> String {
    format!("{{\"file\":{{\"name\":\"files/abc\",\"uri\":\"{FILE_URL}\",\"mimeType\":\"application/pdf\",\"state\":\"{state}\"}}}}")
}

fn file_object(state: &str) -> String {
    format!("{{\"name\":\"files/abc\",\"uri\":\"{FILE_URL}\",\"mimeType\":\"application/pdf\",\"state\":\"{state}\"}}")
}

fn upload_resumable() {
    let pdf = tmp_file("up.pdf", b"%PDF-1.4 hello");
    let e = env(
        "upload",
        &[
            ("", "200", "", "HTTP/2 200\r\nX-Goog-Upload-Status: active\r\nx-goog-upload-url: https://up/1\r\n\r\n"),
            (&file_reply("PROCESSING"), "200", "", ""),
            (&file_object("PROCESSING"), "200", "", ""),
            (&file_object("ACTIVE"), "200", "", ""),
        ],
    );
    let f = gemini_upload_file_with_poll(&e.net, &pdf, "application/pdf", "my \"book\"", Duration::from_millis(1), Duration::from_secs(30)).unwrap();
    check!(f == FileRef { uri: FILE_URL.into(), mime: "application/pdf".into() });
    check!(log_count(&e) == 4);
    // 1: start
    let d = logged(&e, 0);
    check!(d.s("url") == "https://generativelanguage.googleapis.com/upload/v1beta/files");
    check!(d.s("method") == "POST");
    let h = d.s("headers");
    check!(h.contains("X-Goog-Upload-Protocol: resumable") && h.contains("X-Goog-Upload-Command: start"));
    check!(h.contains("X-Goog-Upload-Header-Content-Length: 14") && h.contains("X-Goog-Upload-Header-Content-Type: application/pdf"));
    check!(h.contains("Content-Type: application/json"));
    check!(Doc::new(d.s("body").into_bytes()).s("file.display_name") == "my \"book\"");
    // 2: the bytes, to the URL the start reply gave
    let d = logged(&e, 1);
    check!(d.s("url") == "https://up/1");
    check!(d.s("method") == "POST");
    check!(d.s("headers").contains("X-Goog-Upload-Command: upload, finalize") && d.s("headers").contains("X-Goog-Upload-Offset: 0"));
    check!(d.s("body") == "%PDF-1.4 hello");
    // 3, 4: polls of the file name
    for i in [2, 3] {
        let d = logged(&e, i);
        check!(d.s("method") == "GET");
        check!(d.s("url") == "https://generativelanguage.googleapis.com/v1beta/files/abc");
    }
    // The key rode the secret header on every call, and never argv.
    for i in 0..4 {
        let d = logged(&e, i);
        check!(d.s("headers").contains(&format!("x-goog-api-key: {KEY}")));
        check!(!d.s("argv").contains(KEY));
    }
    check!(leftovers(&e).is_empty());

    // Already ACTIVE in the finalize reply: no poll.
    let e = env(
        "upload-active",
        &[("", "200", "", "x-goog-upload-url: https://up/2\r\n"), (&file_reply("ACTIVE"), "200", "", "")],
    );
    check!(gemini_upload_file(&e.net, &pdf, "application/pdf", "b").unwrap().uri == FILE_URL);
    check!(log_count(&e) == 2);

    // No upload URL in the start reply, or one that is not https: an error, and the bytes are not sent.
    let e = env("upload-nourl", &[("", "200", "", "HTTP/2 200\r\n")]);
    check!(matches!(gemini_upload_file(&e.net, &pdf, "application/pdf", "b"), Err(GeminiError::BadResponse(_))));
    check!(log_count(&e) == 1);
    let e = env("upload-http", &[("", "200", "", "x-goog-upload-url: http://up/1\r\n")]);
    check!(matches!(gemini_upload_file(&e.net, &pdf, "application/pdf", "b"), Err(GeminiError::BadResponse(_))));
    check!(log_count(&e) == 1);
    // A missing file fails before any call.
    let e = env("upload-nofile", &[]);
    check!(gemini_upload_file(&e.net, &PathBuf::from("/nonexistent/ask/x.pdf"), "application/pdf", "b").is_err());
    check!(log_count(&e) == 0);
}

fn upload_times_out_and_fails() {
    let pdf = tmp_file("up2.pdf", b"%PDF-1.4 hello");
    let start = "x-goog-upload-url: https://up/1\r\n";
    // Never ACTIVE: BadResponse("file not ready") once the wait is spent.
    let mut replies: Vec<(String, &str, &str, &str)> = vec![("".into(), "200", "", start), (file_reply("PROCESSING"), "200", "", "")];
    for _ in 0..200 {
        replies.push((file_object("PROCESSING"), "200", "", ""));
    }
    let refs: Vec<(&str, &str, &str, &str)> = replies.iter().map(|(a, b, c, d)| (a.as_str(), *b, *c, *d)).collect();
    let e = env("upload-timeout", &refs);
    let t = Instant::now();
    let r = gemini_upload_file_with_poll(&e.net, &pdf, "application/pdf", "b", Duration::from_millis(5), Duration::from_millis(300));
    check!(r == Err(GeminiError::BadResponse("file not ready".into())));
    check!(t.elapsed() < Duration::from_secs(20));
    check!(log_count(&e) > 3);
    // A FAILED file is an error right away.
    let fail = file_object("FAILED");
    let e = env("upload-failed", &[("", "200", "", start), (&file_reply("PROCESSING"), "200", "", ""), (&fail, "200", "", "")]);
    let r = gemini_upload_file_with_poll(&e.net, &pdf, "application/pdf", "b", Duration::from_millis(1), Duration::from_secs(30));
    check!(matches!(r, Err(GeminiError::BadResponse(_))));
    check!(log_count(&e) == 3);
    // An HTTP error on the upload maps like any other (a rejected key).
    let e = env("upload-403", &[("{}", "403", "", "")]);
    check!(gemini_upload_file(&e.net, &pdf, "application/pdf", "b") == Err(GeminiError::KeyRejected));
}

fn gemini_network_error_is_retryable() {
    let r = req(vec![Part::Text("hi".into())]);
    // curl exit 6 (no DNS) and 28 (timeout)
    for code in ["6", "28"] {
        let e = env("net", &[("", "", code, "")]);
        match gemini_generate(&e.net, &r) {
            Err(err) => check!(gemini_retryable(&err)),
            Ok(_) => check!(false),
        }
        check!(leftovers(&e).is_empty());
    }
    let e = env("403", &[("{\"error\":{\"message\":\"no\"}}", "403", "", "")]);
    let err = gemini_generate(&e.net, &r).unwrap_err();
    check!(err == GeminiError::KeyRejected && !gemini_retryable(&err));
    // The retry rule on its own
    check!(gemini_retryable(&GeminiError::Net(NetError::NoNetwork)));
    check!(gemini_retryable(&GeminiError::Net(NetError::Timeout)));
    check!(gemini_retryable(&GeminiError::Quota));
    check!(gemini_retryable(&GeminiError::Net(NetError::Http(503, String::new()))));
    check!(!gemini_retryable(&GeminiError::Net(NetError::Http(400, String::new()))));
    check!(!gemini_retryable(&GeminiError::Net(NetError::Setup("x".into()))));
    check!(!gemini_retryable(&GeminiError::Truncated));
    check!(!gemini_retryable(&GeminiError::TooLarge));
    check!(!gemini_retryable(&GeminiError::Blocked("SAFETY".into())));
    check!(!gemini_retryable(&GeminiError::BadResponse("x".into())));
    // A 5xx reply from the server is retryable too.
    let e = env("503", &[("overloaded", "503", "", "")]);
    check!(gemini_retryable(&gemini_generate(&e.net, &r).unwrap_err()));
}

#[test]
fn test_ask_gemini() {
    run!(body_has_parts_and_tools);
    run!(body_pdf_and_file_uri);
    run!(body_schema_only_when_given);
    run!(body_escapes_text);
    run!(body_missing_file_is_error);
    run!(parse_plain);
    run!(parse_grounded);
    run!(parse_errors);
    run!(parse_truncated_is_error);
    run!(parse_empty_or_malformed_is_bad_response);
    run!(parse_text_with_nul_is_bad_response);
    run!(parse_oversized_is_bad_response);
    run!(generate_posts_to_model_url);
    run!(fallback_two_calls);
    run!(upload_resumable);
    run!(upload_times_out_and_fails);
    run!(gemini_network_error_is_retryable);
    done();
}

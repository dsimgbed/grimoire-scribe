//! Ask (Gemini from the Kindle): the request body and the response parser, ai_gemini.rs. Pure: no network.

mod testlib;
use grimoire::ai_gemini::*;
use grimoire::json_min::*;
use grimoire::net_curl::NetError;
use std::path::PathBuf;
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

fn parse_oversized_is_bad_response() {
    let big = format!("[{}1]", "1,".repeat(1_000_000));
    check!(big.len() > 2_000_000);
    check!(matches!(parse_response(200, big.as_bytes()), Err(GeminiError::BadResponse(_))));
    // Deeply nested input is refused the same way, without a panic.
    let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
    check!(matches!(parse_response(200, deep.as_bytes()), Err(GeminiError::BadResponse(_))));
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
    run!(parse_oversized_is_bad_response);
    done();
}

//! Ask (Gemini from the Kindle): the generic curl runner, net_curl.rs, over the fake curl.

mod testlib;
use grimoire::json_min::*;
use grimoire::net_curl::*;
use testlib::*;

fn fake_curl() -> String {
    format!("{}/tests/fixtures/ai/fake_curl.py", env!("CARGO_MANIFEST_DIR"))
}

struct Env {
    work: std::path::PathBuf,
    log: std::path::PathBuf,
    out: std::path::PathBuf,
}

/// A fresh work dir and reply dir; `replies` is (n.json body, n.status, n.exit) per call, 1-based.
fn env(name: &str, replies: &[(&str, &str, &str)]) -> Env {
    let base = std::path::PathBuf::from(tl_tmp()).join(format!("ask-net-{name}"));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("work");
    let rd = base.join("replies");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&rd).unwrap();
    for (i, (body, status, exit)) in replies.iter().enumerate() {
        let n = i + 1;
        if !body.is_empty() {
            std::fs::write(rd.join(format!("{n}.json")), body).unwrap();
        }
        if !status.is_empty() {
            std::fs::write(rd.join(format!("{n}.status")), status).unwrap();
        }
        if !exit.is_empty() {
            std::fs::write(rd.join(format!("{n}.exit")), exit).unwrap();
        }
    }
    let log = base.join("calls.log");
    // Safe: the test runs one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", &log);
    std::env::set_var("FAKE_CURL_REPLY_DIR", &rd);
    let out = base.join("out.json");
    Env { work, log, out }
}

fn call<'a>(e: &'a Env, curl: &'a str, secret: Option<(&'a str, &'a str)>) -> CurlCall<'a> {
    CurlCall {
        curl,
        url: "https://example.test/v1/x",
        method: "POST",
        secret_header: secret,
        headers: vec!["Content-Type: application/json".into()],
        body_file: None,
        out_file: &e.out,
        header_out_file: None,
        work_dir: &e.work,
        timeout_s: 30,
        max_filesize: None,
    }
}

fn log_field(e: &Env, line: usize, key: &str) -> String {
    let text = std::fs::read_to_string(&e.log).unwrap_or_default();
    let line = text.lines().nth(line).unwrap_or("");
    let b = line.as_bytes();
    let mut toks = vec![JsonTok::default(); 64 + line.len() / 2];
    assert!(json_parse(b, &mut toks) > 0);
    let t = json_get(b, &toks, 0, key);
    let mut out = Vec::new();
    if t >= 0 && json_string(b, &toks[t as usize], &mut out, 1 << 20) {
        String::from_utf8_lossy(&out).into_owned()
    } else {
        String::new()
    }
}

fn curl_secret_only_in_cfg() {
    let e = env("secret", &[("{}", "200", "")]);
    let curl = fake_curl();
    let body = e.work.join("req.json");
    std::fs::write(&body, "{\"q\":1}").unwrap();
    let mut c = call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")));
    c.body_file = Some(&body);
    let r = curl_run(&c);
    check!(r == Ok(CurlResponse { status: 200 }));
    let argv = log_field(&e, 0, "argv");
    check!(!argv.is_empty() && !argv.contains("AIzaSECRET"));
    check!(log_field(&e, 0, "headers").contains("x-goog-api-key: AIzaSECRET"));
    check!(log_field(&e, 0, "headers").contains("Content-Type: application/json"));
    check!(log_field(&e, 0, "body") == "{\"q\":1}");
    check!(log_field(&e, 0, "cfg_mode") == "0o600");
    check!(log_field(&e, 0, "url") == "https://example.test/v1/x");
    check!(!e.work.join("curl.cfg").exists());
    // a curl that fails still leaves no cfg behind
    let e = env("secret-fail", &[("", "", "28")]);
    let c = call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")));
    check!(curl_run(&c) == Err(NetError::Timeout));
    check!(!e.work.join("curl.cfg").exists());
}

fn curl_maps_status() {
    let curl = fake_curl();
    let e = env("status", &[("{\"ok\":true}", "200", ""), ("{\"error\":\"AIzaSECRET bad\"}", "403", "")]);
    check!(curl_run(&call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")))) == Ok(CurlResponse { status: 200 }));
    check!(std::fs::read_to_string(&e.out).unwrap() == "{\"ok\":true}");
    match curl_run(&call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")))) {
        Err(NetError::Http(403, s)) => check!(!s.contains("AIzaSECRET") && s.contains("bad")),
        _ => check!(false),
    }
    // the body is cut to 300 bytes
    let long = "x".repeat(1000);
    let e = env("status-long", &[(&long, "500", "")]);
    match curl_run(&call(&e, &curl, None)) {
        Err(NetError::Http(500, s)) => check!(s.len() == 300),
        _ => check!(false),
    }
    // a secret straddling the cut is still scrubbed
    let tricky = format!("{}AIzaSECRET tail", "y".repeat(297));
    let e = env("status-straddle", &[(&tricky, "500", "")]);
    match curl_run(&call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")))) {
        Err(NetError::Http(500, s)) => check!(!s.contains("AIza") && !s.contains("SECRET")),
        _ => check!(false),
    }
    // response headers are saved when asked for
    let e = env("status-headers", &[("{}", "200", "")]);
    std::fs::write(std::path::Path::new(&std::env::var("FAKE_CURL_REPLY_DIR").unwrap()).join("1.headers"), "HTTP/2 200\r\nx-goog-upload-url: https://u\r\n").unwrap();
    let hp = e.work.join("h.txt");
    let mut c = call(&e, &curl, None);
    c.header_out_file = Some(&hp);
    check!(curl_run(&c) == Ok(CurlResponse { status: 200 }));
    check!(std::fs::read_to_string(&hp).unwrap().contains("x-goog-upload-url"));
    check!(log_field(&e, 0, "argv").contains("-D"));
}

fn curl_exit6_is_no_network() {
    let curl = fake_curl();
    let e = env("exit", &[("", "", "6"), ("", "", "7"), ("", "", "28"), ("", "", "2"), ("", "", "35"), ("", "", "52"), ("", "", "55"), ("", "", "56")]);
    let c = || call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")));
    check!(curl_run(&c()) == Err(NetError::NoNetwork));
    check!(curl_run(&c()) == Err(NetError::NoNetwork));
    check!(curl_run(&c()) == Err(NetError::Timeout));
    check!(matches!(curl_run(&c()), Err(NetError::Setup(_))));
    for _ in 0..4 {
        // 35 (TLS), 52 (empty reply), 55 (send failed), 56 (receive failed): a flaky link, retryable
        check!(curl_run(&c()) == Err(NetError::NoNetwork));
    }
}

fn curl_rejects_bad_inputs() {
    let curl = fake_curl();
    let e = env("bad", &[("{}", "200", "")]);
    for (n, v) in [("x-goog-api-key", "a\"b"), ("x-goog-api-key", "a\nb"), ("x-goog-api-key", "a\\b"), ("x-goog-api-key", ""), ("bad name", "v")] {
        check!(matches!(curl_run(&call(&e, &curl, Some((n, v)))), Err(NetError::Setup(_))));
    }
    // a curl that is not there
    check!(matches!(curl_run(&call(&e, "/nonexistent/curl", None)), Err(NetError::Setup(_))));
    check!(!e.log.exists());
    // a stale cfg (or a symlink in its place) is replaced, never followed
    let victim = e.work.join("victim.txt");
    std::fs::write(&victim, "keep").unwrap();
    std::os::unix::fs::symlink(&victim, e.work.join("curl.cfg")).unwrap();
    check!(curl_run(&call(&e, &curl, Some(("x-goog-api-key", "AIzaSECRET")))).is_ok());
    check!(std::fs::read_to_string(&victim).unwrap() == "keep");
    check!(!e.work.join("curl.cfg").exists());
}

fn scrub_replaces_secret() {
    check!(scrub("a AIzaSECRET b AIzaSECRET", "AIzaSECRET") == "a *** b ***");
    check!(scrub("nothing", "") == "nothing");
}

fn base64_roundtrip_send_unchanged() {
    let mut out = Vec::new();
    base64_encode_to(&mut &b"hello"[..], &mut out).unwrap();
    check!(out == b"aGVsbG8=");
    let mut out = Vec::new();
    grimoire::send_github::base64_encode_to(&mut &b"hello!"[..], &mut out).unwrap();
    check!(out == b"aGVsbG8h");
}

#[test]
fn test_ask_net() {
    run!(curl_secret_only_in_cfg);
    run!(curl_maps_status);
    run!(curl_exit6_is_no_network);
    run!(curl_rejects_bad_inputs);
    run!(scrub_replaces_secret);
    run!(base64_roundtrip_send_unchanged);
    done();
}

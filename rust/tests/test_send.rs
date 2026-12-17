//! "Send to…" (docs/superpowers/specs/2026-11-30-grimoire-send-to-github-design.md): destinations
//! config, folder matching and path templates.

mod testlib;
use grimoire::json_min::*;
use grimoire::send_config::*;
use grimoire::send_github::*;
use grimoire::send_record::*;
use grimoire::send_job::*;
use grimoire::send_sheet::*;
use testlib::*;

fn cfg_parses_spec_example() {
    let (d, w) = send_parse_destinations("[css-essay]\nlabel   = CSS Essay\nrepo    = dsimgbed/css-hq\nbranch  = main\npath    = submissions/scribe/{folder}/{notebook}   ; no extension\nfolders = Essay/*, Précis/*\nprompt  = strict\nocr     = on\n");
    check!(w.is_empty() && d.len() == 1);
    check!(d[0].key == "css-essay" && d[0].label == "CSS Essay" && d[0].repo == "dsimgbed/css-hq");
    check!(d[0].path == "submissions/scribe/{folder}/{notebook}");
    check!(d[0].folders == vec!["Essay/*", "Précis/*"] && d[0].prompts == vec!["strict"] && d[0].ocr);
}

fn cfg_defaults_and_prompts() {
    let (d, w) = send_parse_destinations("# c\n[a]\nrepo=o/r\npath=p\n[b]\nrepo=o/r\npath=p\nprompts = clean, strict\nprompt = strict\n[c]\nrepo=o/r\npath=p\nprompt=x\nprompts=y\n[e]\nrepo=o/r\npath=p\nocr=off\n");
    check!(w.is_empty() && d.len() == 4);
    check!(d[0].label == "a" && d[0].branch == "main" && d[0].ocr && d[0].prompts.is_empty());
    check!(d[1].prompts == vec!["clean", "strict"]);
    check!(d[2].prompts == vec!["x", "y"]);
    check!(!d[3].ocr);
    let (d, _) = send_parse_destinations("[a]\nrepo=o/r\npath=p\nprompt=q\n");
    check!(d[0].prompts == vec!["q"]);
}

fn cfg_rejects_bad_sections() {
    let txt = "[a]\nrepo=css-hq\npath=p\n[b]\nrepo=o/r\npath=\n[c]\nrepo=o/r\npath=/abs\n[d]\nrepo=o/r\npath=a/../b\n[ok]\nrepo=o/r\npath=p\n";
    let (d, w) = send_parse_destinations(txt);
    check!(d.len() == 1 && d[0].key == "ok");
    check!(w.len() == 4);
    for bad in ["[a]\nrepo=css-hq\npath=p\n", "[b]\nrepo=o/r\npath=\n", "[c]\nrepo=o/r\npath=/abs\n", "[d]\nrepo=o/r\npath=a/../b\n", "[e]\nrepo=./..\npath=p\n", "[e]\nrepo=a/..\npath=p\n"] {
        let (d, w) = send_parse_destinations(&format!("{bad}[ok]\nrepo=o/r\npath=p\n"));
        check!(d.len() == 1 && d[0].key == "ok" && w.len() == 1);
    }
    let (d, w) = send_parse_destinations("repo=o/r\n[]\nrepo=o/r\npath=p\n[ok]\nrepo=o/r\npath=p\n");
    check!(d.len() == 1 && w.len() == 2);
    let (d, w) = send_parse_destinations("\u{feff}[a]\nrepo=o/r\npath=p\n");
    check!(d.len() == 1 && w.is_empty());
    let (d, w) = send_parse_destinations("[a]\nrepo=o/r\npath=p\nbogus=1\n[a]\nrepo=o/other\npath=q\n");
    check!(d.len() == 1 && d[0].repo == "o/r" && w.len() == 2);
}

fn folder_matching() {
    let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    check!(send_folder_matches(&[], ""));
    let e = p(&["Essay/*"]);
    check!(send_folder_matches(&e, "Essay/Prompt Dissection"));
    check!(send_folder_matches(&e, "Essay/A/B"));
    check!(!send_folder_matches(&e, "Essay"));
    check!(!send_folder_matches(&e, ""));
    check!(!send_folder_matches(&e, "essay/x"));
    check!(send_folder_matches(&p(&["Précis/*"]), "Précis/Week 1"));
    let i = p(&["Inbox"]);
    check!(send_folder_matches(&i, "Inbox") && !send_folder_matches(&i, "Inbox2") && !send_folder_matches(&i, "x/Inbox"));
}

fn vars<'a>(folder: &'a str, notebook: &'a str) -> PathVars<'a> {
    PathVars { folder, notebook, date: "2026-11-30", id: "abc123" }
}

fn expand_basic() {
    let r = send_expand_path("submissions/scribe/{folder}/{notebook}", &vars("Essay/Prompt Dissection", "Notebook Nov 27"));
    check!(r.as_deref() == Ok("submissions/scribe/Essay/Prompt Dissection/Notebook Nov 27"));
    let r = send_expand_path("x/{date}/{id}", &vars("", "n"));
    check!(r.as_deref() == Ok("x/2026-11-30/abc123"));
}

fn expand_top_level_folder() {
    let r = send_expand_path("submissions/scribe/{folder}/{notebook}", &vars("", "Notebook Nov 27"));
    check!(r.as_deref() == Ok("submissions/scribe/Notebook Nov 27"));
    let r = send_expand_path("{folder}/{notebook}", &vars("", "Notebook Nov 27"));
    check!(r.as_deref() == Ok("Notebook Nov 27"));
}

fn expand_sanitizes_names() {
    let r = send_expand_path("{notebook}", &vars("", "a/b:c\"d")).unwrap_or_default();
    check!(!r.is_empty() && !r.contains('/') && !r.contains(':') && !r.contains('"'));
    check!(send_expand_path("{notebook}", &vars("", "..")).as_deref() == Ok("Untitled"));
    check!(send_expand_path("{notebook}", &vars("", "اردو نوٹس")).as_deref() == Ok("اردو نوٹس"));
}

fn expand_rejects_unknown() {
    check!(send_expand_path("{nope}/x", &vars("", "n")).is_err());
    check!(send_expand_path("{folder}", &vars("", "n")).is_err());
}

fn expand_hardening() {
    check!(send_expand_path("x/{folder}../y", &vars("", "n")).is_err());
    check!(send_expand_path("x/./y", &vars("", "n")).is_err());
    check!(send_expand_path("{folder}/{notebook}", &vars("a:b/c", "n")).as_deref() == Ok("a_b/c/n"));
}

fn load_missing_file() {
    check!(send_load_destinations(std::path::Path::new("/nonexistent-grimoire-send-dir")).is_empty());
}

fn send_destinations_for_filters() {
    let (d, _) = send_parse_destinations("[a]\nrepo=o/r\npath=p\nfolders=Essay/*\n[b]\nrepo=o/r\npath=p\n");
    check!(send_destinations_for(&d, "Essay/X").len() == 2);
    let top = send_destinations_for(&d, "");
    check!(top.len() == 1 && top[0].key == "b");
}

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("grimoire-send-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn state_roundtrip() {
    let d = tmp_dir("state");
    check!(send_state_lookup(&d, "nb1", "d1").is_none());
    check!(send_state_remember(&d, "nb1", "d1", "p/a") == 0);
    check!(send_state_lookup(&d, "nb1", "d1").as_deref() == Some("p/a"));
    check!(send_state_remember(&d, "nb1", "d1", "p/b") == 0);
    check!(send_state_lookup(&d, "nb1", "d1").as_deref() == Some("p/b"));
    let txt = std::fs::read_to_string(d.join(SEND_STATE_FILE)).unwrap_or_default();
    check!(txt.lines().filter(|l| l.starts_with("nb1\td1\t")).count() == 1);
    check!(send_state_remember(&d, "nb1", "d2", "q") == 0);
    check!(send_state_remember(&d, "nb2", "d1", "r") == 0);
    check!(send_state_lookup(&d, "nb1", "d1").as_deref() == Some("p/b"));
    check!(send_state_lookup(&d, "nb1", "d2").as_deref() == Some("q"));
    check!(send_state_lookup(&d, "nb2", "d1").as_deref() == Some("r"));
    check!(send_state_lookup(&d, "nb2", "d2").is_none());
    check!(send_state_remember(&d, "nb\t1", "d1", "p") != 0);
    check!(send_state_remember(&d, "nb1", "d\n1", "p") != 0);
    check!(send_state_remember(&d, "nb1", "d1", "p\tq") != 0);
    check!(send_state_remember(&d, "nb1", "d1", "p\nq") != 0);
    check!(send_state_lookup(&d, "nb1", "d1").as_deref() == Some("p/b"));
    let _ = std::fs::remove_dir_all(&d);
}

fn state_ignores_bad_lines() {
    let d = tmp_dir("bad");
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join(SEND_STATE_FILE), "garbage\n\t\t\nnbx\tdx\tpath/x\n");
    check!(send_state_lookup(&d, "nbx", "dx").as_deref() == Some("path/x"));
    check!(send_state_lookup(&d, "garbage", "").is_none());
    check!(send_state_remember(&d, "n2", "d2", "y") == 0);
    check!(send_state_lookup(&d, "nbx", "dx").as_deref() == Some("path/x"));
    let txt = std::fs::read_to_string(d.join(SEND_STATE_FILE)).unwrap_or_default();
    check!(txt == "garbage\n\t\t\nnbx\tdx\tpath/x\nn2\td2\ty\n");
    let _ = std::fs::remove_dir_all(&d);
}

fn state_unreadable_is_untouched() {
    let d = tmp_dir("unread");
    let _ = std::fs::create_dir_all(&d);
    let real = d.join("real.tsv");
    let _ = std::fs::write(&real, "a\tb\tc\n");
    let _ = std::os::unix::fs::symlink(&real, d.join(SEND_STATE_FILE));
    check!(send_state_remember(&d, "n", "k", "p") != 0);
    check!(std::fs::read_to_string(&real).unwrap_or_default() == "a\tb\tc\n");
    check!(std::fs::symlink_metadata(d.join(SEND_STATE_FILE)).map(|m| m.file_type().is_symlink()).unwrap_or(false));
    let _ = std::fs::remove_dir_all(&d);

    let d = tmp_dir("big");
    let _ = std::fs::create_dir_all(&d);
    let mut big = String::from("a\tb\tc\n");
    big.push_str(&"x".repeat(5 << 20));
    let _ = std::fs::write(d.join(SEND_STATE_FILE), &big);
    check!(send_state_remember(&d, "n", "k", "p") != 0);
    check!(std::fs::read_to_string(d.join(SEND_STATE_FILE)).map(|t| t == big).unwrap_or(false));
    let _ = std::fs::remove_dir_all(&d);
}

fn utc_iso_known_values() {
    check!(send_utc_iso(0) == "1970-01-01T00:00:00Z");
    check!(send_utc_iso(951782400) == "2000-02-29T00:00:00Z");
    check!(send_utc_iso(1764491400) == "2025-11-30T08:30:00Z");
    check!(send_utc_iso(4102444799) == "2099-12-31T23:59:59Z");
}

fn local_date_shape() {
    let s = send_local_date(1764491400);
    let b = s.as_bytes();
    check!(b.len() == 10 && b[4] == b'-' && b[7] == b'-' && s.starts_with("2025-"));
}

fn sample_info() -> SendInfo {
    SendInfo {
        notebook_id: "id-1".into(),
        notebook: "N".into(),
        folder: "F".into(),
        page_count: 3,
        page_ids: vec![],
        page_kinds: vec![],
        sent_at: "2025-11-30T08:30:00Z".into(),
        destination: "css-essay".into(),
        ocr: true,
        prompt: "strict".into(),
        grimoire_version: grimoire::util::GRIMOIRE_VERSION.into(),
    }
}

fn parse<'a>(text: &'a [u8], toks: &'a mut [JsonTok]) -> bool {
    json_parse(text, toks) > 0
}

fn info_json_shape() {
    let s = send_info_json(&sample_info());
    check!(s.starts_with("{\n  \"schema\": 1,\n  \"notebook_id\""));
    check!(s.ends_with("}\n"));
    let mut toks = [JsonTok::default(); 64];
    check!(parse(s.as_bytes(), &mut toks));
    let g = |k: &str| json_get(s.as_bytes(), &toks, 0, k);
    let mut n = 0;
    check!(json_int(s.as_bytes(), &toks[g("schema") as usize], &mut n) && n == 1);
    check!(json_int(s.as_bytes(), &toks[g("page_count") as usize], &mut n) && n == 3);
    let mut b = false;
    check!(json_bool(&toks[g("ocr") as usize], &mut b) && b);
    let mut out = Vec::new();
    check!(json_string(s.as_bytes(), &toks[g("prompt") as usize], &mut out, 256) && out == b"strict");
    check!(json_string(s.as_bytes(), &toks[g("grimoire_version") as usize], &mut out, 256));
    check!(out == grimoire::util::GRIMOIRE_VERSION.as_bytes());
    for (k, v) in [("notebook_id", "id-1"), ("notebook", "N"), ("folder", "F"), ("destination", "css-essay")] {
        check!(json_string(s.as_bytes(), &toks[g(k) as usize], &mut out, 256) && out == v.as_bytes());
    }
    check!(json_string(s.as_bytes(), &toks[g("sent_at") as usize], &mut out, 256) && out == b"2025-11-30T08:30:00Z");
}

fn info_json_has_page_ids_and_kinds() {
    let mut i = sample_info();
    i.page_ids = vec![12, 13];
    i.page_kinds = vec!["ink".into(), "answer".into()];
    let s = send_info_json(&i);
    check!(s.contains("\"schema\": 1,"));
    check!(s.contains("\"page_ids\": [12, 13],"));
    check!(s.contains("\"page_kinds\": [\"ink\", \"answer\"],"));
    let mut toks = [JsonTok::default(); 64];
    check!(parse(s.as_bytes(), &mut toks));
    // no pages: empty arrays, still valid JSON
    let s = send_info_json(&sample_info());
    check!(s.contains("\"page_ids\": [],") && s.contains("\"page_kinds\": [],"));
    check!(parse(s.as_bytes(), &mut toks));
}

fn page_kind_feedback_before_ink() {
    use grimoire::coach_feedback::marks_save;
    let dir = std::path::PathBuf::from(tl_tmp()).join("send-page-kind");
    let _ = std::fs::remove_dir_all(&dir);
    let mut nb = sheet_nb("Essay/X");
    nb.page_ids = vec![1, 2];
    // a plain paper is ink
    check!(page_kind(&nb, 0, &dir) == "ink");
    // an image paper that feedback gave a picture to is feedback
    nb.paper = grimoire::prelude::paper_image(0, 77);
    check!(page_kind(&nb, 1, &dir) == "ink");
    let mut a = grimoire::ai_answers::NotebookAnswers::default();
    a.pictures.insert(77);
    check!(marks_save(&dir, nb.id.as_str(), "20261215T101500", &a) == 0);
    check!(page_kind(&nb, 1, &dir) == "feedback");
    check!(page_kind(&nb, 0, &dir) == "feedback");
}

fn info_json_escapes() {
    for nb in ["Quote \" and \\ back\nslash", "a\":\"b", "x: y", "ctl\u{1}char"] {
        let mut i = sample_info();
        i.notebook = nb.into();
        i.folder = "Précis/اردو".into();
        let s = send_info_json(&i);
        let mut toks = [JsonTok::default(); 64];
        check!(parse(s.as_bytes(), &mut toks));
        let mut out = Vec::new();
        check!(json_string(s.as_bytes(), &toks[json_get(s.as_bytes(), &toks, 0, "notebook") as usize], &mut out, 256));
        check!(out == i.notebook.as_bytes());
        check!(json_string(s.as_bytes(), &toks[json_get(s.as_bytes(), &toks, 0, "folder") as usize], &mut out, 256));
        check!(out == i.folder.as_bytes());
    }
}

// ---- GitHub upload (send_github.rs) over the fake curl ----

fn fake_curl() -> String {
    format!("{}/tests/fixtures/send/fake_curl.py", env!("CARGO_MANIFEST_DIR"))
}

struct Env {
    work: std::path::PathBuf,
    log: std::path::PathBuf,
    pdf: std::path::PathBuf,
    pdf_bytes: Vec<u8>,
}

fn gh_env(name: &str) -> Env {
    let base = std::path::PathBuf::from(tl_tmp()).join(format!("send-gh-{name}"));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let log = base.join("calls.log");
    // Safe: the test runs with --test-threads=1 and one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", &log);
    let pdf = base.join("n.pdf");
    let pdf_bytes: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(&pdf, &pdf_bytes).unwrap();
    Env { work, log, pdf, pdf_bytes }
}

fn gh_up(e: &Env, repo: &str) -> GhUpload {
    GhUpload {
        repo: repo.into(),
        branch: "main".into(),
        files: vec![
            ("sub/n.pdf".into(), GhContent::File(e.pdf.clone())),
            ("sub/n.grimoire.json".into(), GhContent::Text("{\"schema\": 1}\n".into())),
        ],
        message: "scribe: n \u{2192} Dest (3 pages)".into(),
    }
}

fn gh_calls(e: &Env) -> Vec<(String, String, Option<String>, bool, String)> {
    let text = std::fs::read_to_string(&e.log).unwrap_or_default();
    let mut v = Vec::new();
    for line in text.lines() {
        let mut toks = vec![JsonTok::default(); 256 + line.len() / 2];
        assert!(json_parse(line.as_bytes(), &mut toks) > 0);
        let b = line.as_bytes();
        let get = |k: &str| {
            let t = json_get(b, &toks, 0, k);
            let mut out = Vec::new();
            if t >= 0 && json_string(b, &toks[t as usize], &mut out, 1 << 20) {
                Some(String::from_utf8_lossy(&out).into_owned())
            } else {
                None
            }
        };
        let auth = json_get(b, &toks, 0, "cfg_has_auth");
        let mut has = false;
        json_bool(&toks[auth as usize], &mut has);
        v.push((get("method").unwrap(), get("url").unwrap(), get("body"), has, line.to_string()));
    }
    v
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn b64(bytes: &[u8]) -> String {
    let mut out = Vec::new();
    base64_encode_to(&mut &bytes[..], &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn jfield(text: &str, key: &str) -> Option<String> {
    let mut toks = vec![JsonTok::default(); 64 + text.len() / 2];
    if json_parse(text.as_bytes(), &mut toks) <= 0 {
        return None;
    }
    let t = json_get(text.as_bytes(), &toks, 0, key);
    let mut out = Vec::new();
    if t >= 0 && json_string(text.as_bytes(), &toks[t as usize], &mut out, 1 << 20) {
        Some(String::from_utf8_lossy(&out).into_owned())
    } else {
        None
    }
}

fn base64_matches_known_vectors() {
    check!(b64(b"") == "");
    check!(b64(b"f") == "Zg==");
    check!(b64(b"fo") == "Zm8=");
    check!(b64(b"foo") == "Zm9v");
    check!(b64(b"foobar") == "Zm9vYmFy");
    let data: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(2246822519) >> 11) as u8).collect();
    check!(b64_decode(&b64(&data)) == data);
}

fn gh_upload_happy_path() {
    let e = gh_env("happy");
    let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/ok"));
    check!(r == Ok("c1".to_string()));
    let c = gh_calls(&e);
    let seq: Vec<(&str, &str)> = c.iter().map(|x| (x.0.as_str(), x.1.rsplit("/git/").next().unwrap_or(""))).collect();
    check!(seq == vec![("GET", "ref/heads/main"), ("GET", "commits/c0"), ("POST", "blobs"), ("POST", "trees"), ("POST", "commits"), ("PATCH", "refs/heads/main")]);
    check!(c[0].1 == "https://api.github.com/repos/x/ok/git/ref/heads/main");
    let blob = c[2].2.clone().unwrap_or_default();
    check!(jfield(&blob, "encoding") == Some("base64".into()));
    check!(b64_decode(&jfield(&blob, "content").unwrap_or_default()) == e.pdf_bytes);
    let tree = c[3].2.clone().unwrap_or_default();
    check!(tree.contains("\"base_tree\":\"t0\""));
    check!(tree.contains("\"path\":\"sub/n.pdf\"") && tree.contains("\"sha\":\"b1\""));
    check!(tree.contains("\"path\":\"sub/n.grimoire.json\"") && tree.contains("\"content\":\"{\\\"schema\\\": 1}\\n\""));
    check!(tree.contains("\"mode\":\"100644\"") && tree.contains("\"type\":\"blob\""));
    let commit = c[4].2.clone().unwrap_or_default();
    check!(jfield(&commit, "message") == Some("scribe: n \u{2192} Dest (3 pages)".into()));
    check!(jfield(&commit, "tree") == Some("t1".into()));
    check!(commit.contains("\"parents\":[\"c0\"]"));
    let patch = c[5].2.clone().unwrap_or_default();
    check!(patch.contains("\"force\":false") && jfield(&patch, "sha") == Some("c1".into()));
}

fn gh_token_never_in_argv() {
    let e = gh_env("argv");
    let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/ok"));
    check!(r.is_ok());
    let c = gh_calls(&e);
    check!(c.len() == 6);
    for call in &c {
        check!(!call.4.contains("ghp_TESTSECRET"));
        check!(call.3);
        check!(call.4.contains("\"cfg_mode\": \"0o600\""));
        check!(call.4.contains("\"argv\": [\"-q\"") && call.4.contains("\"-g\""));
    }
    check!(!e.work.join("curl.cfg").exists());
    check!(std::fs::read_dir(&e.work).map(|d| d.count()).unwrap_or(1) == 0);
}

fn gh_maps_errors() {
    for (repo, want) in [("x/denied", SendError::TokenRejected), ("x/forbidden", SendError::Forbidden), ("x/missing", SendError::NotFound), ("x/offline", SendError::Offline)] {
        let e = gh_env("err");
        let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, repo));
        check!(r == Err(want));
        check!(!e.work.join("curl.cfg").exists());
        check!(std::fs::read_dir(&e.work).map(|d| d.count()).unwrap_or(1) == 0);
    }
}

fn gh_conflict_after_three_attempts() {
    let e = gh_env("conflict");
    let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/alwaysracy"));
    check!(r == Err(SendError::Conflict));
    let c = gh_calls(&e);
    check!(c.iter().filter(|x| x.0 == "PATCH").count() == 3);
    check!(c.iter().filter(|x| x.0 == "POST" && x.1.ends_with("/blobs")).count() == 1);
    check!(std::fs::read_dir(&e.work).map(|d| d.count()).unwrap_or(1) == 0);
}

fn gh_cfg_symlink_not_followed() {
    let e = gh_env("symlink");
    let victim = e.work.join("..").join("victim.txt");
    std::fs::write(&victim, "keep").unwrap();
    std::os::unix::fs::symlink(&victim, e.work.join("curl.cfg")).unwrap();
    check!(gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/ok")).is_ok());
    check!(std::fs::read_to_string(&victim).unwrap() == "keep");
}

fn gh_retries_non_fast_forward() {
    let e = gh_env("racy");
    let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/racy"));
    check!(r == Ok("c1".to_string()));
    let c = gh_calls(&e);
    check!(c.iter().filter(|x| x.0 == "PATCH").count() == 2);
    check!(c.iter().filter(|x| x.0 == "POST" && x.1.ends_with("/blobs")).count() == 1);
}

fn gh_rejects_oversize() {
    let e = gh_env("big");
    let big = e.work.join("..").join("big.pdf");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(SEND_MAX_PDF_BYTES + 1).unwrap();
    let mut up = gh_up(&e, "x/ok");
    up.files[0].1 = GhContent::File(big);
    let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &up);
    check!(r == Err(SendError::TooLarge(SEND_MAX_PDF_BYTES + 1)));
    check!(gh_calls(&e).is_empty());
}

fn gh_errors_never_contain_token() {
    let e = gh_env("leaky");
    let r = gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/leaky"));
    check!(std::fs::read_dir(&e.work).map(|d| d.count()).unwrap_or(1) == 0);
    match r {
        Err(SendError::Other(m)) => check!(!m.contains("ghp_TESTSECRET") && m.contains("***")),
        _ => check!(false),
    }
    // a token straddling byte 400 of the message (131 three-byte chars first): scrubbed before any cut
    let e = gh_env("leakylong");
    match gh_upload(&fake_curl(), "ghp_TESTSECRET", &e.work, &gh_up(&e, "x/leakylong")) {
        Err(SendError::Other(m)) => check!(!m.contains("ghp_") && m.contains("***")),
        _ => check!(false),
    }
    check!(gh_scrub("a ghp_TESTSECRET b", "ghp_TESTSECRET") == "a *** b");
    check!(gh_scrub(&"x".repeat(400), "tok").chars().count() <= 160);
}

fn gh_rejects_bad_inputs() {
    let e = gh_env("bad");
    for tok in ["a\"b", "a b", "a\\b", "a\nb", ""] {
        check!(matches!(gh_upload(&fake_curl(), tok, &e.work, &gh_up(&e, "x/ok")), Err(SendError::Setup(_))));
    }
    for br in ["a b", "a/../b", "/lead", ""] {
        let mut up = gh_up(&e, "x/ok");
        up.branch = br.into();
        check!(matches!(gh_upload(&fake_curl(), "ghp_x", &e.work, &up), Err(SendError::Setup(_))));
    }
    check!(gh_calls(&e).is_empty());
    check!(!e.work.join("curl.cfg").exists());
}

fn token_file_rules() {
    let d = std::path::PathBuf::from(tl_tmp()).join("send-gh-token");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    check!(matches!(send_read_token(&d), Err(SendError::Setup(_))));
    std::fs::write(d.join(SEND_TOKEN_FILE), "  ghp_x\n").unwrap();
    check!(send_read_token(&d) == Ok("ghp_x".to_string()));
    std::fs::write(d.join(SEND_TOKEN_FILE), " \n").unwrap();
    check!(matches!(send_read_token(&d), Err(SendError::Setup(_))));
}

// ---- the send job (send_job.rs): export, upload, remember, result ----

const DAY1: i64 = 1764491400;

struct Job {
    env: SendEnv,
    id: String,
    log: std::path::PathBuf,
}

fn wave(seed: u32, y: f32) -> Box<grimoire::prelude::Stroke> {
    use grimoire::prelude::*;
    let mut p = ToolParams::default();
    tool_params_default(TOOL_PENCIL, &mut p);
    let mut s = stroke_new(TOOL_PENCIL, &p, seed);
    for i in 0..30 {
        let q = PenSample { x: 100.0 + 20.0 * i as f32, y: y + 6.0 * (i % 5) as f32, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 7 };
        stroke_append(&mut s, &q, 300.0);
    }
    s
}

const DESTS: &str = "[css-essay]\nlabel = CSS Essay\nrepo = dsimgbed/css-hq\npath = submissions/scribe/{folder}/{notebook}\nfolders = Essay/*\n\n[dated]\nlabel = Dated\nrepo = x/ok\npath = x/{date}/{notebook}\n\n[nope]\nlabel = Nope\nrepo = x/denied\npath = p/{notebook}\n";

/// A store in tmp with "Notebook Nov 27" (folder "Essay/Prompt Dissection", 2 pages with a stroke each), and a
/// send dir beside it with destinations.ini and (when `token`) github_token.
fn job_env(tag: &str, token: bool) -> Job {
    use grimoire::prelude::*;
    let base = std::path::PathBuf::from(tl_tmp()).join(format!("send-job-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    let mut nb = NotebookInfo::default();
    assert_eq!(store_create("Notebook Nov 27", "Essay/Prompt Dissection", PAPER_NARROW_NM, &mut nb), 0);
    assert_eq!(store_add_page(&mut nb, 1, PAPER_NARROW_NM), 0);
    for i in 0..2 {
        let mut p = page_new(800, 1000, PAPER_NARROW_NM);
        page_add(&mut p, wave(i as u32 + 1, 200.0 + 40.0 * i as f32));
        assert_eq!(store_save_page(&nb, i as i32, &p), 0);
    }
    let send_dir = base.join("send");
    std::fs::create_dir_all(&send_dir).unwrap();
    std::fs::write(send_dir.join("destinations.ini"), DESTS).unwrap();
    if token {
        std::fs::write(send_dir.join("github_token"), "ghp_TESTSECRET\n").unwrap();
    }
    let log = base.join("calls.log");
    // Safe: the test runs with --test-threads=1 and one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", &log);
    Job { env: SendEnv { send_dir, curl: fake_curl() }, id: nb.id.as_str().to_string(), log }
}

fn req(j: &Job, dest: &str) -> SendRequest {
    SendRequest { nb_id: j.id.clone(), dest_key: dest.into(), ocr: true, prompt: "strict".into() }
}

fn result_text(j: &Job) -> String {
    std::fs::read_to_string(j.env.send_dir.join("jobs").join(format!("{}.result", j.id))).unwrap_or_default()
}

fn tmp_pdf(j: &Job) -> std::path::PathBuf {
    j.env.send_dir.join("tmp").join(format!("{}.pdf", j.id))
}

/// Every string value in a JSON text that follows the key `key`, at any depth.
fn jall(text: &str, key: &str) -> Vec<String> {
    let mut toks = vec![JsonTok::default(); 64 + text.len() / 2];
    let n = json_parse(text.as_bytes(), &mut toks);
    let mut v = Vec::new();
    for i in 0..(n.max(1) - 1) as usize {
        let t = &toks[i];
        if t.type_ == JsonType::String && &text.as_bytes()[t.start as usize..t.end as usize] == key.as_bytes() && toks[i + 1].type_ == JsonType::String {
            let mut out = Vec::new();
            if json_string(text.as_bytes(), &toks[i + 1], &mut out, 1 << 24) {
                v.push(String::from_utf8_lossy(&out).into_owned());
            }
        }
    }
    v
}

/// (url, body) of each fake curl call.
fn job_calls(j: &Job) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(&j.log).unwrap_or_default();
    text.lines().map(|l| (jfield(l, "url").unwrap_or_default(), jfield(l, "body").unwrap_or_default())).collect()
}

fn send_run_happy_path() {
    let j = job_env("happy", true);
    check!(send_write_request(&j.env, &req(&j, "css-essay")) == 0);
    let r = send_run(&j.env, &j.id, DAY1);
    let want = "submissions/scribe/Essay/Prompt Dissection/Notebook Nov 27";
    check!(r.error.is_none());
    check!(r.pages == 2 && r.path == want && r.dest_label == "CSS Essay" && r.repo == "dsimgbed/css-hq");
    let calls = job_calls(&j);
    let blob = calls.iter().find(|c| c.0.ends_with("/git/blobs")).map(|c| c.1.clone()).unwrap_or_default();
    check!(b64_decode(&jfield(&blob, "content").unwrap_or_default()).starts_with(b"%PDF"));
    let tree = calls.iter().find(|c| c.0.ends_with("/git/trees")).map(|c| c.1.clone()).unwrap_or_default();
    let paths = jall(&tree, "path");
    check!(paths == vec![format!("{want}.pdf"), format!("{want}.grimoire.json")]);
    let info = jall(&tree, "content").into_iter().next().unwrap_or_default();
    check!(jfield(&info, "notebook_id").as_deref() == Some(j.id.as_str()));
    check!(jfield(&info, "destination").as_deref() == Some("css-essay"));
    check!(jfield(&info, "prompt").as_deref() == Some("strict"));
    check!(jfield(&info, "sent_at") == Some(send_utc_iso(DAY1)));
    check!(info.contains("\"page_count\": 2"));
    let commit = calls.iter().find(|c| c.0.ends_with("/git/commits")).map(|c| c.1.clone()).unwrap_or_default();
    check!(jfield(&commit, "message").as_deref() == Some("scribe: Notebook Nov 27 \u{2192} CSS Essay (2 pages)"));
    check!(calls.iter().all(|c| c.0.contains("/repos/dsimgbed/css-hq/")));
    check!(send_state_lookup(&j.env.send_dir, &j.id, "css-essay").as_deref() == Some(want));
    check!(!tmp_pdf(&j).exists());
    let res = result_text(&j);
    check!(res.lines().any(|l| l == "status = ok"));
    check!(res.lines().any(|l| l == format!("path = {want}")));
    check!(!res.contains("ghp_TESTSECRET"));
}

fn send_run_reuses_remembered_path() {
    let j = job_env("reuse", true);
    check!(send_write_request(&j.env, &req(&j, "dated")) == 0);
    let r1 = send_run(&j.env, &j.id, DAY1);
    check!(r1.error.is_none());
    check!(r1.path == format!("x/{}/Notebook Nov 27", send_local_date(DAY1)));
    check!(grimoire::prelude::store_rename(&j.id, "Renamed") == 0);
    check!(send_write_request(&j.env, &req(&j, "dated")) == 0);
    let r2 = send_run(&j.env, &j.id, DAY1 + 86400);
    check!(r2.error.is_none() && r2.path == r1.path);
    let calls = job_calls(&j);
    let tree = calls.iter().rev().find(|c| c.0.ends_with("/git/trees")).map(|c| c.1.clone()).unwrap_or_default();
    check!(jall(&tree, "path").first().cloned() == Some(format!("{}.pdf", r1.path)));
}

fn send_run_error_results() {
    let j = job_env("denied", true);
    check!(send_write_request(&j.env, &req(&j, "nope")) == 0);
    let r = send_run(&j.env, &j.id, DAY1);
    check!(r.error == Some(SendError::TokenRejected));
    check!(send_state_lookup(&j.env.send_dir, &j.id, "nope").is_none());
    check!(!tmp_pdf(&j).exists());
    check!(result_text(&j).lines().any(|l| l == "status = token"));

    let j = job_env("notoken", false);
    check!(send_write_request(&j.env, &req(&j, "css-essay")) == 0);
    let r = send_run(&j.env, &j.id, DAY1);
    check!(matches!(r.error, Some(SendError::Setup(_))));
    check!(result_text(&j).lines().any(|l| l == "status = setup"));
    check!(job_calls(&j).is_empty());

    let j = job_env("nodest", true);
    check!(send_write_request(&j.env, &req(&j, "gone")) == 0);
    check!(matches!(send_run(&j.env, &j.id, DAY1).error, Some(SendError::Setup(_))));
    let j = job_env("noreq", true);
    check!(matches!(send_run(&j.env, &j.id, DAY1).error, Some(SendError::Setup(_))));
    check!(result_text(&j).lines().any(|l| l == "status = setup"));
}

fn send_take_result_consumes() {
    let j = job_env("take", true);
    check!(send_write_request(&j.env, &req(&j, "css-essay")) == 0);
    let r = send_run(&j.env, &j.id, DAY1);
    let t = send_take_result(&j.env, &j.id);
    check!(t.as_ref() == Some(&r));
    check!(send_take_result(&j.env, &j.id).is_none());
    check!(!j.env.send_dir.join("jobs").join(format!("{}.req", j.id)).exists());
    check!(!j.env.send_dir.join("jobs").join(format!("{}.result", j.id)).exists());

    let j = job_env("take-err", true);
    check!(send_write_request(&j.env, &req(&j, "nope")) == 0);
    let r = send_run(&j.env, &j.id, DAY1);
    check!(send_take_result(&j.env, &j.id) == Some(r));
}

fn send_queue_runs_in_background() {
    use grimoire::prelude::{bg_busy, bg_poll_job, sleep_ms, BgKind, FixedStr};
    let j = job_env("queue", true);
    // (the child takes its curl from the environment, as on the Kindle: never the real one here)
    std::env::set_var("GRIMOIRE_SEND_CURL", fake_curl());
    check!(!bg_busy());
    send_queue(&j.env, &req(&j, "css-essay"));
    let (mut kind, mut res, mut id, mut ms) = (-1, 0, FixedStr::new(), 0);
    while bg_busy() && ms < 60000 {
        let r = bg_poll_job(Some(&mut kind), Some(&mut id));
        if kind >= 0 {
            res = r;
            break;
        }
        sleep_ms(5);
        ms += 5;
    }
    check!(kind == BgKind::SendGithub as i32 && res == 1 && id.as_str() == j.id);
    let t = send_take_result(&j.env, &j.id);
    check!(t.as_ref().map(|t| t.error.is_none() && t.pages == 2) == Some(true));
    check!(send_state_lookup(&j.env.send_dir, &j.id, "css-essay").is_some());
}

fn send_env_overrides() {
    std::env::set_var("GRIMOIRE_SEND_DIR", "/x/send");
    std::env::set_var("GRIMOIRE_SEND_CURL", "/x/curl");
    let e = send_env();
    check!(e.send_dir == std::path::PathBuf::from("/x/send") && e.curl == "/x/curl");
    std::env::set_var("GRIMOIRE_SEND_DIR", "");
    std::env::remove_var("GRIMOIRE_SEND_CURL");
    let e = send_env();
    // (outside Kindle builds no curl is assumed: a sim run never reaches api.github.com)
    check!(e.send_dir == std::path::PathBuf::from(grimoire::prelude::store_root()).join("send") && e.curl.is_empty());
    std::env::set_var("GRIMOIRE_SEND_CURL", "");
    check!(send_env().curl.is_empty());
    std::env::remove_var("GRIMOIRE_SEND_CURL");
    std::env::remove_var("GRIMOIRE_SEND_DIR");
}

fn send_run_without_curl_fails_closed() {
    let mut j = job_env("nocurl", true);
    j.env.curl = String::new();
    check!(send_write_request(&j.env, &req(&j, "css-essay")) == 0);
    let r = send_run(&j.env, &j.id, DAY1);
    check!(r.error == Some(SendError::Setup("GRIMOIRE_SEND_CURL not set".into())));
    check!(job_calls(&j).is_empty());
    check!(!tmp_pdf(&j).exists());
    check!(result_text(&j).lines().any(|l| l == "status = setup"));
}

fn send_queue_clears_stale_result() {
    use grimoire::prelude::{bg_busy, bg_poll_job, sleep_ms, FixedStr};
    let j = job_env("stale", true);
    std::env::set_var("GRIMOIRE_SEND_CURL", fake_curl());
    let jobs = j.env.send_dir.join("jobs");
    std::fs::create_dir_all(&jobs).unwrap();
    std::fs::write(jobs.join(format!("{}.result", j.id)), "status = stale-marker\n").unwrap();
    check!(!bg_busy());
    send_queue(&j.env, &req(&j, "css-essay"));
    // (gone before the job was queued: what is there now, if anything, is this send's own)
    check!(!result_text(&j).contains("stale-marker"));
    let (mut kind, mut id, mut ms) = (-1, FixedStr::new(), 0);
    while bg_busy() && ms < 60000 {
        bg_poll_job(Some(&mut kind), Some(&mut id));
        if kind >= 0 {
            break;
        }
        sleep_ms(5);
        ms += 5;
    }
    check!(send_take_result(&j.env, &j.id).map(|t| t.error.is_none()) == Some(true));
    std::env::remove_var("GRIMOIRE_SEND_CURL");
}

fn send_queue_reports_unwritable_request() {
    use grimoire::prelude::{bg_busy, canvas_init, App};
    let j = job_env("qfail", true);
    // a regular file where the send dir should be: the request cannot be written
    let file = j.env.send_dir.with_file_name("not-a-dir");
    std::fs::write(&file, "x").unwrap();
    let env = SendEnv { send_dir: file.clone(), curl: fake_curl() };
    check!(!bg_busy());
    check!(!send_queue(&env, &req(&j, "css-essay")));
    check!(!bg_busy());
    check!(!send_queue(&j.env, &SendRequest { nb_id: "../bad".into(), ..req(&j, "css-essay") }));
    // the sheet's end says so instead of "Sending to…"
    std::env::set_var("GRIMOIRE_SEND_DIR", &file);
    let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
    check!(canvas_init(&mut a.screen, 1860, 2480) == 0);
    send_sheet_submit(&mut a, &req(&j, "css-essay"), "CSS Essay");
    check!(a.toast.as_str() == "Send failed: couldn't save the request");
    check!(!bg_busy());
    std::env::remove_var("GRIMOIRE_SEND_DIR");
}

fn finished_message_without_result() {
    let j = job_env("nores", true);
    check!(send_finished_message(&j.env, &j.id) == "Send failed: see grimoire.log");
    check!(send_write_request(&j.env, &req(&j, "nope")) == 0);
    let _ = send_run(&j.env, &j.id, DAY1);
    check!(send_finished_message(&j.env, &j.id) == "Send failed: GitHub rejected the token (expired?)");
}

fn result_messages() {
    let ok = SendResult { error: None, dest_label: "CSS Essay".into(), path: "p".into(), pages: 2, repo: "dsimgbed/css-hq".into() };
    check!(send_result_message(&ok) == "Sent to CSS Essay");
    let with = |e: SendError| SendResult { error: Some(e), ..ok.clone() };
    check!(send_result_message(&with(SendError::TooLarge(60 * 1024 * 1024))).contains("60 MB"));
    check!(send_result_message(&with(SendError::Other("boom".into()))) == "Send failed: boom");
    check!(send_result_message(&with(SendError::Setup("no GitHub token".into()))) == "Send failed: no GitHub token");
    check!(send_result_message(&with(SendError::Forbidden)).contains("dsimgbed/css-hq"));
    check!(send_result_message(&with(SendError::TokenRejected)) == "Send failed: GitHub rejected the token (expired?)");
    for e in [SendError::Offline, SendError::NotFound, SendError::Conflict, SendError::Export] {
        check!(send_result_message(&with(e)).starts_with("Send failed: "));
    }
}

fn sheet_dest(key: &str, ocr: bool, prompts: &[&str]) -> Destination {
    Destination {
        key: key.into(),
        label: key.into(),
        repo: "o/r".into(),
        branch: "main".into(),
        path: "p/{notebook}".into(),
        prompt: prompts.first().map(|p| p.to_string()).unwrap_or_default(),
        prompts: prompts.iter().map(|p| p.to_string()).collect(),
        ocr,
        ..Destination::default()
    }
}

fn sheet_nb(folder: &str) -> grimoire::prelude::NotebookInfo {
    use grimoire::prelude::*;
    let mut nb = NotebookInfo::default();
    nb.id = FixedStr::from_str("20261130-120000-abcd");
    nb.name = FixedStr::from_str("Notebook Nov 27");
    nb.folder = FixedStr::from_str(folder);
    nb.page_ids = vec![1, 2];
    nb
}

fn sheet_ab() -> SendSheet {
    let mut s = SendSheet::default();
    send_sheet_open(&mut s, &sheet_nb("Essay/X"), vec![sheet_dest("A", true, &["strict", "clean"]), sheet_dest("B", false, &[])]);
    s
}

fn probe(s: &SendSheet, k: &str) -> String {
    send_sheet_probe(s, k).unwrap_or_else(|| "<none>".into())
}

fn sheet_defaults_and_cycling() {
    let mut s = sheet_ab();
    check!(s.open);
    check!(probe(&s, "title") == "Send \u{201c}Notebook Nov 27\u{201d} (2 pages)");
    check!(probe(&s, "dest") == "A" && probe(&s, "ocr") == "on" && probe(&s, "prompt") == "strict");
    check!(send_sheet_tap(&mut s, "send.prompt") == SsResult::Changed);
    check!(probe(&s, "prompt") == "clean");
    check!(send_sheet_tap(&mut s, "send.prompt") == SsResult::Changed);
    check!(probe(&s, "prompt") == "strict");
    check!(send_sheet_tap(&mut s, "send.dest") == SsResult::Changed);
    check!(probe(&s, "dest") == "B" && probe(&s, "ocr") == "off" && probe(&s, "prompt").is_empty());
    // (back to A: its defaults again)
    check!(send_sheet_tap(&mut s, "send.prompt") == SsResult::None);
    check!(send_sheet_tap(&mut s, "send.dest") == SsResult::Changed);
    check!(probe(&s, "dest") == "A" && probe(&s, "ocr") == "on" && probe(&s, "prompt") == "strict");
    // one destination: tapping it does nothing
    let mut one = SendSheet::default();
    send_sheet_open(&mut one, &sheet_nb(""), vec![sheet_dest("A", true, &[])]);
    check!(send_sheet_tap(&mut one, "send.dest") == SsResult::None && probe(&one, "dest") == "A");
    check!(send_sheet_tap(&mut one, "send.bogus") == SsResult::None);
    let mut nb1 = sheet_nb("");
    nb1.page_ids = vec![1];
    send_sheet_open(&mut one, &nb1, vec![sheet_dest("A", true, &[])]);
    check!(probe(&one, "title") == "Send \u{201c}Notebook Nov 27\u{201d} (1 page)");
}

fn sheet_send_builds_request() {
    let mut s = sheet_ab();
    let want = SendRequest { nb_id: "20261130-120000-abcd".into(), dest_key: "A".into(), ocr: true, prompt: "strict".into() };
    check!(send_sheet_tap(&mut s, "send.send") == SsResult::Send(want.clone()));
    check!(!s.open);
    let mut s = sheet_ab();
    check!(send_sheet_tap(&mut s, "send.ocr") == SsResult::Changed);
    check!(probe(&s, "ocr") == "off");
    check!(send_sheet_tap(&mut s, "send.send") == SsResult::Send(SendRequest { ocr: false, ..want }));
}

fn sheet_cancel_closes() {
    let mut s = sheet_ab();
    check!(send_sheet_tap(&mut s, "send.cancel") == SsResult::Close);
    check!(!s.open);
    check!(send_sheet_probe(&s, "dest").is_none());
}

fn offered_only_when_matching() {
    let base = tmp_dir("offered");
    let env = SendEnv { send_dir: base.join("send"), curl: String::new() };
    check!(!send_offered(&env, &sheet_nb("Essay/X")));
    std::fs::create_dir_all(&env.send_dir).unwrap();
    std::fs::write(env.send_dir.join("destinations.ini"), "[a]\nrepo = o/r\npath = p\nfolders = Essay/*\n").unwrap();
    check!(send_offered(&env, &sheet_nb("Essay/X")));
    check!(!send_offered(&env, &sheet_nb("")));
    // the menu's quiet read hands back the warnings instead of logging them; the same destinations
    std::fs::write(env.send_dir.join("destinations.ini"), "[a]\nrepo = o/r\npath = p\nfolders = Essay/*\nbogus = 1\n").unwrap();
    let (d, w) = send_read_destinations(&env.send_dir);
    check!(d.len() == 1 && w.len() == 1);
    check!(d == send_load_destinations(&env.send_dir));
    check!(send_offered(&env, &sheet_nb("Essay/X")));
}

#[test]
fn test_send() {
    run!(cfg_parses_spec_example);
    run!(cfg_defaults_and_prompts);
    run!(cfg_rejects_bad_sections);
    run!(folder_matching);
    run!(expand_basic);
    run!(expand_top_level_folder);
    run!(expand_sanitizes_names);
    run!(expand_rejects_unknown);
    run!(send_destinations_for_filters);
    run!(expand_hardening);
    run!(load_missing_file);
    run!(state_roundtrip);
    run!(state_ignores_bad_lines);
    run!(state_unreadable_is_untouched);
    run!(utc_iso_known_values);
    run!(local_date_shape);
    run!(info_json_shape);
    run!(info_json_has_page_ids_and_kinds);
    run!(page_kind_feedback_before_ink);
    run!(info_json_escapes);
    run!(base64_matches_known_vectors);
    run!(gh_upload_happy_path);
    run!(gh_token_never_in_argv);
    run!(gh_maps_errors);
    run!(gh_retries_non_fast_forward);
    run!(gh_conflict_after_three_attempts);
    run!(gh_cfg_symlink_not_followed);
    run!(gh_rejects_oversize);
    run!(gh_errors_never_contain_token);
    run!(gh_rejects_bad_inputs);
    run!(token_file_rules);
    run!(send_run_happy_path);
    run!(send_run_reuses_remembered_path);
    run!(send_run_error_results);
    run!(send_take_result_consumes);
    run!(send_queue_runs_in_background);
    run!(send_env_overrides);
    run!(send_run_without_curl_fails_closed);
    run!(send_queue_clears_stale_result);
    run!(send_queue_reports_unwritable_request);
    run!(finished_message_without_result);
    run!(result_messages);
    run!(sheet_defaults_and_cycling);
    run!(sheet_send_builds_request);
    run!(sheet_cancel_closes);
    run!(offered_only_when_matching);
    done();
}

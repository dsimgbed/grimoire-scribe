//! "Send to…" (docs/superpowers/specs/2026-11-30-grimoire-send-to-github-design.md): destinations
//! config, folder matching and path templates.

mod testlib;
use grimoire::json_min::*;
use grimoire::send_config::*;
use grimoire::send_record::*;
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
    run!(info_json_escapes);
    done();
}

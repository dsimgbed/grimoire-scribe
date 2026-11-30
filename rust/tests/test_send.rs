//! "Send to…" (docs/superpowers/specs/2026-11-30-grimoire-send-to-github-design.md): destinations
//! config, folder matching and path templates.

mod testlib;
use grimoire::send_config::*;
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
    done();
}

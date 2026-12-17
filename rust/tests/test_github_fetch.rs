//! Two-way GitHub (docs/superpowers/specs/2026-12-08-two-way-github-design.md): PDFs under a
//! destination's `fetch` folder are fetched into import/ and moved to `done/` in the repo.

mod testlib;
use grimoire::github_fetch::*;
use grimoire::send_config::*;
use grimoire::send_github::SendError;
use std::path::{Path, PathBuf};
use testlib::*;

// ---- config ----

fn cfg_fetch_key() {
    let (d, w) = send_parse_destinations("[a]\nrepo=o/r\npath=p\nfetch = to-kindle\n[b]\nrepo=o/r\npath=p\n[c]\nrepo=o/r\npath=p\nfetch=to-kindle/ ; inbox\n");
    check!(w.is_empty() && d.len() == 3);
    check!(d[0].fetch == "to-kindle/");
    check!(d[1].fetch.is_empty());
    check!(d[2].fetch == "to-kindle/");
    for bad in ["/abs", "a/../b", ".."] {
        let (d, w) = send_parse_destinations(&format!("[a]\nrepo=o/r\npath=p\nfetch={bad}\n"));
        check!(d.len() == 1 && d[0].fetch.is_empty() && w.len() == 1);
    }
    let (d, _) = send_parse_destinations("[a]\nrepo=o/r\npath=p\nfetch=./in//box/\n");
    check!(d[0].fetch == "in/box/");
}

// ---- tree, pick, mapping ----

const TREE: &str = r#"{"sha":"t0","tree":[
 {"path":"README.md","mode":"100644","type":"blob","sha":"r1","size":10},
 {"path":"to-kindle","mode":"040000","type":"tree","sha":"d1"},
 {"path":"to-kindle/a.pdf","mode":"100644","type":"blob","sha":"aaa","size":1200},
 {"path":"to-kindle/Readings/B.PDF","mode":"100755","type":"blob","sha":"bbb","size":900},
 {"path":"to-kindle/Readings/Week 1/c.pdf","mode":"100644","type":"blob","sha":"ccc","size":800},
 {"path":"to-kindle/done/old.pdf","mode":"100644","type":"blob","sha":"ddd","size":800},
 {"path":"to-kindle/Done/old2.pdf","mode":"100644","type":"blob","sha":"ddd2","size":800},
 {"path":"to-kindle/notes.txt","mode":"100644","type":"blob","sha":"eee","size":8},
 {"path":"to-kindle/huge.pdf","mode":"100644","type":"blob","sha":"fff","size":60000000},
 {"path":"to-kindleX/z.pdf","mode":"100644","type":"blob","sha":"ggg","size":8},
 {"path":"to-kindle/seen.pdf","mode":"100644","type":"blob","sha":"hhh","size":8}
],"truncated":false}"#;

fn tree_parse() {
    let (blobs, truncated) = fetch_parse_tree(TREE.as_bytes()).expect("parses");
    check!(!truncated);
    check!(blobs.len() == 10);
    check!(blobs[1] == TreeBlob { path: "to-kindle/a.pdf".into(), sha: "aaa".into(), size: 1200, mode: "100644".into() });
    check!(blobs[2].mode == "100755");
    check!(fetch_parse_tree(b"{\"tree\":[],\"truncated\":true}").map(|t| t.1) == Some(true));
    check!(fetch_parse_tree(b"not json").is_none());
    check!(fetch_parse_tree(b"{\"message\":\"x\"}").is_none());
}

fn tree_pick() {
    let (blobs, _) = fetch_parse_tree(TREE.as_bytes()).unwrap();
    let (picks, left, fb) = fetch_pick(&blobs, "to-kindle/", &["hhh".to_string()]);
    let paths: Vec<&str> = picks.iter().map(|p| p.blob.path.as_str()).collect();
    check!(paths == vec!["to-kindle/a.pdf", "to-kindle/Readings/B.PDF", "to-kindle/Readings/Week 1/c.pdf"]);
    check!(picks[0].folder.is_empty() && picks[0].name == "a.pdf");
    check!(picks[1].folder == "Readings" && picks[1].name == "B.PDF");
    check!(picks[2].folder == "Readings" && picks[2].name == "c.pdf");
    check!(left.len() == 1 && left[0].path == "to-kindle/seen.pdf");
    check!(fb.is_empty());
}

fn folder_mapping() {
    check!(fetch_map("x.pdf") == ("".to_string(), "x.pdf".to_string()));
    check!(fetch_map("Readings/x.pdf") == ("Readings".to_string(), "x.pdf".to_string()));
    check!(fetch_map("A/B/C/x.pdf") == ("A".to_string(), "x.pdf".to_string()));
    let (f, n) = fetch_map("We:ek*1/a\"b.pdf");
    check!(f == "We_ek_1" && n == "a_b.pdf");
    check!(fetch_map(".hidden/x.pdf").0 == "hidden");
    check!(fetch_map(" done /x.pdf").0 == "done_");
    check!(fetch_map("..pdf").1.ends_with(".pdf"));
    let long = format!("{}.pdf", "n".repeat(300));
    let n = fetch_map(&long).1;
    check!(n.ends_with(".pdf") && n.len() <= 128);
}

fn done_paths() {
    check!(fetch_done_path("to-kindle/", "to-kindle/Readings/x.pdf") == "to-kindle/done/Readings/x.pdf");
    check!(fetch_done_path("to-kindle/", "to-kindle/x.pdf") == "to-kindle/done/x.pdf");
}

// ---- fetched.tsv ----

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(tl_tmp()).join(format!("ghf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fetched_roundtrip() {
    let d = tmp("tsv");
    check!(fetched_load(&d).is_empty());
    check!(fetched_append(&d, "o/r", "to-kindle/a.pdf", "aaa") == 0);
    check!(fetched_append(&d, "o/r", "to-kindle/b c.pdf", "bbb") == 0);
    check!(fetched_append(&d, "o/r", "bad\tpath", "ccc") != 0);
    check!(fetched_append(&d, "o/r", "bad\npath", "ccc") != 0);
    std::fs::write(d.join(FETCHED_FILE), format!("{}junk line\n\n", std::fs::read_to_string(d.join(FETCHED_FILE)).unwrap())).unwrap();
    check!(fetched_load(&d) == vec!["aaa".to_string(), "bbb".to_string()]);
    let txt = std::fs::read_to_string(d.join(FETCHED_FILE)).unwrap();
    check!(txt.starts_with("o/r\tto-kindle/a.pdf\taaa\n"));
}

// ---- the move commit ----

fn move_tree_json() {
    let moves = vec![
        TreeBlob { path: "to-kindle/a.pdf".into(), sha: "aaa".into(), size: 1, mode: "100644".into() },
        TreeBlob { path: "to-kindle/R/b.pdf".into(), sha: "bbb".into(), size: 1, mode: "100755".into() },
    ];
    let j = fetch_move_tree_json("t0", "to-kindle/", &moves);
    check!(j == concat!(
        r#"{"base_tree":"t0","tree":["#,
        r#"{"path":"to-kindle/a.pdf","mode":"100644","type":"blob","sha":null},"#,
        r#"{"path":"to-kindle/done/a.pdf","mode":"100644","type":"blob","sha":"aaa"},"#,
        r#"{"path":"to-kindle/R/b.pdf","mode":"100755","type":"blob","sha":null},"#,
        r#"{"path":"to-kindle/done/R/b.pdf","mode":"100755","type":"blob","sha":"bbb"}"#,
        "]}"
    ));
}

// ---- scheduling ----

fn scheduling() {
    let t = 1_800_000_000i64;
    check!(fetch_due(t, None, true, false));
    check!(!fetch_due(t, None, false, false));
    check!(!fetch_due(t, None, true, true));
    check!(!fetch_due(t, Some(t - FETCH_INTERVAL_S + 1), true, false));
    check!(fetch_due(t, Some(t - FETCH_INTERVAL_S), true, false));
    check!(fetch_due(t, Some(t + 3600), true, false));
    check!(FETCH_INTERVAL_S == 15 * 60);
}

fn wifi_gate() {
    use FetchStep::*;
    // due: ask once; not due: nothing, whatever the (stale) status says
    check!(fetch_tick_step(true, FetchGate::Idle, false, Some(true), 1000) == AskStatus);
    check!(fetch_tick_step(false, FetchGate::Idle, false, Some(true), 1000) == Wait);
    // asked: wait while the helper's job runs, then decide on the fresh status
    check!(fetch_tick_step(true, FetchGate::Asked(1000), true, Some(true), 2000) == Wait);
    check!(fetch_tick_step(true, FetchGate::Asked(1000), false, Some(true), 2000) == Queue);
    check!(fetch_tick_step(true, FetchGate::Asked(1000), false, Some(false), 2000) == Skip);
    check!(fetch_tick_step(true, FetchGate::Asked(1000), false, None, 2000) == Skip);
    // no answer in time: decide on what is there
    check!(fetch_tick_step(true, FetchGate::Asked(1000), true, Some(false), 1000 + FETCH_STATUS_WAIT_MS) == Skip);
}

fn warn_once() {
    let mut warned = Vec::new();
    let mut r = FetchResult { no_space: "b.pdf".into(), no_space_sha: "bbb".into(), ..Default::default() };
    check!(fetch_warn_once(&mut warned, &mut r) && r.no_space == "b.pdf" && warned == vec!["bbb".to_string()]);
    let mut r2 = r.clone();
    check!(!fetch_warn_once(&mut warned, &mut r2) && r2.no_space.is_empty());
    check!(fetch_result_message(&r2, false).is_none());
    let mut none = FetchResult::default();
    check!(!fetch_warn_once(&mut warned, &mut none) && warned.len() == 1);
    for i in 0..60 {
        let mut r = FetchResult { no_space: "x.pdf".into(), no_space_sha: format!("s{i}"), ..Default::default() };
        fetch_warn_once(&mut warned, &mut r);
    }
    check!(warned.len() == 50 && warned.last().map(String::as_str) == Some("s59"));
    // another error in the same run is never hidden behind the space warning (manual)
    let r = FetchResult { error: Some(SendError::Offline), no_space: "b.pdf".into(), no_space_sha: "bbb".into(), ..Default::default() };
    check!(fetch_result_message(&r, true).as_deref() == Some("Fetch failed: no Wi-Fi or GitHub unreachable"));
    let r = FetchResult { error: Some(SendError::Offline), fetched: 2, ..Default::default() };
    check!(fetch_result_message(&r, true).as_deref() == Some("Fetched 2 PDFs; Fetch failed: no Wi-Fi or GitHub unreachable"));
    check!(fetch_result_message(&r, false).as_deref() == Some("Fetched 2 PDFs from GitHub"));
}

// ---- the job over the fake curl ----

fn fake_curl() -> String {
    format!("{}/tests/fixtures/github_fetch/fake_curl.py", env!("CARGO_MANIFEST_DIR"))
}

struct J {
    env: FetchEnv,
    log: PathBuf,
    blobs: PathBuf,
}

const PDF_A: &[u8] = b"%PDF-1.4 a\n%%EOF\n";
const PDF_B: &[u8] = b"%PDF-1.4 bb\n%%EOF\n";

/// The fetch folder's subtree listing (as GitHub gives it: paths relative to the folder) for full repo paths.
fn tree_of(entries: &[(&str, &str, usize)]) -> String {
    tree_of_t(entries, false)
}

fn tree_of_t(entries: &[(&str, &str, usize)], truncated: bool) -> String {
    let items: Vec<String> = entries.iter().map(|(p, s, n)| format!(r#"{{"path":"{}","mode":"100644","type":"blob","sha":"{s}","size":{n}}}"#, p.strip_prefix("to-kindle/").unwrap_or(p))).collect();
    format!(r#"{{"sha":"d1","tree":[{}],"truncated":{truncated}}}"#, items.join(","))
}

fn set_tree(entries: &[(&str, &str, usize)]) {
    std::fs::write(std::env::var("FAKE_GH_TREE").unwrap(), tree_of(entries)).unwrap();
}

fn job(tag: &str, repo: &str, token: bool) -> J {
    let base = tmp(&format!("job-{tag}"));
    let send_dir = base.join("send");
    std::fs::create_dir_all(&send_dir).unwrap();
    std::fs::write(send_dir.join("destinations.ini"), format!("[nb]\nlabel = Notes\nrepo = {repo}\npath = scribe/{{notebook}}\nfetch = to-kindle/\n\n[plain]\nrepo = x/other\npath = p\n")).unwrap();
    if token {
        std::fs::write(send_dir.join("github_token"), "ghp_TESTSECRET\n").unwrap();
    }
    let blobs = base.join("blobs");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join("aaa"), PDF_A).unwrap();
    std::fs::write(blobs.join("bbb"), PDF_B).unwrap();
    let tree = base.join("tree.json");
    std::fs::write(&tree, tree_of(&[("to-kindle/a.pdf", "aaa", PDF_A.len()), ("to-kindle/Readings/b.pdf", "bbb", PDF_B.len()), ("to-kindle/done/z.pdf", "zzz", 3)])).unwrap();
    let log = base.join("calls.log");
    // Safe: the test runs with --test-threads=1 and one #[test] fn.
    std::env::set_var("FAKE_CURL_LOG", &log);
    std::env::set_var("FAKE_GH_TREE", &tree);
    std::env::set_var("FAKE_GH_BLOBS", &blobs);
    std::env::remove_var("FAKE_GH_TREE2");
    std::env::remove_var("FAKE_GH_NOFOLDER");
    J { env: FetchEnv { send_dir, curl: fake_curl(), import_dir: base.join("import") }, log, blobs }
}

fn calls(j: &J) -> Vec<String> {
    std::fs::read_to_string(&j.log).unwrap_or_default().lines().map(String::from).collect()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn job_happy_path() {
    let j = job("happy", "x/ok", true);
    // a file of that name is there already: the new one gets a name of its own
    std::fs::create_dir_all(j.env.import_dir.join("Readings")).unwrap();
    std::fs::write(j.env.import_dir.join("Readings/b.pdf"), b"other").unwrap();
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.fetched == 2 && r.moved);
    check!(std::fs::read(j.env.import_dir.join("a.pdf")).unwrap_or_default() == PDF_A);
    check!(names_in(&j.env.import_dir.join("Readings")) == vec!["b 2.pdf".to_string(), "b.pdf".to_string()]);
    check!(std::fs::read(j.env.import_dir.join("Readings/b 2.pdf")).unwrap_or_default() == PDF_B);
    check!(!names_in(&j.env.import_dir).iter().any(|n| n.starts_with('.')));
    check!(fetched_load(&j.env.send_dir) == vec!["aaa".to_string(), "bbb".to_string()]);
    let c = calls(&j);
    let blob_calls: Vec<&String> = c.iter().filter(|l| l.contains("/git/blobs/")).collect();
    check!(blob_calls.len() == 2 && blob_calls.iter().all(|l| l.contains("application/vnd.github.raw")));
    let cap_a = format!("\"--max-filesize\", \"{}\"", PDF_A.len() as u64 + FETCH_SIZE_SLACK);
    check!(blob_calls[0].contains(&cap_a));
    check!(c.iter().all(|l| !l.contains("ghp_TESTSECRET") && l.contains("\"cfg_has_auth\": true")));
    let tree_post: Vec<&String> = c.iter().filter(|l| l.contains("\"POST\"") && l.contains("/git/trees")).collect();
    check!(tree_post.len() == 1);
    check!(tree_post[0].contains("to-kindle/done/Readings/b.pdf") && tree_post[0].contains("\\\"sha\\\":null"));
    check!(c.iter().filter(|l| l.contains("\"PATCH\"")).count() == 1);
    // only the fetch folder's subtree is listed recursively, never the whole repo
    check!(c.iter().any(|l| l.contains("/git/trees/d1?recursive=1")) && !c.iter().any(|l| l.contains("/git/trees/t0?recursive")));
    // nothing left in the work dir, no curl.cfg
    check!(!j.env.send_dir.join("fetch-tmp/curl.cfg").exists());
    let r2 = fetch_take_result(&j.env, "manual").expect("a result");
    check!(r2.fetched == 2 && r2.error.is_none() && r2.moved);
    check!(fetch_take_result(&j.env, "manual").is_none());

    // The tree after the move: nothing new, nothing downloaded, no commit.
    std::fs::write(std::env::var("FAKE_GH_TREE").unwrap(), tree_of(&[("to-kindle/done/a.pdf", "aaa", PDF_A.len()), ("to-kindle/done/Readings/b.pdf", "bbb", PDF_B.len())])).unwrap();
    let before = calls(&j).len();
    let r = fetch_run(&j.env, "auto");
    let c = calls(&j);
    check!(r.error.is_none() && r.fetched == 0);
    check!(!c[before..].iter().any(|l| l.contains("/git/blobs/") || l.contains("\"PATCH\"")));
    check!(fetch_result_message(&r, false).is_none());
    check!(fetch_result_message(&r, true).as_deref() == Some("Nothing new on GitHub"));
    let _ = &j.blobs;
}

fn job_moves_leftovers() {
    let j = job("left", "x/ok", true);
    check!(fetched_append(&j.env.send_dir, "x/ok", "to-kindle/a.pdf", "aaa") == 0);
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == 1 && r.moved);
    check!(!j.env.import_dir.join("a.pdf").exists());
    let c = calls(&j);
    check!(c.iter().filter(|l| l.contains("/git/blobs/")).count() == 1);
    let tree_post = c.iter().find(|l| l.contains("\"POST\"") && l.contains("/git/trees")).cloned().unwrap_or_default();
    check!(tree_post.contains("to-kindle/done/a.pdf") && tree_post.contains("to-kindle/done/Readings/b.pdf"));
    check!(fetch_result_message(&r, false).as_deref() == Some("Fetched 1 PDF from GitHub"));
}

fn job_retries_racy_ref() {
    let j = job("racy", "x/racy", true);
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == 2 && r.moved);
    check!(calls(&j).iter().filter(|l| l.contains("\"PATCH\"")).count() == 2);
    let j = job("alwaysracy", "x/alwaysracy", true);
    let r = fetch_run(&j.env, "auto");
    // fetched, but the move did not go in: the files stay fetched, the error is only logged
    check!(r.error.is_none() && r.fetched == 2 && !r.moved);
    check!(fetch_result_message(&r, false).as_deref() == Some("Fetched 2 PDFs from GitHub"));
}

fn job_errors() {
    for (repo, want) in [("x/offline", SendError::Offline), ("x/denied", SendError::TokenRejected), ("x/missing", SendError::NotFound), ("x/forbidden", SendError::Forbidden)] {
        let j = job(repo.trim_start_matches("x/"), repo, true);
        let r = fetch_run(&j.env, "manual");
        check!(r.error.as_ref() == Some(&want) && r.fetched == 0);
        check!(fetch_result_message(&r, false).is_none());
        check!(fetch_result_message(&r, true).is_some_and(|m| !m.contains("ghp_")));
        check!(names_in(&j.env.import_dir).is_empty());
    }
    let j = job("notoken", "x/ok", false);
    let r = fetch_run(&j.env, "manual");
    check!(matches!(r.error, Some(SendError::Setup(_))));
    let mut j = job("nocurl", "x/ok", true);
    j.env.curl = String::new();
    check!(matches!(fetch_run(&j.env, "manual").error, Some(SendError::Setup(_))));
    check!(calls(&j).is_empty());
    let r = FetchResult { error: Some(SendError::TokenRejected), repo: "x/ok".into(), ..Default::default() };
    check!(fetch_result_message(&r, true).as_deref() == Some("Fetch failed: GitHub rejected the token (expired?)"));
}

fn job_skips_missing_blob() {
    let j = job("noblob", "x/ok", true);
    std::fs::remove_file(j.blobs.join("aaa")).unwrap();
    let r = fetch_run(&j.env, "manual");
    // the missing one is an error; the other still comes, and only it is moved
    check!(r.fetched == 1 && r.moved && r.error.is_some());
    check!(!j.env.import_dir.join("a.pdf").exists());
    check!(names_in(&j.env.import_dir).iter().all(|n| !n.ends_with(".part")));
    check!(fetched_load(&j.env.send_dir) == vec!["bbb".to_string()]);
}

fn stale_parts_cleaned() {
    let j = job("stale", "x/ok", true);
    let im = &j.env.import_dir;
    std::fs::create_dir_all(im.join("R/Deep")).unwrap();
    let gone = [".ghfetch-old.part", "R/.ghfetch-x.part"];
    let kept = ["ghfetch-a.part", ".ghfetch-a.pdf", ".ghfetch-a.part.pdf", "x.pdf", "R/notes.part", "R/Deep/.ghfetch-deep.part"];
    for f in gone.iter().chain(kept.iter()) {
        std::fs::write(im.join(f), b"x").unwrap();
    }
    let victim = im.join("victim.bin");
    std::fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(&victim, im.join(".ghfetch-link.part")).unwrap();
    std::fs::create_dir_all(im.join(".ghfetch-dir.part")).unwrap();
    check!(fetch_clean_stale(im) == 2);
    check!(gone.iter().all(|f| !im.join(f).exists()));
    check!(kept.iter().all(|f| im.join(f).exists()));
    check!(victim.exists() && im.join(".ghfetch-link.part").symlink_metadata().is_ok() && im.join(".ghfetch-dir.part").is_dir());
    // and the job does it at its start
    std::fs::write(im.join("R/.ghfetch-y.part"), b"x").unwrap();
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == 2 && !im.join("R/.ghfetch-y.part").exists());
}

fn space_check() {
    check!(fetch_space_ok(None, 1 << 40));
    check!(fetch_space_ok(Some(10 + FETCH_FREE_MARGIN), 10));
    check!(!fetch_space_ok(Some(9 + FETCH_FREE_MARGIN), 10));
    let j = job("space", "x/ok", true);
    // room for a.pdf and its margin, one byte short for b.pdf (a byte longer)
    std::env::set_var("GRIMOIRE_FETCH_FREE_BYTES", (PDF_A.len() as u64 + FETCH_FREE_MARGIN).to_string());
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == 1 && r.no_space == "b.pdf" && r.no_space_sha == "bbb" && r.moved);
    check!(j.env.import_dir.join("a.pdf").exists() && !j.env.import_dir.join("Readings/b.pdf").exists());
    check!(fetched_load(&j.env.send_dir) == vec!["aaa".to_string()]);
    let tree_post = calls(&j).into_iter().find(|l| l.contains("\"POST\"") && l.contains("/git/trees")).unwrap_or_default();
    check!(tree_post.contains("to-kindle/done/a.pdf") && !tree_post.contains("done/Readings/b.pdf"));
    check!(fetch_result_message(&r, false).as_deref() == Some("Fetched 1 PDF; not enough space for b.pdf"));
    let t = fetch_take_result(&j.env, "auto");
    check!(t.as_ref().map(|t| t.no_space.as_str() == "b.pdf" && t.no_space_sha == "bbb" && t.fetched == 1) == Some(true));
    std::env::set_var("GRIMOIRE_FETCH_FREE_BYTES", "1000");
    let r = fetch_run(&j.env, "manual");
    check!(r.fetched == 0 && r.no_space == "b.pdf");
    check!(fetch_result_message(&r, false).as_deref() == Some("Not enough space for b.pdf"));
    check!(fetch_result_message(&r, true).as_deref() == Some("Not enough space for b.pdf"));
    std::env::remove_var("GRIMOIRE_FETCH_FREE_BYTES");
}

fn auto_runs_are_capped() {
    let j = job("cap", "x/ok", true);
    let mut entries = Vec::new();
    for i in 0..7 {
        std::fs::write(j.blobs.join(format!("s{i}")), PDF_A).unwrap();
        entries.push((format!("to-kindle/p{i}.pdf"), format!("s{i}")));
    }
    let e: Vec<(&str, &str, usize)> = entries.iter().map(|(p, s)| (p.as_str(), s.as_str(), PDF_A.len())).collect();
    set_tree(&e);
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == FETCH_AUTO_MAX && FETCH_AUTO_MAX == 5);
    // (the fake's tree does not change: the 5 fetched are now "already fetched", the 2 left come next)
    let r = fetch_run(&j.env, "auto");
    check!(r.fetched == 2 && r.already == 5);
    let j = job("nocap", "x/ok", true);
    for i in 0..7 {
        std::fs::write(j.blobs.join(format!("s{i}")), PDF_A).unwrap();
    }
    set_tree(&e);
    check!(fetch_run(&j.env, "manual").fetched == 7);
}

fn same_blob_twice_downloads_once() {
    let j = job("dup", "x/ok", true);
    set_tree(&[("to-kindle/a.pdf", "aaa", PDF_A.len()), ("to-kindle/Copy/a.pdf", "aaa", PDF_A.len())]);
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.fetched == 1 && r.moved);
    let c = calls(&j);
    check!(c.iter().filter(|l| l.contains("/git/blobs/")).count() == 1);
    let tree_post = c.iter().find(|l| l.contains("\"POST\"") && l.contains("/git/trees")).cloned().unwrap_or_default();
    check!(tree_post.contains("to-kindle/done/a.pdf") && tree_post.contains("to-kindle/done/Copy/a.pdf"));
    check!(fetched_load(&j.env.send_dir) == vec!["aaa".to_string()]);
}

fn retry_rereads_the_tree() {
    let j = job("reread", "x/racy", true);
    // after the first (refused) ref update, b.pdf is gone from the folder: its move is dropped
    let t2 = j.blobs.parent().unwrap().join("tree2.json");
    std::fs::write(&t2, tree_of(&[("to-kindle/a.pdf", "aaa", PDF_A.len())])).unwrap();
    std::env::set_var("FAKE_GH_TREE2", &t2);
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == 2 && r.moved);
    let posts: Vec<String> = calls(&j).into_iter().filter(|l| l.contains("\"POST\"") && l.contains("/git/trees")).collect();
    check!(posts.len() == 2);
    check!(posts[0].contains("done/Readings/b.pdf") && !posts[1].contains("Readings/b.pdf") && posts[1].contains("to-kindle/done/a.pdf"));
    // everything gone on the retry: nothing to commit, and no error
    let j = job("reread2", "x/racy", true);
    let t2 = j.blobs.parent().unwrap().join("tree2.json");
    std::fs::write(&t2, tree_of(&[])).unwrap();
    std::env::set_var("FAKE_GH_TREE2", &t2);
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && r.fetched == 2);
    check!(calls(&j).iter().filter(|l| l.contains("\"PATCH\"")).count() == 1);
    std::env::remove_var("FAKE_GH_TREE2");
}

fn reuploads_and_listing() {
    let j = job("reup", "x/ok", true);
    check!(fetch_run(&j.env, "manual").fetched == 2);
    // a.pdf put back in to-kindle/ later: moved again, no download, and the manual toast says why
    set_tree(&[("to-kindle/a.pdf", "aaa", PDF_A.len())]);
    let before = calls(&j).len();
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.fetched == 0 && r.already == 1 && r.already_name == "a.pdf" && r.moved);
    check!(!calls(&j)[before..].iter().any(|l| l.contains("/git/blobs/")));
    check!(fetch_result_message(&r, true).as_deref() == Some("a.pdf was already fetched before"));
    check!(fetch_result_message(&r, false).is_none());
    let r2 = FetchResult { already: 3, ..Default::default() };
    check!(fetch_result_message(&r2, true).as_deref() == Some("3 PDFs were already fetched before"));
    // a cut listing is said in the result and the manual toast
    let j = job("trunc", "x/ok", true);
    std::fs::write(std::env::var("FAKE_GH_TREE").unwrap(), tree_of_t(&[("to-kindle/a.pdf", "aaa", PDF_A.len())], true)).unwrap();
    let r = fetch_run(&j.env, "manual");
    check!(r.truncated && r.fetched == 1);
    check!(fetch_take_result(&j.env, "manual").is_some_and(|t| t.truncated));
    check!(fetch_result_message(&r, true).as_deref() == Some("Fetched 1 PDF; GitHub's list was cut short, fetch again"));
    // no fetch folder in the repo: nothing, no error, no recursive listing
    let j = job("nofolder", "x/ok", true);
    std::env::set_var("FAKE_GH_NOFOLDER", "1");
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.fetched == 0);
    check!(!calls(&j).iter().any(|l| l.contains("recursive")));
    std::env::remove_var("FAKE_GH_NOFOLDER");
}

fn offered_only_with_fetch() {
    let j = job("offer", "x/ok", true);
    check!(fetch_offered(&j.env.send_dir));
    std::fs::write(j.env.send_dir.join("destinations.ini"), "[a]\nrepo=o/r\npath=p\n").unwrap();
    check!(!fetch_offered(&j.env.send_dir));
    check!(!fetch_offered(Path::new("/nonexistent-grimoire-fetch")));
}

fn queue_runs_in_background() {
    use grimoire::prelude::{bg_busy, bg_poll_job, sleep_ms, BgKind, FixedStr};
    let mut j = job("queue", "x/ok", true);
    // (the child finds import/ under the store root, as on the Kindle)
    let root = j.env.send_dir.parent().unwrap().join("root");
    check!(grimoire::prelude::store_init(root.to_str().unwrap()) == 0);
    j.env.import_dir = root.join("import");
    std::env::set_var("GRIMOIRE_SEND_CURL", fake_curl());
    check!(!bg_busy());
    check!(fetch_queue(&j.env, true));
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
    check!(kind == BgKind::GithubFetch as i32 && res == 1 && id.as_str() == "manual");
    let t = fetch_take_result(&j.env, "manual");
    check!(t.as_ref().map(|t| t.error.is_none() && t.fetched == 2) == Some(true));
    check!(j.env.import_dir.join("a.pdf").exists() && j.env.import_dir.join("Readings/b.pdf").exists());
    // an automatic run is queued without notify (it does not hold the slot ahead of imports), and its end
    // still comes back through bg_poll_job (poll_jobs hands it to fetch_job_finished)
    set_tree(&[("to-kindle/c.pdf", "aaa2", PDF_A.len())]);
    std::fs::write(j.blobs.join("aaa2"), PDF_A).unwrap();
    check!(fetch_queue(&j.env, false));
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
    check!(kind == BgKind::GithubFetch as i32 && res == 0 && id.as_str() == "auto");
    check!(fetch_take_result(&j.env, "auto").is_some_and(|t| t.error.is_none() && t.fetched == 1));
    std::env::remove_var("GRIMOIRE_SEND_CURL");
}

// ---- coach feedback (docs/superpowers/specs/2026-12-15-coach-feedback-to-scribe-design.md §5) ----

use grimoire::coach_feedback::{feedback_dir, queue_list};

const FB_STAMP: &str = "20261215T101500";

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type().unwrap().is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// A feedback file for notebook `nb` with two remarks on page ids 2 and 3 (the fixture notebook has pages 1..4).
fn fb_json(schema: u32, nb: &str) -> String {
    format!(
        r#"{{"schema":{schema},"notebook_id":"{nb}","notebook":"Spain","sent_at":"2026-12-14T10:48:20Z","page_order":[1,2,3,4],"title":"Coach: Spain","remarks":[
{{"page":3,"page_id":3,"box":[100,100,300,900],"quote":"three","heading":"On three","body_md":"Body **three**."}},
{{"page":2,"page_id":2,"box":[200,100,400,900],"quote":"two","heading":"On two","body_md":"Body two."}}]}}"#
    )
}

/// The job's store with the fixture notebook `spain` in it (or without, when `with_nb` is false).
fn fb_job(tag: &str, with_nb: bool) -> J {
    let j = job(tag, "x/ok", true);
    let root = j.env.send_dir.parent().unwrap().join("root");
    check!(grimoire::prelude::store_init(root.to_str().unwrap()) == 0);
    grimoire::prelude::store_set_device(100.0, 620, 826);
    if with_nb {
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain"), &root.join("notebooks").join("spain"));
    }
    j
}

fn fb_path(nb: &str) -> String {
    format!("to-kindle/feedback/{nb}-{FB_STAMP}.feedback.json")
}

fn tree_post(j: &J) -> String {
    calls(j).iter().find(|l| l.contains("\"POST\"") && l.contains("/git/trees")).cloned().unwrap_or_default()
}

fn feedback_is_queued() {
    let j = fb_job("fbq", true);
    let body = fb_json(1, "spain");
    std::fs::write(j.blobs.join("fb1"), &body).unwrap();
    set_tree(&[("to-kindle/a.pdf", "aaa", PDF_A.len()), (&fb_path("spain"), "fb1", body.len())]);
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.moved && r.fetched == 1);
    check!(r.feedback == vec![("Spain 1492".to_string(), 2)] && r.feedback_missing == 0);
    let fdir = feedback_dir(&j.env.send_dir);
    let q = queue_list(&fdir, "spain");
    check!(q.len() == 1 && q[0].stamp == FB_STAMP && q[0].remarks == 2 && q[0].page_order == vec![1, 2, 3, 4]);
    check!(q[0].inserts.iter().map(|i| i.after_page_id).collect::<Vec<_>>() == vec![2, 3]);
    check!(q[0].inserts.iter().all(|i| i.png.is_file() && i.png.starts_with(fdir.join("pending"))));
    // downloaded with the feedback size cap (not the PDF's 50 MB), left no temp file, and nothing in import/
    let c = calls(&j);
    check!(c.iter().filter(|l| l.contains("/git/blobs/fb1")).count() == 1);
    check!(names_in(&j.env.send_dir.join("fetch-tmp")).iter().all(|n| !n.contains("fb1")));
    check!(fetched_load(&j.env.send_dir).contains(&"fb1".to_string()) && fetched_load(&j.env.send_dir).contains(&"aaa".to_string()));
    let post = tree_post(&j);
    check!(post.contains("to-kindle/done/feedback/spain-20261215T101500.feedback.json") && post.contains("to-kindle/done/a.pdf"));
    check!(!j.env.import_dir.join("feedback").exists());
    // the result file carries the feedback to the UI's toast
    let t = fetch_take_result(&j.env, "manual").expect("a result");
    check!(t.feedback == r.feedback && t.feedback_missing == 0 && t.feedback_bad == 0 && t.fetched == 1);
    check!(fetch_result_message(&t, false).as_deref() == Some("Fetched 1 PDF; Coach feedback for Spain 1492: 2 remarks"));
}

fn feedback_toasts() {
    let fb = |v: &[(&str, u32)]| FetchResult { feedback: v.iter().map(|(n, k)| (n.to_string(), *k)).collect(), ..Default::default() };
    // the first notebook's name, every file's remarks summed, singular and plural; an automatic run speaks too
    for manual in [true, false] {
        check!(fetch_result_message(&fb(&[("Spain 1492", 3)]), manual).as_deref() == Some("Coach feedback for Spain 1492: 3 remarks"));
        check!(fetch_result_message(&fb(&[("Spain 1492", 1)]), manual).as_deref() == Some("Coach feedback for Spain 1492: 1 remark"));
        check!(fetch_result_message(&fb(&[("Spain 1492", 3), ("Other", 4)]), manual).as_deref() == Some("Coach feedback for Spain 1492: 7 remarks"));
    }
    // a file for a notebook that is not here
    let missing = FetchResult { feedback_missing: 1, ..Default::default() };
    check!(fetch_result_message(&missing, true).as_deref() == Some("Feedback for a notebook that isn't here"));
    check!(fetch_result_message(&missing, false).as_deref() == Some("Feedback for a notebook that isn't here"));
    // one that could be used wins over one that could not
    let both = FetchResult { feedback: vec![("A".to_string(), 2)], feedback_missing: 1, ..Default::default() };
    check!(fetch_result_message(&both, true).as_deref() == Some("Coach feedback for A: 2 remarks"));
    // with PDFs: after them; the manual run's "Nothing new" is not said beside feedback
    let with_pdf = FetchResult { fetched: 2, feedback: vec![("A".to_string(), 2)], ..Default::default() };
    check!(fetch_result_message(&with_pdf, false).as_deref() == Some("Fetched 2 PDFs; Coach feedback for A: 2 remarks"));
    check!(fetch_result_message(&FetchResult { already: 1, already_name: "x.pdf".into(), ..fb(&[("A", 2)]) }, true).as_deref() == Some("Coach feedback for A: 2 remarks"));
    // an error, or a full storage, is said first
    let err = FetchResult { error: Some(SendError::Offline), ..fb(&[("A", 2)]) };
    check!(fetch_result_message(&err, true).as_deref() == Some("Fetch failed: no Wi-Fi or GitHub unreachable"));
    let full = FetchResult { no_space: "b.pdf".into(), ..fb(&[("A", 2)]) };
    check!(fetch_result_message(&full, false).as_deref() == Some("Not enough space for b.pdf"));
    // nothing for feedback: as before
    check!(fetch_result_message(&FetchResult::default(), false).is_none());
}

fn bad_feedback_is_moved_not_applied() {
    let j = fb_job("fbbad", true);
    let body = fb_json(9, "spain");
    std::fs::write(j.blobs.join("fb1"), &body).unwrap();
    // not even JSON, and one over the size cap (never downloaded)
    std::fs::write(j.blobs.join("fb2"), b"not json").unwrap();
    set_tree(&[
        (&fb_path("spain"), "fb1", body.len()),
        ("to-kindle/feedback/spain-20261215T111500.feedback.json", "fb2", 8),
        ("to-kindle/feedback/spain-20261215T121500.feedback.json", "fb3", 300_000),
    ]);
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.moved && r.fetched == 0);
    check!(r.feedback.is_empty() && r.feedback_missing == 0);
    check!(queue_list(&feedback_dir(&j.env.send_dir), "spain").is_empty());
    check!(!feedback_dir(&j.env.send_dir).join("pending").exists() || names_in(&feedback_dir(&j.env.send_dir).join("pending")).is_empty());
    let mut got = fetched_load(&j.env.send_dir);
    got.sort();
    check!(got == vec!["fb1".to_string(), "fb2".to_string(), "fb3".to_string()]);
    let post = tree_post(&j);
    check!(post.contains("to-kindle/done/feedback/spain-20261215T101500.feedback.json"));
    check!(post.contains("to-kindle/done/feedback/spain-20261215T111500.feedback.json"));
    check!(post.contains("to-kindle/done/feedback/spain-20261215T121500.feedback.json"));
    check!(!calls(&j).iter().any(|l| l.contains("/git/blobs/fb3")));
    // moved already: the next listing has nothing to fetch or move
    set_tree(&[("to-kindle/done/feedback/spain-20261215T101500.feedback.json", "fb1", 10)]);
    let before = calls(&j).len();
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none() && !calls(&j)[before..].iter().any(|l| l.contains("/git/blobs/") || l.contains("\"PATCH\"")));
}

fn missing_notebook_counts() {
    let j = fb_job("fbmiss", true);
    let body = fb_json(1, "no-such-notebook");
    std::fs::write(j.blobs.join("fb1"), &body).unwrap();
    set_tree(&[(&fb_path("no-such-notebook"), "fb1", body.len())]);
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.moved);
    check!(r.feedback_missing == 1 && r.feedback.is_empty());
    check!(queue_list(&feedback_dir(&j.env.send_dir), "no-such-notebook").is_empty());
    check!(fetched_load(&j.env.send_dir) == vec!["fb1".to_string()]);
    check!(tree_post(&j).contains("to-kindle/done/feedback/no-such-notebook-20261215T101500.feedback.json"));
}

fn empty_feedback_is_bad() {
    let j = fb_job("fbempty", true);
    let body = r#"{"schema":1,"notebook_id":"spain","notebook":"Spain","sent_at":"2026-12-14T10:48:20Z","page_order":[1,2],"title":"t","remarks":[]}"#;
    std::fs::write(j.blobs.join("fb1"), body).unwrap();
    set_tree(&[(&fb_path("spain"), "fb1", body.len())]);
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_none() && r.moved && r.feedback.is_empty() && r.feedback_bad == 1);
    check!(fetched_load(&j.env.send_dir) == vec!["fb1".to_string()]);
    check!(tree_post(&j).contains("to-kindle/done/feedback/spain-20261215T101500.feedback.json"));
}

fn feedback_retry_when_not_queued() {
    let j = fb_job("fbretry", true);
    let body = fb_json(1, "spain");
    std::fs::write(j.blobs.join("fb1"), &body).unwrap();
    set_tree(&[(&fb_path("spain"), "fb1", body.len())]);
    // (pending/ is a plain file: the queue cannot be written here)
    let fdir = feedback_dir(&j.env.send_dir);
    std::fs::create_dir_all(&fdir).unwrap();
    std::fs::write(fdir.join("pending"), b"x").unwrap();
    let r = fetch_run(&j.env, "manual");
    check!(r.feedback.is_empty() && r.feedback_bad == 0 && r.feedback_missing == 0);
    check!(!fetched_load(&j.env.send_dir).contains(&"fb1".to_string()));
    check!(!tree_post(&j).contains("done/feedback"));
    // once the store can be written again, the next check fetches and queues it
    std::fs::remove_file(fdir.join("pending")).unwrap();
    let before = calls(&j).iter().filter(|l| l.contains("/git/blobs/fb1")).count();
    let r = fetch_run(&j.env, "manual");
    check!(calls(&j).iter().filter(|l| l.contains("/git/blobs/fb1")).count() == before + 1);
    check!(r.feedback.len() == 1 && queue_list(&fdir, "spain").len() == 1);
    check!(fetched_load(&j.env.send_dir).contains(&"fb1".to_string()));
}

fn feedback_download_error_leaves_it() {
    let j = fb_job("fberr", true);
    // (no blob file: the fake answers 404 for it)
    set_tree(&[(&fb_path("spain"), "fb404", 300)]);
    let r = fetch_run(&j.env, "manual");
    check!(r.error.is_some() && !r.moved);
    check!(r.feedback.is_empty() && r.feedback_missing == 0);
    check!(fetched_load(&j.env.send_dir).is_empty());
    check!(!calls(&j).iter().any(|l| l.contains("\"PATCH\"")));
}

fn feedback_leftover_is_only_moved() {
    let j = fb_job("fbleft", true);
    let body = fb_json(1, "spain");
    std::fs::write(j.blobs.join("fb1"), &body).unwrap();
    check!(fetched_append(&j.env.send_dir, "x/ok", &fb_path("spain"), "fb1") == 0);
    set_tree(&[(&fb_path("spain"), "fb1", body.len())]);
    let r = fetch_run(&j.env, "manual");
    // moved again, without a download, and not reported as an "already fetched" PDF
    check!(r.error.is_none() && r.moved && r.already == 0 && r.already_name.is_empty());
    check!(r.feedback.is_empty() && r.feedback_missing == 0);
    check!(!calls(&j).iter().any(|l| l.contains("/git/blobs/")));
    check!(tree_post(&j).contains("to-kindle/done/feedback/spain-20261215T101500.feedback.json"));
}

fn feedback_counts_toward_the_cap() {
    let j = fb_job("fbcap", true);
    let mut entries = Vec::new();
    for i in 0..3 {
        std::fs::write(j.blobs.join(format!("s{i}")), PDF_A).unwrap();
        entries.push((format!("to-kindle/p{i}.pdf"), format!("s{i}"), PDF_A.len()));
    }
    for i in 0..4 {
        std::fs::write(j.blobs.join(format!("f{i}")), fb_json(9, "spain")).unwrap();
        entries.push((format!("to-kindle/feedback/spain-2026121{i}T101500.feedback.json"), format!("f{i}"), fb_json(9, "spain").len()));
    }
    let e: Vec<(&str, &str, usize)> = entries.iter().map(|(p, s, n)| (p.as_str(), s.as_str(), *n)).collect();
    set_tree(&e);
    let r = fetch_run(&j.env, "auto");
    check!(r.error.is_none());
    // 3 PDFs and 4 feedback files make 7: an automatic run takes 5 of them
    check!(fetched_load(&j.env.send_dir).len() == FETCH_AUTO_MAX);
    let r = fetch_run(&j.env, "manual");
    check!(fetched_load(&j.env.send_dir).len() == 7 && r.error.is_none());
}

#[test]
fn test_github_fetch() {
    run!(cfg_fetch_key);
    run!(tree_parse);
    run!(tree_pick);
    run!(folder_mapping);
    run!(done_paths);
    run!(fetched_roundtrip);
    run!(move_tree_json);
    run!(scheduling);
    run!(wifi_gate);
    run!(warn_once);
    run!(job_happy_path);
    run!(job_moves_leftovers);
    run!(job_retries_racy_ref);
    run!(job_errors);
    run!(job_skips_missing_blob);
    run!(stale_parts_cleaned);
    run!(space_check);
    run!(auto_runs_are_capped);
    run!(same_blob_twice_downloads_once);
    run!(retry_rereads_the_tree);
    run!(reuploads_and_listing);
    run!(offered_only_with_fetch);
    run!(queue_runs_in_background);
    run!(feedback_is_queued);
    run!(feedback_toasts);
    run!(bad_feedback_is_moved_not_applied);
    run!(missing_notebook_counts);
    run!(feedback_download_error_leaves_it);
    run!(empty_feedback_is_bad);
    run!(feedback_retry_when_not_queued);
    run!(feedback_leftover_is_only_moved);
    run!(feedback_counts_toward_the_cap);
    done();
}

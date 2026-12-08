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
    let (picks, left) = fetch_pick(&blobs, "to-kindle/", &["hhh".to_string()]);
    let paths: Vec<&str> = picks.iter().map(|p| p.blob.path.as_str()).collect();
    check!(paths == vec!["to-kindle/a.pdf", "to-kindle/Readings/B.PDF", "to-kindle/Readings/Week 1/c.pdf"]);
    check!(picks[0].folder.is_empty() && picks[0].name == "a.pdf");
    check!(picks[1].folder == "Readings" && picks[1].name == "B.PDF");
    check!(picks[2].folder == "Readings" && picks[2].name == "c.pdf");
    check!(left.len() == 1 && left[0].path == "to-kindle/seen.pdf");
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
    check!(fetch_due(t, None, true, true, false));
    check!(!fetch_due(t, None, false, true, false));
    check!(!fetch_due(t, None, true, false, false));
    check!(!fetch_due(t, None, true, true, true));
    check!(!fetch_due(t, Some(t - FETCH_INTERVAL_S + 1), true, true, false));
    check!(fetch_due(t, Some(t - FETCH_INTERVAL_S), true, true, false));
    check!(fetch_due(t, Some(t + 3600), true, true, false));
    check!(FETCH_INTERVAL_S == 15 * 60);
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

fn tree_of(entries: &[(&str, &str, usize)]) -> String {
    let items: Vec<String> = entries.iter().map(|(p, s, n)| format!(r#"{{"path":"{p}","mode":"100644","type":"blob","sha":"{s}","size":{n}}}"#)).collect();
    format!(r#"{{"sha":"t0","tree":[{}],"truncated":false}}"#, items.join(","))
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
    check!(c.iter().all(|l| !l.contains("ghp_TESTSECRET") && l.contains("\"cfg_has_auth\": true")));
    let tree_post: Vec<&String> = c.iter().filter(|l| l.contains("\"POST\"") && l.contains("/git/trees")).collect();
    check!(tree_post.len() == 1);
    check!(tree_post[0].contains("to-kindle/done/Readings/b.pdf") && tree_post[0].contains("\\\"sha\\\":null"));
    check!(c.iter().filter(|l| l.contains("\"PATCH\"")).count() == 1);
    check!(c.iter().any(|l| l.contains("/git/trees/t0?recursive=1")));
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
    let r = FetchResult { error: Some(SendError::TokenRejected), fetched: 0, moved: false, repo: "x/ok".into(), no_space: String::new() };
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
    check!(r.error.is_none() && r.fetched == 1 && r.no_space == "b.pdf" && r.moved);
    check!(j.env.import_dir.join("a.pdf").exists() && !j.env.import_dir.join("Readings/b.pdf").exists());
    check!(fetched_load(&j.env.send_dir) == vec!["aaa".to_string()]);
    let tree_post = calls(&j).into_iter().find(|l| l.contains("\"POST\"") && l.contains("/git/trees")).unwrap_or_default();
    check!(tree_post.contains("to-kindle/done/a.pdf") && !tree_post.contains("done/Readings/b.pdf"));
    check!(fetch_result_message(&r, false).as_deref() == Some("Fetched 1 PDF; not enough space for b.pdf"));
    let t = fetch_take_result(&j.env, "auto");
    check!(t.as_ref().map(|t| t.no_space.as_str() == "b.pdf" && t.fetched == 1) == Some(true));
    std::env::set_var("GRIMOIRE_FETCH_FREE_BYTES", "1000");
    let r = fetch_run(&j.env, "manual");
    check!(r.fetched == 0 && r.no_space == "b.pdf");
    check!(fetch_result_message(&r, false).as_deref() == Some("Not enough space for b.pdf"));
    check!(fetch_result_message(&r, true).as_deref() == Some("Not enough space for b.pdf"));
    std::env::remove_var("GRIMOIRE_FETCH_FREE_BYTES");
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
    std::env::remove_var("GRIMOIRE_SEND_CURL");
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
    run!(job_happy_path);
    run!(job_moves_leftovers);
    run!(job_retries_racy_ref);
    run!(job_errors);
    run!(job_skips_missing_blob);
    run!(stale_parts_cleaned);
    run!(space_check);
    run!(offered_only_with_fetch);
    run!(queue_runs_in_background);
    done();
}

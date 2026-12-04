// The fit check's last line (GRIMOIRE_CHECK_FIT=1, docs/SIM.md): `fit: N texts cut short to fit` closes a run
// that cut a text short, and the run ends with status 3, whether its expect checks passed or failed (#365: a run
// whose checks failed ended in display_close before it, so the count was never said). A screen far narrower than
// any Kindle's (700x933) cuts Settings' texts short.
//
//   cargo test --features sim --test test_fit_summary -- --test-threads=1
#![cfg(feature = "sim")]

use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_grimoire-headless");

/// A fresh scratch directory (the Makefile's test rules set GRIMOIRE_TEST_TMP).
fn scratch(name: &str) -> PathBuf {
    let base = std::env::var("GRIMOIRE_TEST_TMP").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let d = base.join(format!("test_fit_summary-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("root")).unwrap();
    d
}

/// Runs `script` on a 700x933 screen with the fit check on: the exit status and stderr.
fn run(name: &str, script: &str) -> (Option<i32>, String) {
    let d = scratch(name);
    let path = d.join("s.qs");
    std::fs::write(&path, script).unwrap();
    let mut c = Command::new(BIN);
    c.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap());
    for (k, _) in std::env::vars() {
        if k.starts_with("GRIMOIRE_") || k == "SIM_TOUCH_SLOTS" || k == "TOUCH_TUNE" || k.starts_with("FAKE_UPDATE_") {
            c.env_remove(k);
        }
    }
    c.env("GRIMOIRE_LANG", "en")
        .env("GRIMOIRE_ROOT", d.join("root"))
        .env("GRIMOIRE_SCRIPT", &path)
        .env("GRIMOIRE_SIM_SIZE", "700x933")
        .env("GRIMOIRE_CHECK_FIT", "1");
    let o = c.output().unwrap();
    let _ = std::fs::remove_dir_all(d);
    (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
}

/// The count the run's last fit line says, with how many `fit[en]:` lines came before it.
fn said(log: &str) -> (Option<i32>, usize) {
    let listed = log.lines().filter(|l| l.starts_with("fit[en]: ")).count();
    let count = log.lines().find_map(|l| {
        let n = l.strip_prefix("fit: ")?.strip_suffix(" cut short to fit")?;
        n.split(' ').next()?.parse().ok()
    });
    (count, listed)
}

#[test]
fn the_count_is_said_whether_the_checks_pass_or_fail() {
    for (name, want, failed) in [("pass", "library", false), ("fail", "editor", true)] {
        let (code, log) = run(name, &format!("wait 200\ntap library settings\nwait 100\nexpect screen is {want}\nquit\n"));
        assert_eq!(code, Some(3), "{name}: {log}");
        let (count, listed) = said(&log);
        assert!(listed > 0, "{name}: {log}");
        assert_eq!(count, Some(listed as i32), "{name}: {log}");
        assert_eq!(log.contains("expect: 1 of 1 checks failed"), failed, "{name}: {log}");
        assert_eq!(log.contains("expect: all 1 checks passed"), !failed, "{name}: {log}");
    }
}

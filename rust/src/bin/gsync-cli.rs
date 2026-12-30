//! Host Drive sync CLI (`gsync-cli`) for seeding from the VM and debugging.
//!
//! Usage:
//!   gsync-cli run <root> <state_dir> <google.ini> [--device kindle|phone|vm] [--only <nb_id>] [--no-big-files] [--today YYYY-MM-DD] [--curl <path>]
//!   gsync-cli seed <root> <state_dir> <google.ini> [--today YYYY-MM-DD] [--curl <path>]
//!
//! Never prints OAuth credentials or access tokens.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use grimoire::gsync_drive::load_creds;
use grimoire::gsync_http::CurlHttp;
use grimoire::gsync_run::{sync_run, RunOpts};

fn today_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}")
}

fn usage() -> ! {
    eprintln!(
        "Usage:\n  gsync-cli run <root> <state_dir> <google.ini> [--device kindle|phone|vm] [--only <nb_id>] [--no-big-files] [--today YYYY-MM-DD] [--curl <path>]\n  gsync-cli seed <root> <state_dir> <google.ini> [--today YYYY-MM-DD] [--curl <path>]"
    );
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        usage();
    }
    let cmd = args[0].as_str();
    let is_seed = match cmd {
        "run" => false,
        "seed" => true,
        _ => usage(),
    };

    let root = PathBuf::from(&args[1]);
    let state_dir = PathBuf::from(&args[2]);
    let creds_path = PathBuf::from(&args[3]);

    let mut device = if is_seed { "kindle" } else { "vm" }.to_string();
    let mut only: Option<String> = None;
    let mut big_files_ok = true;
    let mut today = today_utc();
    let mut curl = "/usr/bin/curl".to_string();

    let mut i = 4usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--device=") {
            if !matches!(val, "kindle" | "phone" | "vm") {
                eprintln!("gsync-cli: invalid --device '{val}' (expected kindle, phone, or vm)");
                usage();
            }
            if !is_seed {
                device = val.to_string();
            }
            i += 1;
        } else if arg == "--device" {
            i += 1;
            if i >= args.len() {
                usage();
            }
            let val = args[i].as_str();
            if !matches!(val, "kindle" | "phone" | "vm") {
                eprintln!("gsync-cli: invalid --device '{val}' (expected kindle, phone, or vm)");
                usage();
            }
            if !is_seed {
                device = val.to_string();
            }
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--only=") {
            if !is_seed {
                only = Some(val.to_string());
            }
            i += 1;
        } else if arg == "--only" {
            i += 1;
            if i >= args.len() {
                usage();
            }
            if !is_seed {
                only = Some(args[i].clone());
            }
            i += 1;
        } else if arg == "--no-big-files" {
            if !is_seed {
                big_files_ok = false;
            }
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--today=") {
            today = val.to_string();
            i += 1;
        } else if arg == "--today" {
            i += 1;
            if i >= args.len() {
                usage();
            }
            today = args[i].clone();
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--curl=") {
            curl = val.to_string();
            i += 1;
        } else if arg == "--curl" {
            i += 1;
            if i >= args.len() {
                usage();
            }
            curl = args[i].clone();
            i += 1;
        } else {
            eprintln!("gsync-cli: unknown argument: {arg}");
            usage();
        }
    }

    let Some(creds) = load_creds(Path::new(&creds_path)) else {
        eprintln!(
            "gsync-cli: cannot load credentials from {}",
            creds_path.display()
        );
        std::process::exit(2);
    };

    let http = CurlHttp {
        curl,
        work_dir: state_dir.join("tmp"),
    };
    let opts = RunOpts {
        root: &root,
        state_dir: &state_dir,
        device: &device,
        busy: &[],
        big_files_ok,
        manual: true,
        only: only.as_deref(),
        today: &today,
        gate: None,
        concurrency: 1,
        progress: None,
        scope: grimoire::gsync_state::load_sync_scope(&state_dir),
    };

    let res = sync_run(&http, creds, &opts);
    println!(
        "uploaded={} downloaded={} merged={} conflicts={} trashed={} skipped_busy={} skipped_changed={} deferred_big={} failed={} needs_update={}",
        res.uploaded,
        res.downloaded,
        res.merged,
        res.conflicts,
        res.trashed,
        res.skipped_busy,
        res.skipped_changed,
        res.deferred_big,
        res.failed_notebooks.len(),
        res.needs_update
    );

    if res.needs_update {
        eprintln!("gsync-cli: remote sync version is newer; update the app to keep syncing");
        std::process::exit(3);
    }
    for (id, err) in &res.failed_notebooks {
        eprintln!("gsync-cli: notebook {id} failed: {err}");
    }
    if let Some(err) = &res.error {
        eprintln!("gsync-cli: sync error: {err}");
    }
    if res.error.is_some() || !res.failed_notebooks.is_empty() {
        std::process::exit(1);
    }
}

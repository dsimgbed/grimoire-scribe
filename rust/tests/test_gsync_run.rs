#[path = "support/fake_drive.rs"]
mod fake_drive;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fake_drive::FakeDrive;
use grimoire::fsview::{fsview_trash_entries, FsEntry, FsKind, TrashKind};
use grimoire::gsync_drive::GoogleCreds;
use grimoire::gsync_page::{raw_parse, RawChunk, RawStroke};
use grimoire::gsync_run::{sync_run, RunOpts, WriteGate, SYNC_VERSION};
use grimoire::gsync_state::{in_scope, scan_local, CategoryPolicy, SyncCategory, SyncScope, SyncState};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "grimoire-gsync-run-test-{}-{}-{n}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn test_creds() -> GoogleCreds {
    GoogleCreds {
        client_id: "cid.apps.googleusercontent.com".to_string(),
        client_secret: "csec-secret".to_string(),
        refresh_token: "rtok-secret".to_string(),
    }
}

fn write_file(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(&p, bytes).expect("write file");
}

fn make_stroke(tool: u8, seed: u32, size_max_mm: f32, pts: &[(f32, f32)]) -> RawStroke {
    let mut b = Vec::with_capacity(64 + pts.len() * 18);
    b.push(tool);
    b.extend_from_slice(&[0u8; 3]); // ext
    b.extend_from_slice(&seed.to_le_bytes());
    let mut params = [0.0f32; 13];
    params[0] = size_max_mm.min(0.5); // size_min_mm
    params[1] = size_max_mm; // size_max_mm
    params[2] = 0.8; // opacity_min
    params[3] = 1.0; // opacity_max
    params[4] = 0.05; // pressure_floor
    params[5] = 1.0; // pressure_ceiling
    params[6] = 1.0; // pressure_gamma
    params[7] = 0.0; // tilt_min_deg
    params[8] = 60.0; // tilt_max_deg
    params[9] = 0.0; // tilt_size
    params[10] = 0.0; // tilt_opacity
    params[11] = 0.0; // grain
    params[12] = 0.2; // smoothing
    for p in params {
        b.extend_from_slice(&p.to_le_bytes());
    }
    b.extend_from_slice(&(pts.len() as u32).to_le_bytes());
    for (i, &(x, y)) in pts.iter().enumerate() {
        b.extend_from_slice(&x.to_le_bytes());
        b.extend_from_slice(&y.to_le_bytes());
        b.extend_from_slice(&32768u16.to_le_bytes());
        b.extend_from_slice(&0i16.to_le_bytes());
        b.extend_from_slice(&0i16.to_le_bytes());
        b.extend_from_slice(&((i as u32) * 10).to_le_bytes());
    }
    RawStroke { bytes: b }
}

fn build_page(strokes: &[RawStroke]) -> Vec<u8> {
    build_page_with_chunks(strokes, &[])
}

fn build_page_with_chunks(strokes: &[RawStroke], chunks: &[RawChunk]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"QPG1");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // paper
    out.extend_from_slice(&1860u32.to_le_bytes());
    out.extend_from_slice(&2480u32.to_le_bytes());
    out.extend_from_slice(&(strokes.len() as u32).to_le_bytes());
    for s in strokes {
        out.extend_from_slice(&s.bytes);
    }
    for c in chunks {
        out.extend_from_slice(&c.tag);
        out.extend_from_slice(&(c.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&c.data);
    }
    out
}

fn stroke_hashes(page_bytes: &[u8]) -> Vec<u64> {
    raw_parse(page_bytes)
        .expect("valid QPG1")
        .strokes
        .iter()
        .map(RawStroke::hash)
        .collect()
}

fn nb_ini(name: &str, pages: &str, next_page_id: u32) -> Vec<u8> {
    format!(
        "name={name}\nfolder=\npaper=2\ncreated=1700000000\nmodified=1700000001\nlast_page=0\nnext_page_id={next_page_id}\npages={pages}\npage_w=1860\npage_h=2480\n"
    )
    .into_bytes()
}

fn default_opts<'a>(root: &'a Path, state_dir: &'a Path, device: &'a str) -> RunOpts<'a> {
    RunOpts {
        root,
        state_dir,
        device,
        busy: &[],
        big_files_ok: true,
        manual: false,
        only: None,
        today: "2026-12-26",
        gate: None,
        concurrency: 1,
        progress: None,
        scope: SyncScope::notebooks_only(),
    }
}

#[test]
fn first_run_uploads_everything() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("first_a");
    let state_a = TempDir::new("first_sa");

    let s1 = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 200.0)]);
    let p1 = build_page(&[s1]);
    let ini = nb_ini("Notes", "1", 2);

    write_file(root_a.path(), "folders.ini", b"Work\n");
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &ini);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &p1);
    // Out-of-scope files must never be uploaded.
    write_file(root_a.path(), "settings.ini", b"wifi=1\n");
    write_file(root_a.path(), "notebooks/nb1/thumb.pgm", b"P5\n1 1\n255\n\x00");

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);
    assert!(!res.needs_update);
    assert_eq!(res.uploaded, 3);
    assert_eq!(res.downloaded, 0);
    assert_eq!(res.merged, 0);
    assert_eq!(res.conflicts, 0);

    assert_eq!(drive.file("sync.ini").as_deref(), Some(format!("sync_version={SYNC_VERSION}\n").as_bytes()));
    assert_eq!(drive.file("folders.ini").as_deref(), Some(&b"Work\n"[..]));
    assert_eq!(drive.file("notebooks/nb1/notebook.ini").as_deref(), Some(ini.as_slice()));
    assert_eq!(drive.file("notebooks/nb1/p1.qpg").as_deref(), Some(p1.as_slice()));
    assert_eq!(drive.file("settings.ini"), None);
    assert_eq!(drive.file("notebooks/nb1/thumb.pgm"), None);

    // State was persisted with page base for p1.qpg.
    let st = SyncState::load(state_a.path());
    assert_eq!(st.device, "kindle");
    assert!(!st.folder_id.is_empty());
    assert!(st.files.contains_key("folders.ini"));
    assert!(st.files.contains_key("notebooks/nb1/notebook.ini"));
    assert!(st.files["notebooks/nb1/p1.qpg"].page.is_some());

    // Second run with no changes does nothing.
    let res2 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res2.error, None);
    assert_eq!(res2.uploaded, 0);
    assert_eq!(res2.downloaded, 0);
}

#[test]
fn second_device_downloads_everything() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("dl_a");
    let state_a = TempDir::new("dl_sa");
    let root_b = TempDir::new("dl_b");
    let state_b = TempDir::new("dl_sb");

    let s1 = make_stroke(0, 10, 1.0, &[(50.0, 50.0), (150.0, 150.0)]);
    let p1 = build_page(&[s1]);
    let ini = nb_ini("Journal", "1", 2);

    write_file(root_a.path(), "folders.ini", b"Daily\n");
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &ini);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &p1);
    write_file(root_a.path(), "notebooks/nb1/bg/1.png", b"fake-png-bytes");

    let ra = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra.error, None);
    assert_eq!(ra.uploaded, 4);

    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.downloaded, 4);
    assert_eq!(rb.uploaded, 0);

    assert_eq!(fs::read(root_b.path().join("folders.ini")).unwrap(), b"Daily\n");
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap(), ini);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/bg/1.png")).unwrap(), b"fake-png-bytes");

    let stb = SyncState::load(state_b.path());
    assert!(stb.files["notebooks/nb1/p1.qpg"].page.is_some());
}

#[test]
fn offline_edits_on_both_merge() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("merge_a");
    let state_a = TempDir::new("merge_sa");
    let root_b = TempDir::new("merge_b");
    let state_b = TempDir::new("merge_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 150.0)]);
    let s_a = make_stroke(0, 2, 1.0, &[(300.0, 300.0), (400.0, 400.0)]);
    let s_b = make_stroke(0, 3, 1.0, &[(600.0, 600.0), (700.0, 700.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Sketch", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Offline: A adds s_a, B adds s_b.
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_a.clone()]));
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_b.clone()]));

    let ra1 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra1.error, None);
    assert_eq!(ra1.uploaded, 1);

    let rb1 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb1.error, None);
    assert_eq!(rb1.merged, 1);
    assert_eq!(rb1.conflicts, 0);

    let ra2 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra2.error, None);
    assert_eq!(ra2.downloaded, 1);

    let bytes_a = fs::read(root_a.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let bytes_b = fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap();
    assert_eq!(bytes_a, bytes_b);

    let hashes: BTreeSet<u64> = stroke_hashes(&bytes_a).into_iter().collect();
    assert_eq!(hashes.len(), 3);
    assert!(hashes.contains(&s_base.hash()));
    assert!(hashes.contains(&s_a.hash()));
    assert!(hashes.contains(&s_b.hash()));
}

#[test]
fn conflict_copy_page_inserted() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("conf_a");
    let state_a = TempDir::new("conf_sa");
    let root_b = TempDir::new("conf_b");
    let state_b = TempDir::new("conf_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    // A adds ink in (300..400, 300), B adds an erase stroke (tool 3) overlapping (300..400, 300).
    let s_a_ink = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_b_erase = make_stroke(3, 3, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Draft", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    let page_a = build_page(&[s_base.clone(), s_a_ink.clone()]);
    let page_b = build_page(&[s_base.clone(), s_b_erase.clone()]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &page_a);
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &page_b);

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.conflicts, 1);

    // Sync A so both devices converge.
    let ra2 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra2.error, None);

    // Both devices must have identical p1 (remote/A), p2 (B's conflict copy), notebook.ini, nav.ini.
    let a_p1 = fs::read(root_a.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let b_p1 = fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let a_p2 = fs::read(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap();
    let b_p2 = fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap();
    assert_eq!(a_p1, page_a);
    assert_eq!(b_p1, page_a);
    assert_eq!(a_p2, page_b);
    assert_eq!(b_p2, page_b);

    let a_ini = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let b_ini = fs::read_to_string(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap();
    assert_eq!(a_ini, b_ini);
    assert!(a_ini.lines().any(|l| l == "pages=1,2"), "ini:\n{a_ini}");
    assert!(a_ini.lines().any(|l| l == "next_page_id=3"), "ini:\n{a_ini}");

    let a_nav = fs::read_to_string(root_a.path().join("notebooks/nb1/nav.ini")).unwrap();
    let b_nav = fs::read_to_string(root_b.path().join("notebooks/nb1/nav.ini")).unwrap();
    assert_eq!(a_nav, b_nav);
    assert!(
        a_nav.lines().any(|l| l == "name.2=Conflict copy \u{2013} phone"),
        "nav.ini:\n{a_nav}"
    );
}

#[test]
fn page_added_on_both_gets_renumbered() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("renum_a");
    let state_a = TempDir::new("renum_sa");
    let root_b = TempDir::new("renum_b");
    let state_b = TempDir::new("renum_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s_a2 = make_stroke(0, 2, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_b2 = make_stroke(0, 3, 1.0, &[(500.0, 500.0), (600.0, 500.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Book", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Offline: both A and B add page id 2 (clashing!).
    let p2_a = build_page(&[s_a2]);
    let p2_b = build_page(&[s_b2]);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Book", "1,2", 3));
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &p2_a);
    write_file(root_a.path(), "notebooks/nb1/nav.ini", b"name.2=From Kindle\n");

    write_file(root_b.path(), "notebooks/nb1/notebook.ini", &nb_ini("Book", "1,2", 3));
    write_file(root_b.path(), "notebooks/nb1/p2.qpg", &p2_b);
    write_file(root_b.path(), "notebooks/nb1/nav.ini", b"name.2=From Phone\n");
    write_file(root_b.path(), "notebooks/nb1/links.ini", b"link.2=99,p1\n");

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.conflicts, 0);

    // Sync A to pull B's renumbered page.
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    let a_ini = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let b_ini = fs::read_to_string(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap();
    assert_eq!(a_ini, b_ini);
    assert!(a_ini.lines().any(|l| l == "pages=1,3,2"), "ini:\n{a_ini}");
    assert!(a_ini.lines().any(|l| l == "next_page_id=4"), "ini:\n{a_ini}");

    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2_a);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2_a);
    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p3.qpg")).unwrap(), p2_b);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p3.qpg")).unwrap(), p2_b);

    let nav = fs::read_to_string(root_b.path().join("notebooks/nb1/nav.ini")).unwrap();
    assert!(nav.contains("name.2=From Kindle"), "nav:\n{nav}");
    assert!(nav.contains("name.3=From Phone"), "nav:\n{nav}");

    let links = fs::read_to_string(root_b.path().join("notebooks/nb1/links.ini")).unwrap();
    assert!(links.contains("link.3=99,p1"), "links:\n{links}");
}

#[test]
fn notebook_deleted_on_a_goes_to_trash_on_b() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("del_a");
    let state_a = TempDir::new("del_sa");
    let root_b = TempDir::new("del_b");
    let state_b = TempDir::new("del_sb");

    let s1 = make_stroke(0, 7, 1.0, &[(10.0, 20.0), (30.0, 40.0)]);
    let p1 = build_page(&[s1]);
    write_file(root_a.path(), "notebooks/20261130-143839-5e57/notebook.ini", &nb_ini("Old", "1", 2));
    write_file(root_a.path(), "notebooks/20261130-143839-5e57/p1.qpg", &p1);

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);
    assert!(root_b.path().join("notebooks/20261130-143839-5e57/p1.qpg").exists());

    // Delete notebook on A.
    fs::remove_dir_all(root_a.path().join("notebooks/20261130-143839-5e57")).unwrap();

    let ra = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra.error, None);
    assert!(ra.trashed >= 1);

    // Drive has it under trash/<today>/..., NOT under notebooks/...
    assert_eq!(drive.file("notebooks/20261130-143839-5e57/p1.qpg"), None);
    assert_eq!(
        drive.file("trash/2026-12-26/notebooks/20261130-143839-5e57/p1.qpg").as_deref(),
        Some(p1.as_slice())
    );

    // Sync B -> B moves it to root_b/trash/ (never unlinks!).
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    assert!(rb.trashed >= 1);
    assert!(!root_b.path().join("notebooks/20261130-143839-5e57").exists());

    // Verify B's root/trash/ holds a valid Grimoire notebook trash entry recognized by fsview.
    let trash_dir = root_b.path().join("trash");
    let entries: Vec<FsEntry> = fs::read_dir(&trash_dir)
        .expect("trash dir exists")
        .map(|e| {
            let e = e.unwrap();
            FsEntry {
                name: e.file_name().as_encoded_bytes().to_vec(),
                kind: if e.file_type().unwrap().is_dir() { FsKind::Dir } else { FsKind::File },
                stat: None,
            }
        })
        .collect();
    let parsed = fsview_trash_entries(&entries);
    assert_eq!(parsed.len(), 1, "expected 1 trash entry, got {parsed:?}");
    assert_eq!(parsed[0].kind, TrashKind::Notebook);
    assert_eq!(parsed[0].id, "20261130-143839-5e57");

    let trashed_dir_name = String::from_utf8(parsed[0].name.clone()).unwrap();
    assert_eq!(
        fs::read(trash_dir.join(&trashed_dir_name).join("p1.qpg")).unwrap(),
        p1
    );
}

#[test]
fn busy_notebook_is_skipped() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("busy_a");
    let state_a = TempDir::new("busy_sa");
    let root_b = TempDir::new("busy_b");
    let state_b = TempDir::new("busy_sb");

    let p1_orig = build_page(&[make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]);
    let p1_new = build_page(&[make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)])]);
    let p2_orig = build_page(&[make_stroke(0, 3, 1.0, &[(50.0, 50.0), (60.0, 60.0)])]);

    write_file(root_a.path(), "notebooks/nb_busy/notebook.ini", &nb_ini("Busy", "1", 2));
    write_file(root_a.path(), "notebooks/nb_busy/p1.qpg", &p1_orig);
    write_file(root_a.path(), "notebooks/nb_free/notebook.ini", &nb_ini("Free", "1", 2));
    write_file(root_a.path(), "notebooks/nb_free/p1.qpg", &p2_orig);

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Remote updates both notebooks (via A).
    write_file(root_a.path(), "notebooks/nb_busy/p1.qpg", &p1_new);
    let p2_new = build_page(&[make_stroke(0, 4, 1.0, &[(70.0, 70.0), (80.0, 80.0)])]);
    write_file(root_a.path(), "notebooks/nb_free/p1.qpg", &p2_new);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // B has nb_busy open in editor!
    let busy = vec!["nb_busy".to_string()];
    let mut opts_b = default_opts(root_b.path(), state_b.path(), "phone");
    opts_b.busy = &busy;
    let rb = sync_run(&drive, test_creds(), &opts_b);
    assert_eq!(rb.error, None);
    assert_eq!(rb.skipped_busy, 1);
    assert_eq!(rb.downloaded, 1);

    // nb_busy untouched; nb_free updated.
    assert_eq!(fs::read(root_b.path().join("notebooks/nb_busy/p1.qpg")).unwrap(), p1_orig);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb_free/p1.qpg")).unwrap(), p2_new);

    // Next run with nb_busy closed syncs nb_busy.
    let rb2 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb2.error, None);
    assert_eq!(rb2.skipped_busy, 0);
    assert_eq!(rb2.downloaded, 1);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb_busy/p1.qpg")).unwrap(), p1_new);
}

#[test]
fn interrupted_run_resumes_cleanly() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("intr_a");
    let state_a = TempDir::new("intr_sa");

    for i in 1..=3 {
        let nb = format!("nb{i}");
        write_file(root_a.path(), &format!("notebooks/{nb}/notebook.ini"), &nb_ini(&nb, "1", 2));
        let p = build_page(&[make_stroke(0, i as u32, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]);
        write_file(root_a.path(), &format!("notebooks/{nb}/p1.qpg"), &p);
    }

    // Fail mid-run AFTER committing one of the uploads (simulates response lost / Wi-Fi drop).
    // Call sequence: 1=token, 2=find root, 3=create root, 4=read_small sync.ini list,
    // 5=write_small sync.ini, 6=list_tree, 7+=mkdirs/uploads/stats.
    drive.fail_call_after_commit(10, 500);

    let r1 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(r1.failed_notebooks.len(), 1, "expected injected error on run 1");

    // Resume on run 2.
    let r2 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(r2.error, None);

    // Every file exists exactly once on Drive (no duplicates!) and state is complete.
    let st = SyncState::load(state_a.path());
    let local = scan_local(root_a.path()).unwrap().files;
    assert_eq!(st.files.len(), local.len());
    for (rel, sig) in &local {
        assert_eq!(drive.files_at(rel).len(), 1, "duplicate on Drive for {rel}");
        assert_eq!(st.files[rel].md5, sig.md5);
    }

    // Third run is a complete no-op.
    let r3 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(r3.error, None);
    assert_eq!(r3.uploaded, 0);
    assert_eq!(r3.downloaded, 0);
}

#[test]
fn racing_upload_is_remerged() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("race_a");
    let state_a = TempDir::new("race_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 150.0)]);
    let s_local = make_stroke(0, 2, 1.0, &[(300.0, 300.0), (400.0, 400.0)]);
    let s_racer = make_stroke(0, 3, 1.0, &[(600.0, 600.0), (700.0, 700.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Race", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Local edits p1.qpg, and another device races right after our upload before our stat.
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_local.clone()]));
    let racer_page = build_page(&[s_base.clone(), s_racer.clone()]);
    drive.race_after_next_upload("notebooks/nb1/p1.qpg", racer_page);

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.conflicts, 0);

    let local_final = fs::read(root_a.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let drive_final = drive.file("notebooks/nb1/p1.qpg").unwrap();
    assert_eq!(local_final, drive_final);

    let hashes: BTreeSet<u64> = stroke_hashes(&local_final).into_iter().collect();
    assert_eq!(hashes.len(), 3);
    assert!(hashes.contains(&s_base.hash()));
    assert!(hashes.contains(&s_local.hash()));
    assert!(hashes.contains(&s_racer.hash()));
}

#[test]
fn newer_sync_version_refuses_writes() {
    let drive = FakeDrive::new();
    drive.put_file("sync.ini", b"sync_version=2\n");

    let root_a = TempDir::new("ver_a");
    let state_a = TempDir::new("ver_sa");
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("New", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert!(res.needs_update);
    assert_eq!(res.error, None);
    assert_eq!(res.uploaded, 0);
    assert_eq!(res.downloaded, 0);

    // Must not have performed ANY write to Drive (only token POST + GET queries/reads).
    let reqs = drive.recorded_requests();
    for r in &reqs {
        if r.url != "https://oauth2.googleapis.com/token" {
            assert_eq!(r.method, "GET", "unexpected non-GET call: {} {}", r.method, r.url);
        }
    }
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), None);
}

#[test]
fn big_files_deferred_unless_allowed_or_opened() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("big_a");
    let state_a = TempDir::new("big_sa");
    let root_b = TempDir::new("big_b");
    let state_b = TempDir::new("big_sb");

    let big_bytes = vec![0xABu8; 5 * 1024 * 1024 + 1024]; // 5 MiB + 1 KiB
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("BigPDF", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_a.path(), "notebooks/nb1/bg/1.png", &big_bytes);
    write_file(root_a.path(), "notebooks/nb2/notebook.ini", &nb_ini("Small", "1", 2));
    write_file(root_a.path(), "notebooks/nb2/p1.qpg", &build_page(&[]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Phone sync with big_files_ok = false defers bg/1.png, downloads small files.
    let mut opts_b = default_opts(root_b.path(), state_b.path(), "phone");
    opts_b.big_files_ok = false;
    let rb1 = sync_run(&drive, test_creds(), &opts_b);
    assert_eq!(rb1.error, None);
    assert_eq!(rb1.deferred_big, 1);
    assert_eq!(rb1.downloaded, 4);
    assert!(!root_b.path().join("notebooks/nb1/bg/1.png").exists());
    assert!(!SyncState::load(state_b.path()).files.contains_key("notebooks/nb1/bg/1.png"));

    // Opening nb1 (`only = Some("nb1")`) forces big_files_ok = true for nb1!
    let mut opts_only = default_opts(root_b.path(), state_b.path(), "phone");
    opts_only.big_files_ok = false;
    opts_only.only = Some("nb1");
    let rb2 = sync_run(&drive, test_creds(), &opts_only);
    assert_eq!(rb2.error, None);
    assert_eq!(rb2.deferred_big, 0);
    assert_eq!(rb2.downloaded, 1);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/bg/1.png")).unwrap(), big_bytes);
    assert!(SyncState::load(state_b.path()).files.contains_key("notebooks/nb1/bg/1.png"));
}

#[test]
fn zotero_files_kindle_owned() {
    let drive = FakeDrive::new();
    let root_k = TempDir::new("zot_k");
    let state_k = TempDir::new("zot_sk");
    let root_p = TempDir::new("zot_p");
    let state_p = TempDir::new("zot_sp");

    write_file(root_k.path(), "notebooks/nb1/notebook.ini", &nb_ini("Paper", "1", 2));
    write_file(root_k.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_k.path(), "notebooks/nb1/zotero_source.json", br#"{"v":1}"#);

    // Kindle uploads zotero_source.json.
    let rk1 = sync_run(&drive, test_creds(), &default_opts(root_k.path(), state_k.path(), "kindle"));
    assert_eq!(rk1.error, None);
    assert_eq!(drive.file("notebooks/nb1/zotero_source.json").as_deref(), Some(&br#"{"v":1}"#[..]));

    // Phone downloads it.
    let rp1 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp1.error, None);
    assert_eq!(fs::read(root_p.path().join("notebooks/nb1/zotero_source.json")).unwrap(), br#"{"v":1}"#);

    // Phone creates a new zotero_extra.json and modifies zotero_source.json.
    write_file(root_p.path(), "notebooks/nb1/zotero_extra.json", br#"{"phone":true}"#);
    write_file(root_p.path(), "notebooks/nb1/zotero_source.json", br#"{"v":"phone"}"#);

    // Phone syncs: must NOT upload zotero_extra.json or zotero_source.json!
    let rp2 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp2.error, None);
    assert_eq!(drive.file("notebooks/nb1/zotero_extra.json"), None);
    assert_eq!(drive.file("notebooks/nb1/zotero_source.json").as_deref(), Some(&br#"{"v":1}"#[..]));

    // Now Kindle updates zotero_source.json -> clash with phone's local edit!
    write_file(root_k.path(), "notebooks/nb1/zotero_source.json", br#"{"v":2}"#);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_k.path(), state_k.path(), "kindle")).error, None);

    // Phone syncs -> remote (Kindle) wins on clash, no conflict copy, no upload.
    let rp3 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp3.error, None);
    assert_eq!(rp3.conflicts, 0);
    assert_eq!(fs::read(root_p.path().join("notebooks/nb1/zotero_source.json")).unwrap(), br#"{"v":2}"#);
    assert_eq!(drive.file("notebooks/nb1/zotero_source.json").as_deref(), Some(&br#"{"v":2}"#[..]));
}

#[test]
fn drive_trash_pruned_after_30_days() {
    let drive = FakeDrive::new();
    drive.put_file("trash/2026-11-20/notebooks/old/p1.qpg", b"old"); // 36 days old
    drive.put_file("trash/2026-11-26/notebooks/edge/p1.qpg", b"edge"); // exactly 30 days old (kept)
    drive.put_file("trash/2026-12-20/notebooks/new/p1.qpg", b"new"); // 6 days old (kept)
    for day in ["2026-11-20", "2026-11-26", "2026-12-20"] {
        drive.set_created_time(&format!("trash/{day}"), &format!("{day}T00:00:00Z"));
    }
    drive.set_server_time("2026-12-26T00:00:00Z");

    let root_a = TempDir::new("prune_a");
    let state_a = TempDir::new("prune_sa");

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);

    assert!(!drive.folder_exists("trash/2026-11-20"));
    assert!(drive.folder_exists("trash/2026-11-26"));
    assert!(drive.folder_exists("trash/2026-12-20"));
}

#[test]
fn non_list_non_page_conflict_keeps_local_copy_out_of_scope() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("binconf_a");
    let state_a = TempDir::new("binconf_sa");
    let root_b = TempDir::new("binconf_b");
    let state_b = TempDir::new("binconf_sb");

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Book", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_a.path(), "notebooks/nb1/source.ini", b"book=base\n");

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    write_file(root_a.path(), "notebooks/nb1/source.ini", b"book=kindle\n");
    write_file(root_b.path(), "notebooks/nb1/source.ini", b"book=phone\n");

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.conflicts, 1);

    // Remote wins on source.ini, local copy kept beside it as source.ini.conflict-phone-...
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/source.ini")).unwrap(), b"book=kindle\n");
    let conflict_files: Vec<String> = fs::read_dir(root_b.path().join("notebooks/nb1"))
        .unwrap()
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            name.starts_with("source.ini.conflict-phone-").then_some(name)
        })
        .collect();
    assert_eq!(conflict_files.len(), 1, "expected conflict file beside source.ini");
    assert!(!in_scope(&format!("notebooks/nb1/{}", conflict_files[0])));
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb1").join(&conflict_files[0])).unwrap(),
        b"book=phone\n"
    );

    // Subsequent sync does NOT upload the conflict file.
    let rb2 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb2.error, None);
    assert_eq!(rb2.uploaded, 0);
    assert_eq!(drive.file(&format!("notebooks/nb1/{}", conflict_files[0])), None);
}

#[test]
fn duplicate_drive_files_moved_to_trash() {
    let drive = FakeDrive::new();
    let old_id = drive.put_duplicate("notebooks/nb1/notebook.ini", &nb_ini("Old", "1", 2), "2026-12-25T10:00:00Z");
    let new_id = drive.put_duplicate("notebooks/nb1/notebook.ini", &nb_ini("New", "1", 2), "2026-12-26T10:00:00Z");
    drive.put_file("notebooks/nb1/p1.qpg", &build_page(&[]));

    let root_a = TempDir::new("dup_a");
    let state_a = TempDir::new("dup_sa");

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);

    assert_eq!(drive.files_at("notebooks/nb1/notebook.ini"), vec![new_id]);
    assert_eq!(drive.is_google_trashed(&old_id), Some(false));
    assert!(drive.file("trash/2026-12-26/notebooks/nb1/notebook.ini").is_some());
    assert_eq!(
        fs::read(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap(),
        nb_ini("New", "1", 2)
    );
}

#[test]
fn racing_upload_falls_back_to_conflict_copy_after_two_rounds() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("race2_a");
    let state_a = TempDir::new("race2_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 150.0)]);
    let s_local = make_stroke(0, 2, 1.0, &[(300.0, 300.0), (400.0, 400.0)]);
    let s_r1 = make_stroke(0, 3, 1.0, &[(500.0, 500.0), (550.0, 550.0)]);
    let s_r2 = make_stroke(0, 4, 1.0, &[(600.0, 600.0), (650.0, 650.0)]);
    let s_r3 = make_stroke(0, 5, 1.0, &[(700.0, 700.0), (750.0, 750.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Hot", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // 3 consecutive races exceed max 2 re-merge rounds -> falls back to conflict copy!
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_local.clone()]));
    drive.race_after_next_upload("notebooks/nb1/p1.qpg", build_page(&[s_base.clone(), s_r1]));
    drive.race_after_next_upload("notebooks/nb1/p1.qpg", build_page(&[s_base.clone(), s_r2]));
    let final_racer = build_page(&[s_base.clone(), s_r3.clone()]);
    drive.race_after_next_upload("notebooks/nb1/p1.qpg", final_racer.clone());

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.conflicts, 1);

    // p1 = latest remote (final_racer), p2 = conflict copy containing s_local!
    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p1.qpg")).unwrap(), final_racer);
    let p2 = fs::read(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap();
    assert!(stroke_hashes(&p2).contains(&s_local.hash()));
    let nav = fs::read_to_string(root_a.path().join("notebooks/nb1/nav.ini")).unwrap();
    assert!(nav.contains("name.2=Conflict copy \u{2013} kindle"), "nav:\n{nav}");
}

#[test]
fn corrupt_notebook_ini_skips_notebook_and_keeps_local() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("badini_a");
    let state_a = TempDir::new("badini_sa");
    let root_b = TempDir::new("badini_b");
    let state_b = TempDir::new("badini_sb");

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Good", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Remote has a notebook.ini missing `pages=`, local modified its notebook.ini too.
    drive.put_file("notebooks/nb1/notebook.ini", b"name=Corrupt\n");
    let local_ini = nb_ini("LocalEdit", "1", 2);
    write_file(root_b.path(), "notebooks/nb1/notebook.ini", &local_ini);

    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.conflicts, 1);
    // Local notebook.ini must be preserved untouched.
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap(), local_ini);
}

#[test]
fn remote_changed_between_list_and_upload_is_merged() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("c1_list_a");
    let state_a = TempDir::new("c1_list_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 150.0)]);
    let s_local = make_stroke(0, 2, 1.0, &[(300.0, 300.0), (400.0, 400.0)]);
    let s_remote = make_stroke(0, 3, 1.0, &[(600.0, 600.0), (700.0, 700.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("PreStat", "1,2,3", 4));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &build_page(&[]));
    write_file(root_a.path(), "notebooks/nb1/p3.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(
        sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error,
        None
    );

    // Local edits p3.qpg; Drive mutates p3.qpg AFTER list_tree returns, BEFORE our upload!
    write_file(
        root_a.path(),
        "notebooks/nb1/p3.qpg",
        &build_page(&[s_base.clone(), s_local.clone()]),
    );
    drive.mutate_after_next_list(
        "notebooks/nb1/p3.qpg",
        build_page(&[s_base.clone(), s_remote.clone()]),
    );

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.conflicts, 0);

    let local_final = fs::read(root_a.path().join("notebooks/nb1/p3.qpg")).unwrap();
    let drive_final = drive.file("notebooks/nb1/p3.qpg").unwrap();
    assert_eq!(local_final, drive_final);

    let hashes: BTreeSet<u64> = stroke_hashes(&local_final).into_iter().collect();
    assert_eq!(hashes.len(), 3, "expected base + local + remote strokes");
    assert!(hashes.contains(&s_base.hash()));
    assert!(hashes.contains(&s_local.hash()));
    assert!(hashes.contains(&s_remote.hash()));
}

#[test]
fn drive_id_changed_same_path_merges_not_downloads() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("c1_id_a");
    let state_a = TempDir::new("c1_id_sa");

    let s_local = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 200.0)]);
    let s_other = make_stroke(0, 2, 1.0, &[(500.0, 500.0), (600.0, 600.0)]);

    write_file(root_a.path(), "folders.ini", b"LocalFolder\n");
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("IdSwap", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_local.clone()]));
    assert_eq!(
        sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error,
        None
    );

    // A different Drive file (new drive_id) now holds p1.qpg and folders.ini, while local is
    // unchanged relative to its old base! Must merge (no lost strokes / lines), NOT blindly download.
    drive.replace_file_with_new_id("notebooks/nb1/p1.qpg", &build_page(&[s_other.clone()]));
    drive.replace_file_with_new_id("folders.ini", b"OtherFolder\n");

    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);

    // folders.ini must have been merged (both lines present), not overwritten.
    let folders = fs::read_to_string(root_a.path().join("folders.ini")).unwrap();
    assert!(folders.contains("LocalFolder"), "folders.ini lost LocalFolder:\n{folders}");
    assert!(folders.contains("OtherFolder"), "folders.ini lost OtherFolder:\n{folders}");

    // p1.qpg local strokes (s_local) must NOT be lost — must survive either merged or in conflict copy!
    let mut all_strokes = BTreeSet::new();
    for entry in fs::read_dir(root_a.path().join("notebooks/nb1")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) == Some("qpg") {
            let bytes = fs::read(&path).unwrap();
            all_strokes.extend(stroke_hashes(&bytes));
        }
    }
    assert!(all_strokes.contains(&s_local.hash()), "s_local was lost on drive_id change!");
    assert!(all_strokes.contains(&s_other.hash()), "s_other was lost on drive_id change!");
}

#[test]
fn conflict_copy_survives_failure_after_creation() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("i1_conf_a");
    let state_a = TempDir::new("i1_conf_sa");
    let root_b = TempDir::new("i1_conf_b");
    let state_b = TempDir::new("i1_conf_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_a_ink = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_b_erase = make_stroke(3, 3, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Draft", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    let page_a = build_page(&[s_base.clone(), s_a_ink.clone()]);
    let page_b = build_page(&[s_base.clone(), s_b_erase.clone()]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &page_a);
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &page_b);

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Fail the very next Drive call immediately after the conflict copy p2.qpg is uploaded!
    drive.fail_next_call_after_upload("notebooks/nb1/p2.qpg", 500);

    let rb1 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb1.failed_notebooks.len(), 1, "expected injected error right after conflict copy creation");

    // Even after the mid-conflict failure, state must not have recorded the failed p2.qpg/notebook.ini/nav.ini.
    let st_mid = SyncState::load(state_b.path());
    assert!(
        !st_mid.files.contains_key("notebooks/nb1/p2.qpg"),
        "failed p2.qpg stat must not advance state"
    );

    // Rerun B, then sync A -> conflict copy p2 MUST be listed in pages= on BOTH devices!
    let rb2 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb2.error, None);

    let ra2 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra2.error, None);

    let ini_a = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let ini_b = fs::read_to_string(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap();
    assert!(ini_a.contains("pages=1,2"), "device A missing conflict copy in pages=:\n{ini_a}");
    assert!(ini_b.contains("pages=1,2"), "device B missing conflict copy in pages=:\n{ini_b}");
    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap(), page_b);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(), page_b);
    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p1.qpg")).unwrap(), page_a);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(), page_a);

    let nav_a = fs::read_to_string(root_a.path().join("notebooks/nb1/nav.ini")).unwrap();
    assert!(nav_a.contains("name.2=Conflict copy \u{2013} phone"), "nav_a:\n{nav_a}");
}

#[test]
fn page_edited_here_deleted_there_survives() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("i2_pg_a");
    let state_a = TempDir::new("i2_pg_sa");
    let root_b = TempDir::new("i2_pg_b");
    let state_b = TempDir::new("i2_pg_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 150.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(200.0, 200.0), (250.0, 250.0)]);
    let s3 = make_stroke(0, 3, 1.0, &[(300.0, 300.0), (350.0, 350.0)]);
    let s_edit_b = make_stroke(0, 4, 1.0, &[(400.0, 400.0), (450.0, 450.0)]);
    let s_edit_a = make_stroke(0, 5, 1.0, &[(500.0, 500.0), (550.0, 550.0)]);

    // Set up nb1 (direction 1) and nb2 (direction 2), both synced to A and B.
    for nb in ["nb1", "nb2"] {
        write_file(root_a.path(), &format!("notebooks/{nb}/notebook.ini"), &nb_ini(nb, "1,2,3", 4));
        write_file(root_a.path(), &format!("notebooks/{nb}/p1.qpg"), &build_page(&[s1.clone()]));
        write_file(root_a.path(), &format!("notebooks/{nb}/p2.qpg"), &build_page(&[s2.clone()]));
        write_file(root_a.path(), &format!("notebooks/{nb}/p3.qpg"), &build_page(&[s3.clone()]));
    }
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Direction 1 (nb1): A deletes p2 (file + pages=1,3), B edits p2 locally without touching notebook.ini.
    fs::remove_file(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap();
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("nb1", "1,3", 4));
    let p2_edited_b = build_page(&[s2.clone(), s_edit_b.clone()]);
    write_file(root_b.path(), "notebooks/nb1/p2.qpg", &p2_edited_b);

    // Direction 2 (nb2): A edits p2 without touching notebook.ini, B deletes p2 locally (file + pages=1,3).
    let p2_edited_a = build_page(&[s2.clone(), s_edit_a.clone()]);
    write_file(root_a.path(), "notebooks/nb2/p2.qpg", &p2_edited_a);
    fs::remove_file(root_b.path().join("notebooks/nb2/p2.qpg")).unwrap();
    write_file(root_b.path(), "notebooks/nb2/notebook.ini", &nb_ini("nb2", "1,3", 4));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Direction 1 assertions: nb1 p2 survived with s_edit_b AND stayed in pages=1,2,3 on both devices!
    let nb1_ini_a = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let nb1_ini_b = fs::read_to_string(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap();
    assert!(nb1_ini_a.contains("pages=1,2,3"), "nb1 A lost p2 in pages=:\n{nb1_ini_a}");
    assert!(nb1_ini_b.contains("pages=1,2,3"), "nb1 B lost p2 in pages=:\n{nb1_ini_b}");
    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2_edited_b);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2_edited_b);

    // Direction 2 assertions: nb2 p2 survived with s_edit_a AND stayed in pages=1,2,3 on both devices!
    let nb2_ini_a = fs::read_to_string(root_a.path().join("notebooks/nb2/notebook.ini")).unwrap();
    let nb2_ini_b = fs::read_to_string(root_b.path().join("notebooks/nb2/notebook.ini")).unwrap();
    assert!(nb2_ini_a.contains("pages=1,2,3"), "nb2 A lost p2 in pages=:\n{nb2_ini_a}");
    assert!(nb2_ini_b.contains("pages=1,2,3"), "nb2 B lost p2 in pages=:\n{nb2_ini_b}");
    assert_eq!(fs::read(root_a.path().join("notebooks/nb2/p2.qpg")).unwrap(), p2_edited_a);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb2/p2.qpg")).unwrap(), p2_edited_a);
}

#[test]
fn notebook_deleted_there_with_page_edited_here_revived() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("i2_nb_a");
    let state_a = TempDir::new("i2_nb_sa");
    let root_b = TempDir::new("i2_nb_b");
    let state_b = TempDir::new("i2_nb_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 150.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(200.0, 200.0), (250.0, 250.0)]);
    let s_edit_b = make_stroke(0, 3, 1.0, &[(300.0, 300.0), (350.0, 350.0)]);
    let s_edit_a = make_stroke(0, 4, 1.0, &[(400.0, 400.0), (450.0, 450.0)]);

    for nb in ["nb1", "nb2"] {
        write_file(root_a.path(), &format!("notebooks/{nb}/notebook.ini"), &nb_ini(nb, "1,2", 3));
        write_file(root_a.path(), &format!("notebooks/{nb}/p1.qpg"), &build_page(&[s1.clone()]));
        write_file(root_a.path(), &format!("notebooks/{nb}/p2.qpg"), &build_page(&[s2.clone()]));
        write_file(root_a.path(), &format!("notebooks/{nb}/nav.ini"), b"name.1=Intro\n");
    }
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Case 1 (nb1): A deletes whole notebook nb1; B edits p2 locally (notebook.ini, p1, nav untouched).
    fs::remove_dir_all(root_a.path().join("notebooks/nb1")).unwrap();
    let p2_edited_b = build_page(&[s2.clone(), s_edit_b.clone()]);
    write_file(root_b.path(), "notebooks/nb1/p2.qpg", &p2_edited_b);

    // Case 2 (nb2): A edits p2 remotely; B deletes whole notebook nb2 locally.
    let p2_edited_a = build_page(&[s2.clone(), s_edit_a.clone()]);
    write_file(root_a.path(), "notebooks/nb2/p2.qpg", &p2_edited_a);
    fs::remove_dir_all(root_b.path().join("notebooks/nb2")).unwrap();

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // nb1 must be completely revived on both devices and on Drive (including notebook.ini, p1, p2, nav.ini).
    for root in [root_a.path(), root_b.path()] {
        assert!(root.join("notebooks/nb1/notebook.ini").exists(), "nb1 notebook.ini missing");
        assert_eq!(fs::read(root.join("notebooks/nb1/p1.qpg")).unwrap(), build_page(&[s1.clone()]));
        assert_eq!(fs::read(root.join("notebooks/nb1/p2.qpg")).unwrap(), p2_edited_b);
        assert_eq!(fs::read(root.join("notebooks/nb1/nav.ini")).unwrap(), b"name.1=Intro\n");
    }
    assert!(drive.file("notebooks/nb1/notebook.ini").is_some());
    assert!(drive.file("notebooks/nb1/p1.qpg").is_some());
    assert_eq!(drive.file("notebooks/nb1/p2.qpg").as_deref(), Some(p2_edited_b.as_slice()));

    // nb2 must also be completely revived on both devices and on Drive!
    for root in [root_a.path(), root_b.path()] {
        assert!(root.join("notebooks/nb2/notebook.ini").exists(), "nb2 notebook.ini missing");
        assert_eq!(fs::read(root.join("notebooks/nb2/p1.qpg")).unwrap(), build_page(&[s1.clone()]));
        assert_eq!(fs::read(root.join("notebooks/nb2/p2.qpg")).unwrap(), p2_edited_a);
        assert_eq!(fs::read(root.join("notebooks/nb2/nav.ini")).unwrap(), b"name.1=Intro\n");
    }
}


#[test]
fn trash_record_from_uses_real_root() {
    struct EnvGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            if let Some(ref v) = self.prev {
                std::env::set_var(self.key, v);
            } else {
                std::env::remove_var(self.key);
            }
        }
    }

    let drive = FakeDrive::new();
    let root_a = TempDir::new("trash_from_a");
    let state_a = TempDir::new("trash_from_sa");

    // Nested root under GRIMOIRE_STORAGE, mirroring `/mnt/us/grimoire-bridge/grimoire`.
    let storage = TempDir::new("trash_from_storage");
    let nested_root = storage.path().join("grimoire-bridge").join("grimoire");
    fs::create_dir_all(&nested_root).unwrap();
    let state_b = TempDir::new("trash_from_sb");

    let _guard = EnvGuard {
        key: "GRIMOIRE_STORAGE",
        prev: std::env::var_os("GRIMOIRE_STORAGE"),
    };
    std::env::set_var("GRIMOIRE_STORAGE", storage.path());

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)]);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("TrashTest", "1,2", 3));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone()]));
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &build_page(&[s2.clone()]));
    write_file(root_a.path(), "notebooks/nb1/nav.ini", b"name.1=Cover\n");

    let r1 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(r1.error, None);
    let r2 = sync_run(&drive, test_creds(), &default_opts(&nested_root, state_b.path(), "phone"));
    assert_eq!(r2.error, None);

    // Delete p2.qpg and nav.ini on Device A, then sync A -> B.
    fs::remove_file(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap();
    fs::remove_file(root_a.path().join("notebooks/nb1/nav.ini")).unwrap();
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("TrashTest", "1", 3));
    let r3 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(r3.error, None);
    let r4 = sync_run(&drive, test_creds(), &default_opts(&nested_root, state_b.path(), "phone"));
    assert_eq!(r4.error, None);

    let trash_dir = nested_root.join("trash");
    let entries: Vec<String> = fs::read_dir(&trash_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();

    // Page uses exact store_delete_page shape: `<nb_id>-p<pid>-<time>`.
    let page_entry = entries
        .iter()
        .find(|n| n.starts_with("nb1-p2-") && n["nb1-p2-".len()..].chars().all(|c| c.is_ascii_digit()))
        .expect("expected nb1-p2-<time> page trash entry");
    assert_eq!(fs::read(trash_dir.join(page_entry)).unwrap(), build_page(&[s2]));

    // Non-page file uses `files-<stamp>-<hex>/` with `.grimoire-trash` whose `from=` is
    // relative to GRIMOIRE_STORAGE: `grimoire-bridge/grimoire/notebooks/nb1/nav.ini`.
    let file_wrapper = entries
        .iter()
        .find(|n| n.starts_with("files-"))
        .expect("expected files-<stamp>-<hex> wrapper dir");
    let rec_text = fs::read_to_string(trash_dir.join(file_wrapper).join(".grimoire-trash")).unwrap();
    assert!(
        rec_text.contains("from=grimoire-bridge/grimoire/notebooks/nb1/nav.ini\n"),
        "expected full storage-relative from= path, got:\n{rec_text}"
    );
    let storage_view = grimoire::fsview::FsStorage::open(
        storage.path().to_str().unwrap(),
        nested_root.to_str().unwrap(),
    )
    .expect("FsStorage::open");
    let parsed = storage_view
        .trash_record(file_wrapper.as_bytes())
        .expect("FsStorage::trash_record must parse .grimoire-trash");
    assert_eq!(
        parsed.from.as_bytes(),
        b"grimoire-bridge/grimoire/notebooks/nb1/nav.ini"
    );

    // Fallback: root NOT under GRIMOIRE_STORAGE writes path relative to root's parent.
    let outside = TempDir::new("trash_from_outside");
    let custom_root = outside.path().join("my-custom-grimoire");
    fs::create_dir_all(&custom_root).unwrap();
    let state_c = TempDir::new("trash_from_sc");
    write_file(root_a.path(), "notebooks/nb1/nav.ini", b"name.1=Cover2\n");
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(&custom_root, state_c.path(), "phone")).error, None);
    fs::remove_file(root_a.path().join("notebooks/nb1/nav.ini")).unwrap();
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(&custom_root, state_c.path(), "phone")).error, None);

    let out_trash = custom_root.join("trash");
    let out_wrapper = fs::read_dir(&out_trash)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("files-"))
        .expect("expected files- wrapper in outside root");
    let out_rec = fs::read_to_string(out_trash.join(&out_wrapper).join(".grimoire-trash")).unwrap();
    assert!(
        out_rec.contains("from=my-custom-grimoire/notebooks/nb1/nav.ini\n"),
        "expected parent-relative fallback from=, got:\n{out_rec}"
    );
}


#[test]
fn kindle_zotero_file_wins_after_max_race_rounds() {
    let drive = FakeDrive::new();
    let root_k = TempDir::new("zot_race_k");
    let state_k = TempDir::new("zot_race_sk");

    write_file(root_k.path(), "notebooks/nb1/notebook.ini", &nb_ini("Paper", "1", 2));
    write_file(root_k.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_k.path(), "notebooks/nb1/zotero_source.json", br#"{"v":1}"#);

    let r1 = sync_run(&drive, test_creds(), &default_opts(root_k.path(), state_k.path(), "kindle"));
    assert_eq!(r1.error, None);

    // Kindle edits zotero_source.json, and Drive races on every upload across all MAX_RACE_ROUNDS (0, 1, 2).
    let kindle_bytes = br#"{"v":"kindle-final"}"#.to_vec();
    write_file(root_k.path(), "notebooks/nb1/zotero_source.json", &kindle_bytes);
    drive.race_after_next_upload("notebooks/nb1/zotero_source.json", br#"{"v":"racer-0"}"#.to_vec());
    drive.race_after_next_upload("notebooks/nb1/zotero_source.json", br#"{"v":"racer-1"}"#.to_vec());
    drive.race_after_next_upload("notebooks/nb1/zotero_source.json", br#"{"v":"racer-2"}"#.to_vec());

    let r2 = sync_run(&drive, test_creds(), &default_opts(root_k.path(), state_k.path(), "kindle"));
    assert_eq!(r2.error, None);
    assert_eq!(r2.conflicts, 0, "Kindle zotero_* should win without conflict copy");
    assert_eq!(
        fs::read(root_k.path().join("notebooks/nb1/zotero_source.json")).unwrap(),
        kindle_bytes,
        "Kindle local zotero_* must not be overwritten by remote"
    );
    assert_eq!(
        drive.file("notebooks/nb1/zotero_source.json").as_deref(),
        Some(kindle_bytes.as_slice()),
        "Kindle zotero_* must win on Drive after MAX_RACE_ROUNDS"
    );
    let has_conflict = fs::read_dir(root_k.path().join("notebooks/nb1"))
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_string_lossy().contains(".conflict-"));
    assert!(!has_conflict, "no conflict copy should be created for Kindle zotero_*");
}

#[test]
fn non_kindle_zotero_upload_and_trash_remote_record_state_noop() {
    let drive = FakeDrive::new();
    let root_k = TempDir::new("zot_m2_k");
    let state_k = TempDir::new("zot_m2_sk");
    let root_p = TempDir::new("zot_m2_p");
    let state_p = TempDir::new("zot_m2_sp");

    write_file(root_k.path(), "notebooks/nb1/notebook.ini", &nb_ini("Paper", "1", 2));
    write_file(root_k.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_k.path(), "notebooks/nb1/zotero_source.json", br#"{"v":1}"#);

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_k.path(), state_k.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone")).error, None);

    // Case A: local-only zotero_* on phone -> Upload becomes no-op recording base = local md5.
    let local_only = br#"{"phone_only":true}"#;
    write_file(root_p.path(), "notebooks/nb1/zotero_local.json", local_only);
    let rp1 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp1.error, None);
    assert_eq!(rp1.uploaded, 0);
    assert_eq!(drive.file("notebooks/nb1/zotero_local.json"), None);
    let st1 = SyncState::load(state_p.path());
    let local_md5 = grimoire::md5::md5_hex(&{
        let mut h = grimoire::md5::Md5::new();
        h.update(local_only);
        h.finish()
    });
    assert_eq!(
        st1.files.get("notebooks/nb1/zotero_local.json").map(|b| b.md5.as_str()),
        Some(local_md5.as_str()),
        "non-kindle Upload no-op must record base = local md5"
    );
    // Second run must be a pure no-op (not re-attempting Upload or trashing local-only file).
    let rp1b = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp1b.error, None);
    assert_eq!((rp1b.uploaded, rp1b.downloaded, rp1b.trashed), (0, 0, 0));
    assert!(root_p.path().join("notebooks/nb1/zotero_local.json").exists());

    // Case B: phone edits Kindle-owned zotero_source.json -> Upload becomes no-op recording base = local md5.
    let phone_edit = br#"{"v":"phone"}"#;
    write_file(root_p.path(), "notebooks/nb1/zotero_source.json", phone_edit);
    let rp2 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp2.error, None);
    assert_eq!(rp2.uploaded, 0);
    assert_eq!(drive.file("notebooks/nb1/zotero_source.json").as_deref(), Some(&br#"{"v":1}"#[..]));
    let st2 = SyncState::load(state_p.path());
    let edit_md5 = grimoire::md5::md5_hex(&{
        let mut h = grimoire::md5::Md5::new();
        h.update(phone_edit);
        h.finish()
    });
    assert_eq!(
        st2.files.get("notebooks/nb1/zotero_source.json").map(|b| b.md5.as_str()),
        Some(edit_md5.as_str()),
        "non-kindle Upload no-op on existing zotero_* must record base = local md5"
    );
    // Next run downloads Kindle's authoritative copy once, then converges to Noop.
    let rp3 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp3.error, None);
    assert_eq!(rp3.downloaded, 1);
    assert_eq!(fs::read(root_p.path().join("notebooks/nb1/zotero_source.json")).unwrap(), br#"{"v":1}"#);
    let rp4 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!((rp4.uploaded, rp4.downloaded, rp4.trashed), (0, 0, 0));

    // Case C: phone deletes Kindle-owned zotero_source.json -> TrashRemote becomes no-op that clears/updates state so it doesn't repeat every run.
    fs::remove_file(root_p.path().join("notebooks/nb1/zotero_source.json")).unwrap();
    let rp5 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp5.error, None);
    assert_eq!(rp5.trashed, 0);
    assert_eq!(drive.file("notebooks/nb1/zotero_source.json").as_deref(), Some(&br#"{"v":1}"#[..]));
    let st5 = SyncState::load(state_p.path());
    assert!(
        !st5.files.contains_key("notebooks/nb1/zotero_source.json"),
        "non-kindle TrashRemote no-op must update state so TrashRemote does not repeat every run"
    );
    let rp6 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!(rp6.error, None);
    assert_eq!(rp6.downloaded, 1);
    let rp7 = sync_run(&drive, test_creds(), &default_opts(root_p.path(), state_p.path(), "phone"));
    assert_eq!((rp7.uploaded, rp7.downloaded, rp7.trashed), (0, 0, 0));
}

#[test]
fn run_start_sweeps_stale_local_gsync_tmp_files() {
    let drive = FakeDrive::new();
    let root = TempDir::new("sweep_tmp_r");
    let state = TempDir::new("sweep_tmp_s");

    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Sweep", "1", 2));
    write_file(root.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root.path(), "notebooks/nb1/.p1.qpg.gsync.9999.1.tmp", b"stale");
    write_file(root.path(), "notebooks/nb1/.keep", b"not gsync");
    write_file(root.path(), "notebooks/nb_busy/notebook.ini", &nb_ini("Busy", "1", 2));
    write_file(root.path(), "notebooks/nb_busy/.p1.qpg.gsync.9999.2.tmp", b"busy stale");
    write_file(root.path(), ".folders.ini.gsync.9999.3.tmp", b"root stale");

    let busy = vec!["nb_busy".to_string()];
    let mut opts = default_opts(root.path(), state.path(), "kindle");
    opts.busy = &busy;
    let res = sync_run(&drive, test_creds(), &opts);
    assert_eq!(res.error, None);

    assert!(
        !root.path().join("notebooks/nb1/.p1.qpg.gsync.9999.1.tmp").exists(),
        "stale notebook gsync tmp file must be swept"
    );
    assert!(
        !root.path().join(".folders.ini.gsync.9999.3.tmp").exists(),
        "stale root gsync tmp file must be swept"
    );
    assert!(
        root.path().join("notebooks/nb1/.keep").exists(),
        "unrelated dotfile must not be swept"
    );
    assert!(
        root.path().join("notebooks/nb_busy/.p1.qpg.gsync.9999.2.tmp").exists(),
        "busy notebook must not be touched by sweep"
    );
}

#[test]
fn download_records_md5_of_actual_downloaded_bytes() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("dl_md5_a");
    let state_a = TempDir::new("dl_md5_sa");
    let root_b = TempDir::new("dl_md5_b");
    let state_b = TempDir::new("dl_md5_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)]);
    let p1_v1 = build_page(&[s1.clone()]);
    let p1_v2 = build_page(&[s1, s2]);
    let nav_v1 = b"name.1=V1\n";
    let nav_v2 = b"name.1=V2\n";

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("DlMd5", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &p1_v1);
    write_file(root_a.path(), "notebooks/nb1/nav.ini", nav_v1);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Mutate Drive right after list_tree so listing md5 is v1 while downloaded bytes are v2.
    drive.mutate_after_next_list("notebooks/nb1/p1.qpg", p1_v2.clone());
    drive.mutate_after_next_list("notebooks/nb1/nav.ini", nav_v2.to_vec());

    let rb1 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb1.error, None);

    let md5_hex_of = |bytes: &[u8]| {
        let mut h = grimoire::md5::Md5::new();
        h.update(bytes);
        grimoire::md5::md5_hex(&h.finish())
    };
    let st = SyncState::load(state_b.path());
    assert_eq!(
        st.files.get("notebooks/nb1/p1.qpg").map(|b| b.md5.as_str()),
        Some(md5_hex_of(&p1_v2).as_str()),
        "p1.qpg state md5 must match actually downloaded bytes, not listing md5"
    );
    assert_eq!(
        st.files.get("notebooks/nb1/nav.ini").map(|b| b.md5.as_str()),
        Some(md5_hex_of(nav_v2).as_str()),
        "nav.ini state md5 must match actually downloaded bytes, not listing md5"
    );

    // Next sync on B must be pure Noop (not falsely seeing local != base!).
    let rb2 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb2.error, None);
    assert_eq!((rb2.uploaded, rb2.downloaded, rb2.merged, rb2.conflicts), (0, 0, 0, 0));
}

#[test]
fn page_trashed_after_listing_edit_survives() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("o1_trash_a");
    let state_a = TempDir::new("o1_trash_sa");
    let root_b = TempDir::new("o1_trash_b");
    let state_b = TempDir::new("o1_trash_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 100.0)]);
    let s_edit_p4 = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_edit_p3 = make_stroke(0, 3, 1.5, &[(500.0, 500.0), (600.0, 500.0)]);
    let base_page = build_page(&[s_base.clone()]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("O1", "1,2,3,4", 5));
    for pid in 1..=4 {
        write_file(root_a.path(), &format!("notebooks/nb1/p{pid}.qpg"), &base_page);
    }

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    let old_p4_id = drive.files_at("notebooks/nb1/p4.qpg")[0].clone();
    let old_p3_id = drive.files_at("notebooks/nb1/p3.qpg")[0].clone();

    // Device A edits p4 (moved to Drive trash/<day>/ after list_tree) and p3 (Google trashed=true after list_tree).
    let edited_p4 = build_page(&[s_base.clone(), s_edit_p4.clone()]);
    let edited_p3 = build_page(&[s_base.clone(), s_edit_p3.clone()]);
    write_file(root_a.path(), "notebooks/nb1/p4.qpg", &edited_p4);
    write_file(root_a.path(), "notebooks/nb1/p3.qpg", &edited_p3);

    drive.move_to_trash_after_next_list("notebooks/nb1/p4.qpg", "2026-12-26");
    drive.google_trash_after_next_list("notebooks/nb1/p3.qpg");

    let ra = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra.error, None);

    // Live p4.qpg on Drive must be a NEW file holding the edited bytes; trashed old id must stay untouched.
    let live_p4_ids = drive.files_at("notebooks/nb1/p4.qpg");
    assert_eq!(live_p4_ids.len(), 1, "expected a live p4.qpg on Drive");
    assert_ne!(live_p4_ids[0], old_p4_id, "must upload as new file, not overwrite trashed id");
    let drive_p4 = drive.file("notebooks/nb1/p4.qpg").expect("live p4 bytes");
    assert!(stroke_hashes(&drive_p4).contains(&s_edit_p4.hash()));
    assert_eq!(
        drive.file("trash/2026-12-26/notebooks/nb1/p4.qpg").as_deref(),
        Some(base_page.as_slice()),
        "trashed old p4 must not be overwritten with new edit"
    );

    // Live p3.qpg (Google-trashed after listing) must also be uploaded as a new live file.
    let live_p3_ids = drive.files_at("notebooks/nb1/p3.qpg");
    assert_eq!(live_p3_ids.len(), 1, "expected a live p3.qpg on Drive");
    assert_ne!(live_p3_ids[0], old_p3_id);
    assert!(stroke_hashes(&drive.file("notebooks/nb1/p3.qpg").unwrap()).contains(&s_edit_p3.hash()));

    // State on A must record the new Drive ids.
    let st_a = SyncState::load(state_a.path());
    assert_eq!(st_a.files.get("notebooks/nb1/p4.qpg").map(|e| e.drive_id.as_str()), Some(live_p4_ids[0].as_str()));
    assert_eq!(st_a.files.get("notebooks/nb1/p3.qpg").map(|e| e.drive_id.as_str()), Some(live_p3_ids[0].as_str()));

    // Sync Device B -> both devices have edited p4 and p3, and both notebook.ini include 4 in pages=.
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);

    let b_p4 = fs::read(root_b.path().join("notebooks/nb1/p4.qpg")).unwrap();
    let b_p3 = fs::read(root_b.path().join("notebooks/nb1/p3.qpg")).unwrap();
    assert!(stroke_hashes(&b_p4).contains(&s_edit_p4.hash()));
    assert!(stroke_hashes(&b_p3).contains(&s_edit_p3.hash()));

    // Sync A once more so both devices converge if C1 drive_id mismatch added conflict copies on B.
    let ra2 = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra2.error, None);

    let parse_pages = |ini: &str| -> Vec<u32> {
        ini.lines()
            .find_map(|l| l.strip_prefix("pages="))
            .unwrap_or("")
            .split(',')
            .filter_map(|s| s.trim().parse::<u32>().ok())
            .collect()
    };
    let ini_a = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let ini_b = fs::read_to_string(root_b.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let pages_a = parse_pages(&ini_a);
    let pages_b = parse_pages(&ini_b);
    assert!(pages_a.contains(&4) && pages_a.contains(&3), "ini_a missing p3/p4:\n{ini_a}");
    assert!(pages_b.contains(&4) && pages_b.contains(&3), "ini_b missing p3/p4:\n{ini_b}");
    assert_eq!(pages_a, pages_b, "devices did not converge on pages=");
}

#[test]
fn duplicate_same_path_pages_are_merged_not_trashed() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("o2_dup_a");
    let state_a = TempDir::new("o2_dup_sa");
    let root_b = TempDir::new("o2_dup_b");
    let state_b = TempDir::new("o2_dup_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 100.0)]);
    let s_dup = make_stroke(0, 2, 1.5, &[(200.0, 200.0), (260.0, 200.0)]);
    let s_chosen = make_stroke(0, 3, 1.5, &[(400.0, 400.0), (460.0, 400.0)]);
    let s_ink = make_stroke(0, 4, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_erase = make_stroke(3, 5, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);

    // nb1: two mergeable p5.qpg on Drive + duplicate notebook.ini + duplicate nav.ini + duplicate bg/bg.pdf
    drive.put_duplicate(
        "notebooks/nb1/notebook.ini",
        &nb_ini("OldName", "1,2,3,4,5,7", 8),
        "2026-12-25T10:00:00Z",
    );
    drive.put_duplicate(
        "notebooks/nb1/notebook.ini",
        &nb_ini("NewName", "1,2,3,4,5", 6),
        "2026-12-26T10:00:00Z",
    );
    for pid in [1u32, 2, 3, 4, 7] {
        drive.put_file(&format!("notebooks/nb1/p{pid}.qpg"), &build_page(&[s_base.clone()]));
    }
    let dup_p5_id = drive.put_duplicate(
        "notebooks/nb1/p5.qpg",
        &build_page(&[s_base.clone(), s_dup.clone()]),
        "2026-12-25T10:00:00Z",
    );
    let chosen_p5_id = drive.put_duplicate(
        "notebooks/nb1/p5.qpg",
        &build_page(&[s_base.clone(), s_chosen.clone()]),
        "2026-12-26T10:00:00Z",
    );
    drive.put_duplicate(
        "notebooks/nb1/nav.ini",
        b"name.1=FromDup\nname.2=DupOnly\n",
        "2026-12-25T10:00:00Z",
    );
    drive.put_duplicate(
        "notebooks/nb1/nav.ini",
        b"name.1=FromChosen\nname.3=ChosenOnly\n",
        "2026-12-26T10:00:00Z",
    );
    drive.put_duplicate(
        "notebooks/nb1/bg/bg.pdf",
        b"%PDF-dup-bytes",
        "2026-12-25T10:00:00Z",
    );
    drive.put_duplicate(
        "notebooks/nb1/bg/bg.pdf",
        b"%PDF-chosen-bytes",
        "2026-12-26T10:00:00Z",
    );

    // nb2: two CONFLICTING p5.qpg on Drive (overlapping ink + erase) AND an orphan p9.qpg on Drive
    // with notebook.ini next_page_id=8 -> conflict copy pid must be > 9 (i.e. >= 10)!
    drive.put_file("notebooks/nb2/notebook.ini", &nb_ini("ConflictDup", "1,5", 8));
    drive.put_file("notebooks/nb2/p1.qpg", &build_page(&[s_base.clone()]));
    drive.put_file("notebooks/nb2/p9.qpg", &build_page(&[s_base.clone()]));
    let nb2_dup_p5 = drive.put_duplicate(
        "notebooks/nb2/p5.qpg",
        &build_page(&[s_ink.clone()]),
        "2026-12-25T10:00:00Z",
    );
    let nb2_chosen_p5 = drive.put_duplicate(
        "notebooks/nb2/p5.qpg",
        &build_page(&[s_erase.clone()]),
        "2026-12-26T10:00:00Z",
    );

    let ra = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(ra.error, None);

    // nb1: single live p5.qpg on Drive (chosen id) holding BOTH s_dup and s_chosen; older dup in Drive trash.
    assert_eq!(drive.files_at("notebooks/nb1/p5.qpg"), vec![chosen_p5_id]);
    assert_eq!(drive.is_google_trashed(&dup_p5_id), Some(false));
    assert!(drive.file("trash/2026-12-26/notebooks/nb1/p5.qpg").is_some());

    let drive_p5 = drive.file("notebooks/nb1/p5.qpg").expect("live nb1 p5");
    let local_p5 = fs::read(root_a.path().join("notebooks/nb1/p5.qpg")).expect("local nb1 p5");
    for bytes in [&drive_p5, &local_p5] {
        let hashes = stroke_hashes(bytes);
        assert!(hashes.contains(&s_base.hash()), "missing s_base");
        assert!(hashes.contains(&s_dup.hash()), "missing s_dup (lost into Drive trash!)");
        assert!(hashes.contains(&s_chosen.hash()), "missing s_chosen");
    }

    // nb1 notebook.ini merged: keeps NewName (chosen scalar) AND preserves page 7 from dup!
    let nb1_ini = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    assert!(nb1_ini.lines().any(|l| l == "name=NewName"), "nb1_ini:\n{nb1_ini}");
    let nb1_pages: Vec<u32> = nb1_ini
        .lines()
        .find_map(|l| l.strip_prefix("pages="))
        .unwrap_or("")
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    assert!(nb1_pages.contains(&5) && nb1_pages.contains(&7), "nb1_ini lost page 7:\n{nb1_ini}");

    // nb1 nav.ini merged: keeps both DupOnly and ChosenOnly (and FromChosen on key clash).
    let nb1_nav = fs::read_to_string(root_a.path().join("notebooks/nb1/nav.ini")).unwrap();
    assert!(nb1_nav.contains("name.2=DupOnly"), "nav lost DupOnly:\n{nb1_nav}");
    assert!(nb1_nav.contains("name.3=ChosenOnly"), "nav lost ChosenOnly:\n{nb1_nav}");

    // nb1 bg/bg.pdf: chosen kept live; dup saved locally as .conflict-kindle-*!
    assert_eq!(drive.files_at("notebooks/nb1/bg/bg.pdf").len(), 1);
    assert_eq!(
        fs::read(root_a.path().join("notebooks/nb1/bg/bg.pdf")).unwrap(),
        b"%PDF-chosen-bytes"
    );
    let bg_conflicts: Vec<_> = fs::read_dir(root_a.path().join("notebooks/nb1/bg"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("bg.pdf.conflict-kindle-"))
        .collect();
    assert_eq!(bg_conflicts.len(), 1, "expected local conflict copy for duplicate bg/bg.pdf");
    assert_eq!(fs::read(bg_conflicts[0].path()).unwrap(), b"%PDF-dup-bytes");

    // nb2: conflicting duplicate p5.qpg -> single live p5.qpg + conflict copy page (pid >= 10, above p9 & next_page_id=8).
    assert_eq!(drive.files_at("notebooks/nb2/p5.qpg"), vec![nb2_chosen_p5]);
    assert_eq!(drive.is_google_trashed(&nb2_dup_p5), Some(false));
    assert!(drive.file("trash/2026-12-26/notebooks/nb2/p5.qpg").is_some());

    let nb2_ini = fs::read_to_string(root_a.path().join("notebooks/nb2/notebook.ini")).unwrap();
    let nb2_pages: Vec<u32> = nb2_ini
        .lines()
        .find_map(|l| l.strip_prefix("pages="))
        .unwrap_or("")
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let conflict_pids: Vec<u32> = nb2_pages.iter().copied().filter(|&p| p != 1 && p != 5).collect();
    assert_eq!(conflict_pids.len(), 1, "expected 1 conflict copy pid in nb2 pages=:\n{nb2_ini}");
    let cpid = conflict_pids[0];
    assert!(cpid > 9, "conflict copy pid {cpid} must exceed Drive listing pid 9 and next_page_id=8");

    let nb2_p5 = fs::read(root_a.path().join("notebooks/nb2/p5.qpg")).unwrap();
    let nb2_cp = fs::read(root_a.path().join(format!("notebooks/nb2/p{cpid}.qpg"))).unwrap();
    assert!(stroke_hashes(&nb2_p5).contains(&s_erase.hash()));
    assert!(stroke_hashes(&nb2_cp).contains(&s_ink.hash()));
    let nb2_nav = fs::read_to_string(root_a.path().join("notebooks/nb2/nav.ini")).unwrap();
    assert!(
        nb2_nav.contains(&format!("name.{cpid}=Conflict copy \u{2013} kindle")),
        "nb2_nav missing conflict entry:\n{nb2_nav}"
    );

    // Second device syncs and gets both sets of strokes for nb1 and both p5 + conflict copy for nb2!
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(rb.error, None);
    let b_nb1_p5 = fs::read(root_b.path().join("notebooks/nb1/p5.qpg")).unwrap();
    assert!(stroke_hashes(&b_nb1_p5).contains(&s_dup.hash()));
    assert!(stroke_hashes(&b_nb1_p5).contains(&s_chosen.hash()));
    let b_nb2_cp = fs::read(root_b.path().join(format!("notebooks/nb2/p{cpid}.qpg"))).unwrap();
    assert!(stroke_hashes(&b_nb2_cp).contains(&s_ink.hash()));
}


#[test]
fn conflict_copy_floor_does_not_refresh_expected_ini_md5() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("n1_a");
    let state_a = TempDir::new("n1_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 100.0)]);
    let s_ink = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_erase = make_stroke(3, 3, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);

    // Baseline synced notebooks: nb1 (merged notebook.ini -> cached) and nb2 (noop notebook.ini -> uncached).
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Base1", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    write_file(root_a.path(), "notebooks/nb2/notebook.ini", &nb_ini("Base2", "1", 2));
    write_file(root_a.path(), "notebooks/nb2/p1.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(
        sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error,
        None
    );

    // nb1: both sides edit notebook.ini (Action::Merge) AND p1.qpg has an erase-overlap conflict.
    // Right after our merge input for nb1/notebook.ini is downloaded, another device adds page 9!
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Local1", "1", 2));
    write_file(
        root_a.path(),
        "notebooks/nb1/p1.qpg",
        &build_page(&[s_base.clone(), s_ink.clone()]),
    );
    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("Remote1", "1,2", 3));
    drive.put_file("notebooks/nb1/p2.qpg", &build_page(&[s_base.clone()]));
    drive.put_file(
        "notebooks/nb1/p1.qpg",
        &build_page(&[s_base.clone(), s_erase.clone()]),
    );
    drive.mutate_after_next_download(
        "notebooks/nb1/notebook.ini",
        nb_ini("Remote1", "1,2,9", 10),
    );

    // nb2: notebook.ini is unchanged at list_tree (Action::Noop -> remote_ini_cache is None),
    // while p1.qpg has an erase-overlap conflict. After list_tree, another device adds page 9!
    write_file(
        root_a.path(),
        "notebooks/nb2/p1.qpg",
        &build_page(&[s_base.clone(), s_ink.clone()]),
    );
    drive.put_file(
        "notebooks/nb2/p1.qpg",
        &build_page(&[s_base.clone(), s_erase.clone()]),
    );
    drive.mutate_after_next_list("notebooks/nb2/notebook.ini", nb_ini("Base2", "1,9", 10));

    let res = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(res.error, None);

    let parse_pages = |ini: &str| -> Vec<u32> {
        ini.lines()
            .find_map(|l| l.strip_prefix("pages="))
            .unwrap_or("")
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect()
    };

    // nb1: Drive and local notebook.ini MUST keep page 9 AND page 2 AND the conflict copy pid!
    let nb1_drive = String::from_utf8(drive.file("notebooks/nb1/notebook.ini").unwrap()).unwrap();
    let nb1_local = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    let nb1_dp = parse_pages(&nb1_drive);
    let nb1_lp = parse_pages(&nb1_local);
    assert!(
        nb1_dp.contains(&9) && nb1_dp.contains(&2) && nb1_dp.len() >= 4,
        "nb1 Drive notebook.ini lost concurrent page 9 or conflict copy:\n{nb1_drive}"
    );
    assert_eq!(nb1_dp, nb1_lp, "nb1 local/remote notebook.ini diverged");

    // nb2: Drive and local notebook.ini MUST keep page 9 AND the conflict copy pid!
    let nb2_drive = String::from_utf8(drive.file("notebooks/nb2/notebook.ini").unwrap()).unwrap();
    let nb2_local = fs::read_to_string(root_a.path().join("notebooks/nb2/notebook.ini")).unwrap();
    let nb2_dp = parse_pages(&nb2_drive);
    let nb2_lp = parse_pages(&nb2_local);
    assert!(
        nb2_dp.contains(&9) && nb2_dp.len() >= 3,
        "nb2 Drive notebook.ini lost concurrent page 9 or conflict copy:\n{nb2_drive}"
    );
    assert_eq!(nb2_dp, nb2_lp, "nb2 local/remote notebook.ini diverged");
}

#[test]
fn duplicate_merge_skips_when_target_changed_meanwhile() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("n2_dup_a");
    let state_a = TempDir::new("n2_dup_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 100.0)]);
    let s_dup = make_stroke(0, 2, 1.5, &[(200.0, 200.0), (260.0, 200.0)]);
    let s_chosen = make_stroke(0, 3, 1.5, &[(400.0, 400.0), (460.0, 400.0)]);
    let s_racer = make_stroke(0, 4, 1.5, &[(600.0, 600.0), (660.0, 600.0)]);

    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("DupRace", "1,5", 6));
    drive.put_file("notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    let dup_id = drive.put_duplicate(
        "notebooks/nb1/p5.qpg",
        &build_page(&[s_base.clone(), s_dup.clone()]),
        "2026-12-25T10:00:00Z",
    );
    let chosen_id = drive.put_duplicate(
        "notebooks/nb1/p5.qpg",
        &build_page(&[s_base.clone(), s_chosen.clone()]),
        "2026-12-26T10:00:00Z",
    );

    // Mutate the chosen copy between our download of chosen and our merged upload!
    drive.mutate_id_after_next_download(
        &chosen_id,
        build_page(&[s_base.clone(), s_chosen.clone(), s_racer.clone()]),
    );

    // Run 1: must NOT overwrite chosen (s_racer must survive), and duplicate MUST be left in place!
    let r1 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(r1.error, None);
    let live_ids = drive.files_at("notebooks/nb1/p5.qpg");
    assert_eq!(
        live_ids.len(),
        2,
        "duplicate should have been left in place when chosen changed meanwhile: {live_ids:?}"
    );
    assert!(live_ids.contains(&dup_id) && live_ids.contains(&chosen_id));
    assert_eq!(drive.file("trash/2026-12-26/notebooks/nb1/p5.qpg"), None);

    let local_p5_r1 = fs::read(root_a.path().join("notebooks/nb1/p5.qpg")).unwrap();
    let hashes_r1 = stroke_hashes(&local_p5_r1);
    assert!(
        hashes_r1.contains(&s_racer.hash()),
        "s_racer was overwritten during duplicate merge!"
    );
    assert!(hashes_r1.contains(&s_chosen.hash()));

    // Run 2: completes the merge cleanly; all four strokes are present and duplicate is trashed!
    let r2 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(r2.error, None);
    assert_eq!(drive.files_at("notebooks/nb1/p5.qpg"), vec![chosen_id]);
    assert!(drive.file("trash/2026-12-26/notebooks/nb1/p5.qpg").is_some());

    let drive_p5 = drive.file("notebooks/nb1/p5.qpg").unwrap();
    let local_p5 = fs::read(root_a.path().join("notebooks/nb1/p5.qpg")).unwrap();
    for bytes in [&drive_p5, &local_p5] {
        let hashes = stroke_hashes(bytes);
        assert!(hashes.contains(&s_base.hash()), "missing s_base");
        assert!(hashes.contains(&s_chosen.hash()), "missing s_chosen");
        assert!(hashes.contains(&s_racer.hash()), "missing s_racer");
        assert!(hashes.contains(&s_dup.hash()), "missing s_dup");
    }
}

#[test]
fn duplicate_conflict_copy_ini_and_nav_remerge_on_concurrent_change() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("n2_cc_a");
    let state_a = TempDir::new("n2_cc_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 100.0)]);
    let s_ink = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_erase = make_stroke(3, 3, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);

    let ini_id = drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("DupCC", "1,5", 6));
    let nav_id = drive.put_file("notebooks/nb1/nav.ini", b"name.1=Intro\n");
    drive.put_file("notebooks/nb1/p1.qpg", &build_page(&[s_base]));
    drive.put_duplicate(
        "notebooks/nb1/p5.qpg",
        &build_page(&[s_ink.clone()]),
        "2026-12-25T10:00:00Z",
    );
    drive.put_duplicate(
        "notebooks/nb1/p5.qpg",
        &build_page(&[s_erase.clone()]),
        "2026-12-26T10:00:00Z",
    );

    // 1st download of notebook.ini is conflict_page_id_floor; 2nd is inside create_duplicate_page_conflict_copy.
    // Mutate notebook.ini right after that 2nd download so pre-upload check detects the concurrent change!
    drive.skip_next_download_mutation_for_id(&ini_id);
    drive.mutate_id_after_next_download(&ini_id, nb_ini("DupCC", "1,5,12", 13));
    // Mutate nav.ini right after its download before conflict-copy nav update uploads!
    drive.mutate_id_after_next_download(&nav_id, b"name.1=Intro\nname.12=FromOtherDevice\n".to_vec());

    let r1 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(r1.error, None);

    let ini = String::from_utf8(drive.file("notebooks/nb1/notebook.ini").unwrap()).unwrap();
    let pages: Vec<u32> = ini
        .lines()
        .find_map(|l| l.strip_prefix("pages="))
        .unwrap_or("")
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    assert!(
        pages.contains(&12) && pages.len() >= 4,
        "conflict-copy ini update overwrote concurrent page 12:\n{ini}"
    );

    let nav = String::from_utf8(drive.file("notebooks/nb1/nav.ini").unwrap()).unwrap();
    assert!(
        nav.contains("name.12=FromOtherDevice"),
        "conflict-copy nav update overwrote concurrent nav entry:\n{nav}"
    );
    assert!(
        nav.contains("Conflict copy \u{2013} kindle"),
        "conflict-copy nav entry missing:\n{nav}"
    );
}

#[test]
fn repeatedly_trashed_after_upload_returns_error_and_retries_next_run() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("n3_a");
    let state_a = TempDir::new("n3_sa");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (150.0, 100.0)]);
    let s_edit = make_stroke(0, 2, 1.5, &[(220.0, 220.0), (280.0, 220.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("TrashLoop", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(
        sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error,
        None
    );
    let base_entry_before = SyncState::load(state_a.path())
        .files
        .get("notebooks/nb1/p1.qpg")
        .cloned()
        .expect("baseline state for p1.qpg");

    // Edit p1.qpg locally, and trash every upload right after commit for all 3 rounds (initial + 2 retries).
    let edited_bytes = build_page(&[s_base.clone(), s_edit.clone()]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &edited_bytes);
    drive.google_trash_after_next_upload("notebooks/nb1/p1.qpg");
    drive.move_to_trash_after_next_upload("notebooks/nb1/p1.qpg", "2026-12-26");
    drive.google_trash_after_next_upload("notebooks/nb1/p1.qpg");

    // Run 1: must return an error and MUST NOT advance state for p1.qpg!
    let r1 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(
        r1.failed_notebooks.len(),
        1,
        "expected error when file keeps getting trashed after every allowed upload round"
    );
    let base_entry_after_r1 = SyncState::load(state_a.path())
        .files
        .get("notebooks/nb1/p1.qpg")
        .cloned()
        .expect("baseline state should still be preserved");
    assert_eq!(
        base_entry_after_r1.md5, base_entry_before.md5,
        "state must NOT advance for repeatedly trashed file"
    );

    // Run 2 (no more trashing): retries and succeeds cleanly!
    let r2 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(r2.error, None);
    let live_p1 = drive.file("notebooks/nb1/p1.qpg").expect("live p1 on Drive after retry");
    assert!(stroke_hashes(&live_p1).contains(&s_edit.hash()));
}

#[test]
fn duplicate_bigger_than_5mib_skipped_when_big_files_not_ok() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("n4_a");
    let state_a = TempDir::new("n4_sa");

    let big_dup = vec![0x11u8; 5 * 1024 * 1024 + 1024];
    let big_chosen = vec![0x22u8; 5 * 1024 * 1024 + 1024];

    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("BigDup", "1", 2));
    drive.put_file("notebooks/nb1/p1.qpg", &build_page(&[]));
    let dup_id = drive.put_duplicate(
        "notebooks/nb1/bg/big.pdf",
        &big_dup,
        "2026-12-25T10:00:00Z",
    );
    let chosen_id = drive.put_duplicate(
        "notebooks/nb1/bg/big.pdf",
        &big_chosen,
        "2026-12-26T10:00:00Z",
    );

    // Run 1 with big_files_ok = false: big duplicate is skipped (not downloaded, not moved).
    let mut opts = default_opts(root_a.path(), state_a.path(), "phone");
    opts.big_files_ok = false;
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert!(r1.deferred_big >= 1, "expected deferred_big >= 1");
    let live_ids = drive.files_at("notebooks/nb1/bg/big.pdf");
    assert_eq!(live_ids.len(), 2, "big duplicate must stay in place when big_files_ok=false");
    assert!(live_ids.contains(&dup_id) && live_ids.contains(&chosen_id));
    assert_eq!(drive.file("trash/2026-12-26/notebooks/nb1/bg/big.pdf"), None);
    let downloaded_big = drive.recorded_requests().iter().any(|req| {
        req.method == "GET"
            && req.url.contains("alt=media")
            && (req.url.contains(&dup_id) || req.url.contains(&chosen_id))
    });
    assert!(
        !downloaded_big,
        "must not download >5 MiB duplicate or chosen copy when big_files_ok=false"
    );

    // Run 2 with big_files_ok = true: duplicate resolved and preserved locally as .conflict-*, then trashed.
    let r2 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "phone"),
    );
    assert_eq!(r2.error, None);
    assert_eq!(drive.files_at("notebooks/nb1/bg/big.pdf"), vec![chosen_id]);
    assert!(drive.file("trash/2026-12-26/notebooks/nb1/bg/big.pdf").is_some());
    assert_eq!(
        fs::read(root_a.path().join("notebooks/nb1/bg/big.pdf")).unwrap(),
        big_chosen
    );
    let conflicts: Vec<_> = fs::read_dir(root_a.path().join("notebooks/nb1/bg"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("big.pdf.conflict-phone-"))
        .collect();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(fs::read(conflicts[0].path()).unwrap(), big_dup);
}

#[test]
fn duplicate_non_list_ini_saved_as_conflict_not_line_merged() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("n5_a");
    let state_a = TempDir::new("n5_sa");

    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("SourceIniDup", "1", 2));
    drive.put_file("notebooks/nb1/p1.qpg", &build_page(&[]));
    let dup_bytes = b"book=old_book\nchapter=1\n";
    let chosen_bytes = b"book=new_book\npage=42\n";
    let dup_id = drive.put_duplicate(
        "notebooks/nb1/source.ini",
        dup_bytes,
        "2026-12-25T10:00:00Z",
    );
    let chosen_id = drive.put_duplicate(
        "notebooks/nb1/source.ini",
        chosen_bytes,
        "2026-12-26T10:00:00Z",
    );

    let r1 = sync_run(
        &drive,
        test_creds(),
        &default_opts(root_a.path(), state_a.path(), "kindle"),
    );
    assert_eq!(r1.error, None);
    assert_eq!(drive.files_at("notebooks/nb1/source.ini"), vec![chosen_id]);
    assert_eq!(drive.is_google_trashed(&dup_id), Some(false));
    assert!(drive.file("trash/2026-12-26/notebooks/nb1/source.ini").is_some());

    // Chosen copy must NOT be line-merged with dup_bytes!
    assert_eq!(
        drive.file("notebooks/nb1/source.ini").as_deref(),
        Some(&chosen_bytes[..]),
        "source.ini should NOT be line-merged"
    );
    assert_eq!(
        fs::read(root_a.path().join("notebooks/nb1/source.ini")).unwrap(),
        chosen_bytes
    );

    // Duplicate saved locally as source.ini.conflict-kindle-<stamp> with dup_bytes.
    let conflicts: Vec<_> = fs::read_dir(root_a.path().join("notebooks/nb1"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("source.ini.conflict-kindle-"))
        .collect();
    assert_eq!(conflicts.len(), 1, "expected local conflict copy for duplicate source.ini");
    assert_eq!(fs::read(conflicts[0].path()).unwrap(), dup_bytes);
}


#[test]
fn gate_stops_writes_when_notebook_becomes_busy_mid_run() {
    use std::sync::atomic::AtomicUsize;

    struct FlipAfterGate {
        target_nb: String,
        allow_commits: usize,
        seen: AtomicUsize,
    }

    impl WriteGate for FlipAfterGate {
        fn is_busy(&self, nb_id: &str) -> bool {
            nb_id == self.target_nb && self.seen.load(Ordering::SeqCst) >= self.allow_commits
        }

        fn write(
            &self,
            nb_id: &str,
            commit: &mut dyn FnMut() -> std::io::Result<()>,
        ) -> std::io::Result<bool> {
            if nb_id == self.target_nb {
                let prev = self.seen.fetch_add(1, Ordering::SeqCst);
                if prev >= self.allow_commits {
                    return Ok(false);
                }
            }
            commit()?;
            Ok(true)
        }
    }

    let drive = FakeDrive::new();
    let root = TempDir::new("gate_mid_root");
    let state = TempDir::new("gate_mid_state");

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)]);
    let s3 = make_stroke(0, 3, 1.0, &[(50.0, 50.0), (60.0, 60.0)]);
    let p1 = build_page(&[s1]);
    let p2 = build_page(&[s2]);
    let p3 = build_page(&[s3]);

    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("First", "1,2,3", 4));
    drive.put_file("notebooks/nb1/nav.ini", b"name.1=Intro\nname.2=Body\n");
    drive.put_file("notebooks/nb1/p1.qpg", &p1);
    drive.put_file("notebooks/nb1/p2.qpg", &p2);
    drive.put_file("notebooks/nb1/p3.qpg", &p3);

    drive.put_file("notebooks/nb2/notebook.ini", &nb_ini("Second", "1", 2));
    drive.put_file("notebooks/nb2/p1.qpg", &p1);

    // Allow only 1 commit to nb1 (p1.qpg), then flip nb1 to busy.
    let gate = FlipAfterGate {
        target_nb: "nb1".to_string(),
        allow_commits: 1,
        seen: AtomicUsize::new(0),
    };
    let mut opts = default_opts(root.path(), state.path(), "kindle");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_busy, 1, "nb1 became busy mid-run");

    // First page of nb1 committed; later pages and metadata untouched.
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert!(!root.path().join("notebooks/nb1/p2.qpg").exists(), "p2 must not be committed after busy");
    assert!(!root.path().join("notebooks/nb1/p3.qpg").exists(), "p3 must not be committed after busy");
    assert!(!root.path().join("notebooks/nb1/nav.ini").exists(), "nav.ini must not be committed after busy");
    assert!(!root.path().join("notebooks/nb1/notebook.ini").exists(), "notebook.ini must not be committed after busy");

    // State keeps only committed files of nb1, and all of nb2.
    let st1 = SyncState::load(state.path());
    assert!(st1.files.contains_key("notebooks/nb1/p1.qpg"));
    assert!(!st1.files.contains_key("notebooks/nb1/p2.qpg"));
    assert!(!st1.files.contains_key("notebooks/nb1/p3.qpg"));
    assert!(!st1.files.contains_key("notebooks/nb1/nav.ini"));
    assert!(!st1.files.contains_key("notebooks/nb1/notebook.ini"));

    // Other notebook (nb2) synced completely despite nb1 stopping.
    assert_eq!(fs::read(root.path().join("notebooks/nb2/p1.qpg")).unwrap(), p1);
    assert!(root.path().join("notebooks/nb2/notebook.ini").exists());
    assert!(st1.files.contains_key("notebooks/nb2/notebook.ini"));
    assert!(st1.files.contains_key("notebooks/nb2/p1.qpg"));

    // Next run without nb1 busy completes nb1 cleanly.
    let r2 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r2.error, None);
    assert_eq!(r2.skipped_busy, 0);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p3.qpg")).unwrap(), p3);
    assert!(root.path().join("notebooks/nb1/nav.ini").exists());
    assert!(root.path().join("notebooks/nb1/notebook.ini").exists());
}

#[test]
fn notebook_ini_committed_after_pages() {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    struct OrderGate {
        nb_dir: PathBuf,
        order: Mutex<Vec<String>>,
    }

    impl OrderGate {
        fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
            let mut m = BTreeMap::new();
            if let Ok(rd) = fs::read_dir(&self.nb_dir) {
                for e in rd.flatten() {
                    if e.file_type().is_ok_and(|ft| ft.is_file()) {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if !name.starts_with('.') {
                            if let Ok(b) = fs::read(e.path()) {
                                m.insert(name, b);
                            }
                        }
                    }
                }
            }
            m
        }
    }

    impl WriteGate for OrderGate {
        fn write(
            &self,
            _nb_id: &str,
            commit: &mut dyn FnMut() -> std::io::Result<()>,
        ) -> std::io::Result<bool> {
            let before = self.snapshot();
            commit()?;
            let after = self.snapshot();
            let mut changed = Vec::new();
            for (k, v) in &after {
                if before.get(k) != Some(v) {
                    changed.push(k.clone());
                }
            }
            let mut log = self.order.lock().unwrap();
            log.extend(changed);
            Ok(true)
        }
    }

    // Part 1: Fresh download of notebook with 3 pages + nav.ini + links.ini + notebook.ini.
    let drive = FakeDrive::new();
    let root = TempDir::new("order_root");
    let state = TempDir::new("order_state");

    let p1 = build_page(&[make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]);
    let p2 = build_page(&[make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)])]);
    let p3 = build_page(&[make_stroke(0, 3, 1.0, &[(50.0, 50.0), (60.0, 60.0)])]);
    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("Ordered", "1,2,3", 4));
    drive.put_file("notebooks/nb1/nav.ini", b"name.1=One\n");
    drive.put_file("notebooks/nb1/links.ini", b"1->2\n");
    drive.put_file("notebooks/nb1/p1.qpg", &p1);
    drive.put_file("notebooks/nb1/p2.qpg", &p2);
    drive.put_file("notebooks/nb1/p3.qpg", &p3);

    let gate = OrderGate {
        nb_dir: root.path().join("notebooks/nb1"),
        order: Mutex::new(Vec::new()),
    };
    let mut opts = default_opts(root.path(), state.path(), "kindle");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);

    let order1 = gate.order.lock().unwrap().clone();
    let pos = |name: &str| order1.iter().position(|x| x == name).unwrap_or_else(|| panic!("missing {name} in {order1:?}"));
    let max_page = [pos("p1.qpg"), pos("p2.qpg"), pos("p3.qpg")].into_iter().max().unwrap();
    assert!(max_page < pos("notebook.ini"), "notebook.ini must commit after all pages: {order1:?}");
    assert!(max_page < pos("nav.ini"), "nav.ini must commit after all pages: {order1:?}");
    assert!(max_page < pos("links.ini"), "links.ini must commit after all pages: {order1:?}");

    // Part 2: Merge case (local edits notebook.ini name, remote adds p4 + updates notebook.ini & nav.ini).
    gate.order.lock().unwrap().clear();
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Renamed Local", "1,2,3", 4));
    let p4 = build_page(&[make_stroke(0, 4, 1.0, &[(70.0, 70.0), (80.0, 80.0)])]);
    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("Ordered", "1,2,3,4", 5));
    drive.put_file("notebooks/nb1/nav.ini", b"name.1=One\nname.4=Four\n");
    drive.put_file("notebooks/nb1/p4.qpg", &p4);

    let r2 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r2.error, None);
    let order2 = gate.order.lock().unwrap().clone();
    let pos2 = |name: &str| order2.iter().position(|x| x == name).unwrap_or_else(|| panic!("missing {name} in {order2:?}"));
    assert!(pos2("p4.qpg") < pos2("notebook.ini"), "merged notebook.ini must commit after p4.qpg: {order2:?}");
    assert!(pos2("p4.qpg") < pos2("nav.ini"), "nav.ini must commit after p4.qpg: {order2:?}");
}

#[test]
fn conflict_notebooks_populated_on_conflict() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("conflict_nb_a");
    let state_a = TempDir::new("conflict_nb_sa");
    let root_b = TempDir::new("conflict_nb_b");
    let state_b = TempDir::new("conflict_nb_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_ink = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_erase = make_stroke(3, 3, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Physics", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    write_file(root_a.path(), "notebooks/nb2/notebook.ini", &nb_ini("Clean", "1", 2));
    write_file(root_a.path(), "notebooks/nb2/p1.qpg", &build_page(&[]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_ink]));
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base, s_erase]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    let r = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(r.error, None);
    assert_eq!(r.conflicts, 1);
    assert_eq!(r.conflict_notebooks, vec!["nb1".to_string()]);
}


struct MutateAtCommitGate<F: Fn(usize) + Send + Sync> {
    target_nb: String,
    calls: std::sync::atomic::AtomicUsize,
    on_write: F,
}

impl<F: Fn(usize) + Send + Sync> WriteGate for MutateAtCommitGate<F> {
    fn write(
        &self,
        nb_id: &str,
        commit: &mut dyn FnMut() -> std::io::Result<()>,
    ) -> std::io::Result<bool> {
        if nb_id == self.target_nb {
            let idx = self.calls.fetch_add(1, Ordering::SeqCst);
            (self.on_write)(idx);
        }
        commit()?;
        Ok(true)
    }
}

#[test]
fn edit_after_scan_blocks_planned_download() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_dl_a");
    let state_a = TempDir::new("g1_dl_sa");
    let root_b = TempDir::new("g1_dl_b");
    let state_b = TempDir::new("g1_dl_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_remote = make_stroke(0, 2, 1.0, &[(300.0, 100.0), (400.0, 100.0)]);
    let s_local = make_stroke(0, 3, 1.0, &[(500.0, 100.0), (600.0, 100.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("First", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    write_file(root_a.path(), "notebooks/nb2/notebook.ini", &nb_ini("Second", "1", 2));
    write_file(root_a.path(), "notebooks/nb2/p1.qpg", &build_page(&[s_base.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Remote edits both nb1/p1 and nb2/p1.
    let remote_page = build_page(&[s_base.clone(), s_remote.clone()]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &remote_page);
    write_file(root_a.path(), "notebooks/nb2/p1.qpg", &remote_page);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // B's scan plans Download for nb1/p1 and nb2/p1, but user edits nb1/p1 before commit.
    let local_edit = build_page(&[s_base.clone(), s_local.clone()]);
    let nb1_p1 = root_b.path().join("notebooks/nb1/p1.qpg");
    let local_edit_c = local_edit.clone();
    let gate = MutateAtCommitGate {
        target_nb: "nb1".to_string(),
        calls: std::sync::atomic::AtomicUsize::new(0),
        on_write: move |idx| {
            if idx == 0 {
                fs::write(&nb1_p1, &local_edit_c).unwrap();
            }
        },
    };
    let mut opts = default_opts(root_b.path(), state_b.path(), "phone");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1, "nb1 must be counted in skipped_changed");
    assert_eq!(r1.skipped_busy, 0);

    // nb1/p1 kept user's edit; nb2/p1 still downloaded normally.
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(),
        local_edit,
        "local edit after scan must not be overwritten"
    );
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb2/p1.qpg")).unwrap(),
        remote_page,
        "other notebooks must continue syncing"
    );

    // Next run re-scans and merges both sides' strokes cleanly.
    let r2 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(r2.error, None);
    assert_eq!(r2.skipped_changed, 0);
    assert_eq!(r2.merged, 1);
    let merged_bytes = fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let hashes: BTreeSet<u64> = stroke_hashes(&merged_bytes).into_iter().collect();
    assert_eq!(hashes.len(), 3);
    assert!(hashes.contains(&s_base.hash()));
    assert!(hashes.contains(&s_remote.hash()));
    assert!(hashes.contains(&s_local.hash()));
}

#[test]
fn edit_after_read_blocks_merged_write() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_merge_a");
    let state_a = TempDir::new("g1_merge_sa");
    let root_b = TempDir::new("g1_merge_b");
    let state_b = TempDir::new("g1_merge_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_remote = make_stroke(0, 2, 1.0, &[(300.0, 100.0), (400.0, 100.0)]);
    let s_local1 = make_stroke(0, 3, 1.0, &[(500.0, 100.0), (600.0, 100.0)]);
    let s_local2 = make_stroke(0, 4, 1.0, &[(700.0, 100.0), (800.0, 100.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Merge", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Both sides edit offline -> plan on B is Action::Merge.
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_remote.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_local1.clone()]));

    // After B reads p1.qpg for merge and before committing the merged write, user adds s_local2.
    let late_local = build_page(&[s_base.clone(), s_local1.clone(), s_local2.clone()]);
    let nb1_p1 = root_b.path().join("notebooks/nb1/p1.qpg");
    let late_local_c = late_local.clone();
    let gate = MutateAtCommitGate {
        target_nb: "nb1".to_string(),
        calls: std::sync::atomic::AtomicUsize::new(0),
        on_write: move |idx| {
            if idx == 0 {
                fs::write(&nb1_p1, &late_local_c).unwrap();
            }
        },
    };
    let mut opts = default_opts(root_b.path(), state_b.path(), "phone");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1);
    assert_eq!(r1.merged, 0);
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(),
        late_local,
        "merged write must not overwrite edit made after read"
    );

    // Next run merges all 4 strokes.
    let r2 = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone"));
    assert_eq!(r2.error, None);
    assert_eq!(r2.skipped_changed, 0);
    assert_eq!(r2.merged, 1);
    let merged_bytes = fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let hashes: BTreeSet<u64> = stroke_hashes(&merged_bytes).into_iter().collect();
    assert_eq!(hashes.len(), 4);
    assert!(hashes.contains(&s_base.hash()));
    assert!(hashes.contains(&s_remote.hash()));
    assert!(hashes.contains(&s_local1.hash()));
    assert!(hashes.contains(&s_local2.hash()));
}

#[test]
fn new_local_file_after_scan_not_overwritten() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_new_a");
    let state_a = TempDir::new("g1_new_sa");
    let root_b = TempDir::new("g1_new_b");
    let state_b = TempDir::new("g1_new_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_remote = make_stroke(0, 2, 1.0, &[(300.0, 100.0), (400.0, 100.0)]);
    let s_local = make_stroke(0, 3, 1.0, &[(500.0, 100.0), (600.0, 100.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Pages", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Remote adds p2.qpg; on B, p2.qpg is absent at scan time.
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Pages", "1,2", 3));
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &build_page(&[s_remote.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // User creates p2.qpg locally after B's scan and before commit.
    let local_p2 = build_page(&[s_local.clone()]);
    let nb1_p2 = root_b.path().join("notebooks/nb1/p2.qpg");
    let local_p2_c = local_p2.clone();
    let gate = MutateAtCommitGate {
        target_nb: "nb1".to_string(),
        calls: std::sync::atomic::AtomicUsize::new(0),
        on_write: move |idx| {
            if idx == 0 {
                fs::write(&nb1_p2, &local_p2_c).unwrap();
            }
        },
    };
    let mut opts = default_opts(root_b.path(), state_b.path(), "phone");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1);
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(),
        local_p2,
        "newly created local file after scan must not be overwritten"
    );
}

#[test]
fn same_size_same_mtime_edit_detected() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_md5_a");
    let state_a = TempDir::new("g1_md5_sa");
    let root_b = TempDir::new("g1_md5_b");
    let state_b = TempDir::new("g1_md5_sb");

    let s_base = make_stroke(0, 100, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_same_size = make_stroke(0, 200, 1.0, &[(150.0, 150.0), (250.0, 150.0)]);
    let s_remote = make_stroke(0, 300, 1.0, &[(300.0, 300.0), (400.0, 300.0), (500.0, 300.0)]);

    let base_page = build_page(&[s_base]);
    let edited_same_size = build_page(&[s_same_size]);
    assert_eq!(
        base_page.len(),
        edited_same_size.len(),
        "test fixture requires identical byte sizes"
    );
    assert_ne!(base_page, edited_same_size);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("FatMtime", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &base_page);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Remote edits p1.qpg -> B plans Download.
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_remote]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Record exact mtime and size before run; gate rewrites with identical size AND identical mtime.
    let nb1_p1 = root_b.path().join("notebooks/nb1/p1.qpg");
    let orig_meta = fs::metadata(&nb1_p1).unwrap();
    let orig_mtime = orig_meta.modified().unwrap();
    let orig_len = orig_meta.len();
    let edited_c = edited_same_size.clone();
    let gate = MutateAtCommitGate {
        target_nb: "nb1".to_string(),
        calls: std::sync::atomic::AtomicUsize::new(0),
        on_write: move |idx| {
            if idx == 0 {
                fs::write(&nb1_p1, &edited_c).unwrap();
                fs::OpenOptions::new()
                    .write(true)
                    .open(&nb1_p1)
                    .unwrap()
                    .set_modified(orig_mtime)
                    .unwrap();
                let m = fs::metadata(&nb1_p1).unwrap();
                assert_eq!(m.len(), orig_len);
                assert_eq!(m.modified().unwrap(), orig_mtime);
            }
        },
    };
    let mut opts = default_opts(root_b.path(), state_b.path(), "phone");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1, "same-size same-mtime edit must be detected via md5");
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(),
        edited_same_size
    );
}

#[test]
fn edit_after_scan_blocks_local_trash() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_trash_a");
    let state_a = TempDir::new("g1_trash_sa");
    let root_b = TempDir::new("g1_trash_b");
    let state_b = TempDir::new("g1_trash_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(300.0, 100.0), (400.0, 100.0)]);
    let s_edit = make_stroke(0, 3, 1.0, &[(500.0, 100.0), (600.0, 100.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("PageDel", "1,2", 3));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone()]));
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &build_page(&[s2.clone()]));
    write_file(root_a.path(), "notebooks/nb2/notebook.ini", &nb_ini("NbDel", "1", 2));
    write_file(root_a.path(), "notebooks/nb2/p1.qpg", &build_page(&[s1.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    // Remote deletes p2 in nb1 and deletes all of nb2.
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("PageDel", "1", 3));
    fs::remove_file(root_a.path().join("notebooks/nb1/p2.qpg")).unwrap();
    fs::remove_dir_all(root_a.path().join("notebooks/nb2")).unwrap();
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Part 1: nb1/p2.qpg edited before its trash commit (commit idx 1, after notebook.ini commits at idx 0).
    let edited_p2 = build_page(&[s2, s_edit.clone()]);
    let nb1_p2 = root_b.path().join("notebooks/nb1/p2.qpg");
    let edited_p2_c = edited_p2.clone();
    let nb2_p1 = root_b.path().join("notebooks/nb2/p1.qpg");
    let edited_nb2 = build_page(&[s1, s_edit]);
    let edited_nb2_c = edited_nb2.clone();

    struct TrashMutateGate {
        nb1_calls: std::sync::atomic::AtomicUsize,
        nb2_calls: std::sync::atomic::AtomicUsize,
        nb1_p2: PathBuf,
        edited_p2: Vec<u8>,
        nb2_p1: PathBuf,
        edited_nb2: Vec<u8>,
    }
    impl WriteGate for TrashMutateGate {
        fn write(
            &self,
            nb_id: &str,
            commit: &mut dyn FnMut() -> std::io::Result<()>,
        ) -> std::io::Result<bool> {
            if nb_id == "nb1" {
                let idx = self.nb1_calls.fetch_add(1, Ordering::SeqCst);
                if idx == 1 {
                    fs::write(&self.nb1_p2, &self.edited_p2).unwrap();
                }
            } else if nb_id == "nb2" {
                let idx = self.nb2_calls.fetch_add(1, Ordering::SeqCst);
                if idx == 0 {
                    fs::write(&self.nb2_p1, &self.edited_nb2).unwrap();
                }
            }
            commit()?;
            Ok(true)
        }
    }

    let gate = TrashMutateGate {
        nb1_calls: std::sync::atomic::AtomicUsize::new(0),
        nb2_calls: std::sync::atomic::AtomicUsize::new(0),
        nb1_p2,
        edited_p2: edited_p2_c,
        nb2_p1,
        edited_nb2: edited_nb2_c,
    };
    let mut opts = default_opts(root_b.path(), state_b.path(), "phone");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 2, "both nb1 and nb2 trash moves must be blocked");
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(), edited_p2);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb2/p1.qpg")).unwrap(), edited_nb2);
}

#[test]
fn edit_after_read_blocks_deferred_conflict_overwrite() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_def_a");
    let state_a = TempDir::new("g1_def_sa");
    let root_b = TempDir::new("g1_def_b");
    let state_b = TempDir::new("g1_def_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_ink = make_stroke(0, 2, 1.5, &[(300.0, 300.0), (400.0, 300.0)]);
    let s_erase = make_stroke(3, 3, 4.0, &[(320.0, 300.0), (380.0, 300.0)]);
    let s_late = make_stroke(0, 4, 1.0, &[(600.0, 600.0), (700.0, 600.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Def", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_ink]));
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_erase.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    // Commits for nb1 on conflict: 0=p2.qpg, 1=nav.ini, 2=notebook.ini, 3=deferred overwrite of p1.qpg.
    let late_p1 = build_page(&[s_base, s_erase, s_late]);
    let nb1_p1 = root_b.path().join("notebooks/nb1/p1.qpg");
    let late_p1_c = late_p1.clone();
    let gate = MutateAtCommitGate {
        target_nb: "nb1".to_string(),
        calls: std::sync::atomic::AtomicUsize::new(0),
        on_write: move |idx| {
            if idx == 3 {
                fs::write(&nb1_p1, &late_p1_c).unwrap();
            }
        },
    };
    let mut opts = default_opts(root_b.path(), state_b.path(), "phone");
    opts.gate = Some(&gate);
    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1);
    assert_eq!(
        fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(),
        late_p1,
        "deferred p<orig> overwrite must not overwrite late user edit"
    );
}

#[test]
fn edit_after_scan_blocks_planned_download_with_gate_none() {
    struct MutateOnDownloadHttp<'a> {
        inner: &'a FakeDrive,
        target: PathBuf,
        bytes: Vec<u8>,
        did_mutate: std::sync::atomic::AtomicBool,
    }
    impl grimoire::gsync_http::Http for MutateOnDownloadHttp<'_> {
        fn call(
            &self,
            r: &grimoire::gsync_http::HttpReq,
        ) -> Result<grimoire::gsync_http::HttpResp, grimoire::net_curl::NetError> {
            if r.out.is_some()
                && r.url.contains("alt=media")
                && !self.did_mutate.swap(true, Ordering::SeqCst)
            {
                fs::write(&self.target, &self.bytes).unwrap();
            }
            self.inner.call(r)
        }
    }

    let drive = FakeDrive::new();
    let root_a = TempDir::new("g1_nogate_a");
    let state_a = TempDir::new("g1_nogate_sa");
    let root_b = TempDir::new("g1_nogate_b");
    let state_b = TempDir::new("g1_nogate_sb");

    let s_base = make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 100.0)]);
    let s_remote = make_stroke(0, 2, 1.0, &[(300.0, 100.0), (400.0, 100.0)]);
    let s_local = make_stroke(0, 3, 1.0, &[(500.0, 100.0), (600.0, 100.0)]);

    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("NoGate", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone()]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "phone")).error, None);

    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s_base.clone(), s_remote]));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle")).error, None);

    let local_edit = build_page(&[s_base, s_local]);
    let http = MutateOnDownloadHttp {
        inner: &drive,
        target: root_b.path().join("notebooks/nb1/p1.qpg"),
        bytes: local_edit.clone(),
        did_mutate: std::sync::atomic::AtomicBool::new(false),
    };
    let opts = default_opts(root_b.path(), state_b.path(), "phone");
    assert!(opts.gate.is_none());
    let r1 = sync_run(&http, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1, "check must still run when gate is None");
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(), local_edit);
}

// ---- set-aside pages (T9-R4) and base-invalidation guards ----

fn set_aside_fixture(tag: &str) -> (FakeDrive, TempDir, TempDir, Vec<u8>, Vec<u8>) {
    let drive = FakeDrive::new();
    let root = TempDir::new(&format!("{tag}_r"));
    let state = TempDir::new(&format!("{tag}_s"));
    let p1 = build_page(&[make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 200.0)])]);
    let p2 = build_page(&[make_stroke(0, 2, 1.0, &[(300.0, 300.0), (400.0, 400.0)])]);
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Notes", "1,2", 3));
    write_file(root.path(), "notebooks/nb1/p1.qpg", &p1);
    write_file(root.path(), "notebooks/nb1/p2.qpg", &p2);
    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    (drive, root, state, p1, p2)
}

/// The core's set-aside: the unreadable file is renamed to `<file>.damaged-<time>`.
fn set_aside(root: &Path, rel: &str, damaged: &[u8]) -> PathBuf {
    let abs = root.join(rel);
    let aside = root.join(format!("{rel}.damaged-1800000000"));
    fs::rename(&abs, &aside).expect("set aside");
    fs::write(&aside, damaged).expect("damage aside");
    aside
}

#[test]
fn set_aside_page_is_restored_not_deleted() {
    let (drive, root, state, p1, _p2) = set_aside_fixture("aside");
    let aside = set_aside(root.path(), "notebooks/nb1/p1.qpg", b"garbage-bytes");

    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.trashed, 0, "a set-aside page is never a delete");
    assert_eq!(res.downloaded, 1);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1.clone()));
    // The damaged file is out of scope: untouched and never uploaded.
    assert_eq!(fs::read(&aside).unwrap(), b"garbage-bytes");
    assert_eq!(drive.file("notebooks/nb1/p1.qpg.damaged-1800000000"), None);

    // Once restored, a deliberate delete of that page is a normal delete again.
    fs::remove_file(root.path().join("notebooks/nb1/p1.qpg")).unwrap();
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Notes", "2", 3));
    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.trashed, 1);
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), None);
    assert!(!root.path().join("notebooks/nb1/p1.qpg").exists());
}

#[test]
fn set_aside_non_page_file_is_restored() {
    let (drive, root, state, _p1, _p2) = set_aside_fixture("aside_np");
    write_file(root.path(), "notebooks/nb1/links.ini", b"a=1\n");
    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    set_aside(root.path(), "notebooks/nb1/links.ini", b"\0\0");

    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.trashed, 0);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/links.ini")).unwrap(), b"a=1\n");
}

#[test]
fn page_written_over_a_set_aside_page_keeps_drive_ink() {
    // The core shows a set-aside page as blank paper; drawing on it saves a new p1.qpg that
    // holds none of the old ink. That must not replace the good copy on Drive.
    let (drive, root, state, p1, _p2) = set_aside_fixture("aside_blank");
    set_aside(root.path(), "notebooks/nb1/p1.qpg", b"garbage-bytes");
    let fresh = build_page(&[make_stroke(0, 9, 1.0, &[(500.0, 500.0), (600.0, 600.0)])]);
    write_file(root.path(), "notebooks/nb1/p1.qpg", &fresh);

    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.conflicts, 1, "both versions are kept");
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1.clone()));
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert_eq!(drive.file("notebooks/nb1/p3.qpg"), Some(fresh.clone()));
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p3.qpg")).unwrap(), fresh);

    // Answered: a later edit of the restored page is an ordinary upload.
    let edited = build_page(&[
        make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 200.0)]),
        make_stroke(0, 11, 1.0, &[(10.0, 10.0), (20.0, 20.0)]),
    ]);
    write_file(root.path(), "notebooks/nb1/p1.qpg", &edited);
    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.conflicts, 0);
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(edited));
}

#[test]
fn deleted_page_with_aside_is_not_restored() {
    // The page was set aside and then deleted by the user: it is out of the page list, so the
    // core would not bring it back, and neither may sync.
    let (drive, root, state, _p1, p2) = set_aside_fixture("aside_del");
    let aside = set_aside(root.path(), "notebooks/nb1/p1.qpg", b"garbage-bytes");
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Notes", "2", 3));

    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.downloaded, 0);
    assert_eq!(res.trashed, 1);
    assert!(!root.path().join("notebooks/nb1/p1.qpg").exists());
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), None);
    assert_eq!(drive.file("notebooks/nb1/p2.qpg"), Some(p2));
    assert_eq!(fs::read(&aside).unwrap(), b"garbage-bytes");
}

#[test]
fn aside_with_same_bytes_on_drive_is_not_restored_again() {
    // Drive holds exactly what the core could not read: restoring it would only set it aside
    // again, on every run.
    let (drive, root, state, p1, _p2) = set_aside_fixture("aside_loop");
    let aside = set_aside(root.path(), "notebooks/nb1/p1.qpg", &p1);
    let local = root.path().join("notebooks/nb1/p1.qpg");

    for _ in 0..2 {
        let res =
            sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
        assert_eq!(res.error, None);
        assert_eq!(res.downloaded, 0);
        assert_eq!(res.trashed, 0);
        assert!(!local.exists());
        assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1.clone()));
        assert_eq!(fs::read(&aside).unwrap(), p1);
    }

    // The core's blank page saved in its place is no reason to bring those bytes back either.
    let blank = build_page(&[]);
    write_file(root.path(), "notebooks/nb1/p1.qpg", &blank);
    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.downloaded, 0);
    assert_eq!(res.conflicts, 0);
    assert_eq!(res.uploaded, 0);
    assert_eq!(fs::read(&local).unwrap(), blank);
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1.clone()));
    fs::remove_file(&local).unwrap();

    // A different file on Drive (repaired or edited elsewhere) is restored.
    let newer = build_page(&[make_stroke(0, 5, 1.0, &[(50.0, 50.0), (60.0, 60.0)])]);
    drive.put_file("notebooks/nb1/p1.qpg", &newer);
    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.downloaded, 1);
    assert_eq!(fs::read(&local).unwrap(), newer);
}

#[test]
fn blank_page_over_aside_takes_remote_without_conflict_copy() {
    for remote_changed in [false, true] {
        let (drive, root, state, p1, _p2) = set_aside_fixture("aside_zero");
        set_aside(root.path(), "notebooks/nb1/p1.qpg", b"garbage-bytes");
        write_file(root.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
        let expected = if remote_changed {
            let newer = build_page(&[make_stroke(0, 5, 1.0, &[(50.0, 50.0), (60.0, 60.0)])]);
            drive.put_file("notebooks/nb1/p1.qpg", &newer);
            newer
        } else {
            p1
        };

        let res =
            sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
        assert_eq!(res.error, None);
        assert_eq!(res.conflicts, 0, "a blank page has nothing to keep");
        assert_eq!(res.downloaded, 1);
        assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), expected);
        assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(expected));
        assert_eq!(drive.file("notebooks/nb1/p3.qpg"), None);
        assert!(!root.path().join("notebooks/nb1/p3.qpg").exists());
    }
}

#[test]
fn writing_over_aside_with_same_drive_bytes_uploads_without_conflict() {
    // Drive holds exactly the bytes the core set aside; the aside keeps them, so new writing
    // simply replaces them. `drive_changed`: another device put those bytes there since the
    // last run (planned as a merge) instead of this device having synced them (an upload).
    for drive_changed in [false, true] {
        let (drive, root, state, p1, _p2) = set_aside_fixture("aside_same");
        let unreadable = if drive_changed {
            let bytes = b"garbage-from-elsewhere".to_vec();
            drive.put_file("notebooks/nb1/p1.qpg", &bytes);
            bytes
        } else {
            p1
        };
        let aside = set_aside(root.path(), "notebooks/nb1/p1.qpg", &unreadable);
        let local = root.path().join("notebooks/nb1/p1.qpg");

        let first = build_page(&[make_stroke(0, 9, 1.0, &[(500.0, 500.0), (600.0, 600.0)])]);
        let second = build_page(&[
            make_stroke(0, 9, 1.0, &[(500.0, 500.0), (600.0, 600.0)]),
            make_stroke(0, 10, 1.0, &[(700.0, 700.0), (800.0, 800.0)]),
        ]);
        for page in [first, second] {
            write_file(root.path(), "notebooks/nb1/p1.qpg", &page);
            let res =
                sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
            assert_eq!(res.error, None);
            assert_eq!(res.conflicts, 0, "drive_changed={drive_changed}");
            assert_eq!(res.uploaded, 1);
            assert_eq!(res.downloaded, 0, "the unreadable bytes are never written back");
            assert_eq!(fs::read(&local).unwrap(), page);
            assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(page));
        }
        assert_eq!(drive.file("notebooks/nb1/p3.qpg"), None);
        assert!(!root.path().join("notebooks/nb1/p3.qpg").exists());
        assert_eq!(fs::read(&aside).unwrap(), unreadable);
    }
}

#[test]
fn missing_notebook_ini_restores_aside_page() {
    // Without a readable page list nothing says the page was deleted. `ini` is what is left of
    // notebook.ini: nothing, something with no page list, or a folder (a read error). The last
    // two stop the whole notebook, so there the page stays on Drive until the list is back.
    for ini in ["missing", "damaged", "unreadable"] {
        let (drive, root, state, p1, _p2) = set_aside_fixture("aside_noini");
        let aside = set_aside(root.path(), "notebooks/nb1/p1.qpg", b"garbage-bytes");
        let ini_path = root.path().join("notebooks/nb1/notebook.ini");
        fs::remove_file(&ini_path).unwrap();
        match ini {
            "damaged" => fs::write(&ini_path, b"name=Notes\n").unwrap(),
            "unreadable" => fs::create_dir(&ini_path).unwrap(),
            _ => {}
        }

        let res =
            sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
        assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1.clone()), "{ini}");
        assert_eq!(res.trashed, 0, "{ini}");
        if ini == "missing" {
            assert_eq!(res.error, None);
            assert_eq!(res.downloaded, 2, "the page and the page list");
            assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
        }
        assert_eq!(fs::read(&aside).unwrap(), b"garbage-bytes");
    }
}

#[test]
fn page_with_only_a_critical_chunk_over_aside_is_kept() {
    // No strokes, but data this version does not know: not blank, so both versions are kept.
    let (drive, root, state, p1, _p2) = set_aside_fixture("aside_crit");
    set_aside(root.path(), "notebooks/nb1/p1.qpg", b"garbage-bytes");
    let chunk = RawChunk { tag: *b"Text", data: b"typed words".to_vec() };
    let fresh = build_page_with_chunks(&[], &[chunk]);
    write_file(root.path(), "notebooks/nb1/p1.qpg", &fresh);

    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.conflicts, 1);
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1));
    assert_eq!(drive.file("notebooks/nb1/p3.qpg"), Some(fresh));
}

#[test]
fn cached_root_folder_preferred_over_newer_duplicate() {
    let (drive, root, state, p1, _p2) = set_aside_fixture("two_roots");
    let cached = SyncState::load(state.path()).folder_id;
    assert_eq!(cached, drive.root_folder_id());
    let newer = drive.put_duplicate_root("2027-06-01T00:00:00Z");
    assert_ne!(newer, cached);

    let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.uploaded, 0, "nothing moves to the duplicate folder");
    assert_eq!(res.downloaded, 0);
    assert_eq!(res.trashed, 0);
    assert_eq!(SyncState::load(state.path()).folder_id, cached);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
}

#[test]
fn two_devices_converge_on_oldest_root() {
    // Two "Grimoire Sync" folders: the Kindle synced into the newer one before the older one
    // was visible to it. Every device must end on the oldest, and no local file may be lost.
    let drive = FakeDrive::new();
    let newer = drive.put_duplicate_root("2027-06-01T00:00:00Z");

    let k = TempDir::new("conv_k");
    let k_state = TempDir::new("conv_ks");
    let k_page = build_page(&[make_stroke(0, 1, 1.0, &[(100.0, 100.0), (200.0, 200.0)])]);
    write_file(k.path(), "notebooks/nbk/notebook.ini", &nb_ini("Kindle", "1", 2));
    write_file(k.path(), "notebooks/nbk/p1.qpg", &k_page);
    let res = sync_run(&drive, test_creds(), &default_opts(k.path(), k_state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(SyncState::load(k_state.path()).folder_id, newer);

    let older = drive.put_duplicate_root("2025-01-01T00:00:00Z");

    let p = TempDir::new("conv_p");
    let p_state = TempDir::new("conv_ps");
    let p_page = build_page(&[make_stroke(0, 2, 1.0, &[(300.0, 300.0), (400.0, 400.0)])]);
    write_file(p.path(), "notebooks/nbp/notebook.ini", &nb_ini("Phone", "1", 2));
    write_file(p.path(), "notebooks/nbp/p1.qpg", &p_page);

    for _ in 0..2 {
        for (root, state, device) in [(&p, &p_state, "phone"), (&k, &k_state, "kindle")] {
            let res = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), device));
            assert_eq!(res.error, None);
            assert_eq!(res.trashed, 0, "moving folders never trashes anything ({device})");
            assert_eq!(res.conflicts, 0);
            assert_eq!(SyncState::load(state.path()).folder_id, older, "{device}");
        }
    }
    for root in [&p, &k] {
        assert_eq!(fs::read(root.path().join("notebooks/nbk/p1.qpg")).unwrap(), k_page);
        assert_eq!(fs::read(root.path().join("notebooks/nbp/p1.qpg")).unwrap(), p_page);
    }
}

#[test]
fn replaced_drive_folder_never_trashes_local_files() {
    // Another account, another OAuth client (drive.file scope) or a removed "Grimoire Sync"
    // folder gives an empty tree with another folder id: that is not "everything was deleted".
    let (_old_drive, root, state, p1, p2) = set_aside_fixture("folder");
    let mut st = SyncState::load(state.path());
    st.folder_id = "a-folder-from-another-sign-in".to_string();
    st.save(state.path()).expect("save state");

    let new_drive = FakeDrive::new();
    let res = sync_run(&new_drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(res.error, None);
    assert_eq!(res.trashed, 0);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2);
    assert_eq!(new_drive.file("notebooks/nb1/p1.qpg"), Some(p1));
    assert_eq!(new_drive.file("notebooks/nb1/p2.qpg"), Some(p2));
}

#[test]
fn deferred_big_files_name_their_notebooks() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("def_a");
    let state_a = TempDir::new("def_sa");
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Notes", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    write_file(root_a.path(), "notebooks/nb1/bg/1.png", &vec![7u8; 5 * 1024 * 1024 + 1]);
    let res = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "kindle"));
    assert_eq!(res.error, None);

    let root_b = TempDir::new("def_b");
    let state_b = TempDir::new("def_sb");
    let mut o = default_opts(root_b.path(), state_b.path(), "phone");
    o.big_files_ok = false;
    let res = sync_run(&drive, test_creds(), &o);
    assert_eq!(res.error, None);
    assert_eq!(res.deferred_big, 1);
    assert_eq!(res.deferred_notebooks, vec!["nb1".to_string()]);
}

#[test]
fn sync_run_keeps_the_md5_cache_in_the_state_dir() {
    use grimoire::gsync_state::{scan_local_cached, Md5Cache};
    let drive = FakeDrive::new();
    let root = TempDir::new("md5run");
    let state = TempDir::new("md5run_s");
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("N", "1", 2));
    write_file(root.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    for rel in ["notebooks/nb1/notebook.ini", "notebooks/nb1/p1.qpg"] {
        set_mtime_ago(&root.path().join(rel), 60);
    }
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r.error, None);

    let mut cache = Md5Cache::load(state.path());
    scan_local_cached(root.path(), &mut cache).expect("scan");
    assert_eq!(cache.hashed(), 0, "the run left a usable cache");
}

fn set_mtime_ago(p: &Path, secs: u64) {
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    fs::File::options()
        .write(true)
        .open(p)
        .expect("open for mtime")
        .set_modified(t)
        .expect("set mtime");
}

#[test]
fn gate_mismatch_drops_the_cached_md5() {
    // A cache entry that is wrong must not block the file for ever: the write gate notices and the
    // entry goes, so the next run hashes again.
    use grimoire::gsync_state::MD5_CACHE_FILE;
    use grimoire::md5::md5_of;
    let drive = FakeDrive::new();
    let root = TempDir::new("md5gate");
    let state = TempDir::new("md5gate_s");
    let base = make_stroke(0, 1, 1.0, &[(1.0, 1.0), (2.0, 2.0)]);
    let mine = make_stroke(0, 2, 1.0, &[(3.0, 3.0), (4.0, 4.0)]);
    let theirs = make_stroke(0, 3, 1.0, &[(5.0, 5.0), (6.0, 6.0)]);
    let p_base = build_page(&[base.clone()]);
    let rel = "notebooks/nb1/p1.qpg";
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("N", "1", 2));
    write_file(root.path(), rel, &p_base);
    let opts = default_opts(root.path(), state.path(), "kindle");
    assert_eq!(sync_run(&drive, test_creds(), &opts).error, None);

    // A local edit of the same size, then a cache that still claims the old bytes.
    let p_mine = build_page(&[mine.clone()]);
    assert_eq!(p_mine.len(), p_base.len());
    write_file(root.path(), rel, &p_mine);
    set_mtime_ago(&root.path().join(rel), 60);
    assert!(forge_cached_md5(
        &state.path().join(MD5_CACHE_FILE),
        rel,
        &root.path().join(rel),
        &md5_of(&p_base),
    ));
    drive.put_file(rel, &build_page(&[base.clone(), theirs.clone()]));

    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_changed, 1, "the gate saw other bytes than the plan did");
    assert_eq!(fs::read(root.path().join(rel)).unwrap(), p_mine);

    let r2 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r2.error, None);
    assert_eq!(r2.skipped_changed, 0, "rehashed, not stuck");
    let on_drive: BTreeSet<u64> = [rel, "notebooks/nb1/p2.qpg"]
        .iter()
        .filter_map(|r| drive.file(r))
        .flat_map(|b| stroke_hashes(&b))
        .collect();
    assert!(on_drive.contains(&theirs.hash()));
    assert!(on_drive.contains(&mine.hash()), "my ink is kept");
}

/// Rewrites the cache file so that `rel`, as it is on disk now, carries `md5`.
fn forge_cached_md5(cache: &Path, rel: &str, file: &Path, md5: &str) -> bool {
    use grimoire::md5::md5_of;
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(file).unwrap();
    let line = format!(
        "{md5} {} {} {} {} {} {rel}",
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    );
    let text = fs::read_to_string(cache).unwrap_or_default();
    let mut body = String::new();
    for l in text.lines() {
        if l.starts_with("end ") || l.ends_with(&format!(" {rel}")) {
            continue;
        }
        body.push_str(l);
        body.push('\n');
    }
    body.push_str(&line);
    body.push('\n');
    let end = format!("end {}\n", md5_of(body.as_bytes()));
    fs::write(cache, body + &end).is_ok()
}

// ---- notebook-local errors (E3) ----

/// The fake Drive with every request about the files in `bad` failing.
struct FailingHttp<'a> {
    inner: &'a FakeDrive,
    bad: Vec<String>,
    how: Failure,
}

#[derive(Clone, Copy)]
enum Failure {
    Status(u16, &'static str),
    Net,
    /// curl ran out of time (exit 28): every request for the id.
    Timeout,
    /// curl ran out of time while bytes moved: only downloads and uploads of the id.
    TransferTimeout,
}

impl grimoire::gsync_http::Http for FailingHttp<'_> {
    fn call(
        &self,
        r: &grimoire::gsync_http::HttpReq,
    ) -> Result<grimoire::gsync_http::HttpResp, grimoire::net_curl::NetError> {
        let hit = self.bad.iter().any(|id| {
            r.url.contains(&format!("/files/{id}?")) || r.url.ends_with(&format!("/files/{id}"))
        });
        let transfer = r.url.contains("alt=media") || r.url.contains("uploadType=");
        if !hit || (matches!(self.how, Failure::TransferTimeout) && !transfer) {
            return self.inner.call(r);
        }
        match self.how {
            Failure::Status(status, body) => Ok(grimoire::gsync_http::HttpResp {
                status,
                body: body.as_bytes().to_vec(),
                headers: Vec::new(),
            }),
            Failure::Net => Err(grimoire::net_curl::NetError::NoNetwork),
            Failure::Timeout | Failure::TransferTimeout => {
                Err(grimoire::net_curl::NetError::Timeout)
            }
        }
    }
}

/// Three notebooks of two pages on Drive, seeded by one device.
fn three_notebooks_on_drive() -> FakeDrive {
    let drive = FakeDrive::new();
    let root = TempDir::new("e3_seed");
    let state = TempDir::new("e3_seed_s");
    for nb in ["nb1", "nb2", "nb3"] {
        write_file(root.path(), &format!("notebooks/{nb}/notebook.ini"), &nb_ini(nb, "1,2", 3));
        for pid in [1u32, 2] {
            let s = make_stroke(0, pid, 1.0, &[(1.0, 1.0), (pid as f32 * 9.0, 9.0)]);
            write_file(root.path(), &format!("notebooks/{nb}/p{pid}.qpg"), &build_page(&[s]));
        }
    }
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r.error, None);
    drive
}

#[test]
fn one_failing_notebook_does_not_block_others() {
    let drive = three_notebooks_on_drive();
    let root = TempDir::new("e3_b");
    let state = TempDir::new("e3_b_s");
    let http = FailingHttp {
        inner: &drive,
        bad: drive.files_at("notebooks/nb1/p2.qpg"),
        how: Failure::Status(500, "{\"error\":{\"code\":500}}"),
    };
    let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!(r.error, None);
    assert_eq!(r.failed_notebooks.len(), 1, "{:?}", r.failed_notebooks);
    assert_eq!(r.failed_notebooks[0].0, "nb1");
    assert!(r.failed_notebooks[0].1.contains("500"), "{:?}", r.failed_notebooks);
    for nb in ["nb2", "nb3"] {
        assert!(root.path().join(format!("notebooks/{nb}/notebook.ini")).is_file(), "{nb}");
        assert!(root.path().join(format!("notebooks/{nb}/p2.qpg")).is_file(), "{nb}");
    }
    assert!(!root.path().join("notebooks/nb1/notebook.ini").exists(), "ini only after its pages");
    // What nb1 did commit is in the saved state.
    let st = SyncState::load(state.path());
    assert!(st.files.contains_key("notebooks/nb1/p1.qpg"));
    assert!(!st.files.contains_key("notebooks/nb1/p2.qpg"));

    let r2 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!((r2.error, r2.failed_notebooks.len(), r2.conflicts), (None, 0, 0));
    assert!(root.path().join("notebooks/nb1/notebook.ini").is_file());
}

#[test]
fn local_io_error_in_one_notebook_does_not_block_others() {
    use std::os::unix::fs::PermissionsExt;
    let drive = three_notebooks_on_drive();
    let root = TempDir::new("e3_io");
    let state = TempDir::new("e3_io_s");
    let nb1 = root.path().join("notebooks/nb1");
    fs::create_dir_all(&nb1).unwrap();
    fs::set_permissions(&nb1, fs::Permissions::from_mode(0o500)).unwrap();
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    fs::set_permissions(&nb1, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(r.error, None);
    assert_eq!(r.failed_notebooks.len(), 1, "{:?}", r.failed_notebooks);
    assert_eq!(r.failed_notebooks[0].0, "nb1");
    assert!(root.path().join("notebooks/nb3/p2.qpg").is_file());
}

#[test]
fn global_error_still_stops_run() {
    use grimoire::gsync_drive::DriveError;
    for (how, want) in [
        (Failure::Net, DriveError::NoNetwork),
        (
            Failure::Status(403, "{\"error\":{\"errors\":[{\"reason\":\"storageQuotaExceeded\"}]}}"),
            DriveError::Quota,
        ),
        (Failure::Status(401, "{}"), DriveError::NeedsSignIn),
    ] {
        let drive = three_notebooks_on_drive();
        let root = TempDir::new("e3_global");
        let state = TempDir::new("e3_global_s");
        let http = FailingHttp {
            inner: &drive,
            bad: drive.files_at("notebooks/nb1/p2.qpg"),
            how,
        };
        let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "phone"));
        assert_eq!(r.error, Some(want));
        assert!(r.failed_notebooks.is_empty());
        assert!(!root.path().join("notebooks/nb2").exists(), "nothing after the error");
        // Progress up to it is saved.
        assert!(SyncState::load(state.path()).files.contains_key("notebooks/nb1/p1.qpg"));
    }
}

#[test]
fn transfer_timeout_fails_only_that_notebook() {
    // A download that runs out of time.
    let drive = three_notebooks_on_drive();
    let root = TempDir::new("to_dl");
    let state = TempDir::new("to_dl_s");
    let http = FailingHttp {
        inner: &drive,
        bad: drive.files_at("notebooks/nb1/p2.qpg"),
        how: Failure::TransferTimeout,
    };
    let opts = default_opts(root.path(), state.path(), "phone");
    let r = sync_run(&http, test_creds(), &opts);
    assert_eq!(r.error, None);
    assert_eq!(r.failed_notebooks.len(), 1, "{:?}", r.failed_notebooks);
    assert_eq!(r.failed_notebooks[0].0, "nb1");
    assert!(root.path().join("notebooks/nb3/p2.qpg").is_file());
    assert!(!root.path().join("notebooks/nb1/notebook.ini").exists());

    // And an upload.
    assert_eq!(sync_run(&drive, test_creds(), &opts).error, None);
    for nb in ["nb1", "nb2"] {
        let s = make_stroke(0, 7, 1.0, &[(3.0, 3.0), (40.0, 40.0)]);
        write_file(root.path(), &format!("notebooks/{nb}/p2.qpg"), &build_page(&[s]));
    }
    let before = drive.file("notebooks/nb1/p2.qpg");
    let r = sync_run(&http, test_creds(), &opts);
    assert_eq!(r.error, None);
    assert_eq!(r.failed_notebooks.len(), 1, "{:?}", r.failed_notebooks);
    assert_eq!(r.failed_notebooks[0].0, "nb1");
    assert_eq!(r.uploaded, 1, "nb2 still went up");
    assert_eq!(drive.file("notebooks/nb1/p2.qpg"), before);
}

#[test]
fn connect_failure_still_stops_run() {
    use grimoire::gsync_drive::DriveError;
    // No connection during a transfer, and time running out on anything that is not a transfer.
    for (rel, how) in [
        ("notebooks/nb1/p2.qpg", Failure::Net),
        ("sync.ini", Failure::Timeout),
    ] {
        let drive = three_notebooks_on_drive();
        let root = TempDir::new("to_conn");
        let state = TempDir::new("to_conn_s");
        let http = FailingHttp {
            inner: &drive,
            bad: drive.files_at(rel),
            how,
        };
        let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "phone"));
        assert_eq!(r.error, Some(DriveError::NoNetwork), "{rel}");
        assert!(r.failed_notebooks.is_empty());
        assert!(!root.path().join("notebooks/nb2").exists(), "nothing after the error");
    }
}

#[test]
fn repeatedly_timing_out_file_is_deferred() {
    let drive = three_notebooks_on_drive();
    let root = TempDir::new("slow");
    let state = TempDir::new("slow_s");
    let http = FailingHttp {
        inner: &drive,
        bad: drive.files_at("notebooks/nb1/p2.qpg"),
        how: Failure::TransferTimeout,
    };
    let page = root.path().join("notebooks/nb1/p2.qpg");
    let auto = default_opts(root.path(), state.path(), "phone");
    for run in 1..=2 {
        let r = sync_run(&http, test_creds(), &auto);
        assert_eq!((r.failed_notebooks.len(), r.deferred_big), (1, 0), "run {run}");
    }
    // Third run: left alone, the rest of its notebook goes through.
    let r = sync_run(&http, test_creds(), &auto);
    assert!(r.failed_notebooks.is_empty(), "{:?}", r.failed_notebooks);
    assert_eq!((r.error, r.deferred_big), (None, 1));
    assert_eq!(r.deferred_notebooks, ["nb1"]);
    assert!(root.path().join("notebooks/nb1/notebook.ini").is_file());
    assert!(!page.exists());

    // Neither "Sync now" on a metered network nor opening the notebook tries it.
    let mut metered = default_opts(root.path(), state.path(), "phone");
    metered.manual = true;
    metered.big_files_ok = false;
    let mut opened = default_opts(root.path(), state.path(), "phone");
    opened.only = Some("nb1");
    opened.big_files_ok = false;
    for opts in [&metered, &opened] {
        let r = sync_run(&http, test_creds(), opts);
        assert_eq!(r.deferred_big, 1);
        assert!(r.failed_notebooks.is_empty(), "{:?}", r.failed_notebooks);
    }

    // "Sync now" on Wi-Fi does.
    let mut now = default_opts(root.path(), state.path(), "phone");
    now.manual = true;
    let r = sync_run(&drive, test_creds(), &now);
    assert_eq!((r.downloaded, r.deferred_big), (1, 0));
    assert!(page.is_file());

    // The success ends the count: the next timeouts start from none, here for an upload.
    let edit = |seed| {
        let s = make_stroke(0, seed, 1.0, &[(3.0, 3.0), (40.0 + seed as f32, 40.0)]);
        write_file(root.path(), "notebooks/nb1/p2.qpg", &build_page(&[s]));
    };
    edit(11);
    assert_eq!(sync_run(&http, test_creds(), &auto).failed_notebooks.len(), 1);
    assert_eq!(sync_run(&drive, test_creds(), &auto).uploaded, 1);
    edit(12);
    assert_eq!(sync_run(&http, test_creds(), &auto).failed_notebooks.len(), 1);
    let r = sync_run(&http, test_creds(), &auto);
    assert_eq!((r.failed_notebooks.len(), r.deferred_big), (1, 0), "not two in a row yet");

    let before = drive.file("notebooks/nb1/p2.qpg");
    let local = fs::read(&page).unwrap();
    let r = sync_run(&http, test_creds(), &auto);
    assert!(r.failed_notebooks.is_empty(), "{:?}", r.failed_notebooks);
    assert_eq!((r.uploaded, r.deferred_big), (0, 1));
    assert_eq!(drive.file("notebooks/nb1/p2.qpg"), before);
    assert_eq!(fs::read(&page).unwrap(), local, "the ink stays");
    assert_eq!(sync_run(&drive, test_creds(), &now).uploaded, 1);
    assert_eq!(drive.file("notebooks/nb1/p2.qpg"), Some(local));
}

#[test]
fn a_held_back_new_page_survives_its_removal_on_the_other_device() {
    let drive = three_notebooks_on_drive();
    let (root_a, state_a) = (TempDir::new("held_a"), TempDir::new("held_a_s"));
    let (root_b, state_b) = (TempDir::new("held_b"), TempDir::new("held_b_s"));
    let a = default_opts(root_a.path(), state_a.path(), "phone");
    let b = default_opts(root_b.path(), state_b.path(), "tablet");
    assert_eq!(sync_run(&drive, test_creds(), &a).error, None);

    // A new page on A whose upload has timed out in two runs.
    let ink = build_page(&[make_stroke(0, 9, 1.0, &[(5.0, 5.0), (60.0, 60.0)])]);
    write_file(root_a.path(), "notebooks/nb1/p3.qpg", &ink);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("nb1", "1,2,3", 4));
    fs::write(state_a.path().join("slow.txt"), "2\tnotebooks/nb1/p3.qpg\n").unwrap();
    assert_eq!(sync_run(&drive, test_creds(), &a).deferred_big, 1);
    assert_eq!(drive.file("notebooks/nb1/p3.qpg"), None);

    // B sees it listed, without its file, and removes it.
    assert_eq!(sync_run(&drive, test_creds(), &b).error, None);
    write_file(root_b.path(), "notebooks/nb1/notebook.ini", &nb_ini("nb1", "1,2", 4));
    assert_eq!(sync_run(&drive, test_creds(), &b).error, None);

    for _ in 0..2 {
        assert_eq!(sync_run(&drive, test_creds(), &a).error, None);
        assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p3.qpg")).unwrap(), ink);
    }
    let mut now = default_opts(root_a.path(), state_a.path(), "phone");
    now.manual = true;
    assert_eq!(sync_run(&drive, test_creds(), &now).error, None);
    assert_eq!(drive.file("notebooks/nb1/p3.qpg"), Some(ink));
    let ini = fs::read_to_string(root_a.path().join("notebooks/nb1/notebook.ini")).unwrap();
    assert!(ini.contains("pages=1,2,3"), "{ini}");
}

#[test]
fn failing_root_file_does_not_block_notebooks() {
    use grimoire::gsync_drive::DriveError;
    let drive = three_notebooks_on_drive();
    drive.put_file("folders.ini", b"Work\n");
    let root = TempDir::new("e3_root");
    let state = TempDir::new("e3_root_s");
    let http = FailingHttp {
        inner: &drive,
        bad: drive.files_at("folders.ini"),
        how: Failure::Status(500, "{}"),
    };
    let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert!(matches!(r.error, Some(DriveError::Http(500, _))), "{:?}", r.error);
    assert!(root.path().join("notebooks/nb3/p2.qpg").is_file());
}

#[test]
fn failing_duplicate_holds_back_its_notebook_only() {
    let drive = three_notebooks_on_drive();
    drive.put_duplicate("notebooks/nb1/p1.qpg", b"older", "2020-01-01T00:00:00Z");
    let root = TempDir::new("e3_dup");
    let state = TempDir::new("e3_dup_s");
    let bad: Vec<String> = drive
        .files_at("notebooks/nb1/p1.qpg")
        .into_iter()
        .filter(|id| drive.file_by_id(id).as_deref() == Some(&b"older"[..]))
        .collect();
    assert_eq!(bad.len(), 1);
    let http = FailingHttp {
        inner: &drive,
        bad,
        how: Failure::Status(500, "{}"),
    };
    let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!(r.error, None);
    assert_eq!(r.failed_notebooks.len(), 1, "{:?}", r.failed_notebooks);
    assert_eq!(r.failed_notebooks[0].0, "nb1");
    assert!(!root.path().join("notebooks/nb1/notebook.ini").exists());
    assert!(root.path().join("notebooks/nb2/notebook.ini").is_file());
}

// ---- the cached root folder (E4) ----

/// A device that has synced one notebook: its Drive, root, state and Drive folder id.
fn synced_device(tag: &str) -> (FakeDrive, TempDir, TempDir, String) {
    let drive = FakeDrive::new();
    let root = TempDir::new(tag);
    let state = TempDir::new(&format!("{tag}_s"));
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("N", "1", 2));
    write_file(root.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r.error, None);
    let folder = SyncState::load(state.path()).folder_id;
    (drive, root, state, folder)
}

#[test]
fn empty_root_search_uses_valid_cached_folder() {
    let (drive, root, state, folder) = synced_device("e4_empty");
    drive.empty_next_root_search();
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r.error, None);
    assert_eq!((r.uploaded, r.downloaded, r.merged, r.trashed), (0, 0, 0, 0));
    assert_eq!(drive.folders_named("Grimoire Sync"), vec![folder.clone()], "no second folder");
    let st = SyncState::load(state.path());
    assert_eq!(st.folder_id, folder);
    assert!(st.files.contains_key("notebooks/nb1/p1.qpg"), "the base is kept");
}

#[test]
fn trashed_cached_folder_is_not_used() {
    let (drive, root, state, folder) = synced_device("e4_trash");
    drive.google_trash(&folder);
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r.error, None);
    let folders = drive.folders_named("Grimoire Sync");
    assert_eq!(folders.len(), 1);
    assert_ne!(folders[0], folder);
    assert_eq!(SyncState::load(state.path()).folder_id, folders[0]);
    assert_eq!((r.uploaded, r.trashed), (2, 0));
    assert!(root.path().join("notebooks/nb1/p1.qpg").is_file());
}

#[test]
fn moved_or_renamed_cached_folder_is_not_used() {
    for moved in [true, false] {
        let (drive, root, state, folder) = synced_device("e4_moved");
        if moved {
            drive.move_into_folder(&folder, "Old things");
        } else {
            drive.rename(&folder, "Grimoire Sync (old)");
        }
        drive.empty_next_root_search();
        let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
        assert_eq!(r.error, None, "moved={moved}");
        assert_ne!(SyncState::load(state.path()).folder_id, folder, "moved={moved}");
        assert_eq!(r.trashed, 0);
    }
}

#[test]
fn unchecked_cached_folder_never_creates_a_new_one() {
    use grimoire::gsync_drive::DriveError;
    let (drive, root, state, folder) = synced_device("e4_err");
    drive.empty_next_root_search();
    let http = FailingHttp {
        inner: &drive,
        bad: vec![folder.clone()],
        how: Failure::Status(503, "{}"),
    };
    let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert!(matches!(r.error, Some(DriveError::Http(503, _))), "{:?}", r.error);
    assert_eq!(drive.folders_named("Grimoire Sync"), vec![folder]);
}

#[test]
fn revive_survives_renumber() {
    // Here: page 2 is new. On Drive: the notebook was partly removed (notebook.ini and p1) while
    // another page 2 appeared. Reviving must outlive the re-plan that renumbering does.
    let drive = FakeDrive::new();
    let root = TempDir::new("m1");
    let state = TempDir::new("m1_s");
    let p1 = build_page(&[make_stroke(0, 1, 1.0, &[(1.0, 1.0), (2.0, 2.0)])]);
    let mine = build_page(&[make_stroke(0, 2, 1.0, &[(3.0, 3.0), (4.0, 4.0)])]);
    let theirs = build_page(&[make_stroke(0, 3, 1.0, &[(5.0, 5.0), (6.0, 6.0)])]);
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("N", "1", 2));
    write_file(root.path(), "notebooks/nb1/p1.qpg", &p1);
    let opts = default_opts(root.path(), state.path(), "kindle");
    assert_eq!(sync_run(&drive, test_creds(), &opts).error, None);

    for rel in ["notebooks/nb1/notebook.ini", "notebooks/nb1/p1.qpg"] {
        for id in drive.files_at(rel) {
            drive.google_trash(&id);
        }
    }
    drive.put_file("notebooks/nb1/p2.qpg", &theirs);
    write_file(root.path(), "notebooks/nb1/p2.qpg", &mine);
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("N", "1,2", 3));

    let r = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r.error, None);
    assert_eq!(r.failed_notebooks, vec![]);
    assert_eq!(r.trashed, 0, "nothing of a revived notebook goes to the trash");
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1);
    assert!(root.path().join("notebooks/nb1/notebook.ini").is_file());
    assert_eq!(drive.file("notebooks/nb1/p1.qpg"), Some(p1));
    assert!(drive.file("notebooks/nb1/notebook.ini").is_some());
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p3.qpg")).unwrap(), mine);
    assert_eq!(drive.file("notebooks/nb1/p3.qpg"), Some(mine));
    assert_eq!(fs::read(root.path().join("notebooks/nb1/p2.qpg")).unwrap(), theirs);
}

// ---- stored base text of list files (M2) ----

/// Two devices in step on one notebook with `nav.ini`, `links.ini` and a root `folders.ini`.
struct TwoDevices {
    drive: FakeDrive,
    a: TempDir,
    a_state: TempDir,
    b: TempDir,
    b_state: TempDir,
}

const NAV: &str = "notebooks/nb1/nav.ini";
const LINKS: &str = "notebooks/nb1/links.ini";

impl TwoDevices {
    fn new(tag: &str) -> Self {
        let d = TwoDevices {
            drive: FakeDrive::new(),
            a: TempDir::new(&format!("{tag}_a")),
            a_state: TempDir::new(&format!("{tag}_as")),
            b: TempDir::new(&format!("{tag}_b")),
            b_state: TempDir::new(&format!("{tag}_bs")),
        };
        write_file(d.a.path(), "notebooks/nb1/notebook.ini", &nb_ini("N", "1", 2));
        write_file(d.a.path(), "notebooks/nb1/p1.qpg", &build_page(&[]));
        write_file(d.a.path(), NAV, b"name.1=One\nname.2=Two\n");
        write_file(d.a.path(), LINKS, b"link.1=11,p1\nlink.1=22,p1\n");
        write_file(d.a.path(), "folders.ini", b"Work\nHome\n");
        d.sync_a();
        d.sync_b();
        d
    }

    fn sync_a(&self) {
        let r = sync_run(&self.drive, test_creds(), &default_opts(self.a.path(), self.a_state.path(), "kindle"));
        assert_eq!((r.error, r.failed_notebooks), (None, vec![]));
    }

    fn sync_b(&self) {
        let r = sync_run(&self.drive, test_creds(), &default_opts(self.b.path(), self.b_state.path(), "phone"));
        assert_eq!((r.error, r.failed_notebooks), (None, vec![]));
    }

    /// A syncs, then B (which merges), then A again: the text every side ends on.
    fn converge(&self, rel: &str) -> String {
        self.sync_a();
        self.sync_b();
        self.sync_a();
        let text = fs::read_to_string(self.b.path().join(rel)).unwrap();
        assert_eq!(fs::read_to_string(self.a.path().join(rel)).unwrap(), text, "{rel}");
        assert_eq!(self.drive.file(rel).as_deref(), Some(text.as_bytes()), "{rel}");
        text
    }
}

fn sorted_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_unstable();
    lines
}

#[test]
fn list_line_deleted_on_one_side_propagates() {
    let d = TwoDevices::new("m2_del");
    for rel in [NAV, LINKS, "folders.ini"] {
        assert!(d.b_state.path().join("base").join(rel).is_file(), "{rel}");
    }
    // B deletes a line of each; A adds one, so that every file has to merge.
    write_file(d.b.path(), NAV, b"name.1=One\n");
    write_file(d.b.path(), LINKS, b"link.1=11,p1\n");
    write_file(d.b.path(), "folders.ini", b"Work\n");
    write_file(d.a.path(), NAV, b"name.1=One\nname.2=Two\nname.3=Three\n");
    write_file(d.a.path(), LINKS, b"link.1=11,p1\nlink.1=22,p1\nlink.1=33,p1\n");
    write_file(d.a.path(), "folders.ini", b"Work\nHome\nPlay\n");

    assert_eq!(sorted_lines(&d.converge(NAV)), ["name.1=One", "name.3=Three"]);
    assert_eq!(sorted_lines(&d.converge(LINKS)), ["link.1=11,p1", "link.1=33,p1"]);
    assert_eq!(sorted_lines(&d.converge("folders.ini")), ["Play", "Work"]);
}

#[test]
fn keyed_line_changed_on_one_side_kept() {
    let d = TwoDevices::new("m2_keep");
    // B renames page 2; A only adds a name. Drive's old "Two" must not come back.
    write_file(d.b.path(), NAV, b"name.1=One\nname.2=Renamed\n");
    write_file(d.a.path(), NAV, b"name.1=One\nname.2=Two\nname.3=Three\n");
    assert_eq!(
        sorted_lines(&d.converge(NAV)),
        ["name.1=One", "name.2=Renamed", "name.3=Three"]
    );
}

#[test]
fn both_sides_changed_same_key_conflict_is_remote_wins_logged() {
    // The tie rule: a key changed on both sides since the base takes Drive's line (the engine
    // logs the key).
    let d = TwoDevices::new("m2_tie");
    write_file(d.a.path(), NAV, b"name.1=From A\nname.2=Two\n");
    write_file(d.b.path(), NAV, b"name.1=From B\nname.2=Two\n");
    assert_eq!(sorted_lines(&d.converge(NAV)), ["name.1=From A", "name.2=Two"]);
}

#[test]
fn missing_base_text_keeps_the_union() {
    // State from before base texts were stored: nothing is taken as deleted.
    let d = TwoDevices::new("m2_old");
    fs::remove_dir_all(d.b_state.path().join("base")).unwrap();
    write_file(d.b.path(), NAV, b"name.1=One\n");
    write_file(d.a.path(), NAV, b"name.1=One\nname.2=Two\nname.3=Three\n");
    assert_eq!(
        sorted_lines(&d.converge(NAV)),
        ["name.1=One", "name.2=Two", "name.3=Three"]
    );
    // A run with nothing to do stores them again.
    fs::remove_dir_all(d.b_state.path().join("base")).unwrap();
    d.sync_b();
    assert!(d.b_state.path().join("base").join(NAV).is_file());
    assert!(d.b_state.path().join("base/folders.ini").is_file());
}

// ---- root files changed mid-run (M3) ----

/// The fake Drive, running `f` once when the content of file `id` is fetched: something that
/// happens on this device in the middle of a run.
struct OnDownload<'a, F: Fn() + Send> {
    inner: &'a FakeDrive,
    id: String,
    f: std::sync::Mutex<Option<F>>,
}

impl<F: Fn() + Send> grimoire::gsync_http::Http for OnDownload<'_, F> {
    fn call(
        &self,
        r: &grimoire::gsync_http::HttpReq,
    ) -> Result<grimoire::gsync_http::HttpResp, grimoire::net_curl::NetError> {
        let res = self.inner.call(r);
        if r.url.contains(&format!("/files/{}?alt=media", self.id)) {
            if let Some(f) = self.f.lock().unwrap().take() {
                f();
            }
        }
        res
    }
}

#[test]
fn folders_ini_changed_mid_run_not_overwritten() {
    for merge in [false, true] {
        let d = TwoDevices::new(if merge { "m3_merge" } else { "m3_dl" });
        write_file(d.a.path(), "folders.ini", b"Work\nHome\nFrom A\n");
        d.sync_a();
        let path = d.b.path().join("folders.ini");
        if merge {
            fs::write(&path, b"Work\nHome\nFrom B\n").unwrap();
        }
        let during = path.clone();
        let http = OnDownload {
            inner: &d.drive,
            id: d.drive.files_at("folders.ini")[0].clone(),
            f: std::sync::Mutex::new(Some(move || {
                fs::write(&during, b"Work\nHome\nMade mid-run\n").unwrap();
            })),
        };
        let r = sync_run(&http, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "phone"));
        assert_eq!(r.error, None, "merge={merge}");
        assert_eq!(r.skipped_changed, 1, "merge={merge}");
        assert_eq!(fs::read(&path).unwrap(), b"Work\nHome\nMade mid-run\n", "merge={merge}");

        // The next run merges both.
        let text = d.converge("folders.ini");
        assert!(text.contains("From A") && text.contains("Made mid-run"), "{text}");
    }
}

#[test]
fn folders_ini_made_mid_run_is_not_replaced_by_the_download() {
    let drive = FakeDrive::new();
    let id = drive.put_file("folders.ini", b"On Drive\n");
    let root = TempDir::new("m3_new");
    let state = TempDir::new("m3_new_s");
    let path = root.path().join("folders.ini");
    let during = path.clone();
    let http = OnDownload {
        inner: &drive,
        id,
        f: std::sync::Mutex::new(Some(move || fs::write(&during, b"Here\n").unwrap())),
    };
    let r = sync_run(&http, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!((r.error, r.skipped_changed, r.downloaded), (None, 1, 0));
    assert_eq!(fs::read(&path).unwrap(), b"Here\n");
}

#[test]
fn prune_uses_drive_created_time_not_local_clock() {
    let drive = FakeDrive::new();
    // Folder name, then when Drive made it.
    let folders = [
        ("2020-01-01", "2026-12-20T10:00:00Z"), // old name, young folder
        ("2099-01-01", "2026-11-01T10:00:00.123Z"), // future name (a fast clock), old folder
        ("2026-12-01", "2026-12-01T00:00:00Z"), // 25 days
        ("2026-11-26", "2026-11-26T00:00:00Z"), // exactly 30 days
    ];
    for (day, _) in folders {
        drive.put_file(&format!("trash/{day}/notebooks/x/p1.qpg"), b"x");
    }
    for (day, created) in folders {
        drive.set_created_time(&format!("trash/{day}"), created);
    }
    drive.set_server_time("2026-12-26T00:00:00Z");
    let root = TempDir::new("m4");
    let state = TempDir::new("m4_s");
    // This device's clock is decades ahead.
    let mut opts = default_opts(root.path(), state.path(), "kindle");
    opts.today = "2099-06-01";
    assert_eq!(sync_run(&drive, test_creds(), &opts).error, None);

    assert!(!drive.folder_exists("trash/2099-01-01"), "old on Drive");
    for day in ["2020-01-01", "2026-12-01", "2026-11-26"] {
        assert!(drive.folder_exists(&format!("trash/{day}")), "{day}");
    }
}

#[test]
fn prune_deletes_nothing_without_the_server_time() {
    let drive = FakeDrive::new();
    drive.put_file("trash/2020-01-01/notebooks/x/p1.qpg", b"x");
    drive.set_created_time("trash/2020-01-01", "2020-01-01T00:00:00Z");
    drive.omit_date_header();
    let root = TempDir::new("m4_nodate");
    let state = TempDir::new("m4_nodate_s");
    let r = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r.error, None);
    assert!(drive.folder_exists("trash/2020-01-01"));
}

// ---- Phase 1: fast sync (changes.list), bounded parallelism, and live progress ----

#[test]
fn fast_sync_zero_changes_skips_list_tree_and_ignores_unrelated_changes() {
    let drive = FakeDrive::new();
    let root = TempDir::new("fast_zero_r");
    let state = TempDir::new("fast_zero_s");

    write_file(root.path(), "folders.ini", b"Work\n");
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Diary", "1", 2));
    write_file(root.path(), "notebooks/nb1/p1.qpg", &build_page(&[make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]));

    // Run 1: initial upload (captures startPageToken before uploading).
    let r1 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!(r1.error, None);
    assert_eq!(r1.uploaded, 3);
    let st1 = SyncState::load(state.path());
    assert!(!st1.changes_token.is_empty());
    assert!(st1.folders.contains_key("notebooks"));
    assert!(st1.folders.contains_key("notebooks/nb1"));

    // Run 2: catches up token past Run 1's own uploads.
    let r2 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!(r2.error, None);
    assert_eq!((r2.uploaded, r2.downloaded), (0, 0));

    // Unrelated changes in My Drive outside `Grimoire Sync/` must be ignored.
    drive.put_unrelated_file("OtherDocument.docx", b"not grimoire");

    // Run 3: warm steady-state sync MUST take zero-change fast path!
    let calls_before = drive.calls().len();
    let r3 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "phone"));
    assert_eq!(r3.error, None);
    assert_eq!((r3.uploaded, r3.downloaded, r3.merged, r3.trashed), (0, 0, 0, 0));

    let calls_r3 = &drive.calls()[calls_before..];
    assert!(
        calls_r3.iter().any(|c| c.contains("/drive/v3/changes?")),
        "expected changes.list call, got: {calls_r3:?}"
    );
    assert!(
        !calls_r3.iter().any(|c| c.contains("sync.ini")),
        "zero-change fast path must not read sync.ini, got: {calls_r3:?}"
    );
    let non_root_list_calls: Vec<&String> = calls_r3
        .iter()
        .filter(|c| c.contains("/drive/v3/files?q=") && !c.contains("Grimoire%20Sync"))
        .collect();
    assert!(
        non_root_list_calls.is_empty(),
        "zero-change fast path must not list any subfolders, got: {non_root_list_calls:?}"
    );
    // Token + ensure_root_with_cached + changes.list = 3 HTTP calls (2 Drive API calls).
    assert_eq!(calls_r3.len(), 3, "expected exactly 3 HTTP calls on warm no-op sync: {calls_r3:?}");
}

#[test]
fn fast_sync_local_only_edit_uploads_without_list_tree() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("fast_local_a");
    let state_a = TempDir::new("fast_local_sa");
    let root_b = TempDir::new("fast_local_b");
    let state_b = TempDir::new("fast_local_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)]);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Sketch", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone()]));

    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone")).error, None);
    // Catch up token past Run 1's uploads.
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone")).error, None);

    // Local edits p1.qpg and adds p2.qpg in existing notebook nb1.
    let p1_v2 = build_page(&[s1, s2.clone()]);
    let p2_v1 = build_page(&[s2]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &p1_v2);
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &p2_v1);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Sketch", "1,2", 3));

    let calls_before = drive.calls().len();
    let r = sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone"));
    assert_eq!(r.error, None);
    assert_eq!(r.uploaded, 3);

    let calls = &drive.calls()[calls_before..];
    assert!(
        calls.iter().any(|c| c.contains("/drive/v3/changes?")),
        "expected changes.list call: {calls:?}"
    );
    // No folder listing queries for notebooks/nb1 or root tree!
    // (prune_trash may query for 'trash' folder once, which is fine — verify no notebooks folder listing.)
    let nb_folder_id = SyncState::load(state_a.path()).folders["notebooks/nb1"].clone();
    assert!(
        !calls.iter().any(|c| c.contains(&nb_folder_id) && c.contains("/drive/v3/files?q=")),
        "local-only fast path must not list_tree notebooks/nb1: {calls:?}"
    );
    assert!(
        !calls.iter().any(|c| c.contains("sync.ini")),
        "local-only fast path must skip sync.ini check: {calls:?}"
    );

    // Second device downloads everything cleanly.
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "kindle"));
    assert_eq!(rb.error, None);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(), p1_v2);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2_v1);
}

#[test]
fn fast_sync_relevant_remote_change_and_expired_token_fall_back_to_full_list() {
    let d = TwoDevices::new("fast_fallback");
    // Catch up B's changes_token so B is in steady state.
    d.sync_b();

    // 1. A adds a new notebook -> B's changes.list sees a relevant change under `notebooks` and falls back to full list.
    let p_new = build_page(&[make_stroke(0, 7, 1.0, &[(50.0, 50.0), (60.0, 60.0)])]);
    write_file(d.a.path(), "notebooks/nb2/notebook.ini", &nb_ini("Second", "1", 2));
    write_file(d.a.path(), "notebooks/nb2/p1.qpg", &p_new);
    d.sync_a();

    let rb = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "phone"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.downloaded, 2);
    assert_eq!(fs::read(d.b.path().join("notebooks/nb2/p1.qpg")).unwrap(), p_new);

    // 2. Expire all Drive changes tokens (HTTP 410) -> B falls back cleanly and saves a fresh token.
    d.drive.expire_changes_tokens();
    let rb_expired = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "phone"));
    assert_eq!(rb_expired.error, None);
    let st_fresh = SyncState::load(d.b_state.path());
    assert!(!st_fresh.changes_token.is_empty());

    // Subsequent run uses the fresh token on the fast path.
    let calls_before = d.drive.calls().len();
    let rb_fast = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "phone"));
    assert_eq!(rb_fast.error, None);
    let calls_fast = &d.drive.calls()[calls_before..];
    assert_eq!(calls_fast.len(), 3, "expected fast path after 410 recovery: {calls_fast:?}");
}

#[test]
fn changes_token_does_not_advance_on_busy_deferred_or_only() {
    let d = TwoDevices::new("tok_guard");
    d.sync_b();
    let tok_steady = SyncState::load(d.b_state.path()).changes_token;
    assert!(!tok_steady.is_empty());

    // A updates nb1 and creates nb2 with a >5 MiB attachment.
    let p1_new = build_page(&[make_stroke(0, 9, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]);
    write_file(d.a.path(), "notebooks/nb1/p1.qpg", &p1_new);
    write_file(d.a.path(), "notebooks/nb2/notebook.ini", &nb_ini("BigNB", "1", 2));
    write_file(d.a.path(), "notebooks/nb2/p1.qpg", &p1_new);
    let big_blob = vec![0xABu8; 5 * 1024 * 1024 + 128];
    write_file(d.a.path(), "notebooks/nb2/bg/000001.png", &big_blob);
    d.sync_a();

    // 1. Run with `only = Some("nb1")` -> nb1 syncs, but changes_token must NOT advance so nb2 is not missed.
    let mut opts_only = default_opts(d.b.path(), d.b_state.path(), "phone");
    opts_only.only = Some("nb1");
    let r_only = sync_run(&d.drive, test_creds(), &opts_only);
    assert_eq!(r_only.error, None);
    assert_eq!(SyncState::load(d.b_state.path()).changes_token, tok_steady);

    // 2. Run with `nb2` busy -> skipped_busy == 1, changes_token must NOT advance.
    let busy = vec!["nb2".to_string()];
    let mut opts_busy = default_opts(d.b.path(), d.b_state.path(), "phone");
    opts_busy.busy = &busy;
    let r_busy = sync_run(&d.drive, test_creds(), &opts_busy);
    assert_eq!(r_busy.error, None);
    assert_eq!(r_busy.skipped_busy, 1);
    assert_eq!(SyncState::load(d.b_state.path()).changes_token, tok_steady);

    // 3. Run with `big_files_ok = false` -> big file deferred (deferred_big == 1), changes_token must NOT advance.
    let mut opts_nobig = default_opts(d.b.path(), d.b_state.path(), "phone");
    opts_nobig.big_files_ok = false;
    let r_nobig = sync_run(&d.drive, test_creds(), &opts_nobig);
    assert_eq!(r_nobig.error, None);
    assert_eq!(r_nobig.deferred_big, 1);
    assert_eq!(SyncState::load(d.b_state.path()).changes_token, tok_steady);

    // 4. Full run with `big_files_ok = true` -> downloads the deferred big file and advances token!
    let r_full = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "phone"));
    assert_eq!(r_full.error, None);
    assert_eq!(r_full.deferred_big, 0);
    assert_eq!(r_full.downloaded, 1);
    assert_eq!(fs::read(d.b.path().join("notebooks/nb2/bg/000001.png")).unwrap(), big_blob);
    let tok_after = SyncState::load(d.b_state.path()).changes_token;
    assert_ne!(tok_after, tok_steady);
}

#[test]
fn parallel_uploads_and_downloads_overlap_and_preserve_atomicity() {
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    struct SlowTransferHttp<'a> {
        inner: &'a FakeDrive,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        max_conc: usize,
    }
    impl grimoire::gsync_http::Http for SlowTransferHttp<'_> {
        fn call(
            &self,
            r: &grimoire::gsync_http::HttpReq,
        ) -> Result<grimoire::gsync_http::HttpResp, grimoire::net_curl::NetError> {
            let is_transfer = r.url.contains("alt=media") || r.url.contains("uploadType=");
            if is_transfer {
                let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(20));
            }
            let res = self.inner.call(r);
            if is_transfer {
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
            }
            res
        }
        fn max_concurrency(&self) -> usize {
            self.max_conc
        }
    }

    let drive = FakeDrive::new();
    let root_a = TempDir::new("par_a");
    let state_a = TempDir::new("par_sa");
    let root_b = TempDir::new("par_b");
    let state_b = TempDir::new("par_sb");

    let pages_csv = (1..=10).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Parallel Book", &pages_csv, 11));
    for i in 1..=10 {
        let p = build_page(&[make_stroke(0, i, 1.0, &[(i as f32 * 10.0, 10.0), (20.0, 20.0)])]);
        write_file(root_a.path(), &format!("notebooks/nb1/p{i}.qpg"), &p);
    }
    for i in 1..=3 {
        write_file(root_a.path(), &format!("notebooks/nb1/bg/{i:06}.png"), format!("png-{i}").as_bytes());
    }

    // Parallel upload using explicit `concurrency: 4`.
    let http_up = SlowTransferHttp {
        inner: &drive,
        in_flight: AtomicUsize::new(0),
        max_in_flight: AtomicUsize::new(0),
        max_conc: 1,
    };
    let mut opts_a = default_opts(root_a.path(), state_a.path(), "phone");
    opts_a.concurrency = 4;
    let ra = sync_run(&http_up, test_creds(), &opts_a);
    assert_eq!(ra.error, None);
    assert_eq!(ra.uploaded, 14);
    assert!(
        http_up.max_in_flight.load(Ordering::SeqCst) > 1,
        "expected concurrent uploads with concurrency=4"
    );
    // Parent folders must never be duplicated by concurrent uploads.
    assert_eq!(drive.folders_named("notebooks").len(), 1);
    assert_eq!(drive.folders_named("nb1").len(), 1);
    assert_eq!(drive.folders_named("bg").len(), 1);

    // Parallel download using `concurrency: 0` (inherits `http.max_concurrency() == 4`).
    let http_dl = SlowTransferHttp {
        inner: &drive,
        in_flight: AtomicUsize::new(0),
        max_in_flight: AtomicUsize::new(0),
        max_conc: 4,
    };
    let mut opts_b = default_opts(root_b.path(), state_b.path(), "kindle");
    opts_b.concurrency = 0;
    let rb = sync_run(&http_dl, test_creds(), &opts_b);
    assert_eq!(rb.error, None);
    assert_eq!(rb.downloaded, 14);
    assert!(
        http_dl.max_in_flight.load(Ordering::SeqCst) > 1,
        "expected concurrent downloads with concurrency=0 and http.max_concurrency()=4"
    );

    for i in 1..=10 {
        assert_eq!(
            fs::read(root_b.path().join(format!("notebooks/nb1/p{i}.qpg"))).unwrap(),
            fs::read(root_a.path().join(format!("notebooks/nb1/p{i}.qpg"))).unwrap()
        );
    }
    for i in 1..=3 {
        assert_eq!(
            fs::read(root_b.path().join(format!("notebooks/nb1/bg/{i:06}.png"))).unwrap(),
            format!("png-{i}").as_bytes()
        );
    }
}

#[test]
fn parallel_upload_race_falls_back_to_merge() {
    let drive = FakeDrive::new();
    let root = TempDir::new("par_race_r");
    let state = TempDir::new("par_race_s");

    let s_base = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s_local = make_stroke(0, 2, 1.0, &[(30.0, 30.0), (40.0, 40.0)]);
    let s_racer = make_stroke(0, 3, 1.0, &[(50.0, 50.0), (60.0, 60.0)]);

    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("RacePar", "1,2,3", 4));
    for i in 1..=3 {
        write_file(root.path(), &format!("notebooks/nb1/p{i}.qpg"), &build_page(&[s_base.clone()]));
    }
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "phone")).error, None);

    // Edit all 3 pages locally and inject a racing upload on p2.
    for i in 1..=3 {
        write_file(
            root.path(),
            &format!("notebooks/nb1/p{i}.qpg"),
            &build_page(&[s_base.clone(), s_local.clone()]),
        );
    }
    drive.race_after_next_upload(
        "notebooks/nb1/p2.qpg",
        build_page(&[s_base.clone(), s_racer.clone()]),
    );

    let mut opts = default_opts(root.path(), state.path(), "phone");
    opts.concurrency = 3;
    let r = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r.error, None);
    assert_eq!(r.conflicts, 0);

    let p2_final = fs::read(root.path().join("notebooks/nb1/p2.qpg")).unwrap();
    assert_eq!(drive.file("notebooks/nb1/p2.qpg").as_deref(), Some(p2_final.as_slice()));
    let hashes: BTreeSet<u64> = stroke_hashes(&p2_final).into_iter().collect();
    assert_eq!(hashes.len(), 3, "parallel upload race must merge all 3 strokes");
    assert!(hashes.contains(&s_base.hash()));
    assert!(hashes.contains(&s_local.hash()));
    assert!(hashes.contains(&s_racer.hash()));
}

#[test]
fn parallel_download_busy_gate_cancels_cleanly_and_resumes() {
    use std::sync::atomic::AtomicUsize;

    struct BusyAfterTwoGate {
        writes: AtomicUsize,
    }
    impl WriteGate for BusyAfterTwoGate {
        fn is_busy(&self, _nb_id: &str) -> bool {
            false
        }
        fn write(
            &self,
            _nb_id: &str,
            commit: &mut dyn FnMut() -> std::io::Result<()>,
        ) -> std::io::Result<bool> {
            let n = self.writes.fetch_add(1, Ordering::SeqCst);
            if n >= 2 {
                return Ok(false);
            }
            commit()?;
            Ok(true)
        }
    }

    let drive = FakeDrive::new();
    let pages_csv = (1..=8).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("BusyPar", &pages_csv, 9));
    for i in 1..=8 {
        drive.put_file(
            &format!("notebooks/nb1/p{i}.qpg"),
            &build_page(&[make_stroke(0, i, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]),
        );
    }

    let root = TempDir::new("par_busy_r");
    let state = TempDir::new("par_busy_s");
    let gate = BusyAfterTwoGate {
        writes: AtomicUsize::new(0),
    };
    let mut opts = default_opts(root.path(), state.path(), "phone");
    opts.concurrency = 4;
    opts.gate = Some(&gate);

    let r1 = sync_run(&drive, test_creds(), &opts);
    assert_eq!(r1.error, None);
    assert_eq!(r1.skipped_busy, 1);
    assert_eq!(r1.downloaded, 2);
    // Changes token must NOT be persisted while a notebook was skipped busy.
    assert!(SyncState::load(state.path()).changes_token.is_empty());

    // No stray `.gsync-*.tmp` files left in notebooks/nb1.
    let nb_dir = root.path().join("notebooks/nb1");
    for entry in fs::read_dir(&nb_dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".tmp"), "stray temp file left behind: {name}");
    }

    // Resume without busy gate -> remaining 6 pages + notebook.ini download cleanly.
    let mut opts2 = default_opts(root.path(), state.path(), "phone");
    opts2.concurrency = 4;
    let r2 = sync_run(&drive, test_creds(), &opts2);
    assert_eq!(r2.error, None);
    assert_eq!(r2.skipped_busy, 0);
    assert_eq!(r2.downloaded, 7);
    for i in 1..=8 {
        assert!(nb_dir.join(format!("p{i}.qpg")).is_file());
    }
    assert!(nb_dir.join("notebook.ini").is_file());
}

#[test]
fn sync_progress_callback_reports_phases_and_friendly_notebook_names() {
    use grimoire::gsync_run::{SyncPhase, SyncProgress};
    use std::sync::Mutex;

    let drive = FakeDrive::new();
    let root_a = TempDir::new("prog_a");
    let state_a = TempDir::new("prog_sa");
    let root_b = TempDir::new("prog_b");
    let state_b = TempDir::new("prog_sb");

    write_file(root_a.path(), "folders.ini", b"Work\n");
    write_file(root_a.path(), "notebooks/nb_id_1/notebook.ini", &nb_ini("Field Notes", "1,2,3", 4));
    for i in 1..=3 {
        write_file(
            root_a.path(),
            &format!("notebooks/nb_id_1/p{i}.qpg"),
            &build_page(&[make_stroke(0, i, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]),
        );
    }

    // 1. Upload progress events on A.
    let up_events: Mutex<Vec<SyncProgress>> = Mutex::new(Vec::new());
    let up_cb = |p: &SyncProgress| up_events.lock().unwrap().push(p.clone());
    let mut opts_a = default_opts(root_a.path(), state_a.path(), "phone");
    opts_a.concurrency = 3;
    opts_a.progress = Some(&up_cb);
    let ra = sync_run(&drive, test_creds(), &opts_a);
    assert_eq!(ra.error, None);
    assert_eq!(ra.uploaded, 5);

    let uev = up_events.into_inner().unwrap();
    assert_eq!(uev.first().map(|p| p.phase), Some(SyncPhase::CheckingDrive));
    assert!(uev.iter().any(|p| p.phase == SyncPhase::ListingDrive));
    assert!(uev.iter().any(|p| p.phase == SyncPhase::ScanningLocal));
    assert_eq!(uev.last().map(|p| p.phase), Some(SyncPhase::Finalizing));
    let ul_only: Vec<&SyncProgress> = uev.iter().filter(|p| p.phase == SyncPhase::Uploading).collect();
    assert_eq!(ul_only.len(), 5);
    assert!(ul_only.iter().any(|p| p.nb_name == "Field Notes"), "expected friendly notebook name: {ul_only:?}");
    for (i, p) in ul_only.iter().enumerate() {
        assert_eq!(p.done, (i + 1) as u32);
        assert!(p.done <= p.total);
    }

    // 2. Download progress events on B (friendly name read from remote notebook.ini!).
    let dl_events: Mutex<Vec<SyncProgress>> = Mutex::new(Vec::new());
    let dl_cb = |p: &SyncProgress| dl_events.lock().unwrap().push(p.clone());
    let mut opts_b = default_opts(root_b.path(), state_b.path(), "kindle");
    opts_b.concurrency = 3;
    opts_b.progress = Some(&dl_cb);
    let rb = sync_run(&drive, test_creds(), &opts_b);
    assert_eq!(rb.error, None);
    assert_eq!(rb.downloaded, 5);

    let dev = dl_events.into_inner().unwrap();
    let dl_only: Vec<&SyncProgress> = dev.iter().filter(|p| p.phase == SyncPhase::Downloading).collect();
    assert_eq!(dl_only.len(), 5);
    assert!(
        dl_only.iter().any(|p| p.nb_name == "Field Notes"),
        "expected friendly notebook name on download: {dl_only:?}"
    );
    for (i, p) in dl_only.iter().enumerate() {
        assert_eq!(p.done, (i + 1) as u32);
        assert!(p.done <= p.total);
    }

    // 3. Zero-change fast-path progress events on B: CheckingDrive -> ScanningLocal -> Finalizing (no ListingDrive).
    let fast_events: Mutex<Vec<SyncProgress>> = Mutex::new(Vec::new());
    let fast_cb = |p: &SyncProgress| fast_events.lock().unwrap().push(p.clone());
    let mut opts_fast = default_opts(root_b.path(), state_b.path(), "kindle");
    opts_fast.progress = Some(&fast_cb);
    let rf = sync_run(&drive, test_creds(), &opts_fast);
    assert_eq!(rf.error, None);
    let phases: Vec<SyncPhase> = fast_events.into_inner().unwrap().into_iter().map(|p| p.phase).collect();
    assert_eq!(
        phases,
        vec![SyncPhase::CheckingDrive, SyncPhase::ScanningLocal, SyncPhase::Finalizing]
    );
}

#[test]
fn parallel_download_401_refreshes_once_and_completes() {
    use std::sync::atomic::AtomicBool;

    struct One401OnDownload<'a> {
        inner: &'a FakeDrive,
        fired: AtomicBool,
    }
    impl grimoire::gsync_http::Http for One401OnDownload<'_> {
        fn call(
            &self,
            r: &grimoire::gsync_http::HttpReq,
        ) -> Result<grimoire::gsync_http::HttpResp, grimoire::net_curl::NetError> {
            if r.url.contains("alt=media")
                && !self.fired.swap(true, Ordering::SeqCst)
            {
                return Ok(grimoire::gsync_http::HttpResp {
                    status: 401,
                    body: br#"{"error":{"code":401,"message":"Expired"}}"#.to_vec(),
                    headers: Vec::new(),
                });
            }
            self.inner.call(r)
        }
    }

    let drive = FakeDrive::new();
    let pages_csv = (1..=6).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    drive.put_file("notebooks/nb1/notebook.ini", &nb_ini("AuthPar", &pages_csv, 7));
    for i in 1..=6 {
        drive.put_file(
            &format!("notebooks/nb1/p{i}.qpg"),
            &build_page(&[make_stroke(0, i, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]),
        );
    }

    let root = TempDir::new("par_401_r");
    let state = TempDir::new("par_401_s");
    let http = One401OnDownload {
        inner: &drive,
        fired: AtomicBool::new(false),
    };
    let mut opts = default_opts(root.path(), state.path(), "phone");
    opts.concurrency = 4;
    let r = sync_run(&http, test_creds(), &opts);
    assert_eq!(r.error, None);
    assert_eq!(r.downloaded, 7);
    let token_calls = drive
        .calls()
        .iter()
        .filter(|c| c.starts_with("POST https://oauth2.googleapis.com/token"))
        .count();
    assert_eq!(token_calls, 2, "expected initial token + single refresh on 401");
}

#[test]
fn fast_sync_skips_self_echo_immediately_after_upload() {
    let drive = FakeDrive::new();
    let root = TempDir::new("self_echo_r");
    let state = TempDir::new("self_echo_s");

    write_file(root.path(), "folders.ini", b"Work\n");
    write_file(root.path(), "notebooks/nb1/notebook.ini", &nb_ini("Echo", "1", 2));
    write_file(
        root.path(),
        "notebooks/nb1/p1.qpg",
        &build_page(&[make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)])]),
    );

    // Run 1: initial upload (token was captured BEFORE these uploads).
    let r1 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r1.error, None);
    assert_eq!(r1.uploaded, 3);
    let tok1 = SyncState::load(state.path()).changes_token;
    assert!(!tok1.is_empty());

    // Run 2 immediately after Run 1: changes.list returns Run 1's own folder + 3 file uploads.
    // Must recognize them as self-echoes and finish on the 3-HTTP-call fast path!
    let calls_before = drive.calls().len();
    let r2 = sync_run(&drive, test_creds(), &default_opts(root.path(), state.path(), "kindle"));
    assert_eq!(r2.error, None);
    assert_eq!((r2.uploaded, r2.downloaded, r2.merged, r2.trashed), (0, 0, 0, 0));

    let calls_r2 = &drive.calls()[calls_before..];
    assert_eq!(
        calls_r2.len(),
        3,
        "Run 2 after own uploads must take 3-call fast path without list_tree: {calls_r2:?}"
    );
    assert!(calls_r2.iter().any(|c| c.contains("/drive/v3/changes?")));
    let tok2 = SyncState::load(state.path()).changes_token;
    assert_ne!(tok2, tok1, "changes_token should advance past self-echoed uploads");
}

#[test]
fn fast_sync_remote_single_file_edit_merge_and_delete_skip_list_tree() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("delta_a");
    let state_a = TempDir::new("delta_sa");
    let root_b = TempDir::new("delta_b");
    let state_b = TempDir::new("delta_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    let s2 = make_stroke(0, 2, 1.0, &[(40.0, 40.0), (60.0, 60.0)]);
    let s3 = make_stroke(0, 3, 1.0, &[(90.0, 90.0), (110.0, 110.0)]);

    for nb in ["nb1", "nb2", "nb3"] {
        write_file(root_a.path(), &format!("notebooks/{nb}/notebook.ini"), &nb_ini(nb, "1", 2));
        write_file(root_a.path(), &format!("notebooks/{nb}/p1.qpg"), &build_page(&[s1.clone()]));
    }
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "kindle")).error, None);

    // A edits nb1/p1.qpg, adds nb1/p2.qpg, and deletes nb2/p1.qpg.
    let p1_a = build_page(&[s1.clone(), s2.clone()]);
    let p2_a = build_page(&[s2.clone()]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &p1_a);
    write_file(root_a.path(), "notebooks/nb1/p2.qpg", &p2_a);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("nb1", "1,2", 3));
    fs::remove_file(root_a.path().join("notebooks/nb2/p1.qpg")).unwrap();
    write_file(root_a.path(), "notebooks/nb2/notebook.ini", &nb_ini("nb2", "", 2));
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone")).error, None);

    // B also concurrently edits nb1/p1.qpg (disjoint stroke s3) to verify 3-way merge on delta path!
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone(), s3.clone()]));

    let b_folders = SyncState::load(state_b.path()).folders;
    let calls_before = drive.calls().len();
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "kindle"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.conflicts, 0);

    let calls_b = &drive.calls()[calls_before..];
    assert!(calls_b.iter().any(|c| c.contains("/drive/v3/changes?")));
    assert!(!calls_b.iter().any(|c| c.contains("sync.ini")), "delta path must skip sync.ini: {calls_b:?}");
    for dir in ["notebooks", "notebooks/nb1", "notebooks/nb2", "notebooks/nb3"] {
        let fid = &b_folders[dir];
        assert!(
            !calls_b.iter().any(|c| c.contains(fid) && c.contains("/drive/v3/files?q=")),
            "delta path must not list folder {dir} ({fid}): {calls_b:?}"
        );
    }

    // Verify merged nb1/p1, downloaded nb1/p2, and deleted nb2/p1 on B.
    let p1_b = fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap();
    let hashes: BTreeSet<u64> = stroke_hashes(&p1_b).into_iter().collect();
    assert_eq!(hashes.len(), 3, "expected s1 + s2 + s3 after delta merge");
    assert!(hashes.contains(&s1.hash()) && hashes.contains(&s2.hash()) && hashes.contains(&s3.hash()));
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p2.qpg")).unwrap(), p2_a);
    assert!(!root_b.path().join("notebooks/nb2/p1.qpg").exists());
}

#[test]
fn fast_sync_new_remote_notebook_lists_only_new_subtree() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("sub_a");
    let state_a = TempDir::new("sub_sa");
    let root_b = TempDir::new("sub_b");
    let state_b = TempDir::new("sub_sb");

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (20.0, 20.0)]);
    for nb in ["nb1", "nb2"] {
        write_file(root_a.path(), &format!("notebooks/{nb}/notebook.ini"), &nb_ini(nb, "1", 2));
        write_file(root_a.path(), &format!("notebooks/{nb}/p1.qpg"), &build_page(&[s1.clone()]));
    }
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone")).error, None);
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "kindle")).error, None);

    // A creates brand-new notebook nb3 with a nested bg/ subfolder.
    let p_new = build_page(&[make_stroke(0, 5, 1.0, &[(50.0, 50.0), (80.0, 80.0)])]);
    write_file(root_a.path(), "notebooks/nb3/notebook.ini", &nb_ini("BrandNew", "1", 2));
    write_file(root_a.path(), "notebooks/nb3/p1.qpg", &p_new);
    write_file(root_a.path(), "notebooks/nb3/bg/000001.png", b"fakepng");
    assert_eq!(sync_run(&drive, test_creds(), &default_opts(root_a.path(), state_a.path(), "phone")).error, None);

    let b_folders_before = SyncState::load(state_b.path()).folders;
    let calls_before = drive.calls().len();
    let rb = sync_run(&drive, test_creds(), &default_opts(root_b.path(), state_b.path(), "kindle"));
    assert_eq!(rb.error, None);
    assert_eq!(rb.downloaded, 3);

    let calls_b = &drive.calls()[calls_before..];
    assert!(calls_b.iter().any(|c| c.contains("/drive/v3/changes?")));
    assert!(!calls_b.iter().any(|c| c.contains("sync.ini")), "subtree delta must skip sync.ini: {calls_b:?}");
    for existing_dir in ["notebooks", "notebooks/nb1", "notebooks/nb2"] {
        let fid = &b_folders_before[existing_dir];
        assert!(
            !calls_b.iter().any(|c| c.contains(fid) && c.contains("/drive/v3/files?q=")),
            "must NOT re-list existing folder {existing_dir} ({fid}): {calls_b:?}"
        );
    }

    assert_eq!(fs::read(root_b.path().join("notebooks/nb3/p1.qpg")).unwrap(), p_new);
    assert_eq!(fs::read(root_b.path().join("notebooks/nb3/bg/000001.png")).unwrap(), b"fakepng");
    let b_folders_after = SyncState::load(state_b.path()).folders;
    assert!(b_folders_after.contains_key("notebooks/nb3"));
    assert!(b_folders_after.contains_key("notebooks/nb3/bg"));
}

#[test]
fn fast_sync_fallbacks_on_duplicate_and_sync_ini_and_ignores_app_folder() {
    let d = TwoDevices::new("delta_fb");
    d.sync_b();

    // 1. Upload out-of-scope APK under `app/` -> B ignores it on 3-call fast path!
    d.drive.put_file("app/grimoire-2.4.0.apk", b"apk-bytes");
    let calls_before = d.drive.calls().len();
    let r_app = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "kindle"));
    assert_eq!(r_app.error, None);
    let calls_app = &d.drive.calls()[calls_before..];
    assert_eq!(calls_app.len(), 3, "app/ upload must stay on 3-call fast path: {calls_app:?}");

    // 2. Duplicate Drive file created at notebooks/nb1/p1.qpg -> falls back to full list + resolves duplicate!
    let s_dup = make_stroke(0, 77, 1.0, &[(300.0, 300.0), (350.0, 350.0)]);
    let dup_bytes = build_page(&[s_dup.clone()]);
    d.drive.put_duplicate("notebooks/nb1/p1.qpg", &dup_bytes, "2026-12-30T12:00:00Z");
    let r_dup = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "kindle"));
    assert_eq!(r_dup.error, None);
    assert_eq!(d.drive.files_at("notebooks/nb1/p1.qpg").len(), 1, "duplicate must be resolved via fallback");
    let merged_b = fs::read(d.b.path().join("notebooks/nb1/p1.qpg")).unwrap();
    assert!(stroke_hashes(&merged_b).contains(&s_dup.hash()));

    // 3. `sync.ini` bumped to newer version -> falls back and refuses writes with needs_update!
    d.drive.put_file("sync.ini", b"sync_version=99\n");
    let r_ver = sync_run(&d.drive, test_creds(), &default_opts(d.b.path(), d.b_state.path(), "kindle"));
    assert_eq!(r_ver.error, None);
    assert!(r_ver.needs_update, "sync.ini change must trigger version guard");
}

// ---- selective sync integration tests ----

fn opts_with_scope<'a>(
    root: &'a Path,
    state_dir: &'a Path,
    device: &'a str,
    scope: SyncScope,
) -> RunOpts<'a> {
    RunOpts {
        scope,
        ..default_opts(root, state_dir, device)
    }
}

fn all_both_scope() -> SyncScope {
    SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::BOTH,
        snips: CategoryPolicy::BOTH,
        templates: CategoryPolicy::BOTH,
        photos: CategoryPolicy::BOTH,
    }
}

#[test]
fn selective_sync_multi_device_assets_and_snip_order_merge() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("sel_assets_a");
    let state_a = TempDir::new("sel_assets_sa");
    let root_b = TempDir::new("sel_assets_b");
    let state_b = TempDir::new("sel_assets_sb");

    let scope = all_both_scope();
    write_file(root_a.path(), "stickers/star.qpg", b"QPG1-sticker-star");
    write_file(root_a.path(), "stickers/ignored.png", b"not-a-sticker");
    write_file(root_a.path(), "snips/s1.png", b"png-s1");
    write_file(root_a.path(), "snip-order.txt", b"s1.png\n");
    write_file(root_a.path(), "snip-pinned.txt", b"s1.png\n"); // never synced
    write_file(root_a.path(), "templates/grid.png", b"tpl-grid");
    write_file(root_a.path(), "templates/sub/planner.pdf", b"tpl-pdf");
    write_file(root_a.path(), "templates/.cache/grid.pgm", b"cached-preview");
    write_file(root_a.path(), "templates/broken.bad", b"bad-tpl");
    write_file(root_a.path(), "photos/2026/pic1.jpg", b"jpg-1");

    let ra1 = sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope));
    assert_eq!(ra1.error, None);
    assert_eq!(ra1.uploaded, 6);
    assert_eq!(drive.file("stickers/ignored.png"), None);
    assert_eq!(drive.file("snip-pinned.txt"), None);
    assert_eq!(drive.file("templates/.cache/grid.pgm"), None);
    assert_eq!(drive.file("templates/broken.bad"), None);

    let rb1 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", scope));
    assert_eq!(rb1.error, None);
    assert_eq!(rb1.downloaded, 6);
    assert_eq!(fs::read(root_b.path().join("stickers/star.qpg")).unwrap(), b"QPG1-sticker-star");
    assert_eq!(fs::read(root_b.path().join("snips/s1.png")).unwrap(), b"png-s1");
    assert_eq!(fs::read(root_b.path().join("snip-order.txt")).unwrap(), b"s1.png\n");
    assert_eq!(fs::read(root_b.path().join("templates/sub/planner.pdf")).unwrap(), b"tpl-pdf");
    assert_eq!(fs::read(root_b.path().join("photos/2026/pic1.jpg")).unwrap(), b"jpg-1");

    // Offline edit on both devices to snip-order.txt -> 3-way list merge!
    write_file(root_a.path(), "snips/s2.png", b"png-s2");
    write_file(root_a.path(), "snip-order.txt", b"s1.png\ns2.png\n");
    write_file(root_b.path(), "snips/s3.png", b"png-s3");
    write_file(root_b.path(), "snip-order.txt", b"s1.png\ns3.png\n");

    let ra2 = sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope));
    assert_eq!(ra2.error, None);
    let rb2 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", scope));
    assert_eq!(rb2.error, None);
    assert_eq!(rb2.merged, 1, "snip-order.txt must 3-way merge");
    let ra3 = sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope));
    assert_eq!(ra3.error, None);

    let order_a = fs::read_to_string(root_a.path().join("snip-order.txt")).unwrap();
    let order_b = fs::read_to_string(root_b.path().join("snip-order.txt")).unwrap();
    assert_eq!(order_a, order_b);
    let lines: BTreeSet<&str> = order_a.lines().collect();
    assert!(lines.contains("s1.png") && lines.contains("s2.png") && lines.contains("s3.png"));
}

#[test]
fn selective_sync_receive_only_never_uploads_or_trashes_remote_and_conflicts_locally() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("sel_recv_a");
    let state_a = TempDir::new("sel_recv_sa");
    let root_b = TempDir::new("sel_recv_b");
    let state_b = TempDir::new("sel_recv_sb");

    let scope_a = all_both_scope();
    let scope_b = SyncScope {
        notebooks: CategoryPolicy::RECEIVE_ONLY,
        stickers: CategoryPolicy::RECEIVE_ONLY,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
    };

    // Seed Drive via A
    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (50.0, 50.0)]);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Shared", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone()]));
    write_file(root_a.path(), "stickers/a.qpg", b"v1-sticker");
    write_file(root_a.path(), "stickers/keep_on_drive.qpg", b"stay-remote");
    assert_eq!(sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope_a)).error, None);

    // B (ReceiveOnly) downloads initial files
    let rb1 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", scope_b));
    assert_eq!(rb1.error, None);
    assert_eq!(rb1.downloaded, 4);
    assert_eq!(rb1.uploaded, 0);

    // B makes local-only additions, edits, deletes, and a concurrent edit conflict on both sticker and notebook page
    write_file(root_b.path(), "stickers/local_only.qpg", b"never-upload");
    fs::remove_file(root_b.path().join("stickers/keep_on_drive.qpg")).unwrap();
    write_file(root_b.path(), "stickers/a.qpg", b"b-local-edit");
    let s_b = make_stroke(0, 2, 1.0, &[(200.0, 200.0), (250.0, 250.0)]);
    let page_b_edit = build_page(&[s1.clone(), s_b]);
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &page_b_edit);

    // A updates stickers/a.qpg and notebooks/nb1/p1.qpg on Drive
    write_file(root_a.path(), "stickers/a.qpg", b"a-remote-edit");
    let s_a = make_stroke(0, 3, 1.0, &[(400.0, 400.0), (450.0, 450.0)]);
    let page_a_edit = build_page(&[s1.clone(), s_a]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &page_a_edit);
    assert_eq!(sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope_a)).error, None);

    let rb2 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", scope_b));
    assert_eq!(rb2.error, None);
    assert_eq!(rb2.uploaded, 0, "ReceiveOnly must NEVER upload");
    assert_eq!(rb2.trashed, 0, "ReceiveOnly must NEVER trash remote");
    assert_eq!(rb2.conflicts, 2, "both sticker and notebook page must conflict locally");

    // Drive must be untouched by B
    assert_eq!(drive.file("stickers/local_only.qpg"), None);
    assert_eq!(drive.file("stickers/keep_on_drive.qpg").as_deref(), Some(&b"stay-remote"[..]));
    assert_eq!(drive.file("stickers/a.qpg").as_deref(), Some(&b"a-remote-edit"[..]));
    assert_eq!(drive.file("notebooks/nb1/p1.qpg").as_deref(), Some(page_a_edit.as_slice()));

    // B's canonical files now match Drive, and B's edits were preserved as .conflict-* copies
    assert_eq!(fs::read(root_b.path().join("stickers/a.qpg")).unwrap(), b"a-remote-edit");
    assert_eq!(fs::read(root_b.path().join("notebooks/nb1/p1.qpg")).unwrap(), page_a_edit);
    // B's locally deleted sticker was NOT re-downloaded because remote didn't change
    assert!(!root_b.path().join("stickers/keep_on_drive.qpg").exists());
    // Conflict copies exist beside both files
    let sticker_conflicts: Vec<_> = fs::read_dir(root_b.path().join("stickers"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("a.qpg.conflict-phone-"))
        .collect();
    assert_eq!(sticker_conflicts.len(), 1);
    assert_eq!(fs::read(sticker_conflicts[0].path()).unwrap(), b"b-local-edit");

    let page_conflicts: Vec<_> = fs::read_dir(root_b.path().join("notebooks/nb1"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("p1.qpg.conflict-phone-"))
        .collect();
    assert_eq!(page_conflicts.len(), 1);
    assert_eq!(fs::read(page_conflicts[0].path()).unwrap(), page_b_edit);
}

#[test]
fn selective_sync_send_only_never_downloads_or_trashes_local_and_prevents_duplicates() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("sel_send_a");
    let state_a = TempDir::new("sel_send_sa");
    let root_b = TempDir::new("sel_send_b");
    let state_b = TempDir::new("sel_send_sb");

    let scope_a = SyncScope {
        notebooks: CategoryPolicy::SEND_ONLY,
        stickers: CategoryPolicy::SEND_ONLY,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
    };
    let scope_b = all_both_scope();

    let s1 = make_stroke(0, 1, 1.0, &[(10.0, 10.0), (50.0, 50.0)]);
    write_file(root_a.path(), "notebooks/nb1/notebook.ini", &nb_ini("Source", "1", 2));
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone()]));
    write_file(root_a.path(), "stickers/a.qpg", b"a-v1");

    // A (SendOnly) uploads initial set; no divergence yet -> changes_token advances
    let ra1 = sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope_a));
    assert_eq!(ra1.error, None);
    assert_eq!(ra1.uploaded, 3);
    assert!(!SyncState::load(state_a.path()).changes_token.is_empty());

    // B downloads everything, adds a remote-only sticker, deletes a.qpg on Drive? Wait:
    // B adds remote_only.qpg and edits notebooks/nb1/p1.qpg on Drive!
    assert_eq!(sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", scope_b)).error, None);
    write_file(root_b.path(), "stickers/remote_only.qpg", b"from-b");
    write_file(root_b.path(), "stickers/a.qpg", b"b-edit");
    let s_b = make_stroke(0, 2, 1.0, &[(200.0, 200.0), (260.0, 260.0)]);
    write_file(root_b.path(), "notebooks/nb1/p1.qpg", &build_page(&[s1.clone(), s_b]));
    assert_eq!(sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", scope_b)).error, None);

    // A edits stickers/a.qpg and notebooks/nb1/p1.qpg locally too (triggering SendOnly Merge: local wins!)
    write_file(root_a.path(), "stickers/a.qpg", b"a-v2-wins");
    let s_a = make_stroke(0, 3, 1.0, &[(300.0, 300.0), (360.0, 360.0)]);
    let page_a_v2 = build_page(&[s1.clone(), s_a]);
    write_file(root_a.path(), "notebooks/nb1/p1.qpg", &page_a_v2);

    let ra2 = sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope_a));
    assert_eq!(ra2.error, None);
    assert_eq!(ra2.downloaded, 0, "SendOnly must NEVER download");
    assert_eq!(ra2.trashed, 0, "SendOnly must NEVER trash local");
    assert_eq!(ra2.conflicts, 0);

    // Local files on A untouched; remote_only.qpg was NOT downloaded; Drive overwritten by A's local-wins merge!
    assert!(!root_a.path().join("stickers/remote_only.qpg").exists());
    assert_eq!(fs::read(root_a.path().join("notebooks/nb1/p1.qpg")).unwrap(), page_a_v2);
    assert_eq!(drive.file("stickers/a.qpg").as_deref(), Some(&b"a-v2-wins"[..]));
    assert_eq!(drive.file("notebooks/nb1/p1.qpg").as_deref(), Some(page_a_v2.as_slice()));

    // Because SendOnly suppressed downloading `stickers/remote_only.qpg`, state diverged from remote
    // and changes_token MUST be cleared (so creating stickers/remote_only.qpg locally later updates
    // the existing Drive file instead of creating a duplicate!).
    assert!(
        SyncState::load(state_a.path()).changes_token.is_empty(),
        "SendOnly suppressed download must clear changes_token"
    );

    // Now A creates stickers/remote_only.qpg locally -> full listing sees existing Drive file, merges (local wins), NO duplicate!
    write_file(root_a.path(), "stickers/remote_only.qpg", b"a-replaces-remote");
    let ra3 = sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", scope_a));
    assert_eq!(ra3.error, None);
    assert_eq!(drive.files_at("stickers/remote_only.qpg").len(), 1, "must not duplicate existing Drive file");
    assert_eq!(drive.file("stickers/remote_only.qpg").as_deref(), Some(&b"a-replaces-remote"[..]));
}

#[test]
fn selective_sync_hydration_on_newly_enabled_category_and_subsequent_fast_path() {
    let drive = FakeDrive::new();
    let root_a = TempDir::new("sel_hyd_a");
    let state_a = TempDir::new("sel_hyd_sa");
    let root_b = TempDir::new("sel_hyd_b");
    let state_b = TempDir::new("sel_hyd_sb");

    // A syncs both notebooks and stickers to Drive
    let both_nb_st = SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::BOTH,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
    };
    write_file(root_a.path(), "folders.ini", b"Work\n");
    write_file(root_a.path(), "stickers/existing.qpg", b"drive-sticker");
    assert_eq!(sync_run(&drive, test_creds(), &opts_with_scope(root_a.path(), state_a.path(), "kindle", both_nb_st)).error, None);

    // B starts with notebooks_only -> gets changes_token and hydrated = {Notebooks}
    let rb1 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", SyncScope::notebooks_only()));
    assert_eq!(rb1.error, None);
    assert_eq!(rb1.downloaded, 1);
    assert!(!root_b.path().join("stickers/existing.qpg").exists());
    let st_b1 = SyncState::load(state_b.path());
    assert!(!st_b1.changes_token.is_empty());
    assert!(st_b1.hydrated.contains(&SyncCategory::Notebooks));
    assert!(!st_b1.hydrated.contains(&SyncCategory::Stickers));

    // Now B enables Stickers while ALSO having a local file of the same name -> must NOT use fast path,
    // must run full listing to discover Drive's existing `stickers/existing.qpg` without creating a duplicate!
    let calls_before_hyd = drive.calls().len();
    let rb2 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", both_nb_st));
    assert_eq!(rb2.error, None);
    assert_eq!(rb2.downloaded, 1, "existing Drive sticker must be hydrated");
    assert_eq!(fs::read(root_b.path().join("stickers/existing.qpg")).unwrap(), b"drive-sticker");
    assert_eq!(drive.files_at("stickers/existing.qpg").len(), 1);
    let calls_hyd = &drive.calls()[calls_before_hyd..];
    assert!(
        !calls_hyd.iter().any(|c| c.contains("/drive/v3/changes?")),
        "unhydrated category must bypass changes.list fast path: {calls_hyd:?}"
    );
    let st_b2 = SyncState::load(state_b.path());
    assert!(st_b2.hydrated.contains(&SyncCategory::Stickers));

    // Subsequent idle run takes the 3-call fast path!
    let calls_before_fast = drive.calls().len();
    let rb3 = sync_run(&drive, test_creds(), &opts_with_scope(root_b.path(), state_b.path(), "phone", both_nb_st));
    assert_eq!(rb3.error, None);
    let calls_fast = &drive.calls()[calls_before_fast..];
    assert_eq!(calls_fast.len(), 3, "hydrated run should stay on 3-call fast path: {calls_fast:?}");
    assert!(calls_fast.iter().any(|c| c.contains("/drive/v3/changes?")));
}

#[test]
fn selective_sync_toggle_off_delete_local_toggle_on_does_not_trash_drive() {
    let drive = FakeDrive::new();
    let root = TempDir::new("sel_toggle");
    let state = TempDir::new("sel_toggle_s");

    let on = SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::BOTH,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
    };
    let off = SyncScope::notebooks_only();

    write_file(root.path(), "folders.ini", b"Work\n");
    write_file(root.path(), "stickers/keepme.qpg", b"precious-sticker");

    // 1. Sync with Stickers ON
    let r1 = sync_run(&drive, test_creds(), &opts_with_scope(root.path(), state.path(), "phone", on));
    assert_eq!(r1.error, None);
    assert_eq!(drive.file("stickers/keepme.qpg").as_deref(), Some(&b"precious-sticker"[..]));
    assert!(SyncState::load(state.path()).files.contains_key("stickers/keepme.qpg"));

    // 2. Turn Stickers OFF and sync -> prunes base entries for Stickers
    let r2 = sync_run(&drive, test_creds(), &opts_with_scope(root.path(), state.path(), "phone", off));
    assert_eq!(r2.error, None);
    let st_off = SyncState::load(state.path());
    assert!(!st_off.files.contains_key("stickers/keepme.qpg"));
    assert!(!st_off.hydrated.contains(&SyncCategory::Stickers));

    // 3. Delete local sticker while Stickers is OFF
    fs::remove_file(root.path().join("stickers/keepme.qpg")).unwrap();

    // 4. Turn Stickers back ON -> Drive's copy MUST NOT be trashed; it is re-downloaded!
    let r3 = sync_run(&drive, test_creds(), &opts_with_scope(root.path(), state.path(), "phone", on));
    assert_eq!(r3.error, None);
    assert_eq!(r3.trashed, 0, "Drive sticker must NEVER be trashed");
    assert_eq!(r3.downloaded, 1, "Drive sticker must be re-downloaded");
    assert_eq!(drive.file("stickers/keepme.qpg").as_deref(), Some(&b"precious-sticker"[..]));
    assert_eq!(fs::read(root.path().join("stickers/keepme.qpg")).unwrap(), b"precious-sticker");
}

#[test]
fn selective_sync_resolve_drive_duplicates_skips_disabled_and_receive_only() {
    let drive = FakeDrive::new();
    let root = TempDir::new("sel_dup");
    let state = TempDir::new("sel_dup_s");

    // Create duplicates on Drive in both Stickers (ReceiveOnly) and Templates (Off)
    drive.put_file("stickers/dup.qpg", b"sticker-a");
    drive.put_duplicate("stickers/dup.qpg", b"sticker-b", "2026-12-30T12:00:00Z");
    drive.put_file("templates/dup.png", b"tpl-a");
    drive.put_duplicate("templates/dup.png", b"tpl-b", "2026-12-30T12:00:00Z");
    assert_eq!(drive.files_at("stickers/dup.qpg").len(), 2);
    assert_eq!(drive.files_at("templates/dup.png").len(), 2);

    let scope = SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::RECEIVE_ONLY,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
    };
    let r = sync_run(&drive, test_creds(), &opts_with_scope(root.path(), state.path(), "phone", scope));
    assert_eq!(r.error, None);

    // Neither duplicate on Drive should have been trashed/mutated
    assert_eq!(drive.files_at("stickers/dup.qpg").len(), 2, "ReceiveOnly must not mutate Drive duplicates");
    assert_eq!(drive.files_at("templates/dup.png").len(), 2, "Off category must not touch Drive duplicates");
    // Because an enabled ReceiveOnly category skipped a Drive duplicate, state diverged -> changes_token cleared
    assert!(SyncState::load(state.path()).changes_token.is_empty());
}


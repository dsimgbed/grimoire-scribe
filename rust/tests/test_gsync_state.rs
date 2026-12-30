use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use grimoire::gsync_page::{page_base, raw_serialize, PageBase, RawPage, RawStroke};
use grimoire::gsync_state::{
    in_scope, plan, scan_local, scan_local_cached, Action, BaseEntry, FileSig, Md5Cache,
    RemoteFile, ScanResult, SyncState, MD5_CACHE_FILE,
};
use grimoire::md5::md5_of;

struct TempDir {
    path: PathBuf,
    chmod_restore: Vec<(PathBuf, u32)>,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "grimoire-test-gsync-state-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self {
            path,
            chmod_restore: Vec::new(),
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&p, bytes).expect("write test file");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        for (p, mode) in self.chmod_restore.iter().rev() {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn make_stroke(seed: u32) -> RawStroke {
    let mut b = Vec::with_capacity(64 + 18);
    b.push(0u8); // tool
    b.extend_from_slice(&[0u8; 3]); // ext
    b.extend_from_slice(&seed.to_le_bytes());
    for _ in 0..13 {
        b.extend_from_slice(&1.0f32.to_le_bytes());
    }
    b.extend_from_slice(&1u32.to_le_bytes()); // 1 point
    b.extend_from_slice(&100.0f32.to_le_bytes()); // x
    b.extend_from_slice(&200.0f32.to_le_bytes()); // y
    b.extend_from_slice(&32768u16.to_le_bytes()); // pressure
    b.extend_from_slice(&0i16.to_le_bytes()); // tilt_x
    b.extend_from_slice(&0i16.to_le_bytes()); // tilt_y
    b.extend_from_slice(&0u32.to_le_bytes()); // t_ms
    RawStroke { bytes: b }
}

fn sample_page_bytes(seeds: &[u32]) -> Vec<u8> {
    let page = RawPage {
        version: 1,
        paper16: 0,
        w: 1860,
        h: 2480,
        paper32: None,
        strokes: seeds.iter().copied().map(make_stroke).collect(),
        chunks: Vec::new(),
        trailing_garbage: false,
    };
    raw_serialize(&page)
}

#[test]
fn scope_matches_spec_list() {
    let synced = [
        "folders.ini",
        "folder-looks.ini",
        "notebooks/nb1/notebook.ini",
        "notebooks/nb_1-a/p1.qpg",
        "notebooks/nb1/p42.qpg",
        "notebooks/nb1/nav.ini",
        "notebooks/nb1/links.ini",
        "notebooks/nb1/doclinks.ini",
        "notebooks/nb1/weblinks.ini",
        "notebooks/nb1/source.ini",
        "notebooks/nb1/erased.txt",
        "notebooks/nb1/snip-papers.txt",
        "notebooks/nb1/bg/000001.png",
        "notebooks/nb1/bg/my picture 1.png",
        "notebooks/nb1/bg/index.ini",
        "notebooks/nb1/bg/pages.ini",
        "notebooks/nb1/future-unknown.dat",
        "notebooks/nb1/nested/deep/file with spaces.bin",
    ];
    for p in synced {
        assert!(in_scope(p), "expected in_scope({p:?}) == true");
    }

    let never_synced = [
        // Top-level never-synced files and directories from Global Constraints
        "settings.ini",
        "gestures.ini",
        "shortcuts.ini",
        "shortcuts/kbd.ini",
        "shortcuts-extra.ini",
        "controller.ini",
        "live-keys.ini",
        "widgets.ini",
        "clipboard.qpg",
        "backlinks.ini",
        "graph-index.ini",
        "graph-all.ini",
        "graph-omit.ini",
        ".cache/pdf/nb1/p1",
        "PDFs/nb1.pdf",
        ".page-previews/p1.pgm",
        "notebooks/nb1/.page-previews/p1.pgm",
        "notebooks/nb1/.page-previews/p1.full",
        "notebooks/nb1/.cache/something",
        "packages/index.json",
        "packages/widgets/w1/package.yaml",
        "import/book.pdf",
        "templates/grid.png",
        "photos/pic.jpg",
        "fonts/serif.ttf",
        "bluetooth/helper",
        "send/out.pdf",
        "sync/google.ini",
        "sync/state/root.txt",
        "trash/nb1-123/notebook.ini",
        // Temp, damaged, regenerated thumbnails
        "folders.ini.tmp",
        "folder-looks.ini.tmp",
        "notebooks/nb1/p1.qpg.tmp",
        "notebooks/nb1/notebook.ini.tmp",
        "notebooks/nb1/bg.tmp/000001.png",
        "folders.ini.damaged-1700000000",
        "notebooks/nb1/p1.qpg.damaged-1700000000",
        "thumb.pgm",
        "notebooks/nb1/thumb.pgm",
        "notebooks/nb1/sub/thumb.pgm",
        // Says which page the (unsynced) thumbnail was drawn from: a cache too.
        "notebooks/nb1/thumb.src",
        "notebooks/nb1/thumb.src.4711",
        // Work-in-progress dot-folders and malformed paths
        "notebooks/.import-nb1/p1.qpg",
        "notebooks/.annotate-nb1/p1.qpg",
        "notebooks/nb1",
        "notebooks/nb1/",
        "notebooks/stray.ini",
        "notebooks/nb1/../folders.ini",
        "notebooks/../folders.ini",
        "/folders.ini",
        "notebooks/nb1//p1.qpg",
        "notebooks/nb1/./p1.qpg",
        "",
        "sleep.pgm",
    ];
    for p in never_synced {
        assert!(!in_scope(p), "expected in_scope({p:?}) == false");
    }
}

#[test]
fn scan_local_walks_in_scope_only_skips_symlinks_and_unreadable() {
    let mut tmp = TempDir::new("scan");
    let folders_bytes = b"# Grimoire folders\nWork\n";
    let looks_bytes = b"[Work]\nicon=star\n";
    let nb_ini_bytes = b"name=Notes\npages=1\n";
    let page_bytes = sample_page_bytes(&[1, 2]);
    let bg_bytes = b"\x89PNG\r\n\x1a\nfake-png";

    tmp.write_file("folders.ini", folders_bytes);
    tmp.write_file("folder-looks.ini", looks_bytes);
    tmp.write_file("notebooks/nb1/notebook.ini", nb_ini_bytes);
    let p1_path = tmp.write_file("notebooks/nb1/p1.qpg", &page_bytes);
    tmp.write_file("notebooks/nb1/bg/my img 1.png", bg_bytes);

    // Out-of-scope files that must never appear
    tmp.write_file("settings.ini", b"wifi=1\n");
    tmp.write_file("sync/google.ini", b"token=secret\n");
    tmp.write_file("PDFs/nb1.pdf", b"%PDF-1.4\n");
    tmp.write_file("trash/nb1-1/notebook.ini", b"old\n");
    tmp.write_file(".cache/pdf/nb1/x", b"cache");
    tmp.write_file("notebooks/nb1/thumb.pgm", b"P5\n1 1\n255\n\x00");
    tmp.write_file("notebooks/nb1/.page-previews/p1.pgm", b"preview");
    tmp.write_file("notebooks/nb1/p1.qpg.tmp", b"partial");
    tmp.write_file("notebooks/nb1/p1.qpg.damaged-1234", b"bad");
    tmp.write_file("notebooks/.import-nb2/notebook.ini", b"wip");

    // Symlinks must never be followed
    #[cfg(unix)]
    {
        symlink(&p1_path, tmp.path().join("notebooks/nb1/link.qpg")).expect("symlink file");
        symlink(
            tmp.path().join("notebooks/nb1"),
            tmp.path().join("notebooks/nb_symlink"),
        )
        .expect("symlink notebook dir");
        symlink(
            tmp.path().join("notebooks/nb1/bg"),
            tmp.path().join("notebooks/nb1/bg_link"),
        )
        .expect("symlink subdir");
    }

    // Unreadable file must be skipped (logged) without failing the scan (when not running as root)
    #[cfg(unix)]
    let check_unreadable = unsafe { libc::geteuid() != 0 };
    #[cfg(not(unix))]
    let check_unreadable = false;

    if check_unreadable {
        #[cfg(unix)]
        {
            let unreadable = tmp.write_file("notebooks/nb1/unreadable.qpg", b"nope");
            fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000))
                .expect("chmod 000");
            tmp.chmod_restore.push((unreadable, 0o644));
        }
    }

    let got = scan_local(tmp.path()).expect("scan_local");

    let mut expected = BTreeMap::new();
    expected.insert(
        "folders.ini".to_string(),
        FileSig {
            md5: md5_of(folders_bytes),
            size: folders_bytes.len() as u64,
        },
    );
    expected.insert(
        "folder-looks.ini".to_string(),
        FileSig {
            md5: md5_of(looks_bytes),
            size: looks_bytes.len() as u64,
        },
    );
    expected.insert(
        "notebooks/nb1/notebook.ini".to_string(),
        FileSig {
            md5: md5_of(nb_ini_bytes),
            size: nb_ini_bytes.len() as u64,
        },
    );
    expected.insert(
        "notebooks/nb1/p1.qpg".to_string(),
        FileSig {
            md5: md5_of(&page_bytes),
            size: page_bytes.len() as u64,
        },
    );
    expected.insert(
        "notebooks/nb1/bg/my img 1.png".to_string(),
        FileSig {
            md5: md5_of(bg_bytes),
            size: bg_bytes.len() as u64,
        },
    );

    assert_eq!(got.files, expected);
    if check_unreadable {
        assert_eq!(
            got.skipped,
            vec!["notebooks/nb1/unreadable.qpg".to_string()]
        );
    } else {
        assert!(got.skipped.is_empty());
    }
}

#[test]
fn state_roundtrip() {
    let tmp = TempDir::new("roundtrip");
    let state_dir = tmp.path().join("state");

    let p1_bytes = sample_page_bytes(&[10, 20, 30]);
    let p1_base = page_base(&p1_bytes).expect("page_base p1");
    let p2_bytes = sample_page_bytes(&[]);
    let p2_base = page_base(&p2_bytes).expect("page_base p2 empty strokes");
    assert!(p2_base.strokes.is_empty());

    let mut state = SyncState::default();
    state.device = "Kindle Scribe 1".to_string();
    state.folder_id = "drv-root-folder-123".to_string();
    state.changes_token = "987654321".to_string();
    state.files.insert(
        "folders.ini".to_string(),
        BaseEntry {
            md5: md5_of(b"# Grimoire folders\n"),
            drive_id: "drv-folders".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "folder-looks.ini".to_string(),
        BaseEntry {
            md5: md5_of(b"[A]\n"),
            drive_id: "drv-looks".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "notebooks/nb1/p1.qpg".to_string(),
        BaseEntry {
            md5: md5_of(&p1_bytes),
            drive_id: "drv-nb1-p1".to_string(),
            page: Some(p1_base.clone()),
        },
    );
    state.files.insert(
        "notebooks/nb1/page 2 with spaces.qpg".to_string(),
        BaseEntry {
            md5: md5_of(&p2_bytes),
            drive_id: "drv-nb1-p2".to_string(),
            page: Some(p2_base.clone()),
        },
    );
    state.files.insert(
        "notebooks/nb1/bg/my photo 1.png".to_string(),
        BaseEntry {
            md5: md5_of(b"png"),
            drive_id: "drv-nb1-bg1".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "notebooks/nb2/notebook.ini".to_string(),
        BaseEntry {
            md5: md5_of(b"name=Two\n"),
            drive_id: "drv-nb2-ini".to_string(),
            page: None,
        },
    );

    state.save(&state_dir).expect("save state");

    // Verify per-file layout and line format (header, f <md5> <drive_id> <rel>, s <hdr> <crit> <safe> <strokes> <rel>)
    let root_txt = fs::read_to_string(state_dir.join("root.txt")).expect("read root.txt");
    assert!(root_txt.starts_with("# Grimoire Drive sync state v1\n"));
    assert!(root_txt.contains("folders.ini"));
    assert!(!root_txt.contains("notebooks/nb1/"));

    let nb1_txt = fs::read_to_string(state_dir.join("nb/nb1.txt")).expect("read nb1.txt");
    assert!(nb1_txt.starts_with("# Grimoire Drive sync state v1\n"));
    let expected_s_p2 = format!(
        "s {:016x} {:016x} {:016x} - notebooks/nb1/page 2 with spaces.qpg",
        p2_base.header, p2_base.critical, p2_base.safe
    );
    assert!(
        nb1_txt.lines().any(|l| l == expected_s_p2),
        "missing expected s line with rel last and '-' for empty strokes:\n{nb1_txt}"
    );
    let expected_f_bg = format!(
        "f {} drv-nb1-bg1 notebooks/nb1/bg/my photo 1.png",
        md5_of(b"png")
    );
    assert!(
        nb1_txt.lines().any(|l| l == expected_f_bg),
        "missing expected f line with rel last:\n{nb1_txt}"
    );

    let nb2_txt = fs::read_to_string(state_dir.join("nb/nb2.txt")).expect("read nb2.txt");
    assert!(nb2_txt.starts_with("# Grimoire Drive sync state v1\n"));

    let loaded = SyncState::load(&state_dir);
    assert_eq!(loaded, state);
}

#[test]
fn state_save_only_rewrites_changed_files_and_save_notebook() {
    let tmp = TempDir::new("incremental");
    let state_dir = tmp.path().join("state");

    let mut state = SyncState::default();
    state.device = "dev1".to_string();
    state.folder_id = "fld1".to_string();
    state.changes_token = "10".to_string();
    state.files.insert(
        "folders.ini".to_string(),
        BaseEntry {
            md5: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            drive_id: "d-folders".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "notebooks/nb1/notebook.ini".to_string(),
        BaseEntry {
            md5: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            drive_id: "d-nb1".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "notebooks/nb2/notebook.ini".to_string(),
        BaseEntry {
            md5: "cccccccccccccccccccccccccccccccc".to_string(),
            drive_id: "d-nb2".to_string(),
            page: None,
        },
    );

    state.save(&state_dir).expect("initial save");

    #[cfg(unix)]
    let (ino_root, ino_nb1, ino_nb2) = (
        fs::metadata(state_dir.join("root.txt")).unwrap().ino(),
        fs::metadata(state_dir.join("nb/nb1.txt")).unwrap().ino(),
        fs::metadata(state_dir.join("nb/nb2.txt")).unwrap().ino(),
    );

    // Mutate only nb1; save() must rewrite nb1.txt but not touch root.txt or nb2.txt
    state
        .files
        .get_mut("notebooks/nb1/notebook.ini")
        .unwrap()
        .md5 = "11111111111111111111111111111111".to_string();
    state.save(&state_dir).expect("save after nb1 change");

    #[cfg(unix)]
    {
        assert_eq!(
            fs::metadata(state_dir.join("root.txt")).unwrap().ino(),
            ino_root,
            "unchanged root.txt should not be rewritten"
        );
        assert_eq!(
            fs::metadata(state_dir.join("nb/nb2.txt")).unwrap().ino(),
            ino_nb2,
            "unchanged nb2.txt should not be rewritten"
        );
        assert_ne!(
            fs::metadata(state_dir.join("nb/nb1.txt")).unwrap().ino(),
            ino_nb1,
            "changed nb1.txt should be atomically replaced"
        );
    }
    assert_eq!(SyncState::load(&state_dir), state);

    // save_notebook writes ONLY nb2.txt even if root metadata changed in memory
    state.changes_token = "99".to_string();
    state
        .files
        .get_mut("notebooks/nb2/notebook.ini")
        .unwrap()
        .md5 = "22222222222222222222222222222222".to_string();
    state
        .save_notebook(&state_dir, "nb2")
        .expect("save_notebook nb2");

    let loaded_mid = SyncState::load(&state_dir);
    assert_eq!(loaded_mid.changes_token, "10", "root.txt not rewritten yet");
    assert_eq!(
        loaded_mid.files["notebooks/nb2/notebook.ini"].md5,
        "22222222222222222222222222222222"
    );

    // Removing all entries of nb2 and calling save_notebook removes nb2.txt
    state.files.remove("notebooks/nb2/notebook.ini");
    state
        .save_notebook(&state_dir, "nb2")
        .expect("save_notebook removes empty nb2");
    assert!(!state_dir.join("nb/nb2.txt").exists());

    // Invalid nb_id is rejected
    let err = state
        .save_notebook(&state_dir, "../escape")
        .expect_err("invalid nb_id");
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
}

#[test]
fn state_load_handles_missing_dir_and_skips_garbled_lines() {
    let tmp = TempDir::new("garbled");
    let missing = tmp.path().join("does-not-exist");
    assert_eq!(SyncState::load(&missing), SyncState::default());

    let state_dir = tmp.path().join("state");
    fs::create_dir_all(state_dir.join("nb")).unwrap();
    fs::write(
        state_dir.join("root.txt"),
        concat!(
            "# Grimoire Drive sync state v1\n",
            "device phone\n",
            "unknown_key some value\n",
            "f bad_too_few\n",
            "f  missing_md5 folders.ini\n",
            "f aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa d1 folders.ini\n",
            "s zzz 0 0 - folders.ini\n",
            "\n",
        ),
    )
    .unwrap();
    fs::write(
        state_dir.join("nb/nb1.txt"),
        concat!(
            "# Grimoire Drive sync state v1\n",
            "garbage line without tag\n",
            "s 0000000000000001 0000000000000002 0000000000000003 0000000000000004 notebooks/nb1/orphan.qpg\n",
            "f bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb d2 notebooks/nb1/p1.qpg\n",
            "s 000000000000000a 000000000000000b 000000000000000c 000000000000000d,badhex notebooks/nb1/p1.qpg\n",
            "s 000000000000000a 000000000000000b 000000000000000c 000000000000000d,000000000000000e notebooks/nb1/p1.qpg\n",
        ),
    )
    .unwrap();
    // Leftover .tmp file must be ignored on load
    fs::write(
        state_dir.join("nb/nb_leftover.txt.tmp"),
        "f cccccccccccccccccccccccccccccccc d3 notebooks/nb_leftover/p1.qpg\n",
    )
    .unwrap();

    let loaded = SyncState::load(&state_dir);
    assert_eq!(loaded.device, "phone");
    assert_eq!(loaded.files.len(), 2);
    assert_eq!(
        loaded.files["folders.ini"],
        BaseEntry {
            md5: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            drive_id: "d1".to_string(),
            page: None,
        }
    );
    assert_eq!(
        loaded.files["notebooks/nb1/p1.qpg"],
        BaseEntry {
            md5: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            drive_id: "d2".to_string(),
            page: Some(PageBase {
                header: 0xa,
                critical: 0xb,
                safe: 0xc,
                strokes: vec![0xd, 0xe],
            }),
        }
    );
}

fn sig(md5: &str) -> FileSig {
    FileSig {
        md5: md5.to_string(),
        size: 100,
    }
}

fn rem(id: &str, md5: &str) -> RemoteFile {
    RemoteFile {
        id: id.to_string(),
        md5: md5.to_string(),
        size: 100,
    }
}

fn base_with(entries: &[(&str, &str, &str)]) -> SyncState {
    let mut s = SyncState::default();
    for &(rel, md5, id) in entries {
        s.files.insert(
            rel.to_string(),
            BaseEntry {
                md5: md5.to_string(),
                drive_id: id.to_string(),
                page: None,
            },
        );
    }
    s
}

#[test]
fn plan_local_only_changed_uploads() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_new"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_base"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Upload)]
    );
}

#[test]
fn plan_remote_only_changed_downloads() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_base"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_remote"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Download)]
    );
}

#[test]
fn plan_both_changed_merges() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_local"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_remote"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Merge)]
    );
}

#[test]
fn plan_both_changed_identically_is_noop() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_same"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_same"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Noop)]
    );
}

#[test]
fn plan_new_local_uploads() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p2.qpg".to_string(), sig("m_new"));
    let base = SyncState::default();
    let remote = BTreeMap::new();

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p2.qpg".to_string(), Action::Upload)]
    );
}

#[test]
fn plan_new_remote_downloads() {
    let local = BTreeMap::new();
    let base = SyncState::default();
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p2.qpg".to_string(), rem("id2", "m_new"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p2.qpg".to_string(), Action::Download)]
    );
}

#[test]
fn plan_new_both_sides_merges_when_different_and_noop_when_same() {
    let mut local = BTreeMap::new();
    local.insert("folders.ini".to_string(), sig("m_same"));
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_local"));
    let base = SyncState::default();
    let mut remote = BTreeMap::new();
    remote.insert("folders.ini".to_string(), rem("id_f", "m_same"));
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id_p", "m_remote"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![
            ("folders.ini".to_string(), Action::Noop),
            ("notebooks/nb1/p1.qpg".to_string(), Action::Merge),
        ]
    );
}

#[test]
fn plan_gone_locally_unchanged_remote_trashes_remote() {
    let local = BTreeMap::new();
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_base"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::TrashRemote)]
    );
}

#[test]
fn plan_gone_locally_changed_remote_downloads() {
    // Edit beats delete symmetrically when remote was edited after local deletion
    let local = BTreeMap::new();
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_remote"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Download)]
    );
}

#[test]
fn plan_gone_remotely_unchanged_local_trashes_local() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_base"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let remote = BTreeMap::new();

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::TrashLocal)]
    );
}

#[test]
fn plan_gone_remotely_changed_local_uploads() {
    // Edit beats delete
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_local_edit"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let remote = BTreeMap::new();

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Upload)]
    );
}

#[test]
fn plan_gone_both_forgets_base() {
    let local = BTreeMap::new();
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let remote = BTreeMap::new();

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::ForgetBase)]
    );
}

#[test]
fn plan_ignores_mtimes() {
    let tmp = TempDir::new("mtimes");
    let content = b"name=Clock Skew Test\npages=1\n";
    let path = tmp.write_file("notebooks/nb1/notebook.ini", content);

    let first_scan = scan_local(tmp.path()).expect("first scan");
    let md5 = first_scan.files["notebooks/nb1/notebook.ini"].md5.clone();

    // Shift file mtime far into the past (simulate device clocks disagreeing by years)
    let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    let skewed = SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800); // 2000-01-01
    f.set_modified(skewed).expect("set skewed mtime");
    drop(f);

    let second_scan = scan_local(tmp.path()).expect("second scan");
    assert_eq!(second_scan, first_scan);

    let base = base_with(&[("notebooks/nb1/notebook.ini", &md5, "id-nb-ini")]);
    let mut remote = BTreeMap::new();
    remote.insert(
        "notebooks/nb1/notebook.ini".to_string(),
        RemoteFile {
            id: "id-nb-ini".to_string(),
            md5,
            size: content.len() as u64,
        },
    );

    assert_eq!(
        plan(&second_scan.files, &second_scan.skipped, &base, &remote),
        vec![("notebooks/nb1/notebook.ini".to_string(), Action::Noop)]
    );
}

#[test]
fn scan_local_empty_root_and_missing_root_and_top_symlink() {
    let tmp = TempDir::new("scan_edge");
    assert_eq!(
        scan_local(tmp.path()).expect("empty root"),
        ScanResult::default()
    );

    let missing = tmp.path().join("no-such-dir");
    assert_eq!(
        scan_local(&missing).expect_err("missing root").kind(),
        ErrorKind::NotFound
    );

    #[cfg(unix)]
    {
        let target = tmp.write_file("settings.ini", b"secret\n");
        symlink(&target, tmp.path().join("folders.ini")).expect("symlink folders.ini");
        let scan = scan_local(tmp.path()).expect("symlinked folders.ini ignored");
        assert!(scan.files.is_empty());
    }
}

#[test]
fn state_save_removes_stale_notebook_file_and_load_survives_non_utf8_line() {
    let tmp = TempDir::new("stale_and_utf8");
    let state_dir = tmp.path().join("state");

    let mut state = SyncState::default();
    state.files.insert(
        "notebooks/nb1/p1.qpg".to_string(),
        BaseEntry {
            md5: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            drive_id: "d1".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "notebooks/nb2/p1.qpg".to_string(),
        BaseEntry {
            md5: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            drive_id: "d2".to_string(),
            page: None,
        },
    );
    state.save(&state_dir).expect("initial save");
    assert!(state_dir.join("nb/nb2.txt").exists());

    // Removing all nb2 entries and calling full save() cleans up nb2.txt
    state.files.remove("notebooks/nb2/p1.qpg");
    state.save(&state_dir).expect("save after removing nb2");
    assert!(!state_dir.join("nb/nb2.txt").exists());
    assert_eq!(SyncState::load(&state_dir), state);

    // Non-UTF-8 line plus s-before-f line order in nb1.txt must not break loading valid entries
    let mut raw = Vec::new();
    raw.extend_from_slice(b"# Grimoire Drive sync state v1\n");
    raw.extend_from_slice(b"\xff\xfe invalid utf8 line\n");
    raw.extend_from_slice(
        b"s 0000000000000001 0000000000000002 0000000000000003 - notebooks/nb1/p1.qpg\n",
    );
    raw.extend_from_slice(b"f aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa d1 notebooks/nb1/p1.qpg\n");
    fs::write(state_dir.join("nb/nb1.txt"), &raw).unwrap();

    let loaded = SyncState::load(&state_dir);
    assert_eq!(
        loaded.files["notebooks/nb1/p1.qpg"],
        BaseEntry {
            md5: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            drive_id: "d1".to_string(),
            page: Some(PageBase {
                header: 1,
                critical: 2,
                safe: 3,
                strokes: Vec::new(),
            }),
        }
    );
}


#[test]
fn unreadable_local_file_is_not_trashed_remotely() {
    // Direct plan check: skipped exact file path gets Noop instead of TrashRemote
    let local = BTreeMap::new();
    let skipped = vec!["notebooks/nb1/p1.qpg".to_string()];
    let base = base_with(&[
        ("notebooks/nb1/p1.qpg", "m_base", "id1"),
        ("notebooks/nb1/p2.qpg", "m_base2", "id2"),
    ]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id1", "m_base"));
    remote.insert("notebooks/nb1/p2.qpg".to_string(), rem("id2", "m_base2"));

    assert_eq!(
        plan(&local, &skipped, &base, &remote),
        vec![
            ("notebooks/nb1/p1.qpg".to_string(), Action::Noop),
            ("notebooks/nb1/p2.qpg".to_string(), Action::TrashRemote),
        ]
    );

    // End-to-end with scan_local on an unreadable file (when not running as root)
    #[cfg(unix)]
    if unsafe { libc::geteuid() != 0 } {
        let mut tmp = TempDir::new("unreadable_file_plan");
        let p1 = tmp.write_file("notebooks/nb1/p1.qpg", b"page1");
        fs::set_permissions(&p1, fs::Permissions::from_mode(0o000)).expect("chmod 000");
        tmp.chmod_restore.push((p1, 0o644));

        let scan = scan_local(tmp.path()).expect("scan_local");
        assert!(!scan.files.contains_key("notebooks/nb1/p1.qpg"));
        assert!(scan.skipped.contains(&"notebooks/nb1/p1.qpg".to_string()));
        assert_eq!(
            plan(&scan.files, &scan.skipped, &base, &remote),
            vec![
                ("notebooks/nb1/p1.qpg".to_string(), Action::Noop),
                ("notebooks/nb1/p2.qpg".to_string(), Action::TrashRemote),
            ]
        );
    }
}

#[test]
fn unreadable_notebook_dir_is_not_trashed() {
    // Direct plan check: skipped `notebooks/nb1/` prefix protects every file under nb1/
    // without affecting sibling prefix `notebooks/nb10/`.
    let local = BTreeMap::new();
    let skipped = vec!["notebooks/nb1/".to_string()];
    let base = base_with(&[
        ("notebooks/nb1/notebook.ini", "m_ini", "id_ini"),
        ("notebooks/nb1/p1.qpg", "m_p1", "id_p1"),
        ("notebooks/nb1/bg/000001.png", "m_bg", "id_bg"),
        ("notebooks/nb10/p1.qpg", "m_other", "id_other"),
    ]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/notebook.ini".to_string(), rem("id_ini", "m_ini"));
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id_p1", "m_p1"));
    remote.insert(
        "notebooks/nb1/bg/000001.png".to_string(),
        rem("id_bg", "m_bg"),
    );
    remote.insert(
        "notebooks/nb10/p1.qpg".to_string(),
        rem("id_other", "m_other"),
    );

    assert_eq!(
        plan(&local, &skipped, &base, &remote),
        vec![
            ("notebooks/nb1/bg/000001.png".to_string(), Action::Noop),
            ("notebooks/nb1/notebook.ini".to_string(), Action::Noop),
            ("notebooks/nb1/p1.qpg".to_string(), Action::Noop),
            ("notebooks/nb10/p1.qpg".to_string(), Action::TrashRemote),
        ]
    );

    // End-to-end with scan_local on an unreadable notebook directory (when not root)
    #[cfg(unix)]
    if unsafe { libc::geteuid() != 0 } {
        let mut tmp = TempDir::new("unreadable_nb_dir");
        tmp.write_file("notebooks/nb1/notebook.ini", b"name=Locked\n");
        tmp.write_file("notebooks/nb1/p1.qpg", b"page1");
        tmp.write_file("notebooks/nb1/bg/000001.png", b"png");
        let nb1_dir = tmp.path().join("notebooks/nb1");
        fs::set_permissions(&nb1_dir, fs::Permissions::from_mode(0o000)).expect("chmod 000 dir");
        tmp.chmod_restore.push((nb1_dir, 0o755));

        let scan = scan_local(tmp.path()).expect("scan_local");
        assert!(scan.skipped.contains(&"notebooks/nb1/".to_string()));
        assert_eq!(
            plan(&scan.files, &scan.skipped, &base, &remote),
            vec![
                ("notebooks/nb1/bg/000001.png".to_string(), Action::Noop),
                ("notebooks/nb1/notebook.ini".to_string(), Action::Noop),
                ("notebooks/nb1/p1.qpg".to_string(), Action::Noop),
                ("notebooks/nb10/p1.qpg".to_string(), Action::TrashRemote),
            ]
        );
    }

    // Symlinked notebooks/ directory skips the whole `notebooks/` prefix
    #[cfg(unix)]
    {
        let tmp = TempDir::new("symlinked_notebooks_root");
        let external = tmp.path().join("external_notebooks");
        fs::create_dir_all(external.join("nb1")).unwrap();
        fs::write(external.join("nb1/p1.qpg"), b"page1").unwrap();
        symlink(&external, tmp.path().join("notebooks")).expect("symlink notebooks/");

        let scan = scan_local(tmp.path()).expect("scan_local symlinked notebooks");
        assert!(scan.files.is_empty());
        assert!(scan.skipped.contains(&"notebooks/".to_string()));
        assert_eq!(
            plan(&scan.files, &scan.skipped, &base, &remote),
            vec![
                ("notebooks/nb1/bg/000001.png".to_string(), Action::Noop),
                ("notebooks/nb1/notebook.ini".to_string(), Action::Noop),
                ("notebooks/nb1/p1.qpg".to_string(), Action::Noop),
                ("notebooks/nb10/p1.qpg".to_string(), Action::Noop),
            ]
        );
    }
}

#[test]
fn out_of_scope_remote_keys_ignored() {
    let mut local = BTreeMap::new();
    local.insert("settings.ini".to_string(), sig("m_local_settings"));
    local.insert("notebooks/nb1/thumb.pgm".to_string(), sig("m_thumb"));

    let base = base_with(&[
        ("sync/state/root.txt", "m_state", "id_state"),
        ("notebooks/nb1/p1.qpg.tmp", "m_tmp", "id_tmp"),
    ]);

    let mut remote = BTreeMap::new();
    remote.insert("sync/google.ini".to_string(), rem("id_g", "m_g"));
    remote.insert("settings.ini".to_string(), rem("id_s", "m_s"));
    remote.insert(
        "notebooks/nb1/.page-previews/p1.pgm".to_string(),
        rem("id_prev", "m_prev"),
    );
    remote.insert("folders.ini".to_string(), rem("id_f", "m_f"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("folders.ini".to_string(), Action::Download)]
    );
}

#[test]
fn state_save_writes_nb_files_before_root() {
    let tmp = TempDir::new("save_order");
    let state_dir = tmp.path().join("state");

    let mut state = SyncState::default();
    state.device = "dev1".to_string();
    state.folder_id = "fld1".to_string();
    state.changes_token = "10".to_string();
    state.files.insert(
        "notebooks/nb1/notebook.ini".to_string(),
        BaseEntry {
            md5: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            drive_id: "d-nb1".to_string(),
            page: None,
        },
    );
    state.save(&state_dir).expect("initial save");

    // Block nb2.txt with a directory so writing nb/nb2.txt fails mid-save.
    // Because nb/<id>.txt files must be written BEFORE root.txt, root.txt must
    // still contain the old changes_token ("10") after the failed save.
    fs::create_dir_all(state_dir.join("nb/nb2.txt")).unwrap();

    state.changes_token = "20".to_string();
    state
        .files
        .get_mut("notebooks/nb1/notebook.ini")
        .unwrap()
        .md5 = "11111111111111111111111111111111".to_string();
    state.files.insert(
        "notebooks/nb2/notebook.ini".to_string(),
        BaseEntry {
            md5: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            drive_id: "d-nb2".to_string(),
            page: None,
        },
    );

    assert!(
        state.save(&state_dir).is_err(),
        "save should fail when nb/nb2.txt is blocked by a directory"
    );

    let root_txt = fs::read_to_string(state_dir.join("root.txt")).unwrap();
    assert!(
        root_txt.contains("changes_token 10\n"),
        "root.txt must not be updated before nb/*.txt succeed:\n{root_txt}"
    );
    assert!(
        !root_txt.contains("changes_token 20"),
        "root.txt prematurely wrote new changes_token:\n{root_txt}"
    );
    let nb1_txt = fs::read_to_string(state_dir.join("nb/nb1.txt")).unwrap();
    assert!(
        nb1_txt.contains("11111111111111111111111111111111"),
        "nb1.txt should have been written before nb2.txt failed:\n{nb1_txt}"
    );
}

#[test]
fn unloadable_nb_file_not_deleted_on_save() {
    let mut tmp = TempDir::new("unloadable_nb");
    let state_dir = tmp.path().join("state");

    let mut initial = SyncState::default();
    initial.device = "dev1".to_string();
    initial.folder_id = "fld1".to_string();
    initial.changes_token = "1".to_string();
    initial.files.insert(
        "folders.ini".to_string(),
        BaseEntry {
            md5: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            drive_id: "d-f".to_string(),
            page: None,
        },
    );
    initial.files.insert(
        "notebooks/nb1/p1.qpg".to_string(),
        BaseEntry {
            md5: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            drive_id: "d-nb1".to_string(),
            page: None,
        },
    );
    initial.files.insert(
        "notebooks/nb_removed/p1.qpg".to_string(),
        BaseEntry {
            md5: "cccccccccccccccccccccccccccccccc".to_string(),
            drive_id: "d-rm".to_string(),
            page: None,
        },
    );
    initial.save(&state_dir).expect("initial save");

    // Corrupt nb file (no valid entries, only invalid bytes)
    let corrupt_path = state_dir.join("nb/nb_corrupt.txt");
    let corrupt_bytes = b"\xff\xfe\x00corrupt state file\n";
    fs::write(&corrupt_path, corrupt_bytes).unwrap();

    // Unreadable nb file (when not running as root)
    let unreadable_path = state_dir.join("nb/nb_unreadable.txt");
    let unreadable_bytes = b"# Grimoire Drive sync state v1\nf dddddddddddddddddddddddddddddddd d-u notebooks/nb_unreadable/p1.qpg\n";
    fs::write(&unreadable_path, unreadable_bytes).unwrap();

    #[cfg(unix)]
    let check_unreadable = unsafe { libc::geteuid() != 0 };
    #[cfg(not(unix))]
    let check_unreadable = false;

    if check_unreadable {
        #[cfg(unix)]
        {
            fs::set_permissions(&unreadable_path, fs::Permissions::from_mode(0o000))
                .expect("chmod 000");
            tmp.chmod_restore.push((unreadable_path.clone(), 0o644));
        }
    }

    let mut loaded = SyncState::load(&state_dir);
    assert!(!loaded.files.contains_key("notebooks/nb_corrupt/p1.qpg"));
    if check_unreadable {
        assert!(!loaded.files.contains_key("notebooks/nb_unreadable/p1.qpg"));
    }

    // Remove nb_removed cleanly and save
    loaded.files.remove("notebooks/nb_removed/p1.qpg");
    loaded.changes_token = "2".to_string();
    loaded.save(&state_dir).expect("save after load");

    // Cleanly-loaded then removed notebook IS deleted as stale
    assert!(!state_dir.join("nb/nb_removed.txt").exists());
    // Unloadable files are kept untouched
    assert!(corrupt_path.exists(), "corrupt nb file must not be deleted");
    assert_eq!(fs::read(&corrupt_path).unwrap(), corrupt_bytes);

    if check_unreadable {
        assert!(
            unreadable_path.exists(),
            "unreadable nb file must not be deleted on save"
        );
        // Even if permissions recover before another save of the same loaded state,
        // the tracked unloadable nb file still must not be deleted.
        #[cfg(unix)]
        fs::set_permissions(&unreadable_path, fs::Permissions::from_mode(0o644))
            .expect("restore perms");
        loaded.changes_token = "3".to_string();
        loaded.save(&state_dir).expect("second save");
        assert!(
            unreadable_path.exists(),
            "tracked unloadable nb file must remain on subsequent save"
        );
        assert_eq!(fs::read(&unreadable_path).unwrap(), unreadable_bytes);
    }
}

#[test]
fn state_roundtrip_empty_drive_id_and_root_non_notebook_entries() {
    let tmp = TempDir::new("roundtrip_edge");
    let state_dir = tmp.path().join("state");

    let p1_bytes = sample_page_bytes(&[7, 9]);
    let p1_base = page_base(&p1_bytes).expect("page_base");

    let mut state = SyncState::default();
    state.device = "dev-edge".to_string();
    state.folder_id = "fld-edge".to_string();
    state.changes_token = "42".to_string();
    // Empty drive_id on a root entry
    state.files.insert(
        "folders.ini".to_string(),
        BaseEntry {
            md5: md5_of(b"# folders\n"),
            drive_id: String::new(),
            page: None,
        },
    );
    // Empty drive_id on a notebook entry with spaces in rel and a PageBase
    state.files.insert(
        "notebooks/nb1/my page.qpg".to_string(),
        BaseEntry {
            md5: md5_of(&p1_bytes),
            drive_id: String::new(),
            page: Some(p1_base),
        },
    );
    // Non-notebook rel stored in root.txt
    state.files.insert(
        "custom/extra file.ini".to_string(),
        BaseEntry {
            md5: md5_of(b"extra"),
            drive_id: "drv-extra".to_string(),
            page: None,
        },
    );
    // Invalid notebook id rel stored in root.txt (never under nb/)
    state.files.insert(
        "notebooks/bad.id/p1.qpg".to_string(),
        BaseEntry {
            md5: md5_of(b"bad-id"),
            drive_id: String::new(),
            page: None,
        },
    );

    state.save(&state_dir).expect("save edge state");

    let root_txt = fs::read_to_string(state_dir.join("root.txt")).expect("read root.txt");
    assert!(root_txt.contains("custom/extra file.ini"));
    assert!(root_txt.contains("notebooks/bad.id/p1.qpg"));
    assert!(!state_dir.join("nb/bad.id.txt").exists());

    let nb1_txt = fs::read_to_string(state_dir.join("nb/nb1.txt")).expect("read nb1.txt");
    let expected_empty_id_line = format!("f {}  notebooks/nb1/my page.qpg", md5_of(&p1_bytes));
    assert!(
        nb1_txt.lines().any(|l| l == expected_empty_id_line),
        "expected empty drive_id line in nb1.txt:\n{nb1_txt}"
    );

    let loaded = SyncState::load(&state_dir);
    assert_eq!(loaded, state);
}

#[test]
fn conflict_copy_files_are_out_of_scope() {
    assert!(!in_scope(
        "notebooks/nb1/source.ini.conflict-phone-20261226-120000"
    ));
    assert!(!in_scope(
        "notebooks/nb1/bg/1.png.conflict-kindle-20261226-120000"
    ));
    assert!(!in_scope("folders.ini.conflict-phone-20261226-120000"));
}

#[test]
fn plan_drive_id_changed_with_unchanged_local_merges() {
    let mut local = BTreeMap::new();
    local.insert("notebooks/nb1/p1.qpg".to_string(), sig("m_base"));
    let base = base_with(&[("notebooks/nb1/p1.qpg", "m_base", "id1")]);
    let mut remote = BTreeMap::new();
    remote.insert("notebooks/nb1/p1.qpg".to_string(), rem("id2", "m_remote"));

    assert_eq!(
        plan(&local, &[], &base, &remote),
        vec![("notebooks/nb1/p1.qpg".to_string(), Action::Merge)]
    );
}

// ---- md5 cache ----

/// Gives `p` an mtime safely in the past (a just-written file is never cached).
fn set_mtime_ago(p: &Path, secs: u64) -> SystemTime {
    let t = SystemTime::now() - Duration::from_secs(secs);
    set_mtime(p, t);
    t
}

fn set_mtime(p: &Path, t: SystemTime) {
    fs::File::options()
        .write(true)
        .open(p)
        .expect("open for mtime")
        .set_modified(t)
        .expect("set mtime");
}

/// One scan with the cache loaded from and saved to `state`; returns it and the files hashed.
fn cached_scan(root: &Path, state: &Path) -> (ScanResult, usize) {
    let mut cache = Md5Cache::load(state);
    let scan = scan_local_cached(root, &mut cache).expect("scan");
    cache.save(state).expect("save cache");
    let hashed = cache.hashed();
    (scan, hashed)
}

#[test]
fn md5_cache_skips_unchanged_files() {
    let root = TempDir::new("md5c-skip");
    let state = TempDir::new("md5c-skip-state");
    for (rel, bytes) in [
        ("folders.ini", &b"Work\n"[..]),
        ("notebooks/nb1/p1.qpg", b"page one"),
        ("notebooks/nb1/bg/a b.png", b"png bytes"),
    ] {
        set_mtime_ago(&root.write_file(rel, bytes), 60);
    }

    let (first, hashed) = cached_scan(root.path(), state.path());
    assert_eq!(hashed, 3);
    assert!(state.path().join(MD5_CACHE_FILE).is_file());

    let (second, hashed) = cached_scan(root.path(), state.path());
    assert_eq!(hashed, 0, "nothing changed, nothing hashed");
    assert_eq!(second, first);
    assert_eq!(second, scan_local(root.path()).unwrap(), "same result as an uncached scan");
}

#[test]
fn md5_cache_rehashes_on_change_same_size() {
    let root = TempDir::new("md5c-same");
    let state = TempDir::new("md5c-same-state");
    let p = root.write_file("notebooks/nb1/p1.qpg", b"aaaa");
    set_mtime_ago(&p, 120);
    let other = root.write_file("notebooks/nb1/p2.qpg", b"kept");
    set_mtime_ago(&other, 120);
    assert_eq!(cached_scan(root.path(), state.path()).1, 2);

    // Same size, new mtime.
    fs::write(&p, b"bbbb").unwrap();
    let mtime = set_mtime_ago(&p, 60);
    let (scan, hashed) = cached_scan(root.path(), state.path());
    assert_eq!(hashed, 1);
    assert_eq!(scan.files["notebooks/nb1/p1.qpg"].md5, md5_of(b"bbbb"));

    // Same size and the old mtime put back: the ctime still tells.
    std::thread::sleep(Duration::from_millis(50));
    fs::write(&p, b"cccc").unwrap();
    set_mtime(&p, mtime);
    let (scan, hashed) = cached_scan(root.path(), state.path());
    assert_eq!(hashed, 1);
    assert_eq!(scan.files["notebooks/nb1/p1.qpg"].md5, md5_of(b"cccc"));
}

#[test]
fn md5_cache_does_not_trust_a_fresh_mtime() {
    // FAT mtimes have 2 s steps: a file written moments ago may change again unseen.
    let root = TempDir::new("md5c-fresh");
    let state = TempDir::new("md5c-fresh-state");
    root.write_file("notebooks/nb1/p1.qpg", b"just written");
    assert_eq!(cached_scan(root.path(), state.path()).1, 1);
    assert_eq!(cached_scan(root.path(), state.path()).1, 1);
}

#[test]
fn corrupt_md5_cache_is_ignored() {
    let root = TempDir::new("md5c-corrupt");
    let state = TempDir::new("md5c-corrupt-state");
    set_mtime_ago(&root.write_file("notebooks/nb1/p1.qpg", b"page"), 60);
    let cache_file = state.path().join(MD5_CACHE_FILE);
    let (want, _) = cached_scan(root.path(), state.path());
    let good = fs::read_to_string(&cache_file).unwrap();
    let md5 = md5_of(b"page");
    assert!(good.contains(&md5));

    let damaged: [Vec<u8>; 4] = [
        b"\xff\xfe garbage\0".to_vec(),
        // Cut short.
        good.as_bytes()[..good.len() - 7].to_vec(),
        // One md5 digit flipped: the file's own checksum no longer fits.
        good.replace(&md5, &md5_of(b"other")).into_bytes(),
        Vec::new(),
    ];
    for (i, bytes) in damaged.iter().enumerate() {
        fs::write(&cache_file, bytes).unwrap();
        let (scan, hashed) = cached_scan(root.path(), state.path());
        assert_eq!(hashed, 1, "case {i}: rehash");
        assert_eq!(scan, want, "case {i}");
    }
    assert_eq!(cached_scan(root.path(), state.path()).1, 0, "rewritten cleanly");
}

#[test]
fn md5_cache_v2_omits_inode_and_upgrades_v1() {
    use std::os::unix::fs::MetadataExt;
    let root = TempDir::new("md5c-v2");
    let state = TempDir::new("md5c-v2-state");
    let p = root.write_file("notebooks/nb1/p1.qpg", b"page bytes");
    set_mtime_ago(&p, 60);
    let m = fs::metadata(&p).unwrap();

    // A legacy v1 cache with an inode column is cleanly ignored and upgraded to v2.
    let v1_body = format!(
        "# Grimoire Drive sync md5 cache v1\n{} {} {} {} {} {} {} notebooks/nb1/p1.qpg\n",
        md5_of(b"page bytes"),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
        m.ino() + 999
    );
    let v1 = format!("{v1_body}end {}\n", md5_of(v1_body.as_bytes()));
    let cache_file = state.path().join(MD5_CACHE_FILE);
    fs::write(&cache_file, v1).unwrap();

    let (_, hashed1) = cached_scan(root.path(), state.path());
    assert_eq!(hashed1, 1, "v1 cache ignored and hashed once");

    let v2 = fs::read_to_string(&cache_file).unwrap();
    let mut lines = v2.lines();
    assert_eq!(lines.next(), Some("# Grimoire Drive sync md5 cache v2"));
    let entry = lines.next().expect("entry line");
    // Format: md5 size mtime_s mtime_ns ctime_s ctime_ns rel (no inode column).
    let parts: Vec<&str> = entry.splitn(7, ' ').collect();
    assert_eq!(parts.len(), 7);
    assert_eq!(parts[6], "notebooks/nb1/p1.qpg");

    let (_, hashed2) = cached_scan(root.path(), state.path());
    assert_eq!(hashed2, 0, "v2 cache hits on second scan");
}

#[test]
fn folders_txt_roundtrips_and_clears_with_changes_token() {
    use grimoire::gsync_state::{SlowFiles, FOLDERS_FILE};

    let tmp = TempDir::new("folders-txt");
    let state_dir = tmp.path().join("state");

    let mut state = SyncState::default();
    state.device = "phone".to_string();
    state.folder_id = "drv-root".to_string();
    state.changes_token = "42".to_string();
    state.folders.insert("notebooks".to_string(), "fld-nbs".to_string());
    state.folders.insert("notebooks/nb 1".to_string(), "fld-nb1".to_string());
    state.folders.insert("notebooks/nb 1/bg".to_string(), "fld-nb1-bg".to_string());
    state.save(&state_dir).expect("save with folders");

    let folders_path = state_dir.join(FOLDERS_FILE);
    assert!(folders_path.is_file(), "folders.txt must be written");
    let raw = fs::read_to_string(&folders_path).unwrap();
    assert!(raw.starts_with("# Grimoire Drive sync folders v1\n"));
    assert!(raw.contains("d fld-nb1 notebooks/nb 1\n"));

    let loaded = SyncState::load(&state_dir);
    assert_eq!(loaded, state);
    assert!(!loaded.has_unloadable());

    // Garbled lines in folders.txt are skipped without dropping valid ones.
    let mut with_garbled = raw;
    with_garbled.push_str("bad-line\nd missing_rel\n");
    fs::write(&folders_path, with_garbled).unwrap();
    let loaded_garbled = SyncState::load(&state_dir);
    assert_eq!(loaded_garbled.folders, state.folders);

    // Clearing changes_token clears folders and removes folders.txt on save.
    state.clear_changes_token();
    assert!(state.changes_token.is_empty());
    assert!(state.folders.is_empty());
    state.save(&state_dir).expect("save cleared");
    assert!(!folders_path.exists(), "folders.txt must be removed when folders is empty");

    // SlowFiles::is_empty reflects whether any files are tracked at run start.
    let slow = SlowFiles::load(&state_dir);
    assert!(slow.is_empty());
}

// ---- selective sync scope, policies, hydration, and pruning ----

#[test]
fn category_of_and_in_scope_with_all_five_categories_and_exclusions() {
    use grimoire::gsync_state::{
        category_of, dir_category_of, in_scope_with, CategoryPolicy, SyncCategory, SyncScope,
    };

    assert_eq!(category_of("folders.ini"), Some(SyncCategory::Notebooks));
    assert_eq!(category_of("folder-looks.ini"), Some(SyncCategory::Notebooks));
    assert_eq!(category_of("notebooks/nb1/p1.qpg"), Some(SyncCategory::Notebooks));
    assert_eq!(category_of("notebooks/nb1/bg/1.png"), Some(SyncCategory::Notebooks));

    assert_eq!(category_of("stickers/star.qpg"), Some(SyncCategory::Stickers));
    assert_eq!(category_of("stickers/My Sticker.QPG"), Some(SyncCategory::Stickers));
    assert_eq!(category_of("stickers/a.b.qpg"), Some(SyncCategory::Stickers));
    // Stickers must be single-segment, non-dot, non-excluded, .qpg
    assert_eq!(category_of("stickers/sub/star.qpg"), None);
    assert_eq!(category_of("stickers/.hidden.qpg"), None);
    assert_eq!(category_of("stickers/star.png"), None);
    assert_eq!(category_of("stickers/star.qpg.tmp"), None);
    assert_eq!(category_of("stickers/star.qpg.conflict-phone-20261226-120000"), None);
    assert_eq!(category_of("stickers/.qpg"), None);

    assert_eq!(category_of("snip-order.txt"), Some(SyncCategory::Snips));
    assert_eq!(category_of("snips/clip1.png"), Some(SyncCategory::Snips));
    assert_eq!(category_of("snips/Clip 2.PNG"), Some(SyncCategory::Snips));
    // Snips exclusions: never snip-pinned.txt, no subdirs, must be .png
    assert_eq!(category_of("snip-pinned.txt"), None);
    assert_eq!(category_of("snips/sub/clip1.png"), None);
    assert_eq!(category_of("snips/.hidden.png"), None);
    assert_eq!(category_of("snips/clip1.jpg"), None);
    assert_eq!(category_of("snips/clip1.png.tmp"), None);

    assert_eq!(category_of("templates/grid.png"), Some(SyncCategory::Templates));
    assert_eq!(category_of("templates/sub/planner.pdf"), Some(SyncCategory::Templates));
    assert_eq!(category_of("templates/README.txt"), Some(SyncCategory::Templates));
    // Templates exclusions: .cache, .bad, .tmp, dotfiles
    assert_eq!(category_of("templates/.cache/abc.pgm"), None);
    assert_eq!(category_of("templates/.bad/x.png"), None);
    assert_eq!(category_of("templates/broken.bad"), None);
    assert_eq!(category_of("templates/sub/broken.bad"), None);
    assert_eq!(category_of("templates/grid.png.tmp"), None);
    assert_eq!(category_of("templates/.hidden.png"), None);

    assert_eq!(category_of("photos/pic.jpg"), Some(SyncCategory::Photos));
    assert_eq!(category_of("photos/2026/trip/img.png"), Some(SyncCategory::Photos));
    assert_eq!(category_of("photos/.cache/thumb.pgm"), None);
    assert_eq!(category_of("photos/pic.jpg.tmp"), None);
    assert_eq!(category_of("photos/pic.jpg.conflict-kindle-20261226-000000"), None);

    // Directory categories
    assert_eq!(dir_category_of("notebooks"), Some(SyncCategory::Notebooks));
    assert_eq!(dir_category_of("notebooks/nb1/bg"), Some(SyncCategory::Notebooks));
    assert_eq!(dir_category_of("stickers"), Some(SyncCategory::Stickers));
    assert_eq!(dir_category_of("stickers/sub"), None);
    assert_eq!(dir_category_of("snips"), Some(SyncCategory::Snips));
    assert_eq!(dir_category_of("snips/sub"), None);
    assert_eq!(dir_category_of("templates"), Some(SyncCategory::Templates));
    assert_eq!(dir_category_of("templates/custom"), Some(SyncCategory::Templates));
    assert_eq!(dir_category_of("templates/.cache"), None);
    assert_eq!(dir_category_of("photos"), Some(SyncCategory::Photos));
    assert_eq!(dir_category_of("photos/2026"), Some(SyncCategory::Photos));
    assert_eq!(dir_category_of("photos/.hidden"), None);

    // in_scope stays notebooks-only; in_scope_with honors SyncScope
    let rec = SyncScope::recommended();
    assert!(!in_scope("stickers/star.qpg"));
    assert!(in_scope_with("stickers/star.qpg", &rec));
    assert!(in_scope_with("snips/c1.png", &rec));
    assert!(in_scope_with("snip-order.txt", &rec));
    assert!(in_scope_with("templates/grid.png", &rec));
    assert!(!in_scope_with("photos/pic.jpg", &rec));

    let only_photos = SyncScope {
        notebooks: CategoryPolicy::OFF,
        stickers: CategoryPolicy::OFF,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::RECEIVE_ONLY,
    };
    assert!(!in_scope_with("folders.ini", &only_photos));
    assert!(in_scope_with("photos/pic.jpg", &only_photos));
}

#[test]
fn scope_ini_load_save_roundtrip_and_missing_default() {
    use grimoire::gsync_state::{
        load_sync_scope, save_sync_scope, CategoryPolicy, SyncScope, SCOPE_FILE,
    };

    let tmp = TempDir::new("scope-ini");
    // Missing file returns recommended()
    assert_eq!(load_sync_scope(tmp.path()), SyncScope::recommended());

    let custom = SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::RECEIVE_ONLY,
        snips: CategoryPolicy::SEND_ONLY,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::BOTH,
    };
    save_sync_scope(tmp.path(), &custom).expect("save scope.ini");
    assert!(tmp.path().join(SCOPE_FILE).is_file());
    assert_eq!(load_sync_scope(tmp.path()), custom);

    // Partial file with comments and unknown lines overrides recommended defaults
    fs::write(
        tmp.path().join(SCOPE_FILE),
        "# comment\n; semicolon\nunknown=rw\nstickers=invalid\nphotos=r\ntemplates=w\n",
    )
    .unwrap();
    let loaded = load_sync_scope(tmp.path());
    assert_eq!(loaded.notebooks, CategoryPolicy::BOTH);
    assert_eq!(loaded.stickers, CategoryPolicy::BOTH); // invalid ignored -> recommended default
    assert_eq!(loaded.snips, CategoryPolicy::BOTH);
    assert_eq!(loaded.templates, CategoryPolicy::SEND_ONLY);
    assert_eq!(loaded.photos, CategoryPolicy::RECEIVE_ONLY);
}

#[test]
fn plan_scoped_enforces_both_receive_only_send_only_and_off() {
    use grimoire::gsync_state::{plan_scoped, CategoryPolicy, SyncScope};

    // ReceiveOnly category (Stickers)
    let recv_scope = SyncScope {
        notebooks: CategoryPolicy::OFF,
        stickers: CategoryPolicy::RECEIVE_ONLY,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
    };
    let mut local = BTreeMap::new();
    local.insert("stickers/new_local.qpg".to_string(), sig("m_loc"));
    local.insert("stickers/edit_local.qpg".to_string(), sig("m_edit"));
    local.insert("stickers/del_rem_unchanged.qpg".to_string(), sig("m_base"));
    local.insert("stickers/del_rem_edited.qpg".to_string(), sig("m_loc_edit"));
    local.insert("stickers/both_edit.qpg".to_string(), sig("m_l2"));
    local.insert("stickers/rem_edit.qpg".to_string(), sig("m_base"));
    local.insert("folders.ini".to_string(), sig("m_off")); // disabled category ignored

    let base = base_with(&[
        ("stickers/edit_local.qpg", "m_base", "id_el"),
        ("stickers/del_loc_rem_same.qpg", "m_base", "id_dl"),
        ("stickers/del_loc_rem_edit.qpg", "m_base", "id_dle"),
        ("stickers/del_rem_unchanged.qpg", "m_base", "id_dru"),
        ("stickers/del_rem_edited.qpg", "m_base", "id_dre"),
        ("stickers/both_edit.qpg", "m_base", "id_be"),
        ("stickers/rem_edit.qpg", "m_base", "id_re"),
        ("stickers/gone_both.qpg", "m_base", "id_gb"),
    ]);

    let mut remote = BTreeMap::new();
    remote.insert("stickers/new_rem.qpg".to_string(), rem("id_nr", "m_rem"));
    remote.insert("stickers/edit_local.qpg".to_string(), rem("id_el", "m_base"));
    remote.insert("stickers/del_loc_rem_same.qpg".to_string(), rem("id_dl", "m_base"));
    remote.insert("stickers/del_loc_rem_edit.qpg".to_string(), rem("id_dle", "m_rem2"));
    remote.insert("stickers/both_edit.qpg".to_string(), rem("id_be", "m_r2"));
    remote.insert("stickers/rem_edit.qpg".to_string(), rem("id_re", "m_r3"));

    let got_recv: BTreeMap<String, Action> =
        plan_scoped(&local, &[], &base, &remote, &recv_scope)
            .into_iter()
            .collect();
    assert!(!got_recv.contains_key("folders.ini"), "Off category excluded");
    assert_eq!(got_recv["stickers/new_local.qpg"], Action::Noop);
    assert_eq!(got_recv["stickers/edit_local.qpg"], Action::Noop);
    assert_eq!(got_recv["stickers/new_rem.qpg"], Action::Download);
    assert_eq!(got_recv["stickers/rem_edit.qpg"], Action::Download);
    assert_eq!(got_recv["stickers/del_loc_rem_same.qpg"], Action::Noop);
    assert_eq!(got_recv["stickers/del_loc_rem_edit.qpg"], Action::Download);
    assert_eq!(got_recv["stickers/del_rem_unchanged.qpg"], Action::TrashLocal);
    // Locally edited while remotely deleted -> ForgetBase (never trash local, clear ghost drive_id)
    assert_eq!(got_recv["stickers/del_rem_edited.qpg"], Action::ForgetBase);
    assert_eq!(got_recv["stickers/both_edit.qpg"], Action::Merge);
    assert_eq!(got_recv["stickers/gone_both.qpg"], Action::ForgetBase);

    // SendOnly category (Stickers)
    let send_scope = SyncScope {
        stickers: CategoryPolicy::SEND_ONLY,
        ..recv_scope
    };
    let got_send: BTreeMap<String, Action> =
        plan_scoped(&local, &[], &base, &remote, &send_scope)
            .into_iter()
            .collect();
    assert_eq!(got_send["stickers/new_local.qpg"], Action::Upload);
    assert_eq!(got_send["stickers/edit_local.qpg"], Action::Upload);
    assert_eq!(got_send["stickers/new_rem.qpg"], Action::Noop);
    assert_eq!(got_send["stickers/rem_edit.qpg"], Action::Noop);
    assert_eq!(got_send["stickers/del_loc_rem_same.qpg"], Action::TrashRemote);
    assert_eq!(got_send["stickers/del_loc_rem_edit.qpg"], Action::Noop);
    assert_eq!(got_send["stickers/del_rem_unchanged.qpg"], Action::Noop);
    assert_eq!(got_send["stickers/del_rem_edited.qpg"], Action::Upload);
    assert_eq!(got_send["stickers/both_edit.qpg"], Action::Merge);
    assert_eq!(got_send["stickers/gone_both.qpg"], Action::ForgetBase);
}

#[test]
fn hydrated_roundtrip_legacy_compat_and_prune_disabled_categories() {
    use grimoire::gsync_state::{
        prune_disabled_categories, CategoryPolicy, SyncCategory, SyncScope,
    };

    let tmp = TempDir::new("hydrated-prune");
    let state_dir = tmp.path().join("state");

    // 1. Legacy root.txt with changes_token and NO hydrated line defaults hydrated to {Notebooks}
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(
        state_dir.join("root.txt"),
        "# Grimoire Drive sync state v1\ndevice phone\nfolder_id drv-root\nchanges_token 55\n",
    )
    .unwrap();
    let legacy = SyncState::load(&state_dir);
    assert_eq!(legacy.changes_token, "55");
    assert_eq!(
        legacy.hydrated.iter().copied().collect::<Vec<_>>(),
        vec![SyncCategory::Notebooks]
    );

    // 2. Explicit hydrated set round-trips cleanly
    let mut state = SyncState::default();
    state.device = "phone".to_string();
    state.folder_id = "drv-root".to_string();
    state.changes_token = "77".to_string();
    state.hydrated.insert(SyncCategory::Notebooks);
    state.hydrated.insert(SyncCategory::Stickers);
    state.hydrated.insert(SyncCategory::Templates);
    state.files.insert(
        "folders.ini".to_string(),
        BaseEntry {
            md5: md5_of(b"f"),
            drive_id: "d-f".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "stickers/a.qpg".to_string(),
        BaseEntry {
            md5: md5_of(b"s"),
            drive_id: "d-s".to_string(),
            page: None,
        },
    );
    state.files.insert(
        "templates/sub/g.png".to_string(),
        BaseEntry {
            md5: md5_of(b"t"),
            drive_id: "d-t".to_string(),
            page: None,
        },
    );
    state.folders.insert("notebooks".to_string(), "fld-nb".to_string());
    state.folders.insert("stickers".to_string(), "fld-st".to_string());
    state.folders.insert("templates".to_string(), "fld-tp".to_string());
    state.folders.insert("templates/sub".to_string(), "fld-tps".to_string());

    state.save(&state_dir).expect("save hydrated state");
    let loaded = SyncState::load(&state_dir);
    assert_eq!(loaded, state);

    // 3. prune_disabled_categories removes files, folders, and hydrated for OFF categories only
    let mut pruned = loaded;
    let scope = SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::OFF,
        snips: CategoryPolicy::OFF,
        templates: CategoryPolicy::RECEIVE_ONLY,
        photos: CategoryPolicy::OFF,
    };
    prune_disabled_categories(&mut pruned, &scope);
    assert!(pruned.files.contains_key("folders.ini"));
    assert!(!pruned.files.contains_key("stickers/a.qpg"));
    assert!(pruned.files.contains_key("templates/sub/g.png"));
    assert!(pruned.folders.contains_key("notebooks"));
    assert!(!pruned.folders.contains_key("stickers"));
    assert!(pruned.folders.contains_key("templates"));
    assert!(pruned.folders.contains_key("templates/sub"));
    assert!(pruned.hydrated.contains(&SyncCategory::Notebooks));
    assert!(!pruned.hydrated.contains(&SyncCategory::Stickers));
    assert!(pruned.hydrated.contains(&SyncCategory::Templates));
}

#[test]
fn scan_local_scoped_walks_enabled_assets_and_respects_exclusions() {
    use grimoire::gsync_state::{scan_local_scoped, CategoryPolicy, SyncScope};

    let tmp = TempDir::new("scan-scoped");
    tmp.write_file("folders.ini", b"Work\n");
    tmp.write_file("stickers/star.qpg", b"sticker1");
    tmp.write_file("stickers/ignore.png", b"not-qpg");
    tmp.write_file("stickers/nested/deep.qpg", b"nested");
    tmp.write_file("snip-order.txt", b"s1.png\n");
    tmp.write_file("snip-pinned.txt", b"s1.png\n");
    tmp.write_file("snips/s1.png", b"png1");
    tmp.write_file("snips/ignore.txt", b"txt");
    tmp.write_file("templates/grid.png", b"tpl1");
    tmp.write_file("templates/sub/plan.pdf", b"tpl2");
    tmp.write_file("templates/.cache/grid.pgm", b"cache");
    tmp.write_file("templates/corrupt.bad", b"bad");
    tmp.write_file("photos/2026/a.jpg", b"jpg1");
    tmp.write_file("photos/.thumb/a.pgm", b"thumb");

    let all_on = SyncScope {
        notebooks: CategoryPolicy::BOTH,
        stickers: CategoryPolicy::BOTH,
        snips: CategoryPolicy::BOTH,
        templates: CategoryPolicy::BOTH,
        photos: CategoryPolicy::BOTH,
    };
    let mut cache = Md5Cache::default();
    let scan = scan_local_scoped(tmp.path(), &mut cache, &all_on).expect("scan all");
    let keys: Vec<&str> = scan.files.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec![
            "folders.ini",
            "photos/2026/a.jpg",
            "snip-order.txt",
            "snips/s1.png",
            "stickers/star.qpg",
            "templates/grid.png",
            "templates/sub/plan.pdf",
        ]
    );

    // Disabling templates & photos omits them
    let subset = SyncScope {
        templates: CategoryPolicy::OFF,
        photos: CategoryPolicy::OFF,
        ..all_on
    };
    let scan2 = scan_local_scoped(tmp.path(), &mut cache, &subset).expect("scan subset");
    let keys2: Vec<&str> = scan2.files.keys().map(String::as_str).collect();
    assert_eq!(
        keys2,
        vec!["folders.ini", "snip-order.txt", "snips/s1.png", "stickers/star.qpg"]
    );
}



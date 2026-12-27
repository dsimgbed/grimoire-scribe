use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use grimoire::gsync_ini::{
    clashing_pages, merge_lines, merge_notebook_ini, renumber_page, renumber_page_with, IniMerge,
    RenumberOutcome,
};

struct TempNbDir(PathBuf);

impl TempNbDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "grimoire-test-gsync-ini-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp notebook dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempNbDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ini_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        if k == key { Some(v) } else { None }
    })
}

#[test]
fn pages_sequence_merge() {
    let base = "# Grimoire notebook\nname=Notes\npages=1,2,3\nnext_page_id=4\n";
    let local = "# Grimoire notebook\nname=Notes\npages=1,2,4,3\nnext_page_id=5\n";
    let remote = "# Grimoire notebook\nname=Notes\npages=1,3,5\nnext_page_id=6\n";

    let IniMerge {
        text,
        removed_pages,
        log,
    } = merge_notebook_ini(base, local, remote).expect("valid notebook.ini");

    assert_eq!(ini_value(&text, "pages"), Some("1,4,3,5"));
    assert_eq!(removed_pages, vec![2]);
    assert_eq!(ini_value(&text, "next_page_id"), Some("6"));
    assert!(log.is_empty(), "unexpected conflict log: {log:?}");
}

#[test]
fn next_page_id_is_max() {
    let base = "pages=1,2\nnext_page_id=3\n";
    let local_higher = merge_notebook_ini(
        base,
        "pages=1,2,9\nnext_page_id=10\n",
        "pages=1,2,5\nnext_page_id=6\n",
    )
    .unwrap();
    assert_eq!(ini_value(&local_higher.text, "next_page_id"), Some("10"));

    let remote_higher = merge_notebook_ini(
        base,
        "pages=1,2,4\nnext_page_id=5\n",
        "pages=1,2,11\nnext_page_id=12\n",
    )
    .unwrap();
    assert_eq!(ini_value(&remote_higher.text, "next_page_id"), Some("12"));

    // Even if both sides carried a stale next_page_id below the highest page id,
    // the merged next_page_id stays strictly above all merged page ids.
    let stale_next = merge_notebook_ini(
        base,
        "pages=1,2,9\nnext_page_id=4\n",
        "pages=1,2,3\nnext_page_id=4\n",
    )
    .unwrap();
    assert_eq!(ini_value(&stale_next.text, "next_page_id"), Some("10"));
}

#[test]
fn scalar_both_changed_remote_wins_and_logs() {
    let base = "name=Original\nfolder=Inbox\npaper=1\ncreated=100\nmodified=200\nlast_page=0\npages=1\nnext_page_id=2\n";
    let local = "name=LocalName\nfolder=Inbox\npaper=2\ncreated=100\nmodified=250\nlast_page=1\npages=1\nnext_page_id=2\n";
    let remote = "name=RemoteName\nfolder=Archive\npaper=3\ncreated=100\nmodified=220\nlast_page=0\npages=1\nnext_page_id=2\n";

    let res = merge_notebook_ini(base, local, remote).unwrap();

    assert_eq!(ini_value(&res.text, "name"), Some("RemoteName"));
    assert_eq!(ini_value(&res.text, "folder"), Some("Archive"));
    assert_eq!(ini_value(&res.text, "paper"), Some("3"));
    assert_eq!(res.log.len(), 2, "expected 2 conflict logs, got: {:?}", res.log);
    assert!(res.log.iter().any(|m| m.contains("name")));
    assert!(res.log.iter().any(|m| m.contains("paper")));
    assert!(!res.log.iter().any(|m| m.contains("folder")));
}

#[test]
fn unknown_lines_union() {
    let base = "# Grimoire notebook\nname=N\npages=1\nnext_page_id=2\nfuture_shared=keep\n";
    let local = "# Grimoire notebook\nname=N\npages=1\nnext_page_id=2\nfuture_shared=keep\nfuture_local=a = b\nraw_local_line\n";
    let remote = "# Grimoire notebook\nname=N\npages=1\nnext_page_id=2\nfuture_shared=keep\nfuture_remote=x:y\nraw_remote_line\n";

    let res = merge_notebook_ini(base, local, remote).unwrap();
    let lines: Vec<&str> = res.text.lines().collect();

    assert_eq!(lines.iter().filter(|&&l| l == "future_shared=keep").count(), 1);
    assert!(lines.contains(&"future_remote=x:y"));
    assert!(lines.contains(&"raw_remote_line"));
    assert!(lines.contains(&"future_local=a = b"));
    assert!(lines.contains(&"raw_local_line"));

    let pos_remote = lines.iter().position(|&l| l == "future_remote=x:y").unwrap();
    let pos_local = lines.iter().position(|&l| l == "future_local=a = b").unwrap();
    assert!(pos_remote < pos_local, "remote keys must come before local-only keys");
}

#[test]
fn size_keys_unchanged_kept() {
    let base = "# Grimoire notebook\nname=N\npages=1\nnext_page_id=2\npage_w=1860\npage_h=2480\n";
    let local = "# Grimoire notebook\nname=N\npages=1,2\nnext_page_id=3\npage_w=1860\npage_h=2480\n";
    let remote = "# Grimoire notebook\nname=N\npages=1,3\nnext_page_id=4\npage_w=1860\npage_h=2480\n";

    let res = merge_notebook_ini(base, local, remote).unwrap();

    assert_eq!(ini_value(&res.text, "page_w"), Some("1860"));
    assert_eq!(ini_value(&res.text, "page_h"), Some("2480"));
    assert!(res.log.is_empty(), "unexpected conflict log: {:?}", res.log);
}

#[test]
fn merge_lines_union_for_nav_links() {
    let nav_base = "# Grimoire nav\nname.1=Intro\nname.2=Draft\nname.3=Appendix\n";
    let nav_local = "# Grimoire nav\nname.1=Intro\nname.3=Appendix\nname.4=Local Section\n";
    let nav_remote = "# Grimoire nav\nname.1=Intro\nname.2=Draft\nname.5=Remote Section\n";

    let nav_merged = merge_lines(nav_base, nav_local, nav_remote);
    assert_eq!(
        nav_merged,
        "# Grimoire nav\nname.1=Intro\nname.5=Remote Section\nname.4=Local Section\n"
    );

    let links_base = "# Grimoire links\nlink.1=00000001,p2\narea.1=00000001,10,20,30,40\n";
    let links_local = "# Grimoire links\nlink.1=00000001,p2\narea.1=00000001,10,20,30,40\nlink.4=00000002,p1\narea.4=00000002,5,5,20,20\n";
    let links_remote = "# Grimoire links\nlink.1=00000001,p2\narea.1=00000001,10,20,30,40\nlink.5=00000003,p1\narea.5=00000003,1,2,3,4\n";

    let links_merged = merge_lines(links_base, links_local, links_remote);
    assert_eq!(
        links_merged,
        "# Grimoire links\nlink.1=00000001,p2\narea.1=00000001,10,20,30,40\nlink.5=00000003,p1\narea.5=00000003,1,2,3,4\nlink.4=00000002,p1\narea.4=00000002,5,5,20,20\n"
    );
}

#[test]
fn clash_detected_for_same_new_id() {
    let base = "pages=1,2,3\nnext_page_id=4\n";
    let local = "pages=1,2,3,4,5\nnext_page_id=6\n";
    let remote = "pages=1,2,3,4,6\nnext_page_id=7\n";
    assert_eq!(clashing_pages(base, local, remote), vec![4]);

    let both_two = clashing_pages(
        "pages=1\n",
        "pages=1,5,4\n",
        "pages=1,4,5,6\n",
    );
    assert_eq!(both_two, vec![4, 5]);

    let no_clash = clashing_pages(
        "pages=1,2\n",
        "pages=1,2,3\n",
        "pages=1,2,4\n",
    );
    assert!(no_clash.is_empty());
}

#[test]
fn renumber_updates_all_references() {
    let nb = TempNbDir::new("all-refs");
    let dir = nb.path();
    fs::create_dir_all(dir.join("bg")).unwrap();

    let p7_bytes = b"QPG1-page-7-payload";
    fs::write(dir.join("p1.qpg"), b"QPG1-page-1").unwrap();
    fs::write(dir.join("p7.qpg"), p7_bytes).unwrap();
    fs::write(dir.join("p17.qpg"), b"QPG1-page-17").unwrap();

    fs::write(
        dir.join("notebook.ini"),
        "# Grimoire notebook\nname=Test\nlast_page=1\nnext_page_id=18\npages=1,7,17\n",
    )
    .unwrap();
    fs::write(
        dir.join("nav.ini"),
        "# Grimoire nav\nname.1=Intro\nname.7=Target\nname.17=Keep\n",
    )
    .unwrap();
    fs::write(
        dir.join("links.ini"),
        concat!(
            "# Grimoire links\n",
            "link.7=aaaa0001,p1\n",
            "area.7=aaaa0001,10,20,30,40\n",
            "outline.7=aaaa0001,c,10:20,30:20,20:40\n",
            "link.1=bbbb0002,p7\n",
            "link.1=cccc0003,p17\n",
            "link.1=dddd0004,n:other_nb:p7\n",
            "link.1=eeee0005,index\n",
            "link.7=ffff0006,p7\n",
        ),
    )
    .unwrap();
    fs::write(
        dir.join("bg/pages.ini"),
        "# Grimoire: the image paper of each page that has one (docs/FORMAT.md)\np1=100\np7=101\np17=102\n",
    )
    .unwrap();
    fs::write(
        dir.join("doclinks.ini"),
        concat!(
            "# Grimoire doclinks\n",
            "link.7=11110001,p1\n",
            "area.7=11110001,1,2,3,4\n",
            "outline.7=11110001,o,1:2,3:4\n",
            "link.1=22220002,p7\n",
            "area.1=22220002,5,6,7,8\n",
        ),
    )
    .unwrap();

    renumber_page(dir, 7, 12).expect("renumber_page succeeds");

    assert!(!dir.join("p7.qpg").exists());
    assert_eq!(fs::read(dir.join("p12.qpg")).unwrap(), p7_bytes);
    assert_eq!(fs::read(dir.join("p1.qpg")).unwrap(), b"QPG1-page-1");
    assert_eq!(fs::read(dir.join("p17.qpg")).unwrap(), b"QPG1-page-17");

    assert_eq!(
        fs::read_to_string(dir.join("notebook.ini")).unwrap(),
        "# Grimoire notebook\nname=Test\nlast_page=1\nnext_page_id=18\npages=1,12,17\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("nav.ini")).unwrap(),
        "# Grimoire nav\nname.1=Intro\nname.12=Target\nname.17=Keep\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("links.ini")).unwrap(),
        concat!(
            "# Grimoire links\n",
            "link.12=aaaa0001,p1\n",
            "area.12=aaaa0001,10,20,30,40\n",
            "outline.12=aaaa0001,c,10:20,30:20,20:40\n",
            "link.1=bbbb0002,p12\n",
            "link.1=cccc0003,p17\n",
            "link.1=dddd0004,n:other_nb:p7\n",
            "link.1=eeee0005,index\n",
            "link.12=ffff0006,p12\n",
        )
    );
    assert_eq!(
        fs::read_to_string(dir.join("bg/pages.ini")).unwrap(),
        "# Grimoire: the image paper of each page that has one (docs/FORMAT.md)\np1=100\np12=101\np17=102\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("doclinks.ini")).unwrap(),
        concat!(
            "# Grimoire doclinks\n",
            "link.12=11110001,p1\n",
            "area.12=11110001,1,2,3,4\n",
            "outline.12=11110001,o,1:2,3:4\n",
            "link.1=22220002,p12\n",
            "area.1=22220002,5,6,7,8\n",
        )
    );

    // No leftover .tmp files
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "leftover tmp file: {name}");
    }
    for entry in fs::read_dir(dir.join("bg")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "leftover tmp file in bg/: {name}");
    }
}

#[test]
fn modified_max_last_page_remote_and_key_order() {
    let base = "# Grimoire notebook\nname=A\nfolder=F\nmodified=100\nlast_page=0\npages=1\nnext_page_id=2\n";
    let local = "# Grimoire notebook\nname=LocalEdit\nfolder=F\nmodified=300\nlast_page=4\npages=1\nnext_page_id=2\nonly_local=1\n";
    let remote = "# Grimoire notebook\nfolder=F\nname=A\nmodified=200\nlast_page=2\npages=1\nnext_page_id=2\nonly_remote=2\n";

    let res = merge_notebook_ini(base, local, remote).unwrap();
    assert!(res.log.is_empty(), "no conflict expected: {:?}", res.log);
    assert_eq!(
        res.text,
        "# Grimoire notebook\nfolder=F\nname=LocalEdit\nmodified=300\nlast_page=2\npages=1\nnext_page_id=2\nonly_remote=2\nonly_local=1\n"
    );
}

#[test]
fn pages_local_delete_and_insert_at_start() {
    // Local deletes 2 and adds 4, 5 at start; remote adds 6 after 3.
    let res = merge_notebook_ini(
        "pages=1,2,3\nnext_page_id=4\n",
        "pages=4,5,1,3\nnext_page_id=6\n",
        "pages=1,2,3,6\nnext_page_id=7\n",
    )
    .unwrap();
    assert_eq!(ini_value(&res.text, "pages"), Some("4,5,1,3,6"));
    assert_eq!(res.removed_pages, vec![2]);

    // Local-only reorder when remote did not change pages.
    let reorder = merge_notebook_ini(
        "pages=1,2,3\nnext_page_id=4\n",
        "pages=3,1,2\nnext_page_id=4\n",
        "pages=1,2,3\nnext_page_id=4\n",
    )
    .unwrap();
    assert_eq!(ini_value(&reorder.text, "pages"), Some("3,1,2"));
    assert!(reorder.removed_pages.is_empty());
}

#[test]
fn renumber_fails_if_target_exists_without_partial_changes() {
    let nb = TempNbDir::new("target-exists");
    let dir = nb.path();
    fs::create_dir_all(dir.join("bg")).unwrap();

    fs::write(dir.join("p7.qpg"), b"old-7").unwrap();
    fs::write(dir.join("p12.qpg"), b"existing-12").unwrap();
    let nb_ini = "pages=1,7\nnext_page_id=8\n";
    let nav_ini = "name.7=Seven\n";
    let links_ini = "link.7=00000001,p1\n";
    let bg_ini = "p7=100\n";
    let doc_ini = "link.1=00000002,p7\n";
    fs::write(dir.join("notebook.ini"), nb_ini).unwrap();
    fs::write(dir.join("nav.ini"), nav_ini).unwrap();
    fs::write(dir.join("links.ini"), links_ini).unwrap();
    fs::write(dir.join("bg/pages.ini"), bg_ini).unwrap();
    fs::write(dir.join("doclinks.ini"), doc_ini).unwrap();

    let err = renumber_page(dir, 7, 12).expect_err("must fail when p12.qpg exists");
    assert_eq!(err.kind(), ErrorKind::AlreadyExists);

    // Verify nothing was modified.
    assert_eq!(fs::read(dir.join("p7.qpg")).unwrap(), b"old-7");
    assert_eq!(fs::read(dir.join("p12.qpg")).unwrap(), b"existing-12");
    assert_eq!(fs::read_to_string(dir.join("notebook.ini")).unwrap(), nb_ini);
    assert_eq!(fs::read_to_string(dir.join("nav.ini")).unwrap(), nav_ini);
    assert_eq!(fs::read_to_string(dir.join("links.ini")).unwrap(), links_ini);
    assert_eq!(fs::read_to_string(dir.join("bg/pages.ini")).unwrap(), bg_ini);
    assert_eq!(fs::read_to_string(dir.join("doclinks.ini")).unwrap(), doc_ini);
}

#[test]
fn renumber_leaves_unreferenced_files_untouched_and_bumps_next_page_id() {
    let nb = TempNbDir::new("untouched");
    let dir = nb.path();
    fs::create_dir_all(dir.join("bg")).unwrap();

    fs::write(dir.join("p7.qpg"), b"payload-7").unwrap();
    fs::write(dir.join("notebook.ini"), "pages=1,7\nnext_page_id=8\n").unwrap();
    fs::write(dir.join("nav.ini"), "# nav\nname.1=One\nname.17=Seventeen\n").unwrap();
    fs::write(dir.join("links.ini"), "# links\nlink.1=00000001,p70\nlink.1=00000002,n:other:p7\n").unwrap();
    fs::write(dir.join("bg/pages.ini"), "# bg\np17=100\n").unwrap();

    let nav_ino_before = fs::metadata(dir.join("nav.ini")).unwrap().ino();
    let links_ino_before = fs::metadata(dir.join("links.ini")).unwrap().ino();
    let bg_ino_before = fs::metadata(dir.join("bg/pages.ini")).unwrap().ino();

    renumber_page(dir, 7, 12).expect("renumber succeeds");

    // Atomic rewrite replaces inode; untouched files keep their exact original inode.
    assert_eq!(fs::metadata(dir.join("nav.ini")).unwrap().ino(), nav_ino_before);
    assert_eq!(fs::metadata(dir.join("links.ini")).unwrap().ino(), links_ino_before);
    assert_eq!(fs::metadata(dir.join("bg/pages.ini")).unwrap().ino(), bg_ino_before);

    // notebook.ini updated pages AND bumped next_page_id past new id 12.
    assert_eq!(
        fs::read_to_string(dir.join("notebook.ini")).unwrap(),
        "pages=1,12\nnext_page_id=13\n"
    );
}

#[test]
fn renumber_noop_invalid_and_missing_source() {
    let nb = TempNbDir::new("edge");
    let dir = nb.path();
    fs::write(dir.join("p3.qpg"), b"payload-3").unwrap();
    fs::write(dir.join("notebook.ini"), "pages=3\nnext_page_id=4\n").unwrap();

    // old == new is a no-op
    let ino = fs::metadata(dir.join("notebook.ini")).unwrap().ino();
    renumber_page(dir, 3, 3).expect("same-id renumber is no-op");
    assert_eq!(fs::metadata(dir.join("notebook.ini")).unwrap().ino(), ino);

    // zero ids rejected
    assert_eq!(renumber_page(dir, 0, 5).unwrap_err().kind(), ErrorKind::InvalidInput);
    assert_eq!(renumber_page(dir, 3, 0).unwrap_err().kind(), ErrorKind::InvalidInput);

    // missing source file rejected without touching notebook.ini
    assert_eq!(renumber_page(dir, 9, 10).unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(fs::metadata(dir.join("notebook.ini")).unwrap().ino(), ino);
}

#[test]
fn renumber_updates_weblinks_source_erased() {
    let nb = TempNbDir::new("weblinks-source-erased");
    let dir = nb.path();

    fs::write(dir.join("p1.qpg"), b"p1").unwrap();
    fs::write(dir.join("p7.qpg"), b"p7").unwrap();
    fs::write(dir.join("notebook.ini"), "pages=1,7\nnext_page_id=8\n").unwrap();
    fs::write(
        dir.join("weblinks.ini"),
        concat!(
            "# Grimoire: web links\n",
            "# web.7=commented,out\n",
            "web.7=00000001,10,20,30,40,https://example.com/a,b\n",
            "web.17=00000002,10,20,30,40,https://example.com/keep\n",
            "web.1=00000003,1,2,3,4,https://example.com/one\n",
        ),
    )
    .unwrap();
    fs::write(
        dir.join("source.ini"),
        concat!(
            "# Grimoire: the book this notebook annotates\n",
            "book=0f3c6e2a9b1d4c7e8f5a2b3c4d5e6f70\n",
            "kind=paged\n",
            "links=1\n",
            "page.12.96=7\n",
            "page.7.96=3\n",
            "page.1.7=3\n",
            "page.40.96=17\n",
            "page.2.96=1\n",
            "file=sha256:abc123\n",
            "gamma=1.5\n",
        ),
    )
    .unwrap();
    fs::write(
        dir.join("erased.txt"),
        concat!(
            "# erased pages\n",
            "# 7\n",
            "1\n",
            "7\n",
            "17\n",
            "70\n",
        ),
    )
    .unwrap();

    renumber_page(dir, 7, 12).expect("renumber 7 -> 12 succeeds");

    assert_eq!(
        fs::read_to_string(dir.join("weblinks.ini")).unwrap(),
        concat!(
            "# Grimoire: web links\n",
            "# web.7=commented,out\n",
            "web.12=00000001,10,20,30,40,https://example.com/a,b\n",
            "web.17=00000002,10,20,30,40,https://example.com/keep\n",
            "web.1=00000003,1,2,3,4,https://example.com/one\n",
        )
    );
    assert_eq!(
        fs::read_to_string(dir.join("source.ini")).unwrap(),
        concat!(
            "# Grimoire: the book this notebook annotates\n",
            "book=0f3c6e2a9b1d4c7e8f5a2b3c4d5e6f70\n",
            "kind=paged\n",
            "links=1\n",
            "page.12.96=12\n",
            "page.7.96=3\n",
            "page.1.7=3\n",
            "page.40.96=17\n",
            "page.2.96=1\n",
            "file=sha256:abc123\n",
            "gamma=1.5\n",
        )
    );
    assert_eq!(
        fs::read_to_string(dir.join("erased.txt")).unwrap(),
        concat!(
            "# erased pages\n",
            "# 7\n",
            "1\n",
            "12\n",
            "17\n",
            "70\n",
        )
    );

    // Renumbering page 1 -> 9 must NOT rewrite `links=1` in source.ini.
    renumber_page(dir, 1, 9).expect("renumber 1 -> 9 succeeds");
    assert!(
        fs::read_to_string(dir.join("source.ini"))
            .unwrap()
            .contains("links=1\n")
    );
    assert!(
        fs::read_to_string(dir.join("source.ini"))
            .unwrap()
            .contains("page.2.96=9\n")
    );
    assert!(
        fs::read_to_string(dir.join("weblinks.ini"))
            .unwrap()
            .contains("web.9=00000003,1,2,3,4,https://example.com/one\n")
    );
    assert!(
        fs::read_to_string(dir.join("erased.txt"))
            .unwrap()
            .contains("\n9\n")
    );

    // Unreferenced files must remain untouched (same inode).
    fs::write(dir.join("p50.qpg"), b"p50").unwrap();
    let wl_ino = fs::metadata(dir.join("weblinks.ini")).unwrap().ino();
    let src_ino = fs::metadata(dir.join("source.ini")).unwrap().ino();
    let er_ino = fs::metadata(dir.join("erased.txt")).unwrap().ino();
    renumber_page(dir, 50, 51).expect("renumber 50 -> 51 succeeds");
    assert_eq!(fs::metadata(dir.join("weblinks.ini")).unwrap().ino(), wl_ino);
    assert_eq!(fs::metadata(dir.join("source.ini")).unwrap().ino(), src_ino);
    assert_eq!(fs::metadata(dir.join("erased.txt")).unwrap().ino(), er_ino);
}

#[test]
fn renumber_resumes_half_done_state() {
    let nb = TempNbDir::new("resume-half-done");
    let dir = nb.path();

    // Simulate crash right after renaming p7.qpg -> p12.qpg and rewriting links.ini,
    // before notebook.ini and nav.ini were updated.
    fs::write(dir.join("p12.qpg"), b"already-renamed-7").unwrap();
    fs::write(dir.join("notebook.ini"), "pages=1,7\nnext_page_id=8\n").unwrap();
    fs::write(dir.join("nav.ini"), "# Grimoire nav\nname.7=Seven\n").unwrap();
    fs::write(dir.join("links.ini"), "# Grimoire links\nlink.12=aaaa0001,p1\n").unwrap();
    let links_ino_before = fs::metadata(dir.join("links.ini")).unwrap().ino();

    renumber_page(dir, 7, 12).expect("resumed renumber_page succeeds");

    assert!(!dir.join("p7.qpg").exists());
    assert_eq!(fs::read(dir.join("p12.qpg")).unwrap(), b"already-renamed-7");
    assert_eq!(
        fs::read_to_string(dir.join("notebook.ini")).unwrap(),
        "pages=1,12\nnext_page_id=13\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("nav.ini")).unwrap(),
        "# Grimoire nav\nname.12=Seven\n"
    );
    assert_eq!(
        fs::metadata(dir.join("links.ini")).unwrap().ino(),
        links_ino_before
    );

    // Calling again once fully finished is an idempotent no-op.
    let nb_ino = fs::metadata(dir.join("notebook.ini")).unwrap().ino();
    let nav_ino = fs::metadata(dir.join("nav.ini")).unwrap().ino();
    renumber_page(dir, 7, 12).expect("second resumed call is idempotent");
    assert_eq!(fs::metadata(dir.join("notebook.ini")).unwrap().ino(), nb_ino);
    assert_eq!(fs::metadata(dir.join("nav.ini")).unwrap().ino(), nav_ino);
}

#[test]
fn keyed_line_both_changed_remote_wins() {
    // nav.ini: both sides edited name.1= -> keep only remote's line.
    let nav_base = "# Grimoire nav\nname.1=Intro\nname.2=Body\n";
    let nav_local = "# Grimoire nav\nname.1=Local Intro\nname.2=Body\nname.3=Local Only\n";
    let nav_remote = "# Grimoire nav\nname.1=Remote Intro\nname.2=Body\n";
    assert_eq!(
        merge_lines(nav_base, nav_local, nav_remote),
        "# Grimoire nav\nname.1=Remote Intro\nname.2=Body\nname.3=Local Only\n"
    );

    // bg/pages.ini: both sides added p3= with different values -> remote wins;
    // only-local edit to p2= still wins.
    let bg_base = "# bg\np1=100\np2=101\n";
    let bg_local = "# bg\np1=100\np2=102\np3=200\n";
    let bg_remote = "# bg\np1=100\np2=101\np3=300\n";
    assert_eq!(
        merge_lines(bg_base, bg_local, bg_remote),
        "# bg\np1=100\np2=102\np3=300\n"
    );

    // links.ini: multi-valued key (link.1=) still keeps union of distinct links.
    let links_base = "# links\nlink.1=aaaa0001,p2\n";
    let links_local = "# links\nlink.1=aaaa0001,p2\nlink.1=bbbb0002,p3\n";
    let links_remote = "# links\nlink.1=aaaa0001,p2\nlink.1=cccc0003,p4\n";
    assert_eq!(
        merge_lines(links_base, links_local, links_remote),
        "# links\nlink.1=aaaa0001,p2\nlink.1=cccc0003,p4\nlink.1=bbbb0002,p3\n"
    );
}

#[test]
fn pages_over_2000_logged() {
    let ids_1999: Vec<String> = (1..=1999).map(|i| i.to_string()).collect();
    let base = format!("pages={}\nnext_page_id=2000\n", ids_1999.join(","));
    let local_2000 = format!("pages={},2000\nnext_page_id=2001\n", ids_1999.join(","));
    let remote_2001 = format!("pages={},2001\nnext_page_id=2002\n", ids_1999.join(","));

    // Exactly 2000 pages: within limit, nothing logged.
    let ok_2000 = merge_notebook_ini(&base, &local_2000, &base).unwrap();
    assert!(
        ok_2000.log.is_empty(),
        "2000 pages should not log: {:?}",
        ok_2000.log
    );

    // 2001 pages: exceeds 2000 limit, must log.
    let over = merge_notebook_ini(&base, &local_2000, &remote_2001).unwrap();
    assert!(
        over.log.iter().any(|m| m.contains("2000") && m.contains("pages")),
        "expected >2000 pages log entry, got: {:?}",
        over.log
    );
}

#[test]
fn unknown_lines_over_2048_bytes_logged() {
    let base = "pages=1\nnext_page_id=2\n";
    let big_local = format!("pages=1\nnext_page_id=2\nunk_local={}\n", "a".repeat(1100));
    let big_remote = format!("pages=1\nnext_page_id=2\nunk_remote={}\n", "b".repeat(1100));

    let over = merge_notebook_ini(base, &big_local, &big_remote).unwrap();
    assert!(
        over.log.iter().any(|m| m.contains("2048") && m.contains("unknown")),
        "expected >2048 unknown-lines log entry, got: {:?}",
        over.log
    );

    let under_local = format!("pages=1\nnext_page_id=2\nunk_local={}\n", "a".repeat(100));
    let under = merge_notebook_ini(base, &under_local, base).unwrap();
    assert!(
        under.log.is_empty(),
        "unknown lines under 2048 bytes should not log: {:?}",
        under.log
    );
}

#[test]
fn missing_pages_key_is_error() {
    let valid = "name=Notes\npages=1,2\nnext_page_id=3\n";
    let no_pages = "name=Notes\nnext_page_id=3\n";

    // Missing `pages` in local or remote must fail (never read as "all pages deleted").
    assert!(merge_notebook_ini(valid, no_pages, valid).is_err());
    assert!(merge_notebook_ini(valid, "", valid).is_err());
    assert!(merge_notebook_ini(valid, valid, no_pages).is_err());
    assert!(merge_notebook_ini(valid, valid, "").is_err());

    // Non-empty base without `pages` is also malformed -> error.
    assert!(merge_notebook_ini(no_pages, valid, valid).is_err());

    // Empty base means first sync: treat base pages as empty and succeed.
    let first_sync = merge_notebook_ini(
        "",
        "name=Notes\npages=1,2\nnext_page_id=3\n",
        "name=Notes\npages=1,3\nnext_page_id=4\n",
    )
    .expect("empty base is valid for first sync");
    assert_eq!(ini_value(&first_sync.text, "pages"), Some("1,2,3"));
    assert!(first_sync.removed_pages.is_empty());
}

#[test]
fn different_first_links_on_same_page_both_kept() {
    // Base has no links on page 1; local and remote each add their first link/area/outline
    // on page 1 with different seeds -> both sides' entries must be kept.
    let base = "# Grimoire links\n";
    let local = concat!(
        "# Grimoire links\n",
        "link.1=aaaa0001,p2\n",
        "area.1=aaaa0001,10,20,30,40\n",
        "outline.1=aaaa0001,c,10:20,40:20,40:60\n",
    );
    let remote = concat!(
        "# Grimoire links\n",
        "link.1=bbbb0002,p3\n",
        "area.1=bbbb0002,50,60,70,80\n",
        "outline.1=bbbb0002,o,50:60,120:140\n",
    );
    let merged = merge_lines(base, local, remote);
    assert_eq!(
        merged,
        concat!(
            "# Grimoire links\n",
            "link.1=bbbb0002,p3\n",
            "area.1=bbbb0002,50,60,70,80\n",
            "outline.1=bbbb0002,o,50:60,120:140\n",
            "link.1=aaaa0001,p2\n",
            "area.1=aaaa0001,10,20,30,40\n",
            "outline.1=aaaa0001,c,10:20,40:20,40:60\n",
        )
    );

    // Same for weblinks.ini with empty base.
    let web_local = "# Grimoire weblinks\nweb.1=aaaa0001,10,20,30,40,https://local.example\n";
    let web_remote = "# Grimoire weblinks\nweb.1=bbbb0002,50,60,70,80,https://remote.example\n";
    assert_eq!(
        merge_lines("", web_local, web_remote),
        concat!(
            "# Grimoire weblinks\n",
            "web.1=bbbb0002,50,60,70,80,https://remote.example\n",
            "web.1=aaaa0001,10,20,30,40,https://local.example\n",
        )
    );
}

#[test]
fn same_link_seed_edited_both_sides_remote_wins() {
    let base = concat!(
        "# Grimoire links\n",
        "link.1=aaaa0001,p2\n",
        "area.1=aaaa0001,10,20,30,40\n",
        "outline.1=aaaa0001,c,10:20,40:20,40:60\n",
        "link.1=bbbb0002,p5\n",
    );
    let local = concat!(
        "# Grimoire links\n",
        "link.1=aaaa0001,p3\n",
        "area.1=aaaa0001,11,22,33,44\n",
        "outline.1=aaaa0001,c,11:22,44:22,44:66\n",
        "link.1=bbbb0002,p6\n",
    );
    let remote = concat!(
        "# Grimoire links\n",
        "link.1=aaaa0001,p4\n",
        "area.1=aaaa0001,15,25,35,45\n",
        "outline.1=aaaa0001,o,15:25,50:70\n",
        "link.1=bbbb0002,p5\n",
    );
    let merged = merge_lines(base, local, remote);
    assert_eq!(
        merged,
        concat!(
            "# Grimoire links\n",
            "link.1=aaaa0001,p4\n",
            "area.1=aaaa0001,15,25,35,45\n",
            "outline.1=aaaa0001,o,15:25,50:70\n",
            "link.1=bbbb0002,p6\n",
        )
    );

    // Same for web.<page id>=<seed>,... edited on both sides.
    let web_base = "# Grimoire weblinks\nweb.2=cccc0003,1,2,3,4,https://base.example\n";
    let web_local = "# Grimoire weblinks\nweb.2=cccc0003,1,2,3,4,https://local.example\n";
    let web_remote = "# Grimoire weblinks\nweb.2=cccc0003,1,2,3,4,https://remote.example\n";
    assert_eq!(
        merge_lines(web_base, web_local, web_remote),
        "# Grimoire weblinks\nweb.2=cccc0003,1,2,3,4,https://remote.example\n"
    );
}

#[test]
fn folders_bare_names_union() {
    // Folder names containing '=' have no line identity -> plain union keeps both.
    let base = "# Grimoire folders\nWork\n";
    let local = "# Grimoire folders\nWork\nA=1\n";
    let remote = "# Grimoire folders\nWork\nA=2\n";
    assert_eq!(
        merge_lines(base, local, remote),
        "# Grimoire folders\nWork\nA=2\nA=1\n"
    );

    // Non-digit name./p keys and seedless link. lines also have no identity -> plain union.
    let edge_local = "name.foo=1\npfoo=1\nlink.1=noseed_local\n";
    let edge_remote = "name.foo=2\npfoo=2\nlink.1=noseed_remote\n";
    assert_eq!(
        merge_lines("", edge_local, edge_remote),
        concat!(
            "name.foo=2\n",
            "pfoo=2\n",
            "link.1=noseed_remote\n",
            "name.foo=1\n",
            "pfoo=1\n",
            "link.1=noseed_local\n",
        )
    );
}


#[test]
fn renumber_leaves_existing_dot_tmp_untouched() {
    let tmp = TempNbDir::new("preserve-dot-tmp");
    let dir = tmp.path();
    fs::create_dir_all(dir.join("bg")).unwrap();

    fs::write(dir.join("p7.qpg"), b"QPG1-page-7").unwrap();
    fs::write(dir.join("notebook.ini"), "name=Test\npages=1,7\nnext_page_id=8\n").unwrap();
    fs::write(dir.join("nav.ini"), "name.7=Chapter\n").unwrap();
    fs::write(dir.join("bg/pages.ini"), "p7=bg1\n").unwrap();

    // Pre-existing editor-style `<file>.tmp` files must never be overwritten or deleted.
    let nb_tmp = dir.join("notebook.ini.tmp");
    let nav_tmp = dir.join("nav.ini.tmp");
    let bg_tmp = dir.join("bg/pages.ini.tmp");
    fs::write(&nb_tmp, b"editor-temp-notebook").unwrap();
    fs::write(&nav_tmp, b"editor-temp-nav").unwrap();
    fs::write(&bg_tmp, b"editor-temp-bg").unwrap();

    // 1. Rejected gate path: target files untouched, pre-existing `<file>.tmp` untouched,
    //    and no `.gsync.*.tmp` files left behind.
    let rejected = renumber_page_with(dir, 7, 12, |_commit| Ok(false)).unwrap();
    assert_eq!(rejected, RenumberOutcome::Busy, "gate rejection must report Busy");
    assert_eq!(fs::read(&nb_tmp).unwrap(), b"editor-temp-notebook");
    assert_eq!(fs::read(&nav_tmp).unwrap(), b"editor-temp-nav");
    assert_eq!(fs::read(&bg_tmp).unwrap(), b"editor-temp-bg");
    assert!(dir.join("p7.qpg").exists());
    assert!(!dir.join("p12.qpg").exists());

    // 2. Success path: renumber commits, pre-existing `<file>.tmp` STILL untouched.
    let committed = renumber_page_with(dir, 7, 12, |commit| {
        commit()?;
        Ok(true)
    })
    .unwrap();
    assert_eq!(committed, RenumberOutcome::Committed, "renumber must commit when gate allows");
    assert_eq!(fs::read(&nb_tmp).unwrap(), b"editor-temp-notebook");
    assert_eq!(fs::read(&nav_tmp).unwrap(), b"editor-temp-nav");
    assert_eq!(fs::read(&bg_tmp).unwrap(), b"editor-temp-bg");
    assert!(!dir.join("p7.qpg").exists());
    assert!(dir.join("p12.qpg").exists());

    // Verify no leftover `.gsync.*.tmp` files in dir or dir/bg.
    for sub in [dir.to_path_buf(), dir.join("bg")] {
        for e in fs::read_dir(&sub).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            assert!(
                !name.contains(".gsync."),
                "leftover gsync temp file: {}",
                e.path().display()
            );
        }
    }
}


#[test]
fn renumber_aborts_when_file_changes_before_commit() {
    // 1. Source page edited with identical size & identical mtime before commit -> aborts.
    {
        let tmp = TempNbDir::new("changed-src-md5");
        let dir = tmp.path();
        let src = dir.join("p7.qpg");
        let orig = b"QPG1-page-0007";
        let edited = b"QPG1-page-XXXX";
        assert_eq!(orig.len(), edited.len());
        fs::write(&src, orig).unwrap();
        let orig_mtime = fs::metadata(&src).unwrap().modified().unwrap();
        let ini = dir.join("notebook.ini");
        let ini_orig = "name=Test\npages=1,7\nnext_page_id=8\n";
        fs::write(&ini, ini_orig).unwrap();
        fs::write(dir.join("notebook.ini.tmp"), b"keep-me").unwrap();

        let out = renumber_page_with(dir, 7, 12, |commit| {
            fs::write(&src, edited).unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(&src)
                .unwrap()
                .set_modified(orig_mtime)
                .unwrap();
            commit()?;
            Ok(true)
        })
        .unwrap();

        assert_eq!(out, RenumberOutcome::Changed);
        assert_eq!(fs::read(&src).unwrap(), edited, "edited p7.qpg must not be renamed");
        assert!(!dir.join("p12.qpg").exists(), "p12.qpg must not exist after abort");
        assert_eq!(fs::read_to_string(&ini).unwrap(), ini_orig, "notebook.ini must not be overwritten");
        assert_eq!(fs::read(dir.join("notebook.ini.tmp")).unwrap(), b"keep-me");
    }

    // 2. Target page p12.qpg created before commit -> aborts without overwriting p12.qpg.
    {
        let tmp = TempNbDir::new("changed-dst-created");
        let dir = tmp.path();
        fs::write(dir.join("p7.qpg"), b"QPG1-page-7").unwrap();
        fs::write(dir.join("notebook.ini"), "name=Test\npages=1,7\nnext_page_id=8\n").unwrap();

        let out = renumber_page_with(dir, 7, 12, |commit| {
            fs::write(dir.join("p12.qpg"), b"user-new-page-12").unwrap();
            commit()?;
            Ok(true)
        })
        .unwrap();

        assert_eq!(out, RenumberOutcome::Changed);
        assert_eq!(fs::read(dir.join("p7.qpg")).unwrap(), b"QPG1-page-7");
        assert_eq!(fs::read(dir.join("p12.qpg")).unwrap(), b"user-new-page-12");
    }

    // 3. Metadata file (notebook.ini) edited before commit -> aborts cleanly.
    {
        let tmp = TempNbDir::new("changed-ini");
        let dir = tmp.path();
        fs::write(dir.join("p7.qpg"), b"QPG1-page-7").unwrap();
        let ini = dir.join("notebook.ini");
        fs::write(&ini, "name=Test\npages=1,7\nnext_page_id=8\n").unwrap();
        let ini_edited = "name=RenamedByUser\npages=1,7\nnext_page_id=8\n";

        let out = renumber_page_with(dir, 7, 12, |commit| {
            fs::write(&ini, ini_edited).unwrap();
            commit()?;
            Ok(true)
        })
        .unwrap();

        assert_eq!(out, RenumberOutcome::Changed);
        assert!(dir.join("p7.qpg").exists(), "p7.qpg must not be renamed when notebook.ini changed");
        assert!(!dir.join("p12.qpg").exists());
        assert_eq!(fs::read_to_string(&ini).unwrap(), ini_edited);
    }
}

#[test]
fn line_clashes_names_the_keys_changed_on_both_sides() {
    use grimoire::gsync_ini::line_clashes;
    let base = "name.1=One\nname.2=Two\nname.3=Three\nWork\n";
    let local = "name.1=Mine\nname.2=Two\nname.3=Also\nWork\nmine\n";
    let remote = "name.1=Theirs\nname.2=Changed\nWork\ntheirs\n";
    // name.1: both renamed. name.3: renamed here, removed there. name.2: one side only.
    assert_eq!(line_clashes(base, local, remote), ["name.1", "name.3"]);
    assert_eq!(line_clashes(base, base, remote), Vec::<String>::new());
    assert_eq!(merge_lines(base, local, remote), "name.1=Theirs\nname.2=Changed\nWork\ntheirs\nmine\n");
}

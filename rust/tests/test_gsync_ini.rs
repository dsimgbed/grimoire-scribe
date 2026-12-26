use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use grimoire::gsync_ini::{
    clashing_pages, merge_lines, merge_notebook_ini, renumber_page, IniMerge,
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
    } = merge_notebook_ini(base, local, remote);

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
    );
    assert_eq!(ini_value(&local_higher.text, "next_page_id"), Some("10"));

    let remote_higher = merge_notebook_ini(
        base,
        "pages=1,2,4\nnext_page_id=5\n",
        "pages=1,2,11\nnext_page_id=12\n",
    );
    assert_eq!(ini_value(&remote_higher.text, "next_page_id"), Some("12"));

    // Even if both sides carried a stale next_page_id below the highest page id,
    // the merged next_page_id stays strictly above all merged page ids.
    let stale_next = merge_notebook_ini(
        base,
        "pages=1,2,9\nnext_page_id=4\n",
        "pages=1,2,3\nnext_page_id=4\n",
    );
    assert_eq!(ini_value(&stale_next.text, "next_page_id"), Some("10"));
}

#[test]
fn scalar_both_changed_remote_wins_and_logs() {
    let base = "name=Original\nfolder=Inbox\npaper=1\ncreated=100\nmodified=200\nlast_page=0\npages=1\nnext_page_id=2\n";
    let local = "name=LocalName\nfolder=Inbox\npaper=2\ncreated=100\nmodified=250\nlast_page=1\npages=1\nnext_page_id=2\n";
    let remote = "name=RemoteName\nfolder=Archive\npaper=3\ncreated=100\nmodified=220\nlast_page=0\npages=1\nnext_page_id=2\n";

    let res = merge_notebook_ini(base, local, remote);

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

    let res = merge_notebook_ini(base, local, remote);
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

    let res = merge_notebook_ini(base, local, remote);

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

    let res = merge_notebook_ini(base, local, remote);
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
    );
    assert_eq!(ini_value(&res.text, "pages"), Some("4,5,1,3,6"));
    assert_eq!(res.removed_pages, vec![2]);

    // Local-only reorder when remote did not change pages.
    let reorder = merge_notebook_ini(
        "pages=1,2,3\nnext_page_id=4\n",
        "pages=3,1,2\nnext_page_id=4\n",
        "pages=1,2,3\nnext_page_id=4\n",
    );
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

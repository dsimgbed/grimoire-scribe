// The storage layer's writes (src/fsview.rs and src/bgwork_copy.rs, 2.2, issue #117) on a tree of the host's own:
// a rename that never replaces an entry (renameat2's flag where Linux has it, and the fallback forced through a
// test seam so a run anywhere takes it too), a rename that changes only the case, the trash with its record and
// restore for a file, a folder and a notebook (both the name store_delete gives and the record form), a name taken
// on restore, the record read strictly, the busy check (an import's files, and a picture a page still waits for),
// and the copy job with the floor, a write that fails, and a source that changes. Every refusal of the allow-list.
// The trash's sizes, read a slice at a time, and its listing past the cap (issue #144).
#![cfg(feature = "sim")]
mod testlib;
use grimoire::bgwork_copy::*;
use grimoire::fsview::*;
use grimoire::prelude::*;
use std::os::unix::fs::{symlink, MetadataExt};
use testlib::*;

fn sp(s: &str) -> StoragePath {
    StoragePath::new(s.as_bytes()).unwrap_or_else(|| panic!("{s}"))
}

/// A tree made afresh: the storage root and Grimoire's folder in it (its store set up there), with a few files.
fn tree() -> (String, String) {
    let root = format!("{}/fsw-storage", tl_tmp());
    let _ = std::fs::remove_dir_all(&root);
    let g = format!("{root}/grimoire");
    for d in ["documents", "grimoire/import/Trip", "grimoire/import/done", "grimoire/templates", "grimoire/photos", "grimoire/fonts", "grimoire/PDFs"] {
        std::fs::create_dir_all(format!("{root}/{d}")).unwrap();
    }
    for (f, body) in [
        ("documents/a.pdf", &b"%PDF-1.4 a\n"[..]),
        ("grimoire/templates/a.png", b"template a"),
        ("grimoire/templates/b.png", b"template b"),
        ("grimoire/import/Book.pdf", b"%PDF-1.4 book\n"),
        ("grimoire/import/Trip/p1.png", b"one"),
        ("grimoire/import/Trip/p2.png", b"two"),
        ("grimoire/import/done/Old-20260101-000000.pdf", b"%PDF old"),
        ("grimoire/PDFs/x.pdf", b"%PDF mirror"),
        ("grimoire/settings.ini", b"version=1\n"),
    ] {
        std::fs::write(format!("{root}/{f}"), body).unwrap();
    }
    std::env::set_var("GRIMOIRE_STORAGE", &root);
    store_init(&g);
    (root, g)
}

fn open(root: &str, g: &str) -> FsStorage {
    FsStorage::open(root, g).unwrap()
}

fn stat_of(st: &FsStorage, p: &str) -> FsStat {
    st.stat(&sp(p), false).unwrap()
}

fn read(root: &str, p: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("{root}/{p}")).ok()
}

fn names(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// The trash as the screens will list it: FsListing over trash_dir, then fsview_trash_entries.
fn trash_list(st: &FsStorage) -> Vec<TrashEntry> {
    let mut l = FsListing::start(st, &st.trash_dir().unwrap(), false).unwrap();
    while !l.step(FS_SLICE_MS) {}
    fsview_trash_entries(&l.entries)
}

/// A folder of the test's own beside the storage root (never one of the system's), with a file in it: what a link
/// out of the storage points at.
fn outside() -> String {
    let o = format!("{}/fsw-outside", tl_tmp());
    let _ = std::fs::remove_dir_all(&o);
    std::fs::create_dir_all(&o).unwrap();
    std::fs::write(format!("{o}/hosts"), b"canary").unwrap();
    o
}

// Writes go only to what is inside Grimoire's import, templates, photos, fonts and notes (and, since 2.4, documents:
// documents_are_written_with_every_check): never the storage's other folders, documents itself, the folder itself,
// import/done, Grimoire's settings, PDFs, notebooks or trash; never to a name of Grimoire's own, a hidden name, or
// through a link (one to a folder of the test's own outside the storage, whose file stays as it was).
fn writes_stay_in_grimoires_folders() {
    let (root, g) = tree();
    let out = outside();
    symlink(&out, format!("{root}/grimoire/fonts/out")).unwrap();
    symlink(format!("{root}/documents/a.pdf"), format!("{root}/grimoire/templates/link.png")).unwrap();
    let st = open(&root, &g);
    for p in [
        "documents",
        "grimoire/templates",
        "grimoire/import",
        "grimoire/import/done",
        "grimoire/settings.ini",
        "grimoire/PDFs/x.pdf",
        "grimoire/trash",
        "grimoire/notebooks",
        "grimoire",
    ] {
        let s = st.stat(&sp(p), false).unwrap_or_default();
        let r = st.rename(&sp(p), &s, b"other");
        let t = st.trash(&sp(p), &s);
        if r != Err(FsWriteErr::Refused) || t != Err(FsWriteErr::Refused) {
            eprintln!("  {p}: rename {r:?}, trash {t:?}");
        }
        check!(r == Err(FsWriteErr::Refused) && t == Err(FsWriteErr::Refused));
    }
    // a link is its own stat and is never written through
    let link = stat_of(&st, "grimoire/templates/link.png");
    check!(st.rename(&sp("grimoire/templates/link.png"), &link, b"l2.png") == Err(FsWriteErr::Refused));
    check!(st.trash(&sp("grimoire/templates/link.png"), &link) == Err(FsWriteErr::Refused));
    check!(read(&root, "documents/a.pdf").is_some());
    check!(matches!(st.trash(&sp("grimoire/fonts/out/hosts"), &FsStat::default()), Err(FsWriteErr::Walk(FsErr::Link))));
    check!(names(&out) == ["hosts"] && read(&out, "hosts").as_deref() == Some(&b"canary"[..]));
    // the names: Grimoire's own, hidden, another folder, the rules
    let s = stat_of(&st, "grimoire/import/Trip");
    check!(st.rename(&sp("grimoire/import/Trip"), &s, b"done") == Err(FsWriteErr::Refused));
    check!(st.rename(&sp("grimoire/import/Trip"), &s, b"DONE") == Err(FsWriteErr::Refused));
    check!(st.rename(&sp("grimoire/import/Trip"), &s, b".Trip") == Err(FsWriteErr::Name(NameRule::LeadingDot)));
    let a = stat_of(&st, "grimoire/templates/a.png");
    check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"../a.png") == Err(FsWriteErr::Name(NameRule::Char(b'/'))));
    check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"a:b.png") == Err(FsWriteErr::Name(NameRule::Char(b':'))));
    check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"a.jpg") == Err(FsWriteErr::Name(NameRule::Extension)));
    check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"a.png ") == Err(FsWriteErr::Name(NameRule::TrailingSpace)));
    check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"template a"[..]));
    // a path with a line break (a line feed or a carriage return) is not trashed: the record is lines and could not
    // hold it, so the item would stay in the trash with a record that never reads. It stays where it is.
    for name in ["line\nfeed.png", "carriage\rreturn.png"] {
        let p = format!("grimoire/templates/{name}");
        std::fs::write(format!("{root}/{p}"), b"x").unwrap();
        let s = stat_of(&st, &p);
        check!(st.trash(&sp(&p), &s) == Err(FsWriteErr::Refused));
        check!(read(&root, &p).as_deref() == Some(&b"x"[..]));
    }
    check!(names(&format!("{g}/trash")).is_empty());
    // a Grimoire whose folder is not inside the root writes nothing
    let outside = FsStorage::open(&format!("{root}/documents"), &g).unwrap();
    let d = outside.stat(&sp("a.pdf"), false).unwrap();
    check!(outside.trash(&sp("a.pdf"), &d) == Err(FsWriteErr::Refused));
    check!(outside.trash_dir().is_none());
}

// A rename never replaces an entry (the other file keeps its bytes), acts only on the item listed (a file that
// changed, or went, since: Changed), and renames a file and a folder. Both ways: renameat2's flag where the
// system has it, and the fallback (a look for the name, then renameat) forced.
fn a_rename_never_replaces() {
    for forced in [false, true] {
        fsview_rename_fallback_force(forced);
        let (root, g) = tree();
        let st = open(&root, &g);
        let a = stat_of(&st, "grimoire/templates/a.png");
        check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"b.png") == Err(FsWriteErr::Exists));
        check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"template a"[..]));
        check!(read(&root, "grimoire/templates/b.png").as_deref() == Some(&b"template b"[..]));
        // a hard link to the item under the new name is still another entry: refused, through the temporary name
        std::fs::hard_link(format!("{root}/grimoire/templates/a.png"), format!("{root}/grimoire/templates/same.png")).unwrap();
        let a = stat_of(&st, "grimoire/templates/a.png");
        check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"same.png") == Err(FsWriteErr::Exists));
        check!(names(&format!("{root}/grimoire/templates")) == ["a.png", "b.png", "same.png"]);
        std::fs::remove_file(format!("{root}/grimoire/templates/same.png")).unwrap();
        let a = stat_of(&st, "grimoire/templates/a.png");
        check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"Holiday.png") == Ok(sp("grimoire/templates/Holiday.png")));
        check!(read(&root, "grimoire/templates/Holiday.png").as_deref() == Some(&b"template a"[..]) && read(&root, "grimoire/templates/a.png").is_none());
        // the same inode: one rename, no copy
        check!(std::fs::metadata(format!("{root}/grimoire/templates/Holiday.png")).unwrap().ino() == a.ino);
        // changed since it was listed, or gone: Changed, and nothing moves
        let b = stat_of(&st, "grimoire/templates/b.png");
        std::fs::write(format!("{root}/grimoire/templates/b.png"), b"template b, longer").unwrap();
        check!(st.rename(&sp("grimoire/templates/b.png"), &b, b"c.png") == Err(FsWriteErr::Changed));
        check!(st.trash(&sp("grimoire/templates/b.png"), &b) == Err(FsWriteErr::Changed));
        check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"c.png") == Err(FsWriteErr::Changed));
        check!(read(&root, "grimoire/templates/c.png").is_none());
        // a folder
        let t = stat_of(&st, "grimoire/import/Trip");
        check!(st.rename(&sp("grimoire/import/Trip"), &t, b"Trip 2026") == Ok(sp("grimoire/import/Trip 2026")));
        check!(names(&format!("{root}/grimoire/import/Trip 2026")) == ["p1.png", "p2.png"]);
        // a new path of 600 bytes or more
        let t = stat_of(&st, "grimoire/import/Trip 2026");
        check!(st.rename(&sp("grimoire/import/Trip 2026"), &t, &[b'x'; 250]).is_ok());
        let deep = format!("grimoire/import/{}", "x".repeat(250));
        std::fs::create_dir_all(format!("{root}/{deep}/{}", "y".repeat(250))).unwrap();
        let deeper = format!("{deep}/{}", "y".repeat(250));
        std::fs::write(format!("{root}/{deeper}/f.png"), b"f").unwrap();
        let f = stat_of(&st, &format!("{deeper}/f.png"));
        check!(st.rename(&sp(&format!("{deeper}/f.png")), &f, format!("{}.png", "z".repeat(90)).as_bytes()) == Err(FsWriteErr::TooLong));
    }
    fsview_rename_fallback_force(false);
}

// A rename that changes only the case lands on the new name exactly (through a temporary name, so a storage that
// folds case does not take the new name for the old), leaves no temporary name behind, and keeps the item.
fn a_case_only_rename() {
    for forced in [false, true] {
        fsview_rename_fallback_force(forced);
        let (root, g) = tree();
        let st = open(&root, &g);
        let a = stat_of(&st, "grimoire/templates/a.png");
        check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"A.png") == Ok(sp("grimoire/templates/A.png")));
        check!(names(&format!("{root}/grimoire/templates")) == ["A.png", "b.png"]);
        check!(std::fs::metadata(format!("{root}/grimoire/templates/A.png")).unwrap().ino() == a.ino);
        // a folder, and a case change of the extension
        let t = stat_of(&st, "grimoire/import/Trip");
        check!(st.rename(&sp("grimoire/import/Trip"), &t, b"TRIP").is_ok());
        check!(names(&format!("{root}/grimoire/import")) == ["Book.pdf", "TRIP", "done"]);
        let b = stat_of(&st, "grimoire/templates/b.png");
        check!(st.rename(&sp("grimoire/templates/b.png"), &b, b"b.PNG").is_ok());
        check!(names(&format!("{root}/grimoire/templates")) == ["A.png", "b.PNG"]);
        // the same name: nothing to do
        let b = stat_of(&st, "grimoire/templates/b.PNG");
        check!(st.rename(&sp("grimoire/templates/b.PNG"), &b, b"b.PNG") == Ok(sp("grimoire/templates/b.PNG")));
    }
    fsview_rename_fallback_force(false);
}

// Where the storage refuses renameat2's flag (forced here; always so on the Mac), Grimoire is still not the only
// writer: files come over USB while it runs, and the copy job renames into the same folders. So the fallback
// reserves the new name before it renames (an O_EXCL create for a file, mkdirat for a folder) and renames over
// nothing but its own reservation. A seam acts between that check and the renameat, as another writer would: a
// file written at the name, a file renamed onto it, a file put into a reserved folder. Each stays as that writer
// left it, the item stays where it was, and the rename says Exists. When the rename itself fails (the item went
// meanwhile), its reservation goes and nothing else does; so does the trash's folder and record.
fn what_comes_meanwhile_is_never_replaced() {
    fsview_rename_fallback_force(true);
    let (root, g) = tree();
    let st = open(&root, &g);
    let t = format!("{root}/grimoire/templates");
    let a = stat_of(&st, "grimoire/templates/a.png");
    // a writer that writes the name as most do (made or cut to nothing, then written)
    let at = format!("{t}/c.png");
    fsview_rename_seam(Some(Box::new(move || std::fs::write(at, b"theirs").unwrap())));
    check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"c.png") == Err(FsWriteErr::Exists));
    check!(read(&root, "grimoire/templates/c.png").as_deref() == Some(&b"theirs"[..]));
    check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"template a"[..]));
    // a writer that renames its own file onto the name
    std::fs::write(format!("{root}/documents/d.png"), b"theirs too").unwrap();
    let (from, to) = (format!("{root}/documents/d.png"), format!("{t}/d.png"));
    fsview_rename_seam(Some(Box::new(move || std::fs::rename(from, to).unwrap())));
    check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"d.png") == Err(FsWriteErr::Exists));
    check!(read(&root, "grimoire/templates/d.png").as_deref() == Some(&b"theirs too"[..]));
    check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"template a"[..]));
    // a folder: a file put into the reserved folder (the kernel never renames over a folder that holds one)
    let trip = stat_of(&st, "grimoire/import/Trip");
    let note = format!("{root}/grimoire/import/Trip 2/note.txt");
    fsview_rename_seam(Some(Box::new(move || std::fs::write(note, b"theirs").unwrap())));
    check!(st.rename(&sp("grimoire/import/Trip"), &trip, b"Trip 2") == Err(FsWriteErr::Exists));
    check!(names(&format!("{root}/grimoire/import/Trip 2")) == ["note.txt"]);
    check!(names(&format!("{root}/grimoire/import/Trip")) == ["p1.png", "p2.png"]);
    // the item went meanwhile: the rename fails, its own reservation goes and nothing is left at the new name
    let b = stat_of(&st, "grimoire/templates/b.png");
    let (bf, bt) = (format!("{t}/b.png"), format!("{root}/documents/b.png"));
    fsview_rename_seam(Some(Box::new(move || std::fs::rename(bf, bt).unwrap())));
    check!(st.rename(&sp("grimoire/templates/b.png"), &b, b"e.png") == Err(FsWriteErr::Changed));
    check!(names(&t) == ["a.png", "c.png", "d.png"]);
    // ... and in the trash: the folder made for it and its record go too, and the item is as the writer left it
    let (af, at) = (format!("{t}/a.png"), format!("{root}/documents/a.png"));
    fsview_rename_seam(Some(Box::new(move || std::fs::rename(af, at).unwrap())));
    check!(st.trash(&sp("grimoire/templates/a.png"), &a) == Err(FsWriteErr::Changed));
    check!(names(&format!("{g}/trash")).is_empty());
    check!(read(&root, "documents/a.png").as_deref() == Some(&b"template a"[..]));
    fsview_rename_seam(None);
    fsview_rename_fallback_force(false);
}

// A rename through a temporary name stopped between its two renames, as a crash would stop it: the item is at the
// new name numbered (" 2"), which the listing shows (never a hidden name, its own kept nowhere), and a rename of it
// finishes the job.
fn a_rename_cut_off_half_way() {
    for forced in [false, true] {
        fsview_rename_fallback_force(forced);
        let (root, g) = tree();
        let st = open(&root, &g);
        let a = stat_of(&st, "grimoire/templates/a.png");
        fsview_stop_at(Some(FsStop::RenameHalfway));
        check!(st.rename(&sp("grimoire/templates/a.png"), &a, b"A.png") == Err(FsWriteErr::Io(libc::EINTR)));
        fsview_stop_at(None);
        check!(names(&format!("{root}/grimoire/templates")) == ["A 2.png", "b.png"]);
        let mut l = FsListing::start(&st, &sp("grimoire/templates"), false).unwrap();
        while !l.step(FS_SLICE_MS) {}
        check!(l.entries.iter().any(|e| e.name == b"A 2.png"));
        let p = stat_of(&st, "grimoire/templates/A 2.png");
        check!(p.ino == a.ino);
        check!(st.rename(&sp("grimoire/templates/A 2.png"), &p, b"A.png") == Ok(sp("grimoire/templates/A.png")));
        check!(names(&format!("{root}/grimoire/templates")) == ["A.png", "b.png"]);
        check!(read(&root, "grimoire/templates/A.png").as_deref() == Some(&b"template a"[..]));
    }
    fsview_rename_fallback_force(false);
}

// The trash stopped after its record and before its rename, as a crash would stop it: the item never left. The
// trash lists the entry and its record reads; Restore removes it (nothing to put back) and leaves the item as it
// is. An empty files- folder (a stop before the record) goes the same way; one holding anything but a record stays.
fn a_trash_cut_off_before_its_item_moved() {
    let (root, g) = tree();
    let st = open(&root, &g);
    let a = stat_of(&st, "grimoire/templates/a.png");
    fsview_stop_at(Some(FsStop::TrashRecorded));
    check!(st.trash(&sp("grimoire/templates/a.png"), &a) == Err(FsWriteErr::Io(libc::EINTR)));
    fsview_stop_at(None);
    check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"template a"[..]));
    let list = trash_list(&st);
    check!(list.len() == 1 && list[0].kind == TrashKind::File);
    check!(st.trash_record(&list[0].name).map(|r| r.from) == Ok(sp("grimoire/templates/a.png")));
    check!(st.restore(&list[0].name) == Ok(Restored::Nothing));
    check!(names(&format!("{g}/trash")).is_empty());
    check!(stat_of(&st, "grimoire/templates/a.png").same(&a));
    let w = format!("{g}/trash/files-20261115-101010-0a9f");
    std::fs::create_dir(&w).unwrap();
    check!(st.restore(b"files-20261115-101010-0a9f") == Ok(Restored::Nothing));
    check!(names(&format!("{g}/trash")).is_empty());
    std::fs::create_dir(&w).unwrap();
    std::fs::write(format!("{w}/note.txt"), b"by hand").unwrap();
    check!(st.restore(b"files-20261115-101010-0a9f") == Err(FsWriteErr::BadRecord));
    check!(names(&w) == ["note.txt"]);
}

// Waits for the background children to end, reaping each (at most 30 s). The last notify result.
fn settle() -> i32 {
    let mut r = 0;
    let t0 = grimoire::util::real_now_ms();
    while bg_busy() && grimoire::util::real_now_ms().wrapping_sub(t0) < 30_000 {
        let got = bg_poll();
        if got != 0 {
            r = got;
        }
        sleep_ms(5);
    }
    check!(!bg_busy());
    r
}

// What an import holds is never renamed or trashed: the PDF a PDF import works on, a folder of pictures (a scan's,
// by its path under Grimoire's folder), what is inside it, and the folder a held PDF is in; nor is anything put back
// into a held folder. The jobs wait in the queue behind another (an export of no notebook, which fails), so no
// import runs; once they leave it, the items are free again.
fn what_an_import_holds_stays() {
    let (root, g) = tree();
    std::fs::create_dir_all(format!("{root}/grimoire/import/Work")).unwrap();
    std::fs::write(format!("{root}/grimoire/import/Work/A.pdf"), b"%PDF a").unwrap();
    let st = open(&root, &g);
    // a picture of the folder in the trash, to be put back while the folder is held
    let p2 = stat_of(&st, "grimoire/import/Trip/p2.png");
    let back = st.trash(&sp("grimoire/import/Trip/p2.png"), &p2).unwrap();
    let mirror = format!("{root}/mirror");
    bg_queue(BgKind::MirrorPdf, Some("20261115-000000-dead"), Some(&mirror), 300.0, false);
    check!(bg_children() == 1);
    let trip = format!("{g}/import/Trip");
    bg_queue(BgKind::PdfImport, Some("20261115-000000-beef"), Some("grimoire/import/Book.pdf"), 300.0, false);
    bg_queue(BgKind::PdfImport, Some("20261115-000000-f00d"), Some("grimoire/import/Work/A.pdf"), 300.0, false);
    bg_queue(BgKind::ImportFolder, Some("20261115-000000-cafe"), Some(&trip), 300.0, false);
    check!(bg_children() == 1);
    for p in ["grimoire/import/Book.pdf", "grimoire/import/Trip", "grimoire/import/Trip/p1.png", "grimoire/import/Work", "grimoire/import/Work/A.pdf"] {
        let s = stat_of(&st, p);
        check!(st.busy(&sp(p)));
        check!(st.rename(&sp(p), &s, b"Other") == Err(FsWriteErr::Busy));
        check!(st.trash(&sp(p), &s) == Err(FsWriteErr::Busy));
    }
    check!(!st.busy(&sp("grimoire/templates/a.png")) && !st.busy(&sp("grimoire/import/done/Old-20260101-000000.pdf")));
    check!(st.restore(&back) == Err(FsWriteErr::Busy));
    check!(bg_unqueue(BgKind::PdfImport, "20261115-000000-beef", "grimoire/import/Book.pdf"));
    check!(bg_unqueue(BgKind::PdfImport, "20261115-000000-f00d", "grimoire/import/Work/A.pdf"));
    check!(bg_unqueue(BgKind::ImportFolder, "20261115-000000-cafe", &trip));
    settle();
    let s = stat_of(&st, "grimoire/import/Book.pdf");
    check!(!st.busy(&sp("grimoire/import/Book.pdf")));
    check!(st.rename(&sp("grimoire/import/Book.pdf"), &s, b"Book 1.pdf").is_ok());
    check!(names(&format!("{root}/grimoire/import")) == ["Book 1.pdf", "Trip", "Work", "done"]);
    check!(st.restore(&back) == Ok(Restored::File(sp("grimoire/import/Trip/p2.png"))));
}

// A template or photo picked for a page is held until the job that copies its picture into the notebook has ended
// (BgKind::Template with the notebook's id, the file by its path under Grimoire's folder): not renamed, not trashed.
// The other templates are free, and so is every one while only the previews job (no notebook, the whole folder its
// path) waits. The jobs wait in the queue behind another, so none runs; once the copy leaves it, the file is free.
fn what_a_page_still_needs_stays() {
    let (root, g) = tree();
    std::fs::write(format!("{root}/grimoire/photos/beach.jpg"), b"a photo").unwrap();
    let st = open(&root, &g);
    let mirror = format!("{root}/mirror");
    bg_queue(BgKind::MirrorPdf, Some("20261115-000000-dead"), Some(&mirror), 300.0, false);
    check!(bg_children() == 1);
    // the previews job alone holds nothing
    let templates = format!("{g}/templates");
    bg_queue(BgKind::Template, Some(""), Some(&templates), 300.0, false);
    check!(!st.busy(&sp("grimoire/templates/a.png")));
    let (a, beach) = (format!("{g}/templates/a.png"), format!("{g}/photos/beach.jpg"));
    bg_queue(BgKind::Template, Some("20261115-000000-beef"), Some(&a), 300.0, false);
    bg_queue(BgKind::Template, Some("20261115-000000-beef"), Some(&beach), 300.0, false);
    check!(bg_children() == 1);
    for p in ["grimoire/templates/a.png", "grimoire/photos/beach.jpg"] {
        let s = stat_of(&st, p);
        check!(st.busy(&sp(p)));
        check!(st.rename(&sp(p), &s, if p.ends_with(".png") { b"z.png" } else { b"z.jpg" }) == Err(FsWriteErr::Busy));
        check!(st.trash(&sp(p), &s) == Err(FsWriteErr::Busy));
    }
    check!(!st.busy(&sp("grimoire/templates/b.png")));
    check!(names(&format!("{g}/templates")) == ["a.png", "b.png"] && names(&format!("{g}/trash")).is_empty());
    check!(bg_unqueue(BgKind::Template, "20261115-000000-beef", &a));
    check!(bg_unqueue(BgKind::Template, "20261115-000000-beef", &beach));
    check!(bg_unqueue(BgKind::Template, "", &templates));
    settle();
    let s = stat_of(&st, "grimoire/templates/a.png");
    check!(!st.busy(&sp("grimoire/templates/a.png")));
    check!(st.rename(&sp("grimoire/templates/a.png"), &s, b"z.png").is_ok());
}

// A file and a folder to the trash and back: one rename each way (the same inode), the record beside the item
// (where it was, when), the trash listing it by the time in its name, its folder in the trash gone after the
// restore. Both ways of renaming.
fn trash_and_restore_a_file_and_a_folder() {
    for forced in [false, true] {
        fsview_rename_fallback_force(forced);
        let (root, g) = tree();
        let st = open(&root, &g);
        let a = stat_of(&st, "grimoire/templates/a.png");
        let before = wall_time();
        let entry = st.trash(&sp("grimoire/templates/a.png"), &a).unwrap();
        let w = String::from_utf8(entry.clone()).unwrap();
        check!(w.starts_with("files-") && w.len() == "files-20261115-101010-0a9f".len());
        check!(read(&root, "grimoire/templates/a.png").is_none());
        check!(names(&format!("{g}/trash/{w}")) == [".grimoire-trash", "a.png"]);
        check!(std::fs::metadata(format!("{g}/trash/{w}/a.png")).unwrap().ino() == a.ino);
        let rec = st.trash_record(&entry).unwrap();
        check!(rec.from == sp("grimoire/templates/a.png") && rec.time >= before && rec.time <= wall_time());
        let text = read(&g, &format!("trash/{w}/.grimoire-trash")).unwrap();
        check!(text.starts_with(b"# Grimoire") && text.ends_with(format!("\nfrom=grimoire/templates/a.png\ntime={}\n", rec.time).as_bytes()));
        // the folder of pictures too, a moment later
        let t = stat_of(&st, "grimoire/import/Trip");
        let folder = st.trash(&sp("grimoire/import/Trip"), &t).unwrap();
        check!(names(&format!("{g}/trash/{}", String::from_utf8_lossy(&folder))) == [".grimoire-trash", "Trip"]);
        let list = trash_list(&st);
        check!(list.len() == 2 && list.iter().all(|e| e.kind == TrashKind::File));
        // (the folder's stamp is local time read back by mktime: inside a fall-back hour it may read an hour off)
        check!(list.iter().all(|e| (e.time - rec.time).abs() <= 2 || ((e.time - rec.time).abs() - 3600).abs() <= 2));
        // back
        check!(st.restore(&entry) == Ok(Restored::File(sp("grimoire/templates/a.png"))));
        check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"template a"[..]));
        check!(std::fs::metadata(format!("{root}/grimoire/templates/a.png")).unwrap().ino() == a.ino);
        check!(!std::path::Path::new(&format!("{g}/trash/{w}")).exists());
        check!(st.restore(&folder) == Ok(Restored::File(sp("grimoire/import/Trip"))));
        check!(names(&format!("{root}/grimoire/import/Trip")) == ["p1.png", "p2.png"]);
        check!(names(&format!("{g}/trash")).is_empty());
        // an entry restored already is not there to restore
        check!(st.restore(&entry).is_err());
    }
    fsview_rename_fallback_force(false);
}

// A folder is the item listed while it is the same folder (issue #476): what was put in it or taken out after it was
// listed changes its size and time, and its Rename and Delete still go through; a file changed, or another folder
// put at its name, is refused as before.
fn a_folder_changed_inside_is_still_the_item_listed() {
    let (root, g) = tree();
    let st = open(&root, &g);
    let trip = stat_of(&st, "grimoire/import/Trip");
    // (a moment later, so the folder's time moves however fine the storage keeps it)
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(format!("{root}/grimoire/import/Trip/p3.png"), b"three").unwrap();
    std::fs::remove_file(format!("{root}/grimoire/import/Trip/p1.png")).unwrap();
    check!(!stat_of(&st, "grimoire/import/Trip").same(&trip));
    check!(stat_of(&st, "grimoire/import/Trip").same_item(&trip));
    let to = st.rename(&sp("grimoire/import/Trip"), &trip, b"Trip 2026");
    check!(to == Ok(sp("grimoire/import/Trip 2026")));
    let moved = stat_of(&st, "grimoire/import/Trip 2026");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(format!("{root}/grimoire/import/Trip 2026/p4.png"), b"four").unwrap();
    let entry = st.trash(&sp("grimoire/import/Trip 2026"), &moved);
    check!(entry.is_ok());
    check!(names(&format!("{g}/trash/{}/Trip 2026", String::from_utf8_lossy(&entry.unwrap()))) == ["p2.png", "p3.png", "p4.png"]);
    // another folder at the name: not the item listed
    std::fs::create_dir_all(format!("{root}/grimoire/templates/Set")).unwrap();
    let set = stat_of(&st, "grimoire/templates/Set");
    std::fs::rename(format!("{root}/grimoire/templates/Set"), format!("{root}/grimoire/templates/Old set")).unwrap();
    std::fs::create_dir_all(format!("{root}/grimoire/templates/Set")).unwrap();
    check!(st.trash(&sp("grimoire/templates/Set"), &set) == Err(FsWriteErr::Changed));
    check!(st.rename(&sp("grimoire/templates/Set"), &set, b"Other") == Err(FsWriteErr::Changed));
    // a file changed is still refused, and a file is never a folder's item
    let a = stat_of(&st, "grimoire/templates/a.png");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(format!("{root}/grimoire/templates/a.png"), b"template a, longer").unwrap();
    check!(st.trash(&sp("grimoire/templates/a.png"), &a) == Err(FsWriteErr::Changed));
    let old = stat_of(&st, "grimoire/templates/Old set");
    check!(!old.same_item(&a) && !a.same_item(&old));
}

// A name taken where the item goes back: " 2", then " 3" (before a file's extension, at a folder's end).
fn a_name_taken_on_restore() {
    let (root, g) = tree();
    let st = open(&root, &g);
    let mut entries = Vec::new();
    for _ in 0..3 {
        let a = stat_of(&st, "grimoire/templates/a.png");
        entries.push(st.trash(&sp("grimoire/templates/a.png"), &a).unwrap());
        std::fs::write(format!("{root}/grimoire/templates/a.png"), b"a new a").unwrap();
    }
    check!(st.restore(&entries[0]) == Ok(Restored::File(sp("grimoire/templates/a 2.png"))));
    check!(st.restore(&entries[1]) == Ok(Restored::File(sp("grimoire/templates/a 3.png"))));
    check!(read(&root, "grimoire/templates/a.png").as_deref() == Some(&b"a new a"[..]));
    check!(read(&root, "grimoire/templates/a 2.png").as_deref() == Some(&b"template a"[..]));
    let t = stat_of(&st, "grimoire/import/Trip");
    let e = st.trash(&sp("grimoire/import/Trip"), &t).unwrap();
    std::fs::create_dir(format!("{root}/grimoire/import/Trip")).unwrap();
    check!(st.restore(&e) == Ok(Restored::File(sp("grimoire/import/Trip 2"))));
    check!(names(&format!("{root}/grimoire/import/Trip 2")) == ["p1.png", "p2.png"]);
    let _ = entries;
}

// A restore refused: the folder it came from is gone, the record is missing or does not read (a link, a FIFO,
// too long, a key it does not know), it names a place outside Grimoire's folders for the user's files, or the
// item in the trash is not the one it names. The item stays in the trash each time. A FIFO for a record is never
// waited on.
fn a_restore_refused() {
    let (root, g) = tree();
    std::fs::create_dir_all(format!("{root}/grimoire/import/Work")).unwrap();
    std::fs::write(format!("{root}/grimoire/import/Work/A.pdf"), b"%PDF a").unwrap();
    let st = open(&root, &g);
    let w = stat_of(&st, "grimoire/import/Work/A.pdf");
    let gone = st.trash(&sp("grimoire/import/Work/A.pdf"), &w).unwrap();
    std::fs::remove_dir(format!("{root}/grimoire/import/Work")).unwrap();
    check!(st.restore(&gone) == Err(FsWriteErr::FolderGone));
    let ws = String::from_utf8(gone.clone()).unwrap();
    check!(names(&format!("{g}/trash/{ws}")) == [".grimoire-trash", "A.pdf"]);
    let a = stat_of(&st, "grimoire/templates/a.png");
    let e = st.trash(&sp("grimoire/templates/a.png"), &a).unwrap();
    let es = String::from_utf8(e.clone()).unwrap();
    let rec = format!("{g}/trash/{es}/.grimoire-trash");
    let good = std::fs::read(&rec).unwrap();
    let put = |body: &[u8]| {
        let _ = std::fs::remove_file(&rec);
        std::fs::write(&rec, body).unwrap();
    };
    for bad in [
        &b"from=Downloads/a.png\ntime=5\n"[..],
        b"from=documents\ntime=5\n",
        b"from=documents/dictionaries\ntime=5\n",
        b"from=documents/.a.png\ntime=5\n",
        b"from=grimoire/settings.ini\ntime=5\n",
        b"from=grimoire/templates\ntime=5\n",
        b"from=grimoire/import/done\ntime=5\n",
        b"from=grimoire/notebooks/a.png\ntime=5\n",
    ] {
        put(bad);
        check!(st.restore(&e) == Err(FsWriteErr::Refused));
    }
    put(b"from=grimoire/photos/b.png\ntime=5\n");
    check!(st.restore(&e) == Err(FsWriteErr::BadRecord)); // (the trash holds a.png, not b.png)
    for bad in [&b"from=grimoire/templates/a.png\ntime=5\nkind=file\n"[..], b"from=grimoire/templates/a.png\n", &[b'#'; 5000]] {
        put(bad);
        check!(st.restore(&e) == Err(FsWriteErr::BadRecord));
        check!(st.trash_record(&e) == Err(FsWriteErr::BadRecord));
    }
    std::fs::remove_file(&rec).unwrap();
    check!(st.restore(&e) == Err(FsWriteErr::BadRecord));
    std::fs::write(format!("{root}/elsewhere"), &good).unwrap();
    symlink(format!("{root}/elsewhere"), &rec).unwrap();
    check!(st.restore(&e) == Err(FsWriteErr::BadRecord));
    std::fs::remove_file(&rec).unwrap();
    let fifo = std::ffi::CString::new(rec.as_str()).unwrap();
    // SAFETY: a NUL-terminated path.
    check!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } == 0);
    let t0 = grimoire::util::real_now_ms();
    check!(st.restore(&e) == Err(FsWriteErr::BadRecord));
    check!(grimoire::util::real_now_ms().wrapping_sub(t0) < 1000);
    std::fs::remove_file(&rec).unwrap();
    put(&good);
    check!(names(&format!("{g}/trash/{es}")) == [".grimoire-trash", "a.png"]);
    check!(st.restore(&e) == Ok(Restored::File(sp("grimoire/templates/a.png"))));
    // names the trash does not know, a page, and paths
    for bad in [&b"notes.txt"[..], b"", b"..", b"a/b", b"files-x"] {
        check!(st.restore(bad).is_err());
    }
}

// A notebook goes back to notebooks/<id> from the name store_delete gives it (every version) and from a record whose
// from= names that folder; refused while the id is taken. A page in the trash is listed and not restored.
fn notebooks_and_pages_in_the_trash() {
    for forced in [false, true] {
        fsview_rename_fallback_force(forced);
        let (root, g) = tree();
        store_set_device(300.0, 600, 800);
        let mut nb = NotebookInfo::default();
        check!(store_create("Trip notes", "School", PAPER_BLANK, &mut nb) == 0);
        check!(store_add_page(&mut nb, 1, PAPER_BLANK) == 0);
        let id = nb.id.as_str().to_string();
        check!(store_delete_page(&mut nb, 1) == 0);
        check!(store_delete(&id) == 0);
        let st = open(&root, &g);
        let list = trash_list(&st);
        check!(list.len() == 2);
        let nbe = list.iter().find(|e| e.kind == TrashKind::Notebook).unwrap().clone();
        let page = list.iter().find(|e| e.kind == TrashKind::Page).unwrap().clone();
        check!(nbe.id == id && page.id == id && page.page > 1 && nbe.time > 0);
        check!(st.restore(&page.name) == Err(FsWriteErr::Refused));
        check!(st.trash_record(&nbe.name) == Err(FsWriteErr::Refused));
        // the name store_delete gave it
        check!(st.restore(&nbe.name) == Ok(Restored::Notebook(id.clone())));
        let mut back = NotebookInfo::default();
        check!(store_load_info(&id, &mut back) == 0 && back.name.as_str() == "Trip notes" && back.folder.as_str() == "School");
        check!(trash_list(&st).len() == 1);
        // the record form: the notebook's folder in files-<stamp>-<4 hex>/ beside a record naming notebooks/<id>
        check!(store_delete(&id) == 0);
        let old = trash_list(&st).into_iter().find(|e| e.kind == TrashKind::Notebook).unwrap();
        let w = format!("{g}/trash/files-20261115-101010-0a9f");
        std::fs::create_dir(&w).unwrap();
        std::fs::rename(format!("{g}/trash/{}", String::from_utf8_lossy(&old.name)), format!("{w}/{id}")).unwrap();
        std::fs::write(format!("{w}/.grimoire-trash"), format!("from=grimoire/notebooks/{id}\ntime=1763200000\n")).unwrap();
        // ... while a notebook of that id is there: refused, and it stays
        std::fs::create_dir(format!("{g}/notebooks/{id}")).unwrap();
        check!(st.restore(b"files-20261115-101010-0a9f") == Err(FsWriteErr::Exists));
        check!(names(&w) == [".grimoire-trash".to_string(), id.clone()]);
        std::fs::remove_dir(format!("{g}/notebooks/{id}")).unwrap();
        check!(st.restore(b"files-20261115-101010-0a9f") == Ok(Restored::Notebook(id.clone())));
        check!(store_load_info(&id, &mut back) == 0 && back.name.as_str() == "Trip notes");
        check!(!std::path::Path::new(&w).exists());
        // a record that names notebooks/<id> over an item of another name, or a file: refused
        check!(store_delete(&id) == 0);
        let old = trash_list(&st).into_iter().find(|e| e.kind == TrashKind::Notebook).unwrap();
        std::fs::create_dir(&w).unwrap();
        std::fs::rename(format!("{g}/trash/{}", String::from_utf8_lossy(&old.name)), format!("{w}/{id}")).unwrap();
        std::fs::write(format!("{w}/.grimoire-trash"), "from=grimoire/notebooks/20261115-000000-0000\ntime=1\n").unwrap();
        check!(st.restore(b"files-20261115-101010-0a9f") == Err(FsWriteErr::BadRecord));
        let _ = root;
    }
    fsview_rename_fallback_force(false);
}

// A file one byte over what the folder `to` takes (a sparse one: no disk is used, and no copy of it is ever made).
fn too_big(root: &str, p: &str, to: CopyTo) {
    let f = std::fs::File::create(format!("{root}/{p}")).unwrap();
    f.set_len(to.max_bytes() + 1).unwrap();
}

// The copy request: refused for a source that is no plain file, has changed, sits in Grimoire's own folders, has a
// name the rules for a name in Grimoire's folders refuse, is bigger than its folder takes, has a path too long for a
// job, or would leave less than the floor; else queued, and the job puts the bytes in the folder under the source's
// name (" 2" when taken), reported as a job the user waits on. A source that changes before the job reads it ends
// the job with the number that says so.
fn the_copy_request() {
    let (root, g) = tree();
    std::fs::write(format!("{root}/documents/photo.png"), vec![7u8; 200_000]).unwrap();
    let fifo = std::ffi::CString::new(format!("{root}/documents/pipe.png")).unwrap();
    // SAFETY: a NUL-terminated path.
    check!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } == 0);
    let st = open(&root, &g);
    let p = stat_of(&st, "documents/photo.png");
    check!(copy_request(&st, &sp("documents"), &stat_of(&st, "documents"), CopyTo::Photos) == Err(FsWriteErr::Walk(FsErr::NotFile)));
    check!(copy_request(&st, &sp("documents/pipe.png"), &stat_of(&st, "documents/pipe.png"), CopyTo::Photos) == Err(FsWriteErr::Walk(FsErr::NotFile)));
    check!(copy_request(&st, &sp("grimoire/PDFs/x.pdf"), &stat_of(&st, "grimoire/PDFs/x.pdf"), CopyTo::Photos) == Err(FsWriteErr::Refused));
    check!(copy_request(&st, &sp("grimoire/settings.ini"), &stat_of(&st, "grimoire/settings.ini"), CopyTo::Photos) == Err(FsWriteErr::Refused));
    let mut other = p;
    other.mtime -= 1;
    check!(copy_request(&st, &sp("documents/photo.png"), &other, CopyTo::Photos) == Err(FsWriteErr::Changed));
    // a picture over the template job's limit (templates and photos alike): refused here, with room or without,
    // and no job is queued
    check!(CopyTo::Templates.max_bytes() == grimoire::bgwork_template::TEMPLATE_MAX_BYTES as u64 && CopyTo::Photos.max_bytes() == CopyTo::Templates.max_bytes());
    check!(CopyTo::Fonts.max_bytes() == grimoire::fontcheck::FONT_FILE_MAX as u64);
    too_big(&root, "documents/huge.png", CopyTo::Photos);
    let huge = stat_of(&st, "documents/huge.png");
    for free in [None, Some(1 << 20)] {
        copy_seams(free, None);
        for to in [CopyTo::Templates, CopyTo::Photos] {
            check!(copy_request(&st, &sp("documents/huge.png"), &huge, to) == Err(FsWriteErr::TooBig));
        }
    }
    // a path a listing shows (under 600 bytes) that does not fit a job's with the listed stat before it: refused as
    // too long, with room or without
    let mut deep = String::from("documents");
    while deep.len() + 61 + "/p.png".len() < 596 {
        deep.push('/');
        deep.push_str(&"d".repeat(60));
    }
    deep.push('/');
    deep.push_str(&"e".repeat(590 - "/p.png".len() - deep.len()));
    std::fs::create_dir_all(format!("{root}/{deep}")).unwrap();
    let long = format!("{deep}/p.png");
    check!(long.len() == 590);
    std::fs::write(format!("{root}/{long}"), b"a picture").unwrap();
    let l = stat_of(&st, &long);
    for free in [None, Some(1 << 20)] {
        copy_seams(free, None);
        check!(copy_request(&st, &sp(&long), &l, CopyTo::Templates) == Err(FsWriteErr::TooLong));
    }
    // a name Files' Rename would refuse (issue #161): the copy keeps the source's name, so no copy of it is made in
    // Grimoire's folders, into any of them, with room or without, and the refusal carries the rule broken. A name
    // that ends in a space or a dot (None) breaks a rule too, but the walk refuses such a part before the rule is
    // looked at (issue #160: no name on the Kindle's storage ends so, and the part would name another entry): its
    // request is refused as a place a pick never takes from, and no copy of it is made either.
    for (name, rule) in [
        ("a:b.ttf", Some(NameRule::Char(b':'))),
        ("what?.png", Some(NameRule::Char(b'?'))),
        (" lead.ttf", Some(NameRule::LeadingSpace)),
        ("trail.ttf ", None),
        ("dot.ttf.", None),
        ("tab\there.ttf", Some(NameRule::Control)),
    ] {
        let p = format!("documents/{name}");
        std::fs::write(format!("{root}/{p}"), b"some bytes").unwrap();
        let listed = stat_of(&st, &p);
        let want = rule.map_or(Err(FsWriteErr::Refused), |rule| Err(FsWriteErr::Name(rule)));
        for free in [None, Some(1 << 20)] {
            copy_seams(free, None);
            for to in [CopyTo::Templates, CopyTo::Photos, CopyTo::Fonts] {
                check!(copy_request(&st, &sp(&p), &listed, to) == want);
            }
        }
    }
    copy_seams(None, None);
    check!(!bg_busy());
    check!(names(&format!("{g}/photos")).is_empty() && names(&format!("{g}/templates")) == ["a.png", "b.png"] && names(&format!("{g}/fonts")).is_empty());
    copy_seams(Some((100 << 20) + 199_999), None);
    check!(copy_request(&st, &sp("documents/photo.png"), &p, CopyTo::Photos) == Err(FsWriteErr::NoRoom));
    copy_seams(Some((100 << 20) + 200_000), None);
    check!(copy_request(&st, &sp("documents/photo.png"), &p, CopyTo::Photos) == Ok(()));
    check!(settle() == 1);
    copy_seams(None, None);
    check!(read(&root, "grimoire/photos/photo.png") == read(&root, "documents/photo.png"));
    check!(copy_request(&st, &sp("documents/photo.png"), &p, CopyTo::Photos) == Ok(()));
    check!(settle() == 1);
    check!(names(&format!("{g}/photos")) == ["photo 2.png", "photo.png"]);
    check!(copy_request(&st, &sp("documents/a.pdf"), &stat_of(&st, "documents/a.pdf"), CopyTo::Fonts) == Ok(()));
    check!(settle() == 1);
    check!(read(&g, "fonts/a.pdf").as_deref() == Some(&b"%PDF-1.4 a\n"[..]));
    // a source that changes after the request, before the job reads it: the job refuses, nothing is left
    std::env::set_var("GRIMOIRE_BG_DELAY_MS", "400");
    let p = stat_of(&st, "documents/photo.png");
    check!(copy_request(&st, &sp("documents/photo.png"), &p, CopyTo::Templates) == Ok(()));
    std::fs::write(format!("{root}/documents/photo.png"), vec![8u8; 200_001]).unwrap();
    check!(settle() == -1);
    // (the child's exit status, as the app's tick reads it for the toast: "File changed. Try again.")
    check!(bg_last_exit() == CopyFail::Changed as i32);
    check!(copy_refusal(CopyFail::of_exit(bg_last_exit()), CopyTo::Templates) == "File changed. Try again.");
    std::env::remove_var("GRIMOIRE_BG_DELAY_MS");
    check!(names(&format!("{g}/templates")) == ["a.png", "b.png"]);
}

// The job on its own (as the child runs it): it refuses a source that is no plain file or a link, one that is not
// the file listed or is gone, one bigger than its folder takes, a name too long once numbered (each with its own
// number, a CopyFail, which the screen reads back), a name the rules for a name in Grimoire's folders refuse (the
// request said which rule), a copy that would go under the floor, and a write that fails (a full storage): nothing
// is left in the folder each time. A temporary file a dead copy left is swept; one of a live process is not.
fn the_copy_job() {
    let (root, g) = tree();
    std::fs::write(format!("{root}/documents/font.ttf"), vec![1u8; 300_000]).unwrap();
    symlink(format!("{root}/documents/font.ttf"), format!("{root}/documents/link.ttf")).unwrap();
    let st = open(&root, &g);
    let f = stat_of(&st, "documents/font.ttf");
    let arg = |s: &FsStat, p: &str| format!("{}.{}.{}.{}.{}:{}", s.dev, s.ino, s.size, s.mtime, s.mtime_nsec, p);
    let fonts = format!("{g}/fonts");
    check!(bg_copy_file("fonts", &arg(&stat_of(&st, "documents"), "documents")) == -1);
    check!(bg_copy_file("fonts", &arg(&f, "documents/link.ttf")) == -1);
    check!(bg_copy_file("notebooks", &arg(&f, "documents/font.ttf")) == -1);
    check!(bg_copy_file("fonts", "not a request") == -1);
    let mut moved = f;
    moved.size += 1;
    check!(bg_copy_file("fonts", &arg(&moved, "documents/font.ttf")) == CopyFail::Changed as i32);
    check!(bg_copy_file("fonts", &arg(&f, "documents/gone.ttf")) == CopyFail::Changed as i32);
    check!(names(&fonts).is_empty());
    // a name the rules refuse that reached the job (the request refuses it first): not copied
    for name in ["a:b.ttf", " lead.ttf", "trail.ttf ", "dot.ttf."] {
        std::fs::write(format!("{root}/documents/{name}"), vec![2u8; 1000]).unwrap();
        check!(bg_copy_file("fonts", &arg(&stat_of(&st, &format!("documents/{name}")), &format!("documents/{name}"))) == -1);
    }
    check!(names(&fonts).is_empty());
    // a file over the folder's limit that reached the job (the request refuses it first): not copied, and the job
    // ends with the number that says so, with room or without
    too_big(&root, "documents/huge.png", CopyTo::Templates);
    too_big(&root, "documents/huge.ttf", CopyTo::Fonts);
    let before = names(&format!("{g}/templates"));
    for free in [None, Some(1 << 20)] {
        copy_seams(free, None);
        check!(bg_copy_file("templates", &arg(&stat_of(&st, "documents/huge.png"), "documents/huge.png")) == CopyFail::TooBig as i32);
        check!(bg_copy_file("photos", &arg(&stat_of(&st, "documents/huge.png"), "documents/huge.png")) == CopyFail::TooBig as i32);
        check!(bg_copy_file("fonts", &arg(&stat_of(&st, "documents/huge.ttf"), "documents/huge.ttf")) == CopyFail::TooBig as i32);
    }
    copy_seams(None, None);
    check!(names(&format!("{g}/templates")) == before && names(&format!("{g}/photos")).is_empty() && names(&fonts).is_empty());
    copy_seams(Some((100 << 20) + 299_999), None);
    check!(bg_copy_file("fonts", &arg(&f, "documents/font.ttf")) == -1);
    check!(names(&fonts).is_empty());
    copy_seams(None, Some(100_000));
    check!(bg_copy_file("fonts", &arg(&f, "documents/font.ttf")) == -1);
    check!(names(&fonts).is_empty());
    copy_seams(None, None);
    // leftovers: a dead process's temporary file goes; a live one's (this process's parent) stays
    // (a process id no system gives: above every pid_max)
    let dead = format!("{fonts}/.grimoire-copy-{}.part", i32::MAX);
    // SAFETY: getppid has no preconditions.
    let live = format!("{fonts}/.grimoire-copy-{}.part", unsafe { libc::getppid() });
    std::fs::write(&dead, b"half").unwrap();
    std::fs::write(&live, b"half").unwrap();
    check!(bg_copy_file("fonts", &arg(&f, "documents/font.ttf")) == 0);
    check!(read(&g, "fonts/font.ttf") == read(&root, "documents/font.ttf"));
    let left = names(&fonts);
    check!(left.len() == 2 && left.contains(&"font.ttf".to_string()) && left.iter().any(|n| format!("{fonts}/{n}") == live));
    // ... unless nothing has written it for over an hour: after a restart its process id is often another's
    let f2 = std::fs::OpenOptions::new().write(true).open(&live).unwrap();
    f2.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200)).unwrap();
    drop(f2);
    check!(bg_copy_file("fonts", &arg(&f, "documents/font.ttf")) == 0);
    check!(names(&fonts) == ["font 2.ttf", "font.ttf"]);
    std::fs::remove_file(format!("{fonts}/font 2.ttf")).unwrap();
    // the folder made where it is missing
    std::fs::remove_dir_all(format!("{g}/photos")).unwrap();
    check!(bg_copy_file("photos", &arg(&f, "documents/font.ttf")) == 0);
    check!(names(&format!("{g}/photos")) == ["font.ttf"]);
    // a name of 254 bytes goes in once; taken, it would be 256 with " 2": too long, said so, and nothing is left
    let wide = format!("documents/{}.png", "w".repeat(250));
    std::fs::write(format!("{root}/{wide}"), b"a picture").unwrap();
    let w = stat_of(&st, &wide);
    check!(bg_copy_file("photos", &arg(&w, &wide)) == 0);
    check!(bg_copy_file("photos", &arg(&w, &wide)) == CopyFail::TooLong as i32);
    check!(names(&format!("{g}/photos")).len() == 2);
}

// The trash's sizes (issue #144), read a slice at a time: each entry's bytes (a file's or folder's entry its item's,
// not its record's; a notebook's folder at any depth; a page's file), the total, a link anywhere neither followed
// nor counted, nothing deeper than 16 folders entered; an entry's size is told only once it is read to its end.
fn the_trash_sizes() {
    let (root, g) = tree();
    let o = outside();
    std::fs::write(format!("{o}/big"), vec![b'x'; 50_000]).unwrap();
    let st = open(&root, &g);
    let photo = sp("grimoire/photos/beach.jpg");
    std::fs::write(format!("{root}/grimoire/photos/beach.jpg"), vec![b'p'; 3000]).unwrap();
    let a = st.trash(&photo, &stat_of(&st, "grimoire/photos/beach.jpg")).unwrap();
    std::fs::create_dir_all(format!("{root}/grimoire/import/Trip/deep")).unwrap();
    std::fs::write(format!("{root}/grimoire/import/Trip/deep/x.png"), vec![b'd'; 50]).unwrap();
    symlink(format!("{o}/big"), format!("{root}/grimoire/import/Trip/link.png")).unwrap();
    let b = st.trash(&sp("grimoire/import/Trip"), &stat_of(&st, "grimoire/import/Trip")).unwrap();
    let t = format!("{g}/trash");
    let nb = "20261101-000000-0001-1790000000";
    std::fs::create_dir_all(format!("{t}/{nb}/pages")).unwrap();
    std::fs::write(format!("{t}/{nb}/notebook.ini"), vec![b'n'; 120]).unwrap();
    std::fs::write(format!("{t}/{nb}/pages/p1.qpg"), vec![b'q'; 1000]).unwrap();
    std::fs::write(format!("{t}/20261101-000000-0001-p3-1790000500"), vec![b'g'; 777]).unwrap();
    symlink(format!("{o}/big"), format!("{t}/notes-link")).unwrap();
    let mut deep = format!("{t}/deep");
    for _ in 0..18 {
        deep.push_str("/d");
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(format!("{deep}/far"), vec![b'f'; 9999]).unwrap();
    std::fs::write(format!("{t}/deep/near"), vec![b'n'; 10]).unwrap();
    // a clock a millisecond a call, and slices of 2: the walk takes many steps, and stops between them
    let mut s = st.trash_sizes().unwrap();
    let mut now = 0u32;
    let mut clock = || {
        now += 1;
        now
    };
    let mut steps = 0;
    let mut told_early = false;
    while !s.step_clocked(2, &mut clock) {
        steps += 1;
        // (an entry being read is not told: only one read to its end)
        told_early |= s.size_of(b.as_slice()).is_some_and(|n| n != 3 + 3 + 50);
        check!(steps < 10_000);
    }
    check!(steps > 3 && !told_early);
    check!(s.size_of(&a) == Some(3000));
    // Trip: p1 and p2 (3 and 3 bytes, the tree's), deep/x.png (50); its link not counted
    check!(s.size_of(&b) == Some(3 + 3 + 50));
    check!(s.size_of(nb.as_bytes()) == Some(1120));
    check!(s.size_of(b"20261101-000000-0001-p3-1790000500") == Some(777));
    check!(s.size_of(b"notes-link") == Some(0));
    // (nothing deeper than 16 folders is entered)
    check!(s.size_of(b"deep") == Some(10));
    check!(s.size_of(b"no such entry").is_none());
    check!(s.total == 3000 + 56 + 1120 + 777 + 10);
    check!(s.done && s.step(FS_SLICE_MS));
}

// The trash's own listing past the cap (issue #144): read to the folder's end a slice at a time, it keeps the 5,000
// entries fsview_trash_entries puts first (the newest by the time in each name; a name of no known form goes before
// any other), and says it is capped. A plain listing of the same folder stops at the first 5,000 the storage gives.
fn the_trash_lists_its_newest_past_the_cap() {
    let (root, g) = tree();
    let t = format!("{g}/trash");
    let n = 2 * FS_LIST_MAX + 300;
    for i in 0..n {
        std::fs::write(format!("{t}/20261101-000000-0001-p{}-{}", i + 1, 1_700_000_000 + i), b"").unwrap();
    }
    for odd in ["notes", "zzz", "a b"] {
        std::fs::write(format!("{t}/{odd}"), b"").unwrap();
    }
    let st = open(&root, &g);
    let mut l = FsListing::start_trash(&st).unwrap();
    let mut now = 0u32;
    let mut clock = || {
        now += 1;
        now
    };
    let mut steps = 0;
    while !l.step_clocked(20, &mut clock) {
        steps += 1;
        check!(l.entries.len() <= 2 * FS_LIST_MAX);
        check!(steps < 100_000);
    }
    check!(steps > 3);
    check!(l.capped && l.entries.len() == FS_LIST_MAX);
    let kept = fsview_trash_entries(&l.entries);
    check!(kept.iter().all(|e| e.kind == TrashKind::Page));
    check!(kept[0].time == 1_700_000_000 + n as i64 - 1);
    check!(kept[FS_LIST_MAX - 1].time == 1_700_000_000 + (n - FS_LIST_MAX) as i64);
    // (a trash under the cap is listed whole, the names of no known form too)
    for i in 0..n - 10 {
        std::fs::remove_file(format!("{t}/20261101-000000-0001-p{}-{}", i + 1, 1_700_000_000 + i)).unwrap();
    }
    let mut l = FsListing::start_trash(&st).unwrap();
    while !l.step(FS_SLICE_MS) {}
    check!(!l.capped && l.entries.len() == 13);
}

// Documents (2.4, issue #484): what is inside the Kindle's documents folder, at any depth, is renamed, trashed and put
// back as what is inside Grimoire's folders is, inside the Kindle's dictionaries and Downloads too; never documents
// itself nor those two folders (by name, in any case: nor may a folder take one of their names), never a hidden name,
// a sidecar by its own path, a link (as the item, or on the way: the file of a folder of the test's own outside the
// storage stays as it was), nor Grimoire's own folder when it is inside documents (its folders keep their own rules).
// A text note writes no file there.
fn documents_are_written_with_every_check() {
    let (root, g) = tree();
    let out = outside();
    for d in ["documents/Books/Series", "documents/DICTIONARIES", "documents/downloads", "documents/Book.sdr"] {
        std::fs::create_dir_all(format!("{root}/{d}")).unwrap();
    }
    for (f, body) in [
        ("documents/Books/b.epub", &b"epub b"[..]),
        ("documents/DICTIONARIES/d.mobi", b"dict"),
        ("documents/downloads/s.pdf", b"%PDF-1.4 s\n"),
        ("documents/.hidden.pdf", b"%PDF-1.4 h\n"),
    ] {
        std::fs::write(format!("{root}/{f}"), body).unwrap();
    }
    symlink(format!("{root}/documents/a.pdf"), format!("{root}/documents/alias.pdf")).unwrap();
    symlink(&out, format!("{root}/documents/Out")).unwrap();
    let st = open(&root, &g);
    for p in ["documents", "documents/DICTIONARIES", "documents/downloads", "documents/.hidden.pdf", "documents/Book.sdr", "documents/alias.pdf"] {
        let s = st.stat(&sp(p), false).unwrap_or_default();
        let (r, t) = (st.rename(&sp(p), &s, b"other"), st.trash(&sp(p), &s));
        if r != Err(FsWriteErr::Refused) || t != Err(FsWriteErr::Refused) {
            eprintln!("  {p}: rename {r:?}, trash {t:?}");
        }
        check!(r == Err(FsWriteErr::Refused) && t == Err(FsWriteErr::Refused));
    }
    check!(matches!(st.trash(&sp("documents/Out/hosts"), &FsStat::default()), Err(FsWriteErr::Walk(FsErr::Link))));
    check!(names(&out) == ["hosts"] && read(&out, "hosts").as_deref() == Some(&b"canary"[..]));
    check!(read(&root, "documents/a.pdf").is_some());
    for p in ["documents/a.pdf", "documents/Books", "documents/Books/b.epub", "documents/Books/Series", "documents/DICTIONARIES/d.mobi", "documents/downloads/s.pdf"] {
        check!(st.can_write(&sp(p)));
    }
    // renamed, trashed and put back, at any depth and inside the Kindle's folders
    let b = stat_of(&st, "documents/Books/b.epub");
    check!(st.rename(&sp("documents/Books/b.epub"), &b, b"c.epub") == Ok(sp("documents/Books/c.epub")));
    for p in ["documents/Books/c.epub", "documents/Books/Series", "documents/DICTIONARIES/d.mobi", "documents/downloads/s.pdf"] {
        let s = stat_of(&st, p);
        let e = st.trash(&sp(p), &s).unwrap();
        check!(read(&root, p).is_none() && !std::path::Path::new(&format!("{root}/{p}")).exists());
        check!(st.trash_record(&e).map(|r| r.from) == Ok(sp(p)));
        check!(st.restore(&e) == Ok(Restored::File(sp(p))));
        check!(std::fs::symlink_metadata(format!("{root}/{p}")).unwrap().ino() == s.ino);
    }
    check!(names(&format!("{g}/trash")).is_empty());
    // a folder never takes the name of one the Kindle keeps
    let books = stat_of(&st, "documents/Books");
    check!(st.rename(&sp("documents/Books"), &books, b"Dictionaries") == Err(FsWriteErr::Refused));
    check!(st.rename(&sp("documents/Books"), &books, b"DOWNLOADS") == Err(FsWriteErr::Refused));
    check!(st.rename(&sp("documents/Books"), &books, b"Books.sdr") == Err(FsWriteErr::Refused));
    // a text note writes no file in documents
    check!(!st.can_edit(&sp("documents/a.pdf")) && st.can_edit(&sp("grimoire/templates/a.png")));
    // Grimoire's own folder inside documents keeps its own rules
    let root2 = format!("{}/fsw-indocs", tl_tmp());
    let _ = std::fs::remove_dir_all(&root2);
    for d in ["documents/grimoire/PDFs", "documents/grimoire/templates", "documents/grimoire/trash", "documents/grimoire/notebooks"] {
        std::fs::create_dir_all(format!("{root2}/{d}")).unwrap();
    }
    std::fs::write(format!("{root2}/documents/grimoire/PDFs/x.pdf"), b"%PDF mirror").unwrap();
    std::fs::write(format!("{root2}/documents/grimoire/templates/t.png"), b"t").unwrap();
    std::fs::write(format!("{root2}/documents/mine.pdf"), b"%PDF mine").unwrap();
    let st2 = FsStorage::open(&root2, &format!("{root2}/documents/grimoire")).unwrap();
    for p in ["documents/grimoire", "documents/grimoire/PDFs", "documents/grimoire/PDFs/x.pdf", "documents/grimoire/trash", "documents/grimoire/notebooks"] {
        check!(!st2.can_write(&sp(p)));
    }
    check!(st2.can_write(&sp("documents/grimoire/templates/t.png")) && st2.can_write(&sp("documents/mine.pdf")));
    let x = st2.stat(&sp("documents/grimoire/PDFs/x.pdf"), false).unwrap();
    check!(st2.trash(&sp("documents/grimoire/PDFs/x.pdf"), &x) == Err(FsWriteErr::Refused));
    let _ = std::fs::remove_dir_all(&root2);
    std::env::set_var("GRIMOIRE_STORAGE", &root);
}

// A book's sidecar (2.4, issue #484): `Name.sdr` beside `Name.epub` goes to the trash with it, into its entry and named
// in its record (`with=`), and comes back with it, at the stem the book comes back under ("Solo 2.sdr" beside "Solo
// 2.txt"). A book renamed takes it along (`New.sdr`), also when only the case changes, but never over an entry: where
// the new stem's sidecar is there already, the sidecar keeps its name. One that another entry of the stem shares
// (`Name.pdf` beside `Name.epub`) stays with that one. A book put back where its sidecar's name is taken comes back
// alone (`Parted`): the entry stays, holding the sidecar and told as the sidecar's, and puts it back once its name is
// free, never under another.
fn a_books_sidecar_goes_with_it() {
    let (root, g) = tree();
    let bk = format!("{root}/documents/Books");
    std::fs::create_dir_all(format!("{bk}/Name.sdr")).unwrap();
    std::fs::write(format!("{bk}/Name.sdr/metadata.epub.lua"), b"pos=1").unwrap();
    std::fs::write(format!("{bk}/Name.epub"), b"epub").unwrap();
    let st = open(&root, &g);
    let n = stat_of(&st, "documents/Books/Name.epub");
    let e = st.trash(&sp("documents/Books/Name.epub"), &n).unwrap();
    let es = String::from_utf8(e.clone()).unwrap();
    check!(names(&bk).is_empty());
    check!(names(&format!("{g}/trash/{es}")) == [".grimoire-trash", "Name.epub", "Name.sdr"]);
    let rec = st.trash_record(&e).unwrap();
    check!(rec.from == sp("documents/Books/Name.epub") && rec.with.as_deref() == Some(&b"Name.sdr"[..]));
    check!(read(&g, &format!("trash/{es}/.grimoire-trash")).unwrap().ends_with(b"\nwith=Name.sdr\n"));
    check!(trash_list(&st).len() == 1);
    check!(st.restore(&e) == Ok(Restored::File(sp("documents/Books/Name.epub"))));
    check!(names(&bk) == ["Name.epub", "Name.sdr"]);
    check!(read(&root, "documents/Books/Name.sdr/metadata.epub.lua").as_deref() == Some(&b"pos=1"[..]));
    check!(names(&format!("{g}/trash")).is_empty());
    // renamed: the sidecar takes the new stem
    let n = stat_of(&st, "documents/Books/Name.epub");
    check!(st.rename(&sp("documents/Books/Name.epub"), &n, b"New.epub") == Ok(sp("documents/Books/New.epub")));
    check!(names(&bk) == ["New.epub", "New.sdr"]);
    // the new stem's sidecar there already: the book is renamed, its sidecar keeps its name
    std::fs::create_dir(format!("{bk}/Other.sdr")).unwrap();
    let n = stat_of(&st, "documents/Books/New.epub");
    check!(st.rename(&sp("documents/Books/New.epub"), &n, b"Other.epub") == Ok(sp("documents/Books/Other.epub")));
    check!(names(&bk) == ["New.sdr", "Other.epub", "Other.sdr"] && names(&format!("{bk}/Other.sdr")).is_empty());
    let n = stat_of(&st, "documents/Books/Other.epub");
    check!(st.rename(&sp("documents/Books/Other.epub"), &n, b"New.epub") == Ok(sp("documents/Books/New.epub")));
    check!(names(&bk) == ["New.epub", "New.sdr", "Other.sdr"]);
    check!(read(&root, "documents/Books/New.sdr/metadata.epub.lua").as_deref() == Some(&b"pos=1"[..]));
    std::fs::remove_dir(format!("{bk}/Other.sdr")).unwrap();
    // only the case: the sidecar's follows (through a temporary name on a storage that folds case)
    let n = stat_of(&st, "documents/Books/New.epub");
    check!(st.rename(&sp("documents/Books/New.epub"), &n, b"new.epub") == Ok(sp("documents/Books/new.epub")));
    check!(names(&bk) == ["new.epub", "new.sdr"]);
    // shared with another book of the stem: it stays with the one left, then goes with that one
    std::fs::write(format!("{bk}/new.pdf"), b"%PDF-1.4 new\n").unwrap();
    let n = stat_of(&st, "documents/Books/new.epub");
    let e1 = st.trash(&sp("documents/Books/new.epub"), &n).unwrap();
    check!(names(&format!("{g}/trash/{}", String::from_utf8_lossy(&e1))) == [".grimoire-trash", "new.epub"]);
    check!(st.trash_record(&e1).unwrap().with.is_none());
    check!(names(&bk) == ["new.pdf", "new.sdr"]);
    let p = stat_of(&st, "documents/Books/new.pdf");
    let e2 = st.trash(&sp("documents/Books/new.pdf"), &p).unwrap();
    check!(names(&format!("{g}/trash/{}", String::from_utf8_lossy(&e2))) == [".grimoire-trash", "new.pdf", "new.sdr"]);
    check!(names(&bk).is_empty());
    check!(st.restore(&e1) == Ok(Restored::File(sp("documents/Books/new.epub"))));
    check!(st.restore(&e2) == Ok(Restored::File(sp("documents/Books/new.pdf"))));
    check!(names(&bk) == ["new.epub", "new.pdf", "new.sdr"]);
    // its sidecar's name taken where it goes back (a lone sidecar of no book there): the pair comes back together, at
    // the first stem free for both, and the lone one is left as it was
    std::fs::write(format!("{bk}/Solo.txt"), b"solo").unwrap();
    std::fs::create_dir(format!("{bk}/Solo.sdr")).unwrap();
    std::fs::write(format!("{bk}/Solo.sdr/data"), b"d").unwrap();
    let s = stat_of(&st, "documents/Books/Solo.txt");
    let e3 = st.trash(&sp("documents/Books/Solo.txt"), &s).unwrap();
    let e3s = format!("{g}/trash/{}", String::from_utf8_lossy(&e3));
    std::fs::create_dir(format!("{bk}/Solo.sdr")).unwrap();
    check!(st.restore(&e3) == Ok(Restored::File(sp("documents/Books/Solo 2.txt"))));
    check!(names(&format!("{bk}/Solo.sdr")).is_empty() && read(&root, "documents/Books/Solo 2.sdr/data").as_deref() == Some(&b"d"[..]));
    check!(!std::path::Path::new(&e3s).exists());
    std::fs::remove_dir(format!("{bk}/Solo.sdr")).unwrap();
    let s = stat_of(&st, "documents/Books/Solo 2.txt");
    check!(st.rename(&sp("documents/Books/Solo 2.txt"), &s, b"Solo.txt") == Ok(sp("documents/Books/Solo.txt")));
    check!(read(&root, "documents/Books/Solo.sdr/data").as_deref() == Some(&b"d"[..]));
    // the book's name taken: it comes back numbered, its sidecar at the numbered stem
    let s = stat_of(&st, "documents/Books/Solo.txt");
    let e4 = st.trash(&sp("documents/Books/Solo.txt"), &s).unwrap();
    std::fs::write(format!("{bk}/Solo.txt"), b"another solo").unwrap();
    check!(st.restore(&e4) == Ok(Restored::File(sp("documents/Books/Solo 2.txt"))));
    check!(names(&bk) == ["Solo 2.sdr", "Solo 2.txt", "Solo.txt", "new.epub", "new.pdf", "new.sdr"]);
    check!(names(&format!("{g}/trash")).is_empty());
}

// A book's sidecar whose name another writer takes after the name was chosen and before its move (2.4, issue #484,
// review): the book comes back alone (`Parted`), and the sidecar stays in the entry for that book as it came back.
// Unnumbered, under its own name and its record as it was; numbered, renamed there to the book's new stem, and the
// record names the book's new path. Its Restore puts it beside that book once the name is free, and never at the old
// stem, beside a book that is not its own.
fn a_parted_restore_keeps_the_sidecar_for_its_book() {
    let (root, g) = tree();
    let bk = format!("{root}/documents/Books");
    std::fs::create_dir_all(format!("{bk}/Name.sdr")).unwrap();
    std::fs::write(format!("{bk}/Name.sdr/data"), b"its own").unwrap();
    std::fs::write(format!("{bk}/Name.epub"), b"epub").unwrap();
    let st = open(&root, &g);
    let entry = |e: &[u8]| format!("{g}/trash/{}", String::from_utf8_lossy(e));
    // unnumbered
    let n = stat_of(&st, "documents/Books/Name.epub");
    let e = st.trash(&sp("documents/Books/Name.epub"), &n).unwrap();
    let take = format!("{bk}/Name.sdr");
    fsview_sidecar_seam(Some(Box::new(move || std::fs::create_dir(&take).unwrap())));
    check!(st.restore(&e) == Ok(Restored::Parted(sp("documents/Books/Name.epub"))));
    check!(names(&entry(&e)) == [".grimoire-trash", "Name.sdr"]);
    check!(st.trash_record(&e).map(|r| r.from) == Ok(sp("documents/Books/Name.sdr")));
    check!(st.restore(&e) == Err(FsWriteErr::Exists));
    std::fs::remove_dir(format!("{bk}/Name.sdr")).unwrap();
    // (with something more in the entry, put there by hand: the entry keeps its record and that)
    std::fs::write(format!("{}/stray", entry(&e)), b"x").unwrap();
    check!(st.restore(&e) == Ok(Restored::Parted(sp("documents/Books/Name.sdr"))));
    check!(read(&root, "documents/Books/Name.sdr/data").as_deref() == Some(&b"its own"[..]));
    check!(names(&entry(&e)) == [".grimoire-trash", "stray"]);
    std::fs::remove_file(format!("{}/stray", entry(&e))).unwrap();
    check!(st.restore(&e) == Ok(Restored::Nothing));
    check!(names(&format!("{g}/trash")).is_empty());
    // numbered: another Name.epub came meanwhile, and another writer takes "Name 2.sdr" just before the sidecar moves
    let n = stat_of(&st, "documents/Books/Name.epub");
    let e = st.trash(&sp("documents/Books/Name.epub"), &n).unwrap();
    std::fs::write(format!("{bk}/Name.epub"), b"another book").unwrap();
    let take = format!("{bk}/Name 2.sdr");
    fsview_sidecar_seam(Some(Box::new(move || std::fs::create_dir(&take).unwrap())));
    check!(st.restore(&e) == Ok(Restored::Parted(sp("documents/Books/Name 2.epub"))));
    check!(names(&entry(&e)) == [".grimoire-trash", "Name 2.sdr"]);
    let rec = std::fs::read(format!("{}/.grimoire-trash", entry(&e))).unwrap();
    let from = b"\nfrom=documents/Books/Name 2.epub\n";
    check!(rec.windows(from.len()).any(|w| w == from) && rec.ends_with(b"\nwith=Name 2.sdr\n"));
    check!(st.trash_record(&e).map(|r| r.from) == Ok(sp("documents/Books/Name 2.sdr")));
    check!(st.restore(&e) == Err(FsWriteErr::Exists));
    check!(names(&bk) == ["Name 2.epub", "Name 2.sdr", "Name.epub"]);
    std::fs::remove_dir(format!("{bk}/Name 2.sdr")).unwrap();
    check!(st.restore(&e) == Ok(Restored::File(sp("documents/Books/Name 2.sdr"))));
    check!(read(&root, "documents/Books/Name 2.sdr/data").as_deref() == Some(&b"its own"[..]));
    check!(names(&bk) == ["Name 2.epub", "Name 2.sdr", "Name.epub"] && names(&format!("{g}/trash")).is_empty());
    fsview_sidecar_seam(None);
}

// Something swapped in at a book's sidecar on the way (2.4, issue #484, review): each move looks at what went and
// puts back what is not the folder it checked. Into the trash (a link to a folder outside the storage in the
// sidecar's place): the book goes, the link stays beside its place, nothing outside is touched. Back from the trash
// (a link in the entry): the book comes back, the link goes back into the entry, never into documents, and the entry
// keeps its record. On a rename: the sidecar keeps its name. And an entry whose record names at `with=` what is no
// folder (a file) puts the book back and keeps its record with that file (Parted): no entry is left without one.
fn a_sidecar_swapped_on_the_way_never_moves() {
    let (root, g) = tree();
    let out = outside();
    let bk = format!("{root}/documents/Books");
    std::fs::create_dir_all(format!("{bk}/Name.sdr")).unwrap();
    std::fs::write(format!("{bk}/Name.epub"), b"epub").unwrap();
    let st = open(&root, &g);
    let entry = |e: &[u8]| format!("{g}/trash/{}", String::from_utf8_lossy(e));
    let is_link = |p: &str| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    let swap = |at: String, aside: String, to: String| -> Box<dyn FnOnce() + Send> {
        Box::new(move || {
            std::fs::rename(&at, &aside).unwrap();
            symlink(&to, &at).unwrap();
        })
    };
    fsview_sidecar_seam(Some(swap(format!("{bk}/Name.sdr"), format!("{bk}/Aside"), out.clone())));
    let n = stat_of(&st, "documents/Books/Name.epub");
    let e = st.trash(&sp("documents/Books/Name.epub"), &n).unwrap();
    check!(names(&entry(&e)) == [".grimoire-trash", "Name.epub"]);
    check!(is_link(&format!("{bk}/Name.sdr")) && names(&out) == ["hosts"]);
    check!(st.restore(&e) == Ok(Restored::File(sp("documents/Books/Name.epub"))));
    check!(names(&format!("{g}/trash")).is_empty());
    std::fs::remove_file(format!("{bk}/Name.sdr")).unwrap();
    std::fs::rename(format!("{bk}/Aside"), format!("{bk}/Name.sdr")).unwrap();
    // back from the trash
    let n = stat_of(&st, "documents/Books/Name.epub");
    let e = st.trash(&sp("documents/Books/Name.epub"), &n).unwrap();
    let es = entry(&e);
    check!(names(&es) == [".grimoire-trash", "Name.epub", "Name.sdr"]);
    fsview_sidecar_seam(Some(swap(format!("{es}/Name.sdr"), format!("{es}/Aside"), out.clone())));
    check!(st.restore(&e) == Ok(Restored::Parted(sp("documents/Books/Name.epub"))));
    check!(names(&bk) == ["Name.epub"] && names(&es) == [".grimoire-trash", "Aside", "Name.sdr"] && is_link(&format!("{es}/Name.sdr")));
    check!(names(&out) == ["hosts"]);
    std::fs::remove_file(format!("{es}/Name.sdr")).unwrap();
    std::fs::rename(format!("{es}/Aside"), format!("{bk}/Name.sdr")).unwrap();
    // on a rename
    fsview_sidecar_seam(Some(swap(format!("{bk}/Name.sdr"), format!("{bk}/Aside"), out.clone())));
    let n = stat_of(&st, "documents/Books/Name.epub");
    check!(st.rename(&sp("documents/Books/Name.epub"), &n, b"New.epub") == Ok(sp("documents/Books/New.epub")));
    check!(names(&bk) == ["Aside", "Name.sdr", "New.epub"] && is_link(&format!("{bk}/Name.sdr")) && names(&out) == ["hosts"]);
    // a record that names a file at with=
    std::fs::write(format!("{bk}/Plain.txt"), b"plain").unwrap();
    let p = stat_of(&st, "documents/Books/Plain.txt");
    let e2 = st.trash(&sp("documents/Books/Plain.txt"), &p).unwrap();
    let e2s = entry(&e2);
    let rec = format!("{e2s}/.grimoire-trash");
    let text = std::fs::read(&rec).unwrap();
    std::fs::remove_file(&rec).unwrap();
    std::fs::write(&rec, [&text[..], b"with=Plain.sdr\n"].concat()).unwrap();
    std::fs::write(format!("{e2s}/Plain.sdr"), b"no folder").unwrap();
    check!(st.restore(&e2) == Ok(Restored::Parted(sp("documents/Books/Plain.txt"))));
    check!(names(&e2s) == [".grimoire-trash", "Plain.sdr"] && read(&root, "documents/Books/Plain.txt").is_some());
    fsview_sidecar_seam(None);
}

// Documents is the Kindle's layout (2.4, issue #484, review): with GRIMOIRE_PLACE_DOCUMENTS set when the storage
// opens, as a port whose storage names its own Documents place sets it, there is no documents zone and no Kindle
// folders, under either name, and the variable is read once (unset again, the storage open stays as it was); a
// storage opened with it unset writes in documents as before.
fn documents_stay_read_only_on_another_layout() {
    let (root, g) = tree();
    std::fs::create_dir_all(format!("{root}/Document")).unwrap();
    std::fs::write(format!("{root}/Document/b.pdf"), b"%PDF-1.4 b\n").unwrap();
    std::env::set_var("GRIMOIRE_PLACE_DOCUMENTS", "Document");
    let st = open(&root, &g);
    std::env::remove_var("GRIMOIRE_PLACE_DOCUMENTS");
    for p in ["documents/a.pdf", "Document/b.pdf"] {
        let s = stat_of(&st, p);
        check!(!st.can_write(&sp(p)));
        check!(st.trash(&sp(p), &s) == Err(FsWriteErr::Refused) && st.rename(&sp(p), &s, b"c.pdf") == Err(FsWriteErr::Refused));
    }
    check!(!st.kindle_folder(&sp("documents")) && !st.kindle_folder(&sp("Document")) && st.can_write(&sp("grimoire/templates/a.png")));
    let st = open(&root, &g);
    check!(st.can_write(&sp("documents/a.pdf")) && st.kindle_folder(&sp("documents")) && !st.can_write(&sp("Document/b.pdf")));
}

// Grimoire's folder two levels inside documents (2.4, issue #484, review): no folder it is inside is renamed or
// trashed (that would take Grimoire's folder along), nor is it, nor what is in it but by its own folders' rules; what
// is beside them is written. Grimoire's folder reached by another spelling of its name, one the names do not match (a
// storage that takes the two forms of an accented letter for one, as the Mac's does), is still refused by identity:
// on the way, and as the item. Where the storage keeps the two forms apart (Linux's), the second spelling is another
// folder and that part is passed over: the sim has no bind mount, and a link is refused before any identity is read.
fn grimoires_folder_deep_in_documents() {
    let root = format!("{}/fsw-deep", tl_tmp());
    let _ = std::fs::remove_dir_all(&root);
    let g = format!("{root}/documents/Shelf/Grimoir\u{e9}");
    for d in ["PDFs", "templates", "trash", "notebooks"] {
        std::fs::create_dir_all(format!("{g}/{d}")).unwrap();
    }
    std::fs::write(format!("{g}/PDFs/x.pdf"), b"%PDF-1.4 mirror\n").unwrap();
    std::fs::write(format!("{g}/templates/t.png"), b"t").unwrap();
    std::fs::write(format!("{root}/documents/Shelf/beside.pdf"), b"%PDF-1.4 beside\n").unwrap();
    let st = FsStorage::open(&root, &g).unwrap();
    for p in ["documents/Shelf", "documents/Shelf/Grimoir\u{e9}", "documents/Shelf/Grimoir\u{e9}/PDFs", "documents/Shelf/Grimoir\u{e9}/PDFs/x.pdf"] {
        let s = stat_of(&st, p);
        check!(!st.can_write(&sp(p)));
        check!(st.rename(&sp(p), &s, b"Moved") == Err(FsWriteErr::Refused) && st.trash(&sp(p), &s) == Err(FsWriteErr::Refused));
    }
    check!(st.can_write(&sp("documents/Shelf/beside.pdf")) && st.can_write(&sp("documents/Shelf/Grimoir\u{e9}/templates/t.png")));
    let s = stat_of(&st, "documents/Shelf/beside.pdf");
    check!(st.rename(&sp("documents/Shelf/beside.pdf"), &s, b"by.pdf") == Ok(sp("documents/Shelf/by.pdf")));
    let nfd = "documents/Shelf/Grimoire\u{301}";
    let same = std::fs::metadata(format!("{root}/{nfd}")).is_ok_and(|m| m.ino() == std::fs::metadata(&g).unwrap().ino());
    if same {
        // (the names do not match: the allow-list takes the path, and the identities refuse it)
        check!(st.can_write(&sp(&format!("{nfd}/PDFs/x.pdf"))));
        let x = std::fs::metadata(format!("{g}/PDFs/x.pdf")).unwrap();
        let listed = FsStat { dev: x.dev(), ino: x.ino(), size: x.size(), mtime: x.mtime(), mtime_nsec: x.mtime_nsec(), mode: x.mode() };
        check!(st.trash(&sp(&format!("{nfd}/PDFs/x.pdf")), &listed) == Err(FsWriteErr::Walk(FsErr::Refused)));
        let gs = stat_of(&st, nfd);
        check!(st.trash(&sp(nfd), &gs) == Err(FsWriteErr::Refused) && st.rename(&sp(nfd), &gs, b"Other") == Err(FsWriteErr::Refused));
        check!(read(&g, "PDFs/x.pdf").is_some());
    } else {
        eprintln!("  (this storage keeps the two forms of the name apart: the second spelling is passed over)");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn test_fsview_writes() {
    run!(writes_stay_in_grimoires_folders);
    run!(a_rename_never_replaces);
    run!(a_case_only_rename);
    run!(what_comes_meanwhile_is_never_replaced);
    run!(a_rename_cut_off_half_way);
    run!(a_trash_cut_off_before_its_item_moved);
    run!(what_an_import_holds_stays);
    run!(what_a_page_still_needs_stays);
    run!(trash_and_restore_a_file_and_a_folder);
    run!(a_folder_changed_inside_is_still_the_item_listed);
    run!(a_name_taken_on_restore);
    run!(a_restore_refused);
    run!(documents_are_written_with_every_check);
    run!(a_books_sidecar_goes_with_it);
    run!(a_parted_restore_keeps_the_sidecar_for_its_book);
    run!(a_sidecar_swapped_on_the_way_never_moves);
    run!(documents_stay_read_only_on_another_layout);
    run!(grimoires_folder_deep_in_documents);
    run!(notebooks_and_pages_in_the_trash);
    run!(the_copy_request);
    run!(the_copy_job);
    run!(the_trash_sizes);
    run!(the_trash_lists_its_newest_past_the_cap);
    std::env::remove_var("GRIMOIRE_STORAGE");
    let _ = std::fs::remove_dir_all(format!("{}/fsw-storage", tl_tmp()));
    let _ = std::fs::remove_dir_all(format!("{}/fsw-outside", tl_tmp()));
    done();
}

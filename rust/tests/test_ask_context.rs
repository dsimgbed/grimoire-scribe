//! Ask (Gemini from the Kindle): target pages, section ranges, the source PDF lookup, request parts and the
//! cost estimate, ai_context.rs.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_context::*;
use grimoire::ai_gemini::Part;
use grimoire::ai_presets::*;
use grimoire::bgimage::*;
use grimoire::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use testlib::*;

const W: i32 = 620;
const H: i32 = 826;
const DPI: f32 = 100.0;
const NOTES_PID: u32 = 2;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain")
}

fn tiny_pdf() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/tiny.pdf")
}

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

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("ask_ctx_{}_{}_{}", std::process::id(), tag, N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The fixture notebook copied into a fresh store, with its Zotero PDF pointing at the tiny PDF.
fn open_fixture(tag: &str) -> (NotebookInfo, PathBuf) {
    let root = tmp(tag);
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(DPI, W, H);
    let dir = root.join("notebooks").join("spain");
    copy_dir(&fixture_dir(), &dir);
    set_pdf_path(&dir, tiny_pdf().to_str().unwrap());
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    (nb, root)
}

fn set_pdf_path(nb_dir: &Path, path: &str) {
    let f = nb_dir.join("zotero_source.json");
    let t = std::fs::read_to_string(&f).unwrap();
    let start = t.find("\"pdf_local_path\":\"").unwrap() + "\"pdf_local_path\":\"".len();
    let end = start + t[start..].find('"').unwrap();
    std::fs::write(&f, format!("{}{}{}", &t[..start], path, &t[end..])).unwrap();
}

fn preset(model: Option<&str>) -> Preset {
    Preset {
        id: "t".into(),
        label: "T".into(),
        output: OutputKind::Marks,
        pages: PagesSel::ThisPage,
        context: ContextLevel::Nearby,
        web: false,
        placement: Placement::After,
        model: model.map(|m| m.to_string()),
        thinking: None,
        prompt: "p".into(),
    }
}

fn names(v: &[(i32, &str)]) -> Vec<(i32, String)> {
    v.iter().map(|(i, s)| (*i, s.to_string())).collect()
}

fn section_from_names() {
    let docs = [true; 6];
    let no_answers = [false; 6];
    check!(section_range(&names(&[(0, "A"), (3, "B")]), &docs, &no_answers, 2, 60) == Some((0, 2)));
    check!(section_range(&names(&[(0, "A"), (3, "B")]), &docs, &no_answers, 3, 60) == Some((3, 5)));
    // no names, or none at or before the page
    check!(section_range(&[], &docs, &no_answers, 2, 60).is_none());
    check!(section_range(&names(&[(3, "B")]), &docs, &no_answers, 2, 60).is_none());
    // a named answer page and a named notes page inside the range do not cut it; a document page with no name does not either
    let doc = [true, true, false, true, true, true];
    let ans = [false, false, true, false, false, false];
    let nm = names(&[(0, "A"), (2, "Answers - p.1"), (4, "B")]);
    check!(section_range(&nm, &doc, &ans, 1, 60) == Some((0, 3)));
    check!(section_range(&nm, &doc, &ans, 5, 60) == Some((4, 5)));
    // standing on the answer page, the section is the one it sits in
    check!(section_range(&nm, &doc, &ans, 2, 60) == Some((0, 3)));
    let notes_named = names(&[(0, "A"), (2, "My notes"), (4, "B")]);
    check!(section_range(&notes_named, &doc, &[false; 6], 1, 60) == Some((0, 3)));
    // a blank name is no name
    check!(section_range(&names(&[(0, "  ")]), &docs, &no_answers, 0, 60).is_none());
    // 100 pages are cut to 60: from the start, or around the page when it lies further in
    let big = vec![true; 101];
    let none = vec![false; 101];
    let nm = names(&[(0, "Long chapter")]);
    check!(section_range(&nm, &big, &none, 0, 60) == Some((0, 59)));
    check!(section_range(&nm, &big, &none, 59, 60) == Some((0, 59)));
    let (lo, hi) = section_range(&nm, &big, &none, 80, 60).unwrap();
    check!(hi - lo + 1 == 60 && lo <= 80 && 80 <= hi && hi <= 100);
    let (lo, hi) = section_range(&nm, &big, &none, 100, 60).unwrap();
    check!((lo, hi) == (41, 100));
}

fn nearby_includes_notes_page() {
    let (nb, _root) = open_fixture("nearby");
    let a = NotebookAnswers::default();
    let s = AiSettings::default();
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.len() == 1 && plan.targets[0].index == 0 && plan.targets[0].page_id == 1);
    check!(plan.targets[0].label.starts_with("p.1") && plan.targets[0].label.contains("1. Introduction"));
    check!(plan.context_pages.len() == 1 && plan.context_pages[0].page_id == NOTES_PID && plan.context_pages[0].index == 1);
    check!(plan.context_pages[0].label == "p.2");
    check!(plan.est_images == 2 && plan.whole_book.is_none());
    // from the notes page, the document pages either side
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 2]);
    // a wider radius, and answer pages never count
    let wide = AiSettings { nearby_radius: 2, ..AiSettings::default() };
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &wide, &a);
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 2, 3]);
    let mut ans = NotebookAnswers::default();
    ans.answer_pages.insert(3, 1);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &wide, &ans);
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![1, 3]);
}

fn section_pages_and_context() {
    let (nb, _root) = open_fixture("section");
    let a = NotebookAnswers::default();
    let s = AiSettings::default();
    // names on pages 1 and 4: from the notes page the section is pages 1..3
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::Section, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 1, 2]);
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![3]);
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Section, &s, &a);
    check!(plan.targets.len() == 1 && plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 2]);
    // page 4 starts the next section
    let plan = plan_ask(&nb, 3, &preset(None), PagesSel::Section, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.index).collect::<Vec<_>>() == vec![3]);
}

fn new_marks_targets() {
    let (nb, _root) = open_fixture("newmarks");
    let s = AiSettings::default();
    let mut a = NotebookAnswers::default();
    // no ink anywhere: nothing to answer
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty() && plan.est_images == 0);
    // ink on the notes page and the third page
    for index in [1, 2] {
        let mut p: Option<Box<Page>> = None;
        check!(store_read_page(&nb, index, &mut p) == 0);
        let mut p = p.unwrap();
        page_add(&mut p, stroke_at(&[(100.0, 100.0), (200.0, 120.0), (300.0, 130.0)], TOOL_BALLPOINT, 1.0));
        check!(store_save_page(&nb, index, &p) == 0);
    }
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.index).collect::<Vec<_>>() == vec![1, 2]);
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 3]);
    // once recorded (fingerprint and file stat), a page is not new until its file changes
    let nb_dir = Path::new(&store_root()).join("notebooks").join("spain");
    let (len, mt) = file_stat(&nb_dir.join("p2.qpg")).unwrap();
    record_page(&mut a, 2, ink_of(&nb, 1), len, mt);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.index).collect::<Vec<_>>() == vec![2]);
    // a state with the fingerprint but no stat (written before stats) leaves the page a candidate
    a.stats.clear();
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.index).collect::<Vec<_>>() == vec![1, 2] && plan.confirm_new);
}

fn ink_of(nb: &NotebookInfo, index: i32) -> u64 {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    ink_fingerprint(&p.unwrap())
}

fn draw_line(nb: &NotebookInfo, index: i32, y: f32) {
    let mut p: Option<Box<Page>> = None;
    assert_eq!(store_read_page(nb, index, &mut p), 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(100.0, y), (200.0, y + 10.0), (300.0, y)], TOOL_BALLPOINT, 1.0));
    assert_eq!(store_save_page(nb, index, &p), 0);
}

fn set_mtime(path: &Path, secs_later: u64) {
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(std::fs::metadata(path).unwrap().modified().unwrap() + std::time::Duration::from_secs(secs_later)).unwrap();
}

fn new_marks_plan_is_stat_only() {
    use std::os::unix::fs::PermissionsExt;
    let (nb, root) = open_fixture("statonly");
    let s = AiSettings::default();
    draw_line(&nb, 1, 200.0);
    let file = root.join("notebooks/spain/p2.qpg");
    let mut a = NotebookAnswers::default();
    let (len, mt) = file_stat(&file).unwrap();
    record_page(&mut a, 2, ink_of(&nb, 1), len, mt);
    // the file is garbled (same length, same time) and made unreadable: the plan still calls it unchanged,
    // because it never opens it
    let keep = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::fs::write(&file, vec![0xAAu8; len as usize]).unwrap();
    std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_modified(keep).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    check!(file_stat(&file) == Some((len, mt)));
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty() && plan.est_images == 0);
    // with every page file unreadable the plan still knows which pages are document pages (from
    // bg/pages.ini): the section of the notes page is pages 1 to 3, whatever the files hold
    for f in ["p1.qpg", "p3.qpg", "p4.qpg"] {
        std::fs::set_permissions(root.join("notebooks/spain").join(f), std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::Section, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 1, 2]);
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![3]);
    for f in ["p1.qpg", "p3.qpg", "p4.qpg"] {
        std::fs::set_permissions(root.join("notebooks/spain").join(f), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    // the control: a changed time makes the same unreadable page a candidate, so the check is by stat
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    set_mtime(&file, 5);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.page_id).collect::<Vec<_>>() == vec![2]);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
}

fn stat_changed_same_ink_dropped_in_child() {
    let (nb, root) = open_fixture("samelink");
    let s = AiSettings::default();
    draw_line(&nb, 1, 200.0);
    let f2 = root.join("notebooks/spain/p2.qpg");
    let mut a = NotebookAnswers::default();
    let (len, mt) = file_stat(&f2).unwrap();
    record_page(&mut a, 2, ink_of(&nb, 1), len, mt);
    // the file's time changes with its ink as it was (a compaction); page 3 gets new ink
    set_mtime(&f2, 7);
    draw_line(&nb, 2, 300.0);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.page_id).collect::<Vec<_>>() == vec![2, 3]);
    let built = build_parts_report(&nb, &plan, &preset(None), &a, &root.join("w"), &InlineBudget::default()).unwrap();
    check!(!built.nothing_new() && built.sent.len() == 1 && built.sent[0].page_id == 3);
    let f3 = root.join("notebooks/spain/p3.qpg");
    check!(built.sent[0].fingerprint == ink_of(&nb, 2));
    check!((built.sent[0].len, built.sent[0].mtime) == file_stat(&f3).unwrap());
    // the page left out is reported, with its stat as it is now
    check!(built.confirmed.len() == 1 && built.confirmed[0].page_id == 2);
    check!(built.confirmed[0].fingerprint == ink_of(&nb, 1));
    check!((built.confirmed[0].len, built.confirmed[0].mtime) == file_stat(&f2).unwrap());
    // image 1 is page 3 (the context was planned around both)
    let Part::Text(t) = &built.parts[0] else { panic!("first part is text") };
    check!(t.contains("Image 1 is p.3.") && !t.contains("Image 1 is p.2"));
    // recording what the API returned (sent and confirmed) leaves nothing new in the next plan
    for sp in built.sent.iter().chain(&built.confirmed) {
        record_page(&mut a, sp.page_id, sp.fingerprint, sp.len, sp.mtime);
    }
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty() && plan.est_images == 0);
    // every candidate is a false alarm: Ok with nothing to send, and recording `confirmed` ends it
    set_mtime(&f2, 9);
    set_mtime(&f3, 9);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.len() == 2);
    let work = root.join("w2");
    let built = build_parts_report(&nb, &plan, &preset(None), &a, &work, &InlineBudget::default()).unwrap();
    check!(built.nothing_new() && built.parts.is_empty() && built.sent.is_empty() && built.confirmed.len() == 2);
    check!(!work.exists() || std::fs::read_dir(&work).unwrap().next().is_none());
    check!(build_parts(&nb, &plan, &preset(None), &a, &root.join("w2b")).unwrap().is_empty());
    for sp in &built.confirmed {
        record_page(&mut a, sp.page_id, sp.fingerprint, sp.len, sp.mtime);
    }
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty());
    // asked for by name, a page is sent whatever was recorded
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    let built = build_parts_report(&nb, &plan, &preset(None), &a, &root.join("w3"), &InlineBudget::default()).unwrap();
    check!(built.sent.len() == 1 && built.sent[0].page_id == 2 && built.confirmed.is_empty());
    // a plan that is not a search for new marks and has no page is an error (an empty notebook)
    let mut none = plan.clone();
    none.targets.clear();
    check!(build_parts_report(&nb, &none, &preset(None), &a, &root.join("w4"), &InlineBudget::default()) == Err(ERR_NO_PAGES.to_string()));
}

fn empty_page_file_skipped() {
    let (nb, root) = open_fixture("emptyfile");
    let s = AiSettings::default();
    let a = NotebookAnswers::default();
    let empty = empty_page_file_len();
    // what the store wrote for the fixture's empty pages (a document page is the longer, 24 bytes)
    for f in ["p1.qpg", "p2.qpg", "p3.qpg", "p4.qpg"] {
        check!(std::fs::metadata(root.join("notebooks/spain").join(f)).unwrap().len() <= empty);
    }
    check!(empty >= 20 && empty <= 32);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty());
    // one stroke makes the file bigger than an empty page's
    draw_line(&nb, 0, 200.0);
    check!(std::fs::metadata(root.join("notebooks/spain/p1.qpg")).unwrap().len() > empty);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.page_id).collect::<Vec<_>>() == vec![1]);
    // a page whose file is missing (a blank page has none) is skipped too
    std::fs::remove_file(root.join("notebooks/spain/p4.qpg")).unwrap();
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.iter().map(|r| r.page_id).collect::<Vec<_>>() == vec![1]);
    // ink erased again: the file is back to an empty page's, and it is skipped
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 0, &mut p) == 0);
    let mut p = p.unwrap();
    p.strokes.clear();
    check!(store_save_page(&nb, 0, &p) == 0);
    let plan = plan_ask(&nb, 0, &preset(None), PagesSel::NewMarks, ContextLevel::Nearby, &s, &a);
    check!(plan.targets.is_empty());
}

fn whole_book_needs_known_pdf() {
    let (nb, root) = open_fixture("whole");
    let a = NotebookAnswers::default();
    let s = AiSettings::default();
    let dir = root.join("notebooks").join("spain");
    // the Zotero path exists: the whole book is the PDF, and no pages ride beside it
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::WholeBook, &s, &a);
    check!(plan.whole_book == Some(tiny_pdf()) && plan.context_pages.is_empty() && plan.want_whole_book);
    check!(plan.est_images == 1 + 2);
    // not asked for: the PDF is only known
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    check!(plan.whole_book.is_none() && plan.source_pdf == Some(tiny_pdf()));
    // the Zotero path is gone and there is no source.ini record: no whole book (the nearby pages stand in)
    set_pdf_path(&dir, "/nonexistent/book.pdf");
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::WholeBook, &s, &a);
    check!(plan.whole_book.is_none() && plan.source_pdf.is_none());
    check!(plan.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![0, 2]);
    let mut plan = plan;
    resolve_source_pdf(&nb, &mut plan, &root.join("docs"));
    check!(plan.whole_book.is_none() && plan.source_pdf.is_none() && plan.context_pages.len() == 2);
    // with no zotero_source.json either
    std::fs::remove_file(dir.join("zotero_source.json")).unwrap();
    check!(find_source_pdf(&dir, &root, &root.join("docs")).is_none());
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::WholeBook, &s, &a);
    check!(plan.whole_book.is_none());
}

fn write_sized(path: &Path, size: usize, seed: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut data: Vec<u8> = (0..size).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect();
    // (a source PDF is looked for among files that begin as a PDF does; an .epub stand-in begins as a ZIP)
    let head: &[u8] = if path.extension().is_some_and(|e| e == "epub") { b"PK\x03\x04" } else { b"%PDF" };
    data[..4.min(size)].copy_from_slice(&head[..4.min(size)]);
    std::fs::write(path, data).unwrap();
}

fn record_line(data: &[u8]) -> String {
    format!("file=sha256:{}:{}:{}\n", grimoire::sha256::sha256_of(data), data.len(), "0123456789abcdef0123456789abcdef")
}

fn find_pdf_by_hash() {
    let root = tmp("findhash");
    let docs = root.join("docs");
    let nb_dir = root.join("nb");
    std::fs::create_dir_all(&nb_dir).unwrap();
    write_sized(&docs.join("a/decoy.pdf"), 5000, 1);
    write_sized(&docs.join("b/c/real.pdf"), 5000, 2);
    write_sized(&docs.join("other.pdf"), 4999, 2);
    let real = std::fs::read(docs.join("b/c/real.pdf")).unwrap();
    std::fs::write(nb_dir.join("source.ini"), format!("# x\nbook=abc\n{}", record_line(&real))).unwrap();
    check!(find_source_pdf(&nb_dir, &root, &docs) == Some(docs.join("b/c/real.pdf")));
    // import/done is searched too
    let moved = root.join("import/done/Spain.pdf");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(docs.join("b/c/real.pdf"), &moved).unwrap();
    check!(find_source_pdf(&nb_dir, &root, &docs) == Some(moved.clone()));
    // a record no file matches (same size, other bytes), a malformed record, and none at all
    let mut other = real.clone();
    other[0] ^= 1;
    std::fs::write(nb_dir.join("source.ini"), record_line(&other)).unwrap();
    check!(find_source_pdf(&nb_dir, &root, &docs).is_none());
    std::fs::write(nb_dir.join("source.ini"), "file=md5:abc:5000:key\nfile=sha256:ABC:5000:key\n").unwrap();
    check!(find_source_pdf(&nb_dir, &root, &docs).is_none());
    std::fs::remove_file(nb_dir.join("source.ini")).unwrap();
    check!(find_source_pdf(&nb_dir, &root, &docs).is_none());
    // too deep is not searched
    std::fs::write(nb_dir.join("source.ini"), record_line(&real)).unwrap();
    std::fs::remove_file(&moved).unwrap();
    write_sized(&docs.join("1/2/3/4/5/deep.pdf"), 5000, 2);
    check!(find_source_pdf(&nb_dir, &root, &docs).is_none());
    write_sized(&docs.join("1/2/3/4/ok.pdf"), 5000, 2);
    check!(find_source_pdf(&nb_dir, &root, &docs) == Some(docs.join("1/2/3/4/ok.pdf")));
    // Zotero's own path wins when it exists
    let zdir = root.join("nbz");
    std::fs::create_dir_all(&zdir).unwrap();
    let (_nb, fx_root) = open_fixture("zpath");
    std::fs::copy(fx_root.join("notebooks/spain/zotero_source.json"), zdir.join("zotero_source.json")).unwrap();
    std::fs::write(zdir.join("source.ini"), record_line(&real)).unwrap();
    check!(find_source_pdf(&zdir, &root, &docs) == Some(tiny_pdf()));
}

fn resolve_finds_hash_for_whole_book() {
    let (nb, root) = open_fixture("resolve");
    let dir = root.join("notebooks").join("spain");
    set_pdf_path(&dir, "/nonexistent/book.pdf");
    let docs = root.join("docs");
    write_sized(&docs.join("Spain.pdf"), 3000, 9);
    let data = std::fs::read(docs.join("Spain.pdf")).unwrap();
    std::fs::write(dir.join("source.ini"), record_line(&data)).unwrap();
    let a = NotebookAnswers::default();
    let mut plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::WholeBook, &AiSettings::default(), &a);
    check!(plan.whole_book.is_none() && plan.context_pages.len() == 2);
    resolve_source_pdf(&nb, &mut plan, &docs);
    check!(plan.whole_book == Some(docs.join("Spain.pdf")) && plan.context_pages.is_empty());
    let work = root.join("work");
    let parts = build_parts(&nb, &plan, &preset(None), &a, &work).unwrap();
    check!(parts.len() == 3 && matches!(&parts[1], Part::Pdf(p) if *p == docs.join("Spain.pdf")) && matches!(&parts[2], Part::Png(_)));
    check!(matches!(&parts[0], Part::Text(t) if t.contains("whole source book")));
}

// fork: EPUB import: an imported EPUB's text layer is the whole book; its file record is never sent as a PDF
fn epub_text_layer_is_the_whole_book() {
    let (nb, root) = open_fixture("epubtext");
    let dir = root.join("notebooks").join("spain");
    set_pdf_path(&dir, "/nonexistent/book.pdf");
    let docs = root.join("docs");
    // the record names a file that is there (the EPUB in import/done): still no PDF
    write_sized(&docs.join("Spain.epub"), 3000, 9);
    let data = std::fs::read(docs.join("Spain.epub")).unwrap();
    std::fs::write(dir.join("source.ini"), record_line(&data)).unwrap();
    let pages = vec![(1, "Chapter One\nIt was a dark night.".to_string()), (2, "Back\\slash".to_string())];
    std::fs::write(dir.join(grimoire::epubtext::EPUBTEXT_FILE), grimoire::epubtext::epubtext_ini(&pages)).unwrap();
    check!(grimoire::epubtext::epubtext_parse(&grimoire::epubtext::epubtext_ini(&pages)) == pages);
    check!(find_source_pdf(&dir, &root, &docs).is_none());
    // without the text layer too, a file the record names that is no PDF is never the source PDF
    let bare = root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::write(bare.join("source.ini"), record_line(&data)).unwrap();
    check!(find_source_pdf(&bare, &root, &docs).is_none());
    let a = NotebookAnswers::default();
    let mut plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::WholeBook, &AiSettings::default(), &a);
    resolve_source_pdf(&nb, &mut plan, &docs);
    check!(plan.whole_book.is_none() && plan.source_pdf.is_none());
    let parts = build_parts(&nb, &plan, &preset(None), &a, &root.join("work")).unwrap();
    check!(!parts.iter().any(|p| matches!(p, Part::Pdf(_))));
    check!(matches!(&parts[0], Part::Text(t) if t.contains("from the imported EPUB") && t.contains("[Page 1]\nChapter One\nIt was a dark night.") && t.contains("Back\\slash")));
    // the sheet's estimate counts the text (about four bytes a token), and the whole-book text takes the place of the
    // nearby pages: only the target goes as a picture
    check!(plan.context_pages.is_empty() && plan.targets.len() == 1);
    let text_len = std::fs::metadata(dir.join(grimoire::epubtext::EPUBTEXT_FILE)).unwrap().len() as f64;
    let s0 = AiSettings::default();
    let pr = price_of(&s0, model_for(&preset(None), &s0));
    check!(plan.est_images == 1);
    check_near!(plan.est_cost, estimate_cost(1, &preset(None), &s0) + text_len / 4.0 * pr.input_per_m / 1e6, 1e-12);
    check!(parts.iter().filter(|p| matches!(p, Part::Png(_))).count() == 1);
    // a narrower context sends no book text
    let near = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    let parts = build_parts(&nb, &near, &preset(None), &a, &root.join("work2")).unwrap();
    check!(matches!(&parts[0], Part::Text(t) if !t.contains("imported EPUB")));
}

fn source_pdf_search_is_lazy_and_remembered() {
    let (nb, root) = open_fixture("lazy");
    let dir = root.join("notebooks").join("spain");
    set_pdf_path(&dir, "/nonexistent/book.pdf");
    let docs = root.join("docs");
    write_sized(&docs.join("Spain.pdf"), 3000, 9);
    let data = std::fs::read(docs.join("Spain.pdf")).unwrap();
    std::fs::write(dir.join("source.ini"), record_line(&data)).unwrap();
    let a = NotebookAnswers::default();
    let s = AiSettings { nearby_radius: 2, ..AiSettings::default() };
    // a question that does not need the book never searches for it
    let mut plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    resolve_source_pdf(&nb, &mut plan, &docs);
    check!(plan.source_pdf.is_none() && plan.whole_book.is_none());
    let looked = std::cell::Cell::new(0);
    let find = || {
        looked.set(looked.get() + 1);
        source_pdf_of(&nb, &docs, None)
    };
    let built = build_parts_report_with(&nb, &plan, &preset(None), &a, &root.join("w0"), &InlineBudget { max_bytes: u64::MAX, min_width: W }, &find, "2026-12-01").unwrap();
    // the text part opens with the date it was given (the model has no clock)
    check!(matches!(&built.parts[0], Part::Text(t) if t.starts_with("Today's date is 2026-12-01.\nNotebook: ")));
    check!(looked.get() == 0 && !built.parts.iter().any(|p| matches!(p, Part::Pdf(_))));
    // it does, when the context pictures do not fit and the PDF can take their place
    let total: u64 = built.parts.iter().filter_map(|p| if let Part::Png(f) = p { std::fs::metadata(f).ok().map(|m| m.len()) } else { None }).sum();
    let built = build_parts_report_with(&nb, &plan, &preset(None), &a, &root.join("w1"), &InlineBudget { max_bytes: total - 1, min_width: W }, &find, "2026-12-01").unwrap();
    check!(looked.get() == 1 && built.parts.iter().any(|p| matches!(p, Part::Pdf(f) if *f == docs.join("Spain.pdf"))));
    // a path the search found is remembered: later asks use it with no search at all
    let mem = root.join("ai/sources/spain.path");
    check!(find_source_pdf_cached(&dir, &root, &docs, Some(&mem)) == Some(docs.join("Spain.pdf")));
    check!(std::fs::read_to_string(&mem).unwrap().trim() == docs.join("Spain.pdf").to_string_lossy());
    check!(find_source_pdf_cached(&dir, &root, &root.join("nowhere"), Some(&mem)) == Some(docs.join("Spain.pdf")));
    // not once the file changed size or went
    write_sized(&docs.join("Spain.pdf"), 3001, 9);
    check!(find_source_pdf_cached(&dir, &root, &root.join("nowhere"), Some(&mem)).is_none());
}

fn stroke_at(pts: &[(f32, f32)], tool: ToolKind, mm: f32) -> Box<Stroke> {
    let mut tp = ToolParams::default();
    tool_params_default(tool, &mut tp);
    tp.size_min_mm = mm;
    tp.size_max_mm = mm;
    let mut s = stroke_new(tool, &tp, 7);
    for (i, (x, y)) in pts.iter().enumerate() {
        let q = PenSample { x: *x, y: *y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: i as u32 * 4 };
        stroke_append(&mut s, &q, DPI);
    }
    s
}

fn decode(path: &Path) -> (Vec<u8>, i32, i32) {
    let data = std::fs::read(path).unwrap();
    let mut pic = BgPicture { px: Vec::new(), w: 0, h: 0, ch: 0 };
    let mut why = "";
    assert_eq!(bgimage_decode(&data, &mut pic, &mut why), 0);
    assert_eq!(pic.ch, 1);
    (pic.px, pic.w, pic.h)
}

/// The lightest and darkest pixel of a rectangle.
fn range_in(px: &[u8], w: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> (u8, u8) {
    let (mut lo, mut hi) = (255u8, 0u8);
    for y in y0..y1 {
        for x in x0..x1 {
            let v = px[(y * w + x) as usize];
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    (lo, hi)
}

fn png_paths(parts: &[Part]) -> Vec<PathBuf> {
    parts.iter().filter_map(|p| if let Part::Png(f) = p { Some(f.clone()) } else { None }).collect()
}

fn parts_grey_answered() {
    let (nb, root) = open_fixture("grey");
    // two thick lines on the notes page: the upper one is answered, the lower is not
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut p) == 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(100.0, 200.0), (200.0, 200.0), (300.0, 200.0)], TOOL_FINELINER, 2.0));
    page_add(&mut p, stroke_at(&[(100.0, 500.0), (200.0, 500.0), (300.0, 500.0)], TOOL_FINELINER, 2.0));
    check!(store_save_page(&nb, 1, &p) == 0);
    let mut a = NotebookAnswers::default();
    let bx = stroke_box_k(p.strokes[0].bbox, W, H);
    a.items.push(MarkItem { n: 1, page_id: NOTES_PID, box_k: bx, answer_page_id: 9, quote: String::new() });
    check!(stroke_is_answered(&a, NOTES_PID, bx) && !stroke_is_answered(&a, NOTES_PID, stroke_box_k(p.strokes[1].bbox, W, H)));
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    let work = root.join("work");
    let parts = build_parts(&nb, &plan, &preset(None), &a, &work).unwrap();
    let pngs = png_paths(&parts);
    check!(pngs.len() == 3);
    // the notes page is the one to answer: it comes first
    let (px, w, h) = decode(&pngs[0]);
    check!(w == W && h == H);
    let (lo_answered, hi_answered) = range_in(&px, w, 150, 197, 250, 204);
    check!(lo_answered >= 150 && lo_answered < 230);
    check!(hi_answered >= 150);
    let (lo_new, _) = range_in(&px, w, 150, 497, 250, 504);
    check!(lo_new < 80);
    // the text names every image
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    check!(t.contains("Spain 1492") && t.contains("A History of Spain") && t.contains("J. Lynch") && t.contains("1991"));
    check!(t.contains("Image 1 is p.2.") && t.contains("Image 2 is p.1") && t.contains("Image 3 is p.3"));
    check!(t.contains("(context)"));
    // without a record the same page is all black ink
    let none = NotebookAnswers::default();
    let parts = build_parts(&nb, &plan, &preset(None), &none, &root.join("work2")).unwrap();
    let (px, w, _) = decode(&png_paths(&parts)[0]);
    check!(range_in(&px, w, 150, 197, 250, 204).0 < 80);
    // an erase stroke still cuts the answered ink it crosses
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut p) == 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(200.0, 190.0), (200.0, 210.0)], TOOL_ERASER, 6.0));
    check!(store_save_page(&nb, 1, &p) == 0);
    let parts = build_parts(&nb, &plan, &preset(None), &a, &root.join("work3")).unwrap();
    let (px, w, _) = decode(&png_paths(&parts)[0]);
    check!(range_in(&px, w, 198, 197, 202, 204).0 >= 230);
}

fn estimate_matches_formula() {
    let s = AiSettings::default();
    let want = (5.0 * 1120.0 + 1500.0) * 0.75e-6 + 3000.0 * 3.75e-6;
    check_near!(estimate_cost(5, &preset(None), &s), want, 1e-12);
    check_near!(estimate_cost(5, &preset(Some("gemini-3.8-flash")), &s), want, 1e-12);
    check_near!(estimate_cost(0, &preset(None), &s), 1500.0 * 0.75e-6 + 3000.0 * 3.75e-6, 1e-12);
    // a preset's model has its own price; a model with no price is estimated at the dearest listed
    let mut s2 = s.clone();
    s2.prices.insert("cheap".into(), Prices { input_per_m: 0.25, output_per_m: 1.5, search_per_k: 14.0, free_searches: 5000 });
    check_near!(estimate_cost(5, &preset(Some("cheap")), &s2), (5.0 * 1120.0 + 1500.0) * 0.25e-6 + 3000.0 * 1.5e-6, 1e-12);
    check_near!(estimate_cost(5, &preset(Some("unknown")), &s2), want, 1e-12);
    // the plan carries the estimate of the images it counts
    let (nb, _root) = open_fixture("estimate");
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &NotebookAnswers::default());
    check!(plan.est_images == 3);
    check_near!(plan.est_cost, estimate_cost(3, &preset(None), &s), 1e-12);
}

fn inline_limit_steps() {
    let (nb, root) = open_fixture("limit");
    // some ink so the pictures are not all alike
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut p) == 0);
    let mut p = p.unwrap();
    for k in 0..40 {
        let y = 60.0 + k as f32 * 15.0;
        page_add(&mut p, stroke_at(&[(40.0, y), (300.0, y + 9.0), (580.0, y)], TOOL_PENCIL, 0.5));
    }
    check!(store_save_page(&nb, 1, &p) == 0);
    let a = NotebookAnswers::default();
    let s = AiSettings { nearby_radius: 2, ..AiSettings::default() };
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
    check!(plan.context_pages.len() == 3);
    let size = |parts: &[Part]| png_paths(parts).iter().map(|f| std::fs::metadata(f).unwrap().len()).sum::<u64>();
    let full = build_parts_with(&nb, &plan, &preset(None), &a, &root.join("w0"), &InlineBudget { max_bytes: u64::MAX, min_width: 100 }).unwrap();
    let full_size = size(&full);
    check!(png_paths(&full).len() == 4);
    // a limit just under the total: the pictures are made narrower, all pages kept
    let b = InlineBudget { max_bytes: full_size - 1, min_width: 100 };
    let narrow = build_parts_with(&nb, &plan, &preset(None), &a, &root.join("w1"), &b).unwrap();
    check!(png_paths(&narrow).len() == 4 && size(&narrow) <= b.max_bytes);
    let (_, w, h) = decode(&png_paths(&narrow)[0]);
    check!(w < W && w >= 100 && h > 0);
    // with no room to narrow, the context goes to the PDF when it is known (a Pdf part, 0 inline bytes)
    let one = std::fs::metadata(&png_paths(&full)[0]).unwrap().len();
    let b = InlineBudget { max_bytes: one + 200, min_width: W };
    let swapped = build_parts_with(&nb, &plan, &preset(None), &a, &root.join("w2"), &b).unwrap();
    check!(png_paths(&swapped).len() == 1);
    check!(matches!(&swapped[1], Part::Pdf(f) if *f == tiny_pdf()));
    check!(matches!(&swapped[0], Part::Text(t) if t.contains("for context") && t.contains("Image 1 is p.2.") && !t.contains("Image 2")));
    // with no PDF known, the farthest context pages are dropped first
    let mut plan2 = plan.clone();
    plan2.source_pdf = None;
    let two = std::fs::metadata(&png_paths(&full)[1]).unwrap().len() + one;
    let b = InlineBudget { max_bytes: two + 200, min_width: W };
    let dropped = build_parts_with(&nb, &plan2, &preset(None), &a, &root.join("w3"), &b).unwrap();
    let kept = png_paths(&dropped).len();
    check!((2..4).contains(&kept) && !dropped.iter().any(|p| matches!(p, Part::Pdf(_))));
    check!(matches!(&dropped[0], Part::Text(t) if t.contains("Image 1 is p.2.") && t.contains("p.1") && !t.contains("p.4")));
    // a target that cannot fit is an error, not a half request
    let b = InlineBudget { max_bytes: 10, min_width: W };
    check!(build_parts_with(&nb, &plan2, &preset(None), &a, &root.join("w4"), &b).is_err());
    // a page that is gone is an error too
    let mut gone = plan.clone();
    gone.targets[0].index = 99;
    check!(build_parts(&nb, &gone, &preset(None), &a, &root.join("w5")).is_err());
}

fn fingerprint_stable_across_reload() {
    let (nb, _root) = open_fixture("fp");
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut p) == 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(100.3, 200.7), (200.11, 210.9), (300.5, 205.25)], TOOL_FINELINER, 0.28));
    page_add(&mut p, stroke_at(&[(50.0, 400.0), (120.6, 433.3)], TOOL_PENCIL, 0.2));
    let before = ink_fingerprint(&p);
    check!(before != EMPTY_INK_FINGERPRINT);
    check!(store_save_page(&nb, 1, &p) == 0);
    let mut r: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut r) == 0);
    let after_read = ink_fingerprint(&r.unwrap());
    let mut l: Option<Box<Page>> = None;
    check!(store_load_page(&nb, 1, W, H, &mut l) == 0);
    let after_load = ink_fingerprint(&l.unwrap());
    eprintln!("fingerprints: before {before:016x}, read {after_read:016x}, load {after_load:016x}");
    check!(after_read == before);
    check!(after_load == before);
    // reloaded ink saved again hashes the same (a second run must not see new marks)
    let mut r: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut r) == 0);
    let r = r.unwrap();
    check!(store_save_page(&nb, 1, &r) == 0);
    let mut r2: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 1, &mut r2) == 0);
    check!(ink_fingerprint(&r2.unwrap()) == after_read);
}

fn context_text_names_targets_and_lists_answered() {
    let (nb, root) = open_fixture("ctxtext");
    let p1 = nb.page_ids[0];
    let mut a = NotebookAnswers::default();
    let mk = |n: u32, page_id: u32, q: &str| MarkItem { n, page_id, box_k: [10, 10, 20, 20], answer_page_id: 9, quote: q.to_string() };
    a.items.push(mk(1, p1, "need explanation"));
    a.items.push(mk(2, p1, "Ceuta"));
    a.items.push(mk(3, NOTES_PID, "snap elections"));
    a.items.push(mk(4, p1, ""));
    // the page to answer is p.2; p.1 and p.3 are context
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    let parts = build_parts(&nb, &plan, &preset(None), &a, &root.join("w")).unwrap();
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    check!(t.contains("Answer marks only on: p.2. The other images are context only"));
    check!(t.contains("do not answer marks on them"));
    check!(t.contains("Already answered on p.1 (do not answer again): \"need explanation\"; \"Ceuta\"."));
    check!(t.contains("Already answered on p.2 (do not answer again): \"snap elections\"."));
    check!(!t.contains("on p.3 (do not"));
    // a page-output query has no marks to answer: neither the target line nor the list
    let mut page_preset = preset(None);
    page_preset.output = OutputKind::Page;
    let parts = build_parts(&nb, &plan, &page_preset, &a, &root.join("w2")).unwrap();
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    check!(!t.contains("Answer marks only on") && !t.contains("Already answered"));
    // with nothing recorded there is no list, but the targets are still named
    let none = NotebookAnswers::default();
    let parts = build_parts(&nb, &plan, &preset(None), &none, &root.join("w3")).unwrap();
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    check!(t.contains("Answer marks only on: p.2.") && !t.contains("Already answered"));
    // a long quote is cut, and the whole list is capped
    let mut big = NotebookAnswers::default();
    for n in 0..60 {
        big.items.push(mk(n + 1, p1, &format!("{n:02}{}", "x".repeat(200))));
    }
    let parts = build_parts(&nb, &plan, &preset(None), &big, &root.join("w4")).unwrap();
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    let line = t.lines().find(|l| l.starts_with("Already answered on p.1")).unwrap_or("");
    check!(line.contains("\"00xxxx") && !line.contains(&"x".repeat(100)));
    check!(line.chars().count() < 1700 && line.contains("\"01xxx") && !line.contains("\"59xxx"));
}

fn context_pages_are_greyed_too() {
    let (nb, root) = open_fixture("ctxgrey");
    let mut p: Option<Box<Page>> = None;
    check!(store_read_page(&nb, 0, &mut p) == 0);
    let mut p = p.unwrap();
    page_add(&mut p, stroke_at(&[(100.0, 200.0), (200.0, 200.0), (300.0, 200.0)], TOOL_FINELINER, 2.0));
    page_add(&mut p, stroke_at(&[(100.0, 500.0), (200.0, 500.0), (300.0, 500.0)], TOOL_FINELINER, 2.0));
    check!(store_save_page(&nb, 0, &p) == 0);
    let mut a = NotebookAnswers::default();
    // the model's box covers only the left end of the upper line: the stroke still touches it
    a.items.push(MarkItem { n: 1, page_id: nb.page_ids[0], box_k: [150, 230, 190, 270], answer_page_id: 9, quote: String::new() });
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    let parts = build_parts(&nb, &plan, &preset(None), &a, &root.join("w")).unwrap();
    let pngs = png_paths(&parts);
    check!(pngs.len() == 3);
    // image 2 is p.1, a context page
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    check!(t.contains("Image 2 is p.1") && t.contains("(context)"));
    let (px, w, _) = decode(&pngs[1]);
    let (lo_answered, _) = range_in(&px, w, 150, 197, 250, 204);
    check!(lo_answered >= 150 && lo_answered < 230);
    check!(range_in(&px, w, 150, 497, 250, 504).0 < 80);
}

fn todays_date_opens_the_text() {
    // 2026-12-15 12:00:00 UTC, and the edges of a UTC day
    check!(today_utc(1_797_336_000) == "2026-12-15");
    check!(today_utc(1_796_083_199) == "2026-11-30" && today_utc(1_796_083_200) == "2026-12-01");
    check!(today_utc(0) == "1970-01-01");
    // the clock-reading entry point says today's date too, in the same shape
    let (nb, root) = open_fixture("date");
    let a = NotebookAnswers::default();
    let plan = plan_ask(&nb, 1, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), &a);
    let parts = build_parts(&nb, &plan, &preset(None), &a, &root.join("work")).unwrap();
    let Part::Text(t) = &parts[0] else { panic!("first part is text") };
    let line = t.lines().next().unwrap_or("");
    let digits = line.strip_prefix("Today's date is ").and_then(|r| r.strip_suffix('.')).unwrap_or("");
    check!(digits.len() == 10 && digits.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() }));
}

fn digest_level_reads_like_nearby() {
    let (nb, _root) = open_fixture("digest-level");
    let a = NotebookAnswers::default();
    let s = AiSettings::default();
    for at in [0, 1, 3] {
        let near = plan_ask(&nb, at, &preset(None), PagesSel::ThisPage, ContextLevel::Nearby, &s, &a);
        let dig = plan_ask(&nb, at, &preset(None), PagesSel::ThisPage, ContextLevel::Digest, &s, &a);
        check!(dig.targets == near.targets && dig.context_pages == near.context_pages);
        check!(dig.whole_book.is_none() && !dig.want_whole_book && dig.est_images == near.est_images);
        check_near!(dig.est_cost, near.est_cost, 1e-12);
    }
    // the radius is the settings' own
    let wide = AiSettings { nearby_radius: 2, ..AiSettings::default() };
    let dig = plan_ask(&nb, 3, &preset(None), PagesSel::ThisPage, ContextLevel::Digest, &wide, &a);
    check!(dig.context_pages.iter().map(|r| r.index).collect::<Vec<_>>() == vec![1, 2]);
    // a book is a notebook with digest_min_pages document pages (the fixture has three)
    check!(ask_options(&nb, 0, &a, 3).digest && ask_options(&nb, 0, &a, 2).digest);
    check!(!ask_options(&nb, 0, &a, 4).digest && !ask_options(&nb, 0, &a, 60).digest);
}

#[test]
fn test_ask_context() {
    run!(section_from_names);
    run!(nearby_includes_notes_page);
    run!(digest_level_reads_like_nearby);
    run!(section_pages_and_context);
    run!(new_marks_targets);
    run!(new_marks_plan_is_stat_only);
    run!(stat_changed_same_ink_dropped_in_child);
    run!(empty_page_file_skipped);
    run!(whole_book_needs_known_pdf);
    run!(find_pdf_by_hash);
    run!(resolve_finds_hash_for_whole_book);
    run!(source_pdf_search_is_lazy_and_remembered);
    run!(epub_text_layer_is_the_whole_book);
    run!(parts_grey_answered);
    run!(context_text_names_targets_and_lists_answered);
    run!(context_pages_are_greyed_too);
    run!(estimate_matches_formula);
    run!(inline_limit_steps);
    run!(fingerprint_stable_across_reload);
    run!(todays_date_opens_the_text);
    done();
}

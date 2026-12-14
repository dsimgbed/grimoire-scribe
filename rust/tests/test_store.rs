// test_store.c: store + export.
//
// Not ported as the C has it: buffer_failure_stays_failed starts from a Buf whose len is
// SIZE_MAX - 1 to make an append overflow. The Rust Buf holds a Vec, which has no such length to
// set, so the overflow itself cannot be staged; what stays is what the test is about, a failed
// buffer staying failed until buf_free, and a good one after it.
// Index loops are written as the C test writes them.
#![allow(clippy::needless_range_loop, clippy::manual_range_contains)]
mod testlib;
use grimoire::prelude::*;
use std::sync::OnceLock;
use testlib::*;

static ROOT: OnceLock<String> = OnceLock::new();
fn root() -> &'static str {
    ROOT.get().map_or("", |s| s.as_str())
}

fn exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}
fn unlink(path: &str) -> bool {
    std::fs::remove_file(path).is_ok()
}
fn mkdir(path: &str) -> bool {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o755).create(path).is_ok()
}
fn system(cmd: &str) -> i32 {
    std::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .status()
        .ok()
        .and_then(|s| s.code())
        .unwrap_or(-1)
}
/// strtoul(s, NULL, 10) for the digits that start s
fn strtoul(s: &[u8]) -> usize {
    let mut n = 0usize;
    for &c in s {
        if !c.is_ascii_digit() {
            break;
        }
        n = n * 10 + (c - b'0') as usize;
    }
    n
}
fn find(hay: &[u8], needle: &str) -> Option<usize> {
    hay.windows(needle.len())
        .position(|w| w == needle.as_bytes())
}

fn count_pdf_pages(done: i32, total: i32, count: &mut i32) {
    check!(done == *count && done <= total);
    *count += 1;
}

fn buffer_failure_stays_failed() {
    let mut b = Buf {
        err: true,
        ..Default::default()
    };
    check!(buf_append(&mut b, b"xx") == -1 && b.err);
    check!(b.data.is_empty());
    b.data.clear();
    check!(buf_append(&mut b, b"x") == -1 && b.data.is_empty());
    buf_free(&mut b);
    check!(buf_append(&mut b, b"abc") == 0 && b.data.len() == 3 && !b.err);
    buf_free(&mut b);
}

fn squiggle(t: ToolKind, y: f32) -> Box<Stroke> {
    let mut p = ToolParams::default();
    tool_params_default(t, &mut p);
    let mut s = stroke_new(t, &p, 99);
    for i in 0..50 {
        let f = i as f32;
        let q = PenSample {
            x: fmla(f, 20.0, 300.0),
            y: fmla(30.0, (f * 0.4).sin(), y),
            pressure: 0.2 + f / 70.0,
            tilt_x: 10.0,
            tilt_y: -5.0,
            t_ms: i as u32 * 4,
        };
        stroke_append(&mut s, &q, 300.0);
    }
    s
}

// A page added after a page of 1.1's document role (an imported page image, 0x51......) gets the
// notebook's paper, as 1.1 does: the + button and the page left when every page is deleted pass the
// page they follow, and 1.1 would draw the other page's picture on the new one. A template (role 0)
// and any other newer paper are kept, as are the known kinds.
fn new_page_after_a_document_page() {
    let mut nb = NotebookInfo::default();
    check!(store_create("Annotated", "", PAPER_NARROW, &mut nb) == 0);
    let doc = PaperKind(0x51000123);
    let tpl = PaperKind(0x50000123);
    check!(paper_is_document(doc) && !paper_is_document(tpl));
    check!(!paper_is_document(PaperKind(0x55000123)) && !paper_is_document(PaperKind(0x53000123)));
    check!(!paper_is_document(PAPER_GRID) && !paper_is_document(music_default()));
    check!(store_new_page_paper(&nb, doc) == PAPER_NARROW);
    check!(
        store_new_page_paper(&nb, tpl) == tpl
            && store_new_page_paper(&nb, PAPER_GRID) == PAPER_GRID
    );
    check!(store_new_page_paper(&nb, PaperKind(0x55000123)) == PaperKind(0x55000123));
    check!(store_add_page(&mut nb, 1, doc) == 0 && store_add_page(&mut nb, 2, tpl) == 0);
    let mut p = None;
    check!(
        store_load_page(&nb, 1, 1860, 2480, &mut p) == 0
            && p.as_ref().is_some_and(|p| p.paper == PAPER_NARROW)
    );
    drop(p.take());
    check!(
        store_load_page(&nb, 2, 1860, 2480, &mut p) == 0
            && p.as_ref().is_some_and(|p| p.paper == tpl)
    );
    drop(p.take());
    let mut odd = nb.clone();
    odd.paper = doc; // a notebook whose own paper is a document page's: Blank, never the picture
    check!(store_new_page_paper(&odd, doc) == PAPER_BLANK);
}

fn notebooks() {
    let mut nb = NotebookInfo::default();
    let mut back = NotebookInfo::default();
    check!(store_create("Lecture notes", "", PAPER_NARROW, &mut nb) == 0);
    check!(store_load_info(nb.id.as_str(), &mut back) == 0);
    check!(back.name == "Lecture notes" && back.paper == PAPER_NARROW && back.npages() == 1);
    check!(store_add_page(&mut nb, 1, PAPER_MUSIC) == 0);
    check!(store_add_page(&mut nb, 0, PAPER_WIDE) == 0);
    check!(nb.npages() == 3 && nb.page_ids[0] == 3 && nb.page_ids[1] == 1 && nb.page_ids[2] == 2);
    let mut p = None;
    check!(
        store_load_page(&nb, 2, 1860, 2480, &mut p) == 0
            && p.as_ref().is_some_and(|p| p.paper == PAPER_MUSIC)
    );
    let mut p = p.unwrap();
    page_add(&mut p, squiggle(TOOL_PENCIL, 500.0));
    page_add(&mut p, squiggle(TOOL_BALLPOINT, 900.0));
    check!(store_save_page(&nb, 2, &p) == 0);
    let mut q = None;
    check!(store_load_page(&nb, 2, 1860, 2480, &mut q) == 0);
    let qp = q.unwrap();
    check!(
        qp.strokes.len() == 2
            && qp.strokes[1].pts.len() == 50
            && qp.strokes[1].tool == TOOL_BALLPOINT
    );
    check_near!(qp.strokes[0].pts[10].x, p.strokes[0].pts[10].x, 1e-4);
    check_near!(
        qp.strokes[0].pts[10].pressure,
        p.strokes[0].pts[10].pressure,
        1e-4
    );
    check_near!(qp.strokes[0].pts[10].tilt_y, -5.0f32, 0.01);
    drop(qp);
    // Scaled load
    let mut q = None;
    check!(store_load_page(&nb, 2, 930, 1240, &mut q) == 0);
    let qp = q.unwrap();
    check!(qp.w == 930 && (qp.strokes[0].pts[10].x - p.strokes[0].pts[10].x * 0.5).abs() < 1e-3);
    drop(qp);
    drop(p);
    check!(store_delete_page(&mut nb, 0) == 0 && nb.npages() == 2);
    check!(store_rename(nb.id.as_str(), "Physics") == 0);
    check!(store_set_folder(nb.id.as_str(), "School") == 0);
    let mut nb2 = NotebookInfo::default();
    check!(store_create("Songs", "", PAPER_MUSIC, &mut nb2) == 0);
    store_add_folder("Empty folder");
    let mut folders: Vec<String> = Vec::new();
    check!(store_list_folders(&mut folders) == 0);
    check!(folders.len() == 2 && folders[0] == "Empty folder" && folders[1] == "School");
    let mut list = Vec::new();
    check!(store_list(&mut list) == 0 && list.len() == 2);
    // Export everything
    let mut b = Buf::default();
    let id = nb.id.as_str().to_string();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(export_notebook_pdf(&nb, 300.0, &mut b) == 0);
    check!(b.data.len() > 1000 && b.data.starts_with(b"%PDF-1.4"));
    let mut with_progress = Buf::default();
    let mut completed = 0;
    check!(
        export_notebook_pdf_progress(
            &nb,
            300.0,
            &mut with_progress,
            Some(&mut |done, total| count_pdf_pages(done, total, &mut completed))
        ) == 0
    );
    check!(completed == nb.npages() + 1);
    check!(with_progress.data == b.data);
    buf_free(&mut with_progress);
    // xref offsets must point at "N 0 obj"
    let x = find(&b.data[b.data.len() - 200..], "startxref").map(|i| b.data.len() - 200 + i);
    check!(x.is_some());
    if let Some(x) = x {
        let xo = strtoul(&b.data[x + 10..]);
        check!(b.data[xo..].starts_with(b"xref"));
        let mut row = xo;
        for _ in 0..3 {
            // past "xref", past "0 N", past the free entry
            row += b.data[row..].iter().position(|&c| c == b'\n').unwrap_or(0) + 1;
        }
        let o1 = strtoul(&b.data[row..]);
        check!(b.data[o1..].starts_with(b"1 0 obj"));
    }
    let out = format!("{}/../out", tl_tmp());
    check!(mkdir_p(&out) == 0); // (other tests make it too; this one must not depend on running after them)
    let path = format!("{out}/sample.pdf");
    write_file_atomic(&path, &b.data);
    buf_free(&mut b);
    check!(export_page_png(&nb, 1, 300.0, &mut b) == 0 && &b.data[1..4] == b"PNG");
    buf_free(&mut b);
    check!(export_folder_zip("", 300.0, &mut b) == 0);
    let path = format!("{out}/all.zip");
    write_file_atomic(&path, &b.data);
    buf_free(&mut b);
    let cmd = format!("unzip -tq '{path}' >/dev/null");
    check!(system(&cmd) == 0);
    {
        let mut z = zip_begin(&mut b);
        check!(export_notebook_zip(&nb, 300.0, &mut z, "") == 0);
        zip_end(&mut z);
    }
    let path = format!("{out}/notebook.zip");
    write_file_atomic(&path, &b.data);
    buf_free(&mut b);
    let cmd = format!(
        "unzip -tq '{path}' >/dev/null && unzip -l '{path}' | grep -q 'Physics/page-002.png'"
    );
    check!(system(&cmd) == 0);
    let docs = format!("{}/PDFs", root());
    check!(export_mirror_pdf(&nb, 300.0, &docs) == 0);
    let path = format!("{docs}/School/Physics.pdf");
    check!(exists(&path));
    // The same export through the background queue: the UI never waits for it.
    unlink(&path);
    bg_mirror_pdf(nb.id.as_str(), 300.0, &docs, true);
    bg_mirror_pdf(nb.id.as_str(), 300.0, &docs, false); // queued behind the running one (it may be stale)
    bg_mirror_pdf(nb.id.as_str(), 300.0, &docs, false); // a duplicate of a queued job merges into it
                                                        // Two exports by children built with the sanitizers and niced: on a loaded machine (several
                                                        // gates at once) that takes far longer than on an idle one, so wait for them by the clock.
    let mut got = 0;
    let until = now_ms().wrapping_add(60000);
    while (bg_busy() || got == 0) && (now_ms().wrapping_sub(until) as i32) < 0 {
        let r = bg_poll();
        if r != 0 {
            got = r;
        }
        sleep_ms(10);
    }
    check!(got == 1 && !bg_busy());
    check!(exists(&path));
    check!(store_delete(nb2.id.as_str()) == 0);
    check!(store_list(&mut list) == 0 && list.len() == 1);
}

fn copy_pages_keeps_bytes_and_order() {
    let mut nb = NotebookInfo::default();
    let mut back = NotebookInfo::default();
    check!(store_create("Copies", "", PAPER_NARROW, &mut nb) == 0);
    let mut p = None;
    check!(store_load_page(&nb, 0, 1860, 2480, &mut p) == 0);
    let mut pg = p.unwrap();
    pg.paper = PaperKind(0x51000123);
    page_add(&mut pg, squiggle(TOOL_PENCIL, 500.0));
    check!(store_save_page(&nb, 0, &pg) == 0);
    drop(pg);
    let mut dir = String::new();
    check!(store_notebook_dir(nb.id.as_str(), &mut dir, 700) == 0);
    let source = format!("{dir}/p1.qpg");
    let before = read_file(&source);
    check!(before.is_some());
    check!(store_duplicate_page(&mut nb, 0, 1) == 0);
    check!(nb.npages() == 2 && nb.page_ids[0] == 1 && nb.page_ids[1] == 2);
    let dest = format!("{dir}/p2.qpg");
    let after = read_file(&dest);
    check!(before.is_some() && after.is_some() && before == after);
    let mut p = None;
    check!(store_load_page(&nb, 1, 1860, 2480, &mut p) == 0);
    check!(p
        .as_ref()
        .is_some_and(|p| p.strokes.len() == 1 && p.paper == PaperKind(0x51000123)));
    drop(p);
    check!(
        store_load_info(nb.id.as_str(), &mut back) == 0
            && back.npages() == 2
            && back.page_ids[1] == 2
    );

    // A page from a future header version is read-only here. Copy retains its original bytes.
    let mut before = before.unwrap_or_default();
    let n = before.len();
    check!(n > 6);
    if n > 6 {
        before[4] = 3;
        before[5] = 0;
        check!(write_file_atomic(&source, &before) == 0);
        check!(store_duplicate_page(&mut nb, 0, 1) == 0);
        let dest = format!("{dir}/p3.qpg");
        let after = read_file(&dest);
        check!(after.as_ref().is_some_and(|a| a == &before));
        let mut p = None;
        check!(
            store_load_page(&nb, 1, 1860, 2480, &mut p) == 0
                && p.as_ref().is_some_and(|p| p.readonly)
        );
    }
    check!(nb.npages() == 3 && nb.page_ids[0] == 1 && nb.page_ids[1] == 3 && nb.page_ids[2] == 2);

    // Only a genuinely missing file is a blank page. It copies the notebook's paper.
    check!(unlink(&source));
    let end = nb.npages();
    check!(store_duplicate_page(&mut nb, 0, end) == 0);
    let mut p = None;
    check!(store_load_page(&nb, nb.npages() - 1, 1860, 2480, &mut p) == 0);
    check!(p
        .as_ref()
        .is_some_and(|p| p.strokes.is_empty() && p.paper == PAPER_NARROW));
}

fn copy_and_insert_fail_without_changing_the_page_list() {
    let mut nb = NotebookInfo::default();
    let mut back = NotebookInfo::default();
    check!(store_create("Copy errors", "", PAPER_MEDIUM, &mut nb) == 0);
    let mut dir = String::new();
    check!(store_notebook_dir(nb.id.as_str(), &mut dir, 700) == 0);
    let source = format!("{dir}/p1.qpg");
    let info = format!("{dir}/notebook.ini");
    let blocked = format!("{info}.tmp");
    let dest = format!("{dir}/p2.qpg");
    let original = read_file(&source);
    check!(original.is_some());
    check!(write_file_atomic(&source, b"not a page") == 0);
    check!(store_duplicate_page(&mut nb, 0, 1) != 0);
    check!(nb.npages() == 1 && nb.next_page_id == 2 && !exists(&dest));
    let data = read_file(&source);
    check!(data.as_deref() == Some(&b"not a page"[..]));
    check!(unlink(&source) && mkdir(&source));
    check!(store_duplicate_page(&mut nb, 0, 1) != 0);
    check!(nb.npages() == 1 && nb.next_page_id == 2);
    check!(std::fs::remove_dir(&source).is_ok());
    check!(original
        .as_ref()
        .is_some_and(|o| write_file_atomic(&source, o) == 0));

    // Writing the page succeeds, but saving notebook.ini fails. The new file is removed,
    // the old notebook.ini stays intact and the in-memory list is safe to save again.
    let old_info = read_file(&info);
    check!(old_info.is_some() && mkdir(&blocked));
    let next = nb.next_page_id;
    let modified = nb.modified;
    check!(store_duplicate_page(&mut nb, 0, 1) != 0);
    check!(
        nb.npages() == 1
            && nb.page_ids[0] == 1
            && nb.next_page_id == next
            && nb.modified == modified
    );
    check!(!exists(&dest));
    check!(store_add_page(&mut nb, 1, PAPER_GRID) != 0);
    check!(
        nb.npages() == 1
            && nb.page_ids[0] == 1
            && nb.next_page_id == next
            && nb.modified == modified
    );
    check!(!exists(&dest));
    let data = read_file(&info);
    check!(old_info.is_some() && data.is_some() && old_info == data);
    check!(std::fs::remove_dir(&blocked).is_ok() && store_save_info(&mut nb) == 0);
    check!(
        store_load_info(nb.id.as_str(), &mut back) == 0
            && back.npages() == 1
            && back.page_ids[0] == 1
    );
    check!(store_duplicate_page(&mut nb, 0, 1) == 0 && nb.page_ids[1] == next);
}

// rand() and srand(1) are the C library's, so the fuzz is the C test's
fn srand(seed: u32) {
    // SAFETY: srand only sets the C library's generator state.
    unsafe { libc::srand(seed) }
}
fn rand() -> usize {
    // SAFETY: rand has no preconditions.
    unsafe { libc::rand() as usize }
}

fn fuzz_deserialize() {
    let mut p = page_new(1860, 2480, PAPER_MEDIUM);
    for i in 0..5 {
        page_add(&mut p, squiggle(ToolKind(i % 3), 200.0 + i as f32 * 100.0));
    }
    let mut d = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    let len = d.len();
    drop(p);
    let mut q = None;
    // Every truncation must fail cleanly (except the full length).
    let mut l = 0;
    while l < len {
        check!(
            page_deserialize(&d[..l], &mut q) != 0 || {
                drop(q.take());
                true
            }
        );
        l += 7;
    }
    srand(1);
    let mut m = vec![0u8; len];
    for it in 0..3000 {
        m.copy_from_slice(&d);
        for _ in 0..1 + it % 8 {
            let at = rand() % len;
            m[at] = rand() as u8;
        }
        if page_deserialize(&m, &mut q) == 0 {
            drop(q.take());
        }
    }
    for _ in 0..500 {
        for k in 0..len {
            m[k] = rand() as u8;
        }
        m[..6].copy_from_slice(b"QPG1\x01\x00");
        if page_deserialize(&m, &mut q) == 0 {
            drop(q.take());
        }
    }
}

fn custom_music_paper_roundtrip() {
    let m = MusicLayout {
        systems: 3,
        n: 5,
        part: [
            PART_TREBLE,
            PART_BASS,
            PART_TAB6,
            PART_LYRICS,
            PART_TAB4,
            PART_NONE,
        ],
    };
    let k = music_encode(&m);
    let mut r = MusicLayout::default();
    check!(paper_is_custom(k) && music_decode(k, &mut r));
    check!(r.systems == 3 && r.n == 5 && r.part[1] == PART_BASS && r.part[4] == PART_TAB4);
    check!(paper_sanitize(k.0, PAPER_BLANK) == k);
    check!(paper_sanitize(PAPER_CUSTOM_FLAG, PAPER_BLANK) == PAPER_BLANK); // no parts
    check!(paper_sanitize(PAPER_CUSTOM_FLAG | 1 << 24 | 15, PAPER_BLANK) == PAPER_BLANK); // bad part
    check!(paper_sanitize(999, PAPER_MEDIUM) == PAPER_MEDIUM);
    check!(
        music_max_systems(&m, 2480, 300.0) >= 2
            && music_max_systems(&m, 2480, 300.0) <= MUSIC_MAX_SYSTEMS
    );
    let mut p = page_new(1860, 2480, k);
    page_add(&mut p, squiggle(ToolKind(0), 300.0));
    let mut d = Vec::new();
    check!(page_serialize(&p, &mut d) == 0);
    check!(d[4] == 2); // version 2 only for custom paper
    let mut q = None;
    check!(
        page_deserialize(&d, &mut q) == 0
            && q.as_ref()
                .is_some_and(|q| q.paper == k && q.strokes.len() == 1)
    );
    let mut l = 0;
    while l < d.len() {
        let mut t = None;
        check!(
            page_deserialize(&d[..l], &mut t) != 0 || {
                drop(t.take());
                true
            }
        );
        l += 5;
    }
    drop(q);
    drop(p);
    let p = page_new(1860, 2480, PAPER_BASS5);
    check!(page_serialize(&p, &mut d) == 0 && d[4] == 1); // fixed papers stay version 1
}

fn settings_roundtrip() {
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    s.tools[TOOL_BALLPOINT.0 as usize].pressure_gamma = 2.5;
    s.tools[TOOL_PENCIL.0 as usize].tilt_size = 99.0; // out of range, must clamp on load
    s.panel_x = 123;
    s.panel_collapsed = true;
    s.pen_calib = InputCalib {
        valid: true,
        swap_xy: true,
        ax: -1860.0,
        bx: 1860.0,
        ay: 2480.0,
        by: 0.0,
    };
    check!(settings_save(&s) == 0);
    settings_load(&mut t);
    check_near!(
        t.tools[TOOL_BALLPOINT.0 as usize].pressure_gamma,
        2.5f32,
        1e-3
    );
    check_near!(t.tools[TOOL_PENCIL.0 as usize].tilt_size, 4.0f32, 1e-3);
    check!(t.panel_x == 123 && t.panel_collapsed && t.pen_calib.valid && t.pen_calib.swap_xy);
    check_near!(t.pen_calib.ax, -1860.0f32, 1e-2);
}

fn recent_apps_roundtrip() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    check!(settings_app_order(&s) == [0, 1, 2, 3]);
    check!(!settings_app_used(&mut s, 0));
    check!(!settings_app_used(&mut s, -1));
    check!(settings_app_used(&mut s, 2) && settings_app_order(&s) == [2, 0, 1, 3]);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "recent_apps=settings,files,share,store"));
    check!(settings_load(&mut t) == 0 && t.recent_apps.as_str() == "settings,files,share,store");
    check!(settings_app_used(&mut t, 1) && settings_app_order(&t) == [1, 2, 0, 3]);
    check!(settings_save(&t) == 0 && has_pins_line(&path, "recent_apps=share,settings,files,store"));
    // A repeated or unknown name is dropped, and apps the line leaves out follow in default order.
    check!(write_file_atomic(&path, b"recent_apps=share,share,files,calendar\n") == 0);
    check!(settings_load(&mut t) == 0 && t.recent_apps.as_str() == "share,files,settings,store");
    check!(settings_save(&t) == 0 && has_pins_line(&path, "recent_apps=share,files,settings,store"));
    check!(write_file_atomic(&path, b"recent_apps=\n") == 0);
    check!(settings_load(&mut t) == 0 && settings_app_order(&t) == [0, 1, 2, 3]);
    unlink(&path);
}

fn installed_package_recents() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    check!(settings_package_app_used(&mut s, "com.example.todo"));
    check!(settings_package_order(&s) == ["com.example.todo".to_string()]);
    check!(settings_app_order(&s) == [0, 1, 2, 3]);
    check!(matches!(settings_recent_apps(&s).first(), Some(RecentApp::Package(id)) if id == "com.example.todo"));
    check!(settings_save(&s) == 0);
    check!(has_pins_line(&path, "recent_apps=pkg:com.example.todo,files,share,settings,store"));
    check!(settings_load(&mut t) == 0);
    check!(t.recent_apps.as_str() == "pkg:com.example.todo,files,share,settings,store");
    check!(settings_app_used(&mut t, 2));
    check!(matches!(settings_recent_apps(&t).first(), Some(RecentApp::Core(2))));
    check!(settings_package_order(&t) == ["com.example.todo".to_string()]);
    check!(settings_package_app_used(&mut t, "com.example.todo"));
    check!(matches!(settings_recent_apps(&t).first(), Some(RecentApp::Package(id)) if id == "com.example.todo"));
    // A removed package's token stays harmless: the launcher drops it; an old unknown word is
    // still not a package and is dropped when the file is read.
    check!(write_file_atomic(&path, b"recent_apps=pkg:gone.app,calendar,share\n") == 0);
    check!(settings_load(&mut t) == 0);
    check!(t.recent_apps.as_str() == "pkg:gone.app,share,files,settings,store");
    unlink(&path);
}

fn settings_upgrade_keeps_tweaks() {
    // An old settings file (no settings_version): pencil size still the old default,
    // tilt widening tuned by hand.
    let path = format!("{}/settings.ini", store_root());
    let old = "current_tool=0\npencil.size_min_mm=0.30\npencil.size_max_mm=0.85\npencil.tilt_size=3.10\nmech.grain=0.35\n";
    write_file_atomic(&path, old.as_bytes());
    let mut s = Settings::default();
    settings_load(&mut s);
    let (pencil, mech) = (TOOL_PENCIL.0 as usize, TOOL_MECH_PENCIL.0 as usize);
    check_near!(s.tools[pencil].size_min_mm, 0.13f32, 1e-3);
    check_near!(s.tools[pencil].size_max_mm, 0.35f32, 1e-3);
    check_near!(s.tools[pencil].tilt_size, 3.10f32, 1e-3); // the owner's own value stays
    check_near!(s.tools[mech].grain, 0.50f32, 1e-3);
    check!(s.version == SETTINGS_VERSION);
    // Saved again, an upgraded file never migrates twice.
    s.tools[pencil].size_max_mm = 0.85; // now a deliberate choice
    settings_save(&s);
    let mut t = Settings::default();
    settings_load(&mut t);
    check_near!(t.tools[pencil].size_max_mm, 0.85f32, 1e-3);
}

fn settings_upgrade_ballpoint_smoothing() {
    // A version-2 file: the ballpoint's smoothing still at its old default moves to the new one.
    // A pencil smoothing equal to a version-1 default stays: version 2's upgrades ran already.
    let path = format!("{}/settings.ini", store_root());
    let v2 = "settings_version=2\nballpoint.smoothing=1.0000\npencil.smoothing=0.2500\nfineliner.smoothing=1.0000\n";
    write_file_atomic(&path, v2.as_bytes());
    let mut s = Settings::default();
    settings_load(&mut s);
    let (ball, pencil, fine) = (
        TOOL_BALLPOINT.0 as usize,
        TOOL_PENCIL.0 as usize,
        TOOL_FINELINER.0 as usize,
    );
    check_near!(s.tools[ball].smoothing, 0.50f32, 1e-3);
    check_near!(s.tools[pencil].smoothing, 0.25f32, 1e-3);
    check_near!(s.tools[fine].smoothing, 1.00f32, 1e-3); // its default did not change
    check!(s.version == SETTINGS_VERSION);
    // Tuned by hand: stays.
    let tuned = "settings_version=2\nballpoint.smoothing=0.8000\n";
    write_file_atomic(&path, tuned.as_bytes());
    let mut t = Settings::default();
    settings_load(&mut t);
    check_near!(t.tools[ball].smoothing, 0.80f32, 1e-3);
    // A version-1 file gets every change.
    let v1 = "settings_version=1\nballpoint.smoothing=1.0000\npencil.smoothing=0.2500\n";
    write_file_atomic(&path, v1.as_bytes());
    let mut u = Settings::default();
    settings_load(&mut u);
    check_near!(u.tools[ball].smoothing, 0.50f32, 1e-3);
    check_near!(u.tools[pencil].smoothing, 0.00f32, 1e-3);
}

// Version 4 (quick sizes): a tool's widths move to the new default only when BOTH still equal the old default
// pair; a pair changed in either field stays exactly as it is.
fn settings_upgrade_quick_size_pairs() {
    let path = format!("{}/settings.ini", store_root());
    let ini = "settings_version=3\n\
        pencil.size_min_mm=0.12\npencil.size_max_mm=0.32\n\
        charcoal.size_min_mm=0.30\ncharcoal.size_max_mm=0.60\n\
        ballpoint.size_min_mm=0.25\nballpoint.size_max_mm=0.48\n\
        fineliner.size_min_mm=0.28\nfineliner.size_max_mm=0.28\n\
        calligraphy.size_min_mm=1.75\ncalligraphy.size_max_mm=1.75\n\
        highlighter.size_min_mm=5.0\nhighlighter.size_max_mm=5.0\n\
        eraser.size_min_mm=2.5\neraser.size_max_mm=7.0\n";
    write_file_atomic(&path, ini.as_bytes());
    let mut s = Settings::default();
    settings_load(&mut s);
    let w = |t: ToolKind| (s.tools[t.0 as usize].size_min_mm, s.tools[t.0 as usize].size_max_mm);
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    check!(near(w(TOOL_PENCIL), (0.13, 0.35)));
    check!(near(w(TOOL_FINELINER), (0.25, 0.25)));
    check!(near(w(TOOL_CALLIGRAPHY), (2.0, 2.0)));
    check!(near(w(TOOL_HIGHLIGHTER), (5.6, 5.6)));
    check!(near(w(TOOL_ERASER), (2.86, 8.0)));
    // only the max changed (charcoal), only the min changed (ballpoint): left alone
    check!(near(w(TOOL_CHARCOAL), (0.30, 0.60)));
    check!(near(w(TOOL_BALLPOINT), (0.25, 0.48)));
    check!(s.version == SETTINGS_VERSION);
    // a version-4 file is not moved again
    let again = "settings_version=4\npencil.size_min_mm=0.12\npencil.size_max_mm=0.32\n";
    write_file_atomic(&path, again.as_bytes());
    let mut t = Settings::default();
    settings_load(&mut t);
    check_near!(t.tools[TOOL_PENCIL.0 as usize].size_max_mm, 0.32f32, 1e-3);
}

fn pen_defaults_from_device() {
    // Pen-only snapshot chosen on the Kindle, independent of the compiled defaults.
    let path = format!("{}/settings.ini", store_root());
    let snapshot = read_file(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/pen-defaults.ini"
    ));
    check!(snapshot.is_some());
    let Some(snapshot) = snapshot else { return };
    check!(write_file_atomic(&path, &snapshot) == 0);
    let mut chosen = Settings::default();
    let mut fresh = Settings::default();
    let mut saved = Settings::default();
    check!(settings_load(&mut chosen) == 0);
    settings_default(&mut fresh);
    check!(fresh.eraser_mode == 0); // whole strokes remain the fresh-install default
    let pi = tool_param_table();
    for t in 0..TOOL_COUNT {
        let mut reset = ToolParams::default();
        tool_params_default(ToolKind(t as i32), &mut reset); // the Pen feel reset action uses this function too
        for i in 0..pi.len() {
            let want = *tool_param_ptr(&mut chosen.tools[t], &pi[i]);
            check_near!(*tool_param_ptr(&mut fresh.tools[t], &pi[i]), want, 1e-6);
            check_near!(*tool_param_ptr(&mut reset, &pi[i]), want, 1e-6);
        }
        // A saved profile (the current version) is not migrated to these defaults.
        chosen.tools[t].size_min_mm = 0.26;
        chosen.tools[t].size_max_mm = 0.36;
        chosen.tools[t].smoothing = 0.15;
    }
    check!(settings_save(&chosen) == 0 && settings_load(&mut saved) == 0);
    for t in 0..TOOL_COUNT {
        for i in 0..pi.len() {
            check_near!(
                *tool_param_ptr(&mut saved.tools[t], &pi[i]),
                *tool_param_ptr(&mut chosen.tools[t], &pi[i]),
                1e-6
            );
        }
    }
}

// settings.ini's panel_tools: the pens pinned to the editor's panel, in pin order. A line written
// by hand or by a newer version keeps the drawing tools this version has, each once, the eraser
// left out, at most PANEL_PINS_MAX; it is written back as it was until the pins change.
fn has_pins_line(path: &str, line: &str) -> bool {
    let t = read_file(path);
    let want = format!("\n{line}\n");
    t.is_some_and(|t| find(&t, &want).is_some())
}

fn panel_tools() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    check!(s.npins == 0 && !settings_pinned(&s, TOOL_PENCIL));
    check!(
        settings_toggle_pin(&mut s, TOOL_HIGHLIGHTER)
            && settings_toggle_pin(&mut s, TOOL_INK_PEN)
    );
    check!(
        !settings_toggle_pin(&mut s, TOOL_ERASER)
            && !settings_toggle_pin(&mut s, ToolKind(TOOL_COUNT as i32))
    );
    check!(
        s.npins == 2 && settings_pinned(&s, TOOL_INK_PEN) && !settings_pinned(&s, TOOL_ERASER)
    );
    check!(settings_save(&s) == 0 && has_pins_line(&path, "panel_tools=highlighter,inkpen"));
    check!(
        settings_load(&mut t) == 0
            && t.npins == 2
            && t.pins[0] == TOOL_HIGHLIGHTER
            && t.pins[1] == TOOL_INK_PEN
    );
    // None pinned: an empty line.
    settings_default(&mut s);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "panel_tools="));
    check!(settings_load(&mut t) == 0 && t.npins == 0);
    // Unknown names, the eraser and repeats are left out; the first three left are the pins.
    let mixed = "panel_tools=eraser,nope,highlighter,highlighter,pencil,mech,ballpoint,marker\n";
    check!(write_file_atomic(&path, mixed.as_bytes()) == 0);
    check!(settings_load(&mut t) == 0 && t.npins == 3);
    check!(
        t.pins[0] == TOOL_HIGHLIGHTER
            && t.pins[1] == TOOL_PENCIL
            && t.pins[2] == TOOL_MECH_PENCIL

    );
    for i in 0..t.npins as usize {
        for k in 0..i {
            check!(t.pins[i] != t.pins[k] && t.pins[i] != TOOL_ERASER);
        }
    }
    let mut text = String::new();
    settings_pins_text(&t, &mut text, 128);
    check!(text == "highlighter,pencil,mech");
    // Full: a fourth is refused, the pins stay as they were.
    check!(
        !settings_toggle_pin(&mut t, TOOL_MARKER)
            && t.npins == 3
            && !settings_pinned(&t, TOOL_MARKER)
    );
    // Saved unchanged, the line goes back as it was (a newer version's pen is still in it).
    check!(
        settings_save(&t) == 0
            && has_pins_line(
                &path,
                "panel_tools=eraser,nope,highlighter,highlighter,pencil,mech,ballpoint,marker"
            )
    );
    // Changed, the pins are written as they are: unpinning one keeps the others' order.
    check!(settings_toggle_pin(&mut t, TOOL_PENCIL) && t.npins == 2);
    check!(
        settings_save(&t) == 0 && has_pins_line(&path, "panel_tools=highlighter,mech")
    );
    check!(settings_toggle_pin(&mut t, TOOL_CALLIGRAPHY) && t.pins[2] == TOOL_CALLIGRAPHY);
    check!(
        settings_save(&t) == 0
            && has_pins_line(&path, "panel_tools=highlighter,mech,calligraphy")
    );
    check!(settings_load(&mut s) == 0 && s.npins == 3 && s.pins[2] == TOOL_CALLIGRAPHY);
    // Written by hand with spaces, and with nothing between commas.
    let spaced = "panel_tools= spray ,, marker,\n";
    check!(write_file_atomic(&path, spaced.as_bytes()) == 0);
    check!(
        settings_load(&mut t) == 0
            && t.npins == 2
            && t.pins[0] == TOOL_SPRAY
            && t.pins[1] == TOOL_MARKER
    );
    unlink(&path);
}

// Saved pens (2.4, #397): the pen in use saved under a name; picked, it is written into its tool's own pen feel
// and white ink, and it shows as the pen in use while those still match; renamed, deleted (unpinned with it), and
// pinned in the panel's places the pinned tools leave. settings.ini keeps each as saved_pen.<n>.* lines and the pins
// as panel_saved_pens, read back the same.
fn saved_pens() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    settings_default(&mut s);
    // The eraser in use is no pen to save.
    s.current_tool = TOOL_ERASER;
    check!(settings_saved_add(&mut s, "Nope").is_none() && settings_saved_count(&s) == 0);
    // A tuned pencil, then a white marker.
    s.current_tool = TOOL_PENCIL;
    s.tools[TOOL_PENCIL.0 as usize].size_max_mm = 0.35;
    s.tools[TOOL_PENCIL.0 as usize].grain = 0.9;
    check!(settings_saved_add(&mut s, "2H sketch") == Some(1));
    check!(settings_saved_in_use(&s, 1));
    s.current_tool = TOOL_MARKER;
    s.white = true;
    s.tools[TOOL_MARKER.0 as usize].opacity_max = 0.5;
    check!(settings_saved_add(&mut s, "Gray marker") == Some(2));
    check!(settings_saved_count(&s) == 2 && s.saved[0].name == "2H sketch" && s.saved[1].tool == TOOL_MARKER && s.saved[1].white);
    check!(!settings_saved_in_use(&s, 1) && settings_saved_in_use(&s, 2));
    // The pencil tuned on in Pen feel: the saved pen stays as it was saved, and is no longer the pen in use there.
    s.current_tool = TOOL_PENCIL;
    s.white = false;
    s.tools[TOOL_PENCIL.0 as usize].size_max_mm = 1.0;
    check!(!settings_saved_in_use(&s, 1));
    check_near!(s.saved[0].params.size_max_mm, 0.35f32, 1e-6);
    // Picked: the pencil's own pen feel is the saved pen's again, black ink, the pencil on the tool button.
    s.draw_tool = TOOL_INK_PEN;
    check!(settings_saved_pick(&mut s, 1) && settings_saved_in_use(&s, 1));
    check_near!(s.tools[TOOL_PENCIL.0 as usize].size_max_mm, 0.35f32, 1e-6);
    check!(s.current_tool == TOOL_PENCIL && s.draw_tool == TOOL_PENCIL && !s.white);
    // The marker picked: white ink on; the pencil's settings stay.
    check!(settings_saved_pick(&mut s, 2) && s.white && s.current_tool == TOOL_MARKER);
    check_near!(s.tools[TOOL_PENCIL.0 as usize].size_max_mm, 0.35f32, 1e-6);
    check!(!settings_saved_pick(&mut s, 7) && !settings_saved_rename(&mut s, 7, "x") && !settings_saved_delete(&mut s, 7));
    // Pins share the panel's three places with the tools': two tools and one saved pen fill them.
    check!(settings_toggle_pin(&mut s, TOOL_HIGHLIGHTER) && settings_toggle_pin(&mut s, TOOL_FOUNTAIN));
    check!(settings_toggle_saved_pin(&mut s, 2) && settings_saved_pinned(&s, 2) && settings_pins_total(&s) == 3);
    check!(!settings_toggle_saved_pin(&mut s, 1) && !settings_toggle_pin(&mut s, TOOL_MARKER));
    check!(!settings_toggle_saved_pin(&mut s, 9)); // (no such pen)
    // A pinned saved pen picked keeps the tool button's pen.
    s.draw_tool = TOOL_INK_PEN;
    check!(settings_saved_pick(&mut s, 2) && s.draw_tool == TOOL_INK_PEN);
    // Written and read back: the same pens, numbers, names, pen feel and pins.
    check!(settings_saved_rename(&mut s, 1, "HB, sketch = soft"));
    check!(settings_save(&s) == 0);
    let t = read_file(&path).unwrap_or_default();
    check!(has_pins_line(&path, "saved_pen.1.name=HB, sketch = soft") && has_pins_line(&path, "saved_pen.1.tool=pencil"));
    check!(has_pins_line(&path, "saved_pen.1.size_max_mm=0.3500") && has_pins_line(&path, "saved_pen.1.grain=0.9000"));
    check!(has_pins_line(&path, "saved_pen.2.tool=marker") && has_pins_line(&path, "saved_pen.2.white=1"));
    // (the marker's current tip: real ink's since 2.4, #388)
    check!(has_pins_line(&path, &format!("saved_pen.2.tip={}", brush_tip_current(TOOL_MARKER))) && has_pins_line(&path, "panel_saved_pens=2"));
    check!(find(&t, "saved_pen.1.").is_some() && find(&t, "saved_pen.1.") < find(&t, "saved_pen.2."));
    let mut back = Settings::default();
    check!(settings_load(&mut back) == 0 && settings_saved_count(&back) == 2);
    check!(back.saved[..2] == s.saved[..2] && back.nsaved_pins == 1 && back.saved_pins[0] == 2);
    check!(settings_saved_in_use(&back, 2));
    // Deleted: unpinned with it, the other keeps its number; a new pen takes the smallest free number.
    check!(settings_saved_delete(&mut back, 2) && back.nsaved_pins == 0 && settings_saved_count(&back) == 1);
    check!(back.saved[0].id == 1 && settings_saved_find(&back, 2).is_none());
    back.current_tool = TOOL_CALLIGRAPHY;
    check!(settings_saved_add(&mut back, "Broad") == Some(2) && back.saved[1].tip == brush_tip_current(TOOL_CALLIGRAPHY));
    check!(settings_save(&back) == 0 && !has_pins_line(&path, "saved_pen.2.tool=marker") && has_pins_line(&path, "saved_pen.2.tool=calligraphy"));
    // No pin: no panel_saved_pens line.
    check!(find(&read_file(&path).unwrap_or_default(), "panel_saved_pens").is_none());
    // At most SAVED_PENS_MAX.
    while settings_saved_count(&back) < SAVED_PENS_MAX {
        check!(settings_saved_add(&mut back, "More").is_some());
    }
    check!(settings_saved_add(&mut back, "One too many").is_none());
    // A name is one line, cut at a character's start within SAVED_PEN_NAME_LEN - 1 bytes.
    let long = format!("{}ñ\nmore", "a".repeat(SAVED_PEN_NAME_LEN - 2));
    check!(settings_saved_rename(&mut back, 1, &long) && back.saved[0].name.len() == SAVED_PEN_NAME_LEN - 2);
    check!(settings_saved_rename(&mut back, 1, "one\ntwo") && back.saved[0].name == "one two");
    unlink(&path);
}

// A saved pen holding the Shader (2.4, #397 with #400): saved while the Highlighter's Shader tip is the pen in use, it
// records tool 12 (settings.ini `saved_pen.N.tool=shader`, the Shader's own pen feel) and reads back the same. Picked
// while the Highlighter is at its edge, it makes the Shader the Highlighter's tip again (settings_highlighter_tip_set:
// the pen in use, the tool button and a pinned Highlighter) with its saved feel, and is the pen in use; a saved
// Highlighter picked then gives the edge back. Its cell shows the Shader (its icon and, unnamed, its name).
fn saved_pen_holds_the_shader() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    settings_default(&mut s);
    check!(saved_pen_tool_ok(TOOL_SHADER) && saved_pen_tool_ok(TOOL_HIGHLIGHTER) && !saved_pen_tool_ok(TOOL_ERASER));
    settings_highlighter_tip_set(&mut s, TOOL_SHADER);
    s.current_tool = settings_tool_pen(&s, TOOL_HIGHLIGHTER);
    s.draw_tool = s.current_tool;
    s.tools[TOOL_SHADER.0 as usize].size_max_mm = 9.0;
    check!(s.current_tool == TOOL_SHADER);
    check!(settings_saved_add(&mut s, "Wash") == Some(1));
    check!(s.saved[0].tool == TOOL_SHADER && s.saved[0].tip == brush_tip_current(TOOL_SHADER) && settings_saved_in_use(&s, 1));
    check!(settings_saved_value(&s, 1, "tool").as_deref() == Some("shader"));
    // The edge again, a pinned Highlighter, another pen in use and on the tool button.
    settings_highlighter_tip_set(&mut s, TOOL_HIGHLIGHTER);
    s.current_tool = TOOL_HIGHLIGHTER;
    check!(settings_saved_add(&mut s, "Edge") == Some(2));
    check!(settings_toggle_pin(&mut s, TOOL_HIGHLIGHTER) && s.pins[0] == TOOL_HIGHLIGHTER);
    s.current_tool = TOOL_PENCIL;
    s.draw_tool = TOOL_PENCIL;
    s.tools[TOOL_SHADER.0 as usize].size_max_mm = 5.0;
    check!(!settings_saved_in_use(&s, 1) && settings_tool_pen(&s, TOOL_HIGHLIGHTER) == TOOL_HIGHLIGHTER);
    // Picked: the Shader is the Highlighter's tip again, everywhere the Highlighter is, and the pen in use.
    check!(settings_saved_pick(&mut s, 1));
    check!(s.highlighter_tip == 1 && settings_tool_pen(&s, TOOL_HIGHLIGHTER) == TOOL_SHADER && s.pins[0] == TOOL_SHADER);
    check!(s.current_tool == TOOL_SHADER && settings_saved_in_use(&s, 1) && !settings_saved_in_use(&s, 2));
    check_near!(s.tools[TOOL_SHADER.0 as usize].size_max_mm, 9.0f32, 1e-6);
    // (the pinned Highlighter shows it: the tool button keeps its pen)
    check!(s.draw_tool == TOOL_PENCIL);
    // The saved Highlighter: its edge back.
    check!(settings_saved_pick(&mut s, 2) && s.highlighter_tip == 0 && s.current_tool == TOOL_HIGHLIGHTER && s.pins[0] == TOOL_HIGHLIGHTER);
    // Written and read back: tool=shader, the same pen.
    check!(settings_save(&s) == 0 && has_pins_line(&path, "saved_pen.1.tool=shader") && has_pins_line(&path, "saved_pen.1.size_max_mm=9.0000"));
    let mut back = Settings::default();
    check!(settings_load(&mut back) == 0 && settings_saved_count(&back) == 2 && back.saved[..2] == s.saved[..2]);
    check!(settings_saved_pick(&mut back, 1) && back.current_tool == TOOL_SHADER && back.highlighter_tip == 1);
    // Its cell: the Shader's icon, and its name for a pen saved unnamed.
    check!(ui_tool_icon(back.saved[0].tool.0) == IconKind::Shader);
    let mut unnamed = back.saved[0];
    unnamed.name = Default::default();
    check!(savedpens_label(&unnamed) == tool_label(TOOL_SHADER));
    unlink(&path);
}

// A saved Spray (2.4, #397 with #389): its tip is its pattern, settings.ini's spray_pattern when it was saved, and a
// pick applies it: spray_pattern and the pattern new Spray strokes take (brush_spray_pattern), so a stroke drawn then
// sprays it. While another pattern is chosen it is not the pen in use. A tip this build has no pattern for (a later
// version's, or a hand-written line) is kept and changes nothing at a pick.
fn saved_spray_applies_its_pattern() {
    let path = format!("{}/settings.ini", store_root());
    let was = brush_spray_pattern();
    let mut s = Settings::default();
    settings_default(&mut s);
    s.current_tool = TOOL_SPRAY;
    s.spray_pattern = TIP_SPRAY_RINGS;
    brush_spray_pattern_set(TIP_SPRAY_RINGS);
    check!(settings_saved_add(&mut s, "Rings") == Some(1) && s.saved[0].tip == TIP_SPRAY_RINGS && settings_saved_in_use(&s, 1));
    s.spray_pattern = TIP_SPRAY_FLECKS;
    brush_spray_pattern_set(TIP_SPRAY_FLECKS);
    check!(settings_saved_add(&mut s, "Flecks") == Some(2) && s.saved[1].tip == TIP_SPRAY_FLECKS);
    check!(!settings_saved_in_use(&s, 1) && settings_saved_in_use(&s, 2));
    // Picked from another pen: the pattern is Rings again, in the settings and for the next stroke.
    s.current_tool = TOOL_PENCIL;
    check!(settings_saved_pick(&mut s, 1) && s.current_tool == TOOL_SPRAY);
    check!(s.spray_pattern == TIP_SPRAY_RINGS && brush_spray_pattern() == TIP_SPRAY_RINGS);
    check!(settings_saved_in_use(&s, 1) && !settings_saved_in_use(&s, 2));
    let mut stroke = stroke_new(TOOL_SPRAY, &s.tools[TOOL_SPRAY.0 as usize], 5);
    stroke_mark_tip(&mut stroke);
    check!(stroke_tip(&stroke) == TIP_SPRAY_RINGS);
    // Written and read back: the pattern and each pen's tip.
    check!(settings_save(&s) == 0 && has_pins_line(&path, "spray_pattern=rings"));
    check!(has_pins_line(&path, &format!("saved_pen.1.tip={}", TIP_SPRAY_RINGS)) && has_pins_line(&path, &format!("saved_pen.2.tip={}", TIP_SPRAY_FLECKS)));
    let mut back = Settings::default();
    check!(settings_load(&mut back) == 0 && back.saved[..2] == s.saved[..2]);
    check!(settings_saved_pick(&mut back, 2) && back.spray_pattern == TIP_SPRAY_FLECKS && brush_spray_pattern() == TIP_SPRAY_FLECKS);
    // A tip with no pattern here: the pattern stays, and the pen is in use whatever it is.
    back.saved[0].tip = 9;
    check!(settings_saved_pick(&mut back, 1) && back.spray_pattern == TIP_SPRAY_FLECKS && brush_spray_pattern() == TIP_SPRAY_FLECKS);
    check!(settings_saved_in_use(&back, 1));
    brush_spray_pattern_set(was);
    unlink(&path);
}

// settings.ini's before_eraser: the pen in use when the eraser was picked, -1 for none. A pen this
// version lacks, the eraser or no number is none, and the line goes back as it was until it changes.
fn before_eraser() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    check!(s.before_eraser == -1);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "before_eraser=-1"));
    check!(settings_load(&mut t) == 0 && t.before_eraser == -1);
    s.before_eraser = TOOL_MARKER.0;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "before_eraser=7"));
    check!(settings_load(&mut t) == 0 && t.before_eraser == TOOL_MARKER.0);
    // (13 is the first pen no version has: 12 is 2.4's Shader, issue #400)
    let odd = ["13", "3", "pencil", "4x", ""];
    for i in 0..odd.len() {
        let f = format!("before_eraser={}\n", odd[i]);
        check!(write_file_atomic(&path, f.as_bytes()) == 0);
        check!(settings_load(&mut t) == 0 && t.before_eraser == -1);
        let line = format!("before_eraser={}", odd[i]);
        check!(settings_save(&t) == 0 && has_pins_line(&path, &line)); // written back as it was
    }
    // Changed, it is written as it is.
    t.before_eraser = TOOL_HIGHLIGHTER.0;
    check!(settings_save(&t) == 0 && has_pins_line(&path, "before_eraser=4"));
    check!(settings_load(&mut s) == 0 && s.before_eraser == TOOL_HIGHLIGHTER.0);
    unlink(&path);
}

// The clock and battery corner's keys (status.rs; Rust only): off and small without them, written
// last of the known keys, clamped, and a value past the range or a third state written back as it
// was until the setting changes.
fn shape_preferences_and_retired_bar_migration() {
    let path=format!("{}/settings.ini",store_root());
    check!(write_file_atomic(&path,b"status_mode=0\nstatus_on=0\nstatus_size=2\nstatus_corner=3\nshape_quads=2\nshape_round=2\nshape_links=0\nshape_hold_ms=900\n")==0);
    let mut s=Settings::default();check!(settings_load(&mut s)==0);
    check!(s.status_mode==1 && s.status_on && s.status_size==0 && s.status_corner==0);
    check!(s.shape_quads==2 && s.shape_round==2 && !s.shape_links && s.shape_hold_ms==900);
    s.status_on=false;check!(settings_save(&s)==0);
    let mut t=Settings::default();check!(settings_load(&mut t)==0);
    check!(!t.status_on && t.status_mode==1 && t.shape_quads==2 && t.shape_round==2 && !t.shape_links);
}

// Corner roundness (2.0.0-rc.12): sharp without the key, clamped to 0..100, a value past the range
// written back as it was until the setting changes, the last known key.
fn shape_corner_key() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut s) == 0 && s.shape_corner == 0);
    check!(write_file_atomic(&path, b"shape_corner=35\n") == 0);
    check!(settings_load(&mut s) == 0 && s.shape_corner == 35);
    check!(write_file_atomic(&path, b"shape_corner=150\n") == 0);
    check!(settings_load(&mut s) == 0 && s.shape_corner == 100);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "shape_corner=150"));
    s.shape_corner = 40;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "shape_corner=40"));
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(at("whatsnew_hide=") < at("shape_corner="));
    check!(write_file_atomic(&path, b"shape_corner=-3\n") == 0);
    check!(settings_load(&mut s) == 0 && s.shape_corner == 0);
}

// Classic's font (2.1): Terminess without the key; each family by its id; a font this version does not
// have draws as Terminess and goes back as it was (kept) until the font is picked; the newest known key.
fn font_key() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut s) == 0 && s.font == 0);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "font=terminess"));
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(at("shape_corner=") < at("font="));
    for (i, f) in FONT_FAMILIES.iter().enumerate() {
        check!(write_file_atomic(&path, format!("font={}\n", f.id).as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.font == i as i32 && settings_kept("font").is_none());
        check!(settings_save(&s) == 0 && has_pins_line(&path, &format!("font={}", f.id)));
    }
    check!(write_file_atomic(&path, b"font=comic-sans\ntheme=classic\n") == 0);
    check!(settings_load(&mut s) == 0 && s.font == 0 && settings_kept("font").as_deref() == Some(&b"comic-sans"[..]));
    check!(settings_save(&s) == 0 && has_pins_line(&path, "font=comic-sans"));
    s.mirror_pdf = !s.mirror_pdf;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "font=comic-sans"));
    s.font = 3;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "font=literata") && !has_pins_line(&path, "font=comic-sans"));
    // (picked back to Terminess it is written as set: the kept value is forgotten once changed)
    s.font = 0;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "font=terminess"));
    unlink(&path);
}

// Files' keys (2.2): files_card, files_sort, files_show and files_view (list or covers) are absent by default and
// written only away from their defaults; they are read strictly, so a value other than this build's own (another
// case, a later version's) is the default, written back as it was until the setting changes.
fn files_keys() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let any_files_line = |p: &str| read_file(p).is_some_and(|t| find(&t, "\nfiles_").is_some());
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut s) == 0 && !s.files_card && s.files_sort == 0 && s.files_show == 0 && s.files_view == 0);
    check!(settings_save(&s) == 0 && !any_files_line(&path));
    check!(write_file_atomic(&path, b"files_card=1\nfiles_sort=newest\nfiles_show=all\nfiles_view=list\n") == 0);
    check!(settings_load(&mut s) == 0 && s.files_card && s.files_sort == 1 && s.files_show == 1 && s.files_view == 0);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "files_card=1") && has_pins_line(&path, "files_sort=newest"));
    check!(has_pins_line(&path, "files_show=all") && !has_pins_line(&path, "files_view=list"));
    // Covers (issue #145): read, and written while it is the view
    check!(write_file_atomic(&path, b"files_view=covers\n") == 0);
    check!(settings_load(&mut s) == 0 && s.files_view == 1);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "files_view=covers"));
    s.files_view = 0;
    check!(settings_save(&s) == 0 && !any_files_line(&path));
    check!(write_file_atomic(&path, b"files_sort=size\nfiles_card=0\n") == 0);
    check!(settings_load(&mut s) == 0 && s.files_sort == 2 && !s.files_card);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "files_sort=size") && !has_pins_line(&path, "files_card=0"));
    // strictly: another case, another word ("Covers" is not the view's word)
    check!(write_file_atomic(&path, b"files_card=yes\nfiles_sort=Newest\nfiles_show=everything\nfiles_view=Covers\n") == 0);
    check!(settings_load(&mut s) == 0 && !s.files_card && s.files_sort == 0 && s.files_show == 0 && s.files_view == 0);
    check!(settings_kept("files_sort").as_deref() == Some(&b"Newest"[..]));
    check!(settings_save(&s) == 0 && has_pins_line(&path, "files_card=yes") && has_pins_line(&path, "files_sort=Newest"));
    check!(has_pins_line(&path, "files_show=everything") && has_pins_line(&path, "files_view=Covers"));
    // changed, each is written as set; set back to its default, its line goes
    s.files_card = true;
    s.files_sort = 2;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "files_card=1") && has_pins_line(&path, "files_sort=size"));
    check!(has_pins_line(&path, "files_view=Covers"));
    s.files_card = false;
    s.files_sort = 0;
    check!(settings_save(&s) == 0 && !has_pins_line(&path, "files_card=0") && !has_pins_line(&path, "files_sort=name"));
    unlink(&path);
}

// The home folder (2.2, issue #160): absent by default and written only while it is not Notebooks; read strictly
// (home.rs), so a line that names no home is Notebooks, marked for the Library's one toast, and not written back
// (unlike files_sort's: kept, it would be said at every start). No file or folder is looked at to read it.
fn home_key() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let any_home_line = |p: &str| read_file(p).is_some_and(|t| find(&t, "\nhome=").is_some());
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut s) == 0 && s.home.is_empty() && !s.home_refused);
    check!(settings_save(&s) == 0 && !any_home_line(&path));
    for v in ["notebooks/School", "notebooks/School/2026", "files/documents/Planners", "files/documents/Not there"] {
        check!(write_file_atomic(&path, format!("home={v}\n").as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.home.as_str() == v && !s.home_refused);
        check!(settings_save(&s) == 0 && has_pins_line(&path, &format!("home={v}")));
    }
    // Notebooks, said either way, is no line
    check!(write_file_atomic(&path, b"home=notebooks\n") == 0);
    check!(settings_load(&mut s) == 0 && s.home.is_empty() && !s.home_refused);
    check!(settings_save(&s) == 0 && !any_home_line(&path));
    // a line that names no home: refused, and gone at the next save
    for v in ["/mnt/us/documents", "files/../etc", "files//etc", "files/", "notebooks/", "Files/documents", "files/doc\tuments", "files/a/./b"] {
        check!(write_file_atomic(&path, format!("invert=1\nhome={v}\n").as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.home.is_empty() && s.home_refused);
        check!(settings_kept("home").is_none());
        check!(settings_save(&s) == 0 && !any_home_line(&path) && has_pins_line(&path, "invert=1"));
    }
    let long = format!("home=files/{}\n", "a/".repeat(400));
    check!(write_file_atomic(&path, long.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && s.home.is_empty() && s.home_refused);
    // set, and set back to Notebooks
    s.home.set("files/grimoire/photos/Trip");
    check!(settings_save(&s) == 0 && has_pins_line(&path, "home=files/grimoire/photos/Trip"));
    s.home.clear();
    check!(settings_save(&s) == 0 && !any_home_line(&path));
    unlink(&path);
}

// Darker lines in imported PDFs (2.2, issue #173): pdf_gamma is absent at Off and written only away from it; it is read
// strictly, so only the three known values are taken, and anything else is Off, written back as it was until the
// setting changes.
fn pdf_gamma_key() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let any_line = |p: &str| read_file(p).is_some_and(|t| find(&t, "\npdf_gamma=").is_some());
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut s) == 0 && s.pdf_gamma == 0);
    check!(settings_save(&s) == 0 && !any_line(&path));
    for (v, i) in [("1.5", 1), ("2.0", 2)] {
        check!(write_file_atomic(&path, format!("pdf_gamma={v}\n").as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.pdf_gamma == i);
        check!(settings_save(&s) == 0 && has_pins_line(&path, &format!("pdf_gamma={v}")));
    }
    // Off, said as the file says it, is no line
    check!(write_file_atomic(&path, b"pdf_gamma=1.0\n") == 0);
    check!(settings_load(&mut s) == 0 && s.pdf_gamma == 0);
    check!(settings_save(&s) == 0 && !any_line(&path));
    // anything else is Off, and goes back as it was
    for v in ["2", "1.50", "3.0", "0.8", "strong", "1,5", " 1.5"] {
        check!(write_file_atomic(&path, format!("pdf_gamma={v}\n").as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.pdf_gamma == 0);
        check!(settings_save(&s) == 0 && has_pins_line(&path, &format!("pdf_gamma={v}")));
    }
    // changed, it is written as set; set back to Off, its line goes
    s.pdf_gamma = 2;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "pdf_gamma=2.0"));
    s.pdf_gamma = 0;
    check!(settings_save(&s) == 0 && !any_line(&path));
    unlink(&path);
}

// Ink edges (2.3, #320): ink_edges is absent at solid, the default since #329, and written only at smooth, after
// recent_apps; it is read strictly, so only the two known values are taken, and anything else is Smooth, written back
// as it was until the setting changes. A file of a version without it reads as Solid.
fn ink_edges_key() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let any_line = |p: &str| read_file(p).is_some_and(|t| find(&t, "\nink_edges=").is_some());
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut s) == 0 && s.ink_edges == 1);
    check!(settings_save(&s) == 0 && !any_line(&path));
    check!(write_file_atomic(&path, b"ink_edges=smooth\n") == 0);
    check!(settings_load(&mut s) == 0 && s.ink_edges == 0);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "ink_edges=smooth"));
    let text = read_file(&path).unwrap_or_default();
    check!(find(&text, "\nrecent_apps=").is_some_and(|a| find(&text, "\nink_edges=").is_some_and(|b| a < b)));
    // Solid, said as the file says it, is no line
    check!(write_file_atomic(&path, b"ink_edges=solid\n") == 0);
    check!(settings_load(&mut s) == 0 && s.ink_edges == 1);
    check!(settings_save(&s) == 0 && !any_line(&path));
    // anything else is Smooth, and goes back as it was
    for v in ["1", "Solid", "solid ", "hard", ""] {
        check!(write_file_atomic(&path, format!("ink_edges={v}\n").as_bytes()) == 0);
        check!(settings_load(&mut s) == 0 && s.ink_edges == 0);
        check!(settings_save(&s) == 0 && has_pins_line(&path, &format!("ink_edges={v}")));
    }
    // changed, it is written as set (the value kept from the file goes with it); Smooth, its line; Solid again, no
    // line
    s.ink_edges = 1;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "ink_edges=solid"));
    s.ink_edges = 0;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "ink_edges=smooth"));
    s.ink_edges = 1;
    check!(settings_save(&s) == 0 && !any_line(&path));
    unlink(&path);
}

// The defaults of #329: a fresh start (no settings.ini) has Ink edges at Solid and the status bar small, in notebooks
// too, and its first save says so: no ink_edges line, status_size=0.
fn fresh_settings_are_solid_and_small() {
    let path = format!("{}/settings.ini", store_root());
    unlink(&path);
    let mut s = Settings::default();
    settings_default(&mut s);
    check!(s.ink_edges == 1 && s.status_size == 0 && s.status_on && s.status_in_notebooks);
    check!(s.gray_ink == GrayInk::Dots as i32); // (Gray ink at Dots, 2.4, #418)
    let mut t = Settings::default();
    check!(settings_load(&mut t) != 0 && !exists(&path));
    check!(t.ink_edges == 1 && t.status_size == 0 && t.status_on && t.status_in_notebooks && t.gray_ink == GrayInk::Dots as i32);
    check!(t.version == SETTINGS_VERSION && SETTINGS_VERSION == 6);
    check!(settings_save(&t) == 0 && has_pins_line(&path, "status_size=0") && has_pins_line(&path, "settings_version=6"));
    check!(read_file(&path).is_some_and(|f| find(&f, "ink_edges").is_none() && find(&f, "gray_ink").is_none()));
    let mut u = Settings::default();
    check!(settings_load(&mut u) == 0 && u.ink_edges == 1 && u.status_size == 0 && u.gray_ink == GrayInk::Dots as i32);
    unlink(&path);
}

// A save writes ink_edges=smooth for Smooth and no line for Solid, the default, whatever the file said before.
fn ink_edges_saved_only_at_smooth() {
    let path = format!("{}/settings.ini", store_root());
    let lines = |p: &str| read_file(p).map_or(0, |f| String::from_utf8_lossy(&f).lines().filter(|l| l.starts_with("ink_edges")).count());
    let mut s = Settings::default();
    settings_default(&mut s);
    s.ink_edges = 0;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "ink_edges=smooth") && lines(&path) == 1);
    s.ink_edges = 1;
    check!(settings_save(&s) == 0 && lines(&path) == 0);
    for (before, e, want) in [("ink_edges=smooth\n", 1, 0), ("ink_edges=solid\n", 0, 1), ("ink_edges=solid\n", 1, 0)] {
        check!(write_file_atomic(&path, before.as_bytes()) == 0);
        let mut t = Settings::default();
        check!(settings_load(&mut t) == 0);
        t.ink_edges = e;
        check!(settings_save(&t) == 0 && lines(&path) == want);
        check!(want == 0 || has_pins_line(&path, "ink_edges=smooth"));
    }
    unlink(&path);
}

// A settings.ini as 2.2.0 writes it (its settings_save of the defaults, after a load: tests/fixtures/
// settings_2_2_0.ini) has no ink_edges line and settings_version=4 and holds status_size=1, 2.2's default. 2.3 reads
// it as Solid and small: medium moves to small once (version 5); small and large stay, and so does Smooth once chosen
// (the line ink_edges=smooth, which 2.2 keeps as one it does not know). A medium chosen after the update stays: the
// file is version 5 from then on, and 2.2 keeps a newer settings_version when it saves. A file without
// settings_version is one written by hand, and keeps the size it names.
fn settings_from_2_2_are_solid_and_small() {
    let path = format!("{}/settings.ini", store_root());
    let file = include_str!("fixtures/settings_2_2_0.ini");
    check!(file.contains("\nsettings_version=4\n") && file.contains("\nstatus_size=1\n") && !file.contains("ink_edges"));
    let load = |text: &str| {
        let mut s = Settings::default();
        check!(write_file_atomic(&path, text.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0);
        s
    };
    let s = load(file);
    check!(s.ink_edges == 1 && s.status_size == 0 && s.status_on && s.status_in_notebooks && s.version == SETTINGS_VERSION);
    check!(s.whatsnew_due);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_size=0") && has_pins_line(&path, "settings_version=6"));
    check!(read_file(&path).is_some_and(|f| find(&f, "ink_edges").is_none()));
    for (size, want) in [("2", 2), ("0", 0)] {
        let s = load(&file.replace("\nstatus_size=1\n", &format!("\nstatus_size={size}\n")));
        check!(s.ink_edges == 1 && s.status_size == want);
    }
    let s = load(&format!("{file}ink_edges=smooth\n"));
    check!(s.ink_edges == 0 && s.status_size == 0);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "ink_edges=smooth"));
    // medium chosen after the update: saved at version 5 (6 since the Ink pen), never moved again
    let mut s = load(file);
    s.status_size = 1;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_size=1"));
    let mut t = Settings::default();
    check!(settings_load(&mut t) == 0 && t.status_size == 1);
    check!(load(&file.replace("\nsettings_version=4\n", "\nsettings_version=5\n")).status_size == 1);
    check!(load(&file.replace("\nsettings_version=4\n", "\nsettings_version=6\n")).status_size == 1);
    // no settings_version: kept as written
    check!(load(&file.replace("\nsettings_version=4\n", "\n")).status_size == 1);
    check!(load("status_size=1\n").status_size == 1);
    unlink(&path);
}

// The Ink pen took the fineliner's place (#350), and the fineliner is offered nowhere since: a file from before version 6
// whose pen in use, tool button's pen, pen before the eraser or a pin is the fineliner has the Ink pen there instead (a
// pin in its place, or gone where the Ink pen is pinned already: a file written by hand), and its first save says so;
// the fineliner's pen feel stays in the file, other pens stay, and a file at version 6 has it moved too (the move runs
// at every load). A fresh start draws with the Ink pen.
fn the_fineliner_moves_to_the_ink_pen() {
    let path = format!("{}/settings.ini", store_root());
    let load = |text: &str| {
        let mut s = Settings::default();
        check!(write_file_atomic(&path, text.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0);
        s
    };
    let s = load("settings_version=5\ncurrent_tool=6\ndraw_tool=6\nbefore_eraser=6\npanel_tools=fineliner,marker\nfineliner.size_max_mm=0.3500\n");
    check!(s.current_tool == TOOL_INK_PEN && s.draw_tool == TOOL_INK_PEN && s.before_eraser == TOOL_INK_PEN.0);
    check!(s.npins == 2 && s.pins[0] == TOOL_INK_PEN && s.pins[1] == TOOL_MARKER && s.version == SETTINGS_VERSION);
    check!((s.tools[TOOL_FINELINER.0 as usize].size_max_mm - 0.35).abs() < 1e-6);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "current_tool=10") && has_pins_line(&path, "draw_tool=10"));
    check!(has_pins_line(&path, "before_eraser=10") && has_pins_line(&path, "panel_tools=inkpen,marker"));
    check!(has_pins_line(&path, "fineliner.size_max_mm=0.3500") && has_pins_line(&path, "settings_version=6"));
    for (pins, want) in [("marker,inkpen,fineliner", [TOOL_MARKER, TOOL_INK_PEN]), ("fineliner,inkpen,marker", [TOOL_INK_PEN, TOOL_MARKER])] {
        let s = load(&format!("panel_tools={pins}\n"));
        check!(s.npins == 2 && s.pins[..2] == want);
    }
    let s = load("settings_version=4\ncurrent_tool=2\ndraw_tool=7\nbefore_eraser=0\npanel_tools=highlighter\n");
    check!(s.current_tool == TOOL_BALLPOINT && s.draw_tool == TOOL_MARKER && s.before_eraser == TOOL_PENCIL.0);
    check!(s.npins == 1 && s.pins[0] == TOOL_HIGHLIGHTER);
    let s = load("settings_version=6\ncurrent_tool=6\npanel_tools=fineliner\n");
    check!(s.current_tool == TOOL_INK_PEN && s.npins == 1 && s.pins[0] == TOOL_INK_PEN);
    unlink(&path);
    let mut f = Settings::default();
    check!(settings_load(&mut f) != 0 && f.current_tool == TOOL_INK_PEN && f.draw_tool == TOOL_INK_PEN);
}

// The Spray took the fountain pen's place in the picker (2.4, #388), and the fountain pen is offered nowhere since: at
// every load, a pen in use, tool button's pen, pen before the eraser or a pin that is the fountain pen is the
// Calligraphy pen instead (a pin in its place, or gone where the Calligraphy pen is pinned already), whatever the file's
// version; the fountain pen's pen feel stays in the file, other pens stay, a second load changes nothing and a second
// save writes the same file. The Spray is kept as it was saved.
// The Spray's pattern (2.4, #389): settings.ini spray_pattern= by name, no line at Mist; a name this build does not
// have is Mist, the default, and is written back as it was.
fn the_spray_pattern_is_kept_by_name() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    check!(write_file_atomic(&path, b"settings_version=6\nspray_pattern=rings\n") == 0);
    check!(settings_load(&mut s) == 0 && s.spray_pattern == TIP_SPRAY_RINGS);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "spray_pattern=rings"));
    s.spray_pattern = TIP_SPRAY_MIST;
    check!(settings_save(&s) == 0 && !String::from_utf8_lossy(&read_file(&path).unwrap_or_default()).contains("spray_pattern"));
    check!(write_file_atomic(&path, b"settings_version=6\nspray_pattern=zigzag\n") == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.spray_pattern == TIP_SPRAY_MIST);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "spray_pattern=zigzag"));
    // (Blots, no longer the default, is a line of its own)
    s.spray_pattern = TIP_SPRAY_BLOTS;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "spray_pattern=blots"));
    unlink(&path);
}

// Link to Napture (2.4): settings.ini link_on=1 only while it is on, after every older key (a version that reads the
// file's head as it was written finds it unchanged); off, no line, even where the file had link_on=0.
fn link_on_key() {
    let path = format!("{}/settings.ini", store_root());
    let saved = |s: &Settings| {
        check!(settings_save(s) == 0);
        String::from_utf8_lossy(&read_file(&path).unwrap_or_default()).into_owned()
    };
    let mut s = Settings::default();
    check!(write_file_atomic(&path, b"settings_version=6\n") == 0 && settings_load(&mut s) == 0 && !s.link_on);
    check!(!saved(&s).contains("link_on"));
    s.link_on = true;
    let t = saved(&s);
    let (at, older) = (t.find("\nlink_on=1\n"), t.find("\nrecent_apps="));
    check!(at.is_some() && older.is_some_and(|o| Some(o) < at));
    let mut s = Settings::default();
    check!(write_file_atomic(&path, b"settings_version=6\nlink_on=0\n") == 0 && settings_load(&mut s) == 0 && !s.link_on);
    check!(!saved(&s).contains("link_on"));
    unlink(&path);
}

// The Highlighter's tip (2.4, #400): settings.ini highlighter_tip= by name, no line at its edge; a name this build does
// not have is the edge, written back as it was. The Shader in use, on the tool button, pinned or before the eraser,
// as a test build of 2.4 saved it when the Shader was a pen of its own (current_tool=12, panel_tools=shader, no
// highlighter_tip line), loads as the Highlighter with its Shader tip, every one of those places kept; with both the
// Highlighter and the Shader pinned, one pin is left. The Shader's own pen feel (shader.*) stays its own, apart from
// the highlighter's. Its edge picked again, those places are the Highlighter's.
fn the_highlighters_tip_is_kept() {
    let path = format!("{}/settings.ini", store_root());
    let load = |text: &str| {
        let mut s = Settings::default();
        check!(write_file_atomic(&path, text.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0);
        s
    };
    let text = |s: &Settings| {
        check!(settings_save(s) == 0);
        String::from_utf8_lossy(&read_file(&path).unwrap_or_default()).into_owned()
    };
    // (a fresh file: the edge, no line)
    let s = load("settings_version=6\n");
    check!(s.highlighter_tip == 0 && settings_tool_pen(&s, TOOL_HIGHLIGHTER) == TOOL_HIGHLIGHTER);
    check!(settings_tool_pen(&s, TOOL_SHADER) == TOOL_HIGHLIGHTER && settings_tool_pen(&s, TOOL_MARKER) == TOOL_MARKER);
    check!(!text(&s).contains("highlighter_tip"));
    // (by name; the pen in use from before the eraser follows)
    let s = load("settings_version=6\nhighlighter_tip=shader\ncurrent_tool=3\nbefore_eraser=4\n");
    check!(s.highlighter_tip == 1 && settings_tool_pen(&s, TOOL_HIGHLIGHTER) == TOOL_SHADER && s.before_eraser == TOOL_SHADER.0);
    check!(text(&s).contains("\nhighlighter_tip=shader\n") && text(&s).contains("\nbefore_eraser=12\n"));
    let s = load("settings_version=6\nhighlighter_tip=fan\n");
    check!(s.highlighter_tip == 0 && text(&s).contains("\nhighlighter_tip=fan\n"));
    // A test build's Shader, a pen of its own: in use, on the tool button, pinned, before the eraser, its own feel
    let s = load("settings_version=6\ncurrent_tool=12\ndraw_tool=12\nbefore_eraser=12\npanel_tools=shader,marker\n\
                  shader.size_max_mm=8.0000\nhighlighter.size_max_mm=4.0000\n");
    check!(s.highlighter_tip == 1 && s.current_tool == TOOL_SHADER && s.draw_tool == TOOL_SHADER && s.before_eraser == TOOL_SHADER.0);
    check!(s.npins == 2 && s.pins[0] == TOOL_SHADER && s.pins[1] == TOOL_MARKER);
    check!(s.tools[TOOL_SHADER.0 as usize].size_max_mm == 8.0 && s.tools[TOOL_HIGHLIGHTER.0 as usize].size_max_mm == 4.0);
    let saved = text(&s);
    check!(saved.contains("\ncurrent_tool=12\n") && saved.contains("\ndraw_tool=12\n") && saved.contains("\npanel_tools=shader,marker\n"));
    check!(saved.contains("\nhighlighter_tip=shader\n") && saved.contains("\nshader.size_max_mm=8.0000\n"));
    check!(saved.contains("\nhighlighter.size_max_mm=4.0000\n"));
    let again = load(&saved);
    check!(again == s && text(&again) == saved);
    // (the Shader pinned and in use with the Highlighter on the tool button: the pen in use names the tip)
    let s = load("settings_version=6\ncurrent_tool=12\ndraw_tool=4\npanel_tools=shader\n");
    check!(s.highlighter_tip == 1 && s.current_tool == TOOL_SHADER && s.draw_tool == TOOL_SHADER && s.pins[0] == TOOL_SHADER);
    // (the Highlighter in use, the Shader pinned: the edge, and the pin the Highlighter's; both pinned: one pin)
    let s = load("settings_version=6\ncurrent_tool=4\npanel_tools=shader,pencil\n");
    check!(s.highlighter_tip == 0 && s.npins == 2 && s.pins[0] == TOOL_HIGHLIGHTER && s.pins[1] == TOOL_PENCIL);
    let s = load("settings_version=6\ncurrent_tool=0\ndraw_tool=0\npanel_tools=highlighter,shader,marker\n");
    check!(s.highlighter_tip == 0 && s.npins == 2 && s.pins[0] == TOOL_HIGHLIGHTER && s.pins[1] == TOOL_MARKER);
    let s = load("settings_version=6\ncurrent_tool=0\ndraw_tool=0\npanel_tools=shader,highlighter\n");
    check!(s.highlighter_tip == 1 && s.npins == 1 && s.pins[0] == TOOL_SHADER);
    check!(text(&s).contains("\npanel_tools=shader\n"));
    // Its edge picked again
    let mut s = load("settings_version=6\ncurrent_tool=12\ndraw_tool=12\npanel_tools=shader\n");
    settings_highlighter_tip_set(&mut s, TOOL_HIGHLIGHTER);
    check!(s.highlighter_tip == 0 && s.current_tool == TOOL_HIGHLIGHTER && s.draw_tool == TOOL_HIGHLIGHTER && s.pins[0] == TOOL_HIGHLIGHTER);
    let saved = text(&s);
    check!(!saved.contains("highlighter_tip") && saved.contains("\ncurrent_tool=4\n") && saved.contains("\npanel_tools=highlighter\n"));
    // The pen button's highlighter is the Highlighter with its tip in use
    let mut s = load("settings_version=6\ncurrent_tool=0\nside_button=2\n");
    check!(pen_stroke(&s, false, true) == PenStroke { act: PenAct::Ink, tool: TOOL_HIGHLIGHTER });
    settings_highlighter_tip_set(&mut s, TOOL_SHADER);
    check!(pen_stroke(&s, false, true) == PenStroke { act: PenAct::Ink, tool: TOOL_SHADER });
    check!(pen_stroke(&s, false, false) == PenStroke { act: PenAct::Ink, tool: TOOL_PENCIL });
    unlink(&path);
}

// The marker's pen feel at 2.3's defaults, as 2.3 saved it, loads as real ink's defaults (2.4, #388), and stays so
// saved and loaded again; so do the first real-ink test builds' defaults and 2.4.0-beta.1's; a 2.3 marker changed in
// one value (a size) loads as it was saved, and a beta.1 one changed in its widths alone keeps them and takes real
// ink's feel.
fn an_untouched_marker_gets_real_ink() {
    let path = format!("{}/settings.ini", store_root());
    let old = "marker.size_min_mm=1.0000\nmarker.size_max_mm=1.0000\nmarker.opacity_min=0.9100\nmarker.opacity_max=1.0000\n\
               marker.pressure_floor=0.0100\nmarker.pressure_ceiling=1.0000\nmarker.pressure_gamma=1.0000\nmarker.tilt_min_deg=0.0000\n\
               marker.tilt_max_deg=75.0000\nmarker.tilt_size=1.5000\nmarker.tilt_opacity=0.0000\nmarker.grain=0.1500\nmarker.smoothing=0.5000\n";
    let mut want = ToolParams::default();
    tool_params_default(TOOL_MARKER, &mut want);
    check!(write_file_atomic(&path, format!("settings_version=6\n{old}").as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.tools[TOOL_MARKER.0 as usize] == want);
    check!(settings_save(&s) == 0);
    let mut again = Settings::default();
    check!(settings_load(&mut again) == 0 && again.tools[TOOL_MARKER.0 as usize] == want);
    // (the first real-ink test builds' defaults move too)
    let test = old
        .replace("marker.size_min_mm=1.0000", "marker.size_min_mm=0.7000")
        .replace("marker.size_max_mm=1.0000", "marker.size_max_mm=1.4000")
        .replace("marker.opacity_min=0.9100", "marker.opacity_min=0.5000")
        .replace("marker.opacity_max=1.0000", "marker.opacity_max=0.9000");
    check!(write_file_atomic(&path, format!("settings_version=6\n{test}").as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.tools[TOOL_MARKER.0 as usize] == want);
    let mine = old.replace("marker.size_max_mm=1.0000", "marker.size_max_mm=1.4000");
    check!(write_file_atomic(&path, format!("settings_version=6\n{mine}").as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0);
    let m = &s.tools[TOOL_MARKER.0 as usize];
    check!((m.size_max_mm - 1.4).abs() < 1e-6 && (m.opacity_min - 0.91).abs() < 1e-6 && (m.size_min_mm - 1.0).abs() < 1e-6);
    // 2.4.0-beta.1's defaults move whole to the solid line's (the owner's rulings of 2026-12-08); its feel with a width
    // picked (a quick size chip of its: 1.3 mm, the min at its ratio) moves too, the widths kept; its feel changed in
    // one value more (a darkness) stays whole
    let beta = old
        .replace("marker.size_min_mm=1.0000", "marker.size_min_mm=0.4000")
        .replace("marker.size_max_mm=1.0000", "marker.size_max_mm=0.9000")
        .replace("marker.opacity_min=0.9100", "marker.opacity_min=0.4500")
        .replace("marker.opacity_max=1.0000", "marker.opacity_max=0.8500");
    check!(write_file_atomic(&path, format!("settings_version=6\n{beta}").as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.tools[TOOL_MARKER.0 as usize] == want);
    check!((want.size_min_mm - 0.9).abs() < 1e-6 && (want.size_max_mm - 1.2).abs() < 1e-6 && (want.opacity_min - 0.9).abs() < 1e-6);
    let picked = beta.replace("marker.size_min_mm=0.4000", "marker.size_min_mm=0.5800").replace("marker.size_max_mm=0.9000", "marker.size_max_mm=1.3000");
    check!(write_file_atomic(&path, format!("settings_version=6\n{picked}").as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0);
    let m = s.tools[TOOL_MARKER.0 as usize];
    check!((m.size_min_mm - 0.58).abs() < 1e-6 && (m.size_max_mm - 1.3).abs() < 1e-6);
    check!(ToolParams { size_min_mm: want.size_min_mm, size_max_mm: want.size_max_mm, ..m } == want);
    let tuned = picked.replace("marker.opacity_max=0.8500", "marker.opacity_max=0.7000");
    check!(write_file_atomic(&path, format!("settings_version=6\n{tuned}").as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0);
    let m = &s.tools[TOOL_MARKER.0 as usize];
    check!((m.size_max_mm - 1.3).abs() < 1e-6 && (m.opacity_min - 0.45).abs() < 1e-6 && (m.opacity_max - 0.7).abs() < 1e-6 && (m.grain - 0.15).abs() < 1e-6);
    unlink(&path);
}

fn the_fountain_pen_moves_to_the_calligraphy_pen() {
    let path = format!("{}/settings.ini", store_root());
    let load = |text: &str| {
        let mut s = Settings::default();
        check!(write_file_atomic(&path, text.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0);
        s
    };
    let s = load("settings_version=6\ncurrent_tool=5\ndraw_tool=5\nbefore_eraser=5\npanel_tools=fountain,marker\nfountain.size_max_mm=1.2000\n");
    check!(s.current_tool == TOOL_CALLIGRAPHY && s.draw_tool == TOOL_CALLIGRAPHY && s.before_eraser == TOOL_CALLIGRAPHY.0);
    check!(s.npins == 2 && s.pins[0] == TOOL_CALLIGRAPHY && s.pins[1] == TOOL_MARKER);
    check!((s.tools[TOOL_FOUNTAIN.0 as usize].size_max_mm - 1.2).abs() < 1e-6);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "current_tool=9") && has_pins_line(&path, "draw_tool=9"));
    check!(has_pins_line(&path, "before_eraser=9") && has_pins_line(&path, "panel_tools=calligraphy,marker"));
    check!(has_pins_line(&path, "fountain.size_max_mm=1.2000"));
    let saved = read_file(&path).unwrap_or_default();
    let mut again = Settings::default();
    check!(settings_load(&mut again) == 0 && again.current_tool == TOOL_CALLIGRAPHY && again.npins == 2);
    check!(settings_save(&again) == 0 && read_file(&path).unwrap_or_default() == saved);
    for (pins, want) in [("marker,calligraphy,fountain", [TOOL_MARKER, TOOL_CALLIGRAPHY]), ("fountain,calligraphy,marker", [TOOL_CALLIGRAPHY, TOOL_MARKER])] {
        let s = load(&format!("panel_tools={pins}\n"));
        check!(s.npins == 2 && s.pins[..2] == want);
    }
    let s = load("settings_version=3\ncurrent_tool=5\npanel_tools=fountain\n");
    check!(s.current_tool == TOOL_CALLIGRAPHY && s.npins == 1 && s.pins[0] == TOOL_CALLIGRAPHY);
    let s = load("settings_version=6\ncurrent_tool=11\ndraw_tool=11\nbefore_eraser=11\npanel_tools=spray\n");
    check!(s.current_tool == TOOL_SPRAY && s.draw_tool == TOOL_SPRAY && s.before_eraser == TOOL_SPRAY.0);
    check!(s.npins == 1 && s.pins[0] == TOOL_SPRAY);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "current_tool=11") && has_pins_line(&path, "panel_tools=spray"));
    unlink(&path);
}

// Version 5's status bar moves run once, in a file before version 5: a file a 2.3 build saved at version 5 keeps the
// status bar off and medium through the version 6 upgrade (which then moves only its fineliner), and its first save is
// version 6 with them as they were. (Before #350 they were held back only by the upgrade's early return, so version 6
// would have run them again.)
fn version_5_moves_run_once() {
    let path = format!("{}/settings.ini", store_root());
    let load = |text: &str| {
        let mut s = Settings::default();
        check!(write_file_atomic(&path, text.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0);
        s
    };
    let s = load("settings_version=5\nstatus_on=0\nstatus_size=1\ncurrent_tool=6\n");
    check!(!s.status_on && s.status_size == 1 && s.current_tool == TOOL_INK_PEN && s.version == SETTINGS_VERSION);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_on=0") && has_pins_line(&path, "status_size=1"));
    check!(has_pins_line(&path, "settings_version=6") && has_pins_line(&path, "current_tool=10"));
    let mut t = Settings::default();
    check!(settings_load(&mut t) == 0 && !t.status_on && t.status_size == 1 && t.current_tool == TOOL_INK_PEN);
    // a file at version 4 still has them moved, and its fineliner too
    let s = load("settings_version=4\nstatus_on=0\nstatus_size=1\ncurrent_tool=6\n");
    check!(s.status_on && s.status_size == 0 && s.current_tool == TOOL_INK_PEN);
    unlink(&path);
}

// The fineliner moves at every load, not once (#350): a file at version 6 that names it as the pen in use, the tool
// button's pen, the pen before the eraser and a pin (2.3.0-beta.1 saves such a file over one 2.3.0-beta.2 wrote, keeping
// its settings_version) loads with the Ink pen in each, and its save says so; a second load of that save changes
// nothing, and saving it again writes the same file.
fn the_fineliner_moves_at_every_load() {
    let path = format!("{}/settings.ini", store_root());
    let text = "settings_version=6\ncurrent_tool=6\ndraw_tool=6\nbefore_eraser=6\npanel_tools=marker,fineliner\n";
    check!(write_file_atomic(&path, text.as_bytes()) == 0);
    let mut s = Settings::default();
    check!(settings_load(&mut s) == 0 && s.version == SETTINGS_VERSION);
    check!(s.current_tool == TOOL_INK_PEN && s.draw_tool == TOOL_INK_PEN && s.before_eraser == TOOL_INK_PEN.0);
    check!(s.npins == 2 && s.pins[0] == TOOL_MARKER && s.pins[1] == TOOL_INK_PEN);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "current_tool=10") && has_pins_line(&path, "draw_tool=10"));
    check!(has_pins_line(&path, "before_eraser=10") && has_pins_line(&path, "panel_tools=marker,inkpen"));
    let first = read_file(&path);
    check!(first.is_some());
    let mut t = Settings::default();
    check!(settings_load(&mut t) == 0 && t.current_tool == s.current_tool && t.draw_tool == s.draw_tool);
    check!(t.before_eraser == s.before_eraser && t.npins == s.npins && t.pins[..2] == s.pins[..2]);
    check!(settings_save(&t) == 0 && read_file(&path) == first);
    unlink(&path);
}

// A notebook's status bar on the first time 2.3 starts (#337): a file a Grimoire saved before version 5 (a
// settings_version of 1 to 4: 2.2 or earlier) that holds status_on=0, 2.2's clock and battery corner turned off, reads
// as on once, and its first save says so; an older file's retired status_mode=2 does not hide it again. Hide status
// bar inside Notebooks (status_in_notebooks) stays as the file has it. A file at version 5 keeps the off a tap on the
// bar saved, a fresh start has the bar on, and a file without settings_version keeps what it names.
fn status_bar_on_once_after_2_2() {
    let path = format!("{}/settings.ini", store_root());
    let file = include_str!("fixtures/settings_2_2_0.ini");
    check!(file.contains("\nsettings_version=4\n") && file.contains("\nstatus_on=1\n"));
    let load = |text: &str| {
        let mut s = Settings::default();
        check!(write_file_atomic(&path, text.as_bytes()) == 0);
        check!(settings_load(&mut s) == 0);
        s
    };
    let off = file.replace("\nstatus_on=1\n", "\nstatus_on=0\n");
    let s = load(&off);
    check!(s.status_on && s.status_in_notebooks && s.version == SETTINGS_VERSION);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_on=1") && has_pins_line(&path, "settings_version=6"));
    for v in 1..=4 {
        check!(load(&format!("settings_version={v}\nstatus_on=0\n")).status_on);
    }
    check!(load("settings_version=3\nstatus_mode=2\nstatus_on=0\n").status_on);
    let s = load(&format!("{off}status_in_notebooks=0\n"));
    check!(s.status_on && !s.status_in_notebooks);
    // after the update: a tap's off is kept, through a save and a load
    let mut s = load(&off);
    s.status_on = false;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_on=0") && has_pins_line(&path, "settings_version=6"));
    let mut t = Settings::default();
    check!(settings_load(&mut t) == 0 && !t.status_on && t.version == SETTINGS_VERSION);
    check!(!load(&off.replace("\nsettings_version=4\n", "\nsettings_version=5\n")).status_on);
    check!(!load("settings_version=5\nstatus_on=0\n").status_on);
    check!(!load("settings_version=6\nstatus_on=0\n").status_on);
    // a fresh start: on
    unlink(&path);
    let mut f = Settings::default();
    check!(settings_load(&mut f) != 0 && f.status_on && f.status_in_notebooks);
    // no settings_version: kept as written
    check!(!load("status_on=0\n").status_on);
    unlink(&path);
}

// What's new after every update (the owner's rule of 2026-11-05): due when a file a Grimoire saved
// names another version's notes as seen, whatever whatsnew_hide says (the 2.0.0 betas' box, read and
// written back as it was); not due for this version's, nor for a file without settings_version.
fn whatsnew_due_after_every_update() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    check!(write_file_atomic(&path, b"settings_version=3\nwhatsnew_seen=1.2.0\nwhatsnew_hide=1\n") == 0);
    check!(settings_load(&mut s) == 0 && s.whatsnew_due && s.whatsnew_hide && s.whatsnew_seen.as_str() == "1.2.0");
    check!(settings_save(&s) == 0 && has_pins_line(&path, "whatsnew_hide=1"));
    check!(write_file_atomic(&path, b"settings_version=3\nwhatsnew_seen=1.2.0\nwhatsnew_hide=0\n") == 0);
    check!(settings_load(&mut s) == 0 && s.whatsnew_due && !s.whatsnew_hide);
    let seen = format!("settings_version=3\nwhatsnew_seen={GRIMOIRE_VERSION}\nwhatsnew_hide=1\n");
    check!(write_file_atomic(&path, seen.as_bytes()) == 0);
    check!(settings_load(&mut s) == 0 && !s.whatsnew_due && s.whatsnew_hide);
    check!(write_file_atomic(&path, b"whatsnew_seen=1.2.0\n") == 0);
    check!(settings_load(&mut s) == 0 && !s.whatsnew_due && s.whatsnew_seen.as_str() == GRIMOIRE_VERSION);
}

fn status_corner_keys() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    // (small by default since 2.3, #329; medium from 2.0.0-rc.12)
    check!(s.status_on && s.status_size == 0 && s.status_corner == 0 && s.status_mode == 1);
    check!(
        settings_save(&s) == 0
            && has_pins_line(&path, "status_on=1")
            && has_pins_line(&path, "status_size=0")
    );
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(at("language=") < at("status_on=") && at("status_on=") < at("status_size="));
    s.status_on = true;
    s.status_size = 2;
    check!(
        settings_save(&s) == 0
            && has_pins_line(&path, "status_on=1")
            && has_pins_line(&path, "status_size=2")
    );
    check!(settings_load(&mut t) == 0 && t.status_on && t.status_size == 2);
    // a file with neither key: the defaults
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && t.status_on && t.status_size == 0);
    // a size past the range is the nearest, a third state is on; both go back as they were
    check!(write_file_atomic(&path, b"status_on=2\nstatus_size=7\n") == 0);
    check!(settings_load(&mut t) == 0 && t.status_on && t.status_size == 2);
    check!(
        settings_save(&t) == 0
            && has_pins_line(&path, "status_on=2")
            && has_pins_line(&path, "status_size=7")
    );
    // changed, they are written as they are
    t.status_size = 1;
    t.status_on = false;
    check!(
        settings_save(&t) == 0
            && has_pins_line(&path, "status_on=0")
            && has_pins_line(&path, "status_size=1")
    );
    check!(settings_load(&mut s) == 0 && !s.status_on && s.status_size == 1);
    unlink(&path);
}

// The gestures' keys (Index phase 1; Rust only): on, on, none and off without them, written after the
// clock corner's, clamped, a third state or a value past the range written back as it was until the
// setting changes. `upgraded` is memory only: an existing version 3 file without a gestures key.
fn gesture_keys() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    check!(s.gestures && s.landscape_fit && s.hints == 0 && !s.link_areas && !s.upgraded);
    check!(settings_save(&s) == 0);
    for l in ["gestures=1", "landscape_fit=1", "hints=0", "link_areas=0"] {
        check!(has_pins_line(&path, l));
    }
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(at("language=") < at("status_size=") && at("status_size=") < at("gestures="));
    check!(
        at("gestures=") < at("landscape_fit=")
            && at("landscape_fit=") < at("hints=")
            && at("hints=") < at("link_areas=")
    );
    check!(!text.windows(9).any(|w| w == b"upgraded="));
    s.gestures = false;
    s.landscape_fit = false;
    s.hints = 0x1c5;
    s.link_areas = true;
    check!(
        settings_save(&s) == 0
            && has_pins_line(&path, "gestures=0")
            && has_pins_line(&path, "hints=453")
    );
    check!(
        settings_load(&mut t) == 0
            && !t.gestures
            && !t.landscape_fit
            && t.hints == 453
            && t.link_areas
    );
    // a file with none of them: the defaults, and not an upgrade (it has no settings_version either)
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(
        settings_load(&mut t) == 0
            && t.gestures
            && t.landscape_fit
            && t.hints == 0
            && !t.link_areas
            && !t.upgraded
    );
    // hints is clamped to 0..i32::MAX; a third state of a switch is on; both go back as they were
    check!(
        write_file_atomic(
            &path,
            b"gestures=2\nlandscape_fit=0\nhints=-5\nlink_areas=3\n"
        ) == 0
    );
    check!(
        settings_load(&mut t) == 0
            && t.gestures
            && !t.landscape_fit
            && t.hints == 0
            && t.link_areas
    );
    check!(
        settings_save(&t) == 0
            && has_pins_line(&path, "gestures=2")
            && has_pins_line(&path, "hints=-5")
    );
    check!(has_pins_line(&path, "link_areas=3") && has_pins_line(&path, "landscape_fit=0"));
    // changed, they are written as they are
    t.hints = 64;
    t.gestures = false;
    check!(
        settings_save(&t) == 0
            && has_pins_line(&path, "hints=64")
            && has_pins_line(&path, "gestures=0")
    );
    // The clock corner's place (status_corner): the top left by default, written after link_areas, clamped to
    // 0..3 (a number past it is the nearest and goes back as it was), a third state not a thing for it.
    check!(s.status_corner == 0);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_corner=0"));
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(at("link_areas=") < at("status_corner="));
    s.status_corner = 3;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "status_corner=3"));
    check!(settings_load(&mut t) == 0 && t.status_corner == 3);
    check!(write_file_atomic(&path, b"status_corner=9\n") == 0);
    check!(settings_load(&mut t) == 0 && t.status_corner == 3);
    check!(settings_save(&t) == 0 && has_pins_line(&path, "status_corner=9"));
    check!(write_file_atomic(&path, b"status_corner=-2\n") == 0);
    check!(settings_load(&mut t) == 0 && t.status_corner == 0);
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && t.status_corner == 0);
    // The clock's 12-hour time (clock_12h, 2.1.0-beta.2): off by default, written right after status_corner,
    // read back; another value is on when it starts with a nonzero number and goes back as it was.
    settings_default(&mut s);
    check!(!s.clock_12h);
    check!(settings_save(&s) == 0 && has_pins_line(&path, "clock_12h=0"));
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(at("status_corner=") < at("clock_12h=") && at("clock_12h=") < at("rotation_lock="));
    s.clock_12h = true;
    check!(settings_save(&s) == 0 && has_pins_line(&path, "clock_12h=1"));
    check!(settings_load(&mut t) == 0 && t.clock_12h);
    check!(write_file_atomic(&path, b"clock_12h=7\n") == 0);
    check!(settings_load(&mut t) == 0 && t.clock_12h);
    check!(settings_save(&t) == 0 && has_pins_line(&path, "clock_12h=7"));
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && !t.clock_12h);
    // upgraded: version 3 exactly, a file that exists, no gestures key
    check!(write_file_atomic(&path, b"settings_version=3\ninvert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && t.upgraded);
    check!(write_file_atomic(&path, b"settings_version=3\ngestures=1\n") == 0);
    check!(settings_load(&mut t) == 0 && !t.upgraded);
    check!(write_file_atomic(&path, b"settings_version=2\ninvert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && !t.upgraded);
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && !t.upgraded);
    unlink(&path);
    check!(settings_load(&mut t) != 0 && !t.upgraded);
    // a file this build saved is not an upgrade the next time
    settings_default(&mut s);
    check!(settings_save(&s) == 0 && settings_load(&mut t) == 0 && !t.upgraded);
    unlink(&path);
}

// Rotation lock's settings.ini value is 0 (follow) or the locked orientation plus one.
fn rotation_lock_key() {
    let path = format!("{}/settings.ini", store_root());
    let mut s = Settings::default();
    let mut t = Settings::default();
    settings_default(&mut s);
    check!(
        s.rotation_lock == 0 && settings_save(&s) == 0 && has_pins_line(&path, "rotation_lock=0")
    );
    let text = read_file(&path).unwrap_or_default();
    let at = |k: &str| text.windows(k.len()).position(|w| w == k.as_bytes());
    check!(
        at("status_corner=") < at("rotation_lock=")
            && at("rotation_lock=") < at("gesture_new_page=")
    );
    s.rotation_lock = 4;
    check!(settings_save(&s) == 0 && settings_load(&mut t) == 0 && t.rotation_lock == 4);
    check!(write_file_atomic(&path, b"rotation_lock=7\n") == 0);
    check!(settings_load(&mut t) == 0 && t.rotation_lock == 4);
    check!(settings_save(&t) == 0 && has_pins_line(&path, "rotation_lock=7"));
    check!(write_file_atomic(&path, b"rotation_lock=-2\n") == 0);
    check!(settings_load(&mut t) == 0 && t.rotation_lock == 0);
    check!(write_file_atomic(&path, b"invert=1\n") == 0);
    check!(settings_load(&mut t) == 0 && t.rotation_lock == 0);
    unlink(&path);
}

// A damaged page is renamed aside, never overwritten by the blank shown in its place; an empty
// notebook.ini gets its page list back from the page files.
fn damage_is_kept() {
    let mut nb = NotebookInfo::default();
    check!(store_create("Fragile", "", PAPER_MEDIUM, &mut nb) == 0);
    check!(store_add_page(&mut nb, 1, PAPER_MEDIUM) == 0);
    check!(store_add_page(&mut nb, 2, PAPER_MEDIUM) == 0);
    let dir = format!("{}/notebooks/{}", root(), nb.id);
    let path = format!("{dir}/p2.qpg");
    check!(std::fs::write(&path, b"QPG1 this is not a page").is_ok());
    let mut p = None;
    check!(
        store_load_page(&nb, 1, 1860, 2480, &mut p) == 0
            && p.as_ref().is_some_and(|p| p.strokes.is_empty())
    );
    drop(p);
    check!(store_take_corrupt_count() == 1);
    check!(store_take_corrupt_count() == 0);
    check!(std::fs::metadata(&path).is_err()); // moved aside...
    let mut aside = 0;
    if let Ok(d) = std::fs::read_dir(&dir) {
        for e in d.flatten() {
            if e.file_name()
                .to_string_lossy()
                .starts_with("p2.qpg.damaged-")
            {
                aside += 1;
            }
        }
    }
    check!(aside == 1); // ...not deleted

    let path = format!("{dir}/notebook.ini");
    let _ = std::fs::write(&path, b""); // truncated to nothing
    let mut back = NotebookInfo::default();
    check!(store_load_info(nb.id.as_str(), &mut back) == 0);
    check!(back.npages() == 2 && back.page_ids[0] == 1 && back.page_ids[1] == 3);
    // p2 is set aside
}

static PUMPS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
fn pumped() {
    PUMPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

// The editor's pumped reader (a peek reads a page while the pens are read): the same page as store_load_page
// reads, stroke for stroke, calling work_pump() at least once per 256 strokes as it goes, where the plain
// reader never does; a damaged file is set aside by either, and counted.
fn a_pumped_load_is_the_same_page_and_pumps() {
    let mut nb = NotebookInfo::default();
    check!(store_create("Peek", "", PAPER_MEDIUM, &mut nb) == 0);
    check!(store_add_page(&mut nb, 1, PAPER_MEDIUM) == 0);
    let mut p = None;
    check!(store_load_page(&nb, 0, 1860, 2480, &mut p) == 0);
    let mut pg = p.unwrap();
    for i in 0..700 {
        page_add(
            &mut pg,
            squiggle(
                if i % 2 == 0 {
                    TOOL_PENCIL
                } else {
                    TOOL_BALLPOINT
                },
                100.0 + (i % 40) as f32 * 50.0,
            ),
        );
    }
    check!(store_save_page(&nb, 0, &pg) == 0);
    let (mut plain, mut pump) = (None, None);
    PUMPS.store(0, std::sync::atomic::Ordering::Relaxed);
    work_pump_set(Some(pumped));
    check!(store_load_page(&nb, 0, 1860, 2480, &mut plain) == 0);
    let after_plain = PUMPS.load(std::sync::atomic::Ordering::Relaxed);
    check!(store_load_page_pumped(&nb, 0, 1860, 2480, &mut pump) == 0);
    let after_pumped = PUMPS.load(std::sync::atomic::Ordering::Relaxed);
    work_pump_set(None);
    check!(after_plain == 0 && after_pumped - after_plain >= 700 / 256);
    let (a, b) = (plain.unwrap(), pump.unwrap());
    check!(
        a.strokes.len() == 700
            && b.strokes.len() == 700
            && a.paper == b.paper
            && a.w == b.w
            && a.h == b.h
            && a.readonly == b.readonly
    );
    for i in 0..a.strokes.len() {
        let (x, y) = (&a.strokes[i], &b.strokes[i]);
        check!(
            x.tool == y.tool && x.seed == y.seed && x.pts.len() == y.pts.len() && x.bbox == y.bbox
        );
        check!(
            x.pts[0].x == y.pts[0].x
                && x.pts[49].y == y.pts[49].y
                && x.pts[25].pressure == y.pts[25].pressure
        );
    }
    // a damaged file: the pumped reader sets it aside as an open does, and a blank page takes its place
    let dir = format!("{}/notebooks/{}", root(), nb.id);
    check!(std::fs::write(format!("{dir}/p2.qpg"), b"QPG1 this is not a page").is_ok());
    store_take_corrupt_count();
    let mut q = None;
    check!(
        store_load_page_pumped(&nb, 1, 1860, 2480, &mut q) == 0
            && q.as_ref().is_some_and(|q| q.strokes.is_empty())
    );
    check!(store_take_corrupt_count() == 1 && std::fs::metadata(format!("{dir}/p2.qpg")).is_err());
    // out of range: nothing, as store_load_page
    check!(store_load_page_pumped(&nb, 9, 1860, 2480, &mut q) == -1 && q.is_none());
}

// Folders sort by their letters, accents or not: an accented first letter sorts with its base
// letter, not after Z (the keyboard types accents).
fn folders_sort_with_accents() {
    let names = [
        "Zoología",
        "Álgebra",
        "Arte",
        "Études",
        "school",
        "Straße",
        "Strasse",
        "Łódź",
        "Lapiz",
        "e\u{301}poca",
    ];
    for n in names.iter() {
        check!(store_add_folder(n) == 0);
    }
    let mut fs: Vec<String> = Vec::new();
    check!(store_list_folders(&mut fs) == 0);
    // (ß sorts as ss; equal letters, the bytes decide: "Strasse" before "Straße"; a decomposed
    // e-acute sorts as e.)
    let want = [
        "Álgebra",
        "Arte",
        "e\u{301}poca",
        "Études",
        "Lapiz",
        "Łódź",
        "school",
        "Strasse",
        "Straße",
        "Zoología",
    ];
    let mut at = 0;
    for i in 0..fs.len() {
        if at >= want.len() {
            break;
        }
        if fs[i] == want[at] {
            at += 1;
        } else {
            for k in 0..want.len() {
                if fs[i] == want[k] {
                    eprintln!("  folder {}: {} (wanted {})", i, fs[i], want[at]);
                }
            }
        }
    }
    check!(at == want.len()); // all of them, in this order
    for n in names.iter() {
        store_remove_folder(n);
    }
}

fn folder_named_like_a_comment() {
    check!(store_add_folder("#1") == 0);
    let mut fs: Vec<String> = Vec::new();
    check!(store_list_folders(&mut fs) == 0);
    let mut found = false;
    for f in &fs {
        found |= f == "#1";
    }
    check!(found);
}

fn safe_names() {
    let mut out = String::new();
    export_safe_name("a/b:c?", &mut out, 64);
    check!(out == "a_b_c_");
    export_safe_name("  ..  ", &mut out, 64);
    check!(out == "Untitled");
}

fn empty_mirror_folder_cleanup() {
    use std::os::unix::fs::symlink;
    let mirror = format!("{}/prune-mirror", root());
    check!(mkdir_p(&mirror) == 0);
    let mut path = format!("{mirror}/Gone");
    check!(mkdir_p(&path) == 0 && store_add_folder("Gone") == 0);
    check!(export_mirror_prune_folder("Gone", &mirror) == 0 && exists(&path));
    check!(store_remove_folder("Gone") == 0);
    check!(export_mirror_prune_folder("Gone", &mirror) == 1 && !exists(&path));
    check!(export_mirror_prune_folder("", &mirror) == 0 && exists(&mirror));
    // Different logical names can share the same sanitized directory.
    path = format!("{mirror}/Shared_Name");
    check!(mkdir_p(&path) == 0 && store_add_folder("Shared:Name") == 0);
    check!(export_mirror_prune_folder("Shared/Name", &mirror) == 0 && exists(&path));
    check!(store_remove_folder("Shared:Name") == 0);
    check!(export_mirror_prune_folder("Shared/Name", &mirror) == 1);
    // Files and KOReader's nested sidecars are never removed recursively.
    path = format!("{mirror}/Kept/book.sdr");
    check!(mkdir_p(&path) == 0);
    check!(export_mirror_prune_folder("Kept", &mirror) == 0 && exists(&path));
    path = format!("{mirror}/Kept/notes.txt");
    check!(write_file_atomic(&path, b"keep") == 0);
    check!(export_mirror_prune_folder("Kept", &mirror) == 0 && exists(&path));
    // No following either a candidate directory symlink or a symlink mirror root.
    let outside = format!("{}/outside", root());
    check!(mkdir_p(&outside) == 0);
    let mut link = format!("{mirror}/Link");
    let absolute_outside = std::fs::canonicalize(&outside);
    check!(absolute_outside.is_ok());
    check!(absolute_outside
        .as_ref()
        .is_ok_and(|a| symlink(a, &link).is_ok()));
    check!(export_mirror_prune_folder("Link", &mirror) == 0 && exists(&outside));
    check!(std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()));
    path = format!("{mirror}/Empty");
    check!(mkdir_p(&path) == 0);
    link = format!("{}/mirror-link", root());
    let absolute_mirror = std::fs::canonicalize(&mirror);
    check!(absolute_mirror.is_ok());
    check!(absolute_mirror
        .as_ref()
        .is_ok_and(|a| symlink(a, &link).is_ok()));
    check!(export_mirror_prune_folder("Empty", &link) == -1 && exists(&path));
    check!(export_mirror_prune_folder("../outside", &mirror) == 0 && exists(&outside));
    // A remaining logical folder may refer to the candidate through an alias.
    path = format!("{mirror}/AliasTarget");
    check!(mkdir_p(&path) == 0);
    let absolute_target = std::fs::canonicalize(&path);
    check!(absolute_target.is_ok());
    link = format!("{mirror}/Alias");
    check!(absolute_target
        .as_ref()
        .is_ok_and(|a| symlink(a, &link).is_ok()));
    check!(store_add_folder("Alias") == 0);
    check!(export_mirror_prune_folder("AliasTarget", &mirror) == 0 && exists(&path));
    check!(store_remove_folder("Alias") == 0);
    check!(export_mirror_prune_folder("AliasTarget", &mirror) == 1);
}

#[test]
fn test_store() {
    let r = format!("{}/store-{}", tl_tmp(), std::process::id());
    let _ = ROOT.set(r.clone());
    let _ = std::fs::remove_dir_all(&r);
    check!(store_init(&r) == 0);
    run!(notebooks);
    run!(buffer_failure_stays_failed);
    run!(new_page_after_a_document_page);
    run!(copy_pages_keeps_bytes_and_order);
    run!(copy_and_insert_fail_without_changing_the_page_list);
    run!(fuzz_deserialize);
    run!(custom_music_paper_roundtrip);
    run!(settings_roundtrip);
    run!(recent_apps_roundtrip);
    run!(installed_package_recents);
    run!(settings_upgrade_keeps_tweaks);
    run!(settings_upgrade_ballpoint_smoothing);
    run!(settings_upgrade_quick_size_pairs);
    run!(pen_defaults_from_device);
    run!(panel_tools);
    run!(saved_pens);
    run!(saved_pen_holds_the_shader);
    run!(saved_spray_applies_its_pattern);
    run!(before_eraser);
    run!(status_corner_keys);
    run!(shape_preferences_and_retired_bar_migration);
    run!(shape_corner_key);
    run!(font_key);
    run!(files_keys);
    run!(home_key);
    run!(pdf_gamma_key);
    run!(ink_edges_key);
    run!(fresh_settings_are_solid_and_small);
    run!(ink_edges_saved_only_at_smooth);
    run!(settings_from_2_2_are_solid_and_small);
    run!(status_bar_on_once_after_2_2);
    run!(the_fineliner_moves_to_the_ink_pen);
    run!(the_fountain_pen_moves_to_the_calligraphy_pen);
    run!(an_untouched_marker_gets_real_ink);
    run!(the_spray_pattern_is_kept_by_name);
    run!(the_highlighters_tip_is_kept);
    run!(link_on_key);
    run!(version_5_moves_run_once);
    run!(the_fineliner_moves_at_every_load);
    run!(whatsnew_due_after_every_update);
    run!(gesture_keys);
    run!(rotation_lock_key);
    run!(safe_names);
    run!(empty_mirror_folder_cleanup);
    run!(damage_is_kept);
    run!(a_pumped_load_is_the_same_page_and_pumps);
    run!(folder_named_like_a_comment);
    run!(folders_sort_with_accents);
    let _ = std::fs::remove_dir_all(&r);
    done();
}

//! The Kindle notebook import's memory (issue #467): a large notebook imports holding about one copy of its
//! file, not several. A notebook is made here as the Scribe writes one (rust/src/nbk.rs reads it: a SQLite
//! database of Ion fragments, in Amazon's fingerprint wrapping), imported as the import child does it, and every
//! byte the import asks of the allocator is counted. The counting allocator is this test binary's own, so the
//! numbers are exact and the same on any system; its own binary, so nothing else a test did weighs on them.
//!
//! And what the reading costs when the file is not as the Scribe writes it: small notebooks made here, each
//! changed where one of the reader's guards looks, are refused at once.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(n: usize) {
    let now = LIVE.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: every call goes to the system allocator as it came; the counters are only added to and read.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            grew(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            // (counted as a block that moves: the new one is there before the old one goes)
            grew(n);
            LIVE.fetch_sub(l.size(), Relaxed);
        }
        q
    }
}

mod nbkfix;
use nbkfix::*;

#[global_allocator]
static COUNTING: Counting = Counting;

/// One test at a time: the counters are the whole process's.
static ONE: Mutex<()> = Mutex::new(());

/// The most the import may hold at once, as a multiple of the file's size: the file once (its fingerprint
/// records taken out in place), the index of its fragments, and one page (its fragments read, its ink, the page
/// written, and its layout's picture). A second whole copy of the file, or every page's ink at once, goes over it.
/// Measured (2026-12-10) on the notebook made below: 1.59 times its size, 8.43 before issue #467; on a real notebook
/// of 98 MB and 185 pages, 1.28 times, 5.63 before. Both the same with their pages' layouts drawn (issue #480).
const MAX_TIMES_FILE: f64 = 2.0;

/// The bytes asked of the allocator and not given back, at their peak while f runs, over what was held before.
fn peak_of<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let base = LIVE.load(Relaxed);
    PEAK.store(base, Relaxed);
    let r = f();
    (r, PEAK.load(Relaxed) - base)
}


// A notebook made here reads page for page as it was written: its reading order, its stories found by id and by
// the name they carry, the deltas over the fragments they replace, and nothing of its template pages.
#[test]
fn a_made_notebook_reads_as_it_was_written() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (file, expect) = notebook(&Plan { pages: 6, stories_per_page: 2, strokes_per_story: 5, layouts: true }, 0x4E42_4B01);
    let nb = grimoire::nbk::nbk_notebook(&file).expect("the notebook reads");
    assert_eq!(nb.pages.len(), expect.pages);
    assert_eq!(nb.pages.iter().map(|p| p.strokes.len()).collect::<Vec<_>>(), expect.strokes_by_page);
    assert_eq!(nb.points, expect.points);
    assert_eq!(digest_of(&nb), expect.digest, "every stroke's points, pressure, thickness and brush");
}

/// A fresh data root with an import folder holding the `nbk` that `put` writes there; the import of that folder,
/// as the import child runs it, with the most it held at once. Returns the import's result, its peak, the folder
/// and the temporary directory (for the caller to remove).
fn import_measured(name: &str, put: impl FnOnce(&std::path::Path)) -> (i32, usize, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tmp_root(name);
    let root = tmp.join("grimoire");
    let folder = root.join("import").join("A large Kindle notebook");
    std::fs::create_dir_all(&folder).unwrap();
    put(&folder.join("nbk"));
    assert_eq!(grimoire::prelude::store_init(root.to_str().unwrap()), 0);
    grimoire::prelude::store_set_device(300.0, 1860, 2480);
    let (rc, peak) = peak_of(|| grimoire::bgwork_template::bg_import_folder(folder.to_str().unwrap(), 300.0));
    (rc, peak, folder, tmp)
}

fn check_bound(peak: usize, size: usize) {
    let times = peak as f64 / size as f64;
    eprintln!("a notebook of {size} bytes: the import held at most {peak} bytes at once, {times:.2} times the file");
    assert!(times <= MAX_TIMES_FILE, "the import held {peak} bytes at once, {times:.2} times its {size}-byte file (at most {MAX_TIMES_FILE})");
}

// A large notebook imports, as the import child does it, holding at most MAX_TIMES_FILE times its file.
#[test]
fn a_large_notebook_imports_within_a_bound_of_its_size() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (file, expect) = notebook(&Plan { pages: 64, stories_per_page: 2, strokes_per_story: 120, layouts: true }, 0x4E42_4B02);
    let size = file.len();
    let nb = grimoire::nbk::nbk_notebook(&file).expect("the notebook reads");
    assert_eq!(digest_of(&nb), expect.digest);
    drop(nb);

    let (rc, peak, folder, tmp) = import_measured("grimoire-nbk-memory", |nbk| std::fs::write(nbk, &file).unwrap());
    drop(file);
    assert_eq!(rc, 0, "the notebook imports");
    check_bound(peak, size);

    let mut list = Vec::new();
    grimoire::prelude::store_list(&mut list);
    assert_eq!(list.len(), 1);
    let nb = &list[0];
    assert_eq!(nb.npages() as usize, expect.pages);
    for (i, &want) in expect.strokes_by_page.iter().enumerate() {
        let mut page: Option<Box<grimoire::prelude::Page>> = None;
        assert_eq!(grimoire::prelude::store_load_page(nb, i as i32, nb.page_w, nb.page_h, &mut page), 0);
        assert_eq!(page.expect("the page reads").strokes.len(), want, "page {}'s strokes", i + 1);
    }
    assert!(!folder.exists(), "the folder moved to import/done");
    let _ = std::fs::remove_dir_all(&tmp);
}

// The same bound on a real notebook. The sample is not part of the repository (it is someone's writing):
// NBK_SAMPLE names one for a local run, as for test_nbk.rs.
#[test]
fn a_real_kindle_notebook_imports_within_the_bound() {
    let Ok(path) = std::env::var("NBK_SAMPLE") else { return };
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let size = std::fs::metadata(&path).expect("the sample is there").len() as usize;
    let (rc, peak, _, tmp) = import_measured("grimoire-nbk-memory-sample", |nbk| {
        std::fs::copy(&path, nbk).unwrap();
    });
    assert_eq!(rc, 0, "the notebook imports");
    check_bound(peak, size);
    let _ = std::fs::remove_dir_all(&tmp);
}

// ---- crafted files: the reader's guards ----

/// What reading the notebook in `db` gives, and how long it took (each crafted file here is refused in
/// milliseconds; without its guard, it takes from seconds to longer than anyone waits).
fn read_timed(db: &[u8]) -> (Result<grimoire::nbk::NbkNotebook, &'static str>, std::time::Duration) {
    let file = fingerprint(db);
    let t = std::time::Instant::now();
    let r = grimoire::nbk::nbk_notebook(&file);
    let took = t.elapsed();
    eprintln!("read in {took:?}: {}", r.as_ref().map_or_else(|e| e.to_string(), |nb| format!("{} page(s)", nb.pages.len())));
    (r, took)
}

/// A page naming one story, and the story: the notebook's fragments for the tests below.
fn one_page(story_value: Vec<u8>) -> Vec<(&'static str, u32, Vec<u8>)> {
    vec![("p", 260, page_value(&[names("s")])), ("s", 259, story_value)]
}

// A table's rows each have bytes of their own in the file: rows that claim more in all than the file holds (cells
// sharing their bytes) are not read, before any of them is copied.
#[test]
fn a_table_whose_rows_claim_more_than_the_file_holds_does_not_read() {
    let (mut db, root) = small_notebook(&one_page(story("s", &[], None)), &["p"]);
    assert_eq!(read_timed(&db).0.map(|nb| nb.pages.len()), Ok(1));
    // (its rows as they were, and the first row's cell named again and again after them)
    let leaf = page_mut(&mut db, root);
    assert_eq!(leaf[0], 0x0D, "the table is one leaf page");
    let (had, first) = (be16(leaf, 3), [leaf[8], leaf[9]]);
    let n = had + 1300;
    assert!(8 + 2 * n < be16(leaf, 5), "the pointers stay off the cells");
    leaf[3..5].copy_from_slice(&(n as u16).to_be_bytes());
    for i in had..n {
        leaf[8 + 2 * i..10 + 2 * i].copy_from_slice(&first);
    }
    assert_eq!(read_timed(&db).0.err(), Some("its fragments do not read"));
}

// A table's walk visits each page once: an overflow chain that comes back to a page it has been through is not
// read.
#[test]
fn an_overflow_chain_that_comes_back_does_not_read() {
    let long = ion::structure(&[(176, ion::string("s")), (146, ion::list(&[])), (local("nmdl.pressure"), ion::blob(&vec![7; 5 * sqlite::PAGE]))]);
    let mut frags = one_page(long);
    frags.reverse(); // (the long story first: its overflow pages are the file's first after page 1)
    let (mut db, _) = small_notebook(&frags, &["p"]);
    assert_eq!(read_timed(&db).0.map(|nb| nb.pages.len()), Ok(1));
    let first = page_mut(&mut db, 2);
    assert_eq!(first[..4], 3u32.to_be_bytes(), "page 2 is the story's first overflow page");
    first[..4].copy_from_slice(&2u32.to_be_bytes());
    assert_eq!(read_timed(&db).0.err(), Some("its fragments do not read"));
}

// The same for the table's B-tree: one whose interior page reaches a page a second time is not read.
#[test]
fn a_table_that_reaches_a_page_twice_does_not_read() {
    let ids: Vec<String> = (0..5).map(|k| format!("pad-{k}")).collect();
    let mut frags = one_page(story("s", &[], None));
    for id in &ids {
        frags.push((id.as_str(), 259, ion::structure(&[(176, ion::string(id)), (local("nmdl.pressure"), ion::blob(&[1; 1500]))])));
    }
    let (mut db, root) = small_notebook(&frags, &["p"]);
    assert_eq!(read_timed(&db).0.map(|nb| nb.pages.len()), Ok(1));
    // (its children as they were, and its first child named once more after them)
    let top = page_mut(&mut db, root);
    assert_eq!(top[0], 0x05, "the table's root is an interior page");
    let (had, first) = (be16(top, 3), [top[12], top[13]]);
    assert!(12 + 2 * (had + 1) < be16(top, 5), "the pointers stay off the cells");
    top[3..5].copy_from_slice(&(had as u16 + 1).to_be_bytes());
    top[12 + 2 * had..14 + 2 * had].copy_from_slice(&first);
    assert_eq!(read_timed(&db).0.err(), Some("its fragments do not read"));
}

// A page's walk through the stories it names has a budget: stories that name one another over and over use it up,
// and the notebook is not read (nor imported).
#[test]
fn stories_that_name_one_another_use_up_the_page_budget() {
    let again: Vec<Vec<u8>> = (0..16).map(|_| names("s")).collect();
    let (db, _) = small_notebook(&one_page(story("s", &again, None)), &["p"]);
    assert_eq!(read_timed(&db).0.err(), Some(grimoire::nbk::NBK_OVER_BUDGET));

    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let file = fingerprint(&db);
    let (rc, _, folder, tmp) = import_measured("grimoire-nbk-budget", |nbk| std::fs::write(nbk, &file).unwrap());
    assert_ne!(rc, 0, "the notebook is not imported");
    let mut list = Vec::new();
    grimoire::prelude::store_list(&mut list);
    assert!(list.is_empty(), "no notebook is made");
    assert!(folder.exists(), "the folder stays");
    let _ = std::fs::remove_dir_all(&tmp);
}

// And all the pages together have a budget, a multiple of the file: pages that each read one large story again
// use it up.
#[test]
fn pages_that_read_one_story_again_and_again_use_up_the_notebook_budget() {
    let large = ion::structure(&[(176, ion::string("s")), (146, ion::list(&[])), (local("nmdl.pressure"), ion::blob(&vec![7; 1 << 20]))]);
    let ids: Vec<String> = (0..80).map(|k| format!("p{k}")).collect();
    let mut frags: Vec<(&str, u32, Vec<u8>)> = ids.iter().map(|id| (id.as_str(), 260, page_value(&[names("s")]))).collect();
    frags.push(("s", 259, large));
    let order: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (db, _) = small_notebook(&frags, &order[..40]);
    assert_eq!(read_timed(&db).0.map(|nb| nb.pages.len()), Ok(40), "40 pages read it 40 times: within the budget");
    let (db, _) = small_notebook(&frags, &order);
    assert_eq!(read_timed(&db).0.err(), Some(grimoire::nbk::NBK_OVER_BUDGET));
}

// An Ion value takes far more memory than its bytes (a one-byte int is a value of tens of bytes, in a list that
// grows), so a fragment is read against what reading it may cost and stops there: a story of four million
// one-byte values reads in a bound of its size, not some thirty times it.
#[test]
fn a_story_of_many_small_values_reads_within_a_bound() {
    let n = 4_000_000;
    let many = ion::structure(&[(176, ion::string("s")), (146, ion::list(&[])), (local("nmdl.pressure"), ion::list(&vec![ion::int(0); n]))]);
    let (db, _) = small_notebook(&one_page(many), &["p"]);
    assert!(db.len() >= n && db.len() < n + (1 << 20));
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let ((r, took), peak) = peak_of(|| read_timed(&db));
    let times = peak as f64 / db.len() as f64;
    eprintln!("a story of {n} values in a file of {} bytes: read holding at most {peak} bytes, {times:.1} times the file", db.len());
    assert_eq!(r.map(|nb| nb.pages.iter().map(|p| p.strokes.len()).sum::<usize>()), Ok(0), "the story is not had: no ink");
    assert!(times < 12.0, "{times:.1} times the file");
    assert!(took.as_secs_f64() < 5.0);
}

// An Ion value nested past the reader's limit (64) does not read, however deep it goes (the reader recurses, and
// would run out of stack): here a page nested a hundred thousand lists deep is no page.
#[test]
fn an_ion_value_nested_past_the_limit_does_not_read() {
    // lists in lists, each header claiming the rest of the value: L=14 and a three-byte VarUInt
    let nested = |n: usize| {
        let mut out = Vec::with_capacity(4 * n);
        for i in 0..n {
            let rest = 4 * (n - i - 1);
            out.extend_from_slice(&[0xBE, (rest >> 14) as u8 & 0x7F, (rest >> 7) as u8 & 0x7F, 0x80 | (rest as u8 & 0x7F)]);
        }
        out
    };
    let deep_page = |n: usize| vec![("p", 260, page_value(&[nested(n), names("s")])), ("s", 259, story("s", &[], None))];
    let (db, _) = small_notebook(&deep_page(50), &["p"]);
    assert_eq!(read_timed(&db).0.map(|nb| nb.pages.len()), Ok(1), "50 deep reads");
    let (db, _) = small_notebook(&deep_page(100_000), &["p"]);
    assert_eq!(read_timed(&db).0.err(), Some("it holds no pages"));
}

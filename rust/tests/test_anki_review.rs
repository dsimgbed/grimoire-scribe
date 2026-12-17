// test_anki_review.rs: the review's session notebook (editor/anki.rs `anki_session_notebook`): one page, whatever the
// owner's copy grew to (two-finger page turns once added pages to it). The rest of review mode (Back, the band, the
// reading history) is the zz_anki_back and zz_anki_review scenarios.
mod testlib;
use grimoire::anki_decks::anki_cache_get;
use grimoire::editor::anki_session_notebook;
use grimoire::prelude::*;
use std::path::PathBuf;
use testlib::*;

fn session_notebook_keeps_one_page() {
    let root = PathBuf::from(tl_tmp()).join(format!("anki-review-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    check!(store_init(root.to_str().unwrap()) == 0);
    store_set_device(300.0, 600, 800);

    let id = anki_session_notebook().unwrap();
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.npages() == 1);
    let first = nb.page_ids[0];
    check!(anki_cache_get("notebook").as_deref() == Some(id.as_str()));

    // the owner's notebook grew to three pages
    check!(store_add_page(&mut nb, 1, PAPER_BLANK) == 0);
    check!(store_add_page(&mut nb, 2, PAPER_BLANK) == 0);
    check!(nb.npages() == 3);

    // the next review start trims it back: the same notebook, its first page
    let again = anki_session_notebook().unwrap();
    check!(again == id);
    let mut nb = NotebookInfo::default();
    check!(store_load_info(&id, &mut nb) == 0);
    check!(nb.npages() == 1);
    check!(nb.page_ids[0] == first);
}

#[test]
fn test_anki_review() {
    run!(session_notebook_keeps_one_page);
    done();
}

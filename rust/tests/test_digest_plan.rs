//! Book digest chapter planning: links, names, the PDF outline, a smart split, chunks (pure).

mod testlib;
use grimoire::digest_plan::*;
use grimoire::nav::NavLink;
use grimoire::util::Rect;
use testlib::*;

fn pages(n: u32) -> (Vec<u32>, Vec<bool>, Vec<bool>) {
    ((1..=n).collect(), vec![true; n as usize], vec![false; n as usize])
}

fn link(pid: u32, target: &str, area: Option<Rect>) -> NavLink {
    let mut l = NavLink { pid, ..Default::default() };
    l.target.set(target);
    if let Some(r) = area {
        l.area = r;
        l.has_area = true;
    }
    l
}

type Row = (u32, u32, String, &'static str);

fn rows(chs: &[Chapter]) -> Vec<Row> {
    chs.iter().map(|c| (c.first, c.last, c.title.clone(), c.source.as_str())).collect()
}

fn expected(rows: &[(&u32, &u32, &str, &'static str)]) -> Vec<Row> {
    rows.iter().map(|&(f, l, t, s)| (*f, *l, t.to_string(), s)).collect()
}

fn links_contents_page_wins_over_names() {
    let (ids, doc, skip) = pages(100);
    let names = vec![(11u32, "Name A".to_string()), (51, "Name B".to_string()), (91, "Name C".to_string())];
    let links = vec![
        link(2, "p21", Some(Rect::new(10, 20, 30, 40))),
        link(2, "p41", None),
        link(2, "p61", None),
    ];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &links,
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    let chs = plan_chapters(&input);
    check!(rows(&chs) == expected(&[
        (&1, &20, "Front matter", "links"),
        (&21, &40, "p.21", "links"),
        (&41, &60, "p.41", "links"),
        (&61, &100, "p.61", "links"),
    ]));
    check!(chs[1].start_page_id == 21 && chs[2].start_page_id == 41 && chs[3].start_page_id == 61);
    check!(chs[1].title_ink == Some((2, Rect::new(10, 20, 30, 40))));
    check!(chs[0].title_ink.is_none() && chs[2].title_ink.is_none());
}

fn links_contents_spans_two_pages() {
    let (ids, doc, skip) = pages(100);
    let links = vec![
        link(2, "p21", None), link(2, "p41", None), link(2, "p61", None), link(2, "index", None),
        link(3, "p81", None), link(3, "p91", None), link(3, "p95", None),
        // A separate 3-link group loses to the 6-link two-page group.
        link(97, "p5", None), link(97, "p25", None), link(97, "p45", None),
    ];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &[], links: &links,
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Front matter", "links"),
        (&21, &40, "p.21", "links"),
        (&41, &60, "p.41", "links"),
        (&61, &80, "p.61", "links"),
        (&81, &90, "p.81", "links"),
        (&91, &94, "p.91", "links"),
        (&95, &100, "p.95", "links"),
    ]));
}

fn two_links_is_not_contents_page() {
    let (ids, doc, skip) = pages(60);
    let links = vec![link(2, "p21", None), link(2, "p41", None)];
    let names = vec![(21u32, "A".to_string()), (41, "B".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &links,
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Front matter", "names"),
        (&21, &40, "A", "names"),
        (&41, &60, "B", "names"),
    ]));
}

fn cross_notebook_links_ignored() {
    let (ids, doc, skip) = pages(60);
    let links = vec![
        link(2, "n:other:p21", None), link(2, "n:other:p41", None),
        link(2, "n:other:p51", None), link(2, "p21", None),
    ];
    let names = vec![(21u32, "A".to_string()), (41, "B".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &links,
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Front matter", "names"),
        (&21, &40, "A", "names"),
        (&41, &60, "B", "names"),
    ]));
}

fn names_beat_outline() {
    let (ids, doc, skip) = pages(60);
    let names = vec![(21u32, "My name".to_string()), (41, "My second".to_string())];
    let outline = vec![
        (11u32, "Import One".to_string()), (31, "Import Two".to_string()), (51, "Import Three".to_string()),
    ];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: Some(&outline), split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Front matter", "names"),
        (&21, &40, "My name", "names"),
        (&41, &60, "My second", "names"),
    ]));
}

fn import_names_detected_by_outline_match() {
    let names = vec![
        (21u32, "Chapter One".to_string()), (41u32, "chapter one".to_string()),
        (51u32, "My chapter".to_string()), (61u32, "Different".to_string()),
    ];
    let outline = vec![
        (21u32, "Chapter One".to_string()), (41u32, "Chapter One".to_string()),
        (51u32, "Other Title".to_string()),
    ];
    let kept = user_names(&names, &|pid| Some(pid), Some(&outline));
    check!(kept == vec![(51u32, "My chapter".to_string()), (61u32, "Different".to_string())]);
    let (ids, doc, skip) = pages(80);
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &kept, links: &[],
        outline: Some(&outline), split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &50, "Front matter", "names"),
        (&51, &60, "My chapter", "names"),
        (&61, &80, "Different", "names"),
    ]));
}

fn no_pdf_all_names_are_users() {
    let names = vec![(21u32, "A".to_string()), (41u32, "B".to_string())];
    check!(user_names(&names, &|pid| Some(pid), None) == names);
    let (ids, doc, skip) = pages(60);
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Front matter", "names"),
        (&21, &40, "A", "names"),
        (&41, &60, "B", "names"),
    ]));
}

fn outline_merges_under_8_pages() {
    let (ids, doc, skip) = pages(100);
    let outline = vec![
        (11u32, "Eleven".to_string()), (15, "Fifteen".to_string()), (30, "Thirty".to_string()),
        (32, "Thirty Two".to_string()), (60, "Sixty".to_string()),
    ];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &[], links: &[],
        outline: Some(&outline), split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &10, "Front matter", "outline"),
        (&11, &31, "Fifteen", "outline"),
        (&32, &59, "Thirty Two", "outline"),
        (&60, &100, "Sixty", "outline"),
    ]));
}

fn unfiltered_names_merge_like_the_outline() {
    // The PDF could not be found, so the import's own names cannot be told from the reader's: they are the
    // outline's sub-sections, and the short ones merge as the Outline source does, so the ranges match what
    // the outline gives once the PDF is found again.
    let (ids, doc, skip) = pages(100);
    let names = vec![
        (11u32, "Eleven".to_string()), (15, "Fifteen".to_string()), (30, "Thirty".to_string()),
        (32, "Thirty Two".to_string()), (60, "Sixty".to_string()),
    ];
    let mut input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: true,
    };
    let merged = rows(&plan_chapters(&input));
    check!(merged == expected(&[
        (&1, &10, "Front matter", "names"),
        (&11, &31, "Fifteen", "names"),
        (&32, &59, "Thirty Two", "names"),
        (&60, &100, "Sixty", "names"),
    ]));
    // the same book with the outline found: same ranges and titles
    let outline = names.clone();
    input.outline = Some(&outline);
    input.names = &[];
    input.names_unfiltered = false;
    let by_outline: Vec<(u32, u32, String)> = plan_chapters(&input).iter().map(|c| (c.first, c.last, c.title.clone())).collect();
    check!(by_outline == merged.iter().map(|r| (r.0, r.1, r.2.clone())).collect::<Vec<_>>());
    // names known to be the reader's (the PDF was found and filtered them) are not merged
    input.outline = None;
    input.names = &names;
    check!(plan_chapters(&input).len() == 6);
}

fn chapter_over_60_split_in_parts() {
    let (ids, doc, skip) = pages(150);
    let names = vec![(61u32, "Long chapter".to_string()), (141, "End".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    let chs = plan_chapters(&input);
    check!(rows(&chs) == expected(&[
        (&1, &60, "Front matter", "names"),
        (&61, &100, "Long chapter (1/2)", "names"),
        (&101, &140, "Long chapter (2/2)", "names"),
        (&141, &150, "End", "names"),
    ]));
    check!(chs[1].start_page_id == 61 && chs[2].start_page_id == 101);
}

fn front_matter_before_first_start() {
    let (ids, doc, skip) = pages(100);
    let names = vec![(31u32, "Chapter".to_string()), (61, "Second".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &30, "Front matter", "names"),
        (&31, &60, "Chapter", "names"),
        (&61, &100, "Second", "names"),
    ]));
    let names = vec![(1u32, "First".to_string()), (31, "Second".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &30, "First", "names"),
        (&31, &65, "Second (1/2)", "names"),
        (&66, &100, "Second (2/2)", "names"),
    ]));
}

fn chunks_of_20_when_nothing() {
    let (ids, doc, skip) = pages(45);
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &[], links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Pages 1\u{2013}20", "chunk"),
        (&21, &40, "Pages 21\u{2013}40", "chunk"),
        (&41, &45, "Pages 41\u{2013}45", "chunk"),
    ]));
}

fn one_chunk_when_book_shorter_than_chunk() {
    let (ids, doc, skip) = pages(15);
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &[], links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &15, "Pages 1\u{2013}15", "chunk"),
    ]));
}

fn smart_split_used_when_no_other() {
    let (ids, doc, skip) = pages(60);
    let split = vec![(21u32, "Smart one".to_string()), (41, "Smart two".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &[], links: &[],
        outline: None, split: &split, chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Front matter", "smart"),
        (&21, &40, "Smart one", "smart"),
        (&41, &60, "Smart two", "smart"),
    ]));
}

fn answer_pages_between_documents_dont_shift_pdf_pages() {
    let ids: Vec<u32> = (1..=20).collect();
    let mut doc = vec![true; 20];
    let mut skip = vec![false; 20];
    doc[10] = false; // page id 11 is an answer page
    skip[10] = true;
    let names = vec![(12u32, "Second".to_string()), (6u32, "First".to_string())];
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &names, links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(pdf_page_of(&doc, 10).is_none()); // page id 11 is the answer page
    check!(pdf_page_of(&doc, 9) == Some(10) && pdf_page_of(&doc, 11) == Some(11));
    check!(pdf_page_of(&doc, 19) == Some(19));
    check!(index_of_pdf_page(&doc, 0).is_none() && index_of_pdf_page(&doc, 11) == Some(11));
    check!(index_of_pdf_page(&doc, 19) == Some(19) && index_of_pdf_page(&doc, 20).is_none());
    let chs = plan_chapters(&input);
    check!(rows(&chs) == expected(&[
        (&1, &5, "Front matter", "names"),
        (&6, &10, "First", "names"),
        (&11, &19, "Second", "names"),
    ]));
    check!(chs[1].start_page_id == 6 && chs[2].start_page_id == 12);
    check!(chapter_at(&chs, 5) == Some(0) && chapter_at(&chs, 11) == Some(2) && chapter_at(&chs, 20).is_none());
}

fn short_pdf_not_a_book() {
    let (_, short, _) = pages(30);
    let (_, long, _) = pages(60);
    check!(!is_book(&short, 60));
    check!(is_book(&short, 30) && is_book(&long, 60));
    let (ids, doc, skip) = pages(30);
    let input = PlanInput {
        page_ids: &ids, doc_pages: &doc, skip_pages: &skip, names: &[], links: &[],
        outline: None, split: &[], chunk: 20, names_unfiltered: false,
    };
    check!(rows(&plan_chapters(&input)) == expected(&[
        (&1, &20, "Pages 1\u{2013}20", "chunk"),
        (&21, &30, "Pages 21\u{2013}30", "chunk"),
    ]));
}

#[test]
fn test_digest_plan() {
    run!(links_contents_page_wins_over_names);
    run!(links_contents_spans_two_pages);
    run!(two_links_is_not_contents_page);
    run!(cross_notebook_links_ignored);
    run!(names_beat_outline);
    run!(import_names_detected_by_outline_match);
    run!(no_pdf_all_names_are_users);
    run!(outline_merges_under_8_pages);
    run!(unfiltered_names_merge_like_the_outline);
    run!(chapter_over_60_split_in_parts);
    run!(front_matter_before_first_start);
    run!(chunks_of_20_when_nothing);
    run!(one_chunk_when_book_shorter_than_chunk);
    run!(smart_split_used_when_no_other);
    run!(answer_pages_between_documents_dont_shift_pdf_pages);
    run!(short_pdf_not_a_book);
    done();
}

//! Ask (Gemini from the Kindle): the prompt-box store and painting helper, ai_prompts.rs.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_context::*;
use grimoire::ai_gemini::Part;
use grimoire::ai_presets::*;
use grimoire::ai_prompts::*;
use grimoire::canvas::*;
use grimoire::prelude::{store_init, store_load_info, store_set_device, NotebookInfo};
use grimoire::util::Rect;
use testlib::*;

fn fresh_dir(name: &str) -> std::path::PathBuf {
    let d = std::path::Path::new(&tl_tmp()).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn store_round_trip() {
    let dir = fresh_dir("ask_prompts_roundtrip");
    let mut p = NotebookPrompts { next_id: 1, boxes: vec![] };
    let a = prompts_add(&mut p, 7, [100, 100, 400, 300]);
    let b = prompts_add(&mut p, 9, [900, 50, 20, 800]);
    check!(a == 1 && b == 2 && p.next_id == 3);
    // corners swapped by the caller come back ordered
    check!(p.boxes[1].box_k == [20, 50, 900, 800]);
    p.boxes[0].asked = true;
    p.boxes[0].text = "Explain this simply".into();
    check!(prompts_save(&dir, "nb1", &p) == 0);
    let q = prompts_load(&dir, "nb1");
    check!(q == p);
    check!(q.next_id == 3);
    // text with commas, newlines and '=' survives
    p.boxes[1].text = "a,b=c\nd [x]".into();
    check!(prompts_save(&dir, "nb1", &p) == 0);
    check!(prompts_load(&dir, "nb1") == p);
    // removing keeps next_id above every id ever handed out
    check!(prompts_remove(&mut p, 2));
    check!(!prompts_remove(&mut p, 2));
    check!(prompts_add(&mut p, 7, [0, 0, 10, 10]) == 3);
    check!(prompts_on_page(&p, 7).len() == 2 && prompts_on_page(&p, 9).is_empty());
}

fn damaged_lines_skipped() {
    let dir = fresh_dir("ask_prompts_damaged");
    check!(prompts_load(&dir, "none") == NotebookPrompts { next_id: 1, boxes: vec![] });
    std::fs::create_dir_all(dir.join("prompts")).unwrap();
    std::fs::write(
        dir.join("prompts/nb.ini"),
        "next_id=1\n[boxes]\nbox=oops,1,2\nbox=x,7,1,2,3,4,0\nbox=4,7,100,100,400,300,1,4162\nbox=5,7,1,2,3\nbox=6,7,1,2,3,4,2\nbox=7,7,1,2,3,4,0,zz\n",
    )
    .unwrap();
    let p = prompts_load(&dir, "nb");
    check!(p.boxes.len() == 2);
    check!(p.boxes[0] == PromptBox { id: 4, page_id: 7, box_k: [100, 100, 400, 300], asked: true, text: "Ab".into() });
    // a bad hex text leaves the box with no text; next_id is above every used id
    check!(p.boxes[1].id == 7 && p.boxes[1].text.is_empty());
    check!(p.next_id == 8);
    check!(prompts_save(&dir, "../x", &p) == -1);
    check!(prompts_save(&dir, "", &p) == -1);
    check!(prompts_load(&dir, "../x") == NotebookPrompts { next_id: 1, boxes: vec![] });
}

fn hit_test() {
    let mut p = NotebookPrompts { next_id: 1, boxes: vec![] };
    let a = prompts_add(&mut p, 7, [100, 100, 400, 300]);
    check!(prompt_at(&p, 7, 250, 200) == Some(a));
    check!(prompt_at(&p, 7, 50, 50).is_none());
    check!(prompt_at(&p, 8, 250, 200).is_none());
    let b = prompts_add(&mut p, 7, [200, 150, 600, 500]);
    check!(prompt_at(&p, 7, 250, 200) == Some(b));
    check!(prompt_at(&p, 7, 120, 120) == Some(a));
}

fn boxes_of_missing_pages_are_ignored() {
    let mut p = NotebookPrompts { next_id: 1, boxes: vec![] };
    let a = prompts_add(&mut p, 7, [1, 1, 50, 50]);
    prompts_add(&mut p, 9, [1, 1, 50, 50]);
    let live = prompts_live(&p, &[7]);
    check!(live.len() == 1 && live[0].id == a);
    check!(prompts_live(&p, &[]).is_empty());
}

fn answers_load_carries_prompts() {
    let dir = fresh_dir("ask_prompts_answers");
    let mut p = NotebookPrompts { next_id: 1, boxes: vec![] };
    prompts_add(&mut p, 7, [100, 100, 400, 300]);
    p.boxes[0].text = "Why?".into();
    check!(prompts_save(&dir, "nb", &p) == 0);
    let mut a = NotebookAnswers::default();
    a.next_n = 5;
    check!(answers_save(&dir, "nb", &a) == 0);
    let l = answers_load(&dir, "nb");
    check!(l.prompts == prompts_load(&dir, "nb") && l.prompts == p);
    check!(l.next_n == 5);
    // answers_save never writes the prompts: saving a state loaded without any leaves the file alone
    let mut l2 = l.clone();
    l2.prompts = NotebookPrompts::default();
    check!(answers_save(&dir, "nb", &l2) == 0);
    check!(prompts_load(&dir, "nb") == p);
    check!(!std::fs::read_to_string(dir.join("answers/nb.ini")).unwrap().contains("[boxes]"));
    check!(NotebookAnswers::default().prompts == NotebookPrompts { next_id: 1, boxes: vec![] });
}

fn answers_load_carries_prompts_without_answers() {
    let dir = fresh_dir("ask_prompts_no_answers");
    let mut p = NotebookPrompts { next_id: 1, boxes: vec![] };
    prompts_add(&mut p, 7, [100, 100, 400, 300]);
    check!(prompts_save(&dir, "nb", &p) == 0);
    // a prompts file and no answers file (a box drawn before any answer)
    check!(!dir.join("answers/nb.ini").exists());
    check!(answers_load(&dir, "nb").prompts == p);
    // an answers file that is damaged (garbage bytes), or unreadable (a directory in its place)
    std::fs::create_dir_all(dir.join("answers")).unwrap();
    std::fs::write(dir.join("answers/nb.ini"), [0xff, 0xfe, 0x00, b'=', b'\n', 0x80]).unwrap();
    check!(answers_load(&dir, "nb").prompts == p);
    std::fs::remove_file(dir.join("answers/nb.ini")).unwrap();
    std::fs::create_dir_all(dir.join("answers/nb.ini")).unwrap();
    check!(answers_load(&dir, "nb").prompts == p);
    // a bad id loads nothing, prompts included
    check!(answers_load(&dir, "../x").prompts == NotebookPrompts { next_id: 1, boxes: vec![] });
}

fn px(c: &Canvas, x: i32, y: i32) -> u8 {
    c.px[(y * c.stride + x) as usize]
}

fn paint_marks_the_box() {
    let mut c = Canvas::default();
    check!(canvas_init(&mut c, 600, 400) == 0);
    prompt_box_paint(&mut c, Rect::new(100, 100, 300, 200), false, true, 300.0);
    // top edge row: some black, and only black or white anywhere
    let row_black = (100..400).filter(|&x| px(&c, x, 100) == 0).count();
    check!(row_black > 20);
    check!(c.px.iter().all(|&v| v == 0 || v == 255));
    // the tag (5 mm = about 59 px at 300 dpi) inside the top-left corner is mostly black
    let mut black = 0;
    for y in 104..150 {
        for x in 104..150 {
            if px(&c, x, y) == 0 {
                black += 1;
            }
        }
    }
    check!(black > 46 * 46 / 2);
    // the centre stays white; nothing outside the box except the halo
    check!(px(&c, 250, 200) == 255 && px(&c, 380, 290) == 255);
    check!(px(&c, 50, 50) == 255 && px(&c, 450, 350) == 255);
    // an asked box has fewer black pixels on its top edge than a new one
    let mut d = Canvas::default();
    check!(canvas_init(&mut d, 600, 400) == 0);
    prompt_box_paint(&mut d, Rect::new(100, 100, 300, 200), true, true, 300.0);
    let asked_black = (200..400).filter(|&x| px(&d, x, 100) == 0).count();
    let new_black = (200..400).filter(|&x| px(&c, x, 100) == 0).count();
    check!(asked_black > 0 && asked_black < new_black);
    // without the tag (the pictures sent to the model) the corner stays white: handwriting there is not hidden
    let mut e = Canvas::default();
    check!(canvas_init(&mut e, 600, 400) == 0);
    prompt_box_paint(&mut e, Rect::new(100, 100, 300, 200), false, false, 300.0);
    let mut corner = 0;
    for y in 110..150 {
        for x in 110..150 {
            if px(&e, x, y) == 0 {
                corner += 1;
            }
        }
    }
    check!(corner == 0);
    check!((100..400).filter(|&x| px(&e, x, 100) == 0).count() == row_black);
}

// ---- prompt boxes in the request ----

const W: i32 = 620;
const H: i32 = 826;

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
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

/// The fixture notebook (pages 1 to 4, ids 1..=4) in a fresh store, and a work dir.
fn open_fixture(tag: &str) -> (NotebookInfo, std::path::PathBuf) {
    let root = fresh_dir(&format!("ask_prompts_req_{tag}"));
    assert_eq!(store_init(root.to_str().unwrap()), 0);
    store_set_device(100.0, W, H);
    copy_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai/nb_spain"), &root.join("notebooks").join("spain"));
    let mut nb = NotebookInfo::default();
    assert_eq!(store_load_info("spain", &mut nb), 0);
    (nb, root)
}

/// State with a box [100,100,500,300] on page 2 (id 2), and `more` extra boxes.
fn state_with_box(asked: bool, text: &str) -> NotebookAnswers {
    let mut a = NotebookAnswers::default();
    let id = prompts_add(&mut a.prompts, 2, [100, 100, 500, 300]);
    a.prompts.boxes[(id - 1) as usize].asked = asked;
    a.prompts.boxes[(id - 1) as usize].text = text.to_string();
    a
}

fn preset_by_id(id: &str, dir: &std::path::Path) -> Preset {
    let (presets, _, _) = ai_load_or_init(dir);
    let mut p = presets.into_iter().find(|p| p.id == id).unwrap();
    p.pages = PagesSel::ThisPage;
    p
}

fn built(tag: &str, a: &NotebookAnswers, preset_id: &str) -> (BuiltParts, std::path::PathBuf) {
    let (nb, root) = open_fixture(tag);
    let p = preset_by_id(preset_id, &root.join("ai"));
    let plan = plan_ask(&nb, 1, &p, PagesSel::ThisPage, ContextLevel::Nearby, &AiSettings::default(), a);
    let b = build_parts_report(&nb, &plan, &p, a, &root.join("w"), &InlineBudget::default()).unwrap();
    (b, root)
}

fn text_of(b: &BuiltParts) -> String {
    match &b.parts[0] {
        Part::Text(t) => t.clone(),
        _ => panic!("first part is text"),
    }
}

fn picture_of(b: &BuiltParts) -> grimoire::prelude::BgPicture {
    let png = b.parts.iter().find_map(|p| if let Part::Png(f) = p { Some(f.clone()) } else { None }).unwrap();
    let data = std::fs::read(&png).unwrap();
    let mut pic = grimoire::prelude::BgPicture::default();
    let mut why = "";
    assert!(grimoire::prelude::bgimage_decode(&data, &mut pic, &mut why) == 0 && pic.ch == 1);
    pic
}

/// Black pixels (text) in a rectangle of the picture, clipped to it.
fn dark_in(pic: &grimoire::prelude::BgPicture, x0: i32, y0: i32, x1: i32, y1: i32) -> usize {
    let mut n = 0;
    for y in y0.max(0)..y1.min(pic.h) {
        n += (x0.max(0)..x1.min(pic.w)).filter(|&x| pic.px[(y * pic.w + x) as usize] < 100).count();
    }
    n
}

fn boxes_drawn_into_the_picture() {
    check!(grimoire::font::font_init() == 0);
    let a = state_with_box(false, "");
    let (b, _root) = built("drawn", &a, HANDWRITTEN_ID);
    let t = text_of(&b);
    check!(t.contains("PROMPT 1 on p.2"));
    check!(t.contains("= [100, 100, 300, 500]: follow the handwritten instruction inside it.\n"));
    check!(b.prompt_ids == vec![1]);
    // the prompt lines come after the Image lines
    check!(t.find("Image 1 is").unwrap() < t.find("PROMPT 1 on").unwrap());
    let pic = picture_of(&b);
    let (w, h) = (pic.w, pic.h);
    let (x0, y0, x1) = (100 * w / 1000, 100 * h / 1000, 500 * w / 1000);
    let row = |y: i32| (x0..x1).filter(|&x| pic.px[(y * w + x) as usize] == 0).count();
    // black dashes along the top edge, and the dash pattern leaves gaps
    check!(row(y0) > 20 && row(y0) < (x1 - x0) as usize);
    // the label is just above the corner: black text pixels on white, in the rows above the edge
    let lh = (2.5f32 / 25.4 * 100.0).round() as i32;
    let mut black = 0;
    for y in (y0 - lh).max(0)..y0 {
        black += (x0..x0 + 8 * lh).filter(|&x| pic.px[(y * w + x) as usize] < 100).count();
    }
    check!(black > 20);
    // no tag in the picture: the box's top-left corner is white inside (the label used to be hidden there too)
    let tag = (5.0f32 / 25.4 * 100.0).round() as i32;
    check!(dark_in(&pic, x0 + 4, y0 + 4, x0 + tag, y0 + tag) == 0);
}

fn label_is_never_inside_the_box() {
    check!(grimoire::font::font_init() == 0);
    let lh = (2.5f32 / 25.4 * 100.0).round() as i32;
    let at = |boxk: [u16; 4], tag: &str| {
        let mut a = NotebookAnswers::default();
        prompts_add(&mut a.prompts, 2, boxk);
        let (b, _root) = built(tag, &a, HANDWRITTEN_ID);
        picture_of(&b)
    };
    // touching the page top: the label goes below the box, and the inside stays white
    let pic = at([100, 0, 500, 300], "top");
    let (w, h) = (pic.w, pic.h);
    let (x0, x1, y1) = (100 * w / 1000, 500 * w / 1000, 300 * h / 1000);
    check!(dark_in(&pic, x0 + 4, 4, x1 - 4, y1 - 4) == 0);
    check!(dark_in(&pic, x0, y1 + 1, x0 + 8 * lh, y1 + lh) > 20);
    // touching the top and the bottom: left of the box
    let pic = at([300, 0, 700, 1000], "tall");
    let (x0, x1) = (300 * w / 1000, 700 * w / 1000);
    check!(dark_in(&pic, x0 + 4, 4, x1 - 4, h - 4) == 0);
    check!(dark_in(&pic, 0, 0, x0 - 2, 3 * lh) > 20);
    // ...and right of it when the left has no room either
    let pic = at([40, 0, 500, 1000], "left");
    let x1 = 500 * w / 1000;
    check!(dark_in(&pic, 40 * w / 1000 + 4, 4, x1 - 4, h - 4) == 0);
    check!(dark_in(&pic, x1 + 2, 0, w, 3 * lh) > 20);
}

fn other_queries_are_told_to_skip_prompt_boxes() {
    let a = state_with_box(false, "");
    let (b, _root) = built("other", &a, "explain-marks");
    let t = text_of(&b);
    check!(t.contains("do not answer it"));
    check!(!t.contains("follow the handwritten instruction"));
    check!(b.prompt_ids.is_empty());
    // no boxes: neither sentence
    let none = NotebookAnswers::default();
    let (b, _root) = built("other-none", &none, "explain-marks");
    check!(!text_of(&b).contains("do not answer it"));
}

fn reasked_box_is_followed_despite_grey() {
    // a box that has text from before but is not asked, with an answered mark covering it
    let mut a = state_with_box(false, "Explain simply");
    a.items.push(MarkItem { n: 1, page_id: 2, box_k: [90, 90, 510, 310], answer_page_id: 3, quote: "q".into() });
    a.next_n = 2;
    let (b, _root) = built("reasked", &a, HANDWRITTEN_ID);
    let t = text_of(&b);
    check!(t.contains("PROMPT 1 on p.2") && t.contains("follow the handwritten instruction"));
    check!(b.prompt_ids == vec![1]);
    check!(HANDWRITTEN_PROMPT.contains("even if it is grey"));
}

fn asked_boxes_are_skipped() {
    let a = state_with_box(true, "Why?");
    let (b, _root) = built("asked", &a, HANDWRITTEN_ID);
    let t = text_of(&b);
    check!(t.contains("PROMPT 1 on p.2 was already followed: skip it."));
    check!(!t.contains("follow the handwritten instruction"));
    check!(b.prompt_ids.is_empty());
}

#[test]
fn test_ask_prompts() {
    run!(store_round_trip);
    run!(damaged_lines_skipped);
    run!(hit_test);
    run!(boxes_of_missing_pages_are_ignored);
    run!(answers_load_carries_prompts);
    run!(answers_load_carries_prompts_without_answers);
    run!(paint_marks_the_box);
    run!(boxes_drawn_into_the_picture);
    run!(label_is_never_inside_the_box);
    run!(other_queries_are_told_to_skip_prompt_boxes);
    run!(reasked_box_is_followed_despite_grey);
    run!(asked_boxes_are_skipped);
    done();
}

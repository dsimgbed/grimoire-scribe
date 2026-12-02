//! Ask (Gemini from the Kindle): the prompt-box store and painting helper, ai_prompts.rs.

mod testlib;
use grimoire::ai_answers::*;
use grimoire::ai_prompts::*;
use grimoire::canvas::*;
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
    prompt_box_paint(&mut c, Rect::new(100, 100, 300, 200), false, 300.0);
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
    prompt_box_paint(&mut d, Rect::new(100, 100, 300, 200), true, 300.0);
    let asked_black = (200..400).filter(|&x| px(&d, x, 100) == 0).count();
    let new_black = (200..400).filter(|&x| px(&c, x, 100) == 0).count();
    check!(asked_black > 0 && asked_black < new_black);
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
    done();
}

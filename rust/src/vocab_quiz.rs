//! Vocabulary cards (fork): the written quiz. The review screen's Quiz page makes a notebook "Vocab quiz
//! YYYY-MM-DD" in the Library folder Vocab: one typeset template-role (0) picture page listing up to
//! `QUIZ_MAX` due words, numbered, with room to write, and `vocab/quiz/<nb_id>.ini` naming the cards in order.
//! In that notebook (only) the Ask sheet offers the built-in Grade quiz query: Gemini reads the handwriting
//! against the answer key and returns `items[{n, correct, note}]` (`QUIZ_SCHEMA`); the grades go to the deck's
//! inbox (`inbox/<nb>.grades`, merged once as Knew it / Missed by `deck_load_merged`, skipping a card graded
//! since the quiz was made) and the feedback is an answer page after the quiz page. A graded quiz is not
//! offered again.
//! Design: docs/superpowers/specs/2026-12-08-vocabulary-cards-design.md, "Written quiz (optional)".

use crate::ai_answers::{strip_undrawable, typeset_pages_with, Block};
use crate::ai_presets::{ContextLevel, OutputKind, PagesSel, Placement, Preset};
use crate::json_min::*;
use crate::prelude::*;
use crate::vocab_deck::*;
use std::path::{Path, PathBuf};

/// Words one quiz page lists at most.
pub const QUIZ_MAX: usize = 15;
/// The built-in Grade quiz query's id (offered only in a quiz notebook; never in queries.ini).
pub const GRADE_QUIZ_ID: &str = "grade-quiz";
pub const QUIZ_DIR: &str = "quiz";
/// The Library folder quiz notebooks go in (a folder name, not translated: the owner's Library).
pub const QUIZ_FOLDER: &str = "Vocab";
const QUIZ_FILE_MAX: usize = 1 << 16;
const ANSWER_TOKENS: usize = 16_384;

pub const GRADE_QUIZ_PROMPT: &str = "You are grading a vocabulary quiz a language learner wrote by hand on an e-ink tablet. The image shows a printed, numbered list of words; next to or under each, the learner handwrote its meaning (or a translation, or a sentence using it). The answer key below gives each number's word and its meaning. For each number, decide whether the handwritten answer shows the learner knows the word: a synonym, a fair paraphrase, a correct translation or a correct sentence counts; a blank, a wrong meaning or an unreadable answer does not. Be generous with spelling. note is one short, kind line in English: what was right, or the right meaning. Pashto in Pashto script.\n\nReply with JSON only: {\"items\": [...]}, one item per number in the key: n (the number), correct (true or false) and note.";

pub const QUIZ_SCHEMA: &str = r#"{
  "type": "object",
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "n": {"type": "integer"},
          "correct": {"type": "boolean"},
          "note": {"type": "string"}
        },
        "required": ["n", "correct", "note"]
      }
    }
  },
  "required": ["items"]
}"#;

/// The built-in Grade quiz query: one page after the quiz page, low thinking, no web.
pub fn grade_quiz_preset() -> Preset {
    Preset {
        id: GRADE_QUIZ_ID.to_string(),
        // TRANSLATORS: the name of a query on the Ask sheet (about 600 px at 40 px), offered in a vocabulary quiz notebook: Gemini grades the handwritten answers.
        label: tr("Grade quiz").to_string(),
        output: OutputKind::Page,
        pages: PagesSel::ThisPage,
        context: ContextLevel::Nearby,
        web: false,
        placement: Placement::After,
        model: None,
        thinking: Some("low".to_string()),
        prompt: GRADE_QUIZ_PROMPT.to_string(),
    }
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') && !id.contains("..")
}

fn quiz_path(dir: &Path, nb_id: &str) -> Option<PathBuf> {
    safe_id(nb_id).then(|| dir.join(QUIZ_DIR).join(format!("{nb_id}.ini")))
}

/// The card ids of quiz notebook `nb_id`, in their numbered order; None when it is not a quiz notebook.
pub fn quiz_cards(dir: &Path, nb_id: &str) -> Option<Vec<u32>> {
    quiz_read(dir, nb_id).map(|q| q.0)
}

/// The day quiz notebook `nb_id` was made (0 for a quiz file without one).
pub fn quiz_day(dir: &Path, nb_id: &str) -> Option<i64> {
    quiz_read(dir, nb_id).map(|q| q.1)
}

fn quiz_read(dir: &Path, nb_id: &str) -> Option<(Vec<u32>, i64)> {
    let b = crate::util::read_file_max(&quiz_path(dir, nb_id)?.to_string_lossy(), QUIZ_FILE_MAX)?;
    let text = String::from_utf8_lossy(&b);
    let line = text.lines().find_map(|l| l.trim().strip_prefix("cards="))?;
    let ids: Vec<u32> = line.split(',').filter_map(|t| t.trim().parse().ok()).filter(|&i| i > 0).collect();
    let day = text.lines().find_map(|l| l.trim().strip_prefix("day=")?.trim().parse().ok()).unwrap_or(0);
    (!ids.is_empty()).then_some((ids, day))
}

pub fn quiz_save(dir: &Path, nb_id: &str, ids: &[u32], day: i64) -> Result<(), String> {
    let p = quiz_path(dir, nb_id).ok_or("vocab: bad notebook id")?;
    std::fs::create_dir_all(dir.join(QUIZ_DIR)).map_err(|e| format!("vocab: cannot make the quiz dir: {e}"))?;
    let text = format!("; Grimoire vocabulary quiz: the cards, numbered from 1, and the day it was made\ncards={}\nday={day}\n", ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    if crate::util::write_file_atomic(&p.to_string_lossy(), text.as_bytes()) != 0 {
        return Err("vocab: cannot write the quiz".into());
    }
    Ok(())
}

/// The Ask sheet's query list for notebook `nb_id`: in a quiz notebook not graded yet the Grade quiz query
/// comes first.
pub fn quiz_presets(presets: &mut Vec<Preset>, nb_id: &str) {
    presets.retain(|p| p.id != GRADE_QUIZ_ID);
    let dir = vocab_dir();
    if quiz_cards(&dir, nb_id).is_some() && !quiz_is_graded(&dir, nb_id) {
        presets.insert(0, grade_quiz_preset());
    }
}

/// The quiz page's blocks: a heading, one line of instructions, then each word numbered with room to write.
pub fn quiz_blocks(title: &str, words: &[&Card]) -> Vec<Block> {
    let mut b = vec![
        Block::Heading(strip_undrawable(title)),
        // TRANSLATORS: the instruction on a vocabulary quiz page (a paragraph on the page).
        Block::Para(tr("Write the meaning of each word. Then open Ask and pick Grade quiz.").to_string()),
    ];
    for (k, c) in words.iter().enumerate() {
        b.push(Block::Numbered(k as u32 + 1, format!("**{}**", strip_undrawable(&c.word))));
        b.push(Block::Para("\u{a0}".to_string()));
        b.push(Block::Rule);
    }
    b
}

/// The answer key the Grade quiz request carries: "n. word: sense (translation)" per line.
pub fn quiz_key(dir: &Path, nb_id: &str) -> Option<String> {
    let ids = quiz_cards(dir, nb_id)?;
    let deck = deck_load(dir);
    let mut s = String::from("Answer key:\n");
    for (k, id) in ids.iter().enumerate() {
        let Some(c) = deck.cards.iter().find(|c| c.id == *id) else { continue };
        s.push_str(&format!("{}. {}: {}", k + 1, c.word, c.sense));
        if !c.translation.is_empty() {
            s.push_str(&format!(" ({})", c.translation));
        }
        s.push('\n');
    }
    Some(s)
}

/// One graded answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuizGrade {
    pub n: u32,
    pub correct: bool,
    pub note: String,
}

/// Reads the model's `{"items": [{n, correct, note}]}`: all or nothing (an item that is not an object, or has
/// no number or no `correct`, rejects the reply).
pub fn parse_quiz(text: &str) -> Result<Vec<QuizGrade>, String> {
    let b = text.as_bytes();
    let mut toks = vec![JsonTok::default(); ANSWER_TOKENS];
    let n = json_parse(b, &mut toks);
    if n <= 0 || toks[0].type_ != JsonType::Object {
        return Err("the reply is not a JSON object".into());
    }
    toks.truncate(n as usize);
    let list = json_get(b, &toks, 0, "items");
    if list < 0 || toks[list as usize].type_ != JsonType::Array {
        return Err("the reply has no items list".into());
    }
    let mut out = Vec::new();
    for i in 0..toks[list as usize].size {
        let it = json_item(&toks, list, i);
        if it < 0 || toks[it as usize].type_ != JsonType::Object {
            return Err("an item is not an object".into());
        }
        let (tn, tc, tnote) = (json_get(b, &toks, it, "n"), json_get(b, &toks, it, "correct"), json_get(b, &toks, it, "note"));
        let mut num = 0;
        if tn < 0 || !json_int(b, &toks[tn as usize], &mut num) || num <= 0 {
            return Err("an item has no number".into());
        }
        let mut correct = false;
        if tc < 0 || !json_bool(&toks[tc as usize], &mut correct) {
            return Err("an item has no correct".into());
        }
        let mut note = Vec::new();
        if tnote >= 0 {
            json_string(b, &toks[tnote as usize], &mut note, b.len() + 1);
        }
        out.push(QuizGrade { n: num as u32, correct, note: strip_undrawable(String::from_utf8_lossy(&note).trim()) });
    }
    Ok(out)
}

/// The grades as (card id, knew), by quiz number; numbers outside the quiz, and a second grade of a number,
/// are dropped.
pub fn quiz_grade_ids(ids: &[u32], grades: &[QuizGrade]) -> Vec<(u32, bool)> {
    let mut out: Vec<(u32, bool)> = Vec::new();
    for g in grades {
        let Some(&id) = ids.get(g.n as usize - 1) else { continue };
        if !out.iter().any(|o| o.0 == id) {
            out.push((id, g.correct));
        }
    }
    out
}

/// The feedback page's blocks: a heading with the score, then per number the word, right or not, and the note.
pub fn quiz_feedback_blocks(dir: &Path, ids: &[u32], grades: &[QuizGrade]) -> Vec<Block> {
    let deck = deck_load(dir);
    let right = grades.iter().filter(|g| g.correct).count();
    // TRANSLATORS: the heading of a graded vocabulary quiz's answer page: %d right out of %d.
    let mut b = vec![Block::Heading(cformat!(tr("Quiz: %d of %d right"), right as i32, grades.len() as i32))];
    for g in grades {
        let word = ids.get(g.n as usize - 1).and_then(|id| deck.cards.iter().find(|c| c.id == *id)).map_or(String::new(), |c| strip_undrawable(&c.word));
        // TRANSLATORS: on a graded vocabulary quiz page, after a word: the answer was right / wrong.
        let mark = if g.correct { tr("right") } else { tr("missed") };
        let mut line = format!("**{word}** · {mark}");
        if !g.note.is_empty() {
            line.push_str(" · ");
            line.push_str(&g.note);
        }
        b.push(Block::Numbered(g.n, line));
    }
    b
}

/// Picture `png` as the template-role (0) paper of page `index` of `nb` (the picture in the notebook's bg/).
pub(crate) fn put_picture(nb: &mut NotebookInfo, index: i32, png: &[u8]) -> Result<(), String> { // fork: Anki (pub(crate): the Anki review's page paper)
    let mut pic = BgPicture::default();
    let mut why = "";
    if bgimage_decode(png, &mut pic, &mut why) != 0 {
        return Err(format!("vocab: the quiz page does not decode ({why})"));
    }
    let key = bgimage_key(&pic);
    let mut bgdir = String::new();
    if bgimage_dir(nb.id.as_str(), &mut bgdir, 700) != 0 {
        return Err("vocab: no bg dir".into());
    }
    let mut ix = BgIndex::default();
    let (mut id, mut added) = (0u32, false);
    if mkdir_p(&bgdir) != 0 || bgindex_load(&bgdir, &mut ix) != 0 || bgindex_claim(&mut ix, &bgdir, key, &mut id, &mut added) != 0 {
        return Err("vocab: cannot take a picture id".into());
    }
    if added && bgindex_save(&bgdir, &ix) != 0 {
        return Err("vocab: cannot write bg/index.ini".into());
    }
    let mut file = String::new();
    bgimage_file(&bgdir, id, &mut file, 800);
    if !Path::new(&file).exists() && crate::util::write_file_atomic(&file, png) != 0 {
        return Err(format!("vocab: cannot write {file}"));
    }
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(nb, &mut w, &mut h);
    let mut page: Option<Box<Page>> = None;
    let ok = store_load_page(nb, index, w, h, &mut page) == 0
        && page.as_deref_mut().is_some_and(|p| {
            p.paper = paper_image(PAPER_ROLE_TEMPLATE, id);
            store_save_page(nb, index, p) == 0
        });
    ok.then_some(()).ok_or_else(|| "vocab: cannot write the quiz page".to_string())
}

/// The quiz page for the first `n` of `words`, typeset at `w`×`h`, `dpi`: the pages it takes.
fn quiz_pages(name: &str, words: &[&Card], w: i32, h: i32, dpi: f32) -> Vec<Vec<u8>> {
    typeset_pages_with(&quiz_blocks(name, words), w, h, dpi, &|n, total| {
        // TRANSLATORS: footer of a vocabulary quiz page, centred at 37 px in a 1500 px line: the page number and the page count, e.g. "Quiz · 1/1".
        cformat!(tr("Quiz · %d/%d"), n as i32, total as i32)
    })
}

/// How many of `words` fit on one quiz page (at least one), by the typesetter at the notebook's size.
pub fn quiz_fit(name: &str, words: &[&Card], w: i32, h: i32, dpi: f32) -> usize {
    let mut n = words.len();
    while n > 1 && quiz_pages(name, &words[..n], w, h, dpi).len() > 1 {
        n -= 1;
    }
    n
}

/// Makes the quiz notebook over the deck in `dir` for day `today` (`date`: YYYY-MM-DD, its name): the id of the
/// new notebook. Err when no card is due (the text is a toast) or the store refuses; a notebook half made is
/// deleted again and no quiz file is written.
pub fn quiz_create(dir: &Path, today: i64, date: &str) -> Result<String, String> {
    let couldnt = || tr("Couldn't make the quiz notebook").to_string();
    let (deck, _) = deck_load_merged(dir, today).map_err(|e| {
        qlog!("%s", e.as_str());
        couldnt()
    })?;
    let due = due_cards(&deck, today, QUIZ_MAX);
    if due.is_empty() {
        // TRANSLATORS: a toast (about 1700 px at 44 px in bold): Quiz page was tapped but no vocabulary card is due today.
        return Err(tr("No words are due for a quiz").to_string());
    }
    let words: Vec<&Card> = due.iter().map(|&i| &deck.cards[i]).collect();
    // TRANSLATORS: the name of a vocabulary quiz notebook; %s is the date (YYYY-MM-DD).
    let name = tr("Vocab quiz %s").replacen("%s", date, 1);
    let _ = store_add_folder(QUIZ_FOLDER);
    let mut nb = NotebookInfo::default();
    if store_create(&name, QUIZ_FOLDER, PAPER_BLANK, &mut nb) != 0 {
        return Err(couldnt());
    }
    let id = nb.id.as_str().to_string();
    let (mut w, mut h) = (0, 0);
    store_notebook_page_size(&nb, &mut w, &mut h);
    let dpi = if store_dpi() > 0.0 { store_dpi() } else { 300.0 };
    // (one page only: Grade quiz reads the page it is asked from, so every word must be on it)
    let n = quiz_fit(&name, &words, w, h, dpi);
    let words = &words[..n];
    let made = quiz_pages(&name, words, w, h, dpi)
        .first()
        .ok_or_else(|| "vocab: the quiz page is empty".to_string())
        .and_then(|gray| put_picture(&mut nb, 0, &crate::ai_answers::encode_png_gray(gray, w, h)))
        .and_then(|_| quiz_save(dir, &id, &words.iter().map(|c| c.id).collect::<Vec<_>>(), today));
    if let Err(e) = made {
        qlog!("%s", e.as_str());
        let _ = std::fs::remove_file(dir.join(QUIZ_DIR).join(format!("{id}.ini")));
        let _ = store_delete(&id);
        return Err(couldnt());
    }
    Ok(id)
}

/// Today's date as the quiz notebook's name gives it (local time).
pub fn quiz_date(now: i64) -> String {
    let tm = crate::util::local_tm(now);
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

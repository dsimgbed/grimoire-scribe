//! Vocabulary cards (fork): the Ask sheet's built-in Vocab query. Gemini reads the page and returns one card
//! per circled word (`VOCAB_SCHEMA`); `parse_vocab` reads that reply (all or nothing, like `parse_marks`),
//! `vocab_answer_text` is what the answer page says about a word, and the job leaves the cards in the deck's
//! inbox (`vocab_deck::inbox_write`). Bare circles count; underlines do not (the prompt's rule, as Ask's).
//! Design: docs/superpowers/specs/2026-12-08-vocabulary-cards-design.md, "Capture".

use crate::ai_answers::strip_undrawable;
use crate::ai_presets::{ContextLevel, OutputKind, PagesSel, Placement, Preset};
use crate::i18n::tr;
use crate::json_min::*;

/// The built-in Vocab query's id (not in queries.ini, so owners whose file predates it get it too).
pub const VOCAB_ID: &str = "vocab";
const ANSWER_TOKENS: usize = 65_536;
/// A field the model fills is cut to this many characters (a card is a few words, not an essay).
const FIELD_MAX: usize = 400;

pub const VOCAB_PROMPT: &str = "You are a vocabulary tutor for a reader who reads books on an e-ink tablet and circles words they do not know. The images show the pages with the reader's pen marks on top. Marks in light grey are already answered: skip them. Only marks the reader made with the pen count; printed text is not a mark.\n\n\
A word or short phrase that is circled is a word to learn (a bare circle counts, with or without a \"?\"). An underline alone is not. Give one item per circled word.\n\n\
For each item: word (the circled word exactly as printed, in its own script); lemma (its dictionary form: for a verb the infinitive, for a noun the singular); pos (part of speech, in English, a word or two); sense (what it means in this sentence, in English, one short line); example (one short new example sentence using it, in the word's language and script); translation (for a Pashto, Urdu, Persian or Arabic word: the English; for an English word: leave it empty unless the reader wrote a request for a translation); language (an ISO 639-1 code such as ps or en).\n\n\
Pashto: write Pashto in Pashto script with Pashto letter forms (ی ې ۍ ئ, ک, ټ ډ ړ ڼ ښ ږ ځ څ), never Arabic ي or ك. Skip a mark you cannot read rather than guess.\n\n\
Reply with JSON only: {\"items\": [...]}. Each item also has page (the page number given for that image) and box ([ymin, xmin, ymax, xmax], each 0 to 1000, around the whole circle). If no word is circled, items is empty.";

/// The JSON Schema (as JSON text) for the Vocab reply, sent as `responseJsonSchema`.
pub const VOCAB_SCHEMA: &str = r#"{
  "type": "object",
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "page": {"type": "integer"},
          "box": {"type": "array", "description": "[ymin, xmin, ymax, xmax] around the whole circle, each 0 to 1000, from the top left of the page", "items": {"type": "integer", "minimum": 0, "maximum": 1000}, "minItems": 4, "maxItems": 4},
          "word": {"type": "string"},
          "lemma": {"type": "string"},
          "pos": {"type": "string"},
          "sense": {"type": "string"},
          "example": {"type": "string"},
          "translation": {"type": "string"},
          "language": {"type": "string"}
        },
        "required": ["page", "box", "word", "lemma", "pos", "sense", "example", "translation", "language"]
      }
    }
  },
  "required": ["items"]
}"#;

/// The built-in Vocab query: marks output, new marks only, low thinking, the settings' model, no web.
pub fn vocab_preset() -> Preset {
    Preset {
        id: VOCAB_ID.to_string(),
        // TRANSLATORS: the name of a query on the Ask sheet (about 600 px at 40 px): Gemini makes a vocabulary card for each circled word.
        label: tr("Vocab").to_string(),
        output: OutputKind::Marks,
        pages: PagesSel::NewMarks,
        context: ContextLevel::Nearby,
        web: false,
        placement: Placement::After,
        model: None,
        thinking: Some("low".to_string()),
        prompt: VOCAB_PROMPT.to_string(),
    }
}

/// One card the model found; `box4` is already [x0, y0, x1, y1].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VocabItem {
    pub page: i32,
    pub box4: [i32; 4],
    pub word: String,
    pub lemma: String,
    pub pos: String,
    pub sense: String,
    pub example: String,
    pub translation: String,
    pub language: String,
}

fn clean(s: &str) -> String {
    let s = strip_undrawable(s.trim());
    if s.chars().count() > FIELD_MAX {
        s.chars().take(FIELD_MAX).collect()
    } else {
        s
    }
}

/// Reads the model's `{"items": [...]}`. Anything that is not a whole reply of that shape is an error, never
/// half of one: a non-JSON text, no `items` list, an item that is not an object or has no `word` string. An
/// item whose word is empty is skipped; the other fields may be missing (empty).
pub fn parse_vocab(text: &str) -> Result<Vec<VocabItem>, String> {
    let b = text.as_bytes();
    let mut toks = vec![JsonTok::default(); ANSWER_TOKENS];
    let n = json_parse(b, &mut toks);
    if n <= 0 || toks[0].type_ != JsonType::Object {
        return Err("the reply is not a JSON object".into());
    }
    toks.truncate(n as usize);
    let get = |obj: i32, key: &str| json_get(b, &toks, obj, key);
    let string = |t: i32| -> Option<String> {
        if t < 0 {
            return None;
        }
        let mut out = Vec::new();
        json_string(b, &toks[t as usize], &mut out, b.len() + 1).then(|| String::from_utf8_lossy(&out).into_owned())
    };
    let int = |t: i32| -> Option<i32> {
        let mut v = 0;
        (t >= 0 && json_int(b, &toks[t as usize], &mut v)).then_some(v)
    };
    let items = |t: i32| -> Option<Vec<i32>> {
        if t < 0 || toks[t as usize].type_ != JsonType::Array {
            return None;
        }
        Some((0..toks[t as usize].size).map(|i| json_item(&toks, t, i)).filter(|&x| x >= 0).collect())
    };
    let list = items(get(0, "items")).ok_or("the reply has no items list")?;
    let mut out = Vec::new();
    for it in list {
        if toks[it as usize].type_ != JsonType::Object {
            return Err("an item is not an object".into());
        }
        let word = clean(&string(get(it, "word")).ok_or("an item has no word")?);
        if word.is_empty() {
            continue;
        }
        let bx: Vec<i32> = items(get(it, "box")).unwrap_or_default().into_iter().filter_map(int).collect();
        // Gemini's [ymin, xmin, ymax, xmax] (0 to 1000) to Ask's [x0, y0, x1, y1]
        let box4 = if bx.len() >= 4 { [bx[1], bx[0], bx[3], bx[2]] } else { [0, 0, 1000, 1000] };
        let field = |k: &str| clean(&string(get(it, k)).unwrap_or_default());
        out.push(VocabItem {
            page: int(get(it, "page")).unwrap_or(0),
            box4,
            word,
            lemma: field("lemma"),
            pos: field("pos"),
            sense: field("sense"),
            example: field("example"),
            translation: field("translation"),
            language: field("language").to_lowercase(),
        });
    }
    Ok(out)
}

/// The heading after an answer item's number: the word, and its part of speech in brackets.
pub fn vocab_heading(v: &VocabItem) -> String {
    if v.pos.is_empty() {
        v.word.clone()
    } else {
        format!("{} ({})", v.word, v.pos)
    }
}

/// A bold label and its text as one paragraph; or, when the text's Arabic-script letters outnumber the Latin
/// letters of both (the typesetter would turn the whole paragraph right to left and put the label at the right),
/// the label on its own line and the text under it.
fn labelled(paras: &mut Vec<String>, label: &str, text: &str) {
    let count = |s: &str| {
        s.chars().fold((0usize, 0usize), |(l, r), c| {
            if crate::ai_script::is_arabic_script(c) {
                (l, r + 1)
            } else if c.is_alphabetic() {
                (l + 1, r)
            } else {
                (l, r)
            }
        })
    };
    let (ll, _) = count(label);
    let (tl, tr_) = count(text);
    if tr_ > ll + tl {
        paras.push(format!("**{label}**"));
        paras.push(text.to_string());
    } else {
        paras.push(format!("**{label}** {text}"));
    }
}

/// What the answer page says under the heading, as light Markdown: the sense, the dictionary form when it
/// differs, the example and the translation (each left out when empty).
pub fn vocab_answer_text(v: &VocabItem) -> String {
    let mut paras: Vec<String> = Vec::new();
    if !v.sense.is_empty() {
        paras.push(v.sense.clone());
    }
    if !v.lemma.is_empty() && v.lemma != v.word {
        // TRANSLATORS: a label on a vocabulary answer page, before a word's dictionary form (bold, followed by the form).
        labelled(&mut paras, tr("Dictionary form:"), &v.lemma);
    }
    if !v.example.is_empty() {
        // TRANSLATORS: a label on a vocabulary answer page, before an example sentence using the word.
        labelled(&mut paras, tr("Example:"), &v.example);
    }
    if !v.translation.is_empty() {
        // TRANSLATORS: a label on a vocabulary answer page, before the word's translation.
        labelled(&mut paras, tr("Translation:"), &v.translation);
    }
    if paras.is_empty() {
        paras.push(v.word.clone());
    }
    paras.join("\n\n")
}

/// The deck card for `v`, found on page `page_id` of notebook `nb_id`.
pub fn vocab_new_card(v: &VocabItem, nb_id: &str, page_id: u32) -> crate::vocab_deck::NewCard {
    crate::vocab_deck::NewCard {
        word: v.word.clone(),
        lemma: v.lemma.clone(),
        pos: v.pos.clone(),
        sense: v.sense.clone(),
        example: v.example.clone(),
        translation: v.translation.clone(),
        lang: v.language.clone(),
        nb_id: nb_id.to_string(),
        page_id,
    }
}

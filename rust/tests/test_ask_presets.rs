//! Ask (Gemini from the Kindle): the query presets and settings files, ai_presets.rs. Pure text handling.

mod testlib;
use grimoire::ai_presets::*;
use grimoire::json_min::*;
use testlib::*;

fn tmp_dir(name: &str) -> std::path::PathBuf {
    let d = std::path::PathBuf::from(tl_tmp()).join(format!("ask-presets-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn defaults_parse_clean() {
    let (p, w) = parse_queries(DEFAULT_QUERIES);
    check!(w.is_empty());
    let ids: Vec<&str> = p.iter().map(|x| x.id.as_str()).collect();
    check!(ids == ["explain-marks", "check-notes", "background-brief", "quiz-me", "pashto"]);
    check!(p.len() == 5);
    let e = &p[0];
    check!(e.label == "Explain my marks");
    check!(e.output == OutputKind::Marks && e.pages == PagesSel::NewMarks && e.context == ContextLevel::Nearby);
    // Explain thinks harder than the settings' default: it must decide to run a search
    check!(e.web && e.placement == Placement::After && e.model.is_none() && e.thinking.as_deref() == Some("medium"));
    check!(p[1].output == OutputKind::Page && p[1].pages == PagesSel::ThisPage && !p[1].web && p[1].thinking.is_none());
    check!(p[2].placement == Placement::BeforeDocument && p[2].web);
    check!(!p[3].web && p[3].placement == Placement::After);
    for x in &p {
        check!(!x.prompt.is_empty() && x.prompt.len() < 4000);
        check!(x.prompt.contains("not sure"));
        // the language rule (the prompt wraps its lines): the reader's language, English by default; Arabic-script
        // words may be written in their own script, with a transliteration in brackets on first mention
        let flat = x.prompt.split_whitespace().collect::<Vec<_>>().join(" ");
        if x.id != "pashto" {
            check!(flat.contains("Answer in the language the reader's question is written in; default to English. Words from languages written in Arabic script (Pashto, Urdu, Arabic, Persian) may be written in their own script, with a transliteration in brackets on first mention."));
        }
        check!(!flat.contains("never in Arabic script") && !flat.contains("cannot draw") && !flat.contains("Grimoire cannot"));
        check!(!flat.contains("Latin transliteration, never") && !flat.contains("yet:"));
        check!(!x.prompt.contains("English-only") && !x.prompt.contains("Write every answer in English") && !x.prompt.contains("Write in English"));
    }
}

fn web_prompts_demand_a_search_for_fresh_facts() {
    let (p, _) = parse_queries(DEFAULT_QUERIES);
    let rule = "For anything about current events, recent results, or facts that may have changed, run a Google search before answering; if you did not search, do not label the answer web.";
    for x in &p {
        let flat = x.prompt.split_whitespace().collect::<Vec<_>>().join(" ");
        // the marks and brief prompts that may search carry it; the search-less ones do not
        check!(flat.contains(rule) == (x.id == "explain-marks" || x.id == "background-brief"));
    }
}

fn pashto_preset() {
    let (p, w) = parse_queries(DEFAULT_QUERIES);
    check!(w.is_empty());
    let x = &p[4];
    check!(x.id == "pashto" && x.label == "Pashto tutor");
    check!(x.output == OutputKind::Marks && x.pages == PagesSel::NewMarks && x.context == ContextLevel::Nearby);
    check!(!x.web && x.thinking.as_deref() == Some("medium") && x.placement == Placement::After && x.model.is_none());
    // (the prompt wraps its lines)
    let flat = x.prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = &flat;
    // both kinds of mark, and what the answer holds
    for k in ["Pashto", "bare circle counts", "pronunciation", "dictionary form", "part of speech", "ergative", "example", "wrote by hand", "oblique", "handwritten instruction", "Skip a mark you cannot read", "light grey"] {
        check!(t.contains(k));
    }
    // the same JSON and box instructions as Explain's, with the quote in Pashto script
    for k in ["items", "sources", "page", "box", "quote", "question", "answer", "source_kind"] {
        check!(t.contains(k));
    }
    check!(t.contains("[ymin, xmin, ymax, xmax]") && t.contains("0 to 1000") && t.contains("WHOLE mark"));
    check!(t.contains("circle, bracket or \"?\"") && t.contains("handwritten words"));
    check!(t.contains("quote (the marked Pashto, in Pashto script,"));
    check!(!t.contains("not Arabic script") && !t.contains("the transliteration of the marked Pashto"));
    // the one fixed transliteration scheme, with its key (the prompt wraps its lines)
    check!(flat.contains("use this one scheme every time"));
    for k in ["ā ē ī ō ū", "schwa ə", "retroflex ṭ ḍ ř ṇ", "ts and dz", "ښ as ĥ (northern speakers say kh)", "ږ as ǵ (northern speakers say g)", "ř vs r", "ṭ vs t"] {
        check!(flat.contains(k));
    }
    // only single-codepoint letters (the typesetter cannot attach combining marks): ṭ ḍ ř ṇ ĥ ǵ precomposed (the fonts have no ṛ or ẍ), no U+0300..U+036F
    for cp in [0x1E6Du32, 0x1E0D, 0x0159, 0x1E47, 0x0125, 0x01F5] {
        check!(flat.contains(char::from_u32(cp).unwrap()));
    }
    check!(!x.prompt.chars().any(|c| ('\u{300}'..='\u{36F}').contains(&c)));
    check!(flat.contains("Use only the letters in this key; never combining accents."));
    check!(flat.contains("Only answer marks the reader made with the pen; printed headings and printed text are not marks."));
    // the dialect the pronunciation follows, and the variants
    check!(flat.contains("standard central written Pashto") && flat.contains("northern (Peshawari, Yusufzai)") && flat.contains("southern (Kandahari)"));
    // verbs, nouns and adjectives
    check!(flat.contains("the infinitive") && flat.contains("imperfective (present) and perfective stems") && flat.contains("light verb (kawəl, kedəl)"));
    check!(flat.contains("plural and oblique forms together") && flat.contains("mark the stress when it changes the meaning"));
    // handwriting: say how it is read first, and name letter-level slips in words
    check!(flat.contains("if the handwriting is ambiguous, first state how you read it."));
    check!(flat.contains("Describe letter-level spelling mistakes in words") && flat.contains("wrote ت where ټ is needed"));
    // the tutor's three labelled parts for handwritten Pashto, in order, and what is left out for a printed word
    let at = |k: &str| flat.find(k).unwrap_or(usize::MAX);
    check!(at("\"Corrections:\"") < at("\"Standard version:\"") && at("\"Standard version:\"") < at("\"Answer:\"") && at("\"Answer:\"") != usize::MAX);
    check!(flat.contains("add its simple meaning in the same brackets after an equals sign, as in (mafkūra = idea), so they need no dictionary"));
    check!(flat.contains("their whole message rewritten in correct, standard literary Pashto"));
    check!(flat.contains("leave out Corrections and Standard version"));
    check!(flat.contains("each starting on a new paragraph (after a blank line) with its label in bold (**Corrections:**)"));
    // Pashto is written in Pashto script, in Corrections and Standard version too, with a bracketed transliteration
    // (the key above) on first mention as a pronunciation aid
    check!(flat.contains("write all Pashto words, sentences, corrections and the standard version in Pashto script"));
    check!(flat.contains("In each answer, on first mention of a Pashto word or sentence add its transliteration in round brackets right after it as a pronunciation aid"));
    // Pashto letter forms, not Arabic ones; vowel marks only where needed; the quote copied as printed
    check!(flat.contains("with Pashto letter forms (ی ې ۍ ئ, ک, ه, ټ ډ ړ ڼ ښ ږ ځ څ), never Arabic ي or ك."));
    check!(flat.contains("Add vowel marks (zabar, zer, pesh) only where they tell two words apart or where the book prints them."));
    check!(flat.contains("quote (the marked Pashto, in Pashto script, exactly as written in the book, including its marks, without correcting it)"));
    check!(!flat.contains("always write Pashto") && !flat.contains("never in Arabic script") && !flat.contains("cannot draw") && !flat.contains("Latin transliteration"));
    check!(flat.contains("professional, encouraging Pashto guide") && flat.contains("kind, patient and encouraging"));
    // the Pashto prompt names letters in script; the others may mention the rule but need no Arabic letters
    let arabic = |s: &str| s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    check!(arabic(t));
    // explanations stay in English unless the reader asked in another language
    check!(flat.contains("Explain in English unless the reader wrote their question in another language"));
}

fn explain_prompt_counts_bare_circles() {
    let (p, _) = parse_queries(DEFAULT_QUERIES);
    let t = p[0].prompt.to_lowercase();
    check!(t.contains("circle"));
    check!(t.contains("need explanation"));
    check!(t.contains("grey"));
    // the JSON shape it describes is the schema's
    for k in ["items", "sources", "page", "box", "quote", "question", "answer", "source_kind"] {
        check!(p[0].prompt.contains(k));
    }
    // the box order is Gemini's native one, said outright
    check!(p[0].prompt.contains("[ymin, xmin, ymax, xmax]") && p[0].prompt.contains("0 to 1000"));
    // the box must enclose the whole mark: its circle, bracket or "?" and the words that belong to it
    check!(p[0].prompt.contains("WHOLE mark") && p[0].prompt.contains("circle, bracket or \"?\"") && p[0].prompt.contains("handwritten words"));
    // the rules around it are intact
    check!(p[0].prompt.contains("Skip a mark you cannot read") && p[0].prompt.contains("are already answered: skip them"));
    check!(p[0].prompt.contains("Never invent a source") && p[0].prompt.contains("source_kind (text, web or background)"));
}

fn bad_values_warn_and_skip() {
    let (p, w) = parse_queries("[a]\noutput = poem\nprompt = x\n[b]\nlabel = No prompt\n[c]\nprompt = fine\n");
    check!(p.len() == 1 && p[0].id == "c");
    check!(w.len() == 2);
    check!(w.iter().any(|s| s.contains("[a]") && s.contains("poem")));
    check!(w.iter().any(|s| s.contains("[b]") && s.contains("prompt")));
    let (p, w) = parse_queries("[a]\nprompt = x\npages = everywhere\n[b]\nprompt = x\nweb = maybe\n[c]\nprompt = x\nzzz = 1\n");
    check!(p.len() == 1 && p[0].id == "c");
    check!(w.len() == 3);
    // a duplicate id and a page-output preset that wants new marks
    let (p, w) = parse_queries("[a]\nprompt = x\n[a]\nprompt = y\n[b]\nprompt = x\noutput = page\npages = new-marks\n");
    check!(p.len() == 1 && p[0].prompt == "x" && w.len() == 2);
}

fn multiline_prompt() {
    let (p, w) = parse_queries("[a]\nlabel = A\nprompt = first line\n  second line\n\n  third after a blank\n# a comment\n  fourth\nweb = on\n");
    check!(w.is_empty());
    check!(p.len() == 1);
    check!(p[0].prompt == "first line\nsecond line\n\nthird after a blank\nfourth");
    check!(p[0].web);
    // an empty first line, and ';' and '#' kept inside a prompt
    let (p, _) = parse_queries("[a]\nprompt =\n  Use this; then that # not a comment\n  - bullet\n");
    check!(p.len() == 1 && p[0].prompt == "Use this; then that # not a comment\n- bullet");
}

fn query_defaults_and_overrides() {
    let (p, w) = parse_queries("\u{feff}; top\n[q]\nprompt = x\n");
    check!(w.is_empty() && p.len() == 1);
    check!(p[0].label == "q" && p[0].output == OutputKind::Page && p[0].pages == PagesSel::ThisPage);
    check!(p[0].context == ContextLevel::Nearby && !p[0].web && p[0].placement == Placement::After);
    let (p, w) = parse_queries(
        "[q]\nlabel = Q  ; shown\noutput = marks\npages = section\ncontext = whole-book\nweb = off\nplacement = before-document\nmodel = gemini-3.5-flash-lite\nprompt = x\n",
    );
    check!(w.is_empty() && p.len() == 1);
    check!(p[0].label == "Q" && p[0].output == OutputKind::Marks && p[0].pages == PagesSel::Section);
    check!(p[0].context == ContextLevel::WholeBook && !p[0].web && p[0].placement == Placement::BeforeDocument);
    check!(p[0].model.as_deref() == Some("gemini-3.5-flash-lite"));
    let (p, w) = parse_queries("[q]\ncontext = digest\nprompt = x\n");
    check!(w.is_empty() && p[0].context == ContextLevel::Digest);
    let (_, w) = parse_queries("[q]\ncontext = whole\nprompt = x\n");
    check!(w.len() == 1);
    let (p, w) = parse_queries("");
    check!(p.is_empty() && w.is_empty());
}

fn settings_defaults() {
    let (s, w) = parse_settings(DEFAULT_SETTINGS);
    check!(w.is_empty());
    check!(s.model == "gemini-3.8-flash" && s.monthly_cap == 8.0 && s.nearby_radius == 1);
    check!(s.thinking == "low");
    let pr = &s.prices["gemini-3.8-flash"];
    check!(pr.input_per_m == 0.75 && pr.output_per_m == 3.75 && pr.search_per_k == 14.0 && pr.free_searches == 5000);
    let (e, w) = parse_settings("");
    check!(w.is_empty() && e.monthly_cap == 8.0 && e.prices.contains_key("gemini-3.8-flash") && e.thinking == "low");
}

// fork: Digest
fn settings_digest_defaults() {
    let (s, w) = parse_settings("");
    check!(w.is_empty());
    check!(s.digest_model == "gemini-3.1-flash-lite" && s.digest_auto);
    check!(s.digest_min_pages == 60 && s.digest_chunk == 20 && s.recap_after_days == 3);
    let (d, w) = parse_settings(DEFAULT_SETTINGS);
    check!(w.is_empty());
    check!(d.digest_model == "gemini-3.1-flash-lite" && d.digest_auto && d.digest_min_pages == 60 && d.digest_chunk == 20 && d.recap_after_days == 3);
    for k in ["digest_model", "digest_auto", "digest_min_pages", "digest_chunk", "recap_after_days"] {
        check!(DEFAULT_SETTINGS.contains(k));
    }
    // the built-in prices are there without a [price] section in the file
    for (m, input, output) in [
        ("gemini-3.8-flash", 0.75, 3.75),
        ("gemini-3.5-flash-lite", 0.30, 2.50),
        ("gemini-3.1-flash-lite", 0.25, 1.50),
    ] {
        let p = s.prices.get(m);
        check!(p.map(|x| x.input_per_m) == Some(input));
        check!(p.map(|x| x.output_per_m) == Some(output));
        check!(p.map(|x| (x.search_per_k, x.free_searches)) == Some((14.0, 5000)));
    }
}

// fork: Digest
fn settings_digest_keys_parse() {
    let text = concat!(
        "digest_model = gemini-3.5-flash-lite\n",
        "digest_auto = off\n",
        "digest_min_pages = 90\n",
        "digest_chunk = 15\n",
        "recap_after_days = 0\n",
        "[price gemini-3.1-flash-lite]\n",
        "input_per_m = 0.40\n",
        "output_per_m = 2.00\n",
    );
    let (s, w) = parse_settings(text);
    check!(w.is_empty());
    check!(s.digest_model == "gemini-3.5-flash-lite" && !s.digest_auto);
    check!(s.digest_min_pages == 90 && s.digest_chunk == 15 && s.recap_after_days == 0);
    let p = &s.prices["gemini-3.1-flash-lite"];
    check!(p.input_per_m == 0.40 && p.output_per_m == 2.00 && p.search_per_k == 14.0 && p.free_searches == 5000);
    // the override is only for that model
    let q = &s.prices["gemini-3.8-flash"];
    check!(q.input_per_m == 0.75 && q.output_per_m == 3.75);

    // bad values keep their defaults and say which key was bad
    let (s, w) = parse_settings("digest_model =\ndigest_auto = maybe\ndigest_min_pages = x\ndigest_chunk = 300\nrecap_after_days = 999\n");
    check!(s.digest_model == "gemini-3.1-flash-lite" && s.digest_auto);
    check!(s.digest_min_pages == 60 && s.digest_chunk == 20 && s.recap_after_days == 3);
    for k in ["digest_model", "digest_auto", "digest_min_pages", "digest_chunk", "recap_after_days"] {
        check!(w.iter().any(|x| x.contains(k)));
    }
    let (s, w) = parse_settings("digest_chunk = 0\nrecap_after_days = 366\n");
    check!(s.digest_chunk == 20 && s.recap_after_days == 3 && w.len() == 2);
    // a book of at least one page: 0 would make every notebook a book (and an empty one a plan of nothing)
    let (s, w) = parse_settings("digest_min_pages = 0\n");
    check!(s.digest_min_pages == 1 && w.len() == 1 && w[0].contains("digest_min_pages"));
    digest_auto_accepts_common_spellings();
}

// fork: Digest
fn digest_auto_accepts_common_spellings() {
    for (v, want) in [("on", true), ("yes", true), ("1", true), ("off", false), ("no", false), ("0", false)] {
        let (s, w) = parse_settings(&format!("digest_auto = {v}\n"));
        check!(w.is_empty() && s.digest_auto == want);
    }
}

// fork: Digest
fn price_of_flash_lite_builtin() {
    use grimoire::ai_context::price_of;
    let s = AiSettings::default();
    let p = price_of(&s, "gemini-3.1-flash-lite");
    check!(p.input_per_m == 0.25 && p.output_per_m == 1.50);
    let (s, w) = parse_settings("");
    check!(w.is_empty());
    let p = price_of(&s, "gemini-3.5-flash-lite");
    check!(p.input_per_m == 0.30 && p.output_per_m == 2.50);
    // an unlisted model is still charged at the dearest listed price
    let p = price_of(&s, "not-listed");
    check!(p.input_per_m == 0.75 && p.output_per_m == 3.75);
}

fn thinking_setting_and_preset_override() {
    let (s, w) = parse_settings("thinking = high ; slow\n");
    check!(s.thinking == "high" && w.is_empty());
    // a bad value warns and keeps the default
    let (s, w) = parse_settings("thinking = deep\n");
    check!(s.thinking == "low" && w.len() == 1 && w[0].contains("thinking") && w[0].contains("deep"));
    // the default settings file says low, with a comment
    check!(DEFAULT_SETTINGS.contains("\nthinking = low\n"));
    // a preset's own value wins (the job reads it before the setting)
    let (p, w) = parse_queries("[a]\nprompt = x\nthinking = minimal\n[b]\nprompt = y\n[c]\nprompt = z\nthinking = deep\n");
    check!(p.len() == 3 && p[0].thinking.as_deref() == Some("minimal") && p[1].thinking.is_none() && p[2].thinking.is_none());
    check!(w.len() == 1 && w[0].contains("[c]") && w[0].contains("deep"));
}

fn settings_overrides_and_warnings() {
    let (s, w) = parse_settings("model = m1\nmonthly_cap = 5.5\nnearby_radius = 2\n[price m1]\ninput_per_m = 1.5\noutput_per_m = 7.5\n[price m2]\ninput_per_m = x\noutput_per_m = 1\n");
    check!(s.model == "m1" && s.monthly_cap == 5.5 && s.nearby_radius == 2);
    check!(s.prices["m1"].input_per_m == 1.5 && s.prices["m1"].search_per_k == 14.0 && s.prices["m1"].free_searches == 5000);
    check!(!s.prices.contains_key("m2"));
    check!(w.len() == 2);
    let (s, w) = parse_settings("monthly_cap = -3\nnearby_radius = 99\nfoo = 1\n[other]\nx = 1\n");
    check!(s.monthly_cap == 8.0 && s.nearby_radius == 5);
    check!(w.len() == 4);
}

fn init_writes_defaults() {
    let d = tmp_dir("init");
    let (p, s, w) = ai_load_or_init(&d.join("ai"));
    check!(p.len() == 7 && w.is_empty() && s.monthly_cap == 8.0);
    check!(std::fs::read_to_string(d.join("ai/queries.ini")).unwrap() == DEFAULT_QUERIES);
    check!(std::fs::read_to_string(d.join("ai/settings.ini")).unwrap() == DEFAULT_SETTINGS);
}

fn init_never_overwrites() {
    let d = tmp_dir("keep");
    std::fs::create_dir_all(&d).unwrap();
    let mine = "[mine]\nlabel = Mine\nprompt = my prompt\n";
    std::fs::write(d.join("queries.ini"), mine).unwrap();
    std::fs::write(d.join("settings.ini"), "monthly_cap = 3\n").unwrap();
    let (p, s, w) = ai_load_or_init(&d);
    // (the built-in Handwritten prompt follows the file's queries)
    check!(ids(&p) == ["mine", "handwritten", "vocab"] && p[0].prompt == "my prompt");
    check!(s.monthly_cap == 3.0 && w.is_empty());
    check!(std::fs::read_to_string(d.join("queries.ini")).unwrap() == mine);
    check!(std::fs::read_to_string(d.join("settings.ini")).unwrap() == "monthly_cap = 3\n");
    // an emptied queries.ini stays empty: the owner's choice, not a missing file
    std::fs::write(d.join("queries.ini"), "").unwrap();
    let (p, _, _) = ai_load_or_init(&d);
    check!(ids(&p) == ["handwritten", "vocab"]);
    check!(std::fs::read_to_string(d.join("queries.ini")).unwrap().is_empty());
}

fn marks_schema_is_valid_json() {
    let text = MARKS_SCHEMA.as_bytes();
    let mut toks = vec![JsonTok::default(); 512];
    let n = json_parse(text, &mut toks);
    check!(n > 0);
    toks.truncate(n.max(0) as usize);
    let props = json_get(text, &toks, 0, "properties");
    check!(props > 0);
    let items = json_get(text, &toks, props, "items");
    let sources = json_get(text, &toks, props, "sources");
    check!(items > 0 && sources > 0);
    check!(toks[items as usize].type_ == JsonType::Object);
    let item = json_get(text, &toks, items, "items");
    let ip = json_get(text, &toks, item, "properties");
    for k in ["page", "box", "quote", "question", "answer", "source_kind", "sources"] {
        check!(json_get(text, &toks, ip, k) > 0);
    }
    let bx = json_get(text, &toks, ip, "box");
    let desc = json_get(text, &toks, bx, "description");
    check!(desc > 0);
    let mut d = Vec::new();
    check!(json_string(text, &toks[desc as usize], &mut d, 1 << 12) && String::from_utf8_lossy(&d).contains("ymin, xmin, ymax, xmax"));
    let req = json_get(text, &toks, 0, "required");
    check!(req > 0 && toks[req as usize].size == 2);
}

fn ids(p: &[Preset]) -> Vec<&str> {
    p.iter().map(|x| x.id.as_str()).collect()
}

fn handwritten_is_built_in() {
    let d = tmp_dir("hw");
    let (p, _, w) = ai_load_or_init(&d.join("ai"));
    check!(w.is_empty());
    check!(ids(&p) == ["explain-marks", "check-notes", "background-brief", "quiz-me", "pashto", "handwritten", "vocab"]);
    let h = &p[5];
    check!(h.id == HANDWRITTEN_ID && h.label == "Handwritten prompt");
    check!(h.output == OutputKind::Marks && h.pages == PagesSel::ThisPage && h.context == ContextLevel::Nearby && h.web);
    check!(h.placement == Placement::After && h.model.is_none() && h.thinking.as_deref() == Some("medium"));
    for k in ["PROMPT", "even if it is grey", "\"prompts\"", "not sure"] {
        check!(h.prompt.contains(k));
    }
    check!(h.prompt == handwritten_preset().prompt);
    check!(!preset_is_own(h));
    // a queries.ini with its own [handwritten] wins
    let d = tmp_dir("hw-own");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("queries.ini"), "[handwritten]\nlabel = Mine\nprompt = x\n").unwrap();
    let (p, _, _) = ai_load_or_init(&d);
    check!(ids(&p) == ["handwritten", "vocab"] && p[0].label == "Mine");
}

fn own_presets_round_trip() {
    let d = tmp_dir("own");
    let ai = d.join("ai");
    let id = my_preset_save(&ai, "Explain simply", "Explain this like\nI'm new to economics");
    check!(id == Ok("my-explain-simply".to_string()));
    let (p, _, w) = ai_load_or_init(&ai);
    check!(w.is_empty());
    let m = p.last().unwrap();
    check!(m.id == "my-explain-simply" && m.label == "Explain simply" && preset_is_own(m));
    check!(m.output == OutputKind::Marks && m.pages == PagesSel::ThisPage && m.context == ContextLevel::Nearby && m.web);
    check!(m.placement == Placement::After && m.thinking.as_deref() == Some("medium"));
    check!(m.prompt.contains("\"Explain this like I'm new to economics\""));
    check!(m.prompt.contains(MARKS_JSON_RULES));
    check!(m.prompt == own_preset_prompt("Explain this like I'm new to economics"));
    check!(my_preset_delete(&ai, "my-explain-simply"));
    let (p, _, _) = ai_load_or_init(&ai);
    check!(!ids(&p).contains(&"my-explain-simply"));
    check!(!my_preset_delete(&ai, "my-explain-simply"));
    check!(!my_preset_delete(&ai, "explain-marks"));
}

fn save_cleans_and_uniquifies_names() {
    let d = tmp_dir("clean");
    let ai = d.join("ai");
    check!(my_preset_save(&ai, "  ", "do it").is_err());
    check!(my_preset_save(&ai, "Name", "").is_err());
    check!(my_preset_save(&ai, "Name", " \n ").is_err());
    check!(my_preset_save(&ai, "Explain simply", "a") == Ok("my-explain-simply".to_string()));
    check!(my_preset_save(&ai, "Explain simply", "b") == Ok("my-explain-simply-2".to_string()));
    check!(my_preset_save(&ai, "Explain simply", "c") == Ok("my-explain-simply-3".to_string()));
    check!(my_preset_save(&ai, "a]b=c\nd", "x").is_ok());
    check!(my_preset_save(&ai, &"w".repeat(200), "x").is_ok());
    check!(my_preset_save(&ai, "!!!", "x") == Ok("my-preset".to_string()));
    let (p, _, w) = ai_load_or_init(&ai);
    check!(w.is_empty());
    let label = |id: &str| p.iter().find(|x| x.id == id).map(|x| x.label.clone());
    check!(label("my-abcd") == Some("abcd".to_string()));
    let long = p.iter().find(|x| x.id.starts_with("my-www")).unwrap();
    check!(long.label == "w".repeat(40) && long.id.len() == 3 + 30);
    check!(label("my-preset") == Some("!!!".to_string()));
    // the instruction is one line, cut to 1000 chars
    my_preset_save(&ai, "Long", &format!("  {}  ", "i".repeat(1500))).unwrap();
    let (p, _, _) = ai_load_or_init(&ai);
    let l = p.iter().find(|x| x.id == "my-long").unwrap();
    check!(l.prompt.contains(&format!("\"{}\"", "i".repeat(1000))));
}

fn resetting_queries_keeps_own_presets() {
    let d = tmp_dir("reset");
    let ai = d.join("ai");
    my_preset_save(&ai, "Mine", "do it").unwrap();
    std::fs::create_dir_all(&ai).unwrap();
    std::fs::write(ai.join("queries.ini"), "garbage").unwrap();
    std::fs::remove_file(ai.join("queries.ini")).unwrap();
    let (p, _, _) = ai_load_or_init(&ai);
    check!(std::fs::read_to_string(ai.join("queries.ini")).unwrap() == DEFAULT_QUERIES);
    check!(ids(&p) == ["explain-marks", "check-notes", "background-brief", "quiz-me", "pashto", "handwritten", "vocab", "my-mine"]);
}

fn my_sections_reserved_in_queries() {
    let (p, w) = parse_queries("[my-x]\nlabel=X\noutput=page\npages=this-page\ncontext=nearby\nweb=off\nprompt=p\n");
    check!(p.is_empty());
    check!(w.len() == 1 && w[0].contains("reserved") && w[0].contains("[my-x]"));
}

fn preset_name_prefill() {
    check!(preset_name_from("explain this like I'm new to economics") == "explain this like I'm");
    check!(preset_name_from("  hi\n there ") == "hi there");
    check!(preset_name_from("") == "");
    check!(preset_name_from(&"x".repeat(100)) == "x".repeat(40));
}

fn prompt_schema_is_valid_json() {
    let text = PROMPT_MARKS_SCHEMA.as_bytes();
    let mut toks = vec![JsonTok::default(); 512];
    let n = json_parse(text, &mut toks);
    check!(n > 0);
    toks.truncate(n.max(0) as usize);
    let req = json_get(text, &toks, 0, "required");
    check!(req > 0 && toks[req as usize].size == 3);
    let props = json_get(text, &toks, 0, "properties");
    check!(json_get(text, &toks, props, "items") > 0 && json_get(text, &toks, props, "sources") > 0);
    let pr = json_get(text, &toks, props, "prompts");
    check!(pr > 0);
    let item = json_get(text, &toks, pr, "items");
    let ip = json_get(text, &toks, item, "properties");
    check!(json_get(text, &toks, ip, "id") > 0 && json_get(text, &toks, ip, "text") > 0);
}

fn typed_preset_wraps_text() {
    let t = typed_preset("compare this with chapter 2");
    check!(t.id == TYPED_ID && TYPED_ID == "typed" && t.label == "Typed prompt");
    check!(t.output == OutputKind::Marks && t.pages == PagesSel::ThisPage && t.context == ContextLevel::Nearby && t.web);
    check!(t.placement == Placement::After && t.model.is_none() && t.thinking.as_deref() == Some("medium"));
    check!(t.prompt.contains("compare this with chapter 2") && t.prompt.contains(MARKS_JSON_RULES));
    check!(t.prompt == own_preset_prompt("compare this with chapter 2"));
    check!(!preset_is_own(&t));
    // one line, cut to 1000 characters
    let long = "x".repeat(1200);
    check!(typed_preset(&long).prompt == own_preset_prompt(&"x".repeat(1000)));
    check!(typed_preset("  a\nb\r\nc  ").prompt == own_preset_prompt("a b c"));
}

#[test]
fn test_ask_presets() {
    run!(defaults_parse_clean);
    run!(explain_prompt_counts_bare_circles);
    run!(web_prompts_demand_a_search_for_fresh_facts);
    run!(pashto_preset);
    run!(bad_values_warn_and_skip);
    run!(multiline_prompt);
    run!(query_defaults_and_overrides);
    run!(settings_defaults);
    run!(settings_digest_defaults); // fork: Digest
    run!(settings_digest_keys_parse); // fork: Digest
    run!(price_of_flash_lite_builtin); // fork: Digest
    run!(settings_overrides_and_warnings);
    run!(thinking_setting_and_preset_override);
    run!(init_writes_defaults);
    run!(init_never_overwrites);
    run!(marks_schema_is_valid_json);
    run!(handwritten_is_built_in);
    run!(own_presets_round_trip);
    run!(save_cleans_and_uniquifies_names);
    run!(resetting_queries_keeps_own_presets);
    run!(my_sections_reserved_in_queries);
    run!(preset_name_prefill);
    run!(prompt_schema_is_valid_json);
    run!(typed_preset_wraps_text);
    done();
}

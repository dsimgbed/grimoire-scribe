//! Book digest: the per-PDF digest file, its store and the reading position, digest.rs. Pure text handling.

mod testlib;
use grimoire::digest::*;
use testlib::*;

fn tmp_dir(name: &str) -> std::path::PathBuf {
    let d = std::path::PathBuf::from(tl_tmp()).join(format!("digest-format-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn entry(first: u32, last: u32, title: &str) -> DigestEntry {
    DigestEntry {
        first,
        last,
        title: title.to_string(),
        source: "links".to_string(),
        model: "gemini-3.1-flash-lite".to_string(),
        built: "2026-12-04T10:12:00Z".to_string(),
        summary: "A one-line summary; with a semicolon and a # hash".to_string(),
        terms: "containment — Kennan; containment — policy".to_string(),
        argument: "The main claim of the chapter".to_string(),
    }
}

fn digest_auto_off_at_reads_the_top_only() {
    let dir = std::path::PathBuf::from(tl_tmp()).join(format!("auto-off-at-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    check!(!digest_auto_off_at(&dir, "k1")); // missing file
    let mut d = Digest::new("k1");
    d.pdf = "x".repeat(3000);
    d.pages = 3;
    d.auto_off = true;
    digest_save(&dir, &d).unwrap();
    check!(digest_auto_off_at(&dir, "k1")); // after a long pdf line that fits in 4 KiB
    d.auto_off = false;
    digest_save(&dir, &d).unwrap();
    check!(!digest_auto_off_at(&dir, "k1"));
    // an `auto = off` line below a section is not a top key
    std::fs::write(digest_path(&dir, "k2"), "# Grimoire digest\nversion = 1\n[chapter 1-2]\nauto = off\n").unwrap();
    check!(!digest_auto_off_at(&dir, "k2"));
    std::fs::write(digest_path(&dir, "k3"), "# Grimoire digest\nauto = on\n").unwrap();
    check!(!digest_auto_off_at(&dir, "k3"));
}

fn digest_round_trip() {
    let mut d = Digest::new("sha256:abcdef");
    d.pdf = "sha256:abcdef:12345".to_string();
    d.pages = 312;
    d.put(entry(23, 47, "The Long Telegram"));
    d.put(entry(48, 60, "Chapter two"));
    let text = digest_to_text(&d);
    check!(text.starts_with("# Grimoire book digest"));
    check!(text.contains("version = 1"));
    check!(text.contains("pdf = sha256:abcdef:12345"));
    check!(text.contains("pages = 312"));
    check!(text.contains("[chapter 23-47]") && text.contains("[chapter 48-60]"));

    let p = digest_parse(&text);
    check!(p.key.is_empty() && p.pdf == d.pdf && p.pages == 312 && p.entries.len() == 2);
    let a = p.entry(23, 47);
    check!(a.map(|e| e.title.as_str()) == Some("The Long Telegram"));
    check!(a.map(|e| e.source.as_str()) == Some("links"));
    check!(a.map(|e| e.built.as_str()) == Some("2026-12-04T10:12:00Z"));
    check!(a.map(|e| e.summary.as_str()) == Some("A one-line summary; with a semicolon and a # hash"));
    check!(a.map(|e| e.model.as_str()) == Some("gemini-3.1-flash-lite"));
    check!(p.entry(23, 48).is_none() && p.entry(1, 2).is_none());

    let ai = tmp_dir("round");
    check!(digest_path(&ai, &d.key) == ai.join("digests").join("sha256:abcdef.ini"));
    check!(digest_save(&ai, &d).is_ok());
    let l = digest_load(&ai, &d.key);
    check!(l.key == d.key && l.pdf == d.pdf && l.pages == 312 && l.entries.len() == 2);
    check!(l.entry(48, 60).map(|e| e.title.as_str()) == Some("Chapter two"));
    // a save normalises the order, but a second save of what was loaded is the same text
    check!(digest_to_text(&l) == text);
}

fn digest_keeps_unknown_sections_and_keys() {
    let text = concat!(
        "# a top comment\n",
        "version = 1\n",
        "pdf = sha256:aa:100\n",
        "pages = 10\n",
        "future_top = keep me\n",
        "\n",
        "[chapter 1-2]\n",
        "title = A\n",
        "source = links\n",
        "model = m\n",
        "built = t\n",
        "summary = s; still a value\n",
        "terms = t\n",
        "argument = a\n",
        "future_chapter = keep this too\n",
        "\n",
        "[text 3]\n",
        "line = xyz\n",
        "\n",
        "[split]\n",
        "1 = Intro\n",
        "future_split = keep as well\n",
    );
    let d = digest_parse(text);
    check!(d.entries.len() == 1 && d.split.len() == 1);
    check!(d.entry(1, 2).map(|e| e.summary.as_str()) == Some("s; still a value"));
    check!(d.split[0].0 == 1 && d.split[0].1 == "Intro");
    let out = digest_to_text(&d);
    for k in [
        "# a top comment",
        "future_top = keep me",
        "future_chapter = keep this too",
        "[text 3]",
        "line = xyz",
        "future_split = keep as well",
    ] {
        check!(out.contains(k));
    }
    // nothing is lost by a second parse/write either
    let again = digest_to_text(&digest_parse(&out));
    check!(again == out);
}

fn digest_multiline_summary_escaped() {
    let mut e = entry(1, 2, "A title");
    e.summary = "one\\two\nthree".to_string();
    e.terms = "first\nsecond".to_string();
    let mut d = Digest::new("k");
    d.put(e);
    let text = digest_to_text(&d);
    check!(text.contains("summary = one\\\\two\\nthree"));
    check!(text.contains("terms = first\\nsecond"));
    check!(!text.contains("one\\two\nthree"));
    let p = digest_parse(&text);
    let got = p.entry(1, 2);
    check!(got.map(|x| x.summary.as_str()) == Some("one\\two\nthree"));
    check!(got.map(|x| x.terms.as_str()) == Some("first\nsecond"));
    // a literal newline in a value file is not continued: only the escape is
    let literal = digest_parse("[chapter 1-2]\nsummary = a\nb\n");
    check!(literal.entry(1, 2).map(|x| x.summary.as_str()) == Some("a"));
}

fn digest_put_replaces_same_range() {
    let mut d = Digest::new("k");
    d.put(entry(10, 20, "first"));
    d.put(entry(30, 40, "other"));
    d.put(entry(10, 20, "replaced"));
    check!(d.entries.len() == 2);
    check!(d.entry(10, 20).map(|e| e.title.as_str()) == Some("replaced"));
    check!(d.entry(30, 40).map(|e| e.title.as_str()) == Some("other"));
    check!(d.entries[0].first <= d.entries[1].first);
}

fn digest_corrupt_file_loads_empty() {
    let ai = tmp_dir("corrupt");
    let key = "k1";
    let p = digest_path(&ai, key);
    let miss = digest_load(&ai, key);
    check!(miss.key == key && miss.entries.is_empty() && miss.pages == 0 && miss.pdf.is_empty());

    std::fs::create_dir_all(p.parent().unwrap_or(&ai)).unwrap_or(());
    std::fs::write(&p, "not an ini at all\n").unwrap_or(());
    let bad = digest_load(&ai, key);
    check!(bad.key == key && bad.entries.is_empty() && bad.split.is_empty());

    // a file over the cap is corrupt, not partly read, and a load never truncates it
    let big = vec![b'x'; 256 * 1024 + 1];
    std::fs::write(&p, &big).unwrap_or(());
    check!(digest_load(&ai, key).entries.is_empty());
    check!(std::fs::read(&p).ok().map(|b| b.len()) == Some(big.len()));
}

fn digest_save_refuses_over_256k() {
    let mut d = Digest::new("big");
    let mut e = entry(1, 2, "huge");
    e.summary = "x".repeat(256 * 1024 + 1);
    d.put(e);
    let ai = tmp_dir("big");
    check!(digest_to_text(&d).len() > 256 * 1024);
    check!(digest_save(&ai, &d).is_err());
    check!(!digest_path(&ai, "big").exists());
}

fn reading_round_trip() {
    let ai = tmp_dir("read");
    check!(reading_load(&ai, "nb1").is_none());
    let r = ReadingPos { last_read: 1764842400, page_id: 42 };
    check!(reading_save(&ai, "nb1", &r).is_ok());
    let got = reading_load(&ai, "nb1");
    check!(got.map(|x| (x.last_read, x.page_id)) == Some((r.last_read, r.page_id)));
    let text = std::fs::read_to_string(ai.join("reading").join("nb1.ini")).unwrap_or_default();
    check!(text.contains("last_read = 1764842400") && text.contains("page = 42"));
    // bad numbers, and an id that could leave the folder, are refused
    std::fs::write(ai.join("reading").join("nb1.ini"), "last_read = x\npage = 1\n").unwrap_or(());
    check!(reading_load(&ai, "nb1").is_none());
    check!(reading_save(&ai, "../evil", &r).is_err());
}

fn digest_split_status_round_trip() {
    let ai = tmp_dir("split-status");
    let mut d = Digest::new("k");
    d.pages = 9;
    // no proposal: no status line, and a plain digest is "not accepted"
    check!(!digest_to_text(&d).contains("split_status"));
    check!(!digest_parse(&digest_to_text(&d)).split_accepted);
    // a proposal is written as `proposed`, an accepted one as `accepted`, both beside the [split] map
    d.split = vec![(1, "Intro".to_string()), (30, "Part Two".to_string())];
    let text = digest_to_text(&d);
    check!(text.contains("\nsplit_status = proposed\n") && text.contains("[split]\n1 = Intro\n30 = Part Two\n"));
    let back = digest_parse(&text);
    check!(!back.split_accepted && back.split == d.split);
    d.split_accepted = true;
    check!(digest_to_text(&d).contains("\nsplit_status = accepted\n"));
    check!(digest_save(&ai, &d).is_ok());
    let loaded = digest_load(&ai, "k");
    check!(loaded.split_accepted && loaded.split.len() == 2);
    // the status is no unknown line: it is written once, and a second round changes nothing
    let once = digest_to_text(&loaded);
    check!(once.matches("split_status").count() == 1 && digest_to_text(&digest_parse(&once)) == once);
    // a file from before the status existed (a [split] and no status) reads as a proposal
    let old = digest_parse("version = 1\npdf = x\npages = 3\n\n[split]\n2 = Two\n");
    check!(!old.split_accepted && old.split.len() == 1);
    // cleared again: no split, not accepted
    let mut cleared = loaded;
    cleared.split.clear();
    cleared.split_accepted = false;
    check!(!digest_to_text(&cleared).contains("split"));
}

fn digest_failures_round_trip() {
    let mut d = Digest::new("sha256:abcdef");
    d.pdf = "sha256:abcdef:12345".to_string();
    d.pages = 100;
    d.put(entry(1, 20, "One"));
    d.note_failure(21, 40, "2026-12-04T10:00:00Z");
    d.note_failure(21, 40, "2026-12-05T11:30:00Z");
    d.note_failure(41, 60, "2026-12-05T11:31:00Z");
    check!(d.failure(21, 40).map(|f| (f.tries, f.last_try.as_str())) == Some((2, "2026-12-05T11:30:00Z")));
    check!(d.failure(41, 60).map(|f| f.tries) == Some(1) && d.failure(1, 20).is_none());
    let text = digest_to_text(&d);
    check!(text.contains("[failed 21-40]\ntries = 2\nlast = 2026-12-05T11:30:00Z\n"));
    check!(text.contains("[failed 41-60]"));
    let p = digest_parse(&text);
    check!(p.failed == d.failed && p.entries.len() == 1);
    check!(digest_to_text(&p) == text);

    // a key this version does not know inside a failure section is kept; a bad range is an unknown section
    let more = format!("{text}\n[failed 0-3]\ntries = 9\n\n[failed 8-5]\ntries = 9\n");
    let q = digest_parse(&more);
    check!(q.failed == d.failed);
    let again = digest_to_text(&q);
    check!(again.contains("[failed 0-3]\ntries = 9") && again.contains("[failed 8-5]\ntries = 9"));
    let odd = text.replace("last = 2026-12-05T11:30:00Z\n", "last = 2026-12-05T11:30:00Z\nnote = kept\n");
    check!(digest_to_text(&digest_parse(&odd)) == odd);

    // a build clears the record; retain_ranges drops what the plan no longer has
    d.put(entry(21, 40, "Two"));
    check!(d.failure(21, 40).is_none() && d.failure(41, 60).is_some());
    d.put(entry(61, 80, "Four"));
    check!(d.retain_ranges(&[(1, 20), (21, 40)]) == 1 && d.entries.len() == 2 && d.failed.is_empty());

    let ai = tmp_dir("failed");
    let mut e = Digest::new("sha256:fail");
    e.note_failure(3, 9, "2026-12-04T10:00:00Z");
    check!(digest_save(&ai, &e).is_ok());
    check!(digest_load(&ai, "sha256:fail").failure(3, 9).map(|f| f.tries) == Some(1));
}

fn digest_auto_round_trip() {
    let ai = tmp_dir("auto");
    let mut d = Digest::new("sha-x");
    check!(!d.auto_off);
    check!(!digest_to_text(&d).contains("auto"));
    d.auto_off = true;
    let text = digest_to_text(&d);
    check!(text.lines().any(|l| l == "auto = off"));
    check!(digest_parse(&text).auto_off);
    check!(digest_to_text(&digest_parse(&text)).matches("auto =").count() == 1);
    check!(digest_save(&ai, &d).is_ok());
    let loaded = digest_load(&ai, "sha-x");
    check!(loaded.auto_off && loaded.entries.is_empty() && loaded.pages == 0);
    check!(!digest_parse("key = k\nauto = on\n").auto_off);
    let u = digest_parse("key = k\nauto = off\n[unknown]\nx = 1\n");
    check!(u.auto_off);
    let out = digest_to_text(&u);
    check!(out.contains("[unknown]\nx = 1\n") && out.contains("auto = off"));
    check!(!out.contains("auto = on"));
}

#[test]
fn test_digest_format() {
    run!(digest_auto_off_at_reads_the_top_only);
    run!(digest_round_trip);
    run!(digest_keeps_unknown_sections_and_keys);
    run!(digest_multiline_summary_escaped);
    run!(digest_put_replaces_same_range);
    run!(digest_corrupt_file_loads_empty);
    run!(digest_save_refuses_over_256k);
    run!(reading_round_trip);
    run!(digest_split_status_round_trip);
    run!(digest_failures_round_trip);
    run!(digest_auto_round_trip);
    done();
}

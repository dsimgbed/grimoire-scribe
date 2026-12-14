// test_update.c: Settings > Updates' pure parts: versions as KPM orders them (as tools/kpm-package.py
// encodes them), the newest Grimoire in `kpm search grimoire`'s output, and the request file. And the
// release feed's (update.rs): its answer read for each branch, the notes' first lines, the day's answer.
mod testlib;
use grimoire::prelude::*;
use testlib::*;

fn versions_order_as_kpm_orders_them() {
    let mut k = [0u32; 3];
    check!(update_version_key("2.0.0-beta.5", &mut k) && k[0] == 2 && k[1] == 0 && k[2] == 1005);
    check!(update_version_key("2.0.0-rc.1", &mut k) && k[2] == 5001);
    check!(update_version_key("2.0.0", &mut k) && k[2] == 9999);
    check!(update_version_key("2.0.1", &mut k) && k[2] == 19999);
    check!(update_version_key("1.2.0", &mut k) && k[0] == 1 && k[1] == 2 && k[2] == 9999);
    check!(!update_version_key("2.0", &mut k) && !update_version_key("2.0.0-beta.01", &mut k));
    // 2.0.0-beta.0, the first public beta, is 2.0.1000, before beta.1 and every rc
    check!(update_version_key("2.0.0-beta.0", &mut k) && k == [2, 0, 1000]);
    check!(update_version_cmp("2.0.0-beta.0", "2.0.0-beta.1") < 0 && update_version_cmp("2.0.0-beta.0", "1.2.0") > 0);
    check!(!update_version_key("2.0.0-alpha.1", &mut k) && !update_version_key("2.0.0-beta.1000", &mut k) && !update_version_key("v2.0.0", &mut k));
    // (The C also asks with NULL: Rust has no NULL string.)
    check!(!update_version_key("2.0.0 ", &mut k) && !update_version_key("", &mut k));
    check!(update_version_cmp("2.0.0-beta.4", "2.0.0-beta.5") < 0);
    check!(update_version_cmp("2.0.0-beta.9", "2.0.0-rc.1") < 0);
    check!(update_version_cmp("2.0.0-rc.3", "2.0.0") < 0);
    check!(update_version_cmp("2.0.0", "2.0.1-beta.1") < 0); // a hotfix's beta is newer than the release
    check!(update_version_cmp("2.0.1", "2.1.0-beta.1") < 0);
    check!(update_version_cmp("1.2.0", "2.0.0-beta.1") < 0);
    check!(update_version_cmp("2.0.0-beta.5", "2.0.0-beta.5") == 0);
    check!(update_version_cmp("junk", "1.0.0") < 0 && update_version_cmp("1.0.0", "junk") > 0);
    check!(update_is_prerelease("2.0.0-beta.5") && update_is_prerelease("2.0.0-rc.2") && !update_is_prerelease("2.0.0"));
}

fn the_newest_grimoire_in_kpms_search() {
    let mut v = String::new();
    // As KPM 0.2 prints it: an INFO line, then a line per package found, colour codes about.
    let out = "\x1b[32mFound 3 package(s) for grimoire:\x1b[0m\n\
               \x20 - grimoire (Grimoire): Handwriting notebooks for the jailbroken Kindle Scribe. 2.0.0-beta.4\r\n\
               \x1b[32m  - grimoire (Grimoire): Handwriting notebooks for the jailbroken Kindle Scribe. 2.0.0-beta.6\x1b[0m\n\
               \x20 - grimoire (Grimoire): Handwriting notebooks for the jailbroken Kindle Scribe. 1.2.0\n\
               \x20 - grimoire-tools (Grimoire tools): Not ours 9.9.9\n";
    check!(update_latest(out, &mut v) && v == "2.0.0-beta.6");
    check!(!update_latest("Could not find any packages for 'grimoire'\n", &mut v) && v.is_empty());
    check!(!update_latest("  - grimoire (Grimoire): a description with no version\n", &mut v));
    // (The C also asks with NULL: Rust has no NULL string.)
    check!(!update_latest("", &mut v));
}

fn the_request_is_written_for_the_launcher() {
    let path = format!("{}/grimoire-update-{}", tl_tmp(), std::process::id());
    let script = format!("{}/no-such-update.sh", tl_tmp());
    update_init(Some(&script), Some(&path));
    check!(!update_available() && !update_check(true)); // no script: no updates here
    check!(update_request(true) == 0);
    let text = read_file(&path);
    check!(text.as_deref() == Some(&b"preview\n"[..]));
    check!(update_request(false) == 0);
    let text = read_file(&path);
    check!(text.as_deref() == Some(&b"stable\n"[..]));
    let _ = std::fs::remove_file(&path);
}

// The release feed (update.rs): a forge's list of releases, trimmed from a real answer, with the hosts
// replaced (tests/release-curl, which the scenarios' stand-in for curl serves).
const NEWER: &[u8] = include_bytes!("../../tests/release-curl/newer.json");
const OLD: &[u8] = include_bytes!("../../tests/release-curl/old.json");
const NOT_A_LIST: &[u8] = include_bytes!("../../tests/release-curl/notalist.json");
/// The feed's own release pages (`ReleaseFeed::pages`), as the scenarios' GRIMOIRE_SIM_RELEASE_PAGES.
const PAGES: &str = "https://forge.example/example/grimoire/releases/";
const PAGE: &str = "https://forge.example/example/grimoire/releases/tag/";
const FEED: ReleaseFeed = ReleaseFeed { url: "https://releases.example/list", pages: &[PAGES] };

fn a_feed_offers_each_branch_its_newest() {
    // Preview takes the beta; Stable the release, never a beta. The draft (9.2.0), the tag that is no
    // version ("nightly") and the newest release of all, whose page is another project's (9.5.0), are
    // passed over.
    let got = update_feed_read(NEWER, FEED);
    check!(got.is_some());
    let got = got.unwrap_or_default();
    let p = got.newest(true).cloned().unwrap_or_default();
    check!(p.version == "9.1.0-beta.1");
    check!(p.page == format!("{PAGE}v9.1.0-beta.1"));
    check!(p.notes == "The Ink pen, a pen that follows your pressure. Every text in Spanish");
    let st = got.newest(false).cloned().unwrap_or_default();
    check!(st.version == "9.0.0" && st.page == format!("{PAGE}v9.0.0"));
    check!(st.notes == "The first release of Grimoire 9: Grimoire, the handwritten-notebook app, with pages that turn *twice* as fast.");
    // Read for another project's pages, the same answer offers that project's release alone.
    let other = update_feed_read(NEWER, ReleaseFeed { pages: &["https://forge.example/someone-else/grimoire/releases/"], ..FEED }).unwrap_or_default();
    check!(other.newest(false).map(|r| r.version.as_str()) == Some("9.5.0") && other.newest(true) == other.newest(false));
    // Older than this version on both branches: each still names its newest (the page then says up to date).
    let got = update_feed_read(OLD, FEED).unwrap_or_default();
    check!(got.newest(true).map(|r| r.version.as_str()) == Some("2.3.0-beta.2"));
    check!(got.newest(false).map(|r| r.version.as_str()) == Some("2.2.0"));
    check!(update_version_cmp("2.2.0", "2.3.0") < 0 && update_version_cmp("2.3.0-beta.2", "2.3.0") < 0);
    // An error object, a page of HTML, a cut answer: no answer at all. An empty list: nothing offered.
    check!(update_feed_read(NOT_A_LIST, FEED).is_none());
    check!(update_feed_read(b"<html><body>Rate limited</body></html>", FEED).is_none());
    check!(update_feed_read(&NEWER[..NEWER.len() / 2], FEED).is_none());
    check!(update_feed_read(b"", FEED).is_none());
    check!(update_feed_read(b"[]", FEED) == Some(FeedAnswer::default()));
}

fn one(tag: &str, pre: bool, page: &str) -> String {
    format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":{pre},"html_url":"{page}","body":"Notes of {tag}."}}"#)
}

fn a_feed_picks_by_version_and_flag() {
    const R: &str = "https://f.example/o/r/releases/";
    const RF: ReleaseFeed = ReleaseFeed { url: "https://f.example/api/o/r/releases", pages: &[R] };
    let at = |name: &str| format!("{R}tag/{name}");
    // Out of order, a tag without its "v", a release whose flag says prerelease, an RC: by version.
    let list = format!(
        "[{},{},{},{},{}]",
        one("v9.0.1", false, &at("a")),
        one("9.0.3", false, &at("b")),
        one("v9.0.4", true, &at("c")),
        one("v9.0.5-rc.2", false, &at("d")),
        one("v9.0.2", false, &at("e"))
    );
    let got = update_feed_read(list.as_bytes(), RF).unwrap_or_default();
    check!(got.newest(true).map(|r| r.version.as_str()) == Some("9.0.5-rc.2"));
    check!(got.newest(false).map(|r| (r.version.as_str(), r.page.clone())) == Some(("9.0.3", at("b"))));
    // A page a card cannot show (not https, a space in it, longer than RELEASE_PAGE_MAX) takes its release out.
    let long = format!("{R}{}", "x".repeat(RELEASE_PAGE_MAX));
    let list = format!(
        "[{},{},{},{}]",
        one("v9.1.0", false, "http://f.example/o/r/releases/tag/plain"),
        one("v9.0.9", false, &at("a b")),
        one("v9.0.8", false, &long),
        one("v9.0.7", false, &at("ok"))
    );
    let got = update_feed_read(list.as_bytes(), RF).unwrap_or_default();
    check!(got.newest(false).map(|r| r.version.as_str()) == Some("9.0.7"));
    // Tags no version: "v9", "9.0", "v9.0.0-alpha.1", "vv9.0.0".
    let list = format!("[{},{},{},{}]", one("v9", false, &at("a")), one("9.0", false, &at("b")),
        one("v9.0.0-alpha.1", true, &at("c")), one("vv9.0.0", false, &at("d")));
    check!(update_feed_read(list.as_bytes(), RF) == Some(FeedAnswer::default()));
    // Items that are no objects, and a release with no tag, are passed over; the rest are read.
    let list = format!(r#"[1,"x",null,{{"html_url":"{}"}},{}]"#, at("n"), one("v9.0.0", false, &at("a")));
    check!(update_feed_read(list.as_bytes(), RF).unwrap_or_default().newest(false).map(|r| r.version.as_str()) == Some("9.0.0"));
    // The newest release of each branch is taken with no notes when its body is missing (the beta, newest of
    // all) or null (the release, newest of the stable branch).
    let list = format!(
        r#"[{{"tag_name":"v9.4.0-beta.1","draft":false,"prerelease":true,"html_url":"{}"}},{{"tag_name":"v9.3.0","draft":false,"prerelease":false,"html_url":"{}","body":null}},{}]"#,
        at("p"), at("n"), one("v9.0.0", false, &at("a")));
    let got = update_feed_read(list.as_bytes(), RF).unwrap_or_default();
    check!(got.newest(true).map(|r| (r.version.as_str(), r.notes.as_str())) == Some(("9.4.0-beta.1", "")));
    check!(got.newest(false).map(|r| (r.version.as_str(), r.notes.as_str())) == Some(("9.3.0", "")));
}

fn only_the_feeds_own_pages() {
    // A page is the feed's when it starts with its pages and goes on after them; elsewhere it never is:
    // another host, another project on the same host, a look-alike path, a page that is the start alone.
    check!(update_page_in(PAGES, &format!("{PAGE}v9.0.0")));
    for page in ["https://elsewhere.example/grimoire.apk", "https://forge.example/someone-else/grimoire/releases/tag/v9.0.0",
        "https://forge.example/example/grimoire/releases-of-others/v9", "https://forge.example/example/grimoire/releases/",
        "https://forge.example.evil.example/example/grimoire/releases/tag/v9", "http://forge.example/example/grimoire/releases/tag/v9",
        // (a path a browser would read as a page above the start: dot segments, escapes, backslashes, a query)
        "https://forge.example/example/grimoire/releases/../../someone-else/grimoire",
        "https://forge.example/example/grimoire/releases/tag/../../../../evil/app",
        "https://forge.example/example/grimoire/releases/%2e%2e/%2e%2e/evil/app",
        "https://forge.example/example/grimoire/releases/..\\..\\evil", "https://forge.example/example/grimoire/releases/./tag/v9",
        "https://forge.example/example/grimoire/releases/tag/v9?next=https://elsewhere.example/"] {
        check!(!update_page_in(PAGES, page));
    }
    check!(update_page_in(PAGES, &format!("{PAGE}v9.0.0-beta.1")) && update_page_in(PAGES, &format!("{PAGE}v9.0.0+build.2")));
    check!(update_page_in(PAGES, "https://forge.example/example/grimoire/releases/tag/v9..0"));
    // A start that is no project's pages takes nothing: a bare host, no closing "/", not https, empty.
    for pages in ["https://forge.example/", "https://forge.example/example/grimoire/releases", "http://forge.example/example/r/", ""] {
        check!(!update_page_in(pages, &format!("{PAGE}v9.0.0")));
    }
    // A list whose releases are all elsewhere is no answer (the project's pages moved: "up to date" would be
    // false); one with some of the feed's own offers those, the others passed over.
    let elsewhere = format!("[{},{}]", one("v99.0.0", false, "https://elsewhere.example/grimoire.apk"), one("v98.0.0", true, "https://forge.example/x/y/releases/tag/v98"));
    check!(update_feed_read(elsewhere.as_bytes(), FEED).is_none());
    let mixed = format!("[{},{}]", one("v99.0.0", false, "https://elsewhere.example/grimoire.apk"), one("v9.0.0", false, &format!("{PAGE}v9.0.0")));
    check!(update_feed_read(mixed.as_bytes(), FEED).unwrap_or_default().newest(false).map(|r| r.version.as_str()) == Some("9.0.0"));
    // Drafts and tags that are no version are not "elsewhere": a list of nothing but them offers nothing.
    let none = r#"[{"tag_name":"v99.0.0","draft":true,"html_url":"https://elsewhere.example/a"},{"tag_name":"nightly","html_url":"https://elsewhere.example/b"}]"#;
    check!(update_feed_read(none.as_bytes(), FEED) == Some(FeedAnswer::default()));
    // A project that moves lists its new place beside the old one: pages under either are its own.
    let moving = ReleaseFeed { pages: &[PAGES, "https://forge.example/new-owner/grimoire/releases/"], ..FEED };
    check!(moving.takes(&format!("{PAGE}v9.0.0")) && moving.takes("https://forge.example/new-owner/grimoire/releases/tag/v9.1.0"));
    check!(!moving.takes("https://forge.example/someone-else/grimoire/releases/tag/v9.1.0"));
    let moved = format!("[{}]", one("v9.1.0", false, "https://forge.example/new-owner/grimoire/releases/tag/v9.1.0"));
    check!(update_feed_read(moved.as_bytes(), FEED).is_none());
    check!(update_feed_read(moved.as_bytes(), moving).unwrap_or_default().newest(false).map(|r| r.version.as_str()) == Some("9.1.0"));
}

fn the_notes_first_lines() {
    check!(update_notes_lines("") == "");
    check!(update_notes_lines("## Only a heading\n\n---\n") == "");
    check!(update_notes_lines("First line\nsecond line.\n\nNot this.") == "First line second line.");
    check!(update_notes_lines("# Title\n\n> A quote, **bold** and _plain_words_.\n") == "A quote, bold and _plain_words_.");
    check!(update_notes_lines("- one\n- two!\n3. three\n\nfour") == "one. two! three");
    check!(update_notes_lines("[text](https://e.example/a) and ![shot](s.png)[b](c) <br/>end [not a link]") == "text and b end [not a link]");
    check!(update_notes_lines("```\ncode\n```\nAfter the fence") == "After the fence");
    check!(update_notes_lines("<!-- a comment -->\nText ~~gone~~ stays\tand\u{7}tabs") == "Text gone stays and tabs");
    // HTML comments as the release's page leaves them out. Each body's first block is what GitHub's Markdown
    // renderer (asked through its API, 2026-12-01) shows of it.
    let github = [
        // a comment block before the text, over several lines
        ("<!--\nNote to self: hold the build\n-->\nThe real first line.", "The real first line."),
        // the text after a comment block's end is a block of its own
        ("<!-- hidden --> Fixes the pen.\nMore.", "Fixes the pen."),
        ("<!-- a --> b <!-- c --> d\nNext.", "b d"),
        // a comment that begins a line ends the paragraph before it
        ("First.\n<!-- note\nstill the note --> Real text", "First."),
        ("Para one.\n<!-- c -->\nPara two.", "Para one."),
        ("Line one\n  <!-- indented comment -->\nLine two", "Line one"),
        // never closed, it hides the rest of the notes, past blank lines too
        ("Shown.\n<!-- never closed\nhidden\n\nhidden too", "Shown."),
        ("<!-- never closed\nhidden\n\nshown or hidden?", ""),
        // empty comments end where they begin
        ("<!-->\nThe real first line.", "The real first line."),
        ("<!--->\nReal notes.", "Real notes."),
        ("Text <!--> more", "Text more"),
        ("Text <!---> more", "Text more"),
        // inside a paragraph: gone when it closes there (over its lines too), text when it does not
        ("Text with <!-- one --> and <!-- two --> comments.", "Text with and comments."),
        ("Text <!-- spans\nlines --> joined.", "Text joined."),
        ("Text <!-- x\n\nmore --> end", "Text <!-- x"),
        ("Arrows <!-- now\n\nThe pen.", "Arrows <!-- now"),
        // in a code span, or after a backslash: text
        ("Use `<!--` to hide a line.\n\nSecond paragraph.", "Use <!-- to hide a line."),
        ("`code <!--` and `-->` here", "code <!-- and --> here"),
        ("``<!--`` double ticks and `unclosed tick <!-- x --> end", "<!-- double ticks and `unclosed tick end"),
        ("Type \\<!-- to start a comment.", "Type <!-- to start a comment."),
        // a list item that is only a comment leaves nothing; one never closed hides the rest
        ("- Fixes the pen.\n- <!-- TODO: second item -->\n- Faster pages.", "Fixes the pen. Faster pages."),
        ("1. Fixes the pen.\n2. <!-- TODO -->\n3. Faster pages.", "Fixes the pen. Faster pages."),
        ("- <!-- todo\n- Real", ""),
        // a quote's comment line, and a comment before a heading
        ("> <!-- quoted comment -->\n> Quote text.", "Quote text."),
        ("<!-- x -->\n\n## What's new\n\n- The Ink pen.", "The Ink pen."),
        // indented under a list item, a comment is inside it and the list goes on; indented less, it ends
        // the list
        ("- Fixes the pen.\n  <!-- TODO: link the issue -->\n- Faster pages.", "Fixes the pen. Faster pages."),
        ("1. Fixes the pen.\n   <!-- #350 -->\n2. Faster pages.", "Fixes the pen. Faster pages."),
        ("- A\n  <!-- c\n  more -->\n- B", "A. B"),
        ("- A\n  <!-- c -->tail\n- B", "A tail. B"),
        ("- A\n <!-- one space -->\n- B", "A"),
        // indented 4 or more under a paragraph's line, it goes on the paragraph; 3 or less, it ends it
        ("Para one.\n    <!-- c -->\nPara two.", "Para one. Para two."),
        ("Para one.\n\t<!-- c -->\nPara two.", "Para one. Para two."),
        ("Para one\n    <!-- c\nmore", "Para one <!-- c more"),
        ("Line one\n   <!-- three spaces -->\nLine two", "Line one"),
        // a comment the text after a comment block leaves open hides the rest
        ("<!-- a --> b <!-- c\nNext.", "b"),
        ("- <!-- a --> b <!-- c\n- d", "b"),
        // a '<' that is no tag is text, also when a '>' comes on a later line
        ("Pages load in <a second, twice as fast.\nSettings > Pen picks the width.", "Pages load in <a second, twice as fast. Settings > Pen picks the width."),
        ("Fixes a crash when width<height.\nPages turn faster -> twice as fast.", "Fixes a crash when width<height. Pages turn faster -> twice as fast."),
        // a link's target stays on its line, its text in its item
        ("- See [a](b\n- c) d", "See [a](b. c) d"),
        // a first paragraph that shows no text (a picture) is passed over, as the page shows the text after it
        ("![banner](https://example.com/banner.png)\n\nThe Ink pen and faster pages.", "The Ink pen and faster pages."),
        ("<p align=\"center\"><img src=\"banner.png\"></p>\n\nNotes.", "Notes."),
        ("<img src=\"banner.png\">\n\nText", "Text"),
    ];
    for (body, shown) in github {
        let got = update_notes_lines(body);
        if got != shown {
            eprintln!("  the notes of {body:?} are {got:?}; the page shows {shown:?}");
        }
        check!(got == shown);
    }
    // A control character the notes hold is a space, never a list's break (the reader marks those with one).
    check!(update_notes_lines("Fixes\u{1}the pen.") == "Fixes the pen.");
    check!(update_notes_lines("Text <!-- hidden \u{1} secret --> end.") == "Text end.");
    check!(update_notes_lines("Use `a\u{1}b` here.") == "Use a b here.");
    // Long first blocks read in about the time of their length (no stretch searched twice): code spans,
    // comments and '<' that never close, many to a paragraph.
    for unit in ["`a` ", "x <!-- ", "<a ", "[a](", "``a` "] {
        let long = unit.repeat(64 * 1024 / unit.len());
        let started = std::time::Instant::now();
        let got = update_notes_lines(&long);
        check!(got.len() <= RELEASE_NOTES_MAX && started.elapsed() < std::time::Duration::from_millis(250));
    }
    // An autolink as its address; a tag still goes.
    check!(update_notes_lines("Get it at <https://example.com/g.apk>, or <b>here</b>.") == "Get it at https://example.com/g.apk, or here.");
    // Cut on a character's boundary, with "..." at the cut, never past RELEASE_NOTES_MAX bytes.
    let long = "ñ".repeat(RELEASE_NOTES_MAX);
    let cut = update_notes_lines(&long);
    check!(cut.len() <= RELEASE_NOTES_MAX && cut.ends_with("...") && cut.starts_with("ññ"));
    let words = "word ".repeat(200);
    let cut = update_notes_lines(&words);
    check!(cut.len() <= RELEASE_NOTES_MAX && cut.ends_with(" word..."));
}

fn the_answer_is_kept_for_a_day() {
    let got = update_feed_read(NEWER, FEED).unwrap_or_default();
    let text = update_feed_cache_text(FEED.url, 1_700_000_000, &got);
    check!(update_feed_cache_read(&text, FEED, 1_700_000_000) == Some((got.clone(), 1_700_000_000)));
    check!(update_feed_cache_read(&text, FEED, 1_700_000_000 + FEED_FRESH_SECS - 1).is_some());
    // A day old, from before the clock was set back, another feed's: asked again.
    check!(update_feed_cache_read(&text, FEED, 1_700_000_000 + FEED_FRESH_SECS).is_none());
    check!(update_feed_cache_read(&text, FEED, 1_699_999_999).is_none());
    check!(update_feed_cache_read(&text, ReleaseFeed { url: "https://releases.example/other", ..FEED }, 1_700_000_000).is_none());
    // A branch the feed offers nothing on stays empty; a broken line or a text that is not the cache's is none.
    let half = FeedAnswer { preview: got.preview.clone(), stable: None };
    let text = update_feed_cache_text(FEED.url, 5, &half);
    check!(update_feed_cache_read(&text, FEED, 6) == Some((half, 5)));
    check!(update_feed_cache_read(&format!("{text}stable=nine {PAGE}a\n"), FEED, 6).is_none());
    check!(update_feed_cache_read(&format!("{text}preview=9.0.0 http://forge.example/example/grimoire/releases/tag/a\n"), FEED, 6).is_none());
    check!(update_feed_cache_read("feed=https://releases.example/list\n", FEED, 6).is_none());
    check!(update_feed_cache_read("", FEED, 6).is_none());
}

fn a_cache_someone_else_wrote_is_no_answer() {
    // The data folder may be written over USB or by another app: a cached release whose page is not one of
    // the feed's makes the whole file no answer, however fresh, for this very feed.
    let planted = format!("feed={}\nchecked=1700000000\nstable=99.0.0 https://elsewhere.example/grimoire.apk Install now.\n", FEED.url);
    check!(update_feed_cache_read(&planted, FEED, 1_700_000_060).is_none());
    let mixed = format!("{}preview=99.0.0 https://forge.example/x/y/releases/tag/v99 Install now.\n",
        update_feed_cache_text(FEED.url, 1_700_000_000, &update_feed_read(NEWER, FEED).unwrap_or_default()));
    check!(update_feed_cache_read(&mixed, FEED, 1_700_000_060).is_none());
    // A time no clock reads (the far past, the far future) is old, never fresh for ever, and never a panic.
    for checked in [i64::MIN, i64::MIN + 1, -1, i64::MAX] {
        let text = format!("feed={}\nchecked={checked}\nstable=9.0.0 {PAGE}v9.0.0 Notes.\n", FEED.url);
        check!(update_feed_cache_read(&text, FEED, 1_700_000_060).is_none());
    }
    // (the far past read at the far future: an age past what an i64 holds is old too)
    let text = format!("feed={}\nchecked={}\nstable=9.0.0 {PAGE}v9.0.0 Notes.\n", FEED.url, i64::MIN);
    check!(update_feed_cache_read(&text, FEED, i64::MAX).is_none());
}

fn every_scenario_with_a_version_pins_its_branch() {
    // On Automatic the branch follows VERSION, which is a beta now and then: a scenario that expects a
    // version from Settings > Updates names its branch, or it would pass only while VERSION is a release.
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/scenarios");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "qs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let expects_version = text.lines().any(|l| l.contains("library.update is newer ") || l.contains("library.update is newest "));
        if expects_version {
            seen += 1;
            let pinned = text.lines().any(|l| l == "# settings: updates=stable" || l == "# settings: updates=preview");
            if !pinned {
                eprintln!("  {} expects a version on the branch Automatic picks", path.display());
            }
            check!(pinned);
        }
    }
    check!(seen >= 7);
}

#[test]
fn test_update() {
    run!(versions_order_as_kpm_orders_them);
    run!(the_newest_grimoire_in_kpms_search);
    run!(the_request_is_written_for_the_launcher);
    run!(a_feed_offers_each_branch_its_newest);
    run!(a_feed_picks_by_version_and_flag);
    run!(only_the_feeds_own_pages);
    run!(the_notes_first_lines);
    run!(the_answer_is_kept_for_a_day);
    run!(a_cache_someone_else_wrote_is_no_answer);
    run!(every_scenario_with_a_version_pins_its_branch);
    done();
}

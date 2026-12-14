//! update.h: Settings > Updates (docs/KPM.md, Updates). Grimoire's updates come through KPM, the
//! Kindle's package manager, from Grimoire's own feed: kindle/app/update.sh adds the chosen channel's
//! feed to KPM (and takes the other channel's away: KPM installs the newest Grimoire any feed it knows
//! lists), refreshes KPM's index and lists what it offers. KPM does the downloading (Grimoire has no
//! HTTPS of its own). An update itself cannot run inside Grimoire (KPM's hooks refuse while it runs):
//! Grimoire writes the request and leaves, and the launcher hands it to update.sh, which installs the
//! newest Grimoire with KPM once the launcher is gone, and starts it again.
//!
//! A platform whose system has no updater Grimoire drives has a second source: a release feed it names
//! (`ReleaseFeed`, below), which the page checks and links. Nothing is installed from it.

use crate::prelude::*;
use std::cell::RefCell;
use std::ffi::CString;

pub const UPDATE_FEED_PREVIEW: &str = "https://raw.githubusercontent.com/ganten1998/grimoire-scribe/kpm/preview/manifest.json";
pub const UPDATE_FEED_STABLE: &str = "https://raw.githubusercontent.com/ganten1998/grimoire-scribe/kpm/stable/manifest.json";
pub const UPDATE_VERSION_LEN: usize = 24;

// ---- pure parts (tests/test_update.c) ----

/// A number from b[*p..] (digits up to max): *p moves past it. False when there is none or it passes max.
fn number(b: &[u8], p: &mut usize, out: &mut u32, max: u32) -> bool {
    let mut s = *p;
    if !(s < b.len() && b[s].is_ascii_digit()) {
        return false;
    }
    let mut v: u64 = 0;
    while s < b.len() && b[s].is_ascii_digit() {
        v = v * 10 + (b[s] - b'0') as u64;
        s += 1;
        if v > max as u64 {
            return false;
        }
    }
    *out = v as u32;
    *p = s;
    true
}

/// A Grimoire version as KPM orders it (tools/kpm-package.py): "2.0.0-beta.5" is 2.0.1005,
/// "2.0.0-rc.1" 2.0.5001, "2.0.0" 2.0.9999, "2.0.1" 2.0.19999. False for anything else.
pub fn update_version_key(version: &str, key: &mut [u32; 3]) -> bool {
    version_key(version.as_bytes(), key)
}

fn version_key(b: &[u8], key: &mut [u32; 3]) -> bool {
    // (A C string ends at its first NUL, and is read up to it.)
    let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let mut p = 0usize;
    let (mut major, mut minor, mut patch) = (0u32, 0u32, 0u32);
    let mut stage: u32 = 9999;
    if !number(b, &mut p, &mut major, 9999) {
        return false;
    }
    let dot = at(p);
    p += 1;
    if dot != b'.' || !number(b, &mut p, &mut minor, 9999) {
        return false;
    }
    let dot = at(p);
    p += 1;
    if dot != b'.' || !number(b, &mut p, &mut patch, 9999) {
        return false;
    }
    if at(p) == b'-' {
        p += 1;
        let mut n = 0u32;
        if b[p..].starts_with(b"beta.") {
            stage = 1000;
            p += 5;
        } else if b[p..].starts_with(b"rc.") {
            stage = 5000;
            p += 3;
        } else {
            return false;
        }
        // (N from 0: 2.0.0-beta.0 is the first public beta; no leading zeros, so "beta.01" is no version)
        if at(p) == b'0' {
            p += 1;
            if at(p).is_ascii_digit() {
                return false;
            }
        } else if !number(b, &mut p, &mut n, 999) || n < 1 {
            return false;
        }
        stage += n;
    }
    if at(p) != 0 {
        return false;
    }
    key[0] = major;
    key[1] = minor;
    key[2] = patch * 10000 + stage;
    true
}

/// <0, 0, >0 as version a is older than, the same as, or newer than b; unreadable ones are oldest.
pub fn update_version_cmp(a: &str, b: &str) -> i32 {
    let mut ka = [0u32; 3];
    let mut kb = [0u32; 3];
    let ra = update_version_key(a, &mut ka);
    let rb = update_version_key(b, &mut kb);
    if !ra || !rb {
        return ra as i32 - rb as i32;
    }
    for i in 0..3 {
        if ka[i] != kb[i] {
            return if ka[i] < kb[i] { -1 } else { 1 };
        }
    }
    0
}

/// A prerelease (beta or rc): its updates come from the preview channel unless told otherwise.
pub fn update_is_prerelease(version: &str) -> bool {
    version.contains('-')
}

/// The newest Grimoire in `kpm search grimoire`'s output (each package a line "- grimoire (Grimoire):
/// <description>", the description ending in its version; colour codes and other packages skipped).
/// False when it lists none.
pub fn update_latest(search_output: &str, version: &mut String /* at most UPDATE_VERSION_LEN - 1 bytes */) -> bool {
    latest_of(search_output.as_bytes(), version)
}

// update_latest on bytes: the check's output is whatever KPM printed, and need not be UTF-8.
fn latest_of(out: &[u8], version: &mut String) -> bool {
    version.clear();
    // (A C string ends at its first NUL.)
    let out = &out[..out.iter().position(|&c| c == 0).unwrap_or(out.len())];
    let mut found = false;
    let mut line = 0usize;
    while line < out.len() {
        let end = out[line..].iter().position(|&c| c == b'\n').map(|x| line + x);
        let len = end.map_or(out.len() - line, |e| e - line);
        let l = &out[line..line + len];
        // The line without colour codes (ESC [ ... letter).
        let mut buf: Vec<u8> = Vec::new();
        let mut i = 0usize;
        while i < len && buf.len() + 1 < 512 {
            if l[i] == 0x1b && i + 1 < len && l[i + 1] == b'[' {
                i += 2;
                while i < len && !l[i].is_ascii_alphabetic() {
                    i += 1;
                }
                i += 1;
                continue;
            }
            buf.push(l[i]);
            i += 1;
        }
        while matches!(buf.last(), Some(b'\r') | Some(b' ')) {
            buf.pop();
        }
        if let Some(at) = find(&buf, b"- grimoire (") {
            if find(&buf[at..], b"):").is_some() {
                let v = buf.iter().rposition(|&c| c == b' ').map(|last| &buf[last + 1..]);
                let mut key = [0u32; 3];
                if let Some(v) = v {
                    if let Ok(v) = std::str::from_utf8(v) {
                        if v.len() < UPDATE_VERSION_LEN
                            && update_version_key(v, &mut key)
                            && (!found || update_version_cmp(v, version) > 0)
                        {
                            version.clear();
                            version.push_str(v);
                            found = true;
                        }
                    }
                }
            }
        }
        match end {
            None => break,
            Some(e) => line = e + 1,
        }
    }
    found
}

/// strstr: where needle starts in hay.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

// ---- on the Kindle ----

const OUT_MAX: usize = 64 * 1024;

struct State {
    script: FixedStr<512>,
    request: FixedStr<512>,
    pid: libc::pid_t,
    fd: i32,
    /// the check's output, as far as it came (at most OUT_MAX bytes, then a NUL)
    out: Vec<u8>,
    len: usize,
    /// the release feed's check, where the platform names one (below)
    feed: Feed,
}

impl Default for State {
    fn default() -> State {
        State { script: FixedStr::default(), request: FixedStr::default(), pid: 0, fd: -1, out: Vec::new(), len: 0, feed: Feed::default() }
    }
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    S.with(|s| f(&mut s.borrow_mut()))
}

/// script: kindle/app/update.sh (the launcher says where), or NULL: no updates here. request: the file
/// "Update now" writes for the launcher (it says where too; without a launcher, the simulator's, the
/// caller passes one in the data folder).
pub fn update_init(script: Option<&str>, request: Option<&str>) {
    with(|s| {
        s.script.set(script.unwrap_or(""));
        s.request.set(match request {
            Some(r) if !r.is_empty() => r,
            _ => "/tmp/grimoire-update",
        });
    })
}

pub fn update_request_path() -> String {
    with(|s| s.request.as_str().to_string())
}

pub fn update_available() -> bool {
    let script = with(|s| s.script);
    !script.is_empty() && std::fs::metadata(script.as_str()).is_ok_and(|m| m.is_file())
}

pub fn update_checking() -> bool {
    with(|s| s.pid > 0 || s.feed.fetch.is_some() || s.feed.news != FeedNews::None)
}

/// Checks the channel (preview or stable) in a forked child; false while one is under way. Without KPM,
/// asks the platform's release feed (update_feed), when it names one.
pub fn update_check(preview: bool) -> bool {
    if update_checking() {
        return false;
    }
    if !update_available() {
        return update_feed().is_some_and(|f| feed_ask(f, preview));
    }
    let script = with(|s| s.script);
    // (All the child needs is made before the fork.)
    let c_script = CString::new(script.as_bytes()).unwrap_or_default();
    let c_channel = if preview { c"preview" } else { c"stable" };
    let mut p = [0i32; 2];
    // SAFETY: pipe writes the two descriptors into our array.
    if unsafe { libc::pipe(p.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: fork has no preconditions; the child below only sets up its descriptors and signals
    // and execs (or _exits); no borrow of the module's state is held across the fork.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        // SAFETY: closing the two descriptors pipe just made.
        unsafe {
            libc::close(p[0]);
            libc::close(p[1]);
        }
        return false;
    }
    if pid == 0 {
        // SAFETY: in the child: dup2/close on descriptors it owns, sigaction with a zeroed (default)
        // action, execl with NUL-terminated strings and a NULL-terminated list, _exit if it fails.
        unsafe {
            libc::dup2(p[1], 1);
            libc::dup2(p[1], 2);
            for fd in 3..1024 {
                libc::close(fd);
            }
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = libc::SIG_DFL;
            libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGHUP, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGPIPE, &sa, std::ptr::null_mut());
            libc::execl(
                c"/bin/sh".as_ptr(),
                c"sh".as_ptr(),
                c_script.as_ptr(),
                c"check".as_ptr(),
                c_channel.as_ptr(),
                std::ptr::null::<libc::c_char>(),
            );
            libc::_exit(127);
        }
    }
    // SAFETY: closing the write end the parent does not use; fcntl on the read end we own.
    unsafe {
        libc::close(p[1]);
        libc::fcntl(p[0], libc::F_SETFL, libc::fcntl(p[0], libc::F_GETFL, 0) | libc::O_NONBLOCK);
    }
    with(|s| {
        s.pid = pid;
        s.fd = p[0];
        s.len = 0;
        s.out.clear();
        s.out.resize(OUT_MAX + 1, 0);
    });
    qlog!("update: checking the %s channel", if preview { "preview" } else { "stable" });
    true
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpdateEvent {
    #[default]
    None = 0,  // UPDATE_EV_NONE
    Done = 1,  // UPDATE_EV_DONE
    Failed = 2,  // UPDATE_EV_FAILED
}

fn drain(s: &mut State) {
    while s.len < OUT_MAX {
        // SAFETY: read into the output buffer, which has OUT_MAX + 1 bytes: len + (OUT_MAX - len)
        // stays inside it.
        let r = unsafe { libc::read(s.fd, s.out[s.len..].as_mut_ptr() as *mut libc::c_void, OUT_MAX - s.len) };
        if r > 0 {
            s.len += r as usize;
        } else {
            break;
        }
    }
}

/// Reaps the check: UPDATE_EV_DONE with the newest version it offers in *latest ("" when it offers
/// none), UPDATE_EV_FAILED when the check did not work (no network, no KPM, a release feed's answer that
/// is no list of releases or whose releases are all under other pages: *why says which).
pub fn update_tick(latest: &mut String /* at most UPDATE_VERSION_LEN - 1 bytes */, why: &mut String, why_cap: usize) -> UpdateEvent {
    if let Some(e) = feed_tick(latest, why, why_cap) {
        return e;
    }
    // The status once the check has ended; nothing while it runs (or when none was started).
    let status = with(|s| {
        if s.pid <= 0 {
            return None;
        }
        drain(s);
        let mut status = 0;
        // SAFETY: waitpid writes the status into our int.
        if unsafe { libc::waitpid(s.pid, &mut status, libc::WNOHANG) } != s.pid {
            return None;
        }
        drain(s);
        let len = s.len;
        s.out[len] = 0;
        // SAFETY: closing the read end this check owns.
        unsafe { libc::close(s.fd) };
        s.fd = -1;
        s.pid = 0;
        Some(status)
    });
    let Some(status) = status else { return UpdateEvent::None };
    let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { -1 };
    if code != 0 {
        // update.sh's codes: 3 no KPM, 4 the feeds could not be listed or added, or (releases only)
        // the preview feed could not be removed, 5 the index could not be refreshed (no network,
        // mostly).
        csnprintf!(why, why_cap, "%s", if code == 3 { "no-kpm" } else if code == 4 { "feed" } else if code == 5 { "network" } else { "failed" });
        qlog!("update: the check did not work (%s, status %d)", &*why, code);
        return UpdateEvent::Failed;
    }
    with(|s| latest_of(&s.out[..s.len], latest));
    qlog!("update: the channel offers %s", if !latest.is_empty() { &**latest } else { "no Grimoire" });
    UpdateEvent::Done
}

/// Writes the request ("preview" or "stable") for the launcher. 0, or -1 when it could not.
pub fn update_request(preview: bool) -> i32 {
    let what = if preview { "preview\n" } else { "stable\n" };
    let request = with(|s| s.request);
    write_file_atomic(request.as_str(), what.as_bytes())
}

// ---- the release feed ----
//
// A platform whose system has no updater Grimoire drives (`Services::updates` false: the system installs
// apps itself) can name a release feed instead (`sys_release_feed`, platform.rs). Settings > Updates then
// checks that feed with the fetcher widgets and apps use (`curl`, widgetpkg.rs `WidgetFetch`: https only,
// for every redirect too), and when the branch's newest version is newer than this one, its card says so,
// with the first lines of the notes and the release's page: a button that hands the page to the system
// (`sys_open_link`) where the platform can open links, else the page's address and its QR code. Nothing
// is downloaded or installed by Grimoire.
//
// When it asks: as KPM's check does, when the page opens, when the branch changes, and on Check or Retry;
// never by itself. One answer covers both branches (the feed lists every release), and an answer under a
// day old (FEED_FRESH_SECS, kept in the data folder's .cache/release-feed) is taken again when the page opens or
// the branch changes (`update_open`); Check and Retry always ask. A feed's API may limit how often one
// address asks. Nothing is fetched while the platform says the Wi-Fi is off (`sys_status`): the check
// fails at once, as one without a network does.
//
// What the card may open or show: only a page of the feed's own project (`ReleaseFeed::pages`). The cache
// file is in the data folder, which a computer over USB or another app may write, so its text is read as
// untrusted as the feed's answer: a release whose page is elsewhere is passed over when either is read
// (update_feed_read, update_feed_cache_read), and Open and the QR code ask again (update_page_allowed).

/// Where a platform's builds are announced: the https address of a list of releases, newest first, in the
/// shape forges' release APIs share. The answer is a JSON array of objects, each with `tag_name` (a
/// version as update_version_key reads it, a "v" before it or not), `draft` and `prerelease` (true or
/// false), `body` (the notes, Markdown) and `html_url` (the release's page, where its build is
/// downloaded). Other keys are passed over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReleaseFeed {
    pub url: &'static str,
    /// What the release pages the card shows or opens start with: the feed's own project's release pages,
    /// each an https address with a path, ending in "/" ("https://forge.example/owner/app/releases/").
    /// A release whose page is under none of them is never shown or opened. More than one for a project
    /// that moves: its builds before the move list the new place beside the old one.
    pub pages: &'static [&'static str],
}

impl ReleaseFeed {
    /// Whether `page` is one of this feed's release pages (update_page_in, under any of `pages`).
    pub fn takes(&self, page: &str) -> bool {
        self.pages.iter().any(|start| update_page_in(start, page))
    }
}

/// A release of a feed, as the card shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Release {
    /// the version, without the tag's "v" (at most UPDATE_VERSION_LEN - 1 bytes)
    pub version: String,
    /// its page: https, with no space or control character, at most RELEASE_PAGE_MAX bytes
    pub page: String,
    /// the first lines of its notes as plain text (update_notes_lines)
    pub notes: String,
}

/// What one answer of a feed offers each branch: the newest release Preview takes (any) and the newest
/// Stable takes (no prerelease, by its flag or its version).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeedAnswer {
    pub preview: Option<Release>,
    pub stable: Option<Release>,
}

impl FeedAnswer {
    /// The branch's newest release, if the feed lists one it takes.
    pub fn newest(&self, preview: bool) -> Option<&Release> {
        if preview {
            self.preview.as_ref()
        } else {
            self.stable.as_ref()
        }
    }
}

/// A release's page at most (bytes): under the 213 the largest code qr.rs draws holds, as a web link's
/// address (weblinks.rs, WEBLINK_ADDRESS_MAX), so every page shown has its code.
pub const RELEASE_PAGE_MAX: usize = 200;
/// The notes' first lines at most (bytes); the card shows what of them fits its lines.
pub const RELEASE_NOTES_MAX: usize = 400;
/// The feed's answer at most (bytes): twenty releases with long notes fit.
pub const FEED_ANSWER_MAX: usize = 1 << 20;
/// The answer's JSON tokens at most (json_min): a release with its assets takes a few hundred.
const FEED_TOKENS: usize = 1 << 16;
/// An answer is taken again for this long (s) when the page opens or the branch changes.
pub const FEED_FRESH_SECS: i64 = 24 * 60 * 60;
/// The cache file, in the data folder's disposable caches (docs/FORMAT.md).
const FEED_CACHE: &str = ".cache/release-feed";

/// Whether `page` is under `start` (one of `ReleaseFeed::pages`): page_ok, and a plain path after the start:
/// letters, digits and `. - _ ~ + /` only, with no "." or ".." segment and no escape, so that no browser
/// reads it as a page above the start. False for every page when `start` itself is no https address with
/// a path that ends in "/" (a bare host would take a whole site).
pub fn update_page_in(start: &str, page: &str) -> bool {
    let path_slashes = start.strip_prefix("https://").map_or(0, |rest| rest.matches('/').count());
    let Some(rest) = page.strip_prefix(start) else { return false };
    let plain = !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-~+/".contains(&b))
        && !rest.split('/').any(|segment| segment == "." || segment == "..");
    page_ok(start) && start.ends_with('/') && path_slashes >= 2 && page_ok(page) && plain
}

/// Whether the platform's feed takes `page` as one of its releases' (update_page_in): what Open and the
/// QR code ask before they hand on or draw an address. False without a feed.
pub fn update_page_allowed(page: &str) -> bool {
    update_feed().is_some_and(|f| f.takes(page))
}

/// Whether an answer that came at `checked` is still taken at `now` (unix seconds): under FEED_FRESH_SECS
/// old, and not from after `now` (a clock set back asks again). No subtraction can overflow: a cache
/// file's time is anything its text says.
fn fresh(checked: i64, now: i64) -> bool {
    now.checked_sub(checked).is_some_and(|age| (0..FEED_FRESH_SECS).contains(&age))
}

/// A page a card may show: https, printable ASCII with no space, at most RELEASE_PAGE_MAX bytes.
fn page_ok(page: &str) -> bool {
    page.len() <= RELEASE_PAGE_MAX && page.starts_with("https://") && page.len() > 8 && page.bytes().all(|b| b.is_ascii_graphic())
}

/// A version a feed may offer: update_version_key's, short enough for the Updates sheet.
fn version_ok(version: &str) -> bool {
    version.len() < UPDATE_VERSION_LEN && update_version_key(version, &mut [0; 3])
}

/// A JSON string at token t, or None (not a string, or not UTF-8).
fn json_text(text: &[u8], toks: &[JsonTok], t: i32, cap: usize) -> Option<String> {
    if t < 0 {
        return None;
    }
    let mut out = Vec::new();
    if !json_string(text, &toks[t as usize], &mut out, cap) {
        return None;
    }
    String::from_utf8(out).ok()
}

/// A JSON true or false at token t; `missing` when there is no such key, false for anything else.
fn json_flag(toks: &[JsonTok], t: i32, missing: bool) -> bool {
    if t < 0 {
        return missing;
    }
    let mut v = false;
    json_bool(&toks[t as usize], &mut v) && v
}

/// Reads a feed's answer (`ReleaseFeed`): the newest release each branch takes. Drafts, tags that are no
/// version and releases whose page is not one of the feed's (`ReleaseFeed::takes`) are passed over. None
/// when the answer is no JSON array (an error object, a page of HTML, a cut answer), and when it lists
/// releases but every one of them is elsewhere: the project's pages moved, and "up to date" would be
/// false.
pub fn update_feed_read(answer: &[u8], feed: ReleaseFeed) -> Option<FeedAnswer> {
    feed_read(answer, feed).filter(|(got, elsewhere, _)| *elsewhere == 0 || got.preview.is_some()).map(|(got, ..)| got)
}

/// update_feed_read's reading: the answer, how many of its releases it passed over because their page is
/// not one of the feed's, and the first such page (for the log: where the project's pages are now).
fn feed_read(answer: &[u8], feed: ReleaseFeed) -> Option<(FeedAnswer, usize, String)> {
    let mut elsewhere = 0usize;
    let mut first_elsewhere = String::new();
    let mut toks = vec![JsonTok::default(); FEED_TOKENS];
    let n = json_parse(answer, &mut toks);
    if n <= 0 {
        return None;
    }
    let toks = &toks[..n as usize];
    if toks[0].type_ != JsonType::Array {
        return None;
    }
    let mut got = FeedAnswer::default();
    let mut at = 1i32;
    for _ in 0..toks[0].size {
        let obj = at;
        if obj as usize >= toks.len() {
            break;
        }
        at = toks[obj as usize].next;
        if toks[obj as usize].type_ != JsonType::Object || json_flag(toks, json_get(answer, toks, obj, "draft"), false) {
            continue;
        }
        let Some(tag) = json_text(answer, toks, json_get(answer, toks, obj, "tag_name"), 64) else { continue };
        let version = tag.strip_prefix('v').unwrap_or(&tag);
        if !version_ok(version) {
            continue;
        }
        let Some(page) = json_text(answer, toks, json_get(answer, toks, obj, "html_url"), RELEASE_PAGE_MAX + 2) else { continue };
        if !feed.takes(&page) {
            if elsewhere == 0 {
                first_elsewhere = page;
            }
            elsewhere += 1;
            continue;
        }
        // (a body the feed leaves null, or cut at 64 KiB, which is far more than the first lines)
        let body = json_text(answer, toks, json_get(answer, toks, obj, "body"), 64 * 1024).unwrap_or_default();
        let prerelease = json_flag(toks, json_get(answer, toks, obj, "prerelease"), false) || update_is_prerelease(version);
        let newer = |had: &Option<Release>| had.as_ref().is_none_or(|r| update_version_cmp(version, &r.version) > 0);
        let take_preview = newer(&got.preview);
        let take_stable = !prerelease && newer(&got.stable);
        if take_preview || take_stable {
            let r = Release { version: version.to_string(), page, notes: update_notes_lines(&body) };
            if take_stable {
                got.stable = Some(r.clone());
            }
            if take_preview {
                got.preview = Some(r);
            }
        }
    }
    Some((got, elsewhere, first_elsewhere))
}

/// Between a list's items in the first block's text (update_notes_lines): no comment or code runs past it.
const ITEM: char = '\u{1}';

/// A link at b[i] (its '['), "[text](target)": where its text ends (the ']') and the index past it. The
/// text stays in its list item, the target on its line. `open_until`: where a search for a target's ')'
/// last found none (a target that starts before it has none either), so no stretch is searched twice.
fn link_at(b: &[char], i: usize, open_until: &mut usize) -> Option<(usize, usize)> {
    let close = (i + 1..b.len()).find(|&k| b[k] == ']' || b[k] == '[' || b[k] == ITEM)?;
    if b[close] != ']' || b.get(close + 1) != Some(&'(') || close + 2 < *open_until {
        return None;
    }
    let stop = (close + 2..b.len()).find(|&k| b[k] == ')' || b[k] == '\n' || b[k] == ITEM).unwrap_or(b.len());
    if stop < b.len() && b[stop] == ')' {
        return Some((close, stop + 1));
    }
    *open_until = stop;
    None
}

/// Markdown's inline marks out of a block's text, as the release's page shows it: a link as its text, an
/// autolink (`<https://...>`) as its address, a picture as nothing; a code span's text as it is (`<!--` in
/// it too); emphasis and strike marks, HTML tags and comments gone (`<!-- ... -->` closed in the same
/// paragraph or item, `<!-->` and `<!--->` empty ones; one never closed there is text); a backslash's
/// escape as its character; a line's end as a space. ITEM stays where it is.
fn inline_plain(b: &[char]) -> String {
    let mut out = String::new();
    // Where the part (paragraph or item) that holds each index ends: the next ITEM, or the end.
    let mut part_ends = vec![b.len(); b.len() + 1];
    for k in (0..b.len()).rev() {
        part_ends[k] = if b[k] == ITEM { k } else { part_ends[k + 1] };
    }
    let part_end = |k: usize| part_ends[k.min(b.len())];
    // (where the last search for a comment's end, for a run of backticks of each length, and for a
    // tag's '>' found none: an opener before that has none either, so no stretch is searched twice)
    let mut comment_open_until = 0usize;
    let mut ticks_open_until: Vec<(usize, usize)> = Vec::new();
    let mut tag_open_until = 0usize;
    let mut target_open_until = 0usize;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied().unwrap_or('\0');
        let at = |k: usize, s: &str| s.chars().enumerate().all(|(j, ch)| b.get(k + j) == Some(&ch));
        match c {
            ITEM => {
                out.push(ITEM);
                i += 1;
            }
            '\\' if next.is_ascii_punctuation() => {
                out.push(next);
                i += 2;
            }
            '`' => {
                let n = (i..b.len()).take_while(|&k| b[k] == '`').count();
                let open = i + n;
                let end = part_end(open);
                let known_none = ticks_open_until.iter().any(|&(len, until)| len == n && open < until);
                let mut close = None;
                if !known_none {
                    let mut k = open;
                    while k < end {
                        if b[k] == '`' {
                            let run = (k..end).take_while(|&j| b[j] == '`').count();
                            if run == n {
                                close = Some(k);
                                break;
                            }
                            k += run;
                        } else {
                            k += 1;
                        }
                    }
                    if close.is_none() {
                        ticks_open_until.push((n, end));
                    }
                }
                match close {
                    Some(k) => {
                        let code: String = b[open..k].iter().map(|&ch| if ch.is_control() { ' ' } else { ch }).collect();
                        out.push_str(&code);
                        i = k + n;
                    }
                    None => {
                        out.extend(&b[i..open]);
                        i = open;
                    }
                }
            }
            '!' if next == '[' => match link_at(b, i + 1, &mut target_open_until) {
                Some((_, end)) => i = end,
                None => {
                    out.push(c);
                    i += 1;
                }
            },
            '[' => match link_at(b, i, &mut target_open_until) {
                Some((close, end)) => {
                    out.push_str(&inline_plain(&b[i + 1..close]));
                    i = end;
                }
                None => {
                    out.push(c);
                    i += 1;
                }
            },
            '<' if at(i, "<!--") => {
                // A comment: empty (`<!-->`, `<!--->`), or to the first "-->" before the paragraph or item ends.
                if at(i + 4, ">") {
                    i += 5;
                } else if at(i + 4, "->") {
                    i += 6;
                } else {
                    let end = part_end(i + 4);
                    let close = if i < comment_open_until { None } else { (i + 4..end).find(|&k| at(k, "-->")) };
                    match close {
                        Some(k) => i = k + 3,
                        None => {
                            comment_open_until = end;
                            out.push('<');
                            i += 1;
                        }
                    }
                }
            }
            '*' => i += 1,
            '~' | '_' if next == c => i += 2,
            '<' if autolink(&b[i + 1..]).is_some() => {
                let len = autolink(&b[i + 1..]).unwrap_or(0);
                out.extend(&b[i + 1..i + 1 + len]);
                i += len + 2;
            }
            '<' if next.is_ascii_alphabetic() || next == '/' => {
                // (a tag on its line; a '<' with no '>' after it there is text, as the page shows it)
                let close = if i < tag_open_until {
                    None
                } else {
                    let stop = (i + 1..b.len()).find(|&k| b[k] == '>' || b[k] == '\n' || b[k] == ITEM).unwrap_or(b.len());
                    if stop < b.len() && b[stop] == '>' {
                        Some(stop)
                    } else {
                        tag_open_until = stop;
                        None
                    }
                };
                match close {
                    Some(close) => i = close + 1,
                    None => {
                        out.push(c);
                        i += 1;
                    }
                }
            }
            c if c.is_control() => {
                out.push(' ');
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// An autolink's address at the start of b (what follows its '<'): its length, when an http, https or
/// mailto address with no space runs to a '>'.
fn autolink(b: &[char]) -> Option<usize> {
    let close = b.iter().position(|&c| c == '>' || c == '<' || c.is_whitespace())?;
    let inner: String = b[..close].iter().collect();
    let scheme = ["http://", "https://", "mailto:"].iter().any(|s| inner.starts_with(s) && inner.len() > s.len());
    (b[close] == '>' && scheme).then_some(close)
}

/// A line of `---`, `***` or `___` (a rule).
fn rule(line: &str) -> bool {
    let marks: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && ["-", "*", "_"].iter().any(|m| marks.chars().all(|c| c.to_string() == *m))
}

/// A line without its block marks: a quote's `>`, a list item's `-`, `*`, `+` or `1.`. And whether it
/// was a list item.
fn without_block_marks(mut line: &str) -> (&str, bool) {
    while let Some(rest) = line.strip_prefix('>') {
        line = rest.trim_start();
    }
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(mark) {
            return (rest.trim_start(), true);
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && digits < 4 {
        if let Some(rest) = line[digits..].strip_prefix(". ").or_else(|| line[digits..].strip_prefix(") ")) {
            return (rest.trim_start(), true);
        }
    }
    (line, false)
}

/// Where the text after a comment block's "-->" goes (update_notes_lines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tail {
    /// a block of its own: the comment began a line of no list item
    Block,
    /// the list item's text: the comment began the item
    Item,
    /// more of the list item it is indented under
    Inner,
}

/// Adds a line's text to the first block's: after a list item's ITEM, or after a line's end. A control
/// character in it is a space (none is taken for ITEM).
fn notes_add(block: &mut String, text: &str, item: bool) {
    if !block.is_empty() {
        block.push(if item { ITEM } else { '\n' });
    }
    block.extend(text.chars().map(|c| if c.is_control() { ' ' } else { c }));
}

/// A block's text as the card shows it, before the cut: inline_plain, and a list's items each ended as a
/// sentence.
fn notes_of(block: &str) -> String {
    let plain = inline_plain(&block.chars().collect::<Vec<char>>());
    let mut text = String::new();
    for part in plain.split(ITEM) {
        let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
        if part.is_empty() {
            continue;
        }
        if !text.is_empty() {
            if !text.ends_with(['.', '!', '?', ':', ';']) {
                text.push('.');
            }
            text.push(' ');
        }
        text.push_str(&part);
    }
    text
}

/// A block ends: true when it shows text (it is the first); a block of none (a picture alone, an HTML
/// line) is passed over, as the page shows the text after it.
fn notes_block_ends(block: &mut String, in_list: &mut bool) -> bool {
    if !notes_of(block).is_empty() {
        return true;
    }
    block.clear();
    *in_list = false;
    false
}

/// The text after a comment block's "-->", raw HTML on the page: without the comments in it, and cut at
/// one it leaves open (true), which hides what follows.
fn raw_tail(tail: &str) -> (String, bool) {
    let mut kept = String::new();
    let mut rest = tail;
    while let Some(start) = rest.find("<!--") {
        kept.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let end = if after.starts_with('>') {
            Some(1)
        } else if after.starts_with("->") {
            Some(2)
        } else {
            after.find("-->").map(|k| k + 3)
        };
        let Some(end) = end else { return (kept, true) };
        rest = &after[end..];
    }
    kept.push_str(rest);
    (kept, false)
}

/// Puts the text after a comment block's "-->" where `kind` says; a comment it leaves open keeps hiding
/// (`comment`). True when it made the first block.
fn notes_tail(block: &mut String, in_list: &mut bool, tail: &str, kind: Tail, comment: &mut Option<Tail>) -> bool {
    let (tail, opens) = raw_tail(tail);
    if opens {
        *comment = Some(kind);
    }
    let tail = tail.trim();
    if tail.is_empty() {
        return false;
    }
    notes_add(block, tail, kind == Tail::Item);
    kind == Tail::Block && notes_block_ends(block, in_list)
}

/// The first lines of a release's notes (Markdown), as the card shows them: the first block of text
/// that is no heading, no code and no comment, and shows text (a paragraph, or a list whose items each
/// end as a sentence), as plain text on one line (inline_plain), at most RELEASE_NOTES_MAX bytes, cut at
/// a space (or, in a long word, on a character's boundary) with "..." at the cut.
///
/// HTML comments go as the release's page (GitHub's renderer) leaves them out. One that begins a line, a
/// list item or a quote's line is a block of its own: it ends a paragraph before it, runs to the first
/// line with "-->" (`<!-->` and `<!--->` end where they begin), or to the end of the notes when none
/// comes, and the text after its "-->" on that line is a block of its own too. A list item that is only a
/// comment leaves nothing. One indented under a list item is inside it (the list goes on), and one
/// indented 4 or more under a paragraph's line goes on the paragraph. One inside a paragraph is gone when
/// it closes in that paragraph, and is text when it does not; one in a code span, or after a backslash,
/// is text.
pub fn update_notes_lines(body: &str) -> String {
    // The first block's text: its lines joined by "\n", ITEM before each list item after the first part.
    let mut block = String::new();
    // (whether that block is a list, so far)
    let mut in_list = false;
    let mut fenced = false;
    // (a comment that began a block and has not closed, and where the text after its "-->" goes)
    let mut comment: Option<Tail> = None;
    for raw in body.split('\n') {
        let line = raw.trim();
        let indent: usize = raw.chars().take_while(|&c| c == ' ' || c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum();
        if let Some(kind) = comment {
            let Some(end) = line.find("-->") else { continue };
            comment = None;
            if notes_tail(&mut block, &mut in_list, &line[end + 3..], kind, &mut comment) {
                break;
            }
            continue;
        }
        let fence = line.starts_with("```") || line.starts_with("~~~");
        if fenced || fence {
            // (a code block's lines are no notes: passed over, or the end of the first block)
            if fence {
                fenced = !fenced;
            }
            if !block.is_empty() && notes_block_ends(&mut block, &mut in_list) {
                break;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') || rule(line) {
            if !block.is_empty() && notes_block_ends(&mut block, &mut in_list) {
                break;
            }
            continue;
        }
        let (text, item) = without_block_marks(line);
        if item {
            in_list = true;
        }
        if text.starts_with("<!--") {
            let mut kind = if item { Tail::Item } else { Tail::Block };
            if !item && !block.is_empty() {
                if !in_list && indent >= 4 {
                    // (a paragraph's line indented 4 or more: the paragraph goes on, its comment an inline one)
                    notes_add(&mut block, text, false);
                    continue;
                }
                if in_list && indent >= 2 {
                    // (indented under a list item: a comment inside the item, and the list goes on)
                    kind = Tail::Inner;
                } else if notes_block_ends(&mut block, &mut in_list) {
                    break;
                }
            }
            match text.find("-->") {
                None => comment = Some(kind),
                Some(end) => {
                    if notes_tail(&mut block, &mut in_list, &text[end + 3..], kind, &mut comment) {
                        break;
                    }
                }
            }
            continue;
        }
        notes_add(&mut block, text, item);
    }
    let mut text = notes_of(&block);
    if text.len() > RELEASE_NOTES_MAX {
        let mut cut = RELEASE_NOTES_MAX - 3;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        // (at the last space when one is near: a word is cut only when it is long)
        if let Some(space) = text.rfind(' ').filter(|&at| at + 24 >= cut) {
            text.truncate(space);
        }
        let kept = text.trim_end().len();
        text.truncate(kept);
        text.push_str("...");
    }
    text
}

/// The cache file's text: the answer of `feed` that came at `checked` (unix seconds).
pub fn update_feed_cache_text(feed: &str, checked: i64, answer: &FeedAnswer) -> String {
    let mut t = String::from("# Grimoire: the release feed's last answer (Settings > Updates, rust/src/update.rs)\n");
    t.push_str(&format!("feed={feed}\nchecked={checked}\n"));
    for (key, r) in [("preview", &answer.preview), ("stable", &answer.stable)] {
        if let Some(r) = r {
            t.push_str(&format!("{key}={} {} {}\n", r.version, r.page, r.notes));
        }
    }
    t
}

/// The answer a cache file's text holds for `feed`, and when it came, if that is under FEED_FRESH_SECS
/// before `now` (and not after it: a clock set back asks again). None for another feed's, an older one,
/// a release whose page is not one of the feed's (the file is in the data folder, which others may
/// write), or a text that is not the cache's.
pub fn update_feed_cache_read(text: &str, feed: ReleaseFeed, now: i64) -> Option<(FeedAnswer, i64)> {
    let mut from = None;
    let mut checked = None;
    let mut answer = FeedAnswer::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        match key {
            "feed" => from = Some(value),
            "checked" => checked = value.parse::<i64>().ok(),
            "preview" | "stable" => {
                let mut parts = value.splitn(3, ' ');
                let (Some(version), Some(page)) = (parts.next(), parts.next()) else { return None };
                if !version_ok(version) || !feed.takes(page) {
                    return None;
                }
                let notes: String = parts.next().unwrap_or("").chars().take(RELEASE_NOTES_MAX).collect();
                let r = Some(Release { version: version.to_string(), page: page.to_string(), notes });
                if key == "preview" {
                    answer.preview = r;
                } else {
                    answer.stable = r;
                }
            }
            _ => {}
        }
    }
    let checked = checked?;
    (from == Some(feed.url) && fresh(checked, now)).then_some((answer, checked))
}

/// What update_tick says next of the feed without a fetch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FeedNews {
    #[default]
    None,
    /// an answer at hand (update_open)
    Ready,
    /// the Wi-Fi is off: nothing was asked
    Offline,
}

/// The release feed's side of the state.
#[derive(Default)]
struct Feed {
    /// the fetch under way, and the feed it asks
    fetch: Option<WidgetFetch>,
    asking: ReleaseFeed,
    news: FeedNews,
    /// the branch the check reports (update_tick's *latest)
    preview: bool,
    /// the last answer, when it came (unix seconds) and the feed it came from
    answer: Option<FeedAnswer>,
    checked: i64,
    from: &'static str,
}

/// The release feed Settings > Updates checks: the platform's (`sys_release_feed`), where there is no
/// KPM to drive.
pub fn update_feed() -> Option<ReleaseFeed> {
    if update_available() {
        return None;
    }
    sys_release_feed()
}

/// Whether Settings offers Updates: the system's updater is Grimoire's to drive (`Services::updates`),
/// or the platform names a release feed.
pub fn update_offered(services: Services) -> bool {
    services.updates || sys_release_feed().is_some()
}

fn feed_cache_path() -> String {
    format!("{}/{FEED_CACHE}", store_root())
}

/// Whether an answer of feed f under FEED_FRESH_SECS old is at hand: this run's, else the cache file's
/// (which becomes this run's).
fn feed_fresh(f: ReleaseFeed) -> bool {
    let now = sys_wall_clock();
    if with(|s| s.feed.answer.is_some() && s.feed.from == f.url && fresh(s.feed.checked, now)) {
        return true;
    }
    let Some(bytes) = read_file_max(&feed_cache_path(), 64 * 1024) else { return false };
    let Some((answer, checked)) = update_feed_cache_read(&String::from_utf8_lossy(&bytes), f, now) else { return false };
    with(|s| {
        s.feed.answer = Some(answer);
        s.feed.checked = checked;
        s.feed.from = f.url;
    });
    true
}

/// Asks feed f (update_check); false when the fetch could not start.
fn feed_ask(f: ReleaseFeed, preview: bool) -> bool {
    if sys_status().wifi == Some(false) {
        qlog!("update: the Wi-Fi is off: the release feed is not asked");
        with(|s| {
            s.feed.news = FeedNews::Offline;
            s.feed.preview = preview;
        });
        return true;
    }
    match WidgetFetch::start(f.url, FEED_ANSWER_MAX) {
        Ok(fetch) => {
            with(|s| {
                s.feed.fetch = Some(fetch);
                s.feed.asking = f;
                s.feed.preview = preview;
            });
            qlog!("update: asking the release feed for the %s branch", if preview { "preview" } else { "stable" });
            true
        }
        Err(e) => {
            qlog!("update: the release feed cannot be asked: %s", &e);
            false
        }
    }
}

/// The check as the page opens or its branch changes: update_check, but a release feed's answer under a
/// day old is taken again instead of asking (update_tick reports it at once). False when no check
/// started (one is under way, or there is nothing to check).
pub fn update_open(preview: bool) -> bool {
    match update_feed() {
        Some(f) if !update_checking() && feed_fresh(f) => {
            with(|s| {
                s.feed.news = FeedNews::Ready;
                s.feed.preview = preview;
            });
            true
        }
        _ => update_check(preview),
    }
}

/// The branch's newest release in the platform's feed's last answer, for the card: its notes and its page.
/// None without a feed, and for a release whose page is not one of the feed's (update_page_in).
pub fn update_release(preview: bool) -> Option<Release> {
    let f = update_feed()?;
    with(|s| {
        let a = s.feed.answer.as_ref().filter(|_| s.feed.from == f.url)?;
        a.newest(preview).filter(|r| f.takes(&r.page)).cloned()
    })
}

/// update_tick's part for the feed: None when the feed has nothing under way (KPM's part then runs).
fn feed_tick(latest: &mut String, why: &mut String, why_cap: usize) -> Option<UpdateEvent> {
    let pick = |latest: &mut String| {
        latest.clear();
        with(|s| {
            if let Some(r) = s.feed.answer.as_ref().and_then(|a| a.newest(s.feed.preview)) {
                latest.push_str(&r.version);
            }
        });
        qlog!("update: the release feed offers %s", if !latest.is_empty() { &**latest } else { "no Grimoire" });
    };
    match with(|s| std::mem::take(&mut s.feed.news)) {
        FeedNews::Offline => {
            csnprintf!(why, why_cap, "%s", "network");
            return Some(UpdateEvent::Failed);
        }
        FeedNews::Ready => {
            pick(latest);
            return Some(UpdateEvent::Done);
        }
        FeedNews::None => {}
    }
    let (got, code) = with(|s| s.feed.fetch.as_mut().map(|f| (f.tick(), f.exit_code())))?;
    let Some(got) = got else { return Some(UpdateEvent::None) };
    let from = with(|s| {
        s.feed.fetch = None;
        s.feed.asking
    });
    let data = match got {
        Ok(data) => data,
        Err(e) => {
            // (curl's 6, 7 and 28: no host, no connection, no answer in time)
            csnprintf!(why, why_cap, "%s", if matches!(code, 6 | 7 | 28) { "network" } else { "failed" });
            qlog!("update: the release feed did not answer (%s): %s", &*why, &e);
            return Some(UpdateEvent::Failed);
        }
    };
    let Some((answer, elsewhere, first_elsewhere)) = feed_read(&data, from) else {
        csnprintf!(why, why_cap, "%s", "feed");
        qlog!("update: the release feed's answer is no list of releases (%d bytes)", data.len() as i32);
        return Some(UpdateEvent::Failed);
    };
    if elsewhere > 0 {
        let pages = from.pages.join(" ");
        qlog!("update: %d of the release feed's releases are not under %s: passed over (the first at %s)", elsewhere as i32, &pages, &first_elsewhere);
        if answer.preview.is_none() {
            // (every release is elsewhere: the project's pages moved, so this is no "up to date" to keep)
            csnprintf!(why, why_cap, "%s", "feed");
            qlog!("update: none of the release feed's releases is under %s: the check failed", &pages);
            return Some(UpdateEvent::Failed);
        }
    }
    let now = sys_wall_clock();
    let path = feed_cache_path();
    if let Some(dir) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if write_file_atomic(&path, update_feed_cache_text(from.url, now, &answer).as_bytes()) != 0 {
        qlog!("update: the release feed's answer could not be kept (it is asked again next time)");
    }
    with(|s| {
        s.feed.answer = Some(answer);
        s.feed.checked = now;
        s.feed.from = from.url;
    });
    pick(latest);
    Some(UpdateEvent::Done)
}

/// Unit tests: the feed's answer at hand is `answer`, as if the platform's feed had just given it.
#[cfg(test)]
pub(crate) fn test_feed_answer(answer: Option<FeedAnswer>) {
    let from = sys_release_feed().map_or("", |f| f.url);
    with(|s| {
        s.feed.answer = answer;
        s.feed.from = from;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGES: &str = "https://forge.example/example/grimoire/releases/";
    const FEED: ReleaseFeed = ReleaseFeed { url: "https://releases.example/list", pages: &[PAGES] };

    fn answer_at(page: &str) -> FeedAnswer {
        let r = Release { version: "99.0.0".into(), page: page.into(), notes: "Install now.".into() };
        FeedAnswer { preview: Some(r.clone()), stable: Some(r) }
    }

    /// The card's release (and so Open's page and the QR code's) is only ever one of the feed's own pages,
    /// whatever answer is at hand, and only the platform's feed's answer.
    #[test]
    fn the_card_gets_only_a_release_of_the_feeds_own_pages() {
        crate::light::test_release_feed(Some(Some(FEED)));
        update_init(None, None);
        with(|s| {
            s.feed.answer = Some(answer_at("https://elsewhere.example/grimoire.apk"));
            s.feed.from = FEED.url;
        });
        assert_eq!(update_release(false), None);
        assert_eq!(update_release(true), None);
        assert!(!update_page_allowed("https://elsewhere.example/grimoire.apk"));
        let ours = format!("{PAGES}tag/v99.0.0");
        with(|s| s.feed.answer = Some(answer_at(&ours)));
        assert_eq!(update_release(true).map(|r| r.page), Some(ours.clone()));
        assert!(update_page_allowed(&ours));
        with(|s| s.feed.from = "https://releases.example/other");
        assert_eq!(update_release(true), None, "another feed's answer");
        // Without a feed, no page is one to open.
        crate::light::test_release_feed(Some(None));
        assert!(!update_page_allowed(&ours));
        assert_eq!(update_release(true), None);
        crate::light::test_release_feed(None);
        with(|s| s.feed = Feed::default());
    }
}

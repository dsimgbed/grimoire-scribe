//! Anki (fork): the Library modal in front of a review. The Home row's Anki launcher opens it (`Modal::Anki`):
//! it asks the helper (anki_sync.rs, always through its background worker, never on the UI thread) for the
//! sign-in state and then shows one of
//!   - **Sign in**: e-mail and password fields (the Library's keyboard, the password drawn as dots) and Sign in;
//!     then "Downloading your collection from AnkiWeb…" (one static line, a first download can take minutes)
//!     and the deck list;
//!   - **the deck list**: "Last sync: …", Sync now, one row per deck (indented by level) with its new, learning
//!     and review counts; a deck with nothing due shows a dash. Opening it syncs in the background when the
//!     last sync is over 10 minutes old (the rows stay usable, the header says "Syncing…");
//!   - **the full-sync choice** when AnkiWeb asks for one: Download from AnkiWeb (the default, with the count of
//!     reviews on this Kindle it would lose) and, only when AnkiWeb allows it, Upload from Kindle, which asks
//!     once more (Replace / Cancel) before anything is uploaded.
//! Like the vocabulary review it draws itself, takes taps and returns a result (`AdResult`) that library.rs acts
//! on. A deck tapped is `AdResult::StartReview`, which library.rs hands to the editor's Anki review mode.
//!
//! The launcher's label ("Anki", "Anki · 7") reads a tiny cache, `<store_root>/anki/anki.ini` (`due=`,
//! `last_sync=`, the last sync's `last_sent=`, `last_received=`, `last_media_up=`, `last_media_down=`, any other key
//! kept as found), rewritten whenever a Status, Decks or Sync result arrives, so the
//! Home screen never runs the helper. Nothing here shows unless the helper is installed (`anki_available`).
//!
//! The password: typed on the Library's masked keyboard, held in this struct's `password` only until the Sign in
//! job takes it (the job wipes it when it is dropped); it is never in a probe, a log or a shot (the field draws
//! dots, and `anki.password` says only how many characters).

use crate::anki_sync::*;
use crate::prelude::*;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

/// A deck shown must be sync'd at least this recently, else opening the list syncs in the background (s).
const STALE_SYNC_S: i64 = 10 * 60;

const AD_CLOSE: i32 = 1;
const AD_SYNC: i32 = 2;
const AD_DECK: i32 = 3;
const AD_EMAIL: i32 = 4;
const AD_PASSWORD: i32 = 5;
const AD_GO: i32 = 6;
const AD_DOWNLOAD: i32 = 7;
const AD_UPLOAD: i32 = 8;
const AD_REPLACE: i32 = 9;
const AD_CANCEL: i32 = 10;
const AD_RETRY: i32 = 11;
const AD_PREV: i32 = 12;
const AD_NEXT: i32 = 13;
const AD_NAMES: [(i32, &str); 12] = [
    (AD_CLOSE, "close"),
    (AD_SYNC, "sync"),
    (AD_EMAIL, "signin.email"),
    (AD_PASSWORD, "signin.password"),
    (AD_GO, "signin.go"),
    (AD_DOWNLOAD, "full.download"),
    (AD_UPLOAD, "full.upload"),
    (AD_REPLACE, "full.confirm"),
    (AD_CANCEL, "full.cancel"),
    (AD_RETRY, "retry"),
    (AD_PREV, "prev"),
    (AD_NEXT, "next"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdScreen {
    /// Asking the helper who is signed in (or, after a failure, saying why it could not).
    #[default]
    Checking,
    SignIn,
    Downloading,
    Decks,
    FullSync,
    Confirm,
}

impl AdScreen {
    fn name(self) -> &'static str {
        match self {
            AdScreen::Checking => "checking",
            AdScreen::SignIn => "signin",
            AdScreen::Downloading => "downloading",
            AdScreen::Decks => "decks",
            AdScreen::FullSync => "fullsync",
            AdScreen::Confirm => "confirm",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdResult {
    None,
    /// redraw the screen
    Changed,
    Close,
    /// the deck tapped: library.rs hands it to the editor's Anki review
    StartReview { deck_id: i64, deck_name: String },
    /// a field was tapped: open the Library's keyboard for it (`secret`: the password's, masked)
    EditField { secret: bool },
}

/// A helper job this modal has queued or started. (A Login's credentials wait in `AnkiDecks::login`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Status,
    Decks,
    Sync,
    FullDownload,
    FullUpload,
    Login,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Status => "status",
            Step::Decks => "decks",
            Step::Sync => "sync",
            Step::FullDownload => "full-download",
            Step::FullUpload => "full-upload",
            Step::Login => "login",
        }
    }
}

#[derive(Default)]
pub struct AnkiDecks {
    pub open: bool,
    screen: AdScreen,
    email: String,
    /// What the masked keyboard gave, until the Sign in job takes it.
    password: String,
    /// The credentials of a Sign in waiting for the worker (the job wipes the password).
    login: Option<(String, String)>,
    decks: Vec<DeckRow>,
    /// Unix seconds of the last sync, 0 never.
    last_sync: i64,
    syncing: bool,
    /// The last sync did not finish (offline, AnkiWeb down): the header says so.
    sync_failed: bool,
    /// What AnkiWeb said about a full sync: whether the Kindle may upload, how many of its reviews are not there.
    upload_ok: bool,
    unsynced: u32,
    /// What the last good sync moved (from the cache until this visit syncs); None when unknown.
    counts: Option<SyncSummary>,
    /// A line under the title: why the last step failed.
    note: String,
    /// The helper jobs waiting for the worker, and the one this modal has running.
    queue: VecDeque<Step>,
    running: Option<Step>,
    /// Every job started since opening, for the scenarios' `anki.jobs`.
    jobs: Vec<&'static str>,
    /// The first deck row shown (the list pages with Previous / Next).
    first: usize,
    hits: HitList,
    press: Press,
    pressed: Hit,
    has_pressed: bool,
}

static KNOWN_DECKS: Mutex<Option<Vec<DeckRow>>> = Mutex::new(None);

fn set_known_decks(rows: &[DeckRow]) {
    if let Ok(mut g) = KNOWN_DECKS.lock() {
        *g = Some(rows.to_vec());
    }
}

/// The last deck list the helper answered with, or `None` before any has arrived.
pub fn anki_known_decks() -> Option<Vec<DeckRow>> {
    KNOWN_DECKS.lock().ok()?.clone()
}

// ---- the launcher's cache: <store_root>/anki/anki.ini ----

fn cache_file() -> PathBuf {
    std::path::Path::new(&crate::store::store_root()).join("anki").join("anki.ini")
}

fn cache_parse(text: &str, key: &str) -> Option<i64> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')?.trim().parse::<i64>().ok())
}

/// The cache's `due` and `last_sync` (0 and 0 when the file is not there).
pub fn anki_cache_read() -> (u32, i64) {
    let text = std::fs::read_to_string(cache_file()).unwrap_or_default();
    (cache_parse(&text, "due").map_or(0, |v| v.clamp(0, i64::from(u32::MAX)) as u32), cache_parse(&text, "last_sync").unwrap_or(0))
}

/// Sets `due=` and/or `last_sync=` in the cache, keeping every other line (the review's `keep_ink=` and
/// `notebook=` among them), and writes it atomically. A failure is not an error: the launcher just shows the
/// older number.
pub fn anki_cache_update(due: Option<u32>, last_sync: Option<i64>) {
    let mut set: Vec<(&str, String)> = Vec::new();
    if let Some(d) = due {
        set.push(("due", d.to_string()));
    }
    if let Some(t) = last_sync {
        set.push(("last_sync", t.to_string()));
    }
    cache_set(&set);
}

/// What the last sync moved, as the deck list tells it. Removals count in their direction (a card deleted on
/// AnkiWeb is a change received), and a change is a card, note, review entry, deck, preset, tag or note type, so
/// the numbers are never worded as cards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub sent: u32,
    pub received: u32,
    pub media_up: u32,
    pub media_down: u32,
}

impl SyncSummary {
    pub fn from_counts(c: &SyncCounts) -> SyncSummary {
        SyncSummary { sent: c.sent.saturating_add(c.removed_there), received: c.received.saturating_add(c.removed_here), media_up: c.media_up, media_down: c.media_down }
    }

    /// "5 changes sent · 3 changes received · 2 media files", or "Up to date" when nothing moved.
    pub fn text(&self) -> String {
        let media = self.media_up.saturating_add(self.media_down);
        if self.sent == 0 && self.received == 0 && media == 0 {
            // TRANSLATORS: the Anki deck list's line under the sync line (about 900 px at 34 px): the last sync found nothing to send or receive.
            return tr("Up to date").to_string();
        }
        // TRANSLATORS: part of the Anki deck list's sync summary (about 450 px at 34 px): %d changes (cards, notes, reviews, decks) went to AnkiWeb. Not "cards": one answered card is about three changes.
        let sent = cformat!(ng_("%d change sent", "%d changes sent", i64::from(self.sent)), self.sent as i32);
        // TRANSLATORS: part of the Anki deck list's sync summary (about 450 px at 34 px): %d changes (cards, notes, reviews, decks) came from AnkiWeb.
        let received = cformat!(ng_("%d change received", "%d changes received", i64::from(self.received)), self.received as i32);
        let mut out = format!("{sent} \u{b7} {received}");
        if media > 0 {
            // TRANSLATORS: part of the Anki deck list's sync summary (about 300 px at 34 px): %d pictures and sounds moved, up or down, in the last sync.
            out.push_str(&format!(" \u{b7} {}", cformat!(ng_("%d media file", "%d media files", i64::from(media)), media.min(i32::MAX as u32) as i32)));
        }
        out
    }
}

/// The cache's numbers of the last sync; None when the last sync gave none (or failed).
pub fn anki_cache_counts() -> Option<SyncSummary> {
    let text = std::fs::read_to_string(cache_file()).ok()?;
    let get = |k: &str| cache_parse(&text, k).map(|v| v.clamp(0, i64::from(u32::MAX)) as u32);
    Some(SyncSummary { sent: get("last_sent")?, received: get("last_received")?, media_up: get("last_media_up").unwrap_or(0), media_down: get("last_media_down").unwrap_or(0) })
}

/// Remembers the last sync's numbers, or forgets them (None: unknown, or the sync failed).
pub fn anki_cache_set_counts(c: Option<SyncSummary>) {
    const KEYS: [&str; 4] = ["last_sent", "last_received", "last_media_up", "last_media_down"];
    match c {
        Some(c) => cache_edit(&[("last_sent", c.sent.to_string()), ("last_received", c.received.to_string()), ("last_media_up", c.media_up.to_string()), ("last_media_down", c.media_down.to_string())], &[]),
        None => cache_edit(&[], &KEYS),
    }
}

/// The text after `key=` in the cache (the review's `notebook=`), None when there is no such line.
pub fn anki_cache_get(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(cache_file()).ok()?;
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(|v| v.trim().to_string()))
}

/// Sets a `key=value` line in the cache (`keep_ink=1`, `notebook=ID`), keeping every other line.
pub fn anki_cache_set(key: &str, value: &str) {
    cache_set(&[(key, value.to_string())]);
}

fn cache_set(set: &[(&str, String)]) {
    cache_edit(set, &[]);
}

/// Sets the `set` lines and drops the `remove` keys' lines, keeping every other line.
fn cache_edit(set: &[(&str, String)], remove: &[&str]) {
    let path = cache_file();
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut out = String::new();
    for line in old.lines() {
        let key = line.split_once('=').map_or("", |(k, _)| k.trim());
        if set.iter().any(|(k, _)| *k == key) || remove.contains(&key) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    for (k, v) in set {
        out.push_str(&format!("{k}={v}\n"));
    }
    if out != old {
        crate::zotero_bridge::bridge_write_atomic(&path.to_string_lossy(), out.as_bytes());
    }
}

/// The Home row launcher's label: "Anki" or "Anki · 7" (the cards due at the last Status, Decks or Sync), or
/// None while the helper is not installed. It reads a file of a few bytes and never runs the helper.
pub fn anki_launcher_label() -> Option<String> {
    if !anki_available() {
        return None;
    }
    let (due, _) = anki_cache_read();
    if due == 0 {
        Some("Anki".to_string())
    } else {
        // TRANSLATORS: a launcher on the Home row (about 300 px at 34 px): Anki's flashcards. %d is how many cards are due today.
        Some(cformat!(tr("Anki · %d"), due as i32))
    }
}

/// The Library keyboard's title for the e-mail field or the (masked) password field.
pub fn anki_kb_title(secret: bool) -> &'static str {
    if secret {
        // TRANSLATORS: the keyboard's title (about 1000 px at 44 px) while the AnkiWeb password is typed.
        tr("AnkiWeb password")
    } else {
        // TRANSLATORS: the keyboard's title (about 1000 px at 44 px) while the AnkiWeb e-mail address is typed.
        tr("AnkiWeb e-mail")
    }
}

// ---- opening, closing ----

/// Opens the modal over the Library: the helper is asked who is signed in (in the background).
pub fn anki_decks_open(d: &mut AnkiDecks) {
    anki_decks_close(d);
    // (an answer an earlier visit left uncollected is no answer to this one)
    // (its numbers still go to the cache: the sync that ended a review lands here)
    // (a sync that wants a full sync starts this visit on the choice: nothing was synced)
    let mut full = None;
    while let Some(done) = anki_bg_poll() {
        full = orphan_done(done).or(full);
    }
    *d = AnkiDecks { open: true, counts: anki_cache_counts(), ..AnkiDecks::default() };
    if let Some((upload_ok, unsynced)) = full {
        full_required(d, upload_ok, unsynced);
    }
    d.queue.push_back(Step::Status);
    pump(d);
}

/// Closes it: the password is wiped. A job still running finishes by itself.
pub fn anki_decks_close(d: &mut AnkiDecks) {
    wipe_string(&mut d.password);
    if let Some((_, p)) = d.login.as_mut() {
        wipe_string(p);
    }
    d.login = None;
    d.open = false;
    d.queue.clear();
    d.running = None;
}

/// What the Library's keyboard typed into a field (`secret`: the password's).
pub fn anki_decks_set_field(d: &mut AnkiDecks, secret: bool, text: &str) {
    if secret {
        wipe_string(&mut d.password);
        d.password.push_str(text);
    } else {
        d.email = text.trim().to_string();
    }
    d.note.clear();
}

/// What the e-mail field holds now (the keyboard opens with it).
pub fn anki_decks_email(d: &AnkiDecks) -> &str {
    &d.email
}

// ---- the helper jobs ----

fn job_for(d: &mut AnkiDecks, s: Step) -> Option<AnkiBgJob> {
    Some(match s {
        Step::Status => AnkiBgJob::Status,
        Step::Decks => AnkiBgJob::Decks,
        Step::Sync => AnkiBgJob::Sync,
        Step::FullDownload => AnkiBgJob::FullDownload,
        Step::FullUpload => AnkiBgJob::FullUpload,
        Step::Login => {
            let (email, password) = d.login.take()?;
            AnkiBgJob::Login { email, password }
        }
    })
}

/// Collects a finished job's answer and starts the next one waiting. True when the screen changed.
fn pump(d: &mut AnkiDecks) -> bool {
    let mut changed = false;
    if let Some(step) = d.running {
        if let Some(done) = anki_bg_poll() {
            d.running = None;
            changed |= finished(d, step, done);
        }
    }
    if d.running.is_none() && !anki_bg_busy() {
        // A job this visit did not start (one an earlier visit left running when the modal closed) has finished:
        // keep what it tells the launcher's cache, then let it go, or the worker would refuse every job after it.
        if let Some(done) = anki_bg_poll() {
            // (the sync that ended a review finishing while the modal is open: the line shows its numbers now)
            let synced = matches!(done, AnkiBgDone::Sync(_) | AnkiBgDone::Full(_));
            let full = orphan_done(done);
            if synced {
                d.counts = anki_cache_counts();
                d.last_sync = d.last_sync.max(anki_cache_read().1);
                changed = true;
            }
            // (it wants a full sync: the choice screen at once, as for the modal's own sync)
            if let Some((upload_ok, unsynced)) = full {
                full_required(d, upload_ok, unsynced);
            }
        }
        if let Some(&step) = d.queue.front() {
            if let Some(job) = job_for(d, step) {
                if anki_bg_start(job) {
                    d.queue.pop_front();
                    d.running = Some(step);
                    d.jobs.push(step.name());
                    if step == Step::Sync {
                        d.syncing = true;
                        changed = true;
                    }
                }
            } else {
                d.queue.pop_front();
            }
        }
    }
    changed
}

/// What a finished job that no screen is waiting for still tells the cache (the launcher's due count, the last
/// sync's time and numbers). UI thread only (the store root is per thread); the sync that ends a review
/// session (editor/anki.rs) is collected here by the next visit's open or pump. A sync that wants a full sync
/// synced nothing: the cached numbers are dropped (they would describe an older sync), no sync time is written,
/// and the answer is returned (upload allowed, reviews not on AnkiWeb) for the screen to offer the choice.
fn orphan_done(done: AnkiBgDone) -> Option<(bool, u32)> {
    match done {
        AnkiBgDone::Status(Ok(st)) => anki_cache_update(Some(st.due), Some(st.last_sync)),
        AnkiBgDone::Decks(Ok((rows, due))) => {
            anki_cache_update(Some(due), None);
            set_known_decks(&rows);
        }
        AnkiBgDone::Sync(Ok(SyncResult::Synced { counts, .. })) => {
            anki_cache_update(None, Some(now()));
            anki_cache_set_counts(counts.as_ref().map(SyncSummary::from_counts));
        }
        AnkiBgDone::Sync(Err(_)) => anki_cache_set_counts(None),
        AnkiBgDone::Sync(Ok(SyncResult::FullRequired { upload_ok, unsynced, .. })) => {
            anki_cache_set_counts(None);
            return Some((upload_ok, unsynced));
        }
        AnkiBgDone::Full(Ok(_)) => {
            anki_cache_update(None, Some(now()));
            anki_cache_set_counts(None);
        }
        _ => {}
    }
    None
}

/// AnkiWeb wants a full sync (the modal's own sync or the one that ended a review): the choice screen, and no
/// numbers of an older sync on the line.
fn full_required(d: &mut AnkiDecks, upload_ok: bool, unsynced: u32) {
    d.syncing = false;
    d.upload_ok = upload_ok;
    d.unsynced = unsynced;
    d.screen = AdScreen::FullSync;
}

fn now() -> i64 {
    wall_time()
}

fn fail(d: &mut AnkiDecks, e: &AnkiError, back: AdScreen) {
    d.note = e.message();
    d.screen = back;
}

/// What a finished job does to the screen and what runs next.
fn finished(d: &mut AnkiDecks, step: Step, done: AnkiBgDone) -> bool {
    match (step, done) {
        (Step::Status, AnkiBgDone::Status(Ok(st))) => {
            anki_cache_update(Some(st.due), Some(st.last_sync));
            d.last_sync = st.last_sync;
            if d.screen != AdScreen::FullSync {
                // (on the choice screen the sync's own count of reviews AnkiWeb lacks stays)
                d.unsynced = st.unsynced;
            }
            if !st.logged_in {
                d.screen = AdScreen::SignIn;
            } else if !st.has_collection {
                d.screen = AdScreen::Downloading;
                d.queue.push_back(Step::FullDownload);
                d.queue.push_back(Step::Decks);
            } else {
                d.queue.push_back(Step::Decks);
                if st.last_sync == 0 || now() - st.last_sync > STALE_SYNC_S {
                    d.queue.push_back(Step::Sync);
                }
            }
        }
        (Step::Status, AnkiBgDone::Status(Err(e))) => fail(d, &e, AdScreen::Checking),
        (Step::Decks, AnkiBgDone::Decks(Ok((rows, due)))) => {
            anki_cache_update(Some(due), None);
            set_known_decks(&rows);
            d.decks = rows;
            d.first = d.first.min(d.decks.len().saturating_sub(1));
            if !matches!(d.screen, AdScreen::FullSync | AdScreen::Confirm) {
                d.screen = AdScreen::Decks;
            }
        }
        (Step::Decks, AnkiBgDone::Decks(Err(e))) => fail(d, &e, if d.decks.is_empty() { AdScreen::Checking } else { AdScreen::Decks }),
        (Step::Sync, AnkiBgDone::Sync(Ok(SyncResult::Synced { counts, .. }))) => {
            d.syncing = false;
            d.sync_failed = false;
            d.note.clear();
            d.last_sync = now();
            anki_cache_update(None, Some(d.last_sync));
            // (an older helper sends none: nothing is shown rather than zeros)
            d.counts = counts.as_ref().map(SyncSummary::from_counts);
            anki_cache_set_counts(d.counts);
            d.queue.push_back(Step::Decks);
        }
        (Step::Sync, AnkiBgDone::Sync(Ok(SyncResult::FullRequired { upload_ok, unsynced, .. }))) => {
            full_required(d, upload_ok, unsynced);
        }
        (Step::Sync, AnkiBgDone::Sync(Err(e))) => {
            d.syncing = false;
            d.sync_failed = true;
            d.counts = None;
            anki_cache_set_counts(None);
            d.note = e.message();
            if matches!(e, AnkiError::Auth | AnkiError::NoLogin) {
                d.screen = AdScreen::SignIn;
            }
        }
        (Step::Login, AnkiBgDone::Done(Ok(()))) => {
            d.screen = AdScreen::Downloading;
            d.queue.push_back(Step::FullDownload);
            d.queue.push_back(Step::Decks);
        }
        (Step::Login, AnkiBgDone::Done(Err(e))) => fail(d, &e, AdScreen::SignIn),
        (Step::FullDownload | Step::FullUpload, AnkiBgDone::Full(Ok(_))) => {
            d.sync_failed = false;
            d.note.clear();
            d.last_sync = now();
            anki_cache_update(None, Some(d.last_sync));
            // (a full sync replaces one side: the last incremental sync's numbers no longer describe anything)
            d.counts = None;
            anki_cache_set_counts(None);
            d.queue.push_back(Step::Decks);
        }
        (Step::FullDownload, AnkiBgDone::Full(Err(e))) => {
            // (first download: Try again asks Status again, which finds no collection and downloads again)
            let back = if d.decks.is_empty() { AdScreen::Checking } else { AdScreen::FullSync };
            fail(d, &e, back);
        }
        (Step::FullUpload, AnkiBgDone::Full(Err(e))) => fail(d, &e, AdScreen::FullSync),
        _ => {
            // (an answer of another kind than the job asked for: nothing to show)
            d.note = AnkiError::Bad(String::new()).message();
            d.screen = AdScreen::Checking;
        }
    }
    true
}

/// The modal's tick: collects the helper's answers. `Changed` when the screen should be drawn again.
pub fn anki_decks_tick(d: &mut AnkiDecks) -> AdResult {
    if !d.open {
        return AdResult::None;
    }
    if pump(d) {
        // (an answer may have queued the next job: start it now, not at the next tick)
        pump(d);
        AdResult::Changed
    } else {
        AdResult::None
    }
}

// ---- layout and drawing ----

fn mm(dpi: f32, v: f32) -> i32 {
    mm_to_px(v, dpi).round() as i32
}

/// "2026-12-16 14:32" in the Kindle's local time.
fn when(t: i64) -> String {
    let tm = crate::util::local_tm(t);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// The line under the sync line: what the last sync sent and received. Empty while syncing, after a failed sync
/// and when the helper gave no numbers.
pub fn anki_decks_summary_line(d: &AnkiDecks) -> String {
    match d.counts {
        Some(c) if !d.syncing && !d.sync_failed => c.text(),
        _ => String::new(),
    }
}

/// The header's line about the sync: what the last one did.
pub fn anki_decks_status_line(d: &AnkiDecks) -> String {
    if d.syncing {
        // TRANSLATORS: the Anki screen's header line (about 900 px at 34 px) while it syncs with AnkiWeb in the background.
        return tr("Syncing…").to_string();
    }
    match (d.sync_failed, d.last_sync > 0) {
        // TRANSLATORS: the Anki screen's header line (about 900 px at 34 px): the last sync did not finish; %s is the time of the last one that did.
        (true, true) => cformat!(tr("Not synced. Last sync: %s"), when(d.last_sync).as_str()),
        // TRANSLATORS: the Anki screen's header line (about 900 px at 34 px): the last sync did not finish and none ever did.
        (true, false) => tr("Not synced").to_string(),
        // TRANSLATORS: the Anki screen's header line (about 900 px at 34 px): %s is the date and time of the last sync with AnkiWeb.
        (false, true) => cformat!(tr("Last sync: %s"), when(d.last_sync).as_str()),
        // TRANSLATORS: the Anki screen's header line (about 900 px at 34 px): this Kindle has not synced with AnkiWeb yet.
        (false, false) => tr("Not synced yet").to_string(),
    }
}

fn small_px() -> f32 {
    ui_text_size() * 0.8
}

/// A bordered field: its label above, its value (or dots) inside.
fn field(c: &mut Canvas, r: Rect, label: &str, value: &str) {
    let lh = (ui_text_size() * 1.4) as i32;
    ui_text(c, FontFace::Regular, small_px(), small_px() * 0.7, Rect::new(r.x, r.y, r.w, lh), label, 1, false, 0);
    let b = Rect::new(r.x, r.y + lh, r.w, r.h - lh);
    canvas_rect_outline(c, b, ui_px(3.0), 0);
    let pad = ui_px(16.0);
    ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, Rect::new(b.x + pad, b.y, b.w - 2 * pad, b.h), value, 1, false, 0);
}

fn dots(n: usize) -> String {
    "\u{2022}".repeat(n.min(40))
}

/// Draws the whole screen (white, then the screen's controls) and sets the hits; the rect it drew.
pub fn anki_decks_draw(d: &mut AnkiDecks, a: &mut App) -> Rect {
    hits_clear(&mut d.hits);
    let (w, h, dpi) = (a.w, a.h, a.dpi);
    let all = Rect::new(0, 0, w, h);
    if !d.open {
        return RECT_EMPTY;
    }
    let m = mm(dpi, 8.0);
    let bh = mm(dpi, 14.0);
    let gap = mm(dpi, 4.0);
    let c = &mut a.screen;
    canvas_fill(c, all, 255);
    let close = Rect::new(w - m - bh, m, bh, bh);
    ui_button_hollow(c, close, IconKind::Close, ButtonStyle::Plain);
    hits_add(&mut d.hits, close, AD_CLOSE, 0);
    let head = |c: &mut Canvas, s: &str| ui_text(c, FontFace::Title, ui_title_size(), ui_title_size() * 0.7, Rect::new(m, m, close.x - m - gap, bh), s, 1, false, 0);
    match d.screen {
        AdScreen::Checking => {
            head(c, "Anki");
            let body = Rect::new(m, m + bh + m, w - 2 * m, (ui_text_size() * 6.0) as i32);
            if d.note.is_empty() {
                // TRANSLATORS: a line on the Anki screen (about 1500 px at 44 px) while it asks the helper who is signed in.
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, body, tr("Checking Anki…"), 3, false, 0);
            } else {
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, body, &d.note, 4, false, 0);
                let retry = Rect::new(m, body.y + body.h + gap, mm(dpi, 50.0), bh);
                // TRANSLATORS: a button on the Anki screen (about 500 px at 44 px): ask again after a failure.
                ui_button(c, retry, IconKind::Update, tr("Try again"), ButtonStyle::Primary);
                hits_add(&mut d.hits, retry, AD_RETRY, 0);
            }
        }
        AdScreen::SignIn => {
            // TRANSLATORS: the Anki sign-in screen's title (about 1300 px at 64 px). AnkiWeb is a service's name.
            head(c, tr("Sign in to AnkiWeb"));
            let fh = mm(dpi, 26.0);
            let email = Rect::new(m, m + bh + m, w - 2 * m, fh);
            let pass = Rect::new(m, email.y + email.h + gap, w - 2 * m, fh);
            // TRANSLATORS: a field's label on the Anki sign-in screen (about 700 px at 35 px): the AnkiWeb account's e-mail address.
            field(c, email, tr("E-mail"), &d.email);
            // TRANSLATORS: a field's label on the Anki sign-in screen (about 700 px at 35 px): the AnkiWeb account's password.
            field(c, pass, tr("Password"), &dots(d.password.chars().count()));
            hits_add(&mut d.hits, email, AD_EMAIL, 0);
            hits_add(&mut d.hits, pass, AD_PASSWORD, 0);
            let signing = d.running == Some(Step::Login) || d.queue.contains(&Step::Login);
            let go = Rect::new(m, pass.y + pass.h + gap, w - 2 * m, bh);
            // TRANSLATORS: the Anki sign-in screen's button (about 1500 px at 44 px).
            ui_button(c, go, IconKind::Check, tr("Sign in"), if signing { ButtonStyle::Disabled } else { ButtonStyle::Primary });
            hits_add(&mut d.hits, go, AD_GO, 0);
            let line = Rect::new(m, go.y + go.h + gap, w - 2 * m, (ui_text_size() * 4.0) as i32);
            if signing {
                // TRANSLATORS: a line on the Anki sign-in screen (about 1500 px at 44 px) while AnkiWeb checks the password.
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, line, tr("Signing in…"), 2, false, 0);
            } else if !d.note.is_empty() {
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, line, &d.note, 3, false, 0);
            }
        }
        AdScreen::Downloading => {
            head(c, "Anki");
            let body = Rect::new(m, m + bh + m, w - 2 * m, (ui_text_size() * 6.0) as i32);
            // TRANSLATORS: a line on the Anki screen (about 1500 px at 44 px) while the cards are downloaded; it can take minutes and shows no progress.
            ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, body, tr("Downloading your collection from AnkiWeb…"), 3, false, 0);
        }
        AdScreen::Decks => draw_decks(d, c, (w, h, dpi), close, bh, m, gap),
        AdScreen::FullSync => {
            let t = Rect::new(m, m + bh + m, w - 2 * m, (ui_title_size() * 2.6) as i32);
            head(c, "Anki");
            // TRANSLATORS: the Anki screen's title (about 1500 px at 64 px, two lines) when AnkiWeb wants the cards replaced one way or the other.
            ui_text(c, FontFace::Title, ui_title_size(), ui_title_size() * 0.7, t, tr("AnkiWeb needs a full sync."), 2, false, 0);
            let mut y = t.y + t.h;
            let dl = Rect::new(m, y + gap, w - 2 * m, bh);
            // TRANSLATORS: a button on the Anki full-sync screen (about 1500 px at 44 px): replace this Kindle's cards with AnkiWeb's. The safe choice.
            ui_button(c, dl, IconKind::Download, tr("Download from AnkiWeb"), ButtonStyle::Primary);
            hits_add(&mut d.hits, dl, AD_DOWNLOAD, 0);
            y = dl.y + dl.h;
            if d.unsynced > 0 {
                let warn = Rect::new(m, y + gap, w - 2 * m, (ui_text_size() * 4.0) as i32);
                // TRANSLATORS: a warning under Download on the Anki full-sync screen (about 1500 px at 44 px, two lines): %d is how many reviews were answered on this Kindle and never reached AnkiWeb.
                let msg = cformat!(ng_("%d review on this Kindle that is not on AnkiWeb will be lost.", "%d reviews on this Kindle that are not on AnkiWeb will be lost.", i64::from(d.unsynced)), d.unsynced as i32);
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, warn, &msg, 3, false, 0);
                y = warn.y + warn.h;
            }
            if d.upload_ok {
                let up = Rect::new(m, y + gap * 2, w - 2 * m, bh);
                // TRANSLATORS: a button on the Anki full-sync screen (about 1500 px at 44 px): replace AnkiWeb's cards with this Kindle's. It asks once more.
                ui_button(c, up, IconKind::Up, tr("Upload from Kindle"), ButtonStyle::Plain);
                hits_add(&mut d.hits, up, AD_UPLOAD, 0);
                y = up.y + up.h;
            }
            if !d.note.is_empty() {
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, Rect::new(m, y + gap, w - 2 * m, (ui_text_size() * 4.0) as i32), &d.note, 3, false, 0);
            }
        }
        AdScreen::Confirm => {
            head(c, "Anki");
            let t = Rect::new(m, m + bh + m, w - 2 * m, (ui_title_size() * 4.0) as i32);
            // TRANSLATORS: the Anki upload question (about 1500 px at 64 px, three lines): sending this Kindle's cards to AnkiWeb overwrites every other copy.
            ui_text(c, FontFace::Title, ui_title_size() * 0.9, ui_title_size() * 0.9, t, tr("This replaces the collection on AnkiWeb, your laptop and your phone."), 4, false, 0);
            let bw = (w - 2 * m - gap) / 2;
            let cancel = Rect::new(m, t.y + t.h + gap, bw, bh);
            let replace = Rect::new(m + bw + gap, cancel.y, bw, bh);
            // TRANSLATORS: a button (about 700 px at 44 px) that backs out of the Anki upload. The safe choice.
            ui_button(c, cancel, IconKind::Close, tr("Cancel"), ButtonStyle::Primary);
            // TRANSLATORS: a button (about 700 px at 44 px) that goes on with the Anki upload and replaces AnkiWeb's cards.
            ui_button(c, replace, IconKind::Up, tr("Replace"), ButtonStyle::Plain);
            hits_add(&mut d.hits, cancel, AD_CANCEL, 0);
            hits_add(&mut d.hits, replace, AD_REPLACE, 0);
        }
    }
    all
}

/// How many deck rows fit under the list's header.
fn rows_per_page(h: i32, dpi: f32, top: i32) -> usize {
    let room = h - top - mm(dpi, 8.0) - mm(dpi, 14.0) - mm(dpi, 4.0);
    (room / mm(dpi, 14.0)).max(1) as usize
}

fn draw_decks(d: &mut AnkiDecks, c: &mut Canvas, (w, h, dpi): (i32, i32, f32), close: Rect, bh: i32, m: i32, gap: i32) {
    ui_text(c, FontFace::Title, ui_title_size(), ui_title_size() * 0.7, Rect::new(m, m, close.x - m - gap, bh), "Anki", 1, false, 0);
    // The sync line and Sync now.
    let sw = mm(dpi, 44.0);
    let sync = Rect::new(w - m - sw, m + bh + gap, sw, bh);
    let line = Rect::new(m, sync.y, sync.x - gap - m, bh);
    ui_text(c, FontFace::Regular, small_px(), small_px() * 0.6, line, &anki_decks_status_line(d), 2, false, 0);
    // TRANSLATORS: the Anki deck list's button (about 520 px at 44 px): sync with AnkiWeb now.
    ui_button(c, sync, IconKind::Update, tr("Sync now"), if d.syncing { ButtonStyle::Disabled } else { ButtonStyle::Plain });
    hits_add(&mut d.hits, sync, AD_SYNC, 0);
    let mut y = sync.y + sync.h + gap;
    let summary = anki_decks_summary_line(d);
    if !summary.is_empty() {
        let sl = Rect::new(m, y, w - 2 * m, (small_px() * 1.5) as i32);
        ui_text(c, FontFace::Regular, small_px(), small_px() * 0.6, sl, &summary, 1, false, 0);
        y += sl.h;
    }
    if d.sync_failed && !d.note.is_empty() {
        let nl = Rect::new(m, y, w - 2 * m, (small_px() * 2.4) as i32);
        ui_text(c, FontFace::Regular, small_px(), small_px() * 0.6, nl, &d.note, 2, false, 0);
        y += nl.h;
    }
    // The column heads.
    let cw = mm(dpi, 24.0);
    let cols = [w - m - 3 * cw, w - m - 2 * cw, w - m - cw];
    // TRANSLATORS: the Anki deck list's column heads (about 270 px at 34 px each): cards not seen yet, cards being learned, and cards to review.
    let heads = [tr("New"), tr("Learn"), tr("Review")];
    let hh = mm(dpi, 9.0);
    for (x, t) in cols.iter().zip(heads) {
        ui_text(c, FontFace::Bold, small_px(), small_px() * 0.6, Rect::new(*x, y, cw, hh), t, 1, true, 0);
    }
    y += hh;
    ui_rule(c, m, w - m, y, ui_px(3.0), 0);
    y += ui_px(6.0);
    let per = rows_per_page(h, dpi, y);
    let rh = mm(dpi, 14.0);
    if d.decks.is_empty() {
        // TRANSLATORS: a line on the Anki deck list (about 1500 px at 44 px) when the collection has no decks.
        ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, Rect::new(m, y, w - 2 * m, rh * 2), tr("No decks yet."), 2, false, 0);
    }
    let shown = d.first..(d.first + per).min(d.decks.len());
    for i in shown.clone() {
        let row = Rect::new(m, y, w - 2 * m, rh);
        let deck = &d.decks[i];
        let indent = mm(dpi, 6.0) * deck.level.min(6) as i32;
        let leaf = deck.name.rsplit("::").next().unwrap_or(&deck.name);
        let name_w = cols[0] - m - indent - gap;
        ui_text(c, if deck.level == 0 { FontFace::Bold } else { FontFace::Regular }, ui_text_size(), ui_text_size() * 0.7, Rect::new(m + indent, y, name_w, rh), leaf, 1, false, 0);
        if deck.new + deck.learn + deck.review == 0 {
            ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size(), Rect::new(cols[0], y, 3 * cw, rh), "\u{2014}", 1, true, 0);
        } else {
            for (x, n) in cols.iter().zip([deck.new, deck.learn, deck.review]) {
                ui_text(c, FontFace::Regular, ui_text_size(), ui_text_size() * 0.7, Rect::new(*x, y, cw, rh), &n.to_string(), 1, true, 0);
            }
        }
        ui_rule(c, m, w - m, y + rh - 1, ui_px(1.0), 160);
        hits_add(&mut d.hits, row, AD_DECK, i as i32);
        y += rh;
    }
    // Paging, when the decks are more than a screen holds.
    if d.decks.len() > per {
        let by = h - m - bh;
        let pw = mm(dpi, 30.0);
        let prev = Rect::new(m, by, pw, bh);
        let next = Rect::new(w - m - pw, by, pw, bh);
        ui_button_hollow(c, prev, IconKind::Prev, if d.first == 0 { ButtonStyle::Disabled } else { ButtonStyle::Plain });
        ui_button_hollow(c, next, IconKind::Next, if shown.end >= d.decks.len() { ButtonStyle::Disabled } else { ButtonStyle::Plain });
        hits_add(&mut d.hits, prev, AD_PREV, 0);
        hits_add(&mut d.hits, next, AD_NEXT, 0);
    }
}

// ---- taps ----

fn first_step_back(d: &mut AnkiDecks) {
    // (Checking's Try again: ask again from the start)
    d.note.clear();
    d.queue.clear();
    d.queue.push_back(Step::Status);
    d.screen = AdScreen::Checking;
}

/// Acts on a tapped control: `id` and `arg` as the hit list holds them.
fn act(d: &mut AnkiDecks, id: i32, arg: i32) -> AdResult {
    match id {
        AD_CLOSE => {
            anki_decks_close(d);
            AdResult::Close
        }
        AD_SYNC if d.screen == AdScreen::Decks && !d.syncing && d.running.is_none() => {
            d.note.clear();
            d.queue.push_back(Step::Sync);
            pump(d);
            AdResult::Changed
        }
        AD_DECK if d.screen == AdScreen::Decks => match d.decks.get(arg as usize) {
            Some(deck) => AdResult::StartReview { deck_id: deck.id, deck_name: deck.name.clone() },
            None => AdResult::None,
        },
        AD_EMAIL if d.screen == AdScreen::SignIn => AdResult::EditField { secret: false },
        AD_PASSWORD if d.screen == AdScreen::SignIn => AdResult::EditField { secret: true },
        AD_GO if d.screen == AdScreen::SignIn => {
            if d.running == Some(Step::Login) || d.queue.contains(&Step::Login) {
                return AdResult::None;
            }
            if d.email.is_empty() || d.password.is_empty() {
                // TRANSLATORS: a line on the Anki sign-in screen (about 1500 px at 44 px) when Sign in is tapped before both fields are filled.
                d.note = tr("Type your AnkiWeb e-mail and password first.").to_string();
                return AdResult::Changed;
            }
            d.note.clear();
            // (the field clears now; the job gets the only copy and wipes it)
            d.login = Some((d.email.clone(), std::mem::take(&mut d.password)));
            d.queue.push_back(Step::Login);
            pump(d);
            AdResult::Changed
        }
        AD_DOWNLOAD if d.screen == AdScreen::FullSync => {
            d.note.clear();
            d.screen = AdScreen::Downloading;
            d.queue.push_back(Step::FullDownload);
            d.queue.push_back(Step::Decks);
            pump(d);
            AdResult::Changed
        }
        AD_UPLOAD if d.screen == AdScreen::FullSync && d.upload_ok => {
            d.note.clear();
            d.screen = AdScreen::Confirm;
            AdResult::Changed
        }
        AD_REPLACE if d.screen == AdScreen::Confirm && d.upload_ok => {
            d.note.clear();
            d.screen = AdScreen::Downloading;
            d.queue.push_back(Step::FullUpload);
            d.queue.push_back(Step::Decks);
            pump(d);
            AdResult::Changed
        }
        AD_CANCEL if d.screen == AdScreen::Confirm => {
            // (nothing was sent: back to the list, which says the Kindle is not synced)
            d.sync_failed = true;
            d.screen = AdScreen::Decks;
            if d.decks.is_empty() && d.running.is_none() {
                d.queue.push_back(Step::Decks);
                pump(d);
            }
            AdResult::Changed
        }
        AD_RETRY if d.screen == AdScreen::Checking => {
            first_step_back(d);
            pump(d);
            AdResult::Changed
        }
        AD_PREV if d.screen == AdScreen::Decks => {
            d.first = d.first.saturating_sub(d.page_len());
            AdResult::Changed
        }
        AD_NEXT if d.screen == AdScreen::Decks => {
            if d.first + d.page_len() < d.decks.len() {
                d.first += d.page_len();
            }
            AdResult::Changed
        }
        _ => AdResult::None,
    }
}

impl AnkiDecks {
    /// How many rows the last draw showed per page (the hits say: every deck row is one).
    fn page_len(&self) -> usize {
        self.hits.h.iter().filter(|h| h.id == AD_DECK).count().max(1)
    }
}

/// A tap at (x, y): the control there acts. (`anki_decks_pointer` is the touch path, which shows the press.)
pub fn anki_decks_tap(d: &mut AnkiDecks, x: i32, y: i32) -> AdResult {
    if !d.open {
        return AdResult::None;
    }
    match hits_find(&d.hits, x as f32, y as f32).copied() {
        Some(h) => act(d, h.id, h.arg),
        None => AdResult::None,
    }
}

/// A contact on the screen while the modal is up. `dirty`: what it drew, refreshed (Ui) by the caller when the
/// result is None.
pub fn anki_decks_pointer(d: &mut AnkiDecks, a: &mut App, ev: &InEvent, dirty: &mut Rect) -> AdResult {
    *dirty = RECT_EMPTY;
    let ph = app_pointer_phase(ev);
    if !d.open || ph < 0 {
        return AdResult::None;
    }
    if ph == 0 {
        press_begin(&mut d.press, ev.x, ev.y, ev.t_ms);
        match hits_find(&d.hits, ev.x, ev.y).copied() {
            Some(h) => {
                d.pressed = h;
                d.has_pressed = true;
                app_press_feedback(a, h.r);
            }
            None => d.has_pressed = false,
        }
        return AdResult::None;
    }
    if !d.has_pressed {
        return AdResult::None;
    }
    press_move(&mut d.press, ev.x, ev.y);
    if ph == 1 {
        return AdResult::None;
    }
    d.has_pressed = false;
    let h = d.pressed;
    canvas_invert(&mut a.screen, h.r);
    *dirty = h.r;
    if touch_cancelled(ev) || !press_is_tap(&d.press, h.r) {
        return AdResult::None;
    }
    act(d, h.id, h.arg)
}

// ---- names for the scenarios and the tests ----

fn name_of(h: &Hit) -> String {
    if h.id == AD_DECK {
        return format!("anki.deck.{}", h.arg + 1);
    }
    AD_NAMES.iter().find(|(id, _)| *id == h.id).map_or(String::new(), |(_, n)| format!("anki.{n}"))
}

/// The control at (x, y) by name, empty for none (`library.ui_at.X.Y`). Deck rows are numbered from 1.
pub fn anki_decks_hit_name(d: &AnkiDecks, x: i32, y: i32) -> String {
    if !d.open {
        return String::new();
    }
    hits_find(&d.hits, x as f32, y as f32).map_or(String::new(), name_of)
}

/// The centre of a named control as last drawn (`tap library anki.NAME`): `anki.sync`, `anki.deck.N` (from 1),
/// `anki.signin.email`, `anki.signin.password`, `anki.signin.go`, `anki.full.download`, `anki.full.upload`,
/// `anki.full.confirm`, `anki.full.cancel`, `anki.retry`, `anki.close`, `anki.prev`, `anki.next`.
pub fn anki_decks_point(d: &AnkiDecks, name: &str) -> Option<(i32, i32)> {
    if !d.open {
        return None;
    }
    let want = if name.starts_with("anki.") { name.to_string() } else { format!("anki.{name}") };
    d.hits.h.iter().find(|h| name_of(h) == want).map(|h| (h.r.x + h.r.w / 2, h.r.y + h.r.h / 2))
}

/// `library.anki.KEY` and `anki.KEY`: `screen` (checking, signin, downloading, decks, fullsync, confirm), `status`
/// (the header's sync line), `summary` (the line under it: what the last sync sent and received), `note`, `jobs` (the helper jobs started since opening, joined by `,`), `decks` (how
/// many), `rows` (their names, `|`), `email`, `password` (only how many characters it has), `unsynced`, `upload`.
/// None while closed.
pub fn anki_decks_probe(d: &AnkiDecks, key: &str) -> Option<String> {
    if !d.open {
        return None;
    }
    match key {
        "screen" => Some(d.screen.name().to_string()),
        "status" => Some(anki_decks_status_line(d)),
        "summary" => Some(anki_decks_summary_line(d)),
        "note" => Some(d.note.clone()),
        "jobs" => Some(d.jobs.join(",")),
        "decks" => Some(d.decks.len().to_string()),
        "rows" => Some(d.decks.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join("|")),
        "email" => Some(d.email.clone()),
        "password" => Some(d.password.chars().count().to_string()),
        "unsynced" => Some(d.unsynced.to_string()),
        "upload" => Some(if d.upload_ok { "yes" } else { "no" }.to_string()),
        _ => None,
    }
}

/// Every control rect as last drawn, for tests (each must be a finger's size and none may overlap).
pub fn anki_decks_hit_rects(d: &AnkiDecks) -> Vec<Rect> {
    d.hits.h.iter().map(|h| h.r).collect()
}

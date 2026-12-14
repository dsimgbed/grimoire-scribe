//! Link to Napture on the Kindle (grimoire-link/2, docs/LINK-PROTOCOL.md): a paired computer reads this Kindle's
//! notebooks, offers it a PDF, and watches its screen, each with the Kindle's own rules, without the Share screen.
//!
//! The protocol's primitives, records and datagrams are linkwire.rs's; the peers, the pairing card and the sessions
//! are linkstate.rs's, which reads no clock and opens no file. This module is the one place the rest of the app
//! speaks to (section 14 of the protocol): it keeps that state for the process behind one lock, reads and writes
//! the peers file in Grimoire's own folder (userfonts::own_state_folder, never the storage a computer reads over
//! USB), and adds what is the app's: the row, sleep, the PDF a computer offers and the question about it, the
//! question before a computer may watch, who watches, and the notices. The server side is httpd.rs and
//! linkhttp.rs (`/link/v2/*`), the UDP socket linkfind.rs; neither keeps a key.
//!
//! All of it runs on the main thread. Nothing here logs a number, a key, a random, a MAC, a tag, a token, a session
//! or peer id, a device id, a computer's name or a PDF's name.

use crate::linkstate::LinkState;
use crate::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;

pub use crate::linkstate::{PairCard, PairFailure, PairNumber, PairPhase, PairRefusal, PeerId, PeerInfo, PlainError, SessionTag};
pub use crate::linkwire::{LinkOpener, LinkSealer, OpenError, Opened};

/// The peers file, in the link's folder of Grimoire's own (section 6.1).
const PEERS_FILE: &str = "peers";
/// The 2.4 link's key file and its temporary file, deleted at the first start (section 6.6).
const OLD_FILES: [&str; 2] = ["state", "state.tmp"];
/// A PDF a computer offers: at least this many bytes (the import's limit is upload::UPLOAD_MAX).
pub const PUSH_MIN: u64 = 5;
/// The question about a PDF stays up this long at most.
pub const PUSH_ASK_MS: u32 = 120_000;
/// An accepted PDF's body must start this soon after the yes.
pub const PUSH_BODY_START_MS: u32 = 30_000;
/// No offer is taken this soon after the last PDF ended, however it ended.
pub const PUSH_QUIET_MS: u32 = 5_000;
/// After this many declines of one computer's PDFs within DECLINE_WINDOW_MS, its offers answer busy for
/// DECLINE_BUSY_MS without asking; the same, counted apart, for its asks to watch (chosen: 3 in 10 minutes, then 10
/// minutes). A computer that asks again after every no cannot keep a question over the screen (it closes Paired
/// computers, where it would be forgotten).
const DECLINES_MAX: usize = 3;
const DECLINE_WINDOW_MS: u32 = 600_000;
const DECLINE_BUSY_MS: u32 = 600_000;
/// A question's buttons take input only this long after it appears.
pub const READY_MS: u32 = 1_000;
/// The question before a computer watches goes this long after it appeared, unanswered.
pub const LIVE_QUESTION_MS: u32 = 30_000;
/// Live view stops this long after the link's last viewer left (Live view's own rule).
pub const LIVE_NONE_MS: u32 = 8_000;
/// A link viewer keeps the Kindle awake at most this long without local input (chosen: 10 minutes).
pub const LIVE_AWAKE_MS: u32 = 600_000;

/// Where the PDF a computer offered is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushState {
    Asking,
    Accepted,
    /// its body is coming in
    Receiving,
    Declined,
    Expired,
    Cancelled,
    Done,
    Failed,
}

impl PushState {
    /// The word the status route answers (`receiving` reads as `accepted` to the computer).
    pub fn word(self) -> &'static str {
        match self {
            PushState::Asking => "asking",
            PushState::Accepted | PushState::Receiving => "accepted",
            PushState::Declined => "declined",
            PushState::Expired => "expired",
            PushState::Cancelled => "cancelled",
            PushState::Done => "done",
            PushState::Failed => "failed",
        }
    }
    fn under_way(self) -> bool {
        matches!(self, PushState::Asking | PushState::Accepted | PushState::Receiving)
    }
}

/// The PDF a paired computer offers, while the Kindle asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushQuestion {
    /// one number per question, so the screen knows a new question from the one it shows
    pub serial: u32,
    /// the PDF's name, cleaned (upload::upload_name)
    pub name: String,
    pub size: u64,
    pub peer: PeerId,
    /// the computer's name from the peer list
    pub peer_name: String,
    /// until the question expires (120 s)
    pub left_ms: u32,
    /// false for about 1 s after the question appears
    pub ready: bool,
}

/// A computer asks to watch this screen (section 9.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveQuestion {
    pub serial: u32,
    pub peer: PeerId,
    /// the computer's name from the peer list
    pub peer_name: String,
    /// until it goes (30 s from when it was first shown)
    pub left_ms: u32,
    /// false for about 1 s after it appears
    pub ready: bool,
}

/// What the UI should say once (a toast). Never the number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkNotice {
    /// a pushed PDF went into import/
    PushKept { name: String },
    /// an accepted PDF did not arrive whole; nothing kept
    PushFailed,
}

/// What a child that forked without exec keeps of the link's secrets.
pub enum Keep<'a> {
    /// nothing (background jobs, Live view viewers)
    Nothing,
    /// this one render's sealer (the render child holds it apart from every table this wipes)
    Sealer(&'a LinkSealer),
}

/// What the app does with Live view for the link, every tick (live_tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveAsk {
    Nothing,
    /// start Live view's streams (no Share screen)
    Start,
    /// stop them (the computer let go, its token went, or no link viewer for 8 s); Share's own viewers keep it on
    Stop,
}

/// Where a computer's live/start stands (linkhttp's route).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveStep {
    Asking,
    /// allowed; the streams are starting
    Starting,
    /// allowed and the streams are on: the route issues the token now (live_token_issued)
    Allowed,
    Declined,
    Expired,
    /// the Kindle asks about another computer, or this one was told no 3 times within 10 minutes
    Busy,
}

struct Push {
    id: [u8; 16],
    tag: SessionTag,
    peer: PeerId,
    peer_name: String,
    name: String,
    size: u64,
    state: PushState,
    /// when it was offered, and when it was accepted
    offered: u32,
    accepted: u32,
    /// when its question first came up (its buttons are ready READY_MS after)
    shown: Option<u32>,
    serial: u32,
}

struct LiveQ {
    tag: SessionTag,
    peer: PeerId,
    peer_name: String,
    serial: u32,
    shown: Option<u32>,
    answer: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveMode {
    /// the link has nothing running
    Off,
    /// allowed: the streams are to start
    Wanted,
    /// the link started the streams; it stops them
    Running,
}

struct Link {
    st: LinkState,
    /// the keys and peers were read (or found missing); available: this build has Grimoire's own folder
    loaded: bool,
    available: bool,
    enabled: bool,
    asleep: bool,
    push: Option<Push>,
    push_ended: Option<u32>,
    declines: Vec<(PeerId, u32)>,
    refusing: Vec<(PeerId, u32)>,
    /// the same for asks to watch: Don't allow's, and the computers refused for it
    live_declines: Vec<(PeerId, u32)>,
    live_refusing: Vec<(PeerId, u32)>,
    live_q: Option<LiveQ>,
    /// a live/start this session made ended this way (taken once by its next start)
    live_end: Option<(SessionTag, LiveStep)>,
    live_mode: LiveMode,
    live_seen: u32,
    /// the computer watching through the link (its token was issued): its session does not idle out meanwhile, and
    /// httpd's token is good only while it is this one
    watcher: Option<(PeerId, SessionTag)>,
    notices: Vec<LinkNotice>,
    /// pairings of 2.4 were dropped at this start (the row's one-time note)
    dropped_old: bool,
    /// the last time a call brought (ms): what an end with no time of its own is dated by
    now: u32,
}

/// The link's one state. A process-wide lock in the app (a forked child's wipe reaches it from whatever thread forked);
/// in the unit tests each test thread has its own, so tests that run at once do not share a link.
#[cfg(not(test))]
static LINK: Mutex<Option<Link>> = Mutex::new(None);
#[cfg(test)]
thread_local! {
    static LINK_T: &'static Mutex<Option<Link>> = Box::leak(Box::new(Mutex::new(None)));
}

#[cfg(not(test))]
fn link_cell() -> &'static Mutex<Option<Link>> {
    &LINK
}
#[cfg(test)]
fn link_cell() -> &'static Mutex<Option<Link>> {
    LINK_T.with(|m| *m)
}
static SERIAL: AtomicU32 = AtomicU32::new(0);
/// When the app last tried to take the server for the link (ms), so a busy port is retried every few seconds.
static SERVER_TRY_MS: AtomicU32 = AtomicU32::new(0);

fn next_serial() -> u32 {
    SERIAL.fetch_add(1, SeqCst).wrapping_add(1)
}

fn since(now: u32, t: u32) -> u32 {
    now.wrapping_sub(t)
}

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn new_state() -> LinkState {
    // (a failing write is said once, until one succeeds: linkstate tries again with backoff)
    let mut said = false;
    let mut st = LinkState::new(
        Box::new(crate::util::random_fill),
        Box::new(move |text: &[u8]| {
            let ok = match crate::userfonts::own_state_folder("link", true) {
                Some(Ok(dir)) => crate::userfonts::own_file_write(&dir, PEERS_FILE, text),
                Some(Err(why)) => {
                    if !said {
                        qlog!("link: the peers cannot be kept: Grimoire's own folder %s", why);
                    }
                    false
                }
                None => false,
            };
            if !ok && !said {
                qlog!("link: the peers file could not be written; it is tried again");
            }
            said = !ok;
            ok
        }),
    );
    st.set_name(sys_device_name());
    st
}

fn with<R>(f: impl FnOnce(&mut Link) -> R) -> R {
    let mut guard = link_cell().lock().unwrap_or_else(|e| e.into_inner());
    let l = guard.get_or_insert_with(|| Link {
        st: new_state(),
        loaded: false,
        available: false,
        enabled: false,
        asleep: false,
        push: None,
        push_ended: None,
        declines: Vec::new(),
        refusing: Vec::new(),
        live_declines: Vec::new(),
        live_refusing: Vec::new(),
        live_q: None,
        live_end: None,
        live_mode: LiveMode::Off,
        live_seen: 0,
        watcher: None,
        notices: Vec::new(),
        dropped_old: false,
        now: 0,
    });
    if !l.loaded {
        l.loaded = true;
        load(l);
    }
    let r = f(l);
    settle(l);
    r
}

/// Reads the peers once: core dumps off first, the 2.4 link's files deleted (section 6.6), then the file read
/// whole or not at all. Only a missing file is no peers: one that is not Grimoire's own (owner, mode, a link), too
/// long, or does not read is not used, and nothing pairs until Forget all.
fn load(l: &mut Link) {
    cores_off();
    // (the folder pre-2.4 builds kept on the storage goes whatever this build's own folder is)
    l.dropped_old = drop_old_storage();
    let Some(dir) = crate::userfonts::own_state_folder("link", true) else {
        l.available = false;
        return;
    };
    l.available = true;
    let Ok(dir) = dir else {
        l.st.storage_refused();
        return;
    };
    l.dropped_old |= drop_old(&dir);
    match crate::userfonts::own_file_read(&dir, PEERS_FILE, crate::linkstate::PEERS_FILE_MAX) {
        Ok(None) => l.st.load(None),
        Ok(Some(mut text)) => {
            l.st.load(Some(&text));
            crate::linkwire::wipe(&mut text);
        }
        Err(()) => l.st.storage_refused(),
    }
    if l.dropped_old {
        qlog!("link: the 2.4 link's keys were deleted; computers paired before pair again");
    }
    if !l.st.storage_ok() {
        qlog!("link: the peers file is not Grimoire's own or does not read; nothing pairs until Forget all");
    }
}

/// The 2.4 link's key file (and its temporary file) in this folder is overwritten with zeros and deleted: its
/// pairings are not carried over, and the computers pair again. True when there was one.
fn drop_old(dir: &std::os::fd::OwnedFd) -> bool {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let mut dropped = false;
    for name in OLD_FILES {
        let Ok(c) = std::ffi::CString::new(name) else { continue };
        // SAFETY: fstatat on the folder's descriptor with a NUL-terminated name, writing into the local st.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatat(dir.as_raw_fd(), c.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            continue;
        }
        if st.st_mode & libc::S_IFMT == libc::S_IFREG {
            // SAFETY: openat on the folder's descriptor with a NUL-terminated name; the descriptor is owned below.
            let fd = unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
            if fd >= 0 {
                // SAFETY: fd was just opened here and nothing else owns it.
                let mut f = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd) };
                let _ = f.write_all(&vec![0u8; (st.st_size as usize).min(64 * 1024)]).and_then(|()| f.sync_all());
            }
        }
        // SAFETY: unlinkat on the folder's descriptor with a NUL-terminated name.
        dropped |= unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0) } == 0;
    }
    dropped
}

/// The folder `<data root>/.link` that builds before 2.4 kept on the storage: its files overwritten with zeros, then
/// it and they deleted. True when there was one of its files.
fn drop_old_storage() -> bool {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut dropped = false;
    let old = format!("{}/.link", crate::store::store_root());
    if let Ok(meta) = std::fs::symlink_metadata(&old) {
        if meta.is_dir() {
            for name in OLD_FILES {
                let path = format!("{old}/{name}");
                if let Ok(m) = std::fs::symlink_metadata(&path) {
                    if m.is_file() {
                        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(&path) {
                            let _ = f.write_all(&vec![0u8; (m.len() as usize).min(64 * 1024)]).and_then(|()| f.sync_all());
                        }
                    }
                    dropped |= std::fs::remove_file(&path).is_ok();
                }
            }
            let _ = std::fs::remove_dir(&old);
        }
    }
    dropped
}

/// Core dumps off for this process once it holds the link's keys (the soft limit): a crash must not write a key
/// into a file.
fn cores_off() {
    let mut was = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit writes one rlimit into was, which we own; setrlimit reads one from r.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_CORE, &mut was) == 0 && was.rlim_cur != 0 {
            let r = libc::rlimit { rlim_cur: 0, rlim_max: was.rlim_max };
            libc::setrlimit(libc::RLIMIT_CORE, &r);
        }
    }
}

/// After every change: what ended sessions and forgotten peers started ends with them (the PDF they offered or send,
/// the Live view question and the watcher). httpd closes their connections, renders, viewers and upload on its next
/// poll, as session_alive says.
fn settle(l: &mut Link) {
    let ended = l.st.take_ended();
    let forgotten = l.st.take_forgotten();
    if ended.is_empty() && forgotten.is_empty() {
        return;
    }
    let gone = |tag: &SessionTag, peer: &PeerId| ended.contains(tag) || forgotten.contains(peer);
    let now = l.now;
    if let Some(p) = l.push.as_mut() {
        if gone(&p.tag, &p.peer) {
            if p.state.under_way() {
                p.state = PushState::Cancelled;
                l.push_ended = Some(now);
                qlog!("link: a PDF offer ended with its session");
            }
            l.push = None;
        }
    }
    if l.live_q.as_ref().is_some_and(|q| gone(&q.tag, &q.peer)) {
        l.live_q = None;
    }
    if l.watcher.is_some_and(|(p, t)| gone(&t, &p)) {
        l.watcher = None;
    }
    for v in [&mut l.declines, &mut l.refusing, &mut l.live_declines, &mut l.live_refusing] {
        v.retain(|(p, _)| !forgotten.contains(p));
    }
}

// ---- 14.1: for the UI ----

/// Whether this build can keep link keys: it has Grimoire's private state folder. When false the Settings row is
/// hidden and the calls below refuse or answer empty.
pub fn link_available() -> bool {
    with(|l| l.available)
}

/// The Settings row. Off ends every session and half-open session, closes the pairing card (Failed(Off)), any PDF or
/// Live view question, and stops discovery; the keys stay until Forget or Forget all.
pub fn link_set_enabled(on: bool) {
    let was = with(|l| {
        let was = l.enabled;
        l.enabled = on && l.available;
        if !l.enabled {
            l.st.card_interrupted(PairFailure::Off);
            end_everything(l);
        }
        was
    });
    if was && !on {
        crate::linkfind::pairing_window(false);
    }
}

pub fn link_enabled() -> bool {
    with(|l| l.enabled && l.available)
}

/// Every session and question ends, the keys stay (the row off, sleep).
fn end_everything(l: &mut Link) {
    l.st.end_all_sessions();
    if let Some(p) = l.push.as_mut() {
        if p.state.under_way() {
            p.state = PushState::Cancelled;
            l.push_ended = Some(l.now);
        }
    }
    l.push = None;
    l.live_q = None;
    l.live_end = None;
    l.watcher = None;
}

/// The pairing card opened: the attempt's ephemeral key and random are made, Live view streams nothing of the
/// screen, and the card is announced on the network. It ends by itself 120 s after opening.
pub fn pair_card_open(now_ms: u32) -> Result<(), PairRefusal> {
    let r = with(|l| {
        l.now = now_ms;
        if !l.available {
            return Err(PairRefusal::Unavailable);
        }
        if !l.enabled {
            return Err(PairRefusal::Off);
        }
        l.st.card_open(now_ms)
    });
    if r.is_ok() {
        live_set_state(LIVE_PAIRING); // (before the number can be drawn: it is never streamed)
        crate::linkfind::pairing_window(true);
        qlog!("link: the pairing card is open");
    }
    r
}

/// The card's state; called on every frame the card is up. It also ends the attempt on time.
pub fn pair_card(now_ms: u32) -> PairCard {
    with(|l| {
        l.now = now_ms;
        l.st.card(now_ms)
    })
}

/// Confirm on the Kindle. Taken only in Comparing with confirm_ready; false otherwise.
pub fn pair_confirm(now_ms: u32) -> bool {
    let ok = with(|l| {
        l.now = now_ms;
        l.st.card_confirm(now_ms, now_s())
    });
    if ok {
        qlog!("link: Confirm on the pairing card");
    }
    ok
}

/// Cancel: the attempt ends as Cancelled.
pub fn pair_cancel() {
    with(|l| l.st.card_cancel());
}

/// The card is closed: an attempt under way ends as Cancelled, Live view streams the screen again, and the card is
/// no longer announced. A stored pairing keeps its 30 s of after-pairing answers.
pub fn pair_card_close() {
    let (was, asleep) = with(|l| {
        let was = l.st.card_is_open();
        l.st.card_close();
        (was, l.asleep)
    });
    if was {
        crate::linkfind::pairing_window(false);
        if !asleep {
            live_set_state(LIVE_AWAKE);
        }
        qlog!("link: the pairing card is closed");
    }
}

/// Whether the pairing card is open.
pub fn pair_card_is_open() -> bool {
    with(|l| l.st.card_is_open())
}

/// The paired computers, oldest pairing first.
pub fn peers() -> Vec<PeerInfo> {
    with(|l| if l.available { l.st.peers() } else { Vec::new() })
}

/// Forget one: its entry and key go, and everything of section 6.4 ends now. None when no such peer; Some(false)
/// when the peers file could not be written yet (the computer is forgotten all the same, and the file is written
/// again until it takes the change).
pub fn forget(id: PeerId) -> Option<bool> {
    let r = with(|l| l.st.forget(&id, l.now));
    match r {
        Some(true) => qlog!("link: a paired computer was forgotten"),
        Some(false) => qlog!("link: a paired computer was forgotten; the peers file is written again until it takes it"),
        None => {}
    }
    r
}

/// Forget every computer: the number forgotten, and whether the peers file took it (as for Forget when not).
pub fn forget_all() -> (usize, bool) {
    let (n, saved) = with(|l| l.st.forget_all(l.now));
    qlog!("link: %d paired computer(s) forgotten%s", n as i32, if saved { "" } else { "; the peers file is written again until it takes it" });
    (n, saved)
}

/// Whether any session is live: the small link mark of section 6.3.
pub fn link_active() -> bool {
    with(|l| l.st.any_session())
}

/// Whether the row should show its one-time note that computers paired before this version pair again.
pub fn old_pairings_dropped() -> bool {
    with(|l| l.dropped_old)
}

/// The one-time note was seen (the row or Pair a computer was used): it is not shown again.
pub fn old_pairings_noted() {
    with(|l| l.dropped_old = false);
}

/// The question about a PDF to show now, if any. The first call that returns it starts its 1 s.
pub fn push_question(now_ms: u32) -> Option<PushQuestion> {
    with(|l| {
        l.now = now_ms;
        push_expire(l, now_ms);
        let p = l.push.as_mut().filter(|p| p.state == PushState::Asking)?;
        let shown = *p.shown.get_or_insert(now_ms);
        Some(PushQuestion {
            serial: p.serial,
            name: p.name.clone(),
            size: p.size,
            peer: p.peer,
            peer_name: p.peer_name.clone(),
            left_ms: PUSH_ASK_MS.saturating_sub(since(now_ms, p.offered)),
            ready: since(now_ms, shown) >= READY_MS,
        })
    })
}

/// The pairing card's number reached the panel at `at_ms`: Confirm takes input 1 s from then (section 5).
pub fn pair_number_seen(at_ms: u32) {
    with(|l| l.st.card_number_seen(at_ms));
}

/// The question `serial` (a PDF's or a watch's) reached the panel at `at_ms` (the time app_asked_seen counts from):
/// its 1 s, and a watch question's 30 s, count from then rather than from the first call that returned it.
pub fn question_seen(serial: u32, at_ms: u32) {
    with(|l| {
        if let Some(p) = l.push.as_mut().filter(|p| p.serial == serial && p.state == PushState::Asking) {
            p.shown = Some(at_ms);
        }
        if let Some(q) = l.live_q.as_mut().filter(|q| q.serial == serial && q.answer.is_none()) {
            q.shown = Some(at_ms);
        }
    });
}

/// Import (true) or Decline (false) for that question. False when the question is no longer the current one or
/// not yet ready.
pub fn push_answer(serial: u32, accept: bool, now_ms: u32) -> bool {
    let took = with(|l| {
        l.now = now_ms;
        push_expire(l, now_ms);
        let Some(p) = l.push.as_mut().filter(|p| p.state == PushState::Asking && p.serial == serial) else { return false };
        if p.shown.is_none_or(|t| since(now_ms, t) < READY_MS) {
            return false;
        }
        if accept {
            p.state = PushState::Accepted;
            p.accepted = now_ms;
        } else {
            p.state = PushState::Declined;
            let peer = p.peer;
            l.push_ended = Some(now_ms);
            declined(&mut l.declines, &mut l.refusing, peer, now_ms);
        }
        true
    });
    if took {
        qlog!("link: a PDF offer was answered on the Kindle (%s)", if accept { "Import" } else { "Decline" });
        #[cfg(feature = "sim")]
        sim_answered(if accept { "pdf yes" } else { "pdf no" });
    }
    took
}

/// A no to `peer` at `now` (Decline, or Don't allow): after DECLINES_MAX of them within DECLINE_WINDOW_MS, `peer` is
/// refused from now, for DECLINE_BUSY_MS.
fn declined(declines: &mut Vec<(PeerId, u32)>, refusing: &mut Vec<(PeerId, u32)>, peer: PeerId, now: u32) {
    declines.retain(|(_, t)| since(now, *t) < DECLINE_WINDOW_MS);
    declines.push((peer, now));
    if declines.iter().filter(|(p, _)| *p == peer).count() >= DECLINES_MAX {
        refusing.retain(|(p, _)| *p != peer);
        refusing.push((peer, now));
        declines.retain(|(p, _)| *p != peer);
    }
}

/// A PDF question with no answer in 120 s, or an accepted one whose body did not start in 30 s, ends.
fn push_expire(l: &mut Link, now: u32) {
    let Some(p) = l.push.as_mut() else { return };
    let late = match p.state {
        PushState::Asking => since(now, p.offered) >= PUSH_ASK_MS,
        PushState::Accepted => since(now, p.accepted) >= PUSH_BODY_START_MS,
        _ => false,
    };
    if late {
        p.state = if p.state == PushState::Asking { PushState::Expired } else { PushState::Failed };
        l.push_ended = Some(now);
    }
}

/// The question before a computer watches, if any. The first call that returns it starts its 30 s.
pub fn live_question(now_ms: u32) -> Option<LiveQuestion> {
    with(|l| {
        l.now = now_ms;
        live_expire(l, now_ms);
        let q = l.live_q.as_mut().filter(|q| q.answer.is_none())?;
        let shown = *q.shown.get_or_insert(now_ms);
        Some(LiveQuestion {
            serial: q.serial,
            peer: q.peer,
            peer_name: q.peer_name.clone(),
            left_ms: LIVE_QUESTION_MS.saturating_sub(since(now_ms, shown)),
            ready: since(now_ms, shown) >= READY_MS,
        })
    })
}

/// Allow (true) or Don't allow (false). False when not the current question or not yet ready.
pub fn live_answer(serial: u32, allow: bool, now_ms: u32) -> bool {
    let took = with(|l| {
        l.now = now_ms;
        live_expire(l, now_ms);
        let Some(q) = l.live_q.as_mut().filter(|q| q.serial == serial && q.answer.is_none()) else { return false };
        if q.shown.is_none_or(|t| since(now_ms, t) < READY_MS) {
            return false;
        }
        q.answer = Some(allow);
        if !allow {
            let peer = q.peer;
            declined(&mut l.live_declines, &mut l.live_refusing, peer, now_ms);
        }
        true
    });
    if took {
        qlog!("link: watching was answered on the Kindle (%s)", if allow { "Allow" } else { "Don't allow" });
        #[cfg(feature = "sim")]
        sim_answered(if allow { "live yes" } else { "live no" });
    }
    took
}

fn live_expire(l: &mut Link, now: u32) {
    if l.live_q.as_ref().is_some_and(|q| q.answer.is_none() && q.shown.is_some_and(|t| since(now, t) >= LIVE_QUESTION_MS)) {
        let q = l.live_q.take().expect("checked");
        l.live_end = Some((q.tag, LiveStep::Expired));
    }
}

/// The link's token went (httpd: not used in time, or its session ended): nobody watches through the link now, and
/// Live view stops on the next tick unless Share's own viewers watch (live_tick).
pub(crate) fn watch_ended() {
    with(|l| {
        l.watcher = None;
        if l.live_mode == LiveMode::Wanted {
            l.live_mode = LiveMode::Off;
        }
    });
}

/// Stop on Share's Live view card (share.rs), which turns Live view off at once, viewers and all: a computer watching
/// through the link is no longer counted as watching, the link does not start the streams again, and a yes the
/// computer has not spent yet goes too. That computer's next live/start answers declined, once (rather than asking
/// again at once), and the one after asks the Kindle's user again. A question not answered yet stays.
/// httpd_link_live_end takes the token and the link's viewers.
pub fn live_stop_on_kindle() {
    with(|l| {
        let unspent = l.live_q.take_if(|q| q.answer == Some(true)).map(|q| q.tag);
        // (the computer still repeating its start is the one with the yes; else the one that watched)
        if let Some(tag) = unspent.or(l.watcher.map(|(_, t)| t)) {
            l.live_end = Some((tag, LiveStep::Declined));
        }
        l.watcher = None;
        l.live_mode = LiveMode::Off;
    });
}

pub fn take_notice() -> Option<LinkNotice> {
    with(|l| (!l.notices.is_empty()).then(|| l.notices.remove(0)))
}

/// The name the link gives the Kindle (section 3's rules hold: link::set_device_name cleans it).
pub fn set_device_name(name: &str) {
    with(|l| l.st.set_name(name));
}

/// The name the link announces now.
pub fn device_name_now() -> String {
    with(|l| crate::linkwire::clean_name(&l.st_name(), "Kindle"))
}

impl Link {
    fn st_name(&self) -> String {
        self.st.name().to_string()
    }
}

/// True at most once every 5 s: when the app may try to start the link's server again.
pub fn server_due(now: u32) -> bool {
    let last = SERVER_TRY_MS.load(SeqCst);
    if now.wrapping_sub(last) < 5000 && last != 0 {
        return false;
    }
    SERVER_TRY_MS.store(now, SeqCst);
    true
}

// ---- 14.2: for the server ----

/// The first act of every child that forks without exec: every key, half-open session, card secret and sealer the
/// link's tables hold is zeroed in the child's copy of memory (a render child's own sealer is held apart, on its
/// stack, by httpd's serve_in_child). Never loads anything.
pub fn wipe_in_child(keep: Keep) {
    // (a render child's sealer is its own, out of every table: Keep says so, and nothing here touches it)
    let _ = keep;
    scrub_stack();
    {
        let mut guard = match link_cell().try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            // (another thread held the state as this process forked: no wipe can be sure, so the child goes now)
            // SAFETY: _exit in the forked child, which owns nothing that needs flushing.
            Err(std::sync::TryLockError::WouldBlock) => unsafe { libc::_exit(127) },
        };
        if let Some(l) = guard.as_mut() {
            l.st.wipe();
            l.push = None;
            l.live_q = None;
            l.watcher = None;
            l.loaded = true;
        }
    }
    crate::httpd::link_wipe_in_child();
}

/// The dead stack below the child's first frames, zeroed: copies of secrets the parent's deeper calls left there (a
/// key X25519 took by value, a hash's state) are not inherited by a child that forks without exec (section 6.5).
#[inline(never)]
fn scrub_stack() {
    let mut pad = [0u8; 64 * 1024];
    crate::linkwire::wipe(&mut pad);
    std::hint::black_box(&pad);
}

/// Whether the session behind a tag is still live. httpd checks it on every poll for every connection, held answer,
/// upload, render and viewer it keeps for a session, and closes or stops those whose session ended.
pub fn session_alive(tag: SessionTag) -> bool {
    with(|l| l.st.session_alive(tag))
}

/// The live session of a peer.
#[cfg(test)]
pub(crate) fn session_of(peer: &PeerId) -> Option<SessionTag> {
    with(|l| l.st.peer_session(peer))
}

/// The peer a live session belongs to.
pub fn session_peer(tag: SessionTag) -> Option<PeerId> {
    with(|l| l.st.session_peer(tag))
}

/// The Kindle goes to sleep: every session and half-open session ends, the pairing card closes (Failed(Asleep)), a
/// PDF or Live view question or transfer ends, the link's Live view token goes, and the UDP socket is no longer
/// wanted.
pub fn link_on_sleep() {
    with(|l| {
        l.asleep = true;
        l.st.card_interrupted(PairFailure::Asleep);
        end_everything(l);
    });
    crate::linkfind::pairing_window(false);
}

/// The Kindle woke.
pub fn link_on_wake() {
    with(|l| l.asleep = false);
}

/// Whether the UDP socket on 47823 should be open: the row on, the Kindle awake, the build able.
pub(crate) fn udp_wanted() -> bool {
    with(|l| l.enabled && l.available && !l.asleep)
}

/// The card announcement (section 4.1), Some only while the card is open.
pub(crate) fn announcement(port: u16) -> Option<Vec<u8>> {
    with(|l| l.st.card_announcing().then(|| crate::linkwire::announcement(l.st.name(), port)))
}

/// The answer to a find probe from a paired computer (section 4.2), past linkfind's budgets: None for a probe that
/// does not parse, a random seen, or no peer's tag.
pub(crate) fn find_answer(datagram: &[u8], port: u16) -> Option<Vec<u8>> {
    let (r, t) = crate::linkwire::find_parse(datagram)?;
    let a = with(|l| if l.enabled && !l.asleep { l.st.find(&r, &t, port) } else { None })?;
    Some(crate::linkwire::here_datagram(port, &a))
}

/// A plain route of sections 5 and 7 (the gate passed): its JSON answer, or a plain error.
pub(crate) fn plain_route(route: &str, body: &[u8], now: u32) -> Result<String, PlainError> {
    with(|l| {
        l.now = now;
        if !l.enabled || l.asleep {
            return Err(crate::linkstate::OFF);
        }
        let r = match route {
            "/link/v2/pair/begin" => l.st.pair_begin(body, now),
            "/link/v2/pair/reveal" => l.st.pair_reveal(body, now),
            "/link/v2/pair/confirm" => l.st.pair_confirm(body, now, now_s()),
            "/link/v2/pair/status" => l.st.pair_status(body, now),
            "/link/v2/pair/cancel" => l.st.pair_cancel(body, now),
            "/link/v2/session/start" => l.st.session_start(body, now),
            "/link/v2/session/confirm" => l.st.session_confirm(body, now, now_s()),
            _ => Err(crate::linkstate::NOT_FOUND),
        };
        if route == "/link/v2/session/confirm" && r.is_ok() {
            qlog!("link: a session started");
        }
        r
    })
}

/// Opens a sealed request (section 8) for linkhttp: Some once its first record opened and its counter is marked.
pub(crate) fn open_request(sid: &[u8; 16], n: u32, route: &str, body: &[u8], stream: bool, reserve: u64, now: u32) -> Result<crate::linkstate::Accepted, PlainError> {
    with(|l| {
        l.now = now;
        if !l.enabled || l.asleep {
            return Err(crate::linkstate::OFF);
        }
        l.st.open_request(sid, n, route, body, stream, reserve, now)
    })
}

/// A session reached its counter's or bytes' end with its last request: it ends once that answer is out.
pub(crate) fn session_spent(tag: SessionTag) -> bool {
    with(|l| l.st.session_spent(tag))
}

/// More of a session's sealing budget, taken once a request authenticated (the listing's); false when the session
/// had not that much left (it then ends).
pub(crate) fn session_reserve(tag: SessionTag, bytes: u64) -> bool {
    with(|l| l.st.session_reserve(tag, bytes))
}

/// Budget a sealer took and did not seal, given back (a render's).
pub(crate) fn session_refund(tag: SessionTag, bytes: u64) {
    with(|l| l.st.session_refund(tag, bytes));
}

/// Request bytes opened beyond the first record (a PDF body's).
pub(crate) fn session_opened(tag: SessionTag, bytes: u64) -> bool {
    with(|l| l.st.session_opened(tag, bytes))
}

/// Something the session holds counts as use now.
pub(crate) fn session_used(tag: SessionTag, now: u32) {
    with(|l| l.st.session_used(tag, now));
}

/// The session ends now (session/end and unpair after their answer, a spent session).
pub(crate) fn session_end(tag: SessionTag) {
    with(|l| l.st.end_session(tag));
}

/// The sessions' own ends, the card's and the questions' timers: httpd's poll, with what it holds for a session.
pub(crate) fn tick(now: u32, busy: &[SessionTag]) {
    with(|l| {
        l.now = now;
        let watching = l.watcher.map(|(_, t)| t);
        l.st.tick(now);
        l.st.sessions_tick(now, &|t| busy.contains(&t) || watching == Some(t));
        push_expire(l, now);
        live_expire(l, now);
        l.refusing.retain(|(_, t)| since(now, *t) < DECLINE_BUSY_MS);
        l.live_refusing.retain(|(_, t)| since(now, *t) < DECLINE_BUSY_MS);
    });
}

/// Unpair from the computer: Forget for that peer (section 9.8: the Kindle forgets, then answers).
pub(crate) fn unpair(peer: PeerId) {
    if forget(peer).is_some() {
        qlog!("link: a computer unpaired itself");
    }
}

/// A PDF offer (section 9.6) from session `tag`: the transfer's id, or a sealed error code. `share_busy` and
/// `quiet` are httpd's (Share's upload under way; a send ended less than 5 s ago), `room` whether the storage keeps
/// its floor with the PDF in.
pub(crate) fn push_offer(tag: SessionTag, peer: PeerId, name: String, size: u64, share_busy: bool, quiet: bool, room: bool, now: u32) -> Result<[u8; 16], &'static str> {
    with(|l| {
        l.now = now;
        push_expire(l, now);
        if l.push.as_ref().is_some_and(|p| p.state.under_way()) || share_busy || l.refusing.iter().any(|(p, _)| *p == peer) {
            return Err("busy");
        }
        if quiet || l.push_ended.is_some_and(|t| since(now, t) < PUSH_QUIET_MS) {
            return Err("wait");
        }
        if !(PUSH_MIN..=crate::upload::UPLOAD_MAX).contains(&size) {
            return Err(if size > crate::upload::UPLOAD_MAX { "too-large" } else { "bad-request" });
        }
        if !room {
            return Err("no-room");
        }
        let id: [u8; 16] = crate::linkwire::random().ok_or("internal")?;
        let peer_name = l.st.peer_name(&peer).unwrap_or_default();
        l.push = Some(Push { id, tag, peer, peer_name, name, size, state: PushState::Asking, offered: now, accepted: 0, shown: None, serial: next_serial() });
        qlog!("link: a paired computer offers a PDF of %u KB", (size >> 10) as u32);
        Ok(id)
    })
}

/// The transfer this session made, by its id.
fn push_of(l: &mut Link, tag: SessionTag, id: &[u8; 16]) -> Option<usize> {
    l.push.as_ref().filter(|p| p.tag == tag && crate::linkwire::same(&p.id, id)).map(|_| 0)
}

/// push/status: the transfer's state word, or `not-found`.
pub(crate) fn push_status(tag: SessionTag, id: &[u8; 16], now: u32) -> Result<&'static str, &'static str> {
    with(|l| {
        l.now = now;
        push_expire(l, now);
        push_of(l, tag, id).ok_or("not-found")?;
        Ok(l.push.as_ref().expect("found").state.word())
    })
}

/// push/body: an accepted transfer of this session starts receiving: its size and the name to keep it under.
pub(crate) fn push_body_start(tag: SessionTag, id: &[u8; 16], now: u32) -> Result<(u64, String), &'static str> {
    with(|l| {
        l.now = now;
        push_expire(l, now);
        push_of(l, tag, id).ok_or("not-found")?;
        let p = l.push.as_mut().expect("found");
        match p.state {
            PushState::Accepted => {
                p.state = PushState::Receiving;
                Ok((p.size, p.name.clone()))
            }
            PushState::Asking => Err("bad-request"),
            s if s.under_way() => Err("busy"),
            PushState::Declined => Err("declined"),
            PushState::Expired => Err("expired"),
            PushState::Cancelled => Err("cancelled"),
            _ => Err("failed"),
        }
    })
}

/// push/cancel: takes the question down or ends the transfer before or during its body.
pub(crate) fn push_cancel(tag: SessionTag, id: &[u8; 16], now: u32) -> Result<(), &'static str> {
    with(|l| {
        l.now = now;
        push_of(l, tag, id).ok_or("not-found")?;
        let p = l.push.as_mut().expect("found");
        if p.state.under_way() {
            p.state = PushState::Cancelled;
            l.push_ended = Some(now);
        }
        Ok(())
    })
}

/// The body of a transfer is receiving for this session (httpd ends the upload when it no longer is).
pub(crate) fn push_receiving(tag: SessionTag) -> bool {
    with(|l| l.push.as_ref().is_some_and(|p| p.tag == tag && p.state == PushState::Receiving))
}

/// A transfer's body ended: Ok with the name kept, or Err.
pub(crate) fn push_finished(tag: SessionTag, kept: Result<String, &'static str>, now: u32) {
    with(|l| {
        l.now = now;
        let Some(p) = l.push.as_mut().filter(|p| p.tag == tag && p.state == PushState::Receiving) else { return };
        match kept {
            Ok(name) => {
                p.state = PushState::Done;
                l.notices.push(LinkNotice::PushKept { name });
            }
            Err(_) => {
                p.state = PushState::Failed;
                l.notices.push(LinkNotice::PushFailed);
            }
        }
        l.push_ended = Some(now);
    });
}

/// A question is up, or an accepted transfer waits for or receives its body: Share's upload is refused then.
pub fn push_pending() -> bool {
    with(|l| l.push.as_ref().is_some_and(|p| p.state.under_way()))
}

/// A paired computer's PDF ended (any way) less than `ms` ago: Share's next upload waits as after its own.
pub fn push_ended_within(now: u32, ms: u32) -> bool {
    with(|l| l.push_ended.is_some_and(|t| since(now, t) < ms))
}

/// live/start (section 9.7) from session `tag`.
pub(crate) fn live_start(tag: SessionTag, peer: PeerId, now: u32) -> LiveStep {
    with(|l| {
        l.now = now;
        live_expire(l, now);
        if let Some((t, end)) = l.live_end {
            if t == tag {
                l.live_end = None;
                return end;
            }
        }
        match l.live_q.as_mut() {
            Some(q) if q.tag != tag => {
                if q.answer.is_none() {
                    return LiveStep::Busy;
                }
                // (another session's answered question that was never collected goes)
                l.live_q = None;
            }
            Some(q) => {
                return match q.answer {
                    None => LiveStep::Asking,
                    Some(false) => {
                        l.live_q = None;
                        LiveStep::Declined
                    }
                    Some(true) if crate::live::live_on() => LiveStep::Allowed,
                    Some(true) => {
                        if l.live_mode == LiveMode::Off {
                            l.live_mode = LiveMode::Wanted;
                        }
                        LiveStep::Starting
                    }
                };
            }
            None => {}
        }
        // (a computer told no 3 times within 10 minutes is not asked about for 10 minutes)
        if l.live_refusing.iter().any(|(p, t)| *p == peer && since(now, *t) < DECLINE_BUSY_MS) {
            return LiveStep::Busy;
        }
        let peer_name = l.st.peer_name(&peer).unwrap_or_default();
        l.live_q = Some(LiveQ { tag, peer, peer_name, serial: next_serial(), shown: None, answer: None });
        qlog!("link: a paired computer asks to watch");
        LiveStep::Asking
    })
}

/// The token went out to session `tag`'s computer: its yes is spent, and it is the one watching (another computer's
/// Live view ends: httpd's token is replaced).
pub(crate) fn live_token_issued(tag: SessionTag, peer: PeerId, now: u32) {
    with(|l| {
        l.now = now;
        l.live_q = None;
        l.watcher = Some((peer, tag));
        l.live_seen = now;
        if l.live_mode == LiveMode::Wanted {
            l.live_mode = LiveMode::Running;
        }
    });
}

/// live/stop: this session's question goes, and its watching ends.
pub(crate) fn live_stop(tag: SessionTag) {
    with(|l| {
        if l.live_q.as_ref().is_some_and(|q| q.tag == tag) {
            l.live_q = None;
        }
        if l.watcher.is_some_and(|(_, t)| t == tag) {
            l.watcher = None;
        }
    });
}

/// The computer watching and its session, for httpd's token.
pub(crate) fn watcher_tag() -> Option<(PeerId, SessionTag)> {
    with(|l| l.watcher)
}

/// Every tick while the row is on: what the app does with Live view for the link. The row and sleep come first,
/// and only link viewers count for the link's own stop.
pub fn live_tick(live_on: bool, link_viewers: i32, now_ms: u32) -> LiveAsk {
    with(|l| {
        l.now = now_ms;
        let active = l.enabled && !l.asleep;
        match l.live_mode {
            LiveMode::Off => {
                // (no Live view runs at all, Share's included: nobody watches)
                if !live_on {
                    l.watcher = None;
                }
                LiveAsk::Nothing
            }
            LiveMode::Wanted if !active => {
                l.live_mode = LiveMode::Off;
                LiveAsk::Nothing
            }
            LiveMode::Wanted if live_on => {
                // (Share's Live view has them on: the link watches them and never stops them)
                l.live_mode = LiveMode::Off;
                LiveAsk::Nothing
            }
            LiveMode::Wanted => {
                l.live_mode = LiveMode::Running;
                l.live_seen = now_ms;
                LiveAsk::Start
            }
            LiveMode::Running => {
                if link_viewers > 0 {
                    l.live_seen = now_ms;
                }
                let idle = (now_ms.wrapping_sub(l.live_seen) as i32) > LIVE_NONE_MS as i32;
                let let_go = l.watcher.is_none() && l.live_q.as_ref().is_none_or(|q| q.answer != Some(true));
                if !active || !live_on || (let_go && link_viewers == 0) || (link_viewers == 0 && idle) {
                    l.live_mode = LiveMode::Off;
                    if link_viewers == 0 && idle {
                        l.watcher = None;
                    }
                    return if live_on { LiveAsk::Stop } else { LiveAsk::Nothing };
                }
                LiveAsk::Nothing
            }
        }
    })
}

/// Share's screen shows Live view's card (from its Live view button, or Share opened while Live view runs): from now
/// on the streams are Share's, and the link no longer stops them, even if it turned them on.
pub fn live_shared() {
    with(|l| {
        if l.live_mode == LiveMode::Running {
            l.live_mode = LiveMode::Off;
        }
    });
}

#[cfg(test)]
pub(crate) fn test_reset() {
    let mut guard = link_cell().lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

/// For tests: a state with the given randomness and no file, the row on.
#[cfg(test)]
pub(crate) fn test_ready(rng: crate::linkstate::Rng) {
    let mut st = LinkState::new(rng, Box::new(|_: &[u8]| true));
    st.set_name("Kindle");
    let mut guard = link_cell().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(Link {
        st,
        loaded: true,
        available: true,
        enabled: true,
        asleep: false,
        push: None,
        push_ended: None,
        declines: Vec::new(),
        refusing: Vec::new(),
        live_declines: Vec::new(),
        live_refusing: Vec::new(),
        live_q: None,
        live_end: None,
        live_mode: LiveMode::Off,
        live_seen: 0,
        watcher: None,
        notices: Vec::new(),
        dropped_old: false,
        now: 0,
    });
}

/// For tests: a card in Comparing, a computer named `name` having begun and revealed.
#[cfg(test)]
pub(crate) fn test_card_comparing(name: &str) -> PairCard {
    let mut x = 77u64;
    test_ready(Box::new(move |b: &mut [u8]| {
        for v in b.iter_mut() {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *v = (x >> 33) as u8;
        }
        true
    }));
    let mut c = computer::Computer::new(name);
    pair_card_open(1000).expect("the card opens");
    let a = plain_route("/link/v2/pair/begin", c.begin().as_bytes(), 1000).expect("P1");
    let m = c.reveal(&a).expect("P3");
    plain_route("/link/v2/pair/reveal", m.as_bytes(), 1000).expect("compare");
    pair_card(1100)
}

// ---- the computer's side, for the tests and the scenarios ----

/// A computer as Napture is, enough to pair and to seal requests (section 15): the tests' and the scenarios' own.
#[cfg(any(test, feature = "sim"))]
pub(crate) mod computer {
    use crate::linkwire::*;

    pub struct Computer {
        pub id: [u8; 16],
        pub name: String,
        k_c: [u8; 32],
        n_c: [u8; 32],
        pub ps: [u8; 16],
        pub keys: Option<PairKeys>,
        pub number: u32,
        pub peer_id: [u8; 16],
        pub ltk: Option<Secret32>,
        pub sid: [u8; 16],
        pub c2k: Option<Secret32>,
        pub k2c: Option<Secret32>,
        pub n: u32,
        /// session starts made (each start's randoms differ)
        starts: u32,
    }

    impl Computer {
        pub fn new(name: &str) -> Computer {
            let seed = sha256(&[name.as_bytes()]);
            let mut id = [0u8; 16];
            id.copy_from_slice(&seed[..16]);
            Computer {
                id,
                name: name.to_string(),
                k_c: hmac(&seed, &[b"k"]),
                n_c: hmac(&seed, &[b"n"]),
                ps: [0; 16],
                keys: None,
                number: 0,
                peer_id: [0; 16],
                ltk: None,
                sid: [0; 16],
                c2k: None,
                k2c: None,
                n: 0,
                starts: 0,
            }
        }

        pub fn begin(&self) -> String {
            let pk = x25519_public(&self.k_c);
            let mut s = format!("{{\"v\":2,\"id\":\"{}\",\"name\":", hex(&self.id));
            json_str(&mut s, &self.name);
            s.push_str(&format!(",\"pub\":\"{}\",\"commit\":\"{}\"}}", hex(&pk), hex(&commit(&pk, &self.n_c))));
            s
        }

        /// From P1's answer: the keys and the number; then P3's message.
        pub fn reveal(&mut self, answer: &str) -> Option<String> {
            let o = json_object(answer.as_bytes())?;
            let (ps, id_k, name_k, pk_k, n_k) = (o.hex::<16>("ps")?, o.hex::<16>("id")?, o.str("name")?, o.hex::<32>("pub")?, o.hex::<32>("random")?);
            let pk_c = x25519_public(&self.k_c);
            let t = pair_transcript(&PairInputs { id_k: &id_k, name_k: name_k.as_bytes(), id_c: &self.id, name_c: self.name.as_bytes(), pk_k: &pk_k, pk_c: &pk_c, n_k: &n_k, n_c: &self.n_c });
            let th = sha256(&[&t]);
            let keys = pair_keys(&x25519(&self.k_c, &pk_k)?, &th);
            self.ps = ps;
            self.number = pair_number(&th);
            self.peer_id = keys.peer_id;
            self.ltk = Some(Secret32::new(*keys.link_key.bytes()));
            self.keys = Some(keys);
            Some(format!("{{\"ps\":\"{}\",\"random\":\"{}\"}}", hex(&ps), hex(&self.n_c)))
        }

        pub fn confirm(&self, right: bool) -> String {
            let mac = self.keys.as_ref().map(|k| k.mac_c).unwrap_or([0; 32]);
            let mac = if right { mac } else { [0x5a; 32] };
            format!("{{\"ps\":\"{}\",\"mac\":\"{}\"}}", hex(&self.ps), hex(&mac))
        }

        /// P5's status message and the cancel's: the attempt's id alone.
        #[cfg(feature = "sim")]
        pub fn ps_only(&self) -> String {
            format!("{{\"ps\":\"{}\"}}", hex(&self.ps))
        }

        /// A session's start message, with fresh randoms from `seed`.
        pub fn start(&mut self, seed: u8) -> (String, [u8; 32], [u8; 32]) {
            let ltk = self.ltk.as_ref().map(|k| *k.bytes()).unwrap_or([0; 32]);
            let k = start_key(&ltk, &self.peer_id);
            self.starts += 1;
            let nc = hmac(&ltk, &[b"nc", &[seed], &self.starts.to_be_bytes()]);
            let e_c = hmac(&ltk, &[b"ec", &[seed], &self.starts.to_be_bytes()]);
            let pubc = x25519_public(&e_c);
            (format!("{{\"v\":2,\"random\":\"{}\",\"pub\":\"{}\",\"tag\":\"{}\"}}", hex(&nc), hex(&pubc), hex(&start_tag(k.bytes(), &nc, &pubc))), nc, e_c)
        }

        /// From the start's answer: the session's keys; then the confirm's message.
        pub fn started(&mut self, answer: &str, nc: &[u8; 32], e_c: &[u8; 32]) -> Option<String> {
            let o = json_object(answer.as_bytes())?;
            let (sid, ns, e_k, mac) = (o.hex::<16>("sid")?, o.hex::<32>("random")?, o.hex::<32>("pub")?, o.hex::<32>("mac")?);
            let ltk = self.ltk.as_ref()?;
            let ths = sha256(&[&session_transcript(&self.peer_id, nc, &ns, &x25519_public(e_c), &e_k)]);
            let keys = session_keys(ltk.bytes(), &x25519(e_c, &e_k)?, &ths);
            if !same(&keys.mac_k, &mac) || keys.sid != sid {
                return None;
            }
            self.sid = sid;
            self.n = 0;
            let m = format!("{{\"sid\":\"{}\",\"mac\":\"{}\"}}", hex(&sid), hex(&keys.mac_c));
            self.c2k = Some(keys.c2k);
            self.k2c = Some(keys.k2c);
            Some(m)
        }

        /// A sealed request: its counter and body.
        pub fn request(&mut self, route: &str, head: &str, data: &[u8]) -> (u32, Vec<u8>) {
            self.n += 1;
            let mut s = LinkSealer::request(self.c2k.as_ref().expect("a session"), self.n, route);
            let mut out = Vec::new();
            let head = pad_head(head).expect("a head");
            if data.is_empty() {
                s.last(&head, &mut out);
            } else {
                s.record(&head, &mut out);
                let mut chunks = data.chunks(RECORD_MAX).peekable();
                while let Some(c) = chunks.next() {
                    if chunks.peek().is_some() {
                        s.record(c, &mut out);
                    } else {
                        s.last(c, &mut out);
                    }
                }
            }
            (self.n, out)
        }

        /// A sealed answer opened: its head and data.
        #[cfg(test)]
        pub fn answer(&self, n: u32, route: &str, wire: &[u8]) -> Option<(String, Vec<u8>)> {
            let plain = open_body(LinkOpener::answer(self.k2c.as_ref()?, n, route), wire).ok()?;
            // (the head is record 0: its length is the first record's)
            let l0 = u32::from_be_bytes(wire.get(..4)?.try_into().ok()?) as usize - TAG_LEN;
            Some((String::from_utf8(plain[..l0].to_vec()).ok()?, plain[l0..].to_vec()))
        }
    }
}

// ---- the scenarios' Napture ----

#[cfg(feature = "sim")]
#[derive(Default)]
struct SimNapture {
    /// the computers by name, as each last was
    computers: Vec<computer::Computer>,
    /// what each begin got: "ok" or the error's code
    begins: Vec<String>,
    /// the user's answers, in order ("pdf yes", "live no", ...)
    answers: Vec<&'static str>,
    /// the computer's last answer, for `link.state`
    state: String,
    /// the last PDF offer's transfer id
    transfer: [u8; 16],
}

#[cfg(feature = "sim")]
static SIM: Mutex<Option<SimNapture>> = Mutex::new(None);

#[cfg(feature = "sim")]
fn sim<R>(f: impl FnOnce(&mut SimNapture) -> R) -> R {
    let mut guard = SIM.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(SimNapture::default))
}

#[cfg(feature = "sim")]
fn sim_answered(what: &'static str) {
    sim(|n| n.answers.push(what));
}

#[cfg(feature = "sim")]
fn sim_plain(route: &str, body: &str) -> String {
    let r = plain_route(route, body.as_bytes(), now_ms());
    let text = match &r {
        Ok(a) => a.clone(),
        Err(e) => e.code.to_string(),
    };
    sim(|n| n.state = text.clone());
    text
}

/// The named computer's session, started (and kept) as Napture starts one; false when it could not be.
#[cfg(feature = "sim")]
fn sim_session(name: &str) -> bool {
    let Some(mut c) = sim(|n| n.computers.iter().position(|c| c.name == name).map(|i| n.computers.remove(i))) else { return false };
    let alive = c.c2k.is_some() && with(|l| l.st.sessions_of_sid(&c.sid));
    let ok = alive || {
        let (m, nc, e_c) = c.start(1);
        let a = sim_plain("/link/v2/session/start", &m);
        c.started(&a, &nc, &e_c).is_some_and(|m| sim_plain("/link/v2/session/confirm", &m).starts_with("{\"ok\""))
    };
    sim(|n| n.computers.push(c));
    ok
}

/// A sealed request of the named computer, its session started first, opened and answered here as linkhttp answers
/// the routes that need no connection; the answer's head.
#[cfg(feature = "sim")]
fn sim_sealed(name: &str, route: &str, head: &str) -> Option<String> {
    if !sim_session(name) {
        return None;
    }
    let mut c = sim(|n| n.computers.iter().position(|c| c.name == name).map(|i| n.computers.remove(i)))?;
    let (n, body) = c.request(route, head, &[]);
    let sid = c.sid;
    sim(|s| s.computers.push(c));
    let acc = open_request(&sid, n, route, &body, false, 8192, now_ms()).ok()?;
    let h = acc.head?;
    let answer = match route {
        "/link/v2/push/offer" => {
            let name = crate::upload::link_upload_name(h.str("name").unwrap_or(""));
            let size = h.int("size", u64::MAX)?;
            match push_offer(acc.tag, acc.peer, name, size, false, false, true, now_ms()) {
                Ok(id) => sim(|n| {
                    n.transfer = id;
                    format!("{{\"ok\":true,\"transfer\":\"{}\",\"state\":\"asking\"}}", crate::linkwire::hex(&id))
                }),
                Err(e) => format!("{{\"ok\":false,\"error\":\"{e}\"}}"),
            }
        }
        "/link/v2/live/start" => match live_start(acc.tag, acc.peer, now_ms()) {
            LiveStep::Asking => "{\"ok\":true,\"state\":\"asking\"}".to_string(),
            LiveStep::Starting => "{\"ok\":true,\"state\":\"starting\"}".to_string(),
            LiveStep::Allowed => {
                // (the token goes out as linkhttp's answer would carry it: the computer watches from now on)
                live_token_issued(acc.tag, acc.peer, now_ms());
                "{\"ok\":true,\"state\":\"on\"}".to_string()
            }
            LiveStep::Declined => "{\"ok\":false,\"error\":\"declined\"}".to_string(),
            LiveStep::Expired => "{\"ok\":false,\"error\":\"expired\"}".to_string(),
            LiveStep::Busy => "{\"ok\":false,\"error\":\"busy\"}".to_string(),
        },
        "/link/v2/push/cancel" => match push_cancel(acc.tag, &sim(|n| n.transfer), now_ms()) {
            Ok(()) => "{\"ok\":true,\"state\":\"cancelled\"}".to_string(),
            Err(e) => format!("{{\"ok\":false,\"error\":\"{e}\"}}"),
        },
        "/link/v2/unpair" => {
            unpair(acc.peer);
            "{\"ok\":true}".to_string()
        }
        _ => "{\"ok\":true}".to_string(),
    };
    sim(|s| s.state = answer.clone());
    Some(answer)
}

/// A script's `link VERB ARGS` line (docs/SIM.md), the computer's side of the real pairing, session, PDF and Live
/// view code: `begin NAME` (P1, and P3 at once when P1 is taken, so the card shows the number), `confirm` /
/// `confirm wrong` (P4 with the right MAC or another), `cancel` (the computer cancels), `status`, `peer NAME` (a
/// computer that paired already, through the real pairing), `session NAME`, `pdf SIZE NAME` (the first paired
/// computer offers a PDF), `pdf cancel` (it cancels its last offer), `live` (it asks to watch), `unpair` (the first
/// one forgets itself). False for a line it does not know.
#[cfg(feature = "sim")]
pub fn sim_link(verb: &str, rest: &str) -> bool {
    let rest = rest.trim();
    let first = || peers().into_iter().next().and_then(|p| sim(|n| n.computers.iter().find(|c| PeerId(c.peer_id) == p.id).map(|c| c.name.clone())));
    match verb {
        "begin" => {
            let name = if rest.is_empty() { "Napture" } else { rest };
            let mut c = computer::Computer::new(name);
            let a = sim_plain("/link/v2/pair/begin", &c.begin());
            let ok = a.starts_with('{');
            if ok {
                if let Some(m) = c.reveal(&a) {
                    sim_plain("/link/v2/pair/reveal", &m);
                }
            }
            sim(|n| {
                n.begins.push(if ok { "ok".to_string() } else { a.clone() });
                n.computers.retain(|k| k.name != name);
                n.computers.push(c);
            });
            true
        }
        "confirm" | "cancel" | "status" => {
            let Some(c) = sim(|n| n.computers.pop()) else { return false };
            let (route, body) = match verb {
                "confirm" => ("/link/v2/pair/confirm", c.confirm(rest != "wrong")),
                "cancel" => ("/link/v2/pair/cancel", c.ps_only()),
                _ => ("/link/v2/pair/status", c.ps_only()),
            };
            sim(|n| n.computers.push(c));
            sim_plain(route, &body);
            true
        }
        "peer" => {
            let name = if rest.is_empty() { "Napture" } else { rest };
            let mut c = computer::Computer::new(name);
            let now = now_ms();
            let paired = with(|l| {
                if l.st.card_open(now).is_err() {
                    return false;
                }
                let ok = l.st.pair_begin(c.begin().as_bytes(), now).ok().and_then(|a| c.reveal(&a)).is_some_and(|m| l.st.pair_reveal(m.as_bytes(), now).is_ok());
                let ok = ok && l.st.pair_confirm(c.confirm(true).as_bytes(), now, now_s()).is_ok() && l.st.card_confirm(now.wrapping_add(crate::linkstate::CONFIRM_READY_MS), now_s());
                l.st.card_close();
                ok
            });
            sim(|n| {
                n.computers.retain(|k| k.name != name);
                n.computers.push(c);
            });
            paired
        }
        "session" => {
            let Some(name) = (if rest.is_empty() { first() } else { Some(rest.to_string()) }) else { return false };
            sim_session(&name)
        }
        "pdf" if rest == "cancel" => {
            let Some(name) = first() else { return false };
            let head = format!("{{\"transfer\":\"{}\"}}", crate::linkwire::hex(&sim(|n| n.transfer)));
            sim_sealed(&name, "/link/v2/push/cancel", &head).is_some()
        }
        "pdf" => {
            let (size, file) = rest.split_once(' ').unwrap_or((rest, ""));
            let Some(name) = first() else { return false };
            let mut head = String::from("{\"name\":");
            crate::linkwire::json_str(&mut head, file);
            head.push_str(&format!(",\"size\":{}}}", size.parse::<u64>().unwrap_or(0)));
            sim_sealed(&name, "/link/v2/push/offer", &head).is_some()
        }
        "live" => {
            let Some(name) = first() else { return false };
            sim_sealed(&name, "/link/v2/live/start", "{}").is_some()
        }
        "unpair" => {
            let Some(name) = first() else { return false };
            sim_sealed(&name, "/link/v2/unpair", "{}").is_some()
        }
        _ => false,
    }
}

/// The scenarios' keys for the link's side (docs/SIM.md): `link.begins`, `link.answers`, `link.peers` (the paired
/// computers' names), `link.name` (the name the link announces), `link.announcing`, `link.number` (the number the
/// newest computer computed, as "123 456"), `link.state` (the computer's last answer), `link.active`, `link.watching`
/// (1 while a computer watches through the link: its token was issued and has not gone).
#[cfg(feature = "sim")]
pub fn sim_probe(key: &str) -> Option<String> {
    match key {
        "begins" => Some(sim(|n| n.begins.join("|"))),
        "answers" => Some(sim(|n| n.answers.join("|"))),
        "peers" => Some(peers().iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("|")),
        "name" => Some(device_name_now()),
        "announcing" => Some(if crate::linkfind::announcing() { "1" } else { "0" }.to_string()),
        "number" => Some(sim(|n| n.computers.last().filter(|c| c.keys.is_some()).map(|c| {
            let s = format!("{:06}", c.number);
            format!("{} {}", &s[..3], &s[3..])
        })).unwrap_or_default()),
        "state" => Some(sim(|n| n.state.clone())),
        "active" => Some(if link_active() { "1" } else { "0" }.to_string()),
        "watching" => Some(if watcher_tag().is_some() { "1" } else { "0" }.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::computer::Computer;
    use std::sync::atomic::AtomicU64;

    static LOCK: Mutex<()> = Mutex::new(());

    fn ready() -> std::sync::MutexGuard<'static, ()> {
        let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        static N: AtomicU64 = AtomicU64::new(1);
        let mut x = N.fetch_add(1, SeqCst);
        test_ready(Box::new(move |b: &mut [u8]| {
            for v in b.iter_mut() {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *v = (x >> 33) as u8;
            }
            true
        }));
        g
    }

    /// Pairs `c` through the facade, as the card and a computer do.
    fn pair(c: &mut Computer, now: u32) {
        pair_card_open(now).expect("the card opens");
        let a = plain_route("/link/v2/pair/begin", c.begin().as_bytes(), now).expect("P1");
        let m = c.reveal(&a).expect("P3");
        plain_route("/link/v2/pair/reveal", m.as_bytes(), now).expect("compare");
        assert!(plain_route("/link/v2/pair/confirm", c.confirm(true).as_bytes(), now + 10).is_ok());
        assert!(pair_confirm(now + 1500));
        assert_eq!(pair_card(now + 1500).phase, PairPhase::Paired);
        pair_card_close();
    }

    fn session(c: &mut Computer, now: u32) -> SessionTag {
        let (m, nc, e_c) = c.start(3);
        let a = plain_route("/link/v2/session/start", m.as_bytes(), now).expect("start");
        let m = c.started(&a, &nc, &e_c).expect("keys");
        plain_route("/link/v2/session/confirm", m.as_bytes(), now).expect("confirm");
        with(|l| l.st.peer_session(&PeerId(c.peer_id))).expect("a session")
    }

    // The card is announced, and answers card probes, while it is open and takes a computer: before P1 and before the
    // reveal, not while the numbers are compared nor after the attempt ended.
    #[test]
    fn the_card_is_announced_only_while_it_takes_a_computer() {
        let _g = ready();
        assert!(announcement(8765).is_none(), "no card");
        pair_card_open(1000).expect("the card opens");
        assert!(announcement(8765).is_some_and(|a| a.starts_with(b"GRIMOIRE-LINK-CARD/2 ")));
        let mut c = Computer::new("Laptop");
        let a = plain_route("/link/v2/pair/begin", c.begin().as_bytes(), 1100).expect("P1");
        assert!(announcement(8765).is_some(), "begun");
        let m = c.reveal(&a).expect("P3");
        plain_route("/link/v2/pair/reveal", m.as_bytes(), 1200).expect("compare");
        assert!(announcement(8765).is_none(), "comparing");
        pair_cancel();
        assert!(announcement(8765).is_none(), "ended");
        pair_card_close();
        pair_card_open(5000).expect("a new card");
        assert!(announcement(8765).is_some(), "a new card takes a computer");
        pair_card_close();
    }

    // A computer that watched through Share's own Live view: once that Live view stops, it no longer watches.
    #[test]
    fn the_watcher_goes_when_no_live_view_runs() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        with(|l| {
            l.watcher = Some((PeerId(c.peer_id), tag));
            l.live_mode = LiveMode::Off;
        });
        assert_eq!(live_tick(true, 1, 3000), LiveAsk::Nothing);
        assert!(watcher_tag().is_some(), "Share's Live view runs: it watches");
        assert_eq!(live_tick(false, 0, 3100), LiveAsk::Nothing);
        assert!(watcher_tag().is_none(), "no Live view: nobody watches");
    }

    // Stop on Share's Live view card while a computer watches through the link: it no longer watches, the link does
    // not start the streams again, its next start answers declined once, and the one after asks the Kindle's user
    // again. A yes not spent yet (the streams started, the token not yet taken) goes with it: the computer's next
    // start is declined rather than starting.
    #[test]
    fn stop_on_the_kindle_ends_the_links_watch_and_the_next_start_asks() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        let peer = PeerId(c.peer_id);
        // watching: allowed, the streams started by the link, the token taken
        assert_eq!(live_start(tag, peer, 3000), LiveStep::Asking);
        let q = live_question(3000).expect("the question");
        assert!(live_answer(q.serial, true, 4100));
        assert_eq!(live_start(tag, peer, 4200), LiveStep::Starting);
        assert_eq!(live_tick(false, 0, 4300), LiveAsk::Start);
        live_token_issued(tag, peer, 4400);
        assert_eq!(watcher_tag(), Some((peer, tag)));
        assert_eq!(live_tick(true, 1, 5000), LiveAsk::Nothing);
        live_stop_on_kindle();
        assert!(watcher_tag().is_none(), "nobody watches");
        assert!(with(|l| l.live_mode == LiveMode::Off && l.live_q.is_none()));
        // (Live view is off now: nothing starts it again)
        assert_eq!(live_tick(false, 0, 5100), LiveAsk::Nothing);
        assert_eq!(live_tick(false, 0, 5100 + LIVE_NONE_MS + 1), LiveAsk::Nothing);
        assert!(live_question(5200).is_none(), "no question comes up by itself");
        assert_eq!(live_start(tag, peer, 5900), LiveStep::Declined, "the next start is told once");
        assert_eq!(live_start(tag, peer, 6000), LiveStep::Asking, "the one after asks again");
        let q = live_question(6000).expect("asked again");
        // a yes not spent yet: Stop drops it, and the next start is declined instead of starting the streams
        assert!(live_answer(q.serial, true, 7100));
        assert_eq!(live_start(tag, peer, 7200), LiveStep::Starting);
        assert_eq!(live_tick(false, 0, 7300), LiveAsk::Start);
        live_stop_on_kindle();
        assert_eq!(live_tick(false, 0, 7400), LiveAsk::Nothing);
        assert_eq!(live_start(tag, peer, 7500), LiveStep::Declined, "a yes not spent is gone with Stop");
        assert_eq!(live_start(tag, peer, 7600), LiveStep::Asking);
        // a question not answered yet stays up, and its computer is not told no
        live_stop_on_kindle();
        assert!(live_question(7700).is_some());
        assert_eq!(live_start(tag, peer, 7800), LiveStep::Asking);
        // (a Stop is not a decline: the throttle counts Don't allow alone)
        assert!(with(|l| l.live_declines.is_empty()));
    }

    // A computer that asks to watch again after every Don't allow: after 3 within 10 minutes its starts answer busy for
    // 10 minutes without asking (no question comes up, so Paired computers stays open to forget it). Another computer
    // is asked as before, and the first is asked again once the 10 minutes are over.
    #[test]
    fn three_dont_allows_in_ten_minutes_make_watch_asks_busy() {
        let _g = ready();
        let (mut a, mut b) = (Computer::new("A"), Computer::new("B"));
        pair(&mut a, 1000);
        pair(&mut b, 1500);
        let (ta, tb) = (session(&mut a, 2000), session(&mut b, 2000));
        let (pa, pb) = (PeerId(a.peer_id), PeerId(b.peer_id));
        let mut t = 10_000;
        for _ in 0..3 {
            assert_eq!(live_start(ta, pa, t), LiveStep::Asking);
            let q = live_question(t).expect("asked");
            assert!(live_answer(q.serial, false, t + 1000));
            assert_eq!(live_start(ta, pa, t + 1100), LiveStep::Declined);
            t += 60_000;
        }
        assert_eq!(live_start(ta, pa, t), LiveStep::Busy);
        assert!(live_question(t).is_none(), "nothing is asked");
        assert_eq!(live_start(tb, pb, t), LiveStep::Asking, "another computer is asked");
        let q = live_question(t).unwrap();
        assert!(live_answer(q.serial, false, t + 1000));
        assert_eq!(live_start(tb, pb, t + 1100), LiveStep::Declined);
        // (the busy time counts from the third no)
        let third = t - 60_000 + 1000;
        tick(third + DECLINE_BUSY_MS, &[]);
        let ta = session(&mut a, third + DECLINE_BUSY_MS);
        assert_eq!(live_start(ta, pa, third + DECLINE_BUSY_MS), LiveStep::Asking, "asked again after 10 minutes");
        // two noes, then a yes: not refused
        let mut t = third + DECLINE_BUSY_MS;
        let q = live_question(t).unwrap();
        assert!(live_answer(q.serial, false, t + 1000));
        assert_eq!(live_start(ta, pa, t + 1100), LiveStep::Declined);
        t += 60_000;
        assert_eq!(live_start(ta, pa, t), LiveStep::Asking);
        let q = live_question(t).unwrap();
        assert!(live_answer(q.serial, true, t + 1000));
        assert_eq!(live_start(ta, pa, t + 1100), LiveStep::Starting);
        // a PDF's declines are counted apart
        assert!(with(|l| l.refusing.is_empty() && l.declines.is_empty()));
    }

    // Share's screen showing Live view's card makes the streams Share's (live_shared): the link no longer stops them
    // when its own viewers are gone, browsers watching through Share included.
    #[test]
    fn once_share_has_live_view_the_link_never_stops_it() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        let peer = PeerId(c.peer_id);
        assert_eq!(live_start(tag, peer, 3000), LiveStep::Asking);
        let q = live_question(3000).unwrap();
        assert!(live_answer(q.serial, true, 4100));
        assert_eq!(live_start(tag, peer, 4200), LiveStep::Starting);
        assert_eq!(live_tick(false, 0, 4300), LiveAsk::Start);
        live_token_issued(tag, peer, 4400);
        live_shared();
        assert_eq!(live_tick(true, 0, 4400 + LIVE_NONE_MS + 1), LiveAsk::Nothing, "the link's 8 s rule no longer applies");
        assert_eq!(live_tick(true, 0, 4400 + 10 * LIVE_NONE_MS), LiveAsk::Nothing);
        assert_eq!(watcher_tag(), Some((peer, tag)), "it still watches, through Share's Live view");
    }

    #[test]
    fn a_pdf_offer_asks_then_takes_its_answer() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        let peer = PeerId(c.peer_id);
        let id = push_offer(tag, peer, "a.pdf".into(), 1000, false, false, true, 3000).expect("an offer");
        assert_eq!(push_offer(tag, peer, "b.pdf".into(), 1000, false, false, true, 3000), Err("busy"), "one at a time");
        assert!(push_pending());
        let q = push_question(3100).expect("a question");
        assert_eq!((q.name.as_str(), q.peer_name.as_str(), q.ready), ("a.pdf", "Laptop", false));
        assert!(!push_answer(q.serial, true, 3500), "not before 1 s");
        // (its frame reached the panel at 3400: the 1 s counts from there)
        question_seen(q.serial, 3400);
        assert!(!push_question(4200).unwrap().ready && !push_answer(q.serial, true, 4200), "1 s from the panel, not the first call");
        assert!(push_question(4400).unwrap().ready);
        assert!(push_answer(q.serial, true, 4400));
        assert_eq!(push_status(tag, &id, 4500), Ok("accepted"));
        assert_eq!(push_body_start(tag, &id, 4600), Ok((1000, "a.pdf".to_string())));
        push_finished(tag, Ok("a.pdf".into()), 5000);
        assert_eq!(push_status(tag, &id, 5000), Ok("done"));
        assert_eq!(take_notice(), Some(LinkNotice::PushKept { name: "a.pdf".into() }));
        assert_eq!(push_offer(tag, peer, "c.pdf".into(), 1000, false, false, true, 6000), Err("wait"), "5 s quiet after an end");
        assert_eq!(push_offer(tag, peer, "c.pdf".into(), u64::MAX, false, false, true, 20_000), Err("too-large"));
        assert_eq!(push_offer(tag, peer, "c.pdf".into(), 1000, true, false, true, 20_000), Err("busy"), "Share's upload under way");
        assert_eq!(push_offer(tag, peer, "c.pdf".into(), 1000, false, false, false, 20_000), Err("no-room"));
    }

    #[test]
    fn three_declines_in_ten_minutes_make_offers_busy() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        let peer = PeerId(c.peer_id);
        let mut t = 10_000;
        for _ in 0..3 {
            push_offer(tag, peer, "a.pdf".into(), 1000, false, false, true, t).expect("an offer");
            let q = push_question(t).unwrap();
            assert!(push_answer(q.serial, false, t + 1000));
            t += 10_000;
        }
        assert_eq!(push_offer(tag, peer, "a.pdf".into(), 1000, false, false, true, t), Err("busy"));
        tick(t + DECLINE_BUSY_MS, &[]);
        let tag = session(&mut c, t + DECLINE_BUSY_MS);
        assert!(push_offer(tag, peer, "a.pdf".into(), 1000, false, false, true, t + DECLINE_BUSY_MS).is_ok());
    }

    #[test]
    fn an_offer_ends_with_its_session_and_expires() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        let peer = PeerId(c.peer_id);
        push_offer(tag, peer, "a.pdf".into(), 1000, false, false, true, 3000).unwrap();
        session_end(tag);
        assert!(!push_pending() && push_question(3100).is_none());
        let tag = session(&mut c, 10_000);
        let id = push_offer(tag, peer, "a.pdf".into(), 1000, false, false, true, 10_000).unwrap();
        assert!(push_question(10_000 + PUSH_ASK_MS).is_none());
        assert_eq!(push_status(tag, &id, 10_000 + PUSH_ASK_MS), Ok("expired"));
    }

    #[test]
    fn live_view_asks_every_time_and_one_computer_watches() {
        let _g = ready();
        let (mut a, mut b) = (Computer::new("A"), Computer::new("B"));
        pair(&mut a, 1000);
        pair(&mut b, 2000);
        let (ta, tb) = (session(&mut a, 3000), session(&mut b, 3000));
        let (pa, pb) = (PeerId(a.peer_id), PeerId(b.peer_id));
        assert_eq!(live_start(ta, pa, 4000), LiveStep::Asking);
        assert_eq!(live_start(tb, pb, 4000), LiveStep::Busy);
        let q = live_question(4100).expect("the question");
        assert!(!live_answer(q.serial, false, 4500));
        assert!(live_answer(q.serial, false, 5200));
        assert_eq!(live_start(ta, pa, 5300), LiveStep::Declined);
        assert_eq!(live_start(ta, pa, 5400), LiveStep::Asking, "the next start asks again");
        let q = live_question(5500).unwrap();
        assert!(live_question(5500 + LIVE_QUESTION_MS).is_none());
        assert_eq!(live_start(ta, pa, 5600 + LIVE_QUESTION_MS), LiveStep::Expired);
        let _ = q;
        assert_eq!(live_start(tb, pb, 40_000), LiveStep::Asking);
        let q = live_question(40_000).unwrap();
        assert!(live_answer(q.serial, true, 41_000));
        assert_eq!(live_start(tb, pb, 41_100), LiveStep::Starting);
        assert_eq!(live_tick(false, 0, 41_200), LiveAsk::Start);
        live_token_issued(tb, pb, 41_300);
        assert_eq!(watcher_tag(), Some((pb, tb)));
        assert_eq!(live_tick(true, 1, 42_000), LiveAsk::Nothing);
        // (the token went, httpd)
        watch_ended();
        assert!(watcher_tag().is_none());
        assert_eq!(live_tick(true, 0, 42_100), LiveAsk::Stop);
        // a session's end ends its watching
        assert_eq!(live_start(ta, pa, 50_000), LiveStep::Asking);
        let q = live_question(50_000).unwrap();
        assert!(live_answer(q.serial, true, 51_000));
        live_token_issued(ta, pa, 51_100);
        assert_eq!(forget(pa), Some(true));
        assert!(watcher_tag().is_none() && !session_alive(ta));
    }

    #[test]
    fn the_row_off_and_sleep_end_sessions_and_keep_keys() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        assert!(link_active());
        link_set_enabled(false);
        assert!(!session_alive(tag) && !link_active());
        assert_eq!(plain_route("/link/v2/session/start", c.start(9).0.as_bytes(), 3000), Err(crate::linkstate::OFF));
        assert_eq!(pair_card_open(3000), Err(PairRefusal::Off));
        link_set_enabled(true);
        let tag = session(&mut c, 4000);
        link_on_sleep();
        assert!(!session_alive(tag));
        assert_eq!(plain_route("/link/v2/session/start", c.start(10).0.as_bytes(), 5000), Err(crate::linkstate::OFF));
        link_on_wake();
        session(&mut c, 6000);
        assert_eq!(peers().len(), 1, "the keys stay");
    }

    #[test]
    fn a_sealed_request_round_trips_through_the_facade() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        session(&mut c, 2000);
        let (n, body) = c.request("/link/v2/library", "{}", &[]);
        let acc = open_request(&c.sid, n, "/link/v2/library", &body, false, 4096, 3000).expect("taken");
        let mut sealer = acc.sealer;
        let mut wire = Vec::new();
        sealer.record(b"{\"ok\":true,\"type\":\"application/json\"}", &mut wire);
        sealer.last(b"{}", &mut wire);
        let (head, data) = c.answer(n, "/link/v2/library", &wire).expect("opens");
        assert_eq!((head.as_str(), data.as_slice()), ("{\"ok\":true,\"type\":\"application/json\"}", b"{}".as_slice()));
    }

    #[test]
    fn a_child_keeps_nothing() {
        let _g = ready();
        let mut c = Computer::new("Laptop");
        pair(&mut c, 1000);
        let tag = session(&mut c, 2000);
        wipe_in_child(Keep::Nothing);
        assert!(!session_alive(tag) && peers().is_empty());
    }
}

//! httpd.h: tiny single-threaded HTTP/1.0 share server, polled from the main loop.
//! Serves a phone/desktop-friendly HTML index of folders + notebooks with thumbnails and
//! download links, in the Kindle's style (Gothic's fonts, or Classic's font: Terminess or the one picked
//! in Settings > Font). Routes (ids are notebook
//! ids, n is 1-based):
//!   GET /                         HTML index (folders, notebooks, page links)
//!   GET /nb/<id>                  HTML notebook page with per-page PNG links
//!   GET /nb/<id>/studio           HTML studio: transparent / recolored / filtered exports
//!   GET /nb/<id>.pdf              notebook PDF
//!   GET /nb/<id>.zip              notebook zip (pdf + pngs + raw)
//!   GET /nb/<id>/<n>.png          one page PNG (?layer=ink or ?layer=paper: that layer alone;
//!                                 ?f=2..8: shrunk; headers X-Page-Size, X-Paper, X-Ink-Box)
//!   GET /nb/<id>/thumb.png        thumbnail
//!   GET /font/<name>.ttf          the page fonts (the binary's own copies: Gothic's, Terminess and the
//!                                 Classic fonts, font.rs's FONT_FAMILIES)
//!   GET /font/licenses.txt        the fonts' licenses (assets.rs's FONT_LICENSES)
//!   GET /folder/<name>/           a folder's page: its notebooks (the index shows the folders)
//!   GET /folder/<name>.zip        every notebook in a folder
//!   GET /all.zip                  everything
//!   GET /api/list.json            machine-readable listing (used by tools/grimoire-pull)
//!   GET /live                     Live view (live.h): the code form, or the viewer once paired
//!   GET /live/pair?code=|t=       trades the Kindle's code (or its QR code's token) for a session
//!   GET /live/stream              the screen, for a paired browser (a viewer child answers it)
//!   GET /live/pen                 the pen's samples, for a paired browser (a pen viewer child)
//!   GET /live/time                the Kindle's now_ms(), for a paired browser's latency meter
//!   POST /upload                  a PDF sent from the Share page (issue #175): kept only once the Kindle has
//!                                 asked and the user said Import (upload.rs has the request's rules)
//!   POST /link/v2/...             the link's routes (Link to Napture, grimoire-link/2, linkhttp.rs and
//!                                 docs/LINK-PROTOCOL.md): pairing by number comparison and sessions in plain
//!                                 JSON; every other operation sealed under its session's keys
//! The server runs while an owner keeps it (httpd_acquire): the Share screen, whose routes are every
//! one above but /live and /link, Live view, whose are /live and the fonts, and the link, whose are
//! /link (it keeps the server up with no screen open, while Settings > Link to Napture is on). A
//! route no owner has answers 403 (a download while only Live view runs) or 404. The /link routes
//! pass the protocol's one gate (linkhttp::link_request) before anything else reads them.
//! Non-blocking sockets, up to 16 connections at once, each with its own buffer; responses are
//! built into a Buf then written in chunks from httpd_poll so the UI stays responsive. Renders
//! run in forked children, two at a time; more wait in a queue (oldest first) and are dropped if
//! their browser hangs up first.

// httpd.c: a tiny HTTP/1.0 server for the share screen. Pages, fonts and the notebook list are
// answered in-process; anything that renders (PDF, zip, PNG) is answered by a forked child, so
// a big export can neither freeze the UI nor trip the launcher's watchdog. The pages wear the
// Kindle's style (its fonts are served from the copies built into the binary), and the studio
// page recolors pages in the browser from the paper and ink layers (web/studio.js).
//
// (The C reads its strings as bytes, and so does this: a request, a path and a header are
// `&[u8]`/`Vec<u8>` here, and a C string ends at its first NUL, as `cbytes` reads one.)

// The fonts and the web pages are embedded at build time: build/gen/fonts.c and build/gen/web.c in the
// C (xxd -i), assets.rs here (include_bytes!, the same bytes).
use crate::assets::*;
use crate::live_keys::{LiveKey, LiveKeys, live_key_name};
use crate::prelude::*;
use std::cell::RefCell;
use std::ffi::CStr;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering::SeqCst};

pub const HTTPD_SHARE: u32 = 1;
pub const HTTPD_LIVE: u32 = 2;
/// The link to a paired computer (link.rs): keeps the server up with no screen open.
pub const HTTPD_LINK: u32 = 4;

// The link's /link routes: a file of their own (rust/src/linkhttp.rs), a child of this module so they answer
// with the server's own helpers.
#[path = "linkhttp.rs"]
mod linkhttp;

// (The C defines MSG_NOSIGNAL as 0 where the system has none, and sets SO_NOSIGPIPE where it has
// that: the Apple libc has the one and not the other. SIGPIPE is ignored from httpd_start on.)
#[cfg(target_vendor = "apple")]
const MSG_NOSIGNAL: libc::c_int = 0;
#[cfg(not(target_vendor = "apple"))]
const MSG_NOSIGNAL: libc::c_int = libc::MSG_NOSIGNAL;

// Small, anonymous shared records let the parent answer progress while a child renders.
// No notebook contents, temporary files, or second download are needed. Retain the last 32
// records; queued/running jobs cannot be recycled, including a child not yet reaped.
const DL_EMPTY: u32 = 0;
const DL_QUEUED: u32 = 1;
const DL_PREPARING: u32 = 2;
const DL_SENDING: u32 = 3;
const DL_DONE: u32 = 4;
const DL_FAILED: u32 = 5;
const DOWNLOADS: usize = 32;

/// The part of the C's Download that the children write (state and counters): these live in the
/// shared mapping. Its id and busy flag are the parent's alone and sit in State (`download_ids`,
/// `download_busy`); a record is named by its index, which is what the C's Download pointer is.
#[repr(C)]
struct Shared {
    state: AtomicU32,
    pages: AtomicU32,
    total: AtomicU32,
    sent: AtomicU32,
    bytes: AtomicU32,
}
// (the C: _Static_assert(ATOMIC_INT_LOCK_FREE == 2, "download counters must work across fork"))
const _: () = assert!(cfg!(target_has_atomic = "32"), "download counters must work across fork");

/// The mapping download_begin makes (null before it). A lone scalar, set once by the parent.
static G_DOWNLOADS: AtomicPtr<Shared> = AtomicPtr::new(std::ptr::null_mut());

fn shared(i: usize) -> &'static Shared {
    let p = G_DOWNLOADS.load(SeqCst);
    assert!(!p.is_null() && i < DOWNLOADS);
    // SAFETY: p is the base of the DOWNLOADS records that download_begin mapped (MAP_SHARED, so a
    // forked child sees the same memory) and never unmaps, i is an index it handed out, below
    // DOWNLOADS, and a record holds only atomics, which are shared by reference.
    unsafe { &*p.add(i) }
}

/// A C string in a byte buffer: the bytes before the first NUL.
fn cbytes(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]
}

/// strstr(h, n) != NULL
fn contains(h: &[u8], n: &[u8]) -> bool {
    n.is_empty() || h.windows(n.len()).any(|w| w == n)
}

fn download_id_ok(id: &[u8]) -> bool {
    let id = cbytes(id);
    id.len() == 32 && id.iter().all(|c| c.is_ascii_hexdigit())
}

fn download_find(id: &[u8]) -> Option<usize> {
    if !G_DOWNLOADS.load(SeqCst).is_null() && download_id_ok(id) {
        let id = cbytes(id);
        return with(|s| (0..DOWNLOADS).find(|&i| s.download_ids[i].as_bytes() == id));
    }
    None
}

fn download_begin(id: &[u8]) -> Option<usize> {
    if !download_id_ok(id) || download_find(id).is_some() {
        return None;
    }
    if G_DOWNLOADS.load(SeqCst).is_null() {
        // SAFETY: an anonymous shared mapping of DOWNLOADS records, which no file or fd backs; the
        // kernel zero-fills it and it stays mapped for the life of the process.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                DOWNLOADS * std::mem::size_of::<Shared>(),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if p == libc::MAP_FAILED {
            return None;
        }
        G_DOWNLOADS.store(p as *mut Shared, SeqCst);
        for i in 0..DOWNLOADS {
            let d = shared(i);
            d.state.store(DL_EMPTY, SeqCst);
            d.pages.store(0, SeqCst);
            d.total.store(0, SeqCst);
            d.sent.store(0, SeqCst);
            d.bytes.store(0, SeqCst);
        }
    }
    for _ in 0..DOWNLOADS {
        let i = with(|s| {
            let i = (s.download_next % DOWNLOADS as u32) as usize;
            s.download_next = s.download_next.wrapping_add(1);
            i
        });
        let d = shared(i);
        let state = d.state.load(SeqCst);
        if with(|s| s.download_busy[i]) || (state != DL_EMPTY && state != DL_DONE && state != DL_FAILED) {
            continue;
        }
        with(|s| s.download_ids[i].set_bytes(cbytes(id)));
        d.pages.store(0, SeqCst);
        d.total.store(0, SeqCst);
        d.sent.store(0, SeqCst);
        d.bytes.store(0, SeqCst);
        d.state.store(DL_QUEUED, SeqCst);
        return Some(i);
    }
    None
}

// One connection: it reads its request, then writes its answer, waits for a render slot, or is
// handed to a forked child. Each has its own buffer, so a new connection is never answered from
// an older one's request, and a slow or idle one (browsers open spare connections) holds up
// nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClientState {
    Free,    // C_FREE
    Reading, // C_READING
    Writing, // C_WRITING
    Queued,  // C_QUEUED
    /// an upload's body coming in, into its temporary file (Rust only, issue #175)
    Body,
    /// an upload's body is in: the answer waits for the Kindle's question
    Waiting,
    /// a refusal of an upload is sent: what the browser still sends is read and dropped, then it closes
    Draining,
    /// a /link events request held until its answer is due (linkhttp::link_held)
    Held,
}
struct Client {
    st: ClientState,
    fd: i32,
    req: [u8; 4096],
    reqlen: usize,
    out: Buf,
    sent: usize,
    /// last progress; for Queued, when it began waiting
    t0: u32,
    /// arrival order: queued renders start oldest first
    seq: u32,
    /// the record of the PDF it asked progress for
    download: Option<usize>,
    /// once its answer is out, Draining rather than closed (an upload refused while its body may still come)
    drain: bool,
    /// a Queued render's request as handle_request read it: the child (or, with no fork, start_renders) answers
    /// this, the value it was classified by, and never reads the request again
    target: Target,
    /// a paired computer's render (linkhttp::LinkRender): its job and the sealer of its answer, taken by the render
    /// child (serve_in_child), dropped by the parent once the fork is made
    link_render: Option<linkhttp::LinkRender>,
    /// when it was accepted (its head must be in by HEAD_TOTAL_MS from then)
    born: u32,
    /// when its head's first byte came (the rest must follow within HEAD_DEADLINE_MS)
    head_from: Option<u32>,
    /// the address it came from (at most PER_ADDR_SLOW of one address's connections read a head slowly)
    addr: Option<Ipv4Addr>,
}
impl Client {
    fn new() -> Client {
        Client {
            st: ClientState::Free,
            fd: 0,
            req: [0; 4096],
            reqlen: 0,
            out: Buf::default(),
            sent: 0,
            t0: 0,
            seq: 0,
            download: None,
            drain: false,
            target: Target::default(),
            link_render: None,
            born: 0,
            head_from: None,
            addr: None,
        }
    }
}

/// How long a request's head may take from its first byte to its blank line. A browser sends it at once; a
/// connection that drips it a byte at a time is closed, however steady the drip.
const HEAD_DEADLINE_MS: i32 = 10_000;
/// How long a connection may go from its accept without a whole head, bytes or none (a browser's spare connection
/// waits this long at most).
const HEAD_TOTAL_MS: i32 = 30_000;
/// While the link keeps the server up, a request's whole head (and a short /link request's body) comes within this
/// long of its accept (section 11 of docs/LINK-PROTOCOL.md).
const LINK_HEAD_MS: i32 = 5_000;
/// A connection reading its head this long is slow: one address keeps at most PER_ADDR_SLOW of those (a new one
/// closes its oldest), and a full table makes room by closing the oldest of them.
const HEAD_SLOW_MS: i32 = 1_000;
const PER_ADDR_SLOW: usize = 4;

/// A request's target read once (target_read): `path` is the path with its %-escapes decoded, the one value that
/// decides whether a render child answers the request (heavy), what the log shows and what route answers, in the UI
/// process and in the child alike; `query` is the query as it came (each value is decoded where it is read).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Target {
    /// a HEAD request: the answer without its body
    head: bool,
    path: Vec<u8>,
    query: Vec<u8>,
    /// the route's own words are spelled plainly in the path as it came (route_words_plain); a target that is not
    /// is refused before it is classified
    plain: bool,
}

/// Where the upload is (issue #175): one at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UploadState {
    #[default]
    None,
    /// its body is coming in
    Receiving,
    /// its body is in, and the Kindle asks
    Asking,
}

/// A PDF a paired computer is sending (linkhttp's push/body): its body's records opened as they come, and the sealer
/// of its answer.
struct LinkUpload {
    opener: crate::link::LinkOpener,
    sealer: Option<crate::link::LinkSealer>,
    tag: crate::link::SessionTag,
    /// the PDF's bytes expected, and those opened
    size: u64,
    plain: u64,
}

/// The Live view token the link issued to a paired computer (linkhttp's live/start, section 9.7). It is the link's
/// own, not one of Share's (pair.rs): it takes none of the phones' sessions. One at a time, good from the address it
/// was issued to only, for watching only (no Live view keys), first used within LINK_LIVE_FIRST_MS, and gone with its
/// session, the watcher (link::watcher_tag), Live view stopping, the link going off or the Kindle sleeping.
struct LinkLive {
    token: [u8; PAIR_TOKEN_LEN],
    ip: Ipv4Addr,
    peer: crate::link::PeerId,
    tag: crate::link::SessionTag,
    issued: u32,
    used: bool,
}

/// A link token not used this soon after it was issued goes.
const LINK_LIVE_FIRST_MS: u32 = 30_000;

/// The upload under way: its connection, its temporary file, what it said and what came.
#[derive(Default)]
struct Upload {
    st: UploadState,
    client: usize,
    part: Option<crate::upload::Part>,
    /// the body's length (Content-Length) and what came of it
    want: u64,
    got: u64,
    /// its first bytes, held until there are five to check (nothing is written before they are `%PDF-`)
    magic: Vec<u8>,
    /// the name shown (upload_name: never a path)
    name: String,
    /// when it began, when a byte last came, and when the Kindle began to ask
    t0: u32,
    last: u32,
    asked: u32,
    /// one number a question, so the screen knows a new one from the one it shows
    serial: u32,
    /// its code (upload::new_code): in its own reply and under its question on the Kindle, nowhere else; never logged
    /// or stored, gone with it
    code: String,
    /// Some for a PDF a paired computer sends (asked about before its body came)
    link: Option<LinkUpload>,
    audio: Option<AudioUpload>, // fork: Sessions
}

static AUDIO_PROBE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1); // fork: Sessions

struct AudioUpload { // fork: Sessions
    clock: crate::session_align::UploadClock, // fork: Sessions
    last_modified_ms: i64, // fork: Sessions
    tz_offset_min: i32, // fork: Sessions
    ext: &'static str, // fork: Sessions
    offers: Vec<crate::session_attach::AttachOffer>, // fork: Sessions
    pick: usize, // fork: Sessions
    probing_id: Option<String>, // fork: Sessions
} // fork: Sessions

impl Drop for AudioUpload { // fork: Sessions
    fn drop(&mut self) { // fork: Sessions
        if let Some(id) = self.probing_id.take() { // fork: Sessions
            let part = crate::upload::audio_part_path(); // fork: Sessions
            let _ = crate::bgjob::bg_unqueue(crate::bgjob::BgKind::AudioProbe, &id, &part); // fork: Sessions
            crate::session_attach::remove_audio_probe_result(std::path::Path::new(&part), &id); // fork: Sessions
        } // fork: Sessions
    } // fork: Sessions
} // fork: Sessions

/// How an upload ended without the user's yes: what its connection is told, and what the log says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadEnd {
    /// Cancel on the Kindle (or Esc)
    Declined,
    /// no answer in UPLOAD_ASK_MS
    NoAnswer,
    /// Share left (the screen closed, or Live view's card took its place)
    ShareClosed,
    /// the Kindle went to sleep
    Asleep,
    /// a second upload came while this one was under way: neither is kept
    Another,
    /// more bytes came on its connection than its length said
    TooLong,
    /// the server stops
    Stopped,
    /// a paired computer's PDF, and the link went off (Settings, or the Kindle went to sleep with nothing coming in)
    LinkOff,
    /// a paired computer's PDF, and its computer was forgotten (answered as a computer no longer paired is)
    Forgotten,
}

const MAX_CLIENTS: usize = 16;
/// One session's renders: LINK_RENDERS_RUNNING made at once at most (render children), and linkhttp's RENDERS_QUEUED
/// waiting at most; a render past those is answered busy and the computer asks again, so one computer holds neither
/// every connection nor every child.
const LINK_RENDERS_RUNNING: usize = 2;
// Renders run in forked children, two at a time; more wait their turn (Queued). A page of
// previews asks for many at once.
const MAX_CHILDREN: usize = 2;

struct State {
    download_ids: [FixedStr<33>; DOWNLOADS],
    /// parent only: the child still owns this record
    download_busy: [bool; DOWNLOADS],
    download_next: u32,
    child_response: bool,
    child_head: bool,
    /// start_renders answers a render in the UI process because the fork failed: the one time respond_made makes an
    /// export outside a render child
    export_here: bool,
    listen: i32,
    dpi: f32,
    gothic: bool,
    /// Classic's font when the server started (FONT_FAMILIES), as gothic is the style then
    font: usize,
    served: i32,
    /// HTTPD_SHARE, HTTPD_LIVE: who keeps the server up
    owners: u32,
    /// HTTPD_LIVE is held for a paired computer's Live view alone (httpd_live_for_link), not Share's: only requests
    /// with the link's token, from its address, reach anything outside /link/ then
    live_for_link: bool,
    live_pairings: i32,
    live_keys: LiveKeys,
    /// the request being answered is a HEAD
    head: bool,
    cl: Vec<Client>,
    /// the connection a route is answering (g_cur)
    cur: usize,
    seq: u32,
    children: [libc::pid_t; MAX_CHILDREN],
    child_download: [Option<usize>; MAX_CHILDREN],
    /// the session each render child answers for, None for Share's
    child_link: [Option<crate::link::SessionTag>; MAX_CHILDREN],
    /// the upload under way (issue #175)
    upload: Upload,
    /// the Share page's token, while Share keeps the server (a new one each time it opens; never logged or stored)
    token: Option<String>,
    /// the request being answered came in as a POST (the /link routes sign their method)
    post: bool,
    /// the Live view token the link issued to a paired computer (link_live_open), if one is live
    link_live: Option<LinkLive>,
    /// when the last upload ended, however it ended (Import too): no new one is taken for UPLOAD_QUIET_MS after it
    quiet_from: Option<u32>,
}

impl Default for State {
    fn default() -> State {
        State {
            download_ids: [FixedStr::<33>::default(); DOWNLOADS],
            download_busy: [false; DOWNLOADS],
            download_next: 0,
            child_response: false,
            child_head: false,
            export_here: false,
            listen: -1,
            dpi: 300.0,
            gothic: true,
            font: 0,
            served: 0,
            owners: 0,
            live_pairings: 0,
            live_keys: LiveKeys::default(),
            head: false,
            cl: (0..MAX_CLIENTS).map(|_| Client::new()).collect(),
            cur: 0,
            seq: 0,
            children: [0; MAX_CHILDREN],
            child_download: [None; MAX_CHILDREN],
            child_link: [None; MAX_CHILDREN],
            upload: Upload::default(),
            token: None,
            post: false,
            link_live: None,
            quiet_from: None,
            live_for_link: false,
        }
    }
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State::default());
}
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    S.with(|s| f(&mut s.borrow_mut()))
}

fn dpi() -> f32 {
    with(|s| s.dpi)
}
fn gothic() -> bool {
    with(|s| s.gothic)
}
fn family() -> &'static FontFamily {
    &FONT_FAMILIES[with(|s| s.font).min(FONT_FAMILIES.len() - 1)]
}
fn owners() -> u32 {
    with(|s| s.owners)
}
fn cur_fd() -> i32 {
    with(|s| s.cl[s.cur].fd)
}
/// g_cur->req, as the C string it is: every route reads its request line and headers from this, and none
/// reads a byte after a NUL. The two uploads, whose bodies may hold any byte, read their connection's whole
/// buffer themselves (route_upload, route_link_send).
fn cur_req() -> Vec<u8> {
    with(|s| cbytes(&s.cl[s.cur].req[..s.cl[s.cur].reqlen]).to_vec())
}

fn reap_children() {
    for i in 0..MAX_CHILDREN {
        let pid = with(|s| s.children[i]);
        let mut status: libc::c_int = 0;
        // SAFETY: waitpid on a child this module forked and has not reaped (pid > 0); WNOHANG, its status into
        // the local.
        if pid > 0 && unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } > 0 {
            // (a link render that exited says what it sealed: the rest of its reserve goes back to its session)
            if let Some(tag) = with(|s| s.child_link[i]) {
                if libc::WIFEXITED(status) {
                    linkhttp::render_exited(tag, libc::WEXITSTATUS(status));
                }
            }
            if let Some(d) = with(|s| s.child_download[i]) {
                if shared(d).state.load(SeqCst) != DL_DONE {
                    shared(d).state.store(DL_FAILED, SeqCst);
                }
                with(|s| s.download_busy[d] = false);
            }
            with(|s| {
                s.children[i] = 0;
                s.child_download[i] = None;
                s.child_link[i] = None;
            });
        }
    }
}

fn set_nonblock(fd: i32) {
    // SAFETY: fcntl on a descriptor this module owns, with no pointer arguments.
    unsafe {
        libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL, 0) | libc::O_NONBLOCK);
    }
}

fn httpd_start(port: i32, dpi: f32, gothic: bool) -> i32 {
    httpd_stop();
    // SAFETY: signal(2) with SIG_IGN installs no handler code; the disposition is the process's, as in the C.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    with(|s| {
        s.dpi = dpi;
        s.gothic = gothic;
        s.font = font_family();
    });
    // SAFETY: socket takes no pointers.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return -1;
    }
    let one: libc::c_int = 1;
    // SAFETY: setsockopt reads sizeof(int) bytes from the local `one`, on a socket we own.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &one as *const libc::c_int as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
    // SAFETY: sockaddr_in is plain data; all-zero is a valid value (the C's `= {0}`).
    let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sa.sin_family = libc::AF_INET as libc::sa_family_t;
    sa.sin_port = (port as u16).to_be();
    sa.sin_addr.s_addr = libc::INADDR_ANY.to_be();
    // SAFETY: bind reads sizeof(sockaddr_in) bytes from the local sa.
    let bound = unsafe {
        libc::bind(
            fd,
            &sa as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    };
    // SAFETY: listen takes no pointers.
    if bound != 0 || unsafe { libc::listen(fd, 64) } != 0 {
        qlog!("httpd: bind/listen on %d failed: %s", port, &strerror(errno()));
        // SAFETY: closes the socket made above.
        unsafe { libc::close(fd) };
        return -1;
    }
    set_nonblock(fd);
    with(|s| s.listen = fd);
    qlog!("httpd: listening on port %d", port);
    0
}

/// Keeps the server up for owner (HTTPD_SHARE, HTTPD_LIVE or HTTPD_LINK), starting it on 0.0.0.0:port if no
/// owner had it: 0, or -1 when it could not start. gothic: the pages use the Gothic style's fonts (else
/// Classic's: the font in use as it starts, font_family).
pub fn httpd_acquire(owner: u32, port: i32, dpi: f32, gothic: bool) -> i32 {
    if with(|s| s.listen) < 0 && httpd_start(port, dpi, gothic) != 0 {
        return -1;
    }
    // (Share coming: a token of its own for its page to send a PDF with, issue #175)
    if owner & HTTPD_SHARE != 0 && with(|s| s.owners & HTTPD_SHARE == 0) {
        let token = crate::upload::new_token();
        with(|s| s.token = token);
    }
    with(|s| {
        s.owners |= owner;
        // (Share's Live view, from its screen: Share's own rules, its card and codes)
        if owner & HTTPD_LIVE != 0 {
            s.live_for_link = false;
        }
    });
    0
}

/// HTTPD_LIVE was just taken for a paired computer's Live view (true), with no Share screen asking for it (app.rs's
/// link Live view start): until Share's Live view takes it (false, or its httpd_acquire), or it is released, a request
/// outside /link/ is answered only when it carries the link's token from its address (section 11 of
/// docs/LINK-PROTOCOL.md).
pub fn httpd_live_for_link(on: bool) {
    with(|s| s.live_for_link = on);
}

/// The style changed while the server may be up (Live view keeps it up across screens): the pages
/// take gothic (as httpd_acquire's) and Classic's font in use now (font_family). The pages are made
/// for each request, so the next one is in the new style; a page already open keeps its own until
/// it loads again.
pub fn httpd_restyle(gothic: bool) {
    with(|s| {
        s.gothic = gothic;
        s.font = font_family();
    });
}

/// owner is done with it: the server stops once no owner is left (its downloads and connections
/// with it), and the routes only owner had stop answering at once.
pub fn httpd_release(owner: u32) {
    if owner & HTTPD_LINK != 0 {
        // (the row off or sleep ended the link's sessions already, link.rs: what httpd keeps for them goes now)
        link_sessions_check(true);
        link_live_end(None);
    }
    if owner & HTTPD_SHARE != 0 {
        // (an upload from the Share page is Share's: it goes with it, and so does the page's token; a paired
        // computer's PDF is the link's, and comes in whether Share is open or not)
        if !upload_is_link() {
            upload_end(UploadEnd::ShareClosed);
        }
        with(|s| s.token = None);
    }
    let none = with(|s| {
        s.owners &= !owner;
        if owner & HTTPD_LIVE != 0 {
            s.live_keys = LiveKeys::default();
            s.link_live = None;
            s.live_for_link = false;
        }
        s.owners == 0
    });
    if none {
        httpd_stop();
    }
}

pub fn httpd_owners() -> u32 {
    owners()
}
/// Browsers that paired for Live view since the start (the pairing card closes when it moves on).
/// Load once per Live view session; a restart picks up edits to live-keys.ini.
pub fn httpd_live_keys_load(path: &str) {
    let map = crate::live_keys::live_keys_load(path);
    with(|s| s.live_keys.reset(map));
}
/// For app.rs's tests: a key pressed in Live view's browser, as /live/key queues it (a Live view session made here,
/// the default bindings). /live/key's answer.
#[cfg(test)]
pub(crate) fn test_live_key_press(code: i32) -> i32 {
    use crate::pair::*;
    let mut map = crate::shortcuts::Shortcuts::default();
    crate::shortcuts::shortcuts_load(&mut map, "/nonexistent/live-key-test.ini");
    with(|s| s.live_keys.reset(map));
    pair_reset();
    assert_eq!(pair_begin(PAIR_LIVE, 0), PAIR_OK);
    let mut token = String::new();
    assert_eq!(pair_redeem(&pair_code(), 0, &mut token), PAIR_OK);
    with(|s| s.live_keys.submit(format!("grimoire_session={token}"), code, 0, 1, now_ms()))
}

pub fn httpd_live_key_pop() -> Option<LiveKey> {
    with(|s| s.live_keys.pop(now_ms()))
}
/// The action of a key from Live view's browser, pressed in place (app_place).
pub fn httpd_live_key_action(key: &LiveKey, place: u8) -> i32 {
    with(|s| shortcuts_lookup_at(&s.live_keys.map, false, key.code, key.mods, place))
}
pub fn httpd_live_key_held(key: &LiveKey) -> bool {
    live_on() && owners() & HTTPD_LIVE != 0 && with(|s| s.live_keys.is_held(key, now_ms()))
}
pub fn httpd_live_pairings() -> i32 {
    with(|s| s.live_pairings)
}

pub fn httpd_running() -> bool {
    with(|s| s.listen) >= 0
}
/// listening fd (for input_watch_fd), -1 if stopped
pub fn httpd_fd() -> i32 {
    with(|s| s.listen)
}
pub fn httpd_requests_served() -> i32 {
    with(|s| s.served)
}

fn client_close(i: usize) {
    if let Some(d) = with(|s| s.cl[i].download) {
        if shared(d).state.load(SeqCst) == DL_QUEUED {
            shared(d).state.store(DL_FAILED, SeqCst);
        }
    }
    let (st, fd) = with(|s| {
        let c = &mut s.cl[i];
        c.download = None;
        (c.st, c.fd)
    });
    if st != ClientState::Free && fd >= 0 {
        // SAFETY: closes the connection's descriptor, which this module owns.
        unsafe { libc::close(fd) };
    }
    let link_push = with(|s| {
        let c = &mut s.cl[i];
        c.fd = -1;
        c.st = ClientState::Free;
        c.reqlen = 0;
        c.req[0] = 0;
        c.sent = 0;
        c.drain = false;
        c.target = Target::default();
        c.link_render = None;
        buf_free(&mut c.out);
        // An upload's connection closed under it, however (the browser gone, a timeout, the server stopping): its bytes
        // go with it (the temporary file is removed as its Part drops). Its yes, when it came, ended it first.
        // (a paired computer's PDF ends as failed: link::push_finished, below)
        let tag = s.upload.link.as_ref().filter(|_| s.upload.client == i).map(|l| l.tag);
        if s.upload.st != UploadState::None && s.upload.client == i {
            s.upload = Upload { serial: s.upload.serial, ..Upload::default() };
            s.quiet_from = Some(now_ms());
            return tag;
        }
        None
    });
    linkhttp::link_conn_gone(i);
    if let Some(tag) = link_push {
        crate::link::push_finished(tag, Err("failed"), now_ms());
    }
}

/// Stops it whoever has it (Grimoire leaving).
pub fn httpd_stop() {
    upload_end(UploadEnd::Stopped);
    for i in 0..MAX_CLIENTS {
        client_close(i);
    }
    let fd = with(|s| s.listen);
    if fd >= 0 {
        // SAFETY: closes the listening socket, which this module owns.
        unsafe { libc::close(fd) };
    }
    with(|s| {
        s.listen = -1;
        s.owners = 0;
        s.live_keys = LiveKeys::default();
        s.token = None;
    });
}

// ---- helpers ----

// Text as HTML, safe in an element and in an attribute in either quotes: names, and every
// translation (a catalog is third-party input; none may add markup).
fn html_esc_n(b: &mut Buf, s: &[u8]) {
    for &ch in s {
        if ch == 0 {
            break;
        }
        match ch {
            b'<' => buf_printf!(b, "&lt;"),
            b'>' => buf_printf!(b, "&gt;"),
            b'&' => buf_printf!(b, "&amp;"),
            b'"' => buf_printf!(b, "&quot;"),
            b'\'' => buf_printf!(b, "&#39;"),
            _ => buf_append(b, &[ch]),
        };
    }
}

fn html_esc(b: &mut Buf, s: &[u8]) {
    html_esc_n(b, cbytes(s));
}

// Whether the UTF-8 character at s is a letter past ASCII: U+00C0 to U+1FFF (Latin with its
// accents, Greek, Cyrillic and the rest of the alphabets), but for the multiplication and division
// signs. Signs below (inverted marks, quotes) and above (punctuation, arrows) are not.
// (s ends in a NUL, as a C string does: a byte past the slice reads as 0.)
fn accented_letter(s: &[u8]) -> bool {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    if at(0) == 0xC3 {
        return at(1) != 0x97 && at(1) != 0xB7;
    }
    at(0) >= 0xC4 && at(0) <= 0xE1
}

// Text in Gothic's bold (.big): the bold is a shadow one design pixel to the right, which fills
// the gaps inside an accent (the dots of an u-umlaut run into a bar, the tilde of an n-tilde turns
// into a lump), as the Kindle's overprint did before font.c spared the marks. So the letters past
// ASCII go without it, in spans of class na (studio.js does the same): legible, a little lighter
// than the rest.
fn html_esc_bold(b: &mut Buf, s: &[u8]) {
    if !gothic() {
        return html_esc(b, s);
    }
    let mut s = cbytes(s);
    while !s.is_empty() {
        let letters = accented_letter(s);
        let mut n = 0usize;
        while n < s.len() && accented_letter(&s[n..]) == letters {
            n += 1;
            while n < s.len() && (s[n] & 0xC0) == 0x80 {
                n += 1; // the rest of the character
            }
        }
        if letters {
            buf_printf!(b, "<span class=na>");
        }
        html_esc_n(b, &s[..n]);
        if letters {
            buf_printf!(b, "</span>");
        }
        s = &s[n..];
    }
}

fn url_esc(b: &mut Buf, s: &[u8]) {
    for &p in cbytes(s) {
        if p.is_ascii_lowercase() || p.is_ascii_uppercase() || p.is_ascii_digit() || b"-_.~".contains(&p) {
            buf_append(b, &[p]);
        } else {
            buf_printf!(b, "%%%02X", p);
        }
    }
}

// Also safe inside an HTML <script>: < > & are escaped, so a name cannot close the script.
fn json_str(b: &mut Buf, s: &[u8]) {
    buf_append(b, b"\"");
    for &p in cbytes(s) {
        if p == b'"' || p == b'\\' {
            buf_printf!(b, "\\%c", p as char);
        } else if p < 0x20 || p == b'<' || p == b'>' || p == b'&' {
            buf_printf!(b, "\\u%04x", p);
        } else {
            buf_append(b, &[p]);
        }
    }
    buf_append(b, b"\"");
}

fn buf_puts(b: &mut Buf, s: &str) {
    buf_append(b, s.as_bytes());
}

/// strtol(hx, NULL, 16) of the two characters after a '%'.
fn hex2(a: u8, b: u8) -> i64 {
    let s = [a, b];
    let mut i = 0;
    while i < 2 && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < 2 && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    // (a "0x" prefix counts only with a hex digit after it, and two characters leave no room: the 0 is
    // the number then, as it is here)
    let mut v: i64 = 0;
    while i < 2 {
        match (s[i] as char).to_digit(16) {
            Some(d) => v = v * 16 + d as i64,
            None => break,
        }
        i += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

/// url_decode(s) of a C string, in a new buffer. The C decodes in place; the result is read as a C
/// string everywhere, so it ends at its first NUL (a %00, or a %xx that is not hex: strtol gives 0).
fn url_decode(s: &[u8]) -> Vec<u8> {
    let s = cbytes(s);
    let mut o: Vec<u8> = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let at = |k: usize| s.get(k).copied().unwrap_or(0);
        if s[i] == b'%' && at(i + 1) != 0 && at(i + 2) != 0 {
            o.push(hex2(at(i + 1), at(i + 2)) as u8);
            i += 3;
        } else if s[i] == b'+' {
            o.push(b' ');
            i += 1;
        } else {
            o.push(s[i]);
            i += 1;
        }
    }
    cbytes(&o).to_vec()
}

// Value of `key` in a query string ("a=1&layer=ink"), decoded and cut to cap - 1 bytes (before
// the decoding, as the C copies it first); None if absent.
fn query_get(query: &[u8], key: &str, cap: usize) -> Option<Vec<u8>> {
    let key = key.as_bytes();
    let kl = key.len();
    for p in cbytes(query).split(|&b| b == b'&') {
        if p.len() < kl + 1 || &p[..kl] != key || p[kl] != b'=' {
            continue;
        }
        let v = &p[kl + 1..];
        let n = v.len().min(cap - 1);
        return Some(url_decode(&v[..n]));
    }
    None
}

fn child_send(data: &[u8], d: Option<usize>) -> bool {
    let fd = cur_fd();
    let mut sent = 0usize;
    while sent < data.len() {
        let n = (data.len() - sent).min(65536);
        // SAFETY: send reads n bytes from data[sent..], which holds at least that many.
        let w = unsafe { libc::send(fd, data[sent..].as_ptr() as *const libc::c_void, n, MSG_NOSIGNAL) };
        if w < 0 && errno() == libc::EINTR {
            continue;
        }
        if w <= 0 {
            return false;
        }
        sent += w as usize;
        if let Some(d) = d {
            shared(d).sent.store(sent as u32, SeqCst);
        }
    }
    true
}

fn download_pages(done: i32, total: i32, d: Option<usize>) {
    let Some(d) = d else { return };
    shared(d).total.store(total as u32, SeqCst);
    shared(d).pages.store(done as u32, SeqCst);
}

// The head of an answer: the status line and headers, up to and with the blank line. len: the body's
// length for Content-Length (None: no such line, the connection's close ends the body, as in HTTP/1.0).
// cache: a Cache-Control value, None for no-store (everything but the fonts); extra: more header
// lines, each ending in \r\n, or None.
fn response_head(code: i32, ctype: &str, len: Option<usize>, download_name: Option<&[u8]>, cache: Option<&str>, extra: Option<&str>) -> Buf {
    let reason = if code == 200 {
        "OK"
    } else if code == 404 {
        "Not Found"
    } else if code == 409 {
        "Conflict"
    } else if code == 429 {
        "Too Many Requests"
    } else if code == 405 {
        "Method Not Allowed"
    } else if code == 400 {
        "Bad Request"
    } else if code == 503 {
        "Service Unavailable"
    } else if code == 302 {
        "Found"
    } else if code == 401 {
        "Unauthorized"
    } else if code == 403 {
        "Forbidden"
    } else if code == 408 {
        "Request Timeout"
    } else if code == 410 {
        "Gone"
    } else if code == 411 {
        "Length Required"
    } else if code == 413 {
        "Content Too Large"
    } else if code == 415 {
        "Unsupported Media Type"
    } else if code == 507 {
        "Insufficient Storage"
    } else {
        "Internal Server Error"
    };
    // (the C appends to g_cur->out, empty at this point: the connection answers once)
    let mut o = with(|s| std::mem::take(&mut s.cl[s.cur].out));
    buf_printf!(&mut o, "HTTP/1.0 %d %s\r\nContent-Type: %s\r\n", code, reason, ctype);
    if let Some(len) = len {
        buf_printf!(&mut o, "Content-Length: %zu\r\n", len);
    }
    buf_printf!(&mut o, "Connection: close\r\nCache-Control: %s\r\n%s", cache.unwrap_or("no-store"), extra.unwrap_or(""));
    if let Some(name) = download_name {
        let mut ascii: Vec<u8> = Vec::new(); // char ascii[STORE_NAME_LEN + 8]
        for &p in cbytes(name) {
            if ascii.len() + 1 >= STORE_NAME_LEN + 8 {
                break;
            }
            ascii.push(if p < 128 && p != b'"' && p != b'\\' { p } else { b'_' });
        }
        // (ASCII only: every byte was cut to 7 bits above)
        let ascii = String::from_utf8_lossy(&ascii).into_owned();
        buf_printf!(&mut o, "Content-Disposition: attachment; filename=\"%s\"; filename*=UTF-8''", &ascii);
        url_esc(&mut o, name);
        buf_printf!(&mut o, "\r\n");
    }
    buf_printf!(&mut o, "\r\n");
    o
}

// The answer to g_cur.
fn respond_bytes(
    code: i32,
    ctype: &str,
    data: &[u8],
    download_name: Option<&[u8]>,
    cache: Option<&str>,
    extra: Option<&str>,
) {
    let mut o = response_head(code, ctype, Some(data.len()), download_name, cache, extra);
    if with(|s| s.child_response) {
        // The fork owns a blocking socket. Send directly from the export buffer instead
        // of copying the whole PDF/ZIP into a second, equally large response buffer.
        let d = with(|s| s.cl[s.cur].download);
        if let Some(d) = d {
            shared(d).bytes.store(data.len() as u32, SeqCst);
            shared(d).state.store(DL_SENDING, SeqCst);
        }
        let mut ok = !o.err && child_send(&o.data, None);
        if ok && !with(|s| s.child_head) {
            ok = child_send(data, d);
        }
        if let Some(d) = d {
            shared(d).state.store(if ok && code == 200 { DL_DONE } else { DL_FAILED }, SeqCst);
        }
        buf_free(&mut o);
        return;
    }
    if !data.is_empty() {
        buf_append(&mut o, data);
    }
    with(|s| {
        let c = &mut s.cl[s.cur];
        c.out = o;
        c.st = ClientState::Writing;
        c.sent = 0;
    });
}

fn respond(code: i32, ctype: &str, body: &Buf, download_name: Option<&[u8]>) {
    respond_bytes(code, ctype, &body.data, download_name, None, None);
}

/// The connection of a download as a Sink, in the child that owns it: what the export makes goes out as
/// it comes, the byte count (sent) kept for the progress the parent answers.
struct SocketSink {
    d: Option<usize>,
    total: usize,
}
impl Sink for SocketSink {
    fn put(&mut self, b: &[u8]) -> bool {
        if !child_send(b, None) {
            return false;
        }
        self.total += b.len();
        if let Some(d) = self.d {
            shared(d).sent.store(self.total as u32, SeqCst);
        }
        true
    }
}

/// A file only this child holds, for a download to be made into before it is sent (so its length is
/// known): made in the cache's folder and unlinked at once, so a kill leaves nothing behind.
fn spool_create() -> Option<FileSink> {
    let dir = pdf_cache_root();
    // (never in a cache reached through a planted link: the spool is written as root)
    if !no_link_below(&store_root(), &dir) || mkdir_p(&dir) != 0 {
        return None;
    }
    let path = format!("{dir}/share-{}.spool", std::process::id());
    let f = FileSink::create_spool(&path);
    let _ = std::fs::remove_file(&path);
    f
}

/// The connection of a download made a second time (no room for a spool): it takes exactly the length the
/// first making counted and said in Content-Length, and fails past it; the caller checks it got all of it.
struct ExactSink<'a> {
    to: &'a mut dyn Sink,
    left: u64,
}
impl Sink for ExactSink<'_> {
    fn put(&mut self, b: &[u8]) -> bool {
        if b.len() as u64 > self.left {
            return false; // (the file changed between the makings: never more than the length said)
        }
        self.left -= b.len() as u64;
        self.to.put(b)
    }
}

/// Answers with a file made by `make` into the sink it is given, without ever holding it whole in
/// memory: the child makes it into a spool file (one page of the PDF, one entry of the zip in memory
/// at a time) and sends that with its length; with no room for a spool it makes the file twice, a
/// first time to count it and a second time into the connection, which must give exactly that many
/// bytes (a notebook saved between the two makings fails the download, never answers it with another
/// length). A file past 4 GiB fails: its length is not said on the 32-bit Kindle. Outside a render child it
/// is made only when the fork failed (start_renders' export_here): then into a Buf, answered as every answer
/// is. Anywhere else in the UI process it is refused: every export route is heavy, so one asked for here is a
/// request classified otherwise than it was routed. `make` is told whether this is the first making of the
/// file (the one that reports the pages made).
fn respond_made(ctype: &str, name: Option<&[u8]>, make: &mut dyn FnMut(&mut dyn Sink, bool) -> i32) {
    if !with(|s| s.child_response) {
        if !with(|s| s.export_here) {
            qlog!("httpd: an export was asked for outside a render child; refused");
            return respond_text(500, tr("export failed"));
        }
        let mut b = Buf::default();
        let rc = make(&mut BufSink(&mut b), true);
        if rc == 0 {
            respond(200, ctype, &b, name);
        } else {
            respond_text(500, tr("export failed"));
        }
        buf_free(&mut b);
        return;
    }
    let d = with(|s| s.cl[s.cur].download);
    let head_only = with(|s| s.child_head);
    let mut spool: Option<FileSink> = None;
    let mut len: Option<u64> = None;
    let mut told = false; // whether a making has told the progress
    if let Some(mut sp) = spool_create() {
        told = true;
        let rc = make(&mut sp, true);
        if rc == 0 && !sp.failed() {
            len = Some(sp.len());
            spool = Some(sp);
        } else if !sp.failed() {
            return respond_text(500, tr("export failed")); // (the export itself failed, not the disk)
        }
    }
    if len.is_none() {
        // (no room for the spool: counted, then made again into the connection)
        let mut c = CountSink::default();
        if make(&mut c, !told) != 0 {
            return respond_text(500, tr("export failed"));
        }
        len = Some(c.0);
    }
    let len = len.unwrap_or(0);
    if len > u32::MAX as u64 {
        return respond_text(500, tr("export failed")); // (Content-Length and the progress count in 32 bits)
    }
    let head = response_head(200, ctype, Some(len as usize), name, None, None);
    if let Some(d) = d {
        shared(d).bytes.store(len as u32, SeqCst);
        shared(d).state.store(DL_SENDING, SeqCst);
    }
    let mut ok = !head.err && child_send(&head.data, None);
    if ok && !head_only {
        let mut sock = SocketSink { d, total: 0 };
        ok = match spool {
            Some(sp) => sp.send_all(&mut sock),
            None => {
                let mut exact = ExactSink { to: &mut sock, left: len };
                make(&mut exact, false) == 0 && exact.left == 0
            }
        };
    }
    if let Some(d) = d {
        shared(d).state.store(if ok { DL_DONE } else { DL_FAILED }, SeqCst);
    }
}

/// export_safe_name on bytes, as the C has it (export.rs's takes text, and drops the cut character a
/// long name ends in, where the C keeps its bytes): a download's file name from a name, without the
/// characters a file system or a header would mind.
fn safe_name(in_: &[u8], cap: usize) -> Vec<u8> {
    let mut o: Vec<u8> = Vec::new();
    for &ch in cbytes(in_) {
        if o.len() + 1 >= cap {
            break;
        }
        o.push(if ch < 32 || b"/\\:*?\"<>|".contains(&ch) { b'_' } else { ch });
    }
    // Trim leading/trailing spaces and dots (hidden files, Windows quirks).
    let lead = o.iter().take_while(|&&c| c == b' ' || c == b'.').count();
    o.drain(..lead);
    while o.last().is_some_and(|&c| c == b' ' || c == b'.') {
        o.pop();
    }
    if o.is_empty() {
        o = b"Untitled".to_vec();
        o.truncate(cap.saturating_sub(1));
    }
    o
}

// A plain-text answer. The ones a person can meet in a browser (a link to a notebook since
// deleted, an export that failed) come in the Kindle's language; those only a script or a
// hand-made address gets (bad request, layer is ink, paper or all) stay English.
fn respond_text(code: i32, msg: &str) {
    let mut b = Buf::default();
    buf_printf!(&mut b, "%s\n", msg);
    respond(code, "text/plain; charset=utf-8", &b, None);
    buf_free(&mut b);
}

// Grimoire's pixel bat (bat.h) as an SVG path: a rect for each run of blocks in a row, a block one
// unit, in a BAT_W x BAT_H box.
fn bat_path(b: &mut Buf) {
    for r in 0..BAT_H {
        let row = K_BAT[r as usize].as_bytes();
        for c in 0..BAT_W {
            if row[c as usize] != b'X' || (c > 0 && row[(c - 1) as usize] == b'X') {
                continue;
            }
            let mut n = 1;
            while c + n < BAT_W && row[(c + n) as usize] == b'X' {
                n += 1;
            }
            buf_printf!(b, "M%d %dh%dv1h-%dz", c, r, n, n);
        }
    }
}

// The bat in a page, in the text's color (so it turns with a dark or inverted page), its blocks
// whole design pixels (.bat, below). Decorative: the title beside it says the name.
fn bat_svg(b: &mut Buf) {
    buf_printf!(b, "<svg class=bat viewBox='0 0 %d %d' aria-hidden=true><path d='", BAT_W, BAT_H);
    bat_path(b);
    buf_puts(b, "'/></svg>");
}

// The pages are dark (the Kindle's own pictures in them stay as the Kindle draws them: thumbnails,
// pages, Live view's screen), in the colors of :root, which web/live.css and web/studio.css use too.
// The pages wear the Kindle's style. Classic is its font throughout, Terminess or the one picked in
// Settings > Font, with the browser's own sans-serif, serif or monospace after it (a command line in the
// studio stays in Terminess, 'Grimoire Mono', whatever the font: web/studio.css). Gothic sets titles in
// Jacquard 24 and text in Jersey 10, pixel faces whose outlines sit on a grid of design pixels
// (30 and 75 font units): sized so one design pixel is a whole number of device pixels (--px
// for text, --pxs for small print, --tp/--tp1 for titles, set from the screen's pixel ratio)
// they stay sharp, and bold is the Kindle's overprint, one design pixel to the right.
const K_CSS_COMMON: &str = concat!(
    ":root{--fg:#eee;--bg:#181818;--soft:#555;--quiet:#aaa;--well:#242424;--field:#000;color-scheme:dark}",
    "body{margin:24px;color:var(--fg);background:var(--bg)}",
    "h1{margin:0 0 4px}h2{margin:28px 0 10px;border-bottom:2px solid var(--fg)}",
    "a{color:var(--fg)}.grid{display:flex;flex-wrap:wrap;gap:18px}",
    ".card{width:200px;border:2px solid var(--fg);border-radius:10px;padding:10px}",
    ".card img{width:100%;border:1px solid var(--soft);background:#fff}",
    ".name{margin:6px 0 2px;word-break:break-word}.meta{color:var(--quiet)}",
    ".links a{margin-right:10px}",
    ".pages{display:flex;flex-wrap:wrap;gap:12px}.pages figure{margin:0}",
    ".pages img{width:280px;border:1px solid var(--soft);background:#fff;display:block}.pages figcaption{margin-top:4px}",
    ".big{display:inline-block;border:2px solid var(--fg);border-radius:8px;padding:8px 14px;text-decoration:none;",
    "margin:0 8px 8px 0}",
    ".bat{width:calc(var(--bp,2px)*43);height:calc(var(--bp,2px)*14);fill:currentColor;shape-rendering:crispEdges;",
    "flex:none}h1.brand{display:flex;align-items:center;gap:.35em}"
);
const K_CSS_CLASSIC: &str =
    "h1{font-size:28px}h2{font-size:20px}h1,h2,.name,.big,b,strong{font-weight:bold}.meta{font-size:13px}";
const K_CSS_GOTHIC: &str = concat!(
    ":root{--px:1.5px;--pxs:1px;--tp:1px;--tp1:1.5px;--bp:var(--tp1)}",
    "body{font-family:'Grimoire Text',ui-monospace,monospace;font-size:calc(var(--px)*18.6667);",
    "line-height:calc(var(--px)*20);font-synthesis:none}",
    ".meta{font-size:calc(var(--pxs)*18.6667);line-height:calc(var(--pxs)*20)}",
    "h1,h2{font-family:'Grimoire Title',serif;font-weight:normal}",
    "h1{font-size:calc(var(--tp1)*43);line-height:calc(var(--tp1)*43)}",
    "h2{font-size:calc(var(--tp)*43);line-height:calc(var(--tp)*43)}",
    ".name{font-weight:normal}.big,b,strong{font-weight:normal;text-shadow:var(--px) 0 currentColor}",
    ".na{text-shadow:none}" // (html_esc_bold)
);
// One design pixel per theme size, rounded to whole device pixels (re-run on zoom).
const K_JS_PIXELS: &str = concat!(
    "<script>(function(){function f(){var d=window.devicePixelRatio||1,s=document.documentElement.style;",
    "function k(n,t){s.setProperty(n,Math.max(1,Math.round(t*d))/d+'px')}",
    "k('--px',1.25);k('--pxs',0.9);k('--tp',1);k('--tp1',1.5)}f();addEventListener('resize',f)})()</script>"
);

// The pages are in the Kindle's language (i18n.h): the lang attribute says which.
fn page_head(b: &mut Buf, title: &[u8]) {
    buf_printf!(
        b,
        "<!doctype html><html lang=%s><head><meta charset=utf-8>\
         <meta name=viewport content='width=device-width,initial-scale=1'><title>",
        i18n_current()
    );
    html_esc(b, title);
    buf_printf!(
        b,
        "</title><link rel=icon type=image/svg+xml href='/icon.svg?v=%s'>\
         <link rel=apple-touch-icon href='/apple-touch-icon.png?v=%s'>",
        GRIMOIRE_VERSION,
        GRIMOIRE_VERSION
    );
    let gothic = gothic();
    if gothic {
        buf_puts(b, K_JS_PIXELS);
    }
    // The fonts go out with their licenses (route_font): the style that loads them says where.
    buf_puts(b, "<style>/* The fonts' licenses: /font/licenses.txt */");
    if gothic {
        buf_printf!(
            b,
            "@font-face{font-family:'Grimoire Title';src:url(/font/jacquard24.ttf?v=%s) \
             format('truetype');font-display:swap}@font-face{font-family:'Grimoire Text';\
             src:url(/font/jersey10.ttf?v=%s) format('truetype');font-display:swap}",
            GRIMOIRE_VERSION,
            GRIMOIRE_VERSION
        );
        buf_puts(b, K_CSS_GOTHIC);
    } else {
        let f = family();
        buf_printf!(
            b,
            "@font-face{font-family:'Grimoire Text';src:url(/font/%s?v=%s) \
             format('truetype');font-weight:400;font-display:swap}@font-face{font-family:'Grimoire Text';\
             src:url(/font/%s?v=%s) format('truetype');font-weight:700;font-display:swap}\
             @font-face{font-family:'Grimoire Mono';src:url(/font/terminess.ttf?v=%s) format('truetype');\
             font-display:swap}",
            f.web[0],
            GRIMOIRE_VERSION,
            f.web[1],
            GRIMOIRE_VERSION,
            GRIMOIRE_VERSION
        );
        // (Terminess goes on as the font installed under its Nerd Fonts name, then the system's)
        let fallback = if f.css_generic == "monospace" { "'Terminess Nerd Font',ui-monospace,Menlo,monospace" } else { f.css_generic };
        buf_printf!(b, "body{font-family:'Grimoire Text',%s;font-size:16px}", fallback);
        buf_puts(b, K_CSS_CLASSIC);
    }
    buf_puts(b, K_CSS_COMMON);
    buf_printf!(b, "</style></head><body class=%s>", if gothic { "gothic" } else { "classic" });
}

// The fonts the pages use: the binary's own copies, cached by the browser for a year (the
// version in the URL changes when they could): Gothic's two, and each Classic font's Regular and
// Bold (Terminess's among them). Each goes with its license: licenses.txt beside
// them holds the texts (Terminess's icons are under the Apache License 2.0, whose text must go
// with every copy), and each font's answer names it as its license (a Link header, rel=license).
fn route_font(name: &[u8]) {
    let mut fonts: Vec<(&[u8], &[u8])> = vec![(b"jacquard24.ttf", FONT_JACQUARD24), (b"jersey10.ttf", FONT_JERSEY10)];
    for (i, f) in FONT_FAMILIES.iter().enumerate() {
        fonts.push((f.web[0].as_bytes(), font_family_file(i, false)));
        fonts.push((f.web[1].as_bytes(), font_family_file(i, true)));
    }
    let name = cbytes(name);
    if name == b"licenses.txt" {
        return respond_bytes(200, "text/plain; charset=utf-8", FONT_LICENSES.as_bytes(), None, None, None);
    }
    for (n, data) in fonts {
        if name == n {
            let license = "Link: </font/licenses.txt>; rel=\"license\"\r\n";
            return respond_bytes(200, "font/ttf", data, None, Some("public, max-age=31536000, immutable"), Some(license));
        }
    }
    // TRANSLATORS: a plain-text answer in the browser: an address the share server has nothing at.
    respond_text(404, tr("not found"));
}

fn nb_card(b: &mut Buf, nb: &NotebookInfo) {
    buf_printf!(
        b,
        "<div class=card><a href='/nb/%s'><img loading=lazy src='/nb/%s/thumb.png' alt=''></a>\
         <div class=name>",
        &nb.id,
        &nb.id
    );
    html_esc(b, nb.name.as_bytes());
    let mut when = String::new();
    let mut pages = String::new();
    format_time_short(nb.modified, &mut when, 64);
    // TRANSLATORS: on the share index, under a notebook: its pages, when it last changed and its
    // paper, then links to it as a page of pictures and to the studio (Effects).
    csnprintf!(&mut pages, 64, ng_("%d page", "%d pages", nb.npages() as i64), nb.npages());
    buf_printf!(b, "</div><div class=meta>");
    html_esc(b, pages.as_bytes());
    buf_printf!(b, " &middot; ");
    html_esc(b, when.as_bytes());
    buf_printf!(b, " &middot; ");
    html_esc(b, paper_label(nb.paper).as_bytes());
    buf_printf!(
        b,
        "</div><div class=links><a href='/nb/%s.pdf'>PDF</a><a href='/nb/%s.zip'>ZIP</a><a href='/nb/%s'>",
        &nb.id,
        &nb.id,
        &nb.id
    );
    html_esc(b, c_("share link", "pages").as_bytes());
    buf_printf!(b, "</a><a href='/nb/%s/studio'>", &nb.id);
    html_esc(b, c_("share link", "effects").as_bytes());
    buf_printf!(b, "</a></div></div>");
}

fn download_footer(b: &mut Buf) {
    let words = [
        // TRANSLATORS: PDF download status in Share. {done}/{total} are page counts;
        // {percent} includes the percent sign: sent to the browser, not saved to its disk.
        tr("Preparing PDF..."),
        tr("Preparing PDF: {done} / {total} pages"),
        tr("Sending PDF: {percent}"),
        tr("Sent to your browser. Check Downloads."),
        tr("PDF download failed. Please try again."),
        tr("Download status unavailable. Check your browser's Downloads and the Kindle's Wi-Fi."),
        tr("Dismiss"),
        tr("Waiting for an export slot..."),
    ];
    buf_printf!(b, "<div id=download-status></div><script>window.GRIMOIRE_DOWNLOAD_WORDS=[");
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            buf_printf!(b, ",");
        }
        json_str(b, w.as_bytes());
    }
    buf_printf!(b, "];</script><script>");
    buf_append(b, WEB_DOWNLOAD_JS);
    buf_printf!(b, "</script></body></html>");
}

// The Share page's box to send a PDF to the Kindle (issue #175): web/upload.js makes it from the words and the
// token here, so a browser without JavaScript shows nothing. The token is in this page alone: never logged, never
// stored, a new one each time Share opens (httpd_acquire). With no token (no randomness) there is no box.
fn upload_box(b: &mut Buf) {
    let Some(token) = with(|s| s.token.clone()) else { return };
    buf_printf!(b, "<div id=upload></div><script>window.GRIMOIRE_UPLOAD={\"token\":");
    json_str(b, token.as_bytes());
    buf_printf!(b, ",\"max\":%lld,\"words\":{", crate::upload::UPLOAD_MAX as i64);
    let big = cformat!(tr("PDF too big: over %d MB."), (crate::upload::UPLOAD_MAX >> 20) as i32);
    let sent = cformat!(tr("Copied to %s."), crate::pdfimport::own_folder_shown("import").as_str());
    let quiet_s = crate::upload::limit_ms("QUIET", crate::upload::UPLOAD_QUIET_MS).div_ceil(1000) as i32;
    let mut n = 0;
    // TRANSLATORS: the share index's button (a phone's or a computer's browser) that picks a PDF to send to the
    // Kindle, which asks before it keeps it.
    live_word(b, &mut n, "send", tr("Send a PDF to the Kindle"));
    // TRANSLATORS: the share index, under its Send a PDF button: how much of the PDF has gone ({percent}: "42%").
    live_word(b, &mut n, "sending", tr("Sending PDF: {percent}"));
    // TRANSLATORS: the share index, once the PDF has gone: the Kindle now asks whether to import it.
    live_word(b, &mut n, "confirm", tr("Confirm on the Kindle."));
    // TRANSLATORS: the share index, big under Confirm on the Kindle.: the send's code (%s: four digits, "4821"),
    // which the Kindle shows under its question, so the user can see the question is about this PDF.
    live_word(b, &mut n, "code", tr("Code %s"));
    // (Import on the Kindle: the PDF is in grimoire/import, where the Library's import takes it)
    live_word(b, &mut n, "sent", &sent);
    // TRANSLATORS: the share index, after Cancel on the Kindle, no answer there for two minutes, or a PDF the Kindle
    // did not take; also a toast on the Kindle when its question went without an answer.
    live_word(b, &mut n, "no", tr("Not imported."));
    // TRANSLATORS: the share index, when two PDFs were sent at once (neither is kept).
    live_word(b, &mut n, "busy", tr("Another PDF is being sent. Try again."));
    // TRANSLATORS: the share index, when the page is older than the Share screen now open on the Kindle (or Share
    // was closed): it must be loaded again before it can send.
    live_word(b, &mut n, "reload", tr("Open Share on the Kindle, then reload this page."));
    // TRANSLATORS: the share index, when a PDF is sent within a few seconds of the end of the one before (imported,
    // or Cancel on the Kindle, say): the Kindle takes the next one after that (%d: seconds, 5).
    live_word(b, &mut n, "wait", &cformat!(tr("Wait %d seconds, then send again."), quiet_s));
    live_word(b, &mut n, "big", &big);
    live_word(b, &mut n, "full", tr("Couldn't import PDF. Is the storage full?"));
    buf_printf!(b, "}};</script><script>");
    script_bare(b, WEB_UPLOAD_JS);
    buf_printf!(b, "</script>");
}

fn upload_audio_box(b: &mut Buf) { // fork: Sessions
    let Some(token) = with(|s| s.token.clone()) else { return }; // fork: Sessions
    buf_printf!(b, "<div id=upload-audio></div><script>window.GRIMOIRE_UPLOAD_AUDIO={\"token\":"); // fork: Sessions
    json_str(b, token.as_bytes()); // fork: Sessions
    buf_printf!(b, ",\"max\":%lld,\"words\":{", crate::upload::AUDIO_UPLOAD_MAX as i64); // fork: Sessions
    // TRANSLATORS: the share index status when the chosen recording exceeds the size cap (%d: 128 MB). Room: one browser status line.
    let big = cformat!(tr("Recording too big: over %d MB."), (crate::upload::AUDIO_UPLOAD_MAX >> 20) as i32); // fork: Sessions
    let quiet_s = crate::upload::limit_ms("QUIET", crate::upload::UPLOAD_QUIET_MS).div_ceil(1000) as i32; // fork: Sessions
    let mut n = 0; // fork: Sessions
    // TRANSLATORS: the share index button in a phone's browser to send a voice recording to the Kindle.
    live_word(b, &mut n, "send", tr("Send a recording to the Kindle")); // fork: Sessions
    // TRANSLATORS: the share index progress line while uploading a voice recording ({percent}: "42%").
    live_word(b, &mut n, "sending", tr("Sending recording: {percent}")); // fork: Sessions
    live_word(b, &mut n, "confirm", tr("Confirm on the Kindle.")); // fork: Sessions
    live_word(b, &mut n, "code", tr("Code %s")); // fork: Sessions
    // TRANSLATORS: the share index status after the owner taps Attach on the Kindle.
    live_word(b, &mut n, "sent", tr("Attached to the session.")); // fork: Sessions
    // TRANSLATORS: the share index status when a recording upload was cancelled or failed.
    live_word(b, &mut n, "no", tr("Not attached.")); // fork: Sessions
    // TRANSLATORS: the share index status when another upload is already active on the Kindle.
    live_word(b, &mut n, "busy", tr("Another upload is being sent. Try again.")); // fork: Sessions
    // TRANSLATORS: the share index status when no finished ink session exists to attach the recording to.
    live_word(b, &mut n, "nosess", tr("No finished session on the Kindle.")); // fork: Sessions
    live_word(b, &mut n, "reload", tr("Open Share on the Kindle, then reload this page.")); // fork: Sessions
    live_word(b, &mut n, "wait", &cformat!(tr("Wait %d seconds, then send again."), quiet_s)); // fork: Sessions
    live_word(b, &mut n, "big", &big); // fork: Sessions
    // TRANSLATORS: the share index status when storage is too full to keep the uploaded recording.
    live_word(b, &mut n, "full", tr("Couldn't attach recording. Is the storage full?")); // fork: Sessions
    // TRANSLATORS: the share index status when the chosen file is not a valid m4a or mp3 recording.
    live_word(b, &mut n, "bad", tr("Not a supported recording (m4a or mp3).")); // fork: Sessions
    buf_printf!(b, "}};</script><script>"); // fork: Sessions
    script_bare(b, WEB_UPLOAD_AUDIO_JS); // fork: Sessions
    buf_printf!(b, "</script>"); // fork: Sessions
} // fork: Sessions

/// A script as a page carries it: without its comment lines, its blank lines and its indents (the file keeps them for
/// its readers; a comment there is always on a line of its own).
fn script_bare(b: &mut Buf, src: &[u8]) {
    for line in src.split(|&c| c == b'\n') {
        let t = line.trim_ascii();
        if !t.is_empty() && !t.starts_with(b"//") {
            buf_append(b, t);
            buf_append(b, b"\n");
        }
    }
}

/// The share index (issue #386): the folders as cards, each opening its own page (route_folder_page),
/// then the notebooks in no folder. One page with every notebook in it grew without end.
fn route_index() {
    let mut nbs: Vec<NotebookInfo> = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    store_list(&mut nbs);
    store_list_folders_from(&nbs, &mut folders);
    let n = nbs.len() as i32;
    let mut b = Buf::default();
    page_head(&mut b, b"Grimoire");
    let mut line = String::new();
    // TRANSLATORS: the share index, the page a browser opens at the Share screen's address.
    csnprintf!(&mut line, 160, ng_("%d notebook on your Kindle", "%d notebooks on your Kindle", n as i64), n);
    buf_puts(&mut b, "<h1 class=brand>");
    bat_svg(&mut b);
    buf_puts(&mut b, "Grimoire</h1><p class=meta>");
    html_esc(&mut b, line.as_bytes());
    buf_printf!(&mut b, "</p><p><a class=big href='/all.zip'>");
    // TRANSLATORS: the share index's big link to a zip of every notebook.
    html_esc_bold(&mut b, tr("Download everything (zip)").as_bytes());
    buf_printf!(&mut b, "</a></p>");
    upload_box(&mut b);
    upload_audio_box(&mut b); // fork: Sessions
    if !folders.is_empty() {
        buf_printf!(&mut b, "<h2>");
        html_esc(&mut b, tr("Folders").as_bytes());
        buf_printf!(&mut b, "</h2><div class=grid>");
        for folder in &folders {
            folder_card(&mut b, folder, &nbs);
        }
        buf_printf!(&mut b, "</div>");
    }
    if nbs.iter().any(|nb| nb.folder.as_bytes().is_empty()) {
        buf_printf!(&mut b, "<h2>");
        // TRANSLATORS: the share index's heading over the notebooks in no folder.
        html_esc(&mut b, tr("Library").as_bytes());
        buf_printf!(&mut b, "</h2><div class=grid>");
        for nb in nbs.iter().filter(|nb| nb.folder.as_bytes().is_empty()) {
            nb_card(&mut b, nb);
        }
        buf_printf!(&mut b, "</div>");
    }
    index_tail(&mut b);
}

/// A folder on the share index: its newest notebook's thumbnail, its name and how many notebooks it
/// has, opening the folder's page; and its zip.
fn folder_card(b: &mut Buf, folder: &str, nbs: &[NotebookInfo]) {
    let inside = || nbs.iter().filter(|nb| nb.folder.as_bytes() == folder.as_bytes());
    let count = inside().count() as i32;
    buf_printf!(b, "<div class=card><a href='/folder/");
    url_esc(b, folder.as_bytes());
    buf_printf!(b, "/'>");
    if let Some(newest) = inside().max_by_key(|nb| nb.modified) {
        buf_printf!(b, "<img loading=lazy src='/nb/%s/thumb.png' alt=''>", &newest.id);
    }
    buf_printf!(b, "<div class=name>");
    html_esc(b, folder.as_bytes());
    buf_printf!(b, "</div></a><div class=meta>");
    if count == 0 {
        // TRANSLATORS: on the share index, under a folder with no notebooks.
        html_esc(b, c_("folder", "empty").as_bytes());
    } else {
        let mut many = String::new();
        csnprintf!(&mut many, 64, ng_("%d notebook", "%d notebooks", count as i64), count);
        html_esc(b, many.as_bytes());
    }
    buf_printf!(b, "</div><div class=links><a href='/folder/");
    url_esc(b, folder.as_bytes());
    buf_printf!(b, ".zip'>ZIP</a></div></div>");
}

/// One folder's page (issue #386): a way back to the index, the folder's name and zip, its
/// notebooks. A folder there is not answers 404.
fn route_folder_page(folder: &[u8]) {
    let mut nbs: Vec<NotebookInfo> = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    store_list(&mut nbs);
    store_list_folders_from(&nbs, &mut folders);
    let Some(folder) = folders.iter().find(|f| f.as_bytes() == folder) else {
        return respond_text(404, tr("not found"));
    };
    let mut b = Buf::default();
    page_head(&mut b, folder.as_bytes());
    buf_printf!(&mut b, "<p><a href='/'>&larr; ");
    html_esc(&mut b, tr("Back").as_bytes());
    buf_printf!(&mut b, "</a></p><h2>");
    html_esc(&mut b, folder.as_bytes());
    buf_printf!(&mut b, " <a class=meta href='/folder/");
    url_esc(&mut b, folder.as_bytes());
    buf_printf!(&mut b, ".zip'>(zip)</a></h2><div class=grid>");
    let mut count = 0;
    for nb in nbs.iter().filter(|nb| nb.folder.as_bytes() == folder.as_bytes()) {
        nb_card(&mut b, nb);
        count += 1;
    }
    if count == 0 {
        buf_printf!(&mut b, "<p class=meta>");
        html_esc(&mut b, c_("folder", "empty").as_bytes());
        buf_printf!(&mut b, "</p>");
    }
    buf_printf!(&mut b, "</div>");
    index_tail(&mut b);
}

/// The index's and a folder page's end: the version, the download footer, and the answer.
fn index_tail(b: &mut Buf) {
    buf_printf!(b, "<p class=meta style='margin-top:40px'>Grimoire %s</p>", GRIMOIRE_VERSION);
    download_footer(b);
    respond(200, "text/html; charset=utf-8", b, None);
    buf_free(b);
}

/// strtol(s, &end, 10) of a C string: the C `long` is wider here than on the Kindle, and the one
/// caller clamps what it gets, so saturating at the i64 range reads the same.
fn strtol10(s: &[u8]) -> i64 {
    let s = cbytes(s);
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((s[i] - b'0') as i64);
        i += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

fn route_notebook_html(nb: &NotebookInfo, query: &[u8]) {
    let wanted: i64 = match query_get(query, "p", 32) {
        Some(value) => strtol10(&value),
        None => 1,
    };
    let npages = nb.npages();
    let mut current: i32 = if wanted < 1 {
        1
    } else if wanted > npages as i64 {
        npages
    } else {
        wanted as i32
    };
    if current < 1 {
        current = 1;
    }
    let mut b = Buf::default();
    page_head(&mut b, nb.name.as_bytes());
    buf_printf!(
        &mut b,
        "<nav aria-label='Pages' style='position:sticky;top:0;background:var(--bg,#fff);padding:12px;z-index:1'>\
         <form method=get style='display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:12px'>"
    );
    if current > 1 {
        buf_printf!(&mut b, "<a class=big href='?p=%d' rel=prev>&larr;</a>", current - 1);
    }
    buf_printf!(&mut b, "<label for=page-number>");
    html_esc(&mut b, tr("Page").as_bytes());
    buf_printf!(
        &mut b,
        "</label><input id=page-number name=p type=number inputmode=numeric min=1 max=%d value=%d \
         style='width:6ch;font:inherit;padding:8px;text-align:center' required onchange='this.form.submit()'><span>/ %d</span><button type=submit>",
        npages,
        current,
        npages
    );
    html_esc(&mut b, tr("Go").as_bytes());
    buf_printf!(&mut b, "</button>");
    if current < npages {
        buf_printf!(&mut b, "<a class=big href='?p=%d' rel=next>&rarr;</a>", current + 1);
    }
    buf_printf!(&mut b, "</form></nav>");
    buf_printf!(&mut b, "<p><a href='/'>&larr; ");
    // TRANSLATORS: a notebook's share page: back to the index, then its downloads (the zip holds
    // the PDF, a PNG of each page and the notebook's own files), the studio, and its pages.
    html_esc(&mut b, tr("all notebooks").as_bytes());
    buf_printf!(&mut b, "</a></p><h1>");
    html_esc(&mut b, nb.name.as_bytes());
    buf_printf!(&mut b, "</h1><p><a class=big href='/nb/%s.pdf'>PDF</a><a class=big href='/nb/%s.zip'>", &nb.id, &nb.id);
    html_esc_bold(&mut b, tr("ZIP (PDF + PNG pages + raw)").as_bytes());
    buf_printf!(&mut b, "</a><a class=big href='/nb/%s/studio'>", &nb.id);
    html_esc_bold(&mut b, tr("Effects (transparent, colors, gradients, filters)").as_bytes());
    buf_printf!(&mut b, "</a></p>");
    buf_printf!(
        &mut b,
        "<figure style='margin:16px 0;text-align:center'><a href='/nb/%s/%d.png'>\
         <img style='max-width:100%%;height:auto' src='/nb/%s/%d.png?f=2' alt='",
        &nb.id,
        current,
        &nb.id,
        current
    );
    let mut page_label = String::new();
    csnprintf!(&mut page_label, 64, tr("Page %d"), current);
    html_esc(&mut b, page_label.as_bytes());
    buf_printf!(&mut b, "'></a><figcaption>");
    html_esc(&mut b, page_label.as_bytes());
    buf_printf!(&mut b, " &middot; <a href='/nb/%s/studio?p=%d'>", &nb.id, current);
    html_esc(&mut b, c_("share link", "effects").as_bytes());
    buf_printf!(&mut b, "</a></figcaption></figure>");
    download_footer(&mut b);
    respond(200, "text/html; charset=utf-8", &b, None);
    buf_free(&mut b);
}

// The studio's words in the language in use (window.GRIMOIRE_L10N), from the catalog's context
// "studio" (make l10n puts web/studio.js's there): {"English": "translation"}, through json_str
// (safe inside the script). A plural comes in its form for the notebook's page count, the one
// count the studio words (studio.js, tPages). English: {}, and studio.js keeps its own words.
// (The walk's callback is a closure over the buffer, the count and the pages.)

// The studio: the page's controls, the notebook as JSON, and web/studio.{css,js} inline. The
// browser does the image work from /nb/<id>/<n>.png?layer=ink|paper.
fn route_studio(nb: &NotebookInfo) {
    let mut b = Buf::default();
    page_head(&mut b, nb.name.as_bytes());
    buf_printf!(&mut b, "<p><a href='/nb/%s'>&larr; ", &nb.id);
    html_esc(&mut b, nb.name.as_bytes());
    buf_printf!(&mut b, "</a></p><h1>");
    html_esc(&mut b, nb.name.as_bytes());
    buf_printf!(&mut b, "</h1><div id=studio><p class=meta>");
    // TRANSLATORS: the studio's page while its script starts, or in a browser without JavaScript.
    html_esc(&mut b, tr("Loading the studio...").as_bytes());
    buf_printf!(&mut b, "</p></div><noscript><p>");
    html_esc(&mut b, tr("The studio needs JavaScript.").as_bytes());
    buf_printf!(&mut b, "</p></noscript><script>window.GRIMOIRE_NB={\"id\":");
    json_str(&mut b, nb.id.as_bytes());
    buf_printf!(&mut b, ",\"name\":");
    json_str(&mut b, nb.name.as_bytes());
    buf_printf!(&mut b, ",\"pages\":%d,\"dpi\":%.0f,\"version\":", nb.npages(), dpi());
    json_str(&mut b, GRIMOIRE_VERSION.as_bytes());
    buf_printf!(&mut b, "};window.GRIMOIRE_L10N={");
    let pages = nb.npages() as i64;
    let mut n = 0;
    let walked = i18n_walk(i18n_current(), &mut |e: &I18nEntry| {
        if e.ctx.as_bytes() != b"studio" {
            return;
        }
        let s = match e.id_plural {
            Some(plural) => i18n_getnc("studio", e.id, plural, pages),
            // (a word without a translation is still the studio's own, unless it names the device and
            // the device has another name: i18n.rs, the device's name)
            None if e.str.is_empty() => Some(i18n_named(e.id)).filter(|named| *named != e.id).unwrap_or(""),
            None => i18n_named(e.str),
        };
        if s.is_empty() {
            return;
        }
        if n > 0 {
            buf_printf!(&mut b, ",");
        }
        n += 1;
        json_str(&mut b, e.id.as_bytes());
        buf_printf!(&mut b, ":");
        json_str(&mut b, s.as_bytes());
    });
    if walked < 0 {
        // English has no catalog and the studio keeps its own words. The ones that name the device
        // go to it all the same where the device has another name, read from any catalog's list.
        i18n_walk_first(&mut |e: &I18nEntry| {
            if e.ctx.as_bytes() != b"studio" || e.id_plural.is_some() {
                return;
            }
            let named = i18n_named(e.id);
            if named == e.id {
                return;
            }
            if n > 0 {
                buf_printf!(&mut b, ",");
            }
            n += 1;
            json_str(&mut b, e.id.as_bytes());
            buf_printf!(&mut b, ":");
            json_str(&mut b, named.as_bytes());
        });
    }
    buf_printf!(&mut b, "};</script><style>");
    buf_append(&mut b, WEB_STUDIO_CSS);
    buf_printf!(&mut b, "</style><script>");
    buf_append(&mut b, WEB_STUDIO_JS);
    buf_printf!(&mut b, "</script></body></html>");
    respond(200, "text/html; charset=utf-8", &b, None);
    buf_free(&mut b);
}

fn route_list_json() {
    let mut nbs: Vec<NotebookInfo> = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    store_list(&mut nbs);
    store_list_folders_from(&nbs, &mut folders);
    let mut b = Buf::default();
    buf_printf!(&mut b, "{\"device\":\"Grimoire\",\"version\":");
    json_str(&mut b, GRIMOIRE_VERSION.as_bytes());
    buf_printf!(&mut b, ",\"notebooks\":[");
    for (i, nb) in nbs.iter().enumerate() {
        buf_printf!(&mut b, "%s{\"id\":", if i > 0 { "," } else { "" });
        json_str(&mut b, nb.id.as_bytes());
        buf_printf!(&mut b, ",\"name\":");
        json_str(&mut b, nb.name.as_bytes());
        buf_printf!(&mut b, ",\"folder\":");
        json_str(&mut b, nb.folder.as_bytes());
        buf_printf!(&mut b, ",\"pages\":%d,\"paper\":", nb.npages());
        json_str(&mut b, paper_name(nb.paper).as_bytes());
        buf_printf!(
            &mut b,
            ",\"modified\":%lld,\"pdf\":\"/nb/%s.pdf\",\"zip\":\"/nb/%s.zip\",\"pngs\":[",
            nb.modified,
            &nb.id,
            &nb.id
        );
        for p in 0..nb.npages() {
            buf_printf!(&mut b, "%s\"/nb/%s/%d.png\"", if p > 0 { "," } else { "" }, &nb.id, p + 1);
        }
        buf_printf!(&mut b, "]}");
    }
    buf_printf!(&mut b, "],\"folders\":[");
    for (f, folder) in folders.iter().enumerate() {
        if f > 0 {
            buf_printf!(&mut b, ",");
        }
        json_str(&mut b, folder.as_bytes());
    }
    buf_printf!(&mut b, "]}\n");
    respond(200, "application/json", &b, None);
    buf_free(&mut b);
}

// ---- Live view ----

// A request header's value (the first line naming it), or None. (None too for a value of cap
// bytes or more.)
fn header_get(req: &[u8], name: &str, cap: usize) -> Option<Vec<u8>> {
    let name = name.as_bytes();
    let nl = name.len();
    let req = cbytes(req);
    let mut from = 0;
    while let Some(k) = req[from..].iter().position(|&b| b == b'\n') {
        let mut h = &req[from + k + 1..];
        from += k + 1;
        if h.len() < nl || !h[..nl].eq_ignore_ascii_case(name) || h.get(nl) != Some(&b':') {
            continue;
        }
        h = &h[nl + 1..];
        while !h.is_empty() && (h[0] == b' ' || h[0] == b'\t') {
            h = &h[1..];
        }
        let n = h.iter().position(|&b| b == b'\r' || b == b'\n').unwrap_or(h.len());
        if n >= cap {
            return None;
        }
        return Some(h[..n].to_vec());
    }
    None
}

/// The request's Cookie header, as text (a NUL ends the C string; what is not UTF-8 cannot be a token anyway).
fn cookie_header() -> Option<String> {
    header_get(&cur_req(), "Cookie", 1024).map(|c| String::from_utf8_lossy(cbytes(&c)).into_owned())
}

/// The scopes of the request's Share session: a browser that paired with a code from Share's card (pair.rs).
fn share_scopes() -> u32 {
    cookie_header().map_or(0, |c| pair_cookie_scopes(&c))
}

/// The scopes of the request's session: Share's, or PAIR_LIVE for the link's Live view session from the address it
/// was opened for.
fn session_scopes() -> u32 {
    let share = share_scopes();
    if share != 0 {
        return share;
    }
    if link_live_here() { PAIR_LIVE } else { 0 }
}

/// Whether the request carries the link's Live view token, from the address it was issued to. A token read off the
/// network is no use from another machine. Its first use is noted (an unused token goes after LINK_LIVE_FIRST_MS).
fn link_live_here() -> bool {
    let Some(cookie) = cookie_header() else { return false };
    let Some(tok) = cookie_token(cookie.as_bytes()) else { return false };
    let ip = peer_ipv4(cur_fd());
    with(|s| {
        s.link_live.as_mut().is_some_and(|l| {
            // (every byte compared, as pair.rs compares tokens)
            let same = l.token.iter().zip(tok).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0;
            let here = same & (ip == Some(l.ip));
            l.used |= here;
            here
        })
    })
}

/// A Live view token for paired computer `peer`'s session `tag` (linkhttp's live/start), bound to the address that
/// asked for it; it replaces another computer's, whose viewers stop. False (no token) when the connection has no
/// address or no random bytes could be had.
pub(super) fn link_live_open(peer: crate::link::PeerId, tag: crate::link::SessionTag, tok: &mut String) -> bool {
    tok.clear();
    let Some(ip) = peer_ipv4(cur_fd()) else { return false };
    let mut bytes = [0u8; PAIR_TOKEN_LEN / 2];
    if !crate::util::random_fill(&mut bytes) {
        return false;
    }
    let hex = b"0123456789abcdef";
    let mut token = [0u8; PAIR_TOKEN_LEN];
    for (i, b) in bytes.iter().enumerate() {
        token[i * 2] = hex[(b >> 4) as usize];
        token[i * 2 + 1] = hex[(b & 15) as usize];
    }
    crate::linkwire::wipe(&mut bytes);
    tok.push_str(std::str::from_utf8(&token).unwrap_or(""));
    // (one computer watches through the link at a time: another's token goes, and its viewers with it)
    if with(|s| s.link_live.as_ref().is_some_and(|l| l.peer != peer || l.tag != tag)) {
        link_live_end(None);
    }
    with(|s| s.link_live = Some(LinkLive { token, ip, peer, tag, issued: now_ms(), used: false }));
    true
}

/// The link's Live view token goes, and every viewer admitted with it stops: computer `peer`'s (None: whoever's).
pub(super) fn link_live_end(peer: Option<crate::link::PeerId>) {
    let gone = with(|s| {
        if s.link_live.as_ref().is_some_and(|l| peer.is_none_or(|p| p == l.peer)) {
            if let Some(mut l) = s.link_live.take() {
                crate::linkwire::wipe(&mut l.token);
            }
            return true;
        }
        false
    });
    // (its viewers too: each owns its connection and never asks about the token again)
    let id = peer.map(|p| crate::linkwire::hex(&p.0));
    let ended = crate::live::live_end_link_viewers(id.as_deref());
    if gone || ended > 0 {
        qlog!("link: the link's Live view ended (%d viewer(s) stopped)", ended);
    }
}

/// The link's Live view token goes, and its viewers with it: the Kindle goes to sleep, the link stops the Live view it
/// started (app.rs), or Stop on Share's Live view card (share.rs). Share's Live view and its viewers go on.
pub fn httpd_link_live_end() {
    link_live_end(None);
}

/// The session token of a Cookie value pair_cookie_scopes took (so exactly one, of PAIR_TOKEN_LEN bytes), read as
/// it reads it.
fn cookie_token(cookie: &[u8]) -> Option<&[u8]> {
    let blank = |b: &u8| *b == b' ' || *b == b'\t';
    cookie.split(|&b| b == b';').find_map(|part| {
        let start = part.iter().position(|b| !blank(b)).unwrap_or(part.len());
        let v = part[start..].strip_prefix(PAIR_COOKIE_NAME.as_bytes())?.strip_prefix(b"=")?;
        let end = v.iter().rposition(|b| !blank(b)).map_or(0, |i| i + 1);
        (end == PAIR_TOKEN_LEN).then_some(&v[..end])
    })
}

fn now_s() -> i64 {
    (now_ms() / 1000) as i64
}

fn redirect(to: &str, cookie: Option<&str>) {
    let mut hdr = String::new();
    csnprintf!(
        &mut hdr,
        256,
        "Location: %s\r\n%s%s%s",
        to,
        if cookie.is_some() { "Set-Cookie: " } else { "" },
        cookie.unwrap_or(""),
        if cookie.is_some() { "\r\n" } else { "" }
    );
    respond_bytes(302, "text/plain; charset=utf-8", &[], None, None, Some(&hdr));
}

fn live_word(b: &mut Buf, n: &mut i32, key: &str, text: &str) {
    buf_printf!(b, "%s\"%s\":", if *n > 0 { "," } else { "" }, key);
    *n += 1;
    json_str(b, text.as_bytes());
}

// The page: the code form until this browser has paired, then the viewer (web/live.{css,js}).
fn route_live_page(query: &[u8]) {
    let mut b = Buf::default();
    // TRANSLATORS: Live view's name: the Kindle's screen watched in a computer's browser. The
    // browser page's title, and the pairing card's on the Kindle.
    page_head(&mut b, tr("Live view").as_bytes());
    if session_scopes() & PAIR_LIVE != 0 {
        buf_printf!(&mut b, "<div id=live><p class=meta>");
        // TRANSLATORS: Live view's page in the browser while its script starts.
        html_esc(&mut b, tr("Connecting...").as_bytes());
        buf_printf!(&mut b, "</p></div><noscript><p>");
        // TRANSLATORS: Live view's page in a browser without JavaScript.
        html_esc(&mut b, tr("Live view needs JavaScript.").as_bytes());
        buf_printf!(&mut b, "</p></noscript><script>window.GRIMOIRE_LIVE_WORDS={");
        let mut n = 0;
        // TRANSLATORS: Live view's status in the browser, and its buttons (the browser's own words
        // for these are fine: they are not on the Kindle).
        live_word(&mut b, &mut n, "connecting", tr("Connecting..."));
        live_word(&mut b, &mut n, "reconnecting", tr("Reconnecting..."));
        live_word(&mut b, &mut n, "live", tr("Live"));
        live_word(&mut b, &mut n, "asleep", tr("The Kindle is asleep"));
        live_word(&mut b, &mut n, "pairing", tr("Pairing on the Kindle..."));
        live_word(&mut b, &mut n, "ended", tr("Live view is off on the Kindle"));
        live_word(&mut b, &mut n, "fit", tr("Fit"));
        live_word(&mut b, &mut n, "actual", tr("Actual size"));
        live_word(&mut b, &mut n, "clear", tr("Transparent paper"));
        // TRANSLATORS: Live view's switch in the browser: the picture white on black. It follows
        // Invert colors on the Kindle until it is switched; then "As on the Kindle" goes back to that.
        live_word(&mut b, &mut n, "invert", tr("Invert colors"));
        live_word(&mut b, &mut n, "follow", tr("As on the Kindle"));
        // TRANSLATORS: Live view's slider in the browser: the picture's light from white to warm,
        // following the Kindle's front light warmth until it is moved ("As on the Kindle" again).
        live_word(&mut b, &mut n, "warmth", tr("Warmth"));
        // TRANSLATORS: Live view's slider in the browser, under Warmth: the picture's light from dim
        // to full, this browser's own (the Kindle's light is unchanged). About 12 characters.
        live_word(&mut b, &mut n, "brightness", tr("Brightness"));
        // TRANSLATORS: Live view's switch in the browser: where the Kindle's pen is, drawn over the
        // picture (a dot, see-through while it hovers over the screen, solid while it touches), in
        // recordings too.
        live_word(&mut b, &mut n, "pen", tr("Show pen"));
        // TRANSLATORS: Live view's controls in the browser for the pen's dot: its color (a few named
        // ones, and any other from the browser's color picker) and its size.
        live_word(&mut b, &mut n, "dotColor", tr("Pen dot color"));
        live_word(&mut b, &mut n, "dotRed", tr("Red"));
        live_word(&mut b, &mut n, "dotBlue", tr("Blue"));
        live_word(&mut b, &mut n, "dotGreen", tr("Green"));
        live_word(&mut b, &mut n, "dotOrange", tr("Orange"));
        live_word(&mut b, &mut n, "dotPurple", tr("Purple"));
        live_word(&mut b, &mut n, "dotCustom", tr("Other color"));
        live_word(&mut b, &mut n, "dotSize", tr("Pen dot size"));
        // TRANSLATORS: the pen dot's sizes in Live view's browser page.
        live_word(&mut b, &mut n, "small", tr("Small"));
        live_word(&mut b, &mut n, "medium", tr("Medium"));
        live_word(&mut b, &mut n, "large", tr("Large"));
        // TRANSLATORS: Live view's switches in the browser: the notebook's toolbar, and the clock and
        // battery corner, each drawn over the page in the browser or not (the Kindle is unchanged).
        live_word(&mut b, &mut n, "toolbar", tr("Show toolbar"));
        live_word(&mut b, &mut n, "statusCorner", tr("Show clock and battery"));
        // TRANSLATORS: Live view's button in the browser that fits the page to the window and tucks the
        // controls away, for drawing on the Kindle while looking at the computer; M is its key.
        live_word(&mut b, &mut n, "monitor", tr("Monitor mode (M)"));
        // TRANSLATORS: Live view's button in the browser that shows or hides its latency readout.
        live_word(&mut b, &mut n, "latency", tr("Latency"));
        // TRANSLATORS: the latency readout: how late the pen's quick line shows in the browser, from
        // when the Kindle read the pen to when the browser draws it.
        live_word(&mut b, &mut n, "sampleAge", tr("Pen age at paint"));
        // TRANSLATORS: the latency readout: how late Grimoire's exact image of the page (the real ink
        // that replaces the quick line) shows in the browser, from when the Kindle read the pen.
        live_word(&mut b, &mut n, "tileAge", tr("Page image age at paint"));
        // TRANSLATORS: the latency readout's three numbers for each line: the median, the 90th
        // percentile and the largest of the latest measurements.
        live_word(&mut b, &mut n, "stats", tr("p50 / p90 / max"));
        // TRANSLATORS: the latency readout: how far off its times may be, the Kindle's clock and the
        // computer's being compared over the network.
        live_word(&mut b, &mut n, "clockError", tr("Clock uncertainty"));
        // TRANSLATORS: the latency readout: how long the browser holds the pen's samples back so that
        // a burst of them draws as a smooth line instead of a jump.
        live_word(&mut b, &mut n, "playout", tr("Playout delay"));
        live_word(&mut b, &mut n, "record", tr("Record"));
        // TRANSLATORS: Live view's Record button where the browser can make no MP4 at all (WebM is the
        // other video format), and its tooltip saying why.
        live_word(&mut b, &mut n, "recordWebm", tr("Record (WebM)"));
        // TRANSLATORS: Live view's Record button where the browser records an MP4.
        live_word(&mut b, &mut n, "recordMp4", tr("Record (MP4)"));
        live_word(&mut b, &mut n, "webmBrowser", tr("This browser cannot record MP4, so the video is WebM."));
        live_word(&mut b, &mut n, "stop", tr("Stop recording"));
        live_word(&mut b, &mut n, "full", tr("Full screen"));
        // TRANSLATORS: Live view's button in the browser where it has no picture in picture: the
        // screen in a separate window of its own.
        live_word(&mut b, &mut n, "pip", tr("Pop out"));
        live_word(&mut b, &mut n, "popoutActive", tr("Live view is open in another window. Keep this tab open."));
        live_word(&mut b, &mut n, "popoutReturn", tr("Bring Live view back"));
        live_word(&mut b, &mut n, "keys", tr("Keys"));
        live_word(&mut b, &mut n, "keysHint", tr("Shortcuts control Grimoire while this page has focus. Edit live-keys.ini, then restart Live view."));
        live_word(&mut b, &mut n, "keysEmpty", tr("No Live view keys are assigned."));
        live_word(&mut b, &mut n, "keysError", tr("Could not send keys. Release the keys and try again."));
        // TRANSLATORS: Live view's controls in the browser: a slim bar of icon buttons beside the
        // page (its name for screen readers), and the panel of view settings it opens, in groups.
        live_word(&mut b, &mut n, "controls", tr("Live view controls"));
        live_word(&mut b, &mut n, "settings", tr("View settings"));
        live_word(&mut b, &mut n, "picture", tr("Picture"));
        live_word(&mut b, &mut n, "penGroup", tr("Pen"));
        live_word(&mut b, &mut n, "overPage", tr("Over the page"));
        live_word(&mut b, &mut n, "diagnostics", tr("Diagnostics"));
        // TRANSLATORS: Live view's size control in the browser: Fit (the whole page in the window,
        // the existing word), the page's width, percentages of the Kindle's own pixels, and smaller
        // or larger by a step.
        live_word(&mut b, &mut n, "size", tr("Size"));
        live_word(&mut b, &mut n, "fitWidth", tr("Fit width"));
        live_word(&mut b, &mut n, "smaller", tr("Smaller"));
        live_word(&mut b, &mut n, "larger", tr("Larger"));
        // TRANSLATORS: Live view's button in the browser: the page in a small window that floats over
        // the computer's other windows (the browser's own name for it is fine). Pop out is the same
        // where the browser has no such window.
        live_word(&mut b, &mut n, "pictureInPicture", tr("Picture in picture"));
        // TRANSLATORS: Live view in Firefox without picture in picture of its own: the page shows as a
        // video, and Firefox floats it from its own button or its right-click menu.
        live_word(&mut b, &mut n, "pipFirefoxHint", tr("Point at the picture and click Firefox's Picture-in-Picture button, or right-click it and choose Picture-in-Picture."));
        // TRANSLATORS: Live view's help in the browser on how to get the sharpest picture in picture,
        // which browsers give only to pages they treat as secure (the Kindle's page is plain HTTP).
        // %s is this page's address. about:config, dom.securecontext.allowlist, chrome://flags,
        // edge://flags, brave://flags and "Insecure origins treated as secure" are the browsers' own
        // names: keep them as they are.
        live_word(&mut b, &mut n, "pipHelp", tr("For the sharpest picture in picture, let your browser treat this address as secure:"));
        live_word(&mut b, &mut n, "pipFirefoxHelp", tr("Firefox: open about:config, add %s to dom.securecontext.allowlist (separate several with commas), then reload this page."));
        live_word(&mut b, &mut n, "pipChromeHelp", tr("Chrome, Edge, Brave or Arc: open chrome://flags (edge://flags, brave://flags), find \"Insecure origins treated as secure\", add %s, enable it and relaunch the browser."));
        live_word(&mut b, &mut n, "pipSafariHelp", tr("Safari floats a video of the page instead, which works on this address as it is."));
        live_word(&mut b, &mut n, "old", tr("This browser cannot show Live view."));
        buf_printf!(&mut b, "};</script><template id=live-bat>");
        bat_svg(&mut b);
        buf_printf!(&mut b, "</template><style>");
        buf_append(&mut b, WEB_LIVE_CSS);
        buf_printf!(&mut b, "</style><script>");
        buf_append(&mut b, WEB_LIVE_JS);
        buf_printf!(&mut b, "</script></body></html>");
        respond(200, "text/html; charset=utf-8", &b, None);
        buf_free(&mut b);
        return;
    }
    let e = query_get(query, "e", 16).unwrap_or_default();
    buf_printf!(&mut b, "<style>");
    buf_append(&mut b, WEB_LIVE_CSS);
    buf_printf!(&mut b, "</style><h1 class=brand>");
    bat_svg(&mut b);
    html_esc(&mut b, tr("Live view").as_bytes());
    buf_printf!(&mut b, "</h1>");
    if owners() & HTTPD_LIVE == 0 {
        buf_printf!(&mut b, "<p>");
        // TRANSLATORS: Live view's page while it is off on the Kindle.
        html_esc(&mut b, tr("Live view is off. On the Kindle, open Share and tap Live view.").as_bytes());
        buf_printf!(&mut b, "</p></body></html>");
        respond(200, "text/html; charset=utf-8", &b, None);
        buf_free(&mut b);
        return;
    }
    buf_printf!(&mut b, "<form class=code action='/live/pair' method=get><p><label>");
    // TRANSLATORS: Live view's code form in the browser: the six digits the Kindle shows.
    html_esc(&mut b, tr("Type the code shown on the Kindle:").as_bytes());
    buf_printf!(
        &mut b,
        "<br><input name=code inputmode=numeric autocomplete=one-time-code maxlength=7 required \
         autofocus></label><button>"
    );
    // TRANSLATORS: the code form's button: start watching the Kindle's screen.
    html_esc(&mut b, tr("Watch").as_bytes());
    buf_printf!(&mut b, "</button></p>");
    if e == b"wrong" || e == b"locked" {
        buf_printf!(&mut b, "<p class=err role=alert>");
        html_esc(
            &mut b,
            if e == b"wrong" {
                // TRANSLATORS: the code form after a wrong code, and after five (the Kindle shows a new one).
                tr("That code is not the one on the Kindle.")
            } else {
                tr("Too many tries. Wait 30 seconds, then type the new code.")
            }
            .as_bytes(),
        );
        buf_printf!(&mut b, "</p>");
    }
    buf_printf!(&mut b, "</form></body></html>");
    respond(200, "text/html; charset=utf-8", &b, None);
    buf_free(&mut b);
}

// Bodyless POST, with the event in a bounded non-simple header. Cross-origin scripts need a
// preflight, which this server refuses. Never accept a key on GET/HEAD or a form's simple POST.
fn route_live_key(req: &[u8]) {
    if !host_ok(req) { return respond_text(400, "bad host"); }
    if owners() & HTTPD_LIVE == 0 || !live_on() { return respond_text(404, "live view is off"); }
    if session_scopes() & PAIR_LIVE == 0 { return respond_text(401, "pair first"); }
    // (the link's session is for watching: Live view's keys are for a browser that paired with Share's code)
    if share_scopes() & PAIR_LIVE == 0 { return respond_text(403, "watch only"); }
    if header_get(req, "Transfer-Encoding", 64).is_some()
        || header_get(req, "Content-Length", 32).is_some_and(|v| v != b"0") {
        return respond_text(400, "no body allowed");
    }
    let Some(event) = header_get(req, "X-Grimoire-Key", 32) else { return respond_text(400, "key header required") };
    let Some(values) = parse_live_key(&event) else { return respond_text(400, "bad key") };
    let cookie = header_get(req, "Cookie", 1024).unwrap_or_default();
    let rc = with(|s| s.live_keys.submit(String::from_utf8_lossy(&cookie).into_owned(), values[0], values[1], values[2], now_ms()));
    respond_text(rc, if rc == 200 { "ok" } else { "key refused" });
}
fn parse_live_key(event: &[u8]) -> Option<[i32; 3]> {
    let text = std::str::from_utf8(event).ok()?;
    let mut parts = text.split(',');
    let mut values = [0; 3];
    for value in &mut values {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) { return None; }
        *value = part.parse().ok()?;
    }
    if parts.next().is_some() { return None; }
    Some(values)
}

fn route_live(path: &[u8], query: &[u8]) {
    if path == b"/live" || path == b"/live/" {
        return route_live_page(query);
    }
    if owners() & HTTPD_LIVE == 0 {
        return respond_text(404, tr("not found"));
    }
    if path == b"/live/pair" {
        // The code as typed (spaces dropped: "482 913"), or the QR code's token.
        let cred = match query_get(query, "code", 48) {
            Some(c) => c,
            None => query_get(query, "t", 48).unwrap_or_default(),
        };
        let mut clean: Vec<u8> = Vec::new(); // char clean[48]
        for &p in cbytes(&cred) {
            if clean.len() + 1 >= 48 {
                break;
            }
            if p != b' ' && p != b'-' {
                clean.push(p);
            }
        }
        let mut tok = String::new();
        let mut cookie = String::new();
        // (the credential is compared as bytes against digits and hex, and the text a lossy
        // conversion would make of a stray byte matches neither)
        let rc = pair_redeem(&String::from_utf8_lossy(&clean), now_s(), &mut tok);
        if rc == PAIR_OK && pair_cookie_header(&tok, &mut cookie, 128) == 0 {
            with(|s| s.live_pairings += 1);
            qlog!("live: a browser paired");
            return redirect("/live", Some(&cookie));
        }
        qlog!("live: a pairing was refused (%s)", if rc == PAIR_LOCKED { "locked" } else { "wrong code" });
        return redirect(if rc == PAIR_LOCKED { "/live?e=locked" } else { "/live?e=wrong" }, None);
    }
    if path == b"/live/keys" {
        if session_scopes() & PAIR_LIVE == 0 { return respond_text(401, "pair first"); }
        // (the link's session watches only: no keys to show it)
        let map = if share_scopes() & PAIR_LIVE != 0 { with(|s| s.live_keys.map.clone()) } else { Default::default() };
        let mut b = Buf::default();
        buf_puts(&mut b, "[");
        for (i, key) in map.bindings.iter().take(map.count as usize).enumerate() {
            buf_printf!(&mut b, "%s{\"code\":%d,\"mods\":%d,\"key\":", if i == 0 { "" } else { "," }, key.code, key.mods);
            json_str(&mut b, live_key_name(key.code).as_bytes());
            buf_puts(&mut b, ",\"action\":");
            json_str(&mut b, shortcut_action_name(key.action).unwrap_or("").as_bytes());
            buf_puts(&mut b, ",\"label\":");
            json_str(&mut b, crate::actions::action_label(key.action).as_bytes());
            buf_puts(&mut b, "}");
        }
        buf_puts(&mut b, "]");
        respond(200, "application/json", &b, None);
        return;
    }
    if path == b"/live/key" { return respond_text(405, "POST only"); }
    if path == b"/live/time" {
        if session_scopes() & PAIR_LIVE == 0 {
            return respond_text(401, "pair first");
        }
        let mut b = Buf::default();
        buf_printf!(&mut b, "{\"ms\":%u}", now_ms());
        respond(200, "application/json", &b, None);
        buf_free(&mut b);
        return;
    }
    if path == b"/live/stream" || path == b"/live/pen" {
        if session_scopes() & PAIR_LIVE == 0 {
            return respond_text(401, "pair first");
        }
        if with(|s| s.head || s.child_response) {
            return respond_text(400, "GET only");
        }
        if !live_on() {
            return respond_text(503, "live view is off");
        }
        // (who let it in: Share's session, else the link's, whose computer's viewers go when its session does)
        let link = if share_scopes() & PAIR_LIVE != 0 { None } else { with(|s| s.link_live.as_ref().map(|l| crate::linkwire::hex(&l.peer.0))) };
        let taken = if path == b"/live/pen" { live_take_pen_viewer(cur_fd(), link.as_deref()) } else { live_take_viewer(cur_fd(), link.as_deref()) };
        if !taken {
            // TRANSLATORS: Live view's answer to a third computer (two can watch at once).
            return respond_text(503, tr("Two computers are watching already."));
        }
        qlog!("live: a viewer started (%d watching)", live_viewers());
        client_close(with(|s| s.cur)); // the viewer child owns the connection now
        return;
    }
    respond_text(404, tr("not found"));
}

// The browser's icon for the pages: the bat in a square, black, or light where the browser is dark.
fn route_icon_svg() {
    let mut b = Buf::default();
    buf_printf!(
        &mut b,
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 %g %d %d' shape-rendering='crispEdges'>\
         <style>path{fill:#111}@media (prefers-color-scheme:dark){path{fill:#eee}}</style><path d='",
        -((BAT_W - BAT_H) as f64) / 2.0,
        BAT_W,
        BAT_W
    );
    bat_path(&mut b);
    buf_puts(&mut b, "'/></svg>");
    respond_bytes(200, "image/svg+xml", &b.data, None, Some("public, max-age=31536000, immutable"), None);
    buf_free(&mut b);
}

/// stbi_write_png_to_mem on one gray plane: the PNG's bytes.
fn png_to_mem(c: &Canvas) -> Option<Vec<u8>> {
    let mut len: libc::c_int = 0;
    // SAFETY: px holds h rows of stride bytes (canvas_init makes w * h with stride w), which stb
    // reads for w x h one-component pixels; len receives the size of the block it returns.
    let p = unsafe { crate::ffi_stb::stbi_write_png_to_mem(c.px.as_ptr(), c.stride, c.w, c.h, 1, &mut len) };
    if p.is_null() {
        return None;
    }
    // SAFETY: p points at len bytes that stb wrote; they are copied out and the block, which stb
    // took from the C library's malloc, is freed once.
    let png = unsafe { std::slice::from_raw_parts(p, len as usize).to_vec() };
    // SAFETY: see above; nothing uses p after this.
    unsafe { libc::free(p as *mut libc::c_void) };
    Some(png)
}

// The icon a phone keeps for the pages (an iPhone's home screen or bookmarks): the bat in blocks of
// 4 px, black on white, 180 px square.
fn route_touch_icon() {
    const S: i32 = 180;
    const K: i32 = 4;
    let mut c = Canvas::default();
    if canvas_init(&mut c, S, S) != 0 {
        return respond_text(500, "no memory");
    }
    draw_bat(&mut c, (S - BAT_W * K) / 2, (S - BAT_H * K) / 2, K);
    let png = png_to_mem(&c);
    canvas_free(&mut c);
    let Some(png) = png else { return respond_text(500, "encode failed") };
    respond_bytes(200, "image/png", &png, None, Some("public, max-age=31536000, immutable"), None);
}

/// sscanf(s, "/%d.png%n", &page, &end) as the Kindle's libc (musl) does it: Some((page, end)) when
/// the whole format matched (the C also wants one conversion and a nonzero end). %d skips white
/// space, takes a sign and decimal digits, and stores the low 32 bits of what it read.
fn scan_page_png(s: &[u8]) -> Option<(i32, usize)> {
    let s = cbytes(s);
    if s.first() != Some(&b'/') {
        return None;
    }
    let mut i = 1;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let start = i;
    let mut v: u64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((s[i] - b'0') as u64);
        i += 1;
    }
    if i == start || !s[i..].starts_with(b".png") {
        return None;
    }
    let page = if neg { (v as u32).wrapping_neg() } else { v as u32 } as i32;
    Some((page, i + 4))
}

/// atoi(s)
fn atoi(s: &[u8]) -> i32 {
    strtol10(s).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// The answer to a target as target_read read it: its path decoded once, as heavy classified it.
fn route(t: &Target) {
    // strlcpy_q(query, q + 1, sizeof query)
    let query = t.query[..t.query.len().min(127)].to_vec();
    let path = &t.path[..];
    if contains(path, b"..") {
        return respond_text(400, "bad path");
    }
    if path.starts_with(b"/live") && (path.len() == 5 || path[5] == b'/') {
        return route_live(path, &query);
    }
    if path.starts_with(b"/font/") {
        return route_font(&path[6..]);
    }
    if path == b"/icon.svg" {
        return route_icon_svg();
    }
    if path == b"/apple-touch-icon.png" || path == b"/apple-touch-icon-precomposed.png" {
        return route_touch_icon();
    }
    if owners() & HTTPD_SHARE == 0 {
        // TRANSLATORS: the answer in a browser to a download (or the notebooks' page) while only Live view
        // keeps the server up: the Share screen must be open for those.
        return respond_text(403, tr("Open Share on the Kindle to download."));
    }
    if path == b"/" || path == b"/index.html" {
        return route_index();
    }
    if path == b"/api/list.json" {
        return route_list_json();
    }
    if path.starts_with(b"/api/download/") {
        let Some(d) = download_find(&path[14..]) else { return respond_text(404, "unknown download") };
        let mut b = Buf::default();
        let sh = shared(d);
        buf_printf!(
            &mut b,
            "{\"state\":%u,\"pages\":%u,\"total\":%u,\"sent\":%u,\"bytes\":%u}",
            sh.state.load(SeqCst),
            sh.pages.load(SeqCst),
            sh.total.load(SeqCst),
            sh.sent.load(SeqCst),
            sh.bytes.load(SeqCst)
        );
        respond(200, "application/json", &b, None);
        buf_free(&mut b);
        return;
    }
    if path == b"/all.zip" {
        respond_made("application/zip", Some(b"Grimoire.zip"), &mut |sink, _| export_folder_zip_to("", dpi(), sink));
        return;
    }
    if path.starts_with(b"/folder/") {
        // char folder[STORE_NAME_LEN + 8]: the longest folder name, and ".zip" after it
        let rest = &path[8..];
        let folder = &rest[..rest.len().min(STORE_NAME_LEN + 8 - 1)];
        let l = folder.len();
        if l < 5 || &folder[l - 4..] != b".zip" {
            let name = rest.strip_suffix(b"/").unwrap_or(rest);
            if name.is_empty() || name.len() >= STORE_NAME_LEN {
                return respond_text(404, tr("not found"));
            }
            return route_folder_page(name);
        }
        let folder = &folder[..l - 4];
        if l - 4 >= STORE_NAME_LEN {
            return respond_text(404, tr("not found")); // longer than any folder
        }
        let mut fname = safe_name(folder, STORE_NAME_LEN);
        fname.extend_from_slice(b".zip");
        fname.truncate(STORE_NAME_LEN + 8 - 1);
        // (the folders there are are text: one that is not matches none)
        let folder = String::from_utf8_lossy(folder).into_owned();
        respond_made("application/zip", Some(&fname), &mut |sink, _| export_folder_zip_to(&folder, dpi(), sink));
        return;
    }
    if !path.starts_with(b"/nb/") {
        return respond_text(404, tr("not found"));
    }
    // /nb/<id>[.pdf|.zip|/<n>.png[?layer=ink|paper]|/thumb.png|/studio]
    let mut rest = &path[4..];
    let il = rest.iter().position(|&b| b == b'.' || b == b'/').unwrap_or(rest.len());
    if il == 0 || il >= STORE_ID_LEN {
        return respond_text(404, tr("not found"));
    }
    let id = String::from_utf8_lossy(&rest[..il]).into_owned();
    rest = &rest[il..];
    let mut nb = Box::<NotebookInfo>::default();
    if store_load_info(&id, &mut nb) != 0 {
        return respond_text(404, tr("no such notebook"));
    }
    let nb = &*nb;
    let safe = safe_name(nb.name.as_bytes(), STORE_NAME_LEN);
    let fname: Vec<u8>;
    let mut b = Buf::default();
    let dpi = dpi();
    if rest.is_empty() || rest == b"/" {
        route_notebook_html(nb, &query);
    } else if rest == b"/studio" {
        route_studio(nb);
    } else if rest == b".pdf" {
        fname = [&safe[..], b".pdf"].concat();
        let d = with(|s| s.cl[s.cur].download);
        // (the page count is told by the first making of the file: a second one, when there was no room for
        // a spool, would count it over)
        respond_made("application/pdf", Some(&fname), &mut |sink, first| {
            let mut told = |done: i32, total: i32| download_pages(done, total, d);
            export_notebook_pdf_to(nb, dpi, sink, PdfCacheMode::Read, if first { Some(&mut told) } else { None })
        });
    } else if rest == b".zip" {
        fname = [&safe[..], b".zip"].concat();
        respond_made("application/zip", Some(&fname), &mut |sink, _| export_notebook_zip_to(nb, dpi, sink));
    } else if rest == b"/thumb.png" {
        let mut t = Canvas::default();
        if store_load_thumb(nb.id.as_str(), &mut t) == 0 {
            let png = png_to_mem(&t);
            canvas_free(&mut t);
            if let Some(png) = png {
                buf_append(&mut b, &png);
                respond(200, "image/png", &b, None);
            } else {
                respond_text(500, "encode failed");
            }
        } else if export_page_png(nb, 0, dpi, &mut b) == 0 {
            respond(200, "image/png", &b, None); // no thumbnail yet: first page at full size
        } else {
            respond_text(404, "no thumbnail");
        }
    } else if let Some((page, _)) = scan_page_png(rest).filter(|&(p, end)| end == rest.len() && p >= 1 && p <= nb.npages()) {
        // ?layer=ink: the strokes alone on white; ?layer=paper: the empty page; ?f=2..8: shrunk
        // f times (previews). For the studio, headers carry the full page size, the paper kind
        // and, for the ink, the box it covers at full size.
        let layer = query_get(&query, "layer", 16).unwrap_or_else(|| b"all".to_vec());
        let fs = query_get(&query, "f", 8).unwrap_or_else(|| b"1".to_vec());
        let layers = if layer == b"ink" {
            PAGE_LAYER_INK
        } else if layer == b"paper" {
            PAGE_LAYER_PAPER
        } else if layer == b"all" {
            PAGE_LAYER_ALL
        } else {
            0
        };
        let f = atoi(&fs);
        let mut pr = PageRender::default();
        if layers == 0 || !(1..=8).contains(&f) {
            respond_text(400, "layer is ink, paper or all; f is 1 to 8");
        } else if export_page_png_ex(nb, page - 1, dpi, layers, f, Some(&mut pr), &mut b) == 0 {
            let mut hdr = String::new();
            let n = csnprintf!(&mut hdr, 160, "X-Page-Size: %dx%d\r\nX-Paper: %u\r\n", pr.w, pr.h, pr.paper);
            if layers == PAGE_LAYER_INK && n > 0 && (n as usize) < 160 {
                let mut more = String::new();
                let room = 160 - n as usize;
                if rect_is_empty(pr.ink) {
                    csnprintf!(&mut more, room, "X-Ink-Box: none\r\n");
                } else {
                    csnprintf!(&mut more, room, "X-Ink-Box: %d,%d,%d,%d\r\n", pr.ink.x, pr.ink.y, pr.ink.w, pr.ink.h);
                }
                hdr.push_str(&more);
            }
            respond_bytes(200, "image/png", &b.data, None, None, Some(&hdr));
        } else {
            respond_text(500, tr("export failed"));
        }
    } else {
        respond_text(404, tr("not found"));
    }
    buf_free(&mut b);
}

// ---- Link to a paired computer (link.rs; its /link routes are linkhttp.rs's) ----

/// The IPv4 address at the other end of connection `fd` (the server listens on IPv4 only), None when it has none.
fn peer_ipv4(fd: i32) -> Option<Ipv4Addr> {
    // SAFETY: sockaddr_in is plain data; all zeros is a valid value of it.
    let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: getpeername writes at most `len` bytes into the local sa, and the length it wrote into len.
    let r = unsafe { libc::getpeername(fd, &mut sa as *mut libc::sockaddr_in as *mut libc::sockaddr, &mut len) };
    if r != 0 || i32::from(sa.sin_family) != libc::AF_INET {
        return None;
    }
    Some(Ipv4Addr::from(u32::from_be(sa.sin_addr.s_addr)))
}

// The Host header must name the Kindle by address (or be absent). A page on another site that
// rebinds its own hostname to the Kindle's address sends that hostname, and is refused.
fn host_ok(req: &[u8]) -> bool {
    let req = cbytes(req);
    let mut from = 0;
    while let Some(k) = req[from..].iter().position(|&b| b == b'\n') {
        let mut h = &req[from + k + 1..];
        from += k + 1;
        if h.len() < 5 || !h[..5].eq_ignore_ascii_case(b"Host:") {
            continue;
        }
        h = &h[5..];
        while !h.is_empty() && (h[0] == b' ' || h[0] == b'\t') {
            h = &h[1..];
        }
        let n = h.iter().position(|&b| b == b'\r' || b == b'\n').unwrap_or(h.len());
        if n == 0 || n >= 128 {
            return false;
        }
        let host = cbytes(&h[..n]);
        if host.first() == Some(&b'[') {
            return true; // IPv6 literal
        }
        let host = match host.iter().position(|&b| b == b':') {
            Some(colon) => &host[..colon],
            None => host,
        };
        if host == b"localhost" {
            return true;
        }
        return inet_pton4(host);
    }
    true
}

// ---- Send a PDF from the Share page (issue #175) ----
//
// One upload at a time, only while Share keeps the server. The request is held to upload.rs's rules in this order:
// Share open, the Host header (host_ok), the Origin and Sec-Fetch-Site headers (same_origin), the page's token
// (same_token), a Content-Length (no chunked body) of at least five bytes and at most UPLOAD_MAX, no more bytes with
// the head than that, no other upload under way (a second one ends the first: neither is kept), none ended moments ago
// (UPLOAD_QUIET_MS, after an Import too), and room for it above the storage's floor. Nothing of the head past these
// headers, and nothing of the body but its first five bytes, is looked at before the user's yes: the body goes into the
// one temporary file (upload::Part) as it comes, unread; once it is all in, the Kindle asks (the Share screen,
// httpd_upload_question), the reply's head and the send's code (upload::new_code) go to the browser, and the reply's
// last line waits for the user's answer. Import renames the file into import/ (Part::commit); every other way out drops
// the Part, which removes the file: Cancel, no answer in UPLOAD_ASK_MS, a body that stalls for UPLOAD_STALL_MS or is
// not whole after UPLOAD_BODY_MS, a browser that hangs up, Share left, sleep, a second upload, the server stopping. The
// log says what came and how it ended, never the name, the token or the code.

/// Every value of a header in a request's head, as header_get reads the first (its name in any case, then a colon;
/// the spaces and tabs before the value left out; the value to its line's end), however long.
fn header_all<'a>(head: &'a [u8], name: &str) -> Vec<&'a [u8]> {
    let name = name.as_bytes();
    let mut out = Vec::new();
    for line in head.split(|&b| b == b'\n').skip(1) {
        if line.len() > name.len() && line[..name.len()].eq_ignore_ascii_case(name) && line[name.len()] == b':' {
            let v = &line[name.len() + 1..];
            let v = &v[v.iter().position(|&b| b != b' ' && b != b'\t').unwrap_or(v.len())..];
            out.push(&v[..v.iter().position(|&b| b == b'\r').unwrap_or(v.len())]);
        }
    }
    out
}

/// A header the upload's rules read: Ok(None) when it is absent, Ok(its value) when it is there once and shorter than
/// cap, Err when it is there more than once or too long to read (so it is refused, never read as absent).
fn header_one(head: &[u8], name: &str, cap: usize) -> Result<Option<Vec<u8>>, ()> {
    match header_all(head, name).as_slice() {
        [] => Ok(None),
        [v] if v.len() < cap => Ok(Some(v.to_vec())),
        _ => Err(()),
    }
}

/// The length of a request's head with its blank line: what follows is the body's first bytes.
fn head_len(req: &[u8]) -> Option<usize> {
    let crlf = req.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, i + 4));
    let lf = req.windows(2).position(|w| w == b"\n\n").map(|i| (i, i + 2));
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a.1 } else { b.1 }),
        (a, b) => a.or(b).map(|x| x.1),
    }
}

fn upload_state() -> UploadState {
    with(|s| s.upload.st)
}

/// The upload under way is a paired computer's PDF (/link/v2/push/body), not one from the Share page.
fn upload_is_link() -> bool {
    with(|s| s.upload.st != UploadState::None && s.upload.link.is_some())
}

/// The upload forgotten without a yes, its temporary file removed (its Part drops), its connection left as it is;
/// no new one is taken for UPLOAD_QUIET_MS (Import's yes forgets it in httpd_upload_answer, with the same quiet time).
fn upload_drop() {
    with(|s| {
        s.upload = Upload { serial: s.upload.serial, ..Upload::default() };
        s.quiet_from = Some(now_ms());
    });
}

/// A short plain answer on connection c, sent from the next poll on (its stall timer starts now); with `drain`, what
/// the browser still sends is read and dropped after it for a while (Draining), so that the browser reads it.
fn upload_reply(c: usize, code: i32, msg: &str, drain: bool) {
    with(|s| s.cur = c);
    respond_text(code, msg);
    with(|s| {
        s.cl[c].drain = drain;
        s.cl[c].t0 = now_ms();
    });
}

/// The upload request on connection c refused, before or while its body comes: the log says why (never a name).
fn upload_refuse(c: usize, code: i32, msg: &str, why: &str) {
    qlog!("httpd: an upload was refused (%s)", why);
    upload_reply(c, code, msg, body_unread(c));
}

/// Whether connection c's request said a body longer than what came with its head (or a body of no stated length):
/// only then is what follows an early answer read and dropped (Draining); a request whose body is all in closes once
/// its answer is out, and holds no slot meanwhile.
fn body_unread(c: usize) -> bool {
    with(|s| {
        let raw = &s.cl[c].req[..s.cl[c].reqlen];
        let Some(hl) = head_len(raw) else { return true };
        let head = &raw[..hl];
        if !header_all(head, "Transfer-Encoding").is_empty() {
            return true;
        }
        match header_one(head, "Content-Length", 32) {
            Ok(None) => false,
            Ok(Some(v)) => crate::upload::body_length(Some(&v)).is_none_or(|n| n > (raw.len() - hl) as u64),
            Err(()) => true,
        }
    })
}

/// `POST /upload` on connection c: its head checked, then its temporary file made and the body's first bytes (those
/// read with the head) taken.
fn route_upload(c: usize) {
    use crate::fsview::fsview_room_for;
    use crate::upload::*;
    let raw = with(|s| s.cl[c].req[..s.cl[c].reqlen].to_vec());
    let Some(hl) = head_len(&raw) else { return upload_refuse(c, 400, "bad request", "a head without its end") };
    // (headers are looked for in the head alone: a line of the body is never one)
    let head = &raw[..hl];
    // (each header the rules read is there once, and short enough to read; one there twice or too long is refused,
    // never read as absent)
    let one = |name: &str, cap: usize| header_one(head, name, cap);
    if owners() & HTTPD_SHARE == 0 {
        return upload_refuse(c, 403, "share is closed", "Share is closed");
    }
    if !host_ok(head) {
        return upload_refuse(c, 400, tr("use the address shown on the Kindle"), "another host");
    }
    let Ok(host) = one("Host", 128) else { return upload_refuse(c, 400, "bad request", "a Host header twice") };
    let (Ok(origin), Ok(site)) = (one("Origin", 256), one("Sec-Fetch-Site", 32)) else {
        return upload_refuse(c, 403, "another site", "an Origin or Sec-Fetch-Site header twice or too long");
    };
    if !same_origin(origin.as_deref(), host.as_deref(), site.as_deref()) {
        return upload_refuse(c, 403, "another site", "another site");
    }
    let page = with(|s| s.token.clone()).unwrap_or_default();
    match one("X-Grimoire-Token", 64) {
        Ok(None) => return upload_refuse(c, 401, "token required", "no token"),
        Ok(Some(t)) if same_token(&t, page.as_bytes()) => {}
        _ => return upload_refuse(c, 401, "wrong token", "a wrong token"),
    }
    if !header_all(head, "Transfer-Encoding").is_empty() {
        return upload_refuse(c, 411, "length required", "a chunked body");
    }
    let Ok(length) = one("Content-Length", 32) else { return upload_refuse(c, 400, "bad request", "a Content-Length twice or too long") };
    let Some(len) = body_length(length.as_deref()) else { return upload_refuse(c, 411, "length required", "no length") };
    if len < PDF_MAGIC.len() as u64 {
        return upload_refuse(c, 415, "not a PDF", "too short for a PDF");
    }
    if len > UPLOAD_MAX {
        return upload_refuse(c, 413, "too big", "too big");
    }
    if (raw.len() - hl) as u64 > len {
        // (a connection sends exactly the length it said: more is refused, as it is once the body is in)
        return upload_refuse(c, 400, "more than its length", "more bytes than its length");
    }
    if upload_is_link() || crate::link::push_pending() {
        // (a paired computer's PDF is asked about, accepted or coming in: this one waits its turn, and that one goes
        // on)
        return upload_refuse(c, 409, "another PDF is being sent", "a paired computer's PDF was under way");
    }
    if upload_state() != UploadState::None {
        // (two sends at once: both end, and neither is kept)
        upload_end(UploadEnd::Another);
        return upload_refuse(c, 409, "another PDF is being sent", "a second upload came while one was under way");
    }
    let quiet = limit_ms("QUIET", UPLOAD_QUIET_MS);
    // (a paired computer's PDF that ended without a body, declined, expired or cancelled, counts as a send that ended)
    if with(|s| s.quiet_from).is_some_and(|t| ms_since(now_ms(), t) < quiet as i32) || crate::link::push_ended_within(now_ms(), quiet) {
        // (a send ended moments ago, Import or not: its question is seen to go before another can come)
        return upload_refuse(c, 503, "wait a few seconds", "too soon after the last one ended");
    }
    if !free_bytes().is_some_and(|free| fsview_room_for(free, len)) {
        return upload_refuse(c, 507, "no room", "no room: the storage would keep less than 100 MB");
    }
    let Some(code) = new_code() else { return upload_refuse(c, 500, "could not store it", "no randomness") };
    let part = match Part::create() {
        Ok(p) => p,
        Err(e) => return upload_refuse(c, 500, "could not store it", &strerror(e)),
    };
    let name = upload_name(header_get(head, "X-Grimoire-Name", 1024).as_deref());
    let now = now_ms();
    with(|s| {
        let serial = s.upload.serial;
        s.upload = Upload { st: UploadState::Receiving, client: c, part: Some(part), want: len, name, t0: now, last: now, serial, code, ..Upload::default() };
        s.cl[c].st = ClientState::Body;
    });
    qlog!("httpd: an upload of %u KB is coming in", (len >> 10) as u32);
    if raw.len() > hl {
        body_take(c, &raw[hl..]);
    }
}

fn route_upload_audio(c: usize) { // fork: Sessions
    use crate::fsview::fsview_room_for; // fork: Sessions
    use crate::session_attach::{audio_upload_name, header_i32, header_i64}; // fork: Sessions
    use crate::upload::*; // fork: Sessions
    let raw = with(|s| s.cl[c].req[..s.cl[c].reqlen].to_vec()); // fork: Sessions
    let Some(hl) = head_len(&raw) else { return upload_refuse(c, 400, "bad request", "a head without its end") }; // fork: Sessions
    let head = &raw[..hl]; // fork: Sessions
    let one = |name: &str, cap: usize| header_one(head, name, cap); // fork: Sessions
    if owners() & HTTPD_SHARE == 0 { // fork: Sessions
        return upload_refuse(c, 403, "share is closed", "Share is closed"); // fork: Sessions
    } // fork: Sessions
    if !host_ok(head) { // fork: Sessions
        return upload_refuse(c, 400, tr("use the address shown on the Kindle"), "another host"); // fork: Sessions
    } // fork: Sessions
    let Ok(host) = one("Host", 128) else { return upload_refuse(c, 400, "bad request", "a Host header twice") }; // fork: Sessions
    let (Ok(origin), Ok(site)) = (one("Origin", 256), one("Sec-Fetch-Site", 32)) else { // fork: Sessions
        return upload_refuse(c, 403, "another site", "an Origin or Sec-Fetch-Site header twice or too long"); // fork: Sessions
    }; // fork: Sessions
    if !same_origin(origin.as_deref(), host.as_deref(), site.as_deref()) { // fork: Sessions
        return upload_refuse(c, 403, "another site", "another site"); // fork: Sessions
    } // fork: Sessions
    let page = with(|s| s.token.clone()).unwrap_or_default(); // fork: Sessions
    match one("X-Grimoire-Token", 64) { // fork: Sessions
        Ok(None) => return upload_refuse(c, 401, "token required", "no token"), // fork: Sessions
        Ok(Some(t)) if same_token(&t, page.as_bytes()) => {} // fork: Sessions
        _ => return upload_refuse(c, 401, "wrong token", "a wrong token"), // fork: Sessions
    } // fork: Sessions
    if !header_all(head, "Transfer-Encoding").is_empty() { // fork: Sessions
        return upload_refuse(c, 411, "length required", "a chunked body"); // fork: Sessions
    } // fork: Sessions
    let Ok(length) = one("Content-Length", 32) else { return upload_refuse(c, 400, "bad request", "a Content-Length twice or too long") }; // fork: Sessions
    let Some(len) = body_length(length.as_deref()) else { return upload_refuse(c, 411, "length required", "no length") }; // fork: Sessions
    if len < AUDIO_MAGIC_LEN as u64 { // fork: Sessions
        return upload_refuse(c, 415, "not a recording", "too short for a recording"); // fork: Sessions
    } // fork: Sessions
    if len > AUDIO_UPLOAD_MAX { // fork: Sessions
        return upload_refuse(c, 413, "too big", "too big"); // fork: Sessions
    } // fork: Sessions
    if (raw.len() - hl) as u64 > len { // fork: Sessions
        return upload_refuse(c, 400, "more than its length", "more bytes than its length"); // fork: Sessions
    } // fork: Sessions
    let Ok(pnow_h) = one("X-Grimoire-Phone-Now", 32) else { return upload_refuse(c, 400, "bad request", "bad phone clock header") }; // fork: Sessions
    let Some(phone_now_ms) = header_i64(pnow_h.as_deref()) else { return upload_refuse(c, 400, "bad request", "missing phone clock header") }; // fork: Sessions
    let Ok(lmod_h) = one("X-Grimoire-Last-Modified", 32) else { return upload_refuse(c, 400, "bad request", "bad last-modified header") }; // fork: Sessions
    let Some(last_modified_ms) = header_i64(lmod_h.as_deref()) else { return upload_refuse(c, 400, "bad request", "missing last-modified header") }; // fork: Sessions
    let tz_offset_min = match one("X-Grimoire-Phone-Tz", 16) { // fork: Sessions
        Ok(None) => 0, // fork: Sessions
        Ok(Some(v)) => match header_i32(Some(&v)) { // fork: Sessions
            Some(tz) => tz, // fork: Sessions
            None => return upload_refuse(c, 400, "bad request", "bad phone tz header"), // fork: Sessions
        }, // fork: Sessions
        Err(()) => return upload_refuse(c, 400, "bad request", "phone tz header twice or too long"), // fork: Sessions
    }; // fork: Sessions
    let clock = crate::session_align::UploadClock { // fork: Sessions
        phone_now_ms, // fork: Sessions
        kindle_boot_ms: crate::session::boot_ms(), // fork: Sessions
        kindle_real_ms: crate::session::real_ms(), // fork: Sessions
        boot_id: crate::session::boot_id(), // fork: Sessions
    }; // fork: Sessions
    if upload_is_link() || crate::link::push_pending() { // fork: Sessions
        return upload_refuse(c, 409, "another upload is being sent", "a paired computer's PDF was under way"); // fork: Sessions
    } // fork: Sessions
    if upload_state() != UploadState::None { // fork: Sessions
        upload_end(UploadEnd::Another); // fork: Sessions
        return upload_refuse(c, 409, "another upload is being sent", "a second upload came while one was under way"); // fork: Sessions
    } // fork: Sessions
    let quiet = limit_ms("QUIET", UPLOAD_QUIET_MS); // fork: Sessions
    if with(|s| s.quiet_from).is_some_and(|t| ms_since(now_ms(), t) < quiet as i32) || crate::link::push_ended_within(now_ms(), quiet) { // fork: Sessions
        return upload_refuse(c, 503, "wait a few seconds", "too soon after the last one ended"); // fork: Sessions
    } // fork: Sessions
    if !crate::session_attach::has_candidate_session() { // fork: Sessions
        return upload_refuse(c, 409, "no session to attach to", "no finished session found"); // fork: Sessions
    } // fork: Sessions
    if !free_bytes().is_some_and(|free| fsview_room_for(free, len)) { // fork: Sessions
        return upload_refuse(c, 507, "no room", "no room: the storage would keep less than 100 MB"); // fork: Sessions
    } // fork: Sessions
    let Some(code) = new_code() else { return upload_refuse(c, 500, "could not store it", "no randomness") }; // fork: Sessions
    let part = match Part::create_audio() { // fork: Sessions
        Ok(p) => p, // fork: Sessions
        Err(e) => return upload_refuse(c, 500, "could not store it", &strerror(e)), // fork: Sessions
    }; // fork: Sessions
    let name = audio_upload_name(header_get(head, "X-Grimoire-Name", 1024).as_deref()); // fork: Sessions
    let now = now_ms(); // fork: Sessions
    let audio = AudioUpload { clock, last_modified_ms, tz_offset_min, ext: "", offers: Vec::new(), pick: 0, probing_id: None }; // fork: Sessions
    with(|s| { // fork: Sessions
        let serial = s.upload.serial; // fork: Sessions
        s.upload = Upload { st: UploadState::Receiving, client: c, part: Some(part), want: len, name, t0: now, last: now, serial, code, audio: Some(audio), ..Upload::default() }; // fork: Sessions
        s.cl[c].st = ClientState::Body; // fork: Sessions
    }); // fork: Sessions
    qlog!("httpd: an audio upload of %u KB is coming in", (len >> 10) as u32); // fork: Sessions
    if raw.len() > hl { // fork: Sessions
        body_take_audio(c, &raw[hl..]); // fork: Sessions
    } // fork: Sessions
} // fork: Sessions

/// An accepted PDF's body (linkhttp's push/body, section 9.6), on connection c: the upload starts with its records'
/// opener in place of Share's question, Share's rules for the file (one temporary file, made afresh, removed on every
/// way out). Busy and room are checked again; a refusal is answered sealed (link_push_done).
fn link_push_start(c: usize, p: linkhttp::LinkPushStart) {
    use crate::fsview::fsview_room_for;
    use crate::upload::{free_bytes, Part};
    let linkhttp::LinkPushStart { size, name, wire_left, opener, sealer, tag, .. } = p;
    if upload_state() != UploadState::None {
        return linkhttp::link_push_done(c, sealer, tag, Err("busy"));
    }
    if !free_bytes().is_some_and(|free| fsview_room_for(free, size)) {
        return linkhttp::link_push_done(c, sealer, tag, Err("no-room"));
    }
    let part = match Part::create() {
        Ok(p) => p,
        Err(_) => return linkhttp::link_push_done(c, sealer, tag, Err("storage")),
    };
    let now = now_ms();
    with(|s| {
        let serial = s.upload.serial;
        s.upload = Upload {
            st: UploadState::Receiving,
            client: c,
            part: Some(part),
            want: wire_left,
            name,
            t0: now,
            last: now,
            serial,
            link: Some(LinkUpload { opener, sealer: Some(sealer), tag, size, plain: 0 }),
            ..Upload::default()
        };
        s.cl[c].st = ClientState::Body;
    });
    qlog!("link: an accepted PDF of %u KB is coming in", (size >> 10) as u32);
    // (the bytes read with record 0 wait in the opener: they are opened first)
    link_body_feed(c, &[]);
}

/// Wire bytes of a link upload's body: at most two records opened a call (inking stays smooth), the plaintext
/// checked (`%PDF-` first, never past its size) and written into the temporary file. The last record with exactly the
/// size commits the file into import/; every failure ends it with its sealed error.
fn link_body_feed(c: usize, wire: &[u8]) {
    use crate::upload::PDF_MAGIC;
    let now = now_ms();
    let mut plain = Vec::new();
    let (r, tag) = with(|s| {
        s.upload.got += wire.len() as u64;
        s.upload.last = now;
        let l = s.upload.link.as_mut().expect("a link upload");
        (l.opener.feed(wire, &mut plain, 2), l.tag)
    });
    if !plain.is_empty() && !crate::link::session_opened(tag, plain.len() as u64) {
        crate::linkwire::wipe(&mut plain);
        return link_body_end(c, Err("failed"));
    }
    let bad = with(|s| {
        let l = s.upload.link.as_mut().expect("a link upload");
        let first = l.plain;
        l.plain += plain.len() as u64;
        if l.plain > l.size {
            return Some("failed");
        }
        // (the PDF's first five bytes are `%PDF-`, as far as they have come)
        let head_end = (PDF_MAGIC.len() as u64).saturating_sub(first).min(plain.len() as u64) as usize;
        if head_end > 0 && plain[..head_end] != PDF_MAGIC[first as usize..first as usize + head_end] {
            return Some("failed");
        }
        None
    });
    if let Some(code) = bad {
        crate::linkwire::wipe(&mut plain);
        return link_body_end(c, Err(code));
    }
    if !plain.is_empty() {
        if let Err(e) = with(|s| s.upload.part.as_mut().map_or(Err(libc::EBADF), |p| p.write(&plain))) {
            crate::linkwire::wipe(&mut plain);
            return link_body_end(c, Err(if e == libc::ENOSPC { "no-room" } else { "storage" }));
        }
    }
    crate::linkwire::wipe(&mut plain);
    match r {
        Err(_) => link_body_end(c, Err("failed")),
        Ok(crate::link::Opened::Done) => {
            let whole = with(|s| s.upload.link.as_ref().is_some_and(|l| l.plain == l.size) && s.upload.got == s.upload.want);
            if !whole {
                return link_body_end(c, Err("failed"));
            }
            let (part, name) = with(|s| (s.upload.part.take(), std::mem::take(&mut s.upload.name)));
            match part.map_or(Err(libc::EBADF), |p| p.commit(&name)) {
                Ok(kept) => {
                    qlog!("link: a PDF was kept in import/; the import takes it from there");
                    crate::pdfimport::rescan_now_from_link();
                    link_body_end(c, Ok(kept));
                }
                Err(e) => {
                    qlog!("link: a PDF could not go into import/ (%s); nothing kept", &strerror(e));
                    link_body_end(c, Err(if e == libc::ENOSPC { "no-room" } else { "storage" }));
                }
            }
        }
        Ok(crate::link::Opened::More) => {
            if with(|s| s.upload.got >= s.upload.want) && with(|s| s.upload.link.as_ref().is_some_and(|l| l.opener.wants() > 0)) {
                // (the Content-Length is used up without the last record)
                link_body_end(c, Err("failed"));
            }
        }
    }
}

/// A link upload ends: its file goes unless it was kept, the sealed answer goes to its connection, and link.rs is
/// told (the transfer's state, the notice, the quiet time).
fn link_body_end(c: usize, result: Result<String, &'static str>) {
    let (sealer, tag) = with(|s| {
        let l = s.upload.link.as_mut().expect("a link upload");
        (l.sealer.take(), l.tag)
    });
    if result.is_err() {
        qlog!("link: a PDF body did not arrive whole; nothing kept");
    }
    upload_drop();
    match sealer {
        Some(sealer) => linkhttp::link_push_done(c, sealer, tag, result),
        None => client_close(c),
    }
    if with(|s| s.cl[c].st) != ClientState::Writing {
        client_close(c);
    }
}

/// A link upload's body coming in on connection c: read only as far as its opener wants, two records a pass at most;
/// it ends when it stalls, takes too long, or its session ends.
fn link_body(c: usize, now: u32) {
    use crate::upload::{limit_ms, UPLOAD_BODY_MS, UPLOAD_STALL_MS};
    let (t0, last, tag) = with(|s| (s.upload.t0, s.upload.last, s.upload.link.as_ref().map(|l| l.tag)));
    let Some(tag) = tag else { return };
    if !crate::link::push_receiving(tag) || !crate::link::session_alive(tag) {
        // (its session ended, its peer was forgotten, or the transfer was cancelled: the file goes, no answer)
        upload_drop();
        crate::link::push_finished(tag, Err("cancelled"), now);
        return client_close(c);
    }
    if ms_since(now, last) > limit_ms("STALL", UPLOAD_STALL_MS) as i32 || ms_since(now, t0) > limit_ms("BODY", UPLOAD_BODY_MS) as i32 {
        return link_body_end(c, Err("failed"));
    }
    crate::link::session_used(tag, now);
    let mut buf = vec![0u8; 2 * (crate::linkwire::RECORD_MAX + 20)];
    let mut records = 0;
    while records < 2 {
        let (st, fd, left, want) = with(|s| (s.cl[c].st, s.cl[c].fd, s.upload.want - s.upload.got, s.upload.link.as_ref().map_or(0, |l| l.opener.wants())));
        if st != ClientState::Body {
            return;
        }
        if want == 0 {
            link_body_feed(c, &[]);
            records += 1;
            continue;
        }
        let room = (left as usize).min(want).min(buf.len());
        if room == 0 {
            return link_body_feed(c, &[]);
        }
        // SAFETY: recv writes at most room bytes into the local buf, which holds that many.
        let r = unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut libc::c_void, room, 0) };
        if r == 0 {
            qlog!("httpd: a link upload was cut short; nothing kept");
            upload_drop();
            crate::link::push_finished(tag, Err("failed"), now);
            return client_close(c);
        }
        if r < 0 {
            let e = errno();
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR {
                return;
            }
            upload_drop();
            crate::link::push_finished(tag, Err("failed"), now);
            return client_close(c);
        }
        let whole = r as usize == want;
        link_body_feed(c, &buf[..r as usize]);
        if whole {
            records += 1;
        }
    }
}

/// What httpd keeps for the link's sessions, checked against link.rs on every poll: a connection held, queued or
/// receiving for a session that ended closes (its render child is killed, its upload's file removed), and the Live
/// view token of an ended session or watcher goes. With `all`, everything of the link's goes (the link released).
fn link_sessions_check(all: bool) {
    let gone = |tag: crate::link::SessionTag| all || !crate::link::session_alive(tag);
    for i in 0..MAX_CLIENTS {
        let (st, render) = with(|s| (s.cl[i].st, s.cl[i].link_render.as_ref().map(|r| r.tag())));
        let tag = render.or_else(|| linkhttp::link_conn_tag(i));
        let Some(tag) = tag else { continue };
        let kept = matches!(st, ClientState::Queued | ClientState::Held | ClientState::Body);
        if kept && gone(tag) {
            if st == ClientState::Body {
                upload_drop();
                crate::link::push_finished(tag, Err("cancelled"), now_ms());
            }
            client_close(i);
        }
    }
    let mut killed = 0;
    for i in 0..MAX_CHILDREN {
        let pid = with(|s| if s.child_link[i].is_some_and(gone) { s.children[i] } else { 0 });
        if pid > 0 {
            // SAFETY: SIGKILL to a render child this process forked and has not reaped (children[i] > 0).
            unsafe { libc::kill(pid, libc::SIGKILL) };
            with(|s| s.child_link[i] = None);
            killed += 1;
        }
    }
    if killed > 0 {
        qlog!("link: %d running render(s) of an ended session stopped", killed);
    }
    let token = with(|s| s.link_live.as_ref().map(|l| (l.peer, l.tag, l.issued, l.used)));
    if let Some((peer, tag, issued, used)) = token {
        let watching = crate::link::watcher_tag() == Some((peer, tag));
        if gone(tag) || !watching || (!used && ms_since(now_ms(), issued) > LINK_LIVE_FIRST_MS as i32) {
            if watching {
                crate::link::watch_ended();
            }
            link_live_end(None);
        }
    }
}

/// In a forked child (link::wipe_in_child, its first act): every sealer and opener httpd keeps for the link goes, and
/// so does the Live view token. A render child holds its own job apart (serve_in_child took it out of its slot).
pub(crate) fn link_wipe_in_child() {
    S.with(|cell| {
        // (the server's state held as this process forked: no wipe can be sure, so the child goes now, as link.rs's)
        // SAFETY: _exit in the forked child, which owns nothing that needs flushing.
        let Ok(mut s) = cell.try_borrow_mut() else { unsafe { libc::_exit(127) } };
        for k in s.cl.iter_mut() {
            k.link_render = None;
        }
        s.upload.link = None;
        if let Some(mut l) = s.link_live.take() {
            crate::linkwire::wipe(&mut l.token);
        }
    });
    linkhttp::wipe_in_child();
}

fn body_take_audio(c: usize, b: &[u8]) { // fork: Sessions
    use crate::session_attach::{audio_ext, AUDIO_MAGIC_LEN}; // fork: Sessions
    let now = now_ms(); // fork: Sessions
    let (b, mut held) = with(|s| { // fork: Sessions
        let left = (s.upload.want - s.upload.got).min(b.len() as u64) as usize; // fork: Sessions
        s.upload.got += left as u64; // fork: Sessions
        s.upload.last = now; // fork: Sessions
        (&b[..left], std::mem::take(&mut s.upload.magic)) // fork: Sessions
    }); // fork: Sessions
    let joined; // fork: Sessions
    let mut write = b; // fork: Sessions
    if held.len() < AUDIO_MAGIC_LEN { // fork: Sessions
        let take = (AUDIO_MAGIC_LEN - held.len()).min(b.len()); // fork: Sessions
        held.extend_from_slice(&b[..take]); // fork: Sessions
        if held.len() < AUDIO_MAGIC_LEN { // fork: Sessions
            with(|s| s.upload.magic = held); // fork: Sessions
            return; // fork: Sessions
        } // fork: Sessions
        let Some(ext) = audio_ext(&held) else { // fork: Sessions
            upload_drop(); // fork: Sessions
            return upload_refuse(c, 415, "not a recording", "not an m4a or mp3 recording"); // fork: Sessions
        }; // fork: Sessions
        with(|s| { if let Some(a) = s.upload.audio.as_mut() { a.ext = ext; } }); // fork: Sessions
        joined = [&held[..], &b[take..]].concat(); // fork: Sessions
        write = &joined; // fork: Sessions
    } // fork: Sessions
    with(|s| s.upload.magic = held); // fork: Sessions
    if let Err(e) = with(|s| s.upload.part.as_mut().map_or(Err(libc::EBADF), |p| p.write(write))) { // fork: Sessions
        upload_drop(); // fork: Sessions
        return if e == libc::ENOSPC { // fork: Sessions
            upload_refuse(c, 507, "no room", "the storage is full") // fork: Sessions
        } else { // fork: Sessions
            upload_refuse(c, 500, "could not store it", &strerror(e)) // fork: Sessions
        }; // fork: Sessions
    } // fork: Sessions
    let (got, want) = with(|s| (s.upload.got, s.upload.want)); // fork: Sessions
    if got < want { // fork: Sessions
        return; // fork: Sessions
    } // fork: Sessions
    let probe_id = format!("ap-{}", AUDIO_PROBE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)); // fork: Sessions
    let part_path = crate::upload::audio_part_path(); // fork: Sessions
    with(|s| { // fork: Sessions
        if let Some(p) = s.upload.part.as_mut() { p.close(); } // fork: Sessions
        if let Some(a) = s.upload.audio.as_mut() { a.probing_id = Some(probe_id.clone()); } // fork: Sessions
        s.upload.last = now; // fork: Sessions
    }); // fork: Sessions
    crate::bgjob::bg_queue(crate::bgjob::BgKind::AudioProbe, Some(&probe_id), Some(&part_path), 0.0, true); // fork: Sessions
    qlog!("httpd: an audio upload of %u KB is in; probing in background", (want >> 10) as u32); // fork: Sessions
} // fork: Sessions

/// Called from `app.rs::poll_jobs` when the `BgKind::AudioProbe` child finishes probing the // fork: Sessions
/// uploaded recording. Advances the waiting upload to `UploadState::Asking` or refuses it. // fork: Sessions
pub fn httpd_audio_probe_done(probe_id: &str, ok: bool) { // fork: Sessions
    let part_path = std::path::PathBuf::from(crate::upload::audio_part_path()); // fork: Sessions
    let matched = with(|s| { // fork: Sessions
        if s.upload.st != UploadState::Receiving { return None; } // fork: Sessions
        let a = s.upload.audio.as_mut()?; // fork: Sessions
        if a.probing_id.as_deref() != Some(probe_id) { return None; } // fork: Sessions
        a.probing_id = None; // fork: Sessions
        Some((s.upload.client, s.upload.want, s.upload.name.clone(), a.clock.clone(), a.last_modified_ms, a.tz_offset_min)) // fork: Sessions
    }); // fork: Sessions
    let Some((c, want, name, clock, last_modified_ms, tz_offset_min)) = matched else { // fork: Sessions
        crate::session_attach::remove_audio_probe_result(&part_path, probe_id); // fork: Sessions
        return; // fork: Sessions
    }; // fork: Sessions
    let duration_ms = if ok { // fork: Sessions
        crate::session_attach::read_audio_probe_result(&part_path, probe_id) // fork: Sessions
    } else { // fork: Sessions
        crate::session_attach::remove_audio_probe_result(&part_path, probe_id); // fork: Sessions
        None // fork: Sessions
    }; // fork: Sessions
    let Some(duration_ms) = duration_ms else { // fork: Sessions
        upload_drop(); // fork: Sessions
        qlog!("httpd: an upload was refused (recording failed to probe)"); // fork: Sessions
        upload_reply(c, 415, "Not a supported recording", false); // fork: Sessions
        client_write(c, now_ms()); // fork: Sessions
        return; // fork: Sessions
    }; // fork: Sessions
    let offers = crate::session_attach::attach_offer_with_duration(duration_ms, &name, &clock, last_modified_ms, tz_offset_min, 0); // fork: Sessions
    if offers.is_empty() { // fork: Sessions
        upload_drop(); // fork: Sessions
        qlog!("httpd: an upload was refused (no finished session found)"); // fork: Sessions
        upload_reply(c, 409, "no session to attach to", false); // fork: Sessions
        client_write(c, now_ms()); // fork: Sessions
        return; // fork: Sessions
    } // fork: Sessions
    let now = now_ms(); // fork: Sessions
    let code = with(|s| { // fork: Sessions
        if let Some(a) = s.upload.audio.as_mut() { a.offers = offers; a.pick = 0; } // fork: Sessions
        s.upload.st = UploadState::Asking; // fork: Sessions
        s.upload.asked = now; // fork: Sessions
        s.upload.serial = s.upload.serial.wrapping_add(1); // fork: Sessions
        s.cl[c].st = ClientState::Waiting; // fork: Sessions
        s.upload.code.clone() // fork: Sessions
    }); // fork: Sessions
    qlog!("httpd: an audio upload of %u KB is in; the Kindle asks", (want >> 10) as u32); // fork: Sessions
    upload_reply_open(c, &code); // fork: Sessions
} // fork: Sessions

/// Bytes of the upload's body from its connection c, never past the length it said: its first five held until they
/// can be checked (`%PDF-`, else refused, with nothing written), then everything into the temporary file. The last
/// one ends the body: the file is closed, the Kindle asks, and the reply's head and the send's code go to the
/// browser while its answer waits.
fn body_take(c: usize, b: &[u8]) {
    if with(|s| s.upload.audio.is_some()) { return body_take_audio(c, b); } // fork: Sessions
    use crate::upload::PDF_MAGIC;
    let now = now_ms();
    let (b, mut held) = with(|s| {
        let left = (s.upload.want - s.upload.got).min(b.len() as u64) as usize;
        s.upload.got += left as u64;
        s.upload.last = now;
        (&b[..left], std::mem::take(&mut s.upload.magic))
    });
    let joined;
    let mut write = b;
    if held.len() < PDF_MAGIC.len() {
        let take = (PDF_MAGIC.len() - held.len()).min(b.len());
        held.extend_from_slice(&b[..take]);
        // (refused at the first byte that is not the magic's, as far as it has come)
        if !PDF_MAGIC.starts_with(&held) {
            upload_drop();
            return upload_refuse(c, 415, "not a PDF", "not a PDF");
        }
        if held.len() < PDF_MAGIC.len() {
            with(|s| s.upload.magic = held);
            return;
        }
        joined = [&held[..], &b[take..]].concat();
        write = &joined;
    }
    with(|s| s.upload.magic = held);
    if let Err(e) = with(|s| s.upload.part.as_mut().map_or(Err(libc::EBADF), |p| p.write(write))) {
        upload_drop();
        return if e == libc::ENOSPC {
            upload_refuse(c, 507, "no room", "the storage is full")
        } else {
            upload_refuse(c, 500, "could not store it", &strerror(e))
        };
    }
    let (got, want) = with(|s| (s.upload.got, s.upload.want));
    if got < want {
        return;
    }
    let code = with(|s| {
        if let Some(p) = s.upload.part.as_mut() {
            p.close();
        }
        s.upload.st = UploadState::Asking;
        s.upload.asked = now;
        s.upload.serial = s.upload.serial.wrapping_add(1);
        s.cl[c].st = ClientState::Waiting;
        s.upload.code.clone()
    });
    qlog!("httpd: an upload of %u KB is in; the Kindle asks", (want >> 10) as u32);
    upload_reply_open(c, &code);
}

/// The reply to an upload the Kindle now asks about, on its connection c, opened: its head (200, no length: the
/// close ends it) and its first line, `code NNNN`, the send's code, which the page shows while the Kindle shows it
/// under its question. Its last line, the answer, follows (upload_reply_end). Sent as far as the socket takes it now;
/// client_waiting sends the rest.
fn upload_reply_open(c: usize, code: &str) {
    with(|s| s.cur = c);
    let mut o = response_head(200, "text/plain; charset=utf-8", None, None, None, Some("X-Content-Type-Options: nosniff\r\n"));
    buf_printf!(&mut o, "code %s\n", code);
    with(|s| {
        let k = &mut s.cl[c];
        k.out = o;
        k.sent = 0;
    });
    upload_reply_send(c);
}

/// What is not sent yet of an opened reply on connection c, as far as the socket takes it: false when the connection
/// failed.
fn upload_reply_send(c: usize) -> bool {
    let (w, e) = with(|s| {
        let k = &s.cl[c];
        let left = k.out.data.len() - k.sent;
        if left == 0 {
            return (0, 0);
        }
        // SAFETY: send reads left bytes from out.data[sent..], which holds them.
        let w = unsafe { libc::send(k.fd, k.out.data[k.sent..].as_ptr() as *const libc::c_void, left, MSG_NOSIGNAL) };
        (w, errno())
    });
    if w < 0 {
        return e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR;
    }
    with(|s| s.cl[c].sent += w as usize);
    true
}

/// The opened reply on connection c ends with its last line, the answer (`imported`, `declined on the Kindle`...),
/// and the connection closes once it is out.
fn upload_reply_end(c: usize, said: &str) {
    with(|s| {
        let k = &mut s.cl[c];
        buf_printf!(&mut k.out, "%s\n", said);
        k.st = ClientState::Writing;
        k.t0 = now_ms();
        k.drain = false;
    });
}

/// An upload's body coming in on connection c: up to 256 KiB a poll, never past its length; refused when it stalls
/// or takes too long, forgotten when the browser hangs up before its end.
fn client_body(c: usize, now: u32) {
    use crate::upload::{limit_ms, UPLOAD_BODY_MS, UPLOAD_STALL_MS};
    let (t0, last, probing) = with(|s| (s.upload.t0, s.upload.last, s.upload.audio.as_ref().is_some_and(|a| a.probing_id.is_some()))); // fork: Sessions
    let body_ms = if with(|s| s.upload.audio.is_some()) { crate::upload::AUDIO_BODY_MS } else { UPLOAD_BODY_MS }; // fork: Sessions
    if (!probing && ms_since(now, last) > limit_ms("STALL", UPLOAD_STALL_MS) as i32) || ms_since(now, t0) > limit_ms("BODY", body_ms) as i32 { // fork: Sessions
        upload_drop();
        return upload_refuse(c, 408, "too slow", "its body was too slow");
    }
    if probing { // fork: Sessions
        let mut b = 0u8; // fork: Sessions
        // SAFETY: recv writes at most one byte into the local b. // fork: Sessions
        let r = unsafe { libc::recv(with(|s| s.cl[c].fd), &mut b as *mut u8 as *mut libc::c_void, 1, libc::MSG_DONTWAIT) }; // fork: Sessions
        let e = errno(); // fork: Sessions
        if r > 0 { return upload_end(UploadEnd::TooLong); } // fork: Sessions
        if r == 0 || (r < 0 && e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR) { // fork: Sessions
            qlog!("httpd: an upload was cut short; nothing kept"); // fork: Sessions
            client_close(c); // fork: Sessions
        } // fork: Sessions
        return; // fork: Sessions
    } // fork: Sessions
    let mut buf = [0u8; 64 * 1024];
    for _ in 0..4 {
        let (st, fd, left) = with(|s| (s.cl[c].st, s.cl[c].fd, s.upload.want - s.upload.got));
        if st != ClientState::Body || left == 0 {
            return;
        }
        let room = (left as usize).min(buf.len());
        // SAFETY: recv writes at most room bytes into the local buf, which holds that many.
        let r = unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut libc::c_void, room, 0) };
        if r == 0 {
            qlog!("httpd: an upload was cut short; nothing kept");
            return client_close(c);
        }
        if r < 0 {
            let e = errno();
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR {
                return;
            }
            qlog!("httpd: an upload's connection failed (%s); nothing kept", &strerror(e));
            return client_close(c);
        }
        body_take(c, &buf[..r as usize]);
    }
}

/// The upload's connection while the Kindle asks: no answer in UPLOAD_ASK_MS ends it, and so does the browser
/// hanging up (what the page would say could not reach it), and so does a byte past the body's length (a connection
/// sends exactly what it said).
fn client_waiting(c: usize, now: u32) {
    if ms_since(now, with(|s| s.upload.asked)) > crate::upload::limit_ms("ASK", crate::upload::UPLOAD_ASK_MS) as i32 {
        return upload_end(UploadEnd::NoAnswer);
    }
    let mut b = 0u8;
    // SAFETY: recv writes at most one byte into the local b.
    let r = unsafe { libc::recv(with(|s| s.cl[c].fd), &mut b as *mut u8 as *mut libc::c_void, 1, libc::MSG_DONTWAIT) };
    let e = errno();
    if r > 0 {
        return upload_end(UploadEnd::TooLong);
    }
    let gone = r == 0 || (r < 0 && e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR);
    if gone || !upload_reply_send(c) {
        qlog!("httpd: the browser that sent an upload left; nothing kept");
        client_close(c);
    }
}

/// A refused upload's connection after its answer: what still comes is read and dropped (up to 256 KiB a poll) until
/// the browser closes, or for UPLOAD_DRAIN_MS.
fn client_drain(c: usize, now: u32) {
    let (t0, fd) = with(|s| (s.cl[c].t0, s.cl[c].fd));
    if ms_since(now, t0) > crate::upload::limit_ms("DRAIN", crate::upload::UPLOAD_DRAIN_MS) as i32 {
        return client_close(c);
    }
    let mut buf = [0u8; 16 * 1024];
    for _ in 0..16 {
        // SAFETY: recv writes at most buf.len() bytes into the local buf.
        let r = unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len(), 0) };
        if r > 0 {
            continue;
        }
        let e = errno();
        if r < 0 && (e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR) {
            return;
        }
        return client_close(c);
    }
}

/// The upload under way ended without the user's yes: its bytes go, and its connection is told why, at once as far as
/// one send takes it (the next polls send the rest). When the server may not be polled again (Share left, sleep,
/// stopping) the connection closes then.
fn upload_end(end: UploadEnd) {
    let (st, c) = with(|s| (s.upload.st, s.upload.client));
    if st == UploadState::None {
        return;
    }
    if upload_is_link() {
        // (a paired computer's PDF: its answer is sealed, its connection closes once it is out)
        return link_body_end(c, Err(if end == UploadEnd::Forgotten { "cancelled" } else { "failed" }));
    }
    let (code, msg, why) = match end {
        UploadEnd::Declined => (410, "declined on the Kindle", "Cancel on the Kindle"),
        UploadEnd::NoAnswer => (408, "no answer on the Kindle", "no answer on the Kindle"),
        UploadEnd::ShareClosed => (410, "share is closed", "Share closed"),
        UploadEnd::Asleep => (410, "the Kindle is asleep", "the Kindle went to sleep"),
        UploadEnd::Another => (409, "another PDF was sent", "a second upload came"),
        UploadEnd::TooLong => (400, "more than its length", "more bytes than its length came"),
        UploadEnd::Stopped => (410, "share is closed", "the server stopped"),
        UploadEnd::LinkOff => (410, "the link is off", "the link went off"),
        UploadEnd::Forgotten => (401, "unauthorized", "its computer was forgotten"),
    };
    qlog!("httpd: an upload was not kept (%s)", why);
    upload_drop();
    // (asked about, its reply is open, with its code: the answer is its last line)
    if st == UploadState::Asking {
        upload_reply_end(c, msg);
        // (what still comes after too many bytes is read and dropped, so that the answer is read)
        with(|s| s.cl[c].drain = end == UploadEnd::TooLong);
    } else {
        upload_reply(c, code, msg, true);
    }
    // (a short answer, written at once: out even when the server stops before its next poll, as when Share's X answers
    // Cancel and closes Share)
    client_write(c, now_ms());
    if matches!(end, UploadEnd::ShareClosed | UploadEnd::Asleep | UploadEnd::Stopped | UploadEnd::LinkOff | UploadEnd::Forgotten) && with(|s| s.cl[c].st) != ClientState::Free {
        client_close(c);
    }
}

/// The question the Kindle asks for an upload whose body is in: its number (a new one for each), the name shown
/// (upload_name's), the size and the send's code. None while no upload waits for an answer.
pub fn httpd_upload_question() -> Option<(u32, String, u64, String)> {
    with(|s| (s.upload.st == UploadState::Asking).then(|| (s.upload.serial, s.upload.name.clone(), s.upload.want, s.upload.code.clone())))
}

pub fn httpd_upload_audio_question() -> Option<(u32, String, String, crate::session_attach::AttachOffer, usize)> { // fork: Sessions
    with(|s| { // fork: Sessions
        if s.upload.st != UploadState::Asking { return None; } // fork: Sessions
        let a = s.upload.audio.as_ref()?; // fork: Sessions
        if a.offers.is_empty() { return None; } // fork: Sessions
        let offer = a.offers[a.pick % a.offers.len()].clone(); // fork: Sessions
        Some((s.upload.serial, s.upload.name.clone(), s.upload.code.clone(), offer, a.offers.len())) // fork: Sessions
    }) // fork: Sessions
} // fork: Sessions

pub fn httpd_upload_audio_cycle(serial: u32) -> bool { // fork: Sessions
    with(|s| { // fork: Sessions
        if s.upload.st != UploadState::Asking || s.upload.serial != serial { return false; } // fork: Sessions
        let Some(a) = s.upload.audio.as_mut() else { return false }; // fork: Sessions
        if a.offers.len() < 2 { return false; } // fork: Sessions
        a.pick = (a.pick + 1) % a.offers.len(); // fork: Sessions
        s.upload.asked = now_ms(); // fork: Sessions
        true // fork: Sessions
    }) // fork: Sessions
} // fork: Sessions

pub fn httpd_upload_is_audio(serial: u32) -> bool { // fork: Sessions
    with(|s| s.upload.st == UploadState::Asking && s.upload.serial == serial && s.upload.audio.is_some()) // fork: Sessions
} // fork: Sessions

fn httpd_upload_audio_commit(c: usize) -> Option<Result<String, i32>> { // fork: Sessions
    let (mut part, audio) = with(|s| { // fork: Sessions
        let taken = (s.upload.part.take(), s.upload.audio.take()); // fork: Sessions
        s.upload = Upload { serial: s.upload.serial, ..Upload::default() }; // fork: Sessions
        s.quiet_from = Some(now_ms()); // fork: Sessions
        taken // fork: Sessions
    }); // fork: Sessions
    let Some(a) = audio else { return Some(Err(libc::EBADF)) }; // fork: Sessions
    if a.offers.is_empty() { return Some(Err(libc::ENOENT)); } // fork: Sessions
    let offer = &a.offers[a.pick % a.offers.len()]; // fork: Sessions
    let part_path = std::path::PathBuf::from(crate::upload::audio_part_path()); // fork: Sessions
    let r = match crate::session_attach::attach_commit(&part_path, a.ext, offer) { // fork: Sessions
        Ok(()) => { // fork: Sessions
            if let Some(p) = part.as_mut() { p.mark_kept(); } // fork: Sessions
            qlog!("httpd: an audio upload was attached to a session"); // fork: Sessions
            upload_reply_end(c, "attached"); // fork: Sessions
            Ok(format!("{}.{}", offer.sid, a.ext)) // fork: Sessions
        } // fork: Sessions
        Err(e) => { // fork: Sessions
            let err = e.raw_os_error().unwrap_or(libc::EIO); // fork: Sessions
            qlog!("httpd: an audio upload could not be attached (%s); nothing kept", &strerror(err)); // fork: Sessions
            upload_reply_end(c, if err == libc::ENOSPC { "no room" } else { "could not keep it" }); // fork: Sessions
            Err(err) // fork: Sessions
        } // fork: Sessions
    }; // fork: Sessions
    Some(r) // fork: Sessions
} // fork: Sessions

/// Where the upload is (the runner's checks).
pub fn httpd_upload_state() -> UploadState {
    upload_state()
}

/// A PDF from a paired computer is coming in now, or is in and waits for the Kindle's yes: the link's server stays
/// up for it, even through a sleep (the computer's owner is nowhere near the Kindle to touch it awake).
pub fn httpd_link_upload_busy() -> bool {
    httpd_link_receiving()
}

/// A PDF from a paired computer is coming in now: the Kindle is doing that work, so it must not doze off in the
/// middle of it. One that is in and waits feeds no idle timer: its question comes up at a quiet moment
/// (linkui.rs), which fed input would put off for as long as it waits.
pub fn httpd_link_receiving() -> bool {
    with(|s| s.upload.st == UploadState::Receiving && s.upload.link.is_some())
}

/// The Share page's upload under way ends without a yes (sleep; Share's own leaving goes through httpd_release).
/// A paired computer's PDF is the link's, and the link keeps the server up until it is in.
pub fn httpd_upload_discard(end: UploadEnd) {
    if !upload_is_link() {
        upload_end(end);
    }
}

/// The user's answer to question `serial` (one that has gone is no answer: None, nothing done). Import renames the
/// file into import/: Some(Ok(the name it took)), or Some(Err(errno)) and the file is gone. Cancel: None, the file gone.
/// The browser that sent it is told either way, in its reply's last line, and either way no new upload is taken for
/// UPLOAD_QUIET_MS.
pub fn httpd_upload_answer(serial: u32, import: bool) -> Option<Result<String, i32>> {
    let (st, c, at) = with(|s| (s.upload.st, s.upload.client, s.upload.serial));
    if st != UploadState::Asking || at != serial {
        return None;
    }
    if !import {
        upload_end(UploadEnd::Declined);
        return None;
    }
    if with(|s| s.upload.audio.is_some()) { return httpd_upload_audio_commit(c); } // fork: Sessions
    // (the quiet time follows an Import as it follows every end: no other question comes right over its toast)
    let (part, name) = with(|s| {
        let taken = (s.upload.part.take(), std::mem::take(&mut s.upload.name));
        s.upload = Upload { serial: s.upload.serial, ..Upload::default() };
        s.quiet_from = Some(now_ms());
        taken
    });
    let r = part.map_or(Err(libc::EBADF), |p| p.commit(&name));
    match &r {
        Ok(_) => {
            qlog!("httpd: an upload was kept: it waits in import/ for the import");
            upload_reply_end(c, "imported");
            crate::pdfimport::rescan_soon(); // (taken as soon as the Library is in front again)
        }
        Err(e) => {
            qlog!("httpd: an upload could not go into import/ (%s); nothing kept", &strerror(*e));
            upload_reply_end(c, if *e == libc::ENOSPC { "no room" } else { "could not keep it" });
        }
    }
    Some(r)
}

/// Whether a request is a render, answered by a forked child: `path` is its target's decoded path (Target), the
/// value route answers, so every export route is one.
fn heavy(path: &[u8]) -> bool {
    if path.starts_with(b"/all.zip") || path.starts_with(b"/folder/") {
        return true;
    }
    if !path.starts_with(b"/nb/") {
        return false;
    }
    contains(path, b".pdf") || contains(path, b".zip") || (contains(path, b".png") && !contains(path, b"thumb.png"))
}

/// A request target (the request line's second word: a path and its query) read once: the path's %-escapes decoded,
/// the query kept as it came. Everything after this reads the Target, never the request line again.
fn target_read(raw: &[u8], head: bool) -> Target {
    let raw = cbytes(raw);
    let (spelled, query) = match raw.iter().position(|&b| b == b'?') {
        Some(q) => (&raw[..q], raw[q + 1..].to_vec()),
        None => (raw, Vec::new()),
    };
    let path = url_decode(spelled);
    let plain = route_words_plain(spelled, &path);
    Target { head, path, query, plain }
}

/// Whether the words of the route `path` names (the path decoded) stand as they are in `spelled` (the same path as it
/// came). A %-escape, or a '+' (which url_decode reads as a space), may spell only a name a route carries: a folder's
/// name before its ".zip", a font's name, a download's token, a notebook's id, a page's number, the folder path in a
/// link folder face ("/link/folder/<path>/face.png", the path escaped as one name). It never spells a route's own
/// words ("/nb/", "/folder/", ".pdf", ".zip", ".png", "/studio", "/all.zip", "/link/folder/", "/face.png", the fixed
/// pages), nor a '.' or '/' that would move where a name ends. A path so spelled names one route, read decoded or as
/// it came.
fn route_words_plain(spelled: &[u8], path: &[u8]) -> bool {
    // `spelled` is `pre`, then a name, then `suf`, where the name decodes to what `path` has between the same words
    fn named(spelled: &[u8], path: &[u8], pre: &[u8], suf: &[u8]) -> bool {
        let words = pre.len() + suf.len();
        spelled.len() >= words
            && path.len() >= words
            && spelled.starts_with(pre)
            && spelled.ends_with(suf)
            && path.starts_with(pre)
            && path.ends_with(suf)
            && url_decode(&spelled[pre.len()..spelled.len() - suf.len()]) == path[pre.len()..path.len() - suf.len()]
    }
    if path.starts_with(b"/folder/") {
        let suf: &[u8] = if path.ends_with(b".zip") { b".zip" } else { b"" };
        return named(spelled, path, b"/folder/", suf);
    }
    if path.starts_with(b"/link/folder/") && path.ends_with(b"/face.png") {
        return named(spelled, path, b"/link/folder/", b"/face.png");
    }
    for pre in [&b"/font/"[..], b"/api/download/"] {
        if path.starts_with(pre) {
            return named(spelled, path, pre, b"");
        }
    }
    if let Some(rest) = path.strip_prefix(b"/nb/") {
        let Some(srest) = spelled.strip_prefix(b"/nb/") else { return false };
        // the id runs to its first '.' or '/' (as route reads it) in both, and is the same id
        let cut = |s: &[u8]| s.iter().position(|&b| b == b'.' || b == b'/').unwrap_or(s.len());
        let (il, sl) = (cut(rest), cut(srest));
        if url_decode(&srest[..sl]) != rest[..il] {
            return false;
        }
        let (after, safter) = (&rest[il..], &srest[sl..]);
        // after it the route's words as they are, but for a page's number in "/<n>.png"
        if scan_page_png(after).is_some_and(|(_, end)| end == after.len()) {
            return named(safter, after, b"/", b".png");
        }
        return safter == after;
    }
    spelled == path
}

// Milliseconds since t (signed, so a t taken a moment after `now` is not 49 days ago).
fn ms_since(now: u32, t: u32) -> i32 {
    now.wrapping_sub(t) as i32
}

fn keep_headers(out: &mut Buf) {
    // HEAD: the answer without its body
    if let Some(end) = out.data.windows(4).position(|w| w == b"\r\n\r\n") {
        out.data.truncate(end + 4);
    }
}

/// sscanf(req, "%7s %599s", method, path) when it converts both: the first word (cut at 7 bytes)
/// and the next (cut at 599), where a word the cut leaves part of goes on in the next.
fn scan_request_line(req: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let s = cbytes(req);
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let mut i = 0;
    while i < s.len() && space(s[i]) {
        i += 1;
    }
    let a = i;
    while i < s.len() && !space(s[i]) && i - a < 7 {
        i += 1;
    }
    if i == a {
        return None;
    }
    let method = s[a..i].to_vec();
    while i < s.len() && space(s[i]) {
        i += 1;
    }
    let b = i;
    while i < s.len() && !space(s[i]) && i - b < 599 {
        i += 1;
    }
    if i == b {
        return None;
    }
    Some((method, s[b..i].to_vec()))
}

// Child side of a heavy request: render, send everything (blocking), exit. `t` is the target handle_request
// classified, answered as it was classified.
fn serve_in_child(c: usize, t: &Target) -> ! {
    // (a paired computer's render: its job and sealer leave the slot before the wipe, which zeroes every other one)
    let job = with(|s| s.cl[c].link_render.take());
    // (the wipe is the child's first act, section 6.5: child_caps_apply's again below changes nothing)
    crate::link::wipe_in_child(crate::link::Keep::Nothing);
    work_pump_set(None); // the pens are Grimoire's to read (common.h), never a child's
    input_forget_signal_pipe(); // (its numbers are closed below, and the render's files take them)
    let keep = with(|s| s.cl[c].fd);
    for fd in 3..1024 {
        if fd != keep {
            // SAFETY: closes descriptors the child inherited and does not use (an fd that is not open
            // fails harmlessly).
            unsafe { libc::close(fd) };
        }
    }
    // SAFETY: nice only changes this process's priority.
    if unsafe { libc::nice(5) } < 0 {
        // best effort
    }
    child_caps_apply(SHARE_CHILD_MARGIN); // (oom_score_adj 500 and RLIMIT_AS, childcaps.rs)
    #[cfg(feature = "sim")]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Some(slow) = std::env::var_os("GRIMOIRE_HTTPD_DELAY_MS") {
            // tests: renders as slow as the Kindle's
            sleep_ms(atoi(slow.as_bytes()));
        }
    }
    // SAFETY: fcntl on the connection's descriptor, which the child owns now, with no pointers.
    unsafe {
        libc::fcntl(keep, libc::F_SETFL, libc::fcntl(keep, libc::F_GETFL, 0) & !libc::O_NONBLOCK);
    }
    // a reader that stalls for a minute is gone
    let tv = libc::timeval { tv_sec: 60, tv_usec: 0 };
    // SAFETY: setsockopt reads a timeval from the local tv, on the connection's socket.
    unsafe {
        libc::setsockopt(
            keep,
            libc::SOL_SOCKET,
            libc::SO_SNDTIMEO,
            &tv as *const libc::timeval as *const libc::c_void,
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
    with(|s| {
        s.cur = c;
        s.child_response = true;
        s.child_head = t.head;
    });
    // (a link render's exit status says what it sealed, so the parent gives back the rest of its reserve)
    let code = match job {
        Some(job) => linkhttp::render_exit_code(linkhttp::link_render(c, job)),
        None => {
            route(t);
            0
        }
    };
    // SAFETY: shutdown of the connection's write side, then _exit, which ends the child at once and
    // runs none of the parent's exit handlers or flushes (PORTING.md, The process model).
    unsafe {
        libc::shutdown(keep, libc::SHUT_WR);
        libc::_exit(code)
    }
}

fn handle_request(c: usize) {
    with(|s| {
        s.cur = c;
        s.head = false;
        s.post = false;
    });
    let req = cur_req();
    let Some((method, path)) = scan_request_line(&req) else { return respond_text(400, "bad request") };
    // A /link request goes through the link's own gate before anything else reads it (linkhttp::link_request).
    if path.starts_with(b"/link/") {
        return link_dispatch(c, &method, &path);
    }
    // The link alone keeps the server (Settings > Link to Napture on, no Share screen, no Live view): only its own
    // routes are answered, so nothing else is there to reach on the network meanwhile.
    if owners() & (HTTPD_SHARE | HTTPD_LIVE) == 0 {
        return respond_text(404, "not found");
    }
    // Live view runs for a paired computer alone (no Share screen, no Share Live view): only that computer's requests,
    // with its token from its address, reach Live view's page and streams; nothing else is there to reach.
    if owners() & HTTPD_SHARE == 0 && with(|s| s.live_for_link) && !link_live_here() {
        return respond_text(404, "not found");
    }
    let head = method == b"HEAD";
    with(|s| s.head = head);
    if method == b"POST" && path == b"/live/key" {
        return route_live_key(&req);
    }
    if method == b"POST" && path == b"/upload" {
        return route_upload(c);
    }
    if method == b"POST" && path == b"/upload-audio" { // fork: Sessions
        return route_upload_audio(c); // fork: Sessions
    } // fork: Sessions
    if method != b"GET" && method != b"HEAD" {
        return respond_text(405, "GET only");
    }
    if !host_ok(&req) {
        qlog!("httpd: refused a request for another host");
        // TRANSLATORS: the answer to a browser that asked for the Kindle by another name than its
        // address (as a page on another site would).
        return respond_text(400, tr("use the address shown on the Kindle"));
    }
    // The target is read once: its decoded path classifies the request (a render or not, Live view or
    // not, what the log shows) and is what route answers, here or in a render child.
    let t = target_read(&path, head);
    let logged = String::from_utf8_lossy(logged_target(&path, &t)).into_owned();
    qlog!("httpd: %s %s", &String::from_utf8_lossy(&method).into_owned(), &logged);
    if !t.plain {
        // (a route's own words spelled with %-escapes: one spelling of each route is answered)
        return respond_text(400, "bad path");
    }
    if heavy(&t.path) && owners() & HTTPD_SHARE == 0 {
        route(&t); // (refused: no render for it)
        return;
    }
    if heavy(&t.path) {
        let pdf = t.path.windows(4).position(|w| w == b".pdf");
        if !head && t.path.starts_with(b"/nb/") && pdf.is_some_and(|i| i + 4 == t.path.len()) {
            if let Some(token) = query_get(&t.query, "progress", 64) {
                let d = download_begin(&token);
                with(|s| s.cl[c].download = d);
                if d.is_none() {
                    return respond_text(400, "invalid or busy download identifier");
                }
            }
        }
        with(|s| {
            s.cl[c].target = t;
            s.cl[c].st = ClientState::Queued; // start_renders() takes it from here; t0 = when the request came in
        });
        return;
    }
    route(&t);
    if method == b"HEAD" {
        with(|s| keep_headers(&mut s.cl[c].out));
    }
    with(|s| s.served += 1);
}

/// A /link request on connection c, its head (and its short body) in: the link's gate and route answer it, or hold
/// it, queue its render, or start its PDF body. The log shows its route only.
fn link_dispatch(c: usize, method: &[u8], path: &[u8]) {
    qlog!("httpd: %s %s", if method == b"POST" { "POST" } else { "(other)" }, linkhttp::logged_route(path));
    let now = now_ms();
    match linkhttp::link_request(c, now) {
        linkhttp::LinkStep::Answered => {
            // (what the computer still sends after an early answer is read and dropped, so that it reads the answer)
            let drain = body_unread(c);
            with(|s| s.cl[c].drain = drain);
        }
        linkhttp::LinkStep::Held => with(|s| {
            s.cl[c].st = ClientState::Held;
            s.cl[c].t0 = now;
        }),
        linkhttp::LinkStep::Push(p) => link_push_start(c, p),
        linkhttp::LinkStep::Render(r) => with(|s| {
            s.cl[c].link_render = Some(r);
            s.cl[c].target = Target::default();
            s.cl[c].st = ClientState::Queued;
            s.cl[c].t0 = now;
        }),
    }
    with(|s| s.served += 1);
}

/// What the log shows of request target `path` (the request line's second word), `t` being target_read's reading of it.
fn logged_target<'a>(path: &'a [u8], t: &Target) -> &'a [u8] {
    // grimoire.log goes to public bug reports: a folder's name (the user's own words) stays out,
    // however the path is spelled, and so does anything that is not a plain path (a request in
    // proxy form carries this Kindle's address).
    // Nor does Live view's code or token, nor its query at all (nor a '?' spelled as an escape: the
    // log line comes before such a path is refused); nor the link's pairing data or a signed path's query.
    let live = t.path.starts_with(b"/live") && (t.path.len() == 5 || t.path[5] == b'/' || t.path[5] == b'?');
    let link = t.path.starts_with(b"/link/");
    let bare = &path[..path.iter().position(|&b| b == b'?').unwrap_or(path.len())];
    // (the log is text: a byte that is not UTF-8 shows as U+FFFD there; it shows the path as it came,
    // which has no white space, never the decoded one)
    if path.first() != Some(&b'/') {
        b"(not a path)"
    } else if t.path.starts_with(b"/folder/") {
        if t.path.ends_with(b".zip") { b"/folder/<name>.zip" } else { b"/folder/<name>/" }
    } else if t.path.starts_with(b"/link/folder/") {
        b"/link/folder/<name>/face.png"
    } else if live || link {
        bare
    } else {
        path
    }
}

// True once the browser has hung up (the studio drops pages you flipped past).
fn peer_gone(fd: i32) -> bool {
    let mut b = 0u8;
    // SAFETY: recv writes at most one byte into the local b; MSG_PEEK leaves it queued.
    let r = unsafe { libc::recv(fd, &mut b as *mut u8 as *mut libc::c_void, 1, libc::MSG_PEEK | libc::MSG_DONTWAIT) };
    let e = errno();
    r == 0 || (r < 0 && e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR)
}

/// The target a Queued render answers: the one handle_request classified it by.
fn queued_target(c: usize) -> Target {
    with(|s| s.cl[c].target.clone())
}

/// Whether queued render `i` is a paired computer's that has LINK_RENDERS_RUNNING renders being made already.
fn link_renders_running_full(i: usize) -> bool {
    with(|s| {
        let Some(tag) = s.cl[i].link_render.as_ref().map(|r| r.tag()) else { return false };
        (0..MAX_CHILDREN).filter(|&c| s.children[c] > 0 && s.child_link[c] == Some(tag)).count() >= LINK_RENDERS_RUNNING
    })
}

/// For the tests: the next render's fork fails, as fork does when memory is short.
#[cfg(test)]
static RENDER_FORK_FAILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn render_fork_fails() -> bool {
    #[cfg(test)]
    return RENDER_FORK_FAILS.swap(false, SeqCst);
    #[cfg(not(test))]
    false
}

// Queued renders start oldest first while a child slot is free; one whose browser has gone is
// dropped before it costs a render.
fn start_renders() {
    loop {
        let mut next: Option<usize> = None;
        for i in 0..MAX_CLIENTS {
            let (st, fd, seq) = with(|s| (s.cl[i].st, s.cl[i].fd, s.cl[i].seq));
            if st != ClientState::Queued {
                continue;
            }
            if peer_gone(fd) {
                qlog!("httpd: dropped a render the browser no longer wants");
                client_close(i);
            } else if link_renders_running_full(i) {
                // (its computer has LINK_RENDERS_RUNNING renders being made: it waits, and the others go first)
            } else if next.is_none() || seq < with(|s| s.cl[next.unwrap()].seq) {
                next = Some(i);
            }
        }
        let mut slot: i32 = -1;
        for i in 0..MAX_CHILDREN {
            if with(|s| s.children[i]) <= 0 {
                slot = i as i32;
            }
        }
        let Some(next) = next else { return };
        if slot < 0 {
            return;
        }
        // (the target handle_request classified: the child answers that, never the request read again)
        let t = queued_target(next);
        with(|s| s.served += 1);
        let d = with(|s| s.cl[next].download);
        if let Some(d) = d {
            with(|s| s.download_busy[d] = true);
            shared(d).state.store(DL_PREPARING, SeqCst);
        }
        // SAFETY: fork; the child (pid 0) never returns from serve_in_child, which ends in _exit. The
        // quiet thread (display_fbink) holds no allocator or other lock across its waits, so the child
        // may allocate (PORTING.md, The process model).
        let pid = if render_fork_fails() { -1 } else { unsafe { libc::fork() } };
        if pid == 0 {
            crate::pdfimport::lock_close_in_child(); // (the import lock is the UI's: DESIGN.md 3.9)
            serve_in_child(next, &t);
        }
        if pid > 0 {
            with(|s| {
                s.children[slot as usize] = pid;
                s.child_download[slot as usize] = d;
                s.child_link[slot as usize] = s.cl[next].link_render.as_ref().map(|r| r.tag());
            });
            client_close(next); // the child owns the connection now (and the parent's copy of a render's sealer goes)
            continue;
        }
        let e = errno();
        if let Some(job) = with(|s| s.cl[next].link_render.take()) {
            // (a paired computer's render is never made in the UI process, which holds the link's keys and has none of
            // a child's caps: it is answered busy, sealed, and the computer asks again)
            qlog!("httpd: fork failed (%s), a paired computer's render is answered busy", &strerror(e));
            linkhttp::link_render_refused(next, job);
            continue;
        }
        qlog!("httpd: fork failed (%s), exporting in-process", &strerror(e));
        with(|s| {
            s.cur = next;
            s.export_here = true;
        });
        route(&t);
        with(|s| s.export_here = false);
        if let Some(d) = d {
            with(|s| s.download_busy[d] = false);
            shared(d).state.store(DL_FAILED, SeqCst);
        }
        if t.head {
            with(|s| keep_headers(&mut s.cl[next].out));
        }
    }
}

// New connections while there is room (the rest wait in the listen backlog). With every slot
// taken and someone waiting, the oldest connection that has sent nothing for 3 s makes room.
fn accept_new(now: u32) {
    loop {
        let mut c: Option<usize> = None;
        let mut idle: Option<usize> = None;
        let mut slow: Option<usize> = None;
        let mut draining: Option<usize> = None;
        with(|s| {
            for i in 0..MAX_CLIENTS {
                let k = &s.cl[i];
                if k.st == ClientState::Free {
                    c = c.or(Some(i));
                } else if k.st == ClientState::Draining {
                    // (its answer is out: what it still reads is only dropped)
                    if draining.is_none_or(|j| ms_since(now, k.t0) > ms_since(now, s.cl[j].t0)) {
                        draining = Some(i);
                    }
                } else if k.st == ClientState::Reading
                    && k.reqlen == 0
                    && ms_since(now, k.t0) > 3000
                    && idle.is_none_or(|j| k.t0 < s.cl[j].t0)
                {
                    idle = Some(i);
                } else if k.st == ClientState::Reading
                    && ms_since(now, k.born) > HEAD_SLOW_MS
                    && slow.is_none_or(|j| ms_since(now, k.born) > ms_since(now, s.cl[j].born))
                {
                    slow = Some(i);
                }
            }
        });
        // (a full table makes room: a spare connection that said nothing first, else the oldest of those draining
        // after their answer, else the oldest slow head)
        let idle = idle.or(draining).or(slow);
        let listen = with(|s| s.listen);
        let c = match c {
            Some(c) => c,
            None => {
                let Some(idle) = idle else { return };
                let mut pf = libc::pollfd { fd: listen, events: libc::POLLIN, revents: 0 };
                // SAFETY: poll reads and writes the one pollfd of the local pf.
                if unsafe { libc::poll(&mut pf, 1, 0) } <= 0 {
                    return;
                }
                client_close(idle);
                idle
            }
        };
        // SAFETY: accept on the listening socket we own, asking for no peer address.
        let fd = unsafe { libc::accept(listen, std::ptr::null_mut(), std::ptr::null_mut()) };
        if fd < 0 {
            return;
        }
        set_nonblock(fd);
        #[cfg(target_vendor = "apple")]
        {
            let one: libc::c_int = 1;
            // SAFETY: setsockopt reads sizeof(int) bytes from the local `one`, on the new socket.
            unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_NOSIGPIPE,
                    &one as *const libc::c_int as *const libc::c_void,
                    std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                );
            }
        }
        let addr = peer_ipv4(fd);
        with(|s| {
            s.seq = s.seq.wrapping_add(1);
            let seq = s.seq;
            s.cl[c] = Client { st: ClientState::Reading, fd, t0: now, seq, born: now, addr, ..Client::new() };
        });
        // One address keeps at most PER_ADDR_SLOW connections reading a head slowly or draining after an answer:
        // past that its oldest goes, so one machine cannot hold the table with heads it never finishes, nor with
        // bodies it keeps sending after their refusal.
        let crowd: Vec<usize> = with(|s| {
            let mut v: Vec<usize> = (0..MAX_CLIENTS)
                .filter(|&i| {
                    let k = &s.cl[i];
                    let slow = k.st == ClientState::Reading && ms_since(now, k.born) > HEAD_SLOW_MS;
                    i != c && (slow || k.st == ClientState::Draining) && addr.is_some() && k.addr == addr
                })
                .collect();
            v.sort_by_key(|&i| std::cmp::Reverse(ms_since(now, s.cl[i].born)));
            v
        });
        for &old in crowd.iter().take(crowd.len().saturating_sub(PER_ADDR_SLOW - 1)) {
            client_close(old);
        }
    }
}

fn client_read(c: usize, now: u32) {
    let (t0, born, head_from) = with(|s| (s.cl[c].t0, s.cl[c].born, s.cl[c].head_from));
    if ms_since(now, t0) > 30000 {
        return client_close(c); // said nothing (more) for 30 s
    }
    // (while the link keeps the server, a request's head is whole within LINK_HEAD_MS of its accept)
    let total = if owners() & HTTPD_LINK != 0 { LINK_HEAD_MS } else { HEAD_TOTAL_MS };
    if ms_since(now, born) > total || head_from.is_some_and(|f| ms_since(now, f) > HEAD_DEADLINE_MS) {
        return client_close(c); // its head took too long, however steadily it came
    }
    let (r, e) = with(|s| {
        let k = &mut s.cl[c];
        let room = k.req.len() - 1 - k.reqlen;
        // SAFETY: recv writes at most room bytes into req from reqlen on, and reqlen + room is one
        // short of the array's end.
        let r = unsafe { libc::recv(k.fd, k.req[k.reqlen..].as_mut_ptr() as *mut libc::c_void, room, 0) };
        (r, errno())
    });
    if r == 0 || (r < 0 && e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR) {
        return client_close(c);
    }
    if r < 0 {
        return; // the request has not arrived yet
    }
    let (done, full) = with(|s| {
        let k = &mut s.cl[c];
        k.reqlen += r as usize;
        k.req[k.reqlen] = 0;
        k.t0 = now;
        k.head_from.get_or_insert(now);
        let req = cbytes(&k.req[..k.reqlen]);
        (contains(req, b"\r\n\r\n") || contains(req, b"\n\n"), k.reqlen >= k.req.len() - 1)
    });
    // (a /link request's short body comes with it before it is answered: linkhttp::link_wants)
    let short = done
        && with(|s| {
            let raw = &s.cl[c].req[..s.cl[c].reqlen];
            let target = raw.iter().position(|&b| b == b' ').map(|i| &raw[i + 1..]).unwrap_or(&[]);
            target.starts_with(b"/link/") && linkhttp::link_wants(raw).is_some_and(|n| s.cl[c].reqlen < n)
        });
    if done && short && !full {
        return;
    }
    if done {
        handle_request(c);
    } else if full {
        with(|s| s.cur = c);
        respond_text(400, "request too large");
    }
}

fn client_write(c: usize, now: u32) {
    if ms_since(now, with(|s| s.cl[c].t0)) > 30000 {
        return client_close(c); // the reader stalled
    }
    let (w, e) = with(|s| {
        let k = &s.cl[c];
        let left = k.out.data.len() - k.sent;
        let chunk = left.min(256 * 1024);
        if chunk == 0 {
            return (0, 0);
        }
        // SAFETY: send reads chunk bytes from out.data[sent..], which holds left >= chunk of them.
        let w = unsafe { libc::send(k.fd, k.out.data[k.sent..].as_ptr() as *const libc::c_void, chunk, MSG_NOSIGNAL) };
        (w, errno())
    });
    if w < 0 && e != libc::EAGAIN && e != libc::EWOULDBLOCK && e != libc::EINTR {
        return client_close(c);
    }
    let finished = with(|s| {
        let k = &mut s.cl[c];
        if w > 0 {
            k.sent += w as usize;
            k.t0 = now; // progress resets the stall timer
        }
        k.sent >= k.out.data.len()
    });
    if finished && with(|s| s.cl[c].drain) {
        // (an upload refused while its body may still come: the answer is out, and what follows is dropped)
        with(|s| {
            let k = &mut s.cl[c];
            // SAFETY: shutdown of the write side of the connection's descriptor, which this module owns.
            unsafe { libc::shutdown(k.fd, libc::SHUT_WR) };
            k.st = ClientState::Draining;
            k.t0 = now;
            buf_free(&mut k.out);
        });
    } else if finished {
        client_close(c);
    }
}

/// The sessions httpd holds something for (an events answer held, a render queued or running, a PDF body coming in,
/// the Live view token): they do not idle out meanwhile.
fn link_busy_tags() -> Vec<crate::link::SessionTag> {
    let mut v = linkhttp::held_tags();
    with(|s| {
        v.extend(s.cl.iter().filter_map(|k| k.link_render.as_ref().map(|r| r.tag())));
        v.extend(s.child_link.iter().flatten().copied());
        v.extend(s.upload.link.as_ref().map(|l| l.tag));
        v.extend(s.link_live.as_ref().map(|l| l.tag));
    });
    v
}

/// Accept / read / write some work; returns quickly. Call every loop iteration while running.
pub fn httpd_poll() {
    if with(|s| s.listen) < 0 {
        return;
    }
    reap_children();
    let now = now_ms();
    // The link's discovery socket is read here, on the main loop, as the server's are: no thread of its own
    // (rust/PORTING.md section 6). It does nothing while the link is off.
    crate::linkfind::poll(now);
    // (the link's timers, with what httpd holds for its sessions; then what an ended session held goes)
    let busy = link_busy_tags();
    crate::link::tick(now, &busy);
    link_sessions_check(false);
    accept_new(now);
    for i in 0..MAX_CLIENTS {
        if with(|s| s.cl[i].st) == ClientState::Reading {
            client_read(i, now);
        }
        // (an upload's: its body, its wait for the Kindle's answer, or what follows a refusal of it)
        match with(|s| s.cl[i].st) {
            ClientState::Body if upload_is_link() => link_body(i, now),
            ClientState::Body => client_body(i, now),
            ClientState::Waiting => client_waiting(i, now),
            ClientState::Draining => client_drain(i, now),
            ClientState::Held => {
                if peer_gone(with(|s| s.cl[i].fd)) {
                    client_close(i);
                } else {
                    linkhttp::link_held(i, now);
                }
            }
            _ => {}
        }
        if with(|s| s.cl[i].st) == ClientState::Writing {
            client_write(i, now);
        }
        let (st, t0) = with(|s| (s.cl[i].st, s.cl[i].t0));
        if st == ClientState::Queued && ms_since(now, t0) > 120000 {
            client_close(i); // waited two minutes: gone
        }
    }
    start_renders();
}

const MAX_ADDRS: usize = 32;

/// inet_pton(AF_INET, text, ...) == 1: four decimal numbers of one to three digits, 255 at most, no
/// leading zero but a lone 0 (the C library's rule, which std's parser applies too).
fn inet_pton4(text: &[u8]) -> bool {
    std::str::from_utf8(cbytes(text)).is_ok_and(|t| t.parse::<Ipv4Addr>().is_ok())
}

#[cfg(feature = "sim")]
// Tests: GRIMOIRE_SIM_ADDRS="wlan0=192.168.0.20,usb0=192.168.15.244" stands in for the machine's
// own interfaces ("" for none), so the Share screen can be laid out with any set of addresses.
fn sim_addrs(spec: &[u8], out: &mut [NetAddr], max: i32) -> i32 {
    // char buf[512]
    let spec = cbytes(spec);
    let spec = &spec[..spec.len().min(511)];
    let mut n = 0i32;
    // strtok_r(buf, ", ", ...): tokens between runs of commas and spaces
    for t in spec.split(|&b| b == b',' || b == b' ').filter(|t| !t.is_empty()) {
        if n >= max {
            break;
        }
        let Some(eq) = t.iter().position(|&b| b == b'=') else { continue };
        if eq == 0 {
            continue;
        }
        let ip = &t[eq + 1..];
        if !inet_pton4(ip) {
            continue;
        }
        out[n as usize].ifname.set_bytes(&t[..eq]);
        out[n as usize].ip.set_bytes(ip);
        n += 1;
    }
    n
}

// Every UP, non-loopback IPv4 address, in the order the system lists its interfaces.
fn collect_addrs(out: &mut [NetAddr], max: i32) -> i32 {
    #[cfg(feature = "sim")]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Some(spec) = std::env::var_os("GRIMOIRE_SIM_ADDRS") {
            return sim_addrs(spec.as_bytes(), out, max);
        }
    }
    let mut ifs: *mut libc::ifaddrs = std::ptr::null_mut();
    let mut n = 0i32;
    // SAFETY: getifaddrs stores the head of a list it allocates into the local ifs.
    if unsafe { libc::getifaddrs(&mut ifs) } != 0 {
        return 0;
    }
    let mut i = ifs;
    while !i.is_null() && n < max {
        // SAFETY: i is a node of the list getifaddrs returned, which stays valid until freeifaddrs.
        let ifa = unsafe { &*i };
        i = ifa.ifa_next;
        if ifa.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: ifa_addr is not null and points at a sockaddr, whose family field says what follows.
        if unsafe { (*ifa.ifa_addr).sa_family } as i32 != libc::AF_INET {
            continue;
        }
        if ifa.ifa_flags & libc::IFF_UP as u32 == 0 || ifa.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
            continue;
        }
        // SAFETY: the family is AF_INET, so ifa_addr points at a sockaddr_in (read unaligned to ask
        // nothing of the allocation).
        let sa: libc::sockaddr_in = unsafe { std::ptr::read_unaligned(ifa.ifa_addr as *const libc::sockaddr_in) };
        // (inet_ntop of an IPv4 address is its four bytes in decimal, with dots; s_addr is in network order)
        let ip = Ipv4Addr::from(u32::from_be(sa.sin_addr.s_addr)).to_string();
        out[n as usize].ip.set(&ip);
        let name = if ifa.ifa_name.is_null() {
            &[][..]
        } else {
            // SAFETY: ifa_name is a NUL-terminated string owned by the list.
            unsafe { CStr::from_ptr(ifa.ifa_name) }.to_bytes()
        };
        out[n as usize].ifname.set_bytes(name);
        // usb0 on a Kindle is the USBNetwork link (192.168.15.x); still useful, keep it.
        n += 1;
    }
    // SAFETY: frees the list getifaddrs allocated, once; nothing points into it after this.
    unsafe { libc::freeifaddrs(ifs) };
    n
}

/// Best-effort list of this device's IPv4 addresses (non-loopback), "a.b.c.d" each.
pub fn net_ipv4_addrs(out: &mut Vec<String>, max: i32) -> i32 {
    let mut all = [NetAddr::default(); MAX_ADDRS];
    let n = collect_addrs(&mut all, if max < MAX_ADDRS as i32 { max } else { MAX_ADDRS as i32 });
    out.clear();
    for a in all.iter().take(n.max(0) as usize) {
        out.push(a.ip.as_str().to_string());
    }
    n
}

/// The same addresses with the interface each is on, Wi-Fi first: wlan*, then en* and eth*, then
/// the rest, usb* (USBNetwork) last. The launcher opens the share port on wlan0 only.
#[derive(Clone, Copy, Debug, Default)]
pub struct NetAddr {
    /// "a.b.c.d"
    pub ip: FixedStr<16>,
    /// "wlan0"
    pub ifname: FixedStr<16>,
}

// Wi-Fi is what a phone can reach (and the only interface the launcher opens the port on).
fn if_rank(name: &[u8]) -> i32 {
    if name.starts_with(b"wlan") {
        return 0;
    }
    if name.starts_with(b"en") || name.starts_with(b"eth") {
        return 1;
    }
    if name.starts_with(b"usb") {
        return 3;
    }
    2
}

pub fn net_ipv4_list(out: &mut [NetAddr]) -> i32 {
    let max = out.len() as i32;
    let mut all = [NetAddr::default(); MAX_ADDRS];
    let mut n = collect_addrs(&mut all, MAX_ADDRS as i32); // all of them: the wlan0 one may come last
    for i in 1..n as usize {
        // stable: the system's order within a rank
        let t = all[i];
        let mut j = i;
        while j > 0 && if_rank(all[j - 1].ifname.as_bytes()) > if_rank(t.ifname.as_bytes()) {
            all[j] = all[j - 1];
            j -= 1;
        }
        all[j] = t;
    }
    if n > max {
        n = if max < 0 { 0 } else { max };
    }
    out[..n as usize].copy_from_slice(&all[..n as usize]);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    // A download made a second time (no room for a spool) takes exactly the length the first making said:
    // more is refused, and less is seen by the caller (the 2.1.0-beta.2 fix round, the notebook PDF's lows).
    #[test]
    fn a_second_making_gives_exactly_the_length_said() {
        let mut got = Buf::default();
        let mut to = BufSink(&mut got);
        let mut exact = ExactSink { to: &mut to, left: 10 };
        assert!(exact.put(b"0123"));
        assert!(!exact.put(b"4567890"), "past the length said: refused");
        assert!(exact.put(b"456789"));
        assert_eq!(exact.left, 0);
        assert!(!exact.put(b"x"));
        assert_eq!(got.data, b"0123456789");
        let mut got = Buf::default();
        let mut to = BufSink(&mut got);
        let mut short = ExactSink { to: &mut to, left: 10 };
        assert!(short.put(b"0123"));
        assert_eq!(short.left, 6, "a shorter second making is seen: the answer fails");
    }

    fn esc(s: &[u8]) -> String {
        let mut b = Buf::default();
        html_esc(&mut b, s);
        String::from_utf8(b.data).unwrap()
    }
    fn bold(s: &[u8]) -> String {
        let mut b = Buf::default();
        html_esc_bold(&mut b, s);
        String::from_utf8(b.data).unwrap()
    }
    fn json(s: &[u8]) -> String {
        let mut b = Buf::default();
        json_str(&mut b, s);
        String::from_utf8(b.data).unwrap()
    }

    #[test]
    fn live_keys_header_is_exact_and_bounded() {
        assert_eq!(parse_live_key(b"44,1,1"), Some([44, 1, 1]));
        for bad in [b"1,2".as_slice(), b"1,2,3,4", b"+1,0,1", b"1, 0,1", b"1,0,1x", b"1,0,", b"999999999999,0,1"] {
            assert_eq!(parse_live_key(bad), None);
        }
    }

    #[test]
    fn text_is_escaped_for_html_and_for_json() {
        assert_eq!(esc(b"<a href=\"x\">&'"), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
        assert_eq!(esc(b"ab\0cd"), "ab");
        assert_eq!(json(b"a\"b\\c<d>&e\n\x01"), "\"a\\\"b\\\\c\\u003cd\\u003e\\u0026e\\u000a\\u0001\"");
        let mut b = Buf::default();
        url_esc(&mut b, "a b/\u{e9}-_.~".as_bytes());
        assert_eq!(b.data, b"a%20b%2F%C3%A9-_.~");
    }

    #[test]
    fn gothic_bold_leaves_accents_without_the_shadow() {
        // the letters past ASCII (U+00C0 to U+1FFF but the signs x and /) go in spans of class na
        assert_eq!(bold("\u{dc}ber".as_bytes()), "<span class=na>\u{dc}</span>ber");
        assert_eq!(bold("caf\u{e9} x".as_bytes()), "caf<span class=na>\u{e9}</span> x");
        assert_eq!(bold("a \u{d7} b \u{f7} c".as_bytes()), "a \u{d7} b \u{f7} c");
        assert_eq!(bold("\u{3b1}\u{3b2}\u{3b3} abc".as_bytes()), "<span class=na>\u{3b1}\u{3b2}\u{3b3}</span> abc");
        assert_eq!(bold("\u{2014} <b>".as_bytes()), "\u{2014} &lt;b&gt;");
        assert!(accented_letter("\u{c0}".as_bytes()) && !accented_letter("\u{bf}".as_bytes()) && !accented_letter(b"a"));
        assert!(accented_letter("\u{1fff}".as_bytes()) && !accented_letter("\u{2000}".as_bytes()));
        // a cut character at the end reads as the C reads it: its continuation byte is 0
        assert!(accented_letter(b"\xc3") && !accented_letter(b""));
        // the Classic style has no shadow to spare
        with(|s| s.gothic = false);
        assert_eq!(bold("\u{dc}ber".as_bytes()), "\u{dc}ber");
        with(|s| s.gothic = true);
    }

    #[test]
    fn urls_decode_as_strtol_reads_them() {
        assert_eq!(url_decode(b"a%20b+c"), b"a b c");
        assert_eq!(url_decode(b"%41%4a%4A"), b"AJJ");
        assert_eq!(url_decode(b"%2e%2e"), b"..");
        // too short to be an escape: kept as it is
        assert_eq!(url_decode(b"%"), b"%");
        assert_eq!(url_decode(b"100%"), b"100%");
        assert_eq!(url_decode(b"a%4"), b"a%4");
        // strtol reads a sign and white space, and 0 for no digits: a NUL, which ends the C string
        assert_eq!(url_decode(b"ab%zzcd"), b"ab");
        assert_eq!(url_decode(b"ab%00cd"), b"ab");
        assert_eq!(url_decode(b"a%0xb"), b"a");
        assert_eq!(url_decode(b"% 1x"), b"\x01x");
        assert_eq!(url_decode(b"%+fx"), b"\x0fx");
        assert_eq!(url_decode(b"%-1x"), b"\xffx");
        assert_eq!(url_decode(b"%-fx"), b"\xf1x");
        assert_eq!(url_decode(b"%ff"), b"\xff");
        assert_eq!(url_decode(b"a\0b"), b"a");
    }

    #[test]
    fn query_values_are_cut_then_decoded() {
        let q = b"a=1&layer=ink&f=2";
        assert_eq!(query_get(q, "layer", 16).unwrap(), b"ink");
        assert_eq!(query_get(q, "a", 16).unwrap(), b"1");
        assert_eq!(query_get(q, "f", 16).unwrap(), b"2");
        assert_eq!(query_get(q, "g", 16), None);
        assert_eq!(query_get(b"layer=in%6b", "layer", 16).unwrap(), b"ink");
        // the first of two wins, a longer key or one without = is another key
        assert_eq!(query_get(b"p=2&p=3", "p", 32).unwrap(), b"2");
        assert_eq!(query_get(b"layerx=1&layer=2", "layer", 32).unwrap(), b"2");
        assert_eq!(query_get(b"layer&f=1", "layer", 32), None);
        assert_eq!(query_get(b"x=1&&f=2", "f", 8).unwrap(), b"2");
        assert_eq!(query_get(b"f=", "f", 8).unwrap(), b"");
        // cap - 1 bytes of it, before the decoding (a cut escape stays as it is)
        assert_eq!(query_get(b"p=123456", "p", 4).unwrap(), b"123");
        assert_eq!(query_get(b"p=1%32", "p", 4).unwrap(), b"1%3");
        assert_eq!(query_get(b"", "p", 4), None);
    }

    #[test]
    fn the_request_line_is_read_as_sscanf_reads_it() {
        let m = |s: &[u8]| scan_request_line(s).map(|(a, b)| (String::from_utf8(a).unwrap(), String::from_utf8(b).unwrap()));
        assert_eq!(m(b"GET /x HTTP/1.0\r\n\r\n"), Some(("GET".into(), "/x".into())));
        assert_eq!(m(b"  GET \t /api/list.json   HTTP/1.0"), Some(("GET".into(), "/api/list.json".into())));
        assert_eq!(m(b"\r\nGET / x"), Some(("GET".into(), "/".into())));
        // a first word of more than 7 bytes goes on as the second
        assert_eq!(m(b"GETTTTTTTT /x"), Some(("GETTTTT".into(), "TTT".into())));
        assert_eq!(m(b"GET"), None);
        assert_eq!(m(b"GET \r\n\r\n"), None);
        assert_eq!(m(b""), None);
        assert_eq!(m(b"GET /a\0b HTTP/1.0"), Some(("GET".into(), "/a".into())));
        let long = format!("GET /{} HTTP/1.0", "a".repeat(700));
        assert_eq!(m(long.as_bytes()).unwrap().1.len(), 599);
    }

    #[test]
    fn a_page_number_is_scanned_as_percent_d() {
        assert_eq!(scan_page_png(b"/1.png"), Some((1, 6)));
        assert_eq!(scan_page_png(b"/ 12.png"), Some((12, 8)));
        assert_eq!(scan_page_png(b"/+3.png"), Some((3, 7)));
        assert_eq!(scan_page_png(b"/-1.png"), Some((-1, 7)));
        assert_eq!(scan_page_png(b"/007.png"), Some((7, 8)));
        // musl keeps the low 32 bits of what it read
        assert_eq!(scan_page_png(b"/4294967297.png"), Some((1, 15)));
        // the format must match to its end; what follows is the caller's to refuse
        assert_eq!(scan_page_png(b"/1.pngx"), Some((1, 6)));
        for no in [&b"/.png"[..], b"1.png", b"/1png", b"/1.PNG", b"/1.pn", b"/x.png", b"/", b"", b"/+.png", b"/1,png"] {
            assert_eq!(scan_page_png(no), None, "{:?}", String::from_utf8_lossy(no));
        }
    }

    #[test]
    fn numbers_are_read_as_strtol_and_atoi_read_them() {
        assert_eq!(strtol10(b"12"), 12);
        assert_eq!(strtol10(b"  -7x"), -7);
        assert_eq!(strtol10(b"+5"), 5);
        assert_eq!(strtol10(b"x5"), 0);
        assert_eq!(strtol10(b""), 0);
        assert_eq!(strtol10(b"99999999999999999999999"), i64::MAX);
        assert_eq!(strtol10(b"-99999999999999999999999"), -i64::MAX);
        assert_eq!(atoi(b"3"), 3);
        assert_eq!(atoi(b"99999999999"), i32::MAX);
        assert_eq!(atoi(b"abc"), 0);
        assert_eq!(atoi(b"2abc"), 2);
    }

    #[test]
    fn headers_are_found_by_name_after_the_request_line() {
        let req = b"GET / HTTP/1.0\r\nCookie: a=1\r\nhost:\t10.0.0.1 \r\nX-Cookie: no\r\n\r\n";
        assert_eq!(header_get(req, "Cookie", 1024).unwrap(), b"a=1");
        assert_eq!(header_get(req, "HOST", 1024).unwrap(), b"10.0.0.1 ");
        assert_eq!(header_get(req, "Accept", 1024), None);
        // the request line is not a header, and a value of cap bytes or more is refused
        assert_eq!(header_get(b"Cookie: x\r\n\r\n", "Cookie", 1024), None);
        assert_eq!(header_get(b"GET /\r\nCookie: abcd\r\n\r\n", "Cookie", 4), None);
        assert_eq!(header_get(b"GET /\r\nCookie: abc\r\n\r\n", "Cookie", 4).unwrap(), b"abc");
        assert_eq!(header_get(b"GET /\nCookie:x\n\n", "Cookie", 4).unwrap(), b"x");
        assert_eq!(header_get(b"GET /\r\nCookie : x\r\n\r\n", "Cookie", 8), None);
    }

    #[test]
    fn only_the_kindles_own_address_is_a_host() {
        let ok = |h: &str| host_ok(format!("GET / HTTP/1.0\r\nHost: {h}\r\n\r\n").as_bytes());
        assert!(host_ok(b"GET / HTTP/1.0\r\n\r\n"));
        assert!(ok("192.168.0.20:8765") && ok("192.168.0.20") && ok("localhost") && ok("localhost:80"));
        assert!(ok("[::1]:8765") && ok("[fe80::1]"));
        assert!(!ok("evil.example.com") && !ok("evil.example.com:8765") && !ok("LOCALHOST.") && !ok("1.2.3") && !ok("256.1.1.1") && !ok("1.2.3.4.5"));
        assert!(!ok("") && !ok(&"1".repeat(128)) && !ok("::1"));
        assert!(host_ok(b"GET / HTTP/1.0\nhOsT:\t10.0.0.1\n\n"));
        // the first Host header decides
        assert!(host_ok(b"GET / HTTP/1.0\r\nHost: 1.2.3.4\r\nHost: evil.com\r\n\r\n"));
        assert!(!host_ok(b"GET / HTTP/1.0\r\nHost: evil.com\r\nHost: 1.2.3.4\r\n\r\n"));
        assert!(!host_ok(b"GET / HTTP/1.0\r\nHost : 1.2.3.4\r\nHost: evil.com\r\n\r\n"));
    }

    #[test]
    fn renders_are_the_requests_that_take_a_child() {
        let heavy_target = |t: &str| heavy(&target_read(t.as_bytes(), false).path);
        for yes in ["/all.zip", "/all.zip?x", "/folder/x", "/folder/", "/nb/id.pdf", "/nb/id.zip", "/nb/id/1.png", "/nb/id/1.png?f=2", "/nb/id.pdf?progress=1"] {
            assert!(heavy_target(yes), "{yes}");
        }
        for no in ["/", "/nb/id", "/nb/id/studio", "/nb/id/thumb.png", "/nb/id/studio?p=2", "/font/x.zip", "/api/list.json", "/live", "/icon.svg", "/ALL.ZIP", "/nb/id?x=.pdf"] {
            assert!(!heavy_target(no), "{no}");
        }
    }

    #[test]
    fn a_target_is_decoded_once_and_its_route_words_are_plain() {
        let t = target_read(b"/folder/Work%20%26%20%3CPlay%3E.zip?x=%31", true);
        assert_eq!(t, Target { head: true, path: b"/folder/Work & <Play>.zip".to_vec(), query: b"x=%31".to_vec(), plain: true });
        let plain = |raw: &str| target_read(raw.as_bytes(), false).plain;
        // names a route carries may be spelled with escapes (and a '+' is a space there, as the C reads it)
        for ok in [
            "/", "/index.html", "/icon.svg?v=1", "/api/list.json", "/live", "/live/pair?code=123%20456", "/all.zip",
            "/folder/Work%20%26%20%3CPlay%3E.zip", "/folder/a+b.zip", "/folder/a%2Ezip.zip", "/folder/x",
            "/font/jersey10%2Ettf", "/api/download/%61b", "/nb/id", "/nb/id/", "/nb/a%62c.pdf", "/nb/id/%201.png",
            "/nb/id/%2B1.png?f=2", "/nb/%zz", "/nb/id/studio?p=%32", "/nb/id/thumb.png", "http://10.0.0.1/",
            "/link/folder/Work/face.png", "/link/folder/Work%2FSide%20notes/face.png", "/link/folder/a%2Eb/face.png",
        ] {
            assert!(plain(ok), "{ok}");
        }
        // a route's own words never are, nor a '.' or '/' that moves where a name ends
        for no in [
            "/%61ll.zip", "/all%2Ezip", "/all.zi%70", "/all.zip+", "/%2Fall.zip", "%2Fall.zip", "/index%2Ehtml", "/api/list%2Ejson",
            "/live%2Fstream", "/l%69ve", "/fo%6Cder/x.zip", "/folder%2Fx.zip", "/folder/x%2Ezip", "/folder/x.zi%70",
            "/f%6Fnt/x", "/api%2Fdownload/x", "/n%62/id.pdf", "/nb%2Fid.pdf", "/nb/id%2Epdf", "/nb/id.%70df", "/nb/id%2Ezip",
            "/nb/id/1%2Epng", "/nb/id/1.pn%67", "/nb/id%2F1.png", "/nb/id/studi%6F", "/nb/id/thumb%2Epng",
            "/nb/id%2Fthumb.png", "/nb/%2e%2e/x", "/l%69nk/folder/x/face.png", "/link%2Ffolder/x/face.png",
            "/link/folder/x%2Fface.png", "/link/folder/x/face%2Epng", "/link/folder/x/fac%65.png", "/link/folder/x%2Fface%2Epng",
            "/link/m%61nifest", "/link/notebook/id%2Fpage/1.png",
        ] {
            assert!(!plain(no), "{no}");
        }
    }

    /// A path in parts: (bytes, whether they are a name the route carries rather than its own words).
    type Spelled = &'static [(&'static str, bool)];
    const RENDERS: [Spelled; 6] = [
        &[("/all.zip", false)],
        &[("/folder/", false), ("Work", true), (".zip", false)],
        &[("/nb/", false), ("id", true), (".pdf", false)],
        &[("/nb/", false), ("id", true), (".zip", false)],
        &[("/nb/", false), ("id", true), ("/", false), ("12", true), (".png", false)],
        &[("/nb/", false), ("id", true), ("/", false), ("3", true), (".png", false)],
    ];

    #[test]
    fn every_render_spelled_any_way_is_a_render_or_refused() {
        let esc = |b: u8, lower: bool| if lower { format!("%{b:02x}") } else { format!("%{b:02X}") };
        for parts in RENDERS {
            let path: String = parts.iter().map(|p| p.0).collect();
            assert!(heavy(path.as_bytes()), "{path}");
            // every byte spelled as an escape, one at a time (both cases of hex), then all of them at once
            let mut spellings: Vec<(String, bool)> = Vec::new();
            let mut at = 0;
            for &(part, name) in parts.iter() {
                for k in 0..part.len() {
                    for lower in [false, true] {
                        let b = path.as_bytes()[at + k];
                        let s = format!("{}{}{}", &path[..at + k], esc(b, lower), &path[at + k + 1..]);
                        spellings.push((s, name));
                    }
                }
                at += part.len();
            }
            spellings.push((path.bytes().map(|b| esc(b, false)).collect(), false));
            spellings.push((path.clone(), true));
            for (s, plain) in spellings {
                for q in ["", "?f=2", "?progress=ab"] {
                    let raw = format!("{s}{q}");
                    let t = target_read(raw.as_bytes(), false);
                    // the decoded path is the one value, and it is a render however it was spelled
                    assert_eq!(t.path, path.as_bytes(), "{raw}");
                    assert!(heavy(&t.path), "{raw}");
                    // a route's own words spelled otherwise are refused; a name so spelled is not
                    assert_eq!(t.plain, plain, "{raw}");
                }
            }
        }
    }

    /// handle_request on a request line in connection 0, with Share keeping the server.
    fn handled(line: &str) -> (ClientState, Target, Vec<u8>) {
        with(|s| {
            s.owners = HTTPD_SHARE;
            s.cl[0] = Client { st: ClientState::Reading, fd: -1, ..Client::new() };
            let req = format!("{line}\r\n\r\n");
            s.cl[0].req[..req.len()].copy_from_slice(req.as_bytes());
            s.cl[0].reqlen = req.len();
        });
        handle_request(0);
        with(|s| (s.cl[0].st, s.cl[0].target.clone(), s.cl[0].out.data.clone()))
    }

    /// The server's state back as it was before a test drove it (tests share a thread when they run one at a time).
    fn state_reset() {
        with(|s| *s = State::default());
    }

    #[test]
    fn a_queued_render_answers_the_target_it_was_classified_by() {
        for parts in RENDERS {
            let path: String = parts.iter().map(|p| p.0).collect();
            for (raw, head) in [(path.clone(), false), (format!("{path}?f=2"), true)] {
                let method = if head { "HEAD" } else { "GET" };
                let (st, t, _) = handled(&format!("{method} {raw} HTTP/1.0"));
                assert_eq!(st, ClientState::Queued, "{raw}");
                assert!(heavy(&t.path), "{raw}");
                // what the child (or the in-process answer when the fork fails) routes is what was classified
                assert_eq!(queued_target(0), target_read(raw.as_bytes(), head), "{raw}");
                assert_eq!(queued_target(0).path, path.as_bytes(), "{raw}");
            }
            // a route's words spelled with an escape: refused here, never queued and never routed
            let first_word = parts[0].0;
            let raw = format!("%{:02X}{}{}", first_word.as_bytes()[0], &first_word[1..], &path[first_word.len()..]);
            let (st, t, out) = handled(&format!("GET {raw} HTTP/1.0"));
            assert_eq!(st, ClientState::Writing, "{raw}");
            assert!(out.starts_with(b"HTTP/1.0 400 ") && out.ends_with(b"bad path\n"), "{raw}");
            assert_eq!(t, Target::default(), "{raw}");
        }
        state_reset();
    }

    #[test]
    fn an_export_is_made_in_the_ui_process_only_when_the_fork_failed() {
        for raw in ["/all.zip", "/folder/x.zip"] {
            with(|s| {
                s.owners = HTTPD_SHARE;
                s.cur = 0;
                s.cl[0] = Client { st: ClientState::Reading, fd: -1, ..Client::new() };
            });
            route(&target_read(raw.as_bytes(), false));
            let out = with(|s| s.cl[0].out.data.clone());
            assert!(out.starts_with(b"HTTP/1.0 500 "), "{raw}: {}", String::from_utf8_lossy(&out));
        }
        state_reset();
    }

    /// Every route reads the request as the C string it is: a header after a NUL is no header (here a second Host
    /// that would be refused, or a Cookie), whatever bytes follow it in the buffer.
    #[test]
    fn a_route_reads_the_request_up_to_its_first_nul() {
        let req = b"GET /live HTTP/1.1\r\nHost: 10.0.0.2:8765\r\n\0Host: evil.example\r\nCookie: grimoire_session=x\r\n\r\n";
        with(|s| {
            s.cur = 0;
            s.cl[0] = Client { st: ClientState::Reading, fd: -1, ..Client::new() };
            s.cl[0].req[..req.len()].copy_from_slice(req);
            s.cl[0].reqlen = req.len();
        });
        let seen = cur_req();
        assert_eq!(seen, b"GET /live HTTP/1.1\r\nHost: 10.0.0.2:8765\r\n");
        assert!(host_ok(&seen));
        assert_eq!(header_get(&seen, "Cookie", 1024), None);
        state_reset();
    }

    /// A request on connection 0 with the server held by `owners`, handled: its state and what it answered.
    fn handled_as(owners: u32, req: &str) -> Vec<u8> {
        with(|s| {
            s.owners = owners;
            s.cl[0] = Client { st: ClientState::Reading, fd: -1, ..Client::new() };
            s.cl[0].req[..req.len()].copy_from_slice(req.as_bytes());
            s.cl[0].reqlen = req.len();
        });
        handle_request(0);
        with(|s| s.cl[0].out.data.clone())
    }

    /// A head must come whole: a connection is closed 10 s after its first byte, or 30 s after it was accepted,
    /// without its blank line, however steadily it drips. One address keeps at most four slow heads (a fifth closes
    /// its oldest), and a full table makes room by closing the oldest slow head.
    #[test]
    fn heads_have_a_deadline_and_one_address_cannot_hold_the_table() {
        use std::os::fd::AsRawFd;
        state_reset();
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        l.set_nonblocking(true).expect("nonblocking");
        let at = l.local_addr().expect("address");
        with(|s| {
            s.listen = l.as_raw_fd();
            s.owners = HTTPD_SHARE;
        });
        let reading = || with(|s| (0..MAX_CLIENTS).filter(|&i| s.cl[i].st == ClientState::Reading).collect::<Vec<_>>());
        // (a connection made is in the listen queue a moment later, not at once, on a busy machine: accept until it is)
        let accept_until = |now: u32, done: &dyn Fn() -> bool| {
            for _ in 0..400 {
                accept_new(now);
                if done() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("a connection never reached the listen queue");
        };
        let close_all = || {
            for i in 0..MAX_CLIENTS {
                client_close(i);
            }
        };
        // its first byte came at 1 s: 10 s later it is still read, a moment after that it is closed
        let _a = std::net::TcpStream::connect(at).expect("connect");
        accept_until(1_000, &|| reading().len() == 1);
        let c = reading()[0];
        assert!(with(|s| s.cl[c].addr) == Some(Ipv4Addr::LOCALHOST));
        with(|s| s.cl[c].head_from = Some(1_000));
        with(|s| s.cl[c].t0 = 11_000);
        client_read(c, 11_000);
        assert_eq!(with(|s| s.cl[c].st), ClientState::Reading);
        with(|s| s.cl[c].t0 = 11_001);
        client_read(c, 11_001);
        assert_eq!(with(|s| s.cl[c].st), ClientState::Free, "a head dripped past its deadline");
        // no blank line 30 s after the accept, whatever came meanwhile
        let _b = std::net::TcpStream::connect(at).expect("connect");
        accept_until(1_000, &|| reading().len() == 1);
        let c = reading()[0];
        with(|s| s.cl[c].t0 = 31_000);
        client_read(c, 31_000);
        assert_eq!(with(|s| s.cl[c].st), ClientState::Reading);
        with(|s| s.cl[c].t0 = 31_001);
        client_read(c, 31_001);
        assert_eq!(with(|s| s.cl[c].st), ClientState::Free, "no head 30 s after the accept");
        // one address: four slow heads, and a fifth connection closes the oldest
        let streams: Vec<_> = (0..4).map(|_| std::net::TcpStream::connect(at).expect("connect")).collect();
        accept_until(0, &|| reading().len() == 4);
        let oldest = reading()[0];
        with(|s| s.cl[oldest].born = u32::MAX - 500);
        let _e = std::net::TcpStream::connect(at).expect("connect");
        accept_until(2_000, &|| with(|s| s.cl.iter().any(|c| c.st == ClientState::Reading && c.born == 2_000)));
        let now_reading = reading();
        assert_eq!(now_reading.len(), 4, "at most four of one address's heads");
        assert!(with(|s| s.cl[oldest].st != ClientState::Reading || s.cl[oldest].born == 2_000), "its oldest went");
        drop(streams);
        close_all();
        // a full table of slow heads from many addresses: the oldest goes for a new connection
        with(|s| {
            for i in 0..MAX_CLIENTS {
                s.cl[i] = Client { st: ClientState::Reading, fd: -1, reqlen: 3, t0: 4_000, born: 1_000, addr: Some(Ipv4Addr::new(10, 0, 0, i as u8)), ..Client::new() };
            }
            s.cl[7].born = 500;
        });
        let _f = std::net::TcpStream::connect(at).expect("connect");
        accept_until(5_000, &|| with(|s| s.cl.iter().any(|c| c.born == 5_000)));
        assert_eq!(with(|s| (s.cl[7].born, s.cl[7].fd >= 0)), (5_000, true), "the oldest slow head made room");
        close_all();
        with(|s| s.listen = -1);
        state_reset();
    }

    /// An early answer drains what follows only when the request's body is not all in; connections draining count
    /// against their address as slow heads do, and a full table makes room with the oldest of them.
    #[test]
    fn only_an_unread_body_drains_and_draining_cannot_hold_the_table() {
        use std::os::fd::AsRawFd;
        state_reset();
        link_ready(31);
        // a refusal whose body came whole closes once it is out; one whose body is still to come drains
        let (st, _) = link_handled(&sealed_head("/link/v2/library", &[0; 16], 1, 300), &[0u8; 300]);
        assert_eq!(st, ClientState::Writing);
        assert!(!with(|s| s.cl[0].drain), "nothing left to read");
        let (st, out) = link_handled(&sealed_head("/link/v2/library", &[0; 16], 1, 70_000), &[0u8; 300]);
        assert_eq!(st, ClientState::Writing, "{}", String::from_utf8_lossy(&out));
        assert!(with(|s| s.cl[0].drain), "the rest of the body is read and dropped");
        client_close(0);
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        l.set_nonblocking(true).expect("nonblocking");
        let at = l.local_addr().expect("address");
        with(|s| {
            s.listen = l.as_raw_fd();
            s.owners = HTTPD_SHARE;
        });
        let accept_until = |now: u32, done: &dyn Fn() -> bool| {
            for _ in 0..400 {
                accept_new(now);
                if done() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("a connection never reached the listen queue");
        };
        // one address: four draining, and a new connection from it closes the oldest
        with(|s| {
            for i in 0..4 {
                s.cl[i] = Client { st: ClientState::Draining, fd: -1, t0: 1_000 + i as u32, born: 900 + i as u32, addr: Some(Ipv4Addr::LOCALHOST), ..Client::new() };
            }
        });
        let _a = std::net::TcpStream::connect(at).expect("connect");
        accept_until(2_000, &|| with(|s| s.cl.iter().any(|c| c.st == ClientState::Reading && c.born == 2_000)));
        assert_eq!(with(|s| s.cl.iter().filter(|c| c.st == ClientState::Draining).count()), 3, "at most four of one address's");
        assert_ne!(with(|s| s.cl[0].st), ClientState::Draining, "its oldest went");
        for i in 0..MAX_CLIENTS {
            client_close(i);
        }
        // a full table, draining from many addresses: the oldest of them makes room
        with(|s| {
            for i in 0..MAX_CLIENTS {
                s.cl[i] = Client { st: ClientState::Draining, fd: -1, t0: 3_000, born: 3_000, addr: Some(Ipv4Addr::new(10, 0, 1, i as u8)), ..Client::new() };
            }
            s.cl[5].t0 = 2_500;
        });
        let _b = std::net::TcpStream::connect(at).expect("connect");
        accept_until(4_000, &|| with(|s| s.cl.iter().any(|c| c.born == 4_000)));
        assert_eq!(with(|s| (s.cl[5].st, s.cl[5].born)), (ClientState::Reading, 4_000), "the oldest draining made room");
        for i in 0..MAX_CLIENTS {
            client_close(i);
        }
        with(|s| s.listen = -1);
        state_reset();
    }

    /// While the link alone keeps the server only /link/ is answered: Share's pages, the fonts and Live view's
    /// page are not there to reach.
    #[test]
    fn the_link_alone_answers_only_link_routes() {
        let get = |owners: u32, path: &str| handled_as(owners, &format!("GET {path} HTTP/1.1\r\nHost: 10.0.0.2:8765\r\n\r\n"));
        for path in ["/", "/api/list.json", "/font/a.woff2", "/live", "/icon.svg", "/nb/abc/1.png"] {
            let out = get(HTTPD_LINK, path);
            assert!(out.starts_with(b"HTTP/1.0 404 "), "{path}: {}", String::from_utf8_lossy(&out));
        }
        assert!(get(HTTPD_LINK, "/link/manifest").starts_with(b"HTTP/1.0 403 "), "the link's own: the 2.4 form refused");
        assert!(get(HTTPD_LINK | HTTPD_LIVE, "/live").starts_with(b"HTTP/1.0 200 "), "Live view's own while it runs");
        assert!(get(HTTPD_LINK | HTTPD_SHARE, "/icon.svg").starts_with(b"HTTP/1.0 200 "), "Share's while it is open");
        // Live view for a paired computer alone: nothing outside /link/ without its token, from its address
        httpd_live_for_link(true);
        for path in ["/live", "/live/stream", "/icon.svg", "/font/a.woff2", "/"] {
            let out = get(HTTPD_LINK | HTTPD_LIVE, path);
            assert!(out.starts_with(b"HTTP/1.0 404 "), "{path}: {}", String::from_utf8_lossy(&out));
        }
        assert!(get(HTTPD_LINK | HTTPD_LIVE | HTTPD_SHARE, "/icon.svg").starts_with(b"HTTP/1.0 200 "), "Share open");
        httpd_live_for_link(false);
        assert!(get(HTTPD_LINK | HTTPD_LIVE, "/live").starts_with(b"HTTP/1.0 200 "), "Share's Live view");
        state_reset();
    }

    /// The log never shows a folder's name, Live view's codes or a link's query, however the target is spelled: a link
    /// folder face shows as `/link/folder/<name>/face.png`, the link's other routes without their query.
    #[test]
    fn the_log_leaves_names_and_codes_out() {
        let shown = |raw: &str| String::from_utf8_lossy(logged_target(raw.as_bytes(), &target_read(raw.as_bytes(), false))).into_owned();
        assert_eq!(shown("/folder/Work%20notes.zip"), "/folder/<name>.zip");
        assert_eq!(shown("/live/pair?code=123456"), "/live/pair");
        assert_eq!(shown("/nb/abc/2.png"), "/nb/abc/2.png");
        assert_eq!(linkhttp::logged_route(b"/link/v2/page"), "/link/v2/page");
        assert_eq!(linkhttp::logged_route(b"/link/Diary%20Secret"), "/link/(other)");
    }

    #[test]
    fn a_head_keeps_its_headers() {
        let mut b = Buf::default();
        buf_append(&mut b, b"HTTP/1.0 200 OK\r\nA: b\r\n\r\nbody\r\n\r\nmore");
        keep_headers(&mut b);
        assert_eq!(b.data, b"HTTP/1.0 200 OK\r\nA: b\r\n\r\n");
        let mut c = Buf::default();
        buf_append(&mut c, b"no end");
        keep_headers(&mut c);
        assert_eq!(c.data, b"no end");
    }

    #[test]
    fn times_are_milliseconds_since_even_across_the_wrap() {
        assert_eq!(ms_since(1000, 400), 600);
        assert_eq!(ms_since(5, u32::MAX - 4), 10);
        assert_eq!(ms_since(100, 101), -1);
    }

    #[test]
    fn a_download_record_is_made_once_and_recycled_when_done() {
        let id = |n: u32| format!("{n:032x}");
        assert!(download_begin(b"short").is_none());
        assert!(download_begin(format!("{}g", "a".repeat(31)).as_bytes()).is_none());
        assert!(download_find(b"a").is_none());
        let first = download_begin(id(1).as_bytes()).unwrap();
        assert_eq!(shared(first).state.load(SeqCst), DL_QUEUED);
        assert_eq!(download_find(id(1).as_bytes()), Some(first));
        // the same identifier again is refused (a finished one included)
        assert!(download_begin(id(1).as_bytes()).is_none());
        shared(first).state.store(DL_DONE, SeqCst);
        assert!(download_begin(id(1).as_bytes()).is_none() && download_find(id(1).as_bytes()) == Some(first));
        // 31 more queued ones fill the table (the first, back to queued); none can be recycled
        shared(first).state.store(DL_QUEUED, SeqCst);
        let mut ours = vec![first];
        for n in 2..=32 {
            ours.push(download_begin(id(n).as_bytes()).unwrap());
        }
        assert_eq!(ours.iter().collect::<std::collections::HashSet<_>>().len(), 32);
        assert!(download_begin(id(33).as_bytes()).is_none());
        // a record the child still owns (busy) is kept, whatever its state; a finished one goes
        shared(ours[5]).state.store(DL_FAILED, SeqCst);
        with(|s| s.download_busy[ours[5]] = true);
        assert!(download_begin(id(33).as_bytes()).is_none());
        with(|s| s.download_busy[ours[5]] = false);
        assert_eq!(download_begin(id(33).as_bytes()), Some(ours[5]));
        assert_eq!(download_find(id(6).as_bytes()), None);
        assert_eq!(shared(ours[5]).state.load(SeqCst), DL_QUEUED);
        for i in 0..DOWNLOADS {
            shared(i).state.store(DL_EMPTY, SeqCst);
        }
    }

    #[test]
    fn download_names_are_safe_names_on_bytes() {
        assert_eq!(safe_name(b"a/b:c*d?e\"f<g>h|i\\j", 96), b"a_b_c_d_e_f_g_h_i_j");
        assert_eq!(safe_name(b"  .hidden. ", 96), b"hidden");
        assert_eq!(safe_name(b"tab\there", 96), b"tab_here");
        assert_eq!(safe_name(b"", 96), b"Untitled");
        assert_eq!(safe_name(b" . ", 96), b"Untitled");
        // bytes stay bytes: a cut character, and what is not UTF-8 at all
        assert_eq!(safe_name(b"\xff\xc3", 96), b"\xff\xc3");
        assert_eq!(safe_name(&[b'a'; 200], 96).len(), 95);
        assert_eq!(safe_name(&[b'a'; 200], 8), b"aaaaaaa");
        assert_eq!(safe_name(b"", 4), b"Unt");
        // the same as export.rs's on text
        for name in ["Plain", "  x.", "A/B", "<b>\"q\"</b>", "Caf\u{e9} \u{fc}ber", "...", "", "\u{65e5}\u{672c}\u{8a9e}"] {
            let mut theirs = String::new();
            export_safe_name(name, &mut theirs, 96);
            assert_eq!(safe_name(name.as_bytes(), 96), theirs.as_bytes(), "{name}");
        }
    }

    #[test]
    fn interfaces_rank_wi_fi_first_and_usb_last() {
        assert_eq!([&b"wlan0"[..], b"eth0", b"en0", b"tun0", b"usb0", b"wlp3s0"].map(if_rank), [0, 1, 1, 2, 3, 2]);
    }

    #[test]
    fn an_ipv4_address_is_four_numbers() {
        for yes in ["0.0.0.0", "1.2.3.4", "255.255.255.255", "192.168.0.20", "10.0.0.5"] {
            assert!(inet_pton4(yes.as_bytes()), "{yes}");
        }
        for no in ["", "1.2.3", "1.2.3.4.5", "256.1.1.1", "1.2.3.04", "01.2.3.4", "1..3.4", "1.2.3.4 ", " 1.2.3.4", "a.b.c.d", "1.2.3.4/24", "::1", "1.2.3.-4"] {
            assert!(!inet_pton4(no.as_bytes()), "{no}");
        }
        assert!(inet_pton4(b"1.2.3.4\0junk"));
    }

    #[cfg(feature = "sim")]
    #[test]
    fn simulated_addresses_are_parsed_from_the_spec() {
        let mut out = [NetAddr::default(); 4];
        assert_eq!(sim_addrs(b"wlan0=192.168.0.20,usb0=192.168.15.244", &mut out, 4), 2);
        assert_eq!((out[0].ifname.as_str(), out[0].ip.as_str()), ("wlan0", "192.168.0.20"));
        assert_eq!((out[1].ifname.as_str(), out[1].ip.as_str()), ("usb0", "192.168.15.244"));
        assert_eq!(sim_addrs(b"a=1.1.1.1 b=2.2.2.2,, c=3.3.3.3", &mut out, 2), 2);
        assert_eq!(sim_addrs(b"a=1.1.1.1", &mut out, 0), 0);
        assert_eq!(sim_addrs(b"", &mut out, 4), 0);
        assert_eq!(sim_addrs(b"=1.1.1.1,x,y=,z=1.1.1,w=1.1.1.1", &mut out, 4), 1);
        assert_eq!(out[0].ifname.as_str(), "w");
    }

    // ---- the link (grimoire-link/2) ----

    /// The tests' link state: the row on, randomness counting from `seed`, no file.
    fn link_ready(seed: u64) {
        let mut x = seed;
        crate::link::test_ready(Box::new(move |b: &mut [u8]| {
            for v in b.iter_mut() {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *v = (x >> 33) as u8;
            }
            true
        }));
    }

    /// A computer paired through the real card and routes, with a live session.
    fn link_paired(name: &str) -> crate::link::computer::Computer {
        let mut c = crate::link::computer::Computer::new(name);
        let now = now_ms();
        crate::link::pair_card_open(now).expect("the card opens");
        let a = crate::link::plain_route("/link/v2/pair/begin", c.begin().as_bytes(), now).expect("P1");
        let m = c.reveal(&a).expect("P3");
        crate::link::plain_route("/link/v2/pair/reveal", m.as_bytes(), now).expect("compare");
        crate::link::plain_route("/link/v2/pair/confirm", c.confirm(true).as_bytes(), now).expect("P4");
        assert!(crate::link::pair_confirm(now.wrapping_add(1500)));
        crate::link::pair_card_close();
        let (m, nc, e_c) = c.start(1);
        let a = crate::link::plain_route("/link/v2/session/start", m.as_bytes(), now).expect("start");
        let m = c.started(&a, &nc, &e_c).expect("keys");
        crate::link::plain_route("/link/v2/session/confirm", m.as_bytes(), now).expect("confirm");
        c
    }

    /// A /link request on connection 0 with the link holding the server, whole (head and body), handled.
    fn link_handled(head: &str, body: &[u8]) -> (ClientState, Vec<u8>) {
        let mut req = head.as_bytes().to_vec();
        req.extend_from_slice(body);
        with(|s| {
            s.owners = HTTPD_LINK;
            s.cl[0] = Client { st: ClientState::Reading, fd: -1, ..Client::new() };
            s.cl[0].req[..req.len()].copy_from_slice(&req);
            s.cl[0].reqlen = req.len();
        });
        handle_request(0);
        with(|s| (s.cl[0].st, s.cl[0].out.data.clone()))
    }

    fn sealed_head(route: &str, sid: &[u8; 16], n: u32, len: usize) -> String {
        format!("POST {route} HTTP/1.1\r\nHost: 10.0.0.2:8765\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nX-Link-Session: {}\r\nX-Link-Counter: {n}\r\n\r\n", crate::linkwire::hex(sid))
    }

    fn body_of(out: &[u8]) -> &[u8] {
        &out[out.windows(4).position(|w| w == b"\r\n\r\n").map_or(out.len(), |i| i + 4)..]
    }

    /// Every /link request passes the gate of section 8.1 in its order, and the first rule that fails answers.
    #[test]
    fn link_requests_pass_the_gate_in_its_order() {
        link_ready(1);
        let plain = |extra: &str, path: &str, body: &str| {
            let head = format!("POST {path} HTTP/1.1\r\nHost: 10.0.0.2:8765\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}\r\n", body.len());
            let (_, out) = link_handled(&head, body.as_bytes());
            String::from_utf8_lossy(&out).into_owned()
        };
        // 0: the 2.4 form, any method
        for line in ["GET /link/manifest HTTP/1.1", "POST /link/pair/begin?id=x HTTP/1.0", "OPTIONS /link/library HTTP/1.1"] {
            let (_, out) = link_handled(&format!("{line}\r\nOrigin: x\r\n\r\n"), b"");
            let out = String::from_utf8_lossy(&out);
            assert!(out.starts_with("HTTP/1.0 403 ") && out.ends_with(linkhttp::OLD_COMPUTER_TEXT), "{line}: {out}");
        }
        let (_, out) = link_handled("GET /link/v2/library HTTP/1.1\r\n\r\n", b"");
        assert!(String::from_utf8_lossy(&out).starts_with("HTTP/1.0 405 "));
        assert!(plain("", "/link/v2/pair/begin?x=1", "{}").starts_with("HTTP/1.0 400 "));
        assert!(plain("", "/link/v2/pair/b%65gin", "{}").starts_with("HTTP/1.0 400 "));
        assert!(plain("", "/link/v3/pair/begin", "{}").ends_with("{\"error\":\"version\"}"));
        assert!(plain("", "/link/v2/pair/start", "{}").ends_with("{\"error\":\"not-found\"}"));
        assert!(plain("Host: 10.0.0.3\r\n", "/link/v2/pair/begin", "{}").ends_with("{\"error\":\"bad-request\"}"), "a header twice");
        assert!(plain(" folded\r\n", "/link/v2/pair/begin", "{}").ends_with("{\"error\":\"bad-request\"}"));
        for h in ["Origin: http://x\r\n", "Referer: http://x/\r\n", "Cookie: a=b\r\n", "Sec-Fetch-Mode: cors\r\n"] {
            assert!(plain(h, "/link/v2/pair/begin", "{}").ends_with("{\"error\":\"browser\"}"), "{h}");
        }
        let (_, out) = link_handled("POST /link/v2/pair/begin HTTP/1.1\r\nHost: evil.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n", b"{}");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"bad-request\"}"), "a name, not an address");
        let (_, out) = link_handled("POST /link/v2/pair/begin HTTP/1.1\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n", b"{}");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"type\"}"));
        let (_, out) = link_handled("POST /link/v2/pair/begin HTTP/1.1\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 2\r\n\r\n", b"{}");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"type\"}"), "no parameters");
        let (_, out) = link_handled("POST /link/v2/pair/begin HTTP/1.1\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n", b"{}");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"length\"}"));
        let big = format!("{{\"x\":\"{}\"}}", "a".repeat(1100));
        assert!(plain("", "/link/v2/pair/begin", &big).ends_with("{\"error\":\"too-large\"}"));
        let past = plain("", "/link/v2/pair/begin", &crate::link::computer::Computer::new("Laptop").begin());
        assert!(past.ends_with("{\"error\":\"no-card\"}"), "past the gate: the route's own answer: {past}");
        // sealed: the session and counter headers, each once
        let (_, out) = link_handled("POST /link/v2/library HTTP/1.1\r\nContent-Type: application/octet-stream\r\nContent-Length: 0\r\n\r\n", b"");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"bad-request\"}"));
        let (_, out) = link_handled(&sealed_head("/link/v2/library", &[1; 16], 1, 0).replace("X-Link-Counter: 1", "X-Link-Counter: 01"), b"");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"bad-request\"}"), "no leading zero");
        let (_, out) = link_handled(&sealed_head("/link/v2/library", &[1; 16], 1, 0), b"");
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"no-session\"}"));
        crate::link::link_set_enabled(false);
        assert!(plain("", "/link/v2/pair/begin", "{}").ends_with("{\"error\":\"off\"}"), "the row off");
        crate::link::test_reset();
        state_reset();
    }

    /// A paired computer's requests are sealed both ways: the listing opens with its session's keys, a replay is
    /// refused, a cover of no notebook is answered sealed at once, and a session ended closes nothing it was not given.
    #[test]
    fn a_paired_computer_reads_the_library_sealed() {
        link_ready(2);
        let mut c = link_paired("Laptop");
        let (n, body) = c.request("/link/v2/library", "{}", &[]);
        let (st, out) = link_handled(&sealed_head("/link/v2/library", &c.sid, n, body.len()), &body);
        assert_eq!(st, ClientState::Writing);
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.0 200 ") && text.contains("Content-Type: application/octet-stream") && !text.contains("Access-Control"), "{text}");
        let (head, data) = c.answer(n, "/link/v2/library", body_of(&out)).expect("it opens");
        assert_eq!(head, "{\"ok\":true,\"type\":\"application/json\"}");
        let listing = String::from_utf8(data).expect("JSON");
        assert!(listing.starts_with("{\"revision\":\"") && listing.contains("\"notebooks\":["), "{listing}");
        // the same counter again
        let (_, out) = link_handled(&sealed_head("/link/v2/library", &c.sid, n, body.len()), &body);
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"replay\"}"));
        // a cover of no such notebook: sealed, at once, no render queued
        let (n, body) = c.request("/link/v2/cover", "{\"notebook\":\"nothere\"}", &[]);
        let (st, out) = link_handled(&sealed_head("/link/v2/cover", &c.sid, n, body.len()), &body);
        assert_eq!(st, ClientState::Writing);
        assert_eq!(c.answer(n, "/link/v2/cover", body_of(&out)).map(|a| a.0), Some("{\"ok\":false,\"error\":\"not-found\"}".to_string()));
        // a head with a member the route does not take
        let (n, body) = c.request("/link/v2/live/start", "{\"x\":1}", &[]);
        let (_, out) = link_handled(&sealed_head("/link/v2/live/start", &c.sid, n, body.len()), &body);
        assert_eq!(c.answer(n, "/link/v2/live/start", body_of(&out)).map(|a| a.0), Some("{\"ok\":false,\"error\":\"bad-request\"}".to_string()));
        // live/start asks
        let (n, body) = c.request("/link/v2/live/start", "{}", &[]);
        let (_, out) = link_handled(&sealed_head("/link/v2/live/start", &c.sid, n, body.len()), &body);
        assert_eq!(c.answer(n, "/link/v2/live/start", body_of(&out)).map(|a| a.0), Some("{\"ok\":true,\"state\":\"asking\"}".to_string()));
        // session/end: answered, then the session is gone
        let (n, body) = c.request("/link/v2/session/end", "{}", &[]);
        let (_, out) = link_handled(&sealed_head("/link/v2/session/end", &c.sid, n, body.len()), &body);
        assert_eq!(c.answer(n, "/link/v2/session/end", body_of(&out)).map(|a| a.0), Some("{\"ok\":true}".to_string()));
        let (n, body) = c.request("/link/v2/library", "{}", &[]);
        let (_, out) = link_handled(&sealed_head("/link/v2/library", &c.sid, n, body.len()), &body);
        assert!(String::from_utf8_lossy(&out).ends_with("{\"error\":\"no-session\"}"));
        crate::link::test_reset();
        state_reset();
    }

    /// An events request is held until the listing's revision moves on or 25 s pass; a newer one of the same session
    /// answers the older at once; a held connection of a session that ended closes.
    #[test]
    fn an_events_request_is_held_once_a_session() {
        link_ready(3);
        let mut c = link_paired("Laptop");
        let rev = linkhttp::test_manifest_revision();
        let (n, body) = c.request("/link/v2/events", &format!("{{\"revision\":\"{rev}\"}}"), &[]);
        let (st, _) = link_handled(&sealed_head("/link/v2/events", &c.sid, n, body.len()), &body);
        assert_eq!(st, ClientState::Held);
        assert!(!linkhttp::link_held(0, now_ms()));
        assert!(linkhttp::link_held(0, now_ms().wrapping_add(25_001)));
        let out = with(|s| s.cl[0].out.data.clone());
        assert_eq!(c.answer(n, "/link/v2/events", body_of(&out)).map(|a| a.0), Some(format!("{{\"ok\":true,\"revision\":\"{rev}\",\"changed\":false}}")));
        // a revision the computer has not: answered at once
        let (n, body) = c.request("/link/v2/events", "{\"revision\":\"old\"}", &[]);
        let (st, out) = link_handled(&sealed_head("/link/v2/events", &c.sid, n, body.len()), &body);
        assert_eq!(st, ClientState::Writing);
        assert!(c.answer(n, "/link/v2/events", body_of(&out)).is_some_and(|a| a.0.ends_with("\"changed\":true}")));
        // held, then its session ends: closed on the next check
        let (n, body) = c.request("/link/v2/events", &format!("{{\"revision\":\"{rev}\"}}"), &[]);
        let (st, _) = link_handled(&sealed_head("/link/v2/events", &c.sid, n, body.len()), &body);
        assert_eq!(st, ClientState::Held);
        crate::link::link_set_enabled(false);
        link_sessions_check(false);
        assert_eq!(with(|s| s.cl[0].st), ClientState::Free);
        crate::link::test_reset();
        state_reset();
    }

    /// The link's Live view token is its own: none of Share's sessions is taken, it is good from the address it was
    /// issued to only, it watches only, and it goes with its session.
    #[test]
    fn a_link_live_token_is_its_own_and_goes_with_its_session() {
        use std::os::fd::AsRawFd;
        link_ready(4);
        let c = link_paired("Laptop");
        let peer = crate::link::PeerId(c.peer_id);
        let tag = crate::link::session_of(&peer).expect("a session");
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listen");
        let _client = std::net::TcpStream::connect(l.local_addr().expect("address")).expect("connect");
        let (conn, _) = l.accept().expect("accept");
        pair_reset();
        let at = |tok: &str| {
            let req = format!("GET /live/stream HTTP/1.1\r\nCookie: a=b; {PAIR_COOKIE_NAME}={tok} \r\n\r\n");
            with(|s| {
                s.cur = 0;
                s.cl[0] = Client { st: ClientState::Reading, fd: conn.as_raw_fd(), ..Client::new() };
                s.cl[0].req[..req.len()].copy_from_slice(req.as_bytes());
                s.cl[0].reqlen = req.len();
            });
        };
        let scopes = |tok: &str| {
            at(tok);
            session_scopes()
        };
        let mut shared = String::new();
        assert_eq!(pair_open(PAIR_LIVE, 0, &mut shared), PAIR_OK);
        at("");
        let mut tok = String::new();
        assert!(link_live_open(peer, tag, &mut tok));
        crate::link::live_token_issued(tag, peer, now_ms());
        assert_eq!(tok.len(), PAIR_TOKEN_LEN);
        assert_eq!(scopes(&shared), PAIR_LIVE, "Share's session stays");
        assert_eq!(scopes(&tok), PAIR_LIVE, "from the address it was issued to");
        // (Live view for this computer alone: its token from its address passes the gate, nothing else does)
        with(|s| {
            s.owners = HTTPD_LINK | HTTPD_LIVE;
            s.live_for_link = true;
        });
        at(&tok);
        handle_request(0);
        assert!(!with(|s| s.cl[0].out.data.starts_with(b"HTTP/1.0 404 ")), "its token passes");
        at(&shared);
        handle_request(0);
        assert!(with(|s| s.cl[0].out.data.starts_with(b"HTTP/1.0 404 ")), "Share's session does not, Share being shut");
        with(|s| {
            s.owners = 0;
            s.live_for_link = false;
            buf_free(&mut s.cl[0].out);
        });
        at(&tok);
        assert_eq!(share_scopes(), 0, "not one of Share's");
        with(|s| s.link_live.as_mut().expect("issued").ip = Ipv4Addr::new(10, 9, 9, 9));
        assert_eq!(scopes(&tok), 0, "from another address");
        with(|s| s.link_live.as_mut().expect("issued").ip = Ipv4Addr::LOCALHOST);
        link_sessions_check(false);
        assert_eq!(scopes(&tok), PAIR_LIVE, "its session lives");
        assert_eq!(crate::link::forget(peer), Some(true));
        link_sessions_check(false);
        assert_eq!(scopes(&tok), 0, "its computer forgotten");
        assert_eq!(scopes(&shared), PAIR_LIVE);
        pair_reset();
        crate::link::test_reset();
        state_reset();
    }

    /// A render of a paired computer whose fork fails is answered busy, sealed, in the UI process: nothing is rendered
    /// there.
    #[test]
    fn a_link_render_whose_fork_fails_is_answered_busy() {
        use crate::paper::PAPER_BLANK;
        use crate::store::*;
        let dir = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join(format!("httpd-linkfork-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("root");
        store_init(dir.to_str().expect("root"));
        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("Diary", "", PAPER_BLANK, &mut nb), 0);
        link_ready(5);
        let mut c = link_paired("Laptop");
        let (n, body) = c.request("/link/v2/cover", &format!("{{\"notebook\":\"{}\"}}", nb.id.as_str()), &[]);
        let (st, _) = link_handled(&sealed_head("/link/v2/cover", &c.sid, n, body.len()), &body);
        assert_eq!(st, ClientState::Queued);
        assert!(with(|s| s.cl[0].link_render.is_some()));
        RENDER_FORK_FAILS.store(true, SeqCst);
        let (mine, _theirs) = std::os::unix::net::UnixStream::pair().expect("pair");
        with(|s| s.cl[0].fd = std::os::unix::io::IntoRawFd::into_raw_fd(mine));
        start_renders();
        let out = with(|s| s.cl[0].out.data.clone());
        assert_eq!(c.answer(n, "/link/v2/cover", body_of(&out)).map(|a| a.0), Some("{\"ok\":false,\"error\":\"busy\"}".to_string()));
        assert!(with(|s| s.cl[0].link_render.is_none()));
        crate::link::test_reset();
        state_reset();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The listing is made again only when the Library changed, and then reads only the notebooks that did; a cover is
    /// rendered in a child, never in the UI process, and its sealed answer opens with the session's keys.
    #[test]
    fn link_reads_cost_one_notebook_and_covers_render_in_a_child() {
        use crate::paper::PAPER_BLANK;
        use crate::store::*;
        let dir = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join(format!("httpd-linkreads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("root");
        store_init(dir.to_str().expect("root"));
        let mut ids = Vec::new();
        for i in 0..3 {
            let mut nb = NotebookInfo::default();
            assert_eq!(store_create(&format!("Notebook {i}"), "", PAPER_BLANK, &mut nb), 0);
            ids.push(nb.id.as_str().to_string());
        }
        link_ready(6);
        let mut c = link_paired("Laptop");
        let library = |c: &mut crate::link::computer::Computer| {
            let (n, body) = c.request("/link/v2/library", "{}", &[]);
            let (_, out) = link_handled(&sealed_head("/link/v2/library", &c.sid, n, body.len()), &body);
            String::from_utf8(c.answer(n, "/link/v2/library", body_of(&out)).expect("it opens").1).expect("JSON")
        };
        let first = library(&mut c);
        assert!(ids.iter().all(|id| first.contains(id.as_str())), "{first}");
        let reads = linkhttp::manifest_reads();
        assert_eq!(library(&mut c), first, "nothing changed");
        assert_eq!(linkhttp::manifest_reads(), reads, "and nothing was read");
        let mut nb = NotebookInfo::default();
        assert_eq!(store_load_info(&ids[1], &mut nb), 0);
        nb.name.set("Renamed");
        assert_eq!(store_save_info(&mut nb), 0);
        assert!(library(&mut c).contains("Renamed"));
        assert_eq!(linkhttp::manifest_reads(), reads + 1, "one notebook read");
        // a cover: queued here, rendered in a child, answered sealed on the connection
        let (n, body) = c.request("/link/v2/cover", &format!("{{\"notebook\":\"{}\"}}", ids[0]), &[]);
        let mut req = sealed_head("/link/v2/cover", &c.sid, n, body.len()).into_bytes();
        req.extend_from_slice(&body);
        let (mine, mut theirs) = std::os::unix::net::UnixStream::pair().expect("pair");
        theirs.set_read_timeout(Some(std::time::Duration::from_secs(20))).expect("timeout");
        with(|s| {
            s.owners = HTTPD_LINK;
            s.cl[0] = Client { st: ClientState::Reading, fd: std::os::unix::io::IntoRawFd::into_raw_fd(mine), ..Client::new() };
            s.cl[0].req[..req.len()].copy_from_slice(&req);
            s.cl[0].reqlen = req.len();
        });
        handle_request(0);
        assert_eq!(with(|s| s.cl[0].st), ClientState::Queued);
        start_renders();
        assert!(with(|s| s.cl[0].out.data.is_empty() && s.cl[0].link_render.is_none()), "made in a child; the parent keeps no sealer");
        let mut got = Vec::new();
        let _ = std::io::Read::read_to_end(&mut theirs, &mut got);
        for i in 0..MAX_CHILDREN {
            let pid = with(|s| std::mem::replace(&mut s.children[i], 0));
            if pid > 0 {
                // SAFETY: waitpid on the render child forked above.
                unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
            }
        }
        assert!(got.starts_with(b"HTTP/1.0 200 "), "{}", String::from_utf8_lossy(&got[..got.len().min(200)]));
        let (head, png) = c.answer(n, "/link/v2/cover", body_of(&got)).expect("it opens");
        assert_eq!(head, "{\"ok\":true,\"type\":\"image/png\"}");
        assert!(png.starts_with(b"\x89PNG"));
        with(|s| s.cl[0] = Client::new());
        crate::link::test_reset();
        state_reset();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A paired computer's PDF: offered, asked about on the Kindle, and only after Import its sealed body is taken,
    /// checked and kept in import/; the answer says the name kept. A body before the yes is refused.
    /// Share's upload is refused (409) while a paired computer's PDF is asked about, and waits (503) for the quiet
    /// time after it ended without a body, as after its own.
    #[test]
    fn a_share_upload_waits_for_a_paired_computers_pdf() {
        state_reset();
        let dir = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join(format!("httpd-sharewait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("root");
        crate::store::store_init(dir.to_str().expect("root"));
        link_ready(9);
        let mut c = link_paired("Laptop");
        let ask = |c: &mut crate::link::computer::Computer, route: &str, head: &str| {
            let (n, body) = c.request(route, head, &[]);
            let (_, out) = link_handled(&sealed_head(route, &c.sid, n, body.len()), &body);
            c.answer(n, route, body_of(&out)).map(|a| a.0).unwrap_or_default()
        };
        let offered = ask(&mut c, "/link/v2/push/offer", "{\"name\":\"Planner.pdf\",\"size\":4096}");
        assert!(offered.starts_with("{\"ok\":true,\"transfer\":\""), "{offered}");
        let id = offered["{\"ok\":true,\"transfer\":\"".len()..][..32].to_string();
        with(|s| s.token = Some("tok".into()));
        let upload = "POST /upload HTTP/1.1\r\nHost: 10.0.0.2:8765\r\nOrigin: http://10.0.0.2:8765\r\nX-Grimoire-Token: tok\r\nContent-Length: 4096\r\n\r\n%PDF-";
        let out = handled_as(HTTPD_SHARE | HTTPD_LINK, upload);
        assert!(out.starts_with(b"HTTP/1.0 409"), "{}", String::from_utf8_lossy(&out));
        assert!(with(|s| s.cl[0].drain), "its body is still to come");
        assert_eq!(ask(&mut c, "/link/v2/push/cancel", &format!("{{\"transfer\":\"{id}\"}}")), "{\"ok\":true,\"state\":\"cancelled\"}");
        let out = handled_as(HTTPD_SHARE | HTTPD_LINK, upload);
        assert!(out.starts_with(b"HTTP/1.0 503"), "{}", String::from_utf8_lossy(&out));
        with(|s| s.cl[0] = Client::new());
        crate::link::test_reset();
        state_reset();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pushed_pdf_comes_only_after_the_yes_and_lands_in_import() {
        let dir = std::env::var("GRIMOIRE_TEST_TMP").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join(format!("httpd-linkpush-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("root");
        crate::store::store_init(dir.to_str().expect("root"));
        link_ready(7);
        let mut c = link_paired("Laptop");
        let pdf = b"%PDF-1.4\n% a test file of the link\n%%EOF\n".to_vec();
        let ask = |c: &mut crate::link::computer::Computer, route: &str, head: &str, data: &[u8]| {
            let (n, body) = c.request(route, head, data);
            let (_, out) = link_handled(&sealed_head(route, &c.sid, n, body.len()), &body);
            c.answer(n, route, body_of(&out)).map(|a| a.0).unwrap_or_default()
        };
        let offered = ask(&mut c, "/link/v2/push/offer", &format!("{{\"name\":\"Planner.pdf\",\"size\":{}}}", pdf.len()), &[]);
        assert!(offered.starts_with("{\"ok\":true,\"transfer\":\"") && offered.ends_with("\"state\":\"asking\"}"), "{offered}");
        let id = offered["{\"ok\":true,\"transfer\":\"".len()..][..32].to_string();
        let transfer = format!("{{\"transfer\":\"{id}\"}}");
        // before the yes: no body
        assert_eq!(ask(&mut c, "/link/v2/push/body", &transfer, &pdf), "{\"ok\":false,\"error\":\"bad-request\"}");
        assert_eq!(ask(&mut c, "/link/v2/push/status", &transfer, &[]), "{\"ok\":true,\"state\":\"asking\"}");
        let q = crate::link::push_question(now_ms()).expect("the question");
        assert!(!crate::link::push_answer(q.serial, true, now_ms()), "not before its 1 s");
        // (the link's clock is the real one: the question's 1 s passes)
        std::thread::sleep(std::time::Duration::from_millis(crate::link::READY_MS as u64 + 50));
        assert!(crate::link::push_answer(q.serial, true, now_ms()));
        assert_eq!(ask(&mut c, "/link/v2/push/status", &transfer, &[]), "{\"ok\":true,\"state\":\"accepted\"}");
        assert_eq!(ask(&mut c, "/link/v2/push/body", &transfer, &pdf), "{\"ok\":true,\"state\":\"done\",\"name\":\"Planner.pdf\"}");
        assert_eq!(std::fs::read(dir.join("import").join("Planner.pdf")).expect("kept in import/"), pdf);
        assert_eq!(with(|s| s.upload.st), UploadState::None);
        with(|s| s.cl[0] = Client::new());
        crate::link::test_reset();
        state_reset();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

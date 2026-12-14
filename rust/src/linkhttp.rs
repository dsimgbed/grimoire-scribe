//! The link's routes, `/link/v2/*` (grimoire-link/2, docs/LINK-PROTOCOL.md): the gate of section 8.1, the plain
//! routes of pairing and sessions (sections 5 and 7), and the sealed operations of section 9. A child module of
//! httpd.rs (`#[path]`), so it answers with the server's helpers as they are; httpd.rs calls link_request once a
//! /link request's head (and its short body) is in, and keeps what it answers with: a held events answer, a queued
//! render, a PDF body. The keys are link.rs's; nothing here keeps one past its answer.
//!
//! Every reply body is protocol, never put through tr(): Napture reads the codes, and a translated one would read
//! otherwise.

use super::*;
use crate::link::{self, LiveStep, PlainError, SessionTag};
use crate::linkstate::{self as ls, Accepted};
use crate::linkwire::{self as lw, LinkOpener, LinkSealer};

/// Bytes of body a short /link request may have (a plain JSON body, or a sealed body of one record).
pub(super) const LINK_SHORT_MAX: usize = 1100;
/// Bytes of head a /link request may have.
pub(super) const LINK_HEAD_MAX: usize = 2048;
/// A plain route's body at most.
const PLAIN_MAX: usize = 1024;
/// The fixed answer to a request in the 2.4 form (section 16.1), any method.
pub(super) const OLD_COMPUTER_TEXT: &str = "This Kindle runs a newer Grimoire. Update Napture, then pair this computer again.";
/// An events request is held this long at most.
const EVENTS_MS: u32 = 25_000;
/// Renders queued per session at most (the next is answered busy).
const RENDERS_QUEUED: usize = 8;
/// The most a render's answer may seal: its PNG, its head and the records' overhead.
const RENDER_MAX: u64 = 16 << 20;
const RENDER_RESERVE: u64 = RENDER_MAX + 8192 + 64 + 20 * (RENDER_MAX / 65536 + 2);
/// A short answer (a head and no data) seals at most this much.
const SHORT_RESERVE: u64 = 8192 + 64;
/// A render child reports what it sealed in its exit status: 1 + the bytes in these units, rounded up (so the parent
/// never gives back more than went unused); 0 or a signal says nothing, and nothing comes back.
const RENDER_UNIT: u64 = 128 << 10;

/// The exit status of a render child that sealed `sealed` bytes (link_render's answer).
pub(super) fn render_exit_code(sealed: u64) -> i32 {
    (1 + sealed.div_ceil(RENDER_UNIT)).min(255) as i32
}

/// A render child of session `tag` exited with `code`: the part of its reserve it did not seal goes back to the
/// session (section 7: the 2^36 bytes count what is sealed, and a render reserves its most).
pub(super) fn render_exited(tag: link::SessionTag, code: i32) {
    if (1..255).contains(&code) {
        let used = (code as u64 - 1) * RENDER_UNIT;
        link::session_refund(tag, RENDER_RESERVE.saturating_sub(used));
    }
}

/// What a route takes: plain JSON, or sealed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Sealed,
}

/// The routes of this version, each with its kind.
const ROUTES: [(&str, Kind); 20] = [
    ("/link/v2/pair/begin", Kind::Plain),
    ("/link/v2/pair/reveal", Kind::Plain),
    ("/link/v2/pair/confirm", Kind::Plain),
    ("/link/v2/pair/status", Kind::Plain),
    ("/link/v2/pair/cancel", Kind::Plain),
    ("/link/v2/session/start", Kind::Plain),
    ("/link/v2/session/confirm", Kind::Plain),
    ("/link/v2/library", Kind::Sealed),
    ("/link/v2/cover", Kind::Sealed),
    ("/link/v2/page", Kind::Sealed),
    ("/link/v2/folder-icon", Kind::Sealed),
    ("/link/v2/events", Kind::Sealed),
    ("/link/v2/push/offer", Kind::Sealed),
    ("/link/v2/push/status", Kind::Sealed),
    ("/link/v2/push/body", Kind::Sealed),
    ("/link/v2/push/cancel", Kind::Sealed),
    ("/link/v2/live/start", Kind::Sealed),
    ("/link/v2/live/stop", Kind::Sealed),
    ("/link/v2/unpair", Kind::Sealed),
    ("/link/v2/session/end", Kind::Sealed),
];

/// What httpd.rs does next with a /link connection.
pub(super) enum LinkStep {
    /// The whole answer is in the connection's out buffer: write it and close, as any route.
    Answered,
    /// Hold the connection (an events wait): call link_held on every poll until it returns true, and link_conn_gone
    /// if the computer hangs up first.
    Held,
    /// A sealed PDF body follows: start the upload with link_push_start (httpd.rs).
    Push(LinkPushStart),
    /// A render: queue it as Share's renders are; in the child, call link_render, which writes the whole answer.
    Render(LinkRender),
}

/// A render's job.
enum Job {
    Cover(String),
    /// a notebook, its page from 1, and the layer (None for the whole page)
    Page(String, i32, Option<bool>),
    FolderIcon(String),
}

/// A queued render: the job, the sealer for its request's counter, its session. httpd keeps it with the queued
/// connection; after a successful fork the parent drops it at once, on a failed fork it calls link_render_refused.
pub(super) struct LinkRender {
    job: Job,
    sealer: LinkSealer,
    tag: SessionTag,
}

impl LinkRender {
    pub(super) fn tag(&self) -> SessionTag {
        self.tag
    }
}

/// A PDF body to receive, handed to httpd by LinkStep::Push.
pub(super) struct LinkPushStart {
    /// the PDF's bytes expected (the accepted offer's size)
    pub size: u64,
    /// the name to keep it under (cleaned)
    pub name: String,
    /// bytes of body still to come on the connection after what was already read
    pub wire_left: u64,
    /// opens records 1.. of the body (the bytes read with record 0 are buffered in it)
    pub opener: LinkOpener,
    /// seals the answer
    pub sealer: LinkSealer,
    pub tag: SessionTag,
}

/// A held events answer.
struct HeldEvents {
    c: usize,
    tag: SessionTag,
    revision: String,
    since: u32,
    sealer: LinkSealer,
}

thread_local! {
    static HELD: std::cell::RefCell<Vec<HeldEvents>> = const { std::cell::RefCell::new(Vec::new()) };
    /// the session of each connection a /link request was accepted on
    static TAGS: std::cell::RefCell<Vec<(usize, SessionTag)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The route a /link request's log line shows: a listed route, or a placeholder (never what the computer sent).
pub(super) fn logged_route(path: &[u8]) -> &'static str {
    ROUTES.iter().find(|(r, _)| r.as_bytes() == path).map(|(r, _)| *r).unwrap_or("/link/(other)")
}

/// The request's head length and the bytes httpd must have before calling link_request: the head and, when its
/// Content-Length is at most LINK_SHORT_MAX, the whole body (for push/body, its first LINK_SHORT_MAX bytes). None
/// when the head is not whole yet.
pub(super) fn link_wants(req: &[u8]) -> Option<usize> {
    let hl = head_len(req)?;
    if hl > LINK_HEAD_MAX {
        return Some(hl);
    }
    let head = &req[..hl];
    let Ok(Some(v)) = header_one(head, "Content-Length", 24) else { return Some(hl) };
    let Some(len) = digits(&v) else { return Some(hl) };
    let body = head.starts_with(b"POST /link/v2/push/body ");
    Some(if body {
        hl + (len.min(LINK_SHORT_MAX as u64) as usize)
    } else if len <= LINK_SHORT_MAX as u64 {
        hl + len as usize
    } else {
        hl
    })
}

/// Decimal digits only, no sign, at most 19 of them.
fn digits(v: &[u8]) -> Option<u64> {
    (!v.is_empty() && v.len() <= 19 && v.iter().all(u8::is_ascii_digit)).then(|| std::str::from_utf8(v).ok()?.parse().ok()).flatten()
}

/// A plain error (section 10).
fn plain_error(e: PlainError) {
    let body = format!("{{\"error\":\"{}\"}}", e.code);
    respond_bytes(e.status as i32, "application/json", body.as_bytes(), None, None, None);
}

/// A plain answer of a pairing or session route.
fn plain_ok(json: &str) {
    respond_bytes(200, "application/json", json.as_bytes(), None, None, None);
}

/// A sealed answer: its head, then its data in records (the last record the data's last), in the connection's out
/// buffer (or straight to the socket, in a render child).
fn sealed(sealer: LinkSealer, head: &str, data: &[u8]) -> bool {
    let (_, ok) = seal_answer(sealer, head, data);
    ok
}

/// As `sealed`, for a sealer whose reserve is given back after: the bytes it sealed (all of its reserve when it
/// refused, so nothing comes back).
fn sealed_n(sealer: LinkSealer, head: &str, data: &[u8]) -> u64 {
    match seal_answer(sealer, head, data) {
        (n, true) => n,
        (_, false) => u64::MAX,
    }
}

/// Seals the answer and writes it out: the plaintext bytes sealed, and whether it went out (a sealer that refused
/// writes nothing).
fn seal_answer(mut sealer: LinkSealer, head: &str, data: &[u8]) -> (u64, bool) {
    let mut wire = Vec::with_capacity(head.len() + data.len() + 64 + 20 * (data.len() / 65536 + 2));
    if data.is_empty() {
        sealer.last(head.as_bytes(), &mut wire);
    } else {
        sealer.record(head.as_bytes(), &mut wire);
        let mut chunks = data.chunks(lw::RECORD_MAX).peekable();
        while let Some(c) = chunks.next() {
            if chunks.peek().is_some() {
                sealer.record(c, &mut wire);
            } else {
                sealer.last(c, &mut wire);
            }
        }
    }
    if sealer.broken() {
        // (a sealer that refused wrote nothing that can be read: the connection closes with no answer)
        return (sealer.sealed(), false);
    }
    respond_bytes(200, "application/octet-stream", &wire, None, Some("no-store"), None);
    (sealer.sealed(), true)
}

fn sealed_error(sealer: LinkSealer, code: &str) {
    sealed(sealer, &format!("{{\"ok\":false,\"error\":\"{code}\"}}"), &[]);
}

/// Whether a Host value is an IPv4 literal, a bracketed IPv6 literal or `localhost`, each with an optional port.
fn host_value_ok(v: &[u8]) -> bool {
    if v.is_empty() || v.len() >= 128 {
        return false;
    }
    let (host, port) = if v[0] == b'[' {
        let Some(end) = v.iter().position(|&b| b == b']') else { return false };
        let ok = v[1..end].iter().all(|&b| b.is_ascii_hexdigit() || b == b':' || b == b'.') && end > 1;
        (if ok { &b"localhost"[..] } else { &b""[..] }, &v[end + 1..])
    } else {
        match v.iter().position(|&b| b == b':') {
            Some(c) => (&v[..c], &v[c..]),
            None => (v, &b""[..]),
        }
    };
    let port_ok = port.is_empty() || (port[0] == b':' && port.len() > 1 && port.len() <= 6 && port[1..].iter().all(u8::is_ascii_digit));
    port_ok && (host == b"localhost" || inet_pton4(host))
}

/// The one entry for every request whose path starts with "/link/" (section 14.2): the gate of section 8.1 in its
/// order, rule 0 first, then the route. Plain errors and sealed answers are both written here.
pub(super) fn link_request(c: usize, now: u32) -> LinkStep {
    with(|s| s.cur = c);
    let req = with(|s| s.cl[c].req[..s.cl[c].reqlen].to_vec());
    let line_end = req.iter().position(|&b| b == b'\n').unwrap_or(req.len());
    let line = req[..line_end].strip_suffix(b"\r").unwrap_or(&req[..line_end]);
    let mut words = line.split(|&b| b == b' ');
    let (method, target, version) = (words.next().unwrap_or(b""), words.next().unwrap_or(b""), words.next().unwrap_or(b""));
    // 0. the 2.4 form: a fixed refusal, whatever its method, its body unread
    let v = target.strip_prefix(b"/link/v").map(|r| r.iter().take_while(|b| b.is_ascii_digit()).count());
    if !v.is_some_and(|n| n > 0 && target.get(7 + n) == Some(&b'/')) {
        respond_bytes(403, "text/plain; charset=utf-8", OLD_COMPUTER_TEXT.as_bytes(), None, None, None);
        return LinkStep::Answered;
    }
    // 1. POST only
    if method != b"POST" {
        plain_error(ls::METHOD);
        return LinkStep::Answered;
    }
    // 2. exactly one listed route, in origin form
    if words.next().is_some() || (version != b"HTTP/1.1" && version != b"HTTP/1.0") || target.iter().any(|&b| b == b'?' || b == b'#' || b == b'%') {
        plain_error(ls::BAD_REQUEST);
        return LinkStep::Answered;
    }
    if !target.starts_with(b"/link/v2/") {
        plain_error(ls::VERSION_ERROR);
        return LinkStep::Answered;
    }
    let Some(&(route, kind)) = ROUTES.iter().find(|(r, _)| r.as_bytes() == target) else {
        plain_error(ls::NOT_FOUND);
        return LinkStep::Answered;
    };
    // 3. the head: bounded, no NUL, no folded line
    let Some(hl) = head_len(&req) else {
        plain_error(ls::BAD_REQUEST);
        return LinkStep::Answered;
    };
    let head = &req[..hl];
    if hl > LINK_HEAD_MAX || head.contains(&0) || head.split(|&b| b == b'\n').skip(1).any(|l| l.first().is_some_and(|&b| b == b' ' || b == b'\t')) {
        plain_error(if hl > LINK_HEAD_MAX { ls::TOO_LARGE } else { ls::BAD_REQUEST });
        return LinkStep::Answered;
    }
    // 4. the Host, if any, by address
    match header_one(head, "Host", 128) {
        Ok(None) => {}
        Ok(Some(h)) if host_value_ok(&h) => {}
        _ => {
            plain_error(ls::BAD_REQUEST);
            return LinkStep::Answered;
        }
    }
    // 5. nothing only a browser sends
    let browser = ["Origin", "Referer", "Cookie"].iter().any(|h| !header_all(head, h).is_empty())
        || head.split(|&b| b == b'\n').skip(1).any(|l| l.len() >= 9 && l[..9].eq_ignore_ascii_case(b"Sec-Fetch"));
    if browser {
        plain_error(ls::BROWSER);
        return LinkStep::Answered;
    }
    // 6. the route's type, exactly
    let want = if kind == Kind::Plain { "application/json" } else { "application/octet-stream" };
    if !matches!(header_one(head, "Content-Type", 64), Ok(Some(t)) if t.eq_ignore_ascii_case(want.as_bytes())) {
        plain_error(ls::TYPE);
        return LinkStep::Answered;
    }
    // 7. one Content-Length, digits only, no Transfer-Encoding; the short limits
    let len = match header_one(head, "Content-Length", 24) {
        Ok(Some(v)) if header_all(head, "Transfer-Encoding").is_empty() => digits(&v),
        _ => None,
    };
    let Some(len) = len else {
        plain_error(ls::LENGTH);
        return LinkStep::Answered;
    };
    let push_body = route == "/link/v2/push/body";
    if (kind == Kind::Plain && len > PLAIN_MAX as u64) || (kind == Kind::Sealed && !push_body && len > LINK_SHORT_MAX as u64) {
        plain_error(ls::TOO_LARGE);
        return LinkStep::Answered;
    }
    let have = (req.len() - hl).min(len as usize);
    let body = &req[hl..hl + have];
    if kind == Kind::Plain {
        if !link::link_enabled() {
            plain_error(ls::OFF);
            return LinkStep::Answered;
        }
        match link::plain_route(route, body, now) {
            Ok(json) => plain_ok(&json),
            Err(e) => plain_error(e),
        }
        return LinkStep::Answered;
    }
    // 8. the session and the counter
    let sid = header_one(head, "X-Link-Session", 40).ok().flatten().and_then(|v| lw::unhex::<16>(std::str::from_utf8(&v).ok()?));
    let n = header_one(head, "X-Link-Counter", 16).ok().flatten().filter(|v| v.first() != Some(&b'0')).and_then(|v| digits(&v)).filter(|&n| (1..=u32::MAX as u64).contains(&n));
    let (Some(sid), Some(n)) = (sid, n) else {
        plain_error(ls::BAD_REQUEST);
        return LinkStep::Answered;
    };
    if !link::link_enabled() {
        plain_error(ls::OFF);
        return LinkStep::Answered;
    }
    let reserve = match route {
        // (the listing's share is taken once the request authenticated: nothing unauthenticated refreshes the manifest)
        "/link/v2/library" => SHORT_RESERVE,
        "/link/v2/cover" | "/link/v2/page" | "/link/v2/folder-icon" => RENDER_RESERVE,
        _ => SHORT_RESERVE,
    };
    let acc = match link::open_request(&sid, n as u32, route, body, push_body, reserve, now) {
        Ok(a) => a,
        Err(e) => {
            plain_error(e);
            return LinkStep::Answered;
        }
    };
    let tag = acc.tag;
    TAGS.with(|t| {
        let mut t = t.borrow_mut();
        t.retain(|(k, _)| *k != c);
        t.push((c, tag));
    });
    let step = sealed_route(c, route, acc, len, now);
    if link::session_spent(tag) && !matches!(step, LinkStep::Held | LinkStep::Push(_)) {
        // (its answer is sealed and in the out buffer: the session's last)
        link::session_end(tag);
    }
    step
}

/// The sealed operations of section 9, their first record opened.
fn sealed_route(c: usize, route: &str, acc: Accepted, len: u64, now: u32) -> LinkStep {
    let Accepted { tag, peer, head, sealer, opener, .. } = acc;
    let Some(h) = head else {
        sealed_error(sealer, "bad-request");
        return LinkStep::Answered;
    };
    match route {
        "/link/v2/library" => {
            let json = manifest_with(|m| m.json.clone());
            let more = json.len() as u64 + 20 * (json.len() as u64 / 65536 + 2);
            if !link::session_reserve(tag, more) {
                plain_error(ls::NO_SESSION);
                return LinkStep::Answered;
            }
            let mut sealer = sealer;
            sealer.add_budget(more);
            sealed(sealer, "{\"ok\":true,\"type\":\"application/json\"}", &json);
        }
        "/link/v2/cover" | "/link/v2/page" | "/link/v2/folder-icon" => {
            let job = match route {
                "/link/v2/cover" => match h.str("notebook") {
                    Some(id) if h.only(&["notebook"]) && notebook_pages(id.as_bytes()).is_some() => Ok(Job::Cover(id.to_string())),
                    Some(_) if h.only(&["notebook"]) => Err("not-found"),
                    _ => Err("bad-request"),
                },
                "/link/v2/page" => {
                    let layer = match h.get("layer") {
                        None => Ok(None),
                        Some(lw::JVal::Str(s)) if s == "ink" => Ok(Some(true)),
                        Some(lw::JVal::Str(s)) if s == "paper" => Ok(Some(false)),
                        _ => Err("bad-request"),
                    };
                    match (h.str("notebook"), h.int("page", 1_000_000), layer, h.only(&["notebook", "page", "layer"])) {
                        (Some(id), Some(p), Ok(layer), true) if p >= 1 => match notebook_pages(id.as_bytes()) {
                            Some(count) if p as i32 <= count => Ok(Job::Page(id.to_string(), p as i32, layer)),
                            _ => Err("not-found"),
                        },
                        (Some(_), Some(_), Ok(_), true) => Err("not-found"),
                        _ => Err("bad-request"),
                    }
                }
                _ => match h.str("folder") {
                    Some(f) if h.only(&["folder"]) && folder_known(f) => Ok(Job::FolderIcon(f.to_string())),
                    Some(_) if h.only(&["folder"]) => Err("not-found"),
                    _ => Err("bad-request"),
                },
            };
            let job = match job {
                Ok(j) => j,
                Err(code) => {
                    sealed_error(sealer, code);
                    return LinkStep::Answered;
                }
            };
            let queued = with(|s| s.cl.iter().filter(|k| k.st == ClientState::Queued && k.link_render.as_ref().is_some_and(|r| r.tag == tag)).count());
            if queued >= RENDERS_QUEUED {
                qlog!("link: a render answered busy (%d of its session's renders wait already)", RENDERS_QUEUED as i32);
                sealed_error(sealer, "busy");
                return LinkStep::Answered;
            }
            return LinkStep::Render(LinkRender { job, sealer, tag });
        }
        "/link/v2/events" => {
            let (Some(given), true) = (h.str("revision"), h.only(&["revision"])) else {
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            };
            let now_rev = manifest_with(|m| m.revision.clone());
            if given != now_rev {
                events_answer(sealer, &now_rev, true);
                return LinkStep::Answered;
            }
            // (one held a session: a newer one answers the older at once)
            let older: Vec<HeldEvents> = HELD.with(|v| {
                let mut v = v.borrow_mut();
                let (old, keep): (Vec<HeldEvents>, Vec<HeldEvents>) = std::mem::take(&mut *v).into_iter().partition(|e| e.tag == tag);
                *v = keep;
                old
            });
            for e in older {
                with(|s| s.cur = e.c);
                events_answer(e.sealer, &now_rev, false);
            }
            with(|s| s.cur = c);
            HELD.with(|v| v.borrow_mut().push(HeldEvents { c, tag, revision: given.to_string(), since: now, sealer }));
            return LinkStep::Held;
        }
        "/link/v2/push/offer" => {
            let (Some(name), Some(size), true) = (h.str("name"), h.int("size", u64::MAX), h.only(&["name", "size"])) else {
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            };
            if name.len() > 1024 {
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            }
            let name = crate::upload::link_upload_name(name);
            let share_busy = with(|s| s.upload.st != UploadState::None && s.upload.link.is_none());
            let quiet = with(|s| s.quiet_from).is_some_and(|t| ms_since(now, t) < crate::upload::limit_ms("QUIET", crate::upload::UPLOAD_QUIET_MS) as i32);
            let room = crate::upload::free_bytes().is_some_and(|free| crate::fsview::fsview_room_for(free, size));
            match link::push_offer(tag, peer, name, size, share_busy, quiet, room, now) {
                Ok(id) => {
                    sealed(sealer, &format!("{{\"ok\":true,\"transfer\":\"{}\",\"state\":\"asking\"}}", lw::hex(&id)), &[]);
                }
                Err(code) => sealed_error(sealer, code),
            }
        }
        "/link/v2/push/status" | "/link/v2/push/cancel" => {
            let (Some(id), true) = (h.hex::<16>("transfer"), h.only(&["transfer"])) else {
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            };
            let r = if route == "/link/v2/push/status" { link::push_status(tag, &id, now) } else { link::push_cancel(tag, &id, now).map(|()| "cancelled") };
            match r {
                Ok(state) => {
                    sealed(sealer, &format!("{{\"ok\":true,\"state\":\"{state}\"}}"), &[]);
                }
                Err(code) => sealed_error(sealer, code),
            }
        }
        "/link/v2/push/body" => {
            let (Some(id), true, Some(opener)) = (h.hex::<16>("transfer"), h.only(&["transfer"]), opener) else {
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            };
            let (size, name) = match link::push_body_start(tag, &id, now) {
                Ok(x) => x,
                Err(code) => {
                    sealed_error(sealer, code);
                    return LinkStep::Answered;
                }
            };
            // (the exact wire length for this size: anything else is refused before the rest of the body is read, with a
            // sealed error, as every failure after record 0 is, section 8.4)
            if len != lw::request_wire_len(lw::HEAD_PAD, size) {
                link::push_finished(tag, Err("length"), now);
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            }
            let read = (with(|s| s.cl[c].reqlen) - head_len(&with(|s| s.cl[c].req[..s.cl[c].reqlen].to_vec())).unwrap_or(0)) as u64;
            return LinkStep::Push(LinkPushStart { size, name, wire_left: len.saturating_sub(read), opener, sealer, tag });
        }
        "/link/v2/live/start" => {
            if !h.only(&[]) {
                sealed_error(sealer, "bad-request");
                return LinkStep::Answered;
            }
            match link::live_start(tag, peer, now) {
                LiveStep::Asking => {
                    sealed(sealer, "{\"ok\":true,\"state\":\"asking\"}", &[]);
                }
                LiveStep::Starting => {
                    sealed(sealer, "{\"ok\":true,\"state\":\"starting\"}", &[]);
                }
                LiveStep::Allowed => {
                    let mut tok = String::new();
                    if !link_live_open(peer, tag, &mut tok) {
                        sealed_error(sealer, "internal");
                        return LinkStep::Answered;
                    }
                    link::live_token_issued(tag, peer, now);
                    let mut head = String::from("{\"ok\":true,\"state\":\"on\",\"path\":\"/live\",\"name\":");
                    lw::json_str(&mut head, PAIR_COOKIE_NAME);
                    head.push_str(",\"value\":\"");
                    // (room for the token and the end first: the buffer must not grow once the token is in it, which
                    // would leave a freed copy of it, and no other buffer holds the token)
                    head.reserve(tok.len() + 2);
                    head.push_str(&tok);
                    head.push_str("\"}");
                    sealed(sealer, &head, &[]);
                    let mut tok = tok.into_bytes();
                    lw::wipe(&mut tok);
                    let mut head = head.into_bytes();
                    lw::wipe(&mut head);
                    qlog!("link: a paired computer watches Live view");
                }
                LiveStep::Declined => sealed_error(sealer, "declined"),
                LiveStep::Expired => sealed_error(sealer, "expired"),
                LiveStep::Busy => sealed_error(sealer, "busy"),
            }
        }
        "/link/v2/live/stop" => {
            link::live_stop(tag);
            sealed(sealer, "{\"ok\":true}", &[]);
        }
        "/link/v2/unpair" => {
            // (section 9.8: the Kindle forgets, then answers; the answer still goes out, as httpd closes an ended
            // session's connections only while they wait, never while they write)
            link::unpair(peer);
            sealed(sealer, "{\"ok\":true}", &[]);
        }
        "/link/v2/session/end" => {
            sealed(sealer, "{\"ok\":true}", &[]);
            link::session_end(tag);
        }
        _ => sealed_error(sealer, "bad-request"),
    }
    LinkStep::Answered
}

fn events_answer(sealer: LinkSealer, revision: &str, changed: bool) {
    let mut head = String::from("{\"ok\":true,\"revision\":");
    lw::json_str(&mut head, revision);
    head.push_str(if changed { ",\"changed\":true}" } else { ",\"changed\":false}" });
    sealed(sealer, &head, &[]);
}

/// A held connection, polled: true once its answer is in the out buffer.
pub(super) fn link_held(c: usize, now: u32) -> bool {
    let Some(i) = HELD.with(|v| v.borrow().iter().position(|e| e.c == c)) else { return true };
    let revision = manifest_with(|m| m.revision.clone());
    let due = HELD.with(|v| {
        let v = v.borrow();
        let e = &v[i];
        e.revision != revision || since_ms(now, e.since) >= EVENTS_MS
    });
    if !due {
        return false;
    }
    let e = HELD.with(|v| v.borrow_mut().remove(i));
    with(|s| s.cur = c);
    let changed = e.revision != revision;
    link::session_used(e.tag, now);
    events_answer(e.sealer, &revision, changed);
    true
}

fn since_ms(now: u32, t: u32) -> u32 {
    now.wrapping_sub(t)
}

/// The connection went away (hang-up, timeout, server stop) while held, queued or receiving a push.
pub(super) fn link_conn_gone(c: usize) {
    HELD.with(|v| v.borrow_mut().retain(|e| e.c != c));
    TAGS.with(|t| t.borrow_mut().retain(|(k, _)| *k != c));
}

/// The session a /link connection belongs to (None for the plain routes).
pub(super) fn link_conn_tag(c: usize) -> Option<SessionTag> {
    TAGS.with(|t| t.borrow().iter().find(|(k, _)| *k == c).map(|(_, tag)| *tag))
}

/// The sessions httpd holds something for: a held answer, a queued render (busy for the idle timer).
pub(super) fn held_tags() -> Vec<SessionTag> {
    HELD.with(|v| v.borrow().iter().map(|e| e.tag).collect())
}

/// In a forked child: every held answer's sealer goes.
pub(super) fn wipe_in_child() {
    HELD.with(|v| v.borrow_mut().clear());
}

/// Runs a render and writes its whole sealed answer into connection c's out buffer, as route does. Called only in the
/// render child (serve_in_child), which holds the job apart from every table the wipe reaches. False when the answer
/// is a sealed error.
pub(super) fn link_render(c: usize, job: LinkRender) -> u64 {
    with(|s| s.cur = c);
    let LinkRender { job, sealer, .. } = job;
    let png: Result<Vec<u8>, &str> = match &job {
        Job::Cover(id) => {
            let mut nb = Box::<NotebookInfo>::default();
            if store_load_info(id, &mut nb) != 0 {
                Err("not-found")
            } else {
                let mut t = Canvas::default();
                if store_load_thumb(nb.id.as_str(), &mut t) == 0 {
                    let png = png_to_mem(&t);
                    canvas_free(&mut t);
                    png.ok_or("render-failed")
                } else {
                    let mut b = Buf::default();
                    let r = if export_page_png(&nb, 0, dpi(), &mut b) == 0 { Ok(std::mem::take(&mut b.data)) } else { Err("render-failed") };
                    buf_free(&mut b);
                    r
                }
            }
        }
        Job::Page(id, page, layer) => {
            let mut nb = Box::<NotebookInfo>::default();
            if store_load_info(id, &mut nb) != 0 || *page < 1 || *page > nb.npages() {
                Err("not-found")
            } else {
                let mut b = Buf::default();
                let layers = match layer {
                    None => PAGE_LAYER_ALL,
                    Some(true) => PAGE_LAYER_INK,
                    Some(false) => PAGE_LAYER_PAPER,
                };
                let r = if export_page_png_ex(&nb, page - 1, dpi(), layers, 1, None, &mut b) == 0 { Ok(std::mem::take(&mut b.data)) } else { Err("render-failed") };
                buf_free(&mut b);
                r
            }
        }
        Job::FolderIcon(path) => {
            let icon = crate::store::store_folder_look(path).icon;
            crate::library::folder_icon_canvas(&icon, 360, 480).and_then(|canvas| png_to_mem(&canvas)).ok_or("render-failed")
        }
    };
    match png {
        Ok(png) if png.len() as u64 <= RENDER_MAX => sealed_n(sealer, "{\"ok\":true,\"type\":\"image/png\"}", &png),
        Ok(_) => sealed_n(sealer, "{\"ok\":false,\"error\":\"render-failed\"}", &[]),
        Err(code) => sealed_n(sealer, &format!("{{\"ok\":false,\"error\":\"{code}\"}}"), &[]),
    }
}

/// The fork failed: seals {"ok":false,"error":"busy"} in the parent and drops the job. Nothing is rendered in the
/// main process.
pub(super) fn link_render_refused(c: usize, job: LinkRender) {
    with(|s| s.cur = c);
    let tag = job.tag;
    let used = sealed_n(job.sealer, "{\"ok\":false,\"error\":\"busy\"}", &[]);
    link::session_refund(tag, RENDER_RESERVE.saturating_sub(used));
}

/// The push ended: writes the sealed answer into c's out buffer (Ok: the name kept; Err: the error code), and tells
/// link.rs the transfer's end.
pub(super) fn link_push_done(c: usize, sealer: LinkSealer, tag: SessionTag, result: Result<String, &'static str>) {
    with(|s| {
        s.cur = c;
        s.quiet_from = Some(now_ms());
    });
    link::push_finished(tag, result.clone(), now_ms());
    match result {
        Ok(name) => {
            let mut head = String::from("{\"ok\":true,\"state\":\"done\",\"name\":");
            lw::json_str(&mut head, &name);
            head.push('}');
            sealed(sealer, &head, &[]);
        }
        Err(code) => sealed_error(sealer, code),
    }
}

/// What a file's stat says of it: its inode, size and times (all 0 for no file there). Two equal stamps are the
/// same file as it was.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Stamp {
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

fn stamp(path: &str) -> Stamp {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(path) {
        Ok(m) => Stamp { ino: m.ino(), size: m.size(), mtime: (m.mtime(), m.mtime_nsec()), ctime: (m.ctime(), m.ctime_nsec()) },
        Err(_) => Stamp::default(),
    }
}

/// The listing as last made, and what it was made from. It is made again only when the Library's generation has
/// moved on (store.rs bumps it at every change of what the Library lists) or one of the files around the notebooks
/// changed (the notebooks folder, folders.ini, folder-looks.ini), and then each notebook whose notebook.ini is as it
/// was is taken as it was read: a change reads one notebook, not every one. A render and a check read its folder and
/// notebook lists.
#[derive(Default)]
struct Manifest {
    made: bool,
    root: String,
    generation: u32,
    around: [Stamp; 3],
    /// the notebooks as read, in the Library's order (the newest first), and each one's notebook.ini as it was
    nbs: Vec<NotebookInfo>,
    stamps: Vec<Stamp>,
    folders: Vec<String>,
    json: Vec<u8>,
    revision: String,
}

thread_local! {
    static MANIFEST: std::cell::RefCell<Manifest> = std::cell::RefCell::new(Manifest::default());
}

// How many notebooks the listing has read (store_load_info) on this thread: what a test counts.
#[cfg(test)]
thread_local! {
    static MANIFEST_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn manifest_reads() -> u32 {
    MANIFEST_READS.with(|n| n.get())
}

/// The listing, up to date, for `f` to read.
fn manifest_with<R>(f: impl FnOnce(&Manifest) -> R) -> R {
    MANIFEST.with(|m| {
        let mut m = m.borrow_mut();
        manifest_fresh(&mut m);
        f(&m)
    })
}

fn manifest_fresh(m: &mut Manifest) {
    let root = crate::store::store_root();
    let generation = crate::store::library_generation();
    // (taken before anything is read: a change made meanwhile is seen next time)
    let around = [stamp(&format!("{root}/notebooks")), stamp(&format!("{root}/folders.ini")), stamp(&format!("{root}/folder-looks.ini"))];
    if m.made && m.root == root && m.generation == generation && m.around == around {
        return;
    }
    let mut was: Vec<(Stamp, NotebookInfo)> = if m.root == root { std::mem::take(&mut m.stamps).into_iter().zip(std::mem::take(&mut m.nbs)).collect() } else { Vec::new() };
    let mut list: Vec<(Stamp, NotebookInfo)> = Vec::new();
    if let Ok(dir) = std::fs::read_dir(format!("{root}/notebooks")) {
        for e in dir.flatten() {
            let name = e.file_name();
            let Some(id) = name.to_str() else { continue };
            if id.starts_with('.') {
                continue;
            }
            let st = stamp(&format!("{root}/notebooks/{id}/notebook.ini"));
            match was.iter().position(|(s, nb)| *s == st && st != Stamp::default() && nb.id.as_str() == id) {
                Some(i) => list.push(was.swap_remove(i)),
                None => {
                    // (store_load_info refuses a name that is no notebook's id)
                    let mut nb = NotebookInfo::default();
                    #[cfg(test)]
                    MANIFEST_READS.with(|n| n.set(n.get() + 1));
                    if crate::store::store_load_info(id, &mut nb) == 0 {
                        list.push((st, nb));
                    }
                }
            }
        }
    }
    // (store_list's order: the newest first, then by id)
    list.sort_by(|a, b| b.1.modified.cmp(&a.1.modified).then_with(|| a.1.id.as_bytes().cmp(b.1.id.as_bytes())));
    let (stamps, nbs): (Vec<Stamp>, Vec<NotebookInfo>) = list.into_iter().unzip();
    // Every folder, not only the ones a notebook names: the Kindle's home shows empty ones too, and each carries the
    // icon folder-looks.ini gives it.
    let mut folders: Vec<String> = Vec::new();
    crate::store::store_list_folders_from(&nbs, &mut folders);
    let looks = crate::store::store_folder_looks();
    let (json, revision) = manifest_json(&nbs, &folders, &looks);
    *m = Manifest { made: true, root, generation, around, nbs, stamps, folders, json, revision };
}

/// Whether the Library has a folder of exactly this path.
fn folder_known(path: &str) -> bool {
    manifest_with(|m| m.folders.iter().any(|f| f == path))
}

/// How many pages the Library's notebook of this id has, None for no such notebook.
fn notebook_pages(id: &[u8]) -> Option<i32> {
    manifest_with(|m| m.nbs.iter().find(|nb| nb.id.as_bytes() == id).map(|nb| nb.npages()))
}

/// The listing's JSON (section 9.1) and its revision: the first 16 hex digits of the SHA-256 of what it lists, so it
/// changes whenever the listing would.
fn manifest_json(nbs: &[NotebookInfo], folders: &[String], looks: &[(String, crate::store::FolderLook)]) -> (Vec<u8>, String) {
    let mut b = Buf::default();
    buf_printf!(&mut b, "\"notebooks\":[");
    for (i, nb) in nbs.iter().enumerate() {
        if i > 0 {
            buf_printf!(&mut b, ",");
        }
        buf_printf!(&mut b, "{\"id\":");
        json_str(&mut b, nb.id.as_bytes());
        buf_printf!(&mut b, ",\"name\":");
        json_str(&mut b, nb.name.as_bytes());
        buf_printf!(&mut b, ",\"folder\":");
        json_str(&mut b, nb.folder.as_bytes());
        buf_printf!(&mut b, ",\"pageCount\":%d,\"updatedAt\":%lld}", nb.npages(), nb.modified);
    }
    buf_printf!(&mut b, "],\"folders\":[");
    for (i, f) in folders.iter().enumerate() {
        if i > 0 {
            buf_printf!(&mut b, ",");
        }
        let look = looks.iter().find(|(path, _)| path == f).map(|(_, look)| look.clone()).unwrap_or_default();
        buf_printf!(&mut b, "{\"path\":");
        json_str(&mut b, f.as_bytes());
        buf_printf!(&mut b, ",\"icon\":");
        json_str(&mut b, look.icon.as_bytes());
        buf_printf!(&mut b, ",\"picture\":");
        json_str(&mut b, look.picture.as_bytes());
        buf_printf!(&mut b, "}");
    }
    buf_printf!(&mut b, "]}");
    let revision = lw::hex(&lw::sha256(&[&b.data])[..8]);
    let mut json = format!("{{\"revision\":\"{revision}\",").into_bytes();
    json.extend_from_slice(&b.data);
    buf_free(&mut b);
    (json, revision)
}

#[cfg(test)]
pub(super) fn test_manifest_revision() -> String {
    manifest_with(|m| m.revision.clone())
}

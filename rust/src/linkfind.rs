//! Link discovery (Link to Napture, grimoire-link/2 section 4): how a computer finds this Kindle on the LAN.
//!
//! One UDP socket on port 47823, open while the link is on and the Kindle awake (link::udp_wanted, given here by
//! set_enabled), read non-blocking on the main loop: httpd_poll calls poll every pass while the server runs. There
//! is no thread of its own (rust/PORTING.md section 6), and nothing wakes the Kindle for it.
//!
//! * While the pairing card is open (pairing_window), link.rs's card announcement (this Kindle's name and server
//!   port) is broadcast as the card opens and every ANNOUNCE_MS after, and a card probe (exactly 256 bytes) is
//!   answered with it, at most CARD_ANSWERS_PER_S a second in all and one a second per address. Nothing is ever
//!   broadcast while the card is closed.
//! * A find probe from a paired computer whose Kindle's address changed is answered (link::find_answer checks its
//!   tag) after the budgets: at most CHECKS_PER_S datagrams a second reach any check, CHECKS_PER_ADDR_S from one
//!   address, and at most FIND_ANSWERS_PER_S answers a second, each unicast to the probe's source.
//! * Every other datagram is ignored, the 2.4 probe included; no 2.4 datagram is ever sent.
//!
//! link.rs makes the datagrams that need its keys; this module owns the socket and its budgets.

use crate::prelude::*;
use std::cell::RefCell;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// The UDP port of discovery (both repositories agree on it; the launcher opens it on wlan0 beside the server's TCP
/// port).
pub const DISCOVERY_PORT: u16 = crate::linkwire::DISCOVERY_PORT;
/// While the pairing card is open, an announcement this often (and one as it opens).
const ANNOUNCE_MS: u32 = 2000;
/// Datagrams that reach any check in one second, in all and from one address; the rest are dropped unread.
const CHECKS_PER_S: u32 = 32;
const CHECKS_PER_ADDR_S: u32 = 4;
/// Card probes answered a second, in all and per address; find answers a second.
const CARD_ANSWERS_PER_S: u32 = 4;
const CARD_ANSWERS_PER_ADDR_S: u32 = 1;
const FIND_ANSWERS_PER_S: u32 = 4;
/// Datagrams read in one pass of the main loop at most (the rest wait in the socket for the next pass).
const READS_PER_POLL: usize = 16;
/// A port another program holds is tried again this often, while the link is on.
const BIND_RETRY_MS: u32 = 5000;

/// A count that starts over each second.
#[derive(Default, Clone, Copy)]
struct PerSecond {
    second: u32,
    n: u32,
}

impl PerSecond {
    /// One more in this second: whether it stays within `max`.
    fn take(&mut self, now: u32, max: u32) -> bool {
        if now / 1000 != self.second {
            self.second = now / 1000;
            self.n = 0;
        }
        if self.n >= max {
            return false;
        }
        self.n += 1;
        true
    }
}

struct Find {
    /// the link is on and the Kindle awake
    on: bool,
    /// the server's port the announcements name
    port: u16,
    socket: Option<UdpSocket>,
    /// where the socket is bound: 0.0.0.0:DISCOVERY_PORT (a test's own address in the tests)
    bind_to: SocketAddr,
    /// when the socket last could not be bound (tried again BIND_RETRY_MS after)
    bind_failed: Option<u32>,
    /// the pairing card is open (pairing_window)
    window: bool,
    /// when the last announcement went (None: one is due now)
    announced: Option<u32>,
    checks: PerSecond,
    card_answers: PerSecond,
    find_answers: PerSecond,
    /// per address: checks and card answers this second (a few addresses at most are kept)
    by_addr: Vec<(IpAddr, PerSecond, PerSecond)>,
}

impl Default for Find {
    fn default() -> Self {
        Find {
            on: false,
            port: 8765,
            socket: None,
            bind_to: SocketAddr::from((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT)),
            bind_failed: None,
            window: false,
            announced: None,
            checks: PerSecond::default(),
            card_answers: PerSecond::default(),
            find_answers: PerSecond::default(),
            by_addr: Vec::new(),
        }
    }
}

thread_local! {
    static F: RefCell<Find> = RefCell::new(Find::default());
}
fn with<R>(f: impl FnOnce(&mut Find) -> R) -> R {
    F.with(|s| f(&mut s.borrow_mut()))
}

/// Discovery for the server's port while `on` (link::udp_wanted), or none: called every tick, it changes nothing when
/// nothing changed. The socket opens at the next poll and closes here.
pub(crate) fn set_enabled(on: bool, port: i32) {
    let port = if (1024..=65535).contains(&port) { port as u16 } else { 8765 };
    with(|f| {
        if !on {
            if f.on {
                f.on = false;
                f.socket = None;
                f.bind_failed = None;
            }
            return;
        }
        if f.on && f.port == port {
            return;
        }
        f.on = true;
        f.port = port;
        f.announced = None; // (a new port is announced at once while the card is open)
    });
}

/// The pairing card opened (true) or closed (false). While open, the card's announcement goes every 2 s and card
/// probes are answered; while closed, nothing is broadcast. Called by link.rs only.
pub(crate) fn pairing_window(open: bool) {
    with(|f| {
        if open && !f.window {
            f.announced = None;
        }
        f.window = open;
    });
}

/// Whether announcements go out now (the pairing card's window is open and its attempt still takes a computer):
/// the scenarios' `linkui.link.announcing`.
#[cfg(feature = "sim")]
pub(crate) fn announcing() -> bool {
    let (window, port) = with(|f| (f.window, f.port));
    window && announcement(port).is_some()
}

/// One pass of the main loop while the server runs (httpd_poll): the socket opened if it is due, datagrams answered,
/// the card's announcement. Never blocks.
pub(crate) fn poll(now: u32) {
    if !with(|f| f.on) {
        return;
    }
    if !with(|f| f.socket.is_some()) && !open(now) {
        return;
    }
    read_datagrams(now);
    announce(now);
}

/// link.rs's card announcement (in the tests a fixed one, without the link's state).
#[cfg(not(test))]
fn announcement(port: u16) -> Option<Vec<u8>> {
    crate::link::announcement(port)
}
#[cfg(test)]
fn announcement(port: u16) -> Option<Vec<u8>> {
    let _ = crate::link::announcement as fn(u16) -> Option<Vec<u8>>; // (named, never called here)
    with(|f| f.window).then(|| crate::linkwire::announcement("Kindle", port))
}

#[cfg(not(test))]
fn find_answer(d: &[u8], port: u16) -> Option<Vec<u8>> {
    crate::link::find_answer(d, port)
}
#[cfg(test)]
fn find_answer(d: &[u8], port: u16) -> Option<Vec<u8>> {
    let _ = crate::link::find_answer as fn(&[u8], u16) -> Option<Vec<u8>>;
    crate::linkwire::find_parse(d).map(|(r, _)| crate::linkwire::here_datagram(port, &r))
}

fn open(now: u32) -> bool {
    let (failed, at) = with(|f| (f.bind_failed, f.bind_to));
    if failed.is_some_and(|t| now.wrapping_sub(t) < BIND_RETRY_MS) {
        return false;
    }
    let socket = UdpSocket::bind(at).and_then(|s| {
        s.set_nonblocking(true)?;
        s.set_broadcast(true)?;
        Ok(s)
    });
    match socket {
        Ok(s) => with(|f| {
            f.socket = Some(s);
            f.bind_failed = None;
            f.announced = None;
            true
        }),
        Err(e) => {
            if failed.is_none() {
                // (once while it stays so: it is tried again every few seconds)
                qlog!("link: discovery could not listen on %d (%s); trying again", at.port() as i32, &e.to_string());
            }
            with(|f| f.bind_failed = Some(now));
            false
        }
    }
}

/// The budgets of section 4.2's first step for a datagram from `from`: whether it may reach any check.
fn check_due(now: u32, from: IpAddr) -> bool {
    with(|f| {
        if !f.checks.take(now, CHECKS_PER_S) {
            return false;
        }
        let i = match f.by_addr.iter().position(|(a, _, _)| *a == from) {
            Some(i) => i,
            None => {
                if f.by_addr.len() >= 64 {
                    f.by_addr.remove(0);
                }
                f.by_addr.push((from, PerSecond::default(), PerSecond::default()));
                f.by_addr.len() - 1
            }
        };
        f.by_addr[i].1.take(now, CHECKS_PER_ADDR_S)
    })
}

fn read_datagrams(now: u32) {
    let mut buf = [0u8; crate::linkwire::DATAGRAM_MAX + 1];
    for _ in 0..READS_PER_POLL {
        let got = with(|f| f.socket.as_ref().map(|s| s.recv_from(&mut buf)));
        let (n, from) = match got {
            Some(Ok(r)) => r,
            Some(Err(e)) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // (WouldBlock: nothing more now; another error is the socket's, and the next pass tries again)
            _ => return,
        };
        if n > crate::linkwire::DATAGRAM_MAX || !check_due(now, from.ip()) {
            continue;
        }
        if let Some(answer) = answer(&buf[..n], from, now) {
            with(|f| f.socket.as_ref().map(|s| s.send_to(&answer, from)));
        }
    }
}

/// The answer to a datagram, if it gets one: a card probe while the card is open, or a find probe from a paired
/// computer, each within its answers' budget.
fn answer(d: &[u8], from: SocketAddr, now: u32) -> Option<Vec<u8>> {
    let port = with(|f| f.port);
    if crate::linkwire::is_card_probe(d) {
        let due = with(|f| {
            f.window && {
                let per_addr = f.by_addr.iter_mut().find(|(a, _, _)| *a == from.ip()).map(|(_, _, c)| c.take(now, CARD_ANSWERS_PER_ADDR_S)).unwrap_or(false);
                per_addr && f.card_answers.take(now, CARD_ANSWERS_PER_S)
            }
        });
        return if due { announcement(port) } else { None };
    }
    if d.starts_with(b"GRIMOIRE-LINK-FIND/2 ") {
        let a = find_answer(d, port)?;
        return with(|f| f.find_answers.take(now, FIND_ANSWERS_PER_S)).then_some(a);
    }
    None
}

fn announce(now: u32) {
    let (due, port) = with(|f| (f.window && f.announced.is_none_or(|t| now.wrapping_sub(t) >= ANNOUNCE_MS), f.port));
    if !due {
        return;
    }
    with(|f| f.announced = Some(now));
    if let Some(text) = announcement(port) {
        let to = SocketAddr::from((Ipv4Addr::BROADCAST, DISCOVERY_PORT));
        with(|f| f.socket.as_ref().map(|s| s.send_to(&text, to)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn receiver() -> UdpSocket {
        let r = UdpSocket::bind(("127.0.0.1", 0)).expect("receiver");
        r.set_read_timeout(Some(Duration::from_millis(200))).expect("timeout");
        r
    }

    /// The module's socket on a free loopback port of the test's own, on.
    fn on_loopback() -> SocketAddr {
        let probe = UdpSocket::bind(("127.0.0.1", 0)).expect("free port");
        let at = probe.local_addr().expect("address");
        drop(probe);
        with(|f| {
            *f = Find { bind_to: at, ..Find::default() };
        });
        set_enabled(true, 8765);
        assert!(open(0));
        at
    }

    /// Reads what reached the module's socket by now (loopback delivers at once, but not within the same call).
    fn read_after_a_moment(now: u32) {
        std::thread::sleep(Duration::from_millis(30));
        read_datagrams(now);
    }

    fn got(r: &UdpSocket) -> Option<Vec<u8>> {
        let mut b = [0u8; 600];
        r.recv_from(&mut b).ok().map(|(n, _)| b[..n].to_vec())
    }

    #[test]
    fn a_card_probe_is_answered_only_while_the_card_is_open() {
        let at = on_loopback();
        let r = receiver();
        let probe = crate::linkwire::card_probe();
        r.send_to(&probe, at).expect("send");
        read_after_a_moment(10_000);
        assert_eq!(got(&r), None, "the card closed: nothing");
        pairing_window(true);
        r.send_to(&probe, at).expect("send");
        read_after_a_moment(11_000);
        let a = got(&r).expect("an answer");
        assert!(a.starts_with(b"GRIMOIRE-LINK-CARD/2 {\"v\":2,\"name\":\"Kindle\",\"port\":8765}"), "{}", String::from_utf8_lossy(&a));
        // one a second per address
        r.send_to(&probe, at).expect("send");
        read_after_a_moment(11_100);
        assert_eq!(got(&r), None);
        // a probe of another length, and the 2.4 probe: ignored
        r.send_to(&probe[..255], at).expect("send");
        r.send_to(b"GRIMOIRE-LINK-PROBE/1", at).expect("send");
        read_after_a_moment(13_000);
        assert_eq!(got(&r), None);
        pairing_window(false);
        set_enabled(false, 8765);
    }

    #[test]
    fn a_find_probe_is_answered_within_its_budget() {
        let at = on_loopback();
        let r = receiver();
        let find = crate::linkwire::find_datagram(&[1; 16], &[2; 16]);
        r.send_to(&find, at).expect("send");
        read_after_a_moment(20_000);
        let a = got(&r).expect("an answer");
        assert!(a.starts_with(b"GRIMOIRE-LINK-HERE/2 8765 "), "{}", String::from_utf8_lossy(&a));
        // four a second from one address reach a check, then nothing
        for _ in 0..6 {
            r.send_to(&find, at).expect("send");
        }
        read_after_a_moment(21_000);
        let mut n = 0;
        while got(&r).is_some() {
            n += 1;
        }
        assert_eq!(n, 4);
        // over 512 bytes: dropped unread
        let mut big = find.clone();
        big.resize(513, b' ');
        r.send_to(&big, at).expect("send");
        read_after_a_moment(23_000);
        assert_eq!(got(&r), None);
        set_enabled(false, 8765);
    }

    #[test]
    fn announcements_go_only_while_the_card_is_open() {
        with(|f| *f = Find::default());
        set_enabled(true, 8765);
        announce(0);
        assert!(with(|f| f.announced.is_none()), "the card closed: none");
        pairing_window(true);
        announce(0);
        assert_eq!(with(|f| f.announced), Some(0));
        announce(1000);
        assert_eq!(with(|f| f.announced), Some(0), "every 2 s");
        announce(2000);
        assert_eq!(with(|f| f.announced), Some(2000));
        pairing_window(false);
        set_enabled(false, 8765);
    }
}

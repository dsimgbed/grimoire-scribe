//! The link's state on the Kindle (grimoire-link/2, docs/LINK-PROTOCOL.md): the paired computers and their keys
//! (section 6), the pairing card and its one attempt (section 5), half-open and live sessions (section 7), and
//! opening a sealed request against its session's counter window (section 8). link.rs keeps one `LinkState` for
//! the process and speaks to the rest of the app; this module reads no clock, opens no file and logs nothing:
//! times come in as arguments, randomness and the peers file's writes through the two functions it is made with.
//!
//! Every secret it holds (each peer's link key and the keys derived from it, a session's keys, a half-open
//! session's, the card's ephemeral secret and random) sits on the heap in a value that zeroes it when dropped, and
//! none is cloned, so `wipe` (a forked child's first act, through link::wipe_in_child) leaves no copy behind.

use crate::linkwire::*;
use std::collections::VecDeque;

/// Paired computers at most (section 6.1).
pub const PEERS_MAX: usize = 8;
/// The pairing card's attempt ends by itself this long after the card opened, without a stored pairing.
pub const CARD_MS: u32 = 120_000;
/// After a pairing is stored, P4 and P5 with its `ps` answer `done` this long, card or no card.
pub const AFTER_PAIRING_MS: u32 = 30_000;
/// The card's Confirm takes input only this long after the number appears.
pub const CONFIRM_READY_MS: u32 = 1_000;
/// Status polls of one attempt at least this far apart (429 slow otherwise).
pub const STATUS_GAP_MS: u32 = 400;
/// A half-open session lives this long, one per peer.
pub const HALF_OPEN_MS: u32 = 10_000;
/// Session starts past the tag check, in all, a second.
pub const STARTS_PER_S: usize = 8;
/// Start randoms remembered per peer (a repeat is a replay).
pub const RECENT_STARTS: usize = 64;
/// A live session ends after this long with nothing accepted, held or watched, and this long after its confirm.
pub const SESSION_IDLE_MS: u32 = 600_000;
pub const SESSION_MAX_MS: u32 = 4 * 3600 * 1000;
/// Bytes sealed under one session key, in either direction, at most (section 8.6).
pub const SESSION_BYTES: u64 = 1 << 36;
/// The last-seen dates are written with the next write the file needs anyway, and at most this often by themselves.
pub const LAST_SEEN_WRITE_MS: u32 = 3_600_000;
/// A peers file write that failed is tried again after this long, then twice as long each time, up to the most.
pub const WRITE_RETRY_FIRST_MS: u32 = 5_000;
pub const WRITE_RETRY_MAX_MS: u32 = 600_000;
/// The peers file read at most (section 6.1).
pub const PEERS_FILE_MAX: usize = 8192;
/// Find randoms remembered (a repeat is dropped before any HMAC).
pub const RECENT_FINDS: usize = 64;
const PEERS_HEAD: &str = "grimoire-link-peers 2";

fn since(now: u32, t: u32) -> u32 {
    now.wrapping_sub(t)
}

/// A paired computer's id (section 5.3). Not secret, never sent; the identity of a peer-list entry. Its Debug
/// shows nothing of it, so no log line carries it by accident.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerId(pub [u8; 16]);

impl std::fmt::Debug for PeerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PeerId(..)")
    }
}

/// One live session's identity for the process's lifetime (never reused).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct SessionTag(u64);

/// Why the pairing card did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairRefusal {
    /// no private state folder in this build
    Unavailable,
    /// the row is off
    Off,
    /// 8 computers are paired: forget one first
    Full,
    /// the peer file could not be read or is not Grimoire's own
    Storage,
}

/// Where the attempt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairPhase {
    /// no card
    Closed,
    /// open, no valid reveal yet ("Waiting for the computer")
    Waiting,
    /// the number is shown: the user compares, then Confirm or Cancel
    Comparing,
    /// the user confirmed here; the computer has not yet
    ConfirmedHere,
    /// stored; the card says which computer. Its after-pairing answers last 30 s from the store, card or no card.
    Paired,
    /// ended without a pairing; the card says why until it is closed
    Failed(PairFailure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairFailure {
    /// Cancel or close on the Kindle
    Cancelled,
    /// the computer cancelled
    CancelledOnComputer,
    /// a commitment, key or MAC did not check
    Mismatch,
    /// 120 s passed
    Timeout,
    /// a second computer tried to pair during the attempt
    AnotherComputer,
    Asleep,
    Off,
    /// the pairing could not be written
    Storage,
}

impl PairFailure {
    /// The reason a `410` names for an attempt that ended this way.
    fn code(self) -> &'static str {
        match self {
            PairFailure::Cancelled | PairFailure::CancelledOnComputer => "cancelled",
            PairFailure::Mismatch => "mismatch",
            PairFailure::Timeout => "timeout",
            PairFailure::AnotherComputer => "busy",
            PairFailure::Asleep => "asleep",
            PairFailure::Off => "off",
            PairFailure::Storage => "storage",
        }
    }
}

/// The 6-digit number. Its Debug never shows the digits, so a log line cannot carry it by accident.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PairNumber(u32);

impl PairNumber {
    /// "123 456"
    pub fn text(&self) -> String {
        let s = format!("{:06}", self.0 % 1_000_000);
        format!("{} {}", &s[..3], &s[3..])
    }
}

impl std::fmt::Debug for PairNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairNumber(..)")
    }
}

/// The card, as it is to be drawn now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairCard {
    pub phase: PairPhase,
    /// Some in Comparing and ConfirmedHere only
    pub number: Option<PairNumber>,
    /// the computer's name as it sent it (section 3 rules hold), with the number and on Paired
    pub computer: Option<String>,
    /// until the attempt ends by itself
    pub left_ms: u32,
    /// false for about 1 s after the number appears: Confirm takes no input yet
    pub confirm_ready: bool,
}

/// A paired computer, for the Paired computers list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    pub id: PeerId,
    pub name: String,
    /// unix seconds, for display only
    pub paired_s: i64,
    /// unix seconds of the last session start, 0 for never; display only
    pub last_seen_s: i64,
    /// a session is live now
    pub in_session: bool,
}

/// A plain error (section 10): its status and fixed code, answered as `{"error":"<code>"}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlainError {
    pub status: u16,
    pub code: &'static str,
}

const fn plain(status: u16, code: &'static str) -> PlainError {
    PlainError { status, code }
}

pub const BAD_REQUEST: PlainError = plain(400, "bad-request");
pub const BAD_RECORD: PlainError = plain(400, "bad-record");
pub const VERSION_ERROR: PlainError = plain(400, "version");
pub const NO_SESSION: PlainError = plain(401, "no-session");
pub const OFF: PlainError = plain(403, "off");
pub const NO_CARD: PlainError = plain(403, "no-card");
pub const UNKNOWN_PEER: PlainError = plain(403, "unknown-peer");
pub const COMMIT: PlainError = plain(403, "commit");
pub const KEY: PlainError = plain(403, "key");
pub const MAC: PlainError = plain(403, "mac");
pub const BROWSER: PlainError = plain(403, "browser");
pub const NOT_FOUND: PlainError = plain(404, "not-found");
pub const METHOD: PlainError = plain(405, "method");
pub const BUSY: PlainError = plain(409, "busy");
pub const ORDER: PlainError = plain(409, "order");
pub const REPLAY: PlainError = plain(409, "replay");
pub const LENGTH: PlainError = plain(411, "length");
pub const TOO_LARGE: PlainError = plain(413, "too-large");
pub const TYPE: PlainError = plain(415, "type");
pub const SLOW: PlainError = plain(429, "slow");
pub const FULL: PlainError = plain(503, "full");

/// A plain route's answer: its JSON text, or a plain error.
pub type Plain = Result<String, PlainError>;

/// One paired computer. Its keys are on the heap and zeroed when the entry goes.
struct Peer {
    id: PeerId,
    ltk: Secret32,
    k_start: Secret32,
    k_find: Secret32,
    device: [u8; 16],
    name: String,
    paired_s: i64,
    last_seen_s: i64,
    /// raised on every change to the entry (section 6.1): a half-open session holds the one it began under
    generation: u32,
    /// the last RECENT_STARTS start randoms this computer sent
    recent: VecDeque<[u8; 32]>,
}

impl Peer {
    fn new(id: PeerId, ltk: Secret32, device: [u8; 16], name: String, paired_s: i64, last_seen_s: i64, generation: u32) -> Peer {
        let k_start = start_key(ltk.bytes(), &id.0);
        let k_find = find_key(ltk.bytes(), &id.0);
        Peer { id, ltk, k_start, k_find, device, name, paired_s, last_seen_s, generation, recent: VecDeque::new() }
    }
}

/// What the card's attempt has, after P1 and before the reveal: the Kindle's id and name as P1 answered them go into
/// the transcript, whatever the name is by the reveal.
struct Begun {
    ps: [u8; 16],
    id_k: [u8; 16],
    name_k: String,
    id_c: [u8; 16],
    name_c: String,
    pk_c: [u8; 32],
    commit: [u8; 32],
}

/// After a valid reveal: the number is shown and both sides confirm.
struct Comparing {
    ps: [u8; 16],
    id_c: [u8; 16],
    name_c: String,
    keys: PairKeys,
    number: u32,
    shown_ms: u32,
    here: bool,
    computer: bool,
    last_status: Option<u32>,
}

enum Attempt {
    /// the card is open, no P1 yet
    None,
    Begun(Begun),
    Comparing(Box<Comparing>),
    /// stored: the card says which computer
    Paired { name_c: String },
    /// ended without a pairing; `ps` answers 410 with the reason while the card is open
    Failed { ps: Option<[u8; 16]>, why: PairFailure },
}

/// The pairing card while it is up: its attempt's ephemeral secret and random (erased when the attempt ends).
struct Card {
    opened_ms: u32,
    k_k: Option<Secret32>,
    pk_k: [u8; 32],
    n_k: [u8; 32],
    attempt: Attempt,
}

impl Drop for Card {
    fn drop(&mut self) {
        wipe(&mut self.n_k);
    }
}

/// A stored pairing's after-pairing answers (section 5.2), whatever the card does.
struct AfterPairing {
    ps: [u8; 16],
    mac_c: [u8; 32],
    mac_k: [u8; 32],
    stored_ms: u32,
    last_status: Option<u32>,
}

struct HalfOpen {
    peer: PeerId,
    generation: u32,
    sid: [u8; 16],
    c2k: Secret32,
    k2c: Secret32,
    mac_c: [u8; 32],
    made_ms: u32,
}

/// A live session: its keys, its counter window, and what it may still seal and open.
struct Session {
    tag: SessionTag,
    peer: PeerId,
    sid: [u8; 16],
    c2k: Secret32,
    k2c: Secret32,
    window: Window,
    confirmed_ms: u32,
    last_ms: u32,
    k2c_left: u64,
    c2k_left: u64,
}

/// A sealed request taken (its first record authenticated, its counter marked): what the route needs to answer.
pub struct Accepted {
    pub tag: SessionTag,
    pub peer: PeerId,
    pub counter: u32,
    /// the head (record 0) read as the Kindle's JSON reader reads it; None when it is not one flat object, or when
    /// what followed it does not open (a short route's body is its head alone): the answer is then a sealed error
    pub head: Option<JObj>,
    /// seals the answer, under the request's counter and route
    pub sealer: LinkSealer,
    /// a streamed body's opener, after record 0 (its remaining bytes stay buffered in it)
    pub opener: Option<LinkOpener>,
}

/// The link's state: peers, the card, sessions.
pub struct LinkState {
    device: Option<[u8; 16]>,
    name: String,
    peers: Vec<Peer>,
    /// the peers file did not read, or is not Grimoire's own: nothing pairs until Forget all
    storage_bad: bool,
    card: Option<Card>,
    after: Option<AfterPairing>,
    half: Vec<HalfOpen>,
    sessions: Vec<Session>,
    next_tag: u64,
    gen_seq: u32,
    starts: VecDeque<u32>,
    finds: VecDeque<[u8; 16]>,
    seen_dirty: bool,
    last_write_ms: Option<u32>,
    /// a Forget (or Forget all) is in memory but not yet in the file: written again, with backoff, until it is
    write_pending: bool,
    /// Forget all of a file that did not read: that file is not used until the new one is written
    fresh_pending: bool,
    /// when the last write failed (None after a success), and how long until the next try
    write_failed_ms: Option<u32>,
    write_gap_ms: u32,
    /// peers forgotten (or replaced) and sessions ended since link.rs last took them: what they started ends too
    forgotten: Vec<PeerId>,
    ended: Vec<SessionTag>,
    rng: Rng,
    saver: Saver,
}

/// Where a state draws its randomness from, and how it writes the peers file (each false on failure).
pub type Rng = Box<dyn FnMut(&mut [u8]) -> bool + Send>;
pub type Saver = Box<dyn FnMut(&[u8]) -> bool + Send>;

impl LinkState {
    /// A state with no peers, drawing randomness from `rng` and writing the peers file through `saver` (each
    /// false on failure).
    pub fn new(rng: Rng, saver: Saver) -> LinkState {
        LinkState {
            device: None,
            name: "Kindle".to_string(),
            peers: Vec::with_capacity(PEERS_MAX),
            storage_bad: false,
            card: None,
            after: None,
            half: Vec::new(),
            sessions: Vec::new(),
            next_tag: 1,
            gen_seq: 0,
            starts: VecDeque::new(),
            finds: VecDeque::new(),
            seen_dirty: false,
            last_write_ms: None,
            write_pending: false,
            fresh_pending: false,
            write_failed_ms: None,
            write_gap_ms: WRITE_RETRY_FIRST_MS,
            forgotten: Vec::new(),
            ended: Vec::new(),
            rng,
            saver,
        }
    }

    fn rand<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        (self.rng)(&mut b).then_some(b)
    }

    fn rand_secret(&mut self) -> Option<Secret32> {
        let mut k = Secret32::new([0u8; 32]);
        (self.rng)(k.bytes_mut()).then_some(k)
    }

    fn next_generation(&mut self) -> u32 {
        self.gen_seq = self.gen_seq.wrapping_add(1);
        self.gen_seq
    }

    /// The Kindle's link name, as it goes on the wire (cleaned by the caller to section 3's rules).
    pub fn set_name(&mut self, name: &str) {
        self.name = clean_name(name, "Kindle");
    }

    /// The Kindle's link name as it goes on the wire.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether a live session has this id.
    pub fn sessions_of_sid(&self, sid: &[u8; 16]) -> bool {
        self.sessions.iter().any(|s| s.sid == *sid)
    }

    /// This device's id, made once (kept with the first pairing). None without randomness.
    pub fn device(&mut self) -> Option<[u8; 16]> {
        if self.device.is_none() {
            self.device = self.rand::<16>();
        }
        self.device
    }

    // ---- the peers file (section 6.1) ----

    /// Takes the peers file as read: None for no file (no peers), Some of its bytes otherwise. A file that does not
    /// read as a whole is not used: nothing pairs until Forget all writes a new one.
    pub fn load(&mut self, text: Option<&[u8]>) {
        self.peers.clear();
        self.storage_bad = false;
        let Some(text) = text else { return };
        match parse_peers(text) {
            Some((device, entries)) => {
                self.device = Some(device);
                for (id, ltk, dev, name, paired_s, last_s) in entries {
                    let g = self.next_generation();
                    self.peers.push(Peer::new(id, ltk, dev, name, paired_s, last_s, g));
                }
            }
            None => self.storage_bad = true,
        }
    }

    /// The file could not be opened as Grimoire's own (its mode, owner or folder): nothing pairs until Forget all.
    pub fn storage_refused(&mut self) {
        self.peers.clear();
        self.storage_bad = true;
    }

    pub fn storage_ok(&self) -> bool {
        !self.storage_bad
    }

    /// The peers file's text for these peers (in the order given) and this device. It is written into one buffer
    /// sized exactly up front, the keys' digits straight into it: the buffer never grows (which would leave a freed
    /// copy of the keys before it), and no other buffer ever holds a key's digits. The caller wipes it.
    fn peers_text<'a>(device: &[u8; 16], peers: impl Iterator<Item = &'a Peer> + Clone, extra: Option<(&PeerId, &Secret32, &[u8; 16], &str, i64)>) -> Vec<u8> {
        type Line<'b> = (&'b PeerId, &'b Secret32, &'b [u8; 16], &'b str, i64, i64);
        let lines = || peers.clone().map(|p| (&p.id, &p.ltk, &p.device, p.name.as_str(), p.paired_s, p.last_seen_s)).chain(extra.map(|(id, ltk, dev, name, paired)| (id, ltk, dev, name, paired, 0)));
        let digits = |n: i64| n.to_string().len();
        // "peer " id " " key " " device " " paired " " seen " " name "\n"
        let line_len = |l: &Line| 5 + 32 + 1 + 64 + 1 + 32 + 1 + digits(l.4) + 1 + digits(l.5) + 1 + 2 * l.3.len() + 1;
        let size = PEERS_HEAD.len() + 1 + 7 + 32 + 1 + lines().map(|l| line_len(&l)).sum::<usize>();
        let mut out: Vec<u8> = Vec::with_capacity(size);
        let start = out.as_ptr();
        out.extend_from_slice(PEERS_HEAD.as_bytes());
        out.extend_from_slice(b"\ndevice ");
        push_hex(&mut out, device);
        out.push(b'\n');
        for (id, ltk, dev, name, paired, seen) in lines() {
            out.extend_from_slice(b"peer ");
            push_hex(&mut out, &id.0);
            out.push(b' ');
            push_hex(&mut out, ltk.bytes());
            out.push(b' ');
            push_hex(&mut out, dev);
            out.push(b' ');
            out.extend_from_slice(paired.to_string().as_bytes());
            out.push(b' ');
            out.extend_from_slice(seen.to_string().as_bytes());
            out.push(b' ');
            push_hex(&mut out, name.as_bytes());
            out.push(b'\n');
        }
        debug_assert!(out.len() == size && out.as_ptr() == start, "the peers file's buffer grew");
        out
    }

    /// Writes the file for `keep` peers (those `keep` says yes to) plus `extra`. False when it could not be written:
    /// the next try then waits (WRITE_RETRY_FIRST_MS, doubling up to WRITE_RETRY_MAX_MS).
    fn save_with(&mut self, keep: &dyn Fn(&Peer) -> bool, extra: Option<(&PeerId, &Secret32, &[u8; 16], &str, i64)>, now: u32) -> bool {
        let ok = match self.device() {
            Some(device) => {
                let mut text = Self::peers_text(&device, self.peers.iter().filter(|p| keep(p)), extra);
                let ok = (self.saver)(&text);
                wipe(&mut text);
                ok
            }
            None => false,
        };
        if ok {
            self.seen_dirty = false;
            self.write_pending = false;
            if std::mem::take(&mut self.fresh_pending) {
                self.storage_bad = false;
            }
            self.last_write_ms = Some(now);
            self.write_failed_ms = None;
            self.write_gap_ms = WRITE_RETRY_FIRST_MS;
        } else {
            if self.write_failed_ms.is_some() {
                self.write_gap_ms = self.write_gap_ms.saturating_mul(2).min(WRITE_RETRY_MAX_MS);
            }
            self.write_failed_ms = Some(now);
        }
        ok
    }

    /// Whether a Forget is in memory but not yet written to the file.
    pub fn write_pending(&self) -> bool {
        self.write_pending
    }

    // ---- peers ----

    /// The paired computers, oldest pairing first.
    pub fn peers(&self) -> Vec<PeerInfo> {
        let mut v: Vec<PeerInfo> = self
            .peers
            .iter()
            .map(|p| PeerInfo { id: p.id, name: p.name.clone(), paired_s: p.paired_s, last_seen_s: p.last_seen_s, in_session: self.sessions.iter().any(|s| s.peer == p.id) })
            .collect();
        v.sort_by_key(|p| p.paired_s);
        v
    }

    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// A paired computer's name from the peer list.
    pub fn peer_name(&self, id: &PeerId) -> Option<String> {
        self.peers.iter().find(|p| p.id == *id).map(|p| p.name.clone())
    }

    /// Forget one: its entry and key go from memory and its sessions end at once (link.rs ends the rest, from
    /// `take_forgotten`), then the file is rewritten without it. None when no such peer; Some(false) when the file
    /// could not be written: the computer is forgotten all the same, and `tick` writes the file again, with
    /// backoff, until it takes the change.
    pub fn forget(&mut self, id: &PeerId, now: u32) -> Option<bool> {
        if !self.peers.iter().any(|p| p.id == *id) {
            return None;
        }
        self.drop_peer(id);
        self.write_pending = true;
        Some(self.save_with(&|_: &Peer| true, None, now))
    }

    fn drop_peer(&mut self, id: &PeerId) {
        self.peers.retain(|p| p.id != *id);
        self.half.retain(|h| h.peer != *id);
        self.end_where(|s| s.peer == *id);
        self.forgotten.push(*id);
    }

    /// Forget every computer: all of them go from memory at once, then a new file with none is written (which also
    /// replaces a file that did not read, once written). The number forgotten, and whether the file took it (when
    /// not, as for Forget).
    pub fn forget_all(&mut self, now: u32) -> (usize, bool) {
        if self.storage_bad {
            self.device = None;
            self.fresh_pending = true;
        }
        let ids: Vec<PeerId> = self.peers.iter().map(|p| p.id).collect();
        for id in &ids {
            self.drop_peer(id);
        }
        self.write_pending = true;
        (ids.len(), self.save_with(&|_: &Peer| true, None, now))
    }

    /// Peers forgotten or replaced since the last call: whatever they started ends.
    pub fn take_forgotten(&mut self) -> Vec<PeerId> {
        std::mem::take(&mut self.forgotten)
    }

    /// Sessions ended since the last call (any way): whatever they started ends.
    pub fn take_ended(&mut self) -> Vec<SessionTag> {
        std::mem::take(&mut self.ended)
    }

    // ---- the pairing card (section 5.1) ----

    /// The user opened the pairing card: the attempt's ephemeral key and random are made now.
    pub fn card_open(&mut self, now: u32) -> Result<(), PairRefusal> {
        if self.storage_bad {
            return Err(PairRefusal::Storage);
        }
        if self.peers.len() >= PEERS_MAX {
            return Err(PairRefusal::Full);
        }
        if self.device().is_none() {
            return Err(PairRefusal::Storage);
        }
        self.card = None;
        let (Some(k_k), Some(n_k)) = (self.rand_secret(), self.rand::<32>()) else { return Err(PairRefusal::Storage) };
        let pk_k = x25519_public(k_k.bytes());
        self.card = Some(Card { opened_ms: now, k_k: Some(k_k), pk_k, n_k, attempt: Attempt::None });
        Ok(())
    }

    pub fn card_is_open(&self) -> bool {
        self.card.is_some()
    }

    /// Whether the card is announced and answers card probes (section 4.1): while it is open and pairs, before P1 or
    /// before the reveal. Once the numbers are compared, or the attempt ended, this card takes no other computer.
    pub fn card_announcing(&self) -> bool {
        self.card.as_ref().is_some_and(|c| matches!(c.attempt, Attempt::None | Attempt::Begun(_)))
    }

    /// The attempt ends without a pairing: its secrets are erased, the card says why.
    fn attempt_end(&mut self, why: PairFailure) {
        let Some(card) = self.card.as_mut() else { return };
        let ps = match &card.attempt {
            Attempt::Begun(b) => Some(b.ps),
            Attempt::Comparing(c) => Some(c.ps),
            Attempt::Failed { ps, .. } => *ps,
            Attempt::None => None,
            Attempt::Paired { .. } => return,
        };
        if let Attempt::Failed { .. } = card.attempt {
            return;
        }
        card.k_k = None;
        wipe(&mut card.n_k);
        card.attempt = Attempt::Failed { ps, why };
    }

    /// The timers: the card's 120 s, the after-pairing window, half-open sessions, the lazy last-seen write.
    pub fn tick(&mut self, now: u32) {
        let expired = self.card.as_ref().is_some_and(|c| since(now, c.opened_ms) >= CARD_MS && matches!(c.attempt, Attempt::None | Attempt::Begun(_) | Attempt::Comparing(_)));
        if expired {
            self.attempt_end(PairFailure::Timeout);
        }
        if self.after.as_ref().is_some_and(|a| since(now, a.stored_ms) >= AFTER_PAIRING_MS) {
            self.after = None;
        }
        self.half.retain(|h| since(now, h.made_ms) < HALF_OPEN_MS);
        // (a write the file needs, a Forget's, or the lazy last-seen one; after a failure, not before its backoff,
        // and never over a file that did not read unless Forget all replaces it)
        let due = self.write_failed_ms.is_none_or(|t| since(now, t) >= self.write_gap_ms);
        let seen_due = self.seen_dirty && self.last_write_ms.is_none_or(|t| since(now, t) >= LAST_SEEN_WRITE_MS);
        if due && (self.write_pending || seen_due) && (!self.storage_bad || self.fresh_pending) {
            self.save_with(&|_: &Peer| true, None, now);
        }
    }

    /// The card's state; called on every frame the card is up.
    pub fn card(&mut self, now: u32) -> PairCard {
        self.tick(now);
        let Some(c) = self.card.as_ref() else {
            return PairCard { phase: PairPhase::Closed, number: None, computer: None, left_ms: 0, confirm_ready: false };
        };
        let left_ms = CARD_MS.saturating_sub(since(now, c.opened_ms));
        match &c.attempt {
            Attempt::None | Attempt::Begun(_) => PairCard { phase: PairPhase::Waiting, number: None, computer: None, left_ms, confirm_ready: false },
            Attempt::Comparing(x) => PairCard {
                phase: if x.here { PairPhase::ConfirmedHere } else { PairPhase::Comparing },
                number: Some(PairNumber(x.number)),
                computer: Some(x.name_c.clone()),
                left_ms,
                confirm_ready: !x.here && since(now, x.shown_ms) >= CONFIRM_READY_MS,
            },
            Attempt::Paired { name_c } => PairCard { phase: PairPhase::Paired, number: None, computer: Some(name_c.clone()), left_ms: 0, confirm_ready: false },
            Attempt::Failed { why, .. } => PairCard { phase: PairPhase::Failed(*why), number: None, computer: None, left_ms: 0, confirm_ready: false },
        }
    }

    /// Confirm on the Kindle: taken only while the number is shown and ready. Stores the pairing when the
    /// computer confirmed already.
    pub fn card_confirm(&mut self, now: u32, now_s: i64) -> bool {
        self.tick(now);
        let Some(Card { attempt: Attempt::Comparing(x), .. }) = self.card.as_mut() else { return false };
        if x.here || since(now, x.shown_ms) < CONFIRM_READY_MS {
            return false;
        }
        x.here = true;
        if x.computer {
            self.store(now, now_s);
        }
        true
    }

    /// The card's number reached the panel at `at` (the time app_asked_seen counts from): Confirm's 1 s counts from
    /// then rather than from the reveal.
    pub fn card_number_seen(&mut self, at: u32) {
        if let Some(Card { attempt: Attempt::Comparing(x), .. }) = self.card.as_mut() {
            if !x.here {
                x.shown_ms = at;
            }
        }
    }

    /// Cancel on the card: the attempt ends as Cancelled.
    pub fn card_cancel(&mut self) {
        self.attempt_end(PairFailure::Cancelled);
    }

    /// The card is closed: an attempt under way ends as Cancelled. A stored pairing keeps its after-pairing answers.
    pub fn card_close(&mut self) {
        self.attempt_end(PairFailure::Cancelled);
        self.card = None;
    }

    /// The attempt ends because the Kindle sleeps or the row goes off (the card shows why until it is closed).
    pub fn card_interrupted(&mut self, why: PairFailure) {
        self.attempt_end(why);
    }

    /// Stores the pairing of a Comparing attempt both sides confirmed: the entry of the same computer device id it
    /// replaces is forgotten (its sessions end). A failed write ends the attempt as Storage.
    fn store(&mut self, now: u32, now_s: i64) -> bool {
        let Some(Card { attempt: Attempt::Comparing(x), .. }) = self.card.as_ref() else { return false };
        let (id, dev, name) = (PeerId(x.keys.peer_id), x.id_c, x.name_c.clone());
        let replaced: Vec<PeerId> = self.peers.iter().filter(|p| p.device == dev || p.id == id).map(|p| p.id).collect();
        let ltk = Secret32::copy_of(&x.keys.link_key);
        let keep = |p: &Peer| p.device != dev && p.id != id;
        if self.peers.iter().filter(|p| keep(p)).count() >= PEERS_MAX || !self.save_with(&keep, Some((&id, &ltk, &dev, &name, now_s)), now) {
            self.attempt_end(PairFailure::Storage);
            return false;
        }
        for r in &replaced {
            self.drop_peer(r);
        }
        let g = self.next_generation();
        self.peers.push(Peer::new(id, ltk, dev, name.clone(), now_s, 0, g));
        let Some(card) = self.card.as_mut() else { return true };
        if let Attempt::Comparing(x) = &card.attempt {
            self.after = Some(AfterPairing { ps: x.ps, mac_c: x.keys.mac_c, mac_k: x.keys.mac_k, stored_ms: now, last_status: x.last_status });
        }
        card.k_k = None;
        wipe(&mut card.n_k);
        card.attempt = Attempt::Paired { name_c: name };
        true
    }

    // ---- the pairing routes (section 5.2) ----

    /// P1, `POST /link/v2/pair/begin`.
    pub fn pair_begin(&mut self, body: &[u8], now: u32) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        version_two(&o)?;
        let (Some(id_c), Some(name_c), Some(pk_c), Some(commit)) = (o.hex::<16>("id"), o.str("name"), o.hex::<32>("pub"), o.hex::<32>("commit")) else {
            return Err(BAD_REQUEST);
        };
        if !name_ok(name_c.as_bytes()) {
            return Err(BAD_REQUEST);
        }
        let name_c = name_c.to_string();
        let Some(card) = self.card.as_ref() else { return Err(NO_CARD) };
        match card.attempt {
            Attempt::None => {}
            Attempt::Begun(_) | Attempt::Comparing(_) => {
                self.attempt_end(PairFailure::AnotherComputer);
                return Err(BUSY);
            }
            Attempt::Paired { .. } | Attempt::Failed { .. } => return Err(BUSY),
        }
        let (Some(ps), Some(id_k)) = (self.rand::<16>(), self.device()) else { return Err(FULL) };
        let Some(card) = self.card.as_mut() else { return Err(NO_CARD) };
        card.attempt = Attempt::Begun(Begun { ps, id_k, name_k: self.name.clone(), id_c, name_c, pk_c, commit });
        let mut a = format!("{{\"v\":2,\"ps\":\"{}\",\"id\":\"{}\",\"name\":", hex(&ps), hex(&id_k));
        json_str(&mut a, &self.name);
        a.push_str(&format!(",\"pub\":\"{}\",\"random\":\"{}\"}}", hex(&card.pk_k), hex(&card.n_k)));
        Ok(a)
    }

    /// Which part of the pairing a `ps` reaches, per the table of section 5.2.
    fn reach(&self, ps: &[u8; 16], after_too: bool) -> Reach {
        if after_too && self.after.as_ref().is_some_and(|a| a.ps == *ps) {
            return Reach::After;
        }
        let Some(card) = self.card.as_ref() else { return Reach::NoCard };
        match &card.attempt {
            Attempt::Begun(b) if b.ps == *ps => Reach::Begun,
            Attempt::Comparing(c) if c.ps == *ps => Reach::Comparing,
            Attempt::Failed { ps: Some(p), why } if p == ps => Reach::Gone(*why),
            _ => Reach::Order,
        }
    }

    /// P3, `POST /link/v2/pair/reveal`.
    pub fn pair_reveal(&mut self, body: &[u8], now: u32) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        let (Some(ps), Some(n_c)) = (o.hex::<16>("ps"), o.hex::<32>("random")) else { return Err(BAD_REQUEST) };
        match self.reach(&ps, false) {
            Reach::Begun => {}
            r => return Err(r.refusal()),
        }
        let Some(card) = self.card.as_mut() else { return Err(NO_CARD) };
        let Attempt::Begun(b) = &card.attempt else { return Err(ORDER) };
        if !same(&commit(&b.pk_c, &n_c), &b.commit) {
            self.attempt_end(PairFailure::Mismatch);
            return Err(COMMIT);
        }
        let dh = card.k_k.as_ref().and_then(|k| x25519(k.bytes(), &b.pk_c));
        let Some(dh) = dh else {
            self.attempt_end(PairFailure::Mismatch);
            return Err(KEY);
        };
        let Some(card) = self.card.as_mut() else { return Err(NO_CARD) };
        let Attempt::Begun(b) = std::mem::replace(&mut card.attempt, Attempt::None) else { return Err(ORDER) };
        let t = pair_transcript(&PairInputs { id_k: &b.id_k, name_k: b.name_k.as_bytes(), id_c: &b.id_c, name_c: b.name_c.as_bytes(), pk_k: &card.pk_k, pk_c: &b.pk_c, n_k: &card.n_k, n_c: &n_c });
        let th = sha256(&[&t]);
        let keys = pair_keys(&dh, &th);
        drop(dh);
        card.k_k = None;
        wipe(&mut card.n_k);
        card.attempt = Attempt::Comparing(Box::new(Comparing {
            ps: b.ps,
            id_c: b.id_c,
            name_c: b.name_c,
            keys,
            number: pair_number(&th),
            shown_ms: now,
            here: false,
            computer: false,
            last_status: None,
        }));
        Ok("{\"state\":\"compare\"}".to_string())
    }

    fn done_answer(mac_k: &[u8; 32]) -> String {
        format!("{{\"state\":\"done\",\"mac\":\"{}\"}}", hex(mac_k))
    }

    /// P4, `POST /link/v2/pair/confirm`.
    pub fn pair_confirm(&mut self, body: &[u8], now: u32, now_s: i64) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        let (Some(ps), Some(mac)) = (o.hex::<16>("ps"), o.hex::<32>("mac")) else { return Err(BAD_REQUEST) };
        match self.reach(&ps, true) {
            Reach::After => {
                let a = self.after.as_ref().ok_or(ORDER)?;
                if same(&mac, &a.mac_c) { Ok(Self::done_answer(&a.mac_k)) } else { Err(MAC) }
            }
            Reach::Comparing => {
                let Some(Card { attempt: Attempt::Comparing(x), .. }) = self.card.as_mut() else { return Err(ORDER) };
                if !same(&mac, &x.keys.mac_c) {
                    self.attempt_end(PairFailure::Mismatch);
                    return Err(MAC);
                }
                x.computer = true;
                if !x.here {
                    return Ok("{\"state\":\"waiting\"}".to_string());
                }
                if self.store(now, now_s) {
                    let a = self.after.as_ref().ok_or(ORDER)?;
                    Ok(Self::done_answer(&a.mac_k))
                } else {
                    Err(Reach::Gone(PairFailure::Storage).refusal())
                }
            }
            Reach::Begun => Err(ORDER),
            r => Err(r.refusal()),
        }
    }

    /// P5, `POST /link/v2/pair/status`.
    pub fn pair_status(&mut self, body: &[u8], now: u32) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        let Some(ps) = o.hex::<16>("ps") else { return Err(BAD_REQUEST) };
        let slow = |last: &mut Option<u32>| -> bool {
            if last.is_some_and(|t| since(now, t) < STATUS_GAP_MS) {
                return true;
            }
            *last = Some(now);
            false
        };
        match self.reach(&ps, true) {
            Reach::After => {
                let a = self.after.as_mut().ok_or(ORDER)?;
                if slow(&mut a.last_status) {
                    return Err(SLOW);
                }
                Ok(Self::done_answer(&a.mac_k))
            }
            Reach::Comparing => {
                let Some(Card { attempt: Attempt::Comparing(x), .. }) = self.card.as_mut() else { return Err(ORDER) };
                if slow(&mut x.last_status) {
                    return Err(SLOW);
                }
                Ok(if x.computer { "{\"state\":\"waiting\"}" } else { "{\"state\":\"compare\"}" }.to_string())
            }
            Reach::Begun => Err(ORDER),
            r => Err(r.refusal()),
        }
    }

    /// Cancel, `POST /link/v2/pair/cancel`.
    pub fn pair_cancel(&mut self, body: &[u8], now: u32) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        let Some(ps) = o.hex::<16>("ps") else { return Err(BAD_REQUEST) };
        match self.reach(&ps, false) {
            Reach::Begun | Reach::Comparing => {
                self.attempt_end(PairFailure::CancelledOnComputer);
                Ok("{\"state\":\"cancelled\"}".to_string())
            }
            r => Err(r.refusal()),
        }
    }

    // ---- sessions (section 7) ----

    fn new_tag(&mut self) -> SessionTag {
        let t = SessionTag(self.next_tag);
        self.next_tag += 1;
        t
    }

    /// `POST /link/v2/session/start`: no X25519 work before the tag proved a paired computer sent it.
    pub fn session_start(&mut self, body: &[u8], now: u32) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        version_two(&o)?;
        let (Some(nc), Some(e_c), Some(tag)) = (o.hex::<32>("random"), o.hex::<32>("pub"), o.hex::<16>("tag")) else { return Err(BAD_REQUEST) };
        // every paired computer's start key, compared in constant time, all of them
        let mut hit: Option<usize> = None;
        for (i, p) in self.peers.iter().enumerate() {
            let t = start_tag(p.k_start.bytes(), &nc, &e_c);
            if same(&t, &tag) {
                hit = Some(i);
            }
        }
        let Some(i) = hit else { return Err(UNKNOWN_PEER) };
        if self.peers[i].recent.iter().any(|r| *r == nc) {
            return Err(REPLAY);
        }
        if self.peers[i].recent.len() >= RECENT_STARTS {
            self.peers[i].recent.pop_front();
        }
        self.peers[i].recent.push_back(nc);
        while self.starts.front().is_some_and(|&t| since(now, t) >= 1000) {
            self.starts.pop_front();
        }
        if self.starts.len() >= STARTS_PER_S {
            return Err(FULL);
        }
        self.starts.push_back(now);
        let (Some(ns), Some(e_k)) = (self.rand::<32>(), self.rand_secret()) else { return Err(FULL) };
        let e_k_pub = x25519_public(e_k.bytes());
        let Some(dh_e) = x25519(e_k.bytes(), &e_c) else { return Err(KEY) };
        drop(e_k);
        let p = &self.peers[i];
        let ths = sha256(&[&session_transcript(&p.id.0, &nc, &ns, &e_c, &e_k_pub)]);
        let keys = session_keys(p.ltk.bytes(), &dh_e, &ths);
        drop(dh_e);
        let (peer, generation) = (p.id, p.generation);
        self.half.retain(|h| h.peer != peer);
        let SessionKeys { sid, c2k, k2c, mac_k, mac_c, .. } = keys;
        self.half.push(HalfOpen { peer, generation, sid, c2k, k2c, mac_c, made_ms: now });
        Ok(format!("{{\"v\":2,\"sid\":\"{}\",\"random\":\"{}\",\"pub\":\"{}\",\"mac\":\"{}\"}}", hex(&sid), hex(&ns), hex(&e_k_pub), hex(&mac_k)))
    }

    /// `POST /link/v2/session/confirm`: the half-open session becomes live.
    pub fn session_confirm(&mut self, body: &[u8], now: u32, now_s: i64) -> Plain {
        self.tick(now);
        let o = json_object(body).ok_or(BAD_REQUEST)?;
        let (Some(sid), Some(mac)) = (o.hex::<16>("sid"), o.hex::<32>("mac")) else { return Err(BAD_REQUEST) };
        let Some(h) = self.half.iter().position(|h| h.sid == sid) else { return Err(NO_SESSION) };
        let (peer, generation) = (self.half[h].peer, self.half[h].generation);
        let Some(p) = self.peers.iter_mut().find(|p| p.id == peer && p.generation == generation) else {
            self.half.remove(h);
            return Err(UNKNOWN_PEER);
        };
        if !same(&mac, &self.half[h].mac_c) {
            return Err(MAC);
        }
        p.last_seen_s = now_s;
        self.seen_dirty = true;
        let half = self.half.remove(h);
        self.end_where(|s| s.peer == peer);
        let tag = self.new_tag();
        self.sessions.push(Session { tag, peer, sid: half.sid, c2k: half.c2k, k2c: half.k2c, window: Window::default(), confirmed_ms: now, last_ms: now, k2c_left: SESSION_BYTES, c2k_left: SESSION_BYTES });
        Ok("{\"ok\":true}".to_string())
    }

    fn end_where(&mut self, gone: impl Fn(&Session) -> bool) {
        let mut i = 0;
        while i < self.sessions.len() {
            if gone(&self.sessions[i]) {
                let s = self.sessions.remove(i);
                self.ended.push(s.tag);
            } else {
                i += 1;
            }
        }
    }

    /// Whether the session behind a tag is still live.
    pub fn session_alive(&self, tag: SessionTag) -> bool {
        self.sessions.iter().any(|s| s.tag == tag)
    }

    /// The peer a live session belongs to.
    pub fn session_peer(&self, tag: SessionTag) -> Option<PeerId> {
        self.sessions.iter().find(|s| s.tag == tag).map(|s| s.peer)
    }

    /// The live session of a peer.
    pub fn peer_session(&self, peer: &PeerId) -> Option<SessionTag> {
        self.sessions.iter().find(|s| s.peer == *peer).map(|s| s.tag)
    }

    /// Whether any session is live (the link mark).
    pub fn any_session(&self) -> bool {
        !self.sessions.is_empty()
    }

    /// One session ends now (session/end, unpair after its answer, the counter's end).
    pub fn end_session(&mut self, tag: SessionTag) {
        self.end_where(|s| s.tag == tag);
    }

    /// Every session and half-open session ends (the row off, sleep).
    pub fn end_all_sessions(&mut self) {
        self.half.clear();
        self.end_where(|_| true);
    }

    /// The sessions' own ends: 10 minutes with nothing accepted and nothing `busy` says it holds for them (a held
    /// answer, a body coming in, a viewer on its token), and 4 hours after the confirm.
    pub fn sessions_tick(&mut self, now: u32, busy: &dyn Fn(SessionTag) -> bool) {
        let gone: Vec<SessionTag> = self
            .sessions
            .iter()
            .filter(|s| since(now, s.confirmed_ms) >= SESSION_MAX_MS || (since(now, s.last_ms) >= SESSION_IDLE_MS && !busy(s.tag)))
            .map(|s| s.tag)
            .collect();
        self.end_where(|s| gone.contains(&s.tag));
    }

    /// Something the session holds or streams counts as use now (a held answer answered, a body record taken).
    pub fn session_used(&mut self, tag: SessionTag, now: u32) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.tag == tag) {
            s.last_ms = now;
        }
    }

    /// Counts request bytes opened under a session's computer-to-Kindle key beyond its first record (a PDF body's
    /// records); the session ends past 2^36. False when it ended.
    pub fn session_opened(&mut self, tag: SessionTag, bytes: u64) -> bool {
        let Some(s) = self.sessions.iter_mut().find(|s| s.tag == tag) else { return false };
        s.c2k_left = s.c2k_left.saturating_sub(bytes);
        if s.c2k_left == 0 {
            self.end_session(tag);
            return false;
        }
        true
    }

    /// Opens a sealed request (section 8): the live session by its id, the counter checked against the window, the
    /// first record opened and only then the counter marked. `body` is the whole body of a short route, or the first
    /// bytes of a streamed one (`stream`); `reserve` is the most its answer may seal, taken from the session's
    /// bytes. A plain error when the request is not taken.
    pub fn open_request(&mut self, sid: &[u8; 16], n: u32, route: &str, body: &[u8], stream: bool, reserve: u64, now: u32) -> Result<Accepted, PlainError> {
        self.tick(now);
        let Some(i) = self.sessions.iter().position(|s| s.sid == *sid) else { return Err(NO_SESSION) };
        if !self.sessions[i].window.check(n) {
            return Err(REPLAY);
        }
        let s = &mut self.sessions[i];
        let mut opener = LinkOpener::request(&s.c2k, n, route);
        let mut plain = Vec::new();
        let r = opener.feed(body, &mut plain, 1);
        if opener.records() == 0 {
            wipe(&mut plain);
            return Err(BAD_RECORD);
        }
        // (only an authenticated request may end its session for want of bytes: the session id travels in the clear)
        if s.k2c_left < reserve {
            wipe(&mut plain);
            let tag = s.tag;
            self.end_session(tag);
            return Err(NO_SESSION);
        }
        // (a request's head is padded to 256, 512, 768 or 1024 bytes, section 8.3: any other is no head to use)
        let padded = plain.len() % HEAD_PAD == 0 && (HEAD_PAD..=REQUEST_HEAD_MAX).contains(&plain.len());
        s.window.mark(n);
        s.last_ms = now;
        s.c2k_left = s.c2k_left.saturating_sub(opener.opened());
        s.k2c_left -= reserve;
        let sealer = LinkSealer::answer(&s.k2c, n, route, reserve);
        let (tag, peer) = (s.tag, s.peer);
        let whole = matches!(r, Ok(Opened::Done));
        let head = match (stream, &r) {
            (false, Ok(Opened::Done)) | (true, Ok(Opened::More)) if padded => json_object(&plain),
            _ => None,
        };
        wipe(&mut plain);
        let opener = (stream && head.is_some() && !whole).then_some(opener);
        Ok(Accepted { tag, peer, counter: n, head, sealer, opener })
    }

    /// Whether a session reached its counter's or its bytes' end with the request just taken: link.rs ends it once
    /// that request's answer is out.
    pub fn session_spent(&self, tag: SessionTag) -> bool {
        self.sessions.iter().find(|s| s.tag == tag).is_some_and(|s| s.window.hi() == u32::MAX || s.c2k_left == 0 || s.k2c_left == 0)
    }

    /// Gives back what a sealer took of its session's Kindle-to-computer budget and did not seal (a render's, as its
    /// child reported it, rounded so that never more comes back than went unused).
    pub fn session_refund(&mut self, tag: SessionTag, bytes: u64) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.tag == tag) {
            s.k2c_left = s.k2c_left.saturating_add(bytes).min(SESSION_BYTES);
        }
    }

    /// Takes `bytes` more of a session's Kindle-to-computer budget for a sealer made apart (a render's); false when
    /// the session has not that much left (it then ends).
    pub fn session_reserve(&mut self, tag: SessionTag, bytes: u64) -> bool {
        let Some(s) = self.sessions.iter_mut().find(|s| s.tag == tag) else { return false };
        if s.k2c_left < bytes {
            self.end_session(tag);
            return false;
        }
        s.k2c_left -= bytes;
        true
    }

    // ---- finding a paired Kindle (section 4.2) ----

    /// A find probe's random and tag, after the budgets: dropped when `r` was among the last 64 that matched, else
    /// checked against every peer's find key (constant time, all of them). The answer's tag on a match.
    pub fn find(&mut self, r: &[u8; 16], t: &[u8; 16], port: u16) -> Option<[u8; 16]> {
        if self.finds.iter().any(|x| x == r) {
            return None;
        }
        let mut hit: Option<usize> = None;
        for (i, p) in self.peers.iter().enumerate() {
            if same(&find_tag(p.k_find.bytes(), r), t) {
                hit = Some(i);
            }
        }
        let i = hit?;
        if self.finds.len() >= RECENT_FINDS {
            self.finds.pop_front();
        }
        self.finds.push_back(*r);
        Some(here_tag(self.peers[i].k_find.bytes(), r, port))
    }

    // ---- children ----

    /// Every secret zeroed and dropped (a forked child's first act): peers, sessions, half-open sessions, the card.
    pub fn wipe(&mut self) {
        self.card = None;
        self.after = None;
        self.half.clear();
        self.sessions.clear();
        self.peers.clear();
        self.finds.clear();
    }
}

/// The member `"v"` of a plain message that carries it: 2, or `400 version` for another (`400 bad-request` without).
fn version_two(o: &JObj) -> Result<(), PlainError> {
    match o.get("v") {
        Some(JVal::Int(2)) => Ok(()),
        Some(JVal::Int(_)) => Err(VERSION_ERROR),
        _ => Err(BAD_REQUEST),
    }
}

enum Reach {
    /// the card is closed
    NoCard,
    /// a `ps` that is not the attempt's, or an attempt in no state to take the message
    Order,
    /// the attempt ended without a pairing
    Gone(PairFailure),
    Begun,
    Comparing,
    /// a stored pairing's after-pairing window
    After,
}

impl Reach {
    fn refusal(&self) -> PlainError {
        match self {
            Reach::NoCard => NO_CARD,
            Reach::Gone(why) => plain(410, why.code()),
            _ => ORDER,
        }
    }
}

/// One `peer` line's fields: peer id, link key, the computer's device id, its name, paired and last-seen dates.
type PeerLine = (PeerId, Secret32, [u8; 16], String, i64, i64);

/// The peers file read (section 6.1): its device id and peers, or None when any line does not read.
fn parse_peers(text: &[u8]) -> Option<([u8; 16], Vec<PeerLine>)> {
    if text.len() > PEERS_FILE_MAX {
        return None;
    }
    let text = std::str::from_utf8(text).ok()?;
    let mut lines = text.lines();
    if lines.next()? != PEERS_HEAD {
        return None;
    }
    let device = unhex::<16>(lines.next()?.strip_prefix("device ")?)?;
    let mut peers: Vec<PeerLine> = Vec::new();
    let date = |s: &str| -> Option<i64> { (!s.is_empty() && s.len() <= 19 && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse().ok()).flatten() };
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(' ').collect();
        if f.len() != 7 || f[0] != "peer" || peers.len() >= PEERS_MAX {
            return None;
        }
        let id = PeerId(unhex::<16>(f[1])?);
        let ltk = Secret32::from_hex(f[2])?;
        let dev = unhex::<16>(f[3])?;
        let (paired, seen) = (date(f[4])?, date(f[5])?);
        if f[6].len() % 2 != 0 || f[6].len() > 2 * NAME_BYTES_MAX {
            return None;
        }
        let name_bytes: Vec<u8> = (0..f[6].len() / 2).map(|i| u8::from_str_radix(f[6].get(2 * i..2 * i + 2)?, 16).ok()).collect::<Option<Vec<u8>>>()?;
        if !name_ok(&name_bytes) || f[6].bytes().any(|c| c.is_ascii_uppercase()) {
            return None;
        }
        if peers.iter().any(|p| p.0 == id) {
            return None;
        }
        peers.push((id, ltk, dev, String::from_utf8(name_bytes).ok()?, paired, seen));
    }
    Some((device, peers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A state whose randomness counts up from a seed and whose file is kept in memory (`fail` makes writes fail).
    struct Rig {
        st: LinkState,
        file: Arc<Mutex<Option<Vec<u8>>>>,
        fail: Arc<Mutex<bool>>,
    }

    fn rig(seed: u8) -> Rig {
        let file = Arc::new(Mutex::new(None));
        let fail = Arc::new(Mutex::new(false));
        let mut n = seed as u32 * 1000;
        let (f2, fail2) = (file.clone(), fail.clone());
        let st = LinkState::new(
            Box::new(move |b: &mut [u8]| {
                for x in b.iter_mut() {
                    n = n.wrapping_mul(1103515245).wrapping_add(12345);
                    *x = (n >> 16) as u8;
                }
                true
            }),
            Box::new(move |t: &[u8]| {
                if *fail2.lock().unwrap() {
                    return false;
                }
                *f2.lock().unwrap() = Some(t.to_vec());
                true
            }),
        );
        Rig { st, file, fail }
    }

    /// A computer's side of the pairing, as the spec's checklist has it.
    struct Computer {
        k_c: [u8; 32],
        n_c: [u8; 32],
        id: [u8; 16],
        name: String,
    }

    impl Computer {
        fn new(b: u8, name: &str) -> Computer {
            Computer { k_c: [b; 32], n_c: [b.wrapping_add(1); 32], id: [b; 16], name: name.to_string() }
        }
        fn p1(&self) -> Vec<u8> {
            let pk = x25519_public(&self.k_c);
            let mut s = format!("{{\"v\":2,\"id\":\"{}\",\"name\":", hex(&self.id));
            json_str(&mut s, &self.name);
            s.push_str(&format!(",\"pub\":\"{}\",\"commit\":\"{}\"}}", hex(&pk), hex(&commit(&pk, &self.n_c))));
            s.into_bytes()
        }
        /// From the P1 answer: ps, and the keys and number this computer computes.
        fn derive(&self, answer: &str) -> ([u8; 16], PairKeys, u32) {
            let o = json_object(answer.as_bytes()).expect("a P1 answer");
            let (ps, id_k, name_k, pk_k, n_k) = (o.hex::<16>("ps").unwrap(), o.hex::<16>("id").unwrap(), o.str("name").unwrap(), o.hex::<32>("pub").unwrap(), o.hex::<32>("random").unwrap());
            let pk_c = x25519_public(&self.k_c);
            let t = pair_transcript(&PairInputs { id_k: &id_k, name_k: name_k.as_bytes(), id_c: &self.id, name_c: self.name.as_bytes(), pk_k: &pk_k, pk_c: &pk_c, n_k: &n_k, n_c: &self.n_c });
            let th = sha256(&[&t]);
            let dh = x25519(&self.k_c, &pk_k).unwrap();
            (ps, pair_keys(&dh, &th), pair_number(&th))
        }
        fn p3(&self, ps: &[u8; 16]) -> Vec<u8> {
            format!("{{\"ps\":\"{}\",\"random\":\"{}\"}}", hex(ps), hex(&self.n_c)).into_bytes()
        }
    }

    fn ps_msg(ps: &[u8; 16]) -> Vec<u8> {
        format!("{{\"ps\":\"{}\"}}", hex(ps)).into_bytes()
    }
    fn mac_msg(ps: &[u8; 16], mac: &[u8; 32]) -> Vec<u8> {
        format!("{{\"ps\":\"{}\",\"mac\":\"{}\"}}", hex(ps), hex(mac)).into_bytes()
    }

    /// Pairs computer `c` (the Kindle confirming first when `kindle_first`): its peer id and link key.
    fn pair(r: &mut Rig, c: &Computer, now: u32, kindle_first: bool) -> (PeerId, Secret32) {
        r.st.card_open(now).expect("the card opens");
        let a = r.st.pair_begin(&c.p1(), now).expect("P1");
        let (ps, keys, number) = c.derive(&a);
        assert_eq!(r.st.pair_reveal(&c.p3(&ps), now + 10), Ok("{\"state\":\"compare\"}".into()));
        let card = r.st.card(now + 20);
        assert_eq!((card.phase, card.number.map(|n| n.text()), card.computer.as_deref()), (PairPhase::Comparing, Some(PairNumber(number).text()), Some(c.name.as_str())));
        assert!(!card.confirm_ready && !r.st.card_confirm(now + 500, 1000), "Confirm takes no input for about 1 s");
        let done = format!("{{\"state\":\"done\",\"mac\":\"{}\"}}", hex(&keys.mac_k));
        if kindle_first {
            assert!(r.st.card_confirm(now + 1100, 1000));
            assert_eq!(r.st.card(now + 1100).phase, PairPhase::ConfirmedHere);
            assert_eq!(r.st.pair_status(&ps_msg(&ps), now + 1200), Ok("{\"state\":\"compare\"}".into()));
            assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), now + 1300, 1000), Ok(done.clone()));
        } else {
            assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), now + 1100, 1000), Ok("{\"state\":\"waiting\"}".into()));
            assert_eq!(r.st.pair_status(&ps_msg(&ps), now + 1200), Ok("{\"state\":\"waiting\"}".into()));
            assert!(r.st.card_confirm(now + 1300, 1000));
        }
        assert_eq!(r.st.card(now + 1400).phase, PairPhase::Paired);
        // a computer that missed the answer gets it again, card or no card, for 30 s
        r.st.card_close();
        assert_eq!(r.st.pair_status(&ps_msg(&ps), now + 2000), Ok(done.clone()));
        assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), now + 2100, 1000), Ok(done));
        (PeerId(keys.peer_id), Secret32::new(*keys.link_key.bytes()))
    }

    // The transcript holds the Kindle's name as P1 answered it: renaming the Kindle between P1 and the reveal changes
    // nothing of the number, and a low-order computer key at the reveal ends the attempt as a mismatch (403 key).
    #[test]
    fn the_reveal_uses_p1s_name_and_refuses_a_low_order_key() {
        let mut r = rig(14);
        let c = Computer::new(61, "Laptop");
        r.st.card_open(0).unwrap();
        let a = r.st.pair_begin(&c.p1(), 0).unwrap();
        let (ps, _keys, number) = c.derive(&a);
        r.st.set_name("Renamed Kindle");
        assert_eq!(r.st.pair_reveal(&c.p3(&ps), 10), Ok("{\"state\":\"compare\"}".into()));
        assert_eq!(r.st.card(20).number.map(|n| n.text()), Some(PairNumber(number).text()));
        r.st.card_close();
        // a public key of order 1 (all zeros, with its commitment): X25519 gives all zeros, refused
        let zero = [0u8; 32];
        let mut p1 = format!("{{\"v\":2,\"id\":\"{}\",\"name\":\"PC\"", hex(&[7u8; 16]));
        p1.push_str(&format!(",\"pub\":\"{}\",\"commit\":\"{}\"}}", hex(&zero), hex(&commit(&zero, &[8u8; 32]))));
        r.st.card_open(1000).unwrap();
        let a = r.st.pair_begin(p1.as_bytes(), 1000).unwrap();
        let ps = json_object(a.as_bytes()).unwrap().hex::<16>("ps").unwrap();
        let p3 = format!("{{\"ps\":\"{}\",\"random\":\"{}\"}}", hex(&ps), hex(&[8u8; 32]));
        assert_eq!(r.st.pair_reveal(p3.as_bytes(), 1010), Err(KEY));
        assert_eq!(r.st.card(1020).phase, PairPhase::Failed(PairFailure::Mismatch));
    }

    #[test]
    fn a_pairing_both_orders() {
        for kindle_first in [true, false] {
            let mut r = rig(1);
            let (id, _) = pair(&mut r, &Computer::new(5, "Lucía’s MacBook"), 1000, kindle_first);
            let peers = r.st.peers();
            assert_eq!(peers.len(), 1);
            assert_eq!((peers[0].id, peers[0].name.as_str(), peers[0].paired_s, peers[0].last_seen_s), (id, "Lucía’s MacBook", 1000, 0));
            // the file reads back to the same peer
            let text = r.file.lock().unwrap().clone().expect("written");
            let mut again = rig(2);
            again.st.load(Some(&text));
            assert!(again.st.storage_ok());
            assert_eq!(again.st.peers()[0].id, id);
            assert_eq!(again.st.device(), r.st.device());
        }
    }

    #[test]
    fn after_pairing_the_answers_last_thirty_seconds() {
        let mut r = rig(3);
        let c = Computer::new(7, "Studio PC");
        r.st.card_open(0).unwrap();
        let a = r.st.pair_begin(&c.p1(), 0).unwrap();
        let (ps, keys, _) = c.derive(&a);
        r.st.pair_reveal(&c.p3(&ps), 0).unwrap();
        // a pairing stored at 119 s keeps its 30 s
        assert!(r.st.card_confirm(110_000, 0));
        assert!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), 119_000, 0).is_ok());
        assert_eq!(r.st.card(125_000).phase, PairPhase::Paired, "no timeout after the store");
        assert!(r.st.pair_status(&ps_msg(&ps), 148_000).is_ok());
        assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &[1; 32]), 148_500, 0), Err(MAC), "a wrong MAC after done");
        assert_eq!(r.st.peer_count(), 1, "and the pairing stays");
        assert_eq!(r.st.pair_status(&ps_msg(&ps), 149_100), Err(ORDER), "after the window: an unknown ps while the card is open");
        r.st.card_close();
        assert_eq!(r.st.pair_status(&ps_msg(&ps), 149_600), Err(NO_CARD));
        assert_eq!(r.st.pair_cancel(&ps_msg(&ps), 149_600), Err(NO_CARD));
    }

    #[test]
    fn the_attempt_table() {
        let mut r = rig(4);
        let (c, other) = (Computer::new(9, "Laptop"), Computer::new(11, "Intruder"));
        // no card: P1 and the rest
        assert_eq!(r.st.pair_begin(&c.p1(), 0), Err(NO_CARD));
        assert_eq!(r.st.pair_status(&ps_msg(&[0; 16]), 0), Err(NO_CARD));
        r.st.card_open(0).unwrap();
        assert_eq!(r.st.pair_begin(b"{\"v\":2}", 0), Err(BAD_REQUEST), "a malformed P1 changes nothing");
        assert_eq!(r.st.pair_begin(b"{\"v\":3,\"id\":\"00\"}", 0), Err(VERSION_ERROR));
        assert_eq!(r.st.pair_status(&ps_msg(&[0; 16]), 0), Err(ORDER));
        let a = r.st.pair_begin(&c.p1(), 0).unwrap();
        let (ps, keys, _) = c.derive(&a);
        assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), 10, 0), Err(ORDER), "P4 before the reveal");
        assert_eq!(r.st.pair_status(&ps_msg(&ps), 10), Err(ORDER), "P5 before the reveal");
        r.st.pair_reveal(&c.p3(&ps), 20).unwrap();
        assert_eq!(r.st.pair_reveal(&c.p3(&ps), 30), Err(ORDER), "a second reveal");
        assert!(r.st.pair_status(&ps_msg(&ps), 40).is_ok());
        assert_eq!(r.st.pair_status(&ps_msg(&ps), 300), Err(SLOW));
        assert!(r.st.pair_status(&ps_msg(&ps), 450).is_ok());
        // a second computer's P1 ends the attempt
        assert_eq!(r.st.pair_begin(&other.p1(), 500), Err(BUSY));
        assert_eq!(r.st.card(500).phase, PairPhase::Failed(PairFailure::AnotherComputer));
        assert_eq!(r.st.pair_status(&ps_msg(&ps), 1000), Err(plain(410, "busy")));
        assert_eq!(r.st.pair_begin(&c.p1(), 1000), Err(BUSY), "P1 after the end");
        assert!(!r.st.card_confirm(2000, 0));
        assert_eq!(r.st.peer_count(), 0);

        // a reveal that does not open the commitment
        r.st.card_close();
        r.st.card_open(10_000).unwrap();
        let a = r.st.pair_begin(&c.p1(), 10_000).unwrap();
        let (ps, keys, _) = c.derive(&a);
        let wrong = format!("{{\"ps\":\"{}\",\"random\":\"{}\"}}", hex(&ps), hex(&[0u8; 32]));
        assert_eq!(r.st.pair_reveal(wrong.as_bytes(), 10_100), Err(COMMIT));
        assert_eq!(r.st.card(10_100).phase, PairPhase::Failed(PairFailure::Mismatch));
        assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), 10_200, 0), Err(plain(410, "mismatch")));

        // a wrong MAC
        r.st.card_close();
        r.st.card_open(20_000).unwrap();
        let a = r.st.pair_begin(&c.p1(), 20_000).unwrap();
        let (ps, _, _) = c.derive(&a);
        r.st.pair_reveal(&c.p3(&ps), 20_000).unwrap();
        assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &[7; 32]), 20_100, 0), Err(MAC));
        assert_eq!(r.st.card(20_100).phase, PairPhase::Failed(PairFailure::Mismatch));

        // the computer cancels, then a cancel after the end
        r.st.card_close();
        r.st.card_open(30_000).unwrap();
        let a = r.st.pair_begin(&c.p1(), 30_000).unwrap();
        let (ps, _, _) = c.derive(&a);
        assert_eq!(r.st.pair_cancel(&ps_msg(&ps), 30_100), Ok("{\"state\":\"cancelled\"}".into()));
        assert_eq!(r.st.card(30_100).phase, PairPhase::Failed(PairFailure::CancelledOnComputer));
        assert_eq!(r.st.pair_cancel(&ps_msg(&ps), 30_200), Err(plain(410, "cancelled")));

        // 120 s
        r.st.card_close();
        r.st.card_open(40_000).unwrap();
        let a = r.st.pair_begin(&c.p1(), 40_000).unwrap();
        let (ps, _, _) = c.derive(&a);
        assert_eq!(r.st.card(40_000 + CARD_MS).phase, PairPhase::Failed(PairFailure::Timeout));
        assert_eq!(r.st.pair_reveal(&c.p3(&ps), 40_000 + CARD_MS), Err(plain(410, "timeout")));

        // Cancel on the Kindle, and closing the card mid-attempt
        r.st.card_close();
        r.st.card_open(200_000).unwrap();
        r.st.pair_begin(&c.p1(), 200_000).unwrap();
        r.st.card_cancel();
        assert_eq!(r.st.card(200_000).phase, PairPhase::Failed(PairFailure::Cancelled));
        r.st.card_close();
        assert_eq!(r.st.card(200_000).phase, PairPhase::Closed);
        assert_eq!(r.st.peer_count(), 0);
    }

    #[test]
    fn a_failed_store_pairs_nothing() {
        let mut r = rig(5);
        let c = Computer::new(13, "Desk Mini");
        r.st.card_open(0).unwrap();
        let a = r.st.pair_begin(&c.p1(), 0).unwrap();
        let (ps, keys, _) = c.derive(&a);
        r.st.pair_reveal(&c.p3(&ps), 0).unwrap();
        assert!(r.st.card_confirm(2000, 0));
        *r.fail.lock().unwrap() = true;
        assert_eq!(r.st.pair_confirm(&mac_msg(&ps, &keys.mac_c), 2100, 0), Err(plain(410, "storage")));
        assert_eq!(r.st.card(2100).phase, PairPhase::Failed(PairFailure::Storage));
        assert_eq!(r.st.peer_count(), 0);
        assert!(r.file.lock().unwrap().is_none());
    }

    #[test]
    fn the_card_opens_with_room_and_a_good_file_only() {
        let mut r = rig(6);
        for i in 0..PEERS_MAX as u8 {
            pair(&mut r, &Computer::new(20 + 2 * i, &format!("PC {i}")), 10_000 * i as u32, true);
        }
        assert_eq!(r.st.card_open(100_000), Err(PairRefusal::Full));
        r.st.load(Some(b"grimoire-link-peers 2\ndevice 00\n"));
        assert!(!r.st.storage_ok());
        assert_eq!(r.st.card_open(100_000), Err(PairRefusal::Storage));
        assert_eq!(r.st.peer_count(), 0, "a file that does not read is not used");
        assert_eq!(r.st.forget_all(100_000), (0, true));
        assert!(r.st.storage_ok() && r.st.card_open(100_000).is_ok(), "Forget all writes a new file");
    }

    // Forget with a file that cannot be written: the computer is forgotten at once all the same (its sessions end,
    // it cannot start one), the file is written again after its backoff, never on every tick, and once it takes the
    // change the computer is gone from it too. Forget all of a file that did not read keeps it unused until the new
    // file is written.
    #[test]
    fn forget_holds_when_the_file_cannot_be_written() {
        let mut r = rig(12);
        let (id, ltk) = pair(&mut r, &Computer::new(51, "Laptop"), 0, true);
        let (other, _) = pair(&mut r, &Computer::new(53, "Desk"), 10_000, true);
        session(&mut r, &ltk, &id, 1, 20_000);
        let writes = Arc::new(Mutex::new(0u32));
        *r.fail.lock().unwrap() = true;
        assert_eq!(r.st.forget(&id, 21_000), Some(false));
        assert!(!r.st.any_session() && r.st.peer_count() == 1 && r.st.write_pending());
        assert_eq!(r.st.session_start(&start_msg(&ltk, &id, [9; 32], [2; 32]), 21_100), Err(UNKNOWN_PEER));
        let w = writes.clone();
        r.st.saver = Box::new(move |_t: &[u8]| {
            *w.lock().unwrap() += 1;
            false
        });
        for t in (21_100..21_000 + WRITE_RETRY_FIRST_MS).step_by(100) {
            r.st.tick(t);
        }
        assert_eq!(*writes.lock().unwrap(), 0, "no write before its backoff");
        r.st.tick(21_000 + WRITE_RETRY_FIRST_MS);
        assert_eq!(*writes.lock().unwrap(), 1);
        r.st.tick(21_000 + WRITE_RETRY_FIRST_MS + 100);
        assert_eq!(*writes.lock().unwrap(), 1, "the next waits twice as long");
        let f2 = r.file.clone();
        r.st.saver = Box::new(move |t: &[u8]| {
            *f2.lock().unwrap() = Some(t.to_vec());
            true
        });
        r.st.tick(21_000 + 3 * WRITE_RETRY_FIRST_MS);
        assert!(!r.st.write_pending());
        let text = String::from_utf8(r.file.lock().unwrap().clone().unwrap()).unwrap();
        assert!(!text.contains(&hex(&id.0)) && text.contains(&hex(&other.0)), "the file took the Forget");
        // Forget all of a file that did not read
        r.st.load(Some(b"grimoire-link-peers 2\ndevice 00\n"));
        r.st.saver = Box::new(|_t: &[u8]| false);
        assert_eq!(r.st.forget_all(200_000), (0, false));
        assert!(!r.st.storage_ok(), "still unused: the new file is not written yet");
        let f3 = r.file.clone();
        r.st.saver = Box::new(move |t: &[u8]| {
            *f3.lock().unwrap() = Some(t.to_vec());
            true
        });
        r.st.tick(200_000 + WRITE_RETRY_FIRST_MS);
        assert!(r.st.storage_ok() && r.st.card_open(205_100).is_ok());
    }

    // The peers file's text is written into a buffer that never grows (its key digits land only there), and it reads
    // back as it was written.
    #[test]
    fn the_peers_file_is_written_in_one_buffer_and_reads_back() {
        let mut r = rig(13);
        let (id, ltk) = pair(&mut r, &Computer::new(55, "Ünïcode name"), 0, true);
        pair(&mut r, &Computer::new(57, "PC 2"), 10_000, true);
        let device = r.st.device().unwrap();
        let text = LinkState::peers_text(&device, r.st.peers.iter(), None);
        assert_eq!(text.len(), text.capacity(), "sized exactly");
        let (dev2, lines) = parse_peers(&text).unwrap();
        assert_eq!(dev2, device);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].0 == id && lines[0].1.bytes() == ltk.bytes() && lines[0].3 == "Ünïcode name");
    }

    #[test]
    fn a_new_pairing_of_the_same_computer_replaces_the_old() {
        let mut r = rig(7);
        let c = Computer::new(31, "Laptop");
        let (old, _) = pair(&mut r, &c, 0, true);
        r.st.take_forgotten();
        let c2 = Computer { k_c: [99; 32], n_c: [98; 32], ..Computer::new(31, "Laptop") };
        let (new, _) = pair(&mut r, &c2, 10_000, false);
        assert_ne!(old, new);
        assert_eq!(r.st.peers().iter().map(|p| p.id).collect::<Vec<_>>(), vec![new]);
        assert_eq!(r.st.take_forgotten(), vec![old]);
    }

    // ---- sessions ----

    /// A computer's session start: its message, and what it keeps to check the answer.
    fn start_msg(ltk: &Secret32, id: &PeerId, nc: [u8; 32], e_c: [u8; 32]) -> Vec<u8> {
        let k = start_key(ltk.bytes(), &id.0);
        let pubc = x25519_public(&e_c);
        format!("{{\"v\":2,\"random\":\"{}\",\"pub\":\"{}\",\"tag\":\"{}\"}}", hex(&nc), hex(&pubc), hex(&start_tag(k.bytes(), &nc, &pubc))).into_bytes()
    }

    /// Starts and confirms a session as the computer: its id and keys (c2k, k2c).
    fn session(r: &mut Rig, ltk: &Secret32, id: &PeerId, seed: u8, now: u32) -> ([u8; 16], Secret32, Secret32) {
        let (nc, e_c) = ([seed; 32], [seed.wrapping_add(100); 32]);
        let a = r.st.session_start(&start_msg(ltk, id, nc, e_c), now).expect("a start");
        let o = json_object(a.as_bytes()).unwrap();
        let (sid, ns, e_k, mac) = (o.hex::<16>("sid").unwrap(), o.hex::<32>("random").unwrap(), o.hex::<32>("pub").unwrap(), o.hex::<32>("mac").unwrap());
        let pubc = x25519_public(&e_c);
        let ths = sha256(&[&session_transcript(&id.0, &nc, &ns, &pubc, &e_k)]);
        let keys = session_keys(ltk.bytes(), &x25519(&e_c, &e_k).unwrap(), &ths);
        assert_eq!(keys.sid, sid);
        assert!(same(&keys.mac_k, &mac), "the Kindle's MAC checks");
        let c = format!("{{\"sid\":\"{}\",\"mac\":\"{}\"}}", hex(&sid), hex(&keys.mac_c));
        assert_eq!(r.st.session_confirm(c.as_bytes(), now + 5, 4242), Ok("{\"ok\":true}".into()));
        (sid, keys.c2k, keys.k2c)
    }

    fn request(c2k: &Secret32, n: u32, route: &str, head: &str) -> Vec<u8> {
        let mut s = LinkSealer::request(c2k, n, route);
        let mut out = Vec::new();
        s.last(&pad_head(head).unwrap(), &mut out);
        out
    }

    #[test]
    fn a_session_starts_confirms_and_seals() {
        let mut r = rig(8);
        let c = Computer::new(41, "Laptop");
        let (id, ltk) = pair(&mut r, &c, 0, true);
        let (sid, c2k, k2c) = session(&mut r, &ltk, &id, 1, 100_000);
        assert_eq!(r.st.peers()[0].last_seen_s, 4242);
        assert!(r.st.any_session() && r.st.peers()[0].in_session);
        let acc = r.st.open_request(&sid, 1, "/link/v2/library", &request(&c2k, 1, "/link/v2/library", "{}"), false, 4096, 100_100).expect("taken");
        assert_eq!(acc.peer, id);
        assert_eq!(acc.head, Some(JObj::default()));
        let mut sealer = acc.sealer;
        let mut wire = Vec::new();
        sealer.last(b"{\"ok\":true}", &mut wire);
        assert_eq!(open_body(LinkOpener::answer(&k2c, 1, "/link/v2/library"), &wire), Ok(b"{\"ok\":true}".to_vec()));
        // a repeat of counter 1, an old one past the window, counter 0
        assert_eq!(r.st.open_request(&sid, 1, "/link/v2/library", &request(&c2k, 1, "/link/v2/library", "{}"), false, 4096, 100_200).err(), Some(REPLAY));
        assert_eq!(r.st.open_request(&sid, 0, "/link/v2/library", &request(&c2k, 0, "/link/v2/library", "{}"), false, 4096, 100_200).err(), Some(REPLAY));
        // a record that does not open: 400 bad-record, and the counter stays free
        assert_eq!(r.st.open_request(&sid, 2, "/link/v2/library", &request(&k2c, 2, "/link/v2/library", "{}"), false, 4096, 100_300).err(), Some(BAD_RECORD));
        assert!(r.st.open_request(&sid, 2, "/link/v2/library", &request(&c2k, 2, "/link/v2/library", "{}"), false, 4096, 100_300).is_ok());
        // a head that is no flat object: taken, answered with a sealed error
        let acc = r.st.open_request(&sid, 3, "/link/v2/page", &request(&c2k, 3, "/link/v2/page", "[1]"), false, 4096, 100_400).expect("taken");
        assert_eq!(acc.head, None);
        // an unknown session
        assert_eq!(r.st.open_request(&[0; 16], 4, "/link/v2/library", &[], false, 4096, 100_400).err(), Some(NO_SESSION));
    }

    // Only an authenticated request may end a session for want of bytes (the session id travels in the clear), a head
    // that is not padded to 256, 512, 768 or 1024 bytes is no head, and what a sealer did not seal comes back.
    #[test]
    fn the_budget_is_checked_after_authentication() {
        let mut r = rig(15);
        let (id, ltk) = pair(&mut r, &Computer::new(63, "Laptop"), 0, true);
        let (sid, c2k, k2c) = session(&mut r, &ltk, &id, 1, 100_000);
        let tag = r.st.peer_session(&id).unwrap();
        r.st.sessions[0].k2c_left = 1000;
        let forged = request(&k2c, 1, "/link/v2/page", "{}");
        assert_eq!(r.st.open_request(&sid, 1, "/link/v2/page", &forged, false, 4096, 100_100).err(), Some(BAD_RECORD));
        assert!(r.st.session_alive(tag), "a forged request ends nothing");
        // what a render did not seal comes back
        r.st.session_refund(tag, 8192);
        let acc = r.st.open_request(&sid, 1, "/link/v2/page", &request(&c2k, 1, "/link/v2/page", "{}"), false, 4096, 100_200).expect("taken");
        assert_eq!(acc.head, Some(JObj::default()));
        // a head not padded: taken (authenticated), no head to use
        let mut s2 = LinkSealer::request(&c2k, 2, "/link/v2/page");
        let mut short = Vec::new();
        s2.last(b"{}", &mut short);
        let acc = r.st.open_request(&sid, 2, "/link/v2/page", &short, false, 64, 100_300).expect("taken");
        assert_eq!(acc.head, None);
        // an authenticated request past the bytes left ends the session
        r.st.sessions[0].k2c_left = 10;
        assert_eq!(r.st.open_request(&sid, 3, "/link/v2/page", &request(&c2k, 3, "/link/v2/page", "{}"), false, 4096, 100_400).err(), Some(NO_SESSION));
        assert!(!r.st.session_alive(tag));
    }

    #[test]
    fn starts_are_refused_in_their_order() {
        let mut r = rig(9);
        let c = Computer::new(43, "Laptop");
        let (id, ltk) = pair(&mut r, &c, 0, true);
        let stranger = Secret32::new([1; 32]);
        assert_eq!(r.st.session_start(&start_msg(&stranger, &id, [1; 32], [2; 32]), 1000), Err(UNKNOWN_PEER));
        assert_eq!(r.st.session_start(b"{\"v\":2,\"random\":\"00\"}", 1000), Err(BAD_REQUEST));
        let m = start_msg(&ltk, &id, [3; 32], [4; 32]);
        assert!(r.st.session_start(&m, 1000).is_ok());
        assert_eq!(r.st.session_start(&m, 1001), Err(REPLAY), "a start random seen");
        // eight a second past the tag, in all
        for i in 0..7u8 {
            assert!(r.st.session_start(&start_msg(&ltk, &id, [10 + i; 32], [4; 32]), 1002).is_ok());
        }
        assert_eq!(r.st.session_start(&start_msg(&ltk, &id, [30; 32], [4; 32]), 1003), Err(FULL));
        assert!(r.st.session_start(&start_msg(&ltk, &id, [31; 32], [4; 32]), 2001).is_ok());
        // a low-order ephemeral key, under a good tag
        let k = start_key(ltk.bytes(), &id.0);
        let low = format!("{{\"v\":2,\"random\":\"{}\",\"pub\":\"{}\",\"tag\":\"{}\"}}", hex(&[32u8; 32]), hex(&[0u8; 32]), hex(&start_tag(k.bytes(), &[32; 32], &[0; 32])));
        assert_eq!(r.st.session_start(low.as_bytes(), 3000), Err(KEY));
    }

    #[test]
    fn a_confirm_needs_its_half_open_session_and_its_peer() {
        let mut r = rig(10);
        let (id, ltk) = pair(&mut r, &Computer::new(45, "Laptop"), 0, true);
        let a = r.st.session_start(&start_msg(&ltk, &id, [1; 32], [2; 32]), 1000).unwrap();
        let sid = json_object(a.as_bytes()).unwrap().hex::<16>("sid").unwrap();
        let wrong = format!("{{\"sid\":\"{}\",\"mac\":\"{}\"}}", hex(&sid), hex(&[0u8; 32]));
        assert_eq!(r.st.session_confirm(wrong.as_bytes(), 1100, 0), Err(MAC));
        assert_eq!(r.st.session_confirm(wrong.as_bytes(), 1000 + HALF_OPEN_MS, 0), Err(NO_SESSION), "10 s on, it is gone");
        // forgotten between the start and the confirm
        let (sid2, ..) = {
            let a = r.st.session_start(&start_msg(&ltk, &id, [5; 32], [2; 32]), 20_000).unwrap();
            (json_object(a.as_bytes()).unwrap().hex::<16>("sid").unwrap(), ())
        };
        assert_eq!(r.st.forget(&id, 20_100), Some(true));
        let m = format!("{{\"sid\":\"{}\",\"mac\":\"{}\"}}", hex(&sid2), hex(&[0u8; 32]));
        assert_eq!(r.st.session_confirm(m.as_bytes(), 20_200, 0), Err(NO_SESSION), "Forget took its half-open session too");
    }

    #[test]
    fn sessions_end_as_section_seven_says() {
        let mut r = rig(11);
        let (id, ltk) = pair(&mut r, &Computer::new(47, "Laptop"), 0, true);
        let (sid, ..) = session(&mut r, &ltk, &id, 1, 1000);
        let tag = r.st.peer_session(&id).unwrap();
        // a newer live session of the same peer ends the older
        let (sid2, c2k2, _) = session(&mut r, &ltk, &id, 2, 2000);
        assert!(!r.st.session_alive(tag) && r.st.take_ended() == vec![tag]);
        assert_eq!(r.st.open_request(&sid, 1, "/link/v2/library", &[], false, 0, 2100).err(), Some(NO_SESSION));
        let tag2 = r.st.peer_session(&id).unwrap();
        // idle: not while something holds it
        r.st.sessions_tick(2005 + SESSION_IDLE_MS, &|t| t == tag2);
        assert!(r.st.session_alive(tag2));
        r.st.sessions_tick(2005 + SESSION_IDLE_MS, &|_| false);
        assert!(!r.st.session_alive(tag2));
        // four hours, however busy
        let (_, ..) = session(&mut r, &ltk, &id, 3, 10_000);
        let tag3 = r.st.peer_session(&id).unwrap();
        r.st.sessions_tick(10_005 + SESSION_MAX_MS, &|_| true);
        assert!(!r.st.session_alive(tag3));
        // Forget, and the row off
        let _ = (sid2, c2k2);
        session(&mut r, &ltk, &id, 4, 20_000);
        r.st.end_all_sessions();
        assert!(!r.st.any_session());
        session(&mut r, &ltk, &id, 5, 30_000);
        assert_eq!(r.st.forget(&id, 30_100), Some(true));
        assert!(!r.st.any_session() && r.st.peer_count() == 0);
        assert_eq!(r.st.session_start(&start_msg(&ltk, &id, [9; 32], [2; 32]), 30_200), Err(UNKNOWN_PEER));
    }

    #[test]
    fn the_counters_end_ends_the_session_after_its_answer() {
        let mut r = rig(12);
        let (id, ltk) = pair(&mut r, &Computer::new(49, "Laptop"), 0, true);
        let (sid, c2k, _) = session(&mut r, &ltk, &id, 1, 1000);
        let acc = r.st.open_request(&sid, u32::MAX, "/link/v2/library", &request(&c2k, u32::MAX, "/link/v2/library", "{}"), false, 64, 1100).expect("taken");
        assert!(r.st.session_spent(acc.tag));
        assert!(r.st.session_alive(acc.tag), "alive until its answer is out");
        // a reserve past what is left ends it
        let (sid, c2k, _) = session(&mut r, &ltk, &id, 2, 2000);
        let tag = r.st.peer_session(&id).unwrap();
        assert!(r.st.session_reserve(tag, SESSION_BYTES - 10));
        assert_eq!(r.st.open_request(&sid, 1, "/link/v2/library", &request(&c2k, 1, "/link/v2/library", "{}"), false, 64, 2100).err(), Some(NO_SESSION));
    }

    #[test]
    fn a_find_answers_its_own_peer_once() {
        let mut r = rig(13);
        let (id, ltk) = pair(&mut r, &Computer::new(51, "Laptop"), 0, true);
        let kf = find_key(ltk.bytes(), &id.0);
        let rr = [3u8; 16];
        let a = r.st.find(&rr, &find_tag(kf.bytes(), &rr), 8765).expect("a match");
        assert_eq!(a, here_tag(kf.bytes(), &rr, 8765));
        assert_eq!(r.st.find(&rr, &find_tag(kf.bytes(), &rr), 8765), None, "a random seen");
        assert_eq!(r.st.find(&[4; 16], &[0; 16], 8765), None);
    }

    #[test]
    fn numbers_never_show_in_debug() {
        assert_eq!(format!("{:?}", PairNumber(62832)), "PairNumber(..)");
        assert_eq!(PairNumber(62832).text(), "062 832");
        assert_eq!(format!("{:?}", PeerId([1; 16])), "PeerId(..)");
    }

    #[test]
    fn wipe_leaves_no_peer_or_session() {
        let mut r = rig(14);
        let (id, ltk) = pair(&mut r, &Computer::new(53, "Laptop"), 0, true);
        session(&mut r, &ltk, &id, 1, 1000);
        r.st.card_open(2000).unwrap();
        r.st.wipe();
        assert!(r.st.peer_count() == 0 && !r.st.any_session() && !r.st.card_is_open());
    }
}

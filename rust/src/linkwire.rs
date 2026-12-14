//! The link's protocol, grimoire-link/2 (docs/LINK-PROTOCOL.md): its primitives, names, plain messages,
//! derivations, sealed records, the counter window and the datagrams. Nothing here keeps state, logs, or reads a
//! clock: link.rs holds the peers, the pairing card and the sessions, and calls these.
//!
//! Every formula is the spec's, under its notation (sections 2 to 8). SHA-256, HMAC-SHA256, HKDF-SHA256, X25519
//! and AES-256-GCM are the crates' (section 12): no primitive is written here. docs/link-protocol/vectors.json
//! holds a value for each, and rust/tests/test_link_vectors.rs runs every one of them through this module.
//!
//! Secrets: a key this module makes is a `Secret32` or sits inside a struct that wipes it when dropped, and none of
//! them is `Clone`. The computer's side of each exchange (sealing requests, opening answers) is here too, for the
//! tests and the scripted runner's paired computer; the Kindle seals answers and opens requests only.

use aes_gcm::aead::AeadInOut;
use aes_gcm::{Aes256Gcm, KeyInit};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// The protocol's version: in the labels, the transcripts, the routes, the plain messages and the datagrams.
pub const VERSION: u8 = 2;

// Section 2.3: every label starts with "grimoire-link/2 " and appears in one place.
const L_COMMIT: &[u8] = b"grimoire-link/2 commit";
const L_PAIR: &[u8] = b"grimoire-link/2 pair";
const L_NUMBER: &[u8] = b"grimoire-link/2 number";
const L_PAIR_CONFIRM_KEY: &[u8] = b"grimoire-link/2 pair confirm key";
const L_LINK_KEY: &[u8] = b"grimoire-link/2 link key";
const L_PEER_ID: &[u8] = b"grimoire-link/2 peer id";
const L_COMPUTER_CONFIRMS: &[u8] = b"grimoire-link/2 computer confirms";
const L_KINDLE_CONFIRMS: &[u8] = b"grimoire-link/2 kindle confirms";
const L_START_KEY: &[u8] = b"grimoire-link/2 start key";
const L_START: &[u8] = b"grimoire-link/2 start";
const L_SESSION: &[u8] = b"grimoire-link/2 session";
const L_SESSION_ID: &[u8] = b"grimoire-link/2 session id";
const L_C2K: &[u8] = b"grimoire-link/2 computer to kindle";
const L_K2C: &[u8] = b"grimoire-link/2 kindle to computer";
const L_SESSION_CONFIRM_KEY: &[u8] = b"grimoire-link/2 session confirm key";
const L_KINDLE_SESSION: &[u8] = b"grimoire-link/2 kindle session";
const L_COMPUTER_SESSION: &[u8] = b"grimoire-link/2 computer session";
const L_RECORD: &[u8] = b"grimoire-link/2 record";
const L_FIND_KEY: &[u8] = b"grimoire-link/2 find key";
const L_FIND: &[u8] = b"grimoire-link/2 find";
const L_HERE: &[u8] = b"grimoire-link/2 here";

/// The direction byte of a request's nonces (computer to Kindle) and of an answer's (Kindle to computer).
pub const DIR_REQUEST: u8 = 1;
pub const DIR_ANSWER: u8 = 2;
/// A record's plaintext at most, and the tag every record carries.
pub const RECORD_MAX: usize = 65536;
pub const TAG_LEN: usize = 16;
/// A request's head (record 0's plaintext) at most, padded to a multiple of HEAD_PAD; an answer's head at most.
pub const REQUEST_HEAD_MAX: usize = 1024;
pub const ANSWER_HEAD_MAX: usize = 8192;
pub const HEAD_PAD: usize = 256;

// ---- memory ----

/// Zeroes bytes in a way the compiler keeps (a plain store to memory about to be freed may be left out).
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        // SAFETY: b is a valid, aligned &mut u8 of the slice held mutably.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// A 32-byte key: never cloned, zeroed when it goes, and kept on the heap so that moving its holder (a peer
/// entry, a session, a sealer) never leaves a copy of it behind. Its Debug shows nothing of it.
pub struct Secret32(Box<[u8; 32]>);

impl Secret32 {
    /// The key from bytes (the caller wipes its own copy when it has one to wipe).
    pub fn new(bytes: [u8; 32]) -> Secret32 {
        Secret32(Box::new(bytes))
    }
    /// A key of 32 random bytes from the system, written in place; None when it gave none.
    pub fn random() -> Option<Secret32> {
        let mut k = Secret32(Box::new([0u8; 32]));
        crate::util::random_fill(&mut k.0[..]).then_some(k)
    }
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
    /// The key's bytes to write in place (a random drawn into it, say).
    pub fn bytes_mut(&mut self) -> &mut [u8; 32] {
        &mut self.0
    }
    /// The key, zeroed now (it stays a value, all zeros).
    pub fn wipe(&mut self) {
        wipe(&mut self.0[..]);
    }
    /// A second key with this one's bytes, copied heap to heap: no copy of it on the stack (section 6.5).
    pub fn copy_of(other: &Secret32) -> Secret32 {
        let mut k = Secret32(Box::new([0u8; 32]));
        k.0.copy_from_slice(&other.0[..]);
        k
    }
    /// The key from exactly 64 lowercase hex digits, decoded straight into its own buffer (unhex's rules); None for
    /// any other text.
    pub fn from_hex(text: &str) -> Option<Secret32> {
        let t = text.as_bytes();
        if t.len() != 64 {
            return None;
        }
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        let mut k = Secret32(Box::new([0u8; 32]));
        for i in 0..32 {
            k.0[i] = (digit(t[2 * i])? << 4) | digit(t[2 * i + 1])?;
        }
        Some(k)
    }
}

impl Drop for Secret32 {
    fn drop(&mut self) {
        wipe(&mut self.0[..]);
    }
}

impl std::fmt::Debug for Secret32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret32(..)")
    }
}

/// `N` random bytes from the system (util::random_fill), None when it gave none.
pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0u8; N];
    crate::util::random_fill(&mut b).then_some(b)
}

// ---- hex ----

/// Lowercase hex, two digits a byte.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

/// Lowercase hex appended to `out`, two digits a byte, with no buffer of its own: for a key's digits, which must
/// land only where the caller wipes them (the peers file's text).
pub fn push_hex(out: &mut Vec<u8>, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize]);
        out.push(DIGITS[(b & 15) as usize]);
    }
}

/// Exactly `N` bytes as 2N lowercase hex digits (section 2.1): any other length or character is refused.
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let t = text.as_bytes();
    if t.len() != 2 * N {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = (digit(t[2 * i])? << 4) | digit(t[2 * i + 1])?;
    }
    Some(out)
}

// ---- primitives (section 2.2) ----

/// H(x): SHA-256 of the parts joined.
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// HMAC(k, x): HMAC-SHA256 of the parts joined.
pub fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

/// HKDF(ikm, salt, info, len(out)): HKDF-SHA256, Extract with `salt`, then Expand with `info`.
pub fn hkdf(ikm: &[u8], salt: &[u8], info: &[u8], out: &mut [u8]) {
    Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, out).expect("at most 255 blocks");
}

fn hkdf32(ikm: &[u8], salt: &[u8], info: &[u8]) -> Secret32 {
    let mut k = Secret32(Box::new([0u8; 32]));
    hkdf(ikm, salt, info, &mut k.0[..]);
    k
}

fn hkdf16(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 16] {
    let mut k = [0u8; 16];
    hkdf(ikm, salt, info, &mut k);
    k
}

/// pub(k) = X25519(k, 9).
pub fn x25519_public(secret: &[u8; 32]) -> [u8; 32] {
    x25519_dalek::x25519(*secret, x25519_dalek::X25519_BASEPOINT_BYTES)
}

/// X25519(k, u), refusing the all-zero result (a low-order public key). A public key that is not reduced is taken
/// as its bytes are.
pub fn x25519(secret: &[u8; 32], public: &[u8; 32]) -> Option<Secret32> {
    let shared = Secret32::new(x25519_dalek::x25519(*secret, *public));
    if bool::from(shared.0.ct_eq(&[0u8; 32])) {
        return None;
    }
    Some(shared)
}

/// Equality that takes the same time wherever the inputs differ (the lengths are public).
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// lp(x) = u16be(len(x)) || x.
fn lp(out: &mut Vec<u8>, x: &[u8]) {
    debug_assert!(x.len() <= 0xffff);
    out.extend_from_slice(&(x.len() as u16).to_be_bytes());
    out.extend_from_slice(x);
}

// ---- names (section 3) ----

/// Scalars a name never holds: controls, line and paragraph separators, and the fixed list of format characters
/// (U+200C and U+200D are not among them).
const NAME_REFUSED: &[(u32, u32)] = &[
    (0x0000, 0x001f),
    (0x007f, 0x009f),
    (0x00ad, 0x00ad),
    (0x0600, 0x0605),
    (0x061c, 0x061c),
    (0x06dd, 0x06dd),
    (0x070f, 0x070f),
    (0x0890, 0x0891),
    (0x08e2, 0x08e2),
    (0x180e, 0x180e),
    (0x200b, 0x200b),
    (0x200e, 0x200f),
    (0x2028, 0x202e),
    (0x2060, 0x2064),
    (0x2066, 0x206f),
    (0xfeff, 0xfeff),
    (0xfff9, 0xfffb),
    (0x110bd, 0x110bd),
    (0x110cd, 0x110cd),
    (0x13430, 0x1343f),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0xe0001, 0xe0001),
    (0xe0020, 0xe007f),
];
/// Scalars a name may hold, but never as its first or last: white space and the two joiners.
const NAME_EDGE: &[(u32, u32)] = &[
    (0x0020, 0x0020),
    (0x00a0, 0x00a0),
    (0x1680, 0x1680),
    (0x2000, 0x200a),
    (0x200c, 0x200d),
    (0x202f, 0x202f),
    (0x205f, 0x205f),
    (0x3000, 0x3000),
];
pub const NAME_SCALARS_MAX: usize = 64;
pub const NAME_BYTES_MAX: usize = 128;

fn within(c: char, ranges: &[(u32, u32)]) -> bool {
    let u = c as u32;
    ranges.iter().any(|&(a, b)| (a..=b).contains(&u))
}

/// Whether bytes are a name the wire takes (section 3): valid UTF-8, 1 to 64 scalars and at most 128 bytes, none
/// refused, no white space or joiner first or last. A receiver refuses any other and never repairs one.
pub fn name_ok(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > NAME_BYTES_MAX {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else { return false };
    let n = text.chars().count();
    if n == 0 || n > NAME_SCALARS_MAX || text.chars().any(|c| within(c, NAME_REFUSED)) {
        return false;
    }
    let (first, last) = (text.chars().next().unwrap_or(' '), text.chars().next_back().unwrap_or(' '));
    !within(first, NAME_EDGE) && !within(last, NAME_EDGE)
}

/// The Kindle's own name made to pass `name_ok`, as the sender cleans its name before it sends it: refused scalars
/// left out, edge white space and joiners trimmed, cut to 64 scalars and 128 bytes. `fallback` when nothing is left.
pub fn clean_name(name: &str, fallback: &str) -> String {
    let kept: String = name.chars().filter(|&c| !within(c, NAME_REFUSED)).collect();
    let trim = |s: &str| s.trim_matches(|c: char| within(c, NAME_EDGE)).to_string();
    let mut out = String::new();
    for c in trim(&kept).chars() {
        if out.chars().count() >= NAME_SCALARS_MAX || out.len() + c.len_utf8() > NAME_BYTES_MAX {
            break;
        }
        out.push(c);
    }
    let out = trim(&out);
    if name_ok(out.as_bytes()) {
        out
    } else {
        fallback.to_string()
    }
}

// ---- plain JSON (section 2.1) ----

/// A value of a plain message: the link's messages are flat objects of strings, integers and booleans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JVal {
    Str(String),
    Int(u64),
    Bool(bool),
}

/// A flat JSON object as the Kindle reads one: each member once, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JObj(pub Vec<(String, JVal)>);

impl JObj {
    pub fn get(&self, key: &str) -> Option<&JVal> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(JVal::Str(s)) => Some(s),
            _ => None,
        }
    }
    /// An integer member within `max` (the bound of section 2.1).
    pub fn int(&self, key: &str, max: u64) -> Option<u64> {
        match self.get(key) {
            Some(JVal::Int(n)) if *n <= max => Some(*n),
            _ => None,
        }
    }
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(JVal::Bool(b)) => Some(*b),
            _ => None,
        }
    }
    /// A member of exactly `N` bytes in lowercase hex.
    pub fn hex<const N: usize>(&self, key: &str) -> Option<[u8; N]> {
        unhex(self.str(key)?)
    }
    /// Whether every member is one of `keys` (a member the message does not take makes it malformed where the
    /// caller asks for that).
    pub fn only(&self, keys: &[&str]) -> bool {
        self.0.iter().all(|(k, _)| keys.contains(&k.as_str()))
    }
}

struct JReader<'a> {
    b: &'a [u8],
    at: usize,
}

impl JReader<'_> {
    fn ws(&mut self) {
        while self.at < self.b.len() && matches!(self.b[self.at], b' ' | b'\t' | b'\r' | b'\n') {
            self.at += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }
    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.peek()? == c).then(|| self.at += 1)
    }
    fn hex4(&mut self) -> Option<u32> {
        let d = self.b.get(self.at..self.at + 4)?;
        if !d.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        self.at += 4;
        u32::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok()
    }
    /// A string from its opening quote: raw control bytes, bad escapes and lone surrogates refuse it.
    fn string(&mut self) -> Option<String> {
        if self.peek()? != b'"' {
            return None;
        }
        self.at += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                0..=0x1f => return None,
                b'\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let u = self.hex4()?;
                            if (0xd800..0xdc00).contains(&u) {
                                if self.b.get(self.at..self.at + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.at += 2;
                                let lo = self.hex4()?;
                                if !(0xdc00..0xe000).contains(&lo) {
                                    return None;
                                }
                                char::from_u32(0x10000 + ((u - 0xd800) << 10) + (lo - 0xdc00))?
                            } else {
                                // (a low surrogate alone is no scalar: from_u32 refuses it)
                                char::from_u32(u)?
                            }
                        }
                        _ => return None,
                    };
                    let mut tmp = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                }
                _ => out.push(c),
            }
        }
    }
    /// A plain non-negative integer token: digits only, no leading zero, no fraction, exponent or sign.
    fn int(&mut self) -> Option<u64> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        let d = &self.b[start..self.at];
        if d.is_empty() || (d.len() > 1 && d[0] == b'0') || matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            return None;
        }
        std::str::from_utf8(d).ok()?.parse().ok()
    }
    fn word(&mut self, w: &[u8]) -> bool {
        if self.b.get(self.at..self.at + w.len()) == Some(w) {
            self.at += w.len();
            true
        } else {
            false
        }
    }
}

/// A plain message (or a sealed head) read as the Kindle reads one (section 2.1): one flat object of strings,
/// integers and booleans, each member once, then nothing but white space. None for anything else.
pub fn json_object(text: &[u8]) -> Option<JObj> {
    let mut r = JReader { b: text, at: 0 };
    r.eat(b'{')?;
    let mut obj = JObj::default();
    r.ws();
    if r.peek()? == b'}' {
        r.at += 1;
    } else {
        loop {
            r.ws();
            let key = r.string()?;
            r.eat(b':')?;
            r.ws();
            let val = match r.peek()? {
                b'"' => JVal::Str(r.string()?),
                b't' if r.word(b"true") => JVal::Bool(true),
                b'f' if r.word(b"false") => JVal::Bool(false),
                b'0'..=b'9' => JVal::Int(r.int()?),
                _ => return None,
            };
            if obj.has(&key) {
                return None;
            }
            obj.0.push((key, val));
            r.ws();
            match r.peek()? {
                b',' => r.at += 1,
                b'}' => {
                    r.at += 1;
                    break;
                }
                _ => return None,
            }
        }
    }
    r.ws();
    (r.at == text.len()).then_some(obj)
}

/// A JSON string literal (quotes included) decoded as the Kindle's reader decodes one; None when it refuses it.
pub fn json_string_literal(lit: &str) -> Option<String> {
    let mut r = JReader { b: lit.as_bytes(), at: 0 };
    let s = r.string()?;
    (r.at == lit.len()).then_some(s)
}

/// `s` as a JSON string, quotes included: `"` and `\` escaped, and every control character as \u00XX.
pub fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// ---- pairing (section 5) ----

/// commit = H("grimoire-link/2 commit" || pk_C || N_C).
pub fn commit(pk_c: &[u8; 32], n_c: &[u8; 32]) -> [u8; 32] {
    sha256(&[L_COMMIT, pk_c, n_c])
}

/// What the pairing transcript holds (section 5.3).
pub struct PairInputs<'a> {
    pub id_k: &'a [u8; 16],
    pub name_k: &'a [u8],
    pub id_c: &'a [u8; 16],
    pub name_c: &'a [u8],
    pub pk_k: &'a [u8; 32],
    pub pk_c: &'a [u8; 32],
    pub n_k: &'a [u8; 32],
    pub n_c: &'a [u8; 32],
}

/// T = lp(label) || lp(u8(2)) || lp(id_K) || lp(name_K) || lp(id_C) || lp(name_C) || lp(pk_K) || lp(pk_C)
/// || lp(N_K) || lp(N_C).
pub fn pair_transcript(i: &PairInputs) -> Vec<u8> {
    let mut t = Vec::new();
    for f in [L_PAIR, &[VERSION][..], i.id_k, i.name_k, i.id_c, i.name_c, i.pk_k, i.pk_c, i.n_k, i.n_c] {
        lp(&mut t, f);
    }
    t
}

/// number = u64be(H("grimoire-link/2 number" || th)[0..8]) mod 1000000.
pub fn pair_number(th: &[u8; 32]) -> u32 {
    let h = sha256(&[L_NUMBER, th]);
    let mut first = [0u8; 8];
    first.copy_from_slice(&h[..8]);
    (u64::from_be_bytes(first) % 1_000_000) as u32
}

/// What a pairing derives from its shared secret and transcript hash.
pub struct PairKeys {
    pub confirm_key: Secret32,
    pub link_key: Secret32,
    pub peer_id: [u8; 16],
    pub mac_c: [u8; 32],
    pub mac_k: [u8; 32],
}

pub fn pair_keys(dh: &Secret32, th: &[u8; 32]) -> PairKeys {
    let confirm_key = hkdf32(dh.bytes(), th, L_PAIR_CONFIRM_KEY);
    let link_key = hkdf32(dh.bytes(), th, L_LINK_KEY);
    let peer_id = hkdf16(dh.bytes(), th, L_PEER_ID);
    let mac_c = hmac(confirm_key.bytes(), &[L_COMPUTER_CONFIRMS, th]);
    let mac_k = hmac(confirm_key.bytes(), &[L_KINDLE_CONFIRMS, th]);
    PairKeys { confirm_key, link_key, peer_id, mac_c, mac_k }
}

// ---- sessions (section 7) ----

/// K_start = HKDF(LTK, peer_id, "grimoire-link/2 start key", 32).
pub fn start_key(link_key: &[u8; 32], peer_id: &[u8; 16]) -> Secret32 {
    hkdf32(link_key, peer_id, L_START_KEY)
}

/// tag = HMAC(K_start, "grimoire-link/2 start" || nc || E_C)[0..16].
pub fn start_tag(k_start: &[u8; 32], nc: &[u8; 32], e_c: &[u8; 32]) -> [u8; 16] {
    let m = hmac(k_start, &[L_START, nc, e_c]);
    let mut t = [0u8; 16];
    t.copy_from_slice(&m[..16]);
    t
}

/// Ts = lp(label) || lp(u8(2)) || lp(peer_id) || lp(nc) || lp(ns) || lp(E_C) || lp(E_K).
pub fn session_transcript(peer_id: &[u8; 16], nc: &[u8; 32], ns: &[u8; 32], e_c: &[u8; 32], e_k: &[u8; 32]) -> Vec<u8> {
    let mut t = Vec::new();
    for f in [L_SESSION, &[VERSION][..], peer_id, nc, ns, e_c, e_k] {
        lp(&mut t, f);
    }
    t
}

/// IKM_s = LTK || DH_e (for the vectors; session_keys builds and wipes its own).
pub fn session_ikm(link_key: &[u8; 32], dh_e: &Secret32) -> [u8; 64] {
    let mut ikm = [0u8; 64];
    ikm[..32].copy_from_slice(link_key);
    ikm[32..].copy_from_slice(dh_e.bytes());
    ikm
}

/// What a session start derives.
pub struct SessionKeys {
    pub sid: [u8; 16],
    pub c2k: Secret32,
    pub k2c: Secret32,
    pub confirm_key: Secret32,
    pub mac_k: [u8; 32],
    pub mac_c: [u8; 32],
}

pub fn session_keys(link_key: &[u8; 32], dh_e: &Secret32, ths: &[u8; 32]) -> SessionKeys {
    let mut ikm = session_ikm(link_key, dh_e);
    let sid = hkdf16(&ikm, ths, L_SESSION_ID);
    let c2k = hkdf32(&ikm, ths, L_C2K);
    let k2c = hkdf32(&ikm, ths, L_K2C);
    let confirm_key = hkdf32(&ikm, ths, L_SESSION_CONFIRM_KEY);
    wipe(&mut ikm);
    let mac_k = hmac(confirm_key.bytes(), &[L_KINDLE_SESSION, ths]);
    let mac_c = hmac(confirm_key.bytes(), &[L_COMPUTER_SESSION, ths]);
    SessionKeys { sid, c2k, k2c, confirm_key, mac_k, mac_c }
}

// ---- the counter window (section 8.2) ----

/// The highest counter accepted and a bitmap of the 64 below it. `check` reads only; `mark` runs once the request's
/// first record authenticated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    hi: u32,
    bits: u64,
}

impl Window {
    pub fn check(&self, n: u32) -> bool {
        if n == 0 {
            return false;
        }
        if n > self.hi {
            return true;
        }
        let d = self.hi - n;
        d < 64 && (self.bits >> d) & 1 == 0
    }
    pub fn mark(&mut self, n: u32) {
        if n > self.hi {
            let shift = n - self.hi;
            self.bits = if shift >= 64 { 0 } else { self.bits << shift };
            self.bits |= 1;
            self.hi = n;
        } else {
            self.bits |= 1u64 << (self.hi - n);
        }
    }
    /// The highest counter accepted (0 before any).
    pub fn hi(&self) -> u32 {
        self.hi
    }
}

// ---- records (sections 8.3 and 8.4) ----

/// nonce = u8(dir) || u8(last) || 0x00 0x00 || u32be(n) || u32be(i).
pub fn nonce(dir: u8, last: bool, n: u32, i: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0] = dir;
    out[1] = last as u8;
    out[4..8].copy_from_slice(&n.to_be_bytes());
    out[8..12].copy_from_slice(&i.to_be_bytes());
    out
}

/// aad = lp("grimoire-link/2 record") || lp(route).
pub fn aad(route: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + L_RECORD.len() + route.len());
    lp(&mut out, L_RECORD);
    lp(&mut out, route);
    out
}

/// A request body's exact wire length: a head padded to `head` bytes, then `size` bytes of data in records of 65536
/// but the last (section 8.3).
pub fn request_wire_len(head: usize, size: u64) -> u64 {
    let records = size.div_ceil(RECORD_MAX as u64);
    (4 + TAG_LEN as u64 + head as u64) + (4 + TAG_LEN as u64) * records + size
}

/// A request head padded with spaces to the next multiple of 256 bytes (section 8.3); None past 1024.
pub fn pad_head(json: &str) -> Option<Vec<u8>> {
    let len = json.len().max(1).div_ceil(HEAD_PAD) * HEAD_PAD;
    if len > REQUEST_HEAD_MAX {
        return None;
    }
    let mut out = json.as_bytes().to_vec();
    out.resize(len, b' ');
    Some(out)
}

/// Seals one body, record by record: the key of its direction, the request's counter and route, the next record
/// index. Neither Clone nor Copy, so one sealer is one body; its cipher (and key schedule) is wiped when it goes.
/// It refuses to seal after its last record, at index 2^32 - 1, and past the bytes it was given (`budget`, the share
/// of its session's 2^36 it took): in debug builds that is a panic, in release it writes nothing more and is
/// `broken`, and its connection is to be closed.
pub struct LinkSealer {
    cipher: Box<Aes256Gcm>,
    dir: u8,
    n: u32,
    aad: Vec<u8>,
    next: u32,
    done: bool,
    broken: bool,
    budget: u64,
    sealed: u64,
}

impl LinkSealer {
    /// The Kindle's sealer for the answer to request `n` on `route`.
    pub fn answer(k2c: &Secret32, n: u32, route: &str, budget: u64) -> LinkSealer {
        LinkSealer::new(k2c, DIR_ANSWER, n, route, budget)
    }
    /// The computer's sealer for request `n` (the tests' and the scripted runner's computer).
    pub fn request(c2k: &Secret32, n: u32, route: &str) -> LinkSealer {
        LinkSealer::new(c2k, DIR_REQUEST, n, route, u64::MAX)
    }
    fn new(key: &Secret32, dir: u8, n: u32, route: &str, budget: u64) -> LinkSealer {
        LinkSealer {
            cipher: Box::new(Aes256Gcm::new_from_slice(key.bytes()).expect("a 32-byte key")),
            dir,
            n,
            aad: aad(route.as_bytes()),
            next: 0,
            done: false,
            broken: false,
            budget,
            sealed: 0,
        }
    }
    fn refuse(&mut self, why: &str) {
        debug_assert!(false, "a sealer refused: {why}");
        let _ = why;
        self.broken = true;
    }
    fn seal(&mut self, data: &[u8], last: bool, out: &mut Vec<u8>) {
        if self.broken {
            return;
        }
        if self.done {
            return self.refuse("after the last record");
        }
        if self.next == u32::MAX {
            return self.refuse("at index 2^32 - 1");
        }
        if data.len() > RECORD_MAX || (data.is_empty() && (!last || self.next == 0 || self.dir == DIR_REQUEST)) {
            return self.refuse("a record of that length");
        }
        if data.len() as u64 > self.budget.saturating_sub(self.sealed) {
            return self.refuse("past its session's bytes");
        }
        let nonce = nonce(self.dir, last, self.n, self.next);
        let at = out.len();
        out.extend_from_slice(&((data.len() + TAG_LEN) as u32).to_be_bytes());
        out.extend_from_slice(data);
        let tag = self.cipher.encrypt_inout_detached(&nonce.into(), &self.aad, (&mut out[at + 4..]).into()).expect("within GCM's limits");
        out.extend_from_slice(&tag);
        self.sealed += data.len() as u64;
        self.next += 1;
        self.done = last;
    }
    /// One record of 1..=65536 bytes, not last.
    pub fn record(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.seal(data, false, out);
    }
    /// `data` of any length, cut into records of at most 65536 bytes, none last.
    pub fn records(&mut self, data: &[u8], out: &mut Vec<u8>) {
        for chunk in data.chunks(RECORD_MAX) {
            self.seal(chunk, false, out);
        }
    }
    /// The last record (empty allowed for an answer's data, never as record 0). After it the sealer seals nothing.
    pub fn last(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.seal(data, true, out);
    }
    /// The request's counter (its answer is sealed under it).
    pub fn counter(&self) -> u32 {
        self.n
    }
    /// The plaintext bytes it sealed.
    pub fn sealed(&self) -> u64 {
        self.sealed
    }
    /// Takes `more` bytes of budget, already taken from its session (the listing's share, known only once the
    /// request authenticated).
    pub fn add_budget(&mut self, more: u64) {
        self.budget = self.budget.saturating_add(more);
    }
    /// Whether it refused to seal: what it wrote is to be dropped and its connection closed.
    pub fn broken(&self) -> bool {
        self.broken
    }
    /// Whether its last record is sealed.
    pub fn finished(&self) -> bool {
        self.done
    }
}

/// Why a body did not open (section 8.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    Truncated,
    Length,
    Tag,
    Trailing,
}

impl OpenError {
    pub fn name(self) -> &'static str {
        match self {
            OpenError::Truncated => "truncated",
            OpenError::Length => "length",
            OpenError::Tag => "tag",
            OpenError::Trailing => "trailing",
        }
    }
}

/// Where an opener is after a feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// more records are expected
    More,
    /// the last record came; the body is whole
    Done,
}

/// Opens a sealed body as its bytes come, record by record, with the rules of section 8.4 for its kind; a record's
/// plaintext is handed on only once it authenticated. It keeps at most the bytes of the record it waits for.
pub struct LinkOpener {
    cipher: Box<Aes256Gcm>,
    dir: u8,
    n: u32,
    aad: Vec<u8>,
    request: bool,
    next: u32,
    done: bool,
    failed: Option<OpenError>,
    buf: Vec<u8>,
    opened: u64,
}

impl LinkOpener {
    /// The Kindle's opener for request `n` on `route`.
    pub fn request(c2k: &Secret32, n: u32, route: &str) -> LinkOpener {
        LinkOpener::new(c2k, DIR_REQUEST, n, route, true)
    }
    /// The computer's opener for the answer to request `n` (the tests' and the scripted runner's computer).
    pub fn answer(k2c: &Secret32, n: u32, route: &str) -> LinkOpener {
        LinkOpener::new(k2c, DIR_ANSWER, n, route, false)
    }
    /// An opener whose nonces take direction byte `dir`, with the rules of a request's body or an answer's (the
    /// vectors' bodies opened under the wrong direction byte; the link itself uses `request` and `answer`).
    pub fn with_direction(key: &Secret32, dir: u8, n: u32, route: &str, request: bool) -> LinkOpener {
        LinkOpener::new(key, dir, n, route, request)
    }
    fn new(key: &Secret32, dir: u8, n: u32, route: &str, request: bool) -> LinkOpener {
        LinkOpener {
            cipher: Box::new(Aes256Gcm::new_from_slice(key.bytes()).expect("a 32-byte key")),
            dir,
            n,
            aad: aad(route.as_bytes()),
            request,
            next: 0,
            done: false,
            failed: None,
            buf: Vec::new(),
            opened: 0,
        }
    }

    fn fail(&mut self, e: OpenError) -> Result<Opened, OpenError> {
        self.failed = Some(e);
        wipe(&mut self.buf);
        self.buf.clear();
        Err(e)
    }

    /// Feeds bytes from the connection; appends the plaintext of every record that authenticated to `plain`,
    /// opening at most `max_records` records in this call (the rest stay buffered for the next call).
    pub fn feed(&mut self, wire: &[u8], plain: &mut Vec<u8>, max_records: usize) -> Result<Opened, OpenError> {
        if let Some(e) = self.failed {
            return Err(e);
        }
        if self.done {
            if !wire.is_empty() {
                return self.fail(OpenError::Trailing);
            }
            return Ok(Opened::Done);
        }
        self.buf.extend_from_slice(wire);
        let head_max = if self.request { REQUEST_HEAD_MAX } else { ANSWER_HEAD_MAX };
        let mut opened = 0;
        while opened < max_records {
            if self.buf.len() < 4 {
                return Ok(Opened::More);
            }
            let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if !(TAG_LEN..=RECORD_MAX + TAG_LEN).contains(&len) {
                return self.fail(OpenError::Length);
            }
            if self.next == 0 && len > head_max + TAG_LEN {
                return self.fail(OpenError::Length);
            }
            if len == TAG_LEN && (self.request || self.next == 0) {
                return self.fail(OpenError::Length);
            }
            if self.buf.len() - 4 < len {
                return Ok(Opened::More);
            }
            let (ct_len, i) = (len - TAG_LEN, self.next);
            let tag = aes_gcm::Tag::try_from(&self.buf[4 + ct_len..4 + len]).expect("16 bytes");
            // (the tag is checked before any byte is decrypted, so a failed try leaves the record as it came)
            let not_last = self.cipher.decrypt_inout_detached(&nonce(self.dir, false, self.n, i).into(), &self.aad, (&mut self.buf[4..4 + ct_len]).into(), &tag).is_ok();
            let last = !not_last && self.cipher.decrypt_inout_detached(&nonce(self.dir, true, self.n, i).into(), &self.aad, (&mut self.buf[4..4 + ct_len]).into(), &tag).is_ok();
            if !not_last && !last {
                return self.fail(OpenError::Tag);
            }
            if not_last {
                if len == TAG_LEN || (self.request && i >= 1 && len != RECORD_MAX + TAG_LEN) || i + 1 == u32::MAX {
                    return self.fail(OpenError::Length);
                }
            }
            plain.extend_from_slice(&self.buf[4..4 + ct_len]);
            wipe(&mut self.buf[4..4 + ct_len]);
            self.buf.drain(..4 + len);
            self.opened += ct_len as u64;
            self.next += 1;
            opened += 1;
            if last {
                self.done = true;
                if !self.buf.is_empty() {
                    return self.fail(OpenError::Trailing);
                }
                return Ok(Opened::Done);
            }
        }
        Ok(if self.done { Opened::Done } else { Opened::More })
    }

    /// The connection's Content-Length is used up: Err(Truncated) unless the last record came.
    pub fn end(&self) -> Result<(), OpenError> {
        match self.failed {
            Some(e) => Err(e),
            None if self.done => Ok(()),
            None => Err(OpenError::Truncated),
        }
    }

    /// Bytes still to come before the next record can be opened (0 when one is whole in the buffer, or the body is).
    pub fn wants(&self) -> usize {
        if self.done || self.failed.is_some() {
            return 0;
        }
        if self.buf.len() < 4 {
            return 4 - self.buf.len();
        }
        let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        (4 + len.min(RECORD_MAX + TAG_LEN)).saturating_sub(self.buf.len())
    }
    /// Bytes held that no record has taken yet.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }
    /// The plaintext bytes it opened.
    pub fn opened(&self) -> u64 {
        self.opened
    }
    /// Records opened so far.
    pub fn records(&self) -> u32 {
        self.next
    }
}

impl Drop for LinkOpener {
    fn drop(&mut self) {
        wipe(&mut self.buf);
    }
}

/// A whole body opened at once (the computer's answers, the tests): the plaintext of each record.
pub fn open_body(mut opener: LinkOpener, body: &[u8]) -> Result<Vec<u8>, OpenError> {
    let mut plain = Vec::new();
    match opener.feed(body, &mut plain, usize::MAX)? {
        Opened::Done => Ok(plain),
        Opened::More => Err(OpenError::Truncated),
    }
}

// ---- datagrams (section 4) ----

pub const DISCOVERY_PORT: u16 = 47823;
/// A card probe is exactly this long: its prefix, then spaces.
pub const CARD_PROBE_LEN: usize = 256;
const CARD_PROBE_PREFIX: &[u8] = b"GRIMOIRE-LINK-PROBE/2";
const CARD_PREFIX: &str = "GRIMOIRE-LINK-CARD/2 ";
const FIND_PREFIX: &str = "GRIMOIRE-LINK-FIND/2 ";
const HERE_PREFIX: &str = "GRIMOIRE-LINK-HERE/2 ";
/// A datagram longer than this is dropped unread.
pub const DATAGRAM_MAX: usize = 512;

/// The card probe: its prefix and 235 spaces.
pub fn card_probe() -> Vec<u8> {
    let mut out = CARD_PROBE_PREFIX.to_vec();
    out.resize(CARD_PROBE_LEN, b' ');
    out
}

pub fn is_card_probe(d: &[u8]) -> bool {
    d.len() == CARD_PROBE_LEN && d.starts_with(CARD_PROBE_PREFIX) && d[CARD_PROBE_PREFIX.len()..].iter().all(|&b| b == b' ')
}

/// The card's announcement (section 4.1): `name` is a valid name, so only `"` and `\` need escaping.
pub fn announcement(name: &str, port: u16) -> Vec<u8> {
    let mut s = String::from(CARD_PREFIX);
    s.push_str("{\"v\":2,\"name\":");
    json_str(&mut s, name);
    s.push_str(&format!(",\"port\":{port}}}"));
    s.into_bytes()
}

/// K_find = HKDF(LTK, peer_id, "grimoire-link/2 find key", 32).
pub fn find_key(link_key: &[u8; 32], peer_id: &[u8; 16]) -> Secret32 {
    hkdf32(link_key, peer_id, L_FIND_KEY)
}

/// t = HMAC(K_find, "grimoire-link/2 find" || r)[0..16].
pub fn find_tag(k_find: &[u8; 32], r: &[u8; 16]) -> [u8; 16] {
    let m = hmac(k_find, &[L_FIND, r]);
    let mut t = [0u8; 16];
    t.copy_from_slice(&m[..16]);
    t
}

/// a = HMAC(K_find, "grimoire-link/2 here" || r || u16be(port))[0..16].
pub fn here_tag(k_find: &[u8; 32], r: &[u8; 16], port: u16) -> [u8; 16] {
    let m = hmac(k_find, &[L_HERE, r, &port.to_be_bytes()]);
    let mut t = [0u8; 16];
    t.copy_from_slice(&m[..16]);
    t
}

/// The find probe a computer sends (the tests' and the scripted runner's computer).
pub fn find_datagram(r: &[u8; 16], tag: &[u8; 16]) -> Vec<u8> {
    format!("{FIND_PREFIX}{} {}", hex(r), hex(tag)).into_bytes()
}

/// A find probe read: `r` and `t`, each exactly 32 hex digits; None for any other text.
pub fn find_parse(d: &[u8]) -> Option<([u8; 16], [u8; 16])> {
    let text = std::str::from_utf8(d.strip_prefix(FIND_PREFIX.as_bytes())?).ok()?;
    let (r, t) = text.split_once(' ')?;
    Some((unhex(r)?, unhex(t)?))
}

/// The Kindle's answer to a find probe.
pub fn here_datagram(port: u16, tag: &[u8; 16]) -> Vec<u8> {
    format!("{HERE_PREFIX}{port} {}", hex(tag)).into_bytes()
}

/// A HERE read (the computer's side): its port and tag.
pub fn here_parse(d: &[u8]) -> Option<(u16, [u8; 16])> {
    let text = std::str::from_utf8(d.strip_prefix(HERE_PREFIX.as_bytes())?).ok()?;
    let (p, t) = text.split_once(' ')?;
    if p.is_empty() || p.len() > 5 || !p.bytes().all(|c| c.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
        return None;
    }
    Some((p.parse().ok()?, unhex(t)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(b: u8) -> Secret32 {
        Secret32::new([b; 32])
    }

    #[test]
    fn hex_is_lowercase_and_exact() {
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
        assert_eq!(unhex::<2>("ab10"), Some([0xab, 0x10]));
        assert_eq!(unhex::<2>("AB10"), None);
        assert_eq!(unhex::<2>("ab1"), None);
        assert_eq!(unhex::<2>("ab100"), None);
        assert_eq!(unhex::<2>("ab1g"), None);
        assert_eq!(unhex::<1>("+f"), None);
    }

    #[test]
    fn the_kindles_reader_is_strict() {
        let o = json_object(br#" {"v": 2, "name": "a\u00e9", "ok": true}  "#).expect("reads");
        assert_eq!(o.int("v", 2), Some(2));
        assert_eq!(o.int("v", 1), None);
        assert_eq!(o.str("name"), Some("a\u{e9}"));
        assert_eq!(o.bool("ok"), Some(true));
        assert_eq!(json_object(b"{}"), Some(JObj::default()));
        // a member twice, a fraction, an exponent, a sign, a leading zero, a nested value, null, trailing text
        for bad in [
            r#"{"v":2,"v":2}"#,
            r#"{"v":2.0}"#,
            r#"{"v":2e0}"#,
            r#"{"v":-2}"#,
            r#"{"v":02}"#,
            r#"{"v":{}}"#,
            r#"{"v":[]}"#,
            r#"{"v":null}"#,
            r#"{"v":2} x"#,
            r#"{"v":2,}"#,
            r#"{"n":"\ud800"}"#,
            r#"{"n":"\udc00"}"#,
            "{\"n\":\"a\u{1}\"}",
            r#"{"n":"\x"}"#,
            "",
            "[]",
        ] {
            assert_eq!(json_object(bad.as_bytes()), None, "{bad}");
        }
        assert_eq!(json_object(b"{\"n\":\"\xff\"}"), None, "invalid UTF-8");
        assert_eq!(json_object(br#"{"n":"\ud83d\ude00"}"#).and_then(|o| o.str("n").map(str::to_string)), Some("\u{1f600}".to_string()));
        assert_eq!(json_object(br#"{"v":0}"#).and_then(|o| o.int("v", 0)), Some(0));
    }

    #[test]
    fn json_strings_escape_what_needs_it() {
        let mut s = String::new();
        json_str(&mut s, "a\"b\\c\nd\u{7f}é");
        assert_eq!(s, "\"a\\\"b\\\\c\\u000ad\\u007fé\"");
        assert_eq!(json_object(format!("{{\"k\":{s}}}").as_bytes()).and_then(|o| o.str("k").map(str::to_string)), Some("a\"b\\c\nd\u{7f}é".to_string()));
    }

    #[test]
    fn a_clean_name_passes() {
        assert_eq!(clean_name("  Kindle Scribe\u{200b} ", "Kindle"), "Kindle Scribe");
        assert_eq!(clean_name("\u{202e}\u{200d}", "Kindle"), "Kindle");
        let long = "é".repeat(70);
        let c = clean_name(&long, "Kindle");
        assert!(name_ok(c.as_bytes()) && c.chars().count() == 64);
        let c = clean_name(&"\u{1f600}".repeat(40), "Kindle");
        assert!(name_ok(c.as_bytes()) && c.len() <= 128);
    }

    #[test]
    fn heads_pad_to_256() {
        assert_eq!(pad_head("{}").map(|h| h.len()), Some(256));
        assert_eq!(pad_head(&"x".repeat(256)).map(|h| h.len()), Some(256));
        assert_eq!(pad_head(&"x".repeat(257)).map(|h| h.len()), Some(512));
        assert_eq!(pad_head(&"x".repeat(1025)), None);
        assert_eq!(request_wire_len(256, 0), 276);
        assert_eq!(request_wire_len(256, 65536), 276 + 20 + 65536);
        assert_eq!(request_wire_len(256, 65537), 276 + 40 + 65537);
    }

    #[test]
    fn a_body_opens_as_it_comes() {
        let (c2k, k2c) = (key(1), key(2));
        let mut s = LinkSealer::request(&c2k, 7, "/link/v2/push/body");
        let mut wire = Vec::new();
        s.record(&pad_head("{}").unwrap(), &mut wire);
        let data: Vec<u8> = (0..65536 + 100).map(|i| (i % 251) as u8).collect();
        s.record(&data[..65536], &mut wire);
        s.last(&data[65536..], &mut wire);
        assert_eq!(wire.len() as u64, request_wire_len(256, data.len() as u64));
        // a byte at a time, then two records a call
        let mut o = LinkOpener::request(&c2k, 7, "/link/v2/push/body");
        let mut plain = Vec::new();
        for b in &wire[..300] {
            assert_eq!(o.feed(std::slice::from_ref(b), &mut plain, 2), Ok(Opened::More));
        }
        assert_eq!(plain.len(), 256);
        assert!(o.wants() > 0);
        assert_eq!(o.feed(&wire[300..], &mut plain, 1), Ok(Opened::More));
        assert_eq!(o.end(), Err(OpenError::Truncated));
        assert_eq!(o.feed(&[], &mut plain, 2), Ok(Opened::Done));
        assert_eq!(&plain[256..], &data[..]);
        assert_eq!(o.end(), Ok(()));
        assert_eq!(o.feed(&[0], &mut plain, 2), Err(OpenError::Trailing));
        // under the other key, route or counter: the tag
        for (k, n, r) in [(&k2c, 7, "/link/v2/push/body"), (&c2k, 8, "/link/v2/push/body"), (&c2k, 7, "/link/v2/page")] {
            assert_eq!(open_body(LinkOpener::request(k, n, r), &wire), Err(OpenError::Tag));
        }
    }

    #[test]
    #[should_panic(expected = "after the last record")]
    fn a_sealer_seals_nothing_after_its_last_record() {
        let k = key(3);
        let mut s = LinkSealer::answer(&k, 1, "/link/v2/library", u64::MAX);
        let mut out = Vec::new();
        s.last(b"{\"ok\":true}", &mut out);
        s.last(b"{\"ok\":true}", &mut out);
    }

    #[test]
    #[should_panic(expected = "past its session's bytes")]
    fn a_sealer_keeps_to_its_budget() {
        let k = key(3);
        let mut s = LinkSealer::answer(&k, 1, "/link/v2/library", 10);
        let mut out = Vec::new();
        s.last(b"{\"ok\":true, \"x\":1}", &mut out);
    }

    #[test]
    fn find_datagrams_read_back() {
        let r = [7u8; 16];
        let t = [9u8; 16];
        assert_eq!(find_parse(&find_datagram(&r, &t)), Some((r, t)));
        assert_eq!(find_parse(b"GRIMOIRE-LINK-FIND/2 00 00"), None);
        assert_eq!(here_parse(&here_datagram(8765, &t)), Some((8765, t)));
        assert_eq!(here_parse(b"GRIMOIRE-LINK-HERE/2 08765 09090909090909090909090909090909"), None);
        assert!(is_card_probe(&card_probe()));
        let mut p = card_probe();
        p[255] = b'x';
        assert!(!is_card_probe(&p) && !is_card_probe(&card_probe()[..255]));
    }
}

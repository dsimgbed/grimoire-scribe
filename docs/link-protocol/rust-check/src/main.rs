//! Checks docs/link-protocol/vectors.json with the crates LINK-PROTOCOL.md names for the Kindle side
//! (grimoire-link/2).
//!
//!   cargo run --locked --release -- check ../vectors.json     every derived value, recomputed and compared
//!
//! The file itself is written by `node check-vectors.mjs generate`; this program recomputes every value
//! independently. The protocol's own code is in `proto`: each function is one formula of LINK-PROTOCOL.md, and
//! the names follow its notation. Nothing here is a primitive of its own: SHA-256, HMAC, HKDF, X25519 and
//! AES-256-GCM are the crates'. (The JSON reader is a small one, so that the lock holds only the crates under
//! test.)

use std::fmt::Write as _;
use std::process::ExitCode;

mod proto {
    use aes_gcm::aead::AeadInOut;
    use aes_gcm::{Aes256Gcm, KeyInit};
    use hkdf::Hkdf;
    use hmac::{Hmac, Mac};
    use sha2::{Digest, Sha256};
    use subtle::ConstantTimeEq;

    pub const VERSION: u8 = 2;
    pub const L_COMMIT: &[u8] = b"grimoire-link/2 commit";
    pub const L_PAIR: &[u8] = b"grimoire-link/2 pair";
    pub const L_NUMBER: &[u8] = b"grimoire-link/2 number";
    pub const L_PAIR_CONFIRM_KEY: &[u8] = b"grimoire-link/2 pair confirm key";
    pub const L_LINK_KEY: &[u8] = b"grimoire-link/2 link key";
    pub const L_PEER_ID: &[u8] = b"grimoire-link/2 peer id";
    pub const L_COMPUTER_CONFIRMS: &[u8] = b"grimoire-link/2 computer confirms";
    pub const L_KINDLE_CONFIRMS: &[u8] = b"grimoire-link/2 kindle confirms";
    pub const L_START_KEY: &[u8] = b"grimoire-link/2 start key";
    pub const L_START: &[u8] = b"grimoire-link/2 start";
    pub const L_SESSION: &[u8] = b"grimoire-link/2 session";
    pub const L_SESSION_ID: &[u8] = b"grimoire-link/2 session id";
    pub const L_C2K: &[u8] = b"grimoire-link/2 computer to kindle";
    pub const L_K2C: &[u8] = b"grimoire-link/2 kindle to computer";
    pub const L_SESSION_CONFIRM_KEY: &[u8] = b"grimoire-link/2 session confirm key";
    pub const L_KINDLE_SESSION: &[u8] = b"grimoire-link/2 kindle session";
    pub const L_COMPUTER_SESSION: &[u8] = b"grimoire-link/2 computer session";
    pub const L_RECORD: &[u8] = b"grimoire-link/2 record";
    pub const L_FIND_KEY: &[u8] = b"grimoire-link/2 find key";
    pub const L_FIND: &[u8] = b"grimoire-link/2 find";
    pub const L_HERE: &[u8] = b"grimoire-link/2 here";

    pub const DIR_C2K: u8 = 1;
    pub const DIR_K2C: u8 = 2;
    pub const RECORD_MAX: usize = 65536;
    pub const TAG: usize = 16;
    pub const REQUEST_HEAD_MAX: usize = 1024;
    pub const ANSWER_HEAD_MAX: usize = 8192;
    pub const HEAD_PAD: usize = 256;

    pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
        let mut h = Sha256::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().into()
    }

    pub fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
        let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
        for p in parts {
            m.update(p);
        }
        m.finalize().into_bytes().into()
    }

    /// HKDF-SHA256 (RFC 5869): Extract with `salt`, then Expand with `info` to `len` bytes.
    pub fn hkdf(ikm: &[u8], salt: &[u8], info: &[u8], len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, &mut out).expect("len <= 255 * 32");
        out
    }

    pub fn x25519_public(secret: &[u8; 32]) -> [u8; 32] {
        x25519_dalek::x25519(*secret, x25519_dalek::X25519_BASEPOINT_BYTES)
    }

    /// X25519, refusing the all-zero result (a low-order public key): None then.
    pub fn x25519(secret: &[u8; 32], public: &[u8; 32]) -> Option<[u8; 32]> {
        let shared = x25519_dalek::x25519(*secret, *public);
        if bool::from(shared.ct_eq(&[0u8; 32])) {
            return None;
        }
        Some(shared)
    }

    /// Equality that takes the same time wherever the inputs differ.
    pub fn same(a: &[u8], b: &[u8]) -> bool {
        a.len() == b.len() && bool::from(a.ct_eq(b))
    }

    /// lp(x) = u16be(len(x)) || x
    pub fn lp(out: &mut Vec<u8>, x: &[u8]) {
        assert!(x.len() <= 0xffff);
        out.extend_from_slice(&(x.len() as u16).to_be_bytes());
        out.extend_from_slice(x);
    }

    /// AES-256-GCM: ciphertext || 16-byte tag.
    pub fn aead_seal(key: &[u8], nonce: &[u8; 12], aad: &[u8], plain: &[u8]) -> Vec<u8> {
        let cipher = Aes256Gcm::new_from_slice(key).expect("a 32-byte key");
        let mut buf = plain.to_vec();
        let tag = cipher.encrypt_inout_detached(&(*nonce).into(), aad, buf.as_mut_slice().into()).expect("within limits");
        buf.extend_from_slice(&tag);
        buf
    }

    /// Opens ciphertext || tag; None when the tag does not check (nothing of the plaintext is returned then).
    pub fn aead_open(key: &[u8], nonce: &[u8; 12], aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        if sealed.len() < TAG {
            return None;
        }
        let cipher = Aes256Gcm::new_from_slice(key).expect("a 32-byte key");
        let (ct, tag) = sealed.split_at(sealed.len() - TAG);
        let mut buf = ct.to_vec();
        let tag = aes_gcm::Tag::try_from(tag).expect("16 bytes");
        cipher.decrypt_inout_detached(&(*nonce).into(), aad, buf.as_mut_slice().into(), &tag).ok().map(|_| buf)
    }

    pub struct PairInputs<'a> {
        pub id_k: &'a [u8],
        pub name_k: &'a [u8],
        pub id_c: &'a [u8],
        pub name_c: &'a [u8],
        pub pk_k: &'a [u8; 32],
        pub pk_c: &'a [u8; 32],
        pub n_k: &'a [u8; 32],
        pub n_c: &'a [u8; 32],
    }

    /// commit = SHA-256(L_COMMIT || pk_C || N_C)
    pub fn commit(pk_c: &[u8; 32], n_c: &[u8; 32]) -> [u8; 32] {
        sha256(&[L_COMMIT, pk_c, n_c])
    }

    /// T = lp(L_PAIR) || lp(u8 v) || lp(id_K) || lp(name_K) || lp(id_C) || lp(name_C) || lp(pk_K) || lp(pk_C)
    ///     || lp(N_K) || lp(N_C)
    pub fn pair_transcript(i: &PairInputs) -> Vec<u8> {
        let mut t = Vec::new();
        for f in [L_PAIR, &[VERSION][..], i.id_k, i.name_k, i.id_c, i.name_c, i.pk_k, i.pk_c, i.n_k, i.n_c] {
            lp(&mut t, f);
        }
        t
    }

    /// number = u64be(SHA-256(L_NUMBER || th)[0..8]) mod 1 000 000
    pub fn number(th: &[u8]) -> u32 {
        let h = sha256(&[L_NUMBER, th]);
        let mut first = [0u8; 8];
        first.copy_from_slice(&h[..8]);
        (u64::from_be_bytes(first) % 1_000_000) as u32
    }

    pub struct PairKeys {
        pub confirm_key: Vec<u8>,
        pub link_key: Vec<u8>,
        pub peer_id: Vec<u8>,
        pub mac_c: [u8; 32],
        pub mac_k: [u8; 32],
    }

    pub fn pair_keys(dh: &[u8; 32], th: &[u8; 32]) -> PairKeys {
        let confirm_key = hkdf(dh, th, L_PAIR_CONFIRM_KEY, 32);
        let link_key = hkdf(dh, th, L_LINK_KEY, 32);
        let peer_id = hkdf(dh, th, L_PEER_ID, 16);
        let mac_c = hmac(&confirm_key, &[L_COMPUTER_CONFIRMS, th]);
        let mac_k = hmac(&confirm_key, &[L_KINDLE_CONFIRMS, th]);
        PairKeys { confirm_key, link_key, peer_id, mac_c, mac_k }
    }

    /// K_start = HKDF(LTK, peer_id, L_START_KEY, 32)
    pub fn start_key(link_key: &[u8], peer_id: &[u8]) -> Vec<u8> {
        hkdf(link_key, peer_id, L_START_KEY, 32)
    }

    /// tag = HMAC(K_start, L_START || nc || E_C)[0..16]
    pub fn start_tag(k_start: &[u8], nc: &[u8], e_c: &[u8]) -> Vec<u8> {
        hmac(k_start, &[L_START, nc, e_c])[..16].to_vec()
    }

    /// Ts = lp(L_SESSION) || lp(u8 v) || lp(peer_id) || lp(nc) || lp(ns) || lp(E_C) || lp(E_K)
    pub fn session_transcript(peer_id: &[u8], nc: &[u8], ns: &[u8], e_c: &[u8], e_k: &[u8]) -> Vec<u8> {
        let mut t = Vec::new();
        for f in [L_SESSION, &[VERSION][..], peer_id, nc, ns, e_c, e_k] {
            lp(&mut t, f);
        }
        t
    }

    pub struct SessionKeys {
        pub sid: Vec<u8>,
        pub c2k: Vec<u8>,
        pub k2c: Vec<u8>,
        pub confirm_key: Vec<u8>,
        pub mac_k: [u8; 32],
        pub mac_c: [u8; 32],
    }

    /// IKM_s = LTK || X25519(e_K, E_C)
    pub fn session_ikm(link_key: &[u8], dh_e: &[u8; 32]) -> Vec<u8> {
        [link_key, &dh_e[..]].concat()
    }

    pub fn session_keys(ikm: &[u8], ths: &[u8; 32]) -> SessionKeys {
        let sid = hkdf(ikm, ths, L_SESSION_ID, 16);
        let c2k = hkdf(ikm, ths, L_C2K, 32);
        let k2c = hkdf(ikm, ths, L_K2C, 32);
        let confirm_key = hkdf(ikm, ths, L_SESSION_CONFIRM_KEY, 32);
        let mac_k = hmac(&confirm_key, &[L_KINDLE_SESSION, ths]);
        let mac_c = hmac(&confirm_key, &[L_COMPUTER_SESSION, ths]);
        SessionKeys { sid, c2k, k2c, confirm_key, mac_k, mac_c }
    }

    /// nonce = u8(dir) || u8(last) || 0x00 0x00 || u32be(n) || u32be(i)
    pub fn nonce(dir: u8, last: bool, n: u32, i: u32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0] = dir;
        out[1] = last as u8;
        out[4..8].copy_from_slice(&n.to_be_bytes());
        out[8..12].copy_from_slice(&i.to_be_bytes());
        out
    }

    /// aad = lp(L_RECORD) || lp(route)
    pub fn aad(route: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        lp(&mut out, L_RECORD);
        lp(&mut out, route);
        out
    }

    /// One record: u32be(len(c)) || c, where c = AES-256-GCM(key, nonce, aad, plaintext) with its tag.
    pub fn seal_record(key: &[u8], dir: u8, n: u32, i: u32, last: bool, route: &[u8], plain: &[u8]) -> Vec<u8> {
        assert!(plain.len() <= RECORD_MAX);
        let c = aead_seal(key, &nonce(dir, last, n, i), &aad(route), plain);
        let mut out = Vec::with_capacity(4 + c.len());
        out.extend_from_slice(&(c.len() as u32).to_be_bytes());
        out.extend_from_slice(&c);
        out
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        /// computer to Kindle: the Kindle opens it
        Request,
        /// Kindle to computer: the computer opens it
        Answer,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum OpenError {
        Truncated,
        Length,
        Tag,
        Trailing,
    }

    impl OpenError {
        pub fn name(&self) -> &'static str {
            match self {
                OpenError::Truncated => "truncated",
                OpenError::Length => "length",
                OpenError::Tag => "tag",
                OpenError::Trailing => "trailing",
            }
        }
    }

    /// Section 8.4, step by step: each record is authenticated before its plaintext is used.
    pub fn open_body(key: &[u8], dir: u8, n: u32, route: &[u8], body: &[u8], kind: Kind) -> Result<Vec<Vec<u8>>, OpenError> {
        let aad = aad(route);
        let head_max = if kind == Kind::Request { REQUEST_HEAD_MAX } else { ANSWER_HEAD_MAX };
        let mut out = Vec::new();
        let mut at = 0usize;
        let mut i = 0u32;
        loop {
            if body.len() - at < 4 {
                return Err(OpenError::Truncated);
            }
            let len = u32::from_be_bytes(body[at..at + 4].try_into().unwrap()) as usize;
            if !(TAG..=RECORD_MAX + TAG).contains(&len) {
                return Err(OpenError::Length);
            }
            if i == 0 && len > head_max + TAG {
                return Err(OpenError::Length);
            }
            if len == TAG && (kind == Kind::Request || i == 0) {
                return Err(OpenError::Length);
            }
            if body.len() - at - 4 < len {
                return Err(OpenError::Truncated);
            }
            let sealed = &body[at + 4..at + 4 + len];
            let end = at + 4 + len;
            if let Some(p) = aead_open(key, &nonce(dir, false, n, i), &aad, sealed) {
                if len == TAG {
                    return Err(OpenError::Length);
                }
                if kind == Kind::Request && i >= 1 && len != RECORD_MAX + TAG {
                    return Err(OpenError::Length);
                }
                if i + 1 == u32::MAX {
                    return Err(OpenError::Length);
                }
                out.push(p);
                at = end;
                i += 1;
                continue;
            }
            if let Some(p) = aead_open(key, &nonce(dir, true, n, i), &aad, sealed) {
                out.push(p);
                if end != body.len() {
                    return Err(OpenError::Trailing);
                }
                return Ok(out);
            }
            return Err(OpenError::Tag);
        }
    }

    /// Section 8.2: the counter window. `check` is pure; `mark` runs only after record 0 authenticated.
    #[derive(Default)]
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
    }

    /// K_find = HKDF(LTK, peer_id, L_FIND_KEY, 32)
    pub fn find_key(link_key: &[u8], peer_id: &[u8]) -> Vec<u8> {
        hkdf(link_key, peer_id, L_FIND_KEY, 32)
    }

    pub fn find_probe(k_find: &[u8], r: &[u8]) -> (Vec<u8>, String) {
        let tag = hmac(k_find, &[L_FIND, r])[..16].to_vec();
        let dgram = format!("GRIMOIRE-LINK-FIND/2 {} {}", super::hex(r), super::hex(&tag));
        (tag, dgram)
    }

    pub fn find_answer(k_find: &[u8], r: &[u8], port: u16) -> (Vec<u8>, String) {
        let tag = hmac(k_find, &[L_HERE, r, &port.to_be_bytes()])[..16].to_vec();
        let dgram = format!("GRIMOIRE-LINK-HERE/2 {} {}", port, super::hex(&tag));
        (tag, dgram)
    }

    pub fn card_probe() -> Vec<u8> {
        let mut out = b"GRIMOIRE-LINK-PROBE/2".to_vec();
        out.resize(256, b' ');
        out
    }
}

/// Section 3: names.
mod names {
    /// Scalars a name never holds (controls, format characters other than U+200C and U+200D, line and paragraph
    /// separators, bidirectional controls).
    const REFUSED: &[(u32, u32)] = &[
        (0x0000, 0x001f), (0x007f, 0x009f), (0x00ad, 0x00ad), (0x0600, 0x0605), (0x061c, 0x061c), (0x06dd, 0x06dd),
        (0x070f, 0x070f), (0x0890, 0x0891), (0x08e2, 0x08e2), (0x180e, 0x180e), (0x200b, 0x200b), (0x200e, 0x200f),
        (0x2028, 0x202e), (0x2060, 0x2064), (0x2066, 0x206f), (0xfeff, 0xfeff), (0xfff9, 0xfffb), (0x110bd, 0x110bd),
        (0x110cd, 0x110cd), (0x13430, 0x1343f), (0x1bca0, 0x1bca3), (0x1d173, 0x1d17a), (0xe0001, 0xe0001),
        (0xe0020, 0xe007f),
    ];
    /// Scalars a name may hold, but not as its first or last.
    const EDGE: &[(u32, u32)] = &[
        (0x0020, 0x0020), (0x00a0, 0x00a0), (0x1680, 0x1680), (0x2000, 0x200a), (0x200c, 0x200d), (0x202f, 0x202f),
        (0x205f, 0x205f), (0x3000, 0x3000),
    ];

    fn within(c: char, ranges: &[(u32, u32)]) -> bool {
        let u = c as u32;
        ranges.iter().any(|&(a, b)| (a..=b).contains(&u))
    }

    pub fn name_ok(bytes: &[u8]) -> bool {
        if bytes.is_empty() || bytes.len() > 128 {
            return false;
        }
        let Ok(text) = std::str::from_utf8(bytes) else { return false };
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() || chars.len() > 64 {
            return false;
        }
        if chars.iter().any(|&c| within(c, REFUSED)) {
            return false;
        }
        !within(chars[0], EDGE) && !within(chars[chars.len() - 1], EDGE)
    }

    fn hex4(b: &[u8]) -> Option<u32> {
        if b.len() < 4 || !b[..4].iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u32::from_str_radix(std::str::from_utf8(&b[..4]).ok()?, 16).ok()
    }

    /// A JSON string literal decoded as the Kindle's reader does: an escape that decodes to a lone surrogate, a raw
    /// control character or a bad escape refuses the whole string. The name is the UTF-8 of the decoded text.
    pub fn json_string(lit: &str) -> Option<String> {
        let b = lit.as_bytes();
        if b.len() < 2 || b[0] != b'"' || b[b.len() - 1] != b'"' {
            return None;
        }
        let b = &b[1..b.len() - 1];
        let mut out = String::new();
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if c == b'"' || c < 0x20 {
                return None;
            }
            if c != b'\\' {
                let start = i;
                while i < b.len() && b[i] != b'\\' && b[i] != b'"' && b[i] >= 0x20 {
                    i += 1;
                }
                out.push_str(std::str::from_utf8(&b[start..i]).ok()?);
                continue;
            }
            let e = *b.get(i + 1)?;
            i += 2;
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
                    let u = hex4(&b[i..])?;
                    i += 4;
                    if (0xd800..0xdc00).contains(&u) {
                        if b.get(i..i + 2) != Some(b"\\u") {
                            return None;
                        }
                        let lo = hex4(&b[i + 2..])?;
                        if !(0xdc00..0xe000).contains(&lo) {
                            return None;
                        }
                        i += 6;
                        char::from_u32(0x10000 + ((u - 0xd800) << 10) + (lo - 0xdc00))?
                    } else {
                        char::from_u32(u)?
                    }
                }
                _ => return None,
            };
            out.push(ch);
        }
        Some(out)
    }

    pub fn json_name_ok(lit: &str) -> bool {
        json_string(lit).is_some_and(|s| name_ok(s.as_bytes()))
    }
}

// ---- hex and a small JSON reader ----

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len() % 2 == 0 && s.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "lowercase hex: {s}");
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn unhex32(s: &str) -> [u8; 32] {
    unhex(s).try_into().expect("32 bytes")
}

#[derive(Debug, Clone)]
enum J {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, j)| j).unwrap_or_else(|| panic!("no field {k}")),
            _ => panic!("not an object looking for {k}"),
        }
    }
    fn has(&self, k: &str) -> bool {
        matches!(self, J::Obj(v) if v.iter().any(|(n, _)| n == k))
    }
    fn s(&self) -> &str {
        match self {
            J::Str(s) => s,
            _ => panic!("not a string: {self:?}"),
        }
    }
    fn n(&self) -> i64 {
        match self {
            J::Num(n) => *n,
            _ => panic!("not a number: {self:?}"),
        }
    }
    fn b(&self) -> bool {
        match self {
            J::Bool(b) => *b,
            _ => panic!("not a bool: {self:?}"),
        }
    }
    fn a(&self) -> &[J] {
        match self {
            J::Arr(v) => v,
            _ => panic!("not an array: {self:?}"),
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn ws(&mut self) {
        while self.at < self.b.len() && matches!(self.b[self.at], b' ' | b'\n' | b'\r' | b'\t') {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: u8) {
        self.ws();
        assert_eq!(self.b.get(self.at), Some(&c), "expected {} at {}", c as char, self.at);
        self.at += 1;
    }
    fn value(&mut self) -> J {
        self.ws();
        match self.b[self.at] {
            b'{' => {
                self.at += 1;
                let mut v = Vec::new();
                self.ws();
                if self.b[self.at] == b'}' {
                    self.at += 1;
                    return J::Obj(v);
                }
                loop {
                    self.ws();
                    let k = match self.value() {
                        J::Str(s) => s,
                        o => panic!("key {o:?}"),
                    };
                    self.eat(b':');
                    let val = self.value();
                    v.push((k, val));
                    self.ws();
                    match self.b[self.at] {
                        b',' => self.at += 1,
                        b'}' => {
                            self.at += 1;
                            return J::Obj(v);
                        }
                        c => panic!("object: {}", c as char),
                    }
                }
            }
            b'[' => {
                self.at += 1;
                let mut v = Vec::new();
                self.ws();
                if self.b[self.at] == b']' {
                    self.at += 1;
                    return J::Arr(v);
                }
                loop {
                    v.push(self.value());
                    self.ws();
                    match self.b[self.at] {
                        b',' => self.at += 1,
                        b']' => {
                            self.at += 1;
                            return J::Arr(v);
                        }
                        c => panic!("array: {}", c as char),
                    }
                }
            }
            b'"' => {
                self.at += 1;
                let mut s: Vec<u8> = Vec::new();
                loop {
                    let c = self.b[self.at];
                    self.at += 1;
                    match c {
                        b'"' => return J::Str(String::from_utf8(s).expect("UTF-8")),
                        b'\\' => {
                            let e = self.b[self.at];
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
                                    let mut u = self.hex4();
                                    if (0xd800..0xdc00).contains(&u) {
                                        assert_eq!(&self.b[self.at..self.at + 2], b"\\u");
                                        self.at += 2;
                                        let lo = self.hex4();
                                        u = 0x10000 + ((u - 0xd800) << 10) + (lo - 0xdc00);
                                    }
                                    char::from_u32(u).expect("a scalar value")
                                }
                                o => panic!("escape {}", o as char),
                            };
                            let mut tmp = [0u8; 4];
                            s.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                        }
                        _ => s.push(c),
                    }
                }
            }
            b't' => {
                self.at += 4;
                J::Bool(true)
            }
            b'f' => {
                self.at += 5;
                J::Bool(false)
            }
            b'n' => {
                self.at += 4;
                J::Null
            }
            _ => {
                let start = self.at;
                while self.at < self.b.len() && (self.b[self.at] == b'-' || self.b[self.at].is_ascii_digit()) {
                    self.at += 1;
                }
                J::Num(std::str::from_utf8(&self.b[start..self.at]).unwrap().parse().expect("an integer"))
            }
        }
    }
    fn hex4(&mut self) -> u32 {
        let v = u32::from_str_radix(std::str::from_utf8(&self.b[self.at..self.at + 4]).unwrap(), 16).unwrap();
        self.at += 4;
        v
    }
}

fn parse(text: &str) -> J {
    let mut r = Reader { b: text.as_bytes(), at: 0 };
    let v = r.value();
    r.ws();
    assert_eq!(r.at, text.len(), "trailing text");
    v
}


// ---- the check ----

struct Check {
    failed: usize,
    passed: usize,
}

impl Check {
    fn eq(&mut self, what: &str, got: &[u8], want_hex: &str) {
        if hex(got) == want_hex {
            self.passed += 1;
        } else {
            self.failed += 1;
            eprintln!("MISMATCH {what}\n  got  {}\n  want {want_hex}", hex(got));
        }
    }
    fn eq_text(&mut self, what: &str, got: &str, want: &str) {
        if got == want {
            self.passed += 1;
        } else {
            self.failed += 1;
            eprintln!("MISMATCH {what}\n  got  {got}\n  want {want}");
        }
    }
    fn ok(&mut self, what: &str, cond: bool) {
        if cond {
            self.passed += 1;
        } else {
            self.failed += 1;
            eprintln!("FAILED {what}");
        }
    }
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn check(text: &str) -> Check {
    use proto::*;
    let v = parse(text);
    let mut k = Check { failed: 0, passed: 0 };
    k.eq_text("protocol", v.get("protocol").s(), "grimoire-link/2");

    let p = v.get("primitives");
    let x = p.get("x25519_rfc7748_6_1");
    let (a, b) = (unhex32(x.get("alice_secret").s()), unhex32(x.get("bob_secret").s()));
    k.eq("rfc7748 alice public", &x25519_public(&a), x.get("alice_public").s());
    k.eq("rfc7748 bob public", &x25519_public(&b), x.get("bob_public").s());
    k.eq("rfc7748 shared", &x25519(&a, &unhex32(x.get("bob_public").s())).unwrap(), x.get("shared").s());
    let lo = p.get("x25519_low_order");
    k.ok("fourteen low-order encodings", lo.get("publics_refused").a().len() == 14);
    for pk in lo.get("publics_refused").a() {
        k.ok(&format!("low-order public {} refused", pk.s()), x25519(&unhex32(lo.get("secret").s()), &unhex32(pk.s())).is_none());
    }
    let nc = p.get("x25519_non_canonical");
    let nc_secret = unhex32(nc.get("secret").s());
    k.eq("non-canonical public accepted", &x25519(&nc_secret, &unhex32(nc.get("public").s())).unwrap_or([0; 32]), nc.get("shared").s());
    k.eq("non-canonical 9 + p acts as the base point", &x25519_public(&nc_secret), nc.get("shared").s());
    k.eq("non-canonical secret public", &x25519_public(&nc_secret), nc.get("secret_public").s());
    let h = p.get("hmac_sha256_rfc4231_2");
    k.eq("rfc4231 hmac", &hmac(h.get("key_text").s().as_bytes(), &[h.get("data_text").s().as_bytes()]), h.get("mac").s());
    let hk = p.get("hkdf_sha256_rfc5869_a1");
    k.eq(
        "rfc5869 hkdf",
        &hkdf(&unhex(hk.get("ikm").s()), &unhex(hk.get("salt").s()), &unhex(hk.get("info").s()), hk.get("length").n() as usize),
        hk.get("okm").s(),
    );
    let g = p.get("aes256gcm_gcm_spec_test_case_16");
    {
        let key = unhex(g.get("key").s());
        let iv: [u8; 12] = unhex(g.get("iv").s()).try_into().unwrap();
        let aad = unhex(g.get("aad").s());
        let sealed = aead_seal(&key, &iv, &aad, &unhex(g.get("plaintext").s()));
        k.eq("gcm ciphertext", &sealed[..sealed.len() - TAG], g.get("ciphertext").s());
        k.eq("gcm tag", &sealed[sealed.len() - TAG..], g.get("tag").s());
        k.eq("gcm opens", &aead_open(&key, &iv, &aad, &sealed).unwrap_or_default(), g.get("plaintext").s());
        let mut bad = sealed.clone();
        bad[0] ^= 1;
        k.ok("gcm refuses a flipped bit", aead_open(&key, &iv, &aad, &bad).is_none());
    }

    for n in v.get("names").a() {
        let want = n.get("expect").s() == "ok";
        k.ok(&format!("name {}: {}", n.get("why").s(), n.get("expect").s()), names::name_ok(&unhex(n.get("utf8").s())) == want);
    }
    for n in v.get("json_names").a() {
        let want = n.get("expect").s() == "ok";
        k.ok(&format!("json name {}: {}", n.get("why").s(), n.get("expect").s()), names::json_name_ok(n.get("literal").s()) == want);
    }
    let nums = v.get("numbers").a();
    k.ok("a number under 100000 is among the vectors", nums.iter().any(|x| x.get("number").s() < "100000"));
    for x in nums {
        k.eq_text("number", &format!("{:06}", number(&unhex(x.get("transcript_hash").s()))), x.get("number").s());
    }

    let pr = v.get("pairing");
    let i = pr.get("inputs");
    let d = pr.get("derived");
    k.ok("pairing version", i.get("version").n() == VERSION as i64);
    let sk_k = unhex32(i.get("kindle_secret").s());
    let sk_c = unhex32(i.get("computer_secret").s());
    let n_k = unhex32(i.get("kindle_random").s());
    let n_c = unhex32(i.get("computer_random").s());
    let id_k = unhex(i.get("kindle_id").s());
    let id_c = unhex(i.get("computer_id").s());
    let name_k = i.get("kindle_name").s().as_bytes().to_vec();
    let name_c = i.get("computer_name").s().as_bytes().to_vec();
    k.ok("kindle name passes section 3", names::name_ok(&name_k));
    k.ok("computer name passes section 3", names::name_ok(&name_c));
    let pk_k = x25519_public(&sk_k);
    let pk_c = x25519_public(&sk_c);
    k.eq("kindle public", &pk_k, d.get("kindle_public").s());
    k.eq("computer public", &pk_c, d.get("computer_public").s());
    let cm = commit(&pk_c, &n_c);
    k.eq("commit", &cm, d.get("commit").s());
    let t = pair_transcript(&PairInputs { id_k: &id_k, name_k: &name_k, id_c: &id_c, name_c: &name_c, pk_k: &pk_k, pk_c: &pk_c, n_k: &n_k, n_c: &n_c });
    k.eq("pair transcript", &t, d.get("transcript").s());
    let th = sha256(&[&t]);
    k.eq("pair transcript hash", &th, d.get("transcript_hash").s());
    k.eq_text("number", &format!("{:06}", number(&th)), d.get("number").s());
    let dh_k = x25519(&sk_k, &pk_c).unwrap();
    let dh_c = x25519(&sk_c, &pk_k).unwrap();
    k.ok("both sides' shared secrets agree", same(&dh_k, &dh_c));
    k.eq("shared", &dh_k, d.get("shared").s());
    let keys = pair_keys(&dh_k, &th);
    k.eq("pair confirm key", &keys.confirm_key, d.get("confirm_key").s());
    k.eq("link key", &keys.link_key, d.get("link_key").s());
    k.eq("peer id", &keys.peer_id, d.get("peer_id").s());
    k.eq("computer confirm mac", &keys.mac_c, d.get("computer_confirm_mac").s());
    k.eq("kindle confirm mac", &keys.mac_k, d.get("kindle_confirm_mac").s());
    let nfd = pr.get("nfd_variant");
    let name_nfd = unhex(nfd.get("computer_name_utf8").s());
    let t_nfd = pair_transcript(&PairInputs { id_k: &id_k, name_k: &name_k, id_c: &id_c, name_c: &name_nfd, pk_k: &pk_k, pk_c: &pk_c, n_k: &n_k, n_c: &n_c });
    let th_nfd = sha256(&[&t_nfd]);
    k.eq("nfd transcript hash", &th_nfd, nfd.get("transcript_hash").s());
    k.eq_text("nfd number", &format!("{:06}", number(&th_nfd)), nfd.get("number").s());
    k.ok("nfd and nfc numbers differ", nfd.get("number").s() != d.get("number").s());
    let m = pr.get("messages");
    let ps = i.get("pairing_session").s();
    k.ok("message versions", m.get("begin_request").get("v").n() == 2 && m.get("begin_response").get("v").n() == 2);
    k.eq_text("begin_request id", m.get("begin_request").get("id").s(), &hex(&id_c));
    k.eq_text("begin_request name", m.get("begin_request").get("name").s(), i.get("computer_name").s());
    k.eq_text("begin_request pub", m.get("begin_request").get("pub").s(), &hex(&pk_c));
    k.eq_text("begin_request commit", m.get("begin_request").get("commit").s(), &hex(&cm));
    k.eq_text("begin_response ps", m.get("begin_response").get("ps").s(), ps);
    k.eq_text("begin_response id", m.get("begin_response").get("id").s(), &hex(&id_k));
    k.eq_text("begin_response pub", m.get("begin_response").get("pub").s(), &hex(&pk_k));
    k.eq_text("begin_response random", m.get("begin_response").get("random").s(), &hex(&n_k));
    k.eq_text("reveal_request random", m.get("reveal_request").get("random").s(), &hex(&n_c));
    k.eq_text("confirm_request mac", m.get("confirm_request").get("mac").s(), &hex(&keys.mac_c));
    k.eq_text("status_response_done mac", m.get("status_response_done").get("mac").s(), &hex(&keys.mac_k));
    k.ok("a wrong reveal fails the commit", !same(&commit(&pk_c, &n_k), &cm));

    let se = v.get("session");
    let si = se.get("inputs");
    let sd = se.get("derived");
    let ltk = unhex(si.get("link_key").s());
    let peer = unhex(si.get("peer_id").s());
    k.eq("session link key is the pairing's", &ltk, &hex(&keys.link_key));
    k.eq("session peer id is the pairing's", &peer, &hex(&keys.peer_id));
    let nc_r = unhex(si.get("computer_random").s());
    let ns_r = unhex(si.get("kindle_random").s());
    let ec_s = unhex32(si.get("computer_ephemeral_secret").s());
    let ek_s = unhex32(si.get("kindle_ephemeral_secret").s());
    let (e_c, e_k) = (x25519_public(&ec_s), x25519_public(&ek_s));
    k.eq("computer ephemeral public", &e_c, sd.get("computer_ephemeral_public").s());
    k.eq("kindle ephemeral public", &e_k, sd.get("kindle_ephemeral_public").s());
    let k_start = start_key(&ltk, &peer);
    k.eq("start key", &k_start, sd.get("start_key").s());
    let tag = start_tag(&k_start, &nc_r, &e_c);
    k.eq("start tag", &tag, sd.get("start_tag").s());
    let other = si.get("other_peer");
    let (o_ltk, o_peer) = (unhex(other.get("link_key").s()), unhex(other.get("peer_id").s()));
    k.eq("other peer start tag", &start_tag(&start_key(&o_ltk, &o_peer), &nc_r, &e_c), sd.get("other_peer_start_tag").s());
    let sm = se.get("messages");
    let sr = sm.get("start_request");
    let (sr_nc, sr_pub, sr_tag) = (unhex(sr.get("random").s()), unhex(sr.get("pub").s()), unhex(sr.get("tag").s()));
    // The Kindle's search over its peers: every tag computed and compared in constant time; exactly one matches.
    let hits: Vec<bool> = [(&ltk, &peer), (&o_ltk, &o_peer)].iter().map(|(l, p)| same(&start_tag(&start_key(l, p), &sr_nc, &sr_pub), &sr_tag)).collect();
    k.ok("the start tag finds exactly its own peer", hits[0] && !hits[1]);
    k.ok("start messages carry no peer id", !sr.has("peer"));
    let ts = session_transcript(&peer, &nc_r, &ns_r, &e_c, &e_k);
    k.eq("session transcript", &ts, sd.get("transcript").s());
    let ths = sha256(&[&ts]);
    k.eq("session transcript hash", &ths, sd.get("transcript_hash").s());
    let dh_e = x25519(&ek_s, &e_c).unwrap();
    k.ok("both sides' ephemeral secrets agree", same(&dh_e, &x25519(&ec_s, &e_k).unwrap()));
    k.eq("ephemeral shared", &dh_e, sd.get("ephemeral_shared").s());
    let ikm = session_ikm(&ltk, &dh_e);
    k.eq("session ikm", &ikm, sd.get("session_ikm").s());
    let s = session_keys(&ikm, &ths);
    k.eq("session id", &s.sid, sd.get("session_id").s());
    k.eq("computer to kindle key", &s.c2k, sd.get("computer_to_kindle").s());
    k.eq("kindle to computer key", &s.k2c, sd.get("kindle_to_computer").s());
    k.eq("session confirm key", &s.confirm_key, sd.get("confirm_key").s());
    k.eq("kindle session mac", &s.mac_k, sd.get("kindle_mac").s());
    k.eq("computer session mac", &s.mac_c, sd.get("computer_mac").s());
    k.eq_text("start_request tag", sr.get("tag").s(), &hex(&tag));
    k.eq_text("start_request pub", sr.get("pub").s(), &hex(&e_c));
    k.eq_text("start_response pub", sm.get("start_response").get("pub").s(), &hex(&e_k));
    k.eq_text("start_response sid", sm.get("start_response").get("sid").s(), &hex(&s.sid));
    k.eq_text("start_response mac", sm.get("start_response").get("mac").s(), &hex(&s.mac_k));
    k.eq_text("confirm_request mac", sm.get("confirm_request").get("mac").s(), &hex(&s.mac_c));

    let mut w = Window::default();
    for (step, c) in v.get("counter_window").a().iter().enumerate() {
        let n = c.get("n").n();
        let accept = u32::try_from(n).is_ok_and(|n| w.check(n));
        if accept {
            w.mark(n as u32);
        }
        k.eq_text(&format!("counter window step {step} (n = {n})"), if accept { "accept" } else { "refuse" }, c.get("expect").s());
    }

    for b in v.get("bodies").a() {
        let name = b.get("name").s();
        let key = if b.get("key").s() == "computer_to_kindle" { &s.c2k } else { &s.k2c };
        let kind = if b.get("kind").s() == "request" { Kind::Request } else { Kind::Answer };
        let dir = b.get("direction").n() as u8;
        let n = b.get("counter").n() as u32;
        let route = b.get("route").s().as_bytes();
        let plain_of = |r: &J| if r.has("plaintext") { unhex(r.get("plaintext").s()) } else { pattern(r.get("plaintext_pattern").get("length").n() as usize) };
        let body = if b.has("body") {
            unhex(b.get("body").s())
        } else {
            let mut out = Vec::new();
            for r in b.get("records").a() {
                out.extend(seal_record(key, dir, n, r.get("index").n() as u32, r.get("last").b(), route, &plain_of(r)));
            }
            out
        };
        if b.has("body_sha256") {
            k.ok(&format!("{name}: body length"), body.len() as i64 == b.get("body_length").n());
            k.eq(&format!("{name}: body sha256"), &sha256(&[&body]), b.get("body_sha256").s());
        }
        let expect = b.get("expect").s();
        match (open_body(key, dir, n, route, &body, kind), expect) {
            (Ok(plains), "ok") => {
                k.ok(&format!("{name}: opens"), true);
                k.ok(&format!("{name}: direction byte"), dir == if kind == Kind::Request { DIR_C2K } else { DIR_K2C });
                k.eq(&format!("{name}: aad"), &aad(route), b.get("aad").s());
                let recs = b.get("records").a();
                k.ok(&format!("{name}: record count"), recs.len() == plains.len());
                for (ri, r) in recs.iter().enumerate() {
                    let last = r.get("last").b();
                    k.ok(&format!("{name}: record {ri} last flag"), last == (ri + 1 == recs.len()));
                    k.eq(&format!("{name}: record {ri} plaintext"), &plains[ri], &hex(&plain_of(r)));
                    k.eq(&format!("{name}: record {ri} nonce"), &nonce(dir, last, n, ri as u32), r.get("nonce").s());
                    let rec = seal_record(key, dir, n, ri as u32, last, route, &plain_of(r));
                    if r.has("record") {
                        k.eq(&format!("{name}: record {ri} sealed"), &rec, r.get("record").s());
                    } else {
                        k.eq(&format!("{name}: record {ri} sealed sha256"), &sha256(&[&rec]), r.get("record_sha256").s());
                    }
                }
                if kind == Kind::Request {
                    k.ok(&format!("{name}: head padded to a multiple of 256"), plains[0].len() % HEAD_PAD == 0);
                }
            }
            (Err(e), want) => k.eq_text(&format!("{name}: refused as"), e.name(), want),
            (Ok(_), want) => k.eq_text(&format!("{name}: refused as"), "ok", want),
        }
    }

    let f = v.get("find");
    let fi = f.get("inputs");
    let fd = f.get("derived");
    let kf = find_key(&unhex(fi.get("link_key").s()), &unhex(fi.get("peer_id").s()));
    k.eq("find key", &kf, fd.get("find_key").s());
    let r = unhex(fi.get("random").s());
    let (ptag, pdg) = find_probe(&kf, &r);
    k.eq("probe tag", &ptag, fd.get("probe_tag").s());
    k.eq_text("probe", &pdg, fd.get("probe").s());
    let (atag, adg) = find_answer(&kf, &r, fi.get("port").n() as u16);
    k.eq("answer tag", &atag, fd.get("answer_tag").s());
    k.eq_text("answer", &adg, fd.get("answer").s());
    k.ok("the answer is shorter than the probe", adg.len() < pdg.len());

    let dg = v.get("datagrams");
    k.eq("card probe", &card_probe(), dg.get("card_probe").s());
    let ai = dg.get("announcement_inputs");
    // The announcement's JSON as the Kindle writes it: only `"` and `\` need escaping in a valid name.
    let mut esc = String::new();
    for c in ai.get("name").s().chars() {
        if c == '"' || c == '\\' {
            esc.push('\\');
        }
        esc.push(c);
    }
    let ann = format!("GRIMOIRE-LINK-CARD/2 {{\"v\":2,\"name\":\"{esc}\",\"port\":{}}}", ai.get("port").n());
    k.eq_text("announcement", &ann, dg.get("announcement").s());
    k.ok("announcement is at most 256 bytes", ann.len() <= 256);
    k.ok("v2 probe never matches the 2.4 probe prefix", !card_probe().starts_with(dg.get("legacy_probe_2_4").s().as_bytes()));
    k
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("check") => {
            let path = args.get(2).map(String::as_str).unwrap_or("../vectors.json");
            let text = std::fs::read_to_string(path).expect("the vectors file");
            let k = check(&text);
            println!("rust-check: {} values agree, {} differ ({path})", k.passed, k.failed);
            if k.failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        _ => {
            eprintln!("usage: link-vectors-check check [vectors.json]  (the file is written by: node ../check-vectors.mjs generate)");
            ExitCode::from(2)
        }
    }
}

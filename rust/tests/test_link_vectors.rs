// test_link_vectors.rs: docs/link-protocol/vectors.json run through the app's own link code (grimoire::linkwire),
// value by value: the primitives' anchors, names, numbers, the pairing and the session with every derived value,
// the counter window, every body (those that open and those that must fail), finds and datagrams. The same file
// is checked by docs/link-protocol/check-vectors.mjs and docs/link-protocol/rust-check (LINK-PROTOCOL.md 13); this
// test is the Kindle's own code against it. It also times sealing and opening (a figure printed, never a limit).

use grimoire::linkwire::*;

const VECTORS: &str = include_str!("../../docs/link-protocol/vectors.json");

// ---- a small reader for the vectors file (any JSON it holds) ----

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
    fn hex4(&mut self) -> u32 {
        let v = u32::from_str_radix(std::str::from_utf8(&self.b[self.at..self.at + 4]).unwrap(), 16).unwrap();
        self.at += 4;
        v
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
                    let k = match self.value() {
                        J::Str(s) => s,
                        o => panic!("key {o:?}"),
                    };
                    self.ws();
                    assert_eq!(self.b[self.at], b':');
                    self.at += 1;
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
}

fn parse(text: &str) -> J {
    let mut r = Reader { b: text.as_bytes(), at: 0 };
    let v = r.value();
    r.ws();
    assert_eq!(r.at, text.len(), "trailing text");
    v
}

fn bytes(s: &str) -> Vec<u8> {
    assert!(s.len() % 2 == 0);
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn b32(s: &str) -> [u8; 32] {
    unhex::<32>(s).expect("32 bytes of hex")
}

fn b16(s: &str) -> [u8; 16] {
    unhex::<16>(s).expect("16 bytes of hex")
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

/// Every failed value, gathered, so one run shows them all.
#[derive(Default)]
struct Check {
    failed: Vec<String>,
    passed: usize,
}

impl Check {
    fn eq(&mut self, what: &str, got: &[u8], want_hex: &str) {
        if hex(got) == want_hex {
            self.passed += 1;
        } else {
            self.failed.push(format!("{what}\n  got  {}\n  want {want_hex}", hex(got)));
        }
    }
    fn text(&mut self, what: &str, got: &str, want: &str) {
        if got == want {
            self.passed += 1;
        } else {
            self.failed.push(format!("{what}\n  got  {got}\n  want {want}"));
        }
    }
    fn ok(&mut self, what: &str, cond: bool) {
        if cond {
            self.passed += 1;
        } else {
            self.failed.push(what.to_string());
        }
    }
}

#[test]
fn every_link_vector_holds_in_the_kindles_code() {
    let v = parse(VECTORS);
    let mut k = Check::default();
    k.text("protocol", v.get("protocol").s(), "grimoire-link/2");

    // primitives' anchors
    let p = v.get("primitives");
    let x = p.get("x25519_rfc7748_6_1");
    let (a, b) = (b32(x.get("alice_secret").s()), b32(x.get("bob_secret").s()));
    k.eq("rfc7748 alice public", &x25519_public(&a), x.get("alice_public").s());
    k.eq("rfc7748 bob public", &x25519_public(&b), x.get("bob_public").s());
    k.eq("rfc7748 shared", x25519(&a, &b32(x.get("bob_public").s())).expect("not low order").bytes(), x.get("shared").s());
    let lo = p.get("x25519_low_order");
    k.ok("fourteen low-order encodings", lo.get("publics_refused").a().len() == 14);
    for pk in lo.get("publics_refused").a() {
        k.ok(&format!("low-order public {} refused", pk.s()), x25519(&b32(lo.get("secret").s()), &b32(pk.s())).is_none());
    }
    let nc = p.get("x25519_non_canonical");
    let nc_secret = b32(nc.get("secret").s());
    let nc_shared = x25519(&nc_secret, &b32(nc.get("public").s())).map(|s| *s.bytes()).unwrap_or([0; 32]);
    k.eq("a public key that is not reduced is accepted", &nc_shared, nc.get("shared").s());
    k.eq("9 + p acts as the base point", &x25519_public(&nc_secret), nc.get("shared").s());
    k.eq("non-canonical secret's public", &x25519_public(&nc_secret), nc.get("secret_public").s());
    let h = p.get("hmac_sha256_rfc4231_2");
    k.eq("rfc4231 hmac", &hmac(h.get("key_text").s().as_bytes(), &[h.get("data_text").s().as_bytes()]), h.get("mac").s());
    let hk = p.get("hkdf_sha256_rfc5869_a1");
    let mut okm = vec![0u8; hk.get("length").n() as usize];
    hkdf(&bytes(hk.get("ikm").s()), &bytes(hk.get("salt").s()), &bytes(hk.get("info").s()), &mut okm);
    k.eq("rfc5869 hkdf", &okm, hk.get("okm").s());
    // AES-256-GCM's anchor, through the sealer's own record: a record is u32be(L) || ciphertext || tag
    let g = p.get("aes256gcm_gcm_spec_test_case_16");
    {
        let gkey = Secret32::new(b32(g.get("key").s()));
        let iv = bytes(g.get("iv").s());
        let gaad = bytes(g.get("aad").s());
        let sealed = aead_for_anchor(&gkey, &iv, &gaad, &bytes(g.get("plaintext").s()));
        k.eq("gcm ciphertext", &sealed[..sealed.len() - TAG_LEN], g.get("ciphertext").s());
        k.eq("gcm tag", &sealed[sealed.len() - TAG_LEN..], g.get("tag").s());
    }

    // names, as the wire takes them and as the Kindle's reader decodes JSON strings
    for n in v.get("names").a() {
        let want = n.get("expect").s() == "ok";
        k.ok(&format!("name {}: {}", n.get("why").s(), n.get("expect").s()), name_ok(&bytes(n.get("utf8").s())) == want);
    }
    for n in v.get("json_names").a() {
        let want = n.get("expect").s() == "ok";
        let got = json_string_literal(n.get("literal").s()).is_some_and(|s| name_ok(s.as_bytes()));
        k.ok(&format!("json name {}: {}", n.get("why").s(), n.get("expect").s()), got == want);
        // and inside a message, as P1 carries a name
        let msg = format!("{{\"name\":{}}}", n.get("literal").s());
        let in_msg = json_object(msg.as_bytes()).is_some_and(|o| o.str("name").is_some_and(|s| name_ok(s.as_bytes())));
        k.ok(&format!("json name in a message {}: {}", n.get("why").s(), n.get("expect").s()), in_msg == want);
    }
    let nums = v.get("numbers").a();
    k.ok("a number under 100000 is among the vectors", nums.iter().any(|x| x.get("number").s() < "100000"));
    for x in nums {
        k.text("number", &format!("{:06}", pair_number(&b32(x.get("transcript_hash").s()))), x.get("number").s());
    }

    // pairing
    let pr = v.get("pairing");
    let i = pr.get("inputs");
    let d = pr.get("derived");
    k.ok("pairing version", i.get("version").n() == VERSION as i64);
    let sk_k = b32(i.get("kindle_secret").s());
    let sk_c = b32(i.get("computer_secret").s());
    let n_k = b32(i.get("kindle_random").s());
    let n_c = b32(i.get("computer_random").s());
    let id_k = b16(i.get("kindle_id").s());
    let id_c = b16(i.get("computer_id").s());
    let name_k = i.get("kindle_name").s().as_bytes().to_vec();
    let name_c = i.get("computer_name").s().as_bytes().to_vec();
    k.ok("kindle name passes section 3", name_ok(&name_k));
    k.ok("computer name passes section 3", name_ok(&name_c));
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
    k.text("number", &format!("{:06}", pair_number(&th)), d.get("number").s());
    let dh_k = x25519(&sk_k, &pk_c).expect("not low order");
    let dh_c = x25519(&sk_c, &pk_k).expect("not low order");
    k.ok("both sides' shared secrets agree", same(dh_k.bytes(), dh_c.bytes()));
    k.eq("shared", dh_k.bytes(), d.get("shared").s());
    let keys = pair_keys(&dh_k, &th);
    k.eq("pair confirm key", keys.confirm_key.bytes(), d.get("confirm_key").s());
    k.eq("link key", keys.link_key.bytes(), d.get("link_key").s());
    k.eq("peer id", &keys.peer_id, d.get("peer_id").s());
    k.eq("computer confirm mac", &keys.mac_c, d.get("computer_confirm_mac").s());
    k.eq("kindle confirm mac", &keys.mac_k, d.get("kindle_confirm_mac").s());
    let nfd = pr.get("nfd_variant");
    let name_nfd = bytes(nfd.get("computer_name_utf8").s());
    k.ok("the NFD name is a valid name too", name_ok(&name_nfd));
    let t_nfd = pair_transcript(&PairInputs { id_k: &id_k, name_k: &name_k, id_c: &id_c, name_c: &name_nfd, pk_k: &pk_k, pk_c: &pk_c, n_k: &n_k, n_c: &n_c });
    let th_nfd = sha256(&[&t_nfd]);
    k.eq("nfd transcript hash", &th_nfd, nfd.get("transcript_hash").s());
    k.text("nfd number", &format!("{:06}", pair_number(&th_nfd)), nfd.get("number").s());
    let m = pr.get("messages");
    let ps = i.get("pairing_session").s();
    k.text("begin_request id", m.get("begin_request").get("id").s(), &hex(&id_c));
    k.text("begin_request name", m.get("begin_request").get("name").s(), i.get("computer_name").s());
    k.text("begin_request pub", m.get("begin_request").get("pub").s(), &hex(&pk_c));
    k.text("begin_request commit", m.get("begin_request").get("commit").s(), &hex(&cm));
    k.text("begin_response ps", m.get("begin_response").get("ps").s(), ps);
    k.text("begin_response id", m.get("begin_response").get("id").s(), &hex(&id_k));
    k.text("begin_response name", m.get("begin_response").get("name").s(), i.get("kindle_name").s());
    k.text("begin_response pub", m.get("begin_response").get("pub").s(), &hex(&pk_k));
    k.text("begin_response random", m.get("begin_response").get("random").s(), &hex(&n_k));
    k.text("reveal_request random", m.get("reveal_request").get("random").s(), &hex(&n_c));
    k.text("confirm_request mac", m.get("confirm_request").get("mac").s(), &hex(&keys.mac_c));
    k.text("status_response_done mac", m.get("status_response_done").get("mac").s(), &hex(&keys.mac_k));
    k.ok("a wrong reveal fails the commit", !same(&commit(&pk_c, &n_k), &cm));

    // session
    let se = v.get("session");
    let si = se.get("inputs");
    let sd = se.get("derived");
    let ltk = b32(si.get("link_key").s());
    let peer = b16(si.get("peer_id").s());
    k.eq("session link key is the pairing's", &ltk, &hex(keys.link_key.bytes()));
    k.eq("session peer id is the pairing's", &peer, &hex(&keys.peer_id));
    let nc_r = b32(si.get("computer_random").s());
    let ns_r = b32(si.get("kindle_random").s());
    let ec_s = b32(si.get("computer_ephemeral_secret").s());
    let ek_s = b32(si.get("kindle_ephemeral_secret").s());
    let (e_c, e_k) = (x25519_public(&ec_s), x25519_public(&ek_s));
    k.eq("computer ephemeral public", &e_c, sd.get("computer_ephemeral_public").s());
    k.eq("kindle ephemeral public", &e_k, sd.get("kindle_ephemeral_public").s());
    let k_start = start_key(&ltk, &peer);
    k.eq("start key", k_start.bytes(), sd.get("start_key").s());
    let tag = start_tag(k_start.bytes(), &nc_r, &e_c);
    k.eq("start tag", &tag, sd.get("start_tag").s());
    let other = si.get("other_peer");
    let (o_ltk, o_peer) = (b32(other.get("link_key").s()), b16(other.get("peer_id").s()));
    let o_tag = start_tag(start_key(&o_ltk, &o_peer).bytes(), &nc_r, &e_c);
    k.eq("other peer start tag", &o_tag, sd.get("other_peer_start_tag").s());
    k.ok("the start tag finds its own peer and no other", same(&tag, &b16(se.get("messages").get("start_request").get("tag").s())) && !same(&o_tag, &tag));
    let ts = session_transcript(&peer, &nc_r, &ns_r, &e_c, &e_k);
    k.eq("session transcript", &ts, sd.get("transcript").s());
    let ths = sha256(&[&ts]);
    k.eq("session transcript hash", &ths, sd.get("transcript_hash").s());
    let dh_e = x25519(&ek_s, &e_c).expect("not low order");
    k.ok("both sides' ephemeral secrets agree", same(dh_e.bytes(), x25519(&ec_s, &e_k).expect("not low order").bytes()));
    k.eq("ephemeral shared", dh_e.bytes(), sd.get("ephemeral_shared").s());
    k.eq("session ikm", &session_ikm(&ltk, &dh_e), sd.get("session_ikm").s());
    let s = session_keys(&ltk, &dh_e, &ths);
    k.eq("session id", &s.sid, sd.get("session_id").s());
    k.eq("computer to kindle key", s.c2k.bytes(), sd.get("computer_to_kindle").s());
    k.eq("kindle to computer key", s.k2c.bytes(), sd.get("kindle_to_computer").s());
    k.eq("session confirm key", s.confirm_key.bytes(), sd.get("confirm_key").s());
    k.eq("kindle session mac", &s.mac_k, sd.get("kindle_mac").s());
    k.eq("computer session mac", &s.mac_c, sd.get("computer_mac").s());
    let sm = se.get("messages");
    k.text("start_response sid", sm.get("start_response").get("sid").s(), &hex(&s.sid));
    k.text("start_response mac", sm.get("start_response").get("mac").s(), &hex(&s.mac_k));
    k.text("confirm_request mac", sm.get("confirm_request").get("mac").s(), &hex(&s.mac_c));

    // the counter window
    let mut w = Window::default();
    for (step, c) in v.get("counter_window").a().iter().enumerate() {
        let n = c.get("n").n();
        let accept = u32::try_from(n).is_ok_and(|n| w.check(n));
        if accept {
            w.mark(n as u32);
        }
        k.text(&format!("counter window step {step} (n = {n})"), if accept { "accept" } else { "refuse" }, c.get("expect").s());
    }

    // bodies: sealed with the app's sealer, opened with the app's opener (whole, and a byte at a time)
    for body_v in v.get("bodies").a() {
        let name = body_v.get("name").s();
        let key = if body_v.get("key").s() == "computer_to_kindle" { &s.c2k } else { &s.k2c };
        let request = body_v.get("kind").s() == "request";
        let dir = body_v.get("direction").n() as u8;
        let n = body_v.get("counter").n() as u32;
        let route = body_v.get("route").s();
        let plain_of = |r: &J| if r.has("plaintext") { bytes(r.get("plaintext").s()) } else { pattern(r.get("plaintext_pattern").get("length").n() as usize) };
        let opener = |key: &Secret32| LinkOpener::with_direction(key, dir, n, route, request);
        let body = if body_v.has("body") {
            bytes(body_v.get("body").s())
        } else {
            // sealed here with the sealer of its direction (the body's own key, counter and route)
            let mut sealer = if dir == DIR_REQUEST { LinkSealer::request(key, n, route) } else { LinkSealer::answer(key, n, route, u64::MAX) };
            let mut out = Vec::new();
            let recs = body_v.get("records").a();
            for r in recs {
                if r.get("last").b() {
                    sealer.last(&plain_of(r), &mut out);
                } else {
                    sealer.record(&plain_of(r), &mut out);
                }
            }
            out
        };
        if body_v.has("body_sha256") {
            k.ok(&format!("{name}: body length"), body.len() as i64 == body_v.get("body_length").n());
            k.eq(&format!("{name}: body sha256"), &sha256(&[&body]), body_v.get("body_sha256").s());
        }
        let expect = body_v.get("expect").s();
        let whole = open_body(opener(key), &body);
        // the same body fed a byte at a time, one record per call, then its end
        let trickled = {
            let mut o = opener(key);
            let mut plain = Vec::new();
            let mut r = Ok(Opened::More);
            for b in &body {
                r = o.feed(std::slice::from_ref(b), &mut plain, 1);
                if r.is_err() {
                    break;
                }
            }
            match r {
                Err(e) => Err(e),
                Ok(_) => o.end().map(|_| plain),
            }
        };
        k.ok(&format!("{name}: whole and trickled agree"), whole == trickled);
        match (whole, expect) {
            (Ok(plain), "ok") => {
                k.ok(&format!("{name}: direction byte"), dir == if request { DIR_REQUEST } else { DIR_ANSWER });
                k.eq(&format!("{name}: aad"), &aad(route.as_bytes()), body_v.get("aad").s());
                let recs = body_v.get("records").a();
                let joined: Vec<u8> = recs.iter().flat_map(|r| plain_of(r)).collect();
                k.ok(&format!("{name}: plaintext"), plain == joined);
                let mut sealer = if dir == DIR_REQUEST { LinkSealer::request(key, n, route) } else { LinkSealer::answer(key, n, route, u64::MAX) };
                for (ri, r) in recs.iter().enumerate() {
                    let last = r.get("last").b();
                    k.ok(&format!("{name}: record {ri} last flag"), last == (ri + 1 == recs.len()));
                    k.eq(&format!("{name}: record {ri} nonce"), &nonce(dir, last, n, ri as u32), r.get("nonce").s());
                    let mut rec = Vec::new();
                    if last {
                        sealer.last(&plain_of(r), &mut rec);
                    } else {
                        sealer.record(&plain_of(r), &mut rec);
                    }
                    if r.has("record") {
                        k.eq(&format!("{name}: record {ri} sealed"), &rec, r.get("record").s());
                    } else {
                        k.eq(&format!("{name}: record {ri} sealed sha256"), &sha256(&[&rec]), r.get("record_sha256").s());
                    }
                }
                if request {
                    k.ok(&format!("{name}: head padded to a multiple of 256"), plain_of(&recs[0]).len() % HEAD_PAD == 0);
                    k.ok(&format!("{name}: wire length"), body.len() as u64 == request_wire_len(plain_of(&recs[0]).len(), (joined.len() - plain_of(&recs[0]).len()) as u64));
                }
            }
            (Err(e), want) => k.text(&format!("{name}: refused as"), e.name(), want),
            (Ok(_), want) => k.text(&format!("{name}: refused as"), "ok", want),
        }
    }

    // finding a paired Kindle
    let f = v.get("find");
    let fi = f.get("inputs");
    let fd = f.get("derived");
    let kf = find_key(&b32(fi.get("link_key").s()), &b16(fi.get("peer_id").s()));
    k.eq("find key", kf.bytes(), fd.get("find_key").s());
    let r = b16(fi.get("random").s());
    let ptag = find_tag(kf.bytes(), &r);
    k.eq("probe tag", &ptag, fd.get("probe_tag").s());
    let probe = find_datagram(&r, &ptag);
    k.text("probe", &String::from_utf8_lossy(&probe), fd.get("probe").s());
    k.ok("the probe reads back", find_parse(fd.get("probe").s().as_bytes()) == Some((r, ptag)));
    let port = fi.get("port").n() as u16;
    let atag = here_tag(kf.bytes(), &r, port);
    k.eq("answer tag", &atag, fd.get("answer_tag").s());
    let answer = here_datagram(port, &atag);
    k.text("answer", &String::from_utf8_lossy(&answer), fd.get("answer").s());
    k.ok("the answer reads back", here_parse(fd.get("answer").s().as_bytes()) == Some((port, atag)));
    k.ok("the answer is shorter than the probe", answer.len() < probe.len());

    // datagrams
    let dg = v.get("datagrams");
    k.eq("card probe", &card_probe(), dg.get("card_probe").s());
    k.ok("the card probe is one", is_card_probe(&bytes(dg.get("card_probe").s())));
    let ai = dg.get("announcement_inputs");
    let ann = announcement(ai.get("name").s(), ai.get("port").n() as u16);
    k.text("announcement", &String::from_utf8_lossy(&ann), dg.get("announcement").s());
    k.ok("announcement is at most 256 bytes", ann.len() <= 256);
    k.ok("the 2.4 probe is no card probe", !is_card_probe(dg.get("legacy_probe_2_4").s().as_bytes()));
    k.ok("the 2.4 probe is no find probe", find_parse(dg.get("legacy_probe_2_4").s().as_bytes()).is_none());

    eprintln!("test_link_vectors: {} values agree, {} differ", k.passed, k.failed.len());
    assert!(k.failed.is_empty(), "{} vector(s) differ:\n{}", k.failed.len(), k.failed.join("\n"));
    assert!(k.passed > 230, "fewer values checked than the vectors hold: {}", k.passed);
}

/// AES-256-GCM over the anchor's 12-byte IV and its own AAD: the anchor is no link record, so it goes through the
/// crate as the sealer calls it, the result read as ciphertext || tag.
fn aead_for_anchor(key: &Secret32, iv: &[u8], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    use aes_gcm::aead::AeadInOut;
    use aes_gcm::{Aes256Gcm, KeyInit};
    let cipher = Aes256Gcm::new_from_slice(key.bytes()).unwrap();
    let iv: [u8; 12] = iv.try_into().unwrap();
    let mut buf = plain.to_vec();
    let tag = cipher.encrypt_inout_detached(&iv.into(), aad, buf.as_mut_slice().into()).unwrap();
    buf.extend_from_slice(&tag);
    buf
}

/// Sealing and opening, timed on this machine with the app's sealer and opener (records of 65536 bytes): printed
/// for the record. The Kindle's armv7 runs AES and GHASH in software, several times slower; measure there before
/// release (LINK-PROTOCOL.md 12.1).
#[test]
fn sealing_and_opening_speed_is_printed() {
    let key = Secret32::new([0x42; 32]);
    let data = pattern(16 << 20);
    let t = std::time::Instant::now();
    let mut s = LinkSealer::request(&key, 1, "/link/v2/push/body");
    let mut wire = Vec::with_capacity(data.len() + data.len() / 65536 * 20 + 400);
    s.record(&pad_head("{}").unwrap(), &mut wire);
    let (body, tail) = data.split_at(data.len() - 65536);
    s.records(body, &mut wire);
    s.last(tail, &mut wire);
    let seal = t.elapsed();
    let t = std::time::Instant::now();
    let mut o = LinkOpener::request(&key, 1, "/link/v2/push/body");
    let mut plain = Vec::with_capacity(data.len() + 256);
    for chunk in wire.chunks(65552 + 4) {
        o.feed(chunk, &mut plain, 2).expect("opens");
    }
    let open = t.elapsed();
    assert_eq!(o.end(), Ok(()));
    assert_eq!(&plain[256..], &data[..]);
    let mib = data.len() as f64 / (1 << 20) as f64;
    eprintln!(
        "link records, 16 MiB in records of 65536 bytes ({} build): seal {:.1} MiB/s, open {:.1} MiB/s",
        if cfg!(debug_assertions) { "debug" } else { "release" },
        mib / seal.as_secs_f64(),
        mib / open.as_secs_f64()
    );
}

/// A vectors message as JSON text (the request bodies the Kindle's routes take).
fn to_json(j: &J) -> String {
    match j {
        J::Null => "null".into(),
        J::Bool(b) => b.to_string(),
        J::Num(n) => n.to_string(),
        J::Str(s) => {
            let mut out = String::new();
            json_str(&mut out, s);
            out
        }
        J::Arr(v) => format!("[{}]", v.iter().map(to_json).collect::<Vec<_>>().join(",")),
        J::Obj(v) => format!("{{{}}}", v.iter().map(|(k, x)| format!("{}:{}", to_json(&J::Str(k.clone())), to_json(x))).collect::<Vec<_>>().join(",")),
    }
}

/// Whether the Kindle's answer holds exactly the members of the vectors' message, with the same values.
fn same_message(answer: &str, want: &J) -> bool {
    let Some(got) = json_object(answer.as_bytes()) else { return false };
    let J::Obj(members) = want else { return false };
    got.0.len() == members.len()
        && members.iter().all(|(k, v)| match v {
            J::Str(s) => got.str(k) == Some(s.as_str()),
            J::Num(n) => got.int(k, u64::MAX) == Some(*n as u64),
            J::Bool(b) => got.bool(k) == Some(*b),
            _ => false,
        })
}

/// The pairing's and the session's messages, through the Kindle's own state (grimoire::linkstate) with the vectors'
/// randoms drawn in their order: P1's answer, the reveal, the confirm and the status come out as the vectors have
/// them, and so does the session's start answer; the stored pairing's key is the vectors' link key.
#[test]
fn the_pairing_and_session_messages_come_from_the_kindles_state() {
    use grimoire::linkstate::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    let v = parse(VECTORS);
    let (pi, pm) = (v.get("pairing").get("inputs"), v.get("pairing").get("messages"));
    let (si, sm) = (v.get("session").get("inputs"), v.get("session").get("messages"));
    // the randoms the Kindle draws, in its order: the card's secret and random, the pairing session id, then the
    // session's random and ephemeral secret
    let draws: Arc<Mutex<VecDeque<Vec<u8>>>> = Arc::new(Mutex::new(
        [pi.get("kindle_secret"), pi.get("kindle_random"), pi.get("pairing_session"), si.get("kindle_random"), si.get("kindle_ephemeral_secret")].iter().map(|j| bytes(j.s())).collect(),
    ));
    let file: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let (d2, f2) = (draws.clone(), file.clone());
    let mut st = LinkState::new(
        Box::new(move |b: &mut [u8]| {
            let next = d2.lock().unwrap().pop_front().expect("a random the vectors hold");
            assert_eq!(next.len(), b.len(), "the Kindle draws its randoms in the vectors' order");
            b.copy_from_slice(&next);
            true
        }),
        Box::new(move |t: &[u8]| {
            *f2.lock().unwrap() = t.to_vec();
            true
        }),
    );
    st.load(Some(format!("grimoire-link-peers 2\ndevice {}\n", pi.get("kindle_id").s()).as_bytes()));
    st.set_name(pi.get("kindle_name").s());
    st.card_open(1000).expect("the card opens");
    let a = st.pair_begin(to_json(pm.get("begin_request")).as_bytes(), 1000).expect("P1");
    assert!(same_message(&a, pm.get("begin_response")), "P1's answer: {a}");
    let a = st.pair_reveal(to_json(pm.get("reveal_request")).as_bytes(), 1100).expect("P3");
    assert!(same_message(&a, pm.get("reveal_response")), "P3's answer: {a}");
    let card = st.card(1100);
    assert_eq!(card.number.map(|n| n.text().replace(' ', "")), Some(v.get("pairing").get("derived").get("number").s().to_string()));
    assert_eq!(card.computer.as_deref(), Some(pi.get("computer_name").s()));
    let a = st.pair_confirm(to_json(pm.get("confirm_request")).as_bytes(), 1200, 1_765_238_400).expect("P4");
    assert!(same_message(&a, pm.get("confirm_response_waiting")), "P4's answer: {a}");
    assert!(st.card_confirm(2200, 1_765_238_400), "Confirm on the Kindle");
    let a = st.pair_status(to_json(pm.get("status_request")).as_bytes(), 2300).expect("P5");
    assert!(same_message(&a, pm.get("status_response_done")), "P5's answer: {a}");
    // the stored pairing: the vectors' peer id and link key, in the peers file
    let peers = st.peers();
    assert_eq!(peers.len(), 1);
    assert_eq!(hex(&peers[0].id.0), si.get("peer_id").s());
    let text = String::from_utf8(file.lock().unwrap().clone()).unwrap();
    let line = text.lines().find(|l| l.starts_with("peer ")).expect("a peer line");
    assert!(line.contains(si.get("link_key").s()) && line.contains(pi.get("computer_id").s()));
    // the session: its start answer, then the confirm
    let a = st.session_start(to_json(sm.get("start_request")).as_bytes(), 5000).expect("a start");
    assert!(same_message(&a, sm.get("start_response")), "the start's answer: {a}");
    let a = st.session_confirm(to_json(sm.get("confirm_request")).as_bytes(), 5100, 1_765_238_500).expect("a confirm");
    assert!(same_message(&a, sm.get("confirm_response")), "the confirm's answer: {a}");
    assert!(st.any_session() && draws.lock().unwrap().is_empty());
}

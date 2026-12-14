// Reproduces docs/link-protocol/vectors.json with Node's built-in crypto only (LINK-PROTOCOL.md, grimoire-link/2).
//
//   node docs/link-protocol/check-vectors.mjs [vectors.json]     recompute every value and compare
//   node docs/link-protocol/check-vectors.mjs generate > vectors.json   write the file from the fixed inputs below
//
// Each function below is one formula of the spec, named as the spec names it. The primitives are the ones
// Electron's crypto (BoringSSL) also has: X25519, SHA-256, HMAC-SHA256, HKDF-SHA256 and AES-256-GCM through
// createCipheriv. The AES-GCM anchor is also run through WebCrypto as a cross-check.

import crypto from 'node:crypto';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const VERSION = 2;
const DIR_C2K = 1;
const DIR_K2C = 2;
const RECORD_MAX = 65536;
const TAG = 16;
const REQUEST_HEAD_MAX = 1024;
const ANSWER_HEAD_MAX = 8192;
const HEAD_PAD = 256;
const L = (s) => Buffer.from(`grimoire-link/2 ${s}`, 'latin1');

// ---- primitives (built-ins only) ----

const sha256 = (...parts) => {
  const h = crypto.createHash('sha256');
  for (const p of parts) h.update(p);
  return h.digest();
};
const hmac = (key, ...parts) => {
  const m = crypto.createHmac('sha256', key);
  for (const p of parts) m.update(p);
  return m.digest();
};
// HKDF-SHA256 (RFC 5869): hkdfSync is Extract then Expand.
const hkdf = (ikm, salt, info, len) => Buffer.from(crypto.hkdfSync('sha256', ikm, salt, info, len));

// An X25519 private key from 32 raw bytes (PKCS#8 DER), a public one from 32 raw bytes (JWK).
const PKCS8_X25519 = Buffer.from('302e020100300506032b656e04220420', 'hex');
const privateFromRaw = (raw) => crypto.createPrivateKey({ key: Buffer.concat([PKCS8_X25519, raw]), format: 'der', type: 'pkcs8' });
const publicFromRaw = (raw) => crypto.createPublicKey({ key: { kty: 'OKP', crv: 'X25519', x: raw.toString('base64url') }, format: 'jwk' });
const rawPublic = (key) => Buffer.from(crypto.createPublicKey(key).export({ format: 'jwk' }).x, 'base64url');
// X25519, refusing the all-zero result: OpenSSL and BoringSSL throw for it; the explicit check covers any build
// that would not.
const x25519 = (privateKey, publicRaw) => {
  let shared;
  try {
    shared = crypto.diffieHellman({ privateKey, publicKey: publicFromRaw(publicRaw) });
  } catch (e) {
    return null;
  }
  return shared.equals(Buffer.alloc(32)) ? null : shared;
};
const same = (a, b) => a.length === b.length && crypto.timingSafeEqual(a, b);

// AES-256-GCM: ciphertext || 16-byte tag. setAAD before update; the opened bytes are used only after final()
// checked the tag.
const aeadSeal = (key, nonce, aad, plain) => {
  const c = crypto.createCipheriv('aes-256-gcm', key, nonce, { authTagLength: TAG });
  c.setAAD(aad);
  return Buffer.concat([c.update(plain), c.final(), c.getAuthTag()]);
};
const aeadOpen = (key, nonce, aad, sealed) => {
  if (sealed.length < TAG) return null;
  const d = crypto.createDecipheriv('aes-256-gcm', key, nonce, { authTagLength: TAG });
  d.setAAD(aad);
  d.setAuthTag(sealed.subarray(sealed.length - TAG));
  const out = d.update(sealed.subarray(0, sealed.length - TAG));
  try {
    return Buffer.concat([out, d.final()]);
  } catch (e) {
    out.fill(0);
    return null;
  }
};
const aeadSealWebCrypto = async (key, nonce, aad, plain) => {
  const k = await crypto.webcrypto.subtle.importKey('raw', key, { name: 'AES-GCM' }, false, ['encrypt']);
  return Buffer.from(await crypto.webcrypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: aad, tagLength: 128 }, k, plain));
};

// ---- names (section 3) ----

const REFUSED = [
  [0x0000, 0x001f], [0x007f, 0x009f], [0x00ad, 0x00ad], [0x0600, 0x0605], [0x061c, 0x061c], [0x06dd, 0x06dd],
  [0x070f, 0x070f], [0x0890, 0x0891], [0x08e2, 0x08e2], [0x180e, 0x180e], [0x200b, 0x200b], [0x200e, 0x200f],
  [0x2028, 0x202e], [0x2060, 0x2064], [0x2066, 0x206f], [0xfeff, 0xfeff], [0xfff9, 0xfffb], [0x110bd, 0x110bd],
  [0x110cd, 0x110cd], [0x13430, 0x1343f], [0x1bca0, 0x1bca3], [0x1d173, 0x1d17a], [0xe0001, 0xe0001],
  [0xe0020, 0xe007f],
];
const EDGE = [[0x0020, 0x0020], [0x00a0, 0x00a0], [0x1680, 0x1680], [0x2000, 0x200a], [0x200c, 0x200d], [0x202f, 0x202f], [0x205f, 0x205f], [0x3000, 0x3000]];
const inRanges = (cp, ranges) => ranges.some(([a, b]) => cp >= a && cp <= b);
// A name on the wire, as bytes: valid UTF-8, 1 to 64 scalars, at most 128 bytes, no refused scalar, no edge scalar
// at either end.
const nameOk = (bytes) => {
  if (bytes.length < 1 || bytes.length > 128) return false;
  let text;
  try {
    text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch (e) {
    return false;
  }
  const cps = Array.from(text, (c) => c.codePointAt(0));
  if (cps.length < 1 || cps.length > 64) return false;
  if (cps.some((cp) => inRanges(cp, REFUSED))) return false;
  return !inRanges(cps[0], EDGE) && !inRanges(cps[cps.length - 1], EDGE);
};
// A JSON string literal as the computer reads one (JSON.parse), then the rule that its decoded text must be
// well formed: an escape that decodes to a lone surrogate is refused.
const jsonNameOk = (literal) => {
  let s;
  try {
    s = JSON.parse(literal);
  } catch (e) {
    return false;
  }
  return typeof s === 'string' && s.isWellFormed() && nameOk(Buffer.from(s, 'utf8'));
};

// ---- the protocol's formulas ----

const lp = (x) => {
  if (x.length > 0xffff) throw new Error('field too long');
  const n = Buffer.alloc(2);
  n.writeUInt16BE(x.length);
  return Buffer.concat([n, x]);
};

const commitOf = (pkC, nC) => sha256(L('commit'), pkC, nC);

const pairTranscript = (f) =>
  Buffer.concat([L('pair'), Buffer.from([VERSION]), f.idK, f.nameK, f.idC, f.nameC, f.pkK, f.pkC, f.nK, f.nC].map(lp));

const numberOf = (th) => (sha256(L('number'), th).readBigUInt64BE(0) % 1000000n).toString().padStart(6, '0');

const pairKeys = (dh, th) => {
  const confirmKey = hkdf(dh, th, L('pair confirm key'), 32);
  return {
    confirmKey,
    linkKey: hkdf(dh, th, L('link key'), 32),
    peerId: hkdf(dh, th, L('peer id'), 16),
    macC: hmac(confirmKey, L('computer confirms'), th),
    macK: hmac(confirmKey, L('kindle confirms'), th),
  };
};

// K_start = HKDF(LTK, peer_id, L_START_KEY, 32); tag = HMAC(K_start, L_START || nc || E_C)[0..16]
const startKey = (linkKey, peerId) => hkdf(linkKey, peerId, L('start key'), 32);
const startTag = (kStart, nc, eC) => hmac(kStart, L('start'), nc, eC).subarray(0, 16);

const sessionTranscript = (peerId, nc, ns, eC, eK) => Buffer.concat([L('session'), Buffer.from([VERSION]), peerId, nc, ns, eC, eK].map(lp));
const sessionIkm = (linkKey, dhE) => Buffer.concat([linkKey, dhE]);
const sessionKeys = (ikm, ths) => {
  const confirmKey = hkdf(ikm, ths, L('session confirm key'), 32);
  return {
    sid: hkdf(ikm, ths, L('session id'), 16),
    c2k: hkdf(ikm, ths, L('computer to kindle'), 32),
    k2c: hkdf(ikm, ths, L('kindle to computer'), 32),
    confirmKey,
    macK: hmac(confirmKey, L('kindle session'), ths),
    macC: hmac(confirmKey, L('computer session'), ths),
  };
};

const nonceOf = (dir, last, n, i) => {
  const b = Buffer.alloc(12);
  b[0] = dir;
  b[1] = last ? 1 : 0;
  b.writeUInt32BE(n, 4);
  b.writeUInt32BE(i, 8);
  return b;
};
const aadOf = (route) => Buffer.concat([lp(L('record')), lp(Buffer.from(route, 'latin1'))]);

const sealRecord = (key, dir, n, i, last, route, plain) => {
  if (plain.length > RECORD_MAX) throw new Error('record too long');
  const c = aeadSeal(key, nonceOf(dir, last, n, i), aadOf(route), plain);
  const len = Buffer.alloc(4);
  len.writeUInt32BE(c.length);
  return Buffer.concat([len, c]);
};
const sealBody = (key, dir, n, route, plains) => Buffer.concat(plains.map((p, i) => sealRecord(key, dir, n, i, i === plains.length - 1, route, p)));

// A request head: the JSON text, then spaces up to the next multiple of 256 bytes.
const padHead = (json) => {
  const b = Buffer.from(json, 'utf8');
  const to = Math.max(HEAD_PAD, Math.ceil(b.length / HEAD_PAD) * HEAD_PAD);
  return Buffer.concat([b, Buffer.alloc(to - b.length, 0x20)]);
};

// Section 8.4, step by step. kind is 'request' (the Kindle opening) or 'answer' (the computer opening).
const openBody = (key, dir, n, route, body, kind) => {
  const aad = aadOf(route);
  const out = [];
  let at = 0;
  for (let i = 0; ; i++) {
    if (body.length - at < 4) return { error: 'truncated' };
    const len = body.readUInt32BE(at);
    if (len < TAG || len > RECORD_MAX + TAG) return { error: 'length' };
    if (i === 0 && len > (kind === 'request' ? REQUEST_HEAD_MAX : ANSWER_HEAD_MAX) + TAG) return { error: 'length' };
    if (len === TAG && (kind === 'request' || i === 0)) return { error: 'length' };
    if (body.length - at - 4 < len) return { error: 'truncated' };
    const sealed = body.subarray(at + 4, at + 4 + len);
    const end = at + 4 + len;
    let p = aeadOpen(key, nonceOf(dir, false, n, i), aad, sealed);
    if (p) {
      if (len === TAG) return { error: 'length' };
      if (kind === 'request' && i >= 1 && len !== RECORD_MAX + TAG) return { error: 'length' };
      if (i + 1 >= 0xffffffff) return { error: 'length' };
      out.push(p);
      at = end;
      continue;
    }
    p = aeadOpen(key, nonceOf(dir, true, n, i), aad, sealed);
    if (p) {
      out.push(p);
      return end === body.length ? { plains: out } : { error: 'trailing' };
    }
    return { error: 'tag' };
  }
};

// Section 8.2: the counter window. check() is pure; mark() runs only after record 0 authenticated.
const windowNew = () => ({ hi: 0, bits: 0n });
const windowCheck = (w, n) => {
  if (!Number.isInteger(n) || n < 1 || n > 0xffffffff) return false;
  if (n > w.hi) return true;
  const d = w.hi - n;
  if (d >= 64) return false;
  return ((w.bits >> BigInt(d)) & 1n) === 0n;
};
const windowMark = (w, n) => {
  if (n > w.hi) {
    const shift = n - w.hi;
    w.bits = shift >= 64 ? 0n : (w.bits << BigInt(shift)) & 0xffffffffffffffffn;
    w.bits |= 1n;
    w.hi = n;
  } else {
    w.bits |= 1n << BigInt(w.hi - n);
  }
};

const findKey = (linkKey, peerId) => hkdf(linkKey, peerId, L('find key'), 32);
const findProbe = (kf, r) => {
  const tag = hmac(kf, L('find'), r).subarray(0, 16);
  return { tag, datagram: `GRIMOIRE-LINK-FIND/2 ${r.toString('hex')} ${tag.toString('hex')}` };
};
const findAnswer = (kf, r, port) => {
  const p = Buffer.alloc(2);
  p.writeUInt16BE(port);
  const tag = hmac(kf, L('here'), r, p).subarray(0, 16);
  return { tag, datagram: `GRIMOIRE-LINK-HERE/2 ${port} ${tag.toString('hex')}` };
};
const cardProbe = () => Buffer.concat([Buffer.from('GRIMOIRE-LINK-PROBE/2', 'latin1'), Buffer.alloc(256 - 21, 0x20)]);
const announcement = (name, port) => `GRIMOIRE-LINK-CARD/2 ${JSON.stringify({ v: VERSION, name, port })}`;

// ---- the fixed inputs and the generated file ----

const seed = (what) => sha256(Buffer.from(`grimoire-link/2 test vector: ${what}`, 'utf8'));
const hex = (b) => Buffer.from(b).toString('hex');
const pattern = (len) => {
  const b = Buffer.alloc(len);
  for (let i = 0; i < len; i++) b[i] = i % 251;
  return b;
};

const LOW_ORDER = [
  '0000000000000000000000000000000000000000000000000000000000000000',
  '0100000000000000000000000000000000000000000000000000000000000000',
  'e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800',
  '5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157',
  'ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
  'edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
  'eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f',
  '0000000000000000000000000000000000000000000000000000000000000080',
  '0100000000000000000000000000000000000000000000000000000000000080',
  'e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b880',
  '5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f11d7',
  'ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
  'edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
  'eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
];

const NAMES = [
  ['Kindle Scribe', 'ok', 'plain ASCII'],
  ['Lucía’s MacBook', 'ok', 'NFC, with a right single quotation mark'],
  ['Lucía’s MacBook', 'ok', 'NFD: valid, but other bytes and so another number'],
  ['\u{1F469}‍\u{1F4BB} desk', 'ok', 'U+200D inside an emoji sequence'],
  ['می‌خواهم', 'ok', 'U+200C between letters'],
  ['a'.repeat(64), 'ok', '64 scalars'],
  ['\u{1F4D3}'.repeat(32), 'ok', '128 bytes'],
  ['', 'refused', 'empty'],
  ['a'.repeat(65), 'refused', '65 scalars'],
  ['€'.repeat(43), 'refused', '129 bytes'],
  [' Kindle', 'refused', 'white space at the start'],
  ['Kindle ', 'refused', 'white space at the end'],
  ['Kindle ', 'refused', 'no-break space at the end'],
  ['　Kindle', 'refused', 'ideographic space at the start'],
  ['‍Kindle', 'refused', 'a joiner at the start'],
  ['Kindle‌', 'refused', 'a non-joiner at the end'],
  ['Kin\tdle', 'refused', 'a control character'],
  ['Kindle\u007F', 'refused', 'DEL'],
  ['Kin\u0085dle', 'refused', 'a C1 control'],
  ['Kin dle', 'refused', 'U+2028'],
  ['Kin dle', 'refused', 'U+2029'],
  ['Kin‮dle', 'refused', 'a bidirectional override'],
  ['Kin⁦dle', 'refused', 'a bidirectional isolate'],
  ['Kin​dle', 'refused', 'U+200B'],
  ['Kin­dle', 'refused', 'a soft hyphen'],
  ['﻿Kindle', 'refused', 'U+FEFF'],
  ['Kindle\u{E0041}', 'refused', 'a tag character'],
  ['Kin⁠dle', 'refused', 'U+2060'],
];
const RAW_NAMES = [
  ['ff', 'refused', 'not UTF-8'],
  ['c0af', 'refused', 'an overlong encoding'],
  ['eda080', 'refused', 'a surrogate encoded in UTF-8'],
  ['4b696e646c65e2', 'refused', 'cut inside a scalar'],
];
const JSON_NAMES = [
  ['"Kindle \\"S\\" \\\\ 2"', 'ok', 'escaped quote and backslash: the name is the decoded text'],
  ['"\\ud83d\\ude00 desk"', 'ok', 'a surrogate pair escape'],
  ['"\\ud800 desk"', 'refused', 'an escape that decodes to a lone surrogate'],
  ['"desk \\udc00"', 'refused', 'an escape that decodes to a lone low surrogate'],
];

function generate() {
  const o = {
    about: 'Test vectors for docs/LINK-PROTOCOL.md (grimoire-link/2). Values are lowercase hex unless named otherwise. check-vectors.mjs (Node built-ins only) writes this file and checks it; rust-check (the Kindle side\'s crates) and docs/link-protocol/js/test.mjs (the computer\'s module) recompute every value from the inputs and compare.',
    protocol: 'grimoire-link/2',
  };

  const lowSecret = '77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a';
  const ncSecret = seed('non-canonical secret');
  const ncPub = 'f6ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f';
  o.primitives = {
    x25519_rfc7748_6_1: {
      alice_secret: '77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a',
      alice_public: '8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a',
      bob_secret: '5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb',
      bob_public: 'de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f',
      shared: '4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742',
    },
    x25519_low_order: { secret: lowSecret, publics_refused: LOW_ORDER },
    x25519_non_canonical: {
      about: 'u = 9 + p: not reduced, but a valid point (the base point). Accepted, and its raw bytes are what a transcript hashes.',
      secret: hex(ncSecret),
      public: ncPub,
      shared: hex(x25519(privateFromRaw(ncSecret), Buffer.from(ncPub, 'hex'))),
      secret_public: hex(rawPublic(privateFromRaw(ncSecret))),
    },
    hmac_sha256_rfc4231_2: { key_text: 'Jefe', data_text: 'what do ya want for nothing?', mac: '5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843' },
    hkdf_sha256_rfc5869_a1: {
      ikm: '0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b',
      salt: '000102030405060708090a0b0c',
      info: 'f0f1f2f3f4f5f6f7f8f9',
      length: 42,
      okm: '3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865',
    },
    aes256gcm_gcm_spec_test_case_16: {
      key: 'feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308',
      iv: 'cafebabefacedbaddecaf888',
      aad: 'feedfacedeadbeeffeedfacedeadbeefabaddad2',
      plaintext: 'd9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39',
      ciphertext: '522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662',
      tag: '76fc6ece0f4e1768cddf8853bb2d551b',
    },
  };

  o.names = [
    ...NAMES.map(([s, expect, why]) => ({ utf8: hex(Buffer.from(s, 'utf8')), expect, why })),
    ...RAW_NAMES.map(([h, expect, why]) => ({ utf8: h, expect, why })),
  ];
  for (const n of o.names) if (nameOk(Buffer.from(n.utf8, 'hex')) !== (n.expect === 'ok')) throw new Error(`name rule disagrees: ${n.why}`);
  o.json_names = JSON_NAMES.map(([literal, expect, why]) => ({ literal, expect, why }));
  for (const n of o.json_names) if (jsonNameOk(n.literal) !== (n.expect === 'ok')) throw new Error(`json name rule disagrees: ${n.why}`);

  // Numbers: one under 100000 pins the zero padding.
  const big = [];
  let small = null;
  for (let k = 0; big.length < 3 || !small; k++) {
    const th = seed(`number ${k}`);
    const num = numberOf(th);
    if (num < '100000') small = small || { transcript_hash: hex(th), number: num };
    else if (big.length < 3) big.push({ transcript_hash: hex(th), number: num });
  }
  o.numbers = [...big, small];

  // Pairing.
  const skK = seed('kindle pairing secret');
  const skC = seed('computer pairing secret');
  const nK = seed('kindle pairing random');
  const nC = seed('computer pairing random');
  const idK = seed('kindle device id').subarray(0, 16);
  const idC = seed('computer device id').subarray(0, 16);
  const nameK = 'Kindle Scribe';
  const nameC = 'Lucía’s MacBook';
  const ps = seed('pairing session').subarray(0, 16);
  const pkK = rawPublic(privateFromRaw(skK));
  const pkC = rawPublic(privateFromRaw(skC));
  const commit = commitOf(pkC, nC);
  const t = pairTranscript({ idK, nameK: Buffer.from(nameK), idC, nameC: Buffer.from(nameC), pkK, pkC, nK, nC });
  const th = sha256(t);
  const dh = x25519(privateFromRaw(skK), pkC);
  const pk = pairKeys(dh, th);
  const nameCnfd = nameC.normalize('NFD');
  const tNfd = pairTranscript({ idK, nameK: Buffer.from(nameK), idC, nameC: Buffer.from(nameCnfd), pkK, pkC, nK, nC });
  o.pairing = {
    inputs: {
      version: VERSION,
      kindle_secret: hex(skK),
      computer_secret: hex(skC),
      kindle_random: hex(nK),
      computer_random: hex(nC),
      kindle_id: hex(idK),
      computer_id: hex(idC),
      kindle_name: nameK,
      computer_name: nameC,
      pairing_session: hex(ps),
    },
    derived: {
      kindle_public: hex(pkK),
      computer_public: hex(pkC),
      commit: hex(commit),
      transcript: hex(t),
      transcript_hash: hex(th),
      number: numberOf(th),
      shared: hex(dh),
      confirm_key: hex(pk.confirmKey),
      link_key: hex(pk.linkKey),
      peer_id: hex(pk.peerId),
      computer_confirm_mac: hex(pk.macC),
      kindle_confirm_mac: hex(pk.macK),
    },
    nfd_variant: {
      about: 'The same pairing with the computer name in NFD: other bytes, so another transcript and number. Receivers never normalise.',
      computer_name_utf8: hex(Buffer.from(nameCnfd, 'utf8')),
      transcript_hash: hex(sha256(tNfd)),
      number: numberOf(sha256(tNfd)),
    },
    messages: {
      begin_request: { v: VERSION, id: hex(idC), name: nameC, pub: hex(pkC), commit: hex(commit) },
      begin_response: { v: VERSION, ps: hex(ps), id: hex(idK), name: nameK, pub: hex(pkK), random: hex(nK) },
      reveal_request: { ps: hex(ps), random: hex(nC) },
      reveal_response: { state: 'compare' },
      confirm_request: { ps: hex(ps), mac: hex(pk.macC) },
      confirm_response_waiting: { state: 'waiting' },
      status_request: { ps: hex(ps) },
      status_response_done: { state: 'done', mac: hex(pk.macK) },
    },
  };

  // Session.
  const nc = seed('session computer random');
  const ns = seed('session kindle random');
  const ecS = seed('session computer ephemeral secret');
  const ekS = seed('session kindle ephemeral secret');
  const eC = rawPublic(privateFromRaw(ecS));
  const eK = rawPublic(privateFromRaw(ekS));
  const kStart = startKey(pk.linkKey, pk.peerId);
  const tag = startTag(kStart, nc, eC);
  const ts = sessionTranscript(pk.peerId, nc, ns, eC, eK);
  const ths = sha256(ts);
  const dhE = x25519(privateFromRaw(ekS), eC);
  const ikm = sessionIkm(pk.linkKey, dhE);
  const sk = sessionKeys(ikm, ths);
  // A second paired computer, for the Kindle's search over its peers' start keys.
  const otherLtk = seed('another computer link key');
  const otherPeer = seed('another computer peer id').subarray(0, 16);
  o.session = {
    inputs: {
      link_key: hex(pk.linkKey),
      peer_id: hex(pk.peerId),
      computer_random: hex(nc),
      kindle_random: hex(ns),
      computer_ephemeral_secret: hex(ecS),
      kindle_ephemeral_secret: hex(ekS),
      other_peer: { link_key: hex(otherLtk), peer_id: hex(otherPeer) },
    },
    derived: {
      start_key: hex(kStart),
      start_tag: hex(tag),
      other_peer_start_tag: hex(startTag(startKey(otherLtk, otherPeer), nc, eC)),
      computer_ephemeral_public: hex(eC),
      kindle_ephemeral_public: hex(eK),
      transcript: hex(ts),
      transcript_hash: hex(ths),
      ephemeral_shared: hex(dhE),
      session_ikm: hex(ikm),
      session_id: hex(sk.sid),
      computer_to_kindle: hex(sk.c2k),
      kindle_to_computer: hex(sk.k2c),
      confirm_key: hex(sk.confirmKey),
      kindle_mac: hex(sk.macK),
      computer_mac: hex(sk.macC),
    },
    messages: {
      start_request: { v: VERSION, random: hex(nc), pub: hex(eC), tag: hex(tag) },
      start_response: { v: VERSION, sid: hex(sk.sid), random: hex(ns), pub: hex(eK), mac: hex(sk.macK) },
      confirm_request: { sid: hex(sk.sid), mac: hex(sk.macC) },
      confirm_response: { ok: true },
    },
  };

  // The counter window: each n as if its first record authenticated.
  const seq = [1, 1, 3, 2, 2, 0, 70, 6, 7, 7, 69, 200, 136, 137, 4294967295, 4294967294, 4294967232, 4294967231];
  const w = windowNew();
  o.counter_window = seq.map((n) => {
    const accept = windowCheck(w, n);
    if (accept) windowMark(w, n);
    return { n, expect: accept ? 'accept' : 'refuse' };
  });

  // Bodies.
  o.bodies = [];
  const keyOf = (name) => (name === 'computer_to_kindle' ? sk.c2k : sk.k2c);
  const okCase = (name, kind, counter, route, plains, patterns = {}) => {
    const keyName = kind === 'request' ? 'computer_to_kindle' : 'kindle_to_computer';
    const dir = kind === 'request' ? DIR_C2K : DIR_K2C;
    const key = keyOf(keyName);
    const records = plains.map((p, i) => {
      const last = i === plains.length - 1;
      const rec = sealRecord(key, dir, counter, i, last, route, p);
      const r = { index: i, last, nonce: hex(nonceOf(dir, last, counter, i)) };
      if (patterns[i]) {
        r.plaintext_pattern = { length: p.length, byte: 'i mod 251' };
        r.record_sha256 = hex(sha256(rec));
      } else {
        r.plaintext = hex(p);
        r.record = hex(rec);
      }
      return r;
    });
    const body = sealBody(key, dir, counter, route, plains);
    const c = { name, kind, key: keyName, direction: dir, counter, route, aad: hex(aadOf(route)), records };
    if (Object.keys(patterns).length) {
      c.body_length = body.length;
      c.body_sha256 = hex(sha256(body));
    } else c.body = hex(body);
    c.expect = 'ok';
    const got = openBody(key, dir, counter, route, body, kind);
    if (got.error) throw new Error(`${name}: ${got.error}`);
    o.bodies.push(c);
    return body;
  };
  okCase('request, one record (head padded to 256 bytes)', 'request', 1, '/link/v2/library', [padHead('{}')]);
  okCase('answer, one record', 'answer', 1, '/link/v2/library', [Buffer.from('{"ok":false,"error":"not-found"}')]);
  const page = [Buffer.from('{"ok":true,"type":"image/png"}'), Buffer.from('\x89PNG\r\n\x1a\n first data record: any bytes, of any length up to 65536', 'latin1'), Buffer.from('second data record, the last')];
  const pageBody = okCase('answer, three records', 'answer', 7, '/link/v2/page', page);
  okCase('answer, an empty last record', 'answer', 8, '/link/v2/library', [Buffer.from('{"ok":true,"type":"application/json"}'), Buffer.from('{"revision":"r1","notebooks":[],"folders":[]}'), Buffer.alloc(0)]);
  const pushPlains = [padHead('{"transfer":"5d1f0c9a7e6b4f3a8c2d1e0f9a8b7c6d"}'), pattern(65536), Buffer.from('%%EOF\n')];
  okCase('request, a push body: data records of exactly 65536 bytes but the last', 'request', 9, '/link/v2/push/body', pushPlains, { 1: true });

  const fail = (name, kind, keyName, dir, counter, route, body, expect, about) => {
    const got = openBody(keyOf(keyName), dir, counter, route, body, kind);
    if ((got.error || 'ok') !== expect) throw new Error(`${name}: got ${got.error || 'ok'}, want ${expect}`);
    const c = { name, kind, key: keyName, direction: dir, counter, route, body: hex(body), expect };
    if (about) c.about = about;
    o.bodies.push(c);
  };
  const k2c = sk.k2c;
  const r0 = sealRecord(k2c, DIR_K2C, 7, 0, false, '/link/v2/page', page[0]);
  const r1 = sealRecord(k2c, DIR_K2C, 7, 1, false, '/link/v2/page', page[1]);
  const r2 = sealRecord(k2c, DIR_K2C, 7, 2, true, '/link/v2/page', page[2]);
  const flipped = Buffer.from(pageBody);
  flipped[r0.length + 4 + 3] ^= 0x01;
  fail("truncated at a record's edge (the last record dropped)", 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', Buffer.concat([r0, r1]), 'truncated');
  fail('truncated inside the last record', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', pageBody.subarray(0, pageBody.length - 5), 'truncated');
  fail('one bit flipped in the first data record', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', flipped, 'tag');
  fail('the two data records swapped', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', Buffer.concat([r0, r2, r1]), 'tag');
  fail('a byte after the last record', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', Buffer.concat([pageBody, Buffer.from([0])]), 'trailing');
  fail('opened under another route', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/cover', pageBody, 'tag');
  fail('opened under another counter', 'answer', 'kindle_to_computer', DIR_K2C, 8, '/link/v2/page', pageBody, 'tag');
  fail('opened with the request direction byte', 'answer', 'kindle_to_computer', DIR_C2K, 7, '/link/v2/page', pageBody, 'tag');
  fail("opened with the other direction's key", 'answer', 'computer_to_kindle', DIR_K2C, 7, '/link/v2/page', pageBody, 'tag');
  const emptyMid = Buffer.concat([r0, sealRecord(k2c, DIR_K2C, 7, 1, false, '/link/v2/page', Buffer.alloc(0)), sealRecord(k2c, DIR_K2C, 7, 2, true, '/link/v2/page', page[2])]);
  fail('an empty record that is not the last', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', emptyMid, 'length');
  fail('an empty record 0', 'answer', 'kindle_to_computer', DIR_K2C, 7, '/link/v2/page', sealRecord(k2c, DIR_K2C, 7, 0, true, '/link/v2/page', Buffer.alloc(0)), 'length');
  const c2k = sk.c2k;
  const bigHead = Buffer.concat([Buffer.from('{}'), Buffer.alloc(1023, 0x20)]);
  fail('a request whose record 0 is over 1040 bytes', 'request', 'computer_to_kindle', DIR_C2K, 2, '/link/v2/library', sealRecord(c2k, DIR_C2K, 2, 0, true, '/link/v2/library', bigHead), 'length', 'refused before any AEAD attempt');
  const shortData = Buffer.concat([
    sealRecord(c2k, DIR_C2K, 9, 0, false, '/link/v2/push/body', pushPlains[0]),
    sealRecord(c2k, DIR_C2K, 9, 1, false, '/link/v2/push/body', Buffer.from('%PDF-1.7\n')),
    sealRecord(c2k, DIR_C2K, 9, 2, true, '/link/v2/push/body', Buffer.from('%%EOF\n')),
  ]);
  fail('a request data record short of 65536 bytes that is not the last', 'request', 'computer_to_kindle', DIR_C2K, 9, '/link/v2/push/body', shortData, 'length');
  const emptyLastReq = Buffer.concat([
    sealRecord(c2k, DIR_C2K, 3, 0, false, '/link/v2/library', padHead('{}')),
    sealRecord(c2k, DIR_C2K, 3, 1, true, '/link/v2/library', Buffer.alloc(0)),
  ]);
  fail('a request with an empty last record', 'request', 'computer_to_kindle', DIR_C2K, 3, '/link/v2/library', emptyLastReq, 'length', 'refused before any AEAD attempt: requests have no empty records');

  // Find.
  const r = seed('find random').subarray(0, 16);
  const port = 8765;
  const kf = findKey(pk.linkKey, pk.peerId);
  const pp = findProbe(kf, r);
  const aa = findAnswer(kf, r, port);
  o.find = {
    inputs: { link_key: hex(pk.linkKey), peer_id: hex(pk.peerId), random: hex(r), port },
    derived: { find_key: hex(kf), probe_tag: hex(pp.tag), probe: pp.datagram, answer_tag: hex(aa.tag), answer: aa.datagram },
  };

  o.datagrams = {
    card_probe: hex(cardProbe()),
    announcement_inputs: { name: nameK, port },
    announcement: announcement(nameK, port),
    legacy_probe_2_4: 'GRIMOIRE-LINK-PROBE/1',
    legacy_announcement_prefix_2_4: 'GRIMOIRE-LINK/1 ',
  };
  return o;
}

// ---- the check ----

const HEX = /^(?:[0-9a-f]{2})*$/;
const h = (s) => {
  if (typeof s !== 'string' || !HEX.test(s)) throw new Error(`not lowercase hex: ${s}`);
  return Buffer.from(s, 'hex');
};

async function check(v) {
  let passed = 0;
  let failed = 0;
  const eq = (what, got, want) => {
    const g = Buffer.isBuffer(got) ? got.toString('hex') : String(got);
    if (g === String(want)) passed++;
    else {
      failed++;
      console.error(`MISMATCH ${what}\n  got  ${g}\n  want ${want}`);
    }
  };
  const ok = (what, cond) => {
    if (cond) passed++;
    else {
      failed++;
      console.error(`FAILED ${what}`);
    }
  };

  ok('protocol', v.protocol === 'grimoire-link/2');
  const p = v.primitives;
  {
    const x = p.x25519_rfc7748_6_1;
    const a = privateFromRaw(h(x.alice_secret));
    const b = privateFromRaw(h(x.bob_secret));
    eq('rfc7748 alice public', rawPublic(a), x.alice_public);
    eq('rfc7748 bob public', rawPublic(b), x.bob_public);
    eq('rfc7748 shared', x25519(a, h(x.bob_public)), x.shared);
    const lo = p.x25519_low_order;
    ok('fourteen low-order encodings', lo.publics_refused.length === 14);
    for (const pub of lo.publics_refused) ok(`low-order public ${pub} refused`, x25519(privateFromRaw(h(lo.secret)), h(pub)) === null);
    const nc = p.x25519_non_canonical;
    eq('non-canonical public accepted', x25519(privateFromRaw(h(nc.secret)), h(nc.public)), nc.shared);
    eq('non-canonical 9 + p acts as the base point', rawPublic(privateFromRaw(h(nc.secret))), nc.shared);
    eq('non-canonical secret public', rawPublic(privateFromRaw(h(nc.secret))), nc.secret_public);
    const m = p.hmac_sha256_rfc4231_2;
    eq('rfc4231 hmac', hmac(Buffer.from(m.key_text), Buffer.from(m.data_text)), m.mac);
    const k = p.hkdf_sha256_rfc5869_a1;
    eq('rfc5869 hkdf', hkdf(h(k.ikm), h(k.salt), h(k.info), k.length), k.okm);
    const g = p.aes256gcm_gcm_spec_test_case_16;
    const sealed = aeadSeal(h(g.key), h(g.iv), h(g.aad), h(g.plaintext));
    eq('gcm ciphertext', sealed.subarray(0, sealed.length - TAG), g.ciphertext);
    eq('gcm tag', sealed.subarray(sealed.length - TAG), g.tag);
    eq('gcm opens', aeadOpen(h(g.key), h(g.iv), h(g.aad), sealed), g.plaintext);
    const bad = Buffer.from(sealed);
    bad[0] ^= 1;
    ok('gcm refuses a flipped bit', aeadOpen(h(g.key), h(g.iv), h(g.aad), bad) === null);
    eq('gcm through WebCrypto', await aeadSealWebCrypto(h(g.key), h(g.iv), h(g.aad), h(g.plaintext)), g.ciphertext + g.tag);
  }

  for (const n of v.names) ok(`name ${n.why}: ${n.expect}`, nameOk(h(n.utf8)) === (n.expect === 'ok'));
  for (const n of v.json_names) ok(`json name ${n.why}: ${n.expect}`, jsonNameOk(n.literal) === (n.expect === 'ok'));
  ok('a number under 100000 is among the vectors', v.numbers.some((x) => x.number < '100000'));
  for (const x of v.numbers) eq(`number of ${x.transcript_hash.slice(0, 8)}`, numberOf(h(x.transcript_hash)), x.number);

  const pr = v.pairing;
  const i = pr.inputs;
  const d = pr.derived;
  ok('pairing version', i.version === VERSION);
  const skK = privateFromRaw(h(i.kindle_secret));
  const skC = privateFromRaw(h(i.computer_secret));
  const pkK = rawPublic(skK);
  const pkC = rawPublic(skC);
  eq('kindle public', pkK, d.kindle_public);
  eq('computer public', pkC, d.computer_public);
  const nK = h(i.kindle_random);
  const nC = h(i.computer_random);
  const commit = commitOf(pkC, nC);
  eq('commit', commit, d.commit);
  ok('kindle name passes section 3', nameOk(Buffer.from(i.kindle_name, 'utf8')));
  ok('computer name passes section 3', nameOk(Buffer.from(i.computer_name, 'utf8')));
  const tf = { idK: h(i.kindle_id), nameK: Buffer.from(i.kindle_name, 'utf8'), idC: h(i.computer_id), nameC: Buffer.from(i.computer_name, 'utf8'), pkK, pkC, nK, nC };
  const t = pairTranscript(tf);
  eq('pair transcript', t, d.transcript);
  const th = sha256(t);
  eq('pair transcript hash', th, d.transcript_hash);
  eq('number', numberOf(th), d.number);
  const dhK = x25519(skK, pkC);
  const dhC = x25519(skC, pkK);
  ok("both sides' shared secrets agree", dhK && dhC && same(dhK, dhC));
  eq('shared', dhK, d.shared);
  const keys = pairKeys(dhC, th);
  eq('pair confirm key', keys.confirmKey, d.confirm_key);
  eq('link key', keys.linkKey, d.link_key);
  eq('peer id', keys.peerId, d.peer_id);
  eq('computer confirm mac', keys.macC, d.computer_confirm_mac);
  eq('kindle confirm mac', keys.macK, d.kindle_confirm_mac);
  const nfd = pr.nfd_variant;
  const tNfd = pairTranscript({ ...tf, nameC: h(nfd.computer_name_utf8) });
  eq('nfd transcript hash', sha256(tNfd), nfd.transcript_hash);
  eq('nfd number', numberOf(sha256(tNfd)), nfd.number);
  ok('nfd and nfc numbers differ', nfd.number !== d.number);
  const m = pr.messages;
  ok('begin_request v', m.begin_request.v === VERSION && m.begin_response.v === VERSION);
  eq('begin_request id', m.begin_request.id, i.computer_id);
  eq('begin_request name', m.begin_request.name, i.computer_name);
  eq('begin_request pub', m.begin_request.pub, pkC.toString('hex'));
  eq('begin_request commit', m.begin_request.commit, commit.toString('hex'));
  eq('begin_response ps', m.begin_response.ps, i.pairing_session);
  eq('begin_response id', m.begin_response.id, i.kindle_id);
  eq('begin_response name', m.begin_response.name, i.kindle_name);
  eq('begin_response pub', m.begin_response.pub, pkK.toString('hex'));
  eq('begin_response random', m.begin_response.random, nK.toString('hex'));
  eq('reveal_request random', m.reveal_request.random, nC.toString('hex'));
  eq('confirm_request mac', m.confirm_request.mac, keys.macC.toString('hex'));
  eq('status_response_done mac', m.status_response_done.mac, keys.macK.toString('hex'));
  ok('the reveal matches the commitment', same(commitOf(h(m.begin_request.pub), h(m.reveal_request.random)), h(m.begin_request.commit)));
  ok('a wrong reveal fails the commitment', !same(commitOf(pkC, nK), commit));
  ok("the Kindle's confirm MAC checks", same(h(m.status_response_done.mac), hmac(keys.confirmKey, L('kindle confirms'), th)));

  const se = v.session;
  const si = se.inputs;
  const sd = se.derived;
  eq("session link key is the pairing's", h(si.link_key), d.link_key);
  eq("session peer id is the pairing's", h(si.peer_id), d.peer_id);
  const ecS = privateFromRaw(h(si.computer_ephemeral_secret));
  const ekS = privateFromRaw(h(si.kindle_ephemeral_secret));
  const eC = rawPublic(ecS);
  const eK = rawPublic(ekS);
  eq('computer ephemeral public', eC, sd.computer_ephemeral_public);
  eq('kindle ephemeral public', eK, sd.kindle_ephemeral_public);
  const kStart = startKey(h(si.link_key), h(si.peer_id));
  eq('start key', kStart, sd.start_key);
  const tag = startTag(kStart, h(si.computer_random), eC);
  eq('start tag', tag, sd.start_tag);
  const otherTag = startTag(startKey(h(si.other_peer.link_key), h(si.other_peer.peer_id)), h(si.computer_random), eC);
  eq('other peer start tag', otherTag, sd.other_peer_start_tag);
  // The Kindle's search: every peer's tag is computed and compared; exactly one matches.
  const matches = [[h(si.link_key), h(si.peer_id)], [h(si.other_peer.link_key), h(si.other_peer.peer_id)]]
    .map(([ltk, pid]) => same(startTag(startKey(ltk, pid), h(se.messages.start_request.random), h(se.messages.start_request.pub)), h(se.messages.start_request.tag)));
  ok('the start tag finds exactly its own peer', matches[0] && !matches[1]);
  const ts = sessionTranscript(h(si.peer_id), h(si.computer_random), h(si.kindle_random), eC, eK);
  eq('session transcript', ts, sd.transcript);
  const ths = sha256(ts);
  eq('session transcript hash', ths, sd.transcript_hash);
  const dhE = x25519(ecS, eK);
  ok("both sides' ephemeral secrets agree", dhE && same(dhE, x25519(ekS, eC)));
  eq('ephemeral shared', dhE, sd.ephemeral_shared);
  const ikm = sessionIkm(h(si.link_key), dhE);
  eq('session ikm', ikm, sd.session_ikm);
  const s = sessionKeys(ikm, ths);
  eq('session id', s.sid, sd.session_id);
  eq('computer to kindle key', s.c2k, sd.computer_to_kindle);
  eq('kindle to computer key', s.k2c, sd.kindle_to_computer);
  eq('session confirm key', s.confirmKey, sd.confirm_key);
  eq('kindle session mac', s.macK, sd.kindle_mac);
  eq('computer session mac', s.macC, sd.computer_mac);
  const sm = se.messages;
  ok('start messages carry no peer id', !('peer' in sm.start_request));
  ok('start v', sm.start_request.v === VERSION && sm.start_response.v === VERSION);
  eq('start_request random', sm.start_request.random, si.computer_random);
  eq('start_request pub', sm.start_request.pub, eC.toString('hex'));
  eq('start_request tag', sm.start_request.tag, tag.toString('hex'));
  eq('start_response pub', sm.start_response.pub, eK.toString('hex'));
  eq('start_response random', sm.start_response.random, si.kindle_random);
  eq('start_response sid', sm.start_response.sid, s.sid.toString('hex'));
  ok("the Kindle's session MAC checks", same(h(sm.start_response.mac), hmac(s.confirmKey, L('kindle session'), ths)));
  eq('start_response mac', sm.start_response.mac, s.macK.toString('hex'));
  eq('confirm_request mac', sm.confirm_request.mac, s.macC.toString('hex'));

  const w = windowNew();
  for (const [k, c] of v.counter_window.entries()) {
    const accept = windowCheck(w, c.n);
    if (accept) windowMark(w, c.n);
    eq(`counter window step ${k} (n = ${c.n})`, accept ? 'accept' : 'refuse', c.expect);
  }

  for (const b of v.bodies) {
    const key = b.key === 'computer_to_kindle' ? s.c2k : s.k2c;
    const plainOf = (r) => (r.plaintext !== undefined ? h(r.plaintext) : pattern(r.plaintext_pattern.length));
    let body;
    if (b.body !== undefined) body = h(b.body);
    else body = Buffer.concat(b.records.map((r) => sealRecord(key, b.direction, b.counter, r.index, r.last, b.route, plainOf(r))));
    if (b.body_sha256 !== undefined) {
      eq(`${b.name}: body length`, body.length, b.body_length);
      eq(`${b.name}: body sha256`, sha256(body), b.body_sha256);
    }
    const got = openBody(key, b.direction, b.counter, b.route, body, b.kind);
    if (b.expect !== 'ok') {
      eq(`${b.name}: refused as`, got.error || 'ok', b.expect);
      continue;
    }
    ok(`${b.name}: opens`, !got.error);
    if (got.error) continue;
    eq(`${b.name}: aad`, aadOf(b.route), b.aad);
    ok(`${b.name}: record count`, got.plains.length === b.records.length);
    for (const [ri, r] of b.records.entries()) {
      ok(`${b.name}: record ${ri} last flag`, r.last === (ri === b.records.length - 1));
      eq(`${b.name}: record ${ri} plaintext`, got.plains[ri], plainOf(r).toString('hex'));
      eq(`${b.name}: record ${ri} nonce`, nonceOf(b.direction, r.last, b.counter, ri), r.nonce);
      const rec = sealRecord(key, b.direction, b.counter, ri, r.last, b.route, plainOf(r));
      if (r.record !== undefined) eq(`${b.name}: record ${ri} sealed`, rec, r.record);
      else eq(`${b.name}: record ${ri} sealed sha256`, sha256(rec), r.record_sha256);
    }
    if (b.kind === 'request') ok(`${b.name}: head padded to a multiple of 256`, got.plains[0].length % HEAD_PAD === 0);
  }

  {
    const f = v.find;
    const kf = findKey(h(f.inputs.link_key), h(f.inputs.peer_id));
    eq('find key', kf, f.derived.find_key);
    const r = h(f.inputs.random);
    const pp = findProbe(kf, r);
    eq('probe tag', pp.tag, f.derived.probe_tag);
    eq('probe', pp.datagram, f.derived.probe);
    const aa = findAnswer(kf, r, f.inputs.port);
    eq('answer tag', aa.tag, f.derived.answer_tag);
    eq('answer', aa.datagram, f.derived.answer);
    ok('the answer is shorter than the probe', aa.datagram.length < pp.datagram.length);
  }
  {
    const g = v.datagrams;
    eq('card probe', cardProbe(), g.card_probe);
    ok('card probe is 256 bytes', h(g.card_probe).length === 256);
    eq('announcement', announcement(g.announcement_inputs.name, g.announcement_inputs.port), g.announcement);
    ok('announcement is at most 256 bytes', Buffer.byteLength(g.announcement) <= 256);
    ok('v2 probe never matches the 2.4 probe prefix', !cardProbe().subarray(0, 21).equals(Buffer.from(g.legacy_probe_2_4)));
  }
  return { passed, failed };
}

if (process.argv[2] === 'generate') {
  const v = generate();
  const { failed } = await check(v);
  if (failed) {
    console.error(`the generated file does not check: ${failed} failures`);
    process.exit(1);
  }
  process.stdout.write(JSON.stringify(v, null, 2) + '\n');
} else {
  const path = process.argv[2] || join(dirname(fileURLToPath(import.meta.url)), 'vectors.json');
  const v = JSON.parse(readFileSync(path, 'utf8'));
  const { passed, failed } = await check(v);
  const where = process.versions.electron ? `Electron ${process.versions.electron}, Node ${process.versions.node}` : `Node ${process.versions.node}`;
  console.log(`check-vectors (${where}): ${passed} values agree, ${failed} differ (${path})`);
  process.exit(failed === 0 ? 0 : 1);
}

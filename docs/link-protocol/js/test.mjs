// SPDX-License-Identifier: MIT
// Copyright (c) 2026 the Grimoire authors
//
// Tests for grimoire-link-core.js. Plain Node, no framework:
//
//   node docs/link-protocol/js/test.mjs [vectors.json]
//
// It runs the module against vectors.json (through its public API with scripted randomness, and through its
// formulas), then through whole exchanges with an in-process Kindle written here from LINK-PROTOCOL.md: pairing,
// sessions, sealed requests and answers, the PDF push, Live view's start, replay refusal, a machine in the
// middle that leaves the two numbers different, Forget and unpair. Nothing opens a socket or a file except
// the read of vectors.json.

import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const core = createRequire(import.meta.url)('./grimoire-link-core.js');
const I = core.internals;
const vectors = JSON.parse(readFileSync(process.argv[2] || join(here, '..', 'vectors.json'), 'utf8'));
const hx = (s) => Buffer.from(s, 'hex');

let passed = 0;
let failed = 0;
const tests = [];
const test = (name, fn) => tests.push({ name, fn });

// ---- clock, randomness, and the send function ----

// A clock that moves only when the code under test sleeps, so polls and timeouts run at once.
function fakeTime() {
  const t = { ms: 1765238400000 };
  t.now = () => t.ms;
  t.sleep = async (ms) => {
    t.ms += ms;
    await new Promise((r) => setImmediate(r));
  };
  return t;
}
const tick = async (n = 3) => {
  for (let k = 0; k < n; k++) await new Promise((r) => setImmediate(r));
};

// Randomness that hands out queued buffers first (to reproduce the vectors), then real random bytes.
function scripted(...queue) {
  const q = queue.map((b) => Buffer.from(b));
  return (n) => {
    if (q.length) {
      const b = q.shift();
      assert.equal(b.length, n, 'scripted randomness: wrong length requested');
      return b;
    }
    return crypto.randomBytes(n);
  };
}
// Deterministic randomness from a seed, for tests that must not depend on luck.
function seeded(name) {
  let k = 0;
  return (n) => {
    const out = [];
    let len = 0;
    while (len < n) {
      const b = crypto.createHash('sha256').update(`${name} ${k++}`).digest();
      out.push(b);
      len += b.length;
    }
    return Buffer.concat(out).subarray(0, n);
  };
}

// The send function Napture would pass, wired to an in-process Kindle instead of http.request.
function sendTo(kindle, { from = '192.168.1.20', log = null, tamper = null } = {}) {
  return async ({ host, port, method, path, headers, body, timeoutMs }) => {
    assert.equal(typeof host, 'string');
    assert.ok(Number.isInteger(port) && Number.isInteger(timeoutMs));
    let b = body;
    if (b && !Buffer.isBuffer(b)) {
      const parts = [];
      for await (const p of b) parts.push(p);
      b = Buffer.concat(parts);
    }
    const h = {};
    for (const [k, v] of Object.entries(headers)) h[k.toLowerCase()] = String(v);
    h.host = `${host}:${port}`;
    h.connection = 'close';
    const req = { method, path, headers: h, body: b || Buffer.alloc(0), remoteAddress: from };
    if (log) log.push(req);
    let res = await kindle.handle(req);
    if (tamper) res = (await tamper(req, res)) || res;
    return res;
  };
}

// ---- an in-process Kindle (the protocol's Kindle side, from the spec) ----

const LABEL = (s) => I.label(s);
const json = (status, obj) => ({ status, headers: { 'content-type': 'application/json', 'cache-control': 'no-store' }, body: Buffer.from(JSON.stringify(obj)) });
const plainErr = (status, code) => json(status, { error: code });
const ROUTES_PLAIN = new Set(['pair/begin', 'pair/reveal', 'pair/confirm', 'pair/status', 'pair/cancel', 'session/start', 'session/confirm']);
const ROUTES_SEALED = new Set(['library', 'cover', 'page', 'folder-icon', 'events', 'push/offer', 'push/status', 'push/body', 'push/cancel', 'live/start', 'live/stop', 'unpair', 'session/end']);
const OLD_COMPUTER_TEXT = 'This Kindle runs a newer Grimoire. Update Napture, then pair this computer again.';
const PNG = (len) => {
  const b = Buffer.alloc(len, 0x5a);
  Buffer.from('89504e470d0a1a0a', 'hex').copy(b);
  return b;
};

class Window {
  constructor() {
    this.hi = 0;
    this.bits = 0n;
  }
  check(n) {
    if (n < 1 || n > 0xffffffff) return false;
    if (n > this.hi) return true;
    const d = this.hi - n;
    return d < 64 && ((this.bits >> BigInt(d)) & 1n) === 0n;
  }
  mark(n) {
    if (n > this.hi) {
      const shift = n - this.hi;
      this.bits = shift >= 64 ? 0n : (this.bits << BigInt(shift)) & 0xffffffffffffffffn;
      this.bits |= 1n;
      this.hi = n;
    } else this.bits |= 1n << BigInt(this.hi - n);
  }
}

class Kindle {
  constructor({ random = crypto.randomBytes, time = fakeTime(), name = 'Kindle Scribe', id = null } = {}) {
    this.random = random;
    this.time = time;
    this.name = name;
    this.id = id || this.random(16);
    this.peers = new Map(); // peer_id hex -> { ltk, peerId, idC, nameC, gen, ncs }
    this.gen = 0;
    this.card = null;
    this.halfOpen = new Map(); // peer_id hex -> { sid, ... }
    this.sessions = new Map(); // sid hex -> session
    this.starts = [];
    this.live = null; // { sid, state, answer, token, ip, askedAt }
    this.push = null;
    this.pushes = [];
    this.inFlight = 0;
    this.maxInFlight = 0;
    this.delay = 0;
    this.listing = { revision: 'r1', notebooks: [{ id: 'nb1', name: 'Notes', folder: '', pageCount: 3, updatedAt: 1765238400 }], folders: [] };
  }

  now() {
    return this.time.now();
  }

  // ---- the user, on the Kindle ----

  openCard() {
    const kRaw = this.random(32);
    this.card = { k: I.x25519Private(kRaw), nK: this.random(32), openedAt: this.now(), attempt: null };
    this.card.pkK = I.x25519PublicOf(this.card.k);
  }
  closeCard() {
    if (this.card && this.card.attempt && !this.card.attempt.ended) this.endAttempt('cancelled');
    this.card = null;
  }
  cardNumber() {
    const a = this.card && this.card.attempt;
    return a && a.number && !a.ended ? a.number : null;
  }
  userConfirm() {
    const a = this.card && this.card.attempt;
    if (!a || a.ended || a.phase !== 'comparing') return false;
    a.kindleConfirmed = true;
    if (a.computerConfirmed) this.store(a);
    return true;
  }
  userCancel() {
    if (this.card && this.card.attempt && !this.card.attempt.ended) this.endAttempt('cancelled');
  }
  answerLive(allow) {
    if (!this.live || this.live.state !== 'asking') return false;
    this.live.state = allow ? 'allowed' : 'declined';
    return true;
  }
  answerPush(accept) {
    if (!this.push || this.push.state !== 'asking') return false;
    this.push.state = accept ? 'accepted' : 'declined';
    return true;
  }
  forget(peerHex) {
    if (!this.peers.delete(peerHex)) return false;
    this.gen++;
    this.halfOpen.delete(peerHex);
    for (const [sid, s] of this.sessions) if (s.peer === peerHex) this.endSession(sid);
    return true;
  }
  liveTokenOk(value, ip) {
    return Boolean(this.live && this.live.token && this.live.token === value && this.live.ip === ip && this.sessions.has(this.live.sid));
  }

  // ---- pairing (section 5) ----

  endAttempt(reason) {
    const a = this.card.attempt;
    a.ended = reason;
  }
  store(a) {
    for (const [hex, p] of this.peers) if (p.idC.equals(a.idC)) this.forget(hex);
    if (this.peers.size >= 8) return this.endAttempt('storage');
    this.peers.set(a.peerId.toString('hex'), { ltk: a.ltk, peerId: a.peerId, idC: a.idC, nameC: a.nameC, gen: ++this.gen, ncs: [] });
    a.phase = 'done';
    a.storedAt = this.now();
  }

  pairRoute(route, body) {
    const card = this.card;
    if (card && this.now() - card.openedAt > 120000 && card.attempt && !card.attempt.ended && card.attempt.phase !== 'done') this.endAttempt('timeout');
    const a = card && card.attempt;
    const doneWindow = a && a.phase === 'done' && this.now() - a.storedAt <= 30000;
    if (route === 'pair/begin') {
      const ok = body.v === 2 && /^[0-9a-f]{32}$/.test(body.id || '') && core.nameOk(body.name) && /^[0-9a-f]{64}$/.test(body.pub || '') && /^[0-9a-f]{64}$/.test(body.commit || '');
      if (!ok) return plainErr(400, 'bad-request');
      if (!card) return plainErr(403, 'no-card');
      if (a) {
        if (!a.ended && a.phase !== 'done') this.endAttempt('busy');
        return plainErr(409, 'busy');
      }
      card.attempt = { ps: this.random(16), idC: hx(body.id), nameC: body.name, pkC: hx(body.pub), commit: hx(body.commit), phase: 'begun' };
      return json(200, { v: 2, ps: card.attempt.ps.toString('hex'), id: this.id.toString('hex'), name: this.name, pub: card.pkK.toString('hex'), random: card.nK.toString('hex') });
    }
    if (typeof body.ps !== 'string' || !/^[0-9a-f]{32}$/.test(body.ps)) return plainErr(400, 'bad-request');
    if (!a || a.ps.toString('hex') !== body.ps) return card ? plainErr(409, 'order') : plainErr(403, 'no-card');
    if (!card && !doneWindow) return plainErr(403, 'no-card');
    if (a.ended) return plainErr(410, a.ended);
    if (route === 'pair/cancel') {
      if (a.phase === 'done') return plainErr(409, 'order');
      this.endAttempt('cancelled');
      return json(200, { state: 'cancelled' });
    }
    if (route === 'pair/reveal') {
      if (a.phase !== 'begun') return plainErr(409, 'order');
      const nC = /^[0-9a-f]{64}$/.test(body.random || '') ? hx(body.random) : null;
      if (!nC) return plainErr(400, 'bad-request');
      if (!crypto.timingSafeEqual(I.commitOf(a.pkC, nC), a.commit)) {
        this.endAttempt('mismatch');
        return plainErr(403, 'commit');
      }
      const th = I.sha256(I.pairTranscript({ idK: this.id, nameK: Buffer.from(this.name), idC: a.idC, nameC: Buffer.from(a.nameC), pkK: card.pkK, pkC: a.pkC, nK: card.nK, nC }));
      const dh = I.x25519(card.k, a.pkC);
      if (!dh) {
        this.endAttempt('mismatch');
        return plainErr(403, 'key');
      }
      const kpc = I.hkdf(dh, th, LABEL('pair confirm key'), 32);
      a.ltk = I.hkdf(dh, th, LABEL('link key'), 32);
      a.peerId = I.hkdf(dh, th, LABEL('peer id'), 16);
      a.macC = I.hmac(kpc, LABEL('computer confirms'), th);
      a.macK = I.hmac(kpc, LABEL('kindle confirms'), th);
      a.number = I.numberOf(th);
      a.phase = 'comparing';
      return json(200, { state: 'compare' });
    }
    const stateOf = () => (a.phase === 'done' ? { state: 'done', mac: a.macK.toString('hex') } : { state: a.computerConfirmed ? 'waiting' : 'compare' });
    if (route === 'pair/confirm') {
      if (a.phase === 'begun') return plainErr(409, 'order');
      const mac = /^[0-9a-f]{64}$/.test(body.mac || '') ? hx(body.mac) : null;
      if (!mac) return plainErr(400, 'bad-request');
      if (!crypto.timingSafeEqual(mac, a.macC)) {
        if (a.phase !== 'done') this.endAttempt('mismatch');
        return plainErr(403, 'mac');
      }
      a.computerConfirmed = true;
      if (a.kindleConfirmed && a.phase !== 'done') this.store(a);
      return json(200, stateOf());
    }
    if (route === 'pair/status') {
      if (a.phase === 'begun') return plainErr(409, 'order');
      if (a.lastPoll && this.now() - a.lastPoll < 400) return plainErr(429, 'slow');
      a.lastPoll = this.now();
      return json(200, stateOf());
    }
    return plainErr(404, 'not-found');
  }

  // ---- sessions (section 7) ----

  sessionRoute(route, body) {
    if (route === 'session/start') {
      const nc = /^[0-9a-f]{64}$/.test(body.random || '') ? hx(body.random) : null;
      const eC = /^[0-9a-f]{64}$/.test(body.pub || '') ? hx(body.pub) : null;
      const tag = /^[0-9a-f]{32}$/.test(body.tag || '') ? hx(body.tag) : null;
      if (body.v !== 2 || !nc || !eC || !tag) return plainErr(400, 'bad-request');
      let peer = null;
      for (const p of this.peers.values()) {
        const t = I.startTag(I.startKey(p.ltk, p.peerId), nc, eC);
        if (crypto.timingSafeEqual(t, tag) && !peer) peer = p;
      }
      if (!peer) return plainErr(403, 'unknown-peer');
      if (peer.ncs.some((x) => x.equals(nc))) return plainErr(409, 'replay');
      this.starts = this.starts.filter((t) => this.now() - t < 1000);
      if (this.starts.length >= 8) return plainErr(503, 'full');
      this.starts.push(this.now());
      peer.ncs.push(nc);
      if (peer.ncs.length > 64) peer.ncs.shift();
      const ns = this.random(32);
      const eRaw = this.random(32);
      const e = I.x25519Private(eRaw);
      const eK = I.x25519PublicOf(e);
      const dhE = I.x25519(e, eC);
      if (!dhE) return plainErr(403, 'key');
      const ths = I.sha256(I.sessionTranscript(peer.peerId, nc, ns, eC, eK));
      const ikm = Buffer.concat([peer.ltk, dhE]);
      const sc = I.hkdf(ikm, ths, LABEL('session confirm key'), 32);
      const h = {
        sid: I.hkdf(ikm, ths, LABEL('session id'), 16).toString('hex'),
        c2k: I.hkdf(ikm, ths, LABEL('computer to kindle'), 32),
        k2c: I.hkdf(ikm, ths, LABEL('kindle to computer'), 32),
        macC: I.hmac(sc, LABEL('computer session'), ths),
        peer: peer.peerId.toString('hex'),
        gen: peer.gen,
        at: this.now(),
      };
      this.halfOpen.set(h.peer, h);
      return json(200, { v: 2, sid: h.sid, random: ns.toString('hex'), pub: eK.toString('hex'), mac: I.hmac(sc, LABEL('kindle session'), ths).toString('hex') });
    }
    // session/confirm
    const mac = /^[0-9a-f]{64}$/.test(body.mac || '') ? hx(body.mac) : null;
    if (typeof body.sid !== 'string' || !mac) return plainErr(400, 'bad-request');
    const h = [...this.halfOpen.values()].find((x) => x.sid === body.sid && this.now() - x.at <= 10000);
    if (!h) return plainErr(401, 'no-session');
    const peer = this.peers.get(h.peer);
    if (!peer || peer.gen !== h.gen) {
      this.halfOpen.delete(h.peer);
      return plainErr(403, 'unknown-peer');
    }
    if (!crypto.timingSafeEqual(mac, h.macC)) return plainErr(403, 'mac');
    this.halfOpen.delete(h.peer);
    for (const [sid, s] of this.sessions) if (s.peer === h.peer) this.endSession(sid);
    this.sessions.set(h.sid, { sid: h.sid, peer: h.peer, c2k: h.c2k, k2c: h.k2c, window: new Window() });
    return json(200, { ok: true });
  }

  endSession(sid) {
    this.sessions.delete(sid);
    if (this.live && this.live.sid === sid) this.live = null;
    if (this.push && this.push.sid === sid && !['done', 'failed'].includes(this.push.state)) this.push.state = 'cancelled';
  }

  // ---- the gate and dispatch (sections 8.1, 9, 11) ----

  async handle(req) {
    const { method, path, headers, body } = req;
    if (path.startsWith('/link/') && !/^\/link\/v[0-9]+\//.test(path)) {
      return { status: 403, headers: { 'content-type': 'text/plain; charset=utf-8' }, body: Buffer.from(OLD_COMPUTER_TEXT) };
    }
    if (!path.startsWith('/link/')) return plainErr(404, 'not-found');
    if (method !== 'POST') return plainErr(405, 'method');
    if (!path.startsWith('/link/v2/')) return plainErr(400, 'version');
    const route = path.slice('/link/v2/'.length);
    const plain = ROUTES_PLAIN.has(route);
    if (!plain && !ROUTES_SEALED.has(route)) return plainErr(404, 'not-found');
    const host = headers.host || '';
    if (host && !/^(\d{1,3}\.){3}\d{1,3}(:\d+)?$|^\[[0-9a-f:]+\](:\d+)?$|^localhost(:\d+)?$/i.test(host)) return plainErr(400, 'bad-request');
    if (Object.keys(headers).some((k) => ['origin', 'referer', 'cookie'].includes(k) || k.startsWith('sec-fetch-'))) return plainErr(403, 'browser');
    if (headers['content-type'] !== (plain ? 'application/json' : 'application/octet-stream')) return plainErr(415, 'type');
    if ('transfer-encoding' in headers || !/^(0|[1-9][0-9]*)$/.test(headers['content-length'] || '')) return plainErr(411, 'length');
    const length = Number(headers['content-length']);
    if (length !== body.length) return plainErr(400, 'bad-request');
    if (route !== 'push/body' && length > 1100) return plainErr(413, 'too-large');
    this.inFlight++;
    this.maxInFlight = Math.max(this.maxInFlight, this.inFlight);
    try {
      if (this.delay) await new Promise((r) => setTimeout(r, this.delay));
      if (plain) {
        let b;
        try {
          b = JSON.parse(body.toString('utf8'));
        } catch (e) {
          return plainErr(400, 'bad-request');
        }
        if (!b || typeof b !== 'object') return plainErr(400, 'bad-request');
        return route.startsWith('pair/') ? this.pairRoute(route, b) : this.sessionRoute(route, b);
      }
      return this.sealed(route, path, headers, body, req.remoteAddress);
    } finally {
      this.inFlight--;
    }
  }

  sealed(route, path, headers, body, ip) {
    const sid = headers['x-link-session'] || '';
    const ctr = headers['x-link-counter'] || '';
    if (!/^[0-9a-f]{32}$/.test(sid) || !/^[1-9][0-9]{0,9}$/.test(ctr) || Number(ctr) > 0xffffffff) return plainErr(400, 'bad-request');
    const s = this.sessions.get(sid);
    if (!s) return plainErr(401, 'no-session');
    const n = Number(ctr);
    if (!s.window.check(n)) return plainErr(409, 'replay');
    const got = I.openBody(s.c2k, 1, n, path, body, 'request');
    if (got.error && got.error !== 'truncated' && body.length >= 4) {
      // Record 0 decides between a plain refusal (nothing authenticated) and a sealed answer.
      const r0 = I.openBody(s.c2k, 1, n, path, body.subarray(0, 4 + body.readUInt32BE(0)), 'request');
      if (r0.error && r0.error !== 'truncated') return plainErr(400, 'bad-record');
    } else if (got.error) return plainErr(400, 'bad-record');
    s.window.mark(n);
    const seal = (head, data = Buffer.alloc(0)) => {
      const plains = [Buffer.from(JSON.stringify(head))];
      for (let at = 0; at < data.length; at += 65536) plains.push(data.subarray(at, at + 65536));
      return { status: 200, headers: { 'content-type': 'application/octet-stream', 'cache-control': 'no-store' }, body: Buffer.concat(plains.map((p, i) => I.sealRecord(s.k2c, 2, n, i, i === plains.length - 1, path, p))) };
    };
    if (got.error) return seal({ ok: false, error: route === 'push/body' ? 'failed' : 'bad-request' });
    if (got.plains[0].length % 256 !== 0) return seal({ ok: false, error: 'bad-request' });
    let head;
    try {
      head = JSON.parse(got.plains[0].toString('utf8'));
    } catch (e) {
      return seal({ ok: false, error: 'bad-request' });
    }
    const data = Buffer.concat(got.plains.slice(1));
    switch (route) {
      case 'library':
        return seal({ ok: true, type: 'application/json' }, Buffer.from(JSON.stringify(this.listing)));
      case 'cover':
      case 'page':
        if (head.notebook !== 'nb1') return seal({ ok: false, error: 'not-found' });
        return seal({ ok: true, type: 'image/png' }, PNG(route === 'page' ? 150000 : 2000));
      case 'folder-icon':
        return seal({ ok: true, type: 'image/png' }, PNG(900));
      case 'events':
        return seal({ ok: true, revision: this.listing.revision, changed: head.revision !== this.listing.revision });
      case 'push/offer': {
        if (this.push && ['asking', 'accepted'].includes(this.push.state)) return seal({ ok: false, error: 'busy' });
        if (!Number.isInteger(head.size) || head.size < 5 || head.size > 67108864) return seal({ ok: false, error: 'too-large' });
        this.push = { sid, transfer: this.random(16).toString('hex'), name: head.name, size: head.size, state: 'asking', at: this.now() };
        return seal({ ok: true, transfer: this.push.transfer, state: 'asking' });
      }
      case 'push/status':
      case 'push/cancel':
      case 'push/body': {
        const p = this.push;
        if (!p || p.transfer !== head.transfer || p.sid !== sid) return seal({ ok: false, error: 'not-found' });
        if (route === 'push/status') return seal({ ok: true, state: p.state });
        if (route === 'push/cancel') {
          p.state = 'cancelled';
          return seal({ ok: true, state: 'cancelled' });
        }
        if (p.state !== 'accepted' || data.length !== p.size) {
          p.state = 'failed';
          return seal({ ok: false, error: 'failed' });
        }
        p.state = 'done';
        this.pushes.push({ name: p.name, data });
        return seal({ ok: true, state: 'done', name: p.name });
      }
      case 'live/start': {
        const l = this.live;
        if (!l || l.sid !== sid) {
          if (l && l.state === 'asking' && this.now() - l.askedAt <= 30000) return seal({ ok: false, error: 'busy' });
          this.live = { sid, state: 'asking', askedAt: this.now() };
          return seal({ ok: true, state: 'asking' });
        }
        if (l.state === 'asking' && this.now() - l.askedAt > 30000) {
          this.live = null;
          return seal({ ok: false, error: 'expired' });
        }
        if (l.state === 'asking') return seal({ ok: true, state: 'asking' });
        if (l.state === 'declined') {
          this.live = null;
          return seal({ ok: false, error: 'declined' });
        }
        if (l.state === 'allowed') {
          l.state = 'starting';
          return seal({ ok: true, state: 'starting' });
        }
        if (l.state === 'starting') {
          l.state = 'on';
          l.token = this.random(16).toString('hex');
          l.ip = ip;
          return seal({ ok: true, state: 'on', path: '/live', name: 'grimoire_session', value: l.token });
        }
        // on: the yes was spent; a new start asks again
        this.live = { sid, state: 'asking', askedAt: this.now() };
        return seal({ ok: true, state: 'asking' });
      }
      case 'live/stop':
        if (this.live && this.live.sid === sid) this.live = null;
        return seal({ ok: true });
      case 'unpair': {
        const answer = seal({ ok: true });
        this.forget(s.peer);
        return answer;
      }
      case 'session/end': {
        const answer = seal({ ok: true });
        this.endSession(sid);
        return answer;
      }
    }
    return seal({ ok: false, error: 'bad-request' });
  }
}

// Pairs a computer with a Kindle through the public API, the users confirming on both sides.
async function pairUp({ kindle, link, computerName = 'Test Computer', computerId = core.newDeviceId() }) {
  kindle.openCard();
  const attempt = link.pair({ host: '192.168.1.30', port: 8765, computerId, computerName });
  const shown = await attempt.begin();
  await attempt.reveal();
  assert.equal(kindle.cardNumber(), shown.number, 'both screens show the same number');
  const done = attempt.confirm();
  await tick();
  assert.ok(kindle.userConfirm());
  const out = await done;
  kindle.closeCard();
  return { ...out, shown };
}

const rejectsWith = async (p, code) => {
  await assert.rejects(p, (e) => {
    assert.ok(e instanceof core.LinkError, `a LinkError, got ${e && e.stack}`);
    assert.equal(e.code, code);
    assert.ok(typeof e.message === 'string' && e.message.length > 5);
    return true;
  });
};

// ---- vectors ----

test('vectors: names, JSON names and numbers', () => {
  for (const n of vectors.names) assert.equal(I.nameBytesOk(hx(n.utf8)), n.expect === 'ok', n.why);
  for (const n of vectors.json_names) {
    let s = null;
    try {
      s = JSON.parse(n.literal);
    } catch (e) {}
    assert.equal(core.nameOk(s), n.expect === 'ok', n.why);
  }
  for (const x of vectors.numbers) assert.equal(I.numberOf(hx(x.transcript_hash)), x.number);
  assert.equal(core.cleanName('  Lucía’s‮ MacBook\u0000  '), 'Lucía’s MacBook');
  assert.equal(core.cleanName('​'), 'Napture');
  assert.ok(core.nameOk(core.cleanName('x'.repeat(200))));
});

test('vectors: primitives, records and bodies through the module formulas', () => {
  const p = vectors.primitives;
  const g = p.aes256gcm_gcm_spec_test_case_16;
  assert.equal(I.aeadSeal(hx(g.key), hx(g.iv), hx(g.aad), hx(g.plaintext)).toString('hex'), g.ciphertext + g.tag);
  const sk = I.x25519Private(hx(p.x25519_rfc7748_6_1.alice_secret));
  assert.equal(I.x25519PublicOf(sk).toString('hex'), p.x25519_rfc7748_6_1.alice_public);
  assert.equal(I.x25519(sk, hx(p.x25519_rfc7748_6_1.bob_public)).toString('hex'), p.x25519_rfc7748_6_1.shared);
  const lo = I.x25519Private(hx(p.x25519_low_order.secret));
  for (const pub of p.x25519_low_order.publics_refused) assert.equal(I.x25519(lo, hx(pub)), null, pub);
  assert.equal(I.x25519(I.x25519Private(hx(p.x25519_non_canonical.secret)), hx(p.x25519_non_canonical.public)).toString('hex'), p.x25519_non_canonical.shared);
  const sd = vectors.session.derived;
  const pattern = (len) => Buffer.from(Array.from({ length: len }, (_, i) => i % 251));
  for (const b of vectors.bodies) {
    const key = hx(b.key === 'computer_to_kindle' ? sd.computer_to_kindle : sd.kindle_to_computer);
    const plainOf = (r) => (r.plaintext !== undefined ? hx(r.plaintext) : pattern(r.plaintext_pattern.length));
    const body = b.body !== undefined ? hx(b.body) : Buffer.concat(b.records.map((r) => I.sealRecord(key, b.direction, b.counter, r.index, r.last, b.route, plainOf(r))));
    if (b.body_sha256) assert.equal(I.sha256(body).toString('hex'), b.body_sha256, b.name);
    const got = I.openBody(key, b.direction, b.counter, b.route, body, b.kind);
    assert.equal(got.error || 'ok', b.expect, b.name);
    if (b.expect === 'ok') b.records.forEach((r, i) => assert.ok(got.plains[i].equals(plainOf(r)), `${b.name} record ${i}`));
  }
  // The module's own sealing of a push body gives the vector's bytes, and its Content-Length rule the length.
  const push = vectors.bodies.find((b) => b.route === '/link/v2/push/body' && b.expect === 'ok');
  const head = JSON.parse(hx(push.records[0].plaintext).toString('utf8'));
  assert.ok(I.padHead(head).equals(hx(push.records[0].plaintext)));
  assert.equal(I.requestWireLength(256, 65536 + 6), push.body_length);
});

test('vectors: datagrams and find', () => {
  const [probe, legacy] = core.discoveryProbes();
  assert.equal(probe.toString('hex'), vectors.datagrams.card_probe);
  assert.equal(legacy.toString(), vectors.datagrams.legacy_probe_2_4);
  const card = core.parseDatagram(Buffer.from(vectors.datagrams.announcement), { address: '192.168.1.30' });
  assert.deepEqual(card, { kind: 'card', name: 'Kindle Scribe', host: '192.168.1.30', port: 8765 });
  const old = core.parseDatagram(Buffer.from('GRIMOIRE-LINK/1 {"v":1,"id":"00112233445566778899aabbccddeeff","name":"Scribe","port":8765,"pub":"x"}'), { address: '192.168.1.31' });
  assert.equal(old.kind, 'old-kindle');
  assert.equal(old.error.code, 'old-kindle');
  assert.equal(core.parseDatagram(probe, { address: '192.168.1.32' }), null, 'a probe is not a Kindle');
  const f = vectors.find;
  const record = JSON.stringify({ 'grimoire-link': 2, kindle_id: '00'.repeat(16), kindle_name: 'Kindle Scribe', computer_id: '11'.repeat(16), peer_id: f.inputs.peer_id, link_key: f.inputs.link_key, paired_at: null });
  const time = fakeTime();
  const link = core.createLink({ send: async () => assert.fail('no request'), random: scripted(hx(f.inputs.random)), now: time.now, sleep: time.sleep });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  const finder = s.find();
  assert.equal(finder.datagram.toString(), f.derived.probe);
  assert.deepEqual(finder.check(Buffer.from(f.derived.answer), { address: '192.168.1.44' }), { host: '192.168.1.44', port: 8765 });
  assert.equal(finder.check(Buffer.from(f.derived.answer.replace(/.$/, '0')), { address: '192.168.1.44' }), null, 'a wrong tag');
  time.ms += 5001;
  assert.equal(finder.check(Buffer.from(f.derived.answer), { address: '192.168.1.44' }), null, 'too late');
});

test('vectors: the counter window as the in-process Kindle keeps it', () => {
  const w = new Window();
  for (const c of vectors.counter_window) {
    const ok = w.check(c.n);
    if (ok) w.mark(c.n);
    assert.equal(ok ? 'accept' : 'refuse', c.expect, `n = ${c.n}`);
  }
});

test('vectors: a whole pairing and session through the public API reproduce every message', async () => {
  const pi = vectors.pairing.inputs;
  const pm = vectors.pairing.messages;
  const si = vectors.session.inputs;
  const sm = vectors.session.messages;
  const time = fakeTime();
  const kindle = new Kindle({ time, id: hx(pi.kindle_id), random: scripted(hx(pi.kindle_secret), hx(pi.kindle_random), hx(pi.pairing_session), hx(si.kindle_random), hx(si.kindle_ephemeral_secret)) });
  const log = [];
  const link = core.createLink({
    send: sendTo(kindle, { log }),
    random: scripted(hx(pi.computer_secret), hx(pi.computer_random), hx(si.computer_random), hx(si.computer_ephemeral_secret)),
    now: time.now,
    sleep: time.sleep,
  });
  const out = await pairUp({ kindle, link, computerName: pi.computer_name, computerId: pi.computer_id });
  assert.equal(out.shown.number, vectors.pairing.derived.number);
  assert.equal(out.shown.numberText, `${vectors.pairing.derived.number.slice(0, 3)} ${vectors.pairing.derived.number.slice(3)}`);
  const sent = (route) => JSON.parse(log.find((r) => r.path === `/link/v2/${route}`).body.toString());
  assert.deepEqual(sent('pair/begin'), pm.begin_request);
  assert.deepEqual(sent('pair/reveal'), pm.reveal_request);
  assert.deepEqual(sent('pair/confirm'), pm.confirm_request);
  const rec = JSON.parse(out.record);
  assert.equal(rec.link_key, vectors.pairing.derived.link_key);
  assert.equal(rec.peer_id, vectors.pairing.derived.peer_id);
  assert.equal(rec.kindle_id, pi.kindle_id);
  assert.deepEqual(core.describeRecord(out.record), { kindleId: pi.kindle_id, kindleName: 'Kindle Scribe', computerId: pi.computer_id, pairedAt: rec.paired_at });

  const s = link.session(out.record, { host: '192.168.1.30', port: 8765 });
  const listing = await s.library();
  assert.deepEqual(listing, kindle.listing);
  assert.deepEqual(sent('session/start'), sm.start_request);
  assert.deepEqual(sent('session/confirm'), sm.confirm_request);
  const first = log.find((r) => r.path === '/link/v2/library');
  assert.equal(first.headers['x-link-counter'], '1');
  assert.equal(first.headers['x-link-session'], vectors.session.derived.session_id);
  assert.equal(first.body.toString('hex'), vectors.bodies[0].body, 'the first sealed request is the vector body');
});

// ---- whole exchanges ----

test('pairing, a session, every read, events, end', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record, kindleName } = await pairUp({ kindle, link });
  assert.equal(kindleName, 'Kindle Scribe');
  assert.equal(kindle.peers.size, 1);
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  assert.equal((await s.library()).revision, 'r1');
  const page = await s.page('nb1', 1, 'ink');
  assert.equal(page.length, 150000, 'a page over three answer records');
  assert.equal((await s.cover('nb1')).length, 2000);
  assert.equal((await s.folderIcon('Work')).length, 900);
  await rejectsWith(s.page('nope', 1), 'not-found');
  assert.deepEqual(await s.events('r0'), { revision: 'r1', changed: true });
  assert.deepEqual(await s.events('r1'), { revision: 'r1', changed: false });
  await s.end();
  assert.equal(kindle.sessions.size, 0);
  assert.equal((await s.library()).revision, 'r1', 'a new session starts by itself');
});

test('at most 4 requests in flight per session', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  await s.library();
  kindle.delay = 5;
  kindle.maxInFlight = 0;
  const pages = await Promise.all(Array.from({ length: 10 }, (_, i) => s.cover('nb1')));
  assert.equal(pages.length, 10);
  assert.ok(kindle.maxInFlight <= 4, `in flight: ${kindle.maxInFlight}`);
});

test('a replayed sealed request, start or confirm is refused, and gets nothing sealed', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const log = [];
  const link = core.createLink({ send: sendTo(kindle, { log }), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  await s.library();
  const sealedReq = log.find((r) => r.path === '/link/v2/library');
  const again = await kindle.handle({ ...sealedReq });
  assert.equal(again.status, 409);
  assert.deepEqual(JSON.parse(again.body), { error: 'replay' });
  const start = log.find((r) => r.path === '/link/v2/session/start');
  const startAgain = await kindle.handle({ ...start });
  assert.equal(startAgain.status, 409, 'a start whose random was seen');
  const confirm = log.find((r) => r.path === '/link/v2/session/confirm');
  assert.equal((await kindle.handle({ ...confirm })).status, 401, 'the half-open session went with its confirm');
  // A sealed request under another session's counter, or with a body changed in flight, opens nothing.
  const changed = Buffer.from(sealedReq.body);
  changed[10] ^= 1;
  const res = await kindle.handle({ ...sealedReq, body: changed, headers: { ...sealedReq.headers, 'x-link-counter': '99' } });
  assert.deepEqual([res.status, JSON.parse(res.body).error], [400, 'bad-record']);
  // The module's next request still works: its own counters moved on.
  assert.equal((await s.library()).revision, 'r1');
});

test('a forged start tag and a wrong confirm MAC change nothing on the Kindle', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const post = (path, obj) => {
    const body = Buffer.from(JSON.stringify(obj));
    return kindle.handle({ method: 'POST', path, headers: { host: '192.168.1.30:8765', 'content-type': 'application/json', 'content-length': String(body.length) }, body, remoteAddress: '192.168.1.66' });
  };
  const eSecret = I.x25519Private(crypto.randomBytes(32));
  const eC = I.x25519PublicOf(eSecret);
  const nc = crypto.randomBytes(32);
  const forged = await post('/link/v2/session/start', { v: 2, random: nc.toString('hex'), pub: eC.toString('hex'), tag: 'cd'.repeat(16) });
  assert.deepEqual([forged.status, JSON.parse(forged.body).error], [403, 'unknown-peer']);
  assert.equal(kindle.halfOpen.size, 0, 'no X25519 work, no half-open session for a tag that matches no peer');
  // A real start (as the computer would make it), then a confirm with a wrong MAC: refused, the half-open stays.
  const r = JSON.parse(record);
  const ltk = hx(r.link_key);
  const peerId = hx(r.peer_id);
  const tag = I.startTag(I.startKey(ltk, peerId), nc, eC);
  const started = await post('/link/v2/session/start', { v: 2, random: nc.toString('hex'), pub: eC.toString('hex'), tag: tag.toString('hex') });
  assert.equal(started.status, 200);
  const a = JSON.parse(started.body);
  const wrong = await post('/link/v2/session/confirm', { sid: a.sid, mac: '00'.repeat(32) });
  assert.deepEqual([wrong.status, JSON.parse(wrong.body).error], [403, 'mac']);
  assert.equal(kindle.halfOpen.size, 1, 'a wrong MAC does not delete the half-open session');
  const ths = I.sha256(I.sessionTranscript(peerId, nc, hx(a.random), eC, hx(a.pub)));
  const ikm = Buffer.concat([ltk, I.x25519(eSecret, hx(a.pub))]);
  const sc = I.hkdf(ikm, ths, I.label('session confirm key'), 32);
  assert.ok(I.hmac(sc, I.label('kindle session'), ths).equals(hx(a.mac)), "the Kindle's MAC checks");
  const right = await post('/link/v2/session/confirm', { sid: a.sid, mac: I.hmac(sc, I.label('computer session'), ths).toString('hex') });
  assert.equal(right.status, 200);
  assert.equal(kindle.sessions.size, 1);
});

test('a Kindle name that breaks section 3 ends the attempt', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time, name: 'Kindle\u202E' });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  kindle.openCard();
  const attempt = link.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' });
  await rejectsWith(attempt.begin(), 'pair-failed');
});

test('the computer cancels after seeing the numbers: nothing is stored on either side', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  kindle.openCard();
  const attempt = link.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' });
  await attempt.begin();
  await attempt.reveal();
  attempt.cancel();
  await tick();
  assert.equal(kindle.card.attempt.ended, 'cancelled');
  assert.equal(kindle.peers.size, 0);
  assert.equal(kindle.userConfirm(), false, 'the Kindle takes no Confirm after the attempt ended');
  await assert.rejects(attempt.confirm(), TypeError);
});

test('wrong number: a machine in the middle leaves two different numbers, the users cancel, nothing pairs', async () => {
  const time = fakeTime();
  const real = new Kindle({ time, random: seeded('real kindle') });
  const fake = new Kindle({ time, random: seeded('fake kindle') }); // the attacker's stand-in for the Kindle
  const victim = core.createLink({ send: sendTo(fake), now: time.now, sleep: time.sleep, random: seeded('computer') });
  const attacker = core.createLink({ send: sendTo(real), now: time.now, sleep: time.sleep, random: seeded('attacker') });
  real.openCard();
  fake.openCard();
  const a = victim.pair({ host: '192.168.1.30', port: 8765, computerId: '22'.repeat(16), computerName: 'Test Computer' });
  const m = attacker.pair({ host: '192.168.1.30', port: 8765, computerId: '22'.repeat(16), computerName: 'Test Computer' });
  const onComputer = await a.begin();
  await m.begin();
  await a.reveal();
  await m.reveal();
  assert.ok(real.cardNumber(), 'the real Kindle shows a number');
  assert.notEqual(onComputer.number, real.cardNumber(), 'the numbers differ');
  // The user sees two numbers and cancels on both.
  real.userCancel();
  a.cancel();
  const mConfirm = m.confirm();
  await rejectsWith(mConfirm, 'pair-cancelled');
  assert.equal(real.peers.size, 0);
  assert.equal(real.userConfirm(), false);
});

test('the Kindle\'s user cancels: the computer\'s Confirm ends in pair-cancelled', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  kindle.openCard();
  const attempt = link.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' });
  await attempt.begin();
  await attempt.reveal();
  const done = attempt.confirm();
  await tick();
  kindle.userCancel();
  await rejectsWith(done, 'pair-cancelled');
  assert.equal(kindle.peers.size, 0);
});

test('a lost confirm answer and a forged Kindle MAC do not end the wait; the real MAC pairs', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  let dropped = false;
  let forged = 0;
  const tamper = async (req, res) => {
    if (req.path === '/link/v2/pair/confirm' && !dropped) {
      dropped = true;
      throw Object.assign(new Error('socket hang up'), { code: 'ECONNRESET' });
    }
    const j = res.status === 200 && req.path === '/link/v2/pair/status' ? JSON.parse(res.body) : null;
    if (j && j.state === 'done' && forged < 2) {
      forged++;
      return json(200, { state: 'done', mac: '00'.repeat(32) });
    }
    return res;
  };
  const link = core.createLink({ send: sendTo(kindle, { tamper }), now: time.now, sleep: time.sleep });
  kindle.openCard();
  const attempt = link.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' });
  await attempt.begin();
  await attempt.reveal();
  assert.ok(kindle.userConfirm(), 'the Kindle confirms first');
  const { record } = await attempt.confirm();
  assert.ok(dropped && forged === 2);
  assert.equal(JSON.parse(record).peer_id, [...kindle.peers.keys()][0]);
});

test('one attempt at a time, three a minute, and none without the card', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const o = { host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' };
  const first = link.pair(o);
  assert.throws(() => link.pair(o), (e) => e.code === 'pair-busy');
  await rejectsWith(first.begin(), 'no-card');
  const second = link.pair(o);
  second.cancel();
  link.pair(o).cancel();
  assert.throws(() => link.pair(o), (e) => e.code === 'pair-wait' && /Wait a minute/.test(e.message));
  time.ms += 60001;
  link.pair(o).cancel();
  // A second computer's begin during an attempt ends it for both.
  kindle.openCard();
  const other = core.createLink({ send: sendTo(kindle, { from: '192.168.1.21' }), now: time.now, sleep: time.sleep });
  const mine = link.pair(o);
  await mine.begin();
  await rejectsWith(other.pair({ ...o, computerId: core.newDeviceId() }).begin(), 'pair-another');
  await rejectsWith(mine.reveal(), 'pair-another');
});

test('PDF push: asks first, then streams records; a decline and a short source fail cleanly', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  const pdf = Buffer.concat([Buffer.from('%PDF-1.7\n'), crypto.randomBytes(150000)]);
  async function* chunks() {
    for (let at = 0; at < pdf.length; at += 7000) yield pdf.subarray(at, at + 7000);
  }
  const states = [];
  const sending = s.pushPdf({ name: 'notes.pdf', size: pdf.length, source: chunks(), onState: (st) => states.push(st) });
  await tick(6);
  assert.equal(kindle.push.state, 'asking');
  assert.equal(kindle.pushes.length, 0, 'nothing arrives before the yes');
  kindle.answerPush(true);
  assert.deepEqual(await sending, { name: 'notes.pdf' });
  assert.deepEqual(states, ['asking', 'sending']);
  assert.ok(kindle.pushes[0].data.equals(pdf));

  time.ms += 6000;
  const declined = s.pushPdf({ name: 'b.pdf', size: 100, source: Buffer.alloc(100, 1) });
  await tick(6);
  kindle.answerPush(false);
  await rejectsWith(declined, 'pdf-declined');

  time.ms += 6000;
  async function* short() {
    yield Buffer.alloc(50);
  }
  const shortSend = s.pushPdf({ name: 'c.pdf', size: 100, source: short() });
  await tick(6);
  kindle.answerPush(true);
  await rejectsWith(shortSend, 'pdf-failed');
  assert.equal(kindle.pushes.length, 1);
  await rejectsWith(s.pushPdf({ name: 'd.pdf', size: 67108865, source: short() }), 'pdf-too-large');
  await assert.rejects(s.pushPdf({ name: 'e.pdf', size: 100, source: Buffer.alloc(99) }), TypeError);
});

test('Live view: the Kindle asks; allowed gives the Live page and a token bound to this computer; declined says so', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  const states = [];
  const starting = s.liveStart({ onState: (st) => states.push(st) });
  await tick(6);
  assert.equal(kindle.live.state, 'asking');
  kindle.answerLive(true);
  const page = await starting;
  assert.equal(page.origin, 'http://192.168.1.30:8765');
  assert.equal(page.path, '/live');
  assert.equal(page.cookie.name, 'grimoire_session');
  assert.ok(kindle.liveTokenOk(page.cookie.value, '192.168.1.20'));
  assert.ok(!kindle.liveTokenOk(page.cookie.value, '192.168.1.99'), 'not from another address');
  assert.deepEqual(states, ['asking', 'starting']);
  await s.liveStop();
  assert.ok(!kindle.liveTokenOk(page.cookie.value, '192.168.1.20'), 'gone after stop');

  const again = s.liveStart();
  await tick(6);
  kindle.answerLive(false);
  await rejectsWith(again, 'live-declined');

  const unanswered = s.liveStart();
  await rejectsWith(unanswered, 'live-expired');
});

test('Forget on the Kindle: the session ends, the token goes, and the next start is unknown-peer', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  const starting = s.liveStart();
  await tick(6);
  kindle.answerLive(true);
  const page = await starting;
  const peer = JSON.parse(record).peer_id;
  assert.ok(kindle.forget(peer));
  assert.ok(!kindle.liveTokenOk(page.cookie.value, '192.168.1.20'), 'Forget ends the Live token');
  assert.equal(kindle.sessions.size, 0);
  await rejectsWith(s.library(), 'unknown-peer');
});

test('unpair from the computer forgets it on the Kindle', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  const s = link.session(record, { host: '192.168.1.30', port: 8765 });
  await s.unpair();
  assert.equal(kindle.peers.size, 0);
  await rejectsWith(s.library(), 'unknown-peer');
});

test('re-pairing the same computer replaces its entry and ends its old session', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const link = core.createLink({ send: sendTo(kindle), now: time.now, sleep: time.sleep });
  const computerId = core.newDeviceId();
  const one = await pairUp({ kindle, link, computerId });
  const s1 = link.session(one.record, { host: '192.168.1.30', port: 8765 });
  await s1.library();
  const two = await pairUp({ kindle, link, computerId });
  assert.equal(kindle.peers.size, 1);
  assert.equal(kindle.sessions.size, 0, 'the old entry\'s session ended');
  await rejectsWith(s1.library(), 'unknown-peer');
  assert.equal((await link.session(two.record, { host: '192.168.1.30', port: 8765 }).library()).revision, 'r1');
});

test('older and newer peers: stable refusals both ways', async () => {
  const time = fakeTime();
  // A 2.4 Kindle answers /link/v2/ routes with plain text.
  const oldKindle = async ({ path }) => ({ status: 404, headers: { 'content-type': 'text/plain' }, body: Buffer.from('not found') });
  const link = core.createLink({ send: oldKindle, now: time.now, sleep: time.sleep });
  const attempt = link.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' });
  await rejectsWith(attempt.begin(), 'old-kindle');
  // The new Kindle's answer to a 2.4 computer's request: a fixed English sentence, whatever the method.
  const kindle = new Kindle({ time });
  for (const [method, path] of [['GET', '/link/manifest'], ['POST', '/link/pair/begin?v=1'], ['POST', '/link/send']]) {
    const res = await kindle.handle({ method, path, headers: {}, body: Buffer.alloc(0), remoteAddress: '192.168.1.20' });
    assert.equal(res.status, 403);
    assert.equal(res.body.toString(), OLD_COMPUTER_TEXT);
    assert.ok(!/off/i.test(res.body.toString()), 'the 2.4 client reads "off" in a 403 as Link turned off');
  }
  // A later version's routes get a JSON refusal this module reads as newer-kindle.
  const v3 = async () => json(400, { error: 'version' });
  const link3 = core.createLink({ send: v3, now: time.now, sleep: time.sleep });
  await rejectsWith(link3.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' }).begin(), 'newer-kindle');
  // No answer at all.
  const down = core.createLink({ send: async () => { throw Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }); }, now: time.now, sleep: time.sleep });
  await rejectsWith(down.pair({ host: '192.168.1.30', port: 8765, computerId: core.newDeviceId(), computerName: 'Test Computer' }).begin(), 'offline');
});

test('requests carry only the headers the Kindle\'s gate takes', async () => {
  const time = fakeTime();
  const kindle = new Kindle({ time });
  const log = [];
  const link = core.createLink({ send: sendTo(kindle, { log }), now: time.now, sleep: time.sleep });
  const { record } = await pairUp({ kindle, link });
  await link.session(record, { host: '192.168.1.30', port: 8765 }).library();
  for (const r of log) {
    assert.equal(r.method, 'POST');
    assert.ok(/^\/link\/v2\/[a-z/-]+$/.test(r.path), r.path);
    const names = Object.keys(r.headers).sort();
    const sealedRoute = !/pair|session\/(start|confirm)/.test(r.path);
    const want = sealedRoute ? ['connection', 'content-length', 'content-type', 'host', 'x-link-counter', 'x-link-session'] : ['connection', 'content-length', 'content-type', 'host'];
    assert.deepEqual(names, want, r.path);
    assert.equal(Number(r.headers['content-length']), r.body.length);
  }
});

// ---- run ----

for (const t of tests) {
  try {
    await t.fn();
    passed++;
    console.log(`ok ${passed + failed} - ${t.name}`);
  } catch (e) {
    failed++;
    console.log(`not ok ${passed + failed} - ${t.name}\n${String(e && e.stack).split('\n').map((l) => '    ' + l).join('\n')}`);
  }
}
console.log(`test.mjs (Node ${process.versions.node}): ${passed} passed, ${failed} failed`);
process.exit(failed === 0 ? 0 : 1);

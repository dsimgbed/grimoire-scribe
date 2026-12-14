# Link protocol (grimoire-link/2)

How Grimoire on a Kindle and a paired computer (Napture) find each other, pair once, and then talk over an
encrypted session on the local network. This document is the contract for both sides: the Kindle side in this
repository (`rust/src/link.rs`, `rust/src/linkhttp.rs`, `rust/src/linkfind.rs`) and the computer side in
Napture, whose protocol core is `docs/link-protocol/js/grimoire-link-core.js` (MIT, written from this
document). `docs/link-protocol/vectors.json` holds test vectors for every derived value;
`docs/link-protocol/check-vectors.mjs` (Node built-ins only), `docs/link-protocol/rust-check/` (the crates the
Kindle side uses) and `docs/link-protocol/js/test.mjs` (the computer's module) all reproduce them.

Status: final candidate. Nothing on the Kindle side is implemented yet. This version replaces the link that
Grimoire 2.4 shipped, which speaks an older, incompatible protocol; section 16 says how the two meet and how
pairings move over.

Contents:

1. Overview, goals and threat model
2. Notation and primitives
3. Identities and names
4. Discovery
5. Pairing
6. Keys and peers
7. Sessions
8. Sealed messages
9. Operations
10. Errors
11. Limits
12. Primitives and crates
13. Test vectors
14. Rust API contract
15. Checklist for Napture
16. Versions, older peers and migration
17. Known limits

"The Kindle" means the device that runs Grimoire. "The computer" means the paired desktop app. "Must" marks a
rule a conforming side follows without exception. "Chosen:" marks a product choice made for this version, which
a later version may change without changing the protocol.

## 1. Overview, goals and threat model

The link lets a paired computer read the Kindle's Library (the listing, covers, page images, folder icons), hear
when it changes, start Live view after the Kindle's user allows it, and offer a PDF that the Kindle takes only
after its user says yes. Nothing else crosses the link: no notebook is written from the computer, there is no
input into the Kindle, and there is no screenshot route.

The design in brief:

- **Pairing is numeric comparison with a commitment.** The user opens a pairing card on the Kindle. Both sides
  use fresh X25519 keys and fresh randoms. The computer commits to its random and key before it sees the
  Kindle's; the Kindle reveals its own only once it holds that commitment. Both screens then show a 6-digit
  number computed from the whole transcript, and the user confirms on both that the numbers match. A machine in
  the middle wins with probability at most 1 in 10^6 per attempt the computer starts, and the computer starts an
  attempt only when its user asks (section 5.6).
- **One long-term key per paired computer**, derived from the pairing, kept on the Kindle in Grimoire's private
  state folder (never in the storage USB exposes) and on the computer under the operating system's key store.
- **Sessions without clocks.** A session starts with a challenge and response: fresh randoms and fresh X25519
  keys from both ends, authenticated by the long-term key from the first message on. Session keys come from both
  the long-term key and the fresh exchange, so a long-term key read later does not open sessions recorded before.
- **Requests and answers are sealed** with AES-256-GCM, in records of at most 64 KiB, each with a nonce made
  from a direction byte, a per-session request counter and a record index, and a flag on the last record so that
  a cut body is detected. The Kindle keeps the highest counter seen (with a small window for requests that arrive
  out of order) and refuses a repeat. What stays in the clear is listed in section 8.5.
- **The Kindle asks its user** before it pairs, before it takes a PDF, and every time a computer starts Live
  view. Live view over the link is watch only.
- **The pairing card is the only way in.** With the card closed, no request from an unpaired host changes
  anything on the Kindle, and the Kindle broadcasts nothing.

Live view in this version: the computer starts it over the encrypted channel (the Kindle's question, and the
short-lived session token that answers it), but then loads Grimoire's own Live view page from the Kindle, as a
phone or a browser does, and **that page and its frames are not encrypted**. Encrypted Live view is a later step.
Section 17 lists this with the other known limits.

Transport: HTTP/1.0 or HTTP/1.1, one request per connection, to the port the Kindle's share server uses (the same
port as Share), on the local network. Discovery uses UDP port 47823. The link works only while its Settings row is
on and the Kindle is awake.

### 1.1 Goals

1. Only a computer that the Kindle's user paired, by comparing the number on both screens, can read the Library,
   offer a PDF or start Live view.
2. Everything the link carries after pairing is confidential and authenticated against anyone on the local
   network, passive or active, except what section 8.5 lists (and Live view's page and frames, section 17).
3. Nothing enters the Kindle's library without its user's yes for that PDF. The screen reaches a computer only
   through Live view, after its user's yes each time, and never while a private screen is up.
4. No web page, in any browser on the network or on the computer itself, can drive the link or read its answers.
5. A host on the network cannot make the link spend the Kindle's main thread, battery, connections or storage
   beyond fixed limits.
6. Forget ends a computer's access at once, including work it already started.

### 1.2 Threat model

The attackers considered:

- **Any host on the local network.** It can read every packet, inject, replay, drop and reorder, and put itself in
  the middle (by spoofed discovery or by redirecting traffic). It can open as many connections as it likes.
- **A web page** in any browser on that network, including the computer's own browser and Napture's own tabs.
- **Another program on the computer**, running as the same user. Section 6.2 says how far the key store keeps a
  long-term key from it; on some systems it does not.
- **A later thief of a long-term key**, from either side. Forward secrecy keeps sessions recorded before the theft
  closed; section 7.5 says what the key gives from then on.

Out of scope: a compromised operating system on either side, root access on the Kindle, physical access, traffic
analysis beyond what section 8.5 lists, and denial of service by a host that can drop packets (it always can).

## 2. Notation and primitives

### 2.1 Encodings

| Notation | Meaning |
| --- | --- |
| `a \|\| b` | concatenation of byte strings |
| `u8(x)`, `u16be(x)`, `u32be(x)`, `u64be(x)` | x as 1, 2, 4 or 8 bytes, big-endian (`u64be(b)` of 8 bytes: their value) |
| `lp(x)` | `u16be(len(x)) \|\| x`: a length-prefixed field (len(x) at most 65535) |
| `x[a..b]` | bytes a (inclusive) to b (exclusive) of x |
| hex | lowercase hexadecimal, two digits a byte, no prefix |
| `"text"` | the ASCII bytes of the text, no terminator |

Messages that are not sealed are JSON objects (UTF-8). Binary values in JSON are lowercase hex strings of the
exact length given; a receiver refuses any other length or any other character. (Node's `Buffer.from(s, 'hex')`
does not refuse bad input by itself: check `^[0-9a-f]{N}$` first.)

JSON rules:

- A receiver refuses a body with a member it needs missing or of the wrong type.
- **The Kindle's reader** also refuses a member given twice, and reads integers (`v`, `page`, `size`) only as a
  plain non-negative integer token within the stated bound: no fraction, no exponent, no sign, no leading zero.
- **The computer** parses with `JSON.parse`, which keeps the last of two equal members and accepts `2.0` as 2. It
  checks every decoded value's type and range (`Number.isInteger` and the bounds) instead. Only one parser reads
  each message, so the two rules never disagree about one text.
- A sealed request's head is JSON followed by spaces (section 8.3); the Kindle's reader accepts trailing white
  space.

### 2.2 Primitives

| Name | Definition |
| --- | --- |
| `H(x)` | SHA-256 (FIPS 180-4) |
| `HMAC(k, x)` | HMAC-SHA256 (RFC 2104) |
| `HKDF(ikm, salt, info, L)` | HKDF-SHA256 (RFC 5869): Extract with salt, then Expand with info to L bytes. Node's `crypto.hkdfSync('sha256', ikm, salt, info, L)` is exactly this. |
| `X25519(k, u)` | RFC 7748. The all-zero result (a low-order public key) is refused: the step that computed it fails. A public key that is not reduced mod p is accepted, and its raw bytes are what any transcript holds. |
| `pub(k)` | `X25519(k, 9)`: the public key of secret k |
| `AEAD(key, nonce, aad, p)` | AES-256-GCM (NIST SP 800-38D): 32-byte key, 12-byte nonce, 16-byte tag appended to the ciphertext |

Every comparison of a MAC, a commitment or a tag takes the same time wherever the inputs differ
(`subtle::ConstantTimeEq` on the Kindle, `crypto.timingSafeEqual` on the computer, after an equal-length check on
public lengths). Randomness comes from the operating system: `/dev/urandom` on the Kindle
(`util::random_fill`), `crypto.randomBytes` on the computer. A side that cannot get randomness refuses the step.

### 2.3 Labels

Every label is ASCII, starts with `grimoire-link/2 `, and appears in exactly one place:

| Label | Used for |
| --- | --- |
| `grimoire-link/2 commit` | the computer's commitment |
| `grimoire-link/2 pair` | the pairing transcript |
| `grimoire-link/2 number` | the 6-digit number |
| `grimoire-link/2 pair confirm key` | the key of the pairing's confirm MACs |
| `grimoire-link/2 link key` | the long-term key |
| `grimoire-link/2 peer id` | the peer id |
| `grimoire-link/2 computer confirms`, `grimoire-link/2 kindle confirms` | the pairing's confirm MACs |
| `grimoire-link/2 start key`, `grimoire-link/2 start` | the tag that authenticates a session start |
| `grimoire-link/2 session` | the session transcript |
| `grimoire-link/2 session id` | the session id |
| `grimoire-link/2 computer to kindle`, `grimoire-link/2 kindle to computer` | the two session keys |
| `grimoire-link/2 session confirm key` | the key of the session's MACs |
| `grimoire-link/2 kindle session`, `grimoire-link/2 computer session` | the session's MACs |
| `grimoire-link/2 record` | the associated data of every sealed record |
| `grimoire-link/2 find key`, `grimoire-link/2 find`, `grimoire-link/2 here` | finding a paired Kindle |

### 2.4 The version

This protocol is version 2. The version appears in four places, and a side speaks exactly one version: the
label prefix `grimoire-link/2 ` (and the byte `u8(2)` in both transcripts), the routes `/link/v2/...`, the
member `"v": 2` in the plain messages that carry it, and the `/2` of every datagram's prefix. There is no
negotiation. Version 1 is the wire protocol Grimoire 2.4 shipped (prefix `GRIMOIRE-LINK/1 `, probe
`GRIMOIRE-LINK-PROBE/1`, routes under `/link/` without a version); it shares nothing with this one. A later
version changes all four. Section 16 says what each side says to a peer of another version.

## 3. Identities and names

**Device ids.** Each side makes a 16-byte random device id once and keeps it (the Kindle in its peer file,
section 6.1; the computer in its settings). Device ids are not secret. They go into the pairing transcript, so the
number covers them.

**Names.** Each side sends a display name: the Kindle its link name (the model's name, "Kindle Scribe", unless its
user renamed it), the computer a name its user recognises (the computer's name, say). The name is the UTF-8
encoding of the decoded JSON string; a JSON escape that decodes to a surrogate (a lone `\ud800`, say) makes the
whole message malformed. A name on the wire must be:

- valid UTF-8, 1 to 64 Unicode scalar values and at most 128 bytes;
- free of these scalars: controls (U+0000 to U+001F, U+007F to U+009F); line and paragraph separators (U+2028,
  U+2029); and format characters other than U+200C and U+200D, which this version fixes as the list U+00AD,
  U+0600 to U+0605, U+061C, U+06DD, U+070F, U+0890, U+0891, U+08E2, U+180E, U+200B, U+200E, U+200F, U+202A to
  U+202E, U+2060 to U+2064, U+2066 to U+206F, U+FEFF, U+FFF9 to U+FFFB, U+110BD, U+110CD, U+13430 to U+1343F,
  U+1BCA0 to U+1BCA3, U+1D173 to U+1D17A, U+E0001, U+E0020 to U+E007F (bidirectional controls, invisible
  separators and tag characters among them). The list is fixed here, not taken from a Unicode version, so that
  both sides refuse the same names forever;
- without, as its first or last scalar, white space (U+0020, U+00A0, U+1680, U+2000 to U+200A, U+202F, U+205F,
  U+3000) or a joiner (U+200C, U+200D). Joiners stay allowed between other characters, where scripts and emoji
  sequences need them.

The sender cleans its own name to these rules before it sends it (Napture: `cleanName` in the module, which also
puts it in NFC). **A receiver refuses a name that breaks them; it never repairs or normalises one**, so that both
sides hash exactly the same bytes: a name in NFD is valid, and gives another number than the same name in NFC.
A name is shown as text, never interpreted as markup. Names are not authenticated until the user compares the
number (section 5.6).

## 4. Discovery

Discovery only tells a computer where to send requests. Nothing it says is trusted: pairing and sessions
authenticate everything that matters.

### 4.1 While the pairing card is open

The Kindle broadcasts, every 2 s, to `255.255.255.255:47823`:

```
GRIMOIRE-LINK-CARD/2 {"v":2,"name":"<the Kindle's name>","port":<the HTTP port>}
```

(at most 256 bytes: the JSON escapes only `"` and `\`, the only characters of a valid name that need it). It
answers a **card probe** from any address with the same text, unicast to the probe's source. A card probe is
exactly 256 bytes: `GRIMOIRE-LINK-PROBE/2` followed by 235 spaces. A probe of any other length or content is
ignored, so an answer is never larger than the probe that asked. The Kindle answers at most 4 card probes a
second in all and 1 a second per source address. Outside the card it sends neither and ignores card probes, and
so it does once the card's attempt reached the comparison or ended (that card takes no other computer).

The local network learns, while the card is open: that a Grimoire device with this name is at this address and
port and is pairing now. A host that spoofs an announcement can at most offer itself as a pairing target; the
comparison of the number defeats it (section 5.6). The computer shows each candidate with its address.

### 4.2 Finding a paired Kindle

A paired computer that has lost the Kindle's address (a new lease, say) sends, by broadcast and to the last known
address, to UDP port 47823:

```
GRIMOIRE-LINK-FIND/2 <hex r> <hex t>
```

where `r` is 16 fresh random bytes and `t = HMAC(K_find, "grimoire-link/2 find" || r)[0..16]`, with
`K_find = HKDF(LTK, peer_id, "grimoire-link/2 find key", 32)` (LTK and peer_id from section 5.3).

The Kindle, while its row is on and it is awake, takes find probes in this order, so that unauthenticated traffic
costs it little:

1. At most 32 datagrams a second in all reach any check, and at most 4 a second from one source address; the
   rest are dropped unread. A datagram over 512 bytes is dropped.
2. The text must parse as above, with `r` and `t` of exactly 32 hex digits each.
3. An `r` among the last 64 that matched is dropped (before any HMAC).
4. `t` is checked against the find key of every paired computer (constant time, all of them).
5. On a match, `r` joins the 64 remembered, and the Kindle answers (at most 4 answers a second), unicast to the
   probe's source address and port:

```
GRIMOIRE-LINK-HERE/2 <port in decimal> <hex a>
```

with `a = HMAC(K_find, "grimoire-link/2 here" || r || u16be(port))[0..16]`. The answer is shorter than the probe.

The computer accepts a HERE only for an `r` it sent in the last 5 s, checks `a`, then starts a session with that
address (section 7), which authenticates the Kindle again.

The local network learns from finds: that some host looks for something with this prefix, and that a host
answered with a port. The tags are not linkable to a peer without its key.

### 4.3 Other datagrams

The Kindle ignores every other datagram on 47823, the 2.4 probe `GRIMOIRE-LINK-PROBE/1` included, and sends no
2.4 datagram (`GRIMOIRE-LINK/1 ` announcements, `GRIMOIRE-LINK-EVENT/1` change events). It sends nothing by
broadcast outside the pairing card.

The computer may send the 21-byte 2.4 probe `GRIMOIRE-LINK-PROBE/1` beside the card probe while it looks for a
Kindle to pair, only so that a Kindle still on 2.4 answers (it answers that probe at any time) and the computer can
tell its user to update Grimoire on it (section 16.2). It never pairs with such a Kindle.

## 5. Pairing

### 5.1 The pairing card

- The user opens the card from Grimoire's Settings, under the Link to Napture row (Pair a computer). Nothing else
  opens it, and no request can. It does not open while 8 computers are paired (the user forgets one first).
- When it opens, the card makes the attempt's X25519 secret `k_K` and 32-byte random `N_K`. They never leave the
  card's memory except as `pk_K = pub(k_K)` and `N_K` in the answer to the one P1 it accepts, after it holds that
  P1's commitment, and they are erased when the attempt ends.
- The card accepts **one pairing attempt**. The attempt ends, and the card stops accepting pairing requests, on:
  the user's Cancel or close; a mismatch (a commitment, a key or a MAC that does not check); a second
  well-formed P1; a cancel from the computer; 120 s after the card opened without a stored pairing; sleep; the
  row going off; a failure to store. A new attempt needs the card opened again.
- **The number is drawn on the card and nowhere else**: never in a toast, a notice, a log line, an HTTP answer or
  Live view. While the card is up, Live view's state is `LIVE_PAIRING` (nothing of the screen is streamed), as
  for Share's pairing card. The card shows the number and the computer's name together, only after a valid
  reveal, and says to confirm only if the computer shows the same number. Its Confirm takes input only about 1 s
  after the number appears (counted from when its frame reached the screen; a contact that came down sooner does
  not confirm).
- The number is not a secret (anyone who saw the messages can compute it). It is shown only on the two screens so
  that the comparison stays the user's own act.
- With the card closed, every pairing route answers `403 no-card` and changes nothing, except the after-pairing
  answers of section 5.2.
- Chosen: the card's wording. While it waits: "On your computer, open Napture and pair with this Kindle. A number
  shows here and on the computer." Beside the number: "Pair with <the computer's name>? Confirm only if the
  computer shows the same number.", with Confirm and Cancel. It names no Napture version: a computer too old for
  this Kindle is told so by section 16.1.

### 5.2 Messages

All pairing routes are `POST`, `Content-Type: application/json`, body at most 1024 bytes, answer JSON. They pass
the gate of section 8.1 first; then the Kindle parses the body, and a malformed body answers `400 bad-request` and
changes nothing (a malformed P1 does not end an attempt). `ps` is the pairing session id, 16 random bytes the
Kindle makes when it accepts a P1.

**P1. `POST /link/v2/pair/begin`** (the computer, first):

```json
{"v": 2, "id": "<id_C, 32 hex>", "name": "<name_C>", "pub": "<pk_C, 64 hex>", "commit": "<64 hex>"}
```

where `pk_C = pub(k_C)` for a fresh secret `k_C`, `N_C` is 32 fresh random bytes, and
`commit = H("grimoire-link/2 commit" || pk_C || N_C)`. `N_C` is not sent. Answer:

```json
{"v": 2, "ps": "<32 hex>", "id": "<id_K>", "name": "<name_K>", "pub": "<pk_K>", "random": "<N_K, 64 hex>"}
```

**P3. `POST /link/v2/pair/reveal`**: `{"ps": "<ps>", "random": "<N_C, 64 hex>"}`. The Kindle checks that
`H("grimoire-link/2 commit" || pk_C || N_C)` equals `commit` (constant time), then computes the transcript, the
number and the keys (section 5.3), shows the number and answers `{"state": "compare"}`.

**P4. `POST /link/v2/pair/confirm`** (the computer, after its user pressed Confirm):
`{"ps": "<ps>", "mac": "<mac_C, 64 hex>"}`. If its own user has already confirmed, the Kindle stores the pairing
(section 6.1) and answers `{"state": "done", "mac": "<mac_K>"}`; otherwise it remembers the computer's
confirmation and answers `{"state": "waiting"}`.

**P5. `POST /link/v2/pair/status`**: `{"ps": "<ps>"}`. Answers `{"state": "compare"}` (no valid P4 yet),
`{"state": "waiting"}` (the computer confirmed, the Kindle's user has not) or `{"state": "done", "mac": "<mac_K>"}`.

**Cancel. `POST /link/v2/pair/cancel`**: `{"ps": "<ps>"}`. Answers `{"state": "cancelled"}`.

What each message does in each state of the attempt (anything not listed changes nothing):

| Message | State of the attempt | Effect and answer |
| --- | --- | --- |
| P1 | card open, no attempt yet | the attempt begins; the answer above |
| P1 | an attempt under way | the attempt ends (another computer); `409 busy` |
| P1 | the attempt ended, or done | `409 busy` |
| P3 | after P1, no reveal yet | commitment fails: ends, `403 commit`; X25519 result all zero: ends, `403 key`; else `compare` |
| P3 | a reveal was taken | `409 order` |
| P4 | before the reveal | `409 order` |
| P4 | comparing (with or without the Kindle's Confirm) | wrong `mac_C`: ends, `403 mac`; right: `waiting`, or the store and `done` |
| P4 | done | right `mac_C`: the same `done` answer again; wrong: `403 mac`, the pairing stays |
| P5 | before the reveal | `409 order` |
| P5 | after the reveal | the state as above; a P5 for this `ps` within 400 ms of the last: `429 slow` |
| Cancel | before done | ends (the computer cancelled); `{"state": "cancelled"}` |
| Cancel | done | `409 order`; the pairing stays (the computer uses unpair, section 9.8) |
| any | `ps` not the current attempt's | `409 order` while a card is open, else `403 no-card` |
| any | the attempt ended without a pairing | `410` with the reason: `cancelled`, `mismatch`, `timeout`, `busy`, `asleep`, `off`, `storage` |

**After a pairing**, the attempt's done state is kept for 30 s after the store, whether or not the card is still
up and whatever its 120 s timer says (a pairing stored at 119 s keeps its 30 s). In that window P4 and P5 with its
`ps` answer `done` with `mac_K`, so that a computer that missed the answer gets it. After the window they answer
as for an unknown `ps`.

The Kindle releases `mac_K` only after its user confirmed, a valid `mac_C` arrived, and the pairing is stored
durably. A computer that holds a valid `mac_K` therefore knows the Kindle kept the pairing.

### 5.3 Derivations

```
T     = lp("grimoire-link/2 pair") || lp(u8(2)) || lp(id_K) || lp(name_K) || lp(id_C) || lp(name_C)
        || lp(pk_K) || lp(pk_C) || lp(N_K) || lp(N_C)
th    = H(T)
number = u64be(H("grimoire-link/2 number" || th)[0..8]) mod 1000000     6 digits, zeros kept: "012 345"

DH    = X25519(k_K, pk_C) = X25519(k_C, pk_K)                             refused if all zero
K_pc  = HKDF(DH, th, "grimoire-link/2 pair confirm key", 32)
LTK   = HKDF(DH, th, "grimoire-link/2 link key", 32)                      the long-term key
peer_id = HKDF(DH, th, "grimoire-link/2 peer id", 16)
mac_C = HMAC(K_pc, "grimoire-link/2 computer confirms" || th)
mac_K = HMAC(K_pc, "grimoire-link/2 kindle confirms" || th)
```

Names in T are the UTF-8 bytes of section 3. The ids, keys and randoms are the raw bytes.

### 5.4 The order each side enforces

The computer:

1. **Starts an attempt only on an explicit action of its user** (choosing a Kindle and pressing Pair). It never
   starts or retries an attempt or a pairing step by itself (no retry loop, no reconnect timer), never runs two
   attempts at once, and starts at most 3 attempts a minute.
2. Makes fresh `k_C` and `N_C` for each attempt, and never reuses them.
3. Sends P1, and waits for its answer. Any failure from here on (an error answer, a malformed answer, a key or
   MAC that does not check, a timeout, a dropped connection) ends the attempt: the computer shows it as a failure
   and waits for a new action of its user.
4. Computes the number as soon as it holds a well-formed P1 answer, and shows it at once with the Kindle's name
   from that answer, before it sends P3. It sends P3 (revealing `N_C`) only to that answer's `ps`, and never
   reveals `N_C` to anything else.
5. Enables Confirm only after P3 succeeded (the Kindle then shows its number), and sends P4 only after its user
   pressed Confirm. It may send the same P4 again (same `mac_C`) if P5 says `compare`, and polls P5 every 500 ms.
   Cancel sends the cancel route and ends the attempt.
6. Treats a `mac_K` that does not check as a message nobody authenticated: it keeps polling until 150 s after P1,
   then gives up. It stores the pairing only after its user's Confirm and a `mac_K` that checks.

The Kindle:

1. Accepts P1 only with its card open and no attempt begun; a second P1 ends the attempt.
2. Reveals `pk_K` and `N_K` only in the answer to the one P1 it accepted, after it holds `commit`.
3. Accepts one reveal, and checks it against the commitment before computing anything from it.
4. Shows the number only after a valid reveal; takes Confirm only while the number is shown.
5. Stores the pairing only after its user's Confirm and a valid `mac_C`, and releases `mac_K` only after the store.

### 5.5 Storing

Each side keeps, for this pairing: `LTK`, `peer_id`, the other side's device id and name, and the date of pairing
(display only). Everything else (`k_K`, `k_C`, `N_K`, `N_C`, `DH`, `K_pc`) is erased when the attempt ends. A
computer already paired with this Kindle replaces the older pairing only after the new one is complete. The
Kindle replaces an older entry with the same computer device id once the new pairing is stored; the replacement
is a Forget of the old entry (section 6.4), so its live session, half-open session and everything they started
end.

### 5.6 Security argument

The goal: if the user confirms matching numbers on both screens, the two sides share an LTK that no third party
knows, and each side holds the other's real name and device id.

A passive observer sees `pk_C`, `pk_K` and everything else in clear, but not `k_C`, `k_K` or `DH`, so it cannot
compute `K_pc` or `LTK` (the X25519 assumption).

An active attacker M between the computer C and the Kindle K must replace at least one public key to learn an LTK
(if it relays both keys unchanged, C and K share a DH M cannot compute). Then the transcript C hashes, `T_C`,
differs from the one K hashes, `T_K`. M succeeds only if `number(T_C) = number(T_K)`. Each transcript contains one
random M cannot predict at the time it must fix its own inputs to that leg:

- On the C leg, M must send its key and random (the answer to C's P1) before C reveals `N_C` (rule C4), and C's
  commitment hides `N_C` (32 random bytes behind SHA-256). So `T_C`, once complete, contains a value M chose its
  inputs without knowing.
- On the K leg, M must commit to its key and random (its P1 to K) before K reveals `N_K` (rule K2), and the
  commitment binds M to them (collision resistance of SHA-256): M can only open it one way. `N_K` is made when
  the card opens and is revealed only after K holds the commitment, which is as good as making it then.

Whichever leg M completes first, the other leg's number is then the output of SHA-256 on an input that includes a
fresh 256-bit random M did not know when it fixed its own part of that transcript. With SHA-256 modelled as a
random function, each pair of legs matches with probability at most 1/10^6 (the reduction of a 64-bit value mod
10^6 adds a bias under 10^-13).

K takes one P1 and one reveal per card opening. C, though, could run several attempts while one card is open, and
M gets an independent draw from each: it can abort every attempt whose number does not match K's. So:

    Pr[M pairs with both sides during one card opening] <= A x 10^-6

where A is the number of attempts C starts while that card is open. Rule C1 makes A the number of times the user
pressed Pair (and at most 3 a minute). Rule C4 shows C's number before C reveals `N_C`, so an attempt M aborts
still puts a number on the computer's screen that the Kindle does not show.

What the comparison does not cover: a user who confirms on the Kindle without a matching number on the computer
pairs whatever computer sent the accepted P1. The card's wording, and showing the number only beside its question,
are there for that.

The confirm MACs prove that both sides derived the same `K_pc` (so the same `th` and `DH`) before either stores
anything, and make each side's store depend on the other user's Confirm. Names and device ids are in `T`, so a
match of the numbers authenticates them too.

## 6. Keys and peers

### 6.1 On the Kindle

- Folder: `<state_base>/link/`, where `state_base` is Grimoire's private state folder (`userfonts.rs`
  `state_base()`: `/var/local/grimoire` on the Kindle; on other builds, the folder the `GRIMOIRE_STATE` variable
  names). Made with mode 0700, opened without following links, and checked to be Grimoire's own and writable by
  no one else (`own_dir`), as the font verdicts' folder is. Nothing of the link is kept under the storage USB
  exposes, so device backups of that storage carry no keys.
- A build with no `state_base` has no link: the row is hidden and every link route answers `403 off`.
- File: `<state_base>/link/peers`, mode 0600. Every operation is relative to the opened folder's descriptor
  (`openat`, `renameat`, `fsync` of the folder). A write first removes a temporary file a crash may have left,
  then makes a new one with `O_CREAT | O_EXCL | O_NOFOLLOW` and mode 0600, writes it, `fsync`s it, renames it over
  the old one, and `fsync`s the folder. A read takes at most 8 KiB. A file whose mode or owner is wrong, or that
  does not read, is not used (the link reports it and pairs nothing until it is fixed or forgotten all). A write
  that fails is tried again 5 s later, then after twice as long each time, at most 10 minutes apart, until one
  succeeds.
- Format (internal, this side only):

```
grimoire-link-peers 2
device <id_K hex>
peer <peer_id hex> <LTK hex> <id_C hex> <paired unix s> <last seen unix s> <name, hex of its UTF-8>
```

- At most 8 peers.
- The last-seen date is kept in memory and written lazily: with the next write the file needs anyway, and at most
  once an hour. A session start never writes the file.
- Each entry has a generation in memory, raised on every change to it (a replacement, a Forget). Section 7.1 uses
  it.
- Dates are for display only. No decision of the protocol reads a clock.

### 6.2 On the computer

The LTK is encrypted with the operating system's key store (Electron `safeStorage`) before it is written
anywhere; the settings hold only the encrypted value. A computer that has no key store refuses to pair (section
15). Ephemeral secrets and session keys never leave memory.

What the key store protects against depends on the system. Where the store binds an item to the app's code
signature, another program of the same user cannot read it, as long as Napture refuses to run foreign code (the
packaging items of section 15). Where the store answers any program of the same user, such a program can read the
LTK. Section 7.5 says what the LTK then gives.

### 6.3 The peer list and the link mark

Each Kindle entry shows: the computer's name, when it paired, when it was last in a session (or never), and
whether it is in a session now. The peer id is the entry's identity. While any session is live, the Kindle shows
a small link mark where the user sees it outside Settings, so that a session nobody expects can be noticed.

### 6.4 Forget, forget all, and the row

- **Forget** removes the peer's entry (the file rewritten atomically, the key erased from memory) and at once
  ends everything that belongs to that peer: its half-open session, its live session, its Live view token and
  every viewer connected with it, its queued and running renders, its held events answer, and any PDF it offered,
  that was accepted, or that is coming in (the partial file removed). Their connections close and their children
  stop. If the file cannot be written, the peer is forgotten in memory all the same (nothing of it can start
  again), the Kindle says the list is not saved yet, and the write is tried again as section 6.1 says; a restart
  before it succeeds brings the entry back.
- **Forget all** does the same for every peer. It also replaces a file that did not read, which stays unused until
  the new one is written.
- **The row going off** ends every session and half-open session with all of the above, closes the pairing card
  (the attempt ends as `off`) and any PDF or Live view question, stops discovery and finds, and makes every link
  route answer `403 off`. **It keeps the keys**: turning the row on again lets paired computers start sessions
  again. The list of paired computers with Forget and Forget all stays reachable under the row while it is off.
- **Sleep** does the same as the row going off for sessions, questions, the card and Live view, and keeps the
  keys.
- **Unpair from the computer** (`/link/v2/unpair`, section 9.8) is Forget for that peer, asked by the peer itself.

### 6.5 Secrets in memory and in child processes

- All link secrets (every peer's LTK, every session's keys, half-open sessions' keys, an open card's `k_K` and
  `N_K`) live in one structure, never cloned, with keys zeroed when they go. The hash and HMAC states that derive
  them are zeroed when they go as well.
- **Every child process that forks without exec wipes them as its first act** (`link::wipe_in_child(keep)`): a
  render child keeps only the one sealer of its answer; a Live view viewer child keeps nothing (Live view is not
  sealed in this version); a background job child keeps nothing. A child that execs does so at once, before any
  other work. The wipe also zeroes the unused stack below the child's frame (copies the parent's calls left
  there), and a child that finds the link's or the server's state held as it forked, so that no wipe can be sure,
  exits at once.
- `LinkSealer` is neither `Clone` nor `Copy`. The parent drops its `LinkRender` (and so its sealer) right after a
  fork succeeds. If the fork fails, the parent renders nothing in the main process: it seals the error `busy`
  itself and answers. A render that times out in the parent closes its connection and never seals.
- The main process sets `RLIMIT_CORE` to 0 while the link holds keys, so a crash writes no key to a core file.

### 6.6 Migration from 2.4

The first start of a build with this protocol deletes the 2.4 link's key file (`<state_base>/link/state` and its
temporary file), which holds that link's X25519 secret and every 2.4 link key, and the folder
`<store_root>/.link/` that builds before 2.4 kept on USB storage, if it is still there. Pairings made with 2.4 are
not carried over: computers pair again (section 16.3). A device backup of USB storage taken while a pre-2.4 build
was paired holds that build's keys; Forget on the computer side and pairing again makes them worthless.

Chosen: the Link to Napture row shows a one-time note, "Link to Napture: pair computers again", from the start that
deleted the 2.4 files until the row or Pair a computer is next used.

## 7. Sessions

### 7.1 Start

**Start request: `POST /link/v2/session/start`** (plain JSON):

```json
{"v": 2, "random": "<nc, 64 hex>", "pub": "<E_C, 64 hex>", "tag": "<32 hex>"}
```

`nc` is 32 fresh random bytes, `E_C = pub(e_C)` for a fresh secret `e_C`, and `tag` authenticates the request
under the LTK (section 7.2). The start carries no peer id: the tag tells the Kindle which peer sent it.

The Kindle takes a start in this order, and does no X25519 work until the request has proved it comes from a
paired computer:

1. The gate (section 8.1), then a well-formed body (`400 bad-request`).
2. The tag is computed under the start key of every paired computer and compared with the request's (constant
   time, all of them). No match: `403 unknown-peer`.
3. An `nc` among the last 64 this peer sent: `409 replay`.
4. At most 8 starts a second, in all, get past this point: else `503 full`.
5. The Kindle makes 32 random bytes `ns` and a fresh secret `e_K`, computes the session (section 7.2; an all-zero
   ephemeral result: `403 key`), and keeps it as this peer's half-open session, in place of any half-open session
   the same peer had. It answers:

```json
{"v": 2, "sid": "<sid, 32 hex>", "random": "<ns, 64 hex>", "pub": "<E_K, 64 hex>", "mac": "<mac_sK, 64 hex>"}
```

The computer computes the same values, checks that `sid` equals its own, and checks `mac_sK` (constant time). A
failure discards the start; it never uses a session it could not verify.

**Confirm: `POST /link/v2/session/confirm`**: `{"sid": "<sid>", "mac": "<mac_sC, 64 hex>"}`. The Kindle:

1. finds the half-open session with that `sid` (unknown or older than 10 s: `401 no-session`);
2. checks that its peer's entry still exists with the generation it had at the start (else the half-open session
   goes, `403 unknown-peer`);
3. checks `mac_sC` (constant time; wrong: `403 mac`, and the half-open session stays until its 10 s);
4. makes the session live, ends any older live session of the same peer, notes the last-seen date (in memory),
   and answers `{"ok": true}`.

`e_K` and `e_C` are erased as soon as the keys are derived.

### 7.2 Derivations

```
K_start = HKDF(LTK, peer_id, "grimoire-link/2 start key", 32)
tag     = HMAC(K_start, "grimoire-link/2 start" || nc || E_C)[0..16]

Ts      = lp("grimoire-link/2 session") || lp(u8(2)) || lp(peer_id) || lp(nc) || lp(ns) || lp(E_C) || lp(E_K)
ths     = H(Ts)
DH_e    = X25519(e_K, E_C) = X25519(e_C, E_K)                             refused if all zero
IKM_s   = LTK || DH_e
sid     = HKDF(IKM_s, ths, "grimoire-link/2 session id", 16)
K_c2k   = HKDF(IKM_s, ths, "grimoire-link/2 computer to kindle", 32)
K_k2c   = HKDF(IKM_s, ths, "grimoire-link/2 kindle to computer", 32)
K_sc    = HKDF(IKM_s, ths, "grimoire-link/2 session confirm key", 32)
mac_sK  = HMAC(K_sc, "grimoire-link/2 kindle session" || ths)
mac_sC  = HMAC(K_sc, "grimoire-link/2 computer session" || ths)
```

### 7.3 Rules

- At most one half-open session per peer, kept 10 s; a new start from a peer replaces only that peer's own. A
  half-open session carries no rights: only a confirm uses it.
- At most one live session per peer, so at most 8 in all.
- Every session lives in memory only. It ends on: the Kindle going to sleep; 10 minutes with no request accepted,
  nothing held or streaming, and no viewer on its Live view token; 4 hours after its confirm; Forget or Forget all
  of its peer, or the replacement of its peer's entry; the row going off; a newer live session of the same peer;
  its request counter reaching 2^32 - 1; 2^36 bytes sealed in either direction; `/link/v2/session/end`;
  `/link/v2/unpair`; Grimoire exiting. When a session ends, its keys are erased and everything that belongs to it
  ends as section 6.4 lists.
- The Kindle reserves an answer's most bytes before it seals it, and gives back what the answer did not seal (a
  render child says how much as it exits). A request that would pass the bytes left ends its session only once its
  first record authenticated: the session id travels in the clear, so a request that does not authenticate ends
  nothing.
- A live session never by itself keeps the Kindle awake. Only Live view (section 9.7) and an accepted PDF body
  coming in (section 9.6) count as use.
- After an end, the computer's next sealed request gets `401 no-session` and the computer starts a new session. It
  never resumes an old one.

### 7.4 Why no clock is needed

Freshness comes from the randoms and ephemeral keys of both ends. `mac_sK` covers the computer's fresh `nc` and
`E_C`, so a recorded start answer does not verify for a new start request; `mac_sC` covers the Kindle's fresh `ns`
and `E_K`, so a recorded confirm does not complete a new half-open session. A recorded start request is refused by
the remembered `nc` values; one older than those 64 makes a half-open session nobody can confirm, and costs the
Kindle one start of its budget. Within a session, the counters of section 8.2 refuse repeats. The tag and both MACs
need the LTK: a party without it can neither start a session, nor answer one, nor complete a confirm.

### 7.5 What a long-term key gives

Because `IKM_s` includes `DH_e`, and `e_C` and `e_K` are erased at once, an LTK taken from either side later does
not decrypt sessions recorded before. From the theft on, though, the holder can start sessions as the computer,
answer starts as the Kindle, and so sit between the two for every later session: read the Library, take the PDFs
the user pushes, offer PDFs under the computer's peer-list name. Neither side can tell, and it lasts until the
pairing is forgotten on both sides. Two rules bound it: Live view asks on the Kindle every time (section 9.7), so
the screen is never watched without a yes there, and the link mark (section 6.3) shows when a session is live.

## 8. Sealed messages

### 8.1 The HTTP request, and the gate

Every request whose path starts with `/link/` passes this gate, in this order, before anything else reads it and
before any state changes. The first rule that fails answers, and nothing changes:

0. A path under `/link/` that does not start with `/link/v` and a decimal number and `/` comes from a computer of
   the 2.4 protocol: it gets section 16.1's refusal, whatever its method.
1. The method is `POST` (anything else, `OPTIONS` included: `405 method`).
2. The target is in origin form and is exactly one listed route: no query, no fragment, no percent escape, no
   absolute form (`400 bad-request`). A path under `/link/v<N>/` with N other than 2: `400 version`. An unlisted
   path under `/link/v2/`: `404 not-found`.
3. The head is at most 2048 bytes, holds no NUL byte and no folded line (a line starting with a space or a tab)
   (`400 bad-request`). Every header below is read by one reader, which refuses a header given twice.
4. `Host`, if present, is an IPv4 literal, a bracketed IPv6 literal or `localhost`, each with an optional port
   (`host_ok`; `400 bad-request`).
5. No `Origin`, `Referer` or `Cookie` header, and no header starting with `Sec-Fetch-` (`403 browser`).
6. Exactly one `Content-Type`, equal (case-insensitive) to the route's type, with no parameters:
   `application/json` for the plain routes of sections 5 and 7, `application/octet-stream` for the sealed routes
   of section 9 (`415 type`).
7. Exactly one `Content-Length`, decimal digits only, and no `Transfer-Encoding` (`411 length`). A plain route
   takes at most 1024 bytes; a sealed route other than `/link/v2/push/body` at most `LINK_SHORT_MAX` (1100) bytes,
   refused before its body is read (`413 too-large`). For `/link/v2/push/body` it must equal the exact wire length
   for the accepted transfer's size (section 9.6).
8. Sealed routes only: `X-Link-Session` (32 hex) and `X-Link-Counter` (decimal, 1 to 4294967295, no leading
   zero), each exactly once (`400 bad-request`).

The Kindle reads `HTTP/1.0` and `HTTP/1.1` request lines, takes one request per connection, and answers every
request with `Connection: close`. It never sends an `Access-Control-` header.

What keeps browsers out: `host_ok` refuses a page that rebinds a name to the Kindle's address (a browser always
sends the name it resolved); rule 5 refuses the cross-origin `POST`s a browser sends without asking first (it
always sends `Origin` with them, and `Sec-Fetch-` headers where it supports them); the exact content types of rule
6 are not ones a page may send to another origin without a preflight, which the Kindle answers with `405`; and with
no `Access-Control-` header, no page can read an answer. Napture sends its requests from the main process with
Node's `http`, which sends none of the refused headers.

A sealed request carries `Content-Type: application/octet-stream`, `Content-Length`, `X-Link-Session: <sid>` and
`X-Link-Counter: <n>`, and a sealed body (section 8.3). The Kindle's answer to an accepted request is `200` with
`Content-Type: application/octet-stream`, `Cache-Control: no-store`, and a sealed body. `Content-Length` may be
absent (the body then ends when the connection closes; the last-record flag says whether it is whole). The
answer's real outcome, success or error, is inside the sealed body. A request that is not accepted gets a plain
error (section 10).

### 8.2 Counters

- The computer numbers its requests in a session 1, 2, 3, ... and never uses a number twice in a session, even for
  a request that failed or never arrived. A retry is a new request with a new number. A computer that cannot be
  sure (it restarted, say) starts a new session. It keeps at most 4 requests in flight per session (an events
  wait included), so that it never holds more than a quarter of the Kindle's connections.
- The Kindle keeps, per live session, the highest counter accepted `hi` (0 at first) and a 64-bit bitmap `bits`
  whose bit `d` stands for counter `hi - d`. Before it opens anything, it checks `n`; it marks `n` only after the
  request's first record authenticated, so that unauthenticated traffic cannot use up counters:

```
check(n):  n = 0                      -> refuse
           n > hi                     -> accept
           d = hi - n; d >= 64        -> refuse (too old)
           bit d of bits is set       -> refuse (replay)
           otherwise                  -> accept
mark(n):   if n > hi: shift = n - hi; bits = (shift >= 64) ? 0 : (bits << shift); bits |= 1; hi = n
           else:      bits |= 1 << (hi - n)
```

  (Compare with `hi - n` only after `n <= hi` is known, so that nothing wraps; shift a 64-bit value by 64 or more
  never.) A refused `n` gets `409 replay`.
- The answer to request `n` is sealed under the same `n` in the other direction. The Kindle seals at most one
  answer for each accepted `n`, and nothing for a refused one.

### 8.3 Records

A sealed body is one or more records:

```
record = u32be(L) || c        where c = AEAD(key, nonce, aad, p), L = len(c) = len(p) + 16

nonce  = u8(dir) || u8(last) || 0x00 0x00 || u32be(n) || u32be(i)
aad    = lp("grimoire-link/2 record") || lp(route)
```

- `key` is `K_c2k` for a request and `K_k2c` for an answer.
- `dir` is 1 for a request (computer to Kindle) and 2 for an answer (Kindle to computer). The key already differs
  by direction; the byte keeps the nonce spaces apart as well.
- `last` is 1 on the body's last record and 0 on every other.
- `n` is the request's counter; `i` is the record's index in the body, from 0, and stays below 2^32 - 1.
- `route` is the request's path exactly as sent (for example `/link/v2/page`), for the request and its answer
  alike.

A body's plaintext is: record 0, the **head**, a JSON object; then the **data**, the plaintexts of records 1
onwards joined (none, for most operations). Record boundaries in the data carry no meaning. The sizes:

| | Requests (the computer seals) | Answers (the Kindle seals) |
| --- | --- | --- |
| Record 0 (the head) | the JSON text, then spaces (0x20) up to the next multiple of 256 bytes: 256, 512, 768 or 1024 bytes | the JSON text, 2 to 8192 bytes |
| Data records but the last | exactly 65536 bytes | 1 to 65536 bytes |
| The last data record | 1 to 65536 bytes | 1 to 65536 bytes, or empty (to end a stream) |

So a request body's wire length is exactly `(20 + head) + (20 x records) + size`, where `records` is
`ceil(size / 65536)` for `size` data bytes. The padding hides what a head's length would say (a folder path's
length, a page number's digits). The Kindle answers a request whose head is not 256, 512, 768 or 1024 bytes with
the sealed error `bad-request`.

### 8.4 Opening a body

A receiver reads record by record and uses a record's plaintext only after it authenticated. For record `i`:

1. Fewer than 4 bytes left: **truncated**.
2. `L` under 16 or over 65552: **length**.
3. Record 0 of a request with `L` over 1040, or of an answer with `L` over 8208: **length**. (The Kindle refuses
   this before any AEAD attempt.)
4. `L` = 16 (an empty record) in a request, or as record 0: **length**.
5. Fewer than `L` bytes left: **truncated**.
6. Open with `last = 0`. If that succeeds: an empty record is **length** (only a last record may be empty); in a
   request, a data record (`i` at least 1) whose `L` is not 65552 is **length**; else the record is taken and the
   next one follows.
7. Else open with `last = 1`. If that succeeds, the record is taken and must end the body: a byte after it is
   **trailing**. (Exactly one of the two opens can succeed: the flag is in the nonce.)
8. Else: **tag**.

A body that ends without a last record is truncated. A truncated or refused body is a failure as a whole: the
receiver discards what it took from it (a partial PDF goes, a partial image is not shown, a partial listing is not
used). On the Kindle, a request whose record 0 fails is answered `400 bad-record` (nothing authenticated, nothing
marked); a failure after record 0 (only a PDF body has later records) is answered with a sealed error.

With Node's `createDecipheriv('aes-256-gcm')`: pass `authTagLength: 16`, call `setAuthTag` with exactly 16 bytes
and `setAAD` before `update`, and hold what `update()` returns until `final()` has checked the tag: `update()`
returns plaintext before the tag is known, and that plaintext is dropped if `final()` throws.

### 8.5 What stays in the clear

Everything the link carries is sealed except the following, which a local network observer can see:

| In the clear | Why that is acceptable |
| --- | --- |
| The discovery datagrams of section 4 | They only say where to connect; the card names a device while its user pairs. Find tags are unlinkable without the key. |
| The pairing messages (names, device ids, public keys, randoms, commitments, MACs, `ps`) | None is secret; their security rests on X25519, the commitment and the user's comparison. |
| The session start and confirm (randoms, ephemeral keys, the start tag, MACs, `sid`) | No peer id is sent; the tag is unlinkable to a peer without its key, and fresh each time. |
| The route of each sealed request (which kind of operation) | It says what kind of thing happened, not what: which notebook, page or PDF, and every content, stay sealed. |
| `X-Link-Session`, `X-Link-Counter` | The receiver needs them before it can open anything. The session id links the requests of one session (so does the source address); the counter shows how many requests came. |
| Sizes and timing of requests and answers (and that an events wait answered, so roughly when the Library changed) | Request heads are padded (section 8.3). Hiding the rest needs padding and cover traffic, costly in battery and Wi-Fi on an e-ink device. |
| That the Kindle answers on its HTTP port whenever the row is on and it is awake, and the plain errors | A port scan finds a Grimoire device; plain errors carry a fixed code only. |
| Live view's page and frames (section 9.7) | Not acceptable as a goal: a known limit of this version (section 17). |

### 8.6 Why a nonce never repeats under a key

Each session has its own keys: `ths` contains four fresh values, so two sessions derive the same keys with
negligible probability. Within a session, a nonce is `(dir, last, n, i)` under the key of that direction:

- Requests: the computer uses each `n` once (8.2) and numbers its records `i = 0, 1, ...`.
- Answers: the Kindle seals only for an `n` it accepted, accepts each `n` at most once (the bitmap), seals one
  answer per accepted `n`, and numbers its records. When a render child writes an answer, the parent hands that
  child the sealer for `n` and never seals for `n` itself again (section 6.5).
- `last` takes one value per `(n, i)` in a body that is sent once.

Under AES-GCM a repeated nonce would reveal the authentication key and let an attacker forge any record under that
key for the rest of the session, so the guards are mechanical: the sealer is neither `Clone` nor `Copy`, refuses to
seal after its last record and at `i = 2^32 - 1` (a test seals twice and expects a refusal), and the parent never
seals after a handoff. Each side also counts the bytes it seals under its key: a session ends after 2^36 bytes in
either direction, which keeps GCM's confidentiality bound under 2^-64. No real session comes near it.

## 9. Operations

Every operation below is a sealed request (section 8) whose head is the JSON given; its answer's head is
`{"ok": true, ...}` or `{"ok": false, "error": "<code>"}` (codes in section 10). Unless an operation says otherwise,
a request has no data records and an answer has none. **There is no screenshot route**: the screen reaches a
computer only through Live view, with its privacy rules.

### 9.1 Library listing: `/link/v2/library`

Request head: `{}`. Answer head: `{"ok": true, "type": "application/json"}`, data: a JSON document:

```json
{"revision": "<at most 64 ASCII bytes>",
 "notebooks": [{"id": "...", "name": "...", "folder": "...", "pageCount": 12, "updatedAt": 1765238400}],
 "folders": [{"path": "...", "icon": "...", "picture": "..."}]}
```

`revision` is opaque and changes whenever the listing would. Names are text, shown escaped. The Kindle builds the
listing from a cache keyed by the library's generation, not by reading every notebook on each request.

### 9.2 Cover: `/link/v2/cover`

Request head: `{"notebook": "<id>"}`. Answer head `{"ok": true, "type": "image/png"}`, data the PNG (the stored
thumbnail, else the first page rendered). Errors: `not-found`, `render-failed`, `busy`. Any encode or render runs
in a render child (section 6.5), never on the main thread.

### 9.3 Page: `/link/v2/page`

Request head: `{"notebook": "<id>", "page": <1-based>, "layer": "ink" | "paper"}` (`layer` optional: the whole
page when absent). The notebook and page are checked before a render is queued. Answer head
`{"ok": true, "type": "image/png"}`, data the PNG, rendered as Share renders pages, in a render child with Share's
limits (two at a time, at most 8 queued per session, the next answered `busy`). Errors: `not-found`,
`bad-request`, `render-failed`, `busy`.

### 9.4 Folder icon: `/link/v2/folder-icon`

Request head: `{"folder": "<the folder's path, as the listing gives it>"}`. Answer head
`{"ok": true, "type": "image/png"}`, data the PNG of the folder's card icon, drawn from built-in art in a render
child. No file is opened by a name from the request. Errors: `not-found`, `bad-request`, `busy`.

### 9.5 Changes: `/link/v2/events`

Request head: `{"revision": "<the revision the computer has>"}`. The Kindle holds the answer until the listing's
revision differs from the one given, or 25 s pass, then answers `{"ok": true, "revision": "<now>", "changed": true
| false}`. At most one events request is held per session; a newer one makes the Kindle answer the older at once
with `"changed": false`. The computer sends the next events request after each answer. (No change event is
broadcast: the network learns of a change only from the timing of this answer.)

### 9.6 PDF push, with consent

Nothing is written on the Kindle before its user says yes, and nothing is imported without that yes.

1. **Offer: `/link/v2/push/offer`.** Head: `{"name": "<file name, UTF-8, at most 1024 bytes>", "size": <bytes>}`,
   `size` from 5 to 67108864 (the import's limit for one PDF, `upload::UPLOAD_MAX`). The Kindle refuses (`busy`)
   while any other PDF is offered, asked about or coming in (from Share or any computer), refuses (`wait`) within
   5 s after the last one ended however it ended, and refuses `too-large` and `no-room` (the storage would keep
   less than its floor). Otherwise it shows a question, answers `{"ok": true, "transfer": "<32 hex>", "state":
   "asking"}`, and keeps the question up for at most 120 s. The question names the computer by its name from the
   peer list (not from the request), and shows the PDF's name (cleaned as Share's uploads are, but never
   percent-decoded, as it is JSON text: `upload::link_upload_name`) and size, with Import and Decline. Its buttons
   take input only about 1 s after it appears (counted from when its frame reached the screen; a contact that came
   down sooner answers nothing, down to its lift), and Import is not placed where the question appears under the
   pen.
2. **Status: `/link/v2/push/status`.** Head `{"transfer": "<id>"}`. Answer `{"ok": true, "state": "asking" |
   "accepted" | "declined" | "expired" | "cancelled" | "done" | "failed"}`. The computer asks every 1 s while the
   state is `asking`, and shows that it is waiting for the Kindle, with a Cancel.
3. **Body: `/link/v2/push/body`.** Only after `accepted`, within 30 s. Head `{"transfer": "<id>"}`; data the PDF's
   bytes, exactly `size` of them, starting with `%PDF-`, in records of exactly 65536 bytes but the last (section
   8.3). `Content-Length` must equal `20 + 256 + 20 x ceil(size / 65536) + size` (the head pads to 256 bytes);
   any other is refused with the sealed error `bad-request` before the rest of the body is read. The Kindle opens each record as it comes, at most two records per
   pass of its main loop so that inking stays smooth, and writes its plaintext into the upload's temporary file
   (Share's rules: one file, made afresh, removed on every way out), so it never holds the body whole. It refuses
   the body (and removes the file) if a record fails, if the data goes past `size`, if it ends short, if it does
   not start with `%PDF-`, if the storage fills, if nothing comes for 30 s, or if the whole body takes over 600 s.
   On a last record with exactly `size` bytes it moves the file into `import/` (Share's rename, which never
   replaces a file) and answers `{"ok": true, "state": "done", "name": "<the name kept>"}`. The import then reads
   it in its sandboxed worker, as any PDF copied in. While an accepted body comes in, the Kindle counts it as use
   (it does not doze), within those time limits.
4. **Cancel: `/link/v2/push/cancel`.** Head `{"transfer": "<id>"}`. Takes the question down, or ends an accepted
   transfer before or during its body; answers `{"ok": true, "state": "cancelled"}`.

Only the session that made an offer may ask about it, send its body or cancel it. Decline on the Kindle, 120 s
without an answer, the session ending, Forget, sleep and the row going off all end the transfer; the computer then
shows that the PDF was not sent, and never offers it again by itself. After 3 declines from one computer within 10
minutes, that computer's offers answer `busy` for 10 minutes. Chosen: those two numbers.

### 9.7 Live view: `/link/v2/live/start`, `/link/v2/live/stop`

Live view over the link is Share's Live view, watched by one computer, after the Kindle's user allows it each time.

**Start.** Head `{}`. The computer repeats start every 500 ms until it gets `on` or an error, for at most 60 s.

| Answer | Meaning |
| --- | --- |
| `{"ok": true, "state": "asking"}` | the Kindle asks its user (the first start of this session made the question) |
| `{"ok": true, "state": "starting"}` | allowed; Live view's streams are starting |
| `{"ok": true, "state": "on", "path": "/live", "name": "<cookie name>", "value": "<32 hex>"}` | the token: the computer may load the Live page |
| `{"ok": false, "error": "declined"}` | the user said no (taken once; the next start asks again) |
| `{"ok": false, "error": "expired"}` | no answer within 30 s |
| `{"ok": false, "error": "busy"}` | the Kindle is asking about another computer, or its user said no to this computer 3 times within 10 minutes (then for 10 minutes) |

**The question.** "<the computer's name from the peer list> wants to watch this screen", with Allow and Don't allow.
It appears at the next lift of the pen or finger, once no other question of the link is up (Settings > Paired
computers closes for it; the pairing card, Forget all's question and a PDF's question are answered first). Its
buttons take input only about 1 s after it appears (as a PDF's question's do, section 9.6), and it goes after 30 s
unanswered (the 30 s count from when it appears). Every start of Live view asks: a yes is spent when the token is
issued, and there is no setting that skips the question. After 3 noes to one computer within 10 minutes, that
computer's starts answer `busy` for 10 minutes without asking, so that a computer asking again after every no cannot
keep the question over the screen. Chosen: those numbers, as for PDFs (section 9.6).

**One computer at a time.** When the Kindle's user allows a computer while another computer watches through the
link, the other computer's Live view ends: its token goes and its viewers stop. Share's own browsers are not
affected.

**The token.** With `on`, the Kindle issues a fresh 16-byte random token (as 32 hex) for Share's Live view page,
under the cookie name it gives (`grimoire_session` today). The computer loads `http://<the Kindle's address>:<port>`
followed by `path`, with that cookie, in an isolated in-memory browsing session, as Napture's Live pane does. The
token:

- is valid only from the source address of the `live/start` request that received it, and only for Live view's
  watching routes: Live view's key and input routes refuse it (watch only);
- must be first used within 30 s of issue, or it goes;
- goes when its session ends, on `live/stop`, on Forget, the row going off or sleep, when another computer is
  allowed, and 8 s after its last viewer connection closed (Live view's own rule for stopping);
- is compared in constant time, and never logged.

While a viewer watches with the token, its session does not idle out (section 7.3).

**What is not encrypted.** The Live page, its scripts, and the tile and pen streams it opens travel as plain HTTP
on the local network, exactly as for a phone or a browser that watches through Share. Section 17 says what that
exposes.

**Stop.** Head `{}`. Answer `{"ok": true}`. Takes down a question this session made, ends this computer's token and
viewers, and stops Live view on the next tick unless Share's own viewers watch. Live view also stops 8 s after its
last viewer left. Once Share's screen shows Live view's card, Live view is Share's, and the link no longer turns it
off.

**On the Kindle, while a computer watches:** Live view's own icon shows, exactly as while a browser watches through
Share: beside a notebook's panel or in the top right corner, and not while a menu, a sheet, Settings or the Pages
view covers it. Nothing else is drawn for it. Stop on Share's Live view card (Share opens that card while Live view
is on) ends the link's Live view at once: the token goes, the computer's viewers stop, the link does not start Live
view again, and a yes not yet spent goes too. That computer's next start answers `declined`, once; the one after
asks again. The computer does not start Live view again by itself after it ended. A link viewer does not keep the
Kindle awake for more than 10 minutes without local input; after that the Kindle sleeps as usual, which ends Live
view. Chosen: the 10 minutes.

**Rules that hold unchanged.** Live view's privacy rules: while the Kindle shows a pairing card (Share's or the
link's), its passcode, or any other screen Live view keeps private, the streams carry only the state frame and
nothing of the screen. A Live view started by the link creates no Share invitation (no code, no QR code), and Share's
own Live view routes serve only browsers paired through Share's card and the link's token holder. The link carries
no input into the Kindle.

### 9.8 Unpair: `/link/v2/unpair`

Head `{}`. The Kindle forgets this peer (section 6.4) and answers `{"ok": true}`; the session ends after the answer
is sent. The computer deletes its own copy of the pairing after the answer, and also when the Kindle cannot be
reached (telling its user to forget it on the Kindle as well).

### 9.9 End: `/link/v2/session/end`

Head `{}`. Answers `{"ok": true}`, then the session ends. The computer sends it when it closes the link.

## 10. Errors

**Plain errors** (not sealed, so not authenticated): a status line and `{"error": "<code>"}` with
`Content-Type: application/json`. The computer treats every plain error as a hint about what to do next, never as
proof: it never deletes a pairing, shows a security warning, or changes a stored setting because of one.

| Status | Code | Meaning | The computer |
| --- | --- | --- | --- |
| 400 | `bad-request` | malformed JSON, field, header or target | report (a bug on one side) |
| 400 | `bad-record` | the first record of a sealed request did not open | start a new session, send once more |
| 400 | `version` | a route or message of another protocol version | say that Napture needs an update |
| 401 | `no-session` | no live session with that id | start a new session, send once more |
| 403 | `off` | the link row is off, or this build has no link | say that the link is off on the Kindle |
| 403 | `no-card` | a pairing route with no card open | ask the user to open the card on the Kindle |
| 403 | `unknown-peer` | a start whose tag matches no paired computer | say the Kindle does not recognise this computer; offer to pair again; keep the stored pairing until the user decides |
| 403 | `commit`, `key`, `mac` | a pairing or session step did not check | pairing: the attempt failed, open the card again; session: report |
| 403 | `browser` | a header only browsers send | report |
| 404 | `not-found` | no such route | report |
| 405 | `method` | not POST | report |
| 409 | `busy` | a pairing attempt is already under way (and has now ended) | the attempt ended; open the card again |
| 409 | `order` | a pairing message out of order | report |
| 409 | `replay` | the counter was used or is too old, or a start's random was seen | start a new session, send once more |
| 410 | `cancelled`, `mismatch`, `timeout`, `asleep`, `off`, `storage`, `busy` | the pairing attempt ended, and why | say so; a new attempt needs the card again |
| 411 | `length` | no Content-Length, or Transfer-Encoding | report |
| 413 | `too-large` | a head or body over its limit | report |
| 415 | `type` | the wrong Content-Type | report |
| 429 | `slow` | a pairing status poll too soon | poll later |
| 503 | `full` | no connection free, or the start budget is used up | try again after 1 s, once |

A request under `/link/` in the 2.4 form gets the plain-text refusal of section 16.1 instead.

**Sealed errors** (authenticated): an answer head `{"ok": false, "error": "<code>"}`.

| Code | Meaning |
| --- | --- |
| `bad-request` | a head or data the operation does not take |
| `not-found` | no such notebook, page, folder or transfer |
| `busy` | renders queued to the limit, another PDF under way, Live view asking about another computer, or 3 noes to this computer's PDFs or to its asks to watch within 10 minutes (sections 9.6 and 9.7) |
| `wait` | a PDF ended less than 5 s ago |
| `too-large` | over the PDF limit |
| `no-room` | the storage would keep less than its floor |
| `declined`, `expired`, `cancelled` | the transfer, or the Live view question, ended that way |
| `failed` | a PDF body did not arrive whole; nothing was kept |
| `render-failed` | the image could not be made |
| `storage` | the Kindle could not write |
| `internal` | anything else |

## 11. Limits

| Item | Limit |
| --- | --- |
| Pairing card | 120 s from opening; one attempt; status polls at least 400 ms apart (the computer polls every 500 ms) |
| After a pairing | P4 and P5 answer `done` for 30 s after the store |
| The computer's attempts | one at a time, each from a user action, at most 3 a minute; it gives up 150 s after P1 |
| Paired computers | 8 |
| Session starts | 8 a second in all past the tag check; 64 recent start randoms remembered per peer |
| Half-open sessions | 1 per peer, 10 s |
| Live sessions | 1 per peer; idle 10 minutes; at most 4 hours; 2^36 bytes sealed each way |
| Counter | 1 to 2^32 - 1; window 64; at most 4 requests in flight per session |
| Plain JSON body | 1024 bytes |
| Sealed request head (record 0 plaintext) | 256, 512, 768 or 1024 bytes (padded) |
| Sealed answer head | 8192 bytes |
| Sealed request body other than a PDF | `LINK_SHORT_MAX`, 1100 bytes |
| HTTP request head | 2048 bytes, complete within 5 s of accept |
| Record plaintext | 1 to 65536 bytes (the last record of an answer may be empty) |
| Renders | 2 running; 8 queued per session |
| Events wait | 25 s; 1 per session |
| PDF | 5 to 67108864 bytes; question 120 s; body to start 30 s after accepted; no stall over 30 s; whole body 600 s; 5 s quiet after any end; 2 records opened per main-loop pass; 3 declines in 10 minutes: 10 minutes of `busy` |
| Names | 64 scalars, 128 bytes (section 3); a PDF's name 1024 bytes in the offer |
| UDP | datagrams of at most 512 bytes; 32 a second checked in all, 4 a second per source; 4 find answers a second; 64 recent find randoms; card probes exactly 256 bytes, 4 answers a second in all, 1 per source |
| Live view | 1 computer through the link at a time; start polled every 500 ms for at most 60 s; question 30 s; token first used within 30 s; 3 noes in 10 minutes: 10 minutes of `busy` |

The HTTP server, whenever the link keeps it up:

- A connection must deliver its whole request head within 5 s of accept, however slowly it trickles.
- At most 4 connections from one source address may be reading their head slowly or dropping what follows an
  early answer at once; past that the oldest is closed at accept.
- After an early answer, what the computer still sends is read and dropped (for at most 5 s) only while its body is
  not all in; a request whose body came whole closes once its answer is out.
- When every connection slot is taken, a connection that sent nothing yet is closed for the new one, else the
  oldest one dropping what follows an answer, else the oldest one still reading its head.
- When only the link holds the server (Share's screen is closed, and Live view, if it runs, was started for a
  paired computer rather than from Share), a path outside `/link/` answers `404` straight after the request line,
  so that no other parser is reachable from the network. The one exception is Share's Live view routes while a
  link Live view token is live, and then only for requests that carry that token from its address.

## 12. Primitives and crates

### 12.1 The Kindle side

No primitive is written in this repository. The link uses:

| Crate | Version | Published | Age on 2026-12-09 | For |
| --- | --- | --- | --- | --- |
| sha2 | 0.11.1 | 2026-10-12 | 58 days | SHA-256 |
| hmac | 0.13.0 | 2026-03-29 | 255 days | HMAC-SHA256 |
| hkdf | 0.13.0 | 2026-03-30 | 254 days | HKDF-SHA256 |
| aes-gcm | 0.11.1 | 2026-08-21 | 110 days | the AEAD (default features off, feature `aes`) |
| x25519-dalek | 3.0.0 | 2026-07-06 | 156 days | X25519 (the free function `x25519`, default features off) |
| subtle | 2.6.1 | 2024-06-24 | 898 days | constant-time comparison |

aes-gcm brings aes 0.9.4 (2026-11-02), ghash 0.6.0 (2026-02-28), polyval 0.7.3 (2026-07-17), ctr 0.10.1
(2026-05-20) and cpubits 0.1.1 (2026-04-28), all over two weeks old, beside the crates the others already bring:
block-buffer 0.12.1 (pinned: 0.12.2 is from 2026-12-07), ctutils 0.4.8 (pinned: 0.4.9 is from 2026-12-06),
curve25519-dalek 5.1.0 (2026-11-29: **two weeks old on 2026-12-13**), aead 0.6.1, cipher 0.5.2, universal-hash
0.6.1, crypto-common 0.2.2, digest 0.11.3, inout 0.2.6, hybrid-array 0.4.15, typenum 1.20.1, cmov 0.5.4,
cpufeatures 0.3.1, rand_core 0.10.1, fiat-crypto 0.3.0 and build-time crates. `rust-check/Cargo.lock` pins them.
sha2 0.11.3 (2026-11-30, under two weeks; 0.11.2 is yanked) fixes backends for big-endian aarch64, an explicitly
selected aarch64 backend and 32-bit RISC-V, none of which a Grimoire target uses. x25519-dalek's default features
are off: that drops curve25519-dalek's precomputed basepoint tables (public keys are then made by the slower
generic multiplication, once per pairing or session start, and only after a start's tag checked) and keeps
`zeroize`.

On the armv7 Kindle build, `aes` uses its constant-time fixsliced software backend and `polyval` its 32-bit
software backend: several times slower per byte than the earlier draft's ChaCha20-Poly1305. Renders seal in
children; the one stream the main process opens is a PDF body, and section 9.6 caps it at two records per
main-loop pass. Measure both on the device before release. On an aarch64 development machine, with its AES and
carry-less multiply instructions, the Kindle's sealer and opener move 16 MiB in records of 65536 bytes at about
250 MiB/s each way (seal 254 to 265, open 222 to 263 over three runs; the test profile, opt-level 1 with debug
assertions; `test_link_vectors`, `sealing_and_opening_speed_is_printed`, prints the figure).

The link moves from x25519-dalek 2.0.1 (pinned now, with an advisory ignored in `deny.toml`) to 3.0.0 with
curve25519-dalek 5.1.0, which carries that advisory's fix. That move can land from 2026-12-13. With it,
`cargo deny check licenses bans sources advisories` should pass with no new skip, and the ignore leaves
`deny.toml`; check again with the aes-gcm graph.

Code the link replaces: its own HMAC-SHA256 and HKDF (written over `crate::sha256`), its SHA-256 of bodies, and its
byte comparison give way to the crates above. Its hex and base64 helpers are not cryptography and may stay.
`crate::sha256` stays for its other users; the link does not call it.

Binary size: the measurement in the earlier draft (with ChaCha20-Poly1305: +31,504 bytes over release/2.4.0 with
every primitive linked; -9,856 bytes on the 2.4 link branch once x25519-dalek 3.0.0 replaces 2.0.1) must be taken
again with aes-gcm before release.

### 12.2 The computer side

Node's built-in `crypto` only, in the primitives Electron's crypto also provides: `createPrivateKey` (PKCS#8 DER
for a raw X25519 secret), `createPublicKey` (JWK `{kty: 'OKP', crv: 'X25519', x}` for a raw public key),
`diffieHellman`, `createHash('sha256')`, `createHmac('sha256')`, `hkdfSync('sha256', ...)`, `randomBytes`,
`timingSafeEqual`, and `createCipheriv` / `createDecipheriv('aes-256-gcm')` with the rules of section 8.4.
Electron's crypto has no ChaCha20-Poly1305 through `createCipheriv`, which is why this version uses AES-256-GCM.
No WebCrypto call and no package from outside Node are needed.

`docs/link-protocol/js/grimoire-link-core.js` implements the whole computer side this way, written from this
document (it shares no code with Grimoire's Rust), under Napture's license (MIT).

## 13. Test vectors

`docs/link-protocol/vectors.json` gives fixed inputs and every value derived from them:

- Anchors: X25519 (RFC 7748 6.1); fourteen low-order public keys that must be refused (0, 1, both points of order
  8, p - 1, p, p + 1, and each with the high bit set); a public key that is not reduced (9 + p), which must be
  accepted and act as 9; HMAC-SHA256 (RFC 4231 case 2); HKDF-SHA256 (RFC 5869 A.1); AES-256-GCM (test case 16 of
  the GCM specification: 96-bit IV, AAD).
- Names: accepted and refused names as UTF-8 (edge white space, joiners, controls, separators, bidirectional and
  other format characters, 64 and 65 scalars, 128 and 129 bytes, invalid UTF-8), and JSON literals with escapes,
  among them lone surrogates.
- Numbers: transcript hashes and their numbers, one under 100000 (zero padding).
- Pairing: both public keys, the commitment, the transcript and its hash, the number, the shared secret, the
  pairing confirm key, the LTK, the peer id, both confirm MACs, the pairing messages, and the same pairing with the
  computer's name in NFD (another number).
- Session: the start key and tag (and another peer's tag, which must not match), both ephemeral public keys, the
  transcript and its hash, the ephemeral shared secret, `IKM_s`, the session id, both session keys, the session
  confirm key, both MACs, and the session messages.
- The counter window: a sequence of counters with accept or refuse for each.
- Bodies: requests and answers of one and three records, an answer with an empty last record, and a PDF body with a
  65536-byte data record; and fifteen that must fail: truncated at a record's edge and inside a record, a bit
  flipped, two records swapped, a byte after the last record, opened under another route, another counter, the
  other direction byte and the other direction's key, an empty record that is not last, an empty record 0, a
  request record 0 over 1040 bytes, a short request data record that is not last, and a request with an empty last
  record.
- Find: the find key, both tags and both datagrams. Datagrams: the card probe, an announcement, and the 2.4 probe
  and prefix.

Run:

```
node docs/link-protocol/check-vectors.mjs
cd docs/link-protocol/rust-check && cargo run --locked --release -- check ../vectors.json
node docs/link-protocol/js/test.mjs
```

The first and second recompute every value from the inputs and compare (on 2026-12-09: Node 26.13.0, 241 values
agree; the Rust check, 237 values agree). The third runs the computer's module against the vectors and through
whole exchanges with an in-process Kindle (22 tests pass). A value changed in a copy of the file makes the checks
fail. `node docs/link-protocol/check-vectors.mjs generate` writes the file from its fixed inputs. When the link is
implemented, a test in `rust/tests/` runs the same file against the app's own functions.

## 14. Rust API contract

What the other parts of the Kindle side code against. Names are final for this phase; bodies come with the
implementation. All link state lives on the main thread; nothing here starts a thread (discovery included). No
function below logs a number, a key, a random, a MAC, a tag, a token, a session or peer id, a device id, a
computer's name or a PDF's name.

### 14.1 For the UI lane (`rust/src/link.rs`)

```rust
/// A paired computer's id (LINK-PROTOCOL.md 5.3). Not secret, never sent; the identity of a peer-list entry.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerId(pub [u8; 16]);

/// Whether this build can keep link keys: it has Grimoire's private state folder. When false the Settings row
/// is hidden and the calls below refuse or answer empty.
pub fn link_available() -> bool;

/// The Settings row (Link to Napture). Off ends every session and half-open session, closes the pairing card
/// (Failed(Off)), any PDF or Live view question, and stops discovery; the keys stay until Forget or Forget all.
pub fn link_set_enabled(on: bool);
pub fn link_enabled() -> bool;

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

/// The user opened the pairing card. Makes the attempt's ephemeral key and random, sets Live view's state to
/// LIVE_PAIRING, and calls linkfind::pairing_window(true). The attempt ends by itself 120 s after opening.
pub fn pair_card_open(now_ms: u32) -> Result<(), PairRefusal>;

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

/// The 6-digit number. Its Debug never shows the digits, so a log line cannot carry it by accident.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PairNumber(u32);
impl PairNumber {
    /// "123 456"
    pub fn text(&self) -> String;
}
impl std::fmt::Debug for PairNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result; // "PairNumber(..)"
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

/// The card's state; called on every frame the card is up. It also ends the attempt on time.
pub fn pair_card(now_ms: u32) -> PairCard;
/// Confirm on the Kindle. Taken only in Comparing with confirm_ready; false otherwise.
pub fn pair_confirm(now_ms: u32) -> bool;
/// Cancel (the numbers differ, or the user changed their mind): the attempt ends as Cancelled.
pub fn pair_cancel();
/// The card is closed: an attempt under way ends as Cancelled, Live view's state returns to LIVE_AWAKE, and
/// linkfind::pairing_window(false) is called. A stored pairing keeps its 30 s of after-pairing answers.
pub fn pair_card_close();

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

/// The paired computers, oldest pairing first.
pub fn peers() -> Vec<PeerInfo>;
/// Forget one: its entry and key go, and everything of section 6.4 ends now. None when no such peer; else whether
/// the file took it (false: forgotten in memory, written again with backoff, section 6.4).
pub fn forget(id: PeerId) -> Option<bool>;
/// Forget every computer: the number forgotten, and whether the file took it.
pub fn forget_all() -> (usize, bool);
/// Whether any session is live: the small link mark of section 6.3.
pub fn link_active() -> bool;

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

/// The question to show now, if any.
pub fn push_question(now_ms: u32) -> Option<PushQuestion>;
/// Import (true) or Decline (false) for that question. False when the question is no longer the current one or
/// not yet ready.
pub fn push_answer(serial: u32, accept: bool, now_ms: u32) -> bool;

/// A computer asks to watch this screen (section 9.7). Shown at the next lift of the pen or finger.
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
/// The question to show now, if any. The first call that returns it starts its 30 s.
pub fn live_question(now_ms: u32) -> Option<LiveQuestion>;
/// Allow (true) or Don't allow (false). False when not the current question or not yet ready.
pub fn live_answer(serial: u32, allow: bool, now_ms: u32) -> bool;

/// Stop on Share's Live view card, which turns Live view off: the computer watching through the link no longer
/// does, and a yes not yet spent goes; that computer's next start answers declined, once. httpd_link_live_end takes
/// the token and viewers.
pub fn live_stop_on_kindle();

/// What the UI should say once (a toast). Never the number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkNotice {
    /// a pushed PDF went into import/
    PushKept { name: String },
    /// an accepted PDF did not arrive whole; nothing kept
    PushFailed,
}
pub fn take_notice() -> Option<LinkNotice>;
```

### 14.2 For the SERVER lane

**The dispatch entry** (`rust/src/linkhttp.rs`, a child module of httpd.rs):

```rust
/// Bytes of body a short /link request may have (a plain JSON body, or a sealed body of one record).
pub(super) const LINK_SHORT_MAX: usize = 1100;
/// Bytes of head a /link request may have.
pub(super) const LINK_HEAD_MAX: usize = 2048;

/// The fixed answer to a request in the 2.4 form (section 16.1), any method.
pub(super) const OLD_COMPUTER_TEXT: &str = "This Kindle runs a newer Grimoire. Update Napture, then pair this computer again.";

/// What httpd.rs does next with a /link connection.
pub(super) enum LinkStep {
    /// The whole answer is in the connection's out buffer: write it and close, as any route.
    Answered,
    /// Hold the connection (an events wait): call link_held on every poll until it returns true, and
    /// link_conn_gone if the computer hangs up first.
    Held,
    /// A sealed PDF body follows: start the upload with link_push_start (httpd.rs).
    Push(LinkPushStart),
    /// A render: queue it as Share's renders are (two children at a time, oldest first, 8 queued per session);
    /// in the child, call link_render, which writes the whole answer.
    Render(LinkRender),
}

/// The one entry for every request whose path starts with "/link/". httpd.rs calls it once the head is in (at
/// most LINK_HEAD_MAX, within 5 s of accept) and, when Content-Length is at most LINK_SHORT_MAX, the whole body
/// too; for /link/v2/push/body, once the head and the first LINK_SHORT_MAX bytes of body are in. It applies the
/// gate of section 8.1 in its order, rule 0 first, reading every header with httpd's one duplicate-refusing
/// reader. Plain errors and sealed answers are both written here.
pub(super) fn link_request(c: usize, now_ms: u32) -> LinkStep;

/// A held connection, polled: true once its answer is in the out buffer.
pub(super) fn link_held(c: usize, now_ms: u32) -> bool;
/// The connection went away (hang-up, timeout, server stop) while held or receiving a push.
pub(super) fn link_conn_gone(c: usize);
/// The session a /link connection belongs to (None for the plain routes).
pub(super) fn link_conn_tag(c: usize) -> Option<SessionTag>;

/// A queued render: the job (cover, page or folder icon), the sealer for its request's counter, its session tag.
/// httpd keeps it with the queued connection. After a successful fork the parent drops it at once; on a failed
/// fork the parent calls link_render_refused, never link_render.
pub(super) struct LinkRender { /* the job, its sealer, its session tag */ }
/// Runs a render and writes its whole sealed answer into connection c's out buffer, as route does. Called only
/// in the render child (serve_in_child), after wipe_in_child kept this render's sealer. False when the answer is a
/// sealed error.
pub(super) fn link_render(c: usize, job: LinkRender) -> bool;
/// The fork failed: seals {"ok":false,"error":"busy"} in the parent and drops the job. Nothing is rendered in the
/// main process.
pub(super) fn link_render_refused(c: usize, job: LinkRender);
impl LinkRender {
    pub(super) fn tag(&self) -> SessionTag;
}
```

**Sealing and opening** (`rust/src/link.rs`), the two types children and the upload use:

```rust
/// One live session's identity for the process's lifetime (never reused). httpd keeps it beside every
/// connection, held answer, upload, render and Live view viewer it serves for a session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SessionTag(u64);

/// Seals one answer: the session's Kindle-to-computer key, the request's counter and route, the next record
/// index. Neither Clone nor Copy; moved to whoever writes the answer; erases its key when dropped. It refuses
/// (debug: panics; release: writes nothing and closes) to seal after its last record or at index 2^32 - 1, and it
/// adds what it seals to its session's byte count (section 8.6).
pub struct LinkSealer { /* key, counter, route, next index, whether the last record was sealed */ }
impl LinkSealer {
    /// One record of 1..=65536 bytes, not last: its 4-byte length and the sealed bytes, appended to `out`.
    pub fn record(&mut self, data: &[u8], out: &mut Vec<u8>);
    /// `data` of any length, cut into records of at most 65536 bytes, none last.
    pub fn records(&mut self, data: &[u8], out: &mut Vec<u8>);
    /// The last record (empty data allowed, except as record 0). After it the sealer seals nothing.
    pub fn last(&mut self, data: &[u8], out: &mut Vec<u8>);
}

/// Opens a sealed request body as its bytes come, record by record, never holding more than one record, with the
/// request rules of section 8.4.
pub struct LinkOpener { /* key, counter, route, next index, a partial record */ }
pub enum Opened {
    /// more records are expected
    More,
    /// the last record came; the body is whole
    Done,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    Truncated,
    Length,
    Tag,
    Trailing,
}
impl LinkOpener {
    /// Feeds bytes from the connection; appends the plaintext of every record that authenticated to `plain`,
    /// opening at most `max_records` records in this call (the rest stay buffered for the next call).
    pub fn feed(&mut self, wire: &[u8], plain: &mut Vec<u8>, max_records: usize) -> Result<Opened, OpenError>;
    /// The connection's Content-Length is used up: Err(Truncated) unless the last record came.
    pub fn end(&self) -> Result<(), OpenError>;
}
```

**Secrets and forks** (`rust/src/link.rs`):

```rust
/// What a child that forked without exec keeps of the link's secrets.
pub enum Keep<'a> {
    /// nothing (background jobs, Live view viewers)
    Nothing,
    /// this one render's sealer
    Sealer(&'a LinkSealer),
}
/// The first act of every child that forks without exec: every key, half-open session, card secret and sealer
/// but `keep` is zeroed in the child's copy of memory.
pub fn wipe_in_child(keep: Keep);
// The main process sets RLIMIT_CORE to 0 when the link first loads keys (cores_off, as 2.4 does).
```

**Session registry hooks** (`rust/src/link.rs`):

```rust
/// Whether the session behind a tag is still live. httpd checks it on every poll for every connection, held
/// answer, upload, render and viewer it keeps for a session, and closes or stops those whose session ended.
pub fn session_alive(tag: SessionTag) -> bool;
/// The Kindle goes to sleep: every session and half-open session ends, the pairing card closes (Failed(Asleep)),
/// a PDF or Live view question or transfer ends, the link's Live view token goes, and the UDP socket is no longer
/// wanted.
pub fn link_on_sleep();
// The row going off: link_set_enabled(false). Forget: forget, forget_all (14.1). Each ends sessions the same way.
```

**Discovery** (`rust/src/link.rs` keeps the datagrams, which need keys; `rust/src/linkfind.rs` owns the socket):

```rust
// In linkfind.rs, implemented by the SERVER lane:
/// The pairing card opened (true) or closed (false). While open, broadcast link::announcement every 2 s and
/// answer card probes; while closed, broadcast nothing. Called by link.rs only.
pub(crate) fn pairing_window(open: bool);

// In link.rs:
/// Whether the UDP socket on 47823 should be open: the row on, the Kindle awake, the build able. The socket is
/// non-blocking and polled by the main loop beside the server's (no thread).
pub(crate) fn udp_wanted() -> bool;
/// The card announcement (section 4.1), Some only while the card is open and its attempt has not reached the
/// comparison (none yet, or P1 answered).
pub(crate) fn announcement(port: u16) -> Option<Vec<u8>>;
/// The answer to a datagram that came to 47823 from `from`, to be sent to its source: a card probe while the card
/// is open, or a find probe from a paired computer (section 4.2). None for anything else, the 2.4 probe included.
/// Applies the budgets and rate limits of section 4 in their order.
pub(crate) fn udp_answer(datagram: &[u8], from: std::net::SocketAddr, now_ms: u32, port: u16) -> Option<Vec<u8>>;
```

`library_event_messages()` and the UDP change events go: changes reach the computer through `/link/v2/events`.

**Live view** (the app's tick, httpd.rs and live.rs):

```rust
// In link.rs:
pub enum LiveAsk {
    Nothing,
    /// start Live view's streams (no Share screen)
    Start,
    /// stop them (the computer let go, its token went, or no link viewer for 8 s); Share's own viewers keep it on
    Stop,
}
/// Called on every tick while the row is on: what the app does with Live view for the link. It tests the row and
/// sleep before any viewer count, and counts only link viewers for the link's own stop.
pub fn live_tick(live_on: bool, link_viewers: i32, now_ms: u32) -> LiveAsk;

// In httpd.rs (SERVER), carried over from 2.4 and bound to the session:
/// A token for the link's Live view (section 9.7), bound to the request's source address and to `tag`; it
/// replaces another computer's, whose viewers stop. None without an address or randomness.
fn link_live_open(peer: PeerId, tag: SessionTag) -> Option<String>;
/// The token goes (peer's, or whoever's) and every viewer admitted with it stops (SIGTERM, as live_stop does).
fn link_live_end(peer: Option<PeerId>);
// take_viewer records, per viewer slot, who admitted it (a link peer and its SessionTag, or Share), so that
// link_live_end and session ends reach exactly the link's viewers. Viewer children run wipe_in_child(Nothing).
```

**The PDF push in httpd.rs** (the upload machinery stays SERVER's; these are the hooks it gains):

```rust
// In linkhttp.rs, handed to httpd by LinkStep::Push:
pub(super) struct LinkPushStart {
    /// the PDF's bytes expected (the accepted offer's size)
    pub size: u64,
    /// the name to keep it under (cleaned)
    pub name: String,
    /// bytes of body still to come on the connection after what was already read
    pub wire_left: u64,
    /// body bytes already read after record 0 (to feed first)
    pub rest: Vec<u8>,
    /// opens records 1.. of the body
    pub opener: LinkOpener,
    /// seals the answer
    pub sealer: LinkSealer,
    pub tag: SessionTag,
    pub peer: PeerId,
}
/// The push ended: writes the sealed answer into c's out buffer (Ok: the name kept; Err: the error code), and
/// tells link.rs the transfer's end (state done or failed, notice, quiet time).
pub(super) fn link_push_done(c: usize, sealer: LinkSealer, result: Result<String, &'static str>);

// In httpd.rs (SERVER builds):
/// Starts the upload for an accepted push: busy and room checked again, Part made, Upload in Receiving with the
/// opener in place of the hash, the body's wire length counted apart from the PDF's length, the connection in
/// Body, `rest` fed. On a refusal it calls link_push_done with the error.
fn link_push_start(c: usize, p: LinkPushStart);
// body_take, for a link upload: wire bytes go through opener.feed(.., 2) (two records per poll); the plaintext
// goes through the existing %PDF- check and Part write; a feed error, plaintext past `size`, the wire length used
// up without Done (opener.end()), a stall, the body time, the session ending or Forget of its peer ends it with
// link_push_done(Err(..)) and upload_drop; Done with exactly `size` bytes commits the Part into import/, rescans,
// and calls link_push_done(Ok(name)).
/// Whether Share's upload (any state) is under way: a link offer is refused as busy then.
pub fn httpd_upload_busy() -> bool;
/// Whether a send ended less than UPLOAD_QUIET_MS ago (Share's or the link's).
pub fn httpd_upload_quiet(now_ms: u32) -> bool;
// And route_upload refuses a Share upload (409) while link::push_pending() is true, and (503) within the quiet time
// after a link transfer ended however it ended, with a body or without (declined, expired, cancelled):
pub fn push_pending() -> bool; // in link.rs: a question is up, or an accepted transfer waits for or receives its body
pub fn push_ended_within(now_ms: u32, ms: u32) -> bool; // in link.rs: a transfer ended less than ms ago
```

**The HTTP server's limits** (httpd.rs, section 11): the 5 s head deadline from accept, 4 slow head-reading or
draining connections per source address, draining only for a body not all in, eviction when full (a silent
connection, else the oldest draining, else the oldest head-reading), and the 404 for every path outside
`/link/` while only the link holds the server (with the Live view exception of section 11).

**What httpd.rs drops:** the 2.4 link's routes (`route_link_send`, `LinkUpload`'s hash, `/link/manifest`,
`/link/live/page` and the rest), the query-borne pairing, and every call into the old pairing, signature, ping,
change-event and live-ask functions. Rule 0 of the gate answers what is left of them. The request log shows a
/link request's route only.

## 15. Checklist for Napture

What the computer side changes to speak this protocol. `docs/link-protocol/js/grimoire-link-core.js` already does
every item marked (module); Napture does the rest. Everything here follows from the sections above.

**Pairing**

- [ ] (module) Fresh key and random per attempt; commit, then reveal only to the Kindle's answer; the number from
  the whole transcript; confirm; keep the pairing only after the Kindle's MAC checks; a MAC that does not check is
  ignored until the 150 s limit. Why: the order is what limits a machine in the middle to one guess in a million
  per attempt.
- [ ] (module) One attempt at a time, at most 3 a minute, never a retry of an attempt or a step by itself. Why:
  each attempt the computer starts is another guess for a machine in the middle.
- [ ] Start an attempt only when the user picks a Kindle and presses Pair; after any failure show the error's text
  and wait for the next press. Why: as above.
- [ ] List only Kindles that announce an open card (the module's `parseDatagram` kind `card`), with name and
  address, and tell the user to open Pair a computer on the Kindle first. Broadcast both probes of
  `discoveryProbes()`; show a `old-kindle` entry with its error text and no Pair button.
- [ ] The compare-the-number screen: show `numberText` large, with the Kindle's name from `begin()` beside it, as
  soon as `begin()` returns; ask "Does the Kindle show the same number?"; enable Confirm only after `reveal()`
  resolves; offer Cancel throughout (it calls `cancel()`); never ask the user to type a code. Why: the comparison
  is what authenticates the pairing.
- [ ] (module) Clean the computer's name (`cleanName`) and refuse a Kindle name that breaks section 3.
- [ ] Generate the computer's device id once (`newDeviceId()`), keep it in settings. Why: it is in the transcript
  the number covers.

**Keys and storage**

- [ ] Store `safeStorage.encryptString(record)` only; never the record itself. Refuse to pair when
  `safeStorage.isEncryptionAvailable()` is false, or when `safeStorage.getSelectedStorageBackend()` (where Electron
  offers it) returns `basic_text`. Why: settings files are readable by anything running as the user and end up in backups.
- [ ] (module) Ephemeral secrets and session keys stay in memory and are overwritten when done (best effort).
- [ ] Delete the 2.4 link's keys from settings (`grimoire_device_private_key`, each entry's `key` in
  `grimoire_links`, and `grimoire_links` itself) on the first start of the new version. Why: they are key material
  stored in clear, and they open nothing any more (section 16.3).

**Sessions and sealing**

- [ ] (module) Start sessions with the tag, verify the Kindle's MAC before use, restart after `no-session`,
  `replay` or `bad-record`, after 4 hours, near the counter and byte limits; never reuse a counter; at most 4
  requests in flight; seal and open every body by section 8 with AES-256-GCM; use no plaintext of a record that did
  not authenticate.
- [ ] Implement the module's `send` with Node's `http` in the main process: `agent: false` (one request per
  connection), connect to the IP literal the module gives (never a name), send exactly the module's headers, stream
  a body that is an async iterable with `stream.pipeline`, cap what is buffered at `ANSWER_WIRE_MAX`, and reject on
  errors and on the timeout given. Why: the Kindle refuses names in Host, browser headers and kept-alive
  connections.
- [ ] Never reach the Kindle from a renderer, and keep `webSecurity` on in every tab (never honour a switch that
  turns it off). Why: the keys stay in the main process, and pages must not reach the Kindle.
- [ ] Treat plain errors as hints (the module maps them to `LinkError` codes): never delete a pairing or warn of an
  attack because of one.
- [ ] Run `node docs/link-protocol/js/test.mjs` in Napture's tests, and once inside Napture's own Electron main
  process (or a development build) to confirm its crypto agrees.

**Finding the Kindle**

- [ ] When the Kindle does not answer at its saved address, send `session.find().datagram` by broadcast and to the
  last address, pass datagrams that come back to `check()` for 5 s, then `moveTo` and save the address. Why: a new
  lease is common, and only the paired Kindle can answer the find.

**PDF push**

- [ ] Call `pushPdf` with the file's size and `fs.createReadStream(file)` as the source; while `onState` says
  `asking`, show that the Kindle is asking, with a Cancel (an `AbortSignal`); say plainly when the Kindle declined
  or did not answer; never offer the same PDF again by itself.

**Live view**

- [ ] Get the Live page through `liveStart()` (it returns the same `{origin, path, cookie}` as before) and keep the
  Live pane as it is: a sandboxed, context-isolated view in its own in-memory partition, no navigation away, no
  new windows. While `onState` says `asking`, show "Allow on the Kindle to start watching". Call `liveStop()` when
  the pane closes. Why: the Kindle asks every time; the pane shows content from the network.
- [ ] Remove the code that sends Live view keys: the link is watch only.

**IPC**

- [ ] In every link IPC handler, check `event.senderFrame` (the main frame of Napture's own link page, by its URL
  and origin) and refuse any other sender; check every argument's type and size; never return the record, a key
  or a session secret to a renderer.

**Packaging (one-time settings)**

- [ ] Release builds turn off the Electron fuses `RunAsNode`, `EnableNodeOptionsEnvironmentVariable` and
  `EnableNodeCliInspectArguments`, turn on `EnableEmbeddedAsarIntegrityValidation` and `OnlyLoadAppFromAsar`,
  honour no remote-debugging switch, and are signed so that the system refuses injected libraries and debuggers
  where it can (with a hardened runtime: no `get-task-allow`, `disable-library-validation` or
  `allow-dyld-environment-variables` entitlement). Why: where the key store binds keys to the app's signature,
  it protects them only while the app refuses to run foreign code (section 6.2).

**Removals**

- [ ] Remove every screen capture call (`grimoire:screen`, `/link/screen.png`), its IPC handler and its preload
  entry; the 2.4 pairing, signing, host-proof and change-event code; and the UDP change-event listener (use
  `events()`).

**Forgetting**

- [ ] On Forget in Napture: `unpair()` in a session, then delete the stored record whatever the result; if the
  Kindle could not be reached, tell the user to forget the computer on the Kindle too.
- [ ] On `unknown-peer`: show the error's text, offer to pair again, and keep the stored record until the user
  decides. Why: the error is not authenticated.

## 16. Versions, older peers and migration

### 16.1 What this Kindle says to a 2.4 computer

A request whose path is under `/link/` but not of the form `/link/v<number>/...` (every 2.4 route:
`/link/pair/begin`, `/link/manifest`, `/link/send` and the rest), whatever its method and headers, is answered at
once, without reading its body, with:

```
HTTP/1.1 403 Forbidden
Content-Type: text/plain; charset=utf-8
Connection: close

This Kindle runs a newer Grimoire. Update Napture, then pair this computer again.
```

The text is fixed, in English, and never translated, so that any version of Napture can show or match it. It
avoids the word "off" on purpose: a 2.4 computer reads "off" in a 403 as the link being turned off. A 2.4 computer
shows its own message for a 403 ("The Kindle refused this request. Link it again."), which leads its user to
pair again, which then needs the update. The Kindle ignores the 2.4 probe and sends no 2.4 datagram (section
4.3), so a 2.4 computer does not list this Kindle for pairing.

A request under `/link/v<N>/` with N other than 2, from a later version, gets `400 {"error":"version"}`.

### 16.2 What a computer of this version says to a 2.4 Kindle

- A `GRIMOIRE-LINK/1 ` announcement (a 2.4 Kindle with its card open, or answering the 2.4 probe of section 4.3)
  is listed as a Kindle that needs an update, with the fixed text "This Kindle runs an older Grimoire. Update
  Grimoire on the Kindle, then pair again." It is never paired with.
- An answer on a `/link/v2/` route that is not this version's (not JSON, or no `error` code: a 2.4 Kindle answers
  unknown routes with plain text such as `404 not found`) means the same, with the same text.
- A plain error `version` means the Kindle runs a later version: "This Kindle runs a newer Grimoire. Update
  Napture, then pair again."

The module raises these as `LinkError` codes `old-kindle` and `newer-kindle`, whose messages are the texts above.

### 16.3 Migration

Pairings made with 2.4 do not carry over, on either side: every computer pairs again with the number comparison.
The Kindle deletes the 2.4 key file and the pre-2.4 folder on first start (section 6.6); Napture deletes the 2.4
keys from its settings (section 15). Napture's local page cache, keyed by the old Kindle id, is Napture's to keep
or drop.

## 17. Known limits

- **Live view is not encrypted.** The computer starts Live view over the encrypted channel, but the Live page, its
  scripts and its tile and pen streams then travel as plain HTTP, as for a phone or a browser. Anyone on the local
  network can watch the screen while the link's Live view runs (pen strokes as they are drawn included), and can
  alter what the page shows the watcher. The session token is in the clear too: a host that sees it and can send
  from the computer's address (by taking that address over, say) can watch until the token goes, at the latest when
  its session ends, Live view stops, or 8 s after its viewers leave. The Kindle's question, the watch-only rule and
  the private screens hold regardless. Encrypted Live view, with the frames sealed in the session and drawn by
  Napture itself, is a later step.
- **The Kindle shows a watch as it shows a browser's.** Live view's icon is the only sign on the Kindle that a
  computer watches, and it is not seen while a menu, a sheet, Settings or the Pages view covers a notebook.
- **A stolen long-term key is a silent man in the middle** for later sessions, until the pairing is forgotten on
  both sides (section 7.5). On systems whose key store answers any program of the same user, a program running as
  the user can take Napture's key.
- **What section 8.5 lists stays visible**: which kinds of operation happen and when, sizes and timing, and that
  a Grimoire device listens while the link is on.
- **The number defeats a machine in the middle only if the user compares it.** A user who confirms on the Kindle
  without looking pairs whatever computer asked.
- **Denial of service by a host on the network** remains possible in the ways the network itself allows: it can
  end a pairing attempt (a second P1, a cancel, a wrong reveal, with the `ps` it saw) or drop traffic. The limits of
  sections 4, 7 and 11 keep it from costing the Kindle more than that.

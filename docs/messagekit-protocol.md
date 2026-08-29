# messagekit — the base message protocol

**Status:** normative for the base layer, v0.1 (frozen surface).
**Owner:** messaging-architect (Lockamy Studios).
**Companion documents:**
`slash-builder/hearth` `docs/protocol.md` (the Hearth fabric protocol —
normative for everything true only because a message crossed the network),
`slash-builder/hearth` `proto/quickring/v1/quickring.proto` (the canonical
schema — authoritative for the wire *shape*; this document is authoritative
for the base layer's *semantics*).

---

## 0. What this document is, and what it deliberately is not

There is **one wire contract**. The envelope messagekit defines *is* the
Hearth envelope; a message crossing the box boundary is reframed, never
transcoded. This document specifies the half of that contract that is true
of a message **regardless of where it is going**:

| messagekit owns (this document) | Hearth owns (`hearth/docs/protocol.md`) |
|---|---|
| the envelope (`tag` + `oneof body`) | session lifecycle (Version / Hello / Ping) |
| tag correlation | networked pub/sub (Subscribe / Publish / Deliver) |
| the T / R / D grammar | device pairing |
| the `RError` **mechanism** | presence |
| the addressing model (endpoint, topic) | offline catch-up |
| the local transport (`AF_UNIX SOCK_SEQPACKET`) | the roster read |
| the remote-transport-provider seam + its capability gate | end-to-end encryption, the feed convention |
| framing and the size ceiling | fabric error codes |

The split is one of **ownership of behavior, not of file**. Both layers
generate from the one canonical `.proto`, whose `Envelope.body` oneof
enumerates every v1 message so that a capture is self-describing. A base
implementation that only speaks `TPing`/`RPing`/`RError` still parses a
`DDeliver` frame correctly; it simply has no fabric semantics to apply
to it.

**This document does not specify:** what any fabric payload *means*, topic
grammar, authentication, encryption, discovery of socket paths, or a
service/interface description language. Where those appear below, they
appear as boundaries — the places where messagekit stops.

---

## 1. The envelope

```proto
message Envelope {
  uint32 tag = 1;
  oneof body { /* every v1 message, by field number */ }
}
```

Every message on every transport is exactly one `Envelope`. There is no
outer header, no separate framing struct, and no envelope-level metadata
beyond `tag`.

**Serialization is protobuf**, canonical `quickring.v1`. An implementation
MUST NOT define a second wire format, a JSON alternative used on the same
transport, or a "compact" variant. (A JSON *profile* for protobuf-less
platforms is tracked as QR-31 and, if it ever ships, is a distinct
transport profile of the same schema — not a second schema.)

### 1.1 Framing

**There is no length prefix.** The transport supplies the message boundary:

- local: one `AF_UNIX SOCK_SEQPACKET` datagram = one `Envelope`;
- remote: one WebSocket binary frame = one `Envelope`.

This is what makes "reframe, never transcode" literally true — crossing the
box boundary moves the same bytes from a datagram into a WS frame.

**Ceiling: 1 MiB (`MAX_ENVELOPE_BYTES = 1 << 20`), hard.** A receiver MUST
reject an oversize frame **before attempting to parse it**, and the
rejection is a distinct error from a parse failure. `TVersion` /
`RVersion.max_envelope_size` may negotiate a *lower* ceiling; it can never
raise one above 1 MiB.

Anything larger crosses **by reference**, not by value — see §6.3.

### 1.2 The `tag` field

`tag` is a `uint32` correlation handle, and the **only** envelope-level
field besides the body. It is not a sequence number, not a timestamp, and
carries no ordering meaning. Its full semantics are §3.

### 1.3 An empty body is structurally valid and semantically malformed

`Envelope { tag, body: None }` decodes without error — a decoder MUST NOT
panic or fabricate a variant — but has no meaning. Treat it as a malformed
frame: answer `RError(MALFORMED_ENVELOPE)` if `tag != 0`, drop and log if
`tag == 0`.

### 1.4 The protocol-version token

The negotiated version string is `"quickring.v1"`, carried in
`TVersion.version` / `RVersion.version` and exposed by implementations as a
constant (`message_kit::WIRE_PROTOCOL`). **The token, not the package name,
is the load-bearing identifier.** Renaming the proto package or a
binding's module path is a source-only change; changing this token is a
wire break (§8).

---

## 2. The T / R / D grammar

Every body is exactly one of four kinds. **There is no fourth category and
no fifth kind.**

| Kind | Prefix | Meaning | Tag |
|---|---|---|---|
| Request | `T*` | asks for exactly one terminal reply | non-zero |
| Response | `R*` | the successful terminal reply to one `T*` | echoes the request's tag |
| Error | `RError` | the universal terminal alternative to **any** `R*` | echoes the request's tag |
| Delivery | `D*` | unsolicited push; never a reply to anything | **always 0** |

### 2.1 The two invariants

**(a) The tag/kind biconditional: `tag == 0 ⟺ Delivery`.**
A `T*`, `R*`, or `RError` on tag 0 is a protocol violation. A `D*` on a
non-zero tag is a protocol violation. This is enforced, not merely
documented, on every path that crosses a trust boundary.

**(b) One `T*` receives exactly one terminal response — its `R*` or an
`RError` — and never two.**
There is no partial reply, no progress response, and no second `R` on the
same tag. Something that must signal later is a **`D*` on tag 0**, not a
second reply.

The reference case is pairing, and it is the pattern to copy: `TPair(CLAIM)`
gets an immediate terminal `RPairClaimed` that deliberately carries **no
credentials**; the real outcome arrives later, unsolicited, as
`DPairResult` on tag 0, when the approving device acts. "One T, one R" stays
intact and the late event stays honest.

### 2.2 Violations

| Situation | Response |
|---|---|
| grammar violation, `tag != 0` | exactly one `RError(MALFORMED_ENVELOPE)` on that tag |
| grammar violation, `tag == 0` | logged and dropped — **never** a synthesized reply on tag 0 |
| handler returns no reply to a `T*` | the router synthesizes an `RError` rather than leaving the caller hanging |
| a `D*`'s handler returns a body | ignored; deliveries never expect a reply |

A conforming implementation SHOULD also reject a mismatched body on the
**send** side, before it reaches a socket, rather than emitting a frame it
knows to be ungrammatical.

### 2.3 The `RError` mechanism vs. the error catalogue

The **mechanism** — *any* `T*` may be answered by an `RError` instead of its
`R*`, on the same tag, terminally — is base-protocol and is specified here.

The **catalogue** belongs to the layer that defines the message. `RError`
carries `code` (enum), `message` (human-readable, never for programmatic
branching), and `details` (optional structured bytes whose schema varies by
code).

Base-layer codes — the ones a message could receive with no fabric involved
at all:

| Code | Value | Meaning |
|---|---|---|
| `TAG_IN_USE` | 10 | a `T*` arrived on a tag already outstanding **in the sender's own namespace** |
| `MALFORMED_ENVELOPE` | 11 | undecodable, empty-bodied, or grammar-violating frame |
| `UNKNOWN_MESSAGE_TYPE` | 12 | a well-formed envelope whose arm this peer does not implement |
| `ENVELOPE_TOO_LARGE` | 13 | exceeded the negotiated ceiling (§1.1) |

Everything else in the canonical `ErrorCode` enum (auth, topics, catch-up,
pairing, roster, and the generic band) is Hearth's catalogue and is
specified in `hearth/docs/protocol.md`.

> **Known gap — `ENDPOINT_UNREACHABLE = 14`.** A `T*` aimed at a local
> endpoint that is not exposed to remote senders, or not registered at all,
> deserves its own base-layer code. The vocabulary is ratified
> (data-architect, 2026-08-26) but the value has **not** landed in the
> canonical schema. Until it does, implementations emit
> `TEMPORARILY_UNAVAILABLE` as a deliberate stopgap — not `INTERNAL`, which
> means "hub-side bug, report to ops" and would let any unauthenticated
> peer manufacture false ops alerts. Deliberately **one** code for both
> "hidden" and "absent" (§6.2).

---

## 3. Tag correlation

### 3.1 Allocation

A tag is allocated by the **originator** of a `T*`, from a monotonic
counter, and echoed verbatim by the responder in the terminal reply. Tags
start at 1 (0 is reserved for deliveries), are freed when their terminal
reply arrives or the request times out, and wrap at `u32::MAX`.

A tag that is still outstanding MUST NOT be reused. An originator that
finds its next tag already pending fails the **new** request
(`TagInUse`) rather than evicting the old one — the original caller did
nothing wrong and must not be failed for a collision it did not cause.

### 3.2 Tag namespaces are per-connection **per direction**

**This is normative wire semantics, not an implementation note.**

A connection is bidirectional: both ends may originate. Each end allocates
tags from **its own** counter, and both counters start at 1. Therefore
**the same integer names two unrelated exchanges at the same time** — a
server's outstanding `T*` at tag 1 and a client's `T*` at tag 1 are
different messages, and neither is a collision with the other.

There is no wire field for direction, and **none is needed**: the grammar
already carries it.

> **The rule: classify first, correlate second.**
>
> - An inbound `R*` or `RError` is a reply to something **we** originated.
>   Its tag is in **our** namespace → correlate it against our pending map.
> - An inbound `T*` or `D*` was originated by the **peer**. Its tag is in
>   the **peer's** namespace → it is **never** matched against our pending
>   map. Dispatch it, and (for a `T*`) answer on that tag.

Consulting the pending map before classifying is a real defect with a
concrete victim: a peer's legitimate `T*` whose tag happens to equal one of
our outstanding requests gets misread as an ungrammatical reply and
dropped, so the peer never receives its one terminal response — breaking
§2.1(b) for a blameless sender. The failure is unreachable until both ends
can originate, which is exactly why it is settled at the protocol level
rather than left to each implementation to discover.

This rule also *strengthens* correlation: since only a terminal body may
resolve a pending tag, there is **no path** by which a peer can answer a
`TPing` with a `TPing` and have the originator receive a request as its
reply.

**A terminal reply matching nothing pending is an orphan.** Log and drop
it. Never dispatch it to a handler as though it were a fresh request.

### 3.3 The namespace is per *connection*

Tags are scoped to one connection (or one off-box session), not to a
process, a router, or an endpoint. Two connections may each have an
outstanding tag 1 with no relationship between them. An implementation
therefore keeps one pending map per connection, plus one for the single
remote-transport session.

### 3.4 Request/reply is asynchronous, always

A `T*` correlates to a **future**, never to a blocking call. **No
implementation may offer a synchronous cross-context send.** This is the
deliberate rejection of the Win32 `SendMessage` cross-thread deadlock, and
it is not a style preference: a handler that originates a `T*` back over
the connection it is currently servicing will deadlock any implementation
whose read loop awaits its handler inline. The read loop MUST hand
peer-originated messages to a separate dispatch path.

Ordering guarantee: **per-sender FIFO**, and never anything stronger. An
implementation MUST NOT let callers rely on a delivery having been
*handled* by the time the send returns.

Requests time out. The reference implementation uses 30 s; the timeout is
an implementation matter, but its *existence* is not — a request must never
hang forever.

---

## 4. Addressing

### 4.1 The model

Two address forms, and only two:

| Address | Names | Resolves to |
|---|---|---|
| `Endpoint(EndpointId)` | one registered handler, or one established local-bus connection | in-process registry → dialed/accepted connections → `NoRoute` |
| `Topic(String)` | a pub/sub topic | always the remote-transport provider |

`EndpointId` is an **opaque, strictly process-local** integer. It is not
stable across restarts, is not meaningful in another process, and **can
never name an off-box object**. Two processes each mint `EndpointId(1)` for
their own first endpoint.

Three consequences, all normative:

1. **An unrecognized `EndpointId` is a caller bug, not an off-box
   address.** It MUST resolve to `NoRoute` and MUST NOT fall through to the
   remote transport. Falling through turns a local typo into a silent
   off-box send.
2. **A caller may never choose a peer's `EndpointId`.** Ids are allocated
   only by the router that owns the namespace. Accepting a caller-supplied
   id lets a dialed peer's id collide with one of the dialer's own
   endpoints and silently route a message back to itself.
3. **Directed off-box addressing, when it arrives, is a new `Address`
   variant** carrying a fabric-scoped name — never a reused process-local
   integer. `Address` is therefore non-exhaustive from day one so that
   addition is additive.

message-kit keeps **no local topic registry** and performs **no topic-grammar
validation**. Topic naming, canonicalization, and authorization are the
fabric's.

### 4.2 Location transparency — and its exact limit

A handler addresses a target through one messenger API and cannot tell
whether it is one process or one continent away. **Addressing is
transparent. Failure and latency are not, and must not be.**

A remote send can fail, time out, or find no route, and the API says so
honestly — separate, inspectable outcomes, never a silently swallowed error
and never an unbounded hang. A death notification is observable for every
target: local drop, connection EOF, or the remote provider going unready.

### 4.3 A connection is addressable from both ends

An **accepted** connection is allocated an `EndpointId` and enters the
route table exactly as a **dialed** one does. Accept-side and dial-side are
one shape with one loop; any asymmetry between them is a defect.

This is what makes §2.1(b)'s late-`D*` pattern implementable at all: the
side that sends `DPairResult` is the side that *accepted* the connection.
A handler learns its peer's id from the origin of the message it is
handling, and — because that id is an **address, not a resource** — may
keep it and use it long after the handling call returned. That outliving is
the point; a back-channel scoped to one dispatch would be the wrong
lifetime for every multi-step flow the protocol has.

### 4.4 Connection lifetime

A connection's lifetime belongs to the **peer relationship** (EOF), not to
a local handle. A route-table entry is evicted when the connection ends —
EOF, transport error, or deliberate close — through the one loop both ends
share, so addressing a dead connection yields `NoRoute` rather than a
live-looking handle whose every send fails.

Deliberate close is an explicit operation that works identically on both
ends. It is deliberately **not** an RAII/drop handle: an accepted
connection has no caller to hold one, so an RAII dial side would
reintroduce the accept/dial asymmetry §4.3 forbids.

---

## 5. The local transport

**`AF_UNIX SOCK_SEQPACKET`. No kernel module.**

| Property | Source | Why |
|---|---|---|
| message boundaries | `SOCK_SEQPACKET` | one datagram = one `Envelope`; no length prefix, no re-framing |
| sender identity | `SO_PEERCRED` / `SCM_CREDENTIALS` | uid/pid **vouched by the kernel**, unforgeable by the sender |
| handle passing | `SCM_RIGHTS` | fds cross locally — and only locally (§6.3) |

The in-tree Binder driver is held as a possible future optimization path,
not a dependency.

### 5.1 Origin — the trust-boundary type

Every dispatched message carries an `Origin` describing the boundary it
crossed:

- **Local** — a kernel-vouched on-box peer (uid/pid from `SO_PEERCRED`), or
  a direct in-process dispatch. Carries the peer's `EndpointId` when the
  message arrived over a real connection (either side of it), and **no**
  peer for in-process dispatch — where there is genuinely no connection and
  no sender identity to address back. Saying "there is no back-channel
  here" honestly is required; inventing an id for it would be a lie the
  handler could not detect.
- **Remote** — reached through the remote-transport provider: off-box, and
  **not otherwise authenticated by messagekit**.

`Origin::Remote` deliberately carries **no** peer address, and the
asymmetry is the point: `Origin` is the trust-boundary type, and "you may
address this sender back" is a trust fact, not a convenience.

`Origin` is a plain value — it describes *who sent this*, and is never a
live resource.

### 5.2 On-box reachability is not the capability gate

Connecting to a registered endpoint's socket is gated by filesystem
permissions plus the kernel-verified peer credential. That is deliberately
**not** the same gate as off-box exposure (§6.2): an on-box peer is already
vouched for by the kernel; an off-box one never is.

Socket-path discovery is explicitly **out of scope**. Paths are shared out
of band.

---

## 6. The remote-transport-provider seam

### 6.1 One slot, one provider, no bridge

The router's route table has exactly **one** slot for off-box. A provider
(the Hearth daemon) registers into it and becomes a privileged participant
on the bus — **not** a bridge bolted between two systems. There is one
router and one seam.

The provider carries **fully-framed envelope bytes**. It MUST NOT
re-encode, rewrite, or inspect them; it reframes a datagram into a WS frame
and back. The trusted local router and the internet-facing provider are
**separate processes** and never share an address space.

### 6.2 The seam is a security boundary

Everything arriving through the provider is **untrusted-origin**, even
after the provider has decrypted it. The router applies a **capability
gate**: a remote-injected message reaches only endpoints explicitly exposed
to remote senders. **No ambient authority** — an endpoint is unreachable
from off-box until someone says otherwise, and exposure is revocable.

**"Hidden" and "absent" MUST be indistinguishable on the wire.** Both
produce the same code, so an off-box peer cannot enumerate which local
endpoints exist by telling a gated endpoint apart from a nonexistent one.

The inbound half of the seam obeys these rules:

1. A grammar violation is handled per §2.2.
2. Classify by direction before correlating (§3.2) — identical to the local
   bus, for the identical reason.
3. **The router never originates an off-box send for traffic it did not
   itself request.** The one terminal reply to a remote `T*` is *returned*
   to the provider, which sends it back down the session the request
   arrived on. The provider owns the session; the router does not.
4. A gated-out or unroutable `T*` (`tag != 0`) still gets exactly one
   terminal reply — a synthesized `RError`. §2.1(b) has **no exception for
   "we decided not to talk to you."** A gated-out `D*` (`tag == 0`) has
   nothing to reply with; the failure is reported to the provider only.
5. **The provider MUST support more than one inbound push in flight.** A
   dispatched handler may originate a remote `T*` whose `R*` can only
   arrive through a *different* inbound push. A provider that serialized
   every inbound frame onto one task would deadlock — the same
   cross-context blocking failure §3.4 rejects, one layer out. This is the
   provider's half of the seam contract.

### 6.3 Handles never cross the remote boundary

A message carrying a file descriptor or a memory handle is a **local-only
class**. Handles are `SCM_RIGHTS` facts, meaningless off-box, and are never
serialized into an envelope that leaves the machine.

Bulk data crosses **by reference**, re-resolved on the far side — a
content-addressed manifest reference carried as an opaque payload, with the
blocks moving out of band, or a peer-to-peer transfer the fabric merely
signals for. The 1 MiB ceiling (§1.1) is the hard backstop, and it applies
identically on both transports.

### 6.4 Liveness

A provider reports whether it currently has a live off-box connection.
`false` makes remote sends fail **fast** and fires the death notification
for every messenger watching a remote target, rather than letting callers
hang. An administrative session revocation is likewise an observable death,
not a silent stall.

---

## 7. Payloads are opaque to this layer

An envelope arm's payload fields are **not** this document's, and not
messagekit's. What a payload *says* — its field shapes, enum vocabularies,
and state machines — belongs to the layer that defines the message, and its
data model belongs to `data-architect`.

The practical test:

> *"Should this be a T or a D, and what tag does the answer come back on?"*
> → base protocol, this document.
> *"What fields does this payload carry and what are its states called?"*
> → the payload's owner.

A new envelope **variant** is a protocol decision. The **contents** of the
payload that variant carries is not.

---

## 8. Evolution — the schema is a one-way door

### 8.1 Rules

1. **Additive only, within a major version.** New fields and new envelope
   arms get new field numbers.
2. **Never remove or repurpose a field number.** Retiring a field means
   `reserved` on both the number *and* the name, so the compiler enforces
   it instead of a comment asking nicely.
3. **Reserve neighbours deliberately.** Where a sibling message is
   foreseeable, hold its numbers (e.g. the roster family holds 52–59; 106 is
   held for a push that v1 deliberately does not define).
4. **Soft transitions over hard ones:** add → migrate → remove, never a
   simultaneous swap.
5. **Every choice point is a `oneof`,** from day one, so a new alternative
   is additive rather than breaking.
6. **The bindings conform to the schema; they never extend it.** A binding
   that adds a field is a bug, not a feature. A change belongs in the
   canonical schema, once, for every binding.

### 8.2 The wire/source asymmetry

Adding an envelope arm is **purely additive on the wire** and
**source-breaking** for any binding whose users `match` on the body enum
without a catch-all. That asymmetry is real and is part of the contract:
downstream `match`es on the body MUST carry a wildcard arm.

### 8.3 Breaking

Pre-public-beta the protocol may break freely; that window is the only cheap
one and it does not come back. After launch there is **no in-place breaking
change**. A break is a **major-version bump**: a new protocol token, a new
subprotocol string and endpoint path, all agents and SDKs shipping together,
and the hub serving N and N+1 concurrently for **at least 90 days**.

The pending package rename (`quickring.v1` → the Hearth name) is exactly
such a coordinated break — QR-33 — and is deliberately **not** folded into
any refactor, extraction, or re-vendor. Package name and generated module
paths are source-only; the *token* (§1.4), the WebSocket subprotocol id, and
the hub's N/N+1 window are what make it a break.

### 8.4 Protocol minimalism

The 9P discipline: a small fixed set of message types. v1 defines **24
envelope arms**; the protocol stays under ~30 for its life. Every new type
earns its place or it does not exist.

Before adding one, in order:

1. **Is it a new *step* of an existing interaction?** Multi-step flows use a
   server-issued session handle plus a step enum (the `Twalk` pattern), not
   a new variant per step. Pairing is three steps in **two** arms.
2. **Is it T/R or D?** If something must signal later, that later signal is
   a `D*` on tag 0 — never a second `R` on the same tag.
3. **Which layer?** True of any message → base. True only on the network →
   fabric.
4. **Is it an envelope change at all,** or only a payload change? If the
   envelope already carries it and only the contents differ, it is not a new
   message type (§7).

---

## 9. Conformance

An implementation of this base layer is conforming when:

1. **It vendors a pinned copy of the canonical schema and generates its own
   bindings** (ADR-0002). No implementation owns the schema. Local edits to
   a vendored copy are a defect; drift is caught mechanically (in this repo:
   a sha256 pin enforced by CI *and* by the test suite — see
   `proto/VENDORED.md`).
2. **A captured frame is valid on both transports.** The same bytes decode
   identically whether they arrived in a `SOCK_SEQPACKET` datagram or a
   WebSocket frame. Reframing is the only thing that happens at the
   boundary.
3. **Every binding round-trips the same envelope.** Rust, Go, and Dart all
   bind to this one schema; a golden corpus that encodes byte-identically
   and decodes back to the same value in each is the proof (in this repo:
   `tests/golden_vectors.rs` + `tests/golden/*.bin`).
4. **The grammar is enforced, not just documented** — §2.1's biconditional
   on every trust-crossing path, on both the send and receive sides.
5. **The conformance suite is an external consumer**, compiling against the
   public surface only. A suite that needs private access is itself proof
   that the public surface is insufficient.

---

## 10. What is deliberately not in v0.1

Being explicit about the holes is part of the contract. None of the
following is an oversight:

| Not present | Why, and where it lives instead |
|---|---|
| **A remote-transport provider** | v0.1 ships the *seam* (the trait + inbound half), not an implementation. The Hearth daemon is QR-15. |
| **Directed off-box addressing** | `EndpointId` cannot name an off-box object (§4.1). It arrives later as a new `Address` variant, additively. |
| **Topic-grammar validation** | The fabric's / the hub's. messagekit keeps no topic registry. |
| **Catch-up, presence, pairing semantics** | Fabric layer. The base layer carries their envelopes without interpreting them. |
| **Endpoint discovery** | Socket paths are shared out of band. Not a protocol concern. |
| **An IDL / interface-description layer** | The envelope is the contract. No generated service stubs. |
| **A second wire format** | One format, one schema, forever within a major version. |
| **`ENDPOINT_UNREACHABLE = 14`** | Ratified but not yet in the canonical schema; stopgap documented in §2.3. |
| **The QR-33 rename** | A coordinated wire break (§8.3), deliberately not folded into anything else. |
| **Multi-provider / multi-fabric routing** | One off-box slot (§6.1). This is a typed message pipeline for one OS and one fabric — not a generic broker. |

---

## Appendix A — v1 envelope arms

24 arms. Base-layer implementations MUST route and classify all of them
correctly; interpreting a fabric arm's payload is the fabric's job.

| # | Arm | Kind | Layer |
|---|---|---|---|
| 10 / 11 | `TVersion` / `RVersion` | T / R | fabric (session) |
| 12 / 13 | `THello` / `RHello` | T / R | fabric (session) |
| 14 / 15 | `TPing` / `RPing` | T / R | fabric (session) |
| 20 / 21 | `TSubscribe` / `RSubscribe` | T / R | fabric (pub/sub) |
| 22 / 23 | `TUnsubscribe` / `RUnsubscribe` | T / R | fabric (pub/sub) |
| 24 / 25 | `TPublish` / `RPublish` | T / R | fabric (pub/sub) |
| 30 / 31 | `TCatchUp` / `RCatchUp` | T / R | fabric (catch-up) |
| 40 / 41 | `TPair` / `RPair` | T / R | fabric (pairing) |
| 50 / 51 | `TRoster` / `RRoster` | T / R | fabric (roster) |
| 99 | `RError` | Error | **base (mechanism)** |
| 100 | `DDeliver` | D | fabric |
| 101 | `DPresence` | D | fabric |
| 102 | `DPairClaim` | D | fabric |
| 104 | `DPairResult` | D | fabric |
| 105 | `DSessionRevoked` | D | fabric |

Held, not allocated: **52–59** (roster family), **103** (a future `DPair*`
push), **106** (a `DRosterChanged` push v1 deliberately does not define).

## Appendix B — design lineage

- **BeOS `BMessage` / `BMessenger`** — the typed, flattenable message and
  the location-transparent messenger. The core model.
- **Plan 9 / 9P** — the small fixed message set, tag discipline, and
  server-issued session handles instead of one message type per step.
- **Win32 message pump** — cautionary. §3.4 exists to reject it.
- **Android / Binder** — kernel-authenticated caller identity, death
  notification, versioned interface boundaries.
- **Fuchsia / FIDL** — wire-format evolution rules; capability routing with
  no ambient authority.
- **XMPP** — stream-resume, multi-device fanout, catch-up and E2E shapes,
  as fabric-layer precedent.

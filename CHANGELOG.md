# Changelog

All notable changes to **message-kit** will be documented in this file.

The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `messages` module: a curated, hand-listed façade over the vendored
  `quickring.v1` payload types (`TPing`, `RPing`, `TVersion`, `TPair`,
  `DDeliver`, ...). Corrects a gap in the interface spec's original §4
  re-export list (messaging-architect review
  #pullrequestreview-5030586439 §2): previously the only `Body` value an
  external caller could construct was `Body::RError`, which the router
  never treats as a request awaiting a reply — the crate was unusable
  for its stated purpose from outside itself. `crate::generated` stays
  private; `message_kit::messages::*` paths are the stable surface and
  survive QR-33's proto-package rename unchanged.
- `MessageError::GrammarViolation` — returned by `Messenger::deliver`/
  `request` when a body's `Kind` doesn't match what the method accepts
  (`Kind::Delivery` / `Kind::Request` respectively), before it reaches a
  socket or the local dispatch mailbox.
- The T/R/D grammar's `tag == 0 ⟺ Kind::Delivery` biconditional is now
  enforced by the router itself — on the local mailbox, both directions
  of the local-bus connection, and `InboundSink::push` — not just
  documented. A violation on `tag != 0` gets one synthesized
  `RError(MALFORMED_ENVELOPE)` back; on `tag == 0` it is logged and
  dropped, never answered on tag 0.
- `Router::register` is now fallible (`Result<Endpoint, MessageError>`);
  the local-bus runtime directory is created lazily on first `register`
  rather than in `Router::new`, which stays infallible and panic-free.

### Changed

- **Breaking (pre-1.0, unreleased):** `Router::dial_local`'s signature
  changed from `dial_local(id: EndpointId, path) -> Result<(), _>` to
  `dial_local(path, handler: H) -> Result<EndpointId, MessageError>`.
  The old signature let a caller choose the peer's `EndpointId`, which
  is allocated from a per-`Router` counter and could silently collide
  with the dialer's own ids, misrouting to the dialer's own handler
  instead of the peer with no error. `dial_local` now always allocates
  and returns a fresh id from the same counter `register` uses, and the
  connection is bidirectional — the caller supplies a `Handler` for
  whatever the peer pushes back, the same shape `register` already took.
- **Breaking (pre-1.0, unreleased):** `InboundSink::push` changed from
  `push(target, frame) -> Result<(), MessageError>` (which sent the
  reply itself, addressed at the *local* target rather than the
  originating off-box session) to
  `push(target, frame) -> Result<Option<Bytes>, MessageError>`, which
  returns the one terminal reply frame for the caller (the
  `RemoteTransport` provider) to send back down the session it received
  the request on. See `InboundSink::push`'s doc for the full contract.
- `Address` is now `#[non_exhaustive]`. An unrecognized
  `Address::Endpoint(id)` always resolves to `MessageError::NoRoute` —
  it never falls through to the configured `RemoteTransport`, which was
  a silent-misroute risk for a stale or typo'd id.
- In-process dispatch (`Messenger::deliver`/`request` against a locally
  registered endpoint) now goes through a per-endpoint mailbox and
  dispatch task instead of calling the handler inline on the caller's
  task. `deliver()` now returns once the message is enqueued, not once
  the handler has finished running — the local path's ordering guarantee
  is per-sender FIFO, matching the bus and remote paths, not a stronger
  synchronous guarantee callers should have relied on. No public
  signatures changed for this fix.
- A pending-tag collision now returns `MessageError::TagInUse` instead of
  silently evicting the original pending entry (which previously failed
  the original, well-behaved caller).
- Only a terminal body (`Kind::Response`/`Kind::Error`) can resolve a
  pending request tag; a non-terminal body arriving on a pending tag is
  logged and dropped as a grammar violation rather than incorrectly
  completing the waiting call.

### Notes

- **`Body` is not exhaustively source-additive.** `Body` is a generated
  `oneof`; adding a new envelope arm to the vendored schema is purely
  additive on the *wire*, but because `Body`'s concrete payload types are
  now part of this crate's public surface (via `messages`), adding an arm
  is source-breaking for any downstream `match` on `Body` without a `_ =>`
  wildcard. This asymmetry is deliberate and locked — see `src/messages.rs`.
- `ENDPOINT_UNREACHABLE = 14`, for a gated/unroutable `T*`'s synthesized
  `RError`, is **ratified** by data-architect (`ErrorCode` lives in the
  vendored wire schema, not this crate — see
  `dlockamy/vault: wiki/decisions/errorcode-endpoint-unreachable-ruling-2026-08-26.md`)
  but does not land in this repo yet: `message-kit` is a conforming
  implementation of the canonical `quickring.me` schema, not its owner
  (ADR-0002), so the value must land there first, then re-vendor through
  `fabric-kit`/`hub`, then here. Per the same ruling, the interim stopgap
  is `ErrorCode::TemporarilyUnavailable` (not `Internal`, as the
  messaging-architect's original review suggested — `Internal` means
  "hub-side bug, report to ops," and this path is a routine event any
  unauthenticated remote peer can trigger) — see `src/router.rs`'s
  `UNROUTABLE_TARGET_CODE`/`endpoint_unreachable_error`.

- Initial scaffold: `message-kit` Rust crate (local IPC framework with
  a pluggable remote-transport seam).
- `proto/v1/envelope.proto` — stub Envelope + RError + ErrorCode enum;
  full message set lands under DEV-2.
- `build.rs` — prost-build hook (commented out until the proto is
  fleshed out).
- Public module surface: `envelope`, `codec`, `transport`, `router`,
  `messenger`, `lifecycle`, `error`.
- `RemoteTransport` trait for the capability-gated off-box transport
  plug-in.
- `Router` stub.
- `MessageError` with `Transport`, `Decode`, `NoRoute`,
  `NotImplemented`, `Io` variants.
- `Jenkinsfile` for the studio's internal Jenkins (build → test →
  publish to Nexus cargo-hosted on tagged releases); installs
  `protobuf-compiler` for prost-build.
- `Makefile` with `all`, `build`, `lint`, `test`, `fmt`, `check`,
  `publish` targets.
- Project documentation: `README.md`, `AGENT.md`, `CONTRIBUTING.md`,
  `CODE_OF_CONDUCT.md`, `.github/CODEOWNERS`, this `CHANGELOG.md`.

### Notes

- Concrete transports (local AF_UNIX listener, the router internals,
  the handler API, and the lifecycle subsystem) are stubs. The protocol
  shape (Envelope + T/R/D + RError) is locked.

[Unreleased]: https://github.com/slash-builder/message-kit/commits/main

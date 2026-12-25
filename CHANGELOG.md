# Changelog

All notable changes to **message-kit** will be documented in this file.

The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Removed

- The unused `prost-types` dependency. Nothing in the crate or its generated code references `prost_types` (the schema
  imports no well-known type), it is not re-exported, and the crate is not a documented way to reach it. Removing it
  changes nothing observable: the public API and the rendered documentation, the wire format, the test results and the
  `tools/wire-diff` comparison against 0.2.1 are unchanged, and the packaged file list is identical. The only
  difference is one fewer crate in a consumer's dependency graph (`prost-types`).

## [0.3.0] - 2026-12-24

### Changed

- **The vendored `quickring.v1` schema is re-vendored** from `slash-builder/hearth` commit
  `0f01c4d7c10c38732f3f8703611d2e3bf4c539db` (sha256 `e9dd29e9cdc91af98c94fd19f7d3c4f1770f6b1ecf212f7929821c75d1d1d647`,
  previously `3823559f39fbe8ea913b47ded15ed077c1deb58ea7c00c43e830d082c3ace5b8`), and `src/gen/quickring.v1.rs` is
  regenerated with the same pinned generator (`prost-build` 0.13.5, `protox` 0.7.2). Four additions, nothing removed,
  renumbered, retyped or renamed:
  - `RVersion.hello_pop_format` (field 5, `u32`): the format of the device proof-of-possession message a client signs
    at `THello`, selected by the hub. 0 (or absent) is the unlabeled format; 1 is the labeled format.
  - `TCatchUp.after_message_id` (field 4, `Option<String>`): the id half of the `(since_ms, after_message_id)` catch-up
    cursor. Presence is significant: `None` and `Some("")` are different cursors and encode differently.
  - `RCatchUp.cursor_applied` (field 4, `bool`): whether the hub applied `after_message_id`.
  - `ErrorCode::CatchupCursorInvalid` (31, `CATCHUP_CURSOR_INVALID`): `after_message_id` is neither empty nor a canonical
    ULID.
  The rest of the schema change is documentation comments. The crate only carries these fields: sessions, catch-up
  and the proof-of-possession check are the hub's and `fabric-kit`'s, and nothing in this crate acts on them.
- The documentation examples name `0.3` as the version to depend on.

### Compatibility

- **Wire:** additive. A message with the new fields at their defaults encodes to exactly the bytes 0.2.1 produced
  (every existing golden vector is unchanged), a message from 0.2.1 decodes with the new fields at their defaults, and
  a 0.2.1 peer skips the new fields as unknown. `ErrorCode` 31 reaches a 0.2.1 peer as an unrecognised code number in
  `RError.code`, which is an `i32`.
- **Rust API: breaking, hence 0.3.0.** `cargo semver-checks` against 0.2.1 requires a new major version
  (`constructible_struct_adds_field` for the three structs, `enum_variant_added` for `ErrorCode`). To migrate, a
  struct literal for `RVersion`, `TCatchUp` or `RCatchUp` needs the new field or `..Default::default()`, and an
  exhaustive `match` on `ErrorCode` needs an arm for `CatchupCursorInvalid` (or a wildcard). Existing variants keep
  their relative order.

### Added

- `tests/schema_additions.rs`: byte-level tests of the four additions, including that a message with the new fields
  at their defaults encodes to the 0.2.1 bytes and that 0.2.1 bytes decode with the defaults.
- New golden vectors: `r_version_hello_pop_format`, `t_catchup_after_message_id`, `t_catchup_after_message_id_empty`,
  `r_catchup_cursor_applied`, `r_error_catchup_cursor_invalid`.
- `tools/wire-diff` now compares against the published 0.2.1, accounting for the four additions explicitly, and checks
  that a 0.2.1 decoder reads a message that carries them as the same message without them.

## [0.2.1] - 2026-12-23

### Changed

- **The generated code is committed.** The Rust types for the `quickring.v1` schema live in
  `src/gen/quickring.v1.rs`, and the crate has no build script. `prost-build` and `protox` are no longer
  build-dependencies, so a project that depends on this crate no longer downloads or compiles them or the crates
  beneath them: 34 fewer crates for a `default-features = false` consumer and 33 fewer for a default one (on a single
  host target; 40 and 36 across all targets), and `prettyplease`, which sets `links`, is gone from the graph.
  The public API, the wire format and every golden vector are unchanged, and `cargo semver-checks` against 0.2.0
  reports no change.
- The generated file records, in its header, the sha256 of the schema it was generated from and the generator
  versions (`prost-build` 0.13.5, `protox` 0.7.2). Its body is byte-identical to what the build script produced.

### Added

- `tools/regen-proto.sh` regenerates `src/gen/quickring.v1.rs` with a pinned generator (`tools/regen-proto`, an
  unpublished crate with its own `Cargo.lock`). It refuses a schema that does not match its pin.
- A `generated-code` CI job runs the script and fails on any difference, and `tests/generated_code_pin.rs` checks the
  generated file's header against the schema pin from `cargo test`.
- `tools/wire-diff`, an unpublished crate that depends on this crate and on the published 0.2.0 side by side and
  checks that both encode and decode the same randomly generated messages identically.

## [0.2.0] - 2026-12-15 - first public release

> The crate was developed privately before this release. The entries below
> are that history, kept as written; nothing before 0.2.0 was published to
> crates.io.

### Changed

- **Published to crates.io as `slashbuilder-message-kit`.** The library
  name is unchanged (`message_kit`), so `use message_kit::...` needs no edit.
  Consumers that want the short name in `Cargo.toml` can write
  `message-kit = { package = "slashbuilder-message-kit", version = "0.2" }`.
- The MSRV is declared (`rust-version = "1.81"`) and tested in CI.

### Added

- **`runtime` cargo feature, on by default.** The local-bus runtime (`Router`, `Endpoint`, `InboundSink`,
  `Messenger`, `Handler`, `Origin`, `Address`, `EndpointId`,
  `DeathNotification`, `RemoteTransport` and the `AF_UNIX SOCK_SEQPACKET` bus)
  and its dependencies (`tokio`, `tokio-seqpacket`, `async-trait`, `libc`,
  `tracing`) now sit behind it. The wire layer (`Envelope`/`Body`/`RError`/
  `ErrorCode`/`Kind`, `encode`/`decode`, `MAX_ENVELOPE_BYTES`,
  `WIRE_PROTOCOL`, `MessageError`, `messages`) is always compiled. A client
  that only speaks the wire uses
  `slashbuilder-message-kit = { version = "0.2", default-features = false }` and its tree
  is `prost` + `bytes` + `thiserror` only. **Not breaking:** the feature is
  default-on, so existing consumers see the identical surface, module paths
  and behaviour; no frozen item moved. `scripts/check-wire-only.sh` (wired into
  CI; run it with `sh scripts/check-wire-only.sh`) fails if the wire-only tree
  regains any runtime dependency. Side effect worth knowing: the wire layer
  has no `AF_UNIX` dependency, so it should build on Windows and macOS.

### Frozen — interface lock, 2026-08-28

**message-kit's v0.1 public surface is frozen.** Both one-way-door lock
blockers are closed: server-originate-to-peer (ruled Option B) and
connection eviction (F8, same change).

**Frozen scope** — the crate-root re-export block in `src/lib.rs` *as a
whole*, plus the `messages` façade module:

| | |
|---|---|
| wire types + codec | `Envelope`, `Body`, `RError`, `ErrorCode`, `Kind`, `encode`, `decode`, `MAX_ENVELOPE_BYTES`, `WIRE_PROTOCOL`, `MessageError` |
| payload façade | the `messages` module (hand-listed, not a glob) |
| runtime | `Router`, `Endpoint`, `Messenger`, `Handler`, `Origin`, `Address`, `EndpointId`, `DeathNotification` |
| local transport | the `AF_UNIX SOCK_SEQPACKET` bus behind `Router::register` / `Router::dial_local` |
| remote seam | `RemoteTransport` (**trait only**), `Router::remote_inbound()` → `InboundSink`, and the capability gate (`expose_to_remote` / `hide_from_remote`) |
| feature surface | the `runtime` feature name, its default-on status, and the wire-only (`default-features = false`) set (the wire rows above plus `messages`), per the maintainer's ruling. Removing or renaming any of these, moving one behind a feature, or turning the default off needs 0.2.0 |

**Behavior is frozen alongside shape**, not just signatures:

- `tag == 0 ⟺ Kind::Delivery`, enforced on every trust-crossing path
  (local mailbox, both directions of a local-bus connection,
  `InboundSink::push`) and on the send side before a frame is emitted.
- One `T*` receives exactly one terminal reply — its `R*` or an `RError`.
  A handler that returns nothing gets an `RError` synthesized rather than
  leaving the caller hanging; a gated-out or unroutable `T*` still gets one.
- **Tag namespaces are per-connection per direction**: classify by direction
  *before* correlating, so a peer-originated `T*` is never swallowed by a
  colliding outstanding tag of ours, and only a terminal body can ever
  resolve a pending tag.
- An unrecognized `EndpointId` is `NoRoute` and **never** falls through to
  the remote transport; "hidden" and "absent" are indistinguishable to an
  off-box peer.
- No read loop awaits a handler inline — the cross-context blocking call
  this protocol exists to reject.
- Ordering is per-sender FIFO, never stronger.

**Deliberately outside the freeze:** the remote-transport *provider* (the
Hearth daemon — v0.1 ships the seam, not an implementation), the
planned package rename, directed off-box addressing (a future `Address`
variant — hence `#[non_exhaustive]`), topic-grammar validation, catch-up /
presence / pairing *semantics*, endpoint discovery, and any second wire
format. Full list: `docs/messagekit-protocol.md` §10.

**How the lock bar is met** (external conformance suite through public
re-exports only): `tests/golden_vectors.rs`,
`tests/server_originate.rs`, `tests/runtime.rs`,
`tests/public_api_smoke.rs` and `tests/vendored_proto_pin.rs` all live in
`tests/` and link the crate externally, seeing nothing but `lib.rs`'s
public surface. `crate::generated` stays private.

### Fixed

- **The crate now actually builds on macOS.** `tokio-seqpacket` was a
  plain, universal `[dependencies]` entry, but the local `AF_UNIX
  SOCK_SEQPACKET` bus it backs is a Linux/Android-only OS facility — macOS's
  own kernel returns `EPROTONOSUPPORT` for
  `socket(AF_UNIX, SOCK_SEQPACKET, 0)` (confirmed directly against a probe
  program, not inferred from a library error), and `tokio-seqpacket` 0.9.1's
  own macOS `cfg` arm is separately, genuinely broken at compile time
  regardless (unresolved `getpeereid`/`SOL_LOCAL`/`LOCAL_PEEREPID` imports,
  `.as_mut_ptr()` on scalar types) — flagged already in `ci/cross-platform-
  build-matrix` but never fixed there. `tokio-seqpacket` is now a
  `[target.'cfg(any(target_os = "linux", target_os = "android"))'.
  dependencies]` entry instead. `Origin::current_process()` no longer needs
  the crate at all (it only ever called `libc::getuid()`/`getpid()`
  internally; now inlined directly with a plain `libc` dependency).
  `Router::register`/`Router::dial_local`/`Router::disconnect` keep their
  frozen v0.1 signatures on every platform — the real local-bus
  implementation is unchanged on Linux/Android, and every other platform
  gets an immediate, honest `MessageError::Io` (`ErrorKind::Unsupported`)
  instead of a build that cannot compile. `tests/runtime.rs`,
  `tests/server_originate.rs`, and `tests/public_api_smoke.rs` (all
  exclusively exercise a live local-bus connection) are gated the same way,
  so `cargo test` reports them as genuinely absent on an unsupported
  platform rather than failing against a fallback that can only ever error.
  **Downstream note:** this fix lands here first; downstream crates such as `fabric-kit` each need their own dependency bump
  once this is published before it reaches them.

### Added

- **`docs/messagekit-protocol.md` — the base wire contract**, previously a
  standing gap. Normative for the base layer: the envelope and its framing,
  the T/R/D grammar and the `RError` *mechanism* (as distinct from the
  fabric's error *catalogue*), tag correlation — including
  **per-direction tag namespaces**, stated as wire semantics rather than
  left as an implementation note — the addressing model and the exact limit
  of location transparency, the `AF_UNIX SOCK_SEQPACKET` local transport,
  the remote-transport-provider seam and its capability gate, wire-format
  evolution rules, and an explicit list of what v0.1 deliberately does not
  contain.
- **`tests/golden_vectors.rs` + `tests/golden/*.bin` — the wire-compat
  gate.** A fixed corpus covering **every** envelope arm (all 24, plus both
  nested step-oneofs in every arm, optional fields set and unset, empty and
  populated repeated fields, zero-valued and non-zero enums, and the
  empty-body degenerate cases). Each vector must encode byte-identically to
  its committed golden and decode back to the identical value. An arm added
  to the schema makes the suite **fail to compile** (the coverage guard
  matches `Body` deliberately without a wildcard), so the corpus cannot
  silently fall behind the schema. This is the gate `fabric-kit`'s
  extraction onto message-kit sits behind: the invariant that must
  hold is not "it compiles" but "the bytes did not move".

- **Vendored-schema drift gate.** `scripts/check-vendored-proto.sh`
  (offline sha256 pin check, wired into CI
  ahead of cargo) and
  `tests/vendored_proto_pin.rs` (the same check from `cargo test`, so
  `cargo test` catches it without CI). message-kit is a **conforming
  implementation** of the canonical `quickring.v1` schema, not its owner
  (ADR-0002); a hand-edited vendored `.proto` now fails loudly with the
  re-vendor procedure in the failure text instead of silently changing
  generated types. `scripts/check-vendored-proto.sh --remote` additionally
  reports whether canonical HEAD has moved ahead of the pin — informational,
  never a failure, because a pinned vendor is the point.

- **A local-bus connection is now addressable from both ends.** Every
  connection *accepted* on a registered `Endpoint`'s socket is allocated an
  `EndpointId` and registered in the route table, exactly as a dialed one
  already was — so a registered `Handler` can originate a `T*`, or the
  protocol's canonical later-`D*` (`DPairResult` on tag 0), back to the
  peer that connected to it. Previously the accept side had a `pending` map
  but nothing named the connection, so a server could do exactly one thing:
  return one terminal reply, inline, from `handle()`. Ruled by the
  maintainer (Option B).
- `Router::disconnect(EndpointId) -> bool` — deliberately close a local-bus
  connection, dialed or accepted, from either end. Idempotent; `false` for
  an id that names no live connection.
- `Origin::local`, `Origin::local_peer`, `Origin::peer()` — constructors and
  accessor, so a downstream crate can build an `Origin` for its own
  `Handler` unit tests now that the `Local` variant is `#[non_exhaustive]`.
- `messages` module: a curated, hand-listed façade over the vendored
  `quickring.v1` payload types (`TPing`, `RPing`, `TVersion`, `TPair`,
  `DDeliver`, ...). Corrects a gap in the interface spec's original §4
  re-export list (design review §2): previously the only `Body` value an
  external caller could construct was `Body::RError`, which the router
  never treats as a request awaiting a reply — the crate was unusable
  for its stated purpose from outside itself. `crate::generated` stays
  private; `message_kit::messages::*` paths are the stable surface and
  survive the planned proto-package rename unchanged.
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

- **Re-vendored the canonical schema from its new home,
  `slash-builder/hearth` @ `935712a`** (sha256 `ea45cdd9…`, was
  `007babb2…`). The canonical schema moved out of `quickring/quickring.me`
  on 2026-08-22 (`quickring.me@53bf891`) — that repo's `main` no longer has
  a `proto/` directory, so every pointer at it, including ADR-0002's own
  text and `fabric-kit`'s `proto/VENDORED.md`, is stale. Two upstream
  changes came with the re-vendor, **neither of which moves a byte any
  conforming implementation emits today** (proved by the golden-vector
  suite):
  - `RVersion.server_version` (field 4) now carries its **ratified**
    normative text: diagnostic only, MUST NOT drive protocol behavior
    (only `version`, field 1, governs negotiation), unauthenticated so no
    trust decision may rest on it, empty renders as "unknown" and never as
    malformed, opaque display string (RECOMMENDED `"<semver>+<shortsha>"`,
    SHOULD stay ≤ 64 bytes). The field itself already existed in the old
    pin; the ratification is what was missing.
  - `TSubscribe.since_ms` (field 2) is now `reserved`: a
    subscription is **always forward-only**, and catch-up across a gap is
    `TCatchUp`'s job and `TCatchUp`'s alone — one catch-up path, not two.
    No message-kit code referenced it. `TCatchUp.since_ms`, a different
    message, is untouched.

  message-kit and `fabric-kit` are consequently no longer byte-identical to
  each other; message-kit is now the copy that matches canonical, and
  `fabric-kit`'s copy disappears when it re-bases onto published
  message-kit. See `proto/VENDORED.md`.
- **Breaking (pre-1.0, unreleased):** `Origin::Local` gained a
  `peer: Option<EndpointId>` field — the handler's addressable back-channel
  to the sender. `Some(id)` for anything that arrived over a real local-bus
  connection (either side of it); `None` for in-process dispatch, where
  there is genuinely no connection and no sender identity to address back.
  `Origin` stays `Copy + Eq`: an `EndpointId` is an **address**, not a
  resource, which is what lets a handler keep it and use it long after
  `handle()` returned — the lifetime the pairing flow actually needs.
  `Origin::Remote` deliberately carries no peer: `EndpointId` is a strictly
  process-local namespace and cannot name an off-box object.
- **Breaking (pre-1.0, unreleased):** the `Origin::Local` *variant* is now
  `#[non_exhaustive]` as well as the enum. Enum-level `#[non_exhaustive]`
  (added earlier) protects against a new *variant*; it does nothing for a
  new *field*, which is exactly what this release adds. Construct with
  `Origin::local`/`Origin::local_peer`; match with `Origin::Local { uid, .. }`.
  Future fields are now additive.
- **Tag namespaces are per-connection *per direction*.** Both ends of a
  connection allocate tags from their own counter starting at 1, so the
  same integer names two unrelated exchanges at once. The receive paths
  (local bus and `InboundSink::push`) now classify by direction *before*
  consulting `pending`: only a terminal body (`R*`/`RError`) is a reply to
  something this side originated, so only a terminal body is ever
  correlated. A peer-originated `T*` is dispatched and answered normally
  even if its tag equals one we have outstanding. Previously `pending` was
  consulted first, so a peer's legitimate `T*` on a colliding tag was
  logged as a grammar violation and dropped — the peer never received its
  one terminal reply. Only reachable once both ends could originate, which
  is why it is settled here. This also *strengthens* the earlier rule that
  only a terminal body may resolve a pending tag: there is now no path by
  which a non-terminal body can.
- **The local-bus read loop no longer awaits `handle()`.** Each connection
  gained a dispatch mailbox and task, the same shape the in-process path
  got earlier. Without this, the newly-granted ability to originate from a
  handler was unusable: a handler issuing a `T*` back over its own
  connection blocked the very loop that had to read the `R*` — the
  cross-context blocking call this protocol exists to reject. Ordering
  stays per-sender FIFO, never stronger. No public signatures changed.
- **`bus_conns` now evicts (F8).** A connection removes itself from the
  route table when it ends — EOF, transport error, or `Router::disconnect`
  — through the one connection loop both ends share, and `Endpoint::drop`
  evicts its accepted connections synchronously. Previously the map was
  insert-only: a dead dialed connection's entry persisted forever, leaking
  over many dial/die cycles. Addressing a dead connection is now
  `MessageError::NoRoute` rather than a live-looking handle whose every
  send fails. `dial_local` deliberately still returns a bare `EndpointId`
  rather than an RAII handle — an accepted connection has no caller to hold
  one, so an RAII dial side would reintroduce the accept/dial asymmetry
  this design exists to remove.
- `RemoteTransport` providers must be able to have more than one
  `InboundSink::push` in flight. `push` awaits the target handler, and that
  handler may now originate — including a remote `T*` whose `R*` can only
  arrive through a different `push` call. Documented on `push`.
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
  pending request tag, so a peer cannot answer a `TPing` with a `TPing`
  and have the caller receive a request as its reply. *(Superseded in the
  same Unreleased cycle by the per-direction tag-namespace rule above: a
  non-terminal body on a pending tag is no longer dropped as a grammar
  violation — it is a legitimate peer-originated message in the peer's own
  tag namespace and is dispatched. The invariant this bullet protects is
  unchanged and now holds by construction.)*

### Notes

- **`Body` is not exhaustively source-additive.** `Body` is a generated
  `oneof`; adding a new envelope arm to the vendored schema is purely
  additive on the *wire*, but because `Body`'s concrete payload types are
  now part of this crate's public surface (via `messages`), adding an arm
  is source-breaking for any downstream `match` on `Body` without a `_ =>`
  wildcard. This asymmetry is deliberate and locked — see `src/messages.rs`.
- `ENDPOINT_UNREACHABLE = 14`, for a gated/unroutable `T*`'s synthesized
  `RError`, is **ratified** by the maintainer (`ErrorCode` lives in the
  vendored wire schema, not this crate)
  but does not land in this repo yet: `message-kit` is a conforming
  implementation of the canonical `quickring.me` schema, not its owner
  (ADR-0002), so the value must land there first, then re-vendor through
  `fabric-kit`/`hub`, then here. Per the same ruling, the interim stopgap
  is `ErrorCode::TemporarilyUnavailable` (not `Internal`, as the
  the original design review suggested — `Internal` means
  "hub-side bug, report to ops," and this path is a routine event any
  unauthenticated remote peer can trigger) — see `src/router.rs`'s
  `UNROUTABLE_TARGET_CODE`/`endpoint_unreachable_error`.

- Initial scaffold: `message-kit` Rust crate (local IPC framework with
  a pluggable remote-transport seam).
- `proto/v1/envelope.proto` — stub Envelope + RError + ErrorCode enum;
  full message set lands in a later change.
- `build.rs` — prost-build hook (commented out until the proto is
  fleshed out).
- Public module surface: `envelope`, `codec`, `transport`, `router`,
  `messenger`, `lifecycle`, `error`.
- `RemoteTransport` trait for the capability-gated off-box transport
  plug-in.
- `Router` stub.
- `MessageError` with `Transport`, `Decode`, `NoRoute`,
  `NotImplemented`, `Io` variants.
- Project documentation: `README.md`, `CONTRIBUTING.md`,
  `CODE_OF_CONDUCT.md`, `.github/CODEOWNERS`, this `CHANGELOG.md`.

### Notes

- Concrete transports (local AF_UNIX listener, the router internals,
  the handler API, and the lifecycle subsystem) are stubs. The protocol
  shape (Envelope + T/R/D + RError) is locked.

[Unreleased]: https://github.com/slash-builder/message-kit/commits/main
[0.3.0]: https://crates.io/crates/slashbuilder-message-kit/0.3.0
[0.2.1]: https://crates.io/crates/slashbuilder-message-kit/0.2.1
[0.2.0]: https://github.com/slash-builder/message-kit/releases/tag/v0.2.0

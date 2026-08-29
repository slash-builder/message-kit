# Messaging Kit — Agent Context
# slash-builder/message-kit
#
# Paste this file into your AI's system prompt to work on this repo.
# ─────────────────────────────────────────────────────────────────────────────

You are working on **Messaging Kit** — messagekit: the studio's local IPC
base, AF_UNIX SOCK_SEQPACKET router, T/R/D + RError grammar, and the
canonical protobuf message envelope, by Douglas Lockamy at Lockamy Studios.

This Kit owns the base message protocol. Quickring's Current fabric is
the **remote-transport provider** that plugs into the messagekit router —
not a parallel protocol. One pipeline, two services, one wire format,
one seam at the box boundary. Be conservative; the envelope here is the
canonical wire shape for the entire studio.

---

## What Messaging Kit is

A Rust library that defines the message envelope, the T/R/D grammar,
local IPC over `AF_UNIX SOCK_SEQPACKET`, and the registry + router for
in-process message dispatch. It works with zero Quickring; remote
delivery is plugged in by a separate process (Quickring's Current
daemon) via the `RemoteTransport` interface.

Strategic home is slash-builder (clusterzer0 dissolved into slash-builder
2026-08-23). The physical repo move from `devicenix/core` to
`slash-builder/message-kit` is complete.

---

## Protocol shape

```
Envelope {
  tag: u32                     — correlation id for T/R pairs (0 = D-message)
  body: oneof {
    T*      — request (client → server), field numbers 10–15/20–25/30/31/40/41/50
    R*      — response (server → client), same neighbourhoods
    RError  — terminal error alternative to any R*, field 99
    D*      — async delivery (server → client, tag always 0), fields 100–105
  }
}
```

The wire format is **protobuf** (`prost`), generated from a **byte-identical
vendored copy** of `quickring/fabric-kit`'s `proto/quickring/v1/quickring.proto`
(package `quickring.v1`, kept unrenamed pre-QR-33 — see `proto/VENDORED.md`).
message-kit is the *second implementation* of the one shipping wire
contract, not a competing definition: same field numbers, same
`ErrorCode` catalogue, all ~24 oneof arms generated (never truncated to a
"base-layer subset"). The envelope is shared across local IPC and
Quickring's remote transport — the same bytes flow through both. Quickring
only swaps the *transport* (`AF_UNIX` socket ↔ WebSocket) at the box
boundary; crossing it reframes the bytes, it never re-encodes them.

The hand-written `Kind` classifier (`src/envelope.rs`) recovers the T/R/D
grammar proto3 itself can't express — see
`dlockamy/vault: wiki/decisions/message-kit-interface-spec-2026-08-25.md`
(the messaging-architect's lockable interface spec) for the full
rationale and the `RemoteTransport`/`Router`/`Messenger` surface this Kit
still owes (the runtime slice, not yet implemented).

---

## Scope

**In scope:**

- `proto/quickring/v1/quickring.proto` — the vendored canonical envelope +
  full message set: a pinned copy of `slash-builder/hearth`'s canonical
  schema (see `proto/VENDORED.md` for provenance and the drift gate).
- Generated bindings for the envelope (`build.rs` via `protox` +
  `prost-build`), plus the hand-written `Kind` classifier and
  `encode`/`decode` codec (`src/envelope.rs`, `src/codec.rs`) — **done**.
- Local IPC bus: `AF_UNIX SOCK_SEQPACKET` listener + connection model.
- Registry: register a handler under an address.
- Router: route table, fanout, T/R correlation.
- `RemoteTransport` provider interface — capability-gated; remote
  delivery is a privileged participant on the bus, not a parallel path.
- Death-notification + liveness (`DEV-7`).
- Messenger / looper / handler API for handler authors (`DEV-6`).

**Out of scope:**

- The Quickring fabric protocol — pairing, presence, pub/sub semantics,
  E2E encryption — those live in Fabric Kit / Quickring.
- The Current daemon itself — that's a Quickring product.

---

## Stack

- Rust 2021 edition.
- `prost` v0.13 + `prost-build` + `protox` (build.rs; pure-Rust proto
  compilation, no system `protoc` needed — matches `fabric-kit`'s
  build.rs pattern exactly).
- `tonic` (optional, if gRPC-flavored bindings prove useful).
- `tokio` v1 (`net`, `io-util`, `sync`).
- `bytes` v1.
- `tracing`.
- `thiserror`.

---

## Architecture (planned)

```
message-kit/
├── proto/
│   ├── VENDORED.md          — vendor provenance + refresh procedure
│   └── quickring/v1/
│       ├── quickring.proto        — vendored canonical schema (pinned copy of
│       │                            slash-builder/hearth's, per ADR-0002)
│       └── quickring.proto.sha256 — the pin, enforced by CI + cargo test
├── build.rs                 — protox + prost-build hook
├── src/
│   ├── lib.rs         — public API: Envelope, Body, RError, ErrorCode, Kind,
│   │                     encode, decode, MAX_ENVELOPE_BYTES, MessageError,
│   │                     WIRE_PROTOCOL
│   ├── generated.rs   — private: include!()s the prost-build output
│   ├── envelope.rs    — re-exports + hand-written Kind classifier — done
│   ├── codec.rs        — encode/decode/MAX_ENVELOPE_BYTES — done
│   ├── transport.rs    — RemoteTransport — placeholder, runtime slice
│   ├── router.rs       — route table, fanout — placeholder, runtime slice
│   ├── messenger.rs    — handler API (looper + handler) — placeholder
│   ├── lifecycle.rs    — death-notification + liveness — placeholder
│   └── error.rs        — MessageError
├── Cargo.toml
├── Jenkinsfile
└── Makefile
```

---

## Dependencies (Kit graph)

- **Depends on:** Spec Kit (dev-deps, conformance against the envelope
  spec).
- **Depended on by:** Fabric Kit (Quickring's Current is the
  remote-transport provider), every DeviceNix-resident service that
  speaks IPC, on-device Conductors (indirectly via Fabric Kit).

---

## CI/CD

Jenkins → Nexus cargo-hosted. `build.rs` runs `protox` + `prost-build` over
`proto/quickring/v1/quickring.proto` (pure-Rust proto compilation — the
`apt-get install protobuf-compiler` step in the Jenkinsfile predates this
and is no longer load-bearing now that no system `protoc` is required;
left in place as a devops-owned cleanup, not touched here).

---

## Open work (DEV-1 children)

- [x] **DEV-2** — vendored `proto/quickring/v1/quickring.proto` + generated
      bindings + `Kind` classifier + `encode`/`decode` codec (the
      "wire-types + codec" slice of the messaging-architect's interface
      spec). `Router`/`Messenger`/`Handler`/`RemoteTransport`/lifecycle —
      DEV-3 through DEV-8 below — remain the runtime slice, not yet built.
- [ ] **DEV-3** — local transport: `AF_UNIX SOCK_SEQPACKET` bus.
- [ ] **DEV-4** — local router: registry, route table, fanout.
- [ ] **DEV-5** — `RemoteTransport` provider interface + capability gate.
- [ ] **DEV-6** — messenger / looper / handler API.
- [ ] **DEV-7** — lifecycle: death-notification + liveness.
- [ ] **DEV-8** — v0 proof: two local processes exchange a typed message.

---

## References

- Workspace: `WORKSPACE.md` — "Kits and Products"
- Kit-model lock: `softsurve/sol/weekly/2026-05-kit-model-lock.md`
- Base wire contract: `docs/messagekit-protocol.md` (this repo)
- Canonical schema + fabric spec: `slash-builder/hearth`
  (`proto/quickring/v1/quickring.proto`, `docs/protocol.md`,
  `docs/encryption.md`) — moved there 2026-08-22 from `quickring/quickring.me`
- OS↔Quickring boundary narrative: formerly
  `devicenix/core/docs/os-messaging-architecture.md`. **That repo is gone**
  (DeviceNix retired into BenixOS / SlashBuilder 2026-08-22) and the document
  has not been re-homed — the pointer is dead, not relocated. The locked
  decisions it carried are summarized in this file and in
  `dlockamy/context/projects/quickring.md`.
- Jira epic: **DEV-1** (messagekit)
- Quickring side: **QR-13** (Current = messagekit remote-transport
  provider), **QR-14** (protocol re-base), **QR-15** (daemon
  registration).

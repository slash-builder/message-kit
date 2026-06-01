# Messaging Kit — Agent Context
# clusterzer0/message-kit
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

Strategic home is clusterzer0. The physical repo move from
`devicenix/core` to `clusterzer0/message-kit` is complete.

---

## Protocol shape

```
Envelope {
  tag: u64                     — correlation id for T/R pairs
  message: oneof {
    T*  — request (client → server)
    R*  — response (server → client)
    D*  — async delivery (server → client, no T pair)
    RError  — error response
  }
}
```

The wire format is **protobuf** (`prost`). The envelope is shared across
local IPC and Quickring's remote transport — the same bytes flow through
both. Quickring only swaps the *transport* (`AF_UNIX` socket ↔
WebSocket) at the box boundary.

---

## Scope

**In scope:**

- `proto/v1/envelope.proto` — the canonical envelope + base messages.
- Generated bindings for the envelope.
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
- `prost` v0.13 + `prost-build` (build.rs).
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
│   └── v1/
│       └── envelope.proto
├── build.rs              — prost-build hook
├── src/
│   ├── lib.rs            — public API
│   ├── envelope.rs       — generated re-exports + helpers
│   ├── codec.rs          — frame codec for AF_UNIX
│   ├── transport/
│   │   ├── mod.rs        — Transport trait
│   │   ├── unix.rs       — AF_UNIX SOCK_SEQPACKET listener
│   │   └── remote.rs     — RemoteTransport provider interface
│   ├── router.rs         — route table, fanout, correlation
│   ├── messenger.rs      — handler API (looper + handler)
│   ├── lifecycle.rs      — death-notification + liveness
│   └── error.rs          — RError model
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

Jenkins → Nexus cargo-hosted. `build.rs` runs `prost-build` over
`proto/v1/envelope.proto`.

---

## Open work (DEV-1 children)

- [ ] **DEV-2** — `proto/v1/envelope.proto` + base message protocol +
      bindings.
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
- DeviceNix↔Quickring boundary:
  `devicenix/core/docs/os-messaging-architecture.md`
- Jira epic: **DEV-1** (messagekit)
- Quickring side: **QR-13** (Current = messagekit remote-transport
  provider), **QR-14** (protocol re-base), **QR-15** (daemon
  registration).

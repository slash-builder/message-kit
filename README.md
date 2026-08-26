# Messaging Kit

> Local IPC framework with a pluggable remote-transport seam.
> `SOCK_SEQPACKET` router, T/R/D message grammar, protobuf envelope.

[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
![Status: pre-release](https://img.shields.io/badge/status-pre--release-orange.svg)

Messaging Kit (codename **messagekit**) is an opinionated Rust
framework for inter-process messaging on Linux. It defines a single
protobuf envelope shared between every service on the box, a
request / response / async-delivery grammar (T/R/D + RError), a router
with correlation, and a `RemoteTransport` trait that lets an external
process (a household-fabric daemon, a sidecar, anything) carry
messages off-box without forcing each service to learn about
networking.

The shape is influenced by BeOS's `BMessage` / `BMessenger` discipline
and Plan 9's 9P — one envelope, every participant, one router.

## Status

Pre-1.0. Envelope proto stub and module surface in place; concrete
transports, the router, the handler API, and the lifecycle subsystem
are stubs. The protocol shape is locked.

## Quick start

```toml
[dependencies]
message-kit = "0.1"
prost       = "0.13"
tokio       = { version = "1", features = ["full"] }
```

```rust
// (illustrative — concrete API lands as DEV-2 and friends close)

use message_kit::{Router, MessageError};

let router = Router::new();
// Register a handler under an address. Reply via the T → R correlation.
// router.register("/storage/blocks", BlockServer::new()).await?;
//
// On another process / box, a sender uses the same envelope:
// client.send(addr("/storage/blocks"), TGetBlock { hash }).await?;
```

## Protocol shape

```
Envelope {
  tag: u64                  — correlation id for T/R pairs
  message: oneof {
    T*       — request  (client → server)
    R*       — response (server → client; same `tag`)
    D*       — async delivery (server → client; no T pair)
    RError   — error response
  }
}
```

The wire format is **protobuf** (`prost`). The same envelope flows
through local IPC (`AF_UNIX SOCK_SEQPACKET`) and remote transport —
only the *transport* changes at the box boundary. Remote delivery is a
privileged participant on the bus, not a parallel path.

## Architecture

```
┌─────────────────────┐     ┌─────────────────────┐
│ service A (handler) │     │ service B (handler) │
└─────────┬───────────┘     └─────────┬───────────┘
          │                           │
       ┌──┴───────────────────────────┴──┐
       │           Router                │
       │   (correlation, fanout, caps)   │
       └──┬───────────────────────────┬──┘
          │                           │
   AF_UNIX SOCK_SEQPACKET         RemoteTransport
   (local processes)              (pluggable, off-box)
                                  └─ e.g. a fabric daemon
```

The `RemoteTransport` trait is the key seam: services don't know how
their messages get off-box; the router's capability gate decides
whether an off-box send is allowed.

## Scope

**In scope.** The Envelope proto + bindings. Local IPC over
`AF_UNIX SOCK_SEQPACKET`. Router with registration, route table,
fanout, T/R correlation. `RemoteTransport` provider interface and the
capability gate. Death-notification + liveness. A messenger / looper /
handler API for handler authors.

**Out of scope.** The remote *implementation* (that's a separate
daemon that satisfies `RemoteTransport`). The application-level
protocols built on top — every service that uses the framework brings
its own message types.

## Why this shape?

Three properties drive the design:

1. **One envelope** — every message on the bus has the same wrapper, so
   any participant can route, log, or replay without per-service decoders.
2. **Correlation by `tag`** — request / response semantics fall out of
   the protocol rather than each handler reimplementing them.
3. **A single seam for off-box** — services stay local-first; remote
   delivery is a participant on the bus with a privileged
   capability, not a separate networking stack baked into each
   service.

## Building from source

```bash
git clone https://github.com/slash-builder/message-kit.git
cd message-kit
make all          # build + lint + test
```

Requires Rust 1.74+, `protoc` on `PATH` (`apt-get install protobuf-compiler` on Debian/Ubuntu).

## Contributing

Contributions welcome under Apache-2.0. Sign your commits with
`git commit -s` (Developer Certificate of Origin).

The envelope and the T/R/D grammar are the load-bearing contracts —
proposals that change them should start with an issue.

## License

Apache-2.0 — see [LICENSE](LICENSE).

## About

Part of the **Lockamy Studios Kit ecosystem**, in the OSS-infrastructure
org at [slash-builder](https://github.com/slash-builder). The
[Quickring](https://github.com/quickring) fabric's "Current" daemon
is the canonical remote-transport implementation; on-device DeviceNix
services participate as local handlers on the bus.

Maintained by [Douglas Lockamy](https://lockamystudios.com).

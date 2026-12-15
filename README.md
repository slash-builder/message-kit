# message-kit

[![ci](https://github.com/slash-builder/message-kit/actions/workflows/ci.yml/badge.svg)](https://github.com/slash-builder/message-kit/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

Message Kit is a Rust library for inter-process messaging. It defines one protobuf message envelope, a
request / response / async-delivery grammar (`T*` / `R*` / `D*`, plus `RError`), a router that correlates replies to
requests, a local bus over `AF_UNIX` sockets, and a `RemoteTransport` trait that lets a separate component carry
messages off the machine without each service learning about networking.

It is published on crates.io as **`slashbuilder-message-kit`**. The library name is `message_kit`, so the code says
`use message_kit::...`.

**Status: pre-1.0, alpha.** The v0.1 public surface is frozen (see [CHANGELOG.md](CHANGELOG.md), "Frozen"), and it has a
conformance suite of golden wire vectors. Expect breaking changes between 0.x minor versions, each called out in the
changelog.

## What it is, and what it is not

**In scope.** The envelope and its T/R/D grammar; encode and decode with a size limit; a router with handler
registration, tag correlation and a capability gate for off-machine delivery; death notification; a local bus over
`AF_UNIX` sockets; the `RemoteTransport` trait (the seam only).

**Out of scope.** Any remote transport implementation (the crate ships the seam, not a network stack); the
application messages built on top of the envelope (each service brings its own); topic grammar, catch-up, presence and
pairing semantics (these belong to the fabric protocol, [`slash-builder/hearth`](https://github.com/slash-builder/hearth)).

The wire schema is **not owned by this crate**. It vendors a pinned copy of the `quickring.v1` schema from
`slash-builder/hearth` (see [proto/VENDORED.md](proto/VENDORED.md)). The protocol package name is still `quickring.v1`
and the wire token (`message_kit::WIRE_PROTOCOL`) is `"quickring.v1"`; renaming either later is a coordinated, breaking
wire change.

## Quick start

```toml
[dependencies]
slashbuilder-message-kit = "0.2"
```

The wire layer (envelope, codec, `messages`) is always available:

```rust
use message_kit::messages::TPing;
use message_kit::{decode, encode, Body, Envelope, Kind, MAX_ENVELOPE_BYTES};

fn main() -> Result<(), message_kit::MessageError> {
    // A request carries a non-zero tag; the reply carries the same tag.
    let request = Envelope {
        tag: 7,
        body: Some(Body::TPing(TPing { client_time_ms: 1 })),
    };
    let bytes = encode(&request)?;
    let back = decode(&bytes, MAX_ENVELOPE_BYTES)?;
    assert_eq!(back.tag, 7);
    assert!(matches!(back.body, Some(Body::TPing(_))));
    let _ = Kind::Request;
    Ok(())
}
```

The local bus (`Router`, `Messenger`, `Handler`) is behind the default-on `runtime` feature. For a client that only
speaks the wire, turn it off and the dependency tree is `prost`, `bytes` and `thiserror` only:

```toml
slashbuilder-message-kit = { version = "0.2", default-features = false }
```

A worked round trip over a real local-bus connection is in [`tests/public_api_smoke.rs`](tests/public_api_smoke.rs).
The base wire contract is in [`docs/messagekit-protocol.md`](docs/messagekit-protocol.md).

## Platforms and Rust version

- **Linux and Android:** the local bus uses `AF_UNIX SOCK_SEQPACKET`.
- **Other Unix systems (macOS):** the local bus uses a length-prefixed `AF_UNIX SOCK_STREAM` backend; the test suite
  runs there.
- **Windows:** the wire layer builds; `Router::register` and `Router::dial_local` return an `Unsupported` error.
- **Minimum supported Rust version: 1.81**, tested in CI with a dependency set resolved for that version. The newest
  releases of some dependencies need a newer compiler (for example `tokio` 1.54 needs 1.85), so a project that wants
  the oldest compiler should resolve its own lockfile with `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`.
- Features: `runtime` (default, the local bus) and `force-stream` (use the `SOCK_STREAM` framing even on Linux).

No `protoc` is needed: the schema is compiled in pure Rust by `build.rs`.

## Building from source

```sh
git clone https://github.com/slash-builder/message-kit.git
cd message-kit
cargo test
```

## Contributing

Contributions are welcome under Apache-2.0, signed off with `git commit -s` (Developer Certificate of Origin). Read
[CONTRIBUTING.md](CONTRIBUTING.md) first. The envelope and the T/R/D grammar are the load-bearing contracts; open an
issue before proposing a change to either. Report a vulnerability privately: [SECURITY.md](SECURITY.md).

## License

Apache-2.0. See [LICENSE](LICENSE).

## About

Part of the SlashBuilder Kit ecosystem, at [slash-builder](https://github.com/slash-builder). The
[Quickring](https://github.com/quickring) fabric's daemon is the intended remote-transport implementation.

# Changelog

All notable changes to **message-kit** will be documented in this file.

The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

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

[Unreleased]: https://github.com/clusterzer0/message-kit/commits/main

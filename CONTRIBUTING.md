# Contributing to Messaging Kit

Thanks for your interest. Contributions are welcome — bug reports,
feature requests, documentation improvements, and code patches.

## Quick reference

| Item                 | Value                                                |
|----------------------|------------------------------------------------------|
| License              | Apache-2.0                                           |
| Sign-off             | `git commit -s` (Developer Certificate of Origin)    |
| Required approver    | A code owner — see [`.github/CODEOWNERS`](.github/CODEOWNERS) |
| Primary CI           | Jenkins (`jenkins.softsurve.com`) — the `Jenkinsfile` runs here |
| Conduct              | [Contributor Covenant 2.1](CODE_OF_CONDUCT.md) — reports to `conduct@lockamystudios.com` |

## Before you start

Open an issue first for substantial design changes — new public API
surfaces, breaking changes, new dependencies. Small changes (typos,
doc fixes, small bug fixes) can go straight to a PR.

### Kit-specific invariants

Three things are load-bearing and warrant an issue-first discussion:

- **The Envelope shape** (`proto/v1/envelope.proto`). Every message in
  the system rides this wrapper. Changes that break the envelope ripple
  through every consumer of the bus.
- **The T/R/D + RError grammar.** `tag`-keyed correlation is the
  request / response semantic; preserving it is mandatory for the
  router to work.
- **The `RemoteTransport` seam.** Remote delivery is a *participant on
  the bus* with a capability gate, never a parallel networking path.

## Local development

```bash
make all           # build + lint + test
make build         # cargo build
make test          # cargo test
make lint          # cargo fmt --check + cargo clippy -D warnings
make fmt           # cargo fmt --all
```

Requires:

- **Rust 1.74+** (stable channel).
- **`protoc`** on `PATH` — used by `prost-build` via `build.rs`. Install
  with `apt-get install protobuf-compiler` on Debian/Ubuntu, `brew
  install protobuf` on macOS.

Linux is the runtime target (the local transport is `AF_UNIX
SOCK_SEQPACKET`). The crate compiles on macOS / Windows for type-
checking and IDE support.

## Code style

- `cargo fmt --all` — must produce no diff before PR.
- `cargo clippy --all-targets --all-features -- -D warnings` — must
  pass with zero warnings.

## Pull request process

1. Fork the repo and create a feature branch from `main`.
2. Make changes; sign each commit with `git commit -s`.
3. Run `make all` locally and confirm it passes.
4. Push your branch and open a PR against `main`.
5. Address review feedback. The code owner
   (see [`.github/CODEOWNERS`](.github/CODEOWNERS)) must approve before
   merge.
6. The maintainer merges.

## Developer Certificate of Origin

Signing your commits with `-s` attests to the
[Developer Certificate of Origin](https://developercertificate.org/).

## License

By submitting a contribution, you agree it will be licensed under the
[Apache License 2.0](LICENSE).

## Code of Conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md).
Report problems to **conduct@lockamystudios.com**.

## About

Messaging Kit is part of the **Lockamy Studios Kit ecosystem**. The
canonical remote-transport implementation lives in the
[Quickring](https://github.com/quickring) org as the "Current" daemon.
See [`AGENT.md`](AGENT.md) for design notes.

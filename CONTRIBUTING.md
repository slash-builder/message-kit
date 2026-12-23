# Contributing to Message Kit

Thanks for your interest. Contributions are welcome: bug reports, feature requests, documentation improvements and code patches.

## Quick reference

| Item | Value |
|---|---|
| Licence | Apache-2.0 |
| Sign-off | `git commit -s` (Developer Certificate of Origin) |
| Required approver | A code owner: see [`.github/CODEOWNERS`](.github/CODEOWNERS) |
| CI | GitHub Actions, on every pull request |
| Conduct | [Contributor Covenant 2.1](CODE_OF_CONDUCT.md); reports to `conduct@slashbuilder.com` |
| Security | [SECURITY.md](SECURITY.md); never a public issue |

## Before you start

Open an issue first for substantial design changes: new public API surfaces, breaking changes, new dependencies. Small changes (typos, doc fixes, small bug fixes) can go straight to a pull request.

### Kit-specific invariants

Three things are load-bearing and warrant an issue-first discussion:

- **The envelope and its wire schema.** Every message rides this wrapper. The schema is **not owned by this repository**: `proto/quickring/v1/quickring.proto` is a pinned copy from [`slash-builder/hearth`](https://github.com/slash-builder/hearth) and is never edited here. A change to it belongs upstream and comes back as a re-vendor (see [proto/VENDORED.md](proto/VENDORED.md)).
- **The T/R/D + `RError` grammar.** `tag`-keyed correlation is the request / response semantic; the router depends on it.
- **The `RemoteTransport` seam.** Remote delivery is a participant on the bus behind a capability gate, never a parallel networking path.

The golden vectors in `tests/golden/` are byte-exact. A change that moves any golden byte is a wire change: do not re-bless them to make a test pass.

## Local development

```sh
cargo build
cargo test
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
sh scripts/check-vendored-proto.sh   # the vendored schema matches its pin
sh scripts/check-wire-only.sh        # the wire-only build pulls in no runtime dependency
sh tools/regen-proto.sh && git diff --exit-code src/gen   # the committed generated code is current
```

Requires Rust 1.81 or newer. No `protoc` and no other system dependency: the Rust types for the schema are committed in `src/gen/`, and `tools/regen-proto.sh` regenerates them with a pinned, pure-Rust generator. The local bus is exercised by the tests on Linux, Android and other Unix systems (macOS); on Windows only the wire layer is built.

## Code style

- `cargo fmt --all` must produce no diff.
- `cargo clippy --all-targets --all-features -- -D warnings` must pass with zero warnings.
- Public items are documented, and `cargo doc` runs with warnings denied.

## Continuous integration

Every pull request runs formatting, clippy, docs, tests on Linux (x86-64 and arm64), macOS and Windows, the minimum-supported-Rust check, the repository scripts above (including that regenerating `src/gen/` produces no diff), `cargo-deny` (advisories, licences, sources), `cargo-semver-checks`, a hygiene check, and a DCO check.

## Pull request process

1. Fork the repository and create a branch from `main`.
2. Make your changes and sign off each commit with `git commit -s`.
3. Run the commands above and confirm they pass.
4. Open a pull request against `main` and address review feedback. A code owner must approve before merge.
5. The maintainer merges (squash by default).

## Sign your commits (DCO)

This project uses the [Developer Certificate of Origin 1.1](https://developercertificate.org/).
By adding a `Signed-off-by` line you certify that you wrote the change or have the right to submit it
under the project's licence (Apache-2.0).

```sh
git commit -s -m "your message"      # adds: Signed-off-by: Your Name <you@example.com>
git rebase --signoff main            # add the line to commits you already made
```

Use your real name and a working email address. A check on every pull request fails if any
non-merge commit is missing the line.

Under section 5 of the Apache License 2.0, a contribution you submit is licensed under the same
terms as the project unless you state otherwise. There is no separate contributor agreement.

## Code of Conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md). Be kind, assume good intent, and report problems to **conduct@slashbuilder.com**.

## About

Message Kit is part of the **SlashBuilder Kit ecosystem**. See the [README](README.md) for the project overview.

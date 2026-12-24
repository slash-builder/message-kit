# Vendored protocol schema

`proto/quickring/v1/quickring.proto` here is a **pinned, byte-identical
vendored copy** of the canonical Hearth / Quickring wire schema. It is
**not** edited in this repo.

Per ADR-0002 (Quickring as a self-contained open standard),
the protocol is a self-contained open standard: no implementation owns the
schema, every implementation vendors a pinned copy and generates its own
bindings. message-kit implements the **base layer** (Envelope, tag
correlation, the T/R/D grammar, `RError`, addressing, the local transport,
the remote-transport seam) — see `docs/messagekit-protocol.md`. The
**fabric layer** (sessions, pub/sub, pairing, presence, catch-up, roster) is
Hearth's, implemented by `fabric-kit` and the hub. Both generate from this
one file; nothing here reduces, renumbers, or extends the oneof.

> **Vendor only from a merged commit SHA on canonical `main` — never a branch
> name.** This file previously pinned `feat/qr-210-tpublish-no-retain`, an
> unmerged branch cut from a base that predated hearth PR #3. That branch
> never landed, and cutting from a stale base silently took field 5 for
> `optional bool no_retain` while canonical had already assigned it
> `RetentionClass retention_class`. Both sides decoded without error and
> **inverted** for values 2 and 3 — see the 2026-09-20 entry below. A branch ref can be rebased,
> force-pushed, or abandoned; all three are silent. A SHA cannot.

## Provenance — current pin

| | |
|---|---|
| **Canonical repo** | `slash-builder/hearth` (public) |
| **Canonical path** | `proto/quickring/v1/quickring.proto` |
| **Canonical commit** | `0f01c4d7c10c38732f3f8703611d2e3bf4c539db` (merged `main`, hearth PR #9) |
| **File SHA-256** | `e9dd29e9cdc91af98c94fd19f7d3c4f1770f6b1ecf212f7929821c75d1d1d647` |
| **Vendored** | 2026-12-24 (re-vendor) |
| **Companion prose spec** | `slash-builder/hearth` `docs/protocol.md` (fabric semantics), `docs/messagekit-protocol.md` in this repo (base semantics) |

The hash is recorded machine-readably in
`proto/quickring/v1/quickring.proto.sha256` and enforced two ways — see
"Drift gate" below.

> **The canonical home moved on 2026-08-22.** It was
> `quickring/quickring.me` `proto/quickring/v1/quickring.proto`; it is now
> `slash-builder/hearth`, extracted in `quickring.me@53bf891` ("Move
> Hearth's spec to slash-builder/hearth") because a protocol meant to be
> independently implementable should not live inside the consumer
> marketing site's repo. `quickring.me`'s `main` no longer contains a
> `proto/` directory at all. Any doc, agent charter, or script still
> pointing at `quickring.me` for the schema is stale — including
> ADR-0002's own text and `fabric-kit`'s `proto/VENDORED.md`.

**Package name.** Still `quickring.v1`, deliberately not renamed to a
Hearth name. Per the interface spec §5 the package name and the
generated Rust module path are source-only (not on the wire), but the
rename is a **coordinated wire break** sequenced by the maintainer
alongside the `WIRE_PROTOCOL` string and the WebSocket subprotocol id — not
something this repo does unilaterally, and explicitly **not** folded into
the kit-extraction push (see the 2026-08-28 extraction-plan ruling).

## What this pin picked up (re-vendor from `0f01c4d7`)

The previous pin was `037a81b852e4b1cd90f5c2b295847f66ae8e92f9`, file sha256
`3823559f39fbe8ea913b47ded15ed077c1deb58ea7c00c43e830d082c3ace5b8`. Four additions, nothing removed, renumbered,
retyped or renamed; everything else in the file's diff is comment text:

| Item | Number | Kind |
|---|---|---|
| `RVersion.hello_pop_format` | field 5 | `uint32` |
| `TCatchUp.after_message_id` | field 4 | `optional string` |
| `RCatchUp.cursor_applied` | field 4 | `bool` |
| `ErrorCode.CATCHUP_CURSOR_INVALID` | 31 | enum value |

All four are additive on the wire (a 0.2.1 peer skips the fields as unknown; code 31 is an unrecognised number in
`RError.code`). In Rust they are source-breaking for struct literals and exhaustive `ErrorCode` matches, so the crate
version is 0.3.0. Schema-only for message-kit: the base layer implements none of the behaviour the new fields describe.

## What the prior pin picked up (2026-09-20 re-vendor from `037a81b`)

**`TPublish.retention_class` (field 5) is `RetentionClass`** (`UNKNOWN`=0,
`EPHEMERAL`=1, `LAST_VALUE`=2, `HISTORY`=3; `UNKNOWN` resolves to `HISTORY`),
with `TPublish.retention_key` for last-value slots. Alongside it: the
`DDeliver.retained` flag (a retained last-value delivery at subscribe) and the
typed `ErrorDetails` arm for error payloads. Canonical assigned field 5 to
`retention_class`; an earlier vendored copy briefly carried an unmerged
`optional bool no_retain` there instead (re-vendor), which decoded
without error but inverted for values 2 and 3. **There is no `no_retain`
field in canonical.** Schema-only for message-kit: the base layer holds no
catch-up/retention behavior, and no golden byte moved.

## What the prior pin picked up (2026-08-28 re-vendor)

The previous pin (`007babb2…`, vendored 2026-08-25 from `fabric-kit`'s own
copy) was two canonical commits behind. The re-vendor brings in:

1. **`RVersion.server_version` (field 4) — the ratified text.** The field
   number and shape were already present; what was missing was the
   the maintainer's ratification, which is carried in the comment and
   is normative: `server_version` is **diagnostic only**. It MUST NOT drive
   protocol behavior; only `version` (field 1) governs negotiation. It is
   unauthenticated — not covered by any signed data — so no trust decision
   may be taken from it. Empty renders as "unknown", never as malformed.
   Opaque display string, RECOMMENDED `"<semver>+<shortsha>"`, SHOULD stay
   ≤ 64 bytes. (Canonical `quickring.me@c043871`, PR #13.)
2. **`TSubscribe.since_ms` (field 2) is now `reserved`.** A
   subscription is **always forward-only**; catch-up across a gap is
   `TCatchUp`'s job and `TCatchUp`'s alone — one catch-up path, not two.
   The field number and name are reserved so protoc enforces it. No
   message-kit code referenced `since_ms`; `TCatchUp.since_ms` (a different
   message) is untouched and remains the catch-up cursor.

Neither change alters any byte a conforming implementation emits today
(`since_ms` was optional and unset in every producer), which is why this
re-vendor is not a wire break. The golden-vector suite proves it.

## Known divergence between vendored copies (2026-08-28)

`quickring/fabric-kit` still pins `007babb2…` — the pre-`server_version`
copy. message-kit and fabric-kit are therefore **no longer byte-identical
to each other**, and that is *correct*: message-kit is now the one that
matches canonical. fabric-kit's copy disappears entirely when it re-bases
onto published message-kit (the planned fabric-kit extraction), so the
resolution is "fabric-kit stops vendoring", not "message-kit reverts".
`fabric-kit`'s one use of the retired field is `src/client.rs`'s
`since_ms: None` on `TSubscribe`, which is a one-line deletion at re-base
time.

## Drift gate

Two mechanisms, deliberately:

- **`scripts/check-vendored-proto.sh`** — offline sha256 pin check. Wired
  into CI *before* cargo runs, so a
  hand-edited vendored schema fails CI immediately with an explanation
  rather than silently changing generated types.
- **`tests/vendored_proto_pin.rs`** — the same check from `cargo test`, so
  `cargo test` catches it locally without depending on CI, and so the pin
  travels with the test suite.

`scripts/check-vendored-proto.sh --remote` additionally fetches canonical
`main` and reports whether the pin is behind, printing the diff. Being
behind is **not** a failure — a pinned vendor is the point.

## Generated code

The Rust types for this schema are **committed** at `src/gen/quickring.v1.rs`;
building the crate generates nothing. `tools/regen-proto.sh` is the only thing
that writes that file. It refuses a schema that does not match its pin, runs
`tools/regen-proto` (`prost-build` and `protox`, pinned exactly in
`tools/regen-proto/Cargo.toml` and locked in its `Cargo.lock`), and records the
schema's sha256 and the generator versions in the file's header.
`tests/generated_code_pin.rs` checks that header against the pin, and CI
regenerates the file and fails on any difference.

## Refreshing the copy

```sh
# from the message-kit repo root
scripts/check-vendored-proto.sh --remote        # see what changed upstream
curl -fsSL https://raw.githubusercontent.com/slash-builder/hearth/<merged-commit-sha>/proto/quickring/v1/quickring.proto \
  -o proto/quickring/v1/quickring.proto
sha256sum proto/quickring/v1/quickring.proto \
  | sed 's# .*# proto/quickring/v1/quickring.proto#' \
  > proto/quickring/v1/quickring.proto.sha256
tools/regen-proto.sh                            # rewrite src/gen/quickring.v1.rs (protox + prost-build, pinned)
cargo test                                      # golden vectors MUST still pass
```

Then update this file's provenance table, add a CHANGELOG entry, and — if
any golden byte moved — stop: **that is a wire change**, and it needs the
the maintainer's ruling and a coordinated bump, not a re-vendor
commit.

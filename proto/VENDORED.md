# Vendored protocol schema

`proto/quickring/v1/quickring.proto` here is a **pinned, byte-identical
vendored copy** of the canonical Quickring wire standard. It is **not**
edited in this repo — see `docs/message-kit-interface-spec` (the
messaging-architect's lockable interface spec) and
`quickring/fabric-kit/docs/adr/0002-quickring-as-self-contained-open-standard.md`
(ADR-0002): Quickring is a self-contained open standard; every
implementation vendors a pinned copy and generates its own bindings rather
than depending on another implementation's crate.

- **Immediate source (this vendor):** `quickring/fabric-kit`
  `proto/quickring/v1/quickring.proto`
- **Source repo commit:** `fa83cad6ad1ecc6b62423abdfdfd074e70e4d494`
  (last commit touching that file in `fabric-kit`, as of this vendor)
- **`fabric-kit` HEAD at vendor time:** `2d11804e1b461ab44929306b14d21f4462d7c202`
- **File SHA-256:** `007babb2c2683bed7a276616e3d8057e27d38a2e7070dfdd9a4a5ea3808826de`
- **Vendored:** 2026-08-25
- **Package:** `quickring.v1` — deliberately **not** renamed to
  `messagekit.v1`. Per the interface spec §5 (QR-33), the package name
  and Rust module path are source-only (not on the wire) but the rename is
  a coordinated wire break sequenced by the messaging-architect alongside
  the `WIRE_PROTOCOL` string and WS subprotocol id — not something this
  repo does unilaterally.

## Refreshing the copy

Pull from a tagged/pinned `fabric-kit` ref (this vendor came from
`fabric-kit`'s own vendored copy, itself pulled from `quickring/quickring.me`
per `fabric-kit/proto/VENDORED.md` — see that file for the ultimate upstream
provenance and its own deviation notes):

```sh
# from the message-kit repo root
cp ../fabric-kit/proto/quickring/v1/quickring.proto \
   proto/quickring/v1/quickring.proto
diff ../fabric-kit/proto/quickring/v1/quickring.proto \
   proto/quickring/v1/quickring.proto   # must be empty — byte-identical
cargo build   # regenerates Rust bindings via build.rs (protox + prost-build)
```

If the copy diverges from `fabric-kit`'s, that is a bug — reconcile to
the canonical schema, never fork it here. message-kit implements the base
layer (Envelope, tag correlation, T/R/D grammar, RError, addressing) of this
one shared schema; the fabric layer (sessions, pub/sub, pairing, presence,
catch-up) is `fabric-kit`'s / the Quickring hub's to interpret. Both sides
generate from the same file — nothing here reduces or renumbers the oneof.

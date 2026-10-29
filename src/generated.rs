//! Generated `quickring.v1` protobuf types.
//!
//! Generated at build time by `build.rs` (`protox` + `prost-build`) from the
//! **vendored canonical schema** `proto/quickring/v1/quickring.proto` — a
//! byte-identical pinned copy of the schema `quickring/fabric-kit` ships
//! (see `proto/VENDORED.md`). Do not edit the generated code, and do not
//! edit the vendored `.proto` here.
//!
//! This module is deliberately **private to the crate**. The public surface
//! is the hand-curated re-export list in `src/envelope.rs` / `src/lib.rs`
//! (interface spec §4) — callers reach `Envelope`, `Body`, `RError`,
//! `ErrorCode` through those, never through `generated::` directly.

pub(crate) mod v1 {
    // Generated code; keep lints off the include.
    //
    // `dead_code` included deliberately: this is a faithful copy of the
    // canonical schema, so it necessarily carries types no consumer of THIS
    // crate happens to construct yet (`ErrorDetails`, `RetentionKeyLimit\
    // Details`, `Detail` — the RError detail types, ratified canonically but
    // not yet produced here). Trimming the generated module to only what is
    // currently used would mean the vendored copy is no longer byte-faithful
    // to canonical, which is the whole property `proto/VENDORED.md` and the
    // sha256 pin exist to guarantee. Silencing the lint is the right trade;
    // diverging from canonical to satisfy it is not.
    //
    // `rustdoc::invalid_html_tags` too: the schema's comments (e.g.
    // `"<semver>+<shortsha>"`) are copied into rustdoc by prost and cannot be
    // edited here, so they would otherwise warn on every `cargo doc`.
    #![allow(
        clippy::all,
        clippy::pedantic,
        missing_docs,
        dead_code,
        rustdoc::invalid_html_tags
    )]
    include!(concat!(env!("OUT_DIR"), "/quickring.v1.rs"));
}

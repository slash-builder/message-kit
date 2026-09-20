//! The vendored-schema drift gate, enforced from `cargo test`.
//!
//! message-kit does not own the wire schema (ADR-0002) — it vendors a
//! **pinned** copy of the canonical `quickring.v1` schema from
//! `slash-builder/hearth` and generates its bindings from it. Editing the
//! vendored copy in this repo is always a bug: the change belongs upstream
//! and comes back as a re-vendor.
//!
//! `scripts/check-vendored-proto.sh` runs this same check in CI before
//! cargo does. It is duplicated here on purpose, for two reasons:
//!
//! 1. `make test` / `cargo test` catches the drift locally, without
//!    depending on anyone remembering to run the script.
//! 2. The pin then travels with the test suite rather than only with the
//!    pipeline definition, so a fork or a different CI system still gets
//!    the gate.
//!
//! To re-vendor deliberately, see `proto/VENDORED.md`.

use sha2::{Digest, Sha256};

/// SHA-256 of the canonical `quickring.v1` schema this crate is pinned to.
///
/// Canonical source: `slash-builder/hearth`
/// `proto/quickring/v1/quickring.proto` @ `feat/qr-210-tpublish-no-retain`
/// (the QR-210 `TPublish.no_retain` add; re-pin to the merged commit once
/// that PR lands).
///
/// Must equal the hash recorded in
/// `proto/quickring/v1/quickring.proto.sha256`; the test below asserts
/// that too, so the two can never disagree.
const PINNED_SHA256: &str = "3823559f39fbe8ea913b47ded15ed077c1deb58ea7c00c43e830d082c3ace5b8";

fn repo_path(rel: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn the_vendored_schema_matches_its_pin() {
    let path = repo_path("proto/quickring/v1/quickring.proto");
    let bytes = std::fs::read(&path).expect("the vendored schema must exist");
    let actual = sha256_hex(&bytes);

    assert_eq!(
        actual, PINNED_SHA256,
        "\n\nThe vendored schema does not match its pin.\n\
         \n  file:     proto/quickring/v1/quickring.proto\
         \n  expected: {PINNED_SHA256}\
         \n  actual:   {actual}\n\
         \nmessage-kit is a CONFORMING IMPLEMENTATION of the canonical\n\
         quickring.v1 schema, not its owner (ADR-0002). Do not fix this by\n\
         editing the pin to match a locally-modified .proto: land the change\n\
         in slash-builder/hearth first, then re-vendor per proto/VENDORED.md.\n\
         A re-vendor that moves any golden byte (tests/golden_vectors.rs) is a\n\
         WIRE CHANGE and needs the messaging-architect's ruling.\n"
    );
}

#[test]
fn the_recorded_sha256_file_agrees_with_the_pin_in_this_test() {
    let recorded = std::fs::read_to_string(repo_path("proto/quickring/v1/quickring.proto.sha256"))
        .expect("proto/quickring/v1/quickring.proto.sha256 must exist");
    let hash = recorded
        .split_whitespace()
        .next()
        .expect("the .sha256 file must contain a hash");

    assert_eq!(
        hash, PINNED_SHA256,
        "the checked-in .sha256 file and this test's pin must not disagree — \
         they are two records of one fact"
    );
}

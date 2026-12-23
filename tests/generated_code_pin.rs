//! The committed generated code records which schema it came from; this test keeps that record honest.
//!
//! `src/gen/quickring.v1.rs` is written only by `tools/regen-proto.sh`, which puts the schema's sha256 in the file's
//! header. If the vendored schema is re-vendored (its pin changes) without regenerating, or the generated file is
//! edited by hand, the header and the pin disagree and `cargo test` says so, without needing the generator or CI.
//! CI additionally regenerates the file and fails on any byte of difference, which this test cannot see.

use sha2::{Digest, Sha256};

fn repo_path(rel: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"))
}

/// The value of the `// sha256:` line in the generated file's header.
fn header_sha256(generated: &str) -> &str {
    generated
        .lines()
        .take_while(|l| l.starts_with("//") || l.is_empty())
        .find_map(|l| l.strip_prefix("// sha256:"))
        .map(str::trim)
        .expect("src/gen/quickring.v1.rs has no `// sha256:` header line; regenerate with tools/regen-proto.sh")
}

#[test]
fn generated_code_header_names_the_pinned_schema() {
    let generated = read("src/gen/quickring.v1.rs");
    let pin = read("proto/quickring/v1/quickring.proto.sha256");
    let pinned = pin.split_whitespace().next().expect("empty pin file");

    assert_eq!(
        header_sha256(&generated),
        pinned,
        "src/gen/quickring.v1.rs was generated from a different schema than the pinned one; \
         run tools/regen-proto.sh"
    );
}

#[test]
fn generated_code_header_matches_the_vendored_schema_bytes() {
    // The pin file and the schema are already checked against each other by `vendored_proto_pin`; checking the
    // header against the schema's actual bytes closes the triangle.
    let generated = read("src/gen/quickring.v1.rs");
    let schema = std::fs::read(repo_path("proto/quickring/v1/quickring.proto")).expect("schema");
    let mut hasher = Sha256::new();
    hasher.update(&schema);
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    assert_eq!(header_sha256(&generated), actual);
}

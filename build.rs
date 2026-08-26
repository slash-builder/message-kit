//! Build-time protobuf code generation for message-kit.
//!
//! Generates Rust types for the vendored `quickring.v1` schema
//! (`proto/quickring/v1/quickring.proto`) using `prost-build`. Compilation of
//! the `.proto` is done in pure Rust via `protox`, so no system `protoc` is
//! required. This mirrors `quickring/fabric-kit`'s `build.rs` exactly (the
//! canonical source for this generation pattern) so both implementations of
//! the one shipping wire contract generate their bindings the same way.
//!
//! Output lands in `OUT_DIR` and is pulled in by `src/generated.rs`.

use std::io::Result;

fn main() -> Result<()> {
    // Vendored canonical schema (see proto/VENDORED.md). The Envelope and
    // every base + fabric message live in this one self-describing file.
    let protos = ["proto/quickring/v1/quickring.proto"];
    let includes = ["proto"];

    for proto in &protos {
        println!("cargo:rerun-if-changed={proto}");
    }

    // Pure-Rust .proto compilation → FileDescriptorSet.
    let file_descriptors =
        protox::compile(protos, includes).expect("failed to compile quickring proto");

    // prost-build turns the descriptor set into Rust types.
    prost_build::Config::new()
        .compile_fds(file_descriptors)
        .expect("failed to generate prost types");

    Ok(())
}

//! `build.rs` — compile `proto/v1/envelope.proto` with `prost-build`.
//!
//! Currently a no-op: the proto file lands under DEV-2. When it does,
//! uncomment the prost-build call below.

fn main() {
    // prost_build::compile_protos(&["proto/v1/envelope.proto"], &["proto/"])
    //     .expect("prost-build failed");
    println!("cargo:rerun-if-changed=proto/v1/envelope.proto");
}

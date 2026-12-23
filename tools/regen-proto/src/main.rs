//! Generate the Rust types for the vendored `quickring.v1` schema.
//!
//! This is the generation step that `build.rs` used to run on every consumer's machine, moved into a tool that runs
//! in this repository only. The pipeline is identical: `protox` compiles the `.proto` to a descriptor set in pure
//! Rust (no system `protoc`), and `prost-build` turns the descriptor set into Rust types.
//!
//! Usage: `regen-proto <include-dir> <proto-file> <out-dir>`
//!
//! * `<include-dir>`: the import root, e.g. `proto`
//! * `<proto-file>`: the schema, relative to the import root, e.g. `quickring/v1/quickring.proto`
//! * `<out-dir>`: an existing directory; `quickring.v1.rs` is written into it
//!
//! `tools/regen-proto.sh` is the supported entry point: it checks the schema against its pin, runs this tool, and
//! adds the provenance header.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [include, proto, out_dir] = args.as_slice() else {
        eprintln!("usage: regen-proto <include-dir> <proto-file> <out-dir>");
        return ExitCode::from(2);
    };

    match run(include, proto, out_dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("regen-proto: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(include: &str, proto: &str, out_dir: &str) -> Result<(), String> {
    // Pure-Rust .proto compilation -> FileDescriptorSet.
    let file_descriptors = protox::compile([proto], [include])
        .map_err(|e| format!("failed to compile {proto}: {e}"))?;

    // prost-build turns the descriptor set into Rust types, written to `out_dir`.
    prost_build::Config::new()
        .out_dir(PathBuf::from(out_dir))
        .compile_fds(file_descriptors)
        .map_err(|e| format!("failed to generate prost types: {e}"))
}

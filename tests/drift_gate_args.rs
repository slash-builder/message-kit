//! The drift gate's own argument handling.
//!
//! Exists because of a real bug in this script, found in review: `--remote`
//! was read positionally (`"$1"`) while `--strict` was found by scanning
//! every argument. Transposing them — `--strict --remote` — printed
//! `OK: vendored schema matches its pin` and exited 0 **without ever
//! fetching the canonical file**. At that moment the pin was 15 days and
//! two substantive schema changes behind.
//!
//! A gate whose stated premise is "silence is the failure mode this mode
//! exists for" must not have a silent-pass path in its own argument
//! parsing. Every existing test passed `--remote` first, so none of them
//! could see it. These do not touch the network — they only assert that the
//! flags are parsed positionally-independently and that a malformed
//! invocation fails loudly rather than quietly succeeding.
//!
//! # Unix-only, deliberately
//!
//! The subject under test is a POSIX shell script, and this crate's Jenkins
//! matrix also builds on Windows (`amalthea`) and macOS (`saturn`). Windows
//! has no `sh` on PATH, so `Command::new("sh")` there fails with
//! `NotFound: program not found` -- which is what it did, turning the whole
//! PR red for a reason that had nothing to do with the gate's behaviour.
//!
//! Compiling these out off-unix is the honest scope, not a dodge: the gate
//! is a shell script invoked by a `runs-on: ubuntu-latest` workflow, so
//! Windows coverage of it would assert nothing real. The skip is visible --
//! the binary reports `0 tests` there rather than silently passing.

#![cfg(unix)]

use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new("sh")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/check-vendored-proto.sh"
        ))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run the drift gate")
}

/// `--strict` without `--remote` asserts nothing, so it must be an error
/// rather than a quiet success. A scheduled job that loses its `--remote`
/// flag has to go red — a green run there means "the pin is current", and
/// that would be a claim nothing checked.
#[test]
fn strict_without_remote_is_a_usage_error_not_a_no_op() {
    let out = run(&["--strict"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--strict requires --remote"),
        "the error must say what is wrong, got: {stderr}"
    );
}

/// An unrecognized flag is rejected rather than ignored. Ignoring it is how
/// a typo'd `--strick` in a CI file becomes a job that passes forever while
/// asserting nothing.
#[test]
fn an_unknown_argument_is_rejected() {
    let out = run(&["--remote", "--strickt"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown argument"));
}

/// The offline pin check takes no arguments and must stay exactly as it
/// was — it is what CI runs on every build, and this whole change must not
/// have altered it.
#[test]
fn the_offline_check_still_passes_with_no_arguments() {
    let out = run(&[]);
    assert!(
        out.status.success(),
        "the offline pin check must be unaffected; stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("OK: vendored schema matches its pin"));
}

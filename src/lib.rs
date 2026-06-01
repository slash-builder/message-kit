//! # Messaging Kit
//!
//! messagekit: local IPC base, `AF_UNIX SOCK_SEQPACKET` router, T/R/D +
//! RError grammar, and the canonical message envelope for the Lockamy
//! Studios ecosystem.
//!
//! Quickring's Current daemon plugs in as the remote-transport provider —
//! see Fabric Kit (`quickring/fabric-kit`).
//!
//! See `AGENT.md` and `softsurve/sol/weekly/2026-05-kit-model-lock.md`.

pub mod codec;
pub mod envelope;
pub mod error;
pub mod lifecycle;
pub mod messenger;
pub mod router;
pub mod transport;

pub use error::MessageError;
pub use router::Router;

/// Crate version, sourced from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}

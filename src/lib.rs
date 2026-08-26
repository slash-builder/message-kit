//! # Messaging Kit
//!
//! messagekit: local IPC base, `AF_UNIX SOCK_SEQPACKET` router, T/R/D +
//! RError grammar, and the canonical message envelope for the Lockamy
//! Studios ecosystem.
//!
//! Quickring's Current daemon plugs in as the remote-transport provider —
//! see Fabric Kit (`quickring/fabric-kit`).
//!
//! ## This slice: wire-types + codec
//!
//! This crate currently ships the **wire-types + codec slice** of the
//! messaging-architect's lockable interface spec
//! (`dlockamy/vault: wiki/decisions/message-kit-interface-spec-2026-08-25.md`,
//! §"Implementation slices" item 1): the vendored `quickring.v1` schema
//! (`proto/quickring/v1/quickring.proto`, byte-identical to
//! `quickring/fabric-kit`'s copy — see `proto/VENDORED.md`), its generated
//! `Envelope`/`Body`/`RError`/`ErrorCode` types, the hand-written T/R/D
//! `Kind` classifier, and the plain-prost `encode`/`decode` codec.
//!
//! `Router`, `Messenger`, `Handler`, `Origin`, and a spec-shaped
//! `RemoteTransport` are the **runtime slice** (spec item 2) and are not
//! implemented yet; `router`, `messenger`, `lifecycle`, and `transport`
//! below are placeholder modules only, kept compiling so downstream code
//! can depend on this crate today.
//!
//! See `AGENT.md` and `softsurve/sol/weekly/2026-05-kit-model-lock.md`.

mod generated;

pub mod codec;
pub mod envelope;
pub mod error;
pub mod lifecycle;
pub mod messenger;
pub mod router;
pub mod transport;

pub use codec::{decode, encode, MAX_ENVELOPE_BYTES};
pub use envelope::{Body, Envelope, ErrorCode, Kind, RError};
pub use error::MessageError;
pub use router::Router;

/// The frozen wire token (interface spec §1.4, §5). Carried in
/// `TVersion.version` / `RVersion.version` for protocol negotiation — the
/// load-bearing string, not this crate's own version. **Not** safe to
/// change ahead of QR-33 (a coordinated wire break sequenced by the
/// messaging-architect); see the spec's §5 table.
pub const WIRE_PROTOCOL: &str = "quickring.v1";

/// Crate version, sourced from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }

    #[test]
    fn wire_protocol_matches_the_vendored_package() {
        assert_eq!(WIRE_PROTOCOL, "quickring.v1");
    }
}

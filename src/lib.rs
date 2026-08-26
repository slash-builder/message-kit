//! # Messaging Kit
//!
//! messagekit: local IPC base, `AF_UNIX SOCK_SEQPACKET` router, T/R/D +
//! RError grammar, and the canonical message envelope for the Lockamy
//! Studios ecosystem.
//!
//! Quickring's Current daemon plugs in as the remote-transport provider —
//! see Fabric Kit (`quickring/fabric-kit`).
//!
//! ## Slices shipped
//!
//! **Wire-types + codec** (spec's "Implementation slices" item 1): the
//! vendored `quickring.v1` schema (`proto/quickring/v1/quickring.proto`,
//! byte-identical to `quickring/fabric-kit`'s copy — see
//! `proto/VENDORED.md`), its generated `Envelope`/`Body`/`RError`/
//! `ErrorCode` types, the hand-written T/R/D `Kind` classifier, and the
//! plain-prost `encode`/`decode` codec.
//!
//! **Runtime** (spec item 2): `Router`, `Endpoint`, `Messenger`,
//! `Handler`, `Origin`, `DeathNotification`, and a spec-shaped
//! `RemoteTransport`, built over a real local `AF_UNIX SOCK_SEQPACKET`
//! bus (`tokio-seqpacket`, since `tokio::net` itself has no
//! `SOCK_SEQPACKET` support) with `SO_PEERCRED`-resolved
//! `Origin::Local`. See `src/router.rs`'s module doc for exactly how
//! addressing resolves — the interface spec fixes `Router`'s method
//! signatures but deliberately leaves the bus's connection mechanics to
//! the implementation. The T/R/D grammar (tag ⟺ kind) is enforced by the
//! router itself, on the local mailbox and both socket paths — see
//! `src/envelope.rs`'s `Kind::tag_is_valid` and `src/router.rs`'s
//! grammar-checking call sites.
//!
//! `messages` is the curated, hand-listed façade over the vendored
//! `quickring.v1` payload types (`TPing`, `RPing`, `TVersion`, ...) — see
//! that module's doc for why it exists and why it isn't a blanket
//! re-export.
//!
//! See `AGENT.md` and `softsurve/sol/weekly/2026-05-kit-model-lock.md`.

mod generated;

pub mod address;
pub mod codec;
pub mod envelope;
pub mod error;
pub mod handler;
pub mod lifecycle;
pub mod messages;
pub mod messenger;
pub mod origin;
pub mod router;
pub mod transport;

pub use address::{Address, EndpointId};
pub use codec::{decode, encode, MAX_ENVELOPE_BYTES};
pub use envelope::{Body, Envelope, ErrorCode, Kind, RError};
pub use error::MessageError;
pub use handler::Handler;
pub use lifecycle::DeathNotification;
pub use messenger::Messenger;
pub use origin::Origin;
pub use router::{Endpoint, InboundSink, Router};
pub use transport::RemoteTransport;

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

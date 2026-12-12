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
//! See `AGENT.md`, `docs/messagekit-protocol.md` (the base wire contract),
//! and `softsurve/sol/weekly/2026-05-kit-model-lock.md`.
//!
//! # Features (CLUS-163)
//!
//! | feature | default | what it adds |
//! |---|---|---|
//! | `runtime` | **on** | the local-bus runtime: `Router`, `Endpoint`, `Messenger`, `Handler`, `Origin`, `Address`, `EndpointId`, `DeathNotification`, `RemoteTransport`, `InboundSink`, and their `tokio`/`tokio-seqpacket` dependencies |
//! | `force-stream` | off | forces the 4-byte BE length-prefixed `AF_UNIX SOCK_STREAM` local-bus backend even on Linux/Android (where `SOCK_SEQPACKET` is otherwise chosen by default); adds no dependencies |
//!
//! The wire layer (envelope types, codec, `messages`, `MessageError`,
//! `WIRE_PROTOCOL`) is always available. A client that only needs the wire
//! uses `message-kit = { version = "0.1", default-features = false }` and
//! pulls in none of the local-bus runtime (ADR-0007 in `quickring/fabric-kit`).
//!
//! # 🔒 The v0.1 frozen surface
//!
//! **Everything re-exported below, plus the [`messages`] façade module, is
//! FROZEN as of 2026-08-28** (see `CHANGELOG.md`, "Frozen — interface lock").
//! This is the block the kit-model lock bar governs: a change to it is a
//! change to a published contract, not an implementation detail.
//!
//! ## What is in the freeze
//!
//! | | |
//! |---|---|
//! | wire types + codec | [`Envelope`], [`Body`], [`RError`], [`ErrorCode`], [`Kind`], [`encode`], [`decode`], [`MAX_ENVELOPE_BYTES`], [`WIRE_PROTOCOL`], [`MessageError`] |
//! | payload façade | the [`messages`] module, hand-listed (see its doc) |
//! | runtime | `Router`, `Endpoint`, `Messenger`, `Handler`, `Origin`, `Address`, `EndpointId`, `DeathNotification` |
//! | local transport | the `AF_UNIX SOCK_SEQPACKET` bus behind `Router::register` / `Router::dial_local` |
//! | remote seam | `RemoteTransport` (the **trait only**) and `Router::remote_inbound` → `InboundSink`, plus the capability gate (`Router::expose_to_remote` / `Router::hide_from_remote`) |
//! | feature surface | the `runtime` feature name, its **default-on** status, and the wire-only (`default-features = false`) set: every wire-layer item above plus the [`messages`] module. Removing or renaming any of these, moving one behind a feature, or turning the default off is a breaking change (0.2.0) |
//!
//! **Behavior is frozen alongside shape**, not just signatures. In
//! particular: the `tag == 0 ⟺ Kind::Delivery` biconditional is enforced on
//! every trust-crossing path; one `T*` receives exactly one terminal reply,
//! with a synthesized `RError` rather than a hang; tag namespaces are
//! per-connection **per direction** (classify by direction *before*
//! correlating — `docs/messagekit-protocol.md` §3.2); an unrecognized
//! `EndpointId` is [`MessageError::NoRoute`] and never falls through to
//! the remote transport; a gated-out and an unregistered endpoint are
//! indistinguishable to an off-box peer; and no read loop ever awaits a
//! handler inline.
//!
//! ## What is deliberately NOT in the freeze
//!
//! The remote-transport **provider** (the Hearth daemon, QR-15 — v0.1 ships
//! the seam, not an implementation); the QR-33 package rename; directed
//! off-box addressing (it arrives as a new `Address` variant, which is why
//! that enum is `#[non_exhaustive]`); topic-grammar validation (the
//! fabric's); catch-up / presence / pairing *semantics* (the fabric's — the
//! base layer carries their envelopes without interpreting them); endpoint
//! discovery; and any second wire format. See
//! `docs/messagekit-protocol.md` §10 for the full, honest list.
//!
//! ## Two asymmetries that are part of the contract
//!
//! 1. **[`Body`] is not exhaustively source-additive.** Adding an envelope
//!    arm to the canonical schema is purely additive *on the wire* but
//!    source-breaking for any `match` on [`Body`] without a `_ =>` arm.
//!    Downstream matches MUST carry a wildcard.
//! 2. **The schema is not this crate's to change.** message-kit is a
//!    conforming implementation of the canonical `quickring.v1` schema, not
//!    its owner (ADR-0002). The vendored copy is pinned and CI-enforced —
//!    see `proto/VENDORED.md`.
//!
//! ## How the freeze is enforced
//!
//! Not by prose. `tests/golden_vectors.rs` pins every envelope arm to
//! committed bytes; `tests/server_originate.rs`, `tests/runtime.rs` and
//! `tests/public_api_smoke.rs` exercise the runtime; all of them compile
//! against **nothing but this module's public surface**, so a surface that
//! cannot express them is a surface that gets fixed here rather than worked
//! around there. `tests/vendored_proto_pin.rs` guards the schema itself.

mod generated;
#[cfg(all(feature = "runtime", unix))]
mod local_bus;

// ---------------------------------------------------------------------------
// 🔒 FROZEN PUBLIC SURFACE (v0.1) — see the module doc above.
//
// Additions are additive and allowed; a removal, a rename, or a signature
// change is a breaking change to a published kit contract. `generated` stays
// private on purpose: `messages` is the stable path across QR-33.
// ---------------------------------------------------------------------------

// Wire layer: always compiled (see `[features]` in Cargo.toml).
pub mod codec;
pub mod envelope;
pub mod error;
pub mod messages;

// DeathNotification, Handler, Messenger, Origin, Address/EndpointId, the
// Router and the RemoteTransport seam: the local-bus runtime, behind the
// default-on `runtime` feature (CLUS-163). Module paths are unchanged.
#[cfg(feature = "runtime")]
pub mod address;
#[cfg(feature = "runtime")]
pub mod handler;
#[cfg(feature = "runtime")]
pub mod lifecycle;
#[cfg(feature = "runtime")]
pub mod messenger;
#[cfg(feature = "runtime")]
pub mod origin;
#[cfg(feature = "runtime")]
pub mod router;
#[cfg(feature = "runtime")]
pub mod transport;

pub use codec::{decode, encode, MAX_ENVELOPE_BYTES};
pub use envelope::{Body, Envelope, ErrorCode, Kind, RError};
pub use error::MessageError;

#[cfg(feature = "runtime")]
pub use address::{Address, EndpointId};
#[cfg(feature = "runtime")]
pub use handler::Handler;
#[cfg(feature = "runtime")]
pub use lifecycle::DeathNotification;
#[cfg(feature = "runtime")]
pub use messenger::Messenger;
#[cfg(feature = "runtime")]
pub use origin::Origin;
#[cfg(feature = "runtime")]
pub use router::{Endpoint, InboundSink, Router};
#[cfg(feature = "runtime")]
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

//! Curated, hand-listed façade over the generated `quickring.v1` payload
//! types.
//!
//! This corrects a gap in the interface spec's original §4 re-export list,
//! per the messaging-architect's review
//! (#pullrequestreview-5030586439 §2): `crate::envelope` re-exports
//! `Envelope`, `Body`, `RError`, `ErrorCode`, `Kind` (unchanged, see that
//! module), but `Body` is a generated `oneof` whose concrete arms —
//! `TPing`, `RPing`, `TVersion`, and the rest — stayed crate-private. An
//! external caller could construct exactly one `Body` value at all
//! (`Body::RError`, which is `Kind::Error` and strictly terminal), which
//! means there was no value an outside caller could build that the router
//! would ever treat as a request awaiting a reply. That made the crate
//! unusable for its stated purpose from outside itself.
//!
//! The fix is this façade, **not** widening `crate::generated` itself.
//! `crate::generated::v1` stays private — the intent behind the original
//! §4 ruling ("keep the generated module private") was path *stability*,
//! not payload *inaccessibility*, and that intent was right. At QR-33 the
//! proto package and generated Rust module path both rename
//! (`quickring.v1` → the Hearth name); the interface spec classifies that
//! as a source-only rename with zero wire consequence. If downstream
//! crates imported through the generated path, a rename with no wire
//! impact would become a breaking change for every consumer. Importing
//! through `message_kit::messages::TPing` instead means that path
//! survives QR-33 unchanged. **`message_kit::messages::*` paths are
//! stable across QR-33 — do not "helpfully" flatten this back into a
//! glob re-export of the generated module later.**
//!
//! Every type below is hand-listed deliberately, not pulled in with
//! `pub use crate::generated::v1::*;`. A glob makes adding a new payload
//! type to the public surface accidental; this list is the seam where
//! "does this new message type earn its place in the public API" gets
//! asked on purpose, every time the vendored schema grows.
//!
//! `RError`, `ErrorCode`, and `Kind` already have crate-root re-exports
//! (`crate::envelope`, unchanged by this module) — they are re-exported
//! here too, purely for callers who prefer importing everything through
//! one `messages::` path.
//!
//! ## `Body` is not exhaustively source-additive
//!
//! `Body` is a generated `oneof` enum. Adding a new envelope arm to the
//! vendored schema is purely additive on the **wire** — but because
//! `Body`'s concrete payload types are now part of this crate's public
//! surface, adding an arm is **source-breaking for any downstream `match`
//! on `Body` that doesn't include a `_ =>` wildcard**, even though nothing
//! changed on the wire. Callers must write `match`es on `Body` with a
//! catch-all arm. This asymmetry is now part of the locked contract — see
//! the CHANGELOG's freeze entry.

// Session lifecycle — envelope arms 10–15.
/// `THello`'s nested `auth` oneof (currently just `BearerToken`).
pub use crate::generated::v1::t_hello;
pub use crate::generated::v1::{RHello, RPing, RVersion, THello, TPing, TVersion};

// Topic operations — envelope arms 20–25.
pub use crate::generated::v1::{
    RPublish, RSubscribe, RUnsubscribe, RetentionClass, TPublish, TSubscribe, TUnsubscribe,
};

// Offline catch-up — envelope arms 30–31.
pub use crate::generated::v1::{RCatchUp, TCatchUp};

// Device pairing — envelope arms 40–41 (`TPair`/`RPair`), 102/104 (the
// `D*` pairing pushes), plus every message the pairing step oneofs and
// pushes reference.
/// `TPair`'s and `RPair`'s nested per-step oneofs (`Initiate`/`Claim`/
/// `Approve` and `Initiated`/`Claimed`/`Complete`, respectively).
pub use crate::generated::v1::{r_pair, t_pair};
pub use crate::generated::v1::{
    DPairClaim, DPairResult, PairCredentials, PairOutcome, PairStep, PairingAttestation, RPair,
    RPairClaimed, RPairComplete, RPairInitiated, TPair, TPairApprove, TPairClaim, TPairInitiate,
};

// Roster read — envelope arms 50–51.
/// The household-authority-transition attestation carried in `RRoster`
/// when the household has been through the device-0 handoff.
pub use crate::generated::v1::TransitionAttestation;
pub use crate::generated::v1::{RRoster, RosterEntry, TRoster};

// Presence — envelope arm 101, plus the digest embedded in `RHello` and
// the client metadata embedded in presence/pairing/hello payloads.
pub use crate::generated::v1::{ClientInfo, DPresence, DevicePresence, PresenceState};

// Deliveries and session-lifecycle pushes — envelope arms 100, 105.
pub use crate::generated::v1::{DDeliver, DSessionRevoked, SessionRevokeReason};

// Already at the crate root (`crate::envelope`); re-exported here too so
// `messages::` alone is a complete import surface for constructing and
// classifying a `Body`.
pub use crate::envelope::{ErrorCode, Kind, RError};

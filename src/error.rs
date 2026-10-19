//! Error type for Messaging Kit operations. The wire-level `RError` lands
//! in the generated envelope (`src/generated.rs`, re-exported from
//! `src/envelope.rs`); this type covers in-process, codec, and transport
//! failures — everything that happens on this side of the wire, before or
//! after an `RError` would even be constructible.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MessageError {
    #[error("transport: {0}")]
    Transport(String),

    #[error("decode: {0}")]
    Decode(String),

    #[error("no route to {0}")]
    NoRoute(String),

    #[error("not implemented: {0}")]
    NotImplemented(&'static str),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    /// A frame exceeded [`crate::MAX_ENVELOPE_BYTES`] (or a caller-supplied
    /// ceiling) and was rejected before decoding was attempted.
    #[error("envelope too large: {len} bytes exceeds max {max}")]
    EnvelopeTooLarge { len: usize, max: usize },

    /// The runtime slice (`Router`/`Messenger`) reuses this for a `T*`
    /// request whose caller-chosen tag collides with one already in
    /// flight. Not producible by this wire-types-only slice; declared now
    /// so the public `MessageError` shape (interface spec §4) is stable
    /// before the runtime slice lands.
    #[error("tag already in use")]
    TagInUse,

    /// The runtime slice's `Messenger::request` times out awaiting the one
    /// terminal reply to a `T*`. Not producible here.
    #[error("timed out waiting for reply")]
    Timeout,

    /// The runtime slice's capability gate: a `Router::messenger` call
    /// targeted an `Endpoint` that hasn't been `expose_to_remote`'d. Not
    /// producible here.
    #[error("endpoint not exposed to remote")]
    NotExposed,

    /// The T/R/D grammar (interface spec §1) was violated on the *send*
    /// side: [`crate::messenger::Messenger::deliver`] was handed a body
    /// that doesn't classify as [`crate::envelope::Kind::Delivery`], or
    /// [`crate::messenger::Messenger::request`] was handed a body that
    /// doesn't classify as [`crate::envelope::Kind::Request`]. Added per
    /// the messaging-architect's review
    /// (#pullrequestreview-5030586439 §1e) — additive to this enum, the
    /// architect's own call, made there. Rejected before anything reaches
    /// a socket or the local dispatch mailbox.
    #[error("grammar violation: {0}")]
    GrammarViolation(&'static str),
}

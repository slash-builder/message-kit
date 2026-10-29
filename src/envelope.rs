//! `Envelope` / `Body` re-exports and the hand-written T/R/D classifier.
//!
//! The wire types (`Envelope`, `Body`, `RError`, `ErrorCode`) are generated
//! by `build.rs` from the vendored `quickring.v1` schema (see
//! `src/generated.rs` and `proto/VENDORED.md`). proto3 cannot express which
//! oneof arm is a request, a response, a delivery, or the terminal error
//! alternative, so that grammar — interface spec §1's T/R/D classifier — is
//! hand-written here, once, against the generated `Body` enum.
//!
//! Grammar invariants (enforced by the *router*, not this module — this
//! module only classifies):
//! - a Request (`T*`) has `tag != 0` and expects exactly one terminal reply;
//! - a Delivery (`D*`) always has `tag == 0`;
//! - `RError` is the universal terminal alternative to any `R*` response.

pub use crate::generated::v1::envelope::Body;
pub use crate::generated::v1::{Envelope, ErrorCode, RError};

/// Classification of an [`Envelope`]'s [`Body`] per the T/R/D grammar
/// (interface spec §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A `T*` message: a request. Carries a non-zero `tag` and expects
    /// exactly one terminal reply (its `R*` or [`RError`]) on that tag.
    Request,
    /// An `R*` message: the terminal, successful reply to a `T*` request.
    Response,
    /// [`RError`]: the universal terminal alternative to any `R*` response.
    Error,
    /// A `D*` message: an async, server-pushed delivery. Always `tag == 0`;
    /// never paired with a request tag.
    Delivery,
}

impl Kind {
    /// Whether `tag` is grammatically legal for this `Kind` — the
    /// biconditional `tag == 0 ⟺ Kind::Delivery` (interface spec §1).
    /// Enforced by the `Router` (feature `runtime`), on both the local mailbox
    /// and the wire, per the messaging-architect's review
    /// (#pullrequestreview-5030586439 §1e): a `Request`/`Response`/`Error`
    /// body is only legal with `tag != 0`; a `Delivery` body is only legal
    /// with `tag == 0`. Never enforced by silently coercing the tag —
    /// callers construct the `Envelope`; this only classifies it.
    pub fn tag_is_valid(&self, tag: u32) -> bool {
        match self {
            Kind::Delivery => tag == 0,
            Kind::Request | Kind::Response | Kind::Error => tag != 0,
        }
    }
}

impl Body {
    /// Classify this body per the T/R/D grammar.
    pub fn kind(&self) -> Kind {
        match self {
            Body::TVersion(_)
            | Body::THello(_)
            | Body::TPing(_)
            | Body::TSubscribe(_)
            | Body::TUnsubscribe(_)
            | Body::TPublish(_)
            | Body::TCatchup(_)
            | Body::TPair(_)
            | Body::TRoster(_) => Kind::Request,

            Body::RVersion(_)
            | Body::RHello(_)
            | Body::RPing(_)
            | Body::RSubscribe(_)
            | Body::RUnsubscribe(_)
            | Body::RPublish(_)
            | Body::RCatchup(_)
            | Body::RPair(_)
            | Body::RRoster(_) => Kind::Response,

            Body::RError(_) => Kind::Error,

            Body::DDeliver(_)
            | Body::DPresence(_)
            | Body::DPairClaim(_)
            | Body::DPairResult(_)
            | Body::DSessionRevoked(_) => Kind::Delivery,
        }
    }

    /// True for `R*` responses and [`RError`] — the two shapes that
    /// terminate a `T*` request's single expected reply. False for `T*`
    /// (which awaits a reply, not one) and `D*` (which is never a reply to
    /// a specific tag at all).
    pub fn is_terminal_reply(&self) -> bool {
        matches!(self.kind(), Kind::Response | Kind::Error)
    }

    /// The oneof arm's message type name, e.g. `"TVersion"`, `"RHello"`,
    /// `"DDeliver"`, `"RError"` — for logging/diagnostics, not for
    /// programmatic branching (match on [`Body`] or [`Kind`] for that).
    pub fn type_name(&self) -> &'static str {
        match self {
            Body::TVersion(_) => "TVersion",
            Body::RVersion(_) => "RVersion",
            Body::THello(_) => "THello",
            Body::RHello(_) => "RHello",
            Body::TPing(_) => "TPing",
            Body::RPing(_) => "RPing",
            Body::TSubscribe(_) => "TSubscribe",
            Body::RSubscribe(_) => "RSubscribe",
            Body::TUnsubscribe(_) => "TUnsubscribe",
            Body::RUnsubscribe(_) => "RUnsubscribe",
            Body::TPublish(_) => "TPublish",
            Body::RPublish(_) => "RPublish",
            Body::TCatchup(_) => "TCatchUp",
            Body::RCatchup(_) => "RCatchUp",
            Body::TPair(_) => "TPair",
            Body::RPair(_) => "RPair",
            Body::TRoster(_) => "TRoster",
            Body::RRoster(_) => "RRoster",
            Body::RError(_) => "RError",
            Body::DDeliver(_) => "DDeliver",
            Body::DPresence(_) => "DPresence",
            Body::DPairClaim(_) => "DPairClaim",
            Body::DPairResult(_) => "DPairResult",
            Body::DSessionRevoked(_) => "DSessionRevoked",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::v1::{PairStep, TPair};

    fn t_ping() -> Body {
        Body::TPing(crate::generated::v1::TPing { client_time_ms: 1 })
    }

    fn r_ping() -> Body {
        Body::RPing(crate::generated::v1::RPing {
            server_time_ms: 1,
            client_time_ms: 1,
        })
    }

    fn d_deliver() -> Body {
        Body::DDeliver(crate::generated::v1::DDeliver {
            subscription_id: "sub".into(),
            topic: "t".into(),
            message_id: "m".into(),
            sender_device_id: "d".into(),
            sender_account_id: "a".into(),
            retained: false,
            server_time_ms: 0,
            payload: vec![],
            payload_type: None,
        })
    }

    fn r_error() -> Body {
        Body::RError(RError {
            code: ErrorCode::Internal as i32,
            message: "boom".into(),
            details: vec![],
        })
    }

    #[test]
    fn request_kind_and_terminality() {
        let t = t_ping();
        assert_eq!(t.kind(), Kind::Request);
        assert!(!t.is_terminal_reply());
        assert_eq!(t.type_name(), "TPing");
    }

    #[test]
    fn response_kind_and_terminality() {
        let r = r_ping();
        assert_eq!(r.kind(), Kind::Response);
        assert!(r.is_terminal_reply());
        assert_eq!(r.type_name(), "RPing");
    }

    #[test]
    fn delivery_kind_and_terminality() {
        let d = d_deliver();
        assert_eq!(d.kind(), Kind::Delivery);
        assert!(!d.is_terminal_reply());
        assert_eq!(d.type_name(), "DDeliver");
    }

    #[test]
    fn error_kind_and_terminality() {
        let e = r_error();
        assert_eq!(e.kind(), Kind::Error);
        assert!(e.is_terminal_reply());
        assert_eq!(e.type_name(), "RError");
    }

    #[test]
    fn tag_grammar_is_a_strict_biconditional() {
        assert!(Kind::Delivery.tag_is_valid(0));
        assert!(!Kind::Delivery.tag_is_valid(1));
        for kind in [Kind::Request, Kind::Response, Kind::Error] {
            assert!(!kind.tag_is_valid(0), "{kind:?} must reject tag 0");
            assert!(kind.tag_is_valid(1), "{kind:?} must accept a non-zero tag");
        }
    }

    #[test]
    fn nested_oneof_pairing_message_classifies_as_request() {
        let t_pair = Body::TPair(TPair {
            step: PairStep::Initiate as i32,
            step_body: None,
        });
        assert_eq!(t_pair.kind(), Kind::Request);
        assert_eq!(t_pair.type_name(), "TPair");
    }
}

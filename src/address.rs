//! Message addressing (interface spec §3): [`EndpointId`], the opaque
//! handle a registered [`crate::router::Endpoint`] is known by, and
//! [`Address`], the two things a [`crate::messenger::Messenger`] can be
//! aimed at.

use std::fmt;

/// Opaque, process-local identifier for a registered
/// [`crate::router::Endpoint`]. Allocated by
/// [`crate::router::Router::register`] from a per-[`crate::router::Router`]
/// monotonic counter — not stable across process restarts, and on its own
/// not resolvable from a *different* process's [`crate::router::Router`]
/// (see [`crate::router::Router::dial_local`] for how this crate reaches an
/// endpoint registered in another on-box process).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EndpointId(pub(crate) u64);

impl fmt::Display for EndpointId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "endpoint#{}", self.0)
    }
}

/// Where a [`crate::messenger::Messenger`] is aimed (interface spec §3).
///
/// Off-box-vs-local is a *routing* decision the [`crate::router::Router`]
/// makes when resolving an `Address` — not something the caller declares
/// up front — which is what keeps the addressing scheme location
/// transparent. message-kit does not validate topic grammar; that
/// belongs to the fabric/hub.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Address {
    /// A specific registered endpoint: resolved, in order, against this
    /// router's own in-process registry, then its dialed local-bus
    /// connections ([`crate::router::Router::dial_local`]), and finally —
    /// if neither knows it — assumed reachable only through the
    /// configured [`crate::transport::RemoteTransport`].
    Endpoint(EndpointId),
    /// A pub/sub-style topic name. message-kit keeps no local topic
    /// registry of its own; every `Topic` address routes through the
    /// [`crate::transport::RemoteTransport`] (the fabric/hub owns topic
    /// semantics and grammar).
    Topic(String),
}

impl From<EndpointId> for Address {
    fn from(id: EndpointId) -> Self {
        Address::Endpoint(id)
    }
}

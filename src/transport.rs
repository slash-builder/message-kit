//! Transport: the [`RemoteTransport`] provider seam (interface spec §2)
//! plugged into by an off-box carrier — e.g. Quickring's Current daemon /
//! `fabric-kit`. Carries fully-framed [`crate::envelope::Envelope`] bytes:
//! reframes, never re-encodes or inspects. By the time this is called, the
//! [`crate::router::Router`] has already applied the capability gate
//! (`expose_to_remote`/`hide_from_remote`) — a provider never sees traffic
//! for an endpoint that hasn't been exposed.
//!
//! Local on-box IPC is a *separate* concern (`AF_UNIX SOCK_SEQPACKET`, see
//! `crate::router`) — this trait exists purely for the single off-box slot.

use async_trait::async_trait;
use bytes::Bytes;

use crate::address::Address;
use crate::error::MessageError;

#[async_trait]
pub trait RemoteTransport: Send + Sync {
    /// Carry an off-box message to `addr`. Implementations must not
    /// re-encode or inspect `frame` — it is already a complete, framed
    /// `Envelope` produced by [`crate::codec::encode`].
    async fn send(&self, addr: &Address, frame: Bytes) -> Result<(), MessageError>;

    /// Whether this provider currently has a live off-box connection.
    /// `false` makes the router fail remote sends fast and fire
    /// death-notifications for every `Messenger` currently watching a
    /// remote target, rather than let a caller hang.
    fn is_ready(&self) -> bool;
}

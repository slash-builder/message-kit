//! Transport: local `AF_UNIX SOCK_SEQPACKET` (DEV-3) + the
//! `RemoteTransport` provider interface plugged into by Quickring's Current
//! daemon (DEV-5).
//!
//! Implementation deferred.

use crate::MessageError;
use async_trait::async_trait;
use bytes::Bytes;

#[async_trait]
pub trait RemoteTransport: Send + Sync {
    /// Carry an off-box message to its destination. Implementations
    /// must honor the capability gate enforced by the router.
    async fn send(&self, addr: &str, payload: Bytes) -> Result<(), MessageError>;
}

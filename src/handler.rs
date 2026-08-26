//! [`Handler`] — the trait a service implements to receive dispatched
//! [`crate::envelope::Envelope`]s (interface spec §3).

use std::sync::Arc;

use async_trait::async_trait;

use crate::envelope::{Body, Envelope};
use crate::origin::Origin;

/// Receives one [`Envelope`] at a time, along with the [`Origin`] it
/// crossed, and optionally produces a reply body.
///
/// For a `T*` request (tag != 0, interface spec's T/R/D grammar), the
/// [`crate::router::Router`] treats `Some(body)` as the one terminal reply
/// (an `R*` or [`crate::envelope::RError`]) and `None` as a protocol
/// violation on the handler's part — the router substitutes an `RError`
/// rather than leaving the caller hanging. For a `D*` delivery
/// (`tag == 0`), the return value is ignored; deliveries never expect a
/// reply.
#[async_trait]
pub trait Handler: Send + Sync {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body>;
}

/// Lets an `Arc<H>` (e.g. a handler a caller also wants to keep its own
/// handle to, for inspection/assertions) be passed directly to
/// [`crate::router::Router::register`], which otherwise takes ownership.
#[async_trait]
impl<T: Handler + ?Sized> Handler for Arc<T> {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body> {
        (**self).handle(envelope, origin).await
    }
}

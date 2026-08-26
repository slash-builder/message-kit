//! [`Messenger`] — the async-first handle a caller uses to talk to one
//! resolved [`crate::address::Address`] (interface spec §3). Obtained from
//! [`crate::router::Router::messenger`]; never constructed directly.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use crate::address::{Address, EndpointId};
use crate::codec::encode;
use crate::envelope::{Body, Envelope};
use crate::error::MessageError;
use crate::handler::Handler;
use crate::lifecycle::DeathNotification;
use crate::origin::Origin;
use crate::router::{missing_reply_error, BusConn, RouterInner};

/// How long [`Messenger::request`] awaits the one terminal reply before
/// giving up. Matches `quickring/fabric-kit`'s `client.rs` convention.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// A handle to send to, and watch the liveness of, one resolved
/// [`Address`].
pub struct Messenger {
    target: Target,
}

enum Target {
    /// The addressed endpoint is registered on this same `Router`
    /// instance — dispatched by a direct in-process call, no socket
    /// involved.
    Local {
        handler: Arc<dyn Handler>,
        router: Arc<RouterInner>,
        alive: tokio::sync::watch::Receiver<bool>,
    },
    /// The addressed endpoint was reached via
    /// [`crate::router::Router::dial_local`] — a real local-bus
    /// `SOCK_SEQPACKET` connection to another process.
    Bus(BusConn),
    /// Not known locally (or a `Topic`) — routed through the configured
    /// [`crate::transport::RemoteTransport`].
    Remote {
        router: Arc<RouterInner>,
        addr: Address,
    },
}

impl Messenger {
    pub(crate) fn local(
        router: Arc<RouterInner>,
        _id: EndpointId,
        handler: Arc<dyn Handler>,
        alive: tokio::sync::watch::Receiver<bool>,
    ) -> Self {
        Self {
            target: Target::Local {
                handler,
                router,
                alive,
            },
        }
    }

    pub(crate) fn bus(bus: BusConn) -> Self {
        Self {
            target: Target::Bus(bus),
        }
    }

    pub(crate) fn remote(router: Arc<RouterInner>, addr: Address) -> Self {
        Self {
            target: Target::Remote { router, addr },
        }
    }

    /// Send a `D*` delivery — always tag `0`, fire-and-forget (no reply is
    /// awaited or expected).
    pub async fn deliver(&self, body: Body) -> Result<(), MessageError> {
        match &self.target {
            Target::Local { handler, .. } => {
                let envelope = Envelope {
                    tag: 0,
                    body: Some(body),
                };
                let _ = handler.handle(envelope, Origin::current_process()).await;
                Ok(())
            }
            Target::Bus(bus) => {
                let envelope = Envelope {
                    tag: 0,
                    body: Some(body),
                };
                let bytes = encode(&envelope)?;
                bus.conn
                    .send(&bytes)
                    .await
                    .map_err(MessageError::Io)
                    .map(|_| ())
            }
            Target::Remote { router, addr } => {
                let remote = remote_provider_or_no_route(router, addr)?;
                let envelope = Envelope {
                    tag: 0,
                    body: Some(body),
                };
                let bytes = encode(&envelope)?;
                remote.send(addr, bytes).await
            }
        }
    }

    /// Send a `T*` request and await its one terminal reply (an `R*` or
    /// an [`crate::envelope::RError`] — both come back as `Ok`; `Err`
    /// means message-kit itself failed to deliver or correlate the
    /// request, not that the peer answered with an error).
    pub async fn request(&self, body: Body) -> Result<Body, MessageError> {
        match &self.target {
            Target::Local {
                handler, router, ..
            } => {
                let tag = router.alloc_local_tag();
                let envelope = Envelope {
                    tag,
                    body: Some(body),
                };
                match handler.handle(envelope, Origin::current_process()).await {
                    Some(reply) => Ok(reply),
                    None => Ok(missing_reply_error()),
                }
            }
            Target::Bus(bus) => {
                let tag = bus.alloc_tag();
                let (tx, rx) = oneshot::channel();
                bus.pending.lock().expect("pending lock").insert(tag, tx);

                let envelope = Envelope {
                    tag,
                    body: Some(body),
                };
                let bytes = encode(&envelope)?;
                if bus.conn.send(&bytes).await.is_err() {
                    bus.pending.lock().expect("pending lock").remove(&tag);
                    return Err(MessageError::Transport(
                        "local bus connection closed".into(),
                    ));
                }

                match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
                    Ok(Ok(reply)) => Ok(reply),
                    Ok(Err(_)) => Err(MessageError::Transport(
                        "local bus connection closed while awaiting reply".into(),
                    )),
                    Err(_) => {
                        bus.pending.lock().expect("pending lock").remove(&tag);
                        Err(MessageError::Timeout)
                    }
                }
            }
            Target::Remote { router, addr } => {
                let remote = remote_provider_or_no_route(router, addr)?;
                let tag = router.alloc_remote_tag();
                let (tx, rx) = oneshot::channel();
                router.register_pending(tag, tx);

                let envelope = Envelope {
                    tag,
                    body: Some(body),
                };
                let bytes = encode(&envelope)?;
                if let Err(error) = remote.send(addr, bytes).await {
                    router.take_pending(tag);
                    return Err(error);
                }

                match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
                    Ok(Ok(reply)) => Ok(reply),
                    Ok(Err(_)) => Err(MessageError::Transport(
                        "remote transport dropped a pending request".into(),
                    )),
                    Err(_) => {
                        router.take_pending(tag);
                        Err(MessageError::Timeout)
                    }
                }
            }
        }
    }

    /// A [`DeathNotification`] for this messenger's target: local-drop,
    /// dialed-connection EOF, or remote-transport-unready/`DSessionRevoked`,
    /// depending on how this `Messenger` resolved.
    pub fn watch(&self) -> DeathNotification {
        match &self.target {
            Target::Local { alive, .. } => DeathNotification::new(alive.clone()),
            Target::Bus(bus) => DeathNotification::new(bus.alive.clone()),
            Target::Remote { router, .. } => DeathNotification::new(router.remote_alive_rx()),
        }
    }
}

fn remote_provider_or_no_route(
    router: &Arc<RouterInner>,
    addr: &Address,
) -> Result<Arc<dyn crate::transport::RemoteTransport>, MessageError> {
    let remote = router.remote_provider().ok_or_else(|| {
        MessageError::NoRoute(format!("{addr:?} (no RemoteTransport configured)"))
    })?;
    if !remote.is_ready() {
        router.mark_remote_dead();
        return Err(MessageError::NoRoute(format!(
            "{addr:?} (RemoteTransport not ready)"
        )));
    }
    Ok(remote)
}

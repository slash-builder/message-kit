//! [`Messenger`] — the async-first handle a caller uses to talk to one
//! resolved [`crate::address::Address`] (interface spec §3). Obtained from
//! [`crate::router::Router::messenger`]; never constructed directly.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use crate::address::Address;
use crate::codec::encode;
use crate::envelope::{Body, Envelope, Kind};
use crate::error::MessageError;
use crate::lifecycle::DeathNotification;
#[cfg(any(target_os = "linux", target_os = "android"))]
use crate::router::BusConn;
use crate::router::{LocalConn, RouterInner};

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
    /// instance — dispatched through its dedicated local-dispatch
    /// mailbox, never called inline on the caller's task (see
    /// [`crate::router::LocalConn`] and the messaging-architect review
    /// #pullrequestreview-5030586439 §1f).
    Local(LocalConn),
    /// The addressed endpoint was reached via
    /// [`crate::router::Router::dial_local`] — a real local-bus
    /// `SOCK_SEQPACKET` connection to another process. Only ever
    /// constructed on Linux/Android — see `crate::router`'s module doc for
    /// why the local bus doesn't exist elsewhere.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    Bus(BusConn),
    /// Not known locally (or a `Topic`) — routed through the configured
    /// [`crate::transport::RemoteTransport`].
    Remote {
        router: Arc<RouterInner>,
        addr: Address,
    },
    /// `Address::Endpoint(id)` named an id this router doesn't recognize
    /// — neither a registered handler nor a dialed connection. Always
    /// [`MessageError::NoRoute`] (messaging-architect review §1d): an
    /// unrecognized `EndpointId` is a caller bug (a stale or typo'd id),
    /// never assumed to be off-box.
    NoRoute(String),
}

impl Messenger {
    pub(crate) fn local(local: LocalConn) -> Self {
        Self {
            target: Target::Local(local),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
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

    pub(crate) fn no_route(description: String) -> Self {
        Self {
            target: Target::NoRoute(description),
        }
    }

    /// Send a `D*` delivery — always tag `0`, fire-and-forget (no reply is
    /// awaited or expected).
    ///
    /// Rejects any `body` that doesn't classify as [`Kind::Delivery`] with
    /// [`MessageError::GrammarViolation`], *before* it reaches a socket or
    /// the local dispatch mailbox — the T/R/D grammar (interface spec §1)
    /// is enforced here, not just documented (messaging-architect review
    /// §1e).
    pub async fn deliver(&self, body: Body) -> Result<(), MessageError> {
        if body.kind() != Kind::Delivery {
            return Err(MessageError::GrammarViolation(
                "deliver() accepts only Kind::Delivery bodies",
            ));
        }

        match &self.target {
            Target::Local(local) => {
                let envelope = Envelope {
                    tag: 0,
                    body: Some(body),
                };
                local
                    .mailbox
                    .send(envelope)
                    .map_err(|_| MessageError::Transport("local endpoint mailbox closed".into()))
            }
            #[cfg(any(target_os = "linux", target_os = "android"))]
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
            Target::NoRoute(description) => Err(MessageError::NoRoute(description.clone())),
        }
    }

    /// Send a `T*` request and await its one terminal reply (an `R*` or
    /// an [`crate::envelope::RError`] — both come back as `Ok`; `Err`
    /// means message-kit itself failed to deliver or correlate the
    /// request, not that the peer answered with an error).
    ///
    /// Rejects any `body` that doesn't classify as [`Kind::Request`] with
    /// [`MessageError::GrammarViolation`], before it reaches a socket or
    /// the local dispatch mailbox (messaging-architect review §1e).
    pub async fn request(&self, body: Body) -> Result<Body, MessageError> {
        if body.kind() != Kind::Request {
            return Err(MessageError::GrammarViolation(
                "request() accepts only Kind::Request bodies",
            ));
        }

        match &self.target {
            Target::Local(local) => {
                let tag = local.alloc_tag();
                let (tx, rx) = oneshot::channel();
                {
                    let mut pending = local.pending.lock().expect("pending lock");
                    if pending.contains_key(&tag) {
                        return Err(MessageError::TagInUse);
                    }
                    pending.insert(tag, tx);
                }

                let envelope = Envelope {
                    tag,
                    body: Some(body),
                };
                if local.mailbox.send(envelope).is_err() {
                    local.pending.lock().expect("pending lock").remove(&tag);
                    return Err(MessageError::Transport(
                        "local endpoint mailbox closed".into(),
                    ));
                }

                match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
                    Ok(Ok(reply)) => Ok(reply),
                    Ok(Err(_)) => Err(MessageError::Transport(
                        "local endpoint dropped a pending request".into(),
                    )),
                    Err(_) => {
                        local.pending.lock().expect("pending lock").remove(&tag);
                        Err(MessageError::Timeout)
                    }
                }
            }
            #[cfg(any(target_os = "linux", target_os = "android"))]
            Target::Bus(bus) => {
                let tag = bus.alloc_tag();
                let (tx, rx) = oneshot::channel();
                {
                    let mut pending = bus.pending.lock().expect("pending lock");
                    if pending.contains_key(&tag) {
                        return Err(MessageError::TagInUse);
                    }
                    pending.insert(tag, tx);
                }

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
                router.try_register_pending(tag, tx)?;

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
            Target::NoRoute(description) => Err(MessageError::NoRoute(description.clone())),
        }
    }

    /// A [`DeathNotification`] for this messenger's target: local-drop,
    /// dialed-connection EOF, or remote-transport-unready/`DSessionRevoked`,
    /// depending on how this `Messenger` resolved. A [`Target::NoRoute`]
    /// messenger reports itself already dead — there was never anything
    /// alive to watch.
    pub fn watch(&self) -> DeathNotification {
        match &self.target {
            Target::Local(local) => DeathNotification::new(local.alive.clone()),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            Target::Bus(bus) => DeathNotification::new(bus.alive.clone()),
            Target::Remote { router, .. } => DeathNotification::new(router.remote_alive_rx()),
            Target::NoRoute(_) => {
                let (_tx, rx) = tokio::sync::watch::channel(false);
                DeathNotification::new(rx)
            }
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

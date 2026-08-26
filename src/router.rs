//! Router: registry, capability gate, and the local `AF_UNIX
//! SOCK_SEQPACKET` bus (interface spec §3).
//!
//! ## How addressing resolves in this implementation
//!
//! The interface spec fixes `Router`'s public surface (`new`, `register`,
//! `set_remote_transport`, `expose_to_remote`/`hide_from_remote`,
//! `messenger`, `remote_inbound`) but — deliberately, per the handoff —
//! leaves the local bus's connection-establishment mechanics to this
//! build. The model chosen here, so a reviewer doesn't have to reverse
//! it out of the code:
//!
//! - [`Router::register`] gives a [`Handler`] its own dedicated
//!   `SOCK_SEQPACKET` listening socket (path exposed via
//!   [`Endpoint::socket_path`]), bound under a per-`Router` runtime
//!   directory. Connecting to that socket — from *any* local process,
//!   including a raw client with no `Router` of its own — reaches that one
//!   `Handler`, with `Origin::Local` resolved from `SO_PEERCRED`. This is
//!   message-kit's realization of "a local AF_UNIX SOCK_SEQPACKET bus":
//!   one addressable checkpoint per registered endpoint, gated only by
//!   filesystem permissions plus the kernel-verified peer credential —
//!   deliberately *not* gated by `expose_to_remote` (that gate is about
//!   off-box reachability; an on-box peer is already vouched for).
//! - [`Router::dial_local`] is the client-side complement: given another
//!   process's endpoint id (shared out of band — this crate does not
//!   specify or implement discovery) and its socket path, connects out and
//!   registers the resulting connection so `Router::messenger` can address
//!   it as `Address::Endpoint(id)` going forward. That connection is
//!   deliberately outbound-only in this slice: a reply to a request we
//!   sent is correlated by tag, but an unsolicited push from that same
//!   peer back to us has no local handler to land on and is logged and
//!   dropped (the symmetric fix is for that peer to also register an
//!   endpoint and have *us* `dial_local` into it — two one-directional
//!   connections, not one bidirectional one).
//! - `Address::Endpoint(id)` not known to either the in-process registry
//!   or a dialed connection is assumed off-box and routed through the
//!   configured [`RemoteTransport`]; `Address::Topic(_)` always is.
//!
//! `expose_to_remote`/`hide_from_remote` gates [`InboundSink::push`]'s
//! target dispatch — the one place an *off-box* peer can reach into this
//! process's registered handlers. See that method's doc for exactly how
//! `push` carries an address at all, since `Envelope` itself has none.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use bytes::Bytes;
use tokio::sync::{oneshot, watch};
use tokio_seqpacket::{UnixSeqpacket, UnixSeqpacketListener};

use crate::address::{Address, EndpointId};
use crate::codec::{decode, encode, MAX_ENVELOPE_BYTES};
use crate::envelope::{Body, Envelope, ErrorCode, Kind, RError};
use crate::error::MessageError;
use crate::handler::Handler;
use crate::lifecycle::Liveness;
use crate::messenger::Messenger;
use crate::origin::Origin;
use crate::transport::RemoteTransport;

static NEXT_ROUTER_DIR: AtomicU64 = AtomicU64::new(0);

/// A registered handler plus the liveness channel that flips when its
/// `Endpoint` is dropped.
type HandlerEntry = (Arc<dyn Handler>, watch::Receiver<bool>);

/// The registry, capability gate, and local bus for one process.
///
/// Cheap to clone (an `Arc` handle to shared state) — clone freely to share
/// one `Router` across tasks.
#[derive(Clone)]
pub struct Router {
    pub(crate) inner: Arc<RouterInner>,
}

pub(crate) struct RouterInner {
    next_id: AtomicU64,
    handlers: Mutex<HashMap<EndpointId, HandlerEntry>>,
    exposed: Mutex<HashSet<EndpointId>>,
    bus_conns: Mutex<HashMap<EndpointId, BusConn>>,
    remote: RwLock<Option<Arc<dyn RemoteTransport>>>,
    remote_alive: watch::Sender<bool>,
    /// Pending `Messenger::request` calls routed through `RemoteTransport`,
    /// keyed by tag, resolved by `InboundSink::push` when the correlated
    /// reply arrives.
    pending: Mutex<HashMap<u32, oneshot::Sender<Body>>>,
    remote_tag_ctr: AtomicU32,
    local_tag_ctr: AtomicU32,
    bus_dir: PathBuf,
}

/// A connection this router dialed out to another process's registered
/// endpoint via [`Router::dial_local`]. Cloneable handle to shared state;
/// the actual socket is read by one background task ([`bus_read_loop`]).
#[derive(Clone)]
pub(crate) struct BusConn {
    pub(crate) conn: Arc<UnixSeqpacket>,
    pub(crate) pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Body>>>>,
    tag_ctr: Arc<AtomicU32>,
    pub(crate) alive: watch::Receiver<bool>,
}

impl BusConn {
    pub(crate) fn alloc_tag(&self) -> u32 {
        alloc_tag(&self.tag_ctr)
    }
}

fn alloc_tag(counter: &AtomicU32) -> u32 {
    loop {
        let tag = counter.fetch_add(1, Ordering::Relaxed);
        if tag != 0 {
            return tag; // tag 0 is reserved for D-messages
        }
    }
}

/// The one terminal reply the router substitutes when a [`Handler`]
/// returns `None` for a request — keeps "one T gets exactly one terminal
/// reply" true even when the handler itself misbehaves.
pub(crate) fn missing_reply_error() -> Body {
    Body::RError(RError {
        code: ErrorCode::Internal as i32,
        message: "handler produced no terminal reply to a request".into(),
        details: Vec::new(),
    })
}

impl Router {
    pub fn new() -> Self {
        let n = NEXT_ROUTER_DIR.fetch_add(1, Ordering::Relaxed);
        let bus_dir =
            std::env::temp_dir().join(format!("message-kit-{}-{}", std::process::id(), n));
        std::fs::create_dir_all(&bus_dir)
            .unwrap_or_else(|e| panic!("message-kit: failed to create bus dir {bus_dir:?}: {e}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&bus_dir, std::fs::Permissions::from_mode(0o700));
        }

        let (remote_alive_tx, _) = watch::channel(true);
        Self {
            inner: Arc::new(RouterInner {
                next_id: AtomicU64::new(0),
                handlers: Mutex::new(HashMap::new()),
                exposed: Mutex::new(HashSet::new()),
                bus_conns: Mutex::new(HashMap::new()),
                remote: RwLock::new(None),
                remote_alive: remote_alive_tx,
                pending: Mutex::new(HashMap::new()),
                remote_tag_ctr: AtomicU32::new(1),
                local_tag_ctr: AtomicU32::new(1),
                bus_dir,
            }),
        }
    }

    /// Register a [`Handler`], giving it its own local-bus socket. Returns
    /// an [`Endpoint`] handle — dropping it unregisters the handler, stops
    /// accepting new connections, shuts down every connection currently
    /// accepted on its socket (so a live peer observes a real EOF rather
    /// than silently hanging), and removes the socket file.
    pub fn register<H: Handler + 'static>(&self, handler: H) -> Endpoint {
        let id = EndpointId(self.inner.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let socket_path = self.inner.bus_dir.join(format!("{}.sock", id.0));
        let listener = UnixSeqpacketListener::bind(&socket_path).unwrap_or_else(|e| {
            panic!("message-kit: failed to bind local bus socket {socket_path:?}: {e}")
        });

        let handler: Arc<dyn Handler> = Arc::new(handler);
        let (liveness, alive_rx) = Liveness::new();
        self.inner
            .handlers
            .lock()
            .expect("handlers lock")
            .insert(id, (Arc::clone(&handler), alive_rx));

        let connections: ConnList = Arc::new(Mutex::new(Vec::new()));
        let task = tokio::spawn(accept_loop(listener, handler, Arc::clone(&connections)));

        Endpoint {
            id,
            socket_path,
            router: Arc::clone(&self.inner),
            liveness,
            task: task.abort_handle(),
            connections,
        }
    }

    /// Connect out, over the local bus, to another process's endpoint
    /// registered as `id` at `path` (its
    /// [`Endpoint::socket_path`]) — the client-side complement to
    /// [`Router::register`]. Once connected, `router.messenger(Address::
    /// Endpoint(id))` addresses it. Outbound-only (see the module doc).
    pub async fn dial_local(
        &self,
        id: EndpointId,
        path: impl AsRef<Path>,
    ) -> Result<(), MessageError> {
        let conn = UnixSeqpacket::connect(path.as_ref())
            .await
            .map_err(MessageError::Io)?;
        let conn = Arc::new(conn);
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let (liveness, alive_rx) = Liveness::new();

        let bus = BusConn {
            conn: Arc::clone(&conn),
            pending: Arc::clone(&pending),
            tag_ctr: Arc::new(AtomicU32::new(1)),
            alive: alive_rx,
        };
        self.inner
            .bus_conns
            .lock()
            .expect("bus_conns lock")
            .insert(id, bus);

        tokio::spawn(bus_read_loop(conn, pending, liveness));
        Ok(())
    }

    /// Set the single off-box transport provider. A second call replaces
    /// the previous provider (there is exactly one slot).
    pub fn set_remote_transport(&self, transport: Arc<dyn RemoteTransport>) {
        *self.inner.remote.write().expect("remote lock") = Some(transport);
    }

    /// Make `id` reachable from off-box via [`InboundSink::push`]'s
    /// target dispatch. No effect on on-box reachability, which is
    /// already gated by the kernel (`SO_PEERCRED` + filesystem
    /// permissions on the endpoint's own socket).
    pub fn expose_to_remote(&self, id: EndpointId) {
        self.inner.exposed.lock().expect("exposed lock").insert(id);
    }

    /// Revoke `id`'s off-box reachability. Idempotent.
    pub fn hide_from_remote(&self, id: EndpointId) {
        self.inner.exposed.lock().expect("exposed lock").remove(&id);
    }

    /// Resolve `addr` to a [`Messenger`]: this router's own registered
    /// handler if `addr` names one, else a dialed local-bus connection if
    /// one was established for it, else the configured
    /// [`RemoteTransport`].
    pub fn messenger(&self, addr: Address) -> Messenger {
        if let Address::Endpoint(id) = &addr {
            if let Some((handler, alive)) = self
                .inner
                .handlers
                .lock()
                .expect("handlers lock")
                .get(id)
                .cloned()
            {
                return Messenger::local(Arc::clone(&self.inner), *id, handler, alive);
            }
            if let Some(bus) = self
                .inner
                .bus_conns
                .lock()
                .expect("bus_conns lock")
                .get(id)
                .cloned()
            {
                return Messenger::bus(bus);
            }
        }
        Messenger::remote(Arc::clone(&self.inner), addr)
    }

    /// The inbound half of the [`RemoteTransport`] seam — feed it
    /// off-box-received, fully-framed `Envelope` bytes.
    pub fn remote_inbound(&self) -> InboundSink {
        InboundSink {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Drop for RouterInner {
    fn drop(&mut self) {
        // Best-effort: every `Endpoint` should already have removed its
        // own socket file on its own drop, but nothing enforces that
        // ordering, and a panicked/aborted endpoint task could leave one
        // behind. Either way, this only fires once every clone of the
        // `Router` handle is gone.
        let _ = std::fs::remove_dir_all(&self.bus_dir);
    }
}

impl RouterInner {
    pub(crate) fn remote_provider(&self) -> Option<Arc<dyn RemoteTransport>> {
        self.remote.read().expect("remote lock").clone()
    }

    pub(crate) fn mark_remote_dead(&self) {
        let _ = self.remote_alive.send(false);
    }

    pub(crate) fn remote_alive_rx(&self) -> watch::Receiver<bool> {
        self.remote_alive.subscribe()
    }

    pub(crate) fn alloc_remote_tag(&self) -> u32 {
        alloc_tag(&self.remote_tag_ctr)
    }

    pub(crate) fn alloc_local_tag(&self) -> u32 {
        alloc_tag(&self.local_tag_ctr)
    }

    pub(crate) fn register_pending(&self, tag: u32, tx: oneshot::Sender<Body>) {
        self.pending.lock().expect("pending lock").insert(tag, tx);
    }

    pub(crate) fn take_pending(&self, tag: u32) -> Option<oneshot::Sender<Body>> {
        self.pending.lock().expect("pending lock").remove(&tag)
    }
}

/// Every connection currently accepted on one endpoint's local-bus socket,
/// held weakly so [`Endpoint::drop`] can shut each one down (forcing a real
/// EOF on the peer) without keeping them alive itself.
type ConnList = Arc<Mutex<Vec<std::sync::Weak<UnixSeqpacket>>>>;

/// An RAII handle to one registered [`Handler`]. Dropping it unregisters
/// the handler, stops accepting new local-bus connections, shuts down
/// every connection currently accepted on its socket, and removes the
/// socket file.
pub struct Endpoint {
    id: EndpointId,
    socket_path: PathBuf,
    router: Arc<RouterInner>,
    liveness: Liveness,
    task: tokio::task::AbortHandle,
    connections: ConnList,
}

impl Endpoint {
    pub fn id(&self) -> EndpointId {
        self.id
    }

    /// The local-bus `SOCK_SEQPACKET` path this endpoint listens on.
    /// Share this (and the `EndpointId`) out of band with another process
    /// that needs to reach it via [`Router::dial_local`].
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl std::ops::Drop for Endpoint {
    fn drop(&mut self) {
        self.task.abort();
        self.liveness.kill();
        self.router
            .handlers
            .lock()
            .expect("handlers lock")
            .remove(&self.id);
        self.router
            .exposed
            .lock()
            .expect("exposed lock")
            .remove(&self.id);
        for weak in self.connections.lock().expect("connections lock").drain(..) {
            if let Some(conn) = weak.upgrade() {
                let _ = conn.shutdown(std::net::Shutdown::Both);
            }
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

/// The inbound half of the [`RemoteTransport`] seam
/// ([`Router::remote_inbound`]).
pub struct InboundSink {
    inner: Arc<RouterInner>,
}

impl InboundSink {
    /// Feed one off-box-received, fully-framed `Envelope` into the router,
    /// addressed at `target`.
    ///
    /// The interface spec fixes `Router::remote_inbound() -> InboundSink`
    /// but doesn't specify `InboundSink`'s own method shape — and a bare
    /// `Envelope` carries no destination field (just `tag` + `body`), so
    /// something has to supply the address. The design here: the
    /// `RemoteTransport` provider already has to track, out of band,
    /// which local endpoint a given off-box session/topic maps to (that
    /// bookkeeping is the provider's job, same as "crossing the box
    /// reframes the same bytes; never re-encodes" implies for the
    /// envelope itself) — so it passes `target` alongside the frame here.
    ///
    /// Dispatch order:
    /// 1. If `frame`'s tag correlates to an outstanding
    ///    `Messenger::request` *this router* issued through the
    ///    `RemoteTransport`, resolves that pending call — regardless of
    ///    `target`, and regardless of whether the reply is an `R*` or an
    ///    `RError` (both terminal). A reply to our own request isn't
    ///    "addressed at an endpoint"; it continues a call we made.
    /// 2. A `DSessionRevoked` push (arm 105) is intercepted rather than
    ///    forwarded: marks the remote transport dead and fires every
    ///    remote-target `Messenger`'s [`DeathNotification`].
    /// 3. Otherwise this is a fresh, remote-originated `T*`/`D*` aimed at
    ///    `target`. **The capability gate**: if `target` hasn't been
    ///    `expose_to_remote`'d, returns `MessageError::NotExposed`
    ///    without ever touching the handler — no ambient authority. If
    ///    exposed, dispatches to `target`'s handler with `Origin::Remote`;
    ///    for a `T*` (tag != 0), encodes the handler's reply (or the
    ///    router's own `RError` if the handler returned `None`) and sends
    ///    it back out via the configured `RemoteTransport`.
    pub async fn push(&self, target: EndpointId, frame: Bytes) -> Result<(), MessageError> {
        let envelope = decode(&frame, MAX_ENVELOPE_BYTES)?;
        let Some(body) = envelope.body else {
            return Err(MessageError::Decode("empty envelope body".into()));
        };

        if envelope.tag != 0 {
            if let Some(tx) = self.inner.take_pending(envelope.tag) {
                let _ = tx.send(body);
                return Ok(());
            }
        }

        if matches!(body, Body::DSessionRevoked(_)) {
            self.inner.mark_remote_dead();
            return Ok(());
        }

        if !self
            .inner
            .exposed
            .lock()
            .expect("exposed lock")
            .contains(&target)
        {
            return Err(MessageError::NotExposed);
        }

        let handler = self
            .inner
            .handlers
            .lock()
            .expect("handlers lock")
            .get(&target)
            .map(|(handler, _)| Arc::clone(handler));
        let Some(handler) = handler else {
            return Err(MessageError::NoRoute(target.to_string()));
        };

        let tag = envelope.tag;
        let is_request = body.kind() == Kind::Request;
        let reply = handler
            .handle(
                Envelope {
                    tag,
                    body: Some(body),
                },
                Origin::Remote,
            )
            .await;

        if is_request {
            let reply_body = reply.unwrap_or_else(missing_reply_error);
            let out = Envelope {
                tag,
                body: Some(reply_body),
            };
            let bytes = encode(&out)?;
            let remote = self.inner.remote_provider().ok_or_else(|| {
                MessageError::NoRoute("no RemoteTransport configured to send reply".into())
            })?;
            remote.send(&Address::Endpoint(target), bytes).await?;
        }
        Ok(())
    }
}

/// Accept loop for one registered endpoint's local-bus socket — spawned
/// once by [`Router::register`], aborted when its [`Endpoint`] drops (which
/// also shuts down every connection recorded in `connections`).
async fn accept_loop(
    mut listener: UnixSeqpacketListener,
    handler: Arc<dyn Handler>,
    connections: ConnList,
) {
    loop {
        match listener.accept().await {
            Ok(conn) => {
                let conn = Arc::new(conn);
                connections
                    .lock()
                    .expect("connections lock")
                    .push(Arc::downgrade(&conn));
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    serve_accepted(conn, handler).await;
                });
            }
            Err(error) => {
                tracing::warn!(%error, "message-kit: local bus accept failed; stopping listener");
                break;
            }
        }
    }
}

/// Serve one accepted local-bus connection: resolve `Origin::Local` from
/// `SO_PEERCRED`, then dispatch every inbound `Envelope` to `handler`,
/// replying on the same tag for a `T*` request. Ends on EOF, a
/// transport/decode error, or the endpoint's `Drop` shutting the
/// connection down.
async fn serve_accepted(conn: Arc<UnixSeqpacket>, handler: Arc<dyn Handler>) {
    let origin = match conn.peer_cred() {
        Ok(cred) => Origin::Local {
            uid: cred.uid(),
            pid: cred.pid(),
        },
        Err(error) => {
            tracing::warn!(%error, "message-kit: SO_PEERCRED failed; dropping connection");
            return;
        }
    };

    let mut buf = vec![0u8; MAX_ENVELOPE_BYTES];
    loop {
        let info = match conn.recv(&mut buf).await {
            Ok(info) => info,
            Err(error) => {
                tracing::debug!(%error, "message-kit: local bus connection error");
                break;
            }
        };
        let n = info.bytes_read();
        if n == 0 {
            break; // orderly peer shutdown — EOF.
        }

        let envelope = match decode(&buf[..n], MAX_ENVELOPE_BYTES) {
            Ok(envelope) => envelope,
            Err(error) => {
                tracing::warn!(%error, "message-kit: malformed envelope on local bus; closing");
                break;
            }
        };
        let tag = envelope.tag;
        let is_request = envelope
            .body
            .as_ref()
            .map(|b| b.kind() == Kind::Request)
            .unwrap_or(false);

        let reply = handler.handle(envelope, origin).await;

        if is_request {
            let body = reply.unwrap_or_else(missing_reply_error);
            let out = Envelope {
                tag,
                body: Some(body),
            };
            match encode(&out) {
                Ok(bytes) => {
                    if conn.send(&bytes).await.is_err() {
                        break;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "message-kit: failed to encode reply");
                    break;
                }
            }
        }
        // A Delivery's reply (if any) is ignored — deliveries never
        // expect one.
    }
}

/// Read loop for a [`Router::dial_local`] connection: correlates every
/// inbound frame by tag against `pending`, fires `liveness.kill()` on EOF
/// or error.
async fn bus_read_loop(
    conn: Arc<UnixSeqpacket>,
    pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Body>>>>,
    liveness: Liveness,
) {
    let mut buf = vec![0u8; MAX_ENVELOPE_BYTES];
    loop {
        let info = match conn.recv(&mut buf).await {
            Ok(info) if info.bytes_read() > 0 => info,
            _ => break, // EOF or error.
        };
        let envelope = match decode(&buf[..info.bytes_read()], MAX_ENVELOPE_BYTES) {
            Ok(envelope) => envelope,
            Err(error) => {
                tracing::warn!(%error, "message-kit: malformed envelope on dialed connection");
                continue;
            }
        };
        let Some(body) = envelope.body else { continue };
        if let Some(tx) = pending.lock().expect("pending lock").remove(&envelope.tag) {
            let _ = tx.send(body);
        } else {
            tracing::debug!(
                tag = envelope.tag,
                "message-kit: unsolicited frame on a dial_local connection; dropped \
                 (dial_local is outbound-only in this slice)"
            );
        }
    }
    liveness.kill();
}

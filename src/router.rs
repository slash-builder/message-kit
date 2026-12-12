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
//! it out of the code (revised per the messaging-architect's review
//! #pullrequestreview-5030586439, §1a/§1b/§1d):
//!
//! - [`Router::register`] gives a [`Handler`] its own dedicated
//!   `SOCK_SEQPACKET` listening socket (path exposed via
//!   [`Endpoint::socket_path`]), bound under a per-`Router` runtime
//!   directory (created lazily, on first `register`, so `Router::new`
//!   stays infallible). Connecting to that socket — from *any* local
//!   process, including a raw client with no `Router` of its own —
//!   reaches that one `Handler`, with `Origin::Local` resolved from
//!   `SO_PEERCRED`. This is message-kit's realization of "a local
//!   `AF_UNIX SOCK_SEQPACKET` bus": one addressable checkpoint per
//!   registered endpoint, gated only by filesystem permissions plus the
//!   kernel-verified peer credential — deliberately *not* gated by
//!   `expose_to_remote` (that gate is about off-box reachability; an
//!   on-box peer is already vouched for). **§1a — affirmed, unchanged.**
//!   Every connection *accepted* on that socket is itself allocated an
//!   [`EndpointId`] and registered in `bus_conns`, exactly as a dialed
//!   connection is — see "A connection is addressable from both ends"
//!   below.
//! - [`Router::dial_local`] is the client-side complement: given another
//!   process's socket path (shared out of band — this crate does not
//!   specify or implement discovery) and a [`Handler`] for whatever that
//!   peer might push back, connects out, **allocates and returns a fresh
//!   [`EndpointId`] from this router's own counter** (never a
//!   caller-supplied id — see below), and registers the resulting
//!   connection so `Router::messenger(Address::Endpoint(id))` addresses
//!   it going forward. The connection is **bidirectional**: the same
//!   `SOCK_SEQPACKET` fd both carries our outbound requests/deliveries and
//!   the peer's inbound requests/deliveries to the handler we supplied.
//!   The accept side's and the dial side's connection handling are one
//!   shared loop ([`run_bus_connection`], replacing the old
//!   `serve_accepted`/`bus_read_loop` split), used by both directions of
//!   both sides. **§1b — the two changes the review required:**
//!   - *(i)* The old signature, `dial_local(id: EndpointId, path)`, let
//!     the caller choose the peer's id — but `EndpointId` is allocated
//!     from a **per-`Router`** counter, so two independent processes each
//!     mint `EndpointId(1)` for their own first-registered endpoint.
//!     Since [`Router::messenger`] checks this router's own `handlers`
//!     map before its `bus_conns` map, a process dialing a peer with an
//!     id that happened to collide with its *own* endpoint id would
//!     silently be routed to itself — no error, wrong destination. Fixed
//!     by never accepting a caller-supplied id at all.
//!   - *(ii)* An outbound-only connection cannot carry the protocol's
//!     canonical multi-step pattern (`TPairClaim` now, `DPairResult`
//!     later on tag 0) back to the dialer — there was nowhere local for
//!     that later `D*` to land. Fixed by making the connection
//!     bidirectional and giving the dial side a handler, exactly as the
//!     accept side already has one.
//! - `Address::Endpoint(id)` not known to either this router's own
//!   registry or a dialed connection is a **caller bug** (a stale or
//!   typo'd id), never assumed off-box: it resolves to
//!   [`crate::error::MessageError::NoRoute`]. `Address::Topic(_)` always
//!   routes through the configured [`RemoteTransport`], because
//!   message-kit keeps no local topic registry — a route-table fact, not
//!   a property of the variant. **§1d — ruling, not a scoping choice**:
//!   an opaque per-process integer can never meaningfully name an
//!   off-box object, so falling through to the remote transport would
//!   turn a local programming error into a silent off-box send.
//!
//! `expose_to_remote`/`hide_from_remote` gates [`InboundSink::push`]'s
//! target dispatch — the one place an *off-box* peer can reach into this
//! process's registered handlers. See that method's doc for exactly how
//! `push` carries an address at all, since `Envelope` itself has none, and
//! for the corrected `push` contract (§1c).
//!
//! ## A connection is addressable from both ends
//!
//! Ruled by the messaging-architect, 2026-08-26
//! (`dlockamy/vault: wiki/questions/message-kit-server-originate-to-peer.md`,
//! Option B). Before that ruling, [`accept_loop`] minted a `pending` map
//! and handed it to [`run_bus_connection`] but **never registered the
//! accepted connection in `bus_conns`** — so no [`EndpointId`] named it,
//! [`Router::messenger`] could never address it, and a registered
//! [`Handler`] could do exactly one thing: return one terminal reply,
//! inline, from `handle()`. It could not send the protocol's canonical
//! later-`D*` (`DPairResult` on tag 0), nor originate a `T*` of its own.
//! The accept side's `pending` map was, by construction, dead code.
//!
//! Now: **[`RouterInner::adopt_connection`] is the one function both sides
//! call.** [`Router::dial_local`] calls it with the socket it connected
//! out on; [`accept_loop`] calls it with the socket it accepted. It mints
//! an [`EndpointId`] from the same counter [`Router::register`] uses,
//! builds one [`BusConn`], inserts it into the one `bus_conns` map, and
//! spawns the one [`run_bus_connection`] loop. There is no accept-side
//! shape and no dial-side shape; there is a connection.
//!
//! A handler learns its peer's id from
//! [`crate::origin::Origin::Local`]'s `peer` field, which is `Some(id)`
//! for anything that arrived over a real connection and `None` for
//! in-process dispatch. `Origin` stays a `Copy` value type — an
//! `EndpointId` is an address, not a resource — so the id outlives the
//! `handle()` call that carried it, which is the whole point: the pairing
//! flow sends its `DPairResult` when the approving device acts, long after
//! the claim's `R*` was returned.
//!
//! ### Tag namespaces are per-connection **per direction**
//!
//! A consequence that only becomes reachable once both ends can originate,
//! and which is load-bearing enough to state as wire semantics rather than
//! leave as an implementation note: **each side of a connection allocates
//! tags from its own counter, so the same integer names two unrelated
//! exchanges at once.** Both counters start at 1; a server's outstanding
//! `T*` at tag 1 and a client's `T*` at tag 1 are different messages.
//!
//! The direction is already carried, unambiguously, by the grammar — no
//! wire field is needed and none is added:
//!
//! - an inbound `R*`/`RError` (`is_terminal_reply()`) is a reply to
//!   something **we** originated, so its tag is in **our** namespace and is
//!   correlated against `pending`;
//! - an inbound `T*`/`D*` was originated by the **peer**, so its tag is in
//!   the **peer's** namespace and is **never** matched against `pending` —
//!   it is dispatched to the handler and, for a `T*`, answered on that tag.
//!
//! Consulting `pending` before classifying (which is what this code did
//! before the ruling) makes a peer's legitimate `T*` collide with our own
//! outstanding request and get silently dropped — breaking "one T receives
//! exactly one terminal response" for a blameless peer. Classifying first
//! also *strengthens* review §1c(ii)/§A3: only a terminal body can ever
//! resolve a pending tag, so a peer still cannot answer a `TPing` with a
//! `TPing`.
//!
//! ### Connection lifetime (F8)
//!
//! `bus_conns` used to be insert-only. Now the single
//! [`run_bus_connection`] loop evicts its own entry when it ends — EOF,
//! transport error, or a deliberate [`Router::disconnect`] — so both sides
//! reclaim through one code path, and an address to a dead connection
//! becomes [`MessageError::NoRoute`] rather than a live-looking handle
//! whose every `send` fails. [`Endpoint::drop`] additionally evicts its own
//! accepted connections synchronously, so a dropped endpoint is
//! immediately unaddressable rather than eventually so.
//!
//! [`Router::dial_local`] deliberately still returns a bare
//! [`EndpointId`], not an RAII handle. An *accepted* connection has no
//! caller to hold such a handle, so making the dialed side a droppable
//! resource would reintroduce exactly the accept/dial asymmetry this
//! design exists to remove — and an `EndpointId` must stay `Copy` to live
//! in `Origin`. A connection's lifetime belongs to the peer relationship
//! (EOF), not to a local handle. Deliberate close is
//! [`Router::disconnect`], which works identically on both sides.
//!
//! ## The T/R/D grammar is enforced here, not just documented
//!
//! Per the messaging-architect's review (§1e), the router enforces the
//! interface spec's §1 biconditional — `tag == 0 ⟺ Kind::Delivery` — on
//! every path that crosses a trust boundary: the local mailbox dispatch,
//! [`run_bus_connection`] (both directions of both accepted and dialed
//! local-bus connections), and [`InboundSink::push`]. A grammar violation
//! on a `tag != 0` frame gets exactly one `RError(MALFORMED_ENVELOPE)`
//! back on the offending tag; on `tag == 0` it is logged and dropped —
//! never a synthesized reply on tag 0. [`Messenger::deliver`] and
//! [`Messenger::request`] additionally reject a mismatched body *before*
//! it ever reaches a socket or the local mailbox (see `src/messenger.rs`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
#[cfg(unix)]
use std::sync::Weak;
use std::sync::{Arc, Mutex, RwLock};

use bytes::Bytes;
use tokio::sync::{mpsc, oneshot, watch};

use crate::address::{Address, EndpointId};
use crate::codec::{decode, encode, MAX_ENVELOPE_BYTES};
use crate::envelope::{Body, Envelope, ErrorCode, Kind, RError};
use crate::error::MessageError;
use crate::handler::Handler;
use crate::lifecycle::Liveness;
#[cfg(unix)]
use crate::local_bus::{Listener, Socket};
use crate::messenger::Messenger;
use crate::origin::Origin;
use crate::transport::RemoteTransport;

static NEXT_ROUTER_DIR: AtomicU64 = AtomicU64::new(0);

/// The registry, capability gate, and local bus for one process.
///
/// Cheap to clone (an `Arc` handle to shared state) — clone freely to share
/// one `Router` across tasks.
#[derive(Clone)]
pub struct Router {
    pub(crate) inner: Arc<RouterInner>,
}

/// A registered handler as seen by the router itself: the [`LocalConn`]
/// used to reach it from an in-process [`Messenger`] (mailbox + its own
/// pending map, §1f), and a direct handle to the [`Handler`] used by
/// [`InboundSink::push`] for remote-originated dispatch. `push` calls the
/// handler directly rather than through the mailbox: it already runs on
/// whatever task the `RemoteTransport` provider drives it from, never on
/// an in-process caller's own task, so it doesn't have the
/// `Messenger::deliver`/`request` synchronous-cross-context problem §1f
/// exists to fix — routing it through the mailbox too would only add a
/// tag-namespace collision risk between locally-originated and
/// remote-originated pending correlation for no benefit.
type HandlerEntry = (LocalConn, Arc<dyn Handler>);

pub(crate) struct RouterInner {
    // Read only by `next_endpoint_id`, which is itself only called from
    // `Router::register`'s and `RouterInner::adopt_connection`'s real
    // (`cfg(unix)`) bodies outside of `#[cfg(test)]`.
    #[cfg_attr(not(unix), allow(dead_code))]
    next_id: AtomicU64,
    handlers: Mutex<HashMap<EndpointId, HandlerEntry>>,
    exposed: Mutex<HashSet<EndpointId>>,
    #[cfg(unix)]
    bus_conns: Mutex<HashMap<EndpointId, BusConn>>,
    remote: RwLock<Option<Arc<dyn RemoteTransport>>>,
    /// Generation-isolated remote liveness source: `mark_remote_dead` sends
    /// `false` on the current sender (permanently firing every
    /// `DeathNotification` issued in that generation); `mark_remote_alive` /
    /// `set_remote_transport` replaces a dead sender with a fresh
    /// `watch::channel(true)` rather than flipping `false -> true` in place.
    remote_alive: Mutex<watch::Sender<bool>>,
    /// Pending `Messenger::request` calls routed through `RemoteTransport`,
    /// keyed by tag, resolved by `InboundSink::push` when the correlated
    /// reply arrives. Deliberately **not** shared with any local-dispatch
    /// or bus-connection pending map (each of those has its own, below) —
    /// `remote_tag_ctr` and a per-endpoint/per-connection counter both
    /// start from 1 independently, so sharing one `HashMap<u32, _>` across
    /// namespaces would let a local tag and a remote tag collide and
    /// resolve each other's caller. Keeping the namespaces disjoint is
    /// what actually makes tag correlation safe, not just convenient.
    pending: Mutex<HashMap<u32, oneshot::Sender<Body>>>,
    remote_tag_ctr: AtomicU32,
    bus_dir: PathBuf,
}

/// A local-bus connection — either accepted via [`Router::register`]'s
/// listener or dialed via [`Router::dial_local`]. The two are symmetric,
/// and since the server-originate-to-peer ruling that symmetry is
/// structural rather than merely described: both are created by the one
/// [`RouterInner::adopt_connection`], both live in the one `bus_conns`
/// map under an id from the one counter, both are read and served by the
/// one [`run_bus_connection`] loop, both carry a `pending` map for
/// requests *this* side originated over the connection, and both carry a
/// `Handler` for requests/deliveries the *peer* originates. Cloneable
/// handle to shared state; the actual socket is owned by one
/// [`run_bus_connection`] task.
#[cfg(unix)]
#[derive(Clone)]
pub(crate) struct BusConn {
    pub(crate) conn: Arc<Socket>,
    pub(crate) pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Body>>>>,
    tag_ctr: Arc<AtomicU32>,
    pub(crate) alive: watch::Receiver<bool>,
}

#[cfg(unix)]
impl BusConn {
    pub(crate) fn alloc_tag(&self) -> u32 {
        alloc_tag(&self.tag_ctr)
    }
}

/// A registered handler's local-dispatch mailbox — the in-process
/// equivalent of a [`BusConn`], per the messaging-architect's review
/// (§1f). `Messenger::deliver`/`request` enqueue onto `mailbox` rather
/// than calling the handler inline on the caller's task; a dedicated
/// dispatch task ([`local_dispatch_loop`]) drains it and runs the
/// handler, resolving `pending` for a `T*` exactly as a real connection
/// would. This is what makes the local path's ordering guarantee
/// "per-sender FIFO" rather than "synchronous with the caller" — the same
/// guarantee the bus and remote paths give, not a stronger one callers
/// should rely on.
#[derive(Clone)]
pub(crate) struct LocalConn {
    pub(crate) mailbox: mpsc::UnboundedSender<Envelope>,
    pub(crate) pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Body>>>>,
    tag_ctr: Arc<AtomicU32>,
    pub(crate) alive: watch::Receiver<bool>,
}

impl LocalConn {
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

/// The terminal `RError` the router synthesizes for a tag/kind grammar
/// violation on a `tag != 0` frame it received (messaging-architect
/// review §1e). `RError` classifies as `Kind::Error`, which is itself
/// only legal at `tag != 0` — never fabricated as a reply to a `tag == 0`
/// frame, which is logged and dropped instead.
pub(crate) fn malformed_envelope_error() -> Body {
    Body::RError(RError {
        code: ErrorCode::MalformedEnvelope as i32,
        message: "tag/kind grammar violation: tag == 0 must be a Delivery, tag != 0 must not be"
            .into(),
        details: Vec::new(),
    })
}

/// The single wire code for "this box will not route to that target" —
/// used identically by both the `NotExposed` and `NoRoute` synthesis
/// paths in [`endpoint_unreachable_error`], so the two paths cannot drift
/// apart and the swap below is a one-line change.
///
/// Stopgap per the data-architect's ruling
/// (dlockamy/vault:
/// wiki/decisions/errorcode-endpoint-unreachable-ruling-2026-08-26.md;
/// also posted at
/// https://github.com/slash-builder/message-kit/pull/2#issuecomment-5425727470):
/// `ErrorCode::Internal` (the messaging-architect review's original
/// stopgap suggestion) is overruled — `Internal` means "hub-side bug;
/// report to ops," and this path is a routine, expected event any
/// unauthenticated remote peer can trigger, so routing it there corrupts
/// ops alerting and hands a prober a free error-budget amplifier.
/// `TemporarilyUnavailable` is semantically wrong too (it implies
/// transience) but operationally benign — inside the base emit band,
/// triggers bounded client backoff rather than a false outage signal.
///
/// TODO(QR): swap for `ErrorCode::EndpointUnreachable` (value 14) once it
/// lands in the canonical schema. The vocabulary ruling itself is
/// **done** (ratified 2026-08-26) — what's pending is the v1 tag /
/// canonical-schema resolution: the canonical schema must add the value
/// first (message-kit is a conforming implementation, not the schema
/// owner, per ADR-0002), then `fabric-kit`/`hub` re-vendor, then this repo
/// re-vendors and bumps `proto/VENDORED.md`. Only this line changes when
/// that lands.
///
/// **Canonical home moved 2026-08-22**: it is `slash-builder/hearth`
/// `proto/quickring/v1/quickring.proto`, not `quickring/quickring.me` —
/// that repo's `main` no longer has a `proto/` directory at all. Verified
/// against canonical `935712a` during the 2026-08-28 re-vendor: the
/// `ErrorCode` enum's Protocol band is still `10..=13`, so 14 is free and
/// this stopgap is still live.
const UNROUTABLE_TARGET_CODE: ErrorCode = ErrorCode::TemporarilyUnavailable;

/// The terminal `RError` the router synthesizes for a `T*` aimed at an
/// endpoint id that is either not exposed to remote or not registered at
/// all — deliberately **one** code for both cases (messaging-architect
/// review §1c(iii); vocabulary ratified by data-architect, see
/// [`UNROUTABLE_TARGET_CODE`]), so an off-box peer can never use the
/// specific code returned to enumerate which local endpoints exist
/// versus which are merely hidden.
pub(crate) fn endpoint_unreachable_error() -> Body {
    Body::RError(RError {
        code: UNROUTABLE_TARGET_CODE as i32,
        message: "endpoint not reachable".into(),
        details: Vec::new(),
    })
}

impl Router {
    /// Infallible and does no I/O: the local-bus runtime directory's path
    /// is computed here but not created until the first
    /// [`Router::register`] call (messaging-architect review §1.9 / "no
    /// panics on ordinary I/O"). `Default` is therefore always valid.
    pub fn new() -> Self {
        let n = NEXT_ROUTER_DIR.fetch_add(1, Ordering::Relaxed);
        let bus_dir =
            std::env::temp_dir().join(format!("message-kit-{}-{}", std::process::id(), n));

        let (remote_alive_tx, _) = watch::channel(true);
        Self {
            inner: Arc::new(RouterInner {
                next_id: AtomicU64::new(0),
                handlers: Mutex::new(HashMap::new()),
                exposed: Mutex::new(HashSet::new()),
                #[cfg(unix)]
                bus_conns: Mutex::new(HashMap::new()),
                remote: RwLock::new(None),
                remote_alive: Mutex::new(remote_alive_tx),
                pending: Mutex::new(HashMap::new()),
                remote_tag_ctr: AtomicU32::new(1),
                bus_dir,
            }),
        }
    }

    /// Register a [`Handler`], giving it its own local-bus socket and a
    /// dedicated dispatch mailbox (messaging-architect review §1f).
    /// Returns an [`Endpoint`] handle — dropping it unregisters the
    /// handler, stops accepting new connections, shuts down every
    /// connection currently accepted on its socket (so a live peer
    /// observes a real EOF rather than silently hanging), and removes the
    /// socket file.
    ///
    /// Fallible: the local-bus runtime directory is created (idempotently)
    /// on demand here rather than in [`Router::new`], and binding the
    /// listening socket can fail (e.g. an `AF_UNIX` path over ~108 bytes,
    /// or a directory that isn't writable). Neither failure panics — a
    /// base OS component cannot panic because a directory wasn't writable
    /// (messaging-architect review, "no panics on ordinary I/O",
    /// deliberately amending the interface spec's §3 at review time).
    #[cfg(unix)]
    pub fn register<H: Handler + 'static>(&self, handler: H) -> Result<Endpoint, MessageError> {
        std::fs::create_dir_all(&self.inner.bus_dir).map_err(MessageError::Io)?;
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.inner.bus_dir, std::fs::Permissions::from_mode(0o700))
                .map_err(MessageError::Io)?;
        }

        let id = self.inner.next_endpoint_id();
        let socket_path = self.inner.bus_dir.join(format!("{}.sock", id.0));
        let listener = Listener::bind(&socket_path).map_err(MessageError::Io)?;

        let handler: Arc<dyn Handler> = Arc::new(handler);
        let (liveness, alive_rx) = Liveness::new();
        let (mailbox_tx, mailbox_rx) = mpsc::unbounded_channel::<Envelope>();
        let local_pending = Arc::new(Mutex::new(HashMap::new()));

        let local_conn = LocalConn {
            mailbox: mailbox_tx,
            pending: Arc::clone(&local_pending),
            tag_ctr: Arc::new(AtomicU32::new(1)),
            alive: alive_rx,
        };
        self.inner
            .handlers
            .lock()
            .expect("handlers lock")
            .insert(id, (local_conn, Arc::clone(&handler)));

        let dispatch_task = tokio::spawn(local_dispatch_loop(
            Arc::clone(&handler),
            mailbox_rx,
            local_pending,
        ));

        let connections: ConnList = Arc::new(Mutex::new(Vec::new()));
        let accept_task = tokio::spawn(accept_loop(
            listener,
            handler,
            Arc::clone(&connections),
            Arc::downgrade(&self.inner),
        ));

        Ok(Endpoint {
            id,
            socket_path,
            router: Arc::clone(&self.inner),
            liveness,
            accept_task: accept_task.abort_handle(),
            dispatch_task: dispatch_task.abort_handle(),
            connections,
        })
    }

    /// **This platform cannot run a local `AF_UNIX` bus** (requires Unix).
    /// Same signature as the real implementation, failing immediately and
    /// honestly rather than attempting an unsupported syscall.
    #[cfg(not(unix))]
    pub fn register<H: Handler + 'static>(&self, _handler: H) -> Result<Endpoint, MessageError> {
        Err(MessageError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "local AF_UNIX bus is not available on this platform (requires Unix); \
             only in-process Messenger dispatch and RemoteTransport are usable here",
        )))
    }

    /// Connect out, over the local bus, to another process's endpoint
    /// listening at `path` (its [`Endpoint::socket_path`], shared out of
    /// band) — the client-side complement to [`Router::register`]. `path`
    /// alone identifies the peer; its `EndpointId` in *its own* `Router`
    /// is never meaningful here (see the module doc, §1b). Returns a
    /// fresh [`EndpointId`], allocated from this router's own counter —
    /// the same one [`Router::register`] uses — so the endpoint namespace
    /// has no cross-process collisions by construction. Once connected,
    /// `router.messenger(Address::Endpoint(id))` (`id` being the
    /// **returned** id, not anything from the peer) addresses it.
    ///
    /// The connection is bidirectional: `handler` receives whatever the
    /// peer sends us that isn't itself a reply to a request we made over
    /// this connection (a fresh `T*`/`D*` from the peer) — the same shape
    /// [`Router::register`]'s handler receives on the accept side. A
    /// caller with nothing to serve over this connection passes a
    /// [`Handler`] that always returns `None`; that is an honest three
    /// lines, not a hole this API papers over with an `Option`.
    ///
    /// Returns a bare `EndpointId` rather than an RAII handle, deliberately
    /// — see the module doc's "Connection lifetime (F8)". The entry is
    /// evicted from the route table when the connection dies; close one
    /// early with [`Router::disconnect`].
    #[cfg(unix)]
    pub async fn dial_local<H: Handler + 'static>(
        &self,
        path: impl AsRef<Path>,
        handler: H,
    ) -> Result<EndpointId, MessageError> {
        let conn = Socket::connect(path.as_ref())
            .await
            .map_err(MessageError::Io)?;
        Ok(self
            .inner
            .adopt_connection(Arc::new(conn), Arc::new(handler)))
    }

    /// **This platform cannot run a local `AF_UNIX` bus** — see
    /// [`Router::register`]'s `cfg(not(unix))` fallback. Same signature as the
    /// real implementation.
    #[cfg(not(unix))]
    pub async fn dial_local<H: Handler + 'static>(
        &self,
        _path: impl AsRef<Path>,
        _handler: H,
    ) -> Result<EndpointId, MessageError> {
        Err(MessageError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "local AF_UNIX bus is not available on this platform (requires Unix); \
             only in-process Messenger dispatch and RemoteTransport are usable here",
        )))
    }

    /// Close a local-bus connection this router knows by `id` — whether it
    /// was dialed out by [`Router::dial_local`] or accepted on a registered
    /// [`Endpoint`]'s socket. Removes it from the route table immediately
    /// (so `messenger(Address::Endpoint(id))` is [`MessageError::NoRoute`]
    /// from here on) and shuts the socket down, which gives the peer a real
    /// EOF and fires this side's [`crate::lifecycle::DeathNotification`].
    ///
    /// Returns `true` if `id` named a live connection, `false` if it named
    /// nothing (an already-dead connection, a registered endpoint — use
    /// `drop(endpoint)` for those — or an unknown id). Idempotent.
    ///
    /// The deliberate-close counterpart to death-eviction, and the reason
    /// `dial_local` does not need to return a droppable handle: it works
    /// identically on both ends of a connection, which an RAII handle
    /// could not (an accepted connection has no caller to hold one).
    #[cfg(unix)]
    pub fn disconnect(&self, id: EndpointId) -> bool {
        let removed = self
            .inner
            .bus_conns
            .lock()
            .expect("bus_conns lock")
            .remove(&id);
        match removed {
            Some(bus) => {
                let _ = bus.conn.shutdown(std::net::Shutdown::Both);
                true
            }
            None => false,
        }
    }

    /// No local-bus connection can exist on this platform (see
    /// [`Router::register`]'s `cfg(not(unix))` fallback), so `id` never
    /// names one — always `false`, never a panic.
    #[cfg(not(unix))]
    pub fn disconnect(&self, _id: EndpointId) -> bool {
        false
    }

    /// Set the single off-box transport provider. A second call replaces
    /// the previous provider (there is exactly one slot).
    ///
    /// If the previous remote generation had died (`DSessionRevoked` or
    /// `!is_ready()`), this starts a fresh live remote generation so new
    /// [`Messenger::watch`] calls observe a live transport while any prior
    /// [`crate::lifecycle::DeathNotification`] stays permanently dead.
    pub fn set_remote_transport(&self, transport: Arc<dyn RemoteTransport>) {
        *self.inner.remote.write().expect("remote lock") = Some(transport);
        self.inner.mark_remote_alive();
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

    /// Resolve `addr` to a [`Messenger`].
    ///
    /// For `Address::Endpoint(id)`: this router's own registered handler
    /// if `id` names one, else a dialed local-bus connection if one was
    /// established for it, else [`MessageError::NoRoute`] — **never** a
    /// fall-through to [`RemoteTransport`] (messaging-architect review
    /// §1d; see the module doc). For `Address::Topic(_)`: always the
    /// configured [`RemoteTransport`], since message-kit keeps no local
    /// topic registry.
    pub fn messenger(&self, addr: Address) -> Messenger {
        match &addr {
            Address::Endpoint(id) => {
                if let Some((local, _handler)) = self
                    .inner
                    .handlers
                    .lock()
                    .expect("handlers lock")
                    .get(id)
                    .cloned()
                {
                    return Messenger::local(local);
                }
                #[cfg(unix)]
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
                Messenger::no_route(id.to_string())
            }
            Address::Topic(_) => Messenger::remote(Arc::clone(&self.inner), addr),
        }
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
        // `Router` handle is gone. Also a no-op if `register` was never
        // called (the directory may not exist at all).
        let _ = std::fs::remove_dir_all(&self.bus_dir);
    }
}

impl RouterInner {
    /// Allocate a fresh [`EndpointId`] from this router's single
    /// process-local counter — the *only* place an `EndpointId` is
    /// minted, shared by [`Router::register`] and [`Router::dial_local`]
    /// so the namespace has no collisions by construction
    /// (messaging-architect review §1b(i)).
    ///
    /// Outside `#[cfg(test)]`, only called from `Router::register`'s and
    /// `RouterInner::adopt_connection`'s real (`cfg(unix)`) bodies.
    #[cfg_attr(not(unix), allow(dead_code))]
    fn next_endpoint_id(&self) -> EndpointId {
        EndpointId(self.next_id.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// Take ownership of one established local-bus socket — **the single
    /// place a `BusConn` is ever created**, called identically by
    /// [`Router::dial_local`] (a socket we connected out on) and by
    /// [`accept_loop`] (a socket we accepted). Mints an [`EndpointId`] from
    /// the same counter [`Router::register`] uses, registers the connection
    /// so [`Router::messenger`] can address it, and spawns the one
    /// [`run_bus_connection`] loop that serves it in both directions.
    ///
    /// This function *is* the answer to "accept-side and dial-side stay one
    /// shape with one loop": there is no second construction path to drift
    /// away from it.
    ///
    /// The spawned loop holds only a [`Weak`] back-reference, so a live
    /// connection never keeps a `RouterInner` (and therefore the bus
    /// directory) alive past the last user-held `Router`/`Endpoint` handle.
    #[cfg(unix)]
    fn adopt_connection(
        self: &Arc<Self>,
        conn: Arc<Socket>,
        handler: Arc<dyn Handler>,
    ) -> EndpointId {
        let id = self.next_endpoint_id();
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let (liveness, alive_rx) = Liveness::new();

        self.bus_conns.lock().expect("bus_conns lock").insert(
            id,
            BusConn {
                conn: Arc::clone(&conn),
                pending: Arc::clone(&pending),
                tag_ctr: Arc::new(AtomicU32::new(1)),
                alive: alive_rx,
            },
        );

        tokio::spawn(run_bus_connection(ConnTask {
            id,
            conn,
            handler,
            pending,
            liveness,
            router: Arc::downgrade(self),
        }));
        id
    }

    /// Remove a connection from the route table (F8). Best-effort and
    /// idempotent: called by [`run_bus_connection`] when the connection
    /// ends, by [`Endpoint::drop`] for the connections it accepted, and by
    /// [`Router::disconnect`].
    #[cfg(unix)]
    fn evict_connection(&self, id: EndpointId) {
        self.bus_conns.lock().expect("bus_conns lock").remove(&id);
    }

    pub(crate) fn remote_provider(&self) -> Option<Arc<dyn RemoteTransport>> {
        self.remote.read().expect("remote lock").clone()
    }

    pub(crate) fn mark_remote_dead(&self) {
        let _ = self
            .remote_alive
            .lock()
            .expect("remote_alive lock")
            .send(false);
    }

    /// Start a fresh live remote generation if the current generation is dead.
    /// Never flips `false -> true` on an existing `watch::Sender`, so every
    /// `DeathNotification` issued in a prior generation stays dead forever.
    pub(crate) fn mark_remote_alive(&self) {
        let mut guard = self.remote_alive.lock().expect("remote_alive lock");
        if !*guard.borrow() {
            let (fresh_tx, _) = watch::channel(true);
            *guard = fresh_tx;
        }
    }

    pub(crate) fn remote_alive_rx(&self) -> watch::Receiver<bool> {
        self.remote_alive
            .lock()
            .expect("remote_alive lock")
            .subscribe()
    }

    pub(crate) fn alloc_remote_tag(&self) -> u32 {
        alloc_tag(&self.remote_tag_ctr)
    }

    /// Register a pending `Messenger::request` awaiting a reply from
    /// `RemoteTransport`, atomically checking for a tag collision first.
    /// Returns [`MessageError::TagInUse`] rather than silently evicting an
    /// existing pending entry (messaging-architect review §1g) — the
    /// counter wraps at `u32::MAX`, so with long-lived pending entries
    /// this is reachable, not theoretical.
    pub(crate) fn try_register_pending(
        &self,
        tag: u32,
        tx: oneshot::Sender<Body>,
    ) -> Result<(), MessageError> {
        let mut pending = self.pending.lock().expect("pending lock");
        if pending.contains_key(&tag) {
            return Err(MessageError::TagInUse);
        }
        pending.insert(tag, tx);
        Ok(())
    }

    pub(crate) fn take_pending(&self, tag: u32) -> Option<oneshot::Sender<Body>> {
        self.pending.lock().expect("pending lock").remove(&tag)
    }
}

/// Every connection currently accepted on one endpoint's local-bus socket,
/// as `(id, weak socket)`: held weakly so [`Endpoint::drop`] can shut each
/// one down (forcing a real EOF on the peer) without keeping them alive
/// itself, and carrying the [`EndpointId`] so that same drop can evict each
/// from `bus_conns` synchronously (F8) instead of waiting for the
/// connection loop to notice the shutdown.
#[cfg(unix)]
type ConnList = Arc<Mutex<Vec<(EndpointId, Weak<Socket>)>>>;

/// An RAII handle to one registered [`Handler`]. Dropping it unregisters
/// the handler, aborts its dispatch task and accept loop, stops accepting
/// new local-bus connections, shuts down every connection currently
/// accepted on its socket, and removes the socket file.
///
/// Only ever actually constructed by [`Router::register`]'s real
/// implementation (`cfg(unix)`) — the `cfg(not(unix))` fallback on non-Unix
/// platforms returns `Err` before one ever exists — but the type itself, and
/// its public `id()`/`socket_path()` methods, stay nameable on every platform.
pub struct Endpoint {
    id: EndpointId,
    socket_path: PathBuf,
    router: Arc<RouterInner>,
    liveness: Liveness,
    accept_task: tokio::task::AbortHandle,
    dispatch_task: tokio::task::AbortHandle,
    #[cfg(unix)]
    connections: ConnList,
}

impl Endpoint {
    pub fn id(&self) -> EndpointId {
        self.id
    }

    /// The local-bus `SOCK_SEQPACKET` path this endpoint listens on.
    /// Share this out of band with another process that needs to reach it
    /// via [`Router::dial_local`].
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl std::ops::Drop for Endpoint {
    fn drop(&mut self) {
        self.accept_task.abort();
        self.dispatch_task.abort();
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
        #[cfg(unix)]
        for (conn_id, weak) in self.connections.lock().expect("connections lock").drain(..) {
            // Evict first, then shut down: the route table must not hand
            // out a `Messenger` for a connection this drop has already
            // condemned, even for the instant before its loop notices the
            // EOF (F8).
            self.router.evict_connection(conn_id);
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
    /// **Revised per messaging-architect review §1c.** `push` returns the
    /// reply frame rather than sending it — the router is never allowed
    /// to originate an off-box send for traffic it did not itself
    /// request, and the provider already knows which session it received
    /// the request on, which is exactly where the reply belongs:
    ///
    /// - `Ok(None)` — a `D*`, or a reply that resolved a pending request
    ///   of ours; nothing to answer with.
    /// - `Ok(Some(frame))` — the one terminal reply (`R*` or `RError`) to
    ///   a `T*`; send it back down the session `frame` arrived on.
    /// - `Err(_)` — a provider-level fault (undecodable frame, oversize)
    ///   for the provider to log and count. **Note the asymmetry**: for a
    ///   gated-out or unroutable `T*` (`tag != 0`) this returns
    ///   `Ok(Some(_))` carrying a synthesized `RError` — "one T gets
    ///   exactly one terminal reply" has no exception for "we decided not
    ///   to talk to you". For a gated-out or unroutable `D*` (`tag == 0`)
    ///   there is nothing to reply with, so `Err(NotExposed)` /
    ///   `Err(NoRoute)` is the only signal available to the caller; that
    ///   is the grammar, not an oversight.
    ///
    /// Dispatch order:
    /// 1. Reject a tag/kind grammar violation (§1e): `tag == 0` must be a
    ///    `Delivery`, `tag != 0` must not be. A violation on `tag != 0`
    ///    gets a synthesized `RError(MALFORMED_ENVELOPE)` back; on
    ///    `tag == 0` it is logged and dropped.
    /// 2. Classify by direction *before* consulting `pending`: only a
    ///    **terminal** body (`is_terminal_reply()`, i.e. `R*`/`RError`) is
    ///    a reply to something this router originated, so only a terminal
    ///    body is ever correlated against the remote pending map (§1c(ii)
    ///    — strengthened, since a non-terminal body can now never resolve a
    ///    pending tag by any path). A terminal body that matched nothing
    ///    pending is an orphaned reply — logged and dropped, never
    ///    dispatched to a handler as if it were a fresh request. A
    ///    remote-originated `T*` is *not* a collision even if its tag
    ///    equals one we have outstanding: it is in the peer's namespace and
    ///    is dispatched normally.
    /// 3. A `DSessionRevoked` push (arm 105) is intercepted rather than
    ///    forwarded: marks the remote transport dead and fires every
    ///    remote-target `Messenger`'s [`DeathNotification`].
    /// 4. Otherwise this is a fresh, remote-originated `T*`/`D*` aimed at
    ///    `target`. **The capability gate**: if `target` hasn't been
    ///    `expose_to_remote`'d, or isn't a registered endpoint at all,
    ///    the two cases are indistinguishable on the wire (§1c(iii)) — an
    ///    off-box peer must not be able to enumerate which local
    ///    endpoints exist by telling "hidden" apart from "absent". If
    ///    exposed and registered, dispatches to `target`'s handler with
    ///    `Origin::Remote`.
    ///
    /// **The provider must be able to have more than one `push` in
    /// flight.** `push` awaits the target handler, and since the
    /// server-originate-to-peer ruling that handler is allowed to
    /// originate — including a remote `T*` whose `R*` can only arrive
    /// through a *different* `push` call. A provider that serialized every
    /// inbound frame onto one task would deadlock exactly as
    /// [`run_bus_connection`]'s read loop used to. The local-bus side is
    /// structurally protected by [`bus_dispatch_loop`]; off-box, this is
    /// the provider's half of the seam contract.
    pub async fn push(
        &self,
        target: EndpointId,
        frame: Bytes,
    ) -> Result<Option<Bytes>, MessageError> {
        self.push_inner(target, frame, Origin::remote_anonymous())
            .await
    }

    /// Feed one off-box-received, fully-framed `Envelope` into the router,
    /// addressed at `target` and attributed to the provider-supplied `peer`.
    ///
    /// Identical to [`InboundSink::push`] in every respect (grammar
    /// enforcement, terminal reply correlation, `DSessionRevoked`, capability
    /// gate) except that when dispatched to `target`'s [`Handler`], the
    /// [`Origin`] carries `Origin::Remote { peer: Some(peer.into()) }`.
    ///
    /// **Provider-supplied, not kernel-vouched:** `message-kit` passes `peer`
    /// opaquely; authenticity is bounded by the configured
    /// [`crate::transport::RemoteTransport`].
    pub async fn push_from(
        &self,
        peer: impl Into<String>,
        target: EndpointId,
        frame: Bytes,
    ) -> Result<Option<Bytes>, MessageError> {
        self.push_inner(target, frame, Origin::remote(peer)).await
    }

    /// Feed a terminal reply (`R*` or [`RError`]) to an outbound remote
    /// request without needing a target [`EndpointId`].
    ///
    /// Enforces [`MAX_ENVELOPE_BYTES`], valid protobuf decode, and
    /// `body.kind().tag_is_valid(tag)`. Any non-terminal body (`T*` or `D*`,
    /// including `DSessionRevoked`) is rejected with
    /// [`MessageError::GrammarViolation`] without dispatching to any handler
    /// or consulting the capability gate. Orphaned terminal replies (tags with
    /// no matching pending request) are logged and dropped, returning `Ok(())`.
    pub fn push_reply(&self, frame: Bytes) -> Result<(), MessageError> {
        let envelope = decode(&frame, MAX_ENVELOPE_BYTES)?;
        let Some(body) = envelope.body else {
            return Err(MessageError::Decode("empty envelope body".into()));
        };
        let tag = envelope.tag;

        if !body.kind().tag_is_valid(tag) {
            tracing::warn!(
                tag,
                kind = ?body.kind(),
                "message-kit: tag/kind grammar violation on remote inbound reply"
            );
            return Err(MessageError::GrammarViolation(
                "push_reply() requires valid tag/kind grammar",
            ));
        }

        if !body.is_terminal_reply() {
            tracing::warn!(
                tag,
                kind = ?body.kind(),
                "message-kit: non-terminal body passed to push_reply()"
            );
            return Err(MessageError::GrammarViolation(
                "push_reply() accepts only terminal replies (R* or RError)",
            ));
        }

        match self.inner.take_pending(tag) {
            Some(tx) => {
                let _ = tx.send(body);
            }
            None => {
                tracing::debug!(
                    tag,
                    "message-kit: terminal reply with no matching pending request; dropped"
                );
            }
        }
        Ok(())
    }

    /// Start a fresh alive remote-liveness generation after a previous
    /// disconnect or `DSessionRevoked`.
    ///
    /// Every [`crate::lifecycle::DeathNotification`] issued before this call
    /// stays permanently dead; subsequent [`Messenger::watch`] calls observe
    /// the new live generation. Idempotent when remote liveness is already in
    /// a live generation.
    pub fn mark_remote_alive(&self) {
        self.inner.mark_remote_alive();
    }

    async fn push_inner(
        &self,
        target: EndpointId,
        frame: Bytes,
        origin: Origin,
    ) -> Result<Option<Bytes>, MessageError> {
        let envelope = decode(&frame, MAX_ENVELOPE_BYTES)?;
        let Some(body) = envelope.body else {
            return Err(MessageError::Decode("empty envelope body".into()));
        };
        let tag = envelope.tag;

        if !body.kind().tag_is_valid(tag) {
            tracing::warn!(
                tag,
                kind = ?body.kind(),
                "message-kit: tag/kind grammar violation on remote inbound"
            );
            if tag != 0 {
                let out = Envelope {
                    tag,
                    body: Some(malformed_envelope_error()),
                };
                return Ok(Some(encode(&out)?));
            }
            return Ok(None);
        }

        // Direction first, `pending` second — identical to the local-bus
        // loop, and for the same reason: an off-box peer originates in its
        // own tag namespace, so a remote-originated `T*` must not be
        // swallowed just because this router happens to have an outstanding
        // remote request on the same integer.
        if body.is_terminal_reply() {
            match self.inner.take_pending(tag) {
                Some(tx) => {
                    let _ = tx.send(body);
                }
                None => {
                    tracing::debug!(
                        tag,
                        "message-kit: terminal reply with no matching pending request; dropped"
                    );
                }
            }
            return Ok(None);
        }

        if matches!(body, Body::DSessionRevoked(_)) {
            self.inner.mark_remote_dead();
            return Ok(None);
        }

        // The capability gate: "hidden" (registered but not exposed) and
        // "absent" (not registered at all) must be indistinguishable on
        // the wire (§1c(iii)) — both fall through to the same
        // `endpoint_unreachable_error`/`NoRoute` handling below via one
        // `Option`.
        let exposed = self
            .inner
            .exposed
            .lock()
            .expect("exposed lock")
            .contains(&target);
        let handler = if exposed {
            self.inner
                .handlers
                .lock()
                .expect("handlers lock")
                .get(&target)
                .map(|(_local, handler)| Arc::clone(handler))
        } else {
            None
        };

        let Some(handler) = handler else {
            if tag != 0 {
                let out = Envelope {
                    tag,
                    body: Some(endpoint_unreachable_error()),
                };
                return Ok(Some(encode(&out)?));
            }
            // No terminal reply exists for a D*; this is the one place
            // the gate surfaces to the caller as a local `Err` instead of
            // a wire reply. Distinguish "hidden" (registered, not
            // exposed) from "absent" (not registered) here, for
            // operators — this local distinction never reaches the wire;
            // only the one shared `RError` code above does (§1c(iii)).
            let registered = self
                .inner
                .handlers
                .lock()
                .expect("handlers lock")
                .contains_key(&target);
            return Err(if registered {
                MessageError::NotExposed
            } else {
                MessageError::NoRoute(target.to_string())
            });
        };

        let is_request = body.kind() == Kind::Request;
        let reply = handler
            .handle(
                Envelope {
                    tag,
                    body: Some(body),
                },
                origin,
            )
            .await;

        if is_request {
            let reply_body = reply.unwrap_or_else(missing_reply_error);
            let out = Envelope {
                tag,
                body: Some(reply_body),
            };
            Ok(Some(encode(&out)?))
        } else {
            Ok(None)
        }
    }
}

/// Drain a registered endpoint's local-dispatch mailbox and run its
/// handler for each envelope, resolving `pending` for a `T*` exactly as a
/// real connection would (messaging-architect review §1f). Ends when
/// every [`LocalConn::mailbox`] sender is dropped (the endpoint's own
/// `handlers` entry, plus any `Messenger` cloned from it, all gone) or the
/// endpoint's [`Endpoint::drop`] aborts this task directly.
///
/// Only ever spawned from [`Router::register`]'s real (`cfg(unix)`) body.
#[cfg_attr(not(unix), allow(dead_code))]
async fn local_dispatch_loop(
    handler: Arc<dyn Handler>,
    mut mailbox: mpsc::UnboundedReceiver<Envelope>,
    pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Body>>>>,
) {
    while let Some(envelope) = mailbox.recv().await {
        let tag = envelope.tag;
        let is_request = envelope
            .body
            .as_ref()
            .map(|b| b.kind() == Kind::Request)
            .unwrap_or(false);
        let reply = handler.handle(envelope, Origin::current_process()).await;
        if is_request {
            if let Some(tx) = pending.lock().expect("pending lock").remove(&tag) {
                let reply_body = reply.unwrap_or_else(missing_reply_error);
                let _ = tx.send(reply_body);
            }
        }
    }
}

/// Accept loop for one registered endpoint's local-bus socket — spawned
/// once by [`Router::register`], aborted when its [`Endpoint`] drops (which
/// also evicts and shuts down every connection recorded in `connections`).
///
/// Each accepted connection goes through [`RouterInner::adopt_connection`],
/// the same function [`Router::dial_local`] uses — so it is allocated an
/// [`EndpointId`], registered in `bus_conns`, and reachable via
/// `Router::messenger(Address::Endpoint(id))`. That is what lets a
/// registered [`Handler`] originate a `T*` or a later `D*` back to the peer
/// that connected to it (see the module doc, "A connection is addressable
/// from both ends"). The handler learns the id from
/// [`crate::origin::Origin::Local`]'s `peer` field.
///
/// Holds only a [`Weak`] router reference: if every user-held
/// `Router`/`Endpoint` handle is gone the loop stops adopting rather than
/// keeping the router alive.
#[cfg(unix)]
async fn accept_loop(
    mut listener: Listener,
    handler: Arc<dyn Handler>,
    connections: ConnList,
    router: Weak<RouterInner>,
) {
    loop {
        match listener.accept().await {
            Ok(conn) => {
                let Some(router) = router.upgrade() else {
                    tracing::debug!(
                        "message-kit: router dropped while accepting; stopping listener"
                    );
                    break;
                };
                let conn = Arc::new(conn);
                let weak_conn = Arc::downgrade(&conn);
                let id = router.adopt_connection(conn, Arc::clone(&handler));
                let mut recorded = connections.lock().expect("connections lock");
                // Drop entries for connections that have already died, so a
                // long-lived endpoint serving many short-lived clients does
                // not accumulate them (F8, same spirit as `bus_conns`
                // eviction).
                recorded.retain(|(_, weak)| weak.strong_count() > 0);
                recorded.push((id, weak_conn));
            }
            Err(error) => {
                tracing::warn!(%error, "message-kit: local bus accept failed; stopping listener");
                break;
            }
        }
    }
}

/// Everything one [`run_bus_connection`] task owns. A struct rather than
/// six positional arguments purely for readability at the two call sites.
#[cfg(unix)]
struct ConnTask {
    id: EndpointId,
    conn: Arc<Socket>,
    handler: Arc<dyn Handler>,
    pending: Arc<Mutex<HashMap<u32, oneshot::Sender<Body>>>>,
    liveness: Liveness,
    router: Weak<RouterInner>,
}

/// The one connection loop shared by both sides of the local bus
/// (messaging-architect review §1b(ii)): an accepted connection
/// ([`accept_loop`]) and a dialed connection ([`Router::dial_local`]) are
/// served identically, both having been created by the one
/// [`RouterInner::adopt_connection`]. Resolves `Origin::Local` from
/// `SO_PEERCRED` — carrying this connection's own [`EndpointId`] as the
/// handler's back-channel `peer` — then for every inbound `Envelope`:
///
/// 1. rejects a tag/kind grammar violation (replying with
///    `RError(MALFORMED_ENVELOPE)` on `tag != 0`, dropping on `tag == 0`);
/// 2. **classifies by direction before touching `pending`** (see the module
///    doc, "Tag namespaces are per-connection per direction"): only an
///    `R*`/`RError` is a reply to something we originated, so only a
///    terminal body is ever correlated against `pending`. A terminal body
///    matching nothing pending is an orphan — logged and dropped, never
///    dispatched as if it were a fresh request;
/// 3. a `T*`/`D*` was originated by the peer, in the peer's own tag
///    namespace, so it is **enqueued** onto this connection's dispatch
///    mailbox regardless of what we happen to have outstanding on that
///    same integer. [`bus_dispatch_loop`] drains that mailbox, runs the
///    handler, and writes the `T*`'s one terminal reply back on the same
///    tag.
///
/// **The read loop never awaits `handle()`.** It used to, and that made
/// the newly-granted ability to originate from a handler unusable: a
/// handler that issued a `T*` back over the same connection and awaited
/// its `R*` blocked the very loop that had to read that `R*` — the Win32
/// `SendMessage` deadlock this protocol exists to reject, reappearing one
/// level down from where review §1f (Amendment A4) fixed it for the
/// in-process path. Same fix, same shape: a mailbox plus a dedicated
/// dispatch task. Ordering stays per-sender FIFO (one sequential drain per
/// connection), never stronger.
///
/// Ends on EOF, a transport/decode error, a [`Router::disconnect`], or the
/// owning [`Endpoint`]'s `Drop` shutting the connection down — and on the
/// way out kills liveness and evicts itself from the route table (F8), so
/// both ends of the bus reclaim through this one path. The dispatch task
/// is left to drain what it already received rather than aborted: those
/// frames genuinely arrived before the connection died.
#[cfg(unix)]
async fn run_bus_connection(task: ConnTask) {
    let ConnTask {
        id,
        conn,
        handler,
        pending,
        liveness,
        router,
    } = task;

    let evict = || {
        if let Some(router) = router.upgrade() {
            router.evict_connection(id);
        }
    };

    let origin = match conn.peer_cred() {
        Ok(cred) => Origin::local_peer(cred.uid(), cred.pid(), id),
        Err(error) => {
            tracing::warn!(%error, "message-kit: SO_PEERCRED failed; dropping connection");
            liveness.kill();
            evict();
            return;
        }
    };

    // The peer-originated dispatch mailbox. The read loop only ever
    // *enqueues* here; `bus_dispatch_loop` is what awaits the handler, so
    // a handler is free to originate over this same connection and await
    // its reply without blocking the reader that has to deliver it.
    let (dispatch_tx, dispatch_rx) = mpsc::unbounded_channel::<Envelope>();
    tokio::spawn(bus_dispatch_loop(
        Arc::clone(&conn),
        Arc::clone(&handler),
        origin,
        dispatch_rx,
    ));

    let mut buf = vec![0u8; MAX_ENVELOPE_BYTES];
    loop {
        let info = match conn.recv(&mut buf).await {
            Ok(info) => info,
            Err(error) => {
                tracing::debug!(%error, "message-kit: local bus connection error");
                break;
            }
        };
        if info.truncated() {
            tracing::warn!(
                bytes_read = info.bytes_read(),
                "message-kit: truncated frame on local bus; closing connection"
            );
            break;
        }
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
        let Some(body) = envelope.body else {
            tracing::warn!("message-kit: empty envelope body on local bus; dropping frame");
            continue;
        };

        if !body.kind().tag_is_valid(tag) {
            tracing::warn!(
                tag,
                kind = ?body.kind(),
                "message-kit: tag/kind grammar violation on local bus"
            );
            if tag != 0 {
                let out = Envelope {
                    tag,
                    body: Some(malformed_envelope_error()),
                };
                if let Ok(bytes) = encode(&out) {
                    if conn.send(&bytes).await.is_err() {
                        break;
                    }
                }
            }
            continue;
        }

        // Direction first, `pending` second. A terminal body (`R*`/
        // `RError`) is a reply to something *we* originated, so its tag is
        // in *our* namespace; anything else was originated by the peer, in
        // the peer's namespace, and must never be matched against
        // `pending` — see the module doc, "Tag namespaces are
        // per-connection per direction".
        if body.is_terminal_reply() {
            match pending.lock().expect("pending lock").remove(&tag) {
                Some(tx) => {
                    let _ = tx.send(body);
                }
                None => {
                    tracing::debug!(
                        tag,
                        "message-kit: terminal reply with no matching pending request; dropped"
                    );
                }
            }
            continue;
        }

        // Peer-originated `T*`/`D*`: hand it to the dispatch task and go
        // straight back to reading.
        if dispatch_tx
            .send(Envelope {
                tag,
                body: Some(body),
            })
            .is_err()
        {
            tracing::warn!("message-kit: bus dispatch task ended; closing connection");
            break;
        }
    }
    liveness.kill();
    evict();
}

/// Drain one local-bus connection's peer-originated dispatch mailbox,
/// running its [`Handler`] sequentially and writing each `T*`'s one
/// terminal reply back on the same tag. The bus counterpart to
/// [`local_dispatch_loop`], and the reason [`run_bus_connection`]'s read
/// loop never awaits a handler (see that function's doc).
///
/// Sequential by construction: per-sender FIFO is the ordering guarantee
/// one `SOCK_SEQPACKET` connection gives, and spawning per frame would
/// silently offer something stronger-looking and weaker in practice.
/// Ends when the read loop drops its sender, or when a reply cannot be
/// written.
#[cfg(unix)]
async fn bus_dispatch_loop(
    conn: Arc<Socket>,
    handler: Arc<dyn Handler>,
    origin: Origin,
    mut mailbox: mpsc::UnboundedReceiver<Envelope>,
) {
    while let Some(envelope) = mailbox.recv().await {
        let tag = envelope.tag;
        let is_request = envelope
            .body
            .as_ref()
            .map(|b| b.kind() == Kind::Request)
            .unwrap_or(false);

        let reply = handler.handle(envelope, origin.clone()).await;

        if is_request {
            let out = Envelope {
                tag,
                body: Some(reply.unwrap_or_else(missing_reply_error)),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Messaging-architect review §1g: a pending-tag collision must
    /// return `MessageError::TagInUse` for the *new* registration rather
    /// than silently evicting the original — the evicted `oneshot::Sender`
    /// dropping would otherwise fail the original caller, who did nothing
    /// wrong. `LocalConn`'s and `BusConn`'s own pending maps (see
    /// `src/messenger.rs`) use the identical check-then-insert-under-lock
    /// pattern exercised here against `RouterInner`'s remote pending map;
    /// this is the representative regression test for that pattern.
    #[test]
    fn try_register_pending_rejects_a_tag_collision_without_evicting_the_original() {
        let router = Router::new();
        let (tx1, _rx1) = oneshot::channel();
        let (tx2, _rx2) = oneshot::channel();

        router
            .inner
            .try_register_pending(7, tx1)
            .expect("first registration on a fresh tag must succeed");

        let err = router
            .inner
            .try_register_pending(7, tx2)
            .expect_err("a tag collision must be rejected, not silently evict the original");
        assert!(matches!(err, MessageError::TagInUse));

        // The original pending entry must still be there afterwards.
        assert!(router
            .inner
            .pending
            .lock()
            .expect("pending lock")
            .contains_key(&7));
    }

    #[test]
    fn next_endpoint_id_is_monotonic_and_starts_at_one() {
        let router = Router::new();
        let first = router.inner.next_endpoint_id();
        let second = router.inner.next_endpoint_id();
        assert_eq!(first, EndpointId(1));
        assert_eq!(second, EndpointId(2));
    }
}

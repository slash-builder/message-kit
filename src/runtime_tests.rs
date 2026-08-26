//! Runtime-slice tests: `Router`/`Messenger`/`Handler`/`Origin`/
//! `RemoteTransport`/`DeathNotification` exercised against a real
//! `AF_UNIX SOCK_SEQPACKET` bus — not mocked sockets, not simulated death.
//!
//! **Why these live in-crate rather than under `tests/`**: the frozen
//! re-export list (interface spec §4) exposes `Body`, `RError`, and
//! `ErrorCode`, but every concrete request/response/delivery payload type
//! generated from the vendored proto (`TPing`, `RPing`, `TVersion`,
//! `DDeliver`, ...) stays crate-private. That means an external crate —
//! including an external `tests/*.rs` binary — can construct
//! `Body::RError(...)` and *nothing else*: no way to build a `TPing` to
//! drive a real request, or an `RPing` to answer one. This is a genuine,
//! load-bearing gap in the current re-export contract, flagged in the PR
//! description rather than fixed unilaterally (§4 explicitly says to keep
//! the generated module private beyond its named list, so widening it is
//! a call for the messaging-architect, not this build). Living here,
//! with access to `crate::generated::v1`, is how this suite still
//! exercises the fully-public `Router`/`Messenger`/`Handler` surface for
//! real, end to end. A companion `tests/public_api_smoke.rs` covers what
//! *is* reachable from outside the crate today (which is real, just
//! narrower).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;

use crate::address::Address;
use crate::envelope::{Body, ErrorCode};
use crate::error::MessageError;
use crate::generated::v1::{DDeliver, RPing, TPing};
use crate::handler::Handler;
use crate::origin::Origin;
use crate::router::Router;
use crate::transport::RemoteTransport;
use crate::Envelope;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

fn t_ping(client_time_ms: i64) -> Body {
    Body::TPing(TPing { client_time_ms })
}

fn r_ping(server_time_ms: i64, client_time_ms: i64) -> Body {
    Body::RPing(RPing {
        server_time_ms,
        client_time_ms,
    })
}

/// A `D*` push (`Kind::Delivery`) — used for `InboundSink::push` tests,
/// which represent a fire-and-forget remote push, not a request awaiting
/// a reply.
fn d_deliver(message_id: &str) -> Body {
    Body::DDeliver(DDeliver {
        subscription_id: "sub-1".into(),
        topic: "account/1/broadcast".into(),
        message_id: message_id.into(),
        sender_device_id: "dev-1".into(),
        sender_account_id: "acct-1".into(),
        server_time_ms: 0,
        payload: Vec::new(),
        payload_type: None,
    })
}

/// Echoes `TPing` back as `RPing`, and records every envelope + origin it
/// was ever called with.
struct RecordingHandler {
    seen: Mutex<Vec<(Envelope, Origin)>>,
}

impl RecordingHandler {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
        })
    }
    fn call_count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
    fn last_origin(&self) -> Origin {
        self.seen.lock().unwrap().last().unwrap().1
    }
    fn last_tag(&self) -> u32 {
        self.seen.lock().unwrap().last().unwrap().0.tag
    }
}

#[async_trait]
impl Handler for RecordingHandler {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body> {
        let reply = match &envelope.body {
            Some(Body::TPing(t)) => Some(r_ping(t.client_time_ms + 1, t.client_time_ms)),
            _ => None,
        };
        self.seen.lock().unwrap().push((envelope, origin));
        reply
    }
}

async fn wait_until(mut check: impl FnMut() -> bool) {
    tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            if check() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("condition never became true within the test timeout");
}

#[tokio::test]
async fn in_process_request_reply_never_touches_a_socket() {
    let router = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router.register(handler.clone());

    let messenger = router.messenger(Address::Endpoint(endpoint.id()));
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(42)))
        .await
        .expect("request timed out")
        .expect("request failed");

    match reply {
        Body::RPing(r) => assert_eq!(r.client_time_ms, 42),
        other => panic!("expected RPing, got {other:?}"),
    }
    assert_eq!(handler.call_count(), 1);
    assert!(matches!(handler.last_origin(), Origin::Local { .. }));
}

#[tokio::test]
async fn in_process_delivery_uses_tag_zero() {
    let router = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router.register(handler.clone());

    let messenger = router.messenger(Address::Endpoint(endpoint.id()));
    messenger.deliver(t_ping(7)).await.expect("deliver failed");

    assert_eq!(handler.call_count(), 1);
    assert_eq!(handler.last_tag(), 0);
}

#[tokio::test]
async fn real_seqpacket_round_trip_request_reply_via_dial_local() {
    // Router A: the "server" process, owns the registered handler.
    let router_a = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router_a.register(handler.clone());
    let id = endpoint.id();
    let socket_path = endpoint.socket_path().to_path_buf();

    // Router B: an independent Router instance in this same test
    // process, standing in for a second OS process — it shares no state
    // with `router_a` except by dialing its real socket.
    let router_b = Router::new();
    router_b
        .dial_local(id, &socket_path)
        .await
        .expect("dial_local failed");

    let messenger = router_b.messenger(Address::Endpoint(id));
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(100)))
        .await
        .expect("request timed out")
        .expect("request failed");

    match reply {
        Body::RPing(r) => assert_eq!(r.client_time_ms, 100),
        other => panic!("expected RPing, got {other:?}"),
    }
    assert_eq!(handler.call_count(), 1);
    assert_ne!(
        handler.last_tag(),
        0,
        "a T* request must carry a non-zero tag"
    );
    assert!(matches!(handler.last_origin(), Origin::Local { .. }));

    drop(endpoint); // avoid leaking the accept task/socket file past the test
}

#[tokio::test]
async fn real_seqpacket_delivery_tag_zero_via_dial_local() {
    let router_a = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router_a.register(handler.clone());
    let id = endpoint.id();

    let router_b = Router::new();
    router_b
        .dial_local(id, endpoint.socket_path())
        .await
        .expect("dial_local failed");

    let messenger = router_b.messenger(Address::Endpoint(id));
    tokio::time::timeout(TEST_TIMEOUT, messenger.deliver(t_ping(9)))
        .await
        .expect("deliver timed out")
        .expect("deliver failed");

    // deliver() only waits for the local send to complete, not for the
    // peer to have processed the datagram — give the accept loop a beat.
    wait_until(|| handler.call_count() == 1).await;
    assert_eq!(handler.last_tag(), 0);

    drop(endpoint);
}

#[tokio::test]
async fn missing_reply_becomes_an_rerror_not_a_hang() {
    struct SilentHandler;
    #[async_trait]
    impl Handler for SilentHandler {
        async fn handle(&self, _envelope: Envelope, _origin: Origin) -> Option<Body> {
            None
        }
    }

    let router = Router::new();
    let endpoint = router.register(SilentHandler);
    let messenger = router.messenger(Address::Endpoint(endpoint.id()));

    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(1)))
        .await
        .expect("request timed out")
        .expect("request failed at the message-kit level");

    match reply {
        Body::RError(e) => assert_eq!(e.code, ErrorCode::Internal as i32),
        other => panic!("expected a substituted RError, got {other:?}"),
    }
}

#[tokio::test]
async fn death_notification_fires_on_a_real_socket_eof() {
    let router_a = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router_a.register(handler.clone());
    let id = endpoint.id();

    let router_b = Router::new();
    router_b
        .dial_local(id, endpoint.socket_path())
        .await
        .expect("dial_local failed");

    let messenger = router_b.messenger(Address::Endpoint(id));
    let mut death = messenger.watch();
    assert!(
        !death.is_dead(),
        "must not report dead before anything happened"
    );

    // Prove the connection is genuinely live before killing it.
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(1)))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(matches!(reply, Body::RPing(_)));
    assert!(!death.is_dead());

    // Dropping the server-side Endpoint shuts down every connection
    // currently accepted on its socket — a real EOF, not a simulated
    // flag flip.
    drop(endpoint);

    tokio::time::timeout(TEST_TIMEOUT, death.wait())
        .await
        .expect("DeathNotification::wait never resolved after a real socket EOF");
    assert!(death.is_dead());
}

/// A mock `RemoteTransport` whose readiness the test controls, and which
/// records what it was asked to send — no real network I/O needed for
/// this seam, since real socket I/O is already covered above.
struct MockRemote {
    ready: AtomicBool,
    sent: Mutex<Vec<Address>>,
}

impl MockRemote {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            ready: AtomicBool::new(true),
            sent: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl RemoteTransport for MockRemote {
    async fn send(&self, addr: &Address, _frame: Bytes) -> Result<(), MessageError> {
        self.sent.lock().unwrap().push(addr.clone());
        Ok(())
    }

    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
}

struct CountingHandler(Arc<AtomicUsize>);
#[async_trait]
impl Handler for CountingHandler {
    async fn handle(&self, envelope: Envelope, _origin: Origin) -> Option<Body> {
        self.0.fetch_add(1, Ordering::SeqCst);
        assert_eq!(envelope.tag, 0, "this test only pushes deliveries");
        None
    }
}

#[tokio::test]
async fn capability_gate_blocks_unexposed_endpoints_from_remote_inbound() {
    let router = Router::new();
    let exposed_calls = Arc::new(AtomicUsize::new(0));
    let hidden_calls = Arc::new(AtomicUsize::new(0));

    let exposed_endpoint = router.register(CountingHandler(exposed_calls.clone()));
    let hidden_endpoint = router.register(CountingHandler(hidden_calls.clone()));
    router.expose_to_remote(exposed_endpoint.id());
    // hidden_endpoint is deliberately never exposed.

    let sink = router.remote_inbound();
    let frame = crate::codec::encode(&Envelope {
        tag: 0,
        body: Some(d_deliver("msg-1")),
    })
    .unwrap();

    sink.push(exposed_endpoint.id(), frame.clone())
        .await
        .expect("push to an exposed endpoint must succeed");
    let err = sink
        .push(hidden_endpoint.id(), frame)
        .await
        .expect_err("push to an unexposed endpoint must be rejected");
    assert!(matches!(err, MessageError::NotExposed));

    wait_until(|| exposed_calls.load(Ordering::SeqCst) == 1).await;
    assert_eq!(
        hidden_calls.load(Ordering::SeqCst),
        0,
        "hidden endpoint's handler must never run"
    );

    // Expose it and confirm the same target becomes reachable — proves
    // the gate is live, not just checked once at registration.
    router.expose_to_remote(hidden_endpoint.id());
    sink.push(
        hidden_endpoint.id(),
        crate::codec::encode(&Envelope {
            tag: 0,
            body: Some(d_deliver("msg-2")),
        })
        .unwrap(),
    )
    .await
    .expect("push must succeed once exposed");
    wait_until(|| hidden_calls.load(Ordering::SeqCst) == 1).await;
}

struct NoopHandler;
#[async_trait]
impl Handler for NoopHandler {
    async fn handle(&self, _envelope: Envelope, _origin: Origin) -> Option<Body> {
        None
    }
}

#[tokio::test]
async fn messenger_to_an_unknown_endpoint_with_no_remote_transport_is_no_route() {
    let router = Router::new();
    let unknown = router.register(NoopHandler).id();
    // `unknown`'s Endpoint was dropped immediately above (it was never
    // bound to a variable), so `router` no longer recognizes it as local
    // — and no RemoteTransport is configured either.
    let messenger = router.messenger(Address::Endpoint(unknown));
    let err = messenger
        .request(t_ping(1))
        .await
        .expect_err("must fail without a route");
    assert!(matches!(err, MessageError::NoRoute(_)));
}

#[tokio::test]
async fn remote_transport_not_ready_fails_fast_and_kills_remote_watchers() {
    let router = Router::new();
    let remote = MockRemote::new();
    router.set_remote_transport(remote.clone());
    remote.ready.store(false, Ordering::SeqCst);

    let messenger = router.messenger(Address::Topic("account/1/broadcast".into()));
    let mut death = messenger.watch();
    assert!(!death.is_dead());

    let err = messenger
        .deliver(t_ping(1))
        .await
        .expect_err("must fail fast when the provider isn't ready");
    assert!(matches!(err, MessageError::NoRoute(_)));
    assert!(
        remote.sent.lock().unwrap().is_empty(),
        "must not call send() when not ready"
    );

    tokio::time::timeout(TEST_TIMEOUT, death.wait())
        .await
        .expect("remote-target DeathNotification must fire once !is_ready() is observed");
}

#[tokio::test]
async fn remote_request_round_trips_through_the_inbound_sink() {
    // A "loopback" RemoteTransport: whatever is sent immediately comes
    // back in through the same router's InboundSink, simulating an
    // off-box peer that answers instantly. Proves Messenger::request's
    // tag correlation against RemoteTransport end to end.
    struct LoopbackRemote {
        router: Mutex<Option<Router>>,
    }
    #[async_trait]
    impl RemoteTransport for LoopbackRemote {
        async fn send(&self, _addr: &Address, frame: Bytes) -> Result<(), MessageError> {
            let envelope = crate::codec::decode(&frame, crate::codec::MAX_ENVELOPE_BYTES)?;
            let router = self.router.lock().unwrap().clone().unwrap();
            let reply = Envelope {
                tag: envelope.tag,
                body: Some(r_ping(2, 1)),
            };
            let bytes = crate::codec::encode(&reply)?;
            tokio::spawn(async move {
                // `target` is irrelevant for a reply (tag-correlated) —
                // any EndpointId works here, proving that.
                let bogus_target = router.register(NoopHandler).id();
                let _ = router.remote_inbound().push(bogus_target, bytes).await;
            });
            Ok(())
        }

        fn is_ready(&self) -> bool {
            true
        }
    }

    let router = Router::new();
    let remote = Arc::new(LoopbackRemote {
        router: Mutex::new(None),
    });
    *remote.router.lock().unwrap() = Some(router.clone());
    router.set_remote_transport(remote);

    let never_registered = router.register(NoopHandler).id();
    let messenger = router.messenger(Address::Endpoint(never_registered));
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(1)))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(matches!(reply, Body::RPing(_)));
}

// Local-bus-only suite: exercises a real `AF_UNIX` connection via
// `Router::register`/`Router::dial_local` on Unix (SOCK_SEQPACKET on
// Linux/Android by default, length-prefixed SOCK_STREAM on other Unixes or
// under `force-stream`). `tests/golden_vectors.rs` and
// `tests/vendored_proto_pin.rs` remain unconditional.
#![cfg(all(feature = "runtime", unix))]

//! Runtime-slice behavioral suite: `Router`/`Messenger`/`Handler`/
//! `Origin`/`RemoteTransport`/`DeathNotification` exercised against a real
//! `AF_UNIX SOCK_SEQPACKET` bus — not mocked sockets, not simulated death.
//!
//! **Moved here from `src/runtime_tests.rs`** per the messaging-architect's
//! review (#pullrequestreview-5030586439 §2): the frozen re-export list
//! used to expose `Body`, `RError`, and `ErrorCode` but keep every
//! concrete payload type (`TPing`, `RPing`, `TVersion`, ...) crate-private,
//! which meant an external crate — including an external `tests/*.rs`
//! binary — could construct `Body::RError(...)` and *nothing else*. That
//! was a genuine gap in the public surface, not a reason to keep this
//! suite crate-internal forever: a behavioral suite that can only run with
//! crate-private access is itself the proof the public surface is
//! insufficient. The `messages` façade (`message_kit::messages::TPing`
//! etc.) closes that gap, so this suite now runs as a genuinely external
//! consumer — the kit-model lock bar's acceptance criterion.
//!
//! `tests/public_api_smoke.rs` stays as a narrower, separate smoke check.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use message_kit::messages::{
    r_pair, t_pair, DDeliver, DPairResult, DSessionRevoked, PairOutcome, PairStep, RPair,
    RPairClaimed, RPing, SessionRevokeReason, TPair, TPairClaim, TPing,
};
use message_kit::{
    decode, encode, Address, Body, Envelope, ErrorCode, Handler, MessageError, Origin, RError,
    RemoteTransport, Router, MAX_ENVELOPE_BYTES,
};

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
        retained: false,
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
        self.seen.lock().unwrap().last().unwrap().1.clone()
    }
    fn last_tag(&self) -> u32 {
        self.seen.lock().unwrap().last().unwrap().0.tag
    }
    fn has_seen(&self, mut matches: impl FnMut(&Body) -> bool) -> bool {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .any(|(envelope, _)| envelope.body.as_ref().is_some_and(&mut matches))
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

/// A `Handler` with nothing of its own to serve — the honest three lines a
/// `dial_local` caller passes when it only wants to send (messaging-
/// architect review §1b(ii)).
struct NoopHandler;

#[async_trait]
impl Handler for NoopHandler {
    async fn handle(&self, _envelope: Envelope, _origin: Origin) -> Option<Body> {
        None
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
    let endpoint = router.register(handler.clone()).expect("register failed");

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
    let endpoint = router.register(handler.clone()).expect("register failed");

    let messenger = router.messenger(Address::Endpoint(endpoint.id()));
    messenger
        .deliver(d_deliver("msg-1"))
        .await
        .expect("deliver failed");

    // `deliver()` now only enqueues onto the endpoint's dispatch mailbox
    // (messaging-architect review §1f) rather than calling the handler
    // inline and waiting for it to finish -- so unlike before this fix,
    // the handler running is *not* synchronous with `deliver()` returning.
    wait_until(|| handler.call_count() == 1).await;
    assert_eq!(handler.last_tag(), 0);
}

#[tokio::test]
async fn deliver_rejects_a_request_kind_body() {
    // The exact bug the messaging-architect's review flagged (§1e): this
    // used to be `in_process_delivery_uses_tag_zero`'s own body, sent via
    // `deliver()` and asserted as correct. A `TPing` is `Kind::Request`;
    // `deliver()` must reject it before it ever reaches a socket or the
    // local dispatch mailbox, not silently send it on tag 0.
    let router = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router.register(handler.clone()).expect("register failed");
    let messenger = router.messenger(Address::Endpoint(endpoint.id()));

    let err = messenger
        .deliver(t_ping(1))
        .await
        .expect_err("a Kind::Request body must never be accepted by deliver()");
    assert!(matches!(err, MessageError::GrammarViolation(_)));
    assert_eq!(
        handler.call_count(),
        0,
        "the grammar violation must be rejected before it ever reaches the handler"
    );
}

#[tokio::test]
async fn request_rejects_a_delivery_kind_body() {
    let router = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router.register(handler.clone()).expect("register failed");
    let messenger = router.messenger(Address::Endpoint(endpoint.id()));

    let err = messenger
        .request(d_deliver("msg-1"))
        .await
        .expect_err("a Kind::Delivery body must never be accepted by request()");
    assert!(matches!(err, MessageError::GrammarViolation(_)));
    assert_eq!(handler.call_count(), 0);
}

#[tokio::test]
async fn real_seqpacket_round_trip_request_reply_via_dial_local() {
    // Router A: the "server" process, owns the registered handler.
    let router_a = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router_a.register(handler.clone()).expect("register failed");
    let socket_path = endpoint.socket_path().to_path_buf();

    // Router B: an independent Router instance in this same test
    // process, standing in for a second OS process — it shares no state
    // with `router_a` except by dialing its real socket.
    let router_b = Router::new();
    let id = router_b
        .dial_local(&socket_path, NoopHandler)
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
    let endpoint = router_a.register(handler.clone()).expect("register failed");

    let router_b = Router::new();
    let id = router_b
        .dial_local(endpoint.socket_path(), NoopHandler)
        .await
        .expect("dial_local failed");

    let messenger = router_b.messenger(Address::Endpoint(id));
    tokio::time::timeout(TEST_TIMEOUT, messenger.deliver(t_ping_delivery(9)))
        .await
        .expect("deliver timed out")
        .expect("deliver failed");

    // deliver() only waits for the local send to complete, not for the
    // peer to have processed the datagram — give the accept loop a beat.
    wait_until(|| handler.call_count() == 1).await;
    assert_eq!(handler.last_tag(), 0);

    drop(endpoint);
}

/// A `Kind::Delivery` body carrying the same shape as [`t_ping`], for
/// tests that need a legal tag-0 body distinct from `d_deliver`'s
/// `DDeliver` (kept separate so a reader can tell at a glance which tests
/// exercise the pairing-style `D*` and which just need "any delivery").
fn t_ping_delivery(id: i64) -> Body {
    d_deliver(&format!("msg-{id}"))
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
    let endpoint = router.register(SilentHandler).expect("register failed");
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
    let endpoint = router_a.register(handler.clone()).expect("register failed");

    let router_b = Router::new();
    let id = router_b
        .dial_local(endpoint.socket_path(), NoopHandler)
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

#[tokio::test]
async fn dial_local_allocates_a_fresh_id_that_never_collides_with_the_dialers_own_endpoints() {
    // Reproduces the exact setup the messaging-architect's review names
    // as the live bug (#pullrequestreview-5030586439 §1b(i)): `EndpointId`
    // is allocated from a *per-Router* counter, so two independent
    // routers each mint `EndpointId(1)` for their first registration.
    let router_a = Router::new();
    let a_handler = RecordingHandler::new();
    let a_endpoint = router_a
        .register(a_handler.clone())
        .expect("register failed");
    let a_socket = a_endpoint.socket_path().to_path_buf();

    let router_b = Router::new();
    let b_own_handler = RecordingHandler::new();
    let b_own_endpoint = router_b
        .register(b_own_handler.clone())
        .expect("register failed");
    assert_eq!(
        b_own_endpoint.id(),
        a_endpoint.id(),
        "both routers must mint EndpointId(1) for their first registration -- \
         this is the exact collision shape the bug needed"
    );

    let dialed_id = router_b
        .dial_local(&a_socket, NoopHandler)
        .await
        .expect("dial_local failed");
    assert_ne!(
        dialed_id,
        b_own_endpoint.id(),
        "dial_local must never return an id that collides with this router's own registrations"
    );

    // And addressing the dialed id must actually reach A -- under the old
    // bug, `Router::messenger` checks `handlers` before `bus_conns`, so a
    // colliding id would have silently resolved to B's own handler here
    // instead of erroring or reaching A.
    let messenger = router_b.messenger(Address::Endpoint(dialed_id));
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(7)))
        .await
        .expect("request timed out")
        .expect("request failed");
    match reply {
        Body::RPing(r) => assert_eq!(r.client_time_ms, 7),
        other => panic!("expected RPing from router A, got {other:?}"),
    }
    assert_eq!(
        a_handler.call_count(),
        1,
        "router A's handler must be the one that answered"
    );
    assert_eq!(
        b_own_handler.call_count(),
        0,
        "router B's own handler (the colliding numeric id under the old bug) must never run"
    );

    drop(a_endpoint);
    drop(b_own_endpoint);
}

static PEER_SOCKET_CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn unique_peer_socket_path() -> std::path::PathBuf {
    let n = PEER_SOCKET_CTR.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "message-kit-runtime-test-peer-{}-{}.sock",
        std::process::id(),
        n
    ))
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(feature = "force-stream")
))]
#[tokio::test]
async fn d_after_t_r_round_trips_over_a_dial_local_connection() {
    // Reproduces the protocol's canonical multi-step pattern the
    // messaging-architect's review names explicitly (§1b(ii)): a T*
    // (`TPairClaim`) gets an immediate terminal R* (`RPairClaimed`), and
    // the real outcome arrives LATER, unsolicited, as a D*
    // (`DPairResult`) on tag 0 -- on the SAME connection. Under the old
    // outbound-only `dial_local` design this D* had "nowhere local to
    // land" and was logged and dropped; this proves it now reaches the
    // handler passed to `dial_local`.
    //
    // The peer here is a raw `SOCK_SEQPACKET` listener, not a second
    // `Router` — deliberately: it exercises exactly the wire contract
    // (`message_kit::{encode, decode}`) this crate ships, without needing
    // any new accept-side API for a `Router` to proactively push to one
    // of its own accepted connections (a capability the review names as
    // still not existing even after this fix — see `src/router.rs`'s
    // `HandlerEntry` doc).
    let socket_path = unique_peer_socket_path();
    let mut listener =
        tokio_seqpacket::UnixSeqpacketListener::bind(&socket_path).expect("bind raw peer");

    let peer_task = tokio::spawn(async move {
        let conn = listener.accept().await.expect("accept raw peer connection");
        let mut buf = vec![0u8; MAX_ENVELOPE_BYTES];

        // 1. Receive the TPairClaim, reply with the terminal RPairClaimed.
        let n = conn.recv(&mut buf).await.expect("recv T*").bytes_read();
        let envelope = decode(&buf[..n], MAX_ENVELOPE_BYTES).expect("decode T*");
        let tag = envelope.tag;
        assert_ne!(tag, 0, "a T* must carry a non-zero tag");
        assert!(matches!(envelope.body, Some(Body::TPair(_))));

        let reply = Envelope {
            tag,
            body: Some(Body::RPair(RPair {
                step: PairStep::Claim as i32,
                step_body: Some(r_pair::StepBody::Claimed(RPairClaimed {
                    pair_session_id: "sess-1".into(),
                    expires_at_ms: 60_000,
                })),
            })),
        };
        conn.send(&encode(&reply).unwrap()).await.expect("send R*");

        // 2. Later, unprompted by any further request from the dialer:
        //    push the real pairing outcome as a D* on tag 0.
        let push = Envelope {
            tag: 0,
            body: Some(Body::DPairResult(DPairResult {
                pair_session_id: "sess-1".into(),
                outcome: PairOutcome::OutcomeApproved as i32,
                credentials: None,
            })),
        };
        conn.send(&encode(&push).unwrap()).await.expect("send D*");
    });

    let router = Router::new();
    let handler = RecordingHandler::new();
    let id = router
        .dial_local(&socket_path, handler.clone())
        .await
        .expect("dial_local failed");

    let messenger = router.messenger(Address::Endpoint(id));
    let claim = Body::TPair(TPair {
        step: PairStep::Claim as i32,
        step_body: Some(t_pair::StepBody::Claim(TPairClaim {
            pair_session_id: "sess-1".into(),
            new_device_pubkey: Vec::new(),
            client_info: None,
            proposed_device_name: "test-device".into(),
            new_device_sealing_pubkey: Vec::new(),
            new_device_sealing_binding_sig: Vec::new(),
            sealing_created_at_ms: 0,
        })),
    });
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(claim))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(
        matches!(reply, Body::RPair(_)),
        "expected the terminal RPairClaimed, got {reply:?}"
    );

    tokio::time::timeout(TEST_TIMEOUT, peer_task)
        .await
        .expect("peer task timed out")
        .expect("peer task panicked");

    wait_until(|| handler.has_seen(|b| matches!(b, Body::DPairResult(_)))).await;

    let _ = std::fs::remove_file(&socket_path);
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "android"),
    not(feature = "force-stream")
)))]
#[tokio::test]
async fn d_after_t_r_round_trips_over_a_dial_local_stream_connection() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    // Raw 4-byte big-endian length-prefixed `AF_UNIX SOCK_STREAM` peer interop
    // test: proves the stream local-bus wire framing matches external raw
    // stream peers without going through a second `Router`.
    let socket_path = unique_peer_socket_path();
    let listener = UnixListener::bind(&socket_path).expect("bind raw stream peer");

    let peer_task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept raw stream peer");

        // 1. Read 4-byte BE length + TPairClaim envelope, reply with RPairClaimed.
        let mut hdr = [0u8; 4];
        stream.read_exact(&mut hdr).await.expect("read T* len");
        let len = u32::from_be_bytes(hdr) as usize;
        assert!(len > 0 && len <= MAX_ENVELOPE_BYTES);
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).await.expect("read T* body");

        let envelope = decode(&payload, MAX_ENVELOPE_BYTES).expect("decode T*");
        let tag = envelope.tag;
        assert_ne!(tag, 0, "a T* must carry a non-zero tag");
        assert!(matches!(envelope.body, Some(Body::TPair(_))));

        let reply = Envelope {
            tag,
            body: Some(Body::RPair(RPair {
                step: PairStep::Claim as i32,
                step_body: Some(r_pair::StepBody::Claimed(RPairClaimed {
                    pair_session_id: "sess-stream-1".into(),
                    expires_at_ms: 60_000,
                })),
            })),
        };
        let reply_bytes = encode(&reply).unwrap();
        stream
            .write_all(&(reply_bytes.len() as u32).to_be_bytes())
            .await
            .expect("write R* len");
        stream.write_all(&reply_bytes).await.expect("write R* body");

        // 2. Push unsolicited DPairResult on tag 0 over the same stream.
        let push = Envelope {
            tag: 0,
            body: Some(Body::DPairResult(DPairResult {
                pair_session_id: "sess-stream-1".into(),
                outcome: PairOutcome::OutcomeApproved as i32,
                credentials: None,
            })),
        };
        let push_bytes = encode(&push).unwrap();
        stream
            .write_all(&(push_bytes.len() as u32).to_be_bytes())
            .await
            .expect("write D* len");
        stream.write_all(&push_bytes).await.expect("write D* body");
    });

    let router = Router::new();
    let handler = RecordingHandler::new();
    let id = router
        .dial_local(&socket_path, handler.clone())
        .await
        .expect("dial_local failed");

    let messenger = router.messenger(Address::Endpoint(id));
    let claim = Body::TPair(TPair {
        step: PairStep::Claim as i32,
        step_body: Some(t_pair::StepBody::Claim(TPairClaim {
            pair_session_id: "sess-stream-1".into(),
            new_device_pubkey: Vec::new(),
            client_info: None,
            proposed_device_name: "test-device".into(),
            new_device_sealing_pubkey: Vec::new(),
            new_device_sealing_binding_sig: Vec::new(),
            sealing_created_at_ms: 0,
        })),
    });
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(claim))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(
        matches!(reply, Body::RPair(_)),
        "expected the terminal RPairClaimed, got {reply:?}"
    );

    tokio::time::timeout(TEST_TIMEOUT, peer_task)
        .await
        .expect("peer task timed out")
        .expect("peer task panicked");

    wait_until(|| handler.has_seen(|b| matches!(b, Body::DPairResult(_)))).await;

    let _ = std::fs::remove_file(&socket_path);
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "android"),
    not(feature = "force-stream")
)))]
#[tokio::test]
async fn stream_framing_violation_closes_server_connection() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    let router = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router.register(handler.clone()).expect("register failed");

    // 1. Zero-length frame must close the connection without touching handler.
    {
        let mut raw = UnixStream::connect(endpoint.socket_path())
            .await
            .expect("connect raw");
        raw.write_all(&0u32.to_be_bytes())
            .await
            .expect("write zero len");
        let mut byte = [0u8; 1];
        let n = tokio::time::timeout(TEST_TIMEOUT, raw.read(&mut byte))
            .await
            .expect("server must close connection on zero-length frame")
            .expect("read eof");
        assert_eq!(n, 0, "expected EOF after zero-length frame violation");
    }

    // 2. Oversize frame length must close immediately before reading body.
    {
        let mut raw = UnixStream::connect(endpoint.socket_path())
            .await
            .expect("connect raw");
        raw.write_all(&((MAX_ENVELOPE_BYTES + 1) as u32).to_be_bytes())
            .await
            .expect("write oversize len");
        let mut byte = [0u8; 1];
        let n = tokio::time::timeout(TEST_TIMEOUT, raw.read(&mut byte))
            .await
            .expect("server must close connection on oversize length header")
            .expect("read eof");
        assert_eq!(n, 0, "expected EOF after oversize frame violation");
    }

    assert_eq!(
        handler.call_count(),
        0,
        "framing violations must never reach the handler"
    );
    drop(endpoint);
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

    let exposed_endpoint = router
        .register(CountingHandler(exposed_calls.clone()))
        .expect("register failed");
    let hidden_endpoint = router
        .register(CountingHandler(hidden_calls.clone()))
        .expect("register failed");
    router.expose_to_remote(exposed_endpoint.id());
    // hidden_endpoint is deliberately never exposed.

    let sink = router.remote_inbound();
    let frame = encode(&Envelope {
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
        encode(&Envelope {
            tag: 0,
            body: Some(d_deliver("msg-2")),
        })
        .unwrap(),
    )
    .await
    .expect("push must succeed once exposed");
    wait_until(|| hidden_calls.load(Ordering::SeqCst) == 1).await;
}

#[tokio::test]
async fn gated_request_gets_one_synthesized_rerror_not_a_hang() {
    // §1c(iii): a T* aimed at an endpoint that isn't exposed (or doesn't
    // exist) must still get exactly one terminal reply -- "we decided not
    // to talk to you" is not an exception to "one T, one terminal reply".
    let router = Router::new();
    let hidden = router.register(NoopHandler).expect("register failed");
    // hidden is deliberately never exposed.

    let frame = encode(&Envelope {
        tag: 5,
        body: Some(t_ping(1)),
    })
    .unwrap();

    let reply_bytes = router
        .remote_inbound()
        .push(hidden.id(), frame)
        .await
        .expect("a gated T* must synthesize a reply, not error out to the caller")
        .expect("must carry a reply frame");
    let reply = decode(&reply_bytes, MAX_ENVELOPE_BYTES).expect("decode synthesized reply");
    assert_eq!(reply.tag, 5, "the reply must land on the offending tag");
    match reply.body {
        Some(Body::RError(_)) => {}
        other => panic!("expected a synthesized RError, got {other:?}"),
    }
}

#[tokio::test]
async fn unroutable_endpoint_uses_the_same_error_code_as_a_hidden_one() {
    // §1c(iii): "hidden" and "absent" must be indistinguishable on the
    // wire, so an off-box peer cannot enumerate which local endpoints
    // exist by telling the two apart.
    let router = Router::new();
    let hidden = router.register(NoopHandler).expect("register failed");
    // hidden is registered but never exposed -- deliberately not dropped,
    // so we can compare it against a genuinely nonexistent id below.

    let never_existed_frame = encode(&Envelope {
        tag: 5,
        body: Some(t_ping(1)),
    })
    .unwrap();
    let absent_id = {
        // Mint and immediately drop an id so it is registered with
        // neither `handlers` nor `exposed`.
        let ghost = router.register(NoopHandler).expect("register failed");
        ghost.id()
    };
    let absent_reply_bytes = router
        .remote_inbound()
        .push(absent_id, never_existed_frame)
        .await
        .expect("must synthesize a reply")
        .expect("must carry a reply frame");
    let absent_reply = decode(&absent_reply_bytes, MAX_ENVELOPE_BYTES).unwrap();

    let hidden_frame = encode(&Envelope {
        tag: 6,
        body: Some(t_ping(1)),
    })
    .unwrap();
    let hidden_reply_bytes = router
        .remote_inbound()
        .push(hidden.id(), hidden_frame)
        .await
        .expect("must synthesize a reply")
        .expect("must carry a reply frame");
    let hidden_reply = decode(&hidden_reply_bytes, MAX_ENVELOPE_BYTES).unwrap();

    let code_of = |body: Option<Body>| match body {
        Some(Body::RError(e)) => e.code,
        other => panic!("expected RError, got {other:?}"),
    };
    assert_eq!(
        code_of(absent_reply.body),
        code_of(hidden_reply.body),
        "a hidden endpoint and a genuinely absent one must produce the same RError code"
    );
}

#[tokio::test]
async fn messenger_to_an_unknown_endpoint_with_no_remote_transport_is_no_route() {
    let router = Router::new();
    let unknown = router.register(NoopHandler).expect("register failed").id();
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
        .deliver(d_deliver("msg-1"))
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
    //
    // Rewritten against `Address::Topic` per the messaging-architect's
    // review (§1d): the original version of this test addressed a
    // registered-then-immediately-dropped `EndpointId` and relied on the
    // router falling through to `RemoteTransport` for an id it didn't
    // recognize -- exactly the silent-misroute shape §1d closes. An
    // unrecognized `Address::Endpoint` is now always `NoRoute`, so this
    // test uses the address variant that's honestly always off-box:
    // `Address::Topic`.
    struct LoopbackRemote {
        router: Mutex<Option<Router>>,
    }
    #[async_trait]
    impl RemoteTransport for LoopbackRemote {
        async fn send(&self, _addr: &Address, frame: Bytes) -> Result<(), MessageError> {
            let envelope = decode(&frame, MAX_ENVELOPE_BYTES)?;
            let router = self.router.lock().unwrap().clone().unwrap();
            let reply = Envelope {
                tag: envelope.tag,
                body: Some(r_ping(2, 1)),
            };
            let bytes = encode(&reply)?;
            tokio::spawn(async move {
                // `target` is irrelevant for a reply (tag-correlated) —
                // any EndpointId works here, proving that.
                let bogus_target = router.register(NoopHandler).expect("register failed").id();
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

    let messenger = router.messenger(Address::Topic("account/1/broadcast".into()));
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(1)))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(matches!(reply, Body::RPing(_)));
}

#[tokio::test]
async fn push_from_attaches_remote_peer_and_push_stays_anonymous() {
    let router = Router::new();
    let handler = RecordingHandler::new();
    let endpoint = router.register(handler.clone()).expect("register failed");
    router.expose_to_remote(endpoint.id());

    let sink = router.remote_inbound();

    // `push` delivers `Origin::Remote { peer: None, .. }`.
    let frame_anon = encode(&Envelope {
        tag: 10,
        body: Some(t_ping(10)),
    })
    .unwrap();
    let reply_anon = sink
        .push(endpoint.id(), frame_anon)
        .await
        .expect("push failed")
        .expect("expected reply");
    assert!(matches!(
        decode(&reply_anon, MAX_ENVELOPE_BYTES).unwrap().body,
        Some(Body::RPing(_))
    ));
    let origin_anon = handler.last_origin();
    assert_eq!(origin_anon, Origin::remote_anonymous());
    assert_eq!(origin_anon.remote_peer(), None);
    assert_eq!(origin_anon.peer(), None);

    // `push_from` delivers `Origin::Remote { peer: Some("dev-42"), .. }`.
    let frame_named = encode(&Envelope {
        tag: 11,
        body: Some(t_ping(11)),
    })
    .unwrap();
    let reply_named = sink
        .push_from("dev-42", endpoint.id(), frame_named)
        .await
        .expect("push_from failed")
        .expect("expected reply");
    assert!(matches!(
        decode(&reply_named, MAX_ENVELOPE_BYTES).unwrap().body,
        Some(Body::RPing(_))
    ));
    let origin_named = handler.last_origin();
    assert_eq!(origin_named, Origin::remote("dev-42"));
    assert_eq!(origin_named.remote_peer(), Some("dev-42"));
    assert_eq!(origin_named.peer(), None);
}

#[tokio::test]
async fn push_reply_resolves_pending_handles_orphans_and_rejects_non_terminal() {
    struct ReplyLoopbackRemote {
        router: Mutex<Option<Router>>,
        send_error: AtomicBool,
    }
    #[async_trait]
    impl RemoteTransport for ReplyLoopbackRemote {
        async fn send(&self, _addr: &Address, frame: Bytes) -> Result<(), MessageError> {
            let envelope = decode(&frame, MAX_ENVELOPE_BYTES)?;
            let router = self.router.lock().unwrap().clone().unwrap();
            let body = if self.send_error.load(Ordering::SeqCst) {
                Body::RError(RError {
                    code: ErrorCode::AuthInvalid as i32,
                    message: "denied".into(),
                    details: Vec::new(),
                })
            } else {
                r_ping(99, 77)
            };
            let reply_bytes = encode(&Envelope {
                tag: envelope.tag,
                body: Some(body),
            })?;
            tokio::spawn(async move {
                // Uses `push_reply` directly — no EndpointId required.
                router
                    .remote_inbound()
                    .push_reply(reply_bytes)
                    .expect("push_reply must accept terminal reply");
            });
            Ok(())
        }

        fn is_ready(&self) -> bool {
            true
        }
    }

    let router = Router::new();
    let remote = Arc::new(ReplyLoopbackRemote {
        router: Mutex::new(None),
        send_error: AtomicBool::new(false),
    });
    *remote.router.lock().unwrap() = Some(router.clone());
    router.set_remote_transport(remote.clone());

    let messenger = router.messenger(Address::Topic("account/1/rpc".into()));

    // 1. Terminal R* resolves pending request.
    let reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(77)))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(matches!(reply, Body::RPing(r) if r.server_time_ms == 99));

    // 2. Terminal RError also resolves pending request.
    remote.send_error.store(true, Ordering::SeqCst);
    let err_reply = tokio::time::timeout(TEST_TIMEOUT, messenger.request(t_ping(78)))
        .await
        .expect("request timed out")
        .expect("request failed");
    assert!(matches!(err_reply, Body::RError(e) if e.code == ErrorCode::AuthInvalid as i32));

    let sink = router.remote_inbound();

    // 3. Orphaned terminal reply logs & drops, returning Ok(()).
    let orphan = encode(&Envelope {
        tag: 9999,
        body: Some(r_ping(1, 1)),
    })
    .unwrap();
    sink.push_reply(orphan)
        .expect("orphaned terminal reply must return Ok(())");

    // 4. Non-terminal T* is rejected (never dispatched).
    let req_frame = encode(&Envelope {
        tag: 5,
        body: Some(t_ping(5)),
    })
    .unwrap();
    let err = sink
        .push_reply(req_frame)
        .expect_err("T* must be rejected by push_reply");
    assert!(matches!(err, MessageError::GrammarViolation(_)));

    // 5. Non-terminal D* (including DSessionRevoked) is rejected and does not
    //    fire remote death.
    let death = messenger.watch();
    assert!(!death.is_dead());
    let d_frame = encode(&Envelope {
        tag: 0,
        body: Some(d_deliver("d-1")),
    })
    .unwrap();
    assert!(matches!(
        sink.push_reply(d_frame),
        Err(MessageError::GrammarViolation(_))
    ));
    let revoke_frame = encode(&Envelope {
        tag: 0,
        body: Some(Body::DSessionRevoked(DSessionRevoked {
            device_id: "dev-1".into(),
            account_id: "acct-1".into(),
            reason: SessionRevokeReason::RevokedByOwner as i32,
            revoked_at_ms: 1_700_000_000_000,
        })),
    })
    .unwrap();
    assert!(matches!(
        sink.push_reply(revoke_frame),
        Err(MessageError::GrammarViolation(_))
    ));
    assert!(
        !death.is_dead(),
        "rejected DSessionRevoked in push_reply must not kill remote liveness"
    );

    // 6. Terminal body with illegal tag == 0 is rejected by tag_is_valid.
    let bad_tag_reply = encode(&Envelope {
        tag: 0,
        body: Some(r_ping(1, 1)),
    })
    .unwrap();
    assert!(matches!(
        sink.push_reply(bad_tag_reply),
        Err(MessageError::GrammarViolation(_))
    ));

    // 7. Oversize frame rejected with EnvelopeTooLarge.
    let huge = Bytes::from(vec![0u8; MAX_ENVELOPE_BYTES + 1]);
    assert!(matches!(
        sink.push_reply(huge),
        Err(MessageError::EnvelopeTooLarge { .. })
    ));
}

#[tokio::test]
async fn mark_remote_dead_and_mark_remote_alive_isolate_generations() {
    let router = Router::new();
    let remote = MockRemote::new();
    router.set_remote_transport(remote.clone());

    let sink = router.remote_inbound();
    let messenger = router.messenger(Address::Topic("account/1/broadcast".into()));

    // Generation 1: live.
    let mut gen1_watch = messenger.watch();
    assert!(!gen1_watch.is_dead());

    // Kill generation 1 via DSessionRevoked.
    let bogus_target = router.register(NoopHandler).expect("register").id();
    let revoke = encode(&Envelope {
        tag: 0,
        body: Some(Body::DSessionRevoked(DSessionRevoked {
            device_id: "dev-1".into(),
            account_id: "acct-1".into(),
            reason: SessionRevokeReason::SessionExpired as i32,
            revoked_at_ms: 1_700_000_000_000,
        })),
    })
    .unwrap();
    sink.push(bogus_target, revoke.clone())
        .await
        .expect("DSessionRevoked push");

    tokio::time::timeout(TEST_TIMEOUT, gen1_watch.wait())
        .await
        .expect("gen1 watcher must fire on death");
    assert!(gen1_watch.is_dead());

    // Revive into generation 2 via `mark_remote_alive`.
    sink.mark_remote_alive();

    // Generation 1 watcher MUST stay permanently dead.
    assert!(
        gen1_watch.is_dead(),
        "prior DeathNotification must stay dead forever after mark_remote_alive"
    );
    tokio::time::timeout(TEST_TIMEOUT, gen1_watch.wait())
        .await
        .expect("dead gen1 watcher must still resolve immediately");

    // New watcher observes generation 2 as live.
    let mut gen2_watch = messenger.watch();
    assert!(!gen2_watch.is_dead());

    // Calling `mark_remote_alive` again while already live is idempotent and
    // must NOT spuriously wake `gen2_watch`.
    sink.mark_remote_alive();
    assert!(!gen2_watch.is_dead());
    assert!(
        tokio::time::timeout(Duration::from_millis(30), gen2_watch.wait())
            .await
            .is_err(),
        "idempotent mark_remote_alive must not fire an already-live watcher"
    );

    // Kill generation 2 via !is_ready().
    remote.ready.store(false, Ordering::SeqCst);
    let _ = messenger.deliver(d_deliver("probe")).await;
    tokio::time::timeout(TEST_TIMEOUT, gen2_watch.wait())
        .await
        .expect("gen2 watcher must fire on !is_ready()");
    assert!(gen2_watch.is_dead());
    assert!(gen1_watch.is_dead());

    // Swapping in a new transport via `set_remote_transport` starts generation 3
    // while keeping gen1 and gen2 watchers permanently dead.
    let fresh_remote = MockRemote::new();
    router.set_remote_transport(fresh_remote);
    assert!(gen1_watch.is_dead());
    assert!(gen2_watch.is_dead());

    let gen3_watch = messenger.watch();
    assert!(!gen3_watch.is_dead());
}

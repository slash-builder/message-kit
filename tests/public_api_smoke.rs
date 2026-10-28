// Local-bus-only suite: both tests below exercise a real `AF_UNIX
// SOCK_SEQPACKET` connection via `Router::register`/`Router::dial_local`,
// which only exists on Linux/Android (see `message_kit::router`'s module
// doc — macOS's kernel has no `SOCK_SEQPACKET` support at all).
#![cfg(all(feature = "runtime", any(target_os = "linux", target_os = "android")))]

//! A narrower companion to `tests/runtime.rs`, run as a genuinely external
//! crate (this file, like `tests/runtime.rs`, cannot see
//! `crate::generated::v1` at all — only whatever `lib.rs` re-exports,
//! including the `messages` façade).
//!
//! This exists to make a concrete, checkable claim: message-kit's public
//! `Router`/`Messenger`/`Handler`/`Address`/`Origin`/`DeathNotification`
//! surface — including a genuine `T*`/`R*` round trip, not just a `D*` —
//! is usable from outside the crate, over a real local-bus
//! `SOCK_SEQPACKET` connection.
//!
//! Before the `messages` façade (messaging-architect review
//! #pullrequestreview-5030586439 §2), an external crate could construct
//! exactly one concrete `Body` variant — `Body::RError`, which classifies
//! as `Kind::Error` — so this file used to send it through
//! `Messenger::deliver` as its one available `D*`-shaped value. That is
//! no longer even legal: `deliver()` now enforces the T/R/D grammar
//! (§1e) and rejects any non-`Kind::Delivery` body, including
//! `Body::RError`, before it reaches a socket. `message_kit::messages`
//! closes the underlying gap properly — `DDeliver` for a genuine `D*`,
//! `TPing`/`RPing` for a genuine `T*`/`R*` round trip. The full
//! behavioral suite lives in `tests/runtime.rs`; this file stays a
//! narrow smoke check.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use message_kit::messages::{DDeliver, RPing, TPing};
use message_kit::{Address, Body, Envelope, Handler, Origin, Router};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

struct CountingHandler(Arc<AtomicUsize>);

#[async_trait]
impl Handler for CountingHandler {
    async fn handle(&self, envelope: Envelope, _origin: Origin) -> Option<Body> {
        assert_eq!(envelope.tag, 0, "this smoke test only sends deliveries");
        assert!(matches!(envelope.body, Some(Body::DDeliver(_))));
        self.0.fetch_add(1, Ordering::SeqCst);
        None
    }
}

/// A `Handler` with nothing of its own to serve — the honest three lines
/// a `dial_local` caller passes when it only wants to send, per the
/// messaging-architect review §1b(ii).
struct NoopHandler;

#[async_trait]
impl Handler for NoopHandler {
    async fn handle(&self, _envelope: Envelope, _origin: Origin) -> Option<Body> {
        None
    }
}

/// Echoes `TPing` back as `RPing` — proves an external caller can both
/// construct a `Kind::Request` body via `messages::` and answer one.
struct PingHandler;

#[async_trait]
impl Handler for PingHandler {
    async fn handle(&self, envelope: Envelope, _origin: Origin) -> Option<Body> {
        match envelope.body {
            Some(Body::TPing(t)) => Some(Body::RPing(RPing {
                server_time_ms: t.client_time_ms + 1,
                client_time_ms: t.client_time_ms,
            })),
            _ => None,
        }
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
async fn public_surface_delivers_over_a_real_local_bus_connection() {
    let calls = Arc::new(AtomicUsize::new(0));
    let server = Router::new();
    let endpoint = server
        .register(CountingHandler(calls.clone()))
        .expect("register failed");
    let socket_path = endpoint.socket_path().to_path_buf();

    let client = Router::new();
    let id = client
        .dial_local(&socket_path, NoopHandler)
        .await
        .expect("dial_local failed");

    let messenger = client.messenger(Address::Endpoint(id));
    tokio::time::timeout(
        TEST_TIMEOUT,
        messenger.deliver(Body::DDeliver(DDeliver {
            subscription_id: "sub-1".into(),
            topic: "account/1/broadcast".into(),
            message_id: "msg-1".into(),
            sender_device_id: "dev-1".into(),
            sender_account_id: "acct-1".into(),
            retained: false,
            server_time_ms: 0,
            payload: b"hello from an external crate".to_vec(),
            payload_type: None,
        })),
    )
    .await
    .expect("deliver timed out")
    .expect("deliver failed");

    wait_until(|| calls.load(Ordering::SeqCst) == 1).await;

    let mut death = messenger.watch();
    assert!(!death.is_dead());
    drop(endpoint);
    tokio::time::timeout(TEST_TIMEOUT, death.wait())
        .await
        .expect("DeathNotification::wait never resolved after a real socket EOF");
    assert!(death.is_dead());
}

#[tokio::test]
async fn public_surface_requests_and_replies_over_a_real_local_bus_connection() {
    // Before the `messages` façade, an external crate had no `Body` value
    // the router would ever treat as a request awaiting a reply. This is
    // the concrete, checkable proof that gap is closed.
    let server = Router::new();
    let endpoint = server.register(PingHandler).expect("register failed");
    let socket_path = endpoint.socket_path().to_path_buf();

    let client = Router::new();
    let id = client
        .dial_local(&socket_path, NoopHandler)
        .await
        .expect("dial_local failed");

    let messenger = client.messenger(Address::Endpoint(id));
    let reply = tokio::time::timeout(
        TEST_TIMEOUT,
        messenger.request(Body::TPing(TPing { client_time_ms: 42 })),
    )
    .await
    .expect("request timed out")
    .expect("request failed");

    match reply {
        Body::RPing(r) => assert_eq!(r.client_time_ms, 42),
        other => panic!("expected RPing, got {other:?}"),
    }
}

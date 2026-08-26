//! A narrower companion to `src/runtime_tests.rs`, run as a genuinely
//! external crate (this file, unlike the in-crate suite, cannot see
//! `crate::generated::v1` at all — only whatever `lib.rs` re-exports).
//!
//! This exists to make a concrete, checkable claim: message-kit's public
//! `Router`/`Messenger`/`Handler`/`Address`/`Origin`/`DeathNotification`
//! surface is usable from outside the crate, over a real local-bus
//! `SOCK_SEQPACKET` connection.
//!
//! It deliberately only exercises `Messenger::deliver` (a `D*`, tag `0`),
//! not `request`: an external crate can only construct one concrete
//! `Body` variant at all — `Body::RError` (`RError`/`ErrorCode` are the
//! only payload types the frozen re-export list exposes) — and `RError`
//! classifies as `Kind::Error`, never `Kind::Request`, so the router
//! never treats it as a `T*` awaiting a reply. There is, today, no
//! `Body` value an external caller can construct that the router would
//! ever answer. See `src/runtime_tests.rs`'s module doc for the same
//! finding from the in-crate side, and the PR description for why this
//! is flagged rather than fixed unilaterally.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use message_kit::{Address, Body, Envelope, ErrorCode, Handler, Origin, RError, Router};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

struct CountingHandler(Arc<AtomicUsize>);

#[async_trait]
impl Handler for CountingHandler {
    async fn handle(&self, envelope: Envelope, _origin: Origin) -> Option<Body> {
        assert_eq!(envelope.tag, 0, "this smoke test only sends deliveries");
        assert!(matches!(envelope.body, Some(Body::RError(_))));
        self.0.fetch_add(1, Ordering::SeqCst);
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
async fn public_surface_delivers_over_a_real_local_bus_connection() {
    let calls = Arc::new(AtomicUsize::new(0));
    let server = Router::new();
    let endpoint = server.register(CountingHandler(calls.clone()));
    let id = endpoint.id();
    let socket_path = endpoint.socket_path().to_path_buf();

    let client = Router::new();
    client
        .dial_local(id, &socket_path)
        .await
        .expect("dial_local failed");

    let messenger = client.messenger(Address::Endpoint(id));
    tokio::time::timeout(
        TEST_TIMEOUT,
        messenger.deliver(Body::RError(RError {
            code: ErrorCode::Internal as i32,
            message: "hello from an external crate".into(),
            details: Vec::new(),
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

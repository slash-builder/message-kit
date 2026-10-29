// Local-bus-only suite: every test here exercises a real `AF_UNIX
// SOCK_SEQPACKET` connection via `Router::register`/`Router::dial_local`,
// which only exists on Linux/Android (see `message_kit::router`'s module
// doc — macOS's kernel has no `SOCK_SEQPACKET` support at all). Gated out
// entirely elsewhere rather than run against a fallback that can only ever
// return `Unsupported`.
#![cfg(all(feature = "runtime", any(target_os = "linux", target_os = "android")))]

//! The behavioral proof of the **server-originate-to-peer ruling**
//! (messaging-architect, 2026-08-26 — `dlockamy/vault:
//! wiki/questions/message-kit-server-originate-to-peer.md`, Option B) and
//! of the **F8 connection-eviction** decision settled with it.
//!
//! Runs as a genuinely external consumer: this file can see only what
//! `lib.rs` re-exports, exactly like any downstream crate. That is
//! deliberate — the claim under test is about the *public surface*, so a
//! test with crate-private access would prove nothing about it.
//!
//! The question doc's decision criterion has four bullets, and every
//! winning option had to satisfy all four. Each maps onto a test here:
//!
//! | Criterion | Test |
//! |---|---|
//! | 1. A registered endpoint sends a later `D*` on tag 0 to a specific connected peer, **after** the `handle()` that prompted it returned | [`registered_endpoint_sends_a_later_d_to_a_specific_peer_after_handle_returned`] |
//! | 2. A registered endpoint originates a `T*` to a connected peer and correlates its `R*` (the accept-side `pending` map stops being dead code) | [`registered_endpoint_originates_a_t_to_a_peer_and_correlates_the_r`] |
//! | 3. Accept-side and dial-side stay **one** shape with **one** loop | [`accept_side_and_dial_side_are_one_shape_with_one_loop`] and [`each_direction_of_a_connection_has_its_own_tag_namespace`] |
//! | 4. Location transparency holds — the same `Messenger` API, unchanged | [`the_same_messenger_call_serves_every_direction_and_transport`] |
//!
//! Plus F8:
//! [`a_dead_dialed_connection_is_evicted_from_the_route_table`],
//! [`a_dead_accepted_connection_is_evicted_from_the_route_table`],
//! [`disconnect_evicts_both_ends_and_is_idempotent`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use message_kit::messages::{
    r_pair, t_pair, DDeliver, DPairResult, PairOutcome, PairStep, RPair, RPairClaimed, RPing,
    TPair, TPairClaim, TPing,
};
use message_kit::{
    Address, Body, EndpointId, Envelope, Handler, MessageError, Messenger, Origin, Router,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// Shared fixtures
// ---------------------------------------------------------------------------

fn t_ping(client_time_ms: i64) -> Body {
    Body::TPing(TPing { client_time_ms })
}

fn r_ping(server_time_ms: i64, client_time_ms: i64) -> Body {
    Body::RPing(RPing {
        server_time_ms,
        client_time_ms,
    })
}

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

fn t_pair_claim(session: &str) -> Body {
    Body::TPair(TPair {
        step: PairStep::Claim as i32,
        step_body: Some(t_pair::StepBody::Claim(TPairClaim {
            pair_session_id: session.into(),
            new_device_pubkey: Vec::new(),
            client_info: None,
            proposed_device_name: "test-device".into(),
            new_device_sealing_pubkey: Vec::new(),
            new_device_sealing_binding_sig: Vec::new(),
            sealing_created_at_ms: 0,
        })),
    })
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

/// Echoes `TPing` → `RPing`, records every `(body, origin.peer())` it saw.
/// Used on whichever side of a connection is playing "the other end".
struct EchoHandler {
    seen: Mutex<Vec<(Body, Option<EndpointId>)>>,
}

impl EchoHandler {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
        })
    }
    fn has_seen(&self, mut matches: impl FnMut(&Body) -> bool) -> bool {
        self.seen.lock().unwrap().iter().any(|(b, _)| matches(b))
    }
    fn last_peer(&self) -> Option<EndpointId> {
        self.seen.lock().unwrap().last().unwrap().1
    }
    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

#[async_trait]
impl Handler for EchoHandler {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body> {
        let body = envelope.body.expect("no test sends an empty envelope");
        let reply = match &body {
            Body::TPing(t) => Some(r_ping(t.client_time_ms + 1, t.client_time_ms)),
            _ => None,
        };
        self.seen.lock().unwrap().push((body, origin.peer()));
        reply
    }
}

// ---------------------------------------------------------------------------
// Criterion 1 — a later `D*` to a specific peer, after `handle()` returned
// ---------------------------------------------------------------------------

/// A registered server that behaves like the protocol's reference
/// multi-step flow: `TPairClaim` gets an immediate terminal `RPairClaimed`,
/// and the real outcome arrives later, unsolicited, as `DPairResult` on
/// tag 0 — sent when the approving device acts, which is a *separate
/// trigger* long after `handle()` returned.
///
/// It holds nothing privileged: a `Router` clone (`Router: Clone`) and the
/// `EndpointId` it copied out of `Origin`. That is the entire mechanism.
struct PairingServer {
    router: Mutex<Option<Router>>,
    /// `pair_session_id` → the peer that claimed it.
    claims: Mutex<HashMap<String, EndpointId>>,
}

impl PairingServer {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            router: Mutex::new(None),
            claims: Mutex::new(HashMap::new()),
        })
    }

    fn attach(&self, router: Router) {
        *self.router.lock().unwrap() = Some(router);
    }

    fn knows_claim(&self, session: &str) -> bool {
        self.claims.lock().unwrap().contains_key(session)
    }

    /// The approving device acted. Nothing about this call is inside a
    /// `handle()`; it is the "separate trigger" the question doc names as
    /// fatal to Option A (an `Origin`-scoped back-channel would already be
    /// gone by now).
    async fn approve(&self, session: &str) -> Result<(), MessageError> {
        let peer = *self
            .claims
            .lock()
            .unwrap()
            .get(session)
            .expect("no such claim");
        let router = self.router.lock().unwrap().clone().expect("not attached");
        router
            .messenger(Address::Endpoint(peer))
            .deliver(Body::DPairResult(DPairResult {
                pair_session_id: session.into(),
                outcome: PairOutcome::OutcomeApproved as i32,
                credentials: None,
            }))
            .await
    }
}

#[async_trait]
impl Handler for PairingServer {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body> {
        let Some(Body::TPair(t)) = envelope.body else {
            return None;
        };
        let Some(t_pair::StepBody::Claim(claim)) = t.step_body else {
            return None;
        };

        // The whole ruling in one line: a `T*` that arrived over a real
        // local-bus connection carries the addressable identity of the peer
        // that sent it, as a `Copy` address that outlives this call.
        let peer = origin
            .peer()
            .expect("a T* over the local bus must carry an addressable peer");
        self.claims
            .lock()
            .unwrap()
            .insert(claim.pair_session_id.clone(), peer);

        Some(Body::RPair(RPair {
            step: PairStep::Claim as i32,
            step_body: Some(r_pair::StepBody::Claimed(RPairClaimed {
                pair_session_id: claim.pair_session_id,
                expires_at_ms: 60_000,
            })),
        }))
    }
}

#[tokio::test]
async fn registered_endpoint_sends_a_later_d_to_a_specific_peer_after_handle_returned() {
    let server_router = Router::new();
    let server = PairingServer::new();
    server.attach(server_router.clone());
    let endpoint = server_router
        .register(server.clone())
        .expect("register failed");

    let client_router = Router::new();
    let client = EchoHandler::new();
    let peer_id = client_router
        .dial_local(endpoint.socket_path(), client.clone())
        .await
        .expect("dial_local failed");

    // Step 1: the claim gets its one immediate terminal reply.
    let reply = tokio::time::timeout(
        TEST_TIMEOUT,
        client_router
            .messenger(Address::Endpoint(peer_id))
            .request(t_pair_claim("sess-1")),
    )
    .await
    .expect("request timed out")
    .expect("request failed");
    assert!(
        matches!(reply, Body::RPair(_)),
        "expected the terminal RPairClaimed, got {reply:?}"
    );

    // `handle()` has returned and nothing is in flight. Under the shape
    // this ruling replaced, the story ended here: the server had no API to
    // say anything more to this peer, ever.
    wait_until(|| server.knows_claim("sess-1")).await;
    assert!(
        !client.has_seen(|b| matches!(b, Body::DPairResult(_))),
        "no outcome may have been pushed yet -- the approving device has not acted"
    );

    // Step 2: the approving device acts, on a separate trigger.
    server.approve("sess-1").await.expect("approve failed");

    wait_until(|| client.has_seen(|b| matches!(b, Body::DPairResult(_)))).await;

    drop(endpoint);
}

// ---------------------------------------------------------------------------
// Criterion 2 — originate a `T*` to a peer and correlate its `R*`
// ---------------------------------------------------------------------------

/// A registered server that records its peer on first contact and can then
/// originate requests to it — the accept-side `pending` map, which existed
/// but was unreachable before this ruling, doing its job.
struct OriginatingServer {
    router: Mutex<Option<Router>>,
    peer: Mutex<Option<EndpointId>>,
}

impl OriginatingServer {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            router: Mutex::new(None),
            peer: Mutex::new(None),
        })
    }
    fn attach(&self, router: Router) {
        *self.router.lock().unwrap() = Some(router);
    }
    fn peer(&self) -> Option<EndpointId> {
        *self.peer.lock().unwrap()
    }
    fn messenger_to_peer(&self) -> Messenger {
        let router = self.router.lock().unwrap().clone().expect("not attached");
        router.messenger(Address::Endpoint(self.peer().expect("no peer yet")))
    }
    /// Originate a `T*` at the connected peer and await its one terminal
    /// reply — the same `Messenger::request` a client uses (criterion 4).
    async fn ping_peer(&self, n: i64) -> Result<Body, MessageError> {
        self.messenger_to_peer().request(t_ping(n)).await
    }
}

#[async_trait]
impl Handler for OriginatingServer {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body> {
        *self.peer.lock().unwrap() = origin.peer();
        match envelope.body {
            Some(Body::TPing(t)) => Some(r_ping(t.client_time_ms + 1, t.client_time_ms)),
            _ => None,
        }
    }
}

#[tokio::test]
async fn registered_endpoint_originates_a_t_to_a_peer_and_correlates_the_r() {
    let server_router = Router::new();
    let server = OriginatingServer::new();
    server.attach(server_router.clone());
    let endpoint = server_router
        .register(server.clone())
        .expect("register failed");

    let client_router = Router::new();
    let client = EchoHandler::new();
    let peer_id = client_router
        .dial_local(endpoint.socket_path(), client.clone())
        .await
        .expect("dial_local failed");

    // The client announces itself with a `D*`, so the server learns the
    // peer. (Any inbound message would do; this one is fire-and-forget on
    // purpose, to show the server does not need an outstanding request of
    // the client's to originate.)
    client_router
        .messenger(Address::Endpoint(peer_id))
        .deliver(d_deliver("hello"))
        .await
        .expect("deliver failed");
    wait_until(|| server.peer().is_some()).await;

    // Now the server originates, and correlates the reply by tag.
    let reply = tokio::time::timeout(TEST_TIMEOUT, server.ping_peer(7))
        .await
        .expect("server-originated request timed out")
        .expect("server-originated request failed");
    match reply {
        Body::RPing(r) => {
            assert_eq!(r.client_time_ms, 7, "the R* must correlate to *our* T*");
            assert_eq!(r.server_time_ms, 8);
        }
        other => panic!("expected RPing from the dialed peer, got {other:?}"),
    }
    assert!(client.has_seen(|b| matches!(b, Body::TPing(_))));

    // And again, to prove the accept-side tag counter advances rather than
    // working once by accident.
    let reply = tokio::time::timeout(TEST_TIMEOUT, server.ping_peer(11))
        .await
        .expect("second server-originated request timed out")
        .expect("second server-originated request failed");
    assert!(matches!(reply, Body::RPing(r) if r.client_time_ms == 11));

    drop(endpoint);
}

// ---------------------------------------------------------------------------
// Criterion 3 — one shape, one loop
// ---------------------------------------------------------------------------

#[tokio::test]
async fn accept_side_and_dial_side_are_one_shape_with_one_loop() {
    // Symmetry, stated as behavior rather than as structure: the id the
    // dialer got back from `dial_local` and the id the server read out of
    // `Origin` are the same kind of thing, live in the same route table,
    // and are addressed by the same call.
    let server_router = Router::new();
    let server = OriginatingServer::new();
    server.attach(server_router.clone());
    let endpoint = server_router
        .register(server.clone())
        .expect("register failed");

    let client_router = Router::new();
    let client = EchoHandler::new();
    let dialed_id = client_router
        .dial_local(endpoint.socket_path(), client.clone())
        .await
        .expect("dial_local failed");

    // Dial → accept.
    let reply = tokio::time::timeout(
        TEST_TIMEOUT,
        client_router
            .messenger(Address::Endpoint(dialed_id))
            .request(t_ping(1)),
    )
    .await
    .expect("timed out")
    .expect("failed");
    assert!(matches!(reply, Body::RPing(r) if r.client_time_ms == 1));

    let accepted_id = server
        .peer()
        .expect("the server must have learned its peer");

    // Accept → dial, over the very same connection, with the very same
    // API. Neither id is "special"; neither direction has its own loop.
    let reply = tokio::time::timeout(TEST_TIMEOUT, server.ping_peer(2))
        .await
        .expect("timed out")
        .expect("failed");
    assert!(matches!(reply, Body::RPing(r) if r.client_time_ms == 2));

    // The two ids are minted from each router's own single counter -- the
    // same one `register` uses -- so an accepted-connection id is
    // indistinguishable in kind from a dialed one, and neither collides
    // with a registered endpoint's.
    assert_ne!(
        accepted_id,
        endpoint.id(),
        "an accepted connection gets its own id, distinct from the endpoint that accepted it"
    );

    // A `D*` in each direction too, for completeness: the same connection
    // carries all four (T,R) x (both directions) plus deliveries.
    server
        .messenger_to_peer()
        .deliver(d_deliver("server-push"))
        .await
        .expect("server-side deliver failed");
    client_router
        .messenger(Address::Endpoint(dialed_id))
        .deliver(d_deliver("client-push"))
        .await
        .expect("client-side deliver failed");
    wait_until(|| client.has_seen(|b| matches!(b, Body::DDeliver(_)))).await;

    drop(endpoint);
}

/// A handler that must ask its peer a question before it can answer the
/// peer's question — which forces both sides to hold an outstanding `T*`
/// on the same tag integer at the same instant.
struct AskBackHandler {
    router: Mutex<Option<Router>>,
    peer: Mutex<Option<EndpointId>>,
}

impl AskBackHandler {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            router: Mutex::new(None),
            peer: Mutex::new(None),
        })
    }
    fn attach(&self, router: Router) {
        *self.router.lock().unwrap() = Some(router);
    }
}

#[async_trait]
impl Handler for AskBackHandler {
    async fn handle(&self, envelope: Envelope, origin: Origin) -> Option<Body> {
        let peer = origin.peer()?;
        *self.peer.lock().unwrap() = Some(peer);
        let Some(Body::TPing(t)) = envelope.body else {
            return None;
        };

        // Re-entrant origination: issue our own T* back over the same
        // connection and await its R*, *while* the peer's T* is still
        // awaiting ours. This is the moment both tag namespaces are
        // simultaneously occupied at the same integer.
        let router = self.router.lock().unwrap().clone()?;
        let asked = router
            .messenger(Address::Endpoint(peer))
            .request(t_ping(t.client_time_ms * 10))
            .await
            .ok()?;
        let asked = match asked {
            Body::RPing(r) => r.server_time_ms,
            _ => return None,
        };
        Some(r_ping(asked, t.client_time_ms))
    }
}

#[tokio::test]
async fn each_direction_of_a_connection_has_its_own_tag_namespace() {
    // Both sides allocate tags from their own counter starting at 1, so
    // the *first* request in each direction is tag 1. Before this ruling
    // the receive path consulted `pending` before classifying by kind, so
    // a peer's legitimate `T*` arriving on an integer we happened to have
    // outstanding was logged as a "grammar violation" and dropped -- the
    // peer then never got its one terminal reply. This only became
    // reachable once both ends could originate, which is exactly why it
    // had to be settled in the same pass.
    //
    // It also exercises the second half of the fix: the connection read
    // loop no longer awaits `handle()`, so a handler that originates over
    // its own connection can still receive the answer. Awaiting inline
    // would deadlock here until the request timeout.
    let server_router = Router::new();
    let server = AskBackHandler::new();
    server.attach(server_router.clone());
    let endpoint = server_router
        .register(server.clone())
        .expect("register failed");

    let client_router = Router::new();
    let client = EchoHandler::new();
    let peer_id = client_router
        .dial_local(endpoint.socket_path(), client.clone())
        .await
        .expect("dial_local failed");

    // Client's first request over this connection => tag 1.
    // Server's ask-back is *its* first request over this connection => also
    // tag 1, in the opposite namespace.
    let reply = tokio::time::timeout(
        TEST_TIMEOUT,
        client_router
            .messenger(Address::Endpoint(peer_id))
            .request(t_ping(5)),
    )
    .await
    .expect("request timed out -- the two directions' tag 1 collided")
    .expect("request failed");

    match reply {
        Body::RPing(r) => {
            assert_eq!(r.client_time_ms, 5, "our R* must correlate to our T*");
            // The server's answer is derived from what the client told it
            // during the re-entrant ask-back: TPing(50) -> RPing(51, 50).
            assert_eq!(
                r.server_time_ms, 51,
                "the server's reply must carry the value it learned from its own re-entrant T*"
            );
        }
        other => panic!("expected RPing, got {other:?}"),
    }

    assert_eq!(
        client.count(),
        1,
        "the client handler must have served exactly the server's one ask-back"
    );
    assert!(client.has_seen(|b| matches!(b, Body::TPing(t) if t.client_time_ms == 50)));

    drop(endpoint);
}

// ---------------------------------------------------------------------------
// Criterion 4 — location transparency: the same `Messenger` API, unchanged
// ---------------------------------------------------------------------------

/// One call, used verbatim for every target below. If any direction or
/// transport needed a different API, this function could not exist — which
/// is the point: criterion 4 is checkable in the source, not just asserted
/// in a comment.
async fn ping_through(messenger: &Messenger, n: i64) -> Result<i64, MessageError> {
    match messenger.request(t_ping(n)).await? {
        Body::RPing(r) => Ok(r.client_time_ms),
        other => panic!("expected RPing, got {other:?}"),
    }
}

#[tokio::test]
async fn the_same_messenger_call_serves_every_direction_and_transport() {
    // (a) in-process: a handler registered on this same Router.
    let router = Router::new();
    let local = EchoHandler::new();
    let local_endpoint = router.register(local.clone()).expect("register failed");
    assert_eq!(
        ping_through(&router.messenger(Address::Endpoint(local_endpoint.id())), 1)
            .await
            .expect("in-process request failed"),
        1
    );
    assert_eq!(
        local.last_peer(),
        None,
        "in-process dispatch has no connection and must say so, rather than invent an id"
    );

    // (b) dial side: across a real SOCK_SEQPACKET to another Router.
    let server_router = Router::new();
    let server = OriginatingServer::new();
    server.attach(server_router.clone());
    let endpoint = server_router
        .register(server.clone())
        .expect("register failed");

    let client_router = Router::new();
    let client = EchoHandler::new();
    let dialed_id = client_router
        .dial_local(endpoint.socket_path(), client.clone())
        .await
        .expect("dial_local failed");
    assert_eq!(
        ping_through(&client_router.messenger(Address::Endpoint(dialed_id)), 2)
            .await
            .expect("dial-side request failed"),
        2
    );

    // (c) accept side: the same call, back down the same connection.
    assert_eq!(
        ping_through(&server.messenger_to_peer(), 3)
            .await
            .expect("accept-side request failed"),
        3
    );
    assert_eq!(
        client.last_peer(),
        Some(dialed_id),
        "a message over a real connection carries that connection's id as the back-channel"
    );

    drop(endpoint);
    drop(local_endpoint);
}

// ---------------------------------------------------------------------------
// F8 — `bus_conns` eviction, settled in the same pass
// ---------------------------------------------------------------------------

/// The externally observable definition of "evicted": the route table no
/// longer resolves the id, so addressing it is `NoRoute` rather than a
/// live-looking handle whose every send fails. Uses `deliver` rather than
/// `request` deliberately — `deliver` returns as soon as the send is
/// attempted, so this probe can never sit on a request timeout.
async fn is_evicted(router: &Router, id: EndpointId) -> bool {
    matches!(
        router
            .messenger(Address::Endpoint(id))
            .deliver(d_deliver("evicted-probe"))
            .await,
        Err(MessageError::NoRoute(_))
    )
}

#[tokio::test]
async fn a_dead_dialed_connection_is_evicted_from_the_route_table() {
    let server_router = Router::new();
    let endpoint = server_router
        .register(EchoHandler::new())
        .expect("register failed");

    let client_router = Router::new();
    let dialed_id = client_router
        .dial_local(endpoint.socket_path(), EchoHandler::new())
        .await
        .expect("dial_local failed");

    // Live first, so the assertion below is about death and not about the
    // id never having worked.
    assert!(!is_evicted(&client_router, dialed_id).await);

    let mut death = client_router
        .messenger(Address::Endpoint(dialed_id))
        .watch();
    drop(endpoint); // real EOF on the peer

    tokio::time::timeout(TEST_TIMEOUT, death.wait())
        .await
        .expect("DeathNotification must fire on a real EOF");

    wait_until_async(|| {
        let router = client_router.clone();
        async move { is_evicted(&router, dialed_id).await }
    })
    .await;
}

#[tokio::test]
async fn a_dead_accepted_connection_is_evicted_from_the_route_table() {
    // The half that could not have existed before this ruling: an accepted
    // connection had no id at all, so there was nothing to evict and
    // nothing to leak -- and equally nothing to address. Now it is
    // symmetric, so its death must be symmetric too.
    let server_router = Router::new();
    let server = OriginatingServer::new();
    server.attach(server_router.clone());
    let endpoint = server_router
        .register(server.clone())
        .expect("register failed");

    let client_router = Router::new();
    let dialed_id = client_router
        .dial_local(endpoint.socket_path(), EchoHandler::new())
        .await
        .expect("dial_local failed");
    client_router
        .messenger(Address::Endpoint(dialed_id))
        .deliver(d_deliver("hello"))
        .await
        .expect("deliver failed");
    wait_until(|| server.peer().is_some()).await;
    let accepted_id = server.peer().unwrap();

    assert!(!is_evicted(&server_router, accepted_id).await);

    // The client goes away.
    assert!(client_router.disconnect(dialed_id));

    wait_until_async(|| {
        let router = server_router.clone();
        async move { is_evicted(&router, accepted_id).await }
    })
    .await;

    drop(endpoint);
}

#[tokio::test]
async fn disconnect_evicts_both_ends_and_is_idempotent() {
    let server_router = Router::new();
    let endpoint = server_router
        .register(EchoHandler::new())
        .expect("register failed");

    let client_router = Router::new();
    let dialed_id = client_router
        .dial_local(endpoint.socket_path(), EchoHandler::new())
        .await
        .expect("dial_local failed");

    assert!(
        client_router.disconnect(dialed_id),
        "disconnect must report that it closed a live connection"
    );
    assert!(
        !client_router.disconnect(dialed_id),
        "a second disconnect is a no-op returning false, not a panic"
    );
    assert!(is_evicted(&client_router, dialed_id).await);
    assert!(
        !server_router.disconnect(endpoint.id()),
        "disconnect names connections, not registered endpoints -- drop(endpoint) is that path"
    );

    drop(endpoint);
}

/// `wait_until` for a predicate that has to await.
async fn wait_until_async<F, Fut>(mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            if check().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("condition never became true within the test timeout");
}

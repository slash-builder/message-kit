//! [`Origin`] — the trust boundary an inbound [`crate::envelope::Envelope`]
//! crossed, made explicit in the type (interface spec §3) so a
//! [`crate::handler::Handler`] can never mistake an untrusted remote sender
//! for a kernel-vouched local one — **and**, since the
//! server-originate-to-peer ruling, the addressable identity of that peer
//! when there is one.

use crate::address::EndpointId;

/// Where an inbound message came from, from the receiving
/// [`crate::handler::Handler`]'s point of view.
///
/// `Origin` stays a plain `Copy` value type. It describes *who sent this*;
/// it is never a live resource. That is why the back-channel it carries is
/// an [`EndpointId`] — an **address**, which is part of describing a
/// sender — and not a `Messenger`, a socket, or any other handle whose
/// lifetime would be pinned to one `handle()` call. A handler may freely
/// copy `peer` into its own state and use it minutes later; the pairing
/// flow (`RPairClaimed` now, `DPairResult` when the approving device acts)
/// requires exactly that.
///
/// Both the enum *and* its `Local` variant are `#[non_exhaustive]`: enum-level
/// keeps a future variant additive, variant-level keeps a future *field*
/// additive. Marking only the enum (as this type was before the
/// server-originate-to-peer ruling) does not protect the variant's fields —
/// adding `peer` was source-breaking for downstream `match`es precisely
/// because of that gap, and it is closed here so it is the last time.
/// Construct with [`Origin::local`] / [`Origin::local_peer`]; match with
/// `Origin::Local { uid, .. }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Origin {
    /// A peer on this box: either a real `AF_UNIX SOCK_SEQPACKET` local-bus
    /// connection (`uid`/`pid` read from `SO_PEERCRED`, on either the
    /// accepted or the dialed side) or a direct in-process
    /// [`crate::messenger::Messenger`] call (`uid`/`pid` of this same
    /// process). Either way the kernel — or the plain fact that it's
    /// literally the same process — vouches for the identity.
    #[non_exhaustive]
    Local {
        uid: u32,
        pid: Option<i32>,
        /// The [`EndpointId`] naming the local-bus connection this message
        /// arrived on, if it arrived on one — the handler's addressable
        /// back-channel to this exact sender. Pass it to
        /// [`crate::router::Router::messenger`] via
        /// `Address::Endpoint(peer)` to originate a `T*` to that peer, or a
        /// later `D*` on tag 0, at any time while the connection lives.
        ///
        /// `None` for a direct in-process dispatch
        /// ([`crate::router::Router::messenger`] resolving to a handler
        /// registered on this same `Router`): there is genuinely no
        /// connection and no sender identity to address back, and saying so
        /// honestly is the point — an in-process `deliver` is anonymous, and
        /// inventing an id for it would be a lie the handler could not
        /// detect.
        peer: Option<EndpointId>,
    },
    /// A peer reached through the configured
    /// [`crate::transport::RemoteTransport`]: off-box, and not otherwise
    /// authenticated by message-kit. Only ever delivered to an endpoint
    /// that has been `expose_to_remote`'d — but still untrusted-origin
    /// once past that gate.
    ///
    /// Deliberately carries **no** peer address. [`EndpointId`] is a
    /// strictly process-local namespace (review §1d), so it cannot name an
    /// off-box object; the reply to a remote-originated `T*` travels back
    /// as [`crate::router::InboundSink::push`]'s return value, down the
    /// session the provider already owns. Directed off-box addressing
    /// arrives later as a **new** `Address` variant carrying a
    /// fabric-scoped name — not as a field here.
    Remote,
}

impl Origin {
    /// An `Origin::Local` with no addressable back-channel — the in-process
    /// dispatch shape. Public so a downstream crate can unit-test its own
    /// [`crate::handler::Handler`] impl without a live `Router`.
    pub fn local(uid: u32, pid: Option<i32>) -> Self {
        Origin::Local {
            uid,
            pid,
            peer: None,
        }
    }

    /// An `Origin::Local` that arrived over the local-bus connection named
    /// by `peer` — the shape a handler receives for anything that crossed a
    /// real `SOCK_SEQPACKET`, on either side of it.
    pub fn local_peer(uid: u32, pid: Option<i32>, peer: EndpointId) -> Self {
        Origin::Local {
            uid,
            pid,
            peer: Some(peer),
        }
    }

    /// The addressable back-channel to this sender, if it has one.
    /// `None` for [`Origin::Remote`] and for in-process dispatch.
    pub fn peer(&self) -> Option<EndpointId> {
        match self {
            Origin::Local { peer, .. } => *peer,
            Origin::Remote => None,
        }
    }

    /// `Origin::Local` for *this* process's own credentials — used on the
    /// in-process [`crate::messenger::Messenger`] fast path, where a
    /// registered [`crate::handler::Handler`] is reached through its
    /// dispatch mailbox rather than over a real local-bus socket.
    ///
    /// Calls `libc::getuid()`/`getpid()` directly rather than going through
    /// `tokio_seqpacket::UCred::from_current_process()` — that helper does
    /// exactly this and nothing else (no socket syscall at all; see its own
    /// source), so inlining it here means this file needs no dependency on
    /// the local-bus transport crate, on any platform (`tokio-seqpacket`
    /// itself is Linux/Android-only — see `Cargo.toml` and `router.rs`'s
    /// module doc for why).
    ///
    /// Only ever called from `router::local_dispatch_loop`, which is itself
    /// only reachable from `Router::register`'s real (Linux/Android) body —
    /// on every other platform there is genuinely nothing left to call
    /// this, not an oversight.
    ///
    /// The `#[cfg(unix)]`/`#[cfg(not(unix))]` split below is about
    /// **compiling**, not about the Linux/Android-only reachability above:
    /// `libc::getuid()` exists on every real POSIX target (so it is fine to
    /// leave it compiled-but-dead on, say, macOS, which also never reaches
    /// this fn), but Windows has no UID concept at all and `libc`'s own
    /// Windows module does not define `getuid()` — confirmed live,
    /// `error[E0425]: cannot find function 'getuid' in crate 'libc'`
    /// against `libc` 0.2.189's `src/windows/mod.rs`. Fabricating a
    /// placeholder UID there would silently lie about identity (the exact
    /// thing this module's own `peer: None` doc above argues against), so
    /// the non-unix arm panics instead of pretending — it is provably
    /// unreachable given the call chain above, not a guess.
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pub(crate) fn current_process() -> Self {
        // SAFETY: `getuid()`/`getpid()` are purely informational syscalls
        // with no side effects, identical to what
        // `tokio_seqpacket::UCred::from_current_process()` does internally.
        #[cfg(unix)]
        {
            let uid = unsafe { libc::getuid() };
            let pid = unsafe { libc::getpid() };
            // Matches `UCred::pid()`'s own convention: pid 0 reads as "unknown".
            let pid = if pid == 0 { None } else { Some(pid) };
            Origin::local(uid, pid)
        }
        #[cfg(not(unix))]
        {
            unreachable!(
                "Origin::current_process() has no POSIX uid on this platform; \
                 only reachable from the Linux/Android-only local-bus dispatch \
                 path (router::local_dispatch_loop, via Router::register)"
            )
        }
    }
}

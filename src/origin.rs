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
/// `Origin` is a plain `Clone` value type. It describes *who sent this*;
/// it is never a live resource. That is why the local back-channel it carries
/// is an [`EndpointId`] — a `Copy` **address**, which is part of describing a
/// sender — and not a `Messenger`, a socket, or any other handle whose
/// lifetime would be pinned to one `handle()` call. A handler may freely
/// copy `peer` into its own state and use it minutes later; the pairing
/// flow (`RPairClaimed` now, `DPairResult` when the approving device acts)
/// requires exactly that.
///
/// The enum *and* both of its variants (`Local` and `Remote`) are
/// `#[non_exhaustive]`: enum-level keeps a future variant additive,
/// variant-level keeps a future *field* additive. Construct with
/// [`Origin::local`] / [`Origin::local_peer`] / [`Origin::remote`] /
/// [`Origin::remote_anonymous`]; match with `Origin::Local { uid, .. }` or
/// `Origin::Remote { peer, .. }`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Origin {
    /// A peer on this box: either a real `AF_UNIX` local-bus connection
    /// (`uid`/`pid` read from kernel peer credentials, on either the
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
    /// [`crate::transport::RemoteTransport`]: off-box, and not kernel-vouched
    /// by `message-kit`. Only ever delivered to an endpoint that has been
    /// `expose_to_remote`'d — but still untrusted-origin once past that gate.
    ///
    /// Deliberately carries **no** local [`EndpointId`] back-channel.
    /// [`EndpointId`] is a strictly process-local namespace (review §1d), so it
    /// cannot name an off-box object; the reply to a remote-originated `T*`
    /// travels back as [`crate::router::InboundSink::push`]'s (or
    /// [`crate::router::InboundSink::push_from`]'s) return value, down the
    /// session the provider already owns.
    #[non_exhaustive]
    Remote {
        /// Optional off-box peer identifier supplied by the configured
        /// [`crate::transport::RemoteTransport`] provider (via
        /// [`crate::router::InboundSink::push_from`]), or `None` when the
        /// provider did not attach one (via
        /// [`crate::router::InboundSink::push`]).
        ///
        /// **Provider-supplied, not kernel-vouched:** `message-kit` passes
        /// this string through opaquely without parsing, verifying, or
        /// authenticating it. Its authenticity is bounded strictly by the
        /// configured [`crate::transport::RemoteTransport`].
        peer: Option<String>,
    },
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
    /// real local-bus socket, on either side of it.
    pub fn local_peer(uid: u32, pid: Option<i32>, peer: EndpointId) -> Self {
        Origin::Local {
            uid,
            pid,
            peer: Some(peer),
        }
    }

    /// An `Origin::Remote` carrying a provider-supplied peer identifier.
    ///
    /// **Provider-supplied, not kernel-vouched:** `message-kit` passes `peer`
    /// opaquely and does not authenticate it; authenticity is bounded by the
    /// configured [`crate::transport::RemoteTransport`].
    pub fn remote(peer: impl Into<String>) -> Self {
        Origin::Remote {
            peer: Some(peer.into()),
        }
    }

    /// An `Origin::Remote` with no peer identifier (`peer: None`), matching
    /// [`crate::router::InboundSink::push`].
    pub fn remote_anonymous() -> Self {
        Origin::Remote { peer: None }
    }

    /// The addressable local-bus back-channel to this sender, if it has one.
    /// `None` for [`Origin::Remote`] and for in-process dispatch.
    pub fn peer(&self) -> Option<EndpointId> {
        match self {
            Origin::Local { peer, .. } => *peer,
            Origin::Remote { .. } => None,
        }
    }

    /// The provider-supplied remote peer identifier, if this message arrived
    /// from [`Origin::Remote`] with one attached; `None` for anonymous remote
    /// deliveries and for [`Origin::Local`].
    ///
    /// **Provider-supplied, not kernel-vouched:** `message-kit` passes this
    /// value opaquely; its authenticity is bounded by the configured
    /// [`crate::transport::RemoteTransport`].
    pub fn remote_peer(&self) -> Option<&str> {
        match self {
            Origin::Remote { peer, .. } => peer.as_deref(),
            Origin::Local { .. } => None,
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
    /// `tokio-seqpacket` on any platform.
    ///
    /// Only ever called from `router::local_dispatch_loop`, which is itself
    /// only reachable from `Router::register`'s real (`cfg(unix)`) body —
    /// on non-Unix platforms there is genuinely nothing left to call this,
    /// not an oversight.
    ///
    /// The `#[cfg(unix)]`/`#[cfg(not(unix))]` split below is about
    /// **compiling**: `libc::getuid()` exists on every real POSIX target,
    /// whereas Windows has no UID concept and `libc`'s Windows module does
    /// not define `getuid()`. Fabricating a placeholder UID there would
    /// silently lie about identity, so the non-unix arm panics instead of
    /// pretending — it is provably unreachable given the call chain above.
    #[cfg_attr(not(unix), allow(dead_code))]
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
                 only reachable from the Unix local-bus dispatch path \
                 (router::local_dispatch_loop, via Router::register)"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_and_remote_anonymous_accessors() {
        let named = Origin::remote("device-42");
        assert_eq!(named.remote_peer(), Some("device-42"));
        assert_eq!(named.peer(), None);
        assert!(matches!(
            named,
            Origin::Remote {
                peer: Some(ref p),
                ..
            } if p == "device-42"
        ));

        let anon = Origin::remote_anonymous();
        assert_eq!(anon.remote_peer(), None);
        assert_eq!(anon.peer(), None);
        assert!(matches!(anon, Origin::Remote { peer: None, .. }));

        let local = Origin::local_peer(1000, Some(1234), EndpointId(7));
        assert_eq!(local.peer(), Some(EndpointId(7)));
        assert_eq!(local.remote_peer(), None);
    }
}

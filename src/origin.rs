//! [`Origin`] — the trust boundary an inbound [`crate::envelope::Envelope`]
//! crossed, made explicit in the type (interface spec §3) so a
//! [`crate::handler::Handler`] can never mistake an untrusted remote sender
//! for a kernel-vouched local one.

/// Where an inbound message came from, from the receiving
/// [`crate::handler::Handler`]'s point of view.
///
/// `#[non_exhaustive]`, matching [`crate::address::Address`]: the pending
/// server-originate-to-peer design question
/// (`dlockamy/vault: wiki/questions/message-kit-server-originate-to-peer.md`)
/// may add a field or variant here (e.g. a `peer: EndpointId` on `Local`,
/// per that doc's leaning) once answered — a downstream `match` written
/// against today's shape must not silently become unsound the day that
/// lands. Costs nothing today; keeps the door open for free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Origin {
    /// A peer on this box: either a real `AF_UNIX SOCK_SEQPACKET` local-bus
    /// connection (`uid`/`pid` read from `SO_PEERCRED` on accept) or a
    /// direct in-process [`crate::messenger::Messenger`] call (`uid`/`pid`
    /// of this same process). Either way the kernel — or the plain fact
    /// that it's literally the same process — vouches for the identity.
    Local { uid: u32, pid: Option<i32> },
    /// A peer reached through the configured
    /// [`crate::transport::RemoteTransport`]: off-box, and not otherwise
    /// authenticated by message-kit. Only ever delivered to an endpoint
    /// that has been `expose_to_remote`'d — but still untrusted-origin
    /// once past that gate.
    Remote,
}

impl Origin {
    /// `Origin::Local` for *this* process's own credentials — used on the
    /// in-process [`crate::messenger::Messenger`] fast path, where a
    /// registered [`crate::handler::Handler`] is called directly rather
    /// than over a real local-bus socket.
    pub(crate) fn current_process() -> Self {
        let cred = tokio_seqpacket::UCred::from_current_process();
        Origin::Local {
            uid: cred.uid(),
            pid: cred.pid(),
        }
    }
}

//! Lifecycle: [`DeathNotification`] (interface spec §3, Binder-lineage).
//!
//! A local peer's death is a real `SOCK_SEQPACKET` EOF (either the local
//! bus accept-side connection closing, or a
//! [`crate::router::Router::dial_local`] connection this router dialed
//! out); a remote peer's death is the configured
//! [`crate::transport::RemoteTransport`] going `!is_ready()` or a
//! `DSessionRevoked` push (envelope arm 105). Either way it's an
//! observable event a caller can [`DeathNotification::wait`] on — never a
//! silent hang.

use tokio::sync::watch;

/// Fired once a [`crate::messenger::Messenger`]'s target goes away.
/// Obtained from [`crate::messenger::Messenger::watch`].
#[derive(Debug, Clone)]
pub struct DeathNotification {
    alive: watch::Receiver<bool>,
}

impl DeathNotification {
    pub(crate) fn new(alive: watch::Receiver<bool>) -> Self {
        Self { alive }
    }

    /// Resolves immediately if the target is already dead; otherwise
    /// resolves the first time it dies.
    pub async fn wait(&mut self) {
        loop {
            if *self.alive.borrow() {
                // Still alive — wait for the next change.
                if self.alive.changed().await.is_err() {
                    // The liveness source was dropped without ever
                    // flipping the flag (e.g. an aborted registration
                    // task) — treat a vanished channel as death too, so
                    // `wait()` can never hang forever on a leak.
                    return;
                }
            } else {
                return;
            }
        }
    }

    /// True if the target has already died (or its liveness channel is
    /// gone), without waiting.
    pub fn is_dead(&self) -> bool {
        !*self.alive.borrow()
    }
}

/// Internal liveness source backing a [`DeathNotification`]. One `Liveness`
/// per local endpoint registration, dialed bus connection, or the router's
/// single remote-transport liveness flag.
pub(crate) struct Liveness {
    tx: watch::Sender<bool>,
}

impl Liveness {
    // Only ever called from `Router::register`'s and
    // `RouterInner::adopt_connection`'s real (Linux/Android) bodies — on
    // every other platform the local bus doesn't exist at all (see
    // `src/router.rs`'s module doc), so there is genuinely nothing left to
    // call this on that platform, not an oversight.
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pub(crate) fn new() -> (Self, watch::Receiver<bool>) {
        let (tx, rx) = watch::channel(true);
        (Self { tx }, rx)
    }

    /// Mark the target dead, notifying every outstanding
    /// [`DeathNotification::wait`]. Idempotent.
    pub(crate) fn kill(&self) {
        let _ = self.tx.send(false);
    }
}

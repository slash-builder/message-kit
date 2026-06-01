//! Router: route table, fanout, T/R correlation, capability gate for
//! the remote transport.
//!
//! Implementation deferred to DEV-4.

pub struct Router {
    _private: (),
}

impl Router {
    pub fn new() -> Self {
        Self { _private: () }
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

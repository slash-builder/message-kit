//! Error type for Messaging Kit operations. The wire-level `RError`
//! lands in the envelope proto (DEV-2); this type covers in-process
//! failures and transport errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MessageError {
    #[error("transport: {0}")]
    Transport(String),

    #[error("decode: {0}")]
    Decode(String),

    #[error("no route to {0}")]
    NoRoute(String),

    #[error("not implemented: {0}")]
    NotImplemented(&'static str),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

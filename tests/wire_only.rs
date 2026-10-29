//! CLUS-163: the wire layer is usable on its own.
//!
//! This file deliberately imports nothing that needs the `runtime` feature, so
//! it compiles and runs under BOTH `cargo test` and
//! `cargo test --no-default-features`. Under the latter it is the proof that
//! envelope + codec + `messages` + `MessageError` stand without the local-bus
//! runtime (no `Router`, no tokio, no tokio-seqpacket). The dependency half of
//! the claim is checked by `scripts/check-wire-only.sh`.

use message_kit::messages::{TPing, TPublish};
use message_kit::{
    decode, encode, Body, Envelope, ErrorCode, Kind, MessageError, RError, MAX_ENVELOPE_BYTES,
    WIRE_PROTOCOL,
};

#[test]
fn a_request_round_trips_through_the_codec() {
    let env = Envelope {
        tag: 7,
        body: Some(Body::TPing(TPing { client_time_ms: 42 })),
    };
    let bytes = encode(&env).expect("encode");
    let back = decode(&bytes, MAX_ENVELOPE_BYTES).expect("decode");
    assert_eq!(back, env);
    assert_eq!(back.body.as_ref().unwrap().kind(), Kind::Request);
}

#[test]
fn an_error_reply_round_trips_and_classifies_as_error() {
    let env = Envelope {
        tag: 7,
        body: Some(Body::RError(RError {
            code: ErrorCode::MalformedEnvelope as i32,
            message: "no".to_string(),
            details: vec![1, 2],
        })),
    };
    let back = decode(&encode(&env).unwrap(), MAX_ENVELOPE_BYTES).unwrap();
    assert_eq!(back, env);
    assert_eq!(back.body.as_ref().unwrap().kind(), Kind::Error);
}

#[test]
fn the_size_ceiling_is_enforced_without_the_runtime() {
    let env = Envelope {
        tag: 1,
        body: Some(Body::TPublish(TPublish {
            topic: "t".to_string(),
            payload: vec![0u8; 64],
            ..Default::default()
        })),
    };
    let bytes = encode(&env).unwrap();
    match decode(&bytes, 8) {
        Err(MessageError::EnvelopeTooLarge { len, max }) => {
            assert_eq!(max, 8);
            assert_eq!(len, bytes.len());
        }
        other => panic!("expected EnvelopeTooLarge, got {other:?}"),
    }
}

#[test]
fn the_wire_token_is_unchanged() {
    assert_eq!(WIRE_PROTOCOL, "quickring.v1");
}

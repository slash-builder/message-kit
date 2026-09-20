//! Wire codec (interface spec §1.4): plain prost, one [`Envelope`] per
//! frame — `encode_to_vec`/`decode`, exactly as `quickring/fabric-kit`'s
//! `client.rs`. No length prefix: the transport (AF_UNIX `SOCK_SEQPACKET`,
//! or a WS binary frame) already supplies the frame boundary. Crossing the
//! box boundary reframes these bytes; it never re-encodes them.

use bytes::Bytes;
use prost::Message as _;

use crate::envelope::Envelope;
use crate::error::MessageError;

/// Hard ceiling on a single encoded [`Envelope`], in bytes (interface spec
/// §1.4). [`decode`] rejects an oversize frame before attempting to parse
/// it.
pub const MAX_ENVELOPE_BYTES: usize = 1 << 20;

/// Encode an [`Envelope`] to its wire bytes.
pub fn encode(envelope: &Envelope) -> Result<Bytes, MessageError> {
    Ok(Bytes::from(envelope.encode_to_vec()))
}

/// Decode a wire frame into an [`Envelope`], rejecting anything over `max`
/// bytes before decoding.
pub fn decode(bytes: &[u8], max: usize) -> Result<Envelope, MessageError> {
    if bytes.len() > max {
        return Err(MessageError::EnvelopeTooLarge {
            len: bytes.len(),
            max,
        });
    }
    Envelope::decode(bytes).map_err(|e| MessageError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope::{Body, ErrorCode, RError};
    use crate::generated::v1::{PairStep, TPair, TPublish, TVersion};
    use pretty_assertions::assert_eq;

    fn roundtrip(envelope: Envelope) {
        let bytes = encode(&envelope).expect("encode");
        let decoded = decode(&bytes, MAX_ENVELOPE_BYTES).expect("decode");
        assert_eq!(envelope, decoded);
    }

    #[test]
    fn round_trips_t_version() {
        roundtrip(Envelope {
            tag: 7,
            body: Some(Body::TVersion(TVersion {
                version: "quickring.v1".into(),
                max_envelope_size: MAX_ENVELOPE_BYTES as u32,
            })),
        });
    }

    #[test]
    fn round_trips_t_publish_with_opaque_payload() {
        roundtrip(Envelope {
            tag: 42,
            body: Some(Body::TPublish(TPublish {
                topic: "account/1/broadcast".into(),
                payload: b"hello quickring".to_vec(),
                client_message_id: Some("cmid-1".into()),
                payload_type: Some("post".into()),
                retention_class: crate::generated::v1::RetentionClass::Unknown as i32,
                retention_key: None,
            })),
        });
    }

    #[test]
    fn round_trips_nested_oneof_t_pair() {
        roundtrip(Envelope {
            tag: 3,
            body: Some(Body::TPair(TPair {
                step: PairStep::Initiate as i32,
                step_body: None,
            })),
        });
    }

    #[test]
    fn round_trips_r_error_with_canonical_error_code() {
        roundtrip(Envelope {
            tag: 9,
            body: Some(Body::RError(RError {
                code: ErrorCode::TagInUse as i32,
                message: "tag already in use".into(),
                details: vec![1, 2, 3],
            })),
        });
    }

    #[test]
    fn round_trips_a_delivery_with_tag_zero() {
        roundtrip(Envelope {
            tag: 0,
            body: Some(Body::DDeliver(crate::generated::v1::DDeliver {
                subscription_id: "sub-1".into(),
                topic: "account/1/broadcast".into(),
                message_id: "msg-1".into(),
                sender_device_id: "dev-1".into(),
                sender_account_id: "acct-1".into(),
                retained: false,
                server_time_ms: 1_730_000_000_000,
                payload: b"payload".to_vec(),
                payload_type: None,
            })),
        });
    }

    #[test]
    fn empty_body_round_trips_as_none() {
        // An Envelope with no oneof arm set is a structurally valid (if
        // semantically malformed per spec §1) frame — decode must not
        // panic or fabricate a variant.
        roundtrip(Envelope { tag: 0, body: None });
    }

    #[test]
    fn oversize_frame_is_rejected_before_decode() {
        let oversized = vec![0u8; MAX_ENVELOPE_BYTES + 1];
        let err = decode(&oversized, MAX_ENVELOPE_BYTES).expect_err("must reject oversize frame");
        assert!(matches!(
            err,
            MessageError::EnvelopeTooLarge { len, max }
                if len == MAX_ENVELOPE_BYTES + 1 && max == MAX_ENVELOPE_BYTES
        ));
    }

    #[test]
    fn oversize_rejection_happens_before_any_parse_attempt() {
        // Garbage bytes that would also fail to parse as a valid Envelope —
        // proves the size check runs first (a parse failure would report a
        // different error variant).
        let garbage = vec![0xFFu8; MAX_ENVELOPE_BYTES + 16];
        let err = decode(&garbage, MAX_ENVELOPE_BYTES).expect_err("must reject");
        assert!(matches!(err, MessageError::EnvelopeTooLarge { .. }));
    }

    #[test]
    fn malformed_bytes_within_the_size_limit_are_a_decode_error() {
        let garbage = vec![0xFFu8; 8];
        let err = decode(&garbage, MAX_ENVELOPE_BYTES).expect_err("must reject garbage");
        assert!(matches!(err, MessageError::Decode(_)));
    }
}

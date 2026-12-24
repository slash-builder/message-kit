//! The four wire items added to `quickring.v1` since 0.2.1, each checked at the byte level through the public API:
//!
//! * `RVersion.hello_pop_format` (field 5, `uint32`),
//! * `TCatchUp.after_message_id` (field 4, `optional string`),
//! * `RCatchUp.cursor_applied` (field 4, `bool`),
//! * `ErrorCode::CatchupCursorInvalid` (`RError.code` = 31).
//!
//! All four are additive on the wire. For each this file checks, with bytes written out by hand (not produced by the
//! code under test):
//!
//! 1. the new field encodes to exactly the expected bytes and round-trips;
//! 2. a message with the new field at its default encodes to exactly the bytes 0.2.1 produced for it. Those are the
//!    committed golden vectors, which did not change in this release, so the comparison is against the old bytes
//!    themselves;
//! 3. bytes produced before the field existed decode with the new field at its default.
//!
//! `tools/wire-diff` checks the same things against the real published 0.2.1 crate on randomly generated messages.

use message_kit::messages::{ErrorCode, RCatchUp, RError, RVersion, TCatchUp};
use message_kit::{decode, encode, Body, Envelope, MAX_ENVELOPE_BYTES};

fn golden(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{name}.bin"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn decode_ok(bytes: &[u8]) -> Envelope {
    decode(bytes, MAX_ENVELOPE_BYTES).expect("decodes")
}

fn envelope(tag: u32, body: Body) -> Envelope {
    Envelope {
        tag,
        body: Some(body),
    }
}

// ---------------------------------------------------------------------------
// RVersion.hello_pop_format = 5
// ---------------------------------------------------------------------------

fn r_version(hello_pop_format: u32) -> RVersion {
    RVersion {
        version: "quickring.v1".into(),
        max_envelope_size: 1 << 20,
        hello_challenge: vec![0xde, 0xad],
        server_version: String::new(),
        hello_pop_format,
    }
}

/// The 0.2.1 encoding of `r_version(0)` inside an envelope with tag 1, written out: tag = 1; body arm 11 (`RVersion`)
/// holding version, max_envelope_size and hello_challenge.
const R_VERSION_BODY_BEFORE: &[u8] = &[
    0x0a, 0x0c, b'q', b'u', b'i', b'c', b'k', b'r', b'i', b'n', b'g', b'.', b'v',
    b'1', // 1: version
    0x10, 0x80, 0x80, 0x40, // 2: max_envelope_size = 1 MiB
    0x1a, 0x02, 0xde, 0xad, // 3: hello_challenge
];

fn r_version_envelope_bytes(body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x08, 0x01, 0x5a, body.len() as u8];
    out.extend_from_slice(body);
    out
}

#[test]
fn hello_pop_format_is_field_5_varint() {
    let mut expected_body = R_VERSION_BODY_BEFORE.to_vec();
    expected_body.extend_from_slice(&[0x28, 0x01]); // field 5, varint, 1
    let expected = r_version_envelope_bytes(&expected_body);

    let env = envelope(1, Body::RVersion(r_version(1)));
    assert_eq!(encode(&env).expect("encodes").as_ref(), &expected[..]);
    assert_eq!(decode_ok(&expected), env);

    // A larger value takes a multi-byte varint and survives.
    let big = envelope(1, Body::RVersion(r_version(300)));
    let bytes = encode(&big).expect("encodes");
    assert!(bytes.ends_with(&[0x28, 0xac, 0x02]));
    assert_eq!(decode_ok(&bytes), big);
}

#[test]
fn hello_pop_format_zero_encodes_as_before_and_old_bytes_decode_as_zero() {
    let old_bytes = r_version_envelope_bytes(R_VERSION_BODY_BEFORE);
    let env = envelope(1, Body::RVersion(r_version(0)));

    // Format 0 is the proto3 default: not on the wire, so the bytes are exactly what 0.2.1 produced.
    assert_eq!(encode(&env).expect("encodes").as_ref(), &old_bytes[..]);

    match decode_ok(&old_bytes).body {
        Some(Body::RVersion(v)) => assert_eq!(v.hello_pop_format, 0),
        other => panic!("not an RVersion: {other:?}"),
    }
}

#[test]
fn a_committed_0_2_1_r_version_decodes_with_format_zero_and_re_encodes_unchanged() {
    let old = golden("r_version");
    match decode_ok(&old).body {
        Some(Body::RVersion(v)) => assert_eq!(v.hello_pop_format, 0),
        other => panic!("not an RVersion: {other:?}"),
    }
    assert_eq!(
        encode(&decode_ok(&old)).expect("encodes").as_ref(),
        &old[..]
    );
}

// ---------------------------------------------------------------------------
// TCatchUp.after_message_id = 4
// ---------------------------------------------------------------------------

fn t_catchup(after_message_id: Option<&str>) -> TCatchUp {
    TCatchUp {
        subscription_id: "s".into(),
        since_ms: 5,
        limit: 0,
        after_message_id: after_message_id.map(Into::into),
    }
}

/// `t_catchup(None)` as 0.2.1 encoded it, inside an envelope with tag 9 (arm 30).
const T_CATCHUP_BEFORE: &[u8] = &[
    0x08, 0x09, 0xf2, 0x01, 0x05, // tag = 9; arm 30, 5 bytes
    0x0a, 0x01, b's', // 1: subscription_id
    0x10, 0x05, // 2: since_ms = 5
];

#[test]
fn after_message_id_is_field_4_string_and_presence_is_kept() {
    // Present with a value.
    let mut with_value = T_CATCHUP_BEFORE.to_vec();
    with_value[4] += 5;
    with_value.extend_from_slice(&[0x22, 0x03, b'a', b'b', b'c']);
    let env = envelope(9, Body::TCatchup(t_catchup(Some("abc"))));
    assert_eq!(encode(&env).expect("encodes").as_ref(), &with_value[..]);
    assert_eq!(decode_ok(&with_value), env);

    // Present and empty is NOT the same as absent: the field is on the wire with a zero length, and decodes back to
    // `Some("")`. The cursor (T, "") means "server_time_ms >= T"; absent means "> T".
    let mut empty = T_CATCHUP_BEFORE.to_vec();
    empty[4] += 2;
    empty.extend_from_slice(&[0x22, 0x00]);
    let env = envelope(9, Body::TCatchup(t_catchup(Some(""))));
    assert_eq!(encode(&env).expect("encodes").as_ref(), &empty[..]);
    match decode_ok(&empty).body {
        Some(Body::TCatchup(t)) => assert_eq!(t.after_message_id.as_deref(), Some("")),
        other => panic!("not a TCatchUp: {other:?}"),
    }
    assert_ne!(empty, T_CATCHUP_BEFORE);
}

#[test]
fn after_message_id_absent_encodes_as_before_and_old_bytes_decode_as_absent() {
    let env = envelope(9, Body::TCatchup(t_catchup(None)));
    assert_eq!(encode(&env).expect("encodes").as_ref(), T_CATCHUP_BEFORE);

    match decode_ok(T_CATCHUP_BEFORE).body {
        Some(Body::TCatchup(t)) => assert_eq!(t.after_message_id, None),
        other => panic!("not a TCatchUp: {other:?}"),
    }

    let old = golden("t_catchup");
    match decode_ok(&old).body {
        Some(Body::TCatchup(t)) => assert_eq!(t.after_message_id, None),
        other => panic!("not a TCatchUp: {other:?}"),
    }
    assert_eq!(
        encode(&decode_ok(&old)).expect("encodes").as_ref(),
        &old[..]
    );
}

// ---------------------------------------------------------------------------
// RCatchUp.cursor_applied = 4
// ---------------------------------------------------------------------------

fn r_catchup(cursor_applied: bool) -> RCatchUp {
    RCatchUp {
        deliveries: Vec::new(),
        has_more: true,
        server_time_ms: 7,
        cursor_applied,
    }
}

/// `r_catchup(false)` as 0.2.1 encoded it, inside an envelope with tag 9 (arm 31).
const R_CATCHUP_BEFORE: &[u8] = &[
    0x08, 0x09, 0xfa, 0x01, 0x04, // tag = 9; arm 31, 4 bytes
    0x10, 0x01, // 2: has_more = true
    0x18, 0x07, // 3: server_time_ms = 7
];

#[test]
fn cursor_applied_is_field_4_bool() {
    let mut expected = R_CATCHUP_BEFORE.to_vec();
    expected[4] += 2;
    expected.extend_from_slice(&[0x20, 0x01]);
    let env = envelope(9, Body::RCatchup(r_catchup(true)));
    assert_eq!(encode(&env).expect("encodes").as_ref(), &expected[..]);
    assert_eq!(decode_ok(&expected), env);
}

#[test]
fn cursor_applied_false_encodes_as_before_and_old_bytes_decode_as_false() {
    let env = envelope(9, Body::RCatchup(r_catchup(false)));
    assert_eq!(encode(&env).expect("encodes").as_ref(), R_CATCHUP_BEFORE);

    match decode_ok(R_CATCHUP_BEFORE).body {
        Some(Body::RCatchup(r)) => assert!(!r.cursor_applied),
        other => panic!("not an RCatchUp: {other:?}"),
    }

    let old = golden("r_catchup");
    match decode_ok(&old).body {
        Some(Body::RCatchup(r)) => assert!(!r.cursor_applied),
        other => panic!("not an RCatchUp: {other:?}"),
    }
    assert_eq!(
        encode(&decode_ok(&old)).expect("encodes").as_ref(),
        &old[..]
    );
}

// ---------------------------------------------------------------------------
// ErrorCode::CatchupCursorInvalid = 31
// ---------------------------------------------------------------------------

#[test]
fn catchup_cursor_invalid_is_error_code_31() {
    assert_eq!(ErrorCode::CatchupCursorInvalid as i32, 31);
    assert_eq!(
        ErrorCode::try_from(31).expect("known"),
        ErrorCode::CatchupCursorInvalid
    );
    assert_eq!(
        ErrorCode::CatchupCursorInvalid.as_str_name(),
        "CATCHUP_CURSOR_INVALID"
    );
    assert_eq!(
        ErrorCode::from_str_name("CATCHUP_CURSOR_INVALID"),
        Some(ErrorCode::CatchupCursorInvalid)
    );
    // The neighbouring codes did not move.
    assert_eq!(ErrorCode::CatchupHorizonExceeded as i32, 30);

    // On the wire: RError (arm 99, field 99 => tag bytes 0x9a 0x06), code in field 1.
    let env = envelope(
        3,
        Body::RError(RError {
            code: 31,
            ..Default::default()
        }),
    );
    let expected = [0x08, 0x03, 0x9a, 0x06, 0x02, 0x08, 0x1f];
    assert_eq!(encode(&env).expect("encodes").as_ref(), &expected[..]);
    match decode_ok(&expected).body {
        Some(Body::RError(e)) => {
            assert_eq!(e.code, 31);
            assert_eq!(e.code(), ErrorCode::CatchupCursorInvalid);
        }
        other => panic!("not an RError: {other:?}"),
    }
}

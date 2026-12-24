//! **The wire-compat gate.** A fixed corpus of `Envelope`s — one per
//! envelope arm the canonical `quickring.v1` schema defines, plus the
//! degenerate cases — each of which must
//!
//! 1. encode **byte-identically** to a committed golden `.bin`, and
//! 2. decode from that same `.bin` back to the identical value.
//!
//! ## Why this exists
//!
//! `fabric-kit`, the hub, the gateway and Courier all speak `quickring.v1`
//! **today**, from their own vendored copies of the schema. When
//! `fabric-kit` stops generating its own envelope types and consumes
//! message-kit's instead, the invariant that has to hold is not
//! "the code compiles" but **"the bytes on the wire did not move."** These
//! goldens are that proof, and this suite is the gate the extraction sits
//! behind.
//!
//! A golden byte moving is therefore never a test to update — it is a
//! **wire change**, and it needs a ruling from the maintainer and
//! a coordinated bump (see `docs/messagekit-protocol.md` §8), not a
//! re-bless.
//!
//! ## This is an external consumer
//!
//! Everything below is imported through the crate's **public** surface —
//! the root re-exports plus the `messages` façade — with nothing reached
//! through `message_kit::generated` (private) or any deep module path. That
//! is deliberate and is the lock bar: if a future vector cannot be written
//! against the public surface alone, `lib.rs` is what gets fixed, not this
//! file. (An earlier lesson: an in-crate suite passed 27/27
//! while no external caller could construct a single request body.)
//!
//! ## Re-blessing
//!
//! `MESSAGEKIT_BLESS_GOLDEN=1 cargo test --test golden_vectors` rewrites
//! every `.bin`. Read the paragraph above before you do.

use std::path::{Path, PathBuf};

use message_kit::messages::{
    r_pair, t_hello, t_pair, ClientInfo, DDeliver, DPairClaim, DPairResult, DPresence,
    DSessionRevoked, DevicePresence, ErrorCode, PairCredentials, PairOutcome, PairStep,
    PairingAttestation, PresenceState, RCatchUp, RError, RHello, RPair, RPairClaimed,
    RPairComplete, RPairInitiated, RPing, RPublish, RRoster, RSubscribe, RUnsubscribe, RVersion,
    RetentionClass, RosterEntry, SessionRevokeReason, TCatchUp, THello, TPair, TPairApprove,
    TPairClaim, TPairInitiate, TPing, TPublish, TRoster, TSubscribe, TUnsubscribe, TVersion,
    TransitionAttestation,
};
use message_kit::{decode, encode, Body, Envelope, Kind, MAX_ENVELOPE_BYTES, WIRE_PROTOCOL};

// ---------------------------------------------------------------------------
// The corpus
// ---------------------------------------------------------------------------

/// One golden vector: a stable file name and the exact `Envelope` it pins.
struct Vector {
    name: &'static str,
    envelope: Envelope,
}

fn v(name: &'static str, tag: u32, body: Body) -> Vector {
    Vector {
        name,
        envelope: Envelope {
            tag,
            body: Some(body),
        },
    }
}

fn client_info() -> ClientInfo {
    ClientInfo {
        platform: "linux-headless".into(),
        sdk_name: "quickring-rust".into(),
        sdk_version: "0.1.0".into(),
        app_name: "golden".into(),
    }
}

fn delivery(message_id: &str) -> DDeliver {
    DDeliver {
        subscription_id: "sub-01HZY".into(),
        topic: "account/acct-1/feed".into(),
        message_id: message_id.into(),
        sender_device_id: "dev-1".into(),
        sender_account_id: "acct-1".into(),
        retained: false,
        server_time_ms: 1_730_000_000_123,
        payload: b"\x00\x01\x02sealed-ciphertext\xff".to_vec(),
        payload_type: Some("post".into()),
    }
}

/// Deliberately covers, across the corpus as a whole: every envelope arm;
/// both nested step-oneofs in all of their arms; `optional` fields both set
/// and unset; repeated fields both populated and empty; non-ASCII and
/// non-UTF8-adjacent `bytes`; negative and large `int64`s; the zero value
/// of an enum (which proto3 does not encode) and a non-zero one (which it
/// does); tag 0 vs non-zero; and an entirely empty body.
fn corpus() -> Vec<Vector> {
    vec![
        // --- Session lifecycle: arms 10–15 -------------------------------
        v(
            "t_version",
            1,
            Body::TVersion(TVersion {
                version: WIRE_PROTOCOL.into(),
                max_envelope_size: MAX_ENVELOPE_BYTES as u32,
            }),
        ),
        v(
            "r_version",
            1,
            Body::RVersion(RVersion {
                version: WIRE_PROTOCOL.into(),
                max_envelope_size: MAX_ENVELOPE_BYTES as u32,
                hello_challenge: vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x7f],
                // Ratified 2026-08-20: diagnostic only, never negotiation.
                server_version: "0.4.2+9f1c2ab".into(),
                // Format 0 is not encoded: this vector's bytes are what a hub that predates the field sent.
                hello_pop_format: 0,
            }),
        ),
        v(
            "r_version_hello_pop_format",
            1,
            Body::RVersion(RVersion {
                version: WIRE_PROTOCOL.into(),
                max_envelope_size: MAX_ENVELOPE_BYTES as u32,
                hello_challenge: vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x7f],
                server_version: "0.4.2+9f1c2ab".into(),
                // Format 1: the same message as `r_version` plus field 5.
                hello_pop_format: 1,
            }),
        ),
        v(
            "t_hello_bearer",
            2,
            Body::THello(THello {
                auth: Some(t_hello::Auth::BearerToken("tok_live_abc123".into())),
                device_id: "dev-1".into(),
                resume_token: Some(vec![0x01, 0x02, 0x03]),
                client_info: Some(client_info()),
                device_key_signature: vec![0xa5; 64],
            }),
        ),
        v(
            "t_hello_no_auth_no_resume",
            3,
            Body::THello(THello {
                // `auth` unset and `resume_token` absent — the shape a
                // first-contact client sends. Proves the optional/oneof
                // absence encoding is pinned too, not just the present one.
                auth: None,
                device_id: "dev-2".into(),
                resume_token: None,
                client_info: None,
                device_key_signature: Vec::new(),
            }),
        ),
        v(
            "r_hello",
            2,
            Body::RHello(RHello {
                session_id: "sess-7".into(),
                account_id: "acct-1".into(),
                resume_token: vec![0x10, 0x20, 0x30, 0x40],
                presence_digest: vec![
                    DevicePresence {
                        device_id: "dev-2".into(),
                        state: PresenceState::PresenceOnline as i32,
                        last_seen_ms: 1_730_000_000_000,
                        client_info: Some(client_info()),
                    },
                    DevicePresence {
                        device_id: "dev-3".into(),
                        // Zero-valued enum: proto3 does not encode it. Pinned
                        // on purpose.
                        state: PresenceState::PresenceUnknown as i32,
                        last_seen_ms: 0,
                        client_info: None,
                    },
                ],
                server_time_ms: 1_730_000_000_456,
            }),
        ),
        v("t_ping", 4, Body::TPing(TPing { client_time_ms: 1 })),
        v(
            "r_ping",
            4,
            Body::RPing(RPing {
                server_time_ms: 1_730_000_000_789,
                client_time_ms: 1,
            }),
        ),
        // --- Topic operations: arms 20–25 --------------------------------
        v(
            "t_subscribe",
            5,
            // Forward-only by construction. `since_ms` (field 2) is
            // `reserved` in the canonical schema and does not exist here.
            Body::TSubscribe(TSubscribe {
                topic: "account/acct-1/feed".into(),
            }),
        ),
        v(
            "r_subscribe",
            5,
            Body::RSubscribe(RSubscribe {
                subscription_id: "sub-01HZY".into(),
                topic: "account/acct-1/feed".into(),
                server_time_ms: 1_730_000_001_000,
            }),
        ),
        v(
            "t_unsubscribe",
            6,
            Body::TUnsubscribe(TUnsubscribe {
                subscription_id: "sub-01HZY".into(),
            }),
        ),
        v("r_unsubscribe", 6, Body::RUnsubscribe(RUnsubscribe {})),
        v(
            "t_publish",
            7,
            Body::TPublish(TPublish {
                topic: "account/acct-1/feed".into(),
                payload: b"\x00\x01\x02sealed-ciphertext\xff".to_vec(),
                client_message_id: Some("cmid-1".into()),
                payload_type: Some("bitchain_ref".into()),
                retention_class: RetentionClass::Unknown as i32,
                retention_key: None,
            }),
        ),
        v(
            "t_publish_minimal",
            8,
            Body::TPublish(TPublish {
                topic: "account/acct-1/feed".into(),
                payload: Vec::new(),
                client_message_id: None,
                payload_type: None,
                retention_class: RetentionClass::Unknown as i32,
                retention_key: None,
            }),
        ),
        v(
            "r_publish",
            7,
            Body::RPublish(RPublish {
                message_id: "01HZYQ4M8N3K2P7R5T9V1W6X0Z".into(),
                server_time_ms: 1_730_000_001_500,
            }),
        ),
        // --- Offline catch-up: arms 30–31 --------------------------------
        v(
            "t_catchup",
            9,
            Body::TCatchup(TCatchUp {
                subscription_id: "sub-01HZY".into(),
                since_ms: 1_730_000_000_000,
                limit: 100,
                // Absent: this vector's bytes are what a client that predates the field sent.
                after_message_id: None,
            }),
        ),
        v(
            "t_catchup_after_message_id",
            9,
            Body::TCatchup(TCatchUp {
                subscription_id: "sub-01HZY".into(),
                since_ms: 1_730_000_000_000,
                limit: 100,
                after_message_id: Some("01HZYQ4M8N3K2P7R5T9V1W6X0Z".into()),
            }),
        ),
        v(
            // Presence is significant (`TCatchUp.after_message_id`): present-and-empty is a different cursor from
            // absent, and it encodes as the field with a zero length, not as nothing.
            "t_catchup_after_message_id_empty",
            9,
            Body::TCatchup(TCatchUp {
                subscription_id: "sub-01HZY".into(),
                since_ms: 1_730_000_000_000,
                limit: 100,
                after_message_id: Some(String::new()),
            }),
        ),
        v(
            "r_catchup",
            9,
            Body::RCatchup(RCatchUp {
                deliveries: vec![delivery("msg-1"), delivery("msg-2")],
                has_more: true,
                server_time_ms: 1_730_000_002_000,
                // False is not encoded: this vector's bytes are what a hub that predates the field sent.
                cursor_applied: false,
            }),
        ),
        v(
            "r_catchup_cursor_applied",
            9,
            Body::RCatchup(RCatchUp {
                deliveries: vec![delivery("msg-1"), delivery("msg-2")],
                has_more: true,
                server_time_ms: 1_730_000_002_000,
                cursor_applied: true,
            }),
        ),
        // --- Device pairing: arms 40–41 ----------------------------------
        v(
            "t_pair_initiate",
            10,
            Body::TPair(TPair {
                step: PairStep::Initiate as i32,
                step_body: Some(t_pair::StepBody::Initiate(TPairInitiate {
                    label: "kitchen display".into(),
                })),
            }),
        ),
        v(
            "t_pair_claim",
            11,
            Body::TPair(TPair {
                step: PairStep::Claim as i32,
                step_body: Some(t_pair::StepBody::Claim(TPairClaim {
                    pair_session_id: "pair-01HZY".into(),
                    new_device_pubkey: vec![0x11; 32],
                    client_info: Some(client_info()),
                    proposed_device_name: "Kitchen".into(),
                    new_device_sealing_pubkey: vec![0x22; 32],
                    new_device_sealing_binding_sig: vec![0x33; 64],
                    sealing_created_at_ms: 1_730_000_003_000,
                })),
            }),
        ),
        v(
            "t_pair_approve",
            12,
            Body::TPair(TPair {
                step: PairStep::Approve as i32,
                step_body: Some(t_pair::StepBody::Approve(TPairApprove {
                    pair_session_id: "pair-01HZY".into(),
                    signature: vec![0x44; 64],
                    signed_at_ms: 1_730_000_004_000,
                })),
            }),
        ),
        v(
            "r_pair_initiated",
            10,
            Body::RPair(RPair {
                step: PairStep::Initiate as i32,
                step_body: Some(r_pair::StepBody::Initiated(RPairInitiated {
                    pair_session_id: "pair-01HZY".into(),
                    qr_payload: "quickring://pair?s=01HZY&e=wss%3A%2F%2Fhub".into(),
                    expires_at_ms: 1_730_000_060_000,
                })),
            }),
        ),
        v(
            "r_pair_claimed",
            11,
            // The reference case for "one T, one R, and the real outcome
            // arrives later as a D on tag 0": this R carries NO credentials.
            Body::RPair(RPair {
                step: PairStep::Claim as i32,
                step_body: Some(r_pair::StepBody::Claimed(RPairClaimed {
                    pair_session_id: "pair-01HZY".into(),
                    expires_at_ms: 1_730_000_060_000,
                })),
            }),
        ),
        v(
            "r_pair_complete",
            12,
            Body::RPair(RPair {
                step: PairStep::Approve as i32,
                step_body: Some(r_pair::StepBody::Complete(RPairComplete {
                    new_device_id: "dev-9".into(),
                    new_device_name: "Kitchen".into(),
                })),
            }),
        ),
        // --- Roster read: arms 50–51 -------------------------------------
        v(
            "t_roster_whole",
            13,
            // Empty `device_ids` MEANS the whole roster, and is the form a
            // client wrapping for a peer should send (it does not disclose
            // the wrap target to the hub). An empty repeated field encodes
            // to nothing, so this vector also pins that.
            Body::TRoster(TRoster {
                device_ids: Vec::new(),
            }),
        ),
        v(
            "t_roster_named",
            14,
            Body::TRoster(TRoster {
                device_ids: vec!["dev-2".into(), "dev-3".into()],
            }),
        ),
        v(
            "r_roster",
            13,
            Body::RRoster(RRoster {
                entries: vec![
                    RosterEntry {
                        device_id: "dev-2".into(),
                        ed25519_pubkey: vec![0x55; 32],
                        x25519_pubkey: vec![0x66; 32],
                        sealing_binding_sig: vec![0x77; 64],
                        sealing_created_at_ms: 1_730_000_005_000,
                        attestation: Some(PairingAttestation {
                            version: 2,
                            approver_device_id: "dev-1".into(),
                            approver_pubkey: vec![0x88; 32],
                            signature: vec![0x99; 64],
                            signed_at_ms: 1_730_000_006_000,
                        }),
                    },
                    RosterEntry {
                        // Pre-F6 device: no sealing key, no attestation. All
                        // three sealing fields absent together, per the
                        // schema's all-or-nothing rule.
                        device_id: "dev-3".into(),
                        ed25519_pubkey: vec![0xaa; 32],
                        x25519_pubkey: Vec::new(),
                        sealing_binding_sig: Vec::new(),
                        sealing_created_at_ms: 0,
                        attestation: None,
                    },
                ],
                household_authority_root_pubkey: vec![0xbb; 32],
                authority_transition: Some(TransitionAttestation {
                    approver_device_id: "device-0".into(),
                    approver_pubkey: vec![0xcc; 32],
                    household_authority_root_pubkey: vec![0xdd; 32],
                    signature: vec![0xee; 64],
                    signed_at_ms: 1_730_000_007_000,
                }),
                truncated: true,
                server_time_ms: 1_730_000_008_000,
            }),
        ),
        // --- Error: arm 99 (the base layer's own) ------------------------
        v(
            "r_error",
            15,
            Body::RError(RError {
                code: ErrorCode::MalformedEnvelope as i32,
                message: "tag/kind grammar violation".into(),
                details: vec![0x01, 0x02],
            }),
        ),
        v(
            "r_error_catchup_cursor_invalid",
            17,
            Body::RError(RError {
                code: ErrorCode::CatchupCursorInvalid as i32,
                message: "after_message_id is not a canonical ULID".into(),
                details: Vec::new(),
            }),
        ),
        v(
            "r_error_unknown_code_zero",
            16,
            // ERROR_UNKNOWN = 0 with empty strings: the whole message
            // encodes to nothing but its envelope framing. A degenerate
            // shape worth pinning precisely because it is easy to get wrong.
            Body::RError(RError {
                code: ErrorCode::ErrorUnknown as i32,
                message: String::new(),
                details: Vec::new(),
            }),
        ),
        // --- Deliveries: arms 100–105. Tag is ALWAYS 0. ------------------
        v("d_deliver", 0, Body::DDeliver(delivery("msg-1"))),
        v(
            "d_presence",
            0,
            Body::DPresence(DPresence {
                device_id: "dev-2".into(),
                account_id: "acct-1".into(),
                state: PresenceState::PresenceAway as i32,
                last_seen_ms: 1_730_000_009_000,
                client_info: None,
            }),
        ),
        v(
            "d_pair_claim",
            0,
            Body::DPairClaim(DPairClaim {
                pair_session_id: "pair-01HZY".into(),
                new_device_pubkey: vec![0x11; 32],
                proposed_device_name: "Kitchen".into(),
                new_device_client_info: Some(client_info()),
                new_device_sealing_pubkey: vec![0x22; 32],
                new_device_sealing_binding_sig: vec![0x33; 64],
                sealing_created_at_ms: 1_730_000_003_000,
                new_device_id: "dev-9".into(),
            }),
        ),
        v(
            "d_pair_result",
            0,
            Body::DPairResult(DPairResult {
                pair_session_id: "pair-01HZY".into(),
                outcome: PairOutcome::OutcomeApproved as i32,
                credentials: Some(PairCredentials {
                    device_id: "dev-9".into(),
                    account_id: "acct-1".into(),
                    bearer_token: "tok_live_xyz789".into(),
                    resume_token: vec![0x0f, 0x1e, 0x2d],
                }),
            }),
        ),
        v(
            "d_pair_result_rejected",
            0,
            Body::DPairResult(DPairResult {
                pair_session_id: "pair-01HZY".into(),
                outcome: PairOutcome::OutcomeRejected as i32,
                credentials: None,
            }),
        ),
        v(
            "d_session_revoked",
            0,
            Body::DSessionRevoked(DSessionRevoked {
                device_id: "dev-9".into(),
                account_id: "acct-1".into(),
                reason: SessionRevokeReason::RevokedByOwner as i32,
                revoked_at_ms: 1_730_000_010_000,
            }),
        ),
    ]
}

/// The degenerate envelopes, kept out of `corpus()` because they have no
/// `Body` arm and so cannot participate in the arm-coverage guard.
fn degenerate_vectors() -> Vec<Vector> {
    vec![
        Vector {
            name: "empty_body_tag_zero",
            envelope: Envelope { tag: 0, body: None },
        },
        Vector {
            // Structurally valid, semantically malformed (protocol doc §1.3).
            // Encodes to the bare tag field and nothing else.
            name: "empty_body_tag_nonzero",
            envelope: Envelope {
                tag: 4_294_967_295,
                body: None,
            },
        },
    ]
}

// ---------------------------------------------------------------------------
// The arm-coverage guard
// ---------------------------------------------------------------------------

/// Maps a `Body` to the stable arm key the corpus must cover.
///
/// **Deliberately written without a `_ =>` wildcard.** Every other consumer
/// of `Body` is told to use one (adding an envelope arm is additive on the
/// wire but source-breaking for exhaustive matches — see `src/messages.rs`).
/// This one match is the exception on purpose: when the vendored schema
/// grows an arm, *this file must fail to compile*, forcing whoever added it
/// to also add a golden vector. That is the mechanical half of "the corpus
/// covers every arm"; a hand-maintained list would rot silently.
fn arm_key(body: &Body) -> &'static str {
    match body {
        Body::TVersion(_) => "TVersion",
        Body::RVersion(_) => "RVersion",
        Body::THello(_) => "THello",
        Body::RHello(_) => "RHello",
        Body::TPing(_) => "TPing",
        Body::RPing(_) => "RPing",
        Body::TSubscribe(_) => "TSubscribe",
        Body::RSubscribe(_) => "RSubscribe",
        Body::TUnsubscribe(_) => "TUnsubscribe",
        Body::RUnsubscribe(_) => "RUnsubscribe",
        Body::TPublish(_) => "TPublish",
        Body::RPublish(_) => "RPublish",
        Body::TCatchup(_) => "TCatchUp",
        Body::RCatchup(_) => "RCatchUp",
        Body::TPair(_) => "TPair",
        Body::RPair(_) => "RPair",
        Body::TRoster(_) => "TRoster",
        Body::RRoster(_) => "RRoster",
        Body::RError(_) => "RError",
        Body::DDeliver(_) => "DDeliver",
        Body::DPresence(_) => "DPresence",
        Body::DPairClaim(_) => "DPairClaim",
        Body::DPairResult(_) => "DPairResult",
        Body::DSessionRevoked(_) => "DSessionRevoked",
    }
}

/// Every arm `arm_key` knows about. Kept beside it so the two are edited
/// together; the compiler enforces `arm_key`'s completeness, and
/// `the_corpus_covers_every_envelope_arm` enforces this list's.
const ALL_ARMS: &[&str] = &[
    "TVersion",
    "RVersion",
    "THello",
    "RHello",
    "TPing",
    "RPing",
    "TSubscribe",
    "RSubscribe",
    "TUnsubscribe",
    "RUnsubscribe",
    "TPublish",
    "RPublish",
    "TCatchUp",
    "RCatchUp",
    "TPair",
    "RPair",
    "TRoster",
    "RRoster",
    "RError",
    "DDeliver",
    "DPresence",
    "DPairClaim",
    "DPairResult",
    "DSessionRevoked",
];

// ---------------------------------------------------------------------------
// Machinery
// ---------------------------------------------------------------------------

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

fn golden_path(name: &str) -> PathBuf {
    golden_dir().join(format!("{name}.bin"))
}

fn blessing() -> bool {
    std::env::var_os("MESSAGEKIT_BLESS_GOLDEN").is_some()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn all_vectors() -> Vec<Vector> {
    let mut all = corpus();
    all.extend(degenerate_vectors());
    all
}

// ---------------------------------------------------------------------------
// The gate
// ---------------------------------------------------------------------------

#[test]
fn every_vector_encodes_byte_identically_to_its_golden() {
    let bless = blessing();
    if bless {
        std::fs::create_dir_all(golden_dir()).expect("create tests/golden");
    }

    let mut mismatches = Vec::new();

    for Vector { name, envelope } in all_vectors() {
        let encoded = encode(&envelope).expect("encode must succeed");
        let path = golden_path(name);

        if bless {
            std::fs::write(&path, &encoded).expect("write golden");
            continue;
        }

        let golden = std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "missing golden for `{name}` ({}): {e}.\n\
                 A new vector needs its golden committed: re-run with \
                 MESSAGEKIT_BLESS_GOLDEN=1 and commit the .bin.",
                path.display()
            )
        });

        if golden != encoded.as_ref() {
            mismatches.push(format!(
                "  {name}:\n    golden:  {}\n    encoded: {}",
                hex(&golden),
                hex(&encoded)
            ));
        }
    }

    assert!(
        mismatches.is_empty(),
        "\n\n{} golden vector(s) no longer encode to their committed bytes:\n\n{}\n\n\
         THIS IS A WIRE CHANGE, not a stale test. `fabric-kit`, the hub, the gateway\n\
         and Courier all speak quickring.v1 from their own vendored copies; a byte that\n\
         moves here is a byte that moves between shipped implementations.\n\n\
         Do NOT re-bless to make this pass. Take it to the maintainer: it is\n\
         either (a) an unintended consequence of a schema re-vendor -- revert it, or\n\
         (b) a deliberate break, which is a major-version bump with a coordinated\n\
         rollout (docs/messagekit-protocol.md section 8.3), never an in-place edit.\n",
        mismatches.len(),
        mismatches.join("\n")
    );

    assert!(
        !bless,
        "MESSAGEKIT_BLESS_GOLDEN was set: goldens were rewritten and NOT verified. \
         Re-run without it, and read the suite's module doc before committing."
    );
}

#[test]
fn every_golden_decodes_back_to_the_identical_envelope() {
    if blessing() {
        return; // nothing meaningful to check against a just-written file
    }

    for Vector { name, envelope } in all_vectors() {
        let golden = std::fs::read(golden_path(name))
            .unwrap_or_else(|e| panic!("missing golden for `{name}`: {e}"));
        let decoded = decode(&golden, MAX_ENVELOPE_BYTES)
            .unwrap_or_else(|e| panic!("golden `{name}` failed to decode: {e}"));

        assert_eq!(
            decoded, envelope,
            "golden `{name}` decoded to a different value than the corpus defines"
        );
    }
}

#[test]
fn the_corpus_covers_every_envelope_arm() {
    let covered: std::collections::BTreeSet<&'static str> = corpus()
        .iter()
        .map(|vector| {
            arm_key(
                vector
                    .envelope
                    .body
                    .as_ref()
                    .expect("corpus vectors always carry a body"),
            )
        })
        .collect();

    let missing: Vec<&&str> = ALL_ARMS.iter().filter(|a| !covered.contains(**a)).collect();
    assert!(
        missing.is_empty(),
        "no golden vector covers: {missing:?}. Every envelope arm must be pinned — \
         that is what makes this suite a wire-compat gate rather than a spot check."
    );

    // The count is asserted too, so an arm added to `arm_key` (which the
    // compiler forces) but forgotten in `ALL_ARMS` still fails here.
    assert_eq!(
        ALL_ARMS.len(),
        24,
        "the v1 envelope has 24 arms (docs/messagekit-protocol.md appendix A). \
         If that changed, the schema grew -- which is a protocol decision, not a \
         constant to bump."
    );
}

#[test]
fn every_vector_obeys_the_tag_kind_biconditional() {
    for Vector { name, envelope } in corpus() {
        let body = envelope.body.as_ref().expect("corpus body");
        let kind = body.kind();
        assert!(
            kind.tag_is_valid(envelope.tag),
            "corpus vector `{name}` violates tag == 0 <=> Delivery: \
             tag {} with {kind:?}",
            envelope.tag
        );
        if kind == Kind::Delivery {
            assert_eq!(envelope.tag, 0, "`{name}` is a D* and must be on tag 0");
        } else {
            assert_ne!(
                envelope.tag, 0,
                "`{name}` is not a D* and must not be tag 0"
            );
        }
    }
}

#[test]
fn no_golden_exceeds_the_frame_ceiling() {
    for Vector { name, envelope } in all_vectors() {
        let encoded = encode(&envelope).expect("encode");
        assert!(
            encoded.len() <= MAX_ENVELOPE_BYTES,
            "`{name}` encodes to {} bytes, over the 1 MiB ceiling",
            encoded.len()
        );
    }
}

#[test]
fn the_wire_constants_are_pinned() {
    // These two are wire facts, not crate metadata. WIRE_PROTOCOL changes
    // only at the planned package rename (a coordinated break); MAX_ENVELOPE_BYTES is a hard
    // ceiling both transports share.
    assert_eq!(WIRE_PROTOCOL, "quickring.v1");
    assert_eq!(MAX_ENVELOPE_BYTES, 1 << 20);
}

#[test]
fn there_are_no_orphaned_or_duplicate_goldens() {
    if blessing() {
        return;
    }

    let expected: std::collections::BTreeSet<String> =
        all_vectors().iter().map(|v| v.name.to_string()).collect();
    assert_eq!(
        expected.len(),
        all_vectors().len(),
        "two vectors share a name — they would overwrite each other's golden"
    );

    let mut found = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(golden_dir()).expect("tests/golden must exist") {
        let entry = entry.expect("read golden dir");
        let file = entry.file_name().to_string_lossy().to_string();
        if let Some(stem) = file.strip_suffix(".bin") {
            found.insert(stem.to_string());
        }
    }

    let orphaned: Vec<&String> = found.difference(&expected).collect();
    assert!(
        orphaned.is_empty(),
        "tests/golden holds .bin files no vector claims: {orphaned:?}. \
         A removed vector means a retired wire shape — delete the file deliberately."
    );
}

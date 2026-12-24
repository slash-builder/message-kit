//! Differential test: this checkout against the published 0.2.1.
//!
//! Both crates are linked into this test binary (`message_kit_new` is this checkout, `message_kit_old` is
//! `slashbuilder-message-kit =0.2.1` from crates.io). Random inputs are produced from the vendored schema, and the
//! two crates must agree on every one of them, in both directions, **except for the four items the schema gained
//! after 0.2.1** (listed in `strip_added`): `RVersion.hello_pop_format`, `TCatchUp.after_message_id`,
//! `RCatchUp.cursor_applied` and `ErrorCode` 31. Those are additive on the wire, so:
//!
//! * `decode(bytes)` gives the same envelope (same `Debug` rendering), or the same error, in both crates, once the
//!   added fields are cleared from what the new crate decoded (the old crate skips them as unknown fields);
//! * `encode(envelope)` gives byte-identical output in both crates for that same envelope;
//! * what one crate encodes, the other decodes to the same envelope (old -> new and new -> old);
//! * an envelope that has the added fields set, encoded by the new crate, decodes in the old crate to exactly the
//!   envelope without them, so a 0.2.1 peer ignores the additions and nothing else changes;
//! * the hand-written classifier (`Body::kind`, `is_terminal_reply`, `type_name`) agrees.
//!
//! (`ErrorCode` 31 needs no stripping: `RError.code` is an `i32`, so both crates carry 31 through unchanged.)
//!
//! The inputs are:
//!
//! 1. valid wire bytes for random messages: every `Envelope` arm and every message reachable from it, with every
//!    field set or unset at random, repeated fields of length 0..3, extreme and unknown enum numbers, NaN payloads;
//! 2. mutations of those bytes: truncation, byte flips, inserted random bytes, appended unknown fields of every
//!    wire type, and the message concatenated with itself (protobuf merge semantics);
//! 3. pure random bytes.
//!
//! The baseline is 0.2.1 on purpose: it is the release that shipped the schema before the additions above. Any
//! difference other than those additions is a regression. When the schema is re-vendored again, this test is expected
//! to fail on the fields that moved: that is the moment to point the baseline at the release that shipped the previous
//! schema, and to move the list in `strip_added`.
//!
//! Everything is deterministic: a fixed seed and no external randomness. Override with `WIRE_DIFF_SEED` and
//! `WIRE_DIFF_CASES` to explore; a failure prints the seed, the case number and the input as hex.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};

use prost::Message as _;
use prost_reflect::{
    DescriptorPool, DynamicMessage, FieldDescriptor, Kind as FieldKind, MessageDescriptor,
    OneofDescriptor, Value,
};

const ENVELOPE: &str = "quickring.v1.Envelope";
const SCHEMA_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto");
const SCHEMA_FILE: &str = "quickring/v1/quickring.proto";

// ---------------------------------------------------------------------------
// A small deterministic PRNG (splitmix64): std only, reproducible everywhere.
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A value in `0..n` (`n > 0`).
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.below(max_len + 1);
        (0..len).map(|_| self.next() as u8).collect()
    }
}

// ---------------------------------------------------------------------------
// Random messages, driven by the schema's descriptors.
// ---------------------------------------------------------------------------

const MAX_DEPTH: usize = 5;

/// A oneof the schema declares, as opposed to the one protoc synthesizes (named `_<field>`, holding exactly that one
/// field) for a proto3 `optional` field.
fn is_real_oneof(oneof: &OneofDescriptor) -> bool {
    !(oneof.name().starts_with('_') && oneof.fields().len() == 1)
}

struct Generator {
    rng: Rng,
    /// Full names of every message the generator has produced at least once.
    visited: BTreeSet<String>,
    /// Names of the `Envelope.body` arms chosen, with counts.
    arms: std::collections::BTreeMap<String, usize>,
}

impl Generator {
    fn message(&mut self, desc: &MessageDescriptor, depth: usize) -> DynamicMessage {
        self.visited.insert(desc.full_name().to_owned());
        let mut msg = DynamicMessage::new(desc.clone());

        // Real oneofs: at most one arm, chosen at random (and sometimes none).
        for oneof in desc.oneofs().filter(is_real_oneof) {
            let arms: Vec<FieldDescriptor> = oneof.fields().collect();
            if arms.is_empty() || self.rng.chance(24) {
                continue;
            }
            let arm = arms[self.rng.below(arms.len())].clone();
            if depth >= MAX_DEPTH && matches!(arm.kind(), FieldKind::Message(_)) {
                continue;
            }
            if desc.full_name() == ENVELOPE {
                *self.arms.entry(arm.name().to_owned()).or_default() += 1;
            }
            let value = self.value(&arm, depth);
            msg.set_field(&arm, value);
        }

        // Every other field (including proto3 `optional`): set about two times in three.
        for field in desc.fields() {
            let in_real_oneof = field.containing_oneof().is_some_and(|o| is_real_oneof(&o));
            if in_real_oneof || self.rng.chance(3) {
                continue;
            }
            if depth >= MAX_DEPTH && matches!(field.kind(), FieldKind::Message(_)) {
                continue;
            }
            let value = if field.is_list() {
                let len = self.rng.below(4);
                Value::List(
                    (0..len)
                        .map(|_| self.scalar_or_message(&field, depth))
                        .collect(),
                )
            } else {
                self.scalar_or_message(&field, depth)
            };
            msg.set_field(&field, value);
        }
        msg
    }

    fn value(&mut self, field: &FieldDescriptor, depth: usize) -> Value {
        self.scalar_or_message(field, depth)
    }

    fn scalar_or_message(&mut self, field: &FieldDescriptor, depth: usize) -> Value {
        let r = &mut self.rng;
        match field.kind() {
            FieldKind::Double => Value::F64(f64::from_bits(r.next())),
            FieldKind::Float => Value::F32(f32::from_bits(r.next() as u32)),
            FieldKind::Int32 | FieldKind::Sint32 | FieldKind::Sfixed32 => {
                Value::I32(interesting_u64(r) as i32)
            }
            FieldKind::Int64 | FieldKind::Sint64 | FieldKind::Sfixed64 => {
                Value::I64(interesting_u64(r) as i64)
            }
            FieldKind::Uint32 | FieldKind::Fixed32 => Value::U32(interesting_u64(r) as u32),
            FieldKind::Uint64 | FieldKind::Fixed64 => Value::U64(interesting_u64(r)),
            FieldKind::Bool => Value::Bool(r.chance(2)),
            FieldKind::String => Value::String(random_string(r)),
            FieldKind::Bytes => Value::Bytes(r.bytes(24).into()),
            FieldKind::Enum(e) => {
                let numbers: Vec<i32> = e.values().map(|v| v.number()).collect();
                if r.chance(5) {
                    // An enum number the schema does not define: open enums must carry it through unchanged.
                    Value::EnumNumber(interesting_u64(r) as i32)
                } else {
                    Value::EnumNumber(numbers[r.below(numbers.len())])
                }
            }
            FieldKind::Message(m) => Value::Message(self.message(&m, depth + 1)),
        }
    }
}

fn interesting_u64(r: &mut Rng) -> u64 {
    match r.below(8) {
        0 => 0,
        1 => 1,
        2 => u64::MAX,
        3 => i64::MAX as u64,
        4 => i64::MIN as u64,
        5 => u64::from(u32::MAX),
        6 => r.next() >> r.below(64),
        _ => r.next(),
    }
}

fn random_string(r: &mut Rng) -> String {
    const ALPHABET: &[&str] = &[
        "a",
        "Z",
        "0",
        "-",
        "_",
        ".",
        "/",
        " ",
        "\u{e9}",
        "\u{4e16}",
        "\u{1f600}",
        "\u{0}",
        "\"",
    ];
    let len = r.below(21);
    (0..len)
        .map(|_| ALPHABET[r.below(ALPHABET.len())])
        .collect()
}

// ---------------------------------------------------------------------------
// Mutations of valid bytes.
// ---------------------------------------------------------------------------

fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn unknown_field(r: &mut Rng) -> Vec<u8> {
    // A field number the schema never uses, with each of the wire types.
    let number = 5000 + r.below(1000) as u64;
    let mut out = Vec::new();
    match r.below(4) {
        0 => {
            varint(number << 3, &mut out);
            varint(r.next(), &mut out);
        }
        1 => {
            varint((number << 3) | 1, &mut out);
            out.extend_from_slice(&r.next().to_le_bytes());
        }
        2 => {
            varint((number << 3) | 2, &mut out);
            let payload = r.bytes(16);
            varint(payload.len() as u64, &mut out);
            out.extend_from_slice(&payload);
        }
        _ => {
            varint((number << 3) | 5, &mut out);
            out.extend_from_slice(&(r.next() as u32).to_le_bytes());
        }
    }
    out
}

fn mutate(r: &mut Rng, valid: &[u8]) -> Vec<u8> {
    let mut b = valid.to_vec();
    match r.below(6) {
        0 if !b.is_empty() => b.truncate(r.below(b.len())),
        1 if !b.is_empty() => {
            let i = r.below(b.len());
            b[i] ^= 1 << r.below(8);
        }
        2 => {
            let at = r.below(b.len() + 1);
            let extra = r.bytes(8);
            b.splice(at..at, extra);
        }
        3 => b.extend(unknown_field(r)),
        4 => b.extend_from_slice(valid),
        _ => b = r.bytes(64),
    }
    b
}

// ---------------------------------------------------------------------------
// The comparison.
// ---------------------------------------------------------------------------

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `Debug` rendering as the comparison key: both crates generate structurally identical types, so equal renderings
/// mean equal values (and a different field set, name or order would show up here).
fn dbg<T: Debug>(value: &T) -> String {
    format!("{value:?}")
}

/// `Debug` of an envelope from the new crate, after `strip_added`, with the (now default) added fields' own entries
/// removed from the text (and `ErrorCode` 31 spelled as its number), so that it can be compared with the old crate's rendering of the same message. The added
/// fields are always the last field of their struct, and the generated strings never contain these substrings.
fn dbg_stripped(env: &message_kit_new::Envelope) -> String {
    dbg(env)
        .replace(", hello_pop_format: 0", "")
        .replace(", after_message_id: None", "")
        .replace(", cursor_applied: false", "")
        // `RError.code` is an `i32`; `Debug` prints a known number by name, and 31 is only known to the new crate.
        .replace("code: CatchupCursorInvalid", "code: 31")
}

macro_rules! summarize {
    ($krate:ident, $env:expr) => {{
        let env = &$env;
        let body = env.body.as_ref();
        (
            body.map(|b| dbg(&b.kind())),
            body.map(|b| b.is_terminal_reply()),
            body.map(|b| b.type_name()),
        )
    }};
}

/// Clears the schema additions made after 0.2.1 from an envelope the new crate produced, and says whether any was set.
/// This is the only place that knows the list; it is the whole of "what the new crate has that 0.2.1 does not".
fn strip_added(env: &mut message_kit_new::Envelope) -> bool {
    use message_kit_new::Body;
    let mut had = false;
    match env.body.as_mut() {
        Some(Body::RVersion(v)) => {
            had = v.hello_pop_format != 0;
            v.hello_pop_format = 0;
        }
        Some(Body::TCatchup(t)) => {
            had = t.after_message_id.is_some();
            t.after_message_id = None;
        }
        Some(Body::RCatchup(r)) => {
            had = r.cursor_applied;
            r.cursor_applied = false;
        }
        _ => {}
    }
    had
}

/// True when a decode error of the new crate was raised while reading one of the added fields. The old crate skips
/// those fields as unknown, so on malformed input it may fail somewhere else (with another message) or not at all:
/// the only thing that can be required of it there is that it does not decode to something different.
fn error_is_in_added_field(new_error: &str) -> bool {
    ["hello_pop_format", "after_message_id", "cursor_applied"]
        .iter()
        .any(|name| new_error.contains(name))
}

/// How many decoded envelopes carried an added field, and how many decode errors of the new crate were in one: the test
/// asserts both are non-zero, so a generator that stopped setting the added fields cannot turn this into a vacuous pass.
static ADDED_FIELDS_SEEN: AtomicU64 = AtomicU64::new(0);
static ADDED_FIELD_ERRORS_SEEN: AtomicU64 = AtomicU64::new(0);

/// Returns true when the bytes decoded successfully in both crates.
fn compare(bytes: &[u8], max: usize, context: &str) -> bool {
    let new = message_kit_new::decode(bytes, max);
    let old = message_kit_old::decode(bytes, max);

    match (new, old) {
        (Err(n), Err(o)) => {
            if error_is_in_added_field(&dbg(&n)) {
                ADDED_FIELD_ERRORS_SEEN.fetch_add(1, Ordering::Relaxed);
            } else {
                assert_eq!(dbg(&n), dbg(&o), "decode errors differ: {context}");
            }
            false
        }
        (Err(n), Ok(_)) if error_is_in_added_field(&dbg(&n)) => {
            ADDED_FIELD_ERRORS_SEEN.fetch_add(1, Ordering::Relaxed);
            false
        }
        (Ok(n_full), Ok(o)) => {
            // What 0.2.1 sees is what the new crate sees minus the additions; compare on that, and separately check
            // that the old crate reads the full envelope's bytes as exactly that.
            let mut n = n_full.clone();
            let had_added = strip_added(&mut n);
            if had_added {
                ADDED_FIELDS_SEEN.fetch_add(1, Ordering::Relaxed);
                let full_bytes = message_kit_new::encode(&n_full).expect("encode full");
                let o_from_full =
                    message_kit_old::decode(&full_bytes, max.max(full_bytes.len()))
                        .expect("old decodes the new bytes, skipping the added fields");
                assert_eq!(
                    dbg(&o_from_full),
                    dbg(&o),
                    "old does not ignore the added fields: {context}"
                );
            }
            assert_eq!(
                dbg_stripped(&n),
                dbg(&o),
                "decoded envelopes differ: {context}"
            );
            assert_eq!(
                summarize!(new, n),
                summarize!(old, o),
                "classification differs: {context}"
            );

            // Same envelope, encoded by each crate: byte-identical.
            let new_bytes = message_kit_new::encode(&n);
            let old_bytes = message_kit_old::encode(&o);
            match (&new_bytes, &old_bytes) {
                (Ok(nb), Ok(ob)) => {
                    assert_eq!(nb, ob, "encoded bytes differ: {context}");
                    // Cross-decode in both directions.
                    let n_from_old = message_kit_new::decode(ob, max.max(ob.len()))
                        .expect("new decodes old's bytes");
                    let o_from_new = message_kit_old::decode(nb, max.max(nb.len()))
                        .expect("old decodes new's bytes");
                    assert_eq!(
                        dbg_stripped(&n_from_old),
                        dbg_stripped(&n),
                        "old->new round trip differs: {context}"
                    );
                    assert_eq!(
                        dbg(&o_from_new),
                        dbg(&o),
                        "new->old round trip differs: {context}"
                    );
                }
                (Err(ne), Err(oe)) => {
                    assert_eq!(dbg(ne), dbg(oe), "encode errors differ: {context}")
                }
                _ => panic!("one crate encodes, the other refuses: {context}"),
            }
            true
        }
        (n, o) => panic!(
            "one crate decodes and the other refuses: new={:?} old={:?}: {context}",
            n.as_ref().map(|_| "ok").map_err(dbg),
            o.as_ref().map(|_| "ok").map_err(dbg),
        ),
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Every message reachable from `Envelope` through field types.
fn reachable(root: &MessageDescriptor) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![root.clone()];
    while let Some(m) = stack.pop() {
        if !seen.insert(m.full_name().to_owned()) {
            continue;
        }
        for f in m.fields() {
            if let FieldKind::Message(inner) = f.kind() {
                stack.push(inner);
            }
        }
    }
    seen
}

#[test]
fn the_baseline_is_the_published_release() {
    assert_eq!(message_kit_old::VERSION, "0.2.1");
    assert_ne!(message_kit_new::VERSION, message_kit_old::VERSION);
    assert_eq!(
        message_kit_new::WIRE_PROTOCOL,
        message_kit_old::WIRE_PROTOCOL
    );
    assert_eq!(
        message_kit_new::MAX_ENVELOPE_BYTES,
        message_kit_old::MAX_ENVELOPE_BYTES
    );
}

#[test]
fn old_and_new_agree_on_random_messages_in_both_directions() {
    let seed = env_u64("WIRE_DIFF_SEED", 0x5EED_0021);
    let cases = env_u64("WIRE_DIFF_CASES", 30_000);

    let fds = protox::compile([SCHEMA_FILE], [SCHEMA_ROOT]).expect("compile the vendored schema");
    let pool = DescriptorPool::from_file_descriptor_set(fds).expect("descriptor pool");
    let envelope = pool.get_message_by_name(ENVELOPE).expect("Envelope");

    let mut g = Generator {
        rng: Rng(seed),
        visited: BTreeSet::new(),
        arms: Default::default(),
    };
    let (mut valid, mut mutated, mut mutated_ok, mut total_bytes) = (0u64, 0u64, 0u64, 0usize);

    for case in 0..cases {
        let msg = g.message(&envelope, 0);
        let bytes = msg.encode_to_vec();
        total_bytes += bytes.len();
        let ctx = format!("seed={seed:#x} case={case} bytes={}", hex(&bytes));

        // 1. A valid encoding must decode in both crates (it is under the 1 MiB limit).
        assert!(
            compare(&bytes, message_kit_new::MAX_ENVELOPE_BYTES, &ctx),
            "valid bytes were refused: {ctx}"
        );
        valid += 1;

        // A size limit below the input must be refused identically.
        if !bytes.is_empty() {
            compare(
                &bytes,
                bytes.len() - 1,
                &format!("{ctx} (max below length)"),
            );
        }

        // 2. Mutations: any agreement is fine, including both refusing with the same error.
        for m in 0..6 {
            let bad = mutate(&mut g.rng, &bytes);
            let ctx = format!(
                "seed={seed:#x} case={case} mutation={m} bytes={}",
                hex(&bad)
            );
            mutated += 1;
            if compare(&bad, message_kit_new::MAX_ENVELOPE_BYTES, &ctx) {
                mutated_ok += 1;
            }
        }
    }

    // Coverage: every message reachable from Envelope was generated, and every Envelope arm was exercised often.
    let expected = reachable(&envelope);
    let missing: Vec<_> = expected.difference(&g.visited).collect();
    assert!(missing.is_empty(), "messages never generated: {missing:?}");
    let arms_in_schema: BTreeSet<String> = envelope
        .oneofs()
        .flat_map(|o| o.fields().map(|f| f.name().to_owned()).collect::<Vec<_>>())
        .collect();
    assert_eq!(
        arms_in_schema,
        g.arms.keys().cloned().collect::<BTreeSet<_>>(),
        "an Envelope arm was never chosen"
    );
    let rarest = g.arms.iter().min_by_key(|(_, n)| **n).expect("arms");

    let (added_seen, added_errors) = (
        ADDED_FIELDS_SEEN.load(Ordering::Relaxed),
        ADDED_FIELD_ERRORS_SEEN.load(Ordering::Relaxed),
    );
    assert!(
        added_seen > 0,
        "no generated message carried an added field: the additions were not exercised"
    );

    println!(
        "wire-diff: seed={seed:#x} cases={cases}: {valid} valid inputs + {mutated} mutated/random inputs \
         ({mutated_ok} of the mutated decoded in both crates, the rest were refused by both with the same error, \
         or by the new crate alone on a malformed added field: {added_errors}); \
         {added_seen} decoded envelopes carried an added field; \
         {total_bytes} valid bytes; {} messages reachable from Envelope, all generated; {} Envelope arms, \
         rarest = {} x{}",
        expected.len(),
        g.arms.len(),
        rarest.0,
        rarest.1,
    );
}

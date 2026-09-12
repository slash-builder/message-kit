#!/usr/bin/env sh
# Vendored-schema drift gate.
#
# message-kit does not own the wire schema (ADR-0002): it vendors a PINNED
# copy of the canonical `quickring.v1` schema and generates its bindings
# from it. Two ways that can silently go wrong, and this script closes
# both:
#
#   1. LOCAL DRIFT — someone edits the vendored copy in this repo. That is
#      always a bug: the fix belongs upstream, in the canonical repo, and
#      comes back here as a re-vendor. Checked ALWAYS, offline, by
#      comparing the file against the recorded sha256 pin. This is the
#      check CI runs, and it is also enforced from `cargo test`
#      (tests/vendored_proto_pin.rs) so a local `make test` catches it too.
#
#   2. UPSTREAM DRIFT — the canonical schema moved ahead of our pin. That
#      is NOT a build failure on a PR (a pinned vendor is the point; picking
#      up a new canonical revision is a deliberate act with a CHANGELOG
#      entry and, potentially, a golden-vector update). Checked with
#      `--remote`, which fetches the canonical file and reports whether we
#      are behind.
#
#      `--strict` additionally EXITS NON-ZERO when behind. That mode exists
#      for a scheduled job, not for PR CI, and it exists because of a real
#      twice-realized failure: on 2026-09-12 this repo was found 15 days and
#      two substantive schema changes behind canonical (the whole
#      RetentionClass change, `DDeliver.retained`, the RError details
#      types). The offline check passed the entire time and was correct to —
#      the vendored copy did match its pin. `--remote` would have said so on
#      any day of those 15, and nothing ran it.
#
#      A pinned vendor being deliberate is not the same as being unexamined.
#      Keep the PR check non-blocking; make the question get asked.
#
# Usage:
#   scripts/check-vendored-proto.sh                    # offline pin check (CI)
#   scripts/check-vendored-proto.sh --remote           # + report if behind
#   scripts/check-vendored-proto.sh --remote --strict  # + exit 1 if behind
#
# Canonical source: https://github.com/slash-builder/hearth
#   proto/quickring/v1/quickring.proto  (see proto/VENDORED.md)

set -eu

REPO_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$REPO_ROOT"

PROTO="proto/quickring/v1/quickring.proto"
PIN="proto/quickring/v1/quickring.proto.sha256"
CANONICAL_URL="https://raw.githubusercontent.com/slash-builder/hearth/main/proto/quickring/v1/quickring.proto"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

[ -f "$PROTO" ] || { echo "FAIL: $PROTO is missing"; exit 1; }
[ -f "$PIN" ]   || { echo "FAIL: $PIN is missing"; exit 1; }

expected=$(cut -d' ' -f1 < "$PIN")
actual=$(sha256_of "$PROTO")

if [ "$expected" != "$actual" ]; then
  cat >&2 <<EOF
FAIL: the vendored schema does not match its pin.

  file:     $PROTO
  expected: $expected   (from $PIN)
  actual:   $actual

message-kit is a CONFORMING IMPLEMENTATION of the canonical quickring.v1
schema, not its owner (ADR-0002). Do not "fix" this by editing the pin to
match a locally-modified .proto.

  * If you edited the .proto here: revert it. Land the change in the
    canonical repo (slash-builder/hearth) first.
  * If you are deliberately re-vendoring a NEW canonical revision: run
    scripts/check-vendored-proto.sh --remote to confirm what you picked
    up, then update BOTH $PIN and proto/VENDORED.md's provenance block,
    add a CHANGELOG entry, and re-run the golden-vector suite
    (tests/golden_vectors.rs) — a schema bump that changes any golden
    byte is a WIRE CHANGE and needs the messaging-architect's ruling.
EOF
  exit 1
fi

echo "OK: vendored schema matches its pin ($actual)"

STRICT=0
for arg in "$@"; do
  [ "$arg" = "--strict" ] && STRICT=1
done

if [ "${1:-}" = "--remote" ]; then
  tmp=$(mktemp)
  trap 'rm -f "$tmp"' EXIT
  if ! curl -fsSL "$CANONICAL_URL" -o "$tmp"; then
    echo "WARN: could not fetch the canonical schema from $CANONICAL_URL (offline?)" >&2
    exit 0
  fi
  canonical=$(sha256_of "$tmp")
  if [ "$canonical" = "$actual" ]; then
    echo "OK: pin is up to date with canonical HEAD ($canonical)"
  else
    echo "BEHIND: canonical HEAD is $canonical, this repo pins $actual"
    echo "--- canonical vs vendored ---"
    diff -u "$PROTO" "$tmp" || true
    echo
    if [ "$STRICT" = "1" ]; then
      echo "STRICT: failing because this run was asked to assert the pin is"
      echo "current. Either re-vendor, or record a deliberate decision to"
      echo "stay behind — silence is the failure mode this mode exists for."
      exit 1
    fi
    echo "Not a failure: a pinned vendor is deliberate. Re-vendoring is a"
    echo "decision (see the FAIL text above for the checklist)."
  fi
fi

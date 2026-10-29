#!/usr/bin/env sh
# Wire-only dependency gate (CLUS-163, ADR-0007's required follow-up).
#
# The claim: `message-kit` built with `default-features = false` carries the
# wire layer (envelope + codec + messages) and NONE of the local-bus runtime,
# so a client that only speaks the wire (the hub, fabric-kit, Courier's Apple
# targets) does not inherit tokio, tokio-seqpacket, async-trait, libc or
# tracing from it. Cargo features are additive, so the way this regresses is
# someone making one of those dependencies non-optional, or un-gating a module
# that uses them. This script fails when either happens, and also checks the
# default build still carries the runtime (so the gate itself cannot rot into
# checking nothing).
#
# Usage: scripts/check-wire-only.sh        (needs cargo; no network beyond the
#                                           registry index cargo already uses)

set -eu

REPO_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$REPO_ROOT"

FORBIDDEN="tokio tokio-seqpacket async-trait libc tracing"

wire_tree=$(cargo tree --no-default-features -e normal --prefix none --target all)

fail=0
for crate in $FORBIDDEN; do
  if printf '%s\n' "$wire_tree" | grep -E "^$crate v" >/dev/null; then
    echo "FAIL: '$crate' is in the dependency tree of message-kit --no-default-features" >&2
    fail=1
  fi
done
if [ "$fail" = "1" ]; then
  echo "" >&2
  echo "The wire-only build must not pull the local-bus runtime. Make the" >&2
  echo "dependency optional and add it to the \`runtime\` feature in Cargo.toml," >&2
  echo "and gate the module that uses it behind #[cfg(feature = \"runtime\")]." >&2
  exit 1
fi

default_tree=$(cargo tree -e normal --prefix none)
if ! printf '%s\n' "$default_tree" | grep -E "^tokio v" >/dev/null; then
  echo "FAIL: the DEFAULT build no longer carries tokio; the runtime feature is not on by default" >&2
  exit 1
fi

echo "OK: wire-only build is free of: $FORBIDDEN; default build still carries the runtime"

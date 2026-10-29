.PHONY: all build lint test fmt check publish help proto-check proto-check-remote

help:
	@echo "message-kit — make targets (requires protoc on PATH for protobuf builds)"
	@echo "  all      — proto-check + build + lint + test"
	@echo "  build    — cargo build"
	@echo "  lint     — cargo fmt --check + cargo clippy"
	@echo "  test     — cargo test"
	@echo "  proto-check        — verify the vendored schema matches its sha256 pin"
	@echo "  proto-check-remote — also report whether canonical HEAD moved ahead"
	@echo "  fmt      — cargo fmt --all"
	@echo "  check    — cargo check"
	@echo "  publish  — cargo publish (DRY_RUN=1 default; DRY_RUN=0 to push)"

all: proto-check build lint test

proto-check:
	sh scripts/check-vendored-proto.sh

# CLUS-163: wire-only (default-features = false) dependency gate + tests.
.PHONY: wire-only-check
wire-only-check:
	sh scripts/check-wire-only.sh
	cargo test --no-default-features

proto-check-remote:
	sh scripts/check-vendored-proto.sh --remote

# Same question, but assert the answer — what the scheduled CI job runs.
# Exits non-zero when the pin is behind canonical.
.PHONY: check-proto-remote-strict
check-proto-remote-strict:
	sh scripts/check-vendored-proto.sh --remote --strict

build:
	cargo build

lint:
	cargo fmt --all -- --check
	cargo clippy --all-targets --all-features -- -D warnings

test:
	cargo test

fmt:
	cargo fmt --all

check:
	cargo check

DRY_RUN ?= 1

publish:
	@if [ "$(DRY_RUN)" = "1" ]; then \
	  echo "Dry run — pass DRY_RUN=0 to publish for real"; \
	  cargo publish --dry-run --registry lockamy; \
	else \
	  cargo publish --registry lockamy; \
	fi

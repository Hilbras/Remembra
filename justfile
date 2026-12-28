set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# ── Build ──────────────────────────────────────────────────────────────────
build:
    cargo build

build-release:
    cargo build --release

check:
    cargo check --all-targets

# ── Quality gates ──────────────────────────────────────────────────────────
fmt:
    cargo fmt

fmt-check:
    cargo fmt -- --check

clippy:
    cargo clippy --all-targets -- -D warnings

test:
    cargo test

# ── Run ────────────────────────────────────────────────────────────────────
run-api:
    cargo run -- serve

run-mcp:
    cargo run -- mcp

# ── Aggregate gates ────────────────────────────────────────────────────────
preflight: fmt-check clippy test
    @echo "preflight: all gates passed"

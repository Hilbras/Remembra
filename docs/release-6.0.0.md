# Remembera 6.0.0 — the V6 rewrite

**The full Remembra v5.7.1 feature surface, re-implemented as a single Rust
crate.**

This release continues the Remembra line (5.7.1 → 6.0.0) with a complete
rewrite: same memory model, same feature set, same MCP/HTTP/CLI control plane —
now as one static binary with bundled SQLite, no Node runtime, no native build
step, and built-in encryption.

## Highlights

- **One Rust crate** — edition 2024, Rust 1.89+, `unsafe_code = "forbid"`.
  Bundled SQLite + FTS5 via `rusqlite`; axum 0.8 HTTP; rmcp 3.17 MCP.
- **No native build dependency** — the `better-sqlite3` toolchain problem that
  pinned Remembra to Node 18 is gone.
- **Encryption at rest** — envelope AES-256-GCM with HKDF purpose keys,
  row-bound AAD, and key rotation. On-disk content is
  `v1.<keyId>.fields.<iv>.<tag>.<ct>`.
- **Retrieval engine** — temporal query parsing, BM25-lite lexical scoring,
  local hash embeddings, Reciprocal Rank Fusion, provenance/trust/retention/
  recency modifiers, standing-instruction gate, relation expansion, MMR, dedupe.
- **Main + sub tiers** — lessons, feedback-driven trust recalibration, pattern
  mining, cross-user insights, causal chains.
- **Security** — prompt-injection scan, sensitive-data policy
  (allow/redact/reject/quarantine), PII redaction, API key auth, strict tenant
  mode, security headers, CORS, quotas.
- **Operations** — durable SQLite job ledger + worker/scheduler, batch
  idempotency, signed snapshots, version history with diffs, audit log,
  consolidation, quality report, evaluation metrics.
- **Interfaces** — 28 HTTP routes, 24 MCP tools, 30 CLI commands, embedded
  dashboard at `/ui`.

## Compatibility

- **Memory model** — all 14 types, trust levels, retention modes, relations,
  provenance fields preserved.
- **HTTP** — the `/api/v1` surface from v5.7.1 is preserved and extended.
- **MCP** — every tool from v5.7.1 plus the context/history/audit/quality/
  consolidate/snapshot/import/batch/digest/compress/revive capabilities.
- **Data** — a fresh SQLite store; v5 JSON snapshots import through
  `remembera import` / `memory_import` (format `remembera-export`).

## Verification

- `cargo fmt -- --check` — clean
- `cargo clippy --all-targets -- -D warnings` — zero warnings
- `cargo test` — 71 tests pass (19 core, 42 feature, 10 HTTP)

## Getting started

```bash
cargo build --release
./target/release/remembera store "The user prefers dark mode" --type preference --tag ui
./target/release/remembera search "dark mode"
./target/release/remembera serve
./target/release/remembera mcp
```

See the [README](https://github.com/Hilbras/Remembra#readme) and
[docs/](https://github.com/Hilbras/Remembra/tree/main/docs).

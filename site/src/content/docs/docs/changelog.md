---
title: "Changelog"
description: "Release history for Remembera."
---

All notable changes to Remembera will be documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

## [6.0.0] - 2026-12-29

The V6 rewrite: the full Remembra v5.7.1 feature surface, re-implemented as a
single Rust crate.

### Added

- **Single-crate Rust implementation** (`remembera`, edition 2024, Rust 1.89+)
  with a bundled SQLite store (FTS5), axum HTTP API, and rmcp MCP server.
- **Memory model** — 14 types, provenance, trust, retention, sensitivity,
  legal hold, optimistic-concurrency `version`, owner/access, temporal bounds,
  typed relations, meta flags.
- **Retrieval engine** — temporal query parsing, BM25-lite lexical scoring,
  local hash embeddings, vector similarity, Reciprocal Rank Fusion, ranking
  modifiers, standing-instruction gate, relation expansion, MMR, dedupe.
- **Context assembly** — token-bounded deterministic selection with CJK-aware
  token counting.
- **Main tier** — lesson capture with causal links, feedback-driven trust
  recalibration with cooldown, behavioral pattern mining.
- **Sub tier** — privacy-preserved cross-user insights, causal chain walks.
- **Lifecycle & consolidation** — composite health score, decay weights,
  aging/archive states, duplicate/contradiction/fragment detection.
- **History & audit** — version snapshots with unified diffs, append-only audit
  log, `forget` / `revive`.
- **Snapshots** — export/import, preview, optional HMAC-SHA256 signing.
- **Security** — envelope AES-256-GCM with HKDF purpose keys and key rotation,
  prompt-injection scanning, sensitive-data policy (allow/redact/reject/
  quarantine), PII redaction, API key auth, strict tenant mode, security
  headers, CORS, rate limits/quotas.
- **Provider adapters** — OpenAI-compatible, Anthropic, Ollama LLM and
  embedding adapters with retry/timeout/budget policy; digest and compress use
  the configured LLM with deterministic fallback.
- **Durable jobs** — SQLite job ledger with leases, retries, reclaim; bounded
  in-memory queue; worker and scheduler roles.
- **Batch idempotency** — claim/complete/replay ledger with fingerprint
  conflict detection.
- **Tenant directory** — organizations with membership versions, users,
  projects, agents, memberships, audit events.
- **Evaluation** — precision@k, recall@k, MRR, nDCG@k, hit-rate@k, latency
  percentiles, token efficiency, duplicate rate.
- **Interfaces** — HTTP API (28 routes), 24 MCP tools, 30 CLI commands, and an
  embedded dashboard at `/ui`.
- **Documentation** — README and a full docs set (getting started, CLI, HTTP,
  MCP, configuration, architecture, retrieval, security, features, development).

### Changed

- Version numbering continues the Remembra line at **6.0.0** (after 5.7.1),
  matching the V6 generation in the roadmap.

### Removed

- The Node.js/TypeScript implementation and its `better-sqlite3` native
  dependency (replaced by bundled SQLite via `rusqlite`).

[Unreleased]: https://github.com/Hilbras/Remembra/compare/v6.0.0...HEAD
[6.0.0]: https://github.com/Hilbras/Remembra/releases/tag/v6.0.0

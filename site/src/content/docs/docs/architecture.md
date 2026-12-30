---
title: "Architecture"
description: "Module map, data flow, storage schema, trust and lifecycle."
---

Remembera is a single Rust crate (`remembera`) with one binary and one library.
Everything talks to the same `MemoryService`, which owns a SQLite-backed
`Store`.

## Module map

| Module | Responsibility |
|---|---|
| `model.rs` | 14 memory types, trust, sensitivity, retention, provenance, relations, input/output structs |
| `store.rs` | SQLite schema (memories, relations, feedback, insights, history, audit, jobs), FTS5, encryption at rest |
| `service.rs` | Write path, retrieval orchestration, learning, patterns, snapshots, batch, digest/compress |
| `retrieval.rs` | Query parsing, BM25-lite, RRF, modifiers, standing gate, relation expansion, MMR, dedupe |
| `context.rs` | Token-bounded context assembly, CJK-aware token counting |
| `lifecycle.rs` | Composite health score, decay weights, lifecycle states |
| `consolidation.rs` | Duplicates, contradictions, fragments |
| `diff.rs` | Unified line diff for history |
| `crypto.rs` | AES-256-GCM envelope, HKDF purpose keys, keyring rotation, blind index |
| `security.rs` | Injection detection, sensitive-data policy, PII redaction |
| `policy.rs` | YAML + env policy, fusion weights |
| `tenant.rs` | Tenant principals, capabilities, authorization decisions |
| `tenant_directory.rs` | Organizations, users, projects, agents, memberships |
| `provider.rs` | OpenAI/Anthropic/Ollama adapters, `provider_fetch` retry policy |
| `jobs.rs` | SQLite job ledger, in-memory queue, durable worker |
| `idempotency.rs` | Batch idempotency claim ledger |
| `rate_limit.rs` | Fixed-window quotas |
| `webhooks.rs` | Subscriptions and delivery log |
| `snapshot.rs` | Export/import, HMAC-SHA256 signing, canonical JSON |
| `health.rs` | Health classification and startup checks |
| `eval.rs` | Retrieval metrics |
| `recovery_state.rs` | Recovery state machine |
| `shared_state.rs` | Redis configuration honesty (absent/connected/unreachable) |
| `process_roles.rs` | Role duties and flag validation |
| `mcp.rs` | rmcp stdio server (24 tools) |
| `http.rs` | axum router, middleware, dashboard route |
| `ui.rs` | Embedded single-page dashboard |
| `config.rs` | Env configuration and validation |
| `main.rs` | CLI (30 commands) |

## Data flow

```text
write:   input ──► security scan (sensitive / injection / redaction)
                  ──► default trust by provenance
                  ──► store: INSERT memory (+ FTS when plaintext)
                  ──► relations, history snapshot, audit, webhook

search:  query ──► extract_query (terms + temporal)
                  ──► candidates: all non-expired memories
                  ──► lexical (BM25-lite) + vector (hash embed)
                  ──► RRF fuse ──► modifiers ──► standing gate
                  ──► optional relation expansion ──► limit + dedupe

context: query ──► search (or list) ──► filter ──► token budget ──► block
```

## Storage schema

- `memories` — one row per memory; `content` is ciphertext when encryption is
  on; `embedding` is a little-endian f32 blob; all fields in the model are
  columns.
- `memory_relations` — `(from_id, to_id, kind)` edges.
- `feedback` — append-only signals (`useful`/`harmful`/`neutral`).
- `insights` + `insight_sources` — sub-tier insights and their tenant origins.
- `memory_history` — superseded content snapshots for `history` diffs.
- `audit` — append-only mutation log.
- `memories_fts` — FTS5 index, populated only when content is plaintext.
- `jobs` — durable job ledger (also usable as a separate `<db>.jobs.db`).

## Trust and lifecycle

- Default trust: `manual`/`agent`/`import` → `trusted`; `conversation` →
  `unverified`; `system` → `system`.
- Health score = weighted age + last-seen + importance + confidence + retrieval
  + trust + relations.
- `maintain` recalibrates trust from feedback (with cooldown), mines patterns,
  and archives memories below the archive threshold (pinned/neverExpire/role/
  instruction/legal-hold are exempt).

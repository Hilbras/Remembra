<p align="center">
  <a href="https://github.com/Hilbras/Remembra">
    <img src="https://img.shields.io/badge/Remembera-v6.0.0-d4af37?style=for-the-badge&labelColor=111318" alt="Remembera v6.0.0">
  </a>
</p>

<h1 align="center">Remembera</h1>

<p align="center">
  <strong>A fast, secure, two-tier memory system for AI assistants.</strong><br>
  One Rust binary. SQLite-backed. Encrypted at rest. HTTP, MCP and CLI.
</p>

<p align="center">
  <a href="https://github.com/Hilbras/Remembra/releases/latest"><img src="https://img.shields.io/github/v/release/Hilbras/Remembra?style=flat-square&label=release" alt="Latest release"></a>
  <a href="https://github.com/Hilbras/Remembra/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Hilbras/Remembra/ci.yml?branch=main&style=flat-square&label=ci" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/Hilbras/Remembra?style=flat-square" alt="License"></a>
  <img src="https://img.shields.io/badge/rust-1.89%2B-orange?style=flat-square&logo=rust" alt="Rust 1.89+">
  <img src="https://img.shields.io/badge/platform-linux%20%7C%20macos%20%7C%20windows-lightgrey?style=flat-square" alt="Platforms">
  <a href="https://modelcontextprotocol.io"><img src="https://img.shields.io/badge/MCP-24%20tools-blueviolet?style=flat-square" alt="MCP"></a>
</p>

---

Remembera is the **V6 rebuild of Remembra** (v5.7.1) — same memory model and
feature surface, re-implemented as a single Rust crate with a smaller footprint,
no native build step, and built-in encryption.

It gives an AI assistant durable, inspectable memory outside the context window:
facts, preferences, decisions, lessons, patterns, relationships — with trust,
provenance, lifecycle, versioning, and a cross-user insight tier.

```text
conversation ──► memory_store / memory_digest ──► durable memory
                                                        │
                                     hybrid retrieval ◄─┘
                                     (BM25 + vector + RRF + modifiers)
                                                        │
                                          memory_context ──► assistant
```

## Why Remembera?

- **Single static binary** — no runtime, no Node, no native `better-sqlite3`
  build. SQLite is bundled.
- **Hybrid retrieval that actually ranks** — BM25-lite lexical scoring, local
  vector similarity, Reciprocal Rank Fusion, provenance/trust/retention/recency
  modifiers, and a standing-instruction gate.
- **Trust is earned** — conversation extracts start `unverified`, feedback
  promotes or demotes trust with a cooldown, and `maintain` archives what is
  unhealthy.
- **Two tiers** — a personal **main** tier (lessons, feedback, pattern mining)
  and a privacy-safe **sub** tier (cross-user insights with source tenants).
- **Encrypted at rest** — envelope AES-256-GCM with HKDF purpose keys, row-bound
  AAD, and key rotation.
- **Safe by default** — prompt-injection scanning, sensitive-data policy, PII
  redaction, legal hold, audit log, rate limits, security headers.
- **Every surface** — HTTP JSON API, 24 MCP tools over stdio, and a 30-command
  CLI, plus an embedded dashboard.
- **Zero external dependencies at rest** — SQLite + FTS5; providers are optional.

## Quick start

**Requirements:** Rust 1.89+ (edition 2024).

```bash
git clone https://github.com/Hilbras/Remembra.git
cd Remembra
cargo build --release
```

```bash
# Store a memory
./target/release/remembera store "The user prefers dark mode in the IDE" \
  --type preference --tag ui

# Search (hybrid keyword + vector)
./target/release/remembera search "dark mode" --limit 5

# Token-bounded context for an assistant
./target/release/remembera context "dark mode" --max-tokens 200

# Capture a lesson from a failure
./target/release/remembera lesson "never deploy on friday" --source agent_failure

# Run the HTTP API (127.0.0.1:8787) or MCP over stdio
./target/release/remembera serve
./target/release/remembera mcp
```

### MCP in a client

```json
{
  "mcpServers": {
    "remembera": {
      "command": "/path/to/remembera",
      "args": ["mcp"],
      "env": { "REMEMBRA_DB": "/path/to/remembera.db" }
    }
  }
}
```

### Encrypted at rest

```bash
export REMEMBRA_MASTER_KEYS="{\"k1\":\"$(remembera keygen)\"}"
export REMEMBRA_ACTIVE_KEY_ID=k1
export REMEMBRA_ENCRYPT_AT_REST=1
remembera store "sensitive note" --type fact
```

Content on disk is `v1.k1.fields.<iv>.<tag>.<ciphertext>`; the API still
returns plaintext. Rotate by adding a second key and switching
`REMEMBRA_ACTIVE_KEY_ID` — old rows stay readable.

## Feature overview

| Area | What you get |
|---|---|
| **Memory model** | 14 types, provenance, trust (unverified/trusted/verified/system), retention modes, sensitivity bands, legal hold, optimistic concurrency (`version`), owner/access, temporal bounds, typed relations |
| **Retrieval** | Temporal parsing (`latest N`, `before`/`after`), BM25-lite lexical, local hash embeddings, RRF fusion, modifiers, standing-instruction gate, relation expansion, MMR, dedupe |
| **Context** | Token-bounded deterministic assembly with CJK-aware token counting |
| **Main tier** | Lesson capture (causal links), feedback → trust recalibration with cooldown, pattern mining (tag, project, time-of-day, sequence) |
| **Sub tier** | Privacy-preserved cross-user insights with source tenants, causal chain walks |
| **Lifecycle** | Composite health score, aging/archived states, `maintain` archival, consolidation findings (duplicates, contradictions, fragments) |
| **History & audit** | Version snapshots with unified diffs, append-only audit log |
| **Snapshots** | Export/import with optional HMAC-SHA256 signing, preview |
| **Security** | Envelope encryption, prompt-injection scan, sensitive-data policy (allow/redact/reject/quarantine), PII redaction, rate limits/quotas, tenant modes, security headers, CORS |
| **Providers** | Optional OpenAI-compatible / Anthropic / Ollama LLM and embedding adapters with retries, timeouts, and budgets |
| **Jobs** | Durable SQLite job ledger with leases, retries, reclaim; bounded in-memory queue; worker/scheduler roles |
| **Eval** | precision@k, recall@k, MRR, nDCG@k, hit-rate@k, latency percentiles, token efficiency, duplicate rate |
| **Interfaces** | HTTP API (28 routes), 24 MCP tools, 30 CLI commands, embedded dashboard at `/ui` |

## Documentation

| Document | What it covers |
|---|---|
| [Getting started](docs/getting-started.md) | Install, first memory, search, MCP, encryption |
| [CLI reference](docs/cli.md) | Every command and flag |
| [HTTP API reference](docs/http-api.md) | Routes, payloads, errors, auth |
| [MCP reference](docs/mcp.md) | Tools, arguments, configuration |
| [Configuration](docs/configuration.md) | Every `REMEMBRA_*` variable |
| [Architecture](docs/architecture.md) | Modules, data flow, storage schema |
| [Retrieval](docs/retrieval.md) | Scoring, fusion, modifiers, ranking |
| [Security](docs/security.md) | Crypto, policies, tenancy, threat model |
| [Features](docs/features.md) | Memory model, tiers, lifecycle, snapshots |
| [Development](docs/development.md) | Build, test, release, CI |

## Architecture at a glance

```text
src/
  model.rs       14 memory types, trust, provenance, relations
  store.rs       SQLite + FTS5, version history, audit, insights
  service.rs     write path, retrieval, learning, patterns, snapshots
  retrieval.rs   BM25-lite, RRF, modifiers, MMR, relation expansion
  context.rs     token-bounded context assembly
  lifecycle.rs   health score, decay weights, states
  crypto.rs      AES-256-GCM envelope, HKDF, keyring rotation
  security.rs    injection, sensitive data, PII redaction
  policy.rs      YAML + env policy, fusion weights
  tenant.rs      principals, capabilities, authorization
  provider.rs    LLM/embedding adapters, retry/timeout policy
  jobs.rs        durable job ledger, queue, worker
  mcp.rs         rmcp server (24 tools, stdio)
  http.rs        axum API, middleware, dashboard
  main.rs        CLI
```

Full module map and data flow: [docs/architecture.md](docs/architecture.md).

## Security

- Optional API key (`Authorization: Bearer` or `x-api-key`, constant-time).
- Envelope encryption with per-purpose HKDF keys and row-bound AAD.
- Prompt-injection detection (19 patterns + `REMEMBRA_INJECTION_PATTERNS`).
- Sensitive-data policy: `allow`, `redact`, `reject`, `quarantine`.
- PII redaction: email, SSN, Luhn-checked cards, phone, provider tokens.
- Strict tenant mode (`REMEMBRA_TENANT_MODE=strict`) with operator-bound
  principals; HTTP headers can never select an organization.
- Security headers and CORS on every response; rate limits via `REMEMBRA_QUOTAS`.

See [docs/security.md](docs/security.md) for the full threat model.

## Development

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test          # 71 tests
```

Release gate: `just preflight`. See [CONTRIBUTING.md](CONTRIBUTING.md) and
[docs/development.md](docs/development.md).

## License

[MIT](LICENSE) © 2026 Hilbras

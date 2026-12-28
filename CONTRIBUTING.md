# Contributing to Remembera

Thanks for helping AI assistants remember better.

## Development setup

```bash
git clone https://github.com/Hilbras/Remembra.git
cd Remembra
cargo build
cargo test
```

Requirements: Rust 1.89+ (edition 2024, `rust-toolchain.toml` pins stable).

## Quality gates

Every change must pass:

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Or in one step: `just preflight`.

Rules:

- No `unsafe` (`unsafe_code = "forbid"` in `Cargo.toml`).
- No new warnings under `-D warnings`.
- Every behavior change needs a test in `tests/` (core, features, or http).
- Public functions get doc comments; `#[must_use]` where appropriate.

## Project layout

| Path | Purpose |
|---|---|
| `src/model.rs` | Memory types, trust, provenance, relations, inputs |
| `src/store.rs` | SQLite schema, queries, FTS5, history, audit |
| `src/service.rs` | Write path, search orchestration, tiers, snapshots |
| `src/retrieval.rs` | Scoring, fusion, modifiers, ranking |
| `src/` others | See [docs/architecture.md](docs/architecture.md) |
| `tests/core.rs` | Model, crypto, service unit tests |
| `tests/features.rs` | Feature integration tests |
| `tests/http.rs` | HTTP route and middleware tests |
| `docs/` | Reference and explanation docs |

## Adding a feature

1. Update the model/input types first (`src/model.rs`).
2. Implement in the owning module; keep the store and service in sync.
3. Wire the surface: CLI (`src/main.rs`), HTTP (`src/http.rs`), MCP
   (`src/mcp.rs`).
4. Add tests.
5. Update `docs/` and `CHANGELOG.md` under `Unreleased`.

## Testing the MCP server manually

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"dev","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  | cargo run --quiet -- mcp
```

## Versioning

Versions follow the Remembra roadmap milestones: `6.0.0` is the V6 generation
(this rewrite). Patch and minor bumps change behavior additively.

## Releasing

1. Update `version` in `Cargo.toml` and move `CHANGELOG.md` `Unreleased` to
   `[x.y.z]`.
2. Run the preflight gate.
3. Commit, tag `vX.Y.Z`, push, and create the GitHub release:

```bash
git tag v6.0.0
git push origin main --tags
gh release create v6.0.0 --title "Remembera 6.0.0 — the V6 rewrite" --notes-file notes.md
```

## Security

Report vulnerabilities privately — see [SECURITY.md](SECURITY.md).

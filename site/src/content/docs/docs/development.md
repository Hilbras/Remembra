---
title: "Development"
description: "Build, test, release and CI for Remembera."
---

## Prerequisites

- Rust 1.89+ (edition 2024). `rust-toolchain.toml` pins the stable channel.
- Nothing else: SQLite is bundled and the network is only used by optional
  provider adapters.

## Build & run

```bash
cargo build
cargo run -- serve      # HTTP on 127.0.0.1:8787
cargo run -- mcp        # MCP over stdio
cargo run -- --help
```

## Quality gates

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`just preflight` runs all three. `unsafe_code = "forbid"` is set in
`Cargo.toml`.

## Tests

| Suite | What it covers |
|---|---|
| `tests/core.rs` | Store, search, crypto, trust, lessons, insights, encryption |
| `tests/features.rs` | Retrieval engine, context, history/audit, security, lifecycle, consolidation, snapshots, batch, digest/compress, jobs, idempotency, tenant directory, eval |
| `tests/http.rs` | Routes, auth, middleware, dashboard, job routes |

Run one suite: `cargo test --test features`.

## Project layout

```text
.
├── Cargo.toml
├── justfile
├── rust-toolchain.toml
├── README.md
├── CONTRIBUTING.md
├── SECURITY.md
├── CHANGELOG.md
├── LICENSE
├── docs/
│   ├── getting-started.md
│   ├── cli.md
│   ├── http-api.md
│   ├── mcp.md
│   ├── configuration.md
│   ├── architecture.md
│   ├── retrieval.md
│   ├── security.md
│   ├── features.md
│   └── development.md
├── src/            # 31 modules
└── tests/          # 3 suites, 71 tests
```

## Adding a feature

1. Extend the model/input types in `src/model.rs`.
2. Implement in the owning module; keep `store.rs` and `service.rs` in sync.
3. Wire CLI (`src/main.rs`), HTTP (`src/http.rs`), and MCP (`src/mcp.rs`).
4. Add tests and update docs + `CHANGELOG.md`.

## Release

1. Bump `version` in `Cargo.toml`, move `CHANGELOG.md` `Unreleased` to a dated
   section.
2. Run `just preflight`.
3. Commit, tag, push, and create the GitHub release:

```bash
git tag v6.0.0
git push origin main --tags
gh release create v6.0.0 --title "Remembera 6.0.0" --notes-file docs/release-6.0.0.md
```

## CI

`.github/workflows/ci.yml` runs the format check, clippy with `-D warnings`,
and the test suite on push and pull requests.

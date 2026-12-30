---
title: "CLI reference"
description: "All 30 Remembera CLI commands and their flags."
---

`remembera` has 30 commands. Every command respects `REMEMBRA_DB` (default
`remembera.db`).

```text
remembera <COMMAND>
```

## Memory operations

### `store`

Store a memory.

```bash
remembera store <CONTENT> [--type fact] [--scope global] [--tenant ID] [--tag TAG]... [--importance 3]
```

| Flag | Default | Meaning |
|---|---|---|
| `--type` | `fact` | One of the 14 memory types |
| `--scope` | `global` | `global` or a project identifier |
| `--tenant` | — | Tenant (organization) id |
| `--tag` | — | Repeatable; comma-separated values also split |
| `--importance` | `3` | `0..=10` |

### `search`

Hybrid keyword + vector retrieval.

```bash
remembera search <QUERY> [--limit 10] [--type TYPE] [--scope SCOPE] [--tenant TENANT]
```

### `context`

Assemble a token-bounded context for a query.

```bash
remembera context [QUERY] [--max-tokens 4000] [--scope SCOPE]
```

### `list`

List memories (newest first).

```bash
remembera list [--type TYPE] [--scope SCOPE] [--tenant TENANT] [--limit 50] [--include-archived]
```

### `get`

Fetch one memory by id.

```bash
remembera get <ID>
```

### `update`

Update content or fields of a memory (creates a history snapshot, bumps
`version`).

```bash
remembera update <ID> [--content TEXT] [--scope SCOPE] [--trust LEVEL]
```

### `archive` / `forget` / `revive`

- `archive <ID>` — soft-delete (sets `archived`, records `archivedAt`).
- `forget <ID>` — permanent delete. Both refuse a memory under legal hold.
- `revive <ID>` — clear archive flags.

### `history`

Version history with unified diffs, newest first.

```bash
remembera history <ID>
```

## Main tier (learning)

### `lesson`

Capture a lesson learned from a failure or correction.

```bash
remembera lesson <CONTENT> [--source agent_failure] [--tag TAG]... [--related ID]...
```

`--source`: `agent_failure`, `user_correction`, `retrieval_feedback`,
`cross_user_insight`.

### `feedback`

Record a usefulness signal for a memory.

```bash
remembera feedback <ID> [--signal useful]
```

`--signal`: `useful`, `harmful`, `neutral`. Feedback drives trust recalibration
during `maintain`.

### `patterns`

Detect recurring behavioral patterns (read-only).

```bash
remembera patterns
```

### `maintain`

Run trust recalibration, pattern mining, and lifecycle archival.

```bash
remembera maintain
```

### `quality`

Print the corpus quality report (duplicate/conflict/stale rates, health
distribution).

### `consolidate`

Detect duplicates, contradictions, and fragments.

### `audit`

Read the append-only audit log.

```bash
remembera audit [--limit 50]
```

## Sub tier

### `insight`

Publish a privacy-preserved cross-user insight with source tenant ids.

```bash
remembera insight <CLAIM> --from TENANT [--from TENANT]...
```

### `insights`

List insights.

## Snapshots

### `export`

Export a snapshot of every memory.

```bash
remembera export [--out snapshot.json]
```

### `import`

Import a snapshot from a file (existing ids are skipped).

```bash
remembera import <FILE>
```

## Digest & compression

### `digest`

Extract durable memories from a transcript. Uses the configured LLM when
`REMEMBRA_LLM` is set, otherwise the deterministic extractor.

```bash
remembera digest <TRANSCRIPT> [--scope SCOPE]
```

### `compress`

Combine fragmented memories into one.

```bash
remembera compress [--scope SCOPE] [--type TYPE]
```

## Jobs & evaluation

### `worker`

Run the durable job worker, claiming jobs from the SQLite ledger
(`<db>.jobs.db`).

```bash
remembera worker [--max-jobs 0]     # 0 = drain up to 1000
```

### `scheduler`

Enqueue a `maintenance` job onto the ledger.

```bash
remembera scheduler
```

### `eval`

Evaluate retrieval quality against a query set.

```bash
remembera eval <FILE> [--k 10]
```

The file is a JSON array of `{ "id", "text", "relevantIds" }`.

## Serving

### `serve`

Serve the HTTP API on `REMEMBRA_ADDR` (default `127.0.0.1:8787`).

### `mcp`

Serve MCP over stdio.

## Utilities

### `keygen`

Print a fresh base64 32-byte master key for `REMEMBRA_MASTER_KEYS`.

### `config`

Print the resolved configuration.

### `--version` / `--help`

Version and help text.

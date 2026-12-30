---
title: "Features"
description: "Memory model, main and sub tiers, lifecycle, snapshots, jobs and evaluation."
---

## Memory model

**14 types** — `fact`, `preference`, `decision`, `constraint`, `instruction`,
`role`, `entity`, `relationship`, `event`, `history`, `observation`, `lesson`,
`pattern`, `insight`.

Each memory carries:

- `scope` (`global` or a project id) and optional `tenant`.
- `tags`, `importance` (0–10), `confidence` (0–1).
- `trust`: `unverified`, `trusted`, `verified`, `system`.
- `retention`: `pinned`, `persistent`, `ephemeral`, `decaying`, `neverExpire`.
- `sensitivity`: `public`, `internal`, `confidential`, `secret`.
- `provenance`: source type, session, message, agent, conversation, task, run,
  provider.
- `relations`: typed edges (`supports`, `contradicts`, `supersedes`, `refines`,
  `duplicates`, `related`, `caused`, `invalidated_by`).
- Temporal bounds: `validFrom`, `validUntil`, `observedAt`, `supersededBy`.
- `version` (optimistic concurrency), `owner`, `access`, `legalHold`, `meta`
  flags, `archived`/`archivedAt`.

## Main tier

- **Lessons** — `capture_lesson` stores a `lesson` memory with a `lessonSource`
  and optional `caused` links to the memories it came from.
- **Feedback & trust** — `record_feedback` appends `useful` / `harmful` /
  `neutral`. `maintain` promotes or demotes trust one level at a time with a
  cooldown; `system` trust is never changed.
- **Pattern mining** — clusters memories into episodes by a quiet gap and
  detects recurring tags, project scopes, time-of-day buckets, and type
  sequences. Persisted idempotently via `pattern-key:` tags.

## Sub tier

- **Insights** — `publish_insight` stores a claim with confidence, tags, and
  source tenant ids (with optional evidence ids). `list_insights` returns source
  counts.
- **Causal chain** — walks `caused` relations backwards from a memory.

## Lifecycle

- Health score = weighted age, last-seen, importance, confidence, retrieval,
  trust, and relation signals.
- States: `active`, `aging`, `archived`, `quarantined`.
- `pinned`, `neverExpire`, `role`, and `instruction` are effectively immortal.
- `maintain` archives memories below the archive threshold unless held.

## Consolidation

`consolidate` reports exact duplicates, contradictions (negation heuristic), and
fragments (3+ short memories in a recent window).

## History & audit

- Every content change appends a version snapshot; `history` returns versions
  with unified diffs.
- `audit` returns append-only events for store/update/archive/delete/revive.

## Snapshots

- `export_snapshot` / `export --out` produces `remembera-export` JSON.
- `import_snapshot` skips existing ids and returns `(imported, skipped)`.
- `sign_snapshot` adds an HMAC-SHA256 integrity block; verification rejects
  tampering and wrong keys.

## Digest & compression

- `digest` extracts durable statements from a transcript (LLM when configured,
  deterministic fallback) and de-duplicates them.
- `compress` combines 3+ fragments into one memory with source links.

## Batch

`batch` runs `store`, `update`, `delete`, `export`, or `search` item-by-item and
returns per-item outcomes plus a summary.

## Jobs

- `SqliteJobStore`: enqueue, atomic claim with lease, complete, fail→retry,
  renew, reclaim-expired, prune, stats.
- `JobQueue`: bounded in-memory queue with retries and drain.
- `DurableWorker`: claims only declared types; a lost lease is reported, not
  silently re-acquired.
- CLI `worker` and `scheduler`; HTTP `/api/v1/jobs/stats` and
  `/api/v1/jobs/maintenance`.

## Evaluation

`eval` reports per-query and aggregate precision@k, recall@k, MRR, nDCG@k,
hit-rate@k, latency percentiles, token efficiency, and duplicate rate.

## Error handling

Errors are typed (`INVALID_INPUT`, `NOT_FOUND`, `CONFLICT`, `POLICY_DENIED`,
`RATE_LIMITED`, `SERVICE_UNAVAILABLE`, `CRYPTO`, `DATABASE`, `IO_ERROR`,
`SERIALIZATION`) and mapped consistently across HTTP, MCP, and CLI.

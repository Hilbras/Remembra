---
title: "HTTP API reference"
description: "Every /api/v1 route, payload, error code, auth and middleware behaviour."
---

Base URL: `http://<addr>` (default `127.0.0.1:8787`). All memory routes are
under `/api/v1`.

## Authentication

If `REMEMBRA_API_KEY` is set, every route except `/health`, `/health/live`, and
`/api/v1/health/live` requires one of:

```http
Authorization: Bearer <key>
x-api-key: <key>
```

The comparison is constant-time. Missing or wrong credentials return `401`.

## Errors

```json
{ "error": { "code": "NOT_FOUND", "message": "memory mem_x not found" } }
```

| Code | HTTP |
|---|---|
| `INVALID_INPUT` | 400 |
| `UNAUTHORIZED` | 401 |
| `POLICY_DENIED` / `FORBIDDEN` | 403 |
| `NOT_FOUND` | 404 |
| `CONFLICT` | 409 |
| `RATE_LIMITED` | 429 |
| `SERVICE_UNAVAILABLE` | 503 |
| other | 500 |

## Health & discovery

| Method | Path | Response |
|---|---|---|
| GET | `/health` | `{ "status": "ok", "service": "remembera", "version": "…" }` |
| GET | `/health/live` | liveness |
| GET | `/api/v1/health/live` | liveness |
| GET | `/api/v1/health/ready` | readiness (`status`, `ready`, `storage`, `memoryCount`) |
| GET | `/metrics` | `{ "memories_total": N }` |
| GET | `/api/v1/capabilities` | API version and feature list |
| GET | `/` or `/ui` | embedded dashboard |

## Memories

| Method | Path | Notes |
|---|---|---|
| POST | `/api/v1/memories` | Store. Body: `StoreInput` |
| GET | `/api/v1/memories` | List. Query: `type`, `scope`, `tenant`, `tag`, `trust_min`, `include_archived`, `limit` |
| GET | `/api/v1/memories/search` | Search. Query: `q`, `limit`, `type`, `types`, `tags`, `scope`, `tenant`, `trust_min`, `include_archived` |
| GET | `/api/v1/memories/{id}` | Fetch |
| PATCH | `/api/v1/memories/{id}` | Update. Body: `UpdateInput` (supports `expectedVersion`) |
| DELETE | `/api/v1/memories/{id}` | Archive (soft delete; blocked by legal hold) |
| POST | `/api/v1/memories/{id}/relations` | Body: `{ "related": ["id"], "kind": "caused" }` |
| GET | `/api/v1/memories/{id}/causal-chain` | Walk `caused` edges |
| GET | `/api/v1/memories/{id}/history` | Version history with diffs |
| POST | `/api/v1/memories/{id}/revive` | Undo archive |
| POST | `/api/v1/memories/batch` | Batch operation (`store`/`update`/`delete`/`export`/`search`) |
| POST | `/api/v1/memories/compress` | Compress fragmented memories |
| POST | `/api/v1/memories/digest` | Digest a transcript |

### `StoreInput`

```json
{
  "type": "fact",
  "content": "The user prefers dark mode",
  "scope": "global",
  "tenant": "acme",
  "tags": ["ui"],
  "importance": 3,
  "confidence": 0.8,
  "trust": "trusted",
  "retention": "decaying",
  "sensitivity": "internal",
  "provenance": { "sourceType": "manual" },
  "owner": "user",
  "access": "global",
  "legalHold": false,
  "validUntil": "2027-01-01T00:00:00Z",
  "related": [{ "id": "mem_…", "kind": "supports" }]
}
```

`type` is one of: `fact`, `preference`, `decision`, `constraint`,
`instruction`, `role`, `entity`, `relationship`, `event`, `history`,
`observation`, `lesson`, `pattern`, `insight`.

### `SearchResult`

```json
{ "hits": [ { "memory": { … }, "score": 142.7 } ], "count": 1 }
```

## Context

`POST /api/v1/context`

```json
{ "query": "dark mode", "scope": "global", "maxTokens": 4000, "limit": 100 }
```

```json
{
  "memories": [ … ],
  "context": "[mem_…] PREFERENCE (scope: global, trust: trusted)\nThe user…",
  "tokenCount": 42,
  "retrievalMetadata": { "selectedCount": 1, "omittedCount": 0 }
}
```

## Learning & insights

| Method | Path | Body |
|---|---|---|
| POST | `/api/v1/feedback` | `{ "memory_id": "…", "signal": "useful", "context": "…", "user_id": "…" }` |
| POST | `/api/v1/lessons` | `{ "content": "…", "lesson_source": "agent_failure", "tags": [], "related": [] }` |
| GET | `/api/v1/patterns` | detected patterns |
| POST | `/api/v1/insights` | `{ "claim": "…", "sources": ["tenant-a", "tenant-b"], "tags": [], "confidence": 0.7 }` |
| GET | `/api/v1/insights` | list |
| POST | `/api/v1/maintain` | recalibrate + mine + archive |

## Operations

| Method | Path | Returns |
|---|---|---|
| GET | `/api/v1/audit?limit=100` | `{ "events": [ … ] }` |
| GET | `/api/v1/quality` | quality report |
| GET | `/api/v1/consolidate` | duplicates, contradictions, fragments |
| GET | `/api/v1/snapshot` | full snapshot JSON |
| POST | `/api/v1/import` | `{ "imported": N, "skipped": M }` |
| GET | `/api/v1/jobs/stats` | job ledger counts |
| POST | `/api/v1/jobs/maintenance` | enqueue a maintenance job |
| GET | `/api/v1/webhooks/deliveries` | recorded webhook deliveries |

## Middleware

Every response carries security headers (unless `REMEMBRA_SECURE_HEADERS=0`):
`x-content-type-options: nosniff`, `x-frame-options: DENY`, HSTS,
`x-xss-protection: 0`, `referrer-policy: no-referrer`,
`cache-control: no-store`.

When `REMEMBRA_CORS_ORIGIN` is set, CORS headers and `OPTIONS` preflight (204)
are enabled. Body size is bounded by `REMEMBRA_MAX_BODY`; per-route requests
are rate-limited when `REMEMBRA_QUOTAS` is set.

## Strict tenant mode

With `REMEMBRA_TENANT_MODE=strict`, `POST /memories` and `GET /memories` are
bound to the operator's organization from the environment. HTTP headers cannot
select or override the tenant.

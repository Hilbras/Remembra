---
title: "MCP reference"
description: "All 24 Remembera MCP tools and how to configure a client."
---

Remembera serves the Model Context Protocol over **stdio**. Start it with:

```bash
remembera mcp
```

## Client configuration

```json
{
  "mcpServers": {
    "remembera": {
      "command": "/absolute/path/to/remembera",
      "args": ["mcp"],
      "env": {
        "REMEMBRA_DB": "/absolute/path/to/remembera.db",
        "REMEMBRA_API_KEY": "optional-if-you-share-the-db"
      }
    }
  }
}
```

Handshake: protocol version `2025-06-18`, server name `remembera`, capability
`tools`. The server advertises 24 tools.

## Tools

### `memory_store`

Store a typed memory.

| Argument | Type | Notes |
|---|---|---|
| `content` | string | required |
| `type` | string | default `fact` |
| `scope` | string | default `global` |
| `tags` | string[] | |
| `importance` | number | 0..=10 |
| `confidence` | number | 0..=1 |
| `trust` | string | `unverified` / `trusted` / `verified` / `system` |
| `sensitivity` | string | `public` / `internal` / `confidential` / `secret` |
| `lesson_source` | string | for `lesson` memories |

### `memory_search`

Hybrid retrieval. Arguments: `query` (required), `limit`, `type`, `tags`,
`scope`, `trust_min`.

### `memory_get`

Fetch one memory. Arguments: `id`.

### `memory_list`

List memories. Arguments: `type`, `scope`, `tag`, `trust_min`,
`include_archived`, `limit`.

### `memory_update`

Update a memory. Arguments: `id`, `content`, `scope`, `tags`, `importance`,
`confidence`, `trust`, `sensitivity`, `reason`.

### `memory_archive`

Archive a memory. Arguments: `id`. Blocked under legal hold.

### `memory_relate`

Link memories. Arguments: `id`, `related` (string[]), `kind` (`supports`,
`contradicts`, `supersedes`, `refines`, `duplicates`, `related`, `caused`,
`invalidated_by`).

### `memory_feedback`

Record a usefulness signal. Arguments: `memory_id`, `signal` (`useful`,
`harmful`, `neutral`), `context`, `user_id`.

### `memory_lesson`

Capture a lesson. Arguments: `content`, `lesson_source`, `scope`, `tags`,
`importance`, `confidence`, `related`.

### `memory_patterns`

List detected behavioral patterns. No arguments.

### `memory_insights`

List/ publish privacy-preserved insights. Arguments: `publish` (bool),
`claim`, `sources` (string[]), `tags`, `confidence`.

### `memory_causal_chain`

Walk `caused` edges. Arguments: `id`.

### `memory_maintain`

Run trust recalibration, pattern mining, and lifecycle archival.

### `memory_context`

Token-bounded context. Arguments: `query`, `scope`, `max_tokens`, `limit`.

### `memory_history`

Version history with diffs. Arguments: `id`.

### `memory_revive`

Revive an archived memory. Arguments: `id`.

### `memory_audit`

Read the audit log. Arguments: `limit`.

### `memory_quality`

Quality report (no arguments).

### `memory_consolidate`

Duplicate/contradiction/fragment findings (no arguments).

### `memory_snapshot`

Export a snapshot JSON string (no arguments).

### `memory_import`

Import a snapshot. Arguments: `snapshot` (object).

### `memory_batch`

Batch operations. Arguments: `operation` (object with `operation` tag:
`store`, `update`, `delete`, `export`, `search`).

### `memory_digest`

Digest a transcript. Arguments: `transcript`, `scope`.

### `memory_compress`

Compress fragmented memories. Arguments: `ids`, `scope`, `type`.

## Error behavior

Tool failures return MCP tool errors with a code and message
(`INVALID_INPUT`, `NOT_FOUND`, …); the server keeps running.

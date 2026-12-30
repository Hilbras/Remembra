---
title: "Getting started"
description: "Install Remembera, store your first memory, search, serve HTTP, connect MCP and encrypt at rest."
---

This guide takes you from zero to a working Remembera in five minutes.

## 1. Build

**Requirements:** Rust 1.89+ (edition 2024).

```bash
git clone https://github.com/Hilbras/Remembra.git
cd Remembra
cargo build --release
```

The binary is `target/release/remembera`. It is self-contained: SQLite and
FTS5 are bundled, no external runtime is required.

## 2. Store your first memory

```bash
./target/release/remembera store \
  "The user prefers dark mode in the IDE" \
  --type preference --tag ui
```

Output is the stored memory as JSON:

```json
{
  "id": "mem_01MAZ0DVR3Y9SEB3015XMYJPN3",
  "type": "preference",
  "content": "The user prefers dark mode in the IDE",
  "scope": "global",
  "tags": ["ui"],
  "importance": 3,
  "confidence": 0.8,
  "trust": "trusted",
  "version": 1
}
```

The database defaults to `remembera.db` in the current directory. Override it
with `REMEMBRA_DB=/path/to/remembera.db`.

## 3. Search and context

```bash
# Hybrid keyword + vector search
./target/release/remembera search "dark mode" --limit 5

# A token-bounded context block for an assistant
./target/release/remembera context "dark mode" --max-tokens 200
```

`search` returns ranked hits with a fused score. `context` returns a rendered
block that fits a token budget.

## 4. Serve the HTTP API

```bash
./target/release/remembera serve
# listening on 127.0.0.1:8787
```

```bash
curl -s localhost:8787/health
curl -s -X POST localhost:8787/api/v1/memories \
  -H 'content-type: application/json' \
  -d '{"type":"fact","content":"Remembera runs on Rust"}'
curl -s 'localhost:8787/api/v1/memories/search?q=Rust'
```

Open <http://127.0.0.1:8787/ui> for the embedded dashboard.

Add `REMEMBRA_API_KEY=...` to require `Authorization: Bearer ...` or
`x-api-key: ...` on every protected route.

## 5. Connect an MCP client

```json
{
  "mcpServers": {
    "remembera": {
      "command": "/absolute/path/to/remembera",
      "args": ["mcp"],
      "env": { "REMEMBRA_DB": "/absolute/path/to/remembera.db" }
    }
  }
}
```

The server exposes 24 tools (`memory_store`, `memory_search`, `memory_context`,
`memory_lesson`, …). See [MCP reference](mcp.md).

Verify it by hand:

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"dev","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  | ./target/release/remembera mcp
```

## 6. Encrypt at rest (optional)

```bash
KEY=$(./target/release/remembera keygen)
export REMEMBRA_MASTER_KEYS="{\"k1\":\"$KEY\"}"
export REMEMBRA_ACTIVE_KEY_ID=k1
export REMEMBRA_ENCRYPT_AT_REST=1
./target/release/remembera store "a secret" --type fact
```

The row on disk is ciphertext (`v1.k1.fields.…`); reads return plaintext.
Rotate by adding `k2` to `REMEMBRA_MASTER_KEYS` and setting
`REMEMBRA_ACTIVE_KEY_ID=k2`.

## 7. Next steps

- [Configuration](configuration.md) — every `REMEMBRA_*` variable.
- [CLI reference](cli.md) — all 30 commands.
- [HTTP API](http-api.md) — all routes.
- [Retrieval](retrieval.md) — how ranking works.

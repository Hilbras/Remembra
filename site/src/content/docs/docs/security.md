---
title: "Security"
description: "Encryption at rest, policies, tenancy, threat model and operational guidance."
---

## Threat model

Remembera stores long-lived assistant memory that may contain sensitive data and
may be read by other agents. The main risks addressed:

1. **Data at rest** — the database file leaks.
2. **Untrusted content** — a transcript or memory tries to steer the assistant
   (prompt injection) or carries secrets/PII.
3. **Cross-tenant access** — a caller selects another organization's data.
4. **Abuse** — request floods, oversized bodies, slow handlers.
5. **Integrity** — snapshots are tampered with or a concurrent write is lost.

## Encryption at rest

Envelope AES-256-GCM (`src/crypto.rs`):

- A master keyring (`REMEMBRA_MASTER_KEYS`) holds named 32-byte keys; the active
  key (`REMEMBRA_ACTIVE_KEY_ID`) encrypts new content.
- Per-purpose keys are derived with HKDF-SHA256 (`fields`, `blindindex`,
  `tokens`), so keys never overlap across uses.
- Ciphertext format: `v1.<keyId>.<purpose>.<iv>.<tag>.<ciphertext>` (base64url).
- AAD binds every ciphertext to its row (`remembera:v1:memory:<id>:content`), so
  moving a ciphertext between rows fails authentication.
- Key rotation: add a new key to the keyring and switch the active id; old rows
  remain readable by key id.
- When encryption is on, the plaintext FTS index is not written; keyword search
  decrypts candidates in memory.

`REMEMBRA_ENCRYPT_AT_REST=1` turns it on. Without a keyring the database is
plaintext SQLite.

## Input safety

**Prompt-injection scan** — 19 built-in patterns plus
`REMEMBRA_INJECTION_PATTERNS`. A flagged write gets `meta.injected = true` and
its trust is downgraded to `unverified`; it is not rejected.

**Sensitive-data policy** (`REMEMBRA_SENSITIVE_POLICY`):

| Action | Behavior |
|---|---|
| `allow` | store as-is |
| `redact` (default) | replace matches with typed placeholders |
| `reject` | refuse the write with `INVALID_INPUT` |
| `quarantine` | redact, downgrade trust to `unverified`, set `meta.quarantined` |

Detectors cover API keys, AWS keys, bearer/base64 tokens, private keys,
passwords, auth cookies, and financial card numbers.

**PII redaction** (`REMEMBRA_REDACT=1`) — email, SSN, Luhn-checked card numbers,
phone numbers with separators (10–15 digits), provider tokens, and long
high-entropy blobs.

## Authentication & authorization

- Optional static API key (`REMEMBRA_API_KEY`), accepted as
  `Authorization: Bearer <key>` or `x-api-key: <key>`; compared in constant
  time. Only `/health`, `/health/live`, and `/api/v1/health/live` stay open.
- Tenant principals (`tenant.rs`) carry capabilities (`tenant:read`,
  `tenant:write`, `tenant:export`, `tenant:admin`). Authorization decisions
  return `allow` or `deny` with a reason.
- **Strict tenant mode** (`REMEMBRA_TENANT_MODE=strict` + `REMEMBRA_TENANT_ID` +
  `REMEMBRA_TENANT_MEMBERSHIP_VERSION`) binds the process to one organization
  from the environment. HTTP headers and bodies can never select or override it.
- The tenant directory (`tenant_directory.rs`) tracks organizations (with
  membership versions that invalidate held contexts), users, projects, agents,
  and project roles.

## Hardening

- Body size limit (`REMEMBRA_MAX_BODY`, default 10 MiB) and per-request timeout.
- Rate limits / quotas (`REMEMBRA_QUOTAS`, `REMEMBRA_RATE_LIMIT`).
- Security headers on every response; CORS allowlist with `OPTIONS` preflight.
- Legal hold blocks archive and delete.
- Append-only audit log for store/update/archive/delete/revive.

## Snapshot integrity

Snapshots can be signed with HMAC-SHA256 over canonical JSON
(`src/snapshot.rs`). `verify_snapshot` checks the format, version, and signature
before import. Use `REMEMBRA_SNAPSHOT_KEY` (64 hex chars) for a process-wide
key.

## Operational guidance

- Bind `127.0.0.1` (the default) or front the server with TLS termination.
- Set `REMEMBRA_API_KEY` whenever the listener is reachable by others.
- Back up the database file and the master keyring separately.
- Keep `REMEMBRA_ENCRYPT_AT_REST=1` with a rotated keyring for sensitive data.
- Use `REMEMBRA_TENANT_MODE=strict` for a single-organization deployment.

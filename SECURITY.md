# Security Policy

## Reporting a vulnerability

Please **do not** open a public issue for security problems.

Report privately via GitHub Security Advisories:
<https://github.com/Hilbras/Remembra/security/advisories/new>

Include: affected version, reproduction steps, impact, and any suggested fix.
We aim to acknowledge within 72 hours.

## Supported versions

| Version | Supported |
|---|---|
| 6.x | ✅ |
| 5.x | security fixes only |

## Security model (summary)

- **At rest** — optional envelope AES-256-GCM (`REMEMBRA_ENCRYPT_AT_REST=1` +
  `REMEMBRA_MASTER_KEYS`), HKDF purpose separation, row-bound AAD, key rotation.
  Without a keyring the database is plaintext SQLite.
- **Transport** — TLS is expected at the edge (reverse proxy). The server binds
  `127.0.0.1` by default; bind a public address only with `REMEMBRA_API_KEY` set.
- **Authentication** — optional static API key compared in constant time. No
  user accounts or OAuth in this build.
- **Authorization** — host-resolved tenant principals with capabilities; strict
  mode (`REMEMBRA_TENANT_MODE=strict`) binds every write/list to the operator's
  organization.
- **Input handling** — prompt-injection scanning flags untrusted content
  (`meta.injected`, trust downgraded); sensitive-data policy can allow, redact,
  reject, or quarantine; PII redaction on demand.
- **Hardening** — request body limit, per-request timeout, rate limits/quotas,
  security headers, CORS allowlist.
- **Integrity** — optional HMAC-SHA256 snapshot signatures; append-only audit
  log; optimistic-concurrency versions.

Full model: [docs/security.md](docs/security.md).

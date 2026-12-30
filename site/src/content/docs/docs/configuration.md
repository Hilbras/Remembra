---
title: "Configuration"
description: "Every REMEMBRA_* environment variable and the policy file format."
---

Every setting is an environment variable with a safe default.

## Core

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_DB` | `remembera.db` | SQLite database path |
| `REMEMBRA_ADDR` | `127.0.0.1:8787` | HTTP listen address |
| `REMEMBRA_API_KEY` | *(unset)* | Requires bearer / `x-api-key` auth when set |
| `REMEMBRA_TENANT` | *(unset)* | Default tenant for new memories |
| `REMEMBRA_EMBEDDING_DIMS` | `128` | Hash-embedding dimensionality (≥ 8) |
| `REMEMBRA_MAX_BODY` | `10485760` | Max request body bytes |
| `REMEMBRA_REQUEST_TIMEOUT_MS` | `30000` | Per-request timeout |
| `REMEMBRA_SECURE_HEADERS` | `true` | Send security headers |
| `REMEMBRA_CORS_ORIGIN` | *(unset)* | Allowed CORS origin + preflight |

## Encryption

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_ENCRYPT_AT_REST` | `0` | Encrypt memory content at rest |
| `REMEMBRA_MASTER_KEYS` | *(unset)* | JSON `{"keyId":"<base64 32 bytes>"}` |
| `REMEMBRA_ACTIVE_KEY_ID` | *(unset)* | Key used for new ciphertexts |
| `REMEMBRA_SNAPSHOT_KEY` | *(unset)* | 64-hex HMAC key for signed snapshots |

Generate a key with `remembera keygen`.

## Security policies

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_REDACT` | `0` | Enable PII redaction (`1`/`true`/`yes`) |
| `REMEMBRA_SENSITIVE_POLICY` | `redact` | `allow` / `redact` / `reject` / `quarantine` |
| `REMEMBRA_INJECTION_PATTERNS` | *(unset)* | Extra regex patterns (comma-separated) |
| `REMEMBRA_POLICY_FILE` | *(unset)* | Path to a YAML policy file |
| `REMEMBRA_EXTRACTION_ENABLED` | `true` | Policy: allow digest extraction |
| `REMEMBRA_ROLES_REQUIRE_TRUST` | `true` | Policy: roles/instructions need trust |
| `REMEMBRA_LIFECYCLE_DEFAULT` | `decaying` | Policy: default retention mode |
| `REMEMBRA_PROVENANCE_REQUIRED` | `true` | Policy: provenance required |
| `REMEMBRA_RETRIEVAL_RERANKING` | `true` | Policy: embedding rerank |
| `REMEMBRA_RETRIEVAL_DIVERSITY` | `true` | Policy: MMR diversity |
| `REMEMBRA_RETRIEVAL_RELATION_EXPANSION` | `false` | Policy: expand through relations |
| `REMEMBRA_RETRIEVAL_FUSION_WEIGHTS` | defaults | `keyword=1;semantic=1;rrfK=1.6;fusionScale=50` |
| `REMEMBRA_DECAY_WEIGHTS` | defaults | `age=0.15;lastSeen=0.25;importance=0.20;confidence=0.10;retrieval=0.15;trust=0.10;relations=0.05` |

Weights summing above 1 are refused at parse time.

## Tenancy

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_TENANT_MODE` | `legacy` | `legacy` or `strict` |
| `REMEMBRA_TENANT_ID` | *(unset)* | Operator organization id (strict mode) |
| `REMEMBRA_TENANT_MEMBERSHIP_VERSION` | *(unset)* | Membership version (strict mode) |
| `REMEMBRA_TENANT_PROJECT_ID` | *(unset)* | Optional operator project |
| `REMEMBRA_TENANT_USER_ID` | *(unset)* | Optional operator user |
| `REMEMBRA_TENANT_AGENT_ID` | *(unset)* | Optional operator agent |

In strict mode both `REMEMBRA_TENANT_ID` and
`REMEMBRA_TENANT_MEMBERSHIP_VERSION` are required at startup.

## Rate limits & quotas

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_QUOTAS` | *(unset)* | `tenant=100/60;user=10/60` (limit/windowSeconds) |
| `REMEMBRA_RATE_LIMIT` | *(unset)* | Shorthand `limit/windowSeconds` for the tenant dimension |

## Providers

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_LLM` | `none` | `none` / `openai` / `anthropic` / `ollama` |
| `REMEMBRA_LLM_MODEL` | provider default | Model name |
| `REMEMBRA_EMBEDDINGS` | `none` | `none` / `openai` / `ollama` |
| `REMEMBRA_EMBEDDING_MODEL` | provider default | Embedding model |
| `REMEMBRA_OPENAI_BASE_URL` | `https://api.openai.com/v1` | OpenAI-compatible base URL |
| `OPENAI_API_KEY` | *(unset)* | OpenAI key |
| `ANTHROPIC_API_KEY` | *(unset)* | Anthropic key |
| `OLLAMA_HOST` | `http://localhost:11434` | Ollama host |
| `REMEMBRA_PROVIDER_TIMEOUT_MS` | `60000` | Per-attempt timeout |
| `REMEMBRA_PROVIDER_RETRIES` | `2` | Retries after the first attempt |
| `REMEMBRA_PROVIDER_BUDGET_MS` | `180000` | Overall wall-clock budget |
| `REMEMBRA_PROVIDER_BACKOFF_MS` | `250` | Backoff base (doubles, capped at 2s) |

## Webhooks & shared state

| Variable | Default | Meaning |
|---|---|---|
| `REMEMBRA_WEBHOOKS` | *(unset)* | JSON array of `{url, events, secret}` |
| `REMEMBRA_REDIS_URL` | *(unset)* | `redis://` or `rediss://` (validated) |

## Policy file (`REMEMBRA_POLICY_FILE`)

YAML with `extraction`, `roles`, `sensitiveData`, `lifecycle`, `retrieval`
(including `fusionWeights`), and `provenance` sections. Unknown keys are
rejected; environment variables override the file.

```yaml
extraction: { enabled: true }
roles: { requireTrust: true }
sensitiveData: { action: redact }
lifecycle: { default: decaying }
retrieval:
  reranking: true
  diversity: true
  relationExpansion: false
  fusionWeights: { keyword: 1, semantic: 1, rrfK: 1.6, fusionScale: 50 }
provenance: { required: true }
```

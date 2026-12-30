---
title: "Retrieval"
description: "Query parsing, lexical scoring, RRF fusion, modifiers and the standing gate."
---

Remembera runs a multi-stage retrieval pipeline over the candidate memories.

## 1. Query parsing

`extract_query` splits a query into terms plus temporal qualifiers:

| Query | Parsed |
|---|---|
| `dark mode` | terms `[dark, mode]` |
| `latest 5 deploy errors` | `latest_count = 5`, terms `[deploy, errors]` |
| `recent 3 incidents` | `recent_count = 3`, terms `[incidents]` |
| `before 2026-01-01 release` | `before = <timestamp>`, terms `[release]` |
| `after yesterday deploy` | `after = <timestamp>`, terms `[deploy]` |

Temporal qualifiers also switch the recency multiplier from `0.5` to `2.0` and
filter candidates by `created_at`.

## 2. Candidate filters

Hard filters run before scoring: archived (unless requested), type/`types`,
tags (AND), scope, tenant, `trust_min`, and expired memories.

## 3. Signals

**Lexical (BM25-lite)** — content and tag term matches, a phrase bonus for
adjacent query terms, normalized to `[0, 60]`.

**Vector** — cosine similarity of the query embedding against each memory's
embedding, scaled to `[0, 100]`. The default embedder is a deterministic local
hash embedder (token unigrams + bigrams, L2-normalized, no network).

## 4. Fusion

Reciprocal Rank Fusion with `rrfK = 1.6`:

```text
fused(id) = keyword_weight / (rrfK + rank_kw) + semantic_weight / (rrfK + rank_vec)
```

Tied scores share the average rank. If only one list is non-empty, that list is
ranked alone with its weight.

## 5. Modifiers (additive, post-fusion)

| Signal | Points |
|---|---|
| Manual provenance | +10 |
| Trust: system / verified / trusted / unverified | +8 / +6 / +2 / −8 |
| Retention `pinned` | +50 |
| Importance | `importance × 4` |
| Confidence | `confidence × 20` |
| Recency | `20 × 2^(−age_days / 30)` × multiplier (`0.5`, or `2.0` with a temporal qualifier) |

## 6. Standing-instruction gate

Role and instruction memories with sufficient trust add **+1000**, so standing
rules surface above ordinary matches.

## 7. Post-processing

- Optional **relation expansion** through edges to candidates already in the
  pool (depth ≤ 2, edges ≤ 32).
- **Exact dedupe** by normalized content.
- Optional **MMR** diversity (λ = 0.5) when embeddings are present.

## Tuning

Fusion weights are configurable with `REMEMBRA_RETRIEVAL_FUSION_WEIGHTS`, the
policy file's `retrieval.fusionWeights`, or `REMEMBRA_POLICY_FILE`. Invalid
weights (negative, non-finite, or `rrfK = 0`) are refused.

## Evaluation

`remembera eval <file>` reports precision@k, recall@k, MRR, nDCG@k, hit-rate@k,
latency percentiles, token efficiency, and duplicate rate for a query set.

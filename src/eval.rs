//! Retrieval evaluation metrics (ported from Remembra eval.ts).
//!
//! Computes per-query and aggregate precision@k, recall@k, MRR, nDCG@k,
//! hit-rate@k, latency percentiles, token efficiency, and duplicate rate.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::context::count_tokens;
use crate::model::Memory;
use crate::retrieval::duplicate_key;
use crate::service::MemoryService;

/// One evaluation query.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalQuery {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub relevant_ids: Vec<String>,
    #[serde(default)]
    pub irrelevant_ids: Vec<String>,
}

/// Per-query evaluation result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalQueryResult {
    pub id: String,
    pub precision_at_k: f64,
    pub recall_at_k: f64,
    pub mrr: f64,
    pub ndcg_at_k: f64,
    pub hit_rate_at_k: f64,
    pub latency_ms: f64,
    pub top_ids: Vec<String>,
    pub token_efficiency: f64,
    pub duplicate_rate: f64,
    pub tokens_total: usize,
    pub tokens_relevant: usize,
    pub duplicates: usize,
    pub returned: usize,
}

/// Aggregate evaluation result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalAggregate {
    pub precision_at_k: f64,
    pub recall_at_k: f64,
    pub mrr: f64,
    pub ndcg_at_k: f64,
    pub hit_rate_at_k: f64,
    pub avg_latency_ms: f64,
    pub p50_latency_ms: f64,
    pub p95_latency_ms: f64,
    pub p99_latency_ms: f64,
    pub queries_evaluated: usize,
    pub token_efficiency: f64,
    pub duplicate_rate: f64,
    pub tokens_total: usize,
    pub tokens_relevant: usize,
    pub duplicates: usize,
    pub returned: usize,
}

/// Full evaluation report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub queries: Vec<EvalQueryResult>,
    pub aggregate: EvalAggregate,
}

/// Options for an evaluation run.
#[derive(Debug, Clone)]
pub struct EvaluateOptions {
    pub k: usize,
}

impl Default for EvaluateOptions {
    fn default() -> Self {
        Self { k: 10 }
    }
}

struct QueryMetrics {
    precision_at_k: f64,
    recall_at_k: f64,
    mrr: f64,
    ndcg_at_k: f64,
    hit_rate_at_k: f64,
}

fn compute_query_metrics(top_ids: &[String], relevant: &HashSet<String>, k: usize) -> QueryMetrics {
    let top_k: Vec<&String> = top_ids.iter().take(k).collect();
    let relevant_in_top = top_k
        .iter()
        .filter(|id| relevant.contains(id.as_str()))
        .count();
    let total_relevant = relevant.len();

    let precision = if top_k.is_empty() {
        0.0
    } else {
        relevant_in_top as f64 / top_k.len() as f64
    };
    let recall = if total_relevant > 0 {
        relevant_in_top as f64 / total_relevant as f64
    } else {
        1.0
    };

    let first_rel = top_k.iter().position(|id| relevant.contains(id.as_str()));
    let mrr = first_rel.map_or(0.0, |index| 1.0 / (index + 1) as f64);

    let mut dcg = 0.0;
    for (index, id) in top_k.iter().enumerate() {
        if relevant.contains(id.as_str()) {
            dcg += 1.0 / ((index + 2) as f64).log2();
        }
    }
    let ideal_k = total_relevant.min(k);
    let mut idcg = 0.0;
    for index in 0..ideal_k {
        idcg += 1.0 / ((index + 2) as f64).log2();
    }
    let ndcg = if idcg > 0.0 { dcg / idcg } else { 1.0 };

    let hit_rate = if relevant_in_top > 0 { 1.0 } else { 0.0 };
    QueryMetrics {
        precision_at_k: precision,
        recall_at_k: recall,
        mrr,
        ndcg_at_k: ndcg,
        hit_rate_at_k: hit_rate,
    }
}

struct ContextMetrics {
    token_efficiency: f64,
    duplicate_rate: f64,
    tokens_total: usize,
    tokens_relevant: usize,
    duplicates: usize,
    returned: usize,
}

fn compute_context_metrics(results: &[Memory], relevant: &HashSet<String>) -> ContextMetrics {
    let mut tokens_total = 0usize;
    let mut tokens_relevant = 0usize;
    let mut duplicates = 0usize;
    let mut seen: HashSet<String> = HashSet::new();
    for memory in results {
        let tokens = count_tokens(&memory.content);
        tokens_total += tokens;
        if relevant.contains(&memory.id) {
            tokens_relevant += tokens;
        }
        let key = duplicate_key(memory);
        if !seen.insert(key) {
            duplicates += 1;
        }
    }
    let returned = results.len();
    ContextMetrics {
        token_efficiency: if returned == 0 || tokens_total == 0 {
            1.0
        } else {
            tokens_relevant as f64 / tokens_total as f64
        },
        duplicate_rate: if returned == 0 {
            0.0
        } else {
            duplicates as f64 / returned as f64
        },
        tokens_total,
        tokens_relevant,
        duplicates,
        returned,
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = (p / 100.0 * sorted.len() as f64).ceil() as isize - 1;
    sorted[index.max(0) as usize]
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// Run evaluation queries against a search function.
pub fn evaluate_with<F>(
    queries: &[EvalQuery],
    options: &EvaluateOptions,
    mut search: F,
) -> EvalReport
where
    F: FnMut(&str) -> crate::error::Result<Vec<Memory>>,
{
    let k = options.k.max(1);
    let mut per_query = Vec::new();
    let mut latencies = Vec::new();

    for query in queries {
        let start = std::time::Instant::now();
        let results = search(&query.text).unwrap_or_default();
        let latency_ms = round1(start.elapsed().as_secs_f64() * 1000.0);
        latencies.push(latency_ms);

        let relevant: HashSet<String> = query.relevant_ids.iter().cloned().collect();
        let top_ids: Vec<String> = results.iter().take(k).map(|m| m.id.clone()).collect();
        let metrics = compute_query_metrics(&top_ids, &relevant, k);
        let top_k: Vec<Memory> = results.iter().take(k).cloned().collect();
        let context = compute_context_metrics(&top_k, &relevant);

        per_query.push(EvalQueryResult {
            id: query.id.clone(),
            precision_at_k: metrics.precision_at_k,
            recall_at_k: metrics.recall_at_k,
            mrr: metrics.mrr,
            ndcg_at_k: metrics.ndcg_at_k,
            hit_rate_at_k: metrics.hit_rate_at_k,
            latency_ms,
            top_ids,
            token_efficiency: context.token_efficiency,
            duplicate_rate: context.duplicate_rate,
            tokens_total: context.tokens_total,
            tokens_relevant: context.tokens_relevant,
            duplicates: context.duplicates,
            returned: context.returned,
        });
    }

    latencies.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let aggregate = EvalAggregate {
        precision_at_k: mean(
            &per_query
                .iter()
                .map(|q| q.precision_at_k)
                .collect::<Vec<_>>(),
        ),
        recall_at_k: mean(&per_query.iter().map(|q| q.recall_at_k).collect::<Vec<_>>()),
        mrr: mean(&per_query.iter().map(|q| q.mrr).collect::<Vec<_>>()),
        ndcg_at_k: mean(&per_query.iter().map(|q| q.ndcg_at_k).collect::<Vec<_>>()),
        hit_rate_at_k: mean(
            &per_query
                .iter()
                .map(|q| q.hit_rate_at_k)
                .collect::<Vec<_>>(),
        ),
        avg_latency_ms: round1(mean(&latencies)),
        p50_latency_ms: round1(percentile(&latencies, 50.0)),
        p95_latency_ms: round1(percentile(&latencies, 95.0)),
        p99_latency_ms: round1(percentile(&latencies, 99.0)),
        queries_evaluated: per_query.len(),
        token_efficiency: mean(
            &per_query
                .iter()
                .map(|q| q.token_efficiency)
                .collect::<Vec<_>>(),
        ),
        duplicate_rate: mean(
            &per_query
                .iter()
                .map(|q| q.duplicate_rate)
                .collect::<Vec<_>>(),
        ),
        tokens_total: per_query.iter().map(|q| q.tokens_total).sum(),
        tokens_relevant: per_query.iter().map(|q| q.tokens_relevant).sum(),
        duplicates: per_query.iter().map(|q| q.duplicates).sum(),
        returned: per_query.iter().map(|q| q.returned).sum(),
    };

    EvalReport {
        queries: per_query,
        aggregate,
    }
}

/// Run evaluation queries against the service's hybrid search.
pub fn evaluate(
    service: &MemoryService,
    queries: &[EvalQuery],
    options: &EvaluateOptions,
) -> EvalReport {
    evaluate_with(queries, options, |text| {
        let hits = service.search(&crate::model::SearchRequest {
            query: text.to_string(),
            limit: Some(options.k),
            memory_type: None,
            types: Vec::new(),
            tags: Vec::new(),
            scope: None,
            tenant: None,
            trust_min: None,
            include_archived: false,
        })?;
        Ok(hits.into_iter().map(|h| h.memory).collect())
    })
}

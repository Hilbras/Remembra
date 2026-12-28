//! Advanced retrieval engine (ported from Remembra V4.2, plan §5).
//!
//! Multi-stage pipeline: lexical BM25-lite scoring, vector cosine, Reciprocal
//! Rank Fusion, ranking modifiers (provenance, trust, retention, importance,
//! confidence, recency), standing-instruction gate, relation expansion, and
//! lightweight MMR diversity.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Timelike, Utc};

use crate::model::{Memory, MemoryType, RetentionMode, TrustLevel};

/// Additive trust weights. `unverified` sinks but stays findable.
#[must_use]
pub fn trust_points(trust: TrustLevel) -> f64 {
    match trust {
        TrustLevel::System => 8.0,
        TrustLevel::Verified => 6.0,
        TrustLevel::Trusted => 2.0,
        TrustLevel::Unverified => -8.0,
    }
}

fn is_standing_instruction(memory: &Memory, require_trust: bool) -> bool {
    matches!(
        memory.memory_type,
        MemoryType::Role | MemoryType::Instruction
    ) && (!require_trust || memory.trust != TrustLevel::Unverified)
}

// ── temporal query extraction ──────────────────────────────────────────────

/// Parsed query: keyword terms plus temporal qualifiers.
#[derive(Debug, Clone, Default)]
pub struct ParsedQuery {
    pub terms: Vec<String>,
    pub latest_count: Option<usize>,
    pub recent_count: Option<usize>,
    pub before: Option<i64>,
    pub after: Option<i64>,
}

/// Parse a query string into structured terms and temporal qualifiers.
#[must_use]
pub fn extract_query(raw: &str) -> ParsedQuery {
    let q = raw.trim();
    if q.is_empty() {
        return ParsedQuery::default();
    }
    let lower = q.to_lowercase();
    let mut parsed = ParsedQuery::default();
    let mut body = q.to_string();

    let words: Vec<&str> = q.split_whitespace().collect();
    if words.len() >= 2 {
        match words[0].to_lowercase().as_str() {
            "latest" | "recent" => {
                if let Ok(count) = words[1].parse::<usize>() {
                    if words[0].to_lowercase() == "latest" {
                        parsed.latest_count = Some(count);
                    } else {
                        parsed.recent_count = Some(count);
                    }
                    body = words[2..].join(" ");
                }
            }
            "before" => {
                let rest = words[1..].join(" ");
                parsed.before = parse_date_token(&rest).or_else(|| parse_date_token(words[1]));
                body = rest;
            }
            "after" => {
                let rest = words[1..].join(" ");
                parsed.after = parse_date_token(&rest).or_else(|| parse_date_token(words[1]));
                body = rest;
            }
            _ => {}
        }
    }
    let _ = lower;
    parsed.terms = tokenize(&body)
        .into_iter()
        .filter(|t| t.chars().count() > 1 || t.chars().any(is_cjk))
        .collect();
    parsed
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

fn parse_date_token(token: &str) -> Option<i64> {
    let now = Utc::now().timestamp_millis();
    let day_ms = 86_400_000i64;
    let lower = token.trim().to_lowercase();
    if lower == "today" {
        return Some(now);
    }
    if lower == "yesterday" {
        return Some(now - day_ms);
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(token) {
        return Some(parsed.timestamp_millis());
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(token, "%Y-%m-%d") {
        return Some(date.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    }
    None
}

// ── hard filters & scope ───────────────────────────────────────────────────

/// Base scope bonus (0 = ineligible).
#[must_use]
pub fn apply_scope_filter(memory: &Memory, query_scope: Option<&str>) -> f64 {
    if let Some(scope) = query_scope
        && memory.scope != scope
        && memory.scope != "global"
    {
        return 0.0;
    }
    if memory.scope == "global" {
        100.0
    } else if query_scope == Some(memory.scope.as_str()) {
        150.0
    } else {
        100.0
    }
}

// ── tokenization ───────────────────────────────────────────────────────────

/// Lowercase word tokenizer that keeps CJK characters as individual tokens.
#[must_use]
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() && !is_cjk(ch) {
            current.push(ch.to_lowercase().next().unwrap_or(ch));
        } else {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            if is_cjk(ch) {
                tokens.push(ch.to_string());
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

// ── lexical scoring (BM25-lite, capped at 60) ──────────────────────────────

/// Lexical weights.
#[derive(Debug, Clone, Copy)]
pub struct LexicalWeights {
    pub content: f64,
    pub tag: f64,
    pub phrase: f64,
}

impl Default for LexicalWeights {
    fn default() -> Self {
        Self {
            content: 1.0,
            tag: 0.5,
            phrase: 0.25,
        }
    }
}

const LEXICAL_HEADROOM: f64 = 2.0;

/// BM25-lite term overlap score in [0, 60].
#[must_use]
pub fn keyword_score(memory: &Memory, terms: &[String], weights: LexicalWeights) -> f64 {
    if terms.is_empty() {
        return 0.0;
    }
    let content_tokens = tokenize(&memory.content);
    let content_set: HashSet<&String> = content_tokens.iter().collect();
    let mut tag_tokens: Vec<String> = Vec::new();
    for tag in &memory.tags {
        tag_tokens.extend(tokenize(tag));
    }
    let tag_set: HashSet<&String> = tag_tokens.iter().collect();

    let mut matched = 0.0;
    for raw in terms {
        let term = raw.to_lowercase();
        if term.is_empty() {
            continue;
        }
        let mut credit = 0.0;
        if content_set.contains(&term) {
            credit += weights.content;
        }
        if tag_set.contains(&term) {
            credit += weights.tag;
        }
        if credit == 0.0 {
            // Prefix match against content tokens.
            if content_tokens
                .iter()
                .any(|tok| tok.len() > term.len() && tok.starts_with(&term))
            {
                credit += weights.content * 0.5;
            }
        }
        matched += credit;
    }

    // Phrase bonus: adjacent query terms in order in the content token stream.
    if terms.len() >= 2 && weights.phrase > 0.0 {
        let lowered: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        for window in content_tokens.windows(lowered.len()) {
            if window.iter().zip(lowered.iter()).all(|(a, b)| a == b) {
                matched += weights.phrase;
                break;
            }
        }
    }

    let max_possible = terms.len() as f64 * weights.content * LEXICAL_HEADROOM;
    if max_possible <= 0.0 {
        return 0.0;
    }
    let coverage = matched / max_possible;
    if coverage <= 0.0 {
        return 0.0;
    }
    if coverage >= 1.0 {
        return 60.0;
    }
    coverage * 60.0
}

// ── vector scoring ─────────────────────────────────────────────────────────

/// Cosine similarity scaled to [0, 100].
#[must_use]
pub fn vector_score(similarity: f64) -> f64 {
    if similarity <= 0.0 {
        0.0
    } else {
        similarity.min(1.0) * 100.0
    }
}

// ── fusion ─────────────────────────────────────────────────────────────────

/// Fusion and modifier weights (roadmap §34).
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FusionWeights {
    pub keyword: f64,
    pub semantic: f64,
    pub metadata: f64,
    pub recency: f64,
    pub confidence: f64,
    pub rrf_k: f64,
    pub fusion_scale: f64,
}

impl Default for FusionWeights {
    fn default() -> Self {
        Self {
            keyword: 1.0,
            semantic: 1.0,
            metadata: 1.0,
            recency: 1.0,
            confidence: 1.0,
            rrf_k: 1.6,
            fusion_scale: 50.0,
        }
    }
}

impl FusionWeights {
    /// Validate weights; non-finite/negative values and `rrf_k == 0` are refused.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("keyword", self.keyword),
            ("semantic", self.semantic),
            ("metadata", self.metadata),
            ("recency", self.recency),
            ("confidence", self.confidence),
            ("rrfK", self.rrf_k),
            ("fusionScale", self.fusion_scale),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!(
                    "fusion weight {name} must be a non-negative finite number"
                ));
            }
        }
        if self.rrf_k == 0.0 {
            return Err("fusion weight rrfK must be greater than zero".to_string());
        }
        Ok(())
    }
}

/// One ranked list entry for fusion.
#[derive(Debug, Clone)]
pub struct RankedItem {
    pub id: String,
    pub score: f64,
}

/// Reciprocal Rank Fusion of keyword and vector ranked lists.
#[must_use]
pub fn rrf_fuse(
    keyword: &[RankedItem],
    vector: &[RankedItem],
    weights: FusionWeights,
) -> HashMap<String, f64> {
    let mut fused: HashMap<String, f64> = HashMap::new();
    let mut add = |list: &[RankedItem], list_weight: f64| {
        let mut i = 0;
        while i < list.len() {
            let mut j = i + 1;
            while j < list.len() && (list[j].score - list[i].score).abs() < f64::EPSILON {
                j += 1;
            }
            // Average 1-indexed rank for ties.
            let avg_rank = (i + 1 + j) as f64 / 2.0;
            for item in &list[i..j] {
                *fused.entry(item.id.clone()).or_insert(0.0) +=
                    list_weight / (weights.rrf_k + avg_rank);
            }
            i = j;
        }
    };
    add(keyword, weights.keyword);
    add(vector, weights.semantic);
    fused
}

// ── modifiers ──────────────────────────────────────────────────────────────

/// Exponential recency decay (~30-day half-life).
#[must_use]
pub fn recency_score(memory: &Memory, now: DateTime<Utc>) -> f64 {
    let age_days = (now - memory.updated_at).num_milliseconds() as f64 / 86_400_000.0;
    if !age_days.is_finite() {
        return 0.0;
    }
    let age = age_days.max(0.0);
    20.0 * 2f64.powf(-age / 30.0)
}

/// Additive post-fusion modifiers.
#[must_use]
pub fn modifier_score(
    memory: &Memory,
    parsed: &ParsedQuery,
    now: DateTime<Utc>,
    weights: FusionWeights,
) -> f64 {
    let mut metadata = 0.0;
    if memory.provenance.source_type == crate::model::SourceType::Manual {
        metadata += 10.0;
    }
    metadata += trust_points(memory.trust);
    if memory.retention == Some(RetentionMode::Pinned) {
        metadata += 50.0;
    }
    metadata += f64::from(memory.importance) * 4.0;

    let mut score = metadata * weights.metadata;
    score += memory.confidence * 20.0 * weights.confidence;
    let recency_multiplier = if parsed.latest_count.is_some() || parsed.recent_count.is_some() {
        2.0
    } else {
        0.5
    };
    score += recency_score(memory, now) * recency_multiplier * weights.recency;
    score
}

/// Apply the +1000 standing-instruction gate.
#[must_use]
pub fn apply_standing_gate(score: f64, memory: &Memory, require_trust: bool) -> f64 {
    if is_standing_instruction(memory, require_trust) {
        score + 1000.0
    } else {
        score
    }
}

// ── dedupe ─────────────────────────────────────────────────────────────────

/// Normalized key identifying identical text (case-folded, collapsed whitespace,
/// trailing punctuation stripped).
#[must_use]
pub fn duplicate_key(memory: &Memory) -> String {
    let lower = memory.content.to_lowercase();
    let collapsed = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim()
        .trim_end_matches(['.', ',', ';', ':', '!', '?'])
        .to_string()
}

/// True when two memories carry the same text.
#[must_use]
pub fn is_exact_duplicate(a: &Memory, b: &Memory) -> bool {
    a.id != b.id && duplicate_key(a) == duplicate_key(b)
}

/// Deduplicate a ranked result list.
#[must_use]
pub fn dedupe_results(ranked: &[Memory], window: usize) -> Vec<Memory> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for memory in ranked.iter().take(window) {
        let key = duplicate_key(memory);
        if seen.insert(key) {
            out.push(memory.clone());
        }
    }
    out
}

// ── relation expansion ─────────────────────────────────────────────────────

/// Expand candidate set through relations whose target is already in the pool.
#[must_use]
pub fn expand_relation_candidates(
    pool: &[Memory],
    seeds: &[Memory],
    max_depth: usize,
    max_edges: usize,
) -> Vec<Memory> {
    let max_depth = max_depth.min(2);
    let mut by_id: HashMap<&str, &Memory> = HashMap::new();
    for memory in pool {
        by_id.insert(memory.id.as_str(), memory);
    }
    let mut incoming: HashMap<&str, Vec<&str>> = HashMap::new();
    for memory in pool {
        for relation in &memory.relations {
            incoming
                .entry(relation.id.as_str())
                .or_default()
                .push(memory.id.as_str());
        }
    }

    let mut selected: Vec<Memory> = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    for seed in seeds {
        if visited.insert(seed.id.clone()) {
            selected.push(seed.clone());
        }
    }
    let mut frontier: Vec<Memory> = selected.clone();
    let mut edges = 0usize;
    for _ in 0..max_depth {
        if frontier.is_empty() || edges >= max_edges {
            break;
        }
        let mut next = Vec::new();
        for current in &frontier {
            let mut neighbor_ids: Vec<String> =
                current.relations.iter().map(|r| r.id.clone()).collect();
            if let Some(list) = incoming.get(current.id.as_str()) {
                neighbor_ids.extend(list.iter().map(|s| (*s).to_string()));
            }
            for id in neighbor_ids {
                if edges >= max_edges {
                    break;
                }
                edges += 1;
                if !visited.insert(id.clone()) {
                    continue;
                }
                if let Some(neighbor) = by_id.get(id.as_str()) {
                    selected.push((*neighbor).clone());
                    next.push((*neighbor).clone());
                }
            }
        }
        frontier = next;
    }
    selected
}

// ── MMR diversity ──────────────────────────────────────────────────────────

/// Maximal Marginal Relevance pass over candidates with embeddings.
#[must_use]
pub fn mmr_dedup(
    candidates: &[(Memory, Vec<f32>)],
    query_vec: &[f32],
    limit: usize,
    lambda: f64,
) -> Vec<Memory> {
    if candidates.len() <= limit || query_vec.is_empty() {
        return candidates
            .iter()
            .take(limit)
            .map(|(m, _)| m.clone())
            .collect();
    }
    let mut selected: Vec<(Memory, Vec<f32>)> = Vec::new();
    let mut queue: Vec<(Memory, Vec<f32>)> = candidates.to_vec();
    while selected.len() < limit && !queue.is_empty() {
        let mut best_idx = 0usize;
        let mut best_value = f64::NEG_INFINITY;
        for (idx, (_, embedding)) in queue.iter().enumerate() {
            let relevance = crate::store::cosine(query_vec, embedding);
            let max_similarity = selected
                .iter()
                .map(|(_, s)| crate::store::cosine(embedding, s))
                .fold(0.0f64, f64::max);
            let value = relevance - lambda * max_similarity;
            if value > best_value {
                best_value = value;
                best_idx = idx;
            }
        }
        selected.push(queue.remove(best_idx));
    }
    selected.into_iter().map(|(m, _)| m).collect()
}

// ── full pipeline ──────────────────────────────────────────────────────────

/// Policy toggles for the search pipeline.
#[derive(Debug, Clone, Copy)]
pub struct RetrievalPolicy {
    pub require_role_trust: bool,
    pub diversity: bool,
    pub reranking: bool,
    pub relation_expansion: bool,
    pub fusion_weights: FusionWeights,
    pub lexical_weights: LexicalWeights,
}

impl Default for RetrievalPolicy {
    fn default() -> Self {
        Self {
            require_role_trust: true,
            diversity: true,
            reranking: true,
            relation_expansion: false,
            fusion_weights: FusionWeights::default(),
            lexical_weights: LexicalWeights::default(),
        }
    }
}

/// Query parameters for the pipeline.
#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    pub query: String,
    pub scope: Option<String>,
    pub limit: usize,
    pub include_archived: bool,
}

/// One scored result with its explanation components.
#[derive(Debug, Clone)]
pub struct ScoredMemory {
    pub memory: Memory,
    pub score: f64,
    pub keyword: f64,
    pub semantic: f64,
}

/// Run the full retrieval pipeline over candidate memories.
///
/// `vector` carries (memory, embedding) pairs; pass an empty slice for
/// keyword-only retrieval.
#[must_use]
pub fn search_ranked(
    candidates: &[(Memory, Vec<f32>)],
    query: &SearchQuery,
    query_vec: &[f32],
    policy: RetrievalPolicy,
) -> Vec<ScoredMemory> {
    let parsed = extract_query(&query.query);
    let now = Utc::now();
    let limit = query.limit.max(1);

    // Step 1: hard filters + scope.
    let mut eligible: Vec<(Memory, Vec<f32>, f64, f64, f64)> = Vec::new();
    for (memory, embedding) in candidates {
        if !query.include_archived && (memory.archived || memory.archived_at.is_some()) {
            continue;
        }
        let scope_score = apply_scope_filter(memory, query.scope.as_deref());
        if scope_score <= 0.0 {
            continue;
        }
        let kw = keyword_score(memory, &parsed.terms, policy.lexical_weights);
        let vec_score = if query_vec.is_empty() || embedding.is_empty() {
            0.0
        } else {
            vector_score(crate::store::cosine(query_vec, embedding))
        };
        // Temporal filters.
        if let Some(before) = parsed.before
            && memory.created_at.timestamp_millis() >= before
        {
            continue;
        }
        if let Some(after) = parsed.after
            && memory.created_at.timestamp_millis() <= after
        {
            continue;
        }
        eligible.push((
            memory.clone(),
            embedding.clone(),
            scope_score,
            kw,
            vec_score,
        ));
    }
    if eligible.is_empty() {
        return Vec::new();
    }

    // Step 2: ranked lists for fusion.
    let mut kw_ranked: Vec<RankedItem> = eligible
        .iter()
        .filter(|(_, _, _, kw, _)| *kw > 0.0)
        .map(|(m, _, _, kw, _)| RankedItem {
            id: m.id.clone(),
            score: *kw,
        })
        .collect();
    kw_ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut vec_ranked: Vec<RankedItem> = eligible
        .iter()
        .filter(|(_, _, _, _, vec_score)| *vec_score > 0.0)
        .map(|(m, _, _, _, vec_score)| RankedItem {
            id: m.id.clone(),
            score: *vec_score,
        })
        .collect();
    vec_ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });

    let fused = if kw_ranked.is_empty() {
        single_list_ranks(
            &vec_ranked,
            policy.fusion_weights.semantic,
            policy.fusion_weights,
        )
    } else if vec_ranked.is_empty() {
        single_list_ranks(
            &kw_ranked,
            policy.fusion_weights.keyword,
            policy.fusion_weights,
        )
    } else {
        rrf_fuse(&kw_ranked, &vec_ranked, policy.fusion_weights)
    };

    // Step 3: modifiers, gate, and final score.
    let mut scored: Vec<ScoredMemory> = eligible
        .into_iter()
        .map(|(memory, _embedding, scope_score, kw, vec_score)| {
            let fuse = fused.get(&memory.id).copied().unwrap_or(0.0);
            let modifier = modifier_score(&memory, &parsed, now, policy.fusion_weights);
            let base = fuse * policy.fusion_weights.fusion_scale + modifier + scope_score;
            let final_score = apply_standing_gate(base, &memory, policy.require_role_trust);
            ScoredMemory {
                memory,
                score: final_score,
                keyword: kw,
                semantic: vec_score,
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.memory.updated_at.cmp(&a.memory.updated_at))
            .then_with(|| a.memory.id.cmp(&b.memory.id))
    });

    // Step 4: optional relation expansion.
    if policy.relation_expansion {
        let seeds: Vec<Memory> = scored
            .iter()
            .take(limit)
            .map(|s| s.memory.clone())
            .collect();
        let pool: Vec<Memory> = scored.iter().map(|s| s.memory.clone()).collect();
        let expanded = expand_relation_candidates(&pool, &seeds, 1, 32);
        let expanded_ids: HashSet<&str> = expanded.iter().map(|m| m.id.as_str()).collect();
        scored.retain(|s| expanded_ids.contains(s.memory.id.as_str()));
    }

    // Step 5: limit, then dedupe (exact text duplicates).
    scored.truncate(limit.saturating_mul(2).max(limit));
    let memories: Vec<Memory> = scored.iter().map(|s| s.memory.clone()).collect();
    let deduped = dedupe_results(&memories, limit.saturating_mul(2));
    let mut kept: Vec<ScoredMemory> = Vec::new();
    for memory in deduped {
        if let Some(entry) = scored.iter().find(|s| s.memory.id == memory.id) {
            kept.push(entry.clone());
        }
        if kept.len() >= limit {
            break;
        }
    }
    kept
}

fn single_list_ranks(
    list: &[RankedItem],
    list_weight: f64,
    weights: FusionWeights,
) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < list.len() {
        let mut j = i + 1;
        while j < list.len() && (list[j].score - list[i].score).abs() < f64::EPSILON {
            j += 1;
        }
        let avg_rank = (i + 1 + j) as f64 / 2.0;
        for item in &list[i..j] {
            out.insert(item.id.clone(), list_weight / (weights.rrf_k + avg_rank));
        }
        i = j;
    }
    out
}

/// Weekday bucket label for pattern mining (UTC).
#[must_use]
pub fn weekday_hour_bucket(at: DateTime<Utc>) -> String {
    let names = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    format!(
        "{} {:02}:00 UTC",
        names[at.weekday().num_days_from_sunday() as usize],
        at.hour()
    )
}

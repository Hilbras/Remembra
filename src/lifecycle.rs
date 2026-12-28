//! Memory lifecycle & multi-signal decay (ported from Remembra V4.5, plan §8).
//!
//! A composite health score considers age, last-seen recency, importance,
//! confidence, trust, retrieval frequency, and relation strength. Memories
//! below the aging threshold enter the `aging` state; below the archive
//! threshold `maintain` archives them.

use chrono::{DateTime, Utc};

use crate::model::{Memory, MemoryType, RetentionMode, TrustLevel};

/// Current lifecycle state of a memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LifecycleState {
    Active,
    Aging,
    Archived,
    Quarantined,
    Deleted,
}

impl LifecycleState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Aging => "aging",
            Self::Archived => "archived",
            Self::Quarantined => "quarantined",
            Self::Deleted => "deleted",
        }
    }
}

/// Signals available for the health-score computation.
#[derive(Debug, Clone, Default)]
pub struct AgingContext {
    /// How many times this memory surfaced in searches over the window.
    pub retrieval_count: Option<u32>,
    /// Number of typed relations pointing to/from this memory.
    pub relation_count: Option<u32>,
}

/// Per-signal weight configuration.
#[derive(Debug, Clone, Copy)]
pub struct DecayWeights {
    pub age: f64,
    pub last_seen: f64,
    pub importance: f64,
    pub confidence: f64,
    pub retrieval: f64,
    pub trust: f64,
    pub relations: f64,
}

impl Default for DecayWeights {
    fn default() -> Self {
        Self {
            age: 0.15,
            last_seen: 0.25,
            importance: 0.20,
            confidence: 0.10,
            retrieval: 0.15,
            trust: 0.10,
            relations: 0.05,
        }
    }
}

/// Thresholds controlling the lifecycle state.
#[derive(Debug, Clone, Copy)]
pub struct LifecycleThresholds {
    /// Below this health score a memory is `aging`.
    pub health_aging_threshold: f64,
    /// Below this health score `maintain` archives the memory.
    pub health_archive_threshold: f64,
    /// Age in days after which an inactive memory ages even with high health.
    pub age_threshold_days: f64,
}

impl Default for LifecycleThresholds {
    fn default() -> Self {
        Self {
            health_aging_threshold: 0.35,
            health_archive_threshold: 0.15,
            age_threshold_days: 30.0,
        }
    }
}

fn age_score(created_at: DateTime<Utc>, now: DateTime<Utc>) -> f64 {
    let age_days = (now - created_at).num_milliseconds() as f64 / 86_400_000.0;
    // Half-life of 90 days.
    (-(std::f64::consts::LN_2 * age_days) / 90.0).exp()
}

fn last_seen_score(memory: &Memory, now: DateTime<Utc>) -> f64 {
    let reference = memory.last_seen.unwrap_or(memory.updated_at);
    let ago_days = (now - reference).num_milliseconds() as f64 / 86_400_000.0;
    if ago_days < 0.0 {
        return 1.0;
    }
    (-(std::f64::consts::LN_2 * ago_days) / 90.0).exp()
}

fn trust_score(trust: TrustLevel) -> f64 {
    match trust {
        TrustLevel::System => 1.0,
        TrustLevel::Verified => 0.95,
        TrustLevel::Trusted => 0.8,
        TrustLevel::Unverified => 0.4,
    }
}

fn retrieval_score(count: Option<u32>) -> f64 {
    match count {
        None | Some(0) => 0.2,
        Some(count) => (0.5 + 0.45 * (f64::from(count) + 1.0).ln() / 100f64.ln()).min(1.0),
    }
}

fn relation_score(count: Option<u32>) -> f64 {
    match count {
        None | Some(0) => 0.3,
        Some(count) => (0.4 + 0.6 * (f64::from(count) / 10.0).min(1.0)).min(1.0),
    }
}

/// Compute a composite health score in [0, 1]; higher is healthier.
#[must_use]
pub fn compute_health(memory: &Memory, context: &AgingContext, weights: DecayWeights) -> f64 {
    let now = Utc::now();
    let age = age_score(memory.created_at, now) * weights.age;
    let last_seen = last_seen_score(memory, now) * weights.last_seen;
    let importance = (f64::from(memory.importance) / 5.0) * weights.importance;
    let confidence = memory.confidence * weights.confidence;
    let retrieval = retrieval_score(context.retrieval_count) * weights.retrieval;
    let trust = trust_score(memory.trust) * weights.trust;
    let relations = relation_score(context.relation_count) * weights.relations;
    age + last_seen + importance + confidence + retrieval + trust + relations
}

/// Determine the lifecycle state from health, retention, and type.
#[must_use]
pub fn lifecycle_state(
    memory: &Memory,
    context: &AgingContext,
    thresholds: &LifecycleThresholds,
    weights: DecayWeights,
) -> LifecycleState {
    if memory.archived || memory.archived_at.is_some() {
        return LifecycleState::Archived;
    }
    if memory
        .meta
        .as_ref()
        .and_then(|m| m.quarantined)
        .unwrap_or(false)
    {
        return LifecycleState::Quarantined;
    }
    if matches!(
        memory.retention,
        Some(RetentionMode::Pinned | RetentionMode::NeverExpire)
    ) {
        return LifecycleState::Active;
    }
    if matches!(
        memory.memory_type,
        MemoryType::Role | MemoryType::Instruction
    ) {
        return LifecycleState::Active;
    }

    let health = compute_health(memory, context, weights);
    let last_active = memory.last_seen.unwrap_or(memory.updated_at);
    let days_since_active = (Utc::now() - last_active).num_milliseconds() as f64 / 86_400_000.0;
    if days_since_active > thresholds.age_threshold_days * 3.0 && health < 0.6 {
        return LifecycleState::Aging;
    }
    if health < thresholds.health_archive_threshold || health < thresholds.health_aging_threshold {
        return LifecycleState::Aging;
    }
    LifecycleState::Active
}

/// Parsed `REMEMBRA_DECAY_WEIGHTS` (semicolon-separated key=value).
///
/// Weights summing above 1 are refused at parse time.
pub fn parse_decay_weights(raw: Option<&str>) -> Result<DecayWeights, String> {
    let defaults = DecayWeights::default();
    let Some(raw) = raw else {
        return Ok(defaults);
    };
    let mut parsed: Vec<(String, f64)> = Vec::new();
    for pair in raw.split(';') {
        let mut parts = pair.trim().split('=');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let key = key.trim();
        let Ok(number) = value.trim().parse::<f64>() else {
            continue;
        };
        if !number.is_finite() || !(0.0..=1.0).contains(&number) {
            continue;
        }
        let known = [
            "age",
            "lastSeen",
            "importance",
            "confidence",
            "retrieval",
            "trust",
            "relations",
        ]
        .contains(&key);
        if known {
            parsed.push((key.to_string(), number));
        }
    }
    if parsed.is_empty() {
        return Ok(defaults);
    }
    let total: f64 = parsed.iter().map(|(_, v)| *v).sum();
    if total > 1.0 {
        return Err(format!(
            "REMEMBRA_DECAY_WEIGHTS must sum to at most 1; the configured weights sum to {total:.2}"
        ));
    }
    let mut weights = defaults;
    let mut set: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for (key, value) in &parsed {
        match key.as_str() {
            "age" => weights.age = *value,
            "lastSeen" => weights.last_seen = *value,
            "importance" => weights.importance = *value,
            "confidence" => weights.confidence = *value,
            "retrieval" => weights.retrieval = *value,
            "trust" => weights.trust = *value,
            "relations" => weights.relations = *value,
            _ => continue,
        }
        set.insert(key.as_str());
    }
    let all = [
        "age",
        "lastSeen",
        "importance",
        "confidence",
        "retrieval",
        "trust",
        "relations",
    ];
    let missing = all.iter().filter(|k| !set.contains(*k)).count();
    let distribute = if total > 0.0 && missing > 0 {
        (1.0 - total) / missing as f64
    } else if total == 0.0 && missing > 0 {
        1.0 / missing as f64
    } else {
        0.0
    };
    for key in all {
        if !set.contains(key) {
            match key {
                "age" => weights.age = distribute,
                "lastSeen" => weights.last_seen = distribute,
                "importance" => weights.importance = distribute,
                "confidence" => weights.confidence = distribute,
                "retrieval" => weights.retrieval = distribute,
                "trust" => weights.trust = distribute,
                "relations" => weights.relations = distribute,
                _ => {}
            }
        }
    }
    Ok(weights)
}

/// Score penalty applied to search ranking for aging memories.
#[must_use]
pub fn aging_score_penalty(state: LifecycleState) -> f64 {
    match state {
        LifecycleState::Aging => -50.0,
        _ => 0.0,
    }
}

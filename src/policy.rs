//! Memory policy configuration (ported from Remembra V5 policy.ts).
//!
//! Loads from `REMEMBRA_POLICY_FILE` (YAML) with `REMEMBRA_*` environment
//! overrides. Unknown keys and out-of-range weights are refused.

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};
use crate::model::RetentionMode;
use crate::retrieval::{FusionWeights, LexicalWeights};
use crate::security::SensitiveAction;

/// Policy for extraction.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ExtractionPolicy {
    pub enabled: bool,
}

/// Policy for standing-instruction trust.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RolesPolicy {
    pub require_trust: bool,
}

/// Policy for sensitive data.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SensitivePolicy {
    pub action: SensitiveAction,
}

/// Policy for lifecycle default retention.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LifecyclePolicy {
    pub default: RetentionMode,
}

/// Policy for retrieval toggles.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RetrievalPolicy {
    pub reranking: bool,
    pub diversity: bool,
    pub relation_expansion: bool,
    pub fusion_weights: Option<FusionWeights>,
}

/// Policy for provenance requirements.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ProvenancePolicy {
    pub required: bool,
}

/// The full memory policy.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MemoryPolicy {
    pub extraction: ExtractionPolicy,
    pub roles: RolesPolicy,
    pub sensitive_data: SensitivePolicy,
    pub lifecycle: LifecyclePolicy,
    pub retrieval: RetrievalPolicy,
    pub provenance: ProvenancePolicy,
}

impl Default for MemoryPolicy {
    fn default() -> Self {
        Self {
            extraction: ExtractionPolicy { enabled: true },
            roles: RolesPolicy {
                require_trust: true,
            },
            sensitive_data: SensitivePolicy {
                action: SensitiveAction::Redact,
            },
            lifecycle: LifecyclePolicy {
                default: RetentionMode::Decaying,
            },
            retrieval: RetrievalPolicy {
                reranking: true,
                diversity: true,
                relation_expansion: false,
                fusion_weights: None,
            },
            provenance: ProvenancePolicy { required: true },
        }
    }
}

/// YAML file shape for `REMEMBRA_POLICY_FILE`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    extraction: ExtractionSection,
    roles: RolesSection,
    #[serde(rename = "sensitiveData")]
    sensitive_data: SensitiveSection,
    lifecycle: LifecycleSection,
    retrieval: RetrievalSection,
    provenance: ProvenanceSection,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtractionSection {
    enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RolesSection {
    #[serde(rename = "requireTrust")]
    require_trust: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SensitiveSection {
    action: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LifecycleSection {
    default: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetrievalSection {
    reranking: bool,
    diversity: bool,
    #[serde(rename = "relationExpansion")]
    relation_expansion: bool,
    #[serde(rename = "fusionWeights")]
    fusion_weights: Option<FusionWeightsFile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FusionWeightsFile {
    keyword: Option<f64>,
    semantic: Option<f64>,
    metadata: Option<f64>,
    recency: Option<f64>,
    confidence: Option<f64>,
    #[serde(rename = "rrfK")]
    rrf_k: Option<f64>,
    #[serde(rename = "fusionScale")]
    fusion_scale: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvenanceSection {
    required: bool,
}

fn invalid(message: impl Into<String>) -> RememberaError {
    RememberaError::InvalidInput(format!("memory policy: {}", message.into()))
}

/// Load the memory policy from `REMEMBRA_POLICY_FILE` and env overrides.
pub fn load_memory_policy() -> Result<MemoryPolicy> {
    let mut policy = MemoryPolicy::default();

    if let Ok(path) = std::env::var("REMEMBRA_POLICY_FILE")
        && !path.trim().is_empty()
    {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| invalid(format!("cannot read {path}: {e}")))?;
        let file: PolicyFile = serde_yaml_ng::from_str(&raw).map_err(|e| invalid(e.to_string()))?;
        policy.extraction.enabled = file.extraction.enabled;
        policy.roles.require_trust = file.roles.require_trust;
        policy.sensitive_data.action = SensitiveAction::parse(&file.sensitive_data.action)
            .ok_or_else(|| invalid("unknown sensitiveData.action"))?;
        policy.lifecycle.default = RetentionMode::parse(&file.lifecycle.default)
            .ok_or_else(|| invalid("unknown lifecycle.default"))?;
        policy.retrieval.reranking = file.retrieval.reranking;
        policy.retrieval.diversity = file.retrieval.diversity;
        policy.retrieval.relation_expansion = file.retrieval.relation_expansion;
        if let Some(fw) = file.retrieval.fusion_weights {
            let defaults = FusionWeights::default();
            let weights = FusionWeights {
                keyword: fw.keyword.unwrap_or(defaults.keyword),
                semantic: fw.semantic.unwrap_or(defaults.semantic),
                metadata: fw.metadata.unwrap_or(defaults.metadata),
                recency: fw.recency.unwrap_or(defaults.recency),
                confidence: fw.confidence.unwrap_or(defaults.confidence),
                rrf_k: fw.rrf_k.unwrap_or(defaults.rrf_k),
                fusion_scale: fw.fusion_scale.unwrap_or(defaults.fusion_scale),
            };
            weights.validate().map_err(invalid)?;
            policy.retrieval.fusion_weights = Some(weights);
        }
        policy.provenance.required = file.provenance.required;
    }

    // Environment overrides.
    if let Some(value) = bool_env("REMEMBRA_EXTRACTION_ENABLED")? {
        policy.extraction.enabled = value;
    }
    if let Some(value) = bool_env("REMEMBRA_ROLES_REQUIRE_TRUST")? {
        policy.roles.require_trust = value;
    }
    if let Some(value) = string_env("REMEMBRA_SENSITIVE_POLICY") {
        policy.sensitive_data.action = SensitiveAction::parse(&value)
            .ok_or_else(|| invalid("unknown REMEMBRA_SENSITIVE_POLICY"))?;
    }
    if let Some(value) = string_env("REMEMBRA_LIFECYCLE_DEFAULT") {
        policy.lifecycle.default = RetentionMode::parse(&value)
            .ok_or_else(|| invalid("unknown REMEMBRA_LIFECYCLE_DEFAULT"))?;
    }
    if let Some(value) = bool_env("REMEMBRA_RETRIEVAL_RERANKING")? {
        policy.retrieval.reranking = value;
    }
    if let Some(value) = bool_env("REMEMBRA_RETRIEVAL_DIVERSITY")? {
        policy.retrieval.diversity = value;
    }
    if let Some(value) = bool_env("REMEMBRA_RETRIEVAL_RELATION_EXPANSION")? {
        policy.retrieval.relation_expansion = value;
    }
    if let Some(value) = bool_env("REMEMBRA_PROVENANCE_REQUIRED")? {
        policy.provenance.required = value;
    }
    if let Some(value) = string_env("REMEMBRA_RETRIEVAL_FUSION_WEIGHTS") {
        let mut weights = policy
            .retrieval
            .fusion_weights
            .unwrap_or_else(FusionWeights::default);
        apply_fusion_env(&value, &mut weights)?;
        weights.validate().map_err(invalid)?;
        policy.retrieval.fusion_weights = Some(weights);
    }
    Ok(policy)
}

fn apply_fusion_env(raw: &str, weights: &mut FusionWeights) -> Result<()> {
    for pair in raw.split(';') {
        let mut parts = pair.trim().split('=');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let parsed: f64 = value
            .trim()
            .parse()
            .map_err(|_| invalid(format!("fusion weight {key} is not a number")))?;
        match key.trim() {
            "keyword" => weights.keyword = parsed,
            "semantic" => weights.semantic = parsed,
            "metadata" => weights.metadata = parsed,
            "recency" => weights.recency = parsed,
            "confidence" => weights.confidence = parsed,
            "rrfK" => weights.rrf_k = parsed,
            "fusionScale" => weights.fusion_scale = parsed,
            _ => return Err(invalid(format!("unknown fusion weight {key}"))),
        }
    }
    Ok(())
}

fn bool_env(name: &str) -> Result<Option<bool>> {
    let Ok(value) = std::env::var(name) else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.to_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(Some(true)),
        "0" | "false" | "no" | "off" => Ok(Some(false)),
        _ => Err(invalid(format!("{name} must be a boolean"))),
    }
}

fn string_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Default lexical weights for callers that do not configure them.
#[must_use]
pub fn default_lexical_weights() -> LexicalWeights {
    LexicalWeights::default()
}

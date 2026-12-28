//! Core memory model for Remembera.
//!
//! A memory is a typed, provenance-bearing statement scoped to a tenant (or
//! global), with a trust level and optional expiry. Relations are typed edges
//! between memories. Feedback signals drive trust recalibration.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The fourteen memory types Remembera stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum MemoryType {
    #[default]
    Fact,
    Preference,
    Decision,
    Constraint,
    Instruction,
    Role,
    Entity,
    Relationship,
    Event,
    History,
    Observation,
    Lesson,
    Pattern,
    Insight,
}

impl MemoryType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Preference => "preference",
            Self::Decision => "decision",
            Self::Constraint => "constraint",
            Self::Instruction => "instruction",
            Self::Role => "role",
            Self::Entity => "entity",
            Self::Relationship => "relationship",
            Self::Event => "event",
            Self::History => "history",
            Self::Observation => "observation",
            Self::Lesson => "lesson",
            Self::Pattern => "pattern",
            Self::Insight => "insight",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "fact" => Self::Fact,
            "preference" => Self::Preference,
            "decision" => Self::Decision,
            "constraint" => Self::Constraint,
            "instruction" => Self::Instruction,
            "role" => Self::Role,
            "entity" => Self::Entity,
            "relationship" => Self::Relationship,
            "event" => Self::Event,
            "history" => Self::History,
            "observation" => Self::Observation,
            "lesson" => Self::Lesson,
            "pattern" => Self::Pattern,
            "insight" => Self::Insight,
            _ => return None,
        })
    }
}

/// Trust classification. Instruction-like types inject only at trust >= trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum TrustLevel {
    #[default]
    Unverified,
    Trusted,
    Verified,
    System,
}

impl TrustLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::Trusted => "trusted",
            Self::Verified => "verified",
            Self::System => "system",
        }
    }

    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Unverified => 0,
            Self::Trusted => 1,
            Self::Verified => 2,
            Self::System => 3,
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "unverified" => Self::Unverified,
            "trusted" => Self::Trusted,
            "verified" => Self::Verified,
            "system" => Self::System,
            _ => return None,
        })
    }
}

/// Decay/protection mode. Absent = decaying (the default clocks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RetentionMode {
    Pinned,
    Persistent,
    Ephemeral,
    Decaying,
    NeverExpire,
}

impl RetentionMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Persistent => "persistent",
            Self::Ephemeral => "ephemeral",
            Self::Decaying => "decaying",
            Self::NeverExpire => "neverExpire",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "pinned" => Self::Pinned,
            "persistent" => Self::Persistent,
            "ephemeral" => Self::Ephemeral,
            "decaying" => Self::Decaying,
            "neverExpire" => Self::NeverExpire,
            _ => return None,
        })
    }
}

/// Typed relation edge between memories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum RelationKind {
    Supports,
    Contradicts,
    Supersedes,
    Refines,
    Duplicates,
    #[default]
    Related,
    Caused,
    InvalidatedBy,
}

impl RelationKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Supports => "supports",
            Self::Contradicts => "contradicts",
            Self::Supersedes => "supersedes",
            Self::Refines => "refines",
            Self::Duplicates => "duplicates",
            Self::Related => "related",
            Self::Caused => "caused",
            Self::InvalidatedBy => "invalidated_by",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "supports" => Self::Supports,
            "contradicts" => Self::Contradicts,
            "supersedes" => Self::Supersedes,
            "refines" => Self::Refines,
            "duplicates" => Self::Duplicates,
            "related" => Self::Related,
            "caused" => Self::Caused,
            "invalidated_by" => Self::InvalidatedBy,
            _ => return None,
        })
    }
}

/// Sensitivity band, ordered least to most sensitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum Sensitivity {
    Public,
    #[default]
    Internal,
    Confidential,
    Secret,
}

impl Sensitivity {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Secret => "secret",
        }
    }

    /// The four bands, least sensitive first.
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Public => 0,
            Self::Internal => 1,
            Self::Confidential => 2,
            Self::Secret => 3,
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "public" => Self::Public,
            "internal" => Self::Internal,
            "confidential" => Self::Confidential,
            "secret" => Self::Secret,
            _ => return None,
        })
    }
}

/// Where a memory came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum SourceType {
    #[default]
    Manual,
    Conversation,
    Agent,
    Import,
    System,
}

impl SourceType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Conversation => "conversation",
            Self::Agent => "agent",
            Self::Import => "import",
            Self::System => "system",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "manual" => Self::Manual,
            "conversation" => Self::Conversation,
            "agent" => Self::Agent,
            "import" => Self::Import,
            "system" => Self::System,
            _ => return None,
        })
    }
}

/// What produced a lesson memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LessonSource {
    AgentFailure,
    UserCorrection,
    RetrievalFeedback,
    CrossUserInsight,
}

impl LessonSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentFailure => "agent_failure",
            Self::UserCorrection => "user_correction",
            Self::RetrievalFeedback => "retrieval_feedback",
            Self::CrossUserInsight => "cross_user_insight",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "agent_failure" => Self::AgentFailure,
            "user_correction" => Self::UserCorrection,
            "retrieval_feedback" => Self::RetrievalFeedback,
            "cross_user_insight" => Self::CrossUserInsight,
            _ => return None,
        })
    }
}

/// Feedback on a retrieved memory's usefulness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FeedbackSignal {
    Useful,
    Harmful,
    Neutral,
}

impl FeedbackSignal {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Useful => "useful",
            Self::Harmful => "harmful",
            Self::Neutral => "neutral",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "useful" => Self::Useful,
            "harmful" => Self::Harmful,
            "neutral" => Self::Neutral,
            _ => return None,
        })
    }
}

/// The kind of signature a pattern miner detects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PatternKind {
    Tag,
    Project,
    TimeOfDay,
    Sequence,
}

impl PatternKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tag => "tag",
            Self::Project => "project",
            Self::TimeOfDay => "time-of-day",
            Self::Sequence => "sequence",
        }
    }
}

/// Provenance of a memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Provenance {
    #[serde(default)]
    pub source_type: SourceType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

impl Default for Provenance {
    fn default() -> Self {
        Self {
            source_type: SourceType::Manual,
            source_id: None,
            session_id: None,
            message_id: None,
            agent_id: None,
            agent_type: None,
            agent_version: None,
            conversation_id: None,
            task_id: None,
            run_id: None,
            provider: None,
        }
    }
}

/// Who owns a memory (V4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum MemoryOwner {
    User,
    Agent,
    Project,
    Organization,
    #[default]
    Global,
}

impl MemoryOwner {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Project => "project",
            Self::Organization => "organization",
            Self::Global => "global",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "user" => Self::User,
            "agent" => Self::Agent,
            "project" => Self::Project,
            "organization" => Self::Organization,
            "global" => Self::Global,
            _ => return None,
        })
    }
}

/// Memory visibility policy for multi-agent scoping (V4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum MemoryAccess {
    Private,
    Shared,
    #[default]
    Global,
}

impl MemoryAccess {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Shared => "shared",
            Self::Global => "global",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "private" => Self::Private,
            "shared" => Self::Shared,
            "global" => Self::Global,
            _ => return None,
        })
    }
}

/// Optional meta flags set by security checks and lifecycle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub injected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantined: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contradicted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressed_from: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compression_at: Option<String>,
}

/// Aggregated evidence backing an insight (sub tier).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceAggregate {
    pub claim: String,
    #[serde(default)]
    pub support_count: i64,
    #[serde(default)]
    pub contradiction_count: i64,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub source_hashes: Vec<String>,
}

fn default_confidence() -> f64 {
    0.5
}

/// A typed edge from one memory to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Relation {
    pub id: String,
    pub kind: RelationKind,
}

/// A stored memory record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Memory {
    pub id: String,
    #[serde(rename = "type")]
    pub memory_type: MemoryType,
    pub content: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub importance: u8,
    pub confidence: f64,
    pub trust: TrustLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<RetentionMode>,
    pub sensitivity: Sensitivity,
    pub provenance: Provenance,
    #[serde(default)]
    pub relations: Vec<Relation>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_validated: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson_source: Option<LessonSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_valid_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub archived: bool,
    /// Optimistic-concurrency counter (starts at 1, +1 on every update).
    #[serde(default = "default_version")]
    pub version: u32,
    /// V4.7 ownership and visibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<MemoryOwner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<MemoryAccess>,
    /// V4.4/V4.5 optional meta flags (injected, quarantined, contradicted, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<MemoryMeta>,
    /// V4.5 temporal bounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// V6 legal hold: blocks destruction (delete, archive), not visibility.
    #[serde(default)]
    pub legal_hold: bool,
    /// Last time this memory surfaced in search (decay signal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<DateTime<Utc>>,
    /// Set when archived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<DateTime<Utc>>,
    /// Main-tier: free-text explanation of why a memory was invalidated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub causal_context: Option<String>,
    /// Sub-tier: aggregated evidence backing an insight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_aggregate: Option<EvidenceAggregate>,
}

fn default_version() -> u32 {
    1
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            id: String::new(),
            memory_type: MemoryType::default(),
            content: String::new(),
            scope: "global".to_string(),
            tenant: None,
            tags: Vec::new(),
            importance: 3,
            confidence: 0.8,
            trust: TrustLevel::default(),
            retention: None,
            sensitivity: Sensitivity::default(),
            provenance: Provenance::default(),
            relations: Vec::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_validated: None,
            valid_until: None,
            lesson_source: None,
            pattern_valid_until: None,
            archived: false,
            version: 1,
            owner: None,
            access: None,
            meta: None,
            valid_from: None,
            observed_at: None,
            superseded_by: None,
            legal_hold: false,
            last_seen: None,
            archived_at: None,
            causal_context: None,
            evidence_aggregate: None,
        }
    }
}

/// Input for storing a memory.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StoreInput {
    #[serde(rename = "type", default)]
    pub memory_type: MemoryType,
    pub content: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub importance: Option<u8>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub trust: Option<TrustLevel>,
    #[serde(default)]
    pub retention: Option<RetentionMode>,
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    #[serde(default)]
    pub provenance: Option<Provenance>,
    #[serde(default)]
    pub lesson_source: Option<LessonSource>,
    #[serde(default)]
    pub pattern_valid_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub valid_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub related: Vec<RelationInput>,
    #[serde(default)]
    pub owner: Option<MemoryOwner>,
    #[serde(default)]
    pub access: Option<MemoryAccess>,
    #[serde(default)]
    pub legal_hold: Option<bool>,
    #[serde(default)]
    pub valid_from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub superseded_by: Option<String>,
    #[serde(default)]
    pub causal_context: Option<String>,
    #[serde(default)]
    pub evidence_aggregate: Option<EvidenceAggregate>,
    #[serde(default)]
    pub meta: Option<MemoryMeta>,
}

/// A relation requested on store.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RelationInput {
    pub id: String,
    #[serde(default)]
    pub kind: RelationKind,
}

/// Input for updating an existing memory.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct UpdateInput {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub importance: Option<u8>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub trust: Option<TrustLevel>,
    #[serde(default)]
    pub retention: Option<RetentionMode>,
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    #[serde(default)]
    pub valid_until: Option<DateTime<Utc>>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub owner: Option<MemoryOwner>,
    #[serde(default)]
    pub access: Option<MemoryAccess>,
    #[serde(default)]
    pub legal_hold: Option<bool>,
    #[serde(default)]
    pub meta: Option<MemoryMeta>,
    #[serde(default)]
    pub superseded_by: Option<String>,
    #[serde(default)]
    pub expected_version: Option<u32>,
}

/// Filters for listing memories.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ListQuery {
    #[serde(rename = "type", default)]
    pub memory_type: Option<MemoryType>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub trust_min: Option<TrustLevel>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// A hybrid retrieval request.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(rename = "type", default)]
    pub memory_type: Option<MemoryType>,
    #[serde(default)]
    pub types: Vec<MemoryType>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub trust_min: Option<TrustLevel>,
    #[serde(default)]
    pub include_archived: bool,
}

/// A search hit with its fused score.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchHit {
    pub memory: Memory,
    pub score: f64,
}

/// One feedback signal for a memory.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackInput {
    pub memory_id: String,
    pub signal: FeedbackSignal,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
}

/// Aggregated feedback counts for one memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FeedbackCount {
    pub memory_id: String,
    pub useful: i64,
    pub harmful: i64,
    pub neutral: i64,
}

/// Input for capturing a lesson learned from a failure or correction.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LessonInput {
    pub content: String,
    pub lesson_source: LessonSource,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub importance: Option<u8>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub related: Vec<String>,
    #[serde(default)]
    pub provenance: Option<Provenance>,
}

/// A recurring signature detected across memory episodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DetectedPattern {
    pub kind: PatternKind,
    pub key: String,
    pub detail: String,
    pub occurrences: usize,
    pub memory_ids: Vec<String>,
}

/// A source tenant for a cross-user insight.
///
/// Deserializes from either a bare tenant id (`"acme"`) or an object
/// (`{"tenant_id": "acme", "evidence_id": "..."}`).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct InsightSource {
    pub tenant_id: String,
    #[serde(default)]
    pub evidence_id: Option<String>,
}

impl<'de> Deserialize<'de> for InsightSource {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Helper {
            Tenant(String),
            Full {
                tenant_id: String,
                #[serde(default)]
                evidence_id: Option<String>,
            },
        }
        match Helper::deserialize(deserializer)? {
            Helper::Tenant(tenant_id) => Ok(Self {
                tenant_id,
                evidence_id: None,
            }),
            Helper::Full {
                tenant_id,
                evidence_id,
            } => Ok(Self {
                tenant_id,
                evidence_id,
            }),
        }
    }
}

/// Input for publishing a privacy-preserved cross-user insight.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InsightInput {
    pub claim: String,
    #[serde(default)]
    pub sources: Vec<InsightSource>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
}

/// Outcome of one maintenance pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct MaintainOutcome {
    pub promoted: Vec<String>,
    pub demoted: Vec<String>,
    pub patterns_created: Vec<String>,
    #[serde(default)]
    pub archived: Vec<String>,
}

/// One version in a memory's history.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HistoryVersion {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub current: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_at: Option<String>,
    pub content: String,
    pub diff: String,
}

/// Response from `history`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HistoryResponse {
    pub id: String,
    pub versions: Vec<HistoryVersion>,
    pub text: String,
}

/// One audit event.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AuditEvent {
    pub id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_id: Option<String>,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<serde_json::Value>,
    pub at: DateTime<Utc>,
}

/// Quality report for the corpus.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QualityReport {
    pub memories: QualityMemories,
    pub duplicate_rate: f64,
    pub conflict_rate: f64,
    pub stale_rate: f64,
    pub health_distribution: HealthDistribution,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QualityMemories {
    pub active: usize,
    pub archived: usize,
    pub deleted_total: usize,
    pub growth_rate_per_day: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HealthDistribution {
    pub active: usize,
    pub aging: usize,
    pub quarantined: usize,
}

/// Preview of what an import would do.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotPreview {
    pub total: usize,
    pub would_import: usize,
    pub would_skip: usize,
}

/// Check whether a memory has an explicit expiry that has passed.
#[must_use]
pub fn is_expired(memory: &Memory, now: DateTime<Utc>) -> bool {
    memory.valid_until.is_some_and(|until| until < now)
}

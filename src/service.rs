//! Memory service: the write path, hybrid retrieval, and the two-tier logic.
//!
//! - Main tier: lessons, feedback-driven trust recalibration, pattern mining.
//! - Sub tier: privacy-preserved cross-user insights and causal chain walks.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use chrono::{DateTime, Datelike, Timelike, Utc};
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::consolidation::{ConsolidationFindings, ConsolidationOptions, consolidate};
use crate::context::{ContextRequest, ContextSelection, select_context_memories};
use crate::diff::unified_diff;
use crate::error::{RememberaError, Result};
use crate::lifecycle::{AgingContext, LifecycleState, LifecycleThresholds, lifecycle_state};
use crate::model::{
    AuditEvent, DetectedPattern, FeedbackCount, FeedbackInput, HealthDistribution, HistoryResponse,
    HistoryVersion, InsightInput, InsightSource, LessonInput, ListQuery, MaintainOutcome, Memory,
    MemoryType, PatternKind, Provenance, QualityMemories, QualityReport, RelationInput,
    RelationKind, RetentionMode, SearchHit, SearchRequest, SnapshotPreview, SourceType, StoreInput,
    TrustLevel, UpdateInput,
};
use crate::retrieval::{RetrievalPolicy, SearchQuery, search_ranked};
use crate::security::{SensitiveAction, redaction_enabled, scan_injection, scan_sensitive};
use crate::snapshot::{Snapshot, build_snapshot, parse_snapshot, sign_snapshot, verify_snapshot};
use crate::store::{InsightRow, Store, hash_embedding};

/// Tunables for the learning loop and pattern miner.
#[derive(Debug, Clone)]
pub struct LearningOptions {
    /// `useful` signals needed to promote one trust level.
    pub promote_threshold: i64,
    /// `harmful` signals needed to demote one trust level.
    pub demote_threshold: i64,
    /// How long a memory's trust is held steady after recalibration.
    pub cooldown: chrono::Duration,
    /// Quiet gap that starts a new episode (milliseconds).
    pub episode_gap_ms: i64,
    /// Distinct episodes required before a signature is a pattern.
    pub min_occurrences: usize,
    /// Days until a promoted pattern should be revalidated.
    pub valid_days: i64,
}

impl Default for LearningOptions {
    fn default() -> Self {
        Self {
            promote_threshold: 3,
            demote_threshold: 2,
            cooldown: chrono::Duration::days(7),
            episode_gap_ms: 30 * 60 * 1000,
            min_occurrences: 3,
            valid_days: 30,
        }
    }
}

/// Outcome of a trust recalibration pass.
#[derive(Debug, Clone, Default)]
pub struct RecalibrationOutcome {
    pub promoted: Vec<String>,
    pub demoted: Vec<String>,
}

/// The main Memory service.
pub struct MemoryService {
    store: Store,
    default_tenant: Option<String>,
    learning: LearningOptions,
    /// In-process record of when each memory's trust was last recalibrated.
    last_recalibrated: Mutex<HashMap<String, DateTime<Utc>>>,
    /// Optional webhook dispatcher for mutation events.
    webhooks: Option<crate::webhooks::WebhookDispatcher>,
    /// Tenant enforcement mode.
    tenant_mode: crate::tenant::TenantMode,
    /// Operator tenant principal bound from the environment in strict mode.
    operator_principal: Option<crate::tenant::TenantPrincipal>,
    /// Path to the durable job ledger (derived from the database path).
    job_ledger_path: std::path::PathBuf,
}

impl MemoryService {
    /// Create a service over an open store.
    #[must_use]
    pub fn new(store: Store, config: &Config) -> Self {
        Self {
            store,
            default_tenant: config.default_tenant.clone(),
            learning: LearningOptions::default(),
            last_recalibrated: Mutex::new(HashMap::new()),
            webhooks: crate::webhooks::WebhookDispatcher::from_env().ok(),
            tenant_mode: config.tenant_mode,
            operator_principal: config.operator_principal.clone(),
            job_ledger_path: config.db_path.with_extension("jobs.db"),
        }
    }

    /// Attach a webhook dispatcher (builder style).
    #[must_use]
    pub fn with_webhooks(mut self, webhooks: crate::webhooks::WebhookDispatcher) -> Self {
        self.webhooks = Some(webhooks);
        self
    }

    /// Tenant enforcement mode.
    #[must_use]
    pub fn tenant_mode(&self) -> crate::tenant::TenantMode {
        self.tenant_mode
    }

    /// Operator tenant principal (strict mode).
    #[must_use]
    pub fn operator_principal(&self) -> Option<&crate::tenant::TenantPrincipal> {
        self.operator_principal.as_ref()
    }

    /// Path to the durable job ledger.
    #[must_use]
    pub fn job_ledger_path(&self) -> std::path::PathBuf {
        self.job_ledger_path.clone()
    }

    /// Recorded webhook deliveries (diagnostics).
    #[must_use]
    pub fn webhook_deliveries(&self) -> Vec<crate::webhooks::WebhookDelivery> {
        self.webhooks
            .as_ref()
            .map(crate::webhooks::WebhookDispatcher::deliveries)
            .unwrap_or_default()
    }

    /// Emit a webhook event for a committed mutation.
    fn emit_webhook(&self, event: &str, payload: &serde_json::Value) {
        if let Some(dispatcher) = &self.webhooks {
            dispatcher.emit(event, payload, None);
        }
    }

    /// Replace the learning options (builder style).
    #[must_use]
    pub fn with_learning(mut self, learning: LearningOptions) -> Self {
        self.learning = learning;
        self
    }

    /// Borrow the underlying store.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    // ── write path ─────────────────────────────────────────────────────────

    /// Store a new memory.
    pub fn store_memory(&self, input: StoreInput) -> Result<Memory> {
        validate_content(&input.content)?;
        if input.importance.is_some_and(|i| i > 10) {
            return Err(RememberaError::InvalidInput(
                "importance must be 0..=10".to_string(),
            ));
        }
        if let Some(c) = input.confidence
            && !(0.0..=1.0).contains(&c)
        {
            return Err(RememberaError::InvalidInput(
                "confidence must be within 0..=1".to_string(),
            ));
        }
        let provenance = input.provenance.unwrap_or_default();
        let trust = input
            .trust
            .unwrap_or_else(|| default_trust(provenance.source_type));
        let tenant = input.tenant.or_else(|| self.default_tenant.clone());
        let id = new_memory_id();
        let now = Utc::now();

        // Security gate: sensitive-data policy + PII redaction + injection scan.
        let mut content = input.content;
        let policy = crate::security::sensitive_policy_from_env();
        let sensitive = scan_sensitive(&content, policy);
        if sensitive.detected {
            match sensitive.action {
                SensitiveAction::Reject => {
                    return Err(RememberaError::InvalidInput(
                        "content contains sensitive data and was rejected by policy".to_string(),
                    ));
                }
                _ => content = sensitive.text,
            }
        }
        let mut meta = input.meta;
        let mut effective_trust = trust;
        if sensitive.quarantine {
            effective_trust = TrustLevel::Unverified;
            let entry = meta.get_or_insert_with(crate::model::MemoryMeta::default);
            entry.quarantined = Some(true);
        }
        if redaction_enabled() && sensitive.action == SensitiveAction::Allow {
            let pii = crate::security::redact(&content);
            if pii.changed {
                content = pii.text;
            }
        }
        let injection = scan_injection(&content, &crate::security::injection_patterns_from_env());
        if injection.flagged {
            let entry = meta.get_or_insert_with(crate::model::MemoryMeta::default);
            entry.injected = Some(true);
            effective_trust = TrustLevel::Unverified;
        }

        let memory = Memory {
            id: id.clone(),
            memory_type: input.memory_type,
            content,
            scope: input.scope.unwrap_or_else(|| "global".to_string()),
            tenant,
            tags: dedupe(input.tags),
            importance: input.importance.unwrap_or(3),
            confidence: input.confidence.unwrap_or(0.8),
            trust: effective_trust,
            retention: input.retention,
            sensitivity: input.sensitivity.unwrap_or_default(),
            provenance,
            relations: Vec::new(),
            created_at: now,
            updated_at: now,
            last_validated: None,
            valid_until: input.valid_until,
            lesson_source: input.lesson_source,
            pattern_valid_until: input.pattern_valid_until,
            archived: false,
            version: 1,
            owner: input.owner,
            access: input.access,
            meta,
            valid_from: input.valid_from,
            observed_at: input.observed_at,
            superseded_by: input.superseded_by,
            legal_hold: input.legal_hold.unwrap_or(false),
            last_seen: None,
            archived_at: None,
            causal_context: input.causal_context,
            evidence_aggregate: input.evidence_aggregate,
        };
        let embedding = hash_embedding(&memory.content, self.store.embedding_dims());
        self.store.insert_memory(&memory, &embedding)?;
        for relation in &input.related {
            self.store.add_relation(&id, &relation.id, relation.kind)?;
        }
        self.store
            .append_audit(Some(&id), "store", None, None, now)?;
        self.emit_webhook(
            "memory.store",
            &serde_json::json!({ "id": id, "type": memory.memory_type.as_str(), "scope": memory.scope }),
        );
        // Return the stored memory with its relations materialized.
        self.get(&id)?.ok_or_else(|| RememberaError::NotFound(id))
    }

    /// Fetch one memory.
    pub fn get(&self, id: &str) -> Result<Option<Memory>> {
        self.store.get_memory(id)
    }

    /// Fetch one memory's relations already attached.
    pub fn get_with_relations(&self, id: &str) -> Result<Option<Memory>> {
        self.store.get_memory(id)
    }

    /// Update mutable fields of an existing memory.
    pub fn update(&self, id: &str, input: UpdateInput) -> Result<Memory> {
        let Some(mut memory) = self.store.get_memory(id)? else {
            return Err(RememberaError::NotFound(id.to_string()));
        };
        if let Some(expected) = input.expected_version
            && memory.version != expected
        {
            return Err(RememberaError::Conflict(format!(
                "memory {id} is at version {}, expected {expected}",
                memory.version
            )));
        }
        let previous_content = memory.content.clone();
        let mut content_changed = false;
        if let Some(content) = input.content {
            validate_content(&content)?;
            if content != memory.content {
                content_changed = true;
            }
            memory.content = content;
        }
        if content_changed {
            let reason = input.reason.as_deref();
            self.store
                .append_history(id, &previous_content, memory.updated_at, reason)?;
        }
        if let Some(scope) = input.scope {
            memory.scope = scope;
        }
        if let Some(tags) = input.tags {
            memory.tags = dedupe(tags);
        }
        if let Some(importance) = input.importance {
            if importance > 10 {
                return Err(RememberaError::InvalidInput(
                    "importance must be 0..=10".to_string(),
                ));
            }
            memory.importance = importance;
        }
        if let Some(confidence) = input.confidence {
            if !(0.0..=1.0).contains(&confidence) {
                return Err(RememberaError::InvalidInput(
                    "confidence must be within 0..=1".to_string(),
                ));
            }
            memory.confidence = confidence;
        }
        if let Some(trust) = input.trust {
            memory.trust = trust;
            memory.last_validated = Some(Utc::now());
        }
        if let Some(retention) = input.retention {
            memory.retention = Some(retention);
        }
        if let Some(sensitivity) = input.sensitivity {
            memory.sensitivity = sensitivity;
        }
        if let Some(valid_until) = input.valid_until {
            memory.valid_until = Some(valid_until);
        }
        if let Some(owner) = input.owner {
            memory.owner = Some(owner);
        }
        if let Some(access) = input.access {
            memory.access = Some(access);
        }
        if let Some(legal_hold) = input.legal_hold {
            memory.legal_hold = legal_hold;
        }
        if let Some(meta) = input.meta {
            memory.meta = Some(meta);
        }
        if let Some(superseded_by) = input.superseded_by {
            memory.superseded_by = Some(superseded_by);
        }
        memory.updated_at = Utc::now();
        memory.version = memory.version.saturating_add(1);
        self.store.update_memory(&memory)?;
        self.store
            .append_audit(Some(id), "update", None, None, memory.updated_at)?;
        self.emit_webhook("memory.update", &serde_json::json!({ "id": id }));
        self.store
            .get_memory(id)?
            .ok_or_else(|| RememberaError::NotFound(id.to_string()))
    }

    /// Soft-delete by archiving. A legal hold blocks archival.
    pub fn archive(&self, id: &str) -> Result<Option<Memory>> {
        let Some(mut memory) = self.store.get_memory(id)? else {
            return Ok(None);
        };
        if memory.legal_hold {
            return Err(RememberaError::Conflict(format!(
                "memory {id} is under a legal hold and cannot be archived"
            )));
        }
        memory.archived = true;
        memory.archived_at = Some(Utc::now());
        memory.updated_at = Utc::now();
        memory.version = memory.version.saturating_add(1);
        self.store.update_memory(&memory)?;
        self.store
            .append_audit(Some(id), "archive", None, None, memory.updated_at)?;
        self.emit_webhook("memory.archive", &serde_json::json!({ "id": id }));
        Ok(Some(memory))
    }

    /// Permanent delete (honours legal hold).
    pub fn forget(&self, id: &str) -> Result<bool> {
        let Some(memory) = self.store.get_memory(id)? else {
            return Ok(false);
        };
        if memory.legal_hold {
            return Err(RememberaError::Conflict(format!(
                "memory {id} is under a legal hold and cannot be deleted"
            )));
        }
        self.store
            .append_audit(Some(id), "delete", None, None, Utc::now())?;
        self.store.delete_memory(id)
    }

    /// Add typed relations from one memory to others.
    pub fn relate(&self, id: &str, related: &[String], kind: RelationKind) -> Result<()> {
        if self.store.get_memory(id)?.is_none() {
            return Err(RememberaError::NotFound(id.to_string()));
        }
        for target in related {
            self.store.add_relation(id, target, kind)?;
        }
        Ok(())
    }

    /// List memories by filters.
    pub fn list(&self, query: &ListQuery) -> Result<Vec<Memory>> {
        let limit = query.limit.unwrap_or(50).min(500);
        self.store.list_memories(
            query.memory_type,
            query.scope.as_deref(),
            query.tenant.as_deref(),
            query.tag.as_deref(),
            query.trust_min,
            query.include_archived,
            limit,
        )
    }

    // ── retrieval ──────────────────────────────────────────────────────────

    /// Hybrid retrieval through the multi-stage retrieval engine.
    pub fn search(&self, request: &SearchRequest) -> Result<Vec<SearchHit>> {
        let query_text = request.query.trim();
        if query_text.is_empty() {
            return Err(RememberaError::InvalidInput(
                "query must not be empty".to_string(),
            ));
        }
        let limit = request.limit.unwrap_or(20).clamp(1, 200);
        let query_embedding = hash_embedding(query_text, self.store.embedding_dims());
        let candidates = self.store.memories_with_embeddings()?;

        // Pre-filter by the request's structural filters, then run the pipeline.
        let filtered: Vec<(Memory, Vec<f32>)> = candidates
            .into_iter()
            .filter(|(memory, _)| {
                if !request.include_archived && memory.archived {
                    return false;
                }
                if let Some(kind) = request.memory_type
                    && memory.memory_type != kind
                {
                    return false;
                }
                if !request.types.is_empty() && !request.types.contains(&memory.memory_type) {
                    return false;
                }
                if let Some(tenant) = &request.tenant
                    && memory.tenant.as_deref() != Some(tenant.as_str())
                {
                    return false;
                }
                if let Some(trust_min) = request.trust_min
                    && memory.trust.rank() < trust_min.rank()
                {
                    return false;
                }
                !(!request.tags.is_empty() && !request.tags.iter().all(|t| memory.tags.contains(t)))
            })
            .collect();

        let policy = RetrievalPolicy {
            relation_expansion: true,
            ..RetrievalPolicy::default()
        };
        let query = SearchQuery {
            query: query_text.to_string(),
            scope: request.scope.clone(),
            limit,
            include_archived: request.include_archived,
        };
        let ranked = search_ranked(&filtered, &query, &query_embedding, policy);
        Ok(ranked
            .into_iter()
            .map(|entry| SearchHit {
                memory: entry.memory,
                score: entry.score,
            })
            .collect())
    }

    // ── context ────────────────────────────────────────────────────────────

    /// Assemble a token-bounded context from ranked memories.
    pub fn context(&self, request: &ContextRequest) -> Result<ContextSelection> {
        let request = request.validate()?;
        let memories = if request.query.trim().is_empty() {
            self.store.list_memories(
                None,
                request.scope.as_deref(),
                None,
                None,
                None,
                request.include_archived,
                usize::MAX,
            )?
        } else {
            let hits = self.search(&SearchRequest {
                query: request.query.clone(),
                limit: Some(request.limit),
                memory_type: None,
                types: Vec::new(),
                tags: Vec::new(),
                scope: request.scope.clone(),
                tenant: None,
                trust_min: None,
                include_archived: request.include_archived,
            })?;
            hits.into_iter().map(|h| h.memory).collect()
        };
        let now = Utc::now();
        let filtered: Vec<Memory> = memories
            .into_iter()
            .filter(|m| {
                if !request.include_archived && (m.archived || m.archived_at.is_some()) {
                    return false;
                }
                if !request.include_quarantined
                    && m.meta
                        .as_ref()
                        .and_then(|meta| meta.quarantined)
                        .unwrap_or(false)
                {
                    return false;
                }
                if !request.include_expired && m.valid_until.is_some_and(|until| until < now) {
                    return false;
                }
                if !request.include_future && m.valid_from.is_some_and(|from| from > now) {
                    return false;
                }
                true
            })
            .take(request.limit)
            .collect();
        select_context_memories(&filtered, request.max_tokens)
    }

    // ── history & audit ────────────────────────────────────────────────────

    /// Version history for a memory with unified diffs (newest first).
    pub fn history(&self, id: &str, limit: Option<usize>) -> Result<HistoryResponse> {
        let Some(memory) = self.store.get_memory(id)? else {
            return Err(RememberaError::NotFound(id.to_string()));
        };
        let rows = self.store.history(id, limit)?;
        let mut versions: Vec<HistoryVersion> = vec![HistoryVersion {
            current: true,
            file: None,
            at: Some(memory.updated_at.to_rfc3339()),
            snapshot_at: None,
            reason: None,
            superseded_at: None,
            content: memory.content.clone(),
            diff: String::new(),
        }];
        for row in rows {
            versions.push(HistoryVersion {
                current: false,
                file: None,
                at: Some(row.at.clone()),
                snapshot_at: Some(row.snapshot_at.clone()),
                reason: row.reason.clone(),
                superseded_at: row.superseded_at.clone(),
                content: row.content.clone(),
                diff: String::new(),
            });
        }
        for index in 0..versions.len() {
            if index + 1 < versions.len() {
                let older = &versions[index + 1];
                let newer = &versions[index];
                let from_label = older.at.clone().unwrap_or_else(|| "older".to_string());
                let to_label = newer.at.clone().unwrap_or_else(|| "current".to_string());
                versions[index].diff =
                    unified_diff(&older.content, &newer.content, &from_label, &to_label);
            }
        }
        let text = render_history_text(id, &versions);
        Ok(HistoryResponse {
            id: id.to_string(),
            versions,
            text,
        })
    }

    /// Audit events, newest first.
    pub fn audit(&self, limit: usize, since: Option<DateTime<Utc>>) -> Result<Vec<AuditEvent>> {
        let rows = self.store.get_audit(limit, since)?;
        Ok(rows
            .into_iter()
            .map(|row| AuditEvent {
                id: row.id,
                memory_id: row.memory_id,
                action: row.action,
                actor: row.actor,
                detail: row.detail,
                at: row.at,
            })
            .collect())
    }

    /// Append one audit event directly.
    pub fn record_audit(
        &self,
        memory_id: Option<&str>,
        action: &str,
        actor: Option<&str>,
        detail: Option<&serde_json::Value>,
    ) -> Result<()> {
        self.store
            .append_audit(memory_id, action, actor, detail, Utc::now())
    }

    // ── quality & consolidation ────────────────────────────────────────────

    /// Aggregate quality report over the active corpus.
    pub fn quality(&self) -> Result<QualityReport> {
        let all = self
            .store
            .list_memories(None, None, None, None, None, true, usize::MAX)?;
        let now = Utc::now();
        let active = all
            .iter()
            .filter(|m| {
                !m.archived
                    && m.archived_at.is_none()
                    && !m
                        .meta
                        .as_ref()
                        .and_then(|meta| meta.quarantined)
                        .unwrap_or(false)
            })
            .count();
        let archived = all
            .iter()
            .filter(|m| m.archived || m.archived_at.is_some())
            .count();
        let quarantined = all
            .iter()
            .filter(|m| {
                m.meta
                    .as_ref()
                    .and_then(|meta| meta.quarantined)
                    .unwrap_or(false)
            })
            .count();
        let thresholds = LifecycleThresholds::default();
        let weights = crate::lifecycle::DecayWeights::default();
        let aging = all
            .iter()
            .filter(|m| {
                lifecycle_state(m, &AgingContext::default(), &thresholds, weights)
                    == LifecycleState::Aging
            })
            .count();
        let mut seen: HashSet<String> = HashSet::new();
        let mut duplicates = 0usize;
        for memory in &all {
            let fp = format!(
                "{}|{}|{}",
                memory.memory_type.as_str(),
                memory.scope,
                memory.content.trim().to_lowercase()
            );
            if !seen.insert(fp) {
                duplicates += 1;
            }
        }
        let contradictions = all
            .iter()
            .filter(|m| {
                m.meta
                    .as_ref()
                    .and_then(|meta| meta.contradicted)
                    .unwrap_or(false)
            })
            .count();
        let total = all.len();
        let oldest = all.iter().map(|m| m.created_at).min();
        let days = oldest
            .map(|t| ((now - t).num_milliseconds() as f64 / 86_400_000.0).max(1.0))
            .unwrap_or(1.0);
        let deleted_total = self
            .store
            .get_audit(100_000, None)?
            .into_iter()
            .filter(|e| e.action == "delete")
            .count();
        Ok(QualityReport {
            memories: QualityMemories {
                active,
                archived,
                deleted_total,
                growth_rate_per_day: (total as f64 / days * 10.0).round() / 10.0,
            },
            duplicate_rate: ratio(duplicates, total),
            conflict_rate: ratio(contradictions, total),
            stale_rate: ratio(aging, total),
            health_distribution: HealthDistribution {
                active,
                aging,
                quarantined,
            },
        })
    }

    /// Run consolidation detection over the corpus.
    pub fn consolidate(&self, options: ConsolidationOptions) -> Result<ConsolidationFindings> {
        let memories = self
            .store
            .list_memories(None, None, None, None, None, false, usize::MAX)?;
        Ok(consolidate(&memories, options))
    }

    // ── snapshots ──────────────────────────────────────────────────────────

    /// Export a snapshot of every memory (including archived).
    pub fn export_snapshot(&self) -> Result<Snapshot> {
        let memories = self
            .store
            .list_memories(None, None, None, None, None, true, usize::MAX)?;
        Ok(build_snapshot(&memories))
    }

    /// Export and sign a snapshot with an HMAC key.
    pub fn export_signed_snapshot(&self, key: &[u8]) -> Result<Snapshot> {
        let mut snapshot = self.export_snapshot()?;
        sign_snapshot(&mut snapshot, key)?;
        Ok(snapshot)
    }

    /// Import a snapshot; returns (imported, skipped) counts.
    pub fn import_snapshot(&self, value: &serde_json::Value) -> Result<(usize, usize)> {
        let snapshot = parse_snapshot(value)?;
        self.import_parsed_snapshot(&snapshot)
    }

    /// Verify a signed snapshot and import it.
    pub fn import_signed_snapshot(
        &self,
        value: &serde_json::Value,
        key: &[u8],
    ) -> Result<(usize, usize)> {
        let snapshot = verify_snapshot(value, key)?;
        self.import_parsed_snapshot(&snapshot)
    }

    fn import_parsed_snapshot(&self, snapshot: &Snapshot) -> Result<(usize, usize)> {
        let mut imported = 0usize;
        let mut skipped = 0usize;
        for entry in &snapshot.memories {
            if self.store.get_memory(&entry.id)?.is_some() {
                skipped += 1;
                continue;
            }
            let trust = entry
                .trust
                .as_deref()
                .and_then(TrustLevel::parse)
                .unwrap_or(TrustLevel::Trusted);
            let retention = entry.retention.as_deref().and_then(RetentionMode::parse);
            let sensitivity = entry
                .sensitivity
                .as_deref()
                .and_then(crate::model::Sensitivity::parse)
                .unwrap_or_default();
            let provenance: Provenance = entry
                .provenance
                .clone()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let lesson_source = entry
                .lesson_source
                .as_deref()
                .and_then(crate::model::LessonSource::parse);
            let relations: Vec<(String, RelationKind)> = entry
                .relations
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.id, RelationKind::parse(&r.kind).unwrap_or_default()))
                .collect();
            let memory = Memory {
                id: entry.id.clone(),
                memory_type: entry.memory_type,
                content: entry.content.clone(),
                scope: entry.scope.clone(),
                tenant: entry.tenant_id.clone(),
                tags: dedupe(entry.tags.clone()),
                importance: entry.importance,
                confidence: entry.confidence.unwrap_or(0.8),
                trust,
                retention,
                sensitivity,
                provenance,
                relations: Vec::new(),
                created_at: entry.created_at,
                updated_at: entry.updated_at,
                last_validated: None,
                valid_until: entry.valid_until,
                lesson_source,
                pattern_valid_until: entry.pattern_valid_until,
                archived: entry.archived_at.is_some(),
                version: entry.version.unwrap_or(1),
                owner: None,
                access: None,
                meta: None,
                valid_from: None,
                observed_at: None,
                superseded_by: None,
                legal_hold: false,
                last_seen: None,
                archived_at: entry.archived_at,
                causal_context: None,
                evidence_aggregate: None,
            };
            let embedding = hash_embedding(&memory.content, self.store.embedding_dims());
            self.store.insert_memory(&memory, &embedding)?;
            for (target, kind) in relations {
                self.store.add_relation(&entry.id, &target, kind)?;
            }
            imported += 1;
        }
        Ok((imported, skipped))
    }

    /// Preview an import: what would be imported/skipped.
    pub fn preview_snapshot(&self, value: &serde_json::Value) -> Result<SnapshotPreview> {
        let snapshot = parse_snapshot(value)?;
        let mut existing = 0usize;
        for entry in &snapshot.memories {
            if self.store.get_memory(&entry.id)?.is_some() {
                existing += 1;
            }
        }
        Ok(SnapshotPreview {
            total: snapshot.memories.len(),
            would_import: snapshot.memories.len() - existing,
            would_skip: existing,
        })
    }

    // ── maintenance ────────────────────────────────────────────────────────

    /// Run one maintenance pass: trust recalibration, pattern mining, and lifecycle archival.
    pub fn maintain(&self) -> Result<MaintainOutcome> {
        let recalibration = self.recalibrate()?;
        let patterns = self.mine_patterns()?;
        let archived = self.archive_aged()?;
        Ok(MaintainOutcome {
            promoted: recalibration.promoted,
            demoted: recalibration.demoted,
            patterns_created: patterns.into_iter().map(|m| m.id).collect(),
            archived,
        })
    }

    fn archive_aged(&self) -> Result<Vec<String>> {
        let memories = self
            .store
            .list_memories(None, None, None, None, None, false, usize::MAX)?;
        let thresholds = LifecycleThresholds::default();
        let weights = crate::lifecycle::DecayWeights::default();
        let mut archived = Vec::new();
        for mut memory in memories {
            let state = lifecycle_state(&memory, &AgingContext::default(), &thresholds, weights);
            if state == LifecycleState::Aging
                && memory.retention != Some(RetentionMode::Pinned)
                && memory.retention != Some(RetentionMode::NeverExpire)
                && !memory.legal_hold
            {
                let health =
                    crate::lifecycle::compute_health(&memory, &AgingContext::default(), weights);
                if health < thresholds.health_archive_threshold {
                    memory.archived = true;
                    memory.archived_at = Some(Utc::now());
                    memory.version += 1;
                    self.store.update_memory(&memory)?;
                    archived.push(memory.id.clone());
                }
            }
        }
        Ok(archived)
    }

    // ── feedback & learning ────────────────────────────────────────────────

    /// Record one feedback signal for a memory.
    pub fn record_feedback(&self, input: &FeedbackInput) -> Result<()> {
        if self.store.get_memory(&input.memory_id)?.is_none() {
            return Err(RememberaError::NotFound(input.memory_id.clone()));
        }
        self.store.record_feedback(
            &input.memory_id,
            input.signal,
            input.context.as_deref(),
            input.user_id.as_deref(),
            Utc::now(),
        )
    }

    /// Feedback counts for all memories with feedback.
    pub fn feedback_counts(&self) -> Result<Vec<FeedbackCount>> {
        self.store.feedback_counts()
    }

    /// Capture a lesson learned from an agent failure or user correction.
    pub fn capture_lesson(&self, input: &LessonInput) -> Result<Memory> {
        let mut tags = vec!["lesson".to_string()];
        tags.extend(input.tags.iter().cloned());
        let memory = self.store_memory(StoreInput {
            memory_type: MemoryType::Lesson,
            content: input.content.clone(),
            scope: Some(input.scope.clone().unwrap_or_else(|| "global".to_string())),
            tenant: input.tenant.clone(),
            tags: dedupe(tags),
            importance: Some(input.importance.unwrap_or(4)),
            confidence: Some(input.confidence.unwrap_or(0.9)),
            trust: None,
            retention: None,
            sensitivity: None,
            provenance: Some(input.provenance.clone().unwrap_or(Provenance {
                source_type: SourceType::Agent,
                ..Provenance::default()
            })),
            lesson_source: Some(input.lesson_source),
            pattern_valid_until: None,
            valid_until: None,
            related: Vec::new(),
            ..Default::default()
        })?;
        if !input.related.is_empty() {
            // Best-effort: a dangling target must not lose the lesson itself.
            let _ = self.relate(&memory.id, &input.related, RelationKind::Caused);
        }
        self.get_with_relations(&memory.id)?
            .ok_or_else(|| RememberaError::NotFound(memory.id))
    }

    /// Recalibrate trust from accumulated feedback.
    pub fn recalibrate(&self) -> Result<RecalibrationOutcome> {
        let mut outcome = RecalibrationOutcome::default();
        let counts = self.store.feedback_counts()?;
        for count in counts {
            let net = count.useful - count.harmful;
            if count.useful >= self.learning.promote_threshold
                && net > 0
                && count.harmful < self.learning.demote_threshold
            {
                if self.shift_trust(&count.memory_id, 1)? {
                    outcome.promoted.push(count.memory_id);
                }
            } else if count.harmful >= self.learning.demote_threshold
                && net < 0
                && self.shift_trust(&count.memory_id, -1)?
            {
                outcome.demoted.push(count.memory_id);
            }
        }
        Ok(outcome)
    }

    fn shift_trust(&self, id: &str, delta: i8) -> Result<bool> {
        let Some(memory) = self.store.get_memory(id)? else {
            return Ok(false);
        };
        if memory.trust == TrustLevel::System {
            return Ok(false);
        }
        let now = Utc::now();
        {
            let stamps = self
                .last_recalibrated
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(last) = stamps.get(id)
                && now - *last < self.learning.cooldown
            {
                return Ok(false);
            }
        }
        if let Some(last_validated) = memory.last_validated
            && now - last_validated < self.learning.cooldown
        {
            return Ok(false);
        }
        const LEARNABLE: [TrustLevel; 3] = [
            TrustLevel::Unverified,
            TrustLevel::Trusted,
            TrustLevel::Verified,
        ];
        let Some(index) = LEARNABLE.iter().position(|t| *t == memory.trust) else {
            return Ok(false);
        };
        let next_index = (index as i8 + delta).clamp(0, (LEARNABLE.len() - 1) as i8) as usize;
        let next = LEARNABLE[next_index];
        if next == memory.trust {
            return Ok(false);
        }
        self.update(
            id,
            UpdateInput {
                trust: Some(next),
                reason: Some(format!(
                    "trust {} by retrieval feedback",
                    if delta > 0 { "promoted" } else { "demoted" }
                )),
                ..UpdateInput::default()
            },
        )?;
        self.last_recalibrated
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), now);
        Ok(true)
    }

    // ── pattern mining ─────────────────────────────────────────────────────

    /// Detect recurring patterns over the active memory set (read-only).
    pub fn detect_patterns(&self) -> Result<Vec<DetectedPattern>> {
        let memories = self
            .store
            .list_memories(None, None, None, None, None, false, usize::MAX)?;
        Ok(detect_patterns(
            &memories,
            self.learning.episode_gap_ms,
            self.learning.min_occurrences,
        ))
    }

    /// Detect and persist new patterns as `pattern` memories (idempotent).
    pub fn mine_patterns(&self) -> Result<Vec<Memory>> {
        let patterns = self.detect_patterns()?;
        if patterns.is_empty() {
            return Ok(Vec::new());
        }
        let existing = self.store.list_memories(
            Some(MemoryType::Pattern),
            None,
            None,
            None,
            None,
            true,
            usize::MAX,
        )?;
        let mut seen: HashSet<String> = HashSet::new();
        for memory in &existing {
            for tag in &memory.tags {
                if tag.starts_with("pattern-key:") {
                    seen.insert(tag.clone());
                }
            }
        }
        let valid_until = Utc::now() + chrono::Duration::days(self.learning.valid_days);
        let mut created = Vec::new();
        for pattern in patterns {
            let key_tag = format!(
                "pattern-key:{}:{}",
                pattern.kind.as_str(),
                slug(&pattern.key)
            );
            if seen.contains(&key_tag) {
                continue;
            }
            let mut tags = vec!["pattern".to_string(), key_tag.clone()];
            if pattern.kind == PatternKind::Tag {
                tags.push(pattern.key.clone());
            }
            let confidence = (0.5 + 0.1 * pattern.occurrences as f64).min(0.95);
            let memory = self.store_memory(StoreInput {
                memory_type: MemoryType::Pattern,
                content: pattern.detail,
                scope: Some("global".to_string()),
                tenant: None,
                tags: dedupe(tags),
                importance: Some(3),
                confidence: Some(confidence),
                trust: None,
                retention: Some(RetentionMode::Persistent),
                sensitivity: None,
                provenance: Some(Provenance {
                    source_type: SourceType::System,
                    ..Provenance::default()
                }),
                lesson_source: None,
                pattern_valid_until: Some(valid_until),
                valid_until: None,
                related: Vec::new(),
                ..Default::default()
            })?;
            seen.insert(key_tag);
            created.push(memory);
        }
        Ok(created)
    }

    // ── sub tier ───────────────────────────────────────────────────────────

    /// Publish a privacy-preserved cross-user insight with its tenant sources.
    pub fn publish_insight(&self, input: &InsightInput) -> Result<InsightRow> {
        let claim = input.claim.trim();
        if claim.is_empty() {
            return Err(RememberaError::InvalidInput(
                "claim must not be empty".to_string(),
            ));
        }
        let id = format!("insight_{}", ulid::Ulid::generate());
        let confidence = input.confidence.unwrap_or(0.5);
        if !(0.0..=1.0).contains(&confidence) {
            return Err(RememberaError::InvalidInput(
                "confidence must be within 0..=1".to_string(),
            ));
        }
        let sources: Vec<InsightSource> = input.sources.clone();
        self.store
            .insert_insight(&id, claim, confidence, &input.tags, &sources, Utc::now())?;
        self.store
            .list_insights()?
            .into_iter()
            .find(|row| row.id == id)
            .ok_or_else(|| RememberaError::NotFound(id))
    }

    /// List privacy-preserved cross-user insights.
    pub fn list_insights(&self) -> Result<Vec<InsightRow>> {
        self.store.list_insights()
    }

    /// Walk the `caused` relation chain backwards from a memory.
    pub fn causal_chain(&self, id: &str) -> Result<Vec<Memory>> {
        let Some(start) = self.store.get_memory(id)? else {
            return Err(RememberaError::NotFound(id.to_string()));
        };
        let mut out = vec![start.clone()];
        let mut seen: HashSet<String> = HashSet::from([start.id.clone()]);
        let mut queue: VecDeque<String> = VecDeque::from([start.id.clone()]);
        while let Some(current) = queue.pop_front() {
            let Some(memory) = self.store.get_memory(&current)? else {
                continue;
            };
            for relation in memory.relations {
                if relation.kind == RelationKind::Caused
                    && seen.insert(relation.id.clone())
                    && let Some(next) = self.store.get_memory(&relation.id)?
                {
                    out.push(next);
                    queue.push_back(relation.id);
                }
            }
        }
        Ok(out)
    }
}

fn validate_content(content: &str) -> Result<()> {
    if content.trim().is_empty() {
        return Err(RememberaError::InvalidInput(
            "content must not be empty".to_string(),
        ));
    }
    if content.len() > 1_000_000 {
        return Err(RememberaError::InvalidInput(
            "content is too large".to_string(),
        ));
    }
    Ok(())
}

fn default_trust(source: SourceType) -> TrustLevel {
    match source {
        SourceType::Conversation => TrustLevel::Unverified,
        SourceType::System => TrustLevel::System,
        _ => TrustLevel::Trusted,
    }
}

fn new_memory_id() -> String {
    format!("mem_{}", ulid::Ulid::generate())
}

fn dedupe(tags: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tag in tags {
        let trimmed = tag.trim().to_string();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            out.push(trimmed);
        }
    }
    out
}

#[allow(dead_code)]
fn content_hash(content: &str) -> String {
    let mut h = Sha256::new();
    h.update(content.as_bytes());
    hex(&h.finalize())
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn slug(value: &str) -> String {
    let s: String = value
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    s.trim_matches('-').chars().take(48).collect()
}

/// Detect recurring patterns in a memory set.
#[must_use]
pub fn detect_patterns(
    memories: &[Memory],
    episode_gap_ms: i64,
    min_occurrences: usize,
) -> Vec<DetectedPattern> {
    // Derived artifacts are not behavior: ignore promoted pattern memories and
    // federated insight memories, or mining would feed on its own output.
    let mut input: Vec<&Memory> = memories
        .iter()
        .filter(|m| m.memory_type != MemoryType::Pattern && m.memory_type != MemoryType::Insight)
        .collect();
    if input.is_empty() {
        return Vec::new();
    }
    input.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    // Episodes: runs of activity separated by a quiet gap.
    let mut episodes: Vec<Vec<&Memory>> = Vec::new();
    let mut current: Vec<&Memory> = Vec::new();
    let mut last_ms = i64::MIN;
    for memory in &input {
        let t = memory.created_at.timestamp_millis();
        if !current.is_empty() && t.saturating_sub(last_ms) > episode_gap_ms {
            episodes.push(std::mem::take(&mut current));
        }
        current.push(memory);
        last_ms = t;
    }
    if !current.is_empty() {
        episodes.push(current);
    }

    let mut out: Vec<DetectedPattern> = Vec::new();

    // --- recurring tag ---
    let mut tag_episodes: HashMap<String, (usize, HashSet<String>)> = HashMap::new();
    for episode in &episodes {
        let mut tags_here: HashSet<&str> = HashSet::new();
        for m in episode {
            for tag in &m.tags {
                if !tag.starts_with("pattern-key:") {
                    tags_here.insert(tag.as_str());
                }
            }
        }
        for tag in tags_here {
            let entry = tag_episodes
                .entry(tag.to_string())
                .or_insert_with(|| (0, HashSet::new()));
            entry.0 += 1;
            for m in episode {
                if m.tags.iter().any(|t| t == tag) {
                    entry.1.insert(m.id.clone());
                }
            }
        }
    }
    for (tag, (episodes_count, ids)) in tag_episodes {
        if episodes_count >= min_occurrences {
            out.push(DetectedPattern {
                kind: PatternKind::Tag,
                key: tag.clone(),
                detail: format!(
                    "Pattern: memories tagged \"{tag}\" recur across {episodes_count} separate episodes."
                ),
                occurrences: episodes_count,
                memory_ids: ids.into_iter().collect(),
            });
        }
    }

    // --- recurring project scope ---
    let mut scope_episodes: HashMap<String, (usize, HashSet<String>)> = HashMap::new();
    for episode in &episodes {
        let mut scopes_here: HashSet<&str> = HashSet::new();
        for m in episode {
            if m.scope != "global" {
                scopes_here.insert(m.scope.as_str());
            }
        }
        for scope in scopes_here {
            let entry = scope_episodes
                .entry(scope.to_string())
                .or_insert_with(|| (0, HashSet::new()));
            entry.0 += 1;
            for m in episode {
                if m.scope == scope {
                    entry.1.insert(m.id.clone());
                }
            }
        }
    }
    for (scope, (episodes_count, ids)) in scope_episodes {
        if episodes_count >= min_occurrences {
            out.push(DetectedPattern {
                kind: PatternKind::Project,
                key: scope.clone(),
                detail: format!(
                    "Pattern: work on \"{scope}\" returns across {episodes_count} separate episodes."
                ),
                occurrences: episodes_count,
                memory_ids: ids.into_iter().collect(),
            });
        }
    }

    // --- time-of-day bucket (UTC hour) ---
    let day_names = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let mut buckets: HashMap<String, HashSet<String>> = HashMap::new();
    for m in &input {
        let weekday = day_names[m.created_at.weekday().num_days_from_sunday() as usize];
        let key = format!("{weekday} {:02}:00 UTC", m.created_at.hour());
        buckets.entry(key).or_default().insert(m.id.clone());
    }
    for (key, ids) in buckets {
        if ids.len() >= min_occurrences {
            out.push(DetectedPattern {
                kind: PatternKind::TimeOfDay,
                key: key.clone(),
                detail: format!(
                    "Pattern: repeated activity around {key} ({} memories).",
                    ids.len()
                ),
                occurrences: ids.len(),
                memory_ids: ids.into_iter().collect(),
            });
        }
    }

    // --- ordered type sequence within an episode ---
    let mut bigrams: HashMap<String, (usize, HashSet<String>)> = HashMap::new();
    for episode in &episodes {
        let mut seen_here: HashSet<String> = HashSet::new();
        for pair in episode.windows(2) {
            let key = format!(
                "{} → {}",
                pair[0].memory_type.as_str(),
                pair[1].memory_type.as_str()
            );
            if !seen_here.insert(key.clone()) {
                continue;
            }
            let entry = bigrams.entry(key).or_insert_with(|| (0, HashSet::new()));
            entry.0 += 1;
            entry.1.insert(pair[0].id.clone());
            entry.1.insert(pair[1].id.clone());
        }
    }
    for (key, (episodes_count, ids)) in bigrams {
        if episodes_count >= min_occurrences {
            out.push(DetectedPattern {
                kind: PatternKind::Sequence,
                key: key.clone(),
                detail: format!(
                    "Pattern: a {} is typically followed by a {} in {episodes_count} episodes.",
                    key.split(" → ").next().unwrap_or(""),
                    key.split(" → ").nth(1).unwrap_or("")
                ),
                occurrences: episodes_count,
                memory_ids: ids.into_iter().collect(),
            });
        }
    }

    out.sort_by(|a, b| {
        b.occurrences
            .cmp(&a.occurrences)
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// Re-export of a pattern key slug helper for callers that persist signatures.
#[must_use]
pub fn pattern_signature_tag(kind: PatternKind, key: &str) -> String {
    format!("pattern-key:{}:{}", kind.as_str(), slug(key))
}

impl From<RelationInput> for RelationKind {
    fn from(value: RelationInput) -> Self {
        value.kind
    }
}

fn ratio(part: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        (part as f64 / total as f64 * 100.0).round() / 100.0
    }
}

fn render_history_text(id: &str, versions: &[crate::model::HistoryVersion]) -> String {
    let mut lines = vec![format!(
        "History for {id} — {} version(s), newest first:",
        versions.len()
    )];
    for version in versions {
        let label = if version.current {
            "current".to_string()
        } else {
            format!(
                "superseded {} (was current: {}; reason: {})",
                version.snapshot_at.as_deref().unwrap_or("?"),
                version.at.as_deref().unwrap_or("?"),
                version.reason.as_deref().unwrap_or("none")
            )
        };
        let first_line = version.content.lines().next().unwrap_or("");
        lines.push(String::new());
        lines.push(format!("# {label} — {first_line}"));
        if !version.diff.is_empty() {
            lines.push(version.diff.trim_end().to_string());
        }
    }
    lines.join("\n")
}

/// A single batch operation request (ported from Remembra batch API).
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(tag = "operation", rename_all = "lowercase")]
pub enum BatchOperation {
    Store { items: Vec<StoreInput> },
    Update { items: Vec<BatchUpdateItem> },
    Delete { ids: Vec<String> },
    Export { ids: Vec<String> },
    Search { items: Vec<SearchRequest> },
}

/// One item of a batch update.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
pub struct BatchUpdateItem {
    pub id: String,
    #[serde(flatten)]
    pub update: UpdateInput,
}

/// One batch result entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct BatchOutcome {
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<BatchError>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct BatchError {
    pub code: String,
    pub message: String,
}

/// Batch execution summary.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct BatchSummary {
    pub requested: usize,
    pub succeeded: usize,
    pub failed: usize,
}

/// Batch response.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct BatchResponse {
    pub operation: String,
    pub summary: BatchSummary,
    pub results: Vec<BatchOutcome>,
}

impl MemoryService {
    /// Execute a batch request item-by-item (per-item transaction policy).
    pub fn batch(&self, operation: &BatchOperation) -> Result<BatchResponse> {
        let mut results = Vec::new();
        match operation {
            BatchOperation::Store { items } => {
                for (index, item) in items.iter().enumerate() {
                    match self.store_memory(item.clone()) {
                        Ok(memory) => results.push(BatchOutcome {
                            index,
                            id: Some(memory.id.clone()),
                            ok: true,
                            result: serde_json::to_value(&memory).ok(),
                            error: None,
                        }),
                        Err(error) => results.push(BatchOutcome {
                            index,
                            id: None,
                            ok: false,
                            result: None,
                            error: Some(BatchError {
                                code: error_code(&error).to_string(),
                                message: error.to_string(),
                            }),
                        }),
                    }
                }
            }
            BatchOperation::Update { items } => {
                for (index, item) in items.iter().enumerate() {
                    match self.update(&item.id, item.update.clone()) {
                        Ok(memory) => results.push(BatchOutcome {
                            index,
                            id: Some(item.id.clone()),
                            ok: true,
                            result: serde_json::to_value(&memory).ok(),
                            error: None,
                        }),
                        Err(error) => results.push(BatchOutcome {
                            index,
                            id: Some(item.id.clone()),
                            ok: false,
                            result: None,
                            error: Some(BatchError {
                                code: error_code(&error).to_string(),
                                message: error.to_string(),
                            }),
                        }),
                    }
                }
            }
            BatchOperation::Delete { ids } => {
                for (index, id) in ids.iter().enumerate() {
                    match self.forget(id) {
                        Ok(deleted) => results.push(BatchOutcome {
                            index,
                            id: Some(id.clone()),
                            ok: deleted,
                            result: Some(serde_json::json!({ "id": id, "deleted": deleted })),
                            error: if deleted {
                                None
                            } else {
                                Some(BatchError {
                                    code: "NOT_FOUND".to_string(),
                                    message: format!("memory {id} not found"),
                                })
                            },
                        }),
                        Err(error) => results.push(BatchOutcome {
                            index,
                            id: Some(id.clone()),
                            ok: false,
                            result: None,
                            error: Some(BatchError {
                                code: error_code(&error).to_string(),
                                message: error.to_string(),
                            }),
                        }),
                    }
                }
            }
            BatchOperation::Export { ids } => {
                for (index, id) in ids.iter().enumerate() {
                    match self.get(id) {
                        Ok(Some(memory)) => results.push(BatchOutcome {
                            index,
                            id: Some(id.clone()),
                            ok: true,
                            result: serde_json::to_value(&memory).ok(),
                            error: None,
                        }),
                        Ok(None) => results.push(BatchOutcome {
                            index,
                            id: Some(id.clone()),
                            ok: false,
                            result: None,
                            error: Some(BatchError {
                                code: "NOT_FOUND".to_string(),
                                message: format!("memory {id} not found"),
                            }),
                        }),
                        Err(error) => results.push(BatchOutcome {
                            index,
                            id: Some(id.clone()),
                            ok: false,
                            result: None,
                            error: Some(BatchError {
                                code: error_code(&error).to_string(),
                                message: error.to_string(),
                            }),
                        }),
                    }
                }
            }
            BatchOperation::Search { items } => {
                for (index, item) in items.iter().enumerate() {
                    match self.search(item) {
                        Ok(hits) => results.push(BatchOutcome {
                            index,
                            id: None,
                            ok: true,
                            result: serde_json::to_value(&hits).ok(),
                            error: None,
                        }),
                        Err(error) => results.push(BatchOutcome {
                            index,
                            id: None,
                            ok: false,
                            result: None,
                            error: Some(BatchError {
                                code: error_code(&error).to_string(),
                                message: error.to_string(),
                            }),
                        }),
                    }
                }
            }
        }
        let requested = results.len();
        let succeeded = results.iter().filter(|r| r.ok).count();
        let operation_name = match operation {
            BatchOperation::Store { .. } => "store",
            BatchOperation::Update { .. } => "update",
            BatchOperation::Delete { .. } => "delete",
            BatchOperation::Export { .. } => "export",
            BatchOperation::Search { .. } => "search",
        };
        Ok(BatchResponse {
            operation: operation_name.to_string(),
            summary: BatchSummary {
                requested,
                succeeded,
                failed: requested - succeeded,
            },
            results,
        })
    }
}

fn error_code(error: &RememberaError) -> &'static str {
    match error {
        RememberaError::InvalidInput(_) => "INVALID_INPUT",
        RememberaError::NotFound(_) => "NOT_FOUND",
        RememberaError::Conflict(_) => "CONFLICT",
        RememberaError::Crypto(_) => "CRYPTO",
        RememberaError::Database(_) => "DATABASE",
        RememberaError::Io(_) => "IO_ERROR",
        RememberaError::Serialization(_) => "SERIALIZATION",
        RememberaError::PolicyDenied(_) => "POLICY_DENIED",
        RememberaError::RateLimited(_) => "RATE_LIMITED",
        RememberaError::ServiceUnavailable(_) => "SERVICE_UNAVAILABLE",
    }
}

/// Result of a `compress` operation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct CompressResult {
    pub compressed: Vec<Memory>,
    pub sources: Vec<String>,
}

/// Result of a `digest` operation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct DigestResult {
    pub extracted: usize,
    pub stored: Vec<Memory>,
    pub skipped_duplicates: usize,
    pub merged: usize,
    pub ids: Vec<String>,
}

impl MemoryService {
    /// Revive an archived memory (clears archive flags).
    pub fn revive(&self, id: &str) -> Result<Memory> {
        let Some(mut memory) = self.store.get_memory(id)? else {
            return Err(RememberaError::NotFound(id.to_string()));
        };
        memory.archived = false;
        memory.archived_at = None;
        memory.updated_at = Utc::now();
        memory.version = memory.version.saturating_add(1);
        self.store.update_memory(&memory)?;
        self.store
            .append_audit(Some(id), "revive", None, None, memory.updated_at)?;
        Ok(memory)
    }

    /// Compress fragmented memories into one combined memory (dedupe + merge).
    ///
    /// Deterministic, LLM-free: concatenates the pool's content with provenance
    /// tags and links it back to the sources.
    pub fn compress(
        &self,
        ids: &[String],
        scope: Option<&str>,
        memory_type: Option<MemoryType>,
    ) -> Result<CompressResult> {
        let mut pool: Vec<Memory> = if ids.is_empty() {
            self.store
                .list_memories(memory_type, scope, None, None, None, false, usize::MAX)?
        } else {
            let mut collected = Vec::new();
            for id in ids {
                if let Some(memory) = self.store.get_memory(id)? {
                    collected.push(memory);
                }
            }
            collected
        };
        if let Some(scope) = scope {
            pool.retain(|m| m.scope == scope || m.scope == "global");
        }
        if let Some(kind) = memory_type {
            pool.retain(|m| m.memory_type == kind);
        }
        if pool.len() < 3 {
            return Ok(CompressResult {
                compressed: Vec::new(),
                sources: Vec::new(),
            });
        }
        pool.sort_by_key(|a| a.created_at);
        let sources: Vec<String> = pool.iter().map(|m| m.id.clone()).collect();
        let combined = format!(
            "[compressed from {}] {}",
            sources.join(","),
            pool.iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join(". ")
        );
        let max_importance = pool.iter().map(|m| m.importance).max().unwrap_or(3);
        let min_confidence = pool
            .iter()
            .map(|m| m.confidence)
            .fold(f64::INFINITY, f64::min);
        let first = &pool[0];
        let memory = self.store_memory(StoreInput {
            memory_type: memory_type.unwrap_or(first.memory_type),
            content: combined,
            scope: Some(scope.unwrap_or(&first.scope).to_string()),
            tenant: first.tenant.clone(),
            tags: dedupe(pool.iter().flat_map(|m| m.tags.iter().cloned()).collect()),
            importance: Some(max_importance),
            confidence: Some(min_confidence.min(1.0)),
            trust: None,
            retention: None,
            sensitivity: None,
            provenance: Some(Provenance {
                source_type: SourceType::System,
                ..Provenance::default()
            }),
            lesson_source: None,
            pattern_valid_until: None,
            valid_until: None,
            meta: Some(crate::model::MemoryMeta {
                compressed_from: Some(sources.clone()),
                compression_at: Some(Utc::now().to_rfc3339()),
                ..crate::model::MemoryMeta::default()
            }),
            related: sources
                .iter()
                .map(|id| crate::model::RelationInput {
                    id: id.clone(),
                    kind: RelationKind::Refines,
                })
                .collect(),
            ..Default::default()
        })?;
        Ok(CompressResult {
            compressed: vec![memory],
            sources,
        })
    }

    /// Extract durable statements from a transcript and store them (idempotent).
    ///
    /// Deterministic, LLM-free extraction: sentence splitting with heuristic
    /// importance and the caller's scope. Exact duplicates are skipped.
    pub fn digest(&self, transcript: &str, scope: Option<&str>) -> Result<DigestResult> {
        let text = transcript.trim();
        if text.is_empty() {
            return Err(RememberaError::InvalidInput(
                "transcript must not be empty".to_string(),
            ));
        }
        let extracted = extract_statements(text);
        let existing: HashSet<String> = self
            .store
            .list_memories(None, None, None, None, None, true, usize::MAX)?
            .into_iter()
            .map(|m| {
                format!(
                    "{}|{}|{}",
                    m.memory_type.as_str(),
                    m.scope,
                    normalize_key(&m.content)
                )
            })
            .collect();
        let mut seen = existing;
        let mut stored = Vec::new();
        let mut skipped_duplicates = 0usize;
        for statement in extracted {
            let item_scope = scope.unwrap_or("global");
            let key = format!("fact|{item_scope}|{}", normalize_key(&statement));
            if !seen.insert(key) {
                skipped_duplicates += 1;
                continue;
            }
            let memory = self.store_memory(StoreInput {
                memory_type: MemoryType::Fact,
                content: statement,
                scope: Some(item_scope.to_string()),
                tenant: None,
                tags: vec!["digest".to_string()],
                importance: Some(3),
                confidence: Some(0.7),
                trust: None,
                retention: None,
                sensitivity: None,
                provenance: Some(Provenance {
                    source_type: SourceType::Conversation,
                    ..Provenance::default()
                }),
                lesson_source: None,
                pattern_valid_until: None,
                valid_until: None,
                related: Vec::new(),
                ..Default::default()
            })?;
            stored.push(memory);
        }
        let ids = stored.iter().map(|m| m.id.clone()).collect();
        Ok(DigestResult {
            extracted: stored.len() + skipped_duplicates,
            stored,
            skipped_duplicates,
            merged: 0,
            ids,
        })
    }
}

/// Normalize a content string for duplicate comparison.
fn normalize_key(content: &str) -> String {
    content
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', ',', ';', ':', '!', '?'])
        .to_string()
}

/// Split a transcript into durable statements (deterministic extraction).
fn extract_statements(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(['\n', '.', '!', '?']) {
        let sentence = raw.trim().trim_start_matches(['-', '*', '•', ' ']);
        if sentence.chars().count() < 12 || sentence.chars().count() > 500 {
            continue;
        }
        if sentence.starts_with("User:") || sentence.starts_with("Assistant:") {
            // Keep the content after the speaker label.
            if let Some((_, rest)) = sentence.split_once(':') {
                let rest = rest.trim();
                if rest.chars().count() >= 12 {
                    out.push(rest.to_string());
                }
            }
            continue;
        }
        out.push(sentence.to_string());
    }
    out
}

impl MemoryService {
    /// LLM-backed digest: extract memories with the configured provider and
    /// fall back to the deterministic extractor on any provider failure.
    pub async fn digest_with_provider(
        &self,
        transcript: &str,
        scope: Option<&str>,
        adapter: Option<&crate::provider::LlmAdapter>,
    ) -> Result<DigestResult> {
        let text = transcript.trim();
        if text.is_empty() {
            return Err(RememberaError::InvalidInput(
                "transcript must not be empty".to_string(),
            ));
        }
        let Some(adapter) = adapter else {
            return self.digest(transcript, scope);
        };
        let extracted = match crate::provider::extract_memories(adapter, text).await {
            Ok(items) => items,
            Err(_) => return self.digest(transcript, scope),
        };
        let existing: HashSet<String> = self
            .store
            .list_memories(None, None, None, None, None, true, usize::MAX)?
            .into_iter()
            .map(|m| {
                format!(
                    "{}|{}|{}",
                    m.memory_type.as_str(),
                    m.scope,
                    normalize_key(&m.content)
                )
            })
            .collect();
        let mut seen = existing;
        let mut stored = Vec::new();
        let mut skipped_duplicates = 0usize;
        let mut merged = 0usize;
        for item in extracted {
            let memory_type = MemoryType::parse(&item.memory_type).unwrap_or(MemoryType::Fact);
            let item_scope = scope.unwrap_or("global");
            let key = format!(
                "{}|{item_scope}|{}",
                memory_type.as_str(),
                normalize_key(&item.content)
            );
            if !seen.insert(key.clone()) {
                skipped_duplicates += 1;
                continue;
            }
            stored.push(self.store_memory(StoreInput {
                memory_type,
                content: item.content,
                scope: Some(item_scope.to_string()),
                tenant: None,
                tags: dedupe({
                    let mut tags = vec!["digest".to_string()];
                    tags.extend(item.tags);
                    tags
                }),
                importance: item.importance.map(|i| i.min(10)),
                confidence: item.confidence.map(|c| c.clamp(0.0, 1.0)),
                trust: None,
                retention: None,
                sensitivity: None,
                provenance: Some(Provenance {
                    source_type: SourceType::Conversation,
                    ..Provenance::default()
                }),
                lesson_source: None,
                pattern_valid_until: None,
                valid_until: None,
                related: Vec::new(),
                ..Default::default()
            })?);
        }
        let _ = &mut merged;
        let ids = stored.iter().map(|m| m.id.clone()).collect();
        Ok(DigestResult {
            extracted: stored.len() + skipped_duplicates,
            stored,
            skipped_duplicates,
            merged,
            ids,
        })
    }

    /// LLM-backed compress: one concise statement preserving key facts, with
    /// fallback to the deterministic concatenation on any provider failure.
    pub async fn compress_with_provider(
        &self,
        ids: &[String],
        scope: Option<&str>,
        memory_type: Option<MemoryType>,
        adapter: Option<&crate::provider::LlmAdapter>,
    ) -> Result<CompressResult> {
        let Some(adapter) = adapter else {
            return self.compress(ids, scope, memory_type);
        };
        let mut pool: Vec<Memory> = if ids.is_empty() {
            self.store
                .list_memories(memory_type, scope, None, None, None, false, usize::MAX)?
        } else {
            let mut collected = Vec::new();
            for id in ids {
                if let Some(memory) = self.store.get_memory(id)? {
                    collected.push(memory);
                }
            }
            collected
        };
        if let Some(scope) = scope {
            pool.retain(|m| m.scope == scope || m.scope == "global");
        }
        if let Some(kind) = memory_type {
            pool.retain(|m| m.memory_type == kind);
        }
        if pool.len() < 3 {
            return Ok(CompressResult {
                compressed: Vec::new(),
                sources: Vec::new(),
            });
        }
        pool.sort_by_key(|m| m.created_at);
        let sources: Vec<String> = pool.iter().map(|m| m.id.clone()).collect();
        let joined = pool
            .iter()
            .map(|m| format!("[{}] {}", m.id, m.content))
            .collect::<Vec<_>>()
            .join("\n\n");
        let request = crate::provider::ChatRequest {
            system: "Consolidate the following related memories into one concise, accurate statement. Preserve all key facts and cite the source IDs. Return ONLY the consolidated text, nothing else.".to_string(),
            user: joined.clone(),
        };
        let compressed_content = match adapter.complete(&request).await {
            Ok(text) if !text.trim().is_empty() => text.trim().to_string(),
            _ => format!(
                "[compressed from {}] {}",
                sources.join(","),
                pool.iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(". ")
            ),
        };
        let max_importance = pool.iter().map(|m| m.importance).max().unwrap_or(3);
        let min_confidence = pool
            .iter()
            .map(|m| m.confidence)
            .fold(f64::INFINITY, f64::min);
        let first = &pool[0];
        let memory = self.store_memory(StoreInput {
            memory_type: memory_type.unwrap_or(first.memory_type),
            content: compressed_content,
            scope: Some(scope.unwrap_or(&first.scope).to_string()),
            tenant: first.tenant.clone(),
            tags: dedupe(pool.iter().flat_map(|m| m.tags.iter().cloned()).collect()),
            importance: Some(max_importance),
            confidence: Some(min_confidence.min(1.0)),
            trust: None,
            retention: None,
            sensitivity: None,
            provenance: Some(Provenance {
                source_type: SourceType::System,
                provider: Some(adapter.name().to_string()),
                ..Provenance::default()
            }),
            lesson_source: None,
            pattern_valid_until: None,
            valid_until: None,
            meta: Some(crate::model::MemoryMeta {
                compressed_from: Some(sources.clone()),
                compression_at: Some(Utc::now().to_rfc3339()),
                ..crate::model::MemoryMeta::default()
            }),
            related: sources
                .iter()
                .map(|id| crate::model::RelationInput {
                    id: id.clone(),
                    kind: RelationKind::Refines,
                })
                .collect(),
            ..Default::default()
        })?;
        Ok(CompressResult {
            compressed: vec![memory],
            sources,
        })
    }
}

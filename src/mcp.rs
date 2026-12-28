//! MCP server over stdio (rmcp), exposing Remembera's tools to AI clients.
//!
//! Tools:
//! - `memory_store` — store a typed memory
//! - `memory_search` — hybrid keyword + vector retrieval
//! - `memory_get` — fetch a memory by id
//! - `memory_list` — list memories with filters
//! - `memory_update` — update fields of a memory
//! - `memory_archive` — soft-delete a memory
//! - `memory_relate` — link memories with a typed relation
//! - `memory_feedback` — record a usefulness signal
//! - `memory_lesson` — capture a lesson from a failure/correction
//! - `memory_patterns` — list detected behavioral patterns
//! - `memory_insights` — list privacy-preserved cross-user insights
//! - `memory_causal_chain` — walk the caused relation chain
//! - `memory_maintain` — run trust recalibration + pattern mining

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{
    FeedbackInput, InsightInput, LessonInput, ListQuery, RelationKind, SearchRequest, StoreInput,
    UpdateInput,
};
use crate::service::MemoryService;

/// Parameters for `memory_search`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct SearchArgs {
    /// Natural-language query.
    pub query: String,
    /// Maximum number of hits.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Optional memory type filter.
    #[serde(rename = "type", default)]
    pub memory_type: Option<String>,
    /// Optional tag filter (AND across all given tags).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional scope filter.
    #[serde(default)]
    pub scope: Option<String>,
    /// Optional tenant filter.
    #[serde(default)]
    pub tenant: Option<String>,
    /// Minimum trust level.
    #[serde(default)]
    pub trust_min: Option<String>,
}

/// Parameters for `memory_get`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct IdArgs {
    pub id: String,
}

/// Parameters for `memory_relate`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct RelateArgs {
    pub id: String,
    pub related: Vec<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// Parameters for `memory_archive`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ArchiveArgs {
    pub id: String,
}

/// Parameters for `memory_store` (Java-free mirror of [`StoreInput`]).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct StoreArgs {
    #[serde(rename = "type", default)]
    pub memory_type: Option<String>,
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
    pub trust: Option<String>,
    #[serde(default)]
    pub sensitivity: Option<String>,
    #[serde(default)]
    pub lesson_source: Option<String>,
}

/// Parameters for `memory_list`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ListArgs {
    #[serde(rename = "type", default)]
    pub memory_type: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub trust_min: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Parameters for `memory_update`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct UpdateArgs {
    pub id: String,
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
    pub trust: Option<String>,
    #[serde(default)]
    pub sensitivity: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Parameters for `memory_feedback`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct FeedbackArgs {
    pub memory_id: String,
    pub signal: String,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
}

/// Parameters for `memory_lesson`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct LessonArgs {
    pub content: String,
    pub lesson_source: String,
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
}

/// Parameters for `memory_insights`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct InsightsArgs {
    #[serde(default)]
    pub publish: Option<bool>,
    #[serde(default)]
    pub claim: Option<String>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
}

/// Parameters for `memory_context`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ContextArgs {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub max_tokens: Option<usize>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Parameters for `memory_audit`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct AuditArgs {
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Parameters for `memory_import`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ImportArgs {
    pub snapshot: serde_json::Value,
}

/// Parameters for `memory_batch`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct BatchArgs {
    pub operation: serde_json::Value,
}

/// Parameters for `memory_digest`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct DigestArgs {
    pub transcript: String,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Parameters for `memory_compress`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct CompressArgs {
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(rename = "type", default)]
    pub memory_type: Option<String>,
}

/// The Remembera MCP server.
#[derive(Clone)]
pub struct RememberaMcp {
    service: Arc<MemoryService>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

impl RememberaMcp {
    /// Build an MCP server bound to a service.
    #[must_use]
    pub fn new(service: Arc<MemoryService>) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }
}

#[tool_router]
impl RememberaMcp {
    /// Store a typed memory.
    #[tool(
        name = "memory_store",
        description = "Store a typed memory (fact, preference, decision, lesson, ...)"
    )]
    pub async fn memory_store(
        &self,
        Parameters(args): Parameters<StoreArgs>,
    ) -> Result<String, ErrorData> {
        let memory_type = match args.memory_type.as_deref() {
            Some(kind) => crate::model::MemoryType::parse(kind).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown memory type {kind}"), None)
            })?,
            None => crate::model::MemoryType::Fact,
        };
        let trust = match args.trust.as_deref() {
            Some(level) => Some(crate::model::TrustLevel::parse(level).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown trust level {level}"), None)
            })?),
            None => None,
        };
        let sensitivity = match args.sensitivity.as_deref() {
            Some(band) => Some(crate::model::Sensitivity::parse(band).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown sensitivity {band}"), None)
            })?),
            None => None,
        };
        let lesson_source = match args.lesson_source.as_deref() {
            Some(source) => Some(crate::model::LessonSource::parse(source).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown lesson source {source}"), None)
            })?),
            None => None,
        };
        let input = StoreInput {
            memory_type,
            content: args.content,
            scope: args.scope,
            tenant: args.tenant,
            tags: args.tags,
            importance: args.importance,
            confidence: args.confidence,
            trust,
            retention: None,
            sensitivity,
            provenance: None,
            lesson_source,
            pattern_valid_until: None,
            valid_until: None,
            related: Vec::new(),
            ..Default::default()
        };
        let memory = self.service.store_memory(input).map_err(map_error)?;
        Ok(format!("Stored memory {}\n{}", memory.id, memory.content))
    }

    /// Hybrid retrieval over memories.
    #[tool(
        name = "memory_search",
        description = "Search memories with hybrid keyword + vector retrieval"
    )]
    pub async fn memory_search(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<String, ErrorData> {
        let memory_type = match args.memory_type.as_deref() {
            Some(kind) => Some(crate::model::MemoryType::parse(kind).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown memory type {kind}"), None)
            })?),
            None => None,
        };
        let trust_min = match args.trust_min.as_deref() {
            Some(level) => Some(crate::model::TrustLevel::parse(level).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown trust level {level}"), None)
            })?),
            None => None,
        };
        let request = SearchRequest {
            query: args.query,
            limit: args.limit,
            memory_type,
            types: Vec::new(),
            tags: args.tags,
            scope: args.scope,
            tenant: args.tenant,
            trust_min,
            include_archived: false,
        };
        let hits = self.service.search(&request).map_err(map_error)?;
        let payload = serde_json::to_value(&hits)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(payload.to_string())
    }

    /// Fetch a memory by id.
    #[tool(name = "memory_get", description = "Fetch a memory by id")]
    pub async fn memory_get(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> Result<String, ErrorData> {
        let memory = self
            .service
            .get(&args.id)
            .map_err(map_error)?
            .ok_or_else(|| {
                ErrorData::invalid_params(format!("memory {} not found", args.id), None)
            })?;
        Ok(serde_json::to_string(&memory).unwrap_or_else(|_| "{}".to_string()))
    }

    /// List memories with filters.
    #[tool(
        name = "memory_list",
        description = "List memories with optional filters"
    )]
    pub async fn memory_list(
        &self,
        Parameters(args): Parameters<ListArgs>,
    ) -> Result<String, ErrorData> {
        let memory_type = match args.memory_type.as_deref() {
            Some(kind) => Some(crate::model::MemoryType::parse(kind).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown memory type {kind}"), None)
            })?),
            None => None,
        };
        let trust_min = match args.trust_min.as_deref() {
            Some(level) => Some(crate::model::TrustLevel::parse(level).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown trust level {level}"), None)
            })?),
            None => None,
        };
        let query = ListQuery {
            memory_type,
            scope: args.scope,
            tenant: args.tenant,
            tag: args.tag,
            trust_min,
            include_archived: args.include_archived,
            limit: args.limit,
        };
        let memories = self.service.list(&query).map_err(map_error)?;
        Ok(serde_json::to_string(&memories).unwrap_or_else(|_| "[]".to_string()))
    }

    /// Update fields of a memory.
    #[tool(
        name = "memory_update",
        description = "Update mutable fields of a memory"
    )]
    pub async fn memory_update(
        &self,
        Parameters(args): Parameters<UpdateArgs>,
    ) -> Result<String, ErrorData> {
        let trust = match args.trust.as_deref() {
            Some(level) => Some(crate::model::TrustLevel::parse(level).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown trust level {level}"), None)
            })?),
            None => None,
        };
        let sensitivity = match args.sensitivity.as_deref() {
            Some(band) => Some(crate::model::Sensitivity::parse(band).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown sensitivity {band}"), None)
            })?),
            None => None,
        };
        let memory = self
            .service
            .update(
                &args.id,
                UpdateInput {
                    content: args.content,
                    scope: args.scope,
                    tags: args.tags,
                    importance: args.importance,
                    confidence: args.confidence,
                    trust,
                    sensitivity,
                    reason: args.reason,
                    ..UpdateInput::default()
                },
            )
            .map_err(map_error)?;
        Ok(serde_json::to_string(&memory).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Archive (soft-delete) a memory.
    #[tool(
        name = "memory_archive",
        description = "Archive a memory (soft delete)"
    )]
    pub async fn memory_archive(
        &self,
        Parameters(args): Parameters<ArchiveArgs>,
    ) -> Result<String, ErrorData> {
        let memory = self
            .service
            .archive(&args.id)
            .map_err(map_error)?
            .ok_or_else(|| {
                ErrorData::invalid_params(format!("memory {} not found", args.id), None)
            })?;
        Ok(format!("Archived memory {}", memory.id))
    }

    /// Link memories with a typed relation.
    #[tool(
        name = "memory_relate",
        description = "Link memories with a typed relation (caused, supports, contradicts, ...)"
    )]
    pub async fn memory_relate(
        &self,
        Parameters(args): Parameters<RelateArgs>,
    ) -> Result<String, ErrorData> {
        let kind = match args.kind.as_deref() {
            Some(kind) => RelationKind::parse(kind).ok_or_else(|| {
                ErrorData::invalid_params(format!("unknown relation kind {kind}"), None)
            })?,
            None => RelationKind::Related,
        };
        self.service
            .relate(&args.id, &args.related, kind)
            .map_err(map_error)?;
        Ok(format!(
            "Related {} to {} memories",
            args.id,
            args.related.len()
        ))
    }

    /// Record a usefulness signal.
    #[tool(
        name = "memory_feedback",
        description = "Record a usefulness feedback signal for a memory"
    )]
    pub async fn memory_feedback(
        &self,
        Parameters(args): Parameters<FeedbackArgs>,
    ) -> Result<String, ErrorData> {
        let signal = crate::model::FeedbackSignal::parse(&args.signal).ok_or_else(|| {
            ErrorData::invalid_params(format!("unknown signal {}", args.signal), None)
        })?;
        self.service
            .record_feedback(&FeedbackInput {
                memory_id: args.memory_id.clone(),
                signal,
                context: args.context,
                user_id: args.user_id,
            })
            .map_err(map_error)?;
        Ok(format!("Feedback recorded for {}", args.memory_id))
    }

    /// Capture a lesson from an agent failure or user correction.
    #[tool(
        name = "memory_lesson",
        description = "Capture a lesson learned from an agent failure or user correction"
    )]
    pub async fn memory_lesson(
        &self,
        Parameters(args): Parameters<LessonArgs>,
    ) -> Result<String, ErrorData> {
        let lesson_source =
            crate::model::LessonSource::parse(&args.lesson_source).ok_or_else(|| {
                ErrorData::invalid_params(
                    format!("unknown lesson source {}", args.lesson_source),
                    None,
                )
            })?;
        let memory = self
            .service
            .capture_lesson(&LessonInput {
                content: args.content,
                lesson_source,
                scope: args.scope,
                tenant: args.tenant,
                tags: args.tags,
                importance: args.importance,
                confidence: args.confidence,
                related: args.related,
                provenance: None,
            })
            .map_err(map_error)?;
        Ok(format!("Captured lesson {}\n{}", memory.id, memory.content))
    }

    /// List detected behavioral patterns.
    #[tool(
        name = "memory_patterns",
        description = "List recurring behavioral patterns detected from memories"
    )]
    pub async fn memory_patterns(&self) -> Result<String, ErrorData> {
        let patterns = self.service.detect_patterns().map_err(map_error)?;
        Ok(serde_json::to_string(&patterns).unwrap_or_else(|_| "[]".to_string()))
    }

    /// List or publish privacy-preserved cross-user insights.
    #[tool(
        name = "memory_insights",
        description = "List privacy-preserved cross-user insights, or publish one with publish=true"
    )]
    pub async fn memory_insights(
        &self,
        Parameters(args): Parameters<InsightsArgs>,
    ) -> Result<String, ErrorData> {
        if args.publish.unwrap_or(false) {
            let claim = args.claim.ok_or_else(|| {
                ErrorData::invalid_params("claim is required to publish an insight", None)
            })?;
            let insight = self
                .service
                .publish_insight(&InsightInput {
                    claim,
                    sources: args
                        .sources
                        .into_iter()
                        .map(|tenant_id| crate::model::InsightSource {
                            tenant_id,
                            evidence_id: None,
                        })
                        .collect(),
                    tags: args.tags,
                    confidence: args.confidence,
                })
                .map_err(map_error)?;
            return Ok(serde_json::to_string(&insight).unwrap_or_else(|_| "{}".to_string()));
        }
        let insights = self.service.list_insights().map_err(map_error)?;
        Ok(serde_json::to_string(&insights).unwrap_or_else(|_| "[]".to_string()))
    }

    /// Walk the caused relation chain from a memory.
    #[tool(
        name = "memory_causal_chain",
        description = "Walk the caused relation chain starting from a memory"
    )]
    pub async fn memory_causal_chain(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> Result<String, ErrorData> {
        let chain = self.service.causal_chain(&args.id).map_err(map_error)?;
        Ok(serde_json::to_string(&chain).unwrap_or_else(|_| "[]".to_string()))
    }

    /// Run one maintenance pass.
    #[tool(
        name = "memory_maintain",
        description = "Run trust recalibration and pattern mining"
    )]
    pub async fn memory_maintain(&self) -> Result<String, ErrorData> {
        let outcome = self.service.maintain().map_err(map_error)?;
        Ok(serde_json::to_string(&outcome).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Assemble a token-bounded context for a query.
    #[tool(
        name = "memory_context",
        description = "Assemble a token-bounded context from ranked memories"
    )]
    pub async fn memory_context(
        &self,
        Parameters(args): Parameters<ContextArgs>,
    ) -> Result<String, ErrorData> {
        let request = crate::context::ContextRequest {
            query: args.query.unwrap_or_default(),
            scope: args.scope,
            max_tokens: args
                .max_tokens
                .unwrap_or(crate::context::DEFAULT_CONTEXT_TOKENS),
            limit: args.limit.unwrap_or(crate::context::MAX_CONTEXT_CANDIDATES),
            include_archived: false,
            include_expired: false,
            include_future: false,
            include_quarantined: false,
        };
        let selection = self.service.context(&request).map_err(map_error)?;
        Ok(serde_json::to_string(&selection).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Version history for a memory.
    #[tool(
        name = "memory_history",
        description = "Show a memory's version history with diffs"
    )]
    pub async fn memory_history(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> Result<String, ErrorData> {
        let response = self.service.history(&args.id, None).map_err(map_error)?;
        Ok(serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Revive an archived memory.
    #[tool(name = "memory_revive", description = "Revive an archived memory")]
    pub async fn memory_revive(
        &self,
        Parameters(args): Parameters<IdArgs>,
    ) -> Result<String, ErrorData> {
        let memory = self.service.revive(&args.id).map_err(map_error)?;
        Ok(format!("Revived memory {}", memory.id))
    }

    /// Read the audit log.
    #[tool(name = "memory_audit", description = "Read the append-only audit log")]
    pub async fn memory_audit(
        &self,
        Parameters(args): Parameters<AuditArgs>,
    ) -> Result<String, ErrorData> {
        let events = self
            .service
            .audit(args.limit.unwrap_or(100), None)
            .map_err(map_error)?;
        Ok(serde_json::to_string(&events).unwrap_or_else(|_| "[]".to_string()))
    }

    /// Quality report for the corpus.
    #[tool(
        name = "memory_quality",
        description = "Quality report (duplicate/conflict/stale rates, health distribution)"
    )]
    pub async fn memory_quality(&self) -> Result<String, ErrorData> {
        let report = self.service.quality().map_err(map_error)?;
        Ok(serde_json::to_string(&report).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Consolidation analysis (duplicates, contradictions, fragments).
    #[tool(
        name = "memory_consolidate",
        description = "Detect duplicates, contradictions, and fragments"
    )]
    pub async fn memory_consolidate(&self) -> Result<String, ErrorData> {
        let findings = self
            .service
            .consolidate(crate::consolidation::ConsolidationOptions::default())
            .map_err(map_error)?;
        Ok(serde_json::to_string(&findings).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Export a snapshot.
    #[tool(
        name = "memory_snapshot",
        description = "Export a JSON snapshot of every memory"
    )]
    pub async fn memory_snapshot(&self) -> Result<String, ErrorData> {
        let snapshot = self.service.export_snapshot().map_err(map_error)?;
        Ok(serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Import a snapshot.
    #[tool(name = "memory_import", description = "Import a JSON snapshot")]
    pub async fn memory_import(
        &self,
        Parameters(args): Parameters<ImportArgs>,
    ) -> Result<String, ErrorData> {
        let (imported, skipped) = self
            .service
            .import_snapshot(&args.snapshot)
            .map_err(map_error)?;
        Ok(format!("Imported {imported} memories, skipped {skipped}"))
    }

    /// Execute a batch request.
    #[tool(
        name = "memory_batch",
        description = "Execute a batch operation: store, update, delete, export, or search"
    )]
    pub async fn memory_batch(
        &self,
        Parameters(args): Parameters<BatchArgs>,
    ) -> Result<String, ErrorData> {
        let operation: crate::service::BatchOperation = serde_json::from_value(args.operation)
            .map_err(|e| {
                ErrorData::invalid_params(format!("invalid batch operation: {e}"), None)
            })?;
        let response = self.service.batch(&operation).map_err(map_error)?;
        Ok(serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Digest a transcript into memories.
    #[tool(
        name = "memory_digest",
        description = "Extract durable memories from a transcript"
    )]
    pub async fn memory_digest(
        &self,
        Parameters(args): Parameters<DigestArgs>,
    ) -> Result<String, ErrorData> {
        let result = self
            .service
            .digest(&args.transcript, args.scope.as_deref())
            .map_err(map_error)?;
        Ok(serde_json::to_string(&result).unwrap_or_else(|_| "{}".to_string()))
    }

    /// Compress fragmented memories.
    #[tool(
        name = "memory_compress",
        description = "Compress fragmented memories into one combined memory"
    )]
    pub async fn memory_compress(
        &self,
        Parameters(args): Parameters<CompressArgs>,
    ) -> Result<String, ErrorData> {
        let result = self
            .service
            .compress(
                &args.ids,
                args.scope.as_deref(),
                args.memory_type
                    .as_deref()
                    .and_then(crate::model::MemoryType::parse),
            )
            .map_err(map_error)?;
        Ok(serde_json::to_string(&result).unwrap_or_else(|_| "{}".to_string()))
    }
}

#[tool_handler]
impl ServerHandler for RememberaMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(rmcp::model::Implementation::new(
                "remembera",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Remembera memory server: store, retrieve, relate, and learn from typed long-term memories.",
            )
    }
}

fn map_error(error: crate::error::RememberaError) -> ErrorData {
    match error {
        crate::error::RememberaError::InvalidInput(message) => {
            ErrorData::invalid_params(message, None)
        }
        crate::error::RememberaError::NotFound(message) => ErrorData::invalid_params(message, None),
        other => ErrorData::internal_error(other.to_string(), None),
    }
}

/// Run the MCP server over stdio until the client disconnects.
pub async fn serve_stdio(service: Arc<MemoryService>) -> Result<(), ErrorData> {
    let server = RememberaMcp::new(service);
    let running = server
        .serve(stdio())
        .await
        .map_err(|e| ErrorData::internal_error(format!("mcp initialization failed: {e}"), None))?;
    let _ = running.waiting().await;
    Ok(())
}

/// Return the tool list result (helper for tests).
#[must_use]
pub fn tool_router() -> ToolRouter<RememberaMcp> {
    RememberaMcp::tool_router()
}

/// Content block helper used by callers that return plain text blocks.
#[must_use]
pub fn text_block(text: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text.into())])
}

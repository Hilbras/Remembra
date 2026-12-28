//! HTTP JSON API over the MemoryService.
//!
//! Routes:
//! - `GET  /health`
//! - `GET  /metrics`
//! - `POST /api/v1/memories`        store
//! - `GET  /api/v1/memories`        list
//! - `GET  /api/v1/memories/search` hybrid search
//! - `GET  /api/v1/memories/:id`    fetch
//! - `PATCH /api/v1/memories/:id`   update
//! - `DELETE /api/v1/memories/:id`  archive
//! - `POST /api/v1/memories/:id/relations`
//! - `GET  /api/v1/memories/:id/causal-chain`
//! - `POST /api/v1/feedback`
//! - `POST /api/v1/lessons`
//! - `GET  /api/v1/patterns`
//! - `POST /api/v1/insights`
//! - `GET  /api/v1/insights`
//! - `POST /api/v1/maintain`

use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::header::{HeaderName, HeaderValue};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tower_http::compression::CompressionLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::context::ContextRequest;
use crate::error::RememberaError;
use crate::health::{HealthStatusInput, classify_health_status};
use crate::model::{
    FeedbackInput, InsightInput, LessonInput, ListQuery, MemoryType, RelationKind, SearchRequest,
    StoreInput, TrustLevel, UpdateInput,
};
use crate::service::{BatchOperation, MemoryService};

/// Shared application state.
#[derive(Clone)]
pub struct AppState {
    pub service: Arc<MemoryService>,
    pub api_key: Option<String>,
    pub rate_limiter: Arc<crate::rate_limit::RateLimiter>,
    pub cors_origin: Option<String>,
    pub secure_headers: bool,
    pub llm_provider: String,
    pub llm_model: Option<String>,
}

impl AppState {
    /// Build state from a service and config.
    #[must_use]
    pub fn new(service: Arc<MemoryService>, config: &Config) -> Self {
        let rate_limiter = crate::rate_limit::RateLimiter::from_env().unwrap_or_else(|_| {
            crate::rate_limit::RateLimiter::new(std::collections::HashMap::new())
        });
        Self {
            service,
            api_key: config.api_key.clone(),
            rate_limiter: Arc::new(rate_limiter),
            cors_origin: config.cors_origin.clone(),
            secure_headers: config.secure_headers,
            llm_provider: config.llm_provider.clone(),
            llm_model: config.llm_model.clone(),
        }
    }

    /// Resolve the configured LLM adapter (None when provider is `none`).
    #[must_use]
    pub fn llm_adapter(&self) -> Option<crate::provider::LlmAdapter> {
        crate::provider::resolve_llm_adapter(&self.llm_provider, self.llm_model.as_deref())
    }
}

/// Build the HTTP router.
pub fn router(service: Arc<MemoryService>, config: &Config) -> Router {
    let state = AppState::new(service, config);
    Router::new()
        .route("/", get(ui_index))
        .route("/ui", get(ui_index))
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/api/v1/memories", post(store_memory).get(list_memories))
        .route("/api/v1/memories/search", get(search_memories))
        .route(
            "/api/v1/memories/{id}",
            get(get_memory).patch(update_memory).delete(archive_memory),
        )
        .route("/api/v1/memories/{id}/relations", post(add_relations))
        .route("/api/v1/memories/{id}/causal-chain", get(causal_chain))
        .route("/api/v1/feedback", post(record_feedback))
        .route("/api/v1/lessons", post(capture_lesson))
        .route("/api/v1/patterns", get(list_patterns))
        .route("/api/v1/insights", post(publish_insight).get(list_insights))
        .route("/api/v1/maintain", post(maintain))
        .route("/api/v1/context", post(context))
        .route("/api/v1/memories/batch", post(batch))
        .route("/api/v1/memories/compress", post(compress))
        .route("/api/v1/memories/digest", post(digest))
        .route("/api/v1/memories/{id}/history", get(history))
        .route("/api/v1/memories/{id}/revive", post(revive))
        .route("/api/v1/audit", get(audit))
        .route("/api/v1/quality", get(quality))
        .route("/api/v1/consolidate", get(consolidate))
        .route("/api/v1/snapshot", get(export_snapshot))
        .route("/api/v1/import", post(import_snapshot))
        .route("/api/v1/health/ready", get(health_ready))
        .route("/api/v1/health/live", get(health_live))
        .route("/api/v1/capabilities", get(capabilities))
        .route("/api/v1/jobs/stats", get(job_stats))
        .route("/api/v1/jobs/maintenance", post(enqueue_maintenance))
        .route("/api/v1/webhooks/deliveries", get(webhook_deliveries))
        .layer(CompressionLayer::new())
        .layer(RequestBodyLimitLayer::new(config.max_body))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            guard_middleware,
        ))
        .with_state(state)
}

/// Security headers, CORS, and rate limiting applied to every request.
async fn guard_middleware(State(state): State<AppState>, request: Request, next: Next) -> Response {
    // CORS preflight is answered before auth and rate limiting.
    if request.method() == axum::http::Method::OPTIONS {
        let mut response = StatusCode::NO_CONTENT.into_response();
        apply_cors(&state, response.headers_mut());
        return response;
    }

    let path = request.uri().path();
    let is_open = path == "/health" || path == "/health/live" || path == "/api/v1/health/live";

    // Rate limit: open probes use the IP bucket; protected routes use the API
    // key bucket when configured, otherwise the IP bucket.
    if !is_open && state.rate_limiter.is_enabled() {
        let key = rate_limit_key(&state, request.headers());
        for dimension in [
            crate::rate_limit::RateLimitDimension::Tenant,
            crate::rate_limit::RateLimitDimension::ApiKey,
            crate::rate_limit::RateLimitDimension::Route,
        ] {
            if let Err(error) = state.rate_limiter.check(dimension, &key) {
                let mut response = ApiError::from(error).into_response();
                apply_headers(&state, response.headers_mut());
                return response;
            }
        }
    }

    let mut response = next.run(request).await;
    apply_headers(&state, response.headers_mut());
    response
}

fn rate_limit_key(state: &AppState, headers: &HeaderMap) -> String {
    // Opaque, bounded key: prefer the presented API key, else a constant
    // anonymous bucket (per-connection address is not available in middleware
    // without ConnectInfo; in-process tests use one bucket).
    if let Some(value) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    {
        return opaque(value);
    }
    if let Some(value) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        return opaque(value);
    }
    let _ = state;
    "anonymous".to_string()
}

fn opaque(value: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(value.as_bytes());
    let digest = h.finalize();
    let mut hex = String::with_capacity(32);
    for byte in &digest[..16] {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn apply_headers(state: &AppState, headers: &mut HeaderMap) {
    if state.secure_headers {
        for (name, value) in [
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            (
                "strict-transport-security",
                "max-age=31536000; includeSubDomains",
            ),
            ("x-xss-protection", "0"),
            ("referrer-policy", "no-referrer"),
            ("cache-control", "no-store"),
        ] {
            if let Ok(name) = HeaderName::from_bytes(name.as_bytes())
                && let Ok(value) = HeaderValue::from_str(value)
            {
                headers.insert(name, value);
            }
        }
    }
    apply_cors(state, headers);
}

fn apply_cors(state: &AppState, headers: &mut HeaderMap) {
    let Some(origin) = &state.cors_origin else {
        return;
    };
    if let Ok(value) = HeaderValue::from_str(origin) {
        headers.insert("access-control-allow-origin", value);
        headers.insert(
            "access-control-allow-headers",
            HeaderValue::from_static("authorization, content-type, x-api-key, idempotency-key"),
        );
        headers.insert(
            "access-control-allow-methods",
            HeaderValue::from_static("GET, POST, PATCH, DELETE, OPTIONS"),
        );
        headers.insert("vary", HeaderValue::from_static("origin"));
    }
}

/// Optional bearer/`x-api-key` guard when an API key is configured.
fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let Some(expected) = &state.api_key else {
        return Ok(());
    };
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let api_key = headers.get("x-api-key").and_then(|v| v.to_str().ok());
    let presented = bearer.or(api_key);
    match presented {
        Some(value) if constant_time_eq(value.as_bytes(), expected.as_bytes()) => Ok(()),
        _ => Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "unauthorized".to_string(),
        )),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// API error shape.
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let code = match self.0 {
            StatusCode::BAD_REQUEST => "INVALID_INPUT",
            StatusCode::NOT_FOUND => "NOT_FOUND",
            StatusCode::CONFLICT => "CONFLICT",
            StatusCode::UNAUTHORIZED => "UNAUTHORIZED",
            StatusCode::FORBIDDEN => "POLICY_DENIED",
            StatusCode::TOO_MANY_REQUESTS => "RATE_LIMITED",
            StatusCode::SERVICE_UNAVAILABLE => "SERVICE_UNAVAILABLE",
            _ => "INTERNAL",
        };
        (
            self.0,
            Json(json!({ "error": { "code": code, "message": self.1 } })),
        )
            .into_response()
    }
}

impl From<RememberaError> for ApiError {
    fn from(error: RememberaError) -> Self {
        let status = match &error {
            RememberaError::InvalidInput(_) => StatusCode::BAD_REQUEST,
            RememberaError::NotFound(_) => StatusCode::NOT_FOUND,
            RememberaError::Conflict(_) => StatusCode::CONFLICT,
            RememberaError::Crypto(_) => StatusCode::INTERNAL_SERVER_ERROR,
            RememberaError::PolicyDenied(_) => StatusCode::FORBIDDEN,
            RememberaError::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
            RememberaError::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            RememberaError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
            RememberaError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
            RememberaError::Serialization(_) => StatusCode::BAD_REQUEST,
        };
        ApiError(status, error.to_string())
    }
}

async fn ui_index() -> axum::response::Html<&'static str> {
    axum::response::Html(crate::ui::INDEX_HTML)
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "service": "remembera", "version": env!("CARGO_PKG_VERSION") }))
}

async fn metrics(State(state): State<AppState>) -> Json<Value> {
    let count = state
        .service
        .list(&ListQuery {
            include_archived: true,
            limit: Some(100_000),
            ..ListQuery::default()
        })
        .map(|m| m.len())
        .unwrap_or(0);
    Json(json!({ "memories_total": count }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limit: Option<usize>,
    #[serde(rename = "type")]
    memory_type: Option<String>,
    types: Option<String>,
    tags: Option<String>,
    scope: Option<String>,
    tenant: Option<String>,
    trust_min: Option<String>,
    include_archived: Option<bool>,
}

async fn store_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(mut input): Json<StoreInput>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    // Strict tenant mode binds every write to the operator's organization.
    if state.service.tenant_mode() == crate::tenant::TenantMode::Strict {
        let tenant = state
            .service
            .operator_principal()
            .map(|p| p.organization_id.clone())
            .ok_or_else(|| {
                ApiError(
                    StatusCode::FORBIDDEN,
                    "trusted tenant context required".to_string(),
                )
            })?;
        input.tenant = Some(tenant);
    }
    let memory = state.service.store_memory(input)?;
    Ok(Json(json!({ "memory": memory })))
}

async fn list_memories(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(mut query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    if state.service.tenant_mode() == crate::tenant::TenantMode::Strict {
        query.tenant = state
            .service
            .operator_principal()
            .map(|p| p.organization_id.clone());
    }
    let memories = state.service.list(&query)?;
    Ok(Json(json!({ "memories": memories })))
}

async fn search_memories(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let mut types = Vec::new();
    if let Some(kind) = query.memory_type.as_deref() {
        types.push(parse_memory_type(kind)?);
    }
    if let Some(list) = query.types.as_deref() {
        for kind in list.split(',').filter(|s| !s.trim().is_empty()) {
            types.push(parse_memory_type(kind.trim())?);
        }
    }
    let request = SearchRequest {
        query: query.q,
        limit: query.limit,
        memory_type: None,
        types,
        tags: split_csv(query.tags.as_deref()),
        scope: query.scope,
        tenant: query.tenant,
        trust_min: query.trust_min.as_deref().map(parse_trust).transpose()?,
        include_archived: query.include_archived.unwrap_or(false),
    };
    let hits = state.service.search(&request)?;
    Ok(Json(json!({ "hits": hits, "count": hits.len() })))
}

async fn get_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let memory = state
        .service
        .get(&id)?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("memory {id} not found")))?;
    Ok(Json(json!({ "memory": memory })))
}

async fn update_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpdateInput>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let memory = state.service.update(&id, input)?;
    Ok(Json(json!({ "memory": memory })))
}

async fn archive_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let memory = state
        .service
        .archive(&id)?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("memory {id} not found")))?;
    Ok(Json(json!({ "memory": memory })))
}

#[derive(Deserialize)]
struct RelationsBody {
    related: Vec<String>,
    kind: Option<String>,
}

async fn add_relations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<RelationsBody>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let kind = match body.kind.as_deref() {
        Some(k) => RelationKind::parse(k).ok_or_else(|| {
            ApiError(
                StatusCode::BAD_REQUEST,
                format!("unknown relation kind {k}"),
            )
        })?,
        None => RelationKind::Related,
    };
    state.service.relate(&id, &body.related, kind)?;
    let memory = state
        .service
        .get(&id)?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("memory {id} not found")))?;
    Ok(Json(json!({ "memory": memory })))
}

async fn causal_chain(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let chain = state.service.causal_chain(&id)?;
    Ok(Json(json!({ "chain": chain, "count": chain.len() })))
}

async fn record_feedback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<FeedbackInput>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    state.service.record_feedback(&input)?;
    Ok(Json(json!({ "ok": true })))
}

async fn capture_lesson(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<LessonInput>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let memory = state.service.capture_lesson(&input)?;
    Ok(Json(json!({ "memory": memory })))
}

async fn list_patterns(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let patterns = state.service.detect_patterns()?;
    Ok(Json(json!({ "patterns": patterns })))
}

async fn publish_insight(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<InsightInput>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let insight = state.service.publish_insight(&input)?;
    Ok(Json(json!({ "insight": insight })))
}

async fn list_insights(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let insights = state.service.list_insights()?;
    Ok(Json(json!({ "insights": insights })))
}

async fn maintain(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let outcome = state.service.maintain()?;
    Ok(Json(json!({ "outcome": outcome })))
}

fn parse_memory_type(value: &str) -> Result<MemoryType, ApiError> {
    MemoryType::parse(value.trim()).ok_or_else(|| {
        ApiError(
            StatusCode::BAD_REQUEST,
            format!("unknown memory type {value}"),
        )
    })
}

fn parse_trust(value: &str) -> Result<TrustLevel, ApiError> {
    TrustLevel::parse(value.trim()).ok_or_else(|| {
        ApiError(
            StatusCode::BAD_REQUEST,
            format!("unknown trust level {value}"),
        )
    })
}

fn split_csv(value: Option<&str>) -> Vec<String> {
    value
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

// ── new handlers ───────────────────────────────────────────────────────────

async fn context(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let request = ContextRequest {
        query: body
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        scope: body
            .get("scope")
            .and_then(Value::as_str)
            .map(str::to_string),
        max_tokens: body
            .get("maxTokens")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(crate::context::DEFAULT_CONTEXT_TOKENS),
        limit: body
            .get("limit")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(crate::context::MAX_CONTEXT_CANDIDATES),
        include_archived: body
            .get("includeArchived")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        include_expired: body
            .get("includeExpired")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        include_future: body
            .get("includeFuture")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        include_quarantined: body
            .get("includeQuarantined")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let selection = state.service.context(&request)?;
    Ok(Json(json!({
        "memories": selection.memories,
        "context": selection.context,
        "tokenCount": selection.token_count,
        "retrievalMetadata": {
            "query": request.query,
            "scope": request.scope,
            "maxTokens": request.max_tokens,
            "candidateCount": selection.memories.len() + selection.omitted_count,
            "selectedCount": selection.memories.len(),
            "omittedCount": selection.omitted_count,
        }
    })))
}

async fn batch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(operation): Json<BatchOperation>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let response = state.service.batch(&operation)?;
    Ok(Json(serde_json::to_value(response).map_err(|e| {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

async fn compress(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let ids: Vec<String> = body
        .get("ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let scope = body.get("scope").and_then(Value::as_str);
    let memory_type = body
        .get("type")
        .and_then(Value::as_str)
        .and_then(MemoryType::parse);
    let adapter = state.llm_adapter();
    let response = state
        .service
        .compress_with_provider(&ids, scope, memory_type, adapter.as_ref())
        .await?;
    Ok(Json(
        json!({ "compressed": response.compressed, "sources": response.sources }),
    ))
}

async fn digest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let transcript = body
        .get("transcript")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let scope = body
        .get("scope")
        .and_then(Value::as_str)
        .map(str::to_string);
    let adapter = state.llm_adapter();
    let response = state
        .service
        .digest_with_provider(&transcript, scope.as_deref(), adapter.as_ref())
        .await?;
    Ok(Json(serde_json::to_value(response).map_err(|e| {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

#[derive(Deserialize)]
struct HistoryQuery {
    limit: Option<usize>,
}

async fn history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let response = state.service.history(&id, query.limit)?;
    Ok(Json(serde_json::to_value(response).map_err(|e| {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

async fn revive(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let memory = state.service.revive(&id)?;
    Ok(Json(json!({ "memory": memory })))
}

#[derive(Deserialize)]
struct AuditQuery {
    limit: Option<usize>,
    since: Option<String>,
}

async fn audit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AuditQuery>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let since = query
        .since
        .as_deref()
        .and_then(|v| v.parse::<chrono::DateTime<chrono::Utc>>().ok());
    let events = state
        .service
        .audit(query.limit.unwrap_or(100).min(1000), since)?;
    Ok(Json(json!({ "events": events })))
}

async fn quality(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let report = state.service.quality()?;
    Ok(Json(serde_json::to_value(report).map_err(|e| {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

async fn consolidate(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let findings = state
        .service
        .consolidate(crate::consolidation::ConsolidationOptions::default())?;
    Ok(Json(serde_json::to_value(findings).map_err(|e| {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

async fn export_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let snapshot = state.service.export_snapshot()?;
    Ok(Json(serde_json::to_value(snapshot).map_err(|e| {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?))
}

async fn import_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let (imported, skipped) = state.service.import_snapshot(&body)?;
    Ok(Json(json!({ "imported": imported, "skipped": skipped })))
}

async fn health_ready(State(state): State<AppState>) -> Json<Value> {
    let count = state.service.store().count_memories().unwrap_or(0);
    let status = classify_health_status(&HealthStatusInput {
        storage_ok: true,
        draining: false,
        memory_count: count,
        embedding_provider: None,
        llm_provider: None,
    });
    Json(serde_json::to_value(status).unwrap_or_else(|_| json!({ "status": "ok" })))
}

async fn health_live() -> Json<Value> {
    Json(json!({ "status": "ok", "live": true }))
}

async fn capabilities() -> Json<Value> {
    Json(json!({
        "api_version": "v1",
        "memory_types": 14,
        "features": [
            "context", "batch", "digest", "compress", "history", "audit",
            "quality", "consolidate", "snapshot", "import", "lessons",
            "patterns", "insights", "causal_chain", "feedback", "maintain"
        ]
    }))
}

// ── job ledger routes (read-only diagnostics) ──────────────────────────────

async fn job_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let path = state.service.job_ledger_path();
    let stats = match crate::jobs::SqliteJobStore::open(&path) {
        Ok(store) => store.stats().map_err(ApiError::from)?,
        Err(error) => {
            return Err(ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("job ledger unavailable: {error}"),
            ));
        }
    };
    Ok(Json(json!({ "stats": stats })))
}

async fn enqueue_maintenance(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let path = state.service.job_ledger_path();
    let store = crate::jobs::SqliteJobStore::open(&path).map_err(ApiError::from)?;
    let id = store
        .enqueue(crate::jobs::EnqueueInput {
            job_type: "maintenance".to_string(),
            payload: json!({}),
            tenant_id: None,
            max_attempts: None,
            run_after_ms: None,
            job_id: None,
        })
        .map_err(ApiError::from)?;
    Ok(Json(json!({ "job_id": id })))
}

// ── webhook deliveries diagnostics ─────────────────────────────────────────

async fn webhook_deliveries(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    authorize(&state, &headers)?;
    let deliveries = state.service.webhook_deliveries();
    Ok(Json(json!({ "deliveries": deliveries })))
}

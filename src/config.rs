//! Runtime configuration, read from environment variables with safe defaults.

use std::env;
use std::path::PathBuf;

use crate::tenant::valid_identifier;
use crate::tenant::{TenantMode, TenantPrincipal};

/// Default database file name.
pub const DEFAULT_DB: &str = "remembera.db";
/// Default HTTP listen address (loopback only).
pub const DEFAULT_ADDR: &str = "127.0.0.1:8787";
/// Default maximum request body (10 MiB — transcripts can be large).
pub const DEFAULT_MAX_BODY: usize = 10 * 1024 * 1024;
/// Default request timeout in milliseconds.
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 30_000;

/// Configuration for a Remembera process.
#[derive(Debug, Clone)]
pub struct Config {
    /// Path to the SQLite database file.
    pub db_path: PathBuf,
    /// HTTP listen address for `remembera serve`.
    pub http_addr: String,
    /// Optional API key required on HTTP requests (`Authorization: Bearer` or `x-api-key`).
    pub api_key: Option<String>,
    /// Master keys JSON (`{"k1":"<base64 32 bytes>"}`) for envelope encryption.
    pub master_keys: Option<String>,
    /// Key id used for new ciphertexts.
    pub active_key_id: Option<String>,
    /// Whether to encrypt memory content at rest.
    pub encrypt_at_rest: bool,
    /// Default tenant applied to memories that do not carry one.
    pub default_tenant: Option<String>,
    /// Embedding dimensionality for the built-in hash embedder.
    pub embedding_dims: usize,
    /// Tenant enforcement mode (`legacy` or `strict`).
    pub tenant_mode: TenantMode,
    /// Operator tenant principal bound from the environment in strict mode.
    pub operator_principal: Option<TenantPrincipal>,
    /// Optional CORS allow-origin (`REMEMBRA_CORS_ORIGIN`).
    pub cors_origin: Option<String>,
    /// Send baseline security headers (`REMEMBRA_SECURE_HEADERS`, default on).
    pub secure_headers: bool,
    /// Maximum request body size in bytes.
    pub max_body: usize,
    /// Per-request timeout in milliseconds.
    pub request_timeout_ms: u64,
    /// Optional HMAC key for signed snapshots (32 bytes from 64 hex chars).
    pub snapshot_key: Option<Vec<u8>>,
    /// Embedding provider: `none` (default) | `openai` | `ollama`.
    pub embedding_provider: String,
    /// Embedding model name.
    pub embedding_model: Option<String>,
    /// Optional OpenAI-compatible endpoint override.
    pub openai_base_url: Option<String>,
    /// LLM provider: `none` (default) | `openai` | `anthropic` | `ollama`.
    pub llm_provider: String,
    /// LLM model name.
    pub llm_model: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            db_path: PathBuf::from(DEFAULT_DB),
            http_addr: DEFAULT_ADDR.to_string(),
            api_key: None,
            master_keys: None,
            active_key_id: None,
            encrypt_at_rest: false,
            default_tenant: None,
            embedding_dims: 128,
            tenant_mode: TenantMode::Legacy,
            operator_principal: None,
            cors_origin: None,
            secure_headers: true,
            max_body: DEFAULT_MAX_BODY,
            request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
            snapshot_key: None,
            embedding_provider: "none".to_string(),
            embedding_model: None,
            openai_base_url: None,
            llm_provider: "none".to_string(),
            llm_model: None,
        }
    }
}

impl Config {
    /// Build configuration from environment variables.
    #[must_use]
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(db) = env::var("REMEMBRA_DB")
            && !db.trim().is_empty()
        {
            cfg.db_path = PathBuf::from(db);
        }
        if let Ok(addr) = env::var("REMEMBRA_ADDR")
            && !addr.trim().is_empty()
        {
            cfg.http_addr = addr;
        }
        cfg.api_key = env::var("REMEMBRA_API_KEY")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg.master_keys = env::var("REMEMBRA_MASTER_KEYS")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg.active_key_id = env::var("REMEMBRA_ACTIVE_KEY_ID")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg.encrypt_at_rest = env_bool("REMEMBRA_ENCRYPT_AT_REST").unwrap_or(false);
        cfg.default_tenant = env::var("REMEMBRA_TENANT")
            .ok()
            .filter(|v| !v.trim().is_empty());
        if let Ok(dims) = env::var("REMEMBRA_EMBEDDING_DIMS")
            && let Ok(n) = dims.parse::<usize>()
            && n >= 8
        {
            cfg.embedding_dims = n;
        }
        cfg.tenant_mode = env::var("REMEMBRA_TENANT_MODE")
            .ok()
            .and_then(|v| TenantMode::parse(&v))
            .unwrap_or(TenantMode::Legacy);
        cfg.operator_principal = operator_principal_from_env();
        cfg.cors_origin = env::var("REMEMBRA_CORS_ORIGIN")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg.secure_headers = env_bool("REMEMBRA_SECURE_HEADERS").unwrap_or(true);
        if let Ok(raw) = env::var("REMEMBRA_MAX_BODY")
            && let Ok(n) = raw.parse::<usize>()
            && n > 0
        {
            cfg.max_body = n;
        }
        if let Ok(raw) = env::var("REMEMBRA_REQUEST_TIMEOUT_MS")
            && let Ok(n) = raw.parse::<u64>()
            && n > 0
        {
            cfg.request_timeout_ms = n;
        }
        cfg.snapshot_key = snapshot_key_from_env();
        cfg.embedding_provider = env::var("REMEMBRA_EMBEDDINGS")
            .ok()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "none".to_string());
        cfg.embedding_model = env::var("REMEMBRA_EMBEDDING_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg.openai_base_url = env::var("REMEMBRA_OPENAI_BASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg.llm_provider = env::var("REMEMBRA_LLM")
            .ok()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "none".to_string());
        cfg.llm_model = env::var("REMEMBRA_LLM_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty());
        cfg
    }

    /// Validate configuration and return a startup error when unusable.
    pub fn validate(&self) -> Result<(), String> {
        if self.tenant_mode == TenantMode::Strict {
            let Some(principal) = &self.operator_principal else {
                return Err(
                    "REMEMBRA_TENANT_MODE=strict requires REMEMBRA_TENANT_ID and REMEMBRA_TENANT_MEMBERSHIP_VERSION"
                        .to_string(),
                );
            };
            if !valid_identifier(&principal.organization_id) {
                return Err("REMEMBRA_TENANT_ID is not a valid identifier".to_string());
            }
        }
        Ok(())
    }
}

/// Bind the local operator process to one trusted tenant from the environment.
/// HTTP headers and request bodies can never create or select this context.
#[must_use]
pub fn operator_principal_from_env() -> Option<TenantPrincipal> {
    let organization_id = env::var("REMEMBRA_TENANT_ID").ok()?.trim().to_string();
    let membership_version = env::var("REMEMBRA_TENANT_MEMBERSHIP_VERSION")
        .ok()?
        .trim()
        .to_string();
    if organization_id.is_empty() {
        return None;
    }
    if membership_version.is_empty() {
        return None;
    }
    let project_id = env::var("REMEMBRA_TENANT_PROJECT_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let user_id = env::var("REMEMBRA_TENANT_USER_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let agent_id = env::var("REMEMBRA_TENANT_AGENT_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let mut scopes = vec!["global".to_string()];
    if let Some(project) = &project_id {
        scopes.push(format!("project/{project}"));
    }
    Some(TenantPrincipal {
        organization_id,
        user_id,
        project_id,
        agent_id,
        membership_version,
        scopes,
        capabilities: vec![
            crate::tenant::TenantCapability::TenantRead,
            crate::tenant::TenantCapability::TenantWrite,
            crate::tenant::TenantCapability::TenantExport,
            crate::tenant::TenantCapability::TenantAdmin,
        ],
    })
}

/// Read `REMEMBRA_SNAPSHOT_KEY` (64 hex chars = 32-byte HMAC key).
#[must_use]
pub fn snapshot_key_from_env() -> Option<Vec<u8>> {
    let raw = env::var("REMEMBRA_SNAPSHOT_KEY").ok()?;
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let bytes: Vec<u8> = trimmed
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (hex_value(pair[0]) << 4) | hex_value(pair[1]))
        .collect();
    Some(bytes)
}

fn hex_value(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => 0,
    }
}

fn env_bool(name: &str) -> Option<bool> {
    match env::var(name).ok()?.trim().to_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

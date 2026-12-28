//! Health and startup validation (ported from Remembra health-status.ts /
//! startup-validation.ts).

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};
use crate::store::Store;

/// Provider health axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderAxis {
    Healthy,
    Degraded,
    Unavailable,
    Disabled,
}

impl ProviderAxis {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::Unavailable => "unavailable",
            Self::Disabled => "disabled",
        }
    }
}

/// Health check inputs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthStatusInput {
    pub storage_ok: bool,
    pub draining: bool,
    pub memory_count: usize,
    #[serde(default)]
    pub embedding_provider: Option<String>,
    #[serde(default)]
    pub llm_provider: Option<String>,
}

/// Classified health status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassifiedHealthStatus {
    pub status: String,
    pub ready: bool,
    pub live: bool,
    pub storage: String,
    pub draining: bool,
    pub memory_count: usize,
    pub embedding_provider: Option<String>,
    pub llm_provider: Option<String>,
}

/// Classify a health status for `/health`, `/health/ready`, `/health/live`.
#[must_use]
pub fn classify_health_status(input: &HealthStatusInput) -> ClassifiedHealthStatus {
    let (status, ready) = if !input.storage_ok {
        ("degraded", false)
    } else if input.draining {
        ("draining", false)
    } else {
        ("ok", true)
    };
    ClassifiedHealthStatus {
        status: status.to_string(),
        ready,
        live: true,
        storage: if input.storage_ok { "ok" } else { "error" }.to_string(),
        draining: input.draining,
        memory_count: input.memory_count,
        embedding_provider: input.embedding_provider.clone(),
        llm_provider: input.llm_provider.clone(),
    }
}

/// One startup configuration check.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartupCheck {
    pub name: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Validate the storage root is usable.
pub fn validate_storage_root(path: &std::path::Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

/// Run startup validation checks against an open store.
pub fn validate_startup(store: &Store) -> Result<Vec<StartupCheck>> {
    let mut checks = Vec::new();
    let count = store.count_memories()?;
    checks.push(StartupCheck {
        name: "storage".to_string(),
        ok: true,
        detail: Some(format!("{count} memories")),
    });
    if store.encrypts_content() {
        checks.push(StartupCheck {
            name: "encryption".to_string(),
            ok: true,
            detail: Some("content encrypted at rest".to_string()),
        });
    }
    let failures: Vec<&StartupCheck> = checks.iter().filter(|c| !c.ok).collect();
    if !failures.is_empty() {
        return Err(RememberaError::ServiceUnavailable(format!(
            "startup validation failed: {}",
            failures
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(checks)
}

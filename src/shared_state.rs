//! Shared-state configuration (ported from Remembra shared-state.ts).
//!
//! A deployment configured with `REMEMBRA_REDIS_URL` must never silently fall
//! back to per-instance quotas. This module models the mode honestly:
//! `absent` (not configured), `connected`, or `unreachable` (configured but the
//! last operation failed — limiting fails closed).

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};

/// Shared-state mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharedStateMode {
    Absent,
    Connected,
    Unreachable,
}

/// Health-facing shared-state report (no URL, host, port, or credentials).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedStateReport {
    pub mode: SharedStateMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Parse and validate `REMEMBRA_REDIS_URL`.
///
/// Returns `Ok(None)` when unset; a malformed URL is an error so a typo is a
/// startup failure rather than a surprising connection attempt.
pub fn resolve_redis_url(raw: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let valid = trimmed.starts_with("redis://") || trimmed.starts_with("rediss://");
    if !valid {
        return Err(RememberaError::InvalidInput(
            "REMEMBRA_REDIS_URL must start with redis:// or rediss://".to_string(),
        ));
    }
    // Reject embedded whitespace/control characters.
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(RememberaError::InvalidInput(
            "REMEMBRA_REDIS_URL contains invalid characters".to_string(),
        ));
    }
    Ok(Some(trimmed.to_string()))
}

/// Read the shared-state configuration from the environment.
pub fn resolve_shared_state_config() -> Result<Option<String>> {
    resolve_redis_url(std::env::var("REMEMBRA_REDIS_URL").ok().as_deref())
}

/// Current shared-state mode and report.
#[derive(Debug, Clone)]
pub struct SharedState {
    configured: bool,
    mode: SharedStateMode,
    last_error: Option<String>,
}

impl SharedState {
    /// Explicitly absent shared state (single-process default).
    #[must_use]
    pub fn absent() -> Self {
        Self {
            configured: false,
            mode: SharedStateMode::Absent,
            last_error: None,
        }
    }

    /// Build from the environment; validates a configured URL.
    pub fn from_env() -> Result<Self> {
        match resolve_shared_state_config()? {
            None => Ok(Self::absent()),
            Some(_) => Ok(Self {
                configured: true,
                mode: SharedStateMode::Connected,
                last_error: None,
            }),
        }
    }

    /// Whether a shared-state backend is configured.
    #[must_use]
    pub fn is_configured(&self) -> bool {
        self.configured
    }

    /// Record a connection failure (fails closed).
    pub fn mark_unreachable(&mut self, error_label: &str) {
        self.mode = SharedStateMode::Unreachable;
        self.last_error = Some(error_label.to_string());
    }

    /// Record a successful operation (recovers without restart).
    pub fn mark_connected(&mut self) {
        self.mode = SharedStateMode::Connected;
        self.last_error = None;
    }

    /// Whether protected requests must be refused because shared state is down.
    #[must_use]
    pub fn fails_closed(&self) -> bool {
        self.mode == SharedStateMode::Unreachable
    }

    /// Health report (no credentials).
    #[must_use]
    pub fn report(&self) -> SharedStateReport {
        SharedStateReport {
            mode: self.mode,
            error: self.last_error.clone(),
        }
    }
}

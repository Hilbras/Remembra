//! Tenant identity, capabilities, and authorization (ported from Remembra V5
//! tenant.ts / authorization.ts).
//!
//! Identity is host-resolved: a tenant context is minted only by a trusted host
//! integration and can never be selected by a public request. Memory ownership
//! is checked per operation against explicit capabilities.

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};

/// Tenant enforcement mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TenantMode {
    #[default]
    Legacy,
    Strict,
}

impl TenantMode {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "legacy" => Self::Legacy,
            "strict" => Self::Strict,
            _ => return None,
        })
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Strict => "strict",
        }
    }
}

/// Capability labels resolved by the host (not bearer tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TenantCapability {
    TenantRead,
    TenantWrite,
    TenantExport,
    TenantAdmin,
}

impl TenantCapability {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TenantRead => "tenant:read",
            Self::TenantWrite => "tenant:write",
            Self::TenantExport => "tenant:export",
            Self::TenantAdmin => "tenant:admin",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "tenant:read" => Self::TenantRead,
            "tenant:write" => Self::TenantWrite,
            "tenant:export" => Self::TenantExport,
            "tenant:admin" => Self::TenantAdmin,
            _ => return None,
        })
    }
}

/// Operations that require authorization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthorizationOperation {
    Read,
    Write,
    Delete,
    Export,
    Admin,
}

impl AuthorizationOperation {
    #[must_use]
    pub const fn required_capability(self) -> TenantCapability {
        match self {
            Self::Read => TenantCapability::TenantRead,
            Self::Write | Self::Delete => TenantCapability::TenantWrite,
            Self::Export => TenantCapability::TenantExport,
            Self::Admin => TenantCapability::TenantAdmin,
        }
    }
}

/// Reasons an operation may be denied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorizationDenialReason {
    MissingCapability,
    MissingScope,
    ForeignTenant,
    InvalidIdentity,
}

impl AuthorizationDenialReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingCapability => "missing_capability",
            Self::MissingScope => "missing_scope",
            Self::ForeignTenant => "foreign_tenant",
            Self::InvalidIdentity => "invalid_identity",
        }
    }
}

/// Result of an authorization evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationDecision {
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AuthorizationDenialReason>,
}

impl AuthorizationDecision {
    #[must_use]
    pub const fn allow() -> Self {
        Self {
            allowed: true,
            reason: None,
        }
    }

    #[must_use]
    pub const fn deny(reason: AuthorizationDenialReason) -> Self {
        Self {
            allowed: false,
            reason: Some(reason),
        }
    }
}

/// The host-resolved tenant principal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantPrincipal {
    pub organization_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub membership_version: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<TenantCapability>,
}

impl TenantPrincipal {
    /// Parse and validate a principal.
    pub fn parse(value: serde_json::Value) -> Result<Self> {
        let principal: TenantPrincipal = serde_json::from_value(value)
            .map_err(|e| RememberaError::InvalidInput(format!("invalid tenant principal: {e}")))?;
        if !valid_identifier(&principal.organization_id) {
            return Err(RememberaError::InvalidInput(
                "invalid tenant principal: organizationId must be a valid opaque identifier"
                    .to_string(),
            ));
        }
        let has_dimension = principal.user_id.is_some()
            || principal.project_id.is_some()
            || principal.agent_id.is_some();
        if has_dimension && principal.scopes.is_empty() {
            return Err(RememberaError::InvalidInput(
                "invalid tenant principal: scoped principals require explicit scopes".to_string(),
            ));
        }
        let has_read = principal.capabilities.iter().any(|c| {
            matches!(
                c,
                TenantCapability::TenantRead | TenantCapability::TenantAdmin
            )
        });
        if !has_dimension && !has_read {
            return Err(RememberaError::InvalidInput(
                "invalid tenant principal: organization-wide principals require an explicit read capability"
                    .to_string(),
            ));
        }
        if principal
            .capabilities
            .contains(&TenantCapability::TenantAdmin)
            && !principal
                .capabilities
                .contains(&TenantCapability::TenantRead)
        {
            return Err(RememberaError::InvalidInput(
                "invalid tenant principal: admin capability requires read capability".to_string(),
            ));
        }
        for scope in &principal.scopes {
            if !valid_scope(scope) {
                return Err(RememberaError::InvalidInput(format!(
                    "invalid tenant principal: scope \"{scope}\" is not canonical"
                )));
            }
        }
        Ok(principal)
    }

    /// Whether this principal holds a capability.
    #[must_use]
    pub fn has_capability(&self, capability: TenantCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}

/// Tenant filter applied to reads/writes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantFilter {
    pub organization_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub organization_wide: bool,
}

impl TenantFilter {
    /// Build the filter for a principal.
    #[must_use]
    pub fn from_principal(principal: &TenantPrincipal) -> Self {
        let projected = principal.project_id.is_some()
            || principal.user_id.is_some()
            || principal.agent_id.is_some();
        Self {
            organization_id: principal.organization_id.clone(),
            project_id: principal.project_id.clone(),
            user_id: principal.user_id.clone(),
            agent_id: principal.agent_id.clone(),
            organization_wide: !projected
                || principal
                    .capabilities
                    .contains(&TenantCapability::TenantAdmin),
        }
    }

    /// Whether a memory's tenant fields match this filter.
    #[must_use]
    pub fn matches(&self, memory: &crate::model::Memory) -> bool {
        let Some(tenant) = memory.tenant.as_deref() else {
            return self.organization_wide;
        };
        if tenant != self.organization_id {
            return false;
        }
        if self.organization_wide {
            return true;
        }
        // Scoped filters compare the tenant suffix when the caller scopes it.
        [
            self.project_id.as_deref(),
            self.user_id.as_deref(),
            self.agent_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .all(|part| tenant.contains(part))
    }
}

/// Evaluate a request against a principal.
#[must_use]
pub fn evaluate_authorization(
    principal: &TenantPrincipal,
    operation: AuthorizationOperation,
) -> AuthorizationDecision {
    let required = operation.required_capability();
    if principal.has_capability(required)
        || (required != TenantCapability::TenantAdmin
            && principal.has_capability(TenantCapability::TenantAdmin))
    {
        AuthorizationDecision::allow()
    } else {
        AuthorizationDecision::deny(AuthorizationDenialReason::MissingCapability)
    }
}

/// Assert a request is authorized, mapped to `POLICY_DENIED`.
pub fn assert_authorized(
    principal: &TenantPrincipal,
    operation: AuthorizationOperation,
) -> Result<()> {
    let decision = evaluate_authorization(principal, operation);
    if decision.allowed {
        Ok(())
    } else {
        Err(RememberaError::PolicyDenied(format!(
            "operation {:?} denied: {}",
            operation,
            decision
                .reason
                .map(AuthorizationDenialReason::as_str)
                .unwrap_or("denied")
        )))
    }
}

/// Read `REMEMBRA_TENANT_MODE`.
#[must_use]
pub fn tenant_mode_from_env() -> TenantMode {
    std::env::var("REMEMBRA_TENANT_MODE")
        .ok()
        .and_then(|v| TenantMode::parse(&v))
        .unwrap_or_default()
}

/// A valid opaque tenant identifier: 1–128 chars `[A-Za-z0-9._:-]`.
#[must_use]
pub fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// A canonical scope: `global` or `project|agent|task|council/<id>`.
#[must_use]
pub fn valid_scope(value: &str) -> bool {
    if value == "global" {
        return true;
    }
    let Some((prefix, rest)) = value.split_once('/') else {
        return false;
    };
    matches!(prefix, "project" | "agent" | "task" | "council") && valid_identifier(rest)
}

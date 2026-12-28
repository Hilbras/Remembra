//! In-process rate limiting and quotas (ported from Remembra rate-limiter.ts / quota.ts).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};

/// Rate-limit dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitDimension {
    Tenant,
    User,
    Agent,
    Project,
    Route,
    ApiKey,
}

impl RateLimitDimension {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tenant => "tenant",
            Self::User => "user",
            Self::Agent => "agent",
            Self::Project => "project",
            Self::Route => "route",
            Self::ApiKey => "api_key",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "tenant" => Self::Tenant,
            "user" => Self::User,
            "agent" => Self::Agent,
            "project" => Self::Project,
            "route" => Self::Route,
            "api_key" => Self::ApiKey,
            _ => return None,
        })
    }
}

/// A quota policy for one dimension.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct QuotaPolicy {
    pub limit: u32,
    /// Window length in milliseconds.
    pub window_ms: u64,
}

impl QuotaPolicy {
    pub fn validate(&self) -> Result<()> {
        if self.limit == 0 {
            return Err(RememberaError::InvalidInput(
                "quota limit must be greater than zero".to_string(),
            ));
        }
        if self.window_ms == 0 {
            return Err(RememberaError::InvalidInput(
                "quota window must be greater than zero".to_string(),
            ));
        }
        Ok(())
    }
}

/// Parse `REMEMBRA_QUOTAS` (`dimension=limit/windowSeconds;...`).
pub fn parse_quota_policies(raw: Option<&str>) -> Result<HashMap<RateLimitDimension, QuotaPolicy>> {
    let mut out = HashMap::new();
    let Some(raw) = raw else {
        return Ok(out);
    };
    for pair in raw.split(';') {
        let trimmed = pair.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((dimension, spec)) = trimmed.split_once('=') else {
            return Err(RememberaError::InvalidInput(
                "quota entry must be dimension=limit/windowSeconds".to_string(),
            ));
        };
        let dimension = RateLimitDimension::parse(dimension.trim()).ok_or_else(|| {
            RememberaError::InvalidInput(format!("unknown quota dimension \"{dimension}\""))
        })?;
        let Some((limit, window)) = spec.split_once('/') else {
            return Err(RememberaError::InvalidInput(
                "quota entry must be dimension=limit/windowSeconds".to_string(),
            ));
        };
        let limit: u32 = limit.trim().parse().map_err(|_| {
            RememberaError::InvalidInput("quota limit must be an integer".to_string())
        })?;
        let window_secs: u64 = window.trim().parse().map_err(|_| {
            RememberaError::InvalidInput("quota window must be an integer".to_string())
        })?;
        let policy = QuotaPolicy {
            limit,
            window_ms: window_secs.saturating_mul(1000),
        };
        policy.validate()?;
        out.insert(dimension, policy);
    }
    Ok(out)
}

struct Bucket {
    count: u32,
    window_start: Instant,
}

/// Fixed-window in-process limiter.
pub struct RateLimiter {
    policies: HashMap<RateLimitDimension, QuotaPolicy>,
    buckets: Mutex<HashMap<(RateLimitDimension, String), Bucket>>,
}

impl RateLimiter {
    /// Build a limiter from policies.
    #[must_use]
    pub fn new(policies: HashMap<RateLimitDimension, QuotaPolicy>) -> Self {
        Self {
            policies,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Build a limiter from `REMEMBRA_QUOTAS` and `REMEMBRA_RATE_LIMIT`.
    pub fn from_env() -> Result<Self> {
        let mut policies = parse_quota_policies(std::env::var("REMEMBRA_QUOTAS").ok().as_deref())?;
        if let Ok(raw) = std::env::var("REMEMBRA_RATE_LIMIT")
            && !raw.trim().is_empty()
            && !policies.contains_key(&RateLimitDimension::Tenant)
        {
            policies = parse_quota_policies(Some(&format!("tenant={raw}")))?;
        }
        Ok(Self::new(policies))
    }

    /// Whether any policy is configured.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        !self.policies.is_empty()
    }

    /// Check and charge one request for a dimension key.
    ///
    /// Returns `Err(RateLimited)` when the window budget is exhausted.
    pub fn check(&self, dimension: RateLimitDimension, key: &str) -> Result<()> {
        let Some(policy) = self.policies.get(&dimension).copied() else {
            return Ok(());
        };
        let now = Instant::now();
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let entry = buckets
            .entry((dimension, key.to_string()))
            .or_insert(Bucket {
                count: 0,
                window_start: now,
            });
        if now.duration_since(entry.window_start) >= Duration::from_millis(policy.window_ms) {
            entry.count = 0;
            entry.window_start = now;
        }
        if entry.count >= policy.limit {
            return Err(RememberaError::RateLimited(format!(
                "{} quota of {} per {}s exceeded",
                dimension.as_str(),
                policy.limit,
                policy.window_ms / 1000
            )));
        }
        entry.count += 1;
        Ok(())
    }

    /// Clear all buckets (tests).
    pub fn reset(&self) {
        self.buckets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

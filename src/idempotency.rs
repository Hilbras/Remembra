//! Batch idempotency ledger (ported from Remembra batch-idempotency-store.ts).
//!
//! A claim binds `(scope, key)` to a request fingerprint so a retried batch
//! replays the stored response instead of executing twice. Completed claims are
//! durable; a `released` tombstone keeps the key bound to its operation until
//! pruned. The raw key is never stored — only its digest.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::error::{RememberaError, Result};

/// Maximum serialized response accepted for one claim.
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// Maximum claims retained per scope (bounds memory in the in-memory store).
pub const MAX_ENTRIES_PER_SCOPE: usize = 10_000;

/// Input identifying one idempotent claim.
#[derive(Debug, Clone)]
pub struct ClaimInput {
    /// 64-hex digest of a host-derived credential scope.
    pub scope: String,
    /// Client key; the raw value is never stored.
    pub key: String,
    /// 64-hex digest of the canonical request.
    pub fingerprint: String,
    /// Batch operation this claim belongs to.
    pub operation: Option<String>,
}

/// Result of claiming a key.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum Claim {
    /// First use: the caller executes the operation and then completes.
    Fresh,
    /// Replay: return the stored response without executing.
    Replay { response: serde_json::Value },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClaimState {
    InProgress,
    Completed,
    Released,
}

#[derive(Debug, Clone)]
struct ClaimRow {
    fingerprint: String,
    state: ClaimState,
    response: Option<serde_json::Value>,
    operation: String,
}

fn digest(value: &str) -> String {
    let mut h = sha2::Sha256::new();
    h.update(value.as_bytes());
    let out = h.finalize();
    let mut hex = String::with_capacity(64);
    for byte in out {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Canonical JSON: sorted keys, no extra whitespace (stable fingerprinting).
#[must_use]
pub fn canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_default(),
                        canonical_json(&map[*k])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Stable hash of the canonical request.
#[must_use]
pub fn batch_idempotency_fingerprint(value: &serde_json::Value) -> String {
    digest(&canonical_json(value))
}

/// Convert a trusted host scope into an opaque digest.
#[must_use]
pub fn batch_idempotency_scope(value: &str) -> String {
    digest(value)
}

fn validate_input(input: &ClaimInput) -> Result<()> {
    if input.scope.len() != 64 || !input.scope.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RememberaError::InvalidInput(
            "idempotency scope must be a 64-character digest".to_string(),
        ));
    }
    if input.key.is_empty() || input.key.len() > 128 {
        return Err(RememberaError::InvalidInput(
            "idempotency key is invalid".to_string(),
        ));
    }
    if input.fingerprint.len() != 64 || !input.fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RememberaError::InvalidInput(
            "idempotency fingerprint must be a 64-character digest".to_string(),
        ));
    }
    if let Some(operation) = &input.operation {
        let valid = !operation.is_empty()
            && operation.len() <= 16
            && operation.starts_with(|c: char| c.is_ascii_lowercase())
            && operation
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return Err(RememberaError::InvalidInput(
                "idempotency operation is invalid".to_string(),
            ));
        }
    }
    Ok(())
}

/// In-memory idempotency ledger.
pub struct BatchIdempotencyStore {
    rows: Mutex<HashMap<(String, String), ClaimRow>>,
    max_entries_per_scope: usize,
}

impl Default for BatchIdempotencyStore {
    fn default() -> Self {
        Self::new()
    }
}

impl BatchIdempotencyStore {
    /// Create an empty ledger.
    #[must_use]
    pub fn new() -> Self {
        Self {
            rows: Mutex::new(HashMap::new()),
            max_entries_per_scope: MAX_ENTRIES_PER_SCOPE,
        }
    }

    fn key_of(input: &ClaimInput) -> (String, String) {
        (input.scope.clone(), digest(&input.key))
    }

    /// Claim a key. Returns `Fresh` on first use, `Replay` for a completed
    /// claim with the same fingerprint, and an error on a conflicting reuse.
    pub fn claim(&self, input: &ClaimInput) -> Result<Claim> {
        validate_input(input)?;
        let key = Self::key_of(input);
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());

        // Bound per-scope growth.
        let scope_count = rows
            .keys()
            .filter(|(scope, _)| scope == &input.scope)
            .count();
        if scope_count >= self.max_entries_per_scope && !rows.contains_key(&key) {
            return Err(RememberaError::ServiceUnavailable(
                "batch idempotency: per-scope capacity exhausted".to_string(),
            ));
        }

        match rows.get(&key) {
            Some(row) => {
                if row.fingerprint != input.fingerprint {
                    return Err(RememberaError::Conflict(
                        "idempotency key was already used with a different request".to_string(),
                    ));
                }
                if let Some(operation) = &input.operation
                    && !row.operation.is_empty()
                    && row.operation != *operation
                {
                    return Err(RememberaError::Conflict(
                        "idempotency key is bound to a different operation".to_string(),
                    ));
                }
                match row.state {
                    ClaimState::Completed => Ok(Claim::Replay {
                        response: row.response.clone().unwrap_or(serde_json::Value::Null),
                    }),
                    ClaimState::InProgress => Err(RememberaError::Conflict(
                        "idempotency claim is still in progress".to_string(),
                    )),
                    ClaimState::Released => Err(RememberaError::Conflict(
                        "idempotency key was released after a failed attempt".to_string(),
                    )),
                }
            }
            None => {
                rows.insert(
                    key,
                    ClaimRow {
                        fingerprint: input.fingerprint.clone(),
                        state: ClaimState::InProgress,
                        response: None,
                        operation: input.operation.clone().unwrap_or_default(),
                    },
                );
                Ok(Claim::Fresh)
            }
        }
    }

    /// Complete a claim, storing the response for later replay.
    pub fn complete(&self, input: &ClaimInput, response: serde_json::Value) -> Result<()> {
        validate_input(input)?;
        let encoded = serde_json::to_string(&response)?;
        if encoded.len() > MAX_RESPONSE_BYTES {
            return Err(RememberaError::InvalidInput(
                "batch idempotency response exceeds the size limit".to_string(),
            ));
        }
        let key = Self::key_of(input);
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        let Some(row) = rows.get_mut(&key) else {
            return Err(RememberaError::NotFound(
                "idempotency claim not found".to_string(),
            ));
        };
        row.state = ClaimState::Completed;
        row.response = Some(response);
        Ok(())
    }

    /// Release an in-progress claim when the caller knows no write took effect.
    pub fn abandon(&self, input: &ClaimInput) -> Result<()> {
        let key = Self::key_of(input);
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(row) = rows.get_mut(&key)
            && row.state == ClaimState::InProgress
        {
            row.state = ClaimState::Released;
        }
        Ok(())
    }

    /// Invalidate every claim (after a restore or operator reset).
    pub fn invalidate(&self) {
        self.rows.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Number of stored claims (tests).
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether the ledger is empty (tests).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

//! Signed snapshots (ported from Remembra V5 snapshot-integrity.ts / recovery.ts).
//!
//! Snapshots are JSON with format `remembera-export`, version 4, a list of
//! memories, and an HMAC-SHA256 integrity block over the canonical payload.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::error::{RememberaError, Result};
use crate::model::{Memory, MemoryType};

/// Snapshot format identifier.
pub const SNAPSHOT_FORMAT: &str = "remembera-export";
/// Current snapshot schema version.
pub const SNAPSHOT_VERSION: u32 = 4;
/// Maximum memories in one snapshot.
pub const MAX_SNAPSHOT_MEMORIES: usize = 100_000;

/// One memory entry inside a snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotMemory {
    pub id: String,
    #[serde(rename = "type")]
    pub memory_type: MemoryType,
    pub content: String,
    pub scope: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub importance: u8,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<SnapshotRelation>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_valid_until: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<DateTime<Utc>>,
}

/// A relation edge inside a snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotRelation {
    pub id: String,
    pub kind: String,
}

/// The integrity block.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotIntegrity {
    pub algorithm: String,
    pub value: String,
}

/// A full export snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: String,
    pub version: u32,
    #[serde(rename = "exportedAt")]
    pub exported_at: DateTime<Utc>,
    pub memories: Vec<SnapshotMemory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrity: Option<SnapshotIntegrity>,
}

fn canonical_json(value: &serde_json::Value) -> String {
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

fn hmac_sign(payload: &str, key: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(payload.as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

/// Compute a deterministic content hash for a memory (used for dedupe on import).
#[must_use]
pub fn content_hash(content: &str) -> String {
    use sha2::Digest;
    let mut h = Sha256::new();
    h.update(content.as_bytes());
    URL_SAFE_NO_PAD.encode(h.finalize())
}

impl SnapshotMemory {
    /// Convert a stored memory into its snapshot entry.
    #[must_use]
    pub fn from_memory(memory: &Memory) -> Self {
        Self {
            id: memory.id.clone(),
            memory_type: memory.memory_type,
            content: memory.content.clone(),
            scope: memory.scope.clone(),
            tags: memory.tags.clone(),
            importance: memory.importance,
            created_at: memory.created_at,
            updated_at: memory.updated_at,
            confidence: Some(memory.confidence),
            trust: Some(memory.trust.as_str().to_string()),
            provenance: serde_json::to_value(&memory.provenance).ok(),
            relations: Some(
                memory
                    .relations
                    .iter()
                    .map(|r| SnapshotRelation {
                        id: r.id.clone(),
                        kind: r.kind.as_str().to_string(),
                    })
                    .collect(),
            ),
            retention: memory.retention.map(|r| r.as_str().to_string()),
            sensitivity: Some(memory.sensitivity.as_str().to_string()),
            tenant_id: memory.tenant.clone(),
            archived_at: memory.archived_at,
            version: Some(memory.version),
            lesson_source: memory.lesson_source.map(|s| s.as_str().to_string()),
            pattern_valid_until: memory.pattern_valid_until,
            valid_until: memory.valid_until,
        }
    }
}

/// Build an unsigned snapshot from memories.
#[must_use]
pub fn build_snapshot(memories: &[Memory]) -> Snapshot {
    Snapshot {
        format: SNAPSHOT_FORMAT.to_string(),
        version: SNAPSHOT_VERSION,
        exported_at: Utc::now(),
        memories: memories.iter().map(SnapshotMemory::from_memory).collect(),
        integrity: None,
    }
}

fn payload_value(snapshot: &Snapshot) -> serde_json::Value {
    let mut value = serde_json::to_value(snapshot).unwrap_or(serde_json::Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.remove("integrity");
    }
    value
}

/// Sign a snapshot with HMAC-SHA256.
pub fn sign_snapshot(snapshot: &mut Snapshot, key: &[u8]) -> Result<()> {
    if key.is_empty() {
        return Err(RememberaError::InvalidInput(
            "snapshot signing key must not be empty".to_string(),
        ));
    }
    let value = canonical_json(&payload_value(snapshot));
    let signature = hmac_sign(&value, key);
    snapshot.integrity = Some(SnapshotIntegrity {
        algorithm: "HMAC-SHA256".to_string(),
        value: signature,
    });
    Ok(())
}

/// Verify a snapshot's signature; returns the parsed snapshot on success.
pub fn verify_snapshot(value: &serde_json::Value, key: &[u8]) -> Result<Snapshot> {
    let snapshot: Snapshot = serde_json::from_value(value.clone())
        .map_err(|e| RememberaError::InvalidInput(format!("snapshot is invalid: {e}")))?;
    if snapshot.format != SNAPSHOT_FORMAT {
        return Err(RememberaError::InvalidInput(
            "snapshot format is not remembera-export".to_string(),
        ));
    }
    if snapshot.version == 0 || snapshot.version > SNAPSHOT_VERSION {
        return Err(RememberaError::InvalidInput(format!(
            "snapshot version must be 1..={SNAPSHOT_VERSION}"
        )));
    }
    if snapshot.memories.len() > MAX_SNAPSHOT_MEMORIES {
        return Err(RememberaError::InvalidInput(
            "snapshot exceeds the maximum memory count".to_string(),
        ));
    }
    let Some(integrity) = &snapshot.integrity else {
        return Err(RememberaError::InvalidInput(
            "snapshot is missing its integrity block".to_string(),
        ));
    };
    if integrity.algorithm != "HMAC-SHA256" {
        return Err(RememberaError::InvalidInput(
            "snapshot integrity algorithm must be HMAC-SHA256".to_string(),
        ));
    }
    let expected = hmac_sign(&canonical_json(&payload_value(&snapshot)), key);
    if !constant_time_eq(expected.as_bytes(), integrity.value.as_bytes()) {
        return Err(RememberaError::InvalidInput(
            "snapshot integrity check failed".to_string(),
        ));
    }
    Ok(snapshot)
}

/// Validate a snapshot's memories without verifying a signature (unsigned).
pub fn parse_snapshot(value: &serde_json::Value) -> Result<Snapshot> {
    let snapshot: Snapshot = serde_json::from_value(value.clone())
        .map_err(|e| RememberaError::InvalidInput(format!("snapshot is invalid: {e}")))?;
    if snapshot.format != SNAPSHOT_FORMAT {
        return Err(RememberaError::InvalidInput(
            "snapshot format is not remembera-export".to_string(),
        ));
    }
    if snapshot.memories.len() > MAX_SNAPSHOT_MEMORIES {
        return Err(RememberaError::InvalidInput(
            "snapshot exceeds the maximum memory count".to_string(),
        ));
    }
    Ok(snapshot)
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

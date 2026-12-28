//! SQLite-backed storage for Remembera.
//!
//! One connection guarded by a mutex, WAL journal mode, and an FTS5 index for
//! keyword search. Content is optionally encrypted at rest (envelope AES-GCM);
//! when it is, keyword search scans and decrypts the rows instead of reading
//! the plaintext FTS index.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use rand::Rng;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::crypto::{self, Keyring, Purpose};
use crate::error::{RememberaError, Result};
use crate::model::{
    FeedbackCount, FeedbackSignal, InsightSource, Memory, MemoryAccess, MemoryMeta, MemoryOwner,
    MemoryType, Provenance, Relation, RelationKind, RetentionMode, Sensitivity, SourceType,
    TrustLevel,
};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS memories (
    id                  TEXT PRIMARY KEY,
    type                TEXT NOT NULL,
    content             TEXT NOT NULL,
    scope               TEXT NOT NULL DEFAULT 'global',
    tenant              TEXT,
    tags_json           TEXT NOT NULL DEFAULT '[]',
    importance          INTEGER NOT NULL DEFAULT 3,
    confidence          REAL NOT NULL DEFAULT 0.8,
    trust               TEXT NOT NULL DEFAULT 'unverified',
    retention           TEXT,
    sensitivity         TEXT NOT NULL DEFAULT 'internal',
    provenance_json     TEXT NOT NULL DEFAULT '{}',
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    last_validated      TEXT,
    valid_until         TEXT,
    valid_from          TEXT,
    observed_at         TEXT,
    lesson_source       TEXT,
    pattern_valid_until TEXT,
    archived            INTEGER NOT NULL DEFAULT 0,
    archived_at         TEXT,
    legal_hold          INTEGER NOT NULL DEFAULT 0,
    owner               TEXT,
    access              TEXT,
    meta_json           TEXT,
    superseded_by       TEXT,
    causal_context      TEXT,
    evidence_json       TEXT,
    last_seen           TEXT,
    version             INTEGER NOT NULL DEFAULT 1,
    embedding           BLOB
);
CREATE INDEX IF NOT EXISTS idx_memories_tenant ON memories(tenant);
CREATE INDEX IF NOT EXISTS idx_memories_type ON memories(type);
CREATE INDEX IF NOT EXISTS idx_memories_scope ON memories(scope);
CREATE INDEX IF NOT EXISTS idx_memories_created ON memories(created_at DESC);

CREATE TABLE IF NOT EXISTS memory_relations (
    from_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    to_id   TEXT NOT NULL,
    kind    TEXT NOT NULL,
    PRIMARY KEY (from_id, to_id, kind)
);
CREATE INDEX IF NOT EXISTS idx_relations_from ON memory_relations(from_id);

CREATE TABLE IF NOT EXISTS feedback (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    memory_id  TEXT NOT NULL REFERENCES memories(id),
    signal     TEXT NOT NULL CHECK (signal IN ('useful','harmful','neutral')),
    context    TEXT,
    user_id    TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_feedback_memory ON feedback(memory_id, created_at DESC);

CREATE TABLE IF NOT EXISTS insights (
    id         TEXT PRIMARY KEY,
    claim      TEXT NOT NULL,
    confidence REAL NOT NULL DEFAULT 0.5,
    tags_json  TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS insight_sources (
    insight_id  TEXT NOT NULL REFERENCES insights(id) ON DELETE CASCADE,
    tenant_id   TEXT NOT NULL,
    evidence_id TEXT,
    PRIMARY KEY (insight_id, tenant_id)
);

-- Version history: one row per superseded content snapshot.
CREATE TABLE IF NOT EXISTS memory_history (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    memory_id     TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    content       TEXT NOT NULL,
    at            TEXT NOT NULL,
    snapshot_at   TEXT NOT NULL,
    reason        TEXT,
    superseded_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_history_memory ON memory_history(memory_id, snapshot_at DESC);

-- Audit log: append-only record of mutations.
CREATE TABLE IF NOT EXISTS audit (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    memory_id  TEXT,
    action     TEXT NOT NULL,
    actor      TEXT,
    detail_json TEXT,
    at         TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_at ON audit(at DESC);

-- Durable job queue.
CREATE TABLE IF NOT EXISTS jobs (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    payload_json TEXT NOT NULL DEFAULT '{}',
    status      TEXT NOT NULL DEFAULT 'queued',
    attempts    INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 3,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    lease_until TEXT
);

CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    content,
    memory_id UNINDEXED
);
"#;

/// SQLite storage with optional envelope encryption for memory content.
pub struct Store {
    conn: Mutex<Connection>,
    keyring: Option<Keyring>,
    embedding_dims: usize,
}

impl Store {
    /// Open (or create) a database at `path`.
    pub fn open(
        path: impl AsRef<Path>,
        keyring: Option<Keyring>,
        embedding_dims: usize,
    ) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::from_connection(conn, keyring, embedding_dims)
    }

    /// Open an in-memory database (tests, ephemeral sessions).
    pub fn open_in_memory(keyring: Option<Keyring>, embedding_dims: usize) -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn, keyring, embedding_dims)
    }

    fn from_connection(
        conn: Connection,
        keyring: Option<Keyring>,
        embedding_dims: usize,
    ) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
            keyring,
            embedding_dims,
        })
    }

    /// True when content is encrypted at rest.
    #[must_use]
    pub fn encrypts_content(&self) -> bool {
        self.keyring.is_some()
    }

    /// Vector dimensionality used by the built-in embedder.
    #[must_use]
    pub fn embedding_dims(&self) -> usize {
        self.embedding_dims
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| RememberaError::Database(rusqlite::Error::InvalidQuery))
    }

    // ── content encryption ─────────────────────────────────────────────────

    fn protect_content(&self, id: &str, content: &str) -> Result<String> {
        match &self.keyring {
            Some(keyring) => {
                crypto::seal(content, keyring, Purpose::Fields, &crypto::memory_aad(id))
            }
            None => Ok(content.to_string()),
        }
    }

    fn reveal_content(&self, id: &str, stored: &str) -> Result<String> {
        match &self.keyring {
            Some(keyring) => {
                crypto::open(stored, keyring, Purpose::Fields, &crypto::memory_aad(id))
            }
            None => Ok(stored.to_string()),
        }
    }

    // ── memories ───────────────────────────────────────────────────────────

    /// Insert a new memory row.
    pub fn insert_memory(&self, memory: &Memory, embedding: &[f32]) -> Result<()> {
        let stored_content = self.protect_content(&memory.id, &memory.content)?;
        let tags_json = serde_json::to_string(&memory.tags)?;
        let provenance_json = serde_json::to_string(&memory.provenance)?;
        let meta_json = optional_json(&memory.meta)?;
        let evidence_json = optional_json(&memory.evidence_aggregate)?;
        let embedding_blob = embedding_to_blob(embedding);
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO memories (
                id, type, content, scope, tenant, tags_json, importance, confidence, trust,
                retention, sensitivity, provenance_json, created_at, updated_at, last_validated,
                valid_until, valid_from, observed_at, lesson_source, pattern_valid_until,
                archived, archived_at, legal_hold, owner, access, meta_json, superseded_by,
                causal_context, evidence_json, last_seen, version, embedding
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32
            )",
            params![
                memory.id,
                memory.memory_type.as_str(),
                stored_content,
                memory.scope,
                memory.tenant,
                tags_json,
                memory.importance,
                memory.confidence,
                memory.trust.as_str(),
                memory.retention.map(RetentionMode::as_str),
                memory.sensitivity.as_str(),
                provenance_json,
                memory.created_at.to_rfc3339(),
                memory.updated_at.to_rfc3339(),
                memory.last_validated.map(|d| d.to_rfc3339()),
                memory.valid_until.map(|d| d.to_rfc3339()),
                memory.valid_from.map(|d| d.to_rfc3339()),
                memory.observed_at.map(|d| d.to_rfc3339()),
                memory.lesson_source.map(|s| s.as_str()),
                memory.pattern_valid_until.map(|d| d.to_rfc3339()),
                bool_to_int(memory.archived),
                memory.archived_at.map(|d| d.to_rfc3339()),
                bool_to_int(memory.legal_hold),
                memory.owner.map(MemoryOwner::as_str),
                memory.access.map(MemoryAccess::as_str),
                meta_json,
                memory.superseded_by,
                memory.causal_context,
                evidence_json,
                memory.last_seen.map(|d| d.to_rfc3339()),
                memory.version,
                embedding_blob,
            ],
        )?;
        // FTS holds a plaintext copy only when content is not encrypted at rest.
        if self.keyring.is_none() {
            conn.execute(
                "INSERT INTO memories_fts (content, memory_id) VALUES (?1, ?2)",
                params![memory.content, memory.id],
            )?;
        }
        Ok(())
    }

    /// Fetch one memory by id, with its relations.
    pub fn get_memory(&self, id: &str) -> Result<Option<Memory>> {
        let conn = self.lock()?;
        let row = conn
            .query_row(
                &format!("SELECT {MEMORY_COLUMNS} FROM memories WHERE id = ?1"),
                params![id],
                map_memory_row,
            )
            .optional()?;
        match row {
            Some(raw) => {
                let mut memory = self.reveal_raw(raw)?;
                memory.relations = load_relations(&conn, id)?;
                Ok(Some(memory))
            }
            None => Ok(None),
        }
    }

    /// Update an existing memory's mutable fields and bump its version.
    pub fn update_memory(&self, memory: &Memory) -> Result<()> {
        let stored_content = self.protect_content(&memory.id, &memory.content)?;
        let tags_json = serde_json::to_string(&memory.tags)?;
        let meta_json = optional_json(&memory.meta)?;
        let evidence_json = optional_json(&memory.evidence_aggregate)?;
        let conn = self.lock()?;
        conn.execute(
            "UPDATE memories SET content = ?2, scope = ?3, tags_json = ?4, importance = ?5,
             confidence = ?6, trust = ?7, retention = ?8, sensitivity = ?9, updated_at = ?10,
             last_validated = ?11, valid_until = ?12, archived = ?13, archived_at = ?14,
             legal_hold = ?15, owner = ?16, access = ?17, meta_json = ?18, superseded_by = ?19,
             causal_context = ?20, evidence_json = ?21, last_seen = ?22, version = ?23,
             valid_from = ?24, observed_at = ?25
             WHERE id = ?1",
            params![
                memory.id,
                stored_content,
                memory.scope,
                tags_json,
                memory.importance,
                memory.confidence,
                memory.trust.as_str(),
                memory.retention.map(RetentionMode::as_str),
                memory.sensitivity.as_str(),
                memory.updated_at.to_rfc3339(),
                memory.last_validated.map(|d| d.to_rfc3339()),
                memory.valid_until.map(|d| d.to_rfc3339()),
                bool_to_int(memory.archived),
                memory.archived_at.map(|d| d.to_rfc3339()),
                bool_to_int(memory.legal_hold),
                memory.owner.map(MemoryOwner::as_str),
                memory.access.map(MemoryAccess::as_str),
                meta_json,
                memory.superseded_by,
                memory.causal_context,
                evidence_json,
                memory.last_seen.map(|d| d.to_rfc3339()),
                memory.version,
                memory.valid_from.map(|d| d.to_rfc3339()),
                memory.observed_at.map(|d| d.to_rfc3339()),
            ],
        )?;
        if self.keyring.is_none() {
            conn.execute(
                "DELETE FROM memories_fts WHERE memory_id = ?1",
                params![memory.id],
            )?;
            conn.execute(
                "INSERT INTO memories_fts (content, memory_id) VALUES (?1, ?2)",
                params![memory.content, memory.id],
            )?;
        }
        Ok(())
    }

    /// Append a history snapshot for a memory.
    pub fn append_history(
        &self,
        memory_id: &str,
        content: &str,
        at: DateTime<Utc>,
        reason: Option<&str>,
    ) -> Result<()> {
        let stored = self.protect_content(memory_id, content)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO memory_history (memory_id, content, at, snapshot_at, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![memory_id, stored, at.to_rfc3339(), Utc::now().to_rfc3339(), reason],
        )?;
        Ok(())
    }

    /// Read history entries for a memory, newest first.
    pub fn history(&self, memory_id: &str, limit: Option<usize>) -> Result<Vec<HistoryRow>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT memory_id, content, at, snapshot_at, reason, superseded_at FROM memory_history WHERE memory_id = ?1 ORDER BY snapshot_at DESC",
        )?;
        let rows = stmt.query_map(params![memory_id], |row| {
            Ok(HistoryRow {
                memory_id: row.get(0)?,
                content: row.get(1)?,
                at: row.get(2)?,
                snapshot_at: row.get(3)?,
                reason: row.get(4)?,
                superseded_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        drop(stmt);
        drop(conn);
        let mut revealed = Vec::with_capacity(out.len());
        for row in out {
            let content = self.reveal_content(&row.memory_id, &row.content)?;
            revealed.push(HistoryRow { content, ..row });
        }
        if let Some(limit) = limit {
            revealed.truncate(limit);
        }
        Ok(revealed)
    }

    /// Load memories matching the given filters.
    #[allow(clippy::too_many_arguments)]
    pub fn list_memories(
        &self,
        memory_type: Option<MemoryType>,
        scope: Option<&str>,
        tenant: Option<&str>,
        tag: Option<&str>,
        trust_min: Option<TrustLevel>,
        include_archived: bool,
        limit: usize,
    ) -> Result<Vec<Memory>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {MEMORY_COLUMNS} FROM memories ORDER BY created_at DESC"
        ))?;
        let rows = stmt.query_map([], map_memory_row)?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row?;
            if !include_archived && raw.archived {
                continue;
            }
            if let Some(t) = memory_type
                && raw.memory_type != t
            {
                continue;
            }
            if let Some(s) = scope
                && raw.scope != s
            {
                continue;
            }
            if let Some(t) = tenant
                && raw.tenant.as_deref() != Some(t)
            {
                continue;
            }
            if let Some(tt) = trust_min
                && raw.trust.rank() < tt.rank()
            {
                continue;
            }
            let memory = self.reveal_raw(raw)?;
            if let Some(tag) = tag
                && !memory.tags.iter().any(|t| t == tag)
            {
                continue;
            }
            out.push(memory);
            if out.len() >= limit {
                break;
            }
        }
        drop(stmt);
        drop(conn);
        for m in &mut out {
            if let Ok(conn) = self.conn.lock() {
                m.relations = load_relations(&conn, &m.id).unwrap_or_default();
            }
        }
        Ok(out)
    }

    /// All memories, including archived, for maintenance and pattern mining.
    pub fn all_memories(&self) -> Result<Vec<Memory>> {
        self.list_memories(None, None, None, None, None, true, usize::MAX)
    }

    /// Load every memory that belongs to a tenant (including archived).
    pub fn tenant_memories(&self, tenant: &str) -> Result<Vec<Memory>> {
        self.list_memories(None, None, Some(tenant), None, None, true, usize::MAX)
    }

    /// All rows as (memory, embedding) for hybrid retrieval.
    pub fn memories_with_embeddings(&self) -> Result<Vec<(Memory, Vec<f32>)>> {
        let conn = self.lock()?;
        let mut stmt =
            conn.prepare(&format!("SELECT {MEMORY_COLUMNS}, embedding FROM memories"))?;
        let rows = stmt.query_map([], |row| {
            let raw = map_memory_row(row)?;
            let blob: Option<Vec<u8>> = row.get(MEMORY_COLUMN_COUNT)?;
            Ok((raw, blob))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, blob) = row?;
            let memory = self.reveal_raw(raw)?;
            if memory.expired() && !memory.archived {
                continue;
            }
            out.push((
                memory,
                blob.map(|b| blob_to_embedding(&b)).unwrap_or_default(),
            ));
        }
        Ok(out)
    }

    /// Whether a memory is present in the plaintext FTS index.
    pub fn fts_contains(&self, memory_id: &str) -> Result<bool> {
        let conn = self.lock()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM memories_fts WHERE memory_id = ?1",
            params![memory_id],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    /// Run an FTS5 MATCH query and return `memory_id -> bm25 rank` (lower is better).
    pub fn fts_scores(&self, _query: &str, terms: &[String]) -> Result<HashMap<String, f64>> {
        let mut out = HashMap::new();
        if terms.is_empty() {
            return Ok(out);
        }
        let match_expr = terms
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" OR ");
        if match_expr.trim().is_empty() {
            return Ok(out);
        }
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT memory_id, bm25(memories_fts) AS rank FROM memories_fts WHERE memories_fts MATCH ?1",
        )?;
        let rows = stmt.query_map(params![match_expr], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
        })?;
        for row in rows {
            let (id, rank) = row?;
            out.insert(id, rank);
        }
        Ok(out)
    }

    fn reveal_raw(&self, raw: RawMemory) -> Result<Memory> {
        let content = self.reveal_content(&raw.id, &raw.content)?;
        Ok(Memory {
            id: raw.id,
            memory_type: raw.memory_type,
            content,
            scope: raw.scope,
            tenant: raw.tenant,
            tags: raw.tags,
            importance: raw.importance,
            confidence: raw.confidence,
            trust: raw.trust,
            retention: raw.retention,
            sensitivity: raw.sensitivity,
            provenance: raw.provenance,
            relations: Vec::new(),
            created_at: raw.created_at,
            updated_at: raw.updated_at,
            last_validated: raw.last_validated,
            valid_until: raw.valid_until,
            lesson_source: raw.lesson_source,
            pattern_valid_until: raw.pattern_valid_until,
            archived: raw.archived,
            version: raw.version,
            owner: raw.owner,
            access: raw.access,
            meta: raw.meta,
            valid_from: raw.valid_from,
            observed_at: raw.observed_at,
            superseded_by: raw.superseded_by,
            legal_hold: raw.legal_hold,
            last_seen: raw.last_seen,
            archived_at: raw.archived_at,
            causal_context: raw.causal_context,
            evidence_aggregate: raw.evidence_aggregate,
        })
    }

    // ── relations ──────────────────────────────────────────────────────────

    /// Insert a typed relation edge.
    pub fn add_relation(&self, from_id: &str, to_id: &str, kind: RelationKind) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT OR IGNORE INTO memory_relations (from_id, to_id, kind) VALUES (?1, ?2, ?3)",
            params![from_id, to_id, kind.as_str()],
        )?;
        Ok(())
    }

    /// Remove a typed relation edge. Returns whether a row was removed.
    pub fn remove_relation(&self, from_id: &str, to_id: &str, kind: RelationKind) -> Result<bool> {
        let conn = self.lock()?;
        let changed = conn.execute(
            "DELETE FROM memory_relations WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3",
            params![from_id, to_id, kind.as_str()],
        )?;
        Ok(changed > 0)
    }

    // ── feedback ───────────────────────────────────────────────────────────

    /// Record one feedback signal for a memory.
    pub fn record_feedback(
        &self,
        memory_id: &str,
        signal: FeedbackSignal,
        context: Option<&str>,
        user_id: Option<&str>,
        at: DateTime<Utc>,
    ) -> Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO feedback (memory_id, signal, context, user_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![memory_id, signal.as_str(), context, user_id, at.to_rfc3339()],
        )?;
        Ok(())
    }

    /// Aggregated feedback counts for every memory that has feedback.
    pub fn feedback_counts(&self) -> Result<Vec<FeedbackCount>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT memory_id, SUM(CASE WHEN signal = 'useful' THEN 1 ELSE 0 END), SUM(CASE WHEN signal = 'harmful' THEN 1 ELSE 0 END), SUM(CASE WHEN signal = 'neutral' THEN 1 ELSE 0 END) FROM feedback GROUP BY memory_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(FeedbackCount {
                memory_id: row.get(0)?,
                useful: row.get(1)?,
                harmful: row.get(2)?,
                neutral: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ── insights (sub tier) ────────────────────────────────────────────────

    /// Persist a privacy-preserved cross-user insight and its sources.
    pub fn insert_insight(
        &self,
        id: &str,
        claim: &str,
        confidence: f64,
        tags: &[String],
        sources: &[InsightSource],
        at: DateTime<Utc>,
    ) -> Result<()> {
        let tags_json = serde_json::to_string(tags)?;
        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO insights (id, claim, confidence, tags_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, claim, confidence, tags_json, at.to_rfc3339()],
        )?;
        for source in sources {
            tx.execute(
                "INSERT OR IGNORE INTO insight_sources (insight_id, tenant_id, evidence_id) VALUES (?1, ?2, ?3)",
                params![id, source.tenant_id, source.evidence_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// List insights with their source tenant count.
    pub fn list_insights(&self) -> Result<Vec<InsightRow>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT i.id, i.claim, i.confidence, i.tags_json, i.created_at, (SELECT COUNT(*) FROM insight_sources s WHERE s.insight_id = i.id) FROM insights i ORDER BY i.created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let tags_json: String = row.get(3)?;
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            let created_at: String = row.get(4)?;
            Ok(InsightRow {
                id: row.get(0)?,
                claim: row.get(1)?,
                confidence: row.get(2)?,
                tags,
                created_at: created_at
                    .parse::<DateTime<Utc>>()
                    .unwrap_or_else(|_| Utc::now()),
                source_count: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ── audit ──────────────────────────────────────────────────────────────

    /// Append one audit event.
    pub fn append_audit(
        &self,
        memory_id: Option<&str>,
        action: &str,
        actor: Option<&str>,
        detail: Option<&serde_json::Value>,
        at: DateTime<Utc>,
    ) -> Result<()> {
        let detail_json = detail.map(serde_json::to_string).transpose()?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO audit (memory_id, action, actor, detail_json, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![memory_id, action, actor, detail_json, at.to_rfc3339()],
        )?;
        Ok(())
    }

    /// Read audit events, newest first, optionally filtered by time.
    pub fn get_audit(&self, limit: usize, since: Option<DateTime<Utc>>) -> Result<Vec<AuditRow>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, memory_id, action, actor, detail_json, at FROM audit ORDER BY at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let detail_json: Option<String> = row.get(4)?;
            let at: String = row.get(5)?;
            Ok(AuditRow {
                id: row.get(0)?,
                memory_id: row.get(1)?,
                action: row.get(2)?,
                actor: row.get(3)?,
                detail: detail_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok()),
                at: at.parse::<DateTime<Utc>>().unwrap_or_else(|_| Utc::now()),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            let row = row?;
            if let Some(since) = since
                && row.at < since
            {
                continue;
            }
            out.push(row);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Delete a memory permanently (hard delete) and return whether it existed.
    pub fn delete_memory(&self, id: &str) -> Result<bool> {
        let conn = self.lock()?;
        let changed = conn.execute("DELETE FROM memories WHERE id = ?1", params![id])?;
        if self.keyring.is_none() {
            conn.execute("DELETE FROM memories_fts WHERE memory_id = ?1", params![id])?;
        }
        Ok(changed > 0)
    }

    /// Persist a new embedding blob for a memory.
    pub fn set_embedding(&self, id: &str, embedding: &[f32]) -> Result<()> {
        let blob = embedding_to_blob(embedding);
        let conn = self.lock()?;
        conn.execute(
            "UPDATE memories SET embedding = ?2 WHERE id = ?1",
            params![id, blob],
        )?;
        Ok(())
    }

    /// Raw count of rows (active + archived) for stats.
    pub fn count_memories(&self) -> Result<usize> {
        let conn = self.lock()?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))?;
        Ok(count as usize)
    }
}

/// One row in the insights table.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InsightRow {
    pub id: String,
    pub claim: String,
    pub confidence: f64,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub source_count: i64,
}

/// One history snapshot row.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HistoryRow {
    pub memory_id: String,
    pub content: String,
    pub at: String,
    pub snapshot_at: String,
    pub reason: Option<String>,
    pub superseded_at: Option<String>,
}

/// One audit event row.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AuditRow {
    pub id: i64,
    pub memory_id: Option<String>,
    pub action: String,
    pub actor: Option<String>,
    pub detail: Option<serde_json::Value>,
    pub at: DateTime<Utc>,
}

const MEMORY_COLUMNS: &str = "id, type, content, scope, tenant, tags_json, importance, confidence, trust, retention, sensitivity, provenance_json, created_at, updated_at, last_validated, valid_until, lesson_source, pattern_valid_until, archived, version, owner, access, meta_json, valid_from, observed_at, superseded_by, legal_hold, last_seen, archived_at, causal_context, evidence_json";
const MEMORY_COLUMN_COUNT: usize = 31;

struct RawMemory {
    id: String,
    memory_type: MemoryType,
    content: String,
    scope: String,
    tenant: Option<String>,
    tags: Vec<String>,
    importance: u8,
    confidence: f64,
    trust: TrustLevel,
    retention: Option<RetentionMode>,
    sensitivity: Sensitivity,
    provenance: Provenance,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    last_validated: Option<DateTime<Utc>>,
    valid_until: Option<DateTime<Utc>>,
    lesson_source: Option<crate::model::LessonSource>,
    pattern_valid_until: Option<DateTime<Utc>>,
    archived: bool,
    version: u32,
    owner: Option<MemoryOwner>,
    access: Option<MemoryAccess>,
    meta: Option<MemoryMeta>,
    valid_from: Option<DateTime<Utc>>,
    observed_at: Option<DateTime<Utc>>,
    superseded_by: Option<String>,
    legal_hold: bool,
    last_seen: Option<DateTime<Utc>>,
    archived_at: Option<DateTime<Utc>>,
    causal_context: Option<String>,
    evidence_aggregate: Option<crate::model::EvidenceAggregate>,
}

fn map_memory_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawMemory> {
    let type_str: String = row.get(1)?;
    let tags_json: String = row.get(5)?;
    let trust_str: String = row.get(8)?;
    let retention_str: Option<String> = row.get(9)?;
    let sensitivity_str: String = row.get(10)?;
    let provenance_json: String = row.get(11)?;
    let created_at: String = row.get(12)?;
    let updated_at: String = row.get(13)?;
    let last_validated: Option<String> = row.get(14)?;
    let valid_until: Option<String> = row.get(15)?;
    let lesson_source: Option<String> = row.get(16)?;
    let pattern_valid_until: Option<String> = row.get(17)?;
    let archived: i64 = row.get(18)?;
    let version: i64 = row.get(19)?;
    let owner: Option<String> = row.get(20)?;
    let access: Option<String> = row.get(21)?;
    let meta_json: Option<String> = row.get(22)?;
    let valid_from: Option<String> = row.get(23)?;
    let observed_at: Option<String> = row.get(24)?;
    let superseded_by: Option<String> = row.get(25)?;
    let legal_hold: i64 = row.get(26)?;
    let last_seen: Option<String> = row.get(27)?;
    let archived_at: Option<String> = row.get(28)?;
    let causal_context: Option<String> = row.get(29)?;
    let evidence_json: Option<String> = row.get(30)?;
    Ok(RawMemory {
        id: row.get(0)?,
        memory_type: MemoryType::parse(&type_str).unwrap_or_default(),
        content: row.get(2)?,
        scope: row.get(3)?,
        tenant: row.get(4)?,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        importance: row.get(6)?,
        confidence: row.get(7)?,
        trust: TrustLevel::parse(&trust_str).unwrap_or_default(),
        retention: retention_str.as_deref().and_then(RetentionMode::parse),
        sensitivity: Sensitivity::parse(&sensitivity_str).unwrap_or_default(),
        provenance: serde_json::from_str(&provenance_json).unwrap_or_default(),
        created_at: parse_ts(&created_at),
        updated_at: parse_ts(&updated_at),
        last_validated: last_validated.as_deref().map(parse_ts),
        valid_until: valid_until.as_deref().map(parse_ts),
        lesson_source: lesson_source
            .as_deref()
            .and_then(crate::model::LessonSource::parse),
        pattern_valid_until: pattern_valid_until.as_deref().map(parse_ts),
        archived: archived != 0,
        version: u32::try_from(version).unwrap_or(1).max(1),
        owner: owner.as_deref().and_then(MemoryOwner::parse),
        access: access.as_deref().and_then(MemoryAccess::parse),
        meta: meta_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok()),
        valid_from: valid_from.as_deref().map(parse_ts),
        observed_at: observed_at.as_deref().map(parse_ts),
        superseded_by,
        legal_hold: legal_hold != 0,
        last_seen: last_seen.as_deref().map(parse_ts),
        archived_at: archived_at.as_deref().map(parse_ts),
        causal_context,
        evidence_aggregate: evidence_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok()),
    })
}

fn parse_ts(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn bool_to_int(value: bool) -> i64 {
    i64::from(value)
}

fn optional_json<T: serde::Serialize>(value: &Option<T>) -> Result<Option<String>> {
    value
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(RememberaError::from)
}

fn load_relations(conn: &Connection, from_id: &str) -> Result<Vec<Relation>> {
    let mut stmt = conn.prepare("SELECT to_id, kind FROM memory_relations WHERE from_id = ?1")?;
    let rows = stmt.query_map(params![from_id], |row| {
        Ok(Relation {
            id: row.get(0)?,
            kind: row
                .get::<_, String>(1)
                .ok()
                .and_then(|k| RelationKind::parse(&k))
                .unwrap_or_default(),
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Encode an embedding as little-endian f32 bytes.
#[must_use]
pub fn embedding_to_blob(embedding: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(embedding.len() * 4);
    for v in embedding {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Decode little-endian f32 bytes back into an embedding.
#[must_use]
pub fn blob_to_embedding(blob: &[u8]) -> Vec<f32> {
    blob.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// Deterministic hashing embedder: token unigrams and bigrams into a fixed
/// dimensionality, signed and L2-normalized. No external model, no network.
#[must_use]
pub fn hash_embedding(text: &str, dims: usize) -> Vec<f32> {
    let mut vec = vec![0f32; dims];
    let tokens: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect();
    let mut add = |feature: &str, weight: f32| {
        let mut h = Sha256::new();
        h.update(feature.as_bytes());
        let digest = h.finalize();
        let idx = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]) as usize % dims;
        let sign = if digest[4] & 1 == 0 { 1.0 } else { -1.0 };
        vec[idx] += sign * weight;
    };
    for token in &tokens {
        add(token, 1.0);
    }
    for pair in tokens.windows(2) {
        add(&format!("{} {}", pair[0], pair[1]), 0.5);
    }
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

/// Cosine similarity between two equal-length vectors.
#[must_use]
pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0f64;
    let mut na = 0f64;
    let mut nb = 0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += f64::from(*x) * f64::from(*y);
        na += f64::from(*x) * f64::from(*x);
        nb += f64::from(*y) * f64::from(*y);
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// Random per-install embedding salt is not needed: the hashing embedder is
/// deterministic across processes, which keeps snapshot/restore reproducible.
#[must_use]
pub fn embedding_seed() -> [u8; 16] {
    let mut seed = [0u8; 16];
    rand::rng().fill_bytes(&mut seed);
    seed
}

/// Look up a memory by id for callers that hold a borrowed id list.
pub fn unique_ids(ids: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    ids.iter()
        .filter(|id| seen.insert((*id).clone()))
        .cloned()
        .collect()
}

/// Group feedback rows by memory id (helper for tests and maintenance).
#[must_use]
pub fn counts_by_memory(counts: &[FeedbackCount]) -> HashMap<String, (i64, i64, i64)> {
    counts
        .iter()
        .map(|c| (c.memory_id.clone(), (c.useful, c.harmful, c.neutral)))
        .collect()
}

impl Memory {
    /// True when this memory has an expiry in the past.
    #[must_use]
    pub fn expired(&self) -> bool {
        self.valid_until.is_some_and(|until| until < Utc::now())
    }
}

impl From<&str> for SourceType {
    fn from(value: &str) -> Self {
        SourceType::parse(value).unwrap_or_default()
    }
}

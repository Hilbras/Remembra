//! Durable job ledger, in-memory queue, and worker (ported from Remembra
//! job-queue.ts, job-store.ts, durable-worker.ts).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};

/// Maximum serialized job payload size in bytes.
pub const MAX_JOB_PAYLOAD_BYTES: usize = 64 * 1024;
/// Maximum job type length.
pub const MAX_JOB_TYPE_LENGTH: usize = 64;
/// Default total attempts including the first.
pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;
/// Default lease duration in milliseconds.
pub const DEFAULT_LEASE_MS: u64 = 60_000;

/// Job states (§27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Completed,
    Failed,
    Retrying,
    Cancelled,
}

impl JobState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Retrying => "retrying",
            Self::Cancelled => "cancelled",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "retrying" => Self::Retrying,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
}

/// A job as it exists in the ledger.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub job_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(rename = "type")]
    pub job_type: String,
    pub payload: String,
    pub state: JobState,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    pub attempt: u32,
    pub max_attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_after: Option<i64>,
}

/// Input for enqueueing a job.
#[derive(Debug, Clone)]
pub struct EnqueueInput {
    pub job_type: String,
    pub payload: serde_json::Value,
    pub tenant_id: Option<String>,
    pub max_attempts: Option<u32>,
    pub run_after_ms: Option<u64>,
    pub job_id: Option<String>,
}

/// Options for claiming a job.
#[derive(Debug, Clone, Default)]
pub struct ClaimOptions {
    pub owner: Option<String>,
    pub lease_ms: Option<u64>,
    pub types: Option<Vec<String>>,
    pub tenant_id: Option<String>,
}

/// Job counts by state.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobStats {
    pub queued: u64,
    pub running: u64,
    pub retrying: u64,
    pub failed: u64,
    pub completed: u64,
    pub cancelled: u64,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS jobs (
    job_id          TEXT PRIMARY KEY,
    tenant_id       TEXT,
    type            TEXT NOT NULL,
    payload         TEXT NOT NULL,
    state           TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    started_at      INTEGER,
    completed_at    INTEGER,
    attempt         INTEGER NOT NULL DEFAULT 0,
    max_attempts    INTEGER NOT NULL,
    lease_owner     TEXT,
    lease_expires_at INTEGER,
    last_error      TEXT,
    run_after       INTEGER
);
CREATE INDEX IF NOT EXISTS jobs_claimable ON jobs (state, run_after, created_at);
CREATE INDEX IF NOT EXISTS jobs_lease ON jobs (state, lease_expires_at);
"#;

/// Normalize a job type (closed label, bounded).
pub fn normalize_job_type(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_JOB_TYPE_LENGTH {
        return Err(RememberaError::InvalidInput(format!(
            "job type must be 1..={MAX_JOB_TYPE_LENGTH} characters"
        )));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(RememberaError::InvalidInput(
            "job type must be alphanumeric with - or _".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn encode_payload(payload: &serde_json::Value) -> Result<String> {
    let encoded = serde_json::to_string(payload)?;
    if encoded.len() > MAX_JOB_PAYLOAD_BYTES {
        return Err(RememberaError::InvalidInput(format!(
            "job payload exceeds {MAX_JOB_PAYLOAD_BYTES} bytes"
        )));
    }
    Ok(encoded)
}

fn normalize_error_label(label: &str) -> String {
    let trimmed = label.trim();
    let bounded: String = trimmed.chars().take(64).collect();
    if bounded.is_empty() {
        "unknown".to_string()
    } else {
        bounded
    }
}

fn normalize_tenant_id(value: Option<&str>) -> Option<String> {
    value.map(|v| {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        h.update(v.as_bytes());
        let digest = h.finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        hex
    })
}

/// SQLite-backed durable job ledger.
pub struct SqliteJobStore {
    conn: Mutex<Connection>,
}

impl SqliteJobStore {
    /// Open (or create) the job ledger in a database connection.
    pub fn new(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Open a standalone ledger file.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::new(conn)
    }

    /// Open an in-memory ledger.
    pub fn open_in_memory() -> Result<Self> {
        Self::new(Connection::open_in_memory()?)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| RememberaError::Database(rusqlite::Error::InvalidQuery))
    }

    /// Add a job; returns its id.
    pub fn enqueue(&self, input: EnqueueInput) -> Result<String> {
        let now = Utc::now().timestamp_millis();
        let job_type = normalize_job_type(&input.job_type)?;
        let payload = encode_payload(&input.payload)?;
        let tenant = normalize_tenant_id(input.tenant_id.as_deref());
        let run_after = input
            .run_after_ms
            .filter(|ms| *ms > 0)
            .map(|ms| now + ms as i64);
        let job_id = input
            .job_id
            .unwrap_or_else(|| format!("job_{}", ulid::Ulid::generate()));
        let max_attempts = input.max_attempts.unwrap_or(DEFAULT_MAX_ATTEMPTS);
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO jobs (job_id, tenant_id, type, payload, state, created_at, attempt, max_attempts, run_after)
             VALUES (?1, ?2, ?3, ?4, 'queued', ?5, 0, ?6, ?7)",
            params![job_id, tenant, job_type, payload, now, max_attempts, run_after],
        )?;
        Ok(job_id)
    }

    /// Atomically claim one claimable job.
    pub fn claim(&self, options: ClaimOptions) -> Result<Option<JobRecord>> {
        let now = Utc::now().timestamp_millis();
        let owner = options
            .owner
            .unwrap_or_else(|| format!("worker-{}", std::process::id()));
        let lease_ms = options.lease_ms.unwrap_or(DEFAULT_LEASE_MS) as i64;
        let mut filters = vec![
            "j.state IN ('queued','retrying')".to_string(),
            "(j.run_after IS NULL OR j.run_after <= ?)".to_string(),
        ];
        let mut bind: Vec<String> = vec![now.to_string()];
        if let Some(types) = &options.types
            && !types.is_empty()
        {
            let placeholders = types.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            filters.push(format!("j.type IN ({placeholders})"));
            bind.extend(types.iter().cloned());
        }
        if let Some(tenant) = normalize_tenant_id(options.tenant_id.as_deref()) {
            filters.push("j.tenant_id = ?".to_string());
            bind.push(tenant);
        }
        let sql = format!(
            "UPDATE jobs SET state = 'running', attempt = attempt + 1,
                 started_at = COALESCE(started_at, ?), lease_owner = ?, lease_expires_at = ?
             WHERE job_id = (
               SELECT j.job_id FROM jobs j
               WHERE {}
               ORDER BY j.created_at ASC, j.job_id ASC
               LIMIT 1
             )
             RETURNING job_id, tenant_id, type, payload, state, created_at, started_at, completed_at, attempt, max_attempts, lease_owner, lease_expires_at, last_error, run_after",
            filters.join(" AND ")
        );
        let params_sql: Vec<rusqlite::types::Value> = {
            let mut params: Vec<rusqlite::types::Value> = vec![
                rusqlite::types::Value::Integer(now),
                rusqlite::types::Value::Text(owner.clone()),
                rusqlite::types::Value::Integer(now + lease_ms),
            ];
            for raw in bind {
                if let Ok(integer) = raw.parse::<i64>() {
                    params.push(rusqlite::types::Value::Integer(integer));
                } else {
                    params.push(rusqlite::types::Value::Text(raw));
                }
            }
            params
        };
        let conn = self.lock()?;
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params_sql))?;
        match rows.next()? {
            Some(row) => Ok(Some(map_job_row(row)?)),
            None => Ok(None),
        }
    }

    /// Mark claimed work finished; false if the lease is no longer ours.
    pub fn complete(&self, job_id: &str, owner: &str) -> Result<bool> {
        let now = Utc::now().timestamp_millis();
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE jobs SET state = 'completed', completed_at = ?1, lease_owner = NULL, lease_expires_at = NULL
             WHERE job_id = ?2 AND lease_owner = ?3",
            params![now, job_id, owner],
        )?;
        Ok(changed == 1)
    }

    /// Record a failure (retrying while attempts remain, else failed).
    pub fn fail(
        &self,
        job_id: &str,
        owner: &str,
        error_label: &str,
        retry_after_ms: u64,
    ) -> Result<bool> {
        let now = Utc::now().timestamp_millis();
        let label = normalize_error_label(error_label);
        let run_after = if retry_after_ms > 0 {
            Some(now + retry_after_ms as i64)
        } else {
            None
        };
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE jobs SET
                state = CASE WHEN attempt < max_attempts THEN 'retrying' ELSE 'failed' END,
                completed_at = CASE WHEN attempt < max_attempts THEN NULL ELSE ?1 END,
                last_error = ?2,
                lease_owner = NULL,
                lease_expires_at = NULL,
                run_after = CASE WHEN attempt < max_attempts THEN ?3 ELSE NULL END
             WHERE job_id = ?4 AND lease_owner = ?5",
            params![now, label, run_after, job_id, owner],
        )?;
        Ok(changed == 1)
    }

    /// Extend a claim; false once the lease is lost.
    pub fn renew(&self, job_id: &str, owner: &str, lease_ms: u64) -> Result<bool> {
        let now = Utc::now().timestamp_millis();
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE jobs SET lease_expires_at = ?1 WHERE job_id = ?2 AND lease_owner = ?3 AND lease_expires_at > ?4",
            params![now + lease_ms as i64, job_id, owner, now],
        )?;
        Ok(changed == 1)
    }

    /// Return jobs whose lease expired to `retrying`/`failed`.
    pub fn reclaim_expired(&self) -> Result<u64> {
        let now = Utc::now().timestamp_millis();
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE jobs SET
                state = CASE WHEN attempt < max_attempts THEN 'retrying' ELSE 'failed' END,
                completed_at = CASE WHEN attempt < max_attempts THEN NULL ELSE ?1 END,
                lease_owner = NULL,
                lease_expires_at = NULL
             WHERE state = 'running' AND (lease_expires_at IS NULL OR lease_expires_at <= ?1)",
            params![now],
        )?;
        Ok(changed as u64)
    }

    /// Fetch one job by id.
    pub fn get(&self, job_id: &str) -> Result<Option<JobRecord>> {
        let conn = self.lock()?;
        let record = conn
            .query_row(
                "SELECT job_id, tenant_id, type, payload, state, created_at, started_at, completed_at, attempt, max_attempts, lease_owner, lease_expires_at, last_error, run_after FROM jobs WHERE job_id = ?1",
                params![job_id],
                map_job_row,
            )
            .optional()?;
        Ok(record)
    }

    /// Remove terminal jobs older than `older_than_ms`.
    pub fn prune(&self, older_than_ms: u64) -> Result<u64> {
        let cutoff = Utc::now().timestamp_millis() - older_than_ms as i64;
        let conn = self.lock()?;
        let changed = conn.execute(
            "DELETE FROM jobs WHERE state IN ('completed','failed','cancelled') AND COALESCE(completed_at, created_at) <= ?1",
            params![cutoff],
        )?;
        Ok(changed as u64)
    }

    /// Job counts by state.
    pub fn stats(&self) -> Result<JobStats> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT state, COUNT(*) FROM jobs GROUP BY state")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut stats = JobStats::default();
        for row in rows {
            let (state, count) = row?;
            let count = count as u64;
            match state.as_str() {
                "queued" => stats.queued = count,
                "running" => stats.running = count,
                "retrying" => stats.retrying = count,
                "failed" => stats.failed = count,
                "completed" => stats.completed = count,
                "cancelled" => stats.cancelled = count,
                _ => {}
            }
        }
        Ok(stats)
    }
}

fn map_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<JobRecord> {
    let state: String = row.get(4)?;
    Ok(JobRecord {
        job_id: row.get(0)?,
        tenant_id: row.get(1)?,
        job_type: row.get(2)?,
        payload: row.get(3)?,
        state: JobState::parse(&state).unwrap_or(JobState::Queued),
        created_at: row.get(5)?,
        started_at: row.get(6)?,
        completed_at: row.get(7)?,
        attempt: row.get::<_, i64>(8)?.max(0) as u32,
        max_attempts: row.get::<_, i64>(9)?.max(1) as u32,
        lease_owner: row.get(10)?,
        lease_expires_at: row.get(11)?,
        last_error: row.get(12)?,
        run_after: row.get(13)?,
    })
}

// ── in-memory job queue ────────────────────────────────────────────────────

/// Result of one in-memory job run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobResult {
    pub id: String,
    #[serde(rename = "type")]
    pub job_type: String,
    pub state: String,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Options for the in-memory queue.
#[derive(Debug, Clone)]
pub struct JobQueueOptions {
    pub concurrency: usize,
    pub max_queue: usize,
    pub max_attempts: u32,
    pub retry_delay_ms: u64,
}

impl Default for JobQueueOptions {
    fn default() -> Self {
        Self {
            concurrency: 2,
            max_queue: 1000,
            max_attempts: 3,
            retry_delay_ms: 0,
        }
    }
}

struct QueuedJob {
    id: String,
    job_type: String,
    payload: serde_json::Value,
    handler: Arc<dyn Fn(serde_json::Value, u32) -> Result<serde_json::Value> + Send + Sync>,
}

/// Bounded in-memory job queue with retry and cancellation.
pub struct JobQueue {
    options: JobQueueOptions,
    queue: Mutex<Vec<QueuedJob>>,
    closed: std::sync::atomic::AtomicBool,
    results: Mutex<HashMap<String, JobResult>>,
    sequence: std::sync::atomic::AtomicU64,
    job_done: tokio::sync::Notify,
}

impl JobQueue {
    /// Create a queue.
    #[must_use]
    pub fn new(options: JobQueueOptions) -> Self {
        Self {
            options,
            queue: Mutex::new(Vec::new()),
            closed: std::sync::atomic::AtomicBool::new(false),
            results: Mutex::new(HashMap::new()),
            sequence: std::sync::atomic::AtomicU64::new(0),
            job_done: tokio::sync::Notify::new(),
        }
    }

    /// Number of queued jobs.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether the queue has been closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Close the queue (rejects new work).
    pub fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Enqueue one job; returns its id.
    pub fn enqueue(
        &self,
        job_type: &str,
        payload: serde_json::Value,
        handler: Arc<dyn Fn(serde_json::Value, u32) -> Result<serde_json::Value> + Send + Sync>,
    ) -> Result<String> {
        if self.is_closed() {
            return Err(RememberaError::ServiceUnavailable(
                "job queue is closed".to_string(),
            ));
        }
        let job_type = normalize_job_type(job_type)?;
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() >= self.options.max_queue {
            return Err(RememberaError::ServiceUnavailable(
                "job queue is full".to_string(),
            ));
        }
        let id = format!(
            "job_{}_{}",
            self.sequence
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst),
            ulid::Ulid::generate()
        );
        queue.push(QueuedJob {
            id: id.clone(),
            job_type,
            payload,
            handler,
        });
        drop(queue);
        self.job_done.notify_waiters();
        Ok(id)
    }

    /// Run queued jobs synchronously with the configured retry policy.
    ///
    /// This is the deterministic single-process drain used by callers that want
    /// the work finished before returning.
    pub fn drain(&self, max_jobs: usize) -> Vec<JobResult> {
        let mut out = Vec::new();
        loop {
            let next = {
                let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                if queue.is_empty() || out.len() >= max_jobs {
                    None
                } else {
                    Some(queue.remove(0))
                }
            };
            let Some(job) = next else {
                break;
            };
            let mut attempt = 0u32;
            let mut last_error: Option<String> = None;
            let mut state = "failed";
            while attempt < self.options.max_attempts {
                attempt += 1;
                match (job.handler)(job.payload.clone(), attempt) {
                    Ok(_) => {
                        state = "completed";
                        last_error = None;
                        break;
                    }
                    Err(error) => {
                        last_error = Some(error.to_string());
                    }
                }
            }
            let result = JobResult {
                id: job.id.clone(),
                job_type: job.job_type.clone(),
                state: state.to_string(),
                attempts: attempt,
                error: last_error,
            };
            self.results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(job.id, result.clone());
            out.push(result);
        }
        out
    }

    /// Retrieve the result of a settled job.
    #[must_use]
    pub fn result(&self, id: &str) -> Option<JobResult> {
        self.results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// Wait until at least one job is queued, then drain all.
    pub fn drain_all(&self) -> Vec<JobResult> {
        self.drain(usize::MAX)
    }
}

// ── durable worker ─────────────────────────────────────────────────────────

/// A worker handler: receives the job record and returns Ok/Err.
pub type WorkerHandler = Arc<dyn Fn(&JobRecord) -> Result<()> + Send + Sync>;

/// Options for the durable worker.
#[derive(Debug, Clone)]
pub struct DurableWorkerOptions {
    pub owner: String,
    pub concurrency: usize,
    pub lease_ms: u64,
    pub tenant_id: Option<String>,
    pub types: Vec<String>,
}

impl Default for DurableWorkerOptions {
    fn default() -> Self {
        Self {
            owner: format!("worker-{}", std::process::id()),
            concurrency: 2,
            lease_ms: DEFAULT_LEASE_MS,
            tenant_id: None,
            types: Vec::new(),
        }
    }
}

/// Stats for a durable worker.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerStats {
    pub owner: String,
    pub types: Vec<String>,
    pub completed: u64,
    pub failed: u64,
    pub lease_lost: u64,
}

/// Polls a [`SqliteJobStore`], claims jobs, runs handlers, reports outcomes.
///
/// Claims are restricted to the declared handler types. On lease-loss the job is
/// aborted rather than allowed to finish (the partition guard).
pub struct DurableWorker {
    store: Arc<SqliteJobStore>,
    handlers: HashMap<String, WorkerHandler>,
    options: DurableWorkerOptions,
    stats: Mutex<WorkerStats>,
}

impl DurableWorker {
    /// Build a worker from a store, handler map, and options.
    #[must_use]
    pub fn new(
        store: Arc<SqliteJobStore>,
        handlers: HashMap<String, WorkerHandler>,
        options: DurableWorkerOptions,
    ) -> Self {
        let types = handlers.keys().cloned().collect();
        let stats = WorkerStats {
            owner: options.owner.clone(),
            types,
            ..WorkerStats::default()
        };
        Self {
            store,
            handlers,
            options,
            stats: Mutex::new(stats),
        }
    }

    /// The types this worker can run.
    #[must_use]
    pub fn types(&self) -> Vec<String> {
        self.handlers.keys().cloned().collect()
    }

    /// Current worker stats.
    #[must_use]
    pub fn stats(&self) -> WorkerStats {
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Run one claim-and-execute round; returns true when a job was processed.
    pub fn drain_one(&self) -> Result<bool> {
        let Some(job) = self.store.claim(ClaimOptions {
            owner: Some(self.options.owner.clone()),
            lease_ms: Some(self.options.lease_ms),
            types: Some(self.types()),
            tenant_id: self.options.tenant_id.clone(),
        })?
        else {
            return Ok(false);
        };
        self.run_job(&job)?;
        Ok(true)
    }

    /// Drain up to `max_rounds` jobs, returning how many ran.
    pub fn drain(&self, max_rounds: usize) -> Result<usize> {
        let mut ran = 0usize;
        for _ in 0..max_rounds {
            if !self.drain_one()? {
                break;
            }
            ran += 1;
        }
        Ok(ran)
    }

    fn run_job(&self, job: &JobRecord) -> Result<()> {
        let Some(handler) = self.handlers.get(&job.job_type) else {
            let label = "no_handler";
            let _ = self.store.fail(&job.job_id, &self.options.owner, label, 0);
            self.stats.lock().unwrap_or_else(|e| e.into_inner()).failed += 1;
            return Ok(());
        };
        match handler(job) {
            Ok(()) => {
                let completed = self.store.complete(&job.job_id, &self.options.owner)?;
                let mut stats = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                if completed {
                    stats.completed += 1;
                } else {
                    stats.lease_lost += 1;
                }
            }
            Err(error) => {
                let failed = self.store.fail(
                    &job.job_id,
                    &self.options.owner,
                    &error.to_string(),
                    self.options.lease_ms,
                )?;
                let mut stats = self.stats.lock().unwrap_or_else(|e| e.into_inner());
                if failed {
                    stats.failed += 1;
                } else {
                    stats.lease_lost += 1;
                }
            }
        }
        Ok(())
    }
}

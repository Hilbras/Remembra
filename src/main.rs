//! Remembera CLI: store, search, serve (HTTP), mcp (stdio), maintain, and keys.

use std::sync::Arc;

use clap::{Parser, Subcommand};
use tracing::Level;

use remembera::config::Config;
use remembera::crypto::{self, Keyring};
use remembera::error::Result;
use remembera::model::{
    FeedbackInput, FeedbackSignal, InsightInput, InsightSource, LessonInput, ListQuery, MemoryType,
    SearchRequest, StoreInput, TrustLevel,
};
use remembera::service::MemoryService;
use remembera::store::Store;
use remembera::{http, mcp};

#[derive(Parser)]
#[command(name = "remembera", version, about = "Remembera memory system")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Store a memory.
    Store {
        /// Memory content.
        content: String,
        /// Memory type (fact, preference, decision, lesson, ...).
        #[arg(long, default_value = "fact")]
        r#type: String,
        /// Scope (global or a project id).
        #[arg(long, default_value = "global")]
        scope: String,
        /// Tenant identifier.
        #[arg(long)]
        tenant: Option<String>,
        /// Tags (comma-separated or repeated).
        #[arg(long)]
        tag: Vec<String>,
        /// Importance 0..=10.
        #[arg(long, default_value_t = 3)]
        importance: u8,
    },
    /// Search memories (hybrid keyword + vector).
    Search {
        /// Natural-language query.
        query: String,
        /// Maximum hits.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Filter by memory type.
        #[arg(long)]
        r#type: Option<String>,
        /// Filter by scope.
        #[arg(long)]
        scope: Option<String>,
        /// Filter by tenant.
        #[arg(long)]
        tenant: Option<String>,
    },
    /// List memories.
    List {
        #[arg(long)]
        r#type: Option<String>,
        #[arg(long)]
        scope: Option<String>,
        #[arg(long)]
        tenant: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        include_archived: bool,
    },
    /// Fetch one memory by id.
    Get {
        /// Memory id.
        id: String,
    },
    /// Archive a memory.
    Archive {
        /// Memory id.
        id: String,
    },
    /// Capture a lesson learned from a failure or correction.
    Lesson {
        /// Lesson content.
        content: String,
        /// What produced it (agent_failure, user_correction, ...).
        #[arg(long, default_value = "agent_failure")]
        source: String,
        /// Optional tag (repeatable).
        #[arg(long)]
        tag: Vec<String>,
        /// Related memory ids.
        #[arg(long)]
        related: Vec<String>,
    },
    /// Record a feedback signal for a memory.
    Feedback {
        /// Memory id.
        id: String,
        /// useful | harmful | neutral.
        #[arg(long, default_value = "useful")]
        signal: String,
    },
    /// Detect recurring behavioral patterns.
    Patterns,
    /// Publish a cross-user insight.
    Insight {
        /// The claim.
        claim: String,
        /// Source tenant ids.
        #[arg(long = "from")]
        sources: Vec<String>,
    },
    /// List insights.
    Insights,
    /// Run trust recalibration, pattern mining, and lifecycle archival.
    Maintain,
    /// Update a memory's content or fields.
    Update {
        /// Memory id.
        id: String,
        /// New content.
        #[arg(long)]
        content: Option<String>,
        /// New scope.
        #[arg(long)]
        scope: Option<String>,
        /// New trust level.
        #[arg(long)]
        trust: Option<String>,
    },
    /// Permanently delete a memory.
    Forget {
        /// Memory id.
        id: String,
    },
    /// Revive an archived memory.
    Revive {
        /// Memory id.
        id: String,
    },
    /// Show a memory's version history.
    History {
        /// Memory id.
        id: String,
    },
    /// Read the audit log.
    Audit {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Print the quality report.
    Quality,
    /// Detect duplicates, contradictions, and fragments.
    Consolidate,
    /// Assemble a token-bounded context for a query.
    Context {
        /// Query text (optional; lists memories when omitted).
        query: Option<String>,
        #[arg(long, default_value_t = 4000)]
        max_tokens: usize,
        #[arg(long)]
        scope: Option<String>,
    },
    /// Export a snapshot to stdout (or a file).
    Export {
        /// Output file (stdout when omitted).
        #[arg(long)]
        out: Option<String>,
    },
    /// Import a snapshot from a file.
    Import {
        /// Snapshot JSON file.
        file: String,
    },
    /// Digest a transcript into memories.
    Digest {
        /// Transcript text.
        transcript: String,
        #[arg(long)]
        scope: Option<String>,
    },
    /// Compress fragmented memories.
    Compress {
        #[arg(long)]
        scope: Option<String>,
        #[arg(long = "type")]
        memory_type: Option<String>,
    },
    /// Run the durable job worker (claims jobs from the ledger).
    Worker {
        /// Exit after draining this many jobs (0 = run until interrupted).
        #[arg(long, default_value_t = 0)]
        max_jobs: usize,
    },
    /// Run the scheduler role (enqueue periodic maintenance).
    Scheduler,
    /// Evaluate retrieval quality against a query set (JSON file or stdin).
    Eval {
        /// Path to a JSON file with an array of {id, text, relevantIds} queries.
        file: String,
        /// K to evaluate at.
        #[arg(long, default_value_t = 10)]
        k: usize,
    },
    /// Serve the HTTP API.
    Serve,
    /// Serve MCP over stdio.
    Mcp,
    /// Generate a new master key (add it to REMEMBRA_MASTER_KEYS).
    Keygen,
    /// Print the resolved configuration.
    Config,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(Level::INFO)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let config = Config::from_env();
    if let Err(message) = config.validate() {
        eprintln!("configuration error: {message}");
        std::process::exit(2);
    }

    if matches!(cli.command, Command::Keygen) {
        println!("{}", crypto::generate_master_key());
        return Ok(());
    }

    if matches!(cli.command, Command::Config) {
        println!("db_path: {}", config.db_path.display());
        println!("http_addr: {}", config.http_addr);
        println!("encrypt_at_rest: {}", config.encrypt_at_rest);
        println!(
            "api_key: {}",
            if config.api_key.is_some() {
                "set"
            } else {
                "unset"
            }
        );
        println!(
            "tenant: {}",
            config.default_tenant.as_deref().unwrap_or("(none)")
        );
        return Ok(());
    }

    let keyring = build_keyring(&config, matches!(cli.command, Command::Mcp))?;
    let store = Store::open(&config.db_path, keyring, config.embedding_dims)?;
    let service = Arc::new(MemoryService::new(store, &config));

    match cli.command {
        Command::Store {
            content,
            r#type,
            scope,
            tenant,
            tag,
            importance,
        } => {
            let type_name = r#type;
            let memory_type = MemoryType::parse(&type_name).ok_or_else(|| {
                remembera::RememberaError::InvalidInput(format!("unknown type {type_name}"))
            })?;
            let tags = expand_tags(tag);
            let memory = service.store_memory(StoreInput {
                memory_type,
                content,
                scope: Some(scope),
                tenant,
                tags,
                importance: Some(importance),
                confidence: None,
                trust: None,
                retention: None,
                sensitivity: None,
                provenance: None,
                lesson_source: None,
                pattern_valid_until: None,
                valid_until: None,
                related: Vec::new(),
                ..Default::default()
            })?;
            println!("{}", serde_json::to_string_pretty(&memory)?);
        }
        Command::Search {
            query,
            limit,
            r#type,
            scope,
            tenant,
        } => {
            let memory_type = r#type
                .as_deref()
                .map(|t| {
                    MemoryType::parse(t).ok_or_else(|| {
                        remembera::RememberaError::InvalidInput(format!("unknown type {t}"))
                    })
                })
                .transpose()?;
            let hits = service.search(&SearchRequest {
                query,
                limit: Some(limit),
                memory_type,
                types: Vec::new(),
                tags: Vec::new(),
                scope,
                tenant,
                trust_min: None,
                include_archived: false,
            })?;
            println!("{}", serde_json::to_string_pretty(&hits)?);
        }
        Command::List {
            r#type,
            scope,
            tenant,
            limit,
            include_archived,
        } => {
            let memory_type = r#type
                .as_deref()
                .map(|t| {
                    MemoryType::parse(t).ok_or_else(|| {
                        remembera::RememberaError::InvalidInput(format!("unknown type {t}"))
                    })
                })
                .transpose()?;
            let memories = service.list(&ListQuery {
                memory_type,
                scope,
                tenant,
                tag: None,
                trust_min: None,
                include_archived,
                limit: Some(limit),
            })?;
            println!("{}", serde_json::to_string_pretty(&memories)?);
        }
        Command::Get { id } => {
            let memory = service
                .get(&id)?
                .ok_or_else(|| remembera::RememberaError::NotFound(id.clone()))?;
            println!("{}", serde_json::to_string_pretty(&memory)?);
        }
        Command::Archive { id } => {
            let memory = service
                .archive(&id)?
                .ok_or_else(|| remembera::RememberaError::NotFound(id.clone()))?;
            println!("archived {}", memory.id);
        }
        Command::Lesson {
            content,
            source,
            tag,
            related,
        } => {
            let lesson_source =
                remembera::model::LessonSource::parse(&source).ok_or_else(|| {
                    remembera::RememberaError::InvalidInput(format!(
                        "unknown lesson source {source}"
                    ))
                })?;
            let memory = service.capture_lesson(&LessonInput {
                content,
                lesson_source,
                scope: None,
                tenant: None,
                tags: expand_tags(tag),
                importance: None,
                confidence: None,
                related,
                provenance: None,
            })?;
            println!("{}", serde_json::to_string_pretty(&memory)?);
        }
        Command::Feedback { id, signal } => {
            let signal = FeedbackSignal::parse(&signal).ok_or_else(|| {
                remembera::RememberaError::InvalidInput(format!("unknown signal {signal}"))
            })?;
            service.record_feedback(&FeedbackInput {
                memory_id: id.clone(),
                signal,
                context: None,
                user_id: None,
            })?;
            println!("feedback recorded for {id}");
        }
        Command::Patterns => {
            let patterns = service.detect_patterns()?;
            println!("{}", serde_json::to_string_pretty(&patterns)?);
        }
        Command::Insight { claim, sources } => {
            let insight = service.publish_insight(&InsightInput {
                claim,
                sources: sources
                    .into_iter()
                    .map(|tenant_id| InsightSource {
                        tenant_id,
                        evidence_id: None,
                    })
                    .collect(),
                tags: Vec::new(),
                confidence: None,
            })?;
            println!("{}", serde_json::to_string_pretty(&insight)?);
        }
        Command::Insights => {
            let insights = service.list_insights()?;
            println!("{}", serde_json::to_string_pretty(&insights)?);
        }
        Command::Maintain => {
            let outcome = service.maintain()?;
            println!("{}", serde_json::to_string_pretty(&outcome)?);
        }
        Command::Update {
            id,
            content,
            scope,
            trust,
        } => {
            let trust = trust
                .as_deref()
                .map(|t| {
                    remembera::model::TrustLevel::parse(t).ok_or_else(|| {
                        remembera::RememberaError::InvalidInput(format!("unknown trust level {t}"))
                    })
                })
                .transpose()?;
            let memory = service.update(
                &id,
                remembera::model::UpdateInput {
                    content,
                    scope,
                    trust,
                    ..Default::default()
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&memory)?);
        }
        Command::Forget { id } => {
            let deleted = service.forget(&id)?;
            println!("{}", if deleted { "deleted" } else { "not found" });
        }
        Command::Revive { id } => {
            let memory = service.revive(&id)?;
            println!("{}", serde_json::to_string_pretty(&memory)?);
        }
        Command::History { id } => {
            let response = service.history(&id, None)?;
            println!("{}", serde_json::to_string_pretty(&response)?);
        }
        Command::Audit { limit } => {
            let events = service.audit(limit, None)?;
            println!("{}", serde_json::to_string_pretty(&events)?);
        }
        Command::Quality => {
            let report = service.quality()?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Consolidate => {
            let findings =
                service.consolidate(remembera::consolidation::ConsolidationOptions::default())?;
            println!("{}", serde_json::to_string_pretty(&findings)?);
        }
        Command::Context {
            query,
            max_tokens,
            scope,
        } => {
            let request = remembera::context::ContextRequest {
                query: query.unwrap_or_default(),
                scope,
                max_tokens,
                ..remembera::context::ContextRequest::default()
            };
            let selection = service.context(&request)?;
            println!("{}", selection.context);
        }
        Command::Export { out } => {
            let snapshot = service.export_snapshot()?;
            let json = serde_json::to_string_pretty(&snapshot)?;
            match out {
                Some(path) => {
                    std::fs::write(&path, json)?;
                    println!("exported {} memories to {path}", snapshot.memories.len());
                }
                None => println!("{json}"),
            }
        }
        Command::Import { file } => {
            let raw = std::fs::read_to_string(&file)?;
            let value: serde_json::Value = serde_json::from_str(&raw)?;
            let (imported, skipped) = service.import_snapshot(&value)?;
            println!("imported {imported} memories, skipped {skipped}");
        }
        Command::Digest { transcript, scope } => {
            let adapter = remembera::provider::resolve_llm_adapter(
                &config.llm_provider,
                config.llm_model.as_deref(),
            );
            let runtime = tokio::runtime::Runtime::new()?;
            let result = runtime.block_on(service.digest_with_provider(
                &transcript,
                scope.as_deref(),
                adapter.as_ref(),
            ))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Compress { scope, memory_type } => {
            let kind = memory_type
                .as_deref()
                .map(|t| {
                    MemoryType::parse(t).ok_or_else(|| {
                        remembera::RememberaError::InvalidInput(format!("unknown type {t}"))
                    })
                })
                .transpose()?;
            let adapter = remembera::provider::resolve_llm_adapter(
                &config.llm_provider,
                config.llm_model.as_deref(),
            );
            let runtime = tokio::runtime::Runtime::new()?;
            let result = runtime.block_on(service.compress_with_provider(
                &[],
                scope.as_deref(),
                kind,
                adapter.as_ref(),
            ))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Worker { max_jobs } => {
            let path = config.db_path.with_extension("jobs.db");
            let store = Arc::new(remembera::jobs::SqliteJobStore::open(&path)?);
            let mut handlers: std::collections::HashMap<String, remembera::jobs::WorkerHandler> =
                std::collections::HashMap::new();
            let svc = service.clone();
            handlers.insert(
                "maintenance".to_string(),
                Arc::new(move |_job: &remembera::jobs::JobRecord| svc.maintain().map(|_| ()))
                    as remembera::jobs::WorkerHandler,
            );
            let worker = remembera::jobs::DurableWorker::new(
                store,
                handlers,
                remembera::jobs::DurableWorkerOptions::default(),
            );
            let ran = if max_jobs == 0 {
                worker.drain(1_000)?
            } else {
                worker.drain(max_jobs)?
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ran": ran,
                    "stats": worker.stats(),
                }))?
            );
        }
        Command::Scheduler => {
            let path = config.db_path.with_extension("jobs.db");
            let store = remembera::jobs::SqliteJobStore::open(&path)?;
            let id = store.enqueue(remembera::jobs::EnqueueInput {
                job_type: "maintenance".to_string(),
                payload: serde_json::json!({}),
                tenant_id: None,
                max_attempts: None,
                run_after_ms: None,
                job_id: None,
            })?;
            println!("enqueued maintenance job {id}");
        }
        Command::Eval { file, k } => {
            let raw = std::fs::read_to_string(&file)?;
            let queries: Vec<remembera::eval::EvalQuery> = serde_json::from_str(&raw)?;
            let report = remembera::eval::evaluate(
                &service,
                &queries,
                &remembera::eval::EvaluateOptions { k },
            );
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Serve => {
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async {
                let listener = tokio::net::TcpListener::bind(&config.http_addr).await?;
                tracing::info!(addr = %config.http_addr, "remembera HTTP API listening");
                let router = http::router(service.clone(), &config);
                axum::serve(listener, router)
                    .with_graceful_shutdown(async {
                        let _ = tokio::signal::ctrl_c().await;
                    })
                    .await?;
                Ok::<(), remembera::RememberaError>(())
            })?;
        }
        Command::Mcp => {
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async {
                mcp::serve_stdio(service)
                    .await
                    .map_err(|e| remembera::RememberaError::InvalidInput(e.to_string()))
            })?;
        }
        Command::Keygen | Command::Config => {}
    }
    Ok(())
}

fn build_keyring(config: &Config, _is_mcp: bool) -> Result<Option<Keyring>> {
    if !config.encrypt_at_rest && config.master_keys.is_none() {
        return Ok(None);
    }
    let Some(json) = config.master_keys.as_deref() else {
        return Err(remembera::RememberaError::Crypto(
            "REMEMBRA_ENCRYPT_AT_REST is set but REMEMBRA_MASTER_KEYS is missing".to_string(),
        ));
    };
    let active = config.active_key_id.as_deref().ok_or_else(|| {
        remembera::RememberaError::Crypto("REMEMBRA_ACTIVE_KEY_ID is required".to_string())
    })?;
    Ok(Some(Keyring::parse(json, active)?))
}

fn expand_tags(tags: Vec<String>) -> Vec<String> {
    tags.into_iter()
        .flat_map(|tag| {
            tag.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[allow(dead_code)]
fn parse_trust(value: &str) -> Option<TrustLevel> {
    TrustLevel::parse(value)
}

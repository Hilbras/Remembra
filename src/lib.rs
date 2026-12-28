//! Remembera — a fast, secure, two-tier memory system for AI assistants.

pub mod config;
pub mod consolidation;
pub mod context;
pub mod crypto;
pub mod diff;
pub mod error;
pub mod eval;
pub mod health;
pub mod http;
pub mod idempotency;
pub mod jobs;
pub mod lifecycle;
pub mod mcp;
pub mod model;
pub mod policy;
pub mod process_roles;
pub mod provider;
pub mod rate_limit;
pub mod recovery_state;
pub mod retrieval;
pub mod security;
pub mod service;
pub mod shared_state;
pub mod snapshot;
pub mod store;
pub mod tenant;
pub mod tenant_directory;
pub mod ui;
pub mod webhooks;

pub use config::Config;
pub use crypto::{Keyring, Purpose, generate_master_key, open, seal};
pub use error::{RememberaError, Result};
pub use model::*;
pub use service::MemoryService;
pub use store::Store;

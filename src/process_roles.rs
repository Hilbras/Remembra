//! Process roles (ported from Remembra process-roles.ts).
//!
//! One process can do everything (the default `all`). Roles exist so a
//! deployment can split duties: `server` serves HTTP, `worker` runs the durable
//! worker, `scheduler` enqueues periodic jobs. A role asked to do a duty it does
//! not hold is a startup error rather than a silently ignored flag.

use serde::{Deserialize, Serialize};

use crate::error::{RememberaError, Result};

/// Process roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProcessRole {
    #[default]
    All,
    Server,
    Worker,
    Scheduler,
}

/// Duties a role holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Duties {
    /// Bind an HTTP listener and drain webhooks.
    pub http: bool,
    /// Run a durable worker polling the job ledger.
    pub worker: bool,
    /// Enqueue periodic jobs onto the ledger.
    pub scheduler: bool,
}

impl ProcessRole {
    /// Map a CLI subcommand to a role.
    #[must_use]
    pub fn from_command(command: &str) -> Option<Self> {
        match command {
            "serve" => Some(Self::Server),
            "worker" => Some(Self::Worker),
            "scheduler" => Some(Self::Scheduler),
            _ => None,
        }
    }

    /// The duties this role holds.
    #[must_use]
    pub const fn duties(self) -> Duties {
        match self {
            Self::All => Duties {
                http: true,
                worker: true,
                scheduler: true,
            },
            Self::Server => Duties {
                http: true,
                worker: false,
                scheduler: false,
            },
            Self::Worker => Duties {
                http: false,
                worker: true,
                scheduler: false,
            },
            Self::Scheduler => Duties {
                http: false,
                worker: false,
                scheduler: true,
            },
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Server => "server",
            Self::Worker => "worker",
            Self::Scheduler => "scheduler",
        }
    }
}

/// Reject flags a role cannot use.
pub fn assert_duties(role: ProcessRole, args: &[String]) -> Result<()> {
    let duties = role.duties();
    if !duties.http
        && args
            .iter()
            .any(|a| a == "--http" || a == "--addr" || a == "--port")
    {
        return Err(RememberaError::InvalidInput(format!(
            "the {} role has no HTTP surface and does not accept --http/--addr/--port",
            role.as_str()
        )));
    }
    if !duties.worker && args.iter().any(|a| a == "--worker") {
        return Err(RememberaError::InvalidInput(format!(
            "the {} role does not run the durable worker and does not accept --worker",
            role.as_str()
        )));
    }
    if !duties.scheduler && args.iter().any(|a| a == "--scheduler") {
        return Err(RememberaError::InvalidInput(format!(
            "the {} role does not run the scheduler and does not accept --scheduler",
            role.as_str()
        )));
    }
    Ok(())
}

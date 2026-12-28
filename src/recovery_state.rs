//! Recovery state machine (ported from Remembra recovery-state.ts).
//!
//! Deterministic readiness transitions: an ordinary probe may establish initial
//! readiness or preserve an existing state, but only an explicit verification
//! event may clear `Failed` / `ReadOnly`.

use serde::{Deserialize, Serialize};

/// Recovery states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryState {
    Healthy,
    Degraded,
    Recovering,
    Failed,
    ReadOnly,
}

/// Recovery events that drive transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryEvent {
    Ready,
    Verified,
    Degraded,
    StorageError,
    RecoveryStarted,
    ReadOnly,
    Failed,
}

/// Compute the next state for an event.
#[must_use]
pub fn transition_recovery_state(current: RecoveryState, event: RecoveryEvent) -> RecoveryState {
    match event {
        RecoveryEvent::Ready => match current {
            RecoveryState::Recovering => RecoveryState::Healthy,
            other => other,
        },
        RecoveryEvent::Verified => RecoveryState::Healthy,
        RecoveryEvent::Degraded | RecoveryEvent::StorageError => match current {
            RecoveryState::Failed | RecoveryState::ReadOnly => current,
            _ => RecoveryState::Degraded,
        },
        RecoveryEvent::RecoveryStarted => RecoveryState::Recovering,
        RecoveryEvent::ReadOnly => RecoveryState::ReadOnly,
        RecoveryEvent::Failed => RecoveryState::Failed,
    }
}

/// Classify a storage probe into a recovery state.
#[must_use]
pub fn recovery_state_for_storage(ok: bool, read_only: bool, recovering: bool) -> RecoveryState {
    if recovering {
        RecoveryState::Recovering
    } else if read_only {
        RecoveryState::ReadOnly
    } else if ok {
        RecoveryState::Healthy
    } else {
        RecoveryState::Failed
    }
}

/// Whether the current state permits reads.
#[must_use]
pub fn state_allows_reads(state: RecoveryState) -> bool {
    !matches!(state, RecoveryState::Failed)
}

/// Whether the current state permits writes.
#[must_use]
pub fn state_allows_writes(state: RecoveryState) -> bool {
    matches!(
        state,
        RecoveryState::Healthy | RecoveryState::Degraded | RecoveryState::Recovering
    )
}

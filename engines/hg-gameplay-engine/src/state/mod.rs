//! Gameplay lifecycle state machine and deterministic simulation snapshots.

use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};

/// Explicit lifecycle states for the HG Gameplay Engine.
///
/// Primary happy path:
/// `Uninitialized → Initializing → Ready → Running ⇄ Paused → Stopping → Stopped`
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameplayState {
    /// Engine constructed but not yet initialized.
    #[default]
    Uninitialized,
    /// Validating rules and initializing registered gameplay systems in dependency order.
    Initializing,
    /// Systems initialized; ready to start simulation.
    Ready,
    /// Actively ticking gameplay simulation.
    Running,
    /// Simulation paused; state preserved and ticks skipped.
    Paused,
    /// Shutting down gameplay systems in reverse dependency order.
    Stopping,
    /// Cleanly stopped with zero active workers or pending queues.
    Stopped,
    /// Explicit error state reached if initialization fails.
    Failed,
}

impl GameplayState {
    /// Returns `true` if transitioning from `self` to `next` is valid.
    pub const fn can_transition_to(self, next: Self) -> bool {
        use GameplayState::*;
        matches!(
            (self, next),
            (Uninitialized, Initializing | Stopped)
                | (Initializing, Ready | Failed | Stopping)
                | (Ready, Running | Paused | Stopping)
                | (Running, Paused | Stopping)
                | (Paused, Running | Stopping)
                | (Stopping, Stopped)
                | (Failed, Stopping | Stopped | Initializing)
                | (Stopped, Initializing)
        )
    }

    /// Validates and returns `next` or [`GameplayError::InvalidTransition`].
    pub fn transition(self, next: Self) -> GameplayResult<Self> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(GameplayError::InvalidTransition {
                from: self,
                to: next,
            })
        }
    }
}

/// Monotonic authoritative simulation state version counter.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct GameStateVersion(pub u64);

impl GameStateVersion {
    /// Advances the state version monotonically.
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Lightweight deterministic summary snapshot of top-level gameplay state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameplaySnapshot {
    /// Current lifecycle state.
    pub state: GameplayState,
    /// Monotonic simulation tick index (independent from wall-clock presentation time).
    pub simulation_tick: u64,
    /// Authoritative state version incremented on validated mutations.
    pub state_version: GameStateVersion,
    /// Active registered gameplay system count.
    pub active_systems: usize,
    /// Registered player count.
    pub player_count: usize,
    /// Managed inventory count.
    pub inventory_count: usize,
    /// Active game rules version.
    pub rules_version: u32,
}

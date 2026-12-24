//! Explicit deterministic lifecycle state machine for HG Networking Engine.

use serde::{Deserialize, Serialize};

use crate::error::{NetworkError, NetworkResult};

/// Validated lifecycle state of the HG Networking Engine subsystem/runtime.
///
/// Transition path:
/// `Uninitialized → Initializing → Running → Draining → Stopped`
/// (with explicit recovery `Stopped → Initializing` permitted for clean restarts).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkState {
    /// Constructed, no sockets or tasks started.
    #[default]
    Uninitialized,
    /// Validating configuration and binding transports.
    Initializing,
    /// Active and accepting/exchanging packets.
    Running,
    /// No new connections accepted; draining in-flight outbound work and closing peers.
    Draining,
    /// All sockets closed and background tasks joined.
    Stopped,
}

/// Manages validated state transitions for [`NetworkState`].
#[derive(Debug, Default, Clone)]
pub struct NetworkLifecycle {
    state: NetworkState,
    transitions: u64,
}

impl NetworkLifecycle {
    /// Creates a new lifecycle controller starting in [`NetworkState::Uninitialized`].
    pub const fn new() -> Self {
        Self {
            state: NetworkState::Uninitialized,
            transitions: 0,
        }
    }

    /// Returns the current lifecycle state.
    pub const fn state(&self) -> NetworkState {
        self.state
    }

    /// Total successful state transitions executed.
    pub const fn transition_count(&self) -> u64 {
        self.transitions
    }

    /// Returns `true` when packets may be exchanged.
    pub const fn is_running(&self) -> bool {
        matches!(self.state, NetworkState::Running)
    }

    /// Attempts a validated transition to `next`.
    pub fn transition_to(&mut self, next: NetworkState) -> NetworkResult<()> {
        let valid = matches!(
            (self.state, next),
            (NetworkState::Uninitialized, NetworkState::Initializing)
                | (NetworkState::Initializing, NetworkState::Running)
                | (NetworkState::Initializing, NetworkState::Stopped)
                | (NetworkState::Running, NetworkState::Draining)
                | (NetworkState::Running, NetworkState::Stopped)
                | (NetworkState::Draining, NetworkState::Stopped)
                | (NetworkState::Stopped, NetworkState::Initializing)
        );
        if !valid {
            return Err(NetworkError::InvalidTransition {
                from: self.state,
                to: next,
            });
        }
        self.state = next;
        self.transitions = self.transitions.saturating_add(1);
        Ok(())
    }

    /// Moves idempotently to [`NetworkState::Stopped`] from any state.
    pub fn force_stopped(&mut self) {
        if self.state != NetworkState::Stopped {
            self.state = NetworkState::Stopped;
            self.transitions = self.transitions.saturating_add(1);
        }
    }
}

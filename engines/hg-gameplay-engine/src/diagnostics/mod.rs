//! Redacted `hg.gameplay.*` diagnostics snapshots.

use serde::{Deserialize, Serialize};

use crate::state::{GameStateVersion, GameplayState};
use crate::systems::SystemDiagnosticEntry;

/// Engine-wide redacted diagnostic snapshot exported under `hg.gameplay.*`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameplayDiagnosticsSnapshot {
    /// Current lifecycle state.
    pub state: GameplayState,
    /// Monotonic simulation tick.
    pub simulation_tick: u64,
    /// Authoritative state version.
    pub state_version: GameStateVersion,
    /// Active enabled gameplay systems.
    pub active_systems: usize,
    /// Last tick duration in microseconds (best-effort OS timing).
    pub last_tick_duration_us: u64,
    /// Total completed interaction requests.
    pub interaction_requests_completed: u64,
    /// Total rejected interaction requests.
    pub interaction_requests_rejected: u64,
    /// Total rejected remote/player commands.
    pub rejected_commands: u64,
    /// Total inventory transaction failures.
    pub inventory_tx_failures: u64,
    /// Total script callback failures isolated.
    pub script_callback_failures: u64,
    /// Total save/load failures.
    pub save_load_failures: u64,
    /// Current bounded gameplay event queue depth.
    pub event_queue_depth: usize,
    /// Per-system redacted timing and error entries.
    pub systems: Vec<SystemDiagnosticEntry>,
}

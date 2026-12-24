//! Secret-redacted diagnostics and `hg.script.*` observability snapshots.
//!
//! Never exposes credentials, private configuration values, script-private storage payloads,
//! or absolute filesystem paths. Memory values are explicitly labeled as **logical estimates**
//! rather than OS-enforced RSS measurements.

use serde::{Deserialize, Serialize};

use crate::manifest::ScriptRuntimeKind;
use crate::script::{
    ScriptId, ScriptLifecycleEvent, ScriptLifecycleState, ScriptOwner, ScriptVersion,
};

/// Redacted status snapshot for a single script instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptStatusSnapshot {
    /// Script identifier.
    pub id: ScriptId,
    /// Exact version.
    pub version: ScriptVersion,
    /// Ownership binding (`standalone` or parent `mod`).
    pub owner: ScriptOwner,
    /// Execution backend kind.
    pub runtime: ScriptRuntimeKind,
    /// Current lifecycle state.
    pub state: ScriptLifecycleState,
    /// Cumulative fuel consumed by this script.
    pub fuel_consumed: u64,
    /// Logical linear-memory estimate in bytes (not OS-enforced RSS).
    pub logical_memory_bytes_estimate: u64,
    /// Isolated trap/error count.
    pub trap_count: u64,
    /// Capability denial count recorded at host boundary.
    pub capability_denials: u64,
    /// Total tasks executed by scheduler.
    pub tasks_executed: u64,
    /// Cumulative execution duration in microseconds (best-effort OS timing).
    pub total_duration_us: u64,
    /// Times execution fuel budget was exceeded.
    pub budget_exceeded_count: u64,
    /// Active event subscriptions owned by this script.
    pub event_subscriptions: usize,
    /// Redacted last error summary (if any).
    pub last_error: Option<String>,
}

/// Engine-wide redacted diagnostic snapshot exported under `hg.script.*`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDiagnosticsSnapshot {
    /// Total loaded/registered scripts (excluding `Unloaded` after removal).
    pub loaded_scripts: usize,
    /// Total currently `Active` scripts.
    pub active_scripts: usize,
    /// Total `Suspended` scripts.
    pub suspended_scripts: usize,
    /// Total `Failed` scripts.
    pub failed_scripts: usize,
    /// Total fuel consumed across all scripts.
    pub total_fuel_consumed: u64,
    /// Aggregate logical linear-memory estimate in bytes (not OS RSS).
    pub total_logical_memory_bytes_estimate: u64,
    /// Total cumulative execution duration in microseconds.
    pub total_execution_duration_us: u64,
    /// Current bounded scheduler task queue depth.
    pub scheduler_queue_depth: usize,
    /// Current bounded event bridge queue depth.
    pub event_queue_depth: usize,
    /// Total events dispatched across all scripts.
    pub event_dispatch_count: u64,
    /// Total successful hot reloads.
    pub reload_success_count: u64,
    /// Total failed hot reloads.
    pub reload_failure_count: u64,
    /// Total capability denials enforced across all scripts.
    pub capability_denial_count: u64,
    /// Per-script redacted snapshots in deterministic ID order.
    pub scripts: Vec<ScriptStatusSnapshot>,
    /// Bounded recent lifecycle transitions.
    pub recent_lifecycle_events: Vec<ScriptLifecycleEvent>,
}

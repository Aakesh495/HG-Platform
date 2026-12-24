//! Secret-redacted diagnostics, rate-limited log sanitization, and `hg.mod.*` metrics.

use serde::{Deserialize, Serialize};

use crate::identity::{ModId, ModVersion};
use crate::lifecycle::{ModLifecycleEvent, ModState};
use crate::manifest::ModRuntimeKind;

/// Strips control characters and truncates untrusted mod log strings to prevent log injection.
pub fn sanitize_mod_log(input: &str, max_len: usize) -> String {
    input
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(max_len)
        .collect()
}

/// Redacted per-mod diagnostic status (never contains absolute paths, tokens, or secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModStatusSnapshot {
    /// Mod identifier.
    pub id: ModId,
    /// Mod version.
    pub version: ModVersion,
    /// Runtime backend.
    pub runtime: ModRuntimeKind,
    /// Current lifecycle state.
    pub state: ModState,
    /// Cumulative load duration in microseconds.
    pub load_duration_us: u64,
    /// Memory footprint estimate in bytes.
    pub memory_bytes: u64,
    /// Cumulative WASM fuel consumed.
    pub fuel_consumed: u64,
    /// Isolated trap/error count.
    pub trap_count: u64,
    /// Owned resource registration count.
    pub owned_resources: usize,
    /// Owned active event subscription count.
    pub event_subscriptions: usize,
    /// Optional sanitized last error summary.
    pub last_error: Option<String>,
}

/// Engine-wide redacted diagnostic snapshot suitable for `hg-native-bin` / telemetry.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEngineDiagnosticsSnapshot {
    /// Total discovered mods.
    pub discovered_mods: usize,
    /// Total installed/tracked mods.
    pub installed_mods: usize,
    /// Total currently active mods.
    pub active_mods: usize,
    /// Total failed mods.
    pub failed_mods: usize,
    /// Total malformed/rejected packages isolated during discovery.
    pub discovery_failures: usize,
    /// Last dependency resolution duration in microseconds.
    pub dependency_resolution_us: u64,
    /// Total load time of last load batch in microseconds.
    pub last_load_duration_us: u64,
    /// Total WASM fuel consumed across all mods.
    pub total_fuel_consumed: u64,
    /// Total estimated memory usage across active runtimes.
    pub total_memory_bytes: u64,
    /// Bounded event queue depth.
    pub event_queue_depth: usize,
    /// Total registered mod-owned resources.
    pub total_resource_registrations: usize,
    /// Per-mod status snapshots in deterministic ID order.
    pub mods: Vec<ModStatusSnapshot>,
    /// Recent bounded lifecycle transitions.
    pub recent_lifecycle_events: Vec<ModLifecycleEvent>,
}

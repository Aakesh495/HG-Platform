//! Structured diagnostics and observability for the HG Entity Engine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::entity::EntityWorldId;

/// Per-system timing summary exported inside [`EntityDiagnosticsSnapshot`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntitySystemTimingSnapshot {
    /// Stable system identifier.
    pub system_id: String,
    /// Whether the system is currently enabled.
    pub enabled: bool,
    /// Total executions observed.
    pub run_count: u64,
    /// Most recent execution duration in microseconds.
    pub last_duration_us: u64,
    /// Maximum execution duration observed in microseconds.
    pub max_duration_us: u64,
}

/// Serializable diagnostics snapshot for an HG Entity Engine world.
///
/// Contains only bounded structural counters and timings — never private paths,
/// credentials, or sensitive runtime state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityDiagnosticsSnapshot {
    /// World identifier.
    pub world_id: EntityWorldId,
    /// Whether the world is currently open/active.
    pub world_active: bool,
    /// Total entities allocated over the world's lifetime.
    pub total_created: u64,
    /// Currently active entities.
    pub active_entities: usize,
    /// Currently created (not yet activated) entities.
    pub created_entities: usize,
    /// Entities queued for deferred destruction.
    pub pending_destroy_entities: usize,
    /// Total entities destroyed over the world's lifetime.
    pub destroyed_entities: u64,
    /// Total times destroyed slot identifiers were recycled.
    pub recycled_ids: u64,
    /// Slots permanently retired after reaching `u32::MAX` generation.
    pub retired_slots: usize,
    /// Number of registered component types.
    pub registered_components: usize,
    /// Component counts keyed by type name (deterministic order).
    pub component_counts: BTreeMap<String, usize>,
    /// Total dense component storage capacity across all columns.
    pub storage_capacity: usize,
    /// Estimated heap bytes held by allocator and component storages.
    pub estimated_storage_bytes: u64,
    /// Total queries executed.
    pub query_count: u64,
    /// Last query duration in microseconds.
    pub last_query_us: u64,
    /// Number of registered systems.
    pub system_count: usize,
    /// Last full scheduler tick duration in microseconds.
    pub last_tick_us: u64,
    /// Per-system timing snapshots.
    pub system_timings: Vec<EntitySystemTimingSnapshot>,
}

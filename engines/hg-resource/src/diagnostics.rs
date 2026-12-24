//! Structured diagnostics snapshot for the HG Resource Engine.

use serde::{Deserialize, Serialize};

/// Serializable diagnostics snapshot covering registry, cache, loader, and dependency state.
///
/// Contains only bounded counts, byte totals, and timings — never private filesystem paths,
/// secrets, or user data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceDiagnosticsSnapshot {
    /// Whether the resource engine is active.
    pub active: bool,
    /// Total registered asset metadata entries.
    pub total_resources: usize,
    /// Currently loaded asset payloads in CPU memory.
    pub loaded_resources: usize,
    /// Background loads currently queued or in flight.
    pub pending_resources: usize,
    /// Registered assets whose most recent load failed with no fallback payload.
    pub failed_resources: usize,
    /// Total CPU bytes accounted inside the cache.
    pub cached_bytes: u64,
    /// Total pinned (non-evictable) CPU bytes.
    pub pinned_bytes: u64,
    /// Configured CPU cache byte budget.
    pub budget_bytes: u64,
    /// Total cache lookup hits.
    pub cache_hits: u64,
    /// Total cache lookup misses.
    pub cache_misses: u64,
    /// Hit ratio in `[0.0, 1.0]`.
    pub cache_hit_ratio: f64,
    /// Total entries evicted to satisfy memory budget.
    pub eviction_count: u64,
    /// Total successful load/commit operations.
    pub total_loads: u64,
    /// Total failed load/decode attempts.
    pub failed_loads: u64,
    /// Total successful hot reloads.
    pub reload_count: u64,
    /// Total dependency validation / cycle / depth failures.
    pub dependency_failures: u64,
    /// Duration of most recent disk read in microseconds.
    pub last_load_us: u64,
    /// Duration of most recent decode/import in microseconds.
    pub last_decode_us: u64,
}

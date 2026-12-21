//! Unified engine diagnostics reusing `hg-performance` primitives.
//!
//! Implements the design in `docs/architecture/phase-2/ENGINE_DIAGNOSTICS.md`:
//! - Owns an instance-local [`hg_performance::Registry`] (no global singleton).
//! - Uses [`RollingTiming`] wrapping [`hg_performance::TimingRecorder`] (with
//!   additive `reset()` support) for long-running sessions.
//! - Uses [`hg_performance::SlowRing`] (allocating a [`SlowRecord`] only when
//!   `wall_ms > threshold_ms`).
//! - Maintains a bounded error ring (`VecDeque<ErrorRecord>`).
//! - Never owns a global `tracing_subscriber` and never touches the filesystem.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use hg_performance::{
    CounterSnapshot, Registry, SlowRecord, SlowRing, SlowSpan, TimingRecorder, TimingSummary,
};
use serde::{Deserialize, Serialize};

use crate::engine_loop::FrameStats;
use crate::events::EventBusStats;
use crate::lifecycle::{EngineState, LifecycleEvent};
use crate::memory::MemoryBudgetReport;
use crate::resources::ResourceStoreStats;
use crate::worker_pool::WorkerPoolStats;

/// Default threshold above which a frame or tick is recorded into [`SlowRing`] (ms).
pub const DEFAULT_SLOW_THRESHOLD_MS: f32 = 16.67;
/// Default maximum number of retained [`ErrorRecord`] entries.
pub const DEFAULT_ERROR_RING_CAPACITY: usize = 64;
/// Maximum number of recent slow records embedded inside a [`DiagnosticSnapshot`].
pub const DEFAULT_SNAPSHOT_SLOW_LIMIT: usize = 16;
/// Maximum distinct subsystem timing keys retained (prevents unbounded growth).
pub const MAX_SUBSYSTEM_TIMING_ENTRIES: usize = 128;
/// Default rolling sample count before automatic timing window rotation.
pub const DEFAULT_TIMING_ROTATION_SAMPLES: usize = 60_000;

/// Coarse operational health derived from engine state and recent faults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineHealth {
    /// Operating normally with no active failures or recent errors.
    Healthy,
    /// Running or paused with recent non-fatal errors, dropped ticks, or budget violations.
    Degraded,
    /// In `Failed` state or encountered fatal errors.
    Unhealthy,
}

/// Severity level for diagnostic events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticSeverity {
    /// Informational event.
    Info,
    /// Non-fatal warning condition.
    Warning,
    /// Error condition.
    Error,
}

/// Windowed timing recorder wrapper that supports clean automatic and manual rotation.
#[derive(Default)]
pub struct RollingTiming {
    active: TimingRecorder,
    last_completed: Option<TimingSummary>,
    rotate_after: Option<usize>,
}

impl RollingTiming {
    /// Creates an empty rolling timing recorder with automatic rotation after `DEFAULT_TIMING_ROTATION_SAMPLES`.
    pub fn new() -> Self {
        Self {
            active: TimingRecorder::default(),
            last_completed: None,
            rotate_after: Some(DEFAULT_TIMING_ROTATION_SAMPLES),
        }
    }

    /// Creates a rolling timing recorder rotating automatically after `rotate_after` samples.
    pub fn with_rotation_limit(rotate_after: usize) -> Self {
        Self {
            active: TimingRecorder::default(),
            last_completed: None,
            rotate_after: Some(rotate_after.max(1)),
        }
    }

    /// Records a positive finite duration in milliseconds, rotating automatically if needed.
    pub fn record_ms(&mut self, ms: f32) {
        if ms.is_finite() && ms > 0.0 {
            if let Some(limit) = self.rotate_after {
                if self.active.len() >= limit {
                    let _ = self.rotate();
                }
            }
            self.active.record(ms);
        }
    }

    /// Returns the active window summary, or falls back to the last completed window.
    pub fn summary(&self) -> Option<TimingSummary> {
        self.active.snapshot().or(self.last_completed)
    }

    /// Returns the sample count currently buffered in the active window.
    pub fn active_len(&self) -> usize {
        self.active.len()
    }

    /// Snapshots the active window into `last_completed` and resets for the next window.
    pub fn rotate(&mut self) -> Option<TimingSummary> {
        let snap = self.active.snapshot();
        if snap.is_some() {
            self.last_completed = snap;
        }
        self.active.reset();
        snap
    }
}

/// Per-subsystem execution timing summary inside a [`DiagnosticSnapshot`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemTimingSnapshot {
    /// Subsystem identifier string.
    pub id: String,
    /// Last recorded `fixed_update` duration in milliseconds.
    pub last_fixed_update_ms: f64,
    /// Last recorded `frame_update` duration in milliseconds.
    pub last_frame_update_ms: f64,
    /// Tail-mean summary for `fixed_update`.
    pub fixed_summary: Option<TimingSummary>,
    /// Tail-mean summary for `frame_update`.
    pub frame_summary: Option<TimingSummary>,
}

/// Bounded diagnostic error record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorRecord {
    /// Monotonic nanoseconds elapsed since engine diagnostics creation.
    pub timestamp_ns: u64,
    /// Component or subsystem reporting the error.
    pub source: String,
    /// Human-readable message (redacted upstream by `hg-logging` if persisted).
    pub message: String,
}

/// Unified, serializable snapshot of engine health, timings, and subsystem telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSnapshot {
    /// Current engine lifecycle state.
    pub engine_state: EngineState,
    /// Derived coarse engine health.
    pub health: EngineHealth,
    /// Monotonic uptime in milliseconds.
    pub uptime_ms: u64,
    /// Cumulative frame/tick counters from the engine loop.
    pub frame_stats: FrameStats,
    /// Tail-mean timing summary for whole frames.
    pub frame_timing: Option<TimingSummary>,
    /// Tail-mean timing summary for fixed ticks.
    pub tick_timing: Option<TimingSummary>,
    /// Per-subsystem timing breakdowns sorted deterministically by ID.
    pub subsystems: Vec<SubsystemTimingSnapshot>,
    /// Event bus counters and active subscriptions.
    pub event_bus: EventBusStats,
    /// Worker pool queue depth and execution counters.
    pub worker_pool: WorkerPoolStats,
    /// Logical memory budget report.
    pub memory: MemoryBudgetReport,
    /// Resource store statistics snapshots.
    pub resources: Vec<ResourceStoreStats>,
    /// Exported atomic counters/gauges from the engine-owned `hg_performance::Registry`.
    pub counters: Vec<CounterSnapshot>,
    /// Total slow events currently retained in [`SlowRing`].
    pub slow_event_count: usize,
    /// Up to [`DEFAULT_SNAPSHOT_SLOW_LIMIT`] most recent slow events.
    pub recent_slow_events: Vec<SlowRecord>,
    /// Bounded recent error records (oldest first).
    pub recent_errors: Vec<ErrorRecord>,
    /// Bounded lifecycle transition history (oldest first).
    pub lifecycle_history: Vec<LifecycleEvent>,
}

/// Borrowed external state collected when building a [`DiagnosticSnapshot`].
pub struct DiagnosticInputs<'a> {
    /// Current engine state.
    pub engine_state: EngineState,
    /// Frame statistics from `EngineLoop`.
    pub frame_stats: FrameStats,
    /// Event bus statistics.
    pub event_bus: EventBusStats,
    /// Worker pool statistics.
    pub worker_pool: WorkerPoolStats,
    /// Memory budget snapshot.
    pub memory: MemoryBudgetReport,
    /// Resource store stats snapshots.
    pub resources: Vec<ResourceStoreStats>,
    /// Lifecycle transition history slice.
    pub lifecycle_history: &'a [LifecycleEvent],
}

#[derive(Default)]
struct SubsystemTimingEntry {
    last_fixed_ms: f64,
    last_frame_ms: f64,
    fixed: RollingTiming,
    frame: RollingTiming,
}

/// Engine-owned diagnostics collector integrating `hg-performance` without globals.
pub struct EngineDiagnostics {
    created_at: Instant,
    registry: Registry,
    frame_timing: RollingTiming,
    tick_timing: RollingTiming,
    subsystem_timings: BTreeMap<String, SubsystemTimingEntry>,
    slow_ring: SlowRing,
    error_ring: VecDeque<ErrorRecord>,
    error_capacity: usize,
    unacknowledged_errors: bool,
    rotation_samples: usize,
    slow_counter: u64,
}

impl EngineDiagnostics {
    /// Creates a new diagnostics collector with configured slow-event threshold and error ring cap.
    pub fn new(slow_threshold_ms: f32, error_capacity: usize) -> Self {
        Self::with_rotation(
            slow_threshold_ms,
            error_capacity,
            DEFAULT_TIMING_ROTATION_SAMPLES,
        )
    }

    /// Creates a new diagnostics collector with an explicit rolling timing rotation threshold.
    pub fn with_rotation(
        slow_threshold_ms: f32,
        error_capacity: usize,
        rotation_samples: usize,
    ) -> Self {
        let threshold = if slow_threshold_ms.is_finite() && slow_threshold_ms > 0.0 {
            slow_threshold_ms
        } else {
            DEFAULT_SLOW_THRESHOLD_MS
        };
        let cap = error_capacity.max(1);
        let rot = rotation_samples.max(1);
        Self {
            created_at: Instant::now(),
            registry: Registry::new(),
            frame_timing: RollingTiming::with_rotation_limit(rot),
            tick_timing: RollingTiming::with_rotation_limit(rot),
            subsystem_timings: BTreeMap::new(),
            slow_ring: SlowRing::new(threshold),
            error_ring: VecDeque::with_capacity(cap.min(64)),
            error_capacity: cap,
            unacknowledged_errors: false,
            rotation_samples: rot,
            slow_counter: 0,
        }
    }

    /// Configures the automatic rolling timing rotation threshold for future and active recorders.
    pub fn set_rotation_samples(&mut self, rotation_samples: usize) {
        let rot = rotation_samples.max(1);
        self.rotation_samples = rot;
        self.frame_timing.rotate_after = Some(rot);
        self.tick_timing.rotate_after = Some(rot);
        for entry in self.subsystem_timings.values_mut() {
            entry.fixed.rotate_after = Some(rot);
            entry.frame.rotate_after = Some(rot);
        }
    }

    /// Acknowledges recorded errors so [`EngineHealth::Degraded`] can recover while retaining history.
    pub fn acknowledge_errors(&mut self) {
        self.unacknowledged_errors = false;
    }

    /// Returns `true` if any error has been recorded since the last [`Self::acknowledge_errors`].
    pub fn has_unacknowledged_errors(&self) -> bool {
        self.unacknowledged_errors
    }

    /// Returns a reference to the engine-owned [`hg_performance::Registry`].
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Returns the configured slow-event threshold in milliseconds.
    pub fn slow_threshold_ms(&self) -> f32 {
        self.slow_ring.threshold_ms()
    }

    /// Returns monotonic uptime in milliseconds since diagnostics creation.
    pub fn uptime_ms(&self) -> u64 {
        u64::try_from(self.created_at.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Records a frame execution duration in milliseconds.
    pub fn record_frame_ms(&mut self, ms: f32) {
        self.frame_timing.record_ms(ms);
    }

    /// Records a fixed simulation tick duration in milliseconds.
    pub fn record_tick_ms(&mut self, ms: f32) {
        self.tick_timing.record_ms(ms);
    }

    /// Records a subsystem `fixed_update` execution duration in milliseconds.
    ///
    /// Bounded to [`MAX_SUBSYSTEM_TIMING_ENTRIES`] distinct subsystem keys.
    pub fn record_subsystem_fixed_ms(&mut self, id: &str, ms: f32) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        let rot = self.rotation_samples;
        if let Some(entry) = self.subsystem_timings.get_mut(id) {
            entry.last_fixed_ms = f64::from(ms);
            entry.fixed.record_ms(ms);
        } else if self.subsystem_timings.len() < MAX_SUBSYSTEM_TIMING_ENTRIES {
            let mut entry = SubsystemTimingEntry {
                last_fixed_ms: f64::from(ms),
                last_frame_ms: 0.0,
                fixed: RollingTiming::with_rotation_limit(rot),
                frame: RollingTiming::with_rotation_limit(rot),
            };
            entry.fixed.record_ms(ms);
            self.subsystem_timings.insert(id.to_owned(), entry);
        }
    }

    /// Records a subsystem `frame_update` execution duration in milliseconds.
    ///
    /// Bounded to [`MAX_SUBSYSTEM_TIMING_ENTRIES`] distinct subsystem keys.
    pub fn record_subsystem_frame_ms(&mut self, id: &str, ms: f32) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        let rot = self.rotation_samples;
        if let Some(entry) = self.subsystem_timings.get_mut(id) {
            entry.last_frame_ms = f64::from(ms);
            entry.frame.record_ms(ms);
        } else if self.subsystem_timings.len() < MAX_SUBSYSTEM_TIMING_ENTRIES {
            let mut entry = SubsystemTimingEntry {
                last_fixed_ms: 0.0,
                last_frame_ms: f64::from(ms),
                fixed: RollingTiming::with_rotation_limit(rot),
                frame: RollingTiming::with_rotation_limit(rot),
            };
            entry.frame.record_ms(ms);
            self.subsystem_timings.insert(id.to_owned(), entry);
        }
    }

    /// Offers a slow-event candidate; allocates a [`SlowRecord`] only if `wall_ms > threshold_ms`.
    pub fn maybe_record_slow(
        &mut self,
        label: &str,
        wall_ms: f32,
        spans: impl FnOnce() -> Vec<SlowSpan>,
    ) -> bool {
        if !wall_ms.is_finite() || wall_ms <= self.slow_ring.threshold_ms() {
            return false;
        }
        self.slow_counter = self.slow_counter.saturating_add(1);
        let record = SlowRecord {
            label: label.to_owned(),
            t_secs: self.created_at.elapsed().as_secs_f64(),
            counter: self.slow_counter,
            wall_ms,
            cpu_ms: None,
            top: spans(),
        };
        self.slow_ring.offer(record)
    }

    /// Appends an error record to the bounded error ring (evicting oldest when full).
    pub fn record_error(&mut self, source: impl Into<String>, message: impl Into<String>) {
        let timestamp_ns = u64::try_from(self.created_at.elapsed().as_nanos()).unwrap_or(u64::MAX);
        if self.error_ring.len() == self.error_capacity {
            self.error_ring.pop_front();
        }
        self.error_ring.push_back(ErrorRecord {
            timestamp_ns,
            source: source.into(),
            message: message.into(),
        });
        self.unacknowledged_errors = true;
    }

    /// Rotates all rolling timing windows so long-running sessions never permanently stop recording.
    pub fn rotate_timings(&mut self) {
        let _ = self.frame_timing.rotate();
        let _ = self.tick_timing.rotate();
        for entry in self.subsystem_timings.values_mut() {
            let _ = entry.fixed.rotate();
            let _ = entry.frame.rotate();
        }
    }

    /// Builds a structured, serializable [`DiagnosticSnapshot`].
    pub fn snapshot(&self, inputs: DiagnosticInputs<'_>) -> DiagnosticSnapshot {
        let subsystems = self
            .subsystem_timings
            .iter()
            .map(|(id, entry)| SubsystemTimingSnapshot {
                id: id.clone(),
                last_fixed_update_ms: entry.last_fixed_ms,
                last_frame_update_ms: entry.last_frame_ms,
                fixed_summary: entry.fixed.summary(),
                frame_summary: entry.frame.summary(),
            })
            .collect();

        let slow_event_count = self.slow_ring.len();
        let skip = slow_event_count.saturating_sub(DEFAULT_SNAPSHOT_SLOW_LIMIT);
        let recent_slow_events: Vec<SlowRecord> =
            self.slow_ring.records().skip(skip).cloned().collect();

        let health = derive_health(
            inputs.engine_state,
            self.unacknowledged_errors,
            inputs.frame_stats.total_dropped_ticks > 0,
            inputs.memory.total_violations > 0,
            inputs.worker_pool.panicked > 0,
        );

        DiagnosticSnapshot {
            engine_state: inputs.engine_state,
            health,
            uptime_ms: self.uptime_ms(),
            frame_stats: inputs.frame_stats,
            frame_timing: self.frame_timing.summary(),
            tick_timing: self.tick_timing.summary(),
            subsystems,
            event_bus: inputs.event_bus,
            worker_pool: inputs.worker_pool,
            memory: inputs.memory,
            resources: inputs.resources,
            counters: self.registry.snapshot(),
            slow_event_count,
            recent_slow_events,
            recent_errors: self.error_ring.iter().cloned().collect(),
            lifecycle_history: inputs.lifecycle_history.to_vec(),
        }
    }
}

impl Default for EngineDiagnostics {
    fn default() -> Self {
        Self::new(DEFAULT_SLOW_THRESHOLD_MS, DEFAULT_ERROR_RING_CAPACITY)
    }
}

fn derive_health(
    state: EngineState,
    has_errors: bool,
    has_dropped_ticks: bool,
    has_budget_violations: bool,
    has_worker_panics: bool,
) -> EngineHealth {
    if state == EngineState::Failed {
        return EngineHealth::Unhealthy;
    }
    if has_errors || has_dropped_ticks || has_budget_violations || has_worker_panics {
        return EngineHealth::Degraded;
    }
    EngineHealth::Healthy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryBudgetReport;

    fn sample_inputs(state: EngineState) -> DiagnosticInputs<'static> {
        DiagnosticInputs {
            engine_state: state,
            frame_stats: FrameStats::default(),
            event_bus: EventBusStats::default(),
            worker_pool: WorkerPoolStats::default(),
            memory: MemoryBudgetReport {
                global_used_bytes: 0,
                global_peak_bytes: 0,
                global_hard_limit_bytes: 1024,
                global_soft_limit_bytes: 800,
                total_violations: 0,
                subsystems: Vec::new(),
            },
            resources: Vec::new(),
            lifecycle_history: &[],
        }
    }

    #[test]
    fn rolling_timing_rotates_and_preserves_last_completed_summary() {
        let mut rt = RollingTiming::new();
        rt.record_ms(5.0);
        rt.record_ms(10.0);
        let first = rt.rotate().expect("rotated summary");
        assert_eq!(first.count, 2);
        assert_eq!(rt.active_len(), 0);
        // Falls back to last completed window while active is empty.
        assert_eq!(rt.summary(), Some(first));

        rt.record_ms(2.0);
        assert_eq!(rt.summary().unwrap().count, 1);
    }

    #[test]
    fn slow_ring_filters_on_budget_frames_and_captures_over_threshold() {
        let mut diag = EngineDiagnostics::new(10.0, 4);
        let called = std::cell::Cell::new(false);
        assert!(!diag.maybe_record_slow("frame", 5.0, || {
            called.set(true);
            Vec::new()
        }));
        assert!(!called.get(), "span builder must not run on fast frames");

        assert!(diag.maybe_record_slow("frame", 25.0, || {
            vec![SlowSpan {
                name: "sub_a".into(),
                wall_ms: 20.0,
                cpu_ms: None,
                depth: 0,
            }]
        }));
        let snap = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(snap.slow_event_count, 1);
        assert_eq!(snap.recent_slow_events[0].label, "frame");
    }

    #[test]
    fn error_ring_is_bounded_and_drives_health_state() {
        let mut diag = EngineDiagnostics::new(16.0, 2);
        let healthy = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(healthy.health, EngineHealth::Healthy);

        diag.record_error("s1", "e1");
        diag.record_error("s2", "e2");
        diag.record_error("s3", "e3");

        let degraded = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(degraded.health, EngineHealth::Degraded);
        assert_eq!(degraded.recent_errors.len(), 2);
        assert_eq!(degraded.recent_errors[0].source, "s2");
        assert_eq!(degraded.recent_errors[1].source, "s3");

        let unhealthy = diag.snapshot(sample_inputs(EngineState::Failed));
        assert_eq!(unhealthy.health, EngineHealth::Unhealthy);

        // Acknowledging errors restores Healthy while keeping audit history intact.
        diag.acknowledge_errors();
        let recovered = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(recovered.health, EngineHealth::Healthy);
        assert_eq!(recovered.recent_errors.len(), 2);
    }

    #[test]
    fn subsystem_timings_map_is_bounded_and_rotates_automatically() {
        let mut diag = EngineDiagnostics::with_rotation(16.0, 4, 3);
        for i in 0..(MAX_SUBSYSTEM_TIMING_ENTRIES + 10) {
            diag.record_subsystem_fixed_ms(&format!("sub_{i}"), 1.0);
        }
        let snap = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(snap.subsystems.len(), MAX_SUBSYSTEM_TIMING_ENTRIES);

        // Auto-rotation keeps summaries available past the rotation limit.
        for ms in [2.0, 4.0, 6.0, 8.0] {
            diag.record_frame_ms(ms);
        }
        let after = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(after.frame_timing.unwrap().count, 1);
    }

    #[test]
    fn snapshot_exports_registry_counters_and_subsystem_timings_as_json() {
        let mut diag = EngineDiagnostics::default();
        let c = diag.registry().counter("hg.core.test.ticks", &[]);
        c.add(7);
        diag.record_frame_ms(8.0);
        diag.record_tick_ms(4.0);
        diag.record_subsystem_fixed_ms("beta", 2.0);
        diag.record_subsystem_frame_ms("alpha", 1.5);

        let snap = diag.snapshot(sample_inputs(EngineState::Running));
        assert_eq!(snap.counters.len(), 1);
        assert_eq!(snap.counters[0].value, 7.0);
        assert_eq!(snap.subsystems.len(), 2);
        assert_eq!(snap.subsystems[0].id, "alpha");
        assert_eq!(snap.subsystems[1].id, "beta");

        let json = serde_json::to_string(&snap).expect("serialize DiagnosticSnapshot");
        assert!(json.contains("engineState"));
        assert!(json.contains("recentSlowEvents"));
        let decoded: DiagnosticSnapshot =
            serde_json::from_str(&json).expect("deserialize DiagnosticSnapshot");
        assert_eq!(decoded.counters.len(), 1);
    }
}

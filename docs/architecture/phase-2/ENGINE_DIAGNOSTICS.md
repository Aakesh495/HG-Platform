# Phase 2.0 — Engine Diagnostics Design (`hg_core::diagnostics`)

## 1. Purpose

Unifies runtime health, frame timing, per-subsystem execution timings, worker pool metrics, event bus counters, resource statistics, memory budget reports, and recent errors into structured, serializable snapshots — **reusing `hg-performance` directly** rather than introducing a duplicate telemetry framework.

## 2. Direct Reuse of `hg-performance`

Existing primitives in `engines/hg-performance` reused without duplication:
- `hg_performance::Registry` — **owned per `Engine` instance** (no global singleton!).
- `hg_performance::Counter` & `Gauge` — lock-free `AtomicU64` metrics exported verbatim in `DiagnosticSnapshot::counters`.
- `hg_performance::TimingRecorder` & `TimingSummary` — exact tail-mean `slowest_1pct_ms` and `slowest_01pct_ms`.
- `hg_performance::SlowRing`, `SlowRecord`, `SlowSpan` — bounded 256-record ring capturing the slowest frames/ticks with up to 8 largest subsystem spans per slow event.

### Additive Enhancement Needed in `engines/hg-performance` (Phase 2.8)
`TimingRecorder` currently sets `incomplete = true` permanently once `times.len() == 1_000_000` (or if an invalid sample is recorded). Adding a single non-breaking method:
```rust
impl TimingRecorder {
    pub fn reset(&mut self) {
        self.times.clear();
        self.incomplete = false;
    }
}
```
allows `hg-core`'s `RollingTiming` wrapper to rotate cleanly on long-running sessions (e.g., snapshot previous window, reset, continue recording) without unbounded growth or permanent data loss!

## 3. Diagnostic Snapshot Schema

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemTimingSnapshot {
    pub id: String,
    pub last_fixed_update_ms: f64,
    pub last_frame_update_ms: f64,
    pub fixed_summary: Option<TimingSummary>,
    pub frame_summary: Option<TimingSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorRecord {
    pub timestamp_ns: u64,
    pub source: String,
    pub message: String, // Redacted upstream by hg-logging when written to disk
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticSnapshot {
    pub engine_state: EngineState,
    pub uptime_ms: u64,
    pub frame_stats: FrameStats,
    pub frame_timing: Option<TimingSummary>,
    pub tick_timing: Option<TimingSummary>,
    pub subsystems: Vec<SubsystemTimingSnapshot>,
    pub event_bus: EventBusStats,
    pub worker_pool: WorkerPoolStats,
    pub memory: MemoryBudgetReport,
    pub resources: Vec<ResourceStoreStats>,
    pub counters: Vec<CounterSnapshot>,
    pub slow_event_count: usize,
    pub recent_slow_events: Vec<SlowRecord>, // bounded (e.g., last 16 in snapshot)
    pub recent_errors: Vec<ErrorRecord>,     // bounded ring (e.g., 64 entries)
    pub lifecycle_history: Vec<LifecycleEvent>,
}
```

## 4. Integration with `hg-logging` and `hg-ipc` (No Duplicate Logging)

```mermaid
flowchart LR
    core["hg-core::EngineDiagnostics<br/>(owns hg_performance::Registry + SlowRing + ErrorRing)"] --> trace["tracing events (info/warn/error)"]
    core --> snap["diagnostics_snapshot() -> DiagnosticSnapshot"]
    snap --> bin["hg-native-bin"]
    bin --> log["hg-logging (redacted, 5 MiB rotated)"]
    bin --> ipc["hg-ipc GET_STATUS JSON payload"]
```

- `hg-core` never owns a global `tracing_subscriber` and never touches the filesystem directly.
- `hg-native-bin` (Phase 2.9) embeds `DiagnosticSnapshot` inside its existing `IpcCommand::GetStatus` response and forwards fatal/error summaries through `hg_logging::append_named_log_file` (which automatically applies `hg_security::redact_secrets`).

## 5. Performance Overhead

- Per-tick timing uses `Instant::now()` once per subsystem phase (`~20 ns` on Windows QPC).
- Slow-event `SlowRecord` is constructed and pushed to `SlowRing` **only when `wall_ms > threshold_ms`** — zero allocations on normal on-budget frames.
- `recent_errors` and `lifecycle_history` are strictly bounded `VecDeque` rings (`64` entries each).

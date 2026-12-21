# HG Platform — Phase 2.10 Audit Limitations Remediation Plan

This document addresses the required Phase 2.10 findings (**M-1, M-2, M-3, L-1**) plus closely coupled low findings (**L-2, L-3, L-4**) identified in [PHASE_2_10_FINAL_AUDIT.md](../phase-2/PHASE_2_10_FINAL_AUDIT.md). **No code is modified in Phase 3.0.**

---

## M-1 — Ephemeral `Registry` in `MemoryBudgetManager::register_subsystem`

- **Location:** `engines/hg-core/src/memory.rs:283, 335`
- **Root Cause:** `register_subsystem(id, limit)` delegates to `register_subsystem_with_metrics(id, limit, None)`. When `metrics` is `None`, the function creates a local `Registry::new()`, registers `hg.core.memory.subsystem_used_bytes{subsystem="<id>"}` onto it, and immediately drops that registry — detaching the gauge from the engine-owned `hg_performance::Registry`.
- **User / Product Impact:** Operators viewing `DiagnosticSnapshot::counters` (or future Launcher diagnostics UI) will see global memory gauges but will silently miss per-subsystem gauges for any subsystem registered dynamically after construction.
- **Technical Impact:** Breaks observability parity between statically configured (`BudgetConfig::subsystems`) and dynamically registered subsystems. Budget *enforcement* and `MemoryBudgetReport` remain accurate.
- **Proposed Solution:**
  - Store an `Arc<Registry>` (or `Weak<Registry>`) inside `EngineDiagnostics` / share it with `MemoryBudgetManager` (e.g., `MemoryBudgetManager::new(config, Arc<Registry>)` OR keep `&Registry` constructor and add `set_registry` / expose `Engine::register_memory_subsystem(id, limit)` which passes `self.diagnostics.registry()`).
  - Recommended minimal non-breaking option: add `Engine::register_budget_subsystem(&self, id: SubsystemId, limit: SubsystemBudgetLimit)` calling `self.memory.register_subsystem_with_metrics(id, limit, Some(self.diagnostics.registry()))`, and remove the dead `used_gauges` map (resolves **L-3** simultaneously!).
- **Dependencies:** None (pure `hg-core` change).
- **Tests Required:**
  - Dynamically register a subsystem via `Engine::register_budget_subsystem`, reserve bytes, assert `diagnostics_snapshot().counters` contains `hg.core.memory.subsystem_used_bytes` with matching `subsystem` label and exact byte value.
- **Recommended Phase:** **Phase 3.1 (Engine Hygiene & Observability Fixes)**.

---

## M-2 — Missing Per-Subsystem Timings, Slow Spans, and Auto-Rotation in `Engine::step_frame`

- **Location:** `engines/hg-core/src/engine.rs:300-325`
- **Root Cause:** `Engine::step_frame` times the whole frame and each fixed tick, calls `subsystems.fixed_update_all` / `frame_update_all` in bulk, passes `Vec::new` to `maybe_record_slow`, and never invokes `diagnostics.rotate_timings()`.
- **User / Product Impact:** Long-running sessions (~4.6 hours at 60 Hz = `1_000_000` ticks) silently hit `hg_performance::TimingRecorder`'s `MAX_TIMINGS` cap and stop reporting timing summaries (`None`). Slow-frame alerts lack attribution to the offending subsystem.
- **Technical Impact:** `DiagnosticSnapshot::subsystems` is empty unless callers record timings manually; `SlowRecord::top` is always empty.
- **Proposed Solution:**
  - Add per-subsystem timing callback or timed runner on `SubsystemRegistry` (`fixed_update_all_timed`, `frame_update_all_timed`) that measures each subsystem call via `Instant::now()` and reports `(SubsystemId, f32)` into `EngineDiagnostics`.
  - Collect `SlowSpan` entries only when `frame_ms > slow_threshold_ms` (or keep a small stack-local/reusable `Vec` cleared per frame to stay allocation-free on fast frames!).
  - Add configurable `timing_rotation_samples: usize` (default e.g. `60_000` samples ≈ 16 minutes at 60 Hz) so `RollingTiming` rotates automatically well before `MAX_TIMINGS` (`1_000_000`).
- **Dependencies:** M-1 (shares Phase 3.1 hygiene pass); reuses existing `TimingRecorder::reset()` added in Phase 2.8.
- **Tests Required:**
  - Multi-subsystem `step_frame` populates `DiagnosticSnapshot::subsystems` with exact sorted IDs and non-zero timings.
  - Artificial slow subsystem populates `recent_slow_events[0].top` with the slow subsystem ranked first.
  - Auto-rotation rotates cleanly after threshold without producing `None` summaries.
- **Recommended Phase:** **Phase 3.1 (Engine Hygiene & Observability Fixes)**.

---

## M-3 — `SubsystemContext<'a>` Exposes Only `tick_index` and `frame_index`

- **Location:** `engines/hg-core/src/subsystem.rs:64-78`
- **Root Cause:** `SubsystemContext<'a>` was intentionally scaffolded with a scoped lifetime and scalar tick/frame indices during Phase 2.2 so Phases 2.3–2.8 could land without signature churn.
- **User / Product Impact:** Real Phase 3 subsystems (`ChunkStoreSubsystem`, `SimdComputeSubsystem`) cannot publish events, submit background work, reserve budgeted bytes, or emit diagnostics directly from `init`/`start`/`fixed_update` without holding external `Arc` clones.
- **Technical Impact:** Minor architectural drift from `SUBSYSTEM_REGISTRY.md` section 5.
- **Proposed Solution:**
  - Extend `SubsystemContext<'a>` cleanly with optional (or borrowed) service handles:
    ```rust
    pub struct SubsystemContext<'a> {
        pub tick_index: u64,
        pub frame_index: u64,
        pub events: Option<&'a EventBus>,
        pub workers: Option<&'a WorkerPool>,
        pub memory: Option<&'a MemoryBudgetManager>,
        pub diagnostics: Option<&'a mut EngineDiagnostics>,
    }
    ```
  - Using `Option` keeps existing unit tests ergonomic (`SubsystemContext::new(0, 0)`) while `Engine` always supplies `Some(...)` — zero lock inversion since `Engine` owns disjoint fields!
  - *(Note: `Engine::initialize`/`start`/`step_frame`/`shutdown` borrow `&mut self.subsystems`, `&self.events`, `&self.workers`, `&self.memory`, and `&mut self.diagnostics` as disjoint struct fields cleanly in safe Rust!)*
- **Dependencies:** M-2 (if `diagnostics` is borrowed mutably inside `SubsystemContext`, timed subsystem runner writes timings immediately after each subsystem hook returns to avoid aliasing `&mut diagnostics`).
- **Tests Required:**
  - Subsystem publishes an event via `ctx.events`, submits a worker task via `ctx.workers`, reserves memory via `ctx.memory`, and records a counter via `ctx.diagnostics` during `init()`/`fixed_update()`.
  - Compile-time proof of zero `unsafe` and zero borrow conflicts.
- **Recommended Phase:** **Phase 3.2 (Rich Subsystem Context & Native Runtime Subsystems)**.

---

## L-1 — `Instant::now() + timeout` Overflow Risk on `Duration::MAX`

- **Location:** `engines/hg-core/src/worker_pool.rs:244, 561`
- **Root Cause:** Direct `+` operator on `Instant` panics on Windows if `timeout` overflows the OS monotonic clock representation (e.g., `Duration::MAX`).
- **User / Product Impact:** Defensive edge-case panic if a caller passes an unbounded timeout constant.
- **Technical Impact:** Low (realistic callers pass milliseconds/seconds, not `Duration::MAX`), but violates defensive engine hygiene.
- **Proposed Solution:** Replace `Instant::now() + timeout` with `Instant::now().checked_add(timeout)` and treat `None` as "no finite deadline" (wait until ready/cancelled/shutdown).
- **Dependencies:** None.
- **Tests Required:**
  - `submit_timeout` and `wait_timeout` with `Duration::MAX` complete normally without panicking.
- **Recommended Phase:** **Phase 3.1 (Engine Hygiene & Observability Fixes)**.

---

## Coupled Low Items Scheduled Alongside M-1/M-2

- **L-3 (`memory.rs:223`):** Remove unread `used_gauges` map in the same Phase 3.1 edit as M-1.
- **L-4 (`diagnostics.rs:366`):** Add `acknowledge_errors()` (or error-window health mode) in Phase 3.1 so `EngineHealth::Degraded` is not permanently sticky after transient recovered faults.
- **L-6 (`diagnostics.rs:195`):** Cap `subsystem_timings` map (e.g., `MAX_SUBSYSTEM_TIMING_ENTRIES = 128`) in Phase 3.1.

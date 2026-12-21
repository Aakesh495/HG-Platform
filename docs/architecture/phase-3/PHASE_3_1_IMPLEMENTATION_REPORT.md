# HG Platform — Phase 3.1 Implementation Report (Engine Hygiene)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 3.0):** `5f1fde4fbd9a458fd8049b5c1515eed669964f58`  
> **Crate:** `engines/hg-core` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`)

---

## 1. Findings Resolved

| ID | Resolution |
|---|---|
| **M-1** | Added `Engine::register_budget_subsystem(id, limit)` binding dynamic subsystem gauges directly to `self.diagnostics.registry()`. Removed the ephemeral dropped `Registry::new()` fallback in `MemoryBudgetManager::register_subsystem_with_metrics` by making `used_gauge: Option<Gauge>`. |
| **M-2** | Added `SubsystemRegistry::fixed_update_all_timed` and `frame_update_all_timed`. Updated `Engine::step_frame` to record per-subsystem timings into `EngineDiagnostics` and collect attributed `SlowSpan`s via reusable `span_scratch: Vec<(SubsystemId, f32)>` (zero per-frame heap alloc on fast frames). Added automatic rolling rotation (`DEFAULT_TIMING_ROTATION_SAMPLES = 60_000`) to `RollingTiming` / `EngineDiagnostics`. |
| **L-1** | Replaced `Instant::now() + timeout` with `Instant::now().checked_add(timeout)` in `TaskHandle::wait_timeout` and `WorkerPool::submit_internal` so `Duration::MAX` never panics. |
| **L-3** | Removed the unread `MetricRegistryRef` / `used_gauges` map from `MemoryBudgetManager`. |
| **L-4** | Added `unacknowledged_errors: bool` + `EngineDiagnostics::acknowledge_errors()` so recovered transient errors return `EngineHealth` to `Healthy` while preserving audit history in `recent_errors`. |
| **L-6** | Bounded `EngineDiagnostics::subsystem_timings` to `MAX_SUBSYSTEM_TIMING_ENTRIES = 128` distinct keys. |

## 2. Files Modified / Created
- **Modified:** `engines/hg-core/src/{memory,worker_pool,subsystem,diagnostics,engine,lib}.rs`, `engines/hg-core/tests/engine_integration.rs`
- **Created:** `docs/architecture/phase-3/PHASE_3_1_IMPLEMENTATION_REPORT.md`

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core`: **PASS** (**70/70** unit + **4/4** integration tests)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Full workspace CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

## 4. Remaining Limitations
- **M-3** (`SubsystemContext<'a>` borrowed service references) is scheduled for **Phase 3.2**.
- **L-2** (transient stale `active` gauge mirror in `WorkerPool`) remains documented as harmless (exact count available via `stats().active_workers`).

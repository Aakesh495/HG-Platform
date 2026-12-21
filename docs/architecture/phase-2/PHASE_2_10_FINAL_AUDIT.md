# HG Platform — Phase 2.10 Independent Final Audit & Phase 3 Readiness Review

> **Decision:** **`READY WITH LIMITATIONS`**  
> **Repository:** `Aakesh495/HG-Platform`  
> **Branch:** `phase-2/hg-core-engine`  
> **Audited HEAD (prior to this report):** `7995c76337ef6eb5a65f843994d814cd22d7bc06`  
> **Audited Implementation Commit:** `6d312ef96eb8b83f4177ea6c99019a612ca924ef`  
> **Base Commit (Phase 1.1):** `8fd1d7f27ac531306b61eefa268a5581b97feaea`  
> **Scope:** Independent code, concurrency, security, licensing, performance, and validation audit of Phase 2.0–2.9. No production code was modified during this audit.

---

## 1. Repository Verification

| Check | Result |
|---|---|
| Current branch | `phase-2/hg-core-engine` |
| Local `HEAD` == `origin/phase-2/hg-core-engine` | **PASS** (`7995c76337ef6eb5a65f843994d814cd22d7bc06`) |
| `main` branch status | Neither local nor remote `main` exists; branch lineage is `phase-1/hg-platform-foundation` → `phase-1.1/hardening-compliance` → `phase-2/hg-core-engine` |
| Working tree | Zero modified tracked files; 4 pre-existing unrelated untracked paths preserved untouched (`HG_PROGRESS.md`, `PHASE_1_1_FINAL_VERIFICATION.md`, `docs/architecture/audits/`, `docs/architecture/phase-1-1/PHASE_1_1_FINAL_VERIFICATION.md`) |
| Phase 2 commit chain | 11 clean commits (`12db509` → `bd4869e` → `19487d2` → `02a8c4f` → `a37dca2` → `fb1a7fa` → `f990038` → `94119d4` → `af8c5d7` → `6d312ef` → `7995c76`) |
| Diff stat (`8fd1d7f..6d312ef`) | 40 files changed, `+9080 / -21`; zero MIT-licensed launcher crates modified |

---

## 2. Architecture Audit

Inspected all 11 source files in `engines/hg-core/src/`, `engines/hg-core/tests/engine_integration.rs`, `engines/hg-performance/src/timing.rs`, and `runtimes/hg-native-bin/src/main.rs`:

- **Lifecycle (`lifecycle.rs`)**: Exact 9×9 transition table enforced by `transition_to`; high-level `pause`/`resume`/`fail`/`shutdown_with` are explicitly idempotent; cleanup errors and panics still transition cleanly to `Stopped` (never stranded in `ShuttingDown`).
- **Subsystem Registry (`subsystem.rs`)**: Duplicate `SubsystemId`/`TypeId`, self-dep, missing-dep, and cycle detection (deterministic DFS) verified; Kahn's sort uses `Reverse((update_priority, id.as_str(), idx))`; partial init/start unwind clears flags so subsequent shutdown never double-tears-down.
- **Engine Loop (`engine_loop.rs`)**: Scalar-only, zero-allocation hot path; integer-nanosecond `fixed_dt`; `max_frame_dt_ms` and `max_steps_per_frame` prevent spiral of death; `alpha` clamped strictly to `[0.0, 1.0)`; pause freezes simulation time with wall-clock baseline reset on resume.
- **Event Bus (`events.rs`)**: Strict lock hierarchy (`channels -> channel.inner -> entry.queue`) eliminates lock inversion; pull-based `EventReader` eliminates callback re-entrancy deadlocks; dead-reader pruning runs *before* atomic all-or-nothing `RejectNewest` capacity checks; concurrent lazy channel creation is race-free via `RwLock` double-check + `entry().or_insert_with()`.
- **Worker Pool (`worker_pool.rs`)**: Bounded queues (`High`/`Normal`/`Low`) with fairness yield every 4 consecutive `High` pops; `submit_internal` checks `shutting_down` under the same mutex as queue insertion (no lost wakeups or hung `TaskHandle::wait()`); `catch_unwind` isolates panics; partial spawn failure rolls back spawned threads; `CancelPending` resolves queued handles immediately.
- **Resource Store (`resources.rs`)**: Generation `0` reserved invalid; wrapping skips `0`; manual handle trait impls leak zero bounds onto `T`; capacity and duplicate-key checks precede budget reservation; pin count (`ref_count`) blocks removal until released; `force_drain` releases all bytes on shutdown.
- **Memory Budget (`memory.rs`)**: Atomic `compare_exchange_weak` loops with `checked_add` prevent concurrent overshoot and integer overflow; global failure rolls back subsystem via `fetch_sub`; `peak_bytes` updated strictly after both checks pass; RAII `OwnedBudgetToken` releases at most once. Clearly documented as logical engine-tracked accounting (not OS RSS or `#[global_allocator]`).
- **Diagnostics (`diagnostics.rs` + `hg-performance`)**: Engine-owned `Registry` (no globals); `TimingRecorder::reset()` cleanly recovers from `incomplete` state; `SlowRing` allocates `SlowRecord` only when `wall_ms > threshold_ms`; bounded `error_ring`.
- **Native Runtime Integration (`hg-native-bin`)**: Replaces raw `initialized`/`running` booleans with `hg_core::Engine`; preserves all IPC commands, auth, path confinement, and legacy status fields; exposes bounded `DiagnosticSnapshot` additively under `GetStatus.engine`; shuts down cleanly on `Shutdown` and process exit.

---

## 3. Integration Audit

- Verified cross-workstream composition in `engine_integration.rs`: `Engine::initialize` → `start` → 1,000 ticks → `pause`/`resume` → `WorkerPool` task → `EventBus` → `ResourceStore` under `MemoryBudgetManager` (`BudgetEvent` delivered) → `DiagnosticSnapshot` JSON roundtrip → clean reverse teardown.
- Verified partial initialization failure transitions `Engine` to `Failed`, records diagnostic error, sets `EngineHealth::Unhealthy`, unwinds initialized subsystems, and safely shuts down without double teardown.
- Verified live `hg-native.exe` authenticated Named Pipe IPC lifecycle (`ipc_lifecycle.rs`).
- Verified 10,000-tick headless soak across 3 subsystems (0 dropped ticks, `Healthy` snapshot).

---

## 4. Security & Licensing Audit

- **`unsafe` check:** `#![forbid(unsafe_code)]` enforced at crate root; `Select-String '\bunsafe\b'` across `engines/hg-core/{src,tests}/*.rs` and `engines/hg-performance/src/*.rs` returned only a single doc comment (`events.rs:4`).
- **Secret handling:** `hg-core` never receives, stores, or logs session tokens or credentials; `hg-native-bin` continues clearing `HG_NATIVE_SESSION_TOKEN` from process env at startup.
- **Resource exhaustion protection:** Event bus queues, worker pool queues, lifecycle history, error ring, and slow-event ring are all strictly bounded.
- **Licensing separation:** `cargo tree -p hg-launcher -e normal | Select-String 'hg-core|hg-performance|hg-simd|hg-chunk-store'` returned **0 matches**. `hg-core` runtime deps remain strictly `hg-performance`, `serde`, `thiserror`, `tracing`.
- **Local tool note:** `cargo-audit` and `cargo-deny` are not installed locally in this environment; both are verified authoritatively in GitHub Actions on commits `6d312ef` (run `50782192429`) and `7995c76` (run `50783131422`), both passing.

---

## 5. Performance Audit

> All statements below clearly distinguish **measured observations** from **architectural analysis**. No synthetic microbenchmarks were invented.

### Measured Observations (Debug Test Execution on Host)
- `hg-core` unit test suite (68 tests): `0.03s`–`0.04s`
- `engine_integration` suite (incl. 1,000-tick full test + 10,000-tick 3-subsystem soak): `0.01s`
- `hg-native-bin` `ipc_lifecycle` test: `1.04s`

### Architectural / Theoretical Observations (Not Yet Benchmarked on Target Ryzen 7 5825U Hardware)
- `FixedTimestepClock::step` performs zero heap allocations per frame.
- `Engine::step_frame` executes one `Instant::now()` per frame plus one per fixed tick and allocates only when `wall_ms > slow_threshold_ms`.
- `EventBus::publish` clones `Arc<T>` pointers (`O(subscribers)`) and locks channel + subscriber mutexes sequentially; sufficient for typical subsystem fan-out, worth profiling in Phase 3+ if high-frequency micro-events exceed tens of thousands per frame.
- `WorkerPool` parks idle workers on `Condvar::wait` (no busy-spin).
- Dedicated Criterion/hardware benchmarks on target APU hardware were **not** run in Phase 2 and remain a recommended Phase 3 baseline task.

---

## 6. Full Validation Results (Re-run Locally on `7995c76`)

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | **PASS** (exit `0`) |
| `cargo check --workspace --all-targets` | **PASS** (exit `0`) |
| `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (exit `0`) |
| `cargo test --workspace` | **PASS** (exit `0`; **143 passed, 0 failed, 9 ignored across 37 test suites**) |
| `cargo doc -p hg-core --no-deps` | **PASS** (exit `0`, zero warnings) |
| `cargo build --workspace --release` | **PASS** (exit `0`) |
| `cargo tree -p hg-launcher -e normal` (LGPL check) | **PASS** (0 matches) |

### GitHub Actions Results (Verified Live)
- Run `50783131422` (`7995c76` — final report): **completed / success**
- Run `50782192429` (`6d312ef` — Phase 2.9 implementation): **completed / success** (`Windows`, `MSRV Rust 1.89.0`, `cargo-audit`, `cargo-deny` — 4/4 jobs)

---

## 7. Classified Findings

### Critical
- **None.**

### High
- **None.**

### Medium
1. **M-1 — Dynamically registered memory budget subsystems detach from engine `Registry`:** `MemoryBudgetManager::register_subsystem` (`engines/hg-core/src/memory.rs:283, 335`) calls `register_subsystem_with_metrics(..., None)`, which creates an ephemeral dropped `Registry::new()`. Subsystems registered via that shortcut still enforce limits accurately and show in `MemoryBudgetReport`, but their `hg.core.memory.subsystem_used_bytes` gauge does not appear in `DiagnosticSnapshot::counters`. *(Fix in Phase 3 cleanup: hold/accept `&Registry` or register via `Engine::memory()` helper.)*
2. **M-2 — `Engine::step_frame` does not populate per-subsystem timing breakdowns or auto-rotate `TimingRecorder`:** `engines/hg-core/src/engine.rs:300-325` records overall frame and tick durations and passes `Vec::new` for slow spans, leaving `DiagnosticSnapshot::subsystems` empty unless callers record timings manually. Additionally, `rotate_timings()` is manual, so uninterrupted sessions exceeding `MAX_TIMINGS` (`1_000_000` samples, ~4.6h at 60 Hz) would mark `TimingRecorder.incomplete = true` until rotated.
3. **M-3 — `SubsystemContext<'a>` does not yet expose engine services:** `engines/hg-core/src/subsystem.rs` currently passes only `tick_index` and `frame_index`, rather than borrowed `events`, `workers`, `memory`, and `diagnostics` references envisioned in `SUBSYSTEM_REGISTRY.md`.

### Low
1. **L-1 — `Instant::now() + timeout` overflow risk on extreme `Duration::MAX`:** `engines/hg-core/src/worker_pool.rs:244, 561` can panic if a caller passes `Duration::MAX`. Prefer `checked_add`.
2. **L-2 — Transient stale write on `WorkerPool` `active` gauge:** `engines/hg-core/src/worker_pool.rs:446, 451` mirrors `active_workers` to `Gauge` outside a mutex; `stats().active_workers` remains exact via `AtomicUsize`.
3. **L-3 — Redundant `used_gauges` map in `MemoryBudgetManager`:** `engines/hg-core/src/memory.rs:223, 245, 344` stores cloned `Gauge` handles that are never read.
4. **L-4 — Sticky `EngineHealth::Degraded`:** `engines/hg-core/src/diagnostics.rs:366` derives `Degraded` from `!error_ring.is_empty()` with no error-acknowledgement/window reset, so a single past non-fatal error keeps health `Degraded` until restart.
5. **L-5 — Minor telemetry & worker wiring in `hg-native-bin`:** `RuntimeMetrics` coexists alongside `EngineDiagnostics` (for backwards-compatible `"telemetry"` JSON), and the single idle `hg-native-worker-0` thread is ready for Phase 3 workloads but not yet dispatched tasks by `hg-native-bin`.
6. **L-6 — Unbounded `subsystem_timings` map if called with arbitrary strings:** `engines/hg-core/src/diagnostics.rs:195, 251, 260` has no key-count cap (safe when fed only registered `SubsystemId`s).
7. **L-7 — Pre-existing local `winres` warning:** `hg-launcher@1.1.0` build script emits `winres compile failed: program not found` locally with GNU toolchain (unchanged from Phase 1.1; CI green).

---

## 8. Known Limitations

- No `main` branch exists on `origin` or locally.
- `MemoryBudgetManager` accounts for explicitly tracked logical engine allocations only (not OS RSS or `#[global_allocator]`).
- `SubsystemId` omits `Deserialize` (`&'static str`); `ResourceMeta::kind` uses owned `String`.
- No target-hardware APU benchmark sweep has been executed yet.

---

## 9. Recommended Non-Blocking Fixes (Early Phase 3 Hygiene)

1. Wire `register_subsystem` to the engine's `Registry` (M-1) and remove dead `used_gauges` (L-3).
2. Record per-subsystem durations, slow spans, and periodic `rotate_timings()` in `Engine::step_frame` (M-2).
3. Extend `SubsystemContext<'a>` with borrowed engine services when the first Phase 3 subsystems require them (M-3).
4. Replace `Instant::now() + timeout` with `checked_add` in `worker_pool.rs` (L-1).

---

## 10. Phase 3 Readiness Decision

**`READY WITH LIMITATIONS`**

Phase 2 is architecturally sound, fully safe (`#![forbid(unsafe_code)]`), license-compliant, green across **143/143** executed workspace tests, release build, MSRV `1.89.0`, `cargo-audit`, and `cargo-deny`. Zero Critical or High issues were found. Phase 3 may proceed while scheduling the non-blocking Medium/Low hygiene items (M-1 through M-3, L-1 through L-4) early in Phase 3 before shipping long-running game simulation workloads.

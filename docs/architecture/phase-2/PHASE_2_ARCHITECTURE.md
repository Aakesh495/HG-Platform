# HG Platform — Phase 2.0 Architecture & API Design (`hg-core`)

> **Status:** Design Blueprint Approved (Phase 2.0 Final Review: **PASS** — see [PHASE_2_0_REVIEW.md](PHASE_2_0_REVIEW.md)).  
> **Branch:** `phase-2/hg-core-engine` (branched from `phase-1.1/hardening-compliance` commit `8fd1d7f27ac531306b61eefa268a5581b97feaea`)  
> **Phase 1.1 Gate:** **`PHASE 1.1 COMPLETE`** (GitHub Actions Run `50750622950`: 4/4 jobs passed, 0 vulnerabilities, 0 yanked crates, 71/71 CI tests passed, Rust 1.89.0 MSRV passed, 5/5 isolated MC 1.21.1 loaders passed).  
> **Scope Boundary:** Reusable engine infrastructure only. Rendering, physics, audio, ECS, worldgen, shaders, networking protocols, and Minecraft-specific logic are explicitly **out of scope** for Phase 2.

---

## 1. Existing Architecture Assessment

All 15 workspace crates were audited on `8fd1d7f`:

| Layer | Crates | License | Reusable in Phase 2 |
|---|---|---|---|
| Desktop Shell | `hg-launcher` | `MIT` | No (`egui` UI & Minecraft launcher; must never depend on `hg-core`) |
| Platform Core | `hg-platform-core` | `MIT` | Reference for config validation/paths; `hg-core` stays platform-agnostic |
| Security / Net / HW | `hg-security`, `hg-network`, `hg-hardware` | `MIT` | Host (`hg-native-bin`) uses `hg-hardware` / `hg-platform-core` to build `EngineConfig` |
| IPC & Logging | `hg-ipc`, `hg-logging` | `MIT` | `hg-native-bin` exposes diagnostics via `hg-ipc` v1 & writes rotated logs via `hg-logging` |
| Runtime API & Mgr | `hg-runtime-api`, `hg-runtime-manager`, `hg-runtime-java`, `hg-native-client` | `MIT` | `hg-runtime-api::RuntimeState` inspires explicit state validation; zero reverse dep from `MIT` → `LGPL` |
| Native Runtime Host | `hg-native-bin` (`hg-native.exe`) | `LGPL-3.0-or-later` | **Primary consumer & integration host** for `hg-core` (Phase 2.9) |
| Engine Foundations | `hg-simd`, `hg-chunk-store`, `hg-performance` | `LGPL-3.0-or-later` | **`hg-performance` reused directly** (`Registry`, `Counter`, `Gauge`, `TimingRecorder`, `SlowRing`) |

### Gaps Identified
- `hg-native-bin` currently holds ad-hoc `initialized`/`running` booleans instead of an explicit engine lifecycle state machine and subsystem dependency graph.
- `hg-performance::TimingRecorder` stops recording permanently once `MAX_TIMINGS` (`1_000_000`) is hit or an invalid sample occurs (`incomplete = true`); long-running engine sessions need a rolling/epoch-resettable recorder wrapper (or additive `reset()` helper).
- No unified fixed-timestep loop, typed bounded event bus, bounded worker pool with panic isolation, generational resource table, or per-subsystem memory budget ledger exists yet.

---

## 2. Proposed Crate Structure

**Decision: Add exactly ONE new crate: `engines/hg-core`.**

Creating 8 separate crates prematurely would add Cargo manifest boilerplate, compile-time overhead, and artificial boundaries before Phase 3+ workloads exist. All 8 workstreams live as clean, cohesive modules inside `engines/hg-core`:

```text
engines/hg-core/
├── Cargo.toml                  # license = "LGPL-3.0-or-later", edition = "2021", rust-version = "1.89"
├── src/
│   ├── lib.rs                  # Public façade & re-exports
│   ├── config.rs               # EngineConfig (Phase 2.1); LoopConfig (2.3), WorkerPoolConfig (2.5), BudgetConfig (2.7)
│   ├── error.rs                # EngineError (thiserror), ConfigError, EngineResult<T>
│   ├── lifecycle.rs            # WS1: EngineState, EngineLifecycle, LifecycleEvent
│   ├── subsystem.rs            # WS2: SubsystemId, Subsystem, SubsystemContext, SubsystemRegistry
│   ├── engine_loop.rs          # WS3: FixedTimestepClock, TickStep, FrameStats, EngineLoop
│   ├── events.rs               # WS4: EventBus, EventReader, SubscriptionId, EventChannel<T>
│   ├── worker_pool.rs          # WS5: WorkerPool, TaskHandle, CancelToken, WorkerPoolStats
│   ├── resources.rs            # WS6: ResourceId<T>, ResourceStore<T>, ResourceMeta, ValidationError
│   ├── memory.rs               # WS7: MemoryBudgetManager, SubsystemBudget, BudgetGuard, BudgetEvent
│   ├── diagnostics.rs          # WS8: EngineDiagnostics, DiagnosticSnapshot, RollingTiming
│   └── engine.rs               # High-level Engine orchestrator composing all 8 workstreams
└── tests/
    └── engine_integration.rs   # Cross-workstream integration & lifecycle soak tests
```

### Existing Crates Extended (Minimal, Additive Only)
- **`engines/hg-performance`** (Phase 2.8): optional additive `TimingRecorder::reset()` or `clear()` method so rolling diagnostic windows don't allocate duplicate recorders — zero breaking changes.
- **`runtimes/hg-native-bin`** (Phase 2.9): integrate `hg_core::Engine` to replace raw `initialized`/`running` booleans and report `DiagnosticSnapshot` inside `IpcCommand::GetStatus` over the existing hardened `hg-ipc` v1 Named Pipe.
- **Zero changes** to `apps/hg-launcher` or any `MIT` crate in `crates/` / `runtimes/`.

---

## 3. Dependency Graph & Licensing Boundaries

```mermaid
flowchart TD
    subgraph MIT_Layer["MIT Platform & Launcher Layer (Zero Engine Dependencies)"]
        launcher["hg-launcher (egui)"]
        rt_mgr["hg-runtime-manager"]
        rt_api["hg-runtime-api"]
        rt_java["hg-runtime-java"]
        native_cli["hg-native-client"]
        ipc["hg-ipc"]
        logging["hg-logging"]
        hw["hg-hardware"]
        plat["hg-platform-core"]
    end

    subgraph LGPL_Layer["LGPL-3.0-or-later Engine & Native Runtime Layer"]
        native_bin["hg-native-bin (hg-native.exe)"]
        core["hg-core (NEW — Phase 2)"]
        perf["hg-performance"]
        simd["hg-simd"]
        store["hg-chunk-store"]
    end

    launcher --> rt_mgr
    launcher --> rt_java
    launcher --> native_cli
    rt_mgr --> rt_api
    rt_mgr --> logging
    native_cli --> ipc
    native_cli --> rt_api

    native_bin --> core
    native_bin --> simd
    native_bin --> store
    native_bin --> perf
    native_bin --> ipc
    native_bin --> logging
    native_bin --> plat

    core --> perf
```

### Minimal `engines/hg-core/Cargo.toml` Dependencies
| Crate | Purpose | License |
|---|---|---|
| `hg-performance` (path) | Atomic `Registry`, `Counter`, `Gauge`, `TimingRecorder`, `SlowRing` | `LGPL-3.0-or-later` |
| `serde` (workspace, `derive`) | Config & diagnostic snapshot serialization | `MIT OR Apache-2.0` |
| `thiserror` (workspace) | Strongly typed `EngineError` & `ConfigError` enums | `MIT OR Apache-2.0` |
| `tracing` (workspace) | Structured lifecycle/diagnostic events (no subscriber owned by `hg-core`) | `MIT` |

**Explicitly excluded from `hg-core`:** `tokio`, `eframe`/`egui`, `reqwest`, `rusqlite`, `zip`, `sysinfo`, `winreg`, `windows-sys`, Minecraft crates, and `unsafe` code (`#![forbid(unsafe_code)]`).

- **MSRV:** `1.89` (workspace inherited).
- **DAG:** Strictly acyclic; `MIT` crates never depend on `LGPL-3.0-or-later` crates.
- **No hidden globals:** `hg-core` owns its own `hg_performance::Registry` instance inside `EngineDiagnostics` instead of touching `hg_performance::counter_registry()` globally.

---

## 4. Summary of Public API Surface

```rust
pub struct Engine { /* lifecycle, registry, loop, events, workers, resources, memory, diagnostics */ }

impl Engine {
    pub fn builder(config: EngineConfig) -> Result<EngineBuilder, EngineError>;
    pub fn state(&self) -> EngineState;
    pub fn initialize(&mut self) -> EngineResult<()>;
    pub fn start(&mut self) -> EngineResult<()>;
    pub fn pause(&mut self) -> EngineResult<()>;
    pub fn resume(&mut self) -> EngineResult<()>;
    pub fn step_frame(&mut self, wall_dt: Duration) -> EngineResult<FrameStepReport>;
    pub fn shutdown(&mut self) -> EngineResult<()>;
    pub fn diagnostics_snapshot(&self) -> DiagnosticSnapshot;
}
```

Key design documents:
1. [ENGINE_LIFECYCLE.md](ENGINE_LIFECYCLE.md) — State machine, transition matrix, notifications, deterministic unwind.
2. [SUBSYSTEM_REGISTRY.md](SUBSYSTEM_REGISTRY.md) — Typed registration, DAG validation, Kahn topological sort, reverse teardown.
3. [ENGINE_LOOP.md](ENGINE_LOOP.md) — Fixed-timestep accumulator, spiral-of-death clamp, interpolation alpha, pause/resume.
4. [EVENT_BUS.md](EVENT_BUS.md) — Typed bounded pub/sub channels, ordering, subscription handles, panic-safe dispatch.
5. [WORKER_POOL.md](WORKER_POOL.md) — Bounded task queue, backpressure, cancellation tokens, panic isolation, APU core headroom.
6. [RESOURCE_MANAGEMENT.md](RESOURCE_MANAGEMENT.md) — Generational `ResourceId<T>`, ownership, ref-tracking, validation hooks.
7. [MEMORY_BUDGET.md](MEMORY_BUDGET.md) — Per-subsystem byte accounting, soft/hard caps, RAII `BudgetGuard`, violation hooks.
8. [ENGINE_DIAGNOSTICS.md](ENGINE_DIAGNOSTICS.md) — Unified snapshots reusing `hg-performance` (`Registry`, `TimingRecorder`, `SlowRing`).
9. [PHASE_2_TESTING.md](PHASE_2_TESTING.md) — Unit, concurrency, fault-injection, soak, and CI verification strategy.

---

## 5. Performance Considerations

- **Hot-loop allocation target:** Zero heap allocations inside `FixedTimestepClock::begin_frame` / `next_fixed_step` and `BudgetGuard` fast-path accounting (atomic CAS / `Ordering::Relaxed` counters).
- **Lock discipline:** No locks held across user subsystem callbacks, event handlers, or worker tasks. `Engine` uses clear single-owner `&mut self` orchestration for the main loop; cross-thread queues use bounded `std::sync::Mutex + Condvar` rings (evaluated against `crossbeam-channel` before adding any extra crate).
- **Core headroom (Ryzen 7 5825U 8C/16T reference):** Default worker count = `max(1, available_parallelism.saturating_sub(2))` capped by `WorkerPoolConfig::max_workers`, leaving headroom for OS/compositor/UI/audio threads.
- **Idle behavior:** Zero busy-waiting in `WorkerPool` (`Condvar::wait`) and bounded sleep/park hints returned by `EngineLoop` when no work is due.
- **No fabricated numbers:** All throughput/latency budgets will be measured with Criterion/integration benchmarks during Phase 2.9 on actual hardware and recorded honestly.

---

## 6. Incremental Implementation Roadmap

| Phase | Deliverable | Gate Criteria |
|---|---|---|
| **2.0** | Architecture & API design (10 docs under `docs/architecture/phase-2/`) | Final review **PASS** ([PHASE_2_0_REVIEW.md](PHASE_2_0_REVIEW.md)) |
| **2.1** | `engines/hg-core` scaffold + `config`, `error`, `lifecycle` | State transition tests, `fmt`/`clippy`/`test`, MSRV 1.89 |
| **2.2** | `subsystem` registry (DAG, cycle/missing/dup detection, reverse teardown) | Failure-unwind & ordering tests |
| **2.3** | `engine_loop` fixed-timestep clock & frame statistics | Spiral-of-death clamp, pause/resume, alpha bounds tests |
| **2.4** | `events` typed bounded event bus | Multi-subscriber, ordering, cleanup, backpressure tests |
| **2.5** | `worker_pool` bounded pool + panic isolation + cancellation | Backpressure, panic recovery, clean join, leak-free tests |
| **2.6** | `resources` generational handle store & ref tracking | Stale handle rejection, lifecycle, validation tests |
| **2.7** | `memory` budget ledger & RAII guards | Soft/hard cap enforcement, concurrent accounting tests |
| **2.8** | `diagnostics` snapshots + `hg-performance` integration (+ optional `reset()`) | Snapshot accuracy, slow-event capture, redaction compatibility |
| **2.9** | `Engine` façade, `hg-native-bin` integration, benchmarks & CI verification | Full workspace tests, 4/4 CI green, measured soak/bench report |

> **No Phase 3 work** (rendering, physics, audio, ECS, worldgen, multiplayer) is included in this roadmap.

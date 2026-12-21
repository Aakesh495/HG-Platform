# `hg-core`

Core engine foundation crate for the HG Platform.

- **License:** `LGPL-3.0-or-later`
- **Edition:** Rust `2021`
- **MSRV:** Rust `1.89`
- **Safety:** `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`

## Modules (Phase 2 Complete)

- **`config`** — Validated `EngineConfig` with defaults and typed `ConfigError`.
- **`error`** — Central `EngineError`, `ConfigError`, and `EngineResult<T>`.
- **`lifecycle`** — Explicit `EngineState` transition matrix, `LifecycleEvent` bounded history, and `EngineLifecycle` with idempotent `pause()`, `resume()`, `fail()`, and panic-safe `shutdown()` / `shutdown_with()`.
- **`subsystem`** — `SubsystemRegistry` with duplicate/self/missing/cycle detection, deterministic Kahn topological sort (`Reverse((update_priority, id.as_str()))`), forward startup, and panic-safe reverse teardown.
- **`engine_loop`** — Allocation-free fixed-timestep `FixedTimestepClock` and `EngineLoop` with integer-nanosecond ticks, delta clamping, spiral-of-death protection, and pacing hints.
- **`events`** — Typed, bounded, pull-based `EventBus` with `Arc`/`Weak` lazy subscription cleanup, atomic `RejectNewest`, and `DropOldest`.
- **`worker_pool`** — Bounded multi-threaded `WorkerPool` with core headroom auto-sizing, priority fairness, cooperative `CancelToken`, panic isolation, and deterministic shutdown.
- **`resources`** — Generational `ResourceId<T>` and owning `ResourceStore<T>` with validation hooks, `acquire`/`release` pinning, and `ResourceBudget` integration.
- **`memory`** — Explicit per-subsystem logical `MemoryBudgetManager` using race-free atomic CAS accounting, rollback, RAII `OwnedBudgetToken`, and `BudgetEvent` notifications.
- **`diagnostics`** — `EngineDiagnostics` and serializable `DiagnosticSnapshot` reusing an engine-owned `hg_performance::Registry`, `RollingTiming`, and `SlowRing`.
- **`engine`** — High-level `Engine` and `EngineBuilder` orchestrator composing all Phase 2 subsystems.

## Licensing Boundary

MIT-licensed launcher and platform crates (`apps/hg-launcher`, `crates/*`) must never depend on `hg-core`.
`hg-native-bin` (`LGPL-3.0-or-later`) is the native runtime host integrating `hg-core`.

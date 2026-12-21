# `hg-core`

Core engine foundation crate for the HG Platform.

- **License:** `LGPL-3.0-or-later`
- **Edition:** Rust `2021`
- **MSRV:** Rust `1.89`
- **Safety:** `#![forbid(unsafe_code)]`

## Scope (Phase 2.1)

This crate currently implements only the Phase 2.1 foundation modules:

- **`config`** — Validated `EngineConfig` with defaults and typed `ConfigError`.
- **`error`** — Central `EngineError`, `ConfigError`, and `EngineResult<T>`.
- **`lifecycle`** — Explicit `EngineState` transition matrix, `LifecycleEvent` bounded history, and `EngineLifecycle` with idempotent `pause()`, `resume()`, `fail()`, and safe `shutdown()` / `shutdown_with()` cleanup.

Later Phase 2 milestones add `subsystem`, `engine_loop`, `events`, `worker_pool`, `resources`, `memory`, `diagnostics`, and the high-level `Engine` façade incrementally.

## Licensing Boundary

MIT-licensed launcher and platform crates (`apps/hg-launcher`, `crates/*`) must never depend on `hg-core`.

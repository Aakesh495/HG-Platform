# HG Platform — Phase 2.9 Implementation Report (`Engine` Façade & `hg-native-bin` Integration)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 2.8):** `af8c5d780970c9d254207ad9d12d6bbabfab2abc`  
> **Crates:** `engines/hg-core`, `runtimes/hg-native-bin` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`)

---

## 1. Objective & Implementation Summary

Completed end-to-end orchestration and native runtime integration per `PHASE_2_ARCHITECTURE.md` and `PHASE_2_TESTING.md`:

- **`engines/hg-core/src/engine.rs` (`Engine`, `EngineBuilder`)** — Composes `EngineLifecycle`, `SubsystemRegistry`, `EngineLoop`, `Arc<EventBus>`, `WorkerPool`, `Arc<MemoryBudgetManager>` (with attached `EventBus`), and `EngineDiagnostics` (owning `hg_performance::Registry`). Provides `initialize`, `start`, `pause`, `resume`, `step_frame`, idempotent `shutdown`, `diagnostics_snapshot` / `diagnostics_snapshot_with_resources`, and non-panicking `Drop`.
- **`engines/hg-core/tests/engine_integration.rs`** — 3 cross-workstream integration tests:
  1. Full lifecycle + 1,000 ticks + pause/resume + worker task + event bus + `ResourceStore` under `MemoryBudgetManager` + `BudgetEvent` delivery + `DiagnosticSnapshot` JSON roundtrip + clean reverse shutdown.
  2. Partial init failure transitioning to `Failed`, recording diagnostic error, unwinding initialized subsystems, and shutting down cleanly.
  3. 10,000-tick headless soak at 60 Hz across 3 subsystems with 0 dropped ticks and `Healthy` snapshot.
- **`runtimes/hg-native-bin`** — Minimal, backwards-compatible integration replacing raw `initialized`/`running` booleans with `hg_core::Engine`:
  - Preserves every existing IPC command, authentication check, path confinement check, and response field (`initialized`, `running`, `state`, `healthy`, `uptimeMs`, `lastHeartbeatSeq`, `simdIsa`, `chunkStore`, `telemetry`).
  - Adds additive `"engine": state.engine.diagnostics_snapshot()` inside `IpcCommand::GetStatus`.
  - Maps `Initialize -> initialize()`, `Start -> start()/resume()`, `Stop -> pause()`, and `Shutdown -> shutdown()` cleanly with clean shutdown at process exit.
  - Zero changes to MIT-licensed launcher/platform crates.

## 2. Files Created & Modified
- **Created:** `engines/hg-core/src/engine.rs`, `engines/hg-core/tests/engine_integration.rs`, `docs/architecture/phase-2/PHASE_2_9_REPORT.md`
- **Modified:** `engines/hg-core/src/lib.rs`, `engines/hg-core/README.md`, `runtimes/hg-native-bin/Cargo.toml`, `runtimes/hg-native-bin/src/main.rs`, `Cargo.lock`

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core -p hg-native-bin --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core -p hg-native-bin`: **PASS** (**68/68** `hg-core` unit + **3/3** `engine_integration` + **1/1** `ipc_lifecycle`)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

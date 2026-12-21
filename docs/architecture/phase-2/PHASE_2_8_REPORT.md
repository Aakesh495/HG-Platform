# HG Platform — Phase 2.8 Implementation Report (`hg_core::diagnostics`)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 2.7):** `94119d454e04d4fbeae57ddd184fad6e45371316`  
> **Crates:** `engines/hg-core`, `engines/hg-performance` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`)

---

## 1. Objective & Implementation Summary

Implemented unified structured diagnostics reusing `hg-performance` directly per `ENGINE_DIAGNOSTICS.md`:

- **Additive `hg-performance` change (`engines/hg-performance/src/timing.rs`):** Added non-breaking `TimingRecorder::reset()` clearing recorded samples and resetting `incomplete = false` so rolling diagnostic windows never lock out permanently after hitting `MAX_TIMINGS` or an invalid sample.
- **`RollingTiming`** — Wraps `TimingRecorder` and preserves `last_completed` summary across `rotate()`.
- **`EngineDiagnostics`** — Owns an instance-local `hg_performance::Registry` (no globals), per-subsystem `RollingTiming` entries, `SlowRing` (constructing `SlowRecord` only when `wall_ms > threshold_ms`), and a bounded `VecDeque<ErrorRecord>`.
- **`DiagnosticSnapshot`, `DiagnosticInputs`, `SubsystemTimingSnapshot`, `ErrorRecord`, `EngineHealth`, `DiagnosticSeverity`** — Fully serializable camelCase diagnostic schema deriving `Healthy` / `Degraded` / `Unhealthy` from state, errors, dropped ticks, budget violations, and worker panics.
- Zero filesystem access and zero owned global `tracing_subscriber`.

## 2. Files Created & Modified
- **Created:** `engines/hg-core/src/diagnostics.rs`, `docs/architecture/phase-2/PHASE_2_8_REPORT.md`
- **Modified:** `engines/hg-performance/src/timing.rs` (`reset()` + unit test), `engines/hg-core/src/lib.rs` (module + re-exports)

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-performance -p hg-core --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-performance -p hg-core`: **PASS** (**68/68 `hg-core` + 5/5 `hg-performance`, 0 failed**)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

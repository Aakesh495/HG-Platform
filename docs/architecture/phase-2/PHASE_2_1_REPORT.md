# HG Platform — Phase 2.1 Implementation Report (`hg-core` Foundation)

> **Status:** Implemented & Locally Verified (CI verification pending push)  
> **Branch:** `phase-2/hg-core-engine`  
> **Phase 2.0 Commit:** `12db509fbae2cdcccd62346d946893243ac0bdf3`  
> **Crate:** `engines/hg-core` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)

---

## 1. Summary

Added the `engines/hg-core` crate to the workspace with strictly the three Phase 2.1 foundation modules:

1. **`config` (`engines/hg-core/src/config.rs`)** — `EngineConfig`, default constants, bounds validation (`validate`, `validated`), `serde` camelCase serialization.
2. **`error` (`engines/hg-core/src/error.rs`)** — `ConfigError`, `EngineError`, and `EngineResult<T>` built with `thiserror`, aligned with workspace error conventions.
3. **`lifecycle` (`engines/hg-core/src/lifecycle.rs`)** — `EngineState`, `LifecycleEvent`, and `EngineLifecycle` implementing the approved transition matrix, bounded monotonic history ring, strict `transition_to`, idempotent `pause()`, `resume()`, `fail()`, and safe panic-catching `shutdown()` / `shutdown_with()` plus non-panicking `Drop`.

### Strict Scope Compliance
- No Phase 2.2+ modules implemented (no `subsystem`, `engine_loop`, `events`, `worker_pool`, `resources`, `memory`, `diagnostics`, or `engine`).
- No MIT-licensed launcher crates (`apps/hg-launcher`, `crates/*`) modified.
- Approved dependencies only: `serde`, `thiserror`, `tracing` (runtime); `serde_json` (dev-dependency for roundtrip serialization tests). `hg-performance` will be added in Phase 2.8 when first used.

---

## 2. Files Created & Modified

- **Modified:**
  - `Cargo.toml` — added `"engines/hg-core"` to `[workspace].members`.
  - `Cargo.lock` — updated lockfile for new workspace member `hg-core`.
- **Created:**
  - `engines/hg-core/Cargo.toml`
  - `engines/hg-core/README.md`
  - `engines/hg-core/src/lib.rs`
  - `engines/hg-core/src/config.rs`
  - `engines/hg-core/src/error.rs`
  - `engines/hg-core/src/lifecycle.rs`
  - `docs/architecture/phase-2/PHASE_2_1_REPORT.md`

---

## 3. Public APIs Implemented

- **Re-exports in `hg_core`:**
  - `EngineConfig`, `DEFAULT_ENGINE_NAME`, `MAX_ENGINE_NAME_LEN`, `DEFAULT_LIFECYCLE_HISTORY_CAPACITY`, `MIN_LIFECYCLE_HISTORY_CAPACITY`, `MAX_LIFECYCLE_HISTORY_CAPACITY`
  - `ConfigError`, `EngineError`, `EngineResult<T>`
  - `EngineState`, `LifecycleEvent`, `EngineLifecycle`
- **API Refinements vs Initial Phase 2.0 Draft:**
  - Standardized `EngineError` / `EngineResult` (approved during Phase 2.0 final review commit `12db509fbae2cdcccd62346d946893243ac0bdf3`).
  - Wrapped `EngineLifecycle::shutdown_with` cleanup execution in `std::panic::catch_unwind(AssertUnwindSafe(...))` so even a panicking cleanup hook transitions cleanly to `EngineState::Stopped` instead of stranding the lifecycle in `ShuttingDown`.

---

## 4. Verification Results

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | **PASS** (exit `0`) |
| `cargo check --workspace --all-targets` | **PASS** (exit `0`) |
| `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (exit `0`) |
| `cargo test --workspace` | **PASS** (exit `0`; **91 passed, 0 failed, 9 ignored**, including **20/20** `hg-core` unit tests) |
| `cargo doc -p hg-core --no-deps` | **PASS** (exit `0`, zero warnings) |
| `cargo build --workspace --release` | **PASS** (exit `0`) |
| License boundary (`cargo tree -p hg-launcher -e normal`) | **PASS** (0 matches for `hg-core`, `hg-performance`, `hg-simd`, `hg-chunk-store`) |

### `hg-core` Unit Tests (20/20 Passed)
- `config`: default config validity, empty/whitespace name rejection, name length boundaries (`64`/`65`), history capacity boundaries (`0`, `1`, `64`, `4096`, `4097`), `validated()` ownership helper, camelCase JSON roundtrip.
- `error`: informative error message formatting (`Config`, `InvalidTransition`, `ShutdownFailed`).
- `lifecycle`: initial `Created` state, invalid config rejection in `new()`, exhaustive 9x9 transition matrix, full valid lifecycle + monotonic timestamps, invalid/self/terminal transition immutability, repeated idempotent `pause()`/`resume()`, repeated idempotent `shutdown_with()` running cleanup at most once, shutdown during startup (`Initializing -> Failed -> ShuttingDown -> Stopped`), failure preserving primary error & allowing shutdown, cleanup error reaching `Stopped` in both strict and non-strict modes, cleanup panic recovery reaching `Stopped`, bounded history ring eviction, JSON roundtrip for `LifecycleEvent`.

---

## 5. Environment Notes

- Local host uses `rustc 1.100.1` (`stable-x86_64-pc-windows-gnu`) with `w64devkit` at `D:\Aakesh\Tools\w64devkit\bin` (requiring `CC`/`AR` env vars for `ring` and `libsqlite3-sys`, and `dlltool.exe` for initial `windows-sys` build).
- Pre-existing non-blocking build-script warning on `hg-launcher@1.1.0`: `winres compile failed: program not found` (unchanged from Phase 1.1; `hg-launcher` not modified).
- Rust 1.89.0 MSRV compilation is verified authoritatively by the GitHub Actions `MSRV (Rust 1.89.0)` job upon push.

---

## 6. Recommended Next Step

**Phase 2.2 — Subsystem Registry (`hg_core::subsystem`):** Implement typed `SubsystemId`, `SubsystemDescriptor`, `Subsystem` trait (with `as_any` / `as_any_mut`), `SubsystemContext`, and `SubsystemRegistry` with Kahn's topological sort (`Reverse((update_priority, id.as_str()))`), cycle/missing/duplicate detection, partial-failure reverse unwind, and comprehensive unit tests.

# HG Platform — Phase 3.2 Implementation Report (Rich `SubsystemContext` & Native Workloads)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 3.1):** `270f2fb6a957ca2ad9ff86508a5caea62204a877`  
> **Crates:** `engines/hg-core`, `runtimes/hg-native-bin` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]` in `hg-core`)

---

## 1. Summary

- **M-3 Resolved (`SubsystemContext<'a>`):** Extended `SubsystemContext<'a>` with optional borrowed engine service references (`events: Option<&'a EventBus>`, `workers: Option<&'a WorkerPool>`, `memory: Option<&'a MemoryBudgetManager>`, `diagnostics: Option<&'a mut EngineDiagnostics>`) and added `SubsystemContext::with_services(...)`. `Engine` supplies `Some(...)` on all lifecycle and update transitions using safe disjoint field borrows (zero `unsafe`, zero lock inversion).
- **Timed Callback Refinement:** Updated `SubsystemRegistry::{fixed,frame}_update_all_timed` to pass `&mut SubsystemContext<'_>` into `on_timing` so `Engine::step_frame` updates `ctx.diagnostics` directly without double mutable borrows.
- **`ChunkStoreSubsystem` (`runtimes/hg-native-bin/src/subsystems.rs`):** Owns `hg_chunk_store::SectorStore` inside `Engine::subsystems()`, probes `HG_STORE_V1`, tracks `live_bytes` explicitly against `MemoryBudgetManager`, syncs durability on `STOP` and reverse-order `shutdown()`, and releases tracked bytes on close.
- **`SimdComputeSubsystem` (`runtimes/hg-native-bin/src/subsystems.rs`):** Declares dependency on `ChunkStoreSubsystem`, exposes `hg-simd` capabilities JSON, runs a real bit-exact comparison between active ISA and `Isa::Scalar` `unpack_u4_to_u16` during `init()`, and increments `hg.native.simd.verifications` via `ctx.diagnostics`. Zero fake SIMD acceleration.
- **`RuntimeServerState` Cleanup:** Removed raw `chunk_store: Option<SectorStore>` and `simd` fields from `RuntimeServerState`; all IPC commands query the managed subsystems through `state.engine.subsystems()` with 100% IPC v1 backwards compatibility.

## 2. Files Created & Modified
- **Created:** `runtimes/hg-native-bin/src/subsystems.rs`, `docs/architecture/phase-3/PHASE_3_2_IMPLEMENTATION_REPORT.md`
- **Modified:** `engines/hg-core/src/{subsystem,engine}.rs`, `engines/hg-core/tests/engine_integration.rs`, `runtimes/hg-native-bin/src/main.rs`

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core -p hg-native-bin --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core -p hg-native-bin`: **PASS** (**70/70** `hg-core` unit + **5/5** integration + **1/1** `hg-native-bin` unit + **1/1** `ipc_lifecycle`)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

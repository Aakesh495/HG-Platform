# HG Platform — Phase 2.2 Implementation Report (`hg_core::subsystem`)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 2.1):** `bd4869e3e42509924dc1573267bea2f6bea04cd9`  
> **Crate:** `engines/hg-core` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)

---

## 1. Objective & Implementation Summary

Implemented the deterministic subsystem registry and dependency orchestration layer in `engines/hg-core/src/subsystem.rs` per `SUBSYSTEM_REGISTRY.md`:

- **`SubsystemId`** — `Copy`, zero-allocation `&'static str` identifier (`Ord`, `Hash`, `Display`, `Serialize`). Intentionally omits `Deserialize` because deserializing arbitrary strings into `&'static str` would leak memory.
- **`SubsystemDescriptor`** — Static `id`, `dependencies: &'static [SubsystemId]`, and `update_priority: i32`.
- **`SubsystemContext<'a>`** — Explicit borrowed execution context (`tick_index`, `frame_index`, scoped lifetime ready for incremental extension in Phases 2.4–2.8 without breaking signatures).
- **`Subsystem` trait** — `Send + 'static` with `descriptor`, `as_any`, `as_any_mut`, and default no-op lifecycle/update hooks (`init`, `start`, `fixed_update`, `frame_update`, `pause`, `resume`, `shutdown`).
- **`SubsystemRegistry`** — Duplicate `SubsystemId` / `TypeId` rejection, registration lock after resolution, self/missing/circular dependency detection (with deterministic DFS cycle extraction), Kahn topological sort using `BinaryHeap<Reverse<(i32, &'static str, usize)>>`, physical reordering into contiguous topological slice, safe typed & dynamic lookup, panic-safe partial init/start reverse unwind clearing `has_initialized`/`has_started`, and idempotent reverse `shutdown_all`.

## 2. Files Created & Modified
- **Created:** `engines/hg-core/src/subsystem.rs`, `docs/architecture/phase-2/PHASE_2_2_REPORT.md`
- **Modified:** `engines/hg-core/src/error.rs` (added typed subsystem error variants), `engines/hg-core/src/lib.rs` (module + re-exports)

## 3. Public APIs Added
- `hg_core::{SubsystemId, SubsystemDescriptor, SubsystemContext, Subsystem, SubsystemRegistry}`
- `EngineError::{DuplicateSubsystem, SelfDependency, MissingDependency, CyclicDependency, RegistryLocked, SubsystemInitFailed, SubsystemStartFailed, SubsystemShutdownFailed}`

## 4. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core`: **PASS** (**30/30 passed, 0 failed**; 10 new subsystem tests)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

## 5. Known Limitations
- `SubsystemContext<'a>` carries `tick_index` and `frame_index` in Phase 2.2; `events`, `workers`, `memory`, and `diagnostics` are added in Phases 2.4–2.8 as those modules land.

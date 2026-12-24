# Phase 6 — HG Entity Engine: Progress Log

- **Branch:** `phase-6/hg-entity-engine` (branched from `9a643dd9b524baa7a1f89b508d736685de5681b5`)
- **Approval Scope:** Option A approved — build standalone `engines/hg-entity` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`) integrating with `hg-core` and `hg-performance` plus trait-based `WorldContextHook` and `PhysicsBridge` ports, while waiving the not-yet-implemented `hg-graphics`, `hg-world`, and `hg-physics` workspace crates.
- **Docs Path:** `docs/architecture/hg-entity-engine/` (kept separate so `docs/architecture/phase-6/` from the launcher track remains intact).

## Subphase Status

| Subphase | Scope | Status | Evidence |
|---|---|---|---|
| **6.0** | Architecture & storage design | Complete | Sparse-set design selected for `#![forbid(unsafe_code)]`, `O(1)` attach/detach, and bounded memory accounting on Ryzen 7 5825U. See [`ENTITY_ARCHITECTURE.md`](ENTITY_ARCHITECTURE.md). |
| **6.1** | Entity identity & lifecycle | Complete | `engines/hg-entity/src/entity.rs` — world-scoped `EntityId`, 5 explicit states, FIFO free list, non-wrapping retirement at `u32::MAX` (with unit test). |
| **6.2** | Component storage | Complete | `engines/hg-entity/src/storage.rs` — contiguous zero-`unsafe` `SparseSet<T>`, `AnyComponentStorage`, `estimated_bytes`, `shrink_to_fit`. |
| **6.3** | Query engine | Complete | `engines/hg-entity/src/world.rs` — `for_each_one`, `for_each_one_mut`, `for_each_two`, `for_each_two_mut` (`A == B` rejected), `for_each_two_without`, `collect_entities_with`. |
| **6.4** | System execution | Complete | `engines/hg-entity/src/system.rs` — Kahn topological sort with `(priority, id)` tie-break, DFS cycle reporting, enable/disable, partial-init unwind, reverse shutdown, per-system timings. |
| **6.5** | HG Core, World & Physics ports | Complete (ports) | `engines/hg-entity/src/integration.rs` — `EntityEngineSubsystem` implements `hg_core::Subsystem`, reserves/releases `MemoryBudgetManager` logical bytes, updates `hg_performance::Gauge` series on `EngineDiagnostics::registry()`, and exposes `WorldContextHook` + `PhysicsBridge`. Concrete `hg-world` / `hg-physics` crates remain future work under Option A. |
| **6.6** | Benchmarking & validation | Complete | `cargo run -p hg-entity --release --example entity_bench` measured on AMD Ryzen 7 5825U / 15.34 GiB RAM / Windows 11. See [`PERFORMANCE_BENCHMARKS.md`](PERFORMANCE_BENCHMARKS.md). |
| **6.7** | Documentation, boundary audit, commit & CI | Docs & local validation complete (CI runs after push) | Full docs in `docs/architecture/hg-entity-engine/`, workspace validation (203 passed, 0 failed, 10 ignored), MIT/LGPL boundary check (0 matches), ready to commit & push to `origin/phase-6/hg-entity-engine`. |

## Constraints Preserved

- Zero new external dependencies added (`hg-core`, `hg-performance`, `serde`, `thiserror`, dev-dep `serde_json` — all already in workspace).
- Zero `unsafe` code (`#![forbid(unsafe_code)]`).
- Strict MIT/LGPL boundary: MIT crates (`apps/hg-launcher`, `crates/*`, `runtimes/hg-native-client`) have zero dependencies on `engines/hg-entity` or any LGPL crate.
- Pre-existing unrelated untracked files untouched: `HG_PROGRESS.md`, `PHASE_1_1_FINAL_VERIFICATION.md`, `docs/architecture/audits/`, `docs/architecture/phase-1-1/PHASE_1_1_FINAL_VERIFICATION.md`.

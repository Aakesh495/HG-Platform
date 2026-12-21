# HG Platform — Phase 2.0 Final Architecture Review Report

> **Result:** **PASS**  
> **Branch:** `phase-2/hg-core-engine`  
> **Verified Base Commit:** `8fd1d7f27ac531306b61eefa268a5581b97feaea`  
> **Phase 1.1 Ancestor Verified:** `c255fd3081389a7693002e731341c738ba7199c7` (ancestor of `8fd1d7f`)  
> **Reviewed Documents:** All 10 files under `docs/architecture/phase-2/`

---

## 1. Repository & Git Verification

| Check | Result |
|---|---|
| Current branch | `phase-2/hg-core-engine` |
| Branched from `8fd1d7f27ac531306b61eefa268a5581b97feaea` | PASS (`git merge-base --is-ancestor` exit code `0`) |
| Includes `c255fd3081389a7693002e731341c738ba7199c7` | PASS (`git merge-base --is-ancestor` exit code `0`) |
| Working tree cleanliness | Unrelated untracked files present (`HG_PROGRESS.md`, `PHASE_1_1_FINAL_VERIFICATION.md`, `docs/architecture/audits/`, `docs/architecture/phase-1-1/PHASE_1_1_FINAL_VERIFICATION.md`) — intentionally excluded from Phase 2.0 commit |
| License boundary (`hg-launcher` -> LGPL engines) | PASS (`cargo tree -p hg-launcher -e normal` returns zero matches for `hg-core`, `hg-performance`, `hg-simd`, `hg-chunk-store`) |

---

## 2. Review Scope & Checklist

| Area | Status | Notes |
|---|---|---|
| Engine lifecycle transitions & failure recovery | PASS (refined) | Mermaid diagram aligned with transition table; strict `transition_to` vs idempotent high-level operations clarified |
| Subsystem dependency ordering & teardown | PASS (fixed) | Fixed `BinaryHeap` tie-breaker direction bug; added `as_any` / `as_any_mut` requirement; clarified unwinding clears `has_initialized`/`has_started` |
| Engine loop fixed timestep & clamping | PASS (refined) | Standardized `FrameStepReport` name; fixed `total_dropped_ticks` field reference; noted integer-ns `fixed_dt` and `alpha` FP clamp |
| Event bus concurrency & bounded queues | PASS (refined) | Clarified `Arc`/`Weak` weak-count pruning, all-or-nothing `RejectNewest` semantics, and `register_type` ordering |
| Worker pool cancellation & shutdown | PASS (refined) | Added missing `TaskPriority` and `ShutdownMode` enums; documented partial spawn failure cleanup, poison recovery, and resolving cancelled handles on shutdown |
| Resource ID generation & stale handle protection | PASS (refined) | Documented manual trait impls on `ResourceId<T>`, duplicate key check before budget reservation, key cleanup on `remove`, and valid `acquire` states |
| Memory budget concurrency & accounting | PASS (refined) | Clarified `peak_bytes` updates strictly after both CAS checks pass, `is_finite()` validation, zero-byte no-op, `UnknownSubsystem`, and optional `attach_event_bus` |
| Diagnostics integration (`hg-performance`) | PASS | Verified directly against `engines/hg-performance/src/{counters,slow,timing}.rs`; `TimingRecorder::reset()` is confirmed needed and non-breaking in Phase 2.8 |
| Dependency graph & MIT/LGPL boundary | PASS | `hg-core` explicitly uses `license = "LGPL-3.0-or-later"` (does NOT inherit workspace `MIT`); only `hg-performance`, `serde`, `thiserror`, `tracing` are approved |
| MSRV Rust 1.89 & `#![forbid(unsafe_code)]` | PASS | All 4 dependencies support Rust 1.89 (well below 1.89); `edition = "2021"` and `rust-version.workspace = true`; zero `unsafe` |

---

## 3. Critical Issues Found & Fixed in Docs

1. **Kahn's algorithm tie-breaker ordering bug (`SUBSYSTEM_REGISTRY.md`):** Rust's `std::collections::BinaryHeap` is a max-heap. The draft key `(Reverse(update_priority), id.as_str())` sorted ascending priority but **reverse** lexicographical ID (`"z"` before `"a"`). Fixed to `Reverse((update_priority, id.as_str()))`.
2. **Error type naming alignment across docs (`EngineError` vs `CoreError`):** Standardized all Phase 2 architecture docs from `CoreError`/`CoreResult<T>` to `EngineError`/`EngineResult<T>` to align with `EngineConfig`, `EngineState`, `EngineLifecycle`, `EngineLoop`, `EngineDiagnostics`, `EngineEvent`, and Phase 2.1 implementation requirements.
3. **Lifecycle Mermaid diagram vs transition table mismatch & idempotency ambiguity (`ENGINE_LIFECYCLE.md`):** Added missing edges (`Created -> ShuttingDown/Failed`, `Initialized -> Failed`, `Running -> Failed`, `Paused -> Failed`) to the diagram and explicitly separated strict `transition_to(next)` semantics from idempotent high-level `pause()`, `resume()`, `fail()`, and `shutdown()` operations (including cleanup failure transition to `Stopped` so the engine is never stranded in `ShuttingDown`).

---

## 4. Non-Critical Recommendations

- **Phase 2.2 (`subsystem`):** Consider verifying whether `SubsystemContext` later needs typed `ResourceStore` access or if subsystems own their own stores.
- **Phase 2.6 (`resources`):** Consider optional `Arc<MemoryBudgetManager>` ownership in `ResourceStore` if automatic release-on-drop is desired beyond `force_drain(&memory)` during engine shutdown.
- **Phase 2.7 (`memory`):** Emit `BudgetEvent` strictly after releasing any internal locks/CAS loops to avoid re-entrancy or lock-ordering surprises.
- **Phase 2.8 (`diagnostics`):** `hg-performance::TimingRecorder::reset()` will be added strictly as an additive method with unit tests.
- **Phase 2.1–2.9 MSRV hygiene:** Local toolchain is newer than `1.89.0`; avoid post-1.89 std APIs or Rust 2024 edition syntax in `hg-core`. CI's `MSRV (Rust 1.89.0)` job remains authoritative.

---

## 5. Changes Made During Final Review

- `docs/architecture/phase-2/PHASE_2_ARCHITECTURE.md`: Updated approval status, standardized `EngineError`/`EngineResult`, clarified incremental `config.rs` growth across Phases 2.1/2.3/2.5/2.7.
- `docs/architecture/phase-2/ENGINE_LIFECYCLE.md`: Aligned Mermaid diagram with transition table; documented strict `transition_to` vs idempotent high-level operations and safe cleanup error handling; standardized `EngineError`.
- `docs/architecture/phase-2/SUBSYSTEM_REGISTRY.md`: Fixed `BinaryHeap` tie-breaker (`Reverse((update_priority, id.as_str()))`); added `as_any`/`as_any_mut`; clarified unwinding clears flags; standardized `EngineError`/`EngineResult`.
- `docs/architecture/phase-2/ENGINE_LOOP.md`: Fixed `FrameStepReport` and `total_dropped_ticks` naming; documented integer-ns `fixed_dt` and `alpha` upper bound clamp.
- `docs/architecture/phase-2/EVENT_BUS.md`: Clarified `Arc`/`Weak` pruning, all-or-nothing `RejectNewest`, and `register_type` ordering; standardized `EngineError`/`EngineResult`.
- `docs/architecture/phase-2/WORKER_POOL.md`: Defined `TaskPriority` and `ShutdownMode`; added partial spawn failure cleanup and poison recovery; standardized `EngineError`/`EngineResult`.
- `docs/architecture/phase-2/RESOURCE_MANAGEMENT.md`: Noted manual handle traits, pre-reservation duplicate key check, key removal, and valid `acquire` states; standardized `EngineError`/`EngineResult`.
- `docs/architecture/phase-2/MEMORY_BUDGET.md`: Fixed `peak_bytes` update timing, `is_finite()` validation, zero-byte no-op, `UnknownSubsystem`, and `attach_event_bus`; standardized `EngineError`/`EngineResult`.
- `docs/architecture/phase-2/PHASE_2_0_REVIEW.md`: Added this formal final review report.

---

## 6. Final Approved Design Decisions

- **Single new crate:** `engines/hg-core` (`LGPL-3.0-or-later`, `edition = "2021"`, `rust-version = "1.89"`, `#![forbid(unsafe_code)]`).
- **Approved dependencies for `hg-core`:** `hg-performance` (path), `serde`, `thiserror`, `tracing`. No `tokio`, GUI, network, database, or Windows-specific crates.
- **Error naming convention:** `EngineError`, `ConfigError`, `EngineResult<T>`.
- **Zero changes to MIT-licensed crates** during Phase 2.
- **Approved to proceed to Phase 2.1 (`config`, `error`, `lifecycle` only).**

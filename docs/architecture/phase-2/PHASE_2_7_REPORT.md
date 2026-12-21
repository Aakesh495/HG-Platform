# HG Platform — Phase 2.7 Implementation Report (`hg_core::memory`)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 2.6):** `f9900380ff4023d03da79f3a8482d01fdbcd87a5`  
> **Crate:** `engines/hg-core` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)

---

## 1. Objective & Implementation Summary

Implemented explicit per-subsystem logical memory budget accounting and enforcement in `engines/hg-core/src/memory.rs` per `MEMORY_BUDGET.md`:

- **`BudgetConfig` & `SubsystemBudgetLimit`** — Validates `global_hard_limit_bytes > 0`, finite `global_soft_ratio` in `(0.0, 1.0]`, and `soft_limit_bytes <= hard_limit_bytes <= global_hard_limit_bytes`.
- **Race-free atomic CAS accounting** — `compare_exchange_weak` loops with `checked_add` overflow protection enforce subsystem and global hard caps without locks across threads; global cap failures roll back the subsystem counter via `fetch_sub` and never inflate `peak_bytes`.
- **`OwnedBudgetToken`** — RAII guard releasing its exact reserved byte count at most once via `AtomicBool::compare_exchange`.
- **`BudgetEvent` / `BudgetEventKind`** — Published via optional `attach_event_bus` strictly outside internal locks.
- **`ResourceBudget` impl** — Connects directly to Phase 2.6 `ResourceStore` with zero circular dependencies.
- **Metrics exported on engine-owned `hg_performance::Registry`:** `hg.core.memory.{global_used_bytes,global_peak_bytes,violations,subsystem_used_bytes}`.
- **Honest scope note:** Tracks engine-managed logical allocations only (does not override `#[global_allocator]` or report total OS process RSS).

## 2. Files Created & Modified
- **Created:** `engines/hg-core/src/memory.rs`, `docs/architecture/phase-2/PHASE_2_7_REPORT.md`
- **Modified:** `engines/hg-core/src/error.rs` (added `InvalidBudgetConfig`, `UnknownBudgetSubsystem`, `MemoryBudgetExceeded`), `engines/hg-core/src/lib.rs` (module + re-exports)

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core`: **PASS** (**64/64 passed, 0 failed**; 7 new memory budget tests including 8-thread contention stress test and direct `ResourceStore` integration)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

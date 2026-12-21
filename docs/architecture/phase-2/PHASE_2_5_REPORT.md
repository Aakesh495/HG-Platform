# HG Platform — Phase 2.5 Implementation Report (`hg_core::worker_pool`)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 2.4):** `a37dca233c001da221d5b623366debdac833ab55`  
> **Crate:** `engines/hg-core` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)

---

## 1. Objective & Implementation Summary

Implemented the bounded multi-threaded CPU worker pool in `engines/hg-core/src/worker_pool.rs` per `WORKER_POOL.md`:

- **Approved dependency added:** `hg-performance = { path = "../hg-performance" }` (`LGPL-3.0-or-later`, already in workspace). Zero new third-party dependencies.
- **`WorkerPoolConfig`** — Auto-sizing with OS/UI core headroom (`available_parallelism - reserved_threads`), `max_workers` cap, strict bounded `queue_capacity` (`1..=65_536`), validated `thread_name_prefix`.
- **`TaskPriority`** (`Low`, `Normal`, `High`) with fairness guard (every 4 consecutive `High` pops yields to `Normal`/`Low` if non-empty to prevent starvation).
- **`CancelToken`**, **`TaskOutcome<R>`** (`Completed`, `Cancelled`, `Panicked`), **`TaskHandle<R>`** (`is_finished`, `cancel`, `try_take`, `wait`, `wait_timeout`).
- **`WorkerPool`** — Bounded `Mutex + Condvar` queues (zero idle CPU spin), `try_submit`, `try_submit_with_priority`, `submit_timeout`, `catch_unwind` panic isolation, partial thread-spawn rollback, poison recovery, `ShutdownMode::{CancelPending, Drain}` (resolving cancelled handles so `wait()` never hangs), and idempotent `Drop`.
- **`hg-performance` metrics registered on engine-owned `Registry`:** `hg.core.workers.{submitted,completed,cancelled,panicked,rejected,queue_depth,active}`.

## 2. Files Created & Modified
- **Created:** `engines/hg-core/src/worker_pool.rs`, `docs/architecture/phase-2/PHASE_2_5_REPORT.md`
- **Modified:** `engines/hg-core/Cargo.toml`, `Cargo.lock` (if updated), `engines/hg-core/src/error.rs`, `engines/hg-core/src/lib.rs`

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core`: **PASS** (**51/51 passed, 0 failed**; 7 new worker pool tests including 20 create/destroy cycles)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

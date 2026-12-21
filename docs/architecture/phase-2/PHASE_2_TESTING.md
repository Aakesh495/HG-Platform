# Phase 2.0 — Testing & Verification Strategy (`hg-core`)

## 1. Test Pyramid & Principles

1. **Deterministic & isolated:** No real user data, no network calls, no `std::thread::sleep` timing assumptions inside core loop tests (inject explicit `wall_dt: Duration`).
2. **Zero hidden globals:** Every test constructs its own `Engine` / `Registry` / `EventBus` / `WorkerPool` instance so tests run in parallel safely under `cargo test --workspace`.
3. **Fault injection:** Every error path (invalid transitions, circular deps, queue full, worker panic, budget exceeded, stale handles) is explicitly exercised.
4. **Honest benchmarks:** All performance claims must come from measured runs on target hardware (e.g., Ryzen 7 5825U / 16 GB DDR4 / Windows 11).

## 2. Automated Test Matrix (Per Workstream)

| Phase | Module | Required Unit & Fault-Injection Tests |
|---|---|---|
| **2.1** | `lifecycle`, `config` | Exhaustive valid/invalid `EngineState` transition matrix; config validation bounds rejected; monotonic `LifecycleEvent` history bounded; `Drop` triggers idempotent shutdown |
| **2.2** | `subsystem` | Registration, typed `get`/`get_mut`, duplicate ID & duplicate `TypeId` rejected, missing dep detected, 2-node & 3-node cycle detected with cycle path, deterministic topological init/update order (priority tie-break), exact reverse teardown, partial init failure unwinds only `0..k`, partial start failure unwinds cleanly |
| **2.3** | `engine_loop` | Fixed `dt` accuracy across 20/60/120 Hz, accumulator remainder & `alpha ∈ [0.0, 1.0)`, `max_frame_dt_ms` clamp, `max_steps_per_frame` spiral-of-death cap + dropped tick counter, pause/resume freezes sim time with zero catch-up burst |
| **2.4** | `events` | Typed isolation (`EventA` never leaks to `EventB`), multiple subscribers receive FIFO order, `DropOldest` vs `RejectNewest` policies, `drain_into()` buffer reuse, `EventReader` drop auto-prunes subscription, concurrent multi-producer publishing |
| **2.5** | `worker_pool` | Auto-sizing core headroom, bounded queue backpressure (`WorkerQueueFull`), `submit_timeout`, task panic isolated (worker stays alive & serves next task), cooperative cancellation before & during task, shutdown rejects new tasks & joins all threads, zero handle/thread leaks across 50 create/destroy cycles |
| **2.6** | `resources` | Register/lookup/key/remove roundtrip, stale handle rejected after remove+reinsert (generation bumped), cross-type safety, `validate()` ok & error states, `acquire`/`release` ref-counting prevents removing pinned resource, capacity cap enforced, `force_drain` releases budget |
| **2.7** | `memory` | Per-subsystem soft/hard limits, global hard cap rollback on failure, concurrent `try_reserve` CAS cannot overshoot hard cap, RAII `OwnedBudgetToken` drops exactly once, `BudgetEvent` notification emitted on soft/hard violation, `peak_bytes` monotonic |
| **2.8** | `diagnostics` | Snapshot includes state, frame/tick timings, subsystem timings, event/worker/memory/resource stats, counters, slow ring captures only over-threshold events, `TimingRecorder::reset()` clears window cleanly |
| **2.9** | Integration (`tests/engine_integration.rs` & `hg-native-bin`) | Full `Engine` init → start → 1,000 headless ticks → pause/resume → worker task submission + event bus + resource alloc under budget → snapshot serialization → clean reverse shutdown; `hg-native.exe` IPC `GET_STATUS` exposes `DiagnosticSnapshot` |

## 3. Soak & Performance Benchmarks (Phase 2.9)

- **Headless loop soak:** 100,000 ticks at 60 Hz with 3 dummy subsystems, measuring heap delta (target: ~0 growth after warm-up) and p50/p95/p99 tick overhead.
- **Event bus burst:** 100,000 typed events across 4 subscribers, measuring throughput and verifying zero deadlocks / bounded memory.
- **Worker pool stress:** 10,000 short tasks + 50 intentional panics + 500 cancellations, verifying pool stays healthy and exits cleanly with 0 leaked threads/handles.
- **Memory budget contention:** 8 concurrent threads reserving/releasing random slices against a tight cap, asserting `global_used_bytes <= global_hard_limit_bytes` at every sample and `== 0` after completion.
- **`hg-native.exe` IPC + idle soak:** Re-run the Phase 1.1 Named Pipe soak harness (1,000 heartbeats + 30s idle) verifying `0%` idle CPU, zero handle leaks, and token absent from logs.

## 4. CI Verification Gate (Per Incremental PR/Commit)

Every Phase 2.x commit must pass all 4 existing GitHub Actions jobs without suppressing warnings:
1. `Windows (fmt, check, clippy, test, release)` (`clippy -D warnings`, all unit + integration tests)
2. `MSRV (Rust 1.89.0)` (`cargo check --workspace --all-targets`)
3. `Security Audit (cargo-audit)` (0 vulnerabilities)
4. `Dependency Policy (cargo-deny)` (`advisories ok, bans ok, licenses ok, sources ok`)

Plus verify license boundary invariant:
```powershell
cargo tree -p hg-launcher -e normal | Select-String -Pattern 'hg-core|hg-performance|hg-simd|hg-chunk-store'
# Must return EMPTY (MIT shell remains strictly decoupled from LGPL-3.0-or-later engine crates)
```

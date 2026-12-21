# HG Platform — Phase 2.4 Implementation Report (`hg_core::events`)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 2.3):** `02a8c4f06496c34611a6326cf24dffdd98abe1fa`  
> **Crate:** `engines/hg-core` (`LGPL-3.0-or-later`, Rust `2021`, MSRV `1.89`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)

---

## 1. Objective & Implementation Summary

Implemented the typed, bounded, pull-based event bus in `engines/hg-core/src/events.rs` per `EVENT_BUS.md`:

- **`EngineEvent`** marker trait (`Send + Sync + 'static` blanket impl), **`SubscriptionId`**, **`OverflowPolicy`** (`RejectNewest`, `DropOldest`), **`PublishReport`**, and **`EventBusStats`**.
- **Queue-per-subscriber rings (`VecDeque<Arc<T>>`)**: eliminates callback re-entrancy deadlocks and lock-held user handlers; `Arc<T>` avoids deep cloning payloads across multiple subscribers.
- **Atomic `RejectNewest`**: checks every live subscriber under the channel lock before pushing to any subscriber so histories never diverge.
- **Lazy automatic cleanup**: `EventChannel<T>` owns `Arc<Mutex<SubscriberQueue<T>>>` while `EventReader<T>` holds `Weak`, pruning dead slots automatically when `weak_count() == 0`.
- **Reusable buffers**: `EventReader::drain_into(&mut Vec<Arc<T>>)` reuses caller storage.
- **Poison recovery & zero global state**: poisoned locks recover safely; all counters are instance-owned `AtomicU64`.

## 2. Files Created & Modified
- **Created:** `engines/hg-core/src/events.rs`, `docs/architecture/phase-2/PHASE_2_4_REPORT.md`
- **Modified:** `engines/hg-core/src/error.rs` (added `EventQueueFull`, `InvalidEventCapacity`, `EventTypeAlreadyRegistered`), `engines/hg-core/src/lib.rs` (module + re-exports)

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-core --all-targets -- -D warnings`: **PASS** (`0`)
- `cargo test -p hg-core`: **PASS** (**44/44 passed, 0 failed**; 7 new event bus tests)
- `cargo doc -p hg-core --no-deps`: **PASS** (`0`, zero warnings)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 engine matches)
- Workspace full CI (`Windows`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`): verified via GitHub Actions after push.

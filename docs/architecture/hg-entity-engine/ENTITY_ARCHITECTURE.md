# HG Entity Engine — Architecture

## Overview

`hg-entity` (`engines/hg-entity`) is the **HG Entity Engine**, an `LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]` Rust crate implementing a safe, deterministic, generational sparse-set ECS designed for the HG Platform native runtime.

## Crate Boundaries & Dependencies

```text
hg-performance (LGPL-3.0-or-later)
        ▲
        │
hg-core (LGPL-3.0-or-later)
        ▲
        │
hg-entity (LGPL-3.0-or-later)  ◄── Trait ports: WorldContextHook, PhysicsBridge
                                    (no circular dependency on future hg-world / hg-physics)
```

- **Dependencies:** `hg-core`, `hg-performance`, `serde` (workspace), `thiserror` (workspace).
- **Dev-dependencies:** `serde_json` (workspace).
- **Forbidden coupling:** `hg-entity` has zero dependencies on graphics renderers, windowing (`eframe`/`winit`), `apps/hg-launcher`, Minecraft launcher code, or concrete physics/world crates.
- **MIT/LGPL boundary:** MIT-licensed launcher crates (`apps/hg-launcher`, `crates/*`, `runtimes/hg-native-client`) never depend on `hg-entity`.

## Module Map

| Module | File | Responsibility |
|---|---|---|
| `error` | `engines/hg-entity/src/error.rs` | `EntityResult<T>` and structured `EntityError` variants |
| `entity` | `engines/hg-entity/src/entity.rs` | `EntityWorldId`, `EntityId`, `EntityLifecycleState`, `EntityLifecycleEvent`, `EntityAllocator` |
| `storage` | `engines/hg-entity/src/storage.rs` | `AnyComponentStorage`, `SparseSet<T>` with O(1) swap-remove and byte estimation |
| `diagnostics` | `engines/hg-entity/src/diagnostics.rs` | `EntityDiagnosticsSnapshot`, `EntitySystemTimingSnapshot` |
| `world` | `engines/hg-entity/src/world.rs` | `EntityWorld` (column `RwLock` safety, CRUD, deferred destruction, closure queries) |
| `system` | `engines/hg-entity/src/system.rs` | `EntitySystemId`, `EntitySystemConfig`, `EntitySystem`, `EntityScheduler` |
| `integration` | `engines/hg-entity/src/integration.rs` | `EntityEngineSubsystem`, `EntityTransform`, `EntityVelocity`, `WorldContextHook`, `PhysicsBridge` |

## Storage Strategy Selection

| Criterion | Sparse Set (Chosen) | Archetype | Hybrid |
|---|---|---|---|
| `#![forbid(unsafe_code)]` | Straightforward bounds-checked `Vec` | Hard without raw pointers / unsafe transmutation | Higher unsafe surface |
| Attach/remove transient components | `O(1)` in-place column update | Moves full row between archetype tables | Mixed |
| Dense iteration locality | Contiguous `dense_data: Vec<T>` | Tightest for fixed component sets | Mixed |
| Memory accounting for `MemoryBudgetManager` | Exact per-column `estimated_bytes()` | Table fragmentation tracking | Complex |
| Implementation complexity | Minimal, auditable, maintainable | High | Very high |

Sparse-set storage was selected for Phase 6 because it delivers deterministic `O(1)` structural changes, zero `unsafe` code, straightforward per-column `RwLock` aliasing prevention, and predictable memory accounting on the primary APU target (AMD Ryzen 7 5825U, 16 GB DDR4).

## Ownership & Safety Model

- No hidden global mutable state (only `NEXT_WORLD_ID: AtomicU64` for unique monotonic world IDs).
- Every `EntityWorld` owns its `EntityAllocator` and `HashMap<TypeId, RwLock<Box<dyn AnyComponentStorage>>>`.
- Disjoint mutable queries (`for_each_two_mut::<A, B>`) succeed safely via separate column `try_write()` guards; `A == B` or nested conflicting borrows return `EntityError::ComponentBorrowConflict` instead of panicking or producing undefined behavior.
- Bounded entity capacity (`DEFAULT_MAX_ENTITIES = 1_048_576`, configurable via `EntityWorld::with_capacity`).
- Every error path returns `EntityResult<T>` explicitly without silent swallowing.

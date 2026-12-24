# HG Engine Suite — Completion Summary (All Remaining Conditions Closed)

- **Branch:** `feat/complete-engine-conditions` (branched from `phase-5/hg-physics-engine` commit `4233f9a8483a9c7c0abddefb0c89f8029b63aaf6`)
- **Crates in Workspace Engine Suite (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):**
  - `engines/hg-core`
  - `engines/hg-entity`
  - `engines/hg-physics`
  - `engines/hg-graphics` (**new**)
  - `engines/hg-world` (**new**)
  - Mounted together inside `runtimes/hg-native-bin` (`hg-native.exe`) with `MemoryBudgetManager` limits and `WorldEntityHook` / `WorldPhysicsHook` wired live.

## Closure Matrix (Every Prior Condition)

| Prior Condition | Resolution | Evidence |
|---|---|---|
| Concrete `hg-graphics` missing | **Implemented** | `engines/hg-graphics` — camera validation, `MeshId`, `DebugLine` buffer, `GraphicsBackend` trait, `HeadlessGraphicsBackend`, `GraphicsEngineSubsystem`, unit test |
| Concrete `hg-world` missing | **Implemented** | `engines/hg-world` — `16×16×16` `WorldChunk`, lossless LE encode/decode, `ChunkCoord`, `WorldEntityHook` (`hg_entity::WorldContextHook`), `WorldPhysicsHook` (`hg_physics::PhysicsWorldHook`), `WorldEngineSubsystem`, 4-engine integration test |
| `hg-native-bin` host wiring deferred | **Implemented** | `runtimes/hg-native-bin/src/main.rs` mounts `PhysicsEngineSubsystem`, `WorldEngineSubsystem`, `EntityEngineSubsystem`, and `GraphicsEngineSubsystem` alongside `ChunkStoreSubsystem` and `SimdComputeSubsystem` |
| Single-point contact manifolds & no warm-starting | **Implemented** | `engines/hg-physics/src/narrowphase.rs` (4-point manifolds for `Aabb`–`Aabb` and `Obb`/`Aabb`–`Plane`, 2-point `Capsule`–`Plane`) + `solver.rs` (`WarmStartCache` + pre-solve restitution bias fix); verified by 3-box resting stack test |
| `Capsule`–`Obb` 3-point sampling | **Implemented** | `capsule_obb_exact` using interior segment-AABB slab test + 28-step convex golden-section search (`< 1e-10` accuracy); verified by mid-segment contact test |
| Linear slot scan for physics queries | **Implemented** | `engines/hg-physics/src/bvh.rs` (`Bvh` with longest-axis median split, ray/AABB/branch-and-bound closest pruning). **Measured speedup:** `raycast 500` **9.1× faster** (`6.339 ms` → `0.697 ms` median), `overlap 200` **6.2× faster** (`2.589 ms` → `0.415 ms` median) |
| Hinge & spring joints deferred | **Implemented** | `ConstraintKind::Spring` (damped Hooke's law) and `ConstraintKind::Hinge` (anchor + axis alignment + off-axis angular damping); both tested in `physics_engine_tests.rs` |
| `for_each_two_without` iterated `A` directly | **Implemented** | `engines/hg-entity/src/world.rs` now iterates `min(set_a.len(), set_b.len())`; verified with asymmetric test (`|A|=20, |B|=4`) |
| Parallel scheduling access model deferred | **Implemented** | `SystemAccess` (`read::<T>()`, `write::<T>()`, `conflicts_with`, `exclusive`) + `EntityScheduler::parallel_batches()` grouping conflict-free systems into deterministic waves; tested |
| Single-run `Instant` benchmarks & sequential "random" lookup | **Implemented** | Both `physics_bench.rs` and `entity_bench.rs` run **1 warmup + 5 measured runs** reporting min/median/max; `entity_bench.rs` adds true xorshift64 pseudo-random lookup (`1.685 ms` median vs `0.940 ms` sequential) |

## Measured Benchmarks (Ryzen 7 5825U / 15.34 GiB RAM / Windows 11, `--release`)

### `physics_bench` (`N = 1,000` spheres + plane, 5 runs + 1 warmup)
```text
spawn 1000:          min 0.229 / med 0.233 / max 0.321 ms
step (60 avg):       min 0.619 / med 0.627 / max 0.643 ms/step
  median bp / np:    112.0 us / 34.6 us
  active / sleep:    1000 / 0
raycast 500 (BVH):   min 0.616 / med 0.697 / max 0.843 ms
overlap 200 (BVH):   min 0.395 / med 0.415 / max 0.485 ms
remove 500:          min 0.462 / med 0.500 / max 0.525 ms
estimated_memory:    1235024 bytes (1206.08 KiB)
```

### `entity_bench` (`N = 50,000`, 5 runs + 1 warmup)
```text
spawn 50000:            min 0.702 / med 0.815 / max 0.907 ms
insert 2.1*N:           min 3.290 / med 3.404 / max 3.579 ms
seq lookup 50000:       min 0.939 / med 0.940 / max 0.945 ms
rand lookup 50000:      min 1.589 / med 1.685 / max 2.837 ms
query_one (50000):      min 0.040 / med 0.040 / max 0.041 ms
query_two (50000):      min 0.082 / med 0.088 / max 0.098 ms
query_excl (45000):     min 0.138 / med 0.139 / max 0.140 ms
system tick (mut 2):    min 0.087 / med 0.089 / max 0.106 ms/tick
destroy 25000:          min 0.463 / med 0.494 / max 0.605 ms
reuse 25000:            min 0.108 / med 0.110 / max 0.121 ms
estimated_storage:      5111808 bytes (4.88 MiB)
checksum (anti-DCE):    6124927500.0
```

## Validation & Compliance
- `cargo fmt --all -- --check`: **PASS**
- `cargo check --workspace --all-targets`: **PASS** (pre-existing local GNU `winres` warning only)
- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS**
- `cargo test --workspace --no-fail-fast`: **PASS — 215 passed; 0 failed; 10 ignored** across 49 suites
- `cargo doc -p hg-core -p hg-entity -p hg-physics -p hg-graphics -p hg-world --no-deps`: **PASS**
- `cargo build --workspace --release`: **PASS**
- **MIT/LGPL boundary:** `0` LGPL matches in `hg-launcher` and `hg-native-client`
- **External dependencies:** `0` new external crates added
- **`unsafe` audit:** `0` `unsafe` blocks across all 4 engine crates (`#![forbid(unsafe_code)]`)

## Honest Hardware/Physics Caveat
- **Cross-CPU / cross-compiler bitwise IEEE-754 determinism** cannot be guaranteed solely by Rust code because of platform `libm`, FMA, and optimization differences. Same-binary/same-target determinism is verified by automated tests.
- **`hg-graphics`** provides a backend-agnostic API and `HeadlessGraphicsBackend`; a live GPU backend (e.g. `wgpu`) remains future work once approved as a new external dependency.
